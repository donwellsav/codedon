//! argv-only git for the SCM panel (phase B8.1).
//!
//! Every operation runs `git` as an **argument vector** (never a shell), with
//! `GIT_TERMINAL_PROMPT=0` and `GIT_PAGER=cat`, a 30 s wall clock, bounded output and a
//! repository-relative, confined, non-secret path set. There is no libgit2 and no working-tree
//! mutation that bypasses git's own index/ref machinery.
//!
//! The module is the engine's git domain layer: it returns plain typed values (no `codedon-api`
//! wire types, no HTTP) and the engine's `http/git.rs` maps them.
//!
//! Since the history/blame/remote gap phase it also owns **read-only history** (the graph page, a
//! commit's changed files, and one file at a commit), **blame** (`--porcelain`, parsed into rows)
//! and the **network verbs** fetch/pull/push — always argv-only, with `GIT_TERMINAL_PROMPT=0`, no
//! force push, a 120 s clock and typed refusals for "no remote", "no upstream", "detached HEAD",
//! authentication failure, divergence and a rejected non-fast-forward push. Clone stays the
//! repository-level route (`/v1/repos`); this module never clones. Remote stdout/stderr is
//! captured for the step result with embedded URL credentials redacted.
//!
//! Since the remote-jobs/branches gap phase the network verbs also expose a **plan**
//! ([`GitRepo::remote_plan`]): the same preflight and argv the durable B3 job submits, with the
//! failure classifier ([`classify_remote_failure`]) and the log parsers shared by the synchronous
//! path and the settled-job result. It also owns **branch management** — list local and
//! remote-tracking rows with their drift ([`GitRepo::branches`]), create/rename/delete
//! ([`GitRepo::create_branch`], [`GitRepo::rename_branch`], [`GitRepo::delete_branch`],
//! [`GitRepo::delete_remote_branch`]) and upstream set/unset ([`GitRepo::set_upstream`]) — always
//! with the safe git form (`branch -d`, never `-D`) and typed refusals for a checked-out branch,
//! unmerged work, an existing/invalid name and a missing branch or upstream ref.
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
//! | history page | default 50, max 500 (one look-ahead row for `truncated`) | [`HISTORY_LIMIT_DEFAULT`] |
//! | blame rows | 5,000 | [`BLAME_LINES_MAX`] |
//! | commit changed files | 500 | [`COMMIT_FILES_MAX`] |
//! | file-at-a-commit bytes | 512 KiB | [`SHOW_MAX_BYTES`] |
//! | remote verb wall clock | 120 s (kill on expiry) | [`REMOTE_TIMEOUT`] |
//! | remote step lines kept | 200 | [`REMOTE_STEPS_MAX`] |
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
/// The default history page size.
pub const HISTORY_LIMIT_DEFAULT: u32 = 50;
/// The largest history page size.
pub const HISTORY_LIMIT_MAX: u32 = 500;
/// The blame row cap (one row per file line).
pub const BLAME_LINES_MAX: usize = 5_000;
/// The per-commit changed-file cap.
pub const COMMIT_FILES_MAX: usize = 500;
/// The largest file `show` returns (one file at one commit, read-only).
pub const SHOW_MAX_BYTES: usize = 512 * 1024;
/// The wall clock for one network verb (fetch/pull/push); the generic 30 s clock is too short for
/// a real remote, so the remote path gets its own 120 s budget.
pub const REMOTE_TIMEOUT: Duration = Duration::from_secs(120);
/// How many stdout/stderr lines a remote outcome keeps for the progress panel.
pub const REMOTE_STEPS_MAX: usize = 200;
/// The longest revision selector the read routes accept (a full object id is 40/64 hex chars).
pub const REVISION_MAX_CHARS: usize = 200;
/// The longest one-line summary a start/revert operation reports back (git's own output line).
pub const OPERATION_SUMMARY_MAX: usize = 500;
/// The remote-tracking branch row cap (the listing is name-sorted and cut at the cap).
pub const REMOTE_BRANCHES_MAX: usize = 200;
/// The local/remote tag row cap (each listing is name-sorted and cut at the cap).
pub const TAGS_MAX: usize = 500;
/// The longest tag name accepted (a superset of `git check-ref-format`'s practical limit).
pub const TAG_NAME_MAX_CHARS: usize = 200;
/// The longest tag message accepted (Unicode scalar values).
pub const TAG_MESSAGE_MAX_CHARS: usize = 20_000;
/// The worktree row cap.
pub const WORKTREES_MAX: usize = 100;
/// The longest worktree path string accepted.
pub const WORKTREE_PATH_MAX_CHARS: usize = 4_096;
/// The submodule row cap (one row per `.gitmodules` entry).
pub const SUBMODULES_MAX: usize = 500;
/// How many submodules get an individual `status --porcelain` dirty probe per listing.
pub const SUBMODULE_DIRTY_MAX: usize = 50;
/// The submodule action output line cap.
pub const SUBMODULE_LINES_MAX: usize = 200;
/// The commit-to-commit file-list cap.
pub const COMPARE_FILES_MAX: usize = 1_000;

/// The conflicted-file listing cap (one row per unmerged path).
pub const CONFLICT_FILES_MAX: usize = 500;
/// The largest single stage blob or work-tree copy the conflict editor will edit. A merge conflict
/// bigger than this stays resolvable with git and the terminal, never by a partial read here.
pub const CONFLICT_SIDE_MAX_BYTES: u64 = 512 * 1024;
/// The aggregate cap over base/ours/theirs and the work-tree copy of one conflicted file.
pub const CONFLICT_TOTAL_MAX_BYTES: u64 = 1024 * 1024;
/// The largest resolution text accepted (the same 1 MiB cap as the ordinary file write).
pub const CONFLICT_RESOLUTION_MAX_BYTES: usize = 1024 * 1024;
/// The conflict-region cap for one file (a file with more marker blocks is refused, not cut).
pub const CONFLICT_REGIONS_MAX: usize = 5_000;
/// Git's default conflict-marker length (the standard seven characters).
pub const CONFLICT_MARKER_SIZE_DEFAULT: u16 = 7;
/// The largest `conflict-marker-size` attribute value this parser will honour. A longer marker is a
/// whole-file conflict with a stated reason rather than an unbounded scan.
pub const CONFLICT_MARKER_SIZE_MAX: u16 = 1_024;
/// The environment every network verb runs with: prompt-free, pane-free and locale-stable. The
/// jobs path copies this into the durable job's environment (names are persisted, values are not).
pub const NETWORK_ENV: &[(&str, &str)] = &[
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GCM_INTERACTIVE", "never"),
    ("LC_ALL", "C"),
    ("GIT_PAGER", "cat"),
];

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
    /// The repository has no configured remote at all.
    NoRemote,
    /// The current branch has no upstream configured (or the named remote branch is absent).
    NoUpstream,
    /// The operation needs a branch but HEAD is detached.
    DetachedHead,
    /// The remote refused authentication (no credential prompt is possible).
    AuthFailed,
    /// The local and remote histories diverged; nothing was merged or pushed.
    Diverged,
    /// A push would not be a fast-forward; it is never forced.
    NonFastForward,
    /// The remote rejected the operation (protected branch, hook, stale ref, …).
    RemoteRejected,
    /// A revision selector is not a valid, bounded revision string.
    InvalidRevision,
    /// A remote name is not a valid configured remote name.
    InvalidRemote,
    /// The named branch (or remote-tracking branch) does not exist.
    BranchNotFound,
    /// The branch name is already taken by another branch.
    BranchExists,
    /// The branch is checked out, so it cannot be deleted (the current branch is protected).
    BranchCheckedOut,
    /// The branch has commits not merged into its upstream/HEAD; deletion is never forced.
    BranchNotMerged,
    /// A tag name is not valid.
    InvalidTag,
    /// The tag name is already taken.
    TagExists,
    /// The named tag does not exist locally.
    TagNotFound,
    /// A worktree path is not a valid, confined absolute path, or the request is malformed.
    InvalidWorktreePath,
    /// The worktree path already exists (as a directory or a registered worktree).
    WorktreeExists,
    /// No registered worktree has that path.
    WorktreeNotFound,
    /// The worktree is locked; it is never removed behind the lock's back.
    WorktreeLocked,
    /// The worktree has uncommitted changes; removal is never forced.
    WorktreeDirty,
    /// The worktree is the current (or main) worktree; it cannot be removed.
    WorktreeCurrent,
    /// The repository has no `.gitmodules`, so it has no submodules to manage.
    SubmoduleUnavailable,
    /// The named submodule is not declared in `.gitmodules`.
    SubmoduleNotFound,
    /// No merge, rebase or cherry-pick is in progress, so there is nothing to abort or continue.
    NoOperationInProgress,
    /// A different operation is in progress than the one the request names.
    OperationMismatch,
    /// The path is not an unmerged (conflicted) index entry.
    NotConflicted,
    /// The work-tree copy's conflict markers are malformed or nested; nothing is guessed.
    ConflictMarkers,
    /// Conflicted files remain unmerged, so the operation cannot be continued yet.
    ConflictUnresolved,
    /// The conflict is a kind this editor does not edit (symlink, submodule, deleted work tree).
    ConflictUnsupported,
    /// A stage blob, work-tree copy or resolution exceeds the conflict editor's byte caps.
    ConflictTooLarge,
}

impl GitError {
    /// A typed `invalid_request` refusal (the engine's branch delete needs one for a malformed
    /// remote-tracking name before it asks git anything).
    #[must_use]
    pub fn invalid_request(message: impl Into<String>) -> Self {
        Self::new(GitErrorKind::InvalidRequest, message)
    }

    /// A stale refusal for a work-tree digest the client sent as `base_sha256` (the conflict
    /// editor's save guard: the file changed since the resolution was composed).
    #[must_use]
    pub fn stale_worktree(path: &str, expected: &FileDigest, current: Option<&FileDigest>) -> Self {
        Self::stale(path, Some(expected), current)
    }

    /// A typed conflict-size refusal for a resolution the client composed.
    #[must_use]
    pub fn conflict_too_large(path: &str, message: impl Into<String>) -> Self {
        Self::new(GitErrorKind::ConflictTooLarge, message).with_path(path)
    }

    /// A typed conflict-unsupported refusal for a conflict this editor cannot resolve.
    #[must_use]
    pub fn conflict_unsupported(path: &str, message: impl Into<String>) -> Self {
        Self::new(GitErrorKind::ConflictUnsupported, message).with_path(path)
    }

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

    /// Stderr as lossy UTF-8, trimmed (the progress lines of a network verb).
    #[must_use]
    pub fn stderr_text(&self) -> String {
        String::from_utf8_lossy(&self.stderr).trim().to_string()
    }
}

/// The upstream of the checked-out branch.
#[derive(Debug, Clone, PartialEq, Eq)]
struct UpstreamRef {
    /// The remote name.
    remote: String,
    /// The remote branch name.
    branch: String,
    /// The remote-tracking ref (`origin/main`).
    refname: String,
}

/// The changed-file list of one commit, with its cap flag.
struct CommitFiles {
    files: Vec<CommitFile>,
    truncated: bool,
}

/// Parse `git blame --porcelain` into rows.
struct BlameParse {
    lines: Vec<BlameLine>,
    total_lines: u32,
    truncated: bool,
    binary: bool,
}

#[derive(Default)]
struct BlameMeta {
    author: String,
    author_time: String,
    summary: String,
}

fn parse_blame(raw: &[u8]) -> BlameParse {
    let text = String::from_utf8_lossy(raw);
    let mut metadata: BTreeMap<String, BlameMeta> = BTreeMap::new();
    let mut lines: Vec<BlameLine> = Vec::new();
    let mut pending: Option<(String, u32)> = None;
    let mut boundary = false;
    let mut binary = false;
    let mut truncated = false;
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            continue;
        }
        if let Some(content) = line.strip_prefix('\t') {
            if content.contains('\0') {
                binary = true;
            }
            let Some((sha, number)) = pending.take() else {
                continue;
            };
            if lines.len() >= BLAME_LINES_MAX {
                truncated = true;
                boundary = false;
                continue;
            }
            let meta = metadata.entry(sha.clone()).or_default();
            lines.push(BlameLine {
                line: number,
                commit: sha.clone(),
                short: sha.chars().take(7).collect(),
                author: meta.author.clone(),
                author_time: meta.author_time.clone(),
                summary: meta.summary.clone(),
                boundary,
            });
            boundary = false;
            continue;
        }
        if line == "boundary" {
            boundary = true;
            continue;
        }
        let mut parts = line.splitn(2, ' ');
        let first = parts.next().unwrap_or_default();
        let rest = parts.next().unwrap_or_default();
        if first.len() >= 7
            && first.len() <= 64
            && first.bytes().all(|byte| byte.is_ascii_hexdigit())
            && let Ok(number) = rest.split(' ').next().unwrap_or_default().parse::<u32>()
        {
            pending = Some((first.to_string(), number));
            boundary = false;
            continue;
        }
        let Some((sha, _)) = pending.as_ref() else {
            continue;
        };
        let meta = metadata.entry(sha.clone()).or_default();
        match first {
            "author" => meta.author = rest.to_string(),
            "author-time" => meta.author_time = epoch_to_rfc3339(rest),
            "summary" => meta.summary = rest.to_string(),
            _ => {}
        }
    }
    let total_lines = lines.last().map_or(0, |line| line.line);
    BlameParse {
        lines,
        total_lines,
        truncated,
        binary,
    }
}

/// Parse the history log records into rows (lanes are computed afterwards).
fn parse_history(raw: &[u8]) -> Vec<HistoryCommit> {
    let text = String::from_utf8_lossy(raw);
    let mut commits: Vec<HistoryCommit> = Vec::new();
    for record in text.split('\u{1e}') {
        let record = record.trim_matches(['\r', '\n']);
        if record.is_empty() {
            continue;
        }
        let parts: Vec<&str> = record.split('\u{1f}').collect();
        if parts.len() < 8 {
            continue;
        }
        let subject = parts[7..].join("\u{1f}");
        commits.push(HistoryCommit {
            sha: parts[0].to_string(),
            short: parts[1].to_string(),
            parents: split_words(parts[2]),
            refs: split_refs(parts[6]),
            author: parts[3].to_string(),
            author_email: parts[4].to_string(),
            author_time: epoch_to_rfc3339(parts[5]),
            subject,
            lane: 0,
        });
    }
    commits
}

/// Compute the stable lanes and parent edges for a newest-first page.
fn graph_lanes(commits: &mut [HistoryCommit]) -> (Vec<HistoryEdge>, u32) {
    let mut lanes: Vec<Option<String>> = Vec::new();
    for commit in commits.iter_mut() {
        let lane = lanes
            .iter()
            .position(|slot| slot.as_deref() == Some(commit.sha.as_str()))
            .or_else(|| lanes.iter().position(Option::is_none))
            .unwrap_or_else(|| {
                lanes.push(None);
                lanes.len() - 1
            });
        commit.lane = u32::try_from(lane).unwrap_or(u32::MAX);
        lanes[lane] = commit.parents.first().cloned();
        for parent in commit.parents.iter().skip(1) {
            if lanes
                .iter()
                .any(|slot| slot.as_deref() == Some(parent.as_str()))
            {
                continue;
            }
            let slot = lanes.iter().position(Option::is_none).unwrap_or_else(|| {
                lanes.push(None);
                lanes.len() - 1
            });
            lanes[slot] = Some(parent.clone());
        }
        while lanes.last().is_some_and(Option::is_none) {
            lanes.pop();
        }
    }
    let index: BTreeMap<&str, u32> = commits
        .iter()
        .enumerate()
        .map(|(row, commit)| (commit.sha.as_str(), u32::try_from(row).unwrap_or(u32::MAX)))
        .collect();
    let mut edges = Vec::new();
    for (row, commit) in commits.iter().enumerate() {
        let from = u32::try_from(row).unwrap_or(u32::MAX);
        for parent in &commit.parents {
            edges.push(HistoryEdge {
                from,
                to: index.get(parent.as_str()).copied(),
            });
        }
    }
    (edges, u32::try_from(lanes.len()).unwrap_or(u32::MAX))
}

/// Parse `git show --numstat -z` into `path -> (added, removed)` (`None` means binary).
fn parse_numstat(raw: &[u8]) -> BTreeMap<String, (Option<u32>, Option<u32>)> {
    let text = String::from_utf8_lossy(raw);
    let mut stats: BTreeMap<String, (Option<u32>, Option<u32>)> = BTreeMap::new();
    for line in text.split('\0') {
        let line = line.trim_matches(['\r', '\n']);
        if line.is_empty() {
            continue;
        }
        let Some((added, rest)) = line.split_once('\t') else {
            continue;
        };
        let Some((removed, path)) = rest.split_once('\t') else {
            continue;
        };
        let parse = |value: &str| value.parse::<u32>().ok();
        stats.insert(path.to_string(), (parse(added), parse(removed)));
    }
    stats
}

/// Parse `git show --name-status -z` into changed files (zipped with the numstat rows).
fn parse_commit_name_status(
    raw: &[u8],
    stats: &BTreeMap<String, (Option<u32>, Option<u32>)>,
) -> CommitFiles {
    let text = String::from_utf8_lossy(raw);
    let fields: Vec<&str> = text.split('\0').collect();
    let mut files: Vec<CommitFile> = Vec::new();
    let mut truncated = false;
    let mut index = 0;
    while index < fields.len() {
        let status_field = fields[index].trim_matches(['\r', '\n']);
        index += 1;
        if status_field.is_empty() {
            continue;
        }
        let status = status_from_code(status_field);
        let renamed = matches!(status, GitFileStatus::Renamed | GitFileStatus::Copied);
        let Some(first_path) = fields
            .get(index)
            .map(|path| path.trim_matches(['\r', '\n']))
        else {
            break;
        };
        index += 1;
        let (path, old_path) = if renamed {
            let Some(new_path) = fields.get(index) else {
                break;
            };
            index += 1;
            (new_path.to_string(), Some(first_path.to_string()))
        } else {
            (first_path.to_string(), None)
        };
        if files.len() >= COMMIT_FILES_MAX {
            truncated = true;
            continue;
        }
        let (added, removed) = stats.get(&path).copied().unwrap_or((Some(0), Some(0)));
        files.push(CommitFile {
            path,
            old_path,
            status,
            added,
            removed,
            binary: added.is_none() || removed.is_none(),
        });
    }
    CommitFiles { files, truncated }
}

fn status_from_code(code: &str) -> GitFileStatus {
    match code.bytes().next() {
        Some(b'A') => GitFileStatus::Added,
        Some(b'M') => GitFileStatus::Modified,
        Some(b'D') => GitFileStatus::Deleted,
        Some(b'R') => GitFileStatus::Renamed,
        Some(b'C') => GitFileStatus::Copied,
        Some(b'T') => GitFileStatus::TypeChanged,
        Some(b'U') => GitFileStatus::Unmerged,
        _ => GitFileStatus::Unknown,
    }
}

fn split_words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

/// Split git's `%D` decoration string into ref labels.
fn split_refs(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

/// An epoch-seconds string as the canonical RFC 3339 UTC form.
fn epoch_to_rfc3339(text: &str) -> String {
    let trimmed = text.trim();
    let Ok(seconds) = trimmed.parse::<i64>() else {
        return String::new();
    };
    match codedon_model::Timestamp::from_unix_seconds(seconds) {
        Ok(timestamp) => timestamp.to_string(),
        Err(_) => String::new(),
    }
}

/// Bound one remote verb's output into progress lines, credential-redacted.
fn push_remote_steps(
    steps: &mut Vec<RemoteStep>,
    truncated: &mut bool,
    stage: &str,
    output: &GitOutput,
) {
    for text in [
        String::from_utf8_lossy(&output.stdout).to_string(),
        output.stderr_text(),
    ] {
        for line in text.lines() {
            let line = redact_credentials(line.trim());
            if line.is_empty() {
                continue;
            }
            if steps.len() >= REMOTE_STEPS_MAX {
                *truncated = true;
                continue;
            }
            let mut bounded: String = line.chars().take(4_000).collect();
            if line.chars().count() > 4_000 {
                bounded.push('…');
            }
            steps.push(RemoteStep {
                stage: stage.to_string(),
                line: bounded,
            });
        }
    }
}

/// Remove URL userinfo and credential query values from one line of git output.
///
/// Public so the engine's durable-job path can scrub a captured job log with the same policy the
/// synchronous remote path uses; credentials are never returned or logged.
#[must_use]
pub fn redact_credentials(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    for (index, token) in text.split(' ').enumerate() {
        if index > 0 {
            result.push(' ');
        }
        result.push_str(&redact_token(token));
    }
    result
}

fn redact_token(token: &str) -> String {
    let mut out = token.to_string();
    if let Some(scheme_end) = out.find("://") {
        let rest_start = scheme_end + 3;
        let rest = &out[rest_start..];
        let path_start = rest.find('/').unwrap_or(rest.len());
        if let Some(at) = rest[..path_start].rfind('@') {
            out.replace_range(rest_start..rest_start + at, "***");
        }
        if let Some(query) = out.find('?') {
            let mut redacted = String::with_capacity(out.len());
            redacted.push_str(&out[..query]);
            let credentials = [
                "token",
                "access_token",
                "private_token",
                "password",
                "passwd",
                "key",
                "auth",
                "secret",
            ];
            for (index, part) in out[query..].trim_start_matches('?').split('&').enumerate() {
                redacted.push(if index == 0 { '?' } else { '&' });
                if let Some((name, _)) = part.split_once('=')
                    && credentials
                        .iter()
                        .any(|needle| name.eq_ignore_ascii_case(needle))
                {
                    redacted.push_str(name);
                    redacted.push_str("=***");
                } else {
                    redacted.push_str(part);
                }
            }
            out = redacted;
        }
    }
    out
}

/// A remote URL reduced to scheme+host+path (never userinfo, never a query).
fn display_url(url: &str) -> String {
    let trimmed = url.trim();
    if let Some(scheme_end) = trimmed.find("://") {
        let rest_start = scheme_end + 3;
        let rest = &trimmed[rest_start..];
        let authority_end = rest.find('/').unwrap_or(rest.len());
        let host = match rest[..authority_end].rfind('@') {
            Some(at) => &rest[at + 1..authority_end],
            None => &rest[..authority_end],
        };
        let path = &rest[authority_end..];
        let path = path.split('?').next().unwrap_or(path);
        format!("{}{host}{path}", &trimmed[..rest_start])
    } else {
        trimmed.split('?').next().unwrap_or(trimmed).to_string()
    }
}

fn valid_remote_name(name: &str) -> bool {
    let chars: Vec<char> = name.chars().collect();
    if chars.is_empty() || chars.len() > 100 || chars[0] == '-' {
        return false;
    }
    chars
        .iter()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
}

/// Validate a revision selector: no option-looking value, no range or path syntax.
fn validate_revision(rev: &str) -> Result<(), GitError> {
    let invalid = || {
        GitError::new(
            GitErrorKind::InvalidRevision,
            "revisions may use [A-Za-z0-9._/~^@{}], start with a letter or digit, and may not contain '..', ':' or whitespace",
        )
    };
    let rev = rev.trim();
    if rev.is_empty() || rev.chars().count() > REVISION_MAX_CHARS {
        return Err(invalid());
    }
    if !rev
        .chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_alphanumeric())
    {
        return Err(invalid());
    }
    if rev.contains("..") || rev.contains(':') || rev.contains(char::is_whitespace) {
        return Err(invalid());
    }
    if !rev.chars().all(|ch| {
        ch.is_ascii_alphanumeric()
            || matches!(ch, '.' | '_' | '/' | '-' | '~' | '^' | '@' | '{' | '}')
    }) {
        return Err(invalid());
    }
    Ok(())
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

/// One file in a commit-to-commit comparison.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitCommitCompareFile {
    /// The current path.
    pub path: String,
    /// The old path for a rename/copy.
    pub old_path: Option<String>,
    /// The change kind.
    pub status: GitFileStatus,
}

/// A bounded commit-to-commit diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitCommitCompare {
    /// The requested base revision.
    pub from: String,
    /// The requested target revision.
    pub to: String,
    /// The changed files, path-sorted by git.
    pub files: Vec<GitCommitCompareFile>,
    /// True when the file cap cut the list.
    pub files_truncated: bool,
    /// The combined unified patch (capped at [`PATCH_MAX_BYTES`]).
    pub patch: String,
    /// True when the patch was cut at the cap.
    pub truncated: bool,
    /// The returned patch byte count.
    pub bytes: usize,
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
    /// The configured upstream ref (`origin/main`), when one is set.
    pub upstream: Option<String>,
    /// Commits ahead of the upstream.
    pub ahead: u32,
    /// Commits behind the upstream.
    pub behind: u32,
    /// True for the checked-out branch.
    pub current: bool,
}

/// One remote-tracking branch row (`origin/main`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitRemoteBranch {
    /// The short remote-tracking ref name (`origin/main`).
    pub name: String,
    /// The remote it belongs to.
    pub remote: String,
    /// The branch name on the remote.
    pub branch: String,
    /// Commits the local branch of the same name is ahead of this ref (0 when there is no local
    /// branch or it does not track this ref).
    pub ahead: u32,
    /// Commits the local branch of the same name is behind this ref.
    pub behind: u32,
}

/// The branch listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitBranches {
    /// The checked-out branch (`None` on a detached HEAD).
    pub current: Option<String>,
    /// The local branches.
    pub locals: Vec<GitBranch>,
    /// The remote-tracking branches, name-sorted and bounded by [`REMOTE_BRANCHES_MAX`].
    pub remotes: Vec<GitRemoteBranch>,
}

/// The outcome of one local-branch mutation (create/rename/delete).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchMutationOutcome {
    /// The branch the operation produced (the new name for a create/rename, the removed name for a
    /// delete).
    pub branch: String,
    /// The checked-out branch after the mutation (`None` on a detached HEAD).
    pub current: Option<String>,
}

/// The outcome of one upstream mutation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpstreamOutcome {
    /// The branch whose upstream changed.
    pub branch: String,
    /// The new upstream ref, or `None` after an unset.
    pub upstream: Option<String>,
    /// The checked-out branch.
    pub current: Option<String>,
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

/// One blamed line: the commit that last touched it, in file order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlameLine {
    /// The one-based line number in the file being blamed.
    pub line: u32,
    /// The full object id (`000…0` for a line not yet committed).
    pub commit: String,
    /// The abbreviated object id.
    pub short: String,
    /// The author name (`Not Committed Yet` for a work-tree line).
    pub author: String,
    /// The author time, RFC 3339 UTC.
    pub author_time: String,
    /// The commit subject.
    pub summary: String,
    /// True for a boundary commit (git's own marking: the history was cut here).
    pub boundary: bool,
}

/// `git blame --porcelain` parsed into bounded rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitBlame {
    /// The blamed path.
    pub path: RepoPath,
    /// The revision blamed (`None` means the work tree through HEAD).
    pub rev: Option<String>,
    /// The rows, in file order.
    pub lines: Vec<BlameLine>,
    /// The file's total line count.
    pub total_lines: u32,
    /// True when [`BLAME_LINES_MAX`] cut the rows.
    pub truncated: bool,
    /// True when git refused because the file is binary (there are no text lines to blame).
    pub binary: bool,
}

/// One row of the history page, with its computed graph lane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryCommit {
    /// The full object id.
    pub sha: String,
    /// The abbreviated object id.
    pub short: String,
    /// The parent object ids, in git's order (the first is the first parent).
    pub parents: Vec<String>,
    /// The decorations (`HEAD -> main`, `origin/main`, `tag: v1`, …), already split.
    pub refs: Vec<String>,
    /// The author name.
    pub author: String,
    /// The author email.
    pub author_email: String,
    /// The author time, RFC 3339 UTC.
    pub author_time: String,
    /// The subject line.
    pub subject: String,
    /// The graph lane this row occupies (0 = the left-most lane; stable down the page).
    pub lane: u32,
}

/// One parent edge in the drawn graph. `to` is `None` when the parent is outside the page (the
/// page was cut or the history was simplified by a path filter).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistoryEdge {
    /// The index of the child row.
    pub from: u32,
    /// The index of the parent row, when it is on this page.
    pub to: Option<u32>,
}

/// The bounded history page plus its computed graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHistory {
    /// The checked-out branch (`None` on a detached HEAD).
    pub branch: Option<String>,
    /// The path the page was filtered to, when one was asked for.
    pub path: Option<RepoPath>,
    /// The rows, newest first.
    pub commits: Vec<HistoryCommit>,
    /// The parent edges between rows.
    pub edges: Vec<HistoryEdge>,
    /// The lane count the rows use (at least 1 when there are rows).
    pub lanes: u32,
    /// True when the page was cut (another commit exists beyond the page).
    pub truncated: bool,
}

/// One file changed by a commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitFile {
    /// The path after the commit.
    pub path: String,
    /// The path before the commit (for a rename/copy).
    pub old_path: Option<String>,
    /// The change kind.
    pub status: GitFileStatus,
    /// Added lines (`None` for a binary patch).
    pub added: Option<u32>,
    /// Removed lines (`None` for a binary patch).
    pub removed: Option<u32>,
    /// True for a binary patch.
    pub binary: bool,
}

/// One commit's detail: identity, parents, decorations, body and changed files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitCommitDetail {
    /// The full object id.
    pub sha: String,
    /// The abbreviated object id.
    pub short: String,
    /// The parent object ids.
    pub parents: Vec<String>,
    /// The decorations, already split.
    pub refs: Vec<String>,
    /// The author name.
    pub author: String,
    /// The author email.
    pub author_email: String,
    /// The author time, RFC 3339 UTC.
    pub author_time: String,
    /// The subject line.
    pub subject: String,
    /// The message body after the subject (may be empty).
    pub body: String,
    /// The changed files.
    pub files: Vec<CommitFile>,
    /// True when [`COMMIT_FILES_MAX`] cut the file list.
    pub files_truncated: bool,
}

/// One file's content at one commit (read-only history browsing).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitFileAtCommit {
    /// The commit.
    pub sha: String,
    /// The path at that commit.
    pub path: RepoPath,
    /// The text content (UTF-8 only).
    pub text: String,
    /// True when [`SHOW_MAX_BYTES`] cut the content.
    pub truncated: bool,
    /// True when the blob is binary.
    pub binary: bool,
}

/// One configured remote with its URL host (the URL is reduced to a scheme+host, never a
/// credential-bearing URL).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteEntry {
    /// The remote name (`origin`).
    pub name: String,
    /// The display URL: scheme and host only, or the local path.
    pub url: String,
    /// The branch this remote is the upstream of, when one is configured.
    pub upstream: Option<String>,
    /// Commits ahead of the upstream.
    pub ahead: u32,
    /// Commits behind the upstream.
    pub behind: u32,
    /// The remote-tracking ref names this remote publishes (bounded).
    pub tracking: Vec<String>,
}

/// The remotes and the current branch's upstream state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitRemotes {
    /// The checked-out branch (`None` on a detached HEAD).
    pub current: Option<String>,
    /// The configured remotes.
    pub remotes: Vec<RemoteEntry>,
}

/// Which network verb to run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteOperation {
    /// Download objects and update the remote-tracking refs; the work tree is untouched.
    Fetch,
    /// Fetch, then fast-forward the current branch (never a merge commit, rebase or reset).
    Pull,
    /// Push the current branch (never forced).
    Push,
}

impl RemoteOperation {
    /// The wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fetch => "fetch",
            Self::Pull => "pull",
            Self::Push => "push",
        }
    }

    /// The `git.changed` event's operation label.
    #[must_use]
    pub const fn event_operation(self) -> &'static str {
        match self {
            Self::Fetch => "fetch",
            Self::Pull => "pull",
            Self::Push => "push",
        }
    }
}

impl RemoteOperation {
    /// Parse the wire word.
    pub fn parse(text: &str) -> Result<Self, GitError> {
        match text {
            "fetch" => Ok(Self::Fetch),
            "pull" => Ok(Self::Pull),
            "push" => Ok(Self::Push),
            other => Err(GitError::new(
                GitErrorKind::InvalidRequest,
                format!("operation must be \"fetch\", \"pull\" or \"push\", not {other:?}"),
            )),
        }
    }
}

/// One bounded progress/result line of a remote verb (`git`'s own line, credentials redacted).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteStep {
    /// A short label of the stage the line came from (`fetch`, `merge`, `push`).
    pub stage: String,
    /// The line itself (bounded to [`REMOTE_STEPS_MAX`] lines and 4,000 characters each).
    pub line: String,
}

/// The outcome of one remote verb.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteOutcome {
    /// The verb.
    pub operation: RemoteOperation,
    /// The remote name used.
    pub remote: String,
    /// The branch involved (`None` for a detached-HEAD fetch).
    pub branch: Option<String>,
    /// The commits ahead of the upstream before the operation.
    pub ahead: u32,
    /// The commits behind the upstream before the operation.
    pub behind: u32,
    /// True when the operation changed no ref (an up-to-date fetch/pull/push).
    pub up_to_date: bool,
    /// True when a ref moved (a pull updated the branch, a push updated the remote).
    pub updated: bool,
    /// The bounded progress/result lines.
    pub steps: Vec<RemoteStep>,
    /// True when more step lines were produced than [`REMOTE_STEPS_MAX`].
    pub steps_truncated: bool,
    /// How long the whole verb took, in milliseconds.
    pub duration_ms: u64,
}

