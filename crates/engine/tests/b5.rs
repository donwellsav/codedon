//! Phase B5 engine gate: the task, tool, convert, security-scan and recipe routes over a real
//! socket, the compiled `codedond`, and real files.
//!
//! Nothing is mocked. The tests assert what only the mounted engine can prove:
//!
//! * `GET /v1/tasks` detects a real project (Cargo/Node/custom) and a run is a normal job whose
//!   `task_runs` row and `task.run` audit line survive a restart (G-B5-1/2/3, migration 0003);
//! * the tool cards carry the detection vocabulary, a consent grant/revoke is a durable Tier-0 row
//!   (`tool_consents`) with a `tool.consent` audit line, and a mutating action is refused without
//!   the grant + `confirm:"call"` (G-B5-4, G-B5-7, G-B5-19);
//! * convert validates its typed request before any sidecar (filename/5 MiB caps), the capability
//!   document is the honest `available:false` when no sidecar is staged, and the scan returns
//!   path/kind/line findings that never carry the matched text (G-B5-9/14);
//! * the recipe routes answer their honest empty/refusal states and a run needs the consent token
//!   (G-B5-13);
//! * the B5 route matrix answers its typed 4xx codes and unknown workspaces are 404s.

mod support;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use base64::Engine as _;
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
    /// Start an engine and register one workspace whose root already contains `files`.
    fn start(files: &[(&str, &str)]) -> Self {
        Self::start_with_env(files, &[])
    }

    /// Start with extra engine environment (the sidecar path override, mostly).
    fn start_with_env(files: &[(&str, &str)], extra_env: &[(&str, &str)]) -> Self {
        let data = TestDataDir::new();
        let workspace = tempfile::TempDir::new().expect("workspace");
        let root = workspace.path().to_path_buf();
        for (path, contents) in files {
            let target = root.join(path);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).expect("parent");
            }
            std::fs::write(&target, contents).expect("write fixture file");
        }
        // Pin the fmtmcp sidecar to a path that does not exist by default: the convert route's
        // honest `tool_missing` is then a fact of this fixture, not of whatever happens to be
        // built. The real-sidecar test overrides it explicitly.
        let missing_sidecar = data.native().join("no-such-fmtmcp.exe");
        let missing_sidecar = missing_sidecar.to_string_lossy().to_string();
        let mut env: Vec<(&str, &str)> = vec![("CODEDON_FMTMCP_BIN", missing_sidecar.as_str())];
        env.extend_from_slice(extra_env);
        let engine = EngineProcess::spawn(data, &env, false);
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
            &json!({"path": path.as_str(), "name": "b5-gate", "trust": true}),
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

    fn root_label(&self) -> String {
        format!("workspace:{}", self.workspace_id)
    }
}

fn code(body: &Value) -> &str {
    body.get("code")
        .and_then(Value::as_str)
        .unwrap_or("<no code>")
}

/// Wait until `condition` is true, bounded; used for the durable job-row appearance.
fn wait_until(mut condition: impl FnMut() -> bool, timeout: Duration, what: &str) {
    let deadline = Instant::now() + timeout;
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn open_reader(data: &TestDataDir) -> codedon_storage::db::ReadOnly {
    codedon_storage::db::ReadOnly::open(&data.path).expect("read the database")
}

const CARGO_PROJECT: &str =
    "[package]\nname = \"b5-gate\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
const PACKAGE_JSON: &str = r#"{"scripts":{"test":"node -e \"process.exit(0)\"","build":"tsc"}}"#;
const CUSTOM_TASKS: &str = r#"{"tasks":[
    {"id":"probe","label":"Probe","kind":"script","command":["b5-no-such-program"],
     "description":"a deliberate missing program; the body is the 202 job"},
    {"id":"escape","command":["true"],"cwd":"../outside"}
]}"#;

// ── tasks ───────────────────────────────────────────────────────────────────────────────────

