//! The **opt-in real-server engine gate**: the LSP routes driven through the real `codedond`
//! binary against real language servers (`rust-analyzer`, `typescript-language-server`).
//!
//! This is the engine half of the real-server job whose protocol half lives in
//! `crates/lsp/tests/real_servers.rs`. The deterministic fake matrix (`tests/index_lsp.rs`) remains
//! the gate; this file is `#[ignore]`d and **reports** when a server is absent instead of failing, so
//! a workstation without the toolchains is told exactly what is missing.
//!
//! ## Exact runner
//!
//! ```text
//! # Windows (this workstation)
//! $env:PATH = "$env:USERPROFILE\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin;" +
//!             "$env:USERPROFILE\.codedon-lsp\node_modules\.bin;" + $env:PATH
//! $env:CODEDON_REAL_LSP = "1"
//! cargo test -p codedond --test real_lsp --offline -- --ignored --nocapture --test-threads=1
//!
//! # Unix: put rust-analyzer and typescript-language-server on PATH, then the same command.
//! ```
//!
//! Recorded versions and results: `docs/gaps-real-lsp.md`.

mod support;

use std::path::Path;
use std::time::{Duration, Instant};

use codedon_api::{
    ErrorCode, LspCodeLensesResponse, LspConfigResponse, LspEditPlanView,
    LspExecuteCommandResponse, LspInlayHintsResponse, LspPullDiagnosticsResponse,
    LspRequestResponse, LspSemanticTokensResponse, LspServersResponse, LspWorkspaceSymbolsResponse,
    WorkspaceResponse,
};
use codedon_lsp::{Detection, Detector, LspConfig};
use codedon_model::{AbsolutePath, WorkspaceId};
use codedond::client::{HttpRequest, HttpResponse};
use support::{EngineProcess, TestDataDir, authenticated};

/// A generous socket deadline: a cold rust-analyzer answers the first request only after its
/// project model loads (the engine retries `ContentModified` for up to 15 s).
const LONG: Duration = Duration::from_secs(120);

fn detected(id: &str) -> Option<(Vec<String>, String)> {
    match Detector::new(LspConfig::default()).detect(id) {
        Detection::Available { argv, version, .. } => Some((argv, version.unwrap_or_default())),
        Detection::Unavailable { reason } => {
            println!("{id}: NOT INSTALLED ({reason}) — reported, not faked");
            None
        }
    }
}

/// The fixture workspace: a Rust crate and a TypeScript project in one root, so one engine process
/// runs both real servers (multi-server selection).
struct Fixture {
    temp: tempfile::TempDir,
    path: AbsolutePath,
}

const LIB_RS: &str = "pub struct Store {\n    items: Vec<u8>,\n}\n\nimpl Store {\n    pub fn insert(&mut self, item: u8) -> usize {\n        self.items.push(item);\n        self.items.len()\n    }\n}\n\npub fn parse_document(text: &str) -> usize {\n    text.len()\n}\n\npub fn caller() -> usize {\n    let mut store = Store { items: Vec::new() };\n    let inserted = store.insert(7);\n    parse_document(\"hello\") + inserted\n}\n";

const INDEX_TS: &str = "export interface Item {\n  id: number;\n  label: string;\n}\n\nexport class Store {\n  private items: Item[] = [];\n\n  insert(item: Item): number {\n    this.items.push(item);\n    return this.items.length;\n  }\n}\n\nexport function parseDocument(text: string): number {\n  return text.length;\n}\n";

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::TempDir::new().expect("temp");
        std::fs::create_dir_all(temp.path().join(".git")).expect("git");
        std::fs::create_dir_all(temp.path().join("src")).expect("src");
        std::fs::write(
            temp.path().join("Cargo.toml"),
            "[package]\nname = \"real_lsp_fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\n",
        )
        .expect("Cargo.toml");
        std::fs::write(temp.path().join("src/lib.rs"), LIB_RS).expect("lib.rs");
        std::fs::write(
            temp.path().join("package.json"),
            "{\n  \"name\": \"real-lsp-fixture\",\n  \"version\": \"0.1.0\",\n  \"private\": true\n}\n",
        )
        .expect("package.json");
        std::fs::write(
            temp.path().join("tsconfig.json"),
            "{\n  \"compilerOptions\": {\n    \"target\": \"ES2022\",\n    \"module\": \"ESNext\",\n    \"strict\": true,\n    \"noEmit\": true\n  },\n  \"include\": [\"src\"]\n}\n",
        )
        .expect("tsconfig.json");
        std::fs::write(temp.path().join("src/index.ts"), INDEX_TS).expect("index.ts");
        let path = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("root");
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
    codedond::client::send(engine.port(), &authenticated(&token, request), LONG).unwrap_or_else(
        |error| {
            panic!(
                "request failed: {error}\nhealth: {}\nengine stderr:\n{}",
                support::health_ok(engine.port()),
                engine.stderr_text()
            )
        },
    )
}

