package api

import (
	"context"
	"errors"
	"fmt"
	"math"
	"net/http"
	"strings"
	"time"
	"unicode/utf8"

	"aicut/server/internal/accounts"
	"aicut/server/internal/llm"
)

// Narration is read at about 6 characters a second (the client's estimate too).
const charsPerSec = 6.

type shortenReq struct {
	Text       string  `json:"text"`
	MaxSeconds float64 `json:"max_seconds"`
	Voice      string  `json:"voice"`
}

// shortLine cleans a model reply down to the sentence: first non-empty line, no quotes or labels.
func shortLine(reply string) string {
	for _, l := range strings.Split(reply, "\n") {
		l = strings.TrimSpace(l)
		for _, p := range []string{"改写后：", "改写：", "答：", "旁白："} {
			l = strings.TrimPrefix(l, p)
		}
		l = strings.Trim(l, " \t\"'“”「」『』")
		if l != "" {
			return l
		}
	}
	return ""
}

// POST /v1/voice/shorten — 旁白改短 (docs/后端接口.md §5) with the 「AI 模型」. Price item voice_shorten.
func (s *Server) voiceShorten(w http.ResponseWriter, r *http.Request, u accounts.User) {
	var req shortenReq
	if !readJSON(w, r, 64<<10, &req) {
		return
	}
	req.Text = strings.TrimSpace(req.Text)
	if req.Text == "" || utf8.RuneCountInString(req.Text) > 500 || req.MaxSeconds < 0.5 || req.MaxSeconds > 60 || math.IsNaN(req.MaxSeconds) {
		writeErr(w, http.StatusBadRequest, "invalid_request", "旁白不能为空（500 字以内），时长要在 0.5 到 60 秒之间")
		return
	}
	ctx := r.Context()
	if _, err := s.Bill.Quote(ctx, u.ID, "voice_shorten", 1); err != nil {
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
		writeErr(w, http.StatusServiceUnavailable, "service_unavailable", "AI 改短暂时不可用（服务器还没配置 AI 模型）")
		return
	}
	limit := int(math.Max(2, math.Floor(req.MaxSeconds*charsPerSec)))
	ctx, cancel := context.WithTimeout(ctx, 40*time.Second)
	defer cancel()
	var best string
	for try := 0; try < 2; try++ {
		ask := fmt.Sprintf("把下面这句短视频旁白改短到 %d 个字以内（含标点），要在 %.1f 秒内念完。保留产品名和最重要的卖点，口语、通顺、意思不变，不用「最」「第一」这类极限词。只输出改好的这一句。\n\n%s", limit, req.MaxSeconds, req.Text)
		if try > 0 {
			ask = fmt.Sprintf("还是太长了。只要 %d 个字以内，删掉次要的内容。只输出改好的这一句。\n\n%s", limit, req.Text)
		}
		reply, _, err := model.Chat(ctx, []llm.Message{
			{Role: "system", Content: "你是抖音带货短视频的文案编辑，擅长把旁白改得又短又顺口。"},
			{Role: "user", Content: ask},
		}, llm.ChatOpts{MaxTokens: 200, Temperature: 0.5})
		if err != nil {
			var le *llm.Error
			if errors.As(err, &le) {
				s.Log.Warn("voice shorten", "user", u.ID, "err", le.Message)
			}
			if best != "" {
				break
			}
			writeErr(w, http.StatusBadGateway, "upstream_error", "AI 改短没有成功，请稍后重试")
			return
		}
		if t := shortLine(reply); t != "" && (best == "" || utf8.RuneCountInString(t) < utf8.RuneCountInString(best)) {
			best = t
		}
		if best != "" && utf8.RuneCountInString(best) <= limit {
			break
		}
	}
	if best == "" {
		writeErr(w, http.StatusBadGateway, "upstream_error", "AI 改短没有成功，请稍后重试")
		return
	}
	used, err := s.Bill.Charge(r.Context(), u.ID, "voice_shorten", 1, "旁白改短")
	if err != nil {
		if !s.billingErr(w, err) {
			s.internal(w, err)
		}
		return
	}
	est := math.Round(float64(utf8.RuneCountInString(best))/charsPerSec*10) / 10
	writeJSON(w, http.StatusOK, map[string]any{"text": best, "estimated_seconds": est, "credits_used": used})
}
