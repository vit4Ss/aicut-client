// Package config reads the server settings from environment variables. The environment holds only what
// the server needs to start: the database address and the master key. Provider keys (TikHub, Pexels…) are
// entered in the admin console and stored encrypted with that master key (packages vendors, secrets).
package config

import (
	"errors"
	"os"
	"strings"
)

type Config struct {
	DatabaseURL string
	Listen      string
	// PublicURL is the address clients use, e.g. https://api.example.com. An https URL turns on
	// Secure cookies for the admin console.
	PublicURL string

	// SecretKey (AICUT_SECRET_KEY, base64 of 32 bytes) seals the provider keys stored in the database.
	SecretKey string

	LogLevel string

	// DataDir (AICUT_DATA_DIR) holds files the server keeps: the client installers under releases/.
	DataDir string
}

func FromEnv() (Config, error) {
	c := Config{
		DatabaseURL: os.Getenv("AICUT_DATABASE_URL"),
		Listen:      env("AICUT_LISTEN", ":8080"),
		PublicURL:   strings.TrimRight(os.Getenv("AICUT_PUBLIC_URL"), "/"),
		SecretKey:   os.Getenv("AICUT_SECRET_KEY"),
		LogLevel:    env("AICUT_LOG_LEVEL", "info"),
		DataDir:     env("AICUT_DATA_DIR", "/data"),
	}
	if c.DatabaseURL == "" {
		return c, errors.New("AICUT_DATABASE_URL is not set")
	}
	return c, nil
}

// Ignored lists provider settings still set in the environment: they now live in the admin console.
func Ignored() []string {
	var out []string
	for _, k := range []string{"TIKHUB_API_KEY", "TIKHUB_BASE_URL", "PEXELS_API_KEY", "PEXELS_BASE_URL"} {
		if os.Getenv(k) != "" {
			out = append(out, k)
		}
	}
	return out
}

// SecureCookies reports whether the admin session cookie must be HTTPS-only.
func (c Config) SecureCookies() bool { return strings.HasPrefix(c.PublicURL, "https://") }

func env(key, def string) string {
	if v := os.Getenv(key); v != "" {
		return v
	}
	return def
}
