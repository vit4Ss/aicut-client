package api

import (
	"errors"
	"net/http"
	"strconv"
	"strings"
	"time"

	"aicut/server/internal/accounts"
	"aicut/server/internal/media"
	"aicut/server/internal/tikhub"
)

const maxLinks = 50

type resolveReq struct {
	Text    string   `json:"text"`    // pasted share text, may hold several links
	Links   []string `json:"links"`   // or links one by one
	Quality string   `json:"quality"` // "default" (default) | "original"
}

type resolveItem struct {
	Input string       `json:"input"`
	OK    bool         `json:"ok"`
	Video *media.Video `json:"video,omitempty"`
	Error *errBody     `json:"error,omitempty"`
	Note  string       `json:"note,omitempty"`
}

// POST /v1/link/resolve — 抖音 share links → work info + a download address the client fetches itself
// (docs/产品设计.md 7.0.2a). Only resolved works are counted; refreshing an address within 24 h is free.
func (s *Server) linkResolve(w http.ResponseWriter, r *http.Request, u accounts.User) {
	tik, err := s.Vendors.TikHubClient(r.Context())
	if err != nil {
		s.internal(w, err)
		return
	}
	if tik == nil {
		writeErr(w, http.StatusServiceUnavailable, "service_unavailable", "抖音链接解析暂时不可用")
		return
	}
	var req resolveReq
	if !readJSON(w, r, 1<<20, &req) {
		return
	}
	links := tikhub.ExtractLinks(req.Text + "\n" + strings.Join(req.Links, "\n"))
	if len(links) == 0 {
		writeErr(w, http.StatusBadRequest, "no_links", "没有找到抖音链接")
		return
	}
	if len(links) > maxLinks {
		writeErr(w, http.StatusBadRequest, "too_many_links", "一次最多 "+strconv.Itoa(maxLinks)+" 条")
		return
	}
	original := req.Quality == "original"
	ctx := r.Context()
	uid := strconv.FormatInt(u.ID, 10)

	// Check up front that the user can pay for the links not seen in the last 24 h.
	fresh := 0
	for _, l := range links {
		if _, ok := s.resolved.Get(uid + "|" + l); !ok {
			fresh++
		}
	}
	if _, err := s.Bill.Quote(ctx, u.ID, "link_resolve", float64(fresh)); err != nil {
		if !s.billingErr(w, err) {
			s.internal(w, err)
		}
		return
	}
	if original {
		if _, err := s.Bill.Quote(ctx, u.ID, "link_original", float64(len(links))); err != nil {
			if !s.billingErr(w, err) {
				s.internal(w, err)
			}
			return
		}
	}

	items := make([]resolveItem, len(links))
	forEach(ctx, len(links), 5, func(i int) {
		l := links[i]
		var v media.Video
		var err error
		if id := tikhub.AwemeID(l); id != "" {
			v, err = tik.VideoByID(ctx, id)
		} else {
			v, err = tik.VideoByShareURL(ctx, l)
		}
		items[i].Input = l
		if err != nil {
			items[i].Error = linkErr(err)
			if !isLinkErr(err) {
				s.Log.Warn("resolve link", "link", l, "err", err)
			}
			return
		}
		items[i].OK, items[i].Video = true, &v
	})
	if ctx.Err() != nil {
		return
	}

	newWorks, origOK := 0, 0
	if original {
		forEach(ctx, len(items), 5, func(i int) {
			it := &items[i]
			if !it.OK {
				return
			}
			d, err := tik.OriginalURL(ctx, it.Video.ID)
			if err != nil {
				it.Note = "拿不到原画质（蓝V账号和投流作品不提供），已用默认画质"
				return
			}
			if d.Width == 0 && it.Video.Download != nil {
				d.Width, d.Height = it.Video.Download.Width, it.Video.Download.Height
			}
			it.Video.Download = d
		})
		for _, it := range items {
			if it.OK && it.Video.Download != nil && it.Video.Download.Quality == "original" {
				origOK++
			}
		}
	}
	for _, it := range items {
		if !it.OK {
			continue
		}
		_, seenLink := s.resolved.Get(uid + "|" + it.Input)
		_, seenWork := s.resolved.Get(uid + "|" + it.Video.ID)
		if !seenLink && !seenWork {
			newWorks++
		}
	}

	used, err := s.Bill.Charge(ctx, u.ID, "link_resolve", float64(newWorks), "抖音链接解析")
	if err == nil && origOK > 0 {
		var more int64
		more, err = s.Bill.Charge(ctx, u.ID, "link_original", float64(origOK), "抖音原画质")
		used += more
	}
	if err != nil {
		if !s.billingErr(w, err) {
			s.internal(w, err)
		}
		return
	}
	for _, it := range items {
		if it.OK {
			s.resolved.Set(uid+"|"+it.Input, true, 24*time.Hour)
			s.resolved.Set(uid+"|"+it.Video.ID, true, 24*time.Hour)
		}
	}
	writeJSON(w, http.StatusOK, map[string]any{"items": items, "credits_used": used})
}

func isLinkErr(err error) bool {
	var le *tikhub.LinkError
	return errors.As(err, &le)
}

func linkErr(err error) *errBody {
	var le *tikhub.LinkError
	if errors.As(err, &le) {
		code := "unreadable_link"
		if le.Code != "unreadable" {
			code = le.Code
		}
		return &errBody{Code: code, Message: le.Message}
	}
	return &errBody{Code: "upstream_error", Message: "暂时无法读取此链接，请稍后重试"}
}