#[test]
fn the_task_routes_detect_a_project_and_a_run_is_a_durable_job() {
    let fixture = Fixture::start(&[
        ("Cargo.toml", CARGO_PROJECT),
        ("package.json", PACKAGE_JSON),
        (".codedon/tasks.json", CUSTOM_TASKS),
    ]);

    // An unregistered (but well-formed) root is a typed 404, not an empty task list.
    let unknown = fixture.get("/v1/tasks?root=workspace:ws-00000000000000000000000000000000");
    assert_eq!(unknown.status, 404, "{}", unknown.text());
    assert_eq!(
        code(&unknown.json::<Value>().expect("json")),
        "workspace_not_found"
    );

    // The real detection: Cargo, Node and the custom manifest all contributed.
    let list = fixture.get(&format!("/v1/tasks?root={}", fixture.root_label()));
    assert_eq!(list.status, 200, "{}", list.text());
    let body = list.json::<Value>().expect("json");
    assert_eq!(body["root"], fixture.root_label());
    assert_eq!(body["root_kind"], "workspace");
    let tasks = body["tasks"].as_array().expect("tasks");
    let ids: Vec<&str> = tasks
        .iter()
        .filter_map(|task| task["id"].as_str())
        .collect();
    assert!(ids.contains(&"cargo:test"), "Cargo tasks: {ids:?}");
    assert!(ids.contains(&"node:test"), "Node tasks: {ids:?}");
    assert!(ids.contains(&"custom:probe"), "custom tasks: {ids:?}");
    let detected: Vec<&str> = body["detected_from"]
        .as_array()
        .expect("detected_from")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(detected.contains(&"Cargo.toml"), "{detected:?}");
    assert!(detected.contains(&"package.json"), "{detected:?}");
    // The escaping custom task is a warning, never a task.
    assert!(
        body["warnings"]
            .as_array()
            .expect("warnings")
            .iter()
            .any(|warning| warning
                .as_str()
                .is_some_and(|text| text.contains("outside the root"))),
        "{}",
        body["warnings"]
    );

    // An unknown task id is refused before any spawn.
    let unknown_task = fixture.post(
        "/v1/tasks/run",
        &json!({"root": fixture.root_label(), "task_id": "custom:missing", "args": []}),
    );
    assert_eq!(unknown_task.status, 404, "{}", unknown_task.text());
    assert_eq!(
        code(&unknown_task.json::<Value>().expect("json")),
        "task_not_found"
    );

    // The detected task runs as a normal B3 job (202 + the job row + the resolved plan).
    let started = fixture.post(
        "/v1/tasks/run",
        &json!({"root": fixture.root_label(), "task_id": "custom:probe", "args": []}),
    );
    assert_eq!(started.status, 202, "{}", started.text());
    let started = started.json::<Value>().expect("json");
    assert_eq!(started["task"]["id"], "custom:probe");
    assert_eq!(started["job"]["kind"], "task");
    let job_id = started["job"]["id"].as_str().expect("job id").to_string();
    assert!(
        started["job"]["phase"] == "queued" || started["job"]["phase"] == "running",
        "{}",
        started["job"]["phase"]
    );
    // The argv is the detected plan, exactly; the client only supplies argument values.
    assert_eq!(
        started["task"]["command"],
        json!(["b5-no-such-program"]),
        "{}",
        started["task"]["command"]
    );

    // It appears in the durable job list like every other B3 job.
    wait_until(
        || {
            let list = fixture.get("/v1/jobs?limit=50");
            list.json::<Value>()
                .ok()
                .and_then(|body| body["jobs"].as_array().cloned())
                .is_some_and(|jobs| {
                    jobs.iter()
                        .any(|job| job["id"].as_str() == Some(job_id.as_str()))
                })
        },
        Duration::from_secs(10),
        "the task job in /v1/jobs",
    );

    // Shut down cleanly, then prove the index rows and audit lines are durable in SQLite.
    let root_label = fixture.root_label();
    let mut engine = fixture.engine;
    engine.shutdown_if_running();
    let data = engine.take_data_dir();
    let reader = open_reader(&data);
    let task_runs = reader.task_runs(Some(&root_label), 10).expect("task runs");
    assert_eq!(task_runs.len(), 1, "{task_runs:?}");
    assert_eq!(task_runs[0].task_id, "custom:probe");
    assert_eq!(task_runs[0].job_id, job_id);
    let kinds = reader.audit_kinds().expect("audit");
    assert!(kinds.iter().any(|kind| kind == "task.run"), "{kinds:?}");
    // The detection cache/plan is not persisted as a second store: only the run index.
    assert!(!data.native().join("b5").exists(), "b5/state.json is gone");
}

// ── tools ───────────────────────────────────────────────────────────────────────────────────

