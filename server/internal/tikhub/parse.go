package tikhub

import (
	"bytes"
	"encoding/json"
	"net/url"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"time"

	"aicut/server/internal/media"
)

// TikHub passes 抖音's own JSON through, and its shape varies between endpoints and versions, so the
// parsing below reads loosely: several possible field names, numbers or strings.

type obj = map[string]any

func decode(raw []byte) any {
	d := json.NewDecoder(bytes.NewReader(raw))
	d.UseNumber() // aweme ids don't fit in a float64
	var v any
	if err := d.Decode(&v); err != nil {
		return nil
	}
	return v
}

func asObj(v any) obj {
	o, _ := v.(map[string]any)
	return o
}

func asArr(v any) []any {
	a, _ := v.([]any)
	return a
}

func str(v any) string {
	switch x := v.(type) {
	case string:
		return x
	case json.Number:
		return x.String()
	case float64:
		return strconv.FormatFloat(x, 'f', -1, 64)
	}
	return ""
}

func num(v any) float64 {
	switch x := v.(type) {
	case json.Number:
		f, _ := x.Float64()
		return f
	case float64:
		return x
	case string:
		f, _ := strconv.ParseFloat(strings.TrimSpace(x), 64)
		return f
	case bool:
		if x {
			return 1
		}
	}
	return 0
}

// first returns the first non-empty value among keys.
func first(o obj, keys ...string) any {
	for _, k := range keys {
		v, ok := o[k]
		if !ok || v == nil {
			continue
		}
		if s, ok := v.(string); ok && s == "" {
			continue
		}
		return v
	}
	return nil
}

func firstStr(o obj, keys ...string) string { return str(first(o, keys...)) }

// urlFrom takes a plain URL or an {"url_list": [...]} object; prefers addresses without a watermark mark.
func urlFrom(v any) string {
	if s, ok := v.(string); ok {
		return s
	}
	list := asArr(asObj(v)["url_list"])
	for _, u := range list {
		if s := str(u); s != "" && !strings.Contains(s, "playwm") {
			return s
		}
	}
	if len(list) > 0 {
		return str(list[0])
	}
	return ""
}

func douyinHeaders() map[string]string {
	return map[string]string{
		"User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0 Safari/537.36",
		"Referer":    "https://www.douyin.com/",
	}
}

// expiry reads the expiry a CDN address carries; without one, assume an hour.
func expiry(u string) *time.Time {
	t := time.Now().Add(time.Hour).UTC().Truncate(time.Second)
	if pu, err := url.Parse(u); err == nil {
		q := pu.Query()
		for _, k := range []string{"x-expires", "expires", "x-expire", "Expires"} {
			if n, err := strconv.ParseInt(q.Get(k), 10, 64); err == nil && n > 1e9 {
				t = time.Unix(n, 0).UTC()
				break
			}
		}
	}
	return &t
}

// ParseDetail reads a single-video response: {"aweme_detail": {...}} or, when it can't be shown,
// {"filter_list": [{"reason": 8|5|10, ...}]}.
func ParseDetail(raw json.RawMessage) (media.Video, error) {
	d := asObj(decode(raw))
	if d == nil {
		return media.Video{}, errUnreadable
	}
	if a := asObj(d["aweme_detail"]); a != nil && str(a["aweme_id"]) != "" {
		return ParseAweme(a)
	}
	for _, x := range asArr(d["aweme_details"]) {
		if a := asObj(x); a != nil && str(a["aweme_id"]) != "" {
			return ParseAweme(a)
		}
	}
	if fl := asArr(d["filter_list"]); len(fl) > 0 {
		return media.Video{}, reasonError(asObj(fl[0]))
	}
	return media.Video{}, errUnreadable
}

func reasonError(f obj) error {
	switch int(num(f["reason"])) {
	case 5:
		return &LinkError{Code: "private", Message: "作者设为私密，无法导入"}
	case 10:
		return &LinkError{Code: "partial", Message: "作者设为部分可见，无法导入"}
	case 8:
		return &LinkError{Code: "gone", Message: "作品不存在、已删除，或因版权限制无法观看"}
	}
	return errUnreadable
}

