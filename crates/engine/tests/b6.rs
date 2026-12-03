//! Phase B6 engine gate: the recent-files feed over a real socket, the real `codedond` binary and
//! real files (G-B6-9, research `docs/research/phase-b6-settings.md` §10.2).
//!
//! Nothing is mocked. The tests assert what only the mounted engine can prove:
//!
//! * `POST /v1/documents/open` records a `recent_files` row and `GET /v1/recent/files` returns it
//!   newest-first;
//! * a deleted file is counted as `stale` (never silently returned), the page cap reports
//!   `truncated`, and two workspaces never see each other's rows;
//! * the rows survive a real engine restart (the store is SQLite migration 0001, not a JSON file);
//! * the route matrix answers the typed 4xx code for a missing query parameter and an honest empty
//!   page for a workspace the store has never seen.

mod support;

use std::path::PathBuf;
use std::time::Duration;

use codedon_api::ErrorCode;
use codedon_model::AbsolutePath;
use codedond::client::{HttpRequest, HttpResponse};
use codedond::token::SecretToken;
use serde_json::{Value, json};
use support::{EngineProcess, TestDataDir, authenticated, request as send_request};

/// A running engine plus one or more registered workspaces.
struct Fixture {
    engine: EngineProcess,
    workspaces: Vec<(tempfile::TempDir, PathBuf, String)>,
    token: SecretToken,
}

impl Fixture {
    fn start() -> Self {
        let data = TestDataDir::new();
        let engine = EngineProcess::spawn(data, &[], false);
        let token = engine.token();
        Self {
            engine,
            workspaces: Vec::new(),
            token,
        }
    }

    /// Register a fresh workspace whose root contains `files`, and return its index and id.
    fn add_workspace(&mut self, label: &str, files: &[(&str, &str)]) -> (usize, String) {
        let workspace = tempfile::TempDir::new().expect("workspace");
        let root = workspace.path().to_path_buf();
        for (path, contents) in files {
            let target = root.join(path);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).expect("parent");
            }
            std::fs::write(&target, contents).expect("write fixture file");
        }
        let path = AbsolutePath::parse_host(&root.to_string_lossy()).expect("absolute root");
        let response = self.post(
            "/v1/workspaces",
            &json!({"path": path.as_str(), "name": label, "trust": true}),
        );
        assert!(
            matches!(response.status, 200 | 201),
            "workspace registration: {}",
            response.text()
        );
        let id = response.json::<Value>().expect("workspace json")["workspace"]["id"]
            .as_str()
            .expect("workspace id")
            .to_string();
        self.workspaces.push((workspace, root, id.clone()));
        (self.workspaces.len() - 1, id)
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

    fn open(&self, workspace: &str, path: &str) -> HttpResponse {
        self.post(
            "/v1/documents/open",
            &json!({"workspace": workspace, "path": path}),
        )
    }

    fn recent(&self, workspace: &str, limit: u32) -> Value {
        let response = self.get(&format!(
            "/v1/recent/files?workspace={workspace}&limit={limit}"
        ));
        assert_eq!(response.status, 200, "{}", response.text());
        response.json::<Value>().expect("recent json")
    }

    /// Restart on the same data directory (the store must survive).
    fn restart(self) -> Self {
        let mut engine = self.engine;
        engine.shutdown_if_running();
        let data = engine.take_data_dir();
        let restarted = EngineProcess::start(data);
        let token = restarted.token();
        Self {
            engine: restarted,
            workspaces: self.workspaces,
            token,
        }
    }
}

fn code(body: &Value) -> &str {
    body.get("code")
        .and_then(Value::as_str)
        .unwrap_or("<no code>")
}

fn paths(page: &Value) -> Vec<&str> {
    page["files"]
        .as_array()
        .expect("files")
        .iter()
        .map(|row| row["path"].as_str().expect("path"))
        .collect()
}

/// Two opens must land on distinct `opened_at` milliseconds so the newest-first assertion is about
/// the route's ordering, not the tie-break (the tie-break is path-descending).
fn open_after_pause(fixture: &Fixture, workspace: &str, path: &str) {
    std::thread::sleep(Duration::from_millis(5));
    assert_eq!(fixture.open(workspace, path).status, 200, "open {path}");
}

