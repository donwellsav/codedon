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

/// Poll `probe` until it returns `Some`, bounded by `timeout` (the server's configuration request
/// trails `initialize` by one engine round trip).
fn poll_until<T>(what: &str, timeout: Duration, mut probe: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(value) = probe() {
            return value;
        }
        assert!(
            Instant::now() < deadline,
            "{what}: condition not met within {timeout:?}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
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
fn the_search_routes_support_exclude_regex_and_context() {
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
    assert_eq!(response.status, 202);
    wait_for_index(&engine, &workspace);

    // The include filter keeps web.ts for `export`; excluding it removes the hit.
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/search/content",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "query": "export",
                "exclude_glob": "web**",
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let excluded: ContentSearchResponse = body(&response);
    assert!(
        excluded
            .hits
            .iter()
            .all(|hit| hit.path.as_str() != "web.ts"),
        "exclude_glob must remove web.ts: {excluded:?}"
    );

    // Context lines are real surrounding file lines, kept out of the match preview.
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/search/content",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "query": "parse_document",
                "context_lines": 2,
            }),
        ),
    );
    let with_context: ContentSearchResponse = body(&response);
    assert_eq!(with_context.hits.len(), 1, "{with_context:?}");
    let snippet = &with_context.hits[0].snippets[0];
    assert!(snippet.preview.contains("parse_document"), "{snippet:?}");
    assert_eq!(snippet.context_before.len(), 2, "{snippet:?}");
    assert_eq!(snippet.context_before[0], "}", "{snippet:?}");

    // The regex fallback is a bounded scan (FTS has no regex syntax) and never fakes FTS.
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/search/content",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "query": "fn\\s+parse_\\w+",
                "regex": true,
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let regex: ContentSearchResponse = body(&response);
    assert_eq!(regex.hits.len(), 1, "{regex:?}");
    assert_eq!(regex.hits[0].path.as_str(), "src/lib.rs");
    assert!(regex.hits[0].matches.unwrap_or(0) >= 1, "{regex:?}");

    // An invalid pattern is the typed query refusal, not a silent empty page.
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/search/content",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "query": "(",
                "regex": true,
            }),
        ),
    );
    assert_eq!(response.status, 422);
    assert_eq!(error_code(&response), ErrorCode::SearchQueryInvalid);

    // The path search takes the same exclude glob.
    let response = get_json(
        &engine,
        &format!(
            "/v1/search/paths?workspace={}&q=lib&exclude_glob=src%2F%2A%2A",
            workspace.as_str()
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let paths: PathSearchResponse = body(&response);
    assert!(
        paths
            .candidates
            .iter()
            .all(|candidate| candidate.path.as_str() != "src/lib.rs"),
        "{paths:?}"
    );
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

// ── phase B8.5 follow-up: the depth overlays and the LSP config surface ──────────────────────

fn depth_engine(fake_args: &str) -> (EngineProcess, WorkspaceFolder, WorkspaceId) {
    let engine = start_engine(fake_args);
    let folder = WorkspaceFolder::new();
    std::fs::write(folder.native().join("src/lib.rs"), "fn MARK() {}\n").expect("mark file");
    let workspace = create_workspace(&engine, &folder, true);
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
    (engine, folder, workspace)
}

/// The real-server shape: a server that advertises a provider but refuses a particular request with
/// `MethodNotFound` (rust-analyzer/tsserver do this for documents outside their project). The engine
/// answers its typed capability refusal (422), not an opaque server failure (502).
#[test]
fn a_method_not_found_from_an_advertised_server_is_a_capability_refusal() {
    let (engine, _folder, workspace) =
        depth_engine("--mode=normal --method-not-found=textDocument/hover");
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
                "position": { "line": 0, "character": 3 },
            }),
        ),
    );
    assert_eq!(
        response.status,
        422,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    assert_eq!(error_code(&response), ErrorCode::LspCapabilityMissing);
}

