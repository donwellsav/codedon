//! `/v1/events` handlers: the SSE stream and the JSON replay.
//!
//! # The contract this implements (research §9)
//!
//! - The SSE `id:` and the `Last-Event-ID`/`?after` cursor are the envelope's **`EventId`**
//!   (`evt_<uuidv7>`), not a per-run integer; `seq` stays inside the JSON for ordering and dedupe.
//! - The stream subscribes to the live broadcast **before** snapshotting the ring, then replays the
//!   retained window after the cursor and continues live, dropping live frames whose `seq` is at or
//!   below the snapshot (so the double-buffer race cannot duplicate or lose an event).
//! - A cursor the engine cannot resume is classified and delivered as a **typed `event: gap`**
//!   frame: `engine_restarted` (a previous run's id), `replay_window_exceeded` (evicted), or
//!   `dropped` with the exact count from a lagged broadcast receiver. A cursor this run could never
//!   have issued is a 400 `event_cursor_invalid`, never a gap.
//! - At most 8 concurrent subscribers; the 9th gets 503 `unavailable`.
//! - Keep-alive every 15 s; frames carry `retry: 3000`.
//!
//! The stream route is mounted **outside** the request-timeout layer (see [`crate::http`]): a 30 s
//! deadline would otherwise kill a healthy stream.

use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::response::Response;
use axum::response::sse::{Event, KeepAlive, Sse};
use codedon_api::{
    ErrorCode, EventStreamQuery, EventsReplayQuery, EventsReplayResponse, LAST_EVENT_ID_HEADER,
    parse_event_types, render_gap,
};
use codedon_core::CoreError;
use codedon_core::event::{EventFilter, Frame, RingEntry};
use codedon_model::{EventId, GapReason, SseGap};
use serde::Deserialize;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

use crate::http::AppState;
use crate::http::error;
use crate::http::extract::ApiQuery;

/// `GET /v1/events` — the SSE stream.
pub const EVENTS_PATH: &str = "/v1/events";
/// `GET /v1/events/replay` — the JSON replay.
pub const EVENTS_REPLAY_PATH: &str = "/v1/events/replay";

/// The default replay page size and the server-side hard cap (research §9.3).
pub const REPLAY_DEFAULT_LIMIT: usize = 500;
/// The replay hard cap.
pub const REPLAY_MAX_LIMIT: usize = 4_096;
/// The SSE keep-alive interval.
pub const KEEP_ALIVE: Duration = Duration::from_secs(15);
/// The per-frame `retry:` hint (step-3 contract: 3000 ms).
pub const RETRY: Duration = Duration::from_secs(3);
/// The per-connection frame buffer between the pump task and axum's body stream.
const FRAME_BUFFER: usize = 64;

/// The raw query, before validation, so a malformed value is the project's `invalid_query` /
/// `event_type_unknown` envelope instead of axum's plain-text rejection.
#[derive(Debug, Default, Deserialize)]
pub struct RawEventQuery {
    /// A workspace id filter.
    pub workspace: Option<String>,
    /// Comma-separated event types.
    pub types: Option<String>,
    /// Resume strictly after this event id.
    pub after: Option<String>,
    /// Maximum replayed events (JSON replay only).
    pub limit: Option<u32>,
}

fn parse_query(raw: &RawEventQuery) -> Result<(EventFilter, Option<EventId>), Response> {
    let workspace = match raw.workspace.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(text) => Some(codedon_model::WorkspaceId::parse(text).map_err(|error| {
            error::error_response_with(
                ErrorCode::InvalidQuery,
                format!("`workspace` is not a workspace id: {error}"),
                Some(("workspace", serde_json::json!(text))),
            )
        })?),
    };
    let types = match raw.types.as_deref() {
        None => None,
        Some(text) => parse_event_types(text).map_err(|message| {
            error::error_response_with(
                ErrorCode::EventTypeUnknown,
                message,
                Some(("types", serde_json::json!(text))),
            )
        })?,
    };
    let cursor = match raw.after.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(text) => Some(EventId::parse(text).map_err(|_| {
            error::error_response_with(
                ErrorCode::EventCursorInvalid,
                "the `after` cursor is not an event id",
                Some(("after", serde_json::json!(text))),
            )
        })?),
    };
    Ok((EventFilter { workspace, types }, cursor))
}

