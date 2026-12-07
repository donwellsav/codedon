//! Durable attention (schema revision 37): one engine-owned list of things that need a human.
//!
//! The engine derives this from persisted jobs/checks plus live agent permission requests; the only
//! client-owned state is Do Not Disturb. Dismissals are engine-persisted, so an acknowledged failure
//! does not come back after a restart. An agent approval is never dismissible here.

use serde::{Deserialize, Serialize};

/// One durable attention row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttentionItemView {
    /// Stable id (`job:<id>`, `check:<id>`, `agent:<request>`).
    pub id: String,
    /// `job`, `check`, `agent` or `terminal`.
    pub source: String,
    /// `needs-you`, `failure` or `warning`.
    pub severity: String,
    /// One-line title.
    pub title: String,
    /// One-line detail.
    pub detail: String,
    /// RFC 3339 when the source was observed, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// The command that opens the owning surface.
    pub command: String,
    /// The action label the dialog shows.
    pub action: String,
}

/// `GET /v1/attention` — the durable list, unresolved and not dismissed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttentionResponse {
    /// The rows, needing-you first.
    pub items: Vec<AttentionItemView>,
}

/// `POST /v1/attention/dismiss`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttentionDismissRequest {
    /// The row id. An `agent:` id is refused (an approval is not dismissible).
    pub id: String,
}

/// The dismissal result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttentionDismissResponse {
    /// The row id.
    pub id: String,
    /// True when the id was recorded as dismissed.
    pub dismissed: bool,
}
