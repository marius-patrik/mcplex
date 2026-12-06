use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

fn write_line(stdin: &mut impl Write, value: Value) {
    writeln!(stdin, "{value}").expect("write");
    stdin.flush().expect("flush");
}

fn read_json(reader: &mut impl BufRead) -> Value {
    let mut line = String::new();
    reader.read_line(&mut line).expect("read");
    serde_json::from_str(line.trim()).unwrap_or_else(|_| panic!("not json: {line}"))
}

#[test]
fn acp_initialize_new_and_prompt() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_mcp-harness"))
        .arg("acp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn acp");
    let mut stdin = child.stdin.take().expect("stdin");
    let mut reader = BufReader::new(child.stdout.take().expect("stdout"));

    write_line(
        &mut stdin,
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
    );
    let init = read_json(&mut reader);
    assert_eq!(init["result"]["agentInfo"]["name"], "mcp-harness");

    write_line(
        &mut stdin,
        json!({"jsonrpc": "2.0", "id": 2, "method": "session/new", "params": {"cwd": "/tmp"}}),
    );
    let new = read_json(&mut reader);
    let session = new["result"]["sessionId"]
        .as_str()
        .expect("session id")
        .to_string();

    write_line(
        &mut stdin,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "session/prompt",
            "params": {
                "sessionId": session,
                "prompt": [{"type": "text", "text": "finish now"}]
            }
        }),
    );

    let stop_reason = loop {
        let message = read_json(&mut reader);
        if message["id"] == 3 {
            break message["result"]["stopReason"]
                .as_str()
                .expect("stop reason")
                .to_string();
        }
        assert_eq!(message["method"], "session/update");
    };
    assert_eq!(stop_reason, "end_turn");

    drop(stdin);
    let _ = child.wait();
}