#[test]
fn opening_a_document_records_it_and_the_route_returns_it_newest_first() {
    let mut fixture = Fixture::start();
    let (_, workspace) = fixture.add_workspace(
        "b6-recent",
        &[("src/main.rs", "fn main() {}\n"), ("README.md", "# hi\n")],
    );
    open_after_pause(&fixture, &workspace, "src/main.rs");
    open_after_pause(&fixture, &workspace, "README.md");

    let page = fixture.recent(&workspace, 50);
    assert_eq!(page["workspace"], workspace.as_str());
    assert_eq!(page["truncated"], false);
    assert_eq!(page["stale"], 0);
    assert_eq!(paths(&page), vec!["README.md", "src/main.rs"]);
    for row in page["files"].as_array().expect("files") {
        assert!(
            row["opened_at"].as_str().expect("opened_at").ends_with('Z'),
            "the timestamp is RFC 3339 UTC: {row}"
        );
    }
}

#[test]
fn a_deleted_file_is_stale_and_the_page_is_capped() {
    let mut fixture = Fixture::start();
    let (_, workspace) = fixture.add_workspace(
        "b6-stale",
        &[("a.rs", "a\n"), ("b.rs", "b\n"), ("c.rs", "c\n")],
    );
    for path in ["a.rs", "b.rs", "c.rs"] {
        open_after_pause(&fixture, &workspace, path);
    }
    let root = fixture.workspaces[0].1.clone();
    std::fs::remove_file(root.join("c.rs")).expect("delete c.rs");
    assert!(
        !root.join("c.rs").exists(),
        "c.rs was deleted from {root:?}"
    );

    let page = fixture.recent(&workspace, 50);
    assert_eq!(page["stale"], 1, "the deleted file is stale: {page}");
    assert_eq!(paths(&page), vec!["b.rs", "a.rs"]);

    let capped = fixture.recent(&workspace, 1);
    assert_eq!(capped["truncated"], true, "{capped}");
    assert_eq!(paths(&capped).len(), 1);
}

#[test]
fn two_workspaces_never_see_each_others_rows() {
    let mut fixture = Fixture::start();
    let (_, first) = fixture.add_workspace("b6-one", &[("one.rs", "1\n")]);
    let (_, second) = fixture.add_workspace("b6-two", &[("two.rs", "2\n")]);
    assert_eq!(fixture.open(&first, "one.rs").status, 200);
    assert_eq!(fixture.open(&second, "two.rs").status, 200);

    assert_eq!(paths(&fixture.recent(&first, 50)), vec!["one.rs"]);
    assert_eq!(paths(&fixture.recent(&second, 50)), vec!["two.rs"]);
}

#[test]
fn the_rows_survive_a_restart() {
    let mut fixture = Fixture::start();
    let (_, workspace) = fixture.add_workspace("b6-restart", &[("kept.rs", "kept\n")]);
    assert_eq!(fixture.open(&workspace, "kept.rs").status, 200);
    let fixture = fixture.restart();
    // The workspace is already registered, so the route answers from the same database.
    let page = fixture.recent(&workspace, 50);
    assert_eq!(paths(&page), vec!["kept.rs"], "{page}");
}

#[test]
fn the_route_matrix_answers_typed_codes() {
    let mut fixture = Fixture::start();
    let (_, workspace) = fixture.add_workspace("b6-matrix", &[("m.rs", "m\n")]);

    // Missing query parameter: the typed invalid_query envelope.
    let missing = fixture.api(HttpRequest::get("/v1/recent/files"));
    assert_eq!(missing.status, 400);
    assert_eq!(
        code(&missing.json::<Value>().expect("json")),
        ErrorCode::InvalidQuery.as_str()
    );

    // A workspace the store has never seen: an honest empty page, not an error.
    let unknown =
        fixture.get("/v1/recent/files?workspace=ws-00000000000000000000000000000000&limit=10");
    assert_eq!(unknown.status, 200, "{}", unknown.text());
    let page = unknown.json::<Value>().expect("json");
    assert_eq!(page["files"].as_array().expect("files").len(), 0);

    // An over-large limit is clamped, not refused.
    assert_eq!(fixture.open(&workspace, "m.rs").status, 200);
    let clamped = fixture.recent(&workspace, 1000);
    assert_eq!(paths(&clamped), vec!["m.rs"]);
}
