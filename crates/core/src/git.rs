//! argv-only git for the SCM panel (phase B8.1).
//!
//! Every operation runs `git` as an **argument vector** (never a shell), with
//! `GIT_TERMINAL_PROMPT=0` and `GIT_PAGER=cat`, a 30 s wall clock, bounded output and a
//! repository-relative, confined, non-secret path set. There is no libgit2 and no working-tree
//! mutation that bypasses git's own index/ref machinery.
//!
//! The module is the engine's git domain layer: it returns plain typed values (no `codedon-api`
//! wire types, no HTTP) and the engine's `http/git.rs` maps them. It is deliberately *not* a git
//! client: no network verbs (fetch/pull/push/clone — clone is the repository-level route), no
//! history graph, no blame.
//!
//! # Bounds
//!
//! | budget | value | where |
//! | --- | --- | --- |
//! | per-invocation wall clock | 30 s (kill on expiry) | [`run_limited`] |
//! | captured stdout/stderr | 8 MiB (truncation is reported) | [`GIT_OUTPUT_LIMIT_BYTES`] |
//! | one file's unified patch | 512 KiB | [`PATCH_MAX_BYTES`] |
//! | hunk listing | 500 files / 2,000 hunks | [`HUNK_FILES_MAX`], [`HUNK_ROWS_MAX`] |
//! | diff context | default 3, max 20 | [`DIFF_CONTEXT_DEFAULT`], [`DIFF_CONTEXT_MAX`] |
//! | log page | default 20, max 200 | [`LOG_LIMIT_DEFAULT`], [`LOG_LIMIT_MAX`] |
//! | paths per mutation | 1,000 | [`PATHS_MAX`] |
//! | commit subject | 20,000 characters | [`COMMIT_MESSAGE_MAX_CHARS`] |
//! | branch name | 200 characters | [`BRANCH_MAX_CHARS`] |
//!
//! # Stale decisions
//!
//! A listing reports a `base_sha256` (the SHA-256 of the unified patch it returned for that file
//! and side). Every mutation accepts an optional `base_sha256`; when supplied and the current
//! patch no longer matches, the mutation is refused with [`GitError::stale`] and writes nothing.
//! Hunk ids are the reference engine's documented formula — SHA-1 over
//! `path\0header\0index\0side` — so a hunk id from the previous engine and this engine agree for
//! the same working tree.
//!
//! # Confinement and secrets
//!
//! A path must parse as a [`codedon_model::RootRelativePath`] (no absolute form, no `..`), survive
//! [`crate::confine::validate_relative`] (no `.git`/`.hg`/`.svn`/`.codedon`, no Windows reserved
//! names) and must not match the credential classifier ([`crate::secret::classify_path`]); the
//! refusal is by rule name, never by content.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use codedon_model::{FileDigest, RootRelativePath};

use crate::confine;
use crate::digest::digest_bytes;

/// The wall clock for one git invocation.
pub const GIT_TIMEOUT: Duration = Duration::from_secs(30);
/// The captured stdout/stderr cap (truncation is reported, never silent).
pub const GIT_OUTPUT_LIMIT_BYTES: usize = 8 * 1024 * 1024;
/// The per-file unified-patch cap (diff response and hunk listing).
pub const PATCH_MAX_BYTES: usize = 512 * 1024;
/// The default unified context.
pub const DIFF_CONTEXT_DEFAULT: u32 = 3;
/// The largest unified context a request may ask for.
pub const DIFF_CONTEXT_MAX: u32 = 20;
/// The default `git log` page size.
pub const LOG_LIMIT_DEFAULT: u32 = 20;
/// The largest `git log` page size.
pub const LOG_LIMIT_MAX: u32 = 200;
/// The hunk listing's file cap.
pub const HUNK_FILES_MAX: usize = 500;
/// The hunk listing's hunk cap.
pub const HUNK_ROWS_MAX: usize = 2_000;
/// The path cap for one stage/unstage/commit request.
pub const PATHS_MAX: usize = 1_000;
/// The commit-message cap in Unicode scalar values.
pub const COMMIT_MESSAGE_MAX_CHARS: usize = 20_000;
/// The branch-name cap in Unicode scalar values.
pub const BRANCH_MAX_CHARS: usize = 200;
/// The per-request cap on hunks a line selection may target.
pub const LINE_HUNKS_MAX: usize = 200;
/// The per-request cap on individually selected lines.
pub const LINE_SELECTION_MAX: usize = 4_096;
/// The number of leading bytes read when sniffing a file's encoding.
pub const ENCODING_SNIFF_BYTES: u64 = 8 * 1024;
/// The outline symbol cap for one file.
pub const OUTLINE_SYMBOLS_MAX: usize = 500;
/// The largest file the outline route reads (a parse of a multi-megabyte generated file is not a
/// useful document outline).
pub const OUTLINE_MAX_BYTES: u64 = 8 * 1024 * 1024;

/// A git failure. The engine maps the kind to one wire error code; the message is human prose and
/// may change, the kind and the `details` fields are the contract.
///
/// The detail block is boxed so `Result<_, GitError>` stays small (clippy's `result_large_err`);
/// the accessors below keep the call sites unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitError {
    kind: GitErrorKind,
    detail: Box<GitErrorDetail>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct GitErrorDetail {
    message: String,
    path: Option<String>,
    hunk_id: Option<String>,
    exit_code: Option<i32>,
    stderr: Option<String>,
    expected: Option<String>,
    current: Option<String>,
}

/// What went wrong. One variant per distinct client decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitErrorKind {
    /// git is not installed or not on `PATH`.
    Unavailable,
    /// The workspace root is not a git work tree.
    NotRepository,
    /// The supplied path is not a valid repository-relative path.
    InvalidPath,
    /// The path names VCS metadata or `.codedon` state.
    ProtectedPath,
    /// The path matches the credential classifier.
    SecretPath,
    /// No such path in the repository.
    PathNotFound,
    /// The request is semantically invalid (empty path list, bad context, …).
    InvalidRequest,
    /// A branch name is not valid.
    InvalidBranch,
    /// The commit message is empty.
    EmptyMessage,
    /// The commit message exceeds the cap.
    MessageTooLong,
    /// There is nothing staged to commit.
    NothingToCommit,
    /// The hunk is no longer in the current diff (or was never listed).
    HunkConflict,
    /// The decision word is not `stage`, `unstage` or `discard`.
    InvalidDecision,
    /// The hunk decision names a side that cannot take that decision.
    InvalidHunkDecision,
    /// The file's patch is binary, so it has no hunks to decide.
    BinaryFile,
    /// The file's patch was cut at the cap, so hunks cannot be applied reliably.
    PatchTooLarge,
    /// The client's `base_sha256` no longer matches the current patch.
    Stale,
    /// A git invocation exceeded [`GIT_TIMEOUT`].
    Timeout,
    /// A git invocation failed (or produced unusable output).
    Failed,
    /// A checkout was refused by git (dirty tree, missing branch, existing name).
    CheckoutFailed,
    /// Captured output exceeded [`GIT_OUTPUT_LIMIT_BYTES`].
    OutputLimit,
}

impl GitError {
    fn new(kind: GitErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            detail: Box::new(GitErrorDetail {
                message: message.into(),
                path: None,
                hunk_id: None,
                exit_code: None,
                stderr: None,
                expected: None,
                current: None,
            }),
        }
    }

    fn with_path(mut self, path: impl Into<String>) -> Self {
        self.detail.path = Some(path.into());
        self
    }

    fn with_hunk(mut self, hunk_id: impl Into<String>) -> Self {
        self.detail.hunk_id = Some(hunk_id.into());
        self
    }

    fn with_git(mut self, exit_code: Option<i32>, stderr: impl Into<String>) -> Self {
        self.detail.exit_code = exit_code;
        self.detail.stderr = Some(stderr.into());
        self
    }

    fn with_hashes(mut self, expected: Option<&FileDigest>, current: Option<&FileDigest>) -> Self {
        self.detail.expected = expected.map(FileDigest::as_str).map(str::to_string);
        self.detail.current = current.map(FileDigest::as_str).map(str::to_string);
        self
    }

    /// The stable failure kind (the engine maps it to one wire code).
    #[must_use]
    pub const fn kind(&self) -> GitErrorKind {
        self.kind
    }

    /// The human message.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.detail.message
    }

    /// The repository-relative path the failure concerns, when there is one.
    #[must_use]
    pub fn path(&self) -> Option<&str> {
        self.detail.path.as_deref()
    }

    /// The hunk id the failure concerns, when there is one.
    #[must_use]
    pub fn hunk_id(&self) -> Option<&str> {
        self.detail.hunk_id.as_deref()
    }

    /// git's exit code, when the failure came from a completed invocation.
    #[must_use]
    pub const fn exit_code(&self) -> Option<i32> {
        self.detail.exit_code
    }

    /// git's stderr tail, when the failure came from a completed invocation.
    #[must_use]
    pub fn stderr(&self) -> Option<&str> {
        self.detail.stderr.as_deref()
    }

    /// The stale check's expected digest.
    #[must_use]
    pub fn expected(&self) -> Option<&str> {
        self.detail.expected.as_deref()
    }

    /// The stale check's observed digest.
    #[must_use]
    pub fn current(&self) -> Option<&str> {
        self.detail.current.as_deref()
    }

    fn stale(path: &str, expected: Option<&FileDigest>, current: Option<&FileDigest>) -> Self {
        Self::new(
            GitErrorKind::Stale,
            format!("{path} changed since the listing; refresh and try again"),
        )
        .with_path(path)
        .with_hashes(expected, current)
    }
}

impl std::fmt::Display for GitError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.detail.message)
    }
}

impl std::error::Error for GitError {}

/// One bounded git invocation's raw result.
#[derive(Debug, Clone)]
pub struct GitOutput {
    /// The exit code, when the process completed.
    pub exit_code: Option<i32>,
    /// Captured stdout (capped at [`GIT_OUTPUT_LIMIT_BYTES`]).
    pub stdout: Vec<u8>,
    /// Captured stderr (capped at the same limit).
    pub stderr: Vec<u8>,
    /// True when stdout was truncated at the cap.
    pub stdout_truncated: bool,
    /// True when the process was killed at [`GIT_TIMEOUT`].
    pub timed_out: bool,
}

impl GitOutput {
    /// True when the invocation completed successfully.
    #[must_use]
    pub fn succeeded(&self) -> bool {
        !self.timed_out && self.exit_code == Some(0)
    }

    /// Stdout as lossy UTF-8, trimmed.
    #[must_use]
    pub fn stdout_text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).trim().to_string()
    }

    /// A bounded stderr tail for an error detail (never content, only git's own message).
    #[must_use]
    pub fn stderr_tail(&self) -> String {
        let text = String::from_utf8_lossy(&self.stderr);
        let trimmed = text.trim();
        let mut tail: String = trimmed.chars().rev().take(4_000).collect();
        tail = tail.chars().rev().collect();
        tail
    }
}

/// Whether a git work tree exists at `root` (a `.git` directory or a worktree gitlink file).
#[must_use]
pub fn is_repository(root: &Path) -> bool {
    root.join(".git").exists()
}

/// A validated repository-relative path.
///
/// The type is only constructible through [`RepoPath::parse`], which enforces the contract:
/// relative, no `..`, no VCS/`.codedon` segment, no reserved Windows name, no credential-shaped
/// name. The canonical form is forward-slash separated.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RepoPath(String);

impl RepoPath {
    /// Validate one path against the repository boundary rules.
    pub fn parse(raw: &str) -> Result<Self, GitError> {
        if raw.trim().is_empty() {
            return Err(GitError::new(
                GitErrorKind::InvalidRequest,
                "a repository-relative file path is required",
            ));
        }
        let relative = RootRelativePath::parse(raw).map_err(|error| {
            GitError::new(
                GitErrorKind::InvalidPath,
                format!("{raw:?} is not a repository-relative path: {error}"),
            )
            .with_path(raw)
        })?;
        if relative.is_root() {
            return Err(GitError::new(
                GitErrorKind::InvalidRequest,
                "a repository-relative file path is required",
            ));
        }
        confine::validate_relative(relative.as_str()).map_err(|error| match error {
            confine::ConfineError::ForbiddenDirectory { .. } => GitError::new(
                GitErrorKind::ProtectedPath,
                "VCS metadata and `.codedon` state are not git panel targets",
            )
            .with_path(relative.as_str()),
            other => GitError::new(GitErrorKind::InvalidPath, other.to_string())
                .with_path(relative.as_str()),
        })?;
        if let Some(hit) = crate::secret::classify_path(&relative, cfg!(windows)) {
            return Err(GitError::new(
                GitErrorKind::SecretPath,
                format!(
                    "this path looks like a credential store ({}) and is never shown here",
                    hit.rule
                ),
            )
            .with_path(relative.as_str()));
        }
        Ok(Self(relative.as_str().to_string()))
    }

    /// The canonical wire form (`src/main.rs`).
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for RepoPath {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// The normalised status letter for one change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GitFileStatus {
    /// Added.
    Added,
    /// Modified.
    Modified,
    /// Deleted.
    Deleted,
    /// Renamed.
    Renamed,
    /// Copied.
    Copied,
    /// Type changed (symlink ↔ regular file).
    TypeChanged,
    /// Unmerged (a conflict).
    Unmerged,
    /// Untracked.
    Untracked,
    /// Ignored.
    Ignored,
    /// A letter this build does not know (reported, never guessed).
    Unknown,
}

impl GitFileStatus {
    /// The stable wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Modified => "modified",
            Self::Deleted => "deleted",
            Self::Renamed => "renamed",
            Self::Copied => "copied",
            Self::TypeChanged => "type_changed",
            Self::Unmerged => "unmerged",
            Self::Untracked => "untracked",
            Self::Ignored => "ignored",
            Self::Unknown => "unknown",
        }
    }

    fn from_letter(letter: u8) -> Self {
        match letter {
            b'A' => Self::Added,
            b'M' => Self::Modified,
            b'D' => Self::Deleted,
            b'R' => Self::Renamed,
            b'C' => Self::Copied,
            b'T' => Self::TypeChanged,
            b'U' => Self::Unmerged,
            b'?' => Self::Untracked,
            b'!' => Self::Ignored,
            _ => Self::Unknown,
        }
    }
}

/// One status row. A file changed on both sides appears twice (index and work tree), because they
/// are two different decisions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitStatusRow {
    /// The current path.
    pub path: RepoPath,
    /// The old path for a rename/copy.
    pub old_path: Option<RepoPath>,
    /// The change kind.
    pub status: GitFileStatus,
    /// True when the row describes the index side, false for the work tree.
    pub staged: bool,
}

/// The counts the panel header shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GitStatusSummary {
    /// Changed tracked files (staged or unstaged; untracked/ignored excluded).
    pub changed: u32,
    /// Rows on the index side.
    pub staged: u32,
    /// Untracked files.
    pub untracked: u32,
}

