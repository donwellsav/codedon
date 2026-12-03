//! `CoreError` — the closed failure vocabulary of the core crate.
//!
//! `codedon-core` may not depend on `codedon-api` (the DAG gate's rule and §3.2 rule 3), so it
//! defines its own error type; the engine owns the **one** mapping from [`CoreError`] to the wire's
//! [`codedon_api::ErrorCode`](https://docs.rs/codedon-api) in `crates/engine/src/http/error.rs`.
//! Every variant names the surface that produced it and carries the context a human needs for a log
//! line; nothing carries file content, and a secret rule id is a rule *name*, never a value.
//!
//! The mapping is one-to-one and mechanical (research §11.2):
//!
//! | [`CoreError`] | wire code | HTTP |
//! | --- | --- | --- |
//! | `UnknownWorkspace` | `workspace_not_found` | 404 |
//! | `DuplicateRoot` | `workspace_exists` | 409 |
//! | `RootMissing` / `RootNotDir` | `workspace_path_missing` / `workspace_path_not_directory` | 400 |
//! | `RootForbidden` / `VcsInternal` | `workspace_path_forbidden` | 403 |
//! | `WorkspaceNotTrusted` | `workspace_not_trusted` | 409 |
//! | `Limit` | `workspace_limit` | 409 |
//! | `PathEscapes` | `path_escapes_root` | 400 |
//! | `LeafIsSymlink` / `LeafSymlink` | `symlink_refused` | 400 |
//! | `SecretRefused` | `file_secret_refused` | 403 |
//! | `NotFound` | `file_not_found` | 404 |
//! | `Exists` | `file_exists` | 409 |
//! | `IsDirectory` / `NotDirectory` | `file_is_directory` / `file_not_directory` | 400 |
//! | `DigestConflict` | `file_conflict` | 409 |
//! | `TooLarge` | `file_too_large` | 413 |
//! | `Binary` / `EncodingUnsupported` | `file_binary` / `file_encoding_unsupported` | 422 |
//! | `EventCursorInvalid` | `event_cursor_invalid` | 400 |
//! | `EventTooLarge` | `payload_too_large` | 413 |
//! | everything else | `internal` | 500 |

use std::io;

use codedon_model::{FileDigest, PathError, TimestampError};

/// Which registration/opening limit was hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitKind {
    /// At most `CoreLimits::max_workspaces` registrations.
    RegisteredWorkspaces,
    /// At most `CoreLimits::max_open_workspaces` workspaces with a live watcher.
    OpenWorkspaces,
}

impl LimitKind {
    /// The stable detail key used in the error payload.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RegisteredWorkspaces => "registered_workspaces",
            Self::OpenWorkspaces => "open_workspaces",
        }
    }
}

/// Why a root path may never be registered as a workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForbiddenReason {
    /// A filesystem/drive root (`/`, `C:/`, `//server/share`).
    FilesystemRoot,
    /// The user's home directory itself (a workspace must be a folder inside home or elsewhere).
    HomeDirectory,
    /// The engine's own data directory, an ancestor of it, or a folder inside it.
    EngineDataDir,
    /// A platform system tree (`%SystemRoot%`, `/System`, `/usr`, …).
    SystemTree,
}

impl ForbiddenReason {
    /// The stable detail string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FilesystemRoot => "filesystem_root",
            Self::HomeDirectory => "home_directory",
            Self::EngineDataDir => "engine_data_dir",
            Self::SystemTree => "system_tree",
        }
    }
}

