//! The derived verdict: the nine rules from `receipt-design.md`, as explicit steps.
//!
//! A verdict is **derived, never authored**. `derive` is the only producer; the stored `verdict`
//! block is a seal-time snapshot that a later `verify` re-derives and compares (`VerdictMismatch`).
//!
//! The rules, in the order they are applied (rule numbers are `receipt-design.md`'s):
//!
//! 1. prose is never evidence (T5 removed before anything else);
//! 2. admissibility precedes status (undercutters from [`crate::v1::admissibility`] remove records);
//! 3. contradiction dominates (one admissible negative forces `contradicted`);
//! 4. coverage ceilings (any required check not run/errored caps at `partial`);
//! 5. independence floor per claim kind (agent-only evidence caps at `partial`);
//! 6. stochastic checks need ≥3 agreeing runs;
//! 7. every downgrade records a closed [`crate::reason::ReasonCode`];
//! 8. waivers never promote (an approval-only receipt stays `partial`);
//! 9. there is no probability field, ever.
//!
//! There is no branch in this module that turns prose into a positive: the only path to `verified`
//! requires an admissible, independent, fresh, fully-covered positive evidence set.

use std::collections::{BTreeMap, BTreeSet};

use codedon_model::ReceiptVerdict;

use crate::reason::{ReasonCode, Severity};
use crate::v1::admissibility::{self, AdmissibilityOutcome};
use crate::v1::model::{
    Admissibility, Coverage, Evidence, Freshness, Independence, Producer, Reason, Receipt, Verdict,
};

/// The evaluator identity recorded in every derived verdict.
pub const COMPUTED_BY: &str = "codedon-receipt/1";

/// A derived verdict (the same shape as the stored `verdict` block).
#[derive(Debug, Clone, PartialEq)]
pub struct DerivedVerdict {
    /// The five-state derived verdict.
    pub state: ReceiptVerdict,
    /// The coverage facts.
    pub coverage: Coverage,
    /// The independence facts.
    pub independence: Independence,
    /// The freshness facts.
    pub freshness: Freshness,
    /// Contradictions found.
    pub contradictions: Vec<String>,
    /// Why the state is what it is.
    pub reasons: Vec<Reason>,
    /// What is not verified and what would verify it.
    pub unverified: Vec<String>,
    /// The admissibility facts.
    pub admissibility: Admissibility,
    /// Always false on a derived verdict (the guard reads it).
    pub prose_used_as_evidence: bool,
    /// The evaluator identity.
    pub computed_by: String,
}

impl DerivedVerdict {
    /// Project the derivation into the stored wire shape.
    #[must_use]
    pub fn to_verdict(&self) -> Verdict {
        Verdict {
            state: self.state,
            coverage: self.coverage.clone(),
            independence: self.independence.clone(),
            freshness: self.freshness.clone(),
            contradictions: self.contradictions.clone(),
            reasons: self.reasons.clone(),
            unverified: self.unverified.clone(),
            admissibility: self.admissibility.clone(),
            prose_used_as_evidence: self.prose_used_as_evidence,
            computed_by: self.computed_by.clone(),
        }
    }

    /// True when the stored verdict is exactly this derivation (the seal's integrity check).
    ///
    /// B2 widens this from the seven fields the shipped port compared to the **whole** verdict:
    /// editing `verdict.reasons`, `unverified`, `contradictions`, the coverage detail sets or
    /// `freshness` used to leave verification green (research §3.3 D1). A reader of a signed
    /// document must never accept a silently rewritten display block.
    #[must_use]
    pub fn matches(&self, stored: &Verdict) -> bool {
        self.to_verdict() == *stored
    }
}

/// Why a receipt failed verification.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the stored verdict does not match the re-derived one: {detail}")]
pub struct VerdictMismatch {
    /// What differs.
    pub detail: String,
}

