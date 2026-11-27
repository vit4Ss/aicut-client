// Package admin is the 管理后台: prices, credit rules, users and credits, tasks, costs, the change log.
// Server-rendered pages; session cookie (HttpOnly, SameSite=Strict) plus a CSRF token on every form.
package admin

import (
	"context"
	"crypto/rand"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"html/template"
	"log/slog"
	"math"
	"net"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/jackc/pgx/v5/pgxpool"
	"golang.org/x/crypto/bcrypt"

	"aicut/server/internal/accounts"
	"aicut/server/internal/billing"
	"aicut/server/internal/tasks"
	"aicut/server/internal/vendors"
)

const cookieName = "aicut_admin"

var dummyHash, _ = bcrypt.GenerateFromPassword([]byte("not-a-real-password"), bcrypt.DefaultCost)

type Admin struct {
	DB     *pgxpool.Pool
	Bill   *billing.Service
	Queue  *tasks.Queue
	Log    *slog.Logger
	Secure bool // Secure cookie (served over HTTPS)
	// Provider keys and addresses (「服务商」 page). Keys are write-only here: the page shows the last 4 characters.
	Vendors *vendors.Store

	fails sync.Map // ip → *failures
}

type session struct {
	AdminID  int64
	Username string
	CSRF     string
}

type failures struct {
	mu    sync.Mutex
	n     int
	first time.Time
}

// CreateAdmin adds (or resets the password of) an admin account. Used from the command line.
func CreateAdmin(ctx context.Context, pool *pgxpool.Pool, username, password string) error {
	if username == "" || len(password) < 10 {
		return errors.New("用户名不能为空，密码至少 10 位")
	}
	h, err := bcrypt.GenerateFromPassword([]byte(password), bcrypt.DefaultCost)
	if err != nil {
		return err
	}
	_, err = pool.Exec(ctx, `insert into admins (username, password_hash) values ($1, $2)
		on conflict (username) do update set password_hash = excluded.password_hash`, username, string(h))
	if err == nil {
		pool.Exec(ctx, `delete from admin_sessions where admin_id = (select id from admins where username = $1)`, username)
	}
	return err
}

func (a *Admin) Handler() http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /admin", func(w http.ResponseWriter, r *http.Request) {
		http.Redirect(w, r, "/admin/pricing", http.StatusSeeOther)
	})
	mux.HandleFunc("GET /admin/{$}", func(w http.ResponseWriter, r *http.Request) {
		http.Redirect(w, r, "/admin/pricing", http.StatusSeeOther)
	})
	mux.HandleFunc("GET /admin/login", a.loginPage)
	mux.HandleFunc("POST /admin/login", a.login)
	mux.Handle("POST /admin/logout", a.require(a.logout))
	mux.Handle("GET /admin/pricing", a.require(a.pricingPage))
	mux.Handle("POST /admin/pricing/{code}", a.require(a.pricingSave))
	mux.Handle("POST /admin/settings", a.require(a.settingsSave))
	mux.Handle("GET /admin/users", a.require(a.usersPage))
	mux.Handle("POST /admin/users", a.require(a.userCreate))
	mux.Handle("GET /admin/users/{id}", a.require(a.userPage))
	mux.Handle("POST /admin/users/{id}/adjust", a.require(a.userAdjust))
	mux.Handle("POST /admin/users/{id}/plan", a.require(a.userPlan))
	mux.Handle("POST /admin/users/{id}/disabled", a.require(a.userDisabled))
	mux.Handle("POST /admin/users/{id}/token", a.require(a.userToken))
	mux.Handle("POST /admin/users/{id}/tokens/{tid}/revoke", a.require(a.userRevoke))
	mux.Handle("GET /admin/tasks", a.require(a.tasksPage))
	mux.Handle("POST /admin/tasks/{id}/cancel", a.require(a.taskCancel))
	mux.Handle("GET /admin/costs", a.require(a.costsPage))
	mux.Handle("GET /admin/logs", a.require(a.logsPage))
	mux.Handle("GET /admin/vendors", a.require(a.vendorsPage))
	mux.Handle("POST /admin/vendors/{name}", a.require(a.vendorSave))
	mux.Handle("POST /admin/vendors/{name}/test", a.require(a.vendorTest))
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		h := w.Header()
		h.Set("X-Frame-Options", "DENY")
		h.Set("X-Content-Type-Options", "nosniff")
		h.Set("Referrer-Policy", "no-referrer")
		h.Set("Cache-Control", "no-store")
		h.Set("Content-Security-Policy", "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'")
		mux.ServeHTTP(w, r)
	})
}

