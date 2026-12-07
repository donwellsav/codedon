//! Agent vocabulary: policies, session states, sandbox tiers and queue states.
//!
//! This is the *shared* vocabulary the wire contract (`codedon-api`), the agent machine
//! (`codedon-agents`) and the storage index speak. The machine's transitions and the policy matrix
//! live in `codedon-agents`; the receipt's verdict rules live in `codedon-receipt` — duplicating
//! either here is how two implementations drift.

use serde::{Deserialize, Serialize};

/// The three session policies (`§6.4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AgentPolicy {
    /// Reads and searches only; writes/exec/network are denied.
    ReadOnly,
    /// Writes inside the session folder allowed; everything else prompts.
    WorkspaceWrite,
    /// Every matrix cell resolves to allow (the persistent local-process warning still applies).
    Full,
}

impl AgentPolicy {
    /// The wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::WorkspaceWrite => "workspace-write",
            Self::Full => "full",
        }
    }

    /// Parse a wire string (fail-closed).
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "read-only" => Some(Self::ReadOnly),
            "workspace-write" => Some(Self::WorkspaceWrite),
            "full" => Some(Self::Full),
            _ => None,
        }
    }

    /// Every policy, in wire order.
    #[must_use]
    pub const fn all() -> &'static [AgentPolicy] {
        &[Self::ReadOnly, Self::WorkspaceWrite, Self::Full]
    }
}

impl std::fmt::Display for AgentPolicy {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// The session state machine's states (`§6.2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentSessionState {
    /// Spawned, `initialize`/`session/new` in flight.
    Starting,
    /// No turn running.
    Idle,
    /// One turn running.
    Prompting,
    /// A user-visible stop; nothing auto-restarts.
    Halted,
    /// The adapter process exited; the session stays listed until closed.
    Exited,
    /// Closed by the user; pending permissions were answered `cancelled`.
    Closed,
}

impl AgentSessionState {
    /// The wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Idle => "idle",
            Self::Prompting => "prompting",
            Self::Halted => "halted",
            Self::Exited => "exited",
            Self::Closed => "closed",
        }
    }

    /// True while the session holds live workspace capacity; settled/exited/closed history does not.
    #[must_use]
    pub const fn holds_slot(self) -> bool {
        // Exited/Halted sessions are restartable history, not live capacity. Counting them would
        // let four crashes wedge every future agent start.
        matches!(self, Self::Starting | Self::Idle | Self::Prompting)
    }
}

impl std::fmt::Display for AgentSessionState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// The sandbox tiers (`step-10 §7.2`). The tier is **derived from the probe**, never configured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxTier {
    /// No confinement; explicit choice.
    T0,
    /// Staged copy + the engine `fs/*` gate; network open.
    T1,
    /// T1 + Job Object (tree kill and the limits this build can apply); network open.
    T2,
    /// T2 + network denied (needs the step-12 AppContainer helper / macOS `sandbox-exec`).
    T3,
    /// Kernel jail of the adapter itself (Phase 2 / step 12).
    T4,
}

impl SandboxTier {
    /// The wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::T0 => "t0",
            Self::T1 => "t1",
            Self::T2 => "t2",
            Self::T3 => "t3",
            Self::T4 => "t4",
        }
    }

    /// The human name the UI shows.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::T0 => "unconfined",
            Self::T1 => "staged",
            Self::T2 => "staged+limits",
            Self::T3 => "staged+limits+nonet",
            Self::T4 => "kernel-jail",
        }
    }

    /// Whether this build can run at the tier.
    #[must_use]
    pub const fn available(self) -> bool {
        matches!(self, Self::T0 | Self::T1 | Self::T2)
    }

    /// Every tier, in order.
    #[must_use]
    pub const fn all() -> &'static [SandboxTier] {
        &[Self::T0, Self::T1, Self::T2, Self::T3, Self::T4]
    }

    /// Why an unavailable tier is unavailable.
    #[must_use]
    pub const fn unavailable_reason(self) -> Option<&'static str> {
        match self {
            Self::T3 => Some(
                "network denial needs the AppContainer/sandbox-exec helper, a step-12 artifact; \
                 this tier's row is reported with available:false",
            ),
            Self::T4 => Some("the kernel jail is Phase 2 / step 12"),
            Self::T0 | Self::T1 | Self::T2 => None,
        }
    }
}

