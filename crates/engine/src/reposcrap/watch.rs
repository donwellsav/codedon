//! The clone watcher: observe each scrapbook's git directory (`.git/HEAD` and `.git/refs`) and
//! coalesce a burst of filesystem events into one "this book may have moved" signal.
//!
//! # What is watched
//!
//! * `<book>/repo/.git` non-recursively — catches `HEAD`, packed-refs and a detached checkout;
//! * `<book>/repo/.git/refs` recursively — catches branch and remote-tracking ref updates.
//!
//! The worktree is deliberately not watched: a scrapbook pin follows commits, and an uncommitted
//! edit is not upstream movement. Watching the two git paths keeps the watch count bounded (two
//! watches per book, at most [`MAX_WATCHED_BOOKS`] books) and never walks `objects/`.
//!
//! # Debounce
//!
//! A git fetch or merge writes several files in quick succession. [`Debouncer`] records the last
//! event time per book and only releases a book once it has been quiet for [`DEBOUNCE`]; a burst of
//! events therefore becomes one check, and repeated events for the same book cannot queue
//! duplicate work. The debouncer is a pure state machine over `(book, Instant)` pairs, so the tests
//! drive it with a fake event source and no real filesystem.
//!
//! # Platform watcher
//!
//! [`WatchHub`] owns one `notify` recommended watcher for the whole engine run. When the platform
//! watcher cannot be created (or a root cannot be watched), [`WatchHub::available`] is false and
//! the surface only offers the explicit **Check now** path — never a fake "watching" claim.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use notify::{RecommendedWatcher, RecursiveMode, Watcher};

/// How long one book must be quiet before its events are coalesced into one check.
pub const DEBOUNCE: Duration = Duration::from_millis(750);
/// The most scrapbook git directories one engine run watches.
pub const MAX_WATCHED_BOOKS: usize = 256;

/// The debounce state machine. Pure: tests feed it timestamps, production feeds it `Instant::now`.
#[derive(Debug)]
pub struct Debouncer {
    window: Duration,
    pending: BTreeMap<String, Instant>,
}

impl Debouncer {
    /// A debouncer that releases a book after `window` of quiet.
    #[must_use]
    pub fn new(window: Duration) -> Self {
        Self {
            window,
            pending: BTreeMap::new(),
        }
    }

    /// Record one raw event for `book` at `now`.
    pub fn record(&mut self, book: &str, now: Instant) {
        self.pending.insert(book.to_string(), now);
    }

    /// Remove and return every book whose last event is at least the window old, in name order.
    pub fn due(&mut self, now: Instant) -> Vec<String> {
        let window = self.window;
        let due: Vec<String> = self
            .pending
            .iter()
            .filter(|(_, last)| now.saturating_duration_since(**last) >= window)
            .map(|(book, _)| book.clone())
            .collect();
        for book in &due {
            self.pending.remove(book);
        }
        due
    }

    /// The earliest instant a pending book becomes due (the pump's timer).
    #[must_use]
    pub fn deadline(&self) -> Option<Instant> {
        self.pending
            .values()
            .min()
            .and_then(|first| first.checked_add(self.window))
    }

    /// How many books are waiting for their quiet window (the tests' view of the state machine).
    #[cfg(test)]
    #[must_use]
    pub fn pending(&self) -> usize {
        self.pending.len()
    }
}

/// What one clone's refs currently say, relative to the recorded pin.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Advance {
    /// The clone's local HEAD (`""` when it cannot be read).
    pub local_commit: String,
    /// The recorded upstream ref's commit, or the local HEAD when there is no upstream ref.
    pub remote_commit: String,
    /// True when the pin differs from the local HEAD or from the upstream ref.
    pub advanced: bool,
}

/// Read one ref from a clone's git directory: the loose file first, then `packed-refs`.
#[must_use]
pub fn read_ref(git_dir: &Path, reference: &str) -> Option<String> {
    let loose = git_dir.join(reference);
    if let Ok(text) = std::fs::read_to_string(&loose) {
        let value = text.trim();
        if is_commit(value) {
            return Some(value.to_string());
        }
    }
    let packed = std::fs::read_to_string(git_dir.join("packed-refs")).ok()?;
    for line in packed.lines() {
        let line = line.trim();
        if line.starts_with('#') || line.starts_with('^') {
            continue;
        }
        let mut parts = line.splitn(2, ' ');
        let commit = parts.next().unwrap_or_default();
        let name = parts.next().unwrap_or_default().trim();
        if name == reference && is_commit(commit) {
            return Some(commit.to_string());
        }
    }
    None
}

