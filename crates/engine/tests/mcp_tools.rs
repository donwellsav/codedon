//! Phase B1b MCP gate: real `codedon-mcp` stdio process → real engine → real sidecar.
//!
//! The server is spawned exactly as an agent would spawn it (`CODEDON_ENGINE_URL` +
//! `CODEDON_ENGINE_TOKEN`) and driven over JSON-RPC. The tools called here are the new B1b ones:
//! `fmt_capabilities` / `fmt_detect` (the sidecar family that was previously refused),
//! `library_extras` and `repo_index_search`. The engine runs with the library fixture and the real
//! `fmtmcp` binary; without the binaries the test skips with the exact reason.

mod support;

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use codedon_model::AbsolutePath;
use codedond::client::HttpRequest;
use serde_json::{Value, json};
use support::library_fixture::LibraryFixture;
use support::{EngineProcess, TestDataDir, authenticated, request as send_request};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn find_binary(name: &str) -> Option<PathBuf> {
    let exe = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    if let Some(value) = std::env::var_os("CODEDON_MCP_BIN") {
        let path = PathBuf::from(value);
        if path.is_file() {
            return Some(path);
        }
    }
    [
        repo_root().join("target/debug").join(&exe),
        repo_root().join("target/release").join(&exe),
    ]
    .into_iter()
    .find(|path| path.is_file())
}

fn find_sidecar() -> Option<PathBuf> {
    if let Some(value) = std::env::var_os("CODEDON_FMTMCP_BIN") {
        let path = PathBuf::from(value);
        return path.is_file().then_some(path);
    }
    let exe = if cfg!(windows) {
        "fmtmcp.exe"
    } else {
        "fmtmcp"
    };
    ["release", "debug"].iter().find_map(|profile| {
        let path = repo_root().join("tools/fmt/target").join(profile).join(exe);
        path.is_file().then_some(path)
    })
}

struct McpChild {
    process: Child,
    stdin: std::process::ChildStdin,
    stdout: BufReader<std::process::ChildStdout>,
    next_id: u64,
}

impl McpChild {
    fn spawn(binary: &Path, port: u16, token: &str) -> Self {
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

    fn request(&mut self, method: &str, params: Value) -> Value {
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

    fn initialize(&mut self) {
        let response = self.request(
            "initialize",
            json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "b1b-gate", "version": "0.1.0"}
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

    fn call(&mut self, tool: &str, arguments: Value) -> Value {
        let response = self.request("tools/call", json!({"name": tool, "arguments": arguments}));
        let result = response.get("result").cloned().unwrap_or_else(|| {
            panic!("tools/call {tool} failed: {response}");
        });
        if result.get("isError").and_then(Value::as_bool) == Some(true) {
            panic!("tool {tool} returned isError: {result}");
        }
        result
    }
}

impl Drop for McpChild {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

#[test]
fn the_new_tools_round_trip_through_the_real_mcp_server() {
    let Some(mcp_binary) = find_binary("codedon-mcp") else {
        eprintln!("SKIP: no codedon-mcp binary is built on this host");
        return;
    };
    let Some(sidecar) = find_sidecar() else {
        eprintln!("SKIP: no fmtmcp sidecar is built on this host");
        return;
    };
    let library = LibraryFixture::build();
    let data = TestDataDir::new();
    let workspace = tempfile::TempDir::new().expect("workspace");
    std::fs::write(workspace.path().join("notes.md"), "# Notes\n\nBody.\n").expect("write");
    let engine = EngineProcess::spawn(
        data,
        &[
            ("CODEDON_LIBRARY_ROOT", &library.env_value()),
            ("CODEDON_FMTMCP_BIN", &sidecar.to_string_lossy()),
            ("CODEDON_MCP_BIN", &mcp_binary.to_string_lossy()),
        ],
        false,
    );
    // Register one trusted workspace for the path-based fmt tools.
    let root_path = AbsolutePath::parse_host(&workspace.path().to_string_lossy()).expect("path");
    let request = authenticated(
        &engine.token(),
        HttpRequest::post("/v1/workspaces")
            .with_header("Content-Type", "application/json")
            .with_body(
                serde_json::to_vec(&json!({
                    "path": root_path.as_str(), "name": "mcp", "trust": true
                }))
                .expect("body"),
            ),
    );
    let response = send_request(engine.port(), &request);
    assert!(matches!(response.status, 200 | 201));
    let workspace_id = serde_json::from_slice::<Value>(&response.body).expect("json")["workspace"]
        ["id"]
        .as_str()
        .expect("workspace id")
        .to_string();

    let mut mcp = McpChild::spawn(&mcp_binary, engine.port(), &engine.token().to_hex());
    mcp.initialize();

    // The surface count is the pinned digest count, and the previously refused family is present.
    let listed = mcp.request("tools/list", json!({}));
    let tools = listed["result"]["tools"].as_array().expect("tools");
    let names: Vec<&str> = tools
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    for expected in [
        "fmt_capabilities",
        "fmt_detect",
        "fmt_inspect",
        "fmt_extract_text",
        "fmt_convert",
        "library_extras",
        "repo_index",
        "repo_index_search",
    ] {
        assert!(
            names.contains(&expected),
            "{expected} is not declared: {names:?}"
        );
    }
    assert_eq!(names.len(), 45);

    let capabilities = mcp.call("fmt_capabilities", json!({}));
    assert!(
        capabilities.to_string().contains("fmt_detect"),
        "capabilities: {capabilities}"
    );
    let detect = mcp.call(
        "fmt_detect",
        json!({"root": format!("workspace:{workspace_id}"), "path": "notes.md"}),
    );
    assert!(
        detect.to_string().contains("fmt_detect"),
        "detect: {detect}"
    );
    let extras = mcp.call("library_extras", json!({}));
    assert!(extras.to_string().contains("wiki"), "extras: {extras}");
    let page = mcp.call("library_extras", json!({"extra": "wiki"}));
    assert!(page.to_string().contains("Open"), "wiki page: {page}");
    let indexes = mcp.call("repo_index_search", json!({}));
    assert!(indexes.to_string().contains("repos"), "indexes: {indexes}");
}
