//! The event bus: one bounded ring of `Event`/`Gap` frames, live fan-out, and cursor replay.
//!
//! # Why a ring of *frames*, not just events
//!
//! A `notify` backend can report a lapse (`Flag::Rescan`) and the watcher's bounded channel can
//! overflow. If only events were retained, a client that reconnects after such an event would never
//! learn it missed changes — silence is the one outcome the product must not have. So the ring holds
//! [`Frame`]s: an [`EventEnvelope`] **or** a [`SseGap`]. A gap is published, broadcast, retained and
//! replayed exactly like an event (research §9.1/§9.6).
//!
//! # The cursor is an `EventId`
//!
//! The committed wire contract's SSE `id:` and `Last-Event-ID`/`?after` cursor **is** the envelope's
//! `evt_<uuidv7>` id (not a per-run integer). UUIDv7 is time-ordered, so a cursor that is not in the
//! ring is classified by a timestamp comparison instead of a heuristic:
//!
//! - older than this engine run's `started_at` → [`GapReason::EngineRestarted`] (the ring is
//!   memory-only; replays cannot cross a restart by design, and the UI reloads);
//! - newer than the newest retained id → the engine never issued it: [`CoreError::EventCursorInvalid`]
//!   (400; a client bug);
//! - otherwise it was issued this run but evicted → [`GapReason::ReplayWindowExceeded`] with the
//!   retained window's `oldest_id`/`newest_id`.
//!
//! `seq` stays inside the envelope for in-payload ordering and for the replay `dropped` arithmetic.
//!
//! # The double-buffer race
//!
//! [`EventBus::replay`] returns the frames **and** the newest sequence number at snapshot time. The
//! engine subscribes to the live broadcast *before* calling replay and drops live entries whose
//! `seq` is `<= snapshot_seq`; that makes "event published between subscribe and snapshot" exactly
//! once and "event published before subscribe" recoverable from the snapshot, without locking the
//! live path (research §9.4).
//!
//! # Bounds (measured, research §9)
//!
//! At most 4,096 entries **and** 32 MiB of serialised frame JSON, evicting the oldest on either
//! bound; at most 64 KiB per frame (a producer over the bound gets a typed error, never a truncated
//! event); at most 8 concurrent SSE subscribers (the 9th is a typed `unavailable`, mapped to 503).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use codedon_model::{
    EventEnvelope, EventId, EventPayload, EventType, GapReason, SseGap, Timestamp, WorkspaceId,
};
use serde_json::Value;
use tokio::sync::broadcast;

use crate::error::CoreError;

/// The production ring's entry bound (research §9.1).
pub const RING_MAX_ENTRIES: usize = 4_096;
/// The production ring's byte bound: 32 MiB of serialised frame JSON.
pub const RING_MAX_BYTES: usize = 32 * 1024 * 1024;
/// Live fan-out capacity (one broadcast slot per ring slot).
pub const BROADCAST_CAPACITY: usize = 4_096;
/// The largest serialised frame a producer may publish (64 KiB).
pub const MAX_FRAME_BYTES: usize = 64 * 1024;
/// The per-path event dedupe window (a route write and the watcher's echo collapse into one event).
pub const DEDUPE_WINDOW: std::time::Duration = std::time::Duration::from_millis(250);
/// The dedupe map's bound (cleared when exceeded; research §11.4 `10k`).
pub const DEDUPE_CAPACITY: usize = 10_000;
/// The concurrent SSE subscriber cap (the 9th gets `unavailable`).
pub const MAX_SUBSCRIBERS: usize = 8;

/// The bus configuration. Production uses [`Default`]; tests use a small ring so eviction and
/// dropped-subscriber classification can be exercised without allocating 32 MiB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventBusConfig {
    /// Maximum retained entries.
    pub max_entries: usize,
    /// Maximum retained serialised bytes.
    pub max_bytes: usize,
    /// Broadcast channel capacity.
    pub broadcast_capacity: usize,
    /// Maximum serialised frame bytes.
    pub max_frame_bytes: usize,
    /// Maximum concurrent subscriptions.
    pub max_subscribers: usize,
}

impl Default for EventBusConfig {
    fn default() -> Self {
        Self {
            max_entries: RING_MAX_ENTRIES,
            max_bytes: RING_MAX_BYTES,
            broadcast_capacity: BROADCAST_CAPACITY,
            max_frame_bytes: MAX_FRAME_BYTES,
            max_subscribers: MAX_SUBSCRIBERS,
        }
    }
}

