//! The LSP client: explicit request ids, cancellation, deadlines, diagnostics, position encoding.
//!
//! # The two requirements this layer exists for
//!
//! 1. **Cancellation with an explicit id.** [`LspClient::send_request`] returns the [`RequestId`] it
//!    allocated and a receiver; the caller (the engine's completion coalescer) can
//!    [`LspClient::cancel`] it, which sends `$/cancelRequest` for exactly that id and drops the
//!    pending entry. [`LspClient::request`] does the same on its deadline. A late response for an
//!    unknown id is ignored and counted (`stale_responses`), never matched to a new request.
//! 2. **Position encoding is translated once.** The engine advertises `utf-16` (the editor's
//!    vocabulary); if the server answers `utf-8`, every position crossing the boundary is converted
//!    with `codedon-document`'s `LineIndex` using the open document's text. The UI never sees a
//!    non-UTF-16 position (step-7 §13 item 6 discharged here).
//!
//! # Server-to-client requests are answered here, not executed
//!
//! `workspace/applyEdit` is answered `applied: false` and turned into the same preview/apply plan a
//! user-initiated rename produces, so a server can never write files behind the edit-safety gate.
//! `window/showMessageRequest` is refused (the engine does not own UI). Unknown requests get
//! `MethodNotFound`, which keeps a server from stalling the read loop.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use lsp_types::{Diagnostic, PositionEncodingKind, ServerCapabilities};
use serde_json::{Value, json};
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, ChildStdout};
use tokio::sync::{mpsc, oneshot};

use crate::configuration::Configuration;
use crate::error::LspError;
use crate::jsonrpc::{FramingError, Message, RequestId, ResponseError, read_frame, write_frame};
use crate::transport::ServerProcess;

/// The most diagnostics one `publishDiagnostics` may carry into the event stream (research §4.5).
pub const MAX_DIAGNOSTICS_PER_PUBLISH: usize = 1_000;

/// How long a read-only request may keep retrying LSP `ContentModified` before the error is
/// surfaced (bounded so a server that is genuinely busy cannot stall the UI forever).
pub const CONTENT_MODIFIED_RETRY_BUDGET: Duration = Duration::from_secs(15);
/// The pause between `ContentModified` retries.
pub const CONTENT_MODIFIED_RETRY_DELAY: Duration = Duration::from_millis(100);

/// The **client-side** editor commands this app advertises support for in the LSP `experimental`
/// client capability.
///
/// rust-analyzer decides whether to emit its runnable/reference code lenses and whether to wire
/// its "client command" surfaces from this list: with no list it emits no `Run` lens at all
/// (`Config::client_commands()`), which is why the previous real-server run saw zero lenses. The
/// commands are executed by **this client**, never forwarded to the server: rust-analyzer itself
/// answers `workspace/executeCommand` for `rust-analyzer.runSingle` with `-32601 unknown request`
/// (verified against 1.99.0), because the editor owns the run.
///
/// The list is deliberately the closed set the engine can actually honour:
/// - `rust-analyzer.runSingle`: mapped to a bounded codedon job by the engine (cargo test/run/…);
/// - `rust-analyzer.debugSingle`: mapped to a bounded cargo build followed by a real DAP launch
///   (docs/gaps-code-lens-debug.md);
/// - `rust-analyzer.showReferences` / `rust-analyzer.gotoLocation`: navigational, mapped to in-app
///   navigation by the editor's known client-command set.
pub const CLIENT_COMMAND_IDS: &[&str] = &[
    "rust-analyzer.runSingle",
    "rust-analyzer.debugSingle",
    "rust-analyzer.showReferences",
    "rust-analyzer.gotoLocation",
];

/// The client's position-encoding mode, decided from the server's `initialize` answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientEncoding {
    /// LSP's default and the editor's vocabulary.
    Utf16,
    /// The server answered `utf-8`; positions are translated at the boundary.
    Utf8,
}

impl ClientEncoding {
    /// The wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Utf16 => "utf-16",
            Self::Utf8 => "utf-8",
        }
    }
}

/// One normalized `publishDiagnostics` batch, ready for the event bus.
#[derive(Debug, Clone, PartialEq)]
pub struct DiagnosticsEvent {
    /// The document URI as the server reported it.
    pub uri: String,
    /// The document version the diagnostics were computed for, when the server sent one.
    pub version: Option<i64>,
    /// The diagnostics, with UTF-16 ranges.
    pub diagnostics: Vec<Diagnostic>,
    /// True when the batch was truncated to [`MAX_DIAGNOSTICS_PER_PUBLISH`].
    pub truncated: bool,
}

/// What `initialize` produced.
#[derive(Debug, Clone)]
pub struct InitializeOutcome {
    /// The server's capabilities.
    pub capabilities: ServerCapabilities,
    /// The negotiated position encoding.
    pub encoding: ClientEncoding,
}

/// A document the client has told the server about (needed for encoding conversion).
#[derive(Debug, Clone)]
pub struct OpenDocument {
    /// The full text last sent (or received) for this document.
    pub text: String,
    /// The version sent with it.
    pub version: i64,
}

#[derive(Debug, Default)]
struct ClientState {
    capabilities: Option<ServerCapabilities>,
    encoding: Option<ClientEncoding>,
    documents: HashMap<String, OpenDocument>,
    initialized: bool,
    /// Dynamic `client/registerCapability` registrations we must honour, keyed by the server's
    /// registration id. rust-analyzer registers `workspace/executeCommand` **dynamically** (it has
    /// no static `executeCommandProvider` in its `initialize` answer), so without this table its
    /// executable commands stay invisible.
    dynamic_registrations: BTreeMap<String, DynamicRegistration>,
}

/// One dynamic registration's useful payload.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct DynamicRegistration {
    /// The registered LSP method.
    method: String,
    /// `registerOptions.commands`, for a `workspace/executeCommand` registration.
    commands: Vec<String>,
}

/// Client-side counters (surfaced by the status route and asserted by the fake tests).
#[derive(Debug, Default)]
pub struct ClientStats {
    /// Responses that arrived for a request we no longer knew (cancelled/timed out).
    pub stale_responses: AtomicU64,
    /// `$/cancelRequest` notifications sent.
    pub cancels_sent: AtomicU64,
    /// Requests sent.
    pub requests_sent: AtomicU64,
    /// Responses received.
    pub responses_received: AtomicU64,
}

impl ClientStats {
    /// A snapshot `(stale, cancels, requests, responses)`.
    #[must_use]
    pub fn snapshot(&self) -> (u64, u64, u64, u64) {
        (
            self.stale_responses.load(Ordering::Relaxed),
            self.cancels_sent.load(Ordering::Relaxed),
            self.requests_sent.load(Ordering::Relaxed),
            self.responses_received.load(Ordering::Relaxed),
        )
    }
}

type PendingMap = Arc<Mutex<HashMap<RequestId, oneshot::Sender<Result<Value, ResponseError>>>>>;

