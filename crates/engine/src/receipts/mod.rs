//! The engine's receipt lifecycle: receipt/1 + receipt/2 documents, dispatch/collect, re-check,
//! git-notes attachment, the signing key store, the append-only lifecycle index and the wire views.
//!
//! # Files
//!
//! - `<data-dir>/receipts/<rcpt…>.json` — one document per receipt (the truth; architecture §8.6 S2).
//! - `<data-dir>/receipts/index.jsonl` — append-only lifecycle events (`created`, `collect_started`,
//!   `collect_finished`, `sealed`, `reveified`, `signed`, `attached`, `exported`, `deleted`,
//!   `collect_interrupted`). Startup reconciliation reads it to mark interrupted collects.
//! - `<data-dir>/receipts/keys/` — the local TOFU key store (see [`keys`]).
//!
//! The SQLite `receipts_index` row remains a query projection; the files are the truth and every
//! list/get re-reads them, so a copied-in receipt is visible and a malformed file is counted, never
//! painted.
//!
//! # Three facts, three fields
//!
//! [`ReceiptDocumentView::acceptance`] is the UI gate; it never merges the recorded seal, the
//! re-derived verdict and the re-checked world. A signature is verified for the *facts* and never
//! changes the state.

pub mod collect;
pub mod git;
pub mod keys;
pub mod subject;

use std::path::PathBuf;
use std::sync::Arc;

use codedon_agents::evidence::TurnEvidence;
use codedon_api::{
    ErrorCode, ReceiptAcceptanceView, ReceiptAttachRequest, ReceiptAttachResponse,
    ReceiptAttachmentRecordView, ReceiptAttachmentView, ReceiptAttachmentsResponse,
    ReceiptCheckRequest, ReceiptCheckResultView, ReceiptCollectRequest, ReceiptCollectResponse,
    ReceiptCounts, ReceiptCoverageView, ReceiptCreateRequest, ReceiptDeleteResponse,
    ReceiptDocumentView, ReceiptDriftView, ReceiptExportRequest, ReceiptExportResponse,
    ReceiptKeyView, ReceiptKeysResponse, ReceiptListQuery, ReceiptListResponse,
    ReceiptNotesActionResponse, ReceiptNotesStatusResponse, ReceiptRecheckView, ReceiptSignRequest,
    ReceiptSignResponse, ReceiptSigningView, ReceiptSummary, ReceiptVerifyRequest,
    ReceiptVerifyResponse,
};
use codedon_model::{AbsolutePath, ReceiptId, Workspace, WorkspaceId};
use codedon_receipt::document::{ReceiptDocument, SchemaError};
use codedon_receipt::model::{
    AdmissibilityFacts, CheckSpec, Claim, ClaimKind, Collection, CollectionState, CommitState,
    Evidence, EvidenceKind, EvidenceStatus, EvidenceTier, Producer, ProducerRole, Provenance,
    Receipt, Recheck, Seal, SignatureStatus, Task, Tool, WorkspaceRef,
};
use codedon_receipt::recheck::{self, Observation};
use codedon_receipt::sign;
use codedon_receipt::verdict;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::Digest as _;

use self::keys::KeyStore;

/// The most bytes a receipt document may occupy (read and write).
pub const MAX_RECEIPT_BYTES: usize = 8 * 1024 * 1024;
/// The most bytes an inline git-note attachment carries.
pub const MAX_INLINE_NOTE_BYTES: usize = 256 * 1024;
/// The most receipts a list page returns.
pub const MAX_LIST_LIMIT: u32 = 200;
/// The default list page size.
pub const DEFAULT_LIST_LIMIT: u32 = 50;
/// The receipt-index event schema.
pub const INDEX_SCHEMA: &str = "codedon.dev/receipt-index/1";
/// The repo-note JSONL schema.
pub const NOTE_SCHEMA: &str = "codedon.dev/repo-note/1";

/// Why a receipt operation failed (mapped to the closed wire vocabulary by the route layer).
#[derive(Debug)]
pub enum ReceiptStoreError {
    /// No receipt with that id (or it does not parse).
    NotFound {
        /// The id.
        id: String,
    },
    /// The document is malformed for the operation.
    Malformed(String),
    /// The stored verdict does not match the re-derived one.
    Mismatch(String),
    /// The receipt is sealed and the operation would rewrite it.
    Sealed(String),
    /// The document's schema is unknown to this build.
    SchemaUnsupported(String),
    /// The receipt is larger than the store cap.
    TooLarge(String),
    /// The workspace subject has too many files.
    SubjectTooLarge(String),
    /// A key operation failed.
    Key(String),
    /// The signature does not verify.
    SignatureInvalid(String),
    /// The signing key is not trusted for this operation.
    SignatureUntrusted(String),
    /// The re-check could not read the world.
    RecheckUnavailable(String),
    /// Git notes are unavailable for this workspace.
    NotesUnavailable(String),
    /// Another writer moved the notes ref (retry fetch+merge+push).
    NotesConflict(String),
    /// The commit does not exist.
    CommitNotFound(String),
    /// A collected check could not be represented.
    CollectFailed(String),
    /// A collected check timed out.
    CollectTimeout(String),
    /// The same evidence id was collected twice.
    EvidenceDuplicate(String),
    /// A filesystem/IO failure.
    Io(String),
    /// A receipt/2 validation failure.
    Invalid(String),
}

impl ReceiptStoreError {
    /// The closed wire code this failure maps to.
    #[must_use]
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::NotFound { .. } => ErrorCode::ReceiptNotFound,
            Self::Malformed(_) => ErrorCode::ReceiptMalformed,
            Self::Mismatch(_) => ErrorCode::ReceiptVerdictMismatch,
            Self::Sealed(_) => ErrorCode::ReceiptSealed,
            Self::SchemaUnsupported(_) => ErrorCode::ReceiptSchemaUnsupported,
            Self::TooLarge(_) => ErrorCode::ReceiptTooLarge,
            Self::SubjectTooLarge(_) => ErrorCode::ReceiptSubjectTooLarge,
            Self::Key(_) => ErrorCode::ReceiptKeyUnavailable,
            Self::SignatureInvalid(_) => ErrorCode::ReceiptSignatureInvalid,
            Self::SignatureUntrusted(_) => ErrorCode::ReceiptSignatureUntrusted,
            Self::RecheckUnavailable(_) => ErrorCode::ReceiptArtifactDrifted,
            Self::NotesUnavailable(_) => ErrorCode::ReceiptNotesUnavailable,
            Self::NotesConflict(_) => ErrorCode::ReceiptNotesConflict,
            Self::CommitNotFound(_) => ErrorCode::ReceiptCommitNotFound,
            Self::CollectFailed(_) => ErrorCode::ReceiptCollectFailed,
            Self::CollectTimeout(_) => ErrorCode::ReceiptCollectTimeout,
            Self::EvidenceDuplicate(_) => ErrorCode::ReceiptEvidenceDuplicate,
            Self::Io(_) => ErrorCode::Internal,
            Self::Invalid(_) => ErrorCode::ReceiptMalformed,
        }
    }

    /// A sentence safe to show.
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::NotFound { id } => format!("no receipt `{id}`"),
            Self::Malformed(message)
            | Self::Mismatch(message)
            | Self::Sealed(message)
            | Self::SchemaUnsupported(message)
            | Self::TooLarge(message)
            | Self::SubjectTooLarge(message)
            | Self::Key(message)
            | Self::SignatureInvalid(message)
            | Self::SignatureUntrusted(message)
            | Self::RecheckUnavailable(message)
            | Self::NotesUnavailable(message)
            | Self::NotesConflict(message)
            | Self::CommitNotFound(message)
            | Self::CollectFailed(message)
            | Self::CollectTimeout(message)
            | Self::EvidenceDuplicate(message)
            | Self::Io(message)
            | Self::Invalid(message) => message.clone(),
        }
    }
}

fn malformed(context: &str, error: impl std::fmt::Display) -> ReceiptStoreError {
    ReceiptStoreError::Malformed(format!("{context}: {error}"))
}

/// One append-only lifecycle event (`receipts/index.jsonl`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceiptIndexEvent {
    /// The event schema.
    pub schema: String,
    /// When it happened.
    pub at: String,
    /// The receipt id.
    pub id: String,
    /// The operation.
    pub op: String,
    /// The verdict at the time, when one existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<String>,
    /// The commit, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// Extra detail (a check id, a note digest, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// The recorded facts of a sealed receipt (the workflow executor records these in the run).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedReceipt {
    /// The receipt id.
    pub id: ReceiptId,
    /// When the seal was recorded (RFC 3339).
    pub sealed_at: String,
    /// Who recorded it (`codedon` for the engine).
    pub sealed_by: Option<String>,
    /// SHA-256 of the stored receipt document bytes.
    pub sealed_digest: String,
    /// The derived verdict state (`verified`, `partial`, `unverified`, `contradicted`,
    /// `unassessable`).
    pub verdict: String,
    /// The evidence records the seal covered.
    pub evidence: usize,
    /// True when the receipt was already sealed (a replayed step returned the same facts).
    pub idempotent: bool,
}

