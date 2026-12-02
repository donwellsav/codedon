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

    /// The storage layer refused to open (newer/modified/corrupt database, non-local data
    /// directory, failed migration). Any of these is fatal at startup: serving on a database whose
    /// schema this build does not understand would be a lie about durability.
    #[error(transparent)]
    Storage(#[from] codedon_storage::StorageError),

    /// `codedon-core` could not start (the watcher supervisor or the event bus). The engine refuses
    /// to serve without its domain layer: a file API whose bus cannot start would silently lose
    /// events, which is the one outcome the SSE contract forbids.
    #[error(transparent)]
    Core(#[from] codedon_core::CoreError),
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

    /// A stable machine code for the failure, logged and printed by the CLI.
    ///
    /// Storage failures use the storage crate's own codes (`db_from_newer_version`,
    /// `db_migration_modified`, `data_dir_not_local`, …) so a support bundle can grep one
    /// vocabulary; the lifecycle failures keep the step-3 names.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::DataDir(_) => "data_dir_invalid",
            Self::Lock(_) => "engine_lock_failed",
            Self::LockHeld { .. } => "engine_lock_held",
            Self::Record(_) => "record_invalid",
            Self::Token(_) => "token_invalid",
            Self::Logging(_) => "log_init_failed",
            Self::Bind { .. } => "bind_failed",
            Self::Clock { .. } => "clock_invalid",
            Self::Io { .. } => "io",
            Self::Storage(error) => error.code(),
            Self::Core(error) => match error {
                codedon_core::CoreError::WatcherUnavailable { .. } => "core_watcher_unavailable",
                _ => "core_start_failed",
            },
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

    #[test]
    fn storage_failures_are_fatal_and_keep_their_storage_code() {
        let newer = super::StartupError::Storage(codedon_storage::StorageError::FromNewerVersion {
            db_version: 9,
            binary_version: 1,
        });
        assert_eq!(newer.exit_code(), ExitCode::Fatal);
        assert_eq!(newer.exit_code().as_i32(), 1);
        assert_eq!(newer.code(), "db_from_newer_version");
        assert!(newer.to_string().contains("update codedon"), "{newer}");

        let not_local =
            super::StartupError::Storage(codedon_storage::StorageError::DataDirNotLocal {
                path: "//server/share".to_string(),
                reason: "UNC".to_string(),
            });
        assert_eq!(not_local.code(), "data_dir_not_local");
        assert_eq!(
            super::StartupError::LockHeld { owner_pid: None }.code(),
            "engine_lock_held"
        );
        // Every variant has a non-empty, snake_case code.
        for error in [
            &newer,
            &not_local,
            &super::StartupError::DataDir(crate::data_dir::DataDirError::NotAbsolute {
                path: "relative".to_string(),
            }),
        ] {
            let code = error.code();
            assert!(
                !code.is_empty()
                    && code
                        .chars()
                        .all(|character| character.is_ascii_lowercase() || character == '_'),
                "{code}"
            );
        }
    }
}