/// The upstream drift of the checked-out branch against one remote, observed read-only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemotePosition {
    /// The checked-out branch (`None` on a detached HEAD).
    pub current: Option<String>,
    /// The upstream ref name, when the checked-out branch tracks this remote.
    pub upstream: Option<String>,
    /// Commits ahead of the upstream.
    pub ahead: u32,
    /// Commits behind the upstream.
    pub behind: u32,
}

/// One network verb resolved, validated and ready to run (the durable remote job's plan).
///
/// Everything here is discovered without touching the network: the remote, the upstream drift and
/// the exact argv. The engine submits [`RemotePlan::argv`] to the B3 runner with
/// [`network_env`]; a retry re-runs the same argv, so the remote rules are never re-implemented in
/// a retry path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemotePlan {
    /// The verb.
    pub operation: RemoteOperation,
    /// The resolved remote name.
    pub remote: String,
    /// The checked-out branch for a pull/push (`None` for a fetch).
    pub branch: Option<String>,
    /// The upstream ref name, when one is configured (`origin/main`).
    pub upstream: Option<String>,
    /// The commits ahead of the upstream before the operation.
    pub ahead: u32,
    /// The commits behind the upstream before the operation.
    pub behind: u32,
    /// The git argv after the program name (`fetch …`, `pull …`, `push …`), argv-only.
    pub argv: Vec<String>,
}

impl RemotePlan {
    /// The outcome flags of a **successful** run, derived from git's own output.
    #[must_use]
    pub fn progress(&self, output: &GitOutput) -> (bool, bool) {
        let stdout = output.stdout_text();
        let stderr = output.stderr_text();
        let combined = format!("{stdout}\n{stderr}").to_ascii_lowercase();
        match self.operation {
            RemoteOperation::Fetch => {
                let up_to_date =
                    stdout.trim().is_empty() && stderr.lines().all(|line| line.trim().is_empty());
                (up_to_date, !up_to_date)
            }
            RemoteOperation::Pull => {
                let up_to_date = combined.contains("already up to date")
                    || combined.contains("already up-to-date");
                (up_to_date, !up_to_date)
            }
            RemoteOperation::Push => {
                let up_to_date = self.ahead == 0 || combined.contains("everything up-to-date");
                (up_to_date, !up_to_date)
            }
        }
    }
}

/// The environment every network verb runs with (prompt-free, pane-free, locale-stable).
#[must_use]
pub fn network_env() -> BTreeMap<String, String> {
    NETWORK_ENV
        .iter()
        .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
        .collect()
}

/// Map a failed remote invocation's captured stderr onto its typed failure.
///
/// Used by the synchronous verb and by the durable job's settle classification, so the wire's
/// typed refusals (`git_auth_failed`, `git_diverged`, `git_non_fast_forward`,
/// `git_remote_rejected`, `git_timeout`) are discovered the same way whether the request was
/// synchronous or a job. Returns `None` when the captured output looks successful.
#[must_use]
pub fn classify_remote_failure(
    operation: RemoteOperation,
    exit_code: Option<i32>,
    stderr: &str,
    timed_out: bool,
) -> Option<GitError> {
    if timed_out {
        return Some(GitError::new(
            GitErrorKind::Timeout,
            format!(
                "git {} did not finish within {} s; its process tree was killed",
                operation.as_str(),
                REMOTE_TIMEOUT.as_secs()
            ),
        ));
    }
    if exit_code == Some(0) {
        return None;
    }
    let stderr = redact_credentials(stderr.trim());
    let lower = stderr.to_ascii_lowercase();
    let mut kind = if lower.contains("authentication failed")
        || lower.contains("could not read username")
        || lower.contains("could not read password")
        || lower.contains("terminal prompts disabled")
        || lower.contains("permission denied (publickey")
        || lower.contains("invalid username or password")
        || lower.contains("access denied")
        || lower.contains("http 401")
        || lower.contains("http 403")
        || lower.contains("credentials")
        || lower.contains("no tracking information")
        || lower.contains("no upstream configured")
    {
        if lower.contains("no tracking information") || lower.contains("no upstream configured") {
            GitErrorKind::NoUpstream
        } else {
            GitErrorKind::AuthFailed
        }
    } else if lower.contains("protected branch")
        || lower.contains("pre-receive hook declined")
        || lower.contains("[remote rejected]")
        || lower.contains("remote rejected")
    {
        GitErrorKind::RemoteRejected
    } else if lower.contains("non-fast-forward")
        || lower.contains("fetch first")
        || lower.contains("not possible to fast-forward")
        || lower.contains("! [rejected]")
        || lower.contains("cannot fast-forward")
    {
        GitErrorKind::NonFastForward
    } else if lower.contains("would be overwritten")
        || lower.contains("diverg")
        || lower.contains("local changes")
        || lower.contains("not possible to fast-forward")
    {
        GitErrorKind::Diverged
    } else if lower.contains("not a git repository")
        || lower.contains("does not appear to be a git repository")
    {
        GitErrorKind::NotRepository
    } else {
        GitErrorKind::Failed
    };
    if operation == RemoteOperation::Pull && kind == GitErrorKind::NonFastForward {
        kind = GitErrorKind::Diverged;
    }
    Some(
        GitError::new(
            kind,
            if stderr.is_empty() {
                format!("git {} failed (exit {:?})", operation.as_str(), exit_code)
            } else {
                stderr.clone()
            },
        )
        .with_git(exit_code, stderr),
    )
}

/// Parse a job log (the B3 log format, `[stdout] `/`[stderr] ` line prefixes) into the bounded
/// progress lines a remote outcome reports, credentials redacted.
#[must_use]
pub fn remote_steps_from_log(operation: RemoteOperation, log: &str) -> (Vec<RemoteStep>, bool) {
    let stage = operation.as_str();
    let mut steps: Vec<RemoteStep> = Vec::new();
    let mut truncated = false;
    for raw in log.lines() {
        let line = raw
            .strip_prefix("[stdout] ")
            .or_else(|| raw.strip_prefix("[stderr] "))
            .unwrap_or(raw);
        let line = redact_credentials(line.trim());
        if line.is_empty() {
            continue;
        }
        if steps.len() >= REMOTE_STEPS_MAX {
            truncated = true;
            continue;
        }
        let mut bounded: String = line.chars().take(4_000).collect();
        if line.chars().count() > 4_000 {
            bounded.push('…');
        }
        steps.push(RemoteStep {
            stage: stage.to_string(),
            line: bounded,
        });
    }
    (steps, truncated)
}

/// Derive `(up_to_date, updated)` from a settled job's captured log.
///
/// This is the log-only form of [`RemotePlan::progress`]: the durable path does not keep the
/// process's split stdout/stderr, only the B3 log (which prefixes each line with its stream), and
/// git's own words are the evidence ("Everything up-to-date", "Already up to date."). A fetch that
/// wrote nothing is up to date; any other output means a ref or object moved.
#[must_use]
pub fn remote_progress_from_log(operation: RemoteOperation, log: &str) -> (bool, bool) {
    let text: String = log
        .lines()
        .map(|raw| {
            raw.strip_prefix("[stdout] ")
                .or_else(|| raw.strip_prefix("[stderr] "))
                .unwrap_or(raw)
        })
        .filter(|line| !line.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let lower = text.to_ascii_lowercase();
    let up_to_date = match operation {
        RemoteOperation::Fetch => text.trim().is_empty(),
        RemoteOperation::Pull => {
            lower.contains("already up to date") || lower.contains("already up-to-date")
        }
        RemoteOperation::Push => {
            // `--porcelain` prints `= <ref> [up to date]` for a no-op; a plain push says
            // "Everything up-to-date". Either is git's own statement that nothing moved.
            lower.contains("everything up-to-date") || lower.contains("[up to date]")
        }
    };
    (up_to_date, !up_to_date)
}

/// One local tag row (`git for-each-ref refs/tags`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitTag {
    /// The tag name (without `refs/tags/`).
    pub name: String,
    /// The object the tag resolves to (the peeled commit for an annotated tag).
    pub target: String,
    /// The abbreviated target object id.
    pub short: String,
    /// The creation date as RFC 3339 (the tagger date for an annotated tag, the target commit date
    /// for a lightweight one).
    pub date: String,
    /// True when the ref points to an annotated tag object.
    pub annotated: bool,
    /// The annotation's subject line (annotated tags only).
    pub subject: Option<String>,
}

/// One tag published by a remote (`git ls-remote --tags`).
///
/// A remote listing cannot reveal the tag's creation date without fetching the object, so no date is
/// carried here; annotation is still decidable because git lists the peeled `^{}` ref for an
/// annotated tag only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitRemoteTag {
    /// The remote name.
    pub remote: String,
    /// The tag name (without `refs/tags/`).
    pub name: String,
    /// The object the remote tag points at (the peeled commit for an annotated tag).
    pub target: String,
    /// True when the remote lists a peeled `^{}` ref, i.e. the tag is annotated.
    pub annotated: bool,
}

/// The local tag listing, plus the remote rows when a remote was requested.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitTags {
    /// The local tags, name-sorted and bounded.
    pub local: Vec<GitTag>,
    /// The remote rows (present only when the caller named a remote).
    pub remote: Option<GitRemoteTags>,
}

/// One remote's published tags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitRemoteTags {
    /// The remote name.
    pub remote: String,
    /// The remote tags, name-sorted and bounded.
    pub tags: Vec<GitRemoteTag>,
    /// True when the remote listing was cut at [`TAGS_MAX`].
    pub truncated: bool,
}

/// The outcome of creating one local tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagMutationOutcome {
    /// The tag as it now exists.
    pub tag: GitTag,
    /// True when an annotated tag object was created.
    pub annotated: bool,
}

/// One registered worktree (`git worktree list --porcelain`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitWorktree {
    /// The absolute path git reports.
    pub path: String,
    /// The commit checked out in that worktree.
    pub head: String,
    /// The abbreviated commit id.
    pub short: String,
    /// The checked-out branch (`None` when detached).
    pub branch: Option<String>,
    /// True when the worktree is in detached-HEAD state.
    pub detached: bool,
    /// True for the bare main worktree.
    pub bare: bool,
    /// True when the worktree is locked.
    pub locked: bool,
    /// The lock reason, when git recorded one.
    pub lock_reason: Option<String>,
    /// True when git would prune this worktree (its administrative dir is gone).
    pub prunable: bool,
    /// The prune reason, when git recorded one.
    pub prune_reason: Option<String>,
    /// True for the main worktree (the first row).
    pub main: bool,
    /// True for the worktree containing the workspace root this [`GitRepo`] was opened at.
    pub current: bool,
}

/// The outcome of adding one worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeAddOutcome {
    /// The path git created.
    pub path: String,
    /// The branch checked out there.
    pub branch: Option<String>,
    /// True when the add created the branch.
    pub created_branch: bool,
}

/// The outcome of removing one worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeRemoveOutcome {
    /// The path that was removed.
    pub path: String,
}

/// The outcome of `git worktree prune -v`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreePruneOutcome {
    /// The pruned administrative records (bounded, git's own lines).
    pub pruned: Vec<String>,
}

/// The state of one submodule relative to its pin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmoduleState {
    /// The submodule is not initialized in `.git/config` (`-` in `git submodule status`).
    Uninitialized,
    /// The submodule is initialized and checked out at its pin.
    Initialized,
    /// The submodule is initialized but its HEAD differs from the pin, or its working tree is dirty.
    Modified,
}

impl SubmoduleState {
    /// The stable wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Uninitialized => "uninitialized",
            Self::Initialized => "initialized",
            Self::Modified => "modified",
        }
    }
}

/// One declared submodule (`git submodule status` joined with `.gitmodules`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitSubmodule {
    /// The repository-relative path.
    pub path: String,
    /// The configured URL, when `.gitmodules` declares one.
    pub url: Option<String>,
    /// The pinned commit from the index/HEAD (the status line's object id).
    pub pin: String,
    /// The abbreviated pin.
    pub short: String,
    /// The commit currently checked out, when the submodule is initialized.
    pub commit: Option<String>,
    /// True when the checked-out commit differs from the pin or the work tree has modifications.
    pub dirty: bool,
    /// The state relative to the pin.
    pub state: SubmoduleState,
    /// The configured branch (`.gitmodules` `branch`), when one is declared.
    pub branch: Option<String>,
}

/// The submodule listing and whether the repository can manage submodules at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitSubmodules {
    /// The declared submodules, path-sorted and bounded.
    pub submodules: Vec<GitSubmodule>,
    /// False when the repository has no `.gitmodules`.
    pub available: bool,
}

/// The actions the submodule routes expose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmoduleAction {
    /// Register the submodule URLs in `.git/config` (`git submodule init`).
    Init,
    /// Check the submodules out at their pins, never forced (`git submodule update --init --checkout`).
    Update,
    /// Copy the configured URLs into each submodule's own config (`git submodule sync`).
    Sync,
}

impl SubmoduleAction {
    /// Parse the wire word.
    pub fn parse(text: &str) -> Result<Self, GitError> {
        match text {
            "init" => Ok(Self::Init),
            "update" => Ok(Self::Update),
            "sync" => Ok(Self::Sync),
            other => Err(GitError::new(
                GitErrorKind::InvalidRequest,
                format!("submodule action must be \"init\", \"update\" or \"sync\", not {other:?}"),
            )),
        }
    }

    /// The wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Init => "init",
            Self::Update => "update",
            Self::Sync => "sync",
        }
    }
}

/// The argv one submodule action runs, resolved against the declared submodules.
///
/// The engine submits this argv to the durable job runner (schema revision 45), so the validation
/// and the exact argv live here once: a plan is cheap, local-read-only and spawning nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmoduleActionPlan {
    /// The action the argv runs.
    pub action: SubmoduleAction,
    /// The named submodule path, when the action is scoped to one.
    pub path: Option<String>,
    /// The git argv *after* the program (`submodule init`, `submodule update --init --checkout`,
    /// …). Never contains a shell string, `--force`, `--remote` or recursion.
    pub argv: Vec<String>,
}

