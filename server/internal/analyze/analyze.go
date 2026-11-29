// Package analyze does 素材理解 (docs/后端接口.md §2): the client's key frames per segment go to a vision
// model in batches, the audio optionally to a speech model; the answers are cleaned up into the fixed
// vocabulary the client filters on (景别, 画质, 用途).
package analyze

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"math"
	"strings"
	"sync"
	"time"
	"unicode/utf8"

	"aicut/server/internal/llm"
)

type Asset struct {
	Name     string  `json:"name"`
	Duration float64 `json:"duration"`
	Width    int     `json:"width"`
	Height   int     `json:"height"`
}

type Segment struct {
	ID     string   `json:"id"`
	Start  float64  `json:"start"`
	End    float64  `json:"end"`
	Frames []string `json:"frames"` // base64 JPEG
	// Times is when each frame is (seconds into the file); required in timeline mode.
	Times []float64 `json:"times,omitempty"`
}

// ModeTimeline: the segments are time windows covering the file, and the model decides where the file is
// cut (docs/后端接口.md §2.1). Without it the client's segments are only described.
const ModeTimeline = "timeline"

type Request struct {
	Asset    Asset     `json:"asset"`
	Mode     string    `json:"mode,omitempty"`
	Segments []Segment `json:"segments"`
	// Cuts: picture changes the client found (seconds, frame-exact); timeline cuts near one move onto it.
	Cuts        []float64 `json:"cuts,omitempty"`
	AudioBase64 string    `json:"audio_base64"`
}

type Insight struct {
	ID          string   `json:"id"`
	Label       string   `json:"label"`
	Description string   `json:"description"`
	Tags        []string `json:"tags"`
	Transcript  string   `json:"transcript,omitempty"`
	Shot        string   `json:"shot"`
	Camera      string   `json:"camera"`
	People      string   `json:"people"`
	OCR         string   `json:"ocr"`
	Watermark   string   `json:"watermark"`
	Quality     string   `json:"quality"`
	Use         string   `json:"use"`
	// Start and End: in timeline mode, where this segment is in the file.
	Start *float64 `json:"start,omitempty"`
	End   *float64 `json:"end,omitempty"`
}

type Result struct {
	Segments   []Insight  `json:"segments"`
	Summary    string     `json:"summary"`
	Transcript []llm.Line `json:"transcript"`
	Model      string     `json:"model"`
}

// Limits on what one request may carry.
const (
	MaxSegments      = 400
	MaxFramesPerSeg  = 8
	maxSegsPerCall   = 6
	maxImagesPerCall = 24
)

// Validate checks a request before anything is charged or sent; the message goes to the user.
func Validate(r *Request) error {
	if r.Asset.Duration <= 0 || math.IsNaN(r.Asset.Duration) || r.Asset.Duration > 6*3600 {
		return errors.New("素材时长不对")
	}
	if len(r.Segments) == 0 {
		return errors.New("没有片段")
	}
	if len(r.Segments) > MaxSegments {
		return fmt.Errorf("一条素材最多 %d 个片段", MaxSegments)
	}
	seen := map[string]bool{}
	for _, s := range r.Segments {
		if s.ID == "" || seen[s.ID] {
			return errors.New("片段 id 为空或重复")
		}
		seen[s.ID] = true
		if len(s.Frames) == 0 {
			return fmt.Errorf("片段 %s 没有画面", s.ID)
		}
		if s.End < s.Start {
			return fmt.Errorf("片段 %s 的起止时间不对", s.ID)
		}
		if r.Mode == ModeTimeline {
			if len(s.Times) != len(s.Frames) {
				return fmt.Errorf("片段 %s 的画面和时间对不上", s.ID)
			}
			for _, t := range s.Times {
				if t < s.Start-0.01 || t > s.End+0.01 || math.IsNaN(t) {
					return fmt.Errorf("片段 %s 的画面时间不在片段里", s.ID)
				}
			}
		}
	}
	if r.Mode != "" && r.Mode != ModeTimeline {
		return errors.New("不认识的分析方式")
	}
	return nil
}

// Options: how hard to push the model service.
type Options struct {
	Concurrency int           // calls at the same time (default 4)
	Retries     int           // extra tries per batch on temporary errors (0 = default 2, negative = none)
	Backoff     time.Duration // first wait between tries (default 1 s, doubles)
}

