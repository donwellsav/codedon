//! Events: the envelope and the typed payload vocabulary.
//!
//! The wire shape is stable and deliberately flat:
//!
//! ```json
//! {
//!   "id": "evt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
//!   "seq": 42,
//!   "type": "file.changed",
//!   "workspace": "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
//!   "ts": "2026-12-02T11:41:42.123Z",
//!   "payload": { "workspace": "ws-…", "path": "src/main.rs", "kind": "file" }
//! }
//! ```
//!
//! `type` is the only discriminator; `payload` is the typed body that belongs to it. The
//! invariant (the payload family matches the event type family) is enforced on construction
//! *and* on deserialization, and **an unknown `type` is a hard error**: a client must never
//! guess what a new event means, so this is fail-closed until the contract revision announces
//! the new type.
//!
//! `seq` is the monotonic sequence number of the stream the event belongs to (the SSE
//! `Last-Event-ID`/replay cursor); `id` is the globally unique id of the event itself. They are
//! different on purpose: replay resumes by sequence, logs deduplicate by id.

use serde::de::Error as _;
use serde::ser::SerializeStruct;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::file::{FileDigest, FileKind};
use crate::id::{DapSessionId, EventId, JobId, SessionId, TermSessionId, WorkspaceId};
use crate::job::JobPhase;
use crate::path::RootRelativePath;
use crate::time::Timestamp;

/// The closed set of event types the v1 contract defines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EventType {
    /// A workspace was registered.
    WorkspaceCreated,
    /// A workspace was opened.
    WorkspaceOpened,
    /// A workspace was closed.
    WorkspaceClosed,
    /// A file appeared.
    FileCreated,
    /// A file's content changed.
    FileChanged,
    /// A file was deleted.
    FileDeleted,
    /// A file or directory was renamed.
    FileRenamed,
    /// A job was accepted.
    JobQueued,
    /// A job started running.
    JobStarted,
    /// A job finished successfully.
    JobFinished,
    /// A job failed.
    JobFailed,
    /// An agent session started.
    AgentStarted,
    /// An agent emitted a transcript event.
    AgentEvent,
    /// An agent session finished.
    AgentFinished,
    /// The code index committed a batch (schema revision 5, scaffold step 8).
    IndexProgress,
    /// The code index finished a build and is usable.
    IndexReady,
    /// The code index was deleted/rebuilt (analyzer change, corruption, explicit rebuild).
    IndexRebuilt,
    /// A code-index cap cut the build (reported, never silently truncated).
    IndexLimit,
    /// A language server changed state (started/ready/failed/reaped).
    LspServerChanged,
    /// A language server published diagnostics (UTF-16 ranges).
    LspDiagnostics,
    /// A language server reported progress.
    LspProgress,
    /// A durable job changed phase (schema revision 10, phase B3). Carries the previous phase and
    /// the exit code so the UI never has to merge state locally.
    JobPhase,
    /// A durable job's log grew or crossed its truncation cap (schema revision 10).
    JobLogMeta,
    /// A workflow run changed status (schema revision 10).
    WorkflowRun,
    /// A workflow gate became pending or was decided (schema revision 10).
    WorkflowGate,
    /// A check run finished (schema revision 10).
    CheckFinished,
    /// A staged workspace changed: created, applied, discarded or refreshed (schema revision 10).
    StageChanged,
    /// A debug session stopped (schema revision 11, phase B4).
    DapStopped,
    /// A debug session continued (schema revision 11).
    DapContinued,
    /// A debug session produced console output (schema revision 11).
    DapOutput,
    /// The debuggee exited (schema revision 11).
    DapExited,
    /// A debug session terminated (schema revision 11).
    DapTerminated,
    /// A debug session's breakpoints were verified, relocated or removed (schema revision 11).
    DapBreakpointsChanged,
    /// A debug session's thread list changed (schema revision 11).
    DapThreadsChanged,
    /// `runInTerminal` created a terminal (schema revision 11).
    DapTerminal,
    /// A detected tool's status changed — installed, missing, needs a build (schema revision 12,
    /// phase B5).
    ToolStatus,
    /// A tool consent grant was made or revoked (schema revision 12). The only new event family
    /// B5 adds: a task/tool/convert/recipe/scan *run* is a `job.*` event like every other job.
    ToolConsent,
    /// A git mutation succeeded (schema revision 15, phase B8.1): stage/unstage/discard of a hunk,
    /// a whole-path stage/unstage, a commit or a checkout. Carries the workspace, the operation and
    /// the path when one applies, so the SCM panel refreshes without polling.
    GitChanged,
}

/// The payload family an event type belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EventFamily {
    /// `workspace.*`
    Workspace,
    /// `file.*`
    File,
    /// `job.*`
    Job,
    /// `agent.*`
    Agent,
    /// `index.*`
    Index,
    /// `lsp.*`
    Lsp,
    /// `workflow.*` (schema revision 10)
    Workflow,
    /// `check.*` (schema revision 10)
    Check,
    /// `stage.*` (schema revision 10)
    Stage,
    /// `dap.*` (schema revision 11)
    Dap,
    /// `tool.*` (schema revision 12, phase B5)
    Tool,
    /// `git.*` (schema revision 15, phase B8.1)
    Git,
}

impl EventFamily {
    /// The family name used in messages.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Workspace => "workspace",
            Self::File => "file",
            Self::Job => "job",
            Self::Agent => "agent",
            Self::Index => "index",
            Self::Lsp => "lsp",
            Self::Workflow => "workflow",
            Self::Check => "check",
            Self::Stage => "stage",
            Self::Dap => "dap",
            Self::Tool => "tool",
            Self::Git => "git",
        }
    }
}

