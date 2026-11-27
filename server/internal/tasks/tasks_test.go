package tasks_test

import (
	"context"
	"errors"
	"io"
	"log/slog"
	"testing"
	"time"

	"aicut/server/internal/accounts"
	"aicut/server/internal/billing"
	"aicut/server/internal/dbtest"
	"aicut/server/internal/tasks"
)

type run struct {
	out tasks.Outcome
	err error
}

func setup(t *testing.T) (context.Context, *tasks.Queue, *billing.Service, accounts.User, chan run, chan struct{}) {
	pool := dbtest.New(t)
	ctx, cancel := context.WithCancel(context.Background())
	t.Cleanup(cancel)
	bill := billing.New(pool)
	q := tasks.New(pool, bill, slog.New(slog.NewTextHandler(io.Discard, nil)))
	q.Poll = 50 * time.Millisecond
	results := make(chan run, 4)
	started := make(chan struct{}, 4)
	q.Register(tasks.Kind{Name: "test", Concurrency: 1, MaxAttempts: 2, Timeout: 5 * time.Second,
		Handler: func(ctx context.Context, tk *tasks.Task, progress func(float32)) (tasks.Outcome, error) {
			started <- struct{}{}
			progress(0.5)
			select {
			case r := <-results:
				return r.out, r.err
			case <-ctx.Done():
				return tasks.Outcome{}, ctx.Err()
			}
		}})
	u, err := accounts.Create(ctx, pool, "店铺", 100, "")
	if err != nil {
		t.Fatal(err)
	}
	return ctx, q, bill, u, results, started
}

func wait(t *testing.T, ctx context.Context, q *tasks.Queue, id, status string) *tasks.Task {
	t.Helper()
	deadline := time.Now().Add(5 * time.Second)
	for time.Now().Before(deadline) {
		tk, err := q.Get(ctx, 0, id)
		if err != nil {
			t.Fatal(err)
		}
		if tk.Status == status {
			return tk
		}
		time.Sleep(20 * time.Millisecond)
	}
	tk, _ := q.Get(ctx, 0, id)
	t.Fatalf("task %s: status %s, want %s", id, tk.Status, status)
	return nil
}

func TestSucceedChargesWhatWasUsed(t *testing.T) {
	ctx, q, _, u, results, started := setup(t)
	go q.Run(ctx)
	// AI 分析: 1 credit per started minute. 4.5 minutes asked → 5 frozen.
	tk, err := q.Enqueue(ctx, u.ID, "test", map[string]any{"x": 1}, "analyze", 4.5)
	if err != nil {
		t.Fatal(err)
	}
	if tk.CreditsFrozen != 5 || tk.Status != tasks.Queued {
		t.Fatalf("enqueued %+v", tk)
	}
	<-started
	wait(t, ctx, q, tk.ID, tasks.Running)
	// Actually 2.2 minutes of video → 3 credits used, 2 back.
	results <- run{out: tasks.Outcome{Result: map[string]any{"segments": 3}, UsedQty: 2.2}}
	done := wait(t, ctx, q, tk.ID, tasks.Succeeded)
	if done.CreditsUsed != 3 || done.Progress != 1 || string(done.Result) == "" {
		t.Fatalf("done %+v", done)
	}
	checkUser(t, ctx, q, u.ID, 97, 0)
}

func TestFailureRefundsAndRetries(t *testing.T) {
	ctx, q, _, u, results, started := setup(t)
	go q.Run(ctx)
	tk, err := q.Enqueue(ctx, u.ID, "test", nil, "analyze", 2)
	if err != nil {
		t.Fatal(err)
	}
	<-started
	checkUser(t, ctx, q, u.ID, 98, 2)
	results <- run{err: &tasks.UserError{Msg: "视频读不出来"}}
	failed := wait(t, ctx, q, tk.ID, tasks.Failed)
	if failed.Error != "视频读不出来，积分已退回" || failed.CreditsUsed != 0 {
		t.Fatalf("failed %+v", failed)
	}
	checkUser(t, ctx, q, u.ID, 100, 0)

	// A retryable error queues the task again (with a delay) instead of failing it.
	tk2, _ := q.Enqueue(ctx, u.ID, "test", nil, "analyze", 1)
	<-started
	results <- run{err: &tasks.Retryable{Err: errors.New("busy")}}
	again := wait(t, ctx, q, tk2.ID, tasks.Queued)
	if again.Attempts != 1 || again.CreditsFrozen != 1 {
		t.Fatalf("retry %+v", again)
	}
}

func TestCancel(t *testing.T) {
	ctx, q, _, u, _, started := setup(t)
	// Queued (no workers yet): cancel ends it at once with a refund.
	tk, err := q.Enqueue(ctx, u.ID, "test", nil, "analyze", 3)
	if err != nil {
		t.Fatal(err)
	}
	checkUser(t, ctx, q, u.ID, 97, 3)
	c, err := q.Cancel(ctx, u.ID, tk.ID)
	if err != nil || c.Status != tasks.Canceled {
		t.Fatalf("cancel queued: %+v %v", c, err)
	}
	checkUser(t, ctx, q, u.ID, 100, 0)
	// Someone else's task is not found.
	if _, err := q.Cancel(ctx, u.ID+999, tk.ID); !errors.Is(err, tasks.ErrNotFound) {
		t.Fatalf("other user: %v", err)
	}

	// Running: the worker notices within a second and refunds.
	go q.Run(ctx)
	tk2, _ := q.Enqueue(ctx, u.ID, "test", nil, "analyze", 2)
	<-started
	wait(t, ctx, q, tk2.ID, tasks.Running)
	if _, err := q.Cancel(ctx, u.ID, tk2.ID); err != nil {
		t.Fatal(err)
	}
	wait(t, ctx, q, tk2.ID, tasks.Canceled)
	checkUser(t, ctx, q, u.ID, 100, 0)
}

func TestNotEnoughCredits(t *testing.T) {
	ctx, q, _, u, _, _ := setup(t)
	var ins *billing.InsufficientError
	if _, err := q.Enqueue(ctx, u.ID, "test", nil, "analyze", 500); !errors.As(err, &ins) {
		t.Fatalf("want insufficient, got %v", err)
	}
	list, _ := q.List(ctx, "", 10)
	if len(list) != 0 {
		t.Fatalf("task created despite no credits: %d", len(list))
	}
}

func checkUser(t *testing.T, ctx context.Context, q *tasks.Queue, id int64, credits, frozen int64) {
	t.Helper()
	pool := q.DB()
	u, err := accounts.Get(ctx, pool, id)
	if err != nil {
		t.Fatal(err)
	}
	if u.Credits != credits || u.Frozen != frozen {
		t.Fatalf("credits %d frozen %d, want %d / %d", u.Credits, u.Frozen, credits, frozen)
	}
}
