// Package vendors keeps the outside services' settings (key, address, on/off) in the database,
// edited in the admin console 「服务商」 page. Keys are sealed with the master key (package secrets);
// the console only ever shows the last 4 characters.
package vendors

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/jackc/pgx/v5/pgxpool"

	"aicut/server/internal/llm"
	"aicut/server/internal/pexels"
	"aicut/server/internal/providers"
	"aicut/server/internal/secrets"
	"aicut/server/internal/tikhub"
)

const (
	TikHub = "tikhub"
	Pexels = "pexels"
	Model  = "model"
	Speech = "speech"
)

// Vendor describes one service the server can call.
type Vendor struct {
	Name        string
	Title       string
	Use         string // what it is for, shown in the console
	DefaultBase string
	KeyURL      string   // where to get a key
	Fields      []Field  // settings besides address and key
	Presets     []Preset // ready-made address + options the console can fill in
}

// Field is one extra setting, kept in vendor_settings.options.
type Field struct {
	Key         string `json:"key"`
	Label       string `json:"label"`
	Placeholder string `json:"placeholder"`
	Hint        string `json:"hint"`
	Required    bool   `json:"required"`
}

type Preset struct {
	Name    string            `json:"name"`
	Base    string            `json:"base"`
	KeyURL  string            `json:"key_url"`
	Options map[string]string `json:"options"`
}

var Catalog = []Vendor{
	{Name: TikHub, Title: "TikHub", Use: "抖音链接解析、抖音关键词搜索、原画质地址", DefaultBase: "https://api.tikhub.io", KeyURL: "https://user.tikhub.io"},
	{Name: Pexels, Title: "Pexels", Use: "正版素材搜索（可商用，免费申请）", DefaultBase: "https://api.pexels.com", KeyURL: "https://www.pexels.com/api/"},
	{
		Name: Model, Title: "AI 模型", Use: "AI 分析素材：看画面写描述、景别、屏幕文字，可选识别口播。任何 OpenAI 兼容接口都行",
		DefaultBase: "https://dashscope.aliyuncs.com/compatible-mode/v1", KeyURL: "https://bailian.console.aliyun.com/",
		Fields: []Field{
			{Key: "vision_model", Label: "看画面的模型", Placeholder: "例如 qwen3-vl-plus", Required: true,
				Hint: "要支持图片输入。填服务商控制台里的模型名（火山方舟也可以填推理接入点 ID）"},
			{Key: "audio_model", Label: "口播识别模型（可选）", Placeholder: "留空 = 不识别口播",
				Hint: "服务商的兼容接口要支持 /audio/transcriptions（比如 OpenAI 的 whisper-1）；不支持就留空，分析照常，只是没有口播"},
			{Key: "concurrency", Label: "同时请求数", Placeholder: "4", Hint: "一条素材分几批发给模型，同时发几批；服务商限流时调小"},
			{Key: "price_in", Label: "输入价格（美元 / 百万 tokens）", Placeholder: "0", Hint: "只用来在「成本和收入」里估算成本"},
			{Key: "price_out", Label: "输出价格（美元 / 百万 tokens）", Placeholder: "0", Hint: "同上"},
		},
		Presets: []Preset{
			{Name: "阿里云百炼（北京）", Base: "https://dashscope.aliyuncs.com/compatible-mode/v1", KeyURL: "https://bailian.console.aliyun.com/",
				Options: map[string]string{"vision_model": "qwen3-vl-plus"}},
			{Name: "阿里云百炼（新加坡）", Base: "https://dashscope-intl.aliyuncs.com/compatible-mode/v1", KeyURL: "https://bailian.console.alibabacloud.com/",
				Options: map[string]string{"vision_model": "qwen3-vl-plus"}},
			{Name: "火山方舟（豆包）", Base: "https://ark.cn-beijing.volces.com/api/v3", KeyURL: "https://console.volcengine.com/ark",
				Options: map[string]string{"vision_model": "doubao-seed-1-6-vision-250815"}},
			{Name: "Google Gemini", Base: "https://generativelanguage.googleapis.com/v1beta/openai", KeyURL: "https://aistudio.google.com/apikey",
				Options: map[string]string{"vision_model": "gemini-2.5-flash"}},
			{Name: "OpenAI", Base: "https://api.openai.com/v1", KeyURL: "https://platform.openai.com/api-keys",
				Options: map[string]string{"vision_model": "gpt-4.1-mini", "audio_model": "whisper-1"}},
		},
	},
	{
		Name: Speech, Title: "配音", Use: "旁白配音（文字转语音）。服务商要支持 OpenAI 的 /audio/speech 接口",
		DefaultBase: "https://api.openai.com/v1", KeyURL: "https://platform.openai.com/api-keys",
		Fields: []Field{
			{Key: "model", Label: "配音模型", Placeholder: "例如 gpt-4o-mini-tts", Required: true, Hint: "填服务商控制台里的语音合成模型名"},
			{Key: "voice", Label: "音色", Placeholder: "例如 alloy", Required: true, Hint: "服务商的音色名，所有旁白都用它"},
			{Key: "price_mchars", Label: "价格（美元 / 百万字符）", Placeholder: "0", Hint: "只用来在「成本和收入」里估算成本"},
		},
		Presets: []Preset{
			{Name: "OpenAI", Base: "https://api.openai.com/v1", KeyURL: "https://platform.openai.com/api-keys",
				Options: map[string]string{"model": "gpt-4o-mini-tts", "voice": "alloy"}},
			{Name: "硅基流动（CosyVoice）", Base: "https://api.siliconflow.cn/v1", KeyURL: "https://cloud.siliconflow.cn/account/ak",
				Options: map[string]string{"model": "FunAudioLLM/CosyVoice2-0.5B", "voice": "FunAudioLLM/CosyVoice2-0.5B:anna"}},
		},
	},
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
	Options   map[string]string
	UpdatedAt *time.Time
	UpdatedBy string
}

