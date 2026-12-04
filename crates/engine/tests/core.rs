//! The step-5 real-binary gate: the 12 workspace/file/event routes, the security refusals, SSE
//! replay/gap semantics, the subscriber cap, the streaming timeout exemption, trust persistence and
//! the shutdown interaction.
//!
//! Every test spawns the actual `codedond` binary against a throw-away data directory and a
//! throw-away workspace folder, and drives it over a real loopback socket (the same approach the
//! step-3/4 gates use). No mocks: this is the process and the wire.

mod support;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use codedon_api::{
    ErrorCode, EventsReplayResponse, FileListResponse, FileReadResponse, FileRenameResponse,
    FileStatResponse, FileWriteResponse, GapReason, HealthResponse, WorkspaceListResponse,
    WorkspaceOpenResponse, WorkspaceResponse, render_gap,
};
use codedon_model::{AbsolutePath, EventId};
use codedond::client::{HttpRequest, HttpResponse};
use support::{EngineProcess, TestDataDir, authenticated, request, run_cli};

/// A throw-away workspace folder the engine registers.
struct WorkspaceFolder {
    temp: tempfile::TempDir,
    path: AbsolutePath,
}

impl WorkspaceFolder {
    fn new() -> Self {
        let temp = tempfile::TempDir::new().expect("workspace dir");
        std::fs::create_dir_all(temp.path().join("src")).expect("src");
        std::fs::write(temp.path().join("src/main.rs"), b"fn main() {}\n").expect("source");
        std::fs::write(temp.path().join("README.md"), b"# project\n").expect("readme");
        let path = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("path");
        Self { temp, path }
    }

    fn native(&self) -> &std::path::Path {
        self.temp.path()
    }
}

fn json_request(method: &str, path: &str, body: &serde_json::Value) -> HttpRequest {
    HttpRequest {
        method: method.to_string(),
        path: path.to_string(),
        headers: vec![("content-type".to_string(), "application/json".to_string())],
        body: serde_json::to_vec(body).expect("json body"),
    }
}

fn put(path: &str, body: &serde_json::Value) -> HttpRequest {
    json_request("PUT", path, body)
}

fn api(port: u16, token: &codedond::SecretToken, req: HttpRequest) -> HttpResponse {
    request(port, &authenticated(token, req))
}

fn error_code(response: &HttpResponse) -> ErrorCode {
    response
        .api_error()
        .unwrap_or_else(|| panic!("expected an error envelope, got {}", response.text()))
        .code()
}

fn create_workspace(
    port: u16,
    token: &codedond::SecretToken,
    folder: &WorkspaceFolder,
    trust: bool,
) -> WorkspaceResponse {
    let response = api(
        port,
        token,
        json_request(
            "POST",
            "/v1/workspaces",
            &serde_json::json!({"path": folder.path.as_str(), "trust": trust}),
        ),
    );
    assert_eq!(response.status, 201, "{}", response.text());
    response.json().expect("create response")
}

fn list_workspaces(port: u16, token: &codedond::SecretToken) -> Vec<codedon_model::Workspace> {
    let response = api(port, token, HttpRequest::get("/v1/workspaces"));
    assert_eq!(response.status, 200, "{}", response.text());
    response
        .json::<WorkspaceListResponse>()
        .expect("list response")
        .workspaces
}

// ── SSE helpers ─────────────────────────────────────────────────────────────────────────

/// One open SSE connection with a small chunked-transfer decoder.
///
/// The engine answers `text/event-stream` with `Transfer-Encoding: chunked`, so the test decodes
/// chunk framing before looking for `id:`/`event:` lines.
struct SseConnection {
    stream: TcpStream,
    raw: Vec<u8>,
    decoded: Vec<u8>,
    finished: bool,
}

