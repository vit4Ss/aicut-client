package analyze

import (
	"encoding/json"
	"testing"
)

func TestSnapTime(t *testing.T) {
	cuts := []float64{4.2, 9.0}
	frames := []float64{3, 4.5, 6, 7.5}
	if got := snapTime(4.6, cuts, frames); got != 4.2 {
		t.Fatalf("near a picture change: %v", got)
	}
	if got := snapTime(6.4, cuts, frames); got != 6 {
		t.Fatalf("else the nearest frame: %v", got)
	}
}

func TestAssemble(t *testing.T) {
	wins := []Segment{
		{ID: "w1", Start: 0, End: 6, Times: []float64{1, 3, 5}},
		{ID: "w2", Start: 6, End: 12, Times: []float64{7, 9, 11.8}},
		{ID: "w3", Start: 12, End: 15, Times: []float64{13, 14}},
	}
	p := func(start float64, label string) part {
		return part{start: start, in: Insight{Label: label, Tags: []string{}}}
	}
	answers := map[string]window{
		// a cut the model put at 3.4 s: onto the picture change at 3.2
		"w1": {parts: []part{p(0.7, "开场远山"), p(3.4, "倒水")}},
		// the window continues 倒水, then a new shot at the 9 s frame (model said 9.3); a sliver at 11.8 is dropped
		"w2": {continues: true, parts: []part{p(6, "倒水"), p(9.3, "收纳"), p(11.8, "碎片")}},
		// 12–15 is new
		"w3": {parts: []part{p(12, "收尾")}},
	}
	out := assemble(wins, answers, []float64{3.2})
	type seg struct {
		s, e float64
		l    string
	}
	var got []seg
	for _, in := range out {
		got = append(got, seg{*in.Start, *in.End, in.Label})
	}
	want := []seg{{0, 3.2, "开场远山"}, {3.2, 9, "倒水"}, {9, 12, "收纳"}, {12, 15, "收尾"}}
	if len(got) != len(want) {
		t.Fatalf("%v", got)
	}
	for i := range want {
		if got[i] != want[i] {
			t.Fatalf("segment %d: %v, want %v (all %v)", i, got[i], want[i], got)
		}
	}
	if out[0].ID != "t001" || out[3].ID != "t004" {
		t.Fatal("ids")
	}
	// a window the model gave nothing usable for still gets a piece, so the file stays covered
	out = assemble(wins[:1], map[string]window{}, nil)
	if len(out) != 1 || *out[0].Start != 0 || *out[0].End != 6 {
		t.Fatalf("%+v", out)
	}
}

func TestSplitWindowsKeepsTimesWithFrames(t *testing.T) {
	var wins []Segment
	for i := range 5 {
		w := Segment{ID: string(rune('a' + i)), Start: float64(i * 10), End: float64(i*10 + 10)}
		for k := range 12 {
			w.Frames = append(w.Frames, string(rune('A'+k)))
			w.Times = append(w.Times, float64(i*10)+float64(k)*0.8)
		}
		wins = append(wins, w)
	}
	b := splitWindows(wins)
	n := 0
	for _, g := range b {
		imgs := 0
		for _, w := range g {
			if len(w.Frames) != len(w.Times) || len(w.Frames) > MaxFramesPerSeg {
				t.Fatalf("frames %d times %d", len(w.Frames), len(w.Times))
			}
			// first and last frame kept, with their own times
			if w.Frames[0] != "A" || w.Times[0] != w.Start || w.Frames[len(w.Frames)-1] != "L" {
				t.Fatalf("%v %v", w.Frames, w.Times)
			}
			imgs += len(w.Frames)
		}
		if imgs > maxImagesPerCall-1 {
			t.Fatalf("batch has %d pictures", imgs)
		}
		n += len(g)
	}
	if n != 5 {
		t.Fatalf("lost windows: %d", n)
	}
}

func TestValidateTimeline(t *testing.T) {
	ok := &Request{Asset: Asset{Duration: 10}, Mode: ModeTimeline, Segments: []Segment{{ID: "w1", Start: 0, End: 10, Frames: []string{"x", "y"}, Times: []float64{1, 6}}}}
	if err := Validate(ok); err != nil {
		t.Fatal(err)
	}
	bad := *ok
	bad.Segments = []Segment{{ID: "w1", Start: 0, End: 10, Frames: []string{"x", "y"}, Times: []float64{1}}}
	if Validate(&bad) == nil {
		t.Fatal("frames without times")
	}
	bad.Segments = []Segment{{ID: "w1", Start: 0, End: 10, Frames: []string{"x"}, Times: []float64{12}}}
	if Validate(&bad) == nil {
		t.Fatal("a frame outside its window")
	}
	bad = *ok
	bad.Mode = "nonsense"
	if Validate(&bad) == nil {
		t.Fatal("unknown mode")
	}
}

func TestRawWindowIsForgiving(t *testing.T) {
	var w rawWindow
	if err := json.Unmarshal([]byte(`{"id": "w2", "continues": "是", "parts": [{"start": "9.5秒", "label": "收纳"}, {"start": 3, "label": ""}]}`), &w); err != nil {
		t.Fatal(err)
	}
	if !w.Continues || len(w.Parts) != 2 || string(w.Parts[0].Start) != "9.5秒" {
		t.Fatalf("%+v", w)
	}
}
