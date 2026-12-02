//! The engine's receipt store: receipt/1 documents on disk, the derived verdict, and the
//! in-toto/DSSE/VSLA exports.
//!
//! # Shape
//!
//! One JSON file per receipt: `<data-dir>/receipts/<rcpt_…>.json`. The file is the receipt/1
//! document (`codedon-receipt` owns the schema); the engine adds nothing to it. The verdict in the
//! file is the **stored verdict**; every read re-derives it and reports `matches_stored`, so a
//! tampered file is a `contradicted` receipt rather than a trusted one.
//!
//! # What a receipt can claim
//!
//! The only receipt the engine can create is from an agent turn's T4 evidence
//! (`codedon_agents::TurnEvidence`). T4 proves the turn ran and what the adapter reported; the
//! verdict engine caps the claim accordingly (`partial`/`unverified` are expected outcomes, not
//! bugs). The limitation sentence is carried in the receipt's `limitations`, never dropped.
//!
//! The index row (`UpsertReceiptIndex`) makes the receipt list queryable from the database; the
//! list route itself re-reads the files (the engine's only durable copy) and reports what parses.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use codedon_agents::evidence::TurnEvidence;
use codedon_api::{
    ErrorCode, ReceiptClaimRequest, ReceiptCreateRequest, ReceiptExportResponse,
    ReceiptGetResponse, ReceiptListResponse, ReceiptSignRequest, ReceiptSignResponse,
    ReceiptSummary, ReceiptVerifyResponse,
};
use codedon_model::{ReceiptId, ReceiptVerdict, Timestamp, Workspace};
use codedon_receipt::model::{
    AgentProvenance, Claim, Evidence, EvidenceKind, EvidenceStatus, EvidenceTier, Producer,
    ProducerRole, Provenance, Receipt, ReceiptSubject, Task, Tool, WorkspaceRef,
};
use codedon_receipt::{
    derive, export_dsse, export_statement, sign_receipt, slsa_vsa, verify, verify_receipt,
};

/// Why a receipt operation failed (mapped to the closed wire vocabulary by the route layer).
#[derive(Debug)]
pub enum ReceiptStoreError {
    /// No receipt with that id (or it does not parse).
    NotFound {
        /// The id.
        id: String,
    },
    /// The receipt document is malformed for the operation.
    Malformed(String),
    /// The stored verdict does not match the re-derived one.
    Mismatch(String),
    /// The receipt is unsigned, so it cannot be exported as a signed envelope.
    Unsigned,
    /// A filesystem/IO failure.
    Io(String),
}

impl ReceiptStoreError {
    /// The closed wire code this failure maps to.
    #[must_use]
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::NotFound { .. } => ErrorCode::ReceiptNotFound,
            Self::Malformed(_) => ErrorCode::ReceiptMalformed,
            Self::Mismatch(_) => ErrorCode::ReceiptVerdictMismatch,
            Self::Unsigned => ErrorCode::ReceiptUnsigned,
            Self::Io(_) => ErrorCode::Internal,
        }
    }

    /// A sentence safe to show.
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::NotFound { id } => format!("no receipt `{id}`"),
            Self::Malformed(message) | Self::Mismatch(message) | Self::Io(message) => {
                message.clone()
            }
            Self::Unsigned => {
                "the receipt is unsigned; sign it before exporting a signed envelope".to_string()
            }
        }
    }
}

/// The engine's receipt store.
pub struct ReceiptStore {
    root: PathBuf,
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
    /// `<data-dir>/receipts`.
    #[must_use]
    pub fn new(
        data_dir: &codedon_model::AbsolutePath,
        writer: Option<codedon_storage::WriteHandle>,
    ) -> Arc<Self> {
        Arc::new(Self {
            root: PathBuf::from(data_dir.as_str()).join("receipts"),
            writer,
        })
    }

    /// The receipt file path.
    #[must_use]
    pub fn path_for(&self, id: &ReceiptId) -> PathBuf {
        self.root.join(format!("{}.json", id.as_str()))
    }

