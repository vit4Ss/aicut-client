package api_test

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"regexp"
	"strings"
	"sync/atomic"
	"testing"

	"aicut/server/internal/vendors"
)

var segIDRe = regexp.MustCompile(`片段 id=([^，]+)，`)
var winRe = regexp.MustCompile(`窗口 id=([^，]+)，([0-9.]+)–([0-9.]+) 秒`)
var cutSegRe = regexp.MustCompile(`(s\d+) \| `)

// fakeModel answers like an OpenAI-compatible service, a little sloppily (fences, numbers, free words).
func fakeModel(t *testing.T, calls *atomic.Int32) *httptest.Server {
	return httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") != "Bearer mk-test-key" {
			w.WriteHeader(http.StatusUnauthorized)
			w.Write([]byte(`{"error": {"message": "bad key"}}`))
			return
		}
		calls.Add(1)
		switch r.URL.Path {
		case "/v1/audio/transcriptions":
			if err := r.ParseMultipartForm(1 << 20); err != nil || r.FormValue("model") != "fake-asr" || r.MultipartForm.File["file"] == nil {
				t.Errorf("transcription form: %v %v", err, r.Form)
			}
			w.Write([]byte(`{"text": "水温九十二度 慢慢绕圈", "segments": [{"start": 1.0, "end": 3.0, "text": "水温九十二度"}, {"start": 20.5, "end": 22.5, "text": "慢慢绕圈"}]}`))
		case "/v1/chat/completions":
			var body struct {
				Model    string `json:"model"`
				Messages []struct {
					Content json.RawMessage `json:"content"`
				} `json:"messages"`
			}
			json.NewDecoder(r.Body).Decode(&body)
			if body.Model != "fake-vl" {
				t.Errorf("model %q", body.Model)
			}
			last := string(body.Messages[len(body.Messages)-1].Content)
			reply := func(content string) {
				b, _ := json.Marshal(map[string]any{
					"choices": []any{map[string]any{"message": map[string]any{"content": content}}},
					"usage":   map[string]int{"prompt_tokens": 1000, "completion_tokens": 200},
				})
				w.Write(b)
			}
			if strings.Contains(last, "改短") || strings.Contains(last, "还是太长了") { // 旁白改短: too long the first time, short enough when pressed
				if strings.Contains(last, "还是太长了") {
					reply("「随行套装，一包带走。」")
				} else {
					reply("改写后：RIDGE 随行咖啡套装，磨豆冲煮收纳全都装进一个包")
				}
				return
			}
			if strings.Contains(last, "宣传任务") { // 初剪规划: use the first segment listed and a made-up one; leave out the 必用 one
				ids := cutSegRe.FindAllStringSubmatch(last, -1)
				reply(fmt.Sprintf(`{"clips": [{"segment_id": %q, "src_in": 0, "src_out": 3}, {"segment_id": "nope", "src_in": 0, "src_out": 2}],
					"voice": [{"text": "清晨的山里", "start": 0}, {"text": "三分钟现冲一杯", "start": 0.5}], "music_style": "轻快原声"}`, ids[0][1]))
				return
			}
			if !strings.HasPrefix(last, "[") { // the summary: plain text
				reply("户外手冲咖啡的全过程，适合剪成产品使用场景短片。")
				return
			}
			if strings.Contains(last, "时间窗口") { // timeline mode: w1 one piece, w2 continues it then cuts at 13.4, w3 new
				var ws []string
				for _, m := range winRe.FindAllStringSubmatch(last, -1) {
					piece := func(start, label string) string {
						return fmt.Sprintf(`{"start": %s, "label": %q, "description": "画面。", "tags": ["咖啡"], "shot": "近景", "camera": "固定", "people": "无", "ocr": "", "watermark": "", "quality": "清晰", "use": "使用场景"}`, start, label)
					}
					switch m[1] {
					case "w2":
						ws = append(ws, fmt.Sprintf(`{"id": "w2", "continues": true, "parts": [%s, %s]}`, piece(m[2], "注水"), piece("13.4", "收纳")))
					default:
						ws = append(ws, fmt.Sprintf(`{"id": %q, "continues": false, "parts": [%s]}`, m[1], piece(m[2], "镜头 "+m[1])))
					}
				}
				reply(`{"windows": [` + strings.Join(ws, ",") + `]}`)
				return
			}
			if strings.Contains(last, "boom") {
				w.WriteHeader(http.StatusInternalServerError)
				w.Write([]byte(`{"error": {"message": "overloaded"}}`))
				return
			}
			images := strings.Count(last, "data:image/jpeg;base64,")
			var segs []string
			for i, m := range segIDRe.FindAllStringSubmatch(last, -1) {
				if strings.Contains(last, "drop-one") && i == 1 && len(segIDRe.FindAllString(last, -1)) > 1 {
					continue // leave one out: the server must ask again for it alone
				}
				segs = append(segs, fmt.Sprintf(`{"id": %q, "label": "「画面 %s」", "description": "手冲壶注水，杯口冒热气。", "tags": "注水, 滤杯，热气",
					"shot": "中近景", "camera": "固定", "people": 1, "ocr": "无", "watermark": "", "quality": "非常清晰", "use": "产品特写镜头"}`, m[1], m[1]))
			}
			if images == 0 {
				t.Error("no images sent")
			}
			reply("```json\n{\"segments\": [" + strings.Join(segs, ",") + "]}\n```")
		default:
			w.WriteHeader(http.StatusNotFound)
		}
	}))
}

