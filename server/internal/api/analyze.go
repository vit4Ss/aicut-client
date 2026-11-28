package api

import (
	"context"
	"errors"
	"net/http"
	"time"

	"aicut/server/internal/accounts"
	"aicut/server/internal/analyze"
	"aicut/server/internal/llm"
)

// The client waits up to 180 s for an answer; stop a little before that.
const analyzeDeadline = 170 * time.Second

// analyzeSlots caps the analyses running at once on this server (each one runs several model calls).
var analyzeSlots = make(chan struct{}, 8)

// POST /v1/analyze/segments — 素材理解 (docs/后端接口.md §2, 产品设计 7.0.3). Billed per minute of the file
// (收费项 analyze), only after the analysis worked.
func (s *Server) analyzeSegments(w http.ResponseWriter, r *http.Request, u accounts.User) {
	var req analyze.Request
	if !readJSON(w, r, 96<<20, &req) {
		return
	}
	if err := analyze.Validate(&req); err != nil {
		writeErr(w, http.StatusBadRequest, "invalid_request", err.Error())
		return
	}
	ctx := r.Context()
	minutes := req.Asset.Duration / 60
	if _, err := s.Bill.Quote(ctx, u.ID, "analyze", minutes); err != nil {
		if !s.billingErr(w, err) {
			s.internal(w, err)
		}
		return
	}
	model, conc, err := s.Vendors.ModelClient(ctx)
	if err != nil {
		s.internal(w, err)
		return
	}
	if model == nil {
		writeErr(w, http.StatusServiceUnavailable, "service_unavailable", "AI 分析暂时不可用（服务器还没配置 AI 模型）")
		return
	}

	ctx, cancel := context.WithTimeout(ctx, analyzeDeadline)
	defer cancel()
	select {
	case analyzeSlots <- struct{}{}:
		defer func() { <-analyzeSlots }()
	case <-ctx.Done():
		writeErr(w, http.StatusServiceUnavailable, "service_unavailable", "现在分析的人太多，请稍后重试")
		return
	}
	res, err := analyze.Run(ctx, model, &req, analyze.Options{Concurrency: conc})
	if err != nil {
		var le *llm.Error
		if errors.As(err, &le) {
			s.Log.Warn("analyze", "user", u.ID, "asset", req.Asset.Name, "segments", len(req.Segments), "err", le.Message)
		} else {
			s.Log.Warn("analyze", "user", u.ID, "err", err)
		}
		msg := "AI 分析没有完成，没有扣积分，请稍后重试"
		if errors.Is(err, context.DeadlineExceeded) || ctx.Err() != nil {
			msg = "这条素材太长，AI 分析超时了，没有扣积分，请稍后重试"
		}
		writeErr(w, http.StatusBadGateway, "upstream_error", msg)
		return
	}
	used, err := s.Bill.Charge(r.Context(), u.ID, "analyze", minutes, "AI 分析素材："+req.Asset.Name)
	if err != nil {
		if !s.billingErr(w, err) {
			s.internal(w, err)
		}
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{
		"segments":     res.Segments,
		"summary":      res.Summary,
		"transcript":   nonNil(res.Transcript),
		"model":        res.Model,
		"credits_used": used,
	})
}

func nonNil(l []llm.Line) []llm.Line {
	if l == nil {
		return []llm.Line{}
	}
	return l
}