#[test]
fn the_lsp_depth_overlays_answer_with_utf16_positions() {
    for encoding in ["--mode=normal", "--position-encoding=utf-8"] {
        let (engine, _folder, workspace) = depth_engine(encoding);
        // Inlay hints: the engine translates a utf-8 server's column to UTF-16.
        let response = api(
            &engine,
            json_request(
                "POST",
                "/v1/lsp/inlay_hints",
                &serde_json::json!({
                    "workspace": workspace.as_str(),
                    "path": "src/lib.rs",
                    "version": 1,
                    "text": "fn MARK() {}\n",
                }),
            ),
        );
        assert_eq!(
            response.status,
            200,
            "{}",
            String::from_utf8_lossy(&response.body)
        );
        let hints: codedon_api::LspInlayHintsResponse = body(&response);
        assert_eq!(hints.hints.len(), 1, "{hints:?}");
        assert_eq!(hints.hints[0].label, "MARK: usize");
        assert_eq!(hints.hints[0].character, 3, "encoding {encoding}");
        assert_eq!(hints.hints[0].kind, "type");
        assert!(!hints.truncated);

        // Semantic tokens: decoded to absolute UTF-16 positions.
        let response = api(
            &engine,
            json_request(
                "POST",
                "/v1/lsp/semantic_tokens",
                &serde_json::json!({
                    "workspace": workspace.as_str(),
                    "path": "src/lib.rs",
                    "version": 1,
                    "text": "fn MARK() {}\n",
                }),
            ),
        );
        assert_eq!(
            response.status,
            200,
            "{}",
            String::from_utf8_lossy(&response.body)
        );
        let tokens: codedon_api::LspSemanticTokensResponse = body(&response);
        assert_eq!(tokens.tokens.len(), 1, "{tokens:?}");
        assert_eq!(tokens.tokens[0].token_type, "keyword");
        assert_eq!(tokens.tokens[0].character, 3, "encoding {encoding}");
        assert_eq!(tokens.tokens[0].length, 4);

        // Workspace symbols: the absolute file URI is projected to the workspace path.
        let response = api(
            &engine,
            json_request(
                "POST",
                "/v1/lsp/workspace_symbols",
                &serde_json::json!({
                    "workspace": workspace.as_str(),
                    "query": "MARK",
                    "language": "rust",
                }),
            ),
        );
        assert_eq!(
            response.status,
            200,
            "{}",
            String::from_utf8_lossy(&response.body)
        );
        let symbols: codedon_api::LspWorkspaceSymbolsResponse = body(&response);
        assert_eq!(symbols.symbols.len(), 1, "{symbols:?}");
        assert_eq!(symbols.symbols[0].path.as_str(), "src/lib.rs");
        assert_eq!(symbols.symbols[0].line, 0);
        assert_eq!(symbols.symbols[0].character, 3, "encoding {encoding}");
        assert_eq!(symbols.refused, 0);

        // Code lenses are the generic table's document verb (no dedicated route).
        let response = api(
            &engine,
            json_request(
                "POST",
                "/v1/lsp/request",
                &serde_json::json!({
                    "workspace": workspace.as_str(),
                    "path": "src/lib.rs",
                    "method": "codeLens",
                    "version": 1,
                    "text": "fn MARK() {}\n",
                }),
            ),
        );
        assert_eq!(
            response.status,
            200,
            "{}",
            String::from_utf8_lossy(&response.body)
        );
        let lenses: codedon_api::LspRequestResponse = body(&response);
        assert_eq!(lenses.result[0]["command"]["title"], "2 references");

        // The code-action request carries the selection range; preview uses it too.
        let range = serde_json::json!({
            "start": { "line": 0, "character": 3 },
            "end": { "line": 0, "character": 7 }
        });
        let response = api(
            &engine,
            json_request(
                "POST",
                "/v1/lsp/request",
                &serde_json::json!({
                    "workspace": workspace.as_str(),
                    "path": "src/lib.rs",
                    "method": "codeAction",
                    "version": 1,
                    "position": { "line": 0, "character": 3 },
                    "range": range,
                    "text": "fn MARK() {}\n",
                }),
            ),
        );
        assert_eq!(
            response.status,
            200,
            "{}",
            String::from_utf8_lossy(&response.body)
        );
        let actions: codedon_api::LspRequestResponse = body(&response);
        assert_eq!(actions.result[0]["data"]["requestedRange"], range);
        let response = api(
            &engine,
            json_request(
                "POST",
                "/v1/lsp/edit/preview",
                &serde_json::json!({
                    "workspace": workspace.as_str(),
                    "action": "code_action",
                    "path": "src/lib.rs",
                    "position": { "line": 0, "character": 3 },
                    "range": range,
                    "index": 0,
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
        assert!(
            plan.files
                .iter()
                .any(|file| file.path.as_str() == "src/lib.rs"),
            "{plan:?}"
        );
    }
}

#[test]
fn the_lsp_config_route_lists_edits_disables_and_imports() {
    let engine = start_engine("--mode=normal");
    let folder = WorkspaceFolder::new();
    let workspace = create_workspace(&engine, &folder, true);

    // GET: every registry row, source registry.
    let response = get_json(
        &engine,
        &format!("/v1/lsp/config?workspace={}", workspace.as_str()),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let config: codedon_api::LspConfigResponse = body(&response);
    let rust = config
        .servers
        .iter()
        .find(|server| server.id == "rust-analyzer")
        .expect("rust-analyzer row");
    assert!(rust.enabled);
    assert_eq!(rust.source, "registry");
    assert_eq!(config.max_servers_total, 5);

    // PUT: disable rust-analyzer; the state becomes disabled and a request is refused.
    let response = api(
        &engine,
        json_request(
            "PUT",
            "/v1/lsp/config",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "servers": [{ "id": "rust-analyzer", "enabled": false }],
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let config: codedon_api::LspConfigResponse = body(&response);
    let rust = config
        .servers
        .iter()
        .find(|server| server.id == "rust-analyzer")
        .expect("rust-analyzer row");
    assert!(!rust.enabled);
    assert_eq!(rust.source, "user");
    assert_eq!(rust.state, "disabled");

    // A disabled server is never started: the request is a typed refusal.
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/request",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "path": "src/lib.rs",
                "method": "hover",
                "position": { "line": 0, "character": 0 },
                "text": "fn MARK() {}\n",
            }),
        ),
    );
    assert_eq!(
        response.status,
        404,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    assert_eq!(error_code(&response), ErrorCode::LspServerNotFound);

    // PUT: re-enable it and reset the stored overrides; the row returns to the registry source.
    let response = api(
        &engine,
        json_request(
            "PUT",
            "/v1/lsp/config",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "servers": [{ "id": "rust-analyzer", "enabled": true }],
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let config: codedon_api::LspConfigResponse = body(&response);
    let rust = config
        .servers
        .iter()
        .find(|server| server.id == "rust-analyzer")
        .expect("rust-analyzer row");
    assert!(rust.enabled);
    assert_eq!(rust.source, "user");
}

#[test]
fn the_lsp_config_import_and_detect_routes_import_the_old_shapes() {
    let engine = start_engine("--mode=normal");
    let folder = WorkspaceFolder::new();
    let workspace = create_workspace(&engine, &folder, true);

    // The settings envelope shape.
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/config/import",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "config": {
                    "lsp": {
                        "servers": {
                            "rust-analyzer": {
                                "path": "C:/tools/rust-analyzer.exe",
                                "args": ["--log-file", "ra.log"],
                                "initialization_options": { "checkOnSave": false }
                            },
                            "not-a-server": { "path": "x" }
                        }
                    }
                }
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let imported: codedon_api::LspConfigImportResponse = body(&response);
    assert_eq!(imported.imported, vec!["rust-analyzer".to_string()]);
    assert_eq!(imported.skipped.len(), 1);
    assert_eq!(imported.skipped[0].id, "not-a-server");
    let rust = imported
        .config
        .servers
        .iter()
        .find(|server| server.id == "rust-analyzer")
        .expect("row");
    assert_eq!(rust.path.as_deref(), Some("C:/tools/rust-analyzer.exe"));
    assert_eq!(
        rust.args,
        vec!["--log-file".to_string(), "ra.log".to_string()]
    );
    assert_eq!(rust.source, "user");

    // The old array-of-rows shape.
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/config/import",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "config": {
                    "servers": [
                        { "id": "gopls", "enabled": false },
                        { "id": "pyright" }
                    ]
                }
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let imported: codedon_api::LspConfigImportResponse = body(&response);
    assert_eq!(imported.imported.len(), 2, "{imported:?}");
    let gopls = imported
        .config
        .servers
        .iter()
        .find(|server| server.id == "gopls")
        .expect("gopls row");
    assert!(!gopls.enabled);

    // Detect re-probes and returns the same status shape as GET /v1/lsp/servers.
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/config/detect",
            &serde_json::json!({ "workspace": workspace.as_str() }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let servers: LspServersResponse = body(&response);
    assert!(
        servers
            .servers
            .iter()
            .any(|server| server.id == "rust-analyzer"),
        "{servers:?}"
    );
}

// ── schema revision 23: code lenses, executeCommand, pull diagnostics, workspace config ──────

#[test]
fn the_lsp_code_lens_and_execute_command_routes_are_honest() {
    let (engine, _folder, workspace) = depth_engine("--mode=normal");
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/code_lenses",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "path": "src/lib.rs",
                "version": 1,
                "text": "fn MARK() {}\n",
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let lenses: codedon_api::LspCodeLensesResponse = body(&response);
    assert!(lenses.resolved, "the fake advertises resolve support");
    assert_eq!(lenses.lenses.len(), 3, "{lenses:?}");
    assert_eq!(lenses.lenses[0].title, "2 references");
    let read_only = lenses.lenses[0].command.as_ref().expect("command");
    assert_eq!(read_only.id, "fake.showReferences");
    assert!(read_only.executable);
    assert!(!read_only.mutating);
    assert!(!read_only.arguments.is_empty());
    // The second lens needed `codeLens/resolve`; it is resolved and executable.
    assert_eq!(lenses.lenses[1].title, "Resolved lens");
    assert_eq!(
        lenses.lenses[1]
            .command
            .as_ref()
            .map(|command| command.id.as_str()),
        Some("fake.showReferences")
    );
    // The third lens's command is a mutation and must be confirmed.
    let mutating = lenses.lenses[2].command.as_ref().expect("command");
    assert_eq!(mutating.id, "fake.rename");
    assert!(mutating.mutating);

    // A read-only command runs without a confirmation token.
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/execute_command",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "command": "fake.showReferences",
                "arguments": ["file:///work/src/lib.rs"],
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let executed: codedon_api::LspExecuteCommandResponse = body(&response);
    assert!(!executed.mutating);
    assert!(executed.plan.is_none());

    // A mutating command without the token is a typed refusal, and nothing is written.
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/execute_command",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "command": "fake.rename",
                "arguments": [codedon_lsp::path_to_file_uri(&_folder.native().join("src/lib.rs"))],
            }),
        ),
    );
    assert_eq!(response.status, 403);
    assert_eq!(error_code(&response), ErrorCode::LspConfirmationRequired);

    // With the token the command runs; its WorkspaceEdit comes back as a preview plan, never applied.
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/execute_command",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "command": "fake.rename",
                "arguments": [codedon_lsp::path_to_file_uri(&_folder.native().join("src/lib.rs"))],
                "confirm": "run",
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let executed: codedon_api::LspExecuteCommandResponse = body(&response);
    assert!(executed.mutating);
    let plan = executed.plan.expect("the edit is a preview plan");
    assert!(
        plan.files
            .iter()
            .any(|file| file.path.as_str() == "src/lib.rs"),
        "{plan:?}"
    );
    assert_eq!(
        std::fs::read_to_string(_folder.native().join("src/lib.rs")).expect("read"),
        "fn MARK() {}\n",
        "executing the command must not apply its edit"
    );

    // A command the server does not advertise is a capability refusal, not a silent no-op.
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/execute_command",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "command": "unadvertised.command",
            }),
        ),
    );
    assert_eq!(response.status, 422);
    assert_eq!(error_code(&response), ErrorCode::LspCapabilityMissing);
}