/// What a collect call is allowed to run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CollectMode {
    /// The HTTP collect: the requested/stored/detected check plan plus imported evidence.
    PlannedChecks,
    /// Imported evidence only (the workflow seal's auto-collected run steps). `clear_plan` drops a
    /// check plan the store auto-detected when it created the draft.
    ImportsOnly { clear_plan: bool },
}

/// The engine's receipt store.
pub struct ReceiptStore {
    root: PathBuf,
    keys: KeyStore,
    writer: Option<codedon_storage::WriteHandle>,
}

impl std::fmt::Debug for ReceiptStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ReceiptStore")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

impl ReceiptStore {
    /// `<data-dir>/receipts` plus the key store.
    #[must_use]
    pub fn new(
        data_dir: &codedon_model::AbsolutePath,
        writer: Option<codedon_storage::WriteHandle>,
    ) -> Arc<Self> {
        let root = PathBuf::from(data_dir.as_str()).join("receipts");
        let keys = KeyStore::new(&root);
        Arc::new(Self { root, keys, writer })
    }

    /// The receipt file path.
    #[must_use]
    pub fn path_for(&self, id: &ReceiptId) -> PathBuf {
        self.root.join(format!("{}.json", id.as_str()))
    }

    /// The key store.
    #[must_use]
    pub fn keys(&self) -> &KeyStore {
        &self.keys
    }

    fn index_path(&self) -> PathBuf {
        self.root.join("index.jsonl")
    }

