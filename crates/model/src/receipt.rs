//! Receipt reference types.
//!
//! **This is not the receipt engine.** The `receipt/1` schema, the verdict derivation rules,
//! admissibility and the in-toto export live in `codedon-receipt` (a separate pure crate).
//! `codedon-model` carries only the reference vocabulary the workspace API and the receipt
//! index share: an id, the derived verdict *name* and the seal time.
//!
//! In particular there is no `Verdict::derive`, no rule evaluation and no reason-code table
//! here — duplicating that logic here is exactly how two implementations drift.

use serde::{Deserialize, Serialize};

use crate::id::ReceiptId;
use crate::time::Timestamp;

/// The five derived verdicts of `receipt/1` (`docs/rebuild-core-architecture.md` §8.6).
///
/// **Derived, never authored**: this enum is the vocabulary the receipt engine writes and the
/// API reads. The derivation rules stay in `codedon-receipt`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptVerdict {
    /// Every claim was assessed and supported.
    Verified,
    /// Some claims were supported, others were not assessable.
    Partial,
    /// No admissible evidence supported the claim.
    Unverified,
    /// Admissible evidence contradicts the claim.
    Contradicted,
    /// The claim could not be assessed at all (missing baseline, edited tests, …).
    Unassessable,
}

impl ReceiptVerdict {
    /// The wire string used in receipts and in the receipt index.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::Partial => "partial",
            Self::Unverified => "unverified",
            Self::Contradicted => "contradicted",
            Self::Unassessable => "unassessable",
        }
    }
}

impl std::fmt::Display for ReceiptVerdict {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// A reference to a receipt, as a list row or an event links to one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceiptRef {
    /// The receipt id (also its file stem under `<data-dir>/receipts/`).
    pub id: ReceiptId,
    /// The derived verdict, once the receipt has been sealed and verified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<ReceiptVerdict>,
    /// When the receipt was sealed. A receipt is sealed on first verify; a re-run issues a
    /// new receipt, so the seal time is immutable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sealed_at: Option<Timestamp>,
}

impl ReceiptRef {
    /// A bare reference (no verdict yet).
    #[must_use]
    pub fn new(id: ReceiptId) -> Self {
        Self {
            id,
            verdict: None,
            sealed_at: None,
        }
    }

    /// Attach a verdict and seal time.
    #[must_use]
    pub fn sealed(mut self, verdict: ReceiptVerdict, sealed_at: Timestamp) -> Self {
        self.verdict = Some(verdict);
        self.sealed_at = Some(sealed_at);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::{ReceiptRef, ReceiptVerdict};
    use crate::id::ReceiptId;
    use crate::time::Timestamp;

    #[test]
    fn verdicts_use_the_receipt_one_vocabulary() {
        for (verdict, text) in [
            (ReceiptVerdict::Verified, "verified"),
            (ReceiptVerdict::Partial, "partial"),
            (ReceiptVerdict::Unverified, "unverified"),
            (ReceiptVerdict::Contradicted, "contradicted"),
            (ReceiptVerdict::Unassessable, "unassessable"),
        ] {
            assert_eq!(verdict.as_str(), text);
            assert_eq!(
                serde_json::to_string(&verdict).expect("serialise"),
                format!("\"{text}\"")
            );
        }
        assert!(serde_json::from_str::<ReceiptVerdict>("\"passed\"").is_err());
    }

    #[test]
    fn references_round_trip() {
        let id = ReceiptId::parse("rcpt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("id");
        let reference = ReceiptRef::new(id.clone());
        assert!(
            !serde_json::to_string(&reference)
                .expect("json")
                .contains("verdict")
        );
        let sealed = reference.clone().sealed(
            ReceiptVerdict::Verified,
            Timestamp::parse("2026-12-02T11:41:42.000Z").expect("time"),
        );
        let json = serde_json::to_string(&sealed).expect("json");
        assert_eq!(
            serde_json::from_str::<ReceiptRef>(&json).expect("deserialise"),
            sealed
        );
    }
}
