//! Phase B1b engine gate: the native repository-scraper index routes, through the real binary.
//!
//! A bounded catalogue of one registered workspace directory: per-file size/SHA-256/language and
//! the licence detected at the index root; substring search over the recorded rows; the
//! confirm-token rule; the refusal for a path outside the workspace; and the delete path.
//! No Python worker is involved (the old product's `reposcrap` is not shipped).

mod support;

use std::path::Path;

use codedon_api::{ErrorCode, RepoIndexListResponse, RepoIndexResponse};
use codedon_model::AbsolutePath;
use codedond::client::{HttpRequest, HttpResponse};
use support::{EngineProcess, TestDataDir, authenticated, request as send_request};

struct Fixture {
    engine: EngineProcess,
    _workspace: tempfile::TempDir,
    workspace_id: String,
}

impl Fixture {
    fn start() -> Self {
        let data = TestDataDir::new();
        let workspace = tempfile::TempDir::new().expect("workspace");
        write(
            workspace.path(),
            "Cargo.toml",
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
        );
        write(workspace.path(), "README.md", "# demo\n");
        write(workspace.path(), "src/lib.rs", "pub fn parse() {}\n");
        // A real MIT licence text: the scanner must detect it, not guess from the file name.
        write(
            workspace.path(),
            "LICENSE-MIT",
            "MIT License\n\nPermission is hereby granted, free of charge, to any person obtaining a copy\n",
        );
        // Skipped by the bounded scanner: a secret-shaped name and a build directory.
        write(workspace.path(), ".env", "SECRET=1\n");
        write(
            workspace.path(),
            "node_modules/pkg/index.js",
            "module.exports = 1;\n",
        );
        let engine = EngineProcess::spawn(data, &[], false);
        let mut fixture = Self {
            engine,
            _workspace: workspace,
            workspace_id: String::new(),
        };
        let root = fixture._workspace.path().to_string_lossy().to_string();
        let path = AbsolutePath::parse_host(&root).expect("absolute root");
        let response = fixture.post(
            "/v1/workspaces",
            &serde_json::json!({"path": path.as_str(), "name": "demo", "trust": true}),
        );
        assert!(
            matches!(response.status, 200 | 201),
            "workspace registration: {}",
            String::from_utf8_lossy(&response.body)
        );
        fixture.workspace_id = response_json::<serde_json::Value>(&response)["workspace"]["id"]
            .as_str()
            .expect("workspace id")
            .to_string();
        fixture
    }

    fn root_label(&self) -> String {
        format!("workspace:{}", self.workspace_id)
    }

    fn get(&self, path: &str) -> HttpResponse {
        let request = authenticated(&self.engine.token(), HttpRequest::get(path));
        send_request(self.engine.port(), &request)
    }

    fn post(&self, path: &str, body: &serde_json::Value) -> HttpResponse {
        let request = authenticated(
            &self.engine.token(),
            HttpRequest::post(path)
                .with_header("Content-Type", "application/json")
                .with_body(serde_json::to_vec(body).expect("json")),
        );
        send_request(self.engine.port(), &request)
    }

    fn delete(&self, path: &str) -> HttpResponse {
        let request = authenticated(
            &self.engine.token(),
            HttpRequest {
                method: "DELETE".to_string(),
                path: path.to_string(),
                headers: Vec::new(),
                body: Vec::new(),
            },
        );
        send_request(self.engine.port(), &request)
    }
}

fn write(root: &Path, relative: &str, text: &str) {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("parent");
    }
    std::fs::write(path, text).expect("write fixture file");
}

fn response_json<T: serde::de::DeserializeOwned>(response: &HttpResponse) -> T {
    serde_json::from_slice(&response.body).unwrap_or_else(|error| {
        panic!(
            "response is not the expected type ({error}): {}",
            String::from_utf8_lossy(&response.body)
        )
    })
}

fn error_code(response: &HttpResponse) -> String {
    let body: serde_json::Value =
        serde_json::from_slice(&response.body).expect("error body is JSON");
    body["code"].as_str().unwrap_or_default().to_string()
}

