CREATE TABLE IF NOT EXISTS mcp_servers (
    id              TEXT PRIMARY KEY,
    name            TEXT NOT NULL,
    protocol        TEXT NOT NULL CHECK (protocol IN ('mcp', 'a2a')),
    transport       JSONB NOT NULL,
    env_vault_refs  JSONB NOT NULL DEFAULT '{}'::jsonb,
    activation      TEXT NOT NULL DEFAULT 'on_demand' CHECK (activation IN ('eager', 'on_demand')),
    idle_ttl_secs   INT NOT NULL DEFAULT 300,
    enabled         BOOLEAN NOT NULL DEFAULT TRUE,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS workspace_kv (
    key             TEXT PRIMARY KEY,
    value           JSONB NOT NULL,
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS workspace_revisions (
    rev_id          BIGSERIAL PRIMARY KEY,
    parent_rev_id   BIGINT REFERENCES workspace_revisions(rev_id),
    actor           TEXT NOT NULL,
    tool_name       TEXT NOT NULL,
    resource_uri    TEXT NOT NULL,
    blake3_before   TEXT,
    blake3_after    TEXT,
    inverse_patch   JSONB,
    forward_patch   JSONB,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS blob_snapshots (
    blake3_hash     TEXT PRIMARY KEY,
    payload         BYTEA NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