    async fn append_index(&self, event: ReceiptIndexEvent) {
        if tokio::fs::create_dir_all(&self.root).await.is_err() {
            return;
        }
        let Ok(mut line) = serde_json::to_vec(&event) else {
            return;
        };
        line.push(b'\n');
        use tokio::io::AsyncWriteExt as _;
        match tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.index_path())
            .await
        {
            Ok(mut file) => {
                if file.write_all(&line).await.is_err() {
                    tracing::warn!(receipt = %event.id, op = %event.op, "receipts.index_append_failed");
                } else if file.flush().await.is_err() {
                    tracing::warn!(receipt = %event.id, op = %event.op, "receipts.index_flush_failed");
                }
            }
            Err(error) => {
                tracing::warn!(receipt = %event.id, op = %event.op, error = %error, "receipts.index_open_failed");
            }
        }
    }

    fn event(&self, receipt: &Receipt, op: &str, detail: Option<String>) -> ReceiptIndexEvent {
        ReceiptIndexEvent {
            schema: INDEX_SCHEMA.to_string(),
            at: codedon_agents::clock::now().format(),
            id: receipt.id.as_str().to_string(),
            op: op.to_string(),
            verdict: Some(receipt.verdict.state.as_str().to_string()),
            commit: receipt.subject.commit.clone(),
            detail,
        }
    }

    async fn read_bytes(&self, id: &ReceiptId) -> Result<(Vec<u8>, PathBuf), ReceiptStoreError> {
        let path = self.path_for(id);
        let bytes = tokio::fs::read(&path).await.map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                ReceiptStoreError::NotFound {
                    id: id.as_str().to_string(),
                }
            } else {
                ReceiptStoreError::Io(format!("cannot read {}: {error}", path.display()))
            }
        })?;
        if bytes.len() > MAX_RECEIPT_BYTES {
            return Err(ReceiptStoreError::TooLarge(format!(
                "{} is {} bytes; the receipt cap is {MAX_RECEIPT_BYTES}",
                path.display(),
                bytes.len()
            )));
        }
        Ok((bytes, path))
    }

    async fn read_document(&self, id: &ReceiptId) -> Result<ReceiptDocument, ReceiptStoreError> {
        let (bytes, path) = self.read_bytes(id).await?;
        let document = ReceiptDocument::parse(&bytes).map_err(|error| match error {
            SchemaError::Unsupported { .. } | SchemaError::UnsupportedVersion { .. } => {
                ReceiptStoreError::SchemaUnsupported(format!("{}: {error}", path.display()))
            }
            other => malformed(
                &format!("{} is not a receipt document", path.display()),
                other,
            ),
        })?;
        if document.id() != id {
            return Err(ReceiptStoreError::Mismatch(format!(
                "the file names `{}` but contains `{}`",
                id.as_str(),
                document.id().as_str()
            )));
        }
        Ok(document)
    }

    async fn read_v2(&self, id: &ReceiptId) -> Result<(Receipt, PathBuf), ReceiptStoreError> {
        let document = self.read_document(id).await?;
        match document {
            ReceiptDocument::V2(receipt) => Ok((*receipt, self.path_for(id))),
            ReceiptDocument::V1(_) => Err(ReceiptStoreError::Invalid(
                "this receipt is a receipt/1 document; re-issue it as receipt/2 to collect, attach \
                 or sign it"
                    .to_string(),
            )),
        }
    }

    async fn write(&self, receipt: &Receipt) -> Result<(), ReceiptStoreError> {
        receipt
            .validate()
            .map_err(|error| ReceiptStoreError::Invalid(error.to_string()))?;
        tokio::fs::create_dir_all(&self.root)
            .await
            .map_err(|error| {
                ReceiptStoreError::Io(format!("cannot create the receipts dir: {error}"))
            })?;
        let bytes = serde_json::to_vec_pretty(receipt)
            .map_err(|error| malformed("the receipt does not serialise", error))?;
        if bytes.len() > MAX_RECEIPT_BYTES {
            return Err(ReceiptStoreError::TooLarge(format!(
                "the receipt is {} bytes; the cap is {MAX_RECEIPT_BYTES}",
                bytes.len()
            )));
        }
        let path = self.path_for(&receipt.id);
        let temp = self.root.join(format!(".{}.tmp", receipt.id.as_str()));
        let mut file = tokio::fs::File::create(&temp).await.map_err(|error| {
            ReceiptStoreError::Io(format!("cannot write {}: {error}", temp.display()))
        })?;
        use tokio::io::AsyncWriteExt as _;
        file.write_all(&bytes).await.map_err(|error| {
            ReceiptStoreError::Io(format!("cannot write {}: {error}", temp.display()))
        })?;
        file.sync_all().await.map_err(|error| {
            ReceiptStoreError::Io(format!("cannot sync {}: {error}", temp.display()))
        })?;
        drop(file);
        tokio::fs::rename(&temp, &path).await.map_err(|error| {
            ReceiptStoreError::Io(format!("cannot publish {}: {error}", path.display()))
        })?;
        self.index_write(receipt).await;
        Ok(())
    }

    async fn index_write(&self, receipt: &Receipt) {
        let Some(writer) = &self.writer else {
            return;
        };
        let path = self.path_for(&receipt.id);
        let Ok(path) = codedon_model::AbsolutePath::parse_host(&path.to_string_lossy()) else {
            return;
        };
        let row = codedon_storage::ReceiptIndexRecord {
            id: receipt.id.clone(),
            workspace_id: WorkspaceId::parse(&receipt.workspace.id).ok(),
            path,
            verdict: receipt.verdict.state,
            created_at: receipt.created_at,
            sealed_at: receipt.sealed.as_ref().map(|seal| seal.sealed_at),
        };
        if let Err(error) = writer
            .execute(codedon_storage::Write::UpsertReceiptIndex(row))
            .await
        {
            tracing::warn!(code = error.code(), "receipts.index_write_failed");
        }
    }

    // ── views ─────────────────────────────────────────────────────────────────────────

    fn signing_view(&self, document: &ReceiptDocument, receipt: &Receipt) -> ReceiptSigningView {
        let state = match document {
            ReceiptDocument::V1(v1) => {
                if v1.signing.profile != "minisign" {
                    "unsigned"
                } else if sign::verify_v1_receipt(v1).is_ok() {
                    "valid"
                } else {
                    "invalid"
                }
            }
            ReceiptDocument::V2(_) => {
                if !receipt.signing.is_signed() {
                    "unsigned"
                } else if sign::verify_receipt(receipt).is_ok() {
                    "valid"
                } else {
                    "invalid"
                }
            }
        };
        ReceiptSigningView {
            profile: receipt.signing.profile.clone(),
            signed: receipt.signing.is_signed(),
            key_id: receipt.signing.key_id.clone(),
            state: state.to_string(),
            trusted: receipt.signing.key_id.as_deref().map(|_key_id| false),
        }
    }

    fn attachment_view(receipt: &Receipt) -> ReceiptAttachmentView {
        match &receipt.links.notes {
            Some(note) => ReceiptAttachmentView {
                attached: true,
                ref_name: note.ref_name.clone(),
                commit_oid: Some(note.commit_oid.clone()),
                note_line_sha256: Some(note.note_line_sha256.clone()),
                attached_at: Some(note.attached_at.format()),
                state: "attached".to_string(),
            },
            None => ReceiptAttachmentView {
                attached: false,
                ref_name: git::NOTES_REF.to_string(),
                commit_oid: None,
                note_line_sha256: None,
                attached_at: None,
                state: "none".to_string(),
            },
        }
    }

    /// Build the wire view for a document (the three facts stay separate).
    pub fn document_view(&self, document: &ReceiptDocument) -> ReceiptDocumentView {
        let view = document.view();
        let verification = document.verify();
        let acceptance = if document.is_v2() {
            let gate = recheck::acceptance(&view, verification.matches_stored);
            ReceiptAcceptanceView {
                state: gate.state,
                accepted: gate.accepted,
                seal_matches: gate.seal_matches,
                rechecked: gate.rechecked,
                recheck_current: gate.recheck_current,
                blocked_by: gate
                    .blocked_by
                    .iter()
                    .map(|code| code.as_str().to_string())
                    .collect(),
                detail: gate.detail,
            }
        } else {
            ReceiptAcceptanceView {
                state: verification.derived.state,
                accepted: false,
                seal_matches: verification.matches_stored,
                rechecked: false,
                recheck_current: false,
                blocked_by: vec!["verifier_unavailable".to_string()],
                detail: "this is a receipt/1 document: re-issue it as receipt/2 to re-check the \
                         workspace and accept it"
                    .to_string(),
            }
        };
        let signing = self.signing_view(document, &view);
        let attachments = view
            .links
            .notes
            .as_ref()
            .map(|_| vec![Self::attachment_view(&view)])
            .unwrap_or_default();
        ReceiptDocumentView {
            document: document.stored_value(),
            view: serde_json::to_value(&view).unwrap_or(Value::Null),
            derived: serde_json::to_value(&verification.derived).unwrap_or(Value::Null),
            schema: document.schema().to_string(),
            pre_v2: document.pre_v2(),
            stored_verdict_digest: verification.stored_digest,
            derived_verdict_digest: verification.derived_digest,
            matches_stored: verification.matches_stored,
            acceptance,
            signing,
            attachments,
            limitations: view.limitations.clone(),
            linked_verifications: Vec::new(),
        }
    }

    fn summary(&self, document: &ReceiptDocument) -> ReceiptSummary {
        let view = document.view();
        let derived = document.derived_verdict();
        let recheck = view
            .recheck
            .as_ref()
            .map(|recheck| codedon_api::ReceiptRecheckSummary {
                state: if recheck.is_current() {
                    "current".to_string()
                } else if !recheck.root_available {
                    "unavailable".to_string()
                } else {
                    "drifted".to_string()
                },
                checked_at: recheck.checked_at.format(),
                drifted_paths: u64::try_from(recheck.drift.paths().len()).unwrap_or(u64::MAX),
            });
        let gate = recheck::acceptance(&view, document.matches_stored());
        let signing = self.signing_view(document, &view);
        ReceiptSummary {
            id: view.id.clone(),
            verdict: derived.state,
            schema: document.schema().to_string(),
            pre_v2: document.pre_v2(),
            intent: view.task.intent.clone(),
            claim: view.claim.outcome.clone(),
            claim_kind: view.claim.kind.as_str().to_string(),
            created_at: view.created_at.format(),
            sealed_at: view.sealed.as_ref().map(|seal| seal.sealed_at.format()),
            workspace_id: Some(view.workspace.id.clone()),
            workspace_name: Some(view.workspace.name.clone()),
            commit: view.subject.commit.clone(),
            evidence_count: u64::try_from(view.evidence.len()).unwrap_or(u64::MAX),
            coverage: ReceiptCoverageView {
                required: u64::try_from(derived.coverage.required.len()).unwrap_or(u64::MAX),
                run: u64::try_from(derived.coverage.run.len()).unwrap_or(u64::MAX),
                passed: u64::try_from(derived.coverage.passed.len()).unwrap_or(u64::MAX),
                failed: u64::try_from(derived.coverage.failed.len()).unwrap_or(u64::MAX),
                not_run: u64::try_from(derived.coverage.not_run.len()).unwrap_or(u64::MAX),
                grade: derived.coverage.grade,
            },
            signing,
            attachment: Self::attachment_view(&view),
            recheck,
            matches_stored: document.matches_stored(),
            accepted: gate.accepted,
        }
    }

    // ── operations ────────────────────────────────────────────────────────────────────

    /// `POST /v1/receipts` — dispatch: capture the subject, plan the checks, add turn evidence.
    pub async fn create(
        &self,
        request: &ReceiptCreateRequest,
        workspace: &Workspace,
        turn: Option<TurnEvidence>,
    ) -> Result<ReceiptDocumentView, ReceiptStoreError> {
        self.create_inner(ReceiptId::mint(), request, workspace, turn)
            .await
    }

    /// Create a receipt with a caller-chosen id (the workflow executor mints and persists its id
    /// **before** this write, so a crash mid-seal is recoverable by the same id).
    pub async fn create_with_id(
        &self,
        id: ReceiptId,
        request: &ReceiptCreateRequest,
        workspace: &Workspace,
        turn: Option<TurnEvidence>,
    ) -> Result<ReceiptDocumentView, ReceiptStoreError> {
        self.create_inner(id, request, workspace, turn).await
    }

    async fn create_inner(
        &self,
        id: ReceiptId,
        request: &ReceiptCreateRequest,
        workspace: &Workspace,
        turn: Option<TurnEvidence>,
    ) -> Result<ReceiptDocumentView, ReceiptStoreError> {
        let root = &workspace.root.path;
        let repo = match git::read_repo(&codedon_core::fs_path::native(root)).await {
            Ok(repo) => Some(repo),
            Err(git::GitError::NotARepo | git::GitError::Unavailable) => None,
            Err(error) => return Err(ReceiptStoreError::Io(error.to_string())),
        };
        let captured =
            subject::capture_with_repo(root, repo.as_ref()).map_err(|error| match error {
                subject::SubjectError::TooLarge { limit } => {
                    ReceiptStoreError::SubjectTooLarge(format!("more than {limit} files"))
                }
                other => ReceiptStoreError::Io(other.to_string()),
            })?;
        let claim_kind = ClaimKind::parse(&request.claim.kind);
        if !claim_kind.is_known() {
            return Err(ReceiptStoreError::Invalid(format!(
                "claim kind `{}` is not in the closed receipt/2 vocabulary",
                request.claim.kind
            )));
        }
        let claim = Claim {
            outcome: request.claim.outcome.clone(),
            kind: claim_kind,
            truth_condition: request.claim.truth_condition.clone(),
            does: request.claim.does.clone(),
            does_not: request.claim.does_not.clone(),
            required_checks: request.claim.required_checks.clone(),
        };
        let checks: Vec<CheckSpec> = if request.checks.is_empty() {
            let native = codedon_core::fs_path::native(root);
            collect::detect_checks(&native)
        } else {
            request.checks.iter().map(check_spec_from_request).collect()
        };
        if checks.is_empty() && turn.is_none() {
            return Err(ReceiptStoreError::Invalid(
                "no check could be planned for this workspace and no settled turn was supplied; \
                 a receipt needs at least one piece of evidence to collect"
                    .to_string(),
            ));
        }
        let created_at = codedon_agents::clock::now();
        let mut receipt = Receipt::new(
            id,
            created_at,
            Tool {
                name: "codedon".to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                binary_sha256: None,
            },
            WorkspaceRef {
                id: workspace.id.as_str().to_string(),
                root: root.as_str().to_string(),
                name: workspace.name.clone(),
                engine: workspace_engine(root),
            },
            captured.subject.clone(),
            Task {
                id: turn.as_ref().map_or_else(
                    || format!("task-{}", receipt_id_stamp(created_at)),
                    |turn| turn.turn_id.clone(),
                ),
                intent: request.claim.outcome.clone(),
                scope: turn
                    .as_ref()
                    .map_or_else(Vec::new, |turn| turn.changed_paths.clone()),
            },
            claim,
        );
        receipt.checks = checks;
        receipt.baseline = if request.baseline.unwrap_or(true) {
            captured.baseline.clone()
        } else {
            None
        };
        receipt.limitations = captured.limitations.clone();
        receipt.admissibility = AdmissibilityFacts {
            evaluator_locked: true,
            suite_sha256: captured
                .baseline
                .as_ref()
                .and_then(|baseline| baseline.suite_sha256.clone()),
            declared_suite_sha256: captured
                .baseline
                .as_ref()
                .and_then(|baseline| baseline.suite_sha256.clone()),
            test_files_touched_by_producer: Vec::new(),
            skips_added: false,
            flaky: Vec::new(),
        };
        receipt.links.previous_receipt = request.previous_receipt.clone();
        if let Some(turn) = &turn {
            receipt.provenance = Provenance {
                agent: Some(codedon_receipt::model::AgentProvenance {
                    id: turn.adapter_version.clone(),
                    session: Some(turn.session.clone()),
                    human: None,
                }),
                ..Provenance::default()
            };
            receipt.evidence = vec![turn_evidence(turn)];
            receipt.collection = Collection::complete(created_at);
            receipt.sealed = Some(Seal {
                sealed_at: created_at,
                sealed_by: Some("codedon".to_string()),
            });
            receipt.limitations.push(turn.limitation());
            receipt.limitations.push(
                "the receipt was created with one agent turn's T4 evidence; a claim that needs \
                 independent checks stays below `verified` until a verifier collects them"
                    .to_string(),
            );
            // The turn's changed paths that are test files make the suite inadmissible.
            let suite_files = captured
                .baseline
                .as_ref()
                .map(|baseline| baseline.suite_files.clone())
                .unwrap_or_default();
            let touched: Vec<String> = turn
                .changed_paths
                .iter()
                .filter(|path| suite_files.iter().any(|suite| suite == *path))
                .cloned()
                .collect();
            receipt.admissibility.test_files_touched_by_producer = touched;
        } else {
            receipt.collection = Collection {
                state: CollectionState::Complete,
                attempts: 0,
                started_at: None,
                finished_at: None,
            };
            receipt.sealed = None;
            receipt.limitations.push(
                "this receipt is a draft: the subject and the planned checks are captured, but no \
                 evidence has been collected yet"
                    .to_string(),
            );
        }
        receipt.verdict = verdict::derive(&receipt).to_verdict();
        self.write(&receipt).await?;
        self.append_index(self.event(&receipt, "created", Some(request.claim.outcome.clone())))
            .await;
        let document = ReceiptDocument::V2(Box::new(receipt));
        Ok(self.document_view(&document))
    }

    /// `GET /v1/receipts` — newest first, with server filters and real counts.
    pub async fn list(
        &self,
        query: &ReceiptListQuery,
    ) -> Result<ReceiptListResponse, ReceiptStoreError> {
        let mut rows = Vec::new();
        let mut unreadable: u64 = 0;
        let mut directory = match tokio::fs::read_dir(&self.root).await {
            Ok(directory) => directory,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(ReceiptListResponse {
                    receipts: Vec::new(),
                    unreadable: 0,
                    next_cursor: None,
                    counts: ReceiptCounts::default(),
                });
            }
            Err(error) => {
                return Err(ReceiptStoreError::Io(format!(
                    "cannot read the receipts dir: {error}"
                )));
            }
        };
        while let Some(entry) = directory.next_entry().await.map_err(|error| {
            ReceiptStoreError::Io(format!("cannot read the receipts dir: {error}"))
        })? {
            let path = entry.path();
            if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            let Ok(id) = ReceiptId::parse(stem) else {
                continue;
            };
            match self.read_document(&id).await {
                Ok(document) => rows.push(self.summary(&document)),
                Err(_) => {
                    unreadable += 1;
                    tracing::warn!(receipt = %id, "receipts.list_skipped_unreadable");
                }
            }
        }
        rows.sort_by(|left, right| {
            right
                .created_at
                .cmp(&left.created_at)
                .then_with(|| right.id.as_str().cmp(left.id.as_str()))
        });
        let mut counts = ReceiptCounts {
            all: u64::try_from(rows.len()).unwrap_or(u64::MAX),
            ..ReceiptCounts::default()
        };
        for row in &rows {
            match row.verdict {
                codedon_model::ReceiptVerdict::Verified => counts.verified += 1,
                codedon_model::ReceiptVerdict::Partial => counts.partial += 1,
                codedon_model::ReceiptVerdict::Unverified => counts.unverified += 1,
                codedon_model::ReceiptVerdict::Contradicted => counts.contradicted += 1,
                codedon_model::ReceiptVerdict::Unassessable => counts.unassessable += 1,
            }
            if row.evidence_count == 0 && !row.matches_stored {
                counts.draft += 1;
            }
        }
        if let Some(status) = query.status.as_deref().filter(|status| !status.is_empty()) {
            rows.retain(|row| row.verdict.as_str() == status);
        }
        if let Some(workspace) = query.workspace.as_deref().filter(|value| !value.is_empty()) {
            rows.retain(|row| row.workspace_id.as_deref() == Some(workspace));
        }
        if let Some(search) = query.search.as_deref().filter(|value| !value.is_empty()) {
            let needle = search.to_ascii_lowercase();
            rows.retain(|row| {
                row.claim.to_ascii_lowercase().contains(&needle)
                    || row.intent.to_ascii_lowercase().contains(&needle)
                    || row
                        .commit
                        .as_deref()
                        .is_some_and(|commit| commit.starts_with(&needle))
            });
        }
        let start = query
            .cursor
            .as_deref()
            .and_then(cursor_position)
            .unwrap_or(0);
        let limit = query
            .limit
            .unwrap_or(DEFAULT_LIST_LIMIT)
            .clamp(1, MAX_LIST_LIMIT);
        let total = rows.len();
        let page: Vec<ReceiptSummary> = rows
            .into_iter()
            .skip(start)
            .take(usize::try_from(limit).unwrap_or(usize::MAX))
            .collect();
        let next_cursor = if start + page.len() < total {
            Some(cursor_encode(start + page.len()))
        } else {
            None
        };
        Ok(ReceiptListResponse {
            receipts: page,
            unreadable,
            next_cursor,
            counts,
        })
    }

    /// `GET /v1/receipts/{id}`.
    pub async fn get(&self, id: &ReceiptId) -> Result<ReceiptDocumentView, ReceiptStoreError> {
        let document = self.read_document(id).await?;
        Ok(self.document_view(&document))
    }

    /// `DELETE /v1/receipts/{id}`.
    pub async fn delete(&self, id: &ReceiptId) -> Result<ReceiptDeleteResponse, ReceiptStoreError> {
        let document = self.read_document(id).await?;
        let path = self.path_for(id);
        tokio::fs::remove_file(&path).await.map_err(|error| {
            ReceiptStoreError::Io(format!("cannot delete {}: {error}", path.display()))
        })?;
        let event = ReceiptIndexEvent {
            schema: INDEX_SCHEMA.to_string(),
            at: codedon_agents::clock::now().format(),
            id: id.as_str().to_string(),
            op: "deleted".to_string(),
            verdict: Some(document.derived_verdict().state.as_str().to_string()),
            commit: document.view().subject.commit,
            detail: None,
        };
        self.append_index(event).await;
        Ok(ReceiptDeleteResponse {
            id: id.clone(),
            index_recorded: true,
        })
    }

    /// `POST /v1/receipts/{id}/collect` — run the planned checks (T2) and imported evidence.
    pub async fn collect(
        &self,
        id: &ReceiptId,
        workspace: &Workspace,
        request: &ReceiptCollectRequest,
    ) -> Result<ReceiptCollectResponse, ReceiptStoreError> {
        self.collect_inner(id, workspace, request, CollectMode::PlannedChecks)
            .await
    }

    /// Collect **imported evidence only** (the workflow `receipt.seal` auto-collection path).
    ///
    /// Unlike [`Self::collect`], this does not run the receipt's planned checks (and does not
    /// discover any): the caller imported the evidence it wants recorded. When `clear_plan` is set,
    /// a check plan the store auto-detected to satisfy the draft rule is dropped, so the imported
    /// records are the coverage set (`required_check_ids` falls back to their check ids) instead of
    /// leaving never-run plan rows behind. An existing receipt's caller-supplied plan is kept unless
    /// `clear_plan` is set.
    pub async fn collect_imports(
        &self,
        id: &ReceiptId,
        workspace: &Workspace,
        request: &ReceiptCollectRequest,
        clear_plan: bool,
    ) -> Result<ReceiptCollectResponse, ReceiptStoreError> {
        self.collect_inner(
            id,
            workspace,
            request,
            CollectMode::ImportsOnly { clear_plan },
        )
        .await
    }

    async fn collect_inner(
        &self,
        id: &ReceiptId,
        workspace: &Workspace,
        request: &ReceiptCollectRequest,
        mode: CollectMode,
    ) -> Result<ReceiptCollectResponse, ReceiptStoreError> {
        let (mut receipt, _path) = self.read_v2(id).await?;
        if receipt.sealed.is_some() {
            return Err(ReceiptStoreError::Sealed(
                "the receipt is sealed; a re-run is a new receipt citing this one".to_string(),
            ));
        }
        let root = workspace.root.path.clone();
        let checks: Vec<CheckSpec> = match mode {
            CollectMode::ImportsOnly { .. } => Vec::new(),
            CollectMode::PlannedChecks => {
                if !request.checks.is_empty() {
                    request.checks.iter().map(check_spec_from_request).collect()
                } else if !receipt.checks.is_empty() {
                    receipt.checks.clone()
                } else {
                    collect::detect_checks(&codedon_core::fs_path::native(&root))
                }
            }
        };
        if checks.is_empty() && request.import.is_empty() {
            return Err(ReceiptStoreError::CollectFailed(
                "no check is planned for this receipt and the detector found none; pass `checks` or \
                 imported `evidence`"
                    .to_string(),
            ));
        }
        let selected: Vec<CheckSpec> = if request.only.is_empty() {
            checks
        } else {
            checks
                .into_iter()
                .filter(|check| request.only.iter().any(|only| only == &check.id))
                .collect()
        };
        // Write the open state before running anything: a crash leaves a visibly incomplete receipt.
        receipt.collection = Collection::open(
            codedon_agents::clock::now(),
            receipt.collection.attempts + 1,
        );
        receipt.sealed = None;
        self.write(&receipt).await?;
        self.append_index(self.event(&receipt, "collect_started", None))
            .await;

        let artifact = receipt.subject.artifact_sha256.clone();
        let mut results: Vec<ReceiptCheckResultView> = Vec::new();
        let mut new_evidence: Vec<Evidence> = Vec::new();
        for spec in &selected {
            let outcome =
                match collect::run_check(&root, spec, &artifact, receipt.collection.attempts).await
                {
                    Ok(outcome) => outcome,
                    Err(error) => {
                        let message = error.to_string();
                        let status = if matches!(error, collect::CollectError::Refused(_)) {
                            "refused"
                        } else {
                            "errored"
                        };
                        results.push(ReceiptCheckResultView {
                            check_id: spec.id.clone(),
                            argv: spec.argv.clone(),
                            status: status.to_string(),
                            exit_code: None,
                            duration_ms: None,
                            stdout_sha256: None,
                            output_truncated: false,
                            captured_at: codedon_agents::clock::now().format(),
                            detail: Some(message),
                        });
                        continue;
                    }
                };
            let status = outcome.evidence.status.as_str().to_string();
            results.push(ReceiptCheckResultView {
                check_id: spec.id.clone(),
                argv: spec.argv.clone(),
                status,
                exit_code: outcome.evidence.exit_code,
                duration_ms: outcome.evidence.duration_ms,
                stdout_sha256: outcome.evidence.stdout_sha256.clone(),
                output_truncated: outcome.evidence.output_truncated,
                captured_at: outcome.evidence.captured_at.format(),
                detail: outcome.detail.clone().map(|detail| detail.to_string()),
            });
            new_evidence.push(outcome.evidence);
        }
        let mut imported_limitations = Vec::new();
        for (index, value) in request.import.iter().enumerate() {
            let source = value
                .get("source")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            match collect::imported_evidence(
                source,
                value,
                &artifact,
                u32::try_from(index + 1).unwrap_or(1),
            ) {
                Ok(imported) => {
                    imported_limitations.extend(imported.limitations);
                    new_evidence.push(imported.evidence);
                }
                Err(error) => {
                    return Err(ReceiptStoreError::Invalid(error.to_string()));
                }
            }
        }
        // Evidence ids are stable for a replay: an already recorded **identical** record is the
        // same observation offered again (a resumed import), not a duplicate. A same-id record with
        // different bytes is a real conflict and fails closed. The same rule applies within the
        // batch, so one import cannot record two different rows under one id.
        let mut accepted: Vec<Evidence> = Vec::new();
        for evidence in &new_evidence {
            if let Some(existing) = receipt
                .evidence
                .iter()
                .chain(accepted.iter())
                .find(|existing| existing.id == evidence.id)
            {
                if existing == evidence {
                    continue;
                }
                return Err(ReceiptStoreError::EvidenceDuplicate(format!(
                    "evidence id `{}` is already recorded with different bytes",
                    evidence.id
                )));
            }
            accepted.push(evidence.clone());
        }
        receipt.evidence.extend(accepted);
        for limitation in imported_limitations {
            if !receipt.limitations.contains(&limitation) {
                receipt.limitations.push(limitation);
            }
        }
        match mode {
            CollectMode::PlannedChecks => receipt.checks = selected,
            CollectMode::ImportsOnly { clear_plan } => {
                if clear_plan {
                    receipt.checks.clear();
                }
            }
        }
        let finished = codedon_agents::clock::now();
        receipt.collection = Collection {
            state: CollectionState::Complete,
            attempts: receipt.collection.attempts,
            started_at: receipt.collection.started_at,
            finished_at: Some(finished),
        };
        receipt.sealed = Some(Seal {
            sealed_at: finished,
            sealed_by: Some("codedon".to_string()),
        });
        let mut derived = verdict::derive(&receipt);
        receipt.verdict = derived.to_verdict();
        self.write(&receipt).await?;
        self.append_index(self.event(&receipt, "collect_finished", None))
            .await;
        self.append_index(self.event(&receipt, "sealed", None))
            .await;
        derived.state = receipt.verdict.state;
        let document = ReceiptDocument::V2(Box::new(receipt.clone()));
        Ok(ReceiptCollectResponse {
            receipt: self.document_view(&document),
            checks: results,
            state: receipt.verdict.state,
            sealed_at: receipt.sealed.as_ref().map(|seal| seal.sealed_at.format()),
        })
    }

    /// Seal a **draft** receipt: mark the collection complete, record the seal and derive the
    /// verdict (the engine's workflow `receipt.seal` route step owns this action when a run has a
    /// claim but no check plan to collect). Idempotent: an already-sealed receipt is returned with
    /// its recorded digest and no second seal event.
    pub async fn seal_draft(&self, id: &ReceiptId) -> Result<SealedReceipt, ReceiptStoreError> {
        let (mut receipt, _path) = self.read_v2(id).await?;
        if let Some(seal) = &receipt.sealed {
            return Ok(SealedReceipt {
                id: id.clone(),
                sealed_at: seal.sealed_at.format(),
                sealed_by: seal.sealed_by.clone(),
                sealed_digest: self.receipt_digest(id).await?,
                verdict: receipt.verdict.state.as_str().to_string(),
                evidence: receipt.evidence.len(),
                idempotent: true,
            });
        }
        let now = codedon_agents::clock::now();
        receipt.collection = Collection {
            state: CollectionState::Complete,
            attempts: receipt.collection.attempts,
            started_at: receipt.collection.started_at,
            finished_at: Some(now),
        };
        receipt.sealed = Some(Seal {
            sealed_at: now,
            sealed_by: Some("codedon".to_string()),
        });
        receipt.verdict = verdict::derive(&receipt).to_verdict();
        self.write(&receipt).await?;
        self.append_index(self.event(&receipt, "sealed", Some("workflow".to_string())))
            .await;
        Ok(SealedReceipt {
            id: id.clone(),
            sealed_at: now.format(),
            sealed_by: Some("codedon".to_string()),
            sealed_digest: self.receipt_digest(id).await?,
            verdict: receipt.verdict.state.as_str().to_string(),
            evidence: receipt.evidence.len(),
            idempotent: false,
        })
    }

    /// The SHA-256 of the stored receipt document bytes (the exact bytes on disk).
    ///
    /// The digest names the sealed document; it is recorded in the workflow run's step result and
    /// its `receipt-context.json`, so a later run/resume can prove it sealed the same bytes.
    pub async fn receipt_digest(&self, id: &ReceiptId) -> Result<String, ReceiptStoreError> {
        let (bytes, _path) = self.read_bytes(id).await?;
        let mut hasher = sha2::Sha256::new();
        hasher.update(&bytes);
        Ok(hex::encode(hasher.finalize()))
    }

    /// Whether a receipt/2 document carries a recorded seal (a receipt/1 document is a refusal,
    /// same as every other operation on it).
    pub async fn is_sealed(&self, id: &ReceiptId) -> Result<bool, ReceiptStoreError> {
        let (receipt, _path) = self.read_v2(id).await?;
        Ok(receipt.sealed.is_some())
    }

    /// Compute a re-check for a receipt against a workspace root.
    pub async fn compute_recheck(
        &self,
        receipt: &Receipt,
        root: &AbsolutePath,
    ) -> Result<Recheck, ReceiptStoreError> {
        let native = codedon_core::fs_path::native(root);
        let repo = match git::read_repo(&native).await {
            Ok(repo) => Some(repo),
            Err(git::GitError::NotARepo | git::GitError::Unavailable) => None,
            Err(error) => {
                return Err(ReceiptStoreError::RecheckUnavailable(error.to_string()));
            }
        };
        let root_available = native.is_dir();
        let observed = if root_available {
            subject::manifest_digest(root)
        } else {
            None
        };
        let (artifact_sha256, materials) = match observed {
            Some((digest, materials)) => (Some(digest), materials),
            None => (None, Vec::new()),
        };
        let suite_sha256 = if root_available {
            subject::suite_digest(root)
        } else {
            None
        };
        let commit_state = match &repo {
            Some(repo) => {
                match git::commit_state(&repo.root, receipt.subject.commit.as_deref()).await {
                    git::CommitState::Present => CommitState::Present,
                    git::CommitState::Missing => CommitState::Missing,
                    git::CommitState::Orphaned => CommitState::Orphaned,
                    git::CommitState::NotGit => CommitState::NotGit,
                    git::CommitState::Unknown => CommitState::Unknown,
                }
            }
            None => CommitState::NotGit,
        };
        let verified = sign::verify_receipt(receipt);
        let status = if !receipt.signing.is_signed() {
            SignatureStatus::Unsigned
        } else if verified.is_ok() {
            SignatureStatus::Valid
        } else if matches!(
            verified,
            Err(sign::SignError::FeatureDisabled | sign::SignError::Key(_))
        ) {
            SignatureStatus::Unverifiable
        } else {
            SignatureStatus::Invalid
        };
        let signature = codedon_receipt::model::RecheckSignature {
            state: status,
            key_id: receipt.signing.key_id.clone(),
            trusted: receipt
                .signing
                .key_id
                .as_deref()
                .map(|key_id| self.keys.trusted(key_id)),
            detail: None,
        };
        let observation = Observation {
            checked_at: codedon_agents::clock::now(),
            root_available,
            artifact_sha256,
            materials,
            suite_sha256,
            commit_state,
            signature,
        };
        Ok(recheck::evaluate(receipt, &observation))
    }

    /// `POST /v1/receipts/{id}/recheck` — the third fact; never touches the seal.
    pub async fn recheck(
        &self,
        id: &ReceiptId,
        workspace: &Workspace,
    ) -> Result<codedon_api::ReceiptRecheckResponse, ReceiptStoreError> {
        let (mut receipt, _path) = self.read_v2(id).await?;
        let rechecked = self.compute_recheck(&receipt, &workspace.root.path).await?;
        let recheck_view = recheck_view(&rechecked);
        receipt.recheck = Some(rechecked);
        self.write(&receipt).await?;
        self.append_index(self.event(&receipt, "reverified", None))
            .await;
        let document = ReceiptDocument::V2(Box::new(receipt));
        Ok(codedon_api::ReceiptRecheckResponse {
            recheck: recheck_view,
            receipt: self.document_view(&document),
        })
    }

    /// `POST /v1/receipts/{id}/verify` — recorded + re-derived + (optionally) re-checked.
    pub async fn verify(
        &self,
        id: &ReceiptId,
        request: &ReceiptVerifyRequest,
        workspace: Option<&Workspace>,
    ) -> Result<ReceiptVerifyResponse, ReceiptStoreError> {
        let document = self.read_document(id).await?;
        let mut view = self.document_view(&document);
        if request.recheck {
            let (mut receipt, _path) = self.read_v2(id).await?;
            let Some(workspace) = workspace else {
                return Err(ReceiptStoreError::RecheckUnavailable(
                    "the receipt's workspace is not registered; the re-check cannot read it"
                        .to_string(),
                ));
            };
            let rechecked = self.compute_recheck(&receipt, &workspace.root.path).await?;
            receipt.recheck = Some(rechecked.clone());
            self.write(&receipt).await?;
            self.append_index(self.event(&receipt, "reverified", None))
                .await;
            let document = ReceiptDocument::V2(Box::new(receipt));
            view = self.document_view(&document);
        }
        let document = self.read_document(id).await?;
        let verification = document.verify();
        let view_receipt = document.view();
        let recheck = view_receipt.recheck.as_ref().map(recheck_view);
        Ok(ReceiptVerifyResponse {
            state: verification.derived.state,
            matches_stored: verification.matches_stored,
            stored_verdict_digest: verification.stored_digest,
            derived_verdict_digest: verification.derived_digest,
            signing: view.signing.clone(),
            recheck,
            acceptance: view.acceptance.clone(),
            reasons: verification
                .derived
                .reasons
                .iter()
                .map(|reason| reason.code.as_str().to_string())
                .collect(),
            mismatch: verification.detail,
        })
    }

    /// `POST /v1/receipts/{id}/export`.
    pub async fn export(
        &self,
        id: &ReceiptId,
        request: &ReceiptExportRequest,
    ) -> Result<ReceiptExportResponse, ReceiptStoreError> {
        let document = self.read_document(id).await?;
        let statement = codedon_receipt::export::export_statement(&document);
        let statement_json =
            serde_json::to_value(&statement).map_err(|error| malformed("statement", error))?;
        let mut dsse = codedon_receipt::export::export_dsse(&document);
        let mut key_id = None;
        if let Some(requested) = request.key_id.as_deref() {
            let key = self
                .keys
                .record(requested)
                .map_err(|error| ReceiptStoreError::Key(error.to_string()))?;
            if !key.trusted {
                return Err(ReceiptStoreError::SignatureUntrusted(
                    "the export signing key is not trusted in this store; trust it first"
                        .to_string(),
                ));
            }
            let secret = self
                .keys
                .secret(requested)
                .map_err(|error| ReceiptStoreError::Key(error.to_string()))?;
            dsse = codedon_receipt::export::sign_dsse(&document, &secret)
                .map_err(|error| ReceiptStoreError::Key(error.to_string()))?;
            key_id = Some(requested.to_string());
            let event = ReceiptIndexEvent {
                schema: INDEX_SCHEMA.to_string(),
                at: codedon_agents::clock::now().format(),
                id: id.as_str().to_string(),
                op: "exported".to_string(),
                verdict: Some(document.derived_verdict().state.as_str().to_string()),
                commit: document.view().subject.commit,
                detail: key_id.clone(),
            };
            self.append_index(event).await;
        }
        let signed = dsse.is_signed();
        Ok(ReceiptExportResponse {
            statement: statement_json,
            dsse: serde_json::to_value(&dsse).map_err(|error| malformed("dsse", error))?,
            svr: codedon_receipt::export::svr_statement(&document),
            predicate_type: codedon_receipt::export::predicate_type(&document).to_string(),
            signed,
            key_id,
            limitation: if signed {
                "the envelope's signature proves who authored these bytes; it does not make the \
                 verdict true, and the verdict is unchanged by the signature"
                    .to_string()
            } else {
                "this export is unsigned; an unsigned export is valid and honest, and a signature \
                 would prove authorship, never the verdict"
                    .to_string()
            },
        })
    }

    /// `POST /v1/receipts/{id}/sign`.
    pub async fn sign(
        &self,
        id: &ReceiptId,
        request: &ReceiptSignRequest,
    ) -> Result<ReceiptSignResponse, ReceiptStoreError> {
        let (mut receipt, _path) = self.read_v2(id).await?;
        let secret = self
            .keys
            .secret(&request.key_id)
            .map_err(|error| match error {
                keys::KeyError::NotFound(_) => ReceiptStoreError::Key(format!(
                    "no signing key `{}` in the store",
                    request.key_id
                )),
                other => ReceiptStoreError::Key(other.to_string()),
            })?;
        let signing = sign::sign_receipt(&receipt, &secret)
            .map_err(|error| ReceiptStoreError::Key(error.to_string()))?;
        receipt.signing = signing;
        self.write(&receipt).await?;
        let _ = self
            .keys
            .mark_signed(&request.key_id, codedon_agents::clock::now().format());
        let event = self.event(&receipt, "signed", Some(request.key_id.clone()));
        self.append_index(event).await;
        let signature_valid = sign::verify_receipt(&receipt).is_ok();
        let key_trusted = self.keys.trusted(&request.key_id);
        let document = ReceiptDocument::V2(Box::new(receipt));
        Ok(ReceiptSignResponse {
            signing: serde_json::to_value(&document.view().signing)
                .map_err(|error| malformed("signing", error))?,
            signature_valid,
            key_trusted,
            receipt: self.document_view(&document),
        })
    }

    /// `GET /v1/receipts/{id}/attachments`.
    pub async fn attachments(
        &self,
        id: &ReceiptId,
        workspace: Option<&Workspace>,
    ) -> Result<ReceiptAttachmentsResponse, ReceiptStoreError> {
        let (receipt, _path) = self.read_v2(id).await?;
        let Some(workspace) = workspace else {
            return Err(ReceiptStoreError::NotesUnavailable(
                "the receipt's workspace is not registered; git notes cannot be read".to_string(),
            ));
        };
        let native = codedon_core::fs_path::native(&workspace.root.path);
        let repo = git::read_repo(&native)
            .await
            .map_err(|error| ReceiptStoreError::NotesUnavailable(error.to_string()))?;
        let mut attachments = Vec::new();
        if let Some(commit) = receipt
            .links
            .notes
            .as_ref()
            .map(|note| note.commit_oid.clone())
            .or_else(|| receipt.subject.commit.clone())
            && let Ok(Some(bytes)) = git::read_note(&repo.root, &commit).await
        {
            attachments = parse_note_lines(&bytes, &receipt.id);
        }
        Ok(ReceiptAttachmentsResponse {
            attachments,
            repo_root: Some(repo.root.to_string_lossy().to_string()),
            ref_name: git::NOTES_REF.to_string(),
            notes_head_signature: git::notes_head_signature(&repo.root).await,
            limitation: "the durable proof is the receipt's own minisign signature; the notes \
                         commit's signature is best-effort and does not survive a merge"
                .to_string(),
        })
    }

    /// `POST /v1/receipts/{id}/attachments` — attach a commit-bound receipt to `refs/notes/receipts`.
    pub async fn attach(
        &self,
        id: &ReceiptId,
        request: &ReceiptAttachRequest,
        workspace: Option<&Workspace>,
    ) -> Result<ReceiptAttachResponse, ReceiptStoreError> {
        let (mut receipt, _path) = self.read_v2(id).await?;
        let Some(workspace) = workspace else {
            return Err(ReceiptStoreError::NotesUnavailable(
                "the receipt's workspace is not registered; git notes cannot be written"
                    .to_string(),
            ));
        };
        if receipt.subject.dirty {
            return Err(ReceiptStoreError::Invalid(
                "a worktree receipt cannot be attached to a commit: a note on a commit that says \
                 'verified this working tree' would be a lie about the commit. Seal a commit \
                 receipt first."
                    .to_string(),
            ));
        }
        let commit = request
            .commit
            .clone()
            .or_else(|| receipt.subject.commit.clone())
            .ok_or_else(|| {
                ReceiptStoreError::Invalid("the receipt records no commit to attach to".to_string())
            })?;
        if !git::valid_oid(&commit) {
            return Err(ReceiptStoreError::CommitNotFound(format!(
                "`{commit}` is not a git object id"
            )));
        }
        let native = codedon_core::fs_path::native(&workspace.root.path);
        let repo = git::read_repo(&native)
            .await
            .map_err(|error| ReceiptStoreError::NotesUnavailable(error.to_string()))?;
        if !matches!(
            git::commit_state(&repo.root, Some(&commit)).await,
            git::CommitState::Present | git::CommitState::Orphaned
        ) {
            return Err(ReceiptStoreError::CommitNotFound(format!(
                "commit `{commit}` is not in this repository"
            )));
        }
        let record = note_record(
            &receipt,
            &commit,
            &self.document_view(&ReceiptDocument::V2(Box::new(receipt.clone()))),
        );
        let mut line_value =
            serde_json::to_value(&record).map_err(|error| malformed("note record", error))?;
        if let Some(object) = line_value.as_object_mut() {
            object.insert(
                "schema".to_string(),
                serde_json::Value::String(NOTE_SCHEMA.to_string()),
            );
        }
        let line =
            serde_json::to_vec(&line_value).map_err(|error| malformed("note record", error))?;
        let byte_len = line.len();
        if byte_len > MAX_INLINE_NOTE_BYTES {
            return Err(ReceiptStoreError::TooLarge(format!(
                "the note line is {byte_len} bytes (inline cap {MAX_INLINE_NOTE_BYTES}); re-run \
                 with a smaller receipt or attach the digests only"
            )));
        }
        git::append_note(&repo.root, &commit, &line)
            .await
            .map_err(|error| ReceiptStoreError::NotesUnavailable(error.to_string()))?;
        let confirmed = match git::read_note(&repo.root, &commit).await {
            Ok(Some(bytes)) => bytes
                .split(|byte| *byte == b'\n')
                .any(|candidate| candidate == line.as_slice()),
            _ => false,
        };
        let confirmed = if confirmed {
            true
        } else {
            // One retry before declaring a lost update (research §6.5).
            let _ = git::append_note(&repo.root, &commit, &line).await;
            match git::read_note(&repo.root, &commit).await {
                Ok(Some(bytes)) => bytes
                    .split(|byte| *byte == b'\n')
                    .any(|candidate| candidate == line.as_slice()),
                _ => false,
            }
        };
        if !confirmed {
            return Err(ReceiptStoreError::NotesConflict(
                "the note line was not readable after the append; another writer may have moved \
                 refs/notes/receipts. Fetch + merge + retry."
                    .to_string(),
            ));
        }
        let line_sha = hex::encode(sha2::Sha256::digest(&line));
        receipt.links.notes = Some(codedon_receipt::model::NoteLink {
            ref_name: git::NOTES_REF.to_string(),
            commit_oid: commit,
            note_line_sha256: line_sha.clone(),
            attached_at: codedon_agents::clock::now(),
        });
        self.write(&receipt).await?;
        let event = self.event(&receipt, "attached", Some(line_sha));
        self.append_index(event).await;
        let state = Self::attachment_view(&receipt);
        Ok(ReceiptAttachResponse {
            attachment: record,
            state,
            confirmed,
            pushed: false,
        })
    }

    /// Startup reconciliation: an open collect is `interrupted`, never a clean draft.
    pub async fn reconcile(&self) {
        let Ok(bytes) = tokio::fs::read(self.index_path()).await else {
            return;
        };
        let mut started: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        let mut finished: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        for line in bytes.split(|byte| *byte == b'\n') {
            let Ok(event) = serde_json::from_slice::<ReceiptIndexEvent>(line) else {
                continue;
            };
            match event.op.as_str() {
                "collect_started" => {
                    started.insert(event.id);
                }
                "collect_finished" | "deleted" => {
                    finished.insert(event.id);
                }
                _ => {}
            }
        }
        for id in started.difference(&finished) {
            let Ok(id) = ReceiptId::parse(id) else {
                continue;
            };
            let Ok((mut receipt, _path)) = self.read_v2(&id).await else {
                continue;
            };
            if receipt.collection.state == CollectionState::Open {
                receipt.collection.state = CollectionState::Interrupted;
                receipt.collection.finished_at = None;
                receipt.sealed = None;
                receipt.verdict = verdict::derive(&receipt).to_verdict();
                if self.write(&receipt).await.is_ok() {
                    let event = self.event(&receipt, "collect_interrupted", None);
                    self.append_index(event).await;
                }
            }
        }
    }
}

