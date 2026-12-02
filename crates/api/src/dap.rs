//! `/v1/dap/*` wire types (contract schema revision 11, phase B4).
//!
//! The debugger crosses the engine boundary here: the engine owns the adapter process and the DAP
//! session, the shell gets typed requests/responses and `dap.*` events. **No DAP message appears on
//! this wire** — a command name, a seq or an adapter socket is never accepted, and `evaluate`
//! accepts an expression string only. That is what keeps the webview unable to reach the adapter
//! (§3.1, research phase B4 §4.9/§8.4).
//!
//! Positions are 1-based lines and columns, matching DAP and the old product's debugger (the editor
//! translates to its 0-based vocabulary); workspace-relative paths are [`RootRelativePath`].

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use codedon_model::{DapSessionId, RootRelativePath, TermSessionId, Timestamp, WorkspaceId};

// ── adapters and protocol identity ──────────────────────────────────────────────────────────

/// The pinned DAP protocol identity (specification version, snapshot hash, definition count).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapProtocolInfo {
    /// The specification version this build is written against (`1.71`).
    pub spec: String,
    /// SHA-256 of the downloaded `debugAdapterProtocol.json` snapshot.
    pub schema_sha256: String,
    /// How many definitions that snapshot contains.
    pub definitions: u32,
}

/// One detected adapter (detected, never bundled).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapAdapterInfo {
    /// The registry id (`python`, `lldb-dap`, `codelldb`, `go`, `dotnet`).
    pub id: String,
    /// The display label.
    pub label: String,
    /// The languages it debugs.
    pub languages: Vec<String>,
    /// Whether it can be spawned.
    pub available: bool,
    /// The executable path, when detected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The probed version line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// How it was found (`explicit|environment|path|known_directory|npm_shim`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The honest reason when unavailable, including the searched paths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The install hint.
    pub install_hint: String,
    /// The adapter's licence label (informational; adapters are not shipped).
    pub licence: String,
    /// `stdio` or `tcp`.
    pub transport: String,
}

/// `GET /v1/dap/adapters` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapAdaptersResponse {
    /// The pinned protocol identity.
    pub protocol: DapProtocolInfo,
    /// Every registry row with its detection state.
    pub adapters: Vec<DapAdapterInfo>,
    /// When the detection ran (the result is cached for 60 s).
    pub probed_at: Timestamp,
}

// ── configuration ───────────────────────────────────────────────────────────────────────────

/// `GET /v1/dap/config` and `PUT /v1/dap/config` query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapConfigQuery {
    /// The workspace whose configuration is read.
    pub workspace: WorkspaceId,
    /// The active file, for `${file}` substitution in the detected suggestion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<RootRelativePath>,
}

/// One stored launch configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapLaunchConfigView {
    /// The display name.
    pub name: String,
    /// The registry adapter id.
    pub adapter: String,
    /// `launch` or `attach`.
    pub request: String,
    /// The adapter's arguments (validated subset mapped, the rest passes through).
    pub config: Value,
    /// For a detected suggestion: why it was proposed (never stored).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basis: Option<String>,
}

/// One adapter path override.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapAdapterOverrideView {
    /// The registry adapter id.
    pub adapter: String,
    /// The executable path.
    pub path: String,
}

/// One breakpoint as stored/edited through the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapBreakpointInput {
    /// The 1-based line.
    pub line: i64,
    /// The 1-based column.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<i64>,
    /// The condition expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    /// The hit-count condition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit_condition: Option<String>,
    /// The log message (a log point).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_message: Option<String>,
    /// Whether the point is enabled (default true).
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

/// One breakpoint with its adapter verification state (the breakpoint table's row).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapBreakpointView {
    /// The workspace-relative source.
    pub path: RootRelativePath,
    /// The 1-based requested line.
    pub line: i64,
    /// The 1-based column.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<i64>,
    /// The condition expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    /// The hit-count condition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit_condition: Option<String>,
    /// The log message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_message: Option<String>,
    /// Whether the point is enabled.
    pub enabled: bool,
    /// Whether the adapter verified it.
    pub verified: bool,
    /// The line the adapter verified (after relocation).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_line: Option<i64>,
    /// The adapter's message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// The adapter's breakpoint id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapter_id: Option<i64>,
    /// True when the source digest changed since the point was set.
    pub stale: bool,
}

/// `GET /v1/dap/config` and `PUT /v1/dap/config` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapConfigResponse {
    /// The workspace the configuration belongs to.
    pub workspace: WorkspaceId,
    /// The stored launch configurations.
    pub launch_configs: Vec<DapLaunchConfigView>,
    /// The remembered configuration name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<String>,
    /// The watch expressions, persisted per project.
    pub watches: Vec<String>,
    /// The persisted breakpoints (with verification state where a session ran).
    pub breakpoints: Vec<DapBreakpointView>,
    /// The adapter path overrides.
    pub adapter_overrides: Vec<DapAdapterOverrideView>,
    /// Auto-detected suggestions (never auto-run).
    pub detected: Vec<DapLaunchConfigView>,
}

