//! Receipt routes (schema revision 9, phase B2).
//!
//! The receipt/1 and receipt/2 documents themselves are owned by `codedon-receipt` and travel as
//! **opaque JSON** (`receipt`, `view`, `derived`); the contract crate never redefines the evidence
//! model, so the two cannot drift. The typed views here are the ones the list/detail UI sorts,
//! filters and renders; every value in them is computed by the engine.

use serde::{Deserialize, Serialize};

use codedon_model::{ReceiptId, ReceiptVerdict};

/// One receipt list row (the old list capture's row model).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptSummary {
    /// The receipt id (`rcpt_…`).
    pub id: ReceiptId,
    /// The derived verdict (the engine's, never the client's).
    pub verdict: ReceiptVerdict,
    /// The schema the stored document uses (`codedon.dev/receipt/1` | `/2`).
    pub schema: String,
    /// True for a receipt/1 document (the UI must show the "pre-v2" note).
    pub pre_v2: bool,
    /// The task intent, one line.
    pub intent: String,
    /// The claim outcome, one line.
    pub claim: String,
    /// The claim kind (`behaviour`, `build`, …).
    pub claim_kind: String,
    /// When the receipt was created.
    pub created_at: String,
    /// When the receipt was sealed, from the recorded seal (never a file mtime).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sealed_at: Option<String>,
    /// The workspace id, when the receipt records one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    /// The workspace display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_name: Option<String>,
    /// The commit the receipt is bound to (`worktree` when none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// The counted evidence records.
    pub evidence_count: u64,
    /// The counted coverage facts.
    pub coverage: ReceiptCoverageView,
    /// The signature facts (profile + validity/trust as computed, not as claimed).
    pub signing: ReceiptSigningView,
    /// The git-notes attachment facts.
    pub attachment: ReceiptAttachmentView,
    /// The re-check facts, when one has run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recheck: Option<ReceiptRecheckSummary>,
    /// True when the seal matches the derivation.
    pub matches_stored: bool,
    /// The accepted gate (verified + current re-check).
    pub accepted: bool,
}

/// The counted coverage facts (`passed/required`, never a percentage).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptCoverageView {
    /// Required check ids.
    pub required: u64,
    /// Check ids that ran.
    pub run: u64,
    /// Check ids that passed.
    pub passed: u64,
    /// Check ids that failed.
    pub failed: u64,
    /// Required checks that did not run.
    pub not_run: u64,
    /// `full` | `partial` | `none`.
    pub grade: String,
}

/// The signature facts, computed live by the engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptSigningView {
    /// `unsigned` | `minisign`.
    pub profile: String,
    /// True when a signature is present.
    pub signed: bool,
    /// The signing key id, when signed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
    /// `unsigned` | `valid` | `invalid` | `unverifiable` (computed, never the author's claim).
    pub state: String,
    /// Whether the local trust store trusts the key (`null` when not looked up).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trusted: Option<bool>,
}

/// The git-notes attachment facts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptAttachmentView {
    /// True when an attachment record exists for the receipt.
    pub attached: bool,
    /// The notes ref (`refs/notes/receipts`).
    pub ref_name: String,
    /// The commit the note is attached to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_oid: Option<String>,
    /// SHA-256 of the JSONL line that carries the attachment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note_line_sha256: Option<String>,
    /// When it was attached.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attached_at: Option<String>,
    /// `none` | `attached` | `stale` | `orphaned` (computed against the current receipt bytes).
    pub state: String,
}

/// The re-check summary a list row shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptRecheckSummary {
    /// `current` | `drifted` | `unavailable`.
    pub state: String,
    /// When the re-check ran.
    pub checked_at: String,
    /// The number of drifted paths.
    pub drifted_paths: u64,
}

/// `GET /v1/receipts` query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptListQuery {
    /// Filter by verdict (`verified`, `partial`, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// Filter by workspace id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// Free-text filter over claim/intent/commit prefix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search: Option<String>,
    /// Page size (1..=200; default 50).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// Opaque cursor (the created_at + id of the last row).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