// ── helpers ─────────────────────────────────────────────────────────────────────────────

fn workspace_engine(root: &AbsolutePath) -> String {
    let native = codedon_core::fs_path::native(root);
    if native.join("Cargo.toml").is_file() {
        "rust".to_string()
    } else if native.join("package.json").is_file() {
        "node".to_string()
    } else if native.join("pyproject.toml").is_file() {
        "python".to_string()
    } else {
        "unknown".to_string()
    }
}

fn receipt_id_stamp(at: codedon_model::Timestamp) -> String {
    format!("{:x}", at.as_unix_millis())
}

fn check_spec_from_request(request: &ReceiptCheckRequest) -> CheckSpec {
    CheckSpec {
        id: request.id.clone(),
        argv: request.argv.clone(),
        cwd: request.cwd.clone(),
        timeout_s: request.timeout_s,
        format: request.format.clone(),
        required: request.required.unwrap_or(true),
        why: request.why.clone(),
        what_would_verify: request.what_would_verify.clone(),
        estimate_s: request.estimate_s,
    }
}

/// Build the T4 evidence record for one settled agent turn.
fn turn_evidence(evidence: &TurnEvidence) -> Evidence {
    let status = match evidence.status.as_str() {
        "passed" => EvidenceStatus::Passed,
        "failed" => EvidenceStatus::Failed,
        "errored" => EvidenceStatus::Errored,
        "not_run" => EvidenceStatus::NotRun,
        _ => EvidenceStatus::Unknown,
    };
    Evidence {
        id: evidence.evidence_id(),
        check_id: None,
        kind: EvidenceKind::AgentTurn,
        status,
        tier: EvidenceTier::T4,
        tool: evidence.adapter_version.clone(),
        argv: Vec::new(),
        exit_code: None,
        duration_ms: None,
        stdout_sha256: Some(evidence.transcript_sha256.clone()),
        stderr_sha256: None,
        format: Some("jsonl".to_string()),
        detail: serde_json::to_value(evidence).ok(),
        artifact_sha256: None,
        stochastic: true,
        run: None,
        captured_at: codedon_agents::clock::now(),
        required: true,
        output_truncated: false,
        producer: Producer {
            role: ProducerRole::Agent,
            id: evidence.harness.clone(),
            session: Some(evidence.session.clone()),
        },
    }
}

