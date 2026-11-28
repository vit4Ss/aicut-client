package cutplan

import (
	"strings"
	"testing"
)

func req() *Request {
	return &Request{
		Brief: Brief{Product: "RIDGE 随行咖啡套装", SellingPoints: []string{"一包带走", "三分钟现冲"}, Duration: 10},
		Segments: []Segment{
			{ID: "a", Start: 0, End: 6, Label: "远山日出"},
			{ID: "b", Start: 6, End: 9, Label: "桌上的咖啡套装", Pinned: true},
			{ID: "c", Start: 9, End: 15, Label: "注水"},
			{ID: "d", Start: 15, End: 20, Label: "倒杯"},
		},
	}
}

func dur(cs []Clip) float64 {
	t := 0.
	for _, c := range cs {
		t += c.SrcOut - c.SrcIn
	}
	return t
}

func TestRepair(t *testing.T) {
	r := req()
	raw := Result{
		Clips: []Clip{
			{"a", -3, 4},    // in clamped to 0
			{"zzz", 0, 3},   // unknown: dropped
			{"a", 1, 2},     // twice: dropped
			{"c", 10, 30},   // out clamped to 15
			{"d", 16, 16.1}, // too short: middle 2.5 s
		},
		Voice:      []Line{{"倒一杯", 8}, {"清晨的山里，", 0}, {"三分钟现冲一杯好咖啡", 0.5}, {"", 3}, {"这句太长了说不完了说不完了说不完了", 9.8}},
		MusicStyle: "轻快原声，带一点吉他的感觉还有鼓点",
	}
	res := Repair(r, raw)
	ids := []string{}
	for _, c := range res.Clips {
		ids = append(ids, c.SegmentID)
		s := map[string]Segment{"a": r.Segments[0], "b": r.Segments[1], "c": r.Segments[2], "d": r.Segments[3]}[c.SegmentID]
		if c.SrcIn < s.Start || c.SrcOut > s.End || c.SrcOut-c.SrcIn < 0.5 {
			t.Fatalf("clip outside its segment: %+v", c)
		}
	}
	// the pinned b was missing: it goes before the closing shot
	if strings.Join(ids, "") != "acbd" {
		t.Fatalf("order %v", ids)
	}
	if d := dur(res.Clips); d > r.Brief.Duration+1 {
		t.Fatalf("too long: %.2f", d)
	}
	// narration: sorted, no overlaps, nothing past the end, empty lines gone
	prevEnd := 0.
	for _, l := range res.Voice {
		if l.Start < prevEnd-1e-6 || l.Text == "" {
			t.Fatalf("voice %+v", res.Voice)
		}
		prevEnd = l.Start + float64(len([]rune(l.Text)))/charsPerSec
	}
	if prevEnd > dur(res.Clips)+0.5 || len(res.Voice) != 3 {
		t.Fatalf("voice %+v (cut %.1f s)", res.Voice, dur(res.Clips))
	}
	if len([]rune(res.MusicStyle)) > 13 {
		t.Fatalf("music %q", res.MusicStyle)
	}
}

func TestRepairKeepsPinnedWhenTrimming(t *testing.T) {
	r := req()
	r.Brief.Duration = 3
	res := Repair(r, Result{Clips: []Clip{{"a", 0, 6}, {"b", 6, 9}, {"c", 9, 15}, {"d", 15, 20}}})
	has := false
	for _, c := range res.Clips {
		if c.SegmentID == "b" {
			has = true
		}
	}
	if !has || dur(res.Clips) > 4 {
		t.Fatalf("%+v (%.1f s)", res.Clips, dur(res.Clips))
	}
}

func TestPromptAndValidate(t *testing.T) {
	r := req()
	r.Reference = &Reference{Duration: 12, Shots: []RefShot{{0, 2, "开场", "人物入画"}, {2, 6, "卖点", "产品特写"}}}
	p := prompt(r)
	for _, want := range []string{"RIDGE 随行咖啡套装", "一包带走", "b | ", "| 必用 |", "照这条参考片的结构剪", "2. 4.0 秒 · 卖点"} {
		if !strings.Contains(p, want) {
			t.Fatalf("prompt has no %q:\n%s", want, p)
		}
	}
	if Validate(r) != nil {
		t.Fatal("valid request refused")
	}
	bad := req()
	bad.Brief.Duration = 0
	if Validate(bad) == nil {
		t.Fatal("zero duration accepted")
	}
	// many segments: pinned and described ones are kept for the prompt
	var many []Segment
	for i := range 300 {
		s := Segment{ID: string(rune(0x4e00 + i)), Start: 0, End: 1}
		if i == 299 {
			s.Pinned = true
		}
		many = append(many, s)
	}
	got := pick(many, 200)
	if len(got) != 200 || !got[199].Pinned {
		t.Fatalf("pick kept %d, last pinned %v", len(got), got[len(got)-1].Pinned)
	}
}