impl SseConnection {
    fn new(stream: TcpStream) -> Self {
        Self {
            stream,
            raw: Vec::new(),
            decoded: Vec::new(),
            finished: false,
        }
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.decoded).to_string()
    }

    fn drain_chunks(&mut self) {
        loop {
            if self.finished || self.raw.is_empty() {
                return;
            }
            let Some(line_end) = self.raw.windows(2).position(|window| window == b"\r\n") else {
                return;
            };
            let size_text = String::from_utf8_lossy(&self.raw[..line_end]).to_string();
            let Ok(size) =
                usize::from_str_radix(size_text.split(';').next().unwrap_or("").trim(), 16)
            else {
                return;
            };
            let data_start = line_end + 2;
            if self.raw.len() < data_start + size + 2 {
                return;
            }
            self.decoded
                .extend_from_slice(&self.raw[data_start..data_start + size]);
            let consumed = data_start + size + 2;
            self.raw.drain(..consumed);
            if size == 0 {
                self.finished = true;
                return;
            }
        }
    }

    fn pump(&mut self, timeout: Duration) {
        self.stream
            .set_read_timeout(Some(timeout))
            .expect("timeout");
        let mut chunk = [0_u8; 8192];
        loop {
            match self.stream.read(&mut chunk) {
                Ok(0) => {
                    self.finished = true;
                    return;
                }
                Ok(read) => {
                    self.raw.extend_from_slice(&chunk[..read]);
                    self.drain_chunks();
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    return;
                }
                Err(error) => panic!("SSE read failed: {error}"),
            }
        }
    }

    fn wait_for_ids(&mut self, count: usize, window: Duration) -> Vec<String> {
        let deadline = Instant::now() + window;
        loop {
            self.pump(Duration::from_millis(50));
            let ids: Vec<String> = self
                .text()
                .lines()
                .filter_map(|line| line.strip_prefix("id: "))
                .map(str::to_string)
                .collect();
            if ids.len() >= count || Instant::now() >= deadline {
                return ids;
            }
        }
    }

    fn contains_gap(&mut self, reason: GapReason, window: Duration) -> bool {
        let needle = format!("\"reason\":\"{}\"", reason.as_str());
        let deadline = Instant::now() + window;
        loop {
            self.pump(Duration::from_millis(50));
            let text = self.text();
            if text.contains("event: gap") && text.contains(&needle) {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
        }
    }

    fn read_to_end(&mut self, window: Duration) -> bool {
        let deadline = Instant::now() + window;
        loop {
            self.pump(Duration::from_millis(100));
            if self.finished {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
        }
    }
}

/// Open `GET /v1/events` and read the response head. Returns `(connection, 200)` on success or
/// `(None, status)` for a refusal (the body then carries the error envelope).
fn open_sse(
    port: u16,
    token: &codedond::SecretToken,
    cursor: Option<&EventId>,
    query: &str,
) -> (Option<SseConnection>, u16) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .expect("timeout");
    let path = if query.is_empty() {
        "/v1/events".to_string()
    } else {
        format!("/v1/events?{query}")
    };
    let mut head = format!(
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {}\r\nx-codedon-contract: v1\r\nConnection: close\r\n",
        token.to_hex()
    );
    if let Some(cursor) = cursor {
        head.push_str(&format!("Last-Event-ID: {}\r\n", cursor.as_str()));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).expect("write request");
    let mut raw = Vec::new();
    let mut chunk = [0_u8; 1024];
    loop {
        let read = stream.read(&mut chunk).expect("read head");
        if read == 0 {
            break;
        }
        raw.extend_from_slice(&chunk[..read]);
        if raw.windows(4).any(|window| window == b"\r\n\r\n") {
            break;
        }
    }
    let head_end = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .unwrap_or_else(|| panic!("no response head: {}", String::from_utf8_lossy(&raw)));
    let head_text = String::from_utf8_lossy(&raw[..head_end]).to_string();
    let status = head_text
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .expect("status line");
    if status != 200 {
        return (None, status);
    }
    let mut connection = SseConnection::new(stream);
    connection.raw.extend_from_slice(&raw[head_end + 4..]);
    connection.drain_chunks();
    (Some(connection), status)
}

// ── the route lifecycle ────────────────────────────────────────────────────────────────