#[test]
fn the_lsp_code_lens_route_refuses_commands_when_execution_is_not_advertised() {
    let (engine, _folder, workspace) = depth_engine("--no-execute-command");
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/code_lenses",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "path": "src/lib.rs",
                "version": 1,
                "text": "fn MARK() {}\n",
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let lenses: codedon_api::LspCodeLensesResponse = body(&response);
    for lens in &lenses.lenses {
        if let Some(command) = &lens.command {
            assert!(!command.executable, "{lens:?}");
            assert_eq!(lens.refused.as_deref(), Some("client_command"));
        }
    }
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/execute_command",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "command": "fake.showReferences",
            }),
        ),
    );
    assert_eq!(response.status, 422);
    assert_eq!(error_code(&response), ErrorCode::LspCapabilityMissing);
}

#[test]
fn the_lsp_pull_diagnostics_route_falls_back_to_push_when_unsupported() {
    let (engine, _folder, workspace) = depth_engine("--mode=normal");
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/diagnostics",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "path": "src/lib.rs",
                "version": 1,
                "text": "fn MARK() {}\n",
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let pull: codedon_api::LspPullDiagnosticsResponse = body(&response);
    assert!(pull.supported);
    assert!(!pull.unchanged);
    assert_eq!(pull.document_version, Some(1));
    assert_eq!(pull.diagnostics.len(), 1, "{pull:?}");
    assert_eq!(
        pull.diagnostics[0].message,
        "fake pulled diagnostic on MARK"
    );
    assert_eq!(pull.diagnostics[0].range.start.character, 3);
    assert_eq!(pull.result_id.as_deref(), Some("fake-result-1"));

    // The next pull with the previous id is `unchanged`: the UI keeps its current set.
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/diagnostics",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "path": "src/lib.rs",
                "version": 1,
                "text": "fn MARK() {}\n",
                "previous_result_id": "fake-result-1",
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let pull: codedon_api::LspPullDiagnosticsResponse = body(&response);
    assert!(pull.supported);
    assert!(pull.unchanged);
    assert!(pull.diagnostics.is_empty());

    // A push-only server is a fallback, not an error.
    let (engine, _folder, workspace) = depth_engine("--no-pull-diagnostics");
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/diagnostics",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "path": "src/lib.rs",
                "version": 1,
                "text": "fn MARK() {}\n",
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let pull: codedon_api::LspPullDiagnosticsResponse = body(&response);
    assert!(!pull.supported);
    assert!(pull.diagnostics.is_empty());
}

