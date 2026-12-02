//! Standard-shaped export: an in-toto Statement v1 inside a DSSE envelope, plus the SVR
//! predicate as a separate statement.
//!
//! The receipt format is the product's own; the **export** is what a third-party verifier reads.
//! Both wire formats are tiny and stable, so they are first-party (~60 lines) with byte goldens
//! rather than a dependency on stale `in-toto`/`dsse` crates (research §2.2).
//!
//! # B2 decisions encoded here
//!
//! - The predicate URI is selected from the document's schema: receipt/1 → `…/task-receipt/v1`,
//!   receipt/2 → `…/task-receipt/v2` (research §4.1).
//! - **No SLSA VSA is emitted.** A VSA says "this artefact was verified at SLSA level X"; codedon
//!   assesses a task claim and has no level, so a VSA would be invalid or a false claim
//!   (research §5.4). SVR v0.2 `properties[]` is emitted for **every** state instead.
//! - DSSE signs the exact serialised statement bytes: the payload is base64 of those bytes and the
//!   signature is over `PAE(payloadType, payloadBytes)`. A verifier must hand the same bytes to its
//!   parser (research §5.2).
//! - The unsigned export is valid and honest: `signatures: []`, `signed:false`.

use std::collections::BTreeMap;

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::document::ReceiptDocument;
use crate::sign::SignError;

/// The in-toto Statement v1 type URI.
pub const STATEMENT_TYPE: &str = "https://in-toto.io/Statement/v1";
/// The receipt/1 task-receipt predicate type.
pub const PREDICATE_TYPE_V1: &str = "https://codedon.dev/attestation/task-receipt/v1";
/// The receipt/2 task-receipt predicate type (an incompatible predicate change needs its own URI).
pub const PREDICATE_TYPE_V2: &str = "https://codedon.dev/attestation/task-receipt/v2";
/// The in-toto SVR v0.2 predicate type.
pub const SVR_PREDICATE_TYPE: &str = "https://in-toto.io/attestation/svr/v0.2";
/// The DSSE payload type for an in-toto statement.
pub const DSSE_PAYLOAD_TYPE: &str = "application/vnd.in-toto+json";
/// The verifier id recorded in the SVR predicate.
pub const SVR_VERIFIER_ID: &str = "https://codedon.dev/verifier/codedon-receipt/2";
/// The policy URI recorded in the SVR predicate (v2).
pub const POLICY_URI_V2: &str = "https://codedon.dev/policy/task-receipt/v2";
/// The policy URI recorded in the SVR predicate (v1).
pub const POLICY_URI_V1: &str = "https://codedon.dev/policy/task-receipt/v1";

/// One in-toto subject.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubjectDigest {
    /// The artefact name (`receipt/<id>`).
    pub name: String,
    /// The digest algorithm → hex digest. in-toto requires `sha256`.
    pub digest: BTreeMap<String, String>,
}

/// An in-toto Statement v1. `predicate` is the receipt document verbatim (opaque JSON: the receipt
/// schema is versioned by the crate, not by this crate).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Statement {
    /// `https://in-toto.io/Statement/v1`.
    #[serde(rename = "_type")]
    pub statement_type: String,
    /// The artefact the statement is about.
    pub subject: Vec<SubjectDigest>,
    /// The predicate type URI.
    #[serde(rename = "predicateType")]
    pub predicate_type: String,
    /// The receipt document, verbatim as JSON.
    pub predicate: Value,
}

/// One DSSE signature over the PAE bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DsseSignature {
    /// The signing key id (hex minisign keynum).
    pub keyid: String,
    /// Base64 of the raw signature bytes (the minisign signature-box text).
    pub sig: String,
}

/// A DSSE envelope. Unsigned envelopes are valid exports (`signatures: []`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DsseEnvelope {
    /// The payload's media type.
    #[serde(rename = "payloadType")]
    pub payload_type: String,
    /// Base64 of the statement JSON bytes as transmitted.
    pub payload: String,
    /// The signatures (empty for an unsigned export).
    #[serde(default)]
    pub signatures: Vec<DsseSignature>,
}

impl DsseEnvelope {
    /// True when the envelope carries at least one signature.
    #[must_use]
    pub fn is_signed(&self) -> bool {
        !self.signatures.is_empty()
    }
}

/// The DSSE pre-authentication encoding, byte-exact:
/// `DSSEv1 <len(type)> <type> <len(payload)> <payload>`.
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