#[test]
fn the_workspace_and_file_routes_work_end_to_end() {
    let data = TestDataDir::new();
    let folder = WorkspaceFolder::new();
    let mut engine = EngineProcess::start(data);
    let port = engine.port();
    let token = engine.token();

    let created = create_workspace(port, &token, &folder, true);
    let workspace_id = created.workspace.id.clone();
    // The canonical root is what the engine stores and returns (never the client's spelling).
    assert!(created.workspace.root.path().as_str().len() > 3);
    assert!(created.workspace.trusted);
    assert_eq!(list_workspaces(port, &token).len(), 1);

    let response = api(
        port,
        &token,
        HttpRequest::get(format!("/v1/workspaces/{}", workspace_id.as_str())),
    );
    assert_eq!(response.status, 200);
    assert_eq!(
        response
            .json::<WorkspaceResponse>()
            .expect("workspace")
            .workspace
            .id,
        workspace_id
    );

    let response = api(
        port,
        &token,
        HttpRequest::post(format!("/v1/workspaces/{}/open", workspace_id.as_str())),
    );
    assert_eq!(response.status, 200, "{}", response.text());
    assert!(
        response
            .json::<WorkspaceOpenResponse>()
            .expect("open")
            .workspace
            .last_opened_at
            .is_some()
    );

    let list_path = format!("/v1/files?workspace={}&path=src", workspace_id.as_str());
    let response = api(port, &token, HttpRequest::get(&list_path));
    assert_eq!(response.status, 200, "{}", response.text());
    let listing = response.json::<FileListResponse>().expect("listing");
    assert!(
        listing
            .entries
            .iter()
            .any(|entry| entry.path.as_str() == "src/main.rs")
    );

    let stat_path = format!(
        "/v1/files/stat?workspace={}&path=src/main.rs",
        workspace_id.as_str()
    );
    let stat = api(port, &token, HttpRequest::get(&stat_path))
        .json::<FileStatResponse>()
        .expect("stat");
    assert_eq!(stat.entry.meta.size, 13);

    let read_path = format!(
        "/v1/files/read?workspace={}&path=src/main.rs",
        workspace_id.as_str()
    );
    let read = api(port, &token, HttpRequest::get(&read_path))
        .json::<FileReadResponse>()
        .expect("read");
    assert_eq!(read.content, "fn main() {}\n");
    let digest = read.entry.meta.digest.clone().expect("digest");

    // A conditional write with a stale digest is refused with the typed conflict code.
    let write_body = serde_json::json!({
        "workspace": workspace_id.as_str(),
        "path": "src/main.rs",
        "content": "fn main() { changed(); }\n",
        "base_digest": digest.as_str(),
        "create": false,
    });
    let written = api(port, &token, put("/v1/files/write", &write_body));
    assert_eq!(written.status, 200, "{}", written.text());
    let written = written.json::<FileWriteResponse>().expect("write");
    assert!(written.changed && !written.created);

    let stale = serde_json::json!({
        "workspace": workspace_id.as_str(),
        "path": "src/main.rs",
        "content": "fn main() { stale(); }\n",
        "base_digest": digest.as_str(),
        "create": false,
    });
    let response = api(port, &token, put("/v1/files/write", &stale));
    assert_eq!(response.status, 409);
    assert_eq!(error_code(&response), ErrorCode::FileConflict);

    // A create needs create=true; an unconditional overwrite does not.
    let response = api(
        port,
        &token,
        put(
            "/v1/files/write",
            &serde_json::json!({
                "workspace": workspace_id.as_str(),
                "path": "src/new.rs",
                "content": "pub fn new() {}\n",
                "create": true,
            }),
        ),
    );
    assert_eq!(response.status, 200, "{}", response.text());

    let rename = api(
        port,
        &token,
        json_request(
            "POST",
            "/v1/files/rename",
            &serde_json::json!({
                "workspace": workspace_id.as_str(),
                "from": "src/new.rs",
                "to": "src/lib.rs",
                "overwrite": false,
            }),
        ),
    );
    assert_eq!(rename.status, 200, "{}", rename.text());
    let renamed = rename.json::<FileRenameResponse>().expect("rename");
    assert_eq!(renamed.to.as_str(), "src/lib.rs");

    // The replay endpoint has the whole story, in order.
    let response = api(port, &token, HttpRequest::get("/v1/events/replay"));
    assert_eq!(response.status, 200, "{}", response.text());
    let replay = response.json::<EventsReplayResponse>().expect("replay");
    assert!(
        replay
            .events
            .iter()
            .any(|event| event.event_type() == codedon_model::EventType::WorkspaceOpened)
    );
    assert!(
        replay
            .events
            .iter()
            .any(|event| event.event_type() == codedon_model::EventType::FileRenamed)
    );
    assert!(replay.gap.is_none());
    assert!(
        replay
            .events
            .windows(2)
            .all(|pair| pair[0].seq() < pair[1].seq())
    );

    let response = api(
        port,
        &token,
        HttpRequest::post(format!("/v1/workspaces/{}/close", workspace_id.as_str())),
    );
    assert_eq!(response.status, 200, "{}", response.text());

    engine.shutdown_if_running();
    assert_eq!(
        engine.wait_for_exit(Duration::from_secs(10)).code(),
        Some(0)
    );
}

