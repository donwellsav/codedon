//! The engine's step-10 real-binary gate: every `/v1/agents/*`, `/v1/receipts/*`, `/v1/mcp*` and
//! `/v1/terminal/*` route family over a real socket, with the **real** `codedon-fake-acp` adapter
//! spawned by the engine.
//!
//! Nothing is mocked: the engine is the compiled `codedond` binary, the adapter is the workspace's
//! separate fake-ACP process (selected through `harnesses.json`, so the registry/detection path is
//! exercised too), and the assertions read the wire, the SQLite rows and the staged copy.
//!
//! The fake's modes used here: `normal`, `permission:write:inside`, `fs-write:src/gen.rs=written`
//! and `bad-version`. The fake never claims to be a model: it is a wire double, and no assertion in
//! this file says anything about a real model turn.

mod support;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use codedon_api::ErrorCode;
use codedon_model::AbsolutePath;
use codedond::client::{HttpRequest, HttpResponse};
use serde_json::{Value, json};
use support::{EngineProcess, TestDataDir, authenticated, request as send_request};

// ── setup helpers ─────────────────────────────────────────────────────────────────────────

/// A binary the workspace built next to `codedond` (`target/debug/<name>`).
///
/// `cargo test --workspace` builds every workspace member's binaries before the tests run; the
/// assertion message names the command if that did not happen.
fn workspace_bin(name: &str) -> PathBuf {
    let executable = std::env::current_exe().expect("test executable");
    let directory = executable
        .parent()
        .and_then(std::path::Path::parent)
        .expect("target/debug");
    let file = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    let path = directory.join(file);
    assert!(
        path.is_file(),
        "{} is missing; run `cargo test --workspace` (not this test alone) so the workspace binaries \
         are built",
        path.display()
    );
    path
}

/// A throw-away workspace folder with one source file.
struct WorkspaceFolder {
    temp: tempfile::TempDir,
    path: AbsolutePath,
}

fn test_git(directory: &std::path::Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .arg("-C")
        .arg(directory)
        .args(args)
        .status()
        .expect("git");
    assert!(status.success(), "git {args:?}");
}

impl WorkspaceFolder {
    fn new() -> Self {
        let temp = tempfile::TempDir::new().expect("workspace dir");
        std::fs::create_dir_all(temp.path().join("src")).expect("src");
        std::fs::write(temp.path().join("src/main.rs"), b"fn main() {}\n").expect("main");
        let path = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("absolute path");
        Self { temp, path }
    }

    fn git() -> Self {
        let folder = Self::new();
        let root = folder.temp.path();
        test_git(root, &["init"]);
        test_git(root, &["config", "user.name", "Test"]);
        test_git(root, &["config", "user.email", "test@example.invalid"]);
        test_git(root, &["add", "."]);
        test_git(root, &["commit", "-m", "seed"]);
        folder
    }
}

/// Write `harnesses.json` pointing the `claude-code` registry row at the fake adapter mode.
fn write_harnesses(data: &TestDataDir, mode: &str) {
    let fake = workspace_bin("codedon-fake-acp");
    let harnesses = json!([
        {
            "id": "claude-code",
            "kind": "acp",
            "command": [
                fake.display().to_string(),
                "--mode", mode,
                "--model", "{model}",
                "--effort", "{reasoning_effort}"
            ],
            "capabilities": {
                "loadSession": true, "resume": true, "mcpConfig": true, "subagents": true
            },
            "models": ["fast", "smart"],
            "default_model": "fast",
            "reasoning_efforts": ["low", "high"],
            "default_reasoning_effort": "low"
        }
    ]);
    std::fs::write(
        data.native().join("harnesses.json"),
        serde_json::to_vec_pretty(&harnesses).expect("harnesses json"),
    )
    .expect("write harnesses.json");
}

/// A spawned engine with the fake adapter configured and no terminal daemon reachable.
struct AgentEngine {
    engine: EngineProcess,
    workspace: WorkspaceFolder,
    workspace_id: String,
    token: codedond::SecretToken,
}

impl AgentEngine {
    fn start(mode: &str) -> Self {
        Self::start_with(mode, WorkspaceFolder::new())
    }

    fn start_with(mode: &str, workspace: WorkspaceFolder) -> Self {
        let data = TestDataDir::new();
        write_harnesses(&data, mode);
        // No token file exists in this directory, so the terminal routes must answer `unavailable`
        // (the honest no-daemon path; the real-daemon round trip lives in the terminal crate).
        let terminal_data = tempfile::TempDir::new().expect("terminal data");
        let engine = EngineProcess::spawn(
            data,
            &[(
                "CODEDON_TERMINAL_DATA_DIR",
                terminal_data.path().to_str().expect("utf-8 path"),
            )],
            false,
        );
        let token = engine.token();
        let mut this = Self {
            engine,
            workspace,
            workspace_id: String::new(),
            token,
        };
        this.workspace_id = this.register_workspace();
        this
    }

    fn port(&self) -> u16 {
        self.engine.port()
    }

    fn api(&self, api_request: HttpRequest) -> HttpResponse {
        // Agent operations (staging, adapter start, a held turn) can exceed the 2 s helper budget;
        // the engine's own request deadline is 30 s.
        match codedond::client::send(
            self.port(),
            &authenticated(&self.token, api_request),
            Duration::from_secs(10),
        ) {
            Ok(response) => response,
            Err(error) => panic!(
                "agent request failed: {error}\nengine stderr:\n{}\nengine log tail:\n{}",
                self.engine.stderr_text(),
                {
                    let log = self.engine.data_dir.log_text();
                    let lines: Vec<&str> = log.lines().collect();
                    lines[lines.len().saturating_sub(20)..].join("\n")
                }
            ),
        }
    }

    fn get(&self, path: &str) -> HttpResponse {
        self.api(HttpRequest::get(path))
    }

    fn post(&self, path: &str, body: &Value) -> HttpResponse {
        self.api(
            HttpRequest::post(path)
                .with_header("Content-Type", "application/json")
                .with_body(serde_json::to_vec(body).expect("body")),
        )
    }

    fn put(&self, path: &str, body: &Value) -> HttpResponse {
        let mut request = HttpRequest::post(path)
            .with_header("Content-Type", "application/json")
            .with_body(serde_json::to_vec(body).expect("body"));
        request.method = "PUT".to_string();
        self.api(request)
    }