/// `PUT /v1/dap/config` request: the whole per-workspace file, validated atomically.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapConfigSetRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The launch configurations.
    pub launch_configs: Vec<DapLaunchConfigView>,
    /// The remembered configuration name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<String>,
    /// The watch expressions.
    pub watches: Vec<String>,
    /// The persisted breakpoints, one entry per source.
    pub breakpoints: Vec<DapBreakpointsRequest>,
    /// The adapter path overrides.
    pub adapter_overrides: Vec<DapAdapterOverrideView>,
}

// ── sessions ───────────────────────────────────────────────────────────────────────────────

/// The adapter capability block as the UI sees it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapCapabilitiesView {
    /// The adapter accepts `configurationDone`.
    pub configuration_done: bool,
    /// The adapter accepts `terminate`.
    pub terminate: bool,
    /// The adapter accepts `restart`.
    pub restart: bool,
    /// `variables` supports paging.
    pub variable_paging: bool,
    /// `variables` reports a type.
    pub variable_type: bool,
    /// Conditional breakpoints are supported.
    pub conditional_breakpoints: bool,
    /// Hit-count breakpoints are supported.
    pub hit_conditional_breakpoints: bool,
    /// Log points are supported.
    pub log_points: bool,
    /// Exception filter options are supported.
    pub exception_filter_options: bool,
    /// The adapter can emit ANSI (the client still strips it).
    pub ansi_styling: bool,
    /// The adapter accepts `cancel`.
    pub cancel: bool,
    /// The advertised exception breakpoint filters (`id:label` pairs).
    pub exception_filters: Vec<String>,
}

/// The last stop, for the session view (a reload never replays events).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapStopView {
    /// The stop reason.
    pub reason: String,
    /// The adapter's description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The stopped thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<i64>,
    /// Whether every thread stopped.
    pub all_threads_stopped: bool,
}

/// One debug session's state (the panel's source of truth on reload).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapSessionView {
    /// The session id (`dap_<uuidv7>`).
    pub id: DapSessionId,
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The registry adapter id.
    pub adapter: String,
    /// The adapter's display label.
    pub adapter_label: String,
    /// The detected executable path (what is debugging this code).
    pub adapter_path: String,
    /// The probed adapter version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapter_version: Option<String>,
    /// `stdio` or `tcp`.
    pub transport: String,
    /// `launch` or `attach`.
    pub request: String,
    /// `created|initializing|configuring|configured|running|stopped|terminated|disconnected|failed`.
    pub state: String,
    /// When the session was created.
    pub created_at: Timestamp,
    /// When it last changed.
    pub updated_at: Timestamp,
    /// The resolved program path, when the configuration named one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    /// The resolved working directory.
    pub cwd: String,
    /// The adapter's capabilities.
    pub capabilities: DapCapabilitiesView,
    /// The stop generation (a variable reference is stale across generations).
    pub stop_generation: u64,
    /// The last stop, after a stop event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_stop: Option<DapStopView>,
    /// The debuggee exit code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
    /// The failure message when the session failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
    /// The terminal sessions `runInTerminal` created for this debug session.
    pub terminal_sessions: Vec<TermSessionId>,
}

/// `POST /v1/dap/sessions` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapCreateRequest {
    /// The trusted workspace.
    pub workspace: WorkspaceId,
    /// The registry adapter id.
    pub adapter: String,
    /// `launch` or `attach`.
    pub request: String,
    /// The adapter's launch/attach arguments (validated subset mapped, the rest passes through).
    pub config: Value,
    /// The configuration name, for the remembered `last`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The initial breakpoint sets, one entry per source (sent during the configuration phase).
    pub breakpoints: Vec<DapBreakpointsRequest>,
    /// The initial watch expressions.
    pub watches: Vec<String>,
    /// The active file, for `${file}` substitution.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<RootRelativePath>,
}

/// `GET /v1/dap/sessions` query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapSessionsQuery {
    /// Only sessions for this workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<WorkspaceId>,
}

/// `GET /v1/dap/sessions` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapSessionsResponse {
    /// The sessions, newest first.
    pub sessions: Vec<DapSessionView>,
}

/// `DELETE /v1/dap/sessions/{id}` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapCloseResponse {
    /// The session.
    pub session: DapSessionId,
    /// The state at the moment the close was accepted (`disconnecting`).
    pub state: String,
}

