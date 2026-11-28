// Package api serves the client endpoints under /v1 (docs/后端接口.md).
package api

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"log/slog"
	"net/http"
	"runtime/debug"
	"strings"
	"sync"
	"time"

	"github.com/jackc/pgx/v5/pgxpool"

	"aicut/server/internal/accounts"
	"aicut/server/internal/billing"
	"aicut/server/internal/providers"
	"aicut/server/internal/tasks"
	"aicut/server/internal/vendors"
)

type Server struct {
	DB    *pgxpool.Pool
	Bill  *billing.Service
	Queue *tasks.Queue
	// Vendors holds the TikHub / Pexels keys and addresses (admin console 「服务商」); read per request,
	// so a changed key works at once.
	Vendors *vendors.Store
	Log     *slog.Logger

	searchCache *ttlCache // search results, 1 h
	resolved    *ttlCache // user + 抖音 work resolved in the last 24 h: refreshing an expired address is free
}

func New(pool *pgxpool.Pool, bill *billing.Service, queue *tasks.Queue, vend *vendors.Store, log *slog.Logger) *Server {
	return &Server{DB: pool, Bill: bill, Queue: queue, Vendors: vend, Log: log,
		searchCache: newCache(2000), resolved: newCache(200000)}
}

// Endpoints in the contract that this server doesn't do yet.
var notYet = []string{
	"/v1/music/generate",
	"/v1/shots/fill", "/v1/reference/analyze", "/v1/search/query", "/v1/search/rerank", "/v1/embed",
}

func (s *Server) Handler() http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /healthz", func(w http.ResponseWriter, r *http.Request) {
		if err := s.DB.Ping(r.Context()); err != nil {
			writeErr(w, http.StatusServiceUnavailable, "db_unavailable", "数据库连不上")
			return
		}
		writeJSON(w, http.StatusOK, map[string]any{"ok": true})
	})
	v1 := func(pattern string, h func(http.ResponseWriter, *http.Request, accounts.User)) {
		mux.Handle(pattern, s.auth(h))
	}
	v1("GET /v1/account", s.account)
	v1("GET /v1/pricing", s.pricing)
	v1("POST /v1/link/resolve", s.linkResolve)
	v1("POST /v1/videos/search", s.videosSearch)
	v1("POST /v1/analyze/segments", s.analyzeSegments)
	v1("POST /v1/cut/plan", s.cutPlan)
	v1("POST /v1/voice/shorten", s.voiceShorten)
	v1("POST /v1/voice/synthesize", s.voiceSynthesize)
	v1("GET /v1/tasks/{id}", s.taskGet)
	v1("POST /v1/tasks/{id}/cancel", s.taskCancel)
	for _, p := range notYet {
		v1("POST "+p, func(w http.ResponseWriter, r *http.Request, _ accounts.User) {
			writeErr(w, http.StatusNotImplemented, "not_implemented", "这个功能后端还没接通")
		})
	}
	mux.HandleFunc("/v1/", func(w http.ResponseWriter, r *http.Request) {
		writeErr(w, http.StatusNotFound, "not_found", r.URL.Path)
	})
	return mux
}

// ---- middleware

type statusWriter struct {
	http.ResponseWriter
	status int
	user   int64
}

func (w *statusWriter) WriteHeader(code int) {
	w.status = code
	w.ResponseWriter.WriteHeader(code)
}

// Unwrap lets http.ResponseController reach the connection (longer deadlines for installer downloads).
func (w *statusWriter) Unwrap() http.ResponseWriter { return w.ResponseWriter }

// Logged wraps the whole server: access log (no tokens, no bodies) and panic recovery.
func Logged(log *slog.Logger, h http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		start := time.Now()
		sw := &statusWriter{ResponseWriter: w, status: http.StatusOK}
		defer func() {
			if rec := recover(); rec != nil {
				log.Error("panic", "err", rec, "path", r.URL.Path, "stack", string(debug.Stack()))
				writeErr(sw, http.StatusInternalServerError, "internal", "服务器出错了，请稍后再试")
			}
			log.Info("http", "method", r.Method, "path", r.URL.Path, "status", sw.status,
				"ms", time.Since(start).Milliseconds(), "user", sw.user)
		}()
		h.ServeHTTP(sw, r)
	})
}

