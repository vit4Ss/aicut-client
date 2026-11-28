package admin

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"math"
	"net/http"
	"strconv"
	"strings"
	"time"

	"aicut/server/internal/accounts"
	"aicut/server/internal/billing"
	"aicut/server/internal/tasks"
	"aicut/server/internal/vendors"
)

// ---- prices and credit rules

type priceItem struct {
	Code      string    `json:"code"`
	Name      string    `json:"name"`
	Unit      string    `json:"unit"`
	Price     float64   `json:"price"` // credits per unit
	MinCharge int64     `json:"min_charge"`
	FreeDaily int       `json:"free_daily"`
	RoundUp   bool      `json:"round_up"`
	Enabled   bool      `json:"enabled"`
	UpdatedAt time.Time `json:"updated_at"`
}

type priceChange struct {
	Code      string    `json:"code"`
	Name      string    `json:"name"`
	Admin     string    `json:"admin"`
	Diff      []string  `json:"diff"` // 「单价 1 → 1.5 积分」…
	CreatedAt time.Time `json:"created_at"`
}

type creditRules struct {
	CreditYuan  float64 `json:"credit_yuan"`
	SignupBonus int64   `json:"signup_bonus"`
	UsdCny      float64 `json:"usd_cny"`
}

func priceText(milli int64) string {
	return strconv.FormatFloat(float64(milli)/1000, 'f', -1, 64)
}

// priceDiff lists what one pricing change did, in words.
func priceDiff(before, after []byte) []string {
	var b, a billing.ItemEdit
	json.Unmarshal(before, &b)
	if json.Unmarshal(after, &a) != nil {
		return nil
	}
	out := []string{}
	if b.Name != a.Name && b.Name != "" {
		out = append(out, "名称 "+b.Name+" → "+a.Name)
	}
	if b.PriceMilli != a.PriceMilli {
		out = append(out, "单价 "+priceText(b.PriceMilli)+" → "+priceText(a.PriceMilli)+" 积分")
	}
	if b.Unit != a.Unit {
		out = append(out, "单位 "+b.Unit+" → "+a.Unit)
	}
	if b.MinCharge != a.MinCharge {
		out = append(out, fmt.Sprintf("最低收费 %d → %d", b.MinCharge, a.MinCharge))
	}
	if b.FreeDaily != a.FreeDaily {
		out = append(out, fmt.Sprintf("每天免费 %d → %d", b.FreeDaily, a.FreeDaily))
	}
	if b.RoundUp != a.RoundUp {
		out = append(out, map[bool]string{true: "改成按整单位收费", false: "不再按整单位收费"}[a.RoundUp])
	}
	if b.Enabled != a.Enabled {
		out = append(out, map[bool]string{true: "启用", false: "停用"}[a.Enabled])
	}
	return out
}

func (a *Admin) rules(ctx context.Context) creditRules {
	return creditRules{
		CreditYuan:  billing.GetSetting(ctx, a.DB, "credit_yuan", 0.1),
		SignupBonus: billing.GetSetting[int64](ctx, a.DB, "signup_bonus", 0),
		UsdCny:      billing.GetSetting(ctx, a.DB, "usd_cny", 7.2),
	}
}

func (a *Admin) pricing(w http.ResponseWriter, r *http.Request, s session) {
	ctx := r.Context()
	a.Bill.Invalidate()
	items, err := a.Bill.Items(ctx)
	if err != nil {
		a.fail(w, err)
		return
	}
	out := make([]priceItem, len(items))
	for i, it := range items {
		out[i] = priceItem{it.Code, it.Name, it.Unit, it.Price(), it.MinCharge, it.FreeDaily, it.RoundUp, it.Enabled, it.UpdatedAt}
	}
	changes := []priceChange{}
	rows, err := a.DB.Query(ctx, `select c.code, coalesce(p.name, c.code), coalesce(a.username, ''), coalesce(c.before, 'null'::jsonb), c.after, c.created_at
		from pricing_changes c left join admins a on a.id = c.admin_id left join pricing_items p on p.code = c.code
		order by c.id desc limit 30`)
	if err != nil {
		a.fail(w, err)
		return
	}
	defer rows.Close()
	for rows.Next() {
		var c priceChange
		var before, after []byte
		if err := rows.Scan(&c.Code, &c.Name, &c.Admin, &before, &after, &c.CreatedAt); err != nil {
			a.fail(w, err)
			return
		}
		c.Diff = priceDiff(before, after)
		changes = append(changes, c)
	}
	ok(w, map[string]any{"items": out, "changes": changes, "rules": a.rules(ctx)})
}

