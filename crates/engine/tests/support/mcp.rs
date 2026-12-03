//! A real-stdio MCP client shared by the engine gates.
//!
//! The server is spawned exactly as an agent would spawn it (`CODEDON_ENGINE_URL` +
//! `CODEDON_ENGINE_TOKEN`) and driven over newline JSON-RPC. Every gate that needs the real binary
//! uses this one client, so a wire change is exercised everywhere instead of by private copies.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// The workspace root (this test crate is `<root>/crates/engine`).
pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

/// Resolve the built `codedon-mcp` binary: `CODEDON_MCP_BIN`, then `target/{debug,release}`.
pub fn find_mcp_binary() -> Option<PathBuf> {
    if let Some(value) = std::env::var_os("CODEDON_MCP_BIN") {
        let path = PathBuf::from(value);
        if path.is_file() {
            return Some(path);
        }
    }
    let exe = if cfg!(windows) {
        "codedon-mcp.exe"
    } else {
        "codedon-mcp"
    };
    [
        repo_root().join("target/debug"),
        repo_root().join("target/release"),
    ]
    .into_iter()
    .map(|profile| profile.join(exe))
    .find(|path| path.is_file())
}

/// A spawned stdio MCP server, killed on drop.
pub struct McpChild {
    process: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl McpChild {
    /// Spawn the server against a running engine.
    pub fn spawn(binary: &Path, port: u16, token: &str) -> Self {
        let mut process = Command::new(binary)
            .env("CODEDON_ENGINE_URL", format!("http://127.0.0.1:{port}"))
            .env("CODEDON_ENGINE_TOKEN", token)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn codedon-mcp");
        let stdin = process.stdin.take().expect("stdin");
        let stdout = BufReader::new(process.stdout.take().expect("stdout"));
        Self {
            process,
            stdin,
            stdout,
            next_id: 1,
        }
    }

    /// One JSON-RPC request; notifications and unrelated responses are skipped.
    pub fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let message = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        writeln!(self.stdin, "{message}").expect("write request");
        self.stdin.flush().expect("flush");
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            assert!(Instant::now() < deadline, "no response to {method}");
            let mut line = String::new();
            if self.stdout.read_line(&mut line).expect("read") == 0 {
                panic!("MCP server closed stdout before answering {method}");
            }
            let Ok(value) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if value.get("id").and_then(Value::as_u64) == Some(id) {
                return value;
            }
        }
    }

    /// The legacy-era handshake every gate uses.
    pub fn initialize(&mut self) {
        let response = self.request(
            "initialize",
            json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "engine-gate", "version": "0.1.0"}
            }),
        );
        assert!(response.get("result").is_some(), "initialize: {response}");
        writeln!(
            self.stdin,
            "{}",
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
        )
        .expect("initialized notification");
        self.stdin.flush().expect("flush");
    }

    /// The declared tool names, in `tools/list` order.
    pub fn tools(&mut self) -> Vec<String> {
        let listed = self.request("tools/list", json!({}));
        listed["result"]["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .filter_map(|tool| tool["name"].as_str().map(str::to_string))
            .collect()
    }

    /// Call a tool and return its structured result. `isError` panics (the caller expected success).
    pub fn call(&mut self, tool: &str, arguments: Value) -> Value {
        let result = self.call_raw(tool, arguments);
        if result.get("isError").and_then(Value::as_bool) == Some(true) {
            panic!("tool {tool} returned isError: {result}");
        }
        structured(&result)
    }

    /// Call a tool and return the structured **error** (a typed tool refusal).
    pub fn call_error(&mut self, tool: &str, arguments: Value) -> Value {
        let result = self.call_raw(tool, arguments);
        assert_eq!(
            result.get("isError").and_then(Value::as_bool),
            Some(true),
            "tool {tool} was expected to refuse: {result}"
        );
        structured(&result)
    }

    fn call_raw(&mut self, tool: &str, arguments: Value) -> Value {
        let response = self.request("tools/call", json!({"name": tool, "arguments": arguments}));
        response.get("result").cloned().unwrap_or_else(|| {
            panic!("tools/call {tool} failed: {response}");
        })
    }
}

/// The tool's structured content (rmcp serialises it as `structuredContent`).
fn structured(result: &Value) -> Value {
    result
        .get("structuredContent")
        .cloned()
        .unwrap_or_else(|| panic!("tool result carried no structured content: {result}"))
}

impl Drop for McpChild {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}