// ── breakpoints ────────────────────────────────────────────────────────────────────────────

/// `POST /v1/dap/sessions/{id}/breakpoints` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapBreakpointsRequest {
    /// The workspace-relative source.
    pub path: RootRelativePath,
    /// The current set for that source (DAP replaces a source's breakpoints, so this is the whole
    /// set, not a delta).
    pub breakpoints: Vec<DapBreakpointInput>,
    /// The source's digest at the moment the user set the points.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_sha256: Option<String>,
}

/// `POST /v1/dap/sessions/{id}/breakpoints` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapBreakpointsResponse {
    /// The source.
    pub path: RootRelativePath,
    /// The breakpoints after adapter verification (verified line / message included).
    pub breakpoints: Vec<DapBreakpointView>,
    /// The stop generation at the moment of the request.
    pub generation: u64,
}

// ── threads / stack / scopes / variables ───────────────────────────────────────────────────

/// `GET /v1/dap/sessions/{id}/threads` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapThreadsResponse {
    /// The threads.
    pub threads: Vec<DapThreadView>,
    /// The stop generation.
    pub generation: u64,
}

/// One thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapThreadView {
    /// The adapter's thread id.
    pub id: i64,
    /// The thread name.
    pub name: String,
}

/// `GET /v1/dap/sessions/{id}/stack` query (paged).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapStackQuery {
    /// The thread.
    pub thread: i64,
    /// The first frame index.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<i64>,
    /// The maximum number of frames (the engine clamps at 20).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub levels: Option<i64>,
}

/// `GET /v1/dap/sessions/{id}/stack` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapStackResponse {
    /// The frames for this page.
    pub frames: Vec<DapFrameView>,
    /// The adapter's total frame count, when it knows one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_frames: Option<i64>,
    /// The stop generation.
    pub generation: u64,
}

/// One stack frame. A source outside the workspace is a `path` of `None` plus the adapter's
/// absolute path in `absolute_path`: it is shown, never opened or guessed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapFrameView {
    /// The frame id (passed to `scopes`/`evaluate`).
    pub id: i64,
    /// The frame name.
    pub name: String,
    /// The workspace-relative source, when it is inside the workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<RootRelativePath>,
    /// The adapter's absolute path, when the frame is outside the workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub absolute_path: Option<String>,
    /// The 1-based line.
    pub line: i64,
    /// The 1-based column.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<i64>,
}

/// `GET /v1/dap/sessions/{id}/scopes` query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapScopesQuery {
    /// The frame whose scopes are requested.
    pub frame: i64,
}

/// `GET /v1/dap/sessions/{id}/scopes` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapScopesResponse {
    /// The frame.
    pub frame: i64,
    /// The scopes.
    pub scopes: Vec<DapScopeView>,
    /// The stop generation.
    pub generation: u64,
}

/// One scope (a variable container).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapScopeView {
    /// The adapter's scope name (`Locals`, `Registers`, …).
    pub name: String,
    /// The container reference passed to `variables`.
    pub variables_reference: i64,
    /// The adapter's named-variable count hint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub named_variables: Option<i64>,
    /// The adapter's indexed-variable count hint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub indexed_variables: Option<i64>,
    /// Whether reading the scope is expensive.
    pub expensive: bool,
}

/// `GET /v1/dap/sessions/{id}/variables` query (paged, generation-fenced).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapVariablesQuery {
    /// The container reference.
    pub reference: i64,
    /// The filter (`named`/`indexed`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
    /// The first child index.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<i64>,
    /// The maximum number of children (the engine clamps at 200; the view uses 100).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<i64>,
    /// The stop generation the UI built the reference against. A stale generation is a refresh.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation: Option<u64>,
}

/// `GET /v1/dap/sessions/{id}/variables` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapVariablesResponse {
    /// The container reference.
    pub reference: i64,
    /// The first child index of this page.
    pub start: i64,
    /// The variables in this page.
    pub variables: Vec<DapVariableView>,
    /// True when a further page may exist (fewer than `count` means no more).
    pub more: bool,
    /// The stop generation.
    pub generation: u64,
}

/// One variable value. A string value is truncated at 64 KiB with `truncated: true`, because the
/// SSE ring frame cap is 64 KiB.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapVariableView {
    /// The variable name.
    pub name: String,
    /// The adapter's rendered value.
    pub value: String,
    /// The value's type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#type: Option<String>,
    /// The expansion reference (0 is a leaf).
    pub variables_reference: i64,
    /// The named-child count hint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub named_variables: Option<i64>,
    /// The indexed-child count hint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub indexed_variables: Option<i64>,
    /// The expression to reproduce this value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evaluate_name: Option<String>,
    /// True when the value was clipped by the engine's 64 KiB cap.
    pub truncated: bool,
}

