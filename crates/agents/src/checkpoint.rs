//! Bounded pre-turn workspace checkpoints for cause-attributed undo.
//!
//! The checkpoint is captured **before** a turn starts. It copies regular files from the session
//! cwd under hard caps (2,000 files, 64 MiB total, 4 MiB each; `.git` and symlinks are skipped).
//! Files the core secret classifier flags by path or content are skipped, never copied into the
//! engine data directory. It never deletes files on undo: restoring a checkpoint only rewrites files
//! that were present before the turn, while files created during the turn are reported and kept.
//! Retention keeps the newest 20 sessions and 5 turns per session. That is a deliberate safety
//! limit, not a claim of a full filesystem snapshot.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use codedon_model::RootRelativePath;
use serde::{Deserialize, Serialize};

/// Maximum regular files captured in one checkpoint.
pub const MAX_FILES: usize = 2_000;
/// Maximum total bytes captured.
pub const MAX_BYTES: u64 = 64 * 1024 * 1024;
/// Maximum bytes in one file (larger files are skipped and reported).
pub const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// Directory names never descended into: VCS metadata, dependency caches and generated build trees.
/// They are not hand-edited source and would otherwise consume the file/byte caps before `src/`.
const SKIP_DIRS: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    ".venv",
    "venv",
    "__pycache__",
    ".next",
    ".svelte-kit",
    ".gradle",
];
/// Turns kept per session.
pub const KEEP_TURNS: usize = 5;
/// Sessions kept under the checkpoint root.
pub const KEEP_SESSIONS: usize = 20;
/// Wall-clock budget for one capture; prompt latency stays bounded and truncation is reported.
pub const CAPTURE_BUDGET: Duration = Duration::from_secs(2);

/// One captured file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckpointFile {
    /// Root-relative path with forward slashes.
    pub path: String,
    /// Size in bytes.
    pub bytes: u64,
}

/// The manifest beside the copied files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckpointManifest {
    /// Captured files.
    pub files: Vec<CheckpointFile>,
    /// Files skipped because they were too large or the caps were exhausted.
    pub skipped: u64,
    /// True when a cap stopped the walk.
    pub truncated: bool,
}

/// A changed file in the preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedFile {
    /// Root-relative path.
    pub path: String,
    /// `modified` or `deleted`.
    pub status: String,
    /// Lines added in the current file (0 for deleted files).
    pub insertions: u64,
    /// Lines removed from the checkpoint (all lines for a deleted file).
    pub deletions: u64,
}

/// The preview of one checkpoint against the current cwd.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckpointPreview {
    /// Always true for this type (an absent checkpoint is a `None` at the service boundary).
    pub available: bool,
    /// Files that differ from the checkpoint.
    pub files: Vec<ChangedFile>,
    /// Files present now but absent from the checkpoint (kept on undo).
    pub created: Vec<String>,
    /// True when the checkpoint itself hit a cap.
    pub truncated: bool,
    /// Files skipped at capture.
    pub skipped: u64,
}

/// The result of restoring.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckpointRestore {
    /// Files rewritten.
    pub restored: Vec<String>,
    /// Files created after the checkpoint that were left in place.
    pub created_kept: Vec<String>,
    /// Files created after the checkpoint that the caller explicitly removed.
    pub removed: Vec<String>,
    /// The original capture's skipped count, for the honest note.
    pub skipped: u64,
}

/// Capture the cwd into `store` (which must not already exist).
pub fn capture(root: &Path, store: &Path) -> std::io::Result<CheckpointManifest> {
    capture_with_budget(root, store, CAPTURE_BUDGET)
}

/// Capture with an explicit wall-clock budget.
pub fn capture_with_budget(
    root: &Path,
    store: &Path,
    budget: Duration,
) -> std::io::Result<CheckpointManifest> {
    let started = Instant::now();
    std::fs::create_dir_all(store.join("files"))?;
    let mut files = Vec::new();
    let mut skipped = 0_u64;
    let mut total = 0_u64;
    let mut truncated = false;
    walk(
        root,
        root,
        store,
        &mut files,
        &mut skipped,
        &mut total,
        &mut truncated,
        &started,
        budget,
    )?;
    let manifest = CheckpointManifest {
        files,
        skipped,
        truncated,
    };
    let temp = store.join("manifest.json.tmp");
    {
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(&serde_json::to_vec_pretty(&manifest)?)?;
        file.sync_all()?;
    }
    std::fs::rename(temp, store.join("manifest.json"))?;
    Ok(manifest)
}

