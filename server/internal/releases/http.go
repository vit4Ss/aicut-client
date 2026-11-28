package releases

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"mime"
	"net/http"
	"net/url"
	"os"
	"strings"
	"time"
)

// Handler serves the public updater endpoints and the CI upload:
//
//	GET  /v1/app/update?os=windows-x64&channel=beta&version=0.12.3   what to install next
//	GET  /v1/app/download/{os}/{version}/{file}                       the installer (resumable)
//	POST /v1/app/releases   (Authorization: Bearer <upload token>)    multipart: version, channel, os, commit, notes, file
//	GET  /download[?channel=beta]                                     a page with the newest installer, for a first install
//	GET  /download/latest[?channel=beta]                              redirect straight to the newest installer (scripts)
func (s *Store) Handler() http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /v1/app/update", s.update)
	mux.HandleFunc("GET /v1/app/download/{os}/{version}/{file}", s.download)
	mux.HandleFunc("POST /v1/app/releases", s.upload)
	mux.HandleFunc("GET /download", s.downloadPage)
	mux.HandleFunc("GET /download/latest", s.downloadLatest)
	mux.HandleFunc("/v1/app/", func(w http.ResponseWriter, r *http.Request) {
		writeErr(w, http.StatusNotFound, "not_found", r.URL.Path)
	})
	return mux
}

type errBody struct {
	Code    string `json:"code"`
	Message string `json:"message"`
}

func writeJSON(w http.ResponseWriter, status int, v any) {
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.WriteHeader(status)
	enc := json.NewEncoder(w)
	enc.SetEscapeHTML(false)
	enc.Encode(v)
}

func writeErr(w http.ResponseWriter, status int, code, msg string) {
	writeJSON(w, status, map[string]errBody{"error": {Code: code, Message: msg}})
}

func (s *Store) internal(w http.ResponseWriter, err error) {
	if s.Log != nil {
		s.Log.Error("releases", "err", err)
	}
	writeErr(w, http.StatusInternalServerError, "internal", "服务器出错了，请稍后再试")
}

// Offer is one installer as a client sees it.
type Offer struct {
	Version     string    `json:"version"`
	Channel     string    `json:"channel"`
	Size        int64     `json:"size"`
	SHA256      string    `json:"sha256"`
	Notes       string    `json:"notes"`
	URL         string    `json:"url"`
	PublishedAt time.Time `json:"published_at"`
}

// DownloadPath is the server path of a release's file.
func DownloadPath(r Release) string {
	return "/v1/app/download/" + url.PathEscape(r.OS) + "/" + url.PathEscape(r.Version) + "/" + url.PathEscape(r.File)
}

func (s *Store) offer(r Release) Offer {
	return Offer{Version: r.Version, Channel: r.Channel, Size: r.Size, SHA256: r.SHA256, Notes: r.Notes,
		URL: s.PublicURL + DownloadPath(r), PublishedAt: r.PublishedAt}
}

func query(r *http.Request) (osName, channel string) {
	q := r.URL.Query()
	osName = q.Get("os")
	if osName == "" {
		osName = DefaultOS
	}
	channel = q.Get("channel")
	if channel != Beta {
		channel = Stable
	}
	return
}

func (s *Store) update(w http.ResponseWriter, r *http.Request) {
	osName, channel := query(r)
	cur, okCur := ParseVersion(r.URL.Query().Get("version"))
	latest, err := s.Latest(r.Context(), osName, channel)
	if err != nil {
		s.internal(w, err)
		return
	}
	out := map[string]any{"update": false, "latest": nil}
	if latest != nil {
		lv, _ := ParseVersion(latest.Version)
		out["latest"] = s.offer(*latest)
		// a client that doesn't say its version (or says something odd) is offered the newest build
		out["update"] = !okCur || cur.Less(lv)
	}
	w.Header().Set("Cache-Control", "no-store")
	writeJSON(w, http.StatusOK, out)
}

