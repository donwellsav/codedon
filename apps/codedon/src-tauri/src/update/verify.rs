//! The two independent verification layers the updater needs before bytes may be installed.
//!
//! 1. **minisign** — the manifest's `signature` (base64 of the `.sig` file text) over the downloaded
//!    bytes, against the public key compiled into the app. The Tauri plugin already verifies this on
//!    `download()`, but the shell re-runs it so a failure maps to a stable error code and the test
//!    fixture exercises the same code path. Exactly one signature format question matters: the
//!    plugin uses `allow_legacy = true`, and so does this module (a signature the plugin accepts must
//!    not be rejected here, and vice versa).
//! 2. **the platform** — the publisher identity (`codedon-osverify`: WinVerifyTrust /
//!    SecStaticCodeCheckValidity + Team ID + stapler). This is the second trust root architecture
//!    §9.5 L3 requires; the minisign key alone proves only "the holder of this key signed these
//!    bytes", not "this is a build codedon's publisher shipped".
//!
//! Network, files and the clock are all absent here: the state machine supplies the bytes and the
//! platform checker is a trait so tests can use fixtures.

use std::path::Path;

use base64::Engine as _;
use minisign_verify::{PublicKey, Signature};

use crate::update::UpdateFailure;
use crate::update::feed::SelectedPlatform;

/// What a verified signature says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedSignature {
    /// The `version:` recorded in the trusted comment, when the release carries one.
    pub signed_version: Option<String>,
}

/// Verify the manifest signature over `bytes`.
///
/// The manifest stores the signature as **base64 of the minisign signature text**, and the config
/// stores the public key as **base64 of the minisign public-key text** — both exactly what the
/// plugin decodes (verified in `tauri-plugin-updater` 2.14.1 `updater.rs:1893-1975`).
pub fn verify_minisign(
    bytes: &[u8],
    platform: &SelectedPlatform,
    pubkey_b64: &str,
    announced_version: &str,
) -> Result<VerifiedSignature, UpdateFailure> {
    let public_key_text = decode_text(pubkey_b64, "the update public key")?;
    let public_key = PublicKey::decode(&public_key_text).map_err(|error| {
        UpdateFailure::new(
            "update_public_key_invalid",
            format!("the update public key is invalid: {error}"),
        )
    })?;
    let signature_text = decode_text(&platform.signature, "the update signature")?;
    let signature = Signature::decode(&signature_text).map_err(|error| {
        UpdateFailure::new(
            "update_signature_invalid",
            format!("the update signature is malformed: {error}"),
        )
    })?;
    public_key
        .verify(bytes, &signature, true)
        .map_err(|error| {
            UpdateFailure::new(
                "update_signature_invalid",
                format!("the update signature does not verify: {error}"),
            )
        })?;

    // The trusted comment is only safe to read after `verify` (the global signature covers it).
    let signed_version = version_from_trusted_comment(signature.trusted_comment());
    if let Some(signed) = signed_version.as_deref()
        && !versions_equal(signed, announced_version)
    {
        return Err(UpdateFailure::new(
            "update_signed_version_mismatch",
            format!(
                "the artifact was signed for version {signed} but the feed announces \
                 {announced_version}"
            ),
        ));
    }
    Ok(VerifiedSignature { signed_version })
}

/// The `version:` field in a Tauri CLI trusted comment (`timestamp:…\tfile:…\tversion:…`).
#[must_use]
pub fn version_from_trusted_comment(trusted_comment: &str) -> Option<String> {
    trusted_comment.split('\t').find_map(|part| {
        part.strip_prefix("version:")
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    })
}

fn decode_text(base64_text: &str, what: &str) -> Result<String, UpdateFailure> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(base64_text.trim())
        .map_err(|error| {
            UpdateFailure::new(
                "update_feed_invalid",
                format!("{what} is not valid base64: {error}"),
            )
        })?;
    String::from_utf8(bytes)
        .map_err(|_| UpdateFailure::new("update_feed_invalid", format!("{what} is not UTF-8 text")))
}

