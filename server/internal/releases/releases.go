// Package releases keeps the client installers for the in-app updater.
//
// CI uploads every Windows build with the release token; it lands on the beta channel (内测版). The admin
// promotes a build to stable (正式版) in the console. Clients ask GET /v1/app/update and download the
// installer over HTTPS, checking its SHA-256 before they run it. Files live under Dir/<os>/<version>/.
package releases

import (
	"context"
	"crypto/rand"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"os"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
	"time"

	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"
)

const (
	Stable    = "stable"
	Beta      = "beta"
	DefaultOS = "windows-x64"
	// beta builds kept per OS; older ones and their files go when a new one arrives
	keepBeta = 8
	// MaxUpload caps one installer.
	MaxUpload = 1 << 30
	tokenKey  = "release_token"
)

type Release struct {
	ID          int64     `json:"id"`
	Version     string    `json:"version"`
	OS          string    `json:"os"`
	Channel     string    `json:"channel"`
	File        string    `json:"file"`
	Size        int64     `json:"size"`
	SHA256      string    `json:"sha256"`
	Commit      string    `json:"commit"`
	Notes       string    `json:"notes"`
	Withdrawn   bool      `json:"withdrawn"`
	CreatedAt   time.Time `json:"created_at"`
	PublishedAt time.Time `json:"published_at"`
}

type Store struct {
	DB  *pgxpool.Pool
	Dir string
	Log *slog.Logger
	// PublicURL is the base of the download links handed to clients; empty = links relative to the server.
	PublicURL string
}

// BadRequest is an upload or change that can't be done as asked; its text is shown as is.
type BadRequest struct{ Msg string }

func (e *BadRequest) Error() string { return e.Msg }

func bad(format string, a ...any) error { return &BadRequest{fmt.Sprintf(format, a...)} }

// ---- versions

type Version [3]int

var versionRe = regexp.MustCompile(`^v?(\d{1,6})\.(\d{1,6})\.(\d{1,6})$`)

// ParseVersion reads "0.12.57" (a leading v is allowed). Anything else is not a version.
func ParseVersion(s string) (Version, bool) {
	m := versionRe.FindStringSubmatch(strings.TrimSpace(s))
	if m == nil {
		return Version{}, false
	}
	var v Version
	for i := range 3 {
		v[i], _ = strconv.Atoi(m[i+1])
	}
	return v, true
}

func (v Version) Less(o Version) bool {
	for i := range 3 {
		if v[i] != o[i] {
			return v[i] < o[i]
		}
	}
	return false
}

func (v Version) String() string { return fmt.Sprintf("%d.%d.%d", v[0], v[1], v[2]) }

var (
	osRe   = regexp.MustCompile(`^[a-z0-9]{2,16}-[a-z0-9]{2,16}$`)
	fileRe = regexp.MustCompile(`^[A-Za-z0-9][A-Za-z0-9._-]{0,120}\.(exe|msi|zip)$`)
)

// ---- queries

const cols = `id, version, os, channel, file, size, sha256, commit, notes, withdrawn, created_at, published_at`

func scan(row pgx.Row) (Release, error) {
	var r Release
	err := row.Scan(&r.ID, &r.Version, &r.OS, &r.Channel, &r.File, &r.Size, &r.SHA256, &r.Commit, &r.Notes,
		&r.Withdrawn, &r.CreatedAt, &r.PublishedAt)
	return r, err
}

