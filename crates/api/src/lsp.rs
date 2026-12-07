//! `/v1/lsp/*` wire types (contract schema revision 5, scaffold step 8).
//!
//! The types here are the engine's LSP surface: server status, one request/response hop, document
//! synchronisation, and the edit preview/apply plan. **Positions on this wire are always UTF-16**
//! (the editor's vocabulary); the engine translates a server's encoding at the boundary
//! (`codedon-lsp`), so the UI never sees a non-UTF-16 position.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use codedon_model::{RootRelativePath, WorkspaceId};

use crate::dap::DapSessionView;
use crate::jobs::JobView;

/// One UTF-16 position (0-based line and column), matching LSP and CodeMirror.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspPosition {
    /// 0-based line.
    pub line: u32,
    /// 0-based UTF-16 column.
    pub character: u32,
}

/// One UTF-16 range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspRange {
    /// The start position.
    pub start: LspPosition,
    /// The end position.
    pub end: LspPosition,
}

/// `GET /v1/lsp/servers` query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspServersQuery {
    /// The workspace whose pool is reported.
    pub workspace: WorkspaceId,
    /// Only servers for this language, when filtering.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
}

/// One server's state (`LspServerEntry` on the wire).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspServerEntryView {
    /// The registry id.
    pub id: String,
    /// The languages it serves.
    pub languages: Vec<String>,
    /// `not_installed` | `available` | `starting` | `ready` | `failed` | `reaped`.
    pub state: String,
    /// The probed version line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The OS pid while running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    /// What to install when nothing usable was detected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_hint: Option<String>,
    /// The last failure/refusal reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    /// The negotiated position encoding while ready (`utf-16` in the UI's vocabulary).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_encoding: Option<String>,
}

/// `GET /v1/lsp/servers` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspServersResponse {
    /// The servers that serve this workspace.
    pub servers: Vec<LspServerEntryView>,
}

/// `POST /v1/lsp/servers/{id}/restart` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspRestartResponse {
    /// The entry after the restart.
    pub server: LspServerEntryView,
}

/// `POST /v1/lsp/did_open` request: tell the server about a document (the editor's open).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspDidOpenRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The document path.
    pub path: RootRelativePath,
    /// The index language id (`rust`, `typescript`, …).
    pub language: String,
    /// The document version (monotonic per document).
    pub version: i64,
    /// The full text.
    pub text: String,
}

/// `POST /v1/lsp/did_change` request: coalesced full-document change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspDidChangeRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The document path.
    pub path: RootRelativePath,
    /// The new version (must be greater than the previous one).
    pub version: i64,
    /// The full text (the engine coalesces keystrokes before sending).
    pub text: String,
}

/// `POST /v1/lsp/did_close` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspDidCloseRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The document path.
    pub path: RootRelativePath,
}

/// One LSP request from the editor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The document path.
    pub path: RootRelativePath,
    /// `hover` | `completion` | `signature` | `definition` | `references` | `documentSymbol` |
    /// `formatting` | `codeAction` | `codeLens`.
    pub method: String,
    /// The document version the UI built the request against (`None` for document-wide methods).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<i64>,
    /// The editor's position, for position-bearing methods.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<LspPosition>,
    /// The editor's selection, for range-bearing methods (`codeAction` uses the selection, not a
    /// collapsed cursor: a refactor action on a selection must see the selection).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<LspRange>,
    /// The method's context/params passthrough (the server's schema, not ours).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<Value>,
    /// The document text the UI currently holds; the engine lazily `didOpen`s with it when the
    /// document is not open on the server yet (so a request can never arrive before its document).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// `POST /v1/lsp/request` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspRequestResponse {
    /// The server's result, with UTF-16 positions.
    pub result: Value,
    /// True when the request was cancelled before it completed.
    pub cancelled: bool,
    /// How long the hop took, in milliseconds.
    pub duration_ms: u64,
}

/// The action an edit preview is for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspEditPreviewRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// `rename` | `code_action` | `format`.
    pub action: String,
    /// The document path.
    pub path: RootRelativePath,
    /// The position (rename/code action).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<LspPosition>,
    /// The new name (rename only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_name: Option<String>,
    /// The selected range (code action / format).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<LspRange>,
    /// The code-action index from a previous `codeAction` result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<u32>,
    /// The code-action context passthrough.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<Value>,
}

/// One file in an edit plan (the preview's honest summary: no file content on the wire).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspPlannedFileView {
    /// The target path.
    pub path: RootRelativePath,
    /// The SHA-256 the plan was computed against.
    pub base_sha256: String,
    /// The number of byte-range edits in the file.
    pub edits: u32,
    /// True when the file's content actually changes.
    pub changed: bool,
}

