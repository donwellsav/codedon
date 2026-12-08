//! `/v1/git` — the SCM panel's ten routes (schema revision 15, phase B8.1).
//!
//! | route | purpose |
//! | --- | --- |
//! | `GET /v1/git/status` | branch/upstream/ahead-behind, the two-sided change rows and the stale guards |
//! | `GET /v1/git/diff` | one file's unified patch on one side, parsed into hunks |
//! | `GET /v1/git/hunks` | both diff sides as bounded, hunk-id-keyed rows (the review surface) |
//! | `POST /v1/git/hunks` | stage / unstage / discard exactly one hunk |
//! | `POST /v1/git/stage` | `git add -- <paths>` |
//! | `POST /v1/git/unstage` | `git restore --staged -- <paths>` |
//! | `POST /v1/git/commit` | commit the index (or stage `paths` first) |
//! | `POST /v1/git/checkout` | switch to or create one local branch |
//! | `GET /v1/git/log` | the last N commits |
//! | `GET /v1/git/branches` | the local branches with their upstream drift |
//!
//! # Stale guards
//!
//! Every read that can be followed by a mutation reports a digest, and the mutation accepts it:
//!
//! | read | digest | mutation |
//! | --- | --- | --- |
//! | `GET status` | `state_sha256` (raw porcelain bytes) | `POST checkout` |
//! | `GET status` | `staged_sha256` (staged patch) | `POST commit` |
//! | `GET diff` / `GET hunks` | `base_sha256` (that file's patch, that side) | `POST hunks`, `POST stage`/`unstage` path targets |
//!
//! A mismatch is a typed refusal (`git_stale`) with `expected`/`current`, never a partly applied
//! operation. The hunk id is itself content-derived, so a stale id is also refused.
//!
//! # Attribution (the review surface)
//!
//! `GET /v1/git/hunks` attaches the agent-attribution fields the reference product attached:
//! `agent_session`, `agent_session_confidence`, `agent_session_source` and `agent_session_at`, plus
//! the `attribution` summary. The source is a **heuristic** (a write the engine performed during a
//! session's turn, or a reported write-tool location) — it is labelled as such and is never proof.
//!
//! The argv-only execution, confinement, secret refusal and caps live in `codedon-core`'s git
//! module; this crate only fixes the wire shapes.

use serde::{Deserialize, Serialize};

use crate::error::ErrorCode;
use crate::jobs::JobView;
use codedon_model::{FileDigest, RootRelativePath, Timestamp, WorkspaceId};

// ── status ──────────────────────────────────────────────────────────────────────────────────

/// `GET /v1/git/status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitStatusQuery {
    /// The workspace whose repository is read.
    pub workspace: WorkspaceId,
}

/// The normalised status of one changed file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitFileStatusView {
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
    /// Unmerged (a merge conflict).
    Unmerged,
    /// Untracked.
    Untracked,
    /// Ignored.
    Ignored,
    /// A letter this build does not know.
    Unknown,
}

/// One status row. A file changed on both sides appears twice, once per side.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitStatusFileView {
    /// The current path.
    pub path: RootRelativePath,
    /// The old path for a rename/copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_path: Option<RootRelativePath>,
    /// The change kind.
    pub status: GitFileStatusView,
    /// True for the index side, false for the work tree.
    pub staged: bool,
}

/// The counts the panel header shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitStatusSummaryView {
    /// Changed tracked files (staged or unstaged; untracked/ignored excluded).
    pub changed: u32,
    /// Rows on the index side.
    pub staged: u32,
    /// Untracked files.
    pub untracked: u32,
}

/// `GET /v1/git/status` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitStatusResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The checked-out branch; `None` on a detached HEAD (a supported state).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The configured upstream ref.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    /// Commits ahead of the upstream.
    pub ahead: u32,
    /// Commits behind the upstream.
    pub behind: u32,
    /// True when there is nothing to commit (ignored rows do not count).
    pub clean: bool,
    /// The change rows, in git's order.
    pub files: Vec<GitStatusFileView>,
    /// The counts.
    pub summary: GitStatusSummaryView,
    /// SHA-256 of the raw porcelain bytes; the stale guard for a checkout.
    pub state_sha256: FileDigest,
    /// SHA-256 of the staged patch; the stale guard for a commit (`None` when nothing is staged).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staged_sha256: Option<FileDigest>,
}

// ── diff and hunks ─────────────────────────────────────────────────────────────────────────

/// `GET /v1/git/diff`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitDiffQuery {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The repository-relative file.
    pub path: RootRelativePath,
    /// True for the index side.
    #[serde(default)]
    pub staged: bool,
    /// Unified context (default 3, capped at 20).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<u32>,
}

/// The role of one hunk line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitHunkLineKindView {
    /// Unchanged context.
    Context,
    /// Added in the new side.
    Added,
    /// Removed from the old side.
    Removed,
}

/// One hunk line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitHunkLineView {
    /// The line role.
    pub kind: GitHunkLineKindView,
    /// The line text without its terminator.
    pub text: String,
    /// True when git reported `\ No newline at end of file` after this line.
    #[serde(default)]
    pub no_newline: bool,
}

/// One parsed hunk with the reference engine's stable id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitHunkView {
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
    pub lines: Vec<GitHunkLineView>,
}

/// `GET /v1/git/diff` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitDiffResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The path.
    pub path: RootRelativePath,
    /// True for the index side.
    pub staged: bool,
    /// The unified patch (capped at 512 KiB).
    pub patch: String,
    /// True when the patch is binary (it has no hunks).
    pub binary: bool,
    /// True when the patch was cut at the cap.
    pub truncated: bool,
    /// The returned patch byte count.
    pub bytes: u64,
    /// SHA-256 of the returned patch; the stale guard for a hunk decision on this side.
    pub base_sha256: FileDigest,
    /// The parsed hunks.
    pub hunks: Vec<GitHunkView>,
}

/// `GET /v1/git/compare` — a bounded diff between two revisions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitCommitCompareQuery {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The base revision (commit, branch or tag).
    pub from: String,
    /// The target revision.
    pub to: String,
}

/// One file in a commit comparison.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitCommitCompareFileView {
    /// The current path.
    pub path: RootRelativePath,
    /// The old path for a rename/copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_path: Option<RootRelativePath>,
    /// The change kind.
    pub status: GitFileStatusView,
}

/// `GET /v1/git/compare` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitCommitCompareResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The requested base revision.
    pub from: String,
    /// The requested target revision.
    pub to: String,
    /// The changed files, path-sorted by git.
    pub files: Vec<GitCommitCompareFileView>,
    /// True when the file cap cut the list.
    pub files_truncated: bool,
    /// The combined unified patch (capped at 512 KiB).
    pub patch: String,
    /// True when the patch was cut at the cap.
    pub truncated: bool,
    /// The returned patch byte count.
    pub bytes: u64,
}

/// `GET /v1/git/hunks` — both sides of every change, bounded and hunk-id-keyed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitHunksQuery {
    /// The workspace.
    pub workspace: WorkspaceId,
}

/// The attribution confidence. A heuristic, never proof.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitAttributionConfidenceView {
    /// The engine performed the write during the session (`fs/write_text_file`).
    Confirmed,
    /// A reported write-tool location or a content change during the session's turn.
    Likely,
}

