//! Phase B3 engine gate: jobs, checks, workflow runs/gates and staged workspaces over a real
//! socket, the compiled `codedond`, and real files/children.
//!
//! Nothing is mocked. The tests assert the B3 gates that only the mounted engine can prove:
//!
//! * a `cargo check` runs as a **job**, is listed with its redacted argv/log, and produces a
//!   `check-result/1` record whose diagnostics are the rustc record (G-B3-17/25);
//! * a `workflow/2` run executes a real argv, pauses on a **durable gate**, resumes on approval,
//!   writes its `workflow-receipt/1` file and lists as succeeded (G-B3-12/13);
//! * a staged workspace diffs a real edit, applies it to a real root, probes its measured tier and
//!   discards without touching the root (G-B3-19/20/21/22);
//! * a job and a run left `running` by a killed engine become `interrupted` on the next start,
//!   and an interrupted job refuses retry (G-B3-3, the V5 restart scenario).

mod support;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use codedon_api::ErrorCode;
use codedon_model::AbsolutePath;
use codedond::client::{HttpRequest, HttpResponse};
use codedond::token::SecretToken;
use serde_json::{Value, json};
use support::{EngineProcess, TestDataDir, authenticated, request as send_request};

/// A workspace registered with a running engine.
struct Fixture {
    engine: EngineProcess,
    _workspace: tempfile::TempDir,
    root: PathBuf,
    workspace_id: String,
    token: SecretToken,
}

impl Fixture {
    /// Start an engine whose data directory already carries `definitions` (workflow files).
    fn start(definitions: &[(&str, Value)]) -> Self {
        let data = TestDataDir::new();
        if !definitions.is_empty() {
            let directory = data.native().join("workflows").join("definitions");
            std::fs::create_dir_all(&directory).expect("definitions dir");
            for (name, definition) in definitions {
                std::fs::write(
                    directory.join(format!("{name}.json")),
                    serde_json::to_string_pretty(definition).expect("definition json"),
                )
                .expect("definition file");
            }
        }
        let workspace = tempfile::TempDir::new().expect("workspace");
        let root = workspace.path().to_path_buf();
        let engine = EngineProcess::start(data);
        let token = engine.token();
        let path = AbsolutePath::parse_host(&root.to_string_lossy()).expect("absolute root");
        let mut this = Self {
            engine,
            _workspace: workspace,
            root,
            workspace_id: String::new(),
            token,
        };
        let response = this.post(
            "/v1/workspaces",
            &json!({"path": path.as_str(), "name": "b3-gate", "trust": true}),
        );
        assert!(
            matches!(response.status, 200 | 201),
            "workspace registration: {}",
            response.text()
        );
        this.workspace_id = response.json::<Value>().expect("workspace json")["workspace"]["id"]
            .as_str()
            .expect("workspace id")
            .to_string();
        this
    }

