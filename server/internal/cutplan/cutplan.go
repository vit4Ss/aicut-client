// Package cutplan does 初剪规划 (docs/后端接口.md §3): a text model picks segments, orders them and writes the
// narration for the brief; the answer is then checked and repaired (segments that exist, in/out inside them,
// 必用 segments present, length near the target, narration lines that don't overlap).
package cutplan

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"math"
	"sort"
	"strings"
	"time"
	"unicode/utf8"

	"aicut/server/internal/llm"
)

type Brief struct {
	Product       string   `json:"product"`
	SellingPoints []string `json:"selling_points"`
	Audience      string   `json:"audience"`
	Platforms     []string `json:"platforms"`
	Duration      float64  `json:"duration"` // seconds
	Aspect        string   `json:"aspect"`
}

type Segment struct {
	ID          string   `json:"id"`
	AssetID     string   `json:"asset_id"`
	AssetName   string   `json:"asset_name"`
	Start       float64  `json:"start"`
	End         float64  `json:"end"`
	Label       string   `json:"label"`
	Description string   `json:"description"`
	Tags        []string `json:"tags"`
	Pinned      bool     `json:"pinned"`
}

type RefShot struct {
	Start       float64 `json:"start"`
	End         float64 `json:"end"`
	Role        string  `json:"role"`
	Description string  `json:"description"`
}

type Reference struct {
	Title    string    `json:"title"`
	Duration float64   `json:"duration"`
	Shots    []RefShot `json:"shots"`
}

type Request struct {
	Brief     Brief      `json:"brief"`
	Segments  []Segment  `json:"segments"`
	Reference *Reference `json:"reference"`
}

type Clip struct {
	SegmentID string  `json:"segment_id"`
	SrcIn     float64 `json:"src_in"`
	SrcOut    float64 `json:"src_out"`
}

type Line struct {
	Text  string  `json:"text"`
	Start float64 `json:"start"`
}

type Result struct {
	Clips      []Clip `json:"clips"`
	Voice      []Line `json:"voice"`
	MusicStyle string `json:"music_style"`
}

const (
	MaxSegments = 1000
	// segments shown to the model at most (必用 and described ones first)
	promptSegments = 200
	// narration speed used to place lines (characters per second)
	charsPerSec = 6.
)

// Validate checks a request before anything is sent; the message goes to the user.
func Validate(r *Request) error {
	if r.Brief.Duration < 3 || r.Brief.Duration > 600 || math.IsNaN(r.Brief.Duration) {
		return errors.New("目标时长要在 3 到 600 秒之间")
	}
	if len(r.Segments) == 0 {
		return errors.New("没有可用的片段")
	}
	if len(r.Segments) > MaxSegments {
		return fmt.Errorf("片段太多（最多 %d 个）", MaxSegments)
	}
	for _, s := range r.Segments {
		if s.ID == "" || s.End <= s.Start {
			return errors.New("片段的 id 或起止时间不对")
		}
	}
	return nil
}

const system = "你是抖音、TikTok 带货短视频的剪辑师。你根据商家的宣传任务，从素材片段里挑镜头、排顺序、写旁白。只用给出的片段，不编造画面。只输出 JSON，不要输出别的文字。"