/// One frame in the ring: a typed event or a replayable gap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    /// A normal model event.
    Event(EventEnvelope),
    /// A replayable gap notice.
    Gap(SseGap),
}

impl Frame {
    /// The frame's event id (the SSE `id:` field).
    #[must_use]
    pub fn id(&self) -> &EventId {
        match self {
            Self::Event(event) => event.id(),
            Self::Gap(gap) => &gap.id,
        }
    }

    /// The event type, for an [`Frame::Event`].
    #[must_use]
    pub fn event_type(&self) -> Option<EventType> {
        match self {
            Self::Event(event) => Some(event.event_type()),
            Self::Gap(_) => None,
        }
    }

    /// The workspace the event is about, when workspace-scoped.
    #[must_use]
    pub fn workspace(&self) -> Option<&WorkspaceId> {
        match self {
            Self::Event(event) => event.workspace(),
            Self::Gap(_) => None,
        }
    }

    /// The frame as the JSON that goes in the SSE `data:` field.
    ///
    /// Serialised once at publish: the ring stores the bytes, so a replay of 4,096 frames does not
    /// re-serialise them (measured replay cost 14 µs).
    fn data_json(&self) -> Result<String, CoreError> {
        match self {
            Self::Event(event) => serde_json::to_string(event).map_err(|error| CoreError::Io {
                context: "cannot serialise an event envelope".to_string(),
                source: std::io::Error::other(error.to_string()),
            }),
            Self::Gap(gap) => serde_json::to_string(gap).map_err(|error| CoreError::Io {
                context: "cannot serialise an SSE gap".to_string(),
                source: std::io::Error::other(error.to_string()),
            }),
        }
    }
}

/// A retained frame plus its place in the ring.
#[derive(Debug, Clone)]
pub struct RingEntry {
    /// The per-run monotonic sequence (gaps consume a sequence too, so ordering is total).
    pub seq: u64,
    /// The frame itself.
    pub frame: Frame,
    /// The JSON body that goes in the SSE `data:` field.
    pub data: String,
    /// `data.len()` — the ring's byte accounting.
    pub bytes: usize,
}

impl RingEntry {
    /// The frame's event id.
    #[must_use]
    pub fn id(&self) -> &EventId {
        self.frame.id()
    }

    /// The event type, for an event frame.
    #[must_use]
    pub fn event_type(&self) -> Option<EventType> {
        self.frame.event_type()
    }

    /// The gap, for a gap frame.
    #[must_use]
    pub fn gap(&self) -> Option<&SseGap> {
        match &self.frame {
            Frame::Gap(gap) => Some(gap),
            Frame::Event(_) => None,
        }
    }
}

/// A replay filter: a topic is a filter here, never a second ring.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EventFilter {
    /// Only frames about this workspace (gaps are engine-wide and always pass).
    pub workspace: Option<WorkspaceId>,
    /// Only these event types; an empty/absent list means every type.
    pub types: Option<Vec<EventType>>,
}

impl EventFilter {
    /// True when the frame passes the filter. A **gap always passes**: filtering gaps out is how a
    /// filtered stream would silently hide a lapse.
    #[must_use]
    pub fn matches(&self, entry: &RingEntry) -> bool {
        let Some(event_type) = entry.event_type() else {
            return true;
        };
        if let Some(types) = &self.types
            && !types.contains(&event_type)
        {
            return false;
        }
        if let Some(workspace) = &self.workspace
            && entry.frame.workspace() != Some(workspace)
        {
            return false;
        }
        true
    }
}

/// What a replay call returns.
#[derive(Debug, Clone, Default)]
pub struct ReplayOutcome {
    /// The retained frames after the cursor that pass the filter, in sequence order.
    pub entries: Vec<Arc<RingEntry>>,
    /// The gap classification when the cursor could not be resumed exactly (or the ring is empty
    /// and the client asked for "everything").
    pub gap: Option<SseGap>,
    /// The id to use as the next cursor when `has_more` is true.
    pub next: Option<EventId>,
    /// True when more retained frames exist after `next`.
    pub has_more: bool,
    /// Events missed between the client's cursor and the first returned frame, when knowable.
    pub dropped: u64,
    /// The newest sequence at snapshot time; live frames with `seq <= this` are already in the
    /// replay and must not be emitted twice.
    pub snapshot_seq: u64,
}

