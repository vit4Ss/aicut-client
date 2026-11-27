// Package tasks is the long-task queue (AI 分析 and later AI 生成), kept in PostgreSQL.
// Submitting freezes the estimated credits; success charges what was used and returns the rest;
// failure or cancel returns everything.
package tasks

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"math"
	"sync"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"

	"aicut/server/internal/billing"
)

const (
	Queued    = "queued"
	Running   = "running"
	Succeeded = "succeeded"
	Failed    = "failed"
	Canceled  = "canceled"
)

var ErrNotFound = errors.New("task not found")

type Task struct {
	ID              string
	UserID          int64
	Kind            string
	Status          string
	Progress        float32
	Input           json.RawMessage
	Result          json.RawMessage
	Error           string
	Item            string
	Quantity        float64
	BillQuantity    float64
	PriceMilli      int64
	CreditsFrozen   int64
	CreditsUsed     int64
	Attempts        int
	CancelRequested bool
	CreatedAt       time.Time
	UpdatedAt       time.Time
}

// Outcome of a successful run. UsedQty < 0 means "all the quantity asked for".
type Outcome struct {
	Result  any
	UsedQty float64
}

// UserError carries a message the user sees (in Chinese) when a task fails.
type UserError struct{ Msg string }

func (e *UserError) Error() string { return e.Msg }

// Retryable marks an error worth another attempt (provider busy, network).
type Retryable struct{ Err error }

func (e *Retryable) Error() string { return e.Err.Error() }
func (e *Retryable) Unwrap() error { return e.Err }

type Handler func(ctx context.Context, t *Task, progress func(float32)) (Outcome, error)

type Kind struct {
	Name        string
	Concurrency int
	MaxAttempts int
	Timeout     time.Duration
	Handler     Handler
}

type Queue struct {
	db   *pgxpool.Pool
	bill *billing.Service
	log  *slog.Logger
	Poll time.Duration

	mu    sync.Mutex
	kinds map[string]*Kind
	wake  map[string]chan struct{}
}

func New(pool *pgxpool.Pool, bill *billing.Service, log *slog.Logger) *Queue {
	return &Queue{db: pool, bill: bill, log: log, Poll: 2 * time.Second, kinds: map[string]*Kind{}, wake: map[string]chan struct{}{}}
}

// DB is the pool the queue uses.
func (q *Queue) DB() *pgxpool.Pool { return q.db }

func (q *Queue) Register(k Kind) {
	if k.Concurrency <= 0 {
		k.Concurrency = 2
	}
	if k.MaxAttempts <= 0 {
		k.MaxAttempts = 3
	}
	if k.Timeout <= 0 {
		k.Timeout = 30 * time.Minute
	}
	q.mu.Lock()
	q.kinds[k.Name] = &k
	q.wake[k.Name] = make(chan struct{}, 1)
	q.mu.Unlock()
}

func newID() string {
	b := make([]byte, 8)
	rand.Read(b)
	return "t_" + hex.EncodeToString(b)
}

const taskCols = `id, user_id, kind, status, progress, input, result, coalesce(error, ''), coalesce(item, ''), quantity, bill_quantity, price_milli,
	credits_frozen, credits_used, attempts, cancel_requested, created_at, updated_at`

func scan(row pgx.Row) (*Task, error) {
	var t Task
	var result []byte
	err := row.Scan(&t.ID, &t.UserID, &t.Kind, &t.Status, &t.Progress, &t.Input, &result, &t.Error, &t.Item, &t.Quantity, &t.BillQuantity, &t.PriceMilli,
		&t.CreditsFrozen, &t.CreditsUsed, &t.Attempts, &t.CancelRequested, &t.CreatedAt, &t.UpdatedAt)
	if errors.Is(err, pgx.ErrNoRows) {
		return nil, ErrNotFound
	}
	if err != nil {
		return nil, err
	}
	if result != nil {
		t.Result = result
	}
	return &t, nil
}

// Enqueue freezes the cost of qty units of item (empty item = free) and queues the task.
func (q *Queue) Enqueue(ctx context.Context, userID int64, kind string, input any, item string, qty float64) (*Task, error) {
	q.mu.Lock()
	_, ok := q.kinds[kind]
	q.mu.Unlock()
	if !ok {
		return nil, fmt.Errorf("unknown task kind %q", kind)
	}
	raw, err := json.Marshal(input)
	if err != nil {
		return nil, err
	}
	id := newID()
	tx, err := q.db.Begin(ctx)
	if err != nil {
		return nil, err
	}
	defer tx.Rollback(ctx)
	var frozen, priceMilli int64
	var bill float64
	if item != "" {
		it, err := q.bill.Item(ctx, item)
		if err != nil {
			return nil, err
		}
		frozen, bill, err = q.bill.Freeze(ctx, tx, userID, it, qty, id)
		if err != nil {
			return nil, err
		}
		priceMilli = it.PriceMilli
	}
	t, err := scan(tx.QueryRow(ctx, `insert into tasks (id, user_id, kind, input, item, quantity, bill_quantity, price_milli, credits_frozen)
		values ($1, $2, $3, $4, nullif($5, ''), $6, $7, $8, $9) returning `+taskCols,
		id, userID, kind, raw, item, qty, bill, priceMilli, frozen))
	if err != nil {
		return nil, err
	}
	if err := tx.Commit(ctx); err != nil {
		return nil, err
	}
	q.poke(kind)
	return t, nil
}

