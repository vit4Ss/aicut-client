// aicut-server: the AICut backend (client API under /v1, admin console under /admin).
//
//	aicut-server serve                              run the server (default)
//	aicut-server migrate                            apply database migrations and exit
//	aicut-server admin-create -username NAME        create an admin; password from AICUT_ADMIN_PASSWORD or stdin
//	aicut-server user-create -name NAME [-credits N] create a user and print an access token
//
// Settings come from the environment, see internal/config and deploy/.env.example.
package main

import (
	"bufio"
	"context"
	"errors"
	"flag"
	"fmt"
	"log/slog"
	"net/http"
	"os"
	"os/signal"
	"path/filepath"
	"strings"
	"syscall"
	"time"
	_ "time/tzdata" // Asia/Shanghai in a minimal container

	"github.com/jackc/pgx/v5/pgxpool"

	"aicut/server/internal/accounts"
	"aicut/server/internal/admin"
	"aicut/server/internal/api"
	"aicut/server/internal/billing"
	"aicut/server/internal/config"
	"aicut/server/internal/db"
	"aicut/server/internal/providers"
	"aicut/server/internal/releases"
	"aicut/server/internal/secrets"
	"aicut/server/internal/tasks"
	"aicut/server/internal/vendors"
)

var version = "dev"

func main() {
	cmd, args := "serve", os.Args[1:]
	if len(args) > 0 && !strings.HasPrefix(args[0], "-") {
		cmd, args = args[0], args[1:]
	}
	cfg, err := config.FromEnv()
	if err != nil && cmd != "version" {
		fatal(err)
	}
	level := slog.LevelInfo
	if cfg.LogLevel == "debug" {
		level = slog.LevelDebug
	}
	log := slog.New(slog.NewJSONHandler(os.Stdout, &slog.HandlerOptions{Level: level}))

	switch cmd {
	case "serve":
		err = serve(cfg, log)
	case "migrate":
		err = withDB(cfg, func(ctx context.Context, pool *pgxpool.Pool) error { return nil })
	case "admin-create":
		err = adminCreate(cfg, args)
	case "user-create":
		err = userCreate(cfg, args)
	case "release-token":
		err = releaseToken(cfg)
	case "version":
		fmt.Println(version)
	default:
		err = fmt.Errorf("unknown command %q (serve, migrate, admin-create, user-create, release-token, version)", cmd)
	}
	if err != nil {
		fatal(err)
	}
}

func fatal(err error) {
	fmt.Fprintln(os.Stderr, "aicut-server:", err)
	os.Exit(1)
}

func withDB(cfg config.Config, f func(context.Context, *pgxpool.Pool) error) error {
	ctx := context.Background()
	pool, err := db.Open(ctx, cfg.DatabaseURL)
	if err != nil {
		return fmt.Errorf("database: %w", err)
	}
	defer pool.Close()
	if err := db.Migrate(ctx, pool); err != nil {
		return err
	}
	return f(ctx, pool)
}

