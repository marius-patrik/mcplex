use async_trait::async_trait;
use serde_json::Value;
use sqlx::Row;
use sqlx::postgres::{PgPool, PgPoolOptions, PgRow};

use crate::error::Result;

use super::{Activation, NewRevision, Protocol, Revision, ServerRow, Store};

pub struct PgStore {
    pool: PgPool,
}

impl PgStore {
    pub async fn connect(url: &str) -> Result<Self> {
        let pool = PgPoolOptions::new().max_connections(5).connect(url).await?;
        Ok(Self { pool })
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }
}

fn protocol_str(protocol: Protocol) -> &'static str {
    match protocol {
        Protocol::Mcp => "mcp",
        Protocol::A2a => "a2a",
    }
}

fn activation_str(activation: Activation) -> &'static str {
    match activation {
        Activation::Eager => "eager",
        Activation::OnDemand => "on_demand",
    }
}

fn row_to_server(row: &PgRow) -> Result<ServerRow> {
    let protocol: String = row.try_get("protocol")?;
    let transport: Value = row.try_get("transport")?;
    let activation: String = row.try_get("activation")?;
    Ok(ServerRow {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        protocol: if protocol == "a2a" {
            Protocol::A2a
        } else {
            Protocol::Mcp
        },
        transport: serde_json::from_value(transport)?,
        env_vault_refs: row.try_get("env_vault_refs")?,
        activation: if activation == "eager" {
            Activation::Eager
        } else {
            Activation::OnDemand
        },
        idle_ttl_secs: row.try_get("idle_ttl_secs")?,
        enabled: row.try_get("enabled")?,
    })
}

fn row_to_revision(row: &PgRow) -> Result<Revision> {
    Ok(Revision {
        rev_id: row.try_get("rev_id")?,
        parent_rev_id: row.try_get("parent_rev_id")?,
        actor: row.try_get("actor")?,
        tool_name: row.try_get("tool_name")?,
        resource_uri: row.try_get("resource_uri")?,
        blake3_before: row.try_get("blake3_before")?,
        blake3_after: row.try_get("blake3_after")?,
        inverse_patch: row.try_get("inverse_patch")?,
        forward_patch: row.try_get("forward_patch")?,
        created_at: row.try_get("created_at")?,
    })
}

#[async_trait]
impl Store for PgStore {
    async fn migrate(&self) -> Result<()> {
        sqlx::migrate!("./migrations").run(&self.pool).await?;
        Ok(())
    }

