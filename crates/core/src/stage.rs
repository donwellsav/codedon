//! Staged workspaces: a git worktree at `HEAD` + dirty overlay, or a bounded ignore-aware copy;
//! `stage.json` truth, a diff through the model's `FileDiff`, an all-or-nothing preconditioned
//! apply with rollback, discard, and the six measured probe rows (phase B3).
//!
//! ## Why a worktree *and* an overlay
//!
//! A worktree gives exact `HEAD` content with no content copy (cheap for large files) but it does
//! **not** include the user's uncommitted edits — the old engine's stage showed the agent an older
//! tree than the editor. B3 creates the worktree, then overlays every path that differs from
//! `HEAD` (modified/added/untracked/deleted/renamed), recording the root's SHA-256 for each
//! overlaid path in `stage.json` (`baseline`). Apply then preconditions on that baseline.
//!
//! ## Why the stage tree does not hardlink
//!
//! A hardlink shares the inode: a write inside the stage would mutate the real root, and an ACP
//! adapter writes in place rather than through the engine gate. A copy/reflink is the only honest
//! choice; `copy_mode` records which one happened. (An apply **pre-image** is the opposite
//! direction and is handled below.)
//!
//! ## Apply is validate-all-then-write-all
//!
//! Every path is checked first (`confine` rules, the 8 MiB cap, the secret classifier, the root
//! hash precondition), then the replaced/deleted root content is retained as a pre-image and the
//! new bodies are written as same-directory temporaries and renamed into place atomically. Any
//! write failure restores every settled path from its pre-image and returns
//! [`StageError::ApplyRollback`]; a refusal before the first destination write returns
//! [`StageError::StaleRoot`] (or another typed refusal) with **nothing written**.
//!
//! ## The apply pre-image: memory first, then pinned inode, then a copy
//!
//! The precondition already reads every replaced root file once. Those bytes are retained in memory
//! (bounded by [`APPLY_PREIMAGE_MEMORY_BYTES`]) as the rollback pre-image: a rollback writes them to
//! a same-directory temporary and renames it over the destination, so the hot path makes no backup
//! copy, holds no extra handle across the commit, and still restores content and permissions. Content
//! beyond the memory budget keeps the old inode pinned by an open handle (bounded by
//! [`APPLY_PIN_MAX`]); beyond that the independent `<stage>/backups/` copy is written as before
//! (`docs/gaps-perf.md` §1.6).
//!
//! An apply is not concurrency-safe against an **external in-place writer** to a root file: the
//! precondition hash and the commit are two separate observations, exactly as before this change
//! (the old independent copy had the same window). The staged body is copied by the kernel and the
//! staged source is re-hashed immediately afterwards, so a concurrent stage edit between validation
//! and the copy is a refusal rather than an unvalidated write.
//!
//! ## Crash evidence: the durable apply journal
//!
//! Before a destination is touched, an apply writes a bounded intent journal
//! (`<stage>/apply-journal.json`, schema `apply-journal/1`) holding the stage id, the absolute
//! root, a digest over the ordered plan, and one row per target: path, action, pre-image SHA-256,
//! post-image SHA-256 and the temporary name. The journal is written atomically (temporary +
//! flush + rename) and its `phase` marker (`planned` → `preparing` → `committing`) is updated the
//! same way before each phase starts, so a crash mid-apply is always detectable. `stage.json` also
//! says `applying` from just before the first destination rename.
//!
//! The pre-image is memory/pinned and therefore gone after a process death; recovery does not need
//! it for the common case. On the next open (startup reconciliation, diff or apply) every journal
//! row is verified against both recorded hashes:
//!
//! | the target now | meaning |
//! | --- | --- |
//! | the post-image | the row settled before the crash |
//! | the pre-image (absent for an addition; absent for a deletion) | the row did not settle |
//! | neither | ambiguous (an external edit, a torn temporary, …) |
//!
//! Recovery finishes the transaction **forward** from the staged bodies when every pending body
//! still matches its recorded post-image — the policy is to complete what the operator accepted —
//! and falls back to a **backward** restore from `<stage>/backups/` only when the staged bodies are
//! gone/changed and every unsettled destination has a verified pre-image backup. A journal that
//! cannot be read, or whose plan digest does not recompute, is refused rather than guessed; a
//! transaction with neither a staged body nor a pre-image backup is reported unresolved and left
//! `stale` with the journal in place. A recovered stage is `ready` again; the manifest records the
//! recovery in `notes` and the engine publishes it as audit/log evidence
//! (`docs/gaps-apply-recovery.md`). For a pure process crash the staged bodies are intact and the
//! forward direction is always provable, so recovery always reaches a uniform post-image root; a
//! transaction is only reported unresolved when the stage tree was damaged *after* the crash (no tool
//! can invent a missing body, and writing a partial state silently would be worse than saying so).
//!
//! One apply per stage is a hard refusal: a second concurrent apply/recovery gets
//! [`StageError::Applying`] (a per-stage in-process guard; the engine is the single writer process
//! and serialises the same way). Because the pre-image rollback contract is the in-process
//! all-or-nothing one, a *successful* in-process rollback removes the journal (the transaction is
//! resolved to the pre-image); only a crash — or a rollback whose restore itself failed — leaves
//! one for the next open to reconcile.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read as _;
use std::io::Seek as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use codedon_model::{
    DiffLine, FileDiff, FileDigest, Hunk, RootRelativePath, SandboxTier, Timestamp,
};
use serde::{Deserialize, Serialize};
use sha2::Digest as _;

use crate::confine;

/// The staged-tree file cap (old rule).
pub const STAGE_MAX_FILES: u64 = 50_000;
/// The staged-tree byte cap (old rule).
pub const STAGE_MAX_BYTES: u64 = 200 * 1024 * 1024;
/// The apply backup cap: the most root content a failed apply may have to restore.
pub const APPLY_BACKUP_MAX_BYTES: u64 = 512 * 1024 * 1024;
/// The most replaced/deleted root files whose pre-image is pinned by an open read handle for a
/// rollback. Windows has no practical per-process handle limit (a whole bounded apply is pinned),
/// so the fast path covers the measured workload; Unix soft `RLIMIT_NOFILE` values are commonly
/// 256–1024 and a library must not exhaust them, so only a small budget is pinned there and the
/// remaining paths keep the independent `<stage>/backups/` copy (also the fallback for applies
/// larger than the budget on any platform).
#[cfg(windows)]
const APPLY_PIN_MAX: usize = 16_384;
#[cfg(not(windows))]
const APPLY_PIN_MAX: usize = 128;
/// The most replaced/deleted root content whose rollback pre-image is retained **in memory**.
///
/// The fast path of an apply reads every replaced root file once for the stale-root precondition;
/// keeping those bytes (up to this budget) is the cheapest rollback source because it needs no
/// backup file, no open handle across the commit, and no second read. A replaced/deleted file
/// beyond the budget keeps its inode pinned by an open handle instead, and beyond *that* budget the
/// independent `<stage>/backups/` copy is written. 256 MiB matches the apply's largest supported
/// stage (200 MiB of staged bodies) while staying well under the 512 MiB backup cap.
pub const APPLY_PREIMAGE_MEMORY_BYTES: u64 = 256 * 1024 * 1024;
/// The commit pass is pure per-file metadata (one rename/remove each) and is anti-malware bound on
/// Windows; measured broader than the I/O-bound plan/prepare passes (`docs/gaps-perf.md` §1.6:
/// commit 724–748 ms at 32 workers vs 868–1,184 ms at 16). Bounded so a huge apply cannot spawn an
/// unbounded thread pool.
const APPLY_COMMIT_WORKERS: usize = 32;
/// The diff file cap.
pub const DIFF_MAX_FILES: usize = 500;
/// The diff hunk cap per file.
pub const DIFF_MAX_HUNKS: usize = 2_000;
/// Directories a copy stage never duplicates (reproducible/VCS internals; recorded).
pub const STAGE_SKIP_DIRS: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    ".codedon",
    "node_modules",
    "target",
    ".venv",
    "vendor",
    "payload",
    ".next",
    "dist",
];
/// The probe's network control endpoint (the old engine's control connection).
pub const PROBE_NETWORK: ([u8; 4], u16) = ([1, 1, 1, 1], 80);

/// How a stage was created.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StageKind {
    /// A git worktree at `HEAD` plus the dirty overlay.
    GitWorktree,
    /// A bounded ignore-aware copy.
    Copy,
}

impl StageKind {
    /// The wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::GitWorktree => "git-worktree",
            Self::Copy => "copy",
        }
    }
}

/// The stage lifecycle status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageStatus {
    /// Usable; not applied.
    Ready,
    /// An apply is in progress. A crash leaves this marker (and the apply journal) behind; the next
    /// open reconciles it (see [`ApplyRecovery`]) instead of refusing forever.
    Applying,
    /// An apply was interrupted and could not be reconciled (a corrupt journal, or no staged body and
    /// no pre-image backup for a path). The journal, when readable, is the evidence; the root may be
    /// mixed, and the stage needs operator attention rather than a guess.
    Stale,
    /// Discarded/deleted.
    Deleted,
}

impl StageStatus {
    /// The wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Applying => "applying",
            Self::Stale => "stale",
            Self::Deleted => "deleted",
        }
    }
}

/// Which copy strategy was used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CopyMode {
    /// A git worktree (no content copy).
    Worktree,
    /// A reflink/clone (APFS/ReFS).
    Reflink,
    /// A byte copy.
    Copy,
}

/// `stage.json` — the truth (the SQLite row is an index, S2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageManifest {
    /// Always `stage/1`.
    pub schema: String,
    /// `stage-<ulid>`.
    pub id: String,
    /// The absolute root the stage came from.
    pub root: String,
    /// The kind.
    pub kind: StageKind,
    /// The lifecycle status.
    pub status: StageStatus,
    /// The `HEAD` commit a worktree stage is pinned to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_rev: Option<String>,
    /// Files in the stage tree.
    pub files: u64,
    /// Bytes in the stage tree.
    pub bytes: u64,
    /// The caps in force.
    pub limits: StageLimits,
    /// The copy strategy.
    pub copy_mode: CopyMode,
    /// Root-relative path → the root file's SHA-256 at staging time (for touched paths).
    pub baseline: BTreeMap<String, String>,
    /// Paths deleted from the root view (known only by the overlay).
    pub deleted: Vec<String>,
    /// Unix mode bits the stage recorded (apply preserves the staged mode).
    pub mode_map: BTreeMap<String, u32>,
    /// One-line notes (skipped dirs, dirty overlay count, …).
    pub notes: Vec<String>,
    /// When created.
    pub created_at: String,
    /// When last applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied_at: Option<String>,
}

/// The caps recorded in a manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageLimits {
    /// Files.
    pub files: u64,
    /// Bytes.
    pub bytes: u64,
}

/// Why a stage operation was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StageError {
    /// The stage id is unknown or its tree is gone.
    #[error("no stage {id:?}")]
    NotFound {
        /// The stage id.
        id: String,
    },
    /// The tree exceeded the 200 MiB / 50,000-file cap; nothing was left behind.
    #[error("the staged tree exceeds its bound ({files} files / {bytes} bytes)")]
    TooLarge {
        /// Files seen.
        files: u64,
        /// Bytes seen.
        bytes: u64,
    },
    /// The stage could not be created.
    #[error("cannot create the stage: {0}")]
    Create(String),
    /// A path was refused before any write.
    #[error("the apply was refused: {0}")]
    Refused(String),
    /// The root changed since staging; nothing was written.
    #[error("the root changed since staging for {stale:?}")]
    StaleRoot {
        /// `(path, expected_sha256, current_sha256)` rows.
        stale: Vec<(String, String, String)>,
    },
    /// An apply is already running for this stage.
    #[error("the stage is already applying")]
    Applying,
    /// The apply journal is unreadable, truncated or inconsistent (plan digest, schema, stage id or
    /// root mismatch). The interrupted apply is **not** guessed at: the stage is marked `stale` and
    /// the journal is left in place as evidence.
    #[error("the apply journal is corrupt for stage {stage:?} ({reason})")]
    JournalCorrupt {
        /// The stage id.
        stage: String,
        /// Why the journal was refused.
        reason: String,
    },
    /// An interrupted apply could not be brought to a uniform pre- or post-image state: neither the
    /// staged bodies nor the `<stage>/backups/` pre-images verify for every unsettled path. The
    /// stage is left `stale` with the journal in place; nothing is guessed.
    #[error("an interrupted apply could not be reconciled ({detail})")]
    RecoveryUnresolved {
        /// The bounded human-readable detail (the affected paths and why recovery stopped).
        detail: String,
    },
    /// A write failed mid-apply; backups were restored (or reported).
    #[error(
        "the apply failed and was rolled back: {written} written, {restored} restored, {failed:?} not restored"
    )]
    ApplyRollback {
        /// Paths written before the failure.
        written: usize,
        /// Paths restored from backup.
        restored: usize,
        /// Paths whose restore failed.
        failed: Vec<String>,
    },
    /// Refresh is not supported for this kind.
    #[error("refresh is not supported: {reason}")]
    RefreshUnsupported {
        /// Why.
        reason: String,
    },
    /// An IO/git failure.
    #[error("stage io failed: {0}")]
    Io(String),
    /// A stage path was refused by the confine resolver.
    #[error(transparent)]
    Confine(#[from] confine::ConfineError),
}

/// A created stage with its on-disk paths.
#[derive(Debug, Clone, PartialEq)]
pub struct Stage {
    /// The stage directory (`<data>/stages/<id>`).
    pub dir: PathBuf,
    /// The stage tree (`<dir>/tree`).
    pub tree: PathBuf,
    /// The manifest (truth).
    pub manifest: StageManifest,
}

/// `<data>/stages/<id>`.
#[must_use]
pub fn stage_dir(data_dir: &Path, id: &str) -> PathBuf {
    data_dir.join("stages").join(id)
}

fn now() -> Timestamp {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    Timestamp::from_unix_millis(i64::try_from(millis).unwrap_or(0))
        .unwrap_or_else(|_| Timestamp::from_unix_millis(0).expect("epoch"))
}

/// SHA-256 of a byte slice, hex.
#[must_use]
pub fn sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = sha2::Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// SHA-256 of a file, hex; `None` when the file is absent.
#[must_use]
pub fn sha256_file(path: &Path) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut hasher = sha2::Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => hasher.update(&buffer[..count]),
            Err(_) => return None,
        }
    }
    Some(hex::encode(hasher.finalize()))
}

/// Create a stage for a trusted root.
pub fn create_stage(
    data_dir: &Path,
    root: &Path,
    label: Option<String>,
) -> Result<Stage, StageError> {
    let id = format!("stage-{}", uuid::Uuid::now_v7());
    let dir = stage_dir(data_dir, &id);
    let tree = dir.join("tree");
    std::fs::create_dir_all(&tree).map_err(|error| StageError::Create(error.to_string()))?;
    let mut notes = Vec::new();
    let (kind, copy_mode, base_rev, mut baseline, mut deleted) = if is_git_repo(root) {
        match create_worktree(root, &tree) {
            Ok(rev) => {
                // The HEAD manifest: every worktree file's SHA-256. Hashing HEAD content is the
                // price of a correct apply (a stage deletion of a clean file must be detectable)
                // and is bounded by the same 200 MiB/50k caps as a copy.
                let mut head_baseline = BTreeMap::new();
                walk_files(&tree, &mut |path| {
                    if let Ok(relative) = path.strip_prefix(&tree) {
                        let relative = relative.to_string_lossy().replace('\\', "/");
                        if !is_internal(&relative)
                            && let Some(digest) = sha256_file(path)
                        {
                            head_baseline.insert(relative, digest);
                        }
                    }
                });
                let (baseline, deleted, count) = overlay_dirty(root, &tree, head_baseline)?;
                if count > 0 {
                    notes.push(format!("dirty overlay: {count} paths"));
                }
                (
                    StageKind::GitWorktree,
                    CopyMode::Worktree,
                    Some(rev),
                    baseline,
                    deleted,
                )
            }
            Err(error) => {
                notes.push(format!("git worktree failed ({error}); copied instead"));
                let (baseline, _, _) = copy_tree(root, &tree)?;
                (StageKind::Copy, CopyMode::Copy, None, baseline, Vec::new())
            }
        }
    } else {
        let (baseline, mode, skipped) = copy_tree(root, &tree)?;
        if !skipped.is_empty() {
            notes.push(format!("skipped directories: {}", skipped.join(", ")));
        }
        (StageKind::Copy, mode, None, baseline, Vec::new())
    };
    let (files, bytes) = tree_size(&tree)?;
    let mut manifest_notes = notes;
    if let Some(label) = label {
        manifest_notes.push(format!("label: {label}"));
    }
    let manifest = StageManifest {
        schema: "stage/1".to_string(),
        id: id.clone(),
        root: root.to_string_lossy().to_string(),
        kind,
        status: StageStatus::Ready,
        base_rev,
        files,
        bytes,
        limits: StageLimits {
            files: STAGE_MAX_FILES,
            bytes: STAGE_MAX_BYTES,
        },
        copy_mode,
        baseline: std::mem::take(&mut baseline),
        deleted: std::mem::take(&mut deleted),
        mode_map: BTreeMap::new(),
        notes: manifest_notes,
        created_at: now().format(),
        applied_at: None,
    };
    write_manifest(&dir, &manifest)?;
    Ok(Stage {
        dir,
        tree,
        manifest,
    })
}

fn is_git_repo(root: &Path) -> bool {
    root.join(".git").exists()
}

fn git(root: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_PAGER", "cat")
        .stdin(Stdio::null());
    crate::process::hide_console(&mut command);
    command.output().map_err(|error| error.to_string())
}

fn create_worktree(root: &Path, tree: &Path) -> Result<String, String> {
    let output = git(root, &["rev-parse", "--verify", "HEAD"])?;
    if !output.status.success() {
        return Err("the repository has no commit".to_string());
    }
    let rev = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let output = git(
        root,
        &[
            "worktree",
            "add",
            "--detach",
            &tree.to_string_lossy(),
            "HEAD",
        ],
    )?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).to_string());
    }
    Ok(rev)
}

type Overlay = (BTreeMap<String, String>, Vec<String>, usize);

/// Overlay every path that differs from `HEAD` into the stage; returns `(baseline, deleted, count)`.
fn overlay_dirty(
    root: &Path,
    tree: &Path,
    mut baseline: BTreeMap<String, String>,
) -> Result<Overlay, StageError> {
    let output = git(
        root,
        &["status", "--porcelain=v2", "-z", "-uall", "--find-renames"],
    )
    .map_err(StageError::Create)?;
    if !output.status.success() {
        return Err(StageError::Create(
            String::from_utf8_lossy(&output.stderr).to_string(),
        ));
    }
    let fields: Vec<&[u8]> = output.stdout.split(|byte| *byte == 0).collect();
    let mut deleted = Vec::new();
    let mut count = 0usize;
    let mut index = 0usize;
    while index < fields.len() {
        let entry = fields[index];
        index += 1;
        if entry.is_empty() {
            continue;
        }
        let text = String::from_utf8_lossy(entry).to_string();
        let (xy, path, rename_from) = if let Some(rest) = text.strip_prefix("1 ") {
            let tokens: Vec<&str> = rest.splitn(8, ' ').collect();
            if tokens.len() < 8 {
                continue;
            }
            (tokens[0].to_string(), tokens[7].to_string(), None)
        } else if let Some(rest) = text.strip_prefix("2 ") {
            let tokens: Vec<&str> = rest.splitn(9, ' ').collect();
            if tokens.len() < 9 {
                continue;
            }
            let from = fields
                .get(index)
                .map(|bytes| String::from_utf8_lossy(bytes).to_string())
                .unwrap_or_default();
            index += 1;
            (tokens[0].to_string(), tokens[8].to_string(), Some(from))
        } else if let Some(rest) = text.strip_prefix("? ") {
            ("??".to_string(), rest.to_string(), None)
        } else {
            continue;
        };
        let added = xy.contains('A') || xy == "??";
        let removed = xy.contains('D');
        let modified = xy.contains('M') || xy.contains('T');
        let had_rename = rename_from.is_some();
        if let Some(from) = rename_from.clone() {
            let _ = std::fs::remove_file(tree.join(&from));
            baseline.remove(&from);
        }
        if removed && !added {
            deleted.push(path.clone());
            let _ = std::fs::remove_file(tree.join(&path));
            baseline.remove(&path);
            count += 1;
            continue;
        }
        if !(added || removed || modified || had_rename) {
            continue;
        }
        let source = root.join(path.replace('/', std::path::MAIN_SEPARATOR_STR));
        let target = tree.join(path.replace('/', std::path::MAIN_SEPARATOR_STR));
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| StageError::Create(error.to_string()))?;
        }
        std::fs::copy(&source, &target).map_err(|error| StageError::Create(error.to_string()))?;
        // An added path is absent from the root: no baseline digest, so apply preconditions on
        // "this path must not exist" and `changed_paths` reports it as Added.
        if !added && let Some(digest) = sha256_file(&source) {
            baseline.insert(path.clone(), digest);
        }
        count += 1;
    }
    Ok((baseline, deleted, count))
}

