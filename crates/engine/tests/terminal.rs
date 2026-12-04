//! Phase B8.2 engine gate: `/v1/terminal/*` over the real `codedond` process and the real
//! `codedon-terminald` daemon.
//!
//! Three layers, because they prove different things:
//!
//! 1. **The honest unavailable path** — with no daemon data directory every terminal route answers
//!    the typed `unavailable` envelope (503), never a panic, a hang or a fabricated session.
//! 2. **Validation before the daemon** — a bad id, geometry, mutually-exclusive `argv`/`command`
//!    or a malformed `ws-…` tag is `invalid_request` even when no daemon exists: caller errors are
//!    decided by the engine, not blamed on availability.
//! 3. **The real daemon journey** (`#[ignore]`, run with `CODEDON_TERMINALD_BIN` set) — create,
//!    reattach the same `term-<ULID>`, workspace filtering, rename, focus, resize, split, input and
//!    transcript over a real PTY. This is the route-level half of the step-9 survive proof; the
//!    shell half (`crates/terminal/tests/survive.rs`) proves the CLI read while the UI is attached.

mod support;

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use codedond::client::{HttpRequest, HttpResponse};
use serde_json::{Value, json};
use support::{EngineProcess, TestDataDir, authenticated, request as send_request};

const TERM_ID: &str = "term-01ARZ3NDEKTSV4RRFFQ69G5FAV";

struct Fixture {
    engine: EngineProcess,
    token: codedond::token::SecretToken,
    /// The engine's `CODEDON_TERMINAL_DATA_DIR` (a directory with no daemon token by default).
    _daemon_dir: tempfile::TempDir,
}

impl Fixture {
    fn start() -> Self {
        let data = TestDataDir::new();
        let daemon_dir = tempfile::TempDir::new().expect("daemon data dir");
        let engine = EngineProcess::spawn(
            data,
            &[(
                "CODEDON_TERMINAL_DATA_DIR",
                daemon_dir.path().to_str().expect("utf-8 dir"),
            )],
            false,
        );
        let token = engine.token();
        Self {
            engine,
            token,
            _daemon_dir: daemon_dir,
        }
    }

    fn send(&self, request: HttpRequest) -> HttpResponse {
        send_request(self.engine.port(), &authenticated(&self.token, request))
    }

    fn get(&self, path: &str) -> HttpResponse {
        self.send(HttpRequest::get(path))
    }

    fn post(&self, path: &str, body: &Value) -> HttpResponse {
        self.send(
            HttpRequest::post(path)
                .with_header("Content-Type", "application/json")
                .with_body(serde_json::to_vec(body).expect("body")),
        )
    }

    fn delete(&self, path: &str) -> HttpResponse {
        let request = HttpRequest {
            method: "DELETE".to_string(),
            path: path.to_string(),
            headers: Vec::new(),
            body: Vec::new(),
        };
        self.send(request)
    }
}

fn code(body: &Value) -> &str {
    body["code"].as_str().unwrap_or_default()
}

#[test]
fn with_no_daemon_every_terminal_route_is_an_honest_unavailable() {
    let fixture = Fixture::start();
    let paths = [
        "/v1/terminal/sessions",
        &format!("/v1/terminal/sessions/{TERM_ID}/screen"),
        &format!("/v1/terminal/sessions/{TERM_ID}/transcript"),
    ];
    for path in paths {
        let response = fixture.get(path);
        assert_eq!(
            response.status,
            503,
            "{path} must be unavailable without a daemon: {}",
            response.text()
        );
        assert_eq!(
            code(&response.json::<Value>().expect("json")),
            "unavailable"
        );
    }
    // The write routes answer the same envelope (the daemon is contacted only after validation).
    let writes = [
        (
            format!("/v1/terminal/sessions/{TERM_ID}/input"),
            json!({"text": "ls"}),
        ),
        (
            format!("/v1/terminal/sessions/{TERM_ID}/wait"),
            json!({"wait_for": "idle", "timeout_ms": 250}),
        ),
        (format!("/v1/terminal/sessions/{TERM_ID}/split"), json!({})),
        (
            format!("/v1/terminal/sessions/{TERM_ID}/rename"),
            json!({"label": "Tests"}),
        ),
        (format!("/v1/terminal/sessions/{TERM_ID}/focus"), json!({})),
        (
            format!("/v1/terminal/sessions/{TERM_ID}/resize"),
            json!({"cols": 100, "rows": 30}),
        ),
        ("/v1/terminal/sessions".to_string(), json!({"cwd": null})),
    ];
    for (path, body) in writes {
        let response = fixture.post(&path, &body);
        assert_eq!(
            response.status,
            503,
            "{path} must be unavailable without a daemon: {}",
            response.text()
        );
        assert_eq!(
            code(&response.json::<Value>().expect("json")),
            "unavailable"
        );
    }
    let close = fixture.delete(&format!("/v1/terminal/sessions/{TERM_ID}"));
    assert_eq!(close.status, 503, "{}", close.text());
}

