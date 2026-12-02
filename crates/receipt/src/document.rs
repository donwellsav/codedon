//! The dual reader: one entry point for a `receipt/1` or `receipt/2` document.
//!
//! B2 never writes v1 again, but the store contains v1 documents and a signed document must never
//! be silently re-interpreted by another schema's rules. [`ReceiptDocument::parse`] reads the
//! `schema` field first and dispatches; an unknown schema or version is refused
//! (`receipt_schema_unsupported`), never guessed.
//!
//! A v1 document is **upcast into the v2 view for display only**. The upcast names what v1 cannot
//! express (the actionable rows, per-evidence capture times, the suite pin) in `limitations`
//! instead of inventing values; verification of a v1 document still runs the v1 derivation and
//! compares the whole v1 verdict (research §4.1, §4.3 case 19).

use codedon_model::ReceiptId;
use codedon_model::time::Timestamp;
use serde_json::Value;

use crate::model::{
    ClaimKind, Collection, EvidenceKind, EvidenceStatus, EvidenceTier, Limits, Material, Reason,
    Receipt, ReceiptSubject, Seal, Signing, Task, Tool, Unverified, Verdict, WorkspaceRef,
};
use crate::reason::{ReasonCode, Severity};
use crate::{v1, verdict};

/// A parsed receipt of either schema.
#[derive(Debug, Clone, PartialEq)]
pub enum ReceiptDocument {
    /// A `receipt/1` document (read-only; verified by the v1 rules).
    V1(Box<v1::Receipt>),
    /// A `receipt/2` document.
    V2(Box<Receipt>),
}

/// Why a document could not be read as either schema.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SchemaError {
    /// The document is not valid JSON.
    #[error("not a JSON document: {0}")]
    Json(String),
    /// The `schema` value is unknown to this build.
    #[error("unsupported receipt schema `{schema}`")]
    Unsupported {
        /// The schema string found.
        schema: String,
    },
    /// The schema version is unknown to this build.
    #[error("unsupported receipt schema_version `{version}`")]
    UnsupportedVersion {
        /// The version string found.
        version: String,
    },
    /// The document does not match its own schema.
    #[error("malformed {schema} document: {detail}")]
    Malformed {
        /// The schema that was attempted.
        schema: String,
        /// The parse/validation detail.
        detail: String,
    },
}

impl ReceiptDocument {
    /// Read a receipt of either schema.
    pub fn parse(bytes: &[u8]) -> Result<Self, SchemaError> {
        let value: Value =
            serde_json::from_slice(bytes).map_err(|error| SchemaError::Json(error.to_string()))?;
        Self::from_value(value)
    }

    /// Read a parsed JSON value of either schema.
    pub fn from_value(value: Value) -> Result<Self, SchemaError> {
        let schema = value
            .get("schema")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        match schema.as_str() {
            crate::model::RECEIPT_SCHEMA => {
                let version = value
                    .get("schema_version")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if version != crate::model::SCHEMA_VERSION {
                    return Err(SchemaError::UnsupportedVersion { version });
                }
                let receipt: Receipt =
                    serde_json::from_value(value).map_err(|error| SchemaError::Malformed {
                        schema: schema.clone(),
                        detail: error.to_string(),
                    })?;
                Ok(Self::V2(Box::new(receipt)))
            }
            v1::RECEIPT_SCHEMA => {
                let receipt: v1::Receipt =
                    serde_json::from_value(value).map_err(|error| SchemaError::Malformed {
                        schema: schema.clone(),
                        detail: error.to_string(),
                    })?;
                Ok(Self::V1(Box::new(receipt)))
            }
            other => Err(SchemaError::Unsupported {
                schema: other.to_string(),
            }),
        }
    }

    /// The source schema string (`codedon.dev/receipt/1` or `/2`).
    #[must_use]
    pub fn schema(&self) -> &str {
        match self {
            Self::V1(receipt) => receipt.schema.as_str(),
            Self::V2(receipt) => receipt.schema.as_str(),
        }
    }

