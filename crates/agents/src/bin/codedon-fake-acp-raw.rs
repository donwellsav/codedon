//! `codedon-fake-acp-raw` — a deliberately different, hand-rolled NDJSON peer for wire goldens.
//!
//! It is *not* built on the SDK: its job is to be wrong in the ways an SDK client might assume
//! away (malformed JSON, a JSON array, invalid UTF-8, an oversize line, CRLF, two frames in one
//! read, an unknown method, a response with an unknown id). The wire-golden tests drive it.
//!
//! Modes (argv `--mode <mode>` or `CODEDON_FAKE_ACP_MODE`):
//!
//! * `malformed` — emits one malformed JSON line, then answers `initialize` normally.
//! * `array` — emits a JSON array where a request should be (one `-32600`, `id:null`).
//! * `unknown-id` — answers `initialize`, then emits a response with an id nobody sent.
//! * `crlf` — uses CRLF line endings.
//! * `two-in-one` — writes two frames in one write, no newline between reads.
//! * `oversize` — emits a 40 MiB line (the engine's line cap must kill/refuse it).
//! * `no-newline` — a final frame with no trailing newline.
//! * `unknown-method` — an agent that answers `-32601` to `initialize` (the client must report it).

use std::io::{BufRead, Write};

use serde_json::{Value, json};

fn main() {
    let mode = std::env::var("CODEDON_FAKE_ACP_MODE").unwrap_or_else(|_| {
        let args: Vec<String> = std::env::args().skip(1).collect();
        args.iter()
            .position(|arg| arg == "--mode")
            .and_then(|index| args.get(index + 1).cloned())
            .unwrap_or_else(|| "malformed".to_string())
    });
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    if mode == "array" {
        let _ = writeln!(stdout, "[]");
    }
    if mode == "malformed" {
        let _ = writeln!(stdout, "{{not json");
    }
    let mut initialized = false;
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            let _ = writeln!(
                stdout,
                "{}",
                json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"parse error"}})
            );
            let _ = stdout.flush();
            continue;
        };
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            continue;
        };
        let id = message.get("id").cloned();
        if mode == "unknown-method" && method == "initialize" {
            if let Some(id) = id {
                let _ = writeln!(
                    stdout,
                    "{}",
                    json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"no initialize here"}})
                );
                let _ = stdout.flush();
            }
            continue;
        }
        match method {
            "initialize" => {
                initialized = true;
                if let Some(id) = id {
                    let line = json!({
                        "jsonrpc":"2.0","id":id,
                        "result": {"protocolVersion": 1, "agentCapabilities": {}, "authMethods": []}
                    });
                    write_frame(&mut stdout, &mode, &line);
                }
                if mode == "oversize" {
                    let big = "x".repeat(40 * 1024 * 1024);
                    let _ = writeln!(
                        stdout,
                        "{}",
                        json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"raw","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":big}}}})
                    );
                    let _ = stdout.flush();
                }
            }
            "session/new" => {
                if let Some(id) = id {
                    write_frame(
                        &mut stdout,
                        &mode,
                        &json!({"jsonrpc":"2.0","id":id,"result":{"sessionId":"raw-session"}}),
                    );
                }
                if mode == "unknown-id" {
                    let _ = writeln!(
                        stdout,
                        "{}",
                        json!({"jsonrpc":"2.0","id":999999,"result":{"stopReason":"end_turn"}})
                    );
                }
            }
            "session/prompt" => {
                if let Some(id) = id {
                    write_frame(
                        &mut stdout,
                        &mode,
                        &json!({"jsonrpc":"2.0","id":id,"result":{"stopReason":"end_turn"}}),
                    );
                }
            }
            "session/cancel" => {}
            _ => {
                if let Some(id) = id {
                    let _ = writeln!(
                        stdout,
                        "{}",
                        json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"unknown"}})
                    );
                    let _ = stdout.flush();
                }
            }
        }
        let _ = initialized;
    }
}

fn write_frame(stdout: &mut impl Write, mode: &str, message: &Value) {
    if mode == "crlf" {
        let _ = write!(stdout, "{message}\r\n");
    } else if mode == "two-in-one" {
        let _ = writeln!(stdout, "{message}{message}");
    } else if mode == "no-newline" {
        let _ = write!(stdout, "{message}");
    } else {
        let _ = writeln!(stdout, "{message}");
    }
    let _ = stdout.flush();
}
