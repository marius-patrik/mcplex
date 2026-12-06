#![cfg(feature = "embedded-db")]

use std::sync::Arc;

use mcplex::store::postgres::boot_embedded;
use mcplex::store::revisions::RevisionLog;
use mcplex::store::{Activation, Protocol, ServerRow, Store, Transport};
use serde_json::json;

/// Opt-in: boots the embedded Postgres install and proves the real schema,
/// registry CRUD, blob round-trip and time travel against it.
///
/// Run with:
/// `cargo test -p mcplex --features embedded-db --test embedded_pg -- --ignored`
#[tokio::test]
#[ignore = "requires the embedded Postgres install (or MCPLEX_PG_INSTALL_DIR)"]
async fn embedded_pg_store_and_time_travel() {
    let root = std::env::temp_dir().join(format!("mcplex-embedded-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();

    let (store, guard) = boot_embedded(Some(root.join("pgdata")))
        .await
        .expect("boot embedded postgres");
    let store: Arc<dyn Store> = Arc::new(store);
    let log = RevisionLog::new(store.clone());

    let row = ServerRow {
        id: "echo".into(),
        name: "echo".into(),
        protocol: Protocol::Mcp,
        transport: Transport::Stdio {
            cmd: "mcplex".into(),
            args: vec!["mcp".into()],
            env: Default::default(),
        },
        env_vault_refs: json!(null),
        activation: Activation::OnDemand,
        idle_ttl_secs: 300,
        enabled: true,
    };
    store.upsert_server(&row).await.unwrap();
    assert_eq!(
        store.get_server("echo").await.unwrap().unwrap().name,
        "echo"
    );
    assert!(store.remove_server("echo").await.unwrap());
    assert!(store.get_server("echo").await.unwrap().is_none());

    store.set_kv("x", &json!(1)).await.unwrap();
    log.record("test", "kv.set", "mcplex://kv/x", None, Some(&json!(1)))
        .await
        .unwrap();
    store.set_kv("x", &json!(2)).await.unwrap();
    log.record(
        "test",
        "kv.set",
        "mcplex://kv/x",
        Some(&json!(1)),
        Some(&json!(2)),
    )
    .await
    .unwrap();

    assert_eq!(store.get_kv("x").await.unwrap(), Some(json!(2)));
    assert_eq!(log.undo(1).await.unwrap(), 1);
    assert_eq!(store.get_kv("x").await.unwrap(), Some(json!(1)));
    assert_eq!(log.undo(1).await.unwrap(), 1);
    assert_eq!(store.get_kv("x").await.unwrap(), None);
    assert_eq!(log.redo(2).await.unwrap(), 2);
    assert_eq!(store.get_kv("x").await.unwrap(), Some(json!(2)));

    store.put_blob("hash", b"bytes").await.unwrap();
    assert_eq!(
        store.get_blob("hash").await.unwrap(),
        Some(b"bytes".to_vec())
    );

    drop(log);
    drop(store);
    drop(guard);
    let _ = std::fs::remove_dir_all(&root);
}