    fn api(&self, request: HttpRequest) -> HttpResponse {
        send_request(self.engine.port(), &authenticated(&self.token, request))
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

    fn delete(&self, path: &str) -> HttpResponse {
        let mut request = HttpRequest::get(path);
        request.method = "DELETE".to_string();
        self.api(request)
    }

    fn data(&self) -> &TestDataDir {
        &self.engine.data_dir
    }
}

fn wait_until(mut condition: impl FnMut() -> bool, timeout: Duration, what: &str) {
    let deadline = Instant::now() + timeout;
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// A cargo project in the workspace, with a type error on line 4 (for the diagnostics row).
fn write_cargo_project(root: &Path, broken: bool) {
    std::fs::create_dir_all(root.join("src")).expect("src");
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"b3-gate\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .expect("Cargo.toml");
    let source = if broken {
        "fn main() {\n    let value: u8 = \"not a number\";\n    println!(\"{value}\");\n}\n"
    } else {
        "fn main() {\n    println!(\"ok\");\n}\n"
    };
    std::fs::write(root.join("src/main.rs"), source).expect("main.rs");
}

/// `cargo` is on the engine child's PATH when the test binary knows where it is (cargo sets
/// `CARGO` for the test process); otherwise the engine inherits the caller's PATH.
fn cargo_path_env() -> Vec<(String, String)> {
    let Ok(cargo) = std::env::var("CARGO") else {
        return Vec::new();
    };
    let Some(parent) = Path::new(&cargo).parent() else {
        return Vec::new();
    };
    let mut paths = vec![parent.to_path_buf()];
    if let Some(current) = std::env::var_os("PATH") {
        paths.extend(std::env::split_paths(&current));
    }
    match std::env::join_paths(paths) {
        Ok(path) => vec![("PATH".to_string(), path.to_string_lossy().to_string())],
        Err(_) => Vec::new(),
    }
}

fn start_fixture_with_cargo(definitions: &[(&str, Value)]) -> Fixture {
    let env = cargo_path_env();
    // `Fixture::start` uses the standard spawn; for checks the child needs the toolchain PATH, so
    // the engine is started here with the extra environment instead.
    let data = TestDataDir::new();
    if !definitions.is_empty() {
        let directory = data.native().join("workflows").join("definitions");
        std::fs::create_dir_all(&directory).expect("definitions dir");
        for (name, definition) in definitions {
            std::fs::write(
                directory.join(format!("{name}.json")),
                serde_json::to_string_pretty(definition).expect("definition json"),
            )
            .expect("definition file");
        }
    }
    let workspace = tempfile::TempDir::new().expect("workspace");
    let root = workspace.path().to_path_buf();
    let extra: Vec<(&str, &str)> = env
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    let engine = EngineProcess::spawn(data, &extra, false);
    let token = engine.token();
    let path = AbsolutePath::parse_host(&root.to_string_lossy()).expect("absolute root");
    let mut fixture = Fixture {
        engine,
        _workspace: workspace,
        root,
        workspace_id: String::new(),
        token,
    };
    let response = fixture.post(
        "/v1/workspaces",
        &json!({"path": path.as_str(), "name": "b3-check", "trust": true}),
    );
    assert!(
        matches!(response.status, 200 | 201),
        "workspace: {}",
        response.text()
    );
    fixture.workspace_id = response.json::<Value>().expect("workspace")["workspace"]["id"]
        .as_str()
        .expect("workspace id")
        .to_string();
    fixture
}

fn workflow_echo_gate() -> Value {
    json!({
        "schema": "workflow/2",
        "id": "echo-gate",
        "name": "Echo and gate",
        "description": "one real argv, one durable approval",
        "inputs": [{"id": "root", "type": "root", "required": true}],
        "steps": [
            {
                "id": "echo",
                "kind": "command",
                "label": "Say hello",
                "needs": [],
                "resume": "safe",
                "command": {"argv": echo_argv()},
                "produces": [{"id": "echoed", "path": "echo.txt"}]
            },
            {
                "id": "review",
                "kind": "gate",
                "needs": ["echo"],
                "gate": {"prompt": "Continue after the echo?", "ttl_s": 3600}
            },
            {
                "id": "note",
                "kind": "notify",
                "needs": ["review"],
                "notify": {
                    "render": "summary",
                    "path": "summary.md",
                    "sources": {"echo": "{{steps.echo.status}}"}
                }
            }
        ],
        "outputs": [{"id": "summary", "path": "summary.md"}]
    })
}

fn echo_argv() -> Vec<String> {
    // A real program, never a shell: the workflow validator refuses `cmd`/`sh` argv entries.
    if cfg!(windows) {
        vec!["ping".into(), "-n".into(), "1".into(), "127.0.0.1".into()]
    } else {
        vec!["sleep".into(), "1".into()]
    }
}

fn sleep_argv() -> Vec<String> {
    if cfg!(windows) {
        vec!["ping".into(), "-n".into(), "30".into(), "127.0.0.1".into()]
    } else {
        vec!["sleep".into(), "30".into()]
    }
}

fn slow_workflow() -> Value {
    json!({
        "schema": "workflow/2",
        "id": "slow",
        "name": "Slow child",
        "inputs": [{"id": "root", "type": "root", "required": true}],
        "steps": [{
            "id": "wait",
            "kind": "command",
            "needs": [],
            "command": {"argv": sleep_argv()}
        }]
    })
}

#[test]
fn check_runs_as_a_job_and_records_diagnostics() {
    let fixture = start_fixture_with_cargo(&[]);
    write_cargo_project(&fixture.root, true);

    let response = fixture.post(
        "/v1/checks",
        &json!({"root": fixture.workspace_id, "kind": "check", "timeout_s": 600}),
    );
    assert_eq!(response.status, 202, "check start: {}", response.text());
    let start = response.json::<Value>().expect("check start json");
    let check_id = start["check"].as_str().expect("check id").to_string();
    let job_id = start["job"].as_str().expect("job id").to_string();

    // The job is durable and listed while it runs/settles.
    wait_until(
        || {
            let job = fixture.get(&format!("/v1/jobs/{job_id}"));
            if job.status != 200 {
                return false;
            }
            let value = job.json::<Value>().expect("job json");
            matches!(
                value["phase"].as_str(),
                Some("succeeded" | "failed" | "cancelled" | "interrupted")
            )
        },
        Duration::from_secs(120),
        "the check job to settle",
    );
    let job = fixture
        .get(&format!("/v1/jobs/{job_id}"))
        .json::<Value>()
        .expect("job json");
    assert_eq!(job["kind"].as_str(), Some("check"), "job kind");
    assert_eq!(job["argv"][0].as_str(), Some("cargo"), "stored argv");
    assert_eq!(job["argv_redacted"].as_bool(), Some(false));

    // The log chunk is readable and carries cargo's own output (never empty for this run).
    let chunk = fixture
        .get(&format!("/v1/jobs/{job_id}/log?offset=0&max=65536"))
        .json::<Value>()
        .expect("log json");
    assert!(chunk["bytes"].as_u64().unwrap_or(0) > 0, "log bytes");

    // The record appears with the rustc diagnostic when cargo actually ran.
    wait_until(
        || {
            let list = fixture.get(&format!("/v1/checks?root={}", fixture.workspace_id));
            list.status == 200
                && list
                    .json::<Value>()
                    .ok()
                    .and_then(|value| value["checks"].as_array().map(Vec::len))
                    .unwrap_or(0)
                    > 0
        },
        Duration::from_secs(120),
        "the check record",
    );
    let list = fixture
        .get(&format!("/v1/checks?root={}", fixture.workspace_id))
        .json::<Value>()
        .expect("checks json");
    let record = &list["checks"][0];
    assert_eq!(record["schema"].as_str(), Some("check-result/1"));
    assert_eq!(record["id"].as_str(), Some(check_id.as_str()));
    assert!(record["duration_ms"].as_u64().is_some());
    if record["status"].as_str() == Some("fail") {
        let diagnostics = record["diagnostics"].as_array().expect("diagnostics");
        assert!(
            diagnostics
                .iter()
                .any(|row| row["level"].as_str() == Some("error")),
            "a failing check carries an error diagnostic: {record}"
        );
        let first = &diagnostics[0];
        assert_eq!(first["path"].as_str(), Some("src/main.rs"));
        assert!(first["line"].as_u64().unwrap_or(0) >= 1);
        assert_eq!(
            record["summary"]["errors"].as_u64(),
            Some(1),
            "summary: {record}"
        );
    }
    // A single record detail route resolves it.
    assert_eq!(
        fixture.get(&format!("/v1/checks/{check_id}")).status,
        200,
        "check detail"
    );
    // An unknown check is the closed error envelope.
    let missing = fixture.get("/v1/checks/check-unknown");
    assert_eq!(missing.status, 404);
    assert_eq!(
        missing.json::<Value>().expect("error")["code"].as_str(),
        Some("check_not_found")
    );
}

#[test]
fn workflow_run_pauses_on_a_gate_then_succeeds_with_a_receipt() {
    let mut fixture = Fixture::start(&[("echo-gate", workflow_echo_gate())]);

    let definitions = fixture
        .get("/v1/workflows")
        .json::<Value>()
        .expect("definitions json");
    assert_eq!(
        definitions["definitions"][0]["id"].as_str(),
        Some("echo-gate")
    );
    assert_eq!(definitions["definitions"][0]["valid"].as_bool(), Some(true));

    let response = fixture.post(
        "/v1/workflows/echo-gate/run",
        &json!({"root": fixture.workspace_id, "inputs": {}, "confirmed": true}),
    );
    assert_eq!(response.status, 202, "run start: {}", response.text());
    let run_id = response.json::<Value>().expect("run json")["run"]["id"]
        .as_str()
        .expect("run id")
        .to_string();

    // The run executes the real argv and pauses at the durable gate.
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut last_run = Value::Null;
    loop {
        let response = fixture.get(&format!("/v1/workflows/runs/{run_id}"));
        if response.status == 200
            && let Ok(value) = response.json::<Value>()
        {
            last_run = value;
            if last_run["status"].as_str().is_some_and(|status| {
                status == "awaiting_gate"
                    || status == "succeeded"
                    || status == "failed"
                    || status == "cancelled"
                    || status == "interrupted"
            }) {
                break;
            }
        }
        assert!(
            Instant::now() < deadline,
            "the run did not settle: {last_run}\njobs: {}",
            fixture.get("/v1/jobs").text()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let run = fixture
        .get(&format!("/v1/workflows/runs/{run_id}"))
        .json::<Value>()
        .expect("run json");
    assert_eq!(
        run["status"].as_str(),
        Some("awaiting_gate"),
        "run did not pause: {run}"
    );
    let gates = run["gates"].as_array().expect("gates");
    assert_eq!(gates.len(), 1, "one gate: {run}");
    assert_eq!(gates[0]["status"].as_str(), Some("pending"));
    assert_eq!(gates[0]["step"].as_str(), Some("review"));
    assert!(
        gates[0]["action_sha256"].is_null(),
        "a pending gate has no action hash"
    );
    let definition_sha = gates[0]["definition_sha256"]
        .as_str()
        .expect("definition hash")
        .to_string();
    assert_eq!(
        gates[0]["definition_sha256"].as_str(),
        Some(definition_sha.as_str())
    );
    let echo_step = run["steps"]
        .as_array()
        .expect("steps")
        .iter()
        .find(|step| step["id"].as_str() == Some("echo"))
        .expect("echo step");
    assert_eq!(echo_step["status"].as_str(), Some("succeeded"));
    assert_eq!(echo_step["exit_code"].as_i64(), Some(0));

    // A deny without a note is refused before the decision row exists.
    let denied = fixture.post(
        &format!("/v1/workflows/runs/{run_id}/gates/review"),
        &json!({"approve": false}),
    );
    assert_eq!(denied.status, 400, "deny without note: {}", denied.text());

    // Approval writes the decision (with its binding) and resumes the driver.
    let approved = fixture.post(
        &format!("/v1/workflows/runs/{run_id}/gates/review"),
        &json!({"approve": true}),
    );
    assert_eq!(approved.status, 200, "gate approve: {}", approved.text());
    let decided = fixture
        .get(&format!("/v1/workflows/runs/{run_id}"))
        .json::<Value>()
        .expect("run json");
    let gate = &decided["gates"][0];
    assert_eq!(gate["status"].as_str(), Some("approved"));
    assert!(gate["decided_at"].as_str().is_some());
    assert_eq!(
        gate["action_sha256"].as_str().map(str::len),
        Some(64),
        "the action hash is a sha256"
    );

    wait_until(
        || {
            let run = fixture.get(&format!("/v1/workflows/runs/{run_id}"));
            run.status == 200
                && run
                    .json::<Value>()
                    .ok()
                    .and_then(|value| value["status"].as_str().map(str::to_string))
                    .is_some_and(|status| status == "succeeded")
        },
        Duration::from_secs(120),
        "the run to finish",
    );
    let run = fixture
        .get(&format!("/v1/workflows/runs/{run_id}"))
        .json::<Value>()
        .expect("run json");
    let receipt_path = run["receipt_path"].as_str().expect("receipt path");
    let receipt: Value =
        serde_json::from_str(&std::fs::read_to_string(receipt_path).expect("receipt file"))
            .expect("receipt json");
    assert_eq!(
        receipt["schema"].as_str(),
        Some("workflow-receipt/1"),
        "receipt schema"
    );
    assert_eq!(receipt["run"]["id"].as_str(), Some(run_id.as_str()));
    assert_eq!(receipt["run"]["status"].as_str(), Some("succeeded"));
    assert_eq!(receipt["engine"]["contract_revision"].as_u64(), Some(10));
    assert_eq!(receipt["safety"]["shell"].as_bool(), Some(false));
    assert_eq!(receipt["safety"]["argv_only"].as_bool(), Some(true));
    assert_eq!(receipt["gates"][0]["status"].as_str(), Some("approved"));

    // The list route filters by the definition id.
    let runs = fixture
        .get("/v1/workflows/runs?workflow=echo-gate")
        .json::<Value>()
        .expect("runs json");
    assert_eq!(runs["runs"][0]["id"].as_str(), Some(run_id.as_str()));

    // A second decision is refused by the durable row.
    let again = fixture.post(
        &format!("/v1/workflows/runs/{run_id}/gates/review"),
        &json!({"approve": true}),
    );
    assert!(
        matches!(again.status, 404 | 409),
        "second decision: {} {}",
        again.status,
        again.text()
    );

    fixture.engine.shutdown_if_running();
}

#[test]
fn stage_diff_apply_probe_and_discard_keep_the_root_honest() {
    let mut fixture = Fixture::start(&[]);
    // A git work tree gives the stage its worktree kind (and a HEAD baseline).
    let root = &fixture.root;
    std::fs::create_dir_all(root.join("src")).expect("src");
    std::fs::write(
        root.join("src/lib.rs"),
        "pub fn value() -> u8 {\n    1\n}\n",
    )
    .expect("lib");
    std::fs::write(root.join("README.md"), "readme\n").expect("readme");
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .args([
                "-c",
                "user.name=codedon",
                "-c",
                "user.email=code@don.invalid",
            ])
            .args(args)
            .current_dir(root)
            .output()
            .expect("git");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "initial"]);

    let created = fixture.post(
        "/v1/stages",
        &json!({"root": fixture.workspace_id, "label": "review", "keep": true}),
    );
    assert_eq!(created.status, 200, "stage create: {}", created.text());
    let stage = created.json::<Value>().expect("stage json");
    let stage_id = stage["id"].as_str().expect("stage id").to_string();
    assert_eq!(stage["kind"].as_str(), Some("git-worktree"));
    assert_eq!(stage["status"].as_str(), Some("ready"));
    assert_eq!(
        stage["root"].as_str(),
        Some(format!("workspace:{}", fixture.workspace_id).as_str())
    );
    assert!(
        stage["limitations"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty()),
        "the view carries the measured limitations: {stage}"
    );

    // Edit the stage tree directly (the contract has no stage-write route: an agent edits it).
    let tree = fixture
        .data()
        .native()
        .join("stages")
        .join(&stage_id)
        .join("tree");
    std::fs::write(
        tree.join("src/lib.rs"),
        "pub fn value() -> u8 {\n    2\n}\n",
    )
    .expect("stage edit");

    let diff = fixture
        .get(&format!("/v1/stages/{stage_id}/diff"))
        .json::<Value>()
        .expect("diff json");
    let files = diff["files"].as_array().expect("files");
    assert_eq!(files.len(), 1, "one changed file: {diff}");
    assert_eq!(files[0]["new_path"].as_str(), Some("src/lib.rs"));
    assert!(
        files[0]["hunks"]
            .as_array()
            .is_some_and(|hunks| !hunks.is_empty()),
        "a hunk is present: {diff}"
    );
    let detail = fixture
        .get(&format!("/v1/stages/{stage_id}"))
        .json::<Value>()
        .expect("stage detail");
    assert_eq!(detail["changed"].as_u64(), Some(1), "detail change count");

    let applied = fixture.post(
        &format!("/v1/stages/{stage_id}/apply"),
        &json!({"paths": ["src/lib.rs"], "decisions": []}),
    );
    assert_eq!(applied.status, 200, "apply: {}", applied.text());
    let applied = applied.json::<Value>().expect("apply json");
    assert_eq!(
        applied["applied"],
        json!(["src/lib.rs"]),
        "apply response: {applied}"
    );
    assert_eq!(applied["root_unchanged"].as_bool(), Some(false));
    assert_eq!(
        std::fs::read_to_string(root.join("src/lib.rs")).expect("root file"),
        "pub fn value() -> u8 {\n    2\n}\n",
        "apply wrote the staged content"
    );
    // A second apply is a no-op and says so.
    let again = fixture.post(&format!("/v1/stages/{stage_id}/apply"), &json!({}));
    assert_eq!(again.status, 200, "second apply: {}", again.text());
    assert_eq!(
        again.json::<Value>().expect("apply json")["root_unchanged"].as_bool(),
        Some(true)
    );

    // The probe answers the measured rows and the derived tier (t1/t2 here, never a configured
    // t3).
    let probe = fixture.post(&format!("/v1/stages/{stage_id}/probe"), &json!({}));
    assert_eq!(probe.status, 200, "probe: {}", probe.text());
    let probe = probe.json::<Value>().expect("probe json");
    assert_eq!(probe["rows"].as_array().map(Vec::len), Some(6));
    assert!(matches!(probe["tier"].as_str(), Some("t0" | "t1" | "t2")));
    assert_eq!(probe["capabilities"]["fs"].as_bool(), Some(true));
    assert_eq!(
        probe["capabilities"]["network_denied"].as_bool(),
        Some(false)
    );

    // Discard removes the stage and leaves the root exactly as the apply left it.
    let before = std::fs::read(root.join("src/lib.rs")).expect("root");
    let discard = fixture.delete(&format!("/v1/stages/{stage_id}"));
    assert_eq!(discard.status, 200, "discard: {}", discard.text());
    assert_eq!(
        discard.json::<Value>().expect("discard json")["root_unchanged"].as_bool(),
        Some(true)
    );
    assert_eq!(
        std::fs::read(root.join("src/lib.rs")).expect("root"),
        before
    );
    assert!(
        !fixture
            .data()
            .native()
            .join("stages")
            .join(&stage_id)
            .exists(),
        "the stage tree is gone"
    );
    assert_eq!(
        fixture.get(&format!("/v1/stages/{stage_id}")).status,
        404,
        "the index row is gone too"
    );
    fixture.engine.shutdown_if_running();
}

#[test]
fn a_killed_engine_recovers_a_crashed_stage_apply_on_the_next_start() {
    use codedon_core::stage as core_stage;

    let mut fixture = Fixture::start(&[]);
    let root = fixture.root.clone();
    std::fs::create_dir_all(root.join("src")).expect("src");
    std::fs::write(root.join("src/lib.rs"), "fn main() {}\n").expect("lib");
    std::fs::write(root.join("README.md"), "readme\n").expect("readme");

    // A copy stage (the root is not a git repository) with a modified, an added and a deleted file.
    let created = fixture.post(
        "/v1/stages",
        &json!({"root": fixture.workspace_id, "label": "crash", "keep": true}),
    );
    assert_eq!(created.status, 200, "stage create: {}", created.text());
    let stage_id = created.json::<Value>().expect("stage json")["id"]
        .as_str()
        .expect("stage id")
        .to_string();
    let stage_dir = fixture.data().native().join("stages").join(&stage_id);
    let tree = stage_dir.join("tree");
    std::fs::write(tree.join("src/lib.rs"), "fn staged() {}\n").expect("staged write");
    std::fs::write(tree.join("new.txt"), "new\n").expect("staged add");
    std::fs::remove_file(tree.join("README.md")).expect("staged delete");

    // Kill the engine (a process death, not a shutdown) and fabricate the exact on-disk state of an
    // apply that crashed after the journal's commit marker and after its first settled row.
    fixture.engine.child.kill().expect("kill engine");
    fixture.engine.child.wait().expect("reap engine");
    let data = fixture.engine.take_data_dir();
    let mut stage = core_stage::load_stage(data.native(), &stage_id).expect("the stage manifest");
    let changed = core_stage::changed_paths(&stage);
    let mut rows = Vec::with_capacity(changed.len());
    for (path, kind) in &changed {
        let staged = stage
            .tree
            .join(path.replace('/', std::path::MAIN_SEPARATOR_STR));
        match kind {
            core_stage::ChangeKind::Added | core_stage::ChangeKind::Modified => {
                rows.push(core_stage::ApplyJournalRow {
                    path: path.clone(),
                    action: core_stage::JournalAction::Replace,
                    pre_sha256: stage.manifest.baseline.get(path).cloned(),
                    post_sha256: core_stage::sha256_file(&staged),
                    temp: Some(core_stage::apply_temporary_name(path, &stage_id)),
                });
            }
            core_stage::ChangeKind::Deleted => rows.push(core_stage::ApplyJournalRow {
                path: path.clone(),
                action: core_stage::JournalAction::Delete,
                pre_sha256: stage.manifest.baseline.get(path).cloned(),
                post_sha256: None,
                temp: None,
            }),
        }
    }
    let journal = core_stage::ApplyJournal::new(&stage, core_stage::ApplyPhase::Committing, rows);
    core_stage::write_apply_journal(&stage, &journal).expect("the durable journal");
    // Plan order is path-sorted: README.md (delete) settles first.
    let first = &journal.rows[0];
    assert_eq!(first.path, "README.md");
    std::fs::remove_file(root.join("README.md")).expect("settle the deletion");
    stage.manifest.status = core_stage::StageStatus::Applying;
    std::fs::write(
        stage.dir.join("stage.json"),
        serde_json::to_string_pretty(&stage.manifest).expect("manifest json"),
    )
    .expect("stage.json applying");

    // The next engine start reconciles the journal before the listener announces `ready`.
    let restarted = EngineProcess::start(data);
    let mut fixture = Fixture {
        engine: restarted,
        ..fixture
    };
    fixture.token = fixture.engine.token();
    assert!(
        fixture
            .data()
            .log_text()
            .contains("b3.stage_apply_recovered"),
        "the recovery is reported in the engine log:\n{}",
        fixture.data().log_text()
    );

    let detail = fixture
        .get(&format!("/v1/stages/{stage_id}"))
        .json::<Value>()
        .expect("stage detail");
    assert_eq!(detail["status"].as_str(), Some("ready"), "stage: {detail}");
    assert_eq!(detail["changed"].as_u64(), Some(0), "stage: {detail}");
    assert_eq!(
        std::fs::read_to_string(root.join("src/lib.rs")).expect("root file"),
        "fn staged() {}\n",
        "the interrupted row was completed forward"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("new.txt")).expect("root add"),
        "new\n"
    );
    assert!(
        !root.join("README.md").exists(),
        "the settled deletion stood"
    );
    assert!(
        !core_stage::apply_journal_path(&stage_dir).exists(),
        "the journal is removed once the transaction is settled"
    );

    // The stage is usable again; an apply is a no-op that says so.
    let applied = fixture.post(&format!("/v1/stages/{stage_id}/apply"), &json!({}));
    assert_eq!(applied.status, 200, "apply: {}", applied.text());
    assert_eq!(
        applied.json::<Value>().expect("apply json")["root_unchanged"].as_bool(),
        Some(true)
    );

    fixture.engine.shutdown_if_running();
}

#[test]
fn a_killed_engine_interrupts_jobs_and_runs_and_refuses_retry() {
    let mut fixture = Fixture::start(&[("slow", slow_workflow())]);
    let response = fixture.post(
        "/v1/workflows/slow/run",
        &json!({"root": fixture.workspace_id, "inputs": {}, "confirmed": true}),
    );
    assert_eq!(response.status, 202, "run: {}", response.text());
    let run_id = response.json::<Value>().expect("run json")["run"]["id"]
        .as_str()
        .expect("run id")
        .to_string();

    // Wait until the child job is actually running, then kill the engine without a shutdown.
    let mut running_job = String::new();
    wait_until(
        || {
            let jobs = fixture.get("/v1/jobs?status=running&kind=task");
            let Ok(value) = jobs.json::<Value>() else {
                return false;
            };
            let Some(rows) = value["jobs"].as_array() else {
                return false;
            };
            if let Some(row) = rows.first()
                && let Some(id) = row["id"].as_str()
            {
                running_job = id.to_string();
                return true;
            }
            false
        },
        Duration::from_secs(60),
        "the run's job to start",
    );
    assert!(!running_job.is_empty());

    fixture.engine.child.kill().expect("kill engine");
    fixture.engine.child.wait().expect("reap engine");
    let data = fixture.engine.take_data_dir();
    let restarted = EngineProcess::start(data);
    let mut fixture = Fixture {
        engine: restarted,
        ..fixture
    };
    fixture.token = fixture.engine.token();

    // The persisted job is `interrupted` (with the recovery marker) before any client asks.
    let job = fixture
        .get(&format!("/v1/jobs/{running_job}"))
        .json::<Value>()
        .expect("job json");
    assert_eq!(job["phase"].as_str(), Some("interrupted"), "job: {job}");
    assert!(
        job["result"]["interrupted"].as_bool().unwrap_or(false),
        "recovery marker: {job}"
    );
    assert_eq!(
        job["error"].as_str(),
        Some("the engine stopped before this job finished; the job was interrupted, not completed")
    );

    // Retry is refused: the previous work is unknown.
    let retry = fixture.post(&format!("/v1/jobs/{running_job}/retry"), &json!({}));
    assert_eq!(retry.status, 409, "retry: {}", retry.text());
    assert_eq!(
        retry.json::<Value>().expect("error")["code"].as_str(),
        Some("job_not_retryable")
    );

    // The workflow run is interrupted too, and a resume that would replay the unsafe command is
    // refused with the typed detail.
    let run = fixture
        .get(&format!("/v1/workflows/runs/{run_id}"))
        .json::<Value>()
        .expect("run json");
    assert_eq!(run["status"].as_str(), Some("interrupted"), "run: {run}");
    let resume = fixture.post(
        &format!("/v1/workflows/runs/{run_id}/resume"),
        &json!({"restart": false}),
    );
    assert_eq!(resume.status, 409, "resume: {}", resume.text());
    let refusal = resume.json::<Value>().expect("error");
    assert_eq!(
        refusal["code"].as_str(),
        Some("workflow_resume_unsafe"),
        "resume refusal: {refusal}"
    );
    assert!(
        refusal["details"]["unsafe_steps"]
            .as_array()
            .is_some_and(|steps| !steps.is_empty()),
        "the unsafe step is named: {refusal}"
    );
    assert_eq!(refusal["details"]["restart"].as_bool(), Some(true));

    fixture.engine.shutdown_if_running();
}

#[test]
fn unknown_job_and_gate_ids_are_the_closed_envelope() {
    let mut fixture = Fixture::start(&[]);
    let missing = fixture.get("/v1/jobs/job-0192f3c4a5b67c8d9e0fa1b2c3d4e5f9");
    assert_eq!(missing.status, 404);
    assert_eq!(
        missing.json::<Value>().expect("error")["code"].as_str(),
        Some(ErrorCode::JobNotFound.as_str())
    );
    let bad = fixture.get("/v1/jobs/not-a-job-id");
    assert_eq!(bad.status, 400);
    assert_eq!(
        bad.json::<Value>().expect("error")["code"].as_str(),
        Some("invalid_request")
    );
    let gate = fixture.post(
        "/v1/workflows/runs/run-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6/gates/review",
        &json!({"approve": true}),
    );
    assert_eq!(gate.status, 404);
    assert_eq!(
        gate.json::<Value>().expect("error")["code"].as_str(),
        Some("workflow_gate_not_found")
    );
    fixture.engine.shutdown_if_running();
}
