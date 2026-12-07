//! Agent wire types (schema revision 6, scaffold step 10).
//!
//! The engine's `/v1/agents/*` surface. The machine itself lives in `codedon-agents`; this module is
//! only the wire projection the shell and the MCP server speak. Two deliberate properties:
//!
//! * **the queue block is engine truth**, never a client cache: every response carries the full
//!   row list, and `agent.queue_*` events carry the same block;
//! * **the tier is a measured fact**: `sandbox`, `tier`, `limits` and `probe` rows are what the
//!   engine observed, so the UI can paint "network is open at this tier" instead of a badge.
//!
//! Timestamps are RFC 3339 strings (the same convention as the rest of the contract); ids are the
//! model's typed strings.

use serde::{Deserialize, Serialize};

/// Accept a JSON number for a u64 field (serde's default is fine; this wrapper keeps the wire
/// shape explicit for the generated projection).
pub(crate) fn deserialize_u64<'de, D>(deserializer: D) -> Result<u64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    u64::deserialize(deserializer)
}

use codedon_model::{
    AgentPolicy, AgentSessionState, QueuePhase, QueueState, SandboxTier, TurnStopReason,
};

/// One session row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentSessionView {
    /// `sess-…`.
    pub id: String,
    /// The owning workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// The harness id (`claude-code`, `dsh`, …).
    pub harness: String,
    /// The resolved adapter identity.
    pub adapter: String,
    /// The adapter's working directory (the stage tree for a staged session).
    pub cwd: String,
    /// The trusted workspace root.
    pub root: String,
    /// The policy.
    pub policy: AgentPolicy,
    /// `none` or `staged:<stage-id>`.
    pub sandbox: String,
    /// The derived sandbox tier.
    pub tier: SandboxTier,
    /// The session state.
    pub state: AgentSessionState,
    /// The adapter's own session id, once created.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp_session: Option<String>,
    /// The process exit code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// The exit reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_reason: Option<String>,
    /// When created.
    pub created_at: String,
    /// When it last changed.
    pub updated_at: String,
    /// When the adapter last did something.
    pub last_activity: String,
    /// The resume mode used (`load` | `resume` | `replay`), when resuming.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_mode: Option<String>,
    /// The selected model, when the harness declared one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The selected reasoning effort, when the harness declared one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    /// The worktree branch when the session is worktree-isolated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_branch: Option<String>,
    /// The active turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<AgentTurnView>,
    /// The queue block (engine rows; the composer's truth).
    pub queue: AgentQueueView,
    /// Pending permission cards, in arrival order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_permissions: Vec<AgentPermissionView>,
    /// What the process guard applied (and did not apply).
    pub limits: AgentAppliedLimits,
}

/// The active turn's wire shape.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentTurnView {
    /// `turn-<n>`.
    pub id: String,
    /// The per-session sequence.
    pub seq: u64,
    /// When it started.
    pub started_at: String,
    /// The normalised stop reason, once settled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_reason: Option<TurnStopReason>,
    /// True when the user asked to cancel.
    pub cancel_requested: bool,
}

/// The queue block carried by the session view and the queue routes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentQueueView {
    /// The rows, FIFO order.
    pub items: Vec<AgentQueueItemView>,
    /// Total rows including `sent` history.
    pub count: u64,
    /// `queued` rows.
    pub queued: u64,
    /// `failed` rows.
    pub failed: u64,
    /// `sent` history rows.
    pub sent: u64,
    /// The unsent cap.
    pub max: u64,
    /// The drain phase.
    pub phase: QueuePhase,
    /// Why the drain is halted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub halted_reason: Option<String>,
}

/// One queue row (bounded previews — a 32 000-char prompt is never copied whole).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentQueueItemView {
    /// `qt-…`.
    pub id: String,
    /// A bounded text preview.
    pub text: String,
    /// The full text length in characters.
    pub chars: usize,
    /// The FIFO slot.
    pub position: u64,
    /// The delivery state.
    pub state: QueueState,
    /// Attempts so far.
    pub attempts: u32,
    /// The next attempt time, when waiting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_attempt: Option<String>,
    /// The remaining backoff in milliseconds.
    pub retry_after_ms: u64,
    /// The bounded failure sentence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Creation time.
    pub created_at: String,
    /// Last update time.
    pub updated_at: String,
}

