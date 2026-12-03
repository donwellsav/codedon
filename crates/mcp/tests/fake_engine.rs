//! Fake-engine MCP round trip: the **real** stdio server against a hand-rolled `/v1` stub.
//!
//! The engine gates (`crates/engine/tests/mcp_terminal.rs`) prove the tools against a real
//! `codedond`; this test proves the wire the server itself sends without needing an engine binary:
//! the exact `/v1` route, the JSON body (argv-only — no `command` key ever), the focus projection,
//! the typed error passthrough and the transcript write (content + path + SHA-256).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const WORKSPACE: &str = "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6";
const UNTRUSTED: &str = "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f7";
const SESSION: &str = "term-01ARZ3NDEKTSV4RRFFQ69G5FAV";

type RecordedRequest = (String, String, String);

/// A single-connection-at-a-time fake `/v1` engine that records every request body.
struct FakeEngine {
    port: u16,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
}

impl FakeEngine {
    fn start() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind fake engine");
        let port = listener.local_addr().expect("addr").port();
        let requests: Arc<Mutex<Vec<RecordedRequest>>> = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&requests);
        std::thread::spawn(move || {
            for incoming in listener.incoming() {
                let Ok(mut stream) = incoming else { continue };
                let Some((method, path, body)) = read_request(&mut stream) else {
                    continue;
                };
                if let Ok(mut rows) = recorded.lock() {
                    rows.push((method.clone(), path.clone(), body.clone()));
                }
                let (status, response) = route(&method, &path, &body);
                let text = response.to_string();
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: \
                     {}\r\nConnection: close\r\n\r\n{text}",
                    text.len()
                );
                let _ = stream.flush();
            }
        });
        Self { port, requests }
    }

    fn requests(&self) -> Vec<RecordedRequest> {
        self.requests.lock().expect("requests").clone()
    }

    fn last_body(&self, method: &str, suffix: &str) -> Value {
        let body = self
            .requests()
            .into_iter()
            .rev()
            .find(|(recorded_method, path, _)| recorded_method == method && path.ends_with(suffix))
            .map(|(_, _, body)| body)
            .unwrap_or_else(|| panic!("no recorded {method} …{suffix}"));
        serde_json::from_str(&body).expect("recorded body is JSON")
    }
}

fn find_header_end(bytes: &[u8]) -> Option<usize> {
    bytes.windows(4).position(|window| window == b"\r\n\r\n")
}

fn read_request(stream: &mut TcpStream) -> Option<RecordedRequest> {
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .ok()?;
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let read = stream.read(&mut chunk).ok()?;
        if read == 0 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..read]);
        let Some(header_end) = find_header_end(&buffer) else {
            continue;
        };
        let head = String::from_utf8_lossy(&buffer[..header_end]).to_string();
        let mut request_line = head.lines().next()?.split_whitespace();
        let method = request_line.next()?.to_string();
        let path = request_line.next()?.to_string();
        let content_length = head
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.trim()
                    .eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())?
            })
            .unwrap_or(0);
        let body_start = header_end + 4;
        while buffer.len() < body_start + content_length {
            let read = stream.read(&mut chunk).ok()?;
            if read == 0 {
                break;
            }
            buffer.extend_from_slice(&chunk[..read]);
        }
        let body = String::from_utf8_lossy(&buffer[body_start..]).to_string();
        return Some((method, path, body));
    }
}

fn workspace_row(id: &str) -> Value {
    json!({
        "workspace": {
            "id": id,
            "name": "proj",
            "root": {"path": "C:/work"},
            "trusted": id != UNTRUSTED,
            "created_at": "2026-12-03T00:00:00.000Z"
        }
    })
}

fn created_body(body: &str) -> Value {
    let request: Value = serde_json::from_str(body).expect("create body");
    json!({
        "session_id": SESSION,
        "incarnation_id": "inc-1",
        "is_new": true,
        "pid": 4242,
        "cwd": request["cwd"],
        "workspace": request["workspace"],
        "kind": request.get("kind").cloned().unwrap_or(json!("shell")),
        "label": request.get("label"),
        "cols": request.get("cols").cloned().unwrap_or(json!(120)),
        "rows": request.get("rows").cloned().unwrap_or(json!(30)),
    })
}