func hashToken(t string) []byte {
	h := sha256.Sum256([]byte(t))
	return h[:]
}

func randToken(n int) string {
	b := make([]byte, n)
	rand.Read(b)
	return base64.RawURLEncoding.EncodeToString(b)
}

func (a *Admin) current(r *http.Request) (session, bool) {
	c, err := r.Cookie(cookieName)
	if err != nil || c.Value == "" {
		return session{}, false
	}
	var s session
	err = a.DB.QueryRow(r.Context(), `select a.id, a.username, s.csrf from admin_sessions s join admins a on a.id = s.admin_id
		where s.token_hash = $1 and s.expires_at > now()`, hashToken(c.Value)).Scan(&s.AdminID, &s.Username, &s.CSRF)
	return s, err == nil
}

// require: logged-in admin; POST forms must carry the session's CSRF token.
func (a *Admin) require(h func(http.ResponseWriter, *http.Request, session)) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		s, ok := a.current(r)
		if !ok {
			if r.Method == http.MethodGet {
				http.Redirect(w, r, "/admin/login", http.StatusSeeOther)
			} else {
				http.Error(w, "请先登录", http.StatusForbidden)
			}
			return
		}
		if r.Method == http.MethodPost {
			r.Body = http.MaxBytesReader(w, r.Body, 1<<20)
			if err := r.ParseForm(); err != nil || subtle.ConstantTimeCompare([]byte(r.PostFormValue("csrf")), []byte(s.CSRF)) != 1 {
				http.Error(w, "页面已过期，请刷新后重试", http.StatusForbidden)
				return
			}
		}
		h(w, r, s)
	})
}

func clientIP(r *http.Request) string {
	host, _, err := net.SplitHostPort(r.RemoteAddr)
	if err != nil {
		host = r.RemoteAddr
	}
	// Behind Caddy on the same host: trust the first X-Forwarded-For hop.
	if ip := net.ParseIP(host); ip != nil && (ip.IsLoopback() || ip.IsPrivate()) {
		if xf := r.Header.Get("X-Forwarded-For"); xf != "" {
			return strings.TrimSpace(strings.Split(xf, ",")[0])
		}
	}
	return host
}

func (a *Admin) loginPage(w http.ResponseWriter, r *http.Request) {
	a.render(w, "login", session{}, map[string]any{"Msg": r.URL.Query().Get("msg")})
}

