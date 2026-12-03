//! `/v1/jobs`, `/v1/checks`, `/v1/workflows` and `/v1/stages` wire types (schema revision 10,
//! phase B3).
//!
//! These are the four B3 surfaces. Three rules shape them:
//!
//! * **argv is always redacted** on the wire (`JobView.argv` is the stored, masked list); the raw
//!   argv is never returned and retry is refused when a value was masked.
//! * **the tier/probe is a measured fact**: a stage's `tier`, `probe.rows` and `limitations` are
//!   what the engine observed, so the UI can print "network is open" instead of a badge.
//! * **a run receipt is not a claim**: `WorkflowRunView.receipt_path` names the file; the verdict
//!   engine (`codedon-receipt`) is never involved (A6).

use serde::{Deserialize, Serialize};

use codedon_model::FileDiff;

// ── jobs ────────────────────────────────────────────────────────────────────────────────────

/// `GET /v1/jobs` query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobListQuery {
    /// `all` or one of the six phases.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// Filter by kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Page size (1–500, default 100).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// Cursor: return rows created strictly before this job id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

/// One job row. `argv` is the **redacted** stored list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobView {
    /// The job id (`job-…`).
    pub id: String,
    /// The owning workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// The kind (`check`, `task`, `workflow`, `native`, …).
    pub kind: String,
    /// A display label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The phase (`queued|running|succeeded|failed|cancelled|interrupted`).
    pub phase: String,
    /// The persisted cancellation flag ("cancelling…" in the UI).
    pub cancel_requested: bool,
    /// The stored (redacted) argv.
    pub argv: Vec<String>,
    /// True when a value was masked.
    pub argv_redacted: bool,
    /// The cwd root label (`workspace:<id>`), never an absolute path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// The environment **names** (values are never stored or returned).
    #[serde(default)]
    pub env_names: Vec<String>,
    /// When accepted.
    pub created_at: String,
    /// When a slot was claimed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    /// When it settled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    /// Elapsed milliseconds, when it started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// The leader's exit code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// The one-line error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The result JSON (`exit_code`, `timed_out`, `interrupted`, `limits`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    /// Whether the job may be retried.
    pub retryable: bool,
    /// Why it may not, when it may not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_refusal: Option<String>,
    /// The job this one was retried from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retried_from: Option<String>,
    /// The log metadata.
    pub log: JobLogMetaView,
    /// What the process guard actually applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<JobLimitsView>,
}

/// A job's log file metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobLogMetaView {
    /// The log file path (absolute, engine-owned).
    pub path: String,
    /// Bytes written.
    pub bytes: u64,
    /// Whether the log crossed its 500 KB cap (the file carries the marker).
    pub truncated: bool,
}

/// The limits a job's guard applied (never claims).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobLimitsView {
    /// Kill-on-close was applied.
    pub kill_on_close: bool,
    /// The working-set cap, when applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_set_bytes: Option<u64>,
    /// True when the OS may have missed a descendant in the assignment race.
    pub assignment_race: bool,
    /// Sentences naming what was **not** applied.
    pub limitations: Vec<String>,
}

/// `GET /v1/jobs` response (newest first).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobListResponse {
    /// The rows.
    pub jobs: Vec<JobView>,
    /// The cursor for the next page, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_after: Option<String>,
}

/// `POST /v1/jobs/{id}/cancel` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobCancelResponse {
    /// The job.
    pub job: String,
    /// The phase at the time of the request.
    pub phase: String,
    /// The persisted flag (always `true` on a 202).
    pub cancel_requested: bool,
}

/// `POST /v1/jobs/{id}/retry` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobRetryResponse {
    /// The new job.
    pub job: String,
    /// The job it was retried from.
    pub retried_from: String,
}

/// `GET /v1/jobs/{id}/log` query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobLogQuery {
    /// Byte offset (default 0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<u64>,
    /// Maximum bytes (1–262144, default 65536).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<u32>,
    /// A bounded tail instead of an offset chunk (1–1000 lines).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<u32>,
}

