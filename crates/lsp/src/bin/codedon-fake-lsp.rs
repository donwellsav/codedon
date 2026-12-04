//! `codedon-fake-lsp`: the protocol double (V3 / research E92).
//!
//! A real separate process speaking the real wire over real pipes, with a misbehaviour matrix so
//! the framing layer, the cancellation path, the crash handling and the edit-safety matrix are
//! testable in CI without any language server installed. It is a workspace binary (so
//! `cargo test --workspace --locked` and `cargo deny` cover it) and is **never spawned by the
//! product**.
//!
//! ```text
//! codedon-fake-lsp [--version] [--mode=normal]
//!                  [--position-encoding=utf-8] [--delay-ms=N]
//!                  [--crash-after=initialize] [--exit-mid-request]
//!                  [--no-cancel] [--record-cancels]
//!                  [--garbage=framing|json] [--oversize]
//!                  [--apply-edit] [--slow-diagnostics] [--stderr-noise]
//!                  [--spawn-child] [--rename-siblings=N]
//! ```
//!
//! Machine-readable lines on stderr (the tests parse them):
//!
//! ```text
//! cancel id=<n> method=<method>      # --record-cancels
//! apply_edit applied=<true|false>    # --apply-edit, after the client answered
//! did_open uri=<uri> version=<n>     # always
//! child pid=<n>                      # --spawn-child
//! ```

use std::time::Duration;

use codedon_lsp::jsonrpc::{Message, RequestId, read_frame, write_frame};
use serde_json::{Value, json};
use tokio::io::{AsyncWriteExt, BufReader};

/// The server→client request id the fake uses for `workspace/applyEdit`.
const APPLY_EDIT_ID: i64 = 9_000;
/// The server→client request id the fake uses for `workspace/configuration`.
const CONFIGURATION_REQUEST_ID: i64 = 9_001;

/// What the fake observed from the client, observable through `workspace/executeCommand fake.echo`.
#[derive(Debug, Default)]
struct Observed {
    /// The answer to the fake's `workspace/configuration` request.
    configuration: Option<Value>,
    /// The last `workspace/didChangeConfiguration` `settings` object.
    did_change: Option<Value>,
}

#[derive(Debug, Clone)]
struct Options {
    position_encoding: &'static str,
    delay_ms: u64,
    crash_after_initialize: bool,
    exit_mid_request: bool,
    no_cancel: bool,
    record_cancels: bool,
    garbage: Option<&'static str>,
    oversize: bool,
    apply_edit: bool,
    slow_diagnostics: bool,
    stderr_noise: bool,
    spawn_child: bool,
    rename_siblings: usize,
    /// Schema revision 23: omit the pull-diagnostics capability (push-only server).
    no_pull_diagnostics: bool,
    /// Omit `codeLensProvider.resolveProvider` (unresolved lenses stay unresolved).
    no_code_lens_resolve: bool,
    /// Schema revision 26: attach `textEdits` to the inlay hint (an acceptable hint).
    inlay_edits: bool,
    /// Omit `executeCommandProvider` (no command is executable).
    no_execute_command: bool,
    /// Schema revision 26: omit the `full` semantic-token request (range-only server).
    no_semantic_full: bool,
    /// Advertise `full: true` without delta support.
    no_semantic_delta: bool,
    /// Answer every delta request with LSP's content-modified error (stale `resultId` fallback).
    semantic_stale: bool,
    /// The `signatureHelpProvider.triggerCharacters` the fake advertises.
    signature_triggers: Vec<String>,
    /// A name echoed by `workspace/executeCommand` so the per-language selection is observable.
    fake_name: Option<String>,
    /// Answer this advertised method with JSON-RPC `MethodNotFound` (a server that advertises a
    /// provider but refuses a particular document — the real-server shape the engine maps to a typed
    /// capability refusal instead of `lsp_server_failed`).
    method_not_found: Option<String>,
    /// Real code-lens round: after `initialize`, request `workspace/configuration` with the real
    /// rust-analyzer section plus an unconfigured one (the answer is observable through `fake.echo`).
    request_configuration: bool,
    /// Real code-lens round: return a safe `rust-analyzer.runSingle` cargo lens and an unsafe shell
    /// runnable lens, so the engine's classification and job mapping are exercised deterministically.
    runnable_lens: bool,
    /// Code-lens debug/update round: return the real 1.99.0 lens matrix — a Run lens, the `⚙ Debug`
    /// lens with the same runnable, an "Update Tests" `runSingle` lens carrying `UPDATE_EXPECT=1`,
    /// and a shell Debug lens (the typed `debug_not_cargo` refusal).
    debug_lens: bool,
}