func (a *Admin) login(w http.ResponseWriter, r *http.Request) {
	r.Body = http.MaxBytesReader(w, r.Body, 64<<10)
	if err := r.ParseForm(); err != nil {
		http.Error(w, "bad form", http.StatusBadRequest)
		return
	}
	ip := clientIP(r)
	fv, _ := a.fails.LoadOrStore(ip, &failures{})
	f := fv.(*failures)
	f.mu.Lock()
	if time.Since(f.first) > 15*time.Minute {
		f.n, f.first = 0, time.Now()
	}
	blocked := f.n >= 5
	f.mu.Unlock()
	if blocked {
		a.render(w, "login", session{}, map[string]any{"Msg": "尝试次数太多，15 分钟后再试"})
		return
	}
	user, pass := r.PostFormValue("username"), r.PostFormValue("password")
	var id int64
	var hash string
	err := a.DB.QueryRow(r.Context(), `select id, password_hash from admins where username = $1`, user).Scan(&id, &hash)
	if err == nil {
		err = bcrypt.CompareHashAndPassword([]byte(hash), []byte(pass))
	} else {
		bcrypt.CompareHashAndPassword(dummyHash, []byte(pass)) // same timing for unknown users
	}
	if err != nil {
		f.mu.Lock()
		if f.n == 0 {
			f.first = time.Now()
		}
		f.n++
		f.mu.Unlock()
		a.Log.Warn("admin login failed", "user", user, "ip", ip)
		a.render(w, "login", session{}, map[string]any{"Msg": "用户名或密码不对"})
		return
	}
	a.fails.Delete(ip)
	tok, csrf := randToken(32), randToken(16)
	ctx := r.Context()
	a.DB.Exec(ctx, `delete from admin_sessions where expires_at < now()`)
	if _, err := a.DB.Exec(ctx, `insert into admin_sessions (token_hash, admin_id, csrf, expires_at) values ($1, $2, $3, now() + interval '12 hours')`,
		hashToken(tok), id, csrf); err != nil {
		a.fail(w, err)
		return
	}
	a.DB.Exec(ctx, `update admins set last_login_at = now() where id = $1`, id)
	a.audit(ctx, id, "登录", ip, nil)
	http.SetCookie(w, &http.Cookie{Name: cookieName, Value: tok, Path: "/admin", MaxAge: 12 * 3600, HttpOnly: true, Secure: a.Secure, SameSite: http.SameSiteStrictMode})
	http.Redirect(w, r, "/admin/pricing", http.StatusSeeOther)
}

func (a *Admin) logout(w http.ResponseWriter, r *http.Request, s session) {
	if c, err := r.Cookie(cookieName); err == nil {
		a.DB.Exec(r.Context(), `delete from admin_sessions where token_hash = $1`, hashToken(c.Value))
	}
	http.SetCookie(w, &http.Cookie{Name: cookieName, Value: "", Path: "/admin", MaxAge: -1, HttpOnly: true, Secure: a.Secure, SameSite: http.SameSiteStrictMode})
	http.Redirect(w, r, "/admin/login", http.StatusSeeOther)
}

func (a *Admin) audit(ctx context.Context, adminID int64, action, target string, detail any) {
	var raw []byte
	if detail != nil {
		raw, _ = json.Marshal(detail)
	}
	if _, err := a.DB.Exec(context.WithoutCancel(ctx), `insert into admin_logs (admin_id, action, target, detail) values ($1, $2, $3, $4)`,
		adminID, action, target, raw); err != nil {
		a.Log.Error("admin audit", "err", err)
	}
}

func (a *Admin) fail(w http.ResponseWriter, err error) {
	a.Log.Error("admin", "err", err)
	http.Error(w, "出错了："+err.Error(), http.StatusInternalServerError)
}

func back(w http.ResponseWriter, r *http.Request, path, msg string) {
	if msg != "" {
		path += "?msg=" + url.QueryEscape(msg)
	}
	http.Redirect(w, r, path, http.StatusSeeOther)
}

// ---- prices and credit rules

type priceRow struct {
	billing.Item
	PriceText string
}

func priceText(milli int64) string {
	return strconv.FormatFloat(float64(milli)/1000, 'f', -1, 64)
}

func parsePrice(s string) (int64, error) {
	f, err := strconv.ParseFloat(strings.TrimSpace(s), 64)
	if err != nil || f < 0 || f > 1e6 || math.IsNaN(f) {
		return 0, errors.New("单价要是 0 或正数")
	}
	return int64(math.Round(f * 1000)), nil
}

type priceChange struct {
	Code      string
	Admin     string
	Before    string
	After     string
	CreatedAt time.Time
}

