//! The typed LSP error vocabulary.
//!
//! The engine maps these onto the wire's closed `ErrorCode` vocabulary; each variant is a *distinct
//! client decision* (retry, show an install hint, re-preview, ask for trust), which is the rule
//! step 4/5 already applied to their error sets.

use codedon_core::CoreError;
use codedon_document::DocumentError;

use crate::jsonrpc::{FramingError, ResponseError};

/// An LSP failure.
#[derive(Debug, thiserror::Error)]
pub enum LspError {
    /// The server could not be spawned.
    #[error("language server could not start: {reason}")]
    Spawn {
        /// The reason.
        reason: String,
    },
    /// No running server for that id/workspace.
    #[error("no language server `{id}` is running")]
    ServerNotFound {
        /// The server id.
        id: String,
    },
    /// The server is switched off in the LSP configuration.
    #[error("language server `{id}` is disabled in the LSP configuration")]
    ServerDisabled {
        /// The server id.
        id: String,
    },
    /// The transport or framing broke; the server was killed.
    #[error("language server protocol failure: {source}")]
    Framing {
        /// The framing failure.
        #[source]
        source: FramingError,
    },
    /// The server exited while a request was in flight.
    #[error("language server exited (code {code:?}): {stderr_tail}")]
    ServerExited {
        /// The exit code, when the OS reported one.
        code: Option<i32>,
        /// The captured stderr tail (bounded).
        stderr_tail: String,
    },
    /// A request exceeded its deadline (the client then sent `$/cancelRequest`).
    #[error("language server request `{method}` timed out after {elapsed_ms} ms")]
    Timeout {
        /// The method.
        method: String,
        /// The elapsed milliseconds.
        elapsed_ms: u64,
    },
    /// The caller cancelled the request (the client sent `$/cancelRequest`).
    #[error("language server request cancelled")]
    Cancelled,
    /// The server answered with a JSON-RPC error.
    #[error("language server rejected `{method}`: {error:?}")]
    Rpc {
        /// The method.
        method: String,
        /// The error object.
        error: ResponseError,
    },
    /// The server does not advertise a capability the request needs.
    #[error("the language server does not support `{method}`")]
    CapabilityMissing {
        /// The feature name (`hover`, `completion`, …).
        method: String,
    },
    /// The server negotiated a position encoding the engine does not implement.
    #[error("unsupported position encoding `{encoding}`")]
    PositionEncoding {
        /// The encoding the server asked for.
        encoding: String,
    },
    /// The server speaks LSP 3.17 but answered `initialize` without capabilities.
    #[error("the server's initialize result is not usable: {reason}")]
    InvalidInitialize {
        /// The reason.
        reason: String,
    },
    /// A position/range crossed the document crate's boundary (a lone surrogate, a bad line).
    #[error(transparent)]
    Document(#[from] DocumentError),
    /// The confined filesystem boundary refused a read/write.
    #[error(transparent)]
    Core(#[from] CoreError),
    /// An edit plan target was refused before anything was written.
    #[error("the edit target `{path}` was refused: {reason}")]
    EditTargetRefused {
        /// The root-relative path.
        path: String,
        /// The stable reason (`outside_root`, `vcs`, `secret`, `not_found`, `too_large`, …).
        reason: String,
    },
    /// The file changed between preview and apply (the whole sweep is aborted).
    #[error("the edit plan is stale for `{path}`")]
    EditStale {
        /// The first stale path.
        path: String,
    },
    /// The plan id is unknown or its 60 s TTL expired.
    #[error("the edit plan `{plan_id}` is unknown or expired")]
    PlanExpired {
        /// The plan id.
        plan_id: String,
    },
    /// A mutating command was requested without the explicit confirmation token.
    #[error("the command `{command}` mutates source; confirm it before running")]
    ConfirmationRequired {
        /// The command id.
        command: String,
    },
    /// A code-lens command was refused before anything ran: a runnable the engine cannot map to a
    /// bounded job (a shell runnable, a `cargo` override, an unsupported runnable kind, a working
    /// directory outside the workspace), or a command no configured server advertises.
    ///
    /// The reason is a stable token (`runnable_not_cargo`, `runnable_override_cargo`,
    /// `runnable_unsupported_subcommand`, `runnable_cwd_outside_workspace`, …), never server text.
    #[error("the language server command `{command}` is refused: {reason}")]
    CommandRefused {
        /// The command id.
        command: String,
        /// The stable refusal token.
        reason: String,
    },
    /// The edit plan was already applied (single use).
    #[error("the edit plan `{plan_id}` was already applied")]
    PlanConsumed {
        /// The plan id.
        plan_id: String,
    },
    /// A local IO operation failed.
    #[error("lsp io: {context}")]
    Io {
        /// What was attempted.
        context: String,
        /// The OS error.
        #[source]
        source: std::io::Error,
    },
}

impl LspError {
    /// The stable wire code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Spawn { .. } | Self::Framing { .. } | Self::ServerExited { .. } => {
                "lsp_server_failed"
            }
            Self::ServerNotFound { .. } | Self::ServerDisabled { .. } => "lsp_server_not_found",
            Self::Timeout { .. } => "lsp_timeout",
            Self::Cancelled => "lsp_cancelled",
            Self::Rpc { .. } => "lsp_server_failed",
            Self::CapabilityMissing { .. } => "lsp_capability_missing",
            Self::CommandRefused { .. } => "lsp_capability_missing",
            Self::PositionEncoding { .. } | Self::InvalidInitialize { .. } => "lsp_server_failed",
            Self::Document(_) | Self::Core(_) => "lsp_server_failed",
            Self::EditTargetRefused { .. } => "lsp_edit_target_refused",
            Self::EditStale { .. } => "lsp_edit_stale",
            Self::PlanExpired { .. } | Self::PlanConsumed { .. } => "lsp_edit_plan_expired",
            Self::ConfirmationRequired { .. } => "lsp_confirmation_required",
            Self::Io { .. } => "lsp_server_failed",
        }
    }

    /// Build an [`LspError::Io`] with context.
    pub fn io(context: impl Into<String>, source: std::io::Error) -> Self {
        Self::Io {
            context: context.into(),
            source,
        }
    }

    /// True when the server answered LSP `ContentModified` (`-32801`).
    ///
    /// The protocol defines this as a **retryable** answer: "the content of a document got modified
    /// outside of the client's knowledge… the request should be retried". rust-analyzer 1.99 uses it
    /// for every request while its project model is still loading, so a real-server first hover
    /// arrives as this code rather than a result (the fake server never does that). Callers that
    /// can wait (the engine's read-only requests) treat it as "not ready yet"; the semantic-token
    /// delta path already treats it as a stale `resultId` and falls back to `full`.
    #[must_use]
    pub fn is_content_modified(&self) -> bool {
        matches!(
            self,
            Self::Rpc { error, .. } if error.code == -32801
        )
    }

    /// True when the server rejected the request because it does not support it (`MethodNotFound`,
    /// `-32601`) even though `initialize` advertised the capability.
    ///
    /// LSP allows a server to advertise a provider and still answer `MethodNotFound` for a
    /// particular document/feature (a language without rename, a file the project does not own); the
    /// engine maps that to its typed capability refusal rather than a generic server failure.
    #[must_use]
    pub fn is_method_not_found(&self) -> bool {
        matches!(
            self,
            Self::Rpc { error, .. } if error.code == -32601
        )
    }
}

impl From<FramingError> for LspError {
    fn from(source: FramingError) -> Self {
        Self::Framing { source }
    }
}