/// The clone's local HEAD: a direct sha or the ref `HEAD` points at.
#[must_use]
pub fn read_head(git_dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let text = text.trim();
    if let Some(reference) = text.strip_prefix("ref:") {
        return read_ref(git_dir, reference.trim());
    }
    is_commit(text).then(|| text.to_string())
}

/// What the clone says about the pin.
#[must_use]
pub fn read_advance(git_dir: &Path, pinned: &str, branch: &str) -> Advance {
    let local_commit = read_head(git_dir).unwrap_or_default();
    let upstream = if branch.is_empty() {
        None
    } else {
        read_ref(git_dir, &format!("refs/remotes/origin/{branch}"))
    };
    let remote_commit = upstream.clone().unwrap_or_else(|| local_commit.clone());
    let advanced = (!local_commit.is_empty() && local_commit != pinned)
        || (!remote_commit.is_empty() && remote_commit != pinned);
    Advance {
        local_commit,
        remote_commit,
        advanced,
    }
}

/// True when `text` looks like a git object id (40 or 64 lowercase/uppercase hex characters).
fn is_commit(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// The engine-wide watcher: one platform watcher plus the book → git-directory map.
pub struct WatchHub {
    books: Mutex<BTreeMap<String, PathBuf>>,
    roots: Arc<Mutex<BTreeMap<PathBuf, String>>>,
    watcher: Mutex<Option<RecommendedWatcher>>,
    available: AtomicBool,
}

impl std::fmt::Debug for WatchHub {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WatchHub")
            .field("watched", &self.watched())
            .field("available", &self.available())
            .finish()
    }
}