/// Compare versions tolerantly: strip a leading `v` and compare semver when both parse, otherwise
/// compare the strings literally (the plugin does the same).
#[must_use]
pub fn versions_equal(left: &str, right: &str) -> bool {
    match (
        crate::update::feed::Version::parse(left),
        crate::update::feed::Version::parse(right),
    ) {
        (Some(left), Some(right)) => left == right,
        _ => left.trim_start_matches('v') == right.trim_start_matches('v'),
    }
}

/// What the platform check learned (exposed in the update log; never in the UI as a claim).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlatformFacts {
    /// `authenticode` / `developerId` / `adHoc`.
    pub kind: String,
    /// The signer name.
    pub publisher: Option<String>,
    /// The signing certificate SHA-256, when known.
    pub certificate_sha256: Option<String>,
    /// The macOS Team ID.
    pub team_id: Option<String>,
    /// True when a notarization ticket was validated.
    pub notarized: bool,
}

/// The platform check the update state machine calls.
pub trait PlatformChecker: Send + Sync {
    /// Verify the downloaded artifact at `path`.
    fn check(&self, path: &Path) -> Result<PlatformFacts, UpdateFailure>;
}

/// The production checker, backed by `codedon-osverify`.
pub struct OsPlatformChecker {
    /// Accepted subject CNs.
    pub publishers: Vec<String>,
    /// The pinned macOS Team ID.
    pub team_id: Option<String>,
    /// Require a notarization ticket (macOS).
    pub require_notarization: bool,
}

