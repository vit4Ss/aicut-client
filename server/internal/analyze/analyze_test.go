package analyze

import (
	"encoding/json"
	"strings"
	"testing"

	"aicut/server/internal/llm"
)

func TestSplitAndPick(t *testing.T) {
	var segs []Segment
	for i := range 10 {
		n := 3
		if i == 2 {
			n = 12 // more than 8 frames: cut down to 8
		}
		segs = append(segs, Segment{ID: string(rune('a' + i)), Frames: make([]string, n)})
	}
	b := split(segs)
	total := 0
	for _, g := range b {
		imgs := 0
		for _, s := range g {
			if len(s.Frames) > MaxFramesPerSeg {
				t.Fatal("too many frames kept")
			}
			imgs += len(s.Frames)
		}
		if len(g) > maxSegsPerCall || imgs > maxImagesPerCall {
			t.Fatalf("batch too big: %d segs, %d images", len(g), imgs)
		}
		total += len(g)
	}
	if total != 10 {
		t.Fatalf("lost segments: %d", total)
	}
	p := pick([]string{"0", "1", "2", "3", "4", "5", "6", "7", "8", "9"}, 4)
	if strings.Join(p, "") != "0369" {
		t.Fatalf("pick %v", p)
	}
}

func TestClean(t *testing.T) {
	var r rawInsight
	err := json.Unmarshal([]byte(`{"id": "s1", "label": "「杯口冒热气的特写镜头画面非常好看的那一段内容」", "tags": ["热气", "热气", "杯子"],
		"shot": "大特写", "quality": "略微模糊", "use": "适合做产品特写", "ocr": "none", "watermark": "无", "people": ["手", "1 人"]}`), &r)
	if err != nil {
		t.Fatal(err)
	}
	in := r.clean()
	if in.Shot != "特写" || in.Quality != "模糊" || in.Use != "产品特写" || in.OCR != "" || in.Watermark != "" || in.People != "手、1 人" ||
		len(in.Tags) != 2 || len([]rune(in.Label)) > 24 || strings.HasPrefix(in.Label, "「") {
		t.Fatalf("%+v", in)
	}
	if jsonPart("好的：\n```json\n{\"a\": {\"b\": 1}}\n```") != `{"a": {"b": 1}}` {
		t.Fatal("jsonPart")
	}
}

func TestSpeechIn(t *testing.T) {
	lines := []llm.Line{{Start: 0, End: 2, Text: "一"}, {Start: 4, End: 7, Text: "二"}, {Start: 9.5, End: 10.5, Text: "三"}}
	if got := speechIn(lines, 0, 5); got != "一" {
		t.Fatalf("%q", got)
	}
	if got := speechIn(lines, 5, 10); got != "二" {
		t.Fatalf("%q", got)
	}
	if got := speechIn(lines, 10, 12); got != "三" {
		t.Fatalf("%q", got)
	}
}

func TestValidate(t *testing.T) {
	ok := &Request{Asset: Asset{Duration: 10}, Segments: []Segment{{ID: "a", Start: 0, End: 5, Frames: []string{"x"}}}}
	if err := Validate(ok); err != nil {
		t.Fatal(err)
	}
	for _, r := range []*Request{
		{Asset: Asset{Duration: 0}, Segments: ok.Segments},
		{Asset: Asset{Duration: 10}},
		{Asset: Asset{Duration: 10}, Segments: []Segment{{ID: "a", Start: 5, End: 1, Frames: []string{"x"}}}},
		{Asset: Asset{Duration: 10}, Segments: []Segment{{ID: "a", Frames: nil}}},
	} {
		if Validate(r) == nil {
			t.Fatalf("accepted %+v", r)
		}
	}
}
