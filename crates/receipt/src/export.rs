//! Standard-shaped export: in-toto Statement v1 inside a DSSE envelope.
//!
//! The receipt format is the product's own; the **export** is what a third-party verifier reads.
//! Both formats are tiny and stable, so they are first-party (~60 lines) with byte goldens rather
//! than a dependency on the stale `in-toto 0.4.0` / 0.1.x `dsse` crates (`research E135`).
//!
//! DSSE's pre-authentication encoding is exact:
//! `DSSEv1 <len(type)> <type> <len(payload)> <payload>` where the lengths are the decimal byte
//! lengths and the separator is a single space. A signature over anything else is not DSSE.
//!
//! The VSA guard is a rule, not a convenience: a SLSA VSA `PASSED` is only emitted when the derived
//! verdict is `verified`; every other state exports SVR `properties[]` instead (`receipt-design.md`
//! §Signing and trust).

use std::collections::BTreeMap;

use base64::Engine as _;
use codedon_model::ReceiptVerdict;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::model::Receipt;

/// The in-toto Statement v1 type URI.
pub const STATEMENT_TYPE: &str = "https://in-toto.io/Statement/v1";
/// The codedon task-receipt predicate type.
pub const PREDICATE_TYPE: &str = "https://codedon.dev/attestation/task-receipt/v1";
/// The DSSE payload type for an in-toto statement.
pub const DSSE_PAYLOAD_TYPE: &str = "application/vnd.in-toto+json";

/// One in-toto subject.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubjectDigest {
    /// The artefact name (the workspace root's last component, or the receipt id).
    pub name: String,
    /// The digest algorithm → hex digest. in-toto requires `sha256`.
    pub digest: BTreeMap<String, String>,
}

/// An in-toto Statement v1 whose predicate is the receipt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Statement {
    /// `https://in-toto.io/Statement/v1`.
    #[serde(rename = "_type")]
    pub statement_type: String,
    /// The artefact the statement is about.
    pub subject: Vec<SubjectDigest>,
    /// `https://codedon.dev/attestation/task-receipt/v1`.
    #[serde(rename = "predicateType")]
    pub predicate_type: String,
    /// The receipt itself.
    pub predicate: Receipt,
}

/// One DSSE signature.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DsseSignature {
    /// The signing key id (hex keynum for minisign).
    pub keyid: String,
    /// Base64 of the raw signature bytes over the PAE.
    pub sig: String,
}

/// A DSSE envelope. Unsigned envelopes are valid exports (`signatures: []`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DsseEnvelope {
    /// The payload's media type.
    #[serde(rename = "payloadType")]
    pub payload_type: String,
    /// Base64 of the in-toto statement JSON.
    pub payload: String,
    /// The signatures (empty for an unsigned export).
    #[serde(default)]
    pub signatures: Vec<DsseSignature>,
}

/// The DSSE pre-authentication encoding, byte-exact.
#[must_use]
pub fn pae(payload_type: &str, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload_type.len() + payload.len() + 32);
    out.extend_from_slice(b"DSSEv1 ");
    out.extend_from_slice(payload_type.len().to_string().as_bytes());
    out.push(b' ');
    out.extend_from_slice(payload_type.as_bytes());
    out.push(b' ');
    out.extend_from_slice(payload.len().to_string().as_bytes());
    out.push(b' ');
    out.extend_from_slice(payload);
    out
}

/// Build the in-toto statement for a receipt.
#[must_use]
pub fn export_statement(receipt: &Receipt) -> Statement {
    let mut digest = BTreeMap::new();
    digest.insert(
        "sha256".to_string(),
        receipt.subject.artifact_sha256.clone(),
    );
    Statement {
        statement_type: STATEMENT_TYPE.to_string(),
        subject: vec![SubjectDigest {
            name: receipt
                .subject
                .materials
                .first()
                .map_or_else(|| receipt.id.to_string(), |material| material.path.clone()),
            digest,
        }],
        predicate_type: PREDICATE_TYPE.to_string(),
        predicate: receipt.clone(),
    }
}

/// The canonical statement JSON bytes (`serde_json::to_vec`, struct order).
#[must_use]
pub fn statement_payload(receipt: &Receipt) -> Vec<u8> {
    serde_json::to_vec(&export_statement(receipt)).unwrap_or_default()
}