/// One log chunk or tail. The text is already control-escaped; the client never interprets ANSI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobLogChunk {
    /// The chunk/tail text.
    pub data: String,
    /// The byte offset after this chunk (for the next poll).
    pub next_offset: u64,
    /// True when the next offset is the end of the file.
    pub eof: bool,
    /// Whether the file was truncated at its cap.
    pub truncated: bool,
    /// Total bytes in the file.
    pub bytes: u64,
    /// How many lines the text holds.
    pub lines: u32,
}

// ── checks ─────────────────────────────────────────────────────────────────────────────────

/// `POST /v1/checks` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckRequest {
    /// The registered root id.
    pub root: String,
    /// `check|test|clippy` (default `check`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// A workspace-relative directory under `root` to run in (default: the root).
    ///
    /// The Projects activity's **Test** action passes the project's directory so `cargo test`
    /// runs in the project rather than at the workspace root. The engine confines the path below
    /// the registered workspace root (absolute, `..` and symlink-escaping paths are typed
    /// refusals); a directory with no `Cargo.toml` answers `check_not_cargo`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The package filter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    /// The wall clock (1–600 s, default 600).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_s: Option<u64>,
    /// Bypass the 30 s cache.
    #[serde(default)]
    pub refresh: bool,
}

/// `POST /v1/checks` response (202).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckStartResponse {
    /// `check-…`.
    pub check: String,
    /// The job that runs it.
    pub job: String,
}

/// `GET /v1/checks` query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckListQuery {
    /// The root filter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    /// Page size (1–100).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// `GET /v1/checks` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckListResponse {
    /// The records, newest first.
    pub checks: Vec<CheckResultView>,
}

/// `check-result/1` on the wire.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckResultView {
    /// Always `check-result/1`.
    pub schema: String,
    /// `check-…`.
    pub id: String,
    /// `check|test|clippy`.
    pub kind: String,
    /// `pass|fail|error`.
    pub status: String,
    /// The cargo exit code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// How long it took.
    pub duration_ms: u64,
    /// The diagnostics, 1-based.
    pub diagnostics: Vec<CheckDiagnosticView>,
    /// The summary counters.
    pub summary: CheckSummaryView,
    /// SHA-256 of the captured output.
    pub output_sha256: String,
    /// The bounded output tail.
    pub output_tail: String,
    /// Whether the capture hit its cap.
    pub truncated: bool,
    /// The wall-clock cap.
    pub timeout_s: u64,
    /// Whether it came from the cache.
    pub cached: bool,
    /// The redacted argv.
    pub command_args: Vec<String>,
    /// The cwd, root-relative.
    pub cwd: String,
    /// When it finished.
    pub finished_at: String,
}

/// One check diagnostic (1-based, the Problems panel's contract).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckDiagnosticView {
    /// Root-relative path with forward slashes.
    pub path: String,
    /// 1-based line.
    pub line: u32,
    /// 1-based column.
    pub column: u32,
    /// 1-based end line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_line: Option<u32>,
    /// 1-based end column.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_column: Option<u32>,
    /// `error|warning|note|help`.
    pub level: String,
    /// The one-line message.
    pub message: String,
    /// The rustc code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

/// The check summary counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckSummaryView {
    /// Errors.
    pub errors: u32,
    /// Warnings.
    pub warnings: u32,
    /// Whether the build/test ran to the end.
    pub ran: bool,
}

// ── workflows ──────────────────────────────────────────────────────────────────────────────

/// One workflow definition row (valid or invalid, with every error).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowDefinitionView {
    /// The definition id.
    pub id: String,
    /// The display name.
    pub name: String,
    /// The description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Where it was loaded from (`bundle|data-dir|workspace`).
    pub source: String,
    /// Whether it loaded.
    pub valid: bool,
    /// Every validation error.
    #[serde(default)]
    pub errors: Vec<WorkflowDefinitionErrorView>,
    /// The SHA-256 of the canonical definition (present when valid).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub definition_sha256: Option<String>,
    /// The typed inputs.
    #[serde(default)]
    pub inputs: Vec<WorkflowInputView>,
    /// The steps in topological order.
    #[serde(default)]
    pub steps: Vec<WorkflowStepView>,
    /// The declared outputs.
    #[serde(default)]
    pub outputs: Vec<WorkflowOutputView>,
    /// The pre-run confirmation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

/// One validation error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowDefinitionErrorView {
    /// The stable code.
    pub code: String,
    /// The step, when about one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    /// The sentence.
    pub message: String,
}

