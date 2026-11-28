// Package llm talks to any model service with an OpenAI-compatible API (阿里云百炼 compatible mode,
// 火山方舟, Google Gemini's OpenAI endpoint, OpenAI itself …): chat completions with images, and
// optionally /audio/transcriptions for speech. Which service and model is set in the admin console.
package llm

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"mime/multipart"
	"net/http"
	"net/textproto"
	"strings"
	"time"
	"unicode/utf8"

	"aicut/server/internal/providers"
)

type Client struct {
	Base       string // e.g. https://dashscope.aliyuncs.com/compatible-mode/v1
	Key        string
	Model      string // vision chat model
	AudioModel string // speech model for /audio/transcriptions; "" = no transcripts
	// Prices for the cost page, USD per million tokens (0 = unknown).
	PriceIn, PriceOut float64
	// Text-to-speech model for /audio/speech and its price in USD per million characters.
	SpeechModel string
	PriceChars  float64
	HTTP        *http.Client
	Rec         providers.Recorder
}

func New(base, key string, rec providers.Recorder) *Client {
	if rec == nil {
		rec = providers.Nop{}
	}
	return &Client{Base: strings.TrimRight(base, "/"), Key: key, HTTP: &http.Client{Timeout: 120 * time.Second}, Rec: rec}
}

// Error is a failed call. Temporary errors (rate limit, server trouble, timeouts) are worth retrying.
type Error struct {
	Status    int
	Message   string // shown to the admin (测试) and logged; never to end users verbatim
	Temporary bool
}

func (e *Error) Error() string { return e.Message }

// Part is one piece of a user message: text or an image (data URL or https URL).
type Part struct {
	Type     string    `json:"type"`
	Text     string    `json:"text,omitempty"`
	ImageURL *ImageURL `json:"image_url,omitempty"`
}

type ImageURL struct {
	URL string `json:"url"`
}

func Text(s string) Part { return Part{Type: "text", Text: s} }

// JPEG wraps base64 JPEG data as an image part.
func JPEG(b64 string) Part {
	return Part{Type: "image_url", ImageURL: &ImageURL{URL: "data:image/jpeg;base64," + b64}}
}

type Message struct {
	Role    string `json:"role"`
	Content any    `json:"content"` // string or []Part
}

type Usage struct {
	PromptTokens     int `json:"prompt_tokens"`
	CompletionTokens int `json:"completion_tokens"`
}

type ChatOpts struct {
	MaxTokens   int
	Temperature float64
	JSON        bool // ask for a JSON object (response_format); dropped automatically if the model refuses it
}

// Chat sends one chat completion and returns the reply text.
func (c *Client) Chat(ctx context.Context, msgs []Message, o ChatOpts) (string, Usage, error) {
	body := map[string]any{"model": c.Model, "messages": msgs, "temperature": o.Temperature}
	if o.MaxTokens > 0 {
		body["max_tokens"] = o.MaxTokens
	}
	if o.JSON {
		body["response_format"] = map[string]string{"type": "json_object"}
	}
	text, u, err := c.chat(ctx, body)
	var e *Error
	if o.JSON && errors.As(err, &e) && e.Status == http.StatusBadRequest && strings.Contains(strings.ToLower(e.Message), "response_format") {
		delete(body, "response_format")
		text, u, err = c.chat(ctx, body)
	}
	return text, u, err
}

func (c *Client) chat(ctx context.Context, body map[string]any) (string, Usage, error) {
	raw, _ := json.Marshal(body)
	start := time.Now()
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, c.Base+"/chat/completions", bytes.NewReader(raw))
	if err != nil {
		return "", Usage{}, err
	}
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("Authorization", "Bearer "+c.Key)
	var out struct {
		Choices []struct {
			Message struct {
				Content any `json:"content"`
			} `json:"message"`
			FinishReason string `json:"finish_reason"`
		} `json:"choices"`
		Usage Usage `json:"usage"`
	}
	status, err := c.do(req, &out)
	cost := (float64(out.Usage.PromptTokens)*c.PriceIn + float64(out.Usage.CompletionTokens)*c.PriceOut) / 1e6
	c.Rec.Record(ctx, providers.Call{Provider: "model", Endpoint: "chat " + c.Model, Status: status, OK: err == nil,
		Duration: time.Since(start), CostUSD: cost})
	if err != nil {
		return "", out.Usage, err
	}
	if len(out.Choices) == 0 {
		return "", out.Usage, &Error{Status: status, Message: "模型没有返回内容", Temporary: true}
	}
	return contentText(out.Choices[0].Message.Content), out.Usage, nil
}