func (a *Admin) pricingSave(w http.ResponseWriter, r *http.Request, s session) {
	var in struct {
		Name      string  `json:"name"`
		Unit      string  `json:"unit"`
		Price     float64 `json:"price"`
		MinCharge int64   `json:"min_charge"`
		FreeDaily int     `json:"free_daily"`
		RoundUp   bool    `json:"round_up"`
		Enabled   bool    `json:"enabled"`
	}
	if !readJSON(w, r, &in) {
		return
	}
	if in.Price < 0 || in.Price > 1e6 || math.IsNaN(in.Price) {
		bad(w, "单价要是 0 或正数")
		return
	}
	code := r.PathValue("code")
	e := billing.ItemEdit{
		Name:       strings.TrimSpace(in.Name),
		Unit:       strings.TrimSpace(in.Unit),
		PriceMilli: int64(math.Round(in.Price * 1000)),
		MinCharge:  in.MinCharge,
		FreeDaily:  in.FreeDaily,
		RoundUp:    in.RoundUp,
		Enabled:    in.Enabled,
	}
	if err := a.Bill.UpdateItem(r.Context(), s.AdminID, code, e); err != nil {
		if errors.Is(err, billing.ErrUnknownItem) {
			writeJSON(w, http.StatusNotFound, apiError{"没有这个收费项"})
			return
		}
		bad(w, err.Error())
		return
	}
	a.audit(r.Context(), s.AdminID, "改价格", code, e)
	ok(w, okMsg{"已保存「" + e.Name + "」，客户端 5 分钟内更新"})
}

func (a *Admin) settingsSave(w http.ResponseWriter, r *http.Request, s session) {
	var in creditRules
	if !readJSON(w, r, &in) {
		return
	}
	if in.CreditYuan <= 0 || in.SignupBonus < 0 || in.UsdCny <= 0 || math.IsNaN(in.CreditYuan) || math.IsNaN(in.UsdCny) {
		bad(w, "积分规则填得不对：换算和汇率要大于 0，赠送不能是负数")
		return
	}
	ctx := r.Context()
	for k, v := range map[string]any{"credit_yuan": in.CreditYuan, "signup_bonus": in.SignupBonus, "usd_cny": in.UsdCny} {
		if err := billing.SetSetting(ctx, a.DB, k, v); err != nil {
			a.fail(w, err)
			return
		}
	}
	a.audit(ctx, s.AdminID, "改积分规则", "", in)
	ok(w, okMsg{"积分规则已保存"})
}

// ---- users

type userView struct {
	ID          int64     `json:"id"`
	Name        string    `json:"name"`
	Phone       string    `json:"phone"`
	Plan        string    `json:"plan"`
	PlanExpires string    `json:"plan_expires"` // YYYY-MM-DD or ""
	Credits     int64     `json:"credits"`
	Frozen      int64     `json:"frozen"`
	Disabled    bool      `json:"disabled"`
	Note        string    `json:"note"`
	CreatedAt   time.Time `json:"created_at"`
}

func viewUser(u accounts.User) userView {
	v := userView{u.ID, u.Name, u.Phone, u.Plan, "", u.Credits, u.Frozen, u.Disabled, u.Note, u.CreatedAt}
	if u.PlanExpires != nil {
		v.PlanExpires = u.PlanExpires.Format("2006-01-02")
	}
	return v
}

type tokenView struct {
	ID         int64      `json:"id"`
	Label      string     `json:"label"`
	CreatedAt  time.Time  `json:"created_at"`
	LastUsedAt *time.Time `json:"last_used_at"`
	RevokedAt  *time.Time `json:"revoked_at"`
}

type ledgerView struct {
	ID           int64     `json:"id"`
	Kind         string    `json:"kind"`
	Amount       int64     `json:"amount"`
	BalanceAfter int64     `json:"balance_after"`
	Item         string    `json:"item"`
	ItemName     string    `json:"item_name"`
	Quantity     float64   `json:"quantity"`
	TaskID       string    `json:"task_id"`
	Note         string    `json:"note"`
	CreatedAt    time.Time `json:"created_at"`
}

