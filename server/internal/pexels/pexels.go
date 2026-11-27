// Package pexels searches the Pexels video library (free for commercial use, no attribution required).
package pexels

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"time"

	"aicut/server/internal/media"
	"aicut/server/internal/providers"
)

var License = media.License{Name: "Pexels 许可（可商用，无需署名）", URL: "https://www.pexels.com/zh-cn/license/"}

type Client struct {
	Base string
	Key  string
	HTTP *http.Client
	Rec  providers.Recorder
}

func New(base, key string, rec providers.Recorder) *Client {
	if rec == nil {
		rec = providers.Nop{}
	}
	return &Client{Base: strings.TrimRight(base, "/"), Key: key, HTTP: &http.Client{Timeout: 30 * time.Second}, Rec: rec}
}

func (c *Client) Configured() bool { return c != nil && c.Key != "" }

type SearchParams struct {
	Query       string
	Orientation string // "" / portrait / landscape / square
	Page        int
	PerPage     int
	MinDur      float64 // seconds; 0 = no limit
	MaxDur      float64
}

type apiVideo struct {
	ID       int64  `json:"id"`
	Width    int    `json:"width"`
	Height   int    `json:"height"`
	Duration int    `json:"duration"`
	URL      string `json:"url"`
	Image    string `json:"image"`
	User     struct {
		Name string `json:"name"`
		URL  string `json:"url"`
	} `json:"user"`
	Files []apiFile `json:"video_files"`
}

type apiFile struct {
	Quality  string `json:"quality"`
	FileType string `json:"file_type"`
	Width    int    `json:"width"`
	Height   int    `json:"height"`
	Link     string `json:"link"`
}

type apiResult struct {
	Page     int        `json:"page"`
	NextPage string     `json:"next_page"`
	Videos   []apiVideo `json:"videos"`
}

// Search returns one page of videos and the next page number (0 when there is none).
func (c *Client) Search(ctx context.Context, p SearchParams) ([]media.Video, int, error) {
	if p.Page <= 0 {
		p.Page = 1
	}
	if p.PerPage <= 0 {
		p.PerPage = 24
	}
	q := url.Values{"query": {p.Query}, "page": {strconv.Itoa(p.Page)}, "per_page": {strconv.Itoa(p.PerPage)}, "locale": {"zh-CN"}}
	if p.Orientation != "" {
		q.Set("orientation", p.Orientation)
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, c.Base+"/videos/search?"+q.Encode(), nil)
	if err != nil {
		return nil, 0, err
	}
	req.Header.Set("Authorization", c.Key)
	start := time.Now()
	resp, err := c.HTTP.Do(req)
	call := providers.Call{Provider: "pexels", Endpoint: "/videos/search", Duration: time.Since(start)}
	if err != nil {
		c.Rec.Record(ctx, call)
		return nil, 0, err
	}
	defer resp.Body.Close()
	raw, err := io.ReadAll(io.LimitReader(resp.Body, 16<<20))
	call.Status, call.OK, call.Duration = resp.StatusCode, resp.StatusCode == http.StatusOK && err == nil, time.Since(start)
	c.Rec.Record(ctx, call)
	if err != nil {
		return nil, 0, err
	}
	if resp.StatusCode != http.StatusOK {
		return nil, 0, &statusErr{Status: resp.StatusCode, Body: string(raw)}
	}
	var r apiResult
	if err := json.Unmarshal(raw, &r); err != nil {
		return nil, 0, errors.New("pexels: bad json")
	}
	var out []media.Video
	for _, v := range r.Videos {
		d := float64(v.Duration)
		if (p.MinDur > 0 && d < p.MinDur) || (p.MaxDur > 0 && d > p.MaxDur) {
			continue
		}
		f, ok := pickFile(v.Files)
		if !ok {
			continue
		}
		out = append(out, media.Video{
			Source:   "pexels",
			ID:       strconv.FormatInt(v.ID, 10),
			Title:    titleFromURL(v.URL),
			Author:   media.Author{Name: v.User.Name, URL: v.User.URL},
			Duration: d,
			Width:    v.Width,
			Height:   v.Height,
			CoverURL: v.Image,
			Link:     v.URL,
			License:  &License,
			Download: &media.Download{URL: f.Link, Quality: "default", Width: f.Width, Height: f.Height, Codec: "h264"},
		})
	}
	next := 0
	if r.NextPage != "" {
		next = p.Page + 1
	}
	return out, next, nil
}

// pickFile: the biggest MP4 whose long side is at most 1920 (4K files are slow to download and edit).
func pickFile(files []apiFile) (apiFile, bool) {
	var best apiFile
	found := false
	size := func(f apiFile) int { return max(f.Width, f.Height) }
	for _, f := range files {
		if f.Link == "" || (f.FileType != "" && f.FileType != "video/mp4") {
			continue
		}
		if !found {
			best, found = f, true
			continue
		}
		s, b := size(f), size(best)
		switch {
		case s <= 1920 && (b > 1920 || s > b):
			best = f
		case s > 1920 && b > 1920 && s < b:
			best = f
		}
	}
	return best, found
}

// titleFromURL: https://www.pexels.com/video/woman-pouring-coffee-3195394/ → "woman pouring coffee".
func titleFromURL(u string) string {
	pu, err := url.Parse(u)
	if err != nil {
		return ""
	}
	parts := strings.Split(strings.Trim(pu.Path, "/"), "/")
	slug := parts[len(parts)-1]
	words := strings.Split(slug, "-")
	if n := len(words); n > 1 {
		if _, err := strconv.Atoi(words[n-1]); err == nil {
			words = words[:n-1]
		}
	}
	return strings.Join(words, " ")
}

// Check runs a one-result search with the key and says whether it works.
func (c *Client) Check(ctx context.Context) (string, error) {
	_, _, err := c.Search(ctx, SearchParams{Query: "coffee", PerPage: 1})
	if err == nil {
		return "Key 可用", nil
	}
	var se *statusErr
	if errors.As(err, &se) && (se.Status == http.StatusUnauthorized || se.Status == http.StatusForbidden) {
		return "", errors.New("Pexels 不认这个 Key（无效或已停用）")
	}
	return "", fmt.Errorf("Pexels 没有正常回应：%v", err)
}

type statusErr struct {
	Status int
	Body   string
}

func (e *statusErr) Error() string { return fmt.Sprintf("pexels %d: %.200s", e.Status, e.Body) }
