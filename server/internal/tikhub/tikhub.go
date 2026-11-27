// Package tikhub calls TikHub (https://api.tikhub.io) for 抖音 links and search. The API key stays on the
// server; the client gets back a download address and fetches the file from the 抖音 CDN itself.
package tikhub

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"strings"
	"time"

	"aicut/server/internal/media"
	"aicut/server/internal/providers"
)

// Approximate prices per call in USD, for the cost page. Check against the TikHub bill.
const (
	costDetail = 0.001
	costHQ     = 0.005
	costSearch = 0.001
)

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
	return &Client{Base: strings.TrimRight(base, "/"), Key: key, HTTP: &http.Client{Timeout: 60 * time.Second}, Rec: rec}
}

func (c *Client) Configured() bool { return c != nil && c.Key != "" }

// LinkError is a link the user can't import, with a message to show as is.
type LinkError struct {
	Code    string // unreadable / private / partial / gone / not_video
	Message string
}

func (e *LinkError) Error() string { return e.Message }

var errUnreadable = &LinkError{Code: "unreadable", Message: "暂时无法读取此链接"}

// UpstreamError: TikHub itself failed (network, 5xx, rate limit). Worth retrying later.
type UpstreamError struct {
	Status int
	Err    error
}

func (e *UpstreamError) Error() string { return fmt.Sprintf("tikhub %d: %v", e.Status, e.Err) }
func (e *UpstreamError) Unwrap() error { return e.Err }

// statusError: TikHub answered 4xx (bad or unreadable input).
type statusError struct {
	Status int
	Body   string
}

func (e *statusError) Error() string { return fmt.Sprintf("tikhub %d: %s", e.Status, e.Body) }

func (c *Client) call(ctx context.Context, method, endpoint string, params url.Values, body any, cost float64) (json.RawMessage, error) {
	u := c.Base + endpoint
	if len(params) > 0 {
		u += "?" + params.Encode()
	}
	var rd io.Reader
	if body != nil {
		b, err := json.Marshal(body)
		if err != nil {
			return nil, err
		}
		rd = bytes.NewReader(b)
	}
	req, err := http.NewRequestWithContext(ctx, method, u, rd)
	if err != nil {
		return nil, err
	}
	req.Header.Set("Authorization", "Bearer "+c.Key)
	req.Header.Set("Accept", "application/json")
	if body != nil {
		req.Header.Set("Content-Type", "application/json")
	}
	start := time.Now()
	resp, err := c.HTTP.Do(req)
	call := providers.Call{Provider: "tikhub", Endpoint: endpoint, Duration: time.Since(start)}
	if err != nil {
		c.Rec.Record(ctx, call)
		return nil, &UpstreamError{Err: err}
	}
	defer resp.Body.Close()
	raw, err := io.ReadAll(io.LimitReader(resp.Body, 32<<20))
	call.Status, call.Duration = resp.StatusCode, time.Since(start)
	call.OK = resp.StatusCode == http.StatusOK && err == nil
	if call.OK {
		call.CostUSD = cost // TikHub charges successful calls only
	}
	c.Rec.Record(ctx, call)
	if err != nil {
		return nil, &UpstreamError{Status: resp.StatusCode, Err: err}
	}
	if resp.StatusCode >= 500 || resp.StatusCode == http.StatusTooManyRequests || resp.StatusCode == http.StatusUnauthorized || resp.StatusCode == http.StatusPaymentRequired {
		return nil, &UpstreamError{Status: resp.StatusCode, Err: errors.New(snippet(raw))}
	}
	if resp.StatusCode != http.StatusOK {
		return nil, &statusError{Status: resp.StatusCode, Body: snippet(raw)}
	}
	var env struct {
		Code    json.Number     `json:"code"`
		Message string          `json:"message"`
		Data    json.RawMessage `json:"data"`
	}
	if err := json.Unmarshal(raw, &env); err != nil {
		return nil, &UpstreamError{Status: resp.StatusCode, Err: fmt.Errorf("bad json: %w", err)}
	}
	if code := env.Code.String(); code != "" && code != "200" && code != "0" {
		return nil, &statusError{Status: resp.StatusCode, Body: env.Message}
	}
	return env.Data, nil
}

func snippet(b []byte) string {
	if len(b) > 300 {
		b = b[:300]
	}
	return string(b)
}

// final: errors where asking the other TikHub endpoint won't help.
func final(err error) bool {
	var le *LinkError
	return errors.As(err, &le) && le.Code != "unreadable"
}

func (c *Client) detail(ctx context.Context, endpoint string, params url.Values) (media.Video, error) {
	data, err := c.call(ctx, http.MethodGet, endpoint, params, nil, costDetail)
	if err != nil {
		var se *statusError
		if errors.As(err, &se) {
			return media.Video{}, errUnreadable
		}
		return media.Video{}, err
	}
	return ParseDetail(data)
}

