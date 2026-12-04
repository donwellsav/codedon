//! Opt-in **real-adapter** engine gate (`docs/gaps-real-dap.md`).
//!
//! The rest of the DAP gate is the deterministic fake adapter (`tests/dap.rs`, `crates/dap`'s fake
//! matrix). This file drives the **real** debug adapters that the digest-pinned installer fetched on
//! purpose, through the real `codedond` binary and the real `/v1/dap/*` routes:
//!
//! ```text
//! # 1. install once through the real installer (network, ~60 MB):
//! $env:CODEDON_TEST_DAP_INSTALL_ROOT = "$env:LOCALAPPDATA\codedon-real-dap\data\dap\adapters"
//! cargo test --test dap_install_real --features custom-protocol -- --ignored --nocapture
//!
//! # 2. run this gate (needs the same env var; real adapters under it):
//! cargo test -p codedond --test dap_real -- --ignored --nocapture --test-threads=1
//! ```
//!
//! Each test copies the adapters it needs from `CODEDON_TEST_DAP_INSTALL_ROOT` into the throw-away
//! engine data directory (`<data>/dap/adapters/<id>/<version>`), so the **managed-install detection
//! path** is what launches them. Without the env var every test prints a SKIP and returns; with it,
//! an adapter that cannot complete the journey is a failure.
//!
//! The Rust fixture is compiled with the `cargo` on the test process's PATH (the window is created by
//! the test itself); the Python fixture is a plain script. No fixture is committed.

mod support;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use codedon_api::{
    DapAdaptersResponse, DapBreakpointsResponse, DapConfigResponse, DapEvaluateResponse,
    DapRunToCursorResponse, DapScopesResponse, DapSessionView, DapStackResponse,
    DapThreadsResponse, DapVariablesResponse, WorkspaceResponse,
};
use codedon_model::AbsolutePath;
use codedond::client::{HttpRequest, HttpResponse};
use support::{EngineProcess, TestDataDir, authenticated};

/// The repo-relative pinned digests the installer verified (docs/gaps-adapter-install.md §2).
const INSTALLED_DIGESTS: &[(&str, &str)] = &[
    (
        "python",
        "a9e9d3550e15ca479c59333e90845029190531f0cacfedab3b815a57bd913947",
    ),
    (
        "codelldb",
        "a916e509308dac817732f63ca604a8b93ed29cd16f38a2fa9f0b64ed58e8f51a",
    ),
    (
        "go",
        "630b5b9b14c89becb1123790563111c70f7e0cf90820a666582ad1caba05dbd6",
    ),
    (
        "dotnet",
        "3c410a45fa502415203a94fcb88654af65bf8e3dac158a5527a722e7a6b9274a",
    ),
];

fn install_root() -> Option<PathBuf> {
    std::env::var_os("CODEDON_TEST_DAP_INSTALL_ROOT")
        .map(PathBuf::from)
        .filter(|root| root.is_dir())
}

/// Copy one installed adapter tree into the throw-away engine data directory. Only the adapters a
/// test needs are copied (CodeLLDB's extracted tree is ~140 MB).
fn install_adapters(data: &TestDataDir, ids: &[&str]) {
    let Some(root) = install_root() else {
        return;
    };
    let target = data.native().join("dap").join("adapters");
    for id in ids {
        let from = root.join(id);
        assert!(
            from.is_dir(),
            "the install root has no {id}: {}",
            from.display()
        );
        copy_tree(&from, &target.join(id));
    }
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("create copy target");
    for entry in std::fs::read_dir(from).expect("read install dir").flatten() {
        let source = entry.path();
        let destination = to.join(entry.file_name());
        if source.is_dir() {
            copy_tree(&source, &destination);
        } else {
            std::fs::copy(&source, &destination).expect("copy adapter file");
        }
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

/// A throw-away workspace folder with `.git` so the engine will open it.
struct WorkspaceFolder {
    _temp: tempfile::TempDir,
    path: AbsolutePath,
}

impl WorkspaceFolder {
    fn new() -> Self {
        let temp = tempfile::TempDir::new().expect("workspace dir");
        std::fs::create_dir_all(temp.path().join(".git")).expect("git");
        let path =
            AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("workspace path");
        Self { _temp: temp, path }
    }

    fn write(&self, relative: &str, text: &str) {
        let path = self.path.as_str();
        let full = Path::new(path).join(relative);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).expect("create fixture parent");
        }
        std::fs::write(full, text).expect("write fixture");
    }

    fn native(&self) -> &Path {
        Path::new(self.path.as_str())
    }
}