func (s *Server) auth(h func(http.ResponseWriter, *http.Request, accounts.User)) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		tok, ok := strings.CutPrefix(r.Header.Get("Authorization"), "Bearer ")
		if !ok {
			writeErr(w, http.StatusUnauthorized, "unauthorized", "访问令牌无效或已过期")
			return
		}
		u, err := accounts.Authenticate(r.Context(), s.DB, strings.TrimSpace(tok))
		switch {
		case errors.Is(err, accounts.ErrUnauthorized):
			writeErr(w, http.StatusUnauthorized, "unauthorized", "访问令牌无效或已过期")
			return
		case errors.Is(err, accounts.ErrDisabled):
			writeErr(w, http.StatusForbidden, "account_disabled", "账号已停用")
			return
		case err != nil:
			s.internal(w, err)
			return
		}
		if sw, ok := w.(*statusWriter); ok {
			sw.user = u.ID
		}
		h(w, r.WithContext(providers.WithUser(r.Context(), u.ID)), u)
	})
}

// ---- helpers

func writeJSON(w http.ResponseWriter, status int, v any) {
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.WriteHeader(status)
	enc := json.NewEncoder(w)
	enc.SetEscapeHTML(false)
	enc.Encode(v)
}

type errBody struct {
	Code    string `json:"code"`
	Message string `json:"message"`
}

func writeErr(w http.ResponseWriter, status int, code, msg string) {
	writeJSON(w, status, map[string]errBody{"error": {Code: code, Message: msg}})
}

func (s *Server) internal(w http.ResponseWriter, err error) {
	s.Log.Error("internal error", "err", err)
	writeErr(w, http.StatusInternalServerError, "internal", "服务器出错了，请稍后再试")
}

// billingErr answers the credit / quota errors and reports whether it did.
func (s *Server) billingErr(w http.ResponseWriter, err error) bool {
	var ins *billing.InsufficientError
	var lim *billing.LimitError
	var dis *billing.DisabledError
	switch {
	case errors.As(err, &ins):
		writeErr(w, http.StatusPaymentRequired, "insufficient_credits", ins.Error())
	case errors.As(err, &lim):
		writeErr(w, http.StatusTooManyRequests, "daily_limit", lim.Error())
	case errors.As(err, &dis):
		writeErr(w, http.StatusForbidden, "feature_disabled", dis.Error())
	default:
		return false
	}
	return true
}

func readJSON(w http.ResponseWriter, r *http.Request, limit int64, v any) bool {
	body := http.MaxBytesReader(w, r.Body, limit)
	if err := json.NewDecoder(body).Decode(v); err != nil && !errors.Is(err, io.EOF) {
		writeErr(w, http.StatusBadRequest, "invalid_request", "请求格式不对")
		return false
	}
	return true
}

// ---- small TTL cache (one server process)

type ttlCache struct {
	mu  sync.Mutex
	m   map[string]cacheEntry
	max int
}

type cacheEntry struct {
	v   any
	exp time.Time
}

func newCache(max int) *ttlCache { return &ttlCache{m: map[string]cacheEntry{}, max: max} }

func (c *ttlCache) Get(k string) (any, bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	e, ok := c.m[k]
	if !ok || time.Now().After(e.exp) {
		delete(c.m, k)
		return nil, false
	}
	return e.v, true
}

func (c *ttlCache) Set(k string, v any, ttl time.Duration) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if len(c.m) >= c.max {
		now := time.Now()
		for key, e := range c.m {
			if now.After(e.exp) {
				delete(c.m, key)
			}
		}
		for key := range c.m { // still full: drop arbitrary entries
			if len(c.m) < c.max {
				break
			}
			delete(c.m, key)
		}
	}
	c.m[k] = cacheEntry{v, time.Now().Add(ttl)}
}

// forEach runs f over the items with up to n at a time.
func forEach(ctx context.Context, items int, n int, f func(i int)) {
	sem := make(chan struct{}, n)
	var wg sync.WaitGroup
	for i := 0; i < items; i++ {
		if ctx.Err() != nil {
			break
		}
		sem <- struct{}{}
		wg.Add(1)
		go func(i int) {
			defer func() { <-sem; wg.Done() }()
			f(i)
		}(i)
	}
	wg.Wait()
}