func (a *Admin) pricingPage(w http.ResponseWriter, r *http.Request, s session) {
	ctx := r.Context()
	a.Bill.Invalidate()
	items, err := a.Bill.Items(ctx)
	if err != nil {
		a.fail(w, err)
		return
	}
	rows := make([]priceRow, len(items))
	for i, it := range items {
		rows[i] = priceRow{it, priceText(it.PriceMilli)}
	}
	var changes []priceChange
	cr, err := a.DB.Query(ctx, `select c.code, coalesce(a.username, ''), coalesce(c.before::text, ''), c.after::text, c.created_at
		from pricing_changes c left join admins a on a.id = c.admin_id order by c.id desc limit 30`)
	if err != nil {
		a.fail(w, err)
		return
	}
	for cr.Next() {
		var c priceChange
		if err := cr.Scan(&c.Code, &c.Admin, &c.Before, &c.After, &c.CreatedAt); err != nil {
			cr.Close()
			a.fail(w, err)
			return
		}
		changes = append(changes, c)
	}
	cr.Close()
	a.render(w, "pricing", s, map[string]any{
		"Items":       rows,
		"Changes":     changes,
		"CreditYuan":  billing.GetSetting(ctx, a.DB, "credit_yuan", 0.1),
		"SignupBonus": billing.GetSetting[int64](ctx, a.DB, "signup_bonus", 0),
		"UsdCny":      billing.GetSetting(ctx, a.DB, "usd_cny", 7.2),
		"Msg":         r.URL.Query().Get("msg"),
	})
}

func (a *Admin) pricingSave(w http.ResponseWriter, r *http.Request, s session) {
	code := r.PathValue("code")
	price, err := parsePrice(r.PostFormValue("price"))
	if err != nil {
		back(w, r, "/admin/pricing", err.Error())
		return
	}
	minCharge, err1 := strconv.ParseInt(strings.TrimSpace(r.PostFormValue("min_charge")), 10, 64)
	freeDaily, err2 := strconv.Atoi(strings.TrimSpace(r.PostFormValue("free_daily")))
	if err1 != nil || err2 != nil {
		back(w, r, "/admin/pricing", "最低收费、每天免费数量要填整数")
		return
	}
	e := billing.ItemEdit{
		Name:       strings.TrimSpace(r.PostFormValue("name")),
		Unit:       strings.TrimSpace(r.PostFormValue("unit")),
		PriceMilli: price,
		MinCharge:  minCharge,
		FreeDaily:  freeDaily,
		RoundUp:    r.PostFormValue("round_up") == "1",
		Enabled:    r.PostFormValue("enabled") == "1",
	}
	if err := a.Bill.UpdateItem(r.Context(), s.AdminID, code, e); err != nil {
		back(w, r, "/admin/pricing", err.Error())
		return
	}
	a.audit(r.Context(), s.AdminID, "改价格", code, e)
	back(w, r, "/admin/pricing", "已保存「"+e.Name+"」，客户端 5 分钟内更新")
}

func (a *Admin) settingsSave(w http.ResponseWriter, r *http.Request, s session) {
	yuan, err1 := strconv.ParseFloat(strings.TrimSpace(r.PostFormValue("credit_yuan")), 64)
	bonus, err2 := strconv.ParseInt(strings.TrimSpace(r.PostFormValue("signup_bonus")), 10, 64)
	rate, err3 := strconv.ParseFloat(strings.TrimSpace(r.PostFormValue("usd_cny")), 64)
	if err1 != nil || err2 != nil || err3 != nil || yuan <= 0 || bonus < 0 || rate <= 0 {
		back(w, r, "/admin/pricing", "积分规则填得不对")
		return
	}
	ctx := r.Context()
	for k, v := range map[string]any{"credit_yuan": yuan, "signup_bonus": bonus, "usd_cny": rate} {
		if err := billing.SetSetting(ctx, a.DB, k, v); err != nil {
			a.fail(w, err)
			return
		}
	}
	a.audit(ctx, s.AdminID, "改积分规则", "", map[string]any{"credit_yuan": yuan, "signup_bonus": bonus, "usd_cny": rate})
	back(w, r, "/admin/pricing", "积分规则已保存")
}