/// The in-toto subject for a receipt: `receipt/<id>` with its artefact digest and, when recorded,
/// the git commit/tree (the research's SVR example carries both).
#[must_use]
pub fn subject_for(document: &ReceiptDocument) -> SubjectDigest {
    let view = document.view();
    let mut digest = BTreeMap::new();
    digest.insert("sha256".to_string(), view.subject.artifact_sha256.clone());
    if let Some(commit) = &view.subject.commit {
        digest.insert("gitCommit".to_string(), commit.clone());
    }
    if let Some(tree) = &view.subject.tree {
        digest.insert("gitTree".to_string(), tree.clone());
    }
    SubjectDigest {
        name: format!("receipt/{}", document.id().as_str()),
        digest,
    }
}

/// The predicate type for a document's schema.
#[must_use]
pub fn predicate_type(document: &ReceiptDocument) -> &'static str {
    if document.is_v2() {
        PREDICATE_TYPE_V2
    } else {
        PREDICATE_TYPE_V1
    }
}

/// Build the in-toto Statement v1 for a receipt document.
#[must_use]
pub fn export_statement(document: &ReceiptDocument) -> Statement {
    Statement {
        statement_type: STATEMENT_TYPE.to_string(),
        subject: vec![subject_for(document)],
        predicate_type: predicate_type(document).to_string(),
        predicate: document.stored_value(),
    }
}

/// The canonical statement JSON bytes (`serde_json::to_vec`, struct order).
#[must_use]
pub fn statement_payload(document: &ReceiptDocument) -> Vec<u8> {
    serde_json::to_vec(&export_statement(document)).unwrap_or_default()
}

/// Build the unsigned DSSE envelope over the exact statement bytes.
#[must_use]
pub fn export_dsse(document: &ReceiptDocument) -> DsseEnvelope {
    DsseEnvelope {
        payload_type: DSSE_PAYLOAD_TYPE.to_string(),
        payload: base64::engine::general_purpose::STANDARD.encode(statement_payload(document)),
        signatures: Vec::new(),
    }
}

/// Sign the DSSE PAE with a minisign secret key (the engine passes the key material from its key
/// store; the crate never does IO).
pub fn sign_dsse(
    document: &ReceiptDocument,
    secret_key_text: &str,
) -> Result<DsseEnvelope, SignError> {
    let payload = statement_payload(document);
    let mut envelope = DsseEnvelope {
        payload_type: DSSE_PAYLOAD_TYPE.to_string(),
        payload: base64::engine::general_purpose::STANDARD.encode(&payload),
        signatures: Vec::new(),
    };
    let signature = crate::sign::sign_pae(&pae(DSSE_PAYLOAD_TYPE, &payload), secret_key_text)?;
    envelope.signatures.push(signature);
    Ok(envelope)
}

/// Verify a DSSE envelope's signature over the stored payload bytes and return those bytes.
///
/// The payload is decoded **once**, the PAE is computed over exactly those bytes, and the caller
/// parses them afterwards: DSSE's security requirement is "verify the bytes you were given"
/// (research §5.2).
pub fn verify_dsse(envelope: &DsseEnvelope, public_key_b64: &str) -> Result<Vec<u8>, SignError> {
    let signature = envelope
        .signatures
        .first()
        .ok_or_else(|| SignError::Signature("the envelope carries no signature".to_string()))?;
    let payload = base64::engine::general_purpose::STANDARD
        .decode(&envelope.payload)
        .map_err(|error| SignError::Signature(error.to_string()))?;
    if envelope.payload_type != DSSE_PAYLOAD_TYPE {
        return Err(SignError::Signature(format!(
            "unexpected DSSE payloadType `{}`",
            envelope.payload_type
        )));
    }
    crate::sign::verify_pae(
        &pae(&envelope.payload_type, &payload),
        signature,
        public_key_b64,
    )?;
    Ok(payload)
}

