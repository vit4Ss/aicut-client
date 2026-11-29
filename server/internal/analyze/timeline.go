package analyze

// Timeline mode (docs/后端接口.md §2.1): the client sends the whole file as consecutive time windows with
// frames at known times, plus the picture changes it found itself. The model decides where the file is cut
// and describes every piece; cuts near a picture change move onto it (frame-exact), others onto the frame
// time the model picked. A window that continues the previous one's shot joins it.

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"math"
	"sort"
	"strconv"
	"strings"
	"sync"

	"aicut/server/internal/llm"
)

const (
	// A cut this close to a picture change the client found moves onto it.
	snapToCut = 1.0
	// No piece shorter than this.
	minPiece = 0.5
)

const timelineInstructions = `下面是视频素材「%s」（%s，共 %.1f 秒）按时间顺序的 %d 个时间窗口。每个窗口给了几帧画面，每帧前面标了它在素材里的时间（秒）。请把素材切分成剪辑用的片段：
- 在画面内容明显变化的地方切开：换场景、换主体、换动作、换景别或机位；同一个连续动作不要切碎，没有变化就整个窗口一个片段
- 每个片段的 start 是它从第几秒开始：每个窗口的第一个片段 start 等于窗口开头，后面的片段 start 必须是这个窗口里某一帧标出的时间
- continues：这个窗口开头和它前面的画面（上一个窗口的最后一帧，或者给出的「前面的画面」）是不是同一个镜头、同一个动作，是就写 true
每个片段再写：
` + fieldRules + `
输出格式：{"windows":[{"id":"…","continues":false,"parts":[{"start":0,"label":"…","description":"…","tags":["…"],"shot":"…","camera":"…","people":"…","ocr":"…","watermark":"…","quality":"…","use":"…"}]}]}
id 必须用下面给出的窗口 id 原样，每个窗口都要有。`

type rawPart struct {
	rawInsight
	Start flex `json:"start"`
}

type rawWindow struct {
	ID        flex      `json:"id"`
	Continues flexBool  `json:"continues"`
	Parts     []rawPart `json:"parts"`
}

// flexBool reads true / "true" / "是" / 1.
type flexBool bool

func (f *flexBool) UnmarshalJSON(b []byte) error {
	var v any
	if err := json.Unmarshal(b, &v); err != nil {
		return err
	}
	switch x := v.(type) {
	case bool:
		*f = flexBool(x)
	case float64:
		*f = x != 0
	case string:
		s := strings.ToLower(strings.TrimSpace(x))
		*f = s == "true" || s == "是" || s == "yes" || s == "1"
	}
	return nil
}

// window is one time window as the model answered it, after checking.
type window struct {
	continues bool
	parts     []part
}

type part struct {
	start float64
	in    Insight
}

