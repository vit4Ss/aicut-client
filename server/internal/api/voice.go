package api

import (
	"context"
	"encoding/base64"
	"errors"
	"math"
	"net/http"
	"strings"
	"time"
	"unicode/utf8"

	"aicut/server/internal/accounts"
	"aicut/server/internal/llm"
)

type synthReq struct {
	Text  string  `json:"text"`
	Voice string  `json:"voice"` // the client's voice id; for now every line uses the console's voice
	Speed float64 `json:"speed"`
}

// POST /v1/voice/synthesize — 配音 (docs/后端接口.md §4) with the 「配音」 vendor (OpenAI-style /audio/speech).
// Price item voice (per line), charged once the audio is back.
func (s *Server) voiceSynthesize(w http.ResponseWriter, r *http.Request, u accounts.User) {
	var req synthReq
	if !readJSON(w, r, 64<<10, &req) {
		return
	}
	req.Text = strings.TrimSpace(req.Text)
	if req.Text == "" || utf8.RuneCountInString(req.Text) > 300 {
		writeErr(w, http.StatusBadRequest, "invalid_request", "旁白不能为空，一句最多 300 字")
		return
	}
	if req.Speed == 0 {
		req.Speed = 1
	}
	if req.Speed < 0.5 || req.Speed > 2 || math.IsNaN(req.Speed) {
		writeErr(w, http.StatusBadRequest, "invalid_request", "语速要在 0.5 到 2 之间")
		return
	}
	ctx := r.Context()
	if _, err := s.Bill.Quote(ctx, u.ID, "voice", 1); err != nil {
		if !s.billingErr(w, err) {
			s.internal(w, err)
		}
		return
	}
	tts, voice, err := s.Vendors.SpeechClient(ctx)
	if err != nil {
		s.internal(w, err)
		return
	}
	if tts == nil {
		writeErr(w, http.StatusServiceUnavailable, "service_unavailable", "配音暂时不可用（服务器还没配置配音服务）")
		return
	}
	ctx, cancel := context.WithTimeout(ctx, 60*time.Second)
	defer cancel()
	audio, ct, err := tts.Speech(ctx, req.Text, voice, req.Speed, "wav")
	if err != nil {
		var le *llm.Error
		if errors.As(err, &le) {
			s.Log.Warn("voice", "user", u.ID, "err", le.Message)
		}
		writeErr(w, http.StatusBadGateway, "upstream_error", "配音没有成功，请稍后重试")
		return
	}
	format, secs := "wav", llm.WAVSeconds(audio)
	if secs == 0 { // the service sent something else (mp3, …): the client measures it
		format = "mp3"
		if strings.Contains(ct, "ogg") || strings.Contains(ct, "opus") {
			format = "ogg"
		}
	}
	used, err := s.Bill.Charge(r.Context(), u.ID, "voice", 1, "配音")
	if err != nil {
		if !s.billingErr(w, err) {
			s.internal(w, err)
		}
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{
		"audio_base64": base64.StdEncoding.EncodeToString(audio),
		"format":       format,
		"duration":     math.Round(secs*100) / 100,
		"credits_used": used,
	})
}
