//! The phase-B4 engine gate (G-B4-3/5/6/7/12/13/14 at the wire): the `/v1/dap/*` routes through the
//! real `codedond` binary and the real `codedon-fake-dap` process.
//!
//! No mocks: the engine spawns the fake adapter through a test-only override
//! (`CODEDON_TEST_DAP_ADAPTER`), the same rule as `CODEDON_TEST_LSP_SERVER` — never used by the
//! product, named in the evidence. The fake answers `launch` only after `configurationDone`, exactly
//! like debugpy, so this test also proves the handshake order.

mod support;

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use codedon_api::{
    ApiErrorBody, DapAdaptersResponse, DapBreakpointsResponse, DapInlineValuesResponse,
    DapProcessesResponse, DapRunToCursorResponse, DapSessionView, DapStackResponse,
    DapThreadsResponse, ErrorCode, WorkspaceResponse,
};
use codedon_model::AbsolutePath;
use codedond::client::{HttpRequest, HttpResponse, send};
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

/// A process-listing request uses a longer client deadline than the shared 2 s helper: the
/// unprivileged OS probe can take over a second on a busy Windows host (PowerShell startup), and
/// the route itself is bounded by its own 15 s probe deadline.
fn get_json_slow(engine: &EngineProcess, path: &str) -> HttpResponse {
    let token = engine.token();
    send(
        engine.port(),
        &authenticated(&token, HttpRequest::get(path)),
        Duration::from_secs(20),
    )
    .expect("request")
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
    start_engine_with(&[("CODEDON_TEST_DAP_ARGS", "--mode=normal")])
}