func (a *Admin) users(w http.ResponseWriter, r *http.Request, s session) {
	q := strings.TrimSpace(r.URL.Query().Get("q"))
	list, err := accounts.List(r.Context(), a.DB, q, 200)
	if err != nil {
		a.fail(w, err)
		return
	}
	out := make([]userView, len(list))
	for i, u := range list {
		out[i] = viewUser(u)
	}
	ok(w, map[string]any{"users": out, "limit": 200, "signup_bonus": a.rules(r.Context()).SignupBonus})
}

type newToken struct {
	User  userView `json:"user"`
	Token string   `json:"token"` // shown once
}

func (a *Admin) userCreate(w http.ResponseWriter, r *http.Request, s session) {
	var in struct {
		Name    string `json:"name"`
		Credits *int64 `json:"credits"` // nil = signup bonus
		Note    string `json:"note"`
	}
	if !readJSON(w, r, &in) {
		return
	}
	credits := int64(-1)
	if in.Credits != nil {
		if *in.Credits < 0 {
			bad(w, "初始积分不能是负数")
			return
		}
		credits = *in.Credits
	}
	ctx := r.Context()
	name := strings.TrimSpace(in.Name)
	u, err := accounts.Create(ctx, a.DB, name, credits, strings.TrimSpace(in.Note))
	if err != nil {
		bad(w, err.Error())
		return
	}
	tok, err := accounts.NewToken(ctx, a.DB, u.ID, "后台创建")
	if err != nil {
		a.fail(w, err)
		return
	}
	a.audit(ctx, s.AdminID, "新建用户", strconv.FormatInt(u.ID, 10), map[string]any{"name": name, "credits": u.Credits})
	ok(w, newToken{viewUser(u), tok})
}

func (a *Admin) userID(w http.ResponseWriter, r *http.Request) (accounts.User, bool) {
	id, err := strconv.ParseInt(r.PathValue("id"), 10, 64)
	if err == nil {
		var u accounts.User
		if u, err = accounts.Get(r.Context(), a.DB, id); err == nil {
			return u, true
		}
	}
	writeJSON(w, http.StatusNotFound, apiError{"没有这个用户"})
	return accounts.User{}, false
}

func (a *Admin) itemNames(ctx context.Context) map[string]string {
	names := map[string]string{}
	if items, err := a.Bill.Items(ctx); err == nil {
		for _, it := range items {
			names[it.Code] = it.Name
		}
	}
	return names
}

func (a *Admin) user(w http.ResponseWriter, r *http.Request, s session) {
	u, found := a.userID(w, r)
	if !found {
		return
	}
	ctx := r.Context()
	toks, err := accounts.Tokens(ctx, a.DB, u.ID)
	if err != nil {
		a.fail(w, err)
		return
	}
	led, err := accounts.Ledger(ctx, a.DB, u.ID, 100)
	if err != nil {
		a.fail(w, err)
		return
	}
	tv := make([]tokenView, len(toks))
	for i, t := range toks {
		tv[i] = tokenView{t.ID, t.Label, t.CreatedAt, t.LastUsedAt, t.RevokedAt}
	}
	names := a.itemNames(ctx)
	lv := make([]ledgerView, len(led))
	for i, e := range led {
		lv[i] = ledgerView{e.ID, e.Kind, e.Amount, e.BalanceAfter, e.Item, names[e.Item], e.Quantity, e.TaskID, e.Note, e.CreatedAt}
	}
	ok(w, map[string]any{"user": viewUser(u), "tokens": tv, "ledger": lv})
}

func (a *Admin) userAdjust(w http.ResponseWriter, r *http.Request, s session) {
	u, found := a.userID(w, r)
	if !found {
		return
	}
	var in struct {
		Amount int64  `json:"amount"`
		Note   string `json:"note"`
	}
	if !readJSON(w, r, &in) {
		return
	}
	note := strings.TrimSpace(in.Note)
	if in.Amount == 0 {
		bad(w, "积分要填非 0 的整数，减少就填负数")
		return
	}
	bal, err := a.Bill.Adjust(r.Context(), u.ID, in.Amount, s.AdminID, note)
	if err != nil {
		bad(w, err.Error())
		return
	}
	a.audit(r.Context(), s.AdminID, "调整积分", strconv.FormatInt(u.ID, 10), map[string]any{"amount": in.Amount, "note": note, "balance": bal})
	ok(w, map[string]any{"message": fmt.Sprintf("已调整 %+d 积分，余额 %d", in.Amount, bal), "balance": bal})
}

