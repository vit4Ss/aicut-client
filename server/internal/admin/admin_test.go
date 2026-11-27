package admin_test

import (
	"context"
	"crypto/rand"
	"io"
	"log/slog"
	"net/http"
	"net/http/cookiejar"
	"net/http/httptest"
	"net/url"
	"regexp"
	"strconv"
	"strings"
	"testing"

	"aicut/server/internal/accounts"
	"aicut/server/internal/admin"
	"aicut/server/internal/billing"
	"aicut/server/internal/dbtest"
	"aicut/server/internal/secrets"
	"aicut/server/internal/tasks"
	"aicut/server/internal/vendors"
)

var csrfRe = regexp.MustCompile(`name="csrf" value="([^"]+)"`)
var tokenRe = regexp.MustCompile(`ak_[A-Za-z0-9_-]{20,}`)

func TestAdminFlow(t *testing.T) {
	pool := dbtest.New(t)
	ctx := context.Background()
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	bill := billing.New(pool)
	key := make([]byte, 32)
	rand.Read(key)
	box, _ := secrets.New(key)
	a := &admin.Admin{DB: pool, Bill: bill, Queue: tasks.New(pool, bill, log), Log: log, Vendors: vendors.New(pool, box, nil)}
	const pexKey = "pexels-secret-abcd1234"
	px := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") != pexKey {
			w.WriteHeader(http.StatusUnauthorized)
			return
		}
		w.Write([]byte(`{"page": 1, "videos": []}`))
	}))
	defer px.Close()
	srv := httptest.NewServer(a.Handler())
	defer srv.Close()
	if err := admin.CreateAdmin(ctx, pool, "boss", "short"); err == nil {
		t.Fatal("short password accepted")
	}
	if err := admin.CreateAdmin(ctx, pool, "boss", "correct-horse-battery"); err != nil {
		t.Fatal(err)
	}
	jar, _ := cookiejar.New(nil)
	c := &http.Client{Jar: jar}
	get := func(path string) string {
		resp, err := c.Get(srv.URL + path)
		if err != nil {
			t.Fatal(err)
		}
		defer resp.Body.Close()
		b, _ := io.ReadAll(resp.Body)
		return string(b)
	}
	post := func(path string, form url.Values) (int, string) {
		resp, err := c.PostForm(srv.URL+path, form)
		if err != nil {
			t.Fatal(err)
		}
		defer resp.Body.Close()
		b, _ := io.ReadAll(resp.Body)
		return resp.StatusCode, string(b)
	}

	if page := get("/admin/pricing"); !strings.Contains(page, `name="password"`) {
		t.Fatal("not redirected to login")
	}
	if _, page := post("/admin/login", url.Values{"username": {"boss"}, "password": {"wrong-password"}}); !strings.Contains(page, "用户名或密码不对") {
		t.Fatal("wrong password not rejected")
	}
	if _, page := post("/admin/login", url.Values{"username": {"boss"}, "password": {"correct-horse-battery"}}); !strings.Contains(page, "AI 分析素材") {
		t.Fatalf("login did not land on pricing: %.300s", page)
	}
	page := get("/admin/pricing")
	m := csrfRe.FindStringSubmatch(page)
	if m == nil {
		t.Fatal("no csrf on page")
	}
	csrf := m[1]

	edit := url.Values{"name": {"AI 分析素材"}, "unit": {"分钟"}, "price": {"1.5"}, "min_charge": {"1"}, "free_daily": {"0"}, "round_up": {"1"}, "enabled": {"1"}}
	if st, _ := post("/admin/pricing/analyze", edit); st != http.StatusForbidden {
		t.Fatalf("post without csrf: %d", st)
	}
	edit.Set("csrf", csrf)
	if _, page := post("/admin/pricing/analyze", edit); !strings.Contains(page, "已保存") {
		t.Fatalf("save: %.300s", page)
	}
	if it, _ := bill.Item(ctx, "analyze"); it.PriceMilli != 1500 {
		t.Fatalf("price %d", it.PriceMilli)
	}

	// New user → token shown once, and it works.
	_, page = post("/admin/users", url.Values{"csrf": {csrf}, "name": {"RIDGE 户外旗舰店"}, "credits": {""}})
	tok := tokenRe.FindString(page)
	if tok == "" {
		t.Fatalf("no token shown: %.300s", page)
	}
	u, err := accounts.Authenticate(ctx, pool, tok)
	if err != nil || u.Credits != 100 { // signup bonus
		t.Fatalf("token: %+v %v", u, err)
	}
	_, page = post("/admin/users/"+itoa(u.ID)+"/adjust", url.Values{"csrf": {csrf}, "amount": {"-30"}, "note": {"测试扣减"}})
	if !strings.Contains(page, "余额 70") {
		t.Fatalf("adjust: %.300s", page)
	}
	if page := get("/admin/logs"); !strings.Contains(page, "调整积分") || !strings.Contains(page, "改价格") {
		t.Fatal("audit log missing entries")
	}
	if page := get("/admin/costs"); !strings.Contains(page, "未配置") {
		t.Fatal("costs page")
	}

	// 服务商: the key goes in encrypted, the page only ever shows the last 4 characters.
	if page := get("/admin/vendors"); !strings.Contains(page, "TikHub") || !strings.Contains(page, "未配置") {
		t.Fatalf("vendors page: %.300s", page)
	}
	if _, page := post("/admin/vendors/pexels", url.Values{"csrf": {csrf}, "base": {"ftp://x"}, "key": {pexKey}, "enabled": {"1"}}); !strings.Contains(page, "接口地址要填完整的网址") {
		t.Fatalf("bad base accepted: %.300s", page)
	}
	_, page = post("/admin/vendors/pexels", url.Values{"csrf": {csrf}, "base": {px.URL}, "key": {" " + pexKey + " "}, "enabled": {"1"}})
	if !strings.Contains(page, "已保存") || !strings.Contains(page, "尾号 1234") || strings.Contains(page, pexKey) {
		t.Fatalf("save key: %.500s", page)
	}
	var sealed []byte
	if err := pool.QueryRow(ctx, `select api_key from vendor_settings where name = 'pexels'`).Scan(&sealed); err != nil || strings.Contains(string(sealed), "secret") {
		t.Fatalf("stored in clear: %v", err)
	}
	if _, page := post("/admin/vendors/pexels/test", url.Values{"csrf": {csrf}}); !strings.Contains(page, "Key 可用") {
		t.Fatalf("test: %.300s", page)
	}
	if _, page := post("/admin/vendors/pexels", url.Values{"csrf": {csrf}, "base": {px.URL}, "key": {"wrong-key-9999"}, "enabled": {"1"}}); !strings.Contains(page, "尾号 9999") {
		t.Fatalf("replace key: %.300s", page)
	}
	if _, page := post("/admin/vendors/pexels/test", url.Values{"csrf": {csrf}}); !strings.Contains(page, "不认这个 Key") {
		t.Fatalf("bad key test: %.300s", page)
	}
	if page := get("/admin/logs"); !strings.Contains(page, "改服务商") || strings.Contains(page, pexKey) || strings.Contains(page, "wrong-key") {
		t.Fatal("vendor audit log")
	}
	if page := get("/admin/costs"); !strings.Contains(page, "Pexels <span class=\"pos\">可用") {
		t.Fatalf("costs vendor status: %.2000s", page)
	}
	if page := get("/admin/tasks"); !strings.Contains(page, "没有任务") {
		t.Fatal("tasks page")
	}
}

func itoa(n int64) string { return strconv.FormatInt(n, 10) }