/// A target the plan refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspRefusedFileView {
    /// The path as the server named it.
    pub path: String,
    /// `outside_root` | `vcs` | `secret` | `not_found` | `too_large` | `overlapping_edits` |
    /// `resource_operation_unsupported`.
    pub reason: String,
}

/// `POST /v1/lsp/edit/preview` response: a single-use plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspEditPlanView {
    /// The plan id (`plan_<uuid>`).
    pub plan_id: String,
    /// What the server called the edit.
    pub title: String,
    /// The files the plan will write.
    pub files: Vec<LspPlannedFileView>,
    /// The total payload bytes.
    pub total_bytes: u64,
    /// The targets that were refused.
    pub refused: Vec<LspRefusedFileView>,
}

/// `POST /v1/lsp/edit/apply` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspEditApplyRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The plan id from the preview.
    pub plan_id: String,
}

/// `POST /v1/lsp/edit/apply` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspEditApplyResponse {
    /// The files written.
    pub applied: Vec<RootRelativePath>,
    /// The files whose content did not change.
    pub unchanged: Vec<RootRelativePath>,
}

/// `POST /v1/lsp/workspace_symbols` request (phase B8.5 follow-up).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspWorkspaceSymbolsRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The query text sent to `workspace/symbol` (empty lists the server's default set).
    pub query: String,
    /// The language whose server answers (the active editor's language); omitted selects any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// The maximum symbols the UI wants back (bounded by the engine).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// One workspace symbol projected for the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspWorkspaceSymbolView {
    /// The symbol name.
    pub name: String,
    /// The LSP symbol kind number (the UI maps it to a label).
    pub kind: u32,
    /// The containing symbol, when the server named one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_name: Option<String>,
    /// The workspace-relative target path (outside-root symbols are refused, never guessed).
    pub path: RootRelativePath,
    /// 0-based line.
    pub line: u32,
    /// 0-based UTF-16 column.
    pub character: u32,
}

/// `POST /v1/lsp/workspace_symbols` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspWorkspaceSymbolsResponse {
    /// The symbols, in server order.
    pub symbols: Vec<LspWorkspaceSymbolView>,
    /// True when the engine capped the list.
    pub truncated: bool,
    /// How many server results were outside the workspace root (reported, never opened).
    pub refused: u32,
}

/// `POST /v1/lsp/inlay_hints` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspInlayHintsRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The document path.
    pub path: RootRelativePath,
    /// The document version the editor holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<i64>,
    /// The document text the editor holds (the engine lazily opens it when absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The visible range; the whole document when omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<LspRange>,
}

/// One inlay hint projected for the editor (positions are UTF-16).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspInlayHintView {
    /// 0-based line.
    pub line: u32,
    /// 0-based UTF-16 column.
    pub character: u32,
    /// The rendered label.
    pub label: String,
    /// `type` | `parameter` | `none`.
    pub kind: String,
    /// The plain-text tooltip, when the server sent one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tooltip: Option<String>,
    /// Render padding before the hint.
    pub padding_left: bool,
    /// Render padding after the hint.
    pub padding_right: bool,
}

/// `POST /v1/lsp/inlay_hints` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspInlayHintsResponse {
    /// The hints, in server order.
    pub hints: Vec<LspInlayHintView>,
    /// True when the engine capped the list.
    pub truncated: bool,
}

/// `POST /v1/lsp/semantic_tokens` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspSemanticTokensRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The document path.
    pub path: RootRelativePath,
    /// The document version the editor holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<i64>,
    /// The document text the editor holds (the engine lazily opens it when absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// One semantic token projected for the editor (absolute UTF-16 positions).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspSemanticTokenView {
    /// 0-based line.
    pub line: u32,
    /// 0-based UTF-16 column.
    pub character: u32,
    /// The token length in UTF-16 code units.
    pub length: u32,
    /// The server legend's token type (`keyword`, `function`, …).
    pub token_type: String,
    /// The server legend's modifier names set on the token.
    pub modifiers: Vec<String>,
}

/// `POST /v1/lsp/semantic_tokens` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspSemanticTokensResponse {
    /// The decoded tokens.
    pub tokens: Vec<LspSemanticTokenView>,
    /// True when the engine capped the list.
    pub truncated: bool,
}

