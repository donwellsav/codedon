//! Platform code-signature verification for downloaded update artifacts.
//!
//! The Tauri updater verifies the **minisign** signature of an artifact against the public key
//! compiled into the app. That is one trust root. Architecture §9.5 L3 requires a second, OS-validated
//! root — the publisher identity — before any downloaded bytes are handed to `install()`:
//!
//! * **Windows**: `WinVerifyTrust(WINTRUST_ACTION_GENERIC_VERIFY_V2)` must return `ERROR_SUCCESS`
//!   (trusted chain, code-signing EKU, secure timestamp), and the signer certificate's simple display
//!   name must match the expected publisher. The certificate SHA-256 thumbprint is reported for the
//!   update log; it is *not* pinned in the app (certificates rotate, a rotated certificate is a valid
//!   release).
//! * **macOS**: `SecStaticCodeCheckValidity` with `CHECK_ALL_ARCHITECTURES | CHECK_NESTED_CODE |
//!   CHECK_TRUSTED_ANCHORS | STRICT_VALIDATE` against the Developer ID anchor requirement, plus the
//!   pinned Team ID in the requirement string, and then `xcrun stapler validate` / `spctl -a` — the
//!   notarization ticket is not checked by `SecStaticCodeCheckValidity`, and stapling is what makes a
//!   downloaded app open without a network round-trip.
//!
//! **This crate is the only place in the product with FFI.** The workspace forbids `unsafe` for
//! pure crates; this crate opts out with `deny` (never `forbid`), every raw call lives in a
//! documented `unsafe` block with a `SAFETY` comment, and all public functions are safe.
//!
//! There is deliberately no "fake verifier that passes": when a platform cannot check a signature
//! the result is [`VerifyError::Unsupported`] or [`VerifyError::NotSigned`], never success. Tests use
//! real files (an unsigned temp file must be rejected; a real, OS-signed system binary must verify and
//! a publisher mismatch must be reported).

#![deny(unsafe_code)]

use std::path::Path;

/// Which OS signature was inspected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignatureKind {
    /// A Windows Authenticode signature.
    Authenticode,
    /// A macOS Developer ID signature (not ad-hoc).
    DeveloperId,
    /// An ad-hoc macOS signature (`codesign -s -`); valid on the machine but not notarizable.
    AdHoc,
}

/// What the platform check learned about a signed artifact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SigningInfo {
    /// The signature kind.
    pub kind: SignatureKind,
    /// The signer's simple display name (Windows subject CN / macOS authority).
    pub publisher: Option<String>,
    /// The signing certificate's SHA-256 thumbprint (lowercase hex), when known.
    pub certificate_sha256: Option<String>,
    /// The macOS Team ID, when the signature carries one.
    pub team_id: Option<String>,
    /// True when a macOS notarization ticket was stapled and validated.
    pub notarized: bool,
}

/// The caller's expectation for the artifact's publisher.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Expectation {
    /// Accepted signer display names (Windows subject CN / macOS team identity). Empty means "the
    /// platform chain is enough" — only used by tests and the doctor's own-signature report.
    pub publishers: Vec<String>,
    /// The pinned macOS Team ID.
    pub team_id: Option<String>,
    /// Require a valid stapled notarization ticket (macOS only; ignored on Windows).
    pub require_notarization: bool,
}

impl Expectation {
    /// An expectation with one accepted publisher name.
    #[must_use]
    pub fn publisher(publisher: impl Into<String>) -> Self {
        Self {
            publishers: vec![publisher.into()],
            ..Self::default()
        }
    }
}