type analyzeResp struct {
	Segments []struct {
		ID, Label, Shot, Quality, Use, People, OCR, Transcript string
		Tags                                                   []string
	}
	Summary    string
	Transcript []struct {
		Start, End float64
		Text       string
	}
	Model       string
	CreditsUsed int64 `json:"credits_used"`
}

func analyzeReq(name string, n int, dur float64) map[string]any {
	var segs []map[string]any
	for i := range n {
		segs = append(segs, map[string]any{"id": fmt.Sprintf("s%02d", i), "start": float64(i * 5), "end": float64(i*5 + 5),
			"frames": []string{"aGVsbG8=", "aGVsbG8=", "aGVsbG8="}})
	}
	return map[string]any{"asset": map[string]any{"name": name, "duration": dur, "width": 1920, "height": 1080},
		"segments": segs, "audio_base64": "AAAAAAAA"}
}

func TestAnalyzeSegments(t *testing.T) {
	e := setup(t, "tk-test-key")
	ctx := context.Background()
	var calls atomic.Int32
	m := fakeModel(t, &calls)
	defer m.Close()

	var er errResp
	if st := e.do("POST", "/v1/analyze/segments", analyzeReq("冲煮实拍 B.mp4", 8, 40), &er); st != http.StatusServiceUnavailable || er.Error.Code != "service_unavailable" {
		t.Fatalf("without a model: %d %+v", st, er)
	}
	if _, err := e.vend.Update(ctx, vendors.Model, "test", vendors.Edit{Enabled: true, Base: m.URL + "/v1", NewKey: "mk-test-key",
		Options: map[string]string{"vision_model": "fake-vl", "audio_model": "fake-asr", "price_in": "1", "price_out": "2", "concurrency": "3"}}); err != nil {
		t.Fatal(err)
	}
	if msg, err := e.vend.Check(ctx, vendors.Model); err != nil || !strings.Contains(msg, "fake-vl") {
		t.Fatalf("check: %q %v", msg, err)
	}

	// 8 segments → 2 batches, plus the speech and the summary.
	calls.Store(0)
	var res analyzeResp
	if st := e.do("POST", "/v1/analyze/segments", analyzeReq("冲煮实拍 B.mp4", 8, 40), &res); st != http.StatusOK {
		t.Fatalf("analyze: %d", st)
	}
	if len(res.Segments) != 8 || calls.Load() != 4 {
		t.Fatalf("segments %d, calls %d", len(res.Segments), calls.Load())
	}
	s0 := res.Segments[0]
	if s0.ID != "s00" || s0.Label != "画面 s00" || s0.Shot != "近景" || s0.Quality != "清晰" || s0.Use != "产品特写" || s0.People != "1" || s0.OCR != "" ||
		strings.Join(s0.Tags, "|") != "注水|滤杯|热气" {
		t.Fatalf("cleaned insight: %+v", s0)
	}
	if s0.Transcript != "水温九十二度" || res.Segments[4].Transcript != "慢慢绕圈" || res.Segments[1].Transcript != "" || len(res.Transcript) != 2 {
		t.Fatalf("speech: %+v %+v", res.Segments, res.Transcript)
	}
	if res.Summary == "" || res.Model != "fake-vl + fake-asr" || res.CreditsUsed != 1 {
		t.Fatalf("summary %q model %q credits %d", res.Summary, res.Model, res.CreditsUsed)
	}
	var credits int64
	var cost float64
	e.pool.QueryRow(ctx, `select credits from users where id = $1`, e.user.ID).Scan(&credits)
	e.pool.QueryRow(ctx, `select coalesce(sum(cost_usd), 0)::float8 from provider_calls where provider = 'model' and user_id = $1`, e.user.ID).Scan(&cost)
	if credits != 4 || cost < 0.004 {
		t.Fatalf("credits %d, recorded cost %f", credits, cost)
	}

	// A batch that leaves a segment out gets it asked again on its own.
	if st := e.do("POST", "/v1/analyze/segments", analyzeReq("drop-one.mp4", 3, 15), &res); st != http.StatusOK || len(res.Segments) != 3 || res.Segments[1].Label != "画面 s01" {
		t.Fatalf("drop-one: %d %+v", st, res.Segments)
	}

	// The model keeps failing: 502, nothing charged.
	e.pool.QueryRow(ctx, `select credits from users where id = $1`, e.user.ID).Scan(&credits)
	if st := e.do("POST", "/v1/analyze/segments", analyzeReq("boom.mp4", 2, 10), &er); st != http.StatusBadGateway || er.Error.Code != "upstream_error" {
		t.Fatalf("failing model: %d %+v", st, er)
	}
	var after int64
	e.pool.QueryRow(ctx, `select credits from users where id = $1`, e.user.ID).Scan(&after)
	if after != credits {
		t.Fatalf("charged for a failed analysis: %d → %d", credits, after)
	}

	// Not enough credits for an hour of video; bad requests.
	if st := e.do("POST", "/v1/analyze/segments", analyzeReq("long.mp4", 2, 3600), &er); st != http.StatusPaymentRequired {
		t.Fatalf("insufficient: %d %+v", st, er)
	}
	bad := analyzeReq("x.mp4", 2, 10)
	bad["segments"].([]map[string]any)[1]["id"] = "s00"
	if st := e.do("POST", "/v1/analyze/segments", bad, &er); st != http.StatusBadRequest {
		t.Fatalf("duplicate ids: %d", st)
	}

	// Timeline mode: the model decides the cuts. Windows 0–8, 8–16, 16–20; the picture change at 13.1 s
	// pulls the model's 13.4 cut onto it; w2 continues w1's shot.
	win := func(id string, start, end float64, times ...float64) map[string]any {
		var frames []string
		for range times {
			frames = append(frames, "aGVsbG8=")
		}
		return map[string]any{"id": id, "start": start, "end": end, "frames": frames, "times": times}
	}
	tl := map[string]any{"asset": map[string]any{"name": "整条.mp4", "duration": 20, "width": 1920, "height": 1080}, "mode": "timeline",
		"segments": []any{win("w1", 0, 8, 1, 4, 7), win("w2", 8, 16, 9, 12, 15), win("w3", 16, 20, 17, 19)}, "cuts": []float64{13.1}}
	var tr struct {
		Segments []struct {
			ID, Label  string
			Start, End *float64
		}
	}
	if st := e.do("POST", "/v1/analyze/segments", tl, &tr); st != http.StatusOK {
		t.Fatalf("timeline: %d", st)
	}
	type cut struct {
		s, e float64
		l    string
	}
	var got []cut
	for _, s := range tr.Segments {
		if s.Start == nil || s.End == nil {
			t.Fatalf("timeline segments carry start and end: %+v", tr.Segments)
		}
		got = append(got, cut{*s.Start, *s.End, s.Label})
	}
	want := []cut{{0, 13.1, "镜头 w1"}, {13.1, 16, "收纳"}, {16, 20, "镜头 w3"}}
	if fmt.Sprint(got) != fmt.Sprint(want) {
		t.Fatalf("timeline cuts %v, want %v", got, want)
	}
	tl["segments"] = []any{map[string]any{"id": "w1", "start": 0, "end": 8, "frames": []string{"aGVsbG8="}, "times": []float64{1, 2}}}
	if st := e.do("POST", "/v1/analyze/segments", tl, &er); st != http.StatusBadRequest {
		t.Fatalf("frames and times must match: %d", st)
	}
}

