use std::sync::Arc;

use serde_json::{Value, json};

use crate::error::{McplexError, Result};

use super::{NewRevision, Store};

const HEAD_KEY: &str = "revision.head";
const REDO_KEY: &str = "revision.redo";

/// Time-travel over workspace resources. Each record stores a forward and an
/// inverse RFC 6902 patch plus BLAKE3 hashes of the before/after documents.
pub struct RevisionLog {
    store: Arc<dyn Store>,
}

impl RevisionLog {
    pub fn new(store: Arc<dyn Store>) -> Self {
        Self { store }
    }

    pub async fn record(
        &self,
        actor: &str,
        tool_name: &str,
        resource_uri: &str,
        before: Option<&Value>,
        after: Option<&Value>,
    ) -> Result<i64> {
        let before_doc = document(before);
        let after_doc = document(after);
        let forward = serde_json::to_value(json_patch::diff(&before_doc, &after_doc))?;
        let inverse = serde_json::to_value(json_patch::diff(&after_doc, &before_doc))?;
        let hash_before = hash_json(&before_doc);
        let hash_after = hash_json(&after_doc);

        self.store
            .put_blob(&hash_before, before_doc.to_string().as_bytes())
            .await?;
        self.store
            .put_blob(&hash_after, after_doc.to_string().as_bytes())
            .await?;

        let parent = self.head().await?;
        let rev_id = self
            .store
            .append_revision(&NewRevision {
                parent_rev_id: parent,
                actor: actor.to_string(),
                tool_name: tool_name.to_string(),
                resource_uri: resource_uri.to_string(),
                blake3_before: Some(hash_before),
                blake3_after: Some(hash_after),
                inverse_patch: inverse,
                forward_patch: forward,
            })
            .await?;

        self.set_head(Some(rev_id)).await?;
        self.set_redo(&[]).await?;
        Ok(rev_id)
    }

    pub async fn undo(&self, steps: u32) -> Result<usize> {
        let mut applied = 0;
        let mut head = self.head().await?;
        let mut redo = self.redo_stack().await?;

        for _ in 0..steps {
            let Some(rev_id) = head else { break };
            let Some(revision) = self.store.get_revision(rev_id).await? else {
                break;
            };
            self.apply(&revision.resource_uri, &revision.inverse_patch)
                .await?;
            redo.push(revision.rev_id);
            head = revision.parent_rev_id;
            self.set_head(head).await?;
            self.set_redo(&redo).await?;
            applied += 1;
        }
        Ok(applied)
    }

    pub async fn redo(&self, steps: u32) -> Result<usize> {
        let mut applied = 0;
        let mut redo = self.redo_stack().await?;

        for _ in 0..steps {
            let Some(rev_id) = redo.pop() else { break };
            let Some(revision) = self.store.get_revision(rev_id).await? else {
                break;
            };
            self.apply(&revision.resource_uri, &revision.forward_patch)
                .await?;
            self.set_head(Some(revision.rev_id)).await?;
            applied += 1;
        }
        self.set_redo(&redo).await?;
        Ok(applied)
    }

    async fn head(&self) -> Result<Option<i64>> {
        Ok(self.store.get_kv(HEAD_KEY).await?.and_then(|v| v.as_i64()))
    }

    async fn set_head(&self, rev_id: Option<i64>) -> Result<()> {
        let value = match rev_id {
            Some(id) => json!(id),
            None => Value::Null,
        };
        self.store.set_kv(HEAD_KEY, &value).await
    }

    async fn redo_stack(&self) -> Result<Vec<i64>> {
        Ok(self
            .store
            .get_kv(REDO_KEY)
            .await?
            .and_then(|v| v.as_array().cloned())
            .map(|items| items.into_iter().filter_map(|v| v.as_i64()).collect())
            .unwrap_or_default())
    }

    async fn set_redo(&self, ids: &[i64]) -> Result<()> {
        self.store.set_kv(REDO_KEY, &json!(ids)).await
    }

    async fn apply(&self, resource_uri: &str, patch: &Value) -> Result<()> {
        let key = resource_uri.strip_prefix("mcplex://kv/").ok_or_else(|| {
            McplexError::Other(format!("cannot auto-apply revision for {resource_uri}"))
        })?;
        let current = self.store.get_kv(key).await?.unwrap_or(Value::Null);
        let mut document = json!({ "value": current });
        let patch: json_patch::Patch = serde_json::from_value(patch.clone())?;
        json_patch::patch(&mut document, &patch)?;
        let value = document.get("value").cloned().unwrap_or(Value::Null);
        self.store.set_kv(key, &value).await
    }
}

fn document(value: Option<&Value>) -> Value {
    json!({ "value": value.cloned().unwrap_or(Value::Null) })
}

fn hash_json(value: &Value) -> String {
    blake3::hash(value.to_string().as_bytes())
        .to_hex()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::memory::MemStore;

    #[tokio::test]
    async fn undo_redo_round_trip() {
        let store = Arc::new(MemStore::new());
        let log = RevisionLog::new(store.clone());

        store.set_kv("x", &json!({"n": 1})).await.unwrap();
        log.record(
            "user",
            "kv.set",
            "mcplex://kv/x",
            None,
            Some(&json!({"n": 1})),
        )
        .await
        .unwrap();

        store.set_kv("x", &json!({"n": 2})).await.unwrap();
        log.record(
            "user",
            "kv.set",
            "mcplex://kv/x",
            Some(&json!({"n": 1})),
            Some(&json!({"n": 2})),
        )
        .await
        .unwrap();

        assert_eq!(log.undo(1).await.unwrap(), 1);
        assert_eq!(store.get_kv("x").await.unwrap(), Some(json!({"n": 1})));

        assert_eq!(log.undo(1).await.unwrap(), 1);
        assert_eq!(store.get_kv("x").await.unwrap(), None);

        assert_eq!(log.redo(2).await.unwrap(), 2);
        assert_eq!(store.get_kv("x").await.unwrap(), Some(json!({"n": 2})));
    }

    #[tokio::test]
    async fn new_edit_clears_redo() {
        let store = Arc::new(MemStore::new());
        let log = RevisionLog::new(store.clone());

        store.set_kv("x", &json!(1)).await.unwrap();
        log.record("user", "kv.set", "mcplex://kv/x", None, Some(&json!(1)))
            .await
            .unwrap();
        assert_eq!(log.undo(1).await.unwrap(), 1);

        store.set_kv("x", &json!(9)).await.unwrap();
        log.record("user", "kv.set", "mcplex://kv/x", None, Some(&json!(9)))
            .await
            .unwrap();

        assert_eq!(log.redo(1).await.unwrap(), 0);
        assert_eq!(store.get_kv("x").await.unwrap(), Some(json!(9)));
    }
}
