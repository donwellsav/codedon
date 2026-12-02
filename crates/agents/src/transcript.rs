//! The ACP `session/update` → transcript row mapping.
//!
//! The engine forwards the adapter's `session/update` payload **verbatim** (the vocabulary belongs
//! to the protocol, not to `codedon-model`); the row model is a **closed** set, so an adapter's new
//! update kind degrades to `unknown-count`, never to a fabricated bubble. The UI keeps the same
//! closed set in its own view-model; this module is the tested mapping the engine and the
//! evidence collector use (`step-10 §3.3`).

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The closed row-kind set the agent panel renders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RowKind {
    /// An assistant/user message bubble.
    Message,
    /// A collapsed thought stream.
    Thought,
    /// A tool-call card keyed by `toolCallId`.
    Tool,
    /// The one plan checklist (replaced in place).
    Plan,
    /// A child-session capsule (only when `subagent_update` announced it).
    Child,
    /// A notice row (never a fake assistant message).
    Notice,
    /// A compaction row (historical, never replayed).
    Compact,
    /// A status line (`— idle · end_turn`) or usage/config fact.
    Status,
    /// An error row (never a disappearing toast).
    Error,
    /// One of the count of update kinds this build does not know.
    UnknownCount,
}

impl RowKind {
    /// The wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Message => "message",
            Self::Thought => "thought",
            Self::Tool => "tool",
            Self::Plan => "plan",
            Self::Child => "child",
            Self::Notice => "notice",
            Self::Compact => "compact",
            Self::Status => "status",
            Self::Error => "error",
            Self::UnknownCount => "unknown_count",
        }
    }
}

/// The `sessionUpdate` discriminator of a payload, if it is a `session/update`.
#[must_use]
pub fn discriminator(payload: &Value) -> Option<&str> {
    let update = payload.get("update").unwrap_or(payload);
    update
        .get("sessionUpdate")
        .and_then(Value::as_str)
        .or_else(|| update.get("session_update").and_then(Value::as_str))
}

/// Classify one ACP `session/update` payload into the closed row kind.
#[must_use]
pub fn classify(payload: &Value) -> RowKind {
    match discriminator(payload) {
        Some("agent_message_chunk" | "user_message_chunk") => RowKind::Message,
        Some("agent_thought_chunk") => RowKind::Thought,
        Some("tool_call" | "tool_call_update") => RowKind::Tool,
        Some("plan" | "plan_update" | "plan_removed") => RowKind::Plan,
        Some("subagent_update" | "session_message" | "session_message_chunk") => RowKind::Child,
        Some("notice") => RowKind::Notice,
        Some("compaction_update" | "compaction_summary_chunk") => RowKind::Compact,
        Some(
            "available_commands_update"
            | "current_mode_update"
            | "config_option_update"
            | "session_info_update"
            | "usage_update",
        ) => RowKind::Status,
        Some(_) => RowKind::UnknownCount,
        None => RowKind::UnknownCount,
    }
}

/// True when the payload is a tool-call update (so the row must be keyed by `toolCallId`).
#[must_use]
pub fn tool_call_id(payload: &Value) -> Option<&str> {
    let update = payload.get("update").unwrap_or(payload);
    update
        .get("toolCallId")
        .or_else(|| update.get("tool_call_id"))
        .and_then(Value::as_str)
}

/// The chunk text of a message/thought update, when it is text.
#[must_use]
pub fn chunk_text(payload: &Value) -> Option<&str> {
    let update = payload.get("update").unwrap_or(payload);
    let content = update.get("content")?;
    match content.get("type").and_then(Value::as_str) {
        Some("text") => content.get("text").and_then(Value::as_str),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{RowKind, chunk_text, classify, discriminator, tool_call_id};

    #[test]
    fn every_stable_update_kind_maps_to_the_documented_row() {
        let cases = [
            ("agent_message_chunk", RowKind::Message),
            ("user_message_chunk", RowKind::Message),
            ("agent_thought_chunk", RowKind::Thought),
            ("tool_call", RowKind::Tool),
            ("tool_call_update", RowKind::Tool),
            ("plan", RowKind::Plan),
            ("plan_update", RowKind::Plan),
            ("plan_removed", RowKind::Plan),
            ("subagent_update", RowKind::Child),
            ("session_message", RowKind::Child),
            ("session_message_chunk", RowKind::Child),
            ("notice", RowKind::Notice),
            ("compaction_update", RowKind::Compact),
            ("compaction_summary_chunk", RowKind::Compact),
            ("available_commands_update", RowKind::Status),
            ("current_mode_update", RowKind::Status),
            ("config_option_update", RowKind::Status),
            ("session_info_update", RowKind::Status),
            ("usage_update", RowKind::Status),
        ];
        for (update, expected) in cases {
            let payload = json!({"sessionId": "s", "update": {"sessionUpdate": update}});
            assert_eq!(classify(&payload), expected, "update {update}");
        }
    }

    #[test]
    fn an_unknown_update_kind_is_counted_never_fabricated() {
        let payload = json!({"update": {"sessionUpdate": "future_thing"}});
        assert_eq!(classify(&payload), RowKind::UnknownCount);
        assert_eq!(classify(&json!({})), RowKind::UnknownCount);
        assert!(discriminator(&payload).is_some());
    }

    #[test]
    fn tool_calls_are_keyed_by_tool_call_id() {
        let payload = json!({"update": {"sessionUpdate": "tool_call", "toolCallId": "tc-1"}});
        assert_eq!(tool_call_id(&payload), Some("tc-1"));
        assert_eq!(
            tool_call_id(&json!({"update": {"sessionUpdate": "tool_call"}})),
            None
        );
    }

    #[test]
    fn a_text_chunk_carries_its_text() {
        let payload = json!({
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": "hello"}
            }
        });
        assert_eq!(chunk_text(&payload), Some("hello"));
        let image = json!({
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": {"type": "image", "data": "…"}
            }
        });
        assert_eq!(chunk_text(&image), None);
    }
}
