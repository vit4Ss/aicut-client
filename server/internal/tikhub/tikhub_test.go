package tikhub

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"reflect"
	"strings"
	"testing"
)

// A work as 抖音 returns it (trimmed to the fields we read). Real responses must be checked against
// this once a TikHub key is configured.
const awemeDetail = `{
  "aweme_detail": {
    "aweme_id": "7438291034567890123",
    "desc": "露营必备！三分钟一杯手冲 #露营 #咖啡",
    "create_time": 1764000000,
    "duration": 15300,
    "author": {"nickname": "山野慢生活", "unique_id": "shanye", "sec_uid": "MS4wLjAB", "follower_count": 3210},
    "statistics": {"play_count": 120000, "digg_count": 8800, "comment_count": 310, "share_count": 950, "collect_count": 1200},
    "video": {
      "width": 1080, "height": 1920, "duration": 15300,
      "origin_cover": {"url_list": ["https://p3.douyinpic.com/cover.jpeg"]},
      "play_addr": {"url_list": ["https://aweme.snssdk.com/aweme/v1/play/?video_id=v0&ratio=720p"], "width": 720, "height": 1280},
      "download_addr": {"url_list": ["https://aweme.snssdk.com/aweme/v1/playwm/?video_id=v0"]},
      "bit_rate": [
        {"gear_name": "adapt_lowest_720", "bit_rate": 900000, "is_h265": 0,
         "play_addr": {"url_list": ["https://v3-dy.douyinvod.com/720.mp4?x-expires=1900000000"], "width": 720, "height": 1280, "data_size": 1500000}},
        {"gear_name": "normal_1080_1", "bit_rate": 2100000, "is_h265": 1,
         "play_addr": {"url_list": ["https://v3-dy.douyinvod.com/1080-265.mp4?x-expires=1900000000"], "width": 1080, "height": 1920, "data_size": 3000000}},
        {"gear_name": "normal_1080_0", "bit_rate": 2600000, "is_h265": 0,
         "play_addr": {"url_list": ["https://v3-dy.douyinvod.com/1080-264.mp4?x-expires=1900000000"], "width": 1080, "height": 1920, "data_size": 4100000}}
      ]
    }
  }
}`

func TestParseDetail(t *testing.T) {
	v, err := ParseDetail(json.RawMessage(awemeDetail))
	if err != nil {
		t.Fatal(err)
	}
	if v.ID != "7438291034567890123" || v.Title != "露营必备！三分钟一杯手冲 #露营 #咖啡" || v.Duration != 15.3 {
		t.Fatalf("basic fields: %+v", v)
	}
	if v.Author.Name != "山野慢生活" || v.Author.Followers != 3210 || v.Author.URL != "https://www.douyin.com/user/MS4wLjAB" {
		t.Fatalf("author: %+v", v.Author)
	}
	if v.Stats == nil || v.Stats.Plays != 120000 || v.Stats.Likes != 8800 || v.Stats.Shares != 950 {
		t.Fatalf("stats: %+v", v.Stats)
	}
	if v.Link != "https://www.douyin.com/video/7438291034567890123" || v.CoverURL == "" || v.PublishedAt == nil {
		t.Fatalf("link/cover/time: %+v", v)
	}
	d := v.Download
	// 1080p, h264 preferred over h265 at the same size.
	if d == nil || d.URL != "https://v3-dy.douyinvod.com/1080-264.mp4?x-expires=1900000000" || d.Codec != "h264" || d.Width != 1080 || d.SizeBytes != 4100000 {
		t.Fatalf("download: %+v", d)
	}
	if d.ExpiresAt == nil || d.ExpiresAt.Unix() != 1900000000 || d.Headers["Referer"] != "https://www.douyin.com/" {
		t.Fatalf("expiry/headers: %+v", d)
	}
}

func TestParseDetailReasons(t *testing.T) {
	cases := map[string]string{
		`{"filter_list": [{"reason": 5, "filter_reason": "private"}]}`:     "private",
		`{"filter_list": [{"reason": "10"}]}`:                              "partial",
		`{"filter_list": [{"reason": 8}]}`:                                 "gone",
		`{"aweme_detail": null}`:                                           "unreadable",
		`{"aweme_detail": {"aweme_id": "1", "images": [{}], "video": {}}}`: "not_video",
	}
	for in, want := range cases {
		_, err := ParseDetail(json.RawMessage(in))
		var le *LinkError
		if !errors.As(err, &le) || le.Code != want {
			t.Errorf("%s: got %v, want %s", in, err, want)
		}
	}
}

func TestPlayAddrFallback(t *testing.T) {
	v, err := ParseDetail(json.RawMessage(`{"aweme_detail": {"aweme_id": 7438291034567890999, "duration": 9000,
		"video": {"play_addr": {"url_list": ["https://aweme.snssdk.com/aweme/v1/playwm/?id=1", "https://aweme.snssdk.com/aweme/v1/play/?id=1"], "width": 720, "height": 1280}}}}`))
	if err != nil {
		t.Fatal(err)
	}
	// Large numeric ids survive; the address without the watermark mark wins.
	if v.ID != "7438291034567890999" || v.Download.URL != "https://aweme.snssdk.com/aweme/v1/play/?id=1" || v.Width != 720 {
		t.Fatalf("%+v %+v", v, v.Download)
	}
}