#[test]
fn the_lsp_config_workspace_scope_round_trips_and_restarts_the_server() {
    let (engine, folder, workspace) = depth_engine("--mode=normal");
    // A first request starts the fake server and records its pid.
    let response = get_json(
        &engine,
        &format!("/v1/lsp/servers?workspace={}", workspace.as_str()),
    );
    assert_eq!(response.status, 200);
    let servers: LspServersResponse = body(&response);
    let first_pid = servers
        .servers
        .iter()
        .find(|server| server.id == "rust-analyzer")
        .and_then(|server| server.pid)
        .expect("running fake server");

    // GET: no workspace layer yet.
    let response = get_json(
        &engine,
        &format!("/v1/lsp/config?workspace={}", workspace.as_str()),
    );
    assert_eq!(response.status, 200);
    let config: codedon_api::LspConfigResponse = body(&response);
    let layer = config.workspace.expect("workspace layer view");
    assert!(!layer.present);
    assert_eq!(layer.path, ".codedon/lsp.json");

    // PUT with scope workspace writes the file and marks the source `workspace`.
    let response = api(
        &engine,
        json_request(
            "PUT",
            "/v1/lsp/config",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "scope": "workspace",
                "servers": [{
                    "id": "rust-analyzer",
                    "initialization_options": { "checkOnSave": false }
                }],
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let config: codedon_api::LspConfigResponse = body(&response);
    let rust = config
        .servers
        .iter()
        .find(|server| server.id == "rust-analyzer")
        .expect("row");
    assert_eq!(rust.source, "workspace");
    assert_eq!(
        rust.initialization_options,
        Some(serde_json::json!({ "checkOnSave": false }))
    );
    assert!(config.workspace.expect("layer").present);
    let written = std::fs::read_to_string(folder.native().join(".codedon/lsp.json"))
        .expect("workspace config file");
    assert!(written.contains("checkOnSave"), "{written}");

    // The running server was restarted so the new initializationOptions are in effect.
    let response = get_json(
        &engine,
        &format!("/v1/lsp/servers?workspace={}", workspace.as_str()),
    );
    assert_eq!(response.status, 200);
    let servers: LspServersResponse = body(&response);
    let restarted_pid = servers
        .servers
        .iter()
        .find(|server| server.id == "rust-analyzer")
        .and_then(|server| server.pid)
        .expect("restarted fake server");
    assert_ne!(
        first_pid, restarted_pid,
        "the config change restarts the server"
    );

    // A user-layer change does not erase the workspace layer.
    let response = api(
        &engine,
        json_request(
            "PUT",
            "/v1/lsp/config",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "servers": [{ "id": "rust-analyzer", "args": ["--mode=normal"] }],
            }),
        ),
    );
    assert_eq!(response.status, 200);
    let config: codedon_api::LspConfigResponse = body(&response);
    let rust = config
        .servers
        .iter()
        .find(|server| server.id == "rust-analyzer")
        .expect("row");
    assert_eq!(rust.source, "workspace", "the workspace layer wins");
    assert_eq!(
        rust.initialization_options,
        Some(serde_json::json!({ "checkOnSave": false }))
    );

    // An unknown scope is refused rather than guessed.
    let response = api(
        &engine,
        json_request(
            "PUT",
            "/v1/lsp/config",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "scope": "galaxy",
                "servers": [],
            }),
        ),
    );
    assert_eq!(response.status, 400);
}

#[test]
fn the_lsp_config_workspace_import_targets_the_workspace_layer() {
    let engine = start_engine("--mode=normal");
    let folder = WorkspaceFolder::new();
    let workspace = create_workspace(&engine, &folder, true);
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/config/import",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "scope": "workspace",
                "config": {
                    "lsp": { "servers": {
                        "pyright": { "args": ["--stdio"], "enabled": false }
                    } }
                },
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let imported: codedon_api::LspConfigImportResponse = body(&response);
    assert_eq!(imported.imported, vec!["pyright".to_string()]);
    let pyright = imported
        .config
        .servers
        .iter()
        .find(|server| server.id == "pyright")
        .expect("row");
    assert_eq!(pyright.source, "workspace");
    assert!(!pyright.enabled);
    let written = std::fs::read_to_string(folder.native().join(".codedon/lsp.json"))
        .expect("workspace config file");
    assert!(written.contains("pyright"), "{written}");
}

// ── schema revision 26: LSP polish (delta tokens, hint acceptance, watch, routing) ──────────

fn lsp_server_pid(engine: &EngineProcess, workspace: &WorkspaceId, id: &str) -> Option<u32> {
    let response = get_json(
        engine,
        &format!("/v1/lsp/servers?workspace={}", workspace.as_str()),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let servers: LspServersResponse = body(&response);
    servers
        .servers
        .iter()
        .find(|server| server.id == id)
        .and_then(|server| server.pid)
}

fn semantic_tokens_request(workspace: &WorkspaceId, text: &str) -> serde_json::Value {
    serde_json::json!({
        "workspace": workspace.as_str(),
        "path": "src/lib.rs",
        "version": 1,
        "text": text,
    })
}

#[test]
fn the_semantic_token_route_uses_deltas_and_survives_a_stale_result_id() {
    // Delta-capable fake: the first call is full (keyword), the second is a delta (function).
    let (engine, _folder, workspace) = depth_engine("--mode=normal");
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/semantic_tokens",
            &semantic_tokens_request(&workspace, "fn MARK() {}\n"),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let first: codedon_api::LspSemanticTokensResponse = body(&response);
    assert_eq!(first.tokens.len(), 1);
    assert_eq!(first.tokens[0].token_type, "keyword");
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/semantic_tokens",
            &semantic_tokens_request(&workspace, "fn MARK() {}\n"),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let second: codedon_api::LspSemanticTokensResponse = body(&response);
    assert_eq!(second.tokens.len(), 1);
    assert_eq!(
        second.tokens[0].token_type, "function",
        "the delta edit was applied: {second:?}"
    );
    assert_eq!(second.tokens[0].character, first.tokens[0].character);

    // A stale `resultId`: the delta hop fails, the engine falls back to `full` and answers.
    let (engine, _folder, workspace) = depth_engine("--semantic-stale");
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/semantic_tokens",
            &semantic_tokens_request(&workspace, "fn MARK() {}\n"),
        ),
    );
    assert_eq!(response.status, 200);
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/semantic_tokens",
            &semantic_tokens_request(&workspace, "fn MARK() {}\n"),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "a stale resultId must fall back to full, not fail: {}",
        String::from_utf8_lossy(&response.body)
    );
    let fallback: codedon_api::LspSemanticTokensResponse = body(&response);
    assert_eq!(fallback.tokens.len(), 1);
    assert_eq!(fallback.tokens[0].token_type, "keyword");

    // A range-only server: the engine consumes `semanticTokens/range` instead of `full`.
    let (engine, _folder, workspace) = depth_engine("--no-semantic-full");
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/semantic_tokens",
            &semantic_tokens_request(&workspace, "fn MARK() {}\n"),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let ranged: codedon_api::LspSemanticTokensResponse = body(&response);
    assert_eq!(ranged.tokens.len(), 1);
    assert_eq!(ranged.tokens[0].token_type, "keyword");
    assert_eq!(ranged.tokens[0].character, 3);
}

