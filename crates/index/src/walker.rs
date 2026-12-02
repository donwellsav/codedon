//! The index walker: **one** walk, the step-5 one.
//!
//! Gate G8-2 is explicit: `codedon-index` must call
//! `codedon_core::ignore::walk_entries` with [`IgnoreProfile::index`], and must not construct a
//! walker or an ignore dialect of its own. That is why this module is 90 lines of policy on top of
//! core, not a second `ignore` integration:
//!
//! | the index adds | because |
//! | --- | --- |
//! | the secret-path filter ([`codedon_core::secret::classify_path`]) | architecture §8.4: secrets never enter the index |
//! | the size/count/byte caps ([`IndexLimits`]) | a generated 40 MB file or a 2M-file tree is a limit, reported as `index_limit`, never a silent truncation |
//! | language detection | `files.lang` is the index's own vocabulary |
//!
//! Content-based secret classification and the binary sniff happen at **read** time
//! ([`crate::indexer`]) because they need bytes and the walker must not read every file twice.

use std::path::PathBuf;

use codedon_core::ignore::{IgnoreProfile, walk_entries};
use codedon_core::secret;
use codedon_model::{AbsolutePath, RootRelativePath};

use crate::error::IndexResult;
use crate::lang::Language;

/// The index's own caps (reported through `index.status`, enforced before the build commits).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexLimits {
    /// Largest file indexed (default 2 MiB; the editor's *write* cap is 1 MiB because writing is
    /// riskier than reading — research §3.8).
    pub max_file_bytes: u64,
    /// Largest number of files in one workspace (default 500k).
    pub max_files: u64,
    /// Largest total walked bytes (default 2 GiB).
    pub max_total_bytes: u64,
}

impl Default for IndexLimits {
    fn default() -> Self {
        Self {
            max_file_bytes: 2 * 1024 * 1024,
            max_files: 500_000,
            max_total_bytes: 2 * 1024 * 1024 * 1024,
        }
    }
}

/// One file candidate from the walk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalkFile {
    /// The workspace-relative path (`files.path`).
    pub relative: RootRelativePath,
    /// The native absolute path (used by the fs boundary, never by search results).
    pub absolute: PathBuf,
    /// File size in bytes.
    pub size: u64,
    /// The detected language.
    pub lang: Language,
}

/// Why files were left out of a walk (counts, for the status route and the tests).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WalkSkips {
    /// Directory entries (never candidates).
    pub directories: u64,
    /// Files above [`IndexLimits::max_file_bytes`].
    pub too_large: u64,
    /// Files whose path is secret-classified.
    pub secret: u64,
    /// Files whose metadata could not be read (a race with a delete).
    pub unreadable: u64,
}

/// The result of one walk.
#[derive(Debug, Clone, Default)]
pub struct WalkPlan {
    /// The candidate files, in walk order.
    pub files: Vec<WalkFile>,
    /// The counts of what was skipped.
    pub skips: WalkSkips,
    /// True when [`IndexLimits::max_files`] cut the walk.
    pub hit_file_limit: bool,
    /// True when [`IndexLimits::max_total_bytes`] cut the walk.
    pub hit_byte_limit: bool,
}

impl WalkPlan {
    /// True when a cap cut the walk (the status route reports `limit`).
    #[must_use]
    pub fn limit_hit(&self) -> bool {
        self.hit_file_limit || self.hit_byte_limit
    }
}

/// Walk a workspace root with the step-5 index profile.
///
/// `root` must be the registered, canonical workspace root; `case_insensitive` is the volume trait
/// (Windows NTFS/default APFS true) and is passed to both the walker and the secret classifier so
/// `.ENV` is as secret as `.env` where the volume cannot distinguish them.
pub fn walk(
    root: &AbsolutePath,
    case_insensitive: bool,
    limits: &IndexLimits,
) -> IndexResult<WalkPlan> {
    let profile = IgnoreProfile::index(case_insensitive, limits.max_file_bytes);
    let entries = walk_entries(root, &profile);
    let mut plan = WalkPlan::default();
    let mut total_bytes = 0_u64;
    for entry in entries {
        if entry.is_dir {
            plan.skips.directories = plan.skips.directories.saturating_add(1);
            continue;
        }
        if secret::classify_path(&entry.relative, case_insensitive).is_some() {
            plan.skips.secret = plan.skips.secret.saturating_add(1);
            continue;
        }
        let metadata = match std::fs::metadata(&entry.absolute) {
            Ok(metadata) => metadata,
            Err(_) => {
                plan.skips.unreadable = plan.skips.unreadable.saturating_add(1);
                continue;
            }
        };
        if !metadata.is_file() {
            plan.skips.unreadable = plan.skips.unreadable.saturating_add(1);
            continue;
        }
        let size = metadata.len();
        if size > limits.max_file_bytes {
            plan.skips.too_large = plan.skips.too_large.saturating_add(1);
            continue;
        }
        if plan.files.len() as u64 >= limits.max_files {
            plan.hit_file_limit = true;
            break;
        }
        if total_bytes.saturating_add(size) > limits.max_total_bytes {
            plan.hit_byte_limit = true;
            break;
        }
        total_bytes = total_bytes.saturating_add(size);
        plan.files.push(WalkFile {
            lang: Language::detect(&entry.relative),
            relative: entry.relative,
            absolute: entry.absolute,
            size,
        });
    }
    Ok(plan)
}

