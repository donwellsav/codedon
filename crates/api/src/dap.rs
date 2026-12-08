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

use crate::error::ErrorCode;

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
    /// How it was found (`explicit|environment|path|known_directory|npm_shim|managed_install`).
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
    /// The pinned artifact SHA-256 when codedon's managed installer produced this adapter
    /// (`source: "managed_install"`); absent for a detected system install.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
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

// ── the attach process browser (schema revision 21) ───────────────────────────────────────

/// `GET /v1/dap/processes` query: the bounded attachable-process listing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapProcessesQuery {
    /// The trusted workspace the attach would target (the route is scoped to a real workspace).
    pub workspace: WorkspaceId,
    /// A case-insensitive name or pid substring; absent lists every process.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
    /// The page size (the engine caps it at [`DAP_PROCESSES_MAX`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// One process row the attach picker can offer. Only facts the OS exposes are reported; a
/// protected process whose executable cannot be read has an unknown `arch` rather than a guess.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapProcessView {
    /// The OS process id (the attach `processId`/`pid` value).
    pub pid: u32,
    /// The process/image name (`python.exe`, `node`, …).
    pub name: String,
    /// `x86_64`, `aarch64`, `x86`, `arm`, … when the executable header could be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arch: Option<String>,
}

/// `GET /v1/dap/processes` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapProcessesResponse {
    /// The rows for this page, name-sorted.
    pub processes: Vec<DapProcessView>,
    /// How many processes matched the filter before the page cap.
    pub total: u64,
    /// True when the page cap cut the matching list.
    pub truncated: bool,
    /// A human note about the listing's limits (`arch` unknown, protected processes skipped, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// The page cap for the attach process listing (a UI list, not a process inventory).
pub const DAP_PROCESSES_MAX: u32 = 200;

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

/// One stored **compound** launch configuration (VS Code `launch.json` `compounds`, schema
/// revision 45).
///
/// A compound is not a session: it names other stored configurations, and starting it starts each
/// of them as its own independent debug session (the `startDebugging` semantics an adapter cannot
/// request through a reverse request). Its name and referenced configuration names are kept
/// exactly as the file declared them; the import reports a reference it cannot resolve instead of
/// inventing a row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapCompoundView {
    /// The compound's display name (unique among the workspace's compounds).
    pub name: String,
    /// The stored configuration names it starts, in declared order (at least one).
    pub configurations: Vec<String>,
}

