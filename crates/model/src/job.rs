//! Job vocabulary.
//!
//! The model owns only the phase names and the id; the job engine (step 5 / phase B3) owns
//! the state machine. Keeping the phase vocabulary here means the event payloads and the API
//! query types cannot drift from each other.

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
    /// Cancelled by the user or the engine.
    Cancelled,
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
        }
    }

    /// True for phases after which no further transition happens.
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Cancelled)
    }

    /// Parse a wire string; unknown phases fail closed.
    pub fn parse(text: &str) -> Result<Self, JobPhaseError> {
        match text {
            "queued" => Ok(Self::Queued),
            "running" => Ok(Self::Running),
            "succeeded" => Ok(Self::Succeeded),
            "failed" => Ok(Self::Failed),
            "cancelled" => Ok(Self::Cancelled),
            other => Err(JobPhaseError {
                value: other.to_string(),
            }),
        }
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
        for text in ["queued", "running", "succeeded", "failed", "cancelled"] {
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
    }

    #[test]
    fn terminal_phases_are_flagged() {
        assert!(!JobPhase::Queued.is_terminal());
        assert!(!JobPhase::Running.is_terminal());
        assert!(JobPhase::Succeeded.is_terminal());
        assert!(JobPhase::Failed.is_terminal());
        assert!(JobPhase::Cancelled.is_terminal());
    }
}
