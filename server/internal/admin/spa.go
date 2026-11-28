package admin

import (
	"bytes"
	"embed"
	"io/fs"
	"net/http"
	"path"
	"strings"
	"time"
)

// The Vue app from server/admin-web, built by `npm run build` into dist/app (the Docker build does it).
// dist/.keep keeps the embed valid before the first build.
//
//go:embed all:dist
var distFS embed.FS

var appFS = func() fs.FS {
	f, err := fs.Sub(distFS, "dist/app")
	if err != nil {
		panic(err)
	}
	return f
}()

const notBuilt = `<!doctype html><meta charset="utf-8"><title>AICut 管理后台</title>
<p style="font:15px system-ui;margin:60px auto;max-width:560px">管理后台的前端还没有构建。在 <code>server/admin-web</code> 里运行
<code>npm ci &amp;&amp; npm run build</code>，再重新编译服务端。（用 Docker 部署时会自动构建。）</p>`

// spaHandler serves the built files; any other path under /admin/ gets index.html (the app's router takes over).
func spaHandler() http.Handler {
	index, err := fs.ReadFile(appFS, "index.html")
	built := err == nil
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if !built {
			w.Header().Set("Content-Type", "text/html; charset=utf-8")
			w.WriteHeader(http.StatusServiceUnavailable)
			w.Write([]byte(notBuilt))
			return
		}
		name := strings.TrimPrefix(path.Clean(r.URL.Path), "/admin/")
		if name != "" && name != "index.html" && !strings.HasPrefix(name, "api/") {
			if st, err := fs.Stat(appFS, name); err == nil && !st.IsDir() {
				if strings.HasPrefix(name, "assets/") { // file names carry a content hash
					w.Header().Set("Cache-Control", "public, max-age=31536000, immutable")
				} else {
					w.Header().Set("Cache-Control", "no-cache")
				}
				http.ServeFileFS(w, r, appFS, name)
				return
			}
			if path.Ext(name) != "" { // a missing file, not an app route
				http.NotFound(w, r)
				return
			}
		}
		w.Header().Set("Content-Type", "text/html; charset=utf-8")
		http.ServeContent(w, r, "index.html", time.Time{}, bytes.NewReader(index))
	})
}