/// The outcome of one bounded submodule action (git's own output lines, capped).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmoduleActionOutcome {
    /// The action that ran.
    pub action: SubmoduleAction,
    /// The named submodule path, when the action was scoped to one.
    pub path: Option<String>,
    /// git's own output lines (bounded and capped).
    pub lines: Vec<String>,
    /// True when git produced more lines than the cap.
    pub truncated: bool,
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

    /// The local and remote-tracking branches with their upstream drift.
    pub fn branches(&self) -> Result<GitBranches, GitError> {
        let current = self.current_branch()?;
        let output = self.run(&[
            "for-each-ref".to_string(),
            "--format=%(refname:short)%09%(upstream:short)%09%(upstream:track)".to_string(),
            "refs/heads".to_string(),
        ])?;
        fail_on(&output, "for-each-ref")?;
        let text = String::from_utf8_lossy(&output.stdout).to_string();
        let mut locals = Vec::new();
        for line in text.lines() {
            let mut fields = line.split('\t');
            let name = fields.next().unwrap_or_default().trim();
            let upstream = fields.next().unwrap_or_default().trim();
            let track = fields.next().unwrap_or_default();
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
                upstream: (!upstream.is_empty()).then(|| upstream.to_string()),
                ahead,
                behind,
                current: current.as_deref() == Some(name),
            });
        }
        locals.sort_by(|left, right| left.name.cmp(&right.name));
        let remotes = self.remote_branches(&locals)?;
        Ok(GitBranches {
            current,
            locals,
            remotes,
        })
    }

    /// `git for-each-ref refs/remotes`, bounded; ahead/behind are the local counterpart's drift
    /// when that local branch tracks the same remote-tracking ref (0 otherwise, which is honest —
    /// an untracked remote branch has no "ahead" direction to count).
    fn remote_branches(&self, locals: &[GitBranch]) -> Result<Vec<GitRemoteBranch>, GitError> {
        let output = self.run(&[
            "for-each-ref".to_string(),
            "--format=%(refname:short)%09%(symref)".to_string(),
            "refs/remotes".to_string(),
        ])?;
        fail_on(&output, "for-each-ref")?;
        let text = String::from_utf8_lossy(&output.stdout).to_string();
        let mut remotes: Vec<GitRemoteBranch> = Vec::new();
        for line in text.lines() {
            let (name, symref) = line.split_once('\t').unwrap_or((line, ""));
            let name = name.trim();
            if name.is_empty() || !symref.trim().is_empty() {
                // `origin/HEAD` is a symbolic ref, not a branch row.
                continue;
            }
            let Some((remote, branch)) = name.split_once('/') else {
                continue;
            };
            if branch.is_empty() || remote.is_empty() {
                continue;
            }
            let drift = locals
                .iter()
                .find(|local| local.name == branch)
                .filter(|local| local.upstream.as_deref() == Some(name))
                .map_or((0, 0), |local| (local.ahead, local.behind));
            remotes.push(GitRemoteBranch {
                name: name.to_string(),
                remote: remote.to_string(),
                branch: branch.to_string(),
                ahead: drift.0,
                behind: drift.1,
            });
            if remotes.len() >= REMOTE_BRANCHES_MAX {
                break;
            }
        }
        remotes.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(remotes)
    }

    /// Create a local branch at `start_point` (default HEAD) without switching to it.
    ///
    /// `git branch <name> [<start>]`; a name that already exists is `BranchExists`, a malformed
    /// name or revision never reaches git.
    pub fn create_branch(
        &self,
        name: &str,
        start_point: Option<&str>,
    ) -> Result<BranchMutationOutcome, GitError> {
        validate_branch_name(name)?;
        if let Some(start) = start_point {
            validate_revision(start)?;
        }
        let mut args: Vec<String> = vec!["branch".to_string(), name.to_string()];
        if let Some(start) = start_point {
            args.push(start.to_string());
        }
        let output = self.run(&args)?;
        if !output.succeeded() {
            return Err(self.classify_branch_failure("create", name, &output));
        }
        Ok(BranchMutationOutcome {
            branch: name.to_string(),
            current: self.current_branch()?,
        })
    }

    /// Rename a local branch (the checked-out branch may be renamed; git moves HEAD with it).
    ///
    /// `git branch -m <from> <to>`; an existing destination is `BranchExists`.
    pub fn rename_branch(&self, from: &str, to: &str) -> Result<BranchMutationOutcome, GitError> {
        validate_branch_name(from)?;
        validate_branch_name(to)?;
        if !self.local_branch_exists(from)? {
            return Err(branch_not_found(from));
        }
        let output = self.run(&[
            "branch".to_string(),
            "-m".to_string(),
            from.to_string(),
            to.to_string(),
        ])?;
        if !output.succeeded() {
            return Err(self.classify_branch_failure("rename", to, &output));
        }
        Ok(BranchMutationOutcome {
            branch: to.to_string(),
            current: self.current_branch()?,
        })
    }

    /// Delete a local branch. Never forced: `git branch -d` refuses an unmerged branch and the
    /// checked-out branch is protected here before git runs.
    pub fn delete_branch(&self, name: &str) -> Result<BranchMutationOutcome, GitError> {
        validate_branch_name(name)?;
        if self.current_branch()?.as_deref() == Some(name) {
            return Err(GitError::new(
                GitErrorKind::BranchCheckedOut,
                format!(
                    "{name:?} is the checked-out branch; it is protected and cannot be deleted"
                ),
            ));
        }
        if !self.local_branch_exists(name)? {
            return Err(branch_not_found(name));
        }
        let output = self.run(&["branch".to_string(), "-d".to_string(), name.to_string()])?;
        if !output.succeeded() {
            return Err(self.classify_branch_failure("delete", name, &output));
        }
        Ok(BranchMutationOutcome {
            branch: name.to_string(),
            current: self.current_branch()?,
        })
    }

    /// Delete one remote-tracking ref (`git branch -d -r <remote>/<branch>`), never forced.
    pub fn delete_remote_branch(
        &self,
        remote: &str,
        branch: &str,
    ) -> Result<BranchMutationOutcome, GitError> {
        validate_remote_name(remote)?;
        validate_branch_name(branch)?;
        let name = format!("{remote}/{branch}");
        let exists = self.run(&[
            "rev-parse".to_string(),
            "--verify".to_string(),
            "--quiet".to_string(),
            format!("refs/remotes/{name}"),
        ])?;
        if !exists.succeeded() {
            return Err(GitError::new(
                GitErrorKind::BranchNotFound,
                format!("no remote-tracking branch named {name:?} exists"),
            ));
        }
        let output = self.run(&[
            "branch".to_string(),
            "-d".to_string(),
            "-r".to_string(),
            name.clone(),
        ])?;
        if !output.succeeded() {
            return Err(self.classify_branch_failure("delete", &name, &output));
        }
        Ok(BranchMutationOutcome {
            branch: name,
            current: self.current_branch()?,
        })
    }

    /// Set (`Some("origin/main")`) or unset (`None`) one local branch's upstream.
    ///
    /// `git branch --[no-]set-upstream-to`; the ref must exist before git runs, so a mistyped
    /// remote branch is a typed refusal rather than a half-written config.
    pub fn set_upstream(
        &self,
        branch: Option<&str>,
        upstream: Option<&str>,
    ) -> Result<UpstreamOutcome, GitError> {
        let current = self.current_branch()?;
        let branch = match branch {
            Some(branch) => {
                validate_branch_name(branch)?;
                branch.to_string()
            }
            None => current.clone().ok_or_else(|| {
                GitError::new(
                    GitErrorKind::DetachedHead,
                    "this repository has a detached HEAD; check out a branch first",
                )
            })?,
        };
        if !self.local_branch_exists(&branch)? {
            return Err(branch_not_found(&branch));
        }
        match upstream {
            None => {
                if self.branch_upstream(&branch, None)?.is_none() {
                    return Err(GitError::new(
                        GitErrorKind::NoUpstream,
                        format!("branch {branch:?} has no upstream to unset"),
                    ));
                }
                let output = self.run(&[
                    "branch".to_string(),
                    "--unset-upstream".to_string(),
                    branch.clone(),
                ])?;
                if !output.succeeded() {
                    return Err(self.classify_branch_failure("unset-upstream", &branch, &output));
                }
                Ok(UpstreamOutcome {
                    branch,
                    upstream: None,
                    current,
                })
            }
            Some(upstream) => {
                let (remote, remote_branch) = split_upstream(upstream)?;
                if !self.rev_exists(&format!("refs/remotes/{remote}/{remote_branch}"))? {
                    return Err(GitError::new(
                        GitErrorKind::NoUpstream,
                        format!(
                            "no remote-tracking branch {remote}/{remote_branch} exists; fetch {remote:?} first"
                        ),
                    ));
                }
                let output = self.run(&[
                    "branch".to_string(),
                    format!("--set-upstream-to={remote}/{remote_branch}"),
                    branch.clone(),
                ])?;
                if !output.succeeded() {
                    return Err(self.classify_branch_failure("set-upstream", &branch, &output));
                }
                Ok(UpstreamOutcome {
                    branch,
                    upstream: Some(format!("{remote}/{remote_branch}")),
                    current,
                })
            }
        }
    }

    // ── tags, worktrees and submodules (gap phase tags/worktrees/submodules) ──────────────────

    /// The local tags, and optionally the tags one remote publishes.
    ///
    /// Local rows come from `git for-each-ref refs/tags`; the remote rows are `git ls-remote
    /// --tags <remote>` (network, prompt-free, [`REMOTE_TIMEOUT`]). The remote listing only reveals
    /// the object ids (the peeled ref marks an annotated tag), so remote rows carry no date.
    pub fn tags(&self, remote: Option<&str>) -> Result<GitTags, GitError> {
        let output = self.run(&[
            "for-each-ref".to_string(),
            "--format=%(refname:short)%09%(objecttype)%09%(objectname)%09%(*objectname)%09%(creatordate:iso-strict)%09%(contents:subject)".to_string(),
            "refs/tags".to_string(),
        ])?;
        fail_on(&output, "for-each-ref")?;
        let text = String::from_utf8_lossy(&output.stdout).to_string();
        let mut local = Vec::new();
        for line in text.lines() {
            let mut fields = line.splitn(6, '\t');
            let name = fields.next().unwrap_or_default().trim();
            if name.is_empty() {
                continue;
            }
            let object_type = fields.next().unwrap_or_default().trim();
            let object_name = fields.next().unwrap_or_default().trim();
            let peeled = fields.next().unwrap_or_default().trim();
            let date = fields.next().unwrap_or_default().trim();
            let subject = fields.next().unwrap_or_default().trim();
            let annotated = object_type == "tag";
            let target = if annotated && !peeled.is_empty() {
                peeled
            } else {
                object_name
            };
            if target.is_empty() {
                continue;
            }
            local.push(GitTag {
                name: name.to_string(),
                short: target.chars().take(7).collect(),
                target: target.to_string(),
                date: date.to_string(),
                annotated,
                subject: (annotated && !subject.is_empty()).then(|| subject.to_string()),
            });
            if local.len() >= TAGS_MAX {
                break;
            }
        }
        local.sort_by(|left, right| left.name.cmp(&right.name));
        let remote = match remote {
            Some(remote) => Some(self.remote_tags(remote)?),
            None => None,
        };
        Ok(GitTags { local, remote })
    }

    /// `git ls-remote --tags <remote>`, bounded and credential-prompt-free.
    fn remote_tags(&self, remote: &str) -> Result<GitRemoteTags, GitError> {
        validate_remote_name(remote)?;
        let output = self.run_with(
            &[
                "ls-remote".to_string(),
                "--tags".to_string(),
                remote.to_string(),
            ],
            REMOTE_TIMEOUT,
            true,
        )?;
        if !output.succeeded() {
            return Err(failed("ls-remote", &output));
        }
        let text = String::from_utf8_lossy(&output.stdout).to_string();
        // name -> (plain object id, peeled object id)
        let mut entries: BTreeMap<String, (String, Option<String>)> = BTreeMap::new();
        for line in text.lines() {
            let Some((object, reference)) = line.split_once('\t') else {
                continue;
            };
            let object = object.trim();
            let Some(tag) = reference.trim().strip_prefix("refs/tags/") else {
                continue;
            };
            if let Some(plain) = tag.strip_suffix("^{}") {
                if let Some(entry) = entries.get_mut(plain) {
                    entry.1 = Some(object.to_string());
                } else {
                    entries.insert(plain.to_string(), (String::new(), Some(object.to_string())));
                }
            } else {
                entries
                    .entry(tag.to_string())
                    .and_modify(|entry| entry.0 = object.to_string())
                    .or_insert_with(|| (object.to_string(), None));
            }
        }
        let mut tags = Vec::new();
        for (name, (plain, peeled)) in entries {
            if plain.is_empty() {
                continue;
            }
            // The peeled ref exists only for an annotated tag; for a lightweight tag the plain ref
            // is the target commit.
            let annotated = peeled.is_some();
            tags.push(GitRemoteTag {
                remote: remote.to_string(),
                name,
                target: peeled.unwrap_or(plain),
                annotated,
            });
            if tags.len() >= TAGS_MAX {
                break;
            }
        }
        tags.sort_by(|left, right| left.name.cmp(&right.name));
        let truncated = tags.len() >= TAGS_MAX;
        tags.truncate(TAGS_MAX);
        Ok(GitRemoteTags {
            remote: remote.to_string(),
            tags,
            truncated,
        })
    }

    /// Create one lightweight (`message: None`) or annotated tag (`git tag [-a -m] <name> [target]`).
    pub fn create_tag(
        &self,
        name: &str,
        target: Option<&str>,
        message: Option<&str>,
    ) -> Result<TagMutationOutcome, GitError> {
        validate_tag_name(name)?;
        if let Some(target) = target {
            validate_revision(target)?;
            if !self.rev_exists(target)? {
                return Err(GitError::new(
                    GitErrorKind::InvalidRevision,
                    format!("{target:?} is not an object this repository knows"),
                ));
            }
        }
        let message = match message {
            Some(message) => {
                let trimmed = message.trim();
                if trimmed.is_empty() {
                    return Err(GitError::new(
                        GitErrorKind::InvalidRequest,
                        "a tag message is empty; omit it for a lightweight tag",
                    ));
                }
                if trimmed.chars().count() > TAG_MESSAGE_MAX_CHARS {
                    return Err(GitError::new(
                        GitErrorKind::MessageTooLong,
                        format!(
                            "the tag message is longer than {TAG_MESSAGE_MAX_CHARS} characters"
                        ),
                    ));
                }
                Some(message.to_string())
            }
            None => None,
        };
        if self.rev_exists(&format!("refs/tags/{name}"))? {
            return Err(GitError::new(
                GitErrorKind::TagExists,
                format!("a tag named {name:?} already exists"),
            ));
        }
        let mut args = vec!["tag".to_string()];
        if let Some(message) = &message {
            args.push("-a".to_string());
            args.push("-m".to_string());
            args.push(message.clone());
        }
        args.push(name.to_string());
        if let Some(target) = target {
            args.push(target.to_string());
        }
        let output = self.run(&args)?;
        if !output.succeeded() {
            return Err(self.classify_tag_failure(name, &output));
        }
        let created = self
            .tags(None)?
            .local
            .into_iter()
            .find(|tag| tag.name == name)
            .ok_or_else(|| {
                GitError::new(
                    GitErrorKind::Failed,
                    "git created the tag but it did not appear in the listing",
                )
            })?;
        Ok(TagMutationOutcome {
            annotated: created.annotated,
            tag: created,
        })
    }

    /// Delete one **local** tag (`git tag -d`). A remote tag is never deleted by this engine.
    pub fn delete_tag(&self, name: &str) -> Result<GitTag, GitError> {
        validate_tag_name(name)?;
        let Some(tag) = self
            .tags(None)?
            .local
            .into_iter()
            .find(|tag| tag.name == name)
        else {
            return Err(GitError::new(
                GitErrorKind::TagNotFound,
                format!("no local tag named {name:?} exists"),
            ));
        };
        let output = self.run(&["tag".to_string(), "-d".to_string(), name.to_string()])?;
        if !output.succeeded() {
            return Err(self.classify_tag_failure(name, &output));
        }
        Ok(tag)
    }

    /// The registered worktrees (`git worktree list --porcelain`), current/main flagged.
    pub fn worktrees(&self) -> Result<Vec<GitWorktree>, GitError> {
        let output = self.run(&[
            "worktree".to_string(),
            "list".to_string(),
            "--porcelain".to_string(),
        ])?;
        fail_on(&output, "worktree list")?;
        let current = self.current_worktree_root()?;
        let text = String::from_utf8_lossy(&output.stdout).to_string();
        let mut rows = parse_worktree_list(&text, current.as_deref());
        rows.truncate(WORKTREES_MAX);
        Ok(rows)
    }

    /// Add one linked worktree at `path` (an absolute, confined path the engine resolved).
    ///
    /// `create_branch` creates `branch` from `start_point` (default HEAD); otherwise `branch` must
    /// be an existing local branch. git's own refusals are classified: a branch checked out in
    /// another worktree is `BranchCheckedOut`, an existing path is `WorktreeExists`.
    pub fn add_worktree(
        &self,
        path: &Path,
        branch: Option<&str>,
        create_branch: bool,
        start_point: Option<&str>,
    ) -> Result<WorktreeAddOutcome, GitError> {
        let raw = path.to_string_lossy().to_string();
        validate_worktree_path(&raw)?;
        let Some(branch) = branch else {
            return Err(GitError::new(
                GitErrorKind::InvalidRequest,
                "name the branch to check out in the new worktree",
            ));
        };
        validate_branch_name(branch)?;
        if create_branch {
            if let Some(start) = start_point {
                validate_revision(start)?;
            }
            if self.local_branch_exists(branch)? {
                return Err(GitError::new(
                    GitErrorKind::BranchExists,
                    format!("a branch named {branch:?} already exists"),
                ));
            }
        } else {
            if start_point.is_some() {
                return Err(GitError::new(
                    GitErrorKind::InvalidRequest,
                    "start_point only applies when create_branch is true",
                ));
            }
            if !self.local_branch_exists(branch)? {
                return Err(branch_not_found(branch));
            }
        }
        let registered = self.worktrees()?;
        if path.exists() || registered.iter().any(|row| paths_equal(&row.path, &raw)) {
            return Err(GitError::new(
                GitErrorKind::WorktreeExists,
                format!("{raw:?} already exists or is already a registered worktree"),
            ));
        }
        if let Some(parent) = path.parent()
            && !parent.is_dir()
        {
            return Err(GitError::new(
                GitErrorKind::InvalidWorktreePath,
                format!(
                    "the parent directory of {raw:?} does not exist; the engine creates the worktrees root"
                ),
            ));
        }
        let mut args = vec!["worktree".to_string(), "add".to_string()];
        if create_branch {
            args.push("-b".to_string());
            args.push(branch.to_string());
        }
        args.push(raw.clone());
        if create_branch {
            if let Some(start) = start_point {
                args.push(start.to_string());
            }
        } else {
            args.push(branch.to_string());
        }
        let output = self.run(&args)?;
        if !output.succeeded() {
            let stderr = output.stderr_tail().to_ascii_lowercase();
            if stderr.contains("already checked out")
                || stderr.contains("is already used by worktree")
            {
                return Err(GitError::new(
                    GitErrorKind::BranchCheckedOut,
                    format!("branch {branch:?} is already checked out in another worktree"),
                ));
            }
            if stderr.contains("already exists") {
                return Err(GitError::new(
                    GitErrorKind::WorktreeExists,
                    format!("{raw:?} already exists"),
                ));
            }
            return Err(failed("worktree add", &output));
        }
        // git normalises the path in its own listing (separators, symlinks); return that
        // authoritative row rather than the caller's spelling when it is already visible.
        let listed = self
            .worktrees()
            .ok()
            .and_then(|rows| rows.into_iter().find(|row| paths_equal(&row.path, &raw)));
        Ok(WorktreeAddOutcome {
            path: listed.as_ref().map_or(raw, |row| row.path.clone()),
            branch: Some(
                listed
                    .and_then(|row| row.branch)
                    .unwrap_or_else(|| branch.to_string()),
            ),
            created_branch: create_branch,
        })
    }

    /// Remove one registered worktree. Never forced: the current/main, locked and dirty cases are
    /// typed refusals discovered before git runs (and re-classified from git's stderr if it did).
    pub fn remove_worktree(&self, path: &Path) -> Result<WorktreeRemoveOutcome, GitError> {
        let raw = path.to_string_lossy().to_string();
        validate_worktree_path(&raw)?;
        // `git worktree list` may report a short (8.3) or otherwise non-canonical path on Windows;
        // compare canonical forms so a real path is not reported as an unknown worktree.
        let canonical = |text: &str| {
            std::fs::canonicalize(text).map_or_else(
                |_| text.replace('\\', "/"),
                |path| path.to_string_lossy().replace('\\', "/"),
            )
        };
        let wanted = canonical(&raw);
        let Some(row) = self
            .worktrees()?
            .into_iter()
            .find(|row| paths_equal(&canonical(&row.path), &wanted))
        else {
            return Err(GitError::new(
                GitErrorKind::WorktreeNotFound,
                format!("no registered worktree has the path {raw:?}"),
            ));
        };
        if row.current || row.main {
            return Err(GitError::new(
                GitErrorKind::WorktreeCurrent,
                if row.main {
                    "the main worktree cannot be removed".to_string()
                } else {
                    format!("{} is the worktree this workspace is open in", row.path)
                },
            ));
        }
        if row.locked {
            return Err(GitError::new(
                GitErrorKind::WorktreeLocked,
                format!(
                    "the worktree {} is locked{}{}",
                    row.path,
                    row.lock_reason.as_deref().map(|_| ": ").unwrap_or(""),
                    row.lock_reason.as_deref().unwrap_or("")
                ),
            ));
        }
        let native = PathBuf::from(&row.path);
        let status = self.run_in(&native, &["status".to_string(), "--porcelain".to_string()])?;
        if !status.succeeded() {
            return Err(failed("status", &status));
        }
        if !status.stdout_text().is_empty() {
            return Err(GitError::new(
                GitErrorKind::WorktreeDirty,
                format!(
                    "the worktree {} has uncommitted changes; commit or discard them first (removal is never forced)",
                    row.path
                ),
            ));
        }
        let output = self.run(&[
            "worktree".to_string(),
            "remove".to_string(),
            row.path.clone(),
        ])?;
        if !output.succeeded() {
            let stderr = output.stderr_tail().to_ascii_lowercase();
            if stderr.contains("locked") {
                return Err(GitError::new(
                    GitErrorKind::WorktreeLocked,
                    format!("the worktree {} is locked", row.path),
                ));
            }
            if stderr.contains("contains modified") || stderr.contains("uncommitted") {
                return Err(GitError::new(
                    GitErrorKind::WorktreeDirty,
                    format!("the worktree {} is dirty", row.path),
                ));
            }
            if stderr.contains("main working tree") {
                return Err(GitError::new(
                    GitErrorKind::WorktreeCurrent,
                    "the main worktree cannot be removed".to_string(),
                ));
            }
            if stderr.contains("not a working tree") || stderr.contains("validation failed") {
                return Err(GitError::new(
                    GitErrorKind::WorktreeNotFound,
                    format!("git no longer knows a worktree at {}", row.path),
                ));
            }
            return Err(failed("worktree remove", &output));
        }
        Ok(WorktreeRemoveOutcome { path: row.path })
    }

    /// Prune administrative records whose worktree directory is gone (`git worktree prune -v`).
    pub fn prune_worktrees(&self) -> Result<WorktreePruneOutcome, GitError> {
        let output = self.run(&[
            "worktree".to_string(),
            "prune".to_string(),
            "-v".to_string(),
        ])?;
        if !output.succeeded() {
            return Err(failed("worktree prune", &output));
        }
        // `-v` writes "Removing worktrees/<name>: <reason>" to stderr.
        let combined = format!("{}\n{}", output.stdout_text(), output.stderr_text());
        let mut pruned: Vec<String> = combined
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .take(WORKTREES_MAX)
            .map(str::to_string)
            .collect();
        pruned.truncate(WORKTREES_MAX);
        Ok(WorktreePruneOutcome { pruned })
    }

    /// The declared submodules, their pins, checked-out commits and dirtiness.
    ///
    /// `available: false` means the repository has no `.gitmodules`; the mutation routes then refuse
    /// with `SubmoduleUnavailable`. Dirty probes are bounded to [`SUBMODULE_DIRTY_MAX`].
    pub fn submodules(&self) -> Result<GitSubmodules, GitError> {
        let available = self.root.join(".gitmodules").is_file();
        let declared = if available {
            self.submodule_config()?
        } else {
            BTreeMap::new()
        };
        let output = self.run(&["submodule".to_string(), "status".to_string()])?;
        if !output.succeeded() {
            return Err(failed("submodule status", &output));
        }
        let text = String::from_utf8_lossy(&output.stdout).to_string();
        let mut rows: Vec<GitSubmodule> = Vec::new();
        for line in text.lines() {
            let mut chars = line.chars();
            let Some(marker) = chars.next() else {
                continue;
            };
            let rest = chars.as_str();
            let Some((sha, tail)) = rest.split_once(' ') else {
                continue;
            };
            // `git submodule status` appends ` (<describe>)` after the path; the path itself may
            // contain spaces, so the description's leading " (" is the separator, not the first
            // space.
            let tail = tail.trim();
            let path = match tail.find(" (") {
                Some(index) => tail[..index].trim(),
                None => tail,
            };
            if path.is_empty() {
                continue;
            }
            let commit = (marker != '-').then(|| sha.trim().to_string());
            let mut dirty = marker == '+';
            if commit.is_some() && !dirty && rows.len() < SUBMODULE_DIRTY_MAX {
                dirty = self
                    .run_in(
                        &self.root.join(path),
                        &["status".to_string(), "--porcelain".to_string()],
                    )
                    .is_ok_and(|probe| probe.succeeded() && !probe.stdout_text().is_empty());
            }
            let state = if marker == '-' {
                SubmoduleState::Uninitialized
            } else if dirty {
                SubmoduleState::Modified
            } else {
                SubmoduleState::Initialized
            };
            let short = commit
                .as_deref()
                .unwrap_or(sha.trim())
                .chars()
                .take(7)
                .collect();
            let declaration = declared.get(path);
            rows.push(GitSubmodule {
                path: path.to_string(),
                url: declaration.and_then(|entry| entry.url.clone()),
                pin: sha.trim().to_string(),
                short,
                commit,
                dirty,
                state,
                branch: declaration.and_then(|entry| entry.branch.clone()),
            });
            if rows.len() >= SUBMODULES_MAX {
                break;
            }
        }
        rows.sort_by(|left, right| left.path.cmp(&right.path));
        Ok(GitSubmodules {
            submodules: rows,
            available,
        })
    }

    /// Resolve one submodule action against the declared submodules, without running git.
    ///
    /// This is the **preflight** the synchronous verb and the durable job path share: it refuses a
    /// repository with no `.gitmodules`, a path that is not repository-relative and a path that is
    /// not a declared submodule, then returns the exact argv (`--init --checkout` for an update,
    /// never `--force`/`--remote`/`--recursive`). The argv is the only fact the durable job carries,
    /// so a retried job re-runs exactly what the preflight approved.
    pub fn submodule_action_plan(
        &self,
        action: SubmoduleAction,
        path: Option<&str>,
    ) -> Result<SubmoduleActionPlan, GitError> {
        if !self.root.join(".gitmodules").is_file() {
            return Err(GitError::new(
                GitErrorKind::SubmoduleUnavailable,
                "this repository has no .gitmodules, so it has no submodules to manage",
            ));
        }
        let path = match path {
            Some(path) => {
                let relative = RepoPath::parse(path).map_err(|_| {
                    GitError::new(
                        GitErrorKind::InvalidPath,
                        "a submodule path must be repository-relative without `..`",
                    )
                })?;
                if !self
                    .submodules()?
                    .submodules
                    .iter()
                    .any(|row| row.path == relative.as_str())
                {
                    return Err(GitError::new(
                        GitErrorKind::SubmoduleNotFound,
                        format!("no declared submodule has the path {relative:?}"),
                    ));
                }
                Some(relative.as_str().to_string())
            }
            None => None,
        };
        // `git submodule update` has no `--ff-only` option: the safe equivalent is the default
        // `--checkout` form (to the recorded pin), with `--init` and **without** `--force` or
        // `--remote`. git refuses to overwrite local changes, so the update is never destructive and
        // never pulls a remote tip; the docs record the wording honestly.
        let mut argv = vec!["submodule".to_string(), action.as_str().to_string()];
        if action == SubmoduleAction::Update {
            argv.push("--init".to_string());
            argv.push("--checkout".to_string());
        }
        if let Some(path) = &path {
            argv.push("--".to_string());
            argv.push(path.clone());
        }
        Ok(SubmoduleActionPlan { action, path, argv })
    }

    /// Run one bounded submodule action (`init`, `update --init --checkout`, `sync`).
    pub fn submodule_action(
        &self,
        action: SubmoduleAction,
        path: Option<&str>,
    ) -> Result<SubmoduleActionOutcome, GitError> {
        let plan = self.submodule_action_plan(action, path)?;
        let output = if plan.action == SubmoduleAction::Update {
            self.run_remote(&plan.argv)?
        } else {
            self.run(&plan.argv)?
        };
        if !output.succeeded() {
            return Err(failed(
                match plan.action {
                    SubmoduleAction::Init => "submodule init",
                    SubmoduleAction::Update => "submodule update",
                    SubmoduleAction::Sync => "submodule sync",
                },
                &output,
            ));
        }
        // git's own narration (both streams) is the evidence; it is bounded and never executed.
        let combined = format!("{}\n{}", output.stdout_text(), output.stderr_text());
        let mut all: Vec<&str> = combined
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        let truncated = all.len() > SUBMODULE_LINES_MAX;
        all.truncate(SUBMODULE_LINES_MAX);
        Ok(SubmoduleActionOutcome {
            action: plan.action,
            path: plan.path,
            lines: all.into_iter().map(str::to_string).collect(),
            truncated,
        })
    }

    /// Parse `.gitmodules` declarations into `path -> {url, branch}`.
    fn submodule_config(&self) -> Result<BTreeMap<String, SubmoduleDeclaration>, GitError> {
        let output = self.run(&[
            "config".to_string(),
            "--file".to_string(),
            ".gitmodules".to_string(),
            "--get-regexp".to_string(),
            r"^submodule\..*\.(path|url|branch)$".to_string(),
        ])?;
        if !output.succeeded() {
            // A `.gitmodules` with no matching keys is an empty declaration, not a failure.
            return Ok(BTreeMap::new());
        }
        let text = String::from_utf8_lossy(&output.stdout).to_string();
        let mut by_name: BTreeMap<String, SubmoduleDeclaration> = BTreeMap::new();
        for line in text.lines() {
            let Some((key, value)) = line.split_once(' ') else {
                continue;
            };
            let Some(rest) = key.strip_prefix("submodule.") else {
                continue;
            };
            let Some((name, field)) = rest.rsplit_once('.') else {
                continue;
            };
            let entry = by_name.entry(name.to_string()).or_default();
            match field {
                "path" => entry.path = Some(value.trim().to_string()),
                "url" => entry.url = Some(value.trim().to_string()),
                "branch" => entry.branch = Some(value.trim().to_string()),
                _ => {}
            }
        }
        Ok(by_name
            .into_values()
            .filter_map(|entry| entry.path.clone().map(|path| (path, entry)))
            .collect())
    }

    /// The absolute top-level directory of the worktree this repository was opened in.
    fn current_worktree_root(&self) -> Result<Option<String>, GitError> {
        let output = self.run(&["rev-parse".to_string(), "--show-toplevel".to_string()])?;
        if !output.succeeded() {
            return Ok(None);
        }
        let value = output.stdout_text();
        Ok((!value.is_empty()).then_some(value))
    }

    fn classify_tag_failure(&self, name: &str, output: &GitOutput) -> GitError {
        let stderr = output.stderr_tail();
        let lower = stderr.to_ascii_lowercase();
        if lower.contains("already exists") {
            return GitError::new(
                GitErrorKind::TagExists,
                format!("a tag named {name:?} already exists"),
            );
        }
        if lower.contains("not a valid tag name") || lower.contains("not a valid ref name") {
            return GitError::new(
                GitErrorKind::InvalidTag,
                format!("{name:?} is not a valid tag name"),
            );
        }
        if lower.contains("not a valid object name") || lower.contains("unknown revision") {
            return GitError::new(
                GitErrorKind::InvalidRevision,
                "the tag target is not a commit this repository knows".to_string(),
            )
            .with_git(output.exit_code, stderr);
        }
        failed("tag", output)
    }

    fn local_branch_exists(&self, name: &str) -> Result<bool, GitError> {
        self.rev_exists(&format!("refs/heads/{name}"))
    }

    /// Map git's own branch-command refusal onto the typed kinds.
    fn classify_branch_failure(&self, action: &str, branch: &str, output: &GitOutput) -> GitError {
        if output.timed_out {
            return GitError::new(
                GitErrorKind::Timeout,
                format!("git {action} did not finish in time"),
            );
        }
        let stderr = output.stderr_tail();
        let lower = stderr.to_ascii_lowercase();
        if lower.contains("already exists") || lower.contains("already checked out") {
            return GitError::new(
                GitErrorKind::BranchExists,
                format!("branch {branch:?} already exists"),
            )
            .with_git(output.exit_code, stderr);
        }
        if lower.contains("not fully merged")
            || lower.contains("is not merged")
            || lower.contains("not merged to")
        {
            return GitError::new(
                GitErrorKind::BranchNotMerged,
                format!(
                    "branch {branch:?} has commits that are not merged; deletion is never forced"
                ),
            )
            .with_git(output.exit_code, stderr);
        }
        if lower.contains("checked out") || lower.contains("current branch") {
            return GitError::new(
                GitErrorKind::BranchCheckedOut,
                format!("branch {branch:?} is checked out; it is protected"),
            )
            .with_git(output.exit_code, stderr);
        }
        if lower.contains("not found") || lower.contains("no branch named") {
            return branch_not_found(branch);
        }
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

    // ── history operations: starting a merge/rebase/cherry-pick and reverting a commit ────

    /// Start `git merge --no-edit <target>` (argv only, never forced, never autostashing).
    ///
    /// A non-zero exit is not automatically an error: when git stopped with an operation now in
    /// progress (a conflict, or a cherry-pick that became empty), the typed outcome reports
    /// [`ConflictOperation`] and the unmerged count so the caller can open the conflict editor.
    /// A non-zero exit that left no operation behind is returned as git's own typed error.
    ///
    /// # Errors
    ///
    /// [`GitErrorKind::InvalidRevision`] for a malformed or unknown target,
    /// [`GitErrorKind::InvalidRequest`] when another operation is already in progress, or git's own
    /// failure.
    pub fn start_operation(
        &self,
        operation: StartOperation,
        target: &str,
    ) -> Result<GitOperationOutcome, GitError> {
        validate_revision(target)?;
        self.ensure_no_operation_in_progress()?;
        if !self.rev_exists(target)? {
            return Err(GitError::new(
                GitErrorKind::InvalidRevision,
                format!("the revision {target:?} does not name anything in this repository"),
            ));
        }
        let started = Instant::now();
        let output = self.run(&operation.start_argv(target))?;
        self.finish_operation(output, started, &format!("{} {target}", operation.as_str()))
    }

    /// Revert one commit: `git -c core.editor=true revert --no-edit <commit>`.
    ///
    /// A revert conflict is an in-progress operation (`REVERT_HEAD`) and is reported the same way as
    /// a merge/rebase/cherry-pick conflict, so the ordinary conflict editor resolves it. Merges are
    /// never implicitly supplied: reverting a merge commit is git's own typed failure (it needs an
    /// explicit `-m` parent choice, which this engine does not guess).
    ///
    /// # Errors
    ///
    /// [`GitErrorKind::InvalidRevision`] for a malformed or unknown commit,
    /// [`GitErrorKind::InvalidRequest`] when another operation is already in progress, or git's own
    /// failure.
    pub fn revert(&self, commit: &str) -> Result<GitOperationOutcome, GitError> {
        validate_revision(commit)?;
        self.ensure_no_operation_in_progress()?;
        if !self.rev_exists(commit)? {
            return Err(GitError::new(
                GitErrorKind::InvalidRevision,
                format!("the revision {commit:?} does not name a commit in this repository"),
            ));
        }
        let started = Instant::now();
        let argv: Vec<String> = ["-c", "core.editor=true", "revert", "--no-edit", commit]
            .map(String::from)
            .to_vec();
        let output = self.run(&argv)?;
        self.finish_operation(output, started, &format!("revert {commit}"))
    }

    /// Refuse a start/revert while a merge, rebase, cherry-pick, revert or `git am` is in progress.
    fn ensure_no_operation_in_progress(&self) -> Result<(), GitError> {
        if let Some(current) = self.operation()? {
            return Err(GitError::new(
                GitErrorKind::InvalidRequest,
                format!(
                    "a {} is in progress; finish or abort it before starting another operation",
                    current.as_str()
                ),
            ));
        }
        Ok(())
    }

    /// Turn git's exit into the typed outcome: success carries the new `HEAD`, a stopped operation
    /// carries the in-progress state and the unmerged count, and a plain failure is git's error.
    fn finish_operation(
        &self,
        output: GitOutput,
        started: Instant,
        action: &str,
    ) -> Result<GitOperationOutcome, GitError> {
        let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        if output.succeeded() {
            return Ok(GitOperationOutcome {
                head: Some(self.head_sha()?),
                in_progress: None,
                conflicts: 0,
                summary: operation_summary(&output, action),
                duration_ms,
            });
        }
        if output.timed_out {
            return Err(GitError::new(
                GitErrorKind::Timeout,
                format!("git {action} did not finish in time; its process tree was killed"),
            ));
        }
        if let Some(in_progress) = self.operation()? {
            let conflicts = self.unmerged_count()?;
            return Ok(GitOperationOutcome {
                head: None,
                in_progress: Some(in_progress),
                conflicts,
                summary: operation_summary(&output, action),
                duration_ms,
            });
        }
        Err(failed(action, &output))
    }

    /// The current `HEAD` object id (the commit a completed operation landed on).
    fn head_sha(&self) -> Result<String, GitError> {
        let output = self.run(&["rev-parse".to_string(), "HEAD".to_string()])?;
        fail_on(&output, "rev-parse")?;
        let sha = output.stdout_text();
        if sha.is_empty() {
            return Err(GitError::new(
                GitErrorKind::Failed,
                "git rev-parse returned no HEAD",
            ));
        }
        Ok(sha)
    }

    // ── history, blame and the remote verbs (gap phase) ───────────────────────────────────

    /// `git blame --porcelain` for one workspace-relative file.
    ///
    /// `rev` selects the revision to blame (a validated selector; `None` blames HEAD through the
    /// work tree). Rows are in file order and bounded by [`BLAME_LINES_MAX`]; a work-tree line is
    /// reported with the all-zero object id and the author `Not Committed Yet`, exactly as git
    /// does. The content text is not returned (the file is already open in the editor).
    pub fn blame(&self, path: &RepoPath, rev: Option<&str>) -> Result<GitBlame, GitError> {
        if let Some(rev) = rev {
            validate_revision(rev)?;
        }
        if rev.is_none() {
            self.ensure_exists(path)?;
        }
        let mut args: Vec<String> = vec!["blame".to_string(), "--porcelain".to_string()];
        if let Some(rev) = rev {
            args.push(rev.to_string());
        }
        args.push("--".to_string());
        args.push(path.as_str().to_string());
        let output = self.run(&args)?;
        if !output.succeeded() {
            if output.timed_out {
                return Err(GitError::new(
                    GitErrorKind::Timeout,
                    "git blame did not finish in time",
                ));
            }
            let stderr = output.stderr_tail();
            if stderr.to_ascii_lowercase().contains("no such path")
                || stderr.contains("does not exist in")
            {
                return Err(GitError::new(
                    GitErrorKind::PathNotFound,
                    format!("{} does not exist at that revision", path.as_str()),
                )
                .with_path(path.as_str()));
            }
            if stderr.to_ascii_lowercase().contains("binary file") {
                return Ok(GitBlame {
                    path: path.clone(),
                    rev: rev.map(str::to_string),
                    lines: Vec::new(),
                    total_lines: 0,
                    truncated: false,
                    binary: true,
                });
            }
            return Err(failed("blame", &output));
        }
        let parsed = parse_blame(&output.stdout);
        let truncated = parsed.truncated || output.stdout_truncated;
        Ok(GitBlame {
            path: path.clone(),
            rev: rev.map(str::to_string),
            lines: parsed.lines,
            total_lines: parsed.total_lines,
            truncated,
            binary: parsed.binary,
        })
    }

    /// The bounded history page for `branch` (default HEAD), optionally filtered to one path,
    /// with the computed graph lanes and parent edges.
    pub fn history(
        &self,
        branch: Option<&str>,
        path: Option<&RepoPath>,
        limit: u32,
    ) -> Result<GitHistory, GitError> {
        self.history_window(branch, path, limit, None, None)
    }

    /// History bounded to a time window as well as a revision/path. `since` and `until` are
    /// passed to git's own `--since`/`--until` (date expressions such as `2026-11-01` or
    /// `2 weeks ago`), so the page and its graph are the same commits.
    pub fn history_window(
        &self,
        branch: Option<&str>,
        path: Option<&RepoPath>,
        limit: u32,
        since: Option<&str>,
        until: Option<&str>,
    ) -> Result<GitHistory, GitError> {
        let limit = limit.clamp(1, HISTORY_LIMIT_MAX);
        if let Some(branch) = branch {
            validate_revision(branch)?;
        }
        for (name, value) in [("since", since), ("until", until)] {
            if let Some(value) = value {
                let value = value.trim();
                if value.is_empty()
                    || value.chars().count() > 80
                    || value.chars().any(char::is_control)
                {
                    return Err(GitError::new(
                        GitErrorKind::InvalidRequest,
                        format!(
                            "the {name} date expression is empty, too long or contains control characters"
                        ),
                    ));
                }
            }
        }
        let mut args: Vec<String> = vec![
            "--no-pager".to_string(),
            "log".to_string(),
            "--no-color".to_string(),
            "--decorate=short".to_string(),
            "-n".to_string(),
            (limit + 1).to_string(),
            "--format=%H%x1f%h%x1f%P%x1f%an%x1f%ae%x1f%at%x1f%D%x1f%s%x1e".to_string(),
        ];
        if let Some(since) = since {
            args.push(format!("--since={}", since.trim()));
        }
        if let Some(until) = until {
            args.push(format!("--until={}", until.trim()));
        }
        if let Some(branch) = branch {
            args.push(branch.to_string());
        }
        if let Some(path) = path {
            args.push("--".to_string());
            args.push(path.as_str().to_string());
        }
        let output = self.run(&args)?;
        if !output.succeeded() {
            let stderr = output.stderr_tail();
            if stderr.contains("does not have any commits yet")
                || stderr.contains("unknown revision")
                || stderr.contains("your current branch")
                || stderr.contains("bad revision")
            {
                return Ok(GitHistory {
                    branch: self.current_branch()?,
                    path: path.cloned(),
                    commits: Vec::new(),
                    edges: Vec::new(),
                    lanes: 0,
                    truncated: false,
                });
            }
            return Err(failed("log", &output));
        }
        let mut commits = parse_history(&output.stdout);
        let truncated = commits.len() > limit as usize;
        if truncated {
            commits.truncate(limit as usize);
        }
        let (edges, lanes) = graph_lanes(&mut commits);
        Ok(GitHistory {
            branch: self.current_branch()?,
            path: path.cloned(),
            commits,
            edges,
            lanes,
            truncated,
        })
    }

    /// One commit's identity, body and changed files.
    pub fn commit_detail(&self, sha: &str) -> Result<GitCommitDetail, GitError> {
        validate_revision(sha)?;
        let output = self.run(&[
            "show".to_string(),
            "-s".to_string(),
            "--no-color".to_string(),
            "--format=%H%x1f%h%x1f%P%x1f%an%x1f%ae%x1f%at%x1f%D%x1f%s%x1f%b%x1e".to_string(),
            sha.to_string(),
        ])?;
        fail_on(&output, "show")?;
        let text = String::from_utf8_lossy(&output.stdout).to_string();
        let Some(record) = text
            .split('\u{1e}')
            .find(|record| !record.trim().is_empty())
        else {
            return Err(GitError::new(
                GitErrorKind::Failed,
                "git show returned no commit record",
            ));
        };
        let record = record.trim_matches(['\r', '\n']);
        let parts: Vec<&str> = record.split('\u{1f}').collect();
        if parts.len() < 9 {
            return Err(GitError::new(
                GitErrorKind::Failed,
                "git show returned an unrecognised commit record",
            ));
        }
        let body = parts[8..].join("\u{1f}").trim().to_string();
        let files = self.commit_files(sha)?;
        Ok(GitCommitDetail {
            sha: parts[0].to_string(),
            short: parts[1].to_string(),
            parents: split_words(parts[2]),
            refs: split_refs(parts[6]),
            author: parts[3].to_string(),
            author_email: parts[4].to_string(),
            author_time: epoch_to_rfc3339(parts[5]),
            subject: parts[7].to_string(),
            body,
            files: files.files,
            files_truncated: files.truncated,
        })
    }

    /// A bounded diff between any two revisions (commits, branches, tags).
    pub fn compare_commits(&self, from: &str, to: &str) -> Result<GitCommitCompare, GitError> {
        for revision in [from, to] {
            validate_revision(revision)?;
            let check = self.run(&[
                "rev-parse".to_string(),
                "--verify".to_string(),
                "--quiet".to_string(),
                format!("{revision}^{{commit}}"),
            ])?;
            if !check.succeeded() {
                return Err(GitError::new(
                    GitErrorKind::InvalidRevision,
                    format!("`{revision}` is not a commit-ish revision in this repository"),
                ));
            }
        }
        let output = self.run(&[
            "--no-pager".to_string(),
            "diff".to_string(),
            "--name-status".to_string(),
            "-z".to_string(),
            "-M".to_string(),
            from.to_string(),
            to.to_string(),
        ])?;
        fail_on(&output, "diff")?;
        let mut metas = parse_name_status(&output.stdout)?;
        let files_truncated = metas.len() > COMPARE_FILES_MAX;
        metas.truncate(COMPARE_FILES_MAX);
        let files = metas
            .into_iter()
            .map(|meta| GitCommitCompareFile {
                path: meta.path,
                old_path: meta.old_path,
                status: meta.status,
            })
            .collect();
        let output = self.run(&[
            "--no-pager".to_string(),
            "diff".to_string(),
            "--no-color".to_string(),
            "--no-ext-diff".to_string(),
            "--no-textconv".to_string(),
            "-M".to_string(),
            format!("-U{}", DIFF_CONTEXT_DEFAULT),
            from.to_string(),
            to.to_string(),
        ])?;
        fail_on(&output, "diff")?;
        if output.stdout_truncated {
            return Err(GitError::new(
                GitErrorKind::OutputLimit,
                format!("the diff output exceeded the {GIT_OUTPUT_LIMIT_BYTES} byte cap"),
            ));
        }
        let mut bytes = output.stdout;
        let truncated = cap_text_bytes(&mut bytes);
        let returned = bytes.len();
        Ok(GitCommitCompare {
            from: from.to_string(),
            to: to.to_string(),
            files,
            files_truncated,
            patch: String::from_utf8_lossy(&bytes).to_string(),
            truncated,
            bytes: returned,
        })
    }

    /// One file's content at one commit (read-only). Non-UTF-8 content is reported as binary and
    /// never lossily converted; the text is bounded by [`SHOW_MAX_BYTES`].
    pub fn show(&self, sha: &str, path: &RepoPath) -> Result<GitFileAtCommit, GitError> {
        validate_revision(sha)?;
        let spec = format!("{sha}:{}", path.as_str());
        let output = self.run(&["cat-file".to_string(), "blob".to_string(), spec])?;
        if !output.succeeded() {
            let stderr = output.stderr_tail();
            if stderr.contains("does not exist")
                || stderr.contains("Not a valid object name")
                || stderr.contains("path")
                || stderr.contains("invalid object")
            {
                return Err(GitError::new(
                    GitErrorKind::PathNotFound,
                    format!(
                        "{} does not exist at commit {}",
                        path.as_str(),
                        &sha[..sha.len().min(8)]
                    ),
                )
                .with_path(path.as_str()));
            }
            return Err(failed("cat-file", &output));
        }
        let mut bytes = output.stdout;
        let mut truncated = output.stdout_truncated;
        if bytes.len() > SHOW_MAX_BYTES {
            bytes.truncate(SHOW_MAX_BYTES);
            truncated = true;
        }
        let binary = bytes.contains(&0) || std::str::from_utf8(&bytes).is_err();
        let text = if binary {
            String::new()
        } else {
            String::from_utf8_lossy(&bytes).to_string()
        };
        Ok(GitFileAtCommit {
            sha: sha.to_string(),
            path: path.clone(),
            text,
            truncated,
            binary,
        })
    }

    /// The configured remotes, the current branch's upstream and its ahead/behind counts.
    pub fn remotes(&self) -> Result<GitRemotes, GitError> {
        let current = self.current_branch()?;
        let names = self.remote_names()?;
        let mut remotes = Vec::with_capacity(names.len());
        for name in names {
            let url = self
                .run(&["remote".to_string(), "get-url".to_string(), name.clone()])
                .ok()
                .filter(GitOutput::succeeded)
                .map(|output| display_url(&output.stdout_text()))
                .unwrap_or_default();
            let this_upstream = match current.as_deref() {
                Some(branch) => self.branch_upstream(branch, Some(&name))?,
                None => None,
            };
            let tracking = self.tracking_refs(&name)?;
            let (ahead, behind) = match this_upstream.as_ref() {
                Some(upstream) => self.ahead_behind(upstream)?,
                None => (0, 0),
            };
            remotes.push(RemoteEntry {
                name: name.clone(),
                url,
                upstream: this_upstream.map(|upstream| upstream.refname),
                ahead,
                behind,
                tracking,
            });
        }
        Ok(GitRemotes { current, remotes })
    }

    /// The checked-out branch's drift against one remote, observed read-only (no network).
    pub fn remote_position(&self, remote: &str) -> Result<RemotePosition, GitError> {
        validate_remote_name(remote)?;
        let names = self.remote_names()?;
        if !names.iter().any(|name| name == remote) {
            return Err(GitError::new(
                GitErrorKind::InvalidRemote,
                format!("no remote named {remote:?} is configured"),
            ));
        }
        let current = self.current_branch()?;
        let upstream = match current.as_deref() {
            Some(branch) => self.branch_upstream(branch, Some(remote))?,
            None => None,
        };
        let (ahead, behind) = match upstream.as_ref() {
            Some(upstream) => self.ahead_behind(upstream)?,
            None => (0, 0),
        };
        Ok(RemotePosition {
            current,
            upstream: upstream.map(|upstream| upstream.refname),
            ahead,
            behind,
        })
    }

    /// Run one network verb (fetch/pull/push) synchronously: argv-only, never forced, 120 s
    /// bounded, with the progress lines git produced and credentials redacted.
    ///
    /// The durable-job path uses [`GitRepo::remote_plan`] instead (same argv and preflight, run by
    /// the B3 job runner); this synchronous form is kept for the crate's own tests and any caller
    /// that genuinely wants the bounded one-shot.
    pub fn remote(
        &self,
        operation: RemoteOperation,
        remote: Option<&str>,
        branch: Option<&str>,
    ) -> Result<RemoteOutcome, GitError> {
        let started = Instant::now();
        let plan = self.remote_plan(operation, remote, branch)?;
        // A push with nothing ahead is already up to date; no network call is made.
        if operation == RemoteOperation::Push && plan.ahead == 0 {
            return Ok(RemoteOutcome {
                operation,
                remote: plan.remote,
                branch: plan.branch,
                ahead: plan.ahead,
                behind: plan.behind,
                up_to_date: true,
                updated: false,
                steps: Vec::new(),
                steps_truncated: false,
                duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            });
        }
        let output = self.run_remote(&plan.argv)?;
        let mut steps: Vec<RemoteStep> = Vec::new();
        let mut steps_truncated = false;
        push_remote_steps(
            &mut steps,
            &mut steps_truncated,
            operation.as_str(),
            &output,
        );
        if let Some(failure) = classify_remote_failure(
            operation,
            output.exit_code,
            &output.stderr_text(),
            output.timed_out,
        ) {
            return Err(failure);
        }
        let (up_to_date, updated) = plan.progress(&output);
        Ok(RemoteOutcome {
            operation,
            remote: plan.remote,
            branch: plan.branch,
            ahead: plan.ahead,
            behind: plan.behind,
            up_to_date,
            updated,
            steps,
            steps_truncated,
            duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        })
    }

    /// Resolve and validate one network verb **without any network access**: the remote, the
    /// checked-out/upstream state, the divergence refusal and the exact argv the operation needs.
    ///
    /// The durable remote job submits this argv to the B3 runner; a retry re-runs the same argv.
    /// Everything this method rejects is a typed refusal discovered before any work started.
    pub fn remote_plan(
        &self,
        operation: RemoteOperation,
        remote: Option<&str>,
        branch: Option<&str>,
    ) -> Result<RemotePlan, GitError> {
        if let Some(branch) = branch {
            validate_revision(branch)?;
        }
        let current = self.current_branch()?;
        let remote_name = self.resolve_remote(remote)?;
        if matches!(operation, RemoteOperation::Pull | RemoteOperation::Push) {
            let Some(current) = current.as_deref() else {
                return Err(GitError::new(
                    GitErrorKind::DetachedHead,
                    "this repository has a detached HEAD; check out a branch first",
                ));
            };
            if let Some(requested) = branch
                && requested != current
            {
                return Err(GitError::new(
                    GitErrorKind::InvalidBranch,
                    format!(
                        "the checked-out branch is {current:?}, so {requested:?} cannot be pulled or pushed"
                    ),
                ));
            }
        }
        let upstream = match (operation, current.as_deref()) {
            (RemoteOperation::Fetch, Some(branch)) => {
                self.branch_upstream(branch, Some(&remote_name))?
            }
            (RemoteOperation::Fetch, None) => None,
            (_, Some(branch)) => {
                let configured = self.branch_upstream(branch, Some(&remote_name))?;
                let explicit = branch.to_string();
                match configured {
                    Some(upstream) => Some(upstream),
                    None => {
                        // An explicit remote with a same-named remote-tracking branch is a usable
                        // upstream even before the local config records it.
                        let refname = format!("{remote_name}/{explicit}");
                        if self.rev_exists(&refname)? {
                            Some(UpstreamRef {
                                remote: remote_name.clone(),
                                branch: explicit,
                                refname,
                            })
                        } else {
                            None
                        }
                    }
                }
            }
            (_, None) => None,
        };
        if matches!(operation, RemoteOperation::Pull | RemoteOperation::Push) && upstream.is_none()
        {
            return Err(GitError::new(
                GitErrorKind::NoUpstream,
                "the checked-out branch has no upstream; set one with `git branch --set-upstream-to` first",
            ));
        }
        let (ahead, behind) = match upstream.as_ref() {
            Some(upstream) => self.ahead_behind(upstream)?,
            None => (0, 0),
        };
        let argv: Vec<String> = match operation {
            RemoteOperation::Fetch => vec![
                "fetch".to_string(),
                "--progress".to_string(),
                "--prune".to_string(),
                "--no-tags".to_string(),
                remote_name.clone(),
            ],
            RemoteOperation::Pull => {
                let upstream = upstream.as_ref().expect("pull requires an upstream");
                if ahead > 0 && behind > 0 {
                    return Err(GitError::new(
                        GitErrorKind::Diverged,
                        format!(
                            "the branch and {} have diverged ({ahead} ahead, {behind} behind); nothing was merged — reconcile explicitly",
                            upstream.refname
                        ),
                    ));
                }
                vec![
                    "pull".to_string(),
                    "--progress".to_string(),
                    "--ff-only".to_string(),
                    "--no-rebase".to_string(),
                    "--no-autostash".to_string(),
                    "--no-edit".to_string(),
                    "--no-tags".to_string(),
                    upstream.remote.clone(),
                    upstream.branch.clone(),
                ]
            }
            RemoteOperation::Push => {
                let upstream = upstream.as_ref().expect("push requires an upstream");
                if behind > 0 {
                    return Err(GitError::new(
                        GitErrorKind::Diverged,
                        format!(
                            "the branch is {behind} commit(s) behind {}; a push would not be a fast-forward and this engine never forces",
                            upstream.refname
                        ),
                    ));
                }
                vec![
                    "push".to_string(),
                    "--progress".to_string(),
                    "--porcelain".to_string(),
                    "--no-verify".to_string(),
                    upstream.remote.clone(),
                    format!("HEAD:{}", upstream.branch),
                ]
            }
        };
        Ok(RemotePlan {
            operation,
            remote: remote_name,
            branch: match operation {
                RemoteOperation::Fetch => None,
                _ => current,
            },
            upstream: upstream.map(|upstream| upstream.refname),
            ahead,
            behind,
            argv,
        })
    }

    fn run_remote(&self, args: &[String]) -> Result<GitOutput, GitError> {
        self.run_with(args, REMOTE_TIMEOUT, true)
    }

    fn remote_names(&self) -> Result<Vec<String>, GitError> {
        let output = self.run(&["remote".to_string()])?;
        fail_on(&output, "remote")?;
        Ok(output
            .stdout_text()
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect())
    }

    /// The current branch's upstream, when one is configured (optionally restricted to `remote`).
    fn branch_upstream(
        &self,
        branch: &str,
        only_remote: Option<&str>,
    ) -> Result<Option<UpstreamRef>, GitError> {
        let output = self.run(&[
            "for-each-ref".to_string(),
            "--format=%(upstream:short)%09%(upstream:remotename)".to_string(),
            format!("refs/heads/{branch}"),
        ])?;
        fail_on(&output, "for-each-ref")?;
        let text = output.stdout_text();
        let Some((short, remote)) = text.split_once('\t') else {
            return Ok(None);
        };
        let (short, remote) = (short.trim(), remote.trim());
        if short.is_empty() || remote.is_empty() {
            return Ok(None);
        }
        if let Some(only) = only_remote
            && remote != only
        {
            return Ok(None);
        }
        let Some((_, branch)) = short.split_once('/') else {
            return Ok(None);
        };
        Ok(Some(UpstreamRef {
            remote: remote.to_string(),
            branch: branch.to_string(),
            refname: short.to_string(),
        }))
    }

    fn tracking_refs(&self, remote: &str) -> Result<Vec<String>, GitError> {
        let output = self.run(&[
            "for-each-ref".to_string(),
            "--format=%(refname:short)".to_string(),
            format!("refs/remotes/{remote}"),
        ])?;
        fail_on(&output, "for-each-ref")?;
        let mut refs: Vec<String> = output
            .stdout_text()
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .take(100)
            .map(str::to_string)
            .collect();
        refs.sort();
        Ok(refs)
    }

    fn rev_exists(&self, reference: &str) -> Result<bool, GitError> {
        let output = self.run(&[
            "rev-parse".to_string(),
            "--verify".to_string(),
            "--quiet".to_string(),
            reference.to_string(),
        ])?;
        Ok(output.succeeded())
    }

    /// `ahead`, `behind` between HEAD and one upstream ref.
    fn ahead_behind(&self, upstream: &UpstreamRef) -> Result<(u32, u32), GitError> {
        let output = self.run(&[
            "rev-list".to_string(),
            "--left-right".to_string(),
            "--count".to_string(),
            format!("HEAD...{}", upstream.refname),
        ])?;
        fail_on(&output, "rev-list")?;
        let text = output.stdout_text();
        let mut parts = text.split_whitespace();
        let ahead = parts
            .next()
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        let behind = parts
            .next()
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        Ok((ahead, behind))
    }

    fn resolve_remote(&self, requested: Option<&str>) -> Result<String, GitError> {
        let names = self.remote_names()?;
        if let Some(name) = requested {
            let name = name.trim();
            if !valid_remote_name(name) {
                return Err(GitError::new(
                    GitErrorKind::InvalidRemote,
                    "remote names may only use [A-Za-z0-9._-] and must not start with '-'",
                ));
            }
            if !names.iter().any(|candidate| candidate == name) {
                return Err(GitError::new(
                    GitErrorKind::InvalidRemote,
                    format!("no remote named {name:?} is configured"),
                ));
            }
            return Ok(name.to_string());
        }
        if names.is_empty() {
            return Err(GitError::new(
                GitErrorKind::NoRemote,
                "this repository has no configured remote",
            ));
        }
        if let Some(branch) = self.current_branch()?
            && let Some(upstream) = self.branch_upstream(&branch, None)?
        {
            return Ok(upstream.remote);
        }
        if names.len() == 1 {
            return Ok(names[0].clone());
        }
        Err(GitError::new(
            GitErrorKind::InvalidRequest,
            format!(
                "this repository has {} remotes; name the remote to use",
                names.len()
            ),
        ))
    }

    fn commit_files(&self, sha: &str) -> Result<CommitFiles, GitError> {
        let status = self.run(&[
            "show".to_string(),
            "--format=".to_string(),
            "--name-status".to_string(),
            "-z".to_string(),
            "-M".to_string(),
            "-m".to_string(),
            "--first-parent".to_string(),
            sha.to_string(),
        ])?;
        fail_on(&status, "show")?;
        let numstat = self.run(&[
            "show".to_string(),
            "--format=".to_string(),
            "--numstat".to_string(),
            "-z".to_string(),
            "-M".to_string(),
            "-m".to_string(),
            "--first-parent".to_string(),
            sha.to_string(),
        ])?;
        fail_on(&numstat, "show")?;
        let stats = parse_numstat(&numstat.stdout);
        Ok(parse_commit_name_status(&status.stdout, &stats))
    }

    // ── internals ────────────────────────────────────────────────────────────────────────

    fn run(&self, args: &[String]) -> Result<GitOutput, GitError> {
        self.run_with(args, GIT_TIMEOUT, false)
    }

    fn run_with(
        &self,
        args: &[String],
        timeout: Duration,
        network: bool,
    ) -> Result<GitOutput, GitError> {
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
        if network {
            // No credential prompt of any kind: the terminal prompt is off, the credential
            // manager cannot open an interactive window, and a missing credential fails fast
            // instead of hanging on a GUI dialog.
            command.env("GCM_INTERACTIVE", "never").env("LC_ALL", "C");
        }
        crate::process::hide_console(&mut command);
        run_limited(command, timeout)
    }

    /// Run one bounded git invocation with `-C <dir>` (a linked worktree or a submodule).
    fn run_in(&self, dir: &Path, args: &[String]) -> Result<GitOutput, GitError> {
        let mut command = Command::new("git");
        command
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_PAGER", "cat")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        crate::process::hide_console(&mut command);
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
        let mut rows = parse_name_status(&output.stdout)?;
        // An unmerged path appears in `--name-status` (sometimes twice, as `U` and `M`) but plain
        // `git diff` emits a combined `diff --cc` patch for it. The hunk/line editor is for one
        // side; conflict resolution belongs to the Merge surface, so every row for an unmerged path
        // is removed, not just the `U` row.
        let unmerged: std::collections::HashSet<String> = rows
            .iter()
            .filter(|row| row.status == GitFileStatus::Unmerged)
            .map(|row| row.path.clone())
            .collect();
        rows.retain(|row| row.status != GitFileStatus::Unmerged && !unmerged.contains(&row.path));
        Ok(rows)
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
        let chunks: Vec<Vec<u8>> = split_diff_chunks(&output.stdout)
            .into_iter()
            .filter(|chunk| {
                !chunk.starts_with(b"diff --cc ") && !chunk.starts_with(b"diff --combined ")
            })
            .collect();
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
    if branch.contains("..") || branch.contains('@') || branch.ends_with('/') {
        return false;
    }
    chars
        .iter()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '/' | '-'))
}