fn route(method: &str, path: &str, body: &str) -> (u16, Value) {
    if method == "GET" && path.starts_with("/v1/workspaces/") {
        let id = path.rsplit('/').next().unwrap_or_default();
        return (200, workspace_row(id));
    }
    if method == "POST" && path == "/v1/terminal/sessions" {
        return (200, created_body(body));
    }
    if method == "POST" && path.ends_with("/split") {
        return (
            200,
            json!({
                "session_id": "term-01ARZ3NDEKTSV4RRFFQ69G5FAW",
                "incarnation_id": "inc-2",
                "is_new": true,
                "workspace": WORKSPACE,
                "kind": "shell",
                "split_from": SESSION,
                "direction": "down",
                "cols": 120,
                "rows": 30,
            }),
        );
    }
    if method == "POST" && path.ends_with("/rename") {
        return (200, json!({"session_id": SESSION, "label": "Tests"}));
    }
    if method == "POST" && path.ends_with("/resize") {
        return (200, json!({"session_id": SESSION, "cols": 132, "rows": 40}));
    }
    if method == "POST" && path.ends_with("/focus") {
        return (
            200,
            json!({"session_id": SESSION, "focused": true, "live": true, "applies_to": "shell"}),
        );
    }
    if method == "GET" && path.ends_with("/transcript") {
        return (
            200,
            json!({
                "session_id": SESSION,
                "incarnation_id": "inc-1",
                "command_line": "pwsh.exe",
                "cwd": "C:/work",
                "cols": 120,
                "rows": 30,
                "started_at_ms": 1,
                "is_alive": true,
                "retained_bytes": 7,
                "total_bytes": 7,
                "truncated": false,
                "alt_screen_seen": false,
                "alt_screen_active": false,
                "text": "hello\r\n"
            }),
        );
    }
    if method == "GET" && path.contains("/screen") {
        // A typed engine refusal the MCP tool must project as a typed tool error, not a crash.
        return (
            503,
            json!({"code": "unavailable", "message": "the terminal daemon is not reachable: test"}),
        );
    }
    if method == "PUT" && path == "/v1/files/write" {
        let request: Value = serde_json::from_str(body).expect("write body");
        let content = request["content"].as_str().unwrap_or_default();
        return (
            200,
            json!({
                "entry": {
                    "path": request["path"],
                    "kind": "file",
                    "meta": {"size": content.len(), "digest": "a".repeat(64)}
                },
                "created": true,
                "changed": true,
            }),
        );
    }
    if method == "DELETE" && path.starts_with("/v1/terminal/sessions/") {
        if path.contains("expected_incarnation_id=") {
            return (
                409,
                json!({
                    "session_id": SESSION,
                    "outcome": "refused",
                    "refused_reason": "the session incarnation changed"
                }),
            );
        }
        return (200, json!({"session_id": SESSION, "outcome": "ended"}));
    }
    (
        404,
        json!({"code": "not_found", "message": format!("{method} {path}")}),
    )
}

/// A spawned stdio MCP server, killed on drop.
struct McpChild {
    process: std::process::Child,
    stdin: std::process::ChildStdin,
    stdout: BufReader<std::process::ChildStdout>,
    next_id: u64,
}