/// A pending permission card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPermissionView {
    /// `pm-<n>`.
    pub request_id: String,
    /// The tool category (`read` | `write` | `exec` | `network` | `other`).
    pub category: String,
    /// Whether every named location is inside the session folder.
    pub inside_cwd: bool,
    /// The adapter's tool kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_kind: Option<String>,
    /// The adapter's tool title.
    pub tool_title: String,
    /// The absolute locations the tool named.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locations: Vec<String>,
    /// The options the adapter offered (the engine picks by kind, never by name).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<AgentPermissionOptionView>,
    /// When it arrived.
    pub at: String,
}

/// One adapter-offered permission option.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPermissionOptionView {
    /// The adapter's opaque option id.
    pub option_id: String,
    /// The human label.
    pub name: String,
    /// The option kind (`allow_once`, `allow_always`, `reject_once`, `reject_always`).
    pub kind: String,
}

/// What the process guard applied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentAppliedLimits {
    /// The requested process count, when applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_process_limit: Option<u32>,
    /// The requested job memory, when applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_memory_bytes: Option<u64>,
    /// The requested per-process CPU seconds, when applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub per_process_cpu_seconds: Option<u64>,
    /// The applied working-set cap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_set_bytes: Option<u64>,
    /// True when kill-on-job-close was applied.
    pub kill_on_close: bool,
    /// What was requested but **not** applied (shown next to the tier badge).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub limitations: Vec<String>,
}

/// The list response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentSessionsResponse {
    /// The sessions.
    pub sessions: Vec<AgentSessionView>,
    /// The per-workspace cap.
    pub limit: u64,
}

/// `POST /v1/agents/sessions`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentStartRequest {
    /// The harness id from the registry.
    pub harness: String,
    /// The owning workspace (must be registered and trusted).
    pub workspace: String,
    /// The policy.
    pub policy: AgentPolicy,
    /// Use a staged copy (the default for write sessions).
    #[serde(default = "default_true")]
    pub staged: bool,
    /// How to resume: `null` for a new session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<AgentResumeRequest>,
    /// The model to launch with, when the harness declares models.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The reasoning effort to launch with, when the harness declares efforts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    /// The isolation backend. Omitted keeps the `staged` flag's behaviour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isolation: Option<AgentIsolation>,
}

fn default_true() -> bool {
    true
}

/// The resume request (`load` / `resume` / `replay`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentResumeRequest {
    /// The mode.
    pub mode: AgentResumeMode,
    /// The adapter's previous session id (`load`/`resume`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp_session: Option<String>,
}

/// The per-session isolation backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentIsolation {
    /// A bounded copy of the workspace (the default when `staged` is true).
    Staged,
    /// A real git worktree on `codedon/agent/<session>`.
    Worktree,
}

/// The three resume modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentResumeMode {
    /// The adapter rehydrates the conversation (`session/load`).
    Load,
    /// The adapter persisted the session (`session/resume`).
    Resume,
    /// A fresh process with the recorded prompts as a context preamble.
    Replay,
}

/// `POST /v1/agents/sessions/{id}/prompts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPromptRequest {
    /// The prompt text.
    pub text: String,
    /// Queue the prompt when a turn is running.
    #[serde(default)]
    pub queue: bool,
    /// The idempotency key (the only dedupe v1 has).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
}

/// The prompt response: a turn id when sent, or the queued row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPromptResponse {
    /// The turn id when the prompt was sent immediately.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    /// The queued row when the prompt was queued.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queued: Option<AgentQueueItemView>,
    /// True when `request_id` matched an existing row.
    pub deduplicated: bool,
    /// The unsent count after the operation.
    pub unsent: u64,
}

/// One editable plan step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPlanStepView {
    /// Stable step id.
    pub id: String,
    /// The step text.
    pub text: String,
}

