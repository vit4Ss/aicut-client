package billing_test

import (
	"context"
	"errors"
	"testing"
	"time"

	"aicut/server/internal/accounts"
	"aicut/server/internal/billing"
	"aicut/server/internal/dbtest"
)

func TestCost(t *testing.T) {
	analyze := billing.Item{PriceMilli: 1000, MinCharge: 1, RoundUp: true}
	cases := []struct {
		it   billing.Item
		qty  float64
		want int64
	}{
		{analyze, 0, 0},
		{analyze, 0.2, 1},  // 不足 1 分钟按 1 分钟
		{analyze, 2.01, 3}, // whole minutes
		{analyze, 3, 3},
		{billing.Item{PriceMilli: 20000}, 16, 320},               // 720p × 16 s
		{billing.Item{PriceMilli: 500}, 3, 2},                    // 1.5 → 2 credits
		{billing.Item{PriceMilli: 500, MinCharge: 5}, 1, 5},      // minimum charge
		{billing.Item{PriceMilli: 0, MinCharge: 5}, 10, 0},       // free stays free
		{billing.Item{PriceMilli: 333}, 3, 1},                    // 0.999 → 1
		{billing.Item{PriceMilli: 1000, RoundUp: false}, 2.5, 3}, // fractional units, credits rounded up
	}
	for i, c := range cases {
		if got := c.it.Cost(c.qty); got != c.want {
			t.Errorf("case %d: Cost(%v) = %d, want %d", i, c.qty, got, c.want)
		}
	}
}

func TestChargeQuotaAndBalance(t *testing.T) {
	pool := dbtest.New(t)
	ctx := context.Background()
	bill := billing.New(pool)
	u, err := accounts.Create(ctx, pool, "测试店铺", 10, "")
	if err != nil {
		t.Fatal(err)
	}

	// link_resolve: 100 free per day, price 0 → the 101st is refused.
	if _, err := pool.Exec(ctx, `update pricing_items set free_daily = 3 where code = 'link_resolve'`); err != nil {
		t.Fatal(err)
	}
	bill.Invalidate()
	if used, err := bill.Charge(ctx, u.ID, "link_resolve", 3, ""); err != nil || used != 0 {
		t.Fatalf("free charge: used %d err %v", used, err)
	}
	var lim *billing.LimitError
	if _, err := bill.Charge(ctx, u.ID, "link_resolve", 1, ""); !errors.As(err, &lim) {
		t.Fatalf("want daily limit, got %v", err)
	}
	if _, err := bill.Quote(ctx, u.ID, "link_resolve", 1); !errors.As(err, &lim) {
		t.Fatalf("quote: want daily limit, got %v", err)
	}

	// A refused charge must not have counted the usage.
	left, err := bill.FreeLeft(ctx, u.ID)
	if err != nil || left["link_resolve"] != 0 {
		t.Fatalf("free left %v %v", left, err)
	}

	// Past the free quota with a price: charged.
	if _, err := pool.Exec(ctx, `update pricing_items set free_daily = 2, price_milli = 2000 where code = 'voice'`); err != nil {
		t.Fatal(err)
	}
	bill.Invalidate()
	if used, _ := bill.Charge(ctx, u.ID, "voice", 3, "配音"); used != 2 { // 2 free, 1 × 2 credits
		t.Fatalf("voice used %d", used)
	}
	var ins *billing.InsufficientError
	if _, err := bill.Charge(ctx, u.ID, "voice", 10, ""); !errors.As(err, &ins) || ins.Need != 20 || ins.Have != 8 {
		t.Fatalf("want insufficient 20/8, got %v", err)
	}
	if got, _ := accounts.Get(ctx, pool, u.ID); got.Credits != 8 {
		t.Fatalf("balance %d, want 8", got.Credits)
	}

	// Disabled items refuse.
	if _, err := pool.Exec(ctx, `update pricing_items set enabled = false where code = 'music'`); err != nil {
		t.Fatal(err)
	}
	bill.Invalidate()
	var dis *billing.DisabledError
	if _, err := bill.Charge(ctx, u.ID, "music", 1, ""); !errors.As(err, &dis) {
		t.Fatalf("want disabled, got %v", err)
	}

	// The day rolls over at Beijing midnight.
	bill.Now = func() time.Time { return time.Now().Add(24 * time.Hour) }
	if used, err := bill.Charge(ctx, u.ID, "link_resolve", 3, ""); err != nil || used != 0 {
		t.Fatalf("next day: used %d err %v", used, err)
	}

	// Ledger: opening grant + one voice charge.
	led, err := accounts.Ledger(ctx, pool, u.ID, 10)
	if err != nil || len(led) != 2 || led[0].Amount != -2 || led[0].BalanceAfter != 8 || led[1].Amount != 10 {
		t.Fatalf("ledger %+v %v", led, err)
	}

	// Adjust needs a reason and can't go below zero.
	if _, err := bill.Adjust(ctx, u.ID, 5, 0, ""); err == nil {
		t.Fatal("adjust without note accepted")
	}
	if _, err := bill.Adjust(ctx, u.ID, -100, 0, "扣多了"); err == nil {
		t.Fatal("negative balance accepted")
	}
	if bal, err := bill.Adjust(ctx, u.ID, 100, 0, "补偿"); err != nil || bal != 108 {
		t.Fatalf("adjust bal %d err %v", bal, err)
	}
}

func TestUpdateItemKeepsHistory(t *testing.T) {
	pool := dbtest.New(t)
	ctx := context.Background()
	bill := billing.New(pool)
	it, err := bill.Item(ctx, "analyze")
	if err != nil || it.PriceMilli != 1000 || !it.RoundUp {
		t.Fatalf("default analyze price: %+v %v", it, err)
	}
	err = bill.UpdateItem(ctx, 0, "analyze", billing.ItemEdit{Name: "AI 分析素材", Unit: "分钟", PriceMilli: 1500, MinCharge: 1, RoundUp: true, Enabled: true})
	if err != nil {
		t.Fatal(err)
	}
	it, _ = bill.Item(ctx, "analyze")
	if it.PriceMilli != 1500 {
		t.Fatalf("price not updated: %d", it.PriceMilli)
	}
	var n int
	pool.QueryRow(ctx, `select count(*) from pricing_changes where code = 'analyze'`).Scan(&n)
	if n != 1 {
		t.Fatalf("pricing_changes rows %d", n)
	}
	if err := bill.UpdateItem(ctx, 0, "nope", billing.ItemEdit{Name: "x", Unit: "次"}); !errors.Is(err, billing.ErrUnknownItem) {
		t.Fatalf("unknown item: %v", err)
	}
}