/// `GET /v1/receipts`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptListResponse {
    /// The receipts, newest first.
    pub receipts: Vec<ReceiptSummary>,
    /// How many store files could not be read as receipts (counted, never painted).
    pub unreadable: u64,
    /// The next page cursor, when one exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    /// The real counts per filter chip (server-computed).
    pub counts: ReceiptCounts,
}

/// The filter-chip counts (each one a real count from the response set).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptCounts {
    /// Every receipt in the store.
    pub all: u64,
    /// `verified` receipts.
    pub verified: u64,
    /// `partial` receipts.
    pub partial: u64,
    /// `unverified` receipts.
    pub unverified: u64,
    /// `contradicted` receipts.
    pub contradicted: u64,
    /// `unassessable` receipts.
    pub unassessable: u64,
    /// Drafts (no evidence collected yet).
    pub draft: u64,
}

/// `POST /v1/receipts` — dispatch: capture the subject and derive a draft receipt.
///
/// The engine captures the workspace subject (git state + file-manifest digest), the pinned-suite
/// baseline and — when a settled turn is named — the T4 turn evidence. It does **not** run the
/// checks: that is [`ReceiptCollectRequest`], an explicit action with an argv preview.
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
    /// The check plan to store on the receipt (the Not-verified rows' actionable data).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<ReceiptCheckRequest>,
    /// A previous receipt this one re-runs (`links.previous_receipt`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_receipt: Option<ReceiptId>,
    /// Capture the baseline suite pin (default true).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<bool>,
}

/// The claim the caller states (the engine never invents it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptClaimRequest {
    /// The outcome claimed, in prose (prose is the claim, never evidence).
    pub outcome: String,
    /// The claim kind (`behaviour`, `regression`, `build`, `security`, …).
    pub kind: String,
    /// The condition under which the claim is true.
    pub truth_condition: String,
    /// What the change does.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub does: Vec<String>,
    /// What the change explicitly does not do.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub does_not: Vec<String>,
    /// The checks the claim requires, by check id (`test`, `build`, …).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_checks: Vec<String>,
}

/// One planned check (the collect argv preview and the Not-verified row data).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptCheckRequest {
    /// The check id (`test`, `build`, `clippy`, …).
    pub id: String,
    /// The argv to run (no shell). Required for a runnable check.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub argv: Vec<String>,
    /// The root-relative working directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// The timeout in seconds (default 900, capped 3600).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_s: Option<u64>,
    /// The output format (`cargo-text`, `raw`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// True when the claim requires the check (default true).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required: Option<bool>,
    /// Why the check exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// What would verify it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub what_would_verify: Option<String>,
    /// Expected duration, in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimate_s: Option<u64>,
}

/// The receipt document view returned by get/create/collect/recheck.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptDocumentView {
    /// The stored document, verbatim (opaque JSON: the crate owns the schema).
    pub document: serde_json::Value,
    /// The receipt/2 view (a v1 document is upcast for display; see `pre_v2`).
    pub view: serde_json::Value,
    /// The re-derived verdict in the receipt/2 shape.
    pub derived: serde_json::Value,
    /// The schema of the stored document.
    pub schema: String,
    /// True for a receipt/1 document.
    pub pre_v2: bool,
    /// SHA-256 of the stored verdict in its own schema.
    pub stored_verdict_digest: String,
    /// SHA-256 of the derivation in its own schema.
    pub derived_verdict_digest: String,
    /// True when the stored verdict equals the derivation.
    pub matches_stored: bool,
    /// The acceptance gate (verified + current re-check), with the reason it is not accepted.
    pub acceptance: ReceiptAcceptanceView,
    /// The signature facts.
    pub signing: ReceiptSigningView,
    /// The attachments for this receipt.
    pub attachments: Vec<ReceiptAttachmentView>,
    /// Every limitation string the receipt and the engine carry.
    pub limitations: Vec<String>,
    /// Verification objects linked to this receipt (outside the signed receipt bytes).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub linked_verifications: Vec<crate::verifications::VerificationView>,
}