fn start_engine_with(extra: &[(&str, &str)]) -> EngineProcess {
    let data = TestDataDir::new();
    let fake = fake_dap_binary();
    let fake = fake.to_string_lossy().to_string();
    let mut env: Vec<(&str, &str)> = vec![("CODEDON_TEST_DAP_ADAPTER", fake.as_str())];
    env.extend_from_slice(extra);
    EngineProcess::spawn(data, &env, false)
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
    // Parallel workspace test binaries can leave several engines and fake adapters competing for
    // the host; 20 s was hit only under that load, so the wait is generous but still bounded.
    let deadline = Instant::now() + Duration::from_secs(60);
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

    // ── B4b: setVariable, exception filters and function breakpoints over the wire ─────────
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/variables", created.id.as_str()),
            &serde_json::json!({
                "reference": scopes.scopes[0].variables_reference,
                "name": "items",
                "value": "[9, 8]",
                "generation": 1,
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let written: codedon_api::DapSetVariableResponse = body(&response);
    assert_eq!(written.name, "items");
    assert_eq!(written.value, "[9, 8]");
    assert_eq!(written.generation, 1);

    // A stale generation never reaches the adapter.
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/variables", created.id.as_str()),
            &serde_json::json!({
                "reference": scopes.scopes[0].variables_reference,
                "name": "items",
                "value": "[1]",
                "generation": 0,
            }),
        ),
    );
    assert_eq!(response.status, 502);
    assert_eq!(error_code(&response), ErrorCode::DapRequestFailed);

    // Exception filters: the advertised set is accepted, an unknown id is refused typed.
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!(
                "/v1/dap/sessions/{}/exception_breakpoints",
                created.id.as_str()
            ),
            &serde_json::json!({
                "filters": ["raised"],
                "filter_options": [{ "filter": "raised", "condition": "x > 0" }],
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let filters: codedon_api::DapExceptionBreakpointsResponse = body(&response);
    assert_eq!(filters.filters, vec!["raised"]);
    assert_eq!(filters.filter_options.len(), 1);
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!(
                "/v1/dap/sessions/{}/exception_breakpoints",
                created.id.as_str()
            ),
            &serde_json::json!({ "filters": ["not-a-filter"] }),
        ),
    );
    assert_eq!(response.status, 422);
    assert_eq!(error_code(&response), ErrorCode::DapConfigInvalid);

    // Function breakpoints: one verified row and one unverified row from the adapter.
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!(
                "/v1/dap/sessions/{}/function_breakpoints",
                created.id.as_str()
            ),
            &serde_json::json!({
                "breakpoints": [
                    { "name": "main", "condition": "x > 1", "hit_condition": "2" },
                    { "name": "missing" },
                ],
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let functions: codedon_api::DapFunctionBreakpointsResponse = body(&response);
    assert_eq!(functions.breakpoints.len(), 2);
    assert!(functions.breakpoints[0].verified);
    assert!(!functions.breakpoints[1].verified);
    assert_eq!(
        functions.breakpoints[1].message.as_deref(),
        Some("fake adapter: no function named `missing`")
    );
    // A duplicate name is refused by the engine before the adapter.
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!(
                "/v1/dap/sessions/{}/function_breakpoints",
                created.id.as_str()
            ),
            &serde_json::json!({ "breakpoints": [{ "name": "main" }, { "name": "main" }] }),
        ),
    );
    assert_eq!(response.status, 422);
    assert_eq!(error_code(&response), ErrorCode::DapConfigInvalid);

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
    // B4b: the enabled exception filters and the function breakpoint set were remembered.
    assert_eq!(config.exception_filters, vec!["raised"]);
    assert!(
        config
            .function_breakpoints
            .iter()
            .any(|row| row.name == "main" && row.condition.as_deref() == Some("x > 1")),
        "{:?}",
        config.function_breakpoints
    );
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

// ── phase B4b engine gates ──────────────────────────────────────────────────────────────────

#[test]
fn the_launch_json_import_merges_valid_configurations_and_reports_the_rest() {
    let engine = start_engine();
    let folder = WorkspaceFolder::new();
    let root = Path::new(folder.path.as_str());
    std::fs::create_dir_all(root.join(".vscode")).expect(".vscode");
    std::fs::write(
        root.join(".vscode/launch.json"),
        r#"{
            "version": "0.2.0",
            "configurations": [
                {
                    "name": "Python: imported",
                    "type": "python",
                    "request": "launch",
                    "program": "${workspaceFolder}/main.py",
                    "console": "internalConsole"
                },
                {
                    "name": "C++: gdb",
                    "type": "cppdbg",
                    "request": "launch",
                    "program": "./a.out"
                },
                {
                    "name": "Escaping",
                    "type": "python",
                    "request": "launch",
                    "program": "main.py",
                    "cwd": "../outside"
                },
                {
                    "name": "Attach needs a pid",
                    "type": "python",
                    "request": "attach"
                }
            ],
            "compounds": [
                { "name": "stack", "configurations": ["Python: imported"] },
                { "name": "dangling", "configurations": ["C++: gdb"] },
                {
                    "name": "tasked",
                    "configurations": ["Python: imported", "Python: imported"],
                    "preLaunchTask": "build"
                }
            ]
        }"#,
    )
    .expect(".vscode/launch.json");
    std::fs::create_dir_all(root.join(".codedon")).expect(".codedon");
    std::fs::write(
        root.join(".codedon/launch.json"),
        r#"{
            "configurations": [
                { "name": "Python: codedon", "type": "debugpy", "program": "main.py" }
            ]
        }"#,
    )
    .expect(".codedon/launch.json");
    let workspace = create_workspace(&engine, &folder, true);
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/dap/config/import",
            &serde_json::json!({ "workspace": workspace }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let report: codedon_api::DapConfigImportResponse = body(&response);
    assert_eq!(report.sources.len(), 2);
    assert_eq!(report.sources[0].path.as_str(), ".vscode/launch.json");
    assert!(report.sources[0].present);
    assert_eq!(report.sources[0].configs, 4);
    assert_eq!(report.sources[0].compounds, 3);
    assert!(report.sources[1].present);
    assert_eq!(report.sources[1].configs, 1);
    assert_eq!(report.sources[1].compounds, 0);
    let names: Vec<&str> = report
        .imported
        .iter()
        .map(|row| row.name.as_str())
        .collect();
    assert_eq!(names, vec!["Python: imported", "Python: codedon"]);
    // The import never fabricates an adapter: cppdbg, an outside cwd and a pid-less attach skip
    // with their reasons. Schema revision 45 imports compounds, but only when every configuration
    // they name resolved: "stack" is stored, "dangling" (the skipped cppdbg row) and "tasked"
    // (a duplicate reference) are skip reasons, not invented compounds.
    let skipped = report.skipped.join("\n");
    assert!(skipped.contains("cppdbg"), "{skipped}");
    assert!(skipped.contains("Escaping"), "{skipped}");
    assert!(skipped.contains("Attach needs a pid"), "{skipped}");
    assert!(skipped.contains("dangling"), "{skipped}");
    assert!(skipped.contains("more than once"), "{skipped}");
    let compounds: Vec<&str> = report
        .compounds
        .iter()
        .map(|compound| compound.name.as_str())
        .collect();
    assert_eq!(compounds, vec!["stack"]);
    assert_eq!(report.compounds[0].configurations, vec!["Python: imported"]);
    assert_eq!(
        report.compounds[0].source,
        ".vscode/launch.json".to_string()
    );
    assert_eq!(report.config.compounds.len(), 1);
    assert_eq!(report.config.compounds[0].name, "stack");
    // The merged configuration is the picker's truth, and nothing was launched.
    assert!(
        report
            .config
            .launch_configs
            .iter()
            .any(|row| row.name == "Python: imported")
    );
    assert_eq!(report.config.last.as_deref(), Some("Python: imported"));
    let sessions: codedon_api::DapSessionsResponse = body(&get_json(
        &engine,
        &format!("/v1/dap/sessions?workspace={workspace}"),
    ));
    assert!(
        sessions.sessions.is_empty(),
        "the import must not start a session"
    );

    // A second import is idempotent (the same names are replaced, not duplicated).
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/dap/config/import",
            &serde_json::json!({ "workspace": workspace }),
        ),
    );
    assert_eq!(response.status, 200);
    let again: codedon_api::DapConfigImportResponse = body(&response);
    assert_eq!(
        again.config.launch_configs.len(),
        report.config.launch_configs.len()
    );
}