/// A cloneable handle to one running language server.
#[derive(Debug, Clone)]
pub struct LspClient {
    tx: mpsc::UnboundedSender<Message>,
    pending: PendingMap,
    next_id: Arc<AtomicU64>,
    state: Arc<Mutex<ClientState>>,
    process: Arc<ServerProcess>,
    diagnostics: Arc<Mutex<Option<mpsc::UnboundedSender<DiagnosticsEvent>>>>,
    stats: Arc<ClientStats>,
    writer_closed: Arc<AtomicU64>,
    /// The server's `workspace/configuration` settings, ready before `initialize` so the very first
    /// server request is answered with the real settings.
    configuration: Arc<Mutex<Configuration>>,
}

impl LspClient {
    /// Start the client tasks over a spawned server.
    pub fn start(
        process: Arc<ServerProcess>,
        stdin: ChildStdin,
        stdout: BufReader<ChildStdout>,
    ) -> Self {
        let (tx, rx) = mpsc::unbounded_channel::<Message>();
        let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
        let state = Arc::new(Mutex::new(ClientState::default()));
        let diagnostics = Arc::new(Mutex::new(None));
        let stats = Arc::new(ClientStats::default());
        let writer_closed = Arc::new(AtomicU64::new(0));
        let configuration = Arc::new(Mutex::new(Configuration::default()));

        tokio::spawn(writer_task(stdin, rx, Arc::clone(&writer_closed)));
        tokio::spawn(reader_task(
            stdout,
            Arc::clone(&pending),
            Arc::clone(&state),
            Arc::clone(&diagnostics),
            Arc::clone(&stats),
            Arc::clone(&process),
            Arc::clone(&writer_closed),
            Arc::clone(&configuration),
            tx.clone(),
        ));
        Self {
            tx,
            pending,
            next_id: Arc::new(AtomicU64::new(1)),
            state,
            process,
            diagnostics,
            stats,
            writer_closed,
            configuration,
        }
    }

    /// The process handle (pid, stderr tail, kill).
    #[must_use]
    pub fn process(&self) -> &Arc<ServerProcess> {
        &self.process
    }

    /// Install the diagnostics sink (`lsp.diagnostics` publisher).
    pub fn set_diagnostics_sink(&self, sink: mpsc::UnboundedSender<DiagnosticsEvent>) {
        *self
            .diagnostics
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(sink);
    }

    /// The counters.
    #[must_use]
    pub fn stats(&self) -> &Arc<ClientStats> {
        &self.stats
    }

    /// Replace the settings answered to `workspace/configuration`.
    ///
    /// Called before `initialize` (so the first server request sees them) and on every
    /// configuration change (before [`LspClient::did_change_configuration`]).
    pub fn set_configuration(&self, configuration: Configuration) {
        *self
            .configuration
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = configuration;
    }

    /// The settings answered to `workspace/configuration`.
    #[must_use]
    pub fn configuration(&self) -> Configuration {
        self.configuration
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Tell the server its configuration changed (`workspace/didChangeConfiguration`).
    ///
    /// The notification is what makes rust-analyzer re-fetch `workspace/configuration`: it does not
    /// request the configuration during the handshake, so without this push it would run with its
    /// own defaults until the process restarts.
    pub fn did_change_configuration(&self) {
        let params = self
            .configuration
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .did_change_params();
        self.notify("workspace/didChangeConfiguration", params);
    }

    /// The client-side editor commands this build advertises and can execute itself.
    #[must_use]
    pub fn client_command_ids(&self) -> &'static [&'static str] {
        CLIENT_COMMAND_IDS
    }

    /// True when `id` is one of the client-side commands this build honours.
    #[must_use]
    pub fn supports_client_command(&self, id: &str) -> bool {
        CLIENT_COMMAND_IDS.contains(&id)
    }

    /// Allocate the next request id (monotonic, never reused).
    #[must_use]
    pub fn next_request_id(&self) -> RequestId {
        RequestId::Number(self.next_id.fetch_add(1, Ordering::Relaxed) as i64)
    }

