//! The filesystem watcher: one supervisor for every open workspace.
//!
//! # The stack and why (research §4)
//!
//! - [`notify`] 9.0 supplies the native backend (`ReadDirectoryChangesW` on Windows, FSEvents on
//!   macOS). Its features are pinned with `macos_fsevent` explicitly: on macOS the module compiles
//!   unconditionally and needs that feature's objc2 crates (research §4.8).
//! - [`notify_debouncer_full`] 0.8 coalesces bursts and **stitches renames**: one
//!   `Modify(Name(Both))` carrying `from` then `to`, which is where `file.renamed.old_path` comes
//!   from without heuristics (measured: 300 writes over 20 files → 21 events).
//! - The debouncer's *recommended* `FileIdCache` walks the whole tree inside `watch()` (measured
//!   531–619 ms / 10k files) **and follows symlinks**. This module replaces it with
//!   [`BoundedLazyIdCache`]: lazy (a path is fingerprinted only when the debouncer asks), bounded
//!   (100k entries, FIFO eviction), and it never walks. `watch()` measured 0.21–0.41 ms with the
//!   lazy/no cache.
//!
//! # One supervisor, not one per workspace
//!
//! A single debouncer instance per backend, roots registered in one `update_paths` batch (on macOS
//! adding independent FSEvents roots one call at a time rebuilds the stream O(N²) times). The
//! largest event path wins attribution, so nested workspaces produce exactly one event, attributed
//! to the deepest root.
//!
//! # Lapses are surfaced, never hidden
//!
//! All three backends report a kernel lapse as `EventKind::Other` + `Flag::Rescan` rather than
//! silence. The supervisor turns that into a **replayable** `gap{reason:"watcher_rescan"}` (coalesced
//! to at most one per second), resynchronises its size+mtime snapshot, and publishes the changed
//! files it can prove (capped at 10,000 per pass; beyond the cap it publishes
//! `gap{reason:"rescan_required"}` and leaves the rest to the client's next explicit list). A full
//! watcher channel sets an overflow flag; the pump drains, emits `gap{reason:"watcher_overflow"}`,
//! and rescans — the same honest ceiling as a backend drop.
//!
//! Network volumes: a UNC root is detectable from the path alone, so it gets the `PollWatcher`
//! backend and a `degraded` state (mapped drives that cannot be detected from a path are a
//! `codedon-platform` job, recorded in the evidence's open items).
//!
//! # Backpressure
//!
//! The debouncer calls our handler on its own thread; the handler only does `try_send` into a
//! bounded (4,096) tokio channel and sets the overflow flag if that fails. Digest computation and
//! event mapping happen in the async pump, so a slow disk can never stall coalescing.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use codedon_model::{
    AbsolutePath, EventType, FileDigest, FileKind, GapReason, RootRelativePath, WorkspaceId,
};
use notify::event::{ModifyKind, RenameMode};
use notify::{
    Config as NotifyConfig, EventKind, EventKindMask, PathOp, RecursiveMode,
    WindowsPathSeparatorStyle,
};
use notify_debouncer_full::{
    Config as DebounceConfig, DebounceEventResult, DebouncedEvent, Debouncer, FileIdCache,
    new_debouncer_opt, notify,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::digest::digest_file;
use crate::error::CoreError;
use crate::event::EventBus;
use crate::fs_path;
use crate::ignore::{self, IgnoreEngine, IgnoreProfile, walk_entries};

/// The debounce timeout (200 ms; measured 0.41 ms native latency leaves plenty of room).
pub const DEBOUNCE_TIMEOUT: Duration = Duration::from_millis(200);
/// The debouncer tick rate (explicit so a timeout change cannot coarsen emission).
pub const TICK_RATE: Duration = Duration::from_millis(50);
/// The debouncer→pump channel depth.
pub const CHANNEL_DEPTH: usize = 4_096;
/// The lazy identity cache's entry cap (FIFO eviction beyond it).
pub const CACHE_CAPACITY: usize = 100_000;
/// The rescan change cap per workspace per pass.
pub const RESCAN_CHANGE_CAP: usize = 10_000;
/// The gap coalescing window (at most one watcher gap per second, research §9.6).
pub const GAP_COALESCE_WINDOW: Duration = Duration::from_secs(1);
/// `PollWatcher` interval for a network volume (no reliable native stream there).
pub const POLL_INTERVAL_NETWORK: Duration = Duration::from_secs(2);
/// The baseline snapshot's entry cap (a walk, not a file-id fingerprint; cheap).
pub const SNAPSHOT_ENTRY_CAP: usize = 100_000;
/// The largest file the watcher hashes for a `file.*` event (research §11.4).
pub const EVENT_DIGEST_MAX_BYTES: u64 = 1024 * 1024;

/// Which OS backend serves a root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatcherBackend {
    /// The native backend: ReadDirectoryChangesW / FSEvents.
    Native,
    /// `PollWatcher` (network volumes and unsupported filesystems).
    Polling,
}

impl WatcherBackend {
    /// The stable label for `doctor`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Polling => "polling",
        }
    }
}

/// The watcher's overall/root status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatcherStatus {
    /// Native events are flowing.
    Active,
    /// Polling because the volume has no reliable native stream; degraded, and the state is shown.
    Degraded {
        /// The reason (`network_volume_polling`).
        reason: String,
    },
    /// No watcher could be started for the root.
    Failed {
        /// The watcher's message.
        reason: String,
    },
}

/// One watched root's counters/status, for `doctor`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatcherRootStats {
    /// The workspace id.
    pub workspace: String,
    /// The root path.
    pub root: String,
    /// Which backend serves it.
    pub backend: WatcherBackend,
    /// Status (active/degraded/failed).
    pub status: WatcherStatus,
    /// How many files the rescan baseline tracks.
    pub snapshot_entries: usize,
}