/// The empty verdict a draft carries before anything has been collected.
#[must_use]
pub fn empty_verdict() -> Verdict {
    Verdict {
        state: ReceiptVerdict::Unverified,
        coverage: Coverage {
            grade: "none".to_string(),
            ratio: 0.0,
            ..Coverage::default()
        },
        independence: Independence {
            grade: "none".to_string(),
            ..Independence::default()
        },
        freshness: Freshness::default(),
        contradictions: Vec::new(),
        reasons: vec![Reason {
            code: ReasonCode::NotChecked,
            severity: Severity::Info,
            detail: "no evidence has been collected yet".to_string(),
            evidence_ids: Vec::new(),
        }],
        unverified: vec!["nothing has been checked yet".to_string()],
        admissibility: Admissibility::default(),
        prose_used_as_evidence: false,
        computed_by: COMPUTED_BY.to_string(),
    }
}

fn reason(code: ReasonCode, detail: impl Into<String>, evidence_ids: Vec<String>) -> Reason {
    Reason {
        code,
        severity: code.severity(),
        detail: detail.into(),
        evidence_ids,
    }
}

/// The independence floor applies to these claim kinds.
fn needs_independent_oracle(claim_kind: &str) -> bool {
    matches!(
        claim_kind,
        "behaviour" | "regression" | "performance" | "spec"
    )
}

fn is_strong(tier: crate::v1::model::EvidenceTier) -> bool {
    matches!(
        tier,
        crate::v1::model::EvidenceTier::T1
            | crate::v1::model::EvidenceTier::T2
            | crate::v1::model::EvidenceTier::T3
    )
}

