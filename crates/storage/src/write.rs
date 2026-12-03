//! Write-behind: one std writer thread owns the only writable `Connection`; the async side
//! coalesces dirty rows and submits batches over a bounded channel (architecture E19, research §6).
//!
//! ```text
//! async side (the engine)                     std writer thread (owns the Connection)
//! ────────────────────────                    ───────────────────────────────────────
//! queue(write) → keyed dirty map          ──►  bounded tokio::sync::mpsc (1024)
//!   State wire      250 ms window               Batch { ops, tier, ack }
//!   Documents       500 ms window               BEGIN IMMEDIATE; apply; COMMIT
//! Tier-0 execute() → send().await 2 s     ◄──  oneshot ack (Result<Ack, StorageError>)
//! flush() / flush_due()
//! ```
//!
//! # The decisions that make this the design
//!
//! - **The coalescing map lives on the async side.** It is keyed by `(table, primary key)`, last
//!   write wins, and a tick drains the entries whose window has elapsed into *one* batch. This is
//!   what makes "state 250 ms, documents 500 ms" true even when a key is written forty times in the
//!   window, and it leaves the writer thread with no timers at all (`blocking_recv` loop only) —
//!   the testable half.
//! - **Tier-0 is a kind, not a table list.** `audit_log`, the agent queue and the receipt seal are
//!   submitted through [`WriteHandle::execute`], which raises `synchronous=FULL` on the writer
//!   connection for that one transaction, restores `NORMAL` after the commit, and only then acks.
//!   A caller that awaits the ack knows the row is durable (the "Tier-0 commits before callbacks"
//!   rule, architecture §8.2).
//! - **Backpressure never blocks the UI path.** Coalesced writes are *queued*, not sent: if the
//!   channel is full the batch stays in the dirty map and is retried on the next tick. The dirty
//!   map itself is capped (10 000 keys) and forces a flush beyond it (reported as
//!   [`StorageError::Busy`] from `queue`, so the ticker drains it on the next tick).
//! - **Tier-0 is never dropped.** A full queue makes the submitter wait, bounded by a 2 s deadline;
//!   past the deadline the caller gets [`StorageError::Busy`] and must decide (retry, or report
//!   `storage_degraded`) — it is never silently discarded.
//! - **A writer error degrades storage, it does not lose the process.** The thread records the
//!   first error, fails pending acks with it, refuses new Tier-0 work with
//!   [`StorageError::Degraded`], and stays alive to serve `flush`/`checkpoint`/`close`. A later
//!   successful batch clears the degraded state (a transient disk-full can recover).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use codedon_model::{
    AbsolutePath, JobId, JobPhase, ReceiptId, ReceiptVerdict, RootRelativePath, SessionId,
    Timestamp, WorkspaceId,
};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use tokio::sync::{mpsc, oneshot};

use crate::db::{self, Checkpoint, Table};
use crate::error::{Result, StorageError};

/// How often the engine should call [`WriteHandle::flush_due`]. The *windows* are the coalescing
/// policy; this is only the tick granularity (four ticks per state window).
pub const COALESCE_TICK: Duration = Duration::from_millis(100);

/// The bounded writer-channel capacity (research §6.1).
pub const DEFAULT_CHANNEL_CAPACITY: usize = 1_024;
/// The dirty-map cap: beyond it the tick is forced to flush (research §6.1).
pub const DEFAULT_DIRTY_MAP_CAP: usize = 10_000;
/// The Tier-0 submit deadline (research §6.1).
pub const DEFAULT_TIER0_DEADLINE: Duration = Duration::from_secs(2);
/// The "state" coalescing window.
pub const DEFAULT_STATE_WINDOW: Duration = Duration::from_millis(250);
/// The "documents" coalescing window.
pub const DEFAULT_DOCUMENTS_WINDOW: Duration = Duration::from_millis(500);

/// The write-behind tuning knobs. Defaults are the researched numbers.
#[derive(Debug, Clone)]
pub struct WriteOptions {
    /// Channel capacity; a full channel backpressures only Tier-0.
    pub channel_capacity: usize,
    /// Dirty-map cap; beyond it the next tick flushes everything.
    pub dirty_map_cap: usize,
    /// How long a Tier-0 submit may wait for queue space.
    pub tier0_deadline: Duration,
    /// Coalescing window for state-like rows.
    pub state_window: Duration,
    /// Coalescing window for document-like rows.
    pub documents_window: Duration,
}

impl Default for WriteOptions {
    fn default() -> Self {
        Self {
            channel_capacity: DEFAULT_CHANNEL_CAPACITY,
            dirty_map_cap: DEFAULT_DIRTY_MAP_CAP,
            tier0_deadline: DEFAULT_TIER0_DEADLINE,
            state_window: DEFAULT_STATE_WINDOW,
            documents_window: DEFAULT_DOCUMENTS_WINDOW,
        }
    }
}

/// Why a write is grouped: coalesced classes have a window, Tier-0 commits immediately and durably.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoalesceClass {
    /// Small state-like rows (workspaces, settings, jobs, session index): 250 ms window.
    State,
    /// Document/progress-like rows (turns, annotations, transcript meta): 500 ms window.
    Documents,
}

impl CoalesceClass {
    /// The stable class name used in logs and tests.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::State => "state",
            Self::Documents => "documents",
        }
    }

    /// The window for this class from `options`.
    #[must_use]
    pub fn window(self, options: &WriteOptions) -> Duration {
        match self {
            Self::State => options.state_window,
            Self::Documents => options.documents_window,
        }
    }
}

/// The write's ordering class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    /// Committed immediately with `synchronous=FULL`; the ack means durable.
    Tier0,
    /// Coalesced by row identity and committed by a later batch with `synchronous=NORMAL`.
    Coalesced(CoalesceClass),
}

impl Tier {
    /// The stable name used in logs and tests.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tier0 => "tier0",
            Self::Coalesced(_) => "coalesced",
        }
    }
}

/// A storage-local opaque row id for tables whose id vocabulary belongs to a later crate
/// (agent queue items, annotations, terminal layouts). Non-empty, ≤ 64 characters, and limited to
/// characters that are safe as a JSON/SQL value; it is never used as a path component.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OpaqueId(String);

impl OpaqueId {
    /// Validate and wrap an opaque id.
    pub fn parse(value: impl Into<String>) -> Result<Self> {
        let value = value.into();
        if value.is_empty() || value.len() > 64 || value.contains('\0') {
            return Err(StorageError::Path {
                message: format!("opaque row id {value:?} must be 1-64 bytes without NUL"),
            });
        }
        Ok(Self(value))
    }

    /// The string form.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for OpaqueId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

// ── typed row records ────────────────────────────────────────────────────────────────────────
// These are the storage-side row shapes. `codedon-core` (step 5) maps the API/model domain types
// onto them; keeping them here means the SQL and the columns have exactly one owner.

/// A `workspaces` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceRecord {
    /// Workspace id.
    pub id: WorkspaceId,
    /// Human name.
    pub name: String,
    /// Canonical root path.
    pub root: AbsolutePath,
    /// When registered.
    pub created_at: Timestamp,
    /// When last opened.
    pub last_opened_at: Option<Timestamp>,
}

/// A `workspace_trust` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceTrustRecord {
    /// Workspace id.
    pub workspace_id: WorkspaceId,
    /// When trust was granted.
    pub trusted_at: Timestamp,
    /// Optional note (why it was trusted).
    pub note: Option<String>,
}

/// A `recent_files` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentFileRecord {
    /// Workspace id.
    pub workspace_id: WorkspaceId,
    /// Root-relative path.
    pub path: RootRelativePath,
    /// When last opened.
    pub opened_at: Timestamp,
}

/// A `settings_kv` row (cache only; the JSONC files remain the truth).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingRecord {
    /// Setting key.
    pub key: String,
    /// Setting value as JSON.
    pub value: serde_json::Value,
    /// When updated.
    pub updated_at: Timestamp,
}

/// A `jobs` row (extended by migration 0002, phase B3).
#[derive(Debug, Clone, PartialEq)]
pub struct JobRecord {
    /// Job id.
    pub id: JobId,
    /// Owning workspace, when there is one.
    pub workspace_id: Option<WorkspaceId>,
    /// Job kind.
    pub kind: String,
    /// Job phase.
    pub phase: JobPhase,
    /// When created.
    pub created_at: Timestamp,
    /// When last updated.
    pub updated_at: Timestamp,
    /// Optional JSON payload (kind-specific).
    pub payload: Option<serde_json::Value>,
    /// A user-facing label.
    pub label: Option<String>,
    /// When a slot was claimed.
    pub started_at: Option<Timestamp>,
    /// When it settled.
    pub finished_at: Option<Timestamp>,
    /// The leader's exit code.
    pub exit_code: Option<i32>,
    /// The one-line error.
    pub error: Option<String>,
    /// The persisted cancellation flag (Tier-0 with the phase).
    pub cancel_requested: bool,
    /// The stored argv (masked where needed).
    pub argv: Vec<String>,
    /// True when at least one argv value was masked (retry is refused).
    pub argv_redacted: bool,
    /// The cwd root label (`workspace:<id>`), never an absolute path.
    pub cwd_label: Option<String>,
    /// The environment **names** (values are never persisted).
    pub env_names: Vec<String>,
    /// The result JSON (`exit_code`, `timed_out`, `interrupted`, `limits`).
    pub result: Option<serde_json::Value>,
    /// The job this one was retried from.
    pub retried_from: Option<JobId>,
}

/// A `job_logs_meta` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobLogMetaRecord {
    /// Job id.
    pub job_id: JobId,
    /// Absolute log file path.
    pub log_path: AbsolutePath,
    /// Bytes written.
    pub bytes: u64,
    /// Whether the log was truncated at its cap.
    pub truncated: bool,
    /// When updated.
    pub updated_at: Timestamp,
}

/// A `checks` row (phase B3): the `check-result/1` record plus its queryable counters.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckRecord {
    /// `check-<ulid>`.
    pub id: String,
    /// Owning workspace.
    pub workspace_id: Option<WorkspaceId>,
    /// The job that produced the record.
    pub job_id: Option<JobId>,
    /// The root label (`workspace:<id>`).
    pub root_label: String,
    /// `check|test|clippy`.
    pub kind: String,
    /// `pass|fail|error`.
    pub status: String,
    /// Error diagnostics.
    pub errors: u32,
    /// Warning diagnostics.
    pub warnings: u32,
    /// Whether the record came from the cache.
    pub cached: bool,
    /// How long the run took.
    pub duration_ms: u64,
    /// The full `check-result/1` record.
    pub result: serde_json::Value,
    /// When it finished.
    pub created_at: Timestamp,
}

/// A `workflow_runs` row (phase B3).
#[derive(Debug, Clone, PartialEq)]
pub struct WorkflowRunRecord {
    /// `run-<ulid>`.
    pub id: String,
    /// The definition id.
    pub workflow_id: String,
    /// The canonical definition hash.
    pub definition_sha256: String,
    /// The run status.
    pub status: String,
    /// The root label.
    pub root_label: String,
    /// The resolved inputs.
    pub inputs: serde_json::Value,
    /// The native job hosting the run.
    pub job_id: Option<String>,
    /// The run this one resumed.
    pub resumed_from: Option<String>,
    /// The resume mode.
    pub resume_mode: Option<String>,
    /// The terminal error.
    pub error: Option<String>,
    /// When created.
    pub created_at: Timestamp,
    /// When last changed.
    pub updated_at: Timestamp,
    /// When it started.
    pub started_at: Option<Timestamp>,
    /// When it settled.
    pub finished_at: Option<Timestamp>,
}