/// The acceptance gate, rendered as separate facts (recorded / re-derived / re-checked).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptAcceptanceView {
    /// The derived state.
    pub state: ReceiptVerdict,
    /// True only for `verified` with a current re-check.
    pub accepted: bool,
    /// True when the seal matches the derivation.
    pub seal_matches: bool,
    /// True when a re-check exists.
    pub rechecked: bool,
    /// True when the existing re-check is current.
    pub recheck_current: bool,
    /// The closed reason codes that block acceptance.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_by: Vec<String>,
    /// One sentence for the UI.
    pub detail: String,
}

/// `GET /v1/receipts/{id}` and most mutation responses.
pub use ReceiptDocumentView as ReceiptGetResponse;

/// `POST /v1/receipts/{id}/collect`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptCollectRequest {
    /// The checks to run. Empty means "the plan stored on the receipt".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<ReceiptCheckRequest>,
    /// Imported evidence records (CI, terminal session, computer-use bundle, workflow step) as
    /// opaque JSON.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub import: Vec<serde_json::Value>,
    /// Run only these check ids (empty = all runnable planned checks).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub only: Vec<String>,
}

/// One check result in the collect response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptCheckResultView {
    /// The check id.
    pub check_id: String,
    /// The argv that ran.
    pub argv: Vec<String>,
    /// `passed` | `failed` | `errored` | `not_run` | `unavailable`.
    pub status: String,
    /// The exit code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
    /// Duration in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// SHA-256 of stdout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdout_sha256: Option<String>,
    /// True when the collector truncated the output.
    pub output_truncated: bool,
    /// When the evidence was captured.
    pub captured_at: String,
    /// A sentence the UI shows when the check did not run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// `POST /v1/receipts/{id}/collect`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptCollectResponse {
    /// The receipt after collection.
    pub receipt: ReceiptDocumentView,
    /// The per-check results, in run order.
    pub checks: Vec<ReceiptCheckResultView>,
    /// The derived state after collection.
    pub state: ReceiptVerdict,
    /// The recorded seal time, when the receipt sealed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sealed_at: Option<String>,
}

/// `POST /v1/receipts/{id}/recheck` (empty body).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptRecheckRequest {}

/// The re-check facts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptRecheckView {
    /// When the re-check ran.
    pub checked_at: String,
    /// Whether the workspace root could be read.
    pub root_available: bool,
    /// Whether the artefact matched (`null` when it could not be computed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_match: Option<bool>,
    /// Whether the pinned suite matched (`null` when no suite was pinned).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suite_match: Option<bool>,
    /// `present` | `missing` | `orphaned` | `not_git` | `unknown`.
    pub commit_state: String,
    /// The signature state.
    pub signature: ReceiptSigningView,
    /// The drifted paths.
    pub drift: ReceiptDriftView,
    /// True when the world still matches.
    pub current: bool,
    /// The closed reason codes the re-check reports.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<String>,
}

/// The drifted paths.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptDriftView {
    /// Paths whose bytes changed.
    pub changed: Vec<String>,
    /// Paths that appeared.
    pub added: Vec<String>,
    /// Paths that disappeared.
    pub removed: Vec<String>,
}

/// `POST /v1/receipts/{id}/recheck`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptRecheckResponse {
    /// The re-check facts.
    pub recheck: ReceiptRecheckView,
    /// The receipt after the re-check (the recheck block is stored; the seal is not).
    pub receipt: ReceiptDocumentView,
}

/// `POST /v1/receipts/{id}/verify` — the three facts (recorded, re-derived, re-checked).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptVerifyRequest {
    /// Re-hash the workspace/suite/commit as part of verify (default false).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub recheck: bool,
}

/// `POST /v1/receipts/{id}/verify`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptVerifyResponse {
    /// The derived state.
    pub state: ReceiptVerdict,
    /// True when the stored verdict matched the derivation (the second fact).
    pub matches_stored: bool,
    /// The stored-verdict digest.
    pub stored_verdict_digest: String,
    /// The derived-verdict digest.
    pub derived_verdict_digest: String,
    /// The signature block facts (the recorded fact's signature).
    pub signing: ReceiptSigningView,
    /// The re-check facts, when one ran or was already recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recheck: Option<ReceiptRecheckView>,
    /// The acceptance gate.
    pub acceptance: ReceiptAcceptanceView,
    /// The derived reason codes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<String>,
    /// The mismatch detail, when the seal does not match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mismatch: Option<String>,
}