/// `git status --porcelain=v2 --branch -z`, parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitStatus {
    /// The current branch, or `None` on a detached HEAD.
    pub branch: Option<String>,
    /// The upstream ref, when one is configured.
    pub upstream: Option<String>,
    /// Commits ahead of the upstream.
    pub ahead: u32,
    /// Commits behind the upstream.
    pub behind: u32,
    /// True when there is nothing to commit (ignored rows do not count).
    pub clean: bool,
    /// The rows, in git's order.
    pub files: Vec<GitStatusRow>,
    /// The counts.
    pub summary: GitStatusSummary,
    /// SHA-256 of the raw porcelain bytes (the stale guard for a checkout).
    pub state_sha256: FileDigest,
    /// SHA-256 of the staged unified patch (the stale guard for a commit); `None` when nothing is
    /// staged.
    pub staged_sha256: Option<FileDigest>,
}

/// One hunk line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HunkLineKind {
    /// Unchanged context.
    Context,
    /// Added in the new side.
    Added,
    /// Removed from the old side.
    Removed,
}

impl HunkLineKind {
    /// The wire string (`context`/`added`/`removed`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Context => "context",
            Self::Added => "added",
            Self::Removed => "removed",
        }
    }

    fn prefix(self) -> char {
        match self {
            Self::Context => ' ',
            Self::Added => '+',
            Self::Removed => '-',
        }
    }
}

/// One parsed hunk line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HunkLine {
    /// The line role.
    pub kind: HunkLineKind,
    /// The text without its terminator.
    pub text: String,
    /// True when git reported `\ No newline at end of file` after this line.
    pub no_newline: bool,
}

/// One parsed hunk, with the reference engine's stable id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewHunk {
    /// SHA-1 over `path\0header\0index\0side`.
    pub id: String,
    /// The raw `@@ … @@` header line.
    pub header: String,
    /// First old-side line (1-based).
    pub old_start: u32,
    /// Old-side line count.
    pub old_lines: u32,
    /// First new-side line (1-based).
    pub new_start: u32,
    /// New-side line count.
    pub new_lines: u32,
    /// The hunk's lines.
    pub lines: Vec<HunkLine>,
}

/// One changed file's parse of one diff side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewFile {
    /// The current path.
    pub path: RepoPath,
    /// The old path for a rename/copy.
    pub old_path: Option<RepoPath>,
    /// The change kind.
    pub status: GitFileStatus,
    /// True for the index side.
    pub staged: bool,
    /// Added line count.
    pub added: u32,
    /// Removed line count.
    pub removed: u32,
    /// True when the patch is binary (no hunks).
    pub binary: bool,
    /// True when the patch was cut at [`PATCH_MAX_BYTES`].
    pub truncated: bool,
    /// The patch preamble (the `diff --git`/rename/index/---/+++ lines before the first hunk).
    /// A single hunk is re-applied by replaying this header verbatim, so renames and new files
    /// keep git's own metadata.
    pub header: String,
    /// SHA-256 of the returned patch (the stale guard for a hunk decision).
    pub base_sha256: FileDigest,
    /// The parsed hunks.
    pub hunks: Vec<ReviewHunk>,
}

/// The hunk listing plus its caps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHunks {
    /// The current branch.
    pub branch: Option<String>,
    /// The kept files (staged and unstaged, sorted by path then side).
    pub files: Vec<ReviewFile>,
    /// The number of hunks in the kept rows.
    pub total_hunks: usize,
    /// The number of rows before the cap.
    pub files_total: usize,
    /// True when the file cap cut the listing.
    pub files_truncated: bool,
    /// True when the hunk cap cut the listing.
    pub hunks_truncated: bool,
}

/// The unified diff for one added path/range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitDiff {
    /// The path.
    pub path: RepoPath,
    /// True for the index side.
    pub staged: bool,
    /// The unified patch (capped at [`PATCH_MAX_BYTES`]).
    pub patch: String,
    /// True when the patch is binary.
    pub binary: bool,
    /// True when the patch was cut at the cap.
    pub truncated: bool,
    /// The returned patch byte count.
    pub bytes: usize,
    /// SHA-256 of the returned patch.
    pub base_sha256: FileDigest,
    /// The parsed hunks.
    pub hunks: Vec<ReviewHunk>,
}

/// One commit row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitLogEntry {
    /// Full object id.
    pub sha: String,
    /// Abbreviated object id.
    pub short: String,
    /// Author name.
    pub author: String,
    /// Author date (RFC 3339).
    pub date: String,
    /// Subject line.
    pub subject: String,
}

/// One local branch row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitBranch {
    /// Branch name.
    pub name: String,
    /// Commits ahead of the upstream.
    pub ahead: u32,
    /// Commits behind the upstream.
    pub behind: u32,
    /// True for the checked-out branch.
    pub current: bool,
}

/// The branch listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitBranches {
    /// The checked-out branch (`None` on a detached HEAD).
    pub current: Option<String>,
    /// The local branches.
    pub locals: Vec<GitBranch>,
}

/// One hunk's selected line indices (0-based into the hunk's `lines`).
///
/// A line selection names a hunk by the content-derived id the listing reported, so a stale id is
/// a conflict and the indices are always read against the patch the client saw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineSelection {
    /// The listing's hunk id.
    pub hunk_id: String,
    /// The selected line indices, in any order (duplicates are refused).
    pub lines: Vec<u32>,
}

/// The outcome of one line-level decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineDecisionOutcome {
    /// True when `git apply` ran.
    pub applied: bool,
    /// True when the line's side is the index side.
    pub staged: bool,
    /// Which side changed.
    pub target: DecisionTarget,
    /// The number of changed lines the patch applied.
    pub lines: u32,
}

/// How a file's bytes are encoded, as the inspector's Info tab reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileEncoding {
    /// UTF-8 (the common case, including pure ASCII).
    Utf8,
    /// UTF-16 little endian (a byte-order mark was found).
    Utf16Le,
    /// UTF-16 big endian (a byte-order mark was found).
    Utf16Be,
    /// Binary content (a NUL byte, or git's own binary verdict).
    Binary,
    /// Bytes that are neither valid UTF-8 nor a recognised BOM.
    Unknown,
    /// The file does not exist in the work tree (deleted).
    Absent,
}

impl FileEncoding {
    /// The wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Utf8 => "utf-8",
            Self::Utf16Le => "utf-16le",
            Self::Utf16Be => "utf-16be",
            Self::Binary => "binary",
            Self::Unknown => "unknown",
            Self::Absent => "absent",
        }
    }
}

/// One diff side's contribution to a file's Info tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileSideInfo {
    /// True when the file is changed on this side.
    pub changed: bool,
    /// The change kind on this side.
    pub status: GitFileStatus,
    /// Added line count on this side.
    pub added: u32,
    /// Removed line count on this side.
    pub removed: u32,
}

/// Everything the SCM inspector's Info tab shows, computed from the repository itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitFileInfo {
    /// The current path.
    pub path: RepoPath,
    /// The combined change kind (the work-tree side wins when both changed).
    pub status: GitFileStatus,
    /// The work-tree size in bytes (0 when the file is absent).
    pub size: u64,
    /// True when either side makes this a binary patch.
    pub binary: bool,
    /// The sniffed encoding.
    pub encoding: FileEncoding,
    /// The index side's counts.
    pub staged: FileSideInfo,
    /// The work-tree side's counts.
    pub unstaged: FileSideInfo,
}

/// The three hunk decisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HunkDecision {
    /// Stage the hunk into the index.
    Stage,
    /// Unstage the hunk from the index back to the work tree.
    Unstage,
    /// Revert the hunk in the work tree (the only destructive verb).
    Discard,
}

impl HunkDecision {
    /// Parse the wire word.
    pub fn parse(text: &str) -> Result<Self, GitError> {
        match text {
            "stage" => Ok(Self::Stage),
            "unstage" => Ok(Self::Unstage),
            "discard" => Ok(Self::Discard),
            other => Err(GitError::new(
                GitErrorKind::InvalidDecision,
                format!("decision must be \"stage\", \"unstage\" or \"discard\", not {other:?}"),
            )),
        }
    }

    /// The wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Stage => "stage",
            Self::Unstage => "unstage",
            Self::Discard => "discard",
        }
    }

    /// The `git.changed` event's operation label.
    #[must_use]
    pub const fn event_operation(self) -> &'static str {
        match self {
            Self::Stage => "hunk_stage",
            Self::Unstage => "hunk_unstage",
            Self::Discard => "hunk_discard",
        }
    }
}

/// Which side a hunk decision changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecisionTarget {
    /// The index.
    Index,
    /// The work tree.
    Worktree,
}

impl DecisionTarget {
    /// The wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Index => "index",
            Self::Worktree => "worktree",
        }
    }
}

/// The outcome of one hunk decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HunkDecisionOutcome {
    /// True when git apply ran.
    pub applied: bool,
    /// True when staging an already-staged hunk was an idempotent no-op.
    pub already_staged: bool,
    /// True when the hunk's side is the index side.
    pub staged: bool,
    /// Which side changed.
    pub target: DecisionTarget,
    /// The hunk as it was listed.
    pub hunk: ReviewHunk,
}

/// The outcome of a commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitOutcome {
    /// The new HEAD object id.
    pub commit: String,
    /// The first line of the message.
    pub summary: String,
    /// Files changed by the commit.
    pub files_changed: u32,
    /// True when this amended the previous commit.
    pub amended: bool,
}

/// The outcome of a checkout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckoutOutcome {
    /// The branch after the checkout (`None` on a detached HEAD).
    pub branch: Option<String>,
    /// True when the branch was created.
    pub created: bool,
}

/// A git work tree at one workspace root.
///
/// Cheap to construct; every method shells out. All methods are blocking and the engine calls them
/// from `spawn_blocking`.
#[derive(Debug, Clone)]
pub struct GitRepo {
    root: PathBuf,
}

impl GitRepo {
    /// Open a workspace root as a git work tree.
    pub fn open(root: &Path) -> Result<Self, GitError> {
        if !is_repository(root) {
            return Err(GitError::new(
                GitErrorKind::NotRepository,
                "this workspace is not a git repository",
            ));
        }
        Ok(Self {
            root: root.to_path_buf(),
        })
    }

    /// The repository root.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// `git status` plus the two stale-guard digests.
    pub fn status(&self) -> Result<GitStatus, GitError> {
        let output = self.run(&[
            "status".to_string(),
            "--porcelain=v2".to_string(),
            "--branch".to_string(),
            "-z".to_string(),
            "-uall".to_string(),
        ])?;
        fail_on(&output, "status")?;
        let mut status = parse_status(&output.stdout);
        status.state_sha256 = digest_bytes(&output.stdout);
        let staged = self.run(&[
            "--no-pager".to_string(),
            "diff".to_string(),
            "--cached".to_string(),
            "--no-color".to_string(),
            "--no-ext-diff".to_string(),
            "--no-textconv".to_string(),
            format!("-U{DIFF_CONTEXT_DEFAULT}"),
        ])?;
        fail_on(&staged, "diff")?;
        let mut staged_bytes = staged.stdout;
        cap_text_bytes(&mut staged_bytes);
        status.staged_sha256 = if staged_bytes.is_empty() {
            None
        } else {
            let text = String::from_utf8_lossy(&staged_bytes).to_string();
            Some(digest_bytes(text.as_bytes()))
        };
        Ok(status)
    }

    /// One file's unified patch on one side.
    pub fn diff(
        &self,
        path: &RepoPath,
        staged: bool,
        context: Option<u32>,
    ) -> Result<GitDiff, GitError> {
        self.ensure_exists(path)?;
        let context = context
            .unwrap_or(DIFF_CONTEXT_DEFAULT)
            .min(DIFF_CONTEXT_MAX);
        let mut args: Vec<String> = vec![
            "--no-pager".to_string(),
            "diff".to_string(),
            "--no-color".to_string(),
            "--no-ext-diff".to_string(),
            "--no-textconv".to_string(),
            format!("-U{context}"),
        ];
        if staged {
            args.push("--cached".to_string());
        }
        args.push("--".to_string());
        args.push(path.as_str().to_string());
        let output = self.run(&args)?;
        fail_on(&output, "diff")?;
        let mut raw = output.stdout;
        let capped = cap_text_bytes(&mut raw);
        let patch = String::from_utf8_lossy(&raw).to_string();
        let parsed = parse_patch(&patch, path.as_str(), staged);
        Ok(GitDiff {
            path: path.clone(),
            staged,
            binary: parsed.binary,
            truncated: capped || output.stdout_truncated,
            bytes: patch.len(),
            base_sha256: digest_bytes(patch.as_bytes()),
            hunks: parsed.hunks,
            patch,
        })
    }

    /// The last `limit` commits (newest first). An empty repository lists no commits.
    pub fn log(&self, limit: u32) -> Result<Vec<GitLogEntry>, GitError> {
        let limit = limit.clamp(1, LOG_LIMIT_MAX);
        let output = self.run(&[
            "log".to_string(),
            "-n".to_string(),
            limit.to_string(),
            "--format=%H%x1f%h%x1f%an%x1f%aI%x1f%s%x1e".to_string(),
        ])?;
        if !output.succeeded() {
            let stderr = output.stderr_tail();
            if stderr.contains("does not have any commits yet")
                || stderr.contains("unknown revision")
                || stderr.contains("your current branch")
            {
                return Ok(Vec::new());
            }
            return Err(failed("log", &output));
        }
        let text = String::from_utf8_lossy(&output.stdout).to_string();
        let mut commits = Vec::new();
        for record in text.split('\u{1e}') {
            let record = record.trim_matches(['\r', '\n']);
            if record.is_empty() {
                continue;
            }
            let parts: Vec<&str> = record.split('\u{1f}').collect();
            if parts.len() < 5 {
                continue;
            }
            commits.push(GitLogEntry {
                sha: parts[0].to_string(),
                short: parts[1].to_string(),
                author: parts[2].to_string(),
                date: parts[3].to_string(),
                subject: parts[4].to_string(),
            });
            if commits.len() >= limit as usize {
                break;
            }
        }
        Ok(commits)
    }

    /// The local branches.
    pub fn branches(&self) -> Result<GitBranches, GitError> {
        let current = self.current_branch()?;
        let output = self.run(&[
            "for-each-ref".to_string(),
            "--format=%(refname:short)%09%(upstream:track)".to_string(),
            "refs/heads".to_string(),
        ])?;
        fail_on(&output, "for-each-ref")?;
        let text = String::from_utf8_lossy(&output.stdout).to_string();
        let mut locals = Vec::new();
        for line in text.lines() {
            let (name, track) = line.split_once('\t').unwrap_or((line, ""));
            let name = name.trim();
            if name.is_empty() {
                continue;
            }
            let (mut ahead, mut behind) = (0_u32, 0_u32);
            for part in track.trim().trim_matches(['[', ']']).split(',') {
                let part = part.trim();
                if let Some(value) = part.strip_prefix("ahead ") {
                    ahead = value.trim().parse().unwrap_or(0);
                } else if let Some(value) = part.strip_prefix("behind ") {
                    behind = value.trim().parse().unwrap_or(0);
                }
            }
            locals.push(GitBranch {
                name: name.to_string(),
                ahead,
                behind,
                current: current.as_deref() == Some(name),
            });
        }
        locals.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(GitBranches { current, locals })
    }