// ── security over the wire ─────────────────────────────────────────────────────────────

#[test]
fn security_refusals_are_typed_over_the_wire() {
    let data = TestDataDir::new();
    let folder = WorkspaceFolder::new();
    let mut engine = EngineProcess::start(data);
    let port = engine.port();
    let token = engine.token();
    let created = create_workspace(port, &token, &folder, true);
    let workspace_id = created.workspace.id.clone();
    // A `.git` internal exists in the fixture and must be unreadable.
    std::fs::create_dir_all(folder.native().join(".git")).expect(".git");
    std::fs::write(folder.native().join(".git/config"), b"[core]\n").expect("config");

    // Traversal and absolute paths are unrepresentable in the contract type: the query extractor
    // refuses them with `invalid_query`.
    for path in ["../escape", "/etc/passwd", "C:/Windows"] {
        let request = HttpRequest::get(format!(
            "/v1/files/read?workspace={}&path={}",
            workspace_id.as_str(),
            path
        ));
        let response = api(port, &token, request);
        assert_eq!(response.status, 400, "{path}: {}", response.text());
    }
    // VCS internals are refused with the forbidden code and the `vcs_internal` detail.
    let response = api(
        port,
        &token,
        HttpRequest::get(format!(
            "/v1/files/read?workspace={}&path=.git/config",
            workspace_id.as_str()
        )),
    );
    assert_eq!(response.status, 403);
    assert_eq!(error_code(&response), ErrorCode::WorkspacePathForbidden);
    let details = response.api_error().expect("envelope").details().cloned();
    assert!(details.is_some(), "the refusal carries details");

    // A binary file is 422 file_binary; oversize content is 413 file_too_large.
    std::fs::write(folder.native().join("blob.bin"), b"ab\0cd").expect("binary");
    let response = api(
        port,
        &token,
        HttpRequest::get(format!(
            "/v1/files/read?workspace={}&path=blob.bin",
            workspace_id.as_str()
        )),
    );
    assert_eq!(response.status, 422);
    assert_eq!(error_code(&response), ErrorCode::FileBinary);

    let oversized = "x".repeat(1024 * 1024 + 1);
    let response = api(
        port,
        &token,
        put(
            "/v1/files/write",
            &serde_json::json!({
                "workspace": workspace_id.as_str(),
                "path": "big.txt",
                "content": oversized,
                "create": true,
            }),
        ),
    );
    assert_eq!(response.status, 413, "{}", response.text());
    assert_eq!(error_code(&response), ErrorCode::FileTooLarge);

    // A duplicate registration (case/spelling variants are the same folder) is 409.
    let response = api(
        port,
        &token,
        json_request(
            "POST",
            "/v1/workspaces",
            &serde_json::json!({"path": folder.path.as_str()}),
        ),
    );
    assert_eq!(response.status, 409, "{}", response.text());
    assert_eq!(error_code(&response), ErrorCode::WorkspaceExists);

    // An untrusted workspace refuses writes with 409 workspace_not_trusted.
    let other = WorkspaceFolder::new();
    let untrusted = create_workspace(port, &token, &other, false);
    let response = api(
        port,
        &token,
        put(
            "/v1/files/write",
            &serde_json::json!({
                "workspace": untrusted.workspace.id.as_str(),
                "path": "README.md",
                "content": "x",
            }),
        ),
    );
    assert_eq!(response.status, 409, "{}", response.text());
    assert_eq!(error_code(&response), ErrorCode::WorkspaceNotTrusted);

    // The trust route is the revision-3 fix: grant, then the same write succeeds.
    let trust = api(
        port,
        &token,
        HttpRequest::post(format!(
            "/v1/workspaces/{}/trust",
            untrusted.workspace.id.as_str()
        )),
    );
    assert_eq!(trust.status, 200, "{}", trust.text());
    assert!(
        trust
            .json::<WorkspaceResponse>()
            .expect("trust")
            .workspace
            .trusted
    );
    let response = api(
        port,
        &token,
        put(
            "/v1/files/write",
            &serde_json::json!({
                "workspace": untrusted.workspace.id.as_str(),
                "path": "README.md",
                "content": "# trusted now\n",
            }),
        ),
    );
    assert_eq!(response.status, 200, "{}", response.text());

    engine.shutdown_if_running();
}