fn cursor_encode(index: usize) -> String {
    format!("cursor:{}", index)
}

fn cursor_position(cursor: &str) -> Option<usize> {
    cursor.strip_prefix("cursor:")?.parse().ok()
}

fn recheck_view(recheck: &Recheck) -> ReceiptRecheckView {
    let signature = match recheck.signature.state {
        SignatureStatus::Unsigned => "unsigned",
        SignatureStatus::Valid => "valid",
        SignatureStatus::Invalid => "invalid",
        SignatureStatus::Unverifiable => "unverifiable",
    };
    ReceiptRecheckView {
        checked_at: recheck.checked_at.format(),
        root_available: recheck.root_available,
        artifact_match: recheck.artifact_match,
        suite_match: recheck.suite_match,
        commit_state: match recheck.commit_state {
            CommitState::Present => "present",
            CommitState::Missing => "missing",
            CommitState::Orphaned => "orphaned",
            CommitState::NotGit => "not_git",
            CommitState::Unknown => "unknown",
        }
        .to_string(),
        signature: ReceiptSigningView {
            profile: if recheck.signature.state == SignatureStatus::Unsigned {
                "unsigned".to_string()
            } else {
                "minisign".to_string()
            },
            signed: recheck.signature.state != SignatureStatus::Unsigned,
            key_id: recheck.signature.key_id.clone(),
            state: signature.to_string(),
            trusted: recheck.signature.trusted,
        },
        drift: ReceiptDriftView {
            changed: recheck.drift.changed.clone(),
            added: recheck.drift.added.clone(),
            removed: recheck.drift.removed.clone(),
        },
        current: recheck.is_current(),
        reasons: recheck
            .reasons()
            .iter()
            .map(|code| code.as_str().to_string())
            .collect(),
    }
}

