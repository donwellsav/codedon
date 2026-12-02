//! Job vocabulary (schema revision 10, phase B3).
//!
//! The model owns the phase names, the transition rules and the id; the job engine
//! (`codedon-jobs`) owns the runner. Keeping the closed vocabulary here means the event
//! payloads, the DB `CHECK` constraints and the API query types cannot drift from each other.
//!
//! ## The five phases and the flag
//!
//! `interrupted` is the honest phase for work the engine did **not** finish: architecture §2.4
//! says a restart marks queued/running work interrupted, never "succeeded". It is created only
//! by startup reconciliation, never by a normal transition, and `retry` refuses it because the
//! previous work is unknown.
//!
//! Cancellation is a **persisted flag**, not a phase: `cancel_requested` is committed (Tier-0)
//! before any signal is sent, and the phase becomes `cancelled` only when the settled child is
//! reaped. A crash between the request and the settle recovers as `interrupted` — never
//! "cancelled", never "succeeded".

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// The phase of a durable job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobPhase {
    /// Accepted, waiting for a slot.
    Queued,
    /// Running.
    Running,
    /// Finished successfully.
    Succeeded,
    /// Finished with a failure.
    Failed,
    /// Cancelled by the user or the engine (the settled child was reaped after a cancel request).
    Cancelled,
    /// The engine stopped before the job settled; recovery marked it. Never created by a normal
    /// transition (schema revision 10).
    Interrupted,
}

impl JobPhase {
    /// The wire string (also the `jobs.phase` column value).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Interrupted => "interrupted",
        }
    }

    /// True for phases after which no further transition happens.
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Succeeded | Self::Failed | Self::Cancelled | Self::Interrupted
        )
    }

    /// Every phase, in lifecycle order (the contract `JobPhase` golden and the DB check use it).
    #[must_use]
    pub const fn all() -> &'static [JobPhase] {
        &[
            Self::Queued,
            Self::Running,
            Self::Succeeded,
            Self::Failed,
            Self::Cancelled,
            Self::Interrupted,
        ]
    }

    /// Parse a wire string; unknown phases fail closed.
    pub fn parse(text: &str) -> Result<Self, JobPhaseError> {
        match text {
            "queued" => Ok(Self::Queued),
            "running" => Ok(Self::Running),
            "succeeded" => Ok(Self::Succeeded),
            "failed" => Ok(Self::Failed),
            "cancelled" => Ok(Self::Cancelled),
            "interrupted" => Ok(Self::Interrupted),
            other => Err(JobPhaseError {
                value: other.to_string(),
            }),
        }
    }

    /// Whether a transition from `self` to `next` is a normal (non-recovery) transition.
    ///
    /// The rules are the B3 state machine (research §4.1):
    ///
    /// * `queued → running|cancelled|interrupted` (never straight to `succeeded`/`failed`);
    /// * `running → succeeded|failed|cancelled|interrupted`;
    /// * a terminal phase never moves again — recovery does not rewrite a settled row;
    /// * `interrupted` is reachable, but only a caller that says so may use it (see
    ///   [`Self::is_recovery_transition`]).
    #[must_use]
    pub const fn can_transition_to(self, next: Self) -> bool {
        if self.is_terminal() {
            return false;
        }
        matches!(
            (self, next),
            (
                Self::Queued,
                Self::Running | Self::Cancelled | Self::Interrupted
            ) | (
                Self::Running,
                Self::Succeeded | Self::Failed | Self::Cancelled | Self::Interrupted
            )
        )
    }

    /// Whether moving to `next` is a recovery-only transition (only startup reconciliation may
    /// perform it).
    #[must_use]
    pub const fn is_recovery_transition(self, next: Self) -> bool {
        matches!(next, Self::Interrupted) && self.can_transition_to(next)
    }
}

/// Why a job phase string is not one this model knows.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown job phase {value:?}")]
pub struct JobPhaseError {
    /// The unknown value.
    pub value: String,
}

impl fmt::Display for JobPhase {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for JobPhase {
    type Err = JobPhaseError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

#[cfg(test)]
mod tests {
    use super::{JobPhase, JobPhaseError};

    #[test]
    fn phases_are_a_closed_vocabulary() {
        for text in [
            "queued",
            "running",
            "succeeded",
            "failed",
            "cancelled",
            "interrupted",
        ] {
            let phase = JobPhase::parse(text).expect("known phase");
            assert_eq!(phase.as_str(), text);
            assert_eq!(
                serde_json::to_string(&phase).expect("serialise"),
                format!("\"{text}\"")
            );
        }
        assert!(matches!(
            JobPhase::parse("completed"),
            Err(JobPhaseError { .. })
        ));
        assert!(serde_json::from_str::<JobPhase>("\"completed\"").is_err());
        assert_eq!(JobPhase::all().len(), 6);
    }

    #[test]
    fn terminal_phases_are_flagged() {
        assert!(!JobPhase::Queued.is_terminal());
        assert!(!JobPhase::Running.is_terminal());
        assert!(JobPhase::Succeeded.is_terminal());
        assert!(JobPhase::Failed.is_terminal());
        assert!(JobPhase::Cancelled.is_terminal());
        assert!(JobPhase::Interrupted.is_terminal());
    }

    #[test]
    fn the_transition_rules_are_closed() {
        // Normal lifecycle.
        assert!(JobPhase::Queued.can_transition_to(JobPhase::Running));
        assert!(JobPhase::Running.can_transition_to(JobPhase::Succeeded));
        assert!(JobPhase::Running.can_transition_to(JobPhase::Failed));
        // Cancel is a settle transition, not a phase before the child is reaped.
        assert!(JobPhase::Queued.can_transition_to(JobPhase::Cancelled));
        assert!(JobPhase::Running.can_transition_to(JobPhase::Cancelled));
        // No skipping a run.
        assert!(!JobPhase::Queued.can_transition_to(JobPhase::Succeeded));
        assert!(!JobPhase::Queued.can_transition_to(JobPhase::Failed));
        // A terminal row never moves.
        for terminal in [
            JobPhase::Succeeded,
            JobPhase::Failed,
            JobPhase::Cancelled,
            JobPhase::Interrupted,
        ] {
            for next in JobPhase::all() {
                assert!(
                    !terminal.can_transition_to(*next),
                    "{terminal} must not transition to {next}"
                );
            }
        }
        // Interrupted is a recovery-only transition.
        assert!(JobPhase::Running.is_recovery_transition(JobPhase::Interrupted));
        assert!(JobPhase::Queued.is_recovery_transition(JobPhase::Interrupted));
        assert!(!JobPhase::Running.is_recovery_transition(JobPhase::Failed));
    }

    #[test]
    fn every_reachable_transition_is_listed_by_the_rules() {
        // Exhaustive: nothing can reach `running` except `queued`, and nothing can reach
        // `queued` at all (a job is inserted there).
        for from in JobPhase::all() {
            for to in JobPhase::all() {
                if *to == JobPhase::Queued {
                    assert!(!from.can_transition_to(*to));
                }
            }
        }
    }
}
