package admin

import (
	"errors"
	"net/http"
	"strconv"

	"aicut/server/internal/releases"
)

type releaseView struct {
	releases.Release
	// Download is the path of the file on this server.
	Download string `json:"download"`
}

type releasesPage struct {
	Releases []releaseView `json:"releases"`
	TokenSet bool          `json:"token_set"`
	// Latest is the newest download link for each channel ("" = none yet).
	LatestStable string `json:"latest_stable"`
	LatestBeta   string `json:"latest_beta"`
}

func (a *Admin) releasesReady(w http.ResponseWriter) bool {
	if a.Releases == nil {
		bad(w, "这台服务器没有配置版本发布")
		return false
	}
	return true
}

func (a *Admin) releaseErr(w http.ResponseWriter, err error) {
	var br *releases.BadRequest
	if errors.As(err, &br) {
		bad(w, br.Msg)
		return
	}
	a.fail(w, err)
}

func (a *Admin) releaseList(w http.ResponseWriter, r *http.Request, s session) {
	if !a.releasesReady(w) {
		return
	}
	list, err := a.Releases.List(r.Context())
	if err != nil {
		a.fail(w, err)
		return
	}
	page := releasesPage{Releases: []releaseView{}, TokenSet: a.Releases.TokenSet(r.Context())}
	for _, rel := range list {
		page.Releases = append(page.Releases, releaseView{rel, releases.DownloadPath(rel)})
	}
	for ch, dst := range map[string]*string{releases.Stable: &page.LatestStable, releases.Beta: &page.LatestBeta} {
		if l, err := a.Releases.Latest(r.Context(), releases.DefaultOS, ch); err == nil && l != nil {
			*dst = releases.DownloadPath(*l)
		}
	}
	ok(w, page)
}

// releaseUpload: an installer uploaded by hand from the console (multipart, same fields as the CI upload).
func (a *Admin) releaseUpload(w http.ResponseWriter, r *http.Request, s session) {
	if !a.releasesReady(w) {
		return
	}
	rel, err := a.Releases.ReadUpload(r.Context(), w, r, "")
	if err != nil {
		a.releaseErr(w, err)
		return
	}
	a.audit(r.Context(), s.AdminID, "上传版本", rel.Version, map[string]any{"channel": rel.Channel, "size": rel.Size, "sha256": rel.SHA256})
	ok(w, releaseView{rel, releases.DownloadPath(rel)})
}

func (a *Admin) releaseID(w http.ResponseWriter, r *http.Request) (int64, bool) {
	id, err := strconv.ParseInt(r.PathValue("id"), 10, 64)
	if err != nil || id <= 0 {
		bad(w, "没有这个版本")
		return 0, false
	}
	return id, true
}

func (a *Admin) releaseSave(w http.ResponseWriter, r *http.Request, s session) {
	if !a.releasesReady(w) {
		return
	}
	id, found := a.releaseID(w, r)
	if !found {
		return
	}
	var c releases.Change
	if !readJSON(w, r, &c) {
		return
	}
	rel, err := a.Releases.Update(r.Context(), id, c)
	if err != nil {
		a.releaseErr(w, err)
		return
	}
	a.audit(r.Context(), s.AdminID, "修改版本", rel.Version, c)
	ok(w, releaseView{rel, releases.DownloadPath(rel)})
}

func (a *Admin) releaseDelete(w http.ResponseWriter, r *http.Request, s session) {
	if !a.releasesReady(w) {
		return
	}
	id, found := a.releaseID(w, r)
	if !found {
		return
	}
	if err := a.Releases.Delete(r.Context(), id); err != nil {
		a.releaseErr(w, err)
		return
	}
	a.audit(r.Context(), s.AdminID, "删除版本", strconv.FormatInt(id, 10), nil)
	ok(w, okMsg{"已删除"})
}

// releaseToken makes a new CI upload token; it is shown once.
func (a *Admin) releaseToken(w http.ResponseWriter, r *http.Request, s session) {
	if !a.releasesReady(w) {
		return
	}
	tok, err := a.Releases.RotateToken(r.Context())
	if err != nil {
		a.fail(w, err)
		return
	}
	a.audit(r.Context(), s.AdminID, "新建上传密钥", "", nil)
	ok(w, map[string]string{"token": tok})
}