/// Derive the verdict of a receipt.
#[must_use]
pub fn derive(receipt: &Receipt) -> DerivedVerdict {
    let outcome: AdmissibilityOutcome = admissibility::evaluate(receipt);
    let undercut_ids: BTreeSet<&str> = outcome
        .undercut
        .iter()
        .map(|undercut| undercut.evidence_id.as_str())
        .collect();

    // Rule 1 + rule 2: T5 prose is never evidence; undercut records are removed before the tally.
    let considered: Vec<&Evidence> = receipt
        .evidence
        .iter()
        .filter(|evidence| evidence.kind != crate::v1::model::EvidenceKind::Prose)
        .filter(|evidence| !undercut_ids.contains(evidence.id.as_str()))
        .collect();
    let prose_only = !receipt.evidence.is_empty()
        && receipt.evidence.iter().all(|evidence| {
            evidence.kind == crate::v1::model::EvidenceKind::Prose
                || undercut_ids.contains(evidence.id.as_str())
        });
    let any_undercut = !outcome.undercut.is_empty() || !outcome.global_reasons.is_empty();

    let mut reasons: Vec<Reason> = Vec::new();
    for (code, detail) in &outcome.global_reasons {
        reasons.push(reason(*code, detail.clone(), Vec::new()));
    }
    for undercut in &outcome.undercut {
        reasons.push(reason(
            undercut.code,
            undercut.detail.clone(),
            vec![undercut.evidence_id.clone()],
        ));
    }

    // Rule 4: the required set. The claim may name it; otherwise every check id that exists is
    // required (so a green claim cannot quietly ignore a check that was never run).
    let required: Vec<String> = if receipt.claim.required_checks.is_empty() {
        let mut ids: BTreeSet<String> = receipt
            .evidence
            .iter()
            .filter(|evidence| evidence.kind != crate::v1::model::EvidenceKind::Prose)
            .filter(|evidence| {
                evidence.kind.is_check()
                    || evidence.kind == crate::v1::model::EvidenceKind::Command
                    || evidence.kind == crate::v1::model::EvidenceKind::AgentTurn
            })
            .map(|evidence| evidence.check().to_string())
            .collect();
        if ids.is_empty() {
            ids.insert("claim".to_string());
        }
        ids.into_iter().collect()
    } else {
        receipt.claim.required_checks.clone()
    };

    let mut passed: BTreeMap<String, &Evidence> = BTreeMap::new();
    let mut failed: BTreeSet<String> = BTreeSet::new();
    let mut errored: BTreeSet<String> = BTreeSet::new();
    let mut unavailable: BTreeSet<String> = BTreeSet::new();
    for evidence in &considered {
        let check = evidence.check().to_string();
        match evidence.status {
            crate::v1::model::EvidenceStatus::Passed => {
                // A stochastic check's run disagreement is resolved below; keep the first pass.
                passed.entry(check).or_insert(evidence);
            }
            crate::v1::model::EvidenceStatus::Failed => {
                failed.insert(check);
            }
            crate::v1::model::EvidenceStatus::Errored => {
                errored.insert(check);
            }
            crate::v1::model::EvidenceStatus::Unavailable => {
                unavailable.insert(check);
            }
            crate::v1::model::EvidenceStatus::NotRun
            | crate::v1::model::EvidenceStatus::Unknown => {}
        }
    }

    let run: BTreeSet<String> = passed
        .keys()
        .cloned()
        .chain(failed.iter().cloned())
        .chain(errored.iter().cloned())
        .collect();
    let not_run: Vec<String> = required
        .iter()
        .filter(|check| !run.contains(*check))
        .cloned()
        .collect();
    let required_set: BTreeSet<&str> = required.iter().map(String::as_str).collect();
    let required_passed: BTreeSet<&str> = passed
        .keys()
        .map(String::as_str)
        .filter(|check| required_set.contains(check))
        .collect();
    let ratio = if required.is_empty() {
        0.0
    } else {
        required_passed.len() as f64 / required.len() as f64
    };
    let coverage_grade = if required.is_empty() {
        "none"
    } else if not_run.is_empty()
        && required_passed.len() == required.len()
        && !required_set
            .iter()
            .any(|check| failed.contains(*check) || errored.contains(*check))
    {
        "full"
    } else if !required_passed.is_empty() || !run.is_empty() {
        "partial"
    } else {
        "none"
    };
    let coverage = Coverage {
        required: required.clone(),
        run: run.iter().cloned().collect(),
        passed: passed.keys().cloned().collect(),
        failed: failed.iter().cloned().collect(),
        errored: errored.iter().cloned().collect(),
        not_run,
        grade: coverage_grade.to_string(),
        ratio,
    };

    // Rule 3: contradiction dominates.
    let mut contradictions = Vec::new();
    for check in &failed {
        contradictions.push(format!("check `{check}` failed"));
    }
    for check in &errored {
        contradictions.push(format!("check `{check}` errored"));
    }
    if !contradictions.is_empty() {
        for check in &failed {
            reasons.push(reason(
                ReasonCode::NegativeEvidence,
                format!("check `{check}` failed"),
                Vec::new(),
            ));
        }
        for check in &errored {
            reasons.push(reason(
                ReasonCode::Errored,
                format!("check `{check}` errored"),
                Vec::new(),
            ));
        }
        return finish(
            ReceiptVerdict::Contradicted,
            coverage,
            independence_of(receipt, &passed),
            freshness_of(receipt),
            contradictions,
            reasons,
            Vec::new(),
            outcome.facts,
        );
    }

    // Rule 6: a stochastic check needs ≥3 agreeing runs; if its runs disagree, neither counts.
    let mut stochastic_cap = false;
    let mut stochastic_check_ids: BTreeSet<String> = BTreeSet::new();
    for evidence in &considered {
        if evidence.stochastic {
            stochastic_check_ids.insert(evidence.check().to_string());
        }
    }
    for check in &stochastic_check_ids {
        let runs: Vec<&Evidence> = considered
            .iter()
            .filter(|evidence| evidence.stochastic && evidence.check() == check)
            .copied()
            .collect();
        let agree = runs
            .iter()
            .filter(|evidence| evidence.status == crate::v1::model::EvidenceStatus::Passed)
            .count();
        let disagree = runs
            .iter()
            .filter(|evidence| evidence.status == crate::v1::model::EvidenceStatus::Failed)
            .count();
        if disagree > 0 {
            contradictions.push(format!("stochastic check `{check}` has disagreeing runs"));
            reasons.push(reason(
                ReasonCode::ConflictUnresolved,
                format!("stochastic check `{check}` produced both passes and failures"),
                runs.iter().map(|evidence| evidence.id.clone()).collect(),
            ));
        } else if agree < 3 {
            stochastic_cap = true;
            reasons.push(reason(
                ReasonCode::InsufficientRuns,
                format!("stochastic check `{check}` has {agree} agreeing runs (needs 3)"),
                runs.iter().map(|evidence| evidence.id.clone()).collect(),
            ));
        }
    }
    if !contradictions.is_empty() {
        return finish(
            ReceiptVerdict::Contradicted,
            coverage,
            independence_of(receipt, &passed),
            freshness_of(receipt),
            contradictions,
            reasons,
            Vec::new(),
            outcome.facts,
        );
    }

    // Rule 5: the independence floor.
    let independence = independence_of(receipt, &passed);
    let strong_passed: BTreeSet<&str> = passed
        .iter()
        .filter(|(_, evidence)| is_strong(evidence.tier) && !evidence.stochastic)
        .map(|(check, _)| check.as_str())
        .collect();
    let strong_covers_required = required_set
        .iter()
        .all(|check| strong_passed.contains(check))
        && !required_set.is_empty();

    // Rule 8: an approval/waiver never promotes; the claim is accepted by a human, not proven.
    let waiver = receipt
        .evidence
        .iter()
        .any(|evidence| evidence.kind == crate::v1::model::EvidenceKind::Approval);

    if passed.is_empty() {
        let mut unverified: Vec<String> = Vec::new();
        if any_undercut {
            unverified.push(
                "nothing admissible survived; restore a locked evaluator, the declared suite and a \
                 fresh artefact, then re-run the checks"
                    .to_string(),
            );
            return finish(
                ReceiptVerdict::Unassessable,
                coverage,
                independence,
                freshness_of(receipt),
                contradictions,
                reasons,
                unverified,
                outcome.facts,
            );
        }
        let state = if prose_only {
            reasons.push(reason(
                ReasonCode::ProseOnly,
                "only T5 prose was offered; prose is never evidence",
                Vec::new(),
            ));
            ReceiptVerdict::Unverified
        } else if !considered.is_empty()
            && considered
                .iter()
                .all(|evidence| evidence.status == crate::v1::model::EvidenceStatus::Unavailable)
        {
            unverified.push(
                "the tool the claim needs was unavailable; install it and re-run".to_string(),
            );
            reasons.push(reason(
                ReasonCode::ToolUnavailable,
                "the tool the claim needs was unavailable",
                Vec::new(),
            ));
            ReceiptVerdict::Unverified
        } else if receipt.baseline.is_none() && receipt.claim.kind != "build" {
            unverified.push("capture a pre-change baseline, then re-run the checks".to_string());
            reasons.push(reason(
                ReasonCode::BaselineAbsent,
                "no pre-change baseline was captured",
                Vec::new(),
            ));
            ReceiptVerdict::Unverified
        } else {
            unverified
                .push("run the required checks and bind the evidence to this artefact".to_string());
            reasons.push(reason(
                ReasonCode::NoEvidence,
                "no admissible evidence was collected",
                Vec::new(),
            ));
            ReceiptVerdict::Unverified
        };
        return finish(
            state,
            coverage,
            independence,
            freshness_of(receipt),
            contradictions,
            reasons,
            unverified,
            outcome.facts,
        );
    }

    // Positive evidence survives. Now every capping rule decides between verified and partial.
    let mut capped = stochastic_cap || waiver || any_undercut;
    if let Some(check) = unavailable.iter().next() {
        capped = true;
        reasons.push(reason(
            ReasonCode::ToolUnavailable,
            format!("check `{check}` could not run because its tool is unavailable"),
            Vec::new(),
        ));
    }
    if coverage.grade != "full" {
        capped = true;
        reasons.push(reason(
            ReasonCode::CoverageIncomplete,
            format!(
                "coverage is {} ({} of {} required checks passed)",
                coverage.grade,
                required_passed.len(),
                coverage.required.len()
            ),
            Vec::new(),
        ));
        if !coverage.not_run.is_empty() {
            reasons.push(reason(
                ReasonCode::NotRun,
                format!(
                    "required checks did not run: {}",
                    coverage.not_run.join(", ")
                ),
                Vec::new(),
            ));
        }
    }
    if waiver {
        reasons.push(reason(
            ReasonCode::WaiverAccepted,
            "a waiver/approval was recorded; it accepts the result but never verifies it",
            Vec::new(),
        ));
    }
    if needs_independent_oracle(&receipt.claim.kind) && !strong_covers_required {
        capped = true;
        let code = if independence.grade == "self_attested" {
            ReasonCode::SelfAttestedOnly
        } else {
            ReasonCode::IndependenceFloor
        };
        reasons.push(reason(
            code,
            format!(
                "the `{}` claim needs an oracle the producer could not edit; independence is `{}`",
                receipt.claim.kind, independence.grade
            ),
            Vec::new(),
        ));
    }
    if !independent_freshness(&receipt.verdict.freshness) {
        capped = true;
        reasons.push(reason(
            ReasonCode::StaleEvidence,
            "the evidence is stale",
            Vec::new(),
        ));
    }

    let mut unverified: Vec<String> = Vec::new();
    if capped {
        if coverage.grade != "full" {
            unverified.push(format!(
                "required checks still to run: {}",
                if coverage.not_run.is_empty() {
                    "none".to_string()
                } else {
                    coverage.not_run.join(", ")
                }
            ));
        }
        if !strong_covers_required {
            unverified.push(
                "an independent pass over every required check (T1/T2/T3) would verify it"
                    .to_string(),
            );
        }
        if any_undercut {
            unverified.push(
                "restore admissibility (locked evaluator, declared suite, fresh artefact)"
                    .to_string(),
            );
        }
        finish(
            ReceiptVerdict::Partial,
            coverage,
            independence,
            freshness_of(receipt),
            contradictions,
            reasons,
            unverified,
            outcome.facts,
        )
    } else {
        reasons.push(reason(
            ReasonCode::Ok,
            "every required check ran and passed with admissible independent evidence",
            passed
                .values()
                .map(|evidence| evidence.id.clone())
                .collect(),
        ));
        finish(
            ReceiptVerdict::Verified,
            coverage,
            independence,
            freshness_of(receipt),
            contradictions,
            reasons,
            unverified,
            outcome.facts,
        )
    }
}