/// One changed file on one side, with its hunks and attribution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitHunkFileView {
    /// The current path.
    pub path: RootRelativePath,
    /// The old path for a rename/copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_path: Option<RootRelativePath>,
    /// The change kind.
    pub status: GitFileStatusView,
    /// True for the index side.
    pub staged: bool,
    /// Added line count.
    pub added: u32,
    /// Removed line count.
    pub removed: u32,
    /// True when the patch is binary (no hunks, no actions).
    pub binary: bool,
    /// True when the patch was cut at the 512 KiB cap (no hunk actions).
    pub truncated: bool,
    /// SHA-256 of the returned patch; the stale guard for a hunk decision on this side.
    pub base_sha256: FileDigest,
    /// The parsed hunks.
    pub hunks: Vec<GitHunkView>,
    /// The attributed agent session, when the heuristic links one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_session: Option<String>,
    /// The heuristic's confidence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_session_confidence: Option<GitAttributionConfidenceView>,
    /// What the heuristic is based on (`fs_write`, `tool_call`, `turn_activity`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_session_source: Option<String>,
    /// When the heuristic observed the change (RFC 3339).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_session_at: Option<String>,
}

/// The bounded hunk listing's caps, echoed so the client can say what it did not receive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitHunksLimitsView {
    /// The file cap.
    pub files: u64,
    /// The hunk cap.
    pub hunks: u64,
    /// The per-file patch cap in bytes.
    pub patch_bytes: u64,
}

/// The attribution summary the hunk listing publishes (the reference product's fixed note).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitAttributionView {
    /// Always `heuristic` in this build.
    pub source: String,
    /// Files that were linked to a session.
    pub rows: u64,
    /// The fixed explanatory note.
    pub note: String,
}

/// `GET /v1/git/hunks` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitHunksResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The checked-out branch; `None` on a detached HEAD.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The kept files (staged and unstaged, sorted by path then side).
    pub files: Vec<GitHunkFileView>,
    /// The number of hunks in the kept rows.
    pub total_hunks: u64,
    /// The number of rows before the file cap.
    pub files_total: u64,
    /// True when the file cap cut the listing.
    pub files_truncated: bool,
    /// True when the hunk cap cut the listing.
    pub hunks_truncated: bool,
    /// The caps.
    pub limits: GitHunksLimitsView,
    /// The attribution summary.
    pub attribution: GitAttributionView,
    /// When the listing was made.
    pub generated_at: Timestamp,
}

// ── hunk decisions ─────────────────────────────────────────────────────────────────────────

/// The three hunk decisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitHunkDecisionView {
    /// Stage the hunk into the index.
    Stage,
    /// Unstage the hunk back to the work tree.
    Unstage,
    /// Revert the hunk in the work tree (destructive; the UI confirms first).
    Discard,
}

/// Which side a hunk decision changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitDecisionTargetView {
    /// The index.
    Index,
    /// The work tree.
    Worktree,
}

/// `POST /v1/git/hunks` — stage, unstage or discard exactly one hunk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitHunkDecisionRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The file the hunk belongs to.
    pub path: RootRelativePath,
    /// The listing's hunk id.
    pub hunk_id: String,
    /// The decision.
    pub decision: GitHunkDecisionView,
    /// The listing's `base_sha256` for that file/side; a mismatch refuses the decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_sha256: Option<FileDigest>,
}

/// `POST /v1/git/hunks` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitHunkDecisionResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The path.
    pub path: RootRelativePath,
    /// The hunk id.
    pub hunk_id: String,
    /// The decision that ran.
    pub decision: GitHunkDecisionView,
    /// True when `git apply` ran.
    pub applied: bool,
    /// True when staging an already-staged hunk was an idempotent no-op.
    pub already_staged: bool,
    /// True when the hunk's side is the index side.
    pub staged: bool,
    /// Which side changed.
    pub target: GitDecisionTargetView,
    /// The hunk as it was listed.
    pub hunk: GitHunkView,
}

// ── whole-path mutations ──────────────────────────────────────────────────────────────────

/// One path plus the optional stale guard for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitPathTarget {
    /// The repository-relative path.
    pub path: RootRelativePath,
    /// The listing's `base_sha256` for the side being mutated (work tree for stage, index for
    /// unstage); `None` skips the check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_sha256: Option<FileDigest>,
}

/// `POST /v1/git/stage`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitStageRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The paths to stage (1–1,000; duplicates collapse).
    pub paths: Vec<GitPathTarget>,
}

/// `POST /v1/git/stage` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitStageResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The staged paths, in request order.
    pub staged: Vec<RootRelativePath>,
}

/// `POST /v1/git/unstage`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitUnstageRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The paths to unstage (1–1,000; duplicates collapse).
    pub paths: Vec<GitPathTarget>,
}

/// `POST /v1/git/unstage` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitUnstageResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The unstaged paths, in request order.
    pub unstaged: Vec<RootRelativePath>,
}

/// `POST /v1/git/commit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitCommitRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The commit message (non-empty, at most 20,000 characters; the first line is the summary).
    pub message: String,
    /// Amend the previous commit instead of adding one.
    #[serde(default)]
    pub amend: bool,
    /// Paths to stage first (empty = commit the index as it is).
    #[serde(default)]
    pub paths: Vec<GitPathTarget>,
    /// The status response's `staged_sha256`; a mismatch refuses the commit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_sha256: Option<FileDigest>,
}

/// `POST /v1/git/commit` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitCommitResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The new HEAD object id.
    pub commit: String,
    /// The first line of the message.
    pub summary: String,
    /// The files the commit changed.
    pub files_changed: u32,
    /// True when this amended the previous commit.
    pub amended: bool,
}

/// `POST /v1/git/checkout`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitCheckoutRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The local branch to switch to, or to create when `create` is true.
    pub branch: String,
    /// Create the branch (`git checkout -b`).
    #[serde(default)]
    pub create: bool,
    /// The status response's `state_sha256`; a mismatch refuses the checkout before git runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_sha256: Option<FileDigest>,
}

/// `POST /v1/git/checkout` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitCheckoutResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The branch after the checkout (`None` on a detached HEAD).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// True when the checkout created the branch.
    pub created: bool,
}

// ── log and branches ──────────────────────────────────────────────────────────────────────

/// `GET /v1/git/log`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitLogQuery {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The page size (default 20, capped at 200).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// One commit row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitCommitView {
    /// The full object id.
    pub sha: String,
    /// The abbreviated object id.
    pub short: String,
    /// The author name.
    pub author: String,
    /// The author date (RFC 3339).
    pub date: String,
    /// The subject line.
    pub subject: String,
}

/// `GET /v1/git/log` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitLogResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The commits, newest first (empty in a repository with no commits yet).
    pub commits: Vec<GitCommitView>,
}

/// `GET /v1/git/branches`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitBranchesQuery {
    /// The workspace.
    pub workspace: WorkspaceId,
}

/// One local branch row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitBranchView {
    /// The branch name.
    pub name: String,
    /// The configured upstream ref (`origin/main`), when one is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    /// Commits ahead of the upstream.
    pub ahead: u32,
    /// Commits behind the upstream.
    pub behind: u32,
    /// True for the checked-out branch.
    pub current: bool,
}

/// One remote-tracking branch row (`origin/main`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitRemoteBranchView {
    /// The short remote-tracking ref name (`origin/main`).
    pub name: String,
    /// The remote it belongs to.
    pub remote: String,
    /// The branch name on the remote.
    pub branch: String,
    /// Commits the local branch of the same name is ahead of this ref (0 when there is no local
    /// counterpart tracking it).
    pub ahead: u32,
    /// Commits the local branch of the same name is behind this ref.
    pub behind: u32,
}

/// `GET /v1/git/branches` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitBranchesResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The checked-out branch (`None` on a detached HEAD).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
    /// The local branches, name-sorted.
    pub locals: Vec<GitBranchView>,
    /// The remote-tracking branches, name-sorted and bounded.
    #[serde(default)]
    pub remotes: Vec<GitRemoteBranchView>,
}

// ── branch management (gap phase remote jobs & branches) ───────────────────────────────────