// Run analyzes every segment. It fails as a whole (nothing is charged) if any batch keeps failing;
// a failing transcript or summary only leaves those empty.
func Run(ctx context.Context, c *llm.Client, r *Request, o Options) (*Result, error) {
	if o.Concurrency <= 0 {
		o.Concurrency = 4
	}
	if o.Retries < 0 {
		o.Retries = 0
	} else if o.Retries == 0 {
		o.Retries = 2
	}
	if o.Backoff == 0 {
		o.Backoff = time.Second
	}
	res := &Result{Model: c.Model}
	if r.Mode == ModeTimeline {
		return runTimeline(ctx, c, r, o, res)
	}

	// Speech runs next to the pictures.
	var lines []llm.Line
	var speechErr error
	var wg sync.WaitGroup
	if c.AudioModel != "" && r.AudioBase64 != "" {
		audio, err := base64.StdEncoding.DecodeString(r.AudioBase64)
		if err == nil && len(audio) > 0 {
			wg.Add(1)
			go func() {
				defer wg.Done()
				lines, speechErr = withRetry(ctx, o, func() ([]llm.Line, error) {
					return c.Transcribe(ctx, audio, "audio.m4a", "audio/mp4", r.Asset.Duration)
				})
			}()
		}
	}

	batches := split(r.Segments)
	found := make([]map[string]Insight, len(batches))
	errs := make([]error, len(batches))
	sem := make(chan struct{}, o.Concurrency)
	var bw sync.WaitGroup
	for i := range batches {
		bw.Add(1)
		go func(i int) {
			defer bw.Done()
			select {
			case sem <- struct{}{}:
			case <-ctx.Done():
				errs[i] = ctx.Err()
				return
			}
			defer func() { <-sem }()
			found[i], errs[i] = withRetry(ctx, o, func() (map[string]Insight, error) {
				return describe(ctx, c, r.Asset, batches[i])
			})
			// A batch that came back without some segments: ask for those one by one.
			if errs[i] == nil {
				for _, s := range batches[i] {
					if _, ok := found[i][s.ID]; ok {
						continue
					}
					one, err := withRetry(ctx, o, func() (map[string]Insight, error) {
						return describe(ctx, c, r.Asset, []Segment{s})
					})
					if err != nil {
						errs[i] = err
						return
					}
					if in, ok := one[s.ID]; ok {
						found[i][s.ID] = in
					} else {
						errs[i] = &llm.Error{Message: "模型漏掉了片段 " + s.ID}
						return
					}
				}
			}
		}(i)
	}
	bw.Wait()
	for _, err := range errs {
		if err != nil {
			wg.Wait()
			return nil, err
		}
	}
	for i, b := range batches {
		for _, s := range b {
			res.Segments = append(res.Segments, found[i][s.ID])
		}
	}

	wg.Wait()
	if speechErr == nil && len(lines) > 0 {
		res.Transcript = lines
		res.Model += " + " + c.AudioModel
		for i, s := range r.Segments {
			res.Segments[i].Transcript = speechIn(lines, s.Start, s.End)
		}
	}
	res.Summary = summarize(ctx, c, r.Asset, res)
	return res, nil
}

func withRetry[T any](ctx context.Context, o Options, f func() (T, error)) (T, error) {
	wait := o.Backoff
	var v T
	var err error
	for try := 0; ; try++ {
		v, err = f()
		if err == nil || try >= o.Retries || ctx.Err() != nil {
			return v, err
		}
		var e *llm.Error
		if errors.As(err, &e) && !e.Temporary {
			return v, err
		}
		select {
		case <-time.After(wait):
		case <-ctx.Done():
			return v, err
		}
		wait *= 2
	}
}

// split groups consecutive segments so one call carries at most 6 segments / 24 pictures.
func split(segs []Segment) [][]Segment {
	var out [][]Segment
	var cur []Segment
	imgs := 0
	for _, s := range segs {
		s.Frames = pick(s.Frames, MaxFramesPerSeg)
		if len(cur) > 0 && (len(cur) >= maxSegsPerCall || imgs+len(s.Frames) > maxImagesPerCall) {
			out = append(out, cur)
			cur, imgs = nil, 0
		}
		cur = append(cur, s)
		imgs += len(s.Frames)
	}
	if len(cur) > 0 {
		out = append(out, cur)
	}
	return out
}

// pick keeps at most n frames, evenly spread, first and last included.
func pick(frames []string, n int) []string {
	if len(frames) <= n {
		return frames
	}
	out := make([]string, n)
	for i := range n {
		out[i] = frames[i*(len(frames)-1)/(n-1)]
	}
	return out
}

const system = "你是短视频剪辑助手，负责看素材片段的画面，给剪辑师写简洁、准确的中文说明。只描述画面里真实看到的东西，不要编造。只输出 JSON，不要输出别的文字。"

