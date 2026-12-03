//! The offline Help handlers (schema revision 25): `GET /v1/help` and `GET /v1/help/{topic}`.
//!
//! The catalog lives in [`crate::help`] (static assets embedded at compile time); this module only
//! projects it onto the wire and maps the two refusals the routes can produce:
//!
//! - a query longer than [`crate::help::MAX_QUERY_CHARS`] is `invalid_query` (never truncated);
//! - an unknown topic is `help_topic_not_found` with `details.topics` carrying the stable ids.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use codedon_api::{
    ErrorCode, HelpIndexQuery, HelpIndexResponse, HelpTopicResponse, HelpTopicSummaryView,
};

use crate::help;
use crate::http::AppState;
use crate::http::error;
use crate::http::extract::ApiQuery;

/// `GET /v1/help`.
pub const HELP_PATH: &str = "/v1/help";
/// `GET /v1/help/{topic}`.
pub const HELP_TOPIC_PATH: &str = "/v1/help/{topic}";

fn summary(topic: &help::HelpTopic) -> HelpTopicSummaryView {
    HelpTopicSummaryView {
        id: topic.id.to_string(),
        title: topic.title.to_string(),
        summary: topic.summary.to_string(),
        tags: topic.tags.iter().map(|tag| (*tag).to_string()).collect(),
        body_bytes: u64::try_from(topic.body.len()).unwrap_or(u64::MAX),
    }
}

/// `GET /v1/help?q=…` — the catalog (filtered) in reading order.
pub async fn index(
    State(_state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<HelpIndexQuery>,
) -> Response {
    let raw = help::needle(query.q.as_deref());
    if let Some(needle) = raw
        && needle.chars().count() > help::MAX_QUERY_CHARS
    {
        return error::error_response_with(
            ErrorCode::InvalidQuery,
            format!(
                "the help query is longer than {} characters",
                help::MAX_QUERY_CHARS
            ),
            Some(("limit", serde_json::json!(help::MAX_QUERY_CHARS))),
        );
    }
    let topics: Vec<HelpTopicSummaryView> = help::matching(raw).into_iter().map(summary).collect();
    let body = HelpIndexResponse {
        ok: true,
        query: raw.map(str::to_string),
        count: u32::try_from(topics.len()).unwrap_or(u32::MAX),
        topics,
    };
    error::json_response(StatusCode::OK, &body)
}

/// `GET /v1/help/{topic}` — one topic with its Markdown body.
pub async fn topic(State(_state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    let Some(found) = help::find(&id) else {
        return error::error_response_with(
            ErrorCode::HelpTopicNotFound,
            format!("no help topic named `{id}`"),
            Some(("topics", serde_json::json!(help::ids()))),
        );
    };
    let body = HelpTopicResponse {
        ok: true,
        topic: summary(found),
        body: found.body.to_string(),
        source: found.source.to_string(),
    };
    error::json_response(StatusCode::OK, &body)
}