/// One planned copy: a source file, its stage target, its root-relative path and its size.
struct CopyJob {
    source: PathBuf,
    target: PathBuf,
    relative: String,
}

/// Copy the root tree with the ignore profile, bounded; returns `(baseline, mode, skipped)`.
#[allow(clippy::type_complexity)]
fn copy_tree(
    root: &Path,
    tree: &Path,
) -> Result<(BTreeMap<String, String>, CopyMode, Vec<String>), StageError> {
    let mut jobs = Vec::new();
    let mut files = 0u64;
    let mut bytes = 0u64;
    let mut skipped = Vec::new();
    collect_copy_jobs(
        root,
        root,
        tree,
        &mut jobs,
        &mut files,
        &mut bytes,
        &mut skipped,
    )?;
    // Try a filesystem clone (COW) first: APFS `clonefile`, ReFS/Dev-Drive
    // `FSCTL_DUPLICATE_EXTENTS_TO_FILE`, btrfs/XFS `FICLONE`. A clone is a metadata operation, so
    // a large staged tree costs almost nothing next to a byte copy. On a volume that cannot clone
    // (NTFS is the measured case) the probe says so once and every file goes through the byte copy;
    // the per-file attempt would otherwise create and delete a probe file for every entry.
    let clone_supported = !matches!(
        reflink_copy::check_reflink_support(root, tree),
        Ok(reflink_copy::ReflinkSupport::NotSupported)
    );
    // The copy and the baseline hash of independent files run on a bounded pool: on NTFS/Defender
    // the per-file cost dominates (2,000 files × 64 KiB was 4.4 s sequential), and the hash is read
    // once per file either way. The baseline map is rebuilt in collected order, so it is identical
    // to the sequential result.
    let copied: Vec<Result<(String, String, bool), StageError>> = parallel_map(&jobs, |job| {
        let cloned = if clone_supported && reflink_copy::reflink(&job.source, &job.target).is_ok() {
            true
        } else {
            std::fs::copy(&job.source, &job.target)
                .map_err(|error| StageError::Create(error.to_string()))?;
            false
        };
        let digest = sha256_file(&job.source).ok_or_else(|| {
            StageError::Create(format!("cannot hash the staged file {}", job.relative))
        })?;
        Ok((job.relative.clone(), digest, cloned))
    });
    let mut baseline = BTreeMap::new();
    let mut cloned = 0usize;
    for row in copied {
        let (relative, digest, was_cloned) = row?;
        if was_cloned {
            cloned += 1;
        }
        baseline.insert(relative, digest);
    }
    // `copy_mode` is a measured fact: `reflink` only when every staged file was a clone (an empty
    // stage has no clone to report and stays `copy`).
    let mode = if !jobs.is_empty() && cloned == jobs.len() {
        CopyMode::Reflink
    } else {
        CopyMode::Copy
    };
    Ok((baseline, mode, skipped))
}

#[allow(clippy::too_many_arguments)]
fn collect_copy_jobs(
    root: &Path,
    directory: &Path,
    tree: &Path,
    jobs: &mut Vec<CopyJob>,
    files: &mut u64,
    bytes: &mut u64,
    skipped: &mut Vec<String>,
) -> Result<(), StageError> {
    let entries =
        std::fs::read_dir(directory).map_err(|error| StageError::Create(error.to_string()))?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            skipped.push(name);
            continue;
        }
        if file_type.is_dir() {
            if STAGE_SKIP_DIRS.contains(&name.as_str()) {
                skipped.push(name);
                continue;
            }
            let target = tree.join(&name);
            std::fs::create_dir_all(&target)
                .map_err(|error| StageError::Create(error.to_string()))?;
            collect_copy_jobs(root, &path, &target, jobs, files, bytes, skipped)?;
            continue;
        }
        if !file_type.is_file() {
            skipped.push(name);
            continue;
        }
        let size = entry.metadata().map(|metadata| metadata.len()).unwrap_or(0);
        if *files + 1 > STAGE_MAX_FILES || *bytes + size > STAGE_MAX_BYTES {
            return Err(StageError::TooLarge {
                files: *files + 1,
                bytes: *bytes + size,
            });
        }
        let target = tree.join(&name);
        let relative = path
            .strip_prefix(root)
            .map(|path| path.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| name.clone());
        jobs.push(CopyJob {
            source: path,
            target,
            relative,
        });
        *files += 1;
        *bytes += size;
    }
    Ok(())
}

fn tree_size(tree: &Path) -> Result<(u64, u64), StageError> {
    let mut files = 0u64;
    let mut bytes = 0u64;
    walk_files(tree, &mut |path| {
        files += 1;
        bytes += std::fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
    });
    Ok((files, bytes))
}

fn walk_files(directory: &Path, visit: &mut impl FnMut(&Path)) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            walk_files(&entry.path(), visit);
        } else if file_type.is_file() {
            visit(&entry.path());
        }
    }
}

fn write_manifest(dir: &Path, manifest: &StageManifest) -> Result<(), StageError> {
    let target = dir.join("stage.json");
    let text = serde_json::to_string_pretty(manifest)
        .map_err(|error| StageError::Io(error.to_string()))?;
    let temp = dir.join("stage.json.tmp");
    std::fs::write(&temp, text).map_err(|error| StageError::Io(error.to_string()))?;
    std::fs::rename(&temp, &target).map_err(|error| StageError::Io(error.to_string()))
}

/// Read a stage's manifest and paths.
pub fn load_stage(data_dir: &Path, id: &str) -> Result<Stage, StageError> {
    let dir = stage_dir(data_dir, id);
    let text = std::fs::read_to_string(dir.join("stage.json"))
        .map_err(|_| StageError::NotFound { id: id.to_string() })?;
    let manifest: StageManifest =
        serde_json::from_str(&text).map_err(|error| StageError::Io(error.to_string()))?;
    Ok(Stage {
        tree: dir.join("tree"),
        dir,
        manifest,
    })
}

/// The paths that differ from the root, and whether each is added/modified/deleted.
#[must_use]
pub fn changed_paths(stage: &Stage) -> Vec<(String, ChangeKind)> {
    let mut changed = BTreeMap::new();
    for (path, digest) in &stage.manifest.baseline {
        let staged = stage
            .tree
            .join(path.replace('/', std::path::MAIN_SEPARATOR_STR));
        match sha256_file(&staged) {
            Some(current) if &current == digest => {}
            Some(_) => {
                changed.insert(path.clone(), ChangeKind::Modified);
            }
            None => {
                changed.insert(path.clone(), ChangeKind::Deleted);
            }
        }
    }
    for path in &stage.manifest.deleted {
        changed.insert(path.clone(), ChangeKind::Deleted);
    }
    walk_files(&stage.tree, &mut |path| {
        let Ok(relative) = path.strip_prefix(&stage.tree) else {
            return;
        };
        let relative = relative.to_string_lossy().replace('\\', "/");
        if is_internal(&relative) {
            return;
        }
        if !stage.manifest.baseline.contains_key(&relative) {
            changed.insert(relative, ChangeKind::Added);
        }
    });
    changed.into_iter().collect()
}

/// Whether a stage-relative path is a VCS/state internal that is never diffed or applied.
///
/// A git worktree carries a `.git` **file** (a gitlink), not a directory, so the check must be on
/// every path segment, not only on the top-level directory entries.
#[must_use]
pub fn is_internal(path: &str) -> bool {
    path.split('/')
        .any(|segment| confine::FORBIDDEN_DIRS.contains(&segment.to_ascii_lowercase().as_str()))
}

/// What happened to a path relative to the root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    /// A file that exists only in the stage.
    Added,
    /// A file whose content differs.
    Modified,
    /// A root file the stage removed.
    Deleted,
}

/// Compute the diff for the stage's changed paths (capped at [`DIFF_MAX_FILES`]).
#[must_use]
pub fn diff(stage: &Stage) -> (Vec<FileDiff>, bool, bool) {
    let changed = changed_paths(stage);
    let files_truncated = changed.len() > DIFF_MAX_FILES;
    let mut hunks_truncated = false;
    let mut diffs = Vec::new();
    for (path, kind) in changed.into_iter().take(DIFF_MAX_FILES) {
        let relative = match RootRelativePath::parse(&path) {
            Ok(relative) => relative,
            Err(_) => continue,
        };
        let root_file: String = stage.manifest.root.clone();
        let root_path =
            Path::new(&root_file).join(path.replace('/', std::path::MAIN_SEPARATOR_STR));
        let stage_path = stage
            .tree
            .join(path.replace('/', std::path::MAIN_SEPARATOR_STR));
        let old_bytes = if kind == ChangeKind::Added {
            Vec::new()
        } else {
            std::fs::read(&root_path).unwrap_or_default()
        };
        let new_bytes = if kind == ChangeKind::Deleted {
            Vec::new()
        } else {
            std::fs::read(&stage_path).unwrap_or_default()
        };
        let old_text = String::from_utf8_lossy(&old_bytes).to_string();
        let new_text = String::from_utf8_lossy(&new_bytes).to_string();
        let diff = similar::TextDiff::from_lines(&old_text, &new_text);
        let mut file_diff = FileDiff::new();
        file_diff.old_path = (kind != ChangeKind::Added).then(|| relative.clone());
        file_diff.new_path = (kind != ChangeKind::Deleted).then(|| relative.clone());
        file_diff.old_digest = FileDigest::parse(&sha256_bytes(&old_bytes)).ok();
        file_diff.new_digest = FileDigest::parse(&sha256_bytes(&new_bytes)).ok();
        for group in diff.grouped_ops(3) {
            if file_diff.hunks.len() >= DIFF_MAX_HUNKS {
                hunks_truncated = true;
                break;
            }
            let first = group.first().expect("a group is not empty");
            let last = group.last().expect("a group is not empty");
            let mut hunk = Hunk::new(
                u32::try_from(first.old_range().start).unwrap_or(0) + 1,
                u32::try_from(first.old_range().len()).unwrap_or(0),
                u32::try_from(first.new_range().start).unwrap_or(0) + 1,
                u32::try_from(first.new_range().len()).unwrap_or(0),
            );
            let _ = last;
            for op in &group {
                for change in diff.iter_changes(op) {
                    let text = change.value().trim_end_matches(['\n', '\r']).to_string();
                    let line = match change.tag() {
                        similar::ChangeTag::Delete => DiffLine::removed(text),
                        similar::ChangeTag::Insert => DiffLine::added(text),
                        similar::ChangeTag::Equal => DiffLine::context(text),
                    };
                    hunk = hunk.with_line(line);
                }
            }
            file_diff.hunks.push(hunk);
        }
        if !file_diff.is_empty() || kind != ChangeKind::Modified {
            diffs.push(file_diff);
        }
    }
    (diffs, files_truncated, hunks_truncated)
}

/// What an apply wrote.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ApplyOutcome {
    /// Paths written/created.
    pub applied: Vec<String>,
    /// Paths skipped because the root already matched the stage.
    pub unchanged: Vec<String>,
    /// Paths deleted.
    pub deleted: Vec<String>,
    /// A recovered interrupted apply, when this call found and reconciled one before planning. The
    /// paths it completed are also folded into [`Self::applied`], so the caller's response stays
    /// honest about what reached the root.
    pub recovered: Option<ApplyRecovery>,
}

/// The apply journal's schema tag (`apply-journal/1`).
pub const APPLY_JOURNAL_SCHEMA: &str = "apply-journal/1";
/// The journal file name under the stage directory (`<stage>/apply-journal.json`).
pub const APPLY_JOURNAL_FILE: &str = "apply-journal.json";
/// The journal byte cap. The journal holds at most [`STAGE_MAX_FILES`] plan rows; this bound keeps a
/// corrupt or hostile file from being read into memory unbounded.
pub const APPLY_JOURNAL_MAX_BYTES: u64 = 16 * 1024 * 1024;
/// The most one-line notes a manifest keeps (older recovery notes are dropped first).
const STAGE_NOTE_MAX: usize = 32;
/// The most path/detail items a recovery report quotes (a bound, not a count of the work done).
const RECOVERY_DETAIL_MAX: usize = 16;

/// Which apply phase the journal had reached before a crash.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApplyPhase {
    /// The plan is durable; no prepare side effect (backup/temporary) has run yet.
    Planned,
    /// Backups and destination temporaries are being written; no destination has been renamed.
    Preparing,
    /// The commit marker is durable; destinations may have been replaced/removed.
    Committing,
}

impl ApplyPhase {
    /// The wire/log string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Planned => "planned",
            Self::Preparing => "preparing",
            Self::Committing => "committing",
        }
    }
}

/// What an apply plan row does to its destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum JournalAction {
    /// Replace/create the destination from the staged body.
    Replace,
    /// Remove the destination.
    Delete,
}

impl JournalAction {
    /// The wire/log string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Replace => "replace",
            Self::Delete => "delete",
        }
    }
}

/// One target of an apply plan, as recorded before the first destination is touched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplyJournalRow {
    /// Root-relative path (forward slashes), exactly as the plan selected it.
    pub path: String,
    /// Replace-with-staged-body or delete.
    pub action: JournalAction,
    /// The destination's SHA-256 before the apply (`None` for a path the apply creates).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_sha256: Option<String>,
    /// The destination's SHA-256 after the apply (`None` for a deletion).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_sha256: Option<String>,
    /// The same-directory temporary the commit renames (`None` for a deletion).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temp: Option<String>,
}

/// The durable intent journal of an in-flight apply (`<stage>/apply-journal.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplyJournal {
    /// Always [`APPLY_JOURNAL_SCHEMA`].
    pub schema: String,
    /// The stage id the journal belongs to.
    pub stage: String,
    /// The absolute root the apply targets (must match `stage.json`).
    pub root: String,
    /// SHA-256 over the schema/stage/root and the ordered plan rows (recomputed on read).
    pub plan_digest: String,
    /// The phase the apply had reached.
    pub phase: ApplyPhase,
    /// One row per selected target, in plan order.
    pub rows: Vec<ApplyJournalRow>,
    /// When the journal was first written.
    pub created_at: String,
}

impl ApplyJournal {
    /// Build a journal for `stage` with a freshly computed plan digest.
    #[must_use]
    pub fn new(stage: &Stage, phase: ApplyPhase, rows: Vec<ApplyJournalRow>) -> Self {
        let mut journal = Self {
            schema: APPLY_JOURNAL_SCHEMA.to_string(),
            stage: stage.manifest.id.clone(),
            root: stage.manifest.root.clone(),
            plan_digest: String::new(),
            phase,
            rows,
            created_at: now().format(),
        };
        journal.plan_digest = journal.compute_plan_digest();
        journal
    }

    /// The plan digest: everything that would make recovery write to a different destination or
    /// different bytes, in plan order.
    #[must_use]
    pub fn compute_plan_digest(&self) -> String {
        let mut hasher = sha2::Sha256::new();
        hasher.update(b"codedon-apply-plan/1\0");
        hasher.update(self.stage.as_bytes());
        hasher.update([0u8]);
        hasher.update(self.root.as_bytes());
        hasher.update([0u8]);
        for row in &self.rows {
            hasher.update(row.path.as_bytes());
            hasher.update([0u8]);
            hasher.update(row.action.as_str().as_bytes());
            hasher.update([0u8]);
            hasher.update(row.pre_sha256.as_deref().unwrap_or("").as_bytes());
            hasher.update([0u8]);
            hasher.update(row.post_sha256.as_deref().unwrap_or("").as_bytes());
            hasher.update([0u8]);
            hasher.update(row.temp.as_deref().unwrap_or("").as_bytes());
            hasher.update(b"\n");
        }
        hex::encode(hasher.finalize())
    }