// ParseAweme turns one 抖音 work into a Video with the best download address.
func ParseAweme(a obj) (media.Video, error) {
	id := str(a["aweme_id"])
	if id == "" {
		return media.Video{}, errUnreadable
	}
	vid := asObj(a["video"])
	if len(asArr(a["images"])) > 0 || vid == nil {
		return media.Video{}, &LinkError{Code: "not_video", Message: "这条是图文作品，不是视频"}
	}
	v := media.Video{
		Source: "douyin",
		ID:     id,
		Title:  strings.TrimSpace(str(a["desc"])),
		Link:   "https://www.douyin.com/video/" + id,
	}
	ms := num(a["duration"])
	if ms == 0 {
		ms = num(vid["duration"])
	}
	v.Duration = ms / 1000
	if au := asObj(a["author"]); au != nil {
		v.Author = media.Author{
			Name:      str(au["nickname"]),
			ID:        firstStr(au, "unique_id", "short_id", "uid"),
			Followers: int64(num(au["follower_count"])),
		}
		if sec := str(au["sec_uid"]); sec != "" {
			v.Author.URL = "https://www.douyin.com/user/" + sec
		}
	}
	if st := asObj(a["statistics"]); st != nil {
		v.Stats = &media.Stats{
			Plays:    int64(num(st["play_count"])),
			Likes:    int64(num(st["digg_count"])),
			Comments: int64(num(st["comment_count"])),
			Shares:   int64(num(st["share_count"])),
			Collects: int64(num(st["collect_count"])),
		}
	}
	if ct := num(a["create_time"]); ct > 0 {
		t := time.Unix(int64(ct), 0).UTC()
		v.PublishedAt = &t
	}
	v.CoverURL = urlFrom(first(vid, "origin_cover", "cover", "dynamic_cover"))
	v.Width, v.Height = int(num(vid["width"])), int(num(vid["height"]))
	d := bestDownload(vid)
	if d == nil {
		return v, &LinkError{Code: "unreadable", Message: "暂时无法读取此链接"}
	}
	if v.Width == 0 || v.Height == 0 {
		v.Width, v.Height = d.Width, d.Height
	}
	v.Download = d
	return v, nil
}

// bestDownload picks the largest picture among the bit_rate variants (h264 before h265 at the same size,
// then the higher bit rate), falling back to play_addr.
func bestDownload(vid obj) *media.Download {
	type cand struct {
		url        string
		w, h       int
		size, rate int64
		h265       bool
	}
	var cs []cand
	add := func(pa obj, rate int64, h265 bool) {
		if pa == nil {
			return
		}
		u := urlFrom(pa)
		if u == "" {
			return
		}
		cs = append(cs, cand{u, int(num(pa["width"])), int(num(pa["height"])), int64(num(pa["data_size"])), rate, h265})
	}
	for _, x := range asArr(vid["bit_rate"]) {
		br := asObj(x)
		if br == nil {
			continue
		}
		h265 := num(br["is_h265"]) == 1 || num(br["is_bytevc1"]) == 1 ||
			strings.Contains(strings.ToLower(firstStr(br, "codec_type", "format")), "265")
		add(asObj(br["play_addr"]), int64(num(br["bit_rate"])), h265)
	}
	if len(cs) == 0 {
		add(asObj(vid["play_addr"]), 0, num(vid["is_h265"]) == 1)
	}
	if len(cs) == 0 {
		return nil
	}
	sort.SliceStable(cs, func(i, j int) bool {
		ai, aj := cs[i].w*cs[i].h, cs[j].w*cs[j].h
		if ai != aj {
			return ai > aj
		}
		if cs[i].h265 != cs[j].h265 {
			return !cs[i].h265
		}
		return cs[i].rate > cs[j].rate
	})
	b := cs[0]
	codec := "h264"
	if b.h265 {
		codec = "h265"
	}
	return &media.Download{URL: b.url, Headers: douyinHeaders(), ExpiresAt: expiry(b.url), Quality: "default",
		Width: b.w, Height: b.h, SizeBytes: b.size, Codec: codec}
}

// ParseSearch collects the videos in a search response. V3 returns camelCase items (itemId, itemTitle,
// …); older search endpoints wrap full works in aweme_info. Both are handled; order is kept.
func ParseSearch(raw json.RawMessage) []media.Video {
	var out []media.Video
	seen := map[string]bool{}
	push := func(v media.Video) {
		if v.ID != "" && !seen[v.ID] {
			seen[v.ID] = true
			out = append(out, v)
		}
	}
	var walk func(v any)
	walk = func(v any) {
		switch x := v.(type) {
		case map[string]any:
			if ai := asObj(x["aweme_info"]); ai != nil {
				if v, err := ParseAweme(ai); err == nil {
					v.Download = nil // search results carry no download; import goes through link/resolve
					push(v)
				}
				return
			}
			if firstStr(x, "itemId", "item_id") != "" {
				push(parseItem(x))
				return
			}
			if str(x["aweme_id"]) != "" && x["video"] != nil {
				if v, err := ParseAweme(x); err == nil {
					v.Download = nil
					push(v)
				}
				return
			}
			keys := make([]string, 0, len(x))
			for k := range x {
				keys = append(keys, k)
			}
			sort.Strings(keys)
			for _, k := range keys {
				walk(x[k])
			}
		case []any:
			for _, e := range x {
				walk(e)
			}
		}
	}
	walk(decode(raw))
	return out
}

