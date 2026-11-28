// Package admin is the 管理后台: a Vue app (source in server/admin-web, built into dist/app and embedded)
// talking to a JSON API under /admin/api.
//
// Sign-in: session cookie (HttpOnly, SameSite=Strict, Path /admin); every request that changes something
// also carries the session's CSRF token in the X-CSRF-Token header.
package admin

import (
	"context"
	"crypto/rand"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/base64"
	"encoding/json"
	"errors"
	"io"
	"log/slog"
	"net"
	"net/http"
	"strings"
	"sync"
	"time"

	"github.com/jackc/pgx/v5/pgxpool"
	"golang.org/x/crypto/bcrypt"

	"aicut/server/internal/billing"
	"aicut/server/internal/releases"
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
	// Client installers (「版本发布」 page); nil = the page says it isn't set up.
	Releases *releases.Store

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

const csp = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self' data:; " +
	"connect-src 'self'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'"

func (a *Admin) Handler() http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /admin", func(w http.ResponseWriter, r *http.Request) {
		http.Redirect(w, r, "/admin/", http.StatusSeeOther)
	})
	mux.Handle("GET /admin/", spaHandler())

	api := func(pattern string, h func(http.ResponseWriter, *http.Request, session)) {
		mux.Handle(pattern, a.require(h))
	}
	mux.HandleFunc("POST /admin/api/login", a.login)
	api("POST /admin/api/logout", a.logout)
	mux.HandleFunc("GET /admin/api/me", a.me)
	api("GET /admin/api/dashboard", a.dashboard)
	api("GET /admin/api/pricing", a.pricing)
	api("PUT /admin/api/pricing/{code}", a.pricingSave)
	api("PUT /admin/api/settings", a.settingsSave)
	api("GET /admin/api/users", a.users)
	api("POST /admin/api/users", a.userCreate)
	api("GET /admin/api/users/{id}", a.user)
	api("POST /admin/api/users/{id}/adjust", a.userAdjust)
	api("PUT /admin/api/users/{id}/plan", a.userPlan)
	api("PUT /admin/api/users/{id}/disabled", a.userDisabled)
	api("POST /admin/api/users/{id}/tokens", a.userToken)
	api("POST /admin/api/users/{id}/tokens/{tid}/revoke", a.userRevoke)
	api("GET /admin/api/tasks", a.tasks)
	api("POST /admin/api/tasks/{id}/cancel", a.taskCancel)
	api("GET /admin/api/costs", a.costs)
	api("GET /admin/api/vendors", a.vendors)
	api("PUT /admin/api/vendors/{name}", a.vendorSave)
	api("POST /admin/api/vendors/{name}/test", a.vendorTest)
	api("GET /admin/api/logs", a.logs)
	api("GET /admin/api/releases", a.releaseList)
	api("POST /admin/api/releases", a.releaseUpload)
	api("PUT /admin/api/releases/{id}", a.releaseSave)
	api("DELETE /admin/api/releases/{id}", a.releaseDelete)
	api("POST /admin/api/releases/token", a.releaseToken)
	mux.HandleFunc("GET /admin/api/", func(w http.ResponseWriter, r *http.Request) {
		writeJSON(w, http.StatusNotFound, apiError{"没有这个接口"})
	})

	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		h := w.Header()
		h.Set("X-Frame-Options", "DENY")
		h.Set("X-Content-Type-Options", "nosniff")
		h.Set("Referrer-Policy", "no-referrer")
		h.Set("Cache-Control", "no-store")
		h.Set("Content-Security-Policy", csp)
		mux.ServeHTTP(w, r)
	})
}

// ---- JSON

type apiError struct {
	Error string `json:"error"`
}

type okMsg struct {
	Message string `json:"message"`
}

func writeJSON(w http.ResponseWriter, status int, v any) {
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.WriteHeader(status)
	json.NewEncoder(w).Encode(v)
}

func ok(w http.ResponseWriter, v any) { writeJSON(w, http.StatusOK, v) }

// bad: the request can't be done as asked; msg is shown to the admin as is.
func bad(w http.ResponseWriter, msg string) { writeJSON(w, http.StatusBadRequest, apiError{msg}) }

func (a *Admin) fail(w http.ResponseWriter, err error) {
	a.Log.Error("admin", "err", err)
	writeJSON(w, http.StatusInternalServerError, apiError{"服务器出错了：" + err.Error()})
}

func readJSON(w http.ResponseWriter, r *http.Request, v any) bool {
	dec := json.NewDecoder(http.MaxBytesReader(w, r.Body, 1<<20))
	if err := dec.Decode(v); err != nil && !errors.Is(err, io.EOF) {
		bad(w, "请求格式不对")
		return false
	}
	return true
}

// ---- sessions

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

// require: a signed-in admin; anything but GET must carry the session's CSRF token.
func (a *Admin) require(h func(http.ResponseWriter, *http.Request, session)) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		s, ok := a.current(r)
		if !ok {
			writeJSON(w, http.StatusUnauthorized, apiError{"请先登录"})
			return
		}
		if r.Method != http.MethodGet && subtle.ConstantTimeCompare([]byte(r.Header.Get("X-CSRF-Token")), []byte(s.CSRF)) != 1 {
			writeJSON(w, http.StatusForbidden, apiError{"页面已过期，请刷新后重试"})
			return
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

type me struct {
	Username string `json:"username"`
	CSRF     string `json:"csrf"`
}

// me: who is signed in; an empty username when nobody is (not a 401: the app asks this on every load).
func (a *Admin) me(w http.ResponseWriter, r *http.Request) {
	s, _ := a.current(r)
	ok(w, me{s.Username, s.CSRF})
}

func (a *Admin) login(w http.ResponseWriter, r *http.Request) {
	var in struct {
		Username string `json:"username"`
		Password string `json:"password"`
	}
	if !readJSON(w, r, &in) {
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
		writeJSON(w, http.StatusTooManyRequests, apiError{"尝试次数太多，15 分钟后再试"})
		return
	}
	var id int64
	var hash string
	err := a.DB.QueryRow(r.Context(), `select id, password_hash from admins where username = $1`, in.Username).Scan(&id, &hash)
	if err == nil {
		err = bcrypt.CompareHashAndPassword([]byte(hash), []byte(in.Password))
	} else {
		bcrypt.CompareHashAndPassword(dummyHash, []byte(in.Password)) // same timing for unknown users
	}
	if err != nil {
		f.mu.Lock()
		if f.n == 0 {
			f.first = time.Now()
		}
		f.n++
		f.mu.Unlock()
		a.Log.Warn("admin login failed", "user", in.Username, "ip", ip)
		writeJSON(w, http.StatusUnauthorized, apiError{"用户名或密码不对"})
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
	ok(w, me{in.Username, csrf})
}

func (a *Admin) logout(w http.ResponseWriter, r *http.Request, s session) {
	if c, err := r.Cookie(cookieName); err == nil {
		a.DB.Exec(r.Context(), `delete from admin_sessions where token_hash = $1`, hashToken(c.Value))
	}
	http.SetCookie(w, &http.Cookie{Name: cookieName, Value: "", Path: "/admin", MaxAge: -1, HttpOnly: true, Secure: a.Secure, SameSite: http.SameSiteStrictMode})
	ok(w, okMsg{"已退出"})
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