func (s Setting) Opt(key string) string { return strings.TrimSpace(s.Options[key]) }

// missing names the first required setting left empty ("" when all are there).
func (s Setting) missing() string {
	for _, f := range s.Fields {
		if f.Required && s.Opt(f.Key) == "" {
			return f.Label
		}
	}
	return ""
}

func (s Setting) Ready() bool { return s.Enabled && s.Key != "" && s.missing() == "" }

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
	case s.missing() != "":
		return "还没填「" + s.missing() + "」"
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
		Model:  {Timeout: 120 * time.Second},
		Speech: {Timeout: 60 * time.Second},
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
	rows, err := s.DB.Query(ctx, `select name, enabled, base_url, api_key, key_hint, options, updated_at, updated_by from vendor_settings`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	m := map[string]Setting{}
	for rows.Next() {
		var name, base, hint, by string
		var enabled bool
		var sealed, opts []byte
		var at time.Time
		if err := rows.Scan(&name, &enabled, &base, &sealed, &hint, &opts, &at, &by); err != nil {
			return nil, err
		}
		v, ok := find(name)
		if !ok {
			continue
		}
		st := Setting{Vendor: v, Enabled: enabled, Base: base, KeyHint: hint, UpdatedAt: &at, UpdatedBy: by}
		json.Unmarshal(opts, &st.Options)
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
	Options  map[string]string // nil keeps them; only the vendor's Fields are kept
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
	opts := map[string]string{}
	for _, f := range cur.Fields {
		v := cur.Opt(f.Key)
		if e.Options != nil {
			v = strings.TrimSpace(e.Options[f.Key])
		}
		if v != "" {
			opts[f.Key] = v
		}
		if v != cur.Opt(f.Key) {
			if v == "" {
				changes = append(changes, "清空"+f.Label)
			} else {
				changes = append(changes, f.Label+"改成 "+v)
			}
		}
	}
	optJSON, _ := json.Marshal(opts)
	if len(changes) == 0 {
		return "", nil
	}
	if keepKey {
		_, err = s.DB.Exec(ctx, `insert into vendor_settings (name, enabled, base_url, updated_by, options) values ($1, $2, $3, $4, $5)
			on conflict (name) do update set enabled = $2, base_url = $3, updated_at = now(), updated_by = $4, options = $5`,
			name, e.Enabled, base, by, optJSON)
	} else {
		_, err = s.DB.Exec(ctx, `insert into vendor_settings (name, enabled, base_url, api_key, key_hint, updated_by, options) values ($1, $2, $3, $4, $5, $6, $7)
			on conflict (name) do update set enabled = $2, base_url = $3, api_key = $4, key_hint = $5, updated_at = now(), updated_by = $6, options = $7`,
			name, e.Enabled, base, keyArg, hintArg, by, optJSON)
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

// ModelClient returns the AI 模型 client and how many calls it may run at once, or nil when it is
// off or not set up.
func (s *Store) ModelClient(ctx context.Context) (*llm.Client, int, error) {
	st, err := s.Get(ctx, Model)
	if err != nil || !st.Ready() {
		return nil, 0, err
	}
	return s.modelClient(st), st.concurrency(), nil
}

func (s *Store) modelClient(st Setting) *llm.Client {
	c := llm.New(st.URL(), st.Key, s.Rec)
	c.HTTP = s.http[Model]
	c.Model = st.Opt("vision_model")
	c.AudioModel = st.Opt("audio_model")
	c.PriceIn, _ = strconv.ParseFloat(st.Opt("price_in"), 64)
	c.PriceOut, _ = strconv.ParseFloat(st.Opt("price_out"), 64)
	return c
}

// SpeechClient returns the 配音 client and its voice, or nil when it is off or not set up.
func (s *Store) SpeechClient(ctx context.Context) (*llm.Client, string, error) {
	st, err := s.Get(ctx, Speech)
	if err != nil || !st.Ready() {
		return nil, "", err
	}
	return s.speechClient(st), st.Opt("voice"), nil
}

func (s *Store) speechClient(st Setting) *llm.Client {
	c := llm.New(st.URL(), st.Key, s.Rec)
	c.HTTP = s.http[Speech]
	c.SpeechModel = st.Opt("model")
	c.PriceChars, _ = strconv.ParseFloat(st.Opt("price_mchars"), 64)
	return c
}

func (s Setting) concurrency() int {
	n, err := strconv.Atoi(s.Opt("concurrency"))
	if err != nil || n < 1 {
		return 4
	}
	return min(n, 16)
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
	case Model:
		return s.modelClient(st).Check(ctx)
	case Speech:
		audio, _, err := s.speechClient(st).Speech(ctx, "你好，这是配音测试。", st.Opt("voice"), 1, "wav")
		if err != nil {
			return "", err
		}
		return fmt.Sprintf("Key 可用，%s 用音色 %s 合成了 %d KB 的声音", st.Opt("model"), st.Opt("voice"), len(audio)/1024), nil
	}
	return "", fmt.Errorf("unknown vendor %q", name)
}
