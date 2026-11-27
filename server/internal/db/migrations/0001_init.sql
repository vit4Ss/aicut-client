-- Users, access tokens, credits, prices, tasks, provider costs, admin console.

create table users (
    id           bigserial primary key,
    name         text        not null,
    phone        text,
    plan         text        not null default '试用版',
    plan_expires date,
    credits      bigint      not null default 0 check (credits >= 0),
    frozen       bigint      not null default 0 check (frozen >= 0),
    disabled     boolean     not null default false,
    note         text        not null default '',
    created_at   timestamptz not null default now()
);

create table access_tokens (
    id           bigserial primary key,
    user_id      bigint      not null references users (id) on delete cascade,
    token_hash   bytea       not null unique,
    label        text        not null default '',
    created_at   timestamptz not null default now(),
    last_used_at timestamptz,
    revoked_at   timestamptz
);

-- Every change to a user's available credits. amount < 0 = spent (charge, freeze), > 0 = added.
create table credit_ledger (
    id            bigserial primary key,
    user_id       bigint      not null references users (id) on delete cascade,
    kind          text        not null, -- signup / charge / freeze / refund / adjust / recharge
    amount        bigint      not null,
    balance_after bigint      not null,
    item          text,
    quantity      double precision,
    task_id       text,
    admin_id      bigint,
    note          text        not null default '',
    created_at    timestamptz not null default now()
);
create index credit_ledger_user on credit_ledger (user_id, id desc);
create index credit_ledger_time on credit_ledger (created_at);

-- Prices are set in the admin console. price_milli = credits per unit × 1000.
-- free_daily: units free per Beijing day. Past that, price > 0 charges; price = 0 refuses (daily limit).
-- free_daily = 0 and price = 0: free without limit.
create table pricing_items (
    code        text primary key,
    name        text        not null,
    unit        text        not null,
    price_milli bigint      not null default 0 check (price_milli >= 0),
    min_charge  bigint      not null default 0 check (min_charge >= 0),
    free_daily  integer     not null default 0 check (free_daily >= 0),
    round_up    boolean     not null default false, -- bill whole units (不足 1 分钟按 1 分钟)
    enabled     boolean     not null default true,
    sort        integer     not null default 0,
    updated_at  timestamptz not null default now()
);

create table pricing_changes (
    id         bigserial primary key,
    code       text        not null,
    admin_id   bigint,
    before     jsonb,
    after      jsonb       not null,
    created_at timestamptz not null default now()
);

create table settings (
    key        text primary key,
    value      jsonb       not null,
    updated_at timestamptz not null default now()
);

create table daily_usage (
    user_id bigint           not null references users (id) on delete cascade,
    day     date             not null,
    code    text             not null,
    count   double precision not null default 0,
    primary key (user_id, day, code)
);

create table tasks (
    id               text primary key,
    user_id          bigint           not null references users (id) on delete cascade,
    kind             text             not null,
    status           text             not null default 'queued', -- queued / running / succeeded / failed / canceled
    progress         real             not null default 0,
    input            jsonb            not null default '{}',
    result           jsonb,
    error            text,
    item             text,
    quantity         double precision not null default 0, -- units asked for
    bill_quantity    double precision not null default 0, -- of those, units past the free quota
    price_milli      bigint           not null default 0, -- price when submitted
    credits_frozen   bigint           not null default 0,
    credits_used     bigint           not null default 0,
    attempts         integer          not null default 0,
    cancel_requested boolean          not null default false,
    run_after        timestamptz      not null default now(),
    created_at       timestamptz      not null default now(),
    started_at       timestamptz,
    finished_at      timestamptz,
    updated_at       timestamptz      not null default now()
);
create index tasks_queue on tasks (kind, run_after) where status = 'queued';
create index tasks_user on tasks (user_id, created_at desc);

-- One row per call to a provider (TikHub, Pexels, models), for the cost page.
create table provider_calls (
    id          bigserial primary key,
    provider    text          not null,
    endpoint    text          not null,
    user_id     bigint,
    task_id     text,
    http_status integer       not null default 0,
    ok          boolean       not null,
    duration_ms integer       not null default 0,
    cost_usd    numeric(12,6) not null default 0,
    created_at  timestamptz   not null default now()
);
create index provider_calls_time on provider_calls (created_at);

create table admins (
    id            bigserial primary key,
    username      text unique not null,
    password_hash text        not null,
    created_at    timestamptz not null default now(),
    last_login_at timestamptz
);

create table admin_sessions (
    token_hash bytea primary key,
    admin_id   bigint      not null references admins (id) on delete cascade,
    csrf       text        not null,
    created_at timestamptz not null default now(),
    expires_at timestamptz not null
);

create table admin_logs (
    id         bigserial primary key,
    admin_id   bigint,
    action     text        not null,
    target     text        not null default '',
    detail     jsonb,
    created_at timestamptz not null default now()
);

-- Default prices (docs/产品设计.md 7.7); all editable in the admin console.
insert into pricing_items (code, name, unit, price_milli, min_charge, free_daily, round_up, sort) values
    ('video_search',  '关键词搜索（抖音、正版素材库）', '次',   0,     0, 50,   false, 10),
    ('link_resolve',  '抖音链接解析（默认画质）',       '条',   0,     0, 100,  false, 20),
    ('link_original', '抖音原画质下载',                 '条',   1000,  0, 0,    false, 30),
    ('analyze',       'AI 分析素材',                    '分钟', 1000,  1, 0,    true,  40),
    ('search_query',  '提示词搜索',                     '次',   0,     0, 1000, false, 50),
    ('search_rerank', 'AI 精排',                        '次',   0,     0, 50,   false, 60),
    ('voice',         '配音',                           '句',   2000,  0, 0,    false, 70),
    ('music',         'AI 配乐',                        '首',   5000,  0, 0,    false, 80),
    ('gen_480p',      'AI 生成 480p',                   '秒',   10000, 0, 0,    false, 90),
    ('gen_720p',      'AI 生成 720p',                   '秒',   20000, 0, 0,    false, 100),
    ('gen_1080p',     'AI 生成 1080p',                  '秒',   40000, 0, 0,    false, 110);

insert into settings (key, value) values
    ('credit_yuan', '0.1'),   -- 1 积分 = 0.1 元
    ('signup_bonus', '100');  -- credits a new user starts with