fn create_workspace(engine: &EngineProcess, folder: &WorkspaceFolder) -> String {
    let response = api(
        engine,
        json_request(
            "POST",
            "/v1/workspaces",
            &serde_json::json!({
                "path": folder.path.as_str(),
                "name": "real-dap",
                "trust": true,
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

fn create_session(
    engine: &EngineProcess,
    workspace: &str,
    adapter: &str,
    request: &str,
    config: serde_json::Value,
    breakpoints: serde_json::Value,
) -> DapSessionView {
    let response = api(
        engine,
        json_request(
            "POST",
            "/v1/dap/sessions",
            &serde_json::json!({
                "workspace": workspace,
                "adapter": adapter,
                "request": request,
                "config": config,
                "name": format!("{adapter}: real"),
                "breakpoints": breakpoints,
                "watches": [],
            }),
        ),
    );
    assert_eq!(
        response.status,
        201,
        "{} {}: {}",
        adapter,
        request,
        String::from_utf8_lossy(&response.body)
    );
    body(&response)
}

fn session_view(engine: &EngineProcess, session: &str) -> DapSessionView {
    let response = get_json(engine, &format!("/v1/dap/sessions/{session}"));
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    body(&response)
}

fn wait_for_state(
    engine: &EngineProcess,
    session: &str,
    wanted: &str,
    timeout: Duration,
) -> DapSessionView {
    let deadline = Instant::now() + timeout;
    loop {
        let view = session_view(engine, session);
        if view.state == wanted {
            return view;
        }
        if matches!(
            view.state.as_str(),
            "failed" | "terminated" | "disconnected"
        ) {
            // The adapter's own `output` events (e.g. a launch refusal) are in the event ring, not
            // in the session view; include the recent window in the failure so a real-adapter
            // incompatibility names itself instead of only "never stopped".
            let replay = get_json(engine, "/v1/events/replay?limit=200");
            let events: serde_json::Value =
                serde_json::from_slice(&replay.body).unwrap_or(serde_json::Value::Null);
            let program = view.program.clone();
            let program_exists = program
                .as_deref()
                .map(|program| (program.to_string(), Path::new(program).is_file()));
            panic!(
                "the session never reached `{wanted}` (ended {}): {view:?}\nresolved program: {program:?} exists: {program_exists:?}\nrecent events: {events}",
                view.state
            );
        }
        assert!(
            Instant::now() < deadline,
            "the session never reached `{wanted}` (last {}): {view:?}",
            view.state
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn skip_without_install(test: &str) {
    println!(
        "SKIP {test}: set CODEDON_TEST_DAP_INSTALL_ROOT to the `<data>/dap/adapters` root the real \
         installer wrote (see tests/dap_install_real in the shell crate)"
    );
}

fn start_engine(data: TestDataDir) -> EngineProcess {
    EngineProcess::spawn(data, &[], false)
}

// ── detection: the managed install is what the engine spawns ─────────────────────────────────

#[test]
#[ignore = "opt-in real adapters: needs CODEDON_TEST_DAP_INSTALL_ROOT from the real installer"]
fn managed_installs_are_detected_with_their_pinned_versions_and_digests() {
    if install_root().is_none() {
        skip_without_install("managed_installs_are_detected");
        return;
    }
    let data = TestDataDir::new();
    install_adapters(&data, &["python", "codelldb", "go", "dotnet"]);
    let engine = start_engine(data);
    let response = get_json(&engine, "/v1/dap/adapters");
    assert_eq!(response.status, 200);
    let adapters: DapAdaptersResponse = body(&response);
    for (id, digest) in INSTALLED_DIGESTS {
        let row = adapters
            .adapters
            .iter()
            .find(|adapter| adapter.id == *id)
            .unwrap_or_else(|| panic!("the adapters route has no {id}"));
        assert!(
            row.available,
            "{id} must be available from its managed install: {:?}",
            row.reason
        );
        assert_eq!(
            row.source.as_deref(),
            Some("managed_install"),
            "{id} must be detected as a managed install"
        );
        assert_eq!(row.digest.as_deref(), Some(*digest), "{id} pinned digest");
        assert!(
            row.version.is_some(),
            "{id} must report the record/probe version"
        );
        println!(
            "adapter {id}: available version={:?} source={:?} path={:?}",
            row.version, row.source, row.path
        );
    }
    let lldb = adapters
        .adapters
        .iter()
        .find(|adapter| adapter.id == "lldb-dap")
        .expect("lldb-dap row");
    // Detection-only: installing is refused, and a host without LLVM reports it honestly.
    assert!(lldb.digest.is_none());
}

// ── CodeLLDB + a real Rust binary ────────────────────────────────────────────────────────────

const RUST_MAIN: &str = r#"fn add(a: i32, b: i32) -> i32 {
    let sum = a + b;
    sum
}

fn main() {
    // The attach test starts this binary with `--wait` and attaches to it.
    if std::env::args().any(|arg| arg == "--wait") {
        std::thread::sleep(std::time::Duration::from_secs(120));
        return;
    }
    let mut total = 0;
    for i in 0..3 {
        total = add(total, i);
    }
    println!("total={total}");
}
"#;

fn build_rust_fixture(folder: &WorkspaceFolder) -> bool {
    folder.write(
        "Cargo.toml",
        "[package]\nname = \"rust-sample\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    folder.write("src/main.rs", RUST_MAIN);
    let output = Command::new("cargo")
        .args(["build", "--offline", "-q"])
        .current_dir(folder.native())
        .output();
    match output {
        Ok(output) if output.status.success() => true,
        Ok(output) => {
            println!(
                "SKIP: the Rust fixture did not build: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            false
        }
        Err(error) => {
            println!("SKIP: no cargo on PATH to build the Rust fixture: {error}");
            false
        }
    }
}

#[test]
#[ignore = "opt-in real adapters: needs CODEDON_TEST_DAP_INSTALL_ROOT and a Rust toolchain"]
fn a_real_codelldb_session_launches_breaks_steps_evaluates_and_restarts() {
    if install_root().is_none() {
        skip_without_install("a_real_codelldb_session");
        return;
    }
    let data = TestDataDir::new();
    install_adapters(&data, &["codelldb"]);
    let engine = start_engine(data);
    let folder = WorkspaceFolder::new();
    if !build_rust_fixture(&folder) {
        return;
    }
    let workspace = create_workspace(&engine, &folder);

    // ── launch with a line breakpoint ───────────────────────────────────────────────────────
    let created = create_session(
        &engine,
        &workspace,
        "codelldb",
        "launch",
        serde_json::json!({
            "program": "target/debug/rust-sample.exe",
            "args": [],
            "cwd": "${workspaceFolder}",
            "stopOnEntry": false,
            "sourceLanguages": ["rust"],
            "terminal": "console",
        }),
        serde_json::json!([{ "path": "src/main.rs", "breakpoints": [{ "line": 14 }] }]),
    );
    assert_eq!(created.transport, "stdio");
    let stopped = wait_for_state(
        &engine,
        created.id.as_str(),
        "stopped",
        Duration::from_secs(60),
    );
    assert!(stopped.capabilities.configuration_done);
    let stop = stopped.last_stop.clone().expect("a stop body");
    assert_eq!(stop.reason, "breakpoint");
    println!("codelldb stopped: {stop:?}");

    // ── stack / scopes / variables / setVariable / evaluate ────────────────────────────────
    let thread = stop.thread.expect("a stopped thread");
    let response = get_json(
        &engine,
        &format!(
            "/v1/dap/sessions/{}/stack?thread={thread}",
            created.id.as_str()
        ),
    );
    assert_eq!(response.status, 200);
    let stack: DapStackResponse = body(&response);
    let frame = stack.frames.first().expect("a frame");
    assert_eq!(
        frame.path.as_ref().map(|path| path.as_str()),
        Some("src/main.rs")
    );
    assert_eq!(
        frame.line, 14,
        "the stop line is the requested line: {frame:?}"
    );
    println!(
        "codelldb frame: {} {}:{} (source_reference={:?})",
        frame.name,
        frame.path.as_ref().map(|path| path.as_str()).unwrap_or("?"),
        frame.line,
        frame.source_reference
    );

    // The source pane reads the workspace file through the ordinary files route.
    let response = get_json(
        &engine,
        &format!("/v1/files/read?workspace={workspace}&path=src/main.rs"),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );

    let response = get_json(
        &engine,
        &format!(
            "/v1/dap/sessions/{}/scopes?frame={}",
            created.id.as_str(),
            frame.id
        ),
    );
    assert_eq!(response.status, 200);
    let scopes: DapScopesResponse = body(&response);
    println!(
        "codelldb scopes: {:?}",
        scopes
            .scopes
            .iter()
            .map(|scope| scope.name.as_str())
            .collect::<Vec<_>>()
    );
    // CodeLLDB names the frame's variables scope `Local` (not `Locals`).
    let locals = scopes
        .scopes
        .iter()
        .find(|scope| scope.name.eq_ignore_ascii_case("local"))
        .or_else(|| {
            scopes
                .scopes
                .iter()
                .find(|scope| scope.name.eq_ignore_ascii_case("locals"))
        })
        .or_else(|| scopes.scopes.first())
        .expect("a scope");
    let response = get_json(
        &engine,
        &format!(
            "/v1/dap/sessions/{}/variables?reference={}&start=0&count=100&generation={}",
            created.id.as_str(),
            locals.variables_reference,
            scopes.generation
        ),
    );
    assert_eq!(
        response.status,
        200,
        "variables({} generation={}): {}\nsession={:?}",
        locals.variables_reference,
        scopes.generation,
        String::from_utf8_lossy(&response.body),
        session_view(&engine, created.id.as_str())
    );
    let variables: DapVariablesResponse = body(&response);
    println!(
        "codelldb variables: {:?}",
        variables
            .variables
            .iter()
            .map(|variable| format!("{}={}", variable.name, variable.value))
            .collect::<Vec<_>>()
    );
    // The loop locals are live at `total = add(total, i)` (first iteration: i = 0, total = 0).
    let total = variables
        .variables
        .iter()
        .find(|variable| variable.name == "total")
        .unwrap_or_else(|| panic!("codelldb did not report `total`: {variables:?}"));
    let i = variables
        .variables
        .iter()
        .find(|variable| variable.name == "i")
        .expect("codelldb reports `i`");
    assert_eq!(total.value, "0");
    assert_eq!(i.value, "0");
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/variables", created.id.as_str()),
            &serde_json::json!({
                "reference": locals.variables_reference,
                "name": total.name,
                "value": "40",
                "generation": scopes.generation,
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let written = body::<codedon_api::DapSetVariableResponse>(&response);
    assert_eq!(written.value, "40");

    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/evaluate", created.id.as_str()),
            &serde_json::json!({
                "expression": "total + 2",
                "frame": frame.id,
                // CodeLLDB's debug console is in LLDB *command* mode (`context: "repl"` answers
                // "not a valid command" unless the expression is `?`-prefixed, exactly like the
                // VS Code extension). A watch/expression evaluation is the expression context.
                "context": "watch",
            }),
        ),
    );
    assert_eq!(response.status, 200);
    let evaluated: DapEvaluateResponse = body(&response);
    assert!(evaluated.success, "evaluate failed: {evaluated:?}");
    assert_eq!(evaluated.result, "42");
    println!("codelldb evaluate: total + 2 -> {}", evaluated.result);

    // ── exception filters: CodeLLDB advertises `rust_panic` in a capabilities event ────────
    let filters: Vec<String> = stopped
        .capabilities
        .exception_filters
        .iter()
        .map(|pair| pair.split(':').next().unwrap_or(pair).to_string())
        .collect();
    println!("codelldb exception filters: {filters:?}");
    if let Some(filter) = filters.first() {
        let response = api(
            &engine,
            json_request(
                "POST",
                &format!(
                    "/v1/dap/sessions/{}/exception_breakpoints",
                    created.id.as_str()
                ),
                &serde_json::json!({ "filters": [filter], "filter_options": [] }),
            ),
        );
        assert_eq!(
            response.status,
            200,
            "setExceptionBreakpoints({filter}): {}",
            String::from_utf8_lossy(&response.body)
        );
    }

    // ── step over, then a conditional breakpoint, then run to cursor ───────────────────────
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/step", created.id.as_str()),
            &serde_json::json!({ "kind": "next", "thread": thread }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let stopped = wait_for_state(
        &engine,
        created.id.as_str(),
        "stopped",
        Duration::from_secs(30),
    );
    println!("codelldb after next: line={:?}", stopped.last_stop);
    // CodeLLDB replaces the whole file set; a conditional point at `total = add(total, i)`
    // stops only when the condition holds (i == 2 on the third iteration).
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/breakpoints", created.id.as_str()),
            &serde_json::json!({
                "path": "src/main.rs",
                "breakpoints": [{ "line": 14, "condition": "i == 2" }],
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let bps: DapBreakpointsResponse = body(&response);
    assert!(
        bps.breakpoints
            .first()
            .map(|point| point.verified)
            .unwrap_or(false),
        "the conditional breakpoint must be verified: {bps:?}"
    );
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/step", created.id.as_str()),
            &serde_json::json!({ "kind": "continue", "thread": thread }),
        ),
    );
    assert_eq!(response.status, 200);
    let conditional_stop = wait_for_state(
        &engine,
        created.id.as_str(),
        "stopped",
        Duration::from_secs(30),
    );
    let stop = conditional_stop
        .last_stop
        .clone()
        .expect("conditional stop");
    println!("codelldb conditional stop: {stop:?}");
    let response = get_json(
        &engine,
        &format!(
            "/v1/dap/sessions/{}/stack?thread={thread}",
            created.id.as_str()
        ),
    );
    let stack: DapStackResponse = body(&response);
    let frame = stack.frames.first().expect("a conditional frame");
    assert_eq!(frame.line, 14, "the conditional point stopped on its line");

    // Run to cursor at the `println!` line (11) and observe the real stop there.
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/run_to_cursor", created.id.as_str()),
            &serde_json::json!({
                "path": "src/main.rs",
                "line": 16,
                "thread": thread,
                "generation": conditional_stop.stop_generation,
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let run: DapRunToCursorResponse = body(&response);
    println!(
        "codelldb run-to-cursor: verified_line={:?} state={}",
        run.verified_line, run.state
    );
    let cursor_stop = wait_for_state(
        &engine,
        created.id.as_str(),
        "stopped",
        Duration::from_secs(30),
    );
    let response = get_json(
        &engine,
        &format!(
            "/v1/dap/sessions/{}/stack?thread={thread}",
            created.id.as_str()
        ),
    );
    let stack: DapStackResponse = body(&response);
    assert_eq!(
        stack.frames.first().expect("a cursor frame").line,
        16,
        "run-to-cursor must stop at the target line: {stack:?}"
    );
    println!("codelldb run-to-cursor stopped at line 16");

    // ── restart (CodeLLDB advertises supportsRestartRequest) ───────────────────────────────
    if cursor_stop.capabilities.restart {
        let response = api(
            &engine,
            json_request(
                "POST",
                &format!("/v1/dap/sessions/{}/restart", created.id.as_str()),
                &serde_json::json!({}),
            ),
        );
        assert_eq!(
            response.status,
            200,
            "restart: {}",
            String::from_utf8_lossy(&response.body)
        );
        println!("codelldb restart accepted");
    } else {
        println!("codelldb restart: SKIP (supportsRestartRequest not advertised)");
    }

    // ── close: the disconnect path, then the adapter tree is killed ───────────────────────
    let response = api(
        &engine,
        HttpRequest {
            method: "DELETE".to_string(),
            path: format!("/v1/dap/sessions/{}", created.id.as_str()),
            headers: Vec::new(),
            body: Vec::new(),
        },
    );
    assert_eq!(
        response.status,
        202,
        "close answers 202 (disconnecting): {}",
        String::from_utf8_lossy(&response.body)
    );
    println!("codelldb close accepted");
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let view = session_view(&engine, created.id.as_str());
        if matches!(
            view.state.as_str(),
            "disconnected" | "terminated" | "failed"
        ) {
            println!("codelldb close: state={}", view.state);
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the closed session never settled: {}",
            view.state
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

// ── debugpy + a real Python script, from the managed (pip --target) install ──────────────────

#[test]
#[ignore = "opt-in real adapters: needs CODEDON_TEST_DAP_INSTALL_ROOT"]
fn a_real_debugpy_session_runs_from_the_managed_install() {
    if install_root().is_none() {
        skip_without_install("a_real_debugpy_session");
        return;
    }
    let data = TestDataDir::new();
    install_adapters(&data, &["python"]);
    let engine = start_engine(data);
    let folder = WorkspaceFolder::new();
    folder.write(
        "main.py",
        "def add(a, b):\n    return a + b\n\nresult = add(1, 2)\nprint(result)\n",
    );
    let workspace = create_workspace(&engine, &folder);

    let response = get_json(&engine, "/v1/dap/adapters");
    let adapters: DapAdaptersResponse = body(&response);
    let python = adapters
        .adapters
        .iter()
        .find(|adapter| adapter.id == "python")
        .expect("python row");
    assert!(python.available, "python: {:?}", python.reason);
    assert_eq!(python.source.as_deref(), Some("managed_install"));
    println!(
        "debugpy: version={:?} path={:?}",
        python.version, python.path
    );

    let created = create_session(
        &engine,
        &workspace,
        "python",
        "launch",
        serde_json::json!({
            "program": "main.py",
            "args": [],
            "cwd": "${workspaceFolder}",
            "console": "internalConsole",
            "justMyCode": true,
        }),
        serde_json::json!([{ "path": "main.py", "breakpoints": [{ "line": 2 }] }]),
    );
    let stopped = wait_for_state(
        &engine,
        created.id.as_str(),
        "stopped",
        Duration::from_secs(60),
    );
    let stop = stopped.last_stop.clone().expect("a stop body");
    assert_eq!(stop.reason, "breakpoint");
    let thread = stop.thread.expect("a stopped thread");
    let response = get_json(
        &engine,
        &format!(
            "/v1/dap/sessions/{}/stack?thread={thread}",
            created.id.as_str()
        ),
    );
    let stack: DapStackResponse = body(&response);
    let frame = stack.frames.first().expect("a frame");
    assert_eq!(
        frame.path.as_ref().map(|path| path.as_str()),
        Some("main.py")
    );
    assert_eq!(frame.line, 2);
    let response = get_json(
        &engine,
        &format!(
            "/v1/dap/sessions/{}/scopes?frame={}",
            created.id.as_str(),
            frame.id
        ),
    );
    let scopes: DapScopesResponse = body(&response);
    let locals = scopes
        .scopes
        .iter()
        .find(|scope| scope.name.eq_ignore_ascii_case("locals"))
        .expect("locals");
    let response = get_json(
        &engine,
        &format!(
            "/v1/dap/sessions/{}/variables?reference={}&start=0&count=100&generation={}",
            created.id.as_str(),
            locals.variables_reference,
            scopes.generation
        ),
    );
    let variables: DapVariablesResponse = body(&response);
    println!(
        "debugpy locals: {:?}",
        variables
            .variables
            .iter()
            .map(|variable| format!("{}={}", variable.name, variable.value))
            .collect::<Vec<_>>()
    );
    for (name, value) in [("a", "1"), ("b", "2")] {
        let variable = variables
            .variables
            .iter()
            .find(|variable| variable.name == name)
            .unwrap_or_else(|| panic!("debugpy did not report `{name}`"));
        assert_eq!(variable.value, value, "local {name}");
    }
    // setVariable through the managed install (the record's PYTHONPATH is what makes the adapter
    // find its private package).
    let a = variables
        .variables
        .iter()
        .find(|variable| variable.name == "a")
        .expect("local a");
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/variables", created.id.as_str()),
            &serde_json::json!({
                "reference": locals.variables_reference,
                "name": a.name,
                "value": "40",
                "generation": scopes.generation,
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let written = body::<codedon_api::DapSetVariableResponse>(&response);
    assert_eq!(written.value, "40");
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/evaluate", created.id.as_str()),
            &serde_json::json!({
                "expression": "a + b",
                "frame": frame.id,
                "context": "repl",
            }),
        ),
    );
    let evaluated: DapEvaluateResponse = body(&response);
    assert!(evaluated.success);
    assert_eq!(evaluated.result, "42");
    println!("debugpy evaluate: a + b -> {}", evaluated.result);

    // Exception filters: debugpy's `raised` (advertised in the initialize response).
    let filters: Vec<String> = stopped
        .capabilities
        .exception_filters
        .iter()
        .map(|pair| pair.split(':').next().unwrap_or(pair).to_string())
        .collect();
    println!("debugpy exception filters: {filters:?}");
    if let Some(filter) = filters.first() {
        let response = api(
            &engine,
            json_request(
                "POST",
                &format!(
                    "/v1/dap/sessions/{}/exception_breakpoints",
                    created.id.as_str()
                ),
                &serde_json::json!({ "filters": [filter], "filter_options": [] }),
            ),
        );
        assert_eq!(
            response.status,
            200,
            "{}",
            String::from_utf8_lossy(&response.body)
        );
    }

    // Continue: debugpy runs to completion; the session exits 0.
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/step", created.id.as_str()),
            &serde_json::json!({ "kind": "continue", "thread": thread }),
        ),
    );
    assert_eq!(response.status, 200);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let view = session_view(&engine, created.id.as_str());
        if matches!(view.state.as_str(), "terminated" | "disconnected") {
            println!(
                "debugpy finished: state={} exit_code={:?} failure={:?}",
                view.state, view.exit_code, view.failure
            );
            assert!(
                view.failure.is_none(),
                "the managed debugpy session failed: {:?}",
                view.failure
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "debugpy never terminated: {}",
            view.state
        );
        std::thread::sleep(Duration::from_millis(50));
    }

    // A launch.json import of a real VS Code config that the adapter accepts (validation path).
    let response = api(
        &engine,
        json_request(
            "PUT",
            "/v1/dap/config",
            &serde_json::json!({
                "workspace": workspace,
                "launch_configs": [{
                    "name": "Python: imported",
                    "adapter": "python",
                    "request": "launch",
                    "config": { "program": "main.py", "cwd": "${workspaceFolder}" },
                }],
                "last": "Python: imported",
                "watches": [],
                "breakpoints": [],
                "adapter_overrides": [],
            }),
        ),
    );
    assert_eq!(response.status, 200);
    let config: DapConfigResponse = body(&response);
    assert_eq!(config.last.as_deref(), Some("Python: imported"));
}

// ── netcoredbg + a real .NET console assembly ────────────────────────────────────────────────

const CSHARP_PROGRAM: &str = "using System;\n\nclass Program\n{\n    static int Add(int a, int b)\n    {\n        int sum = a + b;\n        return sum;\n    }\n\n    static void Main()\n    {\n        int total = 0;\n        for (int i = 0; i < 3; i++)\n        {\n            total = Add(total, i);\n        }\n        Console.WriteLine(total);\n    }\n}\n";

/// Build a framework-dependent console assembly for netcoredbg. Returns the workspace-relative
/// DLL path, or `None` (with a reason) when the .NET SDK is not available.
fn build_dotnet_fixture(folder: &WorkspaceFolder) -> Option<String> {
    folder.write(
        "ConsoleApp.csproj",
        "<Project Sdk=\"Microsoft.NET.Sdk\">\n  <PropertyGroup>\n    <OutputType>Exe</OutputType>\n    <TargetFramework>net8.0</TargetFramework>\n    <Nullable>enable</Nullable>\n  </PropertyGroup>\n</Project>\n",
    );
    folder.write("Program.cs", CSHARP_PROGRAM);
    // Name the project and the output directory explicitly: the test's workspace path is a
    // forward-slash absolute path, and relying on MSBuild's implicit project discovery/`bin`
    // layout produces no assembly for this runner. An explicit `-o out` is where the fixture says
    // it is, and the session config uses the same relative `out/ConsoleApp.dll`.
    let project = folder.native().join("ConsoleApp.csproj");
    let out_dir = folder.native().join("out");
    let output = Command::new("dotnet")
        .arg("build")
        .arg(&project)
        .args([
            "-c",
            "Debug",
            "--nologo",
            "-v",
            "q",
            "-o",
            out_dir.to_string_lossy().as_ref(),
        ])
        .current_dir(folder.native())
        .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
        .env("DOTNET_NOLOGO", "1")
        .output();
    match output {
        Ok(output) if output.status.success() => Some("out/ConsoleApp.dll".to_string()),
        Ok(output) => {
            println!(
                "SKIP: the .NET fixture did not build: {}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            None
        }
        Err(error) => {
            println!("SKIP: no dotnet on PATH to build the .NET fixture: {error}");
            None
        }
    }
}

#[test]
#[ignore = "opt-in real adapters: needs CODEDON_TEST_DAP_INSTALL_ROOT and the .NET SDK"]
fn a_real_netcoredbg_session_debugs_a_dotnet_assembly() {
    if install_root().is_none() {
        skip_without_install("a_real_netcoredbg_session");
        return;
    }
    let data = TestDataDir::new();
    install_adapters(&data, &["dotnet"]);
    let engine = start_engine(data);
    let folder = WorkspaceFolder::new();
    let Some(program) = build_dotnet_fixture(&folder) else {
        return;
    };
    let native_dll = folder.native().join(&program);
    println!(
        "netcoredbg workspace={:?} dll={} exists={}",
        folder.path.as_str(),
        native_dll.display(),
        native_dll.is_file()
    );
    assert!(
        native_dll.is_file(),
        "the .NET fixture did not produce {}",
        native_dll.display()
    );
    let workspace = create_workspace(&engine, &folder);

    let created = create_session(
        &engine,
        &workspace,
        "dotnet",
        "launch",
        serde_json::json!({
            "program": program,
            "args": [],
            "cwd": "${workspaceFolder}",
            "stopAtEntry": false,
        }),
        serde_json::json!([{ "path": "Program.cs", "breakpoints": [{ "line": 7 }] }]),
    );
    let stopped = wait_for_state(
        &engine,
        created.id.as_str(),
        "stopped",
        Duration::from_secs(90),
    );
    let stop = stopped.last_stop.clone().expect("a stop body");
    println!(
        "netcoredbg stopped: {stop:?} capabilities={:?}",
        stopped.capabilities
    );
    assert!(stopped.capabilities.configuration_done);
    let thread = stop.thread.expect("a stopped thread");

    let response = get_json(
        &engine,
        &format!(
            "/v1/dap/sessions/{}/stack?thread={thread}",
            created.id.as_str()
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let stack: DapStackResponse = body(&response);
    let frame = stack.frames.first().expect("a frame");
    assert_eq!(
        frame.path.as_ref().map(|path| path.as_str()),
        Some("Program.cs")
    );
    assert_eq!(frame.line, 7);
    println!("netcoredbg frame: {} Program.cs:{}", frame.name, frame.line);

    let response = get_json(
        &engine,
        &format!(
            "/v1/dap/sessions/{}/scopes?frame={}",
            created.id.as_str(),
            frame.id
        ),
    );
    let scopes: DapScopesResponse = body(&response);
    println!(
        "netcoredbg scopes: {:?}",
        scopes
            .scopes
            .iter()
            .map(|scope| scope.name.as_str())
            .collect::<Vec<_>>()
    );
    let locals = scopes
        .scopes
        .iter()
        .find(|scope| {
            scope.name.eq_ignore_ascii_case("locals") || scope.name.eq_ignore_ascii_case("local")
        })
        .or_else(|| scopes.scopes.first())
        .expect("a scope");
    let response = get_json(
        &engine,
        &format!(
            "/v1/dap/sessions/{}/variables?reference={}&start=0&count=100&generation={}",
            created.id.as_str(),
            locals.variables_reference,
            scopes.generation
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let variables: DapVariablesResponse = body(&response);
    println!(
        "netcoredbg variables: {:?}",
        variables
            .variables
            .iter()
            .map(|variable| format!("{}={}", variable.name, variable.value))
            .collect::<Vec<_>>()
    );
    for (name, value) in [("a", "0"), ("b", "0")] {
        let variable = variables
            .variables
            .iter()
            .find(|variable| variable.name == name)
            .unwrap_or_else(|| panic!("netcoredbg did not report `{name}`: {variables:?}"));
        assert_eq!(variable.value, value, "local {name}");
    }
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/evaluate", created.id.as_str()),
            &serde_json::json!({
                "expression": "a + b",
                "frame": frame.id,
                "context": "watch",
            }),
        ),
    );
    assert_eq!(response.status, 200);
    let evaluated: DapEvaluateResponse = body(&response);
    assert!(
        evaluated.success,
        "netcoredbg evaluate failed: {evaluated:?}"
    );
    println!("netcoredbg evaluate: a + b -> {}", evaluated.result);

    // Step over the assignment, then let it run to exit.
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/step", created.id.as_str()),
            &serde_json::json!({ "kind": "next", "thread": thread }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    wait_for_state(
        &engine,
        created.id.as_str(),
        "stopped",
        Duration::from_secs(30),
    );
    // Clear the breakpoint before continuing: the fixture calls `Add` three times, so a still-set
    // line 7 stops the "continue" at the next call instead of running to exit.
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/breakpoints", created.id.as_str()),
            &serde_json::json!({ "path": "Program.cs", "breakpoints": [] }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/step", created.id.as_str()),
            &serde_json::json!({ "kind": "continue", "thread": thread }),
        ),
    );
    assert_eq!(response.status, 200);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let view = session_view(&engine, created.id.as_str());
        if matches!(
            view.state.as_str(),
            "terminated" | "disconnected" | "failed"
        ) {
            println!(
                "netcoredbg finished: state={} exit_code={:?} failure={:?}",
                view.state, view.exit_code, view.failure
            );
            assert!(
                view.failure.is_none(),
                "netcoredbg session failed: {:?}",
                view.failure
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "netcoredbg never terminated: {}",
            view.state
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

// ── attach: CodeLLDB to a running Rust process (the `pid` spelling) ──────────────────────────

fn wait_for_any_state(
    engine: &EngineProcess,
    session: &str,
    wanted: &[&str],
    timeout: Duration,
) -> DapSessionView {
    let deadline = Instant::now() + timeout;
    loop {
        let view = session_view(engine, session);
        if wanted.contains(&view.state.as_str()) {
            return view;
        }
        assert!(
            !matches!(
                view.state.as_str(),
                "failed" | "terminated" | "disconnected"
            ),
            "the session ended {} while waiting for {wanted:?}: {view:?}",
            view.state
        );
        assert!(
            Instant::now() < deadline,
            "the session never reached {wanted:?} (last {}): {view:?}",
            view.state
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
#[ignore = "opt-in real adapters: needs CODEDON_TEST_DAP_INSTALL_ROOT and a Rust toolchain"]
fn a_real_codelldb_attach_pauses_and_inspects_a_running_process() {
    if install_root().is_none() {
        skip_without_install("a_real_codelldb_attach");
        return;
    }
    let data = TestDataDir::new();
    install_adapters(&data, &["codelldb"]);
    let engine = start_engine(data);
    let folder = WorkspaceFolder::new();
    if !build_rust_fixture(&folder) {
        return;
    }
    let workspace = create_workspace(&engine, &folder);

    // A native process for CodeLLDB to attach to; it sleeps until the test kills it.
    let mut debuggee = Command::new(folder.native().join("target/debug/rust-sample.exe"))
        .arg("--wait")
        .current_dir(folder.native())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("spawn the attach fixture");
    std::thread::sleep(Duration::from_millis(300));
    println!("codelldb attach target pid={}", debuggee.id());

    // The `pid` spelling is what lldb-dap/CodeLLDB expect; the engine accepts it as the typed
    // attach target (and the config validator has to see a positive integer).
    let created = create_session(
        &engine,
        &workspace,
        "codelldb",
        "attach",
        serde_json::json!({
            "pid": debuggee.id(),
            "cwd": "${workspaceFolder}",
        }),
        serde_json::json!([]),
    );
    assert_eq!(created.request, "attach");
    let attached = wait_for_any_state(
        &engine,
        created.id.as_str(),
        &["running", "stopped", "configured"],
        Duration::from_secs(60),
    );
    println!("codelldb attached: state={}", attached.state);

    // A running attached process has threads but no stack until paused; ask for the stop.
    let response = get_json(
        &engine,
        &format!("/v1/dap/sessions/{}/threads", created.id.as_str()),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let threads: DapThreadsResponse = body(&response);
    let thread = threads.threads.first().map(|thread| thread.id).unwrap_or(1);
    let response = api(
        &engine,
        json_request(
            "POST",
            &format!("/v1/dap/sessions/{}/step", created.id.as_str()),
            &serde_json::json!({ "kind": "pause", "thread": thread }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "pause: {}",
        String::from_utf8_lossy(&response.body)
    );
    let stopped = wait_for_state(
        &engine,
        created.id.as_str(),
        "stopped",
        Duration::from_secs(30),
    );
    println!("codelldb attach paused: {:?}", stopped.last_stop);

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
    let _ = debuggee.kill();
    let _ = debuggee.wait();
}
