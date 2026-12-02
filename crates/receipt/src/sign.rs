//! Receipt signing and offline verification, with `minisign` (Ed25519, the updater's key family).
//!
//! Why minisign: it is offline, one file, and it is the key format §9.5 already uses for the update
//! manifest. Sigstore/cosign keyless signing is deferred with a named trigger — the first receipt a
//! third party must verify without trusting the user's key (`research E135`).
//!
//! The signed payload is the receipt's **stored bytes** with the `signing` block reset to
//! `unsigned`, so signing is reproducible and the signature cannot bind itself. A signature proves
//! *who authored the receipt*, never that the verdict is correct — verification is
//! [`crate::verdict::verify`], and it is independent of the signature.
//!
//! The crypto half is behind the `sign` feature; the pure crate (which `codedon-api` links for the
//! contract goldens) gets the disabled implementation, which fails closed.

use std::path::Path;

use codedon_model::time::Timestamp;

use crate::model::{Receipt, Signing};

/// Why signing/verification failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SignError {
    /// The crate was built without the `sign` feature.
    #[error("receipt signing is disabled in this build (enable the `sign` feature)")]
    FeatureDisabled,
    /// The key file could not be read or parsed.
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

/// The receipt bytes a signature covers (stored bytes, `signing` reset to unsigned).
#[must_use]
pub fn signed_payload(receipt: &Receipt) -> Vec<u8> {
    let mut unsigned = receipt.clone();
    unsigned.signing = Signing::unsigned();
    // `serde_json::to_vec` is infallible for these types; an empty payload is impossible.
    serde_json::to_vec(&unsigned).unwrap_or_default()
}

/// Sign a receipt's stored bytes and return the `signing` block to store.
pub fn sign_receipt(receipt: &Receipt, secret_key: &Path) -> Result<Signing, SignError> {
    imp::sign_bytes(&signed_payload(receipt), secret_key)
}

/// Verify a signed receipt offline: the signature over its stored bytes, then (independently) the
/// verdict is re-derived by [`crate::verdict::verify`].
pub fn verify_receipt(receipt: &Receipt) -> Result<(), SignError> {
    if receipt.signing.profile != "minisign" {
        return if receipt.signing.profile == "unsigned" {
            Err(SignError::Signature("the receipt is unsigned".to_string()))
        } else {
            Err(SignError::Signature(format!(
                "unknown signing profile `{}`",
                receipt.signing.profile
            )))
        };
    }
    imp::verify_bytes(&signed_payload(receipt), &receipt.signing)
}