func (q *Queue) poke(kind string) {
	q.mu.Lock()
	ch := q.wake[kind]
	q.mu.Unlock()
	if ch != nil {
		select {
		case ch <- struct{}{}:
		default:
		}
	}
}

// Get returns a task; userID 0 skips the owner check (admin).
func (q *Queue) Get(ctx context.Context, userID int64, id string) (*Task, error) {
	return scan(q.db.QueryRow(ctx, `select `+taskCols+` from tasks where id = $1 and ($2 = 0 or user_id = $2)`, id, userID))
}

func (q *Queue) List(ctx context.Context, status string, limit int) ([]*Task, error) {
	rows, err := q.db.Query(ctx, `select `+taskCols+` from tasks where $1 = '' or status = $1 order by created_at desc limit $2`, status, limit)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []*Task
	for rows.Next() {
		t, err := scan(rows)
		if err != nil {
			return nil, err
		}
		out = append(out, t)
	}
	return out, rows.Err()
}

// Cancel stops a task: a queued one ends at once with a full refund; a running one is asked to stop
// and is refunded when its worker notices (within about a second).
func (q *Queue) Cancel(ctx context.Context, userID int64, id string) (*Task, error) {
	tx, err := q.db.Begin(ctx)
	if err != nil {
		return nil, err
	}
	defer tx.Rollback(ctx)
	t, err := scan(tx.QueryRow(ctx, `select `+taskCols+` from tasks where id = $1 and ($2 = 0 or user_id = $2) for update`, id, userID))
	if err != nil {
		return nil, err
	}
	switch t.Status {
	case Queued:
		if err := q.finish(ctx, tx, t, Canceled, nil, "已取消，积分已退回", 0); err != nil {
			return nil, err
		}
	case Running:
		if _, err := tx.Exec(ctx, `update tasks set cancel_requested = true, updated_at = now() where id = $1`, id); err != nil {
			return nil, err
		}
	default:
		return t, nil
	}
	if err := tx.Commit(ctx); err != nil {
		return nil, err
	}
	return q.Get(ctx, 0, id)
}

// finish moves a task to a final state and settles its credits.
func (q *Queue) finish(ctx context.Context, tx pgx.Tx, t *Task, status string, result any, msg string, used int64) error {
	var raw []byte
	if result != nil {
		var err error
		if raw, err = json.Marshal(result); err != nil {
			return err
		}
	}
	unused := 0.0
	if status != Succeeded {
		used, unused = 0, t.Quantity
	}
	if err := q.bill.Settle(ctx, tx, t.UserID, t.ID, t.Item, t.CreditsFrozen, used, unused, msg); err != nil {
		return err
	}
	progress := t.Progress
	if status == Succeeded {
		progress = 1
	}
	_, err := tx.Exec(ctx, `update tasks set status = $2, result = $3, error = nullif($4, ''), credits_used = $5, progress = $6,
		finished_at = now(), updated_at = now() where id = $1`, t.ID, status, raw, msg, used, progress)
	return err
}

// Run starts the workers and blocks until ctx is done. Tasks left running by a previous process are queued again.
func (q *Queue) Run(ctx context.Context) {
	if _, err := q.db.Exec(ctx, `update tasks set status = 'queued', updated_at = now() where status = 'running'`); err != nil {
		q.log.Error("requeue stale tasks", "err", err)
	}
	q.mu.Lock()
	kinds := make([]*Kind, 0, len(q.kinds))
	for _, k := range q.kinds {
		kinds = append(kinds, k)
	}
	q.mu.Unlock()
	var wg sync.WaitGroup
	for _, k := range kinds {
		for i := 0; i < k.Concurrency; i++ {
			wg.Add(1)
			go func(k *Kind) {
				defer wg.Done()
				q.worker(ctx, k)
			}(k)
		}
	}
	wg.Wait()
}

func (q *Queue) worker(ctx context.Context, k *Kind) {
	q.mu.Lock()
	wake := q.wake[k.Name]
	q.mu.Unlock()
	for ctx.Err() == nil {
		t, err := q.claim(ctx, k.Name)
		if err != nil && ctx.Err() == nil {
			q.log.Error("claim task", "kind", k.Name, "err", err)
		}
		if t == nil {
			select {
			case <-ctx.Done():
			case <-wake:
			case <-time.After(q.Poll):
			}
			continue
		}
		q.execute(ctx, k, t)
	}
}