    /// Send a request with an explicit id and return the receiver.
    ///
    /// Dropping the receiver is safe (the pending entry is removed on cancel); calling
    /// [`LspClient::cancel`] with the returned id sends `$/cancelRequest`.
    pub fn send_request(
        &self,
        method: &str,
        params: Value,
    ) -> (RequestId, oneshot::Receiver<Result<Value, ResponseError>>) {
        let id = self.next_request_id();
        let (response_tx, response_rx) = oneshot::channel();
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id.clone(), response_tx);
        self.stats.requests_sent.fetch_add(1, Ordering::Relaxed);
        let _ = self.tx.send(Message::Request {
            id: id.clone(),
            method: method.to_string(),
            params,
        });
        (id, response_rx)
    }

    /// Send a notification (ordered with the writer queue; `didOpen` always precedes `didChange`).
    pub fn notify(&self, method: &str, params: Value) {
        let _ = self.tx.send(Message::Notification {
            method: method.to_string(),
            params,
        });
    }

    /// Send `$/cancelRequest` for one id and forget the pending entry (best effort, once).
    pub fn cancel(&self, id: &RequestId) {
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(id);
        self.stats.cancels_sent.fetch_add(1, Ordering::Relaxed);
        let _ = self.tx.send(Message::Notification {
            method: "$/cancelRequest".to_string(),
            params: json!({ "id": id }),
        });
    }

    /// True when the server closed the transport.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.process.is_closed() || self.writer_closed.load(Ordering::Relaxed) != 0
    }

    /// Send one request, waiting at most `deadline`; on timeout the request is cancelled and
    /// [`LspError::Timeout`] is returned. The caller's own cancellation calls [`LspClient::cancel`].
    pub async fn request(
        &self,
        method: &str,
        params: Value,
        deadline: Duration,
    ) -> Result<Value, LspError> {
        if self.is_closed() {
            return Err(LspError::ServerExited {
                code: None,
                stderr_tail: self.process.stderr_tail(),
            });
        }
        let started = Instant::now();
        let (id, receiver) = self.send_request(method, params);
        match tokio::time::timeout(deadline, receiver).await {
            Ok(Ok(Ok(result))) => Ok(result),
            Ok(Ok(Err(error))) => Err(LspError::Rpc {
                method: method.to_string(),
                error,
            }),
            Ok(Err(_)) => Err(LspError::ServerExited {
                code: None,
                stderr_tail: self.process.stderr_tail(),
            }),
            Err(_) => {
                self.cancel(&id);
                Err(LspError::Timeout {
                    method: method.to_string(),
                    elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                })
            }
        }
    }

    /// Send a request whose params/result carry document positions.
    ///
    /// On a `utf-16` server this is exactly [`LspClient::request`]. On a `utf-8` server the
    /// request's positions are converted to byte columns before sending and the response's
    /// positions are converted back to UTF-16 afterwards — the one place the translation happens,
    /// so no caller has to remember (step-7 §13 item 6).
    pub async fn request_document(
        &self,
        method: &str,
        mut params: Value,
        uri: &str,
        deadline: Duration,
    ) -> Result<Value, LspError> {
        if self.encoding() == Some(ClientEncoding::Utf8) {
            translate_json_positions(&mut params, &mut |line, character| {
                self.position_to_server(uri, line, character)
            });
        }
        let mut result = self.request(method, params, deadline).await?;
        if self.encoding() == Some(ClientEncoding::Utf8) {
            translate_json_positions(&mut result, &mut |line, character| {
                self.position_from_server(uri, line, character)
            });
        }
        Ok(result)
    }

    /// [`LspClient::request`], retrying LSP `ContentModified` (`-32801`) for a bounded window.
    ///
    /// The protocol defines `ContentModified` as retryable ("…the request should be retried"), and
    /// rust-analyzer 1.99 uses it for **every** request while its project model loads: without a
    /// retry the first hover/completion/symbol request after opening a Rust file is a server error
    /// instead of a result. Read-only document surfaces should use this method; the semantic-token
    /// delta path deliberately does not, because there a stale `resultId` is also `ContentModified`
    /// and the engine wants to fall back to `full` immediately rather than wait.
    pub async fn request_retrying(
        &self,
        method: &str,
        params: Value,
        deadline: Duration,
    ) -> Result<Value, LspError> {
        let started = Instant::now();
        let budget = deadline.min(CONTENT_MODIFIED_RETRY_BUDGET);
        loop {
            match self.request(method, params.clone(), deadline).await {
                Err(error) if error.is_content_modified() && started.elapsed() < budget => {
                    tokio::time::sleep(CONTENT_MODIFIED_RETRY_DELAY).await;
                }
                other => return other,
            }
        }
    }

    /// [`LspClient::request_document`], with the same `ContentModified` retry rule.
    pub async fn request_document_retrying(
        &self,
        method: &str,
        params: Value,
        uri: &str,
        deadline: Duration,
    ) -> Result<Value, LspError> {
        let started = Instant::now();
        let budget = deadline.min(CONTENT_MODIFIED_RETRY_BUDGET);
        loop {
            match self
                .request_document(method, params.clone(), uri, deadline)
                .await
            {
                Err(error) if error.is_content_modified() && started.elapsed() < budget => {
                    tokio::time::sleep(CONTENT_MODIFIED_RETRY_DELAY).await;
                }
                other => return other,
            }
        }
    }

    /// The negotiated encoding, once initialized.
    #[must_use]
    pub fn encoding(&self) -> Option<ClientEncoding> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .encoding
    }

    /// The server's capabilities, once initialized.
    #[must_use]
    pub fn capabilities(&self) -> Option<ServerCapabilities> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .capabilities
            .clone()
    }

    /// True when the server advertises `textDocument/semanticTokens` with a legend.
    #[must_use]
    pub fn supports_semantic_tokens(&self) -> bool {
        self.semantic_tokens_legend().is_some()
    }

    /// The server's semantic-token legend, when it advertises the capability.
    #[must_use]
    pub fn semantic_tokens_legend(&self) -> Option<lsp_types::SemanticTokensLegend> {
        let capabilities = self.capabilities()?;
        match capabilities.semantic_tokens_provider? {
            lsp_types::SemanticTokensServerCapabilities::SemanticTokensOptions(options) => {
                Some(options.legend)
            }
            lsp_types::SemanticTokensServerCapabilities::SemanticTokensRegistrationOptions(
                options,
            ) => Some(options.semantic_tokens_options.legend),
        }
    }

    /// The server's semantic-token options, when it advertises the capability.
    fn semantic_tokens_options(&self) -> Option<lsp_types::SemanticTokensOptions> {
        let capabilities = self.capabilities()?;
        match capabilities.semantic_tokens_provider? {
            lsp_types::SemanticTokensServerCapabilities::SemanticTokensOptions(options) => {
                Some(options)
            }
            lsp_types::SemanticTokensServerCapabilities::SemanticTokensRegistrationOptions(
                options,
            ) => Some(options.semantic_tokens_options),
        }
    }

    /// True when the server advertises `textDocument/semanticTokens/full` (possibly with deltas).
    #[must_use]
    pub fn supports_semantic_tokens_full(&self) -> bool {
        self.semantic_tokens_options()
            .and_then(|options| options.full)
            .is_some_and(|full| match full {
                lsp_types::SemanticTokensFullOptions::Bool(supported) => supported,
                lsp_types::SemanticTokensFullOptions::Delta { delta } => delta.unwrap_or(true),
            })
    }

    /// True when the server advertises `textDocument/semanticTokens/full/delta`.
    #[must_use]
    pub fn supports_semantic_token_delta(&self) -> bool {
        self.semantic_tokens_options()
            .and_then(|options| options.full)
            .is_some_and(|full| match full {
                lsp_types::SemanticTokensFullOptions::Bool(_) => false,
                lsp_types::SemanticTokensFullOptions::Delta { delta } => delta.unwrap_or(true),
            })
    }

    /// True when the server advertises `textDocument/semanticTokens/range`.
    #[must_use]
    pub fn supports_semantic_token_range(&self) -> bool {
        self.semantic_tokens_options()
            .and_then(|options| options.range)
            .unwrap_or(false)
    }

    /// The server's `signatureHelpProvider.triggerCharacters`, when it advertised any.
    ///
    /// The UI triggers on these characters in addition to its own `(`, `,` and the explicit
    /// `Ctrl+Shift+Space`: a server that declares unusual triggers (C++ `<`, a language's `;`) is
    /// obeyed rather than guessed around.
    #[must_use]
    pub fn signature_help_trigger_characters(&self) -> Option<Vec<String>> {
        self.capabilities()
            .and_then(|capabilities| capabilities.signature_help_provider)
            .and_then(|provider| provider.trigger_characters)
            .filter(|characters| !characters.is_empty())
    }

    /// True when the server advertises `textDocument/inlayHint`.
    #[must_use]
    pub fn supports_inlay_hints(&self) -> bool {
        self.capabilities()
            .is_some_and(|capabilities| capabilities.inlay_hint_provider.is_some())
    }

    /// True when the server advertises `workspace/symbol`.
    #[must_use]
    pub fn supports_workspace_symbols(&self) -> bool {
        self.capabilities()
            .is_some_and(|capabilities| capabilities.workspace_symbol_provider.is_some())
    }

    /// True when the server advertises `textDocument/codeLens`.
    #[must_use]
    pub fn supports_code_lens(&self) -> bool {
        self.capabilities()
            .is_some_and(|capabilities| capabilities.code_lens_provider.is_some())
    }

    /// True when the server's code-lens provider resolves lens commands (`codeLens/resolve`).
    #[must_use]
    pub fn supports_code_lens_resolve(&self) -> bool {
        self.capabilities().is_some_and(|capabilities| {
            capabilities
                .code_lens_provider
                .and_then(|provider| provider.resolve_provider)
                .unwrap_or(false)
        })
    }

    /// True when the server advertises pull diagnostics (`textDocument/diagnostic`).
    #[must_use]
    pub fn supports_pull_diagnostics(&self) -> bool {
        self.capabilities()
            .is_some_and(|capabilities| capabilities.diagnostic_provider.is_some())
    }

    /// The command ids the server advertises for `workspace/executeCommand`.
    ///
    /// This is the union of the static `executeCommandProvider` from `initialize` and every
    /// `client/registerCapability` registration the server sent since (rust-analyzer registers its
    /// command provider dynamically, so its static provider is `None`). The engine executes only
    /// these ids; a code lens with any other command id is shown read-only, never as a control that
    /// cannot work. The orders are stable (static first, then registrations by their ids).
    #[must_use]
    pub fn execute_command_ids(&self) -> Option<Vec<String>> {
        merged_execute_command_ids(
            self.capabilities().as_ref(),
            &self.state.lock().unwrap_or_else(PoisonError::into_inner),
        )
    }

    /// True once `initialize` succeeded.
    #[must_use]
    pub fn is_initialized(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .initialized
    }

    /// The text the client believes a document has (the encoding-conversion input).
    #[must_use]
    pub fn document_text(&self, uri: &str) -> Option<String> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .documents
            .get(&normalize_uri(uri))
            .map(|document| document.text.clone())
    }

    /// Perform the `initialize`/`initialized` handshake.
    ///
    /// The client advertises `utf-16` and the capability set above. The B8.5 follow-up advertises
    /// the optional semantic-token, inlay-hint, workspace-symbol and code-lens capabilities; the
    /// editor chooses whether to paint them (the capability being advertised is not a promise that
    /// every surface is always on).
    pub async fn initialize(
        &self,
        workspace_root: Option<&std::path::Path>,
        initialization_options: Option<Value>,
        deadline: Duration,
    ) -> Result<InitializeOutcome, LspError> {
        let root_uri = workspace_root.map(path_to_file_uri);
        let params = json!({
            "processId": std::process::id(),
            "clientInfo": { "name": "codedon", "version": env!("CARGO_PKG_VERSION") },
            "locale": "en",
            "rootUri": root_uri,
            "workspaceFolders": root_uri.map(|uri| json!([{ "uri": uri, "name": "workspace" }])),
            "capabilities": client_capabilities(),
            "initializationOptions": initialization_options,
        });
        let result = self.request("initialize", params, deadline).await?;
        let capabilities_value =
            result
                .get("capabilities")
                .cloned()
                .ok_or_else(|| LspError::InvalidInitialize {
                    reason: "the initialize result has no capabilities".to_string(),
                })?;
        let capabilities: ServerCapabilities =
            serde_json::from_value(capabilities_value).map_err(|error| {
                LspError::InvalidInitialize {
                    reason: format!("capabilities: {error}"),
                }
            })?;
        let encoding = match result
            .get("capabilities")
            .and_then(|capabilities| capabilities.get("positionEncoding"))
            .and_then(Value::as_str)
        {
            None | Some("utf-16") => ClientEncoding::Utf16,
            Some("utf-8") => ClientEncoding::Utf8,
            Some(other) => {
                return Err(LspError::PositionEncoding {
                    encoding: other.to_string(),
                });
            }
        };
        {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.capabilities = Some(capabilities.clone());
            state.encoding = Some(encoding);
            state.initialized = true;
        }
        self.notify("initialized", json!({}));
        Ok(InitializeOutcome {
            capabilities,
            encoding,
        })
    }

    /// Graceful shutdown (`shutdown` → `exit`), then tree-kill as the net.
    pub async fn shutdown(&self) {
        if self.is_initialized() && !self.is_closed() {
            let _ = self
                .request("shutdown", Value::Null, Duration::from_secs(2))
                .await;
            self.notify("exit", Value::Null);
        }
        self.process.kill_tree().await;
    }

    // ── document synchronisation ───────────────────────────────────────────────────────────

    /// `textDocument/didOpen`.
    pub fn did_open(&self, uri: &str, language_id: &str, version: i64, text: &str) {
        let uri = normalize_uri(uri);
        {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.documents.insert(
                uri.clone(),
                OpenDocument {
                    text: text.to_string(),
                    version,
                },
            );
        }
        self.notify(
            "textDocument/didOpen",
            json!({
                "textDocument": {
                    "uri": uri,
                    "languageId": language_id,
                    "version": version,
                    "text": text,
                }
            }),
        );
    }

    /// `textDocument/didChange` with a **full-document** replacement.
    ///
    /// The engine coalesces keystrokes (16 ms / one in flight) before calling this; the wire stays
    /// simple by sending the whole document, which is also what makes version staleness exact.
    pub fn did_change_full(&self, uri: &str, version: i64, text: &str) {
        let uri = normalize_uri(uri);
        {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.documents.insert(
                uri.clone(),
                OpenDocument {
                    text: text.to_string(),
                    version,
                },
            );
        }
        self.notify(
            "textDocument/didChange",
            json!({
                "textDocument": { "uri": uri, "version": version },
                "contentChanges": [ { "text": text } ],
            }),
        );
    }

    /// `textDocument/didSave`.
    pub fn did_save(&self, uri: &str, text: Option<&str>) {
        let mut params = json!({ "textDocument": { "uri": normalize_uri(uri) } });
        if let Some(text) = text {
            params["text"] = json!(text);
        }
        self.notify("textDocument/didSave", params);
    }

    /// `textDocument/didClose`.
    pub fn did_close(&self, uri: &str) {
        let uri = normalize_uri(uri);
        {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.documents.remove(&uri);
        }
        self.notify(
            "textDocument/didClose",
            json!({ "textDocument": { "uri": uri } }),
        );
    }

    // ── position encoding ─────────────────────────────────────────────────────────────────

    /// Convert a UTF-16 position into the server's encoding for one document.
    pub fn position_to_server(&self, uri: &str, line: u64, character: u64) -> (u64, u64) {
        let encoding = self.encoding().unwrap_or(ClientEncoding::Utf16);
        if encoding == ClientEncoding::Utf16 {
            return (line, character);
        }
        let Some(text) = self.document_text(uri) else {
            return (line, character);
        };
        let (Ok(line32), Ok(character32)) = (u32::try_from(line), u32::try_from(character)) else {
            return (line, character);
        };
        let index = codedon_document::LineIndex::new(&text);
        let position = codedon_document::Position::new(line32, character32);
        match index.position_to_byte(&text, position) {
            Ok(byte) => match index.line_start_byte(line32) {
                Some(line_start) => (
                    u64::from(line32),
                    u64::from(byte.0.saturating_sub(line_start)),
                ),
                None => (line, character),
            },
            Err(_) => (line, character),
        }
    }

    /// Convert a server-encoded position back to a UTF-16 position for one document.
    pub fn position_from_server(&self, uri: &str, line: u64, character: u64) -> (u64, u64) {
        let encoding = self.encoding().unwrap_or(ClientEncoding::Utf16);
        if encoding == ClientEncoding::Utf16 {
            return (line, character);
        }
        let Some(text) = self.document_text(uri) else {
            return (line, character);
        };
        let (Ok(line32), Ok(character32)) = (u32::try_from(line), u32::try_from(character)) else {
            return (line, character);
        };
        let index = codedon_document::LineIndex::new(&text);
        match index.line_start_byte(line32) {
            Some(line_start) => {
                let byte = codedon_document::ByteOffset(line_start.saturating_add(character32));
                match index.byte_to_position(&text, byte) {
                    Ok(position) => (u64::from(position.line), u64::from(position.utf16_col)),
                    Err(_) => (line, character),
                }
            }
            None => (line, character),
        }
    }
}

