package admin

const layoutSrc = `{{define "layout"}}<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>AICut 管理后台</title>
<style>
:root{--bg:#f6f6f5;--panel:#fff;--line:#e2e2df;--text:#1f1f1f;--text2:#4d4d4d;--text3:#666;--accent:#2563eb;--red:#c62828;--green:#2e7d32}
*{box-sizing:border-box}body{margin:0;background:var(--bg);color:var(--text);font:14px/1.6 "Microsoft YaHei","PingFang SC",system-ui,sans-serif}
header{display:flex;align-items:center;gap:20px;padding:0 24px;height:52px;background:#161920;color:#fff}
header b{color:#ff8a47;font-size:16px}header a{color:#cfd3da;text-decoration:none}header a.on{color:#fff;font-weight:600}
header .sp{flex:1}header form{margin:0}header button{background:none;border:0;color:#cfd3da;cursor:pointer;font:inherit}
main{max-width:1280px;margin:0 auto;padding:24px}h1{font-size:20px;margin:0 0 16px}h2{font-size:16px;margin:28px 0 10px}
.card{background:var(--panel);border:1px solid var(--line);border-radius:8px;padding:16px;margin-bottom:16px;overflow-x:auto}
table{border-collapse:collapse;width:100%}th,td{padding:7px 8px;border-bottom:1px solid var(--line);text-align:left;vertical-align:middle;white-space:nowrap}
th{color:var(--text3);font-weight:500;font-size:12px}td.wrap{white-space:normal;max-width:420px;word-break:break-all}
input[type=text],input[type=number],input[type=password],input[type=date],select{font:inherit;padding:5px 8px;border:1px solid var(--line);border-radius:6px;background:#fff}
input.n{width:80px}input.s{width:120px}button,.btn{font:inherit;padding:5px 14px;border-radius:6px;border:1px solid var(--line);background:#fff;cursor:pointer;color:var(--text);text-decoration:none;display:inline-block}
button.primary{background:var(--accent);border-color:var(--accent);color:#fff}button.danger{color:var(--red)}
.msg{background:#eef4ff;border:1px solid #c9dafc;padding:8px 12px;border-radius:6px;margin-bottom:16px}
.note{color:var(--text3);font-size:12px}.neg{color:var(--red)}.pos{color:var(--green)}.row{display:flex;gap:10px;align-items:center;flex-wrap:wrap}
.token{font:15px ui-monospace,Consolas,monospace;background:#fff8e1;border:1px solid #ffe08a;padding:12px;border-radius:6px;word-break:break-all;user-select:all}
.tabs a{margin-right:14px;color:var(--text2)}.tabs a.on{color:var(--accent);font-weight:600}
</style></head><body>
{{if .S.AdminID}}<header><b>AICut 管理后台</b>
<a href="/admin/pricing" {{if eq .Page "pricing"}}class="on"{{end}}>价格</a>
<a href="/admin/users" {{if or (eq .Page "users") (eq .Page "user") (eq .Page "token")}}class="on"{{end}}>用户</a>
<a href="/admin/tasks" {{if eq .Page "tasks"}}class="on"{{end}}>任务</a>
<a href="/admin/costs" {{if eq .Page "costs"}}class="on"{{end}}>成本和收入</a>
<a href="/admin/vendors" {{if eq .Page "vendors"}}class="on"{{end}}>服务商</a>
<a href="/admin/logs" {{if eq .Page "logs"}}class="on"{{end}}>操作日志</a>
<span class="sp"></span><span>{{.S.Username}}</span>
<form method="post" action="/admin/logout"><input type="hidden" name="csrf" value="{{.S.CSRF}}"><button>退出</button></form>
</header>{{end}}
<main>{{if .Msg}}<div class="msg">{{.Msg}}</div>{{end}}{{template "content" .}}</main>
</body></html>{{end}}`