/// Why the platform check failed. Each variant maps to a stable update error code.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VerifyError {
    /// This build/platform cannot verify OS signatures (e.g. a Linux dev build).
    #[error("platform signature verification is not implemented on this platform")]
    Unsupported,
    /// The artifact could not be read.
    #[error("cannot read the artifact {path}: {detail}")]
    Io {
        /// The artifact path.
        path: String,
        /// The IO failure.
        detail: String,
    },
    /// The artifact carries no platform signature at all.
    #[error("the artifact is not signed")]
    NotSigned,
    /// The signature exists but the chain/trust/timestamp/digest check failed.
    #[error("the platform rejected the signature (0x{code:08X}): {detail}")]
    InvalidSignature {
        /// The raw platform status code (WinVerifyTrust HRESULT, or a codesign status).
        code: u32,
        /// The platform's message.
        detail: String,
    },
    /// The signature is trusted, but the signer is not the expected publisher.
    #[error("signer mismatch: expected {expected:?}, found {actual:?}")]
    PublisherMismatch {
        /// The accepted publisher names.
        expected: Vec<String>,
        /// What the certificate says.
        actual: String,
    },
    /// The macOS Team ID differs from the pinned one.
    #[error("Team ID mismatch: expected {expected}, found {actual:?}")]
    TeamIdMismatch {
        /// The pinned Team ID.
        expected: String,
        /// The observed Team ID (or absent).
        actual: Option<String>,
    },
    /// macOS notarization was required and is missing or invalid.
    #[error("the artifact is not notarized: {detail}")]
    NotNotarized {
        /// The tool's output.
        detail: String,
    },
    /// The platform assessment tool (`stapler`, `spctl`, `codesign`) is missing or failed to run.
    #[error("cannot run {tool}: {detail}")]
    ToolUnavailable {
        /// The tool name.
        tool: String,
        /// The failure.
        detail: String,
    },
}

impl VerifyError {
    /// The stable update error code (maps 1:1 to `UpdateStatus::Failed.code`).
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::Unsupported => "update_platform_check_unsupported",
            Self::Io { .. } => "update_artifact_unreadable",
            Self::NotSigned => "update_platform_signature_missing",
            Self::InvalidSignature { .. } => "update_platform_signature_invalid",
            Self::PublisherMismatch { .. } | Self::TeamIdMismatch { .. } => {
                "update_platform_publisher_mismatch"
            }
            Self::NotNotarized { .. } => "update_notarization_missing",
            Self::ToolUnavailable { .. } => "update_platform_check_unavailable",
        }
    }
}

/// The platform verifier seam: a trait so the update state machine is testable with fixtures, and
/// the real implementation is exercised by its own tests.
pub trait PlatformVerifier: Send + Sync {
    /// Verify `artifact` against `expectation`. Returns the signing facts on success.
    fn verify(
        &self,
        artifact: &Path,
        expectation: &Expectation,
    ) -> Result<SigningInfo, VerifyError>;
}

/// The verifier for the platform this build runs on.
#[must_use]
pub fn system_verifier() -> &'static dyn PlatformVerifier {
    &SystemVerifier
}

/// Verify a Windows PE or macOS app bundle with the host's platform check.
pub fn verify_artifact(
    artifact: &Path,
    expectation: &Expectation,
) -> Result<SigningInfo, VerifyError> {
    system_verifier().verify(artifact, expectation)
}

/// The production verifier.
pub struct SystemVerifier;

impl PlatformVerifier for SystemVerifier {
    fn verify(
        &self,
        artifact: &Path,
        expectation: &Expectation,
    ) -> Result<SigningInfo, VerifyError> {
        if !artifact.exists() {
            return Err(VerifyError::Io {
                path: artifact.display().to_string(),
                detail: "the artifact does not exist".to_string(),
            });
        }
        imp::verify(artifact, expectation)
    }
}

