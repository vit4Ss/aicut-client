-- 生成初剪 (POST /v1/cut/plan): free by default (docs/产品设计.md 7.7), with a daily cap per user as a cost guard.
insert into pricing_items (code, name, unit, price_milli, min_charge, free_daily, round_up, sort)
values ('cut_plan', '生成初剪（AI 选镜头、写旁白）', '次', 0, 0, 100, false, 45)
on conflict (code) do nothing;
