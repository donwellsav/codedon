//! `GET /v1/help` and `GET /v1/help/{topic}` (schema revision 25) — the offline Help catalog.
//!
//! The old engine served `docs/help/*.md` from the checkout (`GET /api/help`). The rebuild embeds
//! the same kind of content as **static assets compiled into the engine** (`docs/help/<id>.md`,
//! `include_str!` in `codedond::help`), so the packaged app has offline help with no filesystem
//! dependency and no network. The topic ids are a stable contract: the UI links to
//! `/v1/help/<id>` and the catalog's order is the documented reading order.
//!
//! Search is deliberately small and offline, like the old route: whitespace-separated terms,
//! every term must appear in the title, summary, tags or body, case-insensitive. No index, no
//! ranking, no fuzzy match — a client that wants ranking ranks the returned rows.

use serde::{Deserialize, Serialize};

/// `GET /v1/help` query: an optional plain-text filter.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HelpIndexQuery {
    /// Whitespace-separated search terms. Absent/empty returns every topic in reading order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub q: Option<String>,
}

impl HelpIndexQuery {
    /// The trimmed query, treating empty as absent.
    #[must_use]
    pub fn needle(&self) -> Option<&str> {
        self.q
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }
}

/// One catalog row: the stable id, the display title, the one-sentence summary, the tags and the
/// body size. The body itself is **not** part of the row; a client reads the topic route.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HelpTopicSummaryView {
    /// The stable topic id (the `<id>` in `/v1/help/<id>`).
    pub id: String,
    /// The display title (the document's H1).
    pub title: String,
    /// One sentence: what the topic covers.
    pub summary: String,
    /// Stable lowercase tags for filtering/grouping.
    pub tags: Vec<String>,
    /// The Markdown body length in bytes.
    pub body_bytes: u64,
}

/// `GET /v1/help` — every topic (filtered), in reading order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HelpIndexResponse {
    /// Always `true`.
    pub ok: bool,
    /// The filter that produced this page, when one was supplied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    /// How many topics this page returned.
    pub count: u32,
    /// The topics, in reading order.
    pub topics: Vec<HelpTopicSummaryView>,
}

/// `GET /v1/help/{topic}` — one topic with its Markdown body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HelpTopicResponse {
    /// Always `true`.
    pub ok: bool,
    /// The topic row (same shape as the index row, so the UI has one type).
    pub topic: HelpTopicSummaryView,
    /// The Markdown body.
    pub body: String,
    /// The static asset the body came from (`docs/help/<id>.md`), for support and audit.
    pub source: String,
}

#[cfg(test)]
mod tests {
    use super::{HelpIndexQuery, HelpIndexResponse, HelpTopicResponse, HelpTopicSummaryView};

    fn summary() -> HelpTopicSummaryView {
        HelpTopicSummaryView {
            id: "keyboard".to_string(),
            title: "Keyboard".to_string(),
            summary: "The command, keybinding and palette model.".to_string(),
            tags: vec!["keys".to_string(), "palette".to_string()],
            body_bytes: 4_096,
        }
    }

    #[test]
    fn the_query_treats_whitespace_as_absent() {
        assert_eq!(
            HelpIndexQuery {
                q: Some("   ".to_string())
            }
            .needle(),
            None
        );
        assert_eq!(
            HelpIndexQuery {
                q: Some(" agent ".to_string())
            }
            .needle(),
            Some("agent")
        );
    }

    #[test]
    fn the_index_round_trips_and_omits_an_absent_query() {
        let index = HelpIndexResponse {
            ok: true,
            query: None,
            count: 1,
            topics: vec![summary()],
        };
        let json = serde_json::to_string(&index).expect("json");
        assert!(!json.contains("\"query\""));
        let parsed: HelpIndexResponse = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, index);
    }

    #[test]
    fn the_topic_round_trips_and_carries_its_source() {
        let topic = HelpTopicResponse {
            ok: true,
            topic: summary(),
            body: "# Keyboard\n\nThe command model.\n".to_string(),
            source: "docs/help/keyboard.md".to_string(),
        };
        let json = serde_json::to_string(&topic).expect("json");
        assert!(json.contains("\"source\":\"docs/help/keyboard.md\""));
        let parsed: HelpTopicResponse = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, topic);
    }
}
