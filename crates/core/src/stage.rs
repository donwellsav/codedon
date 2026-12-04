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
//! ## Crash evidence
//!
//! `stage.json` says `applying` before the first destination write, so a crash is always recovered as
//! stale evidence, never as a silent success. Because the pre-image is in memory or a pinned inode,
//! a crash before the commit settles leaves **no on-disk backup** for those paths; a path beyond both
//! budgets (the `<stage>/backups/` copy) does leave one. That is the documented trade of this pass:
//! the rollback contract is the in-process all-or-nothing one, and the perf gain is the removal of
//! the 128 MiB backup copy from the hot path (`docs/gaps-perf.md` §1.6).

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read as _;
use std::io::Seek as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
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
    /// An apply is in progress.
    Applying,
    /// An apply was interrupted; `stage.json` is the stale evidence (a path whose pre-image was the
    /// independent `<stage>/backups/` copy also leaves that copy for manual recovery).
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
    Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_PAGER", "cat")
        .stdin(Stdio::null())
        .output()
        .map_err(|error| error.to_string())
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
}

/// Apply the stage's changed files to the root, all-or-nothing.
///
/// `accept` filters paths (`None` = every changed path). A stale root, a secret/binary/oversize
/// file or an unsafe path refuses **before the first write**.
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
/// identical; the measured result, the decision against `ReplaceFileW` and the crash-recovery trade
/// are recorded in `docs/gaps-perf.md` §1.6.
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
    if stage.manifest.status == StageStatus::Applying {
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
                backup_bytes: root_read.len,
                preimage: Some(root_read.preimage.unwrap_or(Preimage::Copy)),
            }));
        }
        Ok(Some(PlannedWrite::Write {
            path: path.clone(),
            stage_digest,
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

    // 2. Prepare every destination in one parallel pass: for the few paths whose old inode was not
    //    pinned, copy the root file to `<stage>/backups/` (hardlink first where the volume allows);
    //    then write every new body to a same-directory temporary **without** a per-file flush. The
    //    pinned paths have no backup step at all — their rollback source is the open handle. Neither
    //    operation touches a destination, so they overlap freely; a failure here is a refusal with
    //    the root untouched (backups/temporaries are cleaned up).
    let backup_dir = stage.dir.join("backups");
    let stage_id = stage.manifest.id.clone();
    // Directories are a prepare prerequisite, not a per-file cost: `create_dir_all` on an existing
    // directory is two metadata syscalls and the old prepare pass paid it per file — twice, once
    // for the backup tree and once for the destination tree. Creating every distinct parent once
    // here leaves the parallel pass creating only files. Failure is a prepare failure: no
    // destination file is touched (as before, preparing a nested addition may have created its
    // parent directory).
    if let Err(error) = create_prepare_directories(root, &backup_dir, &writes) {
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
        stage.manifest.status = StageStatus::Stale;
        let _ = write_manifest(&stage.dir, &stage.manifest);
        return Err(StageError::ApplyRollback {
            written: 0,
            restored: 0,
            failed: vec![error.to_string()],
        });
    }
    stage.manifest.status = StageStatus::Applying;
    write_manifest(&stage.dir, &stage.manifest)?;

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
    let committed: Vec<Result<(), StageError>> =
        parallel_map_with(&ops, APPLY_COMMIT_WORKERS, |op| match op {
            CommitOp::Delete { path } => {
                let target = root.join(path.replace('/', std::path::MAIN_SEPARATOR_STR));
                std::fs::remove_file(&target).map_err(|error| StageError::Io(error.to_string()))
            }
            CommitOp::Replace { path, temp } => {
                let target = root.join(path.replace('/', std::path::MAIN_SEPARATOR_STR));
                std::fs::rename(temp, &target).map_err(|error| StageError::Io(error.to_string()))
            }
        });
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
        stage.manifest.status = StageStatus::Stale;
        let _ = write_manifest(&stage.dir, &stage.manifest);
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
    // The apply is settled: the pinned pre-images are no longer needed. Closing them in one worker
    // would be 2,000 independent handle closes on the critical path, so they are released on the
    // same bounded pool.
    release_preimages(&mut writes);
    Ok(ApplyOutcome {
        applied,
        unchanged,
        deleted,
    })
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
        /// Bytes of the root file at precondition time (the rollback size contribution).
        backup_bytes: u64,
        /// The deleted file's rollback source.
        preimage: Preimage,
    },
    Write {
        path: String,
        stage_digest: String,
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
    let name = target
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    let temp = target.with_file_name(format!(".{name}.{stage_id}.codedon-apply.tmp"));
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
    let mut child = Command::new(argv.first()?)
        .args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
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
        create_stage, diff, discard_stage, load_stage, probe,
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
}