/// Ring/subscriber counters for `doctor` and the support bundle.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RingStats {
    /// Retained frame count.
    pub retained_entries: usize,
    /// Retained serialised bytes.
    pub retained_bytes: usize,
    /// Frames evicted since the engine started.
    pub evicted: u64,
    /// The sequence of the newest retained frame (0 when empty).
    pub newest_seq: u64,
    /// Current subscribers.
    pub subscribers: usize,
    /// The configured subscriber cap.
    pub max_subscribers: usize,
}

#[derive(Debug)]
struct Ring {
    entries: VecDeque<Arc<RingEntry>>,
    bytes: usize,
    evicted: u64,
}

/// The event bus. One per engine run; shared as `Arc<EventBus>`.
#[derive(Debug)]
pub struct EventBus {
    config: EventBusConfig,
    ring: Mutex<Ring>,
    next_seq: AtomicU64,
    tx: broadcast::Sender<Arc<RingEntry>>,
    subscribers: AtomicUsize,
    started_at: Timestamp,
    /// Per-path dedupe: a route write and the watcher's echo of the same change collapse within
    /// [`DEDUPE_WINDOW`] when the content digest is unchanged (research §11.4).
    dedupe: Mutex<std::collections::HashMap<String, std::time::Instant>>,
}

impl EventBus {
    /// Create a bus for one engine run. `started_at` is the run's start timestamp, used to classify
    /// a stale cursor as [`GapReason::EngineRestarted`].
    #[must_use]
    pub fn new(started_at: Timestamp) -> Arc<Self> {
        Self::with_config(started_at, EventBusConfig::default())
    }

    /// Create a bus with an explicit configuration (the tests use a small ring).
    #[must_use]
    pub fn with_config(started_at: Timestamp, config: EventBusConfig) -> Arc<Self> {
        let (tx, _receiver) = broadcast::channel(config.broadcast_capacity.max(1));
        Arc::new(Self {
            config,
            ring: Mutex::new(Ring {
                entries: VecDeque::new(),
                bytes: 0,
                evicted: 0,
            }),
            next_seq: AtomicU64::new(1),
            tx,
            subscribers: AtomicUsize::new(0),
            started_at,
            dedupe: Mutex::new(std::collections::HashMap::new()),
        })
    }

    /// The configuration in force (the engine logs it; `doctor` prints the caps).
    #[must_use]
    pub const fn config(&self) -> &EventBusConfig {
        &self.config
    }

    /// The run's start timestamp (the `engine_restarted` boundary).
    #[must_use]
    pub const fn started_at(&self) -> Timestamp {
        self.started_at
    }

    /// Mint the next per-run sequence.
    pub fn next_sequence(&self) -> u64 {
        self.next_seq.fetch_add(1, Ordering::SeqCst)
    }

    /// Publish a model event: mints the `EventId` (UUIDv7) and `seq`, timestamps it, retains it and
    /// fans it out.
    pub fn publish_event(
        &self,
        event_type: EventType,
        workspace: Option<WorkspaceId>,
        payload: EventPayload,
    ) -> Result<Arc<RingEntry>, CoreError> {
        let seq = self.next_sequence();
        let envelope = EventEnvelope::new(
            EventId::mint(),
            seq,
            event_type,
            workspace,
            now_timestamp()?,
            payload,
        )
        .map_err(|error| CoreError::InvalidRequest {
            message: error.to_string(),
        })?;
        self.push(Frame::Event(envelope), seq)
    }

    /// Build a payload from a JSON body and publish it (the engine's route-facing helper).
    pub fn publish_payload(
        &self,
        event_type: EventType,
        workspace: Option<WorkspaceId>,
        payload: Value,
    ) -> Result<Arc<RingEntry>, CoreError> {
        let payload = EventPayload::from_parts(event_type, payload).map_err(|error| {
            CoreError::InvalidRequest {
                message: error.to_string(),
            }
        })?;
        self.publish_event(event_type, workspace, payload)
    }

