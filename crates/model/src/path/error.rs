//! The path algebra error type.

/// Why a path (or file URI) was refused.
///
/// Every variant names a *policy*, not an implementation detail: the message is what a user
/// can act on, and the variant is what the engine maps to a stable `/v1` error code. The
/// crate never returns an opaque `io::Error` — IO effects are the caller's, through
/// [`super::PathResolver`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PathError {
    /// The input was empty.
    #[error("path must not be empty")]
    Empty,
    /// The path is not absolute in the requested style.
    #[error("path must be absolute")]
    NotAbsolute,
    /// A relative path was expected (a workspace-relative path is never absolute).
    #[error("path must be relative to the workspace root")]
    NotRelative,
    /// A relative path contained `..`.
    #[error("path must not contain `..`")]
    Traversal,
    /// Resolving `..` would climb above the filesystem root.
    #[error("path climbs above the filesystem root")]
    EscapesRoot,
    /// The path contains a NUL byte.
    #[error("path must not contain a NUL byte")]
    Nul,
    /// The path is longer than [`super::MAX_PATH_TEXT`].
    #[error("path is longer than {max} characters")]
    TooLong {
        /// The limit that was exceeded.
        max: usize,
    },
    /// A Windows path component names a reserved device.
    #[error("`{component}` is a reserved Windows name")]
    ReservedName {
        /// The offending component.
        component: String,
    },
    /// A Windows path component ends with a dot or space.
    #[error("`{component}` ends with a dot or space, which Windows would strip")]
    TrailingDotOrSpace {
        /// The offending component.
        component: String,
    },
    /// A Windows path component contains a character Win32 forbids.
    #[error("`{component}` contains `{character}`, which is not allowed in a Windows file name")]
    InvalidCharacter {
        /// The offending component.
        component: String,
        /// The forbidden character.
        character: char,
    },
    /// A UNC path did not name a server and a share.
    #[error("a UNC path must name a server and a share (\\\\server\\share)")]
    UncIncomplete,
    /// The path names a Windows namespace this model refuses to represent.
    #[error("unsupported path syntax: {what}")]
    Unsupported {
        /// What was seen.
        what: &'static str,
    },
    /// A file URI was given but its scheme is not `file`.
    #[error("a file URI must use the `file` scheme")]
    NotFileUri,
    /// A file URI used an invalid percent escape.
    #[error("file URI has an invalid percent escape")]
    InvalidPercentEncoding,
    /// A file URI is not well formed.
    #[error("invalid file URI: {what}")]
    InvalidUri {
        /// What is wrong with it.
        what: &'static str,
    },
    /// A symlink resolution step failed (reported by the injected resolver).
    #[error("could not resolve `{path}`: {reason}")]
    ResolveFailed {
        /// The path that could not be resolved.
        path: String,
        /// Why, in the resolver's words.
        reason: String,
    },
    /// A mutation target is a symlink.
    #[error("`{path}` is a symbolic link; refusing to mutate through it")]
    SymlinkRefused {
        /// The link that was refused.
        path: String,
    },
    /// The path is outside the root it was confined to.
    #[error("`{path}` is outside the workspace root")]
    EscapesRootAt {
        /// The resolved path that escaped.
        path: String,
    },
}