/// One compound the import accepted (schema revision 45).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapImportedCompoundView {
    /// The compound name.
    pub name: String,
    /// The configuration names it references, in declared order.
    pub configurations: Vec<String>,
    /// Which file it came from (`.vscode/launch.json` / `.codedon/launch.json`).
    pub source: String,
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
    /// The stored compound launch configurations (schema revision 45).
    #[serde(default)]
    pub compounds: Vec<DapCompoundView>,
    /// The remembered configuration name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<String>,
    /// The watch expressions, persisted per project.
    pub watches: Vec<String>,
    /// The persisted breakpoints (with verification state where a session ran).
    pub breakpoints: Vec<DapBreakpointView>,
    /// The adapter path overrides.
    pub adapter_overrides: Vec<DapAdapterOverrideView>,
    /// The exception filters remembered for the next session (DAP filter ids).
    pub exception_filters: Vec<String>,
    /// The remembered per-filter conditions (DAP 1.60 `filterOptions`), only for enabled ids.
    #[serde(default)]
    pub exception_filter_options: Vec<DapExceptionFilterOption>,
    /// The function breakpoints remembered for the next session.
    pub function_breakpoints: Vec<DapFunctionBreakpointView>,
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
    /// The compound launch configurations (schema revision 45); every referenced name must exist in
    /// `launch_configs`.
    #[serde(default)]
    pub compounds: Vec<DapCompoundView>,
    /// The remembered configuration name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<String>,
    /// The watch expressions.
    pub watches: Vec<String>,
    /// The persisted breakpoints, one entry per source.
    pub breakpoints: Vec<DapBreakpointsRequest>,
    /// The adapter path overrides.
    pub adapter_overrides: Vec<DapAdapterOverrideView>,
    /// The exception filters to remember for the next session.
    #[serde(default)]
    pub exception_filters: Vec<String>,
    /// The exception filter conditions to remember for the next session (must name an enabled id).
    #[serde(default)]
    pub exception_filter_options: Vec<DapExceptionFilterOption>,
    /// The function breakpoints to remember for the next session.
    #[serde(default)]
    pub function_breakpoints: Vec<DapFunctionBreakpointInput>,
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
    /// The adapter accepts `setVariable` (the variable view is editable).
    pub set_variable: bool,
    /// Conditional breakpoints are supported.
    pub conditional_breakpoints: bool,
    /// Hit-count breakpoints are supported.
    pub hit_conditional_breakpoints: bool,
    /// Log points are supported.
    pub log_points: bool,
    /// Inline values are supported (`supportsInlineValues`; the source pane can show values inline).
    pub inline_values: bool,
    /// Function breakpoints are supported (the function breakpoint table is live).
    pub function_breakpoints: bool,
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
    /// The compound this session is a member of, when it was started by `POST /v1/dap/compounds/start`
    /// (schema revision 45); absent for a session started on its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compound: Option<String>,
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
    /// The exception filters to enable for this session (DAP filter ids).
    #[serde(default)]
    pub exception_filters: Vec<String>,
    /// The exception filter conditions to send for this session (only the advertised ones are used).
    #[serde(default)]
    pub exception_filter_options: Vec<DapExceptionFilterOption>,
    /// The function breakpoints to set for this session.
    #[serde(default)]
    pub function_breakpoints: Vec<DapFunctionBreakpointInput>,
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

// ── compounds (schema revision 45) ──────────────────────────────────────────────────────────

/// `POST /v1/dap/compounds/start` request: start every configuration a stored compound names, as
/// one independent session per configuration.
///
/// The breakpoint/watch/filter state is the same for every member (it is the workspace's current
/// state); the adapter and launch arguments come from each stored configuration, which this request
/// cannot override.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapCompoundStartRequest {
    /// The trusted workspace whose stored compound is started.
    pub workspace: WorkspaceId,
    /// The stored compound's name.
    pub name: String,
    /// The initial breakpoint sets sent to every member session.
    #[serde(default)]
    pub breakpoints: Vec<DapBreakpointsRequest>,
    /// The initial watch expressions sent to every member session.
    #[serde(default)]
    pub watches: Vec<String>,
    /// The active file, for `${file}` substitution.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<RootRelativePath>,
    /// The exception filters to enable for every member session.
    #[serde(default)]
    pub exception_filters: Vec<String>,
    /// The exception filter conditions to send with those filters.
    #[serde(default)]
    pub exception_filter_options: Vec<DapExceptionFilterOption>,
    /// The function breakpoints to set for every member session.
    #[serde(default)]
    pub function_breakpoints: Vec<DapFunctionBreakpointInput>,
}

/// A typed reason one member of a compound did not start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapCompoundErrorView {
    /// The closed engine error code (the same vocabulary a start route uses).
    pub code: ErrorCode,
    /// The human-readable explanation (the per-member refusal).
    pub message: String,
}

/// What happened to one configuration a compound names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapCompoundConfigResultView {
    /// The stored configuration's name.
    pub configuration: String,
    /// The started session, when it started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<DapSessionId>,
    /// The typed refusal when this member did not start; absent on success.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<DapCompoundErrorView>,
}

/// `POST /v1/dap/compounds/start` response: one result per referenced configuration, in the
/// compound's declared order.
///
/// The route is a **batch**: a later member's failure never hides an earlier member's session, and
/// every member is attempted exactly once. A member that could not start carries its typed refusal
/// and its session id stays absent — the engine never reports a session it did not create.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapCompoundStartResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The compound that was started.
    pub compound: String,
    /// The per-configuration results, in declared order.
    pub results: Vec<DapCompoundConfigResultView>,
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