/// The plan lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentPlanStateView {
    /// Editable, not approved.
    Draft,
    /// Approved and runnable.
    Approved,
    /// Sent as a turn (or queued).
    Started,
}

/// One session's durable plan artifact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPlanView {
    /// The owning session.
    pub session: String,
    /// Monotonic revision; edits increment it.
    pub revision: u64,
    /// The plan title.
    pub title: String,
    /// The ordered steps.
    pub steps: Vec<AgentPlanStepView>,
    /// The lifecycle state.
    pub state: AgentPlanStateView,
    /// Creation timestamp.
    pub created_at: String,
    /// Last update timestamp.
    pub updated_at: String,
    /// Approval timestamp, when approved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_at: Option<String>,
    /// Start timestamp, when sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    /// The immediate turn id, when the prompt was sent immediately.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
}

/// `GET /v1/agents/sessions/{id}/plan`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPlanResponse {
    /// The plan; absent when the session has none yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<AgentPlanView>,
}

/// One step in a write request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPlanStepInput {
    /// Keep this step id when editing; absent creates a new step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The step text.
    pub text: String,
}

/// `PUT /v1/agents/sessions/{id}/plan`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPlanWriteRequest {
    /// The revision the editor loaded; required when the plan already exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_revision: Option<u64>,
    /// The plan title.
    pub title: String,
    /// The ordered steps.
    pub steps: Vec<AgentPlanStepInput>,
}

/// `POST /v1/agents/sessions/{id}/plan/approve`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPlanApproveRequest {
    /// The revision being approved.
    pub revision: u64,
}

/// `POST /v1/agents/sessions/{id}/plan/start`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPlanStartRequest {
    /// The approved revision.
    pub revision: u64,
    /// Queue the turn when a turn is already active.
    #[serde(default)]
    pub queue: bool,
}

/// `POST /v1/agents/sessions/{id}/plan/start` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPlanStartResponse {
    /// The plan after the start (state `started`).
    pub plan: AgentPlanView,
    /// The ordinary prompt outcome.
    pub prompt: AgentPromptResponse,
}

/// The queue response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentQueueResponse {
    /// The queue block.
    pub queue: AgentQueueView,
}

/// `PATCH /v1/agents/sessions/{id}/queue/{item}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentQueueEditRequest {
    /// The replacement text (≤32 000 chars).
    pub text: String,
}

/// The edit response (row plus the re-read queue block).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentQueueEditResponse {
    /// The edited row.
    pub item: AgentQueueItemView,
    /// The queue block.
    pub queue: AgentQueueView,
}

/// The remove response (the removed snapshot is the UI's undo token).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentQueueRemoveResponse {
    /// The removed row.
    pub removed: AgentQueueItemView,
    /// The removed row's position.
    pub position: u64,
    /// The queue block.
    pub queue: AgentQueueView,
}

/// `POST /v1/agents/sessions/{id}/queue/reorder`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentQueueReorderRequest {
    /// Exactly the queued ids, in the new order (a permutation).
    pub ids: Vec<String>,
}

/// The retry response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentQueueRetryResponse {
    /// True when the drain started.
    pub started: bool,
    /// The retried row.
    pub item: AgentQueueItemView,
    /// The queue block.
    pub queue: AgentQueueView,
}

/// The clear response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentQueueClearResponse {
    /// How many rows were removed.
    pub cleared: u64,
    /// The queue block.
    pub queue: AgentQueueView,
}

/// `POST /v1/agents/sessions/{id}/permissions`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPermissionAnswerRequest {
    /// The pending card id (`pm-<n>`).
    pub request_id: String,
    /// The decision (`allow_once`, `allow_always`, `deny`, `cancelled`).
    pub decision: AgentPermissionDecision,
}

/// The decision vocabulary the UI may send.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentPermissionDecision {
    /// Allow this action once.
    AllowOnce,
    /// Allow this action and remember the tool kind for the session.
    AllowAlways,
    /// Deny this action.
    Deny,
}