    async fn list_servers(&self) -> Result<Vec<ServerRow>> {
        let rows = sqlx::query(
            "SELECT id, name, protocol, transport, env_vault_refs, activation, idle_ttl_secs, enabled \
             FROM mcp_servers ORDER BY id",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(row_to_server).collect()
    }

    async fn get_server(&self, id: &str) -> Result<Option<ServerRow>> {
        let row = sqlx::query(
            "SELECT id, name, protocol, transport, env_vault_refs, activation, idle_ttl_secs, enabled \
             FROM mcp_servers WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(row_to_server).transpose()
    }

    async fn upsert_server(&self, server: &ServerRow) -> Result<()> {
        sqlx::query(
            r#"
            INSERT INTO mcp_servers
                (id, name, protocol, transport, env_vault_refs, activation, idle_ttl_secs, enabled)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
            ON CONFLICT (id) DO UPDATE SET
                name = EXCLUDED.name,
                protocol = EXCLUDED.protocol,
                transport = EXCLUDED.transport,
                env_vault_refs = EXCLUDED.env_vault_refs,
                activation = EXCLUDED.activation,
                idle_ttl_secs = EXCLUDED.idle_ttl_secs,
                enabled = EXCLUDED.enabled
            "#,
        )
        .bind(&server.id)
        .bind(&server.name)
        .bind(protocol_str(server.protocol))
        .bind(serde_json::to_value(&server.transport)?)
        .bind(&server.env_vault_refs)
        .bind(activation_str(server.activation))
        .bind(server.idle_ttl_secs)
        .bind(server.enabled)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn remove_server(&self, id: &str) -> Result<bool> {
        let result = sqlx::query("DELETE FROM mcp_servers WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }

    async fn get_kv(&self, key: &str) -> Result<Option<Value>> {
        let row: Option<(Value,)> = sqlx::query_as("SELECT value FROM workspace_kv WHERE key = $1")
            .bind(key)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|(value,)| value))
    }

    async fn set_kv(&self, key: &str, value: &Value) -> Result<()> {
        if value.is_null() {
            sqlx::query("DELETE FROM workspace_kv WHERE key = $1")
                .bind(key)
                .execute(&self.pool)
                .await?;
        } else {
            sqlx::query(
                r#"
                INSERT INTO workspace_kv (key, value) VALUES ($1, $2)
                ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, updated_at = NOW()
                "#,
            )
            .bind(key)
            .bind(value)
            .execute(&self.pool)
            .await?;
        }
        Ok(())
    }

    async fn append_revision(&self, rev: &NewRevision) -> Result<i64> {
        let (rev_id,): (i64,) = sqlx::query_as(
            r#"
            INSERT INTO workspace_revisions
                (parent_rev_id, actor, tool_name, resource_uri,
                 blake3_before, blake3_after, inverse_patch, forward_patch)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
            RETURNING rev_id
            "#,
        )
        .bind(rev.parent_rev_id)
        .bind(&rev.actor)
        .bind(&rev.tool_name)
        .bind(&rev.resource_uri)
        .bind(rev.blake3_before.as_deref())
        .bind(rev.blake3_after.as_deref())
        .bind(&rev.inverse_patch)
        .bind(&rev.forward_patch)
        .fetch_one(&self.pool)
        .await?;
        Ok(rev_id)
    }

    async fn get_revision(&self, rev_id: i64) -> Result<Option<Revision>> {
        let row = sqlx::query(
            "SELECT rev_id, parent_rev_id, actor, tool_name, resource_uri, blake3_before, \
             blake3_after, inverse_patch, forward_patch, created_at \
             FROM workspace_revisions WHERE rev_id = $1",
        )
        .bind(rev_id)
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(row_to_revision).transpose()
    }

    async fn latest_revision(&self) -> Result<Option<Revision>> {
        let row = sqlx::query(
            "SELECT rev_id, parent_rev_id, actor, tool_name, resource_uri, blake3_before, \
             blake3_after, inverse_patch, forward_patch, created_at \
             FROM workspace_revisions ORDER BY rev_id DESC LIMIT 1",
        )
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(row_to_revision).transpose()
    }

    async fn put_blob(&self, hash: &str, bytes: &[u8]) -> Result<()> {
        sqlx::query(
            "INSERT INTO blob_snapshots (blake3_hash, payload) VALUES ($1, $2) ON CONFLICT DO NOTHING",
        )
        .bind(hash)
        .bind(bytes)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn get_blob(&self, hash: &str) -> Result<Option<Vec<u8>>> {
        let row: Option<(Vec<u8>,)> =
            sqlx::query_as("SELECT payload FROM blob_snapshots WHERE blake3_hash = $1")
                .bind(hash)
                .fetch_optional(&self.pool)
                .await?;
        Ok(row.map(|(payload,)| payload))
    }
}

#[cfg(feature = "embedded-db")]
pub struct EmbeddedPostgres {
    _inner: postgresql_embedded::PostgreSQL,
    url: String,
}

#[cfg(feature = "embedded-db")]
impl EmbeddedPostgres {
    pub fn url(&self) -> &str {
        &self.url
    }
}

#[cfg(feature = "embedded-db")]
fn default_install_dir() -> std::path::PathBuf {
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    home.join(".mcplex").join("pg").join("16.16.0")
}

#[cfg(feature = "embedded-db")]
pub async fn boot_embedded(
    data_dir: Option<std::path::PathBuf>,
) -> Result<(PgStore, EmbeddedPostgres)> {
    use postgresql_embedded::{PostgreSQL, SettingsBuilder, VersionReq};

    // A pre-seeded installation (e.g. extracted from the release tarball) lets
    // setup() skip the GitHub download entirely. Otherwise pin the version so
    // the crate does not have to resolve "latest" over the network.
    let install_dir = std::env::var_os("MCPLEX_PG_INSTALL_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(default_install_dir);
    let preinstalled = install_dir.join("bin").join("postgres").exists();

    let mut builder = SettingsBuilder::new()
        .host("127.0.0.1")
        .port(0)
        .username("postgres")
        .password("mcplex")
        .temporary(data_dir.is_none());
    builder = if preinstalled {
        builder
            .installation_dir(&install_dir)
            .trust_installation_dir(true)
    } else {
        builder.version(VersionReq::parse("=16.16.0").expect("valid version requirement"))
    };

    let mut settings = builder.build();
    if let Some(dir) = data_dir {
        std::fs::create_dir_all(&dir)?;
        settings.data_dir = dir;
    }

    let mut postgres = PostgreSQL::new(settings);
    postgres.setup().await?;
    postgres.start().await?;

    let database = "mcplex";
    if !postgres.database_exists(database).await? {
        postgres.create_database(database).await?;
    }

    let url = postgres.settings().url(database);
    let store = PgStore::connect(&url).await?;
    store.migrate().await?;
    Ok((
        store,
        EmbeddedPostgres {
            _inner: postgres,
            url,
        },
    ))
}