fn header_cursor(headers: &HeaderMap) -> Result<Option<EventId>, Response> {
    let Some(raw) = headers.get(LAST_EVENT_ID_HEADER) else {
        return Ok(None);
    };
    let text = raw.to_str().unwrap_or_default().trim();
    if text.is_empty() {
        return Ok(None);
    }
    EventId::parse(text).map(Some).map_err(|_| {
        error::error_response_with(
            ErrorCode::EventCursorInvalid,
            format!("the {LAST_EVENT_ID_HEADER} header is not an event id"),
            Some(("cursor", serde_json::json!(text))),
        )
    })
}

/// Render one retained frame as an axum SSE `Event`.
fn render_entry(entry: &RingEntry) -> Event {
    let event = Event::default().id(entry.id().as_str()).retry(RETRY);
    match &entry.frame {
        Frame::Event(envelope) => event
            .event(envelope.event_type().as_str())
            .data(entry.data.clone()),
        Frame::Gap(_) => event.event("gap").data(entry.data.clone()),
    }
}

fn render_gap_frame(gap: &SseGap) -> Event {
    // `render_gap` is the contract's renderer; re-parse its JSON span for axum's builder so field
    // order/escaping stays identical to the API crate's own renderer.
    let json = serde_json::to_string(gap).unwrap_or_else(|_| "{}".to_string());
    Event::default()
        .id(gap.id.as_str())
        .retry(RETRY)
        .event("gap")
        .data(json)
}

/// `GET /v1/events` — replay what the cursor missed, then stream live until shutdown.
pub async fn stream(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiQuery(raw): ApiQuery<RawEventQuery>,
) -> Response {
    let (filter, query_cursor) = match parse_query(&raw) {
        Ok(parsed) => parsed,
        Err(response) => return response,
    };
    let cursor = match header_cursor(&headers) {
        Ok(header_cursor) => header_cursor.or(query_cursor),
        Err(response) => return response,
    };

    // Subscribe FIRST: no event can slip between the snapshot and the live stream (research §9.4).
    let mut subscription = match state.core.bus().subscribe() {
        Ok(subscription) => subscription,
        Err(core_error) => return error::core_error(core_error),
    };
    let outcome = match state
        .core
        .replay(cursor.as_ref(), &filter, REPLAY_MAX_LIMIT)
    {
        Ok(outcome) => outcome,
        Err(core_error) => return error::core_error(core_error),
    };
    let snapshot_seq = outcome.snapshot_seq;
    let replay_entries = outcome.entries.clone();
    let replay_gap = outcome.gap.clone();

    let (sender, receiver) = mpsc::channel::<Result<Event, Infallible>>(FRAME_BUFFER);
    let cancel = state.cancel.clone();
    tokio::spawn(async move {
        for entry in &replay_entries {
            if sender.send(Ok(render_entry(entry))).await.is_err() {
                return;
            }
        }
        if let Some(gap) = &replay_gap
            && sender.send(Ok(render_gap_frame(gap))).await.is_err()
        {
            return;
        }
        loop {
            tokio::select! {
                () = cancel.cancelled() => break,
                // The client disconnected: hyper drops the response body, which drops the receiver.
                // Waiting on `closed()` releases the subscriber slot immediately instead of at the
                // next frame (the cap must be a real cap, not "until the next event").
                _ = sender.closed() => break,
                received = subscription.recv() => match received {
                    Ok(entry) => {
                        if entry.seq <= snapshot_seq || !filter.matches(&entry) {
                            continue;
                        }
                        if sender.send(Ok(render_entry(&entry))).await.is_err() {
                            break;
                        }
                    }
                    Err(RecvError::Lagged(dropped)) => {
                        // The exact number of missed broadcasts is the `dropped` gap (research §9.4).
                        let gap = SseGap::new(EventId::mint(), GapReason::Dropped)
                            .with_dropped(dropped)
                            .with_detail("the live subscriber fell behind the broadcast channel");
                        if sender.send(Ok(render_gap_frame(&gap))).await.is_err() {
                            break;
                        }
                    }
                    Err(RecvError::Closed) => break,
                }
            }
        }
    });

    Sse::new(ReceiverStream::new(receiver))
        .keep_alive(KeepAlive::new().interval(KEEP_ALIVE).text("ka"))
        .into_response()
}