/// Build the unsigned DSSE envelope.
#[must_use]
pub fn export_dsse(receipt: &Receipt) -> DsseEnvelope {
    DsseEnvelope {
        payload_type: DSSE_PAYLOAD_TYPE.to_string(),
        payload: base64::engine::general_purpose::STANDARD.encode(statement_payload(receipt)),
        signatures: Vec::new(),
    }
}

/// The SLSA VSA export guard.
///
/// Returns `None` unless the derived verdict is `verified` — a VSA says "this artefact passed this
/// policy", and a `partial` receipt has not. Every other state exports SVR properties instead
/// ([`svr_properties`]).
#[must_use]
pub fn slsa_vsa(receipt: &Receipt) -> Option<Value> {
    let derived = crate::verdict::derive(receipt);
    if derived.state != ReceiptVerdict::Verified {
        return None;
    }
    Some(json!({
        "verificationResult": "PASSED",
        "policy": { "uri": PREDICATE_TYPE },
        "verifier": { "id": derived.computed_by },
        "timeVerified": receipt.created_at.to_string(),
    }))
}

/// The in-toto SVR `properties[]` projection for every non-verified state.
#[must_use]
pub fn svr_properties(receipt: &Receipt) -> Value {
    let derived = crate::verdict::derive(receipt);
    json!({
        "properties": [
            { "name": "codedon.verdict", "value": derived.state.as_str() },
            { "name": "codedon.coverage.grade", "value": derived.coverage.grade },
            { "name": "codedon.coverage.ratio", "value": derived.coverage.ratio },
            { "name": "codedon.independence", "value": derived.independence.grade },
            { "name": "codedon.prose_used_as_evidence", "value": derived.prose_used_as_evidence },
        ]
    })
}

#[cfg(test)]
mod tests {
    use super::{
        DSSE_PAYLOAD_TYPE, PREDICATE_TYPE, STATEMENT_TYPE, export_dsse, export_statement, pae,
        slsa_vsa, svr_properties,
    };
    use crate::tests_support::sample_receipt;

    #[test]
    fn pae_is_byte_exact() {
        let bytes = pae("application/vnd.in-toto+json", b"{}");
        assert_eq!(
            bytes,
            b"DSSEv1 28 application/vnd.in-toto+json 2 {}".to_vec()
        );
        let golden = pae(DSSE_PAYLOAD_TYPE, b"{\"a\":1}");
        assert_eq!(
            golden,
            format!(
                "DSSEv1 {0} {1} {2} {{\"a\":1}}",
                DSSE_PAYLOAD_TYPE.len(),
                DSSE_PAYLOAD_TYPE,
                7
            )
            .into_bytes()
        );
    }

    #[test]
    fn the_statement_has_the_standard_shape() {
        let receipt = sample_receipt();
        let statement = export_statement(&receipt);
        assert_eq!(statement.statement_type, STATEMENT_TYPE);
        assert_eq!(statement.predicate_type, PREDICATE_TYPE);
        assert_eq!(statement.subject.len(), 1);
        assert!(statement.subject[0].digest.contains_key("sha256"));
        let json = serde_json::to_value(&statement).expect("json");
        assert_eq!(json["_type"], STATEMENT_TYPE);
        assert!(json.get("predicateType").is_some());
        assert!(json.get("predicate").is_some());
    }

    #[test]
    fn the_envelope_is_base64_and_unsigned_by_default() {
        let receipt = sample_receipt();
        let envelope = export_dsse(&receipt);
        assert_eq!(envelope.payload_type, DSSE_PAYLOAD_TYPE);
        assert!(envelope.signatures.is_empty());
        let decoded = base64::Engine::decode(
            &base64::engine::general_purpose::STANDARD,
            &envelope.payload,
        )
        .expect("base64");
        assert!(decoded.starts_with(b"{\"_type\""));
    }

    #[test]
    fn a_vsa_is_only_emitted_for_verified() {
        let receipt = sample_receipt();
        assert!(slsa_vsa(&receipt).is_some());
        let mut partial = receipt;
        partial.evidence.clear();
        assert!(slsa_vsa(&partial).is_none());
        let properties = svr_properties(&partial);
        assert!(
            properties["properties"]
                .as_array()
                .is_some_and(|rows| !rows.is_empty())
        );
    }
}