#[test]
fn the_tool_cards_and_consent_are_durable_and_gate_mutating_actions() {
    let mut fixture = Fixture::start(&[("README.md", "# b5-gate\n")]);

    // The four cards, with the closed status/source vocabularies.
    let tools = fixture.get("/v1/tools");
    assert_eq!(tools.status, 200, "{}", tools.text());
    let body = tools.json::<Value>().expect("json");
    let cards = body["tools"].as_array().expect("tools");
    assert_eq!(cards.len(), 4, "{}", body["tools"]);
    let statuses = [
        "ready",
        "needs_build",
        "needs_install",
        "installed",
        "unavailable",
        "missing",
    ];
    let sources = ["env", "installed", "configured", "missing"];
    for card in cards {
        let status = card["status"].as_str().expect("status");
        let source = card["source"].as_str().expect("source");
        assert!(statuses.contains(&status), "status {status}");
        assert!(sources.contains(&source), "source {source}");
        // A card never claims a version detection did not prove: when the key is present it is a
        // string, and a `ready` card still may not have one (the tool did not answer --version).
        assert!(card.get("version").is_none_or(serde_json::Value::is_string));
        assert!(card["actions"].as_array().is_some());
    }
    let ids: Vec<&str> = cards
        .iter()
        .filter_map(|card| card["id"].as_str())
        .collect();
    for expected in ["floorplan", "rust-anything", "rea", "fmtmcp"] {
        assert!(ids.contains(&expected), "missing card {expected}: {ids:?}");
    }
    let rea = cards
        .iter()
        .find(|card| card["id"] == "rea")
        .expect("rea card");
    assert_eq!(rea["consent_granted"], false, "no grant by default");

    // Unknown tools are typed 404s.
    assert_eq!(fixture.get("/v1/tools/nope").status, 404);
    let missing = fixture.get("/v1/tools/nope");
    assert_eq!(
        code(&missing.json::<Value>().expect("json")),
        "tool_missing"
    );
    assert_eq!(
        fixture
            .post("/v1/tools/nope/run", &json!({"action": "install"}))
            .status,
        404
    );

    // The mutating tier is refused until the grant, and the grant itself is a typed action.
    let refused = fixture.post(
        "/v1/tools/rea/run",
        &json!({"action": "install", "wait": false}),
    );
    assert_eq!(refused.status, 422, "{}", refused.text());
    assert_eq!(
        code(&refused.json::<Value>().expect("json")),
        "tool_consent_required"
    );
    let bad_action = fixture.post(
        "/v1/tools/consent",
        &json!({"tool": "rea", "action": "allow"}),
    );
    assert_eq!(bad_action.status, 400);
    let unknown_tool = fixture.post(
        "/v1/tools/consent",
        &json!({"tool": "nope", "action": "grant"}),
    );
    assert_eq!(unknown_tool.status, 404);

    let granted = fixture.post(
        "/v1/tools/consent",
        &json!({"tool": "rea", "action": "grant"}),
    );
    assert_eq!(granted.status, 200, "{}", granted.text());
    let granted = granted.json::<Value>().expect("json");
    assert_eq!(granted["granted"], true);
    assert_eq!(granted["tier"], "mutating");
    // Granted but without the explicit confirm token: still a 409.
    let no_confirm = fixture.post(
        "/v1/tools/rea/run",
        &json!({"action": "install", "wait": false}),
    );
    assert_eq!(no_confirm.status, 409, "{}", no_confirm.text());
    assert_eq!(
        code(&no_confirm.json::<Value>().expect("json")),
        "confirmation_required"
    );

    // The grant survives a restart (migration 0003 is the store; no JSON file exists).
    let mut engine = fixture.engine;
    engine.shutdown_if_running();
    let data = engine.take_data_dir();
    assert!(!data.native().join("b5").exists(), "no b5/state.json");
    let restarted = EngineProcess::start(data);
    fixture.engine = restarted;
    fixture.token = fixture.engine.token();
    let cards = fixture.get("/v1/tools").json::<Value>().expect("json");
    let rea = cards["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .find(|card| card["id"] == "rea")
        .expect("rea card")
        .clone();
    assert_eq!(
        rea["consent_granted"], true,
        "the grant is durable across a restart: {rea}"
    );

    // Revoke, then prove the row + the audit lines in the database after a clean stop.
    let revoked = fixture.post(
        "/v1/tools/consent",
        &json!({"tool": "rea", "action": "revoke"}),
    );
    assert_eq!(revoked.status, 200);
    assert_eq!(revoked.json::<Value>().expect("json")["granted"], false);
    let mut engine = fixture.engine;
    engine.shutdown_if_running();
    let data = engine.take_data_dir();
    let reader = open_reader(&data);
    let consents = reader.tool_consents().expect("consents");
    assert_eq!(consents.get("rea"), Some(&false), "the revoke is durable");
    let kinds = reader.audit_kinds().expect("audit");
    assert!(
        kinds
            .iter()
            .filter(|kind| kind.as_str() == "tool.consent")
            .count()
            >= 2,
        "{kinds:?}"
    );
}

// ── convert + scan + recipes ───────────────────────────────────────────────────────────────

#[test]
fn the_convert_scan_and_recipe_routes_answer_their_typed_refusals() {
    let fixture = Fixture::start(&[
        ("README.md", "# b5-gate\n"),
        ("src/config.rs", "const X: i32 = 1;\n"),
    ]);

    // Convert: the filename rule and the 5 MiB cap are enforced before any sidecar work.
    let bad_name = fixture.post(
        "/v1/convert",
        &json!({
            "root": fixture.root_label(),
            "filename": "../escape.docx",
            "target": "md",
            "content_base64": "",
        }),
    );
    assert_eq!(bad_name.status, 422, "{}", bad_name.text());
    assert_eq!(
        code(&bad_name.json::<Value>().expect("json")),
        "convert_invalid_input"
    );
    let bad_target = fixture.post(
        "/v1/convert",
        &json!({
            "root": fixture.root_label(),
            "filename": "report.docx",
            "target": "pdf",
            "content_base64": "",
        }),
    );
    assert_eq!(bad_target.status, 422);
    // 5 MiB + 1 decoded byte is a 413, and the base64 is checked after decoding.
    let oversized = base64_engine().encode(vec![0u8; 5 * 1024 * 1024 + 1]);
    let too_large = fixture.post(
        "/v1/convert",
        &json!({
            "root": fixture.root_label(),
            "filename": "report.docx",
            "target": "md",
            "content_base64": oversized,
        }),
    );
    assert_eq!(too_large.status, 413, "{}", too_large.text());
    assert_eq!(
        code(&too_large.json::<Value>().expect("json")),
        "conversion_too_large"
    );
    // A valid request with no staged sidecar is the honest tool_missing (never a fake success).
    let no_sidecar = fixture.post(
        "/v1/convert",
        &json!({
            "root": fixture.root_label(),
            "filename": "report.md",
            "target": "html",
            "content_base64": base64_engine().encode(b"# hello\n"),
        }),
    );
    assert_eq!(no_sidecar.status, 404, "{}", no_sidecar.text());
    assert_eq!(
        code(&no_sidecar.json::<Value>().expect("json")),
        "tool_missing"
    );

    // The capability document is the server's, and it says which tools and targets exist even
    // when the sidecar is not built.
    let capabilities = fixture.get("/v1/convert/capabilities");
    assert_eq!(capabilities.status, 200, "{}", capabilities.text());
    let capabilities = capabilities.json::<Value>().expect("json");
    assert_eq!(capabilities["available"], false);
    let targets: Vec<&str> = capabilities["targets"]
        .as_array()
        .expect("targets")
        .iter()
        .filter_map(|target| target["id"].as_str())
        .collect();
    assert_eq!(targets, vec!["md", "txt", "html"]);
    assert_eq!(capabilities["tools"].as_array().expect("tools").len(), 5);

    // The scan finds credential-shaped content and never returns the matched text.
    let token = ["AKIA", "IOSFODNN7EXAMPLE"].concat();
    std::fs::write(
        fixture.root.join("src/bad.ts"),
        format!("const k = \"{token}\";\n"),
    )
    .expect("seed secret");
    let scan = fixture.get(&format!("/v1/security/scan?root={}", fixture.root_label()));
    assert_eq!(scan.status, 200, "{}", scan.text());
    let scan_text = scan.text();
    assert!(
        !scan_text.contains(&token),
        "the scan response carried the secret"
    );
    let scan = serde_json::from_str::<Value>(&scan_text).expect("json");
    assert!(scan["total"].as_u64().unwrap_or(0) >= 1, "{scan}");
    let finding = &scan["findings"].as_array().expect("findings")[0];
    assert_eq!(finding["path"], "src/bad.ts");
    assert!(
        finding["rule"]
            .as_str()
            .is_some_and(|rule| !rule.is_empty())
    );
    assert!(finding["line"].as_u64().is_some_and(|line| line >= 1));
    // The POST form is the same operation.
    let scan_post = fixture.post("/v1/security/scan", &json!({"root": fixture.root_label()}));
    assert_eq!(scan_post.status, 200, "{}", scan_post.text());

    // Recipes: no library root is configured, so the list is honestly empty and the note says so.
    let recipes = fixture.get("/v1/recipes");
    assert_eq!(recipes.status, 200, "{}", recipes.text());
    let recipes = recipes.json::<Value>().expect("json");
    assert_eq!(recipes["root_configured"], false);
    assert_eq!(recipes["recipes"].as_array().expect("recipes").len(), 0);
    assert!(
        recipes["note"]
            .as_str()
            .is_some_and(|note| note.contains("library root")),
        "{recipes}"
    );
    // A run needs the consent token first, then the recipe-not-found refusal.
    let no_confirm = fixture.post("/v1/recipes/nope/run", &json!({}));
    assert_eq!(no_confirm.status, 409, "{}", no_confirm.text());
    let unknown = fixture.post(
        "/v1/recipes/nope/run",
        &json!({"confirm": "call", "allow_network": false}),
    );
    assert_eq!(unknown.status, 404, "{}", unknown.text());
    assert_eq!(
        code(&unknown.json::<Value>().expect("json")),
        "recipe_not_found"
    );
    assert_eq!(fixture.get("/v1/recipes/nope").status, 404);

    // The audit kinds the B5 routes owe are present, and none carries content.
    let mut engine = fixture.engine;
    engine.shutdown_if_running();
    let data = engine.take_data_dir();
    let reader = open_reader(&data);
    let kinds = reader.audit_kinds().expect("audit");
    assert!(
        kinds.iter().any(|kind| kind == "security.scan"),
        "security.scan audit: {kinds:?}"
    );
}

/// A base64 encoder without an engine-side import in the test (the API uses the standard alphabet).
fn base64_engine() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::STANDARD
}

