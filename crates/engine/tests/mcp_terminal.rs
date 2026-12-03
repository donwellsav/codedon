//! MCP terminal-control gate: the eleven `terminal_*` tools over the **real** stdio server.
//!
//! Two layers, because they prove different things:
//!
//! 1. **The honest unavailable path** (always runs, no daemon): the real `codedon-mcp` binary talks
//!    to a real `codedond` whose terminal data directory has no daemon. Every terminal tool answers
//!    a typed tool error (`unavailable`), never a fabricated session or a panic. The same run
//!    proves the trust gate (an untrusted workspace is `workspace_not_trusted` before the daemon is
//!    ever contacted) and the argv/geometry validation (`invalid_request` before any network trip).
//! 2. **The real-daemon journey** (`#[ignore]`, run with `CODEDON_TERMINALD_BIN` set): create via
//!    argv, read, send, rename, resize, focus (which must never claim it applied focus), split,
//!    transcript-to-workspace (path + SHA-256), fenced close and close, all through MCP.

mod support;

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use codedon_model::AbsolutePath;
use codedond::client::{HttpRequest, HttpResponse};
use serde_json::{Value, json};
use support::mcp::{McpChild, find_mcp_binary};
use support::{EngineProcess, TestDataDir, authenticated, request as send_request};

const TERM_ID: &str = "term-01ARZ3NDEKTSV4RRFFQ69G5FAV";

fn engine_get(engine: &EngineProcess, path: &str) -> HttpResponse {
    send_request(
        engine.port(),
        &authenticated(&engine.token(), HttpRequest::get(path)),
    )
}

fn engine_post(engine: &EngineProcess, path: &str, body: &Value) -> HttpResponse {
    let request = authenticated(
        &engine.token(),
        HttpRequest::post(path)
            .with_header("Content-Type", "application/json")
            .with_body(serde_json::to_vec(body).expect("body")),
    );
    send_request(engine.port(), &request)
}

fn register_workspace(engine: &EngineProcess, root: &Path, trust: bool) -> String {
    let path = AbsolutePath::parse_host(&root.to_string_lossy()).expect("absolute path");
    let response = engine_post(
        engine,
        "/v1/workspaces",
        &json!({"path": path.as_str(), "name": "mcp-terminal", "trust": trust}),
    );
    assert!(matches!(response.status, 200 | 201), "{}", response.text());
    response.json::<Value>().expect("json")["workspace"]["id"]
        .as_str()
        .expect("workspace id")
        .to_string()
}

fn shell_argv() -> Vec<String> {
    if cfg!(windows) {
        vec!["cmd.exe".to_string()]
    } else {
        vec!["/bin/sh".to_string()]
    }
}

fn code(body: &Value) -> &str {
    body["code"].as_str().unwrap_or_default()
}

