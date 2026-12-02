//! The index's typed error vocabulary.
//!
//! The engine maps these onto the wire's closed [`codedon_api::ErrorCode`] vocabulary; the index
//! crate never names `codedon-api` (the DAG gate). Every variant has a stable [`IndexError::code`]
//! so the engine's mapping is a table, not an inference.
//!
//! [`codedon_api::ErrorCode`]: ../codedon_api/enum.ErrorCode.html

use codedon_core::CoreError;

/// Anything the index can refuse or fail with.
#[derive(Debug, thiserror::Error)]
pub enum IndexError {
    /// `code.db` could not be opened, migrated or queried.
    #[error("index database: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// A filesystem operation outside the confined boundary failed.
    #[error(transparent)]
    Core(#[from] CoreError),
    /// A local IO operation (creating the directory, reading the DB size, …) failed.
    #[error("index io: {context}")]
    Io {
        /// What was being attempted.
        context: String,
        /// The underlying OS error.
        #[source]
        source: std::io::Error,
    },
    /// The index has not been built yet for this workspace.
    #[error("the index is not ready")]
    NotReady,
    /// A `QuerySpec` was rejected before it reached SQLite.
    #[error("invalid search query: {0}")]
    InvalidQuery(String),
    /// A configured cap was exceeded (`index_limit` on the wire).
    #[error("index limit exceeded: {kind}")]
    Limit {
        /// The cap that was hit (`max_files`, `max_total_bytes`, `max_file_bytes`).
        kind: &'static str,
    },
    /// The build job was cancelled; the batches already committed stay committed.
    #[error("index build cancelled")]
    Cancelled,
    /// The index is being rebuilt/replaced at this instant.
    #[error("index unavailable: {0}")]
    Unavailable(String),
}

impl IndexError {
    /// The stable code (`index_not_ready`, `index_limit`, `search_query_invalid`, …).
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Sqlite(_) | Self::Io { .. } => "index_failed",
            Self::Core(error) => error.code(),
            Self::NotReady => "index_not_ready",
            Self::InvalidQuery(_) => "search_query_invalid",
            Self::Limit { .. } => "index_limit",
            Self::Cancelled => "cancelled",
            Self::Unavailable(_) => "unavailable",
        }
    }

    /// Build an [`IndexError::Io`] with context.
    pub fn io(context: impl Into<String>, source: std::io::Error) -> Self {
        Self::Io {
            context: context.into(),
            source,
        }
    }
}

/// A convenience alias for the index's fallible operations.
pub type IndexResult<T> = Result<T, IndexError>;