impl Options {
    fn parse(args: &[String]) -> Result<Self, String> {
        let mut options = Self {
            position_encoding: "utf-16",
            delay_ms: 0,
            crash_after_initialize: false,
            exit_mid_request: false,
            no_cancel: false,
            record_cancels: false,
            garbage: None,
            oversize: false,
            apply_edit: false,
            slow_diagnostics: false,
            stderr_noise: false,
            spawn_child: false,
            rename_siblings: 2,
            no_pull_diagnostics: false,
            no_code_lens_resolve: false,
            no_execute_command: false,
            inlay_edits: false,
            no_semantic_full: false,
            no_semantic_delta: false,
            semantic_stale: false,
            signature_triggers: vec!["(".to_string(), ",".to_string()],
            fake_name: None,
            method_not_found: None,
            request_configuration: false,
            runnable_lens: false,
            debug_lens: false,
        };
        for arg in args {
            match arg.as_str() {
                "--mode=normal" => {}
                // The registry's typescript/bash argv carries `--stdio`; the fake ignores it so a
                // per-server path override can run this binary for any registry descriptor.
                "--stdio" => {}
                "--position-encoding=utf-8" => options.position_encoding = "utf-8",
                "--crash-after=initialize" => options.crash_after_initialize = true,
                "--exit-mid-request" => options.exit_mid_request = true,
                "--no-cancel" => options.no_cancel = true,
                "--record-cancels" => options.record_cancels = true,
                "--garbage=framing" => options.garbage = Some("framing"),
                "--garbage=json" => options.garbage = Some("json"),
                "--oversize" => options.oversize = true,
                "--apply-edit" => options.apply_edit = true,
                "--slow-diagnostics" => options.slow_diagnostics = true,
                "--stderr-noise" => options.stderr_noise = true,
                "--spawn-child" => options.spawn_child = true,
                "--no-pull-diagnostics" => options.no_pull_diagnostics = true,
                "--no-code-lens-resolve" => options.no_code_lens_resolve = true,
                "--no-execute-command" => options.no_execute_command = true,
                "--inlay-edits" => options.inlay_edits = true,
                "--no-semantic-full" => options.no_semantic_full = true,
                "--no-semantic-delta" => options.no_semantic_delta = true,
                "--semantic-stale" => options.semantic_stale = true,
                "--request-configuration" => options.request_configuration = true,
                "--runnable-lens" => options.runnable_lens = true,
                "--debug-lens" => options.debug_lens = true,
                other => {
                    if let Some(value) = other.strip_prefix("--delay-ms=") {
                        options.delay_ms =
                            value.parse().map_err(|_| format!("bad delay {value}"))?;
                    } else if let Some(value) = other.strip_prefix("--rename-siblings=") {
                        options.rename_siblings =
                            value.parse().map_err(|_| format!("bad siblings {value}"))?;
                    } else if let Some(value) = other.strip_prefix("--signature-triggers=") {
                        options.signature_triggers = value.split(',').map(str::to_string).collect();
                    } else if let Some(value) = other.strip_prefix("--fake-name=") {
                        options.fake_name = Some(value.to_string());
                    } else if let Some(value) = other.strip_prefix("--method-not-found=") {
                        options.method_not_found = Some(value.to_string());
                    } else {
                        return Err(format!("unknown argument {other}"));
                    }
                }
            }
        }
        Ok(options)
    }
}

#[derive(Debug, Default)]
struct Documents {
    by_uri: std::collections::HashMap<String, (String, i64)>,
}

impl Documents {
    fn text(&self, uri: &str) -> String {
        self.by_uri
            .get(uri)
            .map(|(text, _)| text.clone())
            .unwrap_or_default()
    }