// ── the error vocabulary ───────────────────────────────────────────────────────────────────

#[test]
fn the_b5_route_matrix_answers_typed_codes() {
    let fixture = Fixture::start(&[("README.md", "# b5-gate\n")]);
    // A GET on a POST-only route is a method/routing refusal, not a panic.
    let wrong_method = fixture.get("/v1/tools/consent");
    assert!(
        matches!(wrong_method.status, 404 | 405),
        "{}",
        wrong_method.status
    );
    // Missing required query/body fields are typed 400s.
    let no_root = fixture.get("/v1/tasks");
    assert_eq!(no_root.status, 400, "{}", no_root.text());
    assert_eq!(
        code(&no_root.json::<Value>().expect("json")),
        "invalid_query"
    );
    let no_body = fixture.api(
        HttpRequest::post("/v1/tasks/run")
            .with_header("Content-Type", "application/json")
            .with_body(b"{}".to_vec()),
    );
    assert_eq!(no_body.status, 400, "{}", no_body.text());
    // The typed errors the contract closes over are the API's own values (no ad-hoc strings).
    assert_eq!(
        ErrorCode::ToolConsentRequired.as_str(),
        "tool_consent_required"
    );
    assert_eq!(
        ErrorCode::ConversionTooLarge.as_str(),
        "conversion_too_large"
    );
    assert_eq!(ErrorCode::TaskNotFound.as_str(), "task_not_found");
    assert_eq!(ErrorCode::RecipeNotFound.as_str(), "recipe_not_found");
    // `.codedon/tasks.json` does not exist here: an empty project is an empty task list.
    let empty = fixture.get(&format!("/v1/tasks?root={}", fixture.root_label()));
    assert_eq!(empty.status, 200, "{}", empty.text());
    assert_eq!(
        empty.json::<Value>().expect("json")["tasks"]
            .as_array()
            .expect("tasks")
            .len(),
        0
    );
    let mut engine = fixture.engine;
    engine.shutdown_if_running();
}