fn body<T: serde::de::DeserializeOwned>(response: &HttpResponse) -> T {
    serde_json::from_slice(&response.body).unwrap_or_else(|error| {
        panic!(
            "cannot parse {} body: {error}\n{}",
            response.status,
            String::from_utf8_lossy(&response.body)
        )
    })
}

fn assert_ok(response: &HttpResponse) {
    assert_eq!(
        response.status,
        200,
        "{}",
        String::from_utf8_lossy(&response.body)
    );
}

fn error_code(response: &HttpResponse) -> ErrorCode {
    body::<codedon_api::ApiErrorBody>(response).code()
}

fn create_workspace(engine: &EngineProcess, folder: &Fixture) -> WorkspaceId {
    let response = api(
        engine,
        json_request(
            "POST",
            "/v1/workspaces",
            &serde_json::json!({
                "path": folder.path.as_str(),
                "name": "real-lsp",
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
    body::<WorkspaceResponse>(&response).workspace.id
}

fn servers(engine: &EngineProcess, workspace: &WorkspaceId) -> LspServersResponse {
    let response = api(
        engine,
        HttpRequest::get(format!("/v1/lsp/servers?workspace={}", workspace.as_str())),
    );
    assert_ok(&response);
    body(&response)
}

fn server_pid(servers: &LspServersResponse, id: &str) -> Option<u32> {
    servers
        .servers
        .iter()
        .find(|server| server.id == id)
        .and_then(|server| server.pid)
}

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
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Wait until a server's pid differs from `different_from` (a restart), returning the new pid.
fn poll_pid(
    engine: &EngineProcess,
    workspace: &WorkspaceId,
    id: &str,
    different_from: Option<u32>,
    timeout: Duration,
) -> u32 {
    poll_until(&format!("{id} server pid"), timeout, || {
        server_pid(&servers(engine, workspace), id).filter(|pid| Some(*pid) != different_from)
    })
}

fn lsp_request(
    engine: &EngineProcess,
    _workspace: &WorkspaceId,
    payload: serde_json::Value,
) -> LspRequestResponse {
    let response = api(engine, json_request("POST", "/v1/lsp/request", &payload));
    assert_ok(&response);
    body(&response)
}

/// The UTF-16 position of `needle`'s `nth` occurrence in `text`.
fn position_of(text: &str, needle: &str, nth: usize) -> (u32, u32) {
    let mut found = 0;
    let mut offset = 0;
    while let Some(index) = text[offset..].find(needle) {
        if found == nth {
            let absolute = offset + index;
            let before = &text[..absolute];
            let line = before.matches('\n').count();
            let line_start = before.rfind('\n').map_or(0, |newline| newline + 1);
            let character = text[line_start..absolute].encode_utf16().count();
            return (
                u32::try_from(line).expect("line"),
                u32::try_from(character).expect("character"),
            );
        }
        found += 1;
        offset += index + needle.len();
    }
    panic!("`{needle}` occurrence {nth} not found");
}

/// The UTF-16 position of `needle`'s last occurrence (the call site, not the declaration).
fn position_of_last(text: &str, needle: &str) -> (u32, u32) {
    position_of(text, needle, text.matches(needle).count() - 1)
}

/// A real server answers `null`/empty for a few hundred milliseconds after `didOpen` while it loads
/// the file into its database; poll until the surface has an answer (a fake server never does this,
/// which is why the fake matrix has no readiness loop).
fn wait_result(
    engine: &EngineProcess,
    workspace: &WorkspaceId,
    payload: serde_json::Value,
    ready: impl Fn(&LspRequestResponse) -> bool,
) -> LspRequestResponse {
    poll_until("language server answer", Duration::from_secs(120), || {
        let response = lsp_request(engine, workspace, payload.clone());
        ready(&response).then_some(response)
    })
}

/// The engine half of the real-server job.
#[test]
#[ignore = "opt-in real-server job: requires rust-analyzer and typescript-language-server"]
fn the_real_servers_drive_every_lsp_route() {
    let Some((rust_argv, rust_version)) = detected("rust-analyzer") else {
        println!("rust-analyzer absent: engine real-server job skipped (reported, not faked)");
        return;
    };
    let Some((_ts_argv, ts_version)) = detected("typescript-language-server") else {
        println!(
            "typescript-language-server absent: engine real-server job skipped (reported, not faked)"
        );
        return;
    };
    println!("rust-analyzer: {rust_version}");
    println!("typescript-language-server: {ts_version}");

    // The user layer names rust-analyzer explicitly (the real-server run found that detection used
    // to probe the server command itself, so an explicit path always timed out). tsserver is found
    // through PATH (the npm shim resolves to `node <cli.mjs>`).
    let data = TestDataDir::new();
    std::fs::write(
        data.native().join("lsp.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "servers": {
                "rust-analyzer": { "path": rust_argv[0] },
            }
        }))
        .expect("config json"),
    )
    .expect("lsp.json");

    let fixture = Fixture::new();
    let engine = EngineProcess::spawn(data, &[], false);
    let workspace = create_workspace(&engine, &fixture);
    // Positions are computed from the fixture text, not hand-counted (a completion inside a string
    // literal or on a paren is a different request than one inside an identifier).
    let (hover_line, hover_character) = position_of(LIB_RS, "Store", 0);
    let (call_line, call_character) = position_of_last(LIB_RS, "parse_document");
    let (call_line, call_character) = (call_line, call_character + 3);
    let (sig_line, sig_character) = position_of_last(LIB_RS, "insert(");
    let (sig_line, sig_character) = (sig_line, sig_character + 7);

    // 1. Detection through the real engine (explicit path for rust-analyzer, PATH for tsserver).
    let detected_servers = servers(&engine, &workspace);
    for id in ["rust-analyzer", "typescript-language-server"] {
        let entry = detected_servers
            .servers
            .iter()
            .find(|server| server.id == id)
            .unwrap_or_else(|| panic!("{id} missing from /v1/lsp/servers"));
        assert!(
            entry.state == "available" || entry.state == "ready",
            "{id} state {entry:?}"
        );
        assert!(
            entry
                .version
                .as_deref()
                .is_some_and(|version| !version.is_empty()),
            "{id} has no probed version: {entry:?}"
        );
        println!("{id}: state={} version={:?}", entry.state, entry.version);
    }

    // 2. Document surfaces on the Rust file (the engine retries rust-analyzer's ContentModified
    //    while its project model loads; without that retry this first request is a 502).
    let open = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/did_open",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "path": "src/lib.rs",
                "language": "rust",
                "version": 1,
                "text": LIB_RS,
            }),
        ),
    );
    assert_eq!(open.status, 204);
    // tsserver only answers workspace/symbol once it has a project; opening the TS document is what
    // attaches it (VS Code always has documents open when its symbol search runs). This also proves
    // the same engine process serves both language servers.
    let open_ts = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/did_open",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "path": "src/index.ts",
                "language": "typescript",
                "version": 1,
                "text": INDEX_TS,
            }),
        ),
    );
    assert_eq!(open_ts.status, 204);
    let hover = wait_result(
        &engine,
        &workspace,
        serde_json::json!({
            "workspace": workspace.as_str(),
            "path": "src/lib.rs",
            "method": "hover",
            "version": 1,
            "position": { "line": hover_line, "character": hover_character },
        }),
        |response| response.result.get("contents").is_some(),
    );
    assert!(
        hover.result.get("contents").is_some(),
        "hover: {}",
        hover.result
    );
    println!("hover: {}", hover.result);
    let completion = wait_result(
        &engine,
        &workspace,
        serde_json::json!({
            "workspace": workspace.as_str(),
            "path": "src/lib.rs",
            "method": "completion",
            "version": 1,
            "position": { "line": call_line, "character": call_character },
        }),
        |response| {
            response
                .result
                .get("items")
                .and_then(|items| items.as_array())
                .or_else(|| response.result.as_array())
                .is_some_and(|items| !items.is_empty())
        },
    );
    let items = completion
        .result
        .get("items")
        .and_then(|items| items.as_array())
        .or_else(|| completion.result.as_array())
        .map_or(0, Vec::len);
    assert!(
        items > 0,
        "completion returned nothing: {}",
        completion.result
    );
    println!("completion: {items} items");
    let signature = wait_result(
        &engine,
        &workspace,
        serde_json::json!({
            "workspace": workspace.as_str(),
            "path": "src/lib.rs",
            "method": "signature",
            "version": 1,
            "position": { "line": sig_line, "character": sig_character },
        }),
        |response| response.result.get("signatures").is_some(),
    );
    assert!(
        signature.result.get("signatures").is_some(),
        "signature help: {}",
        signature.result
    );
    let triggers = lsp_request(
        &engine,
        &workspace,
        serde_json::json!({
            "workspace": workspace.as_str(),
            "path": "src/lib.rs",
            "method": "signatureTriggers",
        }),
    );
    assert_eq!(triggers.result["supported"], true, "{}", triggers.result);
    let chars = triggers.result["triggerCharacters"]
        .as_array()
        .expect("trigger characters");
    assert!(
        !chars.is_empty(),
        "no trigger characters: {}",
        triggers.result
    );
    println!("signature triggers: {}", triggers.result);

    // 3. Workspace symbols: the engine projects a real server's lower-case-percent-encoded Windows
    //    file URI back to a workspace path (the real-server run found it refused everything).
    let symbols: LspWorkspaceSymbolsResponse =
        poll_until("rust workspace symbols", Duration::from_secs(120), || {
            let response = api(
                &engine,
                json_request(
                    "POST",
                    "/v1/lsp/workspace_symbols",
                    &serde_json::json!({
                        "workspace": workspace.as_str(),
                        "query": "Store",
                        "language": "rust",
                    }),
                ),
            );
            assert_ok(&response);
            let symbols: LspWorkspaceSymbolsResponse = body(&response);
            (!symbols.symbols.is_empty()).then_some(symbols)
        });
    assert_eq!(symbols.refused, 0, "symbols refused: {symbols:?}");
    assert!(
        symbols
            .symbols
            .iter()
            .any(|symbol| symbol.path.as_str() == "src/lib.rs"),
        "{symbols:?}"
    );
    println!("workspace symbols: {} rows", symbols.symbols.len());

    // 4. Inlay hints + semantic tokens (full, then delta, then after an edit).
    let hints: LspInlayHintsResponse = poll_until("inlay hints", Duration::from_secs(120), || {
        let response = api(
            &engine,
            json_request(
                "POST",
                "/v1/lsp/inlay_hints",
                &serde_json::json!({
                    "workspace": workspace.as_str(),
                    "path": "src/lib.rs",
                    "version": 1,
                    "text": LIB_RS,
                }),
            ),
        );
        assert_ok(&response);
        let hints: LspInlayHintsResponse = body(&response);
        (!hints.hints.is_empty()).then_some(hints)
    });
    println!("inlay hints: {}", hints.hints.len());
    let first: LspSemanticTokensResponse =
        poll_until("semantic tokens", Duration::from_secs(120), || {
            let response = api(
                &engine,
                json_request(
                    "POST",
                    "/v1/lsp/semantic_tokens",
                    &serde_json::json!({
                        "workspace": workspace.as_str(),
                        "path": "src/lib.rs",
                        "version": 1,
                        "text": LIB_RS,
                    }),
                ),
            );
            assert_ok(&response);
            let tokens: LspSemanticTokensResponse = body(&response);
            (!tokens.tokens.is_empty()).then_some(tokens)
        });
    assert!(!first.tokens[0].token_type.is_empty());
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/semantic_tokens",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "path": "src/lib.rs",
                "version": 1,
                "text": LIB_RS,
            }),
        ),
    );
    assert_ok(&response);
    let second: LspSemanticTokensResponse = body(&response);
    assert_eq!(
        second.tokens.len(),
        first.tokens.len(),
        "the delta refresh must return the same token set"
    );
    println!(
        "semantic tokens: {} (full) then {} (delta)",
        first.tokens.len(),
        second.tokens.len()
    );
    let edited = format!("{LIB_RS}\npub fn extra() -> usize {{ 1 }}\n");
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/did_change",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "path": "src/lib.rs",
                "version": 2,
                "text": edited,
            }),
        ),
    );
    assert_eq!(response.status, 204);
    let after_edit: LspSemanticTokensResponse = poll_until(
        "semantic tokens after edit",
        Duration::from_secs(120),
        || {
            let response = api(
                &engine,
                json_request(
                    "POST",
                    "/v1/lsp/semantic_tokens",
                    &serde_json::json!({
                        "workspace": workspace.as_str(),
                        "path": "src/lib.rs",
                        "version": 2,
                        "text": edited,
                    }),
                ),
            );
            assert_ok(&response);
            let tokens: LspSemanticTokensResponse = body(&response);
            (!tokens.tokens.is_empty()).then_some(tokens)
        },
    );
    println!("semantic tokens after edit: {}", after_edit.tokens.len());

    // 5. Code lenses (rust-analyzer advertises resolveProvider; its default config returns none for
    //    this file, which is legal — the response must still be a successful, resolved answer).
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/code_lenses",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "path": "src/lib.rs",
                "version": 2,
                "text": edited,
            }),
        ),
    );
    assert_ok(&response);
    let lenses: LspCodeLensesResponse = body(&response);
    assert!(lenses.resolved, "rust-analyzer advertises resolveProvider");
    println!(
        "code lenses: {} (resolved={})",
        lenses.lenses.len(),
        lenses.resolved
    );

    // 6. Pull diagnostics (rust-analyzer advertises `diagnosticProvider`; a pull-only server keeps
    //    the same route, and the second pull carries the previous resultId).
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/diagnostics",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "path": "src/lib.rs",
                "version": 2,
                "text": edited,
            }),
        ),
    );
    assert_ok(&response);
    let pulled: LspPullDiagnosticsResponse = body(&response);
    assert!(
        pulled.supported,
        "rust-analyzer should support pull diagnostics"
    );
    assert!(!pulled.unchanged);
    println!(
        "pull diagnostics: {} rows, resultId={:?}",
        pulled.diagnostics.len(),
        pulled.result_id
    );
    if let Some(previous) = &pulled.result_id {
        let response = api(
            &engine,
            json_request(
                "POST",
                "/v1/lsp/diagnostics",
                &serde_json::json!({
                    "workspace": workspace.as_str(),
                    "path": "src/lib.rs",
                    "version": 2,
                    "text": edited,
                    "previous_result_id": previous,
                }),
            ),
        );
        assert_ok(&response);
        let second: LspPullDiagnosticsResponse = body(&response);
        println!(
            "pull diagnostics (previous resultId): unchanged={} rows={}",
            second.unchanged,
            second.diagnostics.len()
        );
    }

    // 7. Rename preview then apply: a real server's WorkspaceEdit through the edit-safety gate.
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/edit/preview",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "action": "rename",
                "path": "src/lib.rs",
                "position": { "line": hover_line, "character": hover_character },
                "new_name": "RenamedStore",
            }),
        ),
    );
    assert_ok(&response);
    let plan: LspEditPlanView = body(&response);
    assert!(
        plan.files
            .iter()
            .any(|file| file.path.as_str() == "src/lib.rs" && file.edits > 0),
        "rename plan: {plan:?}"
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
    assert_ok(&response);
    let renamed = std::fs::read_to_string(fixture.native().join("src/lib.rs")).expect("read");
    assert!(
        renamed.contains("RenamedStore"),
        "rename was not applied: {renamed}"
    );
    println!("rename applied: {} files", plan.files.len());

    // 8. TypeScript: the same workspace now runs two servers. A TS workspace symbol resolves
    //    through the TS server (multi-server selection by language).
    let symbols: LspWorkspaceSymbolsResponse = poll_until(
        "typescript workspace symbols",
        Duration::from_secs(120),
        || {
            let response = api(
                &engine,
                json_request(
                    "POST",
                    "/v1/lsp/workspace_symbols",
                    &serde_json::json!({
                        "workspace": workspace.as_str(),
                        "query": "Store",
                        "language": "typescript",
                    }),
                ),
            );
            assert_ok(&response);
            let symbols: LspWorkspaceSymbolsResponse = body(&response);
            symbols
                .symbols
                .iter()
                .any(|symbol| symbol.path.as_str() == "src/index.ts")
                .then_some(symbols)
        },
    );
    println!(
        "typescript workspace symbols: {} rows",
        symbols.symbols.len()
    );
    let running = servers(&engine, &workspace);
    for id in ["rust-analyzer", "typescript-language-server"] {
        assert!(
            running
                .servers
                .iter()
                .any(|server| server.id == id && server.state == "ready"),
            "{id} should be ready: {running:?}"
        );
    }

    // 9. A real `workspace/executeCommand` on the TS server (`typescript.tsserverRequest` is
    //    advertised; its arguments name the TS document, so the per-language selection picks TS).
    let ts_uri = format!(
        "file:///{}",
        fixture
            .native()
            .join("src/index.ts")
            .to_string_lossy()
            .replace('\\', "/")
    );
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/execute_command",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "command": "typescript.tsserverRequest",
                "arguments": [
                    "quickinfo",
                    { "file": ts_uri, "line": 28, "offset": 12 }
                ],
                "confirm": "run",
            }),
        ),
    );
    assert_ok(&response);
    let executed: LspExecuteCommandResponse = body(&response);
    assert!(
        !executed.result.is_null(),
        "executeCommand result: {executed:?}"
    );
    println!("executeCommand: {}", executed.result);

    // 10. Restart: the new process has never seen the open documents. The engine drops its
    //     bookkeeping, so the next request re-opens the document instead of failing forever.
    let before = poll_pid(
        &engine,
        &workspace,
        "rust-analyzer",
        None,
        Duration::from_secs(60),
    );
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/servers/rust-analyzer/restart",
            &serde_json::json!({ "workspace": workspace.as_str() }),
        ),
    );
    assert_ok(&response);
    let after = poll_pid(
        &engine,
        &workspace,
        "rust-analyzer",
        Some(before),
        Duration::from_secs(60),
    );
    println!("restart: pid {before} -> {after}");
    let hover = wait_result(
        &engine,
        &workspace,
        serde_json::json!({
            "workspace": workspace.as_str(),
            "path": "src/lib.rs",
            "method": "hover",
            "version": 2,
            "text": renamed,
            "position": { "line": hover_line, "character": hover_character },
        }),
        |response| response.result.get("contents").is_some(),
    );
    assert!(
        hover.result.get("contents").is_some(),
        "hover after restart: {}",
        hover.result
    );
    println!("hover after restart: ok");

    // 11. Per-workspace configuration through the route, and the config watcher applying an
    //     external file edit by restarting the running server.
    let response = api(
        &engine,
        json_request(
            "PUT",
            "/v1/lsp/config",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "servers": [{
                    "id": "rust-analyzer",
                    "initialization_options": { "cargo": { "noDeps": true } }
                }],
                "scope": "workspace",
            }),
        ),
    );
    assert_ok(&response);
    let config: LspConfigResponse = body(&response);
    let workspace_layer = config.workspace.as_ref().expect("workspace layer view");
    assert!(
        workspace_layer.present,
        "workspace layer not written: {config:?}"
    );
    let rust_row = config
        .servers
        .iter()
        .find(|server| server.id == "rust-analyzer")
        .expect("rust-analyzer row");
    assert_eq!(rust_row.source, "workspace", "{rust_row:?}");
    println!("workspace config: {:?}", workspace_layer.path);

    // The write restarted the running server (the config route's documented behaviour); the ids
    // the watcher would see are already in memory, so the watcher must not restart it again.
    let config_pid = poll_pid(
        &engine,
        &workspace,
        "rust-analyzer",
        Some(after),
        Duration::from_secs(60),
    );
    println!("config write restart: pid {after} -> {config_pid}");

    // Now an *external* edit of the workspace layer: the watcher must apply it (debounced) and
    // restart the server once.
    let layer_path = fixture.native().join(".codedon").join("lsp.json");
    std::fs::create_dir_all(layer_path.parent().expect("parent")).expect("codedon dir");
    std::fs::write(
        &layer_path,
        serde_json::to_vec_pretty(&serde_json::json!({
            "lsp": {
                "servers": {
                    "rust-analyzer": {
                        "initialization_options": { "cargo": { "noDeps": true }, "checkOnSave": false }
                    }
                }
            }
        }))
        .expect("layer json"),
    )
    .expect("write layer");
    let watched_pid = poll_pid(
        &engine,
        &workspace,
        "rust-analyzer",
        Some(config_pid),
        Duration::from_secs(30),
    );
    println!("watcher restart: pid {config_pid} -> {watched_pid}");
    let hover = wait_result(
        &engine,
        &workspace,
        serde_json::json!({
            "workspace": workspace.as_str(),
            "path": "src/lib.rs",
            "method": "hover",
            "version": 2,
            "text": renamed,
            "position": { "line": hover_line, "character": hover_character },
        }),
        |response| response.result.get("contents").is_some(),
    );
    assert!(
        hover.result.get("contents").is_some(),
        "hover after watcher restart: {}",
        hover.result
    );

    // A workspace-scoped config that disables the TS server stops it; re-enabling is not needed.
    let response = api(
        &engine,
        json_request(
            "PUT",
            "/v1/lsp/config",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "servers": [{ "id": "typescript-language-server", "enabled": false }],
                "scope": "workspace",
            }),
        ),
    );
    assert_ok(&response);
    let disabled = servers(&engine, &workspace);
    let ts = disabled
        .servers
        .iter()
        .find(|server| server.id == "typescript-language-server")
        .expect("ts row");
    assert_eq!(ts.state, "disabled", "{ts:?}");
    println!("typescript disabled by workspace layer: {}", ts.state);

    // No request after any of that may have killed the engine.
    assert!(
        !engine.stderr_text().contains("panicked"),
        "engine panicked:\n{}",
        engine.stderr_text()
    );
}
/// A Rust crate with `#[test]` functions and an `expect_test` path dependency (no network): the
/// shape where rust-analyzer emits Run/Debug runnable lenses and the `↺ Update Tests (Expect)` lens.
const LENS_LIB_RS: &str = "pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn adds_numbers() {\n        assert_eq!(add(1, 2), 3);\n    }\n}\n\n#[test]\nfn snapshot_test() {\n    expect_test::expect![\"one\"].assert_eq(\"one\");\n}\n";