func TestCutPlan(t *testing.T) {
	e := setup(t, "tk-test-key")
	ctx := context.Background()
	var calls atomic.Int32
	m := fakeModel(t, &calls)
	defer m.Close()
	body := map[string]any{
		"brief": map[string]any{"product": "RIDGE 随行咖啡套装", "selling_points": []string{"一包带走"}, "audience": "", "platforms": []string{"抖音"}, "duration": 8, "aspect": "9:16"},
		"segments": []map[string]any{
			{"id": "s1", "asset_id": "a1", "asset_name": "营地实拍 A.mp4", "start": 0, "end": 4, "label": "远山日出", "description": "远山日出，云海", "tags": []string{}, "pinned": false},
			{"id": "s2", "asset_id": "a1", "asset_name": "营地实拍 A.mp4", "start": 4, "end": 8, "label": "咖啡套装", "description": "", "tags": []string{}, "pinned": true},
		},
		"reference": nil,
	}
	var er errResp
	if st := e.do("POST", "/v1/cut/plan", body, &er); st != http.StatusServiceUnavailable {
		t.Fatalf("without a model: %d %+v", st, er)
	}
	if _, err := e.vend.Update(ctx, vendors.Model, "test", vendors.Edit{Enabled: true, Base: m.URL + "/v1", NewKey: "mk-test-key",
		Options: map[string]string{"vision_model": "fake-vl"}}); err != nil {
		t.Fatal(err)
	}
	var res struct {
		Clips []struct {
			SegmentID string  `json:"segment_id"`
			SrcIn     float64 `json:"src_in"`
			SrcOut    float64 `json:"src_out"`
		}
		Voice []struct {
			Text  string
			Start float64
		}
		MusicStyle  string `json:"music_style"`
		CreditsUsed int64  `json:"credits_used"`
	}
	if st := e.do("POST", "/v1/cut/plan", body, &res); st != http.StatusOK {
		t.Fatalf("cut plan: %d", st)
	}
	if len(res.Clips) != 2 || res.Clips[0].SegmentID != "s1" || res.Clips[1].SegmentID != "s2" || res.MusicStyle != "轻快原声" || res.CreditsUsed != 0 {
		t.Fatalf("plan %+v", res)
	}
	// the second line would overlap the first: moved after it
	if len(res.Voice) != 2 || res.Voice[1].Start < 5.0/6-0.01 {
		t.Fatalf("voice %+v", res.Voice)
	}
	var n float64
	e.pool.QueryRow(ctx, `select coalesce(sum(count), 0) from daily_usage where user_id = $1 and code = 'cut_plan'`, e.user.ID).Scan(&n)
	if n != 1 {
		t.Fatalf("usage counted %v", n)
	}
	bad := map[string]any{"brief": map[string]any{"duration": 0}, "segments": []any{}}
	if st := e.do("POST", "/v1/cut/plan", bad, &er); st != http.StatusBadRequest {
		t.Fatalf("bad request: %d", st)
	}
}