// The recursive walker threads its accumulator/budget state explicitly; a context struct would
// only rename the same nine values and obscure the recursion.
#[allow(clippy::too_many_arguments)]
fn walk(
    root: &Path,
    dir: &Path,
    store: &Path,
    files: &mut Vec<CheckpointFile>,
    skipped: &mut u64,
    total: &mut u64,
    truncated: &mut bool,
    started: &Instant,
    budget: Duration,
) -> std::io::Result<()> {
    let entries = std::fs::read_dir(dir)?;
    for entry in entries {
        if started.elapsed() >= budget {
            *truncated = true;
            return Ok(());
        }
        let entry = entry?;
        let path = entry.path();
        let metadata = entry.metadata()?;
        if metadata.file_type().is_symlink() {
            *skipped += 1;
            continue;
        }
        if metadata.is_dir() {
            if SKIP_DIRS.contains(&entry.file_name().to_string_lossy().as_ref()) {
                *skipped += 1;
                continue;
            }
            walk(
                root, &path, store, files, skipped, total, truncated, started, budget,
            )?;
            continue;
        }
        if !metadata.is_file() {
            *skipped += 1;
            continue;
        }
        if files.len() >= MAX_FILES || *total + metadata.len() > MAX_BYTES {
            *skipped += 1;
            *truncated = true;
            continue;
        }
        if metadata.len() > MAX_FILE_BYTES {
            *skipped += 1;
            continue;
        }
        let relative = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let Ok(root_relative) = RootRelativePath::parse(&relative) else {
            *skipped += 1;
            continue;
        };
        if codedon_core::secret::classify_path(&root_relative, cfg!(windows)).is_some() {
            *skipped += 1;
            continue;
        }
        let bytes = std::fs::read(&path)?;
        if codedon_core::secret::classify_content(&root_relative, &bytes).is_some() {
            *skipped += 1;
            continue;
        }
        let destination = store.join("files").join(&relative);
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&destination, &bytes)?;
        *total += metadata.len();
        files.push(CheckpointFile {
            path: relative,
            bytes: metadata.len(),
        });
    }
    Ok(())
}

fn line_count(bytes: &[u8]) -> u64 {
    bytes.iter().filter(|byte| **byte == b'\n').count() as u64
        + u64::from(!bytes.is_empty() && !bytes.ends_with(b"\n"))
}

fn line_stats(before: &[u8], after: &[u8]) -> (u64, u64) {
    let (Ok(before), Ok(after)) = (std::str::from_utf8(before), std::str::from_utf8(after)) else {
        return (0, 0);
    };
    let diff = similar::TextDiff::from_lines(before, after);
    let mut insertions = 0_u64;
    let mut deletions = 0_u64;
    for change in diff.iter_all_changes() {
        match change.tag() {
            similar::ChangeTag::Insert => insertions += 1,
            similar::ChangeTag::Delete => deletions += 1,
            similar::ChangeTag::Equal => {}
        }
    }
    (insertions, deletions)
}

/// Compare the checkpoint with the current cwd.
pub fn preview(root: &Path, store: &Path) -> std::io::Result<Option<CheckpointPreview>> {
    let Some(manifest) = read_manifest(store)? else {
        return Ok(None);
    };
    let mut files = Vec::new();
    let known: BTreeMap<&str, &CheckpointFile> = manifest
        .files
        .iter()
        .map(|file| (file.path.as_str(), file))
        .collect();
    for file in &manifest.files {
        let Some(current) = resolve_within(root, &file.path) else {
            continue;
        };
        if !current.is_file() {
            let saved = std::fs::read(store.join("files").join(&file.path)).unwrap_or_default();
            let deletions = saved.iter().filter(|byte| **byte == b'\n').count() as u64
                + u64::from(!saved.is_empty() && !saved.ends_with(b"\n"));
            files.push(ChangedFile {
                path: file.path.clone(),
                status: "deleted".to_string(),
                insertions: 0,
                deletions,
            });
            continue;
        }
        let saved_path = store.join("files").join(&file.path);
        let saved = std::fs::read(&saved_path).ok();
        let current_bytes = std::fs::read(&current).ok();
        if saved.as_deref() != current_bytes.as_deref() {
            let (insertions, deletions) = match (saved.as_deref(), current_bytes.as_deref()) {
                (Some(before), Some(after)) => line_stats(before, after),
                (Some(before), None) => (0, line_count(before)),
                (None, Some(after)) => (line_count(after), 0),
                (None, None) => (0, 0),
            };
            files.push(ChangedFile {
                path: file.path.clone(),
                status: "modified".to_string(),
                insertions,
                deletions,
            });
        }
    }
    let mut created = Vec::new();
    collect_created(root, root, &known, &mut created, 0);
    Ok(Some(CheckpointPreview {
        available: true,
        files,
        created,
        truncated: manifest.truncated,
        skipped: manifest.skipped,
    }))
}

