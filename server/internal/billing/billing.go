// Package billing holds the price list (edited in the admin console), the daily free quotas and the
// credit ledger. Every change to a balance goes through here, inside a transaction, with a ledger row.
package billing

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"math"
	"sort"
	"sync"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"

	"aicut/server/internal/db"
)

// Beijing is the day boundary for daily free quotas.
var Beijing = func() *time.Location {
	if l, err := time.LoadLocation("Asia/Shanghai"); err == nil {
		return l
	}
	return time.FixedZone("CST", 8*3600)
}()

type Item struct {
	Code       string    `json:"code"`
	Name       string    `json:"name"`
	Unit       string    `json:"unit"`
	PriceMilli int64     `json:"-"`
	MinCharge  int64     `json:"min_charge"`
	FreeDaily  int       `json:"free_daily"`
	RoundUp    bool      `json:"round_up"`
	Enabled    bool      `json:"enabled"`
	Sort       int       `json:"-"`
	UpdatedAt  time.Time `json:"-"`
}

// Price is credits per unit.
func (it Item) Price() float64 { return float64(it.PriceMilli) / 1000 }

// Cost is the credits for qty billable units: whole units when RoundUp, rounded up to whole credits,
// at least MinCharge when anything is charged.
func (it Item) Cost(qty float64) int64 {
	if qty <= 1e-9 || it.PriceMilli == 0 {
		return 0
	}
	if it.RoundUp {
		qty = math.Ceil(qty - 1e-9)
	}
	c := int64(math.Ceil(float64(it.PriceMilli)*qty/1000 - 1e-9))
	if c < it.MinCharge {
		c = it.MinCharge
	}
	return c
}

type InsufficientError struct{ Need, Have int64 }

func (e *InsufficientError) Error() string { return fmt.Sprintf("还差 %d 积分", e.Need-e.Have) }

type LimitError struct{ Item Item }

func (e *LimitError) Error() string {
	return fmt.Sprintf("今天的「%s」次数用完了（每天 %d %s），明天恢复", e.Item.Name, e.Item.FreeDaily, e.Item.Unit)
}

type DisabledError struct{ Item Item }

func (e *DisabledError) Error() string { return fmt.Sprintf("「%s」暂时关闭", e.Item.Name) }

var ErrUnknownItem = errors.New("unknown pricing item")

type Service struct {
	db  *pgxpool.Pool
	Now func() time.Time

	mu     sync.Mutex
	items  map[string]Item
	loaded time.Time
}

func New(pool *pgxpool.Pool) *Service { return &Service{db: pool, Now: time.Now} }

// Day is today's date in Beijing, as the daily_usage key.
func (s *Service) Day() string { return s.Now().In(Beijing).Format("2006-01-02") }

func (s *Service) Invalidate() {
	s.mu.Lock()
	s.items = nil
	s.mu.Unlock()
}