#[test]
fn the_inlay_hint_acceptance_route_is_a_preview_plan_never_a_write() {
    let (engine, folder, workspace) = depth_engine("--inlay-edits");
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/edit/preview",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "action": "inlay_hint",
                "path": "src/lib.rs",
                "position": { "line": 0, "character": 3 },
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
    assert!(
        plan.files
            .iter()
            .any(|file| file.path.as_str() == "src/lib.rs" && file.changed),
        "{plan:?}"
    );
    assert_eq!(
        std::fs::read_to_string(folder.native().join("src/lib.rs")).expect("read"),
        "fn MARK() {}\n",
        "previewing an accepted hint writes nothing"
    );
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/edit/apply",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "plan_id": plan.plan_id,
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    assert_eq!(
        std::fs::read_to_string(folder.native().join("src/lib.rs")).expect("read"),
        "fn MARK: usize() {}\n"
    );

    // A display-only hint (no `textEdits`) is a typed refusal, never an empty plan.
    let (engine, _folder, workspace) = depth_engine("--mode=normal");
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/edit/preview",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "action": "inlay_hint",
                "path": "src/lib.rs",
                "position": { "line": 0, "character": 3 },
            }),
        ),
    );
    assert_eq!(
        response.status,
        403,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    assert_eq!(error_code(&response), ErrorCode::LspEditTargetRefused);
    let error: codedon_api::ApiErrorBody = body(&response);
    let details = serde_json::to_string(&error).unwrap_or_default();
    assert!(
        details.contains("inlay_hint_without_edit"),
        "the refusal names the reason: {details}"
    );
}

#[test]
fn the_config_watcher_reloads_an_externally_edited_workspace_layer() {
    let (engine, folder, workspace) = depth_engine("--mode=normal");
    let first_pid = lsp_server_pid(&engine, &workspace, "rust-analyzer").expect("running server");
    // The editor did not write this file: an external process did.
    std::fs::create_dir_all(folder.native().join(".codedon")).expect("codedon dir");
    std::fs::write(
        folder.native().join(".codedon/lsp.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "lsp": { "servers": { "rust-analyzer": {
                "initialization_options": { "watched": true }
            } } }
        }))
        .expect("json"),
    )
    .expect("write workspace layer");
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let response = get_json(
            &engine,
            &format!("/v1/lsp/config?workspace={}", workspace.as_str()),
        );
        assert_eq!(response.status, 200);
        let config: codedon_api::LspConfigResponse = body(&response);
        let rust = config
            .servers
            .iter()
            .find(|server| server.id == "rust-analyzer")
            .expect("row");
        let layer_present = config.workspace.as_ref().is_some_and(|layer| layer.present);
        let watched = rust.initialization_options == Some(serde_json::json!({ "watched": true }));
        let restarted = lsp_server_pid(&engine, &workspace, "rust-analyzer")
            .is_some_and(|pid| pid != first_pid);
        if layer_present && watched && restarted {
            assert_eq!(rust.source, "workspace");
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the watcher did not apply the workspace layer: present={layer_present} watched={watched} restarted={restarted} rust={rust:?}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn the_config_watcher_reloads_an_externally_edited_user_layer() {
    let engine = start_engine("--mode=normal");
    let folder = WorkspaceFolder::new();
    let workspace = create_workspace(&engine, &folder, true);
    // Start a server through a real request.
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
                "text": "fn MARK() {}\n",
            }),
        ),
    );
    assert_eq!(response.status, 200);
    assert!(lsp_server_pid(&engine, &workspace, "rust-analyzer").is_some());
    // Externally disable the server in the user layer.
    std::fs::write(
        engine.data_dir.native().join("lsp.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "servers": { "rust-analyzer": { "enabled": false } }
        }))
        .expect("json"),
    )
    .expect("write user layer");
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let response = get_json(
            &engine,
            &format!("/v1/lsp/config?workspace={}", workspace.as_str()),
        );
        assert_eq!(response.status, 200);
        let config: codedon_api::LspConfigResponse = body(&response);
        let rust = config
            .servers
            .iter()
            .find(|server| server.id == "rust-analyzer")
            .expect("row");
        let stopped = lsp_server_pid(&engine, &workspace, "rust-analyzer").is_none();
        if !rust.enabled && rust.state == "disabled" && stopped {
            assert_eq!(rust.source, "user");
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the watcher did not apply the user layer: {rust:?} stopped={stopped}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn signature_trigger_characters_come_from_the_server() {
    let (engine, _folder, workspace) = depth_engine("--mode=normal");
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/request",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "path": "src/lib.rs",
                "method": "signatureTriggers",
                "version": 1,
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let probe: LspRequestResponse = body(&response);
    assert_eq!(
        probe.result["triggerCharacters"],
        serde_json::json!(["(", ","])
    );
    assert_eq!(probe.result["supported"], serde_json::json!(true));

    // A server declaring unusual triggers is obeyed verbatim.
    let (engine, _folder, workspace) = depth_engine("--signature-triggers=;,<");
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/request",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "path": "src/lib.rs",
                "method": "signatureTriggers",
                "version": 1,
            }),
        ),
    );
    let probe: LspRequestResponse = body(&response);
    assert_eq!(
        probe.result["triggerCharacters"],
        serde_json::json!([";", "<"])
    );
}

fn start_engine_without_fake_args() -> EngineProcess {
    let data = TestDataDir::new();
    let fake = fake_lsp_binary();
    EngineProcess::spawn(
        data,
        &[("CODEDON_TEST_LSP_SERVER", fake.to_string_lossy().as_ref())],
        false,
    )
}