    fn malformed(context: &str, error: impl std::fmt::Display) -> ReceiptStoreError {
        ReceiptStoreError::Malformed(format!("{context}: {error}"))
    }

    async fn read(&self, id: &ReceiptId) -> Result<(Receipt, PathBuf), ReceiptStoreError> {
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
        let receipt: Receipt = serde_json::from_slice(&bytes).map_err(|error| {
            Self::malformed(
                &format!("{} is not a receipt/1 document", path.display()),
                error,
            )
        })?;
        if receipt.id != *id {
            return Err(ReceiptStoreError::Mismatch(format!(
                "the file names `{}` but contains `{}`",
                id.as_str(),
                receipt.id.as_str()
            )));
        }
        Ok((receipt, path))
    }

    async fn write(&self, receipt: &Receipt) -> Result<(), ReceiptStoreError> {
        tokio::fs::create_dir_all(&self.root)
            .await
            .map_err(|error| {
                ReceiptStoreError::Io(format!("cannot create the receipts dir: {error}"))
            })?;
        let path = self.path_for(&receipt.id);
        let bytes = serde_json::to_vec_pretty(receipt)
            .map_err(|error| Self::malformed("the receipt does not serialise", error))?;
        let temp = self.root.join(format!(".{}.tmp", receipt.id.as_str()));
        tokio::fs::write(&temp, &bytes).await.map_err(|error| {
            ReceiptStoreError::Io(format!("cannot write {}: {error}", temp.display()))
        })?;
        tokio::fs::rename(&temp, &path).await.map_err(|error| {
            ReceiptStoreError::Io(format!("cannot publish {}: {error}", path.display()))
        })?;
        Ok(())
    }

    async fn index_write(
        &self,
        receipt: &Receipt,
        workspace: Option<codedon_model::WorkspaceId>,
        sealed_at: Option<Timestamp>,
    ) {
        let Some(writer) = &self.writer else {
            return;
        };
        let path = self.path_for(&receipt.id);
        let Ok(path) = codedon_model::AbsolutePath::parse_host(&path.to_string_lossy()) else {
            tracing::warn!(receipt = %receipt.id, "receipts.index_path_invalid");
            return;
        };
        let row = codedon_storage::ReceiptIndexRecord {
            id: receipt.id.clone(),
            workspace_id: workspace,
            path,
            verdict: receipt.verdict.state,
            created_at: receipt.created_at,
            sealed_at,
        };
        if let Err(error) = writer
            .execute(codedon_storage::Write::UpsertReceiptIndex(row))
            .await
        {
            tracing::warn!(code = error.code(), "receipts.index_write_failed");
        }
    }

    /// `POST /v1/receipts` — build a draft from a turn's T4 evidence and derive its verdict.
    pub async fn create(
        &self,
        request: &ReceiptCreateRequest,
        workspace: &Workspace,
        evidence: TurnEvidence,
    ) -> Result<ReceiptGetResponse, ReceiptStoreError> {
        if let Some(turn) = &request.turn
            && turn != &evidence.turn_id
        {
            return Err(ReceiptStoreError::Malformed(format!(
                "the requested turn `{turn}` is not the session's most recent settled turn \
                 (`{}`); the engine's turn evidence is the latest settled turn",
                evidence.turn_id
            )));
        }
        let id = ReceiptId::mint();
        let created_at = codedon_agents::clock::now();
        let tool = Tool {
            name: "codedon".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            binary_sha256: None,
        };
        let workspace_ref = WorkspaceRef {
            root: workspace.root.path.as_str().to_string(),
            name: workspace.name.clone(),
            engine: "codedon".to_string(),
        };
        let subject = ReceiptSubject {
            commit: None,
            tree: None,
            base_commit: None,
            dirty: true,
            // The only artefact the turn produced and the engine hashed: the transcript.
            artifact_sha256: evidence.transcript_sha256.clone(),
            materials: Vec::new(),
        };
        let task = Task {
            id: evidence.turn_id.clone(),
            intent: request.claim.outcome.clone(),
            scope: evidence.changed_paths.clone(),
            kind: request.claim.kind.clone(),
        };
        let claim = claim_from_request(&request.claim);
        let mut receipt = Receipt::new_draft(
            id.clone(),
            created_at,
            tool,
            workspace_ref,
            subject,
            task,
            claim,
        );
        receipt.provenance = Provenance {
            agent: Some(AgentProvenance {
                id: evidence.adapter_version.clone(),
                session: Some(evidence.session.clone()),
                human: None,
            }),
            ..Provenance::default()
        };
        receipt.evidence = vec![turn_evidence(&evidence)];
        receipt.limitations = vec![
            evidence.limitation(),
            "the receipt was created from one agent turn; a claim that needs independent checks \
             stays below `verified` until a verifier re-runs them"
                .to_string(),
        ];
        let derived = derive(&receipt).to_verdict();
        receipt.verdict = derived;
        self.write(&receipt).await?;
        self.index_write(&receipt, Some(workspace.id.clone()), None)
            .await;
        let derived = derive(&receipt).to_verdict();
        Ok(ReceiptGetResponse {
            receipt: serde_json::to_value(&receipt)
                .map_err(|error| Self::malformed("the receipt does not serialise", error))?,
            derived: serde_json::to_value(&derived)
                .map_err(|error| Self::malformed("the verdict does not serialise", error))?,
            matches_stored: true,
        })
    }