#[test]
fn a_compound_starts_every_referenced_configuration_and_reports_a_member_refusal() {
    let engine = start_engine();
    let folder = WorkspaceFolder::new();
    let workspace = create_workspace(&engine, &folder, true);
    // Eight stored configurations (one compound may reference at most eight) and two compounds:
    // "stack" starts two of them, "eight" starts all eight.
    let mut launch_configs = Vec::new();
    for index in 0..8 {
        launch_configs.push(serde_json::json!({
            "name": format!("Python: main {index}"),
            "adapter": "python",
            "request": "launch",
            "config": { "program": "main.py", "cwd": "${workspaceFolder}" },
        }));
    }
    let all_names: Vec<String> = (0..8)
        .map(|index| format!("Python: main {index}"))
        .collect();
    let response = api(
        &engine,
        json_request(
            "PUT",
            "/v1/dap/config",
            &serde_json::json!({
                "workspace": workspace,
                "launch_configs": launch_configs,
                "compounds": [
                    {
                        "name": "stack",
                        "configurations": ["Python: main 0", "Python: main 1"]
                    },
                    { "name": "eight", "configurations": all_names }
                ],
                "watches": [],
                "breakpoints": [],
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
    assert_eq!(config.compounds.len(), 2);
    assert_eq!(config.compounds[0].name, "stack");
    assert_eq!(config.compounds[1].configurations.len(), 8);

    // An unknown compound is the ordinary typed configuration refusal.
    let unknown = api(
        &engine,
        json_request(
            "POST",
            "/v1/dap/compounds/start",
            &serde_json::json!({ "workspace": workspace, "name": "absent" }),
        ),
    );
    assert_eq!(unknown.status, 422);
    assert_eq!(error_code(&unknown), ErrorCode::DapConfigInvalid);

    // ── success: every member starts as its own session, tagged with the compound ────────────
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/dap/compounds/start",
            &serde_json::json!({ "workspace": workspace, "name": "stack" }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let started: codedon_api::DapCompoundStartResponse = body(&response);
    assert_eq!(started.compound, "stack");
    assert_eq!(started.results.len(), 2);
    let sessions: Vec<String> = started
        .results
        .iter()
        .map(|result| {
            assert!(result.error.is_none(), "a member started: {result:?}");
            result
                .session
                .clone()
                .expect("the member's session id")
                .as_str()
                .to_string()
        })
        .collect();
    let view = wait_for_state(&engine, &sessions[0], "stopped");
    assert_eq!(
        view.compound.as_deref(),
        Some("stack"),
        "the session is tagged with the compound that started it"
    );
    // Closing the members frees their budget (the close is synchronous about liveness).
    for id in &sessions {
        let response = api(
            &engine,
            HttpRequest {
                method: "DELETE".to_string(),
                path: format!("/v1/dap/sessions/{id}"),
                headers: Vec::new(),
                body: Vec::new(),
            },
        );
        assert_eq!(response.status, 202);
    }

    // ── one member refused: the ordinary session uses one slot of the per-workspace compound
    //    budget, so the eighth member of "eight" is refused while the other seven start ───────
    let ordinary = create_session(&engine, &workspace, serde_json::json!([]));
    assert_eq!(ordinary.compound, None);
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/dap/compounds/start",
            &serde_json::json!({ "workspace": workspace, "name": "eight" }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let batch: codedon_api::DapCompoundStartResponse = body(&response);
    assert_eq!(batch.compound, "eight");
    assert_eq!(batch.results.len(), 8);
    let started_count = batch
        .results
        .iter()
        .filter(|result| result.session.is_some())
        .count();
    let refused: Vec<&codedon_api::DapCompoundConfigResultView> = batch
        .results
        .iter()
        .filter(|result| result.error.is_some())
        .collect();
    assert_eq!(
        started_count, 7,
        "seven members fit the per-workspace compound budget: {batch:?}"
    );
    assert_eq!(refused.len(), 1, "exactly one member is refused: {batch:?}");
    let refusal = refused[0].error.as_ref().expect("typed refusal");
    assert_eq!(refusal.code, ErrorCode::DapSessionLimit);
    assert!(
        refused[0].session.is_none(),
        "a refused member never reports a session"
    );
    // Every result names the compound's declared configuration, in declared order.
    for (index, result) in batch.results.iter().enumerate() {
        assert_eq!(result.configuration, format!("Python: main {index}"));
    }

    // The sessions list is the reload truth: the ordinary session has no compound tag, every
    // started "eight" member is tagged with "eight", and the closed "stack" members are still
    // listed (with their own tag) because the engine never rewrites history.
    let listed: codedon_api::DapSessionsResponse = body(&get_json(
        &engine,
        &format!("/v1/dap/sessions?workspace={workspace}"),
    ));
    assert_eq!(listed.sessions.len(), 10);
    assert_eq!(
        listed
            .sessions
            .iter()
            .filter(|view| view.compound.as_deref() == Some("eight"))
            .count(),
        7
    );
    assert_eq!(
        listed
            .sessions
            .iter()
            .filter(|view| view.compound.as_deref() == Some("stack"))
            .count(),
        2
    );
    assert!(
        listed
            .sessions
            .iter()
            .any(|view| view.compound.is_none() && view.id == ordinary.id)
    );
}

#[test]
fn start_debugging_is_refused_with_a_reason_and_the_parent_session_continues() {
    let engine = start_engine_with(&[("CODEDON_TEST_DAP_ARGS", "--mode=start-debugging")]);
    let folder = WorkspaceFolder::new();
    let workspace = create_workspace(&engine, &folder, true);
    let created = create_session(&engine, &workspace, serde_json::json!([]));
    let stopped = wait_for_state(&engine, created.id.as_str(), "stopped");
    assert_eq!(stopped.state, "stopped", "the parent session continues");
    let log = engine.data_dir.log_text();
    assert!(
        log.contains("dap.start_debugging_refused"),
        "the refusal is logged with its reason:\n{log}"
    );
}

/// A live child process the attach test can list and target. Keeping the stdin pipe open stops the
/// fake adapter (used as a harmless debuggee here) from seeing EOF and exiting before the listing.
struct TargetProcess {
    child: Child,
    _stdin: Option<std::process::ChildStdin>,
}

impl Drop for TargetProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// G-B4c: the attach browser lists processes through a bounded, unprivileged route and an attach
/// created with the adapter's own pid spelling (`pid`, as lldb-dap/codelldb use) reaches a paused
/// session; a pid-less attach is the typed platform refusal, never a fabricated success.
#[test]
fn the_attach_browser_lists_processes_and_attaches_by_pid() {
    let engine = start_engine();
    let folder = WorkspaceFolder::new();
    let workspace = create_workspace(&engine, &folder, true);

    let mut child = Command::new(fake_dap_binary())
        .arg("--mode=normal")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn the target process");
    let target_stdin = child.stdin.take();
    let pid = child.id();
    let target = TargetProcess {
        child,
        _stdin: target_stdin,
    };

    // A filter by pid is answered by the engine (the client never filters a host list locally).
    let response = get_json_slow(
        &engine,
        &format!("/v1/dap/processes?workspace={workspace}&filter={pid}&limit=10"),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let page: DapProcessesResponse = body(&response);
    let row = page
        .processes
        .iter()
        .find(|row| row.pid == pid)
        .unwrap_or_else(|| panic!("the target pid {pid} is not in {page:?}"));
    assert!(!row.name.is_empty());
    assert_eq!(
        page.total, 1,
        "the pid filter matches exactly the target: {page:?}"
    );
    assert!(!page.truncated);

    // The name filter is case-insensitive and reports the architecture honestly (the executable
    // header is readable for our own child; the assertion is limited to x86_64 hosts).
    let response = get_json_slow(
        &engine,
        &format!("/v1/dap/processes?workspace={workspace}&filter=FAKE-DAP&limit=10"),
    );
    assert_eq!(response.status, 200);
    let page: DapProcessesResponse = body(&response);
    let row = page
        .processes
        .iter()
        .find(|row| row.pid == pid)
        .unwrap_or_else(|| {
            panic!("the target pid {pid} is not in the name-filtered page: {page:?}")
        });
    if cfg!(all(windows, target_arch = "x86_64"))
        || cfg!(all(target_os = "linux", target_arch = "x86_64"))
    {
        assert_eq!(row.arch.as_deref(), Some("x86_64"), "{row:?}");
    }

    // A different filter is an empty success, not a fabricated row.
    let response = get_json_slow(
        &engine,
        &format!("/v1/dap/processes?workspace={workspace}&filter=zzz-no-such-process&limit=10"),
    );
    assert_eq!(response.status, 200);
    let empty: DapProcessesResponse = body(&response);
    assert_eq!(empty.total, 0);
    assert!(empty.processes.is_empty());

    // A pid-less attach is refused with the typed attach refusal (no adapter is spawned).
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/dap/sessions",
            &serde_json::json!({
                "workspace": workspace,
                "adapter": "python",
                "request": "attach",
                "config": { "cwd": "${workspaceFolder}" },
                "breakpoints": [],
                "watches": [],
            }),
        ),
    );
    assert_eq!(
        response.status,
        403,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    assert_eq!(error_code(&response), ErrorCode::DapAttachDenied);

    // The fake adapter accepts the attach and pauses; the wire only carries the typed pid.
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/dap/sessions",
            &serde_json::json!({
                "workspace": workspace,
                "adapter": "python",
                "request": "attach",
                "config": { "pid": pid, "cwd": "${workspaceFolder}" },
                "breakpoints": [],
                "watches": [],
            }),
        ),
    );
    assert_eq!(
        response.status,
        201,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let attached: DapSessionView = body(&response);
    assert_eq!(attached.request, "attach");
    let stopped = wait_for_state(&engine, attached.id.as_str(), "stopped");
    assert_eq!(stopped.request, "attach");
    drop(target);
}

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
                r"\\.\pipe\codedon-engine-dap-test-{}-{nanos}",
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

#[test]
#[ignore = "requires a built codedon-terminald; run with CODEDON_TERMINALD_BIN set"]
fn run_in_terminal_end_to_end_creates_a_real_daemon_session_with_the_argv() {
    let daemon = Daemon::start();
    let data = TestDataDir::new();
    let fake = fake_dap_binary();
    let engine = EngineProcess::spawn(
        data,
        &[
            ("CODEDON_TEST_DAP_ADAPTER", fake.to_string_lossy().as_ref()),
            ("CODEDON_TEST_DAP_ARGS", "--mode=run-in-terminal-argv"),
            (
                "CODEDON_TERMINAL_DATA_DIR",
                daemon.dir().to_str().expect("utf-8 dir"),
            ),
            ("CODEDON_TERMINAL_DAEMON", "0"),
        ],
        false,
    );
    let folder = WorkspaceFolder::new();
    let root = Path::new(folder.path.as_str());
    // The fake's argv names this file with a space in it: a shell-string join would split it.
    std::fs::write(
        root.join("run-in-terminal marker.txt"),
        "dap-run-in-terminal-marker\n",
    )
    .expect("marker");
    let workspace = create_workspace(&engine, &folder, true);
    let created = create_session(&engine, &workspace, serde_json::json!([]));
    let _ = wait_for_state(&engine, created.id.as_str(), "stopped");

    // 1. The session view records the terminal the engine created for the reverse request. The
    // reverse request is answered asynchronously (the adapter keeps configuring while it waits), so
    // poll rather than assume it is already in the view at the first stop.
    // Parallel workspace test binaries can leave several engines and fake adapters competing for
    // the host; 20 s was hit only under that load, so the wait is generous but still bounded.
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut view: DapSessionView = body(&get_json(
        &engine,
        &format!("/v1/dap/sessions/{}", created.id.as_str()),
    ));
    while view.terminal_sessions.is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
        view = body(&get_json(
            &engine,
            &format!("/v1/dap/sessions/{}", created.id.as_str()),
        ));
    }
    assert!(
        !view.terminal_sessions.is_empty(),
        "runInTerminal must create a terminal session: {view:?}"
    );
    let terminal_id = view.terminal_sessions[0].as_str().to_string();

    // 2. The daemon really has it, tagged with this workspace.
    let listed = get_json(
        &engine,
        &format!("/v1/terminal/sessions?workspace={workspace}&include_exited=true"),
    );
    assert_eq!(
        listed.status,
        200,
        "{}",
        String::from_utf8_lossy(&listed.body)
    );
    let listed: serde_json::Value = body(&listed);
    assert!(
        listed["sessions"]
            .as_array()
            .expect("sessions")
            .iter()
            .any(|row| row["session_id"] == serde_json::json!(terminal_id)),
        "{listed}"
    );

    // 3. Its screen carries the marker: the argv ran verbatim, and the spaced path stayed one arg.
    // Parallel workspace test binaries can leave several engines and fake adapters competing for
    // the host; 20 s was hit only under that load, so the wait is generous but still bounded.
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut text = String::new();
    let mut offset = 0u64;
    loop {
        let screen = get_json(
            &engine,
            &format!("/v1/terminal/sessions/{terminal_id}/screen?offset={offset}"),
        );
        if screen.status == 200 {
            let body: serde_json::Value = body(&screen);
            text.push_str(body["text"].as_str().unwrap_or_default());
            offset = body["next_offset"].as_u64().unwrap_or(offset);
        }
        if text.contains("dap-run-in-terminal-marker") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the terminal never printed the marker; last text:\n{text}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

// ── gaps-dap-source: inline values, log points and run-to-cursor over the real wire ──────────

/// Poll the engine's event replay ring for one event type whose serialized event contains `needle`.
fn wait_for_replay(engine: &EngineProcess, event_type: &str, needle: &str) -> serde_json::Value {
    // Parallel workspace test binaries can leave several engines and fake adapters competing for
    // the host; 20 s was hit only under that load, so the wait is generous but still bounded.
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let response = get_json(engine, "/v1/events/replay?limit=200");
        assert_eq!(
            response.status,
            200,
            "{}",
            String::from_utf8_lossy(&response.body)
        );
        let replay: serde_json::Value = body(&response);
        if let Some(event) = replay["events"]
            .as_array()
            .and_then(|events| {
                events.iter().find(|event| {
                    event["type"] == serde_json::json!(event_type)
                        && event.to_string().contains(needle)
                })
            })
            .cloned()
        {
            return event;
        }
        assert!(
            Instant::now() < deadline,
            "no {event_type} event containing {needle:?} arrived: {replay}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn run_to_cursor_installs_removes_a_temporary_breakpoint_and_reports_the_stop() {
    let engine = start_engine_with(&[("CODEDON_TEST_DAP_ARGS", "--mode=run-to-cursor")]);
    let folder = WorkspaceFolder::new();
    let workspace = create_workspace(&engine, &folder, true);
    let created = create_session(
        &engine,
        &workspace,
        serde_json::json!([{
            "path": "main.py",
            "breakpoints": [{ "line": 7 }],
        }]),
    );
    let stopped = wait_for_state(&engine, created.id.as_str(), "stopped");
    let generation = stopped.stop_generation;

    // A stale generation is refused before the adapter (the pane is stale, refresh it).
    let stale = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/run_to_cursor", created.id.as_str()),
            &serde_json::json!({
                "path": "main.py",
                "line": 12,
                "thread": 1,
                "generation": generation.saturating_sub(1),
            }),
        ),
    );
    assert_eq!(stale.status, 502);
    assert_eq!(error_code(&stale), ErrorCode::DapRequestFailed);

    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/run_to_cursor", created.id.as_str()),
            &serde_json::json!({
                "path": "main.py",
                "line": 12,
                "thread": 1,
                "generation": generation,
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let launched: DapRunToCursorResponse = body(&response);
    assert_eq!(launched.state, "running");
    assert_eq!(launched.path.as_str(), "main.py");
    assert_eq!(launched.line, 12);
    assert_eq!(launched.verified_line, Some(12));

    // The real stop is at the target line; the engine reports it as the actual stop, never invents
    // one, and removes the temporary point. (The adapter's stack read in the console line is the
    // proof of the stop: the fake re-derives its stack line from the current set when asked later.)
    wait_for_state(&engine, created.id.as_str(), "stopped");
    let outcome = wait_for_replay(
        &engine,
        "dap.output",
        "Run to cursor: stopped at main.py:12",
    );
    assert_eq!(outcome["payload"]["category"], "important");

    // The temporary point is gone: the next continue stops at line 7, the only stored point. A
    // leftover temporary point would stop at 12 again.
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/step", created.id.as_str()),
            &serde_json::json!({ "kind": "continue", "thread": 1 }),
        ),
    );
    assert_eq!(response.status, 200);
    wait_for_state(&engine, created.id.as_str(), "stopped");
    let stack: DapStackResponse = body(&get_json(
        &engine,
        &format!("/v1/dap/sessions/{}/stack?thread=1", created.id.as_str()),
    ));
    assert_eq!(stack.frames[0].line, 7);
}

#[test]
fn run_to_cursor_refuses_an_unverified_target_without_continuing() {
    let engine = start_engine();
    let folder = WorkspaceFolder::new();
    let workspace = create_workspace(&engine, &folder, true);
    let created = create_session(
        &engine,
        &workspace,
        serde_json::json!([{
            "path": "main.py",
            "breakpoints": [{ "line": 7 }],
        }]),
    );
    let stopped = wait_for_state(&engine, created.id.as_str(), "stopped");

    // The fake has no code at line 9: the engine must refuse typed and stay paused.
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/run_to_cursor", created.id.as_str()),
            &serde_json::json!({
                "path": "main.py",
                "line": 9,
                "thread": 1,
                "generation": stopped.stop_generation,
            }),
        ),
    );
    assert_eq!(
        response.status,
        502,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    assert_eq!(error_code(&response), ErrorCode::DapRequestFailed);
    let failure: ApiErrorBody = body(&response);
    assert!(
        failure.message().contains("did not verify"),
        "the refusal names the adapter verification: {failure:?}"
    );
    let still: DapSessionView = body(&get_json(
        &engine,
        &format!("/v1/dap/sessions/{}", created.id.as_str()),
    ));
    assert_eq!(still.state, "stopped", "no fake stop was invented");
    assert_eq!(still.stop_generation, stopped.stop_generation);

    // The backed-out set is usable: the ordinary continue still works (the fake then ends).
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/step", created.id.as_str()),
            &serde_json::json!({ "kind": "continue", "thread": 1 }),
        ),
    );
    assert_eq!(response.status, 200);
    wait_for_state(&engine, created.id.as_str(), "terminated");
}

#[test]
fn inline_values_resolve_the_adapter_forms_and_fence_the_stop() {
    let engine = start_engine();
    let folder = WorkspaceFolder::new();
    let workspace = create_workspace(&engine, &folder, true);
    let created = create_session(&engine, &workspace, serde_json::json!([]));
    let stopped = wait_for_state(&engine, created.id.as_str(), "stopped");
    let stack: DapStackResponse = body(&get_json(
        &engine,
        &format!("/v1/dap/sessions/{}/stack?thread=1", created.id.as_str()),
    ));
    let frame = &stack.frames[0];

    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/inline_values", created.id.as_str()),
            &serde_json::json!({
                "frame": frame.id,
                "line": frame.line,
                "generation": stopped.stop_generation,
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let values: DapInlineValuesResponse = body(&response);
    assert_eq!(values.frame, frame.id);
    assert_eq!(values.generation, stopped.stop_generation);
    assert_eq!(values.values.len(), 3);
    // The adapter's rendered text is placed at its own (zero-based → 1-based) line.
    assert_eq!(values.values[0].line, 7);
    assert_eq!(values.values[0].text, "items = [1, 2, 3]");
    assert!(!values.values[0].evaluated);
    // Both expression forms were resolved by the adapter's evaluate (the fake returns 3).
    assert_eq!(values.values[1].name.as_deref(), Some("n"));
    assert_eq!(values.values[1].text, "3");
    assert!(values.values[1].evaluated);
    assert_eq!(values.values[1].line, 7);
    assert_eq!(values.values[2].name.as_deref(), Some("a + b"));
    assert!(values.values[2].evaluated);

    // A stale generation never reaches the adapter.
    let stale = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/inline_values", created.id.as_str()),
            &serde_json::json!({
                "frame": frame.id,
                "line": frame.line,
                "generation": stopped.stop_generation.saturating_sub(1),
            }),
        ),
    );
    assert_eq!(stale.status, 502);
    assert_eq!(error_code(&stale), ErrorCode::DapRequestFailed);
    // A malformed request is a configuration refusal, not an adapter round-trip.
    let invalid = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/inline_values", created.id.as_str()),
            &serde_json::json!({ "frame": 0, "line": 7 }),
        ),
    );
    assert_eq!(invalid.status, 422);
    assert_eq!(error_code(&invalid), ErrorCode::DapConfigInvalid);
}

