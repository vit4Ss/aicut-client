package secrets

import (
	"bytes"
	"crypto/rand"
	"encoding/base64"
	"errors"
	"testing"
)

func newBox(t *testing.T) *Box {
	k := make([]byte, 32)
	rand.Read(k)
	b, err := New(k)
	if err != nil {
		t.Fatal(err)
	}
	return b
}

func TestSealOpen(t *testing.T) {
	b := newBox(t)
	sealed, err := b.Seal([]byte("tk-secret-1234"), []byte("vendor:tikhub"))
	if err != nil {
		t.Fatal(err)
	}
	if bytes.Contains(sealed, []byte("secret")) {
		t.Fatal("plaintext visible")
	}
	got, err := b.Open(sealed, []byte("vendor:tikhub"))
	if err != nil || string(got) != "tk-secret-1234" {
		t.Fatalf("open %q %v", got, err)
	}
	again, _ := b.Seal([]byte("tk-secret-1234"), []byte("vendor:tikhub"))
	if bytes.Equal(sealed, again) {
		t.Fatal("nonce reused")
	}
	if _, err := b.Open(sealed, []byte("vendor:pexels")); !errors.Is(err, ErrOpen) {
		t.Fatalf("other row: %v", err)
	}
	if _, err := newBox(t).Open(sealed, []byte("vendor:tikhub")); !errors.Is(err, ErrOpen) {
		t.Fatalf("other key: %v", err)
	}
	sealed[len(sealed)-1] ^= 1
	if _, err := b.Open(sealed, []byte("vendor:tikhub")); !errors.Is(err, ErrOpen) {
		t.Fatalf("tampered: %v", err)
	}
	var none *Box
	if _, err := none.Seal([]byte("x"), nil); !errors.Is(err, ErrNoKey) {
		t.Fatalf("nil box: %v", err)
	}
}

func TestParseKey(t *testing.T) {
	k := make([]byte, 32)
	rand.Read(k)
	for _, s := range []string{base64.StdEncoding.EncodeToString(k), base64.RawURLEncoding.EncodeToString(k), " " + base64.StdEncoding.EncodeToString(k) + "\n"} {
		got, err := ParseKey(s)
		if err != nil || !bytes.Equal(got, k) {
			t.Fatalf("%q: %v", s, err)
		}
	}
	if _, err := ParseKey(base64.StdEncoding.EncodeToString(k[:16])); err == nil {
		t.Fatal("short key accepted")
	}
	if _, err := ParseKey("not base64 !!"); err == nil {
		t.Fatal("garbage accepted")
	}
}
