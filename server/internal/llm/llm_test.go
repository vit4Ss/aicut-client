package llm

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
)

func TestChatFallbacksAndErrors(t *testing.T) {
	var sawFormat, sawPlain bool
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") != "Bearer good" {
			w.WriteHeader(http.StatusUnauthorized)
			w.Write([]byte(`{"error": {"message": "invalid api key"}}`))
			return
		}
		var body map[string]any
		json.NewDecoder(r.Body).Decode(&body)
		if _, ok := body["response_format"]; ok {
			sawFormat = true
			w.WriteHeader(http.StatusBadRequest)
			w.Write([]byte(`{"error": {"message": "response_format is not supported by this model"}}`))
			return
		}
		sawPlain = true
		// Some services answer with a list of parts.
		w.Write([]byte(`{"choices": [{"message": {"content": [{"type": "text", "text": "{\"ok\": "}, {"type": "text", "text": "true}"}]}}],
			"usage": {"prompt_tokens": 10, "completion_tokens": 2}}`))
	}))
	defer srv.Close()

	c := New(srv.URL, "good", nil)
	c.Model = "m"
	text, u, err := c.Chat(context.Background(), []Message{{Role: "user", Content: []Part{Text("hi"), JPEG("aGk=")}}}, ChatOpts{JSON: true})
	if err != nil || text != `{"ok": true}` || u.PromptTokens != 10 || !sawFormat || !sawPlain {
		t.Fatalf("fallback: %q %+v %v", text, u, err)
	}

	c.Key = "bad"
	_, _, err = c.Chat(context.Background(), []Message{{Role: "user", Content: "hi"}}, ChatOpts{})
	var e *Error
	if !errorsAs(err, &e) || e.Temporary || !strings.Contains(e.Message, "不认这个 Key") {
		t.Fatalf("bad key: %v", err)
	}
	if _, err := c.Check(context.Background()); err == nil {
		t.Fatal("check passed with a bad key")
	}
}

func errorsAs(err error, e **Error) bool {
	x, ok := err.(*Error)
	if ok {
		*e = x
	}
	return ok
}