#[cfg(windows)]
mod imp {
    //! Windows Authenticode verification through `WinVerifyTrust`.
    //!
    //! The raw calls are isolated in three functions and every block has a `SAFETY` comment. The
    //! state data returned by a successful verify is always released with
    //! `WTD_STATEACTION_CLOSE` (see [`close_state`]), including on the failure paths.

    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    use windows_sys::Win32::Foundation::{HANDLE, HWND};
    use windows_sys::Win32::Security::Cryptography::{
        CERT_CONTEXT, CERT_NAME_SIMPLE_DISPLAY_TYPE, CERT_SHA256_HASH_PROP_ID,
        CertGetCertificateContextProperty, CertGetNameStringW,
    };
    use windows_sys::Win32::Security::WinTrust::{
        WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO,
        WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY,
        WTD_UI_NONE, WinVerifyTrust,
    };

    use super::{Expectation, SignatureKind, SigningInfo, VerifyError};

    /// `TRUST_E_NOSIGNATURE` — the file carries no signature.
    const TRUST_E_NOSIGNATURE: u32 = 0x800B_0100;

    /// The whole Windows check: chain + signer identity. The thumbprint is reported, never pinned.
    #[allow(unsafe_code)] // five FFI calls; every block below carries its own SAFETY comment
    pub(super) fn verify(
        artifact: &Path,
        expectation: &Expectation,
    ) -> Result<SigningInfo, VerifyError> {
        let path = artifact.to_path_buf();
        let wide: Vec<u16> = OsStr::new(&path)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        if wide.len() < 2 {
            return Err(VerifyError::Io {
                path: path.display().to_string(),
                detail: "empty path".to_string(),
            });
        }

        let mut file_info = WINTRUST_FILE_INFO {
            cbStruct: u32::try_from(std::mem::size_of::<WINTRUST_FILE_INFO>()).unwrap_or(0),
            pcwszFilePath: wide.as_ptr(),
            hFile: std::ptr::null_mut(),
            pgKnownSubject: std::ptr::null_mut(),
        };

        let mut trust_data = WINTRUST_DATA {
            cbStruct: u32::try_from(std::mem::size_of::<WINTRUST_DATA>()).unwrap_or(0),
            dwUIChoice: WTD_UI_NONE,
            fdwRevocationChecks: WTD_REVOKE_NONE,
            dwUnionChoice: WTD_CHOICE_FILE,
            dwStateAction: WTD_STATEACTION_VERIFY,
            Anonymous: WINTRUST_DATA_0 {
                pFile: &mut file_info,
            },
            ..WINTRUST_DATA::default()
        };

        let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        // SAFETY: `action` is a valid GUID for the lifetime of the call; `trust_data` is a
        // correctly-sized `WINTRUST_DATA` whose `pFile` points at a correctly-initialised
        // `WINTRUST_FILE_INFO` holding a NUL-terminated wide path. `hwnd` is the documented
        // "no parent window" null handle. On return the OS has filled `hWVTStateData`.
        let status = unsafe {
            WinVerifyTrust(
                std::ptr::null_mut::<std::ffi::c_void>() as HWND,
                &mut action,
                &mut trust_data as *mut WINTRUST_DATA as *mut std::ffi::c_void,
            )
        };
        let code = status as u32;
        if code != 0 {
            close_state(&mut trust_data, &mut action);
            if code == TRUST_E_NOSIGNATURE {
                return Err(VerifyError::NotSigned);
            }
            return Err(VerifyError::InvalidSignature {
                code,
                detail: format_win_status(code),
            });
        }

        let signer = read_signer(&trust_data);
        close_state(&mut trust_data, &mut action);

        let Some((publisher, thumbprint)) = signer else {
            return Err(VerifyError::InvalidSignature {
                code: 0,
                detail: "the signature verified but no signer certificate was returned".to_string(),
            });
        };

        if !expectation.publishers.is_empty()
            && !expectation
                .publishers
                .iter()
                .any(|expected| publisher_matches(expected, &publisher))
        {
            return Err(VerifyError::PublisherMismatch {
                expected: expectation.publishers.clone(),
                actual: publisher,
            });
        }

        Ok(SigningInfo {
            kind: SignatureKind::Authenticode,
            publisher: Some(publisher),
            certificate_sha256: Some(thumbprint),
            team_id: None,
            notarized: false,
        })
    }