// contentText: content is usually a string; some services return a list of parts.
func contentText(v any) string {
	switch c := v.(type) {
	case string:
		return c
	case []any:
		var b strings.Builder
		for _, p := range c {
			if m, ok := p.(map[string]any); ok {
				if t, ok := m["text"].(string); ok {
					b.WriteString(t)
				}
			}
		}
		return b.String()
	}
	return ""
}

// do sends req and decodes a 2xx JSON answer into out; anything else becomes an *Error.
func (c *Client) do(req *http.Request, out any) (int, error) {
	resp, err := c.HTTP.Do(req)
	if err != nil {
		if req.Context().Err() != nil {
			return 0, &Error{Message: "等模型回复超时了", Temporary: true}
		}
		return 0, &Error{Message: "连不上模型服务：" + err.Error(), Temporary: true}
	}
	defer resp.Body.Close()
	b, _ := io.ReadAll(io.LimitReader(resp.Body, 8<<20))
	if resp.StatusCode/100 != 2 {
		return resp.StatusCode, statusErr(resp.StatusCode, b)
	}
	if err := json.Unmarshal(b, out); err != nil {
		return resp.StatusCode, &Error{Status: resp.StatusCode, Message: "模型服务返回的不是 JSON", Temporary: true}
	}
	return resp.StatusCode, nil
}

func statusErr(status int, body []byte) *Error {
	var e struct {
		Error struct {
			Message string `json:"message"`
			Code    any    `json:"code"`
		} `json:"error"`
		Message string `json:"message"`
	}
	json.Unmarshal(body, &e)
	msg := e.Error.Message
	if msg == "" {
		msg = e.Message
	}
	if msg == "" {
		msg = strings.TrimSpace(string(body))
		if len(msg) > 200 {
			msg = msg[:200]
		}
	}
	switch {
	case status == http.StatusUnauthorized || status == http.StatusForbidden:
		return &Error{Status: status, Message: "服务商不认这个 Key（" + msg + "）"}
	case status == http.StatusNotFound:
		return &Error{Status: status, Message: "接口地址或模型名不对（" + msg + "）"}
	case status == http.StatusTooManyRequests:
		return &Error{Status: status, Message: "请求太频繁或额度用完（" + msg + "）", Temporary: true}
	case status >= 500:
		return &Error{Status: status, Message: fmt.Sprintf("模型服务出错（%d）：%s", status, msg), Temporary: true}
	}
	return &Error{Status: status, Message: fmt.Sprintf("模型服务拒绝了请求（%d）：%s", status, msg)}
}

// Line is one stretch of speech, times in seconds from the start of the audio.
type Line struct {
	Start float64 `json:"start"`
	End   float64 `json:"end"`
	Text  string  `json:"text"`
}

// Transcribe sends audio to /audio/transcriptions (Whisper-style) and returns the timed lines.
func (c *Client) Transcribe(ctx context.Context, audio []byte, filename, contentType string, duration float64) ([]Line, error) {
	var buf bytes.Buffer
	mw := multipart.NewWriter(&buf)
	h := textproto.MIMEHeader{}
	h.Set("Content-Disposition", fmt.Sprintf(`form-data; name="file"; filename=%q`, filename))
	h.Set("Content-Type", contentType)
	fw, _ := mw.CreatePart(h)
	fw.Write(audio)
	mw.WriteField("model", c.AudioModel)
	mw.WriteField("response_format", "verbose_json")
	mw.WriteField("prompt", "以下是普通话的句子，使用简体中文和标点。")
	mw.Close()
	start := time.Now()
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, c.Base+"/audio/transcriptions", &buf)
	if err != nil {
		return nil, err
	}
	req.Header.Set("Content-Type", mw.FormDataContentType())
	req.Header.Set("Authorization", "Bearer "+c.Key)
	var out struct {
		Text     string `json:"text"`
		Segments []Line `json:"segments"`
	}
	status, err := c.do(req, &out)
	c.Rec.Record(ctx, providers.Call{Provider: "model", Endpoint: "transcribe " + c.AudioModel, Status: status, OK: err == nil,
		Duration: time.Since(start)})
	if err != nil {
		return nil, err
	}
	var lines []Line
	for _, l := range out.Segments {
		if t := strings.TrimSpace(l.Text); t != "" {
			lines = append(lines, Line{l.Start, l.End, t})
		}
	}
	if len(lines) == 0 && strings.TrimSpace(out.Text) != "" {
		lines = []Line{{0, duration, strings.TrimSpace(out.Text)}}
	}
	return lines, nil
}