fn note_record(
    receipt: &Receipt,
    commit: &str,
    view: &ReceiptDocumentView,
) -> ReceiptAttachmentRecordView {
    let inline = serde_json::to_vec(&json!({
        "receipt": view.document,
        "statement": view.derived,
    }))
    .unwrap_or_default()
    .len()
        <= MAX_INLINE_NOTE_BYTES;
    ReceiptAttachmentRecordView {
        receipt_id: receipt.id.as_str().to_string(),
        receipt_sha256: receipt.sha256(),
        verdict: receipt.verdict.state,
        claim_kind: receipt.claim.kind.as_str().to_string(),
        created_at: receipt.created_at.format(),
        commit: commit.to_string(),
        key_id: receipt.signing.key_id.clone(),
        note_line_sha256: String::new(),
        attached_at: codedon_agents::clock::now().format(),
        inline,
    }
}

fn parse_note_lines(bytes: &[u8], id: &ReceiptId) -> Vec<ReceiptAttachmentRecordView> {
    let mut records = Vec::new();
    for line in bytes.split(|byte| *byte == b'\n') {
        let trimmed = line.strip_suffix(b"\r").unwrap_or(line);
        if trimmed.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_slice::<Value>(trimmed) else {
            continue;
        };
        if value.get("receipt_id").and_then(Value::as_str) != Some(id.as_str()) {
            continue;
        }
        let line_sha = hex::encode(sha2::Sha256::digest(trimmed));
        let verdict = value
            .get("verdict")
            .and_then(Value::as_str)
            .and_then(parse_verdict)
            .unwrap_or(codedon_model::ReceiptVerdict::Unverified);
        records.push(ReceiptAttachmentRecordView {
            receipt_id: id.as_str().to_string(),
            receipt_sha256: value
                .get("receipt_sha256")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            verdict,
            claim_kind: value
                .get("claim_kind")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            created_at: value
                .get("created_at")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            commit: value
                .get("commit")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            key_id: value
                .get("key_id")
                .and_then(Value::as_str)
                .map(str::to_string),
            note_line_sha256: line_sha,
            attached_at: value
                .get("attached_at")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            inline: value.get("inline").is_some_and(|inline| !inline.is_null()),
        });
    }
    records.sort_by(|left, right| right.attached_at.cmp(&left.attached_at));
    records
}