/// `POST /v1/git/branches` — create one local branch without checking it out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitBranchCreateRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The new branch name.
    pub name: String,
    /// The commit/branch to start from (default: HEAD).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_point: Option<String>,
}

/// `POST /v1/git/branches` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitBranchCreateResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The created branch.
    pub branch: String,
    /// The checked-out branch (unchanged by a create).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
}

/// `POST /v1/git/branches/rename`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitBranchRenameRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The existing branch name.
    pub from: String,
    /// The new branch name.
    pub to: String,
}

/// `POST /v1/git/branches/rename` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitBranchRenameResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The previous name.
    pub from: String,
    /// The new name.
    pub to: String,
    /// The checked-out branch after the rename (git moves HEAD with a renamed current branch).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
}

/// `POST /v1/git/branches/delete`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitBranchDeleteRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The branch name to delete.
    pub name: String,
    /// True to delete the local `remote/name` tracking ref instead of a local branch.
    #[serde(default)]
    pub remote_tracking: bool,
}

/// `POST /v1/git/branches/delete` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitBranchDeleteResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The deleted branch (the short remote-tracking ref when `remote_tracking`).
    pub name: String,
    /// True when a remote-tracking ref was deleted.
    pub remote_tracking: bool,
}

/// `POST /v1/git/branches/upstream` — set (`Some`) or unset (`None`) one branch's upstream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitBranchUpstreamRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The branch (default: the checked-out branch).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The remote-tracking upstream (`origin/main`), or absent to unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
}

/// `POST /v1/git/branches/upstream` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitBranchUpstreamResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The branch whose upstream changed.
    pub branch: String,
    /// The new upstream ref, absent after an unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    /// The checked-out branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
}

// ── line decisions (the SCM gap phase) ──────────────────────────────────────────────────────

/// One hunk's selected line indices (0-based into `GitHunkView.lines`).
///
/// Indices are positions in the hunk the listing returned; the content-derived hunk id makes a
/// stale selection a typed conflict, never a silently applied wrong line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitLineSelectionView {
    /// The listing's hunk id.
    pub hunk_id: String,
    /// The selected changed-line indices (added/removed only; context is refused).
    pub lines: Vec<u32>,
}

/// `POST /v1/git/lines` request: stage, unstage or discard the selected lines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitLineDecisionRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The file.
    pub path: RootRelativePath,
    /// The diff side the selection came from (`false` = work tree, `true` = index).
    pub staged: bool,
    /// The listing's patch digest for that side (the stale guard); a mismatch writes nothing.
    pub base_sha256: FileDigest,
    /// `stage` (work tree → index), `unstage` (index → HEAD) or `discard` (work tree → index).
    pub decision: GitHunkDecisionView,
    /// The selected lines, one entry per hunk (a hunk may appear once).
    pub selection: Vec<GitLineSelectionView>,
}

/// `POST /v1/git/lines` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitLineDecisionResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The file.
    pub path: RootRelativePath,
    /// The decision that ran.
    pub decision: GitHunkDecisionView,
    /// True when `git apply` ran (false only for an empty transform, which cannot happen for a
    /// validated selection).
    pub applied: bool,
    /// Which side changed.
    pub target: GitDecisionTargetView,
    /// True when the listing's side was the index.
    pub staged: bool,
    /// The number of changed lines the patch applied.
    pub lines: u64,
}

/// How a file's bytes are encoded, as the inspector's Info tab reports them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitFileEncodingView {
    /// UTF-8 (including pure ASCII).
    Utf8,
    /// UTF-16 little endian (byte-order mark found).
    Utf16le,
    /// UTF-16 big endian (byte-order mark found).
    Utf16be,
    /// Binary content (a NUL byte or git's own binary verdict).
    Binary,
    /// Bytes that are neither valid UTF-8 nor a recognised BOM.
    Unknown,
    /// The file does not exist in the work tree.
    Absent,
}

/// One diff side's contribution to the Info tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitSideInfoView {
    /// True when the file changed on this side.
    pub changed: bool,
    /// The change kind on this side (ignored/unknown when the side is clean).
    pub status: GitFileStatusView,
    /// Added lines on this side.
    pub added: u32,
    /// Removed lines on this side.
    pub removed: u32,
}

/// `GET /v1/git/info` query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitInfoQuery {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The changed file.
    pub path: RootRelativePath,
}

/// `GET /v1/git/info` response: the SCM inspector's Info tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitFileInfoResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The file.
    pub path: RootRelativePath,
    /// The combined change kind (the work-tree side wins when both changed).
    pub status: GitFileStatusView,
    /// The index language id (`rust`, `typescript`, …); absent when the extension is unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// The work-tree size in bytes (0 when the file is deleted).
    pub size: u64,
    /// True when either side makes this a binary patch.
    pub binary: bool,
    /// The sniffed encoding.
    pub encoding: GitFileEncodingView,
    /// The index side.
    pub staged: GitSideInfoView,
    /// The work-tree side.
    pub unstaged: GitSideInfoView,
}

// ── outline (the SCM inspector's second tab) ────────────────────────────────────────────────

/// `GET /v1/git/outline` query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitOutlineQuery {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The file to outline.
    pub path: RootRelativePath,
}

/// One tree-sitter document symbol.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitOutlineSymbolView {
    /// The identifier.
    pub name: String,
    /// The symbol kind (`function`, `struct`, `heading`, …).
    pub kind: String,
    /// The containing definition, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    /// One-based line.
    pub line: u32,
    /// Nesting level (0 for a top-level definition).
    pub level: u32,
}

/// `GET /v1/git/outline` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitOutlineResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The file.
    pub path: RootRelativePath,
    /// The symbols, in document order.
    pub symbols: Vec<GitOutlineSymbolView>,
    /// Where they came from: always `tree_sitter` for this route (the UI tries the language
    /// server's `documentSymbol` first and falls back here).
    pub source: String,
    /// True when the symbol cap cut the list.
    pub truncated: bool,
}

// ── history, blame and the remote verbs (gap phase, schema revision 29) ──────────────────────

/// `GET /v1/git/blame` query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitBlameQuery {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The file to blame.
    pub path: RootRelativePath,
    /// The revision to blame (default: HEAD through the work tree).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rev: Option<String>,
}

/// One blamed line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitBlameLineView {
    /// The one-based line number.
    pub line: u32,
    /// The full object id (`000…0` for an uncommitted line).
    pub commit: String,
    /// The abbreviated object id.
    pub short: String,
    /// The author name.
    pub author: String,
    /// The author time, RFC 3339 UTC.
    pub author_time: String,
    /// The commit subject.
    pub summary: String,
    /// True for a boundary commit (git's own marking).
    pub boundary: bool,
}

/// `GET /v1/git/blame` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitBlameResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The blamed file.
    pub path: RootRelativePath,
    /// The revision blamed (absent for the work tree through HEAD).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rev: Option<String>,
    /// The rows, in file order.
    pub lines: Vec<GitBlameLineView>,
    /// The file's total line count.
    pub total_lines: u64,
    /// True when the row cap cut the listing.
    pub truncated: bool,
    /// True when the content looked binary.
    pub binary: bool,
}

/// `GET /v1/git/history` query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitHistoryQuery {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The branch/revision to walk (default: HEAD).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The path to filter the history to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<RootRelativePath>,
    /// The page size (default 50, max 500).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// Only commits at/after this date expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    /// Only commits at/before this date expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
}