/// `GET /v1/lsp/config` response: one row per known server, plus the pool bounds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspConfigResponse {
    /// The known servers, in registry order.
    pub servers: Vec<LspConfigServerView>,
    /// The cross-root pool bound.
    pub max_servers_total: u32,
    /// The per-root pool bound.
    pub max_servers_per_root: u32,
    /// The workspace-scope layer's state (schema revision 23). Absent only for a response that is
    /// not workspace-scoped (the import response's echo is always scoped to the request).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<LspWorkspaceConfigView>,
}

/// One server's effective configuration row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspConfigServerView {
    /// The registry id.
    pub id: String,
    /// The languages it serves.
    pub languages: Vec<String>,
    /// Whether the user has it switched on (the default).
    pub enabled: bool,
    /// The explicit executable path, when configured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The extra argv after the descriptor's argv.
    pub args: Vec<String>,
    /// The configured environment variable **names** (values are never echoed on this route).
    pub env_keys: Vec<String>,
    /// The `initializationOptions` passthrough, when configured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initialization_options: Option<Value>,
    /// The registry's install hint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_hint: Option<String>,
    /// The observed lifecycle state (`ready`, `available`, `not_installed`, `disabled`, …).
    pub state: String,
    /// The probed version line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// `registry` (compiled default) or `user` (a stored override/disable).
    pub source: String,
}

/// One server change in `PUT /v1/lsp/config`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspServerConfigChange {
    /// The server id.
    pub id: String,
    /// Switch the server on/off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// Set the executable path (an empty string clears the override).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Replace the extra argv.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<String>>,
    /// Replace the environment (values are stored, never echoed by the config route).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<std::collections::BTreeMap<String, String>>,
    /// Replace `initializationOptions`; JSON `null` clears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initialization_options: Option<Value>,
    /// Forget every stored override and the enable switch for this server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset: Option<bool>,
}

/// `PUT /v1/lsp/config` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspConfigUpdateRequest {
    /// The workspace whose server states are returned after the change.
    pub workspace: WorkspaceId,
    /// The changes to apply (an empty list is a no-op).
    pub servers: Vec<LspServerConfigChange>,
    /// Which layer the changes are written to: `user` (the default, `<data>/lsp.json`) or
    /// `workspace` (`<root>/.codedon/lsp.json`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
}

/// `POST /v1/lsp/config/import` request: an old configuration document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspConfigImportRequest {
    /// The workspace whose server states are returned after the import.
    pub workspace: WorkspaceId,
    /// The old JSON document. Three shapes are accepted: the settings envelope
    /// (`{"lsp":{"servers":{...}}}`), an array of `{id, path, args, env, initializationOptions,
    /// enabled}` rows, or a bare object keyed by server id.
    pub config: Value,
    /// Which layer receives the imported rows: `user` (default) or `workspace`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
}

/// One entry the import refused, with the stable reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspImportSkipView {
    /// The server id (or the JSON pointer when the entry had no usable id).
    pub id: String,
    /// Why it was skipped (`unknown_shape`, `unknown_server`, `not_an_object`, `bad_field`).
    pub reason: String,
}

/// `POST /v1/lsp/config/import` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspConfigImportResponse {
    /// The server ids the import applied.
    pub imported: Vec<String>,
    /// The entries that were refused.
    pub skipped: Vec<LspImportSkipView>,
    /// The configuration after the import.
    pub config: LspConfigResponse,
}

/// `POST /v1/lsp/config/detect` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspConfigDetectRequest {
    /// The workspace whose server states are returned after the re-probe.
    pub workspace: WorkspaceId,
}

// ── schema revision 23: code lenses, command execution, pull diagnostics, workspace config ────

/// `POST /v1/lsp/code_lenses` request: the document's lenses, command-resolved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspCodeLensesRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The document path.
    pub path: RootRelativePath,
    /// The document version the editor holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<i64>,
    /// The document text the editor holds (the engine lazily opens it when absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// The command a code lens carries, with the engine's execution classification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspCodeLensCommandView {
    /// The command id (`rust-analyzer.run`, `editor.action.showReferences`, …).
    pub id: String,
    /// The server's display title.
    pub title: String,
    /// The command arguments, verbatim (the command's own schema).
    pub arguments: Vec<Value>,
    /// True when the engine classifies the command as a source mutation; the UI must confirm it
    /// before calling `execute_command`. Unknown commands are (fail-safe) mutating.
    pub mutating: bool,
    /// True when the server advertises the command in `executeCommandProvider.commands`; a client
    /// command we cannot execute is presented read-only, never as a dead button.
    pub executable: bool,
}

