package pexels

import (
	"context"
	"net/http"
	"net/http/httptest"
	"testing"
)

const page = `{"page": 1, "per_page": 24, "total_results": 3, "next_page": "https://api.pexels.com/videos/search/?page=2",
 "videos": [
  {"id": 3195394, "width": 2160, "height": 3840, "duration": 12, "url": "https://www.pexels.com/video/woman-pouring-coffee-3195394/",
   "image": "https://images.pexels.com/videos/3195394/p.jpeg", "user": {"name": "Anna", "url": "https://www.pexels.com/@anna"},
   "video_files": [
     {"quality": "uhd", "file_type": "video/mp4", "width": 2160, "height": 3840, "link": "https://videos.pexels.com/4k.mp4"},
     {"quality": "hd", "file_type": "video/mp4", "width": 1080, "height": 1920, "link": "https://videos.pexels.com/1080.mp4"},
     {"quality": "sd", "file_type": "video/mp4", "width": 540, "height": 960, "link": "https://videos.pexels.com/540.mp4"}]},
  {"id": 2, "width": 1920, "height": 1080, "duration": 70, "url": "https://www.pexels.com/video/long-2/", "image": "",
   "user": {"name": "B"}, "video_files": [{"quality": "hd", "file_type": "video/mp4", "width": 1920, "height": 1080, "link": "https://videos.pexels.com/2.mp4"}]},
  {"id": 3, "width": 3840, "height": 2160, "duration": 8, "url": "https://www.pexels.com/video/only-4k-3/", "image": "",
   "user": {"name": "C"}, "video_files": [{"quality": "uhd", "file_type": "video/mp4", "width": 3840, "height": 2160, "link": "https://videos.pexels.com/3.mp4"}]}
 ]}`

func TestSearch(t *testing.T) {
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") != "pk" || r.URL.Query().Get("orientation") != "portrait" || r.URL.Query().Get("query") != "咖啡" {
			w.WriteHeader(403)
			return
		}
		w.Write([]byte(page))
	}))
	defer srv.Close()
	c := New(srv.URL, "pk", nil)
	got, next, err := c.Search(context.Background(), SearchParams{Query: "咖啡", Orientation: "portrait", MaxDur: 60})
	if err != nil {
		t.Fatal(err)
	}
	if next != 2 || len(got) != 2 { // the 70 s video is filtered out
		t.Fatalf("next %d, %d items", next, len(got))
	}
	a := got[0]
	if a.Title != "woman pouring coffee" || a.Author.Name != "Anna" || a.License == nil || a.Download.URL != "https://videos.pexels.com/1080.mp4" {
		t.Fatalf("%+v %+v", a, a.Download)
	}
	if got[1].Download.URL != "https://videos.pexels.com/3.mp4" { // only a 4K file: take it
		t.Fatalf("4k only: %+v", got[1].Download)
	}
}