#[test]
fn the_terminal_tools_refuse_typed_errors_without_a_daemon() {
    let Some(mcp_binary) = find_mcp_binary() else {
        eprintln!("SKIP: no codedon-mcp binary is built on this host");
        return;
    };
    let data = TestDataDir::new();
    let daemon_dir = tempfile::TempDir::new().expect("daemon dir");
    let trusted = tempfile::TempDir::new().expect("trusted workspace");
    let untrusted = tempfile::TempDir::new().expect("untrusted workspace");
    let engine = EngineProcess::spawn(
        data,
        &[
            (
                "CODEDON_TERMINAL_DATA_DIR",
                daemon_dir.path().to_str().expect("utf-8 dir"),
            ),
            ("CODEDON_MCP_BIN", &mcp_binary.to_string_lossy()),
        ],
        false,
    );

    let trusted_id = register_workspace(&engine, trusted.path(), true);
    let untrusted_id = register_workspace(&engine, untrusted.path(), false);

    // The status row and the verify round trip both report the same pinned surface.
    let status = engine_get(&engine, "/v1/mcp")
        .json::<Value>()
        .expect("status");
    assert_eq!(status["tools"].as_u64(), Some(52), "{status}");
    let verified = engine_post(&engine, "/v1/mcp/verify", &json!({}));
    assert_eq!(verified.status, 200, "verify: {}", verified.text());
    let verified = verified.json::<Value>().expect("verify json");
    assert_eq!(verified["tools"].as_u64(), Some(52), "{verified}");
    assert_eq!(verified["instructions_version"], "codedon-mcp/5");

    let mut mcp = McpChild::spawn(&mcp_binary, engine.port(), &engine.token().to_hex());
    mcp.initialize();
    let names = mcp.tools();
    assert_eq!(names.len(), 52, "{names:?}");
    for expected in [
        "terminal_create",
        "terminal_split",
        "terminal_rename",
        "terminal_focus",
        "terminal_resize",
        "terminal_close",
        "terminal_transcript",
    ] {
        assert!(names.iter().any(|name| name == expected), "{expected}");
    }

    // The trust gate is decided before the daemon: an untrusted workspace never reaches it.
    let refusal = mcp.call_error("terminal_create", json!({"workspace": untrusted_id}));
    assert_eq!(code(&refusal), "workspace_not_trusted", "{refusal}");
    let refusal = mcp.call_error(
        "terminal_transcript",
        json!({"session": TERM_ID, "workspace": untrusted_id, "path": "t.txt"}),
    );
    assert_eq!(code(&refusal), "workspace_not_trusted", "{refusal}");

    // Bad arguments are also decided before the daemon (and before any HTTP call).
    let refusal = mcp.call_error(
        "terminal_create",
        json!({"workspace": trusted_id, "argv": []}),
    );
    assert_eq!(code(&refusal), "invalid_request", "{refusal}");
    assert_eq!(refusal["field"], "argv");
    let refusal = mcp.call_error(
        "terminal_create",
        json!({"workspace": trusted_id, "cwd": "../escape"}),
    );
    assert_eq!(code(&refusal), "invalid_request", "{refusal}");
    assert_eq!(refusal["field"], "cwd");
    let refusal = mcp.call_error(
        "terminal_resize",
        json!({"session": TERM_ID, "cols": 0, "rows": 10}),
    );
    assert_eq!(code(&refusal), "invalid_request", "{refusal}");
    assert_eq!(refusal["field"], "cols");

    // Everything that needs the daemon is a typed `unavailable` tool error, not a crash.
    for (tool, arguments) in [
        ("terminal_create", json!({"workspace": trusted_id})),
        (
            "terminal_split",
            json!({"session": TERM_ID, "direction": "down"}),
        ),
        (
            "terminal_rename",
            json!({"session": TERM_ID, "label": "Tests"}),
        ),
        ("terminal_focus", json!({"session": TERM_ID})),
        (
            "terminal_resize",
            json!({"session": TERM_ID, "cols": 100, "rows": 30}),
        ),
        ("terminal_close", json!({"session": TERM_ID})),
        (
            "terminal_transcript",
            json!({"session": TERM_ID, "workspace": trusted_id, "path": "t.txt"}),
        ),
        ("terminal_read", json!({"session": TERM_ID, "offset": 0})),
    ] {
        let refusal = mcp.call_error(tool, arguments);
        assert_eq!(code(&refusal), "unavailable", "{tool}: {refusal}");
        assert!(
            refusal["message"]
                .as_str()
                .unwrap_or_default()
                .to_lowercase()
                .contains("daemon"),
            "{tool} must name the daemon: {refusal}"
        );
    }
}

// ─── the real-daemon journey ────────────────────────────────────────────────────────────────

/// A running `codedon-terminald` on a private endpoint + data directory.
struct Daemon {
    child: Child,
    data_dir: tempfile::TempDir,
}

impl Daemon {
    fn start() -> Self {
        let binary = std::env::var_os("CODEDON_TERMINALD_BIN").unwrap_or_else(|| {
            panic!(
                "CODEDON_TERMINALD_BIN must point at a built codedon-terminald; run \
                 `cargo build --manifest-path vendor/terminald/Cargo.toml` and set it"
            )
        });
        let data_dir = tempfile::TempDir::new().expect("daemon dir");
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let endpoint = if cfg!(windows) {
            format!(
                r"\\.\pipe\codedon-mcp-terminal-test-{}-{nanos}",
                std::process::id()
            )
        } else {
            data_dir
                .path()
                .join("terminald.sock")
                .to_string_lossy()
                .into_owned()
        };
        let token = data_dir.path().join("terminald.token");
        let pid_record = data_dir.path().join("terminald.pid.json");
        let child = Command::new(binary)
            .arg("--data-dir")
            .arg(data_dir.path())
            .arg("--socket")
            .arg(&endpoint)
            .arg("--token")
            .arg(&token)
            .arg("--pid-record")
            .arg(&pid_record)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn codedon-terminald");
        let deadline = Instant::now() + Duration::from_secs(15);
        while !token.exists() {
            assert!(
                Instant::now() < deadline,
                "the daemon never wrote its token at {}",
                token.display()
            );
            std::thread::sleep(Duration::from_millis(25));
        }
        Self { child, data_dir }
    }

