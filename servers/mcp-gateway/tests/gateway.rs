use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use mcp_gateway::Gateway;
use mcp_gateway::types::{CompleteParams, EmbedParams, Message};
use serde_json::{Value, json};
use tokio::net::TcpListener;

async fn spawn(router: Router) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    (format!("http://{addr}"), handle)
}

async fn mock_models() -> Json<Value> {
    Json(json!({
        "object": "list",
        "data": [
            {
                "id": "openai/gpt-4o",
                "object": "model",
                "owned_by": "openai",
                "model_info": {"max_input_tokens": 128000}
            },
            {
                "id": "local-model",
                "object": "model",
                "context": 4096
            }
        ]
    }))
}

async fn mock_complete(Json(body): Json<Value>) -> Json<Value> {
    assert_eq!(body["model"], "test-model");
    assert_eq!(body["messages"][0]["role"], "user");
    assert_eq!(body["messages"][0]["content"], "hello");
    assert_eq!(body["temperature"], 0.2);
    assert_eq!(body["max_tokens"], 64);
    assert_eq!(body["tools"][0]["function"]["name"], "lookup");

    Json(json!({
        "id": "chatcmpl-1",
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": "hello from upstream",
                "tool_calls": [{
                    "id": "call_1",
                    "type": "function",
                    "function": {
                        "name": "lookup",
                        "arguments": "{\"q\":\"x\"}"
                    }
                }]
            },
            "finish_reason": "tool_calls"
        }],
        "usage": {
            "prompt_tokens": 3,
            "completion_tokens": 5,
            "total_tokens": 8
        }
    }))
}

async fn mock_embed(Json(body): Json<Value>) -> Json<Value> {
    assert_eq!(body["model"], "embed-model");
    assert_eq!(body["input"], json!(["a", "b"]));

    Json(json!({
        "object": "list",
        "data": [
            {"object": "embedding", "index": 1, "embedding": [3.0, 4.0]},
            {"object": "embedding", "index": 0, "embedding": [1.0, 2.0]}
        ],
        "model": "embed-model",
        "usage": {"prompt_tokens": 2, "total_tokens": 2}
    }))
}

async fn mock_bad_gateway() -> (StatusCode, &'static str) {
    (StatusCode::BAD_GATEWAY, "gateway down for maintenance")
}

#[tokio::test]
async fn models_uses_upstream_fields_with_defaults() {
    let router = Router::new().route("/v1/models", get(mock_models));
    let (base_url, handle) = spawn(router).await;

    let gateway = Gateway::new(base_url, None);
    let response = gateway.models().await.expect("models should succeed");

    assert_eq!(response.models.len(), 2);
    assert_eq!(response.models[0].id, "openai/gpt-4o");
    assert_eq!(response.models[0].provider, "openai");
    assert_eq!(response.models[0].context, 128000);
    assert_eq!(response.models[1].id, "local-model");
    assert_eq!(response.models[1].provider, "litellm");
    assert_eq!(response.models[1].context, 4096);

    handle.abort();
}

#[tokio::test]
async fn complete_forwards_request_and_maps_tool_calls() {
    let router = Router::new().route("/v1/chat/completions", post(mock_complete));
    let (base_url, handle) = spawn(router).await;

    let gateway = Gateway::new(base_url, None);
    let params = CompleteParams {
        model: "test-model".to_string(),
        messages: vec![Message {
            role: "user".to_string(),
            content: "hello".to_string(),
        }],
        tools: Some(vec![json!({
            "type": "function",
            "function": {"name": "lookup", "parameters": {"type": "object"}}
        })]),
        temperature: Some(0.2),
        max_tokens: Some(64),
    };

    let response = gateway
        .complete(&params)
        .await
        .expect("completion should succeed");

    assert_eq!(response.content, "hello from upstream");
    assert_eq!(response.usage["total_tokens"], 8);

    let calls = response
        .tool_calls
        .as_ref()
        .and_then(Value::as_array)
        .expect("tool_calls should be an array");
    assert_eq!(calls[0]["id"], "call_1");
    assert_eq!(calls[0]["type"], "function");
    assert_eq!(calls[0]["function"]["name"], "lookup");
    assert_eq!(calls[0]["function"]["arguments"], "{\"q\":\"x\"}");

    handle.abort();
}

#[tokio::test]
async fn embed_returns_embeddings_in_index_order() {
    let router = Router::new().route("/v1/embeddings", post(mock_embed));
    let (base_url, handle) = spawn(router).await;

    let gateway = Gateway::new(base_url, None);
    let params = EmbedParams {
        model: "embed-model".to_string(),
        input: vec!["a".to_string(), "b".to_string()],
    };

    let response = gateway
        .embed(&params)
        .await
        .expect("embedding should succeed");
    assert_eq!(response.embeddings, vec![vec![1.0, 2.0], vec![3.0, 4.0]]);

    handle.abort();
}

#[tokio::test]
async fn non_2xx_is_a_typed_error_with_status_and_body() {
    let router = Router::new().route("/v1/models", get(mock_bad_gateway));
    let (base_url, handle) = spawn(router).await;

    let gateway = Gateway::new(base_url, None);
    let error = gateway
        .models()
        .await
        .expect_err("502 must not be a success");

    assert_eq!(error.status, Some(502));
    let excerpt = error.body_excerpt.expect("body excerpt should be present");
    assert!(excerpt.contains("gateway down"));

    handle.abort();
}

#[tokio::test]
async fn unreachable_upstream_is_a_typed_error() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);

    let gateway = Gateway::new(format!("http://{addr}"), None);
    let error = gateway
        .models()
        .await
        .expect_err("connection refusal must not be a success");

    assert_eq!(error.status, None);
    assert!(error.message.contains("request failed"));
}

#[test]
fn stdio_lists_exactly_the_three_gateway_tools() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_mcp-gateway"))
        .env("LITELLM_BASE_URL", "http://127.0.0.1:1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("mcp-gateway binary should start");

    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();

    let (tx, rx) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if tx.send(line.clone()).is_err() {
                        break;
                    }
                }
            }
        }
    });

    let messages = [
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "gateway-test", "version": "0.0.0"}
            }
        }),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
    ];

    for message in messages {
        writeln!(stdin, "{}", serde_json::to_string(&message).unwrap()).unwrap();
    }
    stdin.flush().unwrap();

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut tools: Option<Vec<Value>> = None;
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        if remaining.is_zero() {
            break;
        }
        let Ok(line) = rx.recv_timeout(remaining) else {
            break;
        };
        let Ok(value) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        if value.get("id") == Some(&json!(2)) {
            tools = Some(
                value["result"]["tools"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default(),
            );
            break;
        }
    }

    child.kill().ok();
    let _ = child.wait();
    let _ = reader.join();

    let tools = tools.expect("server should answer tools/list");
    let mut names: Vec<String> = tools
        .iter()
        .map(|tool| {
            tool["name"]
                .as_str()
                .expect("tool name should be a string")
                .to_string()
        })
        .collect();
    names.sort();

    assert_eq!(
        names,
        vec!["gateway.complete", "gateway.embed", "gateway.models"]
    );
    for tool in &tools {
        assert_eq!(tool["inputSchema"]["type"], "object");
    }
}
