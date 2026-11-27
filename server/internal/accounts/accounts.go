// Package accounts: users and their access tokens. Tokens are random, shown once, stored as SHA-256.
package accounts

import (
	"context"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"errors"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"

	"aicut/server/internal/billing"
)

var (
	ErrUnauthorized = errors.New("unauthorized")
	ErrDisabled     = errors.New("account disabled")
	ErrNotFound     = errors.New("not found")
)

type User struct {
	ID          int64
	Name        string
	Phone       string
	Plan        string
	PlanExpires *time.Time
	Credits     int64
	Frozen      int64
	Disabled    bool
	Note        string
	CreatedAt   time.Time
}

const userCols = `id, name, coalesce(phone, ''), plan, plan_expires, credits, frozen, disabled, note, created_at`

func scanUser(row pgx.Row) (User, error) {
	var u User
	err := row.Scan(&u.ID, &u.Name, &u.Phone, &u.Plan, &u.PlanExpires, &u.Credits, &u.Frozen, &u.Disabled, &u.Note, &u.CreatedAt)
	if errors.Is(err, pgx.ErrNoRows) {
		return u, ErrNotFound
	}
	return u, err
}

// Create adds a user. credits < 0 gives the signup bonus from settings.
func Create(ctx context.Context, pool *pgxpool.Pool, name string, credits int64, note string) (User, error) {
	if name == "" {
		return User{}, errors.New("名称不能为空")
	}
	tx, err := pool.Begin(ctx)
	if err != nil {
		return User{}, err
	}
	defer tx.Rollback(ctx)
	var id int64
	if err := tx.QueryRow(ctx, `insert into users (name, note) values ($1, $2) returning id`, name, note).Scan(&id); err != nil {
		return User{}, err
	}
	kind, why := "adjust", "开户"
	if credits < 0 {
		credits = billing.GetSetting[int64](ctx, tx, "signup_bonus", 0)
		kind, why = "signup", "新用户赠送"
	}
	if err := billing.Grant(ctx, tx, id, credits, kind, why); err != nil {
		return User{}, err
	}
	if err := tx.Commit(ctx); err != nil {
		return User{}, err
	}
	return Get(ctx, pool, id)
}

func Get(ctx context.Context, pool *pgxpool.Pool, id int64) (User, error) {
	return scanUser(pool.QueryRow(ctx, `select `+userCols+` from users where id = $1`, id))
}

// List finds users by name, phone or id ("" = newest first).
func List(ctx context.Context, pool *pgxpool.Pool, q string, limit int) ([]User, error) {
	rows, err := pool.Query(ctx, `select `+userCols+` from users
		where $1 = '' or name ilike '%' || $1 || '%' or phone like '%' || $1 || '%' or id::text = $1
		order by id desc limit $2`, q, limit)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []User
	for rows.Next() {
		u, err := scanUser(rows)
		if err != nil {
			return nil, err
		}
		out = append(out, u)
	}
	return out, rows.Err()
}

func SetDisabled(ctx context.Context, pool *pgxpool.Pool, id int64, disabled bool) error {
	_, err := pool.Exec(ctx, `update users set disabled = $2 where id = $1`, id, disabled)
	return err
}

func SetPlan(ctx context.Context, pool *pgxpool.Pool, id int64, plan string, expires *time.Time) error {
	_, err := pool.Exec(ctx, `update users set plan = $2, plan_expires = $3 where id = $1`, id, plan, expires)
	return err
}

func hash(token string) []byte {
	h := sha256.Sum256([]byte(token))
	return h[:]
}

// NewToken makes an access token for the user; the plain token is returned only here.
func NewToken(ctx context.Context, pool *pgxpool.Pool, userID int64, label string) (string, error) {
	b := make([]byte, 32)
	if _, err := rand.Read(b); err != nil {
		return "", err
	}
	tok := "ak_" + base64.RawURLEncoding.EncodeToString(b)
	_, err := pool.Exec(ctx, `insert into access_tokens (user_id, token_hash, label) values ($1, $2, $3)`, userID, hash(tok), label)
	return tok, err
}

// Authenticate maps a bearer token to its user.
func Authenticate(ctx context.Context, pool *pgxpool.Pool, token string) (User, error) {
	if token == "" {
		return User{}, ErrUnauthorized
	}
	var tid int64
	var u User
	err := pool.QueryRow(ctx, `select t.id, u.id, u.name, coalesce(u.phone, ''), u.plan, u.plan_expires, u.credits, u.frozen, u.disabled, u.note, u.created_at
		from access_tokens t join users u on u.id = t.user_id
		where t.token_hash = $1 and t.revoked_at is null`, hash(token)).
		Scan(&tid, &u.ID, &u.Name, &u.Phone, &u.Plan, &u.PlanExpires, &u.Credits, &u.Frozen, &u.Disabled, &u.Note, &u.CreatedAt)
	if errors.Is(err, pgx.ErrNoRows) {
		return User{}, ErrUnauthorized
	}
	if err != nil {
		return User{}, err
	}
	if u.Disabled {
		return u, ErrDisabled
	}
	// At most one write per token every 10 minutes.
	pool.Exec(ctx, `update access_tokens set last_used_at = now()
		where id = $1 and (last_used_at is null or last_used_at < now() - interval '10 minutes')`, tid)
	return u, nil
}

type Token struct {
	ID         int64
	Label      string
	CreatedAt  time.Time
	LastUsedAt *time.Time
	RevokedAt  *time.Time
}

func Tokens(ctx context.Context, pool *pgxpool.Pool, userID int64) ([]Token, error) {
	rows, err := pool.Query(ctx, `select id, label, created_at, last_used_at, revoked_at from access_tokens where user_id = $1 order by id desc`, userID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []Token
	for rows.Next() {
		var t Token
		if err := rows.Scan(&t.ID, &t.Label, &t.CreatedAt, &t.LastUsedAt, &t.RevokedAt); err != nil {
			return nil, err
		}
		out = append(out, t)
	}
	return out, rows.Err()
}

func RevokeToken(ctx context.Context, pool *pgxpool.Pool, userID, tokenID int64) error {
	_, err := pool.Exec(ctx, `update access_tokens set revoked_at = now() where id = $1 and user_id = $2 and revoked_at is null`, tokenID, userID)
	return err
}

type LedgerEntry struct {
	ID           int64
	Kind         string
	Amount       int64
	BalanceAfter int64
	Item         string
	Quantity     float64
	TaskID       string
	Note         string
	CreatedAt    time.Time
}

func Ledger(ctx context.Context, pool *pgxpool.Pool, userID int64, limit int) ([]LedgerEntry, error) {
	rows, err := pool.Query(ctx, `select id, kind, amount, balance_after, coalesce(item, ''), coalesce(quantity, 0), coalesce(task_id, ''), note, created_at
		from credit_ledger where user_id = $1 order by id desc limit $2`, userID, limit)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []LedgerEntry
	for rows.Next() {
		var e LedgerEntry
		if err := rows.Scan(&e.ID, &e.Kind, &e.Amount, &e.BalanceAfter, &e.Item, &e.Quantity, &e.TaskID, &e.Note, &e.CreatedAt); err != nil {
			return nil, err
		}
		out = append(out, e)
	}
	return out, rows.Err()
}