/// The capability set the client advertises (stable; a change is a reviewed diff).
///
/// Phase B8.5 follow-up reverses the original "Lezer owns colour / the index owns go-to-symbol"
/// omissions: the editor can now *optionally* overlay the server's semantic tokens, inlay hints,
/// workspace symbols and code lenses, so the client advertises them. The Lezer grammar remains the
/// base colouring; a semantic-token overlay is additive and can be switched off by the editor.
#[must_use]
pub fn client_capabilities() -> Value {
    json!({
        "general": {
            "positionEncodings": ["utf-16"],
            "markdown": { "parser": "codedon" },
        },
        "textDocument": {
            "synchronization": { "dynamicRegistration": false, "willSave": false, "didSave": true },
            "hover": { "contentFormat": ["markdown", "plaintext"] },
            "completion": {
                "completionItem": {
                    "snippetSupport": false,
                    "insertReplaceSupport": true,
                    "documentationFormat": ["markdown", "plaintext"],
                    "resolveSupport": { "properties": ["documentation", "detail", "additionalTextEdits"] },
                    "labelDetailsSupport": true,
                },
                "contextSupport": true,
            },
            "signatureHelp": { "signatureInformation": { "documentationFormat": ["markdown", "plaintext"] } },
            "definition": { "linkSupport": true },
            "references": {},
            "documentSymbol": { "hierarchicalDocumentSymbolSupport": true },
            "rename": { "prepareSupport": true },
            "codeAction": {
                "codeActionLiteralSupport": {
                    "codeActionKind": { "valueSet": [
                        "quickfix", "refactor", "refactor.extract", "refactor.inline",
                        "refactor.rewrite", "source", "source.organizeImports"
                    ] }
                },
                "isPreferredSupport": true,
                "resolveSupport": { "properties": ["edit"] },
            },
            "formatting": {},
            // B8.5 follow-up: the optional overlays. Schema-revision-26 polish: the client
            // advertises `full.delta` and `range`, so a server that supports either can answer an
            // incremental refresh (the engine still falls back to `full` for both).
            //
            // `tokenTypes` and `tokenModifiers` are **required** by the LSP 3.17 client-capability
            // shape (`SemanticTokensClientCapabilities`); a strict server refuses `initialize` when
            // they are missing. rust-analyzer 1.99 does exactly that ("Failed to deserialize
            // InitializeParams: missing field `tokenTypes`"), which the fake server could not reveal
            // because it accepts any client payload. The lists are the standard LSP vocabulary; the
            // engine's 16-class colour map is the subset it paints.
            "semanticTokens": {
                "requests": { "range": true, "full": { "delta": true } },
                "tokenTypes": [
                    "namespace", "type", "class", "enum", "interface", "struct",
                    "typeParameter", "parameter", "variable", "property", "enumMember", "event",
                    "function", "method", "macro", "keyword", "modifier", "comment", "string",
                    "number", "regexp", "operator", "decorator"
                ],
                "tokenModifiers": [
                    "declaration", "definition", "readonly", "static", "deprecated", "abstract",
                    "async", "modification", "documentation", "defaultLibrary"
                ],
                "formats": ["relative"],
                "multilineTokenSupport": false,
                "overlappingTokenSupport": false,
            },
            "inlayHint": { "dynamicRegistration": false },
            "codeLens": { "dynamicRegistration": false },
            // Schema revision 23: pull diagnostics. A server that advertises
            // `diagnosticProvider` is pulled; a push-only server keeps `publishDiagnostics`.
            "diagnostic": { "dynamicRegistration": false, "relatedDocumentSupport": false },
            "publishDiagnostics": {
                "versionSupport": true,
                "relatedInformation": true,
                "tagSupport": { "valueSet": [1, 2] },
            },
        },
        "workspace": {
            "symbol": {},
            "configuration": true,
            "workspaceFolders": true,
            "didChangeConfiguration": { "dynamicRegistration": false },
            "applyEdit": true,
            "workspaceEdit": { "documentChanges": true, "resourceOperations": ["create", "rename", "delete"] },
        },
        // rust-analyzer reads the client-side command list from this experimental capability and
        // gates its runnable/reference code lenses on it. The list is the closed set the engine can
        // honour (see [`CLIENT_COMMAND_IDS`]); other servers ignore an unknown experimental field.
        "experimental": {
            "commands": { "commands": CLIENT_COMMAND_IDS },
        },
        "window": { "workDoneProgress": true, "showMessage": {} },
    })
}