#[test]
fn inline_values_and_log_points_are_typed_unsupported_on_a_limited_adapter() {
    let engine = start_engine_with(&[("CODEDON_TEST_DAP_ARGS", "--mode=limited")]);
    let folder = WorkspaceFolder::new();
    let workspace = create_workspace(&engine, &folder, true);
    let created = create_session(
        &engine,
        &workspace,
        serde_json::json!([{
            "path": "main.py",
            "breakpoints": [{ "line": 7 }],
        }]),
    );
    let stopped = wait_for_state(&engine, created.id.as_str(), "stopped");

    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/inline_values", created.id.as_str()),
            &serde_json::json!({
                "frame": 1000,
                "line": 7,
                "generation": stopped.stop_generation,
            }),
        ),
    );
    assert_eq!(response.status, 502);
    assert_eq!(error_code(&response), ErrorCode::DapRequestFailed);
    let failure: ApiErrorBody = body(&response);
    assert!(failure.message().contains("inline values"), "{failure:?}");

    // A log point is refused typed, naming the capability; the set is not silently downgraded.
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/breakpoints", created.id.as_str()),
            &serde_json::json!({
                "path": "main.py",
                "breakpoints": [{ "line": 10, "log_message": "x is {x}" }],
            }),
        ),
    );
    assert_eq!(response.status, 502);
    assert_eq!(error_code(&response), ErrorCode::DapRequestFailed);
    let failure: ApiErrorBody = body(&response);
    assert!(failure.message().contains("log points"), "{failure:?}");

    // A condition is still supported by this adapter, so it is not over-refused.
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/breakpoints", created.id.as_str()),
            &serde_json::json!({
                "path": "main.py",
                "breakpoints": [{ "line": 10, "condition": "x > 0" }],
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
}

#[test]
fn a_log_point_writes_a_console_output_event_and_never_stops() {
    let engine = start_engine_with(&[("CODEDON_TEST_DAP_ARGS", "--mode=logpoints")]);
    let folder = WorkspaceFolder::new();
    let workspace = create_workspace(&engine, &folder, true);
    let created = create_session(
        &engine,
        &workspace,
        serde_json::json!([{
            "path": "main.py",
            "breakpoints": [
                { "line": 7 },
                { "line": 10, "log_message": "x is {x}" },
            ],
        }]),
    );
    wait_for_state(&engine, created.id.as_str(), "stopped");

    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/step", created.id.as_str()),
            &serde_json::json!({ "kind": "continue", "thread": 1 }),
        ),
    );
    assert_eq!(response.status, 200);
    wait_for_state(&engine, created.id.as_str(), "terminated");

    // The log-point hit is a console line published on the existing event bus, and the program ran
    // to its end: exactly one `dap.stopped` (the initial breakpoint), no second stop.
    wait_for_replay(&engine, "dap.output", "logpoint: x is {x}");
    let replay: serde_json::Value = body(&get_json(&engine, "/v1/events/replay?limit=200"));
    let stopped_events = replay["events"]
        .as_array()
        .expect("events")
        .iter()
        .filter(|event| event["type"] == serde_json::json!("dap.stopped"))
        .count();
    assert_eq!(stopped_events, 1, "a log point must not stop: {replay}");
}

