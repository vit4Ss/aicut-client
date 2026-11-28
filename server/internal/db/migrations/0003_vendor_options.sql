-- Per-provider settings besides address and key (for 「AI 模型」: model names, prices, concurrency).
alter table vendor_settings add column options jsonb not null default '{}'::jsonb;