impl EventType {
    /// The wire string (`file.changed`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WorkspaceCreated => "workspace.created",
            Self::WorkspaceOpened => "workspace.opened",
            Self::WorkspaceClosed => "workspace.closed",
            Self::FileCreated => "file.created",
            Self::FileChanged => "file.changed",
            Self::FileDeleted => "file.deleted",
            Self::FileRenamed => "file.renamed",
            Self::JobQueued => "job.queued",
            Self::JobStarted => "job.started",
            Self::JobFinished => "job.finished",
            Self::JobFailed => "job.failed",
            Self::AgentStarted => "agent.started",
            Self::AgentEvent => "agent.event",
            Self::AgentFinished => "agent.finished",
            Self::IndexProgress => "index.progress",
            Self::IndexReady => "index.ready",
            Self::IndexRebuilt => "index.rebuilt",
            Self::IndexLimit => "index.limit",
            Self::LspServerChanged => "lsp.server_changed",
            Self::LspDiagnostics => "lsp.diagnostics",
            Self::LspProgress => "lsp.progress",
            Self::JobPhase => "job.phase",
            Self::JobLogMeta => "job.log_meta",
            Self::WorkflowRun => "workflow.run",
            Self::WorkflowGate => "workflow.gate",
            Self::CheckFinished => "check.finished",
            Self::StageChanged => "stage.changed",
            Self::DapStopped => "dap.stopped",
            Self::DapContinued => "dap.continued",
            Self::DapOutput => "dap.output",
            Self::DapExited => "dap.exited",
            Self::DapTerminated => "dap.terminated",
            Self::DapBreakpointsChanged => "dap.breakpoints_changed",
            Self::DapThreadsChanged => "dap.threads_changed",
            Self::DapTerminal => "dap.terminal",
            Self::ToolStatus => "tool.status",
            Self::ToolConsent => "tool.consent",
            Self::GitChanged => "git.changed",
        }
    }

    /// The family this type's payload must belong to.
    #[must_use]
    pub const fn family(self) -> EventFamily {
        match self {
            Self::WorkspaceCreated | Self::WorkspaceOpened | Self::WorkspaceClosed => {
                EventFamily::Workspace
            }
            Self::FileCreated | Self::FileChanged | Self::FileDeleted | Self::FileRenamed => {
                EventFamily::File
            }
            Self::JobQueued | Self::JobStarted | Self::JobFinished | Self::JobFailed => {
                EventFamily::Job
            }
            Self::AgentStarted | Self::AgentEvent | Self::AgentFinished => EventFamily::Agent,
            Self::IndexProgress | Self::IndexReady | Self::IndexRebuilt | Self::IndexLimit => {
                EventFamily::Index
            }
            Self::LspServerChanged | Self::LspDiagnostics | Self::LspProgress => EventFamily::Lsp,
            Self::JobPhase | Self::JobLogMeta => EventFamily::Job,
            Self::WorkflowRun | Self::WorkflowGate => EventFamily::Workflow,
            Self::CheckFinished => EventFamily::Check,
            Self::StageChanged => EventFamily::Stage,
            Self::DapStopped
            | Self::DapContinued
            | Self::DapOutput
            | Self::DapExited
            | Self::DapTerminated
            | Self::DapBreakpointsChanged
            | Self::DapThreadsChanged
            | Self::DapTerminal => EventFamily::Dap,
            Self::ToolStatus | Self::ToolConsent => EventFamily::Tool,
            Self::GitChanged => EventFamily::Git,
        }
    }

    /// Parse a wire string. Unknown types fail closed.
    pub fn parse(text: &str) -> Result<Self, EventError> {
        match text {
            "workspace.created" => Ok(Self::WorkspaceCreated),
            "workspace.opened" => Ok(Self::WorkspaceOpened),
            "workspace.closed" => Ok(Self::WorkspaceClosed),
            "file.created" => Ok(Self::FileCreated),
            "file.changed" => Ok(Self::FileChanged),
            "file.deleted" => Ok(Self::FileDeleted),
            "file.renamed" => Ok(Self::FileRenamed),
            "job.queued" => Ok(Self::JobQueued),
            "job.started" => Ok(Self::JobStarted),
            "job.finished" => Ok(Self::JobFinished),
            "job.failed" => Ok(Self::JobFailed),
            "agent.started" => Ok(Self::AgentStarted),
            "agent.event" => Ok(Self::AgentEvent),
            "agent.finished" => Ok(Self::AgentFinished),
            "index.progress" => Ok(Self::IndexProgress),
            "index.ready" => Ok(Self::IndexReady),
            "index.rebuilt" => Ok(Self::IndexRebuilt),
            "index.limit" => Ok(Self::IndexLimit),
            "lsp.server_changed" => Ok(Self::LspServerChanged),
            "lsp.diagnostics" => Ok(Self::LspDiagnostics),
            "lsp.progress" => Ok(Self::LspProgress),
            "job.phase" => Ok(Self::JobPhase),
            "job.log_meta" => Ok(Self::JobLogMeta),
            "workflow.run" => Ok(Self::WorkflowRun),
            "workflow.gate" => Ok(Self::WorkflowGate),
            "check.finished" => Ok(Self::CheckFinished),
            "stage.changed" => Ok(Self::StageChanged),
            "dap.stopped" => Ok(Self::DapStopped),
            "dap.continued" => Ok(Self::DapContinued),
            "dap.output" => Ok(Self::DapOutput),
            "dap.exited" => Ok(Self::DapExited),
            "dap.terminated" => Ok(Self::DapTerminated),
            "dap.breakpoints_changed" => Ok(Self::DapBreakpointsChanged),
            "dap.threads_changed" => Ok(Self::DapThreadsChanged),
            "dap.terminal" => Ok(Self::DapTerminal),
            "tool.status" => Ok(Self::ToolStatus),
            "tool.consent" => Ok(Self::ToolConsent),
            "git.changed" => Ok(Self::GitChanged),
            other => Err(EventError::UnknownType {
                event_type: other.to_string(),
            }),
        }
    }

    /// Every defined event type, in wire order. Used by the contract golden set and by the
    /// query-filter parser.
    #[must_use]
    pub const fn all() -> &'static [EventType] {
        &[
            Self::WorkspaceCreated,
            Self::WorkspaceOpened,
            Self::WorkspaceClosed,
            Self::FileCreated,
            Self::FileChanged,
            Self::FileDeleted,
            Self::FileRenamed,
            Self::JobQueued,
            Self::JobStarted,
            Self::JobFinished,
            Self::JobFailed,
            Self::AgentStarted,
            Self::AgentEvent,
            Self::AgentFinished,
            Self::IndexProgress,
            Self::IndexReady,
            Self::IndexRebuilt,
            Self::IndexLimit,
            Self::LspServerChanged,
            Self::LspDiagnostics,
            Self::LspProgress,
            Self::JobPhase,
            Self::JobLogMeta,
            Self::WorkflowRun,
            Self::WorkflowGate,
            Self::CheckFinished,
            Self::StageChanged,
            Self::DapStopped,
            Self::DapContinued,
            Self::DapOutput,
            Self::DapExited,
            Self::DapTerminated,
            Self::DapBreakpointsChanged,
            Self::DapThreadsChanged,
            Self::DapTerminal,
            Self::ToolStatus,
            Self::ToolConsent,
            Self::GitChanged,
        ]
    }
}