#[test]
fn execute_command_selects_the_servers_language_from_its_arguments() {
    let engine = start_engine_without_fake_args();
    let folder = WorkspaceFolder::new();
    let workspace = create_workspace(&engine, &folder, true);
    // Give each server a distinct name; with the path override and no test argv, the workspace
    // layer's args reach the child process.
    let response = api(
        &engine,
        json_request(
            "PUT",
            "/v1/lsp/config",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "scope": "workspace",
                "servers": [
                    { "id": "rust-analyzer", "args": ["--fake-name=ra"] },
                    { "id": "typescript-language-server", "args": ["--fake-name=ts"] },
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
    let rust_uri = codedon_lsp::path_to_file_uri(&folder.native().join("src/lib.rs"));
    let ts_uri = codedon_lsp::path_to_file_uri(&folder.native().join("web.ts"));
    for (uri, expected) in [(&rust_uri, "ra"), (&ts_uri, "ts")] {
        let response = api(
            &engine,
            json_request(
                "POST",
                "/v1/lsp/execute_command",
                &serde_json::json!({
                    "workspace": workspace.as_str(),
                    "command": "fake.showReferences",
                    "arguments": [uri],
                }),
            ),
        );
        assert_eq!(
            response.status,
            200,
            "{}",
            String::from_utf8_lossy(&response.body)
        );
        let executed: codedon_api::LspExecuteCommandResponse = body(&response);
        assert_eq!(
            executed.result["server"], expected,
            "the {expected} server executed the command: {executed:?}"
        );
    }
}
// ── real code-lens round: a safe runnable becomes a durable job, an unsafe one is refused ────

/// A `rust-analyzer.runSingle` lens carrying a cargo runnable is a **real codedon job** (visible
/// through `/v1/jobs`, bounded, cancellable), and a shell runnable is a typed read-only refusal with
/// its stable reason. The command is never forwarded to the language server, and the run always
/// requires the explicit confirmation token.
#[test]
fn a_safe_code_lens_runnable_becomes_a_durable_job_and_a_shell_is_refused() {
    let (engine, _folder, workspace) = depth_engine("--mode=normal --runnable-lens");
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/code_lenses",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "path": "src/lib.rs",
                "version": 1,
                "text": "fn MARK() {}\n",
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let lenses: codedon_api::LspCodeLensesResponse = body(&response);
    assert_eq!(lenses.lenses.len(), 2, "{lenses:?}");
    let run = lenses.lenses[0].command.as_ref().expect("run command");
    assert_eq!(run.id, "rust-analyzer.runSingle");
    assert!(run.executable, "a safe runnable is executable by codedon");
    assert!(run.mutating, "a run executes project code and is confirmed");
    assert_eq!(lenses.lenses[0].refused, None);
    let shell = lenses.lenses[1].command.as_ref().expect("shell command");
    assert!(!shell.executable, "a shell runnable is never executable");
    assert_eq!(
        lenses.lenses[1].refused.as_deref(),
        Some("runnable_not_cargo")
    );

    // Without the confirmation token the run is refused and nothing starts.
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/execute_command",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "command": run.id,
                "arguments": run.arguments,
            }),
        ),
    );
    assert_eq!(response.status, 403);
    assert_eq!(error_code(&response), ErrorCode::LspConfirmationRequired);

    // With the token it becomes a durable job with the exact shell-free argv.
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/execute_command",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "command": run.id,
                "arguments": run.arguments,
                "confirm": "run",
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let executed: codedon_api::LspExecuteCommandResponse = body(&response);
    assert!(executed.mutating);
    assert!(executed.plan.is_none());
    assert_eq!(executed.result["codedon"]["kind"], "job");
    assert_eq!(
        executed.result["codedon"]["argv"],
        serde_json::json!([
            "cargo",
            "test",
            "--package",
            "fixture",
            "--lib",
            "--",
            "MARK",
            "--exact"
        ])
    );
    let job_id = executed.result["codedon"]["job"]["id"]
        .as_str()
        .expect("job id")
        .to_string();
    assert_eq!(executed.result["codedon"]["job"]["kind"], "lsp_runnable");
    let response = get_json(&engine, &format!("/v1/jobs/{job_id}"));
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let job: codedon_api::JobView = body(&response);
    assert_eq!(job.kind, "lsp_runnable");
    assert_eq!(
        job.argv,
        vec![
            "cargo",
            "test",
            "--package",
            "fixture",
            "--lib",
            "--",
            "MARK",
            "--exact"
        ]
    );
    assert_eq!(job.label.as_deref(), Some("test MARK"));

    // The shell runnable is a typed refusal with its stable reason, not a silent no-op.
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/execute_command",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "command": shell.id,
                "arguments": shell.arguments,
                "confirm": "run",
            }),
        ),
    );
    assert_eq!(response.status, 422);
    assert_eq!(error_code(&response), ErrorCode::LspCapabilityMissing);
    let error: codedon_api::ApiErrorBody = body(&response);
    assert_eq!(
        error
            .details()
            .and_then(|details| details.get("reason"))
            .and_then(|value| value.as_str()),
        Some("runnable_not_cargo"),
        "{error:?}"
    );
}
/// The engine's LSP configuration layers feed the real `workspace/configuration` answer: a
/// workspace-layer `settings` object merges over the compiled rust-analyzer lens defaults, the fake
/// server requests the section, and `fake.echo` proves the client answered with the merged tree.
#[test]
fn the_workspace_lsp_settings_are_answered_to_the_server() {
    let engine = start_engine("--mode=normal --request-configuration");
    let folder = WorkspaceFolder::new();
    let codedon_dir = folder.native().join(".codedon");
    std::fs::create_dir_all(&codedon_dir).expect("codedon dir");
    std::fs::write(
        codedon_dir.join("lsp.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "lsp": {
                "servers": {
                    "rust-analyzer": {
                        "settings": {
                            "lens": {
                                "debug": { "enable": true },
                                "references": { "method": { "enable": false } }
                            }
                        }
                    }
                }
            }
        }))
        .expect("settings json"),
    )
    .expect("workspace lsp.json");
    let workspace = create_workspace(&engine, &folder, true);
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
    let echo = poll_until("the configuration answer", Duration::from_secs(10), || {
        let response = api(
            &engine,
            json_request(
                "POST",
                "/v1/lsp/execute_command",
                &serde_json::json!({
                    "workspace": workspace.as_str(),
                    "command": "fake.echo",
                    "confirm": "run",
                }),
            ),
        );
        if response.status != 200 {
            return None;
        }
        let executed: codedon_api::LspExecuteCommandResponse = body(&response);
        let configuration = &executed.result["configuration"];
        (configuration.is_array() && executed.result["didChangeSettings"].is_object())
            .then(|| executed.result.clone())
    });
    let answer = &echo["configuration"];
    assert_eq!(
        answer[0]["lens"]["debug"]["enable"],
        serde_json::json!(true),
        "the workspace layer's settings must win: {echo}"
    );
    assert_eq!(
        answer[0]["lens"]["references"]["method"]["enable"],
        serde_json::json!(false),
        "the user value must win over the compiled default: {echo}"
    );
    assert_eq!(
        answer[0]["lens"]["enable"],
        serde_json::json!(true),
        "the compiled default survives the merge: {echo}"
    );
    assert_eq!(answer[1], serde_json::Value::Null);
    assert_eq!(answer[2], serde_json::Value::Null);
    assert_eq!(
        echo["didChangeSettings"]["rust-analyzer"]["lens"]["debug"]["enable"],
        serde_json::json!(true)
    );
}

// ── code-lens debug/update round: the Debug lens builds one executable then starts a real DAP
//    session; the Update Tests lens is a separately confirmed snapshot-update job ──────────────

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
        "the fake DAP adapter must be built for this test: {}",
        candidate.display()
    );
    candidate
}