func TestParseSearchV3(t *testing.T) {
	raw := `{"business_data": [
		{"type": 1, "data": {"itemId": "7400000000000000001", "itemTitle": "露营咖啡", "itemCover": "https://p.jpg",
		 "itemDuration": 23000, "publishTime": 1764000000, "playCount": 50000, "likeCount": 3000, "commentCount": 40, "shareCount": 90,
		 "authorId": "a1", "authorNickname": "小王露营", "authorFansCount": 860}},
		{"type": 1, "data": {"itemId": "7400000000000000002", "itemTitle": "便携手冲", "itemDuration": 31, "playCount": "12000"}},
		{"type": 1, "data": {"itemId": "7400000000000000001", "itemTitle": "dup"}}
	]}`
	got := ParseSearch(json.RawMessage(raw))
	if len(got) != 2 {
		t.Fatalf("got %d items", len(got))
	}
	a := got[0]
	if a.ID != "7400000000000000001" || a.Title != "露营咖啡" || a.Duration != 23 || a.Stats.Plays != 50000 ||
		a.Author.Name != "小王露营" || a.Author.Followers != 860 || a.Download != nil || a.PublishedAt == nil {
		t.Fatalf("item 0: %+v", a)
	}
	if got[1].Duration != 31 || got[1].Stats.Plays != 12000 {
		t.Fatalf("item 1: %+v", got[1])
	}
	// Older shape: aweme_info wrappers.
	old := `{"data": [{"type": 1, "aweme_info": ` + strings.TrimSuffix(strings.TrimPrefix(strings.TrimSpace(awemeDetail), `{
  "aweme_detail": `), "}") + `}]}`
	if res := ParseSearch(json.RawMessage(old)); len(res) != 1 || res[0].Author.Name != "山野慢生活" || res[0].Download != nil {
		t.Fatalf("aweme_info shape: %+v", res)
	}
}

func TestExtractLinks(t *testing.T) {
	text := `7.43 复制打开抖音，看看【山野慢生活的作品】露营必备！ https://v.douyin.com/iRxS8kQf/ zGi:/ 01/23 c@a.Nj
	还有一条 https://www.douyin.com/video/7438291034567890123?previous_page=app_code_link，以及
	https://www.douyin.com/user/self?modal_id=7438291034567890123 （重复） https://example.com/x https://v.douyin.com/iRxS8kQf/`
	want := []string{"https://v.douyin.com/iRxS8kQf/", "https://www.douyin.com/video/7438291034567890123"}
	if got := ExtractLinks(text); !reflect.DeepEqual(got, want) {
		t.Fatalf("got %q", got)
	}
	if AwemeID("https://www.iesdouyin.com/share/video/7438291034567890123/?region=CN") != "7438291034567890123" {
		t.Fatal("share/video id")
	}
	if AwemeID("https://v.douyin.com/iRxS8kQf/") != "" {
		t.Fatal("short link has no id")
	}
}

func TestClientFallsBackToWeb(t *testing.T) {
	var calls []string
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		calls = append(calls, r.URL.Path)
		if r.Header.Get("Authorization") != "Bearer k" {
			w.WriteHeader(401)
			return
		}
		switch r.URL.Path {
		case "/api/v1/douyin/app/v3/fetch_one_video_by_share_url":
			w.Write([]byte(`{"code": 200, "data": {"aweme_detail": null, "status_code": 0}}`)) // empty → try web
		case "/api/v1/douyin/web/fetch_one_video_by_share_url":
			w.Write([]byte(`{"code": 200, "data": ` + awemeDetail + `}`))
		case "/api/v1/douyin/app/v3/fetch_video_high_quality_play_url":
			if r.URL.Query().Get("region") != "CN" {
				t.Errorf("region %q", r.URL.Query().Get("region"))
			}
			w.Write([]byte(`{"code": 200, "data": {"video_id": "1", "original_video_url": "https://v26.douyinvod.com/orig.mp4", "video_data": {"file_size": 9000000}}}`))
		default:
			w.WriteHeader(404)
		}
	}))
	defer srv.Close()
	c := New(srv.URL, "k", nil)
	v, err := c.VideoByShareURL(context.Background(), "https://v.douyin.com/iRxS8kQf/")
	if err != nil || v.ID != "7438291034567890123" {
		t.Fatalf("%+v %v", v, err)
	}
	if len(calls) != 2 {
		t.Fatalf("calls %v", calls)
	}
	d, err := c.OriginalURL(context.Background(), v.ID)
	if err != nil || d.Quality != "original" || d.SizeBytes != 9000000 {
		t.Fatalf("original %+v %v", d, err)
	}

	// Wrong key → upstream error, not "unreadable link".
	bad := New(srv.URL, "wrong", nil)
	_, err = bad.VideoByShareURL(context.Background(), "https://v.douyin.com/x/")
	var ue *UpstreamError
	if !errors.As(err, &ue) || ue.Status != 401 {
		t.Fatalf("bad key: %v", err)
	}
}

func TestCheck(t *testing.T) {
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path != "/api/v1/tikhub/user/get_user_info" {
			w.WriteHeader(404)
			return
		}
		switch r.Header.Get("Authorization") {
		case "Bearer good":
			w.Write([]byte(`{"code": 200, "data": {"user_data": {"email": "x@example.com", "balance": 12.5}}}`))
		case "Bearer broke":
			w.WriteHeader(http.StatusPaymentRequired)
		default:
			w.WriteHeader(http.StatusUnauthorized)
		}
	}))
	defer srv.Close()
	if msg, err := New(srv.URL, "good", nil).Check(context.Background()); err != nil || msg != "Key 可用，TikHub 余额 12.5" {
		t.Fatalf("good: %q %v", msg, err)
	}
	if _, err := New(srv.URL, "bad", nil).Check(context.Background()); err == nil || !strings.Contains(err.Error(), "不认这个 Key") {
		t.Fatalf("bad: %v", err)
	}
	if _, err := New(srv.URL, "broke", nil).Check(context.Background()); err == nil || !strings.Contains(err.Error(), "余额不足") {
		t.Fatalf("broke: %v", err)
	}
}