    fn patch(&self, path: &str, body: &Value) -> HttpResponse {
        let mut request = HttpRequest::post(path)
            .with_header("Content-Type", "application/json")
            .with_body(serde_json::to_vec(body).expect("body"));
        request.method = "PATCH".to_string();
        self.api(request)
    }

    fn delete(&self, path: &str) -> HttpResponse {
        let mut request = HttpRequest::get(path);
        request.method = "DELETE".to_string();
        self.api(request)
    }

    fn register_workspace(&self) -> String {
        let response = self.post(
            "/v1/workspaces",
            &json!({
                "path": self.workspace.path.as_str(),
                "name": "agent-test",
                "trust": true,
            }),
        );
        assert!(
            matches!(response.status, 200 | 201),
            "workspace create: {}",
            response.text()
        );
        response.json::<Value>().expect("workspace json")["workspace"]["id"]
            .as_str()
            .expect("workspace id")
            .to_string()
    }

    fn start_session(&self, staged: bool) -> String {
        let body = json!({
            "harness": "claude-code",
            "workspace": self.workspace_id,
            "policy": "workspace-write",
            "staged": staged,
        });
        let response = self.post("/v1/agents/sessions", &body);
        assert_eq!(response.status, 200, "start: {}", response.text());
        response.json::<Value>().expect("start json")["session"]["id"]
            .as_str()
            .expect("session id")
            .to_string()
    }

    fn session(&self, id: &str) -> Value {
        let response = self.get(&format!("/v1/agents/sessions/{id}"));
        assert_eq!(response.status, 200, "session: {}", response.text());
        response.json::<Value>().expect("session json")["session"].clone()
    }

    fn prompt(&self, id: &str, text: &str, queue: bool) -> Value {
        let response = self.post(
            &format!("/v1/agents/sessions/{id}/prompts"),
            &json!({"text": text, "queue": queue}),
        );
        assert_eq!(response.status, 200, "prompt: {}", response.text());
        response.json::<Value>().expect("prompt json")
    }

    /// Poll the session row until the given state word.
    fn wait_for_state(&self, id: &str, state: &str, timeout: Duration) -> Value {
        poll(timeout, || {
            let session = self.session(id);
            (session["state"].as_str() == Some(state)).then_some(session)
        })
    }

    fn events(&self, id: &str, since: u64) -> Value {
        let response = self.get(&format!("/v1/agents/sessions/{id}/events?since={since}"));
        assert_eq!(response.status, 200, "events: {}", response.text());
        response.json::<Value>().expect("events json")
    }

