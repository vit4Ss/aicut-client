package api_test

import (
	"bytes"
	"context"
	"crypto/rand"
	"encoding/json"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/jackc/pgx/v5/pgxpool"

	"aicut/server/internal/accounts"
	"aicut/server/internal/api"
	"aicut/server/internal/billing"
	"aicut/server/internal/dbtest"
	"aicut/server/internal/providers"
	"aicut/server/internal/secrets"
	"aicut/server/internal/tasks"
	"aicut/server/internal/vendors"
)

const work = `{"aweme_detail": {"aweme_id": "7438291034567890123", "desc": "露营必备", "duration": 15000,
  "author": {"nickname": "山野慢生活", "follower_count": 3210}, "statistics": {"play_count": 120000},
  "video": {"bit_rate": [{"bit_rate": 2000000, "is_h265": 0,
    "play_addr": {"url_list": ["https://v3-dy.douyinvod.com/1080.mp4"], "width": 1080, "height": 1920}}]}}}`

func fakeTikHub(t *testing.T) *httptest.Server {
	return httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		q := r.URL.Query()
		reply := func(data string) { w.Write([]byte(`{"code": 200, "data": ` + data + `}`)) }
		switch r.URL.Path {
		case "/api/v1/douyin/app/v3/fetch_one_video_by_share_url":
			if strings.Contains(q.Get("share_url"), "iRxS8kQf") {
				reply(work)
			} else {
				reply(`{"filter_list": [{"reason": 5}]}`)
			}
		case "/api/v1/douyin/app/v3/fetch_one_video":
			if q.Get("aweme_id") == "7438291034567890123" {
				reply(work)
			} else {
				reply(`{"filter_list": [{"reason": 8}]}`)
			}
		case "/api/v1/douyin/web/fetch_one_video_by_share_url", "/api/v1/douyin/web/fetch_one_video":
			reply(`{}`)
		case "/api/v1/douyin/app/v3/fetch_video_high_quality_play_url":
			reply(`{"original_video_url": "https://v26.douyinvod.com/orig.mp4", "video_data": {"file_size": 9000000}}`)
		case "/api/v1/douyin/search/fetch_video_search_v3":
			var body map[string]any
			json.NewDecoder(r.Body).Decode(&body)
			if body["label_type"] != float64(1) || body["date_type"] != float64(7) || body["duration_type"] != float64(6) {
				t.Errorf("search body %v", body)
			}
			reply(`{"business_data": [{"data": {"itemId": "7400000000000000001", "itemTitle": "露营咖啡", "playCount": 50000, "authorFansCount": 800}}]}`)
		default:
			w.WriteHeader(404)
		}
	}))
}

func fakePexels() *httptest.Server {
	return httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Write([]byte(`{"page": 1, "videos": [{"id": 7, "width": 1080, "height": 1920, "duration": 10, "url": "https://www.pexels.com/video/pour-coffee-7/",
			"user": {"name": "Anna"}, "video_files": [{"file_type": "video/mp4", "width": 1080, "height": 1920, "link": "https://videos.pexels.com/7.mp4"}]}]}`))
	}))
}

type env struct {
	t     *testing.T
	pool  *pgxpool.Pool
	bill  *billing.Service
	srv   *httptest.Server
	token string
	user  accounts.User
	vend  *vendors.Store
}

func setup(t *testing.T, tikKey string) *env {
	pool := dbtest.New(t)
	ctx := context.Background()
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	th, px := fakeTikHub(t), fakePexels()
	t.Cleanup(th.Close)
	t.Cleanup(px.Close)
	bill := billing.New(pool)
	key := make([]byte, 32)
	rand.Read(key)
	box, _ := secrets.New(key)
	vend := vendors.New(pool, box, providers.DBRecorder{DB: pool, Log: log})
	if _, err := vend.Update(ctx, vendors.TikHub, "test", vendors.Edit{Enabled: true, Base: th.URL, NewKey: tikKey}); err != nil {
		t.Fatal(err)
	}
	if _, err := vend.Update(ctx, vendors.Pexels, "test", vendors.Edit{Enabled: true, Base: px.URL, NewKey: "pk-test-key"}); err != nil {
		t.Fatal(err)
	}
	s := api.New(pool, bill, tasks.New(pool, bill, log), vend, log)
	srv := httptest.NewServer(api.Logged(log, s.Handler()))
	t.Cleanup(srv.Close)
	u, err := accounts.Create(ctx, pool, "测试店铺", 5, "")
	if err != nil {
		t.Fatal(err)
	}
	tok, err := accounts.NewToken(ctx, pool, u.ID, "")
	if err != nil {
		t.Fatal(err)
	}
	return &env{t, pool, bill, srv, tok, u, vend}
}