/// `GET /v1/events/replay` — the JSON recovery path (and the gate's assertable replay).
pub async fn replay(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiQuery(raw): ApiQuery<RawEventQuery>,
) -> Response {
    let (filter, query_cursor) = match parse_query(&raw) {
        Ok(parsed) => parsed,
        Err(response) => return response,
    };
    let cursor = match header_cursor(&headers) {
        Ok(header_cursor) => header_cursor.or(query_cursor),
        Err(response) => return response,
    };
    let limit = raw
        .limit
        .map_or(REPLAY_DEFAULT_LIMIT, |value| {
            usize::try_from(value).unwrap_or(usize::MAX)
        })
        .clamp(1, REPLAY_MAX_LIMIT);
    let outcome = match state.core.replay(cursor.as_ref(), &filter, limit) {
        Ok(outcome) => outcome,
        Err(core_error) => return error::core_error(core_error),
    };
    let mut events = Vec::new();
    for entry in &outcome.entries {
        if let Frame::Event(envelope) = &entry.frame {
            events.push(envelope.clone());
        }
    }
    let response = EventsReplayResponse {
        events,
        next: outcome.next.clone(),
        has_more: outcome.has_more,
        dropped: outcome.dropped,
        gap: outcome.gap.clone(),
    };
    error::json_response(StatusCode::OK, &response)
}

/// The query shape is documented on the wire for both routes.
impl From<RawEventQuery> for EventStreamQuery {
    fn from(raw: RawEventQuery) -> Self {
        Self {
            workspace: raw
                .workspace
                .as_deref()
                .and_then(|text| codedon_model::WorkspaceId::parse(text).ok()),
            types: raw
                .types
                .as_deref()
                .and_then(|text| parse_event_types(text).ok().flatten()),
        }
    }
}

/// The query shape is documented on the wire for the replay route.
impl From<RawEventQuery> for EventsReplayQuery {
    fn from(raw: RawEventQuery) -> Self {
        Self {
            workspace: raw
                .workspace
                .as_deref()
                .and_then(|text| codedon_model::WorkspaceId::parse(text).ok()),
            types: raw
                .types
                .as_deref()
                .and_then(|text| parse_event_types(text).ok().flatten()),
            after: raw
                .after
                .as_deref()
                .and_then(|text| EventId::parse(text).ok()),
            limit: raw.limit,
        }
    }
}

/// Render a gap as the contract's SSE frame (used by tests and by the shell-side renderer).
#[must_use]
pub fn gap_frame(gap: &SseGap) -> String {
    render_gap(gap)
}

/// A mapping helper: `CoreError` for an invalid replay cursor is already the right wire code.
#[must_use]
pub fn cursor_error(cursor: &str) -> CoreError {
    CoreError::EventCursorInvalid {
        cursor: cursor.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        EVENTS_PATH, EVENTS_REPLAY_PATH, REPLAY_DEFAULT_LIMIT, REPLAY_MAX_LIMIT, RawEventQuery,
        parse_query,
    };
    use codedon_api::ROUTES;

    #[test]
    fn the_event_routes_are_in_the_contract_table() {
        for path in [EVENTS_PATH, EVENTS_REPLAY_PATH] {
            assert!(
                ROUTES
                    .iter()
                    .any(|route| route.path == path && route.method.as_str() == "GET"),
                "{path} is missing from the contract route table"
            );
        }
    }

    #[test]
    fn replay_limits_are_the_researched_numbers() {
        assert_eq!(REPLAY_DEFAULT_LIMIT, 500);
        assert_eq!(REPLAY_MAX_LIMIT, 4_096);
    }

    #[test]
    fn a_malformed_query_is_a_typed_refusal() {
        // `parse_query` returns a ready response on error; its status is the contract projection.
        let raw = RawEventQuery {
            types: Some("file.exploded".to_string()),
            ..RawEventQuery::default()
        };
        let error = parse_query(&raw).expect_err("unknown type");
        assert_eq!(
            error.status(),
            axum::http::StatusCode::BAD_REQUEST,
            "event_type_unknown is 400"
        );
        let raw = RawEventQuery {
            after: Some("not-an-id".to_string()),
            ..RawEventQuery::default()
        };
        let error = parse_query(&raw).expect_err("bad cursor");
        assert_eq!(error.status(), axum::http::StatusCode::BAD_REQUEST);
        let raw = RawEventQuery {
            workspace: Some("nope".to_string()),
            ..RawEventQuery::default()
        };
        assert!(parse_query(&raw).is_err());
    }

    #[test]
    fn a_valid_query_parses_into_the_filter_and_cursor() {
        let raw = RawEventQuery {
            workspace: Some("ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string()),
            types: Some("file.changed,file.renamed".to_string()),
            after: Some("evt_0192f3c4a5b67c8d9e0fa1b2c3d4e5fa".to_string()),
            limit: Some(10),
        };
        let (filter, cursor) = parse_query(&raw).expect("valid");
        assert!(filter.workspace.is_some());
        assert_eq!(filter.types.as_ref().map(Vec::len), Some(2));
        assert!(cursor.is_some());
    }
}