/// One row of a history page, with its computed graph lane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitHistoryCommitView {
    /// The full object id.
    pub sha: String,
    /// The abbreviated object id.
    pub short: String,
    /// The parent object ids (the first is the first parent).
    pub parents: Vec<String>,
    /// The decorations (`HEAD -> main`, `origin/main`, `tag: v1`, …).
    pub refs: Vec<String>,
    /// The author name.
    pub author: String,
    /// The author email.
    pub author_email: String,
    /// The author time, RFC 3339 UTC.
    pub author_time: String,
    /// The subject line.
    pub subject: String,
    /// The graph lane (0 is the left-most lane).
    pub lane: u32,
}

/// One parent edge between page rows; `to` is absent when the parent is off the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitHistoryEdgeView {
    /// The child row index.
    pub from: u32,
    /// The parent row index, when it is on this page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<u32>,
}

/// `GET /v1/git/history` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitHistoryResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The checked-out branch (`None` on a detached HEAD).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The path filter, when one was asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<RootRelativePath>,
    /// The rows, newest first.
    pub commits: Vec<GitHistoryCommitView>,
    /// The parent edges between rows.
    pub edges: Vec<GitHistoryEdgeView>,
    /// The lane count the rows use.
    pub lanes: u32,
    /// True when another commit exists beyond the page.
    pub truncated: bool,
}

/// `GET /v1/git/commit` query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitCommitQuery {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The commit selector.
    pub sha: String,
}

/// One file changed by a commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitCommitFileView {
    /// The path after the commit.
    pub path: RootRelativePath,
    /// The path before the commit (rename/copy).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_path: Option<RootRelativePath>,
    /// The change kind.
    pub status: GitFileStatusView,
    /// Added lines (absent for a binary patch).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<u32>,
    /// Removed lines (absent for a binary patch).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed: Option<u32>,
    /// True for a binary patch.
    pub binary: bool,
}

/// `GET /v1/git/commit` response: one commit's identity, body and changed files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitCommitDetailResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The full object id.
    pub sha: String,
    /// The abbreviated object id.
    pub short: String,
    /// The parent object ids.
    pub parents: Vec<String>,
    /// The decorations.
    pub refs: Vec<String>,
    /// The author name.
    pub author: String,
    /// The author email.
    pub author_email: String,
    /// The author time, RFC 3339 UTC.
    pub author_time: String,
    /// The subject line.
    pub subject: String,
    /// The message body after the subject (empty when there is none).
    pub body: String,
    /// The changed files.
    pub files: Vec<GitCommitFileView>,
    /// True when the file cap cut the list.
    pub files_truncated: bool,
    /// Files the wire path type cannot represent (a commit made on another platform can name a
    /// path this host refuses); they are counted, never silently dropped.
    pub files_skipped: u32,
}

/// `GET /v1/git/show` query: one file at one commit (read-only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitShowQuery {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The commit selector.
    pub sha: String,
    /// The file at that commit.
    pub path: RootRelativePath,
}

/// `GET /v1/git/show` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitShowResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The commit.
    pub sha: String,
    /// The file at that commit.
    pub path: RootRelativePath,
    /// The UTF-8 text (empty for a binary blob).
    pub text: String,
    /// True when the byte cap cut the text.
    pub truncated: bool,
    /// True when the blob is binary/non-UTF-8.
    pub binary: bool,
}

/// `GET /v1/git/remotes` query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitRemotesQuery {
    /// The workspace.
    pub workspace: WorkspaceId,
}

/// One configured remote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitRemoteView {
    /// The remote name.
    pub name: String,
    /// The display URL (scheme/host/path only; never userinfo).
    pub url: String,
    /// The upstream ref of the current branch on this remote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    /// Commits ahead of the upstream.
    pub ahead: u32,
    /// Commits behind the upstream.
    pub behind: u32,
    /// The remote-tracking refs this remote publishes (bounded).
    pub tracking: Vec<String>,
}

/// `GET /v1/git/remotes` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitRemotesResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The checked-out branch (`None` on a detached HEAD).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
    /// The configured remotes.
    pub remotes: Vec<GitRemoteView>,
}

/// The three network verbs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitRemoteOperationView {
    /// Fetch the remote's refs.
    Fetch,
    /// Fetch, then fast-forward the current branch.
    Pull,
    /// Push the current branch (never forced).
    Push,
}

impl GitRemoteOperationView {
    /// The wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fetch => "fetch",
            Self::Pull => "pull",
            Self::Push => "push",
        }
    }
}

/// `POST /v1/git/fetch|pull|push` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitRemoteRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The remote name (default: the current branch's upstream remote, or the only remote).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    /// The branch (default: the checked-out branch; a pull/push of any other branch is refused).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

/// One bounded progress/result line of a network verb.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitRemoteStepView {
    /// The stage the line came from (`fetch`, `merge`, `push`).
    pub stage: String,
    /// The line itself (git's own output, credentials redacted).
    pub line: String,
}

/// `POST /v1/git/fetch|pull|push` response: the durable job that now runs the verb.
///
/// The verb is a B3 job (schema revision 31), so the route answers `202 Accepted` with the
/// submitted `JobView`; its log is the progress stream, `/v1/jobs/{id}/cancel|retry` are the
/// cancellation/retry paths, and a crash mid-verb recovers as `interrupted` rather than vanishing.
/// The resolved preflight (`ahead`/`behind` before the operation) is carried here because it was
/// discovered cheaply before any work started.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitRemoteJobResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The verb.
    pub operation: GitRemoteOperationView,
    /// The resolved remote name.
    pub remote: String,
    /// The branch involved (absent for a fetch).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Commits ahead of the upstream before the operation.
    pub ahead: u32,
    /// Commits behind the upstream before the operation.
    pub behind: u32,
    /// The durable job (`queued` or `running` at the 202).
    pub job: JobView,
}

/// Why a durable remote job failed, as the typed refusal the synchronous verb used to return.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitRemoteRefusalView {
    /// The stable error code (`git_auth_failed`, `git_diverged`, …).
    pub code: ErrorCode,
    /// The human sentence (git's own line, credentials redacted).
    pub message: String,
    /// git's exit code, when the process completed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// The bounded stderr tail (credentials redacted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stderr: Option<String>,
}

/// `GET /v1/git/remote-jobs/{id}` response: the job's durable state and, once it settled, either
/// the outcome or the typed refusal discovered while it ran.
///
/// `settled: false` means the job is still queued/running; `outcome` and `refusal` are then absent
/// and the caller should keep polling the job (its log is `GET /v1/jobs/{id}/log`). An
/// `interrupted` job is settled with neither: the honest answer is "the work is unknown".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitRemoteJobResultResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The verb the job runs (parsed from the stored argv).
    pub operation: GitRemoteOperationView,
    /// The remote name.
    pub remote: String,
    /// The branch involved (absent for a fetch).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The durable row (redacted argv, log meta, limits, phase).
    pub job: JobView,
    /// True once the job reached a terminal phase.
    pub settled: bool,
    /// The successful outcome (absent unless the job succeeded).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<GitRemoteResponse>,
    /// The typed refusal (absent unless the job failed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal: Option<GitRemoteRefusalView>,
}

/// `GET /v1/git/remote-jobs/{id}` and `POST /v1/git/fetch|pull|push` outcome shape: one completed
/// network verb, as the engine observed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitRemoteResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The verb that ran.
    pub operation: GitRemoteOperationView,
    /// The remote name used.
    pub remote: String,
    /// The branch involved (absent for a fetch).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Commits ahead of the upstream before the operation.
    pub ahead: u32,
    /// Commits behind the upstream before the operation.
    pub behind: u32,
    /// True when no ref changed.
    pub up_to_date: bool,
    /// True when a ref moved.
    pub updated: bool,
    /// The bounded progress lines.
    pub steps: Vec<GitRemoteStepView>,
    /// True when more lines were produced than the cap.
    pub steps_truncated: bool,
    /// The wall clock, in milliseconds.
    pub duration_ms: u64,
}