func serve(cfg config.Config, log *slog.Logger) error {
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()

	pool, err := db.Open(ctx, cfg.DatabaseURL)
	if err != nil {
		return fmt.Errorf("database: %w", err)
	}
	defer pool.Close()
	if err := db.Migrate(ctx, pool); err != nil {
		return err
	}

	rec := providers.DBRecorder{DB: pool, Log: log}
	bill := billing.New(pool)
	queue := tasks.New(pool, bill, log)
	// Task kinds (AI 分析, AI 生成) are registered here as they are built.
	var box *secrets.Box
	if cfg.SecretKey == "" {
		log.Warn("AICUT_SECRET_KEY is not set: provider keys can't be saved or used (generate one with: openssl rand -base64 32)")
	} else {
		key, err := secrets.ParseKey(cfg.SecretKey)
		if err != nil {
			return err
		}
		if box, err = secrets.New(key); err != nil {
			return err
		}
	}
	if ignored := config.Ignored(); len(ignored) > 0 {
		log.Warn("ignored: provider keys and addresses are set in the admin console (服务商) now", "env", ignored)
	}
	vend := vendors.New(pool, box, rec)

	apiSrv := api.New(pool, bill, queue, vend, log)
	rel := &releases.Store{DB: pool, Dir: filepath.Join(cfg.DataDir, "releases"), Log: log, PublicURL: cfg.PublicURL}
	adm := &admin.Admin{DB: pool, Bill: bill, Queue: queue, Log: log, Secure: cfg.SecureCookies(), Vendors: vend, Releases: rel}

	mux := http.NewServeMux()
	mux.Handle("/admin", adm.Handler())
	mux.Handle("/admin/", adm.Handler())
	mux.Handle("/v1/app/", rel.Handler())
	mux.Handle("/download", rel.Handler())
	mux.Handle("/download/", rel.Handler())
	mux.Handle("/", apiSrv.Handler())

	srv := &http.Server{
		Addr:              cfg.Listen,
		Handler:           api.Logged(log, mux),
		ReadHeaderTimeout: 10 * time.Second,
		ReadTimeout:       5 * time.Minute, // uploads of key frames for AI 分析
		WriteTimeout:      5 * time.Minute,
		IdleTimeout:       2 * time.Minute,
	}
	go queue.Run(ctx)
	go func() {
		<-ctx.Done()
		sctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
		defer cancel()
		srv.Shutdown(sctx)
	}()
	status := []any{"addr", cfg.Listen, "version", version}
	if list, err := vend.List(ctx); err == nil {
		for _, v := range list {
			status = append(status, v.Name, v.Status())
		}
	}
	log.Info("listening", status...)
	if err := srv.ListenAndServe(); err != nil && !errors.Is(err, http.ErrServerClosed) {
		return err
	}
	return nil
}

func adminCreate(cfg config.Config, args []string) error {
	fs := flag.NewFlagSet("admin-create", flag.ExitOnError)
	username := fs.String("username", "", "admin user name")
	fs.Parse(args)
	pass := os.Getenv("AICUT_ADMIN_PASSWORD")
	if pass == "" {
		fmt.Fprint(os.Stderr, "password: ")
		line, err := bufio.NewReader(os.Stdin).ReadString('\n')
		if err != nil && line == "" {
			return err
		}
		pass = strings.TrimRight(line, "\r\n")
	}
	return withDB(cfg, func(ctx context.Context, pool *pgxpool.Pool) error {
		if err := admin.CreateAdmin(ctx, pool, *username, pass); err != nil {
			return err
		}
		fmt.Println("admin ready:", *username)
		return nil
	})
}

// releaseToken makes a new upload token for CI (the old one stops working) and prints only the token, so it
// can be piped straight into a secret store.
func releaseToken(cfg config.Config) error {
	return withDB(cfg, func(ctx context.Context, pool *pgxpool.Pool) error {
		tok, err := (&releases.Store{DB: pool}).RotateToken(ctx)
		if err != nil {
			return err
		}
		fmt.Println(tok)
		return nil
	})
}

func userCreate(cfg config.Config, args []string) error {
	fs := flag.NewFlagSet("user-create", flag.ExitOnError)
	name := fs.String("name", "", "user name, e.g. the shop")
	credits := fs.Int64("credits", -1, "starting credits (-1 = signup bonus)")
	fs.Parse(args)
	return withDB(cfg, func(ctx context.Context, pool *pgxpool.Pool) error {
		u, err := accounts.Create(ctx, pool, *name, *credits, "命令行创建")
		if err != nil {
			return err
		}
		tok, err := accounts.NewToken(ctx, pool, u.ID, "命令行创建")
		if err != nil {
			return err
		}
		fmt.Printf("user %d (%s), credits %d\naccess token (shown once): %s\n", u.ID, u.Name, u.Credits, tok)
		return nil
	})
}