/// `GET /v1/agents/sessions/{id}/events?since=`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentEventsQuery {
    /// Return events with `seq > since` (default 0).
    #[serde(default)]
    pub since: u64,
}

/// One transcript event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentEventView {
    /// The monotonic sequence within the session.
    pub seq: u64,
    /// When it was emitted.
    pub ts: String,
    /// The event kind (`status` | `update` | `permission` | `error` | `tool` | `queue` | `turn`).
    pub kind: String,
    /// The payload (an ACP `session/update` verbatim for `update`).
    pub payload: serde_json::Value,
}

/// The events response with the cursor meta.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentEventsResponse {
    /// The events, ascending.
    pub events: Vec<AgentEventView>,
    /// The cursor meta.
    pub meta: AgentEventsMeta,
}

/// The cursor meta: what was dropped and whether the transcript is durable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentEventsMeta {
    /// How many events the ring evicted.
    pub dropped: u64,
    /// How many events were ever emitted.
    pub emitted: u64,
    /// The oldest retained sequence.
    pub first_seq: u64,
    /// The newest retained sequence.
    pub last_seq: u64,
    /// How many events this page holds.
    pub count: u64,
    /// True when the requested cursor fell out of the window (resynchronize).
    pub gap: bool,
    /// The last transcript-write failure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persist_error: Option<String>,
}

/// One permission answer bound to a tool call in a turn's evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentTurnPermissionView {
    /// The engine's permission record id (`pm-<n>`).
    pub request_id: String,
    /// The recorded decision (`allow_once`, `allow_always`, `deny`, `cancelled`, `unavailable`).
    pub decision: String,
    /// The SHA-256 of the policy that produced the decision.
    pub policy_sha256: String,
    /// The engine-minted nonce.
    pub nonce: String,
}

/// One tool call in a settled turn's evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentTurnToolCallView {
    /// The adapter's `toolCallId`.
    pub id: String,
    /// The adapter's tool kind, when it reported one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// The adapter's tool title.
    pub title: String,
    /// The final status (`pending`, `in_progress`, `completed`, `failed`).
    pub status: String,
    /// The absolute locations the call named.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locations: Vec<String>,
    /// SHA-256 of the adapter's raw arguments, when it exposed them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_input_sha256: Option<String>,
    /// The permission answered for this call, when one was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission: Option<AgentTurnPermissionView>,
}

/// The engine's evidence draft for the most recent settled turn (T4; never a verdict).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentTurnEvidenceView {
    /// The codedon session.
    pub session: String,
    /// The harness id.
    pub harness: String,
    /// The resolved adapter identity.
    pub adapter_version: String,
    /// The session policy.
    pub policy: String,
    /// The derived sandbox tier.
    pub tier: String,
    /// `turn-<n>`.
    pub turn_id: String,
    /// When the turn started.
    pub started_at: String,
    /// When the turn ended.
    pub ended_at: String,
    /// The normalised stop reason.
    pub stop_reason: String,
    /// The receipt evidence status (`passed` | `not_run` | `errored` | `unknown`).
    pub status: String,
    /// SHA-256 of the prompt text.
    pub prompt_sha256: String,
    /// The transcript path, relative to the workspace when possible.
    pub transcript_path: String,
    /// The transcript line count.
    #[serde(deserialize_with = "crate::agents::deserialize_u64")]
    pub transcript_lines: u64,
    /// SHA-256 of the transcript bytes.
    pub transcript_sha256: String,
    /// The tool calls the adapter reported.
    pub tool_calls: Vec<AgentTurnToolCallView>,
    /// Paths that changed during the turn (a heuristic, never proof).
    pub changed_paths: Vec<String>,
    /// Always `heuristic` for a session run as the user.
    pub attribution: String,
    /// The approved plan that started this exact turn, when there was one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<AgentTurnPlanView>,
}

/// The approved plan that started the evidenced turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentTurnPlanView {
    /// The approved revision.
    pub revision: u64,
    /// The plan title.
    pub title: String,
    /// The approved step texts.
    pub steps: Vec<String>,
    /// Approval timestamp.
    pub approved_at: String,
}