fn collect_created(
    root: &Path,
    dir: &Path,
    known: &BTreeMap<&str, &CheckpointFile>,
    created: &mut Vec<String>,
    depth: usize,
) {
    if depth > 32 || created.len() >= MAX_FILES {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if metadata.file_type().is_symlink() {
            continue;
        }
        if metadata.is_dir() {
            if SKIP_DIRS.contains(&entry.file_name().to_string_lossy().as_ref()) {
                continue;
            }
            collect_created(root, &path, known, created, depth + 1);
            continue;
        }
        if !metadata.is_file() {
            continue;
        }
        let relative = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        if !known.contains_key(relative.as_str()) {
            created.push(relative);
        }
    }
}

/// Restore every checked-in file. Created files are kept unless the caller names exact previewed
/// paths in `remove_created`.
pub fn restore(
    root: &Path,
    store: &Path,
    remove_created: &[String],
) -> std::io::Result<Option<CheckpointRestore>> {
    let Some(manifest) = read_manifest(store)? else {
        return Ok(None);
    };
    let mut restored = Vec::new();
    for file in &manifest.files {
        let Some(destination) = resolve_within(root, &file.path) else {
            continue;
        };
        let saved = store.join("files").join(&file.path);
        let Ok(bytes) = std::fs::read(&saved) else {
            continue;
        };
        let current = std::fs::read(&destination).ok();
        if current.as_deref() == Some(bytes.as_slice()) {
            continue;
        }
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&destination, &bytes)?;
        restored.push(file.path.clone());
    }
    let known: BTreeMap<&str, &CheckpointFile> = manifest
        .files
        .iter()
        .map(|file| (file.path.as_str(), file))
        .collect();
    let mut created = Vec::new();
    collect_created(root, root, &known, &mut created, 0);
    // Removal is opt-in and limited to the exact paths the preview listed as created. A caller
    // cannot turn undo into arbitrary deletion.
    let mut removed = Vec::new();
    for path in remove_created {
        if !created.contains(path) || !safe_relative(path) {
            continue;
        }
        let Some(target) = resolve_within(root, path) else {
            continue;
        };
        if target.is_file() && std::fs::remove_file(&target).is_ok() {
            removed.push(path.clone());
        }
    }
    let created_kept = created
        .into_iter()
        .filter(|path| !removed.contains(path))
        .collect();
    Ok(Some(CheckpointRestore {
        restored,
        created_kept,
        removed,
        skipped: manifest.skipped,
    }))
}

fn safe_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.starts_with('\\')
        && !path
            .split('/')
            .any(|part| part == ".." || part == "." || part.is_empty())
        && RootRelativePath::parse(path).is_ok()
}

/// Resolve a relative path below `root`, refusing any component that is currently a symlink.
///
/// Capture skips symlinks, but a turn can replace a directory with one before undo runs; without
/// this check the restore would follow it outside the session cwd.
fn resolve_within(root: &Path, relative: &str) -> Option<PathBuf> {
    if !safe_relative(relative) {
        return None;
    }
    let mut current = root.to_path_buf();
    for part in relative.split('/') {
        current.push(part);
        match std::fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() => return None,
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }
    Some(current)
}

/// Keep the newest `keep` turn directories below one session store.
pub fn prune_session(session_store: &Path, keep: usize) -> std::io::Result<()> {
    prune_dirs(session_store, keep)
}

/// Keep the newest `keep_sessions` session directories, and `KEEP_TURNS` turns in each.
pub fn prune_root(root: &Path, keep_sessions: usize) -> std::io::Result<()> {
    prune_dirs(root, keep_sessions)?;
    let Ok(entries) = std::fs::read_dir(root) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            let _ = prune_session(&entry.path(), KEEP_TURNS);
        }
    }
    Ok(())
}

