//! The terminal-agent workflow wire types (schema revision 18, phase B8.8).
//!
//! The engine's `/v1/agents/*` surface grew the terminal-launch and review half of the old
//! product's agent story: the preset catalogue, the MCP wiring snapshot and config writer, the
//! review snapshot and the per-hunk accept/revert (sharing `codedon_api::git`'s hunk types and
//! attribution fields), the adapter install pins, the persisted history/resume rows and the
//! receipt-bridge draft.
//!
//! Three honesty rules are part of the *shape*, not prose in the UI:
//!
//! * **nothing here launches an agent.** A preset row is data; the terminal launch is the PTY's
//!   business exactly as before (`PresetView.detected` says whether the CLI exists, nothing more).
//! * **global configuration is never written.** The MCP response marks every project file
//!   `written:true` and every user-level file `written:false`; the config route refuses a global
//!   scope with a typed error instead of quietly writing a home-directory file.
//! * **a receipt draft is a draft.** [`AgentReceiptDraftView.status`] is `draft` and
//!   [`AgentReceiptDraftView.verified`] is always false.
//!
//! Timestamps in the history rows are RFC 3339 strings (the same convention as the rest of the
//! contract); ids are the model's typed strings.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use codedon_model::{RootRelativePath, WorkspaceId};

use crate::agents::AgentEventView;
use crate::jobs::JobView;

// ── presets ────────────────────────────────────────────────────────────────────────────────────

/// Where one preset's CLI documents its MCP configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPresetMcpView {
    /// The CLI documents an MCP client (aider does not).
    pub supported: bool,
    /// `json_mcp_servers`, `opencode_json`, `toml`, `none` or `generic`.
    pub kind: String,
    /// `project`, `global`, `none` or `generic`.
    pub scope: String,
    /// The project-relative file written at project scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// The user-level file shown as a snippet (never written).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global_file: Option<String>,
    /// The launch-time injection flags the CLI documents.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub launch_args: Vec<String>,
    /// The honest note shown beside the row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// The documented resume path for one preset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPresetResumeView {
    /// `flag`, `subcommand` or `none`.
    pub mode: String,
    /// The argv the resume appends.
    pub argv: Vec<String>,
    /// The reason shown when no resume exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// One terminal preset row: the interactive CLI a tab launches (never the ACP adapter).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPresetView {
    /// The stable id (`claude`, `codex`, `opencode`, `gemini`, `aider`, `cursor-agent`, `omp`,
    /// `custom`).
    pub id: String,
    /// The display name.
    pub name: String,
    /// The program looked up on `PATH` (empty for `custom`).
    pub program: String,
    /// Whether the CLI was found on `PATH`; false rows stay listed with their reason.
    pub detected: bool,
    /// The resolved absolute shim path, when detected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The `<cli> --version` result, when it produced one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// True when the version probe timed out (no version is guessed).
    #[serde(default)]
    pub version_timeout: bool,
    /// The default argv after the program (empty: these CLIs are interactive TUIs).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args_default: Vec<String>,
    /// The documentation link.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub docs: String,
    /// True for an interactive TUI.
    pub tui: bool,
    /// The MCP configuration rule.
    pub mcp: AgentPresetMcpView,
    /// The resume rule.
    pub resume: AgentPresetResumeView,
    /// The **exact** fresh-launch argv the panel may run: program (or the detected absolute shim)
    /// plus the documented MCP injection when the project `.mcp.json` is actually wired. Empty for
    /// `custom` (the user types that argv). This is computed beside the file-existence check so the
    /// launcher never has to guess and never appends a flag the CLI does not document.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub launch_argv: Vec<String>,
    /// The project config file (workspace-relative) the launch injection would point at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_config_file: Option<String>,
    /// True only when that project file exists, parses, and carries the `codedon` server entry — the
    /// one condition under which the documented `--mcp-config <abs>` injection is appended.
    #[serde(default)]
    pub mcp_wired: bool,
}