/// One code lens projected for the editor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspCodeLensView {
    /// 0-based line.
    pub line: u32,
    /// 0-based UTF-16 column.
    pub character: u32,
    /// 0-based end line.
    pub end_line: u32,
    /// 0-based end UTF-16 character.
    pub end_character: u32,
    /// The lens title (the server's command title, or a placeholder for an unresolved lens).
    pub title: String,
    /// The resolved command, when the lens has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<LspCodeLensCommandView>,
    /// Why the lens is read-only, when it is (`unresolved`, `client_command`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
}

/// `POST /v1/lsp/code_lenses` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspCodeLensesResponse {
    /// The lenses, in server order.
    pub lenses: Vec<LspCodeLensView>,
    /// True when the engine capped the list.
    pub truncated: bool,
    /// True when a `codeLens/resolve` round ran (the server advertised resolve support).
    pub resolved: bool,
}

/// `POST /v1/lsp/execute_command` request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspExecuteCommandRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The command id from a code lens (or another server surface).
    pub command: String,
    /// The command's arguments, verbatim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arguments: Option<Vec<Value>>,
    /// The explicit confirmation token for a mutating command (`run`); absent is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

/// `POST /v1/lsp/execute_command` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspExecuteCommandResponse {
    /// The command that ran.
    pub command: String,
    /// Whether the engine classified it as mutating (and therefore required confirmation).
    pub mutating: bool,
    /// The server's raw `workspace/executeCommand` result (unknown shape by contract).
    pub result: Value,
    /// When the result carried a `WorkspaceEdit`, the preview plan for it. **The command's edit is
    /// never applied implicitly**: the plan goes through `POST /v1/lsp/edit/apply`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<LspEditPlanView>,
}

// ── schema revision 44: the job-based code-lens debug flow ───────────────────────────────────

/// `POST /v1/lsp/code_lens/debug/start` request: the Debug lens's own runnable, started as a
/// durable build job.
///
/// The command is fixed (`rust-analyzer.debugSingle`); the request carries the lens's arguments
/// verbatim and the same `confirm: "debug"` token the synchronous execute path required. The
/// engine re-derives and bounds the build plan from the arguments and never trusts the client.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspDebugLensStartRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The Debug lens's command arguments verbatim (one cargo `Runnable`), exactly as
    /// `LspCodeLensCommandView.arguments` carried them.
    #[serde(default)]
    pub arguments: Vec<Value>,
    /// The explicit confirmation token (`debug`); absent is refused with
    /// `lsp_confirmation_required`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

/// The bounded build plan a started Debug lens will execute (display-only; the engine owns it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspDebugLensPlanView {
    /// The client command this plan was derived from (`rust-analyzer.debugSingle`).
    pub command: String,
    /// The runnable's label (the DAP launch configuration's `name`).
    pub label: String,
    /// The exact cargo argv the durable job runs (`cargo … --message-format=json`).
    pub build_argv: Vec<String>,
    /// The debuggee arguments appended after `--` (the runnable's `executableArgs`).
    pub executable_args: Vec<String>,
    /// True for a test/bench runnable: only cargo's test-profile artifact is debuggable.
    pub wants_test: bool,
    /// The runnable's cwd, when it named one (it must equal the workspace root).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// The allow-listed environment variable **names** (values are never echoed).
    pub env_names: Vec<String>,
    /// The detected Rust adapter the engine will launch (`codelldb` or `lldb-dap`), chosen at
    /// start time so a host with no adapter refuses before any build.
    pub adapter: String,
}

/// `POST /v1/lsp/code_lens/debug/start` response: the durable build job and its plan
/// (`202 Accepted`; no session exists until the job settles).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspDebugLensStartResponse {
    /// The submitted `debug_lens` job (poll `GET /v1/jobs/{id}`; cancel
    /// `POST /v1/jobs/{id}/cancel`; its bounded log is `GET /v1/jobs/{id}/log`).
    pub job: JobView,
    /// The bounded build plan the job runs.
    pub plan: LspDebugLensPlanView,
}