impl std::fmt::Display for EventType {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl std::str::FromStr for EventType {
    type Err = EventError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

impl Serialize for EventType {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for EventType {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = <String as Deserialize>::deserialize(deserializer)?;
        Self::parse(&raw).map_err(D::Error::custom)
    }
}

/// Why an event is not valid.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EventError {
    /// The event type is not in the v1 vocabulary.
    #[error("unknown event type {event_type:?}")]
    UnknownType {
        /// The unknown wire string.
        event_type: String,
    },
    /// The payload belongs to a different event family than the type.
    #[error("a `{event_type}` event needs a {expected} payload, not a {actual} payload")]
    WrongFamily {
        /// The event type being constructed.
        event_type: &'static str,
        /// The family the type requires.
        expected: &'static str,
        /// The family the payload has.
        actual: &'static str,
    },
    /// The payload body is malformed.
    #[error("malformed payload for `{event_type}`: {message}")]
    Payload {
        /// The event type the payload was assigned to.
        event_type: String,
        /// The serializer's message.
        message: String,
    },
    /// A gap reason is not in the closed v1 vocabulary.
    #[error("unknown gap reason {reason:?}")]
    UnknownGapReason {
        /// The unknown wire string.
        reason: String,
    },
}

/// Why the event stream could not carry every event in a range.
///
/// The vocabulary is **closed** and part of the contract: a client that sees an unknown reason
/// must be updated, because the reason decides whether the client can resume incrementally or must
/// resynchronize. Added as part of contract `schema_revision 3` (step 5; research §11.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GapReason {
    /// The cursor was issued by this engine run but has since been evicted from the bounded ring;
    /// the client must resynchronize from `oldest_id`/the current state.
    ReplayWindowExceeded,
    /// The cursor predates this engine run. The ring is memory-only, so replays cannot cross an
    /// engine restart; the client must reload state (the `engine_restarted` gap is the typed
    /// signal, never silence).
    EngineRestarted,
    /// A live subscriber fell behind the broadcast channel; `dropped` events were missed.
    Dropped,
    /// The OS watcher reported a lapse (`Flag::Rescan`) and this engine's watcher resynchronized
    /// itself. File-level changes may be missing from the stream; resynchronize the affected
    /// workspace.
    WatcherRescan,
    /// The watcher's bounded channel overflowed; batches were discarded and a rescan is in flight.
    WatcherOverflow,
    /// The watcher rescan hit its change cap and cannot publish a complete diff; the client must
    /// rescan (or re-list) the workspace.
    RescanRequired,
}

impl GapReason {
    /// The wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReplayWindowExceeded => "replay_window_exceeded",
            Self::EngineRestarted => "engine_restarted",
            Self::Dropped => "dropped",
            Self::WatcherRescan => "watcher_rescan",
            Self::WatcherOverflow => "watcher_overflow",
            Self::RescanRequired => "rescan_required",
        }
    }

    /// Parse a wire string. Unknown reasons fail closed.
    pub fn parse(text: &str) -> Result<Self, EventError> {
        Self::all()
            .iter()
            .copied()
            .find(|reason| reason.as_str() == text)
            .ok_or_else(|| EventError::UnknownGapReason {
                reason: text.to_string(),
            })
    }

    /// Every reason, in wire order.
    #[must_use]
    pub const fn all() -> &'static [GapReason] {
        &[
            Self::ReplayWindowExceeded,
            Self::EngineRestarted,
            Self::Dropped,
            Self::WatcherRescan,
            Self::WatcherOverflow,
            Self::RescanRequired,
        ]
    }
}

impl std::fmt::Display for GapReason {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl Serialize for GapReason {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for GapReason {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = <String as Deserialize>::deserialize(deserializer)?;
        Self::parse(&raw).map_err(serde::de::Error::custom)
    }
}

/// One replayable gap frame (`event: gap` on the SSE stream, or `gap` in a JSON replay).
///
/// A gap is a first-class member of the event ring, not an out-of-band notice, so a client that
/// reconnects after a watcher overflow or a ring eviction still learns that it missed something.
/// It carries a minted [`EventId`] (its SSE `id:`), so `Last-Event-ID` replay is uniform.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SseGap {
    /// The gap's own event id (SSE `id:` field, replayable like any other entry).
    pub id: EventId,
    /// Why the stream has a gap.
    pub reason: GapReason,
    /// The oldest id still retained, when the reason is [`GapReason::ReplayWindowExceeded`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oldest_id: Option<EventId>,
    /// The newest id this engine had published when the gap was minted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newest_id: Option<EventId>,
    /// How many events the client missed, when that number is known (`dropped`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dropped: Option<u64>,
    /// Human-readable detail (a watcher's `info` string, the workspace affected, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl SseGap {
    /// Build a gap frame.
    #[must_use]
    pub fn new(id: EventId, reason: GapReason) -> Self {
        Self {
            id,
            reason,
            oldest_id: None,
            newest_id: None,
            dropped: None,
            detail: None,
        }
    }

    /// Set the retained window's bounds.
    #[must_use]
    pub fn with_window(mut self, oldest_id: Option<EventId>, newest_id: Option<EventId>) -> Self {
        self.oldest_id = oldest_id;
        self.newest_id = newest_id;
        self
    }