func parseItem(x obj) media.Video {
	id := firstStr(x, "itemId", "item_id")
	v := media.Video{
		Source:   "douyin",
		ID:       id,
		Title:    strings.TrimSpace(firstStr(x, "itemTitle", "item_title", "title", "desc")),
		CoverURL: urlFrom(first(x, "itemCover", "itemCoverUrl", "coverUrl", "cover_url", "cover")),
		Link:     "https://www.douyin.com/video/" + id,
	}
	dur := num(first(x, "itemDuration", "item_duration", "videoDuration", "duration"))
	if dur > 1000 {
		dur /= 1000 // milliseconds
	}
	v.Duration = dur
	if pub := first(x, "publishTime", "publish_time", "createTime", "create_time"); pub != nil {
		if n := num(pub); n > 0 {
			if n > 1e12 {
				n /= 1000
			}
			t := time.Unix(int64(n), 0).UTC()
			v.PublishedAt = &t
		} else if t, err := time.ParseInLocation("2006-01-02 15:04:05", str(pub), time.FixedZone("CST", 8*3600)); err == nil {
			t = t.UTC()
			v.PublishedAt = &t
		}
	}
	v.Stats = &media.Stats{
		Plays:    int64(num(first(x, "playCount", "play_count", "playCnt", "play"))),
		Likes:    int64(num(first(x, "likeCount", "diggCount", "digg_count", "like_count", "likeCnt"))),
		Comments: int64(num(first(x, "commentCount", "comment_count", "commentCnt"))),
		Shares:   int64(num(first(x, "shareCount", "share_count", "shareCnt"))),
	}
	v.Author = media.Author{
		Name:      firstStr(x, "authorNickname", "authorName", "author_name", "nickname"),
		ID:        firstStr(x, "authorId", "author_id"),
		Followers: int64(num(first(x, "authorFansCount", "authorFans", "fansCount", "followerCount", "follower_count", "fans"))),
	}
	if au := asObj(x["author"]); au != nil {
		if v.Author.Name == "" {
			v.Author.Name = firstStr(au, "nickname", "name")
		}
		if v.Author.Followers == 0 {
			v.Author.Followers = int64(num(first(au, "follower_count", "fans", "fansCount")))
		}
	}
	return v
}

// ---- links in pasted share text

var (
	urlRe   = regexp.MustCompile(`https?://[A-Za-z0-9.\-]+(?:/[^\s，。；！？、“”"'<>（）()【】]*)?`)
	videoRe = regexp.MustCompile(`/(?:share/)?(?:video|note)/(\d{8,})|[?&]modal_id=(\d{8,})`)
)

func isDouyinHost(h string) bool {
	h = strings.ToLower(h)
	for _, d := range []string{"douyin.com", "iesdouyin.com"} {
		if h == d || strings.HasSuffix(h, "."+d) {
			return true
		}
	}
	return false
}

// ExtractLinks finds 抖音 links in pasted text (whole share messages are fine), normalised and de-duplicated.
func ExtractLinks(text string) []string {
	var out []string
	seen := map[string]bool{}
	for _, m := range urlRe.FindAllString(text, -1) {
		m = strings.TrimRight(m, ".,;:!?")
		u, err := url.Parse(m)
		if err != nil || !isDouyinHost(u.Host) {
			continue
		}
		if id := AwemeID(m); id != "" {
			m = "https://www.douyin.com/video/" + id
		}
		if !seen[m] {
			seen[m] = true
			out = append(out, m)
		}
	}
	return out
}

// AwemeID returns the work id when the link names it (douyin.com/video/…, ?modal_id=…), else "".
func AwemeID(link string) string {
	m := videoRe.FindStringSubmatch(link)
	if m == nil {
		return ""
	}
	if m[1] != "" {
		return m[1]
	}
	return m[2]
}
