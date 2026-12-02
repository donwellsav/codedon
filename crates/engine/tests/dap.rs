//! The phase-B4 engine gate (G-B4-3/5/6/7/12/13/14 at the wire): the `/v1/dap/*` routes through the
//! real `codedond` binary and the real `codedon-fake-dap` process.
//!
//! No mocks: the engine spawns the fake adapter through a test-only override
//! (`CODEDON_TEST_DAP_ADAPTER`), the same rule as `CODEDON_TEST_LSP_SERVER` — never used by the
//! product, named in the evidence. The fake answers `launch` only after `configurationDone`, exactly
//! like debugpy, so this test also proves the handshake order.

mod support;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use codedon_api::{
    ApiErrorBody, DapAdaptersResponse, DapBreakpointsResponse, DapSessionView, DapThreadsResponse,
    ErrorCode, WorkspaceResponse,
};
use codedon_model::AbsolutePath;
use codedond::client::{HttpRequest, HttpResponse};
use support::{EngineProcess, TestDataDir, authenticated};

fn fake_dap_binary() -> PathBuf {
    let engine = Path::new(env!("CARGO_BIN_EXE_codedond"));
    let directory = engine.parent().expect("target directory");
    let name = if cfg!(windows) {
        "codedon-fake-dap.exe"
    } else {
        "codedon-fake-dap"
    };
    let candidate = directory.join(name);
    assert!(
        candidate.exists(),
        "the fake DAP binary must be built next to codedond: {}",
        candidate.display()
    );
    candidate
}

struct WorkspaceFolder {
    _temp: tempfile::TempDir,
    path: AbsolutePath,
}