/// `GET /v1/agents/sessions/{id}/turn_evidence` — the latest settled turn, or `null`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentTurnEvidenceResponse {
    /// The evidence draft, when a settled turn exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<AgentTurnEvidenceView>,
}

/// `POST /v1/agents/sessions/{id}/policy_replay` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPolicyReplayRequest {
    /// The proposed policy (no session state changes).
    pub policy: AgentPolicy,
}

/// One settled action replayed against the proposed policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPolicyReplayItem {
    /// The adapter's `toolCallId`.
    pub tool_call_id: String,
    /// The tool title.
    pub title: String,
    /// The adapter's tool kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_kind: Option<String>,
    /// Derived category (`read|write|exec|network|other`).
    pub category: String,
    /// Whether every named location is inside the session cwd.
    pub inside_cwd: bool,
    /// The decision actually given, when one was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_decision: Option<String>,
    /// `allow|prompt|deny` under the proposed policy.
    pub proposed_route: String,
    /// The one-line policy reason.
    pub reason: String,
}

/// The replay result (dry-run; nothing is granted or stored).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPolicyReplayResponse {
    /// The proposed policy.
    pub policy: AgentPolicy,
    /// The settled actions, newest last.
    pub items: Vec<AgentPolicyReplayItem>,
    /// The honest note.
    pub note: String,
}

/// One changed file in a pre-turn checkpoint preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentCheckpointFileView {
    /// Root-relative path with forward slashes.
    pub path: String,
    /// `modified` or `deleted`.
    pub status: String,
    /// Lines added in the current file.
    #[serde(deserialize_with = "crate::agents::deserialize_u64")]
    pub insertions: u64,
    /// Lines removed from the checkpoint.
    #[serde(deserialize_with = "crate::agents::deserialize_u64")]
    pub deletions: u64,
}

/// `GET /v1/agents/sessions/{id}/turns/{turn}/checkpoint` — the bounded pre-turn preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentCheckpointPreviewResponse {
    /// False when no checkpoint was captured (e.g. a queued prompt or capture failure).
    pub available: bool,
    /// Files restored from the checkpoint (present before, changed/deleted after).
    pub files: Vec<AgentCheckpointFileView>,
    /// Files created after the checkpoint; undo keeps them in place.
    pub created: Vec<String>,
    /// True when the checkpoint itself hit a cap.
    pub truncated: bool,
    /// Files skipped at capture.
    #[serde(deserialize_with = "crate::agents::deserialize_u64")]
    pub skipped: u64,
    /// The honest one-line explanation.
    pub note: String,
}

/// `POST /v1/agents/sessions/{id}/turns/{turn}/checkpoint/undo`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentCheckpointUndoRequest {
    /// Must be true; the route is an explicit write.
    pub confirm: bool,
    /// Created paths the preview listed and the caller explicitly wants removed. Anything else is
    /// ignored, so undo cannot become arbitrary deletion.
    #[serde(default)]
    pub remove_created: Vec<String>,
}

/// The restore result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentCheckpointUndoResponse {
    /// Files rewritten from the checkpoint.
    pub restored: Vec<String>,
    /// Files created after the checkpoint that remain.
    pub created_kept: Vec<String>,
    /// Files the caller explicitly removed.
    pub removed: Vec<String>,
    /// Files skipped at capture.
    #[serde(deserialize_with = "crate::agents::deserialize_u64")]
    pub skipped: u64,
    /// The honest one-line explanation.
    pub note: String,
}

/// `GET /v1/agents/sessions/{id}/permissions` — the pending cards, in arrival order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPermissionsResponse {
    /// The pending cards.
    pub permissions: Vec<AgentPermissionView>,
}

