//! `/v1/events` — the server-sent-event stream and its replay endpoint.
//!
//! The event payload itself is the model's [`EventEnvelope`] (`codedon-model/event`); this
//! module owns the transport shapes:
//!
//! - `GET /v1/events` — `text/event-stream`. Each frame is the SSE form of one
//!   [`EventEnvelope`]: `id: <evt_…>`, `event: <type>`, `data: <envelope JSON>`.
//! - `GET /v1/events/replay` — the same events as a JSON array, for a client that (re)connected
//!   after the ring dropped something or that resumes with `Last-Event-ID`.
//!
//! Resume semantics: `Last-Event-ID` carries the envelope's `id`; the ring is indexed by `seq`
//! (monotonic per stream), and the engine answers with every event after that sequence. If the
//! requested point fell out of the ring, the replay reports a gap
//! ([`crate::ErrorCode::EventsGap`]) rather than silently skipping events — a client that
//! cannot tolerate a gap must resynchronize by reloading state.

use serde::{Deserialize, Serialize};

use codedon_model::{EventEnvelope, EventId, EventType, WorkspaceId};

/// The SSE content type.
pub const SSE_CONTENT_TYPE: &str = "text/event-stream";
/// The header a reconnecting `EventSource` sends automatically.
pub const LAST_EVENT_ID_HEADER: &str = "Last-Event-ID";
/// The query parameter carrying a starting event id (for clients that cannot set the header).
pub const AFTER_QUERY_PARAM: &str = "after";

/// `GET /v1/events` query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventStreamQuery {
    /// Only stream events for this workspace (absent = the whole engine).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<WorkspaceId>,
    /// Only stream these event types (absent = all).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub types: Option<Vec<EventType>>,
}

/// `GET /v1/events/replay` query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventsReplayQuery {
    /// Only replay events for this workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<WorkspaceId>,
    /// Only replay these event types.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub types: Option<Vec<EventType>>,
    /// Resume strictly after this event id (the `Last-Event-ID` value).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<EventId>,
    /// Maximum events to return (server-capped).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// `GET /v1/events/replay` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventsReplayResponse {
    /// The replayed events, in sequence order.
    pub events: Vec<EventEnvelope>,
    /// The id to use as the next `after`/`Last-Event-ID` when `has_more` is true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<EventId>,
    /// True when more retained events exist after `next`.
    pub has_more: bool,
    /// Events dropped from the ring since the client's cursor, when the engine can prove it.
    /// A non-zero value means the client missed events and must resynchronize.
    #[serde(default)]
    pub dropped: u64,
}

impl EventsReplayResponse {
    /// An empty replay.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            events: Vec::new(),
            next: None,
            has_more: false,
            dropped: 0,
        }
    }
}

/// One event as an SSE frame, plus its envelope (for typed consumers and tests).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SseEvent {
    /// The `id:` field (the envelope's id).
    pub id: EventId,
    /// The `event:` field (the envelope's type).
    pub event: EventType,
    /// The `data:` field object (the envelope itself).
    pub data: EventEnvelope,
}

impl SseEvent {
    /// Build the SSE frame for an envelope.
    #[must_use]
    pub fn from_envelope(envelope: EventEnvelope) -> Self {
        Self {
            id: envelope.id().clone(),
            event: envelope.event_type(),
            data: envelope,
        }
    }

    /// Render the wire frame, including the terminating blank line.
    ///
    /// The JSON is compact and single-line, so no `data:` continuation lines are needed; the
    /// field order is `id`, `event`, `data`, then the blank line.
    #[must_use]
    pub fn render(&self) -> String {
        let json = serde_json::to_string(&self.data)
            .expect("an EventEnvelope is always serialisable to JSON");
        format!("id: {}\nevent: {}\ndata: {json}\n\n", self.id, self.event)
    }
}

#[cfg(test)]
mod tests {
    use super::{EventStreamQuery, EventsReplayQuery, EventsReplayResponse, SseEvent};
    use codedon_model::{
        EventEnvelope, EventId, EventPayload, EventType, FileEventPayload, FileKind,
        RootRelativePath, Timestamp, WorkspaceId,
    };

    fn workspace() -> WorkspaceId {
        WorkspaceId::parse("ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("id")
    }

    fn event_id() -> EventId {
        EventId::parse("evt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("id")
    }

    fn envelope() -> EventEnvelope {
        EventEnvelope::new(
            event_id(),
            7,
            EventType::FileChanged,
            Some(workspace()),
            Timestamp::parse("2026-12-02T11:41:42.123Z").expect("time"),
            EventPayload::File(FileEventPayload {
                workspace: workspace(),
                path: RootRelativePath::parse("src/main.rs").expect("path"),
                kind: FileKind::File,
                digest: None,
                old_path: None,
            }),
        )
        .expect("envelope")
    }

    #[test]
    fn sse_frame_has_id_event_and_single_line_data() {
        let frame = SseEvent::from_envelope(envelope()).render();
        assert!(frame.starts_with("id: evt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6\n"));
        assert!(frame.contains("\nevent: file.changed\n"));
        assert!(frame.contains("\ndata: {\"id\":\"evt_"));
        assert!(frame.ends_with("\n\n"));
        // Exactly one data line (JSON is compact).
        assert_eq!(
            frame
                .lines()
                .filter(|line| line.starts_with("data: "))
                .count(),
            1
        );
    }

    #[test]
    fn replay_query_defaults_to_the_whole_stream() {
        let query: EventsReplayQuery = serde_json::from_str("{}").expect("parse");
        assert!(query.workspace.is_none());
        assert!(query.after.is_none());
        let query: EventStreamQuery = serde_json::from_str("{}").expect("parse");
        assert!(query.types.is_none());
        assert!(EventsReplayResponse::empty().events.is_empty());
    }

    #[test]
    fn queries_reject_unknown_event_types() {
        let json = r#"{"types":["file.exploded"]}"#;
        assert!(serde_json::from_str::<EventStreamQuery>(json).is_err());
        assert!(serde_json::from_str::<EventsReplayQuery>(json).is_err());
    }

    #[test]
    fn replay_round_trips() {
        let replay = EventsReplayResponse {
            events: vec![envelope()],
            next: Some(event_id()),
            has_more: true,
            dropped: 3,
        };
        let json = serde_json::to_string(&replay).expect("json");
        assert_eq!(
            serde_json::from_str::<EventsReplayResponse>(&json).expect("parse"),
            replay
        );
    }
}