impl PlatformChecker for OsPlatformChecker {
    fn check(&self, path: &Path) -> Result<PlatformFacts, UpdateFailure> {
        let expectation = codedon_osverify::Expectation {
            publishers: self.publishers.clone(),
            team_id: self.team_id.clone(),
            require_notarization: self.require_notarization,
        };
        let info = codedon_osverify::verify_artifact(path, &expectation)
            .map_err(|error| UpdateFailure::new(error.code(), error.to_string()))?;
        Ok(PlatformFacts {
            kind: match info.kind {
                codedon_osverify::SignatureKind::Authenticode => "authenticode",
                codedon_osverify::SignatureKind::DeveloperId => "developerId",
                codedon_osverify::SignatureKind::AdHoc => "adHoc",
            }
            .to_string(),
            publisher: info.publisher,
            certificate_sha256: info.certificate_sha256,
            team_id: info.team_id,
            notarized: info.notarized,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{
        PlatformChecker, PlatformFacts, VerifiedSignature, verify_minisign,
        version_from_trusted_comment,
    };
    use crate::update::UpdateFailure;
    use crate::update::feed::SelectedPlatform;

    /// Sign `bytes` with a fresh test keypair, with the trusted-comment shape the Tauri CLI writes
    /// (`timestamp:…\tfile:…\tversion:…`). Returns (manifest signature field, config pubkey field).
    fn sign_fixture(bytes: &[u8], version: &str) -> (String, String) {
        use std::io::Cursor;

        let keypair = minisign::KeyPair::generate_unencrypted_keypair().expect("keypair");
        let trusted = format!("timestamp:1764712800\tfile:codedon-setup.exe\tversion:{version}");
        let signature = minisign::sign(
            Some(&keypair.pk),
            &keypair.sk,
            Cursor::new(bytes),
            Some(&trusted),
            Some("untrusted comment: signature from minisign secret key"),
        )
        .expect("sign");
        let signature_b64 = base64_encode(&signature.to_string());
        let public_box = keypair.pk.to_box().expect("public box");
        let pubkey_b64 = base64_encode(&String::from_utf8_lossy(&public_box.to_bytes()));
        (signature_b64, pubkey_b64)
    }

    fn base64_encode(text: &str) -> String {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.encode(text.as_bytes())
    }

    fn platform(signature: String) -> SelectedPlatform {
        SelectedPlatform {
            key: "windows-x86_64-nsis".to_string(),
            url: "https://feed/codedon-setup.exe".to_string(),
            signature,
        }
    }

    #[test]
    fn a_valid_fixture_verifies_and_a_tampered_artifact_is_rejected() {
        let bytes = b"installer bytes";
        let (signature, pubkey) = sign_fixture(bytes, "0.2.0");
        let verified =
            verify_minisign(bytes, &platform(signature.clone()), &pubkey, "0.2.0").expect("verify");
        assert_eq!(
            verified.signed_version.as_deref(),
            Some("0.2.0"),
            "the trusted-comment version is parsed"
        );

        // One flipped byte must fail.
        let mut tampered = bytes.to_vec();
        tampered[0] ^= 0xFF;
        let error = verify_minisign(&tampered, &platform(signature.clone()), &pubkey, "0.2.0")
            .expect_err("tampered");
        assert_eq!(error.code, "update_signature_invalid");

        // A different key must fail (the key id check).
        let (_, other_pubkey) = sign_fixture(b"other", "0.2.0");
        let error = verify_minisign(bytes, &platform(signature), &other_pubkey, "0.2.0")
            .expect_err("wrong key");
        assert_eq!(error.code, "update_signature_invalid");
    }

    #[test]
    fn a_signed_version_mismatch_is_its_own_security_error() {
        let bytes = b"installer bytes";
        let (signature, pubkey) = sign_fixture(bytes, "0.2.0");
        let error = verify_minisign(bytes, &platform(signature), &pubkey, "9.9.9")
            .expect_err("version mismatch");
        assert_eq!(error.code, "update_signed_version_mismatch");
    }

    #[test]
    fn a_malformed_signature_or_key_is_a_feed_error_not_a_panic() {
        let bytes = b"bytes";
        let error = verify_minisign(
            bytes,
            &platform("not base64 !!!".into()),
            "also-bad",
            "0.2.0",
        )
        .expect_err("malformed");
        assert!(error.code == "update_feed_invalid" || error.code == "update_public_key_invalid");
    }

    #[test]
    fn the_trusted_comment_version_parser_handles_tauri_and_missing_shapes() {
        assert_eq!(
            version_from_trusted_comment(
                "timestamp:1\tfile:codedon_0.2.0_x64-setup.exe\tversion:0.2.0"
            )
            .as_deref(),
            Some("0.2.0")
        );
        assert_eq!(
            version_from_trusted_comment("timestamp:1555779966\tfile:test"),
            None
        );
        assert_eq!(version_from_trusted_comment(""), None);
    }

    #[test]
    fn the_platform_trait_is_injectable_and_reports_its_facts() {
        struct Fake(PlatformFacts);
        impl PlatformChecker for Fake {
            fn check(&self, _path: &Path) -> Result<PlatformFacts, UpdateFailure> {
                Ok(self.0.clone())
            }
        }
        let facts = Fake(PlatformFacts {
            kind: "authenticode".to_string(),
            publisher: Some("codedon contributors".to_string()),
            certificate_sha256: Some("ab".repeat(32)),
            team_id: None,
            notarized: false,
        })
        .check(Path::new("artifact.exe"))
        .expect("check");
        assert_eq!(facts.publisher.as_deref(), Some("codedon contributors"));
        assert!(facts.certificate_sha256.is_some());
    }

    #[test]
    fn the_platform_checker_rejects_an_unsigned_artifact() {
        let dir = tempfile::tempdir().expect("tempdir");
        let artifact = dir.path().join("codedon_0.2.0_x64-setup.exe");
        std::fs::write(&artifact, b"an unsigned installer fixture").expect("write");
        let checker = super::OsPlatformChecker {
            publishers: vec!["codedon contributors".to_string()],
            team_id: None,
            require_notarization: false,
        };
        let error = checker
            .check(&artifact)
            .expect_err("an unsigned artifact must never pass the platform check");
        // Windows reports the missing signature; a Linux dev build reports that it cannot check.
        assert!(
            error.code == "update_platform_signature_missing"
                || error.code == "update_platform_signature_invalid"
                || error.code == "update_platform_check_unsupported",
            "unexpected platform error code: {} ({})",
            error.code,
            error.message
        );
    }

    #[test]
    fn a_verified_signature_can_be_constructed_for_the_state_machine_tests() {
        // Guards the struct's public shape the state machine stores.
        let verified = VerifiedSignature {
            signed_version: Some("0.2.0".to_string()),
        };
        assert_eq!(verified.signed_version.as_deref(), Some("0.2.0"));
    }
}
