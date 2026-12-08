//! The agent stack's error vocabulary.
//!
//! `codedon-agents` never names a wire error code (that is `codedon-api`'s closed vocabulary and
//! the engine maps one onto the other); these are the machine's own failures, each with a stable
//! string for logs and audit records.

/// The machine-level reason an agent operation failed.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum AgentErrorCode {
    /// The adapter could not be spawned (missing executable, permission denied).
    SpawnFailed,
    /// `initialize` returned a protocol version that is not v1.
    ProtocolMismatch,
    /// `session/new` did not return a usable session id.
    SessionFailed,
    /// The session is not in a state that accepts the operation.
    InvalidState,
    /// The session's turn is active and the operation refuses to interrupt it.
    TurnActive,
    /// The session's process has exited.
    Exited,
    /// The adapter refused the prompt.
    PromptFailed,
    /// The adapter or the transport timed out.
    Timeout,
    /// The adapter process exited unexpectedly.
    TransportClosed,
    /// The policy refused the operation.
    PolicyDenied,
    /// The `fs/*` gate refused the path or the content.
    FsRefused,
    /// The queue is full (50 unsent items).
    QueueFull,
    /// The queue item is in flight (`sending`).
    QueueItemInFlight,
    /// The queue item was already delivered (`sent`).
    QueueItemSent,
    /// The queue item does not exist.
    QueueItemNotFound,
    /// The reorder ids are not exactly the queued set.
    InvalidReorder,
    /// The retry backoff has not elapsed.
    RetryBackoff,
    /// The prompt is too long for its route.
    PromptTooLong,
    /// The harness is unknown or not detected.
    UnknownHarness,
    /// A model/reasoning selection is not declared or has no command placeholder.
    InvalidHarnessOption,
    /// The adapter install failed.
    InstallFailed,
    /// The stage could not be created / applied / discarded.
    StageFailed,
    /// A git-worktree merge conflicts with the target or the target is dirty.
    MergeConflict,
    /// The sandbox backend is not available at the requested tier.
    TierUnavailable,
    /// The plan input is invalid (title/steps/ids), or the stored plan cannot be read.
    PlanInvalid,
    /// The caller's expected plan revision is stale.
    PlanRevisionStale,
    /// The plan is not in the state the operation requires (draft, approved or started).
    PlanNotDraft,
    /// The permission request named a different session.
    PermissionSessionMismatch,
    /// A persistence/observation hook failed.
    ObserverFailed,
    /// Anything else, with a reason string.
    Other,
}

impl AgentErrorCode {
    /// The stable string used in logs and audit rows.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SpawnFailed => "spawn_failed",
            Self::ProtocolMismatch => "protocol_mismatch",
            Self::SessionFailed => "session_failed",
            Self::InvalidState => "invalid_state",
            Self::TurnActive => "turn_active",
            Self::Exited => "exited",
            Self::PromptFailed => "prompt_failed",
            Self::Timeout => "timeout",
            Self::TransportClosed => "transport_closed",
            Self::PolicyDenied => "policy_denied",
            Self::FsRefused => "fs_refused",
            Self::QueueFull => "queue_full",
            Self::QueueItemInFlight => "queue_item_in_flight",
            Self::QueueItemSent => "queue_item_sent",
            Self::QueueItemNotFound => "queue_item_not_found",
            Self::InvalidReorder => "invalid_reorder",
            Self::RetryBackoff => "retry_backoff",
            Self::PromptTooLong => "prompt_too_long",
            Self::UnknownHarness => "unknown_harness",
            Self::InvalidHarnessOption => "invalid_harness_option",
            Self::InstallFailed => "install_failed",
            Self::StageFailed => "stage_failed",
            Self::MergeConflict => "merge_conflict",
            Self::TierUnavailable => "tier_unavailable",
            Self::PlanInvalid => "plan_invalid",
            Self::PlanRevisionStale => "plan_revision_stale",
            Self::PlanNotDraft => "plan_not_draft",
            Self::PermissionSessionMismatch => "permission_session_mismatch",
            Self::ObserverFailed => "observer_failed",
            Self::Other => "other",
        }
    }
}

impl std::fmt::Display for AgentErrorCode {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// An agent-stack failure: a stable code, a human sentence, and optional details for logs.
#[derive(Debug, Clone)]
pub struct AgentError {
    /// The machine-readable reason.
    pub code: AgentErrorCode,
    /// A sentence safe to show and to log.
    pub message: String,
}

impl AgentError {
    /// Build an error.
    #[must_use]
    pub fn new(code: AgentErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for AgentError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for AgentError {}

impl AgentErrorCode {
    /// The canonical sentence for a code, used when the caller has no detail to add.
    #[must_use]
    pub const fn sentence(self) -> &'static str {
        match self {
            Self::SpawnFailed => "the agent adapter could not be started",
            Self::ProtocolMismatch => "the agent does not speak ACP v1",
            Self::SessionFailed => "the agent could not create the session",
            Self::InvalidState => "the session is not in a state that accepts this operation",
            Self::TurnActive => "a turn is active on this session",
            Self::Exited => "the agent process has exited",
            Self::PromptFailed => "the agent refused the prompt",
            Self::Timeout => "the operation exceeded its deadline",
            Self::TransportClosed => "the agent connection closed",
            Self::PolicyDenied => "the session policy denies this operation",
            Self::FsRefused => "the filesystem gate refused the operation",
            Self::QueueFull => "the prompt queue is full",
            Self::QueueItemInFlight => "the queue item is being delivered",
            Self::QueueItemSent => "the queue item was already delivered",
            Self::QueueItemNotFound => "no such queue item",
            Self::InvalidReorder => "the reorder is not a permutation of the queued items",
            Self::RetryBackoff => "the retry backoff has not elapsed",
            Self::PromptTooLong => "the prompt is longer than the route allows",
            Self::UnknownHarness => "the harness is not in the registry",
            Self::InvalidHarnessOption => {
                "the harness does not expose that model or reasoning choice"
            }
            Self::InstallFailed => "the adapter installation failed",
            Self::StageFailed => "the staged copy could not be prepared",
            Self::MergeConflict => "the agent worktree did not merge cleanly",
            Self::TierUnavailable => "the requested sandbox tier is unavailable on this machine",
            Self::PlanInvalid => "the plan is invalid or unreadable",
            Self::PlanRevisionStale => "the plan revision is stale; reload it",
            Self::PlanNotDraft => "the plan is not in the required state",
            Self::PermissionSessionMismatch => "the permission request belongs to another session",
            Self::ObserverFailed => "the session observer failed",
            Self::Other => "the agent operation failed",
        }
    }
}

impl From<AgentErrorCode> for AgentError {
    fn from(code: AgentErrorCode) -> Self {
        Self::new(code, code.sentence())
    }
}