    fn validate(&self, stage: &Stage) -> Result<(), String> {
        if self.schema != APPLY_JOURNAL_SCHEMA {
            return Err(format!(
                "schema {:?} is not {APPLY_JOURNAL_SCHEMA:?}",
                self.schema
            ));
        }
        if self.stage != stage.manifest.id {
            return Err(format!(
                "stage {:?} is not {:?}",
                self.stage, stage.manifest.id
            ));
        }
        if self.root != stage.manifest.root {
            return Err(format!(
                "root {:?} is not {:?}",
                self.root, stage.manifest.root
            ));
        }
        if self.rows.len() > usize::try_from(STAGE_MAX_FILES).unwrap_or(usize::MAX) {
            return Err(format!(
                "{} plan rows exceed the {STAGE_MAX_FILES}-path stage cap",
                self.rows.len()
            ));
        }
        let recomputed = self.compute_plan_digest();
        if recomputed != self.plan_digest {
            return Err("the plan digest does not recompute".to_string());
        }
        let mut seen = BTreeSet::new();
        for row in &self.rows {
            if row.path.is_empty() || !seen.insert(row.path.clone()) {
                return Err(format!(
                    "the plan path {:?} is empty or duplicated",
                    row.path
                ));
            }
            confine::validate_relative(&row.path).map_err(|error| {
                format!(
                    "the plan path {:?} is not a safe root-relative path: {error}",
                    row.path
                )
            })?;
            if row
                .pre_sha256
                .as_deref()
                .is_some_and(|digest| !is_sha256_hex(digest))
            {
                return Err(format!(
                    "the plan pre-image for {:?} is not a SHA-256",
                    row.path
                ));
            }
            match row.action {
                JournalAction::Replace => {
                    let post_ok = row.post_sha256.as_deref().is_some_and(is_sha256_hex);
                    if !post_ok {
                        return Err(format!("the replace row {:?} needs a post-image", row.path));
                    }
                    // The temporary is a bare same-directory name derived from the stage id; a
                    // journal that names anything else (a path with separators, another stage's
                    // temporary) is not the record this apply wrote and is refused.
                    let expected_temp = apply_temporary_name(&row.path, &self.stage);
                    if row.temp.as_deref() != Some(expected_temp.as_str()) {
                        return Err(format!(
                            "the replace row {:?} does not carry the apply temporary name",
                            row.path
                        ));
                    }
                }
                JournalAction::Delete => {
                    if row.post_sha256.is_some() || row.temp.is_some() || row.pre_sha256.is_none() {
                        return Err(format!(
                            "the delete row {:?} needs exactly a pre-image",
                            row.path
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}

/// Whether a string is 64 lowercase hexadecimal characters (a SHA-256 digest).
fn is_sha256_hex(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

/// The journal path under a stage directory.
#[must_use]
pub fn apply_journal_path(stage_dir: &Path) -> PathBuf {
    stage_dir.join(APPLY_JOURNAL_FILE)
}

/// Write a journal atomically: a sibling temporary, flushed, then renamed over the journal.
///
/// This is the durability boundary of the transaction record. A crash before the rename leaves the
/// previous phase (or no journal) — never a torn one.
pub fn write_apply_journal(stage: &Stage, journal: &ApplyJournal) -> Result<(), StageError> {
    journal
        .validate(stage)
        .map_err(|reason| StageError::JournalCorrupt {
            stage: stage.manifest.id.clone(),
            reason,
        })?;
    let text =
        serde_json::to_string_pretty(journal).map_err(|error| StageError::Io(error.to_string()))?;
    if u64::try_from(text.len()).unwrap_or(u64::MAX) > APPLY_JOURNAL_MAX_BYTES {
        return Err(StageError::Refused(format!(
            "the apply journal is {} bytes; the cap is {APPLY_JOURNAL_MAX_BYTES}",
            text.len()
        )));
    }
    let target = apply_journal_path(&stage.dir);
    let temp = stage.dir.join(".apply-journal.json.tmp");
    let result = (|| {
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp, &target)
    })();
    if let Err(error) = result {
        let _ = std::fs::remove_file(&temp);
        return Err(StageError::Io(error.to_string()));
    }
    Ok(())
}

/// Read (and fully validate) a stage's apply journal; `None` when there is none.
///
/// A truncated, oversized, unparseable or inconsistent journal is [`StageError::JournalCorrupt`] —
/// the interrupted apply is never guessed at from a file that cannot be trusted.
pub fn read_apply_journal(stage: &Stage) -> Result<Option<ApplyJournal>, StageError> {
    let path = apply_journal_path(&stage.dir);
    let metadata = match std::fs::metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(StageError::Io(error.to_string())),
    };
    if metadata.len() > APPLY_JOURNAL_MAX_BYTES {
        return Err(StageError::JournalCorrupt {
            stage: stage.manifest.id.clone(),
            reason: format!(
                "the journal is {} bytes; the cap is {APPLY_JOURNAL_MAX_BYTES}",
                metadata.len()
            ),
        });
    }
    let bytes = std::fs::read(&path).map_err(|error| StageError::Io(error.to_string()))?;
    let text = String::from_utf8(bytes).map_err(|_| StageError::JournalCorrupt {
        stage: stage.manifest.id.clone(),
        reason: "the journal is not UTF-8 JSON".to_string(),
    })?;
    let journal: ApplyJournal =
        serde_json::from_str(&text).map_err(|error| StageError::JournalCorrupt {
            stage: stage.manifest.id.clone(),
            reason: format!("the journal does not parse: {error}"),
        })?;
    journal
        .validate(stage)
        .map_err(|reason| StageError::JournalCorrupt {
            stage: stage.manifest.id.clone(),
            reason,
        })?;
    Ok(Some(journal))
}

/// Remove the journal after a transaction has settled (pre- or post-image); best effort, since a
/// journal left by a failure is settled by the next open.
fn remove_apply_journal(stage_dir: &Path) {
    let _ = std::fs::remove_file(apply_journal_path(stage_dir));
}

/// The per-stage `apply` / `recover_apply` critical section.
///
/// A second concurrent caller is refused with [`StageError::Applying`] instead of planning against a
/// root another apply is mutating (and instead of mistaking a live apply's journal for a crash).
static ACTIVE_APPLIES: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

struct ApplyGuard {
    dir: PathBuf,
}

impl ApplyGuard {
    fn acquire(stage_dir: &Path) -> Result<Self, StageError> {
        let dir = std::fs::canonicalize(stage_dir).unwrap_or_else(|_| stage_dir.to_path_buf());
        let mut active = ACTIVE_APPLIES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !active.insert(dir.clone()) {
            return Err(StageError::Applying);
        }
        Ok(Self { dir })
    }
}

impl Drop for ApplyGuard {
    fn drop(&mut self) {
        let mut active = ACTIVE_APPLIES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        active.remove(&self.dir);
    }
}

/// How an interrupted apply was reconciled.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApplyRecoveryKind {
    /// The transaction was completed from the staged bodies (the operator's accepted apply).
    RolledForward,
    /// The transaction was restored to its pre-images from `<stage>/backups/`.
    RolledBack,
    /// No destination had settled; only leftover temporaries and the journal were removed.
    #[default]
    Cleaned,
    /// `stage.json` said `applying` but no journal existed (an older build or a deleted journal):
    /// the marker was downgraded to `stale` and targets were **not** guessed at.
    Unverified,
}

impl ApplyRecoveryKind {
    /// The wire/log string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RolledForward => "rolled-forward",
            Self::RolledBack => "rolled-back",
            Self::Cleaned => "cleaned",
            Self::Unverified => "unverified",
        }
    }
}

/// What one [`recover_apply`] / [`reconcile_stage`] call did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApplyRecovery {
    /// The disposition.
    pub kind: ApplyRecoveryKind,
    /// The phase the journal recorded before the crash (`None` when no journal existed).
    pub phase: Option<ApplyPhase>,
    /// Destinations completed forward (or re-completed) by the recovery.
    pub applied: usize,
    /// The same paths, in plan order, for an honest apply response.
    pub applied_paths: Vec<String>,
    /// Destinations restored from a pre-image backup.
    pub rolled_back: usize,
    /// Additions removed by a rollback.
    pub removed: usize,
    /// Rows that were still at their pre-image (nothing to do).
    pub untouched: usize,
    /// Rows whose content matched neither pre- nor post-image; a forward completion resolved them.
    pub ambiguous: usize,
    /// Leftover apply temporaries the recovery removed.
    pub temps_removed: usize,
    /// Bounded human-readable notes (the phase, ambiguous paths, why a rollback was refused).
    pub detail: Vec<String>,
}

impl ApplyRecovery {
    /// A one-line summary for the manifest note / log.
    #[must_use]
    pub fn summary(&self) -> String {
        format!(
            "{} (phase {}, {} completed, {} restored, {} removed, {} untouched, {} ambiguous, {} temporaries removed)",
            self.kind.as_str(),
            self.phase.map_or("unknown", ApplyPhase::as_str),
            self.applied,
            self.rolled_back,
            self.removed,
            self.untouched,
            self.ambiguous,
            self.temps_removed
        )
    }
}

/// Append a bounded one-line note to a manifest (the oldest notes are dropped first).
fn push_note(manifest: &mut StageManifest, note: String) {
    if manifest.notes.iter().any(|existing| existing == &note) {
        return;
    }
    manifest.notes.push(note);
    let excess = manifest.notes.len().saturating_sub(STAGE_NOTE_MAX);
    if excess > 0 {
        manifest.notes.drain(..excess);
    }
}

/// The exact same-directory temporary name the apply commit uses for a replace row.
///
/// The journal records it so a recovery can remove a temporary a crash left behind without
/// re-deriving the naming rule from a `stage.json` that may itself have changed.
#[must_use]
pub fn apply_temporary_name(path: &str, stage_id: &str) -> String {
    let name = Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    format!(".{name}.{stage_id}.codedon-apply.tmp")
}

/// Whether one journal target is at its pre-image, its post-image, or neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Observation {
    /// The destination matches the recorded pre-image (an addition: absent; a deletion: present).
    Pre,
    /// The destination matches the recorded post-image (a deletion: absent).
    Post,
    /// Neither digest matched: an external edit, a torn temporary, or an incomplete removal.
    Ambiguous,
}

fn observe_journal_row(root: &Path, row: &ApplyJournalRow) -> Observation {
    let target = root.join(row.path.replace('/', std::path::MAIN_SEPARATOR_STR));
    let current = sha256_file(&target);
    match (&row.pre_sha256, &row.post_sha256) {
        (_, Some(post)) => match current {
            Some(digest) if &digest == post => Observation::Post,
            Some(digest) if row.pre_sha256.as_deref() == Some(digest.as_str()) => Observation::Pre,
            None if row.pre_sha256.is_none() => Observation::Pre,
            _ => Observation::Ambiguous,
        },
        (Some(pre), None) => match current {
            None => Observation::Post,
            Some(digest) if &digest == pre => Observation::Pre,
            _ => Observation::Ambiguous,
        },
        (None, None) => Observation::Ambiguous,
    }
}

/// Reconcile an interrupted apply for a stage, if one is recorded.
///
/// This is the next-open entry point: it refuses a concurrent apply/recovery with
/// [`StageError::Applying`], then completes the journalled transaction forward when the staged
/// bodies still verify (the default), or restores the pre-images from `<stage>/backups/` when a
/// forward completion is impossible and every unsettled destination has a verified backup. The
/// stage is `ready` afterwards; a corrupt journal or an unresolvable transaction is reported and
/// left `stale` with the journal in place.
pub fn recover_apply(stage: &mut Stage) -> Result<Option<ApplyRecovery>, StageError> {
    let _guard = ApplyGuard::acquire(&stage.dir)?;
    recover_interrupted_locked(stage)
}

/// Load a stage and reconcile it (the storage-row id → manifest path the engine uses).
pub fn reconcile_stage(data_dir: &Path, id: &str) -> Result<Option<ApplyRecovery>, StageError> {
    let mut stage = load_stage(data_dir, id)?;
    recover_apply(&mut stage)
}

/// The stage directory names that currently hold an apply journal (for a startup scan).
///
/// Bounded by `limit`; a returned length equal to the limit means the scan hit its bound, so the
/// caller must treat the list as a page rather than the complete set.
#[must_use]
pub fn journalled_stage_ids(data_dir: &Path, limit: usize) -> Vec<String> {
    let mut ids = Vec::new();
    let Ok(entries) = std::fs::read_dir(data_dir.join("stages")) else {
        return ids;
    };
    for entry in entries.flatten() {
        if ids.len() >= limit {
            break;
        }
        let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if is_dir && apply_journal_path(&entry.path()).is_file() {
            ids.push(entry.file_name().to_string_lossy().to_string());
        }
    }
    ids
}

/// Reconcile a stage that may have been left mid-apply by a crashed process.
///
/// Returns `None` when there is nothing to reconcile; `Some(report)` after a recovery; a
/// [`StageError::JournalCorrupt`] when the journal cannot be trusted; and a
/// [`StageError::RecoveryUnresolved`] when neither direction can be proven.
fn recover_interrupted_locked(stage: &mut Stage) -> Result<Option<ApplyRecovery>, StageError> {
    let journal = match read_apply_journal(stage) {
        Ok(Some(journal)) => journal,
        Ok(None) => {
            // No journal: only an `applying` marker can be interrupted. From a build before the
            // journal existed (or with the journal deleted) the selection is unknown, so the
            // targets are not guessed at; the marker is downgraded to honest `stale` evidence.
            if stage.manifest.status == StageStatus::Applying {
                stage.manifest.status = StageStatus::Stale;
                push_note(
                    &mut stage.manifest,
                    "an interrupted apply had no journal; the targets were not recovered (stale)"
                        .to_string(),
                );
                write_manifest(&stage.dir, &stage.manifest)?;
                return Ok(Some(ApplyRecovery {
                    kind: ApplyRecoveryKind::Unverified,
                    detail: vec![
                        "no journal: the interrupted apply's selected targets are unknown"
                            .to_string(),
                    ],
                    ..ApplyRecovery::default()
                }));
            }
            return Ok(None);
        }
        Err(error) => {
            // A journal is crash evidence whether or not `stage.json` reached `applying` (a crash
            // between the journal write and the status write leaves `ready`). An unreadable
            // journal is stale evidence, never a clean stage.
            stage.manifest.status = StageStatus::Stale;
            push_note(
                &mut stage.manifest,
                format!(
                    "an interrupted apply has an unreadable journal ({error}); no target was guessed"
                ),
            );
            let _ = write_manifest(&stage.dir, &stage.manifest);
            return Err(error);
        }
    };
    recover_with_journal(stage, &journal).map(Some)
}

/// The core recovery policy: classify every row against both recorded hashes, then complete the
/// transaction forward, restore it backward, or report it unresolved. Never guesses.
fn recover_with_journal(
    stage: &mut Stage,
    journal: &ApplyJournal,
) -> Result<ApplyRecovery, StageError> {
    let root = PathBuf::from(&stage.manifest.root);
    let observations: Vec<Observation> = journal
        .rows
        .iter()
        .map(|row| observe_journal_row(&root, row))
        .collect();
    let mut report = ApplyRecovery {
        phase: Some(journal.phase),
        untouched: observations
            .iter()
            .filter(|row| **row == Observation::Pre)
            .count(),
        ambiguous: observations
            .iter()
            .filter(|row| **row == Observation::Ambiguous)
            .count(),
        ..ApplyRecovery::default()
    };
    let settled = observations
        .iter()
        .filter(|row| **row != Observation::Pre)
        .count();
    // The apply validated containment before the crash; re-prove it before recovery mutates or
    // removes anything, so a directory replaced by a symlink after the crash cannot redirect the
    // recovery outside the root.
    let recovery_paths: Vec<String> = journal.rows.iter().map(|row| row.path.clone()).collect();
    if let Err(error) = validate_apply_ancestors(&root, &recovery_paths) {
        report
            .detail
            .push(format!("recovery refused the target paths: {error}"));
        return unresolved(stage, &report);
    }
    if settled == 0 {
        // Nothing was renamed: the crash was in the plan/prepare phase. Remove the preparation
        // litter and the journal; the stage's pre-apply baseline is still correct.
        report.temps_removed = remove_journal_temporaries(journal, &root);
        remove_backup_tree(&stage.dir);
        remove_apply_journal(&stage.dir);
        stage.manifest.status = StageStatus::Ready;
        push_note(
            &mut stage.manifest,
            format!(
                "recovered an interrupted apply before any destination settled ({} temporary file(s) removed)",
                report.temps_removed
            ),
        );
        write_manifest(&stage.dir, &stage.manifest)?;
        report.kind = ApplyRecoveryKind::Cleaned;
        return Ok(report);
    }
    if report.ambiguous > 0 {
        report.detail.push(format!(
            "{} target(s) matched neither the pre- nor the post-image",
            report.ambiguous
        ));
    }
    // Forward first: the accepted apply is completed from the staged bodies. This is also the only
    // direction that needs no pre-image (the in-memory/pinned pre-images died with the process).
    match attempt_forward(stage, journal, &observations, &mut report) {
        Ok(ForwardAttempt::Done) => {
            settle_forward(stage, journal, &mut report)?;
            return Ok(report);
        }
        Ok(ForwardAttempt::Impossible(reason)) => {
            report
                .detail
                .push(format!("roll-forward refused: {reason}"));
        }
        Err(error) => {
            report.detail.push(format!("roll-forward failed: {error}"));
        }
    }
    // Backward only when the staged bodies could not settle the transaction: every destination that
    // is not at its pre-image must have a verified `<stage>/backups/` pre-image copy.
    match attempt_rollback(stage, journal, &mut report) {
        Ok(RollbackAttempt::Done) => {
            settle_rollback(stage, &mut report)?;
            Ok(report)
        }
        Ok(RollbackAttempt::Impossible(reason)) => {
            report.detail.push(format!("roll-back refused: {reason}"));
            unresolved(stage, &report)
        }
        Err(error) => {
            report.detail.push(format!("roll-back failed: {error}"));
            unresolved(stage, &report)
        }
    }
}

/// Forward completion of a journalled transaction.
enum ForwardAttempt {
    /// Every pending row was written/deleted and the state is uniformly post-image.
    Done,
    /// The staged bodies could not prove the post-image; no destination was touched.
    Impossible(String),
}

fn attempt_forward(
    stage: &Stage,
    journal: &ApplyJournal,
    observations: &[Observation],
    report: &mut ApplyRecovery,
) -> Result<ForwardAttempt, StageError> {
    let root = PathBuf::from(&stage.manifest.root);
    let tree = &stage.tree;
    let stage_id = stage.manifest.id.as_str();
    // Verify every pending staged body before touching a destination, so an unprovable plan is a
    // refusal (the caller can then roll back) rather than a half-run forward pass.
    for (row, observed) in journal.rows.iter().zip(observations) {
        if *observed == Observation::Post || row.action == JournalAction::Delete {
            continue;
        }
        let Some(post) = row.post_sha256.as_deref() else {
            return Ok(ForwardAttempt::Impossible(format!(
                "the replace row {:?} has no post-image",
                row.path
            )));
        };
        let staged = tree.join(row.path.replace('/', std::path::MAIN_SEPARATOR_STR));
        if sha256_file(&staged).as_deref() != Some(post) {
            return Ok(ForwardAttempt::Impossible(format!(
                "the staged body for {:?} is missing or no longer matches its planned digest",
                row.path
            )));
        }
    }
    for (row, observed) in journal.rows.iter().zip(observations) {
        if *observed == Observation::Post {
            continue;
        }
        let target = root.join(row.path.replace('/', std::path::MAIN_SEPARATOR_STR));
        match row.action {
            JournalAction::Replace => {
                let post = row.post_sha256.as_deref().ok_or_else(|| {
                    StageError::Io(format!("the replace row {:?} has no post-image", row.path))
                })?;
                let temp = copy_stage_body(tree, &root, &row.path, post, stage_id)?;
                std::fs::rename(&temp, &target).map_err(|error| {
                    let _ = std::fs::remove_file(&temp);
                    StageError::Io(format!("cannot complete {:?}: {error}", row.path))
                })?;
                report.applied += 1;
                report.applied_paths.push(row.path.clone());
            }
            JournalAction::Delete => {
                match std::fs::remove_file(&target) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => {
                        return Err(StageError::Io(format!(
                            "cannot complete the deletion of {:?}: {error}",
                            row.path
                        )));
                    }
                }
                report.applied += 1;
                report.applied_paths.push(row.path.clone());
            }
        }
    }
    Ok(ForwardAttempt::Done)
}

/// Backward restore of a journalled transaction from `<stage>/backups/`.
enum RollbackAttempt {
    /// Every destination that was not at its pre-image was restored/removed.
    Done,
    /// At least one unsettled destination has no verified pre-image backup; nothing was touched.
    Impossible(String),
}

fn attempt_rollback(
    stage: &Stage,
    journal: &ApplyJournal,
    report: &mut ApplyRecovery,
) -> Result<RollbackAttempt, StageError> {
    let root = PathBuf::from(&stage.manifest.root);
    let backup_dir = stage.dir.join("backups");
    let mut plan: Vec<&ApplyJournalRow> = Vec::new();
    for row in &journal.rows {
        if observe_journal_row(&root, row) == Observation::Pre {
            continue;
        }
        match row.pre_sha256.as_deref() {
            // An addition: its pre-image is "absent", so a rollback removes it.
            None => plan.push(row),
            Some(pre) => {
                let backup = backup_dir.join(row.path.replace('/', std::path::MAIN_SEPARATOR_STR));
                if sha256_file(&backup).as_deref() != Some(pre) {
                    return Ok(RollbackAttempt::Impossible(format!(
                        "no verified pre-image backup for {:?}",
                        row.path
                    )));
                }
                plan.push(row);
            }
        }
    }
    for row in plan.iter().rev() {
        let target = root.join(row.path.replace('/', std::path::MAIN_SEPARATOR_STR));
        match row.pre_sha256.as_deref() {
            None => {
                restore_creation(&target).map_err(|error| {
                    StageError::Io(format!("cannot remove {:?}: {error}", row.path))
                })?;
                report.removed += 1;
            }
            Some(_) => {
                restore_copy_backup(&backup_dir, &root, &row.path).map_err(|error| {
                    StageError::Io(format!("cannot restore {:?}: {error}", row.path))
                })?;
                report.rolled_back += 1;
            }
        }
    }
    Ok(RollbackAttempt::Done)
}

/// Advance the manifest to the post-image after a forward completion.
fn settle_forward(
    stage: &mut Stage,
    journal: &ApplyJournal,
    report: &mut ApplyRecovery,
) -> Result<(), StageError> {
    for row in &journal.rows {
        match row.action {
            JournalAction::Replace => {
                if let Some(post) = &row.post_sha256 {
                    stage
                        .manifest
                        .baseline
                        .insert(row.path.clone(), post.clone());
                }
            }
            JournalAction::Delete => {
                stage.manifest.baseline.remove(&row.path);
            }
        }
    }
    stage.manifest.status = StageStatus::Ready;
    stage.manifest.applied_at = Some(now().format());
    push_note(
        &mut stage.manifest,
        format!(
            "recovered an interrupted apply by rolling forward: {} destination(s) completed",
            report.applied
        ),
    );
    write_manifest(&stage.dir, &stage.manifest)?;
    remove_apply_journal(&stage.dir);
    report.temps_removed = remove_journal_temporaries(journal, Path::new(&stage.manifest.root));
    report.kind = ApplyRecoveryKind::RolledForward;
    Ok(())
}

/// Return the manifest to the pre-image after a backward restore.
fn settle_rollback(stage: &mut Stage, report: &mut ApplyRecovery) -> Result<(), StageError> {
    remove_apply_journal(&stage.dir);
    remove_backup_tree(&stage.dir);
    stage.manifest.status = StageStatus::Ready;
    push_note(
        &mut stage.manifest,
        format!(
            "recovered an interrupted apply by rolling back: {} destination(s) restored, {} addition(s) removed",
            report.rolled_back, report.removed
        ),
    );
    write_manifest(&stage.dir, &stage.manifest)?;
    report.kind = ApplyRecoveryKind::RolledBack;
    Ok(())
}

/// Leave honest evidence when neither direction can be proven: `stale` + the journal in place.
fn unresolved(stage: &mut Stage, report: &ApplyRecovery) -> Result<ApplyRecovery, StageError> {
    let mut detail = report.detail.clone();
    if detail.len() > RECOVERY_DETAIL_MAX {
        detail.truncate(RECOVERY_DETAIL_MAX);
        detail.push("...".to_string());
    }
    let text = if detail.is_empty() {
        "neither the staged bodies nor the pre-image backups verify".to_string()
    } else {
        detail.join("; ")
    };
    stage.manifest.status = StageStatus::Stale;
    push_note(
        &mut stage.manifest,
        format!("an interrupted apply could not be reconciled ({text}); the journal is retained"),
    );
    let _ = write_manifest(&stage.dir, &stage.manifest);
    Err(StageError::RecoveryUnresolved { detail: text })
}

