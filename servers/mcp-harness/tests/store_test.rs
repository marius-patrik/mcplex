use mcp_harness::models::ArtifactKind;
use mcp_harness::store::{HarnessStore, MemHarnessStore, NewTaskEvent, PgHarnessStore, TaskRecord};
use serde_json::json;
use uuid::Uuid;

#[tokio::test]
async fn mem_store_crud_and_events() {
    let store = MemHarnessStore::new();
    let mut task = TaskRecord::new("goal", "criteria", 3);
    store.create_task(&task).await.expect("create");
    assert_eq!(store.get_task(task.id).await.unwrap().unwrap().goal, "goal");

    task.tick = 2;
    store.put_task(&task).await.expect("put");
    assert_eq!(store.get_task(task.id).await.unwrap().unwrap().tick, 2);
    assert_eq!(store.list_tasks().await.unwrap().len(), 1);

    let event = NewTaskEvent {
        task_id: task.id,
        kind: "thought".to_string(),
        tick: 1,
        payload: json!({"intent": "check_done"}),
    };
    let seq = store.append_event(&event).await.expect("event");
    assert!(seq > 0);
    assert_eq!(store.events(task.id).await.unwrap().len(), 1);
    assert_eq!(store.events_after(task.id, seq).await.unwrap().len(), 0);

    let artifact = mcp_harness::models::Artifact {
        id: Uuid::new_v4(),
        kind: ArtifactKind::Memory,
        name: "calc".to_string(),
        summary: "addition notes".to_string(),
        content: "always carry the one".to_string(),
        xp: 0.0,
        level: 0,
    };
    store.put_artifact(&artifact).await.expect("artifact");
    assert!(store.get_artifact(artifact.id).await.unwrap().is_some());
    assert_eq!(store.list_artifacts().await.unwrap().len(), 1);
    let hits = store.search_artifacts("addition", 10).await.unwrap();
    assert_eq!(hits.len(), 1);
    assert!(
        store
            .search_artifacts("missing", 10)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
#[ignore = "requires DATABASE_URL pointing at Postgres"]
async fn pg_store_schema_is_idempotent() {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    };
    let store = PgHarnessStore::connect(&url).await.expect("connect");
    store.migrate().await.expect("second migrate");
    store.migrate().await.expect("third migrate");

    let mut task = TaskRecord::new("pg goal", "pg criteria", 2);
    task.metadata = json!({"test": true});
    let id = task.id;
    store.create_task(&task).await.expect("create");
    task.tick = 1;
    store.put_task(&task).await.expect("put");
    let loaded = store.get_task(id).await.unwrap().expect("get");
    assert_eq!(loaded.tick, 1);

    let event = NewTaskEvent {
        task_id: id,
        kind: "thought".to_string(),
        tick: 1,
        payload: json!({"x": 1}),
    };
    store.append_event(&event).await.expect("event");
    assert_eq!(store.events(id).await.unwrap().len(), 1);
}