/// A workspace that is a real (tiny, dependency-free) cargo crate, so the debug lens's bounded build
/// really runs, plus the fake LSP's 1.99.0 debug/update lens matrix and the fake DAP adapter.
fn debug_lens_engine() -> (EngineProcess, WorkspaceFolder, WorkspaceId) {
    let data = TestDataDir::new();
    let lsp = fake_lsp_binary();
    let dap = fake_dap_binary();
    let engine = EngineProcess::spawn(
        data,
        &[
            ("CODEDON_TEST_LSP_SERVER", lsp.to_string_lossy().as_ref()),
            ("CODEDON_TEST_LSP_ARGS", "--mode=normal --debug-lens"),
            ("CODEDON_TEST_DAP_ADAPTER", dap.to_string_lossy().as_ref()),
            ("CODEDON_TEST_DAP_ARGS", "--mode=normal"),
        ],
        false,
    );
    let folder = WorkspaceFolder::new();
    std::fs::create_dir_all(folder.native().join("src")).expect("src dir");
    std::fs::write(
        folder.native().join("Cargo.toml"),
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\n",
    )
    .expect("Cargo.toml");
    std::fs::write(
        folder.native().join("src/lib.rs"),
        "#[test]\nfn MARK() {\n    assert_eq!(1 + 1, 2);\n}\n",
    )
    .expect("lib.rs");
    let workspace = create_workspace(&engine, &folder, true);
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
                "text": "#[test]\nfn MARK() {\n    assert_eq!(1 + 1, 2);\n}\n",
            }),
        ),
    );
    assert_eq!(response.status, 204);
    (engine, folder, workspace)
}

fn code_lens_probe(
    engine: &EngineProcess,
    workspace: &WorkspaceId,
) -> codedon_api::LspCodeLensesResponse {
    let response = api(
        engine,
        json_request(
            "POST",
            "/v1/lsp/code_lenses",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "path": "src/lib.rs",
                "version": 1,
                "text": "#[test]\nfn MARK() {\n    assert_eq!(1 + 1, 2);\n}\n",
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    body(&response)
}

/// The Debug lens is executable but always confirmed; its execution runs the bounded cargo build and
/// then a **real DAP session** through the DAP service (the fake adapter is a real separate process on
/// the same stdio contract). The Update Tests lens is a `runSingle` lens with its own confirmation
/// token and its own durable job kind.
#[test]
fn a_debug_lens_starts_a_real_dap_session_and_an_update_lens_is_a_confirmed_job() {
    let (engine, _folder, workspace) = debug_lens_engine();
    let lenses = code_lens_probe(&engine, &workspace);
    assert_eq!(lenses.lenses.len(), 4, "{lenses:?}");
    let run = lenses.lenses[0].command.as_ref().expect("run command");
    assert_eq!(run.id, "rust-analyzer.runSingle");
    assert!(run.executable);
    let debug = lenses.lenses[1].command.as_ref().expect("debug command");
    assert_eq!(debug.id, "rust-analyzer.debugSingle");
    assert!(
        debug.executable,
        "a classifiable debug runnable is executable by codedon"
    );
    assert!(debug.mutating, "a debug launch must be confirmed");
    assert_eq!(lenses.lenses[1].refused, None);
    let update = lenses.lenses[2].command.as_ref().expect("update command");
    assert_eq!(update.id, "rust-analyzer.runSingle");
    assert!(update.executable);
    assert!(
        debug
            .arguments
            .first()
            .and_then(|value| value.get("args"))
            .and_then(|args| args.get("environment"))
            .map(|environment| environment.get("UPDATE_EXPECT").is_none())
            .unwrap_or(false),
        "the debug runnable is not an update runnable"
    );
    assert!(
        update
            .arguments
            .first()
            .and_then(|value| value.get("args"))
            .and_then(|args| args.get("environment"))
            .and_then(|environment| environment.get("UPDATE_EXPECT"))
            .is_some(),
        "the update lens carries UPDATE_EXPECT: {update:?}"
    );
    let shell = lenses.lenses[3].command.as_ref().expect("shell debug");
    assert_eq!(shell.id, "rust-analyzer.debugSingle");
    assert!(!shell.executable, "a shell runnable has no DAP mapping");
    assert_eq!(lenses.lenses[3].refused.as_deref(), Some("debug_not_cargo"));

    // Every debug/update action needs its own explicit confirmation token.
    for (command, confirm) in [
        (debug, serde_json::Value::Null),
        (debug, serde_json::json!("run")),
        (update, serde_json::Value::Null),
        (update, serde_json::json!("run")),
    ] {
        let mut request = serde_json::json!({
            "workspace": workspace.as_str(),
            "command": command.id,
            "arguments": command.arguments,
        });
        if !confirm.is_null() {
            request["confirm"] = confirm;
        }
        let response = api(
            &engine,
            json_request("POST", "/v1/lsp/execute_command", &request),
        );
        assert_eq!(
            response.status,
            403,
            "{}: {}",
            command.id,
            String::from_utf8_lossy(&response.body)
        );
        assert_eq!(error_code(&response), ErrorCode::LspConfirmationRequired);
    }

    // The update is a separately typed durable job that really carries UPDATE_EXPECT.
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/execute_command",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "command": update.id,
                "arguments": update.arguments,
                "confirm": "update-test",
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let executed: codedon_api::LspExecuteCommandResponse = body(&response);
    assert_eq!(executed.result["codedon"]["kind"], "job");
    assert_eq!(executed.result["codedon"]["update_test"], true);
    assert_eq!(
        executed.result["codedon"]["argv"],
        serde_json::json!([
            "cargo",
            "test",
            "--package",
            "fixture",
            "--lib",
            "--",
            "MARK",
            "--exact"
        ])
    );
    let update_job_id = executed.result["codedon"]["job"]["id"]
        .as_str()
        .expect("update job id")
        .to_string();
    assert_eq!(executed.result["codedon"]["job"]["kind"], "lsp_update_test");
    let response = get_json(&engine, &format!("/v1/jobs/{update_job_id}"));
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let update_job: codedon_api::JobView = body(&response);
    assert_eq!(update_job.kind, "lsp_update_test");
    assert!(
        update_job
            .env_names
            .iter()
            .any(|name| name == "UPDATE_EXPECT"),
        "the update job keeps its update environment: {:?}",
        update_job.env_names
    );

    // The debug lens really builds and then starts a DAP session (the fake adapter is a real child
    // process; the build is a real, dependency-free `cargo test --no-run`).
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/execute_command",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "command": debug.id,
                "arguments": debug.arguments,
                "confirm": "debug",
            }),
        ),
    );
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let executed: codedon_api::LspExecuteCommandResponse = body(&response);
    assert_eq!(executed.result["codedon"]["kind"], "debug");
    assert_eq!(executed.result["codedon"]["adapter"], "codelldb");
    let build_argv: Vec<String> =
        serde_json::from_value(executed.result["codedon"]["argv"].clone()).expect("build argv");
    assert_eq!(build_argv[0], "cargo");
    assert!(build_argv.iter().any(|argument| argument == "--no-run"));
    assert!(
        build_argv
            .iter()
            .any(|argument| argument == "--message-format=json")
    );
    let program = executed.result["codedon"]["launch"]["program"]
        .as_str()
        .expect("the launch names the built program");
    assert!(
        program.contains("deps") || program.contains("debug"),
        "the program is the compiled artifact: {program}"
    );
    let session_id = executed.result["codedon"]["session"]["id"]
        .as_str()
        .expect("the debug result carries the DAP session")
        .to_string();
    assert!(session_id.starts_with("dap_"), "{session_id}");
    let response = get_json(&engine, &format!("/v1/dap/sessions/{session_id}"));
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
    let session: codedon_api::DapSessionView = body(&response);
    assert_eq!(session.adapter, "codelldb");
    assert_ne!(session.state, "failed", "{session:?}");
    println!(
        "debug lens: build {:?} -> adapter {} session {} state {}",
        build_argv,
        session.adapter,
        session.id.as_str(),
        session.state
    );

    // The shell debug runnable stays a typed refusal; nothing is built or launched.
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/execute_command",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "command": shell.id,
                "arguments": shell.arguments,
                "confirm": "debug",
            }),
        ),
    );
    assert_eq!(response.status, 422);
    let error: codedon_api::ApiErrorBody = body(&response);
    assert_eq!(
        error
            .details()
            .and_then(|details| details.get("reason"))
            .and_then(|value| value.as_str()),
        Some("debug_not_cargo"),
        "{error:?}"
    );
    let _ = run;
}