/// The engine's mapping of a settled `debug_lens` job: whether a DAP session was started, or why
/// it was refused. The DAP session is started at most once per job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspDebugLensOutcomeView {
    /// `pending` | `started` | `refused` | `failed` | `cancelled` | `interrupted`.
    ///
    /// `pending` covers the job's own `queued`/`running` phases and the short window between a
    /// successful build and the session creation; `refused` means the build succeeded but no single
    /// debuggee could be resolved (or the debugger refused); `failed`/`cancelled`/`interrupted`
    /// mirror the job's settled phase and no session was started.
    pub state: String,
    /// The real DAP session the engine started (`started` only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<DapSessionView>,
    /// The typed refusal token when `state` is `refused` or `failed`
    /// (`debug_target_unresolved`, `debug_target_ambiguous`, `debug_build_failed`,
    /// `debug_build_timeout`, `debug_build_output_too_large`, `debug_program_outside_workspace`,
    /// `dap_adapter_not_found`, `debug_session_failed`, `debug_lens_session_lost`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal: Option<String>,
    /// The engine's sentence for the refusal/failure (never a fabricated success).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// `GET /v1/lsp/code_lens/debug/{id}` response: the engine-held mapping for one `debug_lens` job.
///
/// Idempotent: polling after a success returns the **same** session id; polling after a refusal
/// returns the same typed refusal. The job's own phase and bounded log are read through
/// `GET /v1/jobs/{id}` / `GET /v1/jobs/{id}/log`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspDebugLensStatusResponse {
    /// The job id the status was asked for (echoed).
    pub job: String,
    /// The plan captured at start, when this engine run still holds it (absent after a restart).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<LspDebugLensPlanView>,
    /// The outcome the engine mapped.
    pub outcome: LspDebugLensOutcomeView,
}

/// `POST /v1/lsp/diagnostics` request: one pull-diagnostics hop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspPullDiagnosticsRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The document path.
    pub path: RootRelativePath,
    /// The document version the editor holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<i64>,
    /// The document text the editor holds (the engine lazily opens it when absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The `resultId` of the previous full report for this document, when the UI has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_result_id: Option<String>,
}

/// One pulled diagnostic projected for the editor (UTF-16 ranges, same shape as a push row).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspPullDiagnosticView {
    /// The UTF-16 range.
    pub range: LspRange,
    /// LSP severity (`1` error … `4` hint), when the server sent one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub severity: Option<u32>,
    /// The reporting source (`rust-analyzer`, `clippy`, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The diagnostic code, when the server sent one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// The message.
    pub message: String,
}

/// `POST /v1/lsp/diagnostics` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspPullDiagnosticsResponse {
    /// False when the server does not advertise `textDocument/diagnostic`; the UI then keeps the
    /// push (`publishDiagnostics`) stream. This is a fallback, not an error.
    pub supported: bool,
    /// The document version the report was computed for (the editor's version when it asked).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_version: Option<i64>,
    /// The `resultId` to send with the next pull (absent for an unchanged report without one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_id: Option<String>,
    /// The diagnostics, in server order.
    pub diagnostics: Vec<LspPullDiagnosticView>,
    /// True when the batch was truncated.
    pub truncated: bool,
    /// True when the server answered `kind: "unchanged"`: the caller keeps its previous set.
    pub unchanged: bool,
}

/// The workspace-scope configuration layer's state (`<root>/.codedon/lsp.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspWorkspaceConfigView {
    /// The workspace-relative configuration path (`.codedon/lsp.json`).
    pub path: String,
    /// True when the file exists.
    pub present: bool,
    /// The parse/read error when a present file is not usable (the layer is then ignored).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_round_trips_and_omits_absent_optionals() {
        let request = LspRequest {
            workspace: WorkspaceId::parse("ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("id"),
            path: RootRelativePath::parse("src/lib.rs").expect("path"),
            method: "hover".to_string(),
            version: Some(3),
            position: Some(LspPosition {
                line: 7,
                character: 11,
            }),
            range: None,
            context: None,
            text: None,
        };
        let json = serde_json::to_string(&request).expect("serialise");
        assert!(!json.contains("context"), "{json}");
        assert!(json.contains("\"line\":7"), "{json}");
        let parsed: LspRequest = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, request);
    }

    #[test]
    fn an_edit_plan_round_trips() {
        let plan = LspEditPlanView {
            plan_id: "plan_0192f3c4-a5b6-7c8d-9e0f-a1b2c3d4e5f6".to_string(),
            title: "Rename `foo` to `bar`".to_string(),
            files: vec![LspPlannedFileView {
                path: RootRelativePath::parse("src/lib.rs").expect("path"),
                base_sha256: "0".repeat(64),
                edits: 2,
                changed: true,
            }],
            total_bytes: 42,
            refused: vec![LspRefusedFileView {
                path: "file:///etc/passwd".to_string(),
                reason: "outside_root".to_string(),
            }],
        };
        let json = serde_json::to_string(&plan).expect("serialise");
        let parsed: LspEditPlanView = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, plan);
    }
}