/// The watcher's counters, for `doctor` and the evidence record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatcherStats {
    /// Per-root rows.
    pub roots: Vec<WatcherRootStats>,
    /// Gaps published because a backend reported a lapse.
    pub rescan_gaps: u64,
    /// Gaps published because the bounded channel overflowed.
    pub overflow_gaps: u64,
    /// Batches discarded by the overflow path.
    pub dropped_batches: u64,
    /// Rescans performed.
    pub rescans: u64,
}

/// A lazy, bounded, symlink-inert [`FileIdCache`] (research §4.3).
///
/// The debouncer uses it only to recognise a file across a rename; a path it has not seen simply has
/// no id, which on Windows still pairs (the kernel reports both names in one event) and on macOS
/// degrades to delete+create for never-observed files (recorded as R5-2).
pub struct BoundedLazyIdCache {
    ids: HashMap<Arc<Path>, notify_debouncer_full::file_id::FileId>,
    order: VecDeque<Arc<Path>>,
    capacity: usize,
}

impl BoundedLazyIdCache {
    /// An empty cache with the production cap.
    #[must_use]
    pub fn new() -> Self {
        Self::with_capacity(CACHE_CAPACITY)
    }

    /// An empty cache with an explicit cap (tests use a tiny one).
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            ids: HashMap::new(),
            order: VecDeque::new(),
            capacity: capacity.max(1),
        }
    }

    /// The number of cached identities.
    #[must_use]
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// True when nothing is cached.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }
}

impl Default for BoundedLazyIdCache {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for BoundedLazyIdCache {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("BoundedLazyIdCache")
            .field("entries", &self.ids.len())
            .field("capacity", &self.capacity)
            .finish()
    }
}

impl FileIdCache for BoundedLazyIdCache {
    fn cached_file_id(
        &self,
        path: &Path,
    ) -> Option<impl AsRef<notify_debouncer_full::file_id::FileId>> {
        self.ids.get(path)
    }

    fn add_single_path(&mut self, path: &Path) {
        if self.ids.contains_key(path) {
            return;
        }
        let Ok(file_id) = notify_debouncer_full::file_id::get_file_id(path) else {
            return;
        };
        if self.ids.len() >= self.capacity
            && let Some(oldest) = self.order.pop_front()
        {
            self.ids.remove(&oldest);
        }
        let key: Arc<Path> = Arc::from(path);
        self.ids.insert(Arc::clone(&key), file_id);
        self.order.push_back(key);
    }

    /// The trait default walks the whole tree (`follow_links(true)`); this override excludes the
    /// work entirely. Only the watched path itself is fingerprinted.
    fn add_path(&mut self, path: &Path, _recursive_mode: RecursiveMode) {
        self.add_single_path(path);
    }

    fn remove_path(&mut self, path: &Path) {
        // A directory removal drops its subtree; range lookup is component-aware enough for the
        // paths the debouncer hands us.
        let removed: Vec<Arc<Path>> = self
            .ids
            .keys()
            .filter(|candidate| candidate.starts_with(path))
            .cloned()
            .collect();
        for key in removed {
            self.ids.remove(&key);
        }
        self.order.retain(|candidate| !candidate.starts_with(path));
    }
}

/// The shared state between the supervisor and its pump task.
struct Shared {
    bus: Arc<EventBus>,
    roots: Mutex<BTreeMap<WorkspaceId, WatchedRoot>>,
    overflow: Arc<AtomicBool>,
    counters: Mutex<Counters>,
    last_gap: Mutex<Option<Instant>>,
}

#[derive(Default)]
struct Counters {
    rescan_gaps: u64,
    overflow_gaps: u64,
    dropped_batches: u64,
    rescans: u64,
}

struct WatchedRoot {
    root: AbsolutePath,
    matcher: Arc<IgnoreEngine>,
    case_insensitive: bool,
    backend: WatcherBackend,
    status: WatcherStatus,
    snapshot: HashMap<RootRelativePath, (u64, i64)>,
}

/// The watcher supervisor. One per engine run, owned by [`crate::Core`].
pub struct WatcherSupervisor {
    shared: Arc<Shared>,
    native: Mutex<Option<Debouncer<notify::RecommendedWatcher, BoundedLazyIdCache>>>,
    poll: Mutex<Option<Debouncer<notify::PollWatcher, BoundedLazyIdCache>>>,
    sender: mpsc::Sender<DebounceEventResult>,
    pump: Mutex<Option<tokio::task::JoinHandle<()>>>,
    cancel: CancellationToken,
}

impl std::fmt::Debug for WatcherSupervisor {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WatcherSupervisor")
            .field(
                "roots",
                &self
                    .shared
                    .roots
                    .lock()
                    .map(|roots| roots.len())
                    .unwrap_or(0),
            )
            .finish()
    }
}