    /// Publish a `file.*` event with the per-path dedupe of research §11.4.
    ///
    /// Returns `Ok(None)` when an identical event (same workspace, path, type and digest) was
    /// published within [`DEDUPE_WINDOW`] — the route write and the watcher's echo of the same save
    /// collapse into one event. A content change (different digest) is never deduped.
    pub fn publish_file_event(
        &self,
        workspace: WorkspaceId,
        path: codedon_model::RootRelativePath,
        kind: codedon_model::FileKind,
        event_type: EventType,
        digest: Option<codedon_model::FileDigest>,
        old_path: Option<codedon_model::RootRelativePath>,
    ) -> Result<Option<Arc<RingEntry>>, CoreError> {
        // Only created/changed events are deduped: a delete or rename is never collapsed, and two
        // changes with the *same* content digest are the same change for the client. The key ignores
        // the exact event type so a route's `created` and the watcher's `changed` echo of the same
        // save collapse into one.
        let dedupable = matches!(event_type, EventType::FileCreated | EventType::FileChanged);
        if dedupable {
            let key = format!(
                "{}|{}|{}",
                workspace.as_str(),
                path.as_str(),
                digest
                    .as_ref()
                    .map_or("", codedon_model::FileDigest::as_str)
            );
            let mut dedupe = self.dedupe.lock().map_err(|_| poisoned())?;
            let now = std::time::Instant::now();
            if let Some(last) = dedupe.get(&key)
                && now.duration_since(*last) < DEDUPE_WINDOW
            {
                return Ok(None);
            }
            if dedupe.len() >= DEDUPE_CAPACITY {
                dedupe.clear();
            }
            dedupe.insert(key, now);
        }
        let payload = codedon_model::FileEventPayload {
            workspace: workspace.clone(),
            path,
            kind,
            digest,
            old_path,
        };
        self.publish_event(event_type, Some(workspace), EventPayload::File(payload))
            .map(Some)
    }

    /// Publish a workspace lifecycle event.
    pub fn publish_workspace_event(
        &self,
        workspace: &WorkspaceId,
        name: &str,
        event_type: EventType,
    ) -> Result<Arc<RingEntry>, CoreError> {
        self.publish_event(
            event_type,
            Some(workspace.clone()),
            EventPayload::Workspace(codedon_model::WorkspaceEventPayload {
                workspace: workspace.clone(),
                name: name.to_string(),
            }),
        )
    }

    /// Publish a replayable gap frame.
    pub fn publish_gap(
        &self,
        reason: GapReason,
        detail: Option<String>,
    ) -> Result<Arc<RingEntry>, CoreError> {
        let mut gap = SseGap::new(EventId::mint(), reason);
        if let Some(detail) = detail {
            gap = gap.with_detail(detail);
        }
        // The gap carries the retained window's bounds so a client can show the damage.
        {
            let ring = self.ring.lock().map_err(|_| poisoned())?;
            gap = gap.with_window(
                ring.entries.front().map(|entry| entry.id().clone()),
                ring.entries.back().map(|entry| entry.id().clone()),
            );
        }
        let seq = self.next_sequence();
        self.push(Frame::Gap(gap), seq)
    }

    /// Publish a pre-built gap classification (replay uses this to retain its gap for future
    /// reconnects).
    pub fn publish_gap_frame(&self, gap: SseGap) -> Result<Arc<RingEntry>, CoreError> {
        let seq = self.next_sequence();
        self.push(Frame::Gap(gap), seq)
    }

    fn push(&self, frame: Frame, seq: u64) -> Result<Arc<RingEntry>, CoreError> {
        let data = frame.data_json()?;
        let bytes = data.len();
        if bytes > self.config.max_frame_bytes {
            return Err(CoreError::EventTooLarge {
                bytes,
                limit: self.config.max_frame_bytes,
            });
        }
        let entry = Arc::new(RingEntry {
            seq,
            frame,
            data,
            bytes,
        });
        {
            let mut ring = self.ring.lock().map_err(|_| poisoned())?;
            ring.entries.push_back(Arc::clone(&entry));
            ring.bytes = ring.bytes.saturating_add(bytes);
            while ring.entries.len() > self.config.max_entries || ring.bytes > self.config.max_bytes
            {
                let Some(evicted) = ring.entries.pop_front() else {
                    break;
                };
                ring.bytes = ring.bytes.saturating_sub(evicted.bytes);
                ring.evicted = ring.evicted.saturating_add(1);
            }
        }
        // A send error means "no subscriber"; the ring already has the frame, and replay covers a
        // late subscriber, so this is not an error for the publisher.
        let _ = self.tx.send(Arc::clone(&entry));
        Ok(entry)
    }