func runTimeline(ctx context.Context, c *llm.Client, r *Request, o Options, res *Result) (*Result, error) {
	var lines []llm.Line
	var speechErr error
	var wg sync.WaitGroup
	if c.AudioModel != "" && r.AudioBase64 != "" {
		if audio, err := decodeAudio(r.AudioBase64); err == nil {
			wg.Add(1)
			go func() {
				defer wg.Done()
				lines, speechErr = withRetry(ctx, o, func() ([]llm.Line, error) {
					return c.Transcribe(ctx, audio, "audio.m4a", "audio/mp4", r.Asset.Duration)
				})
			}()
		}
	}

	wins := make([]Segment, len(r.Segments))
	copy(wins, r.Segments)
	sort.SliceStable(wins, func(i, j int) bool { return wins[i].Start < wins[j].Start })
	batches := splitWindows(wins)
	got := make([]map[string]window, len(batches))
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
			// the picture just before this batch, so the model can tell whether the first window continues it
			var before *contextFrame
			if i > 0 {
				prev := batches[i-1][len(batches[i-1])-1]
				if n := len(prev.Frames); n > 0 {
					before = &contextFrame{frame: prev.Frames[n-1], at: prev.Times[n-1]}
				}
			}
			got[i], errs[i] = withRetry(ctx, o, func() (map[string]window, error) {
				return cutWindows(ctx, c, r.Asset, batches[i], before)
			})
			if errs[i] != nil {
				return
			}
			// a window the answer left out: ask for it alone
			for k, w := range batches[i] {
				if _, ok := got[i][w.ID]; ok {
					continue
				}
				b := before
				if k > 0 {
					p := batches[i][k-1]
					b = &contextFrame{frame: p.Frames[len(p.Frames)-1], at: p.Times[len(p.Times)-1]}
				}
				one, err := withRetry(ctx, o, func() (map[string]window, error) {
					return cutWindows(ctx, c, r.Asset, []Segment{w}, b)
				})
				if err != nil {
					errs[i] = err
					return
				}
				ww, ok := one[w.ID]
				if !ok {
					errs[i] = &llm.Error{Message: "模型漏掉了时间窗口 " + w.ID}
					return
				}
				got[i][w.ID] = ww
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
	answers := map[string]window{}
	for _, m := range got {
		for k, v := range m {
			answers[k] = v
		}
	}
	res.Segments = assemble(wins, answers, r.Cuts)

	wg.Wait()
	if speechErr == nil && len(lines) > 0 {
		res.Transcript = lines
		res.Model += " + " + c.AudioModel
		for i := range res.Segments {
			res.Segments[i].Transcript = speechIn(lines, *res.Segments[i].Start, *res.Segments[i].End)
		}
	}
	res.Summary = summarize(ctx, c, r.Asset, res)
	return res, nil
}

type contextFrame struct {
	frame string
	at    float64
}

// splitWindows groups consecutive windows so one call carries at most 6 windows / 23 pictures (one place is
// kept for the picture before the batch). Frames and their times are thinned together.
func splitWindows(wins []Segment) [][]Segment {
	var out [][]Segment
	var cur []Segment
	imgs := 0
	for _, w := range wins {
		if len(w.Frames) > MaxFramesPerSeg {
			idx := make([]int, MaxFramesPerSeg)
			for i := range idx {
				idx[i] = i * (len(w.Frames) - 1) / (MaxFramesPerSeg - 1)
			}
			f, t := make([]string, 0, len(idx)), make([]float64, 0, len(idx))
			for _, i := range idx {
				f, t = append(f, w.Frames[i]), append(t, w.Times[i])
			}
			w.Frames, w.Times = f, t
		}
		if len(cur) > 0 && (len(cur) >= maxSegsPerCall || imgs+len(w.Frames) > maxImagesPerCall-1) {
			out = append(out, cur)
			cur, imgs = nil, 0
		}
		cur = append(cur, w)
		imgs += len(w.Frames)
	}
	if len(cur) > 0 {
		out = append(out, cur)
	}
	return out
}

func cutWindows(ctx context.Context, c *llm.Client, a Asset, wins []Segment, before *contextFrame) (map[string]window, error) {
	size := "画面尺寸未知"
	if a.Width > 0 && a.Height > 0 {
		size = fmt.Sprintf("%d×%d", a.Width, a.Height)
	}
	parts := []llm.Part{llm.Text(fmt.Sprintf(timelineInstructions, a.Name, size, a.Duration, len(wins)))}
	if before != nil {
		parts = append(parts, llm.Text(fmt.Sprintf("\n前面的画面（%.2f 秒，只用来判断 continues）：", before.at)), llm.JPEG(before.frame))
	}
	for _, w := range wins {
		parts = append(parts, llm.Text(fmt.Sprintf("\n窗口 id=%s，%.2f–%.2f 秒：", w.ID, w.Start, w.End)))
		for k, f := range w.Frames {
			parts = append(parts, llm.Text(fmt.Sprintf("%.2f 秒：", w.Times[k])), llm.JPEG(f))
		}
	}
	reply, _, err := c.Chat(ctx, []llm.Message{{Role: "system", Content: system}, {Role: "user", Content: parts}},
		llm.ChatOpts{MaxTokens: 900*len(wins) + 200, Temperature: 0.2, JSON: true})
	if err != nil {
		return nil, err
	}
	var out struct {
		Windows []rawWindow `json:"windows"`
	}
	if err := json.Unmarshal([]byte(jsonPart(reply)), &out); err != nil {
		return nil, &llm.Error{Message: "模型的回复不是要求的 JSON", Temporary: true}
	}
	m := map[string]window{}
	for _, rw := range out.Windows {
		id := strings.TrimSpace(string(rw.ID))
		var ps []part
		for _, rp := range rw.Parts {
			in := rp.clean()
			t, err := strconv.ParseFloat(strings.TrimSuffix(strings.TrimSpace(string(rp.Start)), "秒"), 64)
			if err != nil || in.Label == "" {
				continue
			}
			ps = append(ps, part{start: t, in: in})
		}
		if id != "" && len(ps) > 0 {
			m[id] = window{continues: bool(rw.Continues), parts: ps}
		}
	}
	if len(m) == 0 {
		return nil, &llm.Error{Message: "模型的回复里没有时间窗口", Temporary: true}
	}
	return m, nil
}

// assemble turns the answers into consecutive segments covering every window: pieces start where the model
// said (snapped onto a picture change or a frame time), each window's first piece at the window start, and a
// window that continues the previous shot joins the last piece.
func assemble(wins []Segment, answers map[string]window, cuts []float64) []Insight {
	var out []Insight
	for wi, w := range wins {
		a := answers[w.ID]
		ps := append([]part(nil), a.parts...)
		sort.SliceStable(ps, func(i, j int) bool { return ps[i].start < ps[j].start })
		var starts []float64
		var ins []Insight
		for k, p := range ps {
			s := w.Start
			if k > 0 {
				s = snapTime(p.start, cuts, w.Times)
			}
			if k > 0 && (s-starts[len(starts)-1] < minPiece || w.End-s < minPiece) {
				continue
			}
			starts = append(starts, s)
			ins = append(ins, p.in)
		}
		if len(starts) == 0 {
			// nothing usable came back for this window: one plain piece
			starts, ins = []float64{w.Start}, []Insight{{Label: "未识别的片段", Tags: []string{}}}
		}
		for k := range starts {
			end := w.End
			if k+1 < len(starts) {
				end = starts[k+1]
			}
			if k == 0 && wi > 0 && a.continues && len(out) > 0 {
				e := end
				out[len(out)-1].End = &e
				continue
			}
			s, e := starts[k], end
			in := ins[k]
			in.Start, in.End = &s, &e
			out = append(out, in)
		}
	}
	for i := range out {
		out[i].ID = fmt.Sprintf("t%03d", i+1)
	}
	return out
}

// snapTime: onto a picture change within snapToCut seconds, else onto the nearest frame time.
func snapTime(t float64, cuts, frames []float64) float64 {
	best, bd := t, math.Inf(1)
	for _, c := range cuts {
		if d := math.Abs(c - t); d <= snapToCut && d < bd {
			best, bd = c, d
		}
	}
	if !math.IsInf(bd, 1) {
		return best
	}
	bd = math.Inf(1)
	for _, f := range frames {
		if d := math.Abs(f - t); d < bd {
			best, bd = f, d
		}
	}
	return best
}

func decodeAudio(b64 string) ([]byte, error) {
	b, err := base64.StdEncoding.DecodeString(b64)
	if err == nil && len(b) == 0 {
		err = fmt.Errorf("empty audio")
	}
	return b, err
}
