package api

import (
	"context"
	"errors"
	"net/http"
	"time"

	"aicut/server/internal/accounts"
	"aicut/server/internal/cutplan"
	"aicut/server/internal/llm"
)

// POST /v1/cut/plan — 初剪规划 (docs/后端接口.md §3) with the 「AI 模型」 from the admin console.
// Price item cut_plan (free by default, capped per day); charged only when a plan comes back.
func (s *Server) cutPlan(w http.ResponseWriter, r *http.Request, u accounts.User) {
	var req cutplan.Request
	if !readJSON(w, r, 8<<20, &req) {
		return
	}
	if err := cutplan.Validate(&req); err != nil {
		writeErr(w, http.StatusBadRequest, "invalid_request", err.Error())
		return
	}
	ctx := r.Context()
	if _, err := s.Bill.Quote(ctx, u.ID, "cut_plan", 1); err != nil {
		if !s.billingErr(w, err) {
			s.internal(w, err)
		}
		return
	}
	model, _, err := s.Vendors.ModelClient(ctx)
	if err != nil {
		s.internal(w, err)
		return
	}
	if model == nil {
		writeErr(w, http.StatusServiceUnavailable, "service_unavailable", "AI 初剪暂时不可用（服务器还没配置 AI 模型）")
		return
	}
	ctx, cancel := context.WithTimeout(ctx, 100*time.Second)
	defer cancel()
	res, err := cutplan.Run(ctx, model, &req)
	if err != nil {
		var le *llm.Error
		if errors.As(err, &le) {
			s.Log.Warn("cut plan", "user", u.ID, "segments", len(req.Segments), "err", le.Message)
		} else {
			s.Log.Warn("cut plan", "user", u.ID, "err", err)
		}
		writeErr(w, http.StatusBadGateway, "upstream_error", "AI 初剪没有成功，请稍后重试")
		return
	}
	used, err := s.Bill.Charge(r.Context(), u.ID, "cut_plan", 1, "生成初剪")
	if err != nil {
		if !s.billingErr(w, err) {
			s.internal(w, err)
		}
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"clips": res.Clips, "voice": res.Voice, "music_style": res.MusicStyle, "credits_used": used})
}
