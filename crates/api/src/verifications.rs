//! Verification objects (schema revision 50).
//!
//! A verification is a durable record of explicit checks run against the current workspace, plus a
//! before/after digest for each path it covers. It is not a claim that the checks prove the change;
//! the verdict is only what the commands reported and whether the covered paths moved underneath
//! them.

use serde::{Deserialize, Serialize};

/// One command to run (argv only; no shell).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationCheckRequest {
    /// The check id (`test`, `build`, `clippy`, …).
    pub id: String,
    /// The argv. Never a shell string.
    pub argv: Vec<String>,
    /// The root-relative working directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// The timeout in seconds (default 900, capped 3600).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_s: Option<u64>,
}

/// `POST /v1/verifications`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationRequest {
    /// The trusted workspace.
    pub workspace: String,
    /// The paths the verification covers. Empty asks the engine to snapshot no paths.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    /// The checks to run, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<VerificationCheckRequest>,
}

/// One covered path's before/after facts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationPathView {
    /// Root-relative path.
    pub path: String,
    /// SHA-256 before the checks, when the file existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_digest: Option<String>,
    /// SHA-256 after the checks, when the file exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_digest: Option<String>,
    /// `unchanged` | `changed` | `created` | `deleted` | `unreadable`.
    pub state: String,
}

/// One check's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationCheckView {
    /// The caller's check id.
    pub id: String,
    /// The argv that ran.
    pub argv: Vec<String>,
    /// The working directory (root-relative; empty = root).
    pub cwd: String,
    /// `passed` | `failed` | `timeout` | `not_run`.
    pub status: String,
    /// The process exit code, when the process exited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// Wall-clock milliseconds.
    pub duration_ms: u64,
    /// SHA-256 of the captured stdout+stderr.
    pub output_sha256: String,
    /// The tail of the captured output (bounded).
    pub output_tail: String,
}

/// One durable verification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationView {
    /// `ver-…`.
    pub id: String,
    /// The workspace id.
    pub workspace: String,
    /// When it started.
    pub created_at: String,
    /// When it finished.
    pub finished_at: String,
    /// `passed` | `failed` | `unstable` | `not_run`.
    pub verdict: String,
    /// The covered paths and their before/after facts.
    pub paths: Vec<VerificationPathView>,
    /// The checks that ran (or were refused).
    pub checks: Vec<VerificationCheckView>,
    /// The linked receipt, when attached.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt: Option<String>,
    /// What this object does not prove.
    pub limitations: Vec<String>,
}

/// `GET /v1/verifications/{id}` and `POST /v1/verifications/{id}/attach`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationResponse {
    /// The verification.
    pub verification: VerificationView,
}

/// `GET /v1/verifications` query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationListQuery {
    /// Filter by workspace id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// Filter to verifications linked to this receipt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt: Option<String>,
    /// Page size (1..=200; default 50).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// `GET /v1/verifications`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationListResponse {
    /// Newest first.
    pub verifications: Vec<VerificationView>,
}

/// `POST /v1/verifications/{id}/attach`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationAttachRequest {
    /// The receipt id to link (the link is outside the receipt's signed bytes).
    pub receipt: String,
}
