// Package secrets seals values stored in the database (provider keys) with AES-256-GCM.
// The master key comes from the server's environment (AICUT_SECRET_KEY), never from the database,
// so a leaked database or backup does not leak the provider keys.
package secrets

import (
	"crypto/aes"
	"crypto/cipher"
	"crypto/rand"
	"encoding/base64"
	"errors"
	"strings"
)

// ErrNoKey: the server runs without AICUT_SECRET_KEY, so nothing can be sealed or opened.
var ErrNoKey = errors.New("服务器没有设置主密钥 AICUT_SECRET_KEY")

// ErrOpen: the value was sealed with another master key, or was changed.
var ErrOpen = errors.New("解不开：主密钥对不上，或者数据被改过")

type Box struct {
	aead cipher.AEAD
}

// ParseKey reads a 32-byte key written as base64 (standard or URL alphabet, padding optional),
// e.g. the output of `openssl rand -base64 32`.
func ParseKey(s string) ([]byte, error) {
	s = strings.TrimSpace(s)
	for _, enc := range []*base64.Encoding{base64.StdEncoding, base64.RawStdEncoding, base64.URLEncoding, base64.RawURLEncoding} {
		if b, err := enc.DecodeString(s); err == nil {
			if len(b) != 32 {
				return nil, errors.New("AICUT_SECRET_KEY 要 32 字节（openssl rand -base64 32 生成）")
			}
			return b, nil
		}
	}
	return nil, errors.New("AICUT_SECRET_KEY 不是 base64（openssl rand -base64 32 生成）")
}

func New(key []byte) (*Box, error) {
	if len(key) != 32 {
		return nil, errors.New("master key must be 32 bytes")
	}
	block, err := aes.NewCipher(key)
	if err != nil {
		return nil, err
	}
	aead, err := cipher.NewGCM(block)
	if err != nil {
		return nil, err
	}
	return &Box{aead: aead}, nil
}

// Seal returns nonce ‖ ciphertext. ad binds the value to where it is stored (e.g. "vendor:tikhub"),
// so a sealed value copied into another row does not open.
func (b *Box) Seal(plain, ad []byte) ([]byte, error) {
	if b == nil {
		return nil, ErrNoKey
	}
	nonce := make([]byte, b.aead.NonceSize(), b.aead.NonceSize()+len(plain)+b.aead.Overhead())
	if _, err := rand.Read(nonce); err != nil {
		return nil, err
	}
	return b.aead.Seal(nonce, nonce, plain, ad), nil
}

func (b *Box) Open(sealed, ad []byte) ([]byte, error) {
	if b == nil {
		return nil, ErrNoKey
	}
	n := b.aead.NonceSize()
	if len(sealed) < n+b.aead.Overhead() {
		return nil, ErrOpen
	}
	plain, err := b.aead.Open(nil, sealed[:n], sealed[n:], ad)
	if err != nil {
		return nil, ErrOpen
	}
	return plain, nil
}