    /// True for a receipt/2 document.
    #[must_use]
    pub fn is_v2(&self) -> bool {
        matches!(self, Self::V2(_))
    }

    /// The receipt id.
    #[must_use]
    pub fn id(&self) -> &ReceiptId {
        match self {
            Self::V1(receipt) => &receipt.id,
            Self::V2(receipt) => &receipt.id,
        }
    }

    /// When the receipt was created.
    #[must_use]
    pub fn created_at(&self) -> Timestamp {
        match self {
            Self::V1(receipt) => receipt.created_at,
            Self::V2(receipt) => receipt.created_at,
        }
    }

    /// The stored document as JSON (the predicate body of the export).
    #[must_use]
    pub fn stored_value(&self) -> Value {
        match self {
            Self::V1(receipt) => serde_json::to_value(receipt).unwrap_or(Value::Null),
            Self::V2(receipt) => serde_json::to_value(receipt).unwrap_or(Value::Null),
        }
    }

    /// The derived verdict in the receipt/2 shape (the v1 legacy derivation is projected).
    #[must_use]
    pub fn derived_verdict(&self) -> Verdict {
        match self {
            Self::V1(receipt) => {
                let derived = v1::derive(receipt);
                project_v1(receipt, V1View::from_derived(&derived))
            }
            Self::V2(receipt) => verdict::derive(receipt).to_verdict(),
        }
    }

    /// True when the stored verdict is the derivation of the document's own fields.
    #[must_use]
    pub fn matches_stored(&self) -> bool {
        match self {
            Self::V1(receipt) => v1::verify(receipt).is_ok(),
            Self::V2(receipt) => verdict::verify(receipt).is_ok(),
        }
    }

    /// The SHA-256 of the stored verdict in its own schema (the seal's fingerprint).
    #[must_use]
    pub fn stored_verdict_digest(&self) -> String {
        match self {
            Self::V1(receipt) => v1::verdict::verdict_digest(&receipt.verdict),
            Self::V2(receipt) => verdict::verdict_digest(&receipt.verdict),
        }
    }

    /// The SHA-256 of the derived verdict in its own schema (compare with
    /// [`Self::stored_verdict_digest`]).
    #[must_use]
    pub fn derived_verdict_digest(&self) -> String {
        match self {
            Self::V1(receipt) => {
                let derived = v1::derive(receipt);
                v1::verdict::verdict_digest(&derived.to_verdict())
            }
            Self::V2(receipt) => verdict::derive(receipt).digest(),
        }
    }

    /// The receipt as the receipt/2 view (a clone for v2; an upcast for v1).
    #[must_use]
    pub fn view(&self) -> Receipt {
        match self {
            Self::V1(receipt) => upcast_v1(receipt),
            Self::V2(receipt) => (**receipt).clone(),
        }
    }

    /// True when the document is a receipt/1 document (the UI must say "pre-v2").
    #[must_use]
    pub fn pre_v2(&self) -> bool {
        matches!(self, Self::V1(_))
    }
}

/// The result of verifying a document: three separate facts, kept separate.
#[derive(Debug, Clone, PartialEq)]
pub struct DocumentVerification {
    /// The derived verdict (v2 shape; a v1 projection for v1 documents).
    pub derived: Verdict,
    /// The stored verdict (v2 shape; a v1 projection for v1 documents).
    pub stored: Verdict,
    /// True when the stored verdict equals the derivation.
    pub matches_stored: bool,
    /// The SHA-256 of the stored verdict in its source schema.
    pub stored_digest: String,
    /// The SHA-256 of the derivation in its source schema.
    pub derived_digest: String,
    /// The mismatch detail, when the seal does not match.
    pub detail: Option<String>,
}

