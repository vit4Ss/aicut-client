package vendors_test

import (
	"context"
	"crypto/rand"
	"strings"
	"testing"

	"aicut/server/internal/dbtest"
	"aicut/server/internal/secrets"
	"aicut/server/internal/vendors"
)

func box(t *testing.T) *secrets.Box {
	k := make([]byte, 32)
	rand.Read(k)
	b, err := secrets.New(k)
	if err != nil {
		t.Fatal(err)
	}
	return b
}

func TestStore(t *testing.T) {
	pool := dbtest.New(t)
	ctx := context.Background()
	s := vendors.New(pool, box(t), nil)

	st, err := s.Get(ctx, vendors.TikHub)
	if err != nil || st.Ready() || !st.Enabled || st.Status() != "未配置" || st.URL() != "https://api.tikhub.io" {
		t.Fatalf("default %+v %v", st, err)
	}
	if c, err := s.TikHubClient(ctx); c != nil || err != nil {
		t.Fatal("client without a key")
	}
	what, err := s.Update(ctx, vendors.TikHub, "boss", vendors.Edit{Enabled: true, NewKey: "tk-0123456789abcd"})
	if err != nil || what != "更换 Key（尾号 abcd）" {
		t.Fatalf("update %q %v", what, err)
	}
	c, err := s.TikHubClient(ctx)
	if err != nil || c == nil || c.Key != "tk-0123456789abcd" || c.Base != "https://api.tikhub.io" {
		t.Fatalf("client %+v %v", c, err)
	}
	var raw []byte
	pool.QueryRow(ctx, `select api_key from vendor_settings where name = 'tikhub'`).Scan(&raw)
	if strings.Contains(string(raw), "0123456789") {
		t.Fatal("key stored in clear")
	}

	// Same values again: nothing to save. Base equal to the default is stored as ''.
	if what, _ := s.Update(ctx, vendors.TikHub, "boss", vendors.Edit{Enabled: true, Base: "https://api.tikhub.io/"}); what != "" {
		t.Fatalf("no-op saved %q", what)
	}
	if what, _ := s.Update(ctx, vendors.TikHub, "boss", vendors.Edit{Enabled: false, Base: "https://hk.tikhub.io"}); what != "停用、接口地址改成 https://hk.tikhub.io" {
		t.Fatalf("disable %q", what)
	}
	if c, _ := s.TikHubClient(ctx); c != nil {
		t.Fatal("disabled vendor still gives a client")
	}
	if st, _ := s.Get(ctx, vendors.TikHub); st.Key != "tk-0123456789abcd" || st.Status() != "已停用" {
		t.Fatalf("key kept while disabled: %+v", st)
	}
	if _, err := s.Update(ctx, vendors.TikHub, "boss", vendors.Edit{Enabled: true, NewKey: "abc def"}); err == nil {
		t.Fatal("key with a space accepted")
	}

	// Another master key (lost / replaced): the key reads as broken, nothing crashes.
	other := vendors.New(pool, box(t), nil)
	if st, _ := other.Get(ctx, vendors.TikHub); !st.KeyBroken || st.Ready() || st.KeyHint != "abcd" {
		t.Fatalf("other master key: %+v", st)
	}
	// No master key at all: can't save a key.
	none := vendors.New(pool, nil, nil)
	if _, err := none.Update(ctx, vendors.Pexels, "boss", vendors.Edit{Enabled: true, NewKey: "pk-12345678"}); err == nil {
		t.Fatal("saved without a master key")
	}

	if what, _ := s.Update(ctx, vendors.TikHub, "boss", vendors.Edit{Enabled: true, ClearKey: true}); what != "删除 Key、启用、接口地址恢复默认" {
		t.Fatalf("clear %q", what)
	}
	if st, _ := s.Get(ctx, vendors.TikHub); st.KeyHint != "" || st.Key != "" || st.Status() != "未配置" {
		t.Fatalf("cleared %+v", st)
	}
	if _, err := s.Update(ctx, "nope", "boss", vendors.Edit{}); err == nil {
		t.Fatal("unknown vendor")
	}
}