/// Validate a branch name and return the typed refusal instead of a bool.
fn validate_branch_name(branch: &str) -> Result<(), GitError> {
    if valid_branch_name(branch) {
        return Ok(());
    }
    Err(GitError::new(
        GitErrorKind::InvalidBranch,
        "branch names may only use [A-Za-z0-9._/-], must start with a letter or digit and may not contain '..', '@' or end with '/'",
    ))
}

/// One `.gitmodules` declaration, joined by path.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct SubmoduleDeclaration {
    path: Option<String>,
    url: Option<String>,
    branch: Option<String>,
}

/// True when `value` is a plausible tag name: no leading `-`, no whitespace/control characters, none
/// of git's forbidden ref characters (`~ ^ : ? * [ \`), no `..`, no `@{`, no leading/trailing `/` or
/// `.` and no `//`, and at most [`TAG_NAME_MAX_CHARS`].
fn valid_tag_name(value: &str) -> bool {
    if value.is_empty() || value.chars().count() > TAG_NAME_MAX_CHARS {
        return false;
    }
    if value.starts_with('-') || value.starts_with('/') || value.ends_with('/') {
        return false;
    }
    if value.ends_with('.') || value.contains("..") || value.contains("@{") || value.contains("//")
    {
        return false;
    }
    value.chars().all(|character| {
        !character.is_ascii_control()
            && !character.is_whitespace()
            && !matches!(character, '~' | '^' | ':' | '?' | '*' | '[' | '\\')
    })
}

fn validate_tag_name(value: &str) -> Result<(), GitError> {
    if valid_tag_name(value) {
        return Ok(());
    }
    Err(GitError::new(
        GitErrorKind::InvalidTag,
        format!(
            "{value:?} is not a valid tag name: it must be non-empty, at most {TAG_NAME_MAX_CHARS} characters, and free of whitespace, `-` at the start, `..`, `@{{`, `//` and git's reserved ref characters"
        ),
    ))
}

/// True when the path is an absolute, non-empty Windows/Unix path string that git can receive as a
/// positional argument without being parsed as an option.
fn valid_worktree_path(value: &str) -> bool {
    if value.is_empty() || value.chars().count() > WORKTREE_PATH_MAX_CHARS {
        return false;
    }
    let native = Path::new(value);
    native.is_absolute() && !value.starts_with('-') && !value.chars().any(char::is_control)
}

fn validate_worktree_path(value: &str) -> Result<(), GitError> {
    if valid_worktree_path(value) {
        return Ok(());
    }
    Err(GitError::new(
        GitErrorKind::InvalidWorktreePath,
        format!(
            "{value:?} is not an absolute worktree path the engine can use (at most {WORKTREE_PATH_MAX_CHARS} characters, no control characters)"
        ),
    ))
}

/// Compare two paths from git/the OS for identity (case-insensitive only where the platform is).
fn paths_equal(left: &str, right: &str) -> bool {
    let left = Path::new(left);
    let right = Path::new(right);
    if left == right {
        return true;
    }
    #[cfg(windows)]
    {
        let normalize = |path: &Path| {
            path.to_string_lossy()
                .replace('\\', "/")
                .to_ascii_lowercase()
                .trim_end_matches('/')
                .to_string()
        };
        normalize(left) == normalize(right)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// One `git worktree list --porcelain` block being parsed.
#[derive(Debug, Default)]
struct WorktreePending {
    path: String,
    head: String,
    branch: Option<String>,
    detached: bool,
    bare: bool,
    locked: bool,
    lock_reason: Option<String>,
    prunable: bool,
    prune_reason: Option<String>,
}

impl WorktreePending {
    fn finish(self, rows: &mut Vec<GitWorktree>, current: Option<&str>) {
        if self.path.is_empty() {
            return;
        }
        rows.push(GitWorktree {
            short: self.head.chars().take(7).collect(),
            current: current.is_some_and(|current| paths_equal(current, &self.path)),
            main: rows.is_empty(),
            path: self.path,
            head: self.head,
            branch: self.branch,
            detached: self.detached,
            bare: self.bare,
            locked: self.locked,
            lock_reason: self.lock_reason,
            prunable: self.prunable,
            prune_reason: self.prune_reason,
        });
    }
}

/// Parse `git worktree list --porcelain` into rows, flagging the current and main worktrees.
fn parse_worktree_list(text: &str, current: Option<&str>) -> Vec<GitWorktree> {
    let mut rows: Vec<GitWorktree> = Vec::new();
    let mut pending: Option<WorktreePending> = None;
    for line in text.lines() {
        if line.trim().is_empty() {
            if let Some(entry) = pending.take() {
                entry.finish(&mut rows, current);
            }
            continue;
        }
        let (key, value) = match line.split_once(' ') {
            Some((key, value)) => (key, Some(value.trim())),
            None => (line.trim(), None),
        };
        match key {
            "worktree" => {
                if let Some(entry) = pending.take() {
                    entry.finish(&mut rows, current);
                }
                pending = Some(WorktreePending {
                    path: value.unwrap_or_default().to_string(),
                    ..WorktreePending::default()
                });
            }
            "HEAD" => {
                if let Some(entry) = pending.as_mut() {
                    entry.head = value.unwrap_or_default().to_string();
                }
            }
            "branch" => {
                if let Some(entry) = pending.as_mut() {
                    entry.branch = value
                        .and_then(|value| value.strip_prefix("refs/heads/"))
                        .map(str::to_string);
                }
            }
            "detached" => {
                if let Some(entry) = pending.as_mut() {
                    entry.detached = true;
                }
            }
            "bare" => {
                if let Some(entry) = pending.as_mut() {
                    entry.bare = true;
                }
            }
            "locked" => {
                if let Some(entry) = pending.as_mut() {
                    entry.locked = true;
                    entry.lock_reason = value.filter(|value| !value.is_empty()).map(str::to_string);
                }
            }
            "prunable" => {
                if let Some(entry) = pending.as_mut() {
                    entry.prunable = true;
                    entry.prune_reason =
                        value.filter(|value| !value.is_empty()).map(str::to_string);
                }
            }
            _ => {}
        }
    }
    if let Some(entry) = pending.take() {
        entry.finish(&mut rows, current);
    }
    rows
}

fn validate_remote_name(remote: &str) -> Result<(), GitError> {
    if valid_remote_name(remote) {
        return Ok(());
    }
    Err(GitError::new(
        GitErrorKind::InvalidRemote,
        "remote names may only use [A-Za-z0-9._-] and must not start with '-'",
    ))
}

fn branch_not_found(name: &str) -> GitError {
    GitError::new(
        GitErrorKind::BranchNotFound,
        format!("no local branch named {name:?} exists"),
    )
}

/// Split `origin/main` into a validated `(remote, branch)` pair.
fn split_upstream(upstream: &str) -> Result<(String, String), GitError> {
    let trimmed = upstream.trim();
    let Some((remote, branch)) = trimmed.split_once('/') else {
        return Err(GitError::new(
            GitErrorKind::InvalidRequest,
            "an upstream must be a remote-tracking ref like \"origin/main\"",
        ));
    };
    validate_remote_name(remote)?;
    validate_branch_name(branch)?;
    Ok((remote.to_string(), branch.to_string()))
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

/// The last non-empty line git itself printed (stdout first, then stderr), credentials redacted and
/// bounded by [`OPERATION_SUMMARY_MAX`]. This is a human summary, never a rule: callers read the
/// typed outcome, not this string.
fn operation_summary(output: &GitOutput, action: &str) -> String {
    let stdout = output.stdout_text();
    let stderr = output.stderr_tail();
    let line = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .or_else(|| stderr.lines().rev().find(|line| !line.trim().is_empty()));
    match line {
        Some(line) => {
            let redacted = redact_credentials(line.trim());
            let bounded: String = redacted.chars().take(OPERATION_SUMMARY_MAX).collect();
            if bounded.is_empty() {
                format!("git {action} finished")
            } else {
                bounded
            }
        }
        None => format!("git {action} finished"),
    }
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
        if at_line_start
            && (raw[index..].starts_with(b"diff --git ")
                || raw[index..].starts_with(b"diff --cc ")
                || raw[index..].starts_with(b"diff --combined "))
            && !current.is_empty()
        {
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

// ── merge conflicts (gap phase merge-conflict editor) ────────────────────────────────────────────

/// The git operation that is in progress and owns a conflict work tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConflictOperation {
    /// `git merge` stopped on a conflict (`MERGE_HEAD`).
    Merge,
    /// `git rebase` stopped on a conflict (`rebase-merge/` or `rebase-apply/` with `rebasing`).
    Rebase,
    /// `git cherry-pick` stopped on a conflict (`CHERRY_PICK_HEAD`).
    CherryPick,
    /// `git revert` stopped on a conflict (`REVERT_HEAD`).
    Revert,
    /// `git am` stopped on a conflict (`rebase-apply/` with an `applying` marker).
    Am,
}

impl ConflictOperation {
    /// The stable wire string (`merge` / `rebase` / `cherry_pick` / `revert` / `am`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Rebase => "rebase",
            Self::CherryPick => "cherry_pick",
            Self::Revert => "revert",
            Self::Am => "am",
        }
    }

    /// Parse the wire string; unknown words are `None` (never a guess).
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "merge" => Some(Self::Merge),
            "rebase" => Some(Self::Rebase),
            "cherry_pick" => Some(Self::CherryPick),
            "revert" => Some(Self::Revert),
            "am" => Some(Self::Am),
            _ => None,
        }
    }

    /// The `--abort` argument vector for this operation (argv only, never a shell).
    #[must_use]
    pub fn abort_argv(self) -> [&'static str; 2] {
        match self {
            Self::Merge => ["merge", "--abort"],
            Self::Rebase => ["rebase", "--abort"],
            Self::CherryPick => ["cherry-pick", "--abort"],
            Self::Revert => ["revert", "--abort"],
            Self::Am => ["am", "--abort"],
        }
    }

    /// The `--continue` argument vector for this operation, with the editor disabled through
    /// `-c core.editor=true` so continuing never blocks a daemon request on an interactive editor.
    #[must_use]
    pub fn continue_argv(self) -> [&'static str; 4] {
        match self {
            Self::Merge => ["-c", "core.editor=true", "merge", "--continue"],
            Self::Rebase => ["-c", "core.editor=true", "rebase", "--continue"],
            Self::CherryPick => ["-c", "core.editor=true", "cherry-pick", "--continue"],
            Self::Revert => ["-c", "core.editor=true", "revert", "--continue"],
            Self::Am => ["-c", "core.editor=true", "am", "--continue"],
        }
    }
}

/// One of the three history integrations the SCM surface can start in-app.
///
/// Each runs git's own argv (never a shell string), never forces and never autostashes; a conflict
/// leaves the ordinary [`ConflictOperation`] state that the merge-conflict editor resolves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StartOperation {
    /// `git merge --no-edit <target>`.
    Merge,
    /// `git rebase <target>` (non-interactive).
    Rebase,
    /// `git cherry-pick --no-edit <target>`.
    CherryPick,
}

impl StartOperation {
    /// The stable wire string (`merge` / `rebase` / `cherry_pick`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Rebase => "rebase",
            Self::CherryPick => "cherry_pick",
        }
    }

    /// Parse the wire string; `revert` and unknown words are `None` (a revert has its own verb).
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "merge" => Some(Self::Merge),
            "rebase" => Some(Self::Rebase),
            "cherry_pick" => Some(Self::CherryPick),
            _ => None,
        }
    }

    /// The argument vector for `git <verb> <target>` (argv only, never a shell).
    ///
    /// The editor is disabled (`core.editor=true` plus `--no-edit` where git has the flag) so a
    /// daemon request can never block on an interactive editor, and `--no-autostash` keeps the
    /// engine's "never implicitly stash or force" rule for the verbs that read that config.
    #[must_use]
    pub fn start_argv(self, target: &str) -> Vec<String> {
        let mut argv: Vec<String> = ["-c", "core.editor=true"]
            .iter()
            .map(|arg| (*arg).to_string())
            .collect();
        match self {
            Self::Merge => {
                argv.extend(["merge", "--no-edit", "--no-autostash"].map(String::from));
            }
            Self::Rebase => {
                argv.extend(["rebase", "--no-autostash"].map(String::from));
            }
            Self::CherryPick => {
                argv.extend(["cherry-pick", "--no-edit"].map(String::from));
            }
        }
        argv.push(target.to_string());
        argv
    }

    /// The in-progress operation this start creates when git stops on a conflict.
    #[must_use]
    pub const fn conflict_operation(self) -> ConflictOperation {
        match self {
            Self::Merge => ConflictOperation::Merge,
            Self::Rebase => ConflictOperation::Rebase,
            Self::CherryPick => ConflictOperation::CherryPick,
        }
    }
}

/// What one history-mutating operation (a start verb or a revert) left behind.
///
/// A completed operation reports the new `HEAD` and no in-progress operation; a stopped one
/// reports the operation that is now in progress and how many paths are conflicted. The two are
/// mutually exclusive, so a caller can never mistake a conflict for a success.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitOperationOutcome {
    /// The new `HEAD` when the operation completed; `None` when it stopped.
    pub head: Option<String>,
    /// The operation still in progress when git stopped; `None` on success.
    pub in_progress: Option<ConflictOperation>,
    /// The number of unmerged (conflicted) paths after the command (0 on success).
    pub conflicts: usize,
    /// git's own last output line (credentials redacted, bounded); a human summary, not a rule.
    pub summary: String,
    /// The wall clock, in milliseconds.
    pub duration_ms: u64,
}

impl GitOperationOutcome {
    /// True when the command completed and nothing is left in progress.
    #[must_use]
    pub fn completed(&self) -> bool {
        self.in_progress.is_none()
    }
}

/// How a conflicted path is resolved by choosing one whole side rather than editing text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConflictAction {
    /// Keep our stage (`git checkout --ours -- <path>`, then stage).
    KeepOurs,
    /// Keep their stage (`git checkout --theirs -- <path>`, then stage).
    KeepTheirs,
    /// Delete the path (`git rm -f -- <path>`).
    Delete,
}

impl ConflictAction {
    /// The stable wire string (`keep_ours` / `keep_theirs` / `delete`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::KeepOurs => "keep_ours",
            Self::KeepTheirs => "keep_theirs",
            Self::Delete => "delete",
        }
    }

    /// Parse the wire string; unknown words are `None` (never a guess).
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "keep_ours" => Some(Self::KeepOurs),
            "keep_theirs" => Some(Self::KeepTheirs),
            "delete" => Some(Self::Delete),
            _ => None,
        }
    }
}

/// The outcome of a whole-side conflict resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictActionOutcome {
    /// The action that ran.
    pub action: ConflictAction,
    /// True when the path's unmerged stages are gone (it is staged at stage 0, or its deletion is
    /// staged).
    pub staged: bool,
    /// True when the action deleted the path.
    pub deleted: bool,
    /// The number of conflicted paths remaining afterwards.
    pub remaining: usize,
}

/// A work-tree conflict read: the copy, its parsed regions and an optional stated note.
type ConflictWorktreeRead = (
    Option<ConflictWorktree>,
    Vec<ConflictRegion>,
    Option<String>,
);

/// The two-letter status pair git reports for an unmerged path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConflictCode {
    /// `UU` — both sides modified the path.
    BothModified,
    /// `AA` — both sides added the path.
    BothAdded,
    /// `DU` — our side deleted the path, their side modified it.
    DeletedByUs,
    /// `UD` — their side deleted the path, our side modified it.
    DeletedByThem,
    /// `AU` — only our side added the path.
    AddedByUs,
    /// `UA` — only their side added the path.
    AddedByThem,
    /// `DD` — both sides deleted the path.
    BothDeleted,
    /// A code this build does not know (reported as such, never guessed).
    Unknown,
}

impl ConflictCode {
    /// The stable wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BothModified => "both_modified",
            Self::BothAdded => "both_added",
            Self::DeletedByUs => "deleted_by_us",
            Self::DeletedByThem => "deleted_by_them",
            Self::AddedByUs => "added_by_us",
            Self::AddedByThem => "added_by_them",
            Self::BothDeleted => "both_deleted",
            Self::Unknown => "unknown",
        }
    }

    /// Map git's two-letter unmerged status pair (`UU`, `AA`, `DU`, `UD`, `AU`, `UA`, `DD`).
    #[must_use]
    pub fn from_xy(xy: &str) -> Self {
        match xy {
            "UU" => Self::BothModified,
            "AA" => Self::BothAdded,
            "DU" => Self::DeletedByUs,
            "UD" => Self::DeletedByThem,
            "AU" => Self::AddedByUs,
            "UA" => Self::AddedByThem,
            "DD" => Self::BothDeleted,
            _ => Self::Unknown,
        }
    }

    /// Derive the code from the set of unmerged stages that exist in the index.
    ///
    /// The mapping is git's own: both modified (1,2,3), both added (2,3), deleted by us (1,3),
    /// deleted by them (1,2), added by us (2), added by them (3), both deleted (1).
    #[must_use]
    pub fn from_stages(has_base: bool, has_ours: bool, has_theirs: bool) -> Self {
        match (has_base, has_ours, has_theirs) {
            (true, true, true) => Self::BothModified,
            (false, true, true) => Self::BothAdded,
            (true, false, true) => Self::DeletedByUs,
            (true, true, false) => Self::DeletedByThem,
            (false, true, false) => Self::AddedByUs,
            (false, false, true) => Self::AddedByThem,
            (true, false, false) => Self::BothDeleted,
            (false, false, false) => Self::Unknown,
        }
    }
}

/// The index mode class of an unmerged path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConflictKind {
    /// A regular file (mode `100644`/`100755`): the editor can edit it.
    Text,
    /// A symbolic link (mode `120000`): edited in the terminal, never here.
    Symlink,
    /// A submodule gitlink (mode `160000`): edited in the terminal, never here.
    Submodule,
    /// A mode this build does not classify (refused, never guessed).
    Unknown,
}

impl ConflictKind {
    /// The stable wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Symlink => "symlink",
            Self::Submodule => "submodule",
            Self::Unknown => "unknown",
        }
    }

    /// The kind of an index mode string (`100644`, `120000`, `160000`, …).
    #[must_use]
    pub fn from_mode(mode: &str) -> Self {
        match mode {
            "100644" | "100755" => Self::Text,
            "120000" => Self::Symlink,
            "160000" => Self::Submodule,
            _ => Self::Unknown,
        }
    }
}

/// The line-ending style the conflict parser observed in the work-tree copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConflictEol {
    /// Every terminator is `\n`.
    Lf,
    /// Every terminator is `\r\n`.
    Crlf,
    /// Every terminator is `\r` (the legacy Mac form).
    Cr,
    /// More than one terminator style appears.
    Mixed,
}

impl ConflictEol {
    /// The stable wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "lf",
            Self::Crlf => "crlf",
            Self::Cr => "cr",
            Self::Mixed => "mixed",
        }
    }
}

/// One unmerged index entry (`git ls-files -u`): a stage, its mode and its object id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnmergedEntry {
    /// The stage number: 1 base, 2 ours, 3 theirs.
    pub stage: u8,
    /// The index mode (`100644`, `120000`, `160000`, …).
    pub mode: String,
    /// The full object id.
    pub oid: String,
}

/// The work-tree copy of a conflicted file and the marker regions parsed from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictWorktree {
    /// The byte length of the file.
    pub bytes: u64,
    /// SHA-256 of the raw bytes (the resolve route's `base_sha256` guard).
    pub sha256: FileDigest,
    /// The decoded UTF-8 text, exactly as on disk (a UTF-8 BOM stays as `U+FEFF`). Empty when
    /// `readable` is false (a binary copy, or a copy above the editor's read cap).
    pub text: String,
    /// True when the copy was loaded as UTF-8 text; false for a binary copy or an unread oversize
    /// copy.
    pub readable: bool,
    /// True when the copy was loaded but is not UTF-8 text (NUL bytes or invalid UTF-8).
    pub binary: bool,
    /// True when the file starts with a UTF-8 BOM.
    pub bom: bool,
    /// The observed line-ending style.
    pub eol: ConflictEol,
    /// True when the file ends with a line terminator.
    pub trailing_newline: bool,
    /// True when at least one conflict block was parsed from the standard markers.
    pub markers: bool,
}

/// One conflict block parsed from the work-tree copy's `<<<<<<<` … `>>>>>>>` markers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictRegion {
    /// The zero-based region index (the file order).
    pub index: u32,
    /// The UTF-16 code-unit offset of the region's `<<<<<<<` line start in
    /// [`ConflictWorktree::text`] (JavaScript's `String.prototype.slice` unit).
    pub start: u32,
    /// The UTF-16 code-unit offset one past the region's `>>>>>>>` line terminator.
    pub end: u32,
    /// The 1-based line number of the `<<<<<<<` marker.
    pub start_line: u32,
    /// The 1-based line number of the `>>>>>>>` marker.
    pub end_line: u32,
    /// Our side's lines (terminators included).
    pub ours_text: String,
    /// The diff3 base lines when the file was produced with `merge.conflictStyle=diff3`/`zdiff3`.
    pub base_text: Option<String>,
    /// Their side's lines (terminators included).
    pub theirs_text: String,
}