/// `POST /v1/receipts/{id}/export`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptExportRequest {
    /// Also sign the DSSE envelope with this key id (the key store, never a key path).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
    /// Include a re-check in the exported facts (default false).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub recheck: bool,
}

/// `POST /v1/receipts/{id}/export` — in-toto Statement v1, DSSE and SVR (no VSA).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptExportResponse {
    /// The in-toto Statement v1.
    pub statement: serde_json::Value,
    /// The DSSE envelope (signed only when a key was selected; `signed` says which).
    pub dsse: serde_json::Value,
    /// The in-toto SVR v0.2 statement (emitted for every state).
    pub svr: serde_json::Value,
    /// The predicate URI the statement uses (v1 or v2, from the document's schema).
    pub predicate_type: String,
    /// True when the DSSE envelope carries a signature.
    pub signed: bool,
    /// The signing key id, when signed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
    /// A limitation sentence the UI shows with the export.
    pub limitation: String,
}

/// `POST /v1/receipts/{id}/sign`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptSignRequest {
    /// The key id from the engine's key store (never a file path: D6).
    pub key_id: String,
}

/// `POST /v1/receipts/{id}/sign`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptSignResponse {
    /// The new signing block.
    pub signing: serde_json::Value,
    /// True when the engine proved its own signature (not the verdict).
    pub signature_valid: bool,
    /// Whether the key is trusted in the local TOFU store.
    pub key_trusted: bool,
    /// The receipt after signing.
    pub receipt: ReceiptDocumentView,
}

/// One signing key in the local TOFU store (public half only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptKeyView {
    /// The key id (hex keynum).
    pub key_id: String,
    /// The minisign public key (base64).
    pub public_key: String,
    /// A human label.
    pub label: String,
    /// True after an explicit trust action (never auto-trusted).
    pub trusted: bool,
    /// When the key was added.
    pub created_at: String,
    /// When it was last used to sign.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_signed_at: Option<String>,
}

/// `GET /v1/receipts/keys`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptKeysResponse {
    /// The keys, newest first.
    pub keys: Vec<ReceiptKeyView>,
}

/// `POST /v1/receipts/keys`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptKeyGenerateRequest {
    /// A label for the key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// `POST /v1/receipts/keys` / `POST /v1/receipts/keys/{id}/trust`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptKeyResponse {
    /// The key.
    pub key: ReceiptKeyView,
}

/// `POST /v1/receipts/keys/{id}/trust`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptKeyTrustRequest {
    /// True to trust (after comparing the fingerprint out of band), false to stop trusting.
    pub trusted: bool,
}

/// One git-notes attachment record for a receipt (the JSONL line, parsed).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptAttachmentRecordView {
    /// The receipt id.
    pub receipt_id: String,
    /// SHA-256 of the stored receipt bytes when it was attached.
    pub receipt_sha256: String,
    /// The verdict at attach time.
    pub verdict: ReceiptVerdict,
    /// The claim kind.
    pub claim_kind: String,
    /// When the receipt was created.
    pub created_at: String,
    /// The commit the note annotates.
    pub commit: String,
    /// The signed key id, when the receipt was signed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
    /// The `refs/notes/receipts` note line's SHA-256.
    pub note_line_sha256: String,
    /// When it was attached.
    pub attached_at: String,
    /// True when the inline receipt body is present (≤256 KiB attachments inline the document).
    pub inline: bool,
}

/// `GET /v1/receipts/{id}/attachments`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptAttachmentsResponse {
    /// The attachments on that commit (an empty list is a real answer).
    pub attachments: Vec<ReceiptAttachmentRecordView>,
    /// The repo root, when the receipt's workspace is a git work tree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_root: Option<String>,
    /// The notes ref.
    pub ref_name: String,
    /// The notes-head signature state (`unsigned` | `valid` | `unverifiable`), best-effort.
    pub notes_head_signature: String,
    /// A caution sentence: the durable proof is the receipt's own signature.
    pub limitation: String,
}

/// `POST /v1/receipts/{id}/attachments`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptAttachRequest {
    /// Attach to this commit instead of the receipt's subject commit (must equal it or be a re-run).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
}