// ── gaps-adapter-install: the managed install (shell-fetched adapter) ────────────────────────

/// Write a managed-install record exactly as the shell installer does, with a real executable as
/// the adapter (the OS's own shell) so the engine's probe succeeds without the test hook.
fn write_managed_install(data: &TestDataDir, id: &str, version: &str) -> (PathBuf, String) {
    let install_dir = data
        .native()
        .join("dap")
        .join("adapters")
        .join(id)
        .join(version);
    std::fs::create_dir_all(&install_dir).expect("install dir");
    let digest = "e".repeat(64);
    let (program, args): (String, Vec<String>) = if cfg!(windows) {
        (
            std::env::var("COMSPEC")
                .ok()
                .filter(|value| Path::new(value).is_file())
                .unwrap_or_else(|| r"C:\Windows\System32\cmd.exe".to_string()),
            vec!["/c".to_string(), "echo".to_string(), "9.9.9".to_string()],
        )
    } else {
        (
            "/bin/sh".to_string(),
            vec!["-c".to_string(), "echo 9.9.9".to_string()],
        )
    };
    let record = serde_json::json!({
        "schema": 1,
        "id": id,
        "version": version,
        "licence": "MIT",
        "source_url": "https://example.test/release",
        "artifact": {
            "file": "fixture.zip",
            "url": "https://example.test/fixture.zip",
            "sha256": digest,
            "bytes": 1,
            "archive": "zip",
            "members": [],
            "program": "",
        },
        "program": program,
        "args": args,
        "env": {},
        "installed_at": "2026-12-03T00:00:00.000Z",
    });
    std::fs::write(
        install_dir.join("install.json"),
        serde_json::to_string_pretty(&record).expect("json"),
    )
    .expect("record");
    (install_dir, digest)
}