func (s *Service) cached(ctx context.Context) (map[string]Item, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.items != nil && time.Since(s.loaded) < 30*time.Second {
		return s.items, nil
	}
	rows, err := s.db.Query(ctx, `select code, name, unit, price_milli, min_charge, free_daily, round_up, enabled, sort, updated_at
		from pricing_items`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	m := map[string]Item{}
	for rows.Next() {
		var it Item
		if err := rows.Scan(&it.Code, &it.Name, &it.Unit, &it.PriceMilli, &it.MinCharge, &it.FreeDaily, &it.RoundUp, &it.Enabled, &it.Sort, &it.UpdatedAt); err != nil {
			return nil, err
		}
		m[it.Code] = it
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}
	s.items, s.loaded = m, time.Now()
	return m, nil
}

func (s *Service) Items(ctx context.Context) ([]Item, error) {
	m, err := s.cached(ctx)
	if err != nil {
		return nil, err
	}
	out := make([]Item, 0, len(m))
	for _, it := range m {
		out = append(out, it)
	}
	sort.Slice(out, func(i, j int) bool {
		return out[i].Sort < out[j].Sort || (out[i].Sort == out[j].Sort && out[i].Code < out[j].Code)
	})
	return out, nil
}

func (s *Service) Item(ctx context.Context, code string) (Item, error) {
	m, err := s.cached(ctx)
	if err != nil {
		return Item{}, err
	}
	it, ok := m[code]
	if !ok {
		return Item{}, fmt.Errorf("%w: %s", ErrUnknownItem, code)
	}
	return it, nil
}

// split decides how many of qty units are billable, given the units already used today.
func split(it Item, used, qty float64) (float64, error) {
	if !it.Enabled {
		return 0, &DisabledError{it}
	}
	if it.FreeDaily <= 0 {
		return qty, nil
	}
	left := math.Max(0, float64(it.FreeDaily)-used)
	if qty <= left+1e-9 {
		return 0, nil
	}
	if it.PriceMilli == 0 {
		return 0, &LimitError{it}
	}
	return qty - left, nil
}

func (s *Service) UsedToday(ctx context.Context, q db.Q, userID int64, code string) (float64, error) {
	var n float64
	err := q.QueryRow(ctx, `select count from daily_usage where user_id = $1 and day = $2::date and code = $3`,
		userID, s.Day(), code).Scan(&n)
	if errors.Is(err, pgx.ErrNoRows) {
		return 0, nil
	}
	return n, err
}

// FreeLeft is how many free units of each item the user has left today (items with a daily quota only).
func (s *Service) FreeLeft(ctx context.Context, userID int64) (map[string]float64, error) {
	items, err := s.Items(ctx)
	if err != nil {
		return nil, err
	}
	used := map[string]float64{}
	rows, err := s.db.Query(ctx, `select code, count from daily_usage where user_id = $1 and day = $2::date`, userID, s.Day())
	if err != nil {
		return nil, err
	}
	for rows.Next() {
		var c string
		var n float64
		if err := rows.Scan(&c, &n); err != nil {
			rows.Close()
			return nil, err
		}
		used[c] = n
	}
	rows.Close()
	out := map[string]float64{}
	for _, it := range items {
		if it.FreeDaily > 0 {
			out[it.Code] = math.Max(0, float64(it.FreeDaily)-used[it.Code])
		}
	}
	return out, nil
}

type Quote struct {
	Item     Item
	Quantity float64
	Billable float64
	Credits  int64
}

// Quote checks, without changing anything, what qty units would cost now; it fails the same way a
// charge would (disabled, daily limit, not enough credits).
func (s *Service) Quote(ctx context.Context, userID int64, code string, qty float64) (Quote, error) {
	it, err := s.Item(ctx, code)
	if err != nil {
		return Quote{}, err
	}
	used, err := s.UsedToday(ctx, s.db, userID, code)
	if err != nil {
		return Quote{}, err
	}
	bill, err := split(it, used, qty)
	if err != nil {
		return Quote{Item: it, Quantity: qty}, err
	}
	q := Quote{Item: it, Quantity: qty, Billable: bill, Credits: it.Cost(bill)}
	if q.Credits > 0 {
		var have int64
		if err := s.db.QueryRow(ctx, `select credits from users where id = $1`, userID).Scan(&have); err != nil {
			return q, err
		}
		if have < q.Credits {
			return q, &InsufficientError{Need: q.Credits, Have: have}
		}
	}
	return q, nil
}

// Charge records qty units used now and takes their cost. Returns the credits taken.
func (s *Service) Charge(ctx context.Context, userID int64, code string, qty float64, note string) (int64, error) {
	if qty <= 0 {
		return 0, nil
	}
	it, err := s.Item(ctx, code)
	if err != nil {
		return 0, err
	}
	tx, err := s.db.Begin(ctx)
	if err != nil {
		return 0, err
	}
	defer tx.Rollback(ctx)
	cost, _, err := s.take(ctx, tx, userID, it, qty, "charge", "", note)
	if err != nil {
		return 0, err
	}
	return cost, tx.Commit(ctx)
}

// Freeze reserves the cost of qty units for a task (inside the caller's transaction).
// Returns the credits frozen and how many units were billable.
func (s *Service) Freeze(ctx context.Context, tx pgx.Tx, userID int64, it Item, qty float64, taskID string) (int64, float64, error) {
	return s.take(ctx, tx, userID, it, qty, "freeze", taskID, "")
}

func (s *Service) take(ctx context.Context, tx pgx.Tx, userID int64, it Item, qty float64, kind, taskID, note string) (int64, float64, error) {
	var before float64
	if err := tx.QueryRow(ctx, `insert into daily_usage (user_id, day, code, count) values ($1, $2::date, $3, $4)
		on conflict (user_id, day, code) do update set count = daily_usage.count + excluded.count
		returning count - $4`, userID, s.Day(), it.Code, qty).Scan(&before); err != nil {
		return 0, 0, err
	}
	bill, err := split(it, before, qty)
	if err != nil {
		return 0, 0, err
	}
	cost := it.Cost(bill)
	if cost == 0 {
		return 0, bill, nil
	}
	set := "credits = credits - $2"
	if kind == "freeze" {
		set = "credits = credits - $2, frozen = frozen + $2"
	}
	var bal int64
	err = tx.QueryRow(ctx, `update users set `+set+` where id = $1 and credits >= $2 returning credits`, userID, cost).Scan(&bal)
	if errors.Is(err, pgx.ErrNoRows) {
		var have int64
		tx.QueryRow(ctx, `select credits from users where id = $1`, userID).Scan(&have)
		return 0, bill, &InsufficientError{Need: cost, Have: have}
	}
	if err != nil {
		return 0, 0, err
	}
	if err := ledger(ctx, tx, userID, kind, -cost, bal, it.Code, qty, taskID, 0, note); err != nil {
		return 0, 0, err
	}
	return cost, bill, nil
}

// Settle ends a task's freeze: used credits stay spent, the rest goes back to the balance.
// unusedQty units are taken off today's usage (a failed task does not use up the free quota).
func (s *Service) Settle(ctx context.Context, tx pgx.Tx, userID int64, taskID, code string, frozen, used int64, unusedQty float64, note string) error {
	if used > frozen {
		used = frozen
	}
	if used < 0 {
		used = 0
	}
	if frozen > 0 {
		back := frozen - used
		var bal int64
		if err := tx.QueryRow(ctx, `update users set frozen = frozen - $2, credits = credits + $3 where id = $1 returning credits`,
			userID, frozen, back).Scan(&bal); err != nil {
			return err
		}
		if back > 0 {
			if err := ledger(ctx, tx, userID, "refund", back, bal, code, 0, taskID, 0, note); err != nil {
				return err
			}
		}
	}
	if unusedQty > 0 && code != "" {
		if _, err := tx.Exec(ctx, `update daily_usage set count = greatest(0, count - $4) where user_id = $1 and day = $2::date and code = $3`,
			userID, s.Day(), code, unusedQty); err != nil {
			return err
		}
	}
	return nil
}

// Adjust adds (or, negative, removes) credits by hand from the admin console. note is required.
func (s *Service) Adjust(ctx context.Context, userID, amount, adminID int64, note string) (int64, error) {
	if note == "" {
		return 0, errors.New("必须写原因")
	}
	tx, err := s.db.Begin(ctx)
	if err != nil {
		return 0, err
	}
	defer tx.Rollback(ctx)
	var bal int64
	err = tx.QueryRow(ctx, `update users set credits = credits + $2 where id = $1 and credits + $2 >= 0 returning credits`, userID, amount).Scan(&bal)
	if errors.Is(err, pgx.ErrNoRows) {
		return 0, errors.New("余额不够扣")
	}
	if err != nil {
		return 0, err
	}
	if err := ledger(ctx, tx, userID, "adjust", amount, bal, "", 0, "", adminID, note); err != nil {
		return 0, err
	}
	return bal, tx.Commit(ctx)
}

// Grant adds credits inside a transaction (signup bonus, recharge).
func Grant(ctx context.Context, tx pgx.Tx, userID, amount int64, kind, note string) error {
	if amount <= 0 {
		return nil
	}
	var bal int64
	if err := tx.QueryRow(ctx, `update users set credits = credits + $2 where id = $1 returning credits`, userID, amount).Scan(&bal); err != nil {
		return err
	}
	return ledger(ctx, tx, userID, kind, amount, bal, "", 0, "", 0, note)
}

func ledger(ctx context.Context, q db.Q, userID int64, kind string, amount, bal int64, item string, qty float64, taskID string, adminID int64, note string) error {
	_, err := q.Exec(ctx, `insert into credit_ledger (user_id, kind, amount, balance_after, item, quantity, task_id, admin_id, note)
		values ($1, $2, $3, $4, nullif($5, ''), nullif($6, 0::double precision), nullif($7, ''), nullif($8, 0::bigint), $9)`,
		userID, kind, amount, bal, item, qty, taskID, adminID, note)
	return err
}

// ---- settings and price edits (admin console)

func GetSetting[T any](ctx context.Context, q db.Q, key string, def T) T {
	var raw []byte
	if err := q.QueryRow(ctx, `select value from settings where key = $1`, key).Scan(&raw); err != nil {
		return def
	}
	var v T
	if err := json.Unmarshal(raw, &v); err != nil {
		return def
	}
	return v
}

func SetSetting(ctx context.Context, q db.Q, key string, v any) error {
	raw, err := json.Marshal(v)
	if err != nil {
		return err
	}
	_, err = q.Exec(ctx, `insert into settings (key, value, updated_at) values ($1, $2, now())
		on conflict (key) do update set value = excluded.value, updated_at = now()`, key, raw)
	return err
}

type ItemEdit struct {
	Name       string `json:"name"`
	Unit       string `json:"unit"`
	PriceMilli int64  `json:"price_milli"`
	MinCharge  int64  `json:"min_charge"`
	FreeDaily  int    `json:"free_daily"`
	RoundUp    bool   `json:"round_up"`
	Enabled    bool   `json:"enabled"`
}

// UpdateItem changes one price and keeps the before/after in pricing_changes.
func (s *Service) UpdateItem(ctx context.Context, adminID int64, code string, e ItemEdit) error {
	if e.Name == "" || e.Unit == "" || e.PriceMilli < 0 || e.MinCharge < 0 || e.FreeDaily < 0 {
		return errors.New("名称、单位不能为空，数字不能是负数")
	}
	tx, err := s.db.Begin(ctx)
	if err != nil {
		return err
	}
	defer tx.Rollback(ctx)
	var before ItemEdit
	err = tx.QueryRow(ctx, `select name, unit, price_milli, min_charge, free_daily, round_up, enabled from pricing_items where code = $1 for update`, code).
		Scan(&before.Name, &before.Unit, &before.PriceMilli, &before.MinCharge, &before.FreeDaily, &before.RoundUp, &before.Enabled)
	if errors.Is(err, pgx.ErrNoRows) {
		return fmt.Errorf("%w: %s", ErrUnknownItem, code)
	}
	if err != nil {
		return err
	}
	if _, err := tx.Exec(ctx, `update pricing_items set name = $2, unit = $3, price_milli = $4, min_charge = $5, free_daily = $6,
		round_up = $7, enabled = $8, updated_at = now() where code = $1`,
		code, e.Name, e.Unit, e.PriceMilli, e.MinCharge, e.FreeDaily, e.RoundUp, e.Enabled); err != nil {
		return err
	}
	b, _ := json.Marshal(before)
	a, _ := json.Marshal(e)
	if _, err := tx.Exec(ctx, `insert into pricing_changes (code, admin_id, before, after) values ($1, nullif($2, 0::bigint), $3, $4)`, code, adminID, b, a); err != nil {
		return err
	}
	if err := tx.Commit(ctx); err != nil {
		return err
	}
	s.Invalidate()
	return nil
}