impl std::fmt::Display for ForbiddenReason {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl std::fmt::Display for LimitKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// A core failure. The engine maps every variant to one wire error code (`http/error.rs`).
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    // ── workspaces ─────────────────────────────────────────────────────────────────────────
    /// No registration with that id.
    #[error("no workspace with id {workspace}")]
    UnknownWorkspace {
        /// The requested id.
        workspace: String,
    },
    /// The folder is already registered (canonical path, root key, or file id matched).
    #[error("the folder {requested} is already registered as {existing}")]
    DuplicateRoot {
        /// The registration that already owns the folder.
        existing: String,
        /// The requested root (canonical, display form).
        requested: String,
    },
    /// The folder does not exist.
    #[error("the workspace path {path} does not exist")]
    RootMissing {
        /// The requested path.
        path: String,
    },
    /// The path exists but is not a directory.
    #[error("the workspace path {path} is not a directory")]
    RootNotDir {
        /// The requested path.
        path: String,
    },
    /// The path may never be a workspace root.
    #[error("the workspace path {path} is forbidden: {reason}")]
    RootForbidden {
        /// The canonical path.
        path: String,
        /// Why it is refused.
        reason: ForbiddenReason,
    },
    /// Writes/renames need trust; reads do not.
    #[error("workspace {workspace} is not trusted: writes and jobs are refused until it is")]
    WorkspaceNotTrusted {
        /// The workspace id.
        workspace: String,
    },
    /// A registration/open limit was hit.
    #[error("{limit} limit reached ({current} of {max})")]
    Limit {
        /// Which limit.
        limit: LimitKind,
        /// The current count.
        current: usize,
        /// The configured maximum.
        max: usize,
    },

    // ── paths and the filesystem boundary ──────────────────────────────────────────────────
    /// The path's real location is outside the workspace root (lexically or through a link).
    #[error("the path escapes the workspace root: {path}")]
    PathEscapes {
        /// The offending (resolved) path.
        path: String,
    },
    /// A mutation or read leaf is a symbolic link or junction.
    #[error("refusing to follow a symbolic link at {path}")]
    LeafIsSymlink {
        /// The offending path.
        path: String,
    },
    /// The path is (or is inside) a VCS internal directory or codedon's own `.codedon` state.
    #[error("VCS internals and `.codedon` state may not be accessed through the API: {path}")]
    VcsInternal {
        /// The workspace-relative path.
        path: String,
    },
    /// The secret classifier matched and the active policy refuses the access.
    #[error("refusing `{rule}` content/path for this policy: {path}")]
    SecretRefused {
        /// The stable classifier rule id (`env_file`, `pem_private_key`, …).
        rule: String,
        /// The workspace-relative path.
        path: String,
    },
    /// No entry at the path.
    #[error("no file or directory at {path}")]
    NotFound {
        /// The workspace-relative path.
        path: String,
    },
    /// The target already exists.
    #[error("the target already exists: {path}")]
    Exists {
        /// The workspace-relative path.
        path: String,
    },
    /// A file was expected but the path is a directory.
    #[error("the path is a directory, not a file: {path}")]
    IsDirectory {
        /// The workspace-relative path.
        path: String,
    },
    /// A directory was expected but the path is a file/symlink.
    #[error("the path is not a directory: {path}")]
    NotDirectory {
        /// The workspace-relative path.
        path: String,
    },
    /// A non-recursive delete was asked for a directory that still has entries (phase B8.3).
    #[error("the directory is not empty: {path}")]
    NotEmpty {
        /// The workspace-relative path.
        path: String,
    },
    /// The client's `base_digest` no longer matches the file.
    #[error("the file changed on disk since base_digest: {path}")]
    DigestConflict {
        /// The workspace-relative path.
        path: String,
        /// The digest currently on disk, when it could be computed (an error detail, not prose).
        current: Option<FileDigest>,
    },
    /// The content exceeds the route's cap.
    #[error("the content is {size} bytes, over the {limit} byte cap")]
    TooLarge {
        /// Actual size.
        size: u64,
        /// The cap.
        limit: u64,
    },
    /// The file is binary (a NUL byte in the first 8 KiB).
    #[error("the file is binary and the text route refuses it: {path}")]
    Binary {
        /// The workspace-relative path.
        path: String,
    },
    /// The bytes are not valid UTF-8 (encoding detection is step 7's job).
    #[error("the file is not valid UTF-8 text: {path}")]
    EncodingUnsupported {
        /// The workspace-relative path.
        path: String,
    },
    /// A rename would cross a volume boundary.
    #[error("the rename crosses a filesystem boundary")]
    CrossDevice,
    /// A path the filesystem refused because it is unrepresentable.
    #[error("the path is not valid for the filesystem: {message}")]
    InvalidPath {
        /// The path-algebra message.
        message: String,
    },
    /// The request is semantically wrong (empty rename endpoint, the workspace root itself, …).
    #[error("invalid request: {message}")]
    InvalidRequest {
        /// What is wrong.
        message: String,
    },