// ── tags (gap phase tags/worktrees/submodules) ─────────────────────────────────────────────

/// `GET /v1/git/tags`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitTagsQuery {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The remote whose published tags should also be listed (`git ls-remote --tags`, network).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
}

/// One local tag row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitTagView {
    /// The tag name (without `refs/tags/`).
    pub name: String,
    /// The object the tag resolves to (the peeled commit for an annotated tag).
    pub target: String,
    /// The abbreviated target object id.
    pub short: String,
    /// The creation date (RFC 3339: tagger date for an annotated tag, target date for a lightweight
    /// one).
    pub date: String,
    /// True when the ref points to an annotated tag object.
    pub annotated: bool,
    /// The annotation's subject line (annotated tags only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
}

/// One tag published by a remote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitRemoteTagView {
    /// The remote name.
    pub remote: String,
    /// The tag name.
    pub name: String,
    /// The object the remote tag points at.
    pub target: String,
    /// True when the remote lists a peeled ref (an annotated tag).
    pub annotated: bool,
}

/// `GET /v1/git/tags` response.
///
/// A remote listing cannot reveal a tag's creation date without fetching the object, so remote rows
/// carry no date; that absence is the honest answer, not a missing field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitTagsResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The local tags, name-sorted.
    pub tags: Vec<GitTagView>,
    /// The remote name the `remote_tags` rows came from, when one was requested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    /// The remote tags (empty unless `remote` names one).
    #[serde(default)]
    pub remote_tags: Vec<GitRemoteTagView>,
    /// True when the remote listing was cut at the row cap.
    #[serde(default)]
    pub remote_truncated: bool,
}

/// `POST /v1/git/tags` — create one lightweight (`message` absent) or annotated tag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitTagCreateRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The new tag name.
    pub name: String,
    /// The commit to tag (default: HEAD).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// The annotation message; its presence creates an annotated tag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// `POST /v1/git/tags` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitTagCreateResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The created tag.
    pub tag: GitTagView,
    /// True when an annotated tag object was created.
    pub annotated: bool,
}

/// `POST /v1/git/tags/delete` — delete one **local** tag (never a remote one).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitTagDeleteRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The local tag name.
    pub name: String,
}

/// `POST /v1/git/tags/delete` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitTagDeleteResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The deleted tag name.
    pub name: String,
}

// ── worktrees (gap phase tags/worktrees/submodules) ────────────────────────────────────────

/// `GET /v1/git/worktrees`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitWorktreesQuery {
    /// The workspace.
    pub workspace: WorkspaceId,
}

/// One registered worktree row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitWorktreeView {
    /// The absolute path git reports.
    pub path: String,
    /// The commit checked out there.
    pub head: String,
    /// The abbreviated commit id.
    pub short: String,
    /// The checked-out branch (absent when detached).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// True when the worktree is in detached-HEAD state.
    pub detached: bool,
    /// True for the bare main worktree.
    pub bare: bool,
    /// True when the worktree is locked.
    pub locked: bool,
    /// The lock reason, when git recorded one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_reason: Option<String>,
    /// True when git would prune this worktree.
    pub prunable: bool,
    /// The prune reason, when git recorded one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prune_reason: Option<String>,
    /// True for the main worktree.
    pub main: bool,
    /// True for the worktree this workspace is open in.
    pub current: bool,
}

/// `GET /v1/git/worktrees` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitWorktreesResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The configured engine worktrees root (absolute). A relative `path` on the add route is
    /// resolved inside it; nothing outside it is accepted.
    pub root: String,
    /// The registered worktrees, git's order (main first).
    pub worktrees: Vec<GitWorktreeView>,
}

/// `POST /v1/git/worktrees` — add one linked worktree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitWorktreeAddRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// An optional path **relative to the engine's worktrees root**; the engine derives a
    /// deterministic directory name when absent. Absolute paths and `..` are refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The branch to check out (required in both modes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// True to create `branch` first (`git worktree add -b`).
    #[serde(default)]
    pub create_branch: bool,
    /// The start point for a created branch (default HEAD).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_point: Option<String>,
}

/// `POST /v1/git/worktrees` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitWorktreeAddResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The new worktree row (from a fresh listing).
    pub worktree: GitWorktreeView,
}

/// `POST /v1/git/worktrees/remove`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitWorktreeRemoveRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The absolute path of the registered worktree.
    pub path: String,
}

/// `POST /v1/git/worktrees/remove` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitWorktreeRemoveResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The removed path.
    pub path: String,
}

/// `POST /v1/git/worktrees/prune`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitWorktreePruneRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
}

/// `POST /v1/git/worktrees/prune` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitWorktreePruneResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// git's own `Removing worktrees/<name>: <reason>` lines (bounded).
    pub pruned: Vec<String>,
}

// ── submodules (gap phase tags/worktrees/submodules) ───────────────────────────────────────

/// `GET /v1/git/submodules`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitSubmodulesQuery {
    /// The workspace.
    pub workspace: WorkspaceId,
}

/// One submodule's state relative to its pin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitSubmoduleStateView {
    /// Not initialized in `.git/config`.
    Uninitialized,
    /// Initialized and at its pin.
    Initialized,
    /// Its HEAD differs from the pin, or its working tree is dirty.
    Modified,
}

/// One declared submodule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitSubmoduleView {
    /// The repository-relative path.
    pub path: String,
    /// The configured URL, when `.gitmodules` declares one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The pinned commit (from the index/HEAD).
    pub pin: String,
    /// The abbreviated pin.
    pub short: String,
    /// The commit currently checked out, when initialized.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// True when the checked-out commit differs from the pin or the work tree is dirty.
    pub dirty: bool,
    /// The state relative to the pin.
    pub state: GitSubmoduleStateView,
    /// The configured branch (`.gitmodules` `branch`), when one is declared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

/// `GET /v1/git/submodules` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitSubmodulesResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// False when the repository has no `.gitmodules`; the mutation routes then answer
    /// `git_submodule_unavailable`.
    pub available: bool,
    /// The declared submodules, path-sorted and bounded.
    pub submodules: Vec<GitSubmoduleView>,
}

/// The submodule action a route runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitSubmoduleActionView {
    /// `git submodule init`.
    Init,
    /// `git submodule update --init --checkout` (never forced; no remote tip is pulled).
    Update,
    /// `git submodule sync`.
    Sync,
}

/// `POST /v1/git/submodules/init|update|sync` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitSubmoduleActionRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// One declared submodule path; absent means every declared submodule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// `POST /v1/git/submodules/init|update|sync` response (schema revision 45): the durable B3 job
/// that now runs the action.
///
/// The route answers `202 Accepted` immediately; progress is git's own output in the job log
/// (`GET /v1/jobs/{id}/log`), the phase is `GET /v1/jobs/{id}`, and cancellation is
/// `POST /v1/jobs/{id}/cancel`. The repository state after any outcome is read from
/// `GET /v1/git/submodules`: a cancelled or failed job reports its real phase and never a fake
/// success, and the listing says what the repository actually contains.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitSubmoduleJobResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The action the submitted argv runs.
    pub action: GitSubmoduleActionView,
    /// The scoped path, when one was named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The submitted job (its argv is the exact `git submodule …` argv, never a shell string).
    pub job: JobView,
}

// ── merge conflicts (gap phase merge-conflict editor, schema revision 33) ───────────────────────
//
// The conflict editor reads the three unmerged stage blobs (`git cat-file -s` / `git cat-file blob`
// with the `:<stage>:<path>` selector), the work-tree copy and the regions parsed from its conflict
// markers; it writes a resolution through the ordinary conditional file write (base digest +
// `confirm`) and then `git add`s the path. Abort/continue are template-driven and only run when the
// operation in progress is the one the request names.

