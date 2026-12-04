//! Phase B3 gap gate: the workflow `route` executors that need another phase's store.
//!
//! `receipt.seal` and `library.verify` were allowlisted by the `workflow/2` format but reported
//! `skipped` because the engine had no receipt/session context. This gate proves, over the real
//! compiled binary and real stores, that:
//!
//! * `receipt.seal` creates and seals a `receipt/2` through the B2 store, signs it with the store's
//!   minisign key and writes a signed DSSE envelope; the sealed digest is in the run timeline and
//!   the run's `workflow-receipt/1`; a second seal step returns the same receipt (idempotent);
//! * `library.verify` runs the B1 verification over the configured root/entry set, fails on
//!   problems, and refuses (typed) when the library or an entry is missing;
//! * a run with no receipt inputs is a typed `receipt_inputs_missing` refusal, never a fake pass;
//! * a running run can be cancelled and settles `cancelled` (the cooperative-cancel handle);
//! * the run/step frames are on the SSE replay.

mod support;

use std::time::{Duration, Instant};

use codedon_model::AbsolutePath;
use codedond::client::{HttpRequest, HttpResponse};
use codedond::token::SecretToken;
use serde_json::{Value, json};
use support::library_fixture::LibraryFixture;
use support::{EngineProcess, TestDataDir, authenticated, request as send_request};

/// A workspace registered with a running engine that carries `definitions`.
struct Fixture {
    engine: EngineProcess,
    _workspace: tempfile::TempDir,
    workspace_id: String,
    token: SecretToken,
    _library: Option<LibraryFixture>,
}