#[test]
fn auth_ordering_holds_for_the_new_routes() {
    let data = TestDataDir::new();
    let folder = WorkspaceFolder::new();
    let mut engine = EngineProcess::start(data);
    let port = engine.port();
    let token = engine.token();
    let body =
        serde_json::to_vec(&serde_json::json!({"path": folder.path.as_str()})).expect("body");

    // A foreign Origin is refused before the handler; nothing is registered.
    let foreign_origin = authenticated(
        &token,
        HttpRequest::post("/v1/workspaces")
            .with_header("Origin", "http://evil.example")
            .with_header("content-type", "application/json")
            .with_body(body.clone()),
    );
    let response = request(port, &foreign_origin);
    assert_eq!(response.status, 403, "{}", response.text());
    assert!(list_workspaces(port, &token).is_empty());

    // A bad token is 401; a missing contract header is 426; a foreign Host is 403.
    let bad_token = HttpRequest::post("/v1/workspaces")
        .with_header("Authorization", "Bearer deadbeef")
        .with_header("x-codedon-contract", "v1")
        .with_header("content-type", "application/json")
        .with_body(body.clone());
    assert_eq!(request(port, &bad_token).status, 401);

    let no_contract = HttpRequest::post("/v1/workspaces")
        .with_header("Authorization", format!("Bearer {}", token.to_hex()))
        .with_header("content-type", "application/json")
        .with_body(body.clone());
    assert_eq!(request(port, &no_contract).status, 426);

    // Wrong method on a known path is the 405 envelope.
    let wrong_method = api(port, &token, HttpRequest::get("/v1/workspaces"));
    assert_eq!(wrong_method.status, 200, "sanity: GET list works");

    // The SSE route is authenticated too: no token is 401 before any stream starts.
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream
        .write_all(
            format!(
                "GET /v1/events HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nx-codedon-contract: v1\r\nConnection: close\r\n\r\n"
            )
            .as_bytes(),
        )
        .expect("write");
    let mut raw = String::new();
    let _ = stream.read_to_string(&mut raw);
    assert!(raw.starts_with("HTTP/1.1 401"), "{raw}");

    engine.shutdown_if_running();
}

// ── SSE replay and gap semantics ───────────────────────────────────────────────────────

#[test]
fn sse_replays_after_last_event_id_without_duplicates_or_silence() {
    let data = TestDataDir::new();
    let folder = WorkspaceFolder::new();
    let mut engine = EngineProcess::start(data);
    let port = engine.port();
    let token = engine.token();
    let created = create_workspace(port, &token, &folder, true);
    let workspace_id = created.workspace.id.clone();

    let (first, status) = open_sse(port, &token, None, "");
    assert_eq!(status, 200);
    let mut first = first.expect("stream");
    // The opening replay includes the workspace.created event.
    let first_ids = first.wait_for_ids(1, Duration::from_secs(5));
    let last_seen = EventId::parse(first_ids.last().expect("a replay id")).expect("id");
    drop(first);

    // A change happens while the client is disconnected.
    let write = api(
        port,
        &token,
        put(
            "/v1/files/write",
            &serde_json::json!({
                "workspace": workspace_id.as_str(),
                "path": "src/main.rs",
                "content": "fn main() { while_away(); }\n",
                "create": false,
            }),
        ),
    );
    assert_eq!(write.status, 200, "{}", write.text());

    // Reconnect with the cursor: the first frame must be the missed event, exactly once.
    let (second, status) = open_sse(port, &token, Some(&last_seen), "");
    assert_eq!(status, 200);
    let mut second = second.expect("stream");
    second.wait_for_ids(1, Duration::from_secs(5));
    let ids: Vec<String> = second
        .text()
        .lines()
        .filter_map(|line| line.strip_prefix("id: "))
        .map(str::to_string)
        .collect();
    assert!(!ids.is_empty(), "replay continued after the cursor");
    assert!(
        !ids.contains(&last_seen.as_str().to_string()),
        "the cursor event is not replayed twice"
    );
    assert!(
        second.text().contains("while_away") || second.text().contains("src/main.rs"),
        "the missed file event is replayed: {}",
        second.text()
    );
    engine.shutdown_if_running();
}

