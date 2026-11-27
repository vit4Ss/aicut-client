// Package config reads the server settings from environment variables.
// Provider keys live only here (the server's environment), never in the client or the repository.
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

	TikHubKey  string
	TikHubBase string
	PexelsKey  string
	PexelsBase string

	LogLevel string
}

func FromEnv() (Config, error) {
	c := Config{
		DatabaseURL: os.Getenv("AICUT_DATABASE_URL"),
		Listen:      env("AICUT_LISTEN", ":8080"),
		PublicURL:   strings.TrimRight(os.Getenv("AICUT_PUBLIC_URL"), "/"),
		TikHubKey:   os.Getenv("TIKHUB_API_KEY"),
		TikHubBase:  strings.TrimRight(env("TIKHUB_BASE_URL", "https://api.tikhub.io"), "/"),
		PexelsKey:   os.Getenv("PEXELS_API_KEY"),
		PexelsBase:  strings.TrimRight(env("PEXELS_BASE_URL", "https://api.pexels.com"), "/"),
		LogLevel:    env("AICUT_LOG_LEVEL", "info"),
	}
	if c.DatabaseURL == "" {
		return c, errors.New("AICUT_DATABASE_URL is not set")
	}
	return c, nil
}

// SecureCookies reports whether the admin session cookie must be HTTPS-only.
func (c Config) SecureCookies() bool { return strings.HasPrefix(c.PublicURL, "https://") }

func env(key, def string) string {
	if v := os.Getenv(key); v != "" {
		return v
	}
	return def
}