var pageSrc = map[string]string{
	"login": `{{define "content"}}<div class="card" style="max-width:360px;margin:80px auto">
<h1>AICut 管理后台</h1>
<form method="post" action="/admin/login">
<p><input type="text" name="username" placeholder="用户名" autocomplete="username" style="width:100%"></p>
<p><input type="password" name="password" placeholder="密码" autocomplete="current-password" style="width:100%"></p>
<p><button class="primary" style="width:100%">登录</button></p>
</form></div>{{end}}`,

	"pricing": `{{define "content"}}<h1>价格</h1>
<div class="card">
<p class="note">改了马上生效，客户端 5 分钟内刷新；已经提交的任务按提交时的价格算。<br>
「每天免费」是每个用户每天（北京时间）免费的数量。超过以后：单价大于 0 就按单价收费；单价是 0 就不让再用（到明天恢复）。每天免费填 0、单价也是 0 = 一直免费、不限次数。<br>
「按整单位」：比如按分钟收费时，不足 1 分钟按 1 分钟算。「最低收费」：一次只要收费，至少收这么多积分。</p>
<table><tr><th>收费项</th><th>名称</th><th>单位</th><th>单价（积分）</th><th>最低收费</th><th>每天免费</th><th>按整单位</th><th>启用</th><th></th></tr>
{{range .Items}}<tr>
<td class="note">{{.Code}}</td>
<td><input type="text" name="name" value="{{.Name}}" form="f-{{.Code}}" style="width:230px"></td>
<td><input type="text" name="unit" value="{{.Unit}}" form="f-{{.Code}}" class="n"></td>
<td><input type="text" name="price" value="{{.PriceText}}" form="f-{{.Code}}" class="n"></td>
<td><input type="number" name="min_charge" value="{{.MinCharge}}" min="0" form="f-{{.Code}}" class="n"></td>
<td><input type="number" name="free_daily" value="{{.FreeDaily}}" min="0" form="f-{{.Code}}" class="n"></td>
<td><input type="checkbox" name="round_up" value="1" {{if .RoundUp}}checked{{end}} form="f-{{.Code}}"></td>
<td><input type="checkbox" name="enabled" value="1" {{if .Enabled}}checked{{end}} form="f-{{.Code}}"></td>
<td><form id="f-{{.Code}}" method="post" action="/admin/pricing/{{.Code}}"><input type="hidden" name="csrf" value="{{$.S.CSRF}}"><button>保存</button></form></td>
</tr>{{end}}</table></div>

<h2>积分规则</h2>
<div class="card"><form method="post" action="/admin/settings" class="row">
<input type="hidden" name="csrf" value="{{.S.CSRF}}">
<label>1 积分 = <input type="text" name="credit_yuan" value="{{.CreditYuan}}" class="n"> 元</label>
<label>新用户赠送 <input type="number" name="signup_bonus" value="{{.SignupBonus}}" min="0" class="n"> 积分</label>
<label>美元汇率（算成本用） <input type="text" name="usd_cny" value="{{.UsdCny}}" class="n"></label>
<button class="primary">保存</button></form></div>

<h2>修改记录</h2>
<div class="card"><table><tr><th>时间</th><th>收费项</th><th>管理员</th><th>改前</th><th>改后</th></tr>
{{range .Changes}}<tr><td>{{time .CreatedAt}}</td><td>{{.Code}}</td><td>{{.Admin}}</td><td class="wrap note">{{.Before}}</td><td class="wrap">{{.After}}</td></tr>
{{else}}<tr><td colspan="5" class="note">还没有改过</td></tr>{{end}}</table></div>{{end}}`,

	"users": `{{define "content"}}<h1>用户</h1>
<div class="card"><form method="get" action="/admin/users" class="row">
<input type="text" name="q" value="{{.Q}}" placeholder="名称、手机号或 ID"><button>查找</button></form></div>
<h2>新建测试用户</h2>
<div class="card"><form method="post" action="/admin/users" class="row">
<input type="hidden" name="csrf" value="{{.S.CSRF}}">
<input type="text" name="name" placeholder="名称（如店铺名）">
<input type="number" name="credits" placeholder="初始积分（空 = 赠送 {{.SignupBonus}}）" min="0" style="width:230px">
<input type="text" name="note" placeholder="备注">
<button class="primary">新建并生成访问令牌</button></form></div>
<div class="card"><table><tr><th>ID</th><th>名称</th><th>套餐</th><th>积分</th><th>冻结中</th><th>状态</th><th>创建时间</th><th>备注</th></tr>
{{range .Users}}<tr><td>{{.ID}}</td><td><a href="/admin/users/{{.ID}}">{{.Name}}</a></td><td>{{.Plan}}</td><td>{{.Credits}}</td><td>{{.Frozen}}</td>
<td>{{if .Disabled}}<span class="neg">已停用</span>{{else}}正常{{end}}</td><td>{{time .CreatedAt}}</td><td class="wrap note">{{.Note}}</td></tr>
{{else}}<tr><td colspan="8" class="note">没有用户</td></tr>{{end}}</table></div>{{end}}`,

	"token": `{{define "content"}}<h1>访问令牌</h1>
<div class="card"><p>用户「{{.User.Name}}」（ID {{.User.ID}}）的访问令牌：</p>
<p class="token">{{.Token}}</p>
<p class="note">令牌只显示这一次，关掉页面就看不到了。复制后填进 AICut「设置 · AI 与云端 · 访问令牌」。丢了就作废再新建。</p>
<p><a class="btn" href="/admin/users/{{.User.ID}}">回到用户页</a></p></div>{{end}}`,

	"user": `{{define "content"}}<h1>{{.User.Name}} <span class="note">ID {{.User.ID}}</span></h1>
<div class="card row"><span>积分 <b>{{.User.Credits}}</b></span><span>冻结中 {{.User.Frozen}}</span><span>套餐 {{.User.Plan}} {{date .User.PlanExpires}}</span>
<span>{{if .User.Disabled}}<span class="neg">已停用</span>{{else}}正常{{end}}</span><span class="note">创建于 {{time .User.CreatedAt}}</span></div>

<h2>调整积分</h2>
<div class="card"><form method="post" action="/admin/users/{{.User.ID}}/adjust" class="row">
<input type="hidden" name="csrf" value="{{.S.CSRF}}">
<input type="number" name="amount" placeholder="+100 或 -50" class="s">
<input type="text" name="note" placeholder="原因（必填，用户能在积分明细里看到）" style="width:320px">
<button class="primary">调整</button></form></div>

<h2>套餐和状态</h2>
<div class="card row">
<form method="post" action="/admin/users/{{.User.ID}}/plan" class="row"><input type="hidden" name="csrf" value="{{.S.CSRF}}">
<input type="text" name="plan" value="{{.User.Plan}}" class="s"><input type="date" name="expires" value="{{date .User.PlanExpires}}"><button>保存套餐</button></form>
<form method="post" action="/admin/users/{{.User.ID}}/disabled"><input type="hidden" name="csrf" value="{{.S.CSRF}}">
{{if .User.Disabled}}<input type="hidden" name="disabled" value="0"><button>启用账号</button>{{else}}<input type="hidden" name="disabled" value="1"><button class="danger">停用账号</button>{{end}}</form>
</div>

<h2>访问令牌</h2>
<div class="card"><form method="post" action="/admin/users/{{.User.ID}}/token" class="row" style="margin-bottom:10px">
<input type="hidden" name="csrf" value="{{.S.CSRF}}"><input type="text" name="label" placeholder="备注，如：张三的电脑"><button>新建令牌</button></form>
<table><tr><th>ID</th><th>备注</th><th>创建</th><th>最近使用</th><th>状态</th><th></th></tr>
{{range .Tokens}}<tr><td>{{.ID}}</td><td>{{.Label}}</td><td>{{time .CreatedAt}}</td><td>{{time .LastUsedAt}}</td>
<td>{{if .RevokedAt}}<span class="note">已作废</span>{{else}}有效{{end}}</td>
<td>{{if not .RevokedAt}}<form method="post" action="/admin/users/{{$.User.ID}}/tokens/{{.ID}}/revoke"><input type="hidden" name="csrf" value="{{$.S.CSRF}}"><button class="danger">作废</button></form>{{end}}</td></tr>
{{else}}<tr><td colspan="6" class="note">没有令牌</td></tr>{{end}}</table></div>

<h2>积分明细（最近 100 笔）</h2>
<div class="card"><table><tr><th>时间</th><th>类型</th><th>积分</th><th>余额</th><th>收费项</th><th>数量</th><th>任务</th><th>说明</th></tr>
{{range .Ledger}}<tr><td>{{time .CreatedAt}}</td><td>{{kind .Kind}}</td><td class="{{if lt .Amount 0}}neg{{else}}pos{{end}}">{{.Amount}}</td><td>{{.BalanceAfter}}</td>
<td>{{.Item}}</td><td>{{if .Quantity}}{{.Quantity}}{{end}}</td><td class="note">{{.TaskID}}</td><td class="wrap">{{.Note}}</td></tr>
{{else}}<tr><td colspan="8" class="note">没有记录</td></tr>{{end}}</table></div>{{end}}`,

	"tasks": `{{define "content"}}<h1>任务</h1>
<div class="card tabs"><a href="/admin/tasks" {{if eq .Status ""}}class="on"{{end}}>全部</a>
<a href="/admin/tasks?status=queued" {{if eq .Status "queued"}}class="on"{{end}}>排队中</a>
<a href="/admin/tasks?status=running" {{if eq .Status "running"}}class="on"{{end}}>进行中</a>
<a href="/admin/tasks?status=failed" {{if eq .Status "failed"}}class="on"{{end}}>失败</a>
<a href="/admin/tasks?status=succeeded" {{if eq .Status "succeeded"}}class="on"{{end}}>完成</a>
<a href="/admin/tasks?status=canceled" {{if eq .Status "canceled"}}class="on"{{end}}>已取消</a></div>
<div class="card"><table><tr><th>任务</th><th>用户</th><th>类型</th><th>状态</th><th>进度</th><th>冻结</th><th>实扣</th><th>次数</th><th>原因</th><th>提交</th><th>更新</th><th></th></tr>
{{range .Tasks}}<tr><td class="note">{{.ID}}</td><td><a href="/admin/users/{{.UserID}}">{{.UserID}}</a></td><td>{{.Kind}}</td><td>{{status .Status}}</td><td>{{pct .Progress}}</td>
<td>{{.CreditsFrozen}}</td><td>{{.CreditsUsed}}</td><td>{{.Attempts}}</td><td class="wrap">{{.Error}}</td><td>{{time .CreatedAt}}</td><td>{{time .UpdatedAt}}</td>
<td>{{if or (eq .Status "queued") (eq .Status "running")}}<form method="post" action="/admin/tasks/{{.ID}}/cancel"><input type="hidden" name="csrf" value="{{$.S.CSRF}}"><button class="danger">取消并退积分</button></form>{{end}}</td></tr>
{{else}}<tr><td colspan="12" class="note">没有任务</td></tr>{{end}}</table></div>{{end}}`,

	"costs": `{{define "content"}}<h1>成本和收入（最近 14 天）</h1>
<div class="card row"><span>服务商：</span>{{range .Vendors}}<span>{{.Title}} {{if .Ready}}<span class="pos">可用</span>{{else}}<span class="neg">{{.Status}}</span>{{end}}</span>{{end}}
<a href="/admin/vendors">去设置</a></div>
<p class="note">收入按 1 积分 = {{.Yuan}} 元折算；成本按 1 美元 = {{.Rate}} 元折算。TikHub 等单次成本是估算值，以服务商账单为准。</p>
<h2>每天汇总</h2>
<div class="card"><table><tr><th>日期</th><th>服务商成本（元）</th><th>积分收入（元）</th><th>毛利（元）</th></tr>
{{range .Days}}<tr><td>{{.Day}}</td><td>{{money .CostYuan}}</td><td>{{money .IncomeYuan}}</td><td class="{{if lt .Margin 0.0}}neg{{else}}pos{{end}}">{{money .Margin}}</td></tr>
{{else}}<tr><td colspan="4" class="note">没有数据</td></tr>{{end}}</table></div>
<h2>积分消耗</h2>
<div class="card"><table><tr><th>日期</th><th>收费项</th><th>积分</th><th>折合（元）</th></tr>
{{range .Usage}}<tr><td>{{.Day}}</td><td>{{if .Name}}{{.Name}}{{else}}{{.Item}}{{end}}</td><td>{{.Credits}}</td><td>{{money .Yuan}}</td></tr>
{{else}}<tr><td colspan="4" class="note">没有数据</td></tr>{{end}}</table></div>
<h2>服务商调用</h2>
<div class="card"><table><tr><th>日期</th><th>服务商</th><th>接口</th><th>次数</th><th>成功</th><th>成本（美元）</th></tr>
{{range .Costs}}<tr><td>{{.Day}}</td><td>{{.Provider}}</td><td class="note">{{.Endpoint}}</td><td>{{.Calls}}</td><td>{{.OK}}</td><td>{{usd .CostUSD}}</td></tr>
{{else}}<tr><td colspan="6" class="note">没有数据</td></tr>{{end}}</table></div>{{end}}`,

	"logs": `{{define "content"}}<h1>操作日志</h1>
<div class="card"><table><tr><th>时间</th><th>管理员</th><th>操作</th><th>对象</th><th>内容</th></tr>
{{range .Logs}}<tr><td>{{time .CreatedAt}}</td><td>{{.Admin}}</td><td>{{.Action}}</td><td>{{.Target}}</td><td class="wrap note">{{.Detail}}</td></tr>
{{else}}<tr><td colspan="5" class="note">没有记录</td></tr>{{end}}</table></div>{{end}}`,
	"vendors": `{{define "content"}}<h1>服务商</h1>
{{if not .HasBox}}<div class="msg" style="background:#fdecea;border-color:#f5c2c0">服务器没有设置主密钥 AICUT_SECRET_KEY，Key 存不进去，也用不了。在服务器的 .env 里加一行 AICUT_SECRET_KEY=（用 openssl rand -base64 32 生成），重启后再来填。</div>{{end}}
<div class="card">
<p class="note">Key 加密后存在数据库里（AES-256-GCM），解密用的主密钥只在服务器的 .env 里：数据库或备份泄露，Key 也不会泄露。<br>
这里只能填、不能看：保存后只显示最后 4 位。改了马上生效，不用重启。接口地址留空就用默认地址。每次修改都记在操作日志里（不记 Key）。</p>
<table><tr><th>服务商</th><th>用途</th><th>状态</th><th>接口地址</th><th>Key</th><th>启用</th><th></th></tr>
{{range .Vendors}}<tr>
<td><b>{{.Title}}</b></td><td class="wrap">{{.Use}}</td>
<td>{{if .Ready}}<span class="pos">可用</span>{{else}}<span class="neg">{{.Status}}</span>{{end}}{{if .KeyHint}} · 尾号 {{.KeyHint}}{{end}}
{{if .UpdatedAt}}<div class="note">{{time .UpdatedAt}} {{.UpdatedBy}}</div>{{end}}</td>
<td><input form="v-{{.Name}}" type="text" name="base" value="{{.Base}}" placeholder="{{.DefaultBase}}" style="width:210px"></td>
<td><input form="v-{{.Name}}" type="password" name="key" placeholder="{{if .KeyHint}}不换就留空{{else}}粘贴 Key{{end}}" autocomplete="new-password" style="width:210px">
{{if .KeyHint}}<br><label class="note"><input form="v-{{.Name}}" type="checkbox" name="clear" value="1"> 删除 Key</label>{{end}}</td>
<td><input form="v-{{.Name}}" type="checkbox" name="enabled" value="1" {{if .Enabled}}checked{{end}}></td>
<td><div class="row"><form id="v-{{.Name}}" method="post" action="/admin/vendors/{{.Name}}"><input type="hidden" name="csrf" value="{{$.S.CSRF}}"><button class="primary">保存</button></form>
<form method="post" action="/admin/vendors/{{.Name}}/test"><input type="hidden" name="csrf" value="{{$.S.CSRF}}"><button {{if not .KeyHint}}disabled{{end}}>测试</button></form></div></td>
</tr>{{end}}</table></div>
<p class="note">在哪里拿 Key：{{range .Vendors}}{{.Title}} <a href="{{.KeyURL}}" target="_blank" rel="noreferrer">{{.KeyURL}}</a>　{{end}}<br>
主密钥丢了或换了：这里的状态会变成「主密钥对不上」，把 Key 重新填一遍就行，别的数据不受影响。</p>
{{end}}`,
}