const instructions = `下面是视频素材「%s」（%s，共 %.1f 秒）里的 %d 个片段，每个片段给了按时间顺序抽出的几帧画面。请逐个片段写：
` + fieldRules + `
输出格式：{"segments":[{"id":"…","label":"…","description":"…","tags":["…"],"shot":"…","camera":"…","people":"…","ocr":"…","watermark":"…","quality":"…","use":"…"}]}
id 必须用下面给出的原样，每个片段都要有。`

// fieldRules: what to write about every segment (both modes).
const fieldRules = `- label：8 到 16 个字的短标题，说清主体和动作，例如「热水沿滤杯绕圈注入」
- description：一到两句话，写主体、动作、场景、光线、景别和运镜
- tags：3 到 8 个关键词（物体、动作、场景、风格）
- shot：景别，只能是 远景、全景、中景、近景、特写 之一
- camera：运镜，例如 固定、推、拉、摇、移、跟拍、手持晃动
- people：人物情况，例如「无」「1 人，露脸」「只有手」
- ocr：画面里能看清的文字（字幕、包装上的字），看不清或没有就写空字符串
- watermark：水印、台标或 Logo 及位置，例如「右下角 抖音水印」，没有就写空字符串
- quality：画质，只能是 清晰、模糊、抖动、过暗 之一
- use：用途建议，只能是 开场、产品特写、使用场景、空镜、收尾 之一`

func describe(ctx context.Context, c *llm.Client, a Asset, segs []Segment) (map[string]Insight, error) {
	size := "画面尺寸未知"
	if a.Width > 0 && a.Height > 0 {
		size = fmt.Sprintf("%d×%d", a.Width, a.Height)
	}
	parts := []llm.Part{llm.Text(fmt.Sprintf(instructions, a.Name, size, a.Duration, len(segs)))}
	for _, s := range segs {
		parts = append(parts, llm.Text(fmt.Sprintf("\n片段 id=%s，%.1f–%.1f 秒，%d 帧：", s.ID, s.Start, s.End, len(s.Frames))))
		for _, f := range s.Frames {
			parts = append(parts, llm.JPEG(f))
		}
	}
	reply, _, err := c.Chat(ctx, []llm.Message{{Role: "system", Content: system}, {Role: "user", Content: parts}},
		llm.ChatOpts{MaxTokens: 450*len(segs) + 200, Temperature: 0.2, JSON: true})
	if err != nil {
		return nil, err
	}
	var out struct {
		Segments []rawInsight `json:"segments"`
	}
	if err := json.Unmarshal([]byte(jsonPart(reply)), &out); err != nil {
		return nil, &llm.Error{Message: "模型的回复不是要求的 JSON", Temporary: true}
	}
	m := map[string]Insight{}
	for _, ri := range out.Segments {
		in := ri.clean()
		if in.ID != "" && in.Label != "" {
			m[in.ID] = in
		}
	}
	if len(m) == 0 {
		return nil, &llm.Error{Message: "模型的回复里没有片段", Temporary: true}
	}
	return m, nil
}

// jsonPart cuts the JSON object out of a reply that may be wrapped in ``` fences or prose.
func jsonPart(s string) string {
	i, j := strings.Index(s, "{"), strings.LastIndex(s, "}")
	if i < 0 || j < i {
		return s
	}
	return s[i : j+1]
}

// flex reads a string, a number, a bool or a list (joined) — models are not always strict.
type flex string

func (f *flex) UnmarshalJSON(b []byte) error {
	var v any
	if err := json.Unmarshal(b, &v); err != nil {
		return err
	}
	*f = flex(flatten(v))
	return nil
}

func flatten(v any) string {
	switch x := v.(type) {
	case nil:
		return ""
	case string:
		return x
	case []any:
		var p []string
		for _, e := range x {
			if s := flatten(e); s != "" {
				p = append(p, s)
			}
		}
		return strings.Join(p, "、")
	case map[string]any:
		b, _ := json.Marshal(x)
		return string(b)
	}
	return fmt.Sprint(v)
}

type tagList []string

func (t *tagList) UnmarshalJSON(b []byte) error {
	var v any
	if err := json.Unmarshal(b, &v); err != nil {
		return err
	}
	switch x := v.(type) {
	case []any:
		for _, e := range x {
			if s := strings.TrimSpace(flatten(e)); s != "" {
				*t = append(*t, s)
			}
		}
	case string:
		for _, s := range strings.FieldsFunc(x, func(r rune) bool { return strings.ContainsRune(",，、;；/ ", r) }) {
			if s = strings.TrimSpace(s); s != "" {
				*t = append(*t, s)
			}
		}
	}
	return nil
}

