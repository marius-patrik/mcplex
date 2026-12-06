use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

fn line(value: Value) -> String {
    format!("{value}\n")
}

#[test]
fn mcp_initialize_and_tools_list_over_stdio() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_mcp-harness"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn mcp-harness");

    {
        let stdin = child.stdin.as_mut().expect("stdin");
        stdin
            .write_all(
                line(json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "initialize",
                    "params": {
                        "protocolVersion": "2025-06-18",
                        "capabilities": {},
                        "clientInfo": {"name": "test", "version": "0.1.0"}
                    }
                }))
                .as_bytes(),
            )
            .expect("write initialize");
        stdin
            .write_all(
                line(json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).as_bytes(),
            )
            .expect("write initialized");
        stdin
            .write_all(
                line(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}))
                    .as_bytes(),
            )
            .expect("write list");
        stdin.flush().expect("flush");
    }
    drop(child.stdin.take());

    let output = child.wait_with_output().expect("wait");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let messages: Vec<Value> = stdout
        .lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();

    assert!(
        messages.iter().any(|message| message["id"] == 1),
        "no initialize response; stdout={stdout} stderr={stderr}"
    );
    let tools = messages
        .iter()
        .find(|message| message["id"] == 2)
        .and_then(|message| message["result"]["tools"].as_array())
        .unwrap_or_else(|| panic!("no tools/list response; stdout={stdout} stderr={stderr}"));

    let names: Vec<&str> = tools
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    for expected in [
        "harness.spawn",
        "harness.status",
        "harness.cancel",
        "harness.rewind",
    ] {
        assert!(names.contains(&expected), "missing {expected} in {names:?}");
    }
}