// ── gaps-dap-source: inline values and run-to-cursor ───────────────────────────────────────

/// `POST /v1/dap/sessions/{id}/inline_values` request.
///
/// The frame is the paused frame the source pane shows; `line` is its 1-based stopped line, which
/// anchors adapter values that carry no range of their own (a `variableLookup` or an
/// `evaluatableExpression`). The generation is the stop the caller read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapInlineValuesRequest {
    /// The paused frame.
    pub frame: i64,
    /// The 1-based stopped line the values anchor to.
    pub line: i64,
    /// The stop generation the caller read; a stale generation is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation: Option<u64>,
}

/// One inline value the source pane renders beside its line: the adapter's text, or the value the
/// adapter's expression resolved to through `evaluate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapInlineValueView {
    /// The 1-based line the value belongs to.
    pub line: i64,
    /// The end line of a multi-line range, when the adapter gave one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_line: Option<i64>,
    /// The rendered text (`items = [1, 2, 3]`, or an expression's result).
    pub text: String,
    /// The variable/expression name, when the value came from a lookup form.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// True when the engine resolved an adapter expression; false when the adapter rendered it.
    pub evaluated: bool,
}

/// `POST /v1/dap/sessions/{id}/inline_values` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapInlineValuesResponse {
    /// The frame the values belong to.
    pub frame: i64,
    /// The values, in the adapter's order.
    pub values: Vec<DapInlineValueView>,
    /// The stop generation at the moment of the request.
    pub generation: u64,
}

/// `POST /v1/dap/sessions/{id}/run_to_cursor` request.
///
/// The engine installs a **temporary** source breakpoint at `line`, continues the stopped thread,
/// and removes the point at the next stop. The temporary point is never persisted to `debug.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapRunToCursorRequest {
    /// The workspace-relative source.
    pub path: RootRelativePath,
    /// The 1-based target line.
    pub line: i64,
    /// The thread to continue; the last stop's thread when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<i64>,
    /// The stop generation the caller read; a stale generation is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation: Option<u64>,
    /// The source's digest at the moment the user asked; a changed file is refused as stale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_sha256: Option<String>,
}

/// `POST /v1/dap/sessions/{id}/run_to_cursor` response (the request was accepted and the thread is
/// running; the stop arrives as the ordinary `dap.stopped` event).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapRunToCursorResponse {
    /// The session.
    pub session: DapSessionId,
    /// The state after the continue (`running`).
    pub state: String,
    /// The source.
    pub path: RootRelativePath,
    /// The requested 1-based line.
    pub line: i64,
    /// The line the adapter verified for the temporary point (after relocation), when it verified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_line: Option<i64>,
    /// The stop generation at request time.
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
    /// The adapter's `sourceReference`, when the source is adapter-owned (generated/native code).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_reference: Option<i64>,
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

// ── phase B4b (schema revision 19): variables, exception/function breakpoints, launch import ─

/// `POST /v1/dap/sessions/{id}/variables` request: replace one variable's value.
///
/// The name is the adapter's own variable name and the value is an expression the **adapter**
/// evaluates (DAP semantics); the engine never evaluates anything. `generation` fences the write to
/// the stop the UI built the reference against.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapSetVariableRequest {
    /// The container reference (`scopes`/`variables`).
    pub reference: i64,
    /// The variable name inside that container.
    pub name: String,
    /// The new value expression.
    pub value: String,
    /// The stop generation the UI built the reference against (a stale one is a refresh).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation: Option<u64>,
}

/// `POST /v1/dap/sessions/{id}/variables` response: the adapter's projection of the new value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapSetVariableResponse {
    /// The container reference.
    pub reference: i64,
    /// The variable name.
    pub name: String,
    /// The adapter's rendered value after the write.
    pub value: String,
    /// The value's type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#type: Option<String>,
    /// The new expansion reference (0 is a leaf).
    pub variables_reference: i64,
    /// The stop generation.
    pub generation: u64,
}