/// The in-toto SVR v0.2 statement for a receipt document (emitted for **every** state).
///
/// SVR's `properties` are plain strings and carry no authority beyond the verifier's identity.
/// There is deliberately no VSA anywhere in this crate.
#[must_use]
pub fn svr_statement(document: &ReceiptDocument) -> Value {
    let view = document.view();
    let derived = document.derived_verdict();
    let passed = derived.coverage.passed.len();
    let required = derived.coverage.required.len();
    let properties = vec![
        format!("codedon.verdict={}", derived.state.as_str()),
        format!("codedon.coverage.grade={}", derived.coverage.grade),
        format!("codedon.coverage.passed={passed}/{required}"),
        format!("codedon.independence={}", derived.independence.grade),
        format!(
            "codedon.prose_used_as_evidence={}",
            derived.prose_used_as_evidence
        ),
        format!("codedon.claim.kind={}", view.claim.kind.as_str()),
        format!("codedon.sealed={}", view.sealed.is_some()),
    ];
    json!({
        "_type": STATEMENT_TYPE,
        "subject": [subject_for(document)],
        "predicateType": SVR_PREDICATE_TYPE,
        "predicate": {
            "verifier": {
                "id": SVR_VERIFIER_ID,
                "policies": [{ "uri": if document.is_v2() { POLICY_URI_V2 } else { POLICY_URI_V1 } }],
            },
            "timeCreated": view.created_at.format(),
            "properties": properties,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::{
        DSSE_PAYLOAD_TYPE, PREDICATE_TYPE_V1, PREDICATE_TYPE_V2, STATEMENT_TYPE,
        SVR_PREDICATE_TYPE, export_dsse, export_statement, pae, svr_statement,
    };
    use crate::document::ReceiptDocument;
    use crate::tests_support::{sample_receipt, sample_v1_receipt};

    fn sample_document() -> ReceiptDocument {
        ReceiptDocument::V2(Box::new(sample_receipt()))
    }

    #[test]
    fn pae_is_byte_exact() {
        assert_eq!(
            pae("application/vnd.in-toto+json", b"{}"),
            b"DSSEv1 28 application/vnd.in-toto+json 2 {}".to_vec()
        );
        assert_eq!(
            pae(DSSE_PAYLOAD_TYPE, b"{\"a\":1}"),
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
    fn the_v2_statement_has_the_standard_shape() {
        let document = sample_document();
        let statement = export_statement(&document);
        assert_eq!(statement.statement_type, STATEMENT_TYPE);
        assert_eq!(statement.predicate_type, PREDICATE_TYPE_V2);
        assert_eq!(statement.subject.len(), 1);
        assert_eq!(
            statement.subject[0].name,
            "receipt/rcpt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6"
        );
        assert!(statement.subject[0].digest.contains_key("sha256"));
        assert!(statement.subject[0].digest.contains_key("gitCommit"));
        let json = serde_json::to_value(&statement).expect("json");
        assert_eq!(json["_type"], STATEMENT_TYPE);
        assert_eq!(json["predicateType"], PREDICATE_TYPE_V2);
        assert_eq!(json["predicate"]["schema"], "codedon.dev/receipt/2");
    }

    #[test]
    fn a_v1_document_keeps_the_v1_predicate_uri() {
        let document = ReceiptDocument::V1(Box::new(sample_v1_receipt()));
        let statement = export_statement(&document);
        assert_eq!(statement.predicate_type, PREDICATE_TYPE_V1);
        assert_eq!(statement.predicate["schema"], "codedon.dev/receipt/1");
    }

    #[test]
    fn the_unsigned_envelope_is_valid_and_honest() {
        let document = sample_document();
        let envelope = export_dsse(&document);
        assert_eq!(envelope.payload_type, DSSE_PAYLOAD_TYPE);
        assert!(envelope.signatures.is_empty());
        assert!(!envelope.is_signed());
        let decoded = base64::Engine::decode(
            &base64::engine::general_purpose::STANDARD,
            &envelope.payload,
        )
        .expect("base64");
        assert_eq!(decoded, super::statement_payload(&document));
        assert!(decoded.starts_with(b"{\"_type\""));
    }

    #[test]
    fn svr_is_emitted_for_every_state_with_string_properties() {
        let mut document = sample_document();
        if let ReceiptDocument::V2(receipt) = &mut document {
            receipt.evidence.clear();
            receipt.verdict = crate::verdict::derive(receipt).to_verdict();
        }
        let statement = svr_statement(&document);
        assert_eq!(statement["_type"], STATEMENT_TYPE);
        assert_eq!(statement["predicateType"], SVR_PREDICATE_TYPE);
        assert!(
            statement["predicate"]["verifier"]["policies"]
                .as_array()
                .is_some_and(|policies| !policies.is_empty())
        );
        let properties = statement["predicate"]["properties"]
            .as_array()
            .expect("properties");
        assert!(!properties.is_empty());
        assert!(properties.iter().all(serde_json::Value::is_string));
        assert!(
            properties
                .iter()
                .any(|property| property.as_str() == Some("codedon.verdict=unverified"))
        );
        // No VSA fields anywhere.
        let text = statement.to_string();
        assert!(!text.contains("verifiedLevels"));
        assert!(!text.contains("verificationResult"));
        assert!(!text.contains("slsa.dev"));
    }

    #[test]
    fn the_statement_bytes_are_stable_across_two_serialisations() {
        let document = sample_document();
        assert_eq!(
            super::statement_payload(&document),
            super::statement_payload(&document)
        );
    }
}
