//! The **opt-in** real-server job (research §7.4): detects whichever language servers are installed,
//! records their versions, and drives the real LSP surfaces through the real wire.
//!
//! `#[ignore]`d so it never slows the normal suite; CI runs it in one opt-in job. It **reports**
//! rather than fails when nothing is installed (the step-10 rule: "not installed" is a report, not a
//! fake). When a server *is* installed and a surface fails, the test fails — that is the real
//! signal. The deterministic fake matrix remains the gate (`tests/fake_matrix.rs`).
//!
//! ## Exact runner
//!
//! ```text
//! # Windows (this workstation): PATH must carry rust-analyzer and the npm bin shims
//! $env:PATH = "$env:USERPROFILE\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin;" +
//!             "$env:USERPROFILE\.codedon-lsp\node_modules\.bin;" + $env:PATH
//! cargo test -p codedon-lsp --test real_servers -- --ignored --nocapture
//!
//! # Unix
//! PATH="$HOME/.cargo/bin:$PATH"   # plus typescript-language-server + typescript from npm
//! cargo test -p codedon-lsp --test real_servers -- --ignored --nocapture
//! ```
//!
//! Recorded versions and the full result matrix: `docs/gaps-real-lsp.md`.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use codedon_lsp::features::{
    InlayHintEditLookup, apply_semantic_token_edits, code_lens_resolve_params,
    code_lenses_from_value, debug_plan, decode_semantic_token_data_with_legend,
    encode_semantic_tokens, inlay_hint_edits_at, inlay_hints_from_value,
    pull_diagnostics_from_value, resolved_code_lens_from_value, runnable_plan,
    semantic_token_reply_from_value, signature_help_from_value, workspace_symbols_from_value,
};
use codedon_lsp::{
    ClientEncoding, Detection, Detector, LspClient, LspConfig, ServerProcess, normalize_uri,
    path_to_file_uri,
};
use lsp_types::SemanticTokensLegend;

const INTERACTIVE: Duration = Duration::from_secs(30);
const WORKSPACE_SYMBOL: Duration = Duration::from_secs(60);
const DIAGNOSTIC: Duration = Duration::from_secs(60);

/// One spawned + initialized real server.
struct Session {
    client: LspClient,
    process: Arc<ServerProcess>,
    root: tempfile::TempDir,
}

impl Session {
    /// Detect + spawn + initialize one registry server against `root`, or `None` when the server is
    /// not installed here (a report, not a failure).
    async fn start(id: &str, root: tempfile::TempDir) -> Option<Self> {
        let detected = Detector::new(LspConfig::default()).detect(id);
        let Detection::Available {
            argv,
            version,
            source,
        } = detected
        else {
            let Detection::Unavailable { reason } = detected else {
                unreachable!()
            };
            println!("{id}: NOT INSTALLED ({reason}) — reported, not faked");
            return None;
        };
        println!("{id}: {version:?} from {argv:?} ({})", source.as_str());
        let mut extra_env = BTreeMap::new();
        // Rust-analyzer spawns `cargo`/`rustc` for the project model; keep the toolchain on PATH
        // exactly as the product's allow-listed environment would.
        if id == "rust-analyzer"
            && let Ok(path) = std::env::var("PATH")
        {
            extra_env.insert("PATH".to_string(), path);
        }
        let (process, stdin, stdout) =
            ServerProcess::spawn(&argv, Some(root.path()), &extra_env).expect("spawn");
        let client = LspClient::start(Arc::clone(&process), stdin, stdout);
        // The product rule: the `workspace/configuration` settings are installed before
        // `initialize`, and the `workspace/didChangeConfiguration` push after it is what makes
        // rust-analyzer fetch them (it does not request configuration during the handshake).
        let config = LspConfig::default();
        client.set_configuration(config.configuration(id));
        let outcome = client
            .initialize(Some(root.path()), None, Duration::from_secs(120))
            .await
            .unwrap_or_else(|error| {
                panic!(
                    "{id}: initialize failed: {error}\nstderr tail:\n{}",
                    process.stderr_tail()
                )
            });
        client.did_change_configuration();
        println!(
            "{id}: initialized, encoding {:?}, source {}",
            outcome.encoding,
            source.as_str()
        );
        Some(Self {
            client,
            process,
            root,
        })
    }

    fn uri(&self, relative: &str) -> String {
        path_to_file_uri(&self.root.path().join(relative))
    }

    fn text(&self, relative: &str) -> String {
        std::fs::read_to_string(self.root.path().join(relative)).expect("fixture file")
    }

    fn open(&self, relative: &str, language_id: &str, version: i64) {
        let text = self.text(relative);
        self.client
            .did_open(&self.uri(relative), language_id, version, &text);
    }

    async fn request(&self, method: &str, params: serde_json::Value) -> serde_json::Value {
        self.request_with(method, params, INTERACTIVE).await
    }