fn parse_verdict(text: &str) -> Option<codedon_model::ReceiptVerdict> {
    match text {
        "verified" => Some(codedon_model::ReceiptVerdict::Verified),
        "partial" => Some(codedon_model::ReceiptVerdict::Partial),
        "unverified" => Some(codedon_model::ReceiptVerdict::Unverified),
        "contradicted" => Some(codedon_model::ReceiptVerdict::Contradicted),
        "unassessable" => Some(codedon_model::ReceiptVerdict::Unassessable),
        _ => None,
    }
}

// ── key and notes surfaces ────────────────────────────────────────────────────────────────

impl ReceiptStore {
    /// `GET /v1/receipts/keys`.
    pub fn list_keys(&self) -> Result<ReceiptKeysResponse, ReceiptStoreError> {
        let keys = self
            .keys
            .list()
            .map_err(|error| ReceiptStoreError::Key(error.to_string()))?
            .into_iter()
            .map(key_view)
            .collect();
        Ok(ReceiptKeysResponse { keys })
    }

    /// `POST /v1/receipts/keys`.
    pub fn generate_key(
        &self,
        label: Option<&str>,
    ) -> Result<codedon_api::ReceiptKeyResponse, ReceiptStoreError> {
        let record = self
            .keys
            .generate(label.unwrap_or("local receipt key"))
            .map_err(|error| ReceiptStoreError::Key(error.to_string()))?;
        Ok(codedon_api::ReceiptKeyResponse {
            key: key_view(record),
        })
    }