impl Fixture {
    fn start(definitions: &[(&str, Value)], library: Option<LibraryFixture>) -> Self {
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
        std::fs::create_dir_all(workspace.path().join("src")).expect("src");
        std::fs::write(workspace.path().join("src/main.rs"), "fn main() {}\n").expect("main.rs");
        // A Cargo project so the B2 receipt store can plan at least one check for the draft (B2
        // refuses a draft with neither a planned check nor a settled turn).
        std::fs::write(
            workspace.path().join("Cargo.toml"),
            "[package]\nname = \"workflow-routes-gate\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .expect("Cargo.toml");
        let root = workspace.path().to_path_buf();
        let library_env = library
            .as_ref()
            .map(|library| ("CODEDON_LIBRARY_ROOT".to_string(), library.env_value()));
        let extra: Vec<(&str, &str)> = library_env
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        let engine = EngineProcess::spawn(data, &extra, false);
        let token = engine.token();
        let path = AbsolutePath::parse_host(&root.to_string_lossy()).expect("absolute root");
        let mut this = Self {
            engine,
            _workspace: workspace,
            workspace_id: String::new(),
            token,
            _library: library,
        };
        let response = this.post(
            "/v1/workspaces",
            &json!({"path": path.as_str(), "name": "workflow-routes", "trust": true}),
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

    fn data(&self) -> &TestDataDir {
        &self.engine.data_dir
    }

    /// Create a key through the real key routes and trust it (the seal needs a trusted signer).
    fn create_trusted_key(&self) -> String {
        let generated = self.post("/v1/receipts/keys", &json!({"label": "workflow gate"}));
        assert_eq!(generated.status, 200, "keys: {}", generated.text());
        let key = generated.json::<Value>().expect("key json");
        let key_id = key["key"]["key_id"].as_str().expect("key id").to_string();
        let trusted = self.post(
            &format!("/v1/receipts/keys/{key_id}/trust"),
            &json!({"trusted": true}),
        );
        assert_eq!(trusted.status, 200, "trust: {}", trusted.text());
        key_id
    }

    /// Start a definition and return the run id.
    fn start_run(&self, workflow: &str, inputs: Value) -> String {
        let response = self.post(
            &format!("/v1/workflows/{workflow}/run"),
            &json!({
                "root": self.workspace_id,
                "inputs": inputs,
                "confirmed": true,
            }),
        );
        assert_eq!(response.status, 202, "run start: {}", response.text());
        response.json::<Value>().expect("run json")["run"]["id"]
            .as_str()
            .expect("run id")
            .to_string()
    }

    fn run_view(&self, run_id: &str) -> Value {
        let response = self.get(&format!("/v1/workflows/runs/{run_id}"));
        assert_eq!(response.status, 200, "run view: {}", response.text());
        response.json::<Value>().expect("run view json")
    }

    fn wait_run(&self, run_id: &str, timeout: Duration) -> Value {
        let deadline = Instant::now() + timeout;
        loop {
            let run = self.run_view(run_id);
            let status = run["status"].as_str().unwrap_or_default();
            if ["succeeded", "failed", "cancelled", "interrupted"].contains(&status) {
                return run;
            }
            assert!(
                Instant::now() < deadline,
                "run did not settle within {timeout:?}: {run}"
            );
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

fn step<'a>(run: &'a Value, id: &str) -> &'a Value {
    run["steps"]
        .as_array()
        .expect("steps")
        .iter()
        .find(|step| step["id"].as_str() == Some(id))
        .unwrap_or_else(|| panic!("no step {id} in {run}"))
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let mut out = String::with_capacity(64);
    for byte in hasher.finalize() {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn claim_text() -> String {
    serde_json::json!({
        "outcome": "the workflow run's named library entry is intact",
        "kind": "behaviour",
        "truth_condition": "the library entry's payload hashes match the catalog",
        "does": ["checks the named library entry"],
        "does_not": ["proves the run's own child processes"],
        "required_checks": []
    })
    .to_string()
}

fn route_workflow() -> Value {
    json!({
        "schema": "workflow/2",
        "id": "route-exec",
        "name": "Route executors",
        "inputs": [
            {"id": "root", "type": "root", "required": true},
            {"id": "key_id", "type": "string"}
        ],
        "steps": [
            {
                "id": "seal",
                "kind": "route",
                "resume": "safe",
                "route": {
                    "id": "receipt.seal",
                    "args": {"claim": claim_text(), "key_id": "{{inputs.key_id}}"}
                }
            },
            {
                "id": "verify",
                "kind": "route",
                "needs": ["seal"],
                "route": {"id": "library.verify", "args": {"entries": "alpha-crate"}}
            }
        ]
    })
}

/// Two seal steps in one run prove the owned receipt context is idempotent.
fn double_seal_workflow() -> Value {
    json!({
        "schema": "workflow/2",
        "id": "double-seal",
        "name": "Double seal",
        "inputs": [{"id": "root", "type": "root", "required": true}],
        "steps": [
            {
                "id": "seal_one",
                "kind": "route",
                "resume": "safe",
                "route": {"id": "receipt.seal", "args": {"claim": claim_text()}}
            },
            {
                "id": "seal_two",
                "kind": "route",
                "needs": ["seal_one"],
                "resume": "safe",
                "route": {"id": "receipt.seal", "args": {"claim": claim_text()}}
            }
        ]
    })
}

fn refusal_workflow() -> Value {
    json!({
        "schema": "workflow/2",
        "id": "refuse",
        "name": "Refusals",
        "inputs": [{"id": "root", "type": "root", "required": true}],
        "steps": [
            {"id": "seal_no_inputs", "kind": "route", "route": {"id": "receipt.seal"}},
            {
                "id": "verify_unknown",
                "kind": "route",
                "needs": ["seal_no_inputs"],
                "route": {"id": "library.verify", "args": {"entries": "no-such-entry"}}
            }
        ]
    })
}

fn library_only_workflow() -> Value {
    json!({
        "schema": "workflow/2",
        "id": "verify-only",
        "name": "Verify only",
        "inputs": [{"id": "root", "type": "root", "required": true}],
        "steps": [
            {"id": "verify", "kind": "route", "route": {"id": "library.verify", "args": {"entries": "alpha-crate"}}}
        ]
    })
}

fn sleep_argv() -> Vec<String> {
    if cfg!(windows) {
        vec!["ping".into(), "-n".into(), "30".into(), "127.0.0.1".into()]
    } else {
        vec!["sleep".into(), "30".into()]
    }
}

fn cancel_workflow() -> Value {
    json!({
        "schema": "workflow/2",
        "id": "cancel-me",
        "name": "Cancel me",
        "inputs": [{"id": "root", "type": "root", "required": true}],
        "steps": [
            {
                "id": "wait",
                "kind": "command",
                "command": {"argv": sleep_argv()}
            },
            {
                "id": "seal_after",
                "kind": "route",
                "needs": ["wait"],
                "route": {"id": "receipt.seal"}
            }
        ]
    })
}

/// Seal, pause on a gate, then finish: a restart/resume must not re-seal the receipt.
fn seal_gate_workflow() -> Value {
    json!({
        "schema": "workflow/2",
        "id": "seal-gate",
        "name": "Seal then gate",
        "inputs": [{"id": "root", "type": "root", "required": true}],
        "steps": [
            {
                "id": "seal",
                "kind": "route",
                "resume": "safe",
                "route": {"id": "receipt.seal", "args": {"claim": claim_text()}}
            },
            {
                "id": "review",
                "kind": "gate",
                "needs": ["seal"],
                "gate": {"prompt": "Continue after sealing?", "ttl_s": 3600}
            },
            {
                "id": "note",
                "kind": "notify",
                "needs": ["review"],
                "resume": "safe",
                "notify": {
                    "render": "summary",
                    "path": "summary.md",
                    "sources": {"seal": "{{steps.seal.result}}"}
                }
            }
        ]
    })
}

/// A gate whose TTL is one second, for the expired-gate honesty case.
fn expiring_gate_workflow() -> Value {
    json!({
        "schema": "workflow/2",
        "id": "expire-gate",
        "name": "Expiring gate",
        "inputs": [{"id": "root", "type": "root", "required": true}],
        "steps": [
            {
                "id": "review",
                "kind": "gate",
                "gate": {"prompt": "Decide quickly", "ttl_s": 1}
            },
            {
                "id": "after",
                "kind": "notify",
                "needs": ["review"],
                "notify": {"render": "summary", "path": "summary.md", "sources": {}}
            }
        ]
    })
}

#[test]
fn receipt_seal_and_library_verify_execute_through_the_real_stores() {
    let library = LibraryFixture::build();
    let fixture = Fixture::start(
        &[
            ("route-exec", route_workflow()),
            ("double-seal", double_seal_workflow()),
        ],
        Some(library),
    );
    let key_id = fixture.create_trusted_key();

    let run_id = fixture.start_run("route-exec", json!({"key_id": key_id}));
    let run = fixture.wait_run(&run_id, Duration::from_secs(60));
    assert_eq!(
        run["status"].as_str(),
        Some("succeeded"),
        "run: {run}\nerror: {}",
        run["error"]
    );

    // ── receipt.seal executed (not skipped), sealed and signed through B2 ──────────────
    let seal = step(&run, "seal");
    assert_eq!(seal["status"].as_str(), Some("succeeded"), "seal: {seal}");
    let seal_result = &seal["result"];
    let receipt_id = seal_result["receipt_id"].as_str().expect("receipt id");
    assert_eq!(
        seal_result["state"].as_str(),
        Some("sealed"),
        "seal result: {seal_result}"
    );
    let sealed_digest = seal_result["sealed_digest"]
        .as_str()
        .expect("sealed digest");
    assert_eq!(sealed_digest.len(), 64, "digest: {sealed_digest}");
    assert_eq!(
        seal_result["signing"]["signed"].as_bool(),
        Some(true),
        "signing: {seal_result}"
    );
    assert_eq!(
        seal_result["signing"]["signature_valid"].as_bool(),
        Some(true)
    );
    assert_eq!(seal_result["signing"]["trusted"].as_bool(), Some(true));
    assert_eq!(seal_result["dsse"]["signed"].as_bool(), Some(true));
    assert_eq!(
        seal_result["idempotent"].as_bool(),
        Some(false),
        "the first seal is not a replay"
    );

    // The B2 document on disk is sealed and signed (the real store, not a run-local file).
    let receipt_path = fixture
        .data()
        .native()
        .join("receipts")
        .join(format!("{receipt_id}.json"));
    let receipt_bytes = std::fs::read(&receipt_path).expect("stored receipt");
    assert_eq!(
        sha256_hex(&receipt_bytes),
        sealed_digest,
        "the run records the stored receipt's exact digest"
    );
    let receipt: Value = serde_json::from_slice(&receipt_bytes).expect("receipt json");
    assert_eq!(receipt["schema"].as_str(), Some("codedon.dev/receipt/2"));
    assert!(!receipt["sealed"].is_null(), "the receipt is sealed");
    assert_eq!(receipt["signing"]["profile"].as_str(), Some("minisign"));
    assert_eq!(receipt["signing"]["status"].as_str(), Some("signed"));
    assert!(
        receipt["signing"]["signature_b64"].is_string(),
        "the receipt carries its minisign signature"
    );

    // The signed DSSE envelope is written beside the run, and its bytes hash to the recorded digest.
    let run_dir = fixture.data().native().join("workflows").join(&run_id);
    let dsse_path = run_dir.join("receipt.dsse.json");
    let dsse_bytes = std::fs::read(&dsse_path).expect("dsse envelope");
    assert_eq!(
        sha256_hex(&dsse_bytes),
        seal_result["dsse"]["digest"].as_str().expect("dsse digest")
    );
    let dsse: Value = serde_json::from_slice(&dsse_bytes).expect("dsse json");
    assert!(
        dsse["signatures"]
            .as_array()
            .is_some_and(|signatures| !signatures.is_empty()),
        "dsse: {dsse}"
    );
    let context: Value = serde_json::from_slice(
        &std::fs::read(run_dir.join("receipt-context.json")).expect("receipt context"),
    )
    .expect("context json");
    assert_eq!(context["state"].as_str(), Some("sealed"));
    assert_eq!(context["sealed_digest"].as_str(), Some(sealed_digest));
    assert_eq!(context["receipt_id"].as_str(), Some(receipt_id));

    // ── library.verify executed (not skipped), bounded and honest ──────────────────────
    let verify = step(&run, "verify");
    assert_eq!(
        verify["status"].as_str(),
        Some("succeeded"),
        "verify: {verify}"
    );
    let verify_result = &verify["result"];
    assert_eq!(verify_result["route"].as_str(), Some("library.verify"));
    assert_eq!(verify_result["ok"].as_bool(), Some(true), "{verify_result}");
    assert_eq!(verify_result["entries"].as_u64(), Some(1));
    assert_eq!(verify_result["files"].as_u64(), Some(1));
    assert_eq!(verify_result["problem_count"].as_u64(), Some(0));
    assert!(
        verify_result["problems"]
            .as_array()
            .is_some_and(Vec::is_empty)
    );
    assert_eq!(
        verify_result["catalog_digest"]
            .as_str()
            .expect("catalog digest")
            .len(),
        64
    );

    // ── the run's own workflow-receipt/1 carries the executed results ──────────────────
    let workflow_receipt: Value = serde_json::from_slice(
        &std::fs::read(run_dir.join("receipt.json")).expect("workflow receipt"),
    )
    .expect("workflow receipt json");
    assert_eq!(
        workflow_receipt["schema"].as_str(),
        Some("workflow-receipt/1")
    );
    let receipt_seal = workflow_receipt["steps"]
        .as_array()
        .expect("steps")
        .iter()
        .find(|step| step["id"].as_str() == Some("seal"))
        .expect("seal step in the receipt");
    assert_eq!(
        receipt_seal["result"]["receipt_id"].as_str(),
        Some(receipt_id)
    );
    let receipt_verify = workflow_receipt["steps"]
        .as_array()
        .expect("steps")
        .iter()
        .find(|step| step["id"].as_str() == Some("verify"))
        .expect("verify step in the receipt");
    assert_eq!(receipt_verify["result"]["problem_count"].as_u64(), Some(0));

    // ── the run/step frames are on the SSE replay ──────────────────────────────────────
    let replay = fixture
        .get("/v1/events/replay?types=workflow.run&limit=200")
        .json::<Value>()
        .expect("replay json");
    let events = replay["events"].as_array().expect("events");
    let step_frames: Vec<&Value> = events
        .iter()
        .filter(|event| event["payload"]["run"].as_str() == Some(run_id.as_str()))
        .filter(|event| {
            matches!(
                event["payload"]["step"].as_str(),
                Some("seal") | Some("verify")
            )
        })
        .collect();
    assert!(
        step_frames.len() >= 4,
        "expected begin+settle frames for both route steps, got {}",
        step_frames.len()
    );
    assert!(
        step_frames
            .iter()
            .any(|event| event["payload"]["step"].as_str() == Some("seal")
                && event["payload"]["status"].as_str() == Some("running")),
        "the seal step frame: {step_frames:?}"
    );

    // ── idempotency: a second receipt.seal step returns the same sealed receipt ────────
    let second_run_id = fixture.start_run("double-seal", json!({}));
    let second = fixture.wait_run(&second_run_id, Duration::from_secs(60));
    assert_eq!(
        second["status"].as_str(),
        Some("succeeded"),
        "second run: {second}\nerror: {}",
        second["error"]
    );
    let one = step(&second, "seal_one");
    let two = step(&second, "seal_two");
    assert_eq!(one["status"].as_str(), Some("succeeded"), "{one}");
    assert_eq!(two["status"].as_str(), Some("succeeded"), "{two}");
    assert_eq!(
        one["result"]["receipt_id"].as_str(),
        two["result"]["receipt_id"].as_str(),
        "a second seal step reuses the run's receipt"
    );
    assert_eq!(
        one["result"]["sealed_digest"].as_str(),
        two["result"]["sealed_digest"].as_str()
    );
    assert_eq!(two["result"]["idempotent"].as_bool(), Some(true));
    assert_eq!(
        one["result"]["idempotent"].as_bool(),
        Some(false),
        "the run's first seal created the receipt"
    );
}

#[test]
fn route_executor_refusals_are_typed_and_never_skipped_success() {
    // No signing key yet: the library-only definition has no receipt step; the refusal test needs a
    // run whose seal step refuses on its *inputs* before any key lookup.
    let fixture = Fixture::start(&[("refuse", refusal_workflow())], None);
    let run_id = fixture.start_run("refuse", json!({}));
    let run = fixture.wait_run(&run_id, Duration::from_secs(30));
    assert_eq!(run["status"].as_str(), Some("failed"), "run: {run}");
    let seal = step(&run, "seal_no_inputs");
    assert_eq!(
        seal["status"].as_str(),
        Some("failed"),
        "a required refusal fails the run: {seal}"
    );
    assert_eq!(
        seal["result"]["code"].as_str(),
        Some("receipt_inputs_missing"),
        "seal: {seal}"
    );
    assert_eq!(seal["result"]["refused"].as_bool(), Some(true));
    assert!(
        seal["note"]
            .as_str()
            .is_some_and(|note| note.contains("receipt inputs")),
        "seal note: {seal}"
    );
    // The run stopped at the refusal; the library step never ran and is not "skipped".
    let verify = step(&run, "verify_unknown");
    assert_eq!(verify["status"].as_str(), Some("pending"), "{verify}");

    // A library step with no configured root refuses with a typed code (it never reports a pass).
    let unconfigured = Fixture::start(&[("verify-only", library_only_workflow())], None);
    let run_id = unconfigured.start_run("verify-only", json!({}));
    let run = unconfigured.wait_run(&run_id, Duration::from_secs(30));
    assert_eq!(run["status"].as_str(), Some("failed"), "run: {run}");
    let verify = step(&run, "verify");
    assert_eq!(
        verify["result"]["code"].as_str(),
        Some("library_not_configured"),
        "verify: {verify}"
    );

    // A configured library + unknown entry is a typed refusal too.
    let unknown_entry = json!({
        "schema": "workflow/2",
        "id": "unknown-entry",
        "name": "Unknown entry",
        "inputs": [{"id": "root", "type": "root", "required": true}],
        "steps": [
            {"id": "verify", "kind": "route",
             "route": {"id": "library.verify", "args": {"entries": "no-such-entry"}}}
        ]
    });
    let typed = Fixture::start(
        &[("unknown-entry", unknown_entry)],
        Some(LibraryFixture::build()),
    );
    let run_id = typed.start_run("unknown-entry", json!({}));
    let run = typed.wait_run(&run_id, Duration::from_secs(30));
    let verify = step(&run, "verify");
    assert_eq!(
        verify["result"]["code"].as_str(),
        Some("library_unknown_entry"),
        "verify: {verify}"
    );

    // A claim with no trusted signing key refuses before anything is sealed (no unsigned fake seal).
    let seal_claim = json!({
        "schema": "workflow/2",
        "id": "seal-claim",
        "name": "Seal a claim",
        "inputs": [{"id": "root", "type": "root", "required": true}],
        "steps": [
            {"id": "seal", "kind": "route",
             "route": {"id": "receipt.seal", "args": {"claim": claim_text()}}}
        ]
    });
    let unsigned = Fixture::start(&[("seal-claim", seal_claim)], Some(LibraryFixture::build()));
    let run_id = unsigned.start_run("seal-claim", json!({}));
    let run = unsigned.wait_run(&run_id, Duration::from_secs(30));
    let seal = step(&run, "seal");
    assert_eq!(
        seal["result"]["code"].as_str(),
        Some("receipt_signing_key_missing"),
        "seal: {seal}"
    );
    assert!(
        !unsigned
            .data()
            .native()
            .join("receipts")
            .read_dir()
            .map(|mut entries| entries.next().is_some())
            .unwrap_or(false),
        "a refused seal creates no receipt"
    );
}

#[test]
fn a_resumed_run_reuses_the_sealed_receipt_after_a_restart() {
    let library = LibraryFixture::build();
    let mut fixture = Fixture::start(&[("seal-gate", seal_gate_workflow())], Some(library));
    let key_id = fixture.create_trusted_key();
    let run_id = fixture.start_run("seal-gate", json!({"key_id": key_id}));

    let deadline = Instant::now() + Duration::from_secs(30);
    let paused = loop {
        let run = fixture.run_view(&run_id);
        if run["status"].as_str() == Some("awaiting_gate") {
            break run;
        }
        assert!(
            Instant::now() < deadline,
            "the run never paused at its gate: {run}"
        );
        std::thread::sleep(Duration::from_millis(25));
    };
    let receipt_id = step(&paused, "seal")["result"]["receipt_id"]
        .as_str()
        .expect("receipt id")
        .to_string();
    let sealed_digest = step(&paused, "seal")["result"]["sealed_digest"]
        .as_str()
        .expect("sealed digest")
        .to_string();
    let receipts_dir = fixture.data().native().join("receipts");
    let before = std::fs::read_dir(&receipts_dir)
        .map(|entries| entries.count())
        .unwrap_or(0);

    // Kill the engine without a shutdown, restart it on the same data directory: the run becomes
    // `interrupted` and the pending gate stays durable.
    fixture.engine.child.kill().expect("kill engine");
    fixture.engine.child.wait().expect("reap engine");
    let data = fixture.engine.take_data_dir();
    let restarted = EngineProcess::start(data);
    let mut fixture = Fixture {
        engine: restarted,
        ..fixture
    };
    fixture.token = fixture.engine.token();
    let interrupted = fixture.run_view(&run_id);
    assert_eq!(
        interrupted["status"].as_str(),
        Some("interrupted"),
        "run after restart: {interrupted}"
    );

    // Resume is allowed (the unfinished steps are the gate and a `resume:"safe"` notify): the
    // sealed receipt step stays settled with the same id/digest — it is never executed again.
    let resume = fixture.post(
        &format!("/v1/workflows/runs/{run_id}/resume"),
        &json!({"restart": false}),
    );
    assert_eq!(resume.status, 202, "resume: {}", resume.text());
    // The run re-enters the same durable gate.
    let deadline = Instant::now() + Duration::from_secs(30);
    let reentered = loop {
        let run = fixture.run_view(&run_id);
        if run["status"].as_str() == Some("awaiting_gate") {
            break run;
        }
        assert!(
            Instant::now() < deadline,
            "the resumed run never re-entered its gate: {run}"
        );
        std::thread::sleep(Duration::from_millis(25));
    };
    assert_eq!(
        step(&reentered, "seal")["status"].as_str(),
        Some("succeeded")
    );
    assert_eq!(
        step(&reentered, "seal")["result"]["receipt_id"].as_str(),
        Some(receipt_id.as_str())
    );
    assert_eq!(
        step(&reentered, "seal")["result"]["sealed_digest"].as_str(),
        Some(sealed_digest.as_str())
    );
    let after = std::fs::read_dir(&receipts_dir)
        .map(|entries| entries.count())
        .unwrap_or(0);
    assert_eq!(
        after, before,
        "a resumed run does not mint a second receipt"
    );

    // Approve the re-entered gate: the note step runs and the run succeeds.
    let approved = fixture.post(
        &format!("/v1/workflows/runs/{run_id}/gates/review"),
        &json!({"approve": true}),
    );
    assert_eq!(approved.status, 200, "approve: {}", approved.text());
    let run = fixture.wait_run(&run_id, Duration::from_secs(30));
    assert_eq!(run["status"].as_str(), Some("succeeded"), "run: {run}");
    assert_eq!(step(&run, "note")["status"].as_str(), Some("succeeded"));
    assert_eq!(
        step(&run, "seal")["result"]["sealed_digest"].as_str(),
        Some(sealed_digest.as_str()),
        "the revisited timeline still names the one sealed receipt"
    );
}

#[test]
fn an_expired_gate_fails_the_run_and_never_settles_success() {
    let fixture = Fixture::start(&[("expire-gate", expiring_gate_workflow())], None);
    let run_id = fixture.start_run("expire-gate", json!({}));
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let run = fixture.run_view(&run_id);
        if run["status"].as_str() == Some("awaiting_gate") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the run never paused at its gate: {run}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(1_500));
    let decided = fixture.post(
        &format!("/v1/workflows/runs/{run_id}/gates/review"),
        &json!({"approve": true}),
    );
    assert_eq!(decided.status, 200, "decide: {}", decided.text());
    let run = fixture.wait_run(&run_id, Duration::from_secs(15));
    assert_eq!(
        run["status"].as_str(),
        Some("failed"),
        "an expired gate must fail the run, never report success: {run}"
    );
    assert_eq!(
        step(&run, "review")["status"].as_str(),
        Some("failed"),
        "{run}"
    );
    assert!(
        run["error"]
            .as_str()
            .is_some_and(|error| error.contains("TTL")),
        "the run says why: {run}"
    );
    assert_eq!(
        step(&run, "after")["status"].as_str(),
        Some("pending"),
        "the step after the dead gate never runs: {run}"
    );
}

#[test]
fn a_running_workflow_run_is_cancelled_cooperatively() {
    let fixture = Fixture::start(&[("cancel-me", cancel_workflow())], None);
    let run_id = fixture.start_run("cancel-me", json!({}));

    // Wait until the command step is really running, then cancel: the running run is not in the
    // engine's gate-paused map, so this exercises the executing-run cancel handle and the child
    // job cancellation (the `ping`/`sleep` child is ended, not waited out).
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let run = fixture.run_view(&run_id);
        if step(&run, "wait")["status"].as_str() == Some("running") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the command step never started: {run}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let cancelled = fixture.post(&format!("/v1/workflows/runs/{run_id}/cancel"), &json!({}));
    assert_eq!(cancelled.status, 200, "cancel: {}", cancelled.text());
    let cancelled = cancelled.json::<Value>().expect("cancel json");
    assert_eq!(
        cancelled["status"].as_str(),
        Some("cancelled"),
        "{cancelled}"
    );

    let run = fixture.wait_run(&run_id, Duration::from_secs(30));
    assert_eq!(run["status"].as_str(), Some("cancelled"), "run: {run}");
    assert_eq!(
        step(&run, "wait")["status"].as_str(),
        Some("cancelled"),
        "the executing step settles cancelled: {run}"
    );
    assert_eq!(
        step(&run, "seal_after")["status"].as_str(),
        Some("cancelled"),
        "the receipt step never runs after a cancel: {run}"
    );
    assert!(
        !fixture
            .data()
            .native()
            .join("workflows")
            .join(&run_id)
            .join("receipt-context.json")
            .exists(),
        "a cancelled run creates no receipt"
    );
    assert_eq!(
        fixture
            .get(&format!("/v1/workflows/runs/{run_id}"))
            .json::<Value>()
            .expect("run json")["status"]
            .as_str(),
        Some("cancelled"),
        "the durable row is cancelled"
    );
}

// ── the workflow→receipt evidence bridge (B2 `workflow` source) ─────────────────────────────

/// A claim whose required checks are the run's own step ids (the `workflow` evidence check ids).
fn evidence_claim_text() -> String {
    serde_json::json!({
        "outcome": "the workflow run's own command and check steps passed on this workspace",
        "kind": "behaviour",
        "truth_condition": "the run's command step exited 0 and its check step passed",
        "does": ["cites the run's own executed steps as receipt evidence"],
        "does_not": ["proves work the run did not execute"],
        "required_checks": ["probe", "compile"]
    })
    .to_string()
}

/// Command, check and notify steps followed by a seal: the run's own steps become B2 evidence.
fn evidence_workflow() -> Value {
    json!({
        "schema": "workflow/2",
        "id": "evidence-workflow",
        "name": "Evidence workflow",
        "inputs": [
            {"id": "root", "type": "root", "required": true},
            {"id": "key_id", "type": "string"}
        ],
        "steps": [
            {
                "id": "probe",
                "kind": "command",
                "resume": "safe",
                "command": {"argv": ["cargo", "--version"]}
            },
            {
                "id": "compile",
                "kind": "check",
                "needs": ["probe"],
                "check": {"kind": "check"}
            },
            {
                "id": "summarize",
                "kind": "notify",
                "needs": ["compile"],
                "resume": "safe",
                "notify": {
                    "render": "summary",
                    "path": "summary.md",
                    "sources": {"compile": "{{steps.compile.result}}"}
                }
            },
            {
                "id": "seal",
                "kind": "route",
                "needs": ["summarize"],
                "resume": "safe",
                "route": {
                    "id": "receipt.seal",
                    "args": {"claim": evidence_claim_text(), "key_id": "{{inputs.key_id}}"}
                }
            }
        ]
    })
}

/// An optional tool whose detection probe fails: the step settles `skipped`, so the seal must
/// refuse to cite the run instead of dropping the step.
fn skipped_step_workflow() -> Value {
    json!({
        "schema": "workflow/2",
        "id": "skipped-step",
        "name": "Skipped step",
        "inputs": [{"id": "root", "type": "root", "required": true}],
        "steps": [
            {
                "id": "probe",
                "kind": "tool",
                "optional": true,
                "command": {
                    "argv": ["codedon-no-such-tool-xyz"],
                    "detect": ["codedon-no-such-tool-xyz", "--version"]
                }
            },
            {
                "id": "seal",
                "kind": "route",
                "needs": ["probe"],
                "route": {"id": "receipt.seal", "args": {"claim": evidence_claim_text()}}
            }
        ]
    })
}

/// A notify step, a gate (the pause lets the test remove the artifact) and the seal.
fn artifact_gate_workflow() -> Value {
    json!({
        "schema": "workflow/2",
        "id": "artifact-gate",
        "name": "Artifact gate",
        "inputs": [{"id": "root", "type": "root", "required": true}],
        "steps": [
            {
                "id": "note",
                "kind": "notify",
                "resume": "safe",
                "notify": {"render": "summary", "path": "summary.md", "sources": {}}
            },
            {
                "id": "review",
                "kind": "gate",
                "needs": ["note"],
                "gate": {"prompt": "Remove the artifact, then continue", "ttl_s": 3600}
            },
            {
                "id": "seal",
                "kind": "route",
                "needs": ["review"],
                "resume": "safe",
                "route": {"id": "receipt.seal", "args": {"claim": evidence_claim_text()}}
            }
        ]
    })
}

/// A command step, the seal, then a gate: a restart at the gate must keep the one sealed receipt and
/// its step-evidence citations.
fn evidence_resume_workflow() -> Value {
    json!({
        "schema": "workflow/2",
        "id": "evidence-resume",
        "name": "Evidence resume",
        "inputs": [{"id": "root", "type": "root", "required": true}],
        "steps": [
            {
                "id": "probe",
                "kind": "command",
                "resume": "safe",
                "command": {"argv": ["cargo", "--version"]}
            },
            {
                "id": "seal",
                "kind": "route",
                "needs": ["probe"],
                "resume": "safe",
                "route": {
                    "id": "receipt.seal",
                    "args": {
                        "claim": serde_json::json!({
                            "outcome": "the run's command step passed",
                            "kind": "behaviour",
                            "truth_condition": "the command step exited 0",
                            "required_checks": ["probe"]
                        })
                        .to_string()
                    }
                }
            },
            {
                "id": "review",
                "kind": "gate",
                "needs": ["seal"],
                "gate": {"prompt": "Continue after sealing?", "ttl_s": 3600}
            }
        ]
    })
}

impl Fixture {
    fn receipt_view(&self, id: &str) -> Value {
        let response = self.get(&format!("/v1/receipts/{id}"));
        assert_eq!(response.status, 200, "receipt view: {}", response.text());
        response.json::<Value>().expect("receipt view json")
    }

    /// The store's real receipt count (the receipts directory also holds the key store).
    fn receipt_count(&self) -> u64 {
        let response = self.get("/v1/receipts");
        assert_eq!(response.status, 200, "receipts: {}", response.text());
        response.json::<Value>().expect("receipts json")["counts"]["all"]
            .as_u64()
            .unwrap_or_default()
    }
}

#[test]
fn a_workflow_run_cites_its_own_steps_as_receipt_evidence() {
    let fixture = Fixture::start(&[("evidence-workflow", evidence_workflow())], None);
    let key_id = fixture.create_trusted_key();
    let run_id = fixture.start_run("evidence-workflow", json!({"key_id": key_id}));
    let run = fixture.wait_run(&run_id, Duration::from_secs(180));
    assert_eq!(run["status"].as_str(), Some("succeeded"), "run: {run}");

    // The seal step result records which steps became evidence and with which digests.
    let seal = step(&run, "seal");
    assert_eq!(seal["result"]["workflow_evidence_count"].as_u64(), Some(3));
    let citations = seal["result"]["workflow_evidence"]
        .as_array()
        .expect("citations");
    let cited: Vec<&str> = citations
        .iter()
        .map(|citation| citation["step"].as_str().expect("step"))
        .collect();
    assert_eq!(cited, vec!["probe", "compile", "summarize"]);
    assert_eq!(citations[0]["tier"].as_str(), Some("T2"));
    assert_eq!(citations[1]["tier"].as_str(), Some("T2"));
    assert_eq!(citations[2]["tier"].as_str(), Some("T3"));
    let expected_artifacts = [0_u64, 0, 1];
    for (position, citation) in citations.iter().enumerate() {
        let expected = format!(
            "ev_workflow_{}_{}",
            position + 1,
            citation["step"].as_str().expect("step")
        );
        assert_eq!(citation["evidence_id"].as_str(), Some(expected.as_str()));
        assert_eq!(
            citation["artifact_count"].as_u64(),
            Some(expected_artifacts[position])
        );
    }
    let receipt_id = seal["result"]["receipt_id"]
        .as_str()
        .expect("receipt id")
        .to_string();
    let sealed_digest = seal["result"]["sealed_digest"]
        .as_str()
        .expect("sealed digest")
        .to_string();

    // The stored receipt/2 carries the three `workflow` evidence records, each bound to the
    // receipt's artefact digest and each carrying the step's observed digests.
    let receipt = fixture.receipt_view(&receipt_id);
    let evidence = receipt["view"]["evidence"].as_array().expect("evidence");
    assert_eq!(evidence.len(), 3, "evidence: {receipt}");
    let run_label = run_id.as_str();
    let mut ids: Vec<&str> = Vec::new();
    for record in evidence {
        let detail = &record["detail"];
        assert_eq!(detail["source"].as_str(), Some("workflow"));
        assert_eq!(detail["run"].as_str(), Some(run_label));
        assert_eq!(record["producer"]["role"].as_str(), Some("verifier"));
        assert_eq!(record["producer"]["session"].as_str(), Some(run_label));
        // `required: true` is the receipt/2 default and is elided from the wire; an explicit
        // `false` would be the only bad value.
        assert_ne!(record["required"].as_bool(), Some(false));
        ids.push(record["check_id"].as_str().expect("check id"));
    }
    assert_eq!(ids, vec!["probe", "compile", "summarize"]);
    assert!(
        receipt["view"]["limitations"]
            .as_array()
            .expect("limitations")
            .iter()
            .any(|limitation| limitation
                .as_str()
                .is_some_and(|text| text.contains("workflow step evidence"))),
        "the receipt states the limitation: {receipt}"
    );

    // The probe (command) record's log digest is the SHA-256 of the real job log file.
    let probe_job = step(&run, "probe")["result"]["job"]
        .as_str()
        .expect("probe job");
    let log_path = fixture
        .data()
        .native()
        .join("logs")
        .join("jobs")
        .join(format!("{probe_job}.log"));
    let log_bytes = std::fs::read(&log_path).expect("job log");
    let probe_record = evidence
        .iter()
        .find(|record| record["check_id"].as_str() == Some("probe"))
        .expect("probe evidence");
    assert_eq!(
        probe_record["detail"]["log_sha256"].as_str(),
        Some(sha256_hex(&log_bytes).as_str()),
        "the evidence log digest is the real log's digest"
    );
    assert_eq!(
        probe_record["stdout_sha256"].as_str(),
        Some(sha256_hex(&log_bytes).as_str())
    );
    assert_eq!(
        probe_record["argv"].as_array().map(Vec::len),
        Some(2),
        "the redacted argv is recorded"
    );

    // The notify (route-class) record's artifact digest is the real summary.md digest.
    let run_dir = fixture.data().native().join("workflows").join(&run_id);
    let summary_bytes = std::fs::read(run_dir.join("summary.md")).expect("summary artifact");
    let summarize_record = evidence
        .iter()
        .find(|record| record["check_id"].as_str() == Some("summarize"))
        .expect("summarize evidence");
    assert_eq!(summarize_record["tier"].as_str(), Some("T3"));
    assert_eq!(
        summarize_record["detail"]["artifacts"][0]["sha256"].as_str(),
        Some(sha256_hex(&summary_bytes).as_str())
    );
    assert_eq!(
        summarize_record["detail"]["artifacts"][0]["path"].as_str(),
        Some("summary.md")
    );

    // The derived verdict follows the step outcomes: the two required T2 steps passed, so the
    // behaviour claim is verified; the seal matches its own derivation.
    assert_eq!(
        receipt["derived"]["state"].as_str(),
        Some("verified"),
        "receipt: {receipt}"
    );
    let verified = fixture
        .post(
            &format!("/v1/receipts/{receipt_id}/verify"),
            &json!({"recheck": false}),
        )
        .json::<Value>()
        .expect("verify json");
    assert_eq!(verified["state"].as_str(), Some("verified"), "{verified}");
    assert_eq!(verified["matches_stored"].as_bool(), Some(true));

    // The run's `workflow-receipt/1` carries the same citations (the timeline is durable).
    let run_receipt: Value = serde_json::from_str(
        &std::fs::read_to_string(run_dir.join("receipt.json")).expect("workflow receipt"),
    )
    .expect("receipt json");
    let receipt_seal = run_receipt["steps"]
        .as_array()
        .expect("steps")
        .iter()
        .find(|step| step["id"].as_str() == Some("seal"))
        .expect("seal step");
    assert_eq!(
        receipt_seal["result"]["workflow_evidence_count"].as_u64(),
        Some(3)
    );
    assert_eq!(
        receipt_seal["result"]["sealed_digest"].as_str(),
        Some(sealed_digest.as_str())
    );
}

#[test]
fn a_skipped_step_makes_the_seal_refuse_and_creates_no_receipt() {
    let fixture = Fixture::start(&[("skipped-step", skipped_step_workflow())], None);
    fixture.create_trusted_key();
    let run_id = fixture.start_run("skipped-step", json!({}));
    let run = fixture.wait_run(&run_id, Duration::from_secs(120));
    assert_eq!(run["status"].as_str(), Some("failed"), "run: {run}");
    assert_eq!(
        step(&run, "probe")["status"].as_str(),
        Some("skipped"),
        "{run}"
    );
    let seal = step(&run, "seal");
    assert_eq!(seal["status"].as_str(), Some("failed"));
    assert_eq!(seal["result"]["refused"].as_bool(), Some(true));
    assert_eq!(
        seal["result"]["code"].as_str(),
        Some("workflow_evidence_step_skipped")
    );
    assert!(
        run["error"]
            .as_str()
            .is_some_and(|error| error.contains("workflow_evidence_step_skipped")),
        "the run says why: {run}"
    );
    assert_eq!(
        fixture.receipt_count(),
        0,
        "a refused seal creates no receipt"
    );
    assert!(
        !fixture
            .data()
            .native()
            .join("workflows")
            .join(&run_id)
            .join("receipt-context.json")
            .exists(),
        "a refused seal writes no receipt context"
    );
}

#[test]
fn a_missing_step_artifact_makes_the_seal_refuse() {
    let fixture = Fixture::start(&[("artifact-gate", artifact_gate_workflow())], None);
    fixture.create_trusted_key();
    let run_id = fixture.start_run("artifact-gate", json!({}));
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let run = fixture.run_view(&run_id);
        if run["status"].as_str() == Some("awaiting_gate") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the run never paused at its gate: {run}"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
    // The notify step produced the artifact; remove it while the run is paused at the gate.
    let summary = fixture
        .data()
        .native()
        .join("workflows")
        .join(&run_id)
        .join("summary.md");
    assert!(summary.is_file(), "the notify artifact exists: {summary:?}");
    std::fs::remove_file(&summary).expect("remove artifact");
    let approved = fixture.post(
        &format!("/v1/workflows/runs/{run_id}/gates/review"),
        &json!({"approve": true}),
    );
    assert_eq!(approved.status, 200, "approve: {}", approved.text());
    let run = fixture.wait_run(&run_id, Duration::from_secs(60));
    assert_eq!(run["status"].as_str(), Some("failed"), "run: {run}");
    let seal = step(&run, "seal");
    assert_eq!(
        seal["result"]["code"].as_str(),
        Some("workflow_evidence_artifact_missing"),
        "{run}"
    );
}

#[test]
fn a_restarted_run_keeps_its_step_evidence_and_never_duplicates_the_receipt() {
    let mut fixture = Fixture::start(&[("evidence-resume", evidence_resume_workflow())], None);
    fixture.create_trusted_key();
    let run_id = fixture.start_run("evidence-resume", json!({}));
    let deadline = Instant::now() + Duration::from_secs(120);
    let paused = loop {
        let run = fixture.run_view(&run_id);
        if run["status"].as_str() == Some("awaiting_gate") {
            break run;
        }
        assert!(
            Instant::now() < deadline,
            "the run never paused at its gate: {run}"
        );
        std::thread::sleep(Duration::from_millis(25));
    };
    let receipt_id = step(&paused, "seal")["result"]["receipt_id"]
        .as_str()
        .expect("receipt id")
        .to_string();
    let sealed_digest = step(&paused, "seal")["result"]["sealed_digest"]
        .as_str()
        .expect("sealed digest")
        .to_string();
    let citations = step(&paused, "seal")["result"]["workflow_evidence"]
        .as_array()
        .map(Vec::len);
    assert_eq!(citations, Some(1), "one step cited: {paused}");
    let before = fixture.receipt_count();
    assert_eq!(before, 1, "one receipt for the run");
    let evidence_before = fixture.receipt_view(&receipt_id)["view"]["evidence"]
        .as_array()
        .map(Vec::len);
    assert_eq!(evidence_before, Some(1));

    // Kill the engine at the gate and restart on the same data directory.
    fixture.engine.child.kill().expect("kill engine");
    fixture.engine.child.wait().expect("reap engine");
    let data = fixture.engine.take_data_dir();
    let restarted = EngineProcess::start(data);
    let mut fixture = Fixture {
        engine: restarted,
        ..fixture
    };
    fixture.token = fixture.engine.token();
    let resume = fixture.post(
        &format!("/v1/workflows/runs/{run_id}/resume"),
        &json!({"restart": false}),
    );
    assert_eq!(resume.status, 202, "resume: {}", resume.text());
    let deadline = Instant::now() + Duration::from_secs(60);
    let reentered = loop {
        let run = fixture.run_view(&run_id);
        if run["status"].as_str() == Some("awaiting_gate") {
            break run;
        }
        assert!(
            Instant::now() < deadline,
            "the resumed run never re-entered its gate: {run}"
        );
        std::thread::sleep(Duration::from_millis(25));
    };
    // The persisted seal step keeps its receipt and its one citation; nothing re-collected.
    assert_eq!(
        step(&reentered, "seal")["result"]["sealed_digest"].as_str(),
        Some(sealed_digest.as_str())
    );
    assert_eq!(
        step(&reentered, "seal")["result"]["workflow_evidence"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    let after = fixture.receipt_count();
    assert_eq!(after, before, "a resumed run mints no second receipt");
    assert_eq!(
        fixture.receipt_view(&receipt_id)["view"]["evidence"]
            .as_array()
            .map(Vec::len),
        Some(1),
        "the receipt's evidence set is unchanged across the restart"
    );

    let approved = fixture.post(
        &format!("/v1/workflows/runs/{run_id}/gates/review"),
        &json!({"approve": true}),
    );
    assert_eq!(approved.status, 200, "approve: {}", approved.text());
    let run = fixture.wait_run(&run_id, Duration::from_secs(60));
    assert_eq!(run["status"].as_str(), Some("succeeded"), "run: {run}");
}