/// `GET /v1/agents/presets` query (phase B8.2/B8.8 follow-up).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPresetsQuery {
    /// The workspace whose project MCP file decides the launch injection (optional).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<WorkspaceId>,
    /// Bypass the bounded detection cache and re-probe `PATH` (the Refresh button).
    #[serde(default)]
    pub refresh: bool,
}

/// The detection-cache metadata, so a cached row is never painted as a fresh probe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPresetDetectionView {
    /// True when the rows came from the bounded cache rather than this request's probe.
    pub cached: bool,
    /// The cache's age in milliseconds, when a cached snapshot was used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub age_ms: Option<u64>,
    /// The configured cache lifetime.
    pub ttl_ms: u64,
    /// True when the rows are older than the TTL (a failed refresh served the previous snapshot).
    #[serde(default)]
    pub stale: bool,
    /// The probe failure that forced a stale answer, when one happened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// `GET /v1/agents/presets` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPresetsResponse {
    /// The eight documented presets, in order.
    pub presets: Vec<AgentPresetView>,
    /// The detection cache state (fresh/cached/stale, never guessed).
    pub detection: AgentPresetDetectionView,
}

// ── MCP wiring ────────────────────────────────────────────────────────────────────────────────

/// The resolved codedon MCP server command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentMcpServerView {
    /// The executable.
    pub program: String,
    /// Its arguments.
    pub args: Vec<String>,
    /// The environment the server expects.
    pub env: BTreeMap<String, String>,
    /// Which layout resolved it (`installed` or `checkout`); never a promise that a CLI loaded it.
    pub source: String,
}

/// One rendered MCP snippet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentMcpSnippetView {
    /// The preset the snippet is for (`generic` for the generic form).
    pub preset: String,
    /// `json` or `toml`.
    pub format: String,
    /// `project`, `global` or `generic`.
    pub scope: String,
    /// The file the snippet belongs in (absent for the generic form).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The exact snippet text.
    pub content: String,
    /// True when the project writer may write this file (global snippets are never written).
    pub written: bool,
}

/// `GET /v1/agents/mcp` response: the resolved server plus every snippet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentMcpResponse {
    /// The server every snippet launches.
    pub server: AgentMcpServerView,
    /// The snippets, in preset order with the generic form last.
    pub snippets: Vec<AgentMcpSnippetView>,
}

// ── the config writer ────────────────────────────────────────────────────────────────────────

/// `POST /v1/agents/config` — the project-scope MCP config writer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentConfigRequest {
    /// The preset whose documented file is written.
    pub preset: String,
    /// The registered, trusted workspace.
    pub workspace: WorkspaceId,
    /// `project` (the only writable scope).
    #[serde(default = "default_project_scope")]
    pub scope: String,
    /// The audit token; must be `write` for a write and `snippet` for a read-only render.
    pub confirm: String,
    /// Replace an existing file (a `.bak-<UTC stamp>` copy is kept); false refuses with 409.
    #[serde(default)]
    pub overwrite: bool,
}

fn default_project_scope() -> String {
    "project".to_string()
}

/// `POST /v1/agents/config` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentConfigResponse {
    /// The preset.
    pub preset: String,
    /// The scope actually honoured (`project`; a global request is refused).
    pub scope: String,
    /// True when bytes were written; false means the snippet is returned unwritten.
    pub written: bool,
    /// The file path (`None` for a snippet-only answer).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The backup path when an existing file was replaced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup: Option<String>,
    /// True when an existing config was read and merged (other servers preserved).
    #[serde(default)]
    pub merged: bool,
    /// True when the codedon entry already matched.
    #[serde(default)]
    pub unchanged: bool,
    /// The exact content written (or the snippet when `written:false`).
    pub content: String,
    /// `json` or `toml`.
    pub format: String,
    /// The honest note (global-only, generic, …), when one applies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

// ── review ──────────────────────────────────────────────────────────────────────────────────

/// `GET /v1/agents/review` query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentReviewQuery {
    /// The registered workspace.
    pub workspace: WorkspaceId,
}

