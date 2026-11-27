// Package providers records every call to an outside service (TikHub, Pexels, models) with its cost,
// for the admin cost page. Calls carry the user from the request context.
package providers

import (
	"context"
	"log/slog"
	"time"

	"github.com/jackc/pgx/v5/pgxpool"
)

type Call struct {
	Provider string
	Endpoint string
	UserID   int64
	TaskID   string
	Status   int
	OK       bool
	Duration time.Duration
	CostUSD  float64
}

type Recorder interface {
	Record(ctx context.Context, c Call)
}

type ctxKey int

const (
	userKey ctxKey = iota
	taskKey
)

func WithUser(ctx context.Context, id int64) context.Context {
	return context.WithValue(ctx, userKey, id)
}
func WithTask(ctx context.Context, id string) context.Context {
	return context.WithValue(ctx, taskKey, id)
}

func UserFrom(ctx context.Context) int64 {
	id, _ := ctx.Value(userKey).(int64)
	return id
}

func TaskFrom(ctx context.Context) string {
	id, _ := ctx.Value(taskKey).(string)
	return id
}

type DBRecorder struct {
	DB  *pgxpool.Pool
	Log *slog.Logger
}

func (r DBRecorder) Record(ctx context.Context, c Call) {
	if c.UserID == 0 {
		c.UserID = UserFrom(ctx)
	}
	if c.TaskID == "" {
		c.TaskID = TaskFrom(ctx)
	}
	_, err := r.DB.Exec(context.WithoutCancel(ctx), `insert into provider_calls (provider, endpoint, user_id, task_id, http_status, ok, duration_ms, cost_usd)
		values ($1, $2, nullif($3, 0::bigint), nullif($4, ''), $5, $6, $7, $8)`,
		c.Provider, c.Endpoint, c.UserID, c.TaskID, c.Status, c.OK, c.Duration.Milliseconds(), c.CostUSD)
	if err != nil && r.Log != nil {
		r.Log.Error("record provider call", "provider", c.Provider, "err", err)
	}
}

// Nop drops records (tests).
type Nop struct{}

func (Nop) Record(context.Context, Call) {}