func (q *Queue) claim(ctx context.Context, kind string) (*Task, error) {
	t, err := scan(q.db.QueryRow(ctx, `update tasks set status = 'running', attempts = attempts + 1,
			started_at = coalesce(started_at, now()), updated_at = now()
		where id = (select id from tasks where status = 'queued' and kind = $1 and run_after <= now()
			order by created_at for update skip locked limit 1)
		returning `+taskCols, kind))
	if errors.Is(err, ErrNotFound) {
		return nil, nil
	}
	return t, err
}

func (q *Queue) execute(parent context.Context, k *Kind, t *Task) {
	ctx, cancel := context.WithTimeout(parent, k.Timeout)
	defer cancel()

	// Watch for a cancel request.
	var canceled bool
	var cmu sync.Mutex
	stop := make(chan struct{})
	go func() {
		tick := time.NewTicker(time.Second)
		defer tick.Stop()
		for {
			select {
			case <-stop:
				return
			case <-ctx.Done():
				return
			case <-tick.C:
				var req bool
				if err := q.db.QueryRow(parent, `select cancel_requested from tasks where id = $1`, t.ID).Scan(&req); err == nil && req {
					cmu.Lock()
					canceled = true
					cmu.Unlock()
					cancel()
					return
				}
			}
		}
	}()

	var last time.Time
	report := func(p float32) {
		if p < 0 {
			p = 0
		}
		if p > 0.99 {
			p = 0.99
		}
		if time.Since(last) < time.Second {
			return
		}
		last = time.Now()
		q.db.Exec(parent, `update tasks set progress = $2, updated_at = now() where id = $1 and status = 'running'`, t.ID, p)
	}

	out, err := safeRun(ctx, k.Handler, t, report)
	close(stop)
	cmu.Lock()
	wasCanceled := canceled
	cmu.Unlock()

	// Settle with the parent context so a timed-out run still records its outcome.
	sctx, scancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer scancel()
	if e := q.settle(sctx, k, t, out, err, wasCanceled); e != nil {
		q.log.Error("settle task", "task", t.ID, "err", e)
	}
}

func safeRun(ctx context.Context, h Handler, t *Task, report func(float32)) (out Outcome, err error) {
	defer func() {
		if r := recover(); r != nil {
			err = fmt.Errorf("panic: %v", r)
		}
	}()
	return h(ctx, t, report)
}

func (q *Queue) settle(ctx context.Context, k *Kind, t *Task, out Outcome, runErr error, canceled bool) error {
	tx, err := q.db.Begin(ctx)
	if err != nil {
		return err
	}
	defer tx.Rollback(ctx)
	cur, err := scan(tx.QueryRow(ctx, `select `+taskCols+` from tasks where id = $1 for update`, t.ID))
	if err != nil {
		return err
	}
	switch {
	case canceled || (runErr != nil && cur.CancelRequested):
		err = q.finish(ctx, tx, cur, Canceled, nil, "已取消，积分已退回", 0)
	case runErr == nil:
		err = q.finish(ctx, tx, cur, Succeeded, out.Result, "", q.usedCredits(ctx, cur, out.UsedQty))
	default:
		var retry *Retryable
		if errors.As(runErr, &retry) && cur.Attempts < k.MaxAttempts {
			delay := time.Duration(10*math.Pow(3, float64(cur.Attempts-1))) * time.Second
			q.log.Warn("task retry", "task", cur.ID, "attempt", cur.Attempts, "err", runErr)
			_, err = tx.Exec(ctx, `update tasks set status = 'queued', run_after = now() + $2::interval, updated_at = now() where id = $1`,
				cur.ID, fmt.Sprintf("%d seconds", int(delay.Seconds())))
			break
		}
		msg := "处理失败，积分已退回"
		var ue *UserError
		if errors.As(runErr, &ue) {
			msg = ue.Msg + "，积分已退回"
		} else if errors.Is(runErr, context.DeadlineExceeded) {
			msg = "处理超时，积分已退回"
		}
		q.log.Error("task failed", "task", cur.ID, "kind", cur.Kind, "err", runErr)
		err = q.finish(ctx, tx, cur, Failed, nil, msg, 0)
	}
	if err != nil {
		return err
	}
	return tx.Commit(ctx)
}

// usedCredits: the billable units shrink by what was not used; the price is the one frozen at submit time.
func (q *Queue) usedCredits(ctx context.Context, t *Task, usedQty float64) int64 {
	if t.CreditsFrozen == 0 || t.Item == "" {
		return 0
	}
	if usedQty < 0 || usedQty > t.Quantity {
		usedQty = t.Quantity
	}
	bill := math.Max(0, t.BillQuantity-(t.Quantity-usedQty))
	var it billing.Item
	if cur, err := q.bill.Item(ctx, t.Item); err == nil {
		it = cur // unit rules (round up, minimum) as they are now
	}
	it.PriceMilli = t.PriceMilli // price as it was when submitted
	c := it.Cost(bill)
	if c > t.CreditsFrozen {
		c = t.CreditsFrozen
	}
	return c
}
