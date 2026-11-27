// Package vendors keeps the outside services' settings (key, address, on/off) in the database,
// edited in the admin console 「服务商」 page. Keys are sealed with the master key (package secrets);
// the console only ever shows the last 4 characters.
package vendors

import (
	"context"
	"errors"
	"fmt"
	"net/http"
	"net/url"
	"strings"
	"sync"
	"time"

	"github.com/jackc/pgx/v5/pgxpool"

	"aicut/server/internal/pexels"
	"aicut/server/internal/providers"
	"aicut/server/internal/secrets"
	"aicut/server/internal/tikhub"
)

const (
	TikHub = "tikhub"
	Pexels = "pexels"
)

// Vendor describes one service the server can call.
type Vendor struct {
	Name        string
	Title       string
	Use         string // what it is for, shown in the console
	DefaultBase string
	KeyURL      string // where to get a key
}

var Catalog = []Vendor{
	{TikHub, "TikHub", "抖音链接解析、抖音关键词搜索、原画质地址", "https://api.tikhub.io", "https://user.tikhub.io"},
	{Pexels, "Pexels", "正版素材搜索（可商用，免费申请）", "https://api.pexels.com", "https://www.pexels.com/api/"},
}

func find(name string) (Vendor, bool) {
	for _, v := range Catalog {
		if v.Name == name {
			return v, true
		}
	}
	return Vendor{}, false
}

// Setting is one vendor's current settings. Key is the plain key and never leaves the server.
type Setting struct {
	Vendor
	Enabled   bool
	Base      string // '' = DefaultBase
	Key       string
	KeyHint   string
	KeyBroken bool // a key is stored but does not open with this master key
	UpdatedAt *time.Time
	UpdatedBy string
}

func (s Setting) Ready() bool { return s.Enabled && s.Key != "" }

func (s Setting) URL() string {
	if s.Base != "" {
		return s.Base
	}
	return s.DefaultBase
}

// Status is the short state shown in the console and the server log.
func (s Setting) Status() string {
	switch {
	case s.KeyBroken:
		return "主密钥对不上，请重新填写 Key"
	case s.KeyHint == "":
		return "未配置"
	case !s.Enabled:
		return "已停用"
	}
	return "可用"
}

type Store struct {
	DB  *pgxpool.Pool
	Box *secrets.Box // nil when AICUT_SECRET_KEY is not set: keys can't be saved or used
	Rec providers.Recorder

	mu     sync.Mutex
	cache  map[string]Setting
	loaded time.Time
	http   map[string]*http.Client // one per vendor, shared by all requests
}

func New(pool *pgxpool.Pool, box *secrets.Box, rec providers.Recorder) *Store {
	if rec == nil {
		rec = providers.Nop{}
	}
	return &Store{DB: pool, Box: box, Rec: rec, http: map[string]*http.Client{
		TikHub: {Timeout: 60 * time.Second},
		Pexels: {Timeout: 30 * time.Second},
	}}
}

const cacheFor = 30 * time.Second

func ad(name string) []byte { return []byte("vendor:" + name) }

// List returns every vendor in catalog order. Settings never saved come back enabled with no key.
func (s *Store) List(ctx context.Context) ([]Setting, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.cache == nil || time.Since(s.loaded) > cacheFor {
		m, err := s.load(ctx)
		if err != nil {
			return nil, err
		}
		s.cache, s.loaded = m, time.Now()
	}
	out := make([]Setting, 0, len(Catalog))
	for _, v := range Catalog {
		if st, ok := s.cache[v.Name]; ok {
			out = append(out, st)
		} else {
			out = append(out, Setting{Vendor: v, Enabled: true})
		}
	}
	return out, nil
}

