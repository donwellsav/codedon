//! The per-session event ring: the bounded live transcript.
//!
//! The contract that makes "the transcript is incomplete" honest: **2 000 events**, **64 KiB per
//! event** in three stages (kept → recursively truncated strings → a tombstone carrying the
//! discriminator and the original size), and `since(since)` returning the events plus a `meta` block
//! whose `gap` says when the client fell behind. The durable copy is the JSONL file; the ring is the
//! live cursor reader's source (`step-10 §4.5`).

use codedon_model::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::clock;
use crate::transcript;

/// The ring's event capacity.
pub const RING_CAPACITY: usize = 2_000;
/// The per-event byte cap (64 KiB).
pub const EVENT_CAP_BYTES: usize = 64 * 1024;
/// The string cap in stage 2 truncation.
pub const STRING_CAP_CHARS: usize = 4_096;

/// What kind of event a row is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentEventKind {
    /// A session status change (starting/idle/prompting/exited/…).
    Status,
    /// An ACP `session/update` payload (verbatim).
    Update,
    /// A permission request/decision.
    Permission,
    /// An error row.
    Error,
    /// A tool/fs-gate activity record (`fs_read`, `fs_write`, `tool`).
    Tool,
    /// A queue event (`agent.queue_updated` and friends).
    Queue,
    /// A turn boundary (`agent.turn`).
    Turn,
}

impl AgentEventKind {
    /// The wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::Update => "update",
            Self::Permission => "permission",
            Self::Error => "error",
            Self::Tool => "tool",
            Self::Queue => "queue",
            Self::Turn => "turn",
        }
    }
}

/// One retained event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentEvent {
    /// The monotonic sequence number within the session.
    pub seq: u64,
    /// When it was emitted.
    pub ts: Timestamp,
    /// The row kind.
    #[serde(rename = "type")]
    pub kind: AgentEventKind,
    /// The payload (already bounded).
    pub payload: Value,
}

/// The cursor meta block: what the reader missed and whether the file is durable.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RingMeta {
    /// How many events the ring evicted.
    pub dropped: u64,
    /// How many events were ever emitted.
    pub emitted: u64,
    /// The oldest retained sequence (0 when empty).
    pub first_seq: u64,
    /// The newest emitted sequence (0 when empty).
    pub last_seq: u64,
    /// How many events this page holds.
    pub count: u64,
    /// True when the requested cursor fell out of the window (the client must resynchronize).
    pub gap: bool,
    /// The last transcript-write failure (the ring keeps working; the view is not durable).
    pub persist_error: Option<String>,
}

/// One page of events plus its meta.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventsPage {
    /// The events, ascending by `seq`.
    pub events: Vec<AgentEvent>,
    /// The cursor meta.
    pub meta: RingMeta,
}

/// The bounded ring.
#[derive(Debug, Clone)]
pub struct EventRing {
    capacity: usize,
    events: std::collections::VecDeque<AgentEvent>,
    next_seq: u64,
    emitted: u64,
    dropped: u64,
    persist_error: Option<String>,
}

impl Default for EventRing {
    fn default() -> Self {
        Self::new(RING_CAPACITY)
    }
}

impl EventRing {
    /// A ring with the given capacity (the production value is [`RING_CAPACITY`]).
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            events: std::collections::VecDeque::with_capacity(capacity.min(64)),
            next_seq: 1,
            emitted: 0,
            dropped: 0,
            persist_error: None,
        }
    }

    /// Emit one event, bounding the payload. Returns the retained event (a tombstone when the
    /// payload could not be bounded) — never a protocol error.
    pub fn push(&mut self, kind: AgentEventKind, payload: Value) -> AgentEvent {
        let seq = self.next_seq;
        self.next_seq += 1;
        self.emitted += 1;
        let event = AgentEvent {
            seq,
            ts: clock::now(),
            kind,
            payload: bound_payload(payload, EVENT_CAP_BYTES),
        };
        if self.events.len() >= self.capacity {
            self.events.pop_front();
            self.dropped += 1;
        }
        self.events.push_back(event.clone());
        event
    }

    /// Emit an event at an explicit timestamp (deterministic tests).
    pub fn push_at(&mut self, kind: AgentEventKind, payload: Value, ts: Timestamp) -> AgentEvent {
        let event = self.push(kind, payload);
        let mut event = event;
        event.ts = ts;
        if let Some(last) = self.events.back_mut() {
            last.ts = ts;
        }
        event
    }

    /// The retained events with `seq > since`, ascending.
    #[must_use]
    pub fn since(&self, since: u64) -> EventsPage {
        let events: Vec<AgentEvent> = self
            .events
            .iter()
            .filter(|event| event.seq > since)
            .cloned()
            .collect();
        let first_seq = self.events.front().map_or(0, |event| event.seq);
        let last_seq = self.events.back().map_or(0, |event| event.seq);
        let gap = since > 0 && first_seq > 0 && since < first_seq.saturating_sub(1);
        EventsPage {
            events,
            meta: RingMeta {
                dropped: self.dropped,
                emitted: self.emitted,
                first_seq,
                last_seq,
                count: self.events.len() as u64,
                gap,
                persist_error: self.persist_error.clone(),
            },
        }
    }

    /// The newest sequence number (0 when empty).
    #[must_use]
    pub fn last_seq(&self) -> u64 {
        self.events.back().map_or(0, |event| event.seq)
    }

    /// How many events were evicted.
    #[must_use]
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Record a transcript-write failure (the ring keeps working; the view says so).
    pub fn set_persist_error(&mut self, error: Option<String>) {
        self.persist_error = error;
    }

    /// The current meta without a page (for the session view).
    #[must_use]
    pub fn meta(&self) -> RingMeta {
        self.since(0).meta
    }
}