func (e *env) do(method, path string, body any, out any) int {
	e.t.Helper()
	var rd io.Reader
	if body != nil {
		b, _ := json.Marshal(body)
		rd = bytes.NewReader(b)
	}
	req, _ := http.NewRequest(method, e.srv.URL+path, rd)
	if e.token != "" {
		req.Header.Set("Authorization", "Bearer "+e.token)
	}
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		e.t.Fatal(err)
	}
	defer resp.Body.Close()
	raw, _ := io.ReadAll(resp.Body)
	if out != nil {
		if err := json.Unmarshal(raw, out); err != nil {
			e.t.Fatalf("%s %s: %v: %s", method, path, err, raw)
		}
	}
	return resp.StatusCode
}

func (e *env) exec(sql string) {
	e.t.Helper()
	if _, err := e.pool.Exec(context.Background(), sql); err != nil {
		e.t.Fatal(err)
	}
	e.bill.Invalidate()
}

type errResp struct {
	Error struct{ Code, Message string } `json:"error"`
}

func TestAuthAccountPricing(t *testing.T) {
	e := setup(t, "k")
	tok := e.token
	e.token = ""
	var er errResp
	if st := e.do("GET", "/v1/account", nil, &er); st != 401 || er.Error.Code != "unauthorized" {
		t.Fatalf("no token: %d %+v", st, er)
	}
	e.token = "ak_wrong"
	if st := e.do("GET", "/v1/account", nil, &er); st != 401 {
		t.Fatalf("bad token: %d", st)
	}
	e.token = tok

	var acc struct {
		Name     string             `json:"name"`
		Credits  int64              `json:"credits"`
		FreeLeft map[string]float64 `json:"free_left"`
	}
	if st := e.do("GET", "/v1/account", nil, &acc); st != 200 || acc.Name != "测试店铺" || acc.Credits != 5 || acc.FreeLeft["link_resolve"] != 100 {
		t.Fatalf("account %d %+v", st, acc)
	}
	var pr struct {
		CreditYuan float64 `json:"credit_yuan"`
		Items      []struct {
			Code    string  `json:"code"`
			Unit    string  `json:"unit"`
			Price   float64 `json:"price"`
			RoundUp bool    `json:"round_up"`
		} `json:"items"`
	}
	if st := e.do("GET", "/v1/pricing", nil, &pr); st != 200 || pr.CreditYuan != 0.1 {
		t.Fatalf("pricing %d %+v", st, pr)
	}
	found := false
	for _, it := range pr.Items {
		if it.Code == "analyze" {
			found = it.Price == 1 && it.Unit == "分钟" && it.RoundUp
		}
	}
	if !found {
		t.Fatalf("analyze price missing: %+v", pr.Items)
	}

	// Disabled account.
	e.exec(`update users set disabled = true`)
	if st := e.do("GET", "/v1/account", nil, &er); st != 403 || er.Error.Code != "account_disabled" {
		t.Fatalf("disabled: %d %+v", st, er)
	}
}

type resolveResp struct {
	Items []struct {
		Input string `json:"input"`
		OK    bool   `json:"ok"`
		Note  string `json:"note"`
		Video *struct {
			ID       string `json:"id"`
			Title    string `json:"title"`
			Download struct {
				URL     string            `json:"url"`
				Quality string            `json:"quality"`
				Headers map[string]string `json:"headers"`
			} `json:"download"`
		} `json:"video"`
		Error *struct{ Code, Message string } `json:"error"`
	} `json:"items"`
	CreditsUsed int64 `json:"credits_used"`
}