    fn dir(&self) -> &Path {
        self.data_dir.path()
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Poll the MCP-read screen cursor until `marker` appears, returning the accumulated text.
fn wait_for_marker(mcp: &mut McpChild, session: &str, marker: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut last = String::new();
    let mut offset = 0u64;
    loop {
        let read = mcp.call(
            "terminal_read",
            json!({"session": session, "offset": offset}),
        );
        let text = read["text"].as_str().unwrap_or_default().to_string();
        last.push_str(&text);
        offset = read["next_offset"].as_u64().unwrap_or(offset);
        if last.contains(marker) {
            return last;
        }
        assert!(
            Instant::now() < deadline,
            "the marker {marker:?} never appeared in the MCP screen read; last text:\n{last}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
#[ignore = "requires a built codedon-terminald; run with CODEDON_TERMINALD_BIN set"]
fn the_terminal_tools_drive_a_real_daemon_session_through_mcp() {
    let Some(mcp_binary) = find_mcp_binary() else {
        eprintln!("SKIP: no codedon-mcp binary is built on this host");
        return;
    };
    let daemon = Daemon::start();
    let workspace = daemon.dir().join("workspace");
    std::fs::create_dir_all(workspace.join("work")).expect("workspace");
    // Start the engine after the daemon so the routes resolve the pid record.
    let data = TestDataDir::new();
    let engine = EngineProcess::spawn(
        data,
        &[
            (
                "CODEDON_TERMINAL_DATA_DIR",
                daemon.dir().to_str().expect("utf-8 dir"),
            ),
            ("CODEDON_TERMINAL_DAEMON", "0"),
            ("CODEDON_MCP_BIN", &mcp_binary.to_string_lossy()),
        ],
        false,
    );
    let workspace_id = register_workspace(&engine, &workspace, true);

    let mut mcp = McpChild::spawn(&mcp_binary, engine.port(), &engine.token().to_hex());
    mcp.initialize();

    // 1. create: argv verbatim, workspace-relative cwd, the launcher tag and the label.
    let created = mcp.call(
        "terminal_create",
        json!({
            "workspace": workspace_id,
            "argv": shell_argv(),
            "cwd": "work",
            "cols": 100,
            "rows": 30,
            "kind": "agent",
            "label": "MCP",
        }),
    );
    assert_eq!(created["is_new"], true, "create: {created}");
    assert_eq!(created["kind"], "agent");
    assert_eq!(created["label"], "MCP");
    assert_eq!(created["workspace"], workspace_id.as_str());
    let cwd = created["cwd"].as_str().unwrap_or_default();
    assert!(
        cwd.replace('\\', "/").ends_with("workspace/work"),
        "the cwd is the resolved workspace-relative directory: {cwd}"
    );
    let session = created["session_id"]
        .as_str()
        .expect("session id")
        .to_string();

    // 2. read the freshly created screen (the daemon's rendered projection).
    let read = mcp.call("terminal_read", json!({"session": session, "offset": 0}));
    assert!(read["total_chars"].as_u64().is_some(), "read: {read}");

    // 3. send input and read the marker back through the MCP screen cursor.
    let sent = mcp.call(
        "terminal_send",
        json!({"session": session, "text": "echo MCP_MARKER_4242"}),
    );
    assert_eq!(sent["input_accepted"], true, "send: {sent}");
    let screen = wait_for_marker(&mut mcp, &session, "MCP_MARKER_4242");
    assert!(screen.contains("MCP_MARKER_4242"), "{screen}");

    // 4. rename cleans the label exactly like the engine route.
    let renamed = mcp.call(
        "terminal_rename",
        json!({"session": session, "label": "  MCP  Tests\t"}),
    );
    assert_eq!(renamed["label"], "MCP Tests", "rename: {renamed}");

    // 5. resize is advisory and reports the requested geometry.
    let resized = mcp.call(
        "terminal_resize",
        json!({"session": session, "cols": 132, "rows": 40}),
    );
    assert_eq!(resized["cols"], 132, "{resized}");
    assert_eq!(resized["rows"], 40);
    assert_eq!(resized["advisory"], true);

    // 6. focus records intent only: the server must never claim it applied the focus.
    let focused = mcp.call("terminal_focus", json!({"session": session}));
    assert_eq!(focused["intent_recorded"], true, "{focused}");
    assert_eq!(focused["applied"], false);
    assert_eq!(focused["applies_to"], "shell");
    assert_eq!(focused["live"], true);

    // 7. split: a sibling in the parent's workspace with the parent recorded.
    let split = mcp.call(
        "terminal_split",
        json!({"session": session, "direction": "down"}),
    );
    assert_eq!(split["split_from"], session.as_str(), "split: {split}");
    assert_eq!(split["direction"], "down");
    assert_eq!(split["workspace"], workspace_id.as_str());
    let child_session = split["session_id"].as_str().expect("child id").to_string();
    assert_ne!(child_session, session);

    // 8. transcript: write the raw recording into the trusted workspace; path + SHA-256 back.
    let transcript = mcp.call(
        "terminal_transcript",
        json!({"session": session, "workspace": workspace_id, "path": "mcp-transcript.txt"}),
    );
    assert_eq!(transcript["path"], "mcp-transcript.txt", "{transcript}");
    assert_eq!(transcript["workspace"], workspace_id.as_str());
    assert_eq!(transcript["media_type"], "text/plain");
    let sha256 = transcript["sha256"].as_str().expect("sha256");
    assert_eq!(sha256.len(), 64, "a lowercase SHA-256 hex: {sha256}");
    assert!(
        transcript["bytes"].as_u64().unwrap_or(0) > 0,
        "the transcript is not empty: {transcript}"
    );
    assert_eq!(transcript["metadata"]["session_id"], session.as_str());
    // The file is really in the workspace, its bytes are the recording, and its digest is the
    // SHA-256 the tool returned.
    let read_back = engine_get(
        &engine,
        &format!(
            "/v1/files/read?workspace={}&path=mcp-transcript.txt",
            workspace_id
        ),
    );
    assert_eq!(read_back.status, 200, "{}", read_back.text());
    let read_back = read_back.json::<Value>().expect("read json");
    let content = read_back["content"].as_str().unwrap_or_default();
    assert!(
        content.contains("MCP_MARKER_4242"),
        "the transcript file keeps the typed output: {read_back}"
    );
    assert_eq!(
        codedon_core::digest::digest_bytes(content.as_bytes()).as_str(),
        sha256,
        "the reported SHA-256 is the written bytes' digest"
    );
    let stat = engine_get(
        &engine,
        &format!(
            "/v1/files/stat?workspace={}&path=mcp-transcript.txt",
            workspace_id
        ),
    );
    assert_eq!(stat.status, 200, "{}", stat.text());
    let stat = stat.json::<Value>().expect("stat json");
    assert_eq!(
        stat["entry"]["meta"]["size"].as_u64(),
        Some(transcript["bytes"].as_u64().expect("bytes")),
        "the file size is the reported byte count: {stat}"
    );

    // The destination is confined to the workspace (and the transcript itself is untouched).
    let refusal = mcp.call_error(
        "terminal_transcript",
        json!({"session": session, "workspace": workspace_id, "path": "../escape.txt"}),
    );
    assert_eq!(code(&refusal), "invalid_request", "{refusal}");
    assert_eq!(refusal["field"], "path");

    // 9. a fenced kill with the wrong incarnation is the engine's typed `refused` outcome.
    let refused = mcp.call(
        "terminal_close",
        json!({"session": session, "expected_incarnation_id": "inc-does-not-match"}),
    );
    assert_eq!(refused["outcome"], "refused", "close: {refused}");
    assert_eq!(refused["refused"], true);
    assert!(refused["refused_reason"].as_str().is_some(), "{refused}");

    // 10. close both sessions; the daemon's outcome is the result.
    let closed_child = mcp.call("terminal_close", json!({"session": child_session}));
    assert_eq!(closed_child["outcome"], "ended", "{closed_child}");
    let closed = mcp.call("terminal_close", json!({"session": session}));
    assert_eq!(closed["outcome"], "ended", "{closed}");
}