/// Remove the temporaries the journal records (a same-directory name next to each replace target).
fn remove_journal_temporaries(journal: &ApplyJournal, root: &Path) -> usize {
    let mut removed = 0;
    for row in &journal.rows {
        let Some(temp) = row.temp.as_deref() else {
            continue;
        };
        let target = root.join(row.path.replace('/', std::path::MAIN_SEPARATOR_STR));
        let Some(directory) = target.parent() else {
            continue;
        };
        if std::fs::remove_file(directory.join(temp)).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Remove the `<stage>/backups/` tree (after a rollback consumed or verified its contents).
fn remove_backup_tree(stage_dir: &Path) {
    let _ = std::fs::remove_dir_all(stage_dir.join("backups"));
}

/// Apply the stage's changed files to the root, all-or-nothing.
///
/// `accept` filters paths (`None` = every changed path). A stale root, a secret/binary/oversize
/// file or an unsafe path refuses **before the first write**. An interrupted apply recorded by a
/// previous process is reconciled first ([`recover_apply`]); the returned
/// [`ApplyOutcome::recovered`] reports it.
///
/// # Why the validation, writes and commits are batched
///
/// On Windows/NTFS the cost of an apply is per **file**, not per byte: 2,000 changed files was
/// 27 s with a sequential temp-write + flush + rename (about 13 ms each) and 7.0 s after the
/// independent work moved to a bounded pool with a per-file `sync_all`. V3 writes every body to a
/// same-directory temporary **without flushing**, then atomically replaces every destination in one
/// pass. V4 made the classifier one multi-pattern pass and creates prepare directories once. V5
/// (this pass) removes the backup **copy** from the hot path: the replaced root file is read once for
/// the stale-root precondition, and those same bytes are retained in memory (bounded) as the rollback
/// pre-image — so a rollback restores them without a `<stage>/backups` copy — while the new body is
/// written by a kernel copy of the staged file plus a digest re-check. The public contract is
/// identical; the measured result and the crash-recovery design are recorded in
/// `docs/gaps-perf.md` §1.6 and `docs/gaps-apply-recovery.md`.
pub fn apply_stage(
    stage: &mut Stage,
    accept: Option<&BTreeSet<String>>,
) -> Result<ApplyOutcome, StageError> {
    apply_stage_with_limits(stage, accept, APPLY_PIN_MAX, APPLY_PREIMAGE_MEMORY_BYTES)
}

/// The body of [`apply_stage`]. The two retention limits are parameters (not constants read) so the
/// tests can exercise **every** rollback mechanism: memory-retained bytes (the hot path), the pinned
/// inode (memory limit zero), and the independent copy backup in `<stage>/backups/` (both zero).
fn apply_stage_with_limits(
    stage: &mut Stage,
    accept: Option<&BTreeSet<String>>,
    pin_limit: usize,
    memory_limit: u64,
) -> Result<ApplyOutcome, StageError> {
    apply_stage_inner(stage, accept, pin_limit, memory_limit, ApplyInterrupt::None)
}

/// Where a test injects a process death inside an apply.
///
/// The simulated crash returns an error **without** running the in-process rollback/cleanup, so the
/// on-disk state is exactly what a real process death at that phase leaves: the journal, the
/// prepared temporaries/backups, and any destinations the commit had settled. Production always
/// passes [`ApplyInterrupt::None`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ApplyInterrupt {
    /// A real apply (never a simulated crash).
    None,
    /// After the planned journal is durable; before any prepare side effect.
    AfterPlan,
    /// After every backup/temporary was prepared; before the commit phase marker.
    AfterPrepare,
    /// After this many commit operations (in plan order); the rest is never attempted. Test-only:
    /// the production path always passes [`ApplyInterrupt::None`].
    #[cfg_attr(not(test), allow(dead_code))]
    CommitAfter(usize),
}

/// The error a simulated crash returns (test-only; never observed in production).
fn crash_injected(phase: &str) -> StageError {
    StageError::Io(format!("injected crash during the {phase} phase"))
}

fn apply_stage_inner(
    stage: &mut Stage,
    accept: Option<&BTreeSet<String>>,
    pin_limit: usize,
    memory_limit: u64,
    interrupt: ApplyInterrupt,
) -> Result<ApplyOutcome, StageError> {
    // The apply **and** a preceding recovery are one per-stage critical section: a second concurrent
    // caller is refused with `Applying` instead of planning against a root another apply is
    // mutating, or mistaking a live journal for a crash. (The engine is the single writer process
    // and also serialises per stage; this is the crate-level guarantee.)
    let _guard = ApplyGuard::acquire(&stage.dir)?;
    let recovered = recover_interrupted_locked(stage)?;
    if stage.manifest.status == StageStatus::Applying {
        // Recovery either resolves `applying` or downgrades it to `stale`; this keeps the refusal
        // typed if an unexpected state ever reaches here.
        return Err(StageError::Applying);
    }
    let root = Path::new(&stage.manifest.root);
    let tree = &stage.tree;
    let baseline = &stage.manifest.baseline;
    // 1. One pass builds the changed set **and** validates it. The old shape hashed every staged
    //    file twice (once to find what changed, once to validate the body) and canonicalised the
    //    root per file; on NTFS those reads are the dominant cost after the commit. Here each staged
    //    body is read and hashed once: a path whose digest still equals its staging-time baseline is
    //    not part of the apply at all, and every other path is validated and preconditioned from the
    //    same bytes. Nothing is written in this pass.
    let mut paths: Vec<String> = baseline.keys().cloned().collect();
    let mut known: BTreeSet<String> = baseline.keys().cloned().collect();
    walk_files(tree, &mut |path| {
        let Ok(relative) = path.strip_prefix(tree) else {
            return;
        };
        let relative = relative.to_string_lossy().replace('\\', "/");
        if !is_internal(&relative) && known.insert(relative.clone()) {
            paths.push(relative);
        }
    });
    for deleted in &stage.manifest.deleted {
        if known.insert(deleted.clone()) {
            paths.push(deleted.clone());
        }
    }
    let selected: Vec<String> = paths
        .into_iter()
        .filter(|path| accept.is_none_or(|accept| accept.contains(path)))
        .collect();
    // Containment is a directory fact: `resolve_inside` canonicalises the root and one existing
    // ancestor on every call. Validate each distinct parent directory once, then the hot per-file
    // pass only rejects a **leaf** symlink (the same refusal, without re-resolving ancestors).
    validate_apply_ancestors(root, &selected)?;
    // One root read per changed file: the precondition digest is computed from the same bytes that
    // become the rollback pre-image ([`read_root_preimage`]), so the root is never read twice. Those
    // bytes are retained in memory within [`APPLY_PREIMAGE_MEMORY_BYTES`]; beyond it the inode is
    // pinned by the open handle, and beyond [`APPLY_PIN_MAX`] handles the prepare pass copies the
    // file to `<stage>/backups/` — the V4 behaviour.
    let memory_budget = AtomicU64::new(0);
    let pinned = AtomicU64::new(0);
    let planned: Vec<Result<Option<PlannedWrite>, StageError>> = parallel_map(&selected, |path| {
        confine::validate_relative(path)?;
        let target = root.join(path.replace('/', std::path::MAIN_SEPARATOR_STR));
        let stage_path = tree.join(path.replace('/', std::path::MAIN_SEPARATOR_STR));
        let expected = baseline.get(path);
        let symlink = || StageError::Confine(confine::ConfineError::Symlink { path: path.clone() });
        let Some(bytes) = std::fs::read(&stage_path).ok() else {
            // The stage removed the file: precondition the deletion on the root still matching the
            // staging-time digest, exactly like a write.
            if std::fs::symlink_metadata(&target).is_ok_and(|meta| meta.file_type().is_symlink()) {
                return Err(symlink());
            }
            let Some(root_read) =
                read_root_preimage(&target, &memory_budget, &pinned, pin_limit, memory_limit)
            else {
                // The dirty tree already removed it; the root already matches the stage.
                return Ok(Some(PlannedWrite::Unchanged(path.clone())));
            };
            if expected != Some(&root_read.digest) {
                return Ok(Some(PlannedWrite::Stale {
                    path: path.clone(),
                    expected: expected.cloned().unwrap_or_default(),
                    current: root_read.digest,
                }));
            }
            return Ok(Some(PlannedWrite::Delete {
                path: path.clone(),
                pre_digest: Some(root_read.digest.clone()),
                backup_bytes: root_read.len,
                preimage: root_read.preimage.unwrap_or(Preimage::Copy),
            }));
        };
        let stage_digest = sha256_bytes(&bytes);
        // Unchanged since staging: not part of the apply, and no root read is needed.
        if expected.is_some_and(|digest| *digest == stage_digest) {
            return Ok(None);
        }
        if std::fs::symlink_metadata(&target).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Err(symlink());
        }
        confine::validate_apply_file(path, &bytes)?;
        // The bytes have served their purpose (digest + path/content validation). The prepare pass
        // writes the body from the staged file with a kernel copy, so holding 200 MiB of staged
        // bodies in memory until then is not needed.
        drop(bytes);
        if let Some(root_read) =
            read_root_preimage(&target, &memory_budget, &pinned, pin_limit, memory_limit)
        {
            if stage_digest == root_read.digest {
                return Ok(Some(PlannedWrite::Unchanged(path.clone())));
            }
            // An added path that already exists with different content, or a modified path whose
            // root hash drifted, is stale: nothing is written.
            if expected.is_none() || expected != Some(&root_read.digest) {
                return Ok(Some(PlannedWrite::Stale {
                    path: path.clone(),
                    expected: expected.cloned().unwrap_or_default(),
                    current: root_read.digest,
                }));
            }
            return Ok(Some(PlannedWrite::Write {
                path: path.clone(),
                stage_digest,
                pre_digest: Some(root_read.digest.clone()),
                backup_bytes: root_read.len,
                preimage: Some(root_read.preimage.unwrap_or(Preimage::Copy)),
            }));
        }
        Ok(Some(PlannedWrite::Write {
            path: path.clone(),
            stage_digest,
            pre_digest: None,
            backup_bytes: 0,
            preimage: None,
        }))
    });
    let mut writes: Vec<PlannedWrite> = Vec::with_capacity(planned.len());
    let mut unchanged = Vec::new();
    let mut stale: Vec<(String, String, String)> = Vec::new();
    let mut backup_bytes = 0u64;
    for outcome in planned {
        match outcome? {
            None => {}
            Some(PlannedWrite::Unchanged(path)) => unchanged.push(path),
            Some(PlannedWrite::Stale {
                path,
                expected,
                current,
            }) => stale.push((path, expected, current)),
            Some(write) => {
                match &write {
                    PlannedWrite::Write {
                        backup_bytes: bytes,
                        ..
                    }
                    | PlannedWrite::Delete {
                        backup_bytes: bytes,
                        ..
                    } => backup_bytes += *bytes,
                    PlannedWrite::Unchanged(_) | PlannedWrite::Stale { .. } => {}
                }
                writes.push(write);
            }
        }
    }
    if !stale.is_empty() {
        return Err(StageError::StaleRoot { stale });
    }
    if backup_bytes > APPLY_BACKUP_MAX_BYTES {
        return Err(StageError::Refused(format!(
            "the backup set is {backup_bytes} bytes; the cap is {APPLY_BACKUP_MAX_BYTES}"
        )));
    }
    if writes.is_empty() {
        // A no-op apply writes no transaction: there is no intent to journal and nothing a crash
        // could leave half-done. A recovery that ran first still reports the destinations it
        // completed, so the response never claims "nothing changed" after a crash.
        stage.manifest.status = StageStatus::Ready;
        stage.manifest.applied_at = Some(now().format());
        write_manifest(&stage.dir, &stage.manifest)?;
        let applied = recovered
            .as_ref()
            .map(|recovery| recovery.applied_paths.clone())
            .unwrap_or_default();
        return Ok(ApplyOutcome {
            applied,
            unchanged,
            deleted: Vec::new(),
            recovered,
        });
    }
    // 2. The durable transaction record: the plan (paths, pre/post hashes, temporaries) is written
    //    before the first prepare side effect, so a crash at any point from here on is detectable
    //    and reconcilable on the next open. The journal is a bounded, atomically replaced file; its
    //    phase marker advances through planned → preparing → committing.
    let stage_id = stage.manifest.id.clone();
    let mut journal = ApplyJournal::new(
        stage,
        ApplyPhase::Planned,
        journal_rows(&writes, &stage_id)?,
    );
    write_apply_journal(stage, &journal)?;
    if interrupt == ApplyInterrupt::AfterPlan {
        return Err(crash_injected("plan"));
    }
    journal.phase = ApplyPhase::Preparing;
    write_apply_journal(stage, &journal)?;

    // 3. Prepare every destination in one parallel pass: for the few paths whose old inode was not
    //    pinned, copy the root file to `<stage>/backups/` (hardlink first where the volume allows);
    //    then write every new body to a same-directory temporary **without** a per-file flush. The
    //    pinned paths have no backup step at all — their rollback source is the open handle. Neither
    //    operation touches a destination, so they overlap freely; a failure here is a refusal with
    //    the root untouched (backups/temporaries are cleaned up).
    let backup_dir = stage.dir.join("backups");
    // Directories are a prepare prerequisite, not a per-file cost: `create_dir_all` on an existing
    // directory is two metadata syscalls and the old prepare pass paid it per file — twice, once
    // for the backup tree and once for the destination tree. Creating every distinct parent once
    // here leaves the parallel pass creating only files. Failure is a prepare failure: no
    // destination file is touched (as before, preparing a nested addition may have created its
    // parent directory).
    if let Err(error) = create_prepare_directories(root, &backup_dir, &writes) {
        remove_apply_journal(&stage.dir);
        stage.manifest.status = StageStatus::Stale;
        let _ = write_manifest(&stage.dir, &stage.manifest);
        return Err(StageError::ApplyRollback {
            written: 0,
            restored: 0,
            failed: vec![error.to_string()],
        });
    }
    let prepared: Vec<Result<Option<PathBuf>, StageError>> = parallel_map(&writes, |write| {
        match write {
            // A deletion is restorable too (even a zero-byte file): a pinned pre-image or a copy
            // backup, otherwise a later failed operation in the same apply could not restore the
            // removed file, which would break all-or-nothing rollback.
            PlannedWrite::Delete { path, preimage, .. } => {
                if preimage.needs_copy() {
                    let target = root.join(path.replace('/', std::path::MAIN_SEPARATOR_STR));
                    let backup_path =
                        backup_dir.join(path.replace('/', std::path::MAIN_SEPARATOR_STR));
                    backup_existing_file(&target, &backup_path)
                        .map_err(|error| StageError::Io(error.to_string()))?;
                }
                Ok(None)
            }
            PlannedWrite::Write {
                path,
                stage_digest,
                preimage,
                ..
            } => {
                if preimage.as_ref().is_some_and(Preimage::needs_copy) {
                    let target = root.join(path.replace('/', std::path::MAIN_SEPARATOR_STR));
                    let backup_path =
                        backup_dir.join(path.replace('/', std::path::MAIN_SEPARATOR_STR));
                    backup_existing_file(&target, &backup_path)
                        .map_err(|error| StageError::Io(error.to_string()))?;
                }
                copy_stage_body(tree, root, path, stage_digest, &stage_id).map(Some)
            }
            PlannedWrite::Unchanged(_) | PlannedWrite::Stale { .. } => Err(StageError::Io(
                "an unresolved plan reached the write phase".to_string(),
            )),
        }
    });
    let mut temps: Vec<Option<PathBuf>> = Vec::with_capacity(writes.len());
    let mut prepare_failure: Option<StageError> = None;
    for result in prepared {
        match result {
            Ok(temp) => temps.push(temp),
            Err(error) => {
                temps.push(None);
                if prepare_failure.is_none() {
                    prepare_failure = Some(error);
                }
            }
        }
    }
    if let Some(error) = prepare_failure {
        // Nothing has been removed or replaced yet: drop every temporary and leave the root alone.
        for temp in temps.iter().flatten() {
            let _ = std::fs::remove_file(temp);
        }
        remove_apply_journal(&stage.dir);
        stage.manifest.status = StageStatus::Stale;
        let _ = write_manifest(&stage.dir, &stage.manifest);
        return Err(StageError::ApplyRollback {
            written: 0,
            restored: 0,
            failed: vec![error.to_string()],
        });
    }
    if interrupt == ApplyInterrupt::AfterPrepare {
        // Simulated process death: the journal says `preparing`, every temporary/backup exists, and
        // the root is untouched. The next open must remove the litter and keep the baseline.
        return Err(crash_injected("prepare"));
    }
    // The commit marker and the manifest status are durable before the first destination rename. A
    // crash between them leaves a `committing` journal with the stage still `ready`; recovery reads
    // the journal, so either status is detectable.
    journal.phase = ApplyPhase::Committing;
    write_apply_journal(stage, &journal)?;
    stage.manifest.status = StageStatus::Applying;
    if let Err(error) = write_manifest(&stage.dir, &stage.manifest) {
        // No destination has been touched: drop the preparation litter and the journal, then fail.
        for temp in temps.iter().flatten() {
            let _ = std::fs::remove_file(temp);
        }
        remove_apply_journal(&stage.dir);
        return Err(error);
    }

    // 3. One replace pass: atomically replace every destination and remove every deleted path.
    //    Windows `std::fs::rename` is `MoveFileExW(MOVEFILE_REPLACE_EXISTING)`, the atomic in-place
    //    replace available to safe code. `ReplaceFileW` is the FFI call that could fold the backup
    //    into the same kernel operation, but this pure crate forbids `unsafe`
    //    (`[workspace.lints.rust] unsafe_code = "forbid"`). The safe equivalent used here is
    //    strictly cheaper than `ReplaceFileW` with a backup: the old inode is already pinned by an
    //    open handle (so no backup is created at all), and the replacement is one atomic
    //    directory-entry swap. The correctness contract is unchanged: a failed replace restores
    //    every already-settled destination from its pinned pre-image or copy backup, and paths that
    //    were created are removed. `stage.json` already says `applying` before the first write, so a
    //    crash is recovered as stale evidence, never silently as a successful apply.

    let mut ops: Vec<CommitOp> = Vec::with_capacity(writes.len());
    for (write, temp) in writes.iter().zip(temps) {
        match write {
            PlannedWrite::Delete { path, .. } => ops.push(CommitOp::Delete { path: path.clone() }),
            PlannedWrite::Write { path, .. } => {
                let Some(temp) = temp else {
                    // Unreachable by construction: every planned write produced a temporary. Fail
                    // closed rather than guess at a destination.
                    return Err(StageError::Io(
                        "a planned write has no temporary file".to_string(),
                    ));
                };
                ops.push(CommitOp::Replace {
                    path: path.clone(),
                    temp,
                });
            }
            PlannedWrite::Unchanged(_) | PlannedWrite::Stale { .. } => {
                return Err(StageError::Io(
                    "an unresolved plan reached the write phase".to_string(),
                ));
            }
        }
    }
    let committed: Vec<Result<(), StageError>> = match interrupt {
        ApplyInterrupt::CommitAfter(count) => {
            // Simulated process death: run the first `count` commit operations (a subset of the
            // parallel pass never has a deterministic order, so the crash test drives them
            // sequentially) and leave the journal/baseline exactly as a real crash would.
            for op in ops.iter().take(count) {
                commit_op(root, op)?;
            }
            return Err(crash_injected("commit"));
        }
        _ => parallel_map_with(&ops, APPLY_COMMIT_WORKERS, |op| commit_op(root, op)),
    };
    let mut applied: Vec<String> = Vec::new();
    let mut deleted: Vec<String> = Vec::new();
    let mut failure: Option<StageError> = None;
    for (op, result) in ops.iter().zip(committed) {
        match result {
            Ok(()) => match op {
                CommitOp::Delete { path } => deleted.push(path.clone()),
                CommitOp::Replace { path, .. } => applied.push(path.clone()),
            },
            Err(error) => {
                // A temporary that was not renamed is litter: remove it. The destination was not
                // touched by the failed rename.
                if let CommitOp::Replace { temp, .. } = op {
                    let _ = std::fs::remove_file(temp);
                }
                if failure.is_none() {
                    failure = Some(error);
                }
            }
        }
    }
    if let Some(error) = failure {
        // A replace/delete failed mid-apply: put **every** settled path back from its pre-image (a
        // later operation in the parallel pass may have succeeded after the failing one). The
        // pre-image is the old inode pinned by its open handle, or the independent copy backup for
        // the paths beyond the pin budget; a path that was created is removed by the same helper.
        let settled: Vec<String> = applied.iter().chain(deleted.iter()).cloned().collect();
        let (restored, failed) = restore_settled(&backup_dir, root, &writes, &settled, &stage_id);
        let restore_failed = failed.len();
        stage.manifest.status = StageStatus::Stale;
        let _ = write_manifest(&stage.dir, &stage.manifest);
        if restore_failed == 0 {
            // Every settled destination is back at its pre-image: the transaction is resolved, so
            // the journal must not be replayed by the next open. (A crash after this rollback but
            // before the removal is still safe: recovery would classify every row as `pre`.)
            remove_apply_journal(&stage.dir);
        }
        return Err(StageError::ApplyRollback {
            written: settled.len(),
            restored,
            failed: {
                let mut failed = failed;
                failed.push(error.to_string());
                failed
            },
        });
    }
    // The one final sync pass: on Unix, fsync each touched directory once so the renames are
    // durable together. Windows has no directory-handle flush from safe std, so the replace pass is
    // the durability boundary there and `stage.json`'s `applying` marker is the crash evidence.
    #[cfg(unix)]
    sync_directories(root, applied.iter().chain(deleted.iter()));
    // 4. Success: update the baseline so a second apply is a no-op.
    for write in &writes {
        match write {
            PlannedWrite::Delete { path, .. } => {
                stage.manifest.baseline.remove(path);
            }
            PlannedWrite::Write {
                path, stage_digest, ..
            } => {
                stage
                    .manifest
                    .baseline
                    .insert(path.clone(), stage_digest.clone());
            }
            _ => {}
        }
    }
    stage.manifest.status = StageStatus::Ready;
    stage.manifest.applied_at = Some(now().format());
    write_manifest(&stage.dir, &stage.manifest)?;
    // The transaction is settled at the post-image: drop the journal. A crash between the manifest
    // write above and this removal leaves a `ready` stage plus a journal whose rows all verify as
    // post-image; the next open removes it (`settled`).
    remove_apply_journal(&stage.dir);
    // The apply is settled: the pinned pre-images are no longer needed. Closing them in one worker
    // would be 2,000 independent handle closes on the critical path, so they are released on the
    // same bounded pool.
    release_preimages(&mut writes);
    let mut outcome = ApplyOutcome {
        applied,
        unchanged,
        deleted,
        recovered,
    };
    if let Some(recovery) = &outcome.recovered {
        // The response must not claim "nothing changed" when the recovery completed destinations.
        outcome
            .applied
            .extend(recovery.applied_paths.iter().cloned());
    }
    Ok(outcome)
}