    /// Subscribe to live frames, enforcing the concurrent-subscriber cap.
    pub fn subscribe(self: &Arc<Self>) -> Result<Subscription, CoreError> {
        let previous = self.subscribers.fetch_add(1, Ordering::SeqCst);
        if previous >= self.config.max_subscribers {
            self.subscribers.fetch_sub(1, Ordering::SeqCst);
            return Err(CoreError::Unavailable {
                message: format!(
                    "the event stream already has {} subscribers (the cap); retry after one closes",
                    self.config.max_subscribers
                ),
            });
        }
        Ok(Subscription {
            bus: Arc::clone(self),
            receiver: self.tx.subscribe(),
        })
    }

    /// The current subscriber count (for `doctor` and tests).
    #[must_use]
    pub fn subscribers(&self) -> usize {
        self.subscribers.load(Ordering::SeqCst)
    }

    /// Replay retained frames after `cursor`, classifying a cursor that cannot be resumed.
    ///
    /// The caller must subscribe to the live broadcast **before** calling this and must drop live
    /// entries with `seq <= outcome.snapshot_seq` (see the module docs).
    ///
    /// A cursor that this run can never have issued is [`CoreError::EventCursorInvalid`] (the
    /// engine maps it to 400); a legitimate but unresumable cursor returns an outcome with a
    /// classified [`ReplayOutcome::gap`] and no entries.
    pub fn replay(
        &self,
        cursor: Option<&EventId>,
        filter: &EventFilter,
        limit: usize,
    ) -> Result<ReplayOutcome, CoreError> {
        let ring = self.ring.lock().map_err(|_| poisoned())?;
        let snapshot_seq = ring.entries.back().map_or(0, |entry| entry.seq);
        let mut outcome = ReplayOutcome {
            snapshot_seq,
            ..ReplayOutcome::default()
        };
        let start = match cursor {
            None => 0,
            Some(cursor) => match ring.entries.iter().position(|entry| entry.id() == cursor) {
                Some(index) => index + 1,
                None => {
                    if self.cursor_is_invalid_locked(&ring, cursor) {
                        return Err(CoreError::EventCursorInvalid {
                            cursor: cursor.as_str().to_string(),
                        });
                    }
                    outcome.gap = Some(classify_missing_cursor(&ring, cursor, self.started_at));
                    return Ok(outcome);
                }
            },
        };
        let limit = limit.max(1);
        let mut matched: Vec<Arc<RingEntry>> = Vec::new();
        let mut extra = false;
        for entry in ring.entries.iter().skip(start) {
            if !filter.matches(entry) {
                continue;
            }
            if matched.len() >= limit {
                extra = true;
                break;
            }
            matched.push(Arc::clone(entry));
        }
        if let (Some(cursor_entry), Some(last)) = (
            cursor.and_then(|cursor| ring.entries.iter().find(|entry| entry.id() == cursor)),
            matched.last(),
        ) {
            // Sequence slots between the cursor and the last returned frame, minus the returned
            // count (the contract's `dropped` definition; gaps consume sequence slots too).
            let span = last.seq.saturating_sub(cursor_entry.seq + 1);
            outcome.dropped = span.saturating_sub(u64::try_from(matched.len()).unwrap_or(0));
        }
        outcome.next = matched.last().map(|entry| entry.id().clone());
        outcome.has_more = extra;
        outcome.entries = matched;
        Ok(outcome)
    }

    /// True when `cursor` could never have been issued by this run: it is newer than every retained
    /// frame and newer than the engine start. The engine returns 400 `event_cursor_invalid` for it
    /// instead of pretending it is an ordinary gap.
    #[must_use]
    pub fn cursor_is_invalid(&self, cursor: &EventId) -> bool {
        let Ok(ring) = self.ring.lock() else {
            return false;
        };
        self.cursor_is_invalid_locked(&ring, cursor)
    }

    fn cursor_is_invalid_locked(&self, ring: &Ring, cursor: &EventId) -> bool {
        let Some(cursor_millis) = cursor_timestamp_millis(cursor) else {
            return true;
        };
        if cursor_millis < self.started_at.as_unix_millis() {
            // A previous run's id is stale, not invalid: it gets `engine_restarted`.
            return false;
        }
        match ring.entries.back() {
            Some(newest) => cursor.as_uuid() > newest.id().as_uuid(),
            // An empty ring at/after the start cannot contain a valid cursor: the only ids this
            // run issues are issued when a frame is pushed, so a non-empty-ring id is impossible.
            None => true,
        }
    }