// Check sends a tiny request and says whether the address, key and model work.
func (c *Client) Check(ctx context.Context) (string, error) {
	if c.Model == "" {
		return "", errors.New("还没有填「看画面的模型」")
	}
	reply, _, err := c.Chat(ctx, []Message{{Role: "user", Content: "只回复两个字：可以"}}, ChatOpts{MaxTokens: 8})
	if err != nil {
		return "", err
	}
	msg := "Key 可用，模型 " + c.Model + " 回复了「" + strings.TrimSpace(reply) + "」"
	if c.AudioModel != "" {
		msg += "；口播识别模型 " + c.AudioModel + " 在第一次分析带声音的素材时才会用到"
	}
	return msg, nil
}

// Speech turns text into audio through /audio/speech (OpenAI-style). format: "wav" or "mp3".
// Returns the audio and its content type.
func (c *Client) Speech(ctx context.Context, text, voice string, speed float64, format string) ([]byte, string, error) {
	body := map[string]any{"model": c.SpeechModel, "input": text, "voice": voice, "response_format": format}
	if speed > 0 && speed != 1 {
		body["speed"] = speed
	}
	raw, _ := json.Marshal(body)
	start := time.Now()
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, c.Base+"/audio/speech", bytes.NewReader(raw))
	if err != nil {
		return nil, "", err
	}
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("Authorization", "Bearer "+c.Key)
	resp, err := c.HTTP.Do(req)
	status := 0
	var audio []byte
	if err == nil {
		status = resp.StatusCode
		audio, _ = io.ReadAll(io.LimitReader(resp.Body, 32<<20))
		resp.Body.Close()
	}
	ok := err == nil && status/100 == 2 && len(audio) > 0
	cost := float64(utf8.RuneCountInString(text)) * c.PriceChars / 1e6
	c.Rec.Record(ctx, providers.Call{Provider: "speech", Endpoint: "speech " + c.SpeechModel, Status: status, OK: ok, Duration: time.Since(start), CostUSD: cost})
	switch {
	case err != nil:
		if ctx.Err() != nil {
			return nil, "", &Error{Message: "等配音服务回复超时了", Temporary: true}
		}
		return nil, "", &Error{Message: "连不上配音服务：" + err.Error(), Temporary: true}
	case status/100 != 2:
		return nil, "", statusErr(status, audio)
	case len(audio) == 0:
		return nil, "", &Error{Status: status, Message: "配音服务没有返回声音", Temporary: true}
	}
	ct := resp.Header.Get("Content-Type")
	if strings.Contains(ct, "json") {
		return nil, "", &Error{Status: status, Message: "配音服务返回的不是声音：" + strings.TrimSpace(string(audio[:min(len(audio), 200)]))}
	}
	return audio, ct, nil
}

// WAVSeconds reads the length of a PCM WAV file from its header (0 if it isn't one).
func WAVSeconds(b []byte) float64 {
	if len(b) < 12 || string(b[0:4]) != "RIFF" || string(b[8:12]) != "WAVE" {
		return 0
	}
	byteRate, dataLen := 0, -1
	for i := 12; i+8 <= len(b); {
		id, size := string(b[i:i+4]), int(uint32(b[i+4])|uint32(b[i+5])<<8|uint32(b[i+6])<<16|uint32(b[i+7])<<24)
		switch id {
		case "fmt ":
			if i+16 <= len(b) {
				byteRate = int(uint32(b[i+16]) | uint32(b[i+17])<<8 | uint32(b[i+18])<<16 | uint32(b[i+19])<<24)
			}
		case "data":
			dataLen = len(b) - (i + 8)
			if size > 0 && size < dataLen {
				dataLen = size
			}
		}
		if id == "data" {
			break
		}
		i += 8 + size + size%2
	}
	if byteRate <= 0 || dataLen < 0 {
		return 0
	}
	return float64(dataLen) / float64(byteRate)
}