    /// `POST /v1/receipts/keys/{id}/trust`.
    pub fn trust_key(
        &self,
        key_id: &str,
        trusted: bool,
    ) -> Result<codedon_api::ReceiptKeyResponse, ReceiptStoreError> {
        let record = self
            .keys
            .trust(key_id, trusted)
            .map_err(|error| ReceiptStoreError::Key(error.to_string()))?;
        Ok(codedon_api::ReceiptKeyResponse {
            key: key_view(record),
        })
    }

    /// `DELETE /v1/receipts/keys/{id}`.
    pub fn remove_key(&self, key_id: &str) -> Result<(), ReceiptStoreError> {
        self.keys
            .remove(key_id)
            .map_err(|error| ReceiptStoreError::Key(error.to_string()))
    }

    /// `GET /v1/receipts/notes`.
    pub async fn notes_status(
        &self,
        workspace: &Workspace,
    ) -> Result<ReceiptNotesStatusResponse, ReceiptStoreError> {
        let native = codedon_core::fs_path::native(&workspace.root.path);
        let Ok(repo) = git::read_repo(&native).await else {
            return Ok(ReceiptNotesStatusResponse {
                repo_root: None,
                ref_name: git::NOTES_REF.to_string(),
                available: false,
                has_notes_ref: false,
                notes: 0,
                fetch_refspec: git::FETCH_REFSPEC.to_string(),
                fetch_configured: false,
                head_signature: "unsigned".to_string(),
                limitation: "this workspace is not a git work tree (or git is not installed); \
                             receipt attachment is disabled, not faked"
                    .to_string(),
            });
        };
        Ok(ReceiptNotesStatusResponse {
            repo_root: Some(repo.root.to_string_lossy().to_string()),
            ref_name: git::NOTES_REF.to_string(),
            available: true,
            has_notes_ref: git::has_notes_ref(&repo.root).await,
            notes: git::notes_count(&repo.root).await,
            fetch_refspec: git::FETCH_REFSPEC.to_string(),
            fetch_configured: git::fetch_refspec_configured(&repo.root).await,
            head_signature: git::notes_head_signature(&repo.root).await,
            limitation: "notes are not fetched or pushed by default; the receipt's own signature \
                         is the durable proof and the notes commit is best-effort"
                .to_string(),
        })
    }

    /// `POST /v1/receipts/notes/fetch`.
    pub async fn notes_fetch(
        &self,
        workspace: &Workspace,
    ) -> Result<ReceiptNotesActionResponse, ReceiptStoreError> {
        let native = codedon_core::fs_path::native(&workspace.root.path);
        let repo = git::read_repo(&native)
            .await
            .map_err(|error| ReceiptStoreError::NotesUnavailable(error.to_string()))?;
        let detail = git::fetch_and_merge_notes(&repo.root)
            .await
            .map_err(|error| match error {
                git::GitError::Refused(message) => ReceiptStoreError::NotesConflict(message),
                other => ReceiptStoreError::NotesUnavailable(other.to_string()),
            })?;
        Ok(ReceiptNotesActionResponse {
            detail,
            notes: self.notes_status(workspace).await?,
        })
    }

    /// `POST /v1/receipts/notes/push`.
    pub async fn notes_push(
        &self,
        workspace: &Workspace,
    ) -> Result<ReceiptNotesActionResponse, ReceiptStoreError> {
        let native = codedon_core::fs_path::native(&workspace.root.path);
        let repo = git::read_repo(&native)
            .await
            .map_err(|error| ReceiptStoreError::NotesUnavailable(error.to_string()))?;
        let detail = git::push_notes(&repo.root)
            .await
            .map_err(|error| match error {
                git::GitError::Refused(message) => ReceiptStoreError::NotesConflict(message),
                other => ReceiptStoreError::NotesUnavailable(other.to_string()),
            })?;
        Ok(ReceiptNotesActionResponse {
            detail,
            notes: self.notes_status(workspace).await?,
        })
    }
}

fn key_view(record: keys::KeyRecord) -> ReceiptKeyView {
    ReceiptKeyView {
        key_id: record.key_id,
        public_key: record.public_key,
        label: record.label,
        trusted: record.trusted,
        created_at: record.created_at,
        last_signed_at: record.last_signed_at,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ReceiptIndexEvent, ReceiptStoreError, check_spec_from_request, cursor_position,
        parse_verdict, workspace_engine,
    };
    use codedon_api::{ErrorCode, ReceiptCheckRequest};

    #[test]
    fn every_failure_maps_to_a_closed_code() {
        assert_eq!(
            ReceiptStoreError::NotFound {
                id: "rcpt_x".into()
            }
            .code(),
            ErrorCode::ReceiptNotFound
        );
        assert_eq!(
            ReceiptStoreError::Mismatch("x".into()).code(),
            ErrorCode::ReceiptVerdictMismatch
        );
        assert_eq!(
            ReceiptStoreError::Sealed("x".into()).code(),
            ErrorCode::ReceiptSealed
        );
        assert_eq!(
            ReceiptStoreError::NotesConflict("x".into()).code(),
            ErrorCode::ReceiptNotesConflict
        );
        assert_eq!(
            ReceiptStoreError::RecheckUnavailable("x".into()).code(),
            ErrorCode::ReceiptArtifactDrifted
        );
    }

    #[test]
    fn the_claim_is_copied_verbatim_never_invented() {
        let spec = check_spec_from_request(&ReceiptCheckRequest {
            id: "test".to_string(),
            argv: vec!["cargo".to_string(), "test".to_string()],
            cwd: None,
            timeout_s: Some(900),
            format: Some("cargo-text".to_string()),
            required: Some(true),
            why: Some("why".to_string()),
            what_would_verify: Some("what".to_string()),
            estimate_s: Some(40),
        });
        assert_eq!(spec.argv, vec!["cargo", "test"]);
        assert_eq!(spec.estimate_s, Some(40));
        assert!(spec.required);
    }

    #[test]
    fn cursors_round_trip() {
        assert_eq!(cursor_position("cursor:42"), Some(42));
        assert_eq!(cursor_position("42"), None);
    }

    #[test]
    fn verdict_strings_are_closed() {
        assert!(parse_verdict("verified").is_some());
        assert!(parse_verdict("VERIFIED").is_none());
        assert!(parse_verdict("unknown").is_none());
    }

    #[test]
    fn the_workspace_engine_detection_is_conservative() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root =
            codedon_model::AbsolutePath::parse_host(&dir.path().to_string_lossy()).expect("root");
        assert_eq!(workspace_engine(&root), "unknown");
        std::fs::write(dir.path().join("Cargo.toml"), "[package]").expect("write");
        assert_eq!(workspace_engine(&root), "rust");
    }

    #[test]
    fn an_index_event_round_trips() {
        let event = ReceiptIndexEvent {
            schema: super::INDEX_SCHEMA.to_string(),
            at: "2026-12-02T11:41:42.000Z".to_string(),
            id: "rcpt_x".to_string(),
            op: "created".to_string(),
            verdict: Some("partial".to_string()),
            commit: None,
            detail: None,
        };
        let line = serde_json::to_string(&event).expect("json");
        assert_eq!(
            serde_json::from_str::<ReceiptIndexEvent>(&line).expect("parse"),
            event
        );
    }
}