func (a *Admin) userPlan(w http.ResponseWriter, r *http.Request, s session) {
	u, found := a.userID(w, r)
	if !found {
		return
	}
	var in struct {
		Plan    string `json:"plan"`
		Expires string `json:"expires"`
	}
	if !readJSON(w, r, &in) {
		return
	}
	plan := strings.TrimSpace(in.Plan)
	if plan == "" {
		bad(w, "套餐名称不能为空")
		return
	}
	var exp *time.Time
	if d := strings.TrimSpace(in.Expires); d != "" {
		t, err := time.Parse("2006-01-02", d)
		if err != nil {
			bad(w, "到期日期格式是 2027-03-01")
			return
		}
		exp = &t
	}
	if err := accounts.SetPlan(r.Context(), a.DB, u.ID, plan, exp); err != nil {
		a.fail(w, err)
		return
	}
	a.audit(r.Context(), s.AdminID, "改套餐", strconv.FormatInt(u.ID, 10), map[string]any{"plan": plan, "expires": in.Expires})
	ok(w, okMsg{"套餐已保存"})
}

func (a *Admin) userDisabled(w http.ResponseWriter, r *http.Request, s session) {
	u, found := a.userID(w, r)
	if !found {
		return
	}
	var in struct {
		Disabled bool `json:"disabled"`
	}
	if !readJSON(w, r, &in) {
		return
	}
	if err := accounts.SetDisabled(r.Context(), a.DB, u.ID, in.Disabled); err != nil {
		a.fail(w, err)
		return
	}
	action := "启用账号"
	if in.Disabled {
		action = "停用账号"
	}
	a.audit(r.Context(), s.AdminID, action, strconv.FormatInt(u.ID, 10), nil)
	ok(w, okMsg{action + "完成"})
}

func (a *Admin) userToken(w http.ResponseWriter, r *http.Request, s session) {
	u, found := a.userID(w, r)
	if !found {
		return
	}
	var in struct {
		Label string `json:"label"`
	}
	if !readJSON(w, r, &in) {
		return
	}
	label := strings.TrimSpace(in.Label)
	if label == "" {
		label = "后台创建"
	}
	tok, err := accounts.NewToken(r.Context(), a.DB, u.ID, label)
	if err != nil {
		a.fail(w, err)
		return
	}
	a.audit(r.Context(), s.AdminID, "新建令牌", strconv.FormatInt(u.ID, 10), map[string]any{"label": label})
	ok(w, newToken{viewUser(u), tok})
}

func (a *Admin) userRevoke(w http.ResponseWriter, r *http.Request, s session) {
	u, found := a.userID(w, r)
	if !found {
		return
	}
	tid, err := strconv.ParseInt(r.PathValue("tid"), 10, 64)
	if err != nil {
		writeJSON(w, http.StatusNotFound, apiError{"没有这个令牌"})
		return
	}
	if err := accounts.RevokeToken(r.Context(), a.DB, u.ID, tid); err != nil {
		a.fail(w, err)
		return
	}
	a.audit(r.Context(), s.AdminID, "作废令牌", strconv.FormatInt(u.ID, 10), map[string]any{"token_id": tid})
	ok(w, okMsg{"令牌已作废"})
}

// ---- tasks

type taskView struct {
	ID            string    `json:"id"`
	UserID        int64     `json:"user_id"`
	Kind          string    `json:"kind"`
	Status        string    `json:"status"`
	Progress      float32   `json:"progress"`
	Error         string    `json:"error"`
	CreditsFrozen int64     `json:"credits_frozen"`
	CreditsUsed   int64     `json:"credits_used"`
	Attempts      int       `json:"attempts"`
	CreatedAt     time.Time `json:"created_at"`
	UpdatedAt     time.Time `json:"updated_at"`
}

func viewTasks(list []*tasks.Task) []taskView {
	out := make([]taskView, len(list))
	for i, t := range list {
		out[i] = taskView{t.ID, t.UserID, t.Kind, t.Status, t.Progress, t.Error, t.CreditsFrozen, t.CreditsUsed, t.Attempts, t.CreatedAt, t.UpdatedAt}
	}
	return out
}

func (a *Admin) tasks(w http.ResponseWriter, r *http.Request, s session) {
	list, err := a.Queue.List(r.Context(), r.URL.Query().Get("status"), 200)
	if err != nil {
		a.fail(w, err)
		return
	}
	ok(w, map[string]any{"tasks": viewTasks(list), "limit": 200})
}