    /// Set how many events the client missed.
    #[must_use]
    pub fn with_dropped(mut self, dropped: u64) -> Self {
        self.dropped = Some(dropped);
        self
    }

    /// Set a human-readable detail string.
    #[must_use]
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }
}

/// Payload of a `workspace.*` event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceEventPayload {
    /// The workspace the event is about.
    pub workspace: WorkspaceId,
    /// The workspace's display name at the time of the event.
    pub name: String,
}

/// Payload of a `file.*` event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileEventPayload {
    /// The workspace the file belongs to.
    pub workspace: WorkspaceId,
    /// The file's path relative to the workspace root.
    pub path: RootRelativePath,
    /// What the entry is.
    pub kind: FileKind,
    /// Content digest after the change, when the engine computed one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<FileDigest>,
    /// Previous path, for `file.renamed` only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_path: Option<RootRelativePath>,
}

/// Payload of a `job.*` event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobEventPayload {
    /// The job.
    pub job: JobId,
    /// The workspace the job runs in, when it is workspace-scoped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<WorkspaceId>,
    /// The new phase.
    pub phase: JobPhase,
    /// Progress percentage (0–100), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<u8>,
    /// One-line status or failure summary, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Payload of a `job.phase` event (schema revision 10, phase B3).
///
/// Carries the previous phase and the cancellation flag so a client applies the engine's row
/// transitions instead of merging locally. `interrupted` appears here only when startup
/// reconciliation marked the row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobPhaseEventPayload {
    /// The job.
    pub job: JobId,
    /// The workspace the job runs in, when it is workspace-scoped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<WorkspaceId>,
    /// The new phase.
    pub phase: JobPhase,
    /// The phase the row had before this transition, when there was one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<JobPhase>,
    /// The leader's exit code, when it settled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// The persisted cancellation flag at the time of the event.
    pub cancel_requested: bool,
    /// One-line detail (the runner's sentence, never a secret).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Payload of a `job.log_meta` event (schema revision 10): the coalesced log byte counter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobLogMetaEventPayload {
    /// The job.
    pub job: JobId,
    /// Bytes written to the log file so far.
    pub bytes: u64,
    /// Whether the log crossed its cap (the truncation marker is in the file).
    pub truncated: bool,
}

/// Payload of a `workflow.run` event (schema revision 10).
///
/// `status` is the run's closed status (`queued|running|awaiting_gate|succeeded|failed|cancelled|
/// interrupted`); `step` names the step that caused the change when there is one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowRunEventPayload {
    /// The run id (`run-…`).
    pub run: String,
    /// The definition id.
    pub workflow: String,
    /// The new run status.
    pub status: String,
    /// The previous status, when there was one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<String>,
    /// The step this change is about, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    /// One-line detail for the UI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Payload of a `workflow.gate` event (schema revision 10).
///
/// A gate is durable engine state: `status` is `pending|approved|denied|expired` and the decision
/// is bound to the run/step/definition/inputs/nonce hashes (the UI shows the binding, never a
/// prose approval).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowGateEventPayload {
    /// The run id.
    pub run: String,
    /// The definition id.
    pub workflow: String,
    /// The gate step id.
    pub step: String,
    /// The gate id (`gate-…`).
    pub gate: String,
    /// The gate status.
    pub status: String,
    /// The deny reason, when the gate was denied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Payload of a `check.finished` event (schema revision 10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckEventPayload {
    /// The check id (`check-…`).
    pub check: String,
    /// The job that produced it, when the check ran as a job.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<JobId>,
    /// `pass|fail|error`.
    pub status: String,
    /// Error diagnostics.
    pub errors: u32,
    /// Warning diagnostics.
    pub warnings: u32,
    /// Whether the result came from the 30 s cache.
    pub cached: bool,
}

/// Payload of a `stage.changed` event (schema revision 10).
///
/// `status` is `ready|applying|stale|deleted`; the counters are the stage's file count and the
/// number of paths that differ from the root. The root is a **label** (`workspace:<id>`), never an
/// absolute path on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageEventPayload {
    /// The stage id (`stage-…`).
    pub stage: String,
    /// The owning workspace, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<WorkspaceId>,
    /// The stage status.
    pub status: String,
    /// Files in the stage tree.
    pub files: u64,
    /// Paths that differ from the root.
    pub changed: u64,
    /// One-line detail for the UI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Payload of a `dap.stopped` event (schema revision 11, phase B4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapStoppedEventPayload {
    /// The debug session.
    pub session: DapSessionId,
    /// The adapter's stop reason (`breakpoint`, `step`, `exception`, `pause`, `entry`, …).
    pub reason: String,
    /// The adapter's description of the stop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The stopped thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<i64>,
    /// Whether every thread stopped.
    pub all_threads_stopped: bool,
    /// The stop generation (a fence for variable references).
    pub generation: u64,
}

/// Payload of a `dap.continued` event (schema revision 11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapContinuedEventPayload {
    /// The debug session.
    pub session: DapSessionId,
    /// The thread that continued.
    pub thread: i64,
    /// Whether every thread continued.
    pub all_threads_continued: bool,
    /// The new stop generation (previous variable references are stale).
    pub generation: u64,
}

/// Payload of a `dap.output` event (schema revision 11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapOutputEventPayload {
    /// The debug session.
    pub session: DapSessionId,
    /// `stdout|stderr|console|important` (`telemetry` never reaches the user console).
    pub category: String,
    /// One line of output, ANSI-stripped and clipped for the frame.
    pub text: String,
    /// The source line the output refers to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<i64>,
    /// The source column the output refers to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<i64>,
}

/// Payload of a `dap.exited` event (schema revision 11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapExitedEventPayload {
    /// The debug session.
    pub session: DapSessionId,
    /// The debuggee's exit code, when the adapter reported one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
}