fn independent_freshness(freshness: &Freshness) -> bool {
    match (freshness.age_s, freshness.max_age_s) {
        (Some(age), Some(max)) if max > 0 => !freshness.stale && age <= max,
        _ => !freshness.stale,
    }
}

fn independence_of(receipt: &Receipt, passed: &BTreeMap<String, &Evidence>) -> Independence {
    let mut producers: Vec<Producer> = Vec::new();
    let mut sessions: BTreeSet<&str> = BTreeSet::new();
    for evidence in passed.values() {
        if !producers
            .iter()
            .any(|producer| producer == &evidence.producer)
        {
            producers.push(evidence.producer.clone());
        }
        if let Some(session) = evidence.producer.session.as_deref() {
            sessions.insert(session);
        }
    }
    let all_agent = !producers.is_empty()
        && producers
            .iter()
            .all(|producer| producer.role == crate::v1::model::ProducerRole::Agent);
    let grade = if producers.is_empty() {
        "none"
    } else if all_agent {
        "self_attested"
    } else {
        "independent"
    };
    let oracle_editable = receipt.verdict.admissibility.test_files_touched_by_producer;
    Independence {
        grade: if !all_agent && oracle_editable {
            "same_session".to_string()
        } else {
            grade.to_string()
        },
        oracle: None,
        producers,
        distinct_sessions: sessions.len() as u32,
        oracle_editable_by_producer: oracle_editable,
    }
}