    // ── events ────────────────────────────────────────────────────────────────────────────
    /// The replay cursor is not a valid `EventId` or names an id this engine never issued.
    #[error("the event cursor is invalid: {cursor}")]
    EventCursorInvalid {
        /// The offending value.
        cursor: String,
    },
    /// The serialised event payload exceeds the per-entry ring bound.
    #[error("the event payload is {bytes} bytes, over the {limit} byte ring bound")]
    EventTooLarge {
        /// Serialised size.
        bytes: usize,
        /// The bound (64 KiB).
        limit: usize,
    },
    /// The engine clock cannot be represented as a wire timestamp.
    #[error("the system clock cannot be represented as a timestamp: {source}")]
    Clock {
        /// The clock error.
        source: TimestampError,
    },

    // ── IO / facilities ───────────────────────────────────────────────────────────────────
    /// A filesystem operation failed for a reason the vocabulary does not model.
    #[error("{context}: {source}")]
    Io {
        /// What was being attempted.
        context: String,
        /// The OS error.
        source: io::Error,
    },
    /// The OS watcher could not be started for a root.
    #[error("the filesystem watcher is unavailable: {message}")]
    WatcherUnavailable {
        /// The watcher's message.
        message: String,
    },
    /// A transient unavailability (too many subscribers, a degraded dependency).
    #[error("unavailable: {message}")]
    Unavailable {
        /// What is unavailable and why.
        message: String,
    },
}