impl ReceiptDocument {
    /// Verify the seal: re-derive and compare the whole verdict.
    #[must_use]
    pub fn verify(&self) -> DocumentVerification {
        match self {
            Self::V1(receipt) => {
                let detail = v1::verify(receipt).err().map(|error| error.detail);
                let derived = project_v1(receipt, V1View::from_derived(&v1::derive(receipt)));
                let stored = project_v1(receipt, V1View::from_stored(&receipt.verdict));
                DocumentVerification {
                    matches_stored: detail.is_none(),
                    derived,
                    stored,
                    stored_digest: self.stored_verdict_digest(),
                    derived_digest: self.derived_verdict_digest(),
                    detail,
                }
            }
            Self::V2(receipt) => {
                let detail = verdict::verify(receipt).err().map(|error| error.detail);
                DocumentVerification {
                    matches_stored: detail.is_none(),
                    derived: verdict::derive(receipt).to_verdict(),
                    stored: receipt.verdict.clone(),
                    stored_digest: self.stored_verdict_digest(),
                    derived_digest: self.derived_verdict_digest(),
                    detail,
                }
            }
        }
    }
}

/// The v1 verdict fields a projection reads (either the derivation or the seal).
struct V1View<'a> {
    state: codedon_model::ReceiptVerdict,
    coverage: &'a v1::Coverage,
    independence: &'a v1::Independence,
    freshness: &'a v1::Freshness,
    contradictions: &'a [String],
    reasons: &'a [v1::Reason],
    unverified: &'a [String],
    admissibility: &'a v1::Admissibility,
    prose_used_as_evidence: bool,
}

impl<'a> V1View<'a> {
    fn from_derived(derived: &'a v1::DerivedVerdict) -> Self {
        Self {
            state: derived.state,
            coverage: &derived.coverage,
            independence: &derived.independence,
            freshness: &derived.freshness,
            contradictions: &derived.contradictions,
            reasons: &derived.reasons,
            unverified: &derived.unverified,
            admissibility: &derived.admissibility,
            prose_used_as_evidence: derived.prose_used_as_evidence,
        }
    }

    fn from_stored(stored: &'a v1::Verdict) -> Self {
        Self {
            state: stored.state,
            coverage: &stored.coverage,
            independence: &stored.independence,
            freshness: &stored.freshness,
            contradictions: &stored.contradictions,
            reasons: &stored.reasons,
            unverified: &stored.unverified,
            admissibility: &stored.admissibility,
            prose_used_as_evidence: stored.prose_used_as_evidence,
        }
    }
}