/// One workflow input.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowInputView {
    /// The input id.
    pub id: String,
    /// `root|string|bool|choice|number`.
    #[serde(rename = "type")]
    pub input_type: String,
    /// Whether it is required.
    pub required: bool,
    /// The allowed values for `choice`.
    #[serde(default)]
    pub choices: Vec<String>,
}

/// One workflow step (the timeline's row).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowStepView {
    /// The step id.
    pub id: String,
    /// `command|tool|route|notify|check|gate`.
    pub kind: String,
    /// The display label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The DAG dependencies.
    pub needs: Vec<String>,
    /// Whether a failure is a skip.
    pub optional: bool,
    /// `safe|restart`.
    pub resume: String,
    /// The timeout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_s: Option<u64>,
}

/// One declared output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowOutputView {
    /// The output id.
    pub id: String,
    /// The path.
    pub path: String,
    /// The label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// `GET /v1/workflows` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowDefinitionsResponse {
    /// The definitions.
    pub definitions: Vec<WorkflowDefinitionView>,
}

/// `POST /v1/workflows/{id}/run` request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowRunRequest {
    /// The registered root id (for the `root` input and the run directory).
    pub root: String,
    /// The typed inputs (validated against the definition).
    #[serde(default)]
    pub inputs: serde_json::Map<String, serde_json::Value>,
    /// Start even when the definition has a `confirm` block (the UI showed the dialog).
    #[serde(default)]
    pub confirmed: bool,
}

/// One step's run state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowStepRunView {
    /// The step id.
    pub id: String,
    /// `pending|running|awaiting_gate|succeeded|failed|skipped|cancelled|interrupted`.
    pub status: String,
    /// When it started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    /// When it settled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    /// The exit code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// The note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The produced artifacts.
    #[serde(default)]
    pub produces: Vec<String>,
    /// The bounded result JSON.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
}

/// One durable gate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowGateView {
    /// `gate-…`.
    pub id: String,
    /// The gate step.
    pub step: String,
    /// `pending|approved|denied|expired`.
    pub status: String,
    /// The prompt.
    pub prompt: String,
    /// The definition hash the decision is bound to.
    pub definition_sha256: String,
    /// The inputs hash.
    pub inputs_sha256: String,
    /// The nonce.
    pub nonce: String,
    /// When it expires.
    pub expires_at: String,
    /// When it was decided.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<String>,
    /// The deny reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The action hash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_sha256: Option<String>,
}

/// One workflow run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowRunView {
    /// `run-…`.
    pub id: String,
    /// The definition id.
    pub workflow: String,
    /// The definition hash.
    pub definition_sha256: String,
    /// `queued|running|awaiting_gate|succeeded|failed|cancelled|interrupted`.
    pub status: String,
    /// The run's inputs.
    pub inputs: serde_json::Value,
    /// When created.
    pub created_at: String,
    /// When started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    /// When finished.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    /// The native job.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
    /// The run this one resumed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resumed_from: Option<String>,
    /// The resume mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_mode: Option<String>,
    /// The terminal error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The steps.
    pub steps: Vec<WorkflowStepRunView>,
    /// The gates.
    #[serde(default)]
    pub gates: Vec<WorkflowGateView>,
    /// The receipt path, once written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt_path: Option<String>,
}

/// `POST /v1/workflows/{id}/run` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowRunResponse {
    /// The run.
    pub run: WorkflowRunView,
}

/// `GET /v1/workflows/runs` query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowRunsQuery {
    /// Filter by run status.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// Filter by definition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow: Option<String>,
    /// Page size (1–100).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// `GET /v1/workflows/runs` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowRunsResponse {
    /// The runs, newest first.
    pub runs: Vec<WorkflowRunView>,
}

/// `POST /v1/workflows/runs/{id}/gates/{gate}` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowGateDecisionRequest {
    /// Approve (`true`) or deny (`false`).
    pub approve: bool,
    /// The deny reason (required for a deny).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// `POST /v1/workflows/runs/{id}/resume` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowResumeRequest {
    /// Start a new run from the same inputs when resume is unsafe.
    #[serde(default)]
    pub restart: bool,
}