func prompt(r *Request) string {
	b := r.Brief
	var sb strings.Builder
	fmt.Fprintf(&sb, "宣传任务：\n- 卖什么：%s\n", or(b.Product, "（没写）"))
	if len(b.SellingPoints) > 0 {
		fmt.Fprintf(&sb, "- 卖点：%s\n", strings.Join(b.SellingPoints, "；"))
	}
	if b.Audience != "" {
		fmt.Fprintf(&sb, "- 拍给谁看：%s\n", b.Audience)
	}
	if len(b.Platforms) > 0 {
		fmt.Fprintf(&sb, "- 发布到：%s\n", strings.Join(b.Platforms, "、"))
	}
	fmt.Fprintf(&sb, "- 成片时长：%.0f 秒；画幅 %s\n\n", b.Duration, or(b.Aspect, "9:16"))
	if ref := r.Reference; ref != nil && len(ref.Shots) > 0 {
		fmt.Fprintf(&sb, "照这条参考片的结构剪（%d 个镜头，共 %.0f 秒），镜头数量、节奏和每镜的作用尽量对应：\n", len(ref.Shots), ref.Duration)
		for i, s := range ref.Shots {
			if i >= 40 {
				break
			}
			fmt.Fprintf(&sb, "%d. %.1f 秒 · %s · %s\n", i+1, s.End-s.Start, s.Role, clip(s.Description, 50))
		}
		sb.WriteString("\n")
	}
	sb.WriteString(`规则：
1. 只从下面的片段里挑，按成片顺序排，总时长尽量等于成片时长（相差不超过 1 秒）。
2. 标了「必用」的片段一定要用上。
3. 同一个片段只用一次。每个镜头一般 1.5 到 4 秒，可以只用片段中间的一部分，但 src_in、src_out 必须在这个片段的起止时间之内。
4. 开头 3 秒要抓人：最有看点的画面或产品亮相；结尾给产品和购买理由。
5. 旁白口语、短句，每句不超过 15 个字；按每秒约 6 个字估算一句话说多久，句子之间不重叠，最后一句在成片结束前说完；围绕卖点写，不用「最」「第一」「100%」这类极限词，不夸大功效。
6. music_style 用几个字说适合的配乐风格，比如「轻快原声」。

输出格式：{"clips":[{"segment_id":"…","src_in":0.0,"src_out":0.0}],"voice":[{"text":"…","start":0.0}],"music_style":"…"}
voice 里的 start 是这句旁白在成片里开始的秒数。

片段（id | 素材 | 起止 | 时长 | 标记 | 内容）：
`)
	for _, s := range pick(r.Segments, promptSegments) {
		mark := ""
		if s.Pinned {
			mark = "必用"
		}
		what := s.Label
		if s.Description != "" && s.Description != s.Label {
			what += "：" + clip(s.Description, 60)
		}
		if len(s.Tags) > 0 {
			what += "（" + strings.Join(s.Tags, "、") + "）"
		}
		fmt.Fprintf(&sb, "%s | %s | %.1f–%.1f | %.1f 秒 | %s | %s\n", s.ID, clip(s.AssetName, 20), s.Start, s.End, s.End-s.Start, mark, what)
	}
	return sb.String()
}

// pick keeps at most n segments for the prompt: 必用 first, then described ones, in their original order.
func pick(segs []Segment, n int) []Segment {
	if len(segs) <= n {
		return segs
	}
	rank := func(s Segment) int {
		switch {
		case s.Pinned:
			return 0
		case s.Description != "":
			return 1
		}
		return 2
	}
	idx := make([]int, len(segs))
	for i := range idx {
		idx[i] = i
	}
	sort.SliceStable(idx, func(a, b int) bool { return rank(segs[idx[a]]) < rank(segs[idx[b]]) })
	idx = idx[:n]
	sort.Ints(idx)
	out := make([]Segment, n)
	for i, j := range idx {
		out[i] = segs[j]
	}
	return out
}

func or(s, def string) string {
	if strings.TrimSpace(s) == "" {
		return def
	}
	return s
}

func clip(s string, n int) string {
	s = strings.Join(strings.Fields(s), " ")
	if utf8.RuneCountInString(s) <= n {
		return s
	}
	return string([]rune(s)[:n]) + "…"
}

func jsonPart(s string) string {
	i, j := strings.Index(s, "{"), strings.LastIndex(s, "}")
	if i < 0 || j < i {
		return s
	}
	return s[i : j+1]
}

// Run asks the model (twice more on temporary trouble or an unusable answer) and repairs its plan.
func Run(ctx context.Context, c *llm.Client, r *Request) (*Result, error) {
	msgs := []llm.Message{{Role: "system", Content: system}, {Role: "user", Content: prompt(r)}}
	var lastErr error
	wait := time.Second
	for try := 0; try < 3; try++ {
		if try > 0 {
			select {
			case <-time.After(wait):
			case <-ctx.Done():
				return nil, lastErr
			}
			wait *= 2
		}
		reply, _, err := c.Chat(ctx, msgs, llm.ChatOpts{MaxTokens: 1500, Temperature: 0.4, JSON: true})
		if err != nil {
			lastErr = err
			var e *llm.Error
			if errors.As(err, &e) && !e.Temporary {
				return nil, err
			}
			continue
		}
		var raw Result
		if err := json.Unmarshal([]byte(jsonPart(reply)), &raw); err != nil {
			lastErr = &llm.Error{Message: "模型的回复不是要求的 JSON", Temporary: true}
			continue
		}
		res := Repair(r, raw)
		if len(res.Clips) == 0 {
			lastErr = &llm.Error{Message: "模型没有挑出能用的片段", Temporary: true}
			continue
		}
		return &res, nil
	}
	return nil, lastErr
}