func (s *Store) List(ctx context.Context) ([]Release, error) {
	rows, err := s.DB.Query(ctx, `select `+cols+` from releases
		order by os, v_major desc, v_minor desc, v_patch desc limit 300`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []Release{}
	for rows.Next() {
		r, err := scan(rows)
		if err != nil {
			return nil, err
		}
		out = append(out, r)
	}
	return out, rows.Err()
}

// Latest is the newest release a client on channel may install: stable sees only stable builds, beta sees
// both. Nil when there is none.
func (s *Store) Latest(ctx context.Context, osName, channel string) (*Release, error) {
	chans := []string{Stable}
	if channel == Beta {
		chans = append(chans, Beta)
	}
	r, err := scan(s.DB.QueryRow(ctx, `select `+cols+` from releases
		where os = $1 and not withdrawn and channel = any($2)
		order by v_major desc, v_minor desc, v_patch desc limit 1`, osName, chans))
	if errors.Is(err, pgx.ErrNoRows) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	return &r, nil
}

// ByVersion finds a release that may be downloaded (not withdrawn).
func (s *Store) ByVersion(ctx context.Context, osName, version string) (*Release, error) {
	r, err := scan(s.DB.QueryRow(ctx, `select `+cols+` from releases where os = $1 and version = $2 and not withdrawn`,
		osName, version))
	if errors.Is(err, pgx.ErrNoRows) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	return &r, nil
}

// Path is where a release's file is on disk.
func (s *Store) Path(r Release) string { return filepath.Join(s.Dir, r.OS, r.Version, r.File) }

type Meta struct {
	Version string
	OS      string
	Channel string
	Commit  string
	Notes   string
}

// Save stores an uploaded installer. Uploading a version again replaces it (a re-run CI job).
func (s *Store) Save(ctx context.Context, m Meta, file string, body io.Reader) (Release, error) {
	v, ok := ParseVersion(m.Version)
	if !ok {
		return Release{}, bad("版本号要写成 0.12.3 这样的三段数字，收到的是 %q", m.Version)
	}
	if m.OS == "" {
		m.OS = DefaultOS
	}
	if !osRe.MatchString(m.OS) {
		return Release{}, bad("系统写成 windows-x64 这样，收到的是 %q", m.OS)
	}
	if m.Channel == "" {
		m.Channel = Beta
	}
	if m.Channel != Stable && m.Channel != Beta {
		return Release{}, bad("通道只能是 stable 或 beta")
	}
	file = filepath.Base(strings.ReplaceAll(file, `\`, "/"))
	if file == "." || file == "/" || file == "" {
		file = "AICut-Setup-" + v.String() + ".exe"
	}
	if !fileRe.MatchString(file) {
		return Release{}, bad("文件名只能有字母、数字、点、横线，后缀 .exe / .msi / .zip：%q", file)
	}
	if len(m.Notes) > 8000 {
		m.Notes = m.Notes[:8000]
	}
	if len(m.Commit) > 64 {
		m.Commit = m.Commit[:64]
	}
	version := v.String()

	if err := os.MkdirAll(s.Dir, 0o755); err != nil {
		return Release{}, fmt.Errorf("release dir: %w", err)
	}
	tmp, err := os.CreateTemp(s.Dir, ".upload-*")
	if err != nil {
		return Release{}, fmt.Errorf("release dir: %w", err)
	}
	defer os.Remove(tmp.Name()) // a no-op once renamed
	h := sha256.New()
	n, err := io.Copy(io.MultiWriter(tmp, h), io.LimitReader(body, MaxUpload+1))
	if err == nil {
		err = tmp.Sync()
	}
	if cerr := tmp.Close(); err == nil {
		err = cerr
	}
	if err != nil {
		return Release{}, fmt.Errorf("upload: %w", err)
	}
	if n == 0 {
		return Release{}, bad("文件是空的")
	}
	if n > MaxUpload {
		return Release{}, bad("文件太大了（上限 1 GB）")
	}
	sum := hex.EncodeToString(h.Sum(nil))

	dir := filepath.Join(s.Dir, m.OS, version)
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return Release{}, err
	}
	var oldFile string
	if err := s.DB.QueryRow(ctx, `select file from releases where os = $1 and version = $2`, m.OS, version).Scan(&oldFile); err != nil &&
		!errors.Is(err, pgx.ErrNoRows) {
		return Release{}, err
	}
	if err := os.Rename(tmp.Name(), filepath.Join(dir, file)); err != nil {
		return Release{}, err
	}
	r, err := scan(s.DB.QueryRow(ctx, `insert into releases
		(version, v_major, v_minor, v_patch, os, channel, file, size, sha256, commit, notes)
		values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
		on conflict (os, version) do update set
			-- a re-run CI job must not take a build off 正式版
			channel = case when releases.channel = 'stable' then 'stable' else excluded.channel end, file = excluded.file,
			size = excluded.size, sha256 = excluded.sha256, commit = excluded.commit, notes = excluded.notes,
			withdrawn = false, created_at = now(), published_at = now()
		returning `+cols, version, v[0], v[1], v[2], m.OS, m.Channel, file, n, sum, m.Commit, m.Notes))
	if err != nil {
		return Release{}, err
	}
	if oldFile != "" && oldFile != file {
		os.Remove(filepath.Join(dir, oldFile))
	}
	if err := s.prune(ctx, m.OS); err != nil && s.Log != nil {
		s.Log.Warn("releases prune", "err", err)
	}
	return r, nil
}

// prune removes beta builds beyond the newest keepBeta.
func (s *Store) prune(ctx context.Context, osName string) error {
	rows, err := s.DB.Query(ctx, `select `+cols+` from releases where os = $1 and channel = 'beta'
		order by v_major desc, v_minor desc, v_patch desc offset $2`, osName, keepBeta)
	if err != nil {
		return err
	}
	var old []Release
	for rows.Next() {
		r, err := scan(rows)
		if err != nil {
			rows.Close()
			return err
		}
		old = append(old, r)
	}
	rows.Close()
	for _, r := range old {
		if err := s.Delete(ctx, r.ID); err != nil {
			return err
		}
	}
	return nil
}

// Change is what the admin may edit on a release; nil fields stay as they are.
type Change struct {
	Channel   *string `json:"channel"`
	Notes     *string `json:"notes"`
	Withdrawn *bool   `json:"withdrawn"`
}

func (s *Store) Update(ctx context.Context, id int64, c Change) (Release, error) {
	if c.Channel != nil && *c.Channel != Stable && *c.Channel != Beta {
		return Release{}, bad("通道只能是 stable 或 beta")
	}
	if c.Notes != nil && len(*c.Notes) > 8000 {
		return Release{}, bad("更新说明太长了")
	}
	r, err := scan(s.DB.QueryRow(ctx, `update releases set
			published_at = case when $2::text is not null and $2::text <> channel then now() else published_at end,
			channel = coalesce($2, channel), notes = coalesce($3, notes), withdrawn = coalesce($4, withdrawn)
		where id = $1 returning `+cols, id, c.Channel, c.Notes, c.Withdrawn))
	if errors.Is(err, pgx.ErrNoRows) {
		return Release{}, bad("没有这个版本")
	}
	return r, err
}

// Delete removes a release and its file.
func (s *Store) Delete(ctx context.Context, id int64) error {
	r, err := scan(s.DB.QueryRow(ctx, `delete from releases where id = $1 returning `+cols, id))
	if errors.Is(err, pgx.ErrNoRows) {
		return bad("没有这个版本")
	}
	if err != nil {
		return err
	}
	if err := os.Remove(s.Path(r)); err != nil && !errors.Is(err, os.ErrNotExist) && s.Log != nil {
		s.Log.Warn("releases: remove file", "err", err)
	}
	os.Remove(filepath.Dir(s.Path(r))) // only if empty
	return nil
}

// ---- the upload token (CI)

// RotateToken makes a new upload token and returns it; only its hash is kept, the old one stops working.
func (s *Store) RotateToken(ctx context.Context) (string, error) {
	b := make([]byte, 32)
	if _, err := rand.Read(b); err != nil {
		return "", err
	}
	tok := "rk_" + base64.RawURLEncoding.EncodeToString(b)
	h := sha256.Sum256([]byte(tok))
	val, _ := json.Marshal(map[string]string{"sha256": hex.EncodeToString(h[:])})
	_, err := s.DB.Exec(ctx, `insert into settings (key, value) values ($1, $2)
		on conflict (key) do update set value = excluded.value, updated_at = now()`, tokenKey, val)
	return tok, err
}

func (s *Store) tokenHash(ctx context.Context) string {
	var v struct {
		SHA256 string `json:"sha256"`
	}
	var raw []byte
	if err := s.DB.QueryRow(ctx, `select value from settings where key = $1`, tokenKey).Scan(&raw); err != nil {
		return ""
	}
	json.Unmarshal(raw, &v)
	return v.SHA256
}

// TokenSet reports whether an upload token exists.
func (s *Store) TokenSet(ctx context.Context) bool { return s.tokenHash(ctx) != "" }

// CheckToken reports whether tok is the current upload token.
func (s *Store) CheckToken(ctx context.Context, tok string) bool {
	want := s.tokenHash(ctx)
	if want == "" || tok == "" {
		return false
	}
	h := sha256.Sum256([]byte(tok))
	return subtle.ConstantTimeCompare([]byte(hex.EncodeToString(h[:])), []byte(want)) == 1
}