/// A resume refusal: the unsafe steps and the restart option.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowResumeUnsafeDetail {
    /// The steps that make a resume unsafe.
    pub unsafe_steps: Vec<WorkflowUnsafeStepView>,
    /// The honest alternative.
    pub restart: bool,
}

/// One step that makes a resume unsafe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowUnsafeStepView {
    /// The step id.
    pub id: String,
    /// Why.
    pub reason: String,
}

// ── stages (staged workspaces) ─────────────────────────────────────────────────────────────

/// `POST /v1/stages` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageCreateRequest {
    /// The registered root id.
    pub root: String,
    /// A user label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Keep the stage after its session ends.
    #[serde(default)]
    pub keep: bool,
}

/// One stage row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageView {
    /// `stage-…`.
    pub id: String,
    /// The owning workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// The root label (`workspace:<id>`).
    pub root: String,
    /// `git-worktree|copy`.
    pub kind: String,
    /// `ready|applying|stale|deleted`.
    pub status: String,
    /// Files in the stage tree.
    pub files: u64,
    /// Bytes in the stage tree.
    pub bytes: u64,
    /// Paths that differ from the root.
    pub changed: u64,
    /// `worktree|reflink|copy`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy_mode: Option<String>,
    /// A label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// When created.
    pub created_at: String,
    /// When last applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied_at: Option<String>,
    /// The measured tier.
    pub tier: String,
    /// The backend name.
    pub backend: String,
    /// What the backend cannot do (shown next to the badge).
    pub limitations: Vec<String>,
}

/// `GET /v1/stages` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageListResponse {
    /// The stages, newest first.
    pub stages: Vec<StageView>,
}

/// `GET /v1/stages/{id}/diff` query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageDiffQuery {
    /// Only these root-relative paths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paths: Option<String>,
}

/// `GET /v1/stages/{id}/diff` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageDiffResponse {
    /// The file diffs (the editor's `FileDiff` shape).
    pub files: Vec<FileDiff>,
    /// Whether the file list hit its 500 cap.
    pub files_truncated: bool,
    /// Whether any file's hunks hit the 2,000 cap.
    pub hunks_truncated: bool,
}

/// One path decision in an apply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageApplyDecision {
    /// The root-relative path.
    pub path: String,
    /// `accept|skip`.
    pub decision: String,
}

/// `POST /v1/stages/{id}/apply` request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageApplyRequest {
    /// Apply only these paths (empty means every changed path).
    #[serde(default)]
    pub paths: Vec<String>,
    /// Per-file accept/skip decisions.
    #[serde(default)]
    pub decisions: Vec<StageApplyDecision>,
}

/// `POST /v1/stages/{id}/apply` response: what was written.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageApplyResponse {
    /// The stage.
    pub stage: StageView,
    /// Paths written.
    pub applied: Vec<String>,
    /// Paths skipped because the root already matched.
    pub unchanged: Vec<String>,
    /// Paths deleted.
    pub deleted: Vec<String>,
    /// True when the root was left byte-identical (a refusal or a no-op apply).
    pub root_unchanged: bool,
}

/// `POST /v1/stages/{id}/probe` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageProbeResponse {
    /// The measured rows.
    pub rows: Vec<StageProbeRow>,
    /// The tier **derived from the rows**.
    pub tier: String,
    /// The backend.
    pub backend: String,
    /// What the backend can do.
    pub capabilities: StageCapabilities,
    /// What it cannot do.
    pub limitations: Vec<String>,
    /// When measured.
    pub measured_at: String,
}

/// One measured probe row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageProbeRow {
    /// `stage_write`, `outside_write_engine`, `outside_write_os`, `network`, `process_limit`,
    /// `memory_limit`.
    pub id: String,
    /// The expectation (`allow|deny|record|limited`).
    pub expected: String,
    /// What was observed.
    pub observed: String,
    /// Whether the row matched (a `record` row passes by being recorded).
    pub pass: bool,
    /// A sentence for the UI.
    pub detail: String,
}

/// What a stage backend can enforce (measured, not configured).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageCapabilities {
    /// The engine fs gate confines engine-mediated writes.
    pub fs: bool,
    /// Network is denied (never true in B3).
    pub network_denied: bool,
    /// OS process limits are applied.
    pub process_limits: bool,
}