/// A parsed conflict-marker view of one text file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedConflictText {
    /// True when the text starts with a UTF-8 BOM.
    pub bom: bool,
    /// The observed line-ending style.
    pub eol: ConflictEol,
    /// True when the text ends with a line terminator.
    pub trailing_newline: bool,
    /// True when at least one conflict block was parsed.
    pub markers: bool,
    /// The conflict blocks, in file order.
    pub regions: Vec<ConflictRegion>,
}

/// One conflicted path in the listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitConflictFile {
    /// The repository-relative path.
    pub path: RepoPath,
    /// git's unmerged status pair, mapped.
    pub code: ConflictCode,
    /// The index mode class.
    pub kind: ConflictKind,
    /// True when the work-tree copy exists (a `DD` conflict has none).
    pub worktree_present: bool,
}

/// The conflicted files and the operation that owns them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitConflicts {
    /// The in-progress operation, when one was detected.
    pub operation: Option<ConflictOperation>,
    /// The conflicted files, in git's path order, capped at [`CONFLICT_FILES_MAX`].
    pub files: Vec<GitConflictFile>,
    /// True when the file list was cut at the cap.
    pub truncated: bool,
}

/// One present stage blob of a conflicted file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitConflictSide {
    /// The stage number: 1 base, 2 ours, 3 theirs.
    pub stage: u8,
    /// The index mode as git reports it (`100644`, `120000`, `160000`, …).
    pub mode: String,
    /// The full object id.
    pub oid: String,
    /// The byte length (0 for a submodule gitlink, whose object is a commit, not a blob).
    pub bytes: u64,
    /// The decoded UTF-8 text. Empty when `readable` is false.
    pub text: String,
    /// True when the blob was loaded as UTF-8 text.
    pub readable: bool,
    /// True when the blob was loaded but is not UTF-8 text (NUL bytes or invalid UTF-8).
    pub binary: bool,
    /// SHA-256 of the raw blob bytes when they were read; `None` when the blob was not read (a
    /// submodule gitlink or an oversize blob).
    pub digest: Option<FileDigest>,
    /// The symbolic link's target text for a symlink side, when the blob decodes as UTF-8. The
    /// target is the blob content itself; the link is never dereferenced.
    pub target: Option<String>,
}

/// The `.gitattributes` values that decide how git wrote a file's conflict markers.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConflictAttributes {
    /// The marker length honoured for this path (git's default 7 when no valid attribute is set).
    pub marker_size: u16,
    /// The raw `conflict-marker-size` attribute value, when one is set.
    pub marker_attribute: Option<String>,
    /// The raw `merge` attribute value, when one is set (a custom or built-in merge driver name).
    pub merge_attribute: Option<String>,
    /// A stated fallback reason when the attributes could not be honoured as written.
    pub note: Option<String>,
}

/// The full conflict data of one file: the present stage blobs, the work-tree copy and its parsed
/// marker regions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitConflictFileData {
    /// The repository-relative path.
    pub path: RepoPath,
    /// git's unmerged status pair, mapped.
    pub code: ConflictCode,
    /// The index mode class.
    pub kind: ConflictKind,
    /// The in-progress operation, when one was detected.
    pub operation: Option<ConflictOperation>,
    /// The stage-1 (common ancestor) blob, when it exists.
    pub base: Option<GitConflictSide>,
    /// The stage-2 (ours) blob, when it exists.
    pub ours: Option<GitConflictSide>,
    /// The stage-3 (theirs) blob, when it exists.
    pub theirs: Option<GitConflictSide>,
    /// The work-tree copy, when it exists. A symlink or submodule copy is not read (the link is
    /// never dereferenced), so it is absent with a `note`.
    pub worktree: Option<ConflictWorktree>,
    /// The parsed marker regions (empty when the copy has no markers).
    pub regions: Vec<ConflictRegion>,
    /// The marker length parsed from the copy (git's default 7 unless `.gitattributes` changed it).
    pub marker_size: u16,
    /// The raw `conflict-marker-size` attribute value, when one is set.
    pub marker_attribute: Option<String>,
    /// The raw `merge` attribute value, when one is set.
    pub merge_attribute: Option<String>,
    /// A stated fallback reason when the attributes could not be honoured as written.
    pub marker_note: Option<String>,
    /// A stated note about the read (a binary copy, an unread oversize copy, a symlink/submodule
    /// copy that is deliberately not read, a partial stage read).
    pub note: Option<String>,
}

/// The outcome of continuing an in-progress operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContinueOutcome {
    /// The operation that was continued.
    pub operation: ConflictOperation,
    /// The operation still in progress after the continue (a rebase stops again at the next
    /// commit), or `None` when the operation finished.
    pub next: Option<ConflictOperation>,
    /// The number of conflicted paths remaining (a later rebase step may introduce new ones).
    pub remaining: usize,
}

/// Split a text's lines, keeping each terminator. Returns `(start_byte, end_byte)` pairs.
fn line_slices(text: &str) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut slices = Vec::new();
    let mut start = 0_usize;
    let mut index = 0_usize;
    while index < bytes.len() {
        match bytes[index] {
            b'\n' => {
                slices.push((start, index + 1));
                index += 1;
                start = index;
            }
            b'\r' => {
                if bytes.get(index + 1) == Some(&b'\n') {
                    slices.push((start, index + 2));
                    index += 2;
                } else {
                    slices.push((start, index + 1));
                    index += 1;
                }
                start = index;
            }
            _ => index += 1,
        }
    }
    if start < bytes.len() {
        slices.push((start, bytes.len()));
    }
    slices
}

/// The marker shape of one conflict-marker line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Marker {
    /// `<<<<<<<`
    Start,
    /// `|||||||` (the diff3 base marker)
    Base,
    /// `=======`
    Separator,
    /// `>>>>>>>`
    End,
}

/// One repeated marker character run (`<<<<<<<`, `|||||||`, `=======`, `>>>>>>>` at any length).
fn marker_run(byte: u8, size: u16) -> String {
    std::iter::repeat_n(char::from(byte), usize::from(size)).collect()
}

/// Classify a line (terminator stripped) as one of the conflict markers of `marker_size` characters.
///
/// Exactly `marker_size` marker characters followed by end-of-line, a space or a tab is a marker;
/// another run length is ordinary text (a different marker size is never guessed).
fn marker_of(content: &str, marker_size: u16) -> Option<Marker> {
    let width = usize::from(marker_size);
    if width == 0 {
        return None;
    }
    let bytes = content.as_bytes();
    let first = *bytes.first()?;
    let marker = match first {
        b'<' => Marker::Start,
        b'|' => Marker::Base,
        b'=' => Marker::Separator,
        b'>' => Marker::End,
        _ => return None,
    };
    let run = bytes.iter().take_while(|byte| **byte == first).count();
    if run != width {
        return None;
    }
    let rest = &content[width..];
    if rest.is_empty() || rest.starts_with([' ', '\t']) {
        Some(marker)
    } else {
        None
    }
}

/// Strip a line's terminating `\r\n`, `\n` or `\r`.
fn strip_terminator(line: &str) -> &str {
    line.strip_suffix("\r\n")
        .or_else(|| line.strip_suffix('\n'))
        .or_else(|| line.strip_suffix('\r'))
        .unwrap_or(line)
}

/// The UTF-16 length of a string (the unit the wire's region offsets use).
fn utf16_len(text: &str) -> u32 {
    u32::try_from(text.encode_utf16().count()).unwrap_or(u32::MAX)
}

/// The marker-parse phase of one open conflict block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MarkerPhase {
    Ours,
    Base,
    Theirs,
}

/// One open conflict block while parsing.
struct OpenRegion {
    start: u32,
    start_line: u32,
    ours: String,
    base: Option<String>,
    theirs: String,
    phase: MarkerPhase,
}

/// Parse the standard seven-character conflict markers of one decoded text.
///
/// The parser is strictly structural: a `<<<<<<<` line opens a region, the optional `|||||||` line
/// switches to the base, `=======` switches to theirs and `>>>>>>>` closes it. Outside a region only
/// `<<<<<<<` is special (an equals-sign line in ordinary text is content). A nested `<<<<<<<`, an
/// end before a separator, a separator outside a region, an unterminated region or more than
/// [`CONFLICT_REGIONS_MAX`] regions is a typed [`GitErrorKind::ConflictMarkers`] refusal with the
/// line number — a malformed file is never resolved by guessing.
///
/// # Errors
///
/// Returns the typed marker refusal described above.
pub fn parse_conflict_markers(text: &str) -> Result<ParsedConflictText, GitError> {
    parse_conflict_markers_with_size(text, CONFLICT_MARKER_SIZE_DEFAULT)
}

/// Parse conflict markers of `marker_size` characters (git's `conflict-marker-size` attribute).
///
/// The same strict rules as [`parse_conflict_markers`] apply; a line is a marker only when exactly
/// `marker_size` marker characters are followed by end-of-line, a space or a tab. A marker size of
/// zero or above [`CONFLICT_MARKER_SIZE_MAX`] is a typed refusal, never a scan.
///
/// # Errors
///
/// Returns the typed marker refusal described above, or the marker-size refusal.
pub fn parse_conflict_markers_with_size(
    text: &str,
    marker_size: u16,
) -> Result<ParsedConflictText, GitError> {
    if marker_size == 0 || marker_size > CONFLICT_MARKER_SIZE_MAX {
        return Err(GitError::new(
            GitErrorKind::ConflictMarkers,
            format!(
                "conflict-marker-size {marker_size} is outside this parser's 1..={CONFLICT_MARKER_SIZE_MAX} range"
            ),
        ));
    }
    let start_marker = marker_run(b'<', marker_size);
    let base_marker = marker_run(b'|', marker_size);
    let separator_marker = marker_run(b'=', marker_size);
    let end_marker = marker_run(b'>', marker_size);
    let bom = text.starts_with('\u{feff}');
    let offset = if bom { '\u{feff}'.len_utf8() } else { 0 };
    let body = &text[offset..];
    let mut regions: Vec<ConflictRegion> = Vec::new();
    let mut open: Option<OpenRegion> = None;
    let mut crlf = false;
    let mut lf = false;
    let mut cr = false;
    let mut trailing_newline = false;
    let mut utf16 = if bom { 1_u32 } else { 0_u32 };
    let mut line_number = 0_u32;
    for (start_byte, end_byte) in line_slices(body) {
        line_number = line_number.saturating_add(1);
        let line = &body[start_byte..end_byte];
        let content = strip_terminator(line);
        let line_utf16 = utf16_len(line);
        let line_start = utf16;
        utf16 = utf16.saturating_add(line_utf16);
        if line.ends_with("\r\n") {
            crlf = true;
        } else if line.ends_with('\n') {
            lf = true;
        } else if line.ends_with('\r') {
            cr = true;
        }
        trailing_newline = line.ends_with('\n') || line.ends_with('\r');
        match (open.as_mut(), marker_of(content, marker_size)) {
            (None, Some(Marker::Start)) => {
                open = Some(OpenRegion {
                    start: line_start,
                    start_line: line_number,
                    ours: String::new(),
                    base: None,
                    theirs: String::new(),
                    phase: MarkerPhase::Ours,
                });
            }
            (None, _) => {}
            (Some(state), Some(Marker::Start)) => {
                return Err(GitError::new(
                    GitErrorKind::ConflictMarkers,
                    format!(
                        "nested conflict marker at line {line_number} (the block opened at line {}); refusing to guess the regions",
                        state.start_line
                    ),
                ));
            }
            (Some(state), Some(Marker::Base)) => {
                if state.phase != MarkerPhase::Ours {
                    return Err(GitError::new(
                        GitErrorKind::ConflictMarkers,
                        format!(
                            "base marker `{base_marker}` at line {line_number} is out of order (block opened at line {})",
                            state.start_line
                        ),
                    ));
                }
                state.phase = MarkerPhase::Base;
                state.base = Some(String::new());
            }
            (Some(state), Some(Marker::Separator)) => {
                if state.phase != MarkerPhase::Ours && state.phase != MarkerPhase::Base {
                    return Err(GitError::new(
                        GitErrorKind::ConflictMarkers,
                        format!(
                            "second `{separator_marker}` at line {line_number} (block opened at line {})",
                            state.start_line
                        ),
                    ));
                }
                state.phase = MarkerPhase::Theirs;
            }
            (Some(state), Some(Marker::End)) => {
                if state.phase != MarkerPhase::Theirs {
                    return Err(GitError::new(
                        GitErrorKind::ConflictMarkers,
                        format!(
                            "end marker `{end_marker}` at line {line_number} before any `{separator_marker}` (block opened at line {})",
                            state.start_line
                        ),
                    ));
                }
                if regions.len() >= CONFLICT_REGIONS_MAX {
                    return Err(GitError::new(
                        GitErrorKind::ConflictTooLarge,
                        format!("the file has more than {CONFLICT_REGIONS_MAX} conflict regions"),
                    ));
                }
                let state = open.take().expect("an open region");
                let index = u32::try_from(regions.len()).unwrap_or(u32::MAX);
                regions.push(ConflictRegion {
                    index,
                    start: state.start,
                    end: utf16,
                    start_line: state.start_line,
                    end_line: line_number,
                    ours_text: state.ours,
                    base_text: state.base,
                    theirs_text: state.theirs,
                });
            }
            (Some(state), None) => {
                let target = match state.phase {
                    MarkerPhase::Ours => &mut state.ours,
                    MarkerPhase::Base => {
                        if let Some(base) = state.base.as_mut() {
                            base
                        } else {
                            &mut state.theirs
                        }
                    }
                    MarkerPhase::Theirs => &mut state.theirs,
                };
                target.push_str(line);
            }
        }
    }
    if let Some(state) = open {
        return Err(GitError::new(
            GitErrorKind::ConflictMarkers,
            format!(
                "unterminated conflict block: `{start_marker}` at line {} has no `{end_marker}` before the end of the file",
                state.start_line
            ),
        ));
    }
    let eol = match (crlf, lf, cr) {
        (true, false, false) => ConflictEol::Crlf,
        (false, true, false) => ConflictEol::Lf,
        (false, false, true) => ConflictEol::Cr,
        (false, false, false) => ConflictEol::Lf,
        _ => ConflictEol::Mixed,
    };
    Ok(ParsedConflictText {
        bom,
        eol,
        trailing_newline,
        markers: !regions.is_empty(),
        regions,
    })
}