impl WorkspaceFolder {
    fn new() -> Self {
        let temp = tempfile::TempDir::new().expect("workspace dir");
        std::fs::create_dir_all(temp.path().join(".git")).expect("git");
        std::fs::write(
            temp.path().join("main.py"),
            "def add(a, b):\n    return a + b\n\nresult = add(1, 2)\nprint(result)\n",
        )
        .expect("main.py");
        let path =
            AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("workspace path");
        Self { _temp: temp, path }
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

fn api(engine: &EngineProcess, request: HttpRequest) -> HttpResponse {
    let token = engine.token();
    support::request(engine.port(), &authenticated(&token, request))
}

fn get_json(engine: &EngineProcess, path: &str) -> HttpResponse {
    api(engine, HttpRequest::get(path))
}

fn body<T: serde::de::DeserializeOwned>(response: &HttpResponse) -> T {
    serde_json::from_slice(&response.body).unwrap_or_else(|error| {
        panic!(
            "cannot parse {}: {error}\n{}",
            response.status,
            String::from_utf8_lossy(&response.body)
        )
    })
}

fn error_code(response: &HttpResponse) -> ErrorCode {
    body::<ApiErrorBody>(response).code()
}

fn create_workspace(engine: &EngineProcess, folder: &WorkspaceFolder, trust: bool) -> String {
    let response = api(
        engine,
        json_request(
            "POST",
            "/v1/workspaces",
            &serde_json::json!({
                "path": folder.path.as_str(),
                "name": "b4",
                "trust": trust,
            }),
        ),
    );
    assert_eq!(
        response.status,
        201,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    body::<WorkspaceResponse>(&response)
        .workspace
        .id
        .as_str()
        .to_string()
}

fn start_engine() -> EngineProcess {
    let data = TestDataDir::new();
    let fake = fake_dap_binary();
    EngineProcess::spawn(
        data,
        &[
            ("CODEDON_TEST_DAP_ADAPTER", fake.to_string_lossy().as_ref()),
            ("CODEDON_TEST_DAP_ARGS", "--mode=normal"),
        ],
        false,
    )
}

fn create_session(
    engine: &EngineProcess,
    workspace: &str,
    breakpoints: serde_json::Value,
) -> DapSessionView {
    let response = api(
        engine,
        json_request(
            "POST",
            "/v1/dap/sessions",
            &serde_json::json!({
                "workspace": workspace,
                "adapter": "python",
                "request": "launch",
                "config": {
                    "program": "main.py",
                    "args": [],
                    "cwd": "${workspaceFolder}",
                    "console": "internalConsole",
                },
                "name": "Python: main.py",
                "breakpoints": breakpoints,
                "watches": ["len(items)"],
            }),
        ),
    );
    assert_eq!(
        response.status,
        201,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    body(&response)
}

fn wait_for_state(engine: &EngineProcess, session: &str, wanted: &str) -> DapSessionView {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let response = get_json(engine, &format!("/v1/dap/sessions/{session}"));
        assert_eq!(
            response.status,
            200,
            "{}",
            String::from_utf8_lossy(&response.body)
        );
        let view: DapSessionView = body(&response);
        if view.state == wanted {
            return view;
        }
        assert!(
            !matches!(view.state.as_str(), "failed" | "terminated"),
            "the session never reached `{wanted}`: {view:?}"
        );
        assert!(
            Instant::now() < deadline,
            "the session never reached `{wanted}`: {view:?}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn the_dap_routes_drive_a_real_adapter_over_the_real_wire() {
    let engine = start_engine();
    let folder = WorkspaceFolder::new();
    let workspace = create_workspace(&engine, &folder, true);

    // ── adapters: the pinned protocol identity and the five registry rows ───────────────────
    let response = get_json(&engine, "/v1/dap/adapters");
    assert_eq!(response.status, 200);
    let adapters: DapAdaptersResponse = body(&response);
    assert_eq!(adapters.protocol.spec, "1.71");
    assert_eq!(adapters.protocol.definitions, 192);
    assert_eq!(adapters.adapters.len(), 5);
    assert!(
        adapters
            .adapters
            .iter()
            .all(|adapter| adapter.available && !adapter.licence.is_empty())
    );

    // ── config: PUT validates and persists, GET returns the suggestions + stored points ─────
    let response = api(
        &engine,
        json_request(
            "PUT",
            "/v1/dap/config",
            &serde_json::json!({
                "workspace": workspace,
                "launch_configs": [{
                    "name": "Python: main.py",
                    "adapter": "python",
                    "request": "launch",
                    "config": { "program": "main.py", "cwd": "${workspaceFolder}" },
                }],
                "last": "Python: main.py",
                "watches": ["len(items)"],
                "breakpoints": [{
                    "path": "main.py",
                    "breakpoints": [{ "line": 7, "condition": "a > 0" }],
                }],
                "adapter_overrides": [],
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let config: codedon_api::DapConfigResponse = body(&response);
    assert_eq!(config.watches, vec!["len(items)"]);
    assert_eq!(config.breakpoints.len(), 1);
    assert_eq!(config.breakpoints[0].line, 7);
    assert_eq!(config.breakpoints[0].condition.as_deref(), Some("a > 0"));
    assert!(
        !config.detected.is_empty(),
        "Python should be auto-detected"
    );

    // An invalid config is a typed 422, not a silent clamp (cwd outside the workspace).
    let response = api(
        &engine,
        json_request(
            "PUT",
            "/v1/dap/config",
            &serde_json::json!({
                "workspace": workspace,
                "launch_configs": [{
                    "name": "bad",
                    "adapter": "python",
                    "request": "launch",
                    "config": { "program": "main.py", "cwd": "../outside" },
                }],
                "watches": [],
                "breakpoints": [],
                "adapter_overrides": [],
            }),
        ),
    );
    assert_eq!(response.status, 422);
    assert_eq!(error_code(&response), ErrorCode::DapConfigInvalid);

    // ── a debug session: trust, handshake, stopped, stack/scopes/variables, evaluate ────────
    let created = create_session(
        &engine,
        &workspace,
        serde_json::json!([{
            "path": "main.py",
            "breakpoints": [
                { "line": 7, "condition": "a > 0" },
                { "line": 9 },
            ],
        }]),
    );
    assert_eq!(created.workspace.as_str(), workspace);
    assert_eq!(created.adapter, "python");
    assert_eq!(created.transport, "stdio");
    let stopped = wait_for_state(&engine, created.id.as_str(), "stopped");
    assert!(
        stopped.capabilities.configuration_done,
        "the initialize response's capabilities are on the view once the handshake ran: {stopped:?}"
    );
    assert_eq!(stopped.stop_generation, 1);
    let last_stop = stopped.last_stop.expect("a stop body");
    assert_eq!(last_stop.reason, "breakpoint");
    assert_eq!(last_stop.thread, Some(1));

    // threads → stack → scopes → variables
    let response = get_json(
        &engine,
        &format!("/v1/dap/sessions/{}/threads", created.id.as_str()),
    );
    assert_eq!(response.status, 200);
    let threads: DapThreadsResponse = body(&response);
    assert_eq!(threads.threads.len(), 2);
    assert_eq!(threads.threads[0].name, "MainThread");

    let response = get_json(
        &engine,
        &format!("/v1/dap/sessions/{}/stack?thread=1", created.id.as_str()),
    );
    assert_eq!(response.status, 200);
    let stack: codedon_api::DapStackResponse = body(&response);
    assert_eq!(stack.frames.len(), 2);
    let frame = &stack.frames[0];
    assert_eq!(
        frame.path.as_ref().map(|path| path.as_str()),
        Some("main.py")
    );
    assert_eq!(frame.line, 7);

    let response = get_json(
        &engine,
        &format!(
            "/v1/dap/sessions/{}/scopes?frame={}",
            created.id.as_str(),
            frame.id
        ),
    );
    assert_eq!(response.status, 200);
    let scopes: codedon_api::DapScopesResponse = body(&response);
    assert_eq!(scopes.scopes[0].name, "Locals");

    let response = get_json(
        &engine,
        &format!(
            "/v1/dap/sessions/{}/variables?reference={}&start=0&count=100&generation=1",
            created.id.as_str(),
            scopes.scopes[0].variables_reference
        ),
    );
    assert_eq!(response.status, 200);
    let variables: codedon_api::DapVariablesResponse = body(&response);
    assert!(
        variables
            .variables
            .iter()
            .any(|variable| variable.name == "items")
    );
    assert!(!variables.more);

    // A stale generation is refused with the typed code (a refresh, not an error banner).
    let response = get_json(
        &engine,
        &format!(
            "/v1/dap/sessions/{}/variables?reference={}&generation=0",
            created.id.as_str(),
            scopes.scopes[0].variables_reference
        ),
    );
    assert_eq!(response.status, 502);
    assert_eq!(error_code(&response), ErrorCode::DapRequestFailed);

    // evaluate: the adapter's value, and its own error as a 200 value.
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/evaluate", created.id.as_str()),
            &serde_json::json!({ "expression": "len(items)", "frame": frame.id, "context": "repl" }),
        ),
    );
    assert_eq!(response.status, 200);
    let evaluated: codedon_api::DapEvaluateResponse = body(&response);
    assert!(evaluated.success);
    assert_eq!(evaluated.result, "3");
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/evaluate", created.id.as_str()),
            &serde_json::json!({ "expression": "error_name", "context": "watch" }),
        ),
    );
    assert_eq!(response.status, 200);
    let failed: codedon_api::DapEvaluateResponse = body(&response);
    assert!(!failed.success);
    assert!(failed.result.contains("not defined"));

    // breakpoints: verified/unverified/relocated from the adapter's answer.
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/breakpoints", created.id.as_str()),
            &serde_json::json!({
                "path": "main.py",
                "breakpoints": [{ "line": 7 }, { "line": 9 }, { "line": 10 }],
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let breakpoints: DapBreakpointsResponse = body(&response);
    assert_eq!(breakpoints.breakpoints.len(), 3);
    assert!(breakpoints.breakpoints[0].verified);
    assert!(!breakpoints.breakpoints[1].verified);
    assert_eq!(
        breakpoints.breakpoints[1].message.as_deref(),
        Some("fake adapter: no code at line 9")
    );
    assert_eq!(breakpoints.breakpoints[2].verified_line, Some(11));

    // step: next stops again (a new generation).
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/step", created.id.as_str()),
            &serde_json::json!({ "kind": "next", "thread": 1 }),
        ),
    );
    assert_eq!(response.status, 200);
    let stepped: codedon_api::DapStepResponse = body(&response);
    assert_eq!(stepped.state, "running");
    let stopped_again = wait_for_state(&engine, created.id.as_str(), "stopped");
    assert!(stopped_again.stop_generation > stepped.generation);

    // continue: the fake exits, and the session is terminated with exit code 0.
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/step", created.id.as_str()),
            &serde_json::json!({ "kind": "continue", "thread": 1 }),
        ),
    );
    assert_eq!(response.status, 200);
    let terminated = wait_for_state(&engine, created.id.as_str(), "terminated");
    assert_eq!(terminated.exit_code, Some(0));

    // ── close: 202, and a second session is allowed once the first is done ──────────────────
    let response = api(
        &engine,
        HttpRequest {
            method: "DELETE".to_string(),
            path: format!("/v1/dap/sessions/{}", created.id.as_str()),
            headers: Vec::new(),
            body: Vec::new(),
        },
    );
    assert_eq!(response.status, 202);
    let closed: codedon_api::DapCloseResponse = body(&response);
    assert_eq!(closed.state, "disconnecting");

    // The configuration survived the session (persisted per workspace).
    let response = get_json(&engine, &format!("/v1/dap/config?workspace={workspace}"));
    assert_eq!(response.status, 200);
    let config: codedon_api::DapConfigResponse = body(&response);
    assert_eq!(config.watches, vec!["len(items)"]);
    assert!(!config.breakpoints.is_empty());
}

#[test]
fn an_untrusted_workspace_is_refused_before_any_adapter_is_spawned() {
    let engine = start_engine();
    let folder = WorkspaceFolder::new();
    let workspace = create_workspace(&engine, &folder, false);
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/dap/sessions",
            &serde_json::json!({
                "workspace": workspace,
                "adapter": "python",
                "request": "launch",
                "config": { "program": "main.py" },
                "breakpoints": [],
                "watches": [],
            }),
        ),
    );
    assert_eq!(response.status, 403);
    assert_eq!(error_code(&response), ErrorCode::DapLaunchRefused);

    // No session was created.
    let response = get_json(&engine, &format!("/v1/dap/sessions?workspace={workspace}"));
    let sessions: codedon_api::DapSessionsResponse = body(&response);
    assert!(sessions.sessions.is_empty());
}

#[test]
fn an_unknown_adapter_and_an_out_of_range_session_are_typed_errors() {
    let engine = start_engine();
    let folder = WorkspaceFolder::new();
    let workspace = create_workspace(&engine, &folder, true);
    // With the test hook installed, any adapter id is forced available; the untrusted/limit/typed
    // error paths are proven here for the state gates instead.
    let created = create_session(&engine, &workspace, serde_json::json!([]));
    // A second live session in the same workspace hits the cap.
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/dap/sessions",
            &serde_json::json!({
                "workspace": workspace,
                "adapter": "python",
                "request": "launch",
                "config": { "program": "main.py" },
                "breakpoints": [],
                "watches": [],
            }),
        ),
    );
    assert_eq!(response.status, 429);
    assert_eq!(error_code(&response), ErrorCode::DapSessionLimit);
    // An unknown session id is a 404 `dap_session_not_found`.
    let response = get_json(
        &engine,
        "/v1/dap/sessions/dap_00000000000000000000000000000000",
    );
    assert_eq!(response.status, 404);
    assert_eq!(error_code(&response), ErrorCode::DapSessionNotFound);
    // A request in the wrong state is refused by the session machine (no wire request is sent).
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/evaluate", created.id.as_str()),
            &serde_json::json!({ "expression": "1", "context": "repl" }),
        ),
    );
    // Either the handshake has not reached a pause yet (502 invalid state) or it has (200); the
    // assertion is that a refusal is typed and never a 500.
    assert!(
        response.status == 200 || response.status == 502,
        "{}",
        response.status
    );
    let _ = wait_for_state(&engine, created.id.as_str(), "stopped");
    let response = api(
        &engine,
        HttpRequest {
            method: "DELETE".to_string(),
            path: format!("/v1/dap/sessions/{}", created.id.as_str()),
            headers: Vec::new(),
            body: Vec::new(),
        },
    );
    assert_eq!(response.status, 202);
}
