#![allow(unused_crate_dependencies)]

use std::{process::Stdio, time::Duration};

use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout, Command},
    time::timeout,
};

const TIMEOUT: Duration = Duration::from_secs(10);

async fn send(stdin: &mut ChildStdin, message: Value) {
    let mut line = serde_json::to_vec(&message).expect("request serialises");
    line.push(b'\n');
    stdin.write_all(&line).await.expect("write request");
    stdin.flush().await.expect("flush request");
}

async fn receive(reader: &mut BufReader<ChildStdout>) -> Value {
    let mut line = String::new();
    let read = timeout(TIMEOUT, reader.read_line(&mut line))
        .await
        .expect("server response timed out")
        .expect("read server response");
    assert!(read > 0, "server closed stdout before responding");
    serde_json::from_str(line.trim()).expect("server response is JSON")
}

async fn request(
    stdin: &mut ChildStdin,
    reader: &mut BufReader<ChildStdout>,
    id: u64,
    method: &str,
    params: Value,
) -> Value {
    send(
        stdin,
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }),
    )
    .await;
    let response = receive(reader).await;
    assert_eq!(response["id"], id);
    assert!(
        response.get("error").is_none(),
        "unexpected protocol error: {response}"
    );
    response["result"].clone()
}

async fn call_tool(
    stdin: &mut ChildStdin,
    reader: &mut BufReader<ChildStdout>,
    id: u64,
    name: &str,
    arguments: Value,
) -> Value {
    request(
        stdin,
        reader,
        id,
        "tools/call",
        json!({ "name": name, "arguments": arguments }),
    )
    .await
}

#[tokio::test]
async fn stdio_initialize_tools_and_resources() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_mcp-ui"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .expect("spawn mcp-ui binary");

    let mut stdin = child.stdin.take().expect("stdin is piped");
    let mut reader = BufReader::new(child.stdout.take().expect("stdout is piped"));

    let initialized = request(
        &mut stdin,
        &mut reader,
        1,
        "initialize",
        json!({
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": { "name": "mcp-ui-test", "version": "0.1.0" }
        }),
    )
    .await;
    assert!(initialized["capabilities"]["tools"].is_object());
    assert!(initialized["capabilities"]["resources"].is_object());

    send(
        &mut stdin,
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
    )
    .await;

    let tools = request(&mut stdin, &mut reader, 2, "tools/list", json!({})).await;
    let names = tools["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .map(|tool| tool["name"].as_str().expect("tool name"))
        .collect::<Vec<_>>();
    assert_eq!(names, vec!["ui.compose", "ui.patch", "ui.converse"]);

    let empty = request(&mut stdin, &mut reader, 3, "resources/list", json!({})).await;
    assert_eq!(empty["resources"].as_array().unwrap().len(), 0);

    let composed = call_tool(
        &mut stdin,
        &mut reader,
        4,
        "ui.compose",
        json!({
            "surface_id": "demo",
            "ast": {
                "title": "Demo",
                "nodes": [
                    { "type": "text", "text": "hello" },
                    { "type": "future-widget", "payload": { "kept": true } }
                ]
            }
        }),
    )
    .await;
    assert_eq!(composed["structuredContent"]["uri"], "ui://surface/demo");

    let listed = request(&mut stdin, &mut reader, 5, "resources/list", json!({})).await;
    let resources = listed["resources"].as_array().expect("resources array");
    assert_eq!(resources.len(), 1);
    assert_eq!(resources[0]["uri"], "ui://surface/demo");
    assert_eq!(resources[0]["mimeType"], "application/json");

    let read = request(
        &mut stdin,
        &mut reader,
        6,
        "resources/read",
        json!({ "uri": "ui://surface/demo" }),
    )
    .await;
    let contents = read["contents"].as_array().expect("contents array");
    assert_eq!(contents[0]["mimeType"], "application/json");
    let surface: Value =
        serde_json::from_str(contents[0]["text"].as_str().unwrap()).expect("resource text is JSON");
    assert_eq!(surface["type"], "surface");
    assert_eq!(surface["id"], "demo");
    assert_eq!(surface["rev"], 1);
    assert_eq!(surface["nodes"][1]["type"], "future-widget");
    assert_eq!(surface["nodes"][1]["payload"]["kept"], true);

    let patched = call_tool(
        &mut stdin,
        &mut reader,
        7,
        "ui.patch",
        json!({
            "surface_id": "demo",
            "patch": [
                { "op": "add", "path": "/nodes/-", "value": { "type": "button", "label": "Go" } }
            ]
        }),
    )
    .await;
    assert_eq!(patched["structuredContent"]["uri"], "ui://surface/demo");
    assert_eq!(patched["structuredContent"]["rev"], 2);

    let read_after_patch = request(
        &mut stdin,
        &mut reader,
        8,
        "resources/read",
        json!({ "uri": "ui://surface/demo" }),
    )
    .await;
    let surface: Value = serde_json::from_str(
        read_after_patch["contents"][0]["text"]
            .as_str()
            .expect("resource text"),
    )
    .expect("resource text is JSON");
    assert_eq!(surface["rev"], 2);
    assert_eq!(surface["nodes"].as_array().unwrap().len(), 3);

    let invalid = call_tool(
        &mut stdin,
        &mut reader,
        9,
        "ui.patch",
        json!({
            "surface_id": "demo",
            "patch": [{ "op": "remove", "path": "/nodes/99" }]
        }),
    )
    .await;
    assert_eq!(invalid["isError"], true);
    assert_eq!(invalid["structuredContent"]["error"], "invalid_patch");

    let still_at_two = request(
        &mut stdin,
        &mut reader,
        10,
        "resources/read",
        json!({ "uri": "ui://surface/demo" }),
    )
    .await;
    let surface: Value = serde_json::from_str(
        still_at_two["contents"][0]["text"]
            .as_str()
            .expect("resource text"),
    )
    .expect("resource text is JSON");
    assert_eq!(surface["rev"], 2);

    let converse_args = json!({
        "purpose": "Explain the result",
        "key_facts": ["the build passed", "two warnings remain"],
        "surface_uri": "ui://surface/demo"
    });
    let first = call_tool(
        &mut stdin,
        &mut reader,
        11,
        "ui.converse",
        converse_args.clone(),
    )
    .await;
    let second = call_tool(&mut stdin, &mut reader, 12, "ui.converse", converse_args).await;
    assert_eq!(
        first["structuredContent"]["uri"],
        second["structuredContent"]["uri"]
    );

    let converse_uri = first["structuredContent"]["uri"]
        .as_str()
        .expect("converse uri");
    let converse_read = request(
        &mut stdin,
        &mut reader,
        13,
        "resources/read",
        json!({ "uri": converse_uri }),
    )
    .await;
    let surface: Value = serde_json::from_str(
        converse_read["contents"][0]["text"]
            .as_str()
            .expect("resource text"),
    )
    .expect("resource text is JSON");
    assert_eq!(surface["rev"], 1);
    assert_eq!(surface["nodes"][0]["type"], "text");
    assert_eq!(surface["nodes"][1]["type"], "markdown");
    assert_eq!(surface["nodes"][2]["type"], "converse");
    assert_eq!(surface["nodes"][2]["surface_uri"], "ui://surface/demo");

    drop(stdin);
    let _ = timeout(TIMEOUT, child.wait()).await;
}