fn upcast_v1(receipt: &v1::Receipt) -> Receipt {
    let derived = v1::derive(receipt);

    let mut limitations = receipt.limitations.clone();
    limitations.push(
        "this receipt was issued before the actionable verdict fields existed (receipt/1); \
         re-issue it to get not-run/unverified rows with what-would-verify and estimates"
            .to_string(),
    );
    limitations.push(
        "receipt/1 did not record per-evidence capture times; freshness is the recorded verdict's \
         claim, not a derivation"
            .to_string(),
    );
    if receipt.verdict.admissibility.test_files_touched_by_producer {
        limitations.push(
            "receipt/1 recorded test-file edits as a boolean; the affected paths were not recorded"
                .to_string(),
        );
    }
    let bounds = receipt.verdict.admissibility.test_files_touched_by_producer;
    Receipt {
        schema: crate::model::RECEIPT_SCHEMA.to_string(),
        schema_version: crate::model::SCHEMA_VERSION.to_string(),
        id: receipt.id.clone(),
        created_at: receipt.created_at,
        tool: Tool {
            name: receipt.tool.name.clone(),
            version: receipt.tool.version.clone(),
            binary_sha256: receipt.tool.binary_sha256.clone(),
        },
        workspace: WorkspaceRef {
            // receipt/1 had no workspace id: the root is the only stable name it recorded.
            id: format!("root:{}", receipt.workspace.root),
            root: receipt.workspace.root.clone(),
            name: receipt.workspace.name.clone(),
            engine: receipt.workspace.engine.clone(),
        },
        subject: ReceiptSubject {
            commit: receipt.subject.commit.clone(),
            tree: receipt.subject.tree.clone(),
            base_commit: receipt.subject.base_commit.clone(),
            dirty: receipt.subject.dirty,
            artifact_sha256: receipt.subject.artifact_sha256.clone(),
            materials: receipt
                .subject
                .materials
                .iter()
                .map(|material| Material {
                    path: material.path.clone(),
                    sha256: material.sha256.clone(),
                })
                .collect(),
        },
        task: Task {
            id: receipt.task.id.clone(),
            intent: receipt.task.intent.clone(),
            scope: receipt.task.scope.clone(),
        },
        claim: crate::model::Claim {
            outcome: receipt.claim.outcome.clone(),
            kind: ClaimKind::parse(&receipt.claim.kind),
            truth_condition: receipt.claim.truth_condition.clone(),
            does: receipt.claim.does.clone(),
            does_not: receipt.claim.does_not.clone(),
            required_checks: receipt.claim.required_checks.clone(),
        },
        checks: Vec::new(),
        evidence: receipt
            .evidence
            .iter()
            .map(|evidence| crate::model::Evidence {
                id: evidence.id.clone(),
                check_id: evidence.check_id.clone(),
                kind: match evidence.kind {
                    v1::EvidenceKind::Test => EvidenceKind::Test,
                    v1::EvidenceKind::Build => EvidenceKind::Build,
                    v1::EvidenceKind::AgentTurn => EvidenceKind::AgentTurn,
                    v1::EvidenceKind::Command => EvidenceKind::Command,
                    v1::EvidenceKind::UiAction => EvidenceKind::UiAction,
                    v1::EvidenceKind::Approval => EvidenceKind::Approval,
                    v1::EvidenceKind::Prose => EvidenceKind::Prose,
                },
                status: match evidence.status {
                    v1::EvidenceStatus::Passed => EvidenceStatus::Passed,
                    v1::EvidenceStatus::Failed => EvidenceStatus::Failed,
                    v1::EvidenceStatus::Errored => EvidenceStatus::Errored,
                    v1::EvidenceStatus::NotRun => EvidenceStatus::NotRun,
                    v1::EvidenceStatus::Unavailable => EvidenceStatus::Unavailable,
                    v1::EvidenceStatus::Unknown => EvidenceStatus::Unknown,
                },
                tier: match evidence.tier {
                    v1::EvidenceTier::T1 => EvidenceTier::T1,
                    v1::EvidenceTier::T2 => EvidenceTier::T2,
                    v1::EvidenceTier::T3 => EvidenceTier::T3,
                    v1::EvidenceTier::T4 => EvidenceTier::T4,
                    v1::EvidenceTier::T5 => EvidenceTier::T5,
                },
                tool: evidence.tool.clone(),
                argv: evidence.argv.clone(),
                exit_code: evidence.exit_code,
                duration_ms: evidence.duration_ms,
                stdout_sha256: evidence.stdout_sha256.clone(),
                stderr_sha256: evidence.stderr_sha256.clone(),
                format: evidence.format.clone(),
                detail: evidence.detail.clone(),
                artifact_sha256: evidence.artifact_sha256.clone(),
                stochastic: evidence.stochastic,
                run: evidence.run,
                // v1 recorded no per-evidence capture time; use the document creation time and say
                // so in `limitations` (the freshness above is the recorded claim, not a derivation).
                captured_at: receipt.created_at,
                required: true,
                output_truncated: false,
                producer: crate::model::Producer {
                    role: match evidence.producer.role {
                        v1::ProducerRole::Verifier => crate::model::ProducerRole::Verifier,
                        v1::ProducerRole::Agent => crate::model::ProducerRole::Agent,
                        v1::ProducerRole::Human => crate::model::ProducerRole::Human,
                        v1::ProducerRole::External => crate::model::ProducerRole::External,
                    },
                    id: evidence.producer.id.clone(),
                    session: evidence.producer.session.clone(),
                },
            })
            .collect(),
        baseline: receipt
            .baseline
            .as_ref()
            .map(|baseline| crate::model::Baseline {
                base_commit: baseline.base_commit.clone(),
                checks: baseline
                    .checks
                    .iter()
                    .map(|check| crate::model::BaselineCheck {
                        id: check.id.clone(),
                        status: match check.status {
                            v1::EvidenceStatus::Passed => EvidenceStatus::Passed,
                            v1::EvidenceStatus::Failed => EvidenceStatus::Failed,
                            v1::EvidenceStatus::Errored => EvidenceStatus::Errored,
                            v1::EvidenceStatus::NotRun => EvidenceStatus::NotRun,
                            v1::EvidenceStatus::Unavailable => EvidenceStatus::Unavailable,
                            v1::EvidenceStatus::Unknown => EvidenceStatus::Unknown,
                        },
                        evidence_sha256: check.evidence_sha256.clone(),
                    })
                    .collect(),
                captured_at: baseline.captured_at,
                captured_by: baseline.captured_by.clone(),
                suite_sha256: None,
                suite_skip_markers: Vec::new(),
                suite_files: Vec::new(),
                artifact_sha256: None,
            }),
        provenance: crate::model::Provenance {
            agent: receipt
                .provenance
                .agent
                .as_ref()
                .map(|agent| crate::model::AgentProvenance {
                    id: agent.id.clone(),
                    session: agent.session.clone(),
                    human: agent.human.clone(),
                }),
            model: receipt
                .provenance
                .model
                .as_ref()
                .map(|model| crate::model::ModelProvenance {
                    provider: model.provider.clone(),
                    id: model.id.clone(),
                    config_sha256: model.config_sha256.clone(),
                }),
            tools: receipt
                .provenance
                .tools
                .iter()
                .map(|tool| crate::model::ToolProvenance {
                    name: tool.name.clone(),
                    version: tool.version.clone(),
                    sha256: tool.sha256.clone(),
                })
                .collect(),
            approvals: receipt
                .provenance
                .approvals
                .iter()
                .map(|approval| crate::model::ApprovalProvenance {
                    action: approval.action.clone(),
                    approver: approval.approver.clone(),
                    policy_sha256: approval.policy_sha256.clone(),
                    nonce: approval.nonce.clone(),
                    at: approval.at,
                })
                .collect(),
            trace_id: receipt.provenance.trace_id.clone(),
        },
        admissibility: crate::model::AdmissibilityFacts {
            evaluator_locked: receipt.verdict.admissibility.evaluator_locked,
            suite_sha256: receipt.verdict.admissibility.suite_sha256.clone(),
            declared_suite_sha256: receipt.verdict.admissibility.declared_suite_sha256.clone(),
            test_files_touched_by_producer: if bounds {
                vec!["(paths were not recorded by receipt/1)".to_string()]
            } else {
                Vec::new()
            },
            skips_added: receipt.verdict.admissibility.skips_added,
            flaky: receipt.verdict.admissibility.flaky.clone(),
        },
        verdict: project_v1(receipt, V1View::from_derived(&derived)),
        collection: Collection::complete(receipt.created_at),
        sealed: Some(Seal {
            sealed_at: receipt.created_at,
            sealed_by: Some("codedon (receipt/1)".to_string()),
        }),
        recheck: None,
        limits: Limits::default(),
        limitations,
        signing: Signing {
            profile: receipt.signing.profile.clone(),
            status: receipt.signing.status.clone(),
            public_key: receipt.signing.public_key.clone(),
            key_id: receipt.signing.key_id.clone(),
            signature_b64: receipt.signing.signature_b64.clone(),
            signed_at: receipt.signing.signed_at,
            signed_payload_sha256: None,
            verified_at: None,
            verified_by: None,
        },
        links: crate::model::Links {
            commit: receipt.links.commit.clone(),
            pr: receipt.links.pr.clone(),
            workflow_receipt: receipt.links.workflow_receipt.clone(),
            attestation: receipt.links.attestation.clone(),
            previous_receipt: None,
            notes: None,
        },
    }
}

