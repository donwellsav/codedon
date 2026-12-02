//! The `ignore`-based walker and the per-path matcher shared by the listing and the watcher.
//!
//! One crate owns gitignore semantics ([`ignore`] 0.4.35); nothing here re-implements a glob
//! dialect. Three consumers share it (research §3):
//!
//! | consumer | API | configuration |
//! | --- | --- | --- |
//! | one-level listing (`GET /v1/files`) | [`IgnoreEngine::is_ignored`] over `std::fs::read_dir` | tree profile |
//! | watcher event filter | [`IgnoreEngine::is_ignored`] | tree profile, rebuilt when an ignore file changes |
//! | recursive walk (rescan, later the index) | [`walk_entries`] | index profile (hidden hidden, `parents(true)`) |
//!
//! ## The two measured facts this module encodes
//!
//! 1. **`Gitignore::matched` alone is wrong for a child of an ignored directory** (measured:
//!    `target/x.o` → `false` while `matched_path_or_any_parents` → `true`), so the per-path matcher
//!    is [`ignore::gitignore::IncrementalIgnore`] (new in 0.4.35), whose own resolution walks the
//!    relevant parents.
//! 2. **Hidden files are shown in the tree** (an IDE must show dotfiles), so hidden filtering is
//!    *off* in the tree profile. VCS internals and codedon's own `.codedon/` are filtered by an
//!    explicit component check instead, because `ignore` reads `.git/info/exclude` but does not
//!    skip `.git` itself (measured: `.git/HEAD` was walked).
//!
//! A matcher is a **snapshot at directory granularity**: editing `.gitignore` is not observed until
//! [`IgnoreEngine::rebuild`] is called. The watcher does that when the event path is an ignore file
//! (and still reports the ignore file itself as a changed file).

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use codedon_model::{AbsolutePath, RootRelativePath};
use ignore::{DirEntry, WalkBuilder};

use crate::error::CoreError;
use crate::fs_path;

/// Directories that are never listed, never walked and never readable through the API.
///
/// `.codedon` is codedon's own state directory (marker, index, agent sessions); the VCS names are
/// the git/hg/svn/bzr internals. "What you can see" and "what you can read" agree because the
/// boundary (`crate::boundary`) refuses exactly this set.
pub const FILTERED_DIRS: [&str; 5] = [".git", ".hg", ".svn", ".bzr", ".codedon"];

/// The names of the ignore files whose change requires rebuilding the matcher.
pub const IGNORE_FILE_NAMES: [&str; 3] = [".gitignore", ".ignore", "exclude"];

/// True when `name` is a filtered internal directory under the volume's case rules.
#[must_use]
pub fn is_filtered_dir(name: &str, case_insensitive: bool) -> bool {
    FILTERED_DIRS.iter().any(|filtered| {
        if case_insensitive {
            name.eq_ignore_ascii_case(filtered)
        } else {
            name == *filtered
        }
    })
}

/// True when a root-relative path has any filtered internal directory component.
#[must_use]
pub fn is_filtered_path(relative: &RootRelativePath, case_insensitive: bool) -> bool {
    relative
        .segments()
        .into_iter()
        .any(|segment| is_filtered_dir(segment, case_insensitive))
}

/// True when the event/list path is an ignore file the matcher must be rebuilt for.
#[must_use]
pub fn is_ignore_file(relative: &RootRelativePath) -> bool {
    let name = relative.file_name().unwrap_or_default();
    IGNORE_FILE_NAMES.contains(&name)
}

/// The measured profiles (research §3.2). The tree shows hidden files and reads `.gitignore` only
/// where git would; the index hides hidden files and follows parent ignore files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IgnoreProfile {
    /// Hide dotfiles (index: true, tree: false).
    pub hidden: bool,
    /// Read `.gitignore` from ancestor directories above the root.
    pub parents: bool,
    /// Honour gitignore rules only inside a git repository.
    pub require_git: bool,
    /// Follow symlinks while walking (always false: links are entries, not portals).
    pub follow_links: bool,
    /// Match ignore files case-insensitively (volume trait or `git core.ignorecase`).
    pub case_insensitive: bool,
    /// Skip files larger than this while walking (`None` = no limit).
    pub max_filesize: Option<u64>,
}

impl IgnoreProfile {
    /// The file-tree profile: hidden files visible, root is the boundary, gitignore where git would.
    #[must_use]
    pub const fn tree(case_insensitive: bool) -> Self {
        Self {
            hidden: false,
            parents: false,
            require_git: true,
            follow_links: false,
            case_insensitive,
            max_filesize: None,
        }
    }

    /// The index/walk profile: hidden files hidden, parent ignore files honoured, files capped.
    #[must_use]
    pub const fn index(case_insensitive: bool, max_filesize: u64) -> Self {
        Self {
            hidden: true,
            parents: true,
            require_git: true,
            follow_links: false,
            case_insensitive,
            max_filesize: Some(max_filesize),
        }
    }
}