/// A harness registry row (detected:false rows are shown so the UI can say what is missing).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentHarnessView {
    /// The registry id.
    pub id: String,
    /// True when the adapter executable resolved.
    pub detected: bool,
    /// The resolved adapter path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapter_path: Option<String>,
    /// The probed CLI version (never guessed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cli_version: Option<String>,
    /// True when the version probe timed out — and then there is no version.
    pub version_timeout: bool,
    /// A sentence explaining the row.
    pub detail: String,
    /// The adapter capability flags (they drive the UI, not decoration).
    pub capabilities: AgentHarnessCapabilities,
    /// The accepted models for this harness (empty = no model choice).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<String>,
    /// The default model, when one is declared.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub default_model: String,
    /// The accepted reasoning efforts (empty = no effort choice).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasoning_efforts: Vec<String>,
    /// The default reasoning effort, when one is declared.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub default_reasoning_effort: String,
}

/// The capability flags that drive the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentHarnessCapabilities {
    /// `session/load` support.
    pub load_session: bool,
    /// `session/resume` support.
    pub resume: bool,
    /// MCP config-file support.
    pub mcp_config: bool,
    /// Subagent announcements.
    pub subagents: bool,
}

/// `GET /v1/agents/harnesses`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentHarnessesResponse {
    /// The rows.
    pub harnesses: Vec<AgentHarnessView>,
}

/// `GET /v1/agents/probe`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentProbeResponse {
    /// The observation rows.
    pub rows: Vec<AgentProbeRow>,
    /// The derived tier.
    pub tier: SandboxTier,
    /// The backend name.
    pub backend: String,
    /// What the tier can enforce.
    pub capabilities: AgentSandboxCapabilities,
    /// What it cannot (shown next to the badge).
    pub limitations: Vec<String>,
    /// When the probe ran.
    pub measured_at: String,
}

/// One probe observation. `pass:true` on a `record` expectation means "recorded honestly".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentProbeRow {
    /// `stage_write`, `outside_write_engine`, `outside_write_os`, `network`, `process_limit`,
    /// `memory_limit`.
    pub id: String,
    /// The expectation (`allow`, `deny`, `record`, `limited`).
    pub expected: String,
    /// What was observed.
    pub observed: String,
    /// Whether the observation matched.
    pub pass: bool,
    /// A sentence the UI can show.
    pub detail: String,
}

/// What the tier's backend can enforce.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentSandboxCapabilities {
    /// The `fs/*` gate confines engine-mediated writes.
    pub fs: bool,
    /// Network is denied (false at this step).
    pub network_denied: bool,
    /// OS process limits applied.
    pub process_limits: bool,
}

/// The tier table row (including unavailable tiers with reasons).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentTierView {
    /// The tier.
    pub tier: SandboxTier,
    /// The human name.
    pub name: String,
    /// Whether this build can run at the tier.
    pub available: bool,
    /// Why not, when unavailable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// `GET /v1/agents/tiers`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentTiersResponse {
    /// The rows.
    pub tiers: Vec<AgentTierView>,
}

/// `GET /v1/agents/limits`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentLimitsResponse {
    /// The per-policy requested limits.
    pub policies: Vec<AgentPolicyLimits>,
    /// Sessions per workspace.
    pub sessions_per_workspace: u64,
    /// The turn clock in seconds.
    pub turn_clock_s: u64,
    /// The pending-permission deadline in seconds.
    pub pending_permission_deadline_s: u64,
    /// The unsent queue cap.
    pub queue_max: u64,
    /// The queued prompt cap in chars.
    pub queued_chars_max: u64,
    /// The direct prompt cap in chars.
    pub direct_chars_max: u64,
    /// The staged-tree file bound.
    pub stage_max_files: u64,
    /// The staged-tree byte bound.
    pub stage_max_bytes: u64,
}

/// One policy's requested limits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPolicyLimits {
    /// The policy.
    pub policy: AgentPolicy,
    /// The requested process count.
    pub processes: u32,
    /// The requested job memory.
    pub memory_bytes: u64,
    /// The requested CPU seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_seconds: Option<u64>,
}

/// The diff/apply response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentStageResponse {
    /// The session-relative changed paths.
    pub changed: Vec<String>,
    /// The staged-copy or worktree id (the `staged:`/`worktree:` prefix is stripped).
    pub stage: String,
}

