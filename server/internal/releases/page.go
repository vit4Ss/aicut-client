package releases

import (
	"html/template"
	"net/http"
	"strconv"
	"strings"
	"time"
)

// The first-install page at /download. A page rather than a redirect to the installer: a browser tab that was
// sent straight to the file shows an error once the download manager takes over, and its error page keeps
// reloading — which started the download again and again. Here nothing downloads until the button is pressed.
var pageTmpl = template.Must(template.New("download").Parse(`<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="robots" content="noindex">
<title>下载 AICut</title>
<style>
:root { color-scheme: light dark; --bg: #f5f6f8; --card: #fff; --text: #1d2129; --muted: #6b7280; --line: #e5e7eb; --accent: #3b6cf6; }
@media (prefers-color-scheme: dark) { :root { --bg: #111317; --card: #1a1d23; --text: #e8eaed; --muted: #9aa0a6; --line: #2b2f36; } }
* { box-sizing: border-box; }
body { margin: 0; background: var(--bg); color: var(--text); font: 15px/1.6 -apple-system, "Segoe UI", "Microsoft YaHei", "PingFang SC", sans-serif; }
main { max-width: 640px; margin: 48px auto; padding: 0 16px; }
.card { background: var(--card); border: 1px solid var(--line); border-radius: 14px; padding: 28px; }
h1 { margin: 0 0 4px; font-size: 24px; }
.meta { color: var(--muted); font-size: 14px; }
.btn { display: inline-block; margin: 22px 0 8px; padding: 12px 26px; border-radius: 10px; background: var(--accent); color: #fff; text-decoration: none; font-weight: 600; }
.btn:hover { filter: brightness(1.08); }
h2 { font-size: 15px; margin: 24px 0 8px; }
ol, ul { margin: 0; padding-left: 20px; }
li { margin: 4px 0; }
.notes { white-space: pre-wrap; color: var(--muted); font-size: 14px; background: var(--bg); border-radius: 8px; padding: 10px 12px; }
.other { margin-top: 18px; font-size: 14px; }
a { color: var(--accent); }
</style>
</head>
<body>
<main>
<div class="card">
{{if .Has}}
<h1>AICut {{.Version}}</h1>
<div class="meta">{{.Channel}} · Windows 10 / 11（64 位）· {{.SizeMB}} MB · {{.Date}} 发布</div>
<a class="btn" href="{{.URL}}" download>下载安装包</a>
<h2>安装</h2>
<ol>
<li>浏览器问怎么处理这个文件时，选「保存」或「保留」（安装包还没有代码签名，下载的人也少，所以会多问一句）。</li>
<li>打开下载的安装包；Windows 提示「已保护你的电脑」时点「更多信息」→「仍要运行」。</li>
<li>不需要管理员权限，装好后开始菜单里有 AICut。</li>
</ol>
<h2>以后的更新</h2>
<ul>
<li>AICut 会自己检查新版本、在后台下载，右上角出现「新版本 · 重启安装」时点一下就行，不用再来这个页面。</li>
<li>想每次构建都收到，在「设置 · 关于」里把「更新通道」改成「内测版」。</li>
</ul>
{{if .Notes}}<h2>这一版的说明</h2>
<div class="notes">{{.Notes}}</div>{{end}}
{{else}}
<h1>还没有可以下载的{{.Channel}}</h1>
<p class="meta">新版本发布后这里会出现下载按钮。</p>
{{end}}
<div class="other"><a href="{{.OtherHref}}">{{.OtherLabel}}</a></div>
</div>
</main>
</body>
</html>
`))

type pageData struct {
	Has                   bool
	Version, Channel      string
	SizeMB, Date          string
	URL, Notes            string
	OtherHref, OtherLabel string
}

func channelName(c string) string {
	if c == Beta {
		return "内测版"
	}
	return "正式版"
}

func (s *Store) downloadPage(w http.ResponseWriter, r *http.Request) {
	osName, channel := query(r)
	latest, err := s.Latest(r.Context(), osName, channel)
	if err != nil {
		s.internal(w, err)
		return
	}
	d := pageData{Channel: channelName(channel), OtherHref: "/download?channel=beta", OtherLabel: "下载内测版（每次构建都更新，新功能先到）"}
	if channel == Beta {
		d.OtherHref, d.OtherLabel = "/download", "下载正式版"
	}
	status := http.StatusOK
	if latest == nil {
		status = http.StatusNotFound
	} else {
		d.Has = true
		d.Version = latest.Version
		d.Channel = channelName(latest.Channel)
		d.SizeMB = formatMB(latest.Size)
		d.Date = latest.PublishedAt.In(time.FixedZone("CST", 8*3600)).Format("2006-01-02 15:04")
		d.URL = DownloadPath(*latest)
		// the first paragraph of the notes; the rest is commit detail
		d.Notes = strings.TrimSpace(strings.SplitN(latest.Notes, "\n\n", 2)[0])
	}
	h := w.Header()
	h.Set("Content-Type", "text/html; charset=utf-8")
	h.Set("Cache-Control", "no-store")
	h.Set("X-Content-Type-Options", "nosniff")
	h.Set("Content-Security-Policy", "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'")
	w.WriteHeader(status)
	pageTmpl.Execute(w, d)
}

func formatMB(n int64) string {
	return strconv.FormatFloat(float64(n)/(1<<20), 'f', 1, 64)
}
