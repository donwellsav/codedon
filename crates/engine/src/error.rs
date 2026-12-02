//! Exit codes and the startup error surface.
//!
//! Exit codes are a contract with the Tauri shell, the CLI and (later) the installer, exactly like
//! the HTTP status mapping is a contract. They are deliberately small and honest:
//!
//! | code | meaning |
//! | --- | --- |
//! | `0` | clean shutdown, `status` says running, `stop` stopped it, `doctor` passed |
//! | `1` | fatal error: bad data dir, unreadable record/token, bind failure, failed stop |
//! | `3` | no engine is running for this data directory |
//! | `4` | the engine answered but refused us: bad token or contract mismatch |
//! | `5` | `doctor` found a failed check |
//! | `20` | another engine owns this data directory (`endpoint occupied`, the terminald convention) |
//!
//! `20` is reused from `codedon-terminald` on purpose so an operator learns one number for
//! "endpoint occupied" (architecture §2.5). It is the only code a second `serve` can exit with when
//! the data directory is busy.

use std::io;

use crate::data_dir::DataDirError;
use crate::lock::LockError;
use crate::logging::LogError;
use crate::record::RecordError;
use crate::token::TokenError;

/// The process exit codes of `codedond` (documented in the crate docs and the step-3 evidence).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExitCode {
    /// Everything the command promised happened.
    Ok,
    /// A fatal error; the message on stderr says what and where.
    Fatal,
    /// No engine is running for this data directory (`status`, `stop`).
    NotRunning,
    /// The engine answered but refused us: bad token or contract mismatch (`status`, `stop`).
    AuthOrContract,
    /// `doctor` completed and at least one check failed.
    DoctorFailed,
    /// Another engine owns this data directory (a second `serve`).
    LockHeld,
}

impl ExitCode {
    /// The numeric process exit code.
    #[must_use]
    pub const fn as_i32(self) -> i32 {
        match self {
            Self::Ok => 0,
            Self::Fatal => 1,
            Self::NotRunning => 3,
            Self::AuthOrContract => 4,
            Self::DoctorFailed => 5,
            Self::LockHeld => 20,
        }
    }
}

impl std::fmt::Display for ExitCode {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.as_i32())
    }
}

/// A startup (or lifecycle) failure. Every variant carries the path or context a human needs; the
/// CLI prints the whole chain and exits [`ExitCode::Fatal`], except a held lock which exits `20`.
#[derive(Debug, thiserror::Error)]
pub enum StartupError {
    /// The data directory could not be resolved, created or validated.
    #[error(transparent)]
    DataDir(#[from] DataDirError),

    /// The single-instance lock could not be taken (or another engine holds it).
    #[error(transparent)]
    Lock(#[from] LockError),

    /// Another engine owns this data directory. The owner pid comes from `engine.json` and is
    /// informational (nothing signals it); it exists so the message is actionable.
    #[error(
        "another codedond{} already owns this data directory; use `codedond status` or `codedond stop`",
        owner_pid.map(|pid| format!(" (pid {pid})")).unwrap_or_default()
    )]
    LockHeld {
        /// The owner's recorded pid, when `engine.json` was readable.
        owner_pid: Option<u32>,
    },

    /// `engine.json` is missing, unreadable or malformed.
    #[error(transparent)]
    Record(#[from] RecordError),

    /// The token file is missing, malformed or has insecure permissions.
    #[error(transparent)]
    Token(#[from] TokenError),

    /// Logging could not be initialised.
    #[error(transparent)]
    Logging(#[from] LogError),

    /// The loopback listener could not be bound.
    #[error("cannot bind {address}: {source}")]
    Bind {
        /// The address that was attempted (`127.0.0.1:0`).
        address: String,
        /// The OS error.
        source: io::Error,
    },

    /// The system clock is before the Unix epoch or outside the representable timestamp range.
    #[error("the system clock cannot be represented as a timestamp: {source}")]
    Clock {
        /// The clock error.
        source: codedon_model::TimestampError,
    },

    /// Another failure with a human context string.
    #[error("{context}: {source}")]
    Io {
        /// What was being attempted.
        context: String,
        /// The OS error.
        source: io::Error,
    },
}

impl StartupError {
    /// The exit code this failure maps to.
    #[must_use]
    pub fn exit_code(&self) -> ExitCode {
        match self {
            Self::LockHeld { .. } => ExitCode::LockHeld,
            _ => ExitCode::Fatal,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ExitCode;

    #[test]
    fn exit_codes_are_the_documented_numbers() {
        assert_eq!(ExitCode::Ok.as_i32(), 0);
        assert_eq!(ExitCode::Fatal.as_i32(), 1);
        assert_eq!(ExitCode::NotRunning.as_i32(), 3);
        assert_eq!(ExitCode::AuthOrContract.as_i32(), 4);
        assert_eq!(ExitCode::DoctorFailed.as_i32(), 5);
        assert_eq!(ExitCode::LockHeld.as_i32(), 20);
    }

    #[test]
    fn a_held_lock_exits_twenty_and_everything_else_is_fatal() {
        let held = super::StartupError::LockHeld {
            owner_pid: Some(4242),
        };
        assert_eq!(held.exit_code(), ExitCode::LockHeld);
        assert_eq!(held.exit_code().as_i32(), 20);
        assert!(held.to_string().contains("pid 4242"));

        let other = super::StartupError::Bind {
            address: "127.0.0.1:0".to_string(),
            source: std::io::Error::other("injected"),
        };
        assert_eq!(other.exit_code(), ExitCode::Fatal);
    }
}