func TestVoiceShorten(t *testing.T) {
	e := setup(t, "tk-test-key")
	var calls atomic.Int32
	m := fakeModel(t, &calls)
	defer m.Close()
	if _, err := e.vend.Update(context.Background(), vendors.Model, "test", vendors.Edit{Enabled: true, Base: m.URL + "/v1", NewKey: "mk-test-key",
		Options: map[string]string{"vision_model": "fake-vl"}}); err != nil {
		t.Fatal(err)
	}
	var res struct {
		Text             string
		EstimatedSeconds float64 `json:"estimated_seconds"`
	}
	if st := e.do("POST", "/v1/voice/shorten", map[string]any{"text": "RIDGE 随行咖啡套装，把磨豆、冲煮和收纳都装进一个包里。", "max_seconds": 2, "voice": "x"}, &res); st != http.StatusOK {
		t.Fatalf("shorten: %d", st)
	}
	if res.Text != "随行套装，一包带走。" || calls.Load() != 2 || res.EstimatedSeconds > 2 {
		t.Fatalf("%+v after %d calls", res, calls.Load())
	}
	var er errResp
	if st := e.do("POST", "/v1/voice/shorten", map[string]any{"text": "", "max_seconds": 2}, &er); st != http.StatusBadRequest {
		t.Fatalf("empty: %d", st)
	}
}