fn project_v1(receipt: &v1::Receipt, view: V1View<'_>) -> Verdict {
    let derived = view;
    let mut tally = crate::model::Tally::default();
    for evidence in &receipt.evidence {
        if evidence.kind == v1::EvidenceKind::Prose {
            continue;
        }
        if evidence.is_positive() {
            tally.positive += 1;
        } else if evidence.is_negative() {
            tally.negative += 1;
        } else {
            tally.neither += 1;
        }
    }

    let inadmissible: Vec<crate::model::Inadmissible> = v1::admissibility::evaluate(receipt)
        .undercut
        .into_iter()
        .map(|entry| crate::model::Inadmissible {
            evidence_id: entry.evidence_id,
            reason: entry.code,
            detail: entry.detail,
        })
        .collect();
    Verdict {
        state: derived.state,
        coverage: crate::model::Coverage {
            required: derived.coverage.required.clone(),
            run: derived.coverage.run.clone(),
            passed: derived.coverage.passed.clone(),
            failed: derived.coverage.failed.clone(),
            errored: derived.coverage.errored.clone(),
            not_run: derived
                .coverage
                .not_run
                .iter()
                .map(|check| crate::model::NotRun {
                    check_id: check.clone(),
                    why: "the required check did not run (receipt/1 recorded no reason)".to_string(),
                    what_would_verify: format!("run `{check}` and bind the evidence to this artefact"),
                    estimate_s: None,
                })
                .collect(),
            grade: derived.coverage.grade.clone(),
            ratio: derived.coverage.ratio,
        },
        independence: crate::model::Independence {
            grade: derived.independence.grade.clone(),
            oracle: derived.independence.oracle.clone(),
            producers: derived
                .independence
                .producers
                .iter()
                .map(|producer| crate::model::Producer {
                    role: match producer.role {
                        v1::ProducerRole::Verifier => crate::model::ProducerRole::Verifier,
                        v1::ProducerRole::Agent => crate::model::ProducerRole::Agent,
                        v1::ProducerRole::Human => crate::model::ProducerRole::Human,
                        v1::ProducerRole::External => crate::model::ProducerRole::External,
                    },
                    id: producer.id.clone(),
                    session: producer.session.clone(),
                })
                .collect(),
            distinct_sessions: derived.independence.distinct_sessions,
            oracle_editable_by_producer: derived.independence.oracle_editable_by_producer,
            best_tier: None,
        },
        freshness: crate::model::Freshness {
            artifact_sha256: derived.freshness.artifact_sha256.clone(),
            evidence_artifact_sha256: derived.freshness.evidence_artifact_sha256.clone(),
            age_s: derived.freshness.age_s,
            max_age_s: derived.freshness.max_age_s,
            stale: derived.freshness.stale,
        },
        contradictions: derived
            .contradictions
            .iter()
            .map(|detail| crate::model::Contradiction {
                check_id: "claim".to_string(),
                kind: crate::model::ContradictionKind::Negative,
                evidence_ids: Vec::new(),
                detail: detail.clone(),
            })
            .collect(),
        tally,
        reasons: derived
            .reasons
            .iter()
            .map(|reason| Reason {
                code: reason.code,
                severity: reason.severity,
                detail: reason.detail.clone(),
                evidence_ids: reason.evidence_ids.clone(),
            })
            .collect(),
        unverified: derived
            .unverified
            .iter()
            .map(|sentence| Unverified {
                check_id: "claim".to_string(),
                why: sentence.clone(),
                what_would_verify:
                    "re-issue the receipt as receipt/2 so the engine can record what would verify it"
                        .to_string(),
                estimate_s: None,
                owner: crate::model::Owner::Human,
            })
            .collect(),
        admissibility: crate::model::Admissibility {
            evaluator_locked: derived.admissibility.evaluator_locked,
            suite_sha256: derived.admissibility.suite_sha256.clone(),
            declared_suite_sha256: derived.admissibility.declared_suite_sha256.clone(),
            test_files_touched_by_producer: if derived.admissibility.test_files_touched_by_producer {
                vec!["(paths were not recorded by receipt/1)".to_string()]
            } else {
                Vec::new()
            },
            skips_added: derived.admissibility.skips_added,
            flaky: derived.admissibility.flaky.clone(),
            inadmissible,
        },
        prose_used_as_evidence: derived.prose_used_as_evidence,
        computed_by: "codedon-receipt/1 (legacy)".to_string(),
    }
}