// ---- users

func (a *Admin) usersPage(w http.ResponseWriter, r *http.Request, s session) {
	q := strings.TrimSpace(r.URL.Query().Get("q"))
	users, err := accounts.List(r.Context(), a.DB, q, 200)
	if err != nil {
		a.fail(w, err)
		return
	}
	a.render(w, "users", s, map[string]any{"Users": users, "Q": q, "Msg": r.URL.Query().Get("msg"),
		"SignupBonus": billing.GetSetting[int64](r.Context(), a.DB, "signup_bonus", 0)})
}

func (a *Admin) userCreate(w http.ResponseWriter, r *http.Request, s session) {
	ctx := r.Context()
	name := strings.TrimSpace(r.PostFormValue("name"))
	credits := int64(-1)
	if c := strings.TrimSpace(r.PostFormValue("credits")); c != "" {
		n, err := strconv.ParseInt(c, 10, 64)
		if err != nil || n < 0 {
			back(w, r, "/admin/users", "初始积分要填整数")
			return
		}
		credits = n
	}
	u, err := accounts.Create(ctx, a.DB, name, credits, strings.TrimSpace(r.PostFormValue("note")))
	if err != nil {
		back(w, r, "/admin/users", err.Error())
		return
	}
	tok, err := accounts.NewToken(ctx, a.DB, u.ID, "后台创建")
	if err != nil {
		a.fail(w, err)
		return
	}
	a.audit(ctx, s.AdminID, "新建用户", strconv.FormatInt(u.ID, 10), map[string]any{"name": name, "credits": u.Credits})
	a.render(w, "token", s, map[string]any{"User": u, "Token": tok})
}

func (a *Admin) userID(w http.ResponseWriter, r *http.Request) (accounts.User, bool) {
	id, err := strconv.ParseInt(r.PathValue("id"), 10, 64)
	if err != nil {
		http.NotFound(w, r)
		return accounts.User{}, false
	}
	u, err := accounts.Get(r.Context(), a.DB, id)
	if err != nil {
		http.NotFound(w, r)
		return accounts.User{}, false
	}
	return u, true
}

func (a *Admin) userPage(w http.ResponseWriter, r *http.Request, s session) {
	u, ok := a.userID(w, r)
	if !ok {
		return
	}
	ctx := r.Context()
	toks, err := accounts.Tokens(ctx, a.DB, u.ID)
	if err != nil {
		a.fail(w, err)
		return
	}
	led, err := accounts.Ledger(ctx, a.DB, u.ID, 100)
	if err != nil {
		a.fail(w, err)
		return
	}
	a.render(w, "user", s, map[string]any{"User": u, "Tokens": toks, "Ledger": led, "Msg": r.URL.Query().Get("msg")})
}

func userPath(u accounts.User) string { return "/admin/users/" + strconv.FormatInt(u.ID, 10) }

func (a *Admin) userAdjust(w http.ResponseWriter, r *http.Request, s session) {
	u, ok := a.userID(w, r)
	if !ok {
		return
	}
	amount, err := strconv.ParseInt(strings.TrimSpace(r.PostFormValue("amount")), 10, 64)
	note := strings.TrimSpace(r.PostFormValue("note"))
	if err != nil || amount == 0 {
		back(w, r, userPath(u), "积分要填非 0 的整数，减少就填负数")
		return
	}
	bal, err := a.Bill.Adjust(r.Context(), u.ID, amount, s.AdminID, note)
	if err != nil {
		back(w, r, userPath(u), err.Error())
		return
	}
	a.audit(r.Context(), s.AdminID, "调整积分", strconv.FormatInt(u.ID, 10), map[string]any{"amount": amount, "note": note, "balance": bal})
	back(w, r, userPath(u), fmt.Sprintf("已调整 %+d 积分，余额 %d", amount, bal))
}

