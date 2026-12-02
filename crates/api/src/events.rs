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
//! Resume semantics: `Last-Event-ID` carries the envelope's `id` **as an [`EventId`]** (the
//! committed contract; the step-3 research text that said "monotonic u64" is superseded by the
//! step-2 types and by step-5's implementation). The ring is indexed by `seq` for ordering, while
//! the cursor is the id, so a cursor from a previous engine run is `engine_restarted` instead of
//! being misread as a sequence number. If the requested id fell out of the ring, the replay reports
//! a typed **gap** ([`SseGap`]) rather than silently skipping events — a client that cannot tolerate
//! a gap must resynchronize by reloading state.
//!
//! The gap vocabulary and frame live in `codedon-model` (the `EventEnvelope`'s home), because
//! `codedon-core` owns the ring and may not depend on this crate; this module re-exports them so the
//! wire contract has one name for the type (schema revision 3, research §11.6 / E36).

use serde::de::{Deserializer, Error as DeError, Visitor};
use serde::{Deserialize, Serialize};

use codedon_model::{EventEnvelope, EventId, EventType, WorkspaceId};
pub use codedon_model::{GapReason, SseGap};

/// The SSE content type.
pub const SSE_CONTENT_TYPE: &str = "text/event-stream";
/// The header a reconnecting `EventSource` sends automatically.
pub const LAST_EVENT_ID_HEADER: &str = "Last-Event-ID";
/// The query parameter carrying a starting event id (for clients that cannot set the header).
pub const AFTER_QUERY_PARAM: &str = "after";
/// The `event:` field value for a gap frame.
pub const SSE_GAP_EVENT_NAME: &str = "gap";

/// Parse the comma-separated `types=` query form used by both event routes.
///
/// `serde_urlencoded` (which axum's `Query` uses) cannot build a `Vec` from either a single value
/// or repeated keys, so the wire form is a comma-separated list (research §11.5):
/// `types=file.changed,file.renamed`. An empty string is "no filter" (`None`), and an unknown type
/// is a hard error (the vocabulary is closed).
pub fn parse_event_types(text: &str) -> Result<Option<Vec<EventType>>, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let mut types = Vec::new();
    for part in trimmed.split(',') {
        let part = part.trim();
        if part.is_empty() {
            return Err("an empty event type in the list".to_string());
        }
        let event_type = EventType::parse(part).map_err(|error| error.to_string())?;
        if !types.contains(&event_type) {
            types.push(event_type);
        }
    }
    Ok(Some(types))
}

/// Deserialize an optional event-type list from either a JSON array or a comma-separated string.
fn deserialize_event_types<'de, D>(deserializer: D) -> Result<Option<Vec<EventType>>, D::Error>
where
    D: Deserializer<'de>,
{
    struct EventTypesVisitor;

    impl<'de> Visitor<'de> for EventTypesVisitor {
        type Value = Option<Vec<EventType>>;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("an array of event types or a comma-separated list of them")
        }

        fn visit_none<E: DeError>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E: DeError>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_some<D: Deserializer<'de>>(
            self,
            deserializer: D,
        ) -> Result<Self::Value, D::Error> {
            deserializer.deserialize_any(EventTypesVisitor)
        }

        fn visit_str<E: DeError>(self, value: &str) -> Result<Self::Value, E> {
            parse_event_types(value).map_err(E::custom)
        }

        fn visit_string<E: DeError>(self, value: String) -> Result<Self::Value, E> {
            self.visit_str(&value)
        }

        fn visit_seq<A: serde::de::SeqAccess<'de>>(
            self,
            mut sequence: A,
        ) -> Result<Self::Value, A::Error> {
            let mut types = Vec::new();
            while let Some(event_type) = sequence.next_element::<EventType>()? {
                if !types.contains(&event_type) {
                    types.push(event_type);
                }
            }
            Ok(Some(types))
        }
    }

    deserializer.deserialize_option(EventTypesVisitor)
}

/// `GET /v1/events` query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventStreamQuery {
    /// Only stream events for this workspace (absent = the whole engine).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<WorkspaceId>,
    /// Only stream these event types (absent = all). On the wire this is either a JSON array (the
    /// generated bindings) or the query form `types=file.changed,file.renamed`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_event_types"
    )]
    pub types: Option<Vec<EventType>>,
}

/// `GET /v1/events/replay` query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventsReplayQuery {
    /// Only replay events for this workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<WorkspaceId>,
    /// Only replay these event types (comma-separated on the query wire).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_event_types"
    )]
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
    /// The typed gap classification when the cursor could not be resumed exactly (schema revision
    /// 3). `None` means the replay is contiguous from the cursor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap: Option<SseGap>,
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
            gap: None,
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

/// Render a gap frame (`id:`, `event: gap`, `data: <SseGap JSON>`, blank line).
#[must_use]
pub fn render_gap(gap: &SseGap) -> String {
    let json = serde_json::to_string(gap).expect("an SseGap is always serialisable to JSON");
    format!(
        "id: {}\nevent: {SSE_GAP_EVENT_NAME}\ndata: {json}\n\n",
        gap.id
    )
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
            gap: None,
        };
        let json = serde_json::to_string(&replay).expect("json");
        assert!(!json.contains("\"gap\""));
        assert_eq!(
            serde_json::from_str::<EventsReplayResponse>(&json).expect("parse"),
            replay
        );
        // A classified gap is typed on the wire (schema revision 3).
        let with_gap = EventsReplayResponse {
            gap: Some(super::SseGap::new(
                event_id(),
                super::GapReason::ReplayWindowExceeded,
            )),
            ..replay
        };
        let json = serde_json::to_string(&with_gap).expect("json");
        assert!(json.contains("\"reason\":\"replay_window_exceeded\""));
        assert_eq!(
            serde_json::from_str::<EventsReplayResponse>(&json).expect("parse"),
            with_gap
        );
    }

    #[test]
    fn the_types_filter_accepts_the_comma_separated_query_form_and_the_json_array() {
        let query: EventStreamQuery =
            serde_json::from_str(r#"{"types":["file.changed","file.renamed"]}"#).expect("json");
        assert_eq!(
            query.types,
            Some(vec![
                codedon_model::EventType::FileChanged,
                codedon_model::EventType::FileRenamed,
            ])
        );
        let query: EventStreamQuery =
            serde_json::from_str(r#"{"types":"file.changed,file.renamed"}"#)
                .expect("comma-separated");
        assert_eq!(
            query.types,
            Some(vec![
                codedon_model::EventType::FileChanged,
                codedon_model::EventType::FileRenamed,
            ])
        );
        assert_eq!(super::parse_event_types(""), Ok(None));
        assert_eq!(
            super::parse_event_types("file.changed,file.changed").expect("dedupe"),
            Some(vec![codedon_model::EventType::FileChanged])
        );
        assert!(super::parse_event_types("file.exploded").is_err());
        assert!(super::parse_event_types("file.changed,").is_err());
        assert!(
            serde_json::from_str::<EventStreamQuery>(r#"{"types":["file.exploded"]}"#).is_err()
        );
    }

    #[test]
    fn a_gap_frame_renders_as_an_sse_event_named_gap() {
        let gap = super::SseGap::new(event_id(), super::GapReason::Dropped).with_dropped(4);
        let rendered = super::render_gap(&gap);
        assert!(rendered.starts_with("id: evt_"));
        assert!(rendered.contains("\nevent: gap\n"));
        assert!(rendered.contains("\"reason\":\"dropped\""));
        assert!(rendered.ends_with("\n\n"));
    }
}