/// The snapshot's summary line (`N files changed · +A / -D`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentReviewSummaryView {
    /// The checked-out branch; absent on a detached HEAD.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Every changed path.
    pub total: u64,
    /// The staged subset.
    pub staged: u64,
    /// The unstaged subset.
    pub unstaged: u64,
    /// Added lines across the whole diff.
    pub insertions: u64,
    /// Removed lines across the whole diff.
    pub deletions: u64,
    /// The project's detected check command, when it has one (`cargo check`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check_hint: Option<String>,
}

/// One changed file in the review snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentReviewRowView {
    /// The current path.
    pub path: RootRelativePath,
    /// The old path for a rename/copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_path: Option<RootRelativePath>,
    /// The change kind (`modified`, `added`, `deleted`, `renamed`, `untracked`, `unmerged`, …).
    pub status: String,
    /// True for the index side.
    pub staged: bool,
    /// Added line count.
    pub added: u64,
    /// Removed line count.
    pub removed: u64,
    /// The attributed agent session, when the heuristic links one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_session: Option<String>,
    /// `confirmed` or `likely` (the heuristic's confidence, never proof).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_session_confidence: Option<String>,
    /// What the link is based on (`fs_write`, `tool_call`, `turn_activity`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_session_source: Option<String>,
}

/// `GET /v1/agents/review` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentReviewResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The summary line.
    pub summary: AgentReviewSummaryView,
    /// The changed paths (bounded; `truncated` says what was cut).
    pub rows: Vec<AgentReviewRowView>,
    /// The number of paths before the cap.
    pub total_rows: u64,
    /// True when the row cap cut the listing.
    pub truncated: bool,
    /// The fixed attribution note (the reference product's wording).
    pub attribution_note: String,
    /// When the snapshot was made.
    pub generated_at: String,
}

// ── adapters ───────────────────────────────────────────────────────────────────────────────

/// One pinned ACP adapter row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentAdapterView {
    /// The adapter id.
    pub id: String,
    /// The display name.
    pub name: String,
    /// The npm package.
    pub package: String,
    /// The exact pin (`@zed-industries/claude-code-acp@0.16.2`).
    pub pin: String,
    /// Whether the binary is on `PATH` or in the install directory.
    pub installed: bool,
    /// The resolved binary path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The `<bin> --version` result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The install hint.
    pub install_hint: String,
    /// The documentation link.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub docs: String,
}

/// `GET /v1/agents/adapters` query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentAdaptersQuery {
    /// The workspace whose `tools/acp` install directory is probed (optional).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<WorkspaceId>,
}

/// `GET /v1/agents/adapters` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentAdaptersResponse {
    /// The two pinned adapters.
    pub adapters: Vec<AgentAdapterView>,
    /// Whether npm is available for installs.
    pub npm: bool,
    /// Where installs go (`<workspace>/tools/acp`).
    pub install_dir: String,
    /// The fixed note that installing is the agent's package, not codedon's.
    pub note: String,
}

/// `POST /v1/agents/adapters/install`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentInstallRequest {
    /// The pinned adapter id.
    pub adapter: String,
    /// The workspace the install directory belongs to (trusted).
    pub workspace: WorkspaceId,
}

/// `POST /v1/agents/adapters/install` response — a **durable job**, not the install's outcome.
///
/// The request is accepted only after the pinned argv is validated (the adapter id is pinned, the
/// binary is not already installed, npm resolves); the npm run itself is a B3 command job the caller
/// polls at `/v1/jobs/{id}`. Its stdout/stderr is the job log, cancellation is `POST /v1/jobs/{id}/cancel`
/// and a retry is `POST /v1/jobs/{id}/retry` — the same machinery every other durable action uses.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentInstallResponse {
    /// The adapter id.
    pub adapter: String,
    /// The durable job row (queued at the moment of the answer).
    pub job: JobView,
    /// The exact argv the job runs (`npm` program first).
    pub command: Vec<String>,
    /// Where the pinned package is installed (`<workspace>/tools/acp`).
    pub install_dir: String,
    /// True when npm was resolved at submit time.
    pub npm: bool,
    /// The honest note: the agent vendor's package runs with the user's privileges.
    pub note: String,
}