impl CoreError {
    /// A stable machine code for logs and (through the engine's mapping) the wire vocabulary.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::UnknownWorkspace { .. } => "workspace_not_found",
            Self::DuplicateRoot { .. } => "workspace_exists",
            Self::RootMissing { .. } => "workspace_path_missing",
            Self::RootNotDir { .. } => "workspace_path_not_directory",
            Self::RootForbidden { .. } => "workspace_path_forbidden",
            Self::WorkspaceNotTrusted { .. } => "workspace_not_trusted",
            Self::Limit { .. } => "workspace_limit",
            Self::PathEscapes { .. } => "path_escapes_root",
            Self::LeafIsSymlink { .. } => "symlink_refused",
            Self::VcsInternal { .. } => "workspace_path_forbidden",
            Self::SecretRefused { .. } => "file_secret_refused",
            Self::NotFound { .. } => "file_not_found",
            Self::Exists { .. } => "file_exists",
            Self::IsDirectory { .. } => "file_is_directory",
            Self::NotDirectory { .. } => "file_not_directory",
            Self::NotEmpty { .. } => "file_not_empty",
            Self::DigestConflict { .. } => "file_conflict",
            Self::TooLarge { .. } => "file_too_large",
            Self::Binary { .. } => "file_binary",
            Self::EncodingUnsupported { .. } => "file_encoding_unsupported",
            Self::CrossDevice => "invalid_request",
            Self::InvalidPath { .. } => "invalid_path",
            Self::InvalidRequest { .. } => "invalid_request",
            Self::EventCursorInvalid { .. } => "event_cursor_invalid",
            Self::EventTooLarge { .. } => "payload_too_large",
            Self::Clock { .. } => "internal",
            Self::Io { .. } => "internal",
            Self::WatcherUnavailable { .. } => "unavailable",
            Self::Unavailable { .. } => "unavailable",
        }
    }

    /// True when the caller can fix the request (4xx); false means internal/transient.
    #[must_use]
    pub fn is_client_error(&self) -> bool {
        !matches!(
            self,
            Self::Clock { .. }
                | Self::Io { .. }
                | Self::WatcherUnavailable { .. }
                | Self::Unavailable { .. }
        )
    }

    /// Map a path-algebra error from the model into the boundary vocabulary.
    ///
    /// The model validates syntax and algebra; core owns the OS boundary, so this is the one place
    /// the two vocabularies meet.
    #[must_use]
    pub fn from_path_error(error: PathError) -> Self {
        match error {
            PathError::EscapesRoot | PathError::EscapesRootAt { .. } => Self::PathEscapes {
                path: error.to_string(),
            },
            PathError::SymlinkRefused { path } => Self::LeafIsSymlink { path },
            PathError::ResolveFailed { path, .. } => Self::NotFound { path },
            other => Self::InvalidPath {
                message: other.to_string(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CoreError, ForbiddenReason, LimitKind};

    #[test]
    fn every_variant_has_a_stable_snake_case_code() {
        let errors = vec![
            CoreError::UnknownWorkspace {
                workspace: "ws-1".to_string(),
            },
            CoreError::DuplicateRoot {
                existing: "ws-1".to_string(),
                requested: "C:/x".to_string(),
            },
            CoreError::RootMissing {
                path: "C:/x".to_string(),
            },
            CoreError::RootNotDir {
                path: "C:/x".to_string(),
            },
            CoreError::RootForbidden {
                path: "C:/".to_string(),
                reason: ForbiddenReason::FilesystemRoot,
            },
            CoreError::WorkspaceNotTrusted {
                workspace: "ws-1".to_string(),
            },
            CoreError::Limit {
                limit: LimitKind::OpenWorkspaces,
                current: 8,
                max: 8,
            },
            CoreError::PathEscapes {
                path: "C:/x".to_string(),
            },
            CoreError::LeafIsSymlink {
                path: "C:/x".to_string(),
            },
            CoreError::VcsInternal {
                path: ".git/config".to_string(),
            },
            CoreError::SecretRefused {
                rule: "env_file".to_string(),
                path: ".env".to_string(),
            },
            CoreError::NotFound {
                path: "a".to_string(),
            },
            CoreError::Exists {
                path: "a".to_string(),
            },
            CoreError::IsDirectory {
                path: "a".to_string(),
            },
            CoreError::NotDirectory {
                path: "a".to_string(),
            },
            CoreError::NotEmpty {
                path: "a".to_string(),
            },
            CoreError::DigestConflict {
                path: "a".to_string(),
                current: None,
            },
            CoreError::TooLarge { size: 2, limit: 1 },
            CoreError::Binary {
                path: "a".to_string(),
            },
            CoreError::EncodingUnsupported {
                path: "a".to_string(),
            },
            CoreError::CrossDevice,
            CoreError::InvalidPath {
                message: "bad".to_string(),
            },
            CoreError::InvalidRequest {
                message: "bad".to_string(),
            },
            CoreError::EventCursorInvalid {
                cursor: "x".to_string(),
            },
            CoreError::EventTooLarge { bytes: 2, limit: 1 },
            CoreError::Io {
                context: "read".to_string(),
                source: std::io::Error::other("disk"),
            },
            CoreError::WatcherUnavailable {
                message: "nope".to_string(),
            },
        ];
        for error in &errors {
            let code = error.code();
            assert!(
                !code.is_empty()
                    && code
                        .chars()
                        .all(|character| character.is_ascii_lowercase() || character == '_'),
                "{code}"
            );
        }
        assert!(CoreError::CrossDevice.is_client_error());
        assert!(
            !CoreError::Io {
                context: "x".to_string(),
                source: std::io::Error::other("y"),
            }
            .is_client_error()
        );
    }

    #[test]
    fn path_errors_map_to_the_boundary_vocabulary() {
        use codedon_model::PathError;
        assert!(matches!(
            CoreError::from_path_error(PathError::EscapesRoot),
            CoreError::PathEscapes { .. }
        ));
        assert!(matches!(
            CoreError::from_path_error(PathError::SymlinkRefused {
                path: "a".to_string()
            }),
            CoreError::LeafIsSymlink { .. }
        ));
        assert!(matches!(
            CoreError::from_path_error(PathError::Nul),
            CoreError::InvalidPath { .. }
        ));
    }
}