fn freshness_of(receipt: &Receipt) -> Freshness {
    let mut freshness = receipt.verdict.freshness.clone();
    freshness.artifact_sha256 = Some(receipt.subject.artifact_sha256.clone());
    freshness.evidence_artifact_sha256 = receipt
        .evidence
        .iter()
        .find(|evidence| evidence.is_positive())
        .and_then(|evidence| evidence.artifact_sha256.clone())
        .or_else(|| Some(receipt.subject.artifact_sha256.clone()));
    freshness.stale = !independent_freshness(&freshness);
    freshness
}

#[allow(clippy::too_many_arguments)]
fn finish(
    state: ReceiptVerdict,
    coverage: Coverage,
    independence: Independence,
    freshness: Freshness,
    contradictions: Vec<String>,
    reasons: Vec<Reason>,
    unverified: Vec<String>,
    admissibility: Admissibility,
) -> DerivedVerdict {
    DerivedVerdict {
        state,
        coverage,
        independence,
        freshness,
        contradictions,
        reasons,
        unverified,
        admissibility,
        prose_used_as_evidence: false,
        computed_by: COMPUTED_BY.to_string(),
    }
}

/// The SHA-256 of a stored verdict's canonical JSON (the seal comparison's evidence).
#[must_use]
pub fn verdict_digest(verdict: &Verdict) -> String {
    use sha2::Digest as _;
    let bytes = serde_json::to_vec(verdict).unwrap_or_default();
    hex::encode(sha2::Sha256::digest(&bytes))
}