/// Bound a payload to `cap` bytes in the three documented stages.
#[must_use]
pub fn bound_payload(payload: Value, cap: usize) -> Value {
    let bytes = serde_json::to_vec(&payload).map_or(0, |bytes| bytes.len());
    if bytes <= cap {
        return payload;
    }
    // Stage 2: recursively truncate strings to 4 096 chars and mark the document.
    let mut stage2 = payload.clone();
    truncate_strings(&mut stage2);
    if let Some(object) = stage2.as_object_mut() {
        object.insert("_truncated".to_string(), Value::Bool(true));
    }
    let stage2_bytes = serde_json::to_vec(&stage2).map_or(usize::MAX, |bytes| bytes.len());
    if stage2_bytes <= cap {
        return stage2;
    }
    // Stage 3: a tombstone carrying the discriminator and the original size.
    let discriminator = transcript::discriminator(&payload)
        .map(str::to_string)
        .or_else(|| {
            payload
                .get("kind")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .or_else(|| {
            payload
                .get("type")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| "unknown".to_string());
    serde_json::json!({
        "_truncated": true,
        "_original_bytes": bytes,
        "sessionUpdate": discriminator,
    })
}

fn truncate_strings(value: &mut Value) {
    match value {
        Value::String(text) => {
            if text.chars().count() > STRING_CAP_CHARS {
                let mut clipped: String = text
                    .chars()
                    .take(STRING_CAP_CHARS.saturating_sub(1))
                    .collect();
                clipped.push('…');
                *text = clipped;
            }
        }
        Value::Array(items) => {
            for item in items {
                truncate_strings(item);
            }
        }
        Value::Object(object) => {
            for (_, item) in object.iter_mut() {
                truncate_strings(item);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{AgentEventKind, EVENT_CAP_BYTES, EventRing, RING_CAPACITY, bound_payload};

    #[test]
    fn the_ring_capacity_and_gap_semantics() {
        let mut ring = EventRing::new(3);
        for index in 0..5 {
            ring.push(AgentEventKind::Status, json!({"n": index}));
        }
        assert_eq!(ring.dropped(), 2);
        let page = ring.since(0);
        assert_eq!(page.events.len(), 3);
        assert_eq!(page.meta.first_seq, 3);
        assert_eq!(page.meta.last_seq, 5);
        assert!(!page.meta.gap);
        let lagging = ring.since(1);
        assert!(
            lagging.meta.gap,
            "a cursor before first_seq-1 must report a gap"
        );
        assert_eq!(lagging.events.len(), 3);
        assert_eq!(ring.since(5).events.len(), 0);
    }

    #[test]
    fn the_production_bound_is_two_thousand() {
        assert_eq!(RING_CAPACITY, 2_000);
        assert_eq!(EVENT_CAP_BYTES, 64 * 1024);
    }

    #[test]
    fn stage_two_truncates_strings_and_marks_the_document() {
        let big = "x".repeat(EVENT_CAP_BYTES);
        let payload = json!({"update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": big}}});
        let bounded = bound_payload(payload, EVENT_CAP_BYTES);
        assert_eq!(bounded["_truncated"], true);
        assert!(
            bounded["update"]["content"]["text"]
                .as_str()
                .unwrap()
                .chars()
                .count()
                <= 4096
        );
    }

    #[test]
    fn stage_three_is_a_tombstone_with_the_discriminator() {
        let mut payload = json!({"update": {"sessionUpdate": "tool_call"}, "rows": []});
        // Many large quoted strings that stage 2 cannot shrink enough (keys are not truncated).
        for index in 0..100 {
            payload["rows"]
                .as_array_mut()
                .expect("rows")
                .push(json!({format!("key-{index}"): "y".repeat(10_000)}));
        }
        let bounded = bound_payload(payload, 4096);
        assert_eq!(bounded["_truncated"], true);
        assert_eq!(bounded["sessionUpdate"], "tool_call");
        assert!(bounded["_original_bytes"].as_u64().unwrap_or(0) > 4096);
        let bytes = serde_json::to_vec(&bounded).expect("json").len();
        assert!(bytes < 4096, "tombstone must fit the cap: {bytes}");
    }

    #[test]
    fn a_persist_error_is_reported_not_fatal() {
        let mut ring = EventRing::new(4);
        ring.set_persist_error(Some("disk full".to_string()));
        ring.push(AgentEventKind::Error, json!({"message": "x"}));
        assert_eq!(ring.meta().persist_error.as_deref(), Some("disk full"));
    }
}