    /// `GET /v1/receipts` — newest first, derived from the stored documents.
    pub async fn list(&self) -> Result<ReceiptListResponse, ReceiptStoreError> {
        let mut rows = Vec::new();
        let mut directory = match tokio::fs::read_dir(&self.root).await {
            Ok(directory) => directory,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(ReceiptListResponse {
                    receipts: Vec::new(),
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
            let Ok((receipt, path)) = self.read(&id).await else {
                tracing::warn!(receipt = %id, "receipts.list_skipped_unreadable");
                continue;
            };
            let sealed = verify(&receipt).is_ok();
            let sealed_at = if sealed { file_modified(&path) } else { None };
            rows.push(ReceiptSummary {
                id: receipt.id.clone(),
                verdict: receipt.verdict.state,
                intent: receipt.task.intent.clone(),
                claim: receipt.claim.outcome.clone(),
                created_at: receipt.created_at.format(),
                sealed_at: sealed_at.map(|timestamp| timestamp.format()),
                signing: receipt.signing.profile.clone(),
            });
        }
        rows.sort_by(|left, right| right.created_at.cmp(&left.created_at));
        Ok(ReceiptListResponse { receipts: rows })
    }

    /// `GET /v1/receipts/{id}` — the document verbatim, the re-derived verdict, and the comparison.
    pub async fn get(&self, id: &ReceiptId) -> Result<ReceiptGetResponse, ReceiptStoreError> {
        let (receipt, _path) = self.read(id).await?;
        let matches_stored = verify(&receipt).is_ok();
        let derived = derive(&receipt).to_verdict();
        Ok(ReceiptGetResponse {
            receipt: serde_json::to_value(&receipt)
                .map_err(|error| Self::malformed("the receipt does not serialise", error))?,
            derived: serde_json::to_value(&derived)
                .map_err(|error| Self::malformed("the verdict does not serialise", error))?,
            matches_stored,
        })
    }

    /// `POST /v1/receipts/{id}/verify` — re-derive, and seal (record `sealed_at`) when it matches.
    ///
    /// `matches_stored:false` is a **result**, not an error: the re-derived verdict differs from
    /// the sealed one, which is exactly what "the receipt was tampered with" looks like. The route
    /// answers 200 with that flag; `ReceiptVerdictMismatch` is only for a file that contradicts its
    /// own name.
    pub async fn verify(&self, id: &ReceiptId) -> Result<ReceiptVerifyResponse, ReceiptStoreError> {
        let (receipt, _path) = self.read(id).await?;
        let matches_stored = match verify(&receipt) {
            Ok(derived) => {
                let sealed_at = codedon_agents::clock::now();
                self.index_write(&receipt, None, Some(sealed_at)).await;
                derived
            }
            Err(mismatch) => {
                tracing::info!(receipt = %id, detail = %mismatch.detail, "receipts.verdict_mismatch");
                derive(&receipt)
            }
        };
        Ok(ReceiptVerifyResponse {
            state: matches_stored.state,
            matches_stored: verify(&receipt).is_ok(),
            reasons: matches_stored
                .reasons
                .iter()
                .map(|reason| reason.code.as_str().to_string())
                .collect(),
        })
    }

    /// `POST /v1/receipts/{id}/export` — in-toto Statement v1 + DSSE (VSA only when verified).
    pub async fn export(&self, id: &ReceiptId) -> Result<ReceiptExportResponse, ReceiptStoreError> {
        let (receipt, _path) = self.read(id).await?;
        let statement = export_statement(&receipt);
        let dsse = export_dsse(&receipt);
        let vsa = if receipt.verdict.state == ReceiptVerdict::Verified {
            slsa_vsa(&receipt)
        } else {
            None
        };
        Ok(ReceiptExportResponse {
            statement: serde_json::to_value(statement)
                .map_err(|error| Self::malformed("the statement does not serialise", error))?,
            dsse: serde_json::to_value(dsse)
                .map_err(|error| Self::malformed("the DSSE envelope does not serialise", error))?,
            vsa,
        })
    }

    /// `POST /v1/receipts/{id}/sign` — minisign the stored bytes, then prove the signature.
    pub async fn sign(
        &self,
        id: &ReceiptId,
        request: &ReceiptSignRequest,
    ) -> Result<ReceiptSignResponse, ReceiptStoreError> {
        let (mut receipt, _path) = self.read(id).await?;
        let key = Path::new(&request.secret_key_path);
        let signing = sign_receipt(&receipt, key)
            .map_err(|error| ReceiptStoreError::Malformed(error.to_string()))?;
        receipt.signing = signing;
        let verified = verify_receipt(&receipt).is_ok();
        self.write(&receipt).await?;
        Ok(ReceiptSignResponse {
            signing: serde_json::to_value(&receipt.signing)
                .map_err(|error| Self::malformed("the signing block does not serialise", error))?,
            verified,
        })
    }
}

fn claim_from_request(request: &ReceiptClaimRequest) -> Claim {
    Claim {
        outcome: request.outcome.clone(),
        kind: request.kind.clone(),
        truth_condition: request.truth_condition.clone(),
        does: Vec::new(),
        does_not: Vec::new(),
        required_checks: request.required_checks.clone(),
    }
}

/// Build the receipt evidence record from the T4 turn draft.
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
        artifact_sha256: Some(evidence.transcript_sha256.clone()),
        // An agent turn is not a deterministic re-runnable check.
        stochastic: true,
        run: None,
        producer: Producer {
            role: ProducerRole::Agent,
            id: evidence.harness.clone(),
            session: Some(evidence.session.clone()),
        },
    }
}

fn file_modified(path: &Path) -> Option<Timestamp> {
    let modified: SystemTime = std::fs::metadata(path).ok()?.modified().ok()?;
    let millis = modified
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()?
        .as_millis();
    let millis = i64::try_from(millis).ok()?;
    Timestamp::from_unix_millis(millis).ok()
}

#[cfg(test)]
mod tests {
    use super::{ReceiptStoreError, claim_from_request};
    use codedon_api::{ErrorCode, ReceiptClaimRequest};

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
            ReceiptStoreError::Unsigned.code(),
            ErrorCode::ReceiptUnsigned
        );
    }

    #[test]
    fn the_claim_is_copied_verbatim_never_invented() {
        let claim = claim_from_request(&ReceiptClaimRequest {
            outcome: "the split is fixed".to_string(),
            kind: "behaviour".to_string(),
            truth_condition: "the suite passes".to_string(),
            required_checks: vec!["test".to_string()],
        });
        assert_eq!(claim.outcome, "the split is fixed");
        assert_eq!(claim.required_checks, vec!["test".to_string()]);
        assert!(claim.does.is_empty());
    }
}