func TestLinkResolve(t *testing.T) {
	e := setup(t, "k")
	share := "7.43 复制打开抖音，看看【山野慢生活的作品】 https://v.douyin.com/iRxS8kQf/ 还有 https://www.douyin.com/video/7000000000000000005"
	var res resolveResp
	if st := e.do("POST", "/v1/link/resolve", map[string]any{"text": share}, &res); st != 200 {
		t.Fatalf("status %d", st)
	}
	if len(res.Items) != 2 || !res.Items[0].OK || res.Items[0].Video.ID != "7438291034567890123" ||
		res.Items[0].Video.Download.URL != "https://v3-dy.douyinvod.com/1080.mp4" || res.Items[0].Video.Download.Headers["Referer"] == "" {
		t.Fatalf("item 0: %+v", res.Items)
	}
	if res.Items[1].OK || res.Items[1].Error.Code != "gone" || !strings.Contains(res.Items[1].Error.Message, "已删除") {
		t.Fatalf("item 1: %+v", res.Items[1])
	}
	left := func() float64 {
		var acc struct {
			FreeLeft map[string]float64 `json:"free_left"`
		}
		e.do("GET", "/v1/account", nil, &acc)
		return acc.FreeLeft["link_resolve"]
	}
	if l := left(); l != 99 { // only the resolved work counts
		t.Fatalf("free left %v", l)
	}
	// Same work again (address refresh) within 24 h: not counted.
	e.do("POST", "/v1/link/resolve", map[string]any{"links": []string{"https://www.douyin.com/video/7438291034567890123"}}, &res)
	if l := left(); l != 99 || !res.Items[0].OK {
		t.Fatalf("refresh counted: %v", l)
	}

	// 原画质 at 1 credit each.
	e.do("POST", "/v1/link/resolve", map[string]any{"text": "https://v.douyin.com/iRxS8kQf/", "quality": "original"}, &res)
	if res.CreditsUsed != 1 || res.Items[0].Video.Download.Quality != "original" {
		t.Fatalf("original: %+v", res)
	}

	var er errResp
	if st := e.do("POST", "/v1/link/resolve", map[string]any{"text": "没有链接 https://example.com/a"}, &er); st != 400 || er.Error.Code != "no_links" {
		t.Fatalf("no links: %d %+v", st, er)
	}
	// Not enough credits for 原画质.
	e.exec(`update pricing_items set price_milli = 100000 where code = 'link_original'`)
	if st := e.do("POST", "/v1/link/resolve", map[string]any{"text": "https://v.douyin.com/iRxS8kQf/", "quality": "original"}, &er); st != 402 || er.Error.Code != "insufficient_credits" {
		t.Fatalf("insufficient: %d %+v", st, er)
	}
}

func TestSearch(t *testing.T) {
	e := setup(t, "k")
	type sr struct {
		Items []struct {
			ID      string                    `json:"id"`
			Source  string                    `json:"source"`
			Tags    []string                  `json:"tags"`
			License *struct{ Name string }    `json:"license"`
			Author  struct{ Followers int64 } `json:"author"`
		} `json:"items"`
		Cached bool `json:"cached"`
	}
	q := map[string]any{"query": "露营咖啡", "days": 7, "label": "low_fans", "duration": "15-60"}
	var r sr
	if st := e.do("POST", "/v1/videos/search", q, &r); st != 200 || len(r.Items) != 1 || r.Items[0].Tags[0] != "低粉爆款" || r.Items[0].Author.Followers != 800 || r.Cached {
		t.Fatalf("douyin %d %+v", st, r)
	}
	e.do("POST", "/v1/videos/search", q, &r)
	if !r.Cached {
		t.Fatal("second search not cached")
	}
	if st := e.do("POST", "/v1/videos/search", map[string]any{"source": "stock", "query": "咖啡", "orientation": "portrait"}, &r); st != 200 ||
		len(r.Items) != 1 || r.Items[0].Source != "pexels" || r.Items[0].License == nil {
		t.Fatalf("stock %d %+v", st, r)
	}
	var er errResp
	if st := e.do("POST", "/v1/videos/search", map[string]any{"query": "x", "label": "nope"}, &er); st != 400 {
		t.Fatalf("bad filter %d", st)
	}
	// Daily limit reached (2 searches done, the cached one free).
	e.exec(`update pricing_items set free_daily = 2 where code = 'video_search'`)
	if st := e.do("POST", "/v1/videos/search", map[string]any{"query": "新的词"}, &er); st != 429 || er.Error.Code != "daily_limit" {
		t.Fatalf("limit %d %+v", st, er)
	}
}

func TestUnconfiguredAndUnknown(t *testing.T) {
	e := setup(t, "") // no TikHub key
	var er errResp
	if st := e.do("POST", "/v1/link/resolve", map[string]any{"text": "https://v.douyin.com/a/"}, &er); st != 503 || er.Error.Code != "service_unavailable" {
		t.Fatalf("unconfigured %d %+v", st, er)
	}
	if st := e.do("POST", "/v1/voice/synthesize", map[string]any{}, &er); st != 501 || er.Error.Code != "not_implemented" {
		t.Fatalf("not implemented %d", st)
	}
	if st := e.do("GET", "/v1/tasks/t_nope", nil, &er); st != 404 {
		t.Fatalf("task 404: %d", st)
	}
	if st := e.do("GET", "/v1/nothing", nil, &er); st != 404 {
		t.Fatalf("404: %d", st)
	}
}