/// Payload of a `dap.terminated` event (schema revision 11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapTerminatedEventPayload {
    /// The debug session.
    pub session: DapSessionId,
    /// True when the engine forced the teardown (the adapter did not answer).
    pub forced: bool,
    /// Why the session ended, when the engine knows a reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// One breakpoint in the `dap.breakpoints_changed` payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapBreakpointEntryPayload {
    /// The 1-based requested line.
    pub line: i64,
    /// Whether the adapter verified it.
    pub verified: bool,
    /// The line the adapter verified (after relocation).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_line: Option<i64>,
    /// Whether the point is enabled in the UI.
    pub enabled: bool,
}

/// Payload of a `dap.breakpoints_changed` event (schema revision 11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapBreakpointsChangedEventPayload {
    /// The debug session.
    pub session: DapSessionId,
    /// The workspace-relative source.
    pub path: RootRelativePath,
    /// The current breakpoint set for that source (the adapter replaces a source's set).
    pub breakpoints: Vec<DapBreakpointEntryPayload>,
}

/// One thread in the `dap.threads_changed` payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapThreadSummary {
    /// The adapter's thread id.
    pub id: i64,
    /// The thread name.
    pub name: String,
}

/// Payload of a `dap.threads_changed` event (schema revision 11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapThreadsChangedEventPayload {
    /// The debug session.
    pub session: DapSessionId,
    /// The threads the adapter last reported for this session.
    pub threads: Vec<DapThreadSummary>,
}

/// Payload of a `dap.terminal` event (schema revision 11): `runInTerminal` created a terminal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DapTerminalEventPayload {
    /// The debug session that asked for the terminal.
    pub session: DapSessionId,
    /// The terminal session the engine created.
    pub terminal_session: TermSessionId,
    /// The terminal title the adapter asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The workspace tag the terminal was created under.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<WorkspaceId>,
}

/// Payload of an `agent.*` event.
/// `method` is the adapter method name (free-form, e.g. `session/update`): ACP's method
/// vocabulary is owned by the protocol, not by this contract, so it is a string rather than a
/// closed enum. The *event* type remains closed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentEventPayload {
    /// The agent session.
    pub session: SessionId,
    /// The workspace the session belongs to, when it is workspace-scoped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<WorkspaceId>,
    /// The adapter method this event corresponds to.
    pub method: String,
    /// A short human-readable summary for the UI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

/// Payload of an `index.*` event (schema revision 5).
///
/// One payload shape covers the four index events; `state` is the index lifecycle
/// (`cold`/`building`/`ready`/`degraded`/`limit`) and the counters/`detail` are present when they
/// are meaningful for that event (`files_total` on progress, `detail` on a limit/rebuilt reason).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndexEventPayload {
    /// The workspace the index belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<WorkspaceId>,
    /// The lifecycle state the event reports.
    pub state: String,
    /// Files written so far (progress/ready).
    #[serde(default)]
    pub files_indexed: u64,
    /// Files the walk found (progress/ready).
    #[serde(default)]
    pub files_total: u64,
    /// Bytes indexed, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes_indexed: Option<u64>,
    /// When the build finished (ready/limit).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub built_at: Option<Timestamp>,
    /// How long the build took (ready/limit).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elapsed_ms: Option<u64>,
    /// Why a rebuild/limit happened (`analyzer_version`, `corrupt`, `max_files`, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// A UTF-16 position in an `lsp.*` payload (the wire never sees a server encoding).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspWirePosition {
    /// 0-based line.
    pub line: u32,
    /// 0-based UTF-16 column.
    pub character: u32,
}

/// A UTF-16 range in an `lsp.*` payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspWireRange {
    /// The range start.
    pub start: LspWirePosition,
    /// The range end.
    pub end: LspWirePosition,
}

/// One diagnostic in an `lsp.diagnostics` payload, already normalized to UTF-16.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspWireDiagnostic {
    /// The UTF-16 range.
    pub range: LspWireRange,
    /// LSP severity (1 error … 4 hint), passed through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub severity: Option<u8>,
    /// The server that produced it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The server's code, stringified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// The message.
    pub message: String,
}

/// Payload of an `lsp.*` event (schema revision 5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspEventPayload {
    /// The workspace the server belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<WorkspaceId>,
    /// The registry server id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    /// The server state for `lsp.server_changed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// The document path for `lsp.diagnostics`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<RootRelativePath>,
    /// The document version the diagnostics were computed for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_version: Option<i64>,
    /// The diagnostics (empty means the server cleared the document's diagnostics).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<LspWireDiagnostic>,
    /// True when the batch was truncated at the engine's 1,000-diagnostic cap.
    #[serde(default)]
    pub truncated: bool,
    /// A free-form progress/message text (`lsp.progress`, server changed detail).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// Payload of a `tool.status` event (schema revision 12): the detection result changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolStatusEventPayload {
    /// The tool id (`floorplan`, `rust-anything`, `rea`, `fmtmcp`).
    pub tool: String,
    /// The new status (`ready`, `needs_build`, `installed`, `missing`, `unavailable`, …).
    pub status: String,
    /// Where the tool was found (`env`, `installed`, `configured`, `missing`).
    pub source: String,
    /// The tool's own version, when detection could prove one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// Payload of a `tool.consent` event (schema revision 12): a mutating-tool grant or revoke.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolConsentEventPayload {
    /// The tool id.
    pub tool: String,
    /// True for a grant, false for a revoke.
    pub granted: bool,
    /// The consent tier the grant covers (`mutating`).
    pub tier: String,
}

