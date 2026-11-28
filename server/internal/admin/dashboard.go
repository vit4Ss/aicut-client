package admin

import (
	"context"
	"net/http"
	"sort"
	"time"

	"aicut/server/internal/billing"
)

// ---- money in and out (概览 and 成本和收入)

type costRow struct {
	Day      string  `json:"day"`
	Provider string  `json:"provider"`
	Endpoint string  `json:"endpoint"`
	Calls    int64   `json:"calls"`
	OK       int64   `json:"ok"`
	CostUSD  float64 `json:"cost_usd"`
}

type usageRow struct {
	Day     string  `json:"day"`
	Item    string  `json:"item"`
	Name    string  `json:"name"`
	Credits int64   `json:"credits"`
	Yuan    float64 `json:"yuan"`
}

type dayTotal struct {
	Day    string  `json:"day"`
	Cost   float64 `json:"cost"`   // 元
	Income float64 `json:"income"` // 元
	Margin float64 `json:"margin"`
	Calls  int64   `json:"calls"`
}

// usageShare is one 收费项's part of the credits spent over the period.
type usageShare struct {
	Name    string  `json:"name"`
	Credits int64   `json:"credits"`
	Pct     float64 `json:"pct"`
}

type finance struct {
	Days    int          `json:"days"`
	Series  []dayTotal   `json:"series"` // every day of the period, oldest first (zeros included)
	Usage   []usageRow   `json:"usage"`
	Costs   []costRow    `json:"costs"`
	Shares  []usageShare `json:"shares"`
	Yuan    float64      `json:"yuan"` // 1 积分 = Yuan 元
	Rate    float64      `json:"rate"` // 1 美元 = Rate 元
	Income  float64      `json:"income"`
	Cost    float64      `json:"cost"`
	Margin  float64      `json:"margin"`
	Calls   int64        `json:"calls"`
	OK      int64        `json:"ok"`
	Credits int64        `json:"credits"`
}

func startOfDay(t time.Time) time.Time {
	t = t.In(billing.Beijing)
	return time.Date(t.Year(), t.Month(), t.Day(), 0, 0, 0, 0, billing.Beijing)
}

// finance sums provider costs and credits spent per day (Beijing time) over the last n days.
func (a *Admin) finance(ctx context.Context, n int) (finance, error) {
	f := finance{
		Days: n, Series: []dayTotal{}, Usage: []usageRow{}, Costs: []costRow{}, Shares: []usageShare{},
		Yuan: billing.GetSetting(ctx, a.DB, "credit_yuan", 0.1),
		Rate: billing.GetSetting(ctx, a.DB, "usd_cny", 7.2),
	}
	names := a.itemNames(ctx)
	totals := map[string]*dayTotal{}
	total := func(day string) *dayTotal {
		if totals[day] == nil {
			totals[day] = &dayTotal{Day: day}
		}
		return totals[day]
	}
	since := startOfDay(time.Now()).AddDate(0, 0, -(n - 1))

	rows, err := a.DB.Query(ctx, `select to_char(created_at at time zone 'Asia/Shanghai', 'YYYY-MM-DD') d, provider, endpoint,
			count(*), count(*) filter (where ok), coalesce(sum(cost_usd), 0)::float8
		from provider_calls where created_at >= $1
		group by 1, 2, 3 order by 1 desc, 6 desc`, since)
	if err != nil {
		return f, err
	}
	for rows.Next() {
		var c costRow
		if err := rows.Scan(&c.Day, &c.Provider, &c.Endpoint, &c.Calls, &c.OK, &c.CostUSD); err != nil {
			rows.Close()
			return f, err
		}
		f.Costs = append(f.Costs, c)
		t := total(c.Day)
		t.Cost += c.CostUSD * f.Rate
		t.Calls += c.Calls
		f.Calls += c.Calls
		f.OK += c.OK
	}
	rows.Close()

	// Credits spent per item: charges and freezes minus refunds.
	rows, err = a.DB.Query(ctx, `select to_char(created_at at time zone 'Asia/Shanghai', 'YYYY-MM-DD') d, coalesce(item, ''), -sum(amount)::bigint
		from credit_ledger where kind in ('charge', 'freeze', 'refund') and created_at >= $1
		group by 1, 2 order by 1 desc, 3 desc`, since)
	if err != nil {
		return f, err
	}
	byItem := map[string]int64{}
	for rows.Next() {
		var u usageRow
		if err := rows.Scan(&u.Day, &u.Item, &u.Credits); err != nil {
			rows.Close()
			return f, err
		}
		u.Name, u.Yuan = names[u.Item], float64(u.Credits)*f.Yuan
		if u.Name == "" {
			u.Name = u.Item
		}
		f.Usage = append(f.Usage, u)
		total(u.Day).Income += u.Yuan
		byItem[u.Name] += u.Credits
	}
	rows.Close()

	for d := 0; d < n; d++ {
		day := since.AddDate(0, 0, d).Format("2006-01-02")
		t := dayTotal{Day: day}
		if p, ok := totals[day]; ok {
			t = *p
		}
		t.Margin = t.Income - t.Cost
		f.Series = append(f.Series, t)
		f.Income += t.Income
		f.Cost += t.Cost
	}
	f.Margin = f.Income - f.Cost
	for name, c := range byItem {
		if c > 0 {
			f.Shares = append(f.Shares, usageShare{Name: name, Credits: c})
			f.Credits += c
		}
	}
	sort.Slice(f.Shares, func(i, j int) bool { return f.Shares[i].Credits > f.Shares[j].Credits })
	for i := range f.Shares {
		f.Shares[i].Pct = float64(f.Shares[i].Credits) * 100 / float64(f.Credits)
	}
	return f, nil
}