/// The engine half of the real code-lens round: with its configured `rust-analyzer.lens.*` settings
/// and the advertised client commands, the real server returns lenses; the engine resolves them,
/// classifies the `Run Test` lens and executes it into a **durable codedon job**; an unclassifiable
/// runnable is a typed refusal with its reason.
#[test]
#[ignore = "opt-in real-server job: requires rust-analyzer"]
fn the_real_rust_analyzer_code_lens_executes_a_test_job() {
    let Some((rust_argv, version)) = detected("rust-analyzer") else {
        println!("rust-analyzer absent: real code-lens engine job skipped (reported, not faked)");
        return;
    };
    println!("rust-analyzer: {version}");
    let data = TestDataDir::new();
    std::fs::write(
        data.native().join("lsp.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "servers": { "rust-analyzer": { "path": rust_argv[0] } }
        }))
        .expect("config json"),
    )
    .expect("lsp.json");
    let fixture = Fixture::new();
    std::fs::write(fixture.native().join("src/lib.rs"), LENS_LIB_RS).expect("lib.rs");
    // The update-test lens needs a snapshot macro the server can resolve: a local path dependency
    // named `expect_test` with an `expect!` macro (offline; the real crate needs the network).
    std::fs::write(
        fixture.native().join("Cargo.toml"),
        "[package]\nname = \"real_lsp_fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nexpect_test = { path = \"expect_test\" }\n",
    )
    .expect("Cargo.toml");
    std::fs::create_dir_all(fixture.native().join("expect_test/src")).expect("expect_test dir");
    std::fs::write(
        fixture.native().join("expect_test/Cargo.toml"),
        "[package]\nname = \"expect_test\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .expect("expect_test Cargo.toml");
    std::fs::write(
        fixture.native().join("expect_test/src/lib.rs"),
        "#[macro_export]\nmacro_rules! expect {\n    ($value:expr) => {\n        expect_test::Expect::new($value)\n    };\n}\n\npub struct Expect(&'static str);\n\nimpl Expect {\n    pub fn new(value: &'static str) -> Self {\n        Self(value)\n    }\n\n    pub fn assert_eq(&self, actual: &str) {\n        assert_eq!(self.0, actual);\n    }\n}\n",
    )
    .expect("expect_test lib.rs");
    let engine = EngineProcess::spawn(data, &[], false);
    let workspace = create_workspace(&engine, &fixture);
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
                "text": LENS_LIB_RS,
            }),
        ),
    );
    assert_eq!(response.status, 204);

    let lenses = poll_until(
        "a real rust-analyzer code lens",
        Duration::from_secs(180),
        || {
            let response = api(
                &engine,
                json_request(
                    "POST",
                    "/v1/lsp/code_lenses",
                    &serde_json::json!({
                        "workspace": workspace.as_str(),
                        "path": "src/lib.rs",
                        "version": 1,
                        "text": LENS_LIB_RS,
                    }),
                ),
            );
            assert_ok(&response);
            let lenses: LspCodeLensesResponse = body(&response);
            lenses
                .lenses
                .iter()
                .any(|lens| {
                    lens.command
                        .as_ref()
                        .is_some_and(|command| command.id == "rust-analyzer.runSingle")
                })
                .then_some(lenses)
        },
    );
    println!(
        "engine code lenses: {} ({:?})",
        lenses.lenses.len(),
        lenses
            .lenses
            .iter()
            .map(|lens| (
                lens.command.as_ref().map(|command| command.id.clone()),
                lens.refused.clone(),
            ))
            .collect::<Vec<_>>()
    );
    // Resolve happened in the engine (rust-analyzer's reference lenses are unresolved data lenses).
    assert!(lenses.resolved);
    assert!(
        lenses.lenses.iter().any(|lens| lens.refused.is_none()),
        "a resolved lens must be present: {lenses:?}"
    );
    let run = lenses
        .lenses
        .iter()
        .filter_map(|lens| lens.command.as_ref())
        .find(|command| command.id == "rust-analyzer.runSingle")
        .expect("a runSingle command");
    assert!(run.executable, "the safe runnable must be executable");
    assert!(run.mutating, "a run must require confirmation");

    // Confirm and execute: the run becomes a durable job with the exact cargo argv.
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
    assert_ok(&response);
    let executed: LspExecuteCommandResponse = body(&response);
    assert!(executed.mutating);
    println!(
        "run result: {}",
        serde_json::to_string(&executed.result).unwrap_or_default()
    );
    let argv: Vec<String> = serde_json::from_value(executed.result["codedon"]["argv"].clone())
        .expect("the run result carries the planned argv");
    assert_eq!(argv.first().map(String::as_str), Some("cargo"));
    assert!(
        argv.iter().any(|argument| argument == "test"),
        "expected cargo test: {argv:?}"
    );
    let job_id = executed.result["codedon"]["job"]["id"]
        .as_str()
        .expect("the run result carries the job id")
        .to_string();
    let response = api(&engine, HttpRequest::get(format!("/v1/jobs/{job_id}")));
    assert_ok(&response);
    let job: codedon_api::JobView = body(&response);
    assert_eq!(job.kind, "lsp_runnable");
    assert_eq!(job.argv, argv);
    println!("job {} phase={} argv={:?}", job.id, job.phase, job.argv);

    // ── the real Debug lens: classified executable, then a bounded build + DAP launch ─────
    let commands: Vec<&codedon_api::LspCodeLensCommandView> = lenses
        .lenses
        .iter()
        .filter_map(|lens| lens.command.as_ref())
        .collect();
    let debug = commands
        .iter()
        .find(|command| command.id == "rust-analyzer.debugSingle")
        .expect("rust-analyzer should advertise a Debug lens once debugSingle is in the client commands");
    assert!(
        debug.executable,
        "a debug runnable is executable by codedon"
    );
    assert!(debug.mutating, "a debug launch requires confirmation");
    println!(
        "debug lens: executable={} refused={:?}",
        debug.executable,
        lenses
            .lenses
            .iter()
            .find(|lens| lens
                .command
                .as_ref()
                .is_some_and(|command| command.id == "rust-analyzer.debugSingle"))
            .and_then(|lens| lens.refused.clone())
    );
    // Without the `debug` token nothing is built and nothing is launched.
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/execute_command",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "command": debug.id,
                "arguments": debug.arguments,
            }),
        ),
    );
    assert_eq!(response.status, 403);
    assert_eq!(error_code(&response), ErrorCode::LspConfirmationRequired);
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
    if response.status == 200 {
        let executed: codedon_api::LspExecuteCommandResponse = body(&response);
        println!(
            "debug result: {}",
            serde_json::to_string(&executed.result).unwrap_or_default()
        );
        assert_eq!(executed.result["codedon"]["kind"], "debug");
        assert!(executed.result["codedon"]["launch"]["program"].is_string());
        assert!(executed.result["codedon"]["session"]["id"].is_string());
    } else {
        // No codelldb/lldb-dap debug adapter is installed on this host: the refusal is the DAP
        // crate's own typed `dap_adapter_not_found` (HTTP 404), not a build or a guessed debugger.
        assert_eq!(
            response.status,
            404,
            "{}",
            String::from_utf8_lossy(&response.body)
        );
        assert_eq!(error_code(&response), ErrorCode::DapAdapterNotFound);
        let error: codedon_api::ApiErrorBody = body(&response);
        println!("debug refusal (no adapter on this host): {error:?}");
    }

    // ── the real Update Tests lens: its own confirmation and its own job kind ─────────────
    let update = commands
        .iter()
        .find(|command| {
            command.id == "rust-analyzer.runSingle"
                && command
                    .arguments
                    .first()
                    .and_then(|runnable| runnable.pointer("/args/environment/UPDATE_EXPECT"))
                    .is_some()
        })
        .expect("the expect_test fixture should get an Update Tests lens");
    println!(
        "update lens: label={:?}",
        update
            .arguments
            .first()
            .and_then(|runnable| runnable.get("label"))
            .and_then(serde_json::Value::as_str)
    );
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/execute_command",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "command": update.id,
                "arguments": update.arguments,
                "confirm": "run",
            }),
        ),
    );
    assert_eq!(
        response.status, 403,
        "an update needs the update-test token, not the run token"
    );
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
    assert_ok(&response);
    let executed: codedon_api::LspExecuteCommandResponse = body(&response);
    assert_eq!(executed.result["codedon"]["kind"], "job");
    assert_eq!(executed.result["codedon"]["update_test"], true);
    assert_eq!(executed.result["codedon"]["job"]["kind"], "lsp_update_test");
    assert!(
        executed.result["codedon"]["job"]["env_names"]
            .as_array()
            .is_some_and(|names| names.iter().any(|name| name == "UPDATE_EXPECT")),
        "the update job keeps UPDATE_EXPECT: {}",
        executed.result["codedon"]["job"]
    );
    println!(
        "update job: {} argv={:?}",
        executed.result["codedon"]["job"]["id"], executed.result["codedon"]["argv"]
    );

    // An unclassifiable runnable is a typed refusal, never a silent run.
    let response = api(
        &engine,
        json_request(
            "POST",
            "/v1/lsp/execute_command",
            &serde_json::json!({
                "workspace": workspace.as_str(),
                "command": "rust-analyzer.runSingle",
                "arguments": [{
                    "label": "shell",
                    "kind": "shell",
                    "args": { "program": "cmd", "args": ["/c", "echo hi"] }
                }],
                "confirm": "run",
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
        Some("runnable_not_cargo"),
        "{error:?}"
    );
}
