package admin_test

import (
	"bytes"
	"context"
	"io"
	"log/slog"
	"mime/multipart"
	"net/http"
	"net/http/cookiejar"
	"net/http/httptest"
	"strconv"
	"strings"
	"testing"

	"aicut/server/internal/admin"
	"aicut/server/internal/billing"
	"aicut/server/internal/dbtest"
	"aicut/server/internal/releases"
)

func TestAdminReleases(t *testing.T) {
	pool := dbtest.New(t)
	ctx := context.Background()
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	rel := &releases.Store{DB: pool, Dir: t.TempDir()}
	a := &admin.Admin{DB: pool, Bill: billing.New(pool), Log: log, Releases: rel}
	srv := httptest.NewServer(a.Handler())
	defer srv.Close()
	if err := admin.CreateAdmin(ctx, pool, "boss", "correct-horse-battery"); err != nil {
		t.Fatal(err)
	}
	jar, _ := cookiejar.New(nil)
	c := &client{t: t, base: srv.URL, http: &http.Client{Jar: jar}}
	var me struct{ Username, CSRF string }
	c.json("POST", "/admin/api/login", map[string]string{"username": "boss", "password": "correct-horse-battery"}, &me)
	c.csrf = me.CSRF

	var page struct {
		Releases []struct {
			ID       int64
			Version  string
			Channel  string
			Download string
		}
		TokenSet     bool   `json:"token_set"`
		LatestStable string `json:"latest_stable"`
	}
	c.json("GET", "/admin/api/releases", nil, &page)
	if page.TokenSet || len(page.Releases) != 0 {
		t.Fatalf("fresh page: %+v", page)
	}
	var tok struct{ Token string }
	c.json("POST", "/admin/api/releases/token", nil, &tok)
	if !strings.HasPrefix(tok.Token, "rk_") || !rel.CheckToken(ctx, tok.Token) {
		t.Fatalf("token %q", tok.Token)
	}

	// upload by hand straight to 正式版 (needs the CSRF header like any change)
	var buf bytes.Buffer
	mw := multipart.NewWriter(&buf)
	mw.WriteField("version", "0.12.7")
	mw.WriteField("channel", "stable")
	mw.WriteField("notes", "手动上传")
	fw, _ := mw.CreateFormFile("file", "AICut-Setup-0.12.7.exe")
	fw.Write([]byte("MZ fake installer"))
	mw.Close()
	body := buf.Bytes()
	post := func(csrf string) (int, string) {
		req, _ := http.NewRequest("POST", srv.URL+"/admin/api/releases", bytes.NewReader(body))
		req.Header.Set("Content-Type", mw.FormDataContentType())
		if csrf != "" {
			req.Header.Set("X-CSRF-Token", csrf)
		}
		resp, err := c.http.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		defer resp.Body.Close()
		b, _ := io.ReadAll(resp.Body)
		return resp.StatusCode, string(b)
	}
	if st, _ := post(""); st != http.StatusForbidden {
		t.Fatalf("upload without csrf: %d", st)
	}
	if st, b := post(me.CSRF); st != 200 || !strings.Contains(b, `"channel":"stable"`) {
		t.Fatalf("upload: %d %s", st, b)
	}
	c.json("GET", "/admin/api/releases", nil, &page)
	if !page.TokenSet || len(page.Releases) != 1 || page.LatestStable != "/v1/app/download/windows-x64/0.12.7/AICut-Setup-0.12.7.exe" {
		t.Fatalf("page: %+v", page)
	}
	id := strconv.FormatInt(page.Releases[0].ID, 10)
	if b := c.json("PUT", "/admin/api/releases/"+id, map[string]any{"withdrawn": true}, nil); !strings.Contains(b, `"withdrawn":true`) {
		t.Fatalf("withdraw: %s", b)
	}
	if st, b := c.do("PUT", "/admin/api/releases/"+id, map[string]any{"channel": "nightly"}); st != 400 {
		t.Fatalf("bad channel: %d %s", st, b)
	}
	c.json("DELETE", "/admin/api/releases/"+id, nil, nil)
	c.json("GET", "/admin/api/releases", nil, &page)
	if len(page.Releases) != 0 {
		t.Fatalf("not deleted: %+v", page)
	}
	// every change is in the log
	var logs struct {
		Logs []struct{ Action string }
	}
	c.json("GET", "/admin/api/logs", nil, &logs)
	seen := map[string]bool{}
	for _, l := range logs.Logs {
		seen[l.Action] = true
	}
	for _, want := range []string{"新建上传密钥", "上传版本", "修改版本", "删除版本"} {
		if !seen[want] {
			t.Fatalf("log has no %q: %+v", want, logs)
		}
	}
}