// tryBoth asks the app endpoint, then the web one (TikHub's advice when the app one comes back empty).
func (c *Client) tryBoth(ctx context.Context, app, web string, params url.Values) (media.Video, error) {
	v, err := c.detail(ctx, app, params)
	if err == nil || final(err) {
		return v, err
	}
	v2, err2 := c.detail(ctx, web, params)
	if err2 == nil || final(err2) {
		return v2, err2
	}
	var ue *UpstreamError
	if errors.As(err, &ue) || errors.As(err2, &ue) {
		return media.Video{}, ue
	}
	return media.Video{}, err2
}

// VideoByShareURL reads a v.douyin.com share link (or any 抖音 video page).
func (c *Client) VideoByShareURL(ctx context.Context, share string) (media.Video, error) {
	return c.tryBoth(ctx, "/api/v1/douyin/app/v3/fetch_one_video_by_share_url", "/api/v1/douyin/web/fetch_one_video_by_share_url",
		url.Values{"share_url": {share}})
}

func (c *Client) VideoByID(ctx context.Context, awemeID string) (media.Video, error) {
	return c.tryBoth(ctx, "/api/v1/douyin/app/v3/fetch_one_video", "/api/v1/douyin/web/fetch_one_video",
		url.Values{"aweme_id": {awemeID}})
}

// OriginalURL gets the original upload (原画质). region=CN returns a mainland CDN address, which is much
// faster for users in China. Not available for 蓝V accounts and promoted (投流) videos.
func (c *Client) OriginalURL(ctx context.Context, awemeID string) (*media.Download, error) {
	data, err := c.call(ctx, http.MethodGet, "/api/v1/douyin/app/v3/fetch_video_high_quality_play_url",
		url.Values{"aweme_id": {awemeID}, "region": {"CN"}}, nil, costHQ)
	if err != nil {
		return nil, err
	}
	d := asObj(decode(data))
	u := str(d["original_video_url"])
	if u == "" {
		return nil, errors.New("no original_video_url")
	}
	vd := asObj(d["video_data"])
	dl := &media.Download{URL: u, Headers: douyinHeaders(), ExpiresAt: expiry(u), Quality: "original",
		Width: int(num(first(vd, "width"))), Height: int(num(first(vd, "height"))),
		SizeBytes: int64(num(first(vd, "file_size", "data_size", "size")))}
	return dl, nil
}

type SearchParams struct {
	Query    string
	Days     int // 0 / 3 / 7 / 30
	Label    int // 0 不限, 1 低粉爆款, 2 高完播率, 3 高涨粉率, 4 高点赞率
	Duration int // 0 不限, 1 0–15 s, 6 15–60 s, 7 60–120 s, 8 120–180 s, 9 > 180 s
}

// Search is TikHub's 视频搜索 V3 (one batch, no paging) with play counts and follower counts.
func (c *Client) Search(ctx context.Context, p SearchParams) ([]media.Video, error) {
	data, err := c.call(ctx, http.MethodPost, "/api/v1/douyin/search/fetch_video_search_v3", nil, map[string]any{
		"query": p.Query, "date_type": p.Days, "label_type": p.Label, "duration_type": p.Duration,
	}, costSearch)
	if err != nil {
		var se *statusError
		if errors.As(err, &se) {
			return nil, &UpstreamError{Status: se.Status, Err: se}
		}
		return nil, err
	}
	return ParseSearch(data), nil
}

// Check asks TikHub for the account behind the key (an account endpoint, not a paid data call)
// and says whether the key works, with the balance when TikHub reports one.
func (c *Client) Check(ctx context.Context) (string, error) {
	data, err := c.call(ctx, http.MethodGet, "/api/v1/tikhub/user/get_user_info", nil, nil, 0)
	if err != nil {
		var ue *UpstreamError
		var se *statusError
		switch {
		case errors.As(err, &ue) && ue.Status == http.StatusUnauthorized, errors.As(err, &se) && se.Status == http.StatusForbidden:
			return "", errors.New("TikHub 不认这个 Key（无效、过期或没有权限）")
		case errors.As(err, &ue) && ue.Status == http.StatusPaymentRequired:
			return "", errors.New("Key 有效，但 TikHub 账户余额不足")
		}
		return "", fmt.Errorf("TikHub 没有正常回应：%v", err)
	}
	if b, ok := findBalance(decode(data), 0); ok {
		return "Key 可用，TikHub 余额 " + b, nil
	}
	return "Key 可用", nil
}

// findBalance looks for a "balance" field anywhere in the reply (the account payload is nested).
func findBalance(v any, depth int) (string, bool) {
	if depth > 4 {
		return "", false
	}
	switch x := v.(type) {
	case map[string]any:
		if b, ok := x["balance"]; ok {
			if s := str(b); s != "" {
				return s, true
			}
		}
		for _, child := range x {
			if s, ok := findBalance(child, depth+1); ok {
				return s, true
			}
		}
	case []any:
		for _, child := range x {
			if s, ok := findBalance(child, depth+1); ok {
				return s, true
			}
		}
	}
	return "", false
}
