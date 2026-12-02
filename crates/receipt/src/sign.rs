//! Receipt signing and offline verification with `minisign` (Ed25519, the updater's key family).
//!
//! Why minisign: it is offline, one file, and it is the key format §9.5 already uses for the update
//! manifest. Sigstore/cosign keyless signing is deferred with a named trigger (research §2.2).
//!
//! # B2 changes
//!
//! - The crate no longer reads key **files**: the engine's key store owns the secret and hands the
//!   key material in. `POST /sign` used to take an arbitrary `secret_key_path`, which was an
//!   arbitrary-file-read surface (research §3.3 D6).
//! - `signing.signed_payload_sha256` records the exact bytes the signature covers.
//! - A signature proves *who authored the bytes*, never that the verdict is right: verification of
//!   the claim is [`crate::verdict::verify`], independent of this module. A signed `contradicted`
//!   receipt is still contradicted.
//!
//! The crypto half is behind the `sign` feature; the pure crate fails closed.

use codedon_model::time::Timestamp;

use crate::model::{Receipt, Signing};

/// Why signing/verification failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SignError {
    /// The crate was built without the `sign` feature.
    #[error("receipt signing is disabled in this build (enable the `sign` feature)")]
    FeatureDisabled,
    /// The key material could not be read or parsed.
    #[error("cannot load the minisign key: {0}")]
    Key(String),
    /// The signature block is malformed or uses another profile.
    #[error("the receipt signature is malformed: {0}")]
    Signature(String),
    /// The signature did not verify.
    #[error("the receipt signature does not verify")]
    Invalid,
    /// The secret key is encrypted (this build only signs with unencrypted keys).
    #[error("the minisign secret key is encrypted; decrypt it first")]
    EncryptedKey,
}

/// A generated key pair, as text (the engine writes the secret to its key store, never to the API).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedKey {
    /// The minisign public key (base64), stored in the receipt's `signing.public_key`.
    pub public_key_b64: String,
    /// The full public-key box text (what an import/export surface shows).
    pub public_key_text: String,
    /// The secret-key box text (never logged, never in SQLite, never in a receipt).
    pub secret_key_text: String,
    /// The key id (hex keynum).
    pub key_id: String,
}

/// The receipt bytes a signature covers (stored bytes, `signing` reset to unsigned).
#[must_use]
pub fn signed_payload(receipt: &Receipt) -> Vec<u8> {
    let mut unsigned = receipt.clone();
    unsigned.signing = Signing::unsigned();
    serde_json::to_vec(&unsigned).unwrap_or_default()
}

/// The receipt/1 bytes a v1 signature covers.
#[must_use]
pub fn signed_payload_v1(receipt: &crate::v1::Receipt) -> Vec<u8> {
    let mut unsigned = receipt.clone();
    unsigned.signing = crate::v1::Signing::unsigned();
    serde_json::to_vec(&unsigned).unwrap_or_default()
}

/// The SHA-256 of a signed payload (hex).
#[must_use]
pub fn payload_sha256(payload: &[u8]) -> String {
    use sha2::Digest as _;
    hex::encode(sha2::Sha256::digest(payload))
}

/// Generate an unencrypted minisign key pair as text.
pub fn generate_keypair() -> Result<GeneratedKey, SignError> {
    imp::generate()
}

/// Sign a receipt/2's stored bytes and return the `signing` block to store.
pub fn sign_receipt(receipt: &Receipt, secret_key_text: &str) -> Result<Signing, SignError> {
    let payload = signed_payload(receipt);
    let signed = imp::sign_bytes(&payload, secret_key_text)?;
    Ok(Signing {
        profile: "minisign".to_string(),
        // Author-claimed, and documented as such: verification ignores it.
        status: "signed".to_string(),
        public_key: Some(signed.public_key_b64),
        key_id: Some(signed.key_id),
        signature_b64: Some(signed.signature_b64),
        signed_at: now_timestamp(),
        signed_payload_sha256: Some(payload_sha256(&payload)),
        verified_at: None,
        verified_by: None,
    })
}

/// Verify a signed receipt/2 offline with its embedded public key.
pub fn verify_receipt(receipt: &Receipt) -> Result<(), SignError> {
    if !receipt.signing.is_signed() {
        return Err(SignError::Signature("the receipt is unsigned".to_string()));
    }
    let public_key = receipt
        .signing
        .public_key
        .as_deref()
        .ok_or_else(|| SignError::Signature("missing public key".to_string()))?;
    let signature = receipt
        .signing
        .signature_b64
        .as_deref()
        .ok_or_else(|| SignError::Signature("missing signature".to_string()))?;
    imp::verify_bytes(&signed_payload(receipt), public_key, signature)
}