// ── real sidecar (the convert end-to-end proof) ─────────────────────────────────────────────

/// The repository's own fmtmcp build, when this host has one (the sidecar is not shipped).
fn fmtmcp_binary() -> Option<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent()?.parent()?;
    for profile in ["release", "debug"] {
        let candidate = root
            .join("tools")
            .join("fmt")
            .join("target")
            .join(profile)
            .join("fmtmcp.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
        let unix = root
            .join("tools")
            .join("fmt")
            .join("target")
            .join(profile)
            .join("fmtmcp");
        if unix.is_file() {
            return Some(unix);
        }
    }
    None
}

#[test]
fn the_convert_route_runs_the_real_fmtmcp_sidecar_when_it_is_built() {
    let Some(sidecar) = fmtmcp_binary() else {
        eprintln!("[skip] no fmtmcp build under tools/fmt/target; the sidecar is not shipped");
        return;
    };
    let sidecar = sidecar.to_string_lossy().to_string();
    let fixture = Fixture::start_with_env(
        &[("README.md", "# b5-gate\n")],
        &[("CODEDON_FMTMCP_BIN", sidecar.as_str())],
    );

    // The capability document is the real server's: five tools, three targets, available.
    let capabilities = fixture.get("/v1/convert/capabilities");
    assert_eq!(capabilities.status, 200, "{}", capabilities.text());
    let capabilities = capabilities.json::<Value>().expect("json");
    assert_eq!(
        capabilities["available"], true,
        "the sidecar must answer its capability probe: {capabilities}"
    );
    assert_eq!(capabilities["tools"].as_array().expect("tools").len(), 5);

    // A real conversion through the real process: markdown bytes in, HTML out.
    let response = fixture.post(
        "/v1/convert",
        &json!({
            "root": fixture.root_label(),
            "filename": "report.md",
            "target": "html",
            "content_base64": base64_engine().encode(b"# Hello\n\nA paragraph.\n"),
        }),
    );
    assert_eq!(response.status, 200, "{}", response.text());
    let body = response.json::<Value>().expect("json");
    assert_eq!(body["ok"], true, "{body}");
    assert_eq!(body["target"], "html");
    assert_eq!(body["filename"], "report.html");
    let content = body["content"].as_str().expect("content");
    assert!(content.contains("Hello"), "converted content: {content}");
    assert_eq!(body["server_version"], "2.0.0");
    let mut engine = fixture.engine;
    engine.shutdown_if_running();
    // The conversion is audited like every other B5 action.
    let data = engine.take_data_dir();
    let reader = open_reader(&data);
    let kinds = reader.audit_kinds().expect("audit");
    assert!(
        kinds.iter().any(|kind| kind == "tool.convert"),
        "the conversion audit line: {kinds:?}"
    );
}

