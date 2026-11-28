-- Client installers for the in-app updater (internal/releases). The files live in AICUT_DATA_DIR/releases;
-- this table says which versions exist, on which channel, and what the client should verify.
create table releases (
    id           bigserial primary key,
    version      text        not null,
    -- the version as three numbers, for ordering (0.12.57 → 0, 12, 57)
    v_major      int         not null,
    v_minor      int         not null,
    v_patch      int         not null,
    os           text        not null default 'windows-x64',
    -- stable = 正式版, beta = 内测版 (every build from CI lands here first)
    channel      text        not null check (channel in ('stable', 'beta')),
    file         text        not null,
    size         bigint      not null,
    sha256       text        not null,
    commit       text        not null default '',
    notes        text        not null default '',
    -- withdrawn: kept for the record, never offered
    withdrawn    boolean     not null default false,
    created_at   timestamptz not null default now(),
    published_at timestamptz not null default now(),
    unique (os, version)
);

create index releases_order on releases (os, v_major desc, v_minor desc, v_patch desc);