/// Payload of a `git.changed` event (schema revision 15, phase B8.1).
///
/// Published after a successful git mutation so the SCM panel refreshes from the authoritative
/// state instead of polling. `operation` is one of `stage`, `unstage`, `hunk_stage`,
/// `hunk_unstage`, `hunk_discard`, `commit`, `checkout`; `path` is present when the mutation named
/// one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitChangedEventPayload {
    /// The owning workspace, when the mutation ran on a registered one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<WorkspaceId>,
    /// The operation that succeeded.
    pub operation: String,
    /// The repository-relative path the operation named, when it named one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// The typed body of an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventPayload {
    /// A `workspace.*` payload.
    Workspace(WorkspaceEventPayload),
    /// A `file.*` payload.
    File(FileEventPayload),
    /// A `job.*` payload.
    Job(JobEventPayload),
    /// An `agent.*` payload.
    Agent(AgentEventPayload),
    /// An `index.*` payload.
    Index(IndexEventPayload),
    /// An `lsp.*` payload.
    Lsp(LspEventPayload),
    /// A `job.phase` payload (schema revision 10).
    JobPhase(JobPhaseEventPayload),
    /// A `job.log_meta` payload (schema revision 10).
    JobLogMeta(JobLogMetaEventPayload),
    /// A `workflow.run` payload (schema revision 10).
    WorkflowRun(WorkflowRunEventPayload),
    /// A `workflow.gate` payload (schema revision 10).
    WorkflowGate(WorkflowGateEventPayload),
    /// A `check.finished` payload (schema revision 10).
    Check(CheckEventPayload),
    /// A `stage.changed` payload (schema revision 10).
    Stage(StageEventPayload),
    /// A `dap.stopped` payload (schema revision 11).
    DapStopped(DapStoppedEventPayload),
    /// A `dap.continued` payload (schema revision 11).
    DapContinued(DapContinuedEventPayload),
    /// A `dap.output` payload (schema revision 11).
    DapOutput(DapOutputEventPayload),
    /// A `dap.exited` payload (schema revision 11).
    DapExited(DapExitedEventPayload),
    /// A `dap.terminated` payload (schema revision 11).
    DapTerminated(DapTerminatedEventPayload),
    /// A `dap.breakpoints_changed` payload (schema revision 11).
    DapBreakpointsChanged(DapBreakpointsChangedEventPayload),
    /// A `dap.threads_changed` payload (schema revision 11).
    DapThreadsChanged(DapThreadsChangedEventPayload),
    /// A `dap.terminal` payload (schema revision 11).
    DapTerminal(DapTerminalEventPayload),
    /// A `tool.status` payload (schema revision 12).
    ToolStatus(ToolStatusEventPayload),
    /// A `tool.consent` payload (schema revision 12).
    ToolConsent(ToolConsentEventPayload),
    /// A `git.changed` payload (schema revision 15).
    Git(GitChangedEventPayload),
}

impl EventPayload {
    /// The payload family.
    #[must_use]
    pub const fn family(&self) -> EventFamily {
        match self {
            Self::Workspace(_) => EventFamily::Workspace,
            Self::File(_) => EventFamily::File,
            Self::Job(_) | Self::JobPhase(_) | Self::JobLogMeta(_) => EventFamily::Job,
            Self::Agent(_) => EventFamily::Agent,
            Self::Index(_) => EventFamily::Index,
            Self::Lsp(_) => EventFamily::Lsp,
            Self::WorkflowRun(_) | Self::WorkflowGate(_) => EventFamily::Workflow,
            Self::Check(_) => EventFamily::Check,
            Self::Stage(_) => EventFamily::Stage,
            Self::DapStopped(_)
            | Self::DapContinued(_)
            | Self::DapOutput(_)
            | Self::DapExited(_)
            | Self::DapTerminated(_)
            | Self::DapBreakpointsChanged(_)
            | Self::DapThreadsChanged(_)
            | Self::DapTerminal(_) => EventFamily::Dap,
            Self::ToolStatus(_) | Self::ToolConsent(_) => EventFamily::Tool,
            Self::Git(_) => EventFamily::Git,
        }
    }

    /// Build a payload for `event_type` from a JSON body, enforcing the family invariant.
    ///
    /// This is the fail-closed boundary: an unknown field, a missing field, a wrong-typed
    /// field or a payload from the wrong family is an error, never a default.
    pub fn from_parts(event_type: EventType, value: Value) -> Result<Self, EventError> {
        let to_error = |error: serde_json::Error| EventError::Payload {
            event_type: event_type.as_str().to_string(),
            message: error.to_string(),
        };
        match event_type {
            EventType::JobPhase => serde_json::from_value(value)
                .map(Self::JobPhase)
                .map_err(to_error),
            EventType::JobLogMeta => serde_json::from_value(value)
                .map(Self::JobLogMeta)
                .map_err(to_error),
            EventType::WorkflowRun => serde_json::from_value(value)
                .map(Self::WorkflowRun)
                .map_err(to_error),
            EventType::WorkflowGate => serde_json::from_value(value)
                .map(Self::WorkflowGate)
                .map_err(to_error),
            EventType::CheckFinished => serde_json::from_value(value)
                .map(Self::Check)
                .map_err(to_error),
            EventType::StageChanged => serde_json::from_value(value)
                .map(Self::Stage)
                .map_err(to_error),
            EventType::DapStopped => serde_json::from_value(value)
                .map(Self::DapStopped)
                .map_err(to_error),
            EventType::DapContinued => serde_json::from_value(value)
                .map(Self::DapContinued)
                .map_err(to_error),
            EventType::DapOutput => serde_json::from_value(value)
                .map(Self::DapOutput)
                .map_err(to_error),
            EventType::DapExited => serde_json::from_value(value)
                .map(Self::DapExited)
                .map_err(to_error),
            EventType::DapTerminated => serde_json::from_value(value)
                .map(Self::DapTerminated)
                .map_err(to_error),
            EventType::DapBreakpointsChanged => serde_json::from_value(value)
                .map(Self::DapBreakpointsChanged)
                .map_err(to_error),
            EventType::DapThreadsChanged => serde_json::from_value(value)
                .map(Self::DapThreadsChanged)
                .map_err(to_error),
            EventType::ToolStatus => serde_json::from_value(value)
                .map(Self::ToolStatus)
                .map_err(to_error),
            EventType::ToolConsent => serde_json::from_value(value)
                .map(Self::ToolConsent)
                .map_err(to_error),
            EventType::GitChanged => serde_json::from_value(value)
                .map(Self::Git)
                .map_err(to_error),
            EventType::DapTerminal => serde_json::from_value(value)
                .map(Self::DapTerminal)
                .map_err(to_error),
            _ => match event_type.family() {
                EventFamily::Workspace => serde_json::from_value(value)
                    .map(Self::Workspace)
                    .map_err(to_error),
                EventFamily::File => serde_json::from_value(value)
                    .map(Self::File)
                    .map_err(to_error),
                EventFamily::Job => serde_json::from_value(value)
                    .map(Self::Job)
                    .map_err(to_error),
                EventFamily::Agent => serde_json::from_value(value)
                    .map(Self::Agent)
                    .map_err(to_error),
                EventFamily::Index => serde_json::from_value(value)
                    .map(Self::Index)
                    .map_err(to_error),
                EventFamily::Lsp => serde_json::from_value(value)
                    .map(Self::Lsp)
                    .map_err(to_error),
                EventFamily::Workflow | EventFamily::Check | EventFamily::Stage => {
                    Err(EventError::Payload {
                        event_type: event_type.as_str().to_string(),
                        message: "the event type has no payload shape in this family".to_string(),
                    })
                }
                EventFamily::Tool => serde_json::from_value(value)
                    .map(Self::ToolStatus)
                    .map_err(to_error),
                EventFamily::Git => serde_json::from_value(value)
                    .map(Self::Git)
                    .map_err(to_error),
                EventFamily::Dap => Err(EventError::Payload {
                    event_type: event_type.as_str().to_string(),
                    message: "the event type has no payload shape in this family".to_string(),
                }),
            },
        }
    }
}