// ---- change log

type logRow struct {
	Admin     string    `json:"admin"`
	Action    string    `json:"action"`
	Target    string    `json:"target"`
	Detail    string    `json:"detail"`
	CreatedAt time.Time `json:"created_at"`
}

// recentLogs: the newest entries of the change log; changesOnly leaves out logins.
func (a *Admin) recentLogs(ctx context.Context, limit int, changesOnly bool) ([]logRow, error) {
	rows, err := a.DB.Query(ctx, `select coalesce(a.username, ''), l.action, l.target, coalesce(l.detail::text, ''), l.created_at
		from admin_logs l left join admins a on a.id = l.admin_id
		where not ($2 and l.action = '登录') order by l.id desc limit $1`, limit, changesOnly)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	logs := []logRow{}
	for rows.Next() {
		var l logRow
		if err := rows.Scan(&l.Admin, &l.Action, &l.Target, &l.Detail, &l.CreatedAt); err != nil {
			return nil, err
		}
		logs = append(logs, l)
	}
	return logs, rows.Err()
}

// ---- 概览

type overview struct {
	Users          int64        `json:"users"`
	UsersToday     int64        `json:"users_today"`
	UsersYesterday int64        `json:"users_yesterday"`
	Balance        int64        `json:"balance"` // credits users still hold
	ActiveTasks    int64        `json:"active_tasks"`
	FailedToday    int64        `json:"failed_today"`
	TasksToday     int64        `json:"tasks_today"`
	Finance        finance      `json:"finance"`
	Tasks          []taskView   `json:"tasks"`
	Logs           []logRow     `json:"logs"`
	Vendors        []vendorView `json:"vendors"`
}

func (a *Admin) dashboard(w http.ResponseWriter, r *http.Request, s session) {
	ctx := r.Context()
	today := startOfDay(time.Now())
	yesterday := today.AddDate(0, 0, -1)
	var o overview
	if err := a.DB.QueryRow(ctx, `select count(*), count(*) filter (where created_at >= $1),
			count(*) filter (where created_at >= $2 and created_at < $1), coalesce(sum(credits), 0)::bigint
		from users`, today, yesterday).Scan(&o.Users, &o.UsersToday, &o.UsersYesterday, &o.Balance); err != nil {
		a.fail(w, err)
		return
	}
	if err := a.DB.QueryRow(ctx, `select count(*) filter (where status in ('queued', 'running')),
			count(*) filter (where status = 'failed' and updated_at >= $1), count(*) filter (where created_at >= $1)
		from tasks`, today).Scan(&o.ActiveTasks, &o.FailedToday, &o.TasksToday); err != nil {
		a.fail(w, err)
		return
	}
	var err error
	if o.Finance, err = a.finance(ctx, 14); err != nil {
		a.fail(w, err)
		return
	}
	recent, err := a.Queue.List(ctx, "", 6)
	if err != nil {
		a.fail(w, err)
		return
	}
	o.Tasks = viewTasks(recent)
	if o.Logs, err = a.recentLogs(ctx, 6, true); err != nil {
		a.fail(w, err)
		return
	}
	vend, _ := a.Vendors.List(ctx)
	o.Vendors = viewVendors(vend)
	ok(w, o)
}
