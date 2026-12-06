use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};

use async_trait::async_trait;
use chrono::Utc;
use serde_json::Value;
use tokio::sync::RwLock;

use crate::error::Result;

use super::{NewRevision, Revision, ServerRow, Store};

#[derive(Default)]
pub struct MemStore {
    servers: RwLock<HashMap<String, ServerRow>>,
    kv: RwLock<HashMap<String, Value>>,
    revisions: RwLock<Vec<Revision>>,
    blobs: RwLock<HashMap<String, Vec<u8>>>,
    next_rev: AtomicI64,
}

impl MemStore {
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait]
impl Store for MemStore {
    async fn migrate(&self) -> Result<()> {
        Ok(())
    }

    async fn list_servers(&self) -> Result<Vec<ServerRow>> {
        let mut servers: Vec<_> = self.servers.read().await.values().cloned().collect();
        servers.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(servers)
    }

    async fn get_server(&self, id: &str) -> Result<Option<ServerRow>> {
        Ok(self.servers.read().await.get(id).cloned())
    }

    async fn upsert_server(&self, server: &ServerRow) -> Result<()> {
        self.servers
            .write()
            .await
            .insert(server.id.clone(), server.clone());
        Ok(())
    }

    async fn remove_server(&self, id: &str) -> Result<bool> {
        Ok(self.servers.write().await.remove(id).is_some())
    }

    async fn get_kv(&self, key: &str) -> Result<Option<Value>> {
        Ok(self.kv.read().await.get(key).cloned())
    }

    async fn set_kv(&self, key: &str, value: &Value) -> Result<()> {
        let mut kv = self.kv.write().await;
        if value.is_null() {
            kv.remove(key);
        } else {
            kv.insert(key.to_string(), value.clone());
        }
        Ok(())
    }

    async fn append_revision(&self, rev: &NewRevision) -> Result<i64> {
        let id = self.next_rev.fetch_add(1, Ordering::SeqCst) + 1;
        let revision = Revision {
            rev_id: id,
            parent_rev_id: rev.parent_rev_id,
            actor: rev.actor.clone(),
            tool_name: rev.tool_name.clone(),
            resource_uri: rev.resource_uri.clone(),
            blake3_before: rev.blake3_before.clone(),
            blake3_after: rev.blake3_after.clone(),
            inverse_patch: rev.inverse_patch.clone(),
            forward_patch: rev.forward_patch.clone(),
            created_at: Utc::now(),
        };
        self.revisions.write().await.push(revision);
        Ok(id)
    }

    async fn get_revision(&self, rev_id: i64) -> Result<Option<Revision>> {
        Ok(self
            .revisions
            .read()
            .await
            .iter()
            .find(|r| r.rev_id == rev_id)
            .cloned())
    }

    async fn latest_revision(&self) -> Result<Option<Revision>> {
        Ok(self.revisions.read().await.last().cloned())
    }

    async fn put_blob(&self, hash: &str, bytes: &[u8]) -> Result<()> {
        self.blobs
            .write()
            .await
            .entry(hash.to_string())
            .or_insert_with(|| bytes.to_vec());
        Ok(())
    }

    async fn get_blob(&self, hash: &str) -> Result<Option<Vec<u8>>> {
        Ok(self.blobs.read().await.get(hash).cloned())
    }
}