impl WatchHub {
    /// Create the hub and the channel its pump reads. The pump task is spawned by the runtime.
    #[must_use]
    pub fn new(sender: tokio::sync::mpsc::UnboundedSender<String>) -> Arc<Self> {
        let roots: Arc<Mutex<BTreeMap<PathBuf, String>>> = Arc::new(Mutex::new(BTreeMap::new()));
        let callback_roots = Arc::clone(&roots);
        let callback_sender = sender.clone();
        let watcher = notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
            let Ok(event) = result else {
                return;
            };
            let Ok(roots) = callback_roots.lock() else {
                return;
            };
            for path in event.paths {
                for (root, book) in roots.iter() {
                    if path.starts_with(root) {
                        let _ = callback_sender.send(book.clone());
                        break;
                    }
                }
            }
        });
        let (watcher, available) = match watcher {
            Ok(watcher) => (Some(watcher), true),
            Err(_) => (None, false),
        };
        Arc::new(Self {
            books: Mutex::new(BTreeMap::new()),
            roots,
            watcher: Mutex::new(watcher),
            available: AtomicBool::new(available),
        })
    }

    /// Start watching one book's git directory. Returns false when it could not be watched.
    pub fn watch_book(&self, name: &str, git_dir: &Path) -> bool {
        if !git_dir.is_dir() {
            return false;
        }
        let mut books = match self.books.lock() {
            Ok(books) => books,
            Err(_) => return false,
        };
        if books.contains_key(name) {
            return true;
        }
        if books.len() >= MAX_WATCHED_BOOKS {
            self.available.store(false, Ordering::SeqCst);
            return false;
        }
        let mut watcher = match self.watcher.lock() {
            Ok(watcher) => watcher,
            Err(_) => return false,
        };
        let Some(watcher) = watcher.as_mut() else {
            return false;
        };
        if watcher.watch(git_dir, RecursiveMode::NonRecursive).is_err() {
            self.available.store(false, Ordering::SeqCst);
            return false;
        }
        let mut watched = vec![git_dir.to_path_buf()];
        let refs = git_dir.join("refs");
        if refs.is_dir() && watcher.watch(&refs, RecursiveMode::Recursive).is_ok() {
            watched.push(refs);
        }
        if let Ok(mut roots) = self.roots.lock() {
            for root in watched {
                roots.insert(root, name.to_string());
            }
        }
        books.insert(name.to_string(), git_dir.to_path_buf());
        true
    }

    /// Stop watching one book (delete, or a failed add).
    pub fn unwatch_book(&self, name: &str) {
        let mut books = match self.books.lock() {
            Ok(books) => books,
            Err(_) => return,
        };
        let Some(git_dir) = books.remove(name) else {
            return;
        };
        if let Ok(mut roots) = self.roots.lock() {
            roots.retain(|_, book| book != name);
        }
        if let Ok(mut watcher) = self.watcher.lock()
            && let Some(watcher) = watcher.as_mut()
        {
            let _ = watcher.unwatch(&git_dir);
            let _ = watcher.unwatch(&git_dir.join("refs"));
        }
    }

    /// How many books are watched.
    #[must_use]
    pub fn watched(&self) -> u64 {
        self.books
            .lock()
            .map(|books| u64::try_from(books.len()).unwrap_or(u64::MAX))
            .unwrap_or(0)
    }

    /// True when the platform watcher is active.
    #[must_use]
    pub fn available(&self) -> bool {
        self.available.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_burst_coalesces_into_one_due_book() {
        let mut debouncer = Debouncer::new(DEBOUNCE);
        let start = Instant::now();
        for step in 0..25 {
            // The fake event source: many events inside the quiet window.
            debouncer.record("demo", start + Duration::from_millis(step * 10));
        }
        assert_eq!(debouncer.pending(), 1);
        let deadline = debouncer.deadline().expect("pending deadline");
        assert_eq!(
            debouncer.due(deadline + Duration::from_millis(1)),
            vec!["demo".to_string()]
        );
        assert_eq!(debouncer.pending(), 0);
        // The same burst after the window is a second, separate check.
        debouncer.record("demo", deadline + Duration::from_millis(10));
        assert!(
            debouncer
                .due(deadline + Duration::from_millis(100))
                .is_empty()
        );
        assert_eq!(
            debouncer.due(deadline + DEBOUNCE + Duration::from_millis(20)),
            vec!["demo".to_string()]
        );
    }

    #[test]
    fn event_order_is_independent_and_books_are_sorted() {
        let mut debouncer = Debouncer::new(DEBOUNCE);
        let start = Instant::now();
        debouncer.record("zulu", start);
        debouncer.record("alpha", start + Duration::from_millis(1));
        assert_eq!(
            debouncer.due(start + DEBOUNCE + Duration::from_millis(2)),
            vec!["alpha".to_string(), "zulu".to_string()]
        );
    }

    #[test]
    fn refs_are_resolved_from_head_loose_files_and_packed_refs() {
        let temp = tempfile::TempDir::new().expect("git dir");
        let git = temp.path();
        std::fs::write(git.join("HEAD"), "ref: refs/heads/main\n").expect("head");
        std::fs::create_dir_all(git.join("refs/heads")).expect("refs");
        std::fs::write(git.join("refs/heads/main"), "a".repeat(40)).expect("main");
        std::fs::create_dir_all(git.join("refs/remotes/origin")).expect("remote refs");
        std::fs::write(git.join("refs/remotes/origin/main"), "b".repeat(40)).expect("remote");

        let moved = read_advance(git, &"c".repeat(40), "main");
        assert_eq!(moved.local_commit, "a".repeat(40));
        assert_eq!(moved.remote_commit, "b".repeat(40));
        assert!(moved.advanced);
        // The local HEAD matches the pin but the upstream ref is ahead: still an advance.
        assert!(read_advance(git, &"a".repeat(40), "main").advanced);
        // The upstream ref matches the pin but the local HEAD is behind: still an advance.
        assert!(read_advance(git, &"b".repeat(40), "main").advanced);
        // Both refs at the pin: nothing to do.
        std::fs::write(git.join("refs/heads/main"), "d".repeat(40)).expect("main");
        std::fs::write(git.join("refs/remotes/origin/main"), "d".repeat(40)).expect("remote");
        assert!(!read_advance(git, &"d".repeat(40), "main").advanced);

        // packed-refs is the fallback when the loose ref is absent.
        std::fs::write(
            git.join("packed-refs"),
            format!("# pack-refs\n{} refs/remotes/origin/main\n", "e".repeat(40)),
        )
        .expect("packed");
        std::fs::remove_file(git.join("refs/remotes/origin/main")).expect("remove loose");
        assert_eq!(
            read_ref(git, "refs/remotes/origin/main"),
            Some("e".repeat(40))
        );
    }

    #[test]
    fn detached_head_is_a_direct_commit() {
        let temp = tempfile::TempDir::new().expect("git dir");
        std::fs::write(temp.path().join("HEAD"), format!("{}\n", "e".repeat(40))).expect("head");
        assert_eq!(read_head(temp.path()), Some("e".repeat(40)));
        let advance = read_advance(temp.path(), &"f".repeat(40), "main");
        assert!(advance.advanced);
        assert!(!read_advance(temp.path(), &"e".repeat(40), "main").advanced);
    }
}