// a 1-second 16 kHz mono 16-bit WAV
func testWAV() []byte {
	data := make([]byte, 32000)
	h := []byte("RIFF\x00\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00\x80\x3e\x00\x00\x00\x7d\x00\x00\x02\x00\x10\x00data\x00\x7d\x00\x00")
	return append(h, data...)
}

func TestVoiceSynthesize(t *testing.T) {
	e := setup(t, "tk-test-key")
	ctx := context.Background()
	tts := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		var body map[string]any
		json.NewDecoder(r.Body).Decode(&body)
		if r.URL.Path != "/v1/audio/speech" || r.Header.Get("Authorization") != "Bearer sk-tts" || body["voice"] != "anna" || body["model"] != "tts-1" || body["response_format"] != "wav" {
			w.WriteHeader(http.StatusBadRequest)
			w.Write([]byte(`{"error": {"message": "bad request"}}`))
			return
		}
		w.Header().Set("Content-Type", "audio/wav")
		w.Write(testWAV())
	}))
	defer tts.Close()
	var er errResp
	req := map[string]any{"text": "三分钟现冲一杯热咖啡", "voice": "zh_female_natural", "speed": 1.0}
	if st := e.do("POST", "/v1/voice/synthesize", req, &er); st != http.StatusServiceUnavailable {
		t.Fatalf("without a voice service: %d", st)
	}
	if _, err := e.vend.Update(ctx, vendors.Speech, "test", vendors.Edit{Enabled: true, Base: tts.URL + "/v1", NewKey: "sk-tts",
		Options: map[string]string{"model": "tts-1", "voice": "anna"}}); err != nil {
		t.Fatal(err)
	}
	e.exec(`update users set credits = 10`)
	var res struct {
		AudioBase64 string `json:"audio_base64"`
		Format      string
		Duration    float64
		CreditsUsed int64 `json:"credits_used"`
	}
	if st := e.do("POST", "/v1/voice/synthesize", req, &res); st != http.StatusOK {
		t.Fatalf("synthesize: %d", st)
	}
	if res.Format != "wav" || res.Duration != 1 || res.CreditsUsed != 2 || len(res.AudioBase64) < 1000 {
		t.Fatalf("%s %v %d (%d bytes)", res.Format, res.Duration, res.CreditsUsed, len(res.AudioBase64))
	}
	if msg, err := e.vend.Check(ctx, vendors.Speech); err != nil || !strings.Contains(msg, "anna") {
		t.Fatalf("check: %q %v", msg, err)
	}
	if st := e.do("POST", "/v1/voice/synthesize", map[string]any{"text": ""}, &er); st != http.StatusBadRequest {
		t.Fatalf("empty: %d", st)
	}
}