    /// Read the signer certificate and thumbprint from the verified state data.
    ///
    /// Returns `None` when the provider chain is empty (a catalog-signed system file can verify
    /// without an embedded signer, in which case there is no publisher to check).
    #[allow(unsafe_code)]
    fn read_signer(trust_data: &WINTRUST_DATA) -> Option<(String, String)> {
        // SAFETY: `trust_data.hWVTStateData` is the state handle the successful `WinVerifyTrust`
        // call above returned; the documented accessor accepts it and returns a provider chain owned
        // by that state, which stays alive until `close_state`. The pointers are checked for null
        // before every dereference.
        unsafe {
            let provider = windows_sys::Win32::Security::WinTrust::WTHelperProvDataFromStateData(
                trust_data.hWVTStateData,
            );
            if provider.is_null() {
                return None;
            }
            let signers = (*provider).pasSigners;
            if signers.is_null() || (*provider).csSigners == 0 {
                return None;
            }
            let signer = *signers;
            if signer.pasCertChain.is_null() || signer.csCertChain == 0 {
                return None;
            }
            let cert = *signer.pasCertChain;
            let context: *const CERT_CONTEXT = cert.pCert;
            if context.is_null() {
                return None;
            }
            let publisher = cert_display_name(context)?;
            let thumbprint = cert_thumbprint(context)?;
            Some((publisher, thumbprint))
        }
    }

    /// The certificate's simple display name (subject CN).
    #[allow(unsafe_code)]
    fn cert_display_name(context: *const CERT_CONTEXT) -> Option<String> {
        // SAFETY: `context` points at a `CERT_CONTEXT` owned by the state data; the first call with
        // a null buffer returns the required character count, the second fills a buffer of that
        // length. The returned string is read only when the length is non-zero.
        unsafe {
            let length = CertGetNameStringW(
                context,
                CERT_NAME_SIMPLE_DISPLAY_TYPE,
                0,
                std::ptr::null(),
                std::ptr::null_mut(),
                0,
            );
            if length <= 1 {
                return None;
            }
            let mut buffer = vec![0u16; length as usize];
            let written = CertGetNameStringW(
                context,
                CERT_NAME_SIMPLE_DISPLAY_TYPE,
                0,
                std::ptr::null(),
                buffer.as_mut_ptr(),
                length,
            );
            if written <= 1 {
                return None;
            }
            buffer.truncate((written - 1) as usize);
            Some(String::from_utf16_lossy(&buffer))
        }
    }

    /// The certificate's SHA-256 thumbprint, lowercase hex.
    #[allow(unsafe_code)]
    fn cert_thumbprint(context: *const CERT_CONTEXT) -> Option<String> {
        // SAFETY: `context` is a live `CERT_CONTEXT`; the first property call with a null buffer
        // returns the required byte count, the second fills the exact-size buffer.
        unsafe {
            let mut length: u32 = 0;
            if CertGetCertificateContextProperty(
                context,
                CERT_SHA256_HASH_PROP_ID,
                std::ptr::null_mut(),
                &mut length,
            ) == 0
                || length == 0
            {
                return None;
            }
            let mut bytes = vec![0u8; length as usize];
            if CertGetCertificateContextProperty(
                context,
                CERT_SHA256_HASH_PROP_ID,
                bytes.as_mut_ptr() as *mut std::ffi::c_void,
                &mut length,
            ) == 0
            {
                return None;
            }
            bytes.truncate(length as usize);
            Some(hex_lower(&bytes))
        }
    }