impl McpChild {
    fn spawn(port: u16) -> Self {
        let mut process = Command::new(env!("CARGO_BIN_EXE_codedon-mcp"))
            .env("CODEDON_ENGINE_URL", format!("http://127.0.0.1:{port}"))
            .env("CODEDON_ENGINE_TOKEN", "fake-engine-token")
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
                "clientInfo": {"name": "fake-engine-gate", "version": "0.1.0"}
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

    /// The full `CallToolResult` JSON (success or typed error).
    fn raw(&mut self, tool: &str, arguments: Value) -> Value {
        let response = self.request("tools/call", json!({"name": tool, "arguments": arguments}));
        response.get("result").cloned().unwrap_or_else(|| {
            panic!("tools/call {tool} failed: {response}");
        })
    }

    /// Call a tool and return its structured success content.
    fn call(&mut self, tool: &str, arguments: Value) -> Value {
        let result = self.raw(tool, arguments);
        assert_ne!(
            result.get("isError").and_then(Value::as_bool),
            Some(true),
            "tool {tool} refused: {result}"
        );
        structured(&result)
    }

    /// Call a tool and return its structured **error** content.
    fn call_error(&mut self, tool: &str, arguments: Value) -> Value {
        let result = self.raw(tool, arguments);
        assert_eq!(
            result.get("isError").and_then(Value::as_bool),
            Some(true),
            "tool {tool} was expected to refuse: {result}"
        );
        structured(&result)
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

#[test]
fn the_real_stdio_server_round_trips_against_a_fake_engine() {
    let engine = FakeEngine::start();
    let mut mcp = McpChild::spawn(engine.port);
    mcp.initialize();

    // The declared surface is 52 tools; this test only drives the terminal group.
    let listed = mcp.request("tools/list", json!({}));
    let tools = listed["result"]["tools"].as_array().expect("tools");
    assert_eq!(tools.len(), 52);

    // 1. create: the recorded body is argv-only, cwd-resolved and tag-correct.
    let created = mcp.call(
        "terminal_create",
        json!({
            "workspace": WORKSPACE,
            "argv": ["pwsh", "-NoLogo"],
            "cwd": "src",
            "cols": 100,
            "rows": 30,
            "kind": "agent",
            "label": "Tests",
        }),
    );
    assert_eq!(created["session_id"], SESSION);
    assert_eq!(created["kind"], "agent");
    let body = engine.last_body("POST", "/v1/terminal/sessions");
    assert_eq!(body["argv"], json!(["pwsh", "-NoLogo"]));
    assert_eq!(body["workspace"], WORKSPACE);
    assert_eq!(body["kind"], "agent");
    assert_eq!(body["cols"], 100);
    assert_eq!(body["rows"], 30);
    assert_eq!(body["label"], "Tests");
    let cwd = body["cwd"].as_str().expect("resolved cwd");
    assert!(
        cwd.replace('\\', "/").ends_with("work/src"),
        "the tool resolves cwd against the workspace root: {cwd}"
    );
    assert!(
        body.get("command").is_none(),
        "no tool may send the engine's shell-string form: {body}"
    );

    // 2. an untrusted workspace never reaches the daemon.
    let refusal = mcp.call_error("terminal_create", json!({"workspace": UNTRUSTED}));
    assert_eq!(refusal["code"], "workspace_not_trusted");
    assert!(
        engine
            .requests()
            .iter()
            .filter(|(method, path, _)| method == "POST" && path == "/v1/terminal/sessions")
            .all(|(_, _, body)| !body.contains(UNTRUSTED)),
        "the create route must not be called for an untrusted workspace"
    );

    // 3. split/rename/resize/focus map to their routes; focus never claims it applied.
    let split = mcp.call(
        "terminal_split",
        json!({"session": SESSION, "direction": "down"}),
    );
    assert_eq!(split["split_from"], SESSION);
    assert_eq!(
        engine.last_body(
            "POST",
            "/v1/terminal/sessions/term-01ARZ3NDEKTSV4RRFFQ69G5FAV/split"
        )["direction"],
        "down"
    );
    let renamed = mcp.call(
        "terminal_rename",
        json!({"session": SESSION, "label": "  Tests  "}),
    );
    assert_eq!(renamed["label"], "Tests");
    let resized = mcp.call(
        "terminal_resize",
        json!({"session": SESSION, "cols": 132, "rows": 40}),
    );
    assert_eq!(resized["advisory"], true);
    let focused = mcp.call("terminal_focus", json!({"session": SESSION}));
    assert_eq!(focused["intent_recorded"], true);
    assert_eq!(focused["applied"], false);
    assert_eq!(focused["applies_to"], "shell");

    // 4. an engine refusal is a typed tool error, not a crash.
    let unavailable = mcp.call_error("terminal_read", json!({"session": SESSION, "offset": 0}));
    assert_eq!(unavailable["code"], "unavailable");

    // 5. transcript: the raw text is written (not returned), and path + SHA-256 come back.
    let transcript = mcp.call(
        "terminal_transcript",
        json!({"session": SESSION, "workspace": WORKSPACE, "path": "logs/run.txt"}),
    );
    assert_eq!(transcript["path"], "logs/run.txt");
    assert_eq!(transcript["bytes"], 7);
    assert_eq!(transcript["sha256"], "a".repeat(64));
    assert_eq!(transcript["metadata"]["session_id"], SESSION);
    assert!(
        transcript.get("text").is_none(),
        "the text goes to the file"
    );
    let write = engine.last_body("PUT", "/v1/files/write");
    assert_eq!(write["workspace"], WORKSPACE);
    assert_eq!(write["path"], "logs/run.txt");
    assert_eq!(write["content"], "hello\r\n");

    // 6. a fenced-kill mismatch is the engine's typed outcome; a normal close is `ended`.
    let refused = mcp.call(
        "terminal_close",
        json!({"session": SESSION, "expected_incarnation_id": "inc-nope"}),
    );
    assert_eq!(refused["outcome"], "refused");
    assert_eq!(refused["refused"], true);
    assert!(refused["refused_reason"].as_str().is_some());
    let ended = mcp.call("terminal_close", json!({"session": SESSION}));
    assert_eq!(ended["outcome"], "ended");
}