    fn version(&self, uri: &str) -> Option<i64> {
        self.by_uri.get(uri).map(|(_, version)| *version)
    }
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--version") {
        println!(
            "codedon-fake-lsp {} (codedon step 8)",
            env!("CARGO_PKG_VERSION")
        );
        return;
    }
    let options = match Options::parse(&args) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("codedon-fake-lsp: {error}");
            std::process::exit(2);
        }
    };
    if options.stderr_noise {
        eprintln!("this line is not protocol: it must never be parsed as a frame");
    }
    if options.spawn_child {
        // A grandchild that outlives the direct child unless tree-kill works.
        let child = std::process::Command::new(std::env::current_exe().expect("current exe"))
            .arg("--mode=normal")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        if let Ok(child) = child {
            eprintln!("child pid={}", child.id());
        }
    }
    let stdin = tokio::io::stdin();
    let mut stdout = tokio::io::stdout();
    let mut reader = BufReader::new(stdin);
    let mut documents = Documents::default();
    let mut pending_methods: std::collections::HashMap<i64, String> =
        std::collections::HashMap::new();
    let mut apply_edit_sent = false;
    let mut apply_edit_answer: Option<bool> = None;
    let mut observed = Observed::default();
    let mut configuration_requested = false;
    loop {
        let frame = match read_frame(&mut reader).await {
            Ok(Some(frame)) => frame,
            Ok(None) => break,
            Err(error) => {
                eprintln!("fake-lsp: framing error: {error}");
                std::process::exit(3);
            }
        };
        let message = match Message::parse(&frame) {
            Ok(message) => message,
            Err(error) => {
                eprintln!("fake-lsp: bad json: {error}");
                std::process::exit(3);
            }
        };
        match message {
            Message::Request { id, method, params } => {
                if let RequestId::Number(number) = &id {
                    pending_methods.insert(*number, method.clone());
                }
                if options.delay_ms > 0 && method != "initialize" {
                    tokio::time::sleep(Duration::from_millis(options.delay_ms)).await;
                }
                if method == "shutdown" {
                    respond(&mut stdout, &id, Value::Null).await;
                    continue;
                }
                if options.exit_mid_request && method != "initialize" {
                    std::process::exit(4);
                }
                // Schema revision 26: the delta/stale matrix. An unknown or deliberately stale
                // `previousResultId` is LSP's `ContentModified` error; the client must fall back to
                // a full request rather than present a splice it could not verify.
                if method == "textDocument/semanticTokens/full/delta" {
                    let previous = params
                        .get("previousResultId")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    if options.semantic_stale || previous != "fake-sem-1" {
                        let message = Message::error_response(
                            &id,
                            -32801,
                            "content modified: the previous result id is stale",
                        );
                        send(&mut stdout, &message).await;
                        continue;
                    }
                }
                // The real-server shape: the server advertised the provider but refuses this
                // particular request with `MethodNotFound`. The engine maps it to its typed
                // capability refusal rather than an opaque `lsp_server_failed`.
                if options.method_not_found.as_deref() == Some(method.as_str()) {
                    let message = Message::error_response(
                        &id,
                        -32601,
                        format!("method not found (advertised but refused): {method}"),
                    );
                    send(&mut stdout, &message).await;
                    continue;
                }
                let result = match method.as_str() {
                    "initialize" => initialize_result(&options),
                    "textDocument/hover" => hover_result(&options, &documents, &params),
                    "textDocument/completion" => completion_result(&options, &params),
                    "textDocument/signatureHelp" => json!({
                        "signatures": [{ "label": "fake(x: string) -> string" }],
                        "activeSignature": 0,
                        "activeParameter": 0,
                    }),
                    "textDocument/definition" => json!([{
                        "uri": params.pointer("/textDocument/uri").cloned().unwrap_or(json!("")),
                        "range": range_for(&options, &documents, &params),
                    }]),
                    "textDocument/references" => json!([{
                        "uri": params.pointer("/textDocument/uri").cloned().unwrap_or(json!("")),
                        "range": range_for(&options, &documents, &params),
                    }]),
                    "textDocument/documentSymbol" => json!([{
                        "name": "fake_symbol",
                        "kind": 12,
                        "range": range_for(&options, &documents, &params),
                        "selectionRange": range_for(&options, &documents, &params),
                    }]),
                    "textDocument/formatting" => {
                        let uri = params
                            .pointer("/textDocument/uri")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let text = documents.text(&uri);
                        json!([{ "range": full_range(&options, &documents, &uri), "newText": text }])
                    }
                    "textDocument/rename" => rename_result(&options, &documents, &params),
                    "textDocument/codeAction" => code_action_result(&options, &params),
                    // B8.5 follow-up: the optional overlay methods.
                    "workspace/symbol" => workspace_symbol_result(&options, &documents, &params),
                    "textDocument/inlayHint" => inlay_hint_result(&options, &documents, &params),
                    "textDocument/semanticTokens/full" => {
                        semantic_tokens_result(&options, &documents, &params)
                    }
                    "textDocument/semanticTokens/full/delta" => {
                        semantic_tokens_delta_result(&options, &documents, &params)
                    }
                    "textDocument/semanticTokens/range" => {
                        semantic_tokens_result(&options, &documents, &params)
                    }
                    "textDocument/codeLens" => code_lens_result(&options, &documents, &params),
                    "codeLens/resolve" => code_lens_resolve_result(&options, &params),
                    "textDocument/diagnostic" => {
                        pull_diagnostics_result(&options, &documents, &params)
                    }
                    "workspace/executeCommand" => {
                        execute_command_result(&options, &params, &observed)
                    }
                    other => {
                        let message = Message::error_response(
                            &id,
                            -32601,
                            format!("fake-lsp does not implement {other}"),
                        );
                        send(&mut stdout, &message).await;
                        continue;
                    }
                };
                respond(&mut stdout, &id, result).await;
                if method == "initialize" {
                    if options.stderr_noise {
                        eprintln!("fake-lsp: initialized (not protocol)");
                    }
                    if options.request_configuration && !configuration_requested {
                        configuration_requested = true;
                        let request = Message::Request {
                            id: RequestId::Number(CONFIGURATION_REQUEST_ID),
                            method: "workspace/configuration".to_string(),
                            params: json!({
                                "items": [
                                    { "section": "rust-analyzer" },
                                    { "section": "formattingOptions" },
                                    { "section": "unconfigured" },
                                ]
                            }),
                        };
                        send(&mut stdout, &request).await;
                    }
                    if options.oversize {
                        let _ = stdout.write_all(b"Content-Length: 41943040\r\n\r\n").await;
                        let _ = stdout.flush().await;
                        tokio::time::sleep(Duration::from_secs(5)).await;
                    }
                    if let Some(garbage) = options.garbage {
                        match garbage {
                            "framing" => {
                                let _ = stdout.write_all(b"this is not a header\r\n\r\n").await;
                            }
                            "json" => {
                                let body = b"{not json";
                                let frame = format!("Content-Length: {}\r\n\r\n", body.len());
                                let _ = stdout.write_all(frame.as_bytes()).await;
                                let _ = stdout.write_all(body).await;
                            }
                            _ => {}
                        }
                        let _ = stdout.flush().await;
                    }
                    if options.apply_edit {
                        let message = Message::Request {
                            id: RequestId::Number(APPLY_EDIT_ID),
                            method: "workspace/applyEdit".to_string(),
                            params: json!({
                                "label": "fake server edit",
                                "edit": {
                                    "changes": {
                                        "file:///fake/never.rs": [{
                                            "range": { "start": {"line":0,"character":0}, "end": {"line":0,"character":0} },
                                            "newText": "x"
                                        }]
                                    }
                                }
                            }),
                        };
                        send(&mut stdout, &message).await;
                        apply_edit_sent = true;
                    }
                    if options.crash_after_initialize {
                        std::process::exit(5);
                    }
                }
            }
            Message::Notification { method, params } => match method.as_str() {
                "textDocument/didOpen" => {
                    let uri = params
                        .pointer("/textDocument/uri")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let text = params
                        .pointer("/textDocument/text")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let version = params
                        .pointer("/textDocument/version")
                        .and_then(Value::as_i64)
                        .unwrap_or(0);
                    documents.by_uri.insert(uri.clone(), (text, version));
                    eprintln!("did_open uri={uri} version={version}");
                    if options.slow_diagnostics {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                    let notification = diagnostics_notification(&options, &documents, &uri);
                    send(&mut stdout, &notification).await;
                }
                "textDocument/didChange" => {
                    let uri = params
                        .pointer("/textDocument/uri")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let version = params
                        .pointer("/textDocument/version")
                        .and_then(Value::as_i64)
                        .unwrap_or(0);
                    let text = params
                        .pointer("/contentChanges/0/text")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    documents.by_uri.insert(uri.clone(), (text, version));
                }
                "textDocument/didClose" => {}
                "$/cancelRequest" if options.record_cancels => {
                    let id = params.get("id").and_then(Value::as_i64).unwrap_or(-1);
                    let method = pending_methods
                        .get(&id)
                        .cloned()
                        .unwrap_or_else(|| "<?>".to_string());
                    let text = if options.no_cancel {
                        "ignored"
                    } else {
                        "accepted"
                    };
                    eprintln!("cancel id={id} method={method} {text}");
                }
                "workspace/didChangeConfiguration" => {
                    observed.did_change =
                        Some(params.get("settings").cloned().unwrap_or(Value::Null));
                }
                _ => {}
            },
            Message::Response { id, result } => {
                if id == RequestId::Number(APPLY_EDIT_ID) {
                    apply_edit_answer = result.get("applied").and_then(Value::as_bool);
                }
                if id == RequestId::Number(CONFIGURATION_REQUEST_ID) {
                    observed.configuration = Some(result);
                }
            }
            Message::Error { id, .. } => {
                if id == RequestId::Number(APPLY_EDIT_ID) {
                    apply_edit_answer = Some(false);
                }
            }
        }
        if apply_edit_sent && apply_edit_answer.is_some() {
            eprintln!("apply_edit applied={}", apply_edit_answer.unwrap_or(false));
            apply_edit_sent = false;
            apply_edit_answer = None;
        }
    }
}