/// Generate an unencrypted minisign key pair and write `<stem>.key` / `<stem>.pub`.
pub fn generate_keypair(secret_key_path: &Path, public_key_path: &Path) -> Result<(), SignError> {
    imp::generate_keypair(secret_key_path, public_key_path)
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

#[cfg(feature = "sign")]
mod imp {
    use std::path::Path;

    use base64::Engine as _;
    use minisign::{KeyPair, PublicKey, SecretKey, SignatureBox};

    use super::{SignError, now_timestamp};
    use crate::model::Signing;

    const TRUSTED_COMMENT: &str = "codedon receipt/1";
    const UNTRUSTED_COMMENT: &str = "signature from the codedon receipt key";

    /// Sign `payload` with the unencrypted minisign secret key at `secret_key`.
    pub fn sign_bytes(payload: &[u8], secret_key: &Path) -> Result<Signing, SignError> {
        let text = std::fs::read_to_string(secret_key)
            .map_err(|error| SignError::Key(error.to_string()))?;
        let boxed = minisign::SecretKeyBox::from_string(&text)
            .map_err(|error| SignError::Key(error.to_string()))?;
        let secret = boxed
            .into_unencrypted_secret_key()
            .map_err(|error| SignError::Key(error.to_string()))?;
        if secret.is_encrypted() {
            return Err(SignError::EncryptedKey);
        }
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
        let boxed = signature.to_string();
        Ok(Signing {
            profile: "minisign".to_string(),
            status: "signed".to_string(),
            public_key: Some(public.to_base64()),
            key_id: Some(hex::encode(secret.keynum())),
            signature_b64: Some(base64::engine::general_purpose::STANDARD.encode(boxed.as_bytes())),
            signed_at: now_timestamp(),
        })
    }

    /// Verify `payload` against a stored minisign signature block.
    pub fn verify_bytes(payload: &[u8], signing: &Signing) -> Result<(), SignError> {
        let public_b64 = signing
            .public_key
            .as_deref()
            .ok_or_else(|| SignError::Signature("missing public key".to_string()))?;
        let signature_b64 = signing
            .signature_b64
            .as_deref()
            .ok_or_else(|| SignError::Signature("missing signature".to_string()))?;
        let signature_text = base64::engine::general_purpose::STANDARD
            .decode(signature_b64)
            .map_err(|error| SignError::Signature(error.to_string()))?;
        let signature_text = String::from_utf8(signature_text)
            .map_err(|error| SignError::Signature(error.to_string()))?;
        let public = minisign_verify::PublicKey::from_base64(public_b64)
            .map_err(|error| SignError::Key(error.to_string()))?;
        let signature = minisign_verify::Signature::decode(&signature_text)
            .map_err(|error| SignError::Signature(error.to_string()))?;
        public
            .verify(payload, &signature, false)
            .map_err(|_| SignError::Invalid)
    }

    /// Generate an unencrypted key pair and write both minisign files.
    pub fn generate_keypair(
        secret_key_path: &Path,
        public_key_path: &Path,
    ) -> Result<(), SignError> {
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
        std::fs::write(public_key_path, public_box.to_bytes())
            .map_err(|error| SignError::Key(error.to_string()))?;
        std::fs::write(secret_key_path, secret_box.to_bytes())
            .map_err(|error| SignError::Key(error.to_string()))?;
        // The secret key file must not be world-readable. On Windows the ACL is the default; on
        // Unix set 0600 explicitly (the same rule as the engine token file).
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(secret_key_path, std::fs::Permissions::from_mode(0o600))
                .map_err(|error| SignError::Key(error.to_string()))?;
        }
        Ok(())
    }

    // Keep `SignatureBox` imported for the type documentation linkage.
    #[allow(dead_code)]
    fn _signature_box_is_named(_: &SignatureBox) {}
}

#[cfg(not(feature = "sign"))]
mod imp {
    use std::path::Path;

    use super::SignError;
    use crate::model::Signing;

    pub fn sign_bytes(_payload: &[u8], _secret_key: &Path) -> Result<Signing, SignError> {
        Err(SignError::FeatureDisabled)
    }

    pub fn verify_bytes(_payload: &[u8], _signing: &Signing) -> Result<(), SignError> {
        Err(SignError::FeatureDisabled)
    }

    pub fn generate_keypair(_secret: &Path, _public: &Path) -> Result<(), SignError> {
        Err(SignError::FeatureDisabled)
    }
}

#[cfg(all(test, feature = "sign"))]
mod tests {
    use super::{generate_keypair, sign_receipt, verify_receipt};
    use crate::tests_support::sample_receipt;

    #[test]
    fn a_receipt_round_trips_through_minisign() {
        let dir = tempfile::tempdir().expect("tempdir");
        let secret = dir.path().join("codedon.key");
        let public = dir.path().join("codedon.pub");
        generate_keypair(&secret, &public).expect("generate");
        let mut receipt = sample_receipt();
        receipt.signing = sign_receipt(&receipt, &secret).expect("sign");
        assert_eq!(receipt.signing.profile, "minisign");
        assert!(receipt.signing.signature_b64.is_some());
        verify_receipt(&receipt).expect("verify");
        // Tampering with the payload breaks the signature.
        receipt.task.intent = "something else".to_string();
        assert!(verify_receipt(&receipt).is_err());
    }

    #[test]
    fn an_unsigned_receipt_reports_that_it_is_unsigned() {
        let receipt = sample_receipt();
        let error = verify_receipt(&receipt).expect_err("unsigned");
        assert!(error.to_string().contains("unsigned"));
    }
}

#[cfg(all(test, not(feature = "sign")))]
mod disabled_tests {
    use super::{SignError, sign_receipt};
    use crate::tests_support::sample_receipt;

    #[test]
    fn the_disabled_build_fails_closed() {
        let receipt = sample_receipt();
        let error = sign_receipt(&receipt, std::path::Path::new("k")).expect_err("disabled");
        assert_eq!(error, SignError::FeatureDisabled);
    }
}