    /// Parse both diff sides into a bounded hunk listing.
    pub fn hunks(&self) -> Result<GitHunks, GitError> {
        let status = self.status()?;
        let files_total_source = self.diff_metadata()?;
        let files_total = files_total_source.len();
        let mut rows: Vec<ReviewFile> = Vec::new();
        for staged in [false, true] {
            let metas = self.diff_metadata_side(staged)?;
            let patches = self.diff_patches(staged, &metas)?;
            for (meta, patch) in metas.into_iter().zip(patches) {
                rows.push(self.review_row(meta, patch, staged));
            }
        }
        rows.sort_by(|left, right| {
            left.path
                .cmp(&right.path)
                .then_with(|| left.staged.cmp(&right.staged))
        });
        let (files, total_hunks, files_truncated, hunks_truncated) = cap_rows(rows);
        Ok(GitHunks {
            branch: status.branch,
            files,
            total_hunks,
            files_total,
            files_truncated,
            hunks_truncated,
        })
    }

    /// Stage, unstage or discard exactly one hunk.
    ///
    /// `base_sha256` is the listing's digest for the row; when supplied and different, nothing is
    /// written. The hunk id itself is also content-derived, so a stale id is a conflict.
    pub fn decide_hunk(
        &self,
        path: &RepoPath,
        hunk_id: &str,
        decision: HunkDecision,
        base_sha256: Option<&FileDigest>,
    ) -> Result<HunkDecisionOutcome, GitError> {
        let rows = self.review_rows_for(Some(path.as_str()))?;
        if rows.iter().any(|row| row.binary) {
            return Err(GitError::new(
                GitErrorKind::BinaryFile,
                "a binary patch cannot be staged hunk by hunk",
            )
            .with_path(path.as_str()));
        }
        if rows.iter().any(|row| row.truncated) {
            return Err(GitError::new(
                GitErrorKind::PatchTooLarge,
                format!(
                    "this file's patch was cut at {PATCH_MAX_BYTES} bytes; decide on it with git directly"
                ),
            )
            .with_path(path.as_str()));
        }
        let matched = rows.iter().find_map(|row| {
            row.hunks
                .iter()
                .find(|hunk| hunk.id == hunk_id)
                .map(|hunk| (row, hunk))
        });
        let Some((row, hunk)) = matched else {
            if let Some(expected) = base_sha256 {
                // The listing is stale even if the hunk id cannot be located: compare the client's
                // digest with every side so the refusal is a typed stale, not an invented conflict.
                let stale = rows
                    .iter()
                    .all(|candidate| &candidate.base_sha256 != expected);
                if stale {
                    let current = rows.first().map(|candidate| candidate.base_sha256.clone());
                    return Err(GitError::stale(
                        path.as_str(),
                        Some(expected),
                        current.as_ref(),
                    ));
                }
            }
            return Err(GitError::new(
                GitErrorKind::HunkConflict,
                "the file changed since these hunks were listed; refresh and decide again",
            )
            .with_path(path.as_str())
            .with_hunk(hunk_id));
        };
        if let Some(expected) = base_sha256
            && &row.base_sha256 != expected
        {
            return Err(GitError::stale(
                path.as_str(),
                Some(expected),
                Some(&row.base_sha256),
            ));
        }
        if decision == HunkDecision::Stage && row.staged {
            return Ok(HunkDecisionOutcome {
                applied: false,
                already_staged: true,
                staged: true,
                target: DecisionTarget::Index,
                hunk: hunk.clone(),
            });
        }
        if decision == HunkDecision::Unstage && !row.staged {
            return Err(GitError::new(
                GitErrorKind::InvalidHunkDecision,
                "only a staged hunk can be unstaged; refresh the hunk list",
            )
            .with_path(path.as_str())
            .with_hunk(hunk_id));
        }
        if decision == HunkDecision::Discard && row.staged {
            return Err(GitError::new(
                GitErrorKind::InvalidHunkDecision,
                "a staged hunk cannot be discarded; unstage it first",
            )
            .with_path(path.as_str())
            .with_hunk(hunk_id));
        }
        let patch = build_hunk_patch(row, hunk)?;
        let temp = TempPatch::write(&patch)?;
        let mut args: Vec<String> = vec!["apply".to_string(), "--whitespace=nowarn".to_string()];
        match decision {
            HunkDecision::Stage => args.push("--cached".to_string()),
            HunkDecision::Unstage => {
                args.push("-R".to_string());
                args.push("--cached".to_string());
            }
            HunkDecision::Discard => args.push("-R".to_string()),
        }
        args.push(temp.path().to_string_lossy().to_string());
        let output = self.run(&args)?;
        drop(temp);
        if !output.succeeded() {
            return Err(GitError::new(
                GitErrorKind::HunkConflict,
                "git apply refused this hunk: the file changed since the list",
            )
            .with_path(path.as_str())
            .with_hunk(hunk_id)
            .with_git(output.exit_code, output.stderr_tail()));
        }
        Ok(HunkDecisionOutcome {
            applied: true,
            already_staged: false,
            staged: row.staged,
            target: if decision == HunkDecision::Discard {
                DecisionTarget::Worktree
            } else {
                DecisionTarget::Index
            },
            hunk: hunk.clone(),
        })
    }

    /// Stage, unstage or discard a **subset of changed lines** across one or more hunks.
    ///
    /// `staged` names the side the listing came from, exactly like [`Self::decide_hunk`]: the
    /// work-tree side for `stage`/`discard`, the index side for `unstage`. The patch is built from
    /// that listing's own hunks, with every *unselected* change converted into what the target side
    /// already holds, so surrounding unselected changes survive untouched (the `git add -p`
    /// transform). Application is argv-only `git apply`:
    ///
    /// | decision | patch | argv |
    /// | --- | --- | --- |
    /// | stage | work tree → index | `git apply --cached` |
    /// | unstage | index → HEAD, reversed | `git apply -R --cached` |
    /// | discard | index → work tree, reversed | `git apply -R` |
    ///
    /// A `base_sha256` mismatch is [`GitError::stale`] and writes nothing; a binary patch, a cut
    /// patch, an unknown hunk id, a context line or an out-of-range index is a typed refusal.
    pub fn decide_lines(
        &self,
        path: &RepoPath,
        staged: bool,
        decision: HunkDecision,
        selection: &[LineSelection],
        base_sha256: Option<&FileDigest>,
    ) -> Result<LineDecisionOutcome, GitError> {
        let by_hunk = normalize_line_selection(selection)?;
        match decision {
            HunkDecision::Stage if staged => {
                return Err(GitError::new(
                    GitErrorKind::InvalidHunkDecision,
                    "only a work-tree line can be staged; refresh the hunk list",
                )
                .with_path(path.as_str()));
            }
            HunkDecision::Unstage if !staged => {
                return Err(GitError::new(
                    GitErrorKind::InvalidHunkDecision,
                    "only a staged line can be unstaged; refresh the hunk list",
                )
                .with_path(path.as_str()));
            }
            HunkDecision::Discard if staged => {
                return Err(GitError::new(
                    GitErrorKind::InvalidHunkDecision,
                    "a staged line cannot be discarded; unstage it first",
                )
                .with_path(path.as_str()));
            }
            _ => {}
        }
        let rows = self.review_rows_for(Some(path.as_str()))?;
        if rows.iter().any(|row| row.binary) {
            return Err(GitError::new(
                GitErrorKind::BinaryFile,
                "a binary patch cannot be decided line by line",
            )
            .with_path(path.as_str()));
        }
        if rows.iter().any(|row| row.truncated) {
            return Err(GitError::new(
                GitErrorKind::PatchTooLarge,
                format!(
                    "this file's patch was cut at {PATCH_MAX_BYTES} bytes; decide on it with git directly"
                ),
            )
            .with_path(path.as_str()));
        }
        let Some(row) = rows.iter().find(|row| row.staged == staged) else {
            if let Some(expected) = base_sha256 {
                let stale = rows
                    .iter()
                    .all(|candidate| &candidate.base_sha256 != expected);
                if stale {
                    let current = rows.first().map(|candidate| candidate.base_sha256.clone());
                    return Err(GitError::stale(
                        path.as_str(),
                        Some(expected),
                        current.as_ref(),
                    ));
                }
            }
            return Err(GitError::new(
                GitErrorKind::InvalidHunkDecision,
                if staged {
                    "this file has no staged side to unstage; refresh the hunk list"
                } else {
                    "this file has no work-tree side to decide; refresh the hunk list"
                },
            )
            .with_path(path.as_str()));
        };
        if let Some(expected) = base_sha256
            && &row.base_sha256 != expected
        {
            return Err(GitError::stale(
                path.as_str(),
                Some(expected),
                Some(&row.base_sha256),
            ));
        }
        // Resolve every selected hunk id against *this* side's content-derived ids.
        let mut resolved: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        let mut selected_lines = 0_u32;
        for (hunk_id, indices) in &by_hunk {
            let Some(index) = row.hunks.iter().position(|hunk| &hunk.id == hunk_id) else {
                return Err(GitError::new(
                    GitErrorKind::HunkConflict,
                    "the file changed since these lines were listed; refresh and decide again",
                )
                .with_path(path.as_str())
                .with_hunk(hunk_id));
            };
            for candidate in indices {
                let line = row.hunks[index].lines.get(*candidate).ok_or_else(|| {
                    GitError::new(
                        GitErrorKind::InvalidHunkDecision,
                        "a selected line is outside the hunk; refresh the hunk list",
                    )
                    .with_path(path.as_str())
                    .with_hunk(hunk_id)
                })?;
                if line.kind == HunkLineKind::Context {
                    return Err(GitError::new(
                        GitErrorKind::InvalidHunkDecision,
                        "only added or removed lines can be selected; context lines are unchanged",
                    )
                    .with_path(path.as_str())
                    .with_hunk(hunk_id));
                }
            }
            selected_lines =
                selected_lines.saturating_add(u32::try_from(indices.len()).unwrap_or(u32::MAX));
            resolved.insert(index, indices.clone());
        }
        let forward = decision == HunkDecision::Stage;
        let Some(patch) = build_line_patch(row, forward, &resolved, path)? else {
            return Ok(LineDecisionOutcome {
                applied: false,
                staged: row.staged,
                target: target_for(decision),
                lines: 0,
            });
        };
        let temp = TempPatch::write(&patch)?;
        let mut args: Vec<String> = vec!["apply".to_string(), "--whitespace=nowarn".to_string()];
        match decision {
            HunkDecision::Stage => args.push("--cached".to_string()),
            HunkDecision::Unstage => {
                args.push("-R".to_string());
                args.push("--cached".to_string());
            }
            HunkDecision::Discard => args.push("-R".to_string()),
        }
        args.push(temp.path().to_string_lossy().to_string());
        let output = self.run(&args)?;
        drop(temp);
        if !output.succeeded() {
            return Err(GitError::new(
                GitErrorKind::HunkConflict,
                "git apply refused the selected lines: the file changed since the list",
            )
            .with_path(path.as_str())
            .with_git(output.exit_code, output.stderr_tail()));
        }
        Ok(LineDecisionOutcome {
            applied: true,
            staged: row.staged,
            target: target_for(decision),
            lines: selected_lines,
        })
    }

    /// The Info tab's repository facts for one changed file (both sides, size, encoding).
    ///
    /// The size/encoding come from the work-tree file itself; a file that is deleted there is
    /// [`FileEncoding::Absent`] with size 0. `binary` is git's own patch verdict or a NUL sniff.
    pub fn file_info(&self, path: &RepoPath) -> Result<GitFileInfo, GitError> {
        let rows = self.review_rows_for(Some(path.as_str()))?;
        if rows.is_empty() {
            return Err(GitError::new(
                GitErrorKind::PathNotFound,
                "this path has no change on either side; only a changed file has an inspector",
            )
            .with_path(path.as_str()));
        }
        let unstaged_row = rows.iter().find(|row| !row.staged);
        let staged_row = rows.iter().find(|row| row.staged);
        let git_binary = rows.iter().any(|row| row.binary);
        let side = |row: Option<&ReviewFile>| FileSideInfo {
            changed: row.is_some(),
            status: row.map_or(GitFileStatus::Unknown, |row| row.status),
            added: row.map_or(0, |row| row.added),
            removed: row.map_or(0, |row| row.removed),
        };
        let status = unstaged_row
            .map(|row| row.status)
            .or_else(|| staged_row.map(|row| row.status))
            .unwrap_or(GitFileStatus::Unknown);
        let native = self.root.join(path.as_str());
        let (size, encoding) = sniff_file(&native, git_binary);
        Ok(GitFileInfo {
            path: path.clone(),
            status,
            size,
            binary: git_binary || encoding == FileEncoding::Binary,
            encoding,
            staged: side(staged_row),
            unstaged: side(unstaged_row),
        })
    }

    /// Read one work-tree file as UTF-8 text for the outline route (binary/non-UTF-8 is refused).
    pub fn read_text(&self, path: &RepoPath) -> Result<String, GitError> {
        let native = self.root.join(path.as_str());
        let metadata = std::fs::metadata(&native).map_err(|_| {
            GitError::new(
                GitErrorKind::PathNotFound,
                "no such file in the work tree; the outline reads the working copy",
            )
            .with_path(path.as_str())
        })?;
        if metadata.len() > OUTLINE_MAX_BYTES {
            return Err(GitError::new(
                GitErrorKind::PatchTooLarge,
                format!("the file is larger than the {OUTLINE_MAX_BYTES} byte outline cap"),
            )
            .with_path(path.as_str()));
        }
        let bytes = std::fs::read(&native).map_err(|_| {
            GitError::new(
                GitErrorKind::PathNotFound,
                "no such file in the work tree; the outline reads the working copy",
            )
            .with_path(path.as_str())
        })?;
        if bytes.contains(&0) {
            return Err(GitError::new(
                GitErrorKind::BinaryFile,
                "a binary file has no document symbols",
            )
            .with_path(path.as_str()));
        }
        String::from_utf8(bytes).map_err(|_| {
            GitError::new(
                GitErrorKind::BinaryFile,
                "the file is not valid UTF-8 text, so it has no document symbols",
            )
            .with_path(path.as_str())
        })
    }

    /// `git add -- <paths>`.
    pub fn stage(&self, paths: &[RepoPath]) -> Result<Vec<RepoPath>, GitError> {
        let unique = unique_paths(paths)?;
        let mut args: Vec<String> = vec!["add".to_string(), "--".to_string()];
        args.extend(unique.iter().map(|path| path.as_str().to_string()));
        let output = self.run(&args)?;
        fail_on(&output, "add")?;
        Ok(unique)
    }

    /// `git restore --staged -- <paths>`.
    pub fn unstage(&self, paths: &[RepoPath]) -> Result<Vec<RepoPath>, GitError> {
        let unique = unique_paths(paths)?;
        let mut args: Vec<String> = vec![
            "restore".to_string(),
            "--staged".to_string(),
            "--".to_string(),
        ];
        args.extend(unique.iter().map(|path| path.as_str().to_string()));
        let output = self.run(&args)?;
        fail_on(&output, "restore")?;
        Ok(unique)
    }