fn apply_profile(builder: &mut WalkBuilder, profile: &IgnoreProfile) {
    builder
        .hidden(profile.hidden)
        .parents(profile.parents)
        .require_git(profile.require_git)
        .follow_links(profile.follow_links)
        .ignore_case_insensitive(profile.case_insensitive)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .ignore(true)
        .max_filesize(profile.max_filesize);
    let case_insensitive = profile.case_insensitive;
    builder.filter_entry(move |entry: &DirEntry| {
        // Only directories are descended; a file named `.git` is filtered by the boundary rather
        // than the walker, so this predicate only needs the name check.
        if entry.file_type().is_some_and(|kind| kind.is_dir()) {
            let name = entry.file_name().to_string_lossy();
            !is_filtered_dir(&name, case_insensitive)
        } else {
            true
        }
    });
}

/// Build the tree-profile walker for one root (used by the rescan and by tests).
#[must_use]
pub fn tree_walker(root: &AbsolutePath, profile: &IgnoreProfile) -> WalkBuilder {
    let mut builder = WalkBuilder::new(fs_path::native(root));
    apply_profile(&mut builder, profile);
    builder
}

/// Build the index-profile walker for one root.
#[must_use]
pub fn index_walker(root: &AbsolutePath, profile: &IgnoreProfile) -> WalkBuilder {
    tree_walker(root, profile)
}

/// One path a walk yielded (absolute native path plus the root-relative form).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalkEntry {
    /// The absolute path on disk.
    pub absolute: PathBuf,
    /// The workspace-relative path.
    pub relative: RootRelativePath,
    /// True for a directory entry.
    pub is_dir: bool,
}

/// Walk a root with an [`IgnoreProfile`], returning entries (directories included) in walk order.
///
/// This is the rescan/index primitive; the route-level listing is one level and uses `read_dir` +
/// [`IgnoreEngine::is_ignored`] instead (research §3.5). A root that disappears mid-walk yields the
/// entries collected so far, never an error — the watcher treats it as a rescan lapse.
pub fn walk_entries(root: &AbsolutePath, profile: &IgnoreProfile) -> Vec<WalkEntry> {
    let walker = tree_walker(root, profile);
    let mut out = Vec::new();
    for entry in walker.build().flatten() {
        let Some(relative) = relative_of(root, entry.path()) else {
            continue;
        };
        out.push(WalkEntry {
            absolute: entry.path().to_path_buf(),
            relative,
            is_dir: entry.file_type().is_some_and(|kind| kind.is_dir()),
        });
    }
    out
}

/// The root-relative form of an absolute path under `root`, if it is under it.
#[must_use]
pub fn relative_of(root: &AbsolutePath, absolute: &Path) -> Option<RootRelativePath> {
    let absolute = fs_path::model_path(absolute).ok()?;
    absolute.strip_prefix(root)
}

/// A cached per-path ignore matcher for one workspace root.
///
/// The matcher is behind a `Mutex` because [`ignore::gitignore::IncrementalIgnore::matched`] takes
/// `&mut self` (it caches compiled directory matchers). Queries are microseconds after the first
/// call; this is not on the walker's hot path (the walker builds its own matchers).
#[derive(Debug)]
pub struct IgnoreEngine {
    root: AbsolutePath,
    case_insensitive: bool,
    matcher: Mutex<ignore::IncrementalIgnore>,
}

impl IgnoreEngine {
    /// Build the tree-profile matcher for a root.
    pub fn new(root: &AbsolutePath, case_insensitive: bool) -> Result<Self, CoreError> {
        let matcher = build_matcher(root, case_insensitive)?;
        Ok(Self {
            root: root.clone(),
            case_insensitive,
            matcher: Mutex::new(matcher),
        })
    }

    /// The root this matcher belongs to.
    #[must_use]
    pub fn root(&self) -> &AbsolutePath {
        &self.root
    }

    /// True when this workspace is matched case-insensitively.
    #[must_use]
    pub const fn case_insensitive(&self) -> bool {
        self.case_insensitive
    }

    /// Reload the matcher (called when an ignore file changed, and on a rescan).
    pub fn rebuild(&self) -> Result<(), CoreError> {
        let matcher = build_matcher(&self.root, self.case_insensitive)?;
        if let Ok(mut guard) = self.matcher.lock() {
            *guard = matcher;
        }
        Ok(())
    }

    /// True when `relative` is excluded by the workspace's ignore rules (gitignore semantics,
    /// including a rule that ignores an ancestor directory).
    ///
    /// Filename classes that are *not* gitignore rules (VCS internals, `.codedon`) are **not**
    /// covered here; callers use [`is_filtered_path`] for those so "ignored (dimmed)" and
    /// "forbidden" stay different states.
    #[must_use]
    pub fn is_ignored(&self, relative: &RootRelativePath, is_dir: bool) -> bool {
        let Ok(mut matcher) = self.matcher.lock() else {
            return false;
        };
        matcher
            .matched(Path::new(relative.as_str()), is_dir)
            .is_ignore()
    }
}