/// The merge/rebase/cherry-pick/`git am` operation an in-progress conflict belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitConflictOperationView {
    /// `git merge` stopped on a conflict.
    Merge,
    /// `git rebase` stopped on a conflict.
    Rebase,
    /// `git cherry-pick` stopped on a conflict.
    CherryPick,
    /// `git revert` stopped on a conflict (`REVERT_HEAD`).
    Revert,
    /// `git am` stopped on a conflict (`rebase-apply/applying`).
    Am,
}

/// The two-letter unmerged status pair, mapped to its meaning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitConflictCodeView {
    /// `UU` — both sides modified the path.
    BothModified,
    /// `AA` — both sides added the path.
    BothAdded,
    /// `DU` — our side deleted it, their side modified it.
    DeletedByUs,
    /// `UD` — their side deleted it, our side modified it.
    DeletedByThem,
    /// `AU` — only our side added it.
    AddedByUs,
    /// `UA` — only their side added it.
    AddedByThem,
    /// `DD` — both sides deleted it.
    BothDeleted,
    /// A code this build does not know (reported, never guessed).
    Unknown,
}

/// The index mode class of a conflicted path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitConflictKindView {
    /// A regular file the editor can resolve.
    Text,
    /// A symbolic-link conflict: resolve it in the terminal.
    Symlink,
    /// A submodule gitlink conflict: resolve it in the terminal.
    Submodule,
    /// A mode this build does not classify.
    Unknown,
}

/// The line-ending style observed in the work-tree conflict copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitConflictEolView {
    /// `\n`.
    Lf,
    /// `\r\n`.
    Crlf,
    /// `\r`.
    Cr,
    /// More than one style.
    Mixed,
}

/// `GET /v1/git/conflicts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitConflictsQuery {
    /// The workspace whose repository is read.
    pub workspace: WorkspaceId,
}

/// One conflicted path in the listing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitConflictFileView {
    /// The repository-relative path.
    pub path: RootRelativePath,
    /// The unmerged status pair, mapped.
    pub code: GitConflictCodeView,
    /// The index mode class.
    pub kind: GitConflictKindView,
    /// True when a work-tree copy exists (a `DD` conflict has none).
    pub worktree_present: bool,
}

/// `GET /v1/git/conflicts` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitConflictsResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The operation in progress, when one was detected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<GitConflictOperationView>,
    /// The conflicted files, in git's path order.
    pub files: Vec<GitConflictFileView>,
    /// True when the list was cut at the engine's cap.
    pub truncated: bool,
}

/// `GET /v1/git/conflict`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitConflictDataQuery {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The conflicted file.
    pub path: RootRelativePath,
}

/// One present stage blob of a conflicted file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitConflictSideView {
    /// The stage number: 1 common ancestor, 2 ours, 3 theirs.
    pub stage: u8,
    /// The index mode as git reports it (`100644`, `120000`, `160000`, …).
    pub mode: String,
    /// The blob's full object id.
    pub oid: String,
    /// The byte length (0 for a submodule gitlink, whose object is a commit).
    pub bytes: u64,
    /// The decoded UTF-8 text. Empty when `readable` is false.
    pub text: String,
    /// True when the blob content was loaded and is UTF-8 text.
    pub readable: bool,
    /// True when the blob content was loaded but is binary (NUL bytes or invalid UTF-8); its text
    /// is never decoded lossily.
    pub binary: bool,
    /// SHA-256 of the raw blob bytes when they were read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<FileDigest>,
    /// A symbolic link's target text, when the side is a symlink and its blob is UTF-8. The link
    /// itself is never dereferenced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

/// The work-tree copy of a conflicted file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitConflictWorktreeView {
    /// The byte length.
    pub bytes: u64,
    /// SHA-256 of the raw bytes: the `base_sha256` the resolve route requires.
    pub sha256: FileDigest,
    /// The decoded UTF-8 text exactly as on disk (a UTF-8 BOM remains as `U+FEFF`). Empty when
    /// `readable` is false.
    pub text: String,
    /// True when the copy was loaded as UTF-8 text.
    pub readable: bool,
    /// True when the copy was loaded but is binary (NUL bytes or invalid UTF-8); its text is never
    /// decoded lossily.
    pub binary: bool,
    /// True when the file starts with a UTF-8 BOM.
    pub bom: bool,
    /// The observed line-ending style.
    pub eol: GitConflictEolView,
    /// True when the file ends with a line terminator.
    pub trailing_newline: bool,
    /// True when at least one conflict block was parsed from the markers.
    pub has_markers: bool,
}

/// One conflict-marker block of the work-tree copy.
///
/// `start`/`end` are **UTF-16 code-unit** offsets into [`GitConflictWorktreeView::text`] (the unit
/// JavaScript's `String.prototype.slice` uses), so the UI can splice the chosen side exactly while
/// preserving CRLF terminators, a BOM and a missing trailing newline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitConflictRegionView {
    /// The zero-based region index in file order.
    pub index: u32,
    /// The UTF-16 offset of the opening `<<<<<<<` line.
    pub start: u32,
    /// The UTF-16 offset one past the closing `>>>>>>>` line's terminator.
    pub end: u32,
    /// The 1-based line number of the opening marker.
    pub start_line: u32,
    /// The 1-based line number of the closing marker.
    pub end_line: u32,
    /// Our side's lines (terminators included).
    pub ours_text: String,
    /// The diff3 base lines when the file was produced with `merge.conflictStyle=diff3`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_text: Option<String>,
    /// Their side's lines (terminators included).
    pub theirs_text: String,
}

/// `GET /v1/git/conflict` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitConflictDataResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The conflicted file.
    pub path: RootRelativePath,
    /// The unmerged status pair, mapped.
    pub code: GitConflictCodeView,
    /// The index mode class.
    pub kind: GitConflictKindView,
    /// The operation in progress, when one was detected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<GitConflictOperationView>,
    /// The stage-1 blob, when it exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<GitConflictSideView>,
    /// The stage-2 blob, when it exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ours: Option<GitConflictSideView>,
    /// The stage-3 blob, when it exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theirs: Option<GitConflictSideView>,
    /// The work-tree copy, when it exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<GitConflictWorktreeView>,
    /// The parsed marker regions (empty when the copy has no markers: resolve the whole file).
    pub regions: Vec<GitConflictRegionView>,
    /// The marker length honoured for this file (git's default 7 unless a `.gitattributes`
    /// `conflict-marker-size` changed it).
    pub marker_size: u16,
    /// The raw `conflict-marker-size` attribute value, when one is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marker_attribute: Option<String>,
    /// The raw `merge` attribute value, when one is set (a custom or built-in merge driver name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_attribute: Option<String>,
    /// A stated fallback reason when the marker attributes could not be honoured as written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marker_note: Option<String>,
    /// A stated note about the read (binary copy, unread oversize copy, a symlink/submodule copy
    /// that is deliberately not read, or partial stage content).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// How a conflicted path is resolved by choosing a whole side or deleting it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitConflictActionView {
    /// `git checkout --ours -- <path>`, then stage.
    KeepOurs,
    /// `git checkout --theirs -- <path>`, then stage.
    KeepTheirs,
    /// `git rm -f -- <path>`.
    Delete,
}

/// `POST /v1/git/conflict/action` — resolve a conflict by choosing a whole side or deleting it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitConflictActionRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The conflicted file.
    pub path: RootRelativePath,
    /// The whole-side action.
    pub action: GitConflictActionView,
    /// Must be true, so a missing confirmation can never change the work tree or index.
    #[serde(default)]
    pub confirm: bool,
}