async fn writer_task(
    mut stdin: ChildStdin,
    mut rx: mpsc::UnboundedReceiver<Message>,
    closed: Arc<AtomicU64>,
) {
    while let Some(message) = rx.recv().await {
        let body = match message.to_body() {
            Ok(body) => body,
            Err(error) => {
                tracing::warn!(error = %error, "lsp.encode_failed");
                continue;
            }
        };
        if let Err(error) = write_frame(&mut stdin, &body).await {
            tracing::warn!(error = %error, "lsp.write_failed");
            closed.store(1, Ordering::SeqCst);
            let _ = stdin.shutdown().await;
            return;
        }
    }
    let _ = stdin.shutdown().await;
}

#[allow(clippy::too_many_arguments)]
async fn reader_task(
    mut stdout: BufReader<ChildStdout>,
    pending: PendingMap,
    state: Arc<Mutex<ClientState>>,
    diagnostics: Arc<Mutex<Option<mpsc::UnboundedSender<DiagnosticsEvent>>>>,
    stats: Arc<ClientStats>,
    process: Arc<ServerProcess>,
    writer_closed: Arc<AtomicU64>,
    configuration: Arc<Mutex<Configuration>>,
    outbound: mpsc::UnboundedSender<Message>,
) {
    loop {
        let frame = match read_frame(&mut stdout).await {
            Ok(Some(frame)) => frame,
            Ok(None) => break,
            Err(error) => {
                tracing::warn!(error = %error, code = error.code(), "lsp.frame_failed");
                // A framing failure is fatal: the server is killed and every pending request fails.
                process.kill_tree().await;
                fail_pending(&pending, -32000, "language server protocol failure");
                return;
            }
        };
        let message = match Message::parse(&frame) {
            Ok(message) => message,
            Err(error) => {
                tracing::warn!(error = %error, "lsp.json_failed");
                process.kill_tree().await;
                fail_pending(&pending, -32000, "language server sent invalid JSON");
                return;
            }
        };
        match message {
            Message::Response { id, result } => {
                stats.responses_received.fetch_add(1, Ordering::Relaxed);
                let sender = pending
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&id);
                match sender {
                    Some(sender) => {
                        let _ = sender.send(Ok(result));
                    }
                    None => {
                        stats.stale_responses.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
            Message::Error { id, error } => {
                stats.responses_received.fetch_add(1, Ordering::Relaxed);
                let sender = pending
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&id);
                match sender {
                    Some(sender) => {
                        let _ = sender.send(Err(error));
                    }
                    None => {
                        stats.stale_responses.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
            Message::Request { id, method, params } => {
                let response =
                    server_request_response(&id, &method, &params, &state, &configuration);
                let _ = outbound.send(response);
                tracing::debug!(method, id = %id, "lsp.server_request");
            }
            Message::Notification { method, params } => {
                if method == "textDocument/publishDiagnostics" {
                    if let Some(event) = diagnostics_event(&state, &params) {
                        let sink = diagnostics
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .clone();
                        if let Some(sink) = sink {
                            let _ = sink.send(event);
                        }
                    }
                } else if method == "window/showMessage" {
                    let message = params
                        .get("message")
                        .and_then(|value| value.as_str())
                        .unwrap_or_default();
                    tracing::info!(message, "lsp.show_message");
                }
            }
        }
    }
    process.mark_closed();
    writer_closed.store(1, Ordering::SeqCst);
    fail_pending(&pending, -32000, "language server exited");
}

fn fail_pending(pending: &PendingMap, code: i64, message: &str) {
    let mut map = pending.lock().unwrap_or_else(PoisonError::into_inner);
    for (_, sender) in map.drain() {
        let _ = sender.send(Err(ResponseError {
            code,
            message: message.to_string(),
            data: None,
        }));
    }
}

/// Answer a server→client request.
///
/// `workspace/applyEdit` is deliberately never applied here: it is answered `applied: false` and
/// the server's edit is refused, so there is exactly one write path (the preview/apply plan,
/// `crate::edit`). `workspace/configuration` is answered from the client's configured settings (a
/// section with no configured value is `null`, which is legal). `client/registerCapability` is
/// recorded — rust-analyzer registers its `workspace/executeCommand` provider dynamically, so a
/// client that only says `null` can never make its lens commands executable. Every branch answers —
/// an unanswered request stalls a server — and an unknown method gets `MethodNotFound`.
fn server_request_response(
    id: &RequestId,
    method: &str,
    params: &Value,
    state: &Arc<Mutex<ClientState>>,
    configuration: &Arc<Mutex<Configuration>>,
) -> Message {
    match method {
        "workspace/applyEdit" => Message::response(
            id,
            json!({
                "applied": false,
                "failureReason": "codedon applies server edits through its preview/apply plan",
            }),
        ),
        "window/workDoneProgress/create" => Message::response(id, Value::Null),
        "client/registerCapability" => {
            let registrations = params
                .get("registrations")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let mut recorded = state.lock().unwrap_or_else(PoisonError::into_inner);
            for registration in registrations {
                let Some(registration_id) = registration.get("id").and_then(Value::as_str) else {
                    continue;
                };
                let method = registration
                    .get("method")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let commands = registration
                    .pointer("/registerOptions/commands")
                    .and_then(Value::as_array)
                    .map(|commands| {
                        commands
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                recorded.dynamic_registrations.insert(
                    registration_id.to_string(),
                    DynamicRegistration { method, commands },
                );
            }
            drop(recorded);
            Message::response(id, Value::Null)
        }
        "client/unregisterCapability" => {
            let registrations = params
                .get("unregisterations")
                .or_else(|| params.get("unregistrations"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let mut recorded = state.lock().unwrap_or_else(PoisonError::into_inner);
            for registration in registrations {
                if let Some(registration_id) = registration.get("id").and_then(Value::as_str) {
                    recorded.dynamic_registrations.remove(registration_id);
                }
            }
            drop(recorded);
            Message::response(id, Value::Null)
        }
        "workspace/configuration" => {
            let configuration = configuration
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .answer(params);
            Message::response(id, configuration)
        }
        "window/showMessageRequest" => {
            // The engine does not own UI: the UI renders `window/showMessage`, not a request.
            Message::response(id, Value::Null)
        }
        other => Message::error_response(
            id,
            -32601,
            format!("codedon does not implement the server request `{other}`"),
        ),
    }
}

/// The union of the static `executeCommandProvider` and the dynamic `workspace/executeCommand`
/// registrations (`None` when the server advertises no command execution at all).
fn merged_execute_command_ids(
    capabilities: Option<&ServerCapabilities>,
    state: &ClientState,
) -> Option<Vec<String>> {
    let static_provider = capabilities.and_then(|capabilities| {
        capabilities
            .execute_command_provider
            .as_ref()
            .map(|provider| provider.commands.clone())
    });
    let mut advertised = static_provider.is_some();
    let mut commands = static_provider.unwrap_or_default();
    for registration in state.dynamic_registrations.values() {
        if registration.method != "workspace/executeCommand" {
            continue;
        }
        advertised = true;
        for command in &registration.commands {
            if !commands.contains(command) {
                commands.push(command.clone());
            }
        }
    }
    advertised.then_some(commands)
}

/// The conversion of a `publishDiagnostics` notification into a bounded event.
fn diagnostics_event(state: &Arc<Mutex<ClientState>>, params: &Value) -> Option<DiagnosticsEvent> {
    let uri = params.get("uri")?.as_str()?.to_string();
    let version = params.get("version").and_then(Value::as_i64);
    let raw = params.get("diagnostics")?.as_array()?;
    let truncated = raw.len() > MAX_DIAGNOSTICS_PER_PUBLISH;
    let documents = state
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .documents
        .clone();
    let encoding = state
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .encoding
        .unwrap_or(ClientEncoding::Utf16);
    let text = documents
        .get(&normalize_uri(&uri))
        .map(|doc| doc.text.clone());
    let mut diagnostics = Vec::with_capacity(raw.len().min(MAX_DIAGNOSTICS_PER_PUBLISH));
    for raw in raw.iter().take(MAX_DIAGNOSTICS_PER_PUBLISH) {
        let Ok(mut diagnostic) = serde_json::from_value::<Diagnostic>(raw.clone()) else {
            continue;
        };
        if encoding == ClientEncoding::Utf8
            && let Some(text) = &text
        {
            translate_range_utf8_to_utf16(text, &mut diagnostic.range);
        }
        diagnostics.push(diagnostic);
    }
    Some(DiagnosticsEvent {
        uri,
        version,
        diagnostics,
        truncated,
    })
}

fn translate_range_utf8_to_utf16(text: &str, range: &mut lsp_types::Range) {
    let index = codedon_document::LineIndex::new(text);
    for position in [&mut range.start, &mut range.end] {
        if let Some(line_start) = index.line_start_byte(position.line) {
            let byte = codedon_document::ByteOffset(line_start.saturating_add(position.character));
            if let Ok(mapped) = index.byte_to_position(text, byte) {
                position.line = mapped.line;
                position.character = mapped.utf16_col;
            }
        }
    }
}
/// Normalize a document URI for map keys.
///
/// The fake tests use `file:///…`; real servers on Windows return the drive letter in either case
/// (`rust-analyzer` and `typescript-language-server` 6.1 both answer `file:///c:/…` while the
/// engine's own `path_to_file_uri` writes `file:///C:/…`). The same document must map to one key,
/// so the Windows drive letter is upper-cased here; on other platforms the URI is only trimmed.
#[must_use]
pub fn normalize_uri(uri: &str) -> String {
    let trimmed = uri.trim();
    #[cfg(windows)]
    {
        let bytes = trimmed.as_bytes();
        // `file:///c:/…` or `file:///c%3A/…` — the drive letter is byte 8.
        if bytes.len() >= 10 && trimmed.starts_with("file:///") && bytes[8].is_ascii_alphabetic() {
            let mut normalized = trimmed.to_string();
            let upper = (bytes[8] as char).to_ascii_uppercase().to_string();
            if bytes[9] == b':' {
                normalized.replace_range(8..9, &upper);
                return normalized;
            }
            // A percent-encoded colon (`%3A`, any case) is the same character on the wire; decode
            // just this one so the URI compares equal to the client's own `file:///C:/…` key.
            if bytes.len() >= 12
                && bytes[9] == b'%'
                && bytes[10] == b'3'
                && (bytes[11] == b'A' || bytes[11] == b'a')
            {
                normalized.replace_range(8..12, &format!("{upper}:"));
                return normalized;
            }
        }
    }
    trimmed.to_string()
}

/// Render a filesystem path as a `file://` URI the LSP servers accept.
///
/// LSP URIs are not the model's `FileUri` (which is display-oriented), so the conversion is here
/// and tested: Windows drive letters become `/C:/…`, backslashes become forward slashes, and the
/// characters that cannot appear literally are percent-encoded.
#[must_use]
pub fn path_to_file_uri(path: &std::path::Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let mut encoded = String::with_capacity(text.len() + 8);
    for character in text.chars() {
        match character {
            ' ' => encoded.push_str("%20"),
            '%' => encoded.push_str("%25"),
            '#' => encoded.push_str("%23"),
            '?' => encoded.push_str("%3F"),
            '[' => encoded.push_str("%5B"),
            ']' => encoded.push_str("%5D"),
            other => encoded.push(other),
        }
    }
    if encoded.starts_with('/') {
        format!("file://{encoded}")
    } else {
        format!("file:///{encoded}")
    }
}

/// The inverse of [`path_to_file_uri`] (used to map a diagnostic's URI back to a workspace path).
///
/// Servers on Windows are free to write the drive letter in either case and to percent-encode the
/// colon (`file:///c%3A/…` from typescript-language-server, `file:///c:/…` from rust-analyzer,
/// `file:///C:/…` from this client); the decoded path's drive letter is normalized to upper case so
/// it compares equal to the engine's own workspace root. The real-server run found both lower-case
/// shapes, which made every `workspace/symbol` row outside the root (docs/gaps-real-lsp.md).
#[must_use]
pub fn file_uri_to_path(uri: &str) -> Option<std::path::PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let decoded = percent_decode(rest);
    #[cfg(windows)]
    {
        let trimmed = decoded.strip_prefix('/').unwrap_or(&decoded);
        let mut text = trimmed.replace('/', "\\");
        let bytes = text.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            text.replace_range(..1, &(bytes[0] as char).to_ascii_uppercase().to_string());
        }
        Some(std::path::PathBuf::from(text))
    }
    #[cfg(not(windows))]
    {
        Some(std::path::PathBuf::from(decoded))
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let high = (bytes[index + 1] as char).to_digit(16);
            let low = (bytes[index + 2] as char).to_digit(16);
            if let (Some(high), Some(low)) = (high, low) {
                out.push(u8::try_from(high * 16 + low).unwrap_or(b'?'));
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Translate every `{line, character}` object in a JSON value from server encoding to UTF-16.
///
/// The rule is deliberately shape-based: the LSP results that carry positions (hover, completion,
/// definition, references, document symbols, code actions) express them as
/// `{"line": N, "character": M}` objects, and no other payload uses those two keys together. A
/// reviewer can see the whole rule in ten lines, and the fake-server test asserts it on real
/// payloads in both encodings.
pub fn translate_json_positions(
    value: &mut Value,
    convert: &mut dyn FnMut(u64, u64) -> (u64, u64),
) {
    match value {
        Value::Object(map) => {
            let is_position = map.get("line").is_some_and(serde_json::Value::is_u64)
                && map.get("character").is_some_and(serde_json::Value::is_u64);
            if is_position {
                let line = map.get("line").and_then(Value::as_u64).unwrap_or(0);
                let character = map.get("character").and_then(Value::as_u64).unwrap_or(0);
                let (line, character) = convert(line, character);
                map.insert("line".to_string(), Value::from(line));
                map.insert("character".to_string(), Value::from(character));
            }
            for (_, child) in map.iter_mut() {
                translate_json_positions(child, convert);
            }
        }
        Value::Array(items) => {
            for item in items {
                translate_json_positions(item, convert);
            }
        }
        _ => {}
    }
}

/// The stable position-encoding name for the client capability.
#[must_use]
pub fn position_encoding_kind() -> PositionEncodingKind {
    PositionEncodingKind::UTF16
}

/// The `FramingError` code, re-exported so callers can match without naming the module.
#[must_use]
pub const fn framing_code(error: &FramingError) -> &'static str {
    error.code()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uris_round_trip_for_both_platform_shapes() {
        let path = std::path::Path::new(if cfg!(windows) {
            r"C:\work dir\a b.rs"
        } else {
            "/work dir/a b.rs"
        });
        let uri = path_to_file_uri(path);
        assert!(uri.starts_with("file:///"), "{uri}");
        assert!(!uri.contains(' '), "{uri}");
        let back = file_uri_to_path(&uri).expect("path");
        assert_eq!(back, path, "{uri}");
    }

    #[test]
    fn real_server_windows_uri_shapes_map_to_the_same_path() {
        // The shapes the real servers actually send (docs/gaps-real-lsp.md): rust-analyzer writes
        // `file:///c:/…`, typescript-language-server writes `file:///c%3A/…`, and this client writes
        // `file:///C:/…`. All three must decode to the same native path (upper-case drive), or
        // workspace-symbol projection and diagnostic paths silently refuse them.
        #[cfg(windows)]
        {
            let expected = std::path::Path::new(r"C:\Users\dev\src\lib.rs");
            for uri in [
                "file:///C:/Users/dev/src/lib.rs",
                "file:///c:/Users/dev/src/lib.rs",
                "file:///c%3A/Users/dev/src/lib.rs",
            ] {
                assert_eq!(file_uri_to_path(uri).as_deref(), Some(expected), "{uri}");
                assert_eq!(
                    normalize_uri(uri),
                    "file:///C:/Users/dev/src/lib.rs",
                    "{uri}"
                );
            }
        }
        #[cfg(not(windows))]
        {
            let expected = std::path::Path::new("/Users/dev/src/lib.rs");
            for uri in [
                "file:///Users/dev/src/lib.rs",
                "file:///Users/dev/src/lib.rs",
            ] {
                assert_eq!(file_uri_to_path(uri).as_deref(), Some(expected), "{uri}");
                assert_eq!(normalize_uri(uri), uri);
            }
        }
    }

    #[test]
    fn json_positions_are_translated_in_nested_results() {
        let mut value = json!({
            "range": { "start": { "line": 0, "character": 4 }, "end": { "line": 0, "character": 9 } },
            "items": [ { "label": "x", "textEdit": { "range": { "start": { "line": 1, "character": 2 }, "end": { "line": 1, "character": 3 } } } } ]
        });
        translate_json_positions(&mut value, &mut |line, character| (line + 1, character + 2));
        assert_eq!(value["range"]["start"]["line"], 1);
        assert_eq!(value["range"]["start"]["character"], 6);
        assert_eq!(value["items"][0]["textEdit"]["range"]["start"]["line"], 2);
        assert_eq!(
            value["items"][0]["textEdit"]["range"]["start"]["character"],
            4
        );
    }

    #[test]
    fn the_advertised_capabilities_are_the_architecture_set() {
        let capabilities = client_capabilities();
        assert_eq!(
            capabilities["general"]["positionEncodings"],
            json!(["utf-16"])
        );
        assert_eq!(
            capabilities["textDocument"]["rename"]["prepareSupport"],
            true
        );
        assert!(
            capabilities["workspace"]["applyEdit"]
                .as_bool()
                .unwrap_or(false)
        );
        // Phase B8.5 follow-up: the optional overlays are advertised (the editor turns them on).
        // Schema-revision-26 polish: deltas and range requests are advertised too.
        assert_eq!(
            capabilities["textDocument"]["semanticTokens"]["requests"]["full"]["delta"],
            true
        );
        assert_eq!(
            capabilities["textDocument"]["semanticTokens"]["requests"]["range"],
            true
        );
        // LSP 3.17 requires the token vocabulary arrays; rust-analyzer refuses `initialize` without
        // them (the real-server run found this: docs/gaps-real-lsp.md).
        assert!(
            capabilities["textDocument"]["semanticTokens"]["tokenTypes"]
                .as_array()
                .is_some_and(|types| !types.is_empty()),
            "semanticTokens.tokenTypes is required by the spec"
        );
        assert!(
            capabilities["textDocument"]["semanticTokens"]["tokenModifiers"]
                .as_array()
                .is_some_and(|modifiers| !modifiers.is_empty()),
            "semanticTokens.tokenModifiers is required by the spec"
        );
        assert!(capabilities["textDocument"]["inlayHint"].is_object());
        assert!(capabilities["textDocument"]["codeLens"].is_object());
        assert!(capabilities["workspace"]["symbol"].is_object());
        // rust-analyzer gates its runnable code lenses on this experimental command list; without
        // it the server emits no `Run` lens at all (docs/gaps-real-code-lens.md). The debug command
        // is the same gate for the `⚙ Debug` lens (docs/gaps-code-lens-debug.md).
        let client_commands = capabilities["experimental"]["commands"]["commands"]
            .as_array()
            .expect("experimental.commands.commands");
        assert!(
            client_commands
                .iter()
                .any(|command| command == "rust-analyzer.runSingle"),
            "the runSingle client command must be advertised"
        );
        assert!(
            client_commands
                .iter()
                .any(|command| command == "rust-analyzer.debugSingle"),
            "the debugSingle client command must be advertised"
        );
        // Deliberately still not advertised: folding ranges (CM6/Lezer owns folding).
        assert!(capabilities["textDocument"].get("foldingRange").is_none());
    }

    fn configuration_state() -> Arc<Mutex<Configuration>> {
        let mut configuration = Configuration::default();
        configuration.set("rust-analyzer", json!({ "lens": { "enable": true } }));
        configuration.set("formattingOptions", json!({ "tabSize": 2 }));
        Arc::new(Mutex::new(configuration))
    }

    #[test]
    fn workspace_configuration_is_answered_from_the_configured_settings() {
        let state = Arc::new(Mutex::new(ClientState::default()));
        let configuration = configuration_state();
        let response = server_request_response(
            &RequestId::Number(7),
            "workspace/configuration",
            &json!({
                "items": [
                    { "section": "rust-analyzer" },
                    { "section": "formattingOptions" },
                    { "section": "unconfigured" },
                ]
            }),
            &state,
            &configuration,
        );
        // The single answer is one value per item, in request order; an unconfigured section is
        // `null` (legal: the server keeps its own default).
        let Message::Response { id, result } = response else {
            panic!("workspace/configuration must be answered");
        };
        assert_eq!(id, RequestId::Number(7));
        assert_eq!(
            result,
            json!([
                { "lens": { "enable": true } },
                { "tabSize": 2 },
                null
            ])
        );
    }

    #[test]
    fn dynamic_execute_command_registrations_are_recorded_and_merged() {
        let state = Arc::new(Mutex::new(ClientState::default()));
        let configuration = Arc::new(Mutex::new(Configuration::default()));
        let registration = server_request_response(
            &RequestId::Number(9),
            "client/registerCapability",
            &json!({
                "registrations": [{
                    "id": "ra-commands",
                    "method": "workspace/executeCommand",
                    "registerOptions": { "commands": ["rust-analyzer.runSingle"] },
                }]
            }),
            &state,
            &configuration,
        );
        assert!(matches!(registration, Message::Response { .. }));
        let merged =
            merged_execute_command_ids(None, &state.lock().unwrap_or_else(PoisonError::into_inner));
        assert_eq!(merged, Some(vec!["rust-analyzer.runSingle".to_string()]));

        let unregistration = server_request_response(
            &RequestId::Number(10),
            "client/unregisterCapability",
            &json!({
                "unregisterations": [{ "id": "ra-commands", "method": "workspace/executeCommand" }]
            }),
            &state,
            &configuration,
        );
        assert!(matches!(unregistration, Message::Response { .. }));
        assert_eq!(
            merged_execute_command_ids(None, &state.lock().unwrap_or_else(PoisonError::into_inner)),
            None
        );
    }
}