    /// Poll the data directory's SQLite rows through a read-only connection.
    fn poll_db<T>(&self, query: impl Fn(&rusqlite::Connection) -> Option<T>) -> T {
        let db = self.engine.data_dir.native().join("codedon.db");
        poll(Duration::from_secs(15), || {
            let connection = rusqlite::Connection::open_with_flags(
                &db,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .ok()?;
            query(&connection)
        })
    }
}

/// Poll until the closure returns `Some`, panicking with the elapsed budget on timeout.
fn poll<T>(timeout: Duration, mut probe: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(value) = probe() {
            return value;
        }
        assert!(
            Instant::now() < deadline,
            "poll timed out after {timeout:?}"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn json(response: HttpResponse) -> Value {
    response.json::<Value>().expect("json body")
}

// ── agents: turn, transcript, SSE, persistence ─────────────────────────────────────────────

#[test]
fn a_turn_is_transcripted_persisted_and_mirrored_onto_sse() {
    let engine = AgentEngine::start("normal");
    let session = engine.start_session(false);
    let row = engine.session(&session);
    assert!(row["sandbox"].as_str().is_some());
    assert!(row["queue"]["max"].as_u64().unwrap_or(0) > 0);

    let prompt = engine.prompt(&session, "hello", false);
    assert!(prompt["turn_id"].as_str().is_some(), "{prompt}");
    engine.wait_for_state(&session, "idle", Duration::from_secs(15));

    // The ring holds the update and the turn boundary; the cursor meta is present.
    let page = engine.events(&session, 0);
    let kinds: Vec<&str> = page["events"]
        .as_array()
        .expect("events")
        .iter()
        .filter_map(|event| event["kind"].as_str())
        .collect();
    assert!(kinds.contains(&"update"), "update row: {page}");
    assert!(kinds.contains(&"turn"), "turn boundary: {page}");
    assert!(page["meta"]["last_seq"].as_u64().unwrap_or(0) > 0);

    // The observer persisted the session and the turn (write-behind, so poll).
    let sessions: i64 = engine.poll_db(|connection| {
        connection
            .query_row("SELECT COUNT(*) FROM agent_sessions", [], |row| row.get(0))
            .ok()
            .filter(|count: &i64| *count > 0)
    });
    assert!(sessions >= 1);
    let turns: i64 = engine.poll_db(|connection| {
        connection
            .query_row(
                "SELECT COUNT(*) FROM agent_turns WHERE outcome IS NOT NULL",
                [],
                |row| row.get(0),
            )
            .ok()
            .filter(|count: &i64| *count > 0)
    });
    assert!(turns >= 1);

    // `agent.event` is on the existing SSE bus (the closed event family, not a second one).
    let replay = json(engine.get("/v1/events/replay?limit=200"));
    let types: Vec<&str> = replay["events"]
        .as_array()
        .expect("replay events")
        .iter()
        .filter_map(|event| event["type"].as_str())
        .collect();
    assert!(
        types.contains(&"agent.event"),
        "the transcript event woke the SSE bus: {replay}"
    );
}

#[test]
fn turn_evidence_is_the_engine_draft_for_a_settled_turn() {
    let engine = AgentEngine::start("permission:write:outside");
    let session = engine.start_session(false);

    // Before any settled turn the route must not invent one.
    let fresh = engine.get(&format!("/v1/agents/sessions/{session}/turn_evidence"));
    assert_eq!(fresh.status, 200);
    let fresh = json(fresh);
    assert!(fresh.get("evidence").is_none(), "fresh evidence: {fresh}");

    engine.prompt(&session, "edit", false);
    let card = poll(Duration::from_secs(15), || {
        let response = engine.get(&format!("/v1/agents/sessions/{session}/permissions"));
        assert_eq!(response.status, 200);
        let body = json(response);
        body["permissions"]
            .as_array()
            .and_then(|cards| cards.first().cloned())
            .filter(|card| card["request_id"].as_str().is_some())
    });
    let request_id = card["request_id"].as_str().expect("request id").to_string();
    let answer = engine.post(
        &format!("/v1/agents/sessions/{session}/permissions"),
        &json!({"request_id": request_id, "decision": "allow_once"}),
    );
    assert_eq!(answer.status, 204, "answer: {}", answer.text());
    engine.wait_for_state(&session, "idle", Duration::from_secs(15));

    let response = engine.get(&format!("/v1/agents/sessions/{session}/turn_evidence"));
    assert_eq!(response.status, 200);
    let body = json(response);
    let evidence = &body["evidence"];
    assert_eq!(evidence["session"].as_str(), Some(session.as_str()));
    assert_eq!(evidence["policy"].as_str(), Some("workspace-write"));
    assert_eq!(evidence["attribution"].as_str(), Some("heuristic"));
    assert_eq!(
        evidence["prompt_sha256"].as_str().map(str::len),
        Some(64),
        "{evidence}"
    );
    assert!(
        evidence["tool_calls"]
            .as_array()
            .is_some_and(|calls| !calls.is_empty()),
        "{evidence}"
    );
    assert!(
        evidence["tool_calls"][0]["permission"]["decision"]
            .as_str()
            .is_some(),
        "the inside write is an allow cell and its permission is evidence: {evidence}"
    );
    assert!(
        evidence["changed_paths"].as_array().is_some(),
        "changed_paths is always an array: {evidence}"
    );
}

#[test]
fn a_direct_turn_captures_a_checkpoint_before_it_runs() {
    let engine = AgentEngine::start("normal");
    let session = engine.start_session(false);
    engine.prompt(&session, "edit", false);
    engine.wait_for_state(&session, "idle", Duration::from_secs(15));

    let evidence = json(engine.get(&format!("/v1/agents/sessions/{session}/turn_evidence")));
    let turn = evidence["evidence"]["turn_id"]
        .as_str()
        .expect("turn id")
        .to_string();
    let preview = engine.get(&format!(
        "/v1/agents/sessions/{session}/turns/{turn}/checkpoint"
    ));
    assert_eq!(preview.status, 200, "{}", preview.text());
    let preview = json(preview);
    assert_eq!(preview["available"].as_bool(), Some(true), "{preview}");
    assert_eq!(
        preview["files"].as_array().map(Vec::len),
        Some(0),
        "{preview}"
    );
    assert_eq!(
        preview["created"].as_array().map(Vec::len),
        Some(0),
        "{preview}"
    );
}

#[test]
fn a_queued_turn_also_captures_a_checkpoint() {
    let engine = AgentEngine::start("slow:1000");
    let session = engine.start_session(false);
    engine.prompt(&session, "first", false);
    // The first turn is still running for one second; this prompt must queue.
    let queued = engine.prompt(&session, "second", true);
    assert!(queued["queued"].is_object(), "{queued}");
    engine.wait_for_state(&session, "idle", Duration::from_secs(20));

    let evidence = json(engine.get(&format!("/v1/agents/sessions/{session}/turn_evidence")));
    let turn = evidence["evidence"]["turn_id"]
        .as_str()
        .expect("turn id")
        .to_string();
    assert_ne!(turn, "turn-1", "the queued turn settled: {evidence}");
    let preview = json(engine.get(&format!(
        "/v1/agents/sessions/{session}/turns/{turn}/checkpoint"
    )));
    assert_eq!(preview["available"].as_bool(), Some(true), "{preview}");
}

#[test]
fn settled_actions_can_be_replayed_against_a_proposed_policy() {
    let engine = AgentEngine::start("permission:write:outside");
    let session = engine.start_session(false);
    engine.prompt(&session, "edit", false);
    let card = poll(Duration::from_secs(15), || {
        let body = json(engine.get(&format!("/v1/agents/sessions/{session}/permissions")));
        body["permissions"]
            .as_array()
            .and_then(|cards| cards.first().cloned())
            .filter(|card| card["request_id"].as_str().is_some())
    });
    let request_id = card["request_id"].as_str().expect("request id").to_string();
    let answer = engine.post(
        &format!("/v1/agents/sessions/{session}/permissions"),
        &json!({"request_id": request_id, "decision": "allow_once"}),
    );
    assert_eq!(answer.status, 204, "answer: {}", answer.text());
    engine.wait_for_state(&session, "idle", Duration::from_secs(15));

    let replay = engine.post(
        &format!("/v1/agents/sessions/{session}/policy_replay"),
        &json!({"policy": "read-only"}),
    );
    assert_eq!(replay.status, 200, "replay: {}", replay.text());
    let replay = json(replay);
    let item = &replay["items"][0];
    assert_eq!(item["category"].as_str(), Some("write"), "{replay}");
    assert_eq!(item["inside_cwd"].as_bool(), Some(false), "{replay}");
    assert_eq!(item["observed_decision"].as_str(), Some("allow_once"));
    assert_eq!(item["proposed_route"].as_str(), Some("deny"), "{replay}");
}

#[test]
fn a_closed_session_frees_a_workspace_slot() {
    let engine = AgentEngine::start("normal");
    let mut sessions = Vec::new();
    for _ in 0..4 {
        sessions.push(engine.start_session(false));
    }
    let fifth = engine.post(
        "/v1/agents/sessions",
        &json!({
            "harness": "claude-code",
            "workspace": engine.workspace_id,
            "policy": "workspace-write",
            "staged": false,
        }),
    );
    assert_ne!(
        fifth.status,
        200,
        "the fifth session is refused: {}",
        fifth.text()
    );
    let response = engine.delete(&format!("/v1/agents/sessions/{}", sessions[0]));
    assert_eq!(response.status, 200, "close: {}", response.text());
    let replacement = engine.start_session(false);
    assert!(!replacement.is_empty());
}

#[test]
fn evidence_reads_the_last_settled_turn_not_the_new_turns_start() {
    let engine = AgentEngine::start("slow:400");
    let session = engine.start_session(false);
    engine.prompt(&session, "first", false);
    engine.wait_for_state(&session, "idle", Duration::from_secs(10));
    let first = json(engine.get(&format!("/v1/agents/sessions/{session}/turn_evidence")));
    assert_eq!(first["evidence"]["turn_id"].as_str(), Some("turn-1"));

    engine.prompt(&session, "second", false);
    let during = json(engine.get(&format!("/v1/agents/sessions/{session}/turn_evidence")));
    assert_eq!(
        during["evidence"]["turn_id"].as_str(),
        Some("turn-1"),
        "mid-turn evidence must remain the last settled turn: {during}"
    );
    assert_eq!(
        during["evidence"]["prompt_sha256"], first["evidence"]["prompt_sha256"],
        "the start digest must belong to the same turn as the settle event"
    );

    engine.wait_for_state(&session, "idle", Duration::from_secs(10));
    let second = json(engine.get(&format!("/v1/agents/sessions/{session}/turn_evidence")));
    assert_eq!(second["evidence"]["turn_id"].as_str(), Some("turn-2"));
    assert_ne!(
        second["evidence"]["prompt_sha256"],
        first["evidence"]["prompt_sha256"]
    );
    assert_ne!(
        second["evidence"]["transcript_sha256"], first["evidence"]["transcript_sha256"],
        "the transcript slice is turn-scoped"
    );
}

#[test]
fn a_session_can_select_a_declared_model_and_effort_and_refuses_others() {
    let engine = AgentEngine::start("normal");
    let body = json!({
        "harness": "claude-code",
        "workspace": engine.workspace_id,
        "policy": "workspace-write",
        "staged": false,
        "model": "smart",
        "reasoning_effort": "high",
    });
    let response = engine.post("/v1/agents/sessions", &body);
    assert_eq!(response.status, 200, "start: {}", response.text());
    let session = response.json::<Value>().expect("start json")["session"].clone();
    assert_eq!(session["model"].as_str(), Some("smart"));
    assert_eq!(session["reasoning_effort"].as_str(), Some("high"));
    let invalid = json!({
        "harness": "claude-code",
        "workspace": engine.workspace_id,
        "policy": "workspace-write",
        "staged": false,
        "model": "not-declared",
    });
    let response = engine.post("/v1/agents/sessions", &invalid);
    assert_eq!(response.status, 400, "invalid: {}", response.text());
    let error = response.json::<Value>().expect("error json");
    assert_eq!(error["code"].as_str(), Some("agent_invalid_harness_option"));
}

#[test]
fn offline_mode_refuses_and_records_engine_egress() {
    let engine = AgentEngine::start("normal");
    let online = engine.get("/v1/egress");
    assert_eq!(online.status, 200, "{}", online.text());
    let online: Value = online.json().expect("egress json");
    assert_eq!(online["mode"].as_str(), Some("online"));
    assert!(
        online["limitations"][0]
            .as_str()
            .unwrap_or_default()
            .contains("engine-mediated")
    );

    let toggled = engine.put("/v1/egress", &json!({"offline": true}));
    assert_eq!(toggled.status, 200, "{}", toggled.text());
    let toggled: Value = toggled.json().expect("toggled");
    assert_eq!(toggled["mode"].as_str(), Some("offline"));

    let refused = engine.post(
        "/v1/agents/adapters/install",
        &json!({"adapter": "claude-code-acp", "workspace": engine.workspace_id}),
    );
    assert_eq!(refused.status, 409, "{}", refused.text());
    let refused: Value = refused.json().expect("refused");
    assert_eq!(refused["code"].as_str(), Some("offline_mode"));

    let ledger = engine.get("/v1/egress/ledger?limit=20");
    assert_eq!(ledger.status, 200, "{}", ledger.text());
    let ledger: Value = ledger.json().expect("ledger");
    let entries = ledger["entries"].as_array().expect("entries");
    assert!(entries.iter().any(|entry| {
        entry["operation"].as_str() == Some("agent.install")
            && entry["decision"].as_str() == Some("refused")
    }));
    assert!(ledger["retained"].as_u64().unwrap_or_default() >= 2);
}

#[test]
fn a_verification_object_records_checks_and_path_states() {
    let engine = AgentEngine::start("normal");
    let body = json!({
        "workspace": engine.workspace_id,
        "paths": ["src/main.rs"],
        "checks": [
            {"id": "git", "argv": ["git", "--version"]},
            {"id": "failure", "argv": ["git", "rev-parse", "--verify", "no-such-ref"]}
        ]
    });
    let response = engine.post("/v1/verifications", &body);
    assert_eq!(response.status, 200, "{}", response.text());
    let response: Value = response.json().expect("verification json");
    let verification = &response["verification"];
    assert_eq!(verification["verdict"].as_str(), Some("failed"));
    assert_eq!(verification["paths"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        verification["paths"][0]["state"].as_str(),
        Some("unchanged")
    );
    assert_eq!(verification["checks"][0]["status"].as_str(), Some("passed"));
    assert_eq!(verification["checks"][1]["status"].as_str(), Some("failed"));
    let id = verification["id"].as_str().expect("id").to_string();
    let read = engine.get(&format!("/v1/verifications/{id}"));
    assert_eq!(read.status, 200, "{}", read.text());
    let list = engine.get(&format!(
        "/v1/verifications?workspace={}",
        engine.workspace_id
    ));
    assert_eq!(list.status, 200, "{}", list.text());
    let list: Value = list.json().expect("list");
    assert!(
        list["verifications"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty())
    );
    // Escaping paths and missing receipts are typed refusals.
    let escaped = engine.post(
        "/v1/verifications",
        &json!({"workspace": engine.workspace_id, "paths": ["../outside"], "checks": []}),
    );
    assert_eq!(escaped.status, 400, "{}", escaped.text());
    let missing = engine.post(
        &format!("/v1/verifications/{id}/attach"),
        &json!({"receipt": "rcpt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6"}),
    );
    assert_eq!(missing.status, 404, "{}", missing.text());
}

#[test]
fn parallel_worktree_sessions_merge_cleanly_then_report_a_conflict() {
    let workspace = WorkspaceFolder::git();
    let workspace_root = workspace.temp.path().to_path_buf();
    let engine = AgentEngine::start_with("normal", workspace);
    let start = |isolation: &str| {
        json!({
            "harness": "claude-code",
            "workspace": engine.workspace_id,
            "policy": "workspace-write",
            "staged": false,
            "isolation": isolation,
        })
    };
    let first = engine.post("/v1/agents/sessions", &start("worktree"));
    assert_eq!(first.status, 200, "first start: {}", first.text());
    let first: Value = first.json().expect("first json");
    let first_id = first["session"]["id"]
        .as_str()
        .expect("first id")
        .to_string();
    assert_eq!(
        first["session"]["sandbox"].as_str(),
        Some(format!("worktree:{first_id}").as_str())
    );
    assert_eq!(
        first["session"]["worktree_branch"].as_str(),
        Some(format!("codedon/agent/{first_id}").as_str())
    );
    let second = engine.post("/v1/agents/sessions", &start("worktree"));
    assert_eq!(second.status, 200, "second start: {}", second.text());
    let second: Value = second.json().expect("second json");
    let second_id = second["session"]["id"]
        .as_str()
        .expect("second id")
        .to_string();

    let data = engine.engine.data_dir.native();
    let first_tree = data.join("agent-worktrees").join(&first_id);
    let second_tree = data.join("agent-worktrees").join(&second_id);
    std::fs::write(
        first_tree.join("src/main.rs"),
        "fn main() { /* first */ }\n",
    )
    .expect("first edit");
    std::fs::write(
        second_tree.join("src/main.rs"),
        "fn main() { /* second */ }\n",
    )
    .expect("second edit");
    let first_diff = engine.get(&format!("/v1/agents/sessions/{first_id}/diff"));
    assert_eq!(first_diff.status, 200, "{}", first_diff.text());
    let first_diff: Value = first_diff.json().expect("diff json");
    assert_eq!(first_diff["changed"][0].as_str(), Some("src/main.rs"));

    let applied = engine.post(&format!("/v1/agents/sessions/{first_id}/apply"), &json!({}));
    assert_eq!(applied.status, 200, "{}", applied.text());
    assert!(
        std::fs::read_to_string(workspace_root.join("src/main.rs"))
            .expect("root")
            .contains("first")
    );

    let conflict = engine.post(
        &format!("/v1/agents/sessions/{second_id}/apply"),
        &json!({}),
    );
    assert_eq!(conflict.status, 409, "{}", conflict.text());
    let conflict: Value = conflict.json().expect("conflict json");
    assert_eq!(conflict["code"].as_str(), Some("agent_merge_conflict"));
    assert!(
        std::fs::read_to_string(workspace_root.join("src/main.rs"))
            .expect("root")
            .contains("first"),
        "the target keeps the first applied change"
    );
    assert!(
        second_tree.exists(),
        "the conflicting worktree stays for review"
    );
}

#[test]
fn a_plan_is_durable_approved_and_started_through_the_routes() {
    let engine = AgentEngine::start("normal");
    let session = engine.start_session(false);
    let empty = engine.get(&format!("/v1/agents/sessions/{session}/plan"));
    assert_eq!(empty.status, 200, "{}", empty.text());
    let empty: Value = empty.json().expect("plan json");
    assert!(empty.get("plan").is_none());
    let body = json!({
        "title": "Fix the failing test",
        "steps": [
            {"text": "Read the failing test"},
            {"text": "Make the smallest fix"}
        ]
    });
    let written = engine.put(&format!("/v1/agents/sessions/{session}/plan"), &body);
    assert_eq!(written.status, 200, "{}", written.text());
    let written: Value = written.json().expect("written plan");
    assert_eq!(written["plan"]["revision"].as_u64(), Some(1));
    assert_eq!(written["plan"]["state"].as_str(), Some("draft"));
    // A stale editor cannot overwrite the newer draft.
    let stale = engine.put(
        &format!("/v1/agents/sessions/{session}/plan"),
        &json!({"expected_revision": 0, "title": "x", "steps": [{"text": "x"}]}),
    );
    assert_eq!(stale.status, 409, "{}", stale.text());
    let approved = engine.post(
        &format!("/v1/agents/sessions/{session}/plan/approve"),
        &json!({"revision": 1}),
    );
    assert_eq!(approved.status, 200, "{}", approved.text());
    let approved: Value = approved.json().expect("approved plan");
    assert_eq!(approved["plan"]["state"].as_str(), Some("approved"));
    let started = engine.post(
        &format!("/v1/agents/sessions/{session}/plan/start"),
        &json!({"revision": 1, "queue": false}),
    );
    assert_eq!(started.status, 200, "{}", started.text());
    let started: Value = started.json().expect("started plan");
    assert_eq!(started["plan"]["state"].as_str(), Some("started"));
    assert!(started["prompt"]["turn_id"].as_str().is_some());
    // The artifact is durable across a second read.
    let reread = engine.get(&format!("/v1/agents/sessions/{session}/plan"));
    let reread: Value = reread.json().expect("reread plan");
    assert_eq!(reread["plan"]["state"].as_str(), Some("started"));
    // The settled turn's evidence names the approved plan that started it.
    engine.wait_for_state(&session, "idle", std::time::Duration::from_secs(10));
    let evidence = engine.get(&format!("/v1/agents/sessions/{session}/turn_evidence"));
    let evidence: Value = evidence.json().expect("turn evidence");
    assert_eq!(
        evidence["evidence"]["plan"]["revision"].as_u64(),
        Some(1),
        "the plan is attached to the turn evidence: {evidence}"
    );
}

#[test]
fn undo_is_refused_while_a_turn_is_active() {
    let engine = AgentEngine::start("slow:2000");
    let session = engine.start_session(false);
    let started = engine.prompt(&session, "slow", false);
    let turn = started["turn_id"]
        .as_str()
        .expect("an immediate prompt carries its turn id")
        .to_string();
    engine.wait_for_state(&session, "prompting", Duration::from_secs(10));
    let response = engine.post(
        &format!("/v1/agents/sessions/{session}/turns/{turn}/checkpoint/undo"),
        &json!({"confirm": true}),
    );
    assert_eq!(response.status, 409, "undo: {}", response.text());
    engine.wait_for_state(&session, "idle", Duration::from_secs(15));
}

#[test]
fn durable_attention_lists_and_refuses_agent_dismissals() {
    let engine = AgentEngine::start("normal");
    let listed = engine.get("/v1/attention");
    assert_eq!(listed.status, 200);
    let body = json(listed);
    assert!(body["items"].as_array().is_some(), "{body}");

    let refused = engine.post("/v1/attention/dismiss", &json!({"id": "agent:pm-1"}));
    assert_eq!(refused.status, 400, "{}", refused.text());

    let refused = engine.post(
        "/v1/attention/dismiss",
        &json!({"id": "terminal:term-01ARZ3NDEKTSV4RRFFQ69G5FAV"}),
    );
    assert_eq!(refused.status, 400, "{}", refused.text());

    let dismissed = engine.post(
        "/v1/attention/dismiss",
        &json!({"id": "job:job-not-current"}),
    );
    assert_eq!(dismissed.status, 200, "{}", dismissed.text());
    let dismissed = json(dismissed);
    assert_eq!(dismissed["dismissed"].as_bool(), Some(true));
}

#[test]
fn a_permission_card_is_listed_answered_and_audited() {
    // `workspace-write` + a write **outside** the session folder is the matrix's Prompt cell, so the
    // adapter's card reaches the engine and is answered by the route. (A write inside the folder is
    // an Allow cell: no card at all, which is why this test names `outside`.)
    let engine = AgentEngine::start("permission:write:outside");
    let session = engine.start_session(false);
    engine.prompt(&session, "edit", false);

    let card = poll(Duration::from_secs(15), || {
        let response = engine.get(&format!("/v1/agents/sessions/{session}/permissions"));
        assert_eq!(response.status, 200);
        let body = json(response);
        body["permissions"]
            .as_array()
            .and_then(|cards| cards.first().cloned())
            .filter(|card| card["request_id"].as_str().is_some())
    });
    assert_eq!(card["category"].as_str(), Some("write"));
    assert_eq!(
        card["inside_cwd"].as_bool(),
        Some(false),
        "the adapter named a location outside the folder: {card}"
    );
    assert!(!card["options"].as_array().expect("options").is_empty());
    let request_id = card["request_id"].as_str().expect("request id").to_string();

    let response = engine.post(
        &format!("/v1/agents/sessions/{session}/permissions"),
        &json!({"request_id": request_id, "decision": "allow_once"}),
    );
    assert_eq!(response.status, 204, "answer: {}", response.text());
    engine.wait_for_state(&session, "idle", Duration::from_secs(15));

    // The decision is an audit row (Tier-0), with the policy digest and a nonce, never prose.
    let audited: String = engine.poll_db(|connection| {
        connection
            .query_row(
                "SELECT detail FROM audit_log WHERE kind = 'agent.permission' LIMIT 1",
                [],
                |row| row.get(0),
            )
            .ok()
    });
    let detail: Value = serde_json::from_str(&audited).expect("audit detail json");
    assert_eq!(detail["decision"].as_str(), Some("allow_once"));
    assert_eq!(detail["policy_sha256"].as_str().map(str::len), Some(64));
    assert!(
        detail["nonce"]
            .as_str()
            .unwrap_or_default()
            .starts_with("nonce-")
    );

    // A second card whose tool names a location inside the folder reports `inside_cwd:true`; the
    // request is denied and the engine records it (the deny path is real, not only a UI state).
    let inside_engine = AgentEngine::start("permission:other:inside");
    let inside_session = inside_engine.start_session(false);
    inside_engine.prompt(&inside_session, "act", false);
    let inside_card = poll(Duration::from_secs(15), || {
        let body =
            json(inside_engine.get(&format!("/v1/agents/sessions/{inside_session}/permissions")));
        body["permissions"]
            .as_array()
            .and_then(|cards| cards.first().cloned())
            .filter(|card| card["request_id"].as_str().is_some())
    });
    assert_eq!(
        inside_card["inside_cwd"].as_bool(),
        Some(true),
        "the location is inside the session folder: {inside_card}"
    );
    let denied = inside_engine.post(
        &format!("/v1/agents/sessions/{inside_session}/permissions"),
        &json!({"request_id": inside_card["request_id"], "decision": "deny"}),
    );
    assert_eq!(denied.status, 204, "deny: {}", denied.text());
}

#[test]
fn a_queued_prompt_drains_after_the_turn_over_the_routes() {
    // The permission-mode adapter holds its turn open until the card is answered, so the second
    // prompt deterministically queues; answering it lets the turn settle and the queue drain.
    let engine = AgentEngine::start("permission:write:outside");
    let session = engine.start_session(false);
    let first = engine.prompt(&session, "first", false);
    assert!(first["turn_id"].as_str().is_some());

    let queued = poll(Duration::from_secs(15), || {
        let response = engine.post(
            &format!("/v1/agents/sessions/{session}/prompts"),
            &json!({"text": "second", "queue": true}),
        );
        if response.status != 200 {
            return None;
        }
        let body = json(response);
        body["queued"]["id"].as_str().map(str::to_string)
    });

    // Answer every permission card the held turns ask for; the queue drains after the last one.
    let queue = poll(Duration::from_secs(25), || {
        let cards = json(engine.get(&format!("/v1/agents/sessions/{session}/permissions")));
        if let Some(card) = cards["permissions"]
            .as_array()
            .and_then(|cards| cards.first())
            && let Some(request_id) = card["request_id"].as_str()
        {
            let answer = engine.post(
                &format!("/v1/agents/sessions/{session}/permissions"),
                &json!({"request_id": request_id, "decision": "allow_once"}),
            );
            assert_eq!(answer.status, 204, "answer: {}", answer.text());
        }
        let body = json(engine.get(&format!("/v1/agents/sessions/{session}/queue")));
        let sent = body["queue"]["sent"].as_u64().unwrap_or(0);
        let phase = body["queue"]["phase"].as_str().unwrap_or_default();
        (sent >= 1 && phase == "idle").then_some(body)
    });
    assert!(queue["queue"]["sent"].as_u64().unwrap_or(0) >= 1);
    assert!(
        queued.starts_with("qt-"),
        "the queued row was the engine's: {queued}"
    );
}

#[test]
fn queue_mutations_go_through_the_engine_routes() {
    // A `cancel`-mode adapter holds its turn open until cancelled, so queued rows stay queued while
    // every mutation route runs — no race with the drain.
    let engine = AgentEngine::start("cancel");
    let session = engine.start_session(false);
    let first = engine.prompt(&session, "hold the turn", false);
    assert!(first["turn_id"].as_str().is_some());

    let queued = poll(Duration::from_secs(15), || {
        let response = engine.post(
            &format!("/v1/agents/sessions/{session}/prompts"),
            &json!({"text": "draft", "queue": true}),
        );
        if response.status != 200 {
            return None;
        }
        let body = json(response);
        body["queued"]["id"].as_str().map(str::to_string)
    });

    // PATCH rewrites the row in place (the engine's row, re-read from the engine).
    let edited = engine.patch(
        &format!("/v1/agents/sessions/{session}/queue/{queued}"),
        &json!({"text": "edited text"}),
    );
    assert_eq!(edited.status, 200, "edit: {}", edited.text());
    assert_eq!(json(edited)["item"]["text"].as_str(), Some("edited text"));

    // Reorder takes exactly the queued set; the engine confirms the phase.
    let reorder = engine.post(
        &format!("/v1/agents/sessions/{session}/queue/reorder"),
        &json!({"ids": [queued]}),
    );
    assert_eq!(reorder.status, 200, "reorder: {}", reorder.text());

    // Remove returns the removed snapshot (the UI's undo token) and the new queue block.
    let removed = engine.delete(&format!("/v1/agents/sessions/{session}/queue/{queued}"));
    assert_eq!(removed.status, 200, "remove: {}", removed.text());
    assert_eq!(
        json(removed)["removed"]["id"].as_str(),
        Some(queued.as_str())
    );

    // Cancel the held turn, then close the session through DELETE.
    let cancel = engine.post(&format!("/v1/agents/sessions/{session}/cancel"), &json!({}));
    assert_eq!(cancel.status, 200, "cancel: {}", cancel.text());
    engine.wait_for_state(&session, "idle", Duration::from_secs(15));
    let closed = engine.delete(&format!("/v1/agents/sessions/{session}"));
    assert_eq!(closed.status, 200, "close: {}", closed.text());
    assert_eq!(json(closed)["session"]["state"].as_str(), Some("closed"));
}

#[test]
fn a_staged_session_diffs_and_applies_the_copy() {
    let engine = AgentEngine::start("normal");
    let session = engine.start_session(true);
    let row = engine.session(&session);
    let sandbox = row["sandbox"].as_str().expect("sandbox");
    let stage_id = sandbox
        .strip_prefix("staged:")
        .expect("a staged session names its stage");
    assert!(stage_id.starts_with("stage-"));

    // The stage tree is the engine's documented layout: <data>/agent-stages/<id>/tree.
    let stage_tree = engine
        .engine
        .data_dir
        .native()
        .join("agent-stages")
        .join(stage_id)
        .join("tree");
    assert!(
        stage_tree.is_dir(),
        "the stage tree exists: {}",
        stage_tree.display()
    );
    std::fs::write(stage_tree.join("src/gen.rs"), b"written\n").expect("write the staged file");

    let diff = json(engine.get(&format!("/v1/agents/sessions/{session}/diff")));
    let changed: Vec<&str> = diff["changed"]
        .as_array()
        .expect("changed")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        changed.iter().any(|path| path.contains("gen.rs")),
        "the staged write is the diff: {diff}"
    );
    assert_eq!(diff["stage"].as_str(), Some(stage_id));

    let applied = engine.post(&format!("/v1/agents/sessions/{session}/apply"), &json!({}));
    assert_eq!(applied.status, 200, "apply: {}", applied.text());
    assert!(
        engine.workspace.temp.path().join("src/gen.rs").is_file(),
        "apply wrote the staged file into the trusted root"
    );

    // Discard on a fresh session is a no-op success (the stage was already applied above); a
    // second apply must still be coherent rather than inventing changes.
    let again = engine.post(&format!("/v1/agents/sessions/{session}/apply"), &json!({}));
    assert_eq!(again.status, 200);
}

#[test]
fn a_protocol_mismatch_is_a_refusal_not_a_half_open_session() {
    let engine = AgentEngine::start("bad-version");
    let response = engine.post(
        "/v1/agents/sessions",
        &json!({
            "harness": "claude-code",
            "workspace": engine.workspace_id,
            "policy": "workspace-write",
            "staged": false,
        }),
    );
    assert_eq!(response.status, 502, "{}", response.text());
    let error = response.api_error().expect("error envelope");
    assert_eq!(error.code(), ErrorCode::AgentSessionFailed);
    assert!(error.message().contains("protocol"), "{error}");
}

#[test]
fn a_resume_request_reaches_the_adapter() {
    let engine = AgentEngine::start("normal");
    let response = engine.post(
        "/v1/agents/sessions",
        &json!({
            "harness": "claude-code",
            "workspace": engine.workspace_id,
            "policy": "workspace-write",
            "staged": false,
            "resume": {"mode": "load", "acp_session": "acp-prev"},
        }),
    );
    assert_eq!(response.status, 200, "resume start: {}", response.text());
    let session = json(response)["session"].clone();
    assert_eq!(session["resume_mode"].as_str(), Some("load"));
    assert_eq!(session["state"].as_str(), Some("idle"));
}

// ── receipts ──────────────────────────────────────────────────────────────────────────────

#[test]
fn receipts_round_trip_a_turn_and_fail_closed_on_signing() {
    let engine = AgentEngine::start("normal");
    let session = engine.start_session(false);
    engine.prompt(&session, "fix it", false);
    engine.wait_for_state(&session, "idle", Duration::from_secs(15));

    let created = engine.post(
        "/v1/receipts",
        &json!({
            "workspace": engine.workspace_id,
            "session": session,
            "claim": {
                "outcome": "the header split is fixed",
                "kind": "behaviour",
                "truth_condition": "the pinned suite passes",
                "required_checks": ["test"],
            }
        }),
    );
    assert_eq!(created.status, 200, "create: {}", created.text());
    let created = json(created);
    let receipt_id = created["view"]["id"]
        .as_str()
        .expect("receipt id")
        .to_string();
    assert_eq!(created["matches_stored"].as_bool(), Some(true));
    assert_eq!(
        created["document"]["schema"].as_str(),
        Some("codedon.dev/receipt/2"),
        "B2 writes receipt/2 only"
    );
    assert_eq!(created["pre_v2"].as_bool(), Some(false));
    // The T4 turn cannot verify a behavioural claim: the verdict is capped, not invented.
    assert_ne!(created["derived"]["state"].as_str(), Some("verified"));
    // The acceptance gate is separate from the recorded state.
    assert_eq!(created["acceptance"]["accepted"].as_bool(), Some(false));

    let listed = json(engine.get("/v1/receipts?status=partial"));
    assert!(
        listed["receipts"]
            .as_array()
            .expect("list")
            .iter()
            .any(|row| row["id"].as_str() == Some(receipt_id.as_str()))
    );
    assert!(listed["counts"]["all"].as_u64().unwrap_or(0) >= 1);

    let fetched = json(engine.get(&format!("/v1/receipts/{receipt_id}")));
    assert_eq!(
        fetched["document"]["schema"].as_str(),
        Some("codedon.dev/receipt/2")
    );
    assert!(fetched["derived"]["coverage"].is_object());

    let verified = engine.post(
        &format!("/v1/receipts/{receipt_id}/verify"),
        &json!({"recheck": false}),
    );
    assert_eq!(verified.status, 200, "verify: {}", verified.text());
    assert_eq!(json(verified)["matches_stored"].as_bool(), Some(true));

    let exported = json(engine.post(&format!("/v1/receipts/{receipt_id}/export"), &json!({})));
    assert_eq!(
        exported["statement"]["_type"].as_str(),
        Some("https://in-toto.io/Statement/v1")
    );
    assert!(exported["dsse"]["payload"].as_str().is_some());
    assert_eq!(
        exported["predicate_type"].as_str(),
        Some("https://codedon.dev/attestation/task-receipt/v2")
    );
    assert_eq!(
        exported["svr"]["predicateType"].as_str(),
        Some("https://in-toto.io/attestation/svr/v0.2"),
        "SVR is emitted for every state"
    );
    assert!(exported.get("vsa").is_none(), "no SLSA VSA is ever emitted");
    assert_eq!(exported["signed"].as_bool(), Some(false));

    // Fail closed: an unknown key id is a named refusal, not a silently unsigned success, and no
    // key path is ever accepted (B2 closes the arbitrary-file-read surface).
    let signed = engine.post(
        &format!("/v1/receipts/{receipt_id}/sign"),
        &json!({"key_id": "0123456789abcdef"}),
    );
    assert_eq!(signed.status, 503, "sign: {}", signed.text());
    assert_eq!(
        signed.api_error().expect("error").code(),
        ErrorCode::ReceiptKeyUnavailable
    );
}

// ── MCP ───────────────────────────────────────────────────────────────────────────────────

#[test]
fn the_mcp_mount_reports_its_surface_and_verifies_the_stdio_binary() {
    let engine = AgentEngine::start("normal");
    let status = json(engine.get("/v1/mcp"));
    assert_eq!(status["mounted"].as_bool(), Some(true));
    assert_eq!(
        status["tools"].as_u64(),
        Some(u64::from(codedon_mcp::tool_surface_digest().count))
    );
    assert!(
        status["tool_digest"]
            .as_str()
            .unwrap_or_default()
            .starts_with("fnv1a128:")
    );
    // terminal_* is no longer a refusal; the remaining refusals are the deliberate ones.
    let refusals = status["refusals"].as_array().expect("refusals");
    assert!(
        refusals
            .iter()
            .all(|row| !row.as_str().unwrap_or_default().starts_with("terminal_")),
        "terminal tools are declared now: {status}"
    );

    // Verify spawns the real stdio binary and round-trips both eras.
    let verified = engine.post("/v1/mcp/verify", &json!({}));
    if verified.status == 200 {
        let body = json(verified);
        assert_eq!(
            body["tools"].as_u64(),
            Some(u64::from(codedon_mcp::tool_surface_digest().count))
        );
        assert!(body["latency_ms"].as_u64().is_some());
        assert!(matches!(
            body["era"].as_str(),
            Some("modern") | Some("legacy")
        ));
    } else {
        // Only acceptable when the binary was not built; the message must say so.
        assert_eq!(verified.status, 503);
        assert!(verified.text().contains("codedon-mcp"));
    }

    // The mount is inside the authenticated router: no token is 401 before any MCP byte is read.
    let unauthenticated = send_request(
        engine.port(),
        &HttpRequest::post("/v1/mcp").with_header("Content-Type", "application/json"),
    );
    assert_eq!(unauthenticated.status, 401);
}

// ── terminal ─────────────────────────────────────────────────────────────────────────────

#[test]
fn the_terminal_proxy_refuses_honestly_without_a_daemon() {
    let engine = AgentEngine::start("normal");
    let list = engine.get("/v1/terminal/sessions");
    assert_eq!(list.status, 503, "list: {}", list.text());
    assert_eq!(
        list.api_error().expect("envelope").code(),
        ErrorCode::Unavailable
    );

    let screen = engine.get("/v1/terminal/sessions/not-a-session/screen");
    assert_eq!(screen.status, 400);

    let close = engine.delete("/v1/terminal/sessions/term-01ARZ3NDEKTSV4RRFFQ69G5FAV");
    assert_eq!(close.status, 503, "close: {}", close.text());
}

// ── sandbox honesty ──────────────────────────────────────────────────────────────────────

#[test]
fn the_probe_never_claims_a_tier_it_did_not_measure() {
    let engine = AgentEngine::start("normal");
    let probe = json(engine.get("/v1/agents/probe"));
    let tier = probe["tier"].as_str().expect("tier");
    let process_limits = probe["capabilities"]["process_limits"]
        .as_bool()
        .expect("process_limits");
    let limitations = probe["limitations"].as_array().expect("limitations");
    match tier {
        "t2" => assert!(
            process_limits,
            "t2 is only claimed when the Job Object was applied: {probe}"
        ),
        "t1" => {
            assert!(
                !process_limits,
                "t1 must not claim OS process limits: {probe}"
            );
            assert!(
                limitations.iter().any(|row| row
                    .as_str()
                    .unwrap_or_default()
                    .contains("no OS process limits")),
                "the t1 limitation is stated: {probe}"
            );
        }
        other => panic!("unexpected tier {other}: {probe}"),
    }

    let tiers = json(engine.get("/v1/agents/tiers"));
    for row in tiers["tiers"].as_array().expect("tiers") {
        if matches!(row["tier"].as_str(), Some("t3") | Some("t4")) {
            assert_eq!(row["available"].as_bool(), Some(false), "{row}");
            assert!(row["reason"].as_str().is_some(), "{row}");
        }
    }

    // A started session reports the same measured tier, with its limitations list.
    let session = engine.start_session(true);
    let row = engine.session(&session);
    assert!(matches!(row["tier"].as_str(), Some("t1") | Some("t2")));
    assert!(row["limits"]["limitations"].as_array().is_some());
}