// ── history and resume ──────────────────────────────────────────────────────────────────────

/// `GET /v1/agents/history` query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentHistoryQuery {
    /// Limit to one workspace, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<WorkspaceId>,
    /// The maximum rows (1–200; the default 50).
    #[serde(default = "default_history_limit")]
    pub limit: u32,
}

fn default_history_limit() -> u32 {
    50
}

/// One persisted session row on the History rail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentHistoryRowView {
    /// `sess-…`.
    pub session: String,
    /// The owning workspace, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// The harness id.
    pub harness: String,
    /// The resolved adapter identity.
    pub adapter: String,
    /// The policy string.
    pub policy: String,
    /// The trusted root.
    pub root: String,
    /// The last observed state.
    pub state: String,
    /// When created (RFC 3339).
    pub created_at: String,
    /// When last observed (RFC 3339).
    pub updated_at: String,
    /// The process exit code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// How many turns the engine persisted.
    pub turns: u64,
    /// The last settled turn's stop reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_stop: Option<String>,
    /// The adapter's session id (needed for `session/load`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp_session: Option<String>,
    /// True when the session is live in this engine process.
    pub live: bool,
    /// True when a resume can be attempted (`acp_session` present and the adapter advertises load).
    pub resumable: bool,
}

/// `GET /v1/agents/history` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentHistoryResponse {
    /// The rows, newest first.
    pub rows: Vec<AgentHistoryRowView>,
    /// How many of the rows are live sessions.
    pub live: u64,
}

/// `GET /v1/agents/sessions/{id}/history` response — the persisted transcript rows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentSessionHistoryResponse {
    /// The session id.
    pub session: String,
    /// The retained transcript rows (bounded; newest kept).
    pub events: Vec<AgentEventView>,
    /// True when the read cap cut older rows.
    pub truncated: bool,
    /// True when the session is live in this engine process.
    pub live: bool,
}

/// `POST /v1/agents/sessions/{id}/resume` — start a fresh session against a persisted adapter id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentHistoryResumeRequest {
    /// `load` (the default) or `resume`. `replay` is refused: prompt texts are never persisted.
    #[serde(default = "default_resume_mode")]
    pub mode: String,
    /// Use a staged copy (defaults to the history row's sandbox).
    #[serde(default)]
    pub staged: Option<bool>,
}

fn default_resume_mode() -> String {
    "load".to_string()
}

// ── receipt bridge ─────────────────────────────────────────────────────────────────────────

/// `POST /v1/agents/receipt-draft` — the receipt-bridge draft over an exited terminal session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentReceiptDraftRequest {
    /// The registered workspace.
    pub workspace: WorkspaceId,
    /// The command line the tab recorded.
    pub command: String,
    /// The working directory (defaults to the workspace root).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// The process exit code.
    pub exit_code: i32,
    /// The captured output (bounded by the engine before hashing).
    #[serde(default)]
    pub output: String,
    /// When the session started (RFC 3339), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    /// When the session ended (RFC 3339), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<String>,
}

/// The draft the Receipts surface can copy or discard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentReceiptDraftView {
    /// Always `draft`.
    pub status: String,
    /// Always false: nothing verifies a draft.
    pub verified: bool,
    /// The command line.
    pub command: String,
    /// The working directory.
    pub cwd: String,
    /// The process exit code.
    pub exit_code: i32,
    /// SHA-256 of the captured output bytes.
    pub output_sha256: String,
    /// The captured byte count.
    pub output_bytes: u64,
    /// True when the capture was cut at the draft cap.
    pub output_truncated: bool,
    /// When the session started, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    /// When the session ended, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<String>,
    /// The fixed note the UI shows.
    pub note: String,
}

/// `POST /v1/agents/receipt-draft` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentReceiptDraftResponse {
    /// The draft.
    pub draft: AgentReceiptDraftView,
}