/// One exception filter option (DAP 1.60+ `filterOptions`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapExceptionFilterOption {
    /// The filter id.
    pub filter: String,
    /// The filter's condition expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
}

/// `POST /v1/dap/sessions/{id}/exception_breakpoints` request.
///
/// Filters are adapter-advertised ids from the session's capabilities; an id the adapter did not
/// advertise is a typed `dap_config_invalid`, never forwarded blindly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapExceptionBreakpointsRequest {
    /// The enabled filter ids.
    pub filters: Vec<String>,
    /// Filter conditions, only when the adapter advertises `supportsExceptionFilterOptions`.
    #[serde(default)]
    pub filter_options: Vec<DapExceptionFilterOption>,
}

/// `POST /v1/dap/sessions/{id}/exception_breakpoints` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapExceptionBreakpointsResponse {
    /// The filters now enabled.
    pub filters: Vec<String>,
    /// The filter conditions now enabled.
    pub filter_options: Vec<DapExceptionFilterOption>,
    /// The stop generation.
    pub generation: u64,
}

/// One function breakpoint as the user requested it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapFunctionBreakpointInput {
    /// The function name (or adapter expression).
    pub name: String,
    /// The condition expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    /// The hit-count condition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit_condition: Option<String>,
}

/// One function breakpoint with its adapter verification state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapFunctionBreakpointView {
    /// The requested function name.
    pub name: String,
    /// The condition expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    /// The hit-count condition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit_condition: Option<String>,
    /// Whether the adapter verified it.
    pub verified: bool,
    /// The adapter's message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// The adapter's breakpoint id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapter_id: Option<i64>,
    /// The adapter's resolved line, when it reports one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<i64>,
}

/// `POST /v1/dap/sessions/{id}/function_breakpoints` request (the whole set: DAP replaces it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapFunctionBreakpointsRequest {
    /// The complete function breakpoint set.
    pub breakpoints: Vec<DapFunctionBreakpointInput>,
}

/// `POST /v1/dap/sessions/{id}/function_breakpoints` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapFunctionBreakpointsResponse {
    /// The breakpoints after adapter verification.
    pub breakpoints: Vec<DapFunctionBreakpointView>,
    /// The stop generation.
    pub generation: u64,
}

/// One launch.json file the import considered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapImportSourceView {
    /// The workspace-relative file (`.vscode/launch.json` / `.codedon/launch.json`).
    pub path: RootRelativePath,
    /// `vscode` or `codedon`.
    pub kind: String,
    /// Whether the file exists.
    pub present: bool,
    /// How many configurations it declared (0 when absent).
    pub configs: u32,
    /// How many compounds it declared (schema revision 45; 0 when absent).
    #[serde(default)]
    pub compounds: u32,
    /// Why the file could not be read/parsed, when that happened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// One configuration the import accepted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapImportedConfigView {
    /// The configuration name.
    pub name: String,
    /// The mapped registry adapter id.
    pub adapter: String,
    /// `launch`/`attach`.
    pub request: String,
    /// The adapter arguments (the original object minus name/type/request).
    pub config: Value,
    /// Which file it came from (`.vscode/launch.json` / `.codedon/launch.json`).
    pub source: String,
}

/// `POST /v1/dap/config/import` request: read and merge the workspace's launch.json files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapConfigImportRequest {
    /// The workspace whose files are imported.
    pub workspace: WorkspaceId,
}