impl Serialize for EventPayload {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Workspace(payload) => payload.serialize(serializer),
            Self::File(payload) => payload.serialize(serializer),
            Self::Job(payload) => payload.serialize(serializer),
            Self::Agent(payload) => payload.serialize(serializer),
            Self::Index(payload) => payload.serialize(serializer),
            Self::Lsp(payload) => payload.serialize(serializer),
            Self::JobPhase(payload) => payload.serialize(serializer),
            Self::JobLogMeta(payload) => payload.serialize(serializer),
            Self::WorkflowRun(payload) => payload.serialize(serializer),
            Self::WorkflowGate(payload) => payload.serialize(serializer),
            Self::Check(payload) => payload.serialize(serializer),
            Self::Stage(payload) => payload.serialize(serializer),
            Self::DapStopped(payload) => payload.serialize(serializer),
            Self::DapContinued(payload) => payload.serialize(serializer),
            Self::DapOutput(payload) => payload.serialize(serializer),
            Self::DapExited(payload) => payload.serialize(serializer),
            Self::DapTerminated(payload) => payload.serialize(serializer),
            Self::DapBreakpointsChanged(payload) => payload.serialize(serializer),
            Self::DapThreadsChanged(payload) => payload.serialize(serializer),
            Self::DapTerminal(payload) => payload.serialize(serializer),
            Self::ToolStatus(payload) => payload.serialize(serializer),
            Self::ToolConsent(payload) => payload.serialize(serializer),
            Self::Git(payload) => payload.serialize(serializer),
        }
    }
}

/// One event: envelope plus typed payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventEnvelope {
    id: EventId,
    seq: u64,
    event_type: EventType,
    workspace: Option<WorkspaceId>,
    ts: Timestamp,
    payload: EventPayload,
}

impl EventEnvelope {
    /// Build an envelope, enforcing that the payload family matches the event type.
    pub fn new(
        id: EventId,
        seq: u64,
        event_type: EventType,
        workspace: Option<WorkspaceId>,
        ts: Timestamp,
        payload: EventPayload,
    ) -> Result<Self, EventError> {
        if event_type.family() != payload.family() {
            return Err(EventError::WrongFamily {
                event_type: event_type.as_str(),
                expected: event_type.family().as_str(),
                actual: payload.family().as_str(),
            });
        }
        Ok(Self {
            id,
            seq,
            event_type,
            workspace,
            ts,
            payload,
        })
    }

    /// The globally unique event id (SSE `id:` field).
    #[must_use]
    pub fn id(&self) -> &EventId {
        &self.id
    }

    /// The monotonic sequence number in its stream.
    #[must_use]
    pub fn seq(&self) -> u64 {
        self.seq
    }

    /// The event type.
    #[must_use]
    pub fn event_type(&self) -> EventType {
        self.event_type
    }

    /// The workspace the event is about, when it is workspace-scoped.
    #[must_use]
    pub fn workspace(&self) -> Option<&WorkspaceId> {
        self.workspace.as_ref()
    }

    /// When the event happened.
    #[must_use]
    pub fn ts(&self) -> Timestamp {
        self.ts
    }

    /// The typed payload.
    #[must_use]
    pub fn payload(&self) -> &EventPayload {
        &self.payload
    }
}

impl Serialize for EventEnvelope {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut state = serializer.serialize_struct("EventEnvelope", 6)?;
        state.serialize_field("id", &self.id)?;
        state.serialize_field("seq", &self.seq)?;
        state.serialize_field("type", &self.event_type)?;
        state.serialize_field("workspace", &self.workspace)?;
        state.serialize_field("ts", &self.ts)?;
        state.serialize_field("payload", &self.payload)?;
        state.end()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEventEnvelope {
    id: EventId,
    seq: u64,
    #[serde(rename = "type")]
    event_type: EventType,
    #[serde(default)]
    workspace: Option<WorkspaceId>,
    ts: Timestamp,
    payload: Value,
}

impl<'de> Deserialize<'de> for EventEnvelope {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawEventEnvelope::deserialize(deserializer)?;
        let payload =
            EventPayload::from_parts(raw.event_type, raw.payload).map_err(D::Error::custom)?;
        Self::new(
            raw.id,
            raw.seq,
            raw.event_type,
            raw.workspace,
            raw.ts,
            payload,
        )
        .map_err(D::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        EventEnvelope, EventError, EventPayload, EventType, FileEventPayload, WorkspaceEventPayload,
    };
    use crate::file::FileKind;
    use crate::id::{EventId, WorkspaceId};
    use crate::path::RootRelativePath;
    use crate::time::Timestamp;