fn build_matcher(
    root: &AbsolutePath,
    case_insensitive: bool,
) -> Result<ignore::IncrementalIgnore, CoreError> {
    let profile = IgnoreProfile::tree(case_insensitive);
    let walker = tree_walker(root, &profile);
    let mut matchers = walker.build_matchers();
    matchers.pop().ok_or_else(|| CoreError::Io {
        context: format!("cannot build the ignore matcher for {}", root.as_str()),
        source: std::io::Error::other("ignore::WalkBuilder returned no matcher"),
    })
}

#[cfg(test)]
mod tests {
    use super::{IgnoreEngine, IgnoreProfile, is_filtered_path, is_ignore_file, walk_entries};
    use codedon_model::{AbsolutePath, RootRelativePath};
    use std::path::Path;

    fn fixture() -> (tempfile::TempDir, AbsolutePath) {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let root = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("root");
        std::fs::create_dir_all(temp.path().join(".git")).expect("git dir");
        std::fs::create_dir_all(temp.path().join("build")).expect("build dir");
        std::fs::create_dir_all(temp.path().join("src")).expect("src dir");
        std::fs::write(temp.path().join(".gitignore"), "build/\n*.log\n!keep.log\n")
            .expect("gitignore");
        std::fs::write(temp.path().join("build/out.o"), b"obj").expect("ignored file");
        std::fs::write(temp.path().join("trace.log"), b"noise").expect("ignored log");
        std::fs::write(temp.path().join("keep.log"), b"kept").expect("whitelisted");
        std::fs::write(temp.path().join("src/main.rs"), b"fn main() {}").expect("source");
        std::fs::write(temp.path().join(".hidden"), b"dotfile").expect("hidden");
        (temp, root)
    }

    fn rel(text: &str) -> RootRelativePath {
        RootRelativePath::parse(text).expect("relative path")
    }

    #[test]
    fn gitignore_semantics_match_git_for_the_tree_profile() {
        let (_temp, root) = fixture();
        let engine = IgnoreEngine::new(&root, false).expect("matcher");
        assert!(engine.is_ignored(&rel("build/out.o"), false));
        assert!(engine.is_ignored(&rel("trace.log"), false));
        assert!(!engine.is_ignored(&rel("keep.log"), false), "negation rule");
        assert!(!engine.is_ignored(&rel("src/main.rs"), false));
        // Hidden files are visible in the tree profile (the IDE shows dotfiles).
        assert!(!engine.is_ignored(&rel(".hidden"), false));
        // The matcher resolves a child of an ignored directory (the measured trap).
        assert!(engine.is_ignored(&rel("build/deeper/x.o"), false));
    }

    #[test]
    fn the_matcher_is_a_snapshot_until_it_is_rebuilt() {
        let (temp, root) = fixture();
        let engine = IgnoreEngine::new(&root, false).expect("matcher");
        assert!(!engine.is_ignored(&rel("notes.txt"), false));
        std::fs::write(
            temp.path().join(".gitignore"),
            "build/\n*.log\n!keep.log\n*.txt\n",
        )
        .expect("rewrite gitignore");
        assert!(!engine.is_ignored(&rel("notes.txt"), false), "snapshot");
        engine.rebuild().expect("rebuild");
        assert!(engine.is_ignored(&rel("notes.txt"), false));
    }

    #[test]
    fn walking_filters_vcs_internals_and_ignored_files() {
        let (_temp, root) = fixture();
        let entries = walk_entries(&root, &IgnoreProfile::tree(false));
        let paths: Vec<String> = entries
            .iter()
            .map(|entry| entry.relative.as_str().to_string())
            .collect();
        assert!(paths.iter().any(|path| path == "src/main.rs"));
        assert!(paths.iter().any(|path| path == "keep.log"));
        assert!(!paths.iter().any(|path| path.starts_with("build")));
        assert!(
            !paths
                .iter()
                .any(|path| path == ".git" || path.starts_with(".git/"))
        );
        assert!(!paths.iter().any(|path| path == "trace.log"));
    }

    #[test]
    fn filtered_paths_and_ignore_files_are_recognised() {
        assert!(is_filtered_path(&rel(".git/config"), false));
        assert!(is_filtered_path(&rel(".codedon/workspace.json"), false));
        assert!(is_filtered_path(&rel("src/.GIT/config"), true));
        assert!(!is_filtered_path(&rel("src/.GIT/config"), false));
        assert!(!is_filtered_path(&rel("src/main.rs"), false));
        assert!(is_ignore_file(&rel(".gitignore")));
        assert!(is_ignore_file(&rel("sub/.ignore")));
        assert!(!is_ignore_file(&rel("src/main.rs")));
    }

    #[test]
    fn a_plain_folder_with_a_stray_gitignore_is_not_governed_by_git_rules() {
        // require_git(true): without a `.git`, a stray `.gitignore` is not git's rule.
        let temp = tempfile::TempDir::new().expect("temp dir");
        let root = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("root");
        std::fs::write(temp.path().join(".gitignore"), "*.log\n").expect("gitignore");
        std::fs::write(temp.path().join("trace.log"), b"noise").expect("log");
        let engine = IgnoreEngine::new(&root, false).expect("matcher");
        assert!(!engine.is_ignored(&rel("trace.log"), false));
        assert!(Path::new(&temp.path().to_string_lossy().to_string()).exists());
    }
}