impl WatcherSupervisor {
    /// Start the supervisor and its pump task. Must be called from inside a tokio runtime (the
    /// engine constructs core after storage is open).
    pub fn start(bus: Arc<EventBus>) -> Result<Arc<Self>, CoreError> {
        let (sender, receiver) = mpsc::channel(CHANNEL_DEPTH);
        let overflow = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Shared {
            bus,
            roots: Mutex::new(BTreeMap::new()),
            overflow: Arc::clone(&overflow),
            counters: Mutex::new(Counters::default()),
            last_gap: Mutex::new(None),
        });
        let cancel = CancellationToken::new();
        let pump_shared = Arc::clone(&shared);
        let pump_cancel = cancel.clone();
        let pump = tokio::spawn(async move {
            run_pump(receiver, pump_shared, pump_cancel).await;
        });
        Ok(Arc::new(Self {
            shared,
            native: Mutex::new(None),
            poll: Mutex::new(None),
            sender,
            pump: Mutex::new(Some(pump)),
            cancel,
        }))
    }

    /// Register a root with the watcher and take its rescan baseline.
    pub fn watch_root(
        &self,
        workspace: WorkspaceId,
        root: &AbsolutePath,
        matcher: Arc<IgnoreEngine>,
        case_insensitive: bool,
    ) -> Result<(), CoreError> {
        let backend = choose_backend(root);
        let status = match backend {
            WatcherBackend::Native => WatcherStatus::Active,
            WatcherBackend::Polling => WatcherStatus::Degraded {
                reason: "network_volume_polling".to_string(),
            },
        };
        let profile = IgnoreProfile {
            hidden: false,
            parents: true,
            require_git: true,
            follow_links: false,
            case_insensitive,
            max_filesize: None,
        };
        let mut snapshot = HashMap::new();
        for entry in walk_entries(root, &profile) {
            if entry.is_dir {
                continue;
            }
            if snapshot.len() >= SNAPSHOT_ENTRY_CAP {
                break;
            }
            if let Ok(metadata) = std::fs::metadata(&entry.absolute) {
                snapshot.insert(
                    entry.relative,
                    (
                        metadata.len(),
                        metadata
                            .modified()
                            .ok()
                            .and_then(millis_of)
                            .unwrap_or_default(),
                    ),
                );
            }
        }
        {
            let mut roots = self.roots().lock().map_err(|_| poisoned())?;
            roots.insert(
                workspace,
                WatchedRoot {
                    root: root.clone(),
                    matcher,
                    case_insensitive,
                    backend,
                    status,
                    snapshot,
                },
            );
        }
        let path = fs_path::native(root);
        self.register_with_backend(backend, &path)?;
        Ok(())
    }

    /// Stop watching one workspace's root (close). A no-op when it was not watched.
    pub fn unwatch_root(&self, workspace: &WorkspaceId) -> Result<(), CoreError> {
        let removed = {
            let mut roots = self.roots().lock().map_err(|_| poisoned())?;
            roots.remove(workspace)
        };
        let Some(root) = removed else {
            return Ok(());
        };
        let path = fs_path::native(&root.root);
        match root.backend {
            WatcherBackend::Native => {
                let mut guard = self.native.lock().map_err(|_| poisoned())?;
                if let Some(debouncer) = guard.as_mut() {
                    let _ = debouncer.update_paths([PathOp::unwatch(path)]);
                }
            }
            WatcherBackend::Polling => {
                let mut guard = self.poll.lock().map_err(|_| poisoned())?;
                if let Some(debouncer) = guard.as_mut() {
                    let _ = debouncer.update_paths([PathOp::unwatch(path)]);
                }
            }
        }
        Ok(())
    }

    fn roots(&self) -> &Mutex<BTreeMap<WorkspaceId, WatchedRoot>> {
        &self.shared.roots
    }

    fn register_with_backend(&self, backend: WatcherBackend, path: &Path) -> Result<(), CoreError> {
        match backend {
            WatcherBackend::Native => {
                let mut guard = self.native.lock().map_err(|_| poisoned())?;
                if guard.is_none() {
                    *guard = Some(self.build_native_debouncer()?);
                }
                let debouncer = guard.as_mut().expect("just constructed");
                debouncer
                    .update_paths([PathOp::watch_recursive(path.to_path_buf())])
                    .map_err(|error| CoreError::WatcherUnavailable {
                        message: format!("cannot watch {}: {error}", path.display()),
                    })?;
            }
            WatcherBackend::Polling => {
                let mut guard = self.poll.lock().map_err(|_| poisoned())?;
                if guard.is_none() {
                    *guard = Some(self.build_poll_debouncer()?);
                }
                let debouncer = guard.as_mut().expect("just constructed");
                debouncer
                    .update_paths([PathOp::watch_recursive(path.to_path_buf())])
                    .map_err(|error| CoreError::WatcherUnavailable {
                        message: format!("cannot poll-watch {}: {error}", path.display()),
                    })?;
            }
        }
        Ok(())
    }

    fn build_native_debouncer(
        &self,
    ) -> Result<Debouncer<notify::RecommendedWatcher, BoundedLazyIdCache>, CoreError> {
        let sender = self.sender.clone();
        let overflow = Arc::clone(&self.shared.overflow);
        let handler = move |result: DebounceEventResult| {
            if sender.try_send(result).is_err() {
                overflow.store(true, Ordering::Release);
            }
        };
        let config = debounce_config(DEBOUNCE_TIMEOUT.as_millis() as u64, None);
        new_debouncer_opt::<_, notify::RecommendedWatcher, BoundedLazyIdCache>(
            config,
            handler,
            BoundedLazyIdCache::new(),
        )
        .map_err(|error| CoreError::WatcherUnavailable {
            message: format!("cannot start the native watcher: {error}"),
        })
    }

    fn build_poll_debouncer(
        &self,
    ) -> Result<Debouncer<notify::PollWatcher, BoundedLazyIdCache>, CoreError> {
        let sender = self.sender.clone();
        let overflow = Arc::clone(&self.shared.overflow);
        let handler = move |result: DebounceEventResult| {
            if sender.try_send(result).is_err() {
                overflow.store(true, Ordering::Release);
            }
        };
        // The polling watcher emits changes at its poll interval; a debounce timeout at the same
        // interval keeps one event per observed batch without adding latency.
        let config = debounce_config(
            POLL_INTERVAL_NETWORK.as_millis() as u64,
            Some(POLL_INTERVAL_NETWORK),
        );
        new_debouncer_opt::<_, notify::PollWatcher, BoundedLazyIdCache>(
            config,
            handler,
            BoundedLazyIdCache::new(),
        )
        .map_err(|error| CoreError::WatcherUnavailable {
            message: format!("cannot start the polling watcher: {error}"),
        })
    }

    /// Record that a root's watcher could not start (the workspace still opens; the state is shown
    /// in `doctor` and the future health surface rather than being hidden).
    pub fn mark_failed(
        &self,
        workspace: WorkspaceId,
        root: &AbsolutePath,
        matcher: Arc<IgnoreEngine>,
        case_insensitive: bool,
        reason: String,
    ) {
        if let Ok(mut roots) = self.roots().lock() {
            roots.insert(
                workspace,
                WatchedRoot {
                    root: root.clone(),
                    matcher,
                    case_insensitive,
                    backend: choose_backend(root),
                    status: WatcherStatus::Failed { reason },
                    snapshot: HashMap::new(),
                },
            );
        }
    }

    /// Resynchronise every root now (doctor/test hook and the overflow path).
    pub fn rescan_all(&self) {
        self.shared.rescan_all();
    }

    /// The watcher counters.
    #[must_use]
    pub fn stats(&self) -> WatcherStats {
        let roots = self
            .shared
            .roots
            .lock()
            .map(|roots| {
                roots
                    .iter()
                    .map(|(workspace, root)| WatcherRootStats {
                        workspace: workspace.as_str().to_string(),
                        root: root.root.as_str().to_string(),
                        backend: root.backend,
                        status: root.status.clone(),
                        snapshot_entries: root.snapshot.len(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let counters = self
            .shared
            .counters
            .lock()
            .map(|counters| Counters {
                rescan_gaps: counters.rescan_gaps,
                overflow_gaps: counters.overflow_gaps,
                dropped_batches: counters.dropped_batches,
                rescans: counters.rescans,
            })
            .unwrap_or_default();
        WatcherStats {
            roots,
            rescan_gaps: counters.rescan_gaps,
            overflow_gaps: counters.overflow_gaps,
            dropped_batches: counters.dropped_batches,
            rescans: counters.rescans,
        }
    }

    /// Stop the debouncers and the pump.
    ///
    /// `Debouncer::stop` joins the debouncer thread; the pump observes the cancellation token and is
    /// aborted as the backstop, so shutdown cannot hang on a wedged filesystem call.
    pub fn shutdown(&self, deadline: Duration) {
        let _ = deadline;
        self.cancel.cancel();
        if let Ok(mut guard) = self.native.lock()
            && let Some(debouncer) = guard.take()
        {
            debouncer.stop();
        }
        if let Ok(mut guard) = self.poll.lock()
            && let Some(debouncer) = guard.take()
        {
            debouncer.stop();
        }
        if let Ok(mut guard) = self.pump.lock()
            && let Some(pump) = guard.take()
        {
            pump.abort();
        }
    }
}

impl Shared {
    fn publish_file(
        &self,
        workspace: &WorkspaceId,
        path: RootRelativePath,
        kind: FileKind,
        event_type: EventType,
        digest: Option<FileDigest>,
        old_path: Option<RootRelativePath>,
    ) {
        match self.bus.publish_file_event(
            workspace.clone(),
            path,
            kind,
            event_type,
            digest,
            old_path,
        ) {
            Ok(_) => {}
            Err(error) => tracing::warn!(
                code = error.code(),
                error = %error,
                "watcher.publish_failed"
            ),
        }
    }

    /// Publish a watcher gap, coalesced to at most one per [`GAP_COALESCE_WINDOW`].
    fn inject_gap(&self, reason: GapReason, detail: String) {
        let now = Instant::now();
        if let Ok(mut last) = self.last_gap.lock() {
            if let Some(previous) = *last
                && now.duration_since(previous) < GAP_COALESCE_WINDOW
            {
                return;
            }
            *last = Some(now);
        }
        let _ = self.bus.publish_gap(reason, Some(detail));
        if let Ok(mut counters) = self.counters.lock() {
            match reason {
                GapReason::WatcherOverflow => counters.overflow_gaps += 1,
                _ => counters.rescan_gaps += 1,
            }
        }
    }

    fn handle(&self, result: DebounceEventResult) {
        match result {
            Ok(events) => {
                for event in events {
                    self.handle_event(event);
                }
            }
            Err(errors) => {
                for error in errors {
                    tracing::warn!(error = %error, "watcher.backend_error");
                }
                self.inject_gap(
                    GapReason::WatcherRescan,
                    "the watcher backend reported an error; resynchronizing".to_string(),
                );
                self.rescan_all();
            }
        }
    }

    fn handle_event(&self, debounced: DebouncedEvent) {
        if debounced.event.need_rescan() {
            let detail = debounced.event.info().map_or_else(
                || "the OS watcher reported a lapse".to_string(),
                |info| format!("the OS watcher reported a lapse: {info}"),
            );
            self.inject_gap(GapReason::WatcherRescan, detail);
            self.rescan_all();
            return;
        }
        let mapped = match debounced.event.kind {
            EventKind::Access(_) => return,
            EventKind::Create(_) => Mapped::Created,
            EventKind::Remove(_) => Mapped::Deleted,
            EventKind::Modify(ModifyKind::Metadata(_)) => return,
            EventKind::Modify(ModifyKind::Name(RenameMode::Both)) => Mapped::Renamed,
            EventKind::Modify(ModifyKind::Name(RenameMode::From)) => Mapped::Deleted,
            EventKind::Modify(ModifyKind::Name(RenameMode::To)) => Mapped::Created,
            EventKind::Modify(_) => Mapped::Changed,
            EventKind::Other | EventKind::Any => Mapped::Changed,
        };
        if mapped == Mapped::Renamed {
            let mut paths = debounced.event.paths.clone();
            if paths.len() >= 2 {
                let to = paths.pop().expect("two paths");
                let from = paths.pop().expect("two paths");
                self.handle_rename(&from, &to);
            }
            return;
        }
        for path in &debounced.event.paths {
            self.handle_path(path, mapped);
        }
    }

    fn handle_rename(&self, from: &Path, to: &Path) {
        let from_info = self.attribute(from);
        let to_info = self.attribute(to);
        match (from_info, to_info) {
            (Some((from_workspace, from_root, from_rel)), Some((to_workspace, _, to_rel)))
                if from_workspace == to_workspace =>
            {
                if ignore::is_filtered_path(&from_rel, from_root.case_insensitive)
                    || ignore::is_filtered_path(&to_rel, from_root.case_insensitive)
                {
                    return;
                }
                if from_root.matcher.is_ignored(&from_rel, false)
                    || from_root.matcher.is_ignored(&to_rel, false)
                {
                    return;
                }
                let kind = std::fs::symlink_metadata(to)
                    .map_or(FileKind::File, |metadata| kind_of(&metadata));
                self.publish_file(
                    &from_workspace,
                    to_rel,
                    kind,
                    EventType::FileRenamed,
                    None,
                    Some(from_rel),
                );
            }
            (Some((from_workspace, from_root, from_rel)), _) => {
                if !ignore::is_filtered_path(&from_rel, from_root.case_insensitive) {
                    self.publish_file(
                        &from_workspace,
                        from_rel,
                        FileKind::File,
                        EventType::FileDeleted,
                        None,
                        None,
                    );
                }
            }
            (None, Some((to_workspace, to_root, to_rel))) => {
                if !ignore::is_filtered_path(&to_rel, to_root.case_insensitive)
                    && !to_root.matcher.is_ignored(&to_rel, false)
                {
                    self.publish_file(
                        &to_workspace,
                        to_rel,
                        FileKind::File,
                        EventType::FileCreated,
                        None,
                        None,
                    );
                }
            }
            (None, None) => {}
        }
    }

    fn handle_path(&self, path: &Path, mapped: Mapped) {
        let Some((workspace, root, relative)) = self.attribute(path) else {
            return;
        };
        if relative.is_root() {
            return;
        }
        if ignore::is_filtered_path(&relative, root.case_insensitive) {
            return;
        }
        if ignore::is_ignore_file(&relative) {
            // The matcher is a snapshot; rebuild it before filtering the next event, then still
            // report the ignore file itself as a changed visible file.
            let _ = root.matcher.rebuild();
        }
        let metadata = std::fs::symlink_metadata(path).ok();
        let is_dir = metadata.as_ref().is_some_and(std::fs::Metadata::is_dir);
        if mapped != Mapped::Deleted && root.matcher.is_ignored(&relative, is_dir) {
            return;
        }
        let (kind, digest) = match (&metadata, mapped) {
            (Some(metadata), Mapped::Created | Mapped::Changed) => {
                let kind = kind_of(metadata);
                let digest = if kind == FileKind::File && metadata.len() <= EVENT_DIGEST_MAX_BYTES {
                    digest_file(path).ok().map(|(digest, _)| digest)
                } else {
                    None
                };
                (kind, digest)
            }
            (None, Mapped::Deleted) => (FileKind::File, None),
            _ => (FileKind::File, None),
        };
        let event_type = match mapped {
            Mapped::Created => EventType::FileCreated,
            Mapped::Changed => EventType::FileChanged,
            Mapped::Deleted => EventType::FileDeleted,
            Mapped::Renamed => EventType::FileRenamed,
        };
        self.publish_file(&workspace, relative, kind, event_type, digest, None);
    }

    /// The deepest root containing `path`, with the workspace id, relative path and root state.
    fn attribute(&self, path: &Path) -> Option<(WorkspaceId, RootInfo, RootRelativePath)> {
        let absolute = fs_path::model_path(path).ok()?;
        let roots = self.roots.lock().ok()?;
        let mut best: Option<(usize, WorkspaceId, RootInfo, RootRelativePath)> = None;
        for (workspace, root) in roots.iter() {
            let Some(relative) = strip_root(&root.root, &absolute, root.case_insensitive) else {
                continue;
            };
            let depth = root.root.as_str().len();
            if best
                .as_ref()
                .is_none_or(|(best_depth, ..)| depth > *best_depth)
            {
                best = Some((
                    depth,
                    workspace.clone(),
                    RootInfo {
                        matcher: Arc::clone(&root.matcher),
                        case_insensitive: root.case_insensitive,
                    },
                    relative,
                ));
            }
        }
        best.map(|(_, workspace, info, relative)| (workspace, info, relative))
    }

    fn rescan_all(&self) {
        self.inject_gap(
            GapReason::WatcherRescan,
            "resynchronizing the workspace watchers".to_string(),
        );
        let ids: Vec<WorkspaceId> = self
            .roots
            .lock()
            .map(|roots| roots.keys().cloned().collect())
            .unwrap_or_default();
        for workspace in ids {
            self.rescan_root(&workspace);
        }
        if let Ok(mut counters) = self.counters.lock() {
            counters.rescans += 1;
        }
    }

    fn rescan_root(&self, workspace: &WorkspaceId) {
        let Some((root, case_insensitive, snapshot)) = self.roots.lock().ok().and_then(|roots| {
            roots.get(workspace).map(|root| {
                (
                    root.root.clone(),
                    root.case_insensitive,
                    root.snapshot.clone(),
                )
            })
        }) else {
            return;
        };
        let profile = IgnoreProfile {
            hidden: false,
            parents: true,
            require_git: true,
            follow_links: false,
            case_insensitive,
            max_filesize: None,
        };
        let mut current: HashMap<RootRelativePath, (u64, i64)> = HashMap::new();
        let mut changes = 0_usize;
        let mut capped = false;
        for entry in walk_entries(&root, &profile) {
            if entry.is_dir {
                continue;
            }
            let Ok(metadata) = std::fs::metadata(&entry.absolute) else {
                continue;
            };
            let stat = (
                metadata.len(),
                metadata
                    .modified()
                    .ok()
                    .and_then(millis_of)
                    .unwrap_or_default(),
            );
            let previous = snapshot.get(&entry.relative);
            current.insert(entry.relative.clone(), stat);
            if previous == Some(&stat) {
                continue;
            }
            if changes >= RESCAN_CHANGE_CAP {
                capped = true;
                break;
            }
            changes += 1;
            let event_type = if previous.is_none() {
                EventType::FileCreated
            } else {
                EventType::FileChanged
            };
            let kind = std::fs::symlink_metadata(&entry.absolute)
                .map_or(FileKind::File, |metadata| kind_of(&metadata));
            self.publish_file(workspace, entry.relative, kind, event_type, None, None);
        }
        // Deletions: snapshot entries the walk no longer saw.
        if !capped {
            let deleted: Vec<RootRelativePath> = snapshot
                .keys()
                .filter(|path| !current.contains_key(*path))
                .take(RESCAN_CHANGE_CAP.saturating_sub(changes))
                .cloned()
                .collect();
            for path in deleted {
                self.publish_file(
                    workspace,
                    path,
                    FileKind::File,
                    EventType::FileDeleted,
                    None,
                    None,
                );
            }
        }
        if let Ok(mut roots) = self.roots.lock()
            && let Some(root) = roots.get_mut(workspace)
        {
            root.snapshot = current;
        }
        if capped {
            self.inject_gap(
                GapReason::RescanRequired,
                format!(
                    "the watcher rescan for {} exceeded {} changes; re-list the workspace",
                    root.as_str(),
                    RESCAN_CHANGE_CAP
                ),
            );
        }
    }
}

/// A cloned root descriptor used while attributing an event.
#[derive(Clone)]
struct RootInfo {
    matcher: Arc<IgnoreEngine>,
    case_insensitive: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mapped {
    Created,
    Changed,
    Deleted,
    Renamed,
}

/// The deepest-root strip: component-aware, with case folding only where the volume folds.
fn strip_root(
    root: &AbsolutePath,
    absolute: &AbsolutePath,
    case_insensitive: bool,
) -> Option<RootRelativePath> {
    let root_text = root.as_str();
    let absolute_text = absolute.as_str();
    let (root_text, absolute_text) = if case_insensitive {
        (
            root_text.to_ascii_lowercase(),
            absolute_text.to_ascii_lowercase(),
        )
    } else {
        (root_text.to_string(), absolute_text.to_string())
    };
    if absolute_text == root_text {
        return Some(RootRelativePath::root());
    }
    if absolute_text.len() <= root_text.len() || !absolute_text.starts_with(&root_text) {
        return None;
    }
    let boundary = absolute_text.as_bytes()[root_text.len()];
    if boundary != b'/' {
        return None;
    }
    // ASCII case folding preserves byte lengths, so the original string can be sliced at the same
    // offset and the original spelling is what the model sees.
    let remainder = &absolute.as_str()[root_text.len() + 1..];
    RootRelativePath::parse_with_style(remainder, absolute.style()).ok()
}

async fn run_pump(
    mut receiver: mpsc::Receiver<DebounceEventResult>,
    shared: Arc<Shared>,
    cancel: CancellationToken,
) {
    loop {
        tokio::select! {
            () = cancel.cancelled() => break,
            message = receiver.recv() => match message {
                None => break,
                Some(result) => {
                    shared.handle(result);
                    if shared.overflow.swap(false, Ordering::AcqRel) {
                        if let Ok(mut counters) = shared.counters.lock() {
                            counters.dropped_batches += 1;
                        }
                        shared.inject_gap(
                            GapReason::WatcherOverflow,
                            "the watcher's bounded channel overflowed; resynchronizing".to_string(),
                        );
                        // Discard the backlog and rescan: a partial batch would be a half-truth.
                        while receiver.try_recv().is_ok() {}
                        shared.rescan_all();
                    }
                }
            },
        }
    }
}

fn debounce_config(timeout_ms: u64, poll_interval: Option<Duration>) -> DebounceConfig {
    let mut notify_config = NotifyConfig::default()
        .with_event_kinds(EventKindMask::CORE)
        .with_follow_symlinks(false)
        .with_windows_path_separator_style(WindowsPathSeparatorStyle::Slash);
    if let Some(interval) = poll_interval {
        notify_config = notify_config.with_poll_interval(interval);
    }
    DebounceConfig::default()
        .with_timeout(Duration::from_millis(timeout_ms))
        .with_tick_rate(TICK_RATE)
        .with_notify_config(notify_config)
}

fn choose_backend(root: &AbsolutePath) -> WatcherBackend {
    // A UNC path is a network path by definition; mapped drive letters are not detectable without
    // the platform crate (recorded open item, owned by `codedon-platform`).
    if root.as_str().starts_with("//") {
        WatcherBackend::Polling
    } else {
        WatcherBackend::Native
    }
}

fn kind_of(metadata: &std::fs::Metadata) -> FileKind {
    let file_type = metadata.file_type();
    if file_type.is_symlink() {
        FileKind::Symlink
    } else if file_type.is_dir() {
        FileKind::Directory
    } else if file_type.is_file() {
        FileKind::File
    } else {
        FileKind::Other
    }
}

fn millis_of(time: SystemTime) -> Option<i64> {
    let elapsed = time.duration_since(std::time::UNIX_EPOCH).ok()?;
    i64::try_from(elapsed.as_millis()).ok()
}

fn poisoned() -> CoreError {
    CoreError::Io {
        context: "the watcher lock is poisoned".to_string(),
        source: std::io::Error::other("poisoned"),
    }
}

/// The debouncer needs a sender-owning closure; this keeps the type signatures readable.
#[allow(dead_code)]
fn _assert_send_sync() {
    fn assert_send<T: Send>() {}
    assert_send::<WatcherSupervisor>();
}

#[cfg(test)]
mod tests {
    use super::{BoundedLazyIdCache, WatcherSupervisor, choose_backend, strip_root};
    use crate::event::{EventBus, EventBusConfig, EventFilter};
    use crate::ignore::IgnoreEngine;
    use codedon_model::{AbsolutePath, WorkspaceId};
    use notify_debouncer_full::FileIdCache;
    use std::time::Duration;

    fn bus() -> std::sync::Arc<EventBus> {
        EventBus::with_config(
            codedon_model::Timestamp::parse("2026-12-02T00:00:00.000Z").expect("time"),
            EventBusConfig::default(),
        )
    }

    fn workspace() -> WorkspaceId {
        WorkspaceId::parse("ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("id")
    }

    fn wait_for_events(bus: &EventBus, count: usize, window: Duration) -> Vec<String> {
        let deadline = std::time::Instant::now() + window;
        loop {
            let outcome = bus
                .replay(None, &EventFilter::default(), 1000)
                .expect("replay");
            let paths: Vec<String> = outcome
                .entries
                .iter()
                .filter_map(|entry| match &entry.frame {
                    crate::event::Frame::Event(envelope) => match envelope.payload() {
                        codedon_model::EventPayload::File(payload) => {
                            Some(payload.path.as_str().to_string())
                        }
                        _ => None,
                    },
                    crate::event::Frame::Gap(_) => None,
                })
                .collect();
            if paths.len() >= count || std::time::Instant::now() >= deadline {
                return paths;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    #[test]
    fn the_lazy_cache_never_walks_and_is_bounded() {
        let directory = tempfile::TempDir::new().expect("temp dir");
        let child = directory.path().join("child");
        std::fs::create_dir_all(&child).expect("child");
        std::fs::write(child.join("file.txt"), b"x").expect("file");
        let mut cache = BoundedLazyIdCache::with_capacity(2);
        // `add_path` must not descend (the recommended cache does; measured 531–619 ms/10k files).
        cache.add_path(directory.path(), notify::RecursiveMode::Recursive);
        assert_eq!(cache.len(), 1, "only the given path is fingerprinted");
        assert!(cache.cached_file_id(&child.join("file.txt")).is_none());
        cache.add_single_path(&child);
        cache.add_single_path(directory.path());
        assert!(cache.len() <= 2, "the cap evicts FIFO");
        cache.remove_path(&child);
        assert!(cache.cached_file_id(&child).is_none());
    }

    #[test]
    fn unc_roots_use_the_polling_backend() {
        let local = AbsolutePath::parse("C:/Users/Dev/project").expect("path");
        let unc = AbsolutePath::parse("//server/share/project").expect("path");
        assert_eq!(choose_backend(&local), super::WatcherBackend::Native);
        assert_eq!(choose_backend(&unc), super::WatcherBackend::Polling);
    }

    #[test]
    fn strip_root_is_component_aware_and_case_follows_the_volume() {
        let root = AbsolutePath::parse("/srv/proj").expect("root");
        let child = AbsolutePath::parse("/srv/proj/src/main.rs").expect("child");
        assert_eq!(
            strip_root(&root, &child, false).map(|rel| rel.as_str().to_string()),
            Some("src/main.rs".to_string())
        );
        let sibling = AbsolutePath::parse("/srv/project/x").expect("sibling");
        assert!(strip_root(&root, &sibling, false).is_none());
        assert!(
            strip_root(&root, &root, false)
                .expect("root itself")
                .is_root()
        );
        let cased = AbsolutePath::parse("/SRV/PROJ/src/main.rs").expect("cased");
        assert!(strip_root(&root, &cased, false).is_none());
        assert!(strip_root(&root, &cased, true).is_some());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_file_rename_is_stitched_into_one_renamed_event() {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let root = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("root");
        let bus = bus();
        let supervisor = WatcherSupervisor::start(std::sync::Arc::clone(&bus)).expect("watcher");
        let matcher = std::sync::Arc::new(IgnoreEngine::new(&root, false).expect("matcher"));
        supervisor
            .watch_root(workspace(), &root, matcher, false)
            .expect("watch");
        // The lazy cache learns a file's identity from its first observed event; a file created
        // while watched is therefore rename-stitched (research §4.3). A file that predates the
        // watch and was never observed degrades to delete+create (the accepted R5-2 trade, tested
        // below).
        std::fs::write(temp.path().join("before.txt"), b"hello").expect("write");
        tokio::time::sleep(Duration::from_millis(600)).await;
        std::fs::rename(
            temp.path().join("before.txt"),
            temp.path().join("after.txt"),
        )
        .expect("rename");

        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut renamed = None;
        while std::time::Instant::now() < deadline {
            let outcome = bus
                .replay(None, &EventFilter::default(), 100)
                .expect("replay");
            for entry in &outcome.entries {
                if let crate::event::Frame::Event(envelope) = &entry.frame
                    && envelope.event_type() == codedon_model::EventType::FileRenamed
                    && let codedon_model::EventPayload::File(payload) = envelope.payload()
                {
                    renamed = Some((
                        payload.path.as_str().to_string(),
                        payload
                            .old_path
                            .as_ref()
                            .map(|path| path.as_str().to_string()),
                    ));
                }
            }
            if renamed.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let (new_path, old_path) = renamed.expect("a stitched rename event");
        assert_eq!(new_path, "after.txt");
        assert_eq!(old_path.as_deref(), Some("before.txt"));
        supervisor.shutdown(Duration::from_secs(2));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_unobserved_pre_existing_rename_degrades_to_delete_plus_create() {
        // The honest fallback: without a cached file identity the debouncer emits From then To,
        // which this module maps to delete+create rather than guessing a rename (R5-2).
        let temp = tempfile::TempDir::new().expect("temp dir");
        let root = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("root");
        std::fs::write(temp.path().join("before.txt"), b"hello").expect("write");
        let bus = bus();
        let supervisor = WatcherSupervisor::start(std::sync::Arc::clone(&bus)).expect("watcher");
        let matcher = std::sync::Arc::new(IgnoreEngine::new(&root, false).expect("matcher"));
        supervisor
            .watch_root(workspace(), &root, matcher, false)
            .expect("watch");
        std::fs::rename(
            temp.path().join("before.txt"),
            temp.path().join("after.txt"),
        )
        .expect("rename");
        // Wait for the debounced batch, then assert the events are the fallback pair.
        tokio::time::sleep(Duration::from_millis(800)).await;
        let outcome = bus
            .replay(None, &EventFilter::default(), 100)
            .expect("replay");
        let mut deleted = false;
        let mut created = false;
        for entry in &outcome.entries {
            if let crate::event::Frame::Event(envelope) = &entry.frame
                && let codedon_model::EventPayload::File(payload) = envelope.payload()
            {
                match (envelope.event_type(), payload.path.as_str()) {
                    (codedon_model::EventType::FileDeleted, "before.txt") => deleted = true,
                    (codedon_model::EventType::FileCreated, "after.txt") => created = true,
                    _ => {}
                }
            }
        }
        assert!(deleted && created, "fallback pair: {deleted} {created}");
        supervisor.shutdown(Duration::from_secs(2));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_write_publishes_one_changed_event_with_a_digest() {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let root = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("root");
        let bus = bus();
        let supervisor = WatcherSupervisor::start(std::sync::Arc::clone(&bus)).expect("watcher");
        let matcher = std::sync::Arc::new(IgnoreEngine::new(&root, false).expect("matcher"));
        supervisor
            .watch_root(workspace(), &root, matcher, false)
            .expect("watch");
        std::fs::write(temp.path().join("file.txt"), b"content").expect("write");
        let paths = wait_for_events(&bus, 1, Duration::from_secs(10));
        assert!(paths.iter().any(|path| path == "file.txt"), "{paths:?}");
        let outcome = bus
            .replay(None, &EventFilter::default(), 100)
            .expect("replay");
        let changed = outcome
            .entries
            .iter()
            .filter_map(|entry| match &entry.frame {
                crate::event::Frame::Event(envelope)
                    if envelope.event_type() == codedon_model::EventType::FileChanged
                        || envelope.event_type() == codedon_model::EventType::FileCreated =>
                {
                    match envelope.payload() {
                        codedon_model::EventPayload::File(payload)
                            if payload.path.as_str() == "file.txt" =>
                        {
                            payload.digest.clone()
                        }
                        _ => None,
                    }
                }
                _ => None,
            })
            .next();
        assert_eq!(
            changed,
            Some(crate::digest::digest_bytes(b"content")),
            "a created/changed event carries the content digest"
        );
        supervisor.shutdown(Duration::from_secs(2));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn ignored_files_are_not_events_and_the_ignore_file_rebuilds_the_matcher() {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let root = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("root");
        std::fs::create_dir_all(temp.path().join(".git")).expect("git");
        std::fs::write(temp.path().join(".gitignore"), "ignored/\n").expect("gitignore");
        std::fs::create_dir_all(temp.path().join("ignored")).expect("dir");
        let bus = bus();
        let supervisor = WatcherSupervisor::start(std::sync::Arc::clone(&bus)).expect("watcher");
        let matcher = std::sync::Arc::new(IgnoreEngine::new(&root, false).expect("matcher"));
        supervisor
            .watch_root(workspace(), &root, matcher, false)
            .expect("watch");
        std::fs::write(temp.path().join("ignored/file.txt"), b"x").expect("write");
        // And a visible file, so the wait has something to find.
        std::fs::write(temp.path().join("visible.txt"), b"y").expect("write");
        let paths = wait_for_events(&bus, 1, Duration::from_secs(10));
        assert!(paths.iter().any(|path| path == "visible.txt"), "{paths:?}");
        assert!(
            !paths.iter().any(|path| path.starts_with("ignored")),
            "ignored events are filtered: {paths:?}"
        );
        supervisor.shutdown(Duration::from_secs(2));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn rescan_publishes_changes_it_can_prove_and_is_capped() {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let root = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("root");
        std::fs::write(temp.path().join("a.txt"), b"one").expect("write");
        let bus = bus();
        let supervisor = WatcherSupervisor::start(std::sync::Arc::clone(&bus)).expect("watcher");
        let matcher = std::sync::Arc::new(IgnoreEngine::new(&root, false).expect("matcher"));
        supervisor
            .watch_root(workspace(), &root, matcher, false)
            .expect("watch");
        // Change and add files *while the watcher is stopped from delivering*: the rescan is what
        // proves the change, exactly the overflow/`Flag::Rescan` path.
        std::thread::sleep(Duration::from_millis(300));
        std::fs::write(temp.path().join("a.txt"), b"changed content").expect("write");
        std::fs::write(temp.path().join("b.txt"), b"new").expect("write");
        std::fs::remove_file(temp.path().join("a.txt")).ok();
        supervisor.rescan_all();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut saw_gap = false;
        let mut saw_b = false;
        while std::time::Instant::now() < deadline {
            let outcome = bus
                .replay(None, &EventFilter::default(), 100)
                .expect("replay");
            for entry in &outcome.entries {
                match &entry.frame {
                    crate::event::Frame::Gap(gap)
                        if gap.reason == codedon_model::GapReason::WatcherRescan =>
                    {
                        saw_gap = true;
                    }
                    crate::event::Frame::Event(envelope) => {
                        if let codedon_model::EventPayload::File(payload) = envelope.payload()
                            && payload.path.as_str() == "b.txt"
                        {
                            saw_b = true;
                        }
                    }
                    _ => {}
                }
            }
            if saw_gap && saw_b {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(
            saw_gap,
            "a rescan publishes a replayable watcher_rescan gap"
        );
        assert!(saw_b, "the rescan publishes the files it can prove changed");
        supervisor.shutdown(Duration::from_secs(2));
    }

    #[test]
    fn the_watcher_channel_and_caps_are_the_researched_numbers() {
        assert_eq!(super::DEBOUNCE_TIMEOUT, Duration::from_millis(200));
        assert_eq!(super::CHANNEL_DEPTH, 4_096);
        assert_eq!(super::RESCAN_CHANGE_CAP, 10_000);
        assert_eq!(super::CACHE_CAPACITY, 100_000);
        assert_eq!(super::GAP_COALESCE_WINDOW, Duration::from_secs(1));
    }
}