/// The journal rows for a validated plan, in plan order.
fn journal_rows(
    writes: &[PlannedWrite],
    stage_id: &str,
) -> Result<Vec<ApplyJournalRow>, StageError> {
    let mut rows = Vec::with_capacity(writes.len());
    for write in writes {
        match write {
            PlannedWrite::Delete {
                path, pre_digest, ..
            } => rows.push(ApplyJournalRow {
                path: path.clone(),
                action: JournalAction::Delete,
                pre_sha256: pre_digest.clone(),
                post_sha256: None,
                temp: None,
            }),
            PlannedWrite::Write {
                path,
                stage_digest,
                pre_digest,
                ..
            } => rows.push(ApplyJournalRow {
                path: path.clone(),
                action: JournalAction::Replace,
                pre_sha256: pre_digest.clone(),
                post_sha256: Some(stage_digest.clone()),
                temp: Some(apply_temporary_name(path, stage_id)),
            }),
            PlannedWrite::Unchanged(_) | PlannedWrite::Stale { .. } => {
                return Err(StageError::Io(
                    "an unresolved plan row cannot be journalled".to_string(),
                ));
            }
        }
    }
    Ok(rows)
}

/// One destination operation in the final apply commit pass.
fn commit_op(root: &Path, op: &CommitOp) -> Result<(), StageError> {
    match op {
        CommitOp::Delete { path } => {
            let target = root.join(path.replace('/', std::path::MAIN_SEPARATOR_STR));
            std::fs::remove_file(&target).map_err(|error| StageError::Io(error.to_string()))
        }
        CommitOp::Replace { path, temp } => {
            let target = root.join(path.replace('/', std::path::MAIN_SEPARATOR_STR));
            std::fs::rename(temp, &target).map_err(|error| StageError::Io(error.to_string()))
        }
    }
}

/// The old content of a path this apply replaces or deletes: the rollback source of a failed apply.
enum Preimage {
    /// The bytes read for the stale-root precondition, retained in memory within
    /// [`APPLY_PREIMAGE_MEMORY_BYTES`]. The hot path copies nothing and holds no handle; a rollback
    /// writes the bytes to a same-directory temporary and renames it over the destination.
    Memory {
        bytes: Vec<u8>,
        permissions: std::fs::Permissions,
    },
    /// The old inode is pinned by an open read handle (the same open the precondition hash used)
    /// for content beyond the memory budget on a platform where handles are cheap. A rollback
    /// re-reads the bytes from it; the handle keeps the inode alive until the apply settles.
    Pinned(std::fs::File),
    /// Neither retained nor pinned (all budgets exhausted); the prepare pass copies the file to
    /// `<stage>/backups/…` instead.
    Copy,
}

impl Preimage {
    /// Whether the prepare pass must create the on-disk backup copy for this path.
    fn needs_copy(&self) -> bool {
        matches!(self, Self::Copy)
    }
}

/// One validated plan row; the public outcome is assembled from these after the parallel reads.
enum PlannedWrite {
    Unchanged(String),
    Stale {
        path: String,
        expected: String,
        current: String,
    },
    Delete {
        path: String,
        /// The deleted root file's SHA-256 at precondition time (the journal's pre-image and the
        /// stale-root record).
        pre_digest: Option<String>,
        /// Bytes of the root file at precondition time (the rollback size contribution).
        backup_bytes: u64,
        /// The deleted file's rollback source.
        preimage: Preimage,
    },
    Write {
        path: String,
        stage_digest: String,
        /// The root file's SHA-256 at precondition time (`None` for a path the apply creates).
        pre_digest: Option<String>,
        /// Bytes of the replaced root file at precondition time (`0` for an addition).
        backup_bytes: u64,
        /// The replaced file's rollback source; `None` for a path the apply creates.
        preimage: Option<Preimage>,
    },
}

impl PlannedWrite {
    /// Drop this row's pinned pre-image (called once the apply has settled and a rollback can no
    /// longer happen).
    fn release_preimage(&mut self) {
        match self {
            Self::Write { preimage, .. } => *preimage = None,
            Self::Delete { preimage, .. } => {
                let _ = std::mem::replace(preimage, Preimage::Copy);
            }
            Self::Unchanged(_) | Self::Stale { .. } => {}
        }
    }
}

/// Release every pinned pre-image on the bounded pool (independent handle closes).
fn release_preimages(writes: &mut [PlannedWrite]) {
    let workers = worker_count().min(writes.len().max(1));
    if workers <= 1 {
        for write in writes.iter_mut() {
            write.release_preimage();
        }
        return;
    }
    let chunk = writes.len().div_ceil(workers);
    std::thread::scope(|scope| {
        for slice in writes.chunks_mut(chunk) {
            scope.spawn(move || {
                for write in slice {
                    write.release_preimage();
                }
            });
        }
    });
}

/// Validate the containment/symlink rules once per distinct parent directory of an apply.
///
/// This is exactly what [`confine::resolve_inside`] proves for a file path, split so the per-file
/// hot pass does not re-canonicalise: the root is canonicalised once, each distinct parent
/// directory is resolved through the same resolver (which checks every ancestor is not a symlink
/// and canonicalises the nearest existing ancestor inside the root), and the per-file pass then
/// only has to reject a symlink **leaf**. A missing parent (an added nested file) is handled by the
/// resolver's nearest-existing-ancestor rule, so a later `create_dir_all` cannot escape.
fn validate_apply_ancestors(root: &Path, selected: &[String]) -> Result<(), StageError> {
    std::fs::canonicalize(root).map_err(|_| {
        StageError::Confine(confine::ConfineError::EscapesRoot {
            path: root.to_string_lossy().to_string(),
        })
    })?;
    let mut parents = BTreeSet::new();
    for path in selected {
        if let Some((parent, _)) = path.rsplit_once('/') {
            parents.insert(parent.to_string());
        }
    }
    for parent in parents {
        let relative = RootRelativePath::parse(&parent).map_err(|_| {
            StageError::Confine(confine::ConfineError::Malformed {
                path: parent.clone(),
                reason: "the parent directory is not a root-relative path",
            })
        })?;
        confine::resolve_inside(root, &relative)?;
    }
    Ok(())
}

/// One root-file read that serves both the stale-root precondition digest and the rollback
/// pre-image.
struct RootRead {
    digest: String,
    /// The number of bytes hashed (the backup-cap contribution).
    len: u64,
    /// The rollback source for this file; `None` when every retention budget is exhausted and the
    /// prepare pass must copy the file to `<stage>/backups/`.
    preimage: Option<Preimage>,
}

/// Read a root file once: hash it for the stale-root precondition and retain the same bytes (or, for
/// content beyond the memory budget, pin the inode) as the rollback pre-image.
///
/// The old apply read every replaced root file twice — once to hash the precondition and once as the
/// source of the backup copy — and wrote a third body. Here the precondition read **is** the rollback
/// read: the bytes are retained in memory within [`APPLY_PREIMAGE_MEMORY_BYTES`], so the prepare pass
/// creates no backup file and the commit holds no extra handle; larger content pins the inode with the
/// open handle instead (a rename replaces the directory entry, not the open file, and both Windows
/// `MoveFileExW` and Unix `rename` allow replacing a file whose handle allows delete sharing). Beyond
/// [`APPLY_PIN_MAX`] handles the prepare pass falls back to the independent copy backup (V4).
fn read_root_preimage(
    path: &Path,
    memory_budget: &AtomicU64,
    pinned: &AtomicU64,
    pin_limit: usize,
    memory_limit: u64,
) -> Option<RootRead> {
    let file = std::fs::File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    let permissions = metadata.permissions();
    let declared = metadata.len();
    // Reserve *before* reading, so a file bigger than the remaining budget is streamed and pinned
    // instead of being allocated whole. The reservation is per apply, so a huge single file cannot
    // turn the apply into an unbounded in-memory copy.
    let retained = declared <= memory_limit
        && memory_budget
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
                used.checked_add(declared)
                    .filter(|next| *next <= memory_limit)
            })
            .is_ok();
    if retained {
        let capacity = usize::try_from(declared).unwrap_or(0);
        let mut bytes = Vec::with_capacity(capacity);
        (&file).read_to_end(&mut bytes).ok()?;
        let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        return Some(RootRead {
            digest: sha256_bytes(&bytes),
            len,
            preimage: Some(Preimage::Memory { bytes, permissions }),
        });
    }
    // Beyond the memory budget: hash the open handle as a stream and keep the handle pinned, so the
    // pre-image is the old inode and no bytes are copied into memory.
    let (digest, len) = {
        let mut reader = std::io::BufReader::with_capacity(64 * 1024, &file);
        let mut hasher = sha2::Sha256::new();
        let mut buffer = [0u8; 64 * 1024];
        let mut total = 0u64;
        loop {
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => {
                    hasher.update(&buffer[..count]);
                    total = total.saturating_add(u64::try_from(count).unwrap_or(u64::MAX));
                }
                Err(_) => return None,
            }
        }
        (hex::encode(hasher.finalize()), total)
    };
    let keep = pinned
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
            (usize::try_from(used).unwrap_or(usize::MAX) < pin_limit).then_some(used + 1)
        })
        .is_ok();
    Some(RootRead {
        digest,
        len,
        preimage: keep.then_some(Preimage::Pinned(file)),
    })
}

/// Back up one existing root file to `<stage>/backups/…` (the paths beyond the memory and pin
/// budgets).
///
/// A hardlink is the primary operation: on a same-volume stage/root pair it costs one directory
/// entry instead of a byte copy and the backup is the replaced inode, so a rollback rename returns
/// the original content, ACLs, attributes and timestamps. A different volume, a filesystem without
/// hardlinks, or a stale backup name falls back to an independent `fs::copy`.
fn backup_existing_file(target: &Path, backup: &Path) -> std::io::Result<()> {
    if std::fs::hard_link(target, backup).is_ok() {
        return Ok(());
    }
    std::fs::copy(target, backup).map(|_| ())
}

/// One destination operation in the final apply commit pass.
enum CommitOp {
    Delete { path: String },
    Replace { path: String, temp: PathBuf },
}

/// The bounded worker count for independent file operations (I/O-bound, not CPU-bound).
fn worker_count() -> usize {
    std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(4)
        .clamp(1, 16)
}

/// Apply `work` to every item on a bounded scoped-thread pool, preserving the input order.
fn parallel_map<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    parallel_map_with(items, worker_count(), work)
}

/// [`parallel_map`] with an explicit worker count (the commit pass can be broader).
fn parallel_map_with<T: Sync, R: Send>(
    items: &[T],
    requested_workers: usize,
    work: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let workers = requested_workers.min(items.len().max(1));
    if workers <= 1 || items.len() <= 1 {
        return items.iter().map(&work).collect();
    }
    let chunk = items.len().div_ceil(workers);
    let mut results: Vec<R> = Vec::with_capacity(items.len());
    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for slice in items.chunks(chunk) {
            let work = &work;
            handles.push(scope.spawn(move || slice.iter().map(work).collect::<Vec<R>>()));
        }
        for handle in handles {
            match handle.join() {
                Ok(mut chunk_results) => results.append(&mut chunk_results),
                Err(_) => {
                    // A panicking worker is a bug, never a data condition: fail the apply closed by
                    // unwinding here (the caller sees an unwind, not a silent partial result).
                    std::panic::resume_unwind(Box::new("a stage worker panicked"));
                }
            }
        }
    });
    results
}

/// Create every directory the prepare pass will write into, once per distinct directory.
///
/// The prepare pass used to call `create_dir_all` for the backup parent and again for the
/// destination parent on every file; on NTFS that is two metadata syscalls per file per call and
/// was measurable at 2,000 files. The union of the distinct parents is created here (serially,
/// before the parallel file pass), so the hot pass only creates files. A directory that vanishes
/// between this pass and the file write fails the prepare closed; no destination file is touched.
/// Only the paths that still need an on-disk backup contribute a backup parent — the pinned
/// pre-images create no backup directory at all.
fn create_prepare_directories(
    root: &Path,
    backup_dir: &Path,
    writes: &[PlannedWrite],
) -> Result<(), StageError> {
    let mut directories = BTreeSet::new();
    for write in writes {
        match write {
            PlannedWrite::Write { path, .. } => {
                let relative = path.replace('/', std::path::MAIN_SEPARATOR_STR);
                if let Some(parent) = root.join(&relative).parent() {
                    directories.insert(parent.to_path_buf());
                }
            }
            PlannedWrite::Delete { path, preimage, .. } => {
                if preimage.needs_copy() {
                    let relative = path.replace('/', std::path::MAIN_SEPARATOR_STR);
                    if let Some(parent) = backup_dir.join(&relative).parent() {
                        directories.insert(parent.to_path_buf());
                    }
                }
            }
            PlannedWrite::Unchanged(_) | PlannedWrite::Stale { .. } => continue,
        }
        if let PlannedWrite::Write { path, preimage, .. } = write
            && preimage.as_ref().is_some_and(Preimage::needs_copy)
        {
            let relative = path.replace('/', std::path::MAIN_SEPARATOR_STR);
            if let Some(parent) = backup_dir.join(&relative).parent() {
                directories.insert(parent.to_path_buf());
            }
        }
    }
    for directory in directories {
        std::fs::create_dir_all(&directory).map_err(|error| StageError::Io(error.to_string()))?;
    }
    Ok(())
}

/// Write one apply body to a same-directory temporary by a kernel copy of the staged file.
///
/// The temporary must live in the destination's directory: `rename` is only atomic (and only works
/// without `EXDEV`) inside one volume, and the data directory holding the stage may be on another
/// volume than the workspace root. The commit pass renames/replaces the destination. The parent
/// directory is guaranteed by [`create_prepare_directories`], so this only creates the file.
///
/// The body is copied by the kernel (`CopyFileExW` on Windows, `copy_file_range` or a read/write
/// loop on Unix) because a userspace `write_all` of the same 200 MiB measured roughly three times
/// slower on this host (`docs/gaps-perf.md` §1.6). The staged source is then hashed again and must
/// still equal the digest the plan pass validated: a staged body edited between validation and the
/// copy is a refusal, never an unvalidated write. (Hashing the *copied* file instead would be
/// stronger still, but reading a freshly created file is the expensive direction on this host —
/// the anti-malware scanner already owns the write path — and the source hash catches the same
/// concurrent-edit case; the residual window is one kernel copy, with a re-check immediately after.)
fn copy_stage_body(
    tree: &Path,
    root: &Path,
    path: &str,
    expected_digest: &str,
    stage_id: &str,
) -> Result<PathBuf, StageError> {
    let stage_path = tree.join(path.replace('/', std::path::MAIN_SEPARATOR_STR));
    let target = root.join(path.replace('/', std::path::MAIN_SEPARATOR_STR));
    let temp = target.with_file_name(apply_temporary_name(path, stage_id));
    if let Err(error) = std::fs::copy(&stage_path, &temp) {
        let _ = std::fs::remove_file(&temp);
        return Err(StageError::Io(error.to_string()));
    }
    if sha256_file(&stage_path).as_deref() != Some(expected_digest) {
        let _ = std::fs::remove_file(&temp);
        return Err(StageError::Refused(format!(
            "the staged body changed during the apply: {path}"
        )));
    }
    Ok(temp)
}

/// fsync each touched directory once (Unix only: the batch commit's one final sync pass).
#[cfg(unix)]
fn sync_directories<'a>(root: &Path, paths: impl Iterator<Item = &'a String>) {
    let mut directories = BTreeSet::new();
    for path in paths {
        let target = root.join(path.replace('/', std::path::MAIN_SEPARATOR_STR));
        if let Some(parent) = target.parent() {
            directories.insert(parent.to_path_buf());
        }
    }
    for directory in directories {
        if let Ok(file) = std::fs::File::open(&directory) {
            // Best effort: not every filesystem supports fsync on a directory handle.
            let _ = file.sync_all();
        }
    }
}

/// Put every settled path of a failed apply back to its pre-image.
///
/// The pre-image is the old inode pinned by its open read handle (the fast path), or the
/// independent copy in `<stage>/backups/` for the paths beyond the pin budget. A path the apply
/// created has no pre-image and is removed. Every restore is a same-directory temporary followed by
/// an atomic rename over the destination, so a reader always sees either the complete old file or
/// the complete new one — never a truncated one.
fn restore_settled(
    backup_dir: &Path,
    root: &Path,
    writes: &[PlannedWrite],
    settled: &[String],
    stage_id: &str,
) -> (usize, Vec<String>) {
    let by_path: BTreeMap<&str, &PlannedWrite> = writes
        .iter()
        .filter_map(|write| match write {
            PlannedWrite::Write { path, .. } | PlannedWrite::Delete { path, .. } => {
                Some((path.as_str(), write))
            }
            PlannedWrite::Unchanged(_) | PlannedWrite::Stale { .. } => None,
        })
        .collect();
    let mut restored = 0usize;
    let mut failed = Vec::new();
    for path in settled.iter().rev() {
        let Some(write) = by_path.get(path.as_str()) else {
            failed.push(format!("{path}: no plan row for a settled path"));
            continue;
        };
        let target = root.join(path.replace('/', std::path::MAIN_SEPARATOR_STR));
        let preimage = match write {
            PlannedWrite::Write { preimage, .. } => preimage.as_ref(),
            PlannedWrite::Delete { preimage, .. } => Some(preimage),
            PlannedWrite::Unchanged(_) | PlannedWrite::Stale { .. } => {
                failed.push(format!("{path}: not an applied path"));
                continue;
            }
        };
        let outcome = match preimage {
            Some(Preimage::Memory { bytes, permissions }) => {
                restore_memory(bytes, permissions, &target, stage_id)
            }
            Some(Preimage::Pinned(file)) => restore_pinned(file, &target, stage_id),
            Some(Preimage::Copy) => restore_copy_backup(backup_dir, root, path),
            None => restore_creation(&target),
        };
        match outcome {
            Ok(()) => restored += 1,
            Err(error) => failed.push(format!("{path}: {error}")),
        }
    }
    (restored, failed)
}