/// Sign a receipt/1's stored bytes (kept for the dual reader; new receipts are v2).
pub fn sign_v1_receipt(
    receipt: &crate::v1::Receipt,
    secret_key_text: &str,
) -> Result<crate::v1::Signing, SignError> {
    let payload = signed_payload_v1(receipt);
    let signed = imp::sign_bytes(&payload, secret_key_text)?;
    Ok(crate::v1::Signing {
        profile: "minisign".to_string(),
        status: "signed".to_string(),
        public_key: Some(signed.public_key_b64),
        key_id: Some(signed.key_id),
        signature_b64: Some(signed.signature_b64),
        signed_at: now_timestamp(),
    })
}

/// Verify a signed receipt/1 offline.
pub fn verify_v1_receipt(receipt: &crate::v1::Receipt) -> Result<(), SignError> {
    if receipt.signing.profile != "minisign" {
        return Err(SignError::Signature("the receipt is unsigned".to_string()));
    }
    let public_key = receipt
        .signing
        .public_key
        .as_deref()
        .ok_or_else(|| SignError::Signature("missing public key".to_string()))?;
    let signature = receipt
        .signing
        .signature_b64
        .as_deref()
        .ok_or_else(|| SignError::Signature("missing signature".to_string()))?;
    imp::verify_bytes(&signed_payload_v1(receipt), public_key, signature)
}

/// Sign the DSSE PAE bytes with a minisign secret key.
pub fn sign_pae(
    pae: &[u8],
    secret_key_text: &str,
) -> Result<crate::export::DsseSignature, SignError> {
    let signed = imp::sign_bytes(pae, secret_key_text)?;
    Ok(crate::export::DsseSignature {
        keyid: signed.key_id,
        sig: signed.signature_b64,
    })
}

/// Verify a DSSE signature over the PAE bytes.
pub fn verify_pae(
    pae: &[u8],
    signature: &crate::export::DsseSignature,
    public_key_b64: &str,
) -> Result<(), SignError> {
    imp::verify_bytes(pae, public_key_b64, &signature.sig)
}

/// The public key + key id for a secret key (used by the engine's key store on import/generate).
pub fn public_key_of(secret_key_text: &str) -> Result<(String, String), SignError> {
    imp::public_key_of(secret_key_text)
}

/// The current UTC timestamp, for `signing.signed_at`.
#[must_use]
pub fn now_timestamp() -> Option<Timestamp> {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_millis();
    i64::try_from(millis)
        .ok()
        .and_then(|millis| Timestamp::from_unix_millis(millis).ok())
}

/// A signed artifact: the signature bytes and the public key they verify against.
struct SignedArtifact {
    public_key_b64: String,
    key_id: String,
    signature_b64: String,
}

#[cfg(feature = "sign")]
mod imp {
    use base64::Engine as _;
    use minisign::{KeyPair, PublicKey, SecretKeyBox};

    use super::{GeneratedKey, SignError, SignedArtifact};

    const TRUSTED_COMMENT: &str = "codedon receipt/2";
    const UNTRUSTED_COMMENT: &str = "signature from the codedon receipt key";

    fn load_secret(secret_key_text: &str) -> Result<minisign::SecretKey, SignError> {
        let boxed = SecretKeyBox::from_string(secret_key_text)
            .map_err(|error| SignError::Key(error.to_string()))?;
        let secret = boxed
            .into_unencrypted_secret_key()
            .map_err(|error| SignError::Key(error.to_string()))?;
        if secret.is_encrypted() {
            return Err(SignError::EncryptedKey);
        }
        Ok(secret)
    }

    /// Sign `payload` with an unencrypted minisign secret key held as text.
    pub fn sign_bytes(payload: &[u8], secret_key_text: &str) -> Result<SignedArtifact, SignError> {
        let secret = load_secret(secret_key_text)?;
        let public = PublicKey::from_secret_key(&secret)
            .map_err(|error| SignError::Key(error.to_string()))?;
        let signature = minisign::sign(
            Some(&public),
            &secret,
            std::io::Cursor::new(payload),
            Some(TRUSTED_COMMENT),
            Some(UNTRUSTED_COMMENT),
        )
        .map_err(|error| SignError::Key(error.to_string()))?;
        Ok(SignedArtifact {
            public_key_b64: public.to_base64(),
            key_id: hex::encode(secret.keynum()),
            signature_b64: base64::engine::general_purpose::STANDARD
                .encode(signature.to_string().as_bytes()),
        })
    }