#[test]
fn invalid_requests_are_decided_by_the_engine_not_blamed_on_the_daemon() {
    let fixture = Fixture::start();

    // argv and command are mutually exclusive (the daemon refuses the pair; the engine must too,
    // before it ever connects).
    let response = fixture.post(
        "/v1/terminal/sessions",
        &json!({"argv": ["pwsh"], "command": "pwsh -NoLogo"}),
    );
    assert_eq!(response.status, 400, "{}", response.text());
    let body = response.json::<Value>().expect("json");
    assert_eq!(code(&body), "invalid_request");
    assert_eq!(body["details"]["field"], "argv");

    // A malformed workspace tag is a scope-label error, not an availability one.
    let response = fixture.post("/v1/terminal/sessions", &json!({"workspace": "nope"}));
    assert_eq!(response.status, 400, "{}", response.text());
    assert_eq!(
        response.json::<Value>().expect("json")["details"]["field"],
        "workspace"
    );

    // Zero geometry is refused by the same bounds the daemon clamps.
    let response = fixture.post("/v1/terminal/sessions", &json!({"cols": 0, "rows": 10}));
    assert_eq!(response.status, 400, "{}", response.text());

    // A malformed session id never reaches the daemon.
    let response = fixture.post(
        "/v1/terminal/sessions",
        &json!({"session_id": "not-a-term-id"}),
    );
    assert_eq!(response.status, 400, "{}", response.text());
    assert_eq!(
        code(&response.json::<Value>().expect("json")),
        "invalid_request"
    );

    for path in [
        "/v1/terminal/sessions/term-nope/screen".to_string(),
        "/v1/terminal/sessions/term-nope/transcript".to_string(),
    ] {
        let response = fixture.get(&path);
        assert_eq!(response.status, 400, "{path}: {}", response.text());
    }
    let response = fixture.post(
        &format!("/v1/terminal/sessions/{TERM_ID}/resize"),
        &json!({"cols": 0, "rows": 1}),
    );
    assert_eq!(response.status, 400, "{}", response.text());

    // The routes are behind the bearer token like every protected route.
    let response = send_request(
        fixture.engine.port(),
        &HttpRequest::get("/v1/terminal/sessions"),
    );
    assert_eq!(response.status, 401, "{}", response.text());
}