func (a *Admin) userPlan(w http.ResponseWriter, r *http.Request, s session) {
	u, ok := a.userID(w, r)
	if !ok {
		return
	}
	plan := strings.TrimSpace(r.PostFormValue("plan"))
	var exp *time.Time
	if d := strings.TrimSpace(r.PostFormValue("expires")); d != "" {
		t, err := time.Parse("2006-01-02", d)
		if err != nil {
			back(w, r, userPath(u), "到期日期格式是 2027-03-01")
			return
		}
		exp = &t
	}
	if plan == "" {
		back(w, r, userPath(u), "套餐名称不能为空")
		return
	}
	if err := accounts.SetPlan(r.Context(), a.DB, u.ID, plan, exp); err != nil {
		a.fail(w, err)
		return
	}
	a.audit(r.Context(), s.AdminID, "改套餐", strconv.FormatInt(u.ID, 10), map[string]any{"plan": plan, "expires": r.PostFormValue("expires")})
	back(w, r, userPath(u), "套餐已保存")
}

func (a *Admin) userDisabled(w http.ResponseWriter, r *http.Request, s session) {
	u, ok := a.userID(w, r)
	if !ok {
		return
	}
	dis := r.PostFormValue("disabled") == "1"
	if err := accounts.SetDisabled(r.Context(), a.DB, u.ID, dis); err != nil {
		a.fail(w, err)
		return
	}
	action := "启用账号"
	if dis {
		action = "停用账号"
	}
	a.audit(r.Context(), s.AdminID, action, strconv.FormatInt(u.ID, 10), nil)
	back(w, r, userPath(u), action+"完成")
}

func (a *Admin) userToken(w http.ResponseWriter, r *http.Request, s session) {
	u, ok := a.userID(w, r)
	if !ok {
		return
	}
	label := strings.TrimSpace(r.PostFormValue("label"))
	if label == "" {
		label = "后台创建"
	}
	tok, err := accounts.NewToken(r.Context(), a.DB, u.ID, label)
	if err != nil {
		a.fail(w, err)
		return
	}
	a.audit(r.Context(), s.AdminID, "新建令牌", strconv.FormatInt(u.ID, 10), map[string]any{"label": label})
	a.render(w, "token", s, map[string]any{"User": u, "Token": tok})
}

func (a *Admin) userRevoke(w http.ResponseWriter, r *http.Request, s session) {
	u, ok := a.userID(w, r)
	if !ok {
		return
	}
	tid, err := strconv.ParseInt(r.PathValue("tid"), 10, 64)
	if err != nil {
		http.NotFound(w, r)
		return
	}
	if err := accounts.RevokeToken(r.Context(), a.DB, u.ID, tid); err != nil {
		a.fail(w, err)
		return
	}
	a.audit(r.Context(), s.AdminID, "作废令牌", strconv.FormatInt(u.ID, 10), map[string]any{"token_id": tid})
	back(w, r, userPath(u), "令牌已作废")
}

// ---- tasks

func (a *Admin) tasksPage(w http.ResponseWriter, r *http.Request, s session) {
	status := r.URL.Query().Get("status")
	list, err := a.Queue.List(r.Context(), status, 200)
	if err != nil {
		a.fail(w, err)
		return
	}
	a.render(w, "tasks", s, map[string]any{"Tasks": list, "Status": status, "Msg": r.URL.Query().Get("msg")})
}

func (a *Admin) taskCancel(w http.ResponseWriter, r *http.Request, s session) {
	id := r.PathValue("id")
	if _, err := a.Queue.Cancel(r.Context(), 0, id); err != nil {
		back(w, r, "/admin/tasks", err.Error())
		return
	}
	a.audit(r.Context(), s.AdminID, "取消任务", id, nil)
	back(w, r, "/admin/tasks", "已取消，积分退回用户")
}

// ---- costs

type costRow struct {
	Day      string
	Provider string
	Endpoint string
	Calls    int64
	OK       int64
	CostUSD  float64
}

