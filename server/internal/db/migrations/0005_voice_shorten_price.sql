-- 旁白改短 (POST /v1/voice/shorten): free by default (docs/产品设计.md 7.7: 改写类免费), capped per user per day.
insert into pricing_items (code, name, unit, price_milli, min_charge, free_daily, round_up, sort)
values ('voice_shorten', '旁白改短（AI 改写）', '句', 0, 0, 200, false, 75)
on conflict (code) do nothing;