/// `POST /v1/dap/config/import` response: the source report, the applied rows and the merged config.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapConfigImportResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// Every file considered, in `.vscode` then `.codedon` order.
    pub sources: Vec<DapImportSourceView>,
    /// Every configuration merged into the stored set (by name).
    pub imported: Vec<DapImportedConfigView>,
    /// Every compound merged into the stored set (by name); a compound whose references do not all
    /// resolve is reported in `skipped` instead (schema revision 45).
    #[serde(default)]
    pub compounds: Vec<DapImportedCompoundView>,
    /// Why a configuration was skipped, naming the file and configuration.
    pub skipped: Vec<String>,
    /// The merged per-workspace configuration (the picker's new truth).
    pub config: DapConfigResponse,
}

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
            compound: None,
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

    #[test]
    fn a_set_variable_request_round_trips_without_a_generation() {
        let request = DapSetVariableRequest {
            reference: 100,
            name: "items".into(),
            value: "[1]".into(),
            generation: None,
        };
        let json = serde_json::to_string(&request).expect("serialise");
        assert_eq!(json, r#"{"reference":100,"name":"items","value":"[1]"}"#);
        let parsed: DapSetVariableRequest = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, request);
    }

    #[test]
    fn an_exception_breakpoints_request_defaults_to_no_filter_options() {
        let parsed: DapExceptionBreakpointsRequest =
            serde_json::from_str(r#"{"filters":["uncaught"]}"#).expect("parse");
        assert_eq!(parsed.filters, vec!["uncaught"]);
        assert!(parsed.filter_options.is_empty());
    }

    #[test]
    fn an_import_report_round_trips_with_the_merged_config() {
        let response = DapConfigImportResponse {
            workspace: WorkspaceId::parse("ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("ws"),
            sources: vec![DapImportSourceView {
                path: RootRelativePath::parse(".vscode/launch.json").expect("path"),
                kind: "vscode".into(),
                present: false,
                configs: 0,
                compounds: 0,
                detail: Some("not found".into()),
            }],
            imported: Vec::new(),
            compounds: Vec::new(),
            skipped: vec![".vscode/launch.json: no configurations".into()],
            config: DapConfigResponse {
                workspace: WorkspaceId::parse("ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("ws"),
                launch_configs: Vec::new(),
                compounds: Vec::new(),
                last: None,
                watches: Vec::new(),
                breakpoints: Vec::new(),
                adapter_overrides: Vec::new(),
                exception_filters: Vec::new(),
                exception_filter_options: Vec::new(),
                function_breakpoints: Vec::new(),
                detected: Vec::new(),
            },
        };
        let json = serde_json::to_string(&response).expect("serialise");
        let parsed: DapConfigImportResponse = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, response);
    }

    #[test]
    fn a_compound_start_response_round_trips_with_per_member_results() {
        let response = DapCompoundStartResponse {
            workspace: WorkspaceId::parse("ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("ws"),
            compound: "Full stack".into(),
            results: vec![
                DapCompoundConfigResultView {
                    configuration: "Python: main.py".into(),
                    session: Some(session_id()),
                    error: None,
                },
                DapCompoundConfigResultView {
                    configuration: "C++: native".into(),
                    session: None,
                    error: Some(DapCompoundErrorView {
                        code: crate::error::ErrorCode::DapAdapterNotFound,
                        message: "no usable debug adapter".into(),
                    }),
                },
            ],
        };
        let json = serde_json::to_string(&response).expect("serialise");
        assert!(json.contains(r#""session":"dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6""#));
        assert!(json.contains(r#""code":"dap_adapter_not_found""#));
        let parsed: DapCompoundStartResponse = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, response);
    }

    #[test]
    fn a_process_page_keeps_unknown_architecture_absent_not_fabricated() {
        let response = DapProcessesResponse {
            processes: vec![
                DapProcessView {
                    pid: 4242,
                    name: "python.exe".into(),
                    arch: Some("x86_64".into()),
                },
                DapProcessView {
                    pid: 7,
                    name: "System".into(),
                    arch: None,
                },
            ],
            total: 2,
            truncated: false,
            note: Some("1 process exposed no readable executable image".into()),
        };
        let json = serde_json::to_string(&response).expect("serialise");
        assert!(json.contains(r#""pid":4242,"name":"python.exe","arch":"x86_64""#));
        // An unknown architecture is omitted, never guessed at the wire.
        let parsed: DapProcessesResponse = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, response);
        let bare: DapProcessesQuery =
            serde_json::from_str(r#"{"workspace":"ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6"}"#)
                .expect("query");
        assert_eq!(bare.filter, None);
        assert_eq!(bare.limit, None);
    }
}