    /// Verify `payload` against a minisign signature box and public key.
    pub fn verify_bytes(
        payload: &[u8],
        public_key_b64: &str,
        signature_b64: &str,
    ) -> Result<(), SignError> {
        let signature_text = base64::engine::general_purpose::STANDARD
            .decode(signature_b64)
            .map_err(|error| SignError::Signature(error.to_string()))?;
        let signature_text = String::from_utf8(signature_text)
            .map_err(|error| SignError::Signature(error.to_string()))?;
        let public = minisign_verify::PublicKey::from_base64(public_key_b64)
            .map_err(|error| SignError::Key(error.to_string()))?;
        let signature = minisign_verify::Signature::decode(&signature_text)
            .map_err(|error| SignError::Signature(error.to_string()))?;
        public
            .verify(payload, &signature, false)
            .map_err(|_| SignError::Invalid)
    }

    /// Generate an unencrypted key pair as text.
    pub fn generate() -> Result<GeneratedKey, SignError> {
        let keypair = KeyPair::generate_unencrypted_keypair()
            .map_err(|error| SignError::Key(error.to_string()))?;
        let public_box = keypair
            .pk
            .to_box()
            .map_err(|error| SignError::Key(error.to_string()))?;
        let secret_box = keypair
            .sk
            .to_box(None)
            .map_err(|error| SignError::Key(error.to_string()))?;
        let public_key_b64 = keypair.pk.to_base64();
        Ok(GeneratedKey {
            public_key_b64,
            public_key_text: String::from_utf8_lossy(&public_box.to_bytes()).to_string(),
            secret_key_text: String::from_utf8_lossy(&secret_box.to_bytes()).to_string(),
            key_id: hex::encode(keypair.sk.keynum()),
        })
    }

    /// The public key (base64) and key id for a secret key.
    pub fn public_key_of(secret_key_text: &str) -> Result<(String, String), SignError> {
        let secret = load_secret(secret_key_text)?;
        let public = PublicKey::from_secret_key(&secret)
            .map_err(|error| SignError::Key(error.to_string()))?;
        Ok((public.to_base64(), hex::encode(secret.keynum())))
    }
}

#[cfg(not(feature = "sign"))]
mod imp {
    use super::{GeneratedKey, SignError, SignedArtifact};

    pub fn sign_bytes(_payload: &[u8], _secret: &str) -> Result<SignedArtifact, SignError> {
        Err(SignError::FeatureDisabled)
    }

    pub fn verify_bytes(
        _payload: &[u8],
        _public_key_b64: &str,
        _signature_b64: &str,
    ) -> Result<(), SignError> {
        Err(SignError::FeatureDisabled)
    }

    pub fn generate() -> Result<GeneratedKey, SignError> {
        Err(SignError::FeatureDisabled)
    }

    pub fn public_key_of(_secret: &str) -> Result<(String, String), SignError> {
        Err(SignError::FeatureDisabled)
    }
}

#[cfg(all(test, feature = "sign"))]
mod tests {
    use base64::Engine as _;

    use super::{
        generate_keypair, public_key_of, sign_pae, sign_receipt, verify_pae, verify_receipt,
    };
    use crate::document::ReceiptDocument;
    use crate::export::{export_dsse, sign_dsse, verify_dsse};
    use crate::tests_support::sample_receipt;

    fn key() -> super::GeneratedKey {
        generate_keypair().expect("generate")
    }

    #[test]
    fn a_receipt_round_trips_through_minisign() {
        let key = key();
        let mut receipt = sample_receipt();
        receipt.signing = sign_receipt(&receipt, &key.secret_key_text).expect("sign");
        assert_eq!(receipt.signing.profile, "minisign");
        assert!(receipt.signing.signature_b64.is_some());
        assert_eq!(receipt.signing.key_id.as_deref(), Some(key.key_id.as_str()));
        assert_eq!(
            receipt.signing.signed_payload_sha256.as_deref(),
            Some(super::payload_sha256(&super::signed_payload(&receipt)).as_str())
        );
        verify_receipt(&receipt).expect("verify");
        receipt.task.intent = "something else".to_string();
        assert!(verify_receipt(&receipt).is_err());
    }