/// `POST /v1/git/conflict/action` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitConflictActionResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The resolved file.
    pub path: RootRelativePath,
    /// The action that ran.
    pub action: GitConflictActionView,
    /// True: the path's unmerged stages are gone.
    pub staged: bool,
    /// True when the action deleted the path (`delete`).
    pub deleted: bool,
    /// The number of conflicted paths remaining after the action.
    pub remaining: u32,
}

/// `POST /v1/git/conflict/resolve` — write the resolution, then `git add` the path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitConflictResolveRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The conflicted file.
    pub path: RootRelativePath,
    /// The resolved full text (UTF-8, terminators as they should be written).
    pub text: String,
    /// The work-tree copy's digest from `GET /v1/git/conflict`; a mismatch is a stale refusal.
    pub base_sha256: FileDigest,
    /// Must be true, so a missing confirmation can never write.
    #[serde(default)]
    pub confirm: bool,
}

/// `POST /v1/git/conflict/resolve` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitConflictResolveResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The resolved file.
    pub path: RootRelativePath,
    /// The digest of the bytes written.
    pub digest: FileDigest,
    /// True: the path was `git add`ed, so its unmerged stages are gone.
    pub staged: bool,
    /// The number of conflicted paths remaining after the resolve.
    pub remaining: u32,
}

/// `POST /v1/git/conflicts/abort`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitConflictAbortRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The operation the client believes is in progress; a mismatch is refused.
    pub operation: GitConflictOperationView,
}

/// `POST /v1/git/conflicts/abort` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitConflictAbortResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The operation that was aborted.
    pub operation: GitConflictOperationView,
    /// True: git accepted the abort and the state is gone.
    pub aborted: bool,
}

/// `POST /v1/git/conflicts/continue`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitConflictContinueRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
}

/// `POST /v1/git/conflicts/continue` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitConflictContinueResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The operation that was continued.
    pub operation: GitConflictOperationView,
    /// The operation still in progress (a rebase stops again at its next commit), when one is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_operation: Option<GitConflictOperationView>,
    /// The number of conflicted paths remaining after continuing.
    pub remaining: u32,
}

// ── starting a merge/rebase/cherry-pick and reverting a commit (schema revision 43) ─────────────
//
// The three start verbs run git's own argv (`merge --no-edit`, `rebase`, `cherry-pick --no-edit`)
// through the guarded runner and never force or autostash. A non-zero exit that left an operation in
// progress is a **successful** typed `conflicted` response (not an error envelope): the client opens
// the ordinary merge-conflict editor, which aborts/continues the same operation. A non-zero exit with
// nothing in progress is git's own typed error. `revert` has the same shape; its conflict is an
// in-progress `revert` operation the same editor resolves.

/// The three history integrations the SCM surface can start in-app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitStartOperationView {
    /// `git merge --no-edit <target>`.
    Merge,
    /// `git rebase <target>` (non-interactive).
    Rebase,
    /// `git cherry-pick --no-edit <target>`.
    CherryPick,
}

impl GitStartOperationView {
    /// The wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Rebase => "rebase",
            Self::CherryPick => "cherry_pick",
        }
    }
}

/// Whether a history operation completed or stopped with an operation in progress.
///
/// `conflicted` means git exited non-zero **and** an operation is now in progress; `in_progress` and
/// `conflicts` describe it. It never means success, and `completed` never means a conflict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitOperationStateView {
    /// The command finished and nothing is in progress; `head` is the new commit.
    Completed,
    /// The command stopped with an operation in progress; the conflict editor resolves it.
    Conflicted,
}

/// `POST /v1/git/operation`: start a merge, rebase or cherry-pick against one revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitOperationRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The verb to start.
    pub kind: GitStartOperationView,
    /// The revision to integrate (a branch, tag or commit selector; never a range or a path).
    pub target: String,
}

/// `POST /v1/git/operation` response: the completed start, or the conflict it stopped on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitOperationResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The verb that ran.
    pub kind: GitStartOperationView,
    /// Completed or stopped on an in-progress operation.
    pub state: GitOperationStateView,
    /// The new `HEAD` when completed (absent on a conflict).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// The operation now in progress when conflicted (absent on success).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_progress: Option<GitConflictOperationView>,
    /// The number of conflicted paths after a conflicted start (0 on success).
    pub conflicts: u32,
    /// git's own summary line (credentials redacted, bounded).
    pub summary: String,
    /// The wall clock, in milliseconds.
    pub duration_ms: u64,
}

/// `POST /v1/git/revert`: revert one commit with `git revert --no-edit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitRevertRequest {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The commit to revert (a validated revision selector).
    pub commit: String,
}

/// `POST /v1/git/revert` response: the revert commit, or the in-progress revert its conflict left.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitRevertResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// Completed or stopped on an in-progress operation.
    pub state: GitOperationStateView,
    /// The new `HEAD` (the revert commit) when completed (absent on a conflict).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// The operation now in progress when conflicted (always [`GitConflictOperationView::Revert`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_progress: Option<GitConflictOperationView>,
    /// The number of conflicted paths after a conflicted revert (0 on success).
    pub conflicts: u32,
    /// git's own summary line (credentials redacted, bounded).
    pub summary: String,
    /// The wall clock, in milliseconds.
    pub duration_ms: u64,
}

#[cfg(test)]
mod tests {
    use super::{
        GitBranchView, GitBranchesResponse, GitCheckoutRequest, GitCommitRequest, GitDiffQuery,
        GitFileStatusView, GitHunkDecisionRequest, GitHunkLineKindView, GitHunkLineView,
        GitHunkView, GitHunksQuery, GitHunksResponse, GitStageRequest, GitStatusFileView,
        GitStatusQuery,
    };
    use codedon_model::{FileDigest, RootRelativePath, Timestamp, WorkspaceId};

    fn workspace() -> WorkspaceId {
        WorkspaceId::parse("ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("id")
    }

    fn path(text: &str) -> RootRelativePath {
        RootRelativePath::parse(text).expect("path")
    }

    fn digest() -> FileDigest {
        FileDigest::parse("9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08")
            .expect("digest")
    }

    #[test]
    fn queries_default_their_optional_fields() {
        let json = format!(
            "{{\"workspace\":\"{}\",\"path\":\"src/lib.rs\"}}",
            workspace()
        );
        let diff: GitDiffQuery = serde_json::from_str(&json).expect("diff query");
        assert!(!diff.staged);
        assert_eq!(diff.context, None);
        let json = format!("{{\"workspace\":\"{}\"}}", workspace());
        let status: GitStatusQuery = serde_json::from_str(&json).expect("status query");
        assert_eq!(status.workspace, workspace());
        let hunks: GitHunksQuery = serde_json::from_str(&json).expect("hunks query");
        assert_eq!(hunks.workspace, workspace());
    }

    #[test]
    fn absolute_paths_cannot_be_expressed() {
        let json = format!(
            "{{\"workspace\":\"{}\",\"paths\":[{{\"path\":\"../escape\"}}]}}",
            workspace()
        );
        assert!(serde_json::from_str::<GitStageRequest>(&json).is_err());
    }

    #[test]
    fn status_and_hunk_shapes_round_trip() {
        let status = GitStatusFileView {
            path: path("src/lib.rs"),
            old_path: None,
            status: GitFileStatusView::Modified,
            staged: true,
        };
        let json = serde_json::to_string(&status).expect("json");
        assert_eq!(
            serde_json::from_str::<GitStatusFileView>(&json).expect("parse"),
            status
        );
        let hunk = GitHunkView {
            id: "a".repeat(40),
            header: "@@ -1,2 +1,2 @@ head".to_string(),
            old_start: 1,
            old_lines: 2,
            new_start: 1,
            new_lines: 2,
            lines: vec![GitHunkLineView {
                kind: GitHunkLineKindView::Context,
                text: "fn main() {".to_string(),
                no_newline: false,
            }],
        };
        let json = serde_json::to_string(&hunk).expect("json");
        assert_eq!(
            serde_json::from_str::<GitHunkView>(&json).expect("parse"),
            hunk
        );
    }

    #[test]
    fn mutation_bodies_round_trip_and_keep_their_stale_guards() {
        let stage = GitStageRequest {
            workspace: workspace(),
            paths: vec![super::GitPathTarget {
                path: path("README.md"),
                base_sha256: Some(digest()),
            }],
        };
        let json = serde_json::to_string(&stage).expect("json");
        let parsed: GitStageRequest = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, stage);

        let decision = GitHunkDecisionRequest {
            workspace: workspace(),
            path: path("README.md"),
            hunk_id: "b".repeat(40),
            decision: super::GitHunkDecisionView::Discard,
            base_sha256: None,
        };
        let json = serde_json::to_string(&decision).expect("json");
        assert!(!json.contains("base_sha256"));
        assert_eq!(
            serde_json::from_str::<GitHunkDecisionRequest>(&json).expect("parse"),
            decision
        );

        let commit = GitCommitRequest {
            workspace: workspace(),
            message: "subject\n\nbody".to_string(),
            amend: false,
            paths: Vec::new(),
            base_sha256: None,
        };
        let json = serde_json::to_string(&commit).expect("json");
        assert!(!json.contains("base_sha256"));
        let checkout = GitCheckoutRequest {
            workspace: workspace(),
            branch: "feature".to_string(),
            create: true,
            base_sha256: None,
        };
        let json = serde_json::to_string(&checkout).expect("json");
        assert!(!json.contains("base_sha256"));
    }

