//! A fake MCP stdio server: the real wire, in ~200 lines, for the host's tests.
//!
//! Modes (argv):
//! * `--tools N` — how many fake tools to advertise (default 5).
//! * `--error` — a `tools/call` answers `isError: true`.
//! * `--big` — a `tools/call` answers 400 KiB of text (to exercise the caps).
//! * `--die-after-init` — exit right after the initialize response.
//! * `--echo` — a `tools/call` echoes its arguments as JSON text.
//!
//! It is a workspace member so its build is covered by the same `cargo test --workspace` gate.

use std::io::{BufRead, Write};

use serde_json::{Value, json};

fn main() {
    let mut tools = 5usize;
    let mut error = false;
    let mut big = false;
    let mut die_after_init = false;
    let mut echo = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--tools" => {
                tools = args
                    .next()
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(5);
            }
            "--error" => error = true,
            "--big" => big = true,
            "--die-after-init" => die_after_init = true,
            "--echo" => echo = true,
            "--version" => {
                println!("codedon-fake-mcp 0.1.0");
                return;
            }
            _ => {}
        }
    }
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else {
            return;
        };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let id = message.get("id").cloned();
        let method = message.get("method").and_then(Value::as_str).unwrap_or("");
        // A notification has no id and gets no reply.
        let Some(id) = id else {
            continue;
        };
        let response = match method {
            "initialize" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2025-11-25",
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "codedon-fake-mcp", "version": "0.1.0"}
                }
            }),
            "server/discover" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {"code": -32601, "message": "method not found"}
            }),
            "tools/list" => {
                let list: Vec<Value> = (0..tools)
                    .map(|index| {
                        json!({
                            "name": format!("fake_tool_{index}"),
                            "description": format!("fake tool {index}"),
                            "inputSchema": {"type": "object", "properties": {}}
                        })
                    })
                    .collect();
                json!({"jsonrpc": "2.0", "id": id, "result": {"tools": list}})
            }
            "tools/call" => {
                let name = message
                    .get("params")
                    .and_then(|params| params.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or("unknown")
                    .to_string();
                let arguments = message
                    .get("params")
                    .and_then(|params| params.get("arguments"))
                    .cloned()
                    .unwrap_or(Value::Null);
                let text = if echo {
                    json!({"echoed": name, "arguments": arguments}).to_string()
                } else if big {
                    "x".repeat(400 * 1024)
                } else {
                    json!({"ok": true, "tool": name}).to_string()
                };
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{"type": "text", "text": text}],
                        "isError": error
                    }
                })
            }
            other => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {"code": -32601, "message": format!("method not found: {other}")}
            }),
        };
        let _ = writeln!(stdout, "{response}");
        let _ = stdout.flush();
        if method == "initialize" && die_after_init {
            return;
        }
    }
}
