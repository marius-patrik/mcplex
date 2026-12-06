use std::collections::HashMap;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::Result;

pub mod memory;
pub mod postgres;
pub mod revisions;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    Mcp,
    A2a,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Activation {
    Eager,
    #[default]
    OnDemand,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Transport {
    Stdio {
        cmd: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: HashMap<String, String>,
    },
    Http {
        url: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerRow {
    pub id: String,
    pub name: String,
    pub protocol: Protocol,
    pub transport: Transport,
    #[serde(default)]
    pub env_vault_refs: Value,
    #[serde(default)]
    pub activation: Activation,
    #[serde(default = "default_ttl")]
    pub idle_ttl_secs: i32,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_ttl() -> i32 {
    300
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewRevision {
    pub parent_rev_id: Option<i64>,
    pub actor: String,
    pub tool_name: String,
    pub resource_uri: String,
    pub blake3_before: Option<String>,
    pub blake3_after: Option<String>,
    pub inverse_patch: Value,
    pub forward_patch: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Revision {
    pub rev_id: i64,
    pub parent_rev_id: Option<i64>,
    pub actor: String,
    pub tool_name: String,
    pub resource_uri: String,
    pub blake3_before: Option<String>,
    pub blake3_after: Option<String>,
    pub inverse_patch: Value,
    pub forward_patch: Value,
    pub created_at: DateTime<Utc>,
}

#[async_trait]
pub trait Store: Send + Sync {
    async fn migrate(&self) -> Result<()>;

    async fn list_servers(&self) -> Result<Vec<ServerRow>>;
    async fn get_server(&self, id: &str) -> Result<Option<ServerRow>>;
    async fn upsert_server(&self, server: &ServerRow) -> Result<()>;
    async fn remove_server(&self, id: &str) -> Result<bool>;

    async fn get_kv(&self, key: &str) -> Result<Option<Value>>;
    async fn set_kv(&self, key: &str, value: &Value) -> Result<()>;

    async fn append_revision(&self, rev: &NewRevision) -> Result<i64>;
    async fn get_revision(&self, rev_id: i64) -> Result<Option<Revision>>;
    async fn latest_revision(&self) -> Result<Option<Revision>>;

    async fn put_blob(&self, hash: &str, bytes: &[u8]) -> Result<()>;
    async fn get_blob(&self, hash: &str) -> Result<Option<Vec<u8>>>;
}