/// A `workflow_run_steps` row (phase B3).
#[derive(Debug, Clone, PartialEq)]
pub struct WorkflowStepRecord {
    /// The run.
    pub run_id: String,
    /// The step id.
    pub step_id: String,
    /// The definition order.
    pub seq: u64,
    /// The step status.
    pub status: String,
    /// The attempt number.
    pub attempt: u64,
    /// The child exit code.
    pub exit_code: Option<i32>,
    /// A one-line note.
    pub note: Option<String>,
    /// Produced artifact paths.
    pub produces: serde_json::Value,
    /// The step result.
    pub result: Option<serde_json::Value>,
    /// When it started.
    pub started_at: Option<Timestamp>,
    /// When it settled.
    pub finished_at: Option<Timestamp>,
}

/// A `workflow_gates` row (phase B3). A decision is Tier-0.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkflowGateRecord {
    /// `gate-<uuid>`.
    pub id: String,
    /// The run.
    pub run_id: String,
    /// The gate step id.
    pub step_id: String,
    /// The definition hash the approval binds to.
    pub definition_sha256: String,
    /// The inputs hash the approval binds to.
    pub inputs_sha256: String,
    /// The nonce that makes the gate unique.
    pub nonce: String,
    /// `pending|approved|denied|expired`.
    pub status: String,
    /// The question.
    pub prompt: String,
    /// The deny reason.
    pub note: Option<String>,
    /// The decider (`local`).
    pub decided_by: Option<String>,
    /// The action hash.
    pub action_sha256: Option<String>,
    /// When created.
    pub created_at: Timestamp,
    /// When it expires.
    pub expires_at: Timestamp,
    /// When decided.
    pub decided_at: Option<Timestamp>,
}

/// A `sandbox_stages` row (phase B3): the index; `stage.json` is truth.
#[derive(Debug, Clone, PartialEq)]
pub struct StageRecord {
    /// `stage-<ulid>`.
    pub id: String,
    /// Owning workspace.
    pub workspace_id: Option<WorkspaceId>,
    /// The root the stage came from.
    pub root_path: AbsolutePath,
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
    pub copy_mode: Option<String>,
    /// A user label.
    pub label: Option<String>,
    /// When created.
    pub created_at: Timestamp,
    /// When last changed.
    pub updated_at: Timestamp,
    /// When last applied.
    pub applied_at: Option<Timestamp>,
}

/// A `tool_consents` row (phase B5): the mutating/network tier for one tool. A grant/revoke is
/// Tier-0 — a consent is a security decision, not a cache entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolConsentRecord {
    /// The tool id (`floorplan`, `rust-anything`, `rea`, `fmtmcp`).
    pub tool: String,
    /// Whether the mutating/network tier is granted.
    pub granted: bool,
    /// When the grant was first recorded.
    pub granted_at: Timestamp,
    /// When the row last changed.
    pub updated_at: Timestamp,
}

/// A `tool_installs` row (phase B5): the install/server record the old files held.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolInstallRecord {
    /// The tool id.
    pub tool: String,
    /// The tool's own version, when the install proved one.
    pub version: Option<String>,
    /// Where it was installed (a path, never a secret).
    pub install_dir: Option<String>,
    /// The loopback URL the server listens on, when one was launched.
    pub url: Option<String>,
    /// The pid of a server this engine launched; `None` when nothing is running.
    pub pid: Option<i64>,
    /// When the server was launched.
    pub launched_at: Option<Timestamp>,
    /// When the row last changed.
    pub updated_at: Timestamp,
}

/// A `tool_runs` row (phase B5): one recorded run of one tool action. At most the newest twelve
/// per tool are kept by the reader; the durable job is the truth and this is its card entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolRunRecord {
    /// The tool id.
    pub tool: String,
    /// The action id from the card.
    pub action: String,
    /// The durable job id.
    pub job_id: String,
    /// The root label (`workspace:<id>`), when the action read one.
    pub root_label: Option<String>,
    /// The job's accepted time, as the engine renders it.
    pub started_at: Option<String>,
    /// When the job settled, when it has.
    pub finished_at: Option<String>,
    /// The leader exit code, when it settled.
    pub exit_code: Option<i32>,
    /// True when the job succeeded.
    pub ok: bool,
    /// When the row was written.
    pub created_at: Timestamp,
}

/// A `task_runs` row (phase B5): an index of the tasks a root actually started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRunRecord {
    /// The root label (`workspace:<id>`).
    pub root_label: String,
    /// The task id from the detection.
    pub task_id: String,
    /// The durable job that runs it.
    pub job_id: String,
    /// When the row was written.
    pub created_at: Timestamp,
}

/// A `recipe_runs` row (phase B5): the `recipe-evidence/1` run for one recipe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipeRunRecord {
    /// The recipe id (a directory name under the library root).
    pub recipe: String,
    /// The durable job id.
    pub job_id: String,
    /// The run's exit code, when it settled.
    pub exit_code: Option<i32>,
    /// How long the run took, when it settled.
    pub duration_ms: Option<u64>,
    /// When the run happened, as the engine renders it.
    pub ran_at: String,
    /// True when network was allowed (the evidence records it).
    pub allow_network: bool,
    /// The `recipe-evidence/1` document path, when one was produced.
    pub evidence_path: Option<String>,
    /// When the row was written.
    pub created_at: Timestamp,
}

/// An `agent_sessions` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSessionRecord {
    /// Session id.
    pub id: SessionId,
    /// Owning workspace.
    pub workspace_id: Option<WorkspaceId>,
    /// Adapter name.
    pub adapter: String,
    /// Session state (owned by the agent layer).
    pub state: String,
    /// Absolute `events.jsonl` path.
    pub events_path: AbsolutePath,
    /// When opened.
    pub created_at: Timestamp,
    /// When closed.
    pub closed_at: Option<Timestamp>,
}

/// An `agent_turns` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentTurnRecord {
    /// Session id.
    pub session_id: SessionId,
    /// Turn sequence number within the session.
    pub seq: u64,
    /// When the turn started.
    pub started_at: Timestamp,
    /// When it finished.
    pub finished_at: Option<Timestamp>,
    /// Outcome (owned by the agent layer).
    pub outcome: Option<String>,
}

/// An `agent_queue_items` row (Tier-0: the prompt queue is never coalesced away).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentQueueItemRecord {
    /// Queue item id.
    pub id: OpaqueId,
    /// Session id.
    pub session_id: SessionId,
    /// Prompt text.
    pub text: String,
    /// Queue state.
    pub state: String,
    /// When created.
    pub created_at: Timestamp,
    /// When updated.
    pub updated_at: Timestamp,
}

/// An `annotations` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnnotationRecord {
    /// Annotation id.
    pub id: OpaqueId,
    /// Workspace id.
    pub workspace_id: WorkspaceId,
    /// Root-relative file path.
    pub path: RootRelativePath,
    /// Zero-based line.
    pub line: u32,
    /// Zero-based column.
    pub column: u32,
    /// Annotation kind.
    pub kind: String,
    /// Annotation body.
    pub body: String,
    /// When created.
    pub created_at: Timestamp,
}

/// A `receipts_index` row. Sealing a receipt is Tier-0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiptIndexRecord {
    /// Receipt id.
    pub id: ReceiptId,
    /// Workspace id.
    pub workspace_id: Option<WorkspaceId>,
    /// Absolute receipt file path.
    pub path: AbsolutePath,
    /// Derived verdict.
    pub verdict: ReceiptVerdict,
    /// When created.
    pub created_at: Timestamp,
    /// When sealed.
    pub sealed_at: Option<Timestamp>,
}

/// A `terminal_layouts` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalLayoutRecord {
    /// Layout id.
    pub id: OpaqueId,
    /// Workspace id.
    pub workspace_id: Option<WorkspaceId>,
    /// Layout as JSON.
    pub layout: serde_json::Value,
    /// When updated.
    pub updated_at: Timestamp,
}

/// A `harness_registry` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessRecord {
    /// Harness name.
    pub harness: String,
    /// Detected version.
    pub version: String,
    /// When detected.
    pub detected_at: Timestamp,
    /// Absolute executable path.
    pub path: Option<AbsolutePath>,
}

/// An `audit_log` row (Tier-0 append; never coalesced).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditRecord {
    /// When the event happened.
    pub at: Timestamp,
    /// Event kind.
    pub kind: String,
    /// Optional JSON detail (never a secret; the caller redacts).
    pub detail: Option<serde_json::Value>,
    /// Related session, when there is one.
    pub session_id: Option<SessionId>,
}

/// One typed write. Every variant knows its table, its coalescing key and its tier — the API
/// cannot submit a row without those three facts being part of the type.
#[derive(Debug, Clone, PartialEq)]
pub enum Write {
    /// Upsert a workspace registration.
    UpsertWorkspace(WorkspaceRecord),
    /// Upsert a trust decision.
    SetWorkspaceTrust(WorkspaceTrustRecord),
    /// Record an opened file.
    RecordRecentFile(RecentFileRecord),
    /// Cache a setting value.
    PutSetting(SettingRecord),
    /// Upsert a job.
    UpsertJob(JobRecord),
    /// Upsert a job log's metadata.
    UpsertJobLogMeta(JobLogMetaRecord),
    /// Delete a retained-settled job row and its log metadata row (phase B3 retention; the log
    /// file is removed by the engine).
    DeleteJob(JobId),
    /// Upsert an agent session index row.
    UpsertAgentSession(AgentSessionRecord),
    /// Upsert an agent turn index row.
    UpsertAgentTurn(AgentTurnRecord),
    /// Enqueue a prompt (Tier-0).
    EnqueueAgentQueueItem(AgentQueueItemRecord),
    /// Upsert an annotation.
    UpsertAnnotation(AnnotationRecord),
    /// Upsert a receipt index row (Tier-0: sealing is a durability event).
    UpsertReceiptIndex(ReceiptIndexRecord),
    /// Upsert a terminal layout.
    UpsertTerminalLayout(TerminalLayoutRecord),
    /// Upsert a detected harness.
    UpsertHarness(HarnessRecord),
    /// Append an audit event (Tier-0).
    AppendAudit(AuditRecord),
    /// Upsert a check result (phase B3).
    UpsertCheck(CheckRecord),
    /// Upsert a workflow run (phase B3; Tier-0).
    UpsertWorkflowRun(WorkflowRunRecord),
    /// Upsert a workflow step row (phase B3; Tier-0).
    UpsertWorkflowStep(WorkflowStepRecord),
    /// Upsert a workflow gate row (phase B3; Tier-0).
    UpsertWorkflowGate(WorkflowGateRecord),
    /// Upsert the staged-workspace index row (phase B3).
    UpsertStage(StageRecord),
    /// Delete a staged-workspace index row (phase B3; the tree is removed by the stage engine).
    DeleteStage(OpaqueId),
    /// Upsert a tool consent grant (phase B5; Tier-0).
    UpsertToolConsent(ToolConsentRecord),
    /// Upsert the install/server record for one tool (phase B5; Tier-0).
    UpsertToolInstall(ToolInstallRecord),
    /// Append a tool run entry (phase B5; Tier-0).
    UpsertToolRun(ToolRunRecord),
    /// Append a task run entry (phase B5; Tier-0).
    UpsertTaskRun(TaskRunRecord),
    /// Append a recipe evidence run entry (phase B5; Tier-0).
    UpsertRecipeRun(RecipeRunRecord),
}