type usageRow struct {
	Day     string
	Item    string
	Name    string
	Credits int64
	Yuan    float64
}

type dayTotal struct {
	Day        string
	CostYuan   float64
	IncomeYuan float64
	Margin     float64
}

func (a *Admin) costsPage(w http.ResponseWriter, r *http.Request, s session) {
	ctx := r.Context()
	yuan := billing.GetSetting(ctx, a.DB, "credit_yuan", 0.1)
	rate := billing.GetSetting(ctx, a.DB, "usd_cny", 7.2)
	names := map[string]string{}
	if items, err := a.Bill.Items(ctx); err == nil {
		for _, it := range items {
			names[it.Code] = it.Name
		}
	}
	totals := map[string]*dayTotal{}
	total := func(day string) *dayTotal {
		if totals[day] == nil {
			totals[day] = &dayTotal{Day: day}
		}
		return totals[day]
	}

	var costs []costRow
	rows, err := a.DB.Query(ctx, `select to_char(created_at at time zone 'Asia/Shanghai', 'YYYY-MM-DD') d, provider, endpoint,
			count(*), count(*) filter (where ok), coalesce(sum(cost_usd), 0)::float8
		from provider_calls where created_at > now() - interval '14 days'
		group by 1, 2, 3 order by 1 desc, 6 desc`)
	if err != nil {
		a.fail(w, err)
		return
	}
	for rows.Next() {
		var c costRow
		if err := rows.Scan(&c.Day, &c.Provider, &c.Endpoint, &c.Calls, &c.OK, &c.CostUSD); err != nil {
			rows.Close()
			a.fail(w, err)
			return
		}
		costs = append(costs, c)
		total(c.Day).CostYuan += c.CostUSD * rate
	}
	rows.Close()

	// Credits spent per item: charges and freezes minus refunds.
	var usage []usageRow
	rows, err = a.DB.Query(ctx, `select to_char(created_at at time zone 'Asia/Shanghai', 'YYYY-MM-DD') d, coalesce(item, ''), -sum(amount)::bigint
		from credit_ledger where kind in ('charge', 'freeze', 'refund') and created_at > now() - interval '14 days'
		group by 1, 2 order by 1 desc, 3 desc`)
	if err != nil {
		a.fail(w, err)
		return
	}
	for rows.Next() {
		var u usageRow
		if err := rows.Scan(&u.Day, &u.Item, &u.Credits); err != nil {
			rows.Close()
			a.fail(w, err)
			return
		}
		u.Name, u.Yuan = names[u.Item], float64(u.Credits)*yuan
		usage = append(usage, u)
		total(u.Day).IncomeYuan += u.Yuan
	}
	rows.Close()

	var days []dayTotal
	for d := 0; d < 14; d++ {
		day := time.Now().In(billing.Beijing).AddDate(0, 0, -d).Format("2006-01-02")
		if t, ok := totals[day]; ok {
			t.Margin = t.IncomeYuan - t.CostYuan
			days = append(days, *t)
		}
	}
	vend, _ := a.Vendors.List(ctx)
	a.render(w, "costs", s, map[string]any{"Costs": costs, "Usage": usage, "Days": days, "Rate": rate, "Yuan": yuan,
		"Vendors": vend})
}

// ---- providers (服务商)

func (a *Admin) vendorsPage(w http.ResponseWriter, r *http.Request, s session) {
	list, err := a.Vendors.List(r.Context())
	if err != nil {
		a.fail(w, err)
		return
	}
	a.render(w, "vendors", s, map[string]any{"Vendors": list, "HasBox": a.Vendors.Box != nil, "Msg": r.URL.Query().Get("msg")})
}