async fn send<W: tokio::io::AsyncWrite + Unpin>(writer: &mut W, message: &Message) {
    let body = match message.to_body() {
        Ok(body) => body,
        Err(error) => {
            eprintln!("fake-lsp: encode: {error}");
            return;
        }
    };
    if let Err(error) = write_frame(writer, &body).await {
        eprintln!("fake-lsp: write: {error}");
    }
}

async fn respond<W: tokio::io::AsyncWrite + Unpin>(writer: &mut W, id: &RequestId, result: Value) {
    send(writer, &Message::response(id, result)).await;
}

fn initialize_result(options: &Options) -> Value {
    let mut capabilities = json!({
        "positionEncoding": options.position_encoding,
        "textDocumentSync": { "openClose": true, "change": 1, "save": { "includeText": false } },
        "hoverProvider": true,
        "completionProvider": { "triggerCharacters": [".", ":"] },
        "signatureHelpProvider": { "triggerCharacters": options.signature_triggers },
        "definitionProvider": true,
        "referencesProvider": true,
        "documentSymbolProvider": true,
        "documentFormattingProvider": true,
        "renameProvider": { "prepareProvider": false },
        "codeActionProvider": { "codeActionKinds": ["quickfix", "refactor"] },
        // B8.5 follow-up: the optional overlays the client advertises.
        "workspaceSymbolProvider": true,
        "codeLensProvider": { "resolveProvider": !options.no_code_lens_resolve },
        "inlayHintProvider": true,
        // Schema revision 26: full/delta/range capability matrix. `--no-semantic-full` is the
        // range-only server; `--no-semantic-delta` keeps full but not deltas.
        "semanticTokensProvider": {
            "legend": {
                "tokenTypes": ["keyword", "function", "variable"],
                "tokenModifiers": ["declaration", "readonly"]
            },
            "full": if options.no_semantic_full {
                json!(false)
            } else if options.no_semantic_delta {
                json!(true)
            } else {
                json!({ "delta": true })
            },
            "range": true
        },
    });
    if !options.no_pull_diagnostics {
        capabilities["diagnosticProvider"] = json!({
            "identifier": "codedon-fake-lsp",
            "interFileDependencies": false,
            "workspaceDiagnostics": false,
        });
    }
    if !options.no_execute_command {
        capabilities["executeCommandProvider"] = json!({
            "commands": ["fake.showReferences", "fake.rename", "fake.noop", "fake.echo"],
        });
    }
    json!({
        "capabilities": capabilities,
        "serverInfo": { "name": "codedon-fake-lsp", "version": env!("CARGO_PKG_VERSION") },
    })
}

