package admin_test

import (
	"bytes"
	"context"
	"crypto/rand"
	"encoding/json"
	"io"
	"log/slog"
	"net/http"
	"net/http/cookiejar"
	"net/http/httptest"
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

var tokenRe = regexp.MustCompile(`^ak_[A-Za-z0-9_-]{20,}$`)

type client struct {
	t    *testing.T
	base string
	http *http.Client
	csrf string
}

// do sends a JSON request and returns the status and the raw body.
func (c *client) do(method, path string, body any) (int, string) {
	c.t.Helper()
	var rd io.Reader
	if body != nil {
		b, _ := json.Marshal(body)
		rd = bytes.NewReader(b)
	}
	req, _ := http.NewRequest(method, c.base+path, rd)
	if body != nil {
		req.Header.Set("Content-Type", "application/json")
	}
	if c.csrf != "" {
		req.Header.Set("X-CSRF-Token", c.csrf)
	}
	resp, err := c.http.Do(req)
	if err != nil {
		c.t.Fatal(err)
	}
	defer resp.Body.Close()
	b, _ := io.ReadAll(resp.Body)
	return resp.StatusCode, string(b)
}

// json sends a request that must succeed and decodes the answer into out.
func (c *client) json(method, path string, body, out any) string {
	c.t.Helper()
	st, raw := c.do(method, path, body)
	if st != http.StatusOK {
		c.t.Fatalf("%s %s: %d %s", method, path, st, raw)
	}
	if out != nil {
		if err := json.Unmarshal([]byte(raw), out); err != nil {
			c.t.Fatalf("%s %s: %v in %s", method, path, err, raw)
		}
	}
	return raw
}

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
	c := &client{t: t, base: srv.URL, http: &http.Client{Jar: jar}}

	// Sign in.
	if st, body := c.do("GET", "/admin/api/me", nil); st != http.StatusOK || !strings.Contains(body, `"username":""`) {
		t.Fatalf("me before login: %d %s", st, body)
	}
	if st, _ := c.do("GET", "/admin/api/dashboard", nil); st != http.StatusUnauthorized {
		t.Fatalf("dashboard before login: %d", st)
	}
	if st, body := c.do("POST", "/admin/api/login", map[string]string{"username": "boss", "password": "wrong-password"}); st != http.StatusUnauthorized || !strings.Contains(body, "用户名或密码不对") {
		t.Fatalf("wrong password: %d %s", st, body)
	}
	var me struct{ Username, CSRF string }
	c.json("POST", "/admin/api/login", map[string]string{"username": "boss", "password": "correct-horse-battery"}, &me)
	if me.Username != "boss" || me.CSRF == "" {
		t.Fatalf("login: %+v", me)
	}
	c.json("GET", "/admin/api/me", nil, &me)

	// Prices: changes need the CSRF header; the change log says what changed in words.
	edit := map[string]any{"name": "AI 分析素材", "unit": "分钟", "price": 1.5, "min_charge": 1, "free_daily": 0, "round_up": true, "enabled": true}
	if st, _ := c.do("PUT", "/admin/api/pricing/analyze", edit); st != http.StatusForbidden {
		t.Fatalf("put without csrf: %d", st)
	}
	c.csrf = me.CSRF
	if body := c.json("PUT", "/admin/api/pricing/analyze", edit, nil); !strings.Contains(body, "已保存") {
		t.Fatalf("save: %s", body)
	}
	if it, _ := bill.Item(ctx, "analyze"); it.PriceMilli != 1500 {
		t.Fatalf("price %d", it.PriceMilli)
	}
	if st, _ := c.do("PUT", "/admin/api/pricing/nope", edit); st != http.StatusNotFound {
		t.Fatalf("unknown item: %d", st)
	}
	var pricing struct {
		Items   []struct{ Code string }
		Changes []struct{ Diff []string }
		Rules   struct {
			SignupBonus int64 `json:"signup_bonus"`
		}
	}
	c.json("GET", "/admin/api/pricing", nil, &pricing)
	if len(pricing.Items) == 0 || len(pricing.Changes) != 1 || strings.Join(pricing.Changes[0].Diff, "；") != "单价 1 → 1.5 积分" {
		t.Fatalf("pricing: %+v", pricing)
	}
	if st, body := c.do("PUT", "/admin/api/settings", map[string]any{"credit_yuan": 0, "signup_bonus": 100, "usd_cny": 7}); st != http.StatusBadRequest {
		t.Fatalf("bad rules accepted: %d %s", st, body)
	}

	// New user → token shown once, and it works.
	var nt struct {
		User  struct{ ID int64 }
		Token string
	}
	c.json("POST", "/admin/api/users", map[string]any{"name": "RIDGE 户外旗舰店", "credits": nil}, &nt)
	if !tokenRe.MatchString(nt.Token) {
		t.Fatalf("token %q", nt.Token)
	}
	u, err := accounts.Authenticate(ctx, pool, nt.Token)
	if err != nil || u.Credits != 100 { // signup bonus
		t.Fatalf("token: %+v %v", u, err)
	}
	uid := strconv.FormatInt(u.ID, 10)
	if body := c.json("POST", "/admin/api/users/"+uid+"/adjust", map[string]any{"amount": -30, "note": "测试扣减"}, nil); !strings.Contains(body, "余额 70") {
		t.Fatalf("adjust: %s", body)
	}
	if st, _ := c.do("POST", "/admin/api/users/"+uid+"/adjust", map[string]any{"amount": 0, "note": "x"}); st != http.StatusBadRequest {
		t.Fatalf("zero adjust: %d", st)
	}
	c.json("PUT", "/admin/api/users/"+uid+"/disabled", map[string]any{"disabled": true}, nil)
	if _, err := accounts.Authenticate(ctx, pool, nt.Token); err == nil {
		t.Fatal("disabled user still signs in")
	}
	c.json("PUT", "/admin/api/users/"+uid+"/disabled", map[string]any{"disabled": false}, nil)
	c.json("PUT", "/admin/api/users/"+uid+"/plan", map[string]any{"plan": "专业版", "expires": "2027-03-01"}, nil)
	var detail struct {
		User struct {
			Plan        string
			PlanExpires string `json:"plan_expires"`
		}
		Tokens []struct{ ID int64 }
		Ledger []struct {
			Kind     string
			ItemName string `json:"item_name"`
		}
	}
	c.json("GET", "/admin/api/users/"+uid, nil, &detail)
	if detail.User.PlanExpires != "2027-03-01" || len(detail.Tokens) != 1 || len(detail.Ledger) != 2 {
		t.Fatalf("user detail: %+v", detail)
	}
	c.json("POST", "/admin/api/users/"+uid+"/tokens/"+strconv.FormatInt(detail.Tokens[0].ID, 10)+"/revoke", nil, nil)
	if _, err := accounts.Authenticate(ctx, pool, nt.Token); err == nil {
		t.Fatal("revoked token still works")
	}
	if st, _ := c.do("GET", "/admin/api/users/999999", nil); st != http.StatusNotFound {
		t.Fatalf("missing user: %d", st)
	}
	var users struct{ Users []struct{ Name string } }
	c.json("GET", "/admin/api/users?q=RIDGE", nil, &users)
	if len(users.Users) != 1 {
		t.Fatalf("search: %+v", users)
	}

	// 服务商: the key goes in encrypted, the API only ever shows the last 4 characters.
	var vend struct {
		Vendors []struct {
			Name, Title, Status string
			KeyHint             string `json:"key_hint"`
		}
	}
	c.json("GET", "/admin/api/vendors", nil, &vend)
	if len(vend.Vendors) != 3 || vend.Vendors[0].Title != "TikHub" || vend.Vendors[0].Status != "未配置" || vend.Vendors[2].Name != "model" {
		t.Fatalf("vendors: %+v", vend)
	}
	if st, body := c.do("PUT", "/admin/api/vendors/pexels", map[string]any{"base": "ftp://x", "key": pexKey, "enabled": true}); st != http.StatusBadRequest || !strings.Contains(body, "接口地址要填完整的网址") {
		t.Fatalf("bad base accepted: %d %s", st, body)
	}
	if body := c.json("PUT", "/admin/api/vendors/pexels", map[string]any{"base": px.URL, "key": " " + pexKey + " ", "enabled": true}, nil); !strings.Contains(body, "已保存") {
		t.Fatalf("save key: %s", body)
	}
	raw := c.json("GET", "/admin/api/vendors", nil, &vend)
	if vend.Vendors[1].KeyHint != "1234" || vend.Vendors[1].Status != "可用" || strings.Contains(raw, pexKey) {
		t.Fatalf("vendors after save: %s", raw)
	}
	var sealed []byte
	if err := pool.QueryRow(ctx, `select api_key from vendor_settings where name = 'pexels'`).Scan(&sealed); err != nil || strings.Contains(string(sealed), "secret") {
		t.Fatalf("stored in clear: %v", err)
	}
	var test struct {
		OK      bool
		Message string
	}
	c.json("POST", "/admin/api/vendors/pexels/test", nil, &test)
	if !test.OK || !strings.Contains(test.Message, "Key 可用") {
		t.Fatalf("test: %+v", test)
	}
	c.json("PUT", "/admin/api/vendors/pexels", map[string]any{"base": px.URL, "key": "wrong-key-9999", "enabled": true}, nil)
	c.json("POST", "/admin/api/vendors/pexels/test", nil, &test)
	if test.OK || !strings.Contains(test.Message, "不认这个 Key") {
		t.Fatalf("bad key test: %+v", test)
	}

	// AI 模型: extra settings go with the key; without a model name it is not ready.
	c.json("PUT", "/admin/api/vendors/model", map[string]any{"base": px.URL, "key": "mk-model-key-5678", "enabled": true, "options": map[string]string{"price_in": "0.5"}}, nil)
	c.json("GET", "/admin/api/vendors", nil, &vend)
	if vend.Vendors[2].Status != "还没填「看画面的模型」" {
		t.Fatalf("model without a model name: %+v", vend.Vendors[2])
	}
	if body := c.json("PUT", "/admin/api/vendors/model", map[string]any{"base": px.URL, "enabled": true, "options": map[string]string{"vision_model": "qwen3-vl-plus", "price_in": "0.5", "bogus": "x"}}, nil); !strings.Contains(body, "看画面的模型改成 qwen3-vl-plus") {
		t.Fatalf("model save: %s", body)
	}
	raw = c.json("GET", "/admin/api/vendors", nil, &vend)
	if vend.Vendors[2].Status != "可用" || !strings.Contains(raw, `"vision_model":"qwen3-vl-plus"`) || strings.Contains(raw, "bogus") || strings.Contains(raw, "mk-model-key") {
		t.Fatalf("model after save: %s", raw)
	}

	// Change log, costs, tasks, overview.
	logs := c.json("GET", "/admin/api/logs", nil, nil)
	for _, want := range []string{"调整积分", "改价格", "改服务商", "停用账号", "作废令牌", "登录"} {
		if !strings.Contains(logs, want) {
			t.Errorf("log has no %s", want)
		}
	}
	if strings.Contains(logs, pexKey) || strings.Contains(logs, "wrong-key") {
		t.Fatal("key in the change log")
	}
	var fin struct {
		Series  []struct{ Day string }
		Credits int64
	}
	c.json("GET", "/admin/api/costs?days=7", nil, &fin)
	if len(fin.Series) != 7 {
		t.Fatalf("costs: %+v", fin)
	}
	var tl struct{ Tasks []any }
	c.json("GET", "/admin/api/tasks?status=failed", nil, &tl)
	if tl.Tasks == nil || len(tl.Tasks) != 0 {
		t.Fatalf("tasks: %+v", tl)
	}
	var ov struct {
		Users   int64
		Finance struct{ Series []any }
		Logs    []struct{ Action string }
	}
	c.json("GET", "/admin/api/dashboard", nil, &ov)
	if ov.Users != 1 || len(ov.Finance.Series) != 14 || len(ov.Logs) == 0 {
		t.Fatalf("dashboard: %+v", ov)
	}
	for _, l := range ov.Logs {
		if l.Action == "登录" {
			t.Fatal("dashboard lists logins")
		}
	}

	// The app: every page path gets the app (or the "not built" note), unknown files and API paths are 404.
	for _, p := range []string{"/admin/", "/admin/users/1", "/admin/dashboard"} {
		st, body := c.do("GET", p, nil)
		if !(st == http.StatusOK && strings.Contains(body, `<div id="app">`)) && !(st == http.StatusServiceUnavailable && strings.Contains(body, "npm run build")) {
			t.Errorf("%s: %d %.200s", p, st, body)
		}
	}
	for _, p := range []string{"/admin/assets/nope.js", "/admin/api/nope"} {
		if st, _ := c.do("GET", p, nil); st != http.StatusNotFound {
			t.Errorf("%s: %d", p, st)
		}
	}
	resp, err := c.http.Get(srv.URL + "/admin/")
	if err != nil {
		t.Fatal(err)
	}
	resp.Body.Close()
	if !strings.Contains(resp.Header.Get("Content-Security-Policy"), "script-src 'self'") {
		t.Fatal("csp")
	}

	// Sign out.
	c.json("POST", "/admin/api/logout", nil, nil)
	if st, body := c.do("GET", "/admin/api/me", nil); st != http.StatusOK || !strings.Contains(body, `"username":""`) {
		t.Fatalf("me after logout: %d %s", st, body)
	}
	if st, _ := c.do("GET", "/admin/api/users", nil); st != http.StatusUnauthorized {
		t.Fatalf("users after logout: %d", st)
	}
}