    /// Ring and subscriber counters.
    #[must_use]
    pub fn stats(&self) -> RingStats {
        let Ok(ring) = self.ring.lock() else {
            return RingStats::default();
        };
        RingStats {
            retained_entries: ring.entries.len(),
            retained_bytes: ring.bytes,
            evicted: ring.evicted,
            newest_seq: ring.entries.back().map_or(0, |entry| entry.seq),
            subscribers: self.subscribers(),
            max_subscribers: self.config.max_subscribers,
        }
    }
}

/// Classify a cursor that is not present in the ring (callers have already ruled out an invalid
/// future cursor).
fn classify_missing_cursor(ring: &Ring, cursor: &EventId, started_at: Timestamp) -> SseGap {
    let oldest = ring.entries.front().map(|entry| entry.id().clone());
    let newest = ring.entries.back().map(|entry| entry.id().clone());
    let reason = match cursor_timestamp_millis(cursor) {
        Some(cursor_millis) if cursor_millis < started_at.as_unix_millis() => {
            GapReason::EngineRestarted
        }
        _ => GapReason::ReplayWindowExceeded,
    };
    SseGap::new(EventId::mint(), reason)
        .with_window(oldest, newest)
        .with_detail(detail_for(&reason))
}

fn detail_for(reason: &GapReason) -> String {
    match reason {
        GapReason::EngineRestarted => {
            "the event ring is memory-only; this cursor predates the engine run".to_string()
        }
        GapReason::ReplayWindowExceeded => {
            "the cursor was evicted from the bounded event ring; resynchronize".to_string()
        }
        GapReason::Dropped => "a live subscriber fell behind the broadcast channel".to_string(),
        GapReason::WatcherRescan => "the OS watcher reported a lapse".to_string(),
        GapReason::WatcherOverflow => "the watcher's bounded channel overflowed".to_string(),
        GapReason::RescanRequired => "the watcher rescan hit its change cap".to_string(),
    }
}

fn poisoned() -> CoreError {
    CoreError::Io {
        context: "the event ring lock is poisoned".to_string(),
        source: std::io::Error::other("poisoned"),
    }
}

/// The cursor's UUIDv7 timestamp in Unix milliseconds.
fn cursor_timestamp_millis(cursor: &EventId) -> Option<i64> {
    let (seconds, nanos) = cursor.as_uuid().get_timestamp()?.to_unix();
    let millis = i128::from(seconds) * 1000 + i128::from(nanos / 1_000_000);
    i64::try_from(millis).ok()
}

fn now_timestamp() -> Result<Timestamp, CoreError> {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| CoreError::Clock {
            source: codedon_model::TimestampError::OutOfRange,
        })?;
    let millis = i64::try_from(elapsed.as_millis()).map_err(|_| CoreError::Clock {
        source: codedon_model::TimestampError::OutOfRange,
    })?;
    Timestamp::from_unix_millis(millis).map_err(|source| CoreError::Clock { source })
}

/// A live subscription: the broadcast receiver plus the cap bookkeeping.
///
/// Dropping the subscription decrements the subscriber count, so an aborted HTTP stream cannot leak
/// a slot.
#[derive(Debug)]
pub struct Subscription {
    bus: Arc<EventBus>,
    receiver: broadcast::Receiver<Arc<RingEntry>>,
}

impl Subscription {
    /// Receive the next live frame.
    ///
    /// [`broadcast::error::RecvError::Lagged`] is the exact number of frames the subscriber missed;
    /// the engine turns it into a `gap{reason:"dropped", dropped:N}` frame and continues.
    pub async fn recv(&mut self) -> Result<Arc<RingEntry>, broadcast::error::RecvError> {
        self.receiver.recv().await
    }