/// `POST /v1/stages/{id}/discard` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageDiscardResponse {
    /// The stage id.
    pub stage: String,
    /// Always `false`: discard never touches the root.
    pub root_unchanged: bool,
}

/// `POST /v1/stages/{id}/refresh` response (copy stages only).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageRefreshResponse {
    /// Whether a refresh is supported for this stage kind.
    pub supported: bool,
    /// Why not, when unsupported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Paths edited in both the stage and the root.
    pub conflicts: Vec<String>,
    /// The updated stage.
    pub stage: StageView,
}

#[cfg(test)]
mod tests {
    use super::{CheckResultView, JobView, StageProbeRow, WorkflowGateView};

    #[test]
    fn a_job_view_omits_absent_optionals() {
        let view = JobView {
            id: "job-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string(),
            workspace: None,
            kind: "task".to_string(),
            label: None,
            phase: "running".to_string(),
            cancel_requested: false,
            argv: vec!["cargo".to_string(), "build".to_string()],
            argv_redacted: false,
            cwd: Some("workspace:test".to_string()),
            env_names: Vec::new(),
            created_at: "2026-12-02T11:41:42.123Z".to_string(),
            started_at: None,
            finished_at: None,
            duration_ms: None,
            exit_code: None,
            error: None,
            result: None,
            retryable: false,
            retry_refusal: None,
            retried_from: None,
            log: super::JobLogMetaView {
                path: "logs/jobs/job.log".to_string(),
                bytes: 0,
                truncated: false,
            },
            limits: None,
        };
        let json = serde_json::to_string(&view).expect("serialise");
        assert!(!json.contains("\"workspace\""));
        assert!(json.contains("\"cancel_requested\":false"));
        let parsed: JobView = serde_json::from_str(&json).expect("deserialise");
        assert_eq!(parsed, view);
    }

    #[test]
    fn a_gate_binding_is_on_the_wire() {
        let gate = WorkflowGateView {
            id: "gate-1".to_string(),
            step: "review".to_string(),
            status: "pending".to_string(),
            prompt: "Review".to_string(),
            definition_sha256: "a".repeat(64),
            inputs_sha256: "b".repeat(64),
            nonce: "n".to_string(),
            expires_at: "2026-12-03T11:41:42.123Z".to_string(),
            decided_at: None,
            note: None,
            action_sha256: None,
        };
        let json = serde_json::to_string(&gate).expect("serialise");
        assert!(json.contains("definition_sha256"));
        assert!(json.contains("inputs_sha256"));
        assert!(!json.contains("decided_at"));
    }

    #[test]
    fn probe_rows_keep_expected_observed_and_pass() {
        let row = StageProbeRow {
            id: "process_limit".to_string(),
            expected: "record".to_string(),
            observed: "record".to_string(),
            pass: true,
            detail: "not applied at t2".to_string(),
        };
        let json = serde_json::to_string(&row).expect("serialise");
        let parsed: StageProbeRow = serde_json::from_str(&json).expect("deserialise");
        assert_eq!(parsed, row);
        // Unknown fields fail closed.
        assert!(serde_json::from_str::<StageProbeRow>(
            r#"{"id":"x","expected":"deny","observed":"deny","pass":true,"detail":"d","extra":1}"#
        )
        .is_err());
    }

    #[test]
    fn a_check_result_round_trips() {
        let view = CheckResultView {
            schema: "check-result/1".to_string(),
            id: "check-1".to_string(),
            kind: "check".to_string(),
            status: "pass".to_string(),
            exit_code: Some(0),
            duration_ms: 1,
            diagnostics: Vec::new(),
            summary: super::CheckSummaryView {
                errors: 0,
                warnings: 0,
                ran: true,
            },
            output_sha256: "0".repeat(64),
            output_tail: String::new(),
            truncated: false,
            timeout_s: 600,
            cached: false,
            command_args: vec!["cargo".to_string(), "check".to_string()],
            cwd: ".".to_string(),
            finished_at: "2026-12-02T11:41:42.123Z".to_string(),
        };
        let json = serde_json::to_string(&view).expect("serialise");
        let parsed: CheckResultView = serde_json::from_str(&json).expect("deserialise");
        assert_eq!(parsed, view);
    }
}