impl Write {
    /// The table this write targets.
    #[must_use]
    pub const fn table(&self) -> Table {
        match self {
            Self::UpsertWorkspace(_) => Table::Workspaces,
            Self::SetWorkspaceTrust(_) => Table::WorkspaceTrust,
            Self::RecordRecentFile(_) => Table::RecentFiles,
            Self::PutSetting(_) => Table::SettingsKv,
            Self::UpsertJob(_) | Self::DeleteJob(_) => Table::Jobs,
            Self::UpsertJobLogMeta(_) => Table::JobLogsMeta,
            Self::UpsertAgentSession(_) => Table::AgentSessions,
            Self::UpsertAgentTurn(_) => Table::AgentTurns,
            Self::EnqueueAgentQueueItem(_) => Table::AgentQueueItems,
            Self::UpsertAnnotation(_) => Table::Annotations,
            Self::UpsertReceiptIndex(_) => Table::ReceiptsIndex,
            Self::UpsertTerminalLayout(_) => Table::TerminalLayouts,
            Self::UpsertHarness(_) => Table::HarnessRegistry,
            Self::AppendAudit(_) => Table::AuditLog,
            Self::UpsertCheck(_) => Table::Checks,
            Self::UpsertWorkflowRun(_) => Table::WorkflowRuns,
            Self::UpsertWorkflowStep(_) => Table::WorkflowRunSteps,
            Self::UpsertWorkflowGate(_) => Table::WorkflowGates,
            Self::UpsertStage(_) | Self::DeleteStage(_) => Table::SandboxStages,
            Self::UpsertToolConsent(_) => Table::ToolConsents,
            Self::UpsertToolInstall(_) => Table::ToolInstalls,
            Self::UpsertToolRun(_) => Table::ToolRuns,
            Self::UpsertTaskRun(_) => Table::TaskRuns,
            Self::UpsertRecipeRun(_) => Table::RecipeRuns,
        }
    }

    /// A stable kind name for logs and the wrong-tier diagnostic.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::UpsertWorkspace(_) => "upsert_workspace",
            Self::SetWorkspaceTrust(_) => "set_workspace_trust",
            Self::RecordRecentFile(_) => "record_recent_file",
            Self::PutSetting(_) => "put_setting",
            Self::UpsertJob(_) => "upsert_job",
            Self::DeleteJob(_) => "delete_job",
            Self::UpsertJobLogMeta(_) => "upsert_job_log_meta",
            Self::UpsertAgentSession(_) => "upsert_agent_session",
            Self::UpsertAgentTurn(_) => "upsert_agent_turn",
            Self::EnqueueAgentQueueItem(_) => "enqueue_agent_queue_item",
            Self::UpsertAnnotation(_) => "upsert_annotation",
            Self::UpsertReceiptIndex(_) => "upsert_receipt_index",
            Self::UpsertTerminalLayout(_) => "upsert_terminal_layout",
            Self::UpsertHarness(_) => "upsert_harness",
            Self::AppendAudit(_) => "append_audit",
            Self::UpsertCheck(_) => "upsert_check",
            Self::UpsertWorkflowRun(_) => "upsert_workflow_run",
            Self::UpsertWorkflowStep(_) => "upsert_workflow_step",
            Self::UpsertWorkflowGate(_) => "upsert_workflow_gate",
            Self::UpsertStage(_) => "upsert_stage",
            Self::DeleteStage(_) => "delete_stage",
            Self::UpsertToolConsent(_) => "upsert_tool_consent",
            Self::UpsertToolInstall(_) => "upsert_tool_install",
            Self::UpsertToolRun(_) => "upsert_tool_run",
            Self::UpsertTaskRun(_) => "upsert_task_run",
            Self::UpsertRecipeRun(_) => "upsert_recipe_run",
        }
    }

    /// The write's ordering class.
    #[must_use]
    pub const fn tier(&self) -> Tier {
        match self {
            // Tier-0: the prompt queue, the receipt seal, the audit log and every B3 job/workflow
            // transition — a dropped row breaks a promise the product makes (architecture §8.2,
            // research E19, research B3 §4.4).
            Self::EnqueueAgentQueueItem(_)
            | Self::UpsertReceiptIndex(_)
            | Self::AppendAudit(_)
            | Self::UpsertJob(_)
            | Self::UpsertWorkflowRun(_)
            | Self::UpsertWorkflowStep(_)
            | Self::UpsertWorkflowGate(_)
            // Phase B5: a consent is a security decision; a tool/task/recipe run entry is a fact
            // the UI cards and the Settings consent history read back after a restart.
            | Self::UpsertToolConsent(_)
            | Self::UpsertToolInstall(_)
            | Self::UpsertToolRun(_)
            | Self::UpsertTaskRun(_)
            | Self::UpsertRecipeRun(_) => Tier::Tier0,
            // Document/progress-like rows: a later full-state write supersedes an earlier one.
            Self::UpsertAgentTurn(_)
            | Self::UpsertJobLogMeta(_)
            | Self::UpsertAnnotation(_)
            | Self::UpsertTerminalLayout(_) => Tier::Coalesced(CoalesceClass::Documents),
            // Everything else is small state: 250 ms is already slower than any perceptible path.
            _ => Tier::Coalesced(CoalesceClass::State),
        }
    }

    /// The coalescing identity: `(table, primary key)`. Tier-0 writes still have a key (for logs
    /// and debugging) but are never coalesced.
    #[must_use]
    pub fn coalesce_key(&self) -> WriteKey {
        let table = self.table();
        let key = match self {
            Self::UpsertWorkspace(record) => record.id.as_str().to_string(),
            Self::SetWorkspaceTrust(record) => record.workspace_id.as_str().to_string(),
            Self::RecordRecentFile(record) => {
                format!(
                    "{}\u{1f}{}",
                    record.workspace_id.as_str(),
                    record.path.as_str()
                )
            }
            Self::PutSetting(record) => record.key.clone(),
            Self::UpsertJob(record) => record.id.as_str().to_string(),
            Self::DeleteJob(id) => id.as_str().to_string(),
            Self::UpsertJobLogMeta(record) => record.job_id.as_str().to_string(),
            Self::UpsertAgentSession(record) => record.id.as_str().to_string(),
            Self::UpsertAgentTurn(record) => {
                format!("{}\u{1f}{}", record.session_id.as_str(), record.seq)
            }
            Self::EnqueueAgentQueueItem(record) => record.id.as_str().to_string(),
            Self::UpsertAnnotation(record) => record.id.as_str().to_string(),
            Self::UpsertReceiptIndex(record) => record.id.as_str().to_string(),
            Self::UpsertTerminalLayout(record) => record.id.as_str().to_string(),
            Self::UpsertHarness(record) => record.harness.clone(),
            Self::AppendAudit(_) => {
                // An append has no identity to coalesce on; the store's monotonically increasing
                // id is assigned by SQLite. Kept for debugging only.
                format!("audit-{}", crate::clock::now_unix_millis())
            }
            Self::UpsertCheck(record) => record.id.clone(),
            Self::UpsertWorkflowRun(record) => record.id.clone(),
            Self::UpsertWorkflowStep(record) => {
                format!("{}\u{1f}{}", record.run_id, record.step_id)
            }
            Self::UpsertWorkflowGate(record) => record.id.clone(),
            Self::UpsertStage(record) => record.id.clone(),
            Self::DeleteStage(id) => id.as_str().to_string(),
            Self::UpsertToolConsent(record) => record.tool.clone(),
            Self::UpsertToolInstall(record) => record.tool.clone(),
            Self::UpsertToolRun(record) => {
                format!("{}\u{1f}{}", record.tool, record.job_id)
            }
            Self::UpsertTaskRun(record) => {
                format!("{}\u{1f}{}", record.root_label, record.job_id)
            }
            Self::UpsertRecipeRun(record) => {
                format!("{}\u{1f}{}", record.recipe, record.job_id)
            }
        };
        WriteKey { table, key }
    }
}

/// The identity a coalesced write is keyed by: `(table, primary key)`. `Ord` makes batch contents
/// deterministic (a test can assert the exact order).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WriteKey {
    /// The target table.
    pub table: Table,
    /// The primary-key projection as a string.
    pub key: String,
}

impl std::fmt::Display for WriteKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}/{}", self.table.as_str(), self.key)
    }
}

/// How many rows one batch committed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ack {
    /// Rows in the committed batch.
    pub rows: usize,
}

/// The writer's state, as `/v1/health` (from step 5), `doctor` and the logs report it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteStatus {
    /// The writer is serving batches.
    Ready,
    /// The writer hit an error; Tier-0 work is refused until a later batch succeeds.
    Degraded {
        /// The first error, for the health/diagnostic message.
        message: String,
    },
    /// The writer thread has been shut down.
    Closed,
}

impl WriteStatus {
    /// True only for [`WriteStatus::Ready`].
    #[must_use]
    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready)
    }
}

/// The handle the async side holds. Cheap to clone; all clones share the writer thread.
#[derive(Debug, Clone)]
pub struct WriteHandle {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    tx: mpsc::Sender<Command>,
    dirty: Mutex<BTreeMap<WriteKey, PendingWrite>>,
    status: Arc<Mutex<WriteStatus>>,
    thread: Mutex<Option<JoinHandle<()>>>,
    options: WriteOptions,
}

#[derive(Debug)]
struct PendingWrite {
    write: Write,
    due: Instant,
}

