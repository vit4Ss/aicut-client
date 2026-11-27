package api

import (
	"fmt"
	"net/http"
	"strings"
	"time"
	"unicode/utf8"

	"aicut/server/internal/accounts"
	"aicut/server/internal/media"
	"aicut/server/internal/pexels"
	"aicut/server/internal/tikhub"
)

type searchReq struct {
	Source      string `json:"source"` // "douyin" (default) | "stock"
	Query       string `json:"query"`
	Days        int    `json:"days"`        // 抖音: 0 / 3 / 7 / 30
	Label       string `json:"label"`       // 抖音: low_fans / high_completion / high_followers / high_likes
	Duration    string `json:"duration"`    // 0-15 / 15-60 / 60-120 / 120-180 / 180+
	Orientation string `json:"orientation"` // stock: portrait / landscape / square
	Page        int    `json:"page"`        // stock only (抖音 search has no paging)
}

type searchResp struct {
	Items       []media.Video `json:"items"`
	NextPage    int           `json:"next_page,omitempty"`
	CreditsUsed int64         `json:"credits_used"`
	Cached      bool          `json:"cached,omitempty"`
}

var labels = map[string]struct {
	code int
	tag  string
}{
	"":                {0, ""},
	"low_fans":        {1, "低粉爆款"},
	"high_completion": {2, "高完播率"},
	"high_followers":  {3, "高涨粉率"},
	"high_likes":      {4, "高点赞率"},
}

var durations = map[string]struct {
	code     int
	min, max float64
}{
	"":        {0, 0, 0},
	"0-15":    {1, 0, 15},
	"15-60":   {6, 15, 60},
	"60-120":  {7, 60, 120},
	"120-180": {8, 120, 180},
	"180+":    {9, 180, 0},
}

// POST /v1/videos/search — keyword search on 抖音 (TikHub) or the stock library (Pexels).
// Cached for an hour; a cached answer costs nothing.
func (s *Server) videosSearch(w http.ResponseWriter, r *http.Request, u accounts.User) {
	var req searchReq
	if !readJSON(w, r, 64<<10, &req) {
		return
	}
	req.Query = strings.TrimSpace(req.Query)
	if req.Source == "" {
		req.Source = "douyin"
	}
	if n := utf8.RuneCountInString(req.Query); n == 0 || n > 50 {
		writeErr(w, http.StatusBadRequest, "invalid_query", "搜索词要 1–50 个字")
		return
	}
	lab, ok1 := labels[req.Label]
	dur, ok2 := durations[req.Duration]
	if !ok1 || !ok2 || (req.Days != 0 && req.Days != 3 && req.Days != 7 && req.Days != 30) {
		writeErr(w, http.StatusBadRequest, "invalid_filter", "筛选条件不对")
		return
	}
	var tik *tikhub.Client
	var pex *pexels.Client
	var verr error
	switch req.Source {
	case "douyin":
		if tik, verr = s.Vendors.TikHubClient(r.Context()); verr == nil && tik == nil {
			writeErr(w, http.StatusServiceUnavailable, "service_unavailable", "热门搜索暂时不可用，可以粘贴链接或导入本地视频")
			return
		}
	case "stock":
		if pex, verr = s.Vendors.PexelsClient(r.Context()); verr == nil && pex == nil {
			writeErr(w, http.StatusServiceUnavailable, "service_unavailable", "正版素材库暂时不可用")
			return
		}
		if req.Page <= 0 {
			req.Page = 1
		}
	default:
		writeErr(w, http.StatusBadRequest, "invalid_source", "来源只能是 douyin 或 stock")
		return
	}
	if verr != nil {
		s.internal(w, verr)
		return
	}

	key := fmt.Sprintf("%s|%s|%d|%s|%s|%s|%d", req.Source, req.Query, req.Days, req.Label, req.Duration, req.Orientation, req.Page)
	if v, ok := s.searchCache.Get(key); ok {
		res := v.(searchResp)
		res.Cached, res.CreditsUsed = true, 0
		writeJSON(w, http.StatusOK, res)
		return
	}
	ctx := r.Context()
	if _, err := s.Bill.Quote(ctx, u.ID, "video_search", 1); err != nil {
		if !s.billingErr(w, err) {
			s.internal(w, err)
		}
		return
	}

	var res searchResp
	var err error
	if req.Source == "douyin" {
		res.Items, err = tik.Search(ctx, tikhub.SearchParams{Query: req.Query, Days: req.Days, Label: lab.code, Duration: dur.code})
		if lab.tag != "" {
			for i := range res.Items {
				res.Items[i].Tags = append(res.Items[i].Tags, lab.tag)
			}
		}
	} else {
		res.Items, res.NextPage, err = pex.Search(ctx, pexels.SearchParams{Query: req.Query, Orientation: req.Orientation,
			Page: req.Page, MinDur: dur.min, MaxDur: dur.max})
	}
	if err != nil {
		s.Log.Warn("search", "source", req.Source, "err", err)
		writeErr(w, http.StatusBadGateway, "upstream_error", "搜索暂时不可用，请稍后重试")
		return
	}
	if res.Items == nil {
		res.Items = []media.Video{}
	}
	used, err := s.Bill.Charge(ctx, u.ID, "video_search", 1, req.Source+"："+req.Query)
	if err != nil {
		if !s.billingErr(w, err) {
			s.internal(w, err)
		}
		return
	}
	s.searchCache.Set(key, res, time.Hour)
	res.CreditsUsed = used
	writeJSON(w, http.StatusOK, res)
}
