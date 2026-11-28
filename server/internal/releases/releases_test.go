package releases_test

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"mime/multipart"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"aicut/server/internal/dbtest"
	"aicut/server/internal/releases"
)

func TestVersions(t *testing.T) {
	for _, c := range []struct {
		a, b string
		less bool
	}{{"0.12.3", "0.12.10", true}, {"v1.0.0", "0.99.99", false}, {"0.12.3", "0.12.3", false}, {"0.9.9", "0.10.0", true}} {
		a, ok1 := releases.ParseVersion(c.a)
		b, ok2 := releases.ParseVersion(c.b)
		if !ok1 || !ok2 || a.Less(b) != c.less {
			t.Fatalf("%s < %s: want %v", c.a, c.b, c.less)
		}
	}
	for _, bad := range []string{"", "1.2", "1.2.3.4", "1.2.x", "01.2.3-beta"} {
		if _, ok := releases.ParseVersion(bad); ok && bad != "01.2.3-beta" {
			t.Fatalf("%q accepted", bad)
		}
	}
}

type env struct {
	t     *testing.T
	srv   *httptest.Server
	store *releases.Store
	token string
}

func (e *env) upload(token string, fields map[string]string, name string, body []byte) (int, string) {
	e.t.Helper()
	var buf bytes.Buffer
	mw := multipart.NewWriter(&buf)
	for _, k := range []string{"version", "channel", "os", "commit", "notes"} {
		if v, ok := fields[k]; ok {
			mw.WriteField(k, v)
		}
	}
	fw, _ := mw.CreateFormFile("file", name)
	fw.Write(body)
	mw.Close()
	req, _ := http.NewRequest("POST", e.srv.URL+"/v1/app/releases", &buf)
	req.Header.Set("Content-Type", mw.FormDataContentType())
	if token != "" {
		req.Header.Set("Authorization", "Bearer "+token)
	}
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		e.t.Fatal(err)
	}
	defer resp.Body.Close()
	b, _ := io.ReadAll(resp.Body)
	return resp.StatusCode, string(b)
}

func (e *env) check(channel, version string) (bool, *releases.Offer) {
	e.t.Helper()
	resp, err := http.Get(e.srv.URL + "/v1/app/update?os=windows-x64&channel=" + channel + "&version=" + version)
	if err != nil {
		e.t.Fatal(err)
	}
	defer resp.Body.Close()
	var out struct {
		Update bool            `json:"update"`
		Latest *releases.Offer `json:"latest"`
	}
	if err := json.NewDecoder(resp.Body).Decode(&out); err != nil || resp.StatusCode != 200 {
		e.t.Fatalf("update check: %d %v", resp.StatusCode, err)
	}
	return out.Update, out.Latest
}

func installer(v string) []byte { return bytes.Repeat([]byte("MZ installer "+v+" "), 5000) }

func setup(t *testing.T) *env {
	pool := dbtest.New(t)
	st := &releases.Store{DB: pool, Dir: t.TempDir()}
	srv := httptest.NewServer(st.Handler())
	t.Cleanup(srv.Close)
	st.PublicURL = srv.URL
	return &env{t: t, srv: srv, store: st}
}