// ── evaluate / step / restart / source ─────────────────────────────────────────────────────

/// `POST /v1/dap/sessions/{id}/evaluate` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapEvaluateRequest {
    /// The expression the user typed (the only user text this route accepts).
    pub expression: String,
    /// The frame to evaluate in (the selected frame when paused).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<i64>,
    /// `watch|repl|hover|variables|clipboard`.
    pub context: String,
}

/// `POST /v1/dap/sessions/{id}/evaluate` response.
///
/// A `success:false` here is the **adapter's** answer (a watch row error), not the engine's: the
/// engine's own failures use the standard error envelope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapEvaluateResponse {
    /// The expression that was evaluated.
    pub expression: String,
    /// Whether the adapter accepted it.
    pub success: bool,
    /// The rendered result, or the adapter's error message.
    pub result: String,
    /// The result's type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#type: Option<String>,
    /// The expansion reference (0 is a leaf).
    pub variables_reference: i64,
}

/// `POST /v1/dap/sessions/{id}/step` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapStepRequest {
    /// `continue|next|step_in|step_out|pause`.
    pub kind: String,
    /// The thread (defaults to the stopped thread).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<i64>,
}

/// `POST /v1/dap/sessions/{id}/step` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapStepResponse {
    /// The session.
    pub session: DapSessionId,
    /// The state after the step was accepted.
    pub state: String,
    /// The stop generation after the step.
    pub generation: u64,
}

/// `POST /v1/dap/sessions/{id}/restart` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapRestartResponse {
    /// The session after the restart was accepted.
    pub session: DapSessionView,
}

/// `POST /v1/dap/sessions/{id}/source` request: the bounded read-only fetch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapSourceRequest {
    /// The `sourceReference` from a frame or stack.
    pub source_reference: i64,
}

/// `POST /v1/dap/sessions/{id}/source` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapSourceResponse {
    /// The source reference.
    pub source_reference: i64,
    /// The source text (bounded by the engine; never written to disk).
    pub content: String,
    /// The MIME type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    /// True when the engine's bounded read cut the content.
    pub truncated: bool,
}

/// The adapter override map the engine stores (a slim, golden-friendly helper).
pub type DapAdapterOverrides = BTreeMap<String, String>;

#[cfg(test)]
mod tests {
    use super::*;

    fn session_id() -> DapSessionId {
        DapSessionId::parse("dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("id")
    }

    #[test]
    fn a_session_view_round_trips_and_omits_absent_optionals() {
        let view = DapSessionView {
            id: session_id(),
            workspace: WorkspaceId::parse("ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("ws"),
            adapter: "python".into(),
            adapter_label: "Python (debugpy)".into(),
            adapter_path: "C:/Python/python.exe".into(),
            adapter_version: Some("1.8.22".into()),
            transport: "stdio".into(),
            request: "launch".into(),
            state: "stopped".into(),
            created_at: Timestamp::parse("2026-12-02T11:41:42.123Z").expect("ts"),
            updated_at: Timestamp::parse("2026-12-02T11:41:43.123Z").expect("ts"),
            program: Some("C:/work/proj/main.py".into()),
            cwd: "C:/work/proj".into(),
            capabilities: DapCapabilitiesView::default(),
            stop_generation: 1,
            last_stop: Some(DapStopView {
                reason: "breakpoint".into(),
                description: None,
                thread: Some(1),
                all_threads_stopped: true,
            }),
            exit_code: None,
            failure: None,
            terminal_sessions: Vec::new(),
        };
        let json = serde_json::to_string(&view).expect("serialise");
        assert!(!json.contains("exit_code"), "{json}");
        assert!(!json.contains("failure"), "{json}");
        let parsed: DapSessionView = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, view);
    }

    #[test]
    fn a_breakpoint_with_options_round_trips() {
        let input = DapBreakpointInput {
            line: 7,
            column: None,
            condition: Some("x > 1".into()),
            hit_condition: Some("2".into()),
            log_message: Some("x is {x}".into()),
            enabled: true,
        };
        let json = serde_json::to_string(&input).expect("serialise");
        assert_eq!(
            json,
            r#"{"line":7,"condition":"x > 1","hit_condition":"2","log_message":"x is {x}","enabled":true}"#
        );
        let parsed: DapBreakpointInput = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, input);
    }

    #[test]
    fn a_variables_page_reports_more_and_generation() {
        let response = DapVariablesResponse {
            reference: 100,
            start: 0,
            variables: Vec::new(),
            more: true,
            generation: 3,
        };
        let json = serde_json::to_string(&response).expect("serialise");
        let parsed: DapVariablesResponse = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, response);
    }
}