    /// Release the state data a verify call allocated. Must be called once per successful call.
    #[allow(unsafe_code)]
    fn close_state(trust_data: &mut WINTRUST_DATA, action: &mut windows_sys::core::GUID) {
        trust_data.dwStateAction = WTD_STATEACTION_CLOSE;
        // SAFETY: the state handle belongs to this `WINTRUST_DATA`; closing is the documented
        // release path and its return code is intentionally ignored (there is nothing to recover).
        unsafe {
            let _ = WinVerifyTrust(
                std::ptr::null_mut::<std::ffi::c_void>() as HWND,
                action,
                trust_data as *mut WINTRUST_DATA as *mut std::ffi::c_void,
            );
        }
        trust_data.hWVTStateData = std::ptr::null_mut::<std::ffi::c_void>() as HANDLE;
    }

    /// A readable message for the common Authenticode status codes.
    fn format_win_status(code: u32) -> String {
        let text = match code {
            0x800B_0109 => "the certificate chain does not end in a trusted root",
            0x800B_010A => "the certificate chain is incomplete or invalid",
            0x800B_0111 => "the certificate is explicitly distrusted",
            0x8009_6010 => "the digest does not match the signed bytes",
            0x8009_2026 => "cryptographic security settings rejected the chain",
            0x800B_0100 => "the file is not signed",
            _ => "the platform rejected the signature",
        };
        text.to_string()
    }

    /// Compare the signer display name to an expected publisher: case-insensitive equality first,
    /// then a contains check so a certificate that uses a full distinguished name still matches the
    /// configured product publisher.
    fn publisher_matches(expected: &str, actual: &str) -> bool {
        let expected = expected.trim().to_lowercase();
        let actual = actual.trim().to_lowercase();
        if expected.is_empty() {
            return true;
        }
        actual == expected || actual.contains(&expected)
    }

    fn hex_lower(bytes: &[u8]) -> String {
        let mut text = String::with_capacity(bytes.len() * 2);
        for byte in bytes {
            text.push_str(&format!("{byte:02x}"));
        }
        text
    }
}

#[cfg(target_os = "macos")]
mod imp {
    //! macOS code-signature verification through `SecStaticCodeCheckValidity` plus Apple's own
    //! assessment tools for the notarization ticket (`stapler`, `spctl`).
    //!
    //! `SecStaticCodeCheckValidity` validates the chain, nested code, both architectures and (via the
    //! requirement string) the pinned Team ID. It does **not** validate the notarization ticket, which
    //! is why `xcrun stapler validate` and `spctl -a -vv --type execute` are required in addition.

    use std::path::Path;
    use std::process::Command;
    use std::str::FromStr;

    use core_foundation::url::CFURL;
    use security_framework::os::macos::code_signing::{Flags, SecRequirement, SecStaticCode};

    use super::{Expectation, SignatureKind, SigningInfo, VerifyError};

    #[allow(unsafe_code)] // five FFI calls; every block below carries its own SAFETY comment
    pub(super) fn verify(
        artifact: &Path,
        expectation: &Expectation,
    ) -> Result<SigningInfo, VerifyError> {
        let url = CFURL::from_path(artifact, true).ok_or_else(|| VerifyError::Io {
            path: artifact.display().to_string(),
            detail: "not a usable file URL".to_string(),
        })?;
        let code = SecStaticCode::from_path(&url, Flags::NONE).map_err(|error| {
            VerifyError::InvalidSignature {
                code: error.code() as u32,
                detail: format!("{error}"),
            }
        })?;

        let requirement_text = match expectation.team_id.as_deref() {
            Some(team) => format!(
                "anchor apple generic and certificate leaf[subject.OU] = \"{}\"",
                team.replace('"', "")
            ),
            None => "anchor apple generic".to_string(),
        };
        let requirement = SecRequirement::from_str(&requirement_text).map_err(|error| {
            VerifyError::InvalidSignature {
                code: error.code() as u32,
                detail: format!("cannot build the code requirement: {error}"),
            }
        })?;
        let flags = Flags::CHECK_ALL_ARCHITECTURES
            | Flags::CHECK_NESTED_CODE
            | Flags::CHECK_TRUSTED_ANCHORS
            | Flags::STRICT_VALIDATE;
        code.check_validity(flags, &requirement).map_err(|error| {
            VerifyError::InvalidSignature {
                code: error.code() as u32,
                detail: format!("{error}"),
            }
        })?;

        let team_id = codesign_team_id(artifact)?;
        if let Some(expected) = expectation.team_id.as_deref() {
            match team_id.as_deref() {
                Some(actual) if actual == expected => {}
                actual => {
                    return Err(VerifyError::TeamIdMismatch {
                        expected: expected.to_string(),
                        actual: actual.map(str::to_string),
                    });
                }
            }
        }

        let notarized = if expectation.require_notarization {
            validate_notarization(artifact)?
        } else {
            false
        };

        Ok(SigningInfo {
            kind: if team_id.is_some() {
                SignatureKind::DeveloperId
            } else {
                SignatureKind::AdHoc
            },
            publisher: team_id.clone(),
            certificate_sha256: None,
            team_id,
            notarized,
        })
    }