#[test]
fn indexes_a_workspace_with_size_sha_licence_and_search() {
    let fixture = Fixture::start();
    let created = fixture.post(
        "/v1/repos/index",
        &serde_json::json!({
            "name": "demo-workspace",
            "root": fixture.root_label(),
            "confirm": "call",
        }),
    );
    assert_eq!(
        created.status,
        201,
        "create: {}",
        String::from_utf8_lossy(&created.body)
    );
    let created: RepoIndexResponse = response_json(&created);
    assert_eq!(created.repo.name, "demo-workspace");
    assert_eq!(created.repo.source_kind, "workspace");
    assert_eq!(created.repo.status, "indexed");
    // Four catalogued files; `.env` and node_modules are skipped by the scanner.
    assert_eq!(created.repo.files, 4);
    assert_eq!(created.repo.licence.as_deref(), Some("MIT"));
    assert_eq!(created.total, 4);
    assert!(created.entries.iter().all(|entry| entry.sha256.len() == 64));
    assert!(
        created
            .entries
            .iter()
            .any(|entry| entry.path == "src/lib.rs" && entry.language.as_deref() == Some("rust"))
    );
    let id = created.repo.id.clone();

    let list: RepoIndexListResponse = response_json(&fixture.get("/v1/repos/index"));
    assert_eq!(list.total, 1);
    assert_eq!(list.repos[0].id, id);

    let search: RepoIndexResponse =
        response_json(&fixture.get(&format!("/v1/repos/index/{id}?q=lib")));
    assert_eq!(search.total, 1);
    assert_eq!(search.entries[0].path, "src/lib.rs");
    assert_eq!(search.query, "lib");

    let missing: RepoIndexResponse =
        response_json(&fixture.get(&format!("/v1/repos/index/{id}?q=does-not-exist")));
    assert_eq!(missing.total, 0);
    assert!(missing.entries.is_empty());

    let deleted = fixture.delete(&format!("/v1/repos/index/{id}"));
    assert_eq!(deleted.status, 200);
    let after = fixture.get(&format!("/v1/repos/index/{id}"));
    assert_eq!(after.status, 404);
    assert_eq!(error_code(&after), "repo_index_not_found");
    assert_eq!(ErrorCode::RepoIndexNotFound.http_status(), 404);
}

#[test]
fn the_confirm_token_and_the_source_rule_are_enforced() {
    let fixture = Fixture::start();
    let no_confirm = fixture.post(
        "/v1/repos/index",
        &serde_json::json!({"name": "demo", "root": fixture.root_label()}),
    );
    assert_eq!(no_confirm.status, 409);
    assert_eq!(error_code(&no_confirm), "confirmation_required");

    let both = fixture.post(
        "/v1/repos/index",
        &serde_json::json!({
            "name": "demo",
            "root": fixture.root_label(),
            "clone": "some-clone",
            "confirm": "call",
        }),
    );
    assert_eq!(both.status, 400);
    assert_eq!(error_code(&both), "invalid_request");

    let missing_clone = fixture.post(
        "/v1/repos/index",
        &serde_json::json!({"name": "demo", "clone": "nope", "confirm": "call"}),
    );
    assert_eq!(missing_clone.status, 404);
    assert_eq!(error_code(&missing_clone), "clone_not_found");

    let escape = fixture.post(
        "/v1/repos/index",
        &serde_json::json!({
            "name": "demo",
            "root": fixture.root_label(),
            "path": "../outside",
            "confirm": "call",
        }),
    );
    assert_eq!(escape.status, 400);
    assert_eq!(error_code(&escape), "path_escapes_root");

    let blank = fixture.post(
        "/v1/repos/index",
        &serde_json::json!({"name": "   ", "root": fixture.root_label(), "confirm": "call"}),
    );
    assert_eq!(blank.status, 400);
    assert_eq!(error_code(&blank), "invalid_request");
}