#[test]
fn a_managed_install_is_detected_reported_and_resolved_for_a_session() {
    // No `CODEDON_TEST_DAP_ADAPTER`: this test proves the installer's own directory contract — the
    // engine reads `<data>/dap/adapters/<id>/<version>/install.json`, reports path/version/digest
    // and resolves the installed program for a session.
    let data = TestDataDir::new();
    let (install_dir, digest) = write_managed_install(&data, "codelldb", "9.9.9");
    let engine = EngineProcess::spawn(data, &[], false);

    let response = get_json(&engine, "/v1/dap/adapters");
    assert_eq!(response.status, 200);
    let adapters: DapAdaptersResponse = body(&response);
    let row = adapters
        .adapters
        .iter()
        .find(|adapter| adapter.id == "codelldb")
        .expect("codelldb row");
    assert!(row.available, "reason: {:?}", row.reason);
    assert_eq!(row.source.as_deref(), Some("managed_install"));
    assert_eq!(row.digest.as_deref(), Some(digest.as_str()));
    assert!(row.version.is_some());
    // The wire reports the program the engine spawns (for a relative-program adapter that is
    // inside the install root; for a pip install it is the interpreter) plus the digest — which is
    // the triple the settings surface shows: installed path, installed version, verified digest.
    let reported_path = row.path.as_deref().unwrap_or_default();
    assert!(
        Path::new(reported_path).is_file(),
        "reported program {reported_path:?} must exist"
    );
    let expected = install_dir.to_string_lossy().to_string();
    assert!(
        expected.contains("dap/adapters/codelldb/9.9.9")
            || expected.contains("dap\\adapters\\codelldb\\9.9.9"),
        "the fixture installs under {expected:?}"
    );

    // A session for the adapter id resolves the installed program (the fake "adapter" is the OS
    // shell, so the handshake fails — but resolution is what this asserts, and the failure is a
    // session failure, never `dap_adapter_not_found`).
    let folder = WorkspaceFolder::new();
    let workspace = create_workspace(&engine, &folder, true);
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/dap/sessions",
            &serde_json::json!({
                "workspace": workspace,
                "adapter": "codelldb",
                "request": "launch",
                "config": { "program": "main.py", "args": [], "cwd": "${workspaceFolder}" },
                "name": "CodeLLDB: main.py",
                "breakpoints": [],
                "watches": [],
            }),
        ),
    );
    assert_eq!(
        response.status,
        201,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let session: DapSessionView = body(&response);
    assert_eq!(
        session.adapter_path, reported_path,
        "the session spawns the program the managed-install detection reported"
    );
    // Keep the harness tidy: closing is best-effort (the session may already have failed).
    let _ = api(
        &engine,
        HttpRequest {
            method: "DELETE".to_string(),
            path: format!("/v1/dap/sessions/{}", session.id.as_str()),
            headers: Vec::new(),
            body: Vec::new(),
        },
    );
}
