//! Receipt routes (schema revision 6, scaffold step 10).
//!
//! The receipt/1 document itself is owned by `codedon-receipt` (and versioned there); the wire
//! wraps it as **opaque JSON** (`receipt`, `derived`, `statement`, `dsse`) so the contract crate
//! never redefines the evidence model and the two cannot drift. The summary rows are typed because
//! the list view sorts and filters on them.

use serde::{Deserialize, Serialize};

use codedon_model::{ReceiptId, ReceiptVerdict};

/// One receipt list row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptSummary {
    /// The receipt id (`rcpt_…`).
    pub id: ReceiptId,
    /// The derived verdict (as sealed).
    pub verdict: ReceiptVerdict,
    /// The task intent, one line.
    pub intent: String,
    /// The claim outcome, one line.
    pub claim: String,
    /// When the receipt was created.
    pub created_at: String,
    /// When it was sealed (first verify), when it has been.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sealed_at: Option<String>,
    /// The signing profile (`unsigned` | `minisign`).
    pub signing: String,
}

/// `GET /v1/receipts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptListResponse {
    /// The receipts, newest first.
    pub receipts: Vec<ReceiptSummary>,
}

/// `POST /v1/receipts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptCreateRequest {
    /// The workspace the receipt is about.
    pub workspace: String,
    /// The agent session to take the T4 turn evidence from, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// The turn id inside that session, when a specific turn is meant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<String>,
    /// The claim. The engine fills the subject digest; the caller states what is claimed.
    pub claim: ReceiptClaimRequest,
}

/// The claim the caller states (the engine never invents it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptClaimRequest {
    /// The outcome claimed, in prose (prose is the claim, never evidence).
    pub outcome: String,
    /// The claim kind (`behaviour`, `regression`, `build`, `change`, …).
    pub kind: String,
    /// The condition under which the claim is true.
    pub truth_condition: String,
    /// The checks the claim requires, by check id (`test`, `build`, …).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_checks: Vec<String>,
}

/// `GET /v1/receipts/{id}` — the receipt/1 document verbatim plus its derived verdict.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptGetResponse {
    /// The stored receipt/1 document.
    pub receipt: serde_json::Value,
    /// The re-derived verdict (a stored verdict that differs is a `contradicted` receipt).
    pub derived: serde_json::Value,
    /// True when the stored seal matches the derivation.
    pub matches_stored: bool,
}

/// `POST /v1/receipts/{id}/verify` — re-derive, re-seal if it matches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptVerifyResponse {
    /// The derived state.
    pub state: ReceiptVerdict,
    /// True when the stored verdict matched the derivation.
    pub matches_stored: bool,
    /// The machine-readable reasons (`code` strings).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<String>,
}

/// `POST /v1/receipts/{id}/export` — in-toto Statement v1 + DSSE envelope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptExportResponse {
    /// The in-toto Statement v1.
    pub statement: serde_json::Value,
    /// The DSSE envelope (unsigned unless `sign` was requested).
    pub dsse: serde_json::Value,
    /// The SLSA VSA, only when the verdict is `verified`; `null` otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vsa: Option<serde_json::Value>,
}

/// `POST /v1/receipts/{id}/sign`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptSignRequest {
    /// The minisign secret-key path; the engine reads it, never stores it.
    pub secret_key_path: String,
}

/// The signing response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptSignResponse {
    /// The new `signing` block.
    pub signing: serde_json::Value,
    /// True when a verify against the new signature succeeded (the engine proves its own output).
    pub verified: bool,
}

#[cfg(test)]
mod tests {
    use super::{ReceiptClaimRequest, ReceiptSummary};
    use codedon_model::{ReceiptId, ReceiptVerdict};

    #[test]
    fn a_summary_round_trips() {
        let summary = ReceiptSummary {
            id: ReceiptId::parse("rcpt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("id"),
            verdict: ReceiptVerdict::Partial,
            intent: "fix the header split".to_string(),
            claim: "the header split is fixed".to_string(),
            created_at: "2026-12-02T11:41:42.000Z".to_string(),
            sealed_at: None,
            signing: "unsigned".to_string(),
        };
        let json = serde_json::to_string(&summary).expect("json");
        assert!(json.contains("\"partial\""));
        assert_eq!(
            serde_json::from_str::<ReceiptSummary>(&json).expect("parse"),
            summary
        );
    }

    #[test]
    fn the_claim_request_defaults_required_checks_empty() {
        let claim: ReceiptClaimRequest =
            serde_json::from_str(r#"{"outcome":"x","kind":"behaviour","truth_condition":"y"}"#)
                .expect("parse");
        assert!(claim.required_checks.is_empty());
    }
}