    /// Verify one path's current patch digest against a listing digest.
    ///
    /// `staged` selects the side: the work-tree patch for stage, the index patch for unstage.
    pub fn verify_base(
        &self,
        path: &RepoPath,
        staged: bool,
        expected: Option<&FileDigest>,
    ) -> Result<(), GitError> {
        let Some(expected) = expected else {
            return Ok(());
        };
        let current = self.side_patch_digest(path, staged)?;
        if &current != expected {
            return Err(GitError::stale(
                path.as_str(),
                Some(expected),
                Some(&current),
            ));
        }
        Ok(())
    }

    /// Commit the index (optionally staging `paths` first).
    pub fn commit(
        &self,
        message: &str,
        amend: bool,
        paths: &[RepoPath],
        base_sha256: Option<&FileDigest>,
    ) -> Result<CommitOutcome, GitError> {
        let message = message.trim();
        if message.is_empty() {
            return Err(GitError::new(
                GitErrorKind::EmptyMessage,
                "a non-empty commit message is required",
            ));
        }
        if message.chars().count() > COMMIT_MESSAGE_MAX_CHARS {
            return Err(GitError::new(
                GitErrorKind::MessageTooLong,
                format!("the commit message exceeds {COMMIT_MESSAGE_MAX_CHARS} characters"),
            ));
        }
        if !paths.is_empty() {
            self.stage(paths)?;
        }
        if let Some(expected) = base_sha256 {
            let current = self.staged_patch_digest()?;
            if current.as_ref() != Some(expected) {
                return Err(GitError::stale("(index)", Some(expected), current.as_ref()));
            }
        }
        if !amend {
            let output = self.run(&[
                "diff".to_string(),
                "--cached".to_string(),
                "--name-only".to_string(),
                "-z".to_string(),
            ])?;
            fail_on(&output, "diff")?;
            let has_staged = output
                .stdout
                .iter()
                .any(|byte| !matches!(byte, b'\0' | b'\r' | b'\n'));
            if !has_staged {
                return Err(GitError::new(
                    GitErrorKind::NothingToCommit,
                    "there are no staged changes to commit",
                ));
            }
        }
        let mut args: Vec<String> = vec![
            "-c".to_string(),
            "commit.gpgsign=false".to_string(),
            "commit".to_string(),
            "-m".to_string(),
            message.to_string(),
        ];
        if amend {
            args.push("--amend".to_string());
        }
        let output = self.run(&args)?;
        fail_on(&output, "commit")?;
        let sha_output = self.run(&["rev-parse".to_string(), "HEAD".to_string()])?;
        fail_on(&sha_output, "rev-parse")?;
        let commit = sha_output.stdout_text();
        let files = self.run(&[
            "show".to_string(),
            "--pretty=format:".to_string(),
            "--name-only".to_string(),
            "HEAD".to_string(),
        ])?;
        fail_on(&files, "show")?;
        let files_changed = u32::try_from(
            String::from_utf8_lossy(&files.stdout)
                .lines()
                .filter(|line| !line.trim().is_empty())
                .count(),
        )
        .unwrap_or(u32::MAX);
        let summary = message.lines().next().unwrap_or(message).to_string();
        Ok(CommitOutcome {
            commit,
            summary,
            files_changed,
            amended: amend,
        })
    }

    /// Switch to (or create) one validated local branch.
    pub fn checkout(
        &self,
        branch: &str,
        create: bool,
        base_sha256: Option<&FileDigest>,
    ) -> Result<CheckoutOutcome, GitError> {
        if !valid_branch_name(branch) {
            return Err(GitError::new(
                GitErrorKind::InvalidBranch,
                "branch names may only use [A-Za-z0-9._/-], must start with a letter or digit and may not contain '..'",
            ));
        }
        if let Some(expected) = base_sha256 {
            let output = self.run(&[
                "status".to_string(),
                "--porcelain=v2".to_string(),
                "--branch".to_string(),
                "-z".to_string(),
                "-uall".to_string(),
            ])?;
            fail_on(&output, "status")?;
            let current = digest_bytes(&output.stdout);
            if &current != expected {
                return Err(GitError::stale(
                    "(worktree)",
                    Some(expected),
                    Some(&current),
                ));
            }
        }
        let mut args: Vec<String> = vec!["checkout".to_string()];
        if create {
            args.push("-b".to_string());
        }
        args.push(branch.to_string());
        let output = self.run(&args)?;
        if !output.succeeded() {
            if output.timed_out {
                return Err(GitError::new(
                    GitErrorKind::Timeout,
                    "git checkout did not finish in time",
                ));
            }
            return Err(GitError::new(
                GitErrorKind::CheckoutFailed,
                if output.stderr.is_empty() {
                    format!("git checkout failed (exit {:?})", output.exit_code)
                } else {
                    output.stderr_tail()
                },
            )
            .with_git(output.exit_code, output.stderr_tail()));
        }
        Ok(CheckoutOutcome {
            branch: self.current_branch()?,
            created: create,
        })
    }

    // ── internals ────────────────────────────────────────────────────────────────────────

    fn run(&self, args: &[String]) -> Result<GitOutput, GitError> {
        let mut command = Command::new("git");
        command
            .arg("-C")
            .arg(&self.root)
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_PAGER", "cat")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        run_limited(command, GIT_TIMEOUT)
    }

    fn current_branch(&self) -> Result<Option<String>, GitError> {
        let output = self.run(&[
            "rev-parse".to_string(),
            "--abbrev-ref".to_string(),
            "HEAD".to_string(),
        ])?;
        if !output.succeeded() {
            return Ok(None);
        }
        let value = output.stdout_text();
        if value.is_empty() || value == "HEAD" {
            Ok(None)
        } else {
            Ok(Some(value))
        }
    }

    fn ensure_exists(&self, path: &RepoPath) -> Result<(), GitError> {
        let native = self.root.join(path.as_str());
        if native.exists() {
            return Ok(());
        }
        let output = self.run(&[
            "ls-files".to_string(),
            "--error-unmatch".to_string(),
            "--".to_string(),
            path.as_str().to_string(),
        ])?;
        if output.succeeded() {
            Ok(())
        } else {
            Err(GitError::new(
                GitErrorKind::PathNotFound,
                "no such file in this repository",
            )
            .with_path(path.as_str()))
        }
    }

    fn side_patch_digest(&self, path: &RepoPath, staged: bool) -> Result<FileDigest, GitError> {
        let mut args: Vec<String> = vec![
            "--no-pager".to_string(),
            "diff".to_string(),
            "--no-color".to_string(),
            "--no-ext-diff".to_string(),
            "--no-textconv".to_string(),
            format!("-U{DIFF_CONTEXT_DEFAULT}"),
        ];
        if staged {
            args.push("--cached".to_string());
        }
        args.push("--".to_string());
        args.push(path.as_str().to_string());
        let output = self.run(&args)?;
        fail_on(&output, "diff")?;
        let mut raw = output.stdout;
        cap_text_bytes(&mut raw);
        let text = String::from_utf8_lossy(&raw).to_string();
        Ok(digest_bytes(text.as_bytes()))
    }

    fn staged_patch_digest(&self) -> Result<Option<FileDigest>, GitError> {
        let output = self.run(&[
            "--no-pager".to_string(),
            "diff".to_string(),
            "--cached".to_string(),
            "--no-color".to_string(),
            "--no-ext-diff".to_string(),
            "--no-textconv".to_string(),
            format!("-U{DIFF_CONTEXT_DEFAULT}"),
        ])?;
        fail_on(&output, "diff")?;
        let mut raw = output.stdout;
        cap_text_bytes(&mut raw);
        if raw.is_empty() {
            Ok(None)
        } else {
            let text = String::from_utf8_lossy(&raw).to_string();
            Ok(Some(digest_bytes(text.as_bytes())))
        }
    }

    fn diff_metadata(&self) -> Result<Vec<DiffMeta>, GitError> {
        let mut rows = self.diff_metadata_side(false)?;
        rows.extend(self.diff_metadata_side(true)?);
        Ok(rows)
    }

    fn diff_metadata_side(&self, staged: bool) -> Result<Vec<DiffMeta>, GitError> {
        let mut args: Vec<String> = vec![
            "--no-pager".to_string(),
            "diff".to_string(),
            "--name-status".to_string(),
            "-z".to_string(),
            "-M".to_string(),
        ];
        if staged {
            args.push("--cached".to_string());
        }
        let output = self.run(&args)?;
        fail_on(&output, "diff")?;
        parse_name_status(&output.stdout)
    }

    /// One `git diff` invocation per side; the chunks are paired with the name-status rows in
    /// order (git emits both in path order). A count mismatch is an internal error, never a silent
    /// mis-pairing.
    fn diff_patches(&self, staged: bool, metas: &[DiffMeta]) -> Result<Vec<Vec<u8>>, GitError> {
        if metas.is_empty() {
            return Ok(Vec::new());
        }
        let mut args: Vec<String> = vec![
            "--no-pager".to_string(),
            "diff".to_string(),
            "--no-color".to_string(),
            "--no-ext-diff".to_string(),
            "--no-textconv".to_string(),
            "-M".to_string(),
            format!("-U{}", DIFF_CONTEXT_DEFAULT),
        ];
        if staged {
            args.push("--cached".to_string());
        }
        let output = self.run(&args)?;
        fail_on(&output, "diff")?;
        if output.stdout_truncated {
            return Err(GitError::new(
                GitErrorKind::OutputLimit,
                format!("the diff output exceeded the {GIT_OUTPUT_LIMIT_BYTES} byte cap"),
            ));
        }
        let chunks = split_diff_chunks(&output.stdout);
        if chunks.len() != metas.len() {
            return Err(GitError::new(
                GitErrorKind::Failed,
                "git diff and git diff --name-status disagreed on the file count",
            ));
        }
        Ok(chunks)
    }

    fn review_rows_for(&self, only: Option<&str>) -> Result<Vec<ReviewFile>, GitError> {
        let mut rows = Vec::new();
        for staged in [false, true] {
            let metas = self.diff_metadata_side(staged)?;
            let patches = self.diff_patches(staged, &metas)?;
            for (meta, patch) in metas.into_iter().zip(patches) {
                if let Some(only) = only
                    && meta.path != only
                    && meta.old_path.as_deref() != Some(only)
                {
                    continue;
                }
                rows.push(self.review_row(meta, patch, staged));
            }
        }
        Ok(rows)
    }

    fn review_row(&self, meta: DiffMeta, mut patch: Vec<u8>, staged: bool) -> ReviewFile {
        let capped = cap_text_bytes(&mut patch);
        let text = String::from_utf8_lossy(&patch).to_string();
        let parsed = parse_patch(&text, &meta.path, staged);
        ReviewFile {
            path: RepoPath(meta.path),
            old_path: meta.old_path.map(RepoPath),
            status: meta.status,
            staged,
            added: parsed.added,
            removed: parsed.removed,
            binary: parsed.binary,
            truncated: capped,
            header: parsed.header,
            base_sha256: digest_bytes(text.as_bytes()),
            hunks: parsed.hunks,
        }
    }
}

/// The metadata `git diff --name-status` reports for one file.
struct DiffMeta {
    status: GitFileStatus,
    path: String,
    old_path: Option<String>,
}

fn unique_paths(paths: &[RepoPath]) -> Result<Vec<RepoPath>, GitError> {
    if paths.is_empty() {
        return Err(GitError::new(
            GitErrorKind::InvalidRequest,
            "paths must be a non-empty list",
        ));
    }
    if paths.len() > PATHS_MAX {
        return Err(GitError::new(
            GitErrorKind::InvalidRequest,
            format!("at most {PATHS_MAX} paths are accepted per request"),
        ));
    }
    let mut unique: Vec<RepoPath> = Vec::with_capacity(paths.len());
    for path in paths {
        if !unique.contains(path) {
            unique.push(path.clone());
        }
    }
    Ok(unique)
}

fn valid_branch_name(branch: &str) -> bool {
    let chars: Vec<char> = branch.chars().collect();
    if chars.is_empty() || chars.len() > BRANCH_MAX_CHARS {
        return false;
    }
    if !chars[0].is_ascii_alphanumeric() {
        return false;
    }
    if branch.contains("..") {
        return false;
    }
    chars
        .iter()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '/' | '-'))
}

fn fail_on(output: &GitOutput, action: &str) -> Result<(), GitError> {
    if output.succeeded() {
        return Ok(());
    }
    if output.timed_out {
        return Err(GitError::new(
            GitErrorKind::Timeout,
            format!("git {action} did not finish in time; its process tree was killed"),
        ));
    }
    if output.stdout_truncated {
        return Err(GitError::new(
            GitErrorKind::OutputLimit,
            format!("git {action} produced more than {GIT_OUTPUT_LIMIT_BYTES} bytes"),
        ));
    }
    Err(failed(action, output))
}

fn failed(action: &str, output: &GitOutput) -> GitError {
    let stderr = output.stderr_tail();
    GitError::new(
        GitErrorKind::Failed,
        if stderr.is_empty() {
            format!("git {action} failed (exit {:?})", output.exit_code)
        } else {
            stderr.clone()
        },
    )
    .with_git(output.exit_code, stderr)
}

/// Run one git invocation with a wall-clock deadline and bounded captured output.
///
/// stdout and stderr are drained on their own threads, so a large diff cannot deadlock the child
/// behind a full pipe; on the deadline the child is killed and reaped, then the readers are joined.
fn run_limited(mut command: Command, timeout: Duration) -> Result<GitOutput, GitError> {
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(GitError::new(
                GitErrorKind::Unavailable,
                "git is not installed or not on PATH",
            ));
        }
        Err(error) => {
            return Err(GitError::new(
                GitErrorKind::Failed,
                format!("git could not be started: {error}"),
            ));
        }
    };
    let Some(mut stdout) = child.stdout.take() else {
        return Err(GitError::new(
            GitErrorKind::Failed,
            "git stdout was not piped",
        ));
    };
    let Some(mut stderr) = child.stderr.take() else {
        return Err(GitError::new(
            GitErrorKind::Failed,
            "git stderr was not piped",
        ));
    };
    let stdout_reader = std::thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = stdout.read_to_end(&mut buffer);
        buffer
    });
    let stderr_reader = std::thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = stderr.read_to_end(&mut buffer);
        buffer
    });
    let deadline = Instant::now() + timeout;
    let mut timed_out = false;
    let exit_code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code(),
            Ok(None) => {
                if Instant::now() > deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    timed_out = true;
                    break None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(GitError::new(
                    GitErrorKind::Failed,
                    format!("git wait failed: {error}"),
                ));
            }
        }
    };
    let mut stdout_bytes = stdout_reader.join().unwrap_or_default();
    let mut stderr_bytes = stderr_reader.join().unwrap_or_default();
    let stdout_truncated = cap_bytes(&mut stdout_bytes);
    let _ = cap_bytes(&mut stderr_bytes);
    Ok(GitOutput {
        exit_code,
        stdout: stdout_bytes,
        stderr: stderr_bytes,
        stdout_truncated,
        timed_out,
    })
}