    /// A non-blocking receive (the engine's SSE loop uses `recv`).
    pub fn try_recv(&mut self) -> Result<Arc<RingEntry>, broadcast::error::TryRecvError> {
        self.receiver.try_recv()
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.bus.subscribers.fetch_sub(1, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::{EventBus, EventBusConfig, EventFilter, MAX_FRAME_BYTES};
    use codedon_model::{
        EventId, EventPayload, EventType, FileEventPayload, FileKind, GapReason, RootRelativePath,
        Timestamp, WorkspaceId,
    };

    fn stamp(text: &str) -> Timestamp {
        Timestamp::parse(text).expect("timestamp")
    }

    fn workspace() -> WorkspaceId {
        WorkspaceId::parse("ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("id")
    }

    fn file_payload(path: &str) -> EventPayload {
        EventPayload::File(FileEventPayload {
            workspace: workspace(),
            path: RootRelativePath::parse(path).expect("path"),
            kind: FileKind::File,
            digest: None,
            old_path: None,
        })
    }

    fn small_bus() -> std::sync::Arc<EventBus> {
        EventBus::with_config(
            stamp("2026-12-02T00:00:00.000Z"),
            EventBusConfig {
                max_entries: 8,
                max_bytes: 4096,
                broadcast_capacity: 4,
                max_frame_bytes: MAX_FRAME_BYTES,
                max_subscribers: 2,
            },
        )
    }

    fn publish(bus: &EventBus, path: &str) -> std::sync::Arc<super::RingEntry> {
        bus.publish_event(
            EventType::FileChanged,
            Some(workspace()),
            file_payload(path),
        )
        .expect("publish")
    }

    #[test]
    fn events_are_ordered_and_replay_after_a_cursor_is_exactly_once() {
        let bus = small_bus();
        let mut ids = Vec::new();
        for index in 0..5 {
            let entry = publish(&bus, &format!("f{index}.txt"));
            ids.push(entry.id().clone());
        }
        let outcome = bus
            .replay(Some(&ids[1]), &EventFilter::default(), 100)
            .expect("replay");
        assert_eq!(outcome.gap, None);
        assert_eq!(outcome.entries.len(), 3);
        assert_eq!(outcome.entries[0].id(), &ids[2]);
        assert_eq!(outcome.entries[2].id(), &ids[4]);
        assert!(!outcome.has_more);
        assert_eq!(outcome.dropped, 0);
        assert_eq!(outcome.next.as_ref(), Some(&ids[4]));
    }

    #[test]
    fn a_full_replay_returns_the_retained_window() {
        let bus = small_bus();
        for index in 0..3 {
            publish(&bus, &format!("f{index}.txt"));
        }
        let outcome = bus
            .replay(None, &EventFilter::default(), 100)
            .expect("replay");
        assert_eq!(outcome.entries.len(), 3);
        assert_eq!(outcome.gap, None);
    }

    #[test]
    fn ring_eviction_is_classified_as_replay_window_exceeded() {
        let bus = small_bus();
        let first = publish(&bus, "first.txt");
        for index in 0..10 {
            publish(&bus, &format!("f{index}.txt"));
        }
        let stats = bus.stats();
        assert_eq!(stats.retained_entries, 8);
        assert!(stats.evicted >= 3);
        let outcome = bus
            .replay(Some(first.id()), &EventFilter::default(), 100)
            .expect("replay");
        let gap = outcome.gap.expect("classified gap");
        assert_eq!(gap.reason, GapReason::ReplayWindowExceeded);
        assert!(gap.oldest_id.is_some());
        assert!(gap.newest_id.is_some());
        assert!(outcome.entries.is_empty());
    }

    #[test]
    fn a_cursor_from_a_previous_run_is_engine_restarted() {
        // A cursor minted before this run's started_at: the previous run's id.
        let previous = EventId::mint();
        let bus =
            EventBus::with_config(stamp("2099-01-01T00:00:00.000Z"), EventBusConfig::default());
        publish(&bus, "a.txt");
        let outcome = bus
            .replay(Some(&previous), &EventFilter::default(), 100)
            .expect("replay");
        let gap = outcome.gap.expect("gap");
        assert_eq!(gap.reason, GapReason::EngineRestarted);
    }

    #[test]
    fn gaps_are_retained_broadcast_and_replayed_like_events() {
        let bus = small_bus();
        let before = publish(&bus, "a.txt");
        let gap_entry = bus
            .publish_gap(
                GapReason::WatcherRescan,
                Some("directory rename".to_string()),
            )
            .expect("gap");
        let after = publish(&bus, "b.txt");
        assert!(gap_entry.gap().is_some());
        assert!(gap_entry.data.contains("watcher_rescan"));
        assert!(gap_entry.gap().expect("gap").oldest_id.is_some());

        let outcome = bus
            .replay(Some(before.id()), &EventFilter::default(), 100)
            .expect("replay");
        assert_eq!(outcome.entries.len(), 2);
        assert!(outcome.entries[0].gap().is_some(), "gap replays in order");
        assert_eq!(outcome.entries[1].id(), after.id());
    }

    #[test]
    fn a_workspace_or_type_filter_never_hides_gaps() {
        let bus = small_bus();
        publish(&bus, "a.txt");
        bus.publish_gap(GapReason::WatcherOverflow, None)
            .expect("gap");
        let filter = EventFilter {
            workspace: Some(workspace()),
            types: Some(vec![EventType::FileDeleted]),
        };
        let outcome = bus.replay(None, &filter, 100).expect("replay");
        assert_eq!(outcome.entries.len(), 1);
        assert!(outcome.entries[0].gap().is_some());
    }

    #[test]
    fn a_per_frame_oversize_payload_is_refused_not_truncated() {
        let bus = small_bus();
        let huge = "x".repeat(MAX_FRAME_BYTES);
        let error = bus
            .publish_event(
                EventType::AgentStarted,
                Some(workspace()),
                EventPayload::Agent(codedon_model::AgentEventPayload {
                    session: codedon_model::SessionId::mint(),
                    workspace: Some(workspace()),
                    method: "session/update".to_string(),
                    summary: Some(huge),
                }),
            )
            .expect_err("too large");
        assert_eq!(error.code(), "payload_too_large");
        // Nothing was retained or published.
        assert_eq!(bus.stats().retained_entries, 0);
    }

    #[tokio::test]
    async fn the_subscriber_cap_is_enforced_and_released_on_drop() {
        let bus = small_bus();
        let first = bus.subscribe().expect("first");
        let _second = bus.subscribe().expect("second");
        let error = bus.subscribe().expect_err("third is over the cap of two");
        assert_eq!(error.code(), "unavailable");
        assert!(matches!(error, crate::CoreError::Unavailable { .. }));
        assert_eq!(bus.subscribers(), 2);
        drop(first);
        assert_eq!(bus.subscribers(), 1);
        let _third = bus.subscribe().expect("a slot was released");
    }

    #[tokio::test]
    async fn a_lagged_subscriber_reports_the_exact_dropped_count() {
        let bus = small_bus();
        let mut subscription = bus.subscribe().expect("subscribe");
        // Do not read while publishing more than the broadcast capacity.
        for index in 0..20 {
            publish(&bus, &format!("f{index}.txt"));
        }
        let error = subscription.recv().await.expect_err("lagged");
        match error {
            tokio::sync::broadcast::error::RecvError::Lagged(dropped) => {
                assert!(dropped >= 1, "the lagged count is exact and non-zero");
            }
            other => panic!("expected Lagged, got {other:?}"),
        }
        // Delivery continues after a Lagged, so the engine can emit gap{dropped} and resume.
        let next = subscription.recv().await.expect("recovers after lag");
        assert!(next.id().as_str().starts_with("evt_"));
    }

    #[test]
    fn statistics_reflect_the_ring_and_the_byte_bound() {
        let bus = small_bus();
        for index in 0..20 {
            publish(&bus, &format!("path-{index}.txt"));
        }
        let stats = bus.stats();
        assert!(stats.retained_bytes <= 4096, "{stats:?}");
        assert!(stats.retained_entries <= 8);
        assert!(stats.evicted > 0);
        assert!(stats.newest_seq >= 20);
        assert_eq!(stats.max_subscribers, 2);
    }

    #[test]
    fn the_production_limits_are_the_researched_numbers() {
        let config = EventBusConfig::default();
        assert_eq!(config.max_entries, 4096);
        assert_eq!(config.max_bytes, 32 * 1024 * 1024);
        assert_eq!(config.max_frame_bytes, 64 * 1024);
        assert_eq!(config.max_subscribers, 8);
        assert_eq!(config.broadcast_capacity, 4096);
    }

    #[test]
    fn unissued_future_cursors_are_reported_as_invalid() {
        let bus = small_bus();
        publish(&bus, "a.txt");
        // Every id the run issued is <= the newest retained id; a freshly minted one is newer.
        let future = EventId::mint();
        assert!(bus.cursor_is_invalid(&future));
        let retained = bus
            .replay(None, &EventFilter::default(), 100)
            .expect("replay")
            .entries
            .last()
            .expect("at least one retained frame")
            .id()
            .clone();
        assert!(!bus.cursor_is_invalid(&retained));
        // A previous run's id (older than the start) is stale, not invalid.
        let previous_run = EventId::parse("evt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("id");
        assert!(!bus.cursor_is_invalid(&previous_run));
        // And replay refuses an invalid cursor with the typed error the engine maps to 400.
        let error = bus
            .replay(Some(&future), &EventFilter::default(), 100)
            .expect_err("invalid cursor");
        assert_eq!(error.code(), "event_cursor_invalid");
    }
}
