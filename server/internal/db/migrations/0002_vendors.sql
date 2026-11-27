-- Provider (服务商) settings, edited in the admin console. The key is sealed with AES-256-GCM using the
-- master key from the server environment (AICUT_SECRET_KEY); the database only ever holds ciphertext.
create table vendor_settings (
    name       text primary key,            -- tikhub, pexels, …
    enabled    boolean not null default true,
    base_url   text not null default '',    -- '' = the provider's default address
    api_key    bytea,                       -- nonce ‖ ciphertext, null = no key
    key_hint   text not null default '',    -- last 4 characters, shown in the console
    updated_at timestamptz not null default now(),
    updated_by text not null default ''
);
