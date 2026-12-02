//! The step-8 engine gate (G8-1…G8-15 at the wire): the index/search/lsp routes through the real
//! `codedond` binary and the real `codedon-fake-lsp` process.
//!
//! No mocks: the engine spawns the fake language server through a test-only override
//! (`CODEDON_TEST_LSP_SERVER`), which is the same rule as the other test hooks — never used by the
//! product, named in the evidence.

mod support;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use codedon_api::{
    ContentSearchResponse, ErrorCode, EventsReplayResponse, IndexStatusResponse,
    LspEditApplyResponse, LspEditPlanView, LspRequestResponse, LspServerEntryView,
    LspServersResponse, PathSearchResponse, SymbolSearchResponse, WorkspaceResponse,
};
use codedon_model::{AbsolutePath, EventType, WorkspaceId};
use codedond::client::{HttpRequest, HttpResponse};
use support::{EngineProcess, TestDataDir, authenticated};

/// The fake language server: a sibling binary in the same target directory as `codedond`.
fn fake_lsp_binary() -> PathBuf {
    let engine = Path::new(env!("CARGO_BIN_EXE_codedond"));
    let directory = engine.parent().expect("target directory");
    let name = if cfg!(windows) {
        "codedon-fake-lsp.exe"
    } else {
        "codedon-fake-lsp"
    };
    let candidate = directory.join(name);
    assert!(
        candidate.exists(),
        "the fake LSP binary must be built next to codedond: {}",
        candidate.display()
    );
    candidate
}

struct WorkspaceFolder {
    temp: tempfile::TempDir,
    path: AbsolutePath,
}

impl WorkspaceFolder {
    fn new() -> Self {
        let temp = tempfile::TempDir::new().expect("workspace dir");
        std::fs::create_dir_all(temp.path().join(".git")).expect("git");
        std::fs::create_dir_all(temp.path().join("src")).expect("src");
        std::fs::write(
            temp.path().join("src/lib.rs"),
            "pub struct Store { items: Vec<u8> }\n\nimpl Store {\n    pub fn insert(&mut self, item: u8) { self.items.push(item); }\n}\n\npub fn parse_document(text: &str) -> usize { text.len() }\n",
        )
        .expect("lib.rs");
        std::fs::write(
            temp.path().join("web.ts"),
            "export function greet(name: string) { return name; }\nexport class Greeter { greet() { return 1; } }\n",
        )
        .expect("web.ts");
        std::fs::write(temp.path().join("notes.md"), "# Index notes\n").expect("notes");
        let path =
            AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("workspace path");
        Self { temp, path }
    }

