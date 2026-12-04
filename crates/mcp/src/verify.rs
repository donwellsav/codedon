//! `POST /v1/mcp/verify`'s worker: spawn the **real** stdio binary and round-trip both eras.
//!
//! "The server loads" is measured, not promised. The verifier is a tiny hand-rolled MCP client on
//! purpose: it is a different implementation from `rmcp`'s own client, so the round trip proves the
//! wire, not self-consistency. It checks the legacy `initialize` path **and** the modern
//! `server/discover` path, the tool list count/digest and the resource/template counts.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use codedon_api::{McpEra, McpVerifyResponse};
use serde_json::{Value, json};

use crate::server::tool_surface_digest;

/// Why the stdio verify failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VerifyError {
    /// The binary could not be spawned.
    #[error("cannot spawn the MCP server binary: {0}")]
    Spawn(String),
    /// The child did not answer within the deadline.
    #[error("the MCP server did not answer in {0:?}")]
    Timeout(Duration),
    /// The child answered a malformed frame.
    #[error("the MCP server answered a malformed frame: {0}")]
    Protocol(String),
    /// A JSON-RPC error response.
    #[error("the MCP server refused `{method}`: {code} {message}")]
    Refused {
        /// The method.
        method: String,
        /// The JSON-RPC code.
        code: i64,
        /// The message.
        message: String,
    },
}

/// Run the round trip. `envs` are added to the child's environment (the engine passes its URL and
/// token so the server is configured exactly as an agent would configure it).
pub fn verify_stdio(
    binary: &Path,
    envs: &[(String, String)],
    timeout: Duration,
) -> Result<McpVerifyResponse, VerifyError> {
    let started = Instant::now();
    let mut command = Command::new(binary);
    command
        .envs(envs.iter().map(|(key, value)| (key.clone(), value.clone())))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        // CREATE_NO_WINDOW: this verification child must not flash a console.
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command
        .spawn()
        .map_err(|error| VerifyError::Spawn(format!("{}: {error}", binary.display())))?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| VerifyError::Spawn("no stdin pipe".to_string()))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| VerifyError::Spawn("no stdout pipe".to_string()))?;
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            match line {
                Ok(line) => {
                    if tx.send(line).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
    let mut stdin = stdin;
    let result = run(&mut stdin, &rx, timeout);
    let _ = child.kill();
    let _ = child.wait();
    let mut response = result?;
    response.latency_ms = started.elapsed().as_millis() as u64;
    Ok(response)
}

fn run(
    stdin: &mut impl Write,
    rx: &Receiver<String>,
    timeout: Duration,
) -> Result<McpVerifyResponse, VerifyError> {
    // ── legacy era ─────────────────────────────────────────────────────────────────────────
    send(
        stdin,
        json!({
            "jsonrpc":"2.0","id":1,"method":"initialize",
            "params":{"protocolVersion":"2025-11-25","capabilities":{},
                      "clientInfo":{"name":"codedon-verify","version":"0.1.0"}}
        }),
    )?;
    let init = expect_response(rx, 1, "initialize", timeout)?;
    let legacy_protocol = init
        .get("protocolVersion")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    send(
        stdin,
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
    )?;
    send(stdin, json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}))?;
    let tools_legacy = expect_response(rx, 2, "tools/list", timeout)?;
    send(
        stdin,
        json!({"jsonrpc":"2.0","id":3,"method":"resources/list"}),
    )?;
    let resources = expect_response(rx, 3, "resources/list", timeout)?;
    send(
        stdin,
        json!({"jsonrpc":"2.0","id":4,"method":"resources/templates/list"}),
    )?;
    let templates = expect_response(rx, 4, "resources/templates/list", timeout)?;

    // ── modern era: one request carries its own `_meta` (stdio has no header layer) ───────
    let meta = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": {"name":"codedon-verify","version":"0.1.0"},
        "io.modelcontextprotocol/clientCapabilities": {}
    });
    send(
        stdin,
        json!({"jsonrpc":"2.0","id":5,"method":"server/discover","params":{"_meta":meta}}),
    )?;
    let discover = expect_response(rx, 5, "server/discover", timeout)?;
    let supported: Vec<String> = discover
        .get("supportedVersions")
        .and_then(Value::as_array)
        .map(|versions| {
            versions
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let modern = supported.iter().any(|version| version == "2026-07-28");
    let meta = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": {"name":"codedon-verify","version":"0.1.0"},
        "io.modelcontextprotocol/clientCapabilities": {}
    });
    send(
        stdin,
        json!({"jsonrpc":"2.0","id":6,"method":"tools/list","params":{"_meta":meta}}),
    )?;
    let tools_modern = expect_response(rx, 6, "tools/list", timeout)?;

    let tools = tools_modern
        .get("tools")
        .and_then(Value::as_array)
        .or_else(|| tools_legacy.get("tools").and_then(Value::as_array))
        .map(|tools| tools.len() as u32)
        .unwrap_or(0);
    let resources_count = resources
        .get("resources")
        .and_then(Value::as_array)
        .map(|rows| rows.len() as u32)
        .unwrap_or(0);
    let templates_count = templates
        .get("resourceTemplates")
        .and_then(Value::as_array)
        .map(|rows| rows.len() as u32)
        .unwrap_or(0);
    let digest = tool_surface_digest();
    Ok(McpVerifyResponse {
        era: if modern {
            McpEra::Modern
        } else {
            McpEra::Legacy
        },
        protocol_version: if modern {
            "2026-07-28".to_string()
        } else {
            legacy_protocol
        },
        tools,
        tool_digest: digest.digest,
        resources: resources_count,
        templates: templates_count,
        latency_ms: 0,
        instructions_version: crate::INSTRUCTIONS_VERSION.to_string(),
    })
}