/// Parse `git ls-files -u -z` into one entry list per path.
fn parse_unmerged_entries(raw: &[u8]) -> BTreeMap<String, Vec<UnmergedEntry>> {
    let mut entries: BTreeMap<String, Vec<UnmergedEntry>> = BTreeMap::new();
    for token in raw.split(|byte| *byte == 0) {
        if token.is_empty() {
            continue;
        }
        let text = String::from_utf8_lossy(token);
        let Some((meta, path)) = text.split_once('\t') else {
            continue;
        };
        let mut fields = meta.split_whitespace();
        let (Some(mode), Some(oid), Some(stage)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let Ok(stage) = stage.parse::<u8>() else {
            continue;
        };
        if !(1..=3).contains(&stage) {
            continue;
        }
        entries
            .entry(path.to_string())
            .or_default()
            .push(UnmergedEntry {
                stage,
                mode: mode.to_string(),
                oid: oid.to_string(),
            });
    }
    for rows in entries.values_mut() {
        rows.sort_by_key(|row| row.stage);
    }
    entries
}

/// Parse the two-letter status of every `u ` record in `git status --porcelain=v2 -z`.
fn parse_unmerged_codes(raw: &[u8]) -> BTreeMap<String, ConflictCode> {
    let mut codes = BTreeMap::new();
    for token in raw.split(|byte| *byte == 0) {
        if token.is_empty() {
            continue;
        }
        let text = String::from_utf8_lossy(token);
        let Some(rest) = text.strip_prefix("u ") else {
            continue;
        };
        let parts: Vec<&str> = rest.splitn(10, ' ').collect();
        if parts.len() < 10 {
            continue;
        }
        codes.insert(parts[9].to_string(), ConflictCode::from_xy(parts[0]));
    }
    codes
}

/// The mode class of one unmerged path from its index entries.
fn conflict_kind(entries: &[UnmergedEntry]) -> ConflictKind {
    for entry in entries {
        let kind = ConflictKind::from_mode(&entry.mode);
        if kind != ConflictKind::Text {
            return kind;
        }
    }
    ConflictKind::Text
}

impl GitRepo {
    /// Detect the in-progress merge, rebase, cherry-pick, revert or `git am`, if any.
    ///
    /// Detection is by git's own state markers, never by parsing messages: `rebase-merge/`, then
    /// `rebase-apply/` with a `rebasing` marker (a rebase using the apply backend) or an `applying`
    /// marker (`git am`), then `MERGE_HEAD`, then `CHERRY_PICK_HEAD`, then `REVERT_HEAD`.
    ///
    /// # Errors
    ///
    /// A git invocation failure (git missing, repository unreadable, timeout).
    pub fn operation(&self) -> Result<Option<ConflictOperation>, GitError> {
        if self.git_path("rebase-merge")?.exists() {
            return Ok(Some(ConflictOperation::Rebase));
        }
        let apply = self.git_path("rebase-apply")?;
        if apply.exists() {
            if apply.join("rebasing").exists() {
                return Ok(Some(ConflictOperation::Rebase));
            }
            if apply.join("applying").exists() {
                return Ok(Some(ConflictOperation::Am));
            }
        }
        if self.reference_present("MERGE_HEAD")? {
            return Ok(Some(ConflictOperation::Merge));
        }
        if self.reference_present("CHERRY_PICK_HEAD")? {
            return Ok(Some(ConflictOperation::CherryPick));
        }
        if self.reference_present("REVERT_HEAD")? {
            return Ok(Some(ConflictOperation::Revert));
        }
        Ok(None)
    }

    /// List the conflicted files from `git status`, joined with the index's unmerged stage modes.
    ///
    /// # Errors
    ///
    /// `git status`/`git ls-files` failures.
    pub fn conflicts(&self) -> Result<GitConflicts, GitError> {
        let output = self.run(&[
            "status".to_string(),
            "--porcelain=v2".to_string(),
            "--branch".to_string(),
            "-z".to_string(),
            "-uall".to_string(),
        ])?;
        fail_on(&output, "status")?;
        let status = parse_status(&output.stdout);
        let codes = parse_unmerged_codes(&output.stdout);
        let entries = self.unmerged_entries(None)?;
        let operation = self.operation()?;
        let mut files: Vec<GitConflictFile> = Vec::new();
        let mut truncated = false;
        for row in status
            .files
            .iter()
            .filter(|row| row.status == GitFileStatus::Unmerged)
        {
            if files.len() >= CONFLICT_FILES_MAX {
                truncated = true;
                break;
            }
            let path = &row.path;
            let rows = entries.get(path.as_str()).map(Vec::as_slice).unwrap_or(&[]);
            files.push(GitConflictFile {
                path: path.clone(),
                code: codes
                    .get(path.as_str())
                    .copied()
                    .unwrap_or(ConflictCode::Unknown),
                kind: conflict_kind(rows),
                worktree_present: self.worktree_metadata(path).is_some(),
            });
        }
        Ok(GitConflicts {
            operation,
            files,
            truncated,
        })
    }

    /// The unmerged entries of one path, refusing a path that is not conflicted.
    ///
    /// # Errors
    ///
    /// [`GitErrorKind::NotConflicted`] when no index stage is unmerged for the path.
    pub fn ensure_conflicted(&self, path: &RepoPath) -> Result<Vec<UnmergedEntry>, GitError> {
        let entries = self.unmerged_entries(Some(path))?;
        match entries.get(path.as_str()) {
            Some(rows) if !rows.is_empty() => Ok(rows.clone()),
            _ => Err(GitError::new(
                GitErrorKind::NotConflicted,
                "this path has no unmerged (conflicted) index entries; it may already be resolved",
            )
            .with_path(path.as_str())),
        }
    }

    /// The full conflict data of one file: the present stage blobs, the work-tree copy and the
    /// regions parsed from its conflict markers.
    ///
    /// No content is ever decoded lossily: a binary or non-UTF-8 side is reported with
    /// `binary: true` and an empty `text` (the digest and size stay available), a symbolic link's
    /// target is reported without ever dereferencing the link, and a submodule gitlink is reported
    /// by its object id. A side or copy above the read caps is reported as `readable: false` with a
    /// stated note rather than refused, so a whole-side choice stays possible. A custom
    /// `conflict-marker-size` attribute is honoured; an invalid or over-cap attribute falls back to
    /// git's default with a stated reason, and a file with no matching markers is a whole-file
    /// conflict (never a guessed region list).
    ///
    /// # Errors
    ///
    /// [`GitErrorKind::ConflictUnsupported`] for an index mode this build does not classify,
    /// [`GitErrorKind::ConflictMarkers`] for malformed/nested markers of the honoured size, plus git
    /// invocation failures.
    pub fn conflict_file(&self, path: &RepoPath) -> Result<GitConflictFileData, GitError> {
        let entries = self.ensure_conflicted(path)?;
        let kind = conflict_kind(&entries);
        if kind == ConflictKind::Unknown {
            return Err(GitError::conflict_unsupported(
                path.as_str(),
                "this path's index mode is not a regular file, a symbolic link or a submodule; resolve it in the terminal",
            ));
        }
        let operation = self.operation()?;
        let attributes = self.conflict_attributes(path)?;
        let mut base: Option<GitConflictSide> = None;
        let mut ours: Option<GitConflictSide> = None;
        let mut theirs: Option<GitConflictSide> = None;
        let mut total_read = 0_u64;
        let mut partial = false;
        for entry in &entries {
            let side = if entry.mode == "160000" {
                GitConflictSide {
                    stage: entry.stage,
                    mode: entry.mode.clone(),
                    oid: entry.oid.clone(),
                    bytes: 0,
                    text: String::new(),
                    readable: false,
                    binary: false,
                    digest: None,
                    target: None,
                }
            } else {
                self.conflict_side(path, entry, kind, &mut total_read, &mut partial)?
            };
            match entry.stage {
                1 => base = Some(side),
                2 => ours = Some(side),
                _ => theirs = Some(side),
            }
        }
        let mut note: Option<String> = None;
        if partial {
            note = Some(format!(
                "one or more stage blobs exceed the {CONFLICT_SIDE_MAX_BYTES}-byte side / {CONFLICT_TOTAL_MAX_BYTES}-byte total read budget; their content is not shown (choose a side or resolve in the terminal)"
            ));
        }
        let (worktree, regions, worktree_note) = self.conflict_worktree(path, kind, &attributes)?;
        if worktree_note.is_some() {
            note = worktree_note.or(note);
        }
        let marker_note = attributes.note.clone().or_else(|| {
            if kind != ConflictKind::Text {
                return None;
            }
            if attributes.marker_attribute.is_some()
                && attributes.marker_size != CONFLICT_MARKER_SIZE_DEFAULT
                && worktree.as_ref().is_some_and(|copy| copy.readable && !copy.markers)
            {
                return Some(format!(
                    "the conflict-marker-size attribute `{}` produced no {}-character marker block in the work-tree copy; treating it as a whole-file conflict (no markers are guessed)",
                    attributes.marker_attribute.as_deref().unwrap_or_default(),
                    attributes.marker_size
                ));
            }
            if let Some(driver) = attributes
                .merge_attribute
                .as_deref()
                .filter(|_| worktree.as_ref().is_some_and(|copy| copy.readable && !copy.markers))
            {
                return Some(format!(
                    "the merge attribute `{driver}` left no conflict markers in the work-tree copy; treating it as a whole-file conflict"
                ));
            }
            None
        });
        Ok(GitConflictFileData {
            path: path.clone(),
            code: ConflictCode::from_stages(base.is_some(), ours.is_some(), theirs.is_some()),
            kind,
            operation,
            base,
            ours,
            theirs,
            worktree,
            regions,
            marker_size: attributes.marker_size,
            marker_attribute: attributes.marker_attribute,
            merge_attribute: attributes.merge_attribute,
            marker_note,
            note,
        })
    }

    /// The `.gitattributes` values (`merge`, `conflict-marker-size`) that decide how git wrote this
    /// path's conflict markers, read through `git check-attr` (so nested attributes files and the
    /// repository's own configuration are included).
    fn conflict_attributes(&self, path: &RepoPath) -> Result<ConflictAttributes, GitError> {
        let mut attributes = ConflictAttributes {
            marker_size: CONFLICT_MARKER_SIZE_DEFAULT,
            ..ConflictAttributes::default()
        };
        let output = self.run(&[
            "check-attr".to_string(),
            "-z".to_string(),
            "merge".to_string(),
            "conflict-marker-size".to_string(),
            "--".to_string(),
            path.as_str().to_string(),
        ])?;
        fail_on(&output, "check-attr")?;
        let mut merge: Option<String> = None;
        let mut marker: Option<String> = None;
        let tokens: Vec<&[u8]> = output.stdout.split(|byte| *byte == 0).collect();
        for chunk in tokens.as_chunks::<3>().0 {
            let attribute = chunk[1];
            let value = chunk[2];
            let attribute = String::from_utf8_lossy(attribute);
            let value = String::from_utf8_lossy(value).to_string();
            if value == "unspecified" {
                continue;
            }
            match attribute.as_ref() {
                "merge" => merge = Some(value),
                "conflict-marker-size" => marker = Some(value),
                _ => {}
            }
        }
        attributes.merge_attribute = merge;
        if let Some(value) = marker {
            attributes.marker_attribute = Some(value.clone());
            match value.parse::<i64>() {
                Ok(size) if size >= 1 && size <= i64::from(CONFLICT_MARKER_SIZE_MAX) => {
                    attributes.marker_size =
                        u16::try_from(size).unwrap_or(CONFLICT_MARKER_SIZE_DEFAULT);
                }
                Ok(size) if size > i64::from(CONFLICT_MARKER_SIZE_MAX) => {
                    attributes.note = Some(format!(
                        "conflict-marker-size {size} is above this parser's {CONFLICT_MARKER_SIZE_MAX}-character cap; only {CONFLICT_MARKER_SIZE_DEFAULT}-character markers are parsed, so a longer-marker file is a whole-file conflict"
                    ));
                }
                Ok(_) => {
                    attributes.note = Some(format!(
                        "conflict-marker-size '{value}' is not a positive integer; git used its default {CONFLICT_MARKER_SIZE_DEFAULT}-character markers"
                    ));
                }
                Err(_) => {
                    attributes.note = Some(format!(
                        "conflict-marker-size '{value}' is not a positive integer; git used its default {CONFLICT_MARKER_SIZE_DEFAULT}-character markers"
                    ));
                }
            }
        }
        Ok(attributes)
    }

    /// The number of conflicted paths in the index (one `git ls-files -u` invocation).
    ///
    /// # Errors
    ///
    /// A git invocation failure.
    pub fn unmerged_count(&self) -> Result<usize, GitError> {
        Ok(self.unmerged_entries(None)?.len())
    }

    /// Abort the named operation, but only when it is the operation actually in progress.
    ///
    /// # Errors
    ///
    /// [`GitErrorKind::NoOperationInProgress`], [`GitErrorKind::OperationMismatch`] or git's own
    /// failure. The abort is never attempted for a different operation.
    pub fn abort_conflict(
        &self,
        operation: ConflictOperation,
    ) -> Result<ConflictOperation, GitError> {
        let Some(current) = self.operation()? else {
            return Err(GitError::new(
                GitErrorKind::NoOperationInProgress,
                "no merge, rebase, cherry-pick, revert or git am is in progress; there is nothing to abort",
            ));
        };
        if current != operation {
            return Err(GitError::new(
                GitErrorKind::OperationMismatch,
                format!(
                    "a {} is in progress, not a {}; refusing to abort the wrong operation",
                    current.as_str(),
                    operation.as_str()
                ),
            ));
        }
        let argv = operation.abort_argv();
        let output = self.run(&[argv[0].to_string(), argv[1].to_string()])?;
        if !output.succeeded() {
            return Err(failed(&format!("{} --abort", operation.as_str()), &output));
        }
        if let Some(still) = self.operation()? {
            return Err(GitError::new(
                GitErrorKind::Failed,
                format!(
                    "git reported a successful {} abort but a {} is still in progress",
                    operation.as_str(),
                    still.as_str()
                ),
            ));
        }
        Ok(operation)
    }

    /// Continue the in-progress operation (merge commit, rebase step or cherry-pick commit) with
    /// the editor disabled. Every conflicted file must be resolved and staged first; a continue
    /// that stops on a new conflict is a typed [`GitErrorKind::ConflictUnresolved`] refusal.
    ///
    /// # Errors
    ///
    /// [`GitErrorKind::NoOperationInProgress`], [`GitErrorKind::ConflictUnresolved`] or git's own
    /// failure.
    pub fn continue_conflict(&self) -> Result<ContinueOutcome, GitError> {
        let Some(operation) = self.operation()? else {
            return Err(GitError::new(
                GitErrorKind::NoOperationInProgress,
                "no merge, rebase, cherry-pick, revert or git am is in progress; there is nothing to continue",
            ));
        };
        let remaining = self.unmerged_entries(None)?;
        if !remaining.is_empty() {
            return Err(GitError::new(
                GitErrorKind::ConflictUnresolved,
                format!(
                    "{} conflicted file(s) are still unmerged; resolve and mark them resolved before continuing",
                    remaining.len()
                ),
            ));
        }
        let argv = operation.continue_argv();
        let output = self.run(
            &argv
                .iter()
                .map(|arg| (*arg).to_string())
                .collect::<Vec<_>>(),
        )?;
        if !output.succeeded() {
            let staged = self.unmerged_entries(None)?;
            if !staged.is_empty() {
                return Err(GitError::new(
                    GitErrorKind::ConflictUnresolved,
                    format!(
                        "continuing the {} stopped on {} new conflicted file(s); resolve them and continue again",
                        operation.as_str(),
                        staged.len()
                    ),
                ));
            }
            return Err(failed(
                &format!("{} --continue", operation.as_str()),
                &output,
            ));
        }
        let next = self.operation()?;
        let remaining = self.unmerged_entries(None)?.len();
        Ok(ContinueOutcome {
            operation,
            next,
            remaining,
        })
    }

    /// Resolve one conflicted path by choosing a whole side or deleting the path.
    ///
    /// `keep_ours`/`keep_theirs` run `git checkout --ours|--theirs -- <path>` and then stage the
    /// path; a symbolic link is materialised by git itself (this engine never dereferences it), and
    /// a submodule gitlink is resolved through the index (`git update-index --cacheinfo 160000,…`)
    /// without checking the submodule out. `delete` runs `git rm -f -- <path>`. Every action must
    /// leave the path with no unmerged stages; otherwise it is a typed failure.
    ///
    /// # Errors
    ///
    /// [`GitErrorKind::NotConflicted`] when the path is not conflicted, a typed
    /// [`GitErrorKind::ConflictUnsupported`] refusal when the requested side has no stage in this
    /// conflict, an index mode this build does not classify, or git's own failure. The action is
    /// never attempted for a side that does not exist.
    pub fn resolve_conflict_action(
        &self,
        path: &RepoPath,
        action: ConflictAction,
    ) -> Result<ConflictActionOutcome, GitError> {
        let entries = self.ensure_conflicted(path)?;
        let kind = conflict_kind(&entries);
        if kind == ConflictKind::Unknown {
            return Err(GitError::conflict_unsupported(
                path.as_str(),
                "this path's index mode is not a regular file, a symbolic link or a submodule; resolve it in the terminal",
            ));
        }
        let deleted = matches!(action, ConflictAction::Delete);
        match action {
            ConflictAction::Delete => {
                let output = self.run(&[
                    "rm".to_string(),
                    "-f".to_string(),
                    "--".to_string(),
                    path.as_str().to_string(),
                ])?;
                if !output.succeeded() {
                    return Err(failed("rm", &output));
                }
            }
            ConflictAction::KeepOurs | ConflictAction::KeepTheirs => {
                let stage = if action == ConflictAction::KeepOurs {
                    2
                } else {
                    3
                };
                let Some(entry) = entries.iter().find(|row| row.stage == stage) else {
                    let word = if action == ConflictAction::KeepOurs {
                        "ours"
                    } else {
                        "theirs"
                    };
                    return Err(GitError::conflict_unsupported(
                        path.as_str(),
                        format!(
                            "this conflict has no {word} stage, so that side cannot be kept; the present stages are {}",
                            entries
                                .iter()
                                .map(|row| row.stage.to_string())
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    ));
                };
                if kind == ConflictKind::Submodule {
                    // A gitlink's object is a commit; rewrite the index entry directly instead of
                    // checking anything out behind the user's back.
                    let output = self.run(&[
                        "update-index".to_string(),
                        "--add".to_string(),
                        "--cacheinfo".to_string(),
                        format!("160000,{},{}", entry.oid, path.as_str()),
                    ])?;
                    if !output.succeeded() {
                        return Err(failed("update-index --cacheinfo", &output));
                    }
                } else {
                    let flag = if action == ConflictAction::KeepOurs {
                        "--ours"
                    } else {
                        "--theirs"
                    };
                    let output = self.run(&[
                        "checkout".to_string(),
                        flag.to_string(),
                        "--".to_string(),
                        path.as_str().to_string(),
                    ])?;
                    if !output.succeeded() {
                        return Err(failed(&format!("checkout {flag}"), &output));
                    }
                    self.stage(std::slice::from_ref(path))?;
                }
            }
        }
        if !self.unmerged_entries(Some(path))?.is_empty() {
            return Err(GitError::new(
                GitErrorKind::Failed,
                format!(
                    "git reported a successful {} but {} still has unmerged stages",
                    action.as_str(),
                    path.as_str()
                ),
            ));
        }
        let remaining = self.unmerged_count()?;
        Ok(ConflictActionOutcome {
            action,
            staged: true,
            deleted,
            remaining,
        })
    }

    /// The metadata of a work-tree conflict copy, when it exists (a symlink counts as present).
    fn worktree_metadata(&self, path: &RepoPath) -> Option<std::fs::Metadata> {
        std::fs::symlink_metadata(self.root.join(path.as_str())).ok()
    }

    /// The work-tree copy, its parsed regions and an optional stated note.
    ///
    /// A symbolic link is never dereferenced and a submodule work tree is not read; both return
    /// `None` with a note. A binary copy is reported by size and digest with `binary: true` and an
    /// empty text; a copy above the read cap is reported with `readable: false` and a note, so a
    /// whole-side choice remains possible without loading it.
    fn conflict_worktree(
        &self,
        path: &RepoPath,
        kind: ConflictKind,
        attributes: &ConflictAttributes,
    ) -> Result<ConflictWorktreeRead, GitError> {
        if kind == ConflictKind::Symlink {
            return Ok((
                None,
                Vec::new(),
                Some(
                    "the work-tree copy of a symbolic link is not read (the link is never dereferenced); choose ours or theirs"
                        .to_string(),
                ),
            ));
        }
        if kind == ConflictKind::Submodule {
            return Ok((
                None,
                Vec::new(),
                Some(
                    "the submodule's work tree is not read; choose ours or theirs (the submodule checkout itself is not changed)"
                        .to_string(),
                ),
            ));
        }
        let Some(metadata) = self.worktree_metadata(path) else {
            return Ok((None, Vec::new(), None));
        };
        if metadata.file_type().is_symlink() {
            return Ok((
                None,
                Vec::new(),
                Some(
                    "the work-tree copy is a symbolic link, which this editor does not dereference; choose a side or resolve it in the terminal"
                        .to_string(),
                ),
            ));
        }
        if metadata.is_dir() {
            return Ok((
                None,
                Vec::new(),
                Some(
                    "the work-tree copy is a directory; resolve this conflict in the terminal"
                        .to_string(),
                ),
            ));
        }
        if metadata.len() > CONFLICT_SIDE_MAX_BYTES {
            let (sha256, hashed) = crate::digest::digest_file(&self.root.join(path.as_str()))
                .map_err(|error| {
                    GitError::new(
                        GitErrorKind::Failed,
                        format!("cannot hash the work-tree copy: {error}"),
                    )
                    .with_path(path.as_str())
                })?;
            return Ok((
                Some(ConflictWorktree {
                    bytes: hashed,
                    sha256,
                    text: String::new(),
                    readable: false,
                    binary: false,
                    bom: false,
                    eol: ConflictEol::Lf,
                    trailing_newline: false,
                    markers: false,
                }),
                Vec::new(),
                Some(format!(
                    "the work-tree copy is {hashed} bytes, above the {CONFLICT_SIDE_MAX_BYTES}-byte editor read cap; its text is not loaded — choose a side or resolve it in the terminal"
                )),
            ));
        }
        let bytes = std::fs::read(self.root.join(path.as_str())).map_err(|error| {
            GitError::new(
                GitErrorKind::Failed,
                format!("cannot read the work-tree copy: {error}"),
            )
            .with_path(path.as_str())
        })?;
        let sha256 = digest_bytes(&bytes);
        if bytes.contains(&0) || std::str::from_utf8(&bytes).is_err() {
            return Ok((
                Some(ConflictWorktree {
                    bytes: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
                    sha256,
                    text: String::new(),
                    readable: false,
                    binary: true,
                    bom: false,
                    eol: ConflictEol::Lf,
                    trailing_newline: false,
                    markers: false,
                }),
                Vec::new(),
                Some(
                    "the work-tree copy is binary (NUL bytes or invalid UTF-8); its text is never decoded — choose a side or resolve it in the terminal"
                        .to_string(),
                ),
            ));
        }
        let text = String::from_utf8(bytes).map_err(|_| {
            GitError::new(
                GitErrorKind::Failed,
                "the work-tree copy was decoded as UTF-8 but failed re-decoding",
            )
            .with_path(path.as_str())
        })?;
        let parsed = parse_conflict_markers_with_size(&text, attributes.marker_size)
            .map_err(|error| error.with_path(path.as_str()))?;
        let worktree = ConflictWorktree {
            bytes: u64::try_from(text.len()).unwrap_or(u64::MAX),
            sha256,
            text,
            readable: true,
            binary: false,
            bom: parsed.bom,
            eol: parsed.eol,
            trailing_newline: parsed.trailing_newline,
            markers: parsed.markers,
        };
        Ok((Some(worktree), parsed.regions, None))
    }

    /// Read one stage blob into a side within the conflict read budget.
    fn conflict_side(
        &self,
        path: &RepoPath,
        entry: &UnmergedEntry,
        kind: ConflictKind,
        total_read: &mut u64,
        partial: &mut bool,
    ) -> Result<GitConflictSide, GitError> {
        let spec = format!(":{}:{}", entry.stage, path.as_str());
        let size_output = self.run(&["cat-file".to_string(), "-s".to_string(), spec.clone()])?;
        fail_on(&size_output, "cat-file")?;
        let size: u64 = size_output.stdout_text().parse().map_err(|_| {
            GitError::new(
                GitErrorKind::Failed,
                "git cat-file -s did not report a byte size",
            )
            .with_path(path.as_str())
        })?;
        let mut side = GitConflictSide {
            stage: entry.stage,
            mode: entry.mode.clone(),
            oid: entry.oid.clone(),
            bytes: size,
            text: String::new(),
            readable: false,
            binary: false,
            digest: None,
            target: None,
        };
        if size > CONFLICT_SIDE_MAX_BYTES
            || total_read.saturating_add(size) > CONFLICT_TOTAL_MAX_BYTES
        {
            *partial = true;
            return Ok(side);
        }
        let output = self.run(&["cat-file".to_string(), "blob".to_string(), spec])?;
        fail_on(&output, "cat-file")?;
        if u64::try_from(output.stdout.len()).unwrap_or(u64::MAX) != size {
            return Err(GitError::new(
                GitErrorKind::Failed,
                "git cat-file returned a different byte count than it reported",
            )
            .with_path(path.as_str()));
        }
        *total_read = total_read.saturating_add(size);
        let bytes = output.stdout;
        side.digest = Some(digest_bytes(&bytes));
        if kind == ConflictKind::Symlink {
            side.target = String::from_utf8(bytes).ok();
            return Ok(side);
        }
        if bytes.contains(&0) {
            side.binary = true;
            return Ok(side);
        }
        match String::from_utf8(bytes) {
            Ok(text) => {
                side.text = text;
                side.readable = true;
            }
            Err(_) => side.binary = true,
        }
        Ok(side)
    }

    /// The unmerged stage entries, per path, optionally for one path only.
    fn unmerged_entries(
        &self,
        only: Option<&RepoPath>,
    ) -> Result<BTreeMap<String, Vec<UnmergedEntry>>, GitError> {
        let mut args: Vec<String> =
            vec!["ls-files".to_string(), "-u".to_string(), "-z".to_string()];
        if let Some(path) = only {
            args.push("--".to_string());
            args.push(path.as_str().to_string());
        }
        let output = self.run(&args)?;
        fail_on(&output, "ls-files")?;
        Ok(parse_unmerged_entries(&output.stdout))
    }

    /// Resolve one git-path (like `rebase-merge`) to an absolute path inside the repository.
    fn git_path(&self, relative: &str) -> Result<PathBuf, GitError> {
        let output = self.run(&[
            "rev-parse".to_string(),
            "--git-path".to_string(),
            relative.to_string(),
        ])?;
        fail_on(&output, "rev-parse")?;
        let path = PathBuf::from(output.stdout_text());
        Ok(if path.is_absolute() {
            path
        } else {
            self.root.join(path)
        })
    }

    /// True when one reference resolves (a state marker such as `MERGE_HEAD`).
    fn reference_present(&self, name: &str) -> Result<bool, GitError> {
        let output = self.run(&[
            "rev-parse".to_string(),
            "--verify".to_string(),
            "--quiet".to_string(),
            name.to_string(),
        ])?;
        if output.timed_out {
            return Err(GitError::new(
                GitErrorKind::Timeout,
                "git rev-parse did not finish in time",
            ));
        }
        Ok(output.succeeded() && !output.stdout_text().is_empty())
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

    // ── history, blame and the remote verbs (gap phase) ──────────────────────────────────

    fn bare_remote() -> TempDir {
        let temp = TempDir::new().expect("bare remote");
        git(temp.path(), &["init", "-q", "--bare", "-b", "main"]);
        temp
    }

    fn write_and_commit(dir: &Path, relative: &str, content: &str, message: &str) {
        std::fs::write(dir.join(relative), content).expect("write");
        git(dir, &["add", "--", relative]);
        git(dir, &["commit", "-qm", message]);
    }

    #[test]
    fn blame_parses_the_porcelain_rows() {
        let temp = init_repo();
        let repo = repo(&temp);
        let blame = repo.blame(&path("README.md"), None).expect("blame");
        assert_eq!(blame.lines.len(), 3);
        assert_eq!(blame.total_lines, 3);
        assert_eq!(blame.lines[0].line, 1);
        assert_eq!(blame.lines[0].author, "Codedon Test");
        assert_eq!(blame.lines[0].summary, "initial");
        assert_eq!(blame.lines[0].commit.len(), 40);
        assert_eq!(blame.lines[0].short.len(), 7);
        // The root commit is git's own boundary marking.
        assert!(blame.lines[0].boundary);
        assert!(codedon_model::Timestamp::parse(&blame.lines[0].author_time).is_ok());
        // The repeated commit's metadata is reused for later rows.
        assert_eq!(blame.lines[1].commit, blame.lines[0].commit);
        assert_eq!(blame.lines[1].summary, "initial");

        // A work-tree edit is the all-zero commit and git's uncommitted author.
        std::fs::write(
            temp.path().join("README.md"),
            "line 1\nline 2 changed\nline 3\n",
        )
        .expect("write");
        let blame = repo.blame(&path("README.md"), None).expect("blame");
        assert_eq!(blame.lines[1].author, "Not Committed Yet");
        assert!(blame.lines[1].commit.chars().all(|ch| ch == '0'));
        assert_eq!(blame.lines[1].line, 2);
        assert!(!blame.truncated);

        // Blame at a revision does not read the work tree, and a bad selector never reaches git.
        let head = repo.log(1).expect("log")[0].sha.clone();
        let at_head = repo.blame(&path("README.md"), Some(&head)).expect("blame");
        assert_eq!(at_head.rev.as_deref(), Some(head.as_str()));
        assert_eq!(at_head.lines[1].author, "Codedon Test");
        assert_eq!(
            repo.blame(&path("README.md"), Some("--cached"))
                .unwrap_err()
                .kind(),
            GitErrorKind::InvalidRevision
        );
        assert_eq!(
            repo.blame(&path("README.md"), Some("main..other"))
                .unwrap_err()
                .kind(),
            GitErrorKind::InvalidRevision
        );
        assert_eq!(
            repo.blame(&path("README.md"), None)
                .expect("blame")
                .lines
                .len(),
            3
        );
        // A missing path is a typed 404-style refusal.
        assert_eq!(
            repo.blame(&path("src/missing.rs"), Some(&head))
                .unwrap_err()
                .kind(),
            GitErrorKind::PathNotFound
        );
    }

    #[test]
    fn history_computes_lanes_edges_and_parents() {
        let temp = init_repo();
        let root = temp.path();
        // A second commit on main, then a side branch merged back (a real graph).
        write_and_commit(
            root,
            "src/lib.rs",
            "pub fn a() {}\npub fn b() {}\n",
            "second",
        );
        git(root, &["checkout", "-q", "-b", "side"]);
        write_and_commit(root, "side.txt", "side\n", "side work");
        git(root, &["checkout", "-q", "main"]);
        write_and_commit(root, "main.txt", "main\n", "main work");
        git(
            root,
            &["merge", "-q", "--no-ff", "side", "-m", "merge side"],
        );
        let repo = repo(&temp);

        let history = repo.history(None, None, 50).expect("history");
        assert_eq!(history.branch.as_deref(), Some("main"));
        assert!(history.commits.len() >= 5);
        assert!(!history.truncated);
        assert!(history.lanes >= 2, "lanes: {}", history.lanes);
        let head = &history.commits[0];
        assert_eq!(head.lane, 0);
        assert_eq!(head.subject, "merge side");
        assert!(head.refs.iter().any(|label| label.contains("HEAD")));
        assert_eq!(head.parents.len(), 2);
        // The merge's parents are both on the page and connected by edges.
        assert!(
            history
                .edges
                .iter()
                .any(|edge| edge.from == 0 && edge.to.is_some())
        );
        assert!(history.edges.iter().filter(|edge| edge.from == 0).count() == 2);
        // Every non-root row names at least one parent that exists in the graph.
        assert!(
            history
                .edges
                .iter()
                .any(|edge| edge.from == 1 && edge.to.is_some())
        );
        // A page size of two is cut and says so.
        let page = repo.history(None, None, 2).expect("history page");
        assert_eq!(page.commits.len(), 2);
        assert!(page.truncated);
        // A path filter narrows the page without losing the branch.
        let filtered = repo
            .history(None, Some(&path("main.txt")), 50)
            .expect("history path");
        assert!(
            filtered
                .commits
                .iter()
                .all(|commit| commit.subject != "side work")
        );
        assert!(
            filtered
                .commits
                .iter()
                .any(|commit| commit.subject == "main work")
        );
        // A bad branch selector is refused before git runs.
        assert_eq!(
            repo.history(Some("-x"), None, 10).unwrap_err().kind(),
            GitErrorKind::InvalidRevision
        );
    }

    #[test]
    fn compare_commits_lists_files_and_caps_the_patch() {
        let temp = init_repo();
        let root = temp.path();
        write_and_commit(root, "a.txt", "one\n", "first");
        write_and_commit(root, "b.txt", "two\n", "second");
        let repo = repo(&temp);
        let history = repo.history(None, None, 10).expect("history");
        let newest = &history.commits[0];
        let parent = &history.commits[1];
        let compare = repo
            .compare_commits(&parent.sha, &newest.sha)
            .expect("compare");
        assert_eq!(compare.files.len(), 1);
        assert_eq!(compare.files[0].path, "b.txt");
        assert_eq!(compare.files[0].status, GitFileStatus::Added);
        assert!(compare.patch.contains("diff --git a/b.txt b/b.txt"));
        assert!(!compare.truncated);
        assert_eq!(
            repo.compare_commits("no-such-rev", &newest.sha)
                .unwrap_err()
                .kind(),
            GitErrorKind::InvalidRevision
        );
    }

    #[test]
    fn history_window_uses_git_dates_and_refuses_bad_expressions() {
        let temp = init_repo();
        let root = temp.path();
        write_and_commit(root, "a.txt", "one\n", "first");
        let repo = repo(&temp);
        let before = repo
            .history_window(None, None, 10, None, Some("1970-01-02"))
            .expect("early window");
        assert!(before.commits.is_empty());
        let past = repo
            .history_window(None, None, 10, Some("1970-01-01"), None)
            .expect("past window");
        assert!(!past.commits.is_empty());
        assert_eq!(
            repo.history_window(None, None, 10, Some("bad\ndate"), None)
                .unwrap_err()
                .kind(),
            GitErrorKind::InvalidRequest
        );
    }

    #[test]
    fn a_commit_detail_lists_files_and_the_show_route_reads_a_blob() {
        let temp = init_repo();
        let root = temp.path();
        write_and_commit(
            root,
            "src/lib.rs",
            "pub fn a() {}\npub fn b() {}\n",
            "grow lib",
        );
        std::fs::rename(root.join("src/lib.rs"), root.join("src/lib2.rs")).expect("rename");
        git(root, &["add", "-A"]);
        git(root, &["commit", "-qm", "rename lib"]);
        let repo = repo(&temp);
        let history = repo.history(None, None, 10).expect("history");
        let rename = &history.commits[0];
        assert_eq!(rename.subject, "rename lib");

        let detail = repo.commit_detail(&rename.sha).expect("detail");
        assert_eq!(detail.sha, rename.sha);
        assert_eq!(detail.subject, "rename lib");
        assert_eq!(detail.author, "Codedon Test");
        assert_eq!(detail.parents.len(), 1);
        assert!(detail.files.iter().any(|file| {
            file.status == GitFileStatus::Renamed
                && file.path == "src/lib2.rs"
                && file.old_path.as_deref() == Some("src/lib.rs")
        }));
        let grow = repo
            .commit_detail(&detail.parents[0])
            .expect("parent detail");
        assert_eq!(grow.files[0].path, "src/lib.rs");
        assert_eq!(grow.files[0].status, GitFileStatus::Modified);
        assert_eq!(grow.files[0].added, Some(1));
        assert_eq!(grow.files[0].removed, Some(0));

        // The file at that commit is readable, and the old path is not.
        let shown = repo.show(&grow.sha, &path("src/lib.rs")).expect("show");
        assert!(shown.text.contains("pub fn b()"));
        assert!(!shown.binary);
        assert!(!shown.truncated);
        assert_eq!(
            repo.show(&grow.sha, &path("src/missing.rs"))
                .unwrap_err()
                .kind(),
            GitErrorKind::PathNotFound
        );
        assert_eq!(
            repo.show("-x", &path("src/lib.rs")).unwrap_err().kind(),
            GitErrorKind::InvalidRevision
        );
    }

    #[test]
    fn remotes_report_the_upstream_and_the_network_verbs_round_trip() {
        let bare = bare_remote();
        let a = init_repo();
        let remote_path = bare.path().to_string_lossy().to_string();
        git(a.path(), &["remote", "add", "origin", &remote_path]);
        git(a.path(), &["push", "-q", "-u", "origin", "main"]);
        let repo_a = repo(&a);

        let remotes = repo_a.remotes().expect("remotes");
        assert_eq!(remotes.current.as_deref(), Some("main"));
        assert_eq!(remotes.remotes.len(), 1);
        assert_eq!(remotes.remotes[0].name, "origin");
        assert_eq!(remotes.remotes[0].upstream.as_deref(), Some("origin/main"));
        assert_eq!(
            (remotes.remotes[0].ahead, remotes.remotes[0].behind),
            (0, 0)
        );
        assert!(remotes.remotes[0].url.starts_with("C:") || !remotes.remotes[0].url.is_empty());

        // A local commit is one ahead; the push moves the remote and the next push is a no-op.
        write_and_commit(
            a.path(),
            "README.md",
            "line 1\nline 2\nline 3\nline 4\n",
            "local work",
        );
        let remotes = repo_a.remotes().expect("remotes");
        assert_eq!(remotes.remotes[0].ahead, 1);
        let push = repo_a
            .remote(RemoteOperation::Push, None, None)
            .expect("push");
        assert!(push.updated);
        assert!(!push.up_to_date);
        assert_eq!(push.operation, RemoteOperation::Push);
        assert_eq!(push.branch.as_deref(), Some("main"));
        assert!(push.steps.iter().any(|step| step.stage == "push"));
        let push = repo_a
            .remote(RemoteOperation::Push, None, None)
            .expect("push");
        assert!(push.up_to_date);
        assert!(!push.updated);

        // A second clone is created at the pushed tip, then A pushes one more commit so the pull
        // has something real to fast-forward.
        let b = TempDir::new().expect("clone dir");
        git(b.path(), &["clone", "-q", &remote_path, "."]);
        let repo_b = GitRepo::open(b.path()).expect("clone");
        write_and_commit(a.path(), "a.txt", "a\n", "a work");
        repo_a
            .remote(RemoteOperation::Push, None, None)
            .expect("push");
        let pull = repo_b
            .remote(RemoteOperation::Pull, None, None)
            .expect("pull");
        assert!(pull.updated);
        assert!(
            std::fs::read_to_string(b.path().join("a.txt"))
                .expect("a.txt")
                .contains('a')
        );
        // Fetch on the up-to-date clone fetches nothing.
        let fetch = repo_b
            .remote(RemoteOperation::Fetch, None, None)
            .expect("fetch");
        assert!(fetch.up_to_date);
        assert!(!fetch.updated);
        // And a remote name that does not exist is a typed refusal.
        assert_eq!(
            repo_b
                .remote(RemoteOperation::Fetch, Some("upstream"), None)
                .unwrap_err()
                .kind(),
            GitErrorKind::InvalidRemote
        );
    }

    #[test]
    fn divergence_no_remote_and_no_upstream_are_typed() {
        let bare = bare_remote();
        let a = init_repo();
        let remote_path = bare.path().to_string_lossy().to_string();
        git(a.path(), &["remote", "add", "origin", &remote_path]);
        git(a.path(), &["push", "-q", "-u", "origin", "main"]);
        let repo_a = repo(&a);
        let b = TempDir::new().expect("clone dir");
        git(b.path(), &["clone", "-q", &remote_path, "."]);
        let repo_b = GitRepo::open(b.path()).expect("clone");

        // A pushes one commit; B commits independently.
        write_and_commit(a.path(), "a.txt", "a\n", "a work");
        repo_a
            .remote(RemoteOperation::Push, None, None)
            .expect("push");
        write_and_commit(b.path(), "b.txt", "b\n", "b work");

        // B's stale tracking ref hides the divergence until it fetches.
        let fetch = repo_b
            .remote(RemoteOperation::Fetch, None, None)
            .expect("fetch");
        assert!(fetch.updated);
        let pull = repo_b
            .remote(RemoteOperation::Pull, None, None)
            .unwrap_err();
        assert_eq!(pull.kind(), GitErrorKind::Diverged);
        // Its local commit and work tree were untouched.
        assert!(b.path().join("b.txt").exists());
        assert!(repo_b.log(1).expect("log")[0].subject == "b work");

        // Push is refused too: never a force, never a merge.
        let push = repo_b
            .remote(RemoteOperation::Push, None, None)
            .unwrap_err();
        assert_eq!(push.kind(), GitErrorKind::Diverged);
        // Detached HEAD is its own refusal for pull/push.
        git(b.path(), &["checkout", "-q", "--detach"]);
        assert_eq!(
            repo_b
                .remote(RemoteOperation::Pull, None, None)
                .unwrap_err()
                .kind(),
            GitErrorKind::DetachedHead
        );
        // A repository with no remote at all is `NoRemote`; a remote without an upstream is
        // `NoUpstream` (fetch still works because it does not need one).
        let temp = init_repo();
        let plain = repo(&temp);
        assert_eq!(
            plain
                .remote(RemoteOperation::Fetch, None, None)
                .unwrap_err()
                .kind(),
            GitErrorKind::NoRemote
        );
        git(temp.path(), &["remote", "add", "origin", &remote_path]);
        assert_eq!(
            plain
                .remote(RemoteOperation::Pull, None, None)
                .unwrap_err()
                .kind(),
            GitErrorKind::NoUpstream
        );
        let fetched = plain
            .remote(RemoteOperation::Fetch, None, None)
            .expect("fetch");
        assert!(fetched.updated);
        assert!(!fetched.up_to_date);
    }

    #[test]
    fn an_authentication_failure_is_typed_and_never_prompts() {
        // A loopback HTTP server that answers every request 401: git cannot authenticate and the
        // prompt is disabled, so the failure is typed instead of blocking on a credential prompt.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let server = std::thread::spawn(move || {
            for stream in listener.incoming().take(4) {
                let mut stream = match stream {
                    Ok(stream) => stream,
                    Err(_) => break,
                };
                use std::io::{Read, Write};
                let mut buffer = [0_u8; 4096];
                let _ = stream.read(&mut buffer);
                let response = "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"private\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = stream.write_all(response.as_bytes());
            }
        });
        let temp = init_repo();
        let url = format!("http://127.0.0.1:{port}/private.git");
        git(temp.path(), &["remote", "add", "origin", &url]);
        let repo = repo(&temp);
        let failure = repo
            .remote(RemoteOperation::Fetch, None, None)
            .expect_err("the 401 fetch must fail");
        assert_eq!(failure.kind(), GitErrorKind::AuthFailed, "{failure}");
        // The message carries git's own line but never a credential prompt wait.
        assert!(
            failure.message().to_ascii_lowercase().contains("auth")
                || failure.message().to_ascii_lowercase().contains("401")
                || failure.message().to_ascii_lowercase().contains("username")
        );
        // The listener thread is left to the test process; it blocks in `accept` after git has
        // stopped, so joining it here would hang the suite.
        drop(server);
    }

    #[test]
    fn credential_redaction_covers_urls_and_query_values() {
        assert_eq!(
            redact_credentials("fatal: https://user:secret@example.com/repo.git denied"),
            "fatal: https://***@example.com/repo.git denied"
        );
        assert_eq!(
            redact_credentials("https://example.com/repo?token=abc&x=1"),
            "https://example.com/repo?token=***&x=1"
        );
        assert_eq!(
            display_url("https://user:token@example.com/org/repo.git?ref=main"),
            "https://example.com/org/repo.git"
        );
        assert_eq!(
            display_url("git@github.com:org/repo.git"),
            "git@github.com:org/repo.git"
        );
        assert_eq!(display_url("C:\\repos\\bare"), "C:\\repos\\bare");
    }

    // ── branch management (gap phase remote jobs & branches) ─────────────────────────────

    #[test]
    fn branches_list_remote_tracking_rows_and_upstream_drift() {
        let bare = bare_remote();
        let remote_path = bare.path().to_string_lossy().to_string();
        let a = init_repo();
        git(a.path(), &["remote", "add", "origin", &remote_path]);
        git(a.path(), &["push", "-q", "-u", "origin", "main"]);
        // Publish a second branch so a remote-tracking row exists without a local counterpart.
        git(a.path(), &["checkout", "-q", "-b", "release"]);
        write_and_commit(a.path(), "release.txt", "release\n", "release work");
        git(a.path(), &["push", "-q", "-u", "origin", "release"]);
        git(a.path(), &["checkout", "-q", "main"]);
        write_and_commit(a.path(), "ahead.txt", "ahead\n", "ahead work");
        let repo_a = repo(&a);

        let branches = repo_a.branches().expect("branches");
        assert_eq!(branches.current.as_deref(), Some("main"));
        let main = branches
            .locals
            .iter()
            .find(|row| row.name == "main")
            .expect("main row");
        assert_eq!(main.upstream.as_deref(), Some("origin/main"));
        assert_eq!((main.ahead, main.behind), (1, 0));
        let release = branches
            .locals
            .iter()
            .find(|row| row.name == "release")
            .expect("release row");
        assert_eq!(release.upstream.as_deref(), Some("origin/release"));
        // The remote-tracking rows are listed (origin/HEAD is a symbolic ref and is skipped).
        assert!(branches.remotes.iter().any(|row| row.name == "origin/main"
            && row.remote == "origin"
            && row.branch == "main"
            && row.ahead == 1));
        assert!(
            branches
                .remotes
                .iter()
                .any(|row| row.name == "origin/release")
        );
        assert!(branches.remotes.iter().all(|row| row.name != "origin/HEAD"));
    }

    #[test]
    fn branch_create_rename_delete_and_upstream_are_typed() {
        let bare = bare_remote();
        let remote_path = bare.path().to_string_lossy().to_string();
        let a = init_repo();
        git(a.path(), &["remote", "add", "origin", &remote_path]);
        git(a.path(), &["push", "-q", "-u", "origin", "main"]);
        let repo_a = repo(&a);

        // Create: a real branch exists afterwards and stays unchecked out.
        let created = repo_a
            .create_branch("feature/remote", None)
            .expect("create");
        assert_eq!(created.branch, "feature/remote");
        assert_eq!(created.current.as_deref(), Some("main"));
        assert!(
            repo_a
                .branches()
                .expect("branches")
                .locals
                .iter()
                .any(|row| row.name == "feature/remote")
        );
        assert_eq!(
            repo_a
                .create_branch("feature/remote", None)
                .unwrap_err()
                .kind(),
            GitErrorKind::BranchExists
        );
        assert_eq!(
            repo_a.create_branch("bad branch", None).unwrap_err().kind(),
            GitErrorKind::InvalidBranch
        );
        assert_eq!(
            repo_a
                .create_branch("another", Some("--cached"))
                .unwrap_err()
                .kind(),
            GitErrorKind::InvalidRevision
        );

        // Rename, including the checked-out branch.
        let renamed = repo_a
            .rename_branch("feature/remote", "feature/renamed")
            .expect("rename");
        assert_eq!(renamed.branch, "feature/renamed");
        assert_eq!(
            repo_a.rename_branch("missing", "other").unwrap_err().kind(),
            GitErrorKind::BranchNotFound
        );
        assert_eq!(
            repo_a
                .rename_branch("feature/renamed", "main")
                .unwrap_err()
                .kind(),
            GitErrorKind::BranchExists
        );

        // Upstream set/unset: the ref must exist, the values are validated, and unset clears it.
        let upstream = repo_a
            .set_upstream(Some("feature/renamed"), Some("origin/main"))
            .expect("set upstream");
        assert_eq!(upstream.upstream.as_deref(), Some("origin/main"));
        let branches = repo_a.branches().expect("branches");
        assert!(
            branches
                .locals
                .iter()
                .any(|row| row.name == "feature/renamed"
                    && row.upstream.as_deref() == Some("origin/main"))
        );
        assert_eq!(
            repo_a
                .set_upstream(Some("feature/renamed"), Some("origin/nope"))
                .unwrap_err()
                .kind(),
            GitErrorKind::NoUpstream
        );
        assert_eq!(
            repo_a
                .set_upstream(Some("feature/renamed"), Some("--force"))
                .unwrap_err()
                .kind(),
            GitErrorKind::InvalidRequest
        );
        let unset = repo_a
            .set_upstream(Some("feature/renamed"), None)
            .expect("unset upstream");
        assert!(unset.upstream.is_none());

        // Delete: the checked-out branch is protected, unmerged work is refused, plain delete runs.
        assert_eq!(
            repo_a.delete_branch("main").unwrap_err().kind(),
            GitErrorKind::BranchCheckedOut
        );
        git(a.path(), &["checkout", "-q", "feature/renamed"]);
        write_and_commit(a.path(), "unmerged.txt", "unmerged\n", "unmerged work");
        git(a.path(), &["checkout", "-q", "main"]);
        assert_eq!(
            repo_a.delete_branch("feature/renamed").unwrap_err().kind(),
            GitErrorKind::BranchNotMerged
        );
        // A branch with no unmerged commit deletes cleanly (`-d`, never `-D`).
        repo_a
            .create_branch("merged-delete", None)
            .expect("create merged branch");
        let deleted = repo_a
            .delete_branch("merged-delete")
            .expect("merged delete");
        assert_eq!(deleted.branch, "merged-delete");
        assert!(
            !repo_a
                .branches()
                .expect("branches")
                .locals
                .iter()
                .any(|row| row.name == "merged-delete")
        );
        assert_eq!(
            repo_a.delete_branch("merged-delete").unwrap_err().kind(),
            GitErrorKind::BranchNotFound
        );

        // A remote-tracking branch can be deleted locally (never with a force flag).
        assert!(
            repo_a
                .branches()
                .expect("branches")
                .remotes
                .iter()
                .any(|row| row.name == "origin/main")
        );
        let removed = repo_a
            .delete_remote_branch("origin", "main")
            .expect("delete remote-tracking");
        assert_eq!(removed.branch, "origin/main");
        assert!(
            !repo_a
                .branches()
                .expect("branches")
                .remotes
                .iter()
                .any(|row| row.name == "origin/main")
        );
        assert_eq!(
            repo_a
                .delete_remote_branch("origin", "main")
                .unwrap_err()
                .kind(),
            GitErrorKind::BranchNotFound
        );
    }

    #[test]
    fn the_remote_plan_exposes_the_argv_and_the_typed_classification() {
        let bare = bare_remote();
        let a = init_repo();
        let remote_path = bare.path().to_string_lossy().to_string();
        git(a.path(), &["remote", "add", "origin", &remote_path]);
        git(a.path(), &["push", "-q", "-u", "origin", "main"]);
        let repo_a = repo(&a);

        let fetch = repo_a
            .remote_plan(RemoteOperation::Fetch, None, None)
            .expect("fetch plan");
        assert_eq!(fetch.remote, "origin");
        assert_eq!(fetch.argv[0], "fetch");
        assert!(fetch.argv.iter().any(|arg| arg == "--prune"));
        assert!(fetch.argv.iter().any(|arg| arg == "--progress"));
        assert!(!fetch.argv.iter().any(|arg| arg == "--force"));
        assert_eq!(fetch.branch, None);

        let push = repo_a
            .remote_plan(RemoteOperation::Push, None, None)
            .expect("push plan");
        assert_eq!(push.argv[0], "push");
        assert!(push.argv.iter().any(|arg| arg == "--no-verify"));
        assert!(push.argv.iter().any(|arg| arg == "HEAD:main"));
        assert!(!push.argv.iter().any(|arg| arg.contains("+")));
        let pull = repo_a
            .remote_plan(RemoteOperation::Pull, None, None)
            .expect("pull plan");
        assert_eq!(pull.argv[0], "pull");
        assert!(pull.argv.iter().any(|arg| arg == "--ff-only"));
        assert!(pull.argv.iter().any(|arg| arg == "--no-rebase"));
        assert!(pull.argv.iter().any(|arg| arg == "main"));
        // The env is prompt-free and locale-stable.
        let env = network_env();
        assert_eq!(
            env.get("GIT_TERMINAL_PROMPT").map(String::as_str),
            Some("0")
        );
        assert_eq!(
            env.get("GCM_INTERACTIVE").map(String::as_str),
            Some("never")
        );

        // Classification is the same policy the synchronous path uses.
        let auth = classify_remote_failure(
            RemoteOperation::Fetch,
            Some(1),
            "fatal: Authentication failed for 'https://example.test/repo.git/'",
            false,
        )
        .expect("auth");
        assert_eq!(auth.kind(), GitErrorKind::AuthFailed);
        let diverged = classify_remote_failure(
            RemoteOperation::Pull,
            Some(1),
            "fatal: Not possible to fast-forward, aborting.",
            false,
        )
        .expect("diverged");
        assert_eq!(diverged.kind(), GitErrorKind::Diverged);
        let rejected = classify_remote_failure(
            RemoteOperation::Push,
            Some(1),
            "! [remote rejected] main -> main (protected branch hook declined)",
            false,
        )
        .expect("rejected");
        assert_eq!(rejected.kind(), GitErrorKind::RemoteRejected);
        let timeout =
            classify_remote_failure(RemoteOperation::Fetch, None, "", true).expect("timeout");
        assert_eq!(timeout.kind(), GitErrorKind::Timeout);
        assert!(
            classify_remote_failure(RemoteOperation::Fetch, Some(0), "nothing", false).is_none()
        );
    }

    #[test]
    fn a_job_log_parses_into_redacted_bounded_steps() {
        let log = "[stdout] From https://user:secret@example.test/repo.git\n[stderr]   abc..def  main -> main\n".to_string()
            + &"[stdout] noise\n".repeat(REMOTE_STEPS_MAX + 5);
        let (steps, truncated) = remote_steps_from_log(RemoteOperation::Push, &log);
        assert_eq!(steps.len(), REMOTE_STEPS_MAX);
        assert!(truncated);
        assert_eq!(steps[0].stage, "push");
        assert_eq!(
            steps[0].line, "From https://***@example.test/repo.git",
            "credentials are redacted from the job log steps"
        );
        let (small, _) = remote_steps_from_log(
            RemoteOperation::Fetch,
            "[stdout] From example.test\n[stderr] warning\n",
        );
        assert_eq!(small.len(), 2);
        assert_eq!(small[1].line, "warning");
    }

    // ── tags, worktrees and submodules (gap phase tags/worktrees/submodules) ──────────────────

    #[test]
    fn tags_list_create_delete_and_refuse_typed() {
        let temp = init_repo();
        let repo = repo(&temp);
        assert!(repo.tags(None).expect("tags").local.is_empty());

        let lightweight = repo
            .create_tag("v0.1", None, None)
            .expect("lightweight tag");
        assert!(!lightweight.annotated);
        assert_eq!(lightweight.tag.target.len(), 40);
        assert_eq!(lightweight.tag.short.len(), 7);
        assert!(
            lightweight.tag.date.contains('T'),
            "{}",
            lightweight.tag.date
        );

        let annotated = repo
            .create_tag("v0.2", Some("HEAD"), Some("release 0.2"))
            .expect("annotated tag");
        assert!(annotated.annotated);
        assert_eq!(annotated.tag.subject.as_deref(), Some("release 0.2"));
        assert_eq!(annotated.tag.target, lightweight.tag.target);

        let exists = repo
            .create_tag("v0.1", None, None)
            .expect_err("existing tag");
        assert_eq!(exists.kind(), GitErrorKind::TagExists);
        for invalid in ["", "-bad", "bad..name", "bad name", "bad~name", "bad:name"] {
            let refused = repo
                .create_tag(invalid, None, None)
                .expect_err("invalid tag name");
            assert_eq!(refused.kind(), GitErrorKind::InvalidTag, "{invalid:?}");
        }
        let empty_message = repo
            .create_tag("v0.3", None, Some("   "))
            .expect_err("empty message");
        assert_eq!(empty_message.kind(), GitErrorKind::InvalidRequest);
        let bad_target = repo
            .create_tag("v0.3", Some("no-such-rev"), None)
            .expect_err("invalid target");
        assert!(matches!(
            bad_target.kind(),
            GitErrorKind::InvalidRevision | GitErrorKind::TagExists
        ));

        // The listing is name-sorted and flags annotation.
        let listed = repo.tags(None).expect("tags").local;
        let names: Vec<&str> = listed.iter().map(|tag| tag.name.as_str()).collect();
        assert_eq!(names, ["v0.1", "v0.2"]);

        // A remote listing over a real bare remote: auth-free local transport, annotation inferred
        // from the peeled ref, target scoped to the remote name.
        let bare = bare_remote();
        let remote_path = bare.path().to_string_lossy().to_string();
        git(temp.path(), &["remote", "add", "origin", &remote_path]);
        git(temp.path(), &["push", "-q", "-u", "origin", "main"]);
        git(temp.path(), &["push", "-q", "--tags", "origin"]);
        let remote = repo
            .tags(Some("origin"))
            .expect("remote tags")
            .remote
            .expect("remote section");
        assert_eq!(remote.remote, "origin");
        let remote_names: Vec<&str> = remote.tags.iter().map(|tag| tag.name.as_str()).collect();
        assert_eq!(remote_names, ["v0.1", "v0.2"]);
        assert!(
            remote
                .tags
                .iter()
                .find(|tag| tag.name == "v0.2")
                .is_some_and(|tag| tag.annotated)
        );
        assert!(
            remote
                .tags
                .iter()
                .find(|tag| tag.name == "v0.1")
                .is_some_and(|tag| !tag.annotated)
        );

        // Delete is local-only and typed when the tag is already gone.
        let deleted = repo.delete_tag("v0.1").expect("delete tag");
        assert_eq!(deleted.name, "v0.1");
        assert!(repo.tags(Some("origin")).expect("tags").remote.is_some());
        let gone = repo.delete_tag("v0.1").expect_err("already deleted");
        assert_eq!(gone.kind(), GitErrorKind::TagNotFound);
    }

    #[test]
    fn worktrees_add_list_remove_and_prune_with_typed_refusals() {
        let temp = init_repo();
        let repo = repo(&temp);
        let worktrees = TempDir::new().expect("worktrees root");
        let feature = worktrees.path().join("feature");
        let added = repo
            .add_worktree(&feature, Some("feature/wt"), true, None)
            .expect("add worktree");
        assert!(added.created_branch);
        assert!(feature.is_dir());
        assert_eq!(added.branch.as_deref(), Some("feature/wt"));

        let rows = repo.worktrees().expect("list worktrees");
        assert_eq!(rows.len(), 2);
        let current = rows.iter().find(|row| row.current).expect("current row");
        assert!(current.main);
        assert_eq!(current.branch.as_deref(), Some("main"));
        let linked = rows.iter().find(|row| !row.current).expect("linked row");
        assert_eq!(linked.branch.as_deref(), Some("feature/wt"));
        assert!(!linked.locked);
        assert!(!linked.prunable);

        // The same path cannot be added twice, and a branch checked out elsewhere is refused.
        let duplicate = repo
            .add_worktree(&feature, Some("feature/other"), true, None)
            .expect_err("duplicate path");
        assert_eq!(duplicate.kind(), GitErrorKind::WorktreeExists);
        let other = worktrees.path().join("other");
        let checked_out = repo
            .add_worktree(&other, Some("feature/wt"), false, None)
            .expect_err("branch already checked out");
        assert_eq!(checked_out.kind(), GitErrorKind::BranchCheckedOut);
        let existing = repo
            .add_worktree(&other, Some("feature/wt"), true, None)
            .expect_err("branch exists");
        assert_eq!(existing.kind(), GitErrorKind::BranchExists);
        let missing_branch = repo
            .add_worktree(&other, Some("no-such-branch"), false, None)
            .expect_err("missing branch");
        assert_eq!(missing_branch.kind(), GitErrorKind::BranchNotFound);
        // A dirty linked worktree is refused (never forced); the main/current one is protected.
        std::fs::write(feature.join("README.md"), "dirty\n").expect("dirty write");
        let dirty = repo.remove_worktree(&feature).expect_err("dirty");
        assert_eq!(dirty.kind(), GitErrorKind::WorktreeDirty);
        git(&feature, &["checkout", "--", "README.md"]);
        let current_refusal = repo
            .remove_worktree(temp.path())
            .expect_err("current worktree");
        assert_eq!(current_refusal.kind(), GitErrorKind::WorktreeCurrent);
        let unknown = repo
            .remove_worktree(&worktrees.path().join("absent"))
            .expect_err("unknown worktree");
        assert_eq!(unknown.kind(), GitErrorKind::WorktreeNotFound);

        // Remove succeeds once clean; prune then reaps an administratively stale worktree.
        repo.remove_worktree(&feature).expect("remove worktree");
        assert!(!feature.exists());
        let stale = worktrees.path().join("stale");
        repo.add_worktree(&stale, Some("stale"), true, None)
            .expect("add stale");
        std::fs::remove_dir_all(&stale).expect("remove stale directory");
        let pruned = repo.prune_worktrees().expect("prune");
        assert!(!pruned.pruned.is_empty(), "{:?}", pruned.pruned);
        let after = repo.worktrees().expect("list after prune");
        assert!(after.iter().all(|row| !row.prunable));
    }

    #[test]
    fn submodules_report_pins_dirt_and_actions_with_a_typed_unavailable() {
        let plain = init_repo();
        let plain_repo = repo(&plain);
        let listing = plain_repo.submodules().expect("submodule listing");
        assert!(!listing.available);
        assert!(listing.submodules.is_empty());
        let unavailable = plain_repo
            .submodule_action(SubmoduleAction::Init, None)
            .expect_err("no .gitmodules");
        assert_eq!(unavailable.kind(), GitErrorKind::SubmoduleUnavailable);

        // A real submodule: an init'd inner repository added to an outer one over the local
        // file transport with the same pinned Git install.
        let inner = init_repo();
        let outer = init_repo();
        let url = inner.path().to_string_lossy().replace('\\', "/");
        git(
            outer.path(),
            &[
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                "-q",
                &url,
                "sub",
            ],
        );
        git(outer.path(), &["commit", "-qm", "add the submodule"]);
        let outer_repo = repo(&outer);
        let listing = outer_repo.submodules().expect("submodule listing");
        assert!(listing.available);
        assert_eq!(listing.submodules.len(), 1);
        let row = &listing.submodules[0];
        assert_eq!(row.path, "sub");
        assert_eq!(row.pin.len(), 40);
        assert_eq!(row.state, SubmoduleState::Initialized);
        assert!(!row.dirty);
        assert!(row.url.is_some());
        assert!(row.commit.is_some());

        // A dirty working tree inside the submodule is reported, not hidden.
        std::fs::write(outer.path().join("sub/README.md"), "changed in sub\n").expect("write");
        let dirty = outer_repo.submodules().expect("dirty listing");
        assert_eq!(dirty.submodules[0].state, SubmoduleState::Modified);
        assert!(dirty.submodules[0].dirty);
        git(&outer.path().join("sub"), &["checkout", "--", "README.md"]);

        // init/update/sync run argv-only, bounded, and name only a declared path. The plan is the
        // preflight the durable job path shares, so its exact argv is asserted here.
        let planned = outer_repo
            .submodule_action_plan(SubmoduleAction::Update, Some("sub"))
            .expect("update plan");
        assert_eq!(
            planned.argv,
            vec!["submodule", "update", "--init", "--checkout", "--", "sub"]
        );
        assert_eq!(planned.path.as_deref(), Some("sub"));
        assert_eq!(planned.action, SubmoduleAction::Update);
        let planned_sync = outer_repo
            .submodule_action_plan(SubmoduleAction::Sync, None)
            .expect("sync plan");
        assert_eq!(planned_sync.argv, vec!["submodule", "sync"]);
        assert!(planned.argv.iter().all(|arg| arg != "--force"));
        let init = outer_repo
            .submodule_action(SubmoduleAction::Init, Some("sub"))
            .expect("init");
        assert_eq!(init.action, SubmoduleAction::Init);
        assert_eq!(init.path.as_deref(), Some("sub"));
        let unknown = outer_repo
            .submodule_action(SubmoduleAction::Init, Some("nope"))
            .expect_err("not declared");
        assert_eq!(unknown.kind(), GitErrorKind::SubmoduleNotFound);

        git(outer.path(), &["submodule", "deinit", "-f", "--", "sub"]);
        let deinitialized = outer_repo.submodules().expect("deinitialized listing");
        assert_eq!(
            deinitialized.submodules[0].state,
            SubmoduleState::Uninitialized
        );
        let update = outer_repo
            .submodule_action(SubmoduleAction::Update, None)
            .expect("update");
        assert_eq!(update.action, SubmoduleAction::Update);
        let after = outer_repo.submodules().expect("updated listing");
        assert_eq!(after.submodules[0].state, SubmoduleState::Initialized);
        let sync = outer_repo
            .submodule_action(SubmoduleAction::Sync, Some("sub"))
            .expect("sync");
        assert_eq!(sync.action, SubmoduleAction::Sync);
        let bad_action = SubmoduleAction::parse("frobnicate").expect_err("bad action");
        assert_eq!(bad_action.kind(), GitErrorKind::InvalidRequest);
    }

    // ── merge conflicts (gap phase merge-conflict editor) ──────────────────────────────────

    /// Run git without asserting success (a conflict is an expected non-zero exit).
    fn git_may_fail(dir: &Path, args: &[&str]) -> std::process::Output {
        Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .expect("git runs")
    }

    /// Leave `main` and `feature` conflicting on `README.md` (two content lines), returning the
    /// temporary repository with the merge in progress.
    fn merge_conflict_repo() -> TempDir {
        let temp = init_repo();
        let root = temp.path();
        std::fs::write(root.join("README.md"), "line 1\nOURS\nline 3\n").expect("ours");
        git(root, &["commit", "-qam", "ours"]);
        git(root, &["checkout", "-q", "-b", "feature", "HEAD~1"]);
        std::fs::write(root.join("README.md"), "line 1\nTHEIRS\nline 3\n").expect("theirs");
        git(root, &["commit", "-qam", "theirs"]);
        git(root, &["checkout", "-q", "main"]);
        let merge = git_may_fail(root, &["merge", "-q", "feature"]);
        assert!(!merge.status.success(), "the merge must conflict");
        temp
    }

    /// Leave `main` and `feature` each rewriting the same `README.md` line, with `main` checked out
    /// and no operation in progress (the start-operation tests drive the conflict themselves).
    fn conflict_branches_repo() -> TempDir {
        let temp = init_repo();
        let root = temp.path();
        std::fs::write(root.join("README.md"), "line 1\nOURS\nline 3\n").expect("ours");
        git(root, &["commit", "-qam", "ours"]);
        git(root, &["checkout", "-q", "-b", "feature", "HEAD~1"]);
        std::fs::write(root.join("README.md"), "line 1\nTHEIRS\nline 3\n").expect("theirs");
        git(root, &["commit", "-qam", "theirs"]);
        git(root, &["checkout", "-q", "main"]);
        temp
    }

    /// `main` with a `second` commit then a `third` commit, both rewriting the same `README.md`
    /// line, so reverting `second` conflicts with `third`.
    fn revert_conflict_repo() -> TempDir {
        let temp = init_repo();
        let root = temp.path();
        std::fs::write(root.join("README.md"), "line 1\nSECOND\nline 3\n").expect("second");
        git(root, &["commit", "-qam", "second"]);
        std::fs::write(root.join("README.md"), "line 1\nTHIRD\nline 3\n").expect("third");
        git(root, &["commit", "-qam", "third"]);
        temp
    }

    /// Run git and return its trimmed stdout (asserting success).
    fn git_text(dir: &Path, args: &[&str]) -> String {
        let output = git_may_fail(dir, args);
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    /// Run git with stdin and return its trimmed stdout (asserting success).
    fn git_text_with_input(dir: &Path, args: &[&str], input: &[u8]) -> String {
        use std::io::Write;
        let mut child = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("git runs");
        child
            .stdin
            .as_mut()
            .expect("stdin")
            .write_all(input)
            .expect("write stdin");
        let output = child.wait_with_output().expect("git waits");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    /// Run git with stdin, asserting success and discarding stdout.
    fn git_with_input(dir: &Path, args: &[&str], input: &[u8]) {
        let _ = git_text_with_input(dir, args, input);
    }

    /// Stage a symbolic link at `name` (target text is the blob; no link is created on disk).
    fn add_symlink(dir: &Path, name: &str, target: &str) {
        let oid = git_text_with_input(dir, &["hash-object", "-w", "--stdin"], target.as_bytes());
        let spec = format!("120000,{oid},{name}");
        git(dir, &["update-index", "--add", "--cacheinfo", &spec]);
    }

    /// Stage a submodule gitlink at `name` pointing at the commit object `commit`.
    fn add_gitlink(dir: &Path, name: &str, commit: &str) {
        let spec = format!("160000,{commit},{name}");
        git(dir, &["update-index", "--add", "--cacheinfo", &spec]);
    }

    /// A real merge conflict on a binary file (`blob.bin`), both sides modified.
    fn binary_merge_repo() -> TempDir {
        let temp = init_repo();
        let root = temp.path();
        std::fs::write(root.join("blob.bin"), [0_u8, 1, 2, 0]).expect("base binary");
        git(root, &["add", "--", "blob.bin"]);
        git(root, &["commit", "-qm", "binary base"]);
        git(root, &["checkout", "-q", "-b", "binfeature"]);
        std::fs::write(root.join("blob.bin"), [0_u8, 1, 2, 7]).expect("theirs");
        git(root, &["add", "--", "blob.bin"]);
        git(root, &["commit", "-qm", "binary theirs"]);
        git(root, &["checkout", "-q", "main"]);
        std::fs::write(root.join("blob.bin"), [0_u8, 1, 2, 9]).expect("ours");
        git(root, &["add", "--", "blob.bin"]);
        git(root, &["commit", "-qm", "binary ours"]);
        let merge = git_may_fail(root, &["merge", "-q", "binfeature"]);
        assert!(!merge.status.success(), "the binary merge must conflict");
        temp
    }

    /// A real delete/modify merge where our side deleted `README.md` (`DU`).
    fn delete_modify_repo() -> TempDir {
        let temp = init_repo();
        let root = temp.path();
        git(root, &["rm", "-q", "README.md"]);
        git(root, &["commit", "-qm", "ours deletes"]);
        git(root, &["checkout", "-q", "-b", "feature", "HEAD~1"]);
        std::fs::write(root.join("README.md"), "line 1\nTHEIRS\nline 3\n").expect("theirs");
        git(root, &["commit", "-qam", "theirs modifies"]);
        git(root, &["checkout", "-q", "main"]);
        let merge = git_may_fail(root, &["merge", "-q", "feature"]);
        assert!(!merge.status.success(), "delete/modify must conflict");
        temp
    }

    /// A real modify/delete merge where their side deleted `README.md` (`UD`).
    fn modify_delete_repo() -> TempDir {
        let temp = init_repo();
        let root = temp.path();
        std::fs::write(root.join("README.md"), "line 1\nOURS\nline 3\n").expect("ours");
        git(root, &["commit", "-qam", "ours modifies"]);
        git(root, &["checkout", "-q", "-b", "feature", "HEAD~1"]);
        git(root, &["rm", "-q", "README.md"]);
        git(root, &["commit", "-qm", "theirs deletes"]);
        git(root, &["checkout", "-q", "main"]);
        let merge = git_may_fail(root, &["merge", "-q", "feature"]);
        assert!(!merge.status.success(), "modify/delete must conflict");
        temp
    }

    /// A real symbolic-link merge conflict built entirely with index plumbing (so the test works on
    /// a host where creating links needs privileges; the engine never depends on that).
    fn symlink_conflict_repo() -> TempDir {
        let temp = TempDir::new().expect("temp repo");
        let root = temp.path();
        git(root, &["init", "-q", "-b", "main"]);
        git(root, &["config", "user.name", "Codedon Test"]);
        git(root, &["config", "user.email", "test@example.invalid"]);
        git(root, &["config", "core.autocrlf", "false"]);
        add_symlink(root, "link", "target-base");
        git(root, &["commit", "-qm", "base"]);
        git(root, &["checkout", "-q", "-b", "feature"]);
        add_symlink(root, "link", "target-theirs");
        git(root, &["commit", "-qm", "theirs"]);
        git(root, &["checkout", "-q", "main"]);
        add_symlink(root, "link", "target-ours");
        git(root, &["commit", "-qm", "ours"]);
        let merge = git_may_fail(root, &["merge", "-q", "feature"]);
        assert!(!merge.status.success(), "the symlink merge must conflict");
        temp
    }

    /// A real submodule-gitlink merge conflict built with index plumbing.
    fn submodule_conflict_repo() -> TempDir {
        let temp = init_repo();
        let root = temp.path();
        let tree = git_text(root, &["write-tree"]);
        let commit = |message: &str| {
            let output = Command::new("git")
                .arg("-C")
                .arg(root)
                .args(["commit-tree", &tree, "-m", message])
                .env("GIT_TERMINAL_PROMPT", "0")
                .output()
                .expect("git runs");
            assert!(
                output.status.success(),
                "commit-tree: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        };
        let base = commit("sub base");
        add_gitlink(root, "vendor-sub", &base);
        git(root, &["commit", "-qm", "base gitlink"]);
        git(root, &["checkout", "-q", "-b", "feature"]);
        let theirs = commit("sub theirs");
        add_gitlink(root, "vendor-sub", &theirs);
        git(root, &["commit", "-qm", "theirs gitlink"]);
        git(root, &["checkout", "-q", "main"]);
        let ours = commit("sub ours");
        add_gitlink(root, "vendor-sub", &ours);
        git(root, &["commit", "-qm", "ours gitlink"]);
        let merge = git_may_fail(root, &["merge", "-q", "feature"]);
        assert!(!merge.status.success(), "the gitlink merge must conflict");
        temp
    }

    /// A text merge conflict on `notes.txt` with a custom `.gitattributes` line, optionally with a
    /// configured custom merge driver (name, command).
    fn custom_marker_repo(attributes: &str, driver: Option<(&str, &str)>) -> TempDir {
        let temp = init_repo();
        let root = temp.path();
        if let Some((name, command)) = driver {
            git(
                root,
                &["config", &format!("merge.{name}.name"), "test driver"],
            );
            git(root, &["config", &format!("merge.{name}.driver"), command]);
        }
        std::fs::write(
            root.join(".gitattributes"),
            format!("notes.txt {attributes}\n"),
        )
        .expect("attributes");
        std::fs::write(root.join("notes.txt"), "line 1\nline 2\n").expect("notes base");
        git(root, &["add", "--", ".gitattributes", "notes.txt"]);
        git(root, &["commit", "-qm", "attr base"]);
        git(root, &["checkout", "-q", "-b", "attrfeature"]);
        std::fs::write(root.join("notes.txt"), "line 1\ntheirs\n").expect("theirs notes");
        git(root, &["commit", "-qam", "attr theirs"]);
        git(root, &["checkout", "-q", "main"]);
        std::fs::write(root.join("notes.txt"), "line 1\nours\n").expect("ours notes");
        git(root, &["commit", "-qam", "attr ours"]);
        let merge = git_may_fail(root, &["merge", "-q", "attrfeature"]);
        assert!(!merge.status.success(), "the attribute merge must conflict");
        temp
    }

    /// A real `git am -3` conflict on `README.md` (one patch that does not apply cleanly).
    fn am_conflict_repo() -> TempDir {
        let temp = init_repo();
        let root = temp.path();
        std::fs::write(root.join("README.md"), "line 1\npatched\nline 3\n").expect("patch side");
        git(root, &["commit", "-qam", "patch side"]);
        let patch = git_may_fail(root, &["format-patch", "-1", "--stdout"]);
        assert!(patch.status.success(), "format-patch");
        let patch_file = tempfile::NamedTempFile::new().expect("patch file");
        std::fs::write(patch_file.path(), &patch.stdout).expect("write patch");
        let patch_path = patch_file.path().to_string_lossy().to_string();
        git(root, &["reset", "-q", "--hard", "HEAD~1"]);
        std::fs::write(root.join("README.md"), "line 1\nmainline\nline 3\n").expect("main side");
        git(root, &["commit", "-qam", "main side"]);
        let am = git_may_fail(root, &["am", "-3", &patch_path]);
        assert!(!am.status.success(), "the am must stop on a conflict");
        temp
    }

    #[test]
    fn conflict_markers_parse_regions_and_eol_forms() {
        let plain = "before\n<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> topic\nafter\n";
        let parsed = parse_conflict_markers(plain).expect("plain markers");
        assert!(!parsed.bom);
        assert_eq!(parsed.eol, ConflictEol::Lf);
        assert!(parsed.trailing_newline);
        assert!(parsed.markers);
        assert_eq!(parsed.regions.len(), 1);
        let region = &parsed.regions[0];
        assert_eq!(region.index, 0);
        assert_eq!(region.ours_text, "ours\n");
        assert_eq!(region.base_text, None);
        assert_eq!(region.theirs_text, "theirs\n");
        assert_eq!(region.start_line, 2);
        assert_eq!(region.end_line, 6);
        assert!(plain.starts_with("before\n"));
        // UTF-16 offsets: `before\n` is seven units, and the region ends after `>>>>>>> topic\n`.
        assert_eq!(region.start, 7);
        assert_eq!(region.end, 54);

        // diff3 adds the base block, and CRLF + no trailing newline must not lose or invent a byte.
        let crlf = "pre\r\n<<<<<<< HEAD\r\nours\r\n||||||| base\r\nbase\r\n=======\r\ntheirs\r\n>>>>>>> topic";
        let parsed = parse_conflict_markers(crlf).expect("diff3 crlf");
        assert_eq!(parsed.eol, ConflictEol::Crlf);
        assert!(!parsed.trailing_newline);
        assert_eq!(parsed.regions.len(), 1);
        assert_eq!(parsed.regions[0].ours_text, "ours\r\n");
        assert_eq!(parsed.regions[0].base_text.as_deref(), Some("base\r\n"));
        assert_eq!(parsed.regions[0].theirs_text, "theirs\r\n");
        assert_eq!(parsed.regions[0].end, crlf.encode_utf16().count() as u32);

        // A BOM is reported and offsets are in UTF-16 units of the text INCLUDING the BOM.
        let bom = "\u{feff}<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> x\n";
        let parsed = parse_conflict_markers(bom).expect("bom markers");
        assert!(parsed.bom);
        assert_eq!(parsed.regions[0].start, 1);
        assert_eq!(parsed.regions[0].ours_text, "ours\n");

        // A multi-byte character before a region shifts the UTF-16 offset, not the byte offset.
        let emoji = "😀\n<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> x\n";
        let parsed = parse_conflict_markers(emoji).expect("emoji markers");
        assert_eq!(parsed.regions[0].start, 3);

        // Ordinary equals/pipe/greater lines outside a region are content, not markers.
        let ordinary = "a\n=======\nb\n>>>>>>> not a marker\n";
        let parsed = parse_conflict_markers(ordinary).expect("ordinary lines");
        assert!(!parsed.markers);
        assert!(parsed.regions.is_empty());
        assert_eq!(parsed.eol, ConflictEol::Lf);
    }

    #[test]
    fn conflict_markers_refuse_malformed_and_nested_typed() {
        let nested =
            "<<<<<<< a\none\n<<<<<<< b\ntwo\n=======\nthree\n>>>>>>> b\n=======\nfour\n>>>>>>> a\n";
        let error = parse_conflict_markers(nested).expect_err("nested markers");
        assert_eq!(error.kind(), GitErrorKind::ConflictMarkers);
        assert!(error.message().contains("nested"));

        let unterminated = "<<<<<<< a\nours\n=======\ntheirs\n";
        let error = parse_conflict_markers(unterminated).expect_err("unterminated");
        assert_eq!(error.kind(), GitErrorKind::ConflictMarkers);
        assert!(error.message().contains("unterminated"));

        let early_end = "<<<<<<< a\nours\n>>>>>>> a\n";
        let error = parse_conflict_markers(early_end).expect_err("end before separator");
        assert_eq!(error.kind(), GitErrorKind::ConflictMarkers);

        let separator_first = "<<<<<<< a\nours\n=======\ntheirs\n=======\nmore\n>>>>>>> a\n";
        let error = parse_conflict_markers(separator_first).expect_err("second separator");
        assert_eq!(error.kind(), GitErrorKind::ConflictMarkers);

        // Eight marker characters are a custom marker size, not this engine's format: content.
        let longer = "aaaaaaaaaa<<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>>> x\n";
        assert!(
            !parse_conflict_markers(longer)
                .expect("longer markers")
                .markers
        );
    }

    #[test]
    fn conflicts_list_and_read_the_stage_blobs_of_a_real_merge() {
        let temp = merge_conflict_repo();
        let repo = repo(&temp);
        let listing = repo.conflicts().expect("conflicts");
        assert_eq!(listing.operation, Some(ConflictOperation::Merge));
        assert_eq!(listing.files.len(), 1);
        assert!(!listing.truncated);
        let row = &listing.files[0];
        assert_eq!(row.path.as_str(), "README.md");
        assert_eq!(row.code, ConflictCode::BothModified);
        assert_eq!(row.kind, ConflictKind::Text);
        assert!(row.worktree_present);

        let data = repo
            .conflict_file(&path("README.md"))
            .expect("conflict data");
        assert_eq!(data.code, row.code);
        assert_eq!(data.operation, Some(ConflictOperation::Merge));
        let base = data.base.as_ref().expect("base stage");
        let ours = data.ours.as_ref().expect("ours stage");
        let theirs = data.theirs.as_ref().expect("theirs stage");
        assert_eq!(base.text, "line 1\nline 2\nline 3\n");
        assert_eq!(ours.text, "line 1\nOURS\nline 3\n");
        assert_eq!(theirs.text, "line 1\nTHEIRS\nline 3\n");
        assert_eq!((base.stage, ours.stage, theirs.stage), (1, 2, 3));
        let worktree = data.worktree.as_ref().expect("worktree");
        assert!(worktree.markers);
        assert_eq!(worktree.eol, ConflictEol::Lf);
        assert_eq!(data.regions.len(), 1);
        assert_eq!(data.regions[0].ours_text, "OURS\n");
        assert_eq!(data.regions[0].theirs_text, "THEIRS\n");
    }

    #[test]
    fn conflicts_detect_cherry_pick_rebase_abort_and_continue() {
        // cherry-pick: a mismatch abort is refused, the right abort clears the state.
        {
            let temp = init_repo();
            let root = temp.path();
            std::fs::write(root.join("README.md"), "line 1\nPICKED\nline 3\n").expect("pick");
            git(root, &["commit", "-qam", "picked"]);
            let picked = git_may_fail(root, &["rev-parse", "HEAD"]);
            let picked_sha = String::from_utf8_lossy(&picked.stdout).trim().to_string();
            assert_eq!(picked_sha.len(), 40);
            git(root, &["reset", "-q", "--hard", "HEAD~1"]);
            std::fs::write(root.join("README.md"), "line 1\nMAIN\nline 3\n").expect("main");
            git(root, &["commit", "-qam", "main"]);
            let cherry = git_may_fail(root, &["cherry-pick", &picked_sha]);
            assert!(!cherry.status.success(), "the cherry-pick must conflict");
            let repo = repo(&temp);
            assert_eq!(
                repo.operation().expect("state"),
                Some(ConflictOperation::CherryPick)
            );
            let mismatch = repo
                .abort_conflict(ConflictOperation::Merge)
                .expect_err("wrong operation");
            assert_eq!(mismatch.kind(), GitErrorKind::OperationMismatch);
            assert_eq!(
                repo.abort_conflict(ConflictOperation::CherryPick)
                    .expect("abort"),
                ConflictOperation::CherryPick
            );
            assert_eq!(repo.operation().expect("state"), None);
            let nothing = repo
                .abort_conflict(ConflictOperation::CherryPick)
                .expect_err("nothing in progress");
            assert_eq!(nothing.kind(), GitErrorKind::NoOperationInProgress);
        }

        // rebase: abort is the rebase abort, and continuing with an unresolved file is refused.
        {
            let temp = init_repo();
            let root = temp.path();
            std::fs::write(root.join("README.md"), "line 1\nSIDE\nline 3\n").expect("side");
            git(root, &["commit", "-qam", "side"]);
            git(root, &["checkout", "-q", "-b", "working", "HEAD~1"]);
            std::fs::write(root.join("README.md"), "line 1\nWORK\nline 3\n").expect("work");
            git(root, &["commit", "-qam", "work"]);
            let rebase = git_may_fail(root, &["rebase", "main"]);
            assert!(!rebase.status.success(), "the rebase must conflict");
            let repo = repo(&temp);
            assert_eq!(
                repo.operation().expect("state"),
                Some(ConflictOperation::Rebase)
            );
            let unresolved = repo.continue_conflict().expect_err("unresolved");
            assert_eq!(unresolved.kind(), GitErrorKind::ConflictUnresolved);
            let aborted = repo
                .abort_conflict(ConflictOperation::Rebase)
                .expect("rebase abort");
            assert_eq!(aborted, ConflictOperation::Rebase);
        }

        // merge: resolving the file and staging it lets continue finish the merge.
        {
            let temp = merge_conflict_repo();
            let root = temp.path();
            let repo = repo(&temp);
            let data = repo.conflict_file(&path("README.md")).expect("data");
            let worktree = data.worktree.expect("worktree");
            let resolved = worktree.text.replace(
                "<<<<<<< HEAD\nOURS\n=======\nTHEIRS\n>>>>>>> feature\n",
                "BOTH\n",
            );
            std::fs::write(root.join("README.md"), resolved).expect("resolution");
            git(root, &["add", "--", "README.md"]);
            let outcome = repo.continue_conflict().expect("continue");
            assert_eq!(outcome.operation, ConflictOperation::Merge);
            assert_eq!(outcome.next, None);
            assert_eq!(outcome.remaining, 0);
            assert_eq!(repo.operation().expect("state"), None);
            let merged = std::fs::read_to_string(root.join("README.md")).expect("merged");
            assert!(merged.contains("BOTH"));
        }
    }

    #[test]
    fn conflict_data_reports_binary_oversize_and_delete_modify_without_guessing() {
        // A binary conflict is reported by size/digest with no decoded text (the old refusal is
        // gone: the editor can now choose a side without decoding anything).
        {
            let temp = binary_merge_repo();
            let repo = repo(&temp);
            let data = repo.conflict_file(&path("blob.bin")).expect("binary data");
            assert_eq!(data.kind, ConflictKind::Text);
            let ours = data.ours.as_ref().expect("ours");
            let theirs = data.theirs.as_ref().expect("theirs");
            assert!(ours.binary && theirs.binary);
            assert!(!ours.readable && !theirs.readable);
            assert!(ours.text.is_empty() && theirs.text.is_empty());
            assert_eq!(ours.bytes, 4);
            assert!(ours.digest.is_some());
            assert_eq!(data.regions.len(), 0);
            let worktree = data.worktree.as_ref().expect("worktree");
            assert!(worktree.binary);
            assert!(!worktree.readable);
            assert!(
                data.note
                    .as_deref()
                    .is_some_and(|note| note.contains("binary"))
            );

            // Keeping their side materialises exactly their bytes and clears the conflict.
            let outcome = repo
                .resolve_conflict_action(&path("blob.bin"), ConflictAction::KeepTheirs)
                .expect("keep theirs");
            assert!(outcome.staged && !outcome.deleted);
            assert_eq!(outcome.remaining, 0);
            assert_eq!(
                std::fs::read(temp.path().join("blob.bin")).expect("bytes"),
                [0, 1, 2, 7]
            );
            assert!(
                repo.unmerged_entries(Some(&path("blob.bin")))
                    .expect("entries")
                    .is_empty()
            );
        }

        // A conflict whose blobs and copy exceed the read budget is reported as not loaded, with a
        // stated reason; its sides keep their size so a whole-side choice stays possible.
        {
            let temp = init_repo();
            let root = temp.path();
            let mut lines = String::new();
            for index in 1..=40_000 {
                lines.push_str(&format!("line {index}\n"));
            }
            std::fs::write(root.join("huge.txt"), &lines).expect("huge");
            git(root, &["add", "--", "huge.txt"]);
            git(root, &["commit", "-qm", "huge base"]);
            git(root, &["checkout", "-q", "-b", "hugefeature"]);
            let theirs = lines.replacen("line 1\n", "line 1 theirs\n", 1);
            std::fs::write(root.join("huge.txt"), &theirs).expect("huge theirs");
            git(root, &["add", "--", "huge.txt"]);
            git(root, &["commit", "-qm", "huge theirs"]);
            git(root, &["checkout", "-q", "main"]);
            let ours = lines.replacen("line 1\n", "line 1 ours\n", 1);
            std::fs::write(root.join("huge.txt"), &ours).expect("huge ours");
            git(root, &["commit", "-qam", "huge ours"]);
            let merge = git_may_fail(root, &["merge", "-q", "hugefeature"]);
            assert!(!merge.status.success(), "the huge merge must conflict");
            let repo = repo(&temp);
            let data = repo.conflict_file(&path("huge.txt")).expect("huge data");
            let unread = data
                .base
                .iter()
                .chain(data.ours.iter())
                .chain(data.theirs.iter())
                .filter(|side| !side.readable)
                .count();
            assert!(unread > 0, "some side exceeds the budget");
            assert!(
                data.note
                    .as_deref()
                    .is_some_and(|note| note.contains("budget"))
            );
            // The work-tree copy itself is below the per-side cap, so its regions still parse
            // even though a stage side was left unread.
            assert!(data.worktree.as_ref().is_some_and(|copy| copy.readable));
        }

        // delete/modify: no marker region; the missing side is `None`, never invented.
        {
            let temp = delete_modify_repo();
            let repo = repo(&temp);
            let listing = repo.conflicts().expect("delete/modify listing");
            assert_eq!(listing.files[0].code, ConflictCode::DeletedByUs);
            let data = repo.conflict_file(&path("README.md")).expect("delete data");
            assert!(data.ours.is_none());
            assert!(data.theirs.is_some());
            assert!(data.base.is_some());
            assert!(!data.worktree.as_ref().expect("worktree").markers);
            assert!(data.regions.is_empty());
            let missed = repo
                .resolve_conflict_action(&path("README.md"), ConflictAction::KeepOurs)
                .expect_err("no ours stage");
            assert_eq!(missed.kind(), GitErrorKind::ConflictUnsupported);
            assert!(missed.message().contains("no ours stage"));
        }
    }

    #[test]
    fn conflict_actions_keep_a_side_or_delete_the_path_with_real_repositories() {
        // Delete/modify (`DU`): keeping their side restores their content.
        {
            let temp = delete_modify_repo();
            let repo = repo(&temp);
            let listing = repo.conflicts().expect("listing");
            assert_eq!(listing.files[0].code, ConflictCode::DeletedByUs);
            let data = repo.conflict_file(&path("README.md")).expect("data");
            assert!(data.ours.is_none());
            assert!(data.theirs.is_some());
            let outcome = repo
                .resolve_conflict_action(&path("README.md"), ConflictAction::KeepTheirs)
                .expect("keep theirs");
            assert!(outcome.staged);
            assert_eq!(outcome.remaining, 0);
            assert_eq!(
                std::fs::read_to_string(temp.path().join("README.md")).expect("read"),
                "line 1\nTHEIRS\nline 3\n"
            );
        }

        // Modify/delete (`UD`): keeping our side restores our content.
        {
            let temp = modify_delete_repo();
            let root = temp.path();
            let repo = repo(&temp);
            let listing = repo.conflicts().expect("listing");
            assert_eq!(listing.files[0].code, ConflictCode::DeletedByThem);
            let data = repo.conflict_file(&path("README.md")).expect("data");
            assert!(data.ours.is_some());
            assert!(data.theirs.is_none());
            let refused = repo
                .resolve_conflict_action(&path("README.md"), ConflictAction::KeepTheirs)
                .expect_err("no theirs stage");
            assert_eq!(refused.kind(), GitErrorKind::ConflictUnsupported);
            repo.resolve_conflict_action(&path("README.md"), ConflictAction::KeepOurs)
                .expect("keep ours");
            assert_eq!(
                std::fs::read_to_string(root.join("README.md")).expect("read"),
                "line 1\nOURS\nline 3\n"
            );
        }

        // Delete resolves a deletion conflict: the path leaves the index and the work tree.
        {
            let temp = delete_modify_repo();
            let repo = repo(&temp);
            let outcome = repo
                .resolve_conflict_action(&path("README.md"), ConflictAction::Delete)
                .expect("delete");
            assert!(outcome.staged && outcome.deleted);
            assert_eq!(outcome.remaining, 0);
            assert!(!temp.path().join("README.md").exists());
            assert!(!git_text(temp.path(), &["ls-files", "--", "README.md"]).contains("README.md"));
        }

        // Add/delete (`AU` / `UA`) states built with the index plumbing: the present side can be
        // kept, the absent side is a typed refusal, and delete clears the entry.
        {
            let temp = init_repo();
            let root = temp.path();
            let ours_oid = git_text_with_input(root, &["hash-object", "-w", "--stdin"], b"ours\n");
            let theirs_oid =
                git_text_with_input(root, &["hash-object", "-w", "--stdin"], b"theirs\n");
            git_with_input(
                root,
                &["update-index", "--add", "--index-info"],
                format!("100644 {ours_oid} 2\tau.txt\n").as_bytes(),
            );
            git_with_input(
                root,
                &["update-index", "--add", "--index-info"],
                format!("100644 {theirs_oid} 3\tua.txt\n").as_bytes(),
            );
            let repo = repo(&temp);
            let listing = repo.conflicts().expect("listing");
            assert_eq!(listing.files.len(), 2);
            let au = listing
                .files
                .iter()
                .find(|row| row.path.as_str() == "au.txt")
                .expect("au row");
            let ua = listing
                .files
                .iter()
                .find(|row| row.path.as_str() == "ua.txt")
                .expect("ua row");
            assert_eq!(au.code, ConflictCode::AddedByUs);
            assert_eq!(ua.code, ConflictCode::AddedByThem);
            let refused = repo
                .resolve_conflict_action(&path("au.txt"), ConflictAction::KeepTheirs)
                .expect_err("no theirs stage");
            assert_eq!(refused.kind(), GitErrorKind::ConflictUnsupported);
            repo.resolve_conflict_action(&path("au.txt"), ConflictAction::KeepOurs)
                .expect("keep ours");
            repo.resolve_conflict_action(&path("ua.txt"), ConflictAction::KeepTheirs)
                .expect("keep theirs");
            assert_eq!(repo.unmerged_count().expect("count"), 0);
            assert_eq!(
                std::fs::read_to_string(root.join("au.txt")).expect("au content"),
                "ours\n"
            );
            assert_eq!(
                std::fs::read_to_string(root.join("ua.txt")).expect("ua content"),
                "theirs\n"
            );

            // Both-deleted (`DD`): a stage-1-only entry; delete resolves it.
            let base_oid = git_text_with_input(root, &["hash-object", "-w", "--stdin"], b"base\n");
            git_with_input(
                root,
                &["update-index", "--add", "--index-info"],
                format!("100644 {base_oid} 1\tdd.txt\n").as_bytes(),
            );
            let data = repo.conflict_file(&path("dd.txt")).expect("dd data");
            assert_eq!(data.code, ConflictCode::BothDeleted);
            assert!(data.ours.is_none() && data.theirs.is_none());
            repo.resolve_conflict_action(&path("dd.txt"), ConflictAction::Delete)
                .expect("delete dd");
            assert_eq!(repo.unmerged_count().expect("count"), 0);
        }
    }

    #[test]
    fn symlink_conflicts_report_targets_and_keep_a_side_without_dereferencing() {
        let temp = symlink_conflict_repo();
        let root = temp.path();
        let repo = repo(&temp);
        let listing = repo.conflicts().expect("listing");
        assert_eq!(listing.files[0].kind, ConflictKind::Symlink);
        assert_eq!(listing.files[0].code, ConflictCode::BothModified);
        let data = repo
            .conflict_file(&path("link"))
            .expect("symlink conflict data");
        assert_eq!(data.kind, ConflictKind::Symlink);
        assert_eq!(
            data.base.as_ref().and_then(|side| side.target.as_deref()),
            Some("target-base")
        );
        assert_eq!(
            data.ours.as_ref().and_then(|side| side.target.as_deref()),
            Some("target-ours")
        );
        assert_eq!(
            data.theirs.as_ref().and_then(|side| side.target.as_deref()),
            Some("target-theirs")
        );
        assert_eq!(data.ours.as_ref().expect("ours").mode, "120000");
        assert!(data.worktree.is_none(), "the link is never read");
        assert!(
            data.note
                .as_deref()
                .is_some_and(|note| note.contains("never dereferenced"))
        );
        assert!(data.regions.is_empty());

        let ours_oid = data.ours.as_ref().expect("ours").oid.clone();
        let outcome = repo
            .resolve_conflict_action(&path("link"), ConflictAction::KeepOurs)
            .expect("keep ours");
        assert!(outcome.staged);
        assert_eq!(outcome.remaining, 0);
        let index_row = git_text(root, &["ls-files", "-s", "--", "link"]);
        assert!(
            index_row.starts_with("120000 "),
            "the kept side stays a symbolic link: {index_row}"
        );
        assert!(index_row.contains(&ours_oid));
    }

    #[test]
    fn submodule_conflicts_keep_a_side_through_the_index_not_a_checkout() {
        let temp = submodule_conflict_repo();
        let repo = repo(&temp);
        let listing = repo.conflicts().expect("listing");
        assert_eq!(listing.files[0].kind, ConflictKind::Submodule);
        let data = repo
            .conflict_file(&path("vendor-sub"))
            .expect("submodule conflict data");
        assert_eq!(data.kind, ConflictKind::Submodule);
        let ours = data.ours.as_ref().expect("ours");
        let theirs = data.theirs.as_ref().expect("theirs");
        assert_eq!(ours.mode, "160000");
        assert_eq!(ours.bytes, 0);
        assert!(ours.digest.is_none() && !ours.readable && !ours.binary);
        assert!(data.worktree.is_none());
        assert!(
            data.note
                .as_deref()
                .is_some_and(|note| note.contains("submodule"))
        );
        let theirs_oid = theirs.oid.clone();
        let outcome = repo
            .resolve_conflict_action(&path("vendor-sub"), ConflictAction::KeepTheirs)
            .expect("keep theirs");
        assert!(outcome.staged);
        assert_eq!(outcome.remaining, 0);
        let index_row = git_text(temp.path(), &["ls-files", "-s", "--", "vendor-sub"]);
        assert!(
            index_row.starts_with("160000 "),
            "the kept side stays a gitlink: {index_row}"
        );
        assert!(index_row.contains(&theirs_oid));
        assert_eq!(
            repo.operation().expect("operation"),
            Some(ConflictOperation::Merge)
        );
    }

    #[test]
    fn custom_marker_sizes_are_detected_and_parsed_or_fall_back_with_a_reason() {
        // A valid custom `conflict-marker-size` is detected through `git check-attr` and parsed.
        {
            let temp = custom_marker_repo("conflict-marker-size=3", None);
            let repo = repo(&temp);
            let data = repo
                .conflict_file(&path("notes.txt"))
                .expect("custom marker data");
            assert_eq!(data.marker_size, 3);
            assert_eq!(data.marker_attribute.as_deref(), Some("3"));
            assert_eq!(data.regions.len(), 1);
            assert_eq!(data.regions[0].ours_text, "ours\n");
            assert_eq!(data.regions[0].theirs_text, "theirs\n");
            assert!(data.worktree.as_ref().expect("worktree").markers);
            assert!(data.marker_note.is_none());
        }

        // An invalid attribute is a stated fallback to git's default 7: git itself warns and uses
        // seven characters, and the parser reads exactly those.
        {
            let temp = custom_marker_repo("conflict-marker-size=bogus", None);
            let repo = repo(&temp);
            let data = repo
                .conflict_file(&path("notes.txt"))
                .expect("invalid attribute data");
            assert_eq!(data.marker_size, 7);
            assert_eq!(data.marker_attribute.as_deref(), Some("bogus"));
            assert_eq!(data.regions.len(), 1);
            assert!(
                data.marker_note
                    .as_deref()
                    .is_some_and(|note| note.contains("not a positive integer"))
            );
        }

        // A custom merge driver that fails leaves no markers: whole-file mode with a named reason,
        // never a guessed region.
        {
            let temp = custom_marker_repo("merge=mydriver", Some(("mydriver", "false")));
            let repo = repo(&temp);
            let data = repo.conflict_file(&path("notes.txt")).expect("driver data");
            assert_eq!(data.merge_attribute.as_deref(), Some("mydriver"));
            assert!(data.regions.is_empty());
            assert!(!data.worktree.as_ref().expect("worktree").markers);
            assert!(
                data.marker_note
                    .as_deref()
                    .is_some_and(|note| note.contains("no conflict markers"))
            );
        }

        // The parser itself: an 8-character block parses as 8, and never as 7.
        let text = "<<<<<<<< HEAD\nours\n========\ntheirs\n>>>>>>>> topic\n";
        let parsed = parse_conflict_markers_with_size(text, 8).expect("8 markers");
        assert_eq!(parsed.regions.len(), 1);
        assert_eq!(parsed.regions[0].ours_text, "ours\n");
        let wrong = parse_conflict_markers_with_size(text, 7).expect("7 markers");
        assert!(wrong.regions.is_empty());
        let invalid = parse_conflict_markers_with_size(text, 0).expect_err("zero size");
        assert_eq!(invalid.kind(), GitErrorKind::ConflictMarkers);
        let over = parse_conflict_markers_with_size(text, CONFLICT_MARKER_SIZE_MAX + 1)
            .expect_err("over cap");
        assert_eq!(over.kind(), GitErrorKind::ConflictMarkers);
    }

    #[test]
    fn git_am_is_detected_aborted_and_continued_with_the_same_gating() {
        // Abort: the operation is `am`, and a request for a merge is a typed mismatch.
        {
            let temp = am_conflict_repo();
            let repo = repo(&temp);
            assert_eq!(
                repo.operation().expect("state"),
                Some(ConflictOperation::Am)
            );
            let listing = repo.conflicts().expect("listing");
            assert_eq!(listing.operation, Some(ConflictOperation::Am));
            assert_eq!(listing.files.len(), 1);
            let mismatch = repo
                .abort_conflict(ConflictOperation::Merge)
                .expect_err("wrong operation");
            assert_eq!(mismatch.kind(), GitErrorKind::OperationMismatch);
            let aborted = repo
                .abort_conflict(ConflictOperation::Am)
                .expect("am abort");
            assert_eq!(aborted, ConflictOperation::Am);
            assert_eq!(repo.operation().expect("state"), None);
            assert!(repo.conflicts().expect("listing").files.is_empty());
        }

        // Continue: resolve the conflicted patch by keeping their side, then `git am --continue`
        // applies the commit and the state is gone.
        {
            let temp = am_conflict_repo();
            let root = temp.path();
            let repo = repo(&temp);
            let unresolved = repo.continue_conflict().expect_err("unresolved");
            assert_eq!(unresolved.kind(), GitErrorKind::ConflictUnresolved);
            repo.resolve_conflict_action(&path("README.md"), ConflictAction::KeepTheirs)
                .expect("keep theirs");
            let outcome = repo.continue_conflict().expect("am continue");
            assert_eq!(outcome.operation, ConflictOperation::Am);
            assert_eq!(outcome.next, None);
            assert_eq!(outcome.remaining, 0);
            assert_eq!(repo.operation().expect("state"), None);
            let subject = git_text(root, &["log", "-1", "--format=%s"]);
            assert_eq!(subject, "patch side");
            assert!(
                std::fs::read_to_string(root.join("README.md"))
                    .expect("content")
                    .contains("patched")
            );
        }
    }

    // ── history operations: starting merge/rebase/cherry-pick, reverting a commit ─────────

    #[test]
    fn start_merge_completes_and_reports_the_new_head() {
        let temp = init_repo();
        let root = temp.path();
        git(root, &["checkout", "-q", "-b", "feature"]);
        std::fs::write(root.join("src/lib.rs"), "pub fn a() {}\npub fn b() {}\n").expect("b");
        git(root, &["commit", "-qam", "adds b"]);
        git(root, &["checkout", "-q", "main"]);
        std::fs::write(root.join("README.md"), "line 1\nline 2\nline 3\nline 4\n").expect("line");
        git(root, &["commit", "-qam", "main moves"]);
        let repo = repo(&temp);
        let before = git_text(root, &["rev-parse", "HEAD"]);
        let outcome = repo
            .start_operation(StartOperation::Merge, "feature")
            .expect("merge");
        assert!(outcome.completed());
        assert_eq!(outcome.in_progress, None);
        assert_eq!(outcome.conflicts, 0);
        let head = outcome.head.expect("head");
        assert_eq!(head, git_text(root, &["rev-parse", "HEAD"]));
        assert_ne!(head, before);
        assert!(!outcome.summary.is_empty());
        assert_eq!(repo.operation().expect("state"), None);
        // `git merge --no-edit` created a real merge commit: two parents and both changes present.
        let parents = git_text(root, &["log", "-1", "--format=%P"]);
        assert_eq!(parents.split_whitespace().count(), 2);
        assert!(
            std::fs::read_to_string(root.join("src/lib.rs"))
                .expect("lib")
                .contains("pub fn b")
        );
    }

    #[test]
    fn start_merge_fast_forwards_without_a_merge_commit() {
        let temp = init_repo();
        let root = temp.path();
        git(root, &["checkout", "-q", "-b", "feature"]);
        std::fs::write(root.join("src/lib.rs"), "pub fn a() {}\npub fn b() {}\n").expect("b");
        git(root, &["commit", "-qam", "adds b"]);
        git(root, &["checkout", "-q", "main"]);
        let repo = repo(&temp);
        let before = git_text(root, &["rev-parse", "HEAD"]);
        let outcome = repo
            .start_operation(StartOperation::Merge, "feature")
            .expect("merge");
        assert!(outcome.completed());
        let head = outcome.head.expect("head");
        assert_ne!(head, before);
        // A fast-forward moves HEAD but adds no merge commit: one parent.
        let parents = git_text(root, &["log", "-1", "--format=%P"]);
        assert_eq!(parents.split_whitespace().count(), 1);
    }

    #[test]
    fn start_merge_conflict_reports_the_editor_state_and_continue_finishes_it() {
        let temp = conflict_branches_repo();
        let repo = repo(&temp);
        assert_eq!(repo.operation().expect("state"), None);
        let outcome = repo
            .start_operation(StartOperation::Merge, "feature")
            .expect("merge start");
        assert!(!outcome.completed());
        assert_eq!(outcome.head, None);
        assert_eq!(outcome.in_progress, Some(ConflictOperation::Merge));
        assert!(outcome.conflicts >= 1);
        assert!(!outcome.summary.is_empty());
        assert_eq!(
            repo.operation().expect("state"),
            Some(ConflictOperation::Merge)
        );
        let listing = repo.conflicts().expect("listing");
        assert_eq!(listing.operation, Some(ConflictOperation::Merge));
        assert!(!listing.files.is_empty());
        // Resolve through the conflict editor's whole-side action and finish the merge.
        repo.resolve_conflict_action(&path("README.md"), ConflictAction::KeepOurs)
            .expect("keep ours");
        let continued = repo.continue_conflict().expect("continue");
        assert_eq!(continued.operation, ConflictOperation::Merge);
        assert_eq!(continued.next, None);
        assert_eq!(continued.remaining, 0);
        assert_eq!(repo.operation().expect("state"), None);
    }

    #[test]
    fn start_cherry_pick_conflict_is_detected_and_abortable() {
        let temp = conflict_branches_repo();
        let repo = repo(&temp);
        let outcome = repo
            .start_operation(StartOperation::CherryPick, "feature")
            .expect("cherry-pick start");
        assert!(!outcome.completed());
        assert_eq!(outcome.in_progress, Some(ConflictOperation::CherryPick));
        assert!(outcome.conflicts >= 1);
        assert_eq!(
            repo.operation().expect("state"),
            Some(ConflictOperation::CherryPick)
        );
        assert_eq!(
            repo.abort_conflict(ConflictOperation::CherryPick)
                .expect("abort"),
            ConflictOperation::CherryPick
        );
        assert_eq!(repo.operation().expect("state"), None);
    }

    #[test]
    fn start_rebase_completes_when_the_branches_do_not_conflict() {
        let temp = init_repo();
        let root = temp.path();
        git(root, &["checkout", "-q", "-b", "feature"]);
        std::fs::write(root.join("src/lib.rs"), "pub fn a() {}\npub fn b() {}\n").expect("b");
        git(root, &["commit", "-qam", "feature adds b"]);
        git(root, &["checkout", "-q", "main"]);
        std::fs::write(root.join("README.md"), "line 1\nline 2\nline 3\nline 4\n").expect("line");
        git(root, &["commit", "-qam", "main moves"]);
        git(root, &["checkout", "-q", "feature"]);
        let repo = repo(&temp);
        let outcome = repo
            .start_operation(StartOperation::Rebase, "main")
            .expect("rebase");
        assert!(outcome.completed());
        assert_eq!(outcome.in_progress, None);
        let head = outcome.head.expect("head");
        assert_eq!(head, git_text(root, &["rev-parse", "HEAD"]));
        assert_eq!(
            git_text(root, &["rev-parse", "--abbrev-ref", "HEAD"]),
            "feature"
        );
        assert!(git_text(root, &["log", "-1", "--format=%s"]).contains("feature"));
    }

    #[test]
    fn start_rebase_conflict_is_detected_and_abortable() {
        let temp = conflict_branches_repo();
        let root = temp.path();
        git(root, &["checkout", "-q", "feature"]);
        let repo = repo(&temp);
        let outcome = repo
            .start_operation(StartOperation::Rebase, "main")
            .expect("rebase start");
        assert!(!outcome.completed());
        assert_eq!(outcome.in_progress, Some(ConflictOperation::Rebase));
        assert!(outcome.conflicts >= 1);
        assert_eq!(
            repo.operation().expect("state"),
            Some(ConflictOperation::Rebase)
        );
        assert_eq!(
            repo.abort_conflict(ConflictOperation::Rebase)
                .expect("abort"),
            ConflictOperation::Rebase
        );
        assert_eq!(repo.operation().expect("state"), None);
        assert_eq!(
            git_text(root, &["rev-parse", "--abbrev-ref", "HEAD"]),
            "feature"
        );
    }

    #[test]
    fn a_second_start_is_refused_while_an_operation_is_in_progress() {
        let temp = conflict_branches_repo();
        let repo = repo(&temp);
        let first = repo
            .start_operation(StartOperation::Merge, "feature")
            .expect("first");
        assert!(!first.completed());
        let second = repo
            .start_operation(StartOperation::CherryPick, "HEAD")
            .expect_err("second start must be refused");
        assert_eq!(second.kind(), GitErrorKind::InvalidRequest);
        let revert = repo.revert("HEAD").expect_err("revert must be refused");
        assert_eq!(revert.kind(), GitErrorKind::InvalidRequest);
    }

    #[test]
    fn revert_creates_a_revert_commit_and_reports_the_new_head() {
        let temp = init_repo();
        let root = temp.path();
        std::fs::write(root.join("README.md"), "line 1\nline 2\nCHANGED\n").expect("changed");
        git(root, &["commit", "-qam", "changes the last line"]);
        let repo = repo(&temp);
        let before = git_text(root, &["rev-parse", "HEAD"]);
        let outcome = repo.revert("HEAD").expect("revert");
        assert!(outcome.completed());
        assert_eq!(outcome.in_progress, None);
        assert_eq!(outcome.conflicts, 0);
        let head = outcome.head.expect("head");
        assert_eq!(head, git_text(root, &["rev-parse", "HEAD"]));
        assert_ne!(head, before);
        let subject = git_text(root, &["log", "-1", "--format=%s"]);
        assert!(subject.starts_with("Revert "), "{subject}");
        assert!(subject.contains("changes the last line"), "{subject}");
        assert!(
            std::fs::read_to_string(root.join("README.md"))
                .expect("content")
                .contains("line 3")
        );
    }

    #[test]
    fn a_revert_conflict_is_an_in_progress_operation_that_aborts_or_continues() {
        // Abort: the conflict is typed as a revert, and the abort restores the pre-revert state.
        {
            let temp = revert_conflict_repo();
            let root = temp.path();
            let repo = repo(&temp);
            let before = git_text(root, &["rev-parse", "HEAD"]);
            let outcome = repo.revert("HEAD~1").expect("revert start");
            assert!(!outcome.completed());
            assert_eq!(outcome.head, None);
            assert_eq!(outcome.in_progress, Some(ConflictOperation::Revert));
            assert!(outcome.conflicts >= 1);
            assert_eq!(
                repo.operation().expect("state"),
                Some(ConflictOperation::Revert)
            );
            let listing = repo.conflicts().expect("listing");
            assert_eq!(listing.operation, Some(ConflictOperation::Revert));
            assert_eq!(
                repo.abort_conflict(ConflictOperation::Merge)
                    .expect_err("wrong operation")
                    .kind(),
                GitErrorKind::OperationMismatch
            );
            assert_eq!(
                repo.abort_conflict(ConflictOperation::Revert)
                    .expect("abort"),
                ConflictOperation::Revert
            );
            assert_eq!(repo.operation().expect("state"), None);
            assert_eq!(git_text(root, &["rev-parse", "HEAD"]), before);
        }

        // Continue: keeping their side stages the reverted state, and `git revert --continue`
        // lands a new commit.
        {
            let temp = revert_conflict_repo();
            let root = temp.path();
            let repo = repo(&temp);
            let before = git_text(root, &["rev-parse", "HEAD"]);
            let outcome = repo.revert("HEAD~1").expect("revert start");
            assert_eq!(outcome.in_progress, Some(ConflictOperation::Revert));
            repo.resolve_conflict_action(&path("README.md"), ConflictAction::KeepTheirs)
                .expect("keep theirs");
            let continued = repo.continue_conflict().expect("revert continue");
            assert_eq!(continued.operation, ConflictOperation::Revert);
            assert_eq!(continued.next, None);
            assert_eq!(repo.operation().expect("state"), None);
            assert_ne!(git_text(root, &["rev-parse", "HEAD"]), before);
            assert!(git_text(root, &["log", "-1", "--format=%s"]).starts_with("Revert "));
        }
    }

    #[test]
    fn start_and_revert_validate_their_revision_and_argv() {
        let temp = init_repo();
        let repo = repo(&temp);
        for bad in ["", "-x", "--all", "HEAD..feature", "a b"] {
            let error = repo
                .start_operation(StartOperation::Merge, bad)
                .expect_err("bad target");
            assert_eq!(error.kind(), GitErrorKind::InvalidRevision, "{bad:?}");
            let revert = repo.revert(bad).expect_err("bad commit");
            assert_eq!(revert.kind(), GitErrorKind::InvalidRevision, "{bad:?}");
        }
        let missing = repo
            .start_operation(StartOperation::Merge, "no-such-branch")
            .expect_err("missing target");
        assert_eq!(missing.kind(), GitErrorKind::InvalidRevision);
        let missing = repo.revert("deadbeef").expect_err("missing commit");
        assert_eq!(missing.kind(), GitErrorKind::InvalidRevision);

        // The wire words parse exactly (a revert never parses as a start).
        assert_eq!(StartOperation::parse("revert"), None);
        assert_eq!(StartOperation::parse("merge"), Some(StartOperation::Merge));
        assert_eq!(
            StartOperation::parse("cherry_pick"),
            Some(StartOperation::CherryPick)
        );
        assert_eq!(
            ConflictOperation::parse("revert"),
            Some(ConflictOperation::Revert)
        );
        assert_eq!(ConflictOperation::Revert.as_str(), "revert");
        assert_eq!(
            ConflictOperation::Revert.abort_argv(),
            ["revert", "--abort"]
        );
        assert_eq!(
            ConflictOperation::Revert.continue_argv(),
            ["-c", "core.editor=true", "revert", "--continue"]
        );

        // The start argv is argv-only: the editor is disabled and the target is one argument.
        let argv = StartOperation::Merge.start_argv("feature");
        assert_eq!(argv[0], "-c");
        assert_eq!(argv[1], "core.editor=true");
        assert!(argv.contains(&"merge".to_string()));
        assert_eq!(argv.last().map(String::as_str), Some("feature"));
        assert_eq!(
            StartOperation::Merge.conflict_operation(),
            ConflictOperation::Merge
        );
        assert_eq!(
            StartOperation::Rebase.conflict_operation(),
            ConflictOperation::Rebase
        );
        assert_eq!(
            StartOperation::CherryPick.conflict_operation(),
            ConflictOperation::CherryPick
        );
    }
}