/// The restart/close responses (the updated session row).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentSessionResponse {
    /// The session row.
    pub session: AgentSessionView,
}

/// The cancel response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentCancelResponse {
    /// True when the cancel was accepted (it may settle asynchronously).
    pub cancel_requested: bool,
}

#[cfg(test)]
mod tests {
    use super::{
        AgentEventsMeta, AgentPromptRequest, AgentQueueItemView, AgentSessionView,
        AgentStartRequest,
    };
    use codedon_model::{AgentPolicy, AgentSessionState, QueuePhase, QueueState, SandboxTier};

    #[test]
    fn the_start_request_defaults_to_staged() {
        let request: AgentStartRequest = serde_json::from_str(
            r#"{"harness":"claude-code","workspace":"ws-1","policy":"workspace-write"}"#,
        )
        .expect("parse");
        assert!(request.staged, "a write session is staged by default");
        assert!(request.resume.is_none());
    }

    #[test]
    fn the_prompt_request_requires_text_and_defaults_queue_false() {
        let request: AgentPromptRequest = serde_json::from_str(r#"{"text":"hi"}"#).expect("parse");
        assert!(!request.queue);
        assert!(request.request_id.is_none());
    }

    #[test]
    fn a_queue_row_round_trips() {
        let row = AgentQueueItemView {
            id: "qt-1".to_string(),
            text: "hello".to_string(),
            chars: 5,
            position: 0,
            state: QueueState::Queued,
            attempts: 0,
            next_attempt: None,
            retry_after_ms: 0,
            error: None,
            created_at: "2026-12-02T11:41:42.000Z".to_string(),
            updated_at: "2026-12-02T11:41:42.000Z".to_string(),
        };
        let json = serde_json::to_string(&row).expect("json");
        assert_eq!(
            serde_json::from_str::<AgentQueueItemView>(&json).expect("parse"),
            row
        );
    }

    #[test]
    fn the_events_meta_carries_the_gap_flag() {
        let meta = AgentEventsMeta {
            dropped: 3,
            emitted: 10,
            first_seq: 4,
            last_seq: 10,
            count: 7,
            gap: true,
            persist_error: None,
        };
        let json = serde_json::to_string(&meta).expect("json");
        assert!(json.contains("\"gap\":true"));
    }

    #[test]
    fn the_session_view_names_the_measured_tier_and_limits() {
        let view = AgentSessionView {
            id: "sess-1".to_string(),
            workspace: None,
            harness: "claude-code".to_string(),
            adapter: "claude-code-acp@0.16.2".to_string(),
            cwd: "C:/workspace".to_string(),
            root: "C:/workspace".to_string(),
            policy: AgentPolicy::WorkspaceWrite,
            sandbox: "staged:stage-1".to_string(),
            tier: SandboxTier::T2,
            state: AgentSessionState::Idle,
            acp_session: None,
            exit_code: None,
            exit_reason: None,
            created_at: "2026-12-02T11:41:42.000Z".to_string(),
            updated_at: "2026-12-02T11:41:42.000Z".to_string(),
            last_activity: "2026-12-02T11:41:42.000Z".to_string(),
            resume_mode: None,
            model: None,
            reasoning_effort: None,
            worktree_branch: None,
            turn: None,
            queue: super::AgentQueueView {
                items: Vec::new(),
                count: 0,
                queued: 0,
                failed: 0,
                sent: 0,
                max: 50,
                phase: QueuePhase::Idle,
                halted_reason: None,
            },
            pending_permissions: Vec::new(),
            limits: super::AgentAppliedLimits {
                active_process_limit: None,
                job_memory_bytes: None,
                per_process_cpu_seconds: None,
                working_set_bytes: Some(1024),
                kill_on_close: true,
                limitations: vec!["network is open".to_string()],
            },
        };
        let json = serde_json::to_string(&view).expect("json");
        assert!(json.contains("\"tier\":\"t2\""));
        assert!(json.contains("\"policy\":\"workspace-write\""));
    }
}