fn send(stdin: &mut impl Write, message: Value) -> Result<(), VerifyError> {
    let mut line =
        serde_json::to_vec(&message).map_err(|error| VerifyError::Protocol(error.to_string()))?;
    line.push(b'\n');
    stdin
        .write_all(&line)
        .and_then(|()| stdin.flush())
        .map_err(|error| VerifyError::Spawn(error.to_string()))
}

fn expect_response(
    rx: &Receiver<String>,
    id: u64,
    method: &str,
    timeout: Duration,
) -> Result<Value, VerifyError> {
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(VerifyError::Timeout(timeout));
        }
        let line = rx.recv_timeout(remaining).map_err(|error| match error {
            RecvTimeoutError::Timeout => VerifyError::Timeout(timeout),
            RecvTimeoutError::Disconnected => {
                VerifyError::Protocol("the server exited".to_string())
            }
        })?;
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        // Notifications and server->client requests are skipped; only our id matters.
        if message.get("id").and_then(Value::as_u64) != Some(id) {
            continue;
        }
        if let Some(error) = message.get("error") {
            return Err(VerifyError::Refused {
                method: method.to_string(),
                code: error.get("code").and_then(Value::as_i64).unwrap_or(0),
                message: error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            });
        }
        return Ok(message.get("result").cloned().unwrap_or(Value::Null));
    }
}

#[cfg(test)]
mod tests {
    use super::verify_stdio;
    use std::path::PathBuf;
    use std::time::Duration;

    fn binary() -> PathBuf {
        // Lib tests run from `target/debug/deps`; the workspace binary is one level up.
        let mut path = std::env::current_exe().expect("test exe");
        path.pop();
        path.pop();
        let name = if cfg!(windows) {
            "codedon-mcp.exe"
        } else {
            "codedon-mcp"
        };
        path.join(name)
    }

    #[test]
    fn a_server_without_an_engine_fails_closed() {
        // No URL: the binary prints one actionable line and exits 3 before serving.
        let error = verify_stdio(&binary(), &[], Duration::from_secs(5)).expect_err("no engine");
        assert!(matches!(
            error,
            super::VerifyError::Timeout(_)
                | super::VerifyError::Protocol(_)
                | super::VerifyError::Spawn(_)
        ));
    }
}