func (s *Store) download(w http.ResponseWriter, r *http.Request) {
	rel, err := s.ByVersion(r.Context(), r.PathValue("os"), r.PathValue("version"))
	if err != nil {
		s.internal(w, err)
		return
	}
	if rel == nil || rel.File != r.PathValue("file") {
		writeErr(w, http.StatusNotFound, "not_found", "没有这个版本")
		return
	}
	f, err := os.Open(s.Path(*rel))
	if err != nil {
		s.internal(w, fmt.Errorf("release %s: %w", rel.Version, err))
		return
	}
	defer f.Close()
	st, err := f.Stat()
	if err != nil {
		s.internal(w, err)
		return
	}
	// a slow line may need longer than the server's usual 5 minutes; the client resumes with Range anyway
	http.NewResponseController(w).SetWriteDeadline(time.Now().Add(3 * time.Hour))
	h := w.Header()
	h.Set("Content-Type", "application/octet-stream")
	h.Set("Content-Disposition", mime.FormatMediaType("attachment", map[string]string{"filename": rel.File}))
	h.Set("Cache-Control", "public, max-age=31536000, immutable")
	h.Set("X-Content-SHA256", rel.SHA256)
	http.ServeContent(w, r, rel.File, st.ModTime(), f)
}

func (s *Store) downloadLatest(w http.ResponseWriter, r *http.Request) {
	osName, channel := query(r)
	latest, err := s.Latest(r.Context(), osName, channel)
	if err != nil {
		s.internal(w, err)
		return
	}
	if latest == nil {
		w.Header().Set("Content-Type", "text/plain; charset=utf-8")
		w.WriteHeader(http.StatusNotFound)
		io.WriteString(w, "还没有可以下载的版本\n")
		return
	}
	w.Header().Set("Cache-Control", "no-store")
	http.Redirect(w, r, DownloadPath(*latest), http.StatusFound)
}

func (s *Store) upload(w http.ResponseWriter, r *http.Request) {
	tok, _ := strings.CutPrefix(r.Header.Get("Authorization"), "Bearer ")
	if !s.CheckToken(r.Context(), strings.TrimSpace(tok)) {
		writeErr(w, http.StatusUnauthorized, "unauthorized", "上传密钥不对")
		return
	}
	rel, err := s.ReadUpload(r.Context(), w, r, "")
	var br *BadRequest
	switch {
	case errors.As(err, &br):
		writeErr(w, http.StatusBadRequest, "bad_request", br.Msg)
		return
	case err != nil:
		s.internal(w, err)
		return
	}
	if s.Log != nil {
		s.Log.Info("release uploaded", "version", rel.Version, "os", rel.OS, "channel", rel.Channel, "size", rel.Size)
	}
	writeJSON(w, http.StatusOK, rel)
}

// ReadUpload reads a multipart upload (fields version, channel, os, commit, notes, then the part "file")
// and saves it. channel, when not empty, overrides the form's.
func (s *Store) ReadUpload(ctx context.Context, w http.ResponseWriter, r *http.Request, channel string) (Release, error) {
	http.NewResponseController(w).SetReadDeadline(time.Now().Add(2 * time.Hour))
	r.Body = http.MaxBytesReader(w, r.Body, MaxUpload+1<<20)
	mr, err := r.MultipartReader()
	if err != nil {
		return Release{}, bad("要用 multipart/form-data 上传")
	}
	var m Meta
	for {
		p, err := mr.NextPart()
		if errors.Is(err, io.EOF) {
			return Release{}, bad("没有收到文件（字段 file）")
		}
		if err != nil {
			return Release{}, bad("上传中断了：%v", err)
		}
		if p.FormName() == "file" {
			if channel != "" {
				m.Channel = channel
			}
			rel, err := s.Save(ctx, m, p.FileName(), p)
			p.Close()
			return rel, err
		}
		b, err := io.ReadAll(io.LimitReader(p, 16<<10))
		p.Close()
		if err != nil {
			return Release{}, bad("上传中断了：%v", err)
		}
		v := strings.TrimSpace(string(b))
		switch p.FormName() {
		case "version":
			m.Version = v
		case "channel":
			m.Channel = v
		case "os":
			m.OS = v
		case "commit":
			m.Commit = v
		case "notes":
			m.Notes = v
		}
	}
}
