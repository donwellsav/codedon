//! Phase B2 engine gate: the receipt lifecycle over a real socket and a real git repository.
//!
//! Nothing is mocked: the engine is the compiled `codedond`, the workspace is a real git work tree,
//! `collect` runs a real argv (no shell), `attach` writes real git notes, and the key store signs
//! with real minisign. The assertions are the research record's B2 gates G3/G4/G5/G7/G8.

mod support;

use std::path::{Path, PathBuf};
use std::process::Command;

use codedon_api::ErrorCode;
use codedon_model::AbsolutePath;
use codedond::client::{HttpRequest, HttpResponse};
use codedond::token::SecretToken;
use serde_json::{Value, json};
use support::{EngineProcess, TestDataDir, authenticated, request as send_request};

struct Fixture {
    engine: EngineProcess,
    _workspace: tempfile::TempDir,
    root: PathBuf,
    workspace_id: String,
    token: SecretToken,
}

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args([
            "-c",
            "user.name=codedon",
            "-c",
            "user.email=code@don.invalid",
        ])
        .args(args)
        .current_dir(root)
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

impl Fixture {
    fn start() -> Self {
        let workspace = tempfile::tempdir().expect("workspace");
        std::fs::create_dir_all(workspace.path().join("src")).expect("src");
        std::fs::write(workspace.path().join("src/main.rs"), "fn main() {}\n").expect("main");
        std::fs::create_dir_all(workspace.path().join("tests")).expect("tests");
        std::fs::write(
            workspace.path().join("tests/header.rs"),
            "#[test]\nfn split() {}\n",
        )
        .expect("test file");
        git(workspace.path(), &["init", "-q"]);
        git(workspace.path(), &["add", "-A"]);
        git(workspace.path(), &["commit", "-q", "-m", "initial"]);
        let root = workspace.path().to_path_buf();
        let data = TestDataDir::new();
        let engine = EngineProcess::start(data);
        let token = engine.token();
        let path = AbsolutePath::parse_host(&root.to_string_lossy()).expect("absolute path");
        let mut this = Self {
            engine,
            _workspace: workspace,
            root,
            workspace_id: String::new(),
            token,
        };
        let response = this.post(
            "/v1/workspaces",
            &json!({"path": path.as_str(), "name": "receipt-test", "trust": true}),
        );
        assert!(
            matches!(response.status, 200 | 201),
            "workspace: {}",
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

    fn create_receipt(&self, checks: Value) -> String {
        let response = self.post(
            "/v1/receipts",
            &json!({
                "workspace": self.workspace_id,
                "claim": {
                    "outcome": "the header split is fixed",
                    "kind": "behaviour",
                    "truth_condition": "the pinned check passes",
                    "required_checks": ["test"],
                },
                "checks": checks,
            }),
        );
        assert_eq!(response.status, 200, "create: {}", response.text());
        response.json::<Value>().expect("create json")["view"]["id"]
            .as_str()
            .expect("receipt id")
            .to_string()
    }

    fn receipts_dir(&self) -> PathBuf {
        self.engine.data_dir.native().join("receipts")
    }
}

fn cargo_version_check() -> Value {
    json!([{
        "id": "test",
        "argv": ["cargo", "--version"],
        "format": "raw",
        "required": true,
        "why": "a real argv ran in the workspace",
        "what_would_verify": "re-run cargo --version",
        "estimate_s": 2
    }])
}

#[test]
fn collect_verify_recheck_and_drift() {
    let mut fixture = Fixture::start();
    let id = fixture.create_receipt(cargo_version_check());

    // The draft has no evidence and no seal.
    let draft = fixture
        .get(&format!("/v1/receipts/{id}"))
        .json::<Value>()
        .expect("draft");
    assert_eq!(
        draft["document"]["schema"].as_str(),
        Some("codedon.dev/receipt/2")
    );
    assert!(draft["document"]["sealed"].is_null());
    assert_eq!(draft["derived"]["state"].as_str(), Some("unverified"));

    // Collect runs the real argv (T2), seals, and derives the verdict.
    let collected = fixture.post(&format!("/v1/receipts/{id}/collect"), &json!({}));
    assert_eq!(collected.status, 200, "collect: {}", collected.text());
    let collected = collected.json::<Value>().expect("collect json");
    assert_eq!(collected["checks"][0]["status"].as_str(), Some("passed"));
    assert_eq!(collected["checks"][0]["exit_code"].as_i64(), Some(0));
    assert!(collected["sealed_at"].is_string());
    assert_eq!(
        collected["receipt"]["derived"]["state"].as_str(),
        Some("verified")
    );
    // A verified seal is not accepted until the re-check is current.
    assert_eq!(
        collected["receipt"]["acceptance"]["accepted"].as_bool(),
        Some(false)
    );
    assert!(fixture.receipts_dir().join("index.jsonl").is_file());

    // Verify with a re-check: recorded + re-derived + re-checked.
    let verified = fixture
        .post(
            &format!("/v1/receipts/{id}/verify"),
            &json!({"recheck": true}),
        )
        .json::<Value>()
        .expect("verify json");
    assert_eq!(verified["matches_stored"].as_bool(), Some(true));
    assert_eq!(verified["acceptance"]["accepted"].as_bool(), Some(true));
    assert_eq!(verified["recheck"]["current"].as_bool(), Some(true));
    assert_eq!(verified["recheck"]["artifact_match"].as_bool(), Some(true));

    // Drift: edit a tracked file, then re-check. The state stays the sealed one; acceptance blocks.
    std::fs::write(
        fixture.root.join("src/main.rs"),
        "fn main() { /* changed */ }\n",
    )
    .expect("edit");
    let rechecked = fixture
        .post(&format!("/v1/receipts/{id}/recheck"), &json!({}))
        .json::<Value>()
        .expect("recheck json");
    assert_eq!(rechecked["recheck"]["current"].as_bool(), Some(false));
    assert_eq!(
        rechecked["recheck"]["artifact_match"].as_bool(),
        Some(false)
    );
    assert!(
        rechecked["recheck"]["drift"]["changed"]
            .as_array()
            .expect("changed")
            .iter()
            .any(|path| path.as_str() == Some("src/main.rs")),
        "the changed path is named: {rechecked}"
    );
    assert!(
        rechecked["recheck"]["reasons"]
            .as_array()
            .expect("reasons")
            .iter()
            .any(|code| code.as_str() == Some("artifact_drifted"))
    );
    assert_eq!(
        rechecked["receipt"]["derived"]["state"].as_str(),
        Some("verified"),
        "the sealed state is historical, not rewritten"
    );
    assert_eq!(
        rechecked["receipt"]["acceptance"]["accepted"].as_bool(),
        Some(false)
    );
    fixture.engine_shutdown();
}

#[test]
fn keys_sign_trust_and_signed_export() {
    let mut fixture = Fixture::start();
    let id = fixture.create_receipt(cargo_version_check());

    // A generated key starts untrusted; no key path is ever accepted.
    let generated = fixture.post("/v1/receipts/keys", &json!({}));
    assert_eq!(generated.status, 200, "keys: {}", generated.text());
    let key = generated.json::<Value>().expect("key json")["key"].clone();
    let key_id = key["key_id"].as_str().expect("key id").to_string();
    assert_eq!(key["trusted"].as_bool(), Some(false));
    assert!(!key["public_key"].as_str().unwrap_or_default().is_empty());

    let signed = fixture
        .post(
            &format!("/v1/receipts/{id}/sign"),
            &json!({"key_id": key_id}),
        )
        .json::<Value>()
        .expect("sign json");
    assert_eq!(signed["signature_valid"].as_bool(), Some(true));
    assert_eq!(signed["key_trusted"].as_bool(), Some(false));

    let trusted = fixture.post(
        &format!("/v1/receipts/keys/{key_id}/trust"),
        &json!({"trusted": true}),
    );
    assert_eq!(trusted.status, 200, "trust: {}", trusted.text());
    let signed = fixture
        .post(
            &format!("/v1/receipts/{id}/sign"),
            &json!({"key_id": key_id}),
        )
        .json::<Value>()
        .expect("sign json");
    assert_eq!(signed["key_trusted"].as_bool(), Some(true));

    let exported = fixture
        .post(
            &format!("/v1/receipts/{id}/export"),
            &json!({"key_id": key_id}),
        )
        .json::<Value>()
        .expect("export json");
    assert_eq!(exported["signed"].as_bool(), Some(true));
    assert!(
        exported["dsse"]["signatures"]
            .as_array()
            .is_some_and(|signatures| !signatures.is_empty())
    );
    assert_eq!(
        exported["svr"]["predicateType"].as_str(),
        Some("https://in-toto.io/attestation/svr/v0.2")
    );
    assert!(exported.get("vsa").is_none(), "no VSA is ever emitted");

    // An unknown key id is a named refusal (503), never a silently unsigned success.
    let refused = fixture.post(
        &format!("/v1/receipts/{id}/sign"),
        &json!({"key_id": "deadbeef"}),
    );
    assert_eq!(refused.status, 503, "sign: {}", refused.text());
    assert_eq!(
        refused.api_error().expect("error").code(),
        ErrorCode::ReceiptKeyUnavailable
    );
    // The old arbitrary-file-read surface does not exist: a key path is not an argument.
    let path_request = HttpRequest::post(format!("/v1/receipts/{id}/sign"))
        .with_header("Content-Type", "application/json")
        .with_body(serde_json::to_vec(&json!({"secret_key_path": "C:/secret.key"})).expect("body"));
    let path_refused = fixture.api(path_request);
    assert_eq!(
        path_refused.status,
        400,
        "key path: {}",
        path_refused.text()
    );
    assert_eq!(
        path_refused.api_error().expect("error").code(),
        ErrorCode::InvalidJson,
        "the old secret_key_path is refused at the contract boundary"
    );
    fixture.engine_shutdown();
}

#[test]
fn attach_appends_a_jsonl_note_and_never_pushes() {
    let mut fixture = Fixture::start();

    let id = fixture.create_receipt(cargo_version_check());
    fixture.post(&format!("/v1/receipts/{id}/collect"), &json!({}));

    let response = fixture.post(&format!("/v1/receipts/{id}/attachments"), &json!({}));
    assert_eq!(response.status, 200, "attach: {}", response.text());
    let attached = response.json::<Value>().expect("attach json");
    assert_eq!(attached["confirmed"].as_bool(), Some(true));
    assert_eq!(attached["pushed"].as_bool(), Some(false));
    assert_eq!(
        attached["state"]["ref_name"].as_str(),
        Some("refs/notes/receipts")
    );

    // The note really exists in git and is a repo-note JSON line.
    let output = Command::new("git")
        .args(["notes", "--ref=receipts", "show", "HEAD"])
        .current_dir(&fixture.root)
        .output()
        .expect("git notes show");
    assert!(output.status.success(), "git notes show failed");
    let note = String::from_utf8_lossy(&output.stdout);
    assert!(note.contains("codedon.dev/repo-note/1"), "note: {note}");
    assert!(note.contains(&id), "note names the receipt: {note}");

    // A second attach appends a second line (append-only JSONL, never `-f`).
    let again = fixture
        .post(&format!("/v1/receipts/{id}/attachments"), &json!({}))
        .json::<Value>()
        .expect("attach json");
    assert_eq!(again["confirmed"].as_bool(), Some(true));
    let note = String::from_utf8_lossy(
        &Command::new("git")
            .args(["notes", "--ref=receipts", "show", "HEAD"])
            .current_dir(&fixture.root)
            .output()
            .expect("git notes show")
            .stdout,
    )
    .to_string();
    assert!(note.lines().count() >= 2, "append-only: {note}");

    let listed = fixture
        .get(&format!("/v1/receipts/{id}/attachments"))
        .json::<Value>()
        .expect("attachments json");
    assert!(
        listed["attachments"]
            .as_array()
            .is_some_and(|rows| rows.len() >= 2)
    );
    assert_eq!(listed["ref_name"].as_str(), Some("refs/notes/receipts"));
    assert!(
        listed["limitation"]
            .as_str()
            .unwrap_or_default()
            .contains("durable proof")
    );
    fixture.engine_shutdown();
}

#[test]
fn list_filters_delete_and_unreadable_files_are_counted() {
    let mut fixture = Fixture::start();
    let id = fixture.create_receipt(cargo_version_check());
    let list = fixture.get("/v1/receipts").json::<Value>().expect("list");
    assert!(
        list["receipts"]
            .as_array()
            .is_some_and(|rows| !rows.is_empty())
    );
    assert!(list["counts"]["all"].as_u64().unwrap_or(0) >= 1);

    // A malformed store file is counted as unreadable, never painted as a receipt.
    std::fs::create_dir_all(fixture.receipts_dir()).expect("receipts dir");
    std::fs::write(
        fixture
            .receipts_dir()
            .join("rcpt_ffffffffffffffffffffffffffffffff.json"),
        "{\"schema\":\"codedon.dev/receipt/9\"}",
    )
    .expect("bogus file");
    let list = fixture.get("/v1/receipts").json::<Value>().expect("list");
    assert!(list["unreadable"].as_u64().unwrap_or(0) >= 1);

    let deleted = fixture.delete(&format!("/v1/receipts/{id}"));
    assert_eq!(deleted.status, 200, "delete: {}", deleted.text());
    let missing = fixture.get(&format!("/v1/receipts/{id}"));
    assert_eq!(missing.status, 404);
    assert_eq!(
        missing.api_error().expect("error").code(),
        ErrorCode::ReceiptNotFound
    );
    fixture.engine_shutdown();
}

#[test]
fn an_interrupted_collect_is_reconciled_on_restart() {
    let mut fixture = Fixture::start();
    let id = fixture.create_receipt(cargo_version_check());

    // Simulate a crash mid-collect: the receipt on disk says `open`, and the lifecycle index has an
    // unmatched collect_started event.
    let path = fixture.receipts_dir().join(format!("{id}.json"));
    let mut receipt: Value =
        serde_json::from_slice(&std::fs::read(&path).expect("read")).expect("json");
    receipt["collection"] = json!({
        "state": "open",
        "attempts": 1,
        "started_at": "2026-12-02T11:41:42.000Z"
    });
    std::fs::write(&path, serde_json::to_vec_pretty(&receipt).expect("json")).expect("write");
    let event = json!({
        "schema": "codedon.dev/receipt-index/1",
        "at": "2026-12-02T11:41:42.000Z",
        "id": id,
        "op": "collect_started"
    });
    let mut line = serde_json::to_vec(&event).expect("event");
    line.push(b'\n');
    use std::io::Write as _;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(fixture.receipts_dir().join("index.jsonl"))
        .expect("index")
        .write_all(&line)
        .expect("append");

    // Restart on the same data directory: startup reconciliation marks the collect interrupted.
    fixture.engine.shutdown_if_running();
    let data = fixture.engine.take_data_dir();
    let restarted = EngineProcess::start(data);
    let token = restarted.token();
    let response = send_request(
        restarted.port(),
        &authenticated(&token, HttpRequest::get(format!("/v1/receipts/{id}"))),
    );
    assert_eq!(response.status, 200, "get: {}", response.text());
    let value = response.json::<Value>().expect("json");
    assert_eq!(
        value["view"]["collection"]["state"].as_str(),
        Some("interrupted")
    );
    assert_eq!(value["derived"]["state"].as_str(), Some("partial"));
    assert!(
        value["derived"]["reasons"]
            .as_array()
            .expect("reasons")
            .iter()
            .any(|reason| reason["code"].as_str() == Some("collection_interrupted"))
    );
    assert!(value["document"]["sealed"].is_null());
    let mut restarted = restarted;
    restarted.shutdown_if_running();
}

impl Fixture {
    fn engine_shutdown(&mut self) {
        self.engine.shutdown_if_running();
    }
}