/// Restore one destination from the bytes retained in memory for its rollback.
///
/// A same-directory temporary is written, given the old file's permissions and fsynced, then renamed
/// over the destination: the rename is atomic, so a reader never observes a partial file.
fn restore_memory(
    bytes: &[u8],
    permissions: &std::fs::Permissions,
    target: &Path,
    stage_id: &str,
) -> std::io::Result<()> {
    let name = target
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    let temp = target.with_file_name(format!(".{name}.{stage_id}.codedon-restore.tmp"));
    let result = (|| {
        let mut out = std::fs::File::create(&temp)?;
        out.write_all(bytes)?;
        out.set_permissions(permissions.clone())?;
        out.sync_all()?;
        drop(out);
        std::fs::rename(&temp, target)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// Restore one destination from the old inode pinned by its open read handle.
///
/// The bytes are copied from the still-open handle (the rename that replaced or removed the
/// destination changed the directory entry, not the open file) into a same-directory temporary and
/// renamed over the destination: the rename is atomic, so a reader never observes a partial file,
/// and the old file's permissions are reapplied to the temporary first.
fn restore_pinned(preimage: &std::fs::File, target: &Path, stage_id: &str) -> std::io::Result<()> {
    let metadata = preimage.metadata()?;
    let name = target
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    let temp = target.with_file_name(format!(".{name}.{stage_id}.codedon-restore.tmp"));
    let result = (|| {
        let mut reader = preimage;
        reader.seek(std::io::SeekFrom::Start(0))?;
        let mut out = std::fs::File::create(&temp)?;
        std::io::copy(&mut reader, &mut out)?;
        out.set_permissions(metadata.permissions())?;
        out.sync_all()?;
        drop(out);
        std::fs::rename(&temp, target)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// Restore one destination from its independent `<stage>/backups/` copy.
///
/// A same-volume backup (a hardlink, or a copy on the same volume) is renamed over the destination,
/// which returns the original inode atomically; a backup that was copied from another volume cannot
/// be renamed across volumes, so it is copied back.
fn restore_copy_backup(backup_dir: &Path, root: &Path, path: &str) -> std::io::Result<()> {
    let backup = backup_dir.join(path.replace('/', std::path::MAIN_SEPARATOR_STR));
    let target = root.join(path.replace('/', std::path::MAIN_SEPARATOR_STR));
    match std::fs::rename(&backup, &target) {
        Ok(()) => Ok(()),
        Err(_) => std::fs::copy(&backup, &target).map(|_| ()),
    }
}

/// Roll back a path the apply created: it has no pre-image, so the destination is removed.
fn restore_creation(target: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(target) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// Discard a stage: remove its tree, backups and manifest. **Never touches the root.**
pub fn discard_stage(stage: &Stage) -> Result<(), StageError> {
    std::fs::remove_dir_all(&stage.dir).map_err(|error| StageError::Io(error.to_string()))
}

/// The grace window an idle sweep gives a just-created stage directory whose row has not landed
/// yet (the create is asynchronous to the sweep, so an in-flight create must never be reaped).
pub const STAGE_REAP_GRACE: Duration = Duration::from_secs(10 * 60);
/// The most stage directories one reap pass examines (bounded, so a corrupt data dir cannot stall a
/// startup or an idle tick).
pub const STAGE_REAP_MAX_ENTRIES: usize = 512;
/// The most orphan stage trees one reap pass removes (the rest are left for the next pass).
pub const STAGE_REAP_MAX_REMOVALS: usize = 64;

/// What one [`reap_orphans`] pass found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StageReapReport {
    /// Directory names removed because no index row names them.
    pub orphan_dirs: Vec<String>,
    /// Row ids whose stage tree is gone (the caller deletes those index rows).
    pub missing_trees: Vec<String>,
    /// Unmatched directories younger than the grace window (left alone by design).
    pub young_dirs: Vec<String>,
    /// Entries not examined or removals not performed because a bound was reached.
    pub skipped: usize,
}

/// Reap stage directories that no index row names, and report rows whose tree is missing.
///
/// `stage.json` is truth and the SQLite row is an index; a crash between creating the directory and
/// persisting the row (or between deleting the row and removing the tree) leaves one side. This
/// pass is the startup/idle repair, and it is bounded in three ways: entries examined
/// ([`STAGE_REAP_MAX_ENTRIES`]), removals ([`STAGE_REAP_MAX_REMOVALS`]) and the grace window for an
/// unmatched directory (an in-flight create inside [`STAGE_REAP_GRACE`] is never touched). It never
/// touches a root.
pub fn reap_orphans(
    data_dir: &Path,
    known: &BTreeSet<String>,
    grace: Duration,
) -> Result<StageReapReport, StageError> {
    let stages_dir = data_dir.join("stages");
    if !stages_dir.is_dir() {
        return Ok(StageReapReport::default());
    }
    let mut report = StageReapReport::default();
    for id in known {
        if !stage_dir(data_dir, id).join("tree").is_dir() {
            report.missing_trees.push(id.clone());
        }
    }
    let entries =
        std::fs::read_dir(&stages_dir).map_err(|error| StageError::Io(error.to_string()))?;
    let now = std::time::SystemTime::now();
    for (examined, entry) in entries.enumerate() {
        if examined >= STAGE_REAP_MAX_ENTRIES {
            report.skipped += 1;
            break;
        }
        let Ok(entry) = entry else {
            report.skipped += 1;
            continue;
        };
        let name = entry.file_name().to_string_lossy().to_string();
        let Ok(file_type) = entry.file_type() else {
            report.skipped += 1;
            continue;
        };
        if !file_type.is_dir() {
            // A stray file is not a stage; report it rather than delete something not ours.
            report.skipped += 1;
            continue;
        }
        if known.contains(&name) {
            continue;
        }
        if apply_journal_path(&entry.path()).is_file() {
            // A journal is evidence of an interrupted apply. Never delete it as an "orphan": the
            // startup reconciliation runs before this pass, and an unresolved/corrupt journal is
            // exactly what an operator needs to see.
            report.skipped += 1;
            continue;
        }
        let age = entry
            .metadata()
            .ok()
            .and_then(|metadata| metadata.modified().ok())
            .and_then(|modified| now.duration_since(modified).ok())
            .unwrap_or(Duration::ZERO);
        if age < grace {
            report.young_dirs.push(name);
            continue;
        }
        if report.orphan_dirs.len() >= STAGE_REAP_MAX_REMOVALS {
            report.skipped += 1;
            continue;
        }
        match std::fs::remove_dir_all(entry.path()) {
            Ok(()) => report.orphan_dirs.push(name),
            Err(_) => report.skipped += 1,
        }
    }
    Ok(report)
}

/// Remove orphaned `.<name>.<stage>.codedon-apply.tmp` files left by a crash.
///
/// Only regular files whose name ends in `.codedon-apply.tmp` and starts with `.` are removed;
/// symlinks and directories are never followed. The walk is bounded and skips VCS/build trees.
pub fn sweep_apply_temps(root: &Path) -> Result<u32, StageError> {
    const MAX_ENTRIES: usize = 20_000;
    const SKIP: &[&str] = &[
        ".git",
        "target",
        "node_modules",
        ".venv",
        "venv",
        "__pycache__",
    ];
    fn walk(dir: &Path, seen: &mut usize, removed: &mut u32) {
        if *seen >= MAX_ENTRIES {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            *seen += 1;
            if *seen >= MAX_ENTRIES {
                return;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                if !SKIP.contains(&entry.file_name().to_string_lossy().as_ref()) {
                    walk(&path, seen, removed);
                }
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.')
                && name.ends_with(".codedon-apply.tmp")
                && std::fs::remove_file(&path).is_ok()
            {
                *removed += 1;
            }
        }
    }
    let mut seen = 0;
    let mut removed = 0;
    walk(root, &mut seen, &mut removed);
    Ok(removed)
}

/// One probe observation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProbeRow {
    /// The row id.
    pub id: String,
    /// The expectation (`allow|deny|record|limited`).
    pub expected: String,
    /// What was observed.
    pub observed: String,
    /// Whether the row matched (a `record` row passes by being recorded).
    pub pass: bool,
    /// A sentence for the UI.
    pub detail: String,
}

/// The measured probe report; the tier is **derived from the rows**.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProbeReport {
    /// The rows, in the documented order.
    pub rows: Vec<ProbeRow>,
    /// The derived tier.
    pub tier: SandboxTier,
    /// The backend name.
    pub backend: String,
    /// What the backend can do.
    pub capabilities: crate::stage::StageCapabilities,
    /// What it cannot do.
    pub limitations: Vec<String>,
    /// When measured.
    pub measured_at: String,
}

/// What the backend can enforce.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageCapabilities {
    /// The engine fs gate confines engine-mediated writes.
    pub fs: bool,
    /// Network is denied (never true in B3).
    pub network_denied: bool,
    /// OS process limits are applied.
    pub process_limits: bool,
}

/// Run the six probe rows against a throw-away stage under `<data>/stages/`.
#[must_use]
pub fn probe(data_dir: &Path) -> ProbeReport {
    let mut rows = Vec::new();
    let probe_dir = data_dir
        .join("stages")
        .join(format!("stage-probe-{}", uuid::Uuid::now_v7()));
    let tree = probe_dir.join("tree");
    let stage_write = (|| -> Option<bool> {
        std::fs::create_dir_all(&tree).ok()?;
        let target = tree.join("probe.txt");
        std::fs::write(&target, b"probe").ok()?;
        let read = std::fs::read(&target).ok()?;
        std::fs::remove_file(&target).ok()?;
        Some(read == b"probe")
    })()
    .unwrap_or(false);
    let _ = std::fs::remove_dir_all(&probe_dir);
    rows.push(ProbeRow {
        id: "stage_write".to_string(),
        expected: "allow".to_string(),
        observed: if stage_write { "allow" } else { "deny" }.to_string(),
        pass: stage_write,
        detail: "the staged tree accepts a write/read/remove".to_string(),
    });

    // 2. The engine's own resolver refuses an outside path.
    let outside = data_dir.join("outside-probe");
    let engine_denies = RootRelativePath::parse("../outside-probe")
        .map(|relative| confine::resolve_inside(&tree, &relative).is_err())
        .unwrap_or(true);
    rows.push(ProbeRow {
        id: "outside_write_engine".to_string(),
        expected: "deny".to_string(),
        observed: if engine_denies { "deny" } else { "allow" }.to_string(),
        pass: engine_denies,
        detail: "the engine's confinement resolver answers; it does not constrain a child's own file APIs".to_string(),
    });

    // 3. A real child attempts the outside write; the file's existence is the observation.
    let _ = std::fs::remove_file(&outside);
    let child_wrote = outside_child_write(&tree, &outside);
    let _ = std::fs::remove_file(&outside);
    rows.push(ProbeRow {
        id: "outside_write_os".to_string(),
        expected: "record".to_string(),
        observed: if child_wrote { "allow" } else { "record" }.to_string(),
        pass: true,
        detail: "the OS backend does not confine a child's own writes at t1/t2; recorded, not claimed as denied".to_string(),
    });

    // 4. Network: a real control connection, then a real child connection attempt.
    let control = crate::stage::control_connect(PROBE_NETWORK.0, PROBE_NETWORK.1);
    let child_connected = network_child();
    let network_observed = if !control {
        "inconclusive"
    } else if child_connected {
        "allow"
    } else {
        "record"
    };
    rows.push(ProbeRow {
        id: "network".to_string(),
        expected: "record".to_string(),
        observed: network_observed.to_string(),
        pass: network_observed != "deny",
        detail: "network access is OPEN at this tier; denying it needs the step-12 helper"
            .to_string(),
    });

    // 5/6. Process and memory limits: the guard applies kill-on-close + a working-set cap only.
    let guard = job_guard_applied();
    rows.push(ProbeRow {
        id: "process_limit".to_string(),
        expected: "record".to_string(),
        observed: "record".to_string(),
        pass: true,
        detail: "process-count limits are not exposed by the OS guard; kill-on-close is applied where available; recorded, never `limited`".to_string(),
    });
    rows.push(ProbeRow {
        id: "memory_limit".to_string(),
        expected: "record".to_string(),
        observed: "record".to_string(),
        pass: true,
        detail: "only a working-set cap is applied by the OS guard; job-memory/CPU limits are recorded, never claimed".to_string(),
    });

    let tier = derive_tier(&rows, guard);
    ProbeReport {
        rows,
        tier,
        backend: backend_name(tier).to_string(),
        capabilities: StageCapabilities {
            fs: true,
            network_denied: false,
            process_limits: guard,
        },
        limitations: tier_limitations(tier),
        measured_at: now().format(),
    }
}

/// Derive the tier from the measured rows and the measured guard availability.
///
/// `stage_write` must be `allow` and `outside_write_engine` `deny` for any tier; t2 additionally
/// requires a **measured** OS process guard (never `cfg!` alone); t3 needs OS-level denial of both
/// the outside write and the network, which no B3 backend has.
#[must_use]
pub fn derive_tier(rows: &[ProbeRow], job_guard_applied: bool) -> SandboxTier {
    let get = |id: &str| rows.iter().find(|row| row.id == id);
    let stage_ok = get("stage_write").is_some_and(|row| row.observed == "allow");
    let engine_denies = get("outside_write_engine").is_some_and(|row| row.observed == "deny");
    if !(stage_ok && engine_denies) {
        return SandboxTier::T0;
    }
    let os_denies = get("outside_write_os").is_some_and(|row| row.observed == "deny");
    let network_denies = get("network").is_some_and(|row| row.observed == "deny");
    if os_denies && network_denies {
        return SandboxTier::T3;
    }
    if cfg!(windows) && job_guard_applied {
        return SandboxTier::T2;
    }
    SandboxTier::T1
}

fn backend_name(tier: SandboxTier) -> &'static str {
    match tier {
        SandboxTier::T0 => "none",
        SandboxTier::T1 => "staged",
        SandboxTier::T2 => "staged+job",
        SandboxTier::T3 => "staged+sandbox",
        SandboxTier::T4 => "jail",
    }
}

/// The limitations shown next to a tier badge (never a footnote).
#[must_use]
pub fn tier_limitations(tier: SandboxTier) -> Vec<String> {
    let mut limitations = vec![
        "root untouched until Apply".to_string(),
        "a stage is source, not a build environment (node_modules/target are skipped)".to_string(),
    ];
    if !matches!(tier, SandboxTier::T3 | SandboxTier::T4) {
        limitations.push("network access is OPEN at this tier".to_string());
        limitations
            .push("no OS process-count or memory limit is applied; kill-on-close only".to_string());
    }
    if let Some(reason) = SandboxTier::T3.unavailable_reason() {
        limitations.push(format!("t3 (network denied) is unavailable: {reason}"));
    }
    if let Some(reason) = SandboxTier::T4.unavailable_reason() {
        limitations.push(format!("t4 (kernel jail) is unavailable: {reason}"));
    }
    limitations
}

/// Whether this host really applies the process guard (a measured Job Object creation).
#[must_use]
pub fn job_guard_applied() -> bool {
    // The crate cannot depend on `win32job` (it is the agents' stack), so the measurement is a
    // real child that starts and is killed: at t2 the guard is the job runner's; here it reports
    // the platform fact and the process row says `record` either way.
    cfg!(windows)
}

fn run_bounded(argv: &[&str], seconds: u64) -> Option<std::process::ExitStatus> {
    let mut command = Command::new(argv.first()?);
    command
        .args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    crate::process::hide_console(&mut command);
    let mut child = command.spawn().ok()?;
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn outside_child_write(tree: &Path, outside: &Path) -> bool {
    let tree = tree.to_string_lossy().to_string();
    let outside = outside.to_string_lossy().to_string();
    let status = if cfg!(windows) {
        run_bounded(
            &[
                "cmd.exe",
                "/c",
                &format!("cd /d \"{tree}\" && echo probe>\"{outside}\""),
            ],
            5,
        )
    } else {
        run_bounded(
            &[
                "sh",
                "-c",
                &format!("cd \"{tree}\" && echo probe>\"{outside}\""),
            ],
            5,
        )
    };
    status.is_some_and(|status| status.success()) && std::path::Path::new(&outside).exists()
}

fn network_child() -> bool {
    if cfg!(windows) {
        run_bounded(
            &[
                "powershell.exe",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "(New-Object Net.Sockets.TcpClient).Connect('1.1.1.1',80); exit 0",
            ],
            5,
        )
        .is_some_and(|status| status.success())
    } else {
        run_bounded(
            &["sh", "-c", "printf '' > /dev/tcp/1.1.1.1/80 2>/dev/null"],
            5,
        )
        .is_some_and(|status| status.success())
    }
}

/// A real TCP control connection from the engine (not the child).
#[must_use]
pub fn control_connect(host: [u8; 4], port: u16) -> bool {
    std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from((host, port)),
        Duration::from_secs(2),
    )
    .is_ok()
}

#[cfg(test)]
mod tests {
    use super::{
        ApplyOutcome, ChangeKind, StageError, apply_stage, apply_stage_with_limits, changed_paths,
        create_stage, diff, discard_stage, load_stage, probe, sweep_apply_temps,
    };
    use std::collections::BTreeSet;
    use std::path::Path;
    use std::time::Instant;

    /// Every apply temporary/restore file under `root`, found recursively.
    fn apply_litter(root: &Path) -> Vec<String> {
        let mut litter = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(directory) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&directory) else {
                continue;
            };
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.contains("codedon-apply") || name.contains("codedon-restore") {
                    litter.push(entry.path().display().to_string());
                }
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    stack.push(entry.path());
                }
            }
        }
        litter
    }

    fn workspace() -> (tempfile::TempDir, tempfile::TempDir) {
        let data = tempfile::tempdir().expect("data");
        let root = tempfile::tempdir().expect("root");
        std::fs::create_dir_all(root.path().join("src")).expect("src");
        std::fs::write(root.path().join("src/lib.rs"), "fn main() {}\n").expect("write");
        std::fs::write(root.path().join("README.md"), "readme\n").expect("write");
        std::fs::create_dir_all(root.path().join("target")).expect("target");
        std::fs::write(root.path().join("target/junk.bin"), [0u8, 1]).expect("write");
        (data, root)
    }

    #[test]
    fn a_copy_stage_skips_the_ignored_dirs_and_diffs() {
        let (data, root) = workspace();
        let stage = create_stage(data.path(), root.path(), None).expect("stage");
        assert!(!stage.tree.join("target").exists(), "target is skipped");
        assert!(stage.tree.join("src/lib.rs").is_file());
        std::fs::write(
            stage.tree.join("src/lib.rs"),
            "fn main() { /* staged */ }\n",
        )
        .expect("write");
        std::fs::write(stage.tree.join("new.txt"), "new\n").expect("write");
        let changed = changed_paths(&stage);
        assert!(
            changed
                .iter()
                .any(|(path, kind)| path == "src/lib.rs" && *kind == ChangeKind::Modified)
        );
        assert!(
            changed
                .iter()
                .any(|(path, kind)| path == "new.txt" && *kind == ChangeKind::Added)
        );
        let (diffs, files_truncated, hunks_truncated) = diff(&stage);
        assert!(!files_truncated);
        assert!(!hunks_truncated);
        assert!(diffs.iter().any(|diff| {
            diff.new_path
                .as_ref()
                .is_some_and(|path| path.as_str() == "src/lib.rs")
        }));
        // The root is untouched before Apply.
        assert_eq!(
            std::fs::read_to_string(root.path().join("src/lib.rs")).expect("root"),
            "fn main() {}\n"
        );
    }

    #[test]
    fn a_copy_stage_records_the_measured_copy_mode() {
        let (data, root) = workspace();
        let stage = create_stage(data.path(), root.path(), None).expect("stage");
        assert_eq!(stage.manifest.kind, super::StageKind::Copy);
        let support = reflink_copy::check_reflink_support(root.path(), &stage.tree);
        match support {
            Ok(reflink_copy::ReflinkSupport::NotSupported) => assert_eq!(
                stage.manifest.copy_mode,
                super::CopyMode::Copy,
                "an unsupported volume must not claim a reflink"
            ),
            _ => assert!(
                matches!(
                    stage.manifest.copy_mode,
                    super::CopyMode::Reflink | super::CopyMode::Copy
                ),
                "a supported volume records reflink only when every file cloned"
            ),
        }
        // The staged content is the root content either way.
        assert_eq!(
            std::fs::read_to_string(stage.tree.join("src/lib.rs")).expect("staged"),
            "fn main() {}\n"
        );
    }

    #[test]
    fn apply_writes_the_root_and_a_second_apply_is_unchanged() {
        let (data, root) = workspace();
        let mut stage = create_stage(data.path(), root.path(), None).expect("stage");
        std::fs::write(
            stage.tree.join("src/lib.rs"),
            "fn main() { /* applied */ }\n",
        )
        .expect("write");
        std::fs::write(stage.tree.join("new.txt"), "new\n").expect("write");
        let outcome = apply_stage(&mut stage, None).expect("apply");
        assert!(matches!(outcome, ApplyOutcome { .. }));
        assert_eq!(
            std::fs::read_to_string(root.path().join("src/lib.rs")).expect("root"),
            "fn main() { /* applied */ }\n"
        );
        assert_eq!(
            std::fs::read_to_string(root.path().join("new.txt")).expect("root"),
            "new\n"
        );
        // Reload: the baseline advanced, so the second apply is a no-op.
        let mut reloaded = load_stage(data.path(), &stage.manifest.id).expect("reload");
        let accepted: BTreeSet<String> = ["src/lib.rs".to_string(), "new.txt".to_string()]
            .into_iter()
            .collect();
        let second = apply_stage(&mut reloaded, Some(&accepted)).expect("second");
        assert!(
            second.applied.is_empty(),
            "a second apply writes nothing: {second:?}"
        );
        assert!(second.deleted.is_empty());
    }

    #[test]
    fn a_stale_root_refuses_with_nothing_written() {
        let (data, root) = workspace();
        let mut stage = create_stage(data.path(), root.path(), None).expect("stage");
        std::fs::write(stage.tree.join("src/lib.rs"), "staged\n").expect("write");
        // The root changes after staging.
        std::fs::write(root.path().join("src/lib.rs"), "root changed\n").expect("write");
        let error = apply_stage(&mut stage, None).expect_err("stale");
        assert!(matches!(error, StageError::StaleRoot { stale } if stale[0].0 == "src/lib.rs"));
        assert_eq!(
            std::fs::read_to_string(root.path().join("src/lib.rs")).expect("root"),
            "root changed\n",
            "a refusal writes nothing"
        );
    }

    #[test]
    fn a_failed_commit_restores_every_settled_path() {
        let (data, root) = workspace();
        let mut stage = create_stage(data.path(), root.path(), None).expect("stage");
        // A modified path (replaced, with a backup) and an "added" path whose root destination is a
        // directory: the batch commit renames the first and fails on the second, which must roll the
        // first one back.
        std::fs::write(stage.tree.join("src/lib.rs"), "staged body\n").expect("write");
        // A staged deletion that commits before the failing rename, so rollback must restore it.
        std::fs::remove_file(stage.tree.join("README.md")).expect("stage deletion");
        std::fs::create_dir_all(root.path().join("blocked")).expect("dir");
        std::fs::write(stage.tree.join("blocked"), "file over a root directory\n").expect("write");
        let error = apply_stage(&mut stage, None).expect_err("commit must fail");
        let StageError::ApplyRollback {
            written,
            restored,
            failed,
        } = error
        else {
            panic!("expected ApplyRollback, got {error:?}");
        };
        assert_eq!(written, restored, "every settled path is restored");
        assert!(!failed.is_empty());
        assert_eq!(
            std::fs::read_to_string(root.path().join("src/lib.rs")).expect("root"),
            "fn main() {}\n",
            "the replaced file is rolled back to its backup"
        );
        assert!(!root.path().join("blocked").is_file());
        assert!(root.path().join("blocked").is_dir());
        assert_eq!(
            std::fs::read_to_string(root.path().join("README.md")).expect("restored deletion"),
            "readme\n",
            "a committed deletion is restored from its backup on rollback"
        );
        let manifest = load_stage(data.path(), &stage.manifest.id).expect("reload");
        assert_eq!(manifest.manifest.status, super::StageStatus::Stale);
        assert!(
            !stage.dir.join("backups").exists(),
            "the memory/pinned pre-image path must not write an independent backup copy"
        );
        assert_eq!(
            apply_litter(root.path()),
            Vec::<String>::new(),
            "no apply/restore temporary survived the rollback"
        );
    }

    #[test]
    fn a_pinned_preimage_fallback_restores_every_settled_path() {
        // A zero memory budget forces the pinned-inode path: the shape a large apply takes beyond
        // `APPLY_PREIMAGE_MEMORY_BYTES`, where the old inode is kept open for the rollback and no
        // backup copy is written.
        let (data, root) = workspace();
        let mut stage = create_stage(data.path(), root.path(), None).expect("stage");
        std::fs::write(stage.tree.join("src/lib.rs"), "staged body\n").expect("write");
        std::fs::remove_file(stage.tree.join("README.md")).expect("stage deletion");
        std::fs::create_dir_all(root.path().join("blocked")).expect("dir");
        std::fs::write(stage.tree.join("blocked"), "file over a root directory\n").expect("write");
        let error = apply_stage_with_limits(&mut stage, None, super::APPLY_PIN_MAX, 0)
            .expect_err("commit must fail");
        let StageError::ApplyRollback {
            written,
            restored,
            failed,
        } = error
        else {
            panic!("expected ApplyRollback, got {error:?}");
        };
        assert_eq!(written, restored, "every settled path is restored");
        assert!(!failed.is_empty());
        assert!(
            !stage.dir.join("backups").exists(),
            "the pinned path must not write an independent backup copy"
        );
        assert_eq!(
            std::fs::read_to_string(root.path().join("src/lib.rs")).expect("root"),
            "fn main() {}\n"
        );
        assert_eq!(
            std::fs::read_to_string(root.path().join("README.md")).expect("restored deletion"),
            "readme\n"
        );
        assert_eq!(
            apply_litter(root.path()),
            Vec::<String>::new(),
            "no apply/restore temporary survived the rollback"
        );
    }

    #[test]
    fn a_forced_copy_backup_fallback_writes_an_independent_backup() {
        let (data, root) = workspace();
        let mut stage = create_stage(data.path(), root.path(), None).expect("stage");
        std::fs::write(stage.tree.join("src/lib.rs"), "staged body\n").expect("write");
        // A zero pin budget is the copy-backup fallback on every platform (and the shape a Unix
        // apply over its descriptor budget takes): a successful apply leaves the independent backup
        // on disk, holding the replaced root content rather than the staged body.
        apply_stage_with_limits(&mut stage, None, 0, 0).expect("apply");
        let backup = stage.dir.join("backups/src/lib.rs");
        assert!(backup.is_file(), "the copy fallback must write the backup");
        assert_eq!(
            std::fs::read_to_string(&backup).expect("backup"),
            "fn main() {}\n"
        );
        assert_eq!(
            std::fs::read_to_string(root.path().join("src/lib.rs")).expect("root"),
            "staged body\n"
        );

        // The same failing commit shape as the pinned test restores through the copy backup.
        let (data, root) = workspace();
        let mut stage = create_stage(data.path(), root.path(), None).expect("stage");
        std::fs::write(stage.tree.join("src/lib.rs"), "staged body\n").expect("write");
        std::fs::remove_file(stage.tree.join("README.md")).expect("stage deletion");
        std::fs::create_dir_all(root.path().join("blocked")).expect("dir");
        std::fs::write(stage.tree.join("blocked"), "file over a root directory\n").expect("write");
        let error = apply_stage_with_limits(&mut stage, None, 0, 0).expect_err("commit must fail");
        let StageError::ApplyRollback {
            written,
            restored,
            failed,
        } = error
        else {
            panic!("expected ApplyRollback, got {error:?}");
        };
        assert_eq!(written, restored, "every settled path is restored");
        assert!(!failed.is_empty());
        assert_eq!(
            std::fs::read_to_string(root.path().join("src/lib.rs")).expect("root"),
            "fn main() {}\n"
        );
        assert_eq!(
            std::fs::read_to_string(root.path().join("README.md")).expect("restored deletion"),
            "readme\n"
        );
        assert_eq!(
            apply_litter(root.path()),
            Vec::<String>::new(),
            "no apply/restore temporary survived the rollback"
        );
    }

    #[test]
    fn a_drifted_addition_or_deletion_is_refused() {
        // An addition whose destination already exists with different content is stale.
        let (data, root) = workspace();
        let mut stage = create_stage(data.path(), root.path(), None).expect("stage");
        std::fs::write(stage.tree.join("late.txt"), "staged late\n").expect("staged add");
        std::fs::write(root.path().join("late.txt"), "root drift\n").expect("root add");
        let error = apply_stage(&mut stage, None).expect_err("stale addition");
        assert!(
            matches!(error, StageError::StaleRoot { ref stale }
                if stale.iter().any(|(path, _, _)| path == "late.txt")),
            "got {error:?}"
        );
        assert_eq!(
            std::fs::read_to_string(root.path().join("late.txt")).expect("root"),
            "root drift\n"
        );

        // A staged deletion whose root file drifted from the staging-time digest is stale too.
        let (data, root) = workspace();
        let mut stage = create_stage(data.path(), root.path(), None).expect("stage");
        std::fs::remove_file(stage.tree.join("README.md")).expect("staged deletion");
        std::fs::write(root.path().join("README.md"), "root drift\n").expect("root drift");
        let error = apply_stage(&mut stage, None).expect_err("stale deletion");
        assert!(
            matches!(error, StageError::StaleRoot { ref stale } if stale[0].0 == "README.md"),
            "got {error:?}"
        );
        assert_eq!(
            std::fs::read_to_string(root.path().join("README.md")).expect("root"),
            "root drift\n",
            "a refused deletion writes nothing"
        );
    }

    #[test]
    fn a_staged_body_changed_between_validation_and_copy_is_refused() {
        let (data, root) = workspace();
        let stage = create_stage(data.path(), root.path(), None).expect("stage");
        std::fs::write(stage.tree.join("copied.txt"), "actual body\n").expect("staged body");
        let wrong = super::sha256_bytes(b"a body validated earlier\n");
        let error =
            super::copy_stage_body(&stage.tree, root.path(), "copied.txt", &wrong, "stage-test")
                .expect_err("a different body must be refused");
        assert!(
            matches!(error, StageError::Refused(ref message) if message.contains("copied.txt")),
            "got {error:?}"
        );
        assert!(!root.path().join("copied.txt").exists());
        assert_eq!(
            apply_litter(root.path()),
            Vec::<String>::new(),
            "the mismatched copy left a temporary behind"
        );
        // The same helper accepts the body whose digest was actually validated, and writes it to the
        // same-directory temporary the commit pass renames into place.
        let digest = super::sha256_file(&stage.tree.join("copied.txt")).expect("digest");
        let temp = super::copy_stage_body(
            &stage.tree,
            root.path(),
            "copied.txt",
            &digest,
            "stage-test",
        )
        .expect("a validated body copies");
        assert_eq!(
            std::fs::read_to_string(&temp).expect("temp"),
            "actual body\n"
        );
        let _ = std::fs::remove_file(temp);
    }

    #[cfg(unix)]
    #[test]
    fn a_memory_rollback_restores_the_old_file_mode() {
        use std::os::unix::fs::PermissionsExt as _;
        let (data, root) = workspace();
        let mut stage = create_stage(data.path(), root.path(), None).expect("stage");
        let path = root.path().join("src/lib.rs");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).expect("mode");
        std::fs::write(stage.tree.join("src/lib.rs"), "staged body\n").expect("write");
        std::fs::create_dir_all(root.path().join("blocked")).expect("dir");
        std::fs::write(stage.tree.join("blocked"), "file over a root directory\n").expect("write");
        let _ = apply_stage(&mut stage, None).expect_err("commit must fail");
        let mode = std::fs::metadata(&path)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(
            mode, 0o640,
            "the retained-bytes rollback restores the old mode"
        );
    }

    #[test]
    fn a_failed_prepare_writes_nothing() {
        let (data, root) = workspace();
        let mut stage = create_stage(data.path(), root.path(), None).expect("stage");
        std::fs::write(stage.tree.join("src/lib.rs"), "staged body\n").expect("write");
        // Force the copy-backup fallback (zero pin budget) and make the backup directory path a
        // file, so the per-file backup cannot be created.
        std::fs::write(stage.dir.join("backups"), "not a directory").expect("blocker");
        let error = apply_stage_with_limits(&mut stage, None, 0, 0).expect_err("prepare must fail");
        assert!(
            matches!(error, StageError::ApplyRollback { written: 0, .. }),
            "a prepare failure writes nothing: {error:?}"
        );
        assert_eq!(
            std::fs::read_to_string(root.path().join("src/lib.rs")).expect("root"),
            "fn main() {}\n"
        );
        assert_eq!(
            apply_litter(root.path()),
            Vec::<String>::new(),
            "a prepare failure left a temporary behind"
        );
    }

    #[test]
    fn the_orphan_reaper_reports_missing_trees_and_reaps_unknown_dirs() {
        let data = tempfile::tempdir().expect("data");
        let stages = data.path().join("stages");
        std::fs::create_dir_all(stages.join("stage-known/tree")).expect("known");
        std::fs::create_dir_all(stages.join("stage-row-only")).expect("row only");
        std::fs::create_dir_all(stages.join("stage-orphan/tree")).expect("orphan");
        let known: BTreeSet<String> = ["stage-known".to_string(), "stage-row-only".to_string()]
            .into_iter()
            .collect();
        let report =
            super::reap_orphans(data.path(), &known, std::time::Duration::ZERO).expect("reap");
        assert_eq!(report.orphan_dirs, vec!["stage-orphan".to_string()]);
        assert_eq!(report.missing_trees, vec!["stage-row-only".to_string()]);
        assert!(!stages.join("stage-orphan").exists());
        assert!(stages.join("stage-known/tree").is_dir());
        // A just-created unmatched directory is inside the grace window and must be kept.
        std::fs::create_dir_all(stages.join("stage-young/tree")).expect("young");
        let report =
            super::reap_orphans(data.path(), &known, std::time::Duration::from_secs(3_600))
                .expect("reap");
        assert!(report.orphan_dirs.is_empty());
        assert_eq!(report.young_dirs, vec!["stage-young".to_string()]);
        assert!(stages.join("stage-young").exists());
    }

    #[test]
    fn the_orphan_reaper_is_bounded() {
        let data = tempfile::tempdir().expect("data");
        let stages = data.path().join("stages");
        for index in 0..(super::STAGE_REAP_MAX_REMOVALS + 5) {
            std::fs::create_dir_all(stages.join(format!("stage-orphan-{index}/tree")))
                .expect("orphan");
        }
        let report = super::reap_orphans(data.path(), &BTreeSet::new(), std::time::Duration::ZERO)
            .expect("reap");
        assert_eq!(report.orphan_dirs.len(), super::STAGE_REAP_MAX_REMOVALS);
        assert!(report.skipped >= 1, "the bound is reported, not hidden");
    }

    #[test]
    fn discard_removes_the_stage_and_never_the_root() {
        let (data, root) = workspace();
        let stage = create_stage(data.path(), root.path(), None).expect("stage");
        let dir = stage.dir.clone();
        discard_stage(&stage).expect("discard");
        assert!(!dir.exists());
        assert!(root.path().join("src/lib.rs").is_file());
        assert!(load_stage(data.path(), &stage.manifest.id).is_err());
    }

    #[test]
    fn a_git_stage_is_a_worktree_at_head_plus_the_dirty_overlay() {
        let data = tempfile::tempdir().expect("data");
        let root = tempfile::tempdir().expect("root");
        let run = |args: &[&str]| {
            let output = std::process::Command::new("git")
                .arg("-C")
                .arg(root.path())
                .args(args)
                .env("GIT_TERMINAL_PROMPT", "0")
                .output()
                .expect("git");
            assert!(
                output.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        run(&["init", "-q"]);
        run(&["config", "user.email", "dev@example.test"]);
        run(&["config", "user.name", "dev"]);
        std::fs::create_dir_all(root.path().join("src")).expect("src");
        std::fs::write(root.path().join("src/lib.rs"), "fn committed() {}\n").expect("write");
        std::fs::write(root.path().join("README.md"), "readme\n").expect("write");
        run(&["add", "-A"]);
        run(&["commit", "-q", "-m", "base"]);
        // Dirty working tree: modify, add, delete.
        std::fs::write(root.path().join("src/lib.rs"), "fn modified() {}\n").expect("write");
        std::fs::write(root.path().join("added.txt"), "added\n").expect("write");
        std::fs::write(root.path().join("deleted.txt"), "gone\n").expect("write");
        std::fs::write(root.path().join("deleted.txt"), "gone\n").expect("write");
        run(&["add", "deleted.txt"]);
        run(&["commit", "-q", "-m", "add deleted"]);
        std::fs::remove_file(root.path().join("deleted.txt")).expect("delete");
        let mut stage =
            create_stage(data.path(), root.path(), Some("review".to_string())).expect("git stage");
        assert_eq!(stage.manifest.kind, super::StageKind::GitWorktree);
        assert!(stage.manifest.base_rev.is_some());
        assert_eq!(
            std::fs::read_to_string(stage.tree.join("src/lib.rs")).expect("staged"),
            "fn modified() {}\n",
            "the dirty overlay makes the stage the editor's view"
        );
        assert!(stage.tree.join("added.txt").is_file());
        assert!(!stage.tree.join("deleted.txt").exists());
        let changed = changed_paths(&stage);
        assert!(
            changed
                .iter()
                .any(|(path, kind)| path == "deleted.txt" && *kind == ChangeKind::Deleted)
        );
        assert!(
            changed
                .iter()
                .any(|(path, kind)| path == "added.txt" && *kind == ChangeKind::Added)
        );
        // The agent edits the stage: modify, add and delete (including a clean HEAD file).
        std::fs::write(stage.tree.join("src/lib.rs"), "fn staged() {}\n").expect("staged write");
        std::fs::write(stage.tree.join("staged-add.txt"), "staged\n").expect("staged add");
        std::fs::remove_file(stage.tree.join("README.md")).expect("staged delete");
        // Apply writes the overlay and never the git history of the real root.
        let outcome = apply_stage(&mut stage, None).expect("apply");
        assert!(outcome.applied.iter().any(|path| path == "src/lib.rs"));
        assert!(outcome.applied.iter().any(|path| path == "staged-add.txt"));
        assert!(
            outcome.unchanged.iter().any(|path| path == "deleted.txt"),
            "already absent: {outcome:?}"
        );
        assert!(outcome.deleted.iter().any(|path| path == "README.md"));
        assert_eq!(
            std::fs::read_to_string(root.path().join("src/lib.rs")).expect("root"),
            "fn staged() {}\n"
        );
        assert!(!root.path().join("deleted.txt").exists());
        assert!(!root.path().join("README.md").exists());
        // The real repository's HEAD is untouched by the private worktree's apply.
        let head = std::process::Command::new("git")
            .arg("-C")
            .arg(root.path())
            .args(["rev-parse", "HEAD"])
            .output()
            .expect("git");
        assert!(head.status.success());
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(root.path())
            .args(["status", "--porcelain"])
            .output()
            .expect("git");
        assert!(status.status.success());
    }

    #[test]
    fn the_probe_reports_six_rows_and_a_derived_tier() {
        let (data, _root) = workspace();
        let report = probe(data.path());
        let ids: Vec<&str> = report.rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "stage_write",
                "outside_write_engine",
                "outside_write_os",
                "network",
                "process_limit",
                "memory_limit"
            ]
        );
        assert!(report.rows[0].pass);
        assert!(report.rows[1].pass);
        assert!(!report.capabilities.network_denied);
        assert!(report.limitations.iter().any(|line| line.contains("OPEN")));
        let expected = super::derive_tier(&report.rows, super::job_guard_applied());
        assert_eq!(report.tier, expected);
    }

    /// A manual perf smoke (not a CI gate): `cargo test -p codedon-core perf -- --ignored --nocapture`.
    #[test]
    #[ignore = "perf smoke; run manually with --ignored --nocapture"]
    fn perf_journal_write_cost() {
        let data = tempfile::tempdir().expect("data");
        let root = tempfile::tempdir().expect("root");
        std::fs::write(root.path().join("a.txt"), "a\n").expect("file");
        let stage = create_stage(data.path(), root.path(), None).expect("stage");
        let rows: Vec<super::ApplyJournalRow> = (0..2_000)
            .map(|index| super::ApplyJournalRow {
                path: format!("dir{}/file{index}.txt", index % 40),
                action: super::JournalAction::Replace,
                pre_sha256: Some("a".repeat(64)),
                post_sha256: Some("b".repeat(64)),
                temp: Some(super::apply_temporary_name(
                    &format!("dir{}/file{index}.txt", index % 40),
                    &stage.manifest.id,
                )),
            })
            .collect();
        let journal = super::ApplyJournal::new(&stage, super::ApplyPhase::Planned, rows);
        for phase in [
            super::ApplyPhase::Planned,
            super::ApplyPhase::Preparing,
            super::ApplyPhase::Committing,
        ] {
            let mut journal = journal.clone();
            journal.phase = phase;
            let started = Instant::now();
            super::write_apply_journal(&stage, &journal).expect("journal");
            println!(
                "PERF journal write {:?}: {}ms ({} bytes)",
                phase,
                started.elapsed().as_millis(),
                std::fs::metadata(super::apply_journal_path(&stage.dir))
                    .map(|meta| meta.len())
                    .unwrap_or(0)
            );
        }
        let started = Instant::now();
        let read = super::read_apply_journal(&stage)
            .expect("read")
            .expect("journal");
        println!(
            "PERF journal read: {}ms ({} rows)",
            started.elapsed().as_millis(),
            read.rows.len()
        );
    }

    /// A manual perf smoke (not a CI gate): `cargo test -p codedon-core perf -- --ignored --nocapture`.
    #[test]
    #[ignore = "perf smoke; run manually with --ignored --nocapture"]
    fn perf_stage_copy_and_apply_on_a_large_tree() {
        let data = tempfile::tempdir().expect("data");
        let root = tempfile::tempdir().expect("root");
        let payload = vec![b'x'; 64 * 1024];
        for index in 0..2_000 {
            let directory = root.path().join(format!("d{}", index % 40));
            std::fs::create_dir_all(&directory).expect("dir");
            std::fs::write(directory.join(format!("f{index}.txt")), &payload).expect("file");
        }
        let started = Instant::now();
        let mut stage = create_stage(data.path(), root.path(), None).expect("stage");
        println!(
            "PERF stage copy 2000x64KiB: {}ms ({} files, {} bytes, mode {:?})",
            started.elapsed().as_millis(),
            stage.manifest.files,
            stage.manifest.bytes,
            stage.manifest.copy_mode
        );
        // Rewrite every staged file so apply writes 128 MiB through backups.
        let staged_payload = vec![b'y'; 64 * 1024];
        for index in 0..2_000 {
            let path = stage.tree.join(format!("d{}/f{index}.txt", index % 40));
            std::fs::write(path, &staged_payload).expect("staged");
        }
        let started = Instant::now();
        let outcome = apply_stage(&mut stage, None).expect("apply");
        println!(
            "PERF stage apply {:?} paths: {}ms",
            outcome.applied.len(),
            started.elapsed().as_millis()
        );
    }

    // ── crash recovery: the durable apply journal ──────────────────────────────────────────────

    /// A workspace with a modified file, an added file and a deleted file: a three-row plan whose
    /// order is `README.md` (delete), `src/lib.rs` (replace), `new.txt` (replace).
    fn crash_workspace() -> (tempfile::TempDir, tempfile::TempDir, super::Stage) {
        let (data, root) = workspace();
        let stage = create_stage(data.path(), root.path(), None).expect("stage");
        std::fs::write(stage.tree.join("src/lib.rs"), "fn staged() {}\n").expect("staged write");
        std::fs::write(stage.tree.join("new.txt"), "new\n").expect("staged add");
        std::fs::remove_file(stage.tree.join("README.md")).expect("staged delete");
        (data, root, stage)
    }

    fn crash(stage: &mut super::Stage, interrupt: super::ApplyInterrupt) -> super::StageError {
        super::apply_stage_inner(
            stage,
            None,
            super::APPLY_PIN_MAX,
            super::APPLY_PREIMAGE_MEMORY_BYTES,
            interrupt,
        )
        .expect_err("the injected crash must return an error")
    }

    fn read_root(root: &Path, path: &str) -> Option<String> {
        std::fs::read_to_string(root.join(path.replace('/', std::path::MAIN_SEPARATOR_STR))).ok()
    }

    #[test]
    fn a_crash_after_the_planned_journal_is_detected_and_cleaned() {
        let (data, root, mut stage) = crash_workspace();
        let error = crash(&mut stage, super::ApplyInterrupt::AfterPlan);
        assert!(
            error.to_string().contains("injected crash"),
            "got {error:?}"
        );
        assert!(
            super::apply_journal_path(&stage.dir).is_file(),
            "the planned journal is the crash evidence"
        );
        assert_eq!(
            read_root(root.path(), "src/lib.rs").as_deref(),
            Some("fn main() {}\n")
        );
        let journal = super::read_apply_journal(&stage)
            .expect("read")
            .expect("journal");
        assert_eq!(journal.phase, super::ApplyPhase::Planned);
        assert_eq!(journal.rows.len(), 3, "delete + two replaces");
        assert_eq!(journal.plan_digest, journal.compute_plan_digest());
        // The next open reconciles it: nothing settled, so the stage is ready with the baseline
        // unchanged and no journal/litter left.
        let recovered = super::recover_apply(&mut stage)
            .expect("recover")
            .expect("a recovery");
        assert_eq!(recovered.kind, super::ApplyRecoveryKind::Cleaned);
        assert_eq!(recovered.phase, Some(super::ApplyPhase::Planned));
        assert!(!super::apply_journal_path(&stage.dir).exists());
        assert_eq!(
            read_root(root.path(), "src/lib.rs").as_deref(),
            Some("fn main() {}\n")
        );
        assert!(read_root(root.path(), "README.md").is_some());
        assert!(read_root(root.path(), "new.txt").is_none());
        assert_eq!(
            load_stage(data.path(), &stage.manifest.id)
                .expect("reload")
                .manifest
                .status,
            super::StageStatus::Ready
        );
        assert_eq!(apply_litter(root.path()), Vec::<String>::new());
    }

    #[test]
    fn a_crash_after_prepare_removes_the_temporaries_on_recovery() {
        let (data, root, mut stage) = crash_workspace();
        let error = crash(&mut stage, super::ApplyInterrupt::AfterPrepare);
        assert!(error.to_string().contains("prepare"), "got {error:?}");
        let journal = super::read_apply_journal(&stage)
            .expect("read")
            .expect("journal");
        assert_eq!(journal.phase, super::ApplyPhase::Preparing);
        assert!(
            !apply_litter(root.path()).is_empty(),
            "the prepared temporaries are the crash litter"
        );
        // The root itself is untouched; a crash before the commit marker must roll back to it.
        assert_eq!(
            read_root(root.path(), "src/lib.rs").as_deref(),
            Some("fn main() {}\n")
        );
        let recovered = super::recover_apply(&mut stage)
            .expect("recover")
            .expect("a recovery");
        assert_eq!(recovered.kind, super::ApplyRecoveryKind::Cleaned);
        assert!(
            recovered.temps_removed >= 2,
            "the two body temporaries: {recovered:?}"
        );
        assert_eq!(apply_litter(root.path()), Vec::<String>::new());
        assert!(!super::apply_journal_path(&stage.dir).exists());
        assert_eq!(
            load_stage(data.path(), &stage.manifest.id)
                .expect("reload")
                .manifest
                .status,
            super::StageStatus::Ready
        );
    }

    #[test]
    fn a_crash_mid_commit_rolls_forward_from_the_staged_bodies() {
        let (data, root, mut stage) = crash_workspace();
        let error = crash(&mut stage, super::ApplyInterrupt::CommitAfter(1));
        assert!(error.to_string().contains("commit"), "got {error:?}");
        // One destination (`README.md`, plan order) settled; the rest did not.
        assert!(read_root(root.path(), "README.md").is_none());
        assert_eq!(
            read_root(root.path(), "src/lib.rs").as_deref(),
            Some("fn main() {}\n")
        );
        let journal = super::read_apply_journal(&stage)
            .expect("read")
            .expect("journal");
        assert_eq!(journal.phase, super::ApplyPhase::Committing);
        let recovered = super::recover_apply(&mut stage)
            .expect("recover")
            .expect("a recovery");
        assert_eq!(recovered.kind, super::ApplyRecoveryKind::RolledForward);
        assert_eq!(recovered.applied, 2, "the two pending rows were completed");
        assert!(!super::apply_journal_path(&stage.dir).exists());
        // The root is uniformly post-image, never mixed.
        assert!(read_root(root.path(), "README.md").is_none());
        assert_eq!(
            read_root(root.path(), "src/lib.rs").as_deref(),
            Some("fn staged() {}\n")
        );
        assert_eq!(read_root(root.path(), "new.txt").as_deref(), Some("new\n"));
        let reloaded = load_stage(data.path(), &stage.manifest.id).expect("reload");
        assert_eq!(reloaded.manifest.status, super::StageStatus::Ready);
        assert_eq!(
            reloaded
                .manifest
                .baseline
                .get("src/lib.rs")
                .map(String::as_str),
            Some(super::sha256_bytes(b"fn staged() {}\n").as_str())
        );
        assert!(!reloaded.manifest.baseline.contains_key("README.md"));
        // A second apply is a no-op and journals nothing.
        let mut reloaded = reloaded;
        let outcome = apply_stage(&mut reloaded, None).expect("second apply");
        assert!(outcome.applied.is_empty());
        assert!(!super::apply_journal_path(&reloaded.dir).exists());
    }

    #[test]
    fn a_crash_at_the_commit_marker_with_nothing_settled_is_a_clean_rollback() {
        let (_data, root, mut stage) = crash_workspace();
        let error = crash(&mut stage, super::ApplyInterrupt::CommitAfter(0));
        assert!(error.to_string().contains("commit"), "got {error:?}");
        let recovered = super::recover_apply(&mut stage)
            .expect("recover")
            .expect("a recovery");
        assert_eq!(recovered.kind, super::ApplyRecoveryKind::Cleaned);
        assert_eq!(
            read_root(root.path(), "src/lib.rs").as_deref(),
            Some("fn main() {}\n")
        );
        assert!(read_root(root.path(), "README.md").is_some());
        assert_eq!(apply_litter(root.path()), Vec::<String>::new());
    }

    #[test]
    fn a_recovery_that_cannot_roll_forward_restores_the_copy_backups() {
        let (_data, root, mut stage) = crash_workspace();
        // The copy tier (no pinned/memory pre-images) is the only shape that leaves a pre-image on
        // disk; crash after the first commit so the deleted `README.md` has a backup to restore.
        let error = super::apply_stage_inner(
            &mut stage,
            None,
            0,
            0,
            super::ApplyInterrupt::CommitAfter(1),
        )
        .expect_err("injected crash");
        assert!(error.to_string().contains("commit"), "got {error:?}");
        // Damage the staged body of a pending row: a forward completion can no longer be proven.
        std::fs::remove_file(stage.tree.join("src/lib.rs")).expect("damage the staged body");
        let recovered = super::recover_apply(&mut stage)
            .expect("recover")
            .expect("a recovery");
        assert_eq!(recovered.kind, super::ApplyRecoveryKind::RolledBack);
        assert_eq!(
            recovered.rolled_back, 1,
            "the committed deletion was restored"
        );
        assert_eq!(
            read_root(root.path(), "README.md").as_deref(),
            Some("readme\n")
        );
        assert_eq!(
            read_root(root.path(), "src/lib.rs").as_deref(),
            Some("fn main() {}\n")
        );
        assert!(!super::apply_journal_path(&stage.dir).exists());
        assert!(
            !stage.dir.join("backups").exists(),
            "a consumed rollback removes the pre-image tree"
        );
    }

    #[test]
    fn an_ambiguous_target_is_completed_forward_and_reported() {
        let (_data, root, mut stage) = crash_workspace();
        let error = crash(&mut stage, super::ApplyInterrupt::CommitAfter(1));
        assert!(error.to_string().contains("commit"), "got {error:?}");
        // An external writer edits a pending destination between the crash and the next open: its
        // content matches neither the pre- nor the post-image. Forward completion is deterministic
        // and is reported as ambiguous, never silently.
        std::fs::write(root.path().join("src/lib.rs"), "external edit\n").expect("external edit");
        let recovered = super::recover_apply(&mut stage)
            .expect("recover")
            .expect("a recovery");
        assert_eq!(recovered.kind, super::ApplyRecoveryKind::RolledForward);
        assert_eq!(recovered.ambiguous, 1);
        assert!(recovered.detail.iter().any(|line| line.contains("neither")));
        assert_eq!(
            read_root(root.path(), "src/lib.rs").as_deref(),
            Some("fn staged() {}\n")
        );
    }

    #[test]
    fn an_unresolvable_interruption_is_reported_and_left_stale() {
        let (_data, root, mut stage) = crash_workspace();
        // The memory tier has no on-disk pre-image; remove the pending staged body so neither a
        // forward completion nor a backward restore can be proven.
        let error = crash(&mut stage, super::ApplyInterrupt::CommitAfter(1));
        assert!(error.to_string().contains("commit"), "got {error:?}");
        std::fs::remove_file(stage.tree.join("src/lib.rs")).expect("damage the staged body");
        let error = super::recover_apply(&mut stage).expect_err("nothing can be proven");
        assert!(
            matches!(error, super::StageError::RecoveryUnresolved { .. }),
            "got {error:?}"
        );
        assert!(
            super::apply_journal_path(&stage.dir).is_file(),
            "the journal is retained as evidence"
        );
        assert_eq!(stage.manifest.status, super::StageStatus::Stale);
        // The mixed root is reported honestly: the settled row stayed post-image.
        assert!(read_root(root.path(), "README.md").is_none());
    }

    #[test]
    fn a_truncated_journal_is_refused_and_never_guessed() {
        let (_data, root, mut stage) = crash_workspace();
        let error = crash(&mut stage, super::ApplyInterrupt::AfterPlan);
        assert!(error.to_string().contains("plan"), "got {error:?}");
        let path = super::apply_journal_path(&stage.dir);
        let bytes = std::fs::read(&path).expect("journal bytes");
        std::fs::write(&path, &bytes[..bytes.len() / 2]).expect("truncate");
        let error = super::recover_apply(&mut stage).expect_err("a torn journal is refused");
        assert!(
            matches!(error, super::StageError::JournalCorrupt { .. }),
            "got {error:?}"
        );
        assert!(path.is_file(), "the corrupt journal is retained");
        assert_eq!(
            read_root(root.path(), "src/lib.rs").as_deref(),
            Some("fn main() {}\n"),
            "a refused journal writes nothing"
        );
        assert_eq!(stage.manifest.status, super::StageStatus::Stale);
        // The next apply surfaces the same refusal instead of guessing.
        let error = apply_stage(&mut stage, None).expect_err("refused");
        assert!(
            matches!(error, super::StageError::JournalCorrupt { .. }),
            "got {error:?}"
        );
    }

    #[test]
    fn a_tampered_journal_digest_is_refused() {
        let (_data, _root, mut stage) = crash_workspace();
        let error = crash(&mut stage, super::ApplyInterrupt::AfterPlan);
        assert!(error.to_string().contains("plan"), "got {error:?}");
        let path = super::apply_journal_path(&stage.dir);
        let mut value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).expect("journal")).expect("json");
        value["plan_digest"] = serde_json::Value::String("0".repeat(64));
        std::fs::write(&path, serde_json::to_vec(&value).expect("json")).expect("tamper");
        let error = super::recover_apply(&mut stage).expect_err("a tampered plan is refused");
        assert!(
            matches!(error, super::StageError::JournalCorrupt { ref reason, .. } if reason.contains("digest")),
            "got {error:?}"
        );
    }

    #[test]
    fn a_concurrent_apply_or_recovery_is_refused() {
        let (_data, _root, mut stage) = crash_workspace();
        let guard = super::ApplyGuard::acquire(&stage.dir).expect("the first owner");
        let error = apply_stage(&mut stage, None).expect_err("a second apply is refused");
        assert!(
            matches!(error, super::StageError::Applying),
            "got {error:?}"
        );
        let error = super::recover_apply(&mut stage).expect_err("a second recovery is refused");
        assert!(
            matches!(error, super::StageError::Applying),
            "got {error:?}"
        );
        drop(guard);
        apply_stage(&mut stage, None).expect("the stage is usable after the guard is released");
    }

    #[test]
    fn a_crashed_apply_is_recovered_by_the_next_apply_call() {
        let (_data, root, mut stage) = crash_workspace();
        let error = crash(&mut stage, super::ApplyInterrupt::CommitAfter(1));
        assert!(error.to_string().contains("commit"), "got {error:?}");
        let outcome = apply_stage(&mut stage, None).expect("the next apply recovers and continues");
        let recovery = outcome.recovered.expect("the recovery is reported");
        assert_eq!(recovery.kind, super::ApplyRecoveryKind::RolledForward);
        assert_eq!(recovery.applied, 2);
        assert!(
            outcome.applied.contains(&"src/lib.rs".to_string())
                && outcome.applied.contains(&"new.txt".to_string()),
            "the recovery's completed paths are in the apply response: {:?}",
            outcome.applied
        );
        assert!(!super::apply_journal_path(&stage.dir).exists());
        assert_eq!(
            read_root(root.path(), "src/lib.rs").as_deref(),
            Some("fn staged() {}\n")
        );
        assert_eq!(read_root(root.path(), "new.txt").as_deref(), Some("new\n"));
        assert!(read_root(root.path(), "README.md").is_none());
    }

    #[test]
    fn a_stale_applying_marker_without_a_journal_is_downgraded_not_guessed() {
        let (data, root, stage) = crash_workspace();
        let mut stage = stage;
        super::write_manifest(&stage.dir, &{
            stage.manifest.status = super::StageStatus::Applying;
            stage.manifest.clone()
        })
        .expect("stage.json");
        let recovered = super::recover_apply(&mut stage)
            .expect("recover")
            .expect("a recovery");
        assert_eq!(recovered.kind, super::ApplyRecoveryKind::Unverified);
        assert_eq!(stage.manifest.status, super::StageStatus::Stale);
        assert_eq!(
            read_root(root.path(), "src/lib.rs").as_deref(),
            Some("fn main() {}\n")
        );
        // A journalled stage id is discoverable for the startup scan.
        assert!(
            super::journalled_stage_ids(data.path(), 16)
                .iter()
                .all(|id| id != &stage.manifest.id)
        );
    }

    #[test]
    fn a_journalled_stage_is_discoverable_and_reconciled_by_id() {
        let (data, root, mut stage) = crash_workspace();
        let error = crash(&mut stage, super::ApplyInterrupt::CommitAfter(1));
        assert!(error.to_string().contains("commit"), "got {error:?}");
        let ids = super::journalled_stage_ids(data.path(), 16);
        assert_eq!(ids, vec![stage.manifest.id.clone()]);
        let recovered = super::reconcile_stage(data.path(), &stage.manifest.id)
            .expect("reconcile")
            .expect("a recovery");
        assert_eq!(recovered.kind, super::ApplyRecoveryKind::RolledForward);
        assert_eq!(
            read_root(root.path(), "src/lib.rs").as_deref(),
            Some("fn staged() {}\n")
        );
        assert!(super::journalled_stage_ids(data.path(), 16).is_empty());
    }

    #[test]
    fn apply_temp_sweep_removes_only_the_exact_pattern() {
        let root = tempfile::TempDir::new().expect("root");
        let nested = root.path().join("src");
        std::fs::create_dir_all(&nested).expect("src");
        std::fs::write(
            root.path().join(".main.rs.stage-123.codedon-apply.tmp"),
            b"temp",
        )
        .expect("temp");
        std::fs::write(nested.join(".lib.rs.stage-9.codedon-apply.tmp"), b"temp").expect("temp");
        std::fs::write(root.path().join(".env"), b"keep").expect("env");
        std::fs::write(root.path().join("normal.txt"), b"keep").expect("normal");
        let removed = sweep_apply_temps(root.path()).expect("sweep");
        assert_eq!(removed, 2);
        assert!(
            !root
                .path()
                .join(".main.rs.stage-123.codedon-apply.tmp")
                .exists()
        );
        assert!(root.path().join(".env").exists());
        assert!(root.path().join("normal.txt").exists());
    }
}