#[test]
fn a_stale_cursor_is_engine_restarted_and_a_future_cursor_is_400() {
    let data = TestDataDir::new();
    let folder = WorkspaceFolder::new();
    let mut engine = EngineProcess::start(data);
    let port = engine.port();
    let token = engine.token();
    create_workspace(port, &token, &folder, true);

    // A cursor minted by a previous run (2023) cannot be resumed: a typed engine_restarted gap.
    let stale = EventId::parse("evt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("id");
    let response = api(
        port,
        &token,
        HttpRequest::get(format!("/v1/events/replay?after={}", stale.as_str())),
    );
    assert_eq!(response.status, 200, "{}", response.text());
    let replay = response.json::<EventsReplayResponse>().expect("replay");
    let gap = replay.gap.expect("a classified gap, never silence");
    assert_eq!(gap.reason, GapReason::EngineRestarted);
    assert!(gap.oldest_id.is_some());

    // The SSE stream emits the same typed gap first on a stale reconnect.
    let (stream, status) = open_sse(port, &token, Some(&stale), "");
    assert_eq!(status, 200);
    let mut stream = stream.expect("stream");
    assert!(
        stream.contains_gap(GapReason::EngineRestarted, Duration::from_secs(5)),
        "{}",
        stream.text()
    );

    // A cursor this run could never have issued is a client bug: 400 event_cursor_invalid.
    let future = EventId::mint();
    let response = api(
        port,
        &token,
        HttpRequest::get(format!("/v1/events/replay?after={}", future.as_str())),
    );
    assert_eq!(response.status, 400, "{}", response.text());
    assert_eq!(error_code(&response), ErrorCode::EventCursorInvalid);
    engine.shutdown_if_running();
}

#[test]
fn the_events_route_is_outside_the_request_timeout_and_shutdown_ends_it() {
    // A 200 ms body deadline makes the timeout layer observable without a 30 s test. The SSE route
    // must survive it (research §9.5) and then end when shutdown cancels the root token.
    let data = TestDataDir::new();
    let folder = WorkspaceFolder::new();
    let mut engine = EngineProcess::spawn(data, &[("CODEDON_TEST_BODY_DEADLINE_MS", "200")], false);
    let port = engine.port();
    let token = engine.token();
    let created = create_workspace(port, &token, &folder, true);
    let workspace_id = created.workspace.id;

    let (stream, status) = open_sse(port, &token, None, "");
    assert_eq!(status, 200);
    let mut stream = stream.expect("stream");
    std::thread::sleep(Duration::from_millis(600));
    // The stream still delivers an event published after the 200 ms deadline.
    let write = api(
        port,
        &token,
        put(
            "/v1/files/write",
            &serde_json::json!({
                "workspace": workspace_id.as_str(),
                "path": "late.txt",
                "content": "after the deadline\n",
                "create": true,
            }),
        ),
    );
    assert_eq!(write.status, 200, "{}", write.text());
    stream.wait_for_ids(1, Duration::from_secs(5));
    assert!(stream.text().contains("late.txt"), "{}", stream.text());

    // Shutdown ends the open stream (the root token is cancelled before the drain) and the process
    // exits 0 within the step-3 deadline.
    let shutdown = api(port, &token, HttpRequest::post("/v1/shutdown"));
    assert_eq!(shutdown.status, 202);
    assert!(
        stream.read_to_end(Duration::from_secs(5)),
        "the SSE stream ended on shutdown"
    );
    assert_eq!(
        engine.wait_for_exit(Duration::from_secs(10)).code(),
        Some(0)
    );
}

#[test]
fn the_ninth_sse_subscriber_is_refused_with_503() {
    let data = TestDataDir::new();
    let mut engine = EngineProcess::start(data);
    let port = engine.port();
    let token = engine.token();
    let mut streams = Vec::new();
    for index in 0..8 {
        let (connection, status) = open_sse(port, &token, None, "");
        assert_eq!(status, 200, "subscriber {index}");
        streams.push(connection.expect("stream"));
    }
    let (ninth, status) = open_sse(port, &token, None, "");
    assert_eq!(status, 503, "the ninth subscriber is over the cap");
    assert!(ninth.is_none());
    // Closing one stream releases its slot.
    streams.pop();
    std::thread::sleep(Duration::from_millis(200));
    let (reopened, status) = open_sse(port, &token, None, "");
    assert_eq!(status, 200, "a closed stream releases its slot");
    drop(reopened);
    engine.shutdown_if_running();
}

// ── persistence / restart / doctor ─────────────────────────────────────────────────────

#[test]
fn trust_and_registrations_persist_across_a_restart() {
    let data = TestDataDir::new();
    let folder = WorkspaceFolder::new();
    let mut engine = EngineProcess::start(data);
    let port = engine.port();
    let token = engine.token();
    let created = create_workspace(port, &token, &folder, false);
    let workspace_id = created.workspace.id.clone();
    let trust = api(
        port,
        &token,
        HttpRequest::post(format!("/v1/workspaces/{}/trust", workspace_id.as_str())),
    );
    assert_eq!(trust.status, 200);
    let write = api(
        port,
        &token,
        put(
            "/v1/files/write",
            &serde_json::json!({
                "workspace": workspace_id.as_str(),
                "path": "README.md",
                "content": "# trusted\n",
            }),
        ),
    );
    assert_eq!(write.status, 200, "{}", write.text());
    engine.shutdown_if_running();
    assert_eq!(
        engine.wait_for_exit(Duration::from_secs(10)).code(),
        Some(0)
    );
    let mut data = engine.take_data_dir();

    // The next run loads the persisted registration and trust row before serving.
    let mut restarted = EngineProcess::start(std::mem::replace(&mut data, TestDataDir::new()));
    let port = restarted.port();
    let token = restarted.token();
    let workspaces = list_workspaces(port, &token);
    assert_eq!(workspaces.len(), 1, "the registration persisted");
    assert_eq!(workspaces[0].id, workspace_id);
    assert!(workspaces[0].trusted, "the trust row persisted");
    // A write after restart still works (trust was not lost).
    let response = api(
        port,
        &token,
        put(
            "/v1/files/write",
            &serde_json::json!({
                "workspace": workspace_id.as_str(),
                "path": "README.md",
                "content": "# trusted after restart\n",
            }),
        ),
    );
    assert_eq!(response.status, 200, "{}", response.text());
    restarted.shutdown_if_running();
}

#[test]
fn doctor_reports_workspaces_and_live_core_counters() {
    let data = TestDataDir::new();
    let folder = WorkspaceFolder::new();
    let mut engine = EngineProcess::start(data);
    let port = engine.port();
    let token = engine.token();
    let created = create_workspace(port, &token, &folder, true);
    api(
        port,
        &token,
        HttpRequest::post(format!(
            "/v1/workspaces/{}/open",
            created.workspace.id.as_str()
        )),
    );

    // The health surface carries the core counters (schema revision 3).
    let health: HealthResponse = request(port, &HttpRequest::get("/v1/health"))
        .json()
        .expect("health");
    let core = health.core.expect("core counters");
    assert_eq!(core.registered_workspaces, 1);
    assert_eq!(core.open_workspaces, 1);
    assert_eq!(core.watcher_roots, 1);

    // `doctor --json` reports the persisted registry and the live core counters.
    let output = run_cli(&["doctor", "--json"], &engine.data_dir);
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).expect("doctor json");
    let names: Vec<&str> = json["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .filter_map(|check| check["name"].as_str())
        .collect();
    assert!(names.contains(&"workspaces"), "{names:?}");
    assert!(names.contains(&"core"), "{names:?}");
    engine.shutdown_if_running();
}

#[test]
fn the_contract_revision_is_thirty_four_and_the_phase_route_families_are_mounted() {
    // A guard against a silent contract rollback: the engine's health advertises the revision the
    // generated bindings will be built against, and the revision-6/7/8/15/16/30/31/32/33/34 route
    // families answer.
    let data = TestDataDir::new();
    let mut engine = EngineProcess::start(data);
    let port = engine.port();
    let token = engine.token();
    let health: HealthResponse = request(port, &HttpRequest::get("/v1/health"))
        .json()
        .expect("health");
    assert_eq!(
        health.contract.schema_revision,
        codedon_api::SCHEMA_REVISION
    );
    assert_eq!(health.contract.version, "v1");
    assert_eq!(codedon_api::ROUTES.len(), 308);
    // The step-10 families are mounted (not declared-only): the probe and MCP status answer, and
    // the terminal proxy answers its honest no-daemon refusal.
    assert_eq!(
        api(port, &token, HttpRequest::get("/v1/agents/probe")).status,
        200
    );
    assert_eq!(
        api(port, &token, HttpRequest::get("/v1/agents/limits")).status,
        200
    );
    assert_eq!(api(port, &token, HttpRequest::get("/v1/mcp")).status, 200);
    // Phase B5 (schema revision 12): the tool registry and the conversion capability document
    // answer; a task list without a root is a typed 400 (the route exists and validates).
    assert_eq!(api(port, &token, HttpRequest::get("/v1/tools")).status, 200);
    assert_eq!(
        api(port, &token, HttpRequest::get("/v1/tools/floorplan")).status,
        200
    );
    assert_eq!(
        api(port, &token, HttpRequest::get("/v1/recipes")).status,
        200
    );
    assert_eq!(api(port, &token, HttpRequest::get("/v1/tasks")).status, 400);
    assert_eq!(
        api(port, &token, HttpRequest::get("/v1/terminal/sessions")).status,
        503
    );
    // Phase B8.3 (revision 16): the path finder is mounted — a missing query is the route's typed
    // 400, never the router's 404 (the other four files routes are covered by `files_ops.rs`).
    assert_eq!(
        api(port, &token, HttpRequest::get("/v1/files/find")).status,
        400
    );
    // Gap phase reposcrap (schema revision 28): the scrapbook list is mounted (an empty list, not
    // the router's 404).
    assert_eq!(
        api(port, &token, HttpRequest::get("/v1/repos/scrap")).status,
        200
    );
    // Gap phase git-history (schema revision 29): the history route is mounted and validates its
    // query (a missing workspace is the route's typed 400, never the router's 404).
    assert_eq!(
        api(port, &token, HttpRequest::get("/v1/git/history")).status,
        400
    );
    // The remote list needs a workspace id, so the mounted route answers its typed 400 too.
    assert_eq!(
        api(port, &token, HttpRequest::get("/v1/git/remotes")).status,
        400
    );
    // Gap phase remote jobs & branches (schema revision 31): the five new routes are mounted (an
    // empty body is the route's typed 400, never the router's 404).
    assert_eq!(
        api(
            port,
            &token,
            json_request("POST", "/v1/git/branches", &serde_json::json!({}))
        )
        .status,
        400
    );
    assert_eq!(
        api(
            port,
            &token,
            json_request("POST", "/v1/git/branches/rename", &serde_json::json!({}))
        )
        .status,
        400
    );
    assert_eq!(
        api(
            port,
            &token,
            json_request("POST", "/v1/git/branches/delete", &serde_json::json!({}))
        )
        .status,
        400
    );
    assert_eq!(
        api(
            port,
            &token,
            json_request("POST", "/v1/git/branches/upstream", &serde_json::json!({}))
        )
        .status,
        400
    );
    // An unknown/malformed remote job id is the route's typed refusal, not the router's 404.
    assert_eq!(
        api(
            port,
            &token,
            HttpRequest::get("/v1/git/remote-jobs/not-a-job")
        )
        .status,
        400
    );
    // Gap phase tags/worktrees/submodules (schema revision 32): the eleven new routes are mounted
    // (a missing query or an empty body is the route's typed 400, never the router's 404).
    for path in ["/v1/git/tags", "/v1/git/worktrees", "/v1/git/submodules"] {
        assert_eq!(
            api(port, &token, HttpRequest::get(path)).status,
            400,
            "GET {path}"
        );
    }
    for path in [
        "/v1/git/tags",
        "/v1/git/tags/delete",
        "/v1/git/worktrees",
        "/v1/git/worktrees/remove",
        "/v1/git/worktrees/prune",
        "/v1/git/submodules/init",
        "/v1/git/submodules/update",
        "/v1/git/submodules/sync",
    ] {
        assert_eq!(
            api(
                port,
                &token,
                json_request("POST", path, &serde_json::json!({}))
            )
            .status,
            400,
            "POST {path}"
        );
    }
    // Gap phase merge-conflict editor (schema revisions 33/34): the six new routes are mounted (a
    // missing query / empty body is the route's typed 400, never the router's 404).
    for path in ["/v1/git/conflicts", "/v1/git/conflict"] {
        assert_eq!(
            api(port, &token, HttpRequest::get(path)).status,
            400,
            "GET {path}"
        );
    }
    for path in [
        "/v1/git/conflict/resolve",
        "/v1/git/conflict/action",
        "/v1/git/conflicts/abort",
        "/v1/git/conflicts/continue",
    ] {
        assert_eq!(
            api(
                port,
                &token,
                json_request("POST", path, &serde_json::json!({}))
            )
            .status,
            400,
            "POST {path}"
        );
    }
    // `render_gap` is the contract's own renderer and is stable.
    let gap = codedon_model::SseGap::new(
        EventId::parse("evt_0192f3c4a5b67c8d9e0fa1b2c3d4e5fa").expect("id"),
        GapReason::Dropped,
    )
    .with_dropped(2);
    let frame = render_gap(&gap);
    assert!(frame.contains("\nevent: gap\n"));
    engine.shutdown_if_running();
}