    fn event_id() -> EventId {
        EventId::parse("evt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("id")
    }

    fn workspace_id() -> WorkspaceId {
        WorkspaceId::parse("ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("id")
    }

    fn ts() -> Timestamp {
        Timestamp::parse("2026-12-02T11:41:42.123Z").expect("time")
    }

    fn file_changed() -> EventEnvelope {
        EventEnvelope::new(
            event_id(),
            42,
            EventType::FileChanged,
            Some(workspace_id()),
            ts(),
            EventPayload::File(FileEventPayload {
                workspace: workspace_id(),
                path: RootRelativePath::parse("src/main.rs").expect("path"),
                kind: FileKind::File,
                digest: None,
                old_path: None,
            }),
        )
        .expect("envelope")
    }

    #[test]
    fn event_types_are_a_closed_vocabulary() {
        for event_type in EventType::all() {
            let text = event_type.as_str();
            assert_eq!(EventType::parse(text), Ok(*event_type));
            assert_eq!(
                serde_json::to_string(event_type).expect("serialise"),
                format!("\"{text}\"")
            );
            assert!(
                EventType::all()
                    .iter()
                    .filter(|other| *other == event_type)
                    .count()
                    >= 1
            );
        }
        assert!(matches!(
            EventType::parse("file.exploded"),
            Err(EventError::UnknownType { .. })
        ));
        assert!(serde_json::from_str::<EventType>("\"file.exploded\"").is_err());
        assert_eq!(EventType::all().len(), 38);
    }

    #[test]
    fn envelope_serialises_flat_with_type_and_payload() {
        let envelope = file_changed();
        let json = serde_json::to_string(&envelope).expect("serialise");
        assert_eq!(
            json,
            "{\"id\":\"evt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6\",\"seq\":42,\"type\":\"file.changed\",\"workspace\":\"ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6\",\"ts\":\"2026-12-02T11:41:42.123Z\",\"payload\":{\"workspace\":\"ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6\",\"path\":\"src/main.rs\",\"kind\":\"file\"}}"
        );
        let parsed: EventEnvelope = serde_json::from_str(&json).expect("deserialise");
        assert_eq!(parsed, envelope);
    }

    #[test]
    fn workspace_events_omit_the_workspace_field_when_absent() {
        let envelope = EventEnvelope::new(
            event_id(),
            1,
            EventType::WorkspaceCreated,
            None,
            ts(),
            EventPayload::Workspace(WorkspaceEventPayload {
                workspace: workspace_id(),
                name: "project".to_string(),
            }),
        )
        .expect("envelope");
        let parsed: serde_json::Value =
            serde_json::from_str(&serde_json::to_string(&envelope).expect("json")).expect("value");
        assert!(parsed["workspace"].is_null());
    }

    #[test]
    fn family_mismatch_is_refused_at_construction() {
        let error = EventEnvelope::new(
            event_id(),
            1,
            EventType::FileChanged,
            None,
            ts(),
            EventPayload::Workspace(WorkspaceEventPayload {
                workspace: workspace_id(),
                name: "project".to_string(),
            }),
        )
        .expect_err("family mismatch");
        assert!(matches!(error, EventError::WrongFamily { .. }));
    }

    #[test]
    fn unknown_event_type_fails_closed_on_deserialize() {
        let json = serde_json::to_string(&file_changed()).expect("serialise");
        let with_unknown_type = json.replace("file.changed", "file.exploded");
        assert!(serde_json::from_str::<EventEnvelope>(&with_unknown_type).is_err());
    }

    #[test]
    fn payload_shape_mismatch_fails_closed_on_deserialize() {
        let json = serde_json::to_string(&file_changed()).expect("serialise");
        // `workspace.created` needs a workspace payload; the file payload must not be coerced.
        let wrong_type = json.replace("file.changed", "workspace.created");
        assert!(serde_json::from_str::<EventEnvelope>(&wrong_type).is_err());
    }

    #[test]
    fn unknown_payload_fields_fail_closed() {
        let json = serde_json::to_string(&file_changed()).expect("serialise");
        let with_extra = json.replace("\"kind\":\"file\"", "\"kind\":\"file\",\"extra\":true");
        assert!(serde_json::from_str::<EventEnvelope>(&with_extra).is_err());
    }

    #[test]
    fn unknown_envelope_fields_fail_closed() {
        let json = serde_json::to_string(&file_changed()).expect("serialise");
        let with_extra = json.replace("\"seq\":42", "\"seq\":42,\"extra\":true");
        assert!(serde_json::from_str::<EventEnvelope>(&with_extra).is_err());
    }

    #[test]
    fn gap_reasons_are_a_closed_vocabulary() {
        for reason in super::GapReason::all() {
            let text = reason.as_str();
            assert_eq!(super::GapReason::parse(text), Ok(*reason));
            assert_eq!(
                serde_json::to_string(reason).expect("serialise"),
                format!("\"{text}\"")
            );
        }
        assert_eq!(super::GapReason::all().len(), 6);
        assert_eq!(
            super::GapReason::parse("tea_time"),
            Err(super::EventError::UnknownGapReason {
                reason: "tea_time".to_string()
            })
        );
        assert!(serde_json::from_str::<super::GapReason>("\"tea_time\"").is_err());
    }

    #[test]
    fn a_gap_frame_round_trips_and_omits_absent_fields() {
        let gap = super::SseGap::new(event_id(), super::GapReason::ReplayWindowExceeded)
            .with_window(Some(event_id()), Some(event_id()))
            .with_detail("ring evicted the cursor");
        let json = serde_json::to_string(&gap).expect("serialise");
        assert!(json.contains("\"reason\":\"replay_window_exceeded\""));
        assert!(json.contains("\"detail\""));
        assert!(!json.contains("\"dropped\""));
        assert_eq!(
            serde_json::from_str::<super::SseGap>(&json).expect("deserialise"),
            gap
        );

        let minimal = super::SseGap::new(event_id(), super::GapReason::Dropped).with_dropped(7);
        let json = serde_json::to_string(&minimal).expect("serialise");
        assert!(!json.contains("\"oldest_id\""));
        assert!(json.contains("\"dropped\":7"));
        assert!(serde_json::from_str::<super::SseGap>("{\"id\":\"evt_bad\"}").is_err());
        assert!(serde_json::from_str::<super::SseGap>(&json.replace("dropped", "other")).is_err());
    }
}