func (s *Store) load(ctx context.Context) (map[string]Setting, error) {
	rows, err := s.DB.Query(ctx, `select name, enabled, base_url, api_key, key_hint, updated_at, updated_by from vendor_settings`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	m := map[string]Setting{}
	for rows.Next() {
		var name, base, hint, by string
		var enabled bool
		var sealed []byte
		var at time.Time
		if err := rows.Scan(&name, &enabled, &base, &sealed, &hint, &at, &by); err != nil {
			return nil, err
		}
		v, ok := find(name)
		if !ok {
			continue
		}
		st := Setting{Vendor: v, Enabled: enabled, Base: base, KeyHint: hint, UpdatedAt: &at, UpdatedBy: by}
		if sealed != nil {
			if plain, err := s.Box.Open(sealed, ad(name)); err == nil {
				st.Key = string(plain)
			} else {
				st.KeyBroken = true
			}
		}
		m[name] = st
	}
	return m, rows.Err()
}

func (s *Store) Get(ctx context.Context, name string) (Setting, error) {
	list, err := s.List(ctx)
	if err != nil {
		return Setting{}, err
	}
	for _, st := range list {
		if st.Name == name {
			return st, nil
		}
	}
	return Setting{}, fmt.Errorf("unknown vendor %q", name)
}

// Edit is what the console sends. NewKey "" keeps the stored key; ClearKey removes it.
type Edit struct {
	Enabled  bool
	Base     string
	NewKey   string
	ClearKey bool
}

func hint(key string) string {
	if len(key) < 8 {
		return "****"
	}
	return key[len(key)-4:]
}

func cleanBase(raw string) (string, error) {
	raw = strings.TrimRight(strings.TrimSpace(raw), "/")
	if raw == "" {
		return "", nil
	}
	u, err := url.Parse(raw)
	if err != nil || (u.Scheme != "https" && u.Scheme != "http") || u.Host == "" || u.RawQuery != "" || u.User != nil {
		return "", errors.New("接口地址要填完整的网址，比如 https://api.tikhub.io")
	}
	return raw, nil
}

// Update saves one vendor and returns a description of what changed (for the audit log; never the key).
func (s *Store) Update(ctx context.Context, name, by string, e Edit) (string, error) {
	cur, err := s.Get(ctx, name)
	if err != nil {
		return "", err
	}
	base, err := cleanBase(e.Base)
	if err != nil {
		return "", err
	}
	if base == cur.DefaultBase {
		base = ""
	}
	newKey := strings.TrimSpace(e.NewKey)
	if strings.ContainsAny(newKey, " \t\r\n") {
		return "", errors.New("Key 里不能有空格或换行，请检查是否复制完整")
	}
	var changes []string
	keyArg, hintArg := any(nil), ""
	keepKey := true
	switch {
	case newKey != "":
		sealed, err := s.Box.Seal([]byte(newKey), ad(name))
		if err != nil {
			return "", err
		}
		keyArg, hintArg, keepKey = sealed, hint(newKey), false
		changes = append(changes, "更换 Key（尾号 "+hintArg+"）")
	case e.ClearKey:
		keepKey = false
		changes = append(changes, "删除 Key")
	}
	if e.Enabled != cur.Enabled {
		changes = append(changes, map[bool]string{true: "启用", false: "停用"}[e.Enabled])
	}
	if base != cur.Base {
		if base == "" {
			changes = append(changes, "接口地址恢复默认")
		} else {
			changes = append(changes, "接口地址改成 "+base)
		}
	}
	if len(changes) == 0 {
		return "", nil
	}
	if keepKey {
		_, err = s.DB.Exec(ctx, `insert into vendor_settings (name, enabled, base_url, updated_by) values ($1, $2, $3, $4)
			on conflict (name) do update set enabled = $2, base_url = $3, updated_at = now(), updated_by = $4`, name, e.Enabled, base, by)
	} else {
		_, err = s.DB.Exec(ctx, `insert into vendor_settings (name, enabled, base_url, api_key, key_hint, updated_by) values ($1, $2, $3, $4, $5, $6)
			on conflict (name) do update set enabled = $2, base_url = $3, api_key = $4, key_hint = $5, updated_at = now(), updated_by = $6`,
			name, e.Enabled, base, keyArg, hintArg, by)
	}
	if err != nil {
		return "", err
	}
	s.mu.Lock()
	s.cache = nil
	s.mu.Unlock()
	return strings.Join(changes, "、"), nil
}

// TikHubClient returns a client with the current settings, or nil when TikHub is off or has no key.
func (s *Store) TikHubClient(ctx context.Context) (*tikhub.Client, error) {
	st, err := s.Get(ctx, TikHub)
	if err != nil || !st.Ready() {
		return nil, err
	}
	c := tikhub.New(st.URL(), st.Key, s.Rec)
	c.HTTP = s.http[TikHub]
	return c, nil
}

// PexelsClient: like TikHubClient.
func (s *Store) PexelsClient(ctx context.Context) (*pexels.Client, error) {
	st, err := s.Get(ctx, Pexels)
	if err != nil || !st.Ready() {
		return nil, err
	}
	c := pexels.New(st.URL(), st.Key, s.Rec)
	c.HTTP = s.http[Pexels]
	return c, nil
}

// Check makes one cheap call with the saved key and says whether it works.
func (s *Store) Check(ctx context.Context, name string) (string, error) {
	st, err := s.Get(ctx, name)
	if err != nil {
		return "", err
	}
	if st.KeyBroken {
		return "", errors.New("主密钥对不上，请重新填写 Key")
	}
	if st.Key == "" {
		return "", errors.New("还没有填 Key")
	}
	switch name {
	case TikHub:
		c := tikhub.New(st.URL(), st.Key, s.Rec)
		return c.Check(ctx)
	case Pexels:
		c := pexels.New(st.URL(), st.Key, s.Rec)
		return c.Check(ctx)
	}
	return "", fmt.Errorf("unknown vendor %q", name)
}