    #[test]
    fn the_hunks_response_round_trips_with_attribution() {
        let response = GitHunksResponse {
            workspace: workspace(),
            branch: Some("main".to_string()),
            files: Vec::new(),
            total_hunks: 0,
            files_total: 0,
            files_truncated: false,
            hunks_truncated: false,
            limits: super::GitHunksLimitsView {
                files: 500,
                hunks: 2_000,
                patch_bytes: 524_288,
            },
            attribution: super::GitAttributionView {
                source: "heuristic".to_string(),
                rows: 0,
                note: "a hint, not proof".to_string(),
            },
            generated_at: Timestamp::parse("2026-12-02T11:41:42.123Z").expect("timestamp"),
        };
        let json = serde_json::to_string(&response).expect("json");
        let parsed: GitHunksResponse = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, response);
        let branches = GitBranchesResponse {
            workspace: workspace(),
            current: None,
            locals: vec![GitBranchView {
                name: "main".to_string(),
                upstream: Some("origin/main".to_string()),
                ahead: 0,
                behind: 0,
                current: false,
            }],
            remotes: vec![super::GitRemoteBranchView {
                name: "origin/main".to_string(),
                remote: "origin".to_string(),
                branch: "main".to_string(),
                ahead: 0,
                behind: 0,
            }],
        };
        let json = serde_json::to_string(&branches).expect("json");
        assert!(!json.contains("current\":\""));
        assert_eq!(
            serde_json::from_str::<GitBranchesResponse>(&json).expect("parse"),
            branches
        );
    }

    #[test]
    fn branch_management_bodies_round_trip() {
        let create = super::GitBranchCreateRequest {
            workspace: workspace(),
            name: "feature/remote-jobs".to_string(),
            start_point: Some("main".to_string()),
        };
        let json = serde_json::to_string(&create).expect("json");
        assert_eq!(
            serde_json::from_str::<super::GitBranchCreateRequest>(&json).expect("parse"),
            create
        );
        let rename = super::GitBranchRenameRequest {
            workspace: workspace(),
            from: "feature".to_string(),
            to: "feature/renamed".to_string(),
        };
        let json = serde_json::to_string(&rename).expect("json");
        assert_eq!(
            serde_json::from_str::<super::GitBranchRenameRequest>(&json).expect("parse"),
            rename
        );
        let delete = super::GitBranchDeleteRequest {
            workspace: workspace(),
            name: "origin/main".to_string(),
            remote_tracking: true,
        };
        let json = serde_json::to_string(&delete).expect("json");
        assert!(json.contains("remote_tracking"));
        let upstream = super::GitBranchUpstreamRequest {
            workspace: workspace(),
            branch: None,
            upstream: None,
        };
        let json = serde_json::to_string(&upstream).expect("json");
        assert!(!json.contains("upstream"));
        assert_eq!(
            serde_json::from_str::<super::GitBranchUpstreamRequest>(&json).expect("parse"),
            upstream
        );
    }

    #[test]
    fn start_and_revert_bodies_round_trip_and_omit_absent_fields() {
        let start = super::GitOperationRequest {
            workspace: workspace(),
            kind: super::GitStartOperationView::CherryPick,
            target: "feature".to_string(),
        };
        let json = serde_json::to_string(&start).expect("json");
        assert!(json.contains("\"kind\":\"cherry_pick\""), "{json}");
        assert_eq!(
            serde_json::from_str::<super::GitOperationRequest>(&json).expect("parse"),
            start
        );
        assert_eq!(super::GitStartOperationView::Merge.as_str(), "merge");

        let completed = super::GitOperationResponse {
            workspace: workspace(),
            kind: super::GitStartOperationView::Merge,
            state: super::GitOperationStateView::Completed,
            head: Some("a".repeat(40)),
            in_progress: None,
            conflicts: 0,
            summary: "Merge made by the 'ort' strategy.".to_string(),
            duration_ms: 12,
        };
        let json = serde_json::to_string(&completed).expect("json");
        assert!(!json.contains("in_progress"), "{json}");
        assert_eq!(
            serde_json::from_str::<super::GitOperationResponse>(&json).expect("parse"),
            completed
        );

        // A conflicted response omits `head` and carries the in-progress operation and count.
        let conflicted = super::GitOperationResponse {
            workspace: workspace(),
            kind: super::GitStartOperationView::Rebase,
            state: super::GitOperationStateView::Conflicted,
            head: None,
            in_progress: Some(super::GitConflictOperationView::Rebase),
            conflicts: 2,
            summary: "Could not apply abc1234...".to_string(),
            duration_ms: 9,
        };
        let json = serde_json::to_string(&conflicted).expect("json");
        assert!(!json.contains("head"), "{json}");
        assert!(json.contains("\"state\":\"conflicted\""), "{json}");
        assert_eq!(
            serde_json::from_str::<super::GitOperationResponse>(&json).expect("parse"),
            conflicted
        );

        // `revert` is a conflict operation too.
        let revert = super::GitRevertRequest {
            workspace: workspace(),
            commit: "abc1234".to_string(),
        };
        let json = serde_json::to_string(&revert).expect("json");
        assert_eq!(
            serde_json::from_str::<super::GitRevertRequest>(&json).expect("parse"),
            revert
        );
        assert_eq!(
            serde_json::to_string(&super::GitConflictOperationView::Revert).expect("json"),
            "\"revert\""
        );
        let response = super::GitRevertResponse {
            workspace: workspace(),
            state: super::GitOperationStateView::Conflicted,
            head: None,
            in_progress: Some(super::GitConflictOperationView::Revert),
            conflicts: 1,
            summary: "could not revert abc1234".to_string(),
            duration_ms: 7,
        };
        let json = serde_json::to_string(&response).expect("json");
        assert!(!json.contains("head"), "{json}");
        assert_eq!(
            serde_json::from_str::<super::GitRevertResponse>(&json).expect("parse"),
            response
        );
    }
}