type rawInsight struct {
	ID          flex    `json:"id"`
	Label       flex    `json:"label"`
	Description flex    `json:"description"`
	Tags        tagList `json:"tags"`
	Shot        flex    `json:"shot"`
	Camera      flex    `json:"camera"`
	People      flex    `json:"people"`
	OCR         flex    `json:"ocr"`
	Watermark   flex    `json:"watermark"`
	Quality     flex    `json:"quality"`
	Use         flex    `json:"use"`
}

var (
	shots     = []string{"特写", "近景", "中景", "全景", "远景"}
	qualities = []string{"清晰", "模糊", "抖动", "过暗"}
	uses      = []string{"开场", "产品特写", "使用场景", "空镜", "收尾"}
	nothing   = []string{"无", "没有", "none", "null", "n/a", "无水印", "无文字", "空"}
)

// oneOf maps a free answer onto the fixed words ("大特写" → 特写, "中近景" → 近景); "" if none fits.
func oneOf(s string, words []string) string {
	for _, w := range words {
		if strings.Contains(s, w) {
			return w
		}
	}
	return ""
}

func trimRunes(s string, n int) string {
	s = strings.TrimSpace(s)
	if utf8.RuneCountInString(s) <= n {
		return s
	}
	return string([]rune(s)[:n])
}

func empty(s string) string {
	t := strings.TrimSpace(s)
	for _, w := range nothing {
		if strings.EqualFold(t, w) {
			return ""
		}
	}
	return t
}

func (r rawInsight) clean() Insight {
	in := Insight{
		ID:          strings.TrimSpace(string(r.ID)),
		Label:       trimRunes(strings.Trim(string(r.Label), "「」\"'。"), 24),
		Description: trimRunes(string(r.Description), 300),
		Shot:        oneOf(string(r.Shot), shots),
		Camera:      trimRunes(string(r.Camera), 20),
		People:      trimRunes(string(r.People), 30),
		OCR:         trimRunes(empty(string(r.OCR)), 200),
		Watermark:   trimRunes(empty(string(r.Watermark)), 60),
		Quality:     oneOf(string(r.Quality), qualities),
		Use:         oneOf(string(r.Use), uses),
	}
	if in.Use == "" && strings.Contains(string(r.Use), "特写") {
		in.Use = "产品特写"
	}
	seen := map[string]bool{}
	for _, t := range r.Tags {
		t = trimRunes(t, 12)
		if t != "" && !seen[t] && len(in.Tags) < 10 {
			seen[t] = true
			in.Tags = append(in.Tags, t)
		}
	}
	if in.Tags == nil {
		in.Tags = []string{}
	}
	return in
}

// speechIn joins the lines whose middle falls inside [start, end].
func speechIn(lines []llm.Line, start, end float64) string {
	var p []string
	for _, l := range lines {
		mid := (l.Start + l.End) / 2
		if mid >= start && mid < end {
			p = append(p, l.Text)
		}
	}
	return strings.Join(p, " ")
}

// summarize writes one paragraph about the whole file from the segment notes; "" if the model fails.
func summarize(ctx context.Context, c *llm.Client, a Asset, res *Result) string {
	var b strings.Builder
	fmt.Fprintf(&b, "素材「%s」，共 %.0f 秒。各片段：\n", a.Name, a.Duration)
	for _, s := range res.Segments {
		line := s.Label + "：" + s.Description
		if b.Len()+len(line) > 6000 {
			break
		}
		b.WriteString("- " + line + "\n")
	}
	if len(res.Transcript) > 0 {
		var speech []string
		n := 0
		for _, l := range res.Transcript {
			if n += len(l.Text); n > 2000 {
				break
			}
			speech = append(speech, l.Text)
		}
		b.WriteString("口播：" + strings.Join(speech, " ") + "\n")
	}
	b.WriteString("\n用两三句话概括这条素材拍了什么、适合剪什么样的短视频，直接输出这段话。")
	sctx, cancel := context.WithTimeout(ctx, 40*time.Second)
	defer cancel()
	reply, _, err := c.Chat(sctx, []llm.Message{{Role: "system", Content: system[:strings.Index(system, "只输出")]}, {Role: "user", Content: b.String()}},
		llm.ChatOpts{MaxTokens: 300, Temperature: 0.3})
	if err != nil {
		return ""
	}
	return trimRunes(strings.Trim(strings.TrimSpace(reply), "「」\""), 400)
}