/// `POST /v1/receipts/{id}/attachments`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptAttachResponse {
    /// The new attachment record.
    pub attachment: ReceiptAttachmentRecordView,
    /// The attachment facts after the write.
    pub state: ReceiptAttachmentView,
    /// True when a second read-back confirmed the line is present (lost-update detection).
    pub confirmed: bool,
    /// False: attaching never pushes (the push is its own explicit action).
    pub pushed: bool,
}

/// `GET /v1/receipts/notes` and `POST /v1/receipts/notes/{fetch,push}` query: the workspace whose
/// repository the notes ref belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptNotesQuery {
    /// The workspace id.
    pub workspace: String,
}

/// `GET /v1/receipts/notes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptNotesStatusResponse {
    /// The repository root, when the engine has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_root: Option<String>,
    /// The notes ref.
    pub ref_name: String,
    /// True when git is available and the workspace is a work tree.
    pub available: bool,
    /// True when a `refs/notes/receipts` ref exists locally.
    pub has_notes_ref: bool,
    /// How many notes the ref carries.
    pub notes: u64,
    /// The refspec to fetch receipts from a remote.
    pub fetch_refspec: String,
    /// True when the remote fetch config already includes the notes ref.
    pub fetch_configured: bool,
    /// The notes-head signature state (`unsigned` | `valid` | `unverifiable`).
    pub head_signature: String,
    /// A sentence for the UI (portability/limitations).
    pub limitation: String,
}

/// `POST /v1/receipts/notes/fetch` and `POST /v1/receipts/notes/push`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptNotesActionResponse {
    /// What the action did, one sentence.
    pub detail: String,
    /// The notes status after the action.
    pub notes: ReceiptNotesStatusResponse,
}

/// `POST /v1/receipts/{id}/delete` is a DELETE; its response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptDeleteResponse {
    /// The deleted id.
    pub id: ReceiptId,
    /// The deletion event was appended to the receipt index.
    pub index_recorded: bool,
}

#[cfg(test)]
mod tests {
    use super::{ReceiptCoverageView, ReceiptListResponse, ReceiptSummary};
    use codedon_model::{ReceiptId, ReceiptVerdict};

    #[test]
    fn a_summary_round_trips() {
        let summary = ReceiptSummary {
            id: ReceiptId::parse("rcpt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("id"),
            verdict: ReceiptVerdict::Partial,
            schema: "codedon.dev/receipt/2".to_string(),
            pre_v2: false,
            intent: "fix the header split".to_string(),
            claim: "the header split is fixed".to_string(),
            claim_kind: "behaviour".to_string(),
            created_at: "2026-12-02T11:41:42.000Z".to_string(),
            sealed_at: None,
            workspace_id: Some("ws_1".to_string()),
            workspace_name: Some("proj".to_string()),
            commit: Some("d".repeat(40)),
            evidence_count: 2,
            coverage: ReceiptCoverageView {
                required: 2,
                run: 2,
                passed: 1,
                failed: 0,
                not_run: 0,
                grade: "partial".to_string(),
            },
            signing: super::ReceiptSigningView {
                profile: "unsigned".to_string(),
                signed: false,
                key_id: None,
                state: "unsigned".to_string(),
                trusted: None,
            },
            attachment: super::ReceiptAttachmentView {
                attached: false,
                ref_name: "refs/notes/receipts".to_string(),
                commit_oid: None,
                note_line_sha256: None,
                attached_at: None,
                state: "none".to_string(),
            },
            recheck: None,
            matches_stored: true,
            accepted: false,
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
        let claim: super::ReceiptClaimRequest =
            serde_json::from_str(r#"{"outcome":"x","kind":"behaviour","truth_condition":"y"}"#)
                .expect("parse");
        assert!(claim.required_checks.is_empty());
        assert!(claim.does.is_empty());
    }

    #[test]
    fn the_list_response_carries_real_counts() {
        let response = ReceiptListResponse {
            receipts: Vec::new(),
            unreadable: 0,
            next_cursor: None,
            counts: super::ReceiptCounts::default(),
        };
        let json = serde_json::to_string(&response).expect("json");
        assert!(json.contains("\"unreadable\":0"));
    }
}