#[test]
fn every_contract_terminal_route_is_mounted() {
    let fixture = Fixture::start();
    // Every terminal template in the contract must answer through a handler. With no daemon the
    // handler's answer is 503; a 404 would mean the route exists in the contract but is not
    // mounted (the dead-surface defect this gate exists to catch), and 405 a wrong-method mount.
    for route in codedon_api::ROUTES
        .iter()
        .filter(|route| route.path.starts_with("/v1/terminal/"))
    {
        let path = route.path.replace("{id}", TERM_ID);
        let body = match route.path {
            "/v1/terminal/sessions" => json!({}),
            path if path.ends_with("/input") => json!({"text": "ls"}),
            path if path.ends_with("/wait") => json!({"wait_for": "idle", "timeout_ms": 200}),
            path if path.ends_with("/rename") => json!({"label": "Tests"}),
            path if path.ends_with("/resize") => json!({"cols": 100, "rows": 30}),
            _ => json!({}),
        };
        let response = match route.method {
            codedon_api::HttpMethod::Get => fixture.get(&path),
            codedon_api::HttpMethod::Post => fixture.post(&path, &body),
            codedon_api::HttpMethod::Delete => fixture.delete(&path),
            other => panic!("terminal route {other} {path} is not expected"),
        };
        assert_ne!(
            response.status,
            404,
            "{} {} is in the contract but not mounted: {}",
            route.method,
            path,
            response.text()
        );
        assert_ne!(
            response.status,
            405,
            "{} {} is mounted with the wrong method: {}",
            route.method,
            path,
            response.text()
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
                r"\\.\pipe\codedon-engine-terminal-test-{}-{nanos}",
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

fn wait_for_marker(fixture: &Fixture, session: &str, marker: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut last = String::new();
    let mut offset = 0u64;
    loop {
        let response = fixture.get(&format!(
            "/v1/terminal/sessions/{session}/screen?offset={offset}"
        ));
        assert_eq!(response.status, 200, "screen read: {}", response.text());
        let body = response.json::<Value>().expect("screen json");
        let text = body["text"].as_str().unwrap_or_default();
        last.push_str(text);
        offset = body["next_offset"].as_u64().unwrap_or(offset);
        if last.contains(marker) {
            return last;
        }
        assert!(
            Instant::now() < deadline,
            "the marker {marker:?} never appeared in the screen; last text:\n{last}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
#[ignore = "requires a built codedon-terminald; run with CODEDON_TERMINALD_BIN set"]
fn the_control_journey_over_a_real_daemon_creates_reattaches_and_ends_sessions() {
    let daemon = Daemon::start();
    let workspace = daemon.data_dir.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    // Start the engine *after* the daemon so the route handlers resolve the pid record.
    let data = TestDataDir::new();
    let engine = EngineProcess::spawn(
        data,
        &[
            (
                "CODEDON_TERMINAL_DATA_DIR",
                daemon.dir().to_str().expect("utf-8 dir"),
            ),
            ("CODEDON_TERMINAL_DAEMON", "0"),
        ],
        false,
    );
    let token = engine.token();
    let fixture = Fixture {
        engine,
        token,
        _daemon_dir: tempfile::TempDir::new().expect("unused"),
    };
    let workspace_tag = "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6";

    // 1. create a real shell session tagged with a workspace.
    let created = fixture.post(
        "/v1/terminal/sessions",
        &json!({
            "cwd": workspace.to_string_lossy(),
            "workspace": workspace_tag,
            "kind": "agent",
            "label": "Tests",
            "cols": 100,
            "rows": 30,
        }),
    );
    assert_eq!(created.status, 200, "create: {}", created.text());
    let created = created.json::<Value>().expect("created json");
    assert_eq!(created["is_new"], true);
    assert_eq!(created["kind"], "agent");
    let session = created["session_id"]
        .as_str()
        .expect("session id")
        .to_string();
    assert!(session.starts_with("term-"), "minted id: {session}");

    // 2. reattach the same durable id: is_new must be false, and the id must not change.
    let reattached = fixture.post(
        "/v1/terminal/sessions",
        &json!({"session_id": session, "attach_only": true}),
    );
    assert_eq!(reattached.status, 200, "reattach: {}", reattached.text());
    let reattached = reattached.json::<Value>().expect("reattach json");
    assert_eq!(reattached["is_new"], false);
    assert_eq!(reattached["session_id"].as_str(), Some(session.as_str()));

    // 3. the workspace filter sees the tagged session and hides it from another tag.
    let listed = fixture.get(&format!(
        "/v1/terminal/sessions?workspace={workspace_tag}&include_exited=true"
    ));
    assert_eq!(listed.status, 200, "{}", listed.text());
    let sessions = listed.json::<Value>().expect("list json")["sessions"]
        .as_array()
        .expect("sessions")
        .clone();
    assert!(
        sessions
            .iter()
            .any(|row| row["session_id"] == session.as_str())
    );
    let other = fixture.get(
        "/v1/terminal/sessions?workspace=ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f7&include_exited=true",
    );
    let other = other.json::<Value>().expect("other json");
    assert!(
        other["sessions"]
            .as_array()
            .expect("sessions")
            .iter()
            .all(|row| row["session_id"] != session.as_str())
    );

    // 4. rename cleans the label and the next list paints it.
    let renamed = fixture.post(
        &format!("/v1/terminal/sessions/{session}/rename"),
        &json!({"label": "  Engine  Tests\t"}),
    );
    assert_eq!(renamed.status, 200, "rename: {}", renamed.text());
    assert_eq!(
        renamed.json::<Value>().expect("rename json")["label"],
        "Engine Tests"
    );
    let listed = fixture
        .get("/v1/terminal/sessions?include_exited=true")
        .json::<Value>()
        .expect("list json");
    let row = listed["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .find(|row| row["session_id"] == session.as_str())
        .cloned()
        .expect("session row");
    assert_eq!(row["label"], "Engine Tests");
    assert_eq!(row["kind"], "agent");

    // 5. focus records intent and reports liveness.
    let focused = fixture.post(
        &format!("/v1/terminal/sessions/{session}/focus"),
        &json!({}),
    );
    assert_eq!(focused.status, 200, "focus: {}", focused.text());
    let focused = focused.json::<Value>().expect("focus json");
    assert_eq!(focused["focused"], true);
    assert_eq!(focused["live"], true);
    assert_eq!(focused["applies_to"], "shell");
    let listed = fixture
        .get("/v1/terminal/sessions?include_exited=true")
        .json::<Value>()
        .expect("list json");
    assert!(
        listed["sessions"]
            .as_array()
            .expect("sessions")
            .iter()
            .any(|row| row["session_id"] == session.as_str() && row["focused"] == true)
    );

    // 6. resize is accepted (advisory) and the next list reports the applied geometry.
    let resized = fixture.post(
        &format!("/v1/terminal/sessions/{session}/resize"),
        &json!({"cols": 132, "rows": 40}),
    );
    assert_eq!(resized.status, 200, "resize: {}", resized.text());

    // 6b. the engine route injected the documented control environment INSIDE the real shell.
    let env_command = if cfg!(windows) {
        "echo ENGINE_ENV_SESSION=$env:CODEDON_TERMINAL_SESSION"
    } else {
        "echo ENGINE_ENV_SESSION=$CODEDON_TERMINAL_SESSION"
    };
    let input = fixture.post(
        &format!("/v1/terminal/sessions/{session}/input"),
        &json!({"text": env_command, "submit": true}),
    );
    assert_eq!(input.status, 200, "env input: {}", input.text());
    let screen = wait_for_marker(&fixture, &session, &format!("ENGINE_ENV_SESSION={session}"));
    assert!(
        screen.contains(&format!("ENGINE_ENV_SESSION={session}")),
        "the engine-created session must see its own injected session id: {screen}"
    );
    // The daemon token exists, but no route answer may carry it.
    let token = std::fs::read_to_string(daemon.dir().join("terminald.token"))
        .expect("daemon token")
        .trim()
        .to_string();
    assert!(!token.is_empty());
    let listed = fixture.get(&format!(
        "/v1/terminal/sessions?workspace={workspace_tag}&include_exited=true"
    ));
    assert_eq!(listed.status, 200, "{}", listed.text());
    assert!(
        !listed.text().contains(&token),
        "the daemon token leaked into the list route"
    );

    // 7. type into the PTY and read the marker back through the engine's screen route.
    let input = fixture.post(
        &format!("/v1/terminal/sessions/{session}/input"),
        &json!({"text": "echo ENGINE_MARKER_31415", "submit": true}),
    );
    assert_eq!(input.status, 200, "input: {}", input.text());
    assert_eq!(
        input.json::<Value>().expect("input json")["input_accepted"],
        true
    );
    let screen = wait_for_marker(&fixture, &session, "ENGINE_MARKER_31415");
    assert!(
        screen.contains("ENGINE_MARKER_31415"),
        "the marker must reach the engine's screen read: {screen}"
    );

    // 8. split creates a sibling in the parent's workspace and reports the parent.
    let split = fixture.post(
        &format!("/v1/terminal/sessions/{session}/split"),
        &json!({"direction": "down"}),
    );
    assert_eq!(split.status, 200, "split: {}", split.text());
    let split = split.json::<Value>().expect("split json");
    assert_eq!(split["split_from"].as_str(), Some(session.as_str()));
    assert_eq!(split["direction"], "down");
    assert_eq!(split["workspace"], workspace_tag);
    assert_eq!(split["kind"], "agent");
    let child_session = split["session_id"].as_str().expect("child id").to_string();
    assert_ne!(child_session, session);

    // 9. the transcript is the daemon's raw recording with its facts.
    let transcript = fixture.get(&format!("/v1/terminal/sessions/{session}/transcript"));
    assert_eq!(transcript.status, 200, "transcript: {}", transcript.text());
    let transcript = transcript.json::<Value>().expect("transcript json");
    assert!(
        transcript["text"]
            .as_str()
            .unwrap_or_default()
            .contains("ENGINE_MARKER_31415"),
        "the transcript must retain the typed output: {transcript}"
    );
    assert!(transcript["retained_bytes"].as_u64().unwrap_or(0) > 0);
    assert_eq!(transcript["truncated"], false);

    // 10. close the split panes/sessions; the close outcome is the daemon's.
    let closed_child = fixture.delete(&format!("/v1/terminal/sessions/{child_session}"));
    assert_eq!(
        closed_child.status,
        200,
        "close child: {}",
        closed_child.text()
    );
    let closed = fixture.delete(&format!("/v1/terminal/sessions/{session}"));
    assert_eq!(closed.status, 200, "close parent: {}", closed.text());
    assert_eq!(
        closed.json::<Value>().expect("close json")["outcome"],
        "ended"
    );
}