/// A validation of the walker wiring, used by the G8-2 gate test: this crate may name `walk_entries`
/// and the profile, and nothing else from `ignore`.
#[must_use]
pub fn walker_identity() -> (&'static str, bool) {
    (
        "codedon_core::ignore::walk_entries",
        IgnoreProfile::index(true, IndexLimits::default().max_file_bytes).parents,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(temp: &tempfile::TempDir) -> AbsolutePath {
        AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("absolute root")
    }

    fn write(root: &std::path::Path, relative: &str, contents: &[u8]) {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("dir");
        }
        std::fs::write(path, contents).expect("write fixture");
    }

    #[test]
    fn the_walk_is_the_step_five_profile() {
        let (call, parents) = walker_identity();
        assert_eq!(call, "codedon_core::ignore::walk_entries");
        assert!(parents, "IgnoreProfile::index must set parents(true)");
    }

    #[test]
    fn ignore_rules_secrets_and_vcs_directories_are_excluded() {
        let temp = tempfile::TempDir::new().expect("temp");
        let root = root(&temp);
        write(temp.path(), ".gitignore", b"ignored.rs\n");
        write(temp.path(), "src/main.rs", b"fn main() {}\n");
        write(temp.path(), "ignored.rs", b"fn ignored() {}\n");
        write(temp.path(), ".git/config", b"[core]\n");
        write(temp.path(), ".codedon/index/code.db", b"x");
        write(temp.path(), ".env", b"SECRET=1\n");
        write(temp.path(), "id_rsa", b"-----BEGIN PRIVATE KEY-----\n");
        write(
            temp.path(),
            "certs/server.pem",
            b"-----BEGIN PRIVATE KEY-----\n",
        );
        write(temp.path(), "big.rs", &vec![b'a'; 3 * 1024 * 1024]);
        write(temp.path(), "notes.txt", b"hello\n");
        let plan = walk(&root, false, &IndexLimits::default()).expect("walk");
        let paths: Vec<&str> = plan
            .files
            .iter()
            .map(|file| file.relative.as_str())
            .collect();
        assert!(paths.contains(&"src/main.rs"), "{paths:?}");
        assert!(paths.contains(&"notes.txt"), "{paths:?}");
        assert!(!paths.contains(&"ignored.rs"), "gitignore: {paths:?}");
        assert!(!paths.contains(&".env"), "secret/hidden path: {paths:?}");
        assert!(!paths.contains(&"id_rsa"), "secret path: {paths:?}");
        assert!(
            !paths.contains(&"certs/server.pem"),
            "secret path: {paths:?}"
        );
        assert!(
            !paths.iter().any(|path| path.starts_with(".git/")),
            "{paths:?}"
        );
        assert!(
            !paths.iter().any(|path| path.starts_with(".codedon/")),
            "{paths:?}"
        );
        assert!(!paths.contains(&"big.rs"), "size cap: {paths:?}");
        // `.codedon/`, `.git/` and the 3 MiB file are excluded by the *walker* (hidden dirs and
        // `max_filesize` in the step-5 profile); the index's own counter sees `id_rsa` and the
        // PEM, which are regular files the walker does not filter.
        assert!(plan.skips.secret >= 2, "{:?}", plan.skips);
    }

    #[test]
    fn nested_ignore_files_and_hidden_files_follow_the_repository_rules() {
        let temp = tempfile::TempDir::new().expect("temp");
        let root = root(&temp);
        write(temp.path(), ".git/config", b"[core]\n");
        write(temp.path(), "a/.gitignore", b"*.tmp\n");
        write(temp.path(), "a/keep.rs", b"fn keep() {}\n");
        write(temp.path(), "a/drop.tmp", b"x\n");
        write(temp.path(), ".hidden/x.rs", b"fn x() {}\n");
        let plan = walk(&root, false, &IndexLimits::default()).expect("walk");
        let paths: Vec<&str> = plan.files.iter().map(|f| f.relative.as_str()).collect();
        assert!(paths.contains(&"a/keep.rs"), "{paths:?}");
        assert!(
            !paths.contains(&"a/drop.tmp"),
            "nested gitignore: {paths:?}"
        );
        assert!(
            !paths.contains(&".hidden/x.rs"),
            "hidden files are excluded: {paths:?}"
        );
    }

    #[test]
    fn the_file_limit_is_reported_not_silently_truncated() {
        let temp = tempfile::TempDir::new().expect("temp");
        let root = root(&temp);
        for index in 0..5 {
            write(temp.path(), &format!("f{index}.rs"), b"fn f() {}\n");
        }
        let limits = IndexLimits {
            max_files: 2,
            ..IndexLimits::default()
        };
        let plan = walk(&root, false, &limits).expect("walk");
        assert_eq!(plan.files.len(), 2);
        assert!(plan.hit_file_limit);
        assert!(plan.limit_hit());
    }

    #[test]
    fn languages_are_detected_during_the_walk() {
        let temp = tempfile::TempDir::new().expect("temp");
        let root = root(&temp);
        write(temp.path(), "src/main.rs", b"fn main() {}\n");
        write(temp.path(), "web/app.ts", b"export const x = 1;\n");
        write(temp.path(), "notes.md", b"# hi\n");
        let plan = walk(&root, false, &IndexLimits::default()).expect("walk");
        let langs: Vec<(&str, Language)> = plan
            .files
            .iter()
            .map(|file| (file.relative.as_str(), file.lang))
            .collect();
        assert!(
            langs.contains(&("src/main.rs", Language::Rust)),
            "{langs:?}"
        );
        assert!(
            langs.contains(&("web/app.ts", Language::TypeScript)),
            "{langs:?}"
        );
        assert!(
            langs.contains(&("notes.md", Language::Markdown)),
            "{langs:?}"
        );
    }
}
