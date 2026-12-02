//! The engine client: discovery files, token handling, HTTP/SSE transport and the restart
//! supervisor.
//!
//! This module is the **only** place in the shell that knows an engine exists. Everything it needs
//! is derived from the wire contract (`codedon-api`) and the engine's own discovery files, whose
//! shapes are documented in `crates/engine`:
//!
//! | file (in the data directory) | shape | read by |
//! | --- | --- | --- |
//! | `engine.json` | [`record::EngineRecord`] — port, token **path**, contract, version, schema | [`record::read`] |
//! | `engine.token` | 64 lowercase hex characters, one line | [`token::EngineToken::load`] |
//!
//! The token is read into a zeroize-on-drop wrapper ([`token::EngineToken`]) and never appears in a
//! command result, a log line, or an error message (research §10.4; the tests in `tests/` assert it).

pub mod binary;
pub mod client;
pub mod data_dir;
pub mod event_view;
pub mod record;
pub mod status;
pub mod supervisor;
pub mod token;

pub use binary::{EngineProgram, discover as discover_engine_binary};
pub use client::{EngineClient, EventStream};
pub use event_view::{EngineEventFrame, EngineEventView, SseGapView};
pub use record::{EngineRecord, SchemaInfo};
pub use status::{
    ConnectionState, EngineDiagnostics, EngineHealthSnapshot, EngineSource, EngineStatus,
    StatusError,
};
pub use supervisor::{
    ActivityGate, ActivityLease, BackoffPolicy, SupervisorConfig, SupervisorHandle,
};
pub use token::EngineToken;

/// Why an engine operation failed.
///
/// *Engine* failures carry the engine's own code (the closed `codedon-api::ErrorCode` vocabulary),
/// so the UI's error type has one vocabulary across both hops. *Shell* failures name the shell-side
/// code. A contract mismatch is its own arm because it is not retryable and needs a human.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EngineError {
    /// No `engine.json` exists: no engine has ever run for this data directory.
    #[error("no engine discovery file at {path}")]
    NotRunning {
        /// The expected record path.
        path: String,
    },
    /// The discovery file or token file is malformed or stale.
    #[error("engine discovery file is invalid: {message}")]
    InvalidRecord {
        /// What was wrong.
        message: String,
    },
    /// The HTTP request failed at the transport level (connection refused, timeout, …).
    #[error("engine transport error: {message}")]
    Transport {
        /// The underlying message (never contains the token).
        message: String,
        /// Whether a retry may succeed.
        retryable: bool,
    },
    /// The engine answered with its error envelope.
    #[error("engine returned {status} {code}: {message}")]
    Api {
        /// The HTTP status.
        status: u16,
        /// The engine's stable code.
        code: String,
        /// The engine's message.
        message: String,
        /// Whether the engine says a retry may succeed.
        retryable: bool,
        /// Structured detail, if any.
        details: Option<serde_json::Value>,
    },
    /// The engine speaks a contract this shell cannot drive.
    #[error("engine contract {engine} does not match this shell's {shell}")]
    ContractMismatch {
        /// The engine's contract version.
        engine: String,
        /// The shell's contract version.
        shell: String,
    },
    /// The engine binary could not be located.
    #[error("cannot find the codedond engine binary: {message}")]
    BinaryNotFound {
        /// The searched candidates, one per line.
        message: String,
    },
    /// The engine process could not be spawned.
    #[error("cannot spawn the codedond engine: {message}")]
    Spawn {
        /// The OS error, redacted of any secret (there is no secret in a spawn).
        message: String,
    },
    /// The engine did not become healthy within the start timeout.
    #[error("the engine did not become ready within {timeout_ms} ms: {message}")]
    StartTimeout {
        /// The timeout that elapsed.
        timeout_ms: u64,
        /// The last observed state.
        message: String,
    },
    /// The engine reported a state this shell does not accept (`failed`).
    #[error("the engine is not accepting work: {message}")]
    NotReady {
        /// The reason.
        message: String,
    },
    /// A shell-side validation refused the operation.
    #[error("{message}")]
    Invalid {
        /// The reason.
        message: String,
    },
}

impl EngineError {
    /// True when retrying the same operation may succeed.
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Transport { retryable, .. } | Self::Api { retryable, .. } => *retryable,
            Self::NotRunning { .. } | Self::StartTimeout { .. } | Self::NotReady { .. } => true,
            Self::InvalidRecord { .. }
            | Self::ContractMismatch { .. }
            | Self::BinaryNotFound { .. }
            | Self::Spawn { .. }
            | Self::Invalid { .. } => false,
        }
    }

    /// A short machine code for the shell's status/diagnostics records.
    #[must_use]
    pub fn code(&self) -> &str {
        use crate::error::codes;
        match self {
            Self::NotRunning { .. } => codes::ENGINE_UNAVAILABLE,
            Self::InvalidRecord { .. } => codes::ENGINE_RECORD_INVALID,
            Self::Transport { .. } => codes::ENGINE_UNAVAILABLE,
            Self::Api { code, .. } => code,
            Self::ContractMismatch { .. } => codes::ENGINE_CONTRACT_MISMATCH,
            Self::BinaryNotFound { .. } | Self::Spawn { .. } => codes::ENGINE_SPAWN_FAILED,
            Self::StartTimeout { .. } => codes::ENGINE_UNAVAILABLE,
            Self::NotReady { .. } => codes::ENGINE_NOT_READY,
            Self::Invalid { .. } => codes::INVALID_ARGUMENT,
        }
    }

    /// Project into the IPC error envelope (research §10.2: one error shape across both hops).
    #[must_use]
    pub fn into_shell_error(self) -> crate::error::ShellError {
        let code = self.code().to_string();
        let retryable = self.is_retryable();
        let details = match &self {
            Self::Api {
                status, details, ..
            } => Some(serde_json::json!({ "status": status, "engine": details })),
            Self::ContractMismatch { engine, shell } => {
                Some(serde_json::json!({ "engine": engine, "shell": shell }))
            }
            _ => None,
        };
        let message = self.to_string();
        let mut error = crate::error::ShellError::new(code, message);
        if retryable {
            error = error.retryable();
        }
        if let Some(details) = details {
            error = error.with_details(details);
        }
        error
    }
}