// ── performance (G-B5-21) ───────────────────────────────────────────────────────────────────

#[test]
fn the_warm_task_and_tool_routes_meet_the_latency_budget() {
    let fixture = Fixture::start(&[
        ("Cargo.toml", CARGO_PROJECT),
        ("package.json", PACKAGE_JSON),
    ]);
    let tasks_path = format!("/v1/tasks?root={}", fixture.root_label());

    let started = Instant::now();
    let cold_tasks = fixture.get(&tasks_path);
    let cold_tasks_ms = started.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(cold_tasks.status, 200, "{}", cold_tasks.text());

    let started = Instant::now();
    let cold_tools = fixture.get("/v1/tools");
    let cold_tools_ms = started.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(cold_tools.status, 200, "{}", cold_tools.text());

    // Warm: the 30 s cache answers, so this is the route + JSON projection, not detection.
    let mut warm_tasks = 0.0_f64;
    let mut warm_tools = 0.0_f64;
    let iterations = 10;
    for _ in 0..iterations {
        let started = Instant::now();
        let response = fixture.get(&tasks_path);
        warm_tasks += started.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(response.status, 200);
        let started = Instant::now();
        let response = fixture.get("/v1/tools");
        warm_tools += started.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(response.status, 200);
    }
    let warm_tasks_ms = warm_tasks / f64::from(iterations);
    let warm_tools_ms = warm_tools / f64::from(iterations);
    eprintln!(
        "[gate] B5 latency (real codedond, debug build, real loopback): \
         cold tasks {cold_tasks_ms:.1} ms, cold tools {cold_tools_ms:.1} ms, \
         warm tasks {warm_tasks_ms:.2} ms, warm tools {warm_tools_ms:.2} ms (n={iterations})"
    );
    // The budget: a warm read is a cache hit plus a small JSON body, so tens of milliseconds is
    // already an order of magnitude of headroom. A regression that re-runs detection fails here.
    assert!(
        warm_tasks_ms < 250.0,
        "warm GET /v1/tasks averaged {warm_tasks_ms:.1} ms"
    );
    assert!(
        warm_tools_ms < 250.0,
        "warm GET /v1/tools averaged {warm_tools_ms:.1} ms"
    );
    let mut engine = fixture.engine;
    engine.shutdown_if_running();
}