/// True when the stored verdict is the derivation of the receipt's own fields.
#[must_use]
pub fn matches_stored(receipt: &Receipt) -> bool {
    verify(receipt).is_ok()
}

/// Re-derive and compare against the stored seal.
pub fn verify(receipt: &Receipt) -> Result<DerivedVerdict, VerdictMismatch> {
    let derived = derive(receipt);
    if derived.matches(&receipt.verdict) {
        Ok(derived)
    } else {
        Err(VerdictMismatch {
            detail: format!(
                "stored `{}` (verdict sha256 {}) vs derived `{}` (verdict sha256 {})",
                receipt.verdict.state.as_str(),
                verdict_digest(&receipt.verdict),
                derived.state.as_str(),
                verdict_digest(&derived.to_verdict())
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use codedon_model::ReceiptVerdict;

    use super::{derive, verify};
    use crate::tests_support::sample_v1_receipt;
    use crate::v1::model::{
        Evidence, EvidenceKind, EvidenceStatus, EvidenceTier, Producer, ProducerRole,
    };

    fn record(
        id: &str,
        check: &str,
        kind: EvidenceKind,
        status: EvidenceStatus,
        tier: EvidenceTier,
        artifact: Option<String>,
    ) -> Evidence {
        let mut evidence = sample_v1_receipt().evidence[0].clone();
        evidence.id = id.to_string();
        evidence.check_id = Some(check.to_string());
        evidence.kind = kind;
        evidence.status = status;
        evidence.tier = tier;
        evidence.artifact_sha256 = artifact;
        evidence.stochastic = false;
        evidence.run = None;
        evidence
    }

    #[test]
    fn the_accept_case_is_verified() {
        let receipt = sample_v1_receipt();
        let derived = derive(&receipt);
        assert_eq!(derived.state, ReceiptVerdict::Verified);
        assert!(!derived.prose_used_as_evidence);
        assert_eq!(derived.coverage.grade, "full");
        assert!(verify(&receipt).is_ok());
    }

    #[test]
    fn prose_only_is_unverified() {
        let mut receipt = sample_v1_receipt();
        receipt.evidence = vec![record(
            "ev_prose",
            "prose",
            EvidenceKind::Prose,
            EvidenceStatus::Passed,
            EvidenceTier::T5,
            None,
        )];
        let derived = derive(&receipt);
        assert_eq!(derived.state, ReceiptVerdict::Unverified);
        assert!(
            derived
                .reasons
                .iter()
                .any(|reason| reason.code == crate::reason::ReasonCode::ProseOnly)
        );
    }

    #[test]
    fn edited_tests_are_unassessable() {
        let mut receipt = sample_v1_receipt();
        receipt.verdict.admissibility.test_files_touched_by_producer = true;
        assert_eq!(derive(&receipt).state, ReceiptVerdict::Unassessable);
    }

    #[test]
    fn a_failed_check_contradicts() {
        let mut receipt = sample_v1_receipt();
        receipt.evidence.push(record(
            "ev_fail",
            "test",
            EvidenceKind::Test,
            EvidenceStatus::Failed,
            EvidenceTier::T2,
            Some(receipt.subject.artifact_sha256.clone()),
        ));
        let derived = derive(&receipt);
        assert_eq!(derived.state, ReceiptVerdict::Contradicted);
        assert!(!derived.contradictions.is_empty());
    }

    #[test]
    fn self_attested_evidence_is_partial() {
        let mut receipt = sample_v1_receipt();
        for evidence in &mut receipt.evidence {
            evidence.producer = Producer {
                role: ProducerRole::Agent,
                id: "claude-code-acp@0.16.2".to_string(),
                session: Some("sess-1".to_string()),
            };
            evidence.tier = EvidenceTier::T4;
        }
        let derived = derive(&receipt);
        assert_eq!(derived.state, ReceiptVerdict::Partial);
        assert!(
            derived
                .reasons
                .iter()
                .any(|reason| reason.code == crate::reason::ReasonCode::SelfAttestedOnly)
        );
    }

    #[test]
    fn an_artefact_mismatch_is_unassessable_when_nothing_survives() {
        let mut receipt = sample_v1_receipt();
        for evidence in &mut receipt.evidence {
            evidence.artifact_sha256 = Some("sha256:other".to_string());
        }
        let derived = derive(&receipt);
        assert_eq!(derived.state, ReceiptVerdict::Unassessable);
        assert!(
            derived
                .reasons
                .iter()
                .any(|reason| reason.code == crate::reason::ReasonCode::EvidenceArtifactMismatch)
        );
    }

    #[test]
    fn a_tampered_seal_fails_verification() {
        let mut receipt = sample_v1_receipt();
        assert!(verify(&receipt).is_ok());
        receipt.verdict.state = ReceiptVerdict::Verified;
        receipt.evidence.clear();
        let error = verify(&receipt).expect_err("tampered receipt");
        assert!(error.detail.contains("verdict sha256"));
    }

    #[test]
    fn every_display_field_is_compared() {
        let mut receipt = sample_v1_receipt();
        assert!(verify(&receipt).is_ok());
        receipt.verdict.reasons.clear();
        assert!(
            verify(&receipt).is_err(),
            "editing reasons must break the seal comparison"
        );
    }

    #[test]
    fn a_stochastic_check_needs_three_runs() {
        let mut receipt = sample_v1_receipt();
        receipt.claim.kind = "performance".to_string();
        let mut run = record(
            "ev_perf",
            "perf",
            EvidenceKind::Test,
            EvidenceStatus::Passed,
            EvidenceTier::T2,
            Some(receipt.subject.artifact_sha256.clone()),
        );
        run.stochastic = true;
        run.run = Some(1);
        receipt.evidence.push(run);
        receipt.claim.required_checks = vec!["perf".to_string()];
        let derived = derive(&receipt);
        assert_ne!(derived.state, ReceiptVerdict::Verified);
        assert!(
            derived
                .reasons
                .iter()
                .any(|reason| reason.code == crate::reason::ReasonCode::InsufficientRuns)
        );
    }
}