    async fn request_with(
        &self,
        method: &str,
        params: serde_json::Value,
        deadline: Duration,
    ) -> serde_json::Value {
        // `ContentModified` is the protocol's retryable "not ready yet" answer: rust-analyzer
        // returns it for every request while its project model loads.
        let give_up = std::time::Instant::now() + Duration::from_secs(120);
        loop {
            match self.client.request(method, params.clone(), deadline).await {
                Ok(value) => return value,
                Err(error)
                    if error.is_content_modified() && std::time::Instant::now() < give_up =>
                {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                Err(error) => panic!("{method}: {error}"),
            }
        }
    }

    async fn request_document(
        &self,
        method: &str,
        params: serde_json::Value,
        uri: &str,
    ) -> serde_json::Value {
        let give_up = std::time::Instant::now() + Duration::from_secs(120);
        loop {
            match self
                .client
                .request_document(method, params.clone(), uri, INTERACTIVE)
                .await
            {
                Ok(value) => return value,
                Err(error)
                    if error.is_content_modified() && std::time::Instant::now() < give_up =>
                {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                Err(error) => panic!("{method}: {error}"),
            }
        }
    }

    async fn finish(self) {
        self.client.shutdown().await;
        println!("shutdown sent; stderr tail: {}", self.process.stderr_tail());
    }
}

fn workspace_with(files: &[(&str, &str)]) -> tempfile::TempDir {
    let temp = tempfile::TempDir::new().expect("temp");
    std::fs::create_dir_all(temp.path().join(".git")).expect("git");
    for (relative, contents) in files {
        let path = temp.path().join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("parent");
        }
        std::fs::write(path, contents).expect("fixture file");
    }
    temp
}

/// A small crate with a struct, an impl, a free function and a call site: enough for symbols,
/// references, rename, lens, inlay hints and tokens.
fn rust_workspace() -> tempfile::TempDir {
    workspace_with(&[
        (
            "Cargo.toml",
            "[package]\nname = \"real_lsp_fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\n",
        ),
        (
            "src/lib.rs",
            "pub struct Store {\n    items: Vec<u8>,\n}\n\nimpl Store {\n    pub fn insert(&mut self, item: u8) -> usize {\n        self.items.push(item);\n        self.items.len()\n    }\n}\n\npub fn parse_document(text: &str) -> usize {\n    text.len()\n}\n\npub fn caller() -> usize {\n    let mut store = Store { items: Vec::new() };\n    let inserted = store.insert(7);\n    parse_document(\"hello\") + inserted\n}\n",
        ),
    ])
}

fn typescript_workspace() -> tempfile::TempDir {
    workspace_with(&[
        (
            "package.json",
            "{\n  \"name\": \"real-lsp-fixture\",\n  \"version\": \"0.1.0\",\n  \"private\": true\n}\n",
        ),
        (
            "tsconfig.json",
            "{\n  \"compilerOptions\": {\n    \"target\": \"ES2022\",\n    \"module\": \"ESNext\",\n    \"strict\": true,\n    \"noEmit\": true\n  },\n  \"include\": [\"src\"]\n}\n",
        ),
        (
            "src/index.ts",
            "export interface Item {\n  id: number;\n  label: string;\n}\n\nexport class Store {\n  private items: Item[] = [];\n\n  insert(item: Item): number {\n    this.items.push(item);\n    return this.items.length;\n  }\n\n  find(id: number): Item | undefined {\n    return this.items.find((item) => item.id === id);\n  }\n}\n\nexport function parseDocument(text: string): number {\n  return text.length;\n}\n\nexport function caller(): number {\n  const store = new Store();\n  const item: Item = { id: 7, label: \"seven\" };\n  const inserted = store.insert(item);\n  return parseDocument(\"hello\") + inserted;\n}\n",
        ),
    ])
}

fn legend_for(client: &LspClient) -> SemanticTokensLegend {
    client
        .semantic_tokens_legend()
        .expect("server advertised semantic tokens")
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

/// The UTF-16 position of `needle`'s **last** occurrence in `text` (the call site, not the
/// declaration, when both spell the same name).
fn position_of_last(text: &str, needle: &str) -> (u32, u32) {
    let occurrences = text.matches(needle).count();
    assert!(occurrences > 0, "`{needle}` not found");
    position_of(text, needle, occurrences - 1)
}

/// Poll a request until `ready` accepts its result (a real server answers `null`/empty while its
/// project model is still loading; a fake server never does, which is why the fake matrix does not
/// model this).
async fn wait_for<T: std::fmt::Debug>(
    what: &str,
    mut attempt: impl AsyncFnMut() -> T,
    ready: impl Fn(&T) -> bool,
) -> T {
    let deadline = std::time::Instant::now() + Duration::from_secs(120);
    loop {
        let value = attempt().await;
        if ready(&value) {
            return value;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{what}: still not ready after 120 s (last answer: {value:?})"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// The number of items in a `CompletionList` or `CompletionItem[]` answer.
fn completion_items(value: &serde_json::Value) -> usize {
    value
        .get("items")
        .and_then(serde_json::Value::as_array)
        .or_else(|| value.as_array())
        .map_or(0, Vec::len)
}

/// Exercise the shared document surfaces every real server in this job advertises.
async fn exercise_document_surfaces(
    session: &Session,
    relative: &str,
    language_id: &str,
    call: &str,
    declaration: &str,
) {
    let uri = session.uri(relative);
    let text = session.text(relative);
    session.open(relative, language_id, 1);
    let (call_line, call_character) = position_of_last(&text, call);
    let (decl_line, decl_character) = position_of(&text, declaration, 0);
    let capabilities = session.client.capabilities().expect("capabilities");

    // hover (a real server may answer null while its project model loads)
    let hover = wait_for(
        "hover",
        async || {
            session
                .request_document(
                    "textDocument/hover",
                    serde_json::json!({
                        "textDocument": { "uri": uri },
                        "position": { "line": decl_line, "character": decl_character },
                    }),
                    &uri,
                )
                .await
        },
        |hover| hover.get("contents").is_some(),
    )
    .await;
    assert!(
        hover.get("contents").is_some(),
        "hover returned no contents: {hover}"
    );
    println!("{language_id}: hover ok at {decl_line}:{decl_character}");

    // completion at the end of the call's opening parenthesis
    let completion = wait_for(
        "completion",
        async || {
            session
                .request_document(
                    "textDocument/completion",
                    serde_json::json!({
                        "textDocument": { "uri": uri },
                        "position": { "line": call_line, "character": call_character + 1 },
                        "context": { "triggerKind": 1 },
                    }),
                    &uri,
                )
                .await
        },
        |completion| completion_items(completion) > 0,
    )
    .await;
    let items = completion_items(&completion);
    assert!(items > 0, "completion returned no items: {completion}");
    println!("{language_id}: completion {items} items");

    // signature help (only when the server advertises it)
    if capabilities.signature_help_provider.is_some() {
        let signature_character = call_character + u32::try_from(call.len()).expect("call length");
        let signature = wait_for(
            "signature help",
            async || {
                session
                    .request_document(
                        "textDocument/signatureHelp",
                        serde_json::json!({
                            "textDocument": { "uri": uri },
                            "position": { "line": call_line, "character": signature_character },
                            "context": { "triggerKind": 1, "isRetrigger": false },
                        }),
                        &uri,
                    )
                    .await
            },
            |signature| {
                signature_help_from_value(signature)
                    .is_some_and(|decoded| !decoded.signatures.is_empty())
            },
        )
        .await;
        let decoded = signature_help_from_value(&signature)
            .unwrap_or_else(|| panic!("signature help did not decode: {signature}"));
        assert!(
            !decoded.signatures.is_empty(),
            "signature help had no overloads: {signature}"
        );
        println!(
            "{language_id}: signature help {} overloads, active {:?}",
            decoded.signatures.len(),
            decoded.active_signature
        );
    }

    // definition + references on the declared symbol
    let position = serde_json::json!({ "line": decl_line, "character": decl_character });
    let definition = session
        .request_document(
            "textDocument/definition",
            serde_json::json!({ "textDocument": { "uri": uri }, "position": position }),
            &uri,
        )
        .await;
    assert!(
        definition.is_array() || definition.get("uri").is_some() || definition.is_null(),
        "definition is a Location/Location[]/null: {definition}"
    );
    let references = wait_for(
        "references",
        async || {
            session
                .request_document(
                    "textDocument/references",
                    serde_json::json!({
                        "textDocument": { "uri": uri },
                        "position": position,
                        "context": { "includeDeclaration": true },
                    }),
                    &uri,
                )
                .await
        },
        |references| references.as_array().is_some_and(|rows| !rows.is_empty()),
    )
    .await;
    let locations = references.as_array().expect("references array");
    assert!(
        !locations.is_empty(),
        "references for `{declaration}` were empty"
    );
    for location in locations {
        assert!(
            location.get("uri").and_then(|uri| uri.as_str()).is_some(),
            "reference without a uri: {location}"
        );
    }
    println!("{language_id}: references {} locations", locations.len());

    // document symbols
    let symbols = wait_for(
        "documentSymbol",
        async || {
            session
                .request_document(
                    "textDocument/documentSymbol",
                    serde_json::json!({ "textDocument": { "uri": uri } }),
                    &uri,
                )
                .await
        },
        |symbols| {
            symbols
                .as_array()
                .is_some_and(|symbols| !symbols.is_empty())
        },
    )
    .await;
    assert!(
        symbols
            .as_array()
            .is_some_and(|symbols| !symbols.is_empty()),
        "documentSymbol returned no rows: {symbols}"
    );
    println!(
        "{language_id}: documentSymbol {} rows",
        symbols.as_array().map_or(0, Vec::len)
    );

    // formatting
    let formatting = session
        .request_document(
            "textDocument/formatting",
            serde_json::json!({
                "textDocument": { "uri": uri },
                "options": { "tabSize": 4, "insertSpaces": true },
            }),
            &uri,
        )
        .await;
    assert!(
        formatting.is_array() || formatting.is_null(),
        "formatting is TextEdit[]/null: {formatting}"
    );
    println!(
        "{language_id}: formatting {} edits",
        formatting.as_array().map_or(0, Vec::len)
    );

    // code actions (a selection request; an empty list is legal)
    let code_actions = session
        .request_document(
            "textDocument/codeAction",
            serde_json::json!({
                "textDocument": { "uri": uri },
                "range": {
                    "start": { "line": call_line, "character": call_character },
                    "end": { "line": call_line, "character": call_character + u32::try_from(call.len()).expect("call length") },
                },
                "context": { "diagnostics": [] },
            }),
            &uri,
        )
        .await;
    assert!(
        code_actions.is_array() || code_actions.is_null(),
        "codeAction is an array/null: {code_actions}"
    );
    println!(
        "{language_id}: codeAction {} rows",
        code_actions.as_array().map_or(0, Vec::len)
    );

    // rename (a WorkspaceEdit; it is never applied here)
    let rename = wait_for(
        "rename",
        async || {
            session
                .request_document(
                    "textDocument/rename",
                    serde_json::json!({
                        "textDocument": { "uri": uri },
                        "position": { "line": decl_line, "character": decl_character },
                        "newName": "RenamedStore",
                    }),
                    &uri,
                )
                .await
        },
        |rename| rename.get("changes").is_some() || rename.get("documentChanges").is_some(),
    )
    .await;
    assert!(
        rename.get("changes").is_some() || rename.get("documentChanges").is_some(),
        "rename returned no WorkspaceEdit: {rename}"
    );
    println!("{language_id}: rename returned a WorkspaceEdit");

    // workspace/symbol (workspace-scoped request)
    if session.client.supports_workspace_symbols() {
        let symbols = wait_for(
            "workspace/symbol",
            async || {
                session
                    .request_with(
                        "workspace/symbol",
                        serde_json::json!({ "query": declaration }),
                        WORKSPACE_SYMBOL,
                    )
                    .await
            },
            |symbols| {
                !workspace_symbols_from_value(symbols, |_uri, line, character| (line, character))
                    .is_empty()
            },
        )
        .await;
        let projected =
            workspace_symbols_from_value(&symbols, |_, line, character| (line, character));
        assert!(
            !projected.is_empty(),
            "workspace/symbol `{declaration}` returned no usable symbol: {symbols}"
        );
        let root = path_to_file_uri(session.root.path());
        assert!(
            projected
                .iter()
                .any(|symbol| normalize_uri(&symbol.uri).starts_with(&root[..root.len() - 1])),
            "no workspace symbol inside the fixture root: {projected:?}"
        );
        println!(
            "{language_id}: workspace/symbol {} usable symbols",
            projected.len()
        );
    }
}

/// Exercise semantic tokens: full, then delta (when advertised), then range (when advertised).
async fn exercise_semantic_tokens(session: &Session, relative: &str) {
    let uri = session.uri(relative);
    let text = session.text(relative);
    let legend = legend_for(&session.client);
    let identity = |line: u32, character: u32| (line, character);
    let line_count = u32::try_from(text.matches('\n').count()).expect("lines");
    let full = wait_for(
        "semanticTokens/full",
        async || {
            session
                .request_document(
                    "textDocument/semanticTokens/full",
                    serde_json::json!({ "textDocument": { "uri": uri } }),
                    &uri,
                )
                .await
        },
        |full| {
            semantic_token_reply_from_value(full)
                .is_ok_and(|reply| !reply.tokens.is_empty() || reply.edits.is_some())
        },
    )
    .await;
    let reply = semantic_token_reply_from_value(&full)
        .unwrap_or_else(|error| panic!("full semantic tokens: {error}\n{full}"));
    let data = encode_semantic_tokens(&reply.tokens);
    assert!(!data.is_empty(), "full semantic tokens were empty: {full}");
    let tokens = decode_semantic_token_data_with_legend(&data, &legend, identity)
        .unwrap_or_else(|error| panic!("decode semantic tokens: {error}"));
    for token in &tokens {
        assert!(
            token.line < line_count,
            "token line {} out of range",
            token.line
        );
        assert!(!token.token_type.is_empty(), "token without a type");
    }
    println!(
        "{relative}: semantic full {} tokens, resultId {:?}",
        tokens.len(),
        reply.result_id
    );

    if session.client.supports_semantic_token_delta() {
        let previous = reply.result_id.clone();
        let delta = session
            .request_document(
                "textDocument/semanticTokens/full/delta",
                serde_json::json!({
                    "textDocument": { "uri": uri },
                    "previousResultId": previous.clone().unwrap_or_default(),
                }),
                &uri,
            )
            .await;
        let delta_reply = semantic_token_reply_from_value(&delta)
            .unwrap_or_else(|error| panic!("delta semantic tokens: {error}\n{delta}"));
        let applied = if let Some(edits) = &delta_reply.edits {
            apply_semantic_token_edits(&data, edits)
                .unwrap_or_else(|error| panic!("apply semantic token delta: {error}\n{delta}"))
        } else {
            // The server answered the delta request with a full set (LSP's documented fallback).
            encode_semantic_tokens(&delta_reply.tokens)
        };
        let decoded = decode_semantic_token_data_with_legend(&applied, &legend, identity)
            .unwrap_or_else(|error| panic!("decode applied delta: {error}"));
        assert!(!decoded.is_empty(), "delta produced an empty token set");
        println!(
            "{relative}: semantic delta {} edits -> {} tokens",
            delta_reply.edits.as_ref().map_or(0, Vec::len),
            decoded.len()
        );
    }

    if session.client.supports_semantic_token_range() {
        let last = text.rsplit('\n').next().unwrap_or_default();
        let range = serde_json::json!({
            "start": { "line": 0, "character": 0 },
            "end": { "line": line_count, "character": last.encode_utf16().count() },
        });
        let ranged = session
            .request_document(
                "textDocument/semanticTokens/range",
                serde_json::json!({ "textDocument": { "uri": uri }, "range": range }),
                &uri,
            )
            .await;
        let ranged_reply = semantic_token_reply_from_value(&ranged)
            .unwrap_or_else(|error| panic!("range semantic tokens: {error}\n{ranged}"));
        let ranged_data = encode_semantic_tokens(&ranged_reply.tokens);
        assert!(
            !ranged_data.is_empty(),
            "range semantic tokens were empty: {ranged}"
        );
        let ranged_tokens = decode_semantic_token_data_with_legend(&ranged_data, &legend, identity)
            .unwrap_or_else(|error| panic!("decode ranged tokens: {error}"));
        assert!(
            ranged_tokens.len() <= tokens.len() + 16,
            "the whole-document range returned more tokens than full"
        );
        println!("{relative}: semantic range {} tokens", ranged_tokens.len());
    }
}

/// Exercise inlay hints + code lenses (+ resolve) for one document.
async fn exercise_hints_and_lenses(session: &Session, relative: &str) {
    let uri = session.uri(relative);
    let text = session.text(relative);
    let line_count = u32::try_from(text.matches('\n').count()).expect("lines");
    let last = text.rsplit('\n').next().unwrap_or_default();
    if session.client.supports_inlay_hints() {
        let hints = session
            .request_document(
                "textDocument/inlayHint",
                serde_json::json!({
                    "textDocument": { "uri": uri },
                    "range": {
                        "start": { "line": 0, "character": 0 },
                        "end": {
                            "line": line_count,
                            "character": last.encode_utf16().count()
                        },
                    },
                }),
                &uri,
            )
            .await;
        let decoded = inlay_hints_from_value(&hints);
        println!("{relative}: inlay hints {}", decoded.len());
        // A hint with textEdits must be findable at its own position (the acceptance lookup).
        for hint in decoded.iter().take(3) {
            let lookup = inlay_hint_edits_at(&hints, hint.line, hint.character);
            assert!(
                matches!(
                    lookup,
                    InlayHintEditLookup::Found(_) | InlayHintEditLookup::NoEdits
                ),
                "acceptance lookup missed hint at {}:{}",
                hint.line,
                hint.character
            );
        }
    }

    if !session.client.supports_code_lens() {
        return;
    }
    let lenses = session
        .request_document(
            "textDocument/codeLens",
            serde_json::json!({ "textDocument": { "uri": uri } }),
            &uri,
        )
        .await;
    let decoded = code_lenses_from_value(&lenses);
    println!("{relative}: code lenses {}", decoded.len());
    if session.client.supports_code_lens_resolve() {
        for lens in decoded.iter().filter(|lens| lens.command.is_none()) {
            let params = code_lens_resolve_params(lens, |line, character| (line, character));
            let resolved = session.request("codeLens/resolve", params).await;
            assert!(
                resolved.get("command").is_some(),
                "a server with resolveProvider left a lens command-less: {resolved}"
            );
            println!("{relative}: code lens resolved to {resolved}");
        }
    }
}

/// Print every capability surface the client decoded, so the evidence doc records what each real
/// server actually advertises (the list drives which surfaces are asserted below).
async fn report_capabilities(id: &str, workspace: fn() -> tempfile::TempDir) {
    let Some(session) = Session::start(id, workspace()).await else {
        return;
    };
    let capabilities = session
        .client
        .capabilities()
        .expect("capabilities after initialize");
    println!(
        "{id}: hover={} completion={} signature={} definition={} references={} formatting={} \
         rename={} codeAction={} documentSymbol={}",
        capabilities.hover_provider.is_some(),
        capabilities.completion_provider.is_some(),
        capabilities.signature_help_provider.is_some(),
        capabilities.definition_provider.is_some(),
        capabilities.references_provider.is_some(),
        capabilities.document_formatting_provider.is_some(),
        capabilities.rename_provider.is_some(),
        capabilities.code_action_provider.is_some(),
        capabilities.document_symbol_provider.is_some(),
    );
    println!(
        "{id}: semantic(full={}, delta={}, range={}, tokenTypes={}) inlay={} workspaceSymbol={} \
         codeLens={} codeLensResolve={} pullDiagnostics={} signatureTriggers={:?}",
        session.client.supports_semantic_tokens_full(),
        session.client.supports_semantic_token_delta(),
        session.client.supports_semantic_token_range(),
        session
            .client
            .semantic_tokens_legend()
            .map_or(0, |legend| legend.token_types.len()),
        session.client.supports_inlay_hints(),
        session.client.supports_workspace_symbols(),
        session.client.supports_code_lens(),
        session.client.supports_code_lens_resolve(),
        session.client.supports_pull_diagnostics(),
        session.client.signature_help_trigger_characters(),
    );
    println!(
        "{id}: executeCommand ids={:?}",
        session.client.execute_command_ids()
    );
    session.finish().await;
}

#[tokio::test]
#[ignore = "opt-in real-server job: requires real language servers on PATH"]
async fn real_rust_analyzer_reports_its_capabilities() {
    report_capabilities("rust-analyzer", rust_workspace).await;
}

#[tokio::test]
#[ignore = "opt-in real-server job: requires real language servers on PATH"]
async fn real_typescript_language_server_reports_its_capabilities() {
    report_capabilities("typescript-language-server", typescript_workspace).await;
}

#[tokio::test]
#[ignore = "opt-in real-server job: requires real language servers on PATH"]
async fn real_rust_analyzer_surfaces() {
    let Some(session) = Session::start("rust-analyzer", rust_workspace()).await else {
        return;
    };
    assert_eq!(session.client.encoding(), Some(ClientEncoding::Utf16));
    let uri = session.uri("src/lib.rs");
    exercise_document_surfaces(&session, "src/lib.rs", "rust", "parse_document(", "Store").await;
    exercise_semantic_tokens(&session, "src/lib.rs").await;
    exercise_hints_and_lenses(&session, "src/lib.rs").await;

    // rust-analyzer 1.99 advertises pull diagnostics; request a full report, then pull again with
    // the previous result id and accept `full` or `unchanged` (both are legal answers).
    if session.client.supports_pull_diagnostics() {
        let first = session
            .request_document(
                "textDocument/diagnostic",
                serde_json::json!({ "textDocument": { "uri": uri } }),
                &uri,
            )
            .await;
        let report = pull_diagnostics_from_value(&first)
            .unwrap_or_else(|error| panic!("pull diagnostics: {error}\n{first}"));
        println!(
            "src/lib.rs: pull diagnostics {} items, resultId {:?}",
            report.diagnostics.len(),
            report.result_id
        );
        let mut params = serde_json::json!({ "textDocument": { "uri": uri } });
        if let Some(previous) = &report.result_id {
            params["previousResultId"] = serde_json::json!(previous);
        }
        let second = session
            .request_with("textDocument/diagnostic", params, DIAGNOSTIC)
            .await;
        let second_report = pull_diagnostics_from_value(&second)
            .unwrap_or_else(|error| panic!("second pull diagnostics: {error}\n{second}"));
        println!(
            "src/lib.rs: second pull unchanged={} items={}",
            second_report.unchanged,
            second_report.diagnostics.len()
        );
    }

    // A signature-trigger probe (the capability the editor uses to decide when to ask).
    let triggers = session.client.signature_help_trigger_characters();
    assert!(
        triggers
            .as_ref()
            .is_some_and(|triggers| !triggers.is_empty()),
        "rust-analyzer advertises no signature triggers"
    );
    session.finish().await;
}

#[tokio::test]
#[ignore = "opt-in real-server job: requires real language servers on PATH"]
async fn real_typescript_language_server_surfaces() {
    let Some(session) = Session::start("typescript-language-server", typescript_workspace()).await
    else {
        return;
    };
    assert_eq!(session.client.encoding(), Some(ClientEncoding::Utf16));
    exercise_document_surfaces(
        &session,
        "src/index.ts",
        "typescript",
        "parseDocument(",
        "Store",
    )
    .await;
    exercise_semantic_tokens(&session, "src/index.ts").await;
    exercise_hints_and_lenses(&session, "src/index.ts").await;

    // A real `workspace/executeCommand` on an id the server advertises: tsserver's generic request
    // proxy answers `quickinfo` read-only. A server that advertises nothing keeps the typed
    // refusal path (rust-analyzer: `execute_command_ids` is `None`).
    let advertised = session.client.execute_command_ids().unwrap_or_default();
    assert!(
        !advertised.is_empty(),
        "typescript-language-server advertised no commands"
    );
    if advertised
        .iter()
        .any(|id| id == "typescript.tsserverRequest")
    {
        let uri = session.uri("src/index.ts");
        let result = session
            .request(
                "workspace/executeCommand",
                serde_json::json!({
                    "command": "typescript.tsserverRequest",
                    "arguments": ["quickinfo", { "file": uri, "line": 28, "offset": 12 }],
                }),
            )
            .await;
        println!("workspace/executeCommand tsserverRequest: {result}");
        assert!(!result.is_null(), "executeCommand returned null");
    }
    session.finish().await;
}

#[tokio::test]
#[ignore = "opt-in real-server job: requires real language servers on PATH"]
async fn real_servers_restart_answers_again() {
    // The engine's restart route tears a server down and starts a new process; after a real
    // `shutdown`+`exit` the second initialization must work (no stale state in the client).
    let Some(first) = Session::start("typescript-language-server", typescript_workspace()).await
    else {
        return;
    };
    let uri = first.uri("src/index.ts");
    let text = first.text("src/index.ts");
    first.client.did_open(&uri, "typescript", 1, &text);
    let hover = first
        .request_document(
            "textDocument/hover",
            serde_json::json!({
                "textDocument": { "uri": uri },
                "position": { "line": 0, "character": 17 },
            }),
            &uri,
        )
        .await;
    println!("hover before restart: {hover}");
    first.client.shutdown().await;

    let Some(second) = Session::start("typescript-language-server", typescript_workspace()).await
    else {
        return;
    };
    second.client.did_open(
        &second.uri("src/index.ts"),
        "typescript",
        1,
        &second.text("src/index.ts"),
    );
    let hover = second
        .request_document(
            "textDocument/hover",
            serde_json::json!({
                "textDocument": { "uri": second.uri("src/index.ts") },
                "position": { "line": 0, "character": 17 },
            }),
            &second.uri("src/index.ts"),
        )
        .await;
    assert!(
        hover.get("contents").is_some(),
        "hover after restart lost its contents: {hover}"
    );
    second.finish().await;
}
/// A Rust crate with `#[test]` functions: the only shape where rust-analyzer emits a runnable
/// (`▶︎ Run Test`) code lens, which is what this round's real lens test drives. The local
/// `expect_test` crate is a **path dependency** (no network): rust-analyzer recognises the
/// `expect_test::expect!` macro and adds the `↺ Update Tests (Expect)` lens to the test that uses it.
fn rust_workspace_with_tests() -> tempfile::TempDir {
    workspace_with(&[
        (
            "Cargo.toml",
            "[package]\nname = \"real_lens_fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nexpect_test = { path = \"expect_test\" }\n",
        ),
        (
            "src/lib.rs",
            "pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n\npub struct Store {\n    items: Vec<i32>,\n}\n\nimpl Store {\n    pub fn total(&self) -> i32 {\n        self.items.iter().sum()\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn adds_numbers() {\n        assert_eq!(add(1, 2), 3);\n    }\n\n    #[test]\n    fn totals_items() {\n        let store = Store { items: vec![1, 2, 3] };\n        assert_eq!(store.total(), 6);\n    }\n}\n\n#[test]\nfn snapshot_test() {\n    expect_test::expect![\"one\"].assert_eq(\"one\");\n}\n",
        ),
        (
            "expect_test/Cargo.toml",
            "[package]\nname = \"expect_test\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        ),
        (
            "expect_test/src/lib.rs",
            "#[macro_export]\nmacro_rules! expect {\n    ($value:expr) => {\n        expect_test::Expect::new($value)\n    };\n}\n\npub struct Expect(&'static str);\n\nimpl Expect {\n    pub fn new(value: &'static str) -> Self {\n        Self(value)\n    }\n\n    pub fn assert_eq(&self, actual: &str) {\n        assert_eq!(self.0, actual);\n    }\n}\n",
        ),
    ])
}

/// The real rust-analyzer 1.99.0 code-lens round: with the client's `experimental.commands`
/// capability and the configured `rust-analyzer.lens.*` settings, the server emits lenses; an
/// unresolved reference lens is resolved through the real `codeLens/resolve` hop, and the `Run
/// Test` lens's `rust-analyzer.runSingle` argument classifies into a bounded cargo job plan.
#[tokio::test]
#[ignore = "opt-in real-server job: requires rust-analyzer"]
async fn real_rust_analyzer_code_lenses_resolve_and_classify() {
    let Some(session) = Session::start("rust-analyzer", rust_workspace_with_tests()).await else {
        return;
    };
    let uri = session.uri("src/lib.rs");
    session.open("src/lib.rs", "rust", 1);
    let deadline = std::time::Instant::now() + Duration::from_secs(180);
    let lenses = loop {
        let value = session
            .request_document(
                "textDocument/codeLens",
                serde_json::json!({ "textDocument": { "uri": uri } }),
                &uri,
            )
            .await;
        let lenses = code_lenses_from_value(&value);
        // rust-analyzer publishes annotations incrementally while its project model settles: wait
        // for the runnable and the debug lens themselves rather than for "any lens" (a first answer
        // can carry only the reference lenses, which would make the assertions below race).
        if lenses
            .iter()
            .any(|lens| lens.command.as_deref() == Some("rust-analyzer.runSingle"))
            && lenses
                .iter()
                .any(|lens| lens.command.as_deref() == Some("rust-analyzer.debugSingle"))
        {
            break lenses;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "rust-analyzer returned no runnable/debug code lens after 180 s: {lenses:?}"
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    println!(
        "rust-analyzer code lenses: {} ({})",
        lenses.len(),
        lenses
            .iter()
            .map(|lens| lens
                .command
                .clone()
                .unwrap_or_else(|| "<needs resolve>".to_string()))
            .collect::<Vec<_>>()
            .join(", ")
    );

    // A real `codeLens/resolve` for an unresolved lens.
    if let Some(unresolved) = lenses
        .iter()
        .find(|lens| lens.command.is_none() && lens.data.is_some())
    {
        let params = code_lens_resolve_params(unresolved, |line, character| (line, character));
        let resolved = session
            .request_with("codeLens/resolve", params, INTERACTIVE)
            .await;
        let resolved =
            resolved_code_lens_from_value(&resolved).expect("resolved code lens is a lens");
        assert!(
            resolved.command.is_some(),
            "unresolved lens stayed unresolved: {resolved:?}"
        );
        println!(
            "codeLens/resolve: <needs resolve> -> {}",
            resolved.command.clone().unwrap_or_default()
        );
    } else {
        println!("codeLens/resolve: every lens arrived resolved");
    }

    // At least one safe runnable, classified into a shell-free cargo plan. rust-analyzer can emit
    // several `test-mod` runnables (the crate root's empty "all tests" filter is normalized by the
    // planner), so the test picks the first one that classifies as a plain run.
    let run = lenses
        .iter()
        .find(|lens| {
            lens.command.as_deref() == Some("rust-analyzer.runSingle")
                && runnable_plan(&lens.arguments).is_ok_and(|plan| !plan.update_test)
        })
        .expect("rust-analyzer should emit a Run Test lens for the #[test] fixture");
    let plan = runnable_plan(&run.arguments).expect("a bounded cargo plan");
    assert_eq!(plan.argv.first().map(String::as_str), Some("cargo"));
    assert!(
        plan.argv
            .iter()
            .any(|argument| argument == "test" || argument == "run"),
        "expected a cargo test/run plan: {:?}",
        plan.argv
    );
    println!(
        "runnablePlan: label={:?} argv={:?} cwd={:?} env={:?}",
        plan.label,
        plan.argv,
        plan.cwd,
        plan.environment.keys().collect::<Vec<_>>()
    );
    assert!(
        session
            .client
            .supports_client_command("rust-analyzer.runSingle")
    );
    assert!(
        session
            .client
            .supports_client_command("rust-analyzer.debugSingle")
    );

    // ── the debug lens: same runnable, mapped to a bounded cargo build ──────────────────────
    let debug = lenses
        .iter()
        .find(|lens| {
            lens.command.as_deref() == Some("rust-analyzer.debugSingle")
                && debug_plan(&lens.arguments).is_ok()
        })
        .expect("rust-analyzer should emit a Debug lens once debugSingle is advertised");
    let debug_plan = debug_plan(&debug.arguments).expect("a bounded debug build plan");
    assert_eq!(
        debug_plan.build_argv.first().map(String::as_str),
        Some("cargo")
    );
    assert!(
        debug_plan
            .build_argv
            .iter()
            .any(|argument| argument == "--message-format=json"),
        "the debug build must ask cargo for its JSON artifacts: {:?}",
        debug_plan.build_argv
    );
    assert!(debug_plan.wants_test, "the fixture lens is a test runnable");
    println!(
        "debugPlan: label={:?} build_argv={:?} executable_args={:?} wants_test={}",
        debug_plan.label, debug_plan.build_argv, debug_plan.executable_args, debug_plan.wants_test
    );
    // rust-analyzer itself does not answer for a client command: `-32601 unknown request`.
    let refusal = session
        .client
        .request_retrying(
            "workspace/executeCommand",
            serde_json::json!({
                "command": "rust-analyzer.debugSingle",
                "arguments": debug.arguments,
            }),
            INTERACTIVE,
        )
        .await
        .expect_err("rust-analyzer must not execute a client-side debug command");
    println!("executeCommand debugSingle: {refusal}");

    // ── the Update Tests lens: a `runSingle` cargo job carrying the update environment ─────
    let update = lenses
        .iter()
        .find(|lens| {
            lens.command.as_deref() == Some("rust-analyzer.runSingle")
                && runnable_plan(&lens.arguments).is_ok_and(|plan| plan.update_test)
        })
        .expect("rust-analyzer should emit an Update Tests lens for the expect_test fixture");
    let update_plan = runnable_plan(&update.arguments).expect("a bounded update plan");
    assert!(update_plan.update_test);
    assert_eq!(
        update_plan
            .environment
            .get("UPDATE_EXPECT")
            .map(String::as_str),
        Some("1"),
        "the update lens carries UPDATE_EXPECT=1: {:?}",
        update_plan.environment
    );
    println!(
        "updatePlan: label={:?} argv={:?} env={:?}",
        update_plan.label,
        update_plan.argv,
        update_plan.environment.keys().collect::<Vec<_>>()
    );
    session.finish().await;
}

/// The real typescript-language-server side of the same round: it advertises its command provider
/// statically (unlike rust-analyzer), it asks `workspace/configuration` for `formattingOptions`
/// (which the client answers `null` because no configured section exists — legal), and it emits no
/// code lens by default (an honest zero, not a fake one).
#[tokio::test]
#[ignore = "opt-in real-server job: requires typescript-language-server"]
async fn real_typescript_server_answers_configuration_and_advertises_commands() {
    let Some(session) = Session::start("typescript-language-server", typescript_workspace()).await
    else {
        return;
    };
    let commands = session
        .client
        .execute_command_ids()
        .expect("typescript-language-server advertises executeCommandProvider");
    println!("typescript execute commands: {commands:?}");
    assert!(
        commands
            .iter()
            .any(|command| command == "typescript.tsserverRequest"),
        "the tsserver request command must be advertised: {commands:?}"
    );
    // The client answers the server's `workspace/configuration` request (section
    // `formattingOptions`) from its configured settings; with no configured section the answer is
    // `null`, which the server treats as "use defaults".
    let configuration = session.client.configuration();
    assert!(
        configuration.section("formattingOptions").is_none(),
        "the fixture configures no formattingOptions section"
    );
    let uri = session.uri("src/index.ts");
    session.open("src/index.ts", "typescript", 1);
    let lenses = session
        .request_document(
            "textDocument/codeLens",
            serde_json::json!({ "textDocument": { "uri": uri } }),
            &uri,
        )
        .await;
    let lenses = code_lenses_from_value(&lenses);
    println!("typescript code lenses: {}", lenses.len());
    session.finish().await;
}
