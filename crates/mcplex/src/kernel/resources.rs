use std::collections::{HashMap, HashSet};

use serde_json::Value;
use tokio::sync::{RwLock, broadcast};

use crate::error::Result;

#[derive(Debug, Clone)]
pub struct ResourceEvent {
    pub uri: String,
    pub patch: Value,
    pub value: Value,
}

/// Client-side cache of MCP resources, kept live by RFC 6902 patches.
pub struct ResourceStore {
    cache: RwLock<HashMap<String, Value>>,
    subscribed: RwLock<HashSet<String>>,
    tx: broadcast::Sender<ResourceEvent>,
}

impl Default for ResourceStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ResourceStore {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(256);
        Self {
            cache: RwLock::new(HashMap::new()),
            subscribed: RwLock::new(HashSet::new()),
            tx,
        }
    }

    pub async fn upsert(&self, uri: &str, value: Value) {
        self.cache.write().await.insert(uri.to_string(), value);
    }

    pub async fn get(&self, uri: &str) -> Option<Value> {
        self.cache.read().await.get(uri).cloned()
    }

    pub async fn subscribe(&self, uri: &str) {
        self.subscribed.write().await.insert(uri.to_string());
    }

    pub async fn unsubscribe(&self, uri: &str) {
        self.subscribed.write().await.remove(uri);
    }

    pub async fn is_subscribed(&self, uri: &str) -> bool {
        self.subscribed.read().await.contains(uri)
    }

    pub async fn apply(&self, uri: &str, patch: &json_patch::Patch) -> Result<Value> {
        let value = {
            let mut cache = self.cache.write().await;
            let entry = cache.entry(uri.to_string()).or_insert(Value::Null);
            json_patch::patch(entry, patch)?;
            entry.clone()
        };
        let _ = self.tx.send(ResourceEvent {
            uri: uri.to_string(),
            patch: serde_json::to_value(patch)?,
            value: value.clone(),
        });
        Ok(value)
    }

    pub fn events(&self) -> broadcast::Receiver<ResourceEvent> {
        self.tx.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn patch_updates_cache_and_emits() {
        let store = ResourceStore::new();
        store.upsert("ui://surface/1", json!({"a": 1})).await;
        store.subscribe("ui://surface/1").await;
        let mut events = store.events();

        let patch: json_patch::Patch =
            serde_json::from_value(json!([{"op": "replace", "path": "/a", "value": 2}])).unwrap();
        let value = store.apply("ui://surface/1", &patch).await.unwrap();

        assert_eq!(value, json!({"a": 2}));
        assert_eq!(store.get("ui://surface/1").await, Some(json!({"a": 2})));

        let event = events.recv().await.unwrap();
        assert_eq!(event.uri, "ui://surface/1");
        assert_eq!(event.value, json!({"a": 2}));
    }
}