fn prune_dirs(parent: &Path, keep: usize) -> std::io::Result<()> {
    let Ok(entries) = std::fs::read_dir(parent) else {
        return Ok(());
    };
    let mut dirs: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| {
            let modified = entry.metadata().ok()?.modified().ok()?;
            Some((modified, entry.path()))
        })
        .collect();
    dirs.sort_by_key(|left| std::cmp::Reverse(left.0));
    for (_, path) in dirs.into_iter().skip(keep) {
        let _ = std::fs::remove_dir_all(path);
    }
    Ok(())
}

fn read_manifest(store: &Path) -> std::io::Result<Option<CheckpointManifest>> {
    match std::fs::read(store.join("manifest.json")) {
        Ok(bytes) => {
            let mut manifest: CheckpointManifest = serde_json::from_slice(&bytes)?;
            // The manifest lives on disk; a tampered entry must never make preview/restore touch a
            // path outside the session cwd.
            let before = manifest.files.len();
            manifest.files.retain(|file| safe_relative(&file.path));
            manifest.skipped += u64::try_from(before - manifest.files.len()).unwrap_or(0);
            Ok(Some(manifest))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::{KEEP_TURNS, capture, preview, prune_root, prune_session, restore};

    #[test]
    fn previews_and_restores_without_deleting_created_files() {
        let workspace = tempfile::TempDir::new().expect("workspace");
        let store = tempfile::TempDir::new().expect("store");
        std::fs::create_dir_all(workspace.path().join("src")).expect("src");
        std::fs::write(workspace.path().join("src/a.rs"), b"before").expect("a");
        std::fs::write(workspace.path().join("src/b.rs"), b"keep").expect("b");
        let manifest = capture(workspace.path(), store.path()).expect("capture");
        assert_eq!(manifest.files.len(), 2);

        std::fs::write(workspace.path().join("src/a.rs"), b"after").expect("a2");
        std::fs::remove_file(workspace.path().join("src/b.rs")).expect("remove b");
        std::fs::write(workspace.path().join("src/new.rs"), b"new").expect("new");

        let preview = preview(workspace.path(), store.path())
            .expect("preview")
            .expect("checkpoint");
        assert_eq!(preview.files.len(), 2);
        assert!(
            preview
                .files
                .iter()
                .any(|file| file.path == "src/a.rs" && file.status == "modified")
        );
        assert!(
            preview
                .files
                .iter()
                .any(|file| file.path == "src/b.rs" && file.status == "deleted")
        );
        assert_eq!(preview.created, vec!["src/new.rs".to_string()]);

        let restored = restore(workspace.path(), store.path(), &["src/new.rs".to_string()])
            .expect("restore")
            .expect("checkpoint");
        assert_eq!(restored.restored.len(), 2);
        assert_eq!(
            std::fs::read(workspace.path().join("src/a.rs")).expect("a"),
            b"before"
        );
        assert_eq!(
            std::fs::read(workspace.path().join("src/b.rs")).expect("b"),
            b"keep"
        );
        assert!(
            !workspace.path().join("src/new.rs").is_file(),
            "an explicitly named created file is removed"
        );
        assert_eq!(restored.removed, vec!["src/new.rs".to_string()]);
        assert!(restored.created_kept.is_empty());
    }

    #[test]
    fn skips_git_and_large_files() {
        let workspace = tempfile::TempDir::new().expect("workspace");
        let store = tempfile::TempDir::new().expect("store");
        std::fs::create_dir_all(workspace.path().join(".git")).expect("git");
        std::fs::write(workspace.path().join(".git/HEAD"), b"ref").expect("head");
        std::fs::create_dir_all(workspace.path().join("target/debug")).expect("target");
        std::fs::write(workspace.path().join("target/debug/build.bin"), b"artifact")
            .expect("build");
        std::fs::write(
            workspace.path().join("big.bin"),
            vec![0_u8; 5 * 1024 * 1024],
        )
        .expect("big");
        std::fs::write(workspace.path().join("small.txt"), b"small").expect("small");
        let manifest = capture(workspace.path(), store.path()).expect("capture");
        assert_eq!(manifest.files.len(), 1);
        assert_eq!(manifest.files[0].path, "small.txt");
        assert!(manifest.skipped >= 3);
    }

    #[test]
    fn secret_files_are_never_copied() {
        let workspace = tempfile::TempDir::new().expect("workspace");
        let store = tempfile::TempDir::new().expect("store");
        std::fs::write(workspace.path().join(".env"), b"TOKEN=abcdef").expect("env");
        std::fs::write(
            workspace.path().join("server.pem"),
            b"-----BEGIN PRIVATE KEY-----\nabc\n-----END PRIVATE KEY-----",
        )
        .expect("pem");
        std::fs::write(workspace.path().join("main.rs"), b"fn main() {}").expect("main");
        let manifest = capture(workspace.path(), store.path()).expect("capture");
        assert_eq!(manifest.files.len(), 1);
        assert_eq!(manifest.files[0].path, "main.rs");
        assert!(manifest.skipped >= 2);
        assert!(!store.path().join("files/.env").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_directory_is_not_followed_on_restore() {
        let workspace = tempfile::TempDir::new().expect("workspace");
        let store = tempfile::TempDir::new().expect("store");
        let outside = tempfile::TempDir::new().expect("outside");
        std::fs::create_dir_all(workspace.path().join("src")).expect("src");
        std::fs::write(workspace.path().join("src/main.rs"), b"before").expect("main");
        capture(workspace.path(), store.path()).expect("capture");
        std::fs::remove_dir_all(workspace.path().join("src")).expect("remove src");
        std::os::unix::fs::symlink(outside.path(), workspace.path().join("src")).expect("symlink");
        restore(workspace.path(), store.path(), &[]).expect("restore");
        assert!(
            !outside.path().join("main.rs").exists(),
            "restore followed a symlinked directory outside the cwd"
        );
    }

    #[test]
    fn a_zero_budget_capture_reports_truncation() {
        let workspace = tempfile::TempDir::new().expect("workspace");
        let store = tempfile::TempDir::new().expect("store");
        std::fs::write(workspace.path().join("main.rs"), b"fn main() {}").expect("main");
        let manifest =
            super::capture_with_budget(workspace.path(), store.path(), std::time::Duration::ZERO)
                .expect("capture");
        assert!(manifest.truncated);
        assert!(manifest.files.is_empty());
    }

    #[test]
    fn a_tampered_manifest_cannot_restore_outside_the_cwd() {
        let workspace = tempfile::TempDir::new().expect("workspace");
        let store = tempfile::TempDir::new().expect("store");
        std::fs::create_dir_all(workspace.path().join("src")).expect("src");
        std::fs::write(workspace.path().join("src/main.rs"), b"before").expect("main");
        capture(workspace.path(), store.path()).expect("capture");
        let outside = workspace
            .path()
            .parent()
            .expect("parent")
            .join("escaped.txt");
        let _ = std::fs::remove_file(&outside);
        std::fs::create_dir_all(store.path().join("files/..")).ok();

        let manifest = serde_json::json!({
            "files": [
                {"path": "../escaped.txt", "bytes": 4},
                {"path": "src/main.rs", "bytes": 6}
            ],
            "skipped": 0,
            "truncated": false
        });
        std::fs::write(
            store.path().join("manifest.json"),
            serde_json::to_vec(&manifest).expect("manifest"),
        )
        .expect("write manifest");
        let preview = preview(workspace.path(), store.path())
            .expect("preview")
            .expect("checkpoint");
        assert!(
            preview
                .files
                .iter()
                .all(|file| file.path != "../escaped.txt")
        );
        restore(workspace.path(), store.path(), &[]).expect("restore");
        assert!(!outside.is_file(), "tampered path escaped the cwd");
    }

    #[test]
    fn retention_keeps_the_newest_turns_and_sessions() {
        let root = tempfile::TempDir::new().expect("root");
        let session = root.path().join("sess-1");
        std::fs::create_dir_all(&session).expect("session");
        for turn in 0..(KEEP_TURNS + 2) {
            let dir = session.join(format!("turn-{turn}"));
            std::fs::create_dir_all(&dir).expect("turn");
            std::fs::write(dir.join("manifest.json"), b"{}").expect("manifest");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        prune_session(&session, KEEP_TURNS).expect("prune");
        assert_eq!(
            std::fs::read_dir(&session).expect("read").count(),
            KEEP_TURNS
        );

        for index in 0..5 {
            let dir = root.path().join(format!("sess-{index}"));
            std::fs::create_dir_all(&dir).expect("session");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        prune_root(root.path(), 2).expect("prune root");
        assert_eq!(std::fs::read_dir(root.path()).expect("read").count(), 2);
    }
}