func (a *Admin) taskCancel(w http.ResponseWriter, r *http.Request, s session) {
	id := r.PathValue("id")
	if _, err := a.Queue.Cancel(r.Context(), 0, id); err != nil {
		bad(w, err.Error())
		return
	}
	a.audit(r.Context(), s.AdminID, "取消任务", id, nil)
	ok(w, okMsg{"已取消，积分退回用户"})
}

// ---- providers (服务商)

type vendorView struct {
	Name        string            `json:"name"`
	Title       string            `json:"title"`
	Use         string            `json:"use"`
	DefaultBase string            `json:"default_base"`
	KeyURL      string            `json:"key_url"`
	Enabled     bool              `json:"enabled"`
	Base        string            `json:"base"`
	KeyHint     string            `json:"key_hint"`
	KeyBroken   bool              `json:"key_broken"`
	Ready       bool              `json:"ready"`
	Status      string            `json:"status"`
	UpdatedAt   *time.Time        `json:"updated_at"`
	UpdatedBy   string            `json:"updated_by"`
	Fields      []vendors.Field   `json:"fields"`
	Options     map[string]string `json:"options"`
	Presets     []vendors.Preset  `json:"presets"`
}

func viewVendors(list []vendors.Setting) []vendorView {
	out := make([]vendorView, len(list))
	for i, v := range list {
		out[i] = vendorView{v.Name, v.Title, v.Use, v.DefaultBase, v.KeyURL, v.Enabled, v.Base, v.KeyHint, v.KeyBroken, v.Ready(), v.Status(),
			v.UpdatedAt, v.UpdatedBy, v.Fields, v.Options, v.Presets}
		if out[i].Fields == nil {
			out[i].Fields = []vendors.Field{}
		}
		if out[i].Options == nil {
			out[i].Options = map[string]string{}
		}
		if out[i].Presets == nil {
			out[i].Presets = []vendors.Preset{}
		}
	}
	return out
}

func (a *Admin) vendors(w http.ResponseWriter, r *http.Request, s session) {
	list, err := a.Vendors.List(r.Context())
	if err != nil {
		a.fail(w, err)
		return
	}
	ok(w, map[string]any{"vendors": viewVendors(list), "has_box": a.Vendors.Box != nil})
}

func (a *Admin) vendorSave(w http.ResponseWriter, r *http.Request, s session) {
	var in struct {
		Enabled bool              `json:"enabled"`
		Base    string            `json:"base"`
		Key     string            `json:"key"`
		Clear   bool              `json:"clear"`
		Options map[string]string `json:"options"`
	}
	if !readJSON(w, r, &in) {
		return
	}
	name := r.PathValue("name")
	what, err := a.Vendors.Update(r.Context(), name, s.Username, vendors.Edit{Enabled: in.Enabled, Base: in.Base, NewKey: in.Key, ClearKey: in.Clear, Options: in.Options})
	if err != nil {
		bad(w, err.Error())
		return
	}
	if what == "" {
		ok(w, okMsg{"没有改动"})
		return
	}
	a.audit(r.Context(), s.AdminID, "改服务商", name, map[string]string{"改动": what})
	ok(w, okMsg{"已保存：" + what + "。马上生效"})
}

func (a *Admin) vendorTest(w http.ResponseWriter, r *http.Request, s session) {
	name := r.PathValue("name")
	ctx, cancel := context.WithTimeout(r.Context(), 30*time.Second)
	defer cancel()
	msg, err := a.Vendors.Check(ctx, name)
	if err != nil {
		msg = "测试没通过：" + err.Error()
	}
	a.audit(r.Context(), s.AdminID, "测试服务商", name, map[string]string{"结果": msg})
	ok(w, map[string]any{"ok": err == nil, "message": msg})
}

// ---- costs and the change log

func (a *Admin) costs(w http.ResponseWriter, r *http.Request, s session) {
	days, _ := strconv.Atoi(r.URL.Query().Get("days"))
	if days < 1 || days > 90 {
		days = 14
	}
	f, err := a.finance(r.Context(), days)
	if err != nil {
		a.fail(w, err)
		return
	}
	ok(w, f)
}

func (a *Admin) logs(w http.ResponseWriter, r *http.Request, s session) {
	list, err := a.recentLogs(r.Context(), 300, false)
	if err != nil {
		a.fail(w, err)
		return
	}
	ok(w, map[string]any{"logs": list})
}