    fn native(&self) -> &Path {
        self.temp.path()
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
    body::<codedon_api::ApiErrorBody>(response).code()
}

fn create_workspace(engine: &EngineProcess, folder: &WorkspaceFolder, trust: bool) -> WorkspaceId {
    let response = api(
        engine,
        json_request(
            "POST",
            "/v1/workspaces",
            &serde_json::json!({
                "path": folder.path.as_str(),
                "name": "step8",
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
    body::<WorkspaceResponse>(&response).workspace.id
}

fn wait_for_index(engine: &EngineProcess, workspace: &WorkspaceId) -> IndexStatusResponse {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let response = get_json(
            engine,
            &format!("/v1/index/status?workspace={}", workspace.as_str()),
        );
        assert_eq!(
            response.status,
            200,
            "{}",
            String::from_utf8_lossy(&response.body)
        );
        let status: IndexStatusResponse = body(&response);
        if status.state == "ready" {
            return status;
        }
        assert!(
            !matches!(status.state.as_str(), "limit"),
            "the index hit a cap: {status:?}"
        );
        assert!(
            Instant::now() < deadline,
            "the index did not become ready: {status:?}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn start_engine(fake_args: &str) -> EngineProcess {
    let data = TestDataDir::new();
    let fake = fake_lsp_binary();
    EngineProcess::spawn(
        data,
        &[
            ("CODEDON_TEST_LSP_SERVER", fake.to_string_lossy().as_ref()),
            ("CODEDON_TEST_LSP_ARGS", fake_args),
        ],
        false,
    )
}

#[test]
fn the_index_routes_build_and_search_a_workspace() {
    let engine = start_engine("--mode=normal");
    let folder = WorkspaceFolder::new();
    let workspace = create_workspace(&engine, &folder, true);

    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/index/rebuild",
            &serde_json::json!({ "workspace": workspace.as_str() }),
        ),
    );
    assert_eq!(
        response.status,
        202,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let status = wait_for_index(&engine, &workspace);
    assert_eq!(status.state, "ready");
    assert!(status.files_indexed >= 3, "{status:?}");
    assert!(status.analyzer_version.contains("codedon-index"));

    // Content search: the exact identifier, with a bounded snippet.
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/search/content",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "query": "parse_document",
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let content: ContentSearchResponse = body(&response);
    assert_eq!(content.hits.len(), 1, "{content:?}");
    assert_eq!(content.hits[0].path.as_str(), "src/lib.rs");
    assert!(!content.hits[0].snippets.is_empty());
    assert!(
        content.hits[0].snippets[0]
            .preview
            .contains("parse_document")
    );

    // Symbol search: the struct and the method with its container.
    let response = get_json(
        &engine,
        &format!(
            "/v1/search/symbols?workspace={}&q=insert",
            workspace.as_str()
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let symbols: SymbolSearchResponse = body(&response);
    assert!(
        symbols
            .hits
            .iter()
            .any(|hit| hit.name == "insert" && hit.container.as_deref() == Some("Store")),
        "{symbols:?}"
    );

    // Quick-open candidates (the UI ranks them).
    let response = get_json(
        &engine,
        &format!("/v1/search/paths?workspace={}&q=lib", workspace.as_str()),
    );
    let paths: PathSearchResponse = body(&response);
    assert!(
        paths
            .candidates
            .iter()
            .any(|candidate| candidate.path.as_str().contains("lib.rs")),
        "{paths:?}"
    );

    // An empty query is a typed refusal.
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/search/content",
            &serde_json::json!({ "workspace": workspace.as_str(), "query": "   " }),
        ),
    );
    assert_eq!(response.status, 422);
    assert_eq!(error_code(&response), ErrorCode::SearchQueryInvalid);
}

#[test]
fn the_lsp_routes_detect_start_request_and_publish_diagnostics() {
    let engine = start_engine("--mode=normal");
    let folder = WorkspaceFolder::new();
    let workspace = create_workspace(&engine, &folder, true);

    // Discovery: the fake is installed "for rust-analyzer", so detection reports it available.
    let response = get_json(
        &engine,
        &format!("/v1/lsp/servers?workspace={}", workspace.as_str()),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let servers: LspServersResponse = body(&response);
    let rust = servers
        .servers
        .iter()
        .find(|server| server.id == "rust-analyzer")
        .expect("rust-analyzer entry");
    assert_eq!(rust.state, "available", "{rust:?}");
    assert!(rust.pid.is_none(), "status must not spawn a server");

    // Open a document: this starts the server and pushes diagnostics.
    let text = "// 😀 MARK\nfn main() {}\n";
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/did_open",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "path": "src/lib.rs",
                "language": "rust",
                "version": 1,
                "text": text,
            }),
        ),
    );
    assert_eq!(
        response.status,
        204,
        "{}",
        String::from_utf8_lossy(&response.body)
    );

    // The hover result's positions are UTF-16 (the fake computes the column in its encoding).
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/request",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "path": "src/lib.rs",
                "method": "hover",
                "version": 1,
                "position": { "line": 0, "character": 0 },
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let hover: LspRequestResponse = body(&response);
    // "MARK" starts after "// 😀 " = 3 + 2 + 1 = 6 UTF-16 units.
    assert_eq!(hover.result["range"]["start"]["character"], 6, "{hover:?}");
    assert!(!hover.cancelled);

    // Diagnostics were published on the SSE ring as a typed `lsp.diagnostics` event.
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut diagnostics_path: Option<String> = None;
    while Instant::now() < deadline {
        let response = get_json(
            &engine,
            &format!(
                "/v1/events/replay?workspace={}&types=lsp.diagnostics",
                workspace.as_str()
            ),
        );
        assert_eq!(
            response.status,
            200,
            "{}",
            String::from_utf8_lossy(&response.body)
        );
        let replay: EventsReplayResponse = body(&response);
        if let Some(event) = replay
            .events
            .iter()
            .find(|event| event.event_type() == EventType::LspDiagnostics)
        {
            diagnostics_path = event.payload().as_lsp_fields().and_then(|(path, version)| {
                assert_eq!(version, Some(1));
                path
            });
            if diagnostics_path.is_some() {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(diagnostics_path.as_deref(), Some("src/lib.rs"));

    // A server entry becomes ready with its pid and negotiated encoding.
    let response = get_json(
        &engine,
        &format!("/v1/lsp/servers?workspace={}", workspace.as_str()),
    );
    let servers: LspServersResponse = body(&response);
    let rust: Vec<&LspServerEntryView> = servers
        .servers
        .iter()
        .filter(|server| server.id == "rust-analyzer")
        .collect();
    assert_eq!(rust[0].state, "ready", "{:?}", rust[0]);
    assert!(rust[0].pid.is_some());
    assert_eq!(rust[0].position_encoding.as_deref(), Some("utf-16"));
}

#[test]
fn the_edit_plan_previews_applies_and_refuses_stale_and_untrusted() {
    let engine = start_engine("--mode=normal");
    let folder = WorkspaceFolder::new();
    std::fs::write(folder.native().join("src/lib_2.rs"), "// old\n").expect("sibling");
    std::fs::write(folder.native().join("src/lib_3.rs"), "// old\n").expect("sibling");
    std::fs::write(folder.native().join("src/lib.rs"), "fn MARK() {}\n").expect("mark");
    let workspace = create_workspace(&engine, &folder, true);

    // Open the document so the server knows its text.
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/did_open",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "path": "src/lib.rs",
                "language": "rust",
                "version": 1,
                "text": "fn MARK() {}\n",
            }),
        ),
    );
    assert_eq!(response.status, 204);

    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/edit/preview",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "action": "rename",
                "path": "src/lib.rs",
                "position": { "line": 0, "character": 3 },
                "new_name": "RENAMED_MARK",
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let plan: LspEditPlanView = body(&response);
    assert!(!plan.plan_id.is_empty());
    assert!(
        plan.files
            .iter()
            .any(|file| file.path.as_str() == "src/lib.rs"),
        "{plan:?}"
    );
    assert_eq!(
        plan.files
            .iter()
            .find(|file| file.path.as_str() == "src/lib.rs")
            .map(|file| file.changed),
        Some(true)
    );

    // Stale: change a target between preview and apply; nothing is written.
    std::fs::write(folder.native().join("src/lib_3.rs"), "// changed\n").expect("change");
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/edit/apply",
            &serde_json::json!({ "workspace": workspace.as_str(), "plan_id": plan.plan_id }),
        ),
    );
    assert_eq!(
        response.status,
        409,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    assert_eq!(error_code(&response), ErrorCode::LspEditStale);
    assert_eq!(
        std::fs::read_to_string(folder.native().join("src/lib.rs")).expect("read"),
        "fn MARK() {}\n",
        "a stale plan must not write"
    );

    // A fresh preview applies.
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/edit/preview",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "action": "rename",
                "path": "src/lib.rs",
                "position": { "line": 0, "character": 3 },
                "new_name": "RENAMED_MARK",
            }),
        ),
    );
    let plan: LspEditPlanView = body(&response);
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/edit/apply",
            &serde_json::json!({ "workspace": workspace.as_str(), "plan_id": plan.plan_id }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let applied: LspEditApplyResponse = body(&response);
    assert!(!applied.applied.is_empty());
    assert_eq!(
        std::fs::read_to_string(folder.native().join("src/lib.rs")).expect("read"),
        "fn RENAMED_MARK() {}\n"
    );

    // An untrusted workspace never starts a server (research E90).
    let untrusted = create_workspace(&engine, &WorkspaceFolder::new(), false);
    let listed = get_json(
        &engine,
        &format!("/v1/lsp/servers?workspace={}", untrusted.as_str()),
    );
    assert_eq!(listed.status, 200, "listing is allowed");
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/request",
            &serde_json::json!({
                "workspace": untrusted.as_str(),
                "path": "src/lib.rs",
                "method": "hover",
                "position": { "line": 0, "character": 0 },
            }),
        ),
    );
    // `workspace_not_trusted` is 409 in the closed status mapping (the workspace exists, the
    // capability is gated).
    assert_eq!(
        response.status,
        409,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    assert_eq!(error_code(&response), ErrorCode::WorkspaceNotTrusted);
}

/// Small helpers the assertions need on `codedon_model` events.
trait LspEventFields {
    fn as_lsp_fields(&self) -> Option<(Option<String>, Option<i64>)>;
}

impl LspEventFields for codedon_model::EventPayload {
    fn as_lsp_fields(&self) -> Option<(Option<String>, Option<i64>)> {
        match self {
            codedon_model::EventPayload::Lsp(payload) => Some((
                payload.path.as_ref().map(|path| path.as_str().to_string()),
                payload.document_version,
            )),
            _ => None,
        }
    }
}