/// The synthetic reason a v1 projection appends when a receipt/1's claim kind is outside the
/// receipt/2 vocabulary (the UI shows the raw value).
#[must_use]
pub fn legacy_kind_reason(kind: &str) -> Reason {
    Reason {
        code: ReasonCode::Malformed,
        severity: Severity::Info,
        detail: format!("claim kind `{kind}` is outside the receipt/2 vocabulary"),
        evidence_ids: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::{ReceiptDocument, SchemaError};

    #[test]
    fn a_v2_document_round_trips_through_the_dual_reader() {
        let receipt = crate::tests_support::sample_receipt();
        let bytes = serde_json::to_vec(&receipt).expect("serialize");
        let document = ReceiptDocument::parse(&bytes).expect("parse");
        assert!(document.is_v2());
        assert_eq!(document.id(), &receipt.id);
        assert!(document.matches_stored());
        assert_eq!(document.derived_verdict().state, receipt.verdict.state);
    }

    #[test]
    fn a_v1_document_is_readable_and_says_it_is_pre_v2() {
        let v1 = crate::tests_support::sample_v1_receipt();
        let bytes = serde_json::to_vec(&v1).expect("serialize");
        let document = ReceiptDocument::parse(&bytes).expect("parse");
        assert!(!document.is_v2());
        assert!(document.pre_v2());
        assert_eq!(document.schema(), crate::v1::RECEIPT_SCHEMA);
        assert!(document.matches_stored());
        let view = document.view();
        assert_eq!(view.schema, crate::model::RECEIPT_SCHEMA);
        assert!(
            view.limitations
                .iter()
                .any(|line| line.contains("pre-v2") || line.contains("receipt/1"))
        );
        assert!(view.checks.is_empty());
    }

    #[test]
    fn an_unknown_schema_is_refused() {
        let value = serde_json::json!({"schema": "codedon.dev/receipt/9", "id": "rcpt_x"});
        let error = ReceiptDocument::from_value(value).expect_err("unknown schema");
        assert!(matches!(error, SchemaError::Unsupported { .. }));
    }

    #[test]
    fn an_unknown_v2_schema_version_is_refused() {
        let mut value =
            serde_json::to_value(crate::tests_support::sample_receipt()).expect("value");
        value["schema_version"] = serde_json::json!("3.0.0");
        let error = ReceiptDocument::from_value(value).expect_err("unknown version");
        assert!(matches!(error, SchemaError::UnsupportedVersion { .. }));
    }

    #[test]
    fn a_malformed_v2_document_is_refused() {
        let mut value =
            serde_json::to_value(crate::tests_support::sample_receipt()).expect("value");
        value.as_object_mut().expect("object").remove("claim");
        let error = ReceiptDocument::from_value(value).expect_err("malformed");
        assert!(matches!(error, SchemaError::Malformed { .. }));
    }

    #[test]
    fn a_non_json_document_is_refused() {
        let error = ReceiptDocument::parse(b"not json").expect_err("json");
        assert!(matches!(error, SchemaError::Json(_)));
    }

    #[test]
    fn the_legacy_derivation_is_reported_against_the_legacy_digest() {
        let v1 = crate::tests_support::sample_v1_receipt();
        let document = ReceiptDocument::V1(Box::new(v1));
        let verification = document.verify();
        assert!(verification.matches_stored);
        assert_eq!(verification.derived_digest, verification.stored_digest);
    }
}
