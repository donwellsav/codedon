//! The library's typed failure surface.
//!
//! Every variant maps to one closed `/v1` error code (see [`crate::LibraryError::code`]); the
//! engine's HTTP layer owns the envelope, so this crate never mentions HTTP. The codes mirror the
//! contract revision 8 additions in `codedon-api`'s `ErrorCode`.

/// Why a library operation was refused.
#[derive(Debug, thiserror::Error)]
pub enum LibraryError {
    /// No library root is configured (the shipped build never guesses one).
    #[error("no library root is configured; set CODEDON_LIBRARY_ROOT or pick a library folder")]
    NotConfigured,
    /// The catalog's version or identity is not one this build knows.
    #[error("unsupported library data: {0}")]
    Unsupported(String),
    /// A required file is missing or unreadable.
    #[error("the library cannot be read: {0}")]
    Unreadable(String),
    /// The catalog digest changed under a running model (rebuilt mid-flight).
    #[error("the library changed under the app (digest {expected} → {actual}); reopen it")]
    Drifted {
        /// The digest the loaded model was built from.
        expected: String,
        /// The digest observed now.
        actual: String,
    },
    /// A record id is not shape-valid.
    #[error("invalid scrap id {0:?}")]
    InvalidScrapId(String),
    /// No record has that id.
    #[error("unknown scrap id {0:?}")]
    UnknownScrap(String),
    /// A record/payload path is invalid or escapes its root.
    #[error("invalid path: {0}")]
    InvalidPath(String),
    /// The requested payload file is binary (the text route refuses it).
    #[error("the payload file is binary; open it as a download")]
    BinaryFile,
    /// The requested payload file looks like a credential store.
    #[error("the payload file looks like a secret and is refused")]
    SecretFile,
    /// The payload file is over the text route's cap.
    #[error("the payload file is {size} bytes; the text route caps at {cap}")]
    PayloadTooLarge {
        /// The file size.
        size: u64,
        /// The route cap.
        cap: usize,
    },
    /// A batch asked for too many ids.
    #[error("too many ids: {requested} requested, at most {max} allowed")]
    TooManyIds {
        /// The requested count.
        requested: usize,
        /// The cap.
        max: usize,
    },
    /// The recorded licence does not permit copying.
    #[error("licence not permitted: {0}")]
    LicenceNotPermitted(String),
    /// A copy target is outside the caller's workspace.
    #[error("the copy target is outside the registered workspace: {0}")]
    TargetOutsideWorkspace(String),
    /// A write failed.
    #[error("the write failed: {0}")]
    WriteFailed(String),
    /// A verify run is already in progress.
    #[error("a verification run is already in progress")]
    VerifyInProgress,
    /// The PDF renderer is not compiled into this build.
    #[error("PDF rendering is not compiled into this build (feature `pdf`); HTML and Markdown are")]
    ReportPdfUnavailable,
    /// Rendering the report failed.
    #[error("the report failed to render: {0}")]
    ReportFailed(String),
    /// The scaffold/vend could not be assembled (a template token, a stage refusal, a pick).
    #[error("the scaffold failed: {0}")]
    ScaffoldFailed(String),
    /// A vendored manifest is not TOML this build can rewrite.
    #[error("the manifest cannot be rewritten: {0}")]
    ManifestInvalid(String),
}

impl LibraryError {
    /// The closed `/v1` error code for this failure.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotConfigured => "library_not_configured",
            Self::Unsupported(_) => "library_unsupported",
            Self::Unreadable(_) => "library_unreadable",
            Self::Drifted { .. } => "library_drifted",
            Self::InvalidScrapId(_) => "invalid_scrap_id",
            Self::UnknownScrap(_) => "unknown_scrap",
            Self::InvalidPath(_) => "invalid_path",
            Self::BinaryFile => "binary_file",
            Self::SecretFile => "secret_file",
            Self::PayloadTooLarge { .. } => "payload_too_large",
            Self::TooManyIds { .. } => "too_many_ids",
            Self::LicenceNotPermitted(_) => "licence_not_permitted",
            Self::TargetOutsideWorkspace(_) => "target_outside_workspace",
            Self::WriteFailed(_) => "internal",
            Self::VerifyInProgress => "verify_in_progress",
            Self::ReportPdfUnavailable => "report_pdf_unavailable",
            Self::ReportFailed(_) => "internal",
            Self::ScaffoldFailed(_) => "library_scaffold_failed",
            Self::ManifestInvalid(_) => "library_manifest_invalid",
        }
    }

    /// Additional detail fields for the envelope.
    #[must_use]
    pub fn details(&self) -> Vec<(&'static str, String)> {
        match self {
            Self::Drifted { expected, actual } => vec![
                ("expected_digest", expected.clone()),
                ("actual_digest", actual.clone()),
            ],
            Self::PayloadTooLarge { size, cap } => {
                vec![("size", size.to_string()), ("cap", cap.to_string())]
            }
            Self::TooManyIds { requested, max } => vec![
                ("requested", requested.to_string()),
                ("max", max.to_string()),
            ],
            Self::LicenceNotPermitted(reason) => vec![("reason", reason.clone())],
            Self::TargetOutsideWorkspace(path) => vec![("path", path.clone())],
            Self::InvalidPath(path) => vec![("path", path.clone())],
            Self::ScaffoldFailed(reason) | Self::ManifestInvalid(reason) => {
                vec![("reason", reason.clone())]
            }
            Self::Unsupported(detail) | Self::Unreadable(detail) => {
                vec![("detail", detail.clone())]
            }
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::LibraryError;

    #[test]
    fn every_variant_has_a_closed_code() {
        // The code set is the contract revision 8 additions; an empty or invented code is a bug.
        let known = [
            "library_not_configured",
            "library_unsupported",
            "library_unreadable",
            "library_drifted",
            "invalid_scrap_id",
            "unknown_scrap",
            "invalid_path",
            "binary_file",
            "secret_file",
            "payload_too_large",
            "too_many_ids",
            "licence_not_permitted",
            "target_outside_workspace",
            "verify_in_progress",
            "report_pdf_unavailable",
        ];
        let errors = [
            LibraryError::NotConfigured,
            LibraryError::Unsupported("v".to_string()),
            LibraryError::Unreadable("x".to_string()),
            LibraryError::Drifted {
                expected: "a".to_string(),
                actual: "b".to_string(),
            },
            LibraryError::InvalidScrapId("X".to_string()),
            LibraryError::UnknownScrap("nope".to_string()),
            LibraryError::InvalidPath("..".to_string()),
            LibraryError::BinaryFile,
            LibraryError::SecretFile,
            LibraryError::PayloadTooLarge { size: 1, cap: 2 },
            LibraryError::TooManyIds {
                requested: 25,
                max: 24,
            },
            LibraryError::LicenceNotPermitted("NOASSERTION".to_string()),
            LibraryError::TargetOutsideWorkspace("C:/elsewhere".to_string()),
            LibraryError::VerifyInProgress,
            LibraryError::ReportPdfUnavailable,
        ];
        for error in &errors {
            assert!(
                known.contains(&error.code()),
                "unexpected code {}",
                error.code()
            );
        }
        assert_eq!(errors.len(), known.len());
    }
}