func (a *Admin) vendorSave(w http.ResponseWriter, r *http.Request, s session) {
	name := r.PathValue("name")
	e := vendors.Edit{
		Enabled:  r.PostFormValue("enabled") == "1",
		Base:     r.PostFormValue("base"),
		NewKey:   r.PostFormValue("key"),
		ClearKey: r.PostFormValue("clear") == "1",
	}
	what, err := a.Vendors.Update(r.Context(), name, s.Username, e)
	if err != nil {
		back(w, r, "/admin/vendors", err.Error())
		return
	}
	if what == "" {
		back(w, r, "/admin/vendors", "没有改动")
		return
	}
	a.audit(r.Context(), s.AdminID, "改服务商", name, map[string]string{"改动": what})
	back(w, r, "/admin/vendors", "已保存："+what+"。马上生效")
}

func (a *Admin) vendorTest(w http.ResponseWriter, r *http.Request, s session) {
	name := r.PathValue("name")
	ctx, cancel := context.WithTimeout(r.Context(), 30*time.Second)
	defer cancel()
	msg, err := a.Vendors.Check(ctx, name)
	if err != nil {
		msg = "测试没通过：" + err.Error()
	}
	a.audit(r.Context(), s.AdminID, "测试服务商", name, map[string]string{"结果": msg})
	back(w, r, "/admin/vendors", msg)
}

// ---- change log

type logRow struct {
	Admin     string
	Action    string
	Target    string
	Detail    string
	CreatedAt time.Time
}

func (a *Admin) logsPage(w http.ResponseWriter, r *http.Request, s session) {
	rows, err := a.DB.Query(r.Context(), `select coalesce(a.username, ''), l.action, l.target, coalesce(l.detail::text, ''), l.created_at
		from admin_logs l left join admins a on a.id = l.admin_id order by l.id desc limit 300`)
	if err != nil {
		a.fail(w, err)
		return
	}
	defer rows.Close()
	var logs []logRow
	for rows.Next() {
		var l logRow
		if err := rows.Scan(&l.Admin, &l.Action, &l.Target, &l.Detail, &l.CreatedAt); err != nil {
			a.fail(w, err)
			return
		}
		logs = append(logs, l)
	}
	a.render(w, "logs", s, map[string]any{"Logs": logs})
}

// ---- rendering

func (a *Admin) render(w http.ResponseWriter, page string, s session, data map[string]any) {
	t, ok := pages[page]
	if !ok {
		http.Error(w, "no page "+page, http.StatusInternalServerError)
		return
	}
	data["S"] = s
	data["Page"] = page
	w.Header().Set("Content-Type", "text/html; charset=utf-8")
	if err := t.ExecuteTemplate(w, "layout", data); err != nil {
		a.Log.Error("render", "page", page, "err", err)
	}
}

var funcs = template.FuncMap{
	"price": priceText,
	"time": func(t any) string {
		switch v := t.(type) {
		case time.Time:
			return v.In(billing.Beijing).Format("2006-01-02 15:04")
		case *time.Time:
			if v == nil {
				return ""
			}
			return v.In(billing.Beijing).Format("2006-01-02 15:04")
		}
		return ""
	},
	"date": func(t *time.Time) string {
		if t == nil {
			return ""
		}
		return t.Format("2006-01-02")
	},
	"kind": func(k string) string {
		return map[string]string{"signup": "新用户赠送", "charge": "扣费", "freeze": "冻结", "refund": "退回", "adjust": "手动调整", "recharge": "充值"}[k]
	},
	"status": func(st string) string {
		return map[string]string{"queued": "排队中", "running": "进行中", "succeeded": "完成", "failed": "失败", "canceled": "已取消"}[st]
	},
	"money": func(f float64) string { return strconv.FormatFloat(f, 'f', 2, 64) },
	"usd":   func(f float64) string { return strconv.FormatFloat(f, 'f', 4, 64) },
	"pct":   func(f float32) string { return strconv.Itoa(int(f*100+0.5)) + "%" },
}

var pages = func() map[string]*template.Template {
	m := map[string]*template.Template{}
	for name, src := range pageSrc {
		m[name] = template.Must(template.New("layout").Funcs(funcs).Parse(layoutSrc + src))
	}
	return m
}()