    /// `codesign -d --verbose=4` prints `TeamIdentifier=…` for a Developer ID signature.
    fn codesign_team_id(artifact: &Path) -> Result<Option<String>, VerifyError> {
        let output = Command::new("/usr/bin/codesign")
            .arg("-d")
            .arg("--verbose=4")
            .arg(artifact)
            .output()
            .map_err(|error| VerifyError::ToolUnavailable {
                tool: "codesign".to_string(),
                detail: error.to_string(),
            })?;
        let text = String::from_utf8_lossy(&output.stderr);
        Ok(text
            .lines()
            .find_map(|line| line.strip_prefix("TeamIdentifier="))
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty() && value != "not set"))
    }

    /// Require a valid stapled notarization ticket, then the Gatekeeper assessment verdict.
    fn validate_notarization(artifact: &Path) -> Result<bool, VerifyError> {
        let staple = Command::new("/usr/bin/xcrun")
            .args(["stapler", "validate", "-v"])
            .arg(artifact)
            .output()
            .map_err(|error| VerifyError::ToolUnavailable {
                tool: "stapler".to_string(),
                detail: error.to_string(),
            })?;
        if !staple.status.success() {
            return Err(VerifyError::NotNotarized {
                detail: String::from_utf8_lossy(&staple.stderr).trim().to_string(),
            });
        }
        let assess = Command::new("/usr/sbin/spctl")
            .args(["-a", "-vv", "--type", "execute"])
            .arg(artifact)
            .output()
            .map_err(|error| VerifyError::ToolUnavailable {
                tool: "spctl".to_string(),
                detail: error.to_string(),
            })?;
        if !assess.status.success() {
            return Err(VerifyError::NotNotarized {
                detail: String::from_utf8_lossy(&assess.stderr).trim().to_string(),
            });
        }
        Ok(true)
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod imp {
    //! Linux/other development hosts cannot validate either platform's signatures. Fail closed.

    use std::path::Path;

    use super::{Expectation, SigningInfo, VerifyError};

    pub(super) fn verify(
        _artifact: &Path,
        _expectation: &Expectation,
    ) -> Result<SigningInfo, VerifyError> {
        Err(VerifyError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{
        Expectation, PlatformVerifier, SignatureKind, SystemVerifier, VerifyError, system_verifier,
    };

    #[test]
    fn an_unsigned_file_is_rejected_as_not_signed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let artifact = dir.path().join("unsigned-installer.exe");
        std::fs::write(&artifact, b"not a signed executable").expect("write");
        let error = system_verifier()
            .verify(&artifact, &Expectation::default())
            .expect_err("an unsigned artifact must never verify");
        assert!(
            matches!(
                error,
                VerifyError::NotSigned | VerifyError::InvalidSignature { .. }
            ),
            "unexpected result: {error:?}"
        );
    }

    #[test]
    fn a_missing_artifact_is_an_io_error() {
        let error = verify_missing();
        assert!(matches!(error, VerifyError::Io { .. }), "{error:?}");
    }

    fn verify_missing() -> VerifyError {
        let dir = tempfile::tempdir().expect("tempdir");
        system_verifier()
            .verify(&dir.path().join("absent.exe"), &Expectation::default())
            .expect_err("a missing file must fail")
    }

    #[test]
    fn a_tampered_copy_of_a_signed_binary_is_rejected() {
        let Some(source) = signed_system_binary() else {
            return; // no signed system binary on this host; the unsigned tests still prove rejection
        };
        let dir = tempfile::tempdir().expect("tempdir");
        let copy = dir.path().join("tampered.exe");
        let mut bytes = std::fs::read(&source).expect("read system binary");
        // Flip a byte in the middle: Authenticode covers every section, so the digest must fail.
        let index = bytes.len() / 2;
        bytes[index] ^= 0xFF;
        std::fs::write(&copy, &bytes).expect("write tampered copy");
        let error = system_verifier()
            .verify(&copy, &Expectation::default())
            .expect_err("a tampered binary must not verify");
        assert!(
            matches!(
                error,
                VerifyError::InvalidSignature { .. } | VerifyError::NotSigned
            ),
            "unexpected result: {error:?}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_real_signed_system_binary_verifies_and_the_publisher_is_checked() {
        let Some(source) = signed_system_binary() else {
            return;
        };
        let info = SystemVerifier
            .verify(Path::new(&source), &Expectation::default())
            .expect("a signed Windows binary must verify");
        assert_eq!(info.kind, SignatureKind::Authenticode);
        let publisher = info.publisher.clone().expect("publisher");
        assert!(!publisher.is_empty());
        assert!(
            info.certificate_sha256
                .as_deref()
                .is_some_and(|hash| hash.len() == 64)
        );

        // A wrong expected publisher must be reported as a mismatch, not a success.
        let mismatch = SystemVerifier
            .verify(
                Path::new(&source),
                &Expectation::publisher("a publisher that does not exist"),
            )
            .expect_err("a publisher mismatch must fail");
        assert!(
            matches!(mismatch, VerifyError::PublisherMismatch { .. }),
            "{mismatch:?}"
        );
    }

    /// A real, embedded-Authenticode-signed binary on this Windows host (tests only read it).
    ///
    /// Microsoft's own System32 binaries are usually **catalog**-signed, which `WinVerifyTrust` with
    /// `WTD_CHOICE_FILE` correctly reports as no embedded signature — that is why the fixture is a
    /// third-party executable with an embedded Authenticode signature. CI runners always carry Node
    /// (setup-node) and Git for Windows.
    #[cfg(windows)]
    fn signed_system_binary() -> Option<String> {
        let candidates = [
            r"C:\Program Files\Git\cmd\git.exe",
            r"C:\Program Files\nodejs\node.exe",
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        ];
        candidates
            .iter()
            .find(|path| Path::new(path).is_file())
            .map(|path| (*path).to_string())
    }

    #[cfg(not(windows))]
    fn signed_system_binary() -> Option<String> {
        None
    }

    #[test]
    fn every_error_has_a_stable_update_code() {
        let cases = [
            (
                VerifyError::Unsupported,
                "update_platform_check_unsupported",
            ),
            (VerifyError::NotSigned, "update_platform_signature_missing"),
            (
                VerifyError::InvalidSignature {
                    code: 1,
                    detail: String::new(),
                },
                "update_platform_signature_invalid",
            ),
            (
                VerifyError::PublisherMismatch {
                    expected: vec!["a".to_string()],
                    actual: "b".to_string(),
                },
                "update_platform_publisher_mismatch",
            ),
            (
                VerifyError::NotNotarized {
                    detail: String::new(),
                },
                "update_notarization_missing",
            ),
        ];
        for (error, code) in cases {
            assert_eq!(error.code(), code);
        }
    }
}