/// The first `MARK` in a document, in the server's negotiated encoding.
fn mark_range(options: &Options, text: &str) -> Value {
    let Some(byte_index) = text.find("MARK") else {
        return json!({ "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } });
    };
    let prefix = &text[..byte_index];
    let line = prefix.matches('\n').count();
    let line_start = prefix.rfind('\n').map_or(0, |index| index + 1);
    let column_bytes = byte_index - line_start;
    let column_utf16: usize = text[line_start..byte_index].encode_utf16().count();
    let character = if options.position_encoding == "utf-8" {
        column_bytes
    } else {
        column_utf16
    };
    json!({
        "start": { "line": line, "character": character },
        "end": { "line": line, "character": character + 4 },
    })
}

fn hover_result(options: &Options, documents: &Documents, params: &Value) -> Value {
    let uri = params
        .pointer("/textDocument/uri")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let text = documents.text(uri);
    json!({
        "contents": { "kind": "markdown", "value": "**MARK** — a fake hover" },
        "range": mark_range(options, &text),
    })
}

fn range_for(options: &Options, documents: &Documents, params: &Value) -> Value {
    let uri = params
        .pointer("/textDocument/uri")
        .and_then(Value::as_str)
        .unwrap_or_default();
    mark_range(options, &documents.text(uri))
}

fn full_range(options: &Options, documents: &Documents, uri: &str) -> Value {
    let text = documents.text(uri);
    let lines = text.matches('\n').count();
    let last_line_start = text.rfind('\n').map_or(0, |index| index + 1);
    let last_prefix = &text[last_line_start..];
    let character = if options.position_encoding == "utf-8" {
        last_prefix.len()
    } else {
        last_prefix.encode_utf16().count()
    };
    json!({
        "start": { "line": 0, "character": 0 },
        "end": { "line": lines, "character": character },
    })
}

fn completion_result(_options: &Options, _params: &Value) -> Value {
    json!({
        "isIncomplete": false,
        "items": [
            {
                "label": "MARK_completion",
                "kind": 3,
                "detail": "fake completion",
                "insertText": "MARK_completion",
                "textEdit": {
                    "range": {
                        "start": { "line": 0, "character": 0 },
                        "end": { "line": 0, "character": 2 }
                    },
                    "newText": "MARK_completion"
                }
            }
        ]
    })
}

fn diagnostics_notification(options: &Options, documents: &Documents, uri: &str) -> Message {
    let text = documents.text(uri);
    Message::Notification {
        method: "textDocument/publishDiagnostics".to_string(),
        params: json!({
            "uri": uri,
            "version": documents.version(uri),
            "diagnostics": [
                {
                    "range": mark_range(options, &text),
                    "severity": 1,
                    "source": "fake-lsp",
                    "code": "fake-1",
                    "message": "fake diagnostic on MARK",
                }
            ],
        }),
    }
}

fn rename_result(options: &Options, documents: &Documents, params: &Value) -> Value {
    let uri = params
        .pointer("/textDocument/uri")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let mut changes = serde_json::Map::new();
    let range = mark_range(options, &documents.text(&uri));
    changes.insert(
        uri.clone(),
        json!([{ "range": range, "newText": "RENAMED_MARK" }]),
    );
    // Deterministic sibling naming the edit-safety test can create: `<stem>_2.rs`, `<stem>_3.rs`.
    if let Some((stem, extension)) = uri.rsplit_once('.') {
        for index in 0..options.rename_siblings {
            let sibling = format!("{stem}_{}.{}", index + 2, extension);
            changes.insert(
                sibling.clone(),
                json!([{
                    "range": { "start": {"line":0,"character":0}, "end": {"line":0,"character":0} },
                    "newText": "// renamed\n"
                }]),
            );
        }
    }
    json!({ "changes": Value::Object(changes) })
}

fn code_action_result(_options: &Options, params: &Value) -> Value {
    let uri = params
        .pointer("/textDocument/uri")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let mut changes = serde_json::Map::new();
    changes.insert(
        uri,
        json!([{
            "range": { "start": {"line":0,"character":0}, "end": {"line":0,"character":0} },
            "newText": "// fake\n"
        }]),
    );
    json!([{
        "title": "Fake quickfix",
        "kind": "quickfix",
        "isPreferred": true,
        "data": { "requestedRange": params.get("range") },
        "edit": { "changes": Value::Object(changes) }
    }])
}

/// `workspace/symbol`: one symbol per open document, ordered by URI for determinism.
fn workspace_symbol_result(options: &Options, documents: &Documents, params: &Value) -> Value {
    let query = params
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let mut entries: Vec<(String, Value)> = documents
        .by_uri
        .iter()
        .filter(|(_, (text, _))| query.is_empty() || text.contains(&query))
        .map(|(uri, (text, _))| {
            (
                uri.clone(),
                json!({
                    "name": format!("MARK_symbol{}", if query.is_empty() { "" } else { " (filtered)" }),
                    "kind": 12,
                    "containerName": "fake",
                    "location": {
                        "uri": uri,
                        "range": mark_range(options, text),
                    },
                }),
            )
        })
        .collect();
    entries.sort_by(|(left, _), (right, _)| left.cmp(right));
    Value::Array(entries.into_iter().map(|(_, value)| value).collect())
}

/// `textDocument/inlayHint`: one type hint on the first `MARK`.
fn inlay_hint_result(options: &Options, documents: &Documents, params: &Value) -> Value {
    let uri = params
        .pointer("/textDocument/uri")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let text = documents.text(uri);
    let range = mark_range(options, &text);
    let mut hint = json!({
        "position": range["start"],
        "label": [ { "value": "MARK" }, { "value": ": usize" } ],
        "kind": 1,
        "tooltip": "fake inlay hint",
        "paddingLeft": true,
        "paddingRight": false,
    });
    if options.inlay_edits {
        // Accepting the hint replaces the `MARK` text with the hint's own text; the engine must
        // route it through the preview/apply plan, never write it directly.
        hint["textEdits"] = json!([{
            "range": range,
            "newText": "MARK: usize",
        }]);
    }
    json!([hint])
}

/// `textDocument/semanticTokens/full`: one keyword token over the first `MARK`, relative-encoded.
fn semantic_tokens_result(options: &Options, documents: &Documents, params: &Value) -> Value {
    let uri = params
        .pointer("/textDocument/uri")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let text = documents.text(uri);
    let range = mark_range(options, &text);
    let line = range["start"]["line"].as_u64().unwrap_or(0);
    let character = range["start"]["character"].as_u64().unwrap_or(0);
    let length = if options.position_encoding == "utf-8" {
        // "MARK" is four ASCII bytes in both encodings; keep the length explicit.
        4
    } else {
        4
    };
    json!({
        "resultId": "fake-sem-1",
        "data": [
            u32::try_from(line).unwrap_or(0),
            u32::try_from(character).unwrap_or(0),
            length,
            0, // legend tokenTypes[0] = "keyword"
            0,
        ]
    })
}

/// `textDocument/semanticTokens/full/delta`: a one-token splice turning the keyword into a function.
fn semantic_tokens_delta_result(options: &Options, documents: &Documents, params: &Value) -> Value {
    let uri = params
        .pointer("/textDocument/uri")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let text = documents.text(uri);
    let range = mark_range(options, &text);
    let line = range["start"]["line"].as_u64().unwrap_or(0);
    let character = range["start"]["character"].as_u64().unwrap_or(0);
    json!({
        "resultId": "fake-sem-2",
        "edits": [{
            "start": 0,
            "deleteCount": 5,
            "data": [
                u32::try_from(line).unwrap_or(0),
                u32::try_from(character).unwrap_or(0),
                4,
                1, // legend tokenTypes[1] = "function"
                0,
            ],
        }]
    })
}

/// `textDocument/codeLens`: one resolved read-only lens, one lens the client must resolve, and one
/// mutating lens (the engine's command-confirmation matrix).
fn code_lens_result(options: &Options, documents: &Documents, params: &Value) -> Value {
    let uri = params
        .pointer("/textDocument/uri")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let text = documents.text(uri);
    let range = mark_range(options, &text);
    if options.runnable_lens {
        // Real code-lens round: two `rust-analyzer.runSingle` client-side runnables. The first is a
        // safe cargo test plan (a bounded engine job); the second is a shell runnable (the typed
        // refusal). The shape is rust-analyzer 1.99.0's own (see docs/gaps-real-code-lens.md §4).
        return json!([
            {
                "range": range,
                "command": {
                    "title": "▶︎ Run Test",
                    "command": "rust-analyzer.runSingle",
                    "arguments": [{
                        "label": "test MARK",
                        "kind": "cargo",
                        "args": {
                            "cargoArgs": ["test", "--package", "fixture", "--lib"],
                            "executableArgs": ["MARK", "--exact"],
                            "overrideCargo": null,
                            "environment": { "RUSTC_TOOLCHAIN": "/rust/toolchain" }
                        }
                    }]
                }
            },
            {
                "range": range,
                "command": {
                    "title": "▶︎ Run Shell",
                    "command": "rust-analyzer.runSingle",
                    "arguments": [{
                        "label": "shell MARK",
                        "kind": "shell",
                        "args": { "program": "cmd", "args": ["/c", "echo hi"] }
                    }]
                }
            }
        ]);
    }
    if options.debug_lens {
        // Code-lens debug/update round: the real rust-analyzer 1.99.0 lens matrix from the probe
        // (`docs/gaps-code-lens-debug.md`): Run + Debug share one runnable; the Update Tests lens is
        // a `runSingle` runnable carrying `UPDATE_EXPECT=1`; a shell Debug lens is the typed
        // `debug_not_cargo` refusal.
        let runnable = json!({
            "label": "test MARK",
            "kind": "cargo",
            "args": {
                "cargoArgs": ["test", "--package", "fixture", "--lib"],
                "executableArgs": ["MARK", "--exact"],
                "overrideCargo": null,
                "environment": { "RUSTC_TOOLCHAIN": "/rust/toolchain" }
            }
        });
        let mut update_runnable = runnable.clone();
        update_runnable["label"] = json!("test MARK + ↺\u{fe0e} Update Tests (Expect)");
        update_runnable["args"]["environment"] =
            json!({ "RUSTC_TOOLCHAIN": "/rust/toolchain", "UPDATE_EXPECT": "1" });
        return json!([
            {
                "range": range,
                "command": {
                    "title": "▶︎ Run Test",
                    "command": "rust-analyzer.runSingle",
                    "arguments": [runnable.clone()]
                }
            },
            {
                "range": range,
                "command": {
                    "title": "⚙\u{fe0e} Debug",
                    "command": "rust-analyzer.debugSingle",
                    "arguments": [runnable]
                }
            },
            {
                "range": range,
                "command": {
                    "title": "↺\u{fe0e} Update Tests (Expect)",
                    "command": "rust-analyzer.runSingle",
                    "arguments": [update_runnable]
                }
            },
            {
                "range": range,
                "command": {
                    "title": "⚙\u{fe0e} Debug Shell",
                    "command": "rust-analyzer.debugSingle",
                    "arguments": [{
                        "label": "shell MARK",
                        "kind": "shell",
                        "args": { "program": "cmd", "args": ["/c", "echo hi"] }
                    }]
                }
            }
        ]);
    }
    json!([
        {
            "range": range,
            "command": {
                "title": "2 references",
                "command": "fake.showReferences",
                "arguments": [uri]
            }
        },
        { "range": range, "data": { "lens": "resolve-me" } },
        {
            "range": range,
            "command": { "title": "Rename this", "command": "fake.rename", "arguments": [uri] },
            "data": { "lens": "rename" }
        }
    ])
}

/// `codeLens/resolve`: the unresolved lens gains a command; the others echo back.
fn code_lens_resolve_result(options: &Options, params: &Value) -> Value {
    if options.no_code_lens_resolve {
        let mut unchanged = params.clone();
        if unchanged.get("command").is_none() {
            unchanged["command"] = Value::Null;
        }
        return unchanged;
    }
    let mut resolved = params.clone();
    let Some(object) = resolved.as_object_mut() else {
        return resolved;
    };
    if object.get("command").is_none_or(Value::is_null) {
        object.insert(
            "command".to_string(),
            json!({
                "title": "Resolved lens",
                "command": "fake.showReferences",
                "arguments": [params.get("data").cloned().unwrap_or(Value::Null)],
            }),
        );
    }
    resolved
}

/// `textDocument/diagnostic`: one full report, then `unchanged` when the client sends the result id.
fn pull_diagnostics_result(options: &Options, documents: &Documents, params: &Value) -> Value {
    if options.no_pull_diagnostics {
        return json!({ "kind": "full", "resultId": "fake-unused", "items": [] });
    }
    let previous = params
        .get("previousResultId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if previous == "fake-result-1" {
        return json!({ "kind": "unchanged", "resultId": "fake-result-1" });
    }
    let uri = params
        .pointer("/textDocument/uri")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let text = documents.text(uri);
    json!({
        "kind": "full",
        "resultId": "fake-result-1",
        "items": [{
            "range": mark_range(options, &text),
            "severity": 1,
            "source": "fake-lsp",
            "code": "fake-pull-1",
            "message": "fake pulled diagnostic on MARK",
        }]
    })
}

/// `workspace/executeCommand`: a read-only echo, a mutating command that answers a WorkspaceEdit,
/// an unknown command (a typed JSON-RPC error), and `fake.echo` (the observed `workspace/configuration`
/// answer and `workspace/didChangeConfiguration` settings — the real code-lens round's observable).
fn execute_command_result(options: &Options, params: &Value, observed: &Observed) -> Value {
    let command = params
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if options.no_execute_command {
        return json!({ "executed": false });
    }
    // The per-language selection test passes a distinct `--fake-name` per server, so the answer
    // proves which server actually executed the command.
    let server = options.fake_name.clone().unwrap_or_default();
    match command {
        "fake.echo" => json!({
            "server": server,
            "configuration": observed.configuration,
            "didChangeSettings": observed.did_change,
        }),
        "fake.showReferences" => json!({
            "server": server,
            "locations": [],
            "arguments": params.get("arguments").cloned().unwrap_or(Value::Null),
        }),
        "fake.noop" => json!({ "server": server, "ok": true }),
        "fake.rename" => {
            let uri = params
                .get("arguments")
                .and_then(Value::as_array)
                .and_then(|arguments| arguments.first())
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let mut changes = serde_json::Map::new();
            changes.insert(
                uri,
                json!([{
                    "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } },
                    "newText": "// renamed\n"
                }]),
            );
            json!({ "server": server, "changes": Value::Object(changes) })
        }
        _ => json!({ "executed": false, "server": server }),
    }
}
