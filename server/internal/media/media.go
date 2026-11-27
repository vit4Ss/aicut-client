// Package media: the video description the server returns for 抖音 links, 抖音 search and the stock library.
package media

import "time"

type Video struct {
	Source      string     `json:"source"` // "douyin" | "pexels"
	ID          string     `json:"id"`
	Title       string     `json:"title"`
	Author      Author     `json:"author"`
	Duration    float64    `json:"duration"` // seconds
	Width       int        `json:"width,omitempty"`
	Height      int        `json:"height,omitempty"`
	CoverURL    string     `json:"cover_url,omitempty"`
	Stats       *Stats     `json:"stats,omitempty"`
	PublishedAt *time.Time `json:"published_at,omitempty"`
	Link        string     `json:"link"` // page on the platform
	Tags        []string   `json:"tags,omitempty"`
	// License: set for stock footage (可商用). 抖音 videos have none — the user confirms 授权 on export.
	License  *License  `json:"license,omitempty"`
	Download *Download `json:"download,omitempty"`
}

type Author struct {
	Name      string `json:"name"`
	ID        string `json:"id,omitempty"`
	URL       string `json:"url,omitempty"`
	Followers int64  `json:"followers,omitempty"`
}

type Stats struct {
	Plays    int64 `json:"plays"`
	Likes    int64 `json:"likes"`
	Comments int64 `json:"comments"`
	Shares   int64 `json:"shares"`
	Collects int64 `json:"collects,omitempty"`
}

type License struct {
	Name string `json:"name"`
	URL  string `json:"url"`
}

// Download is fetched by the client directly (not through this server), with these headers.
type Download struct {
	URL       string            `json:"url"`
	Headers   map[string]string `json:"headers,omitempty"`
	ExpiresAt *time.Time        `json:"expires_at,omitempty"`
	Quality   string            `json:"quality"` // "default" | "original"
	Width     int               `json:"width,omitempty"`
	Height    int               `json:"height,omitempty"`
	SizeBytes int64             `json:"size_bytes,omitempty"`
	Codec     string            `json:"codec,omitempty"` // "h264" | "h265"
}