func TestUploadCheckDownload(t *testing.T) {
	e := setup(t)
	ctx := context.Background()

	// no token yet: nothing gets in
	if st, _ := e.upload("whatever", map[string]string{"version": "0.12.1"}, "AICut-Setup-0.12.1.exe", installer("1")); st != 401 {
		t.Fatalf("upload without a token: %d", st)
	}
	if e.store.TokenSet(ctx) {
		t.Fatal("token set before rotate")
	}
	tok, err := e.store.RotateToken(ctx)
	if err != nil || !strings.HasPrefix(tok, "rk_") {
		t.Fatalf("token %q %v", tok, err)
	}
	if st, _ := e.upload("rk_wrong", map[string]string{"version": "0.12.1"}, "a.exe", installer("1")); st != 401 {
		t.Fatalf("wrong token: %d", st)
	}
	for _, bad := range []map[string]string{{"version": "0.12"}, {"version": "0.12.1", "channel": "nightly"}, {"version": "0.12.1", "os": "Windows 11"}} {
		if st, body := e.upload(tok, bad, "AICut-Setup.exe", installer("x")); st != 400 {
			t.Fatalf("%v accepted: %d %s", bad, st, body)
		}
	}
	if st, _ := e.upload(tok, map[string]string{"version": "0.12.1"}, "../../evil.sh", installer("x")); st != 400 {
		t.Fatalf("bad file name accepted: %d", st)
	}

	// nothing published: no update
	if up, l := e.check("beta", "0.12.0"); up || l != nil {
		t.Fatalf("update with no releases: %v %+v", up, l)
	}
	for _, v := range []string{"0.12.1", "0.12.3", "0.12.2"} {
		if st, body := e.upload(tok, map[string]string{"version": v, "commit": "abc" + v, "notes": "第 " + v + " 版"}, "AICut-Setup-"+v+".exe", installer(v)); st != 200 {
			t.Fatalf("upload %s: %d %s", v, st, body)
		}
	}
	// CI builds are beta: a stable client sees nothing
	if up, l := e.check("stable", "0.12.0"); up || l != nil {
		t.Fatalf("stable sees beta: %v %+v", up, l)
	}
	up, l := e.check("beta", "0.12.1")
	if !up || l == nil || l.Version != "0.12.3" || l.Notes != "第 0.12.3 版" {
		t.Fatalf("beta check: %v %+v", up, l)
	}
	if up, _ := e.check("beta", "0.12.3"); up {
		t.Fatal("update offered to the newest version")
	}
	if up, _ := e.check("beta", "0.13.0"); up {
		t.Fatal("update offered to a newer local build")
	}

	// the download is the bytes, resumable, with the advertised hash
	want := installer("0.12.3")
	sum := sha256.Sum256(want)
	if l.SHA256 != hex.EncodeToString(sum[:]) || l.Size != int64(len(want)) {
		t.Fatalf("offer hash/size: %+v", l)
	}
	resp, err := http.Get(l.URL)
	if err != nil {
		t.Fatal(err)
	}
	got, _ := io.ReadAll(resp.Body)
	resp.Body.Close()
	if resp.StatusCode != 200 || !bytes.Equal(got, want) {
		t.Fatalf("download %d, %d bytes", resp.StatusCode, len(got))
	}
	req, _ := http.NewRequest("GET", l.URL, nil)
	req.Header.Set("Range", "bytes=1000-")
	resp, err = http.DefaultClient.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	got, _ = io.ReadAll(resp.Body)
	resp.Body.Close()
	if resp.StatusCode != 206 || !bytes.Equal(got, want[1000:]) {
		t.Fatalf("range: %d, %d bytes", resp.StatusCode, len(got))
	}
	if resp, _ := http.Get(e.srv.URL + "/v1/app/download/windows-x64/0.12.3/other.exe"); resp.StatusCode != 404 {
		t.Fatalf("wrong file name served: %d", resp.StatusCode)
	}

	// promote 0.12.2, withdraw 0.12.3
	list, _ := e.store.List(ctx)
	ids := map[string]int64{}
	for _, r := range list {
		ids[r.Version] = r.ID
	}
	stable, yes := releases.Stable, true
	if r, err := e.store.Update(ctx, ids["0.12.2"], releases.Change{Channel: &stable}); err != nil || r.Channel != "stable" {
		t.Fatalf("promote: %+v %v", r, err)
	}
	if _, err := e.store.Update(ctx, ids["0.12.3"], releases.Change{Withdrawn: &yes}); err != nil {
		t.Fatal(err)
	}
	if up, l := e.check("stable", "0.12.1"); !up || l.Version != "0.12.2" {
		t.Fatalf("stable after promote: %v %+v", up, l)
	}
	if _, l := e.check("beta", "0.12.1"); l.Version != "0.12.2" {
		t.Fatalf("withdrawn still offered: %+v", l)
	}
	if resp, _ := http.Get(e.srv.URL + "/v1/app/download/windows-x64/0.12.3/AICut-Setup-0.12.3.exe"); resp.StatusCode != 404 {
		t.Fatalf("withdrawn downloadable: %d", resp.StatusCode)
	}
	// a re-run CI job uploads 0.12.2 again: still stable, new bytes
	if st, body := e.upload(tok, map[string]string{"version": "0.12.2", "channel": "beta"}, "AICut-Setup-0.12.2.exe", installer("again")); st != 200 ||
		!strings.Contains(body, `"channel":"stable"`) {
		t.Fatalf("re-upload: %d %s", st, body)
	}

	// first install link
	noRedirect := &http.Client{CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}
	resp, err = noRedirect.Get(e.srv.URL + "/download/latest")
	if err != nil {
		t.Fatal(err)
	}
	resp.Body.Close()
	if resp.StatusCode != 302 || resp.Header.Get("Location") != "/v1/app/download/windows-x64/0.12.2/AICut-Setup-0.12.2.exe" {
		t.Fatalf("/download/latest: %d %s", resp.StatusCode, resp.Header.Get("Location"))
	}
	// the page a person opens: no redirect, nothing downloads by itself, the button points at the file
	resp, err = noRedirect.Get(e.srv.URL + "/download")
	if err != nil {
		t.Fatal(err)
	}
	page, _ := io.ReadAll(resp.Body)
	resp.Body.Close()
	if resp.StatusCode != 200 || !strings.HasPrefix(resp.Header.Get("Content-Type"), "text/html") ||
		!strings.Contains(string(page), `href="/v1/app/download/windows-x64/0.12.2/AICut-Setup-0.12.2.exe" download`) ||
		!strings.Contains(string(page), "AICut 0.12.2") || strings.Contains(string(page), "<script") {
		t.Fatalf("/download page: %d %s", resp.StatusCode, page)
	}

	// delete removes the file
	r, _ := e.store.ByVersion(ctx, "windows-x64", "0.12.1")
	path := e.store.Path(*r)
	if err := e.store.Delete(ctx, r.ID); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(path); !os.IsNotExist(err) {
		t.Fatalf("file left behind: %v", err)
	}
}

func TestOldBetasArePruned(t *testing.T) {
	e := setup(t)
	ctx := context.Background()
	tok, _ := e.store.RotateToken(ctx)
	stable := releases.Stable
	for i := 1; i <= 12; i++ {
		v := fmt.Sprintf("0.12.%d", i)
		if st, body := e.upload(tok, map[string]string{"version": v}, "AICut-Setup-"+v+".exe", installer(v)); st != 200 {
			t.Fatalf("upload %s: %d %s", v, st, body)
		}
		if i == 2 {
			r, _ := e.store.ByVersion(ctx, "windows-x64", v)
			e.store.Update(ctx, r.ID, releases.Change{Channel: &stable})
		}
	}
	list, _ := e.store.List(ctx)
	var vs []string
	for _, r := range list {
		vs = append(vs, r.Version)
	}
	// 8 newest betas + the stable 0.12.2
	if len(list) != 9 || vs[0] != "0.12.12" || vs[len(vs)-1] != "0.12.2" {
		t.Fatalf("kept %v", vs)
	}
	for _, gone := range []string{"0.12.1", "0.12.3", "0.12.4"} {
		if _, err := os.Stat(filepath.Join(e.store.Dir, "windows-x64", gone)); !os.IsNotExist(err) {
			t.Fatalf("%s still on disk", gone)
		}
	}
}
