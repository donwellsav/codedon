//! Event wire views: the SSE frames the shell parses, re-declared for the webview.
//!
//! The engine's event values are `codedon-model` types with hand-written `Serialize` impls
//! (`EventEnvelope`, `SseGap`, `EventType`, `GapReason`, `EventId`, `Timestamp`), which `ts-rs`
//! cannot see: it only understands derive-generated serde. The shell therefore parses the SSE
//! `data:` payload into the two views below — exact field names, `Deserialize` for the wire,
//! `Serialize` for the `Channel` to the webview, and `ts-rs`-generated for TypeScript.
//!
//! Drift protection: `tests/event_view.rs` parses the **contract goldens** in
//! `contract/v1/golden/` (the same files the engine's contract test byte-compares), so a wire change
//! without a matching view fails here. The payload is `unknown` in TypeScript *on purpose*: the
//! step-6 UI reacts to event identity and type (it refreshes state), and step 8 adds typed payloads
//! with the features that consume them.
//!
//! Gaps are first-class ([`SseGapView`]): the UI renders "events were missed; refreshing…" instead
//! of pretending continuity (research §10.5, architecture §2.3).

use serde::{Deserialize, Serialize};

/// One event envelope as it appears in an SSE `data:` line or a replay array.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export)]
pub struct EngineEventView {
    /// The globally unique event id (the SSE `id:` field).
    pub id: String,
    /// The monotonic sequence number inside this engine run.
    #[ts(type = "number")]
    pub seq: u64,
    /// The event type (`file.changed`, `workspace.opened`, `job.updated`, …).
    #[serde(rename = "type")]
    pub event_type: String,
    /// The workspace the event is about, when it is workspace-scoped.
    #[serde(default)]
    pub workspace: Option<String>,
    /// RFC 3339 UTC timestamp with milliseconds.
    pub ts: String,
    /// The typed payload. `unknown` in TypeScript at step 6 (see the module docs).
    #[ts(type = "unknown")]
    pub payload: serde_json::Value,
}

/// A replayable gap frame: the client missed events and must resynchronize.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export)]
pub struct SseGapView {
    /// The gap's own event id (SSE `id:` field, replayable like any other entry).
    pub id: String,
    /// Why the stream has a gap: a closed six-value vocabulary
    /// (`engine_restarted`, `replay_window_exceeded`, `dropped`, `watcher_rescan`,
    /// `watcher_overflow`, `rescan_required`).
    pub reason: String,
    /// The oldest id still retained (`replay_window_exceeded`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub oldest_id: Option<String>,
    /// The newest id this engine had published when the gap was minted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub newest_id: Option<String>,
    /// How many events were missed, when that number is known (`dropped`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    #[ts(type = "number")]
    pub dropped: Option<u64>,
    /// Human-readable detail (watcher info, workspace affected, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub detail: Option<String>,
}

impl SseGapView {
    /// The UI's resync rule, in one place: a gap always means "refresh the affected state".
    #[must_use]
    pub fn requires_resync(&self) -> bool {
        true
    }
}

/// One frame of the engine's SSE fan-out, as the webview receives it over a Tauri `Channel`.
///
/// The SSE stream has exactly two frame kinds (`codedon-model`: `EventEnvelope` or a replayable
/// `SseGap`); a loose `end` is not needed because the channel itself is closed when the shell's
/// subscription ends (the explicit end-of-stream signal the research's E42 requires — the UI must
/// never infer completion from a resolved `invoke`).
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[ts(export)]
pub enum EngineEventFrame {
    /// A real event.
    Event {
        /// The envelope.
        event: EngineEventView,
    },
    /// A gap: the client missed frames and must resynchronize.
    Gap {
        /// The typed gap.
        gap: SseGapView,
    },
}

#[cfg(test)]
mod tests {
    use super::{EngineEventView, SseGapView};

    #[test]
    fn an_event_envelope_view_parses_the_contract_shape() {
        let json = r#"{
            "id": "evt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
            "seq": 12,
            "type": "workspace.opened",
            "workspace": "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
            "ts": "2026-12-02T11:41:42.000Z",
            "payload": {"opened_at": "2026-12-02T11:41:42.000Z"}
        }"#;
        let view: EngineEventView = serde_json::from_str(json).expect("event");
        assert_eq!(view.event_type, "workspace.opened");
        assert_eq!(view.seq, 12);
        assert_eq!(
            view.workspace.as_deref(),
            Some("ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6")
        );
    }

    #[test]
    fn a_global_event_has_no_workspace() {
        let json = r#"{"id":"evt_1","seq":1,"type":"engine.ready","ts":"2026-12-02T11:41:42.000Z","payload":{}}"#;
        let view: EngineEventView = serde_json::from_str(json).expect("event");
        assert_eq!(view.workspace, None);
    }

    #[test]
    fn a_gap_parses_and_always_requires_resync() {
        let json = r#"{
            "id": "evt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f7",
            "reason": "dropped",
            "dropped": 17,
            "detail": "the live subscriber fell behind"
        }"#;
        let gap: SseGapView = serde_json::from_str(json).expect("gap");
        assert_eq!(gap.reason, "dropped");
        assert_eq!(gap.dropped, Some(17));
        assert!(gap.requires_resync());
    }

    #[test]
    fn every_gap_reason_in_the_contract_vocabulary_is_a_string_the_ui_handles() {
        // The six-value vocabulary is closed in `codedon-model::GapReason`; the view keeps it a
        // string so an engine minor version adding a seventh value degrades to "resync" rather than
        // failing to deserialize and silently dropping the frame.
        for reason in [
            "engine_restarted",
            "replay_window_exceeded",
            "dropped",
            "watcher_rescan",
            "watcher_overflow",
            "rescan_required",
        ] {
            let json = format!(r#"{{"id":"evt_1","reason":"{reason}"}}"#);
            let gap: SseGapView = serde_json::from_str(&json).expect("gap");
            assert_eq!(gap.reason, reason);
        }
    }
}
