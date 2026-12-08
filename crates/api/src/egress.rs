//! Egress control and ledger (schema revision 51).
//!
//! Offline mode gates **engine-mediated** network verbs (git fetch/pull/push, adapter installs).
//! It records every decision in an append-only ledger. It does not intercept adapter or CLI child
//! process sockets; that limitation is stated on every status read.

use serde::{Deserialize, Serialize};

/// The egress mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EgressMode {
    /// Engine-mediated network verbs are allowed and recorded.
    Online,
    /// Engine-mediated network verbs are refused and recorded.
    Offline,
}

impl EgressMode {
    /// The stable wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Online => "online",
            Self::Offline => "offline",
        }
    }
}

/// One ledger decision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EgressEntryView {
    /// Monotonic sequence within the ledger.
    pub seq: u64,
    /// RFC 3339 timestamp.
    pub at: String,
    /// The operation (`git.fetch`, `agent.install`, `mode.set`, …).
    pub operation: String,
    /// The target, when one was known (a remote name/URL, a package, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// `allowed` | `refused`.
    pub decision: String,
    /// The mode at decision time.
    pub mode: EgressMode,
    /// A sentence explaining a refusal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// `GET /v1/egress` and `PUT /v1/egress`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EgressStatusResponse {
    /// The current mode.
    pub mode: EgressMode,
    /// The newest ledger decisions.
    pub entries: Vec<EgressEntryView>,
    /// What this mode does not cover.
    pub limitations: Vec<String>,
}

/// `PUT /v1/egress`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EgressModeRequest {
    /// `true` selects offline mode.
    pub offline: bool,
}

/// `GET /v1/egress/ledger` query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EgressLedgerQuery {
    /// Page size (1..=1000; default 100).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// `GET /v1/egress/ledger`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EgressLedgerResponse {
    /// Newest decisions.
    pub entries: Vec<EgressEntryView>,
    /// Total retained entries (a lower bound when the file is rotated).
    pub retained: u64,
}