fn cap_bytes(bytes: &mut Vec<u8>) -> bool {
    if bytes.len() > GIT_OUTPUT_LIMIT_BYTES {
        bytes.truncate(GIT_OUTPUT_LIMIT_BYTES);
        true
    } else {
        false
    }
}

/// Truncate a byte buffer at [`PATCH_MAX_BYTES`] on a UTF-8 boundary. Returns true when cut.
fn cap_text_bytes(bytes: &mut Vec<u8>) -> bool {
    if bytes.len() <= PATCH_MAX_BYTES {
        return false;
    }
    let mut cut = PATCH_MAX_BYTES;
    while cut > 0 && (bytes[cut] & 0b1100_0000) == 0b1000_0000 {
        cut -= 1;
    }
    bytes.truncate(cut);
    true
}

/// True for the engine's own registry marker inside a workspace root (`.codedon/…`).
///
/// The marker is engine state, not a source change: it is never listed, staged or diffed here (the
/// path validator already refuses it as a mutation target).
fn is_engine_state(path: &str) -> bool {
    let normalised = path.replace('\\', "/");
    normalised == ".codedon" || normalised.starts_with(".codedon/")
}

/// Parse `git status --porcelain=v2 --branch -z` into the panel's shape.
fn parse_status(raw: &[u8]) -> GitStatus {
    let mut branch: Option<String> = None;
    let mut upstream: Option<String> = None;
    let (mut ahead, mut behind) = (0_u32, 0_u32);
    let mut files: Vec<GitStatusRow> = Vec::new();
    let tokens: Vec<&[u8]> = raw.split(|byte| *byte == 0).collect();
    let mut index = 0;
    while index < tokens.len() {
        let token = tokens[index];
        index += 1;
        if token.is_empty() {
            continue;
        }
        let text = String::from_utf8_lossy(token).to_string();
        if let Some(rest) = text.strip_prefix("# ") {
            let (key, value) = rest.split_once(' ').unwrap_or((rest, ""));
            match key {
                "branch.head" => {
                    branch = if value == "(detached)" || value == "(unknown)" {
                        None
                    } else {
                        Some(value.to_string())
                    };
                }
                "branch.upstream" => {
                    upstream = if value.is_empty() {
                        None
                    } else {
                        Some(value.to_string())
                    };
                }
                "branch.ab" => {
                    for part in value.split_whitespace() {
                        if let Some(number) = part.strip_prefix('+') {
                            ahead = number.parse().unwrap_or(0);
                        } else if let Some(number) = part.strip_prefix('-') {
                            behind = number.parse().unwrap_or(0);
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        let kind = &text[..1];
        match kind {
            "1" | "2" => {
                let expected = if kind == "1" { 9 } else { 10 };
                let parts: Vec<&str> = text.splitn(expected, ' ').collect();
                if parts.len() < expected {
                    continue;
                }
                let path = parts[expected - 1];
                if is_engine_state(path) {
                    // The registry marker lives inside the root; it is engine state, not a change.
                    if kind == "2" && index < tokens.len() {
                        index += 1;
                    }
                    continue;
                }
                let mut old_path: Option<String> = None;
                if kind == "2" && index < tokens.len() {
                    old_path = Some(String::from_utf8_lossy(tokens[index]).to_string());
                    index += 1;
                }
                let xy = parts[1];
                let bytes = xy.as_bytes();
                if bytes.len() < 2 {
                    continue;
                }
                let index_letter = bytes[0];
                let worktree_letter = bytes[1];
                if index_letter != b'.' && index_letter != b' ' {
                    files.push(GitStatusRow {
                        path: RepoPath(path.to_string()),
                        old_path: if index_letter == b'R' || index_letter == b'C' {
                            old_path.clone().map(RepoPath)
                        } else {
                            None
                        },
                        status: GitFileStatus::from_letter(index_letter),
                        staged: true,
                    });
                }
                if worktree_letter != b'.' && worktree_letter != b' ' {
                    files.push(GitStatusRow {
                        path: RepoPath(path.to_string()),
                        old_path: if worktree_letter == b'R' || worktree_letter == b'C' {
                            old_path.map(RepoPath)
                        } else {
                            None
                        },
                        status: GitFileStatus::from_letter(worktree_letter),
                        staged: false,
                    });
                }
            }
            "u" => {
                let parts: Vec<&str> = text.splitn(11, ' ').collect();
                if parts.len() >= 11 && !is_engine_state(parts[10]) {
                    files.push(GitStatusRow {
                        path: RepoPath(parts[10].to_string()),
                        old_path: None,
                        status: GitFileStatus::Unmerged,
                        staged: false,
                    });
                }
            }
            "?" => {
                let path = &text[2..];
                if !path.is_empty() && !is_engine_state(path) {
                    files.push(GitStatusRow {
                        path: RepoPath(path.to_string()),
                        old_path: None,
                        status: GitFileStatus::Untracked,
                        staged: false,
                    });
                }
            }
            "!" => {
                let path = &text[2..];
                if !path.is_empty() && !is_engine_state(path) {
                    files.push(GitStatusRow {
                        path: RepoPath(path.to_string()),
                        old_path: None,
                        status: GitFileStatus::Ignored,
                        staged: false,
                    });
                }
            }
            _ => {}
        }
    }
    let changed = files
        .iter()
        .filter(|row| {
            !matches!(
                row.status,
                GitFileStatus::Untracked | GitFileStatus::Ignored
            )
        })
        .count();
    let staged = files.iter().filter(|row| row.staged).count();
    let untracked = files
        .iter()
        .filter(|row| row.status == GitFileStatus::Untracked)
        .count();
    let clean = !files.iter().any(|row| row.status != GitFileStatus::Ignored);
    GitStatus {
        branch,
        upstream,
        ahead,
        behind,
        clean,
        files,
        summary: GitStatusSummary {
            changed: u32::try_from(changed).unwrap_or(u32::MAX),
            staged: u32::try_from(staged).unwrap_or(u32::MAX),
            untracked: u32::try_from(untracked).unwrap_or(u32::MAX),
        },
        state_sha256: digest_bytes(raw),
        staged_sha256: None,
    }
}

/// Parse `git diff --name-status -z` into metadata rows.
fn parse_name_status(raw: &[u8]) -> Result<Vec<DiffMeta>, GitError> {
    let tokens: Vec<&[u8]> = raw.split(|byte| *byte == 0).collect();
    let mut rows = Vec::new();
    let mut index = 0;
    while index < tokens.len() {
        if tokens[index].is_empty() {
            index += 1;
            continue;
        }
        let status_text = String::from_utf8_lossy(tokens[index]).to_string();
        index += 1;
        let letter = status_text.as_bytes().first().copied().unwrap_or(b'M');
        if letter == b'R' || letter == b'C' {
            if index + 1 >= tokens.len() {
                break;
            }
            let old_path = String::from_utf8_lossy(tokens[index]).to_string();
            let new_path = String::from_utf8_lossy(tokens[index + 1]).to_string();
            index += 2;
            rows.push(DiffMeta {
                status: GitFileStatus::from_letter(letter),
                path: new_path,
                old_path: Some(old_path),
            });
        } else {
            if index >= tokens.len() {
                break;
            }
            let path = String::from_utf8_lossy(tokens[index]).to_string();
            index += 1;
            rows.push(DiffMeta {
                status: GitFileStatus::from_letter(letter),
                path,
                old_path: None,
            });
        }
    }
    Ok(rows)
}

/// Split a multi-file unified diff into one chunk per file (each starting with `diff --git `).
fn split_diff_chunks(raw: &[u8]) -> Vec<Vec<u8>> {
    let mut chunks: Vec<Vec<u8>> = Vec::new();
    let mut current: Vec<u8> = Vec::new();
    let mut at_line_start = true;
    let mut index = 0;
    while index < raw.len() {
        if at_line_start && raw[index..].starts_with(b"diff --git ") && !current.is_empty() {
            chunks.push(std::mem::take(&mut current));
        }
        let byte = raw[index];
        current.push(byte);
        at_line_start = byte == b'\n';
        index += 1;
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

struct ParsedPatch {
    header: String,
    binary: bool,
    hunks: Vec<ReviewHunk>,
    added: u32,
    removed: u32,
}

/// Parse one file's unified patch into hunks with the reference hunk-id formula.
fn parse_patch(patch: &str, path: &str, staged: bool) -> ParsedPatch {
    let mut binary = false;
    let mut header_lines: Vec<&str> = Vec::new();
    let mut hunks: Vec<ReviewHunk> = Vec::new();
    let mut lines: Vec<HunkLine> = Vec::new();
    let mut current: Option<(String, u32, u32, u32, u32)> = None;
    // Split on LF only: a CRLF file's content lines legitimately end in `\r`, and the line-stage
    // transform must reproduce those bytes. `str::lines()` would strip the CR and turn an applied
    // patch into an LF-only file (the CRLF regression test pins this).
    let mut raw_lines: Vec<&str> = patch.split('\n').collect();
    if raw_lines.last().is_some_and(|line| line.is_empty()) {
        raw_lines.pop();
    }
    for line in raw_lines {
        if line.starts_with("@@ ") {
            if let Some(header) = current.take() {
                hunks.push(finish_hunk(header, &mut lines));
            }
            current = parse_hunk_header(line);
            continue;
        }
        if line.starts_with("Binary files ") || line.starts_with("GIT binary patch") {
            binary = true;
        }
        if current.is_none() {
            header_lines.push(line);
            continue;
        }
        if line.starts_with('\\') {
            if let Some(last) = lines.last_mut() {
                last.no_newline = true;
            }
            continue;
        }
        let Some(first) = line.chars().next() else {
            continue;
        };
        let kind = match first {
            ' ' => HunkLineKind::Context,
            '+' => HunkLineKind::Added,
            '-' => HunkLineKind::Removed,
            _ => continue,
        };
        lines.push(HunkLine {
            kind,
            text: line[first.len_utf8()..].to_string(),
            no_newline: false,
        });
    }
    if let Some(header) = current.take() {
        hunks.push(finish_hunk(header, &mut lines));
    }
    let (mut added, mut removed) = (0_u32, 0_u32);
    for hunk in &hunks {
        for line in &hunk.lines {
            match line.kind {
                HunkLineKind::Added => added = added.saturating_add(1),
                HunkLineKind::Removed => removed = removed.saturating_add(1),
                HunkLineKind::Context => {}
            }
        }
    }
    for (index, hunk) in hunks.iter_mut().enumerate() {
        hunk.id = review_hunk_id(path, &hunk.header, index, staged);
    }
    ParsedPatch {
        header: header_lines.join("\n").trim_matches('\n').to_string(),
        binary,
        hunks,
        added,
        removed,
    }
}

fn finish_hunk(header: (String, u32, u32, u32, u32), lines: &mut Vec<HunkLine>) -> ReviewHunk {
    let (header, old_start, old_lines, new_start, new_lines) = header;
    ReviewHunk {
        id: String::new(),
        header,
        old_start,
        old_lines,
        new_start,
        new_lines,
        lines: std::mem::take(lines),
    }
}

/// Parse an `@@ -a,b +c,d @@ heading` header.
fn parse_hunk_header(line: &str) -> Option<(String, u32, u32, u32, u32)> {
    let rest = line.strip_prefix("@@ ")?;
    let (ranges, _heading) = rest.split_once(" @@")?;
    let mut parts = ranges.split(' ');
    let old = parts.next()?.strip_prefix('-')?;
    let new = parts.next()?.strip_prefix('+')?;
    let (old_start, old_lines) = parse_range(old)?;
    let (new_start, new_lines) = parse_range(new)?;
    Some((line.to_string(), old_start, old_lines, new_start, new_lines))
}

fn parse_range(text: &str) -> Option<(u32, u32)> {
    match text.split_once(',') {
        Some((start, lines)) => Some((start.parse().ok()?, lines.parse().ok()?)),
        None => Some((text.parse().ok()?, 1)),
    }
}

/// The documented hunk-id formula: SHA-1 over `path\0header\0index\0side`.
#[must_use]
pub fn review_hunk_id(path: &str, header: &str, index: usize, staged: bool) -> String {
    let material = format!(
        "{path}\u{0}{header}\u{0}{index}\u{0}{}",
        if staged { "staged" } else { "worktree" }
    );
    sha1_hex(material.as_bytes())
}

/// Validate and normalise a wire line selection: at least one line, bounded, no duplicate hunk or
/// line entries, sorted indices for the binary search in the patch builder.
fn normalize_line_selection(
    selection: &[LineSelection],
) -> Result<BTreeMap<String, Vec<usize>>, GitError> {
    if selection.is_empty() {
        return Err(GitError::new(
            GitErrorKind::InvalidRequest,
            "at least one line must be selected",
        ));
    }
    if selection.len() > LINE_HUNKS_MAX {
        return Err(GitError::new(
            GitErrorKind::InvalidRequest,
            format!("at most {LINE_HUNKS_MAX} hunks may be selected per request"),
        ));
    }
    let mut total = 0usize;
    let mut by_hunk: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for entry in selection {
        if entry.hunk_id.is_empty() {
            return Err(GitError::new(
                GitErrorKind::InvalidRequest,
                "a selected line needs its hunk id",
            ));
        }
        if entry.lines.is_empty() {
            return Err(GitError::new(
                GitErrorKind::InvalidRequest,
                "a hunk selection needs at least one line",
            ));
        }
        if by_hunk.contains_key(&entry.hunk_id) {
            return Err(GitError::new(
                GitErrorKind::InvalidRequest,
                "a hunk may be selected once per request",
            ));
        }
        let mut indices: Vec<usize> = Vec::with_capacity(entry.lines.len());
        for index in &entry.lines {
            let index = usize::try_from(*index).map_err(|_| {
                GitError::new(
                    GitErrorKind::InvalidRequest,
                    "a line index must be a non-negative integer",
                )
            })?;
            if indices.contains(&index) {
                return Err(GitError::new(
                    GitErrorKind::InvalidRequest,
                    "a line may be selected once per request",
                ));
            }
            indices.push(index);
        }
        indices.sort_unstable();
        total = total.saturating_add(indices.len());
        by_hunk.insert(entry.hunk_id.clone(), indices);
    }
    if total > LINE_SELECTION_MAX {
        return Err(GitError::new(
            GitErrorKind::InvalidRequest,
            format!("at most {LINE_SELECTION_MAX} lines may be selected per request"),
        ));
    }
    Ok(by_hunk)
}

/// The side a decision changes.
fn target_for(decision: HunkDecision) -> DecisionTarget {
    if decision == HunkDecision::Discard {
        DecisionTarget::Worktree
    } else {
        DecisionTarget::Index
    }
}

/// One line of a synthetic patch, with the original hunk index it came from.
struct EmittedLine<'a> {
    kind: HunkLineKind,
    text: &'a str,
    src: usize,
}

/// The `a`/`b` range pair of a synthetic hunk header (git omits `,1`).
fn format_range(start: i64, count: usize) -> String {
    let start = start.max(0);
    if count == 1 {
        format!("{start}")
    } else {
        format!("{start},{count}")
    }
}

/// Build the minimal patch that applies exactly the selected changed lines of a file's diff side.
///
/// The transform is the `git add -p` one: selected changed lines keep their sign; every unselected
/// change is turned into the content the **target** file already holds, so it survives untouched.
///
/// * forward (stage: target = the old/index side): an unselected addition is left out (not in the
///   target), an unselected removal becomes context (still in the target);
/// * reverse (unstage/discard: target = the new side): an unselected addition becomes context
///   (still in the target), an unselected removal is left out (not in the target).
///
/// `build_hunk_patch`'s single-hunk counterpart cannot do this: it replays a whole hunk.
fn build_line_patch(
    row: &ReviewFile,
    forward: bool,
    by_hunk: &BTreeMap<usize, Vec<usize>>,
    path: &RepoPath,
) -> Result<Option<String>, GitError> {
    let new_file = row
        .header
        .lines()
        .any(|line| line.starts_with("--- /dev/null"));
    let deleted_file = row
        .header
        .lines()
        .any(|line| line.starts_with("+++ /dev/null"));
    let mut body = String::new();
    let mut delta: i64 = 0;
    let mut emitted_hunks = 0usize;
    let mut rewrite_preamble = false;
    for (hunk_index, hunk) in row.hunks.iter().enumerate() {
        let Some(selected) = by_hunk.get(&hunk_index) else {
            continue;
        };
        let mut lines: Vec<EmittedLine<'_>> = Vec::new();
        for (index, line) in hunk.lines.iter().enumerate() {
            let chosen = selected.binary_search(&index).is_ok();
            let kind = match (line.kind, forward, chosen) {
                (HunkLineKind::Context, _, _) => Some(HunkLineKind::Context),
                (HunkLineKind::Added, _, true) => Some(HunkLineKind::Added),
                (HunkLineKind::Removed, _, true) => Some(HunkLineKind::Removed),
                (HunkLineKind::Added, true, false) => None,
                (HunkLineKind::Removed, true, false) => Some(HunkLineKind::Context),
                (HunkLineKind::Added, false, false) => Some(HunkLineKind::Context),
                (HunkLineKind::Removed, false, false) => None,
            };
            if let Some(kind) = kind {
                lines.push(EmittedLine {
                    kind,
                    text: &line.text,
                    src: index,
                });
            }
        }
        let old_lines = lines
            .iter()
            .filter(|line| line.kind != HunkLineKind::Added)
            .count();
        let new_lines = lines
            .iter()
            .filter(|line| line.kind != HunkLineKind::Removed)
            .count();
        if old_lines == 0 && new_lines == 0 {
            continue;
        }
        // A file-creation/deletion preamble describes the *whole* file. A partial selection must
        // rewrite it to a normal modification; the target file exists in both cases here (the
        // partial new-file unstage leaves the index entry, the partial deletion stage removes from
        // the existing index entry).
        if new_file && old_lines > 0 {
            rewrite_preamble = true;
        }
        if deleted_file && new_lines > 0 {
            if !forward {
                return Err(GitError::new(
                    GitErrorKind::InvalidHunkDecision,
                    "a deleted file can only be discarded as a whole; select every removed line or use the hunk action",
                )
                .with_path(path.as_str()));
            }
            rewrite_preamble = true;
        }
        // Position mapping through the running delta (`p` is the 1-based insertion point; a hunk
        // whose side has zero lines stores the line *before* it).
        let known_side = if forward {
            if hunk.old_lines == 0 {
                i64::from(hunk.old_start) + 1
            } else {
                i64::from(hunk.old_start)
            }
        } else if hunk.new_lines == 0 {
            i64::from(hunk.new_start) + 1
        } else {
            i64::from(hunk.new_start)
        };
        let old_point = if forward {
            known_side
        } else {
            known_side - delta
        };
        let new_point = if forward {
            known_side + delta
        } else {
            known_side
        };
        let old_start = if old_lines == 0 {
            old_point - 1
        } else {
            old_point
        };
        let new_start = if new_lines == 0 {
            new_point - 1
        } else {
            new_point
        };
        // End-of-file markers belong to a side's last line. A context line cannot be the last
        // line of *both* sides and be followed by more lines, so such a selection is refused
        // rather than silently concatenated by git (the file has no trailing newline).
        let old_tail_src = hunk
            .lines
            .iter()
            .rposition(|line| line.kind != HunkLineKind::Added);
        let new_tail_src = hunk
            .lines
            .iter()
            .rposition(|line| line.kind != HunkLineKind::Removed);
        let old_tail_nl = old_tail_src.filter(|&index| hunk.lines[index].no_newline);
        let new_tail_nl = new_tail_src.filter(|&index| hunk.lines[index].no_newline);
        let old_last = lines
            .iter()
            .rposition(|line| line.kind != HunkLineKind::Added);
        let new_last = lines
            .iter()
            .rposition(|line| line.kind != HunkLineKind::Removed);
        let old_marker = old_last.filter(|&index| old_tail_nl == Some(lines[index].src));
        let new_marker = new_last.filter(|&index| new_tail_nl == Some(lines[index].src));
        for marker in [old_marker, new_marker].into_iter().flatten() {
            if lines[marker].kind == HunkLineKind::Context && marker + 1 < lines.len() {
                return Err(GitError::new(
                    GitErrorKind::InvalidHunkDecision,
                    "this hunk ends at a file without a trailing newline; selecting only part of it cannot keep the line ending — select the removed line too, or use the hunk action",
                )
                .with_path(path.as_str())
                .with_hunk(hunk.id.clone()));
            }
        }
        body.push_str(&format!(
            "@@ -{} +{} @@\n",
            format_range(old_start, old_lines),
            format_range(new_start, new_lines)
        ));
        for (index, line) in lines.iter().enumerate() {
            body.push(match line.kind {
                HunkLineKind::Context => ' ',
                HunkLineKind::Added => '+',
                HunkLineKind::Removed => '-',
            });
            body.push_str(line.text);
            body.push('\n');
            if old_marker == Some(index) || new_marker == Some(index) {
                body.push_str("\\ No newline at end of file\n");
            }
        }
        delta += i64::try_from(new_lines).unwrap_or(i64::MAX)
            - i64::try_from(old_lines).unwrap_or(i64::MAX);
        emitted_hunks += 1;
    }
    if emitted_hunks == 0 {
        return Ok(None);
    }
    let preamble = if rewrite_preamble {
        // Keep git's own `diff --git` line; derive `--- a/<path>` from the `+++ b/<path>` line so
        // git's quoting of spaces/non-ASCII survives, and drop the file-mode/index lines.
        let first = row
            .header
            .lines()
            .find(|line| line.starts_with("diff --git "))
            .unwrap_or("diff --git");
        let plus = row
            .header
            .lines()
            .find(|line| line.starts_with("+++ "))
            .ok_or_else(|| {
                GitError::new(
                    GitErrorKind::Failed,
                    "the file's patch preamble has no +++ line",
                )
                .with_path(path.as_str())
            })?;
        let tail = plus.trim_start_matches("+++ ");
        let a_tail = if let Some(rest) = tail.strip_prefix("b/") {
            format!("a/{rest}")
        } else if let Some(rest) = tail.strip_prefix("\"b/") {
            format!("\"a/{rest}")
        } else {
            format!("a/{}", path.as_str())
        };
        format!("{first}\n--- {a_tail}\n+++ {tail}\n")
    } else {
        let header = row.header.trim_end();
        if header.is_empty() {
            String::new()
        } else {
            format!("{header}\n")
        }
    };
    Ok(Some(format!("{preamble}{body}")))
}

/// Sniff one work-tree file's size and encoding without reading the whole file.
fn sniff_file(native: &Path, git_binary: bool) -> (u64, FileEncoding) {
    let Ok(metadata) = std::fs::metadata(native) else {
        return (0, FileEncoding::Absent);
    };
    if !metadata.is_file() {
        return (0, FileEncoding::Absent);
    }
    let size = metadata.len();
    let Ok(mut file) = std::fs::File::open(native) else {
        return (size, FileEncoding::Unknown);
    };
    let mut prefix = vec![0_u8; usize::try_from(ENCODING_SNIFF_BYTES).unwrap_or(8 * 1024)];
    let mut read = 0usize;
    while read < prefix.len() {
        match file.read(&mut prefix[read..]) {
            Ok(0) => break,
            Ok(count) => read += count,
            Err(_) => break,
        }
    }
    prefix.truncate(read);
    let encoding = classify_encoding(&prefix, git_binary);
    (size, encoding)
}

/// Classify a file prefix: BOM first, then git's verdict/NUL, then UTF-8 validity.
fn classify_encoding(prefix: &[u8], git_binary: bool) -> FileEncoding {
    if prefix.starts_with(&[0xFF, 0xFE]) {
        return FileEncoding::Utf16Le;
    }
    if prefix.starts_with(&[0xFE, 0xFF]) {
        return FileEncoding::Utf16Be;
    }
    if git_binary || prefix.contains(&0) {
        return FileEncoding::Binary;
    }
    if prefix.is_empty() {
        return FileEncoding::Utf8;
    }
    match std::str::from_utf8(prefix) {
        Ok(_) => FileEncoding::Utf8,
        // A multi-byte scalar split at the sniff boundary is still valid UTF-8.
        Err(error) if error.error_len().is_none() => FileEncoding::Utf8,
        Err(_) => FileEncoding::Unknown,
    }
}

/// The minimal patch git needs to apply or revert exactly one hunk of one file.
///
/// The listing keeps each file's real preamble (so a new file keeps `--- /dev/null`, a rename keeps
/// `rename from`/`rename to`); only the named hunk is emitted after it.
fn build_hunk_patch(row: &ReviewFile, hunk: &ReviewHunk) -> Result<String, GitError> {
    let mut pieces: Vec<String> = Vec::new();
    if !row.header.trim().is_empty() {
        pieces.push(row.header.trim_end().to_string());
    }
    pieces.push(hunk.header.clone());
    for line in &hunk.lines {
        pieces.push(format!("{}{}", line.kind.prefix(), line.text));
        if line.no_newline {
            pieces.push("\\ No newline at end of file".to_string());
        }
    }
    let mut text = pieces
        .into_iter()
        .filter(|piece| !piece.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    text.push('\n');
    Ok(text)
}

fn cap_rows(mut rows: Vec<ReviewFile>) -> (Vec<ReviewFile>, usize, bool, bool) {
    let mut kept: Vec<ReviewFile> = Vec::new();
    let mut total_hunks = 0usize;
    let mut files_truncated = false;
    let mut hunks_truncated = false;
    let row_count = rows.len();
    for (index, mut row) in rows.drain(..).enumerate() {
        if kept.len() >= HUNK_FILES_MAX {
            files_truncated = true;
            break;
        }
        let remaining = HUNK_ROWS_MAX.saturating_sub(total_hunks);
        if row.hunks.len() > remaining {
            hunks_truncated = true;
            row.hunks.truncate(remaining);
        }
        total_hunks += row.hunks.len();
        kept.push(row);
        if total_hunks >= HUNK_ROWS_MAX && index + 1 < row_count {
            hunks_truncated = true;
        }
    }
    (kept, total_hunks, files_truncated, hunks_truncated)
}

/// A short-lived patch file in the OS temp directory, removed on drop.
struct TempPatch(PathBuf);

impl TempPatch {
    fn write(text: &str) -> Result<Self, GitError> {
        let path = std::env::temp_dir().join(format!(
            "codedon-git-{}.patch",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::write(&path, text.as_bytes()).map_err(|error| {
            GitError::new(
                GitErrorKind::Failed,
                format!("could not write the temporary patch: {error}"),
            )
        })?;
        Ok(Self(path))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempPatch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

// ── SHA-1 (the reference hunk-id formula; implemented here so no dependency is added) ────────

/// SHA-1 of `bytes`, lowercase hex (FIPS 180-4).
#[must_use]
#[allow(clippy::many_single_char_names)]
pub fn sha1_hex(bytes: &[u8]) -> String {
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    let mut message = bytes.to_vec();
    let bit_len = (bytes.len() as u64).wrapping_mul(8);
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());
    let mut w = [0_u32; 80];
    for chunk in message.as_chunks::<64>().0 {
        let (words, _rest) = chunk.as_slice().as_chunks::<4>();
        for (index, word) in words.iter().enumerate() {
            w[index] = u32::from_be_bytes(*word);
        }
        for index in 16..80 {
            w[index] = (w[index - 3] ^ w[index - 8] ^ w[index - 14] ^ w[index - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (index, word) in w.iter().enumerate() {
            let (f, k) = match index {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    h.iter().map(|word| format!("{word:08x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use tempfile::TempDir;

    fn git(dir: &Path, args: &[&str]) {
        let output = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .expect("git runs");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn init_repo() -> TempDir {
        let temp = TempDir::new().expect("temp repo");
        let root = temp.path();
        git(root, &["init", "-q", "-b", "main"]);
        git(root, &["config", "user.name", "Codedon Test"]);
        git(root, &["config", "user.email", "test@example.invalid"]);
        git(root, &["config", "core.autocrlf", "false"]);
        std::fs::write(root.join("README.md"), "line 1\nline 2\nline 3\n").expect("write");
        std::fs::create_dir_all(root.join("src")).expect("src");
        std::fs::write(root.join("src/lib.rs"), "pub fn a() {}\n").expect("write");
        git(root, &["add", "--", "README.md", "src/lib.rs"]);
        git(root, &["commit", "-qm", "initial"]);
        temp
    }

    fn repo(temp: &TempDir) -> GitRepo {
        GitRepo::open(temp.path()).expect("repo")
    }

    fn path(text: &str) -> RepoPath {
        RepoPath::parse(text).expect("path")
    }

    #[test]
    fn sha1_matches_fips_vectors() {
        assert_eq!(sha1_hex(b""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(sha1_hex(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(
            sha1_hex(b"The quick brown fox jumps over the lazy dog"),
            "2fd4e1c67a2d28fced849ee1bb76e7391b93eb12"
        );
    }

    #[test]
    fn hunk_ids_are_the_documented_formula() {
        let id = review_hunk_id("src/main.rs", "@@ -1,2 +1,3 @@", 0, false);
        assert_eq!(id.len(), 40);
        assert_eq!(
            id,
            review_hunk_id("src/main.rs", "@@ -1,2 +1,3 @@", 0, false)
        );
        assert_ne!(
            id,
            review_hunk_id("src/main.rs", "@@ -1,2 +1,3 @@", 0, true)
        );
        assert_ne!(
            id,
            review_hunk_id("src/main.rs", "@@ -1,2 +1,3 @@", 1, false)
        );
    }

    #[test]
    fn paths_are_confined_and_secret_shaped_paths_are_refused() {
        assert!(RepoPath::parse("src/lib.rs").is_ok());
        for bad in ["", "/abs", "../up", "a/../b", ".git/config", ".codedon/x"] {
            assert!(RepoPath::parse(bad).is_err(), "{bad:?} must be refused");
        }
        let secret = RepoPath::parse(".env").expect_err("secret path");
        assert_eq!(secret.kind(), GitErrorKind::SecretPath);
        let protected = RepoPath::parse(".git/config").expect_err("protected");
        assert_eq!(protected.kind(), GitErrorKind::ProtectedPath);
    }

    #[test]
    fn status_parses_branch_and_both_diff_sides() {
        let temp = init_repo();
        let root = temp.path();
        std::fs::write(root.join("README.md"), "line 1\nline 2 changed\nline 3\n").expect("write");
        std::fs::write(root.join("src/lib.rs"), "pub fn a() {}\npub fn b() {}\n").expect("write");
        git(root, &["add", "--", "src/lib.rs"]);
        let status = repo(&temp).status().expect("status");
        assert_eq!(status.branch.as_deref(), Some("main"));
        assert!(!status.clean);
        assert!(
            status
                .files
                .iter()
                .any(|row| row.path.as_str() == "README.md"
                    && !row.staged
                    && row.status == GitFileStatus::Modified)
        );
        assert!(
            status
                .files
                .iter()
                .any(|row| row.path.as_str() == "src/lib.rs"
                    && row.staged
                    && row.status == GitFileStatus::Modified)
        );
        assert_eq!(status.summary.staged, 1);
        assert!(status.staged_sha256.is_some());
        assert_eq!(status.state_sha256.as_str().len(), 64);
    }

    #[test]
    fn diff_returns_the_patch_and_refuses_escape_paths() {
        let temp = init_repo();
        let root = temp.path();
        std::fs::write(root.join("README.md"), "line 1\nline 2 changed\nline 3\n").expect("write");
        let diff = repo(&temp)
            .diff(&path("README.md"), false, Some(3))
            .expect("diff");
        assert!(diff.patch.contains("line 2 changed"));
        assert!(!diff.binary);
        assert!(!diff.truncated);
        assert_eq!(diff.hunks.len(), 1);
        assert_eq!(diff.base_sha256.as_str().len(), 64);

        let escape = repo(&temp).diff(&path("README.md"), false, None);
        assert!(escape.is_ok());
        assert_eq!(
            RepoPath::parse("../outside.txt")
                .expect_err("escape")
                .kind(),
            GitErrorKind::InvalidPath
        );
    }

    #[test]
    fn log_and_branches_read_the_repository() {
        let temp = init_repo();
        let repo = repo(&temp);
        let log = repo.log(5).expect("log");
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].subject, "initial");
        assert_eq!(log[0].author, "Codedon Test");
        assert!(log[0].short.len() >= 7);
        let branches = repo.branches().expect("branches");
        assert_eq!(branches.current.as_deref(), Some("main"));
        assert!(
            branches
                .locals
                .iter()
                .any(|row| row.name == "main" && row.current)
        );
    }

    fn long_readme(root: &Path) {
        let mut text = String::new();
        for index in 1..=80 {
            text.push_str(&format!("line {index}\n"));
        }
        std::fs::write(root.join("README.md"), text).expect("write long readme");
        git(root, &["add", "--", "README.md"]);
        git(root, &["commit", "-qm", "long readme"]);
    }

    #[test]
    fn hunks_parse_with_stable_ids_and_caps() {
        let temp = init_repo();
        let root = temp.path();
        long_readme(root);
        let mut readme = String::new();
        for index in 1..=80 {
            if index == 2 {
                readme.push_str("line 2 changed\n");
            } else if index == 70 {
                readme.push_str("line 70 changed\n");
            } else {
                readme.push_str(&format!("line {index}\n"));
            }
        }
        std::fs::write(root.join("README.md"), readme).expect("write");
        let repo = repo(&temp);
        let first = repo.hunks().expect("hunks");
        assert_eq!(first.branch.as_deref(), Some("main"));
        let readme_row = first
            .files
            .iter()
            .find(|row| row.path.as_str() == "README.md" && !row.staged)
            .expect("README row");
        assert_eq!(
            readme_row.hunks.len(),
            2,
            "two separated edits are two hunks"
        );
        for hunk in &readme_row.hunks {
            assert_eq!(hunk.id.len(), 40);
            assert!(hunk.header.starts_with("@@"));
        }
        let second = repo.hunks().expect("hunks again");
        assert_eq!(first.files, second.files);
        assert_eq!(first.total_hunks, second.total_hunks);
    }

    #[test]
    fn stage_a_single_hunk_then_unstage_it() {
        let temp = init_repo();
        let root = temp.path();
        std::fs::write(root.join("README.md"), "line 1\nline 2 changed\nline 3\n").expect("write");
        let repo = repo(&temp);
        let listing = repo.hunks().expect("hunks");
        let row = listing
            .files
            .iter()
            .find(|row| row.path.as_str() == "README.md" && !row.staged)
            .expect("row");
        let hunk_id = row.hunks[0].id.clone();
        let outcome = repo
            .decide_hunk(
                &path("README.md"),
                &hunk_id,
                HunkDecision::Stage,
                Some(&row.base_sha256),
            )
            .expect("stage hunk");
        assert!(outcome.applied);
        assert_eq!(outcome.target, DecisionTarget::Index);

        let after = repo.hunks().expect("hunks after");
        let staged = after
            .files
            .iter()
            .find(|row| row.path.as_str() == "README.md" && row.staged)
            .expect("staged row");
        let staged_id = staged.hunks[0].id.clone();
        let again = repo
            .decide_hunk(
                &path("README.md"),
                &staged_id,
                HunkDecision::Stage,
                Some(&staged.base_sha256),
            )
            .expect("stage again");
        assert!(again.already_staged);
        assert!(!again.applied);
        let unstaged = repo
            .decide_hunk(
                &path("README.md"),
                &staged_id,
                HunkDecision::Unstage,
                Some(&staged.base_sha256),
            )
            .expect("unstage");
        assert!(unstaged.applied);
    }

    #[test]
    fn discard_reverts_only_the_named_hunk() {
        let temp = init_repo();
        let root = temp.path();
        long_readme(root);
        let mut text = String::new();
        for index in 1..=80 {
            if index == 2 {
                text.push_str("line 2 changed\n");
            } else if index == 70 {
                text.push_str("line 70 changed\n");
            } else {
                text.push_str(&format!("line {index}\n"));
            }
        }
        std::fs::write(root.join("README.md"), &text).expect("write");
        let repo = repo(&temp);
        let listing = repo.hunks().expect("hunks");
        let row = listing
            .files
            .iter()
            .find(|row| row.path.as_str() == "README.md" && !row.staged)
            .expect("row");
        assert_eq!(row.hunks.len(), 2);
        let hunk_id = row.hunks[0].id.clone();
        let outcome = repo
            .decide_hunk(
                &path("README.md"),
                &hunk_id,
                HunkDecision::Discard,
                Some(&row.base_sha256),
            )
            .expect("discard");
        assert!(outcome.applied);
        let content = std::fs::read_to_string(root.join("README.md")).expect("read");
        assert!(!content.contains("line 2 changed"));
        assert!(content.contains("line 70 changed"));
    }

    #[test]
    fn stale_base_and_unknown_hunk_are_refused() {
        let temp = init_repo();
        let root = temp.path();
        std::fs::write(root.join("README.md"), "line 1\nline 2 changed\nline 3\n").expect("write");
        let repo = repo(&temp);
        let listing = repo.hunks().expect("hunks");
        let row = listing
            .files
            .iter()
            .find(|row| row.path.as_str() == "README.md" && !row.staged)
            .expect("row");
        let stale_digest = codedon_model::FileDigest::parse(&"a".repeat(64)).expect("digest");
        let stale = repo
            .decide_hunk(
                &path("README.md"),
                &row.hunks[0].id,
                HunkDecision::Stage,
                Some(&stale_digest),
            )
            .expect_err("stale");
        assert_eq!(stale.kind(), GitErrorKind::Stale);
        let conflict = repo
            .decide_hunk(&path("README.md"), "deadbeef", HunkDecision::Stage, None)
            .expect_err("conflict");
        assert_eq!(conflict.kind(), GitErrorKind::HunkConflict);
        let missing = repo
            .decide_hunk(
                &path("README.md"),
                &row.hunks[0].id,
                HunkDecision::Unstage,
                None,
            )
            .expect_err("wrong side");
        assert_eq!(missing.kind(), GitErrorKind::InvalidHunkDecision);
    }

    #[test]
    fn stage_unstage_commit_and_checkout_work_on_a_real_repository() {
        let temp = init_repo();
        let root = temp.path();
        std::fs::write(root.join("README.md"), "line 1\nline 2 staged\nline 3\n").expect("write");
        let repo = repo(&temp);
        let staged = repo.stage(&[path("README.md")]).expect("stage");
        assert_eq!(staged.len(), 1);
        let status = repo.status().expect("status");
        assert!(
            status
                .files
                .iter()
                .any(|row| row.path.as_str() == "README.md" && row.staged)
        );
        repo.unstage(&[path("README.md")]).expect("unstage");
        let status = repo.status().expect("status");
        assert!(
            !status
                .files
                .iter()
                .any(|row| row.path.as_str() == "README.md" && row.staged)
        );

        repo.stage(&[path("README.md")]).expect("stage");
        let status = repo.status().expect("status");
        let staged_sha = status.staged_sha256.clone().expect("staged digest");
        let outcome = repo
            .commit(
                "update the readme\n\nwith a body",
                false,
                &[],
                Some(&staged_sha),
            )
            .expect("commit");
        assert_eq!(outcome.summary, "update the readme");
        assert_eq!(outcome.commit.len(), 40);
        assert!(outcome.files_changed >= 1);

        let branches = repo.branches().expect("branches");
        assert_eq!(branches.current.as_deref(), Some("main"));
        let created = repo.checkout("feature", true, None).expect("create branch");
        assert_eq!(created.branch.as_deref(), Some("feature"));
        assert!(created.created);
        let missing = repo
            .checkout("does-not-exist", false, None)
            .expect_err("missing branch");
        assert_eq!(missing.kind(), GitErrorKind::CheckoutFailed);
        assert!(missing.exit_code().is_some());
        assert!(missing.stderr().is_some());
        let invalid = repo
            .checkout("bad branch", false, None)
            .expect_err("invalid branch");
        assert_eq!(invalid.kind(), GitErrorKind::InvalidBranch);
    }

    #[test]
    fn commit_refuses_an_empty_index_an_empty_message_and_a_stale_index() {
        let temp = init_repo();
        let root = temp.path();
        let repo = repo(&temp);
        let nothing = repo
            .commit("nothing", false, &[], None)
            .expect_err("nothing staged");
        assert_eq!(nothing.kind(), GitErrorKind::NothingToCommit);
        let empty = repo.commit("   ", false, &[], None).expect_err("empty");
        assert_eq!(empty.kind(), GitErrorKind::EmptyMessage);
        let long = repo
            .commit(&"x".repeat(COMMIT_MESSAGE_MAX_CHARS + 1), false, &[], None)
            .expect_err("long");
        assert_eq!(long.kind(), GitErrorKind::MessageTooLong);

        std::fs::write(root.join("README.md"), "line 1\nline 2 changed\nline 3\n").expect("write");
        repo.stage(&[path("README.md")]).expect("stage");
        let stale_digest = codedon_model::FileDigest::parse(&"b".repeat(64)).expect("digest");
        let stale = repo
            .commit("stale", false, &[], Some(&stale_digest))
            .expect_err("stale index");
        assert_eq!(stale.kind(), GitErrorKind::Stale);
    }

    #[test]
    fn checkout_refuses_a_stale_worktree_snapshot() {
        let temp = init_repo();
        let root = temp.path();
        std::fs::write(root.join("README.md"), "line 1\nline 2 changed\nline 3\n").expect("write");
        let repo = repo(&temp);
        let stale_digest = codedon_model::FileDigest::parse(&"c".repeat(64)).expect("digest");
        let stale = repo
            .checkout("feature", true, Some(&stale_digest))
            .expect_err("stale snapshot");
        assert_eq!(stale.kind(), GitErrorKind::Stale);
        assert!(
            !root.join(".git/refs/heads/feature").exists(),
            "the refused checkout created nothing"
        );
    }

    #[test]
    fn binary_files_have_no_hunks_and_are_visible() {
        let temp = init_repo();
        let root = temp.path();
        std::fs::write(root.join("image.bin"), [0_u8, 1, 2, 3, 4]).expect("write");
        git(root, &["add", "--", "image.bin"]);
        git(root, &["commit", "-qm", "add binary"]);
        std::fs::write(root.join("image.bin"), [0_u8, 9, 9, 9, 9]).expect("write");
        let listing = repo(&temp).hunks().expect("hunks");
        let row = listing
            .files
            .iter()
            .find(|row| row.path.as_str() == "image.bin")
            .expect("binary row");
        assert!(row.binary);
        assert!(row.hunks.is_empty());
        let err = repo(&temp)
            .decide_hunk(&path("image.bin"), "x", HunkDecision::Stage, None)
            .expect_err("binary hunk");
        assert_eq!(err.kind(), GitErrorKind::BinaryFile);
    }

    #[test]
    fn a_non_repository_root_is_refused() {
        let temp = TempDir::new().expect("temp");
        let err = GitRepo::open(temp.path()).expect_err("not a repo");
        assert_eq!(err.kind(), GitErrorKind::NotRepository);
    }

    #[test]
    fn parse_patch_handles_no_newline_markers_and_headers() {
        let patch = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@ heading\n-old\n+new\n\\ No newline at end of file\n";
        let parsed = parse_patch(patch, "x", false);
        assert_eq!(parsed.hunks.len(), 1);
        let hunk = &parsed.hunks[0];
        assert_eq!(hunk.old_start, 1);
        assert_eq!(hunk.new_start, 1);
        assert!(hunk.lines.last().expect("line").no_newline);
        assert_eq!(parsed.added, 1);
        assert_eq!(parsed.removed, 1);
    }

    #[test]
    fn parse_status_reads_a_detached_head() {
        let temp = init_repo();
        let root = temp.path();
        git(root, &["checkout", "-q", "--detach", "HEAD"]);
        let status = repo(&temp).status().expect("status");
        assert_eq!(status.branch, None);
    }

    // ── line-level staging (the SCM gap phase) ───────────────────────────────────────────

    /// `git` output as text (the line tests assert the bytes typed into the index).
    fn git_stdout(dir: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .expect("git runs");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).to_string()
    }

    fn index_text(temp: &TempDir, relative: &str) -> String {
        git_stdout(temp.path(), &["show", &format!(":{relative}")])
    }

    /// The changed-line indices of one hunk, by kind and exact text.
    fn selected(hunk: &ReviewHunk, kind: HunkLineKind, text: &str) -> Vec<u32> {
        let mut indices: Vec<u32> = hunk
            .lines
            .iter()
            .enumerate()
            .filter(|(_, line)| line.kind == kind && line.text == text)
            .map(|(index, _)| u32::try_from(index).expect("index fits"))
            .collect();
        assert!(
            !indices.is_empty(),
            "hunk has no {kind:?} line {text:?}: {:?}",
            hunk.lines
                .iter()
                .map(|line| (line.kind, line.text.as_str()))
                .collect::<Vec<_>>()
        );
        indices.truncate(1);
        indices
    }

    /// The one work-tree row for `path`, by side.
    fn side_row<'a>(listing: &'a GitHunks, path: &str, staged: bool) -> &'a ReviewFile {
        listing
            .files
            .iter()
            .find(|row| row.path.as_str() == path && row.staged == staged)
            .expect("side row")
    }

    #[test]
    fn selected_lines_stage_without_touching_the_unselected_changes() {
        let temp = init_repo();
        let root = temp.path();
        // Three changes in one hunk: a replaced line and an inserted line.
        std::fs::write(
            root.join("README.md"),
            "line 1\nline 2 changed\ninserted\nline 3\n",
        )
        .expect("write");
        let repo = repo(&temp);
        let listing = repo.hunks().expect("hunks");
        let row = side_row(&listing, "README.md", false);
        assert_eq!(row.hunks.len(), 1);
        let hunk = &row.hunks[0];
        let base = row.base_sha256.clone();
        // Select only the inserted line and only the removed "line 2".
        let mut lines = selected(hunk, HunkLineKind::Added, "inserted");
        lines.extend(selected(hunk, HunkLineKind::Removed, "line 2"));
        let selection = vec![LineSelection {
            hunk_id: hunk.id.clone(),
            lines,
        }];
        let outcome = repo
            .decide_lines(
                &path("README.md"),
                false,
                HunkDecision::Stage,
                &selection,
                Some(&base),
            )
            .expect("stage selected lines");
        assert!(outcome.applied);
        assert_eq!(outcome.target, DecisionTarget::Index);
        assert_eq!(outcome.lines, 2);
        // The index took the insertion and the removal; the unselected replacement was left out
        // and "line 3" (context) survived.
        let staged = index_text(&temp, "README.md");
        assert_eq!(staged, "line 1\ninserted\nline 3\n");
        // The work tree is untouched by a stage.
        assert_eq!(
            std::fs::read_to_string(root.join("README.md")).expect("read"),
            "line 1\nline 2 changed\ninserted\nline 3\n"
        );
        // The remaining work-tree diff still carries the unselected replacement.
        let after = repo.hunks().expect("hunks after");
        let row = side_row(&after, "README.md", false);
        assert!(
            row.hunks
                .iter()
                .flat_map(|hunk| &hunk.lines)
                .any(|line| line.kind == HunkLineKind::Added && line.text == "line 2 changed")
        );
    }

    #[test]
    fn adjacent_lines_and_a_range_stage_and_unstage_as_one_patch() {
        let temp = init_repo();
        let root = temp.path();
        std::fs::write(
            root.join("README.md"),
            "line 1\nchanged a\nchanged b\nline 4\n",
        )
        .expect("write");
        let repo = repo(&temp);
        let listing = repo.hunks().expect("hunks");
        let row = side_row(&listing, "README.md", false);
        let hunk = &row.hunks[0];
        let mut lines = selected(hunk, HunkLineKind::Added, "changed a");
        lines.extend(selected(hunk, HunkLineKind::Added, "changed b"));
        let selection = vec![LineSelection {
            hunk_id: hunk.id.clone(),
            lines,
        }];
        repo.decide_lines(
            &path("README.md"),
            false,
            HunkDecision::Stage,
            &selection,
            Some(&row.base_sha256),
        )
        .expect("stage the adjacent range");
        assert!(index_text(&temp, "README.md").contains("changed a\nchanged b"));
        // Unstage the same two lines from the index side.
        let listing = repo.hunks().expect("hunks");
        let staged_row = side_row(&listing, "README.md", true);
        let staged_hunk = &staged_row.hunks[0];
        let lines = staged_hunk
            .lines
            .iter()
            .enumerate()
            .filter(|(_, line)| line.kind != HunkLineKind::Context)
            .map(|(index, _)| u32::try_from(index).expect("index"))
            .collect::<Vec<_>>();
        assert!(!lines.is_empty());
        let selection = vec![LineSelection {
            hunk_id: staged_hunk.id.clone(),
            lines,
        }];
        let outcome = repo
            .decide_lines(
                &path("README.md"),
                true,
                HunkDecision::Unstage,
                &selection,
                Some(&staged_row.base_sha256),
            )
            .expect("unstage the staged range");
        assert!(outcome.applied);
        let after = index_text(&temp, "README.md");
        assert!(!after.contains("changed a"), "index: {after:?}");
        assert_eq!(after, "line 1\nline 2\nline 3\n");
        // ...and the work tree still has both lines: they are unstaged, not reverted.
        assert!(
            std::fs::read_to_string(root.join("README.md"))
                .expect("read")
                .contains("changed a\nchanged b")
        );
    }

    #[test]
    fn discard_only_the_selected_line_in_a_mixed_hunk() {
        let temp = init_repo();
        let root = temp.path();
        long_readme(root);
        let mut text = String::new();
        for index in 1..=80 {
            if index == 2 {
                text.push_str("line 2 changed\n");
            } else if index == 3 {
                text.push_str("line 3 changed\n");
            } else {
                text.push_str(&format!("line {index}\n"));
            }
        }
        std::fs::write(root.join("README.md"), &text).expect("write");
        let repo = repo(&temp);
        let listing = repo.hunks().expect("hunks");
        let row = side_row(&listing, "README.md", false);
        let hunk = &row.hunks[0];
        let removed = selected(hunk, HunkLineKind::Removed, "line 2");
        let selection = vec![LineSelection {
            hunk_id: hunk.id.clone(),
            lines: removed,
        }];
        repo.decide_lines(
            &path("README.md"),
            false,
            HunkDecision::Discard,
            &selection,
            Some(&row.base_sha256),
        )
        .expect("discard one line");
        let content = std::fs::read_to_string(root.join("README.md")).expect("read");
        assert!(content.contains("line 2\n"), "line 2 reverted: {content:?}");
        assert!(
            content.contains("line 3 changed"),
            "the adjacent unselected change survives: {content:?}"
        );
    }

    #[test]
    fn crlf_line_staging_preserves_the_crlf_bytes() {
        let temp = init_repo();
        let root = temp.path();
        std::fs::write(root.join("README.md"), "a\r\nb\r\nc\r\nd\r\n").expect("write crlf");
        git(root, &["add", "--", "README.md"]);
        git(root, &["commit", "-qm", "crlf"]);
        std::fs::write(root.join("README.md"), "a\r\nB\r\nc\r\nD\r\n").expect("write crlf edit");
        let repo = repo(&temp);
        let listing = repo.hunks().expect("hunks");
        let row = side_row(&listing, "README.md", false);
        let hunk = &row.hunks[0];
        let lines = selected(hunk, HunkLineKind::Added, "B\r");
        let selection = vec![LineSelection {
            hunk_id: hunk.id.clone(),
            lines,
        }];
        repo.decide_lines(
            &path("README.md"),
            false,
            HunkDecision::Stage,
            &selection,
            Some(&row.base_sha256),
        )
        .expect("stage one CRLF line");
        // Only the B replacement was staged; the old b line and the unselected D change remain.
        let staged = index_text(&temp, "README.md");
        assert_eq!(staged, "a\r\nb\r\nB\r\nc\r\nd\r\n");
        assert!(
            !staged.contains("D\r"),
            "the other change is unstaged: {staged:?}"
        );
    }

    #[test]
    fn a_file_without_a_trailing_newline_can_be_staged_line_by_line() {
        let temp = init_repo();
        let root = temp.path();
        std::fs::write(root.join("README.md"), "b").expect("write no-newline");
        git(root, &["add", "--", "README.md"]);
        git(root, &["commit", "-qm", "no newline"]);
        std::fs::write(root.join("README.md"), "b2").expect("write no-newline edit");
        let repo = repo(&temp);
        let listing = repo.hunks().expect("hunks");
        let row = side_row(&listing, "README.md", false);
        let hunk = &row.hunks[0];
        assert!(hunk.lines.iter().any(|line| line.no_newline));
        // Selecting only the added line cannot keep the old line's missing newline: it is refused.
        let only_added = vec![LineSelection {
            hunk_id: hunk.id.clone(),
            lines: selected(hunk, HunkLineKind::Added, "b2"),
        }];
        let refusal = repo
            .decide_lines(
                &path("README.md"),
                false,
                HunkDecision::Stage,
                &only_added,
                Some(&row.base_sha256),
            )
            .expect_err("partial no-newline replacement");
        assert_eq!(refusal.kind(), GitErrorKind::InvalidHunkDecision);
        // Selecting the whole replacement (the removed line too) stages it exactly.
        let mut lines = selected(hunk, HunkLineKind::Removed, "b");
        lines.extend(selected(hunk, HunkLineKind::Added, "b2"));
        let selection = vec![LineSelection {
            hunk_id: hunk.id.clone(),
            lines,
        }];
        repo.decide_lines(
            &path("README.md"),
            false,
            HunkDecision::Stage,
            &selection,
            Some(&row.base_sha256),
        )
        .expect("stage the replacement");
        assert_eq!(index_text(&temp, "README.md"), "b2");
    }

    #[test]
    fn binary_and_stale_line_decisions_are_typed_refusals() {
        let temp = init_repo();
        let root = temp.path();
        std::fs::write(root.join("image.bin"), [0_u8, 1, 2, 3]).expect("binary");
        git(root, &["add", "--", "image.bin"]);
        git(root, &["commit", "-qm", "binary"]);
        std::fs::write(root.join("image.bin"), [0_u8, 9, 9, 9]).expect("binary edit");
        std::fs::write(root.join("README.md"), "line 1\nline 2 changed\nline 3\n").expect("write");
        let repo = repo(&temp);
        let listing = repo.hunks().expect("hunks");
        let readme = side_row(&listing, "README.md", false);
        let binary_row = side_row(&listing, "image.bin", false);
        let selection = vec![LineSelection {
            hunk_id: readme.hunks[0].id.clone(),
            lines: selected(&readme.hunks[0], HunkLineKind::Added, "line 2 changed"),
        }];
        let binary = repo
            .decide_lines(
                &path("image.bin"),
                false,
                HunkDecision::Stage,
                &selection,
                None,
            )
            .expect_err("binary refusal");
        assert_eq!(binary.kind(), GitErrorKind::BinaryFile);
        assert!(binary_row.binary);
        let stale_digest = FileDigest::parse(&"a".repeat(64)).expect("digest");
        let stale = repo
            .decide_lines(
                &path("README.md"),
                false,
                HunkDecision::Stage,
                &selection,
                Some(&stale_digest),
            )
            .expect_err("stale refusal");
        assert_eq!(stale.kind(), GitErrorKind::Stale);
        // An unsafe path never reaches git.
        assert!(RepoPath::parse("../outside").is_err());
        // A context line is not selectable.
        let context_index = readme.hunks[0]
            .lines
            .iter()
            .position(|line| line.kind == HunkLineKind::Context)
            .expect("context line");
        let context = vec![LineSelection {
            hunk_id: readme.hunks[0].id.clone(),
            lines: vec![u32::try_from(context_index).expect("index")],
        }];
        let refused = repo
            .decide_lines(
                &path("README.md"),
                false,
                HunkDecision::Stage,
                &context,
                None,
            )
            .expect_err("context line");
        assert_eq!(refused.kind(), GitErrorKind::InvalidHunkDecision);
    }

    #[test]
    fn read_text_refuses_binary_and_oversized_outline_inputs() {
        let temp = init_repo();
        let root = temp.path();
        std::fs::write(root.join("README.md"), "line 1\nline 2\n").expect("write");
        git(root, &["add", "--", "README.md"]);
        git(root, &["commit", "-qm", "readme"]);
        let repo = repo(&temp);
        assert_eq!(
            repo.read_text(&path("README.md")).expect("text"),
            "line 1\nline 2\n"
        );
        std::fs::write(root.join("bin.dat"), [0_u8, 1, 2]).expect("binary");
        let binary = repo.read_text(&path("bin.dat")).expect_err("binary");
        assert_eq!(binary.kind(), GitErrorKind::BinaryFile);
        let large = vec![b'a'; usize::try_from(OUTLINE_MAX_BYTES + 1).expect("fits")];
        std::fs::write(root.join("big.txt"), &large).expect("large");
        let oversized = repo.read_text(&path("big.txt")).expect_err("oversized");
        assert_eq!(oversized.kind(), GitErrorKind::PatchTooLarge);
    }

    #[test]
    fn file_info_splits_the_sides_and_sniffs_the_encoding() {
        let temp = init_repo();
        let root = temp.path();
        std::fs::write(root.join("README.md"), "line 1\nline 2 changed\nline 3\n").expect("write");
        let repo = repo(&temp);
        let info = repo.file_info(&path("README.md")).expect("info");
        assert_eq!(info.status, GitFileStatus::Modified);
        assert_eq!(info.size, 29);
        assert_eq!(info.encoding, FileEncoding::Utf8);
        assert!(!info.binary);
        assert!(!info.staged.changed);
        assert!(info.unstaged.changed);
        assert_eq!(info.unstaged.added, 1);
        assert_eq!(info.unstaged.removed, 1);
        // Stage it: the split flips.
        repo.stage(&[path("README.md")]).expect("stage");
        let info = repo.file_info(&path("README.md")).expect("info");
        assert!(info.staged.changed);
        assert!(!info.unstaged.changed);
        assert_eq!(info.staged.added, 1);
        assert_eq!(info.staged.removed, 1);
        // A deleted work-tree file has no bytes to sniff.
        std::fs::remove_file(root.join("README.md")).expect("delete");
        let info = repo.file_info(&path("README.md")).expect("deleted info");
        assert_eq!(info.size, 0);
        assert_eq!(info.encoding, FileEncoding::Absent);
        // A binary file reports git's verdict and the byte sniff.
        std::fs::write(root.join("image.bin"), [0_u8, 1, 2]).expect("binary");
        git(root, &["add", "--", "image.bin"]);
        git(root, &["commit", "-qm", "binary"]);
        std::fs::write(root.join("image.bin"), [0_u8, 9, 9]).expect("binary edit");
        let info = repo.file_info(&path("image.bin")).expect("binary info");
        assert!(info.binary);
        assert_eq!(info.encoding, FileEncoding::Binary);
        let missing = repo
            .file_info(&path("src/lib.rs"))
            .expect_err("clean file has no inspector");
        assert_eq!(missing.kind(), GitErrorKind::PathNotFound);
    }

    #[test]
    fn utf16_and_invalid_utf8_are_classified() {
        assert_eq!(
            classify_encoding(&[0xFF, 0xFE, 0x61, 0x00], false),
            FileEncoding::Utf16Le
        );
        assert_eq!(
            classify_encoding(&[0xFE, 0xFF, 0x00, 0x61], false),
            FileEncoding::Utf16Be
        );
        assert_eq!(classify_encoding(b"plain ascii", false), FileEncoding::Utf8);
        assert_eq!(
            classify_encoding(&[0x61, 0x00, 0x62], false),
            FileEncoding::Binary
        );
        assert_eq!(
            classify_encoding(&[0x61, 0xFF, 0x62], false),
            FileEncoding::Unknown
        );
        // A multi-byte scalar split at the sniff boundary is still UTF-8, not "unknown".
        let split = &"é".as_bytes()[..1];
        assert_eq!(classify_encoding(split, false), FileEncoding::Utf8);
    }
}