// Repair makes the model's plan safe to use: known segments only, each once, in/out inside the segment,
// 必用 segments present, total length close to the target, narration in order without overlaps.
func Repair(r *Request, raw Result) Result {
	segs := map[string]Segment{}
	for _, s := range r.Segments {
		segs[s.ID] = s
	}
	target := r.Brief.Duration
	used := map[string]bool{}
	var clips []Clip
	for _, c := range raw.Clips {
		s, ok := segs[strings.TrimSpace(c.SegmentID)]
		if !ok || used[s.ID] {
			continue
		}
		in := clamp(c.SrcIn, s.Start, s.End)
		out := clamp(c.SrcOut, in, s.End)
		if out-in < 0.5 {
			in, out = middle(s, 2.5)
		}
		used[s.ID] = true
		clips = append(clips, Clip{s.ID, round(in), round(out)})
	}
	// 必用 segments the model left out go before the last shot (the closing one stays last).
	for _, s := range r.Segments {
		if !s.Pinned || used[s.ID] {
			continue
		}
		in, out := middle(s, 3)
		c := Clip{s.ID, round(in), round(out)}
		used[s.ID] = true
		if len(clips) > 1 {
			clips = append(clips[:len(clips)-1], c, clips[len(clips)-1])
		} else {
			clips = append(clips, c)
		}
	}
	// Too long: shorten the longest shots down to 1.5 s, then drop shots from the end (never 必用).
	total := func() float64 {
		t := 0.
		for _, c := range clips {
			t += c.SrcOut - c.SrcIn
		}
		return t
	}
	for total() > target+1 {
		excess := total() - target
		li := -1
		for i, c := range clips {
			if c.SrcOut-c.SrcIn > 1.5+1e-9 && (li < 0 || c.SrcOut-c.SrcIn > clips[li].SrcOut-clips[li].SrcIn) {
				li = i
			}
		}
		if li >= 0 {
			c := &clips[li]
			cut := math.Min(excess, c.SrcOut-c.SrcIn-1.5)
			c.SrcIn, c.SrcOut = round(c.SrcIn+cut/2), round(c.SrcOut-cut/2)
			continue
		}
		dropped := false
		for i := len(clips) - 1; i >= 0; i-- {
			if !segs[clips[i].SegmentID].Pinned {
				clips = append(clips[:i], clips[i+1:]...)
				dropped = true
				break
			}
		}
		if !dropped {
			break
		}
	}
	length := total()

	var voice []Line
	lines := append([]Line(nil), raw.Voice...)
	sort.SliceStable(lines, func(a, b int) bool { return lines[a].Start < lines[b].Start })
	free := 0.
	for _, l := range lines {
		text := strings.TrimSpace(l.Text)
		if text == "" {
			continue
		}
		start := math.Max(clamp(l.Start, 0, length), free)
		dur := float64(utf8.RuneCountInString(text)) / charsPerSec
		if start+dur > length+0.5 {
			continue
		}
		voice = append(voice, Line{text, round(start)})
		free = start + dur
	}
	if clips == nil {
		clips = []Clip{}
	}
	if voice == nil {
		voice = []Line{}
	}
	return Result{Clips: clips, Voice: voice, MusicStyle: clip(strings.TrimSpace(raw.MusicStyle), 12)}
}

func middle(s Segment, max float64) (float64, float64) {
	l := math.Min(s.End-s.Start, max)
	mid := (s.Start + s.End) / 2
	return mid - l/2, mid + l/2
}

func clamp(v, lo, hi float64) float64 {
	if math.IsNaN(v) {
		return lo
	}
	return math.Max(lo, math.Min(hi, v))
}

func round(v float64) float64 { return math.Round(v*100) / 100 }