// ── schema revision 44: the Debug lens's build is a durable job (start returns 202, the session is
//    read idempotently from the status route, and cancelling starts no session) ────────────────

/// The non-blocking Debug flow: `POST /v1/lsp/code_lens/debug/start` returns `202` with the
/// `debug_lens` job **without running the build inside the request**; when the job settles the
/// status route maps the finished job's log to the one artifact and starts exactly one real DAP
/// session (the fake adapter is a real child process). Polling again returns the same session id.
#[test]
fn the_debug_lens_job_starts_one_session_and_the_status_route_is_idempotent() {
    let (engine, _folder, workspace) = debug_lens_engine();
    let lenses = code_lens_probe(&engine, &workspace);
    let debug = lenses.lenses[1]
        .command
        .clone()
        .expect("the fake server advertises the Debug lens");

    // The token is required before a job exists.
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/code_lens/debug/start",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "arguments": debug.arguments,
            }),
        ),
    );
    assert_eq!(response.status, 403);
    assert_eq!(error_code(&response), ErrorCode::LspConfirmationRequired);

    let started = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/code_lens/debug/start",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "arguments": debug.arguments,
                "confirm": "debug",
            }),
        ),
    );
    assert_eq!(
        started.status,
        202,
        "{}",
        String::from_utf8_lossy(&started.body)
    );
    let start: codedon_api::LspDebugLensStartResponse = body(&started);
    assert_eq!(start.job.kind, "debug_lens");
    assert_eq!(start.plan.command, "rust-analyzer.debugSingle");
    assert_eq!(start.plan.adapter, "codelldb");
    assert!(start.plan.wants_test);
    assert!(
        start
            .plan
            .build_argv
            .iter()
            .any(|argument| argument == "--message-format=json"),
        "the job argv asks cargo for the artifact stream: {:?}",
        start.plan.build_argv
    );
    assert!(
        matches!(start.job.phase.as_str(), "queued" | "running"),
        "the start response carries the unsettled job: {}",
        start.job.phase
    );

    // Poll the durable job phase and the engine's mapping until the session exists.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(300);
    let status = loop {
        let job_response = get_json(&engine, &format!("/v1/jobs/{}", start.job.id));
        assert_eq!(job_response.status, 200);
        let job: codedon_api::JobView = body(&job_response);
        let status_response = get_json(
            &engine,
            &format!("/v1/lsp/code_lens/debug/{}", start.job.id),
        );
        assert_eq!(
            status_response.status,
            200,
            "{}",
            String::from_utf8_lossy(&status_response.body)
        );
        let current: codedon_api::LspDebugLensStatusResponse = body(&status_response);
        assert_eq!(current.job, start.job.id);
        match current.outcome.state.as_str() {
            "started" | "refused" | "failed" | "cancelled" | "interrupted" => {
                assert_eq!(
                    job.phase, "succeeded",
                    "a settled mapping implies a settled build: {current:?}"
                );
                break current;
            }
            "pending" => {
                assert!(
                    matches!(job.phase.as_str(), "queued" | "running" | "succeeded"),
                    "pending mapping with an impossible job phase: {}",
                    job.phase
                );
            }
            other => panic!("unexpected debug-lens outcome state {other}: {current:?}"),
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the debug job did not settle in time"
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    let session = status
        .outcome
        .session
        .clone()
        .expect("the settled build starts a real DAP session");
    assert!(session.id.as_str().starts_with("dap_"));
    assert_eq!(session.adapter, "codelldb");
    assert_ne!(session.state, "failed", "{session:?}");

    // Polling again is idempotent: the engine never starts a second session for the same job.
    let again: codedon_api::LspDebugLensStatusResponse = body(&get_json(
        &engine,
        &format!("/v1/lsp/code_lens/debug/{}", start.job.id),
    ));
    assert_eq!(again.outcome.state, "started");
    assert_eq!(
        again.outcome.session.as_ref().map(|row| row.id.clone()),
        Some(session.id.clone())
    );
    let sessions: codedon_api::DapSessionsResponse = body(&get_json(
        &engine,
        &format!("/v1/dap/sessions?workspace={}", workspace.as_str()),
    ));
    assert_eq!(
        sessions
            .sessions
            .iter()
            .filter(|row| row.id == session.id)
            .count(),
        1,
        "exactly one session for the job: {sessions:?}"
    );

    // A shell debug runnable is refused before a job is submitted (the typed reason is unchanged).
    let shell = lenses.lenses[3]
        .command
        .clone()
        .expect("the shell Debug lens");
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/code_lens/debug/start",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "arguments": shell.arguments,
                "confirm": "debug",
            }),
        ),
    );
    assert_eq!(response.status, 422);
    let error: codedon_api::ApiErrorBody = body(&response);
    assert_eq!(
        error
            .details()
            .and_then(|details| details.get("reason"))
            .and_then(|value| value.as_str()),
        Some("debug_not_cargo"),
        "{error:?}"
    );

    println!(
        "debug lens job {} -> session {} state {} (idempotent poll)",
        start.job.id,
        session.id.as_str(),
        session.state
    );
}