enum Command {
    Batch {
        ops: Vec<Write>,
        tier: BatchTier,
        ack: Option<oneshot::Sender<Result<Ack>>>,
    },
    Checkpoint {
        ack: oneshot::Sender<Result<Checkpoint>>,
    },
    Snapshot {
        target: String,
        ack: oneshot::Sender<Result<()>>,
    },
    Close {
        ack: oneshot::Sender<Result<()>>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BatchTier {
    Tier0,
    Coalesced,
}

/// Start the write-behind writer for `connection` (which must be the single writer connection).
///
/// The connection is moved to a dedicated std thread named `codedon-storage-writer`; the returned
/// handle is the only way to submit work.
pub fn start(connection: Connection, options: WriteOptions) -> WriteHandle {
    let (tx, rx) = mpsc::channel(options.channel_capacity.max(1));
    let status = Arc::new(Mutex::new(WriteStatus::Ready));
    let thread_status = Arc::clone(&status);
    let writer_thread = thread::Builder::new()
        .name("codedon-storage-writer".to_string())
        .spawn(move || writer_loop(&connection, rx, &thread_status))
        .expect("the storage writer thread must be spawnable");
    WriteHandle {
        inner: Arc::new(Inner {
            tx,
            dirty: Mutex::new(BTreeMap::new()),
            status,
            thread: Mutex::new(Some(writer_thread)),
            options,
        }),
    }
}

/// Start a writer whose thread waits for `release` before serving. Used only by this crate's
/// bounded-channel backpressure test (a `#[cfg(test)]` caller); not part of the public contract.
#[cfg(test)]
fn start_gated(
    connection: Connection,
    options: WriteOptions,
    release: std::sync::mpsc::Receiver<()>,
) -> WriteHandle {
    let (tx, rx) = mpsc::channel(options.channel_capacity.max(1));
    let status = Arc::new(Mutex::new(WriteStatus::Ready));
    let thread_status = Arc::clone(&status);
    let writer_thread = thread::Builder::new()
        .name("codedon-storage-writer-gated".to_string())
        .spawn(move || {
            let _ = release.recv();
            writer_loop(&connection, rx, &thread_status)
        })
        .expect("spawn");
    WriteHandle {
        inner: Arc::new(Inner {
            tx,
            dirty: Mutex::new(BTreeMap::new()),
            status,
            thread: Mutex::new(Some(writer_thread)),
            options,
        }),
    }
}

fn writer_loop(connection: &Connection, rx: mpsc::Receiver<Command>, status: &Mutex<WriteStatus>) {
    let mut rx = rx;
    while let Some(command) = rx.blocking_recv() {
        match command {
            Command::Batch { ops, tier, ack } => {
                // A degraded writer refuses Tier-0 work outright: pretending a durable write
                // happened is worse than an error the caller can surface.
                if matches!(tier, BatchTier::Tier0)
                    && matches!(&*lock(status), WriteStatus::Degraded { .. })
                {
                    if let Some(ack) = ack {
                        let _ = ack.send(Err(StorageError::Degraded {
                            message: degraded_message(status),
                        }));
                    }
                    continue;
                }
                let result = apply_batch(connection, &ops, tier);
                match &result {
                    Ok(_) => {
                        let mut guard = lock(status);
                        if matches!(&*guard, WriteStatus::Degraded { .. }) {
                            tracing::info!(
                                security = "storage_recovered",
                                "storage.writer_recovered"
                            );
                            *guard = WriteStatus::Ready;
                        }
                    }
                    Err(error) => {
                        let mut guard = lock(status);
                        if !matches!(&*guard, WriteStatus::Degraded { .. }) {
                            *guard = WriteStatus::Degraded {
                                message: error.to_string(),
                            };
                        }
                        drop(guard);
                        tracing::error!(
                            security = "storage_write_failed",
                            code = error.code(),
                            error = %error,
                            "storage.batch_failed"
                        );
                    }
                }
                if let Some(ack) = ack {
                    let _ = ack.send(result);
                }
            }
            Command::Checkpoint { ack } => {
                let result = db::checkpoint_truncate(connection).and_then(|checkpoint| {
                    db::optimize(connection)?;
                    Ok(checkpoint)
                });
                let _ = ack.send(result);
            }
            Command::Snapshot { target, ack } => {
                // `VACUUM INTO` runs on the writer connection, so it is serialised with writes
                // (research R-S13) and its output is verified before the snapshot is announced.
                let result = db::vacuum_into(connection, &target)
                    .and_then(|()| db::verify_snapshot(&target));
                let _ = ack.send(result);
            }
            Command::Close { ack } => {
                let _ = ack.send(Ok(()));
                break;
            }
        }
    }
    let mut guard = lock(status);
    *guard = WriteStatus::Closed;
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn degraded_message(status: &Mutex<WriteStatus>) -> String {
    match &*lock(status) {
        WriteStatus::Degraded { message } => message.clone(),
        WriteStatus::Ready => "the writer is ready".to_string(),
        WriteStatus::Closed => "the writer is closed".to_string(),
    }
}

impl WriteHandle {
    /// The writer's current state.
    #[must_use]
    pub fn status(&self) -> WriteStatus {
        lock(&self.inner.status).clone()
    }

    /// The number of coalesced writes waiting for a tick or a flush.
    #[must_use]
    pub fn pending_len(&self) -> usize {
        lock(&self.inner.dirty).len()
    }

    /// The coalescing windows (so the engine's ticker and the tests read the same numbers).
    #[must_use]
    pub fn options(&self) -> &WriteOptions {
        &self.inner.options
    }

    /// Queue a coalesced write: last write for the key wins, committed by a later tick/flush.
    ///
    /// Never waits on the writer. Returns [`StorageError::Busy`] only when the dirty map is at its
    /// cap (the caller's ticker will flush on its next pass) and
    /// [`StorageError::WrongTier`] if a Tier-0 write is submitted here by mistake.
    pub fn queue(&self, write: Write) -> Result<()> {
        let Tier::Coalesced(_) = write.tier() else {
            return Err(StorageError::WrongTier { kind: write.kind() });
        };
        let mut dirty = lock(&self.inner.dirty);
        if dirty.len() >= self.inner.options.dirty_map_cap
            && !dirty.contains_key(&write.coalesce_key())
        {
            return Err(StorageError::Busy);
        }
        let key = write.coalesce_key();
        let due = Instant::now() + write_class_window(&write, &self.inner.options);
        dirty.insert(key, PendingWrite { write, due });
        Ok(())
    }

    /// Submit (and await) any write. Tier-0 is committed with `synchronous=FULL` before the ack;
    /// a coalesced write is queued and then drained by a flush.
    pub async fn execute(&self, write: Write) -> Result<Ack> {
        match write.tier() {
            Tier::Tier0 => self.submit_tier0(write).await,
            Tier::Coalesced(_) => {
                self.queue(write)?;
                self.flush().await?;
                Ok(Ack { rows: 1 })
            }
        }
    }

    /// Submit one Tier-0 write and wait for the durable commit.
    async fn submit_tier0(&self, write: Write) -> Result<Ack> {
        if let WriteStatus::Degraded { message } = self.status() {
            return Err(StorageError::Degraded { message });
        }
        let (ack_tx, ack_rx) = oneshot::channel();
        let kind = write.kind();
        let command = Command::Batch {
            ops: vec![write],
            tier: BatchTier::Tier0,
            ack: Some(ack_tx),
        };
        let sent = tokio::time::timeout(
            self.inner.options.tier0_deadline,
            self.inner.tx.send(command),
        )
        .await;
        match sent {
            Err(_elapsed) => {
                tracing::warn!(
                    security = "storage_tier0_timeout",
                    kind,
                    deadline_ms = self.inner.options.tier0_deadline.as_millis(),
                    "storage.tier0_deadline_exceeded"
                );
                Err(StorageError::Busy)
            }
            Ok(Err(_closed)) => Err(StorageError::WriterLost),
            Ok(Ok(())) => match ack_rx.await {
                Ok(result) => result,
                Err(_closed) => Err(StorageError::WriterLost),
            },
        }
    }

    /// Drain every coalesced write into one batch and wait for its commit.
    pub async fn flush(&self) -> Result<()> {
        let ops = {
            let mut dirty = lock(&self.inner.dirty);
            std::mem::take(&mut *dirty)
                .into_values()
                .map(|pending| pending.write)
                .collect::<Vec<_>>()
        };
        if ops.is_empty() {
            return Ok(());
        }
        self.send_batch(ops, BatchTier::Coalesced, true)
            .await
            .map(|_| ())
    }

    /// Drain the coalesced writes whose window has elapsed (or all of them when the dirty map is at
    /// its cap) and wait for the commit. The engine's ticker calls this; a flush always drains
    /// everything.
    pub async fn flush_due(&self) -> Result<usize> {
        let now = Instant::now();
        let ops = {
            let mut dirty = lock(&self.inner.dirty);
            let force = dirty.len() >= self.inner.options.dirty_map_cap;
            let due_keys: Vec<WriteKey> = dirty
                .iter()
                .filter(|(_, pending)| force || pending.due <= now)
                .map(|(key, _)| key.clone())
                .collect();
            let mut ops = Vec::with_capacity(due_keys.len());
            for key in due_keys {
                if let Some(pending) = dirty.remove(&key) {
                    ops.push(pending.write);
                }
            }
            ops
        };
        let count = ops.len();
        if count == 0 {
            return Ok(0);
        }
        self.send_batch(ops, BatchTier::Coalesced, true).await?;
        Ok(count)
    }

    /// `PRAGMA wal_checkpoint(TRUNCATE)` followed by `PRAGMA optimize`, on the writer connection.
    pub async fn checkpoint(&self) -> Result<Checkpoint> {
        let (ack_tx, ack_rx) = oneshot::channel();
        self.inner
            .tx
            .send(Command::Checkpoint { ack: ack_tx })
            .await
            .map_err(|_| StorageError::WriterLost)?;
        ack_rx.await.map_err(|_| StorageError::WriterLost)?
    }

    /// Produce and verify a `VACUUM INTO` snapshot of the live database on the writer thread.
    ///
    /// The snapshot is a complete, sidecar-free database file (research §10.1) verified by
    /// opening it read-only with `?immutable=1` and running `PRAGMA quick_check`; it is the
    /// primitive behind user export and the pre-migration backup. It runs on the writer
    /// connection, so it cannot race a write.
    pub async fn snapshot(&self, target: &codedon_model::AbsolutePath) -> Result<()> {
        let (ack_tx, ack_rx) = oneshot::channel();
        self.inner
            .tx
            .send(Command::Snapshot {
                target: target.to_string(),
                ack: ack_tx,
            })
            .await
            .map_err(|_| StorageError::WriterLost)?;
        ack_rx.await.map_err(|_| StorageError::WriterLost)?
    }

    /// Flush, checkpoint, and stop the writer thread. Idempotent enough for a shutdown path: a
    /// second call returns [`StorageError::WriterLost`] (the channel is closed).
    pub async fn close(&self) -> Result<()> {
        self.flush().await?;
        let (ack_tx, ack_rx) = oneshot::channel();
        self.inner
            .tx
            .send(Command::Close { ack: ack_tx })
            .await
            .map_err(|_| StorageError::WriterLost)?;
        ack_rx.await.map_err(|_| StorageError::WriterLost)??;
        let thread = lock(&self.inner.thread).take();
        if let Some(thread) = thread {
            thread.join().map_err(|_| StorageError::WriterLost)?;
        }
        Ok(())
    }

    async fn send_batch(
        &self,
        ops: Vec<Write>,
        tier: BatchTier,
        wait_for_ack: bool,
    ) -> Result<Ack> {
        let (ack_tx, ack_rx) = if wait_for_ack {
            let (tx, rx) = oneshot::channel();
            (Some(tx), Some(rx))
        } else {
            (None, None)
        };
        let command = Command::Batch {
            ops,
            tier,
            ack: ack_tx,
        };
        self.inner
            .tx
            .send(command)
            .await
            .map_err(|_| StorageError::WriterLost)?;
        match ack_rx {
            Some(ack_rx) => ack_rx.await.map_err(|_| StorageError::WriterLost)?,
            None => Ok(Ack { rows: 0 }),
        }
    }
}

fn write_class_window(write: &Write, options: &WriteOptions) -> Duration {
    match write.tier() {
        Tier::Tier0 => Duration::ZERO,
        Tier::Coalesced(class) => class.window(options),
    }
}

/// Apply a batch in one transaction. Tier-0 batches switch `synchronous=FULL` on for the
/// transaction and back to `NORMAL` afterwards (research §6.1).
fn apply_batch(connection: &Connection, ops: &[Write], tier: BatchTier) -> Result<Ack> {
    if ops.is_empty() {
        return Ok(Ack { rows: 0 });
    }
    if matches!(tier, BatchTier::Tier0) {
        connection
            .pragma_update(None, "synchronous", "FULL")
            .map_err(|error| StorageError::Sqlite {
                message: error.to_string(),
            })?;
    }
    let outcome = apply_in_transaction(connection, ops);
    if matches!(tier, BatchTier::Tier0) {
        // Restore NORMAL even when the batch failed: the next Tier-0 write raises it again, and a
        // degraded writer must not leave every later coalesced batch fsyncing.
        let restore = connection.pragma_update(None, "synchronous", "NORMAL");
        if let Err(error) = restore {
            return match outcome {
                Ok(_) => Err(StorageError::Sqlite {
                    message: format!("cannot restore synchronous=NORMAL: {error}"),
                }),
                Err(batch_error) => Err(batch_error),
            };
        }
    }
    outcome
}

fn apply_in_transaction(connection: &Connection, ops: &[Write]) -> Result<Ack> {
    let transaction = Transaction::new_unchecked(connection, TransactionBehavior::Immediate)
        .map_err(|error| StorageError::Sqlite {
            message: format!("cannot begin the write transaction: {error}"),
        })?;
    for write in ops {
        apply_write(&transaction, write)?;
    }
    transaction.commit().map_err(|error| StorageError::Sqlite {
        message: format!("cannot commit the write batch: {error}"),
    })?;
    Ok(Ack { rows: ops.len() })
}

fn apply_write(transaction: &Transaction<'_>, write: &Write) -> Result<()> {
    match write {
        Write::UpsertWorkspace(record) => {
            transaction
                .execute(
                    "INSERT INTO workspaces (id, name, root_path, created_at, last_opened_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5) \
                     ON CONFLICT(id) DO UPDATE SET \
                       name = excluded.name, \
                       root_path = excluded.root_path, \
                       last_opened_at = excluded.last_opened_at",
                    rusqlite::params![
                        record.id.as_str(),
                        record.name,
                        record.root.as_str(),
                        record.created_at.as_unix_millis(),
                        record.last_opened_at.map(Timestamp::as_unix_millis),
                    ],
                )
                .map_err(sqlite)?;
        }
        Write::SetWorkspaceTrust(record) => {
            transaction
                .execute(
                    "INSERT INTO workspace_trust (workspace_id, trusted_at, note) \
                     VALUES (?1, ?2, ?3) \
                     ON CONFLICT(workspace_id) DO UPDATE SET \
                       trusted_at = excluded.trusted_at, note = excluded.note",
                    rusqlite::params![
                        record.workspace_id.as_str(),
                        record.trusted_at.as_unix_millis(),
                        record.note,
                    ],
                )
                .map_err(sqlite)?;
        }
        Write::RecordRecentFile(record) => {
            transaction
                .execute(
                    "INSERT INTO recent_files (workspace_id, path, opened_at) \
                     VALUES (?1, ?2, ?3) \
                     ON CONFLICT(workspace_id, path) DO UPDATE SET opened_at = excluded.opened_at",
                    rusqlite::params![
                        record.workspace_id.as_str(),
                        record.path.as_str(),
                        record.opened_at.as_unix_millis(),
                    ],
                )
                .map_err(sqlite)?;
            // The history is bounded per workspace (research phase-b6-settings.md §6.4): keep the
            // newest 100 rows so a long-lived workspace cannot grow the table without limit.
            transaction
                .execute(
                    "DELETE FROM recent_files WHERE workspace_id = ?1 AND path NOT IN ( \
                       SELECT path FROM recent_files WHERE workspace_id = ?1 \
                       ORDER BY opened_at DESC, path DESC LIMIT 100)",
                    rusqlite::params![record.workspace_id.as_str()],
                )
                .map_err(sqlite)?;
        }
        Write::PutSetting(record) => {
            transaction
                .execute(
                    "INSERT INTO settings_kv (key, value, updated_at) VALUES (?1, ?2, ?3) \
                     ON CONFLICT(key) DO UPDATE SET \
                       value = excluded.value, updated_at = excluded.updated_at",
                    rusqlite::params![
                        record.key,
                        json_text(&record.value)?,
                        record.updated_at.as_unix_millis(),
                    ],
                )
                .map_err(sqlite)?;
        }
        Write::UpsertJob(record) => {
            transaction
                .execute(
                    "INSERT INTO jobs \
                       (id, workspace_id, kind, phase, created_at, updated_at, payload, label, \
                        started_at, finished_at, exit_code, error, cancel_requested, argv_json, \
                        argv_redacted, cwd_label, env_names_json, result_json, retried_from) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, \
                             ?16, ?17, ?18, ?19) \
                     ON CONFLICT(id) DO UPDATE SET \
                       workspace_id = excluded.workspace_id, phase = excluded.phase, \
                       updated_at = excluded.updated_at, payload = excluded.payload, \
                       label = excluded.label, started_at = excluded.started_at, \
                       finished_at = excluded.finished_at, exit_code = excluded.exit_code, \
                       error = excluded.error, cancel_requested = excluded.cancel_requested, \
                       argv_json = excluded.argv_json, argv_redacted = excluded.argv_redacted, \
                       cwd_label = excluded.cwd_label, env_names_json = excluded.env_names_json, \
                       result_json = excluded.result_json, retried_from = excluded.retried_from",
                    rusqlite::params![
                        record.id.as_str(),
                        record.workspace_id.as_ref().map(WorkspaceId::as_str),
                        record.kind,
                        record.phase.as_str(),
                        record.created_at.as_unix_millis(),
                        record.updated_at.as_unix_millis(),
                        record.payload.as_ref().map(json_text).transpose()?,
                        record.label,
                        record.started_at.map(Timestamp::as_unix_millis),
                        record.finished_at.map(Timestamp::as_unix_millis),
                        record.exit_code,
                        record.error,
                        i64::from(record.cancel_requested),
                        json_text(&serde_json::Value::Array(
                            record
                                .argv
                                .iter()
                                .map(|argument| serde_json::Value::String(argument.clone()))
                                .collect(),
                        ))?,
                        i64::from(record.argv_redacted),
                        record.cwd_label,
                        json_text(&serde_json::Value::Array(
                            record
                                .env_names
                                .iter()
                                .map(|name| serde_json::Value::String(name.clone()))
                                .collect(),
                        ))?,
                        record.result.as_ref().map(json_text).transpose()?,
                        record.retried_from.as_ref().map(JobId::as_str),
                    ],
                )
                .map_err(sqlite)?;
        }
        Write::DeleteJob(id) => {
            transaction
                .execute(
                    "DELETE FROM jobs WHERE id = ?1",
                    rusqlite::params![id.as_str()],
                )
                .map_err(sqlite)?;
            transaction
                .execute(
                    "DELETE FROM job_logs_meta WHERE job_id = ?1",
                    rusqlite::params![id.as_str()],
                )
                .map_err(sqlite)?;
        }
        Write::UpsertCheck(record) => {
            transaction
                .execute(
                    "INSERT INTO checks (id, workspace_id, job_id, root_label, kind, status, \
                       errors, warnings, cached, duration_ms, result_json, created_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) \
                     ON CONFLICT(id) DO UPDATE SET status = excluded.status, \
                       errors = excluded.errors, warnings = excluded.warnings, \
                       cached = excluded.cached, duration_ms = excluded.duration_ms, \
                       result_json = excluded.result_json",
                    rusqlite::params![
                        record.id,
                        record.workspace_id.as_ref().map(WorkspaceId::as_str),
                        record.job_id.as_ref().map(JobId::as_str),
                        record.root_label,
                        record.kind,
                        record.status,
                        i64::from(record.errors),
                        i64::from(record.warnings),
                        i64::from(record.cached),
                        to_i64(record.duration_ms)?,
                        json_text(&record.result)?,
                        record.created_at.as_unix_millis(),
                    ],
                )
                .map_err(sqlite)?;
        }
        Write::UpsertWorkflowRun(record) => {
            transaction
                .execute(
                    "INSERT INTO workflow_runs (id, workflow_id, definition_sha256, status, \
                       root_label, inputs_json, job_id, resumed_from, resume_mode, error, \
                       created_at, updated_at, started_at, finished_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14) \
                     ON CONFLICT(id) DO UPDATE SET status = excluded.status, \
                       inputs_json = excluded.inputs_json, job_id = excluded.job_id, \
                       error = excluded.error, updated_at = excluded.updated_at, \
                       started_at = excluded.started_at, finished_at = excluded.finished_at, \
                       resumed_from = excluded.resumed_from, resume_mode = excluded.resume_mode",
                    rusqlite::params![
                        record.id,
                        record.workflow_id,
                        record.definition_sha256,
                        record.status,
                        record.root_label,
                        json_text(&record.inputs)?,
                        record.job_id,
                        record.resumed_from,
                        record.resume_mode,
                        record.error,
                        record.created_at.as_unix_millis(),
                        record.updated_at.as_unix_millis(),
                        record.started_at.map(Timestamp::as_unix_millis),
                        record.finished_at.map(Timestamp::as_unix_millis),
                    ],
                )
                .map_err(sqlite)?;
        }
        Write::UpsertWorkflowStep(record) => {
            transaction
                .execute(
                    "INSERT INTO workflow_run_steps (run_id, step_id, seq, status, attempt, \
                       exit_code, note, produces_json, result_json, started_at, finished_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) \
                     ON CONFLICT(run_id, step_id) DO UPDATE SET status = excluded.status, \
                       attempt = excluded.attempt, exit_code = excluded.exit_code, \
                       note = excluded.note, produces_json = excluded.produces_json, \
                       result_json = excluded.result_json, started_at = excluded.started_at, \
                       finished_at = excluded.finished_at",
                    rusqlite::params![
                        record.run_id,
                        record.step_id,
                        to_i64(record.seq)?,
                        record.status,
                        to_i64(record.attempt)?,
                        record.exit_code,
                        record.note,
                        json_text(&record.produces)?,
                        record.result.as_ref().map(json_text).transpose()?,
                        record.started_at.map(Timestamp::as_unix_millis),
                        record.finished_at.map(Timestamp::as_unix_millis),
                    ],
                )
                .map_err(sqlite)?;
        }
        Write::UpsertWorkflowGate(record) => {
            transaction
                .execute(
                    "INSERT INTO workflow_gates (id, run_id, step_id, definition_sha256, \
                       inputs_sha256, nonce, status, prompt, note, decided_by, action_sha256, \
                       created_at, expires_at, decided_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14) \
                     ON CONFLICT(id) DO UPDATE SET status = excluded.status, note = excluded.note, \
                       decided_by = excluded.decided_by, action_sha256 = excluded.action_sha256, \
                       decided_at = excluded.decided_at",
                    rusqlite::params![
                        record.id,
                        record.run_id,
                        record.step_id,
                        record.definition_sha256,
                        record.inputs_sha256,
                        record.nonce,
                        record.status,
                        record.prompt,
                        record.note,
                        record.decided_by,
                        record.action_sha256,
                        record.created_at.as_unix_millis(),
                        record.expires_at.as_unix_millis(),
                        record.decided_at.map(Timestamp::as_unix_millis),
                    ],
                )
                .map_err(sqlite)?;
        }
        Write::UpsertStage(record) => {
            transaction
                .execute(
                    "INSERT INTO sandbox_stages (id, workspace_id, root_path, kind, status, \
                       files, bytes, changed, copy_mode, label, created_at, updated_at, applied_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13) \
                     ON CONFLICT(id) DO UPDATE SET status = excluded.status, files = excluded.files, \
                       bytes = excluded.bytes, changed = excluded.changed, \
                       copy_mode = excluded.copy_mode, label = excluded.label, \
                       updated_at = excluded.updated_at, applied_at = excluded.applied_at",
                    rusqlite::params![
                        record.id,
                        record.workspace_id.as_ref().map(WorkspaceId::as_str),
                        record.root_path.as_str(),
                        record.kind,
                        record.status,
                        to_i64(record.files)?,
                        to_i64(record.bytes)?,
                        to_i64(record.changed)?,
                        record.copy_mode,
                        record.label,
                        record.created_at.as_unix_millis(),
                        record.updated_at.as_unix_millis(),
                        record.applied_at.map(Timestamp::as_unix_millis),
                    ],
                )
                .map_err(sqlite)?;
        }
        Write::DeleteStage(id) => {
            transaction
                .execute(
                    "DELETE FROM sandbox_stages WHERE id = ?1",
                    rusqlite::params![id.as_str()],
                )
                .map_err(sqlite)?;
        }
        Write::UpsertToolConsent(record) => {
            transaction
                .execute(
                    "INSERT INTO tool_consents (tool, granted, granted_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4) \
                     ON CONFLICT(tool) DO UPDATE SET \
                       granted = excluded.granted, updated_at = excluded.updated_at",
                    rusqlite::params![
                        record.tool,
                        i64::from(record.granted),
                        record.granted_at.as_unix_millis(),
                        record.updated_at.as_unix_millis(),
                    ],
                )
                .map_err(sqlite)?;
        }
        Write::UpsertToolInstall(record) => {
            transaction
                .execute(
                    "INSERT INTO tool_installs \
                       (tool, version, install_dir, url, pid, launched_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
                     ON CONFLICT(tool) DO UPDATE SET \
                       version = excluded.version, install_dir = excluded.install_dir, \
                       url = excluded.url, pid = excluded.pid, \
                       launched_at = excluded.launched_at, updated_at = excluded.updated_at",
                    rusqlite::params![
                        record.tool,
                        record.version,
                        record.install_dir,
                        record.url,
                        record.pid,
                        record.launched_at.map(Timestamp::as_unix_millis),
                        record.updated_at.as_unix_millis(),
                    ],
                )
                .map_err(sqlite)?;
        }
        Write::UpsertToolRun(record) => {
            transaction
                .execute(
                    "INSERT INTO tool_runs \
                       (tool, action, job_id, root_label, started_at, finished_at, exit_code, ok, \
                        created_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) \
                     ON CONFLICT(tool, job_id) DO UPDATE SET \
                       action = excluded.action, root_label = excluded.root_label, \
                       started_at = excluded.started_at, finished_at = excluded.finished_at, \
                       exit_code = excluded.exit_code, ok = excluded.ok",
                    rusqlite::params![
                        record.tool,
                        record.action,
                        record.job_id,
                        record.root_label,
                        record.started_at,
                        record.finished_at,
                        record.exit_code,
                        i64::from(record.ok),
                        record.created_at.as_unix_millis(),
                    ],
                )
                .map_err(sqlite)?;
            // Research cap: at most twelve runs per tool are presented and kept.
            transaction
                .execute(
                    "DELETE FROM tool_runs WHERE tool = ?1 AND id NOT IN \
                       (SELECT id FROM tool_runs WHERE tool = ?1 ORDER BY id DESC LIMIT 12)",
                    rusqlite::params![record.tool],
                )
                .map_err(sqlite)?;
        }
        Write::UpsertTaskRun(record) => {
            transaction
                .execute(
                    "INSERT INTO task_runs (root_label, task_id, job_id, created_at) \
                     VALUES (?1, ?2, ?3, ?4)",
                    rusqlite::params![
                        record.root_label,
                        record.task_id,
                        record.job_id,
                        record.created_at.as_unix_millis(),
                    ],
                )
                .map_err(sqlite)?;
            // A long session must not grow one root's history without bound; the newest 200 rows
            // are the presentation window and the job rows remain the truth.
            transaction
                .execute(
                    "DELETE FROM task_runs WHERE root_label = ?1 AND id NOT IN \
                       (SELECT id FROM task_runs WHERE root_label = ?1 ORDER BY id DESC LIMIT 200)",
                    rusqlite::params![record.root_label],
                )
                .map_err(sqlite)?;
        }
        Write::UpsertRecipeRun(record) => {
            transaction
                .execute(
                    "INSERT INTO recipe_runs \
                       (recipe, job_id, exit_code, duration_ms, ran_at, allow_network, \
                        evidence_path, created_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
                     ON CONFLICT(recipe, job_id) DO UPDATE SET \
                       exit_code = excluded.exit_code, duration_ms = excluded.duration_ms, \
                       ran_at = excluded.ran_at, allow_network = excluded.allow_network, \
                       evidence_path = excluded.evidence_path",
                    rusqlite::params![
                        record.recipe,
                        record.job_id,
                        record.exit_code,
                        record.duration_ms.map(to_i64).transpose()?,
                        record.ran_at,
                        i64::from(record.allow_network),
                        record.evidence_path,
                        record.created_at.as_unix_millis(),
                    ],
                )
                .map_err(sqlite)?;
        }
        Write::UpsertJobLogMeta(record) => {
            transaction
                .execute(
                    "INSERT INTO job_logs_meta (job_id, log_path, bytes, truncated, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5) \
                     ON CONFLICT(job_id) DO UPDATE SET \
                       log_path = excluded.log_path, bytes = excluded.bytes, \
                       truncated = excluded.truncated, updated_at = excluded.updated_at",
                    rusqlite::params![
                        record.job_id.as_str(),
                        record.log_path.as_str(),
                        to_i64(record.bytes)?,
                        i64::from(record.truncated),
                        record.updated_at.as_unix_millis(),
                    ],
                )
                .map_err(sqlite)?;
        }
        Write::UpsertAgentSession(record) => {
            transaction
                .execute(
                    "INSERT INTO agent_sessions \
                       (id, workspace_id, adapter, state, events_path, created_at, closed_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
                     ON CONFLICT(id) DO UPDATE SET \
                       state = excluded.state, closed_at = excluded.closed_at, \
                       adapter = excluded.adapter, events_path = excluded.events_path",
                    rusqlite::params![
                        record.id.as_str(),
                        record.workspace_id.as_ref().map(WorkspaceId::as_str),
                        record.adapter,
                        record.state,
                        record.events_path.as_str(),
                        record.created_at.as_unix_millis(),
                        record.closed_at.map(Timestamp::as_unix_millis),
                    ],
                )
                .map_err(sqlite)?;
        }
        Write::UpsertAgentTurn(record) => {
            transaction
                .execute(
                    "INSERT INTO agent_turns \
                       (session_id, seq, started_at, finished_at, outcome) \
                     VALUES (?1, ?2, ?3, ?4, ?5) \
                     ON CONFLICT(session_id, seq) DO UPDATE SET \
                       finished_at = excluded.finished_at, outcome = excluded.outcome",
                    rusqlite::params![
                        record.session_id.as_str(),
                        to_i64(record.seq)?,
                        record.started_at.as_unix_millis(),
                        record.finished_at.map(Timestamp::as_unix_millis),
                        record.outcome,
                    ],
                )
                .map_err(sqlite)?;
        }
        Write::EnqueueAgentQueueItem(record) => {
            transaction
                .execute(
                    "INSERT INTO agent_queue_items \
                       (id, session_id, text, state, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    rusqlite::params![
                        record.id.as_str(),
                        record.session_id.as_str(),
                        record.text,
                        record.state,
                        record.created_at.as_unix_millis(),
                        record.updated_at.as_unix_millis(),
                    ],
                )
                .map_err(sqlite)?;
        }
        Write::UpsertAnnotation(record) => {
            transaction
                .execute(
                    "INSERT INTO annotations \
                       (id, workspace_id, path, line, column, kind, body, created_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
                     ON CONFLICT(id) DO UPDATE SET \
                       path = excluded.path, line = excluded.line, \"column\" = excluded.column, \
                       kind = excluded.kind, body = excluded.body",
                    rusqlite::params![
                        record.id.as_str(),
                        record.workspace_id.as_str(),
                        record.path.as_str(),
                        i64::from(record.line),
                        i64::from(record.column),
                        record.kind,
                        record.body,
                        record.created_at.as_unix_millis(),
                    ],
                )
                .map_err(sqlite)?;
        }
        Write::UpsertReceiptIndex(record) => {
            transaction
                .execute(
                    "INSERT INTO receipts_index \
                       (id, workspace_id, path, verdict, created_at, sealed_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
                     ON CONFLICT(id) DO UPDATE SET \
                       verdict = excluded.verdict, sealed_at = excluded.sealed_at",
                    rusqlite::params![
                        record.id.as_str(),
                        record.workspace_id.as_ref().map(WorkspaceId::as_str),
                        record.path.as_str(),
                        record.verdict.as_str(),
                        record.created_at.as_unix_millis(),
                        record.sealed_at.map(Timestamp::as_unix_millis),
                    ],
                )
                .map_err(sqlite)?;
        }
        Write::UpsertTerminalLayout(record) => {
            transaction
                .execute(
                    "INSERT INTO terminal_layouts (id, workspace_id, layout, updated_at) \
                     VALUES (?1, ?2, ?3, ?4) \
                     ON CONFLICT(id) DO UPDATE SET \
                       workspace_id = excluded.workspace_id, layout = excluded.layout, \
                       updated_at = excluded.updated_at",
                    rusqlite::params![
                        record.id.as_str(),
                        record.workspace_id.as_ref().map(WorkspaceId::as_str),
                        json_text(&record.layout)?,
                        record.updated_at.as_unix_millis(),
                    ],
                )
                .map_err(sqlite)?;
        }
        Write::UpsertHarness(record) => {
            transaction
                .execute(
                    "INSERT INTO harness_registry (harness, version, detected_at, path) \
                     VALUES (?1, ?2, ?3, ?4) \
                     ON CONFLICT(harness) DO UPDATE SET \
                       version = excluded.version, detected_at = excluded.detected_at, \
                       path = excluded.path",
                    rusqlite::params![
                        record.harness,
                        record.version,
                        record.detected_at.as_unix_millis(),
                        record.path.as_ref().map(AbsolutePath::as_str),
                    ],
                )
                .map_err(sqlite)?;
        }
        Write::AppendAudit(record) => {
            transaction
                .execute(
                    "INSERT INTO audit_log (at, kind, detail, session_id) VALUES (?1, ?2, ?3, ?4)",
                    rusqlite::params![
                        record.at.as_unix_millis(),
                        record.kind,
                        record.detail.as_ref().map(json_text).transpose()?,
                        record.session_id.as_ref().map(SessionId::as_str),
                    ],
                )
                .map_err(sqlite)?;
        }
    }
    Ok(())
}

fn sqlite(error: rusqlite::Error) -> StorageError {
    StorageError::Sqlite {
        message: error.to_string(),
    }
}

fn json_text(value: &serde_json::Value) -> Result<String> {
    serde_json::to_string(value).map_err(|error| StorageError::Sqlite {
        message: format!("cannot serialise a JSON column: {error}"),
    })
}

fn to_i64(value: u64) -> Result<i64> {
    i64::try_from(value).map_err(|_| StorageError::Sqlite {
        message: format!("{value} does not fit SQLite's INTEGER"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{self, Table};

    /// A throw-away data directory for the unit tests below.
    fn temp_data_dir() -> (tempfile::TempDir, AbsolutePath) {
        crate::test_temp::temp_data_dir()
    }

    fn open(data_dir: &AbsolutePath) -> rusqlite::Connection {
        db::open_writer(data_dir).expect("open writer")
    }

    fn migrate(connection: &mut rusqlite::Connection) {
        crate::migrations::run(
            connection,
            crate::migrations::MIGRATIONS,
            &crate::migrations::MigrationOptions::without_snapshots("test-binary"),
        )
        .expect("migrate");
    }

    fn stamp(millis: i64) -> Timestamp {
        Timestamp::from_unix_millis(millis).expect("timestamp")
    }

    fn audit(kind: &str) -> Write {
        Write::AppendAudit(AuditRecord {
            at: stamp(1_700_000_000_000),
            kind: kind.to_string(),
            detail: None,
            session_id: None,
        })
    }

    fn setting(key: &str, value: &str) -> Write {
        Write::PutSetting(SettingRecord {
            key: key.to_string(),
            value: serde_json::Value::String(value.to_string()),
            updated_at: stamp(1_700_000_000_000),
        })
    }

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime")
    }

    #[test]
    fn two_thousand_rows_commit_in_one_flushed_batch() {
        let (_temp, data_dir) = temp_data_dir();
        let mut connection = open(&data_dir);
        migrate(&mut connection);
        let handle = start(connection, WriteOptions::default());
        let runtime = runtime();
        runtime.block_on(async {
            for index in 0..2_000 {
                handle
                    .queue(setting(&format!("key-{index:04}"), "value"))
                    .expect("queue");
            }
            assert_eq!(handle.pending_len(), 2_000);
            let started = Instant::now();
            handle.flush().await.expect("flush");
            let elapsed = started.elapsed();
            eprintln!(
                "[gate] write-behind: 2,000 settings rows through the channel in {elapsed:?}"
            );
            assert!(
                elapsed < Duration::from_secs(5),
                "a 2,000-row batch took {elapsed:?}; batching is supposed to be milliseconds"
            );
            assert_eq!(handle.pending_len(), 0);
        });
        let reader = db::ReadOnly::open(&data_dir).expect("reader");
        assert_eq!(reader.count(Table::SettingsKv).expect("count"), 2_000);
        assert_eq!(
            reader.setting("key-0000").expect("setting").as_deref(),
            Some("\"value\"")
        );
        runtime.block_on(handle.close()).expect("close");
    }

    #[test]
    fn a_queued_key_coalesces_to_the_last_write() {
        let (_temp, data_dir) = temp_data_dir();
        let mut connection = open(&data_dir);
        migrate(&mut connection);
        let handle = start(connection, WriteOptions::default());
        let runtime = runtime();
        runtime.block_on(async {
            handle.queue(setting("theme", "light")).expect("queue 1");
            handle.queue(setting("theme", "dark")).expect("queue 2");
            handle.queue(setting("other", "x")).expect("queue 3");
            assert_eq!(
                handle.pending_len(),
                2,
                "same key coalesces in the dirty map"
            );
            handle.flush().await.expect("flush");
        });
        let reader = db::ReadOnly::open(&data_dir).expect("reader");
        assert_eq!(reader.count(Table::SettingsKv).expect("count"), 2);
        assert_eq!(
            reader.setting("theme").expect("setting").as_deref(),
            Some("\"dark\""),
            "last write wins"
        );
        runtime.block_on(handle.close()).expect("close");
    }

    #[test]
    fn tier0_acks_only_after_the_commit_and_preserves_order() {
        let (_temp, data_dir) = temp_data_dir();
        let mut connection = open(&data_dir);
        migrate(&mut connection);
        let handle = start(connection, WriteOptions::default());
        let runtime = runtime();
        runtime.block_on(async {
            let mut durations = Vec::new();
            for index in 0..20 {
                let started = Instant::now();
                let ack = handle
                    .execute(audit(&format!("event-{index:02}")))
                    .await
                    .expect("tier0 write");
                durations.push(started.elapsed());
                assert_eq!(ack.rows, 1);
                // The ack means committed: an independent read-only connection sees the row now.
                let reader = db::ReadOnly::open(&data_dir).expect("reader");
                let entries = reader.audit_kinds().expect("audit");
                assert_eq!(entries.len(), index + 1);
                assert_eq!(entries[index], format!("event-{index:02}"));
            }
            durations.sort_unstable();
            let total: Duration = durations.iter().sum();
            eprintln!(
                "[gate] tier0: {} single-row commits in {total:?}; p50 {:?}, p95 {:?}",
                durations.len(),
                durations[durations.len() / 2],
                durations[(durations.len() * 95) / 100],
            );
        });
        let reader = db::ReadOnly::open(&data_dir).expect("reader");
        let kinds = reader.audit_kinds().expect("audit");
        let expected: Vec<String> = (0..20).map(|index| format!("event-{index:02}")).collect();
        assert_eq!(kinds, expected, "Tier-0 submission order is commit order");
        assert_eq!(reader.count(Table::AuditLog).expect("count"), 20);
        runtime.block_on(handle.close()).expect("close");
    }

    #[test]
    fn a_write_error_degrades_storage_and_refuses_new_tier0_work() {
        let (_temp, data_dir) = temp_data_dir();
        let mut connection = open(&data_dir);
        migrate(&mut connection);
        let handle = start(connection, WriteOptions::default());
        let runtime = runtime();
        runtime.block_on(async {
            // A foreign-key violation is a deterministic SQLite error.
            let orphan = Write::UpsertAgentTurn(AgentTurnRecord {
                session_id: SessionId::mint(),
                seq: 0,
                started_at: stamp(1),
                finished_at: None,
                outcome: None,
            });
            let error = handle.execute(orphan).await.expect_err("fk violation");
            assert_eq!(error.code(), "db_sqlite_failed");
            assert!(
                matches!(handle.status(), WriteStatus::Degraded { .. }),
                "status: {:?}",
                handle.status()
            );
            // New Tier-0 work is refused with the degraded reason, not silently accepted.
            let error = handle
                .execute(audit("after-failure"))
                .await
                .expect_err("degraded");
            assert_eq!(error.code(), "storage_degraded");
            // The writer thread is still alive: a coalesced write that succeeds clears the state.
            handle.queue(setting("recovered", "yes")).expect("queue");
            handle
                .flush()
                .await
                .expect("a good batch recovers the writer");
            assert_eq!(handle.status(), WriteStatus::Ready);
            let ack = handle
                .execute(audit("after-recovery"))
                .await
                .expect("tier0");
            assert_eq!(ack.rows, 1);
        });
        runtime.block_on(handle.close()).expect("close");
    }

    #[test]
    fn a_saturated_channel_times_out_tier0_without_busy_waiting() {
        let (_temp, data_dir) = temp_data_dir();
        let mut connection = open(&data_dir);
        migrate(&mut connection);
        let (release, gated) = std::sync::mpsc::channel();
        let options = WriteOptions {
            channel_capacity: 1,
            tier0_deadline: Duration::from_millis(50),
            ..WriteOptions::default()
        };
        let handle = start_gated(connection, options, gated);
        // Fill the bounded channel directly: the writer thread is parked before its loop, so the
        // capacity-1 channel stays full and the next Tier-0 submit must hit its deadline.
        handle
            .inner
            .tx
            .try_send(Command::Batch {
                ops: vec![audit("occupies-the-channel")],
                tier: BatchTier::Tier0,
                ack: None,
            })
            .expect("the channel has one slot");
        let runtime = runtime();
        runtime.block_on(async {
            let started = Instant::now();
            let error = handle
                .execute(audit("times-out"))
                .await
                .expect_err("a full channel must hit the Tier-0 deadline");
            assert_eq!(error.code(), "storage_busy");
            assert!(
                started.elapsed() < Duration::from_secs(1),
                "the deadline is bounded, not a busy wait"
            );
            // Release the writer: it drains the queued command and serves new work again.
            release.send(()).expect("release");
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                match handle.execute(audit("after-release")).await {
                    Ok(ack) => {
                        assert_eq!(ack.rows, 1);
                        break;
                    }
                    Err(error) if error.code() == "storage_busy" => {
                        assert!(Instant::now() < deadline, "writer did not recover");
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                    Err(other) => panic!("unexpected error after release: {other:?}"),
                }
            }
        });
        runtime.block_on(handle.close()).expect("close");
    }

    #[test]
    fn a_shutdown_flushes_queued_writes_and_checkpoints_the_wal() {
        let (_temp, data_dir) = temp_data_dir();
        let mut connection = open(&data_dir);
        migrate(&mut connection);
        let handle = start(connection, WriteOptions::default());
        let runtime = runtime();
        runtime.block_on(async {
            for index in 0..10 {
                handle
                    .queue(setting(&format!("k{index}"), "v"))
                    .expect("queue");
                handle
                    .execute(audit(&format!("a{index}")))
                    .await
                    .expect("audit");
            }
            // Nothing flushed yet: the flush must happen inside close().
            assert_eq!(handle.pending_len(), 10);
            let checkpoint = handle.checkpoint().await.expect("checkpoint");
            assert_eq!(checkpoint.busy, 0);
            assert!(checkpoint.is_complete(), "{checkpoint}");
            handle.close().await.expect("close");
        });
        let reader = db::ReadOnly::open(&data_dir).expect("reader");
        assert_eq!(reader.count(Table::SettingsKv).expect("count"), 10);
        assert_eq!(reader.count(Table::AuditLog).expect("count"), 10);
        assert_eq!(handle.status(), WriteStatus::Closed);
    }

    #[test]
    fn a_tier0_write_submitted_through_queue_is_a_programming_error() {
        let (_temp, data_dir) = temp_data_dir();
        let mut connection = open(&data_dir);
        migrate(&mut connection);
        let handle = start(connection, WriteOptions::default());
        let error = handle.queue(audit("nope")).expect_err("wrong tier");
        assert_eq!(error.code(), "storage_wrong_tier");
        let runtime = runtime();
        runtime.block_on(handle.close()).expect("close");
    }

    #[test]
    fn flush_due_respects_the_windows_and_forces_past_the_cap() {
        let (_temp, data_dir) = temp_data_dir();
        let mut connection = open(&data_dir);
        migrate(&mut connection);
        let options = WriteOptions {
            state_window: Duration::from_millis(10_000),
            documents_window: Duration::from_millis(10_000),
            dirty_map_cap: 3,
            ..WriteOptions::default()
        };
        let handle = start(connection, options);
        let runtime = runtime();
        runtime.block_on(async {
            handle.queue(setting("a", "1")).expect("queue");
            // The window has not elapsed, so a tick commits nothing.
            assert_eq!(handle.flush_due().await.expect("tick"), 0);
            assert_eq!(handle.pending_len(), 1);
            // Filling past the dirty-map cap forces the flush on the next tick.
            handle.queue(setting("b", "1")).expect("queue");
            handle.queue(setting("c", "1")).expect("queue");
            let forced = handle.flush_due().await.expect("forced tick");
            assert_eq!(forced, 3, "the cap forces every pending write out");
            assert_eq!(handle.pending_len(), 0);
        });
        let reader = db::ReadOnly::open(&data_dir).expect("reader");
        assert_eq!(reader.count(Table::SettingsKv).expect("count"), 3);
        runtime.block_on(handle.close()).expect("close");
    }

    #[test]
    fn the_dirty_map_cap_refuses_new_keys_instead_of_blocking() {
        let (_temp, data_dir) = temp_data_dir();
        let mut connection = open(&data_dir);
        migrate(&mut connection);
        let options = WriteOptions {
            dirty_map_cap: 2,
            ..WriteOptions::default()
        };
        let handle = start(connection, options);
        handle.queue(setting("a", "1")).expect("queue a");
        handle.queue(setting("b", "1")).expect("queue b");
        let error = handle.queue(setting("c", "1")).expect_err("cap");
        assert_eq!(error.code(), "storage_busy");
        // Replacing an existing key is still allowed (the map does not grow).
        handle.queue(setting("a", "2")).expect("replace");
        let runtime = runtime();
        runtime.block_on(handle.close()).expect("close");
    }

    #[test]
    fn every_write_variant_maps_to_its_table_tier_and_key() {
        // A compile-and-shape test: the typed API covers every initial table except the ledger.
        let workspace = WorkspaceId::mint();
        let session = SessionId::mint();
        let job = JobId::mint();
        let receipt = ReceiptId::mint();
        let root = codedon_model::RootRelativePath::parse("src/main.rs").expect("relative");
        let absolute =
            AbsolutePath::parse_host(&std::env::temp_dir().to_string_lossy()).expect("absolute");
        let stamp = stamp(1_700_000_000_000);
        let writes = vec![
            Write::UpsertWorkspace(WorkspaceRecord {
                id: workspace.clone(),
                name: "w".to_string(),
                root: absolute.clone(),
                created_at: stamp,
                last_opened_at: None,
            }),
            Write::SetWorkspaceTrust(WorkspaceTrustRecord {
                workspace_id: workspace.clone(),
                trusted_at: stamp,
                note: None,
            }),
            Write::RecordRecentFile(RecentFileRecord {
                workspace_id: workspace.clone(),
                path: root.clone(),
                opened_at: stamp,
            }),
            setting("k", "v"),
            Write::UpsertJob(JobRecord {
                id: job.clone(),
                workspace_id: Some(workspace.clone()),
                kind: "index".to_string(),
                phase: JobPhase::Queued,
                created_at: stamp,
                updated_at: stamp,
                payload: None,
                label: None,
                started_at: None,
                finished_at: None,
                exit_code: None,
                error: None,
                cancel_requested: false,
                argv: Vec::new(),
                argv_redacted: false,
                cwd_label: None,
                env_names: Vec::new(),
                result: None,
                retried_from: None,
            }),
            Write::UpsertJobLogMeta(JobLogMetaRecord {
                job_id: job.clone(),
                log_path: absolute.clone(),
                bytes: 0,
                truncated: false,
                updated_at: stamp,
            }),
            Write::UpsertAgentSession(AgentSessionRecord {
                id: session.clone(),
                workspace_id: Some(workspace.clone()),
                adapter: "fake".to_string(),
                state: "open".to_string(),
                events_path: absolute.clone(),
                created_at: stamp,
                closed_at: None,
            }),
            Write::UpsertAgentTurn(AgentTurnRecord {
                session_id: session.clone(),
                seq: 1,
                started_at: stamp,
                finished_at: None,
                outcome: None,
            }),
            Write::EnqueueAgentQueueItem(AgentQueueItemRecord {
                id: OpaqueId::parse("q1").expect("opaque id"),
                session_id: session.clone(),
                text: "hello".to_string(),
                state: "queued".to_string(),
                created_at: stamp,
                updated_at: stamp,
            }),
            Write::UpsertAnnotation(AnnotationRecord {
                id: OpaqueId::parse("a1").expect("opaque id"),
                workspace_id: workspace.clone(),
                path: root.clone(),
                line: 0,
                column: 0,
                kind: "note".to_string(),
                body: "b".to_string(),
                created_at: stamp,
            }),
            Write::UpsertReceiptIndex(ReceiptIndexRecord {
                id: receipt,
                workspace_id: Some(workspace.clone()),
                path: absolute.clone(),
                verdict: ReceiptVerdict::Verified,
                created_at: stamp,
                sealed_at: Some(stamp),
            }),
            Write::UpsertTerminalLayout(TerminalLayoutRecord {
                id: OpaqueId::parse("t1").expect("opaque id"),
                workspace_id: Some(workspace.clone()),
                layout: serde_json::json!({"tabs": []}),
                updated_at: stamp,
            }),
            Write::UpsertHarness(HarnessRecord {
                harness: "opencode".to_string(),
                version: "1".to_string(),
                detected_at: stamp,
                path: Some(absolute.clone()),
            }),
            audit("note"),
            // Phase B3: every new table has a typed write.
            Write::UpsertCheck(CheckRecord {
                id: "check-1".to_string(),
                workspace_id: Some(workspace.clone()),
                job_id: Some(job.clone()),
                root_label: "workspace:test".to_string(),
                kind: "check".to_string(),
                status: "pass".to_string(),
                errors: 0,
                warnings: 0,
                cached: false,
                duration_ms: 1,
                result: serde_json::json!({"schema": "check-result/1"}),
                created_at: stamp,
            }),
            Write::UpsertWorkflowRun(WorkflowRunRecord {
                id: "run-1".to_string(),
                workflow_id: "map".to_string(),
                definition_sha256: "0".repeat(64),
                status: "running".to_string(),
                root_label: "workspace:test".to_string(),
                inputs: serde_json::json!({"root": "workspace:test"}),
                job_id: None,
                resumed_from: None,
                resume_mode: None,
                error: None,
                created_at: stamp,
                updated_at: stamp,
                started_at: Some(stamp),
                finished_at: None,
            }),
            Write::UpsertWorkflowStep(WorkflowStepRecord {
                run_id: "run-1".to_string(),
                step_id: "map".to_string(),
                seq: 0,
                status: "pending".to_string(),
                attempt: 0,
                exit_code: None,
                note: None,
                produces: serde_json::json!([]),
                result: None,
                started_at: None,
                finished_at: None,
            }),
            Write::UpsertWorkflowGate(WorkflowGateRecord {
                id: "gate-1".to_string(),
                run_id: "run-1".to_string(),
                step_id: "gate".to_string(),
                definition_sha256: "0".repeat(64),
                inputs_sha256: "1".repeat(64),
                nonce: "n".to_string(),
                status: "pending".to_string(),
                prompt: "review".to_string(),
                note: None,
                decided_by: None,
                action_sha256: None,
                created_at: stamp,
                expires_at: stamp,
                decided_at: None,
            }),
            Write::UpsertStage(StageRecord {
                id: "stage-1".to_string(),
                workspace_id: Some(workspace.clone()),
                root_path: absolute,
                kind: "copy".to_string(),
                status: "ready".to_string(),
                files: 1,
                bytes: 1,
                changed: 1,
                copy_mode: Some("copy".to_string()),
                label: None,
                created_at: stamp,
                updated_at: stamp,
                applied_at: None,
            }),
        ];
        let mut tables: Vec<Table> = writes.iter().map(Write::table).collect();
        tables.sort_unstable();
        tables.dedup();
        let mut initial: Vec<Table> = Table::initial()
            .iter()
            .copied()
            .filter(|table| *table != Table::SchemaMigrations)
            .collect();
        initial.sort_unstable();
        assert_eq!(tables, initial, "every initial table has a typed write");
        let tier0: Vec<&'static str> = writes
            .iter()
            .filter(|write| write.tier() == Tier::Tier0)
            .map(Write::kind)
            .collect();
        assert_eq!(
            tier0,
            vec![
                "upsert_job",
                "enqueue_agent_queue_item",
                "upsert_receipt_index",
                "append_audit",
                "upsert_workflow_run",
                "upsert_workflow_step",
                "upsert_workflow_gate"
            ]
        );
        // Keys are unique for upserts and stable for identical records.
        assert_eq!(
            writes[0].coalesce_key(),
            writes[0].coalesce_key(),
            "keys are deterministic"
        );
        assert_eq!(writes[8].coalesce_key().key, "q1");
        assert_eq!(
            codedon_model::BufferId::mint().as_str().len(),
            36,
            "BufferId is a 32-hex body plus the prefix"
        );
    }

    #[test]
    fn the_b5_rows_round_trip_through_the_writer_and_the_typed_readers() {
        let (_temp, data_dir) = temp_data_dir();
        let mut connection = open(&data_dir);
        migrate(&mut connection);
        let handle = start(connection, WriteOptions::default());
        let runtime = runtime();
        let stamp = stamp(1_700_000_000_000);
        runtime.block_on(async {
            // The consent row is a Tier-0 upsert: first grant, then revoke replaces it.
            handle
                .execute(Write::UpsertToolConsent(ToolConsentRecord {
                    tool: "rea".to_string(),
                    granted: true,
                    granted_at: stamp,
                    updated_at: stamp,
                }))
                .await
                .expect("grant");
            handle
                .execute(Write::UpsertToolConsent(ToolConsentRecord {
                    tool: "rea".to_string(),
                    granted: false,
                    granted_at: stamp,
                    updated_at: stamp,
                }))
                .await
                .expect("revoke");
            handle
                .execute(Write::UpsertToolInstall(ToolInstallRecord {
                    tool: "rea".to_string(),
                    version: Some("6.9.0".to_string()),
                    install_dir: Some("C:/data/tools/rea".to_string()),
                    url: Some("http://127.0.0.1:7799/mcp".to_string()),
                    pid: Some(4242),
                    launched_at: Some(stamp),
                    updated_at: stamp,
                }))
                .await
                .expect("install");
            handle
                .execute(Write::UpsertToolRun(ToolRunRecord {
                    tool: "floorplan".to_string(),
                    action: "map".to_string(),
                    job_id: "job-1".to_string(),
                    root_label: Some("workspace:ws-1".to_string()),
                    started_at: Some("2026-12-02T00:00:00.000Z".to_string()),
                    finished_at: None,
                    exit_code: None,
                    ok: false,
                    created_at: stamp,
                }))
                .await
                .expect("tool run");
            handle
                .execute(Write::UpsertTaskRun(TaskRunRecord {
                    root_label: "workspace:ws-1".to_string(),
                    task_id: "cargo:test".to_string(),
                    job_id: "job-2".to_string(),
                    created_at: stamp,
                }))
                .await
                .expect("task run");
            handle
                .execute(Write::UpsertRecipeRun(RecipeRunRecord {
                    recipe: "psd-roundtrip".to_string(),
                    job_id: "job-3".to_string(),
                    exit_code: Some(0),
                    duration_ms: Some(1_234),
                    ran_at: "2026-12-02T00:00:00.000Z".to_string(),
                    allow_network: false,
                    evidence_path: Some("C:/data/evidence/recipes/r.json".to_string()),
                    created_at: stamp,
                }))
                .await
                .expect("recipe run");
        });
        let reader = db::ReadOnly::open(&data_dir).expect("reader");
        let consents = reader.tool_consents().expect("consents");
        assert_eq!(consents.get("rea"), Some(&false), "the revoke wins");
        let install = reader.tool_install("rea").expect("install").expect("row");
        assert_eq!(install.version.as_deref(), Some("6.9.0"));
        assert_eq!(install.pid, Some(4242));
        let runs = reader.tool_runs(None, 12).expect("tool runs");
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].action, "map");
        assert_eq!(runs[0].root_label.as_deref(), Some("workspace:ws-1"));
        let tasks = reader
            .task_runs(Some("workspace:ws-1"), 12)
            .expect("task runs");
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].task_id, "cargo:test");
        let recipes = reader.recipe_runs(None, 12).expect("recipe runs");
        assert_eq!(recipes.len(), 1);
        assert_eq!(recipes[0].duration_ms, Some(1_234));
        assert!(!recipes[0].allow_network);
        runtime.block_on(handle.close()).expect("close");
    }
}