    #[test]
    fn a_signature_never_promotes_an_unverified_verdict() {
        let key = key();
        let mut receipt = sample_receipt();
        receipt.evidence.clear();
        receipt.verdict = crate::verdict::derive(&receipt).to_verdict();
        receipt.signing = sign_receipt(&receipt, &key.secret_key_text).expect("sign");
        verify_receipt(&receipt).expect("signature is valid");
        assert_eq!(
            crate::verdict::derive(&receipt).state,
            codedon_model::ReceiptVerdict::Unverified
        );
        assert!(crate::verdict::verify(&receipt).is_ok());
    }

    #[test]
    fn a_one_byte_tamper_fails() {
        let key = key();
        let mut receipt = sample_receipt();
        receipt.signing = sign_receipt(&receipt, &key.secret_key_text).expect("sign");
        verify_receipt(&receipt).expect("verify");
        receipt.signing.signature_b64 = Some({
            let mut bytes = base64::Engine::decode(
                &base64::engine::general_purpose::STANDARD,
                receipt
                    .signing
                    .signature_b64
                    .as_deref()
                    .expect("signature")
                    .as_bytes(),
            )
            .expect("base64");
            if let Some(last) = bytes.last_mut() {
                *last ^= 0x01;
            }
            base64::engine::general_purpose::STANDARD.encode(bytes)
        });
        assert!(verify_receipt(&receipt).is_err());
    }

    #[test]
    fn an_unsigned_receipt_reports_that_it_is_unsigned() {
        let receipt = sample_receipt();
        let error = verify_receipt(&receipt).expect_err("unsigned");
        assert!(error.to_string().contains("unsigned"));
    }

    #[test]
    fn the_dsse_signature_verifies_over_the_exact_payload_bytes() {
        let key = key();
        let document = ReceiptDocument::V2(Box::new(sample_receipt()));
        let envelope = sign_dsse(&document, &key.secret_key_text).expect("sign dsse");
        assert!(envelope.is_signed());
        let payload = verify_dsse(&envelope, &key.public_key_b64).expect("verify dsse");
        assert_eq!(payload, crate::export::statement_payload(&document));
        let parsed: serde_json::Value = serde_json::from_slice(&payload).expect("json");
        assert_eq!(parsed["_type"], crate::export::STATEMENT_TYPE);
        // A changed payload fails even though the envelope's signature bytes are untouched.
        let mut tampered = envelope.clone();
        let mut bytes = base64::Engine::decode(
            &base64::engine::general_purpose::STANDARD,
            tampered.payload.as_bytes(),
        )
        .expect("base64");
        if let Some(last) = bytes.last_mut() {
            *last ^= 0x01;
        }
        tampered.payload = base64::engine::general_purpose::STANDARD.encode(bytes);
        assert!(verify_dsse(&tampered, &key.public_key_b64).is_err());
    }

    #[test]
    fn an_unsigned_dsse_envelope_is_honest() {
        let document = ReceiptDocument::V2(Box::new(sample_receipt()));
        let envelope = export_dsse(&document);
        assert!(!envelope.is_signed());
        let error = verify_dsse(&envelope, "AAAA").expect_err("unsigned");
        assert!(error.to_string().contains("no signature"));
    }

    #[test]
    fn a_wrong_key_fails_dsse_verification() {
        let signer = key();
        let other = key();
        let document = ReceiptDocument::V2(Box::new(sample_receipt()));
        let envelope = sign_dsse(&document, &signer.secret_key_text).expect("sign");
        assert!(verify_dsse(&envelope, &other.public_key_b64).is_err());
    }

    #[test]
    fn the_public_key_matches_the_signing_key_id() {
        let key = key();
        let (public_key_b64, key_id) = public_key_of(&key.secret_key_text).expect("public key");
        assert_eq!(public_key_b64, key.public_key_b64);
        assert_eq!(key_id, key.key_id);
        let signed = sign_pae(b"payload", &key.secret_key_text).expect("sign");
        assert_eq!(signed.keyid, key.key_id);
        verify_pae(b"payload", &signed, &public_key_b64).expect("verify");
        assert!(verify_pae(b"other", &signed, &public_key_b64).is_err());
    }
}

#[cfg(all(test, not(feature = "sign")))]
mod disabled_tests {
    use super::{SignError, sign_receipt};
    use crate::tests_support::sample_receipt;

    #[test]
    fn the_disabled_build_fails_closed() {
        let receipt = sample_receipt();
        let error = sign_receipt(&receipt, "key").expect_err("disabled");
        assert_eq!(error, SignError::FeatureDisabled);
    }
}