impl std::fmt::Display for SandboxTier {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// The queue item's delivery state (`§6.3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueueState {
    /// Waiting for a turn to end.
    Queued,
    /// One delivery attempt is in flight.
    Sending,
    /// The adapter accepted the prompt (the row is kept for history).
    Sent,
    /// The delivery failed; the drain is halted.
    Failed,
}

impl QueueState {
    /// The wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Sending => "sending",
            Self::Sent => "sent",
            Self::Failed => "failed",
        }
    }
}

impl std::fmt::Display for QueueState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// The queue's drain phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueuePhase {
    /// No drain in progress.
    Idle,
    /// A queued prompt is being delivered / a turn is running for it.
    Draining,
    /// A delivery failed; only an explicit retry resumes.
    Halted,
}

impl QueuePhase {
    /// The wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Draining => "draining",
            Self::Halted => "halted",
        }
    }
}

/// The normalised turn stop reason (`§6.2`: mapped from the adapter's vocabulary, never invented).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnStopReason {
    /// The agent finished normally.
    EndTurn,
    /// The agent hit its token limit.
    MaxTokens,
    /// The agent refused.
    Refusal,
    /// The client cancelled.
    Cancelled,
    /// The turn ended in an error.
    Error,
    /// The adapter reported a reason this engine does not know.
    Other,
}

impl TurnStopReason {
    /// Map an adapter stop reason string.
    #[must_use]
    pub fn parse(text: &str) -> Self {
        match text {
            "end_turn" => Self::EndTurn,
            "max_tokens" => Self::MaxTokens,
            "refusal" => Self::Refusal,
            "cancelled" | "canceled" => Self::Cancelled,
            "error" => Self::Error,
            _ => Self::Other,
        }
    }

    /// The wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::EndTurn => "end_turn",
            Self::MaxTokens => "max_tokens",
            Self::Refusal => "refusal",
            Self::Cancelled => "cancelled",
            Self::Error => "error",
            Self::Other => "other",
        }
    }

    /// The receipt evidence status this reason normalises to (`step-10 §8.3`).
    #[must_use]
    pub const fn evidence_status(self) -> &'static str {
        match self {
            Self::EndTurn | Self::MaxTokens | Self::Refusal => "passed",
            Self::Cancelled => "not_run",
            Self::Error => "errored",
            Self::Other => "unknown",
        }
    }
}

impl std::fmt::Display for TurnStopReason {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AgentPolicy, AgentSessionState, QueuePhase, QueueState, SandboxTier, TurnStopReason,
    };

    #[test]
    fn policies_round_trip_on_the_wire() {
        for policy in AgentPolicy::all() {
            assert_eq!(AgentPolicy::parse(policy.as_str()), Some(*policy));
            assert_eq!(
                serde_json::to_string(policy).expect("json"),
                format!("\"{}\"", policy.as_str())
            );
        }
        assert_eq!(AgentPolicy::parse("yolo"), None);
    }

    #[test]
    fn the_sandbox_tier_table_is_honest() {
        for tier in SandboxTier::all() {
            assert_eq!(tier.available(), tier.unavailable_reason().is_none());
        }
        assert!(!SandboxTier::T3.available());
        assert!(SandboxTier::T3.unavailable_reason().is_some());
        assert!(SandboxTier::T2.available());
    }

    #[test]
    fn states_and_queue_states_use_the_contract_strings() {
        assert_eq!(AgentSessionState::Exited.as_str(), "exited");
        assert!(AgentSessionState::Idle.holds_slot());
        assert!(!AgentSessionState::Exited.holds_slot());
        assert!(!AgentSessionState::Halted.holds_slot());
        assert!(!AgentSessionState::Closed.holds_slot());
        assert_eq!(QueueState::Sending.as_str(), "sending");
        assert_eq!(QueuePhase::Halted.as_str(), "halted");
    }

    #[test]
    fn stop_reasons_normalise_to_receipt_statuses() {
        assert_eq!(
            TurnStopReason::parse("end_turn").evidence_status(),
            "passed"
        );
        assert_eq!(
            TurnStopReason::parse("max_tokens").evidence_status(),
            "passed"
        );
        assert_eq!(
            TurnStopReason::parse("cancelled").evidence_status(),
            "not_run"
        );
        assert_eq!(TurnStopReason::parse("error").evidence_status(), "errored");
        assert_eq!(TurnStopReason::parse("something-new").as_str(), "other");
    }
}
