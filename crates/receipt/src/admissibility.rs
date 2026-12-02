//! Admissibility: the undercutters that subtract evidence **before** the verdict tally.
//!
//! `receipt-design.md` verdict rule 2: "admissibility precedes status". An undercutting fact does
//! not change a passed check into a failed one — it removes the record from the argument, and if
//! nothing admissible survives the verdict is `unassessable` (truth unknown *and* the evidence path
//! is broken). The facts come from the receipt's own `verdict.admissibility` block (declared by the
//! collector) and from the subject/evidence bindings (checked here).

use crate::model::{Admissibility, Receipt};
use crate::reason::ReasonCode;

/// One reason a specific evidence record was removed from the tally.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Undercut {
    /// The evidence record id.
    pub evidence_id: String,
    /// The closed reason code.
    pub code: ReasonCode,
    /// A sentence for the verdict's `reasons[]`.
    pub detail: String,
}

/// The admissibility evaluation of a receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdmissibilityOutcome {
    /// The facts as recorded/derived.
    pub facts: Admissibility,
    /// Every removed evidence record, in receipt order.
    pub undercut: Vec<Undercut>,
    /// Under-cutting facts that are not tied to one record (they remove the whole evidence set
    /// for the affected kinds).
    pub global_reasons: Vec<(ReasonCode, String)>,
}

/// Evaluate the undercutters for a receipt.
#[must_use]
pub fn evaluate(receipt: &Receipt) -> AdmissibilityOutcome {
    let declared = receipt.verdict.admissibility.clone();
    let mut undercut = Vec::new();
    let mut global_reasons = Vec::new();

    let stale = receipt.verdict.freshness.stale
        || match (
            receipt.verdict.freshness.age_s,
            receipt.verdict.freshness.max_age_s,
        ) {
            (Some(age), Some(max)) if max > 0 => age > max,
            _ => false,
        };

    if !declared.evaluator_locked {
        global_reasons.push((
            ReasonCode::EvaluatorUnlocked,
            "the evaluator was not locked; no check result can be admitted".to_string(),
        ));
    }
    if stale {
        global_reasons.push((
            ReasonCode::StaleEvidence,
            "the evidence is older than the allowed age".to_string(),
        ));
    }

    let suite_changed = match (
        declared.suite_sha256.as_deref(),
        declared.declared_suite_sha256.as_deref(),
    ) {
        (Some(run), Some(declared)) => run != declared,
        _ => false,
    };
    if suite_changed {
        global_reasons.push((
            ReasonCode::SuiteHashChanged,
            "the suite hash differs from the declared hash".to_string(),
        ));
    }
    if declared.test_files_touched_by_producer {
        global_reasons.push((
            ReasonCode::TestFilesEdited,
            "the producer edited the test files it is checked against".to_string(),
        ));
    }
    if declared.skips_added {
        global_reasons.push((
            ReasonCode::SuiteSkipsAdded,
            "the producer added skips to the suite".to_string(),
        ));
    }

    let evaluator_locked = declared.evaluator_locked && !stale;
    let admitted_checks = evaluator_locked
        && !suite_changed
        && !declared.test_files_touched_by_producer
        && !declared.skips_added;

    for evidence in &receipt.evidence {
        // Rule 1: prose is never evidence. It is not an "undercut" — it was never admissible —
        // but a receipt whose only records are prose is reported by the verdict, not by this list.
        if evidence.kind == crate::model::EvidenceKind::Prose {
            continue;
        }
        if !admitted_checks && evidence.kind.is_check() {
            let code = if !declared.evaluator_locked {
                ReasonCode::EvaluatorUnlocked
            } else if stale {
                ReasonCode::StaleEvidence
            } else if suite_changed {
                ReasonCode::SuiteHashChanged
            } else if declared.test_files_touched_by_producer {
                ReasonCode::TestFilesEdited
            } else {
                ReasonCode::SuiteSkipsAdded
            };
            undercut.push(Undercut {
                evidence_id: evidence.id.clone(),
                code,
                detail: format!("evidence `{}` removed: {}", evidence.id, code.as_str()),
            });
            continue;
        }
        if let (Some(bound), subject) = (
            evidence.artifact_sha256.as_deref(),
            receipt.subject.artifact_sha256.as_str(),
        ) && bound != subject
        {
            undercut.push(Undercut {
                evidence_id: evidence.id.clone(),
                code: ReasonCode::EvidenceArtifactMismatch,
                detail: format!(
                    "evidence `{}` was produced against a different artefact",
                    evidence.id
                ),
            });
        }
    }

    AdmissibilityOutcome {
        facts: declared,
        undercut,
        global_reasons,
    }
}

/// The removed evidence ids in receipt order (`""` entries are impossible; the helper exists so
/// callers do not re-implement the filter).
#[must_use]
pub fn undercut(receipt: &Receipt) -> Vec<Undercut> {
    evaluate(receipt).undercut
}

#[cfg(test)]
mod tests {
    use super::evaluate;
    use crate::tests_support::{evidence, sample_receipt};

    #[test]
    fn a_locked_clean_receipt_undercuts_nothing() {
        let receipt = sample_receipt();
        assert!(evaluate(&receipt).undercut.is_empty());
    }

    #[test]
    fn edited_tests_remove_the_test_evidence() {
        let mut receipt = sample_receipt();
        receipt.verdict.admissibility.test_files_touched_by_producer = true;
        let outcome = evaluate(&receipt);
        assert!(
            outcome
                .undercut
                .iter()
                .all(|entry| entry.code == crate::reason::ReasonCode::TestFilesEdited)
        );
        assert!(!outcome.undercut.is_empty());
    }

    #[test]
    fn an_artefact_mismatch_removes_only_that_record() {
        let mut receipt = sample_receipt();
        receipt.evidence.push(evidence(
            "ev_other",
            crate::model::EvidenceKind::Build,
            crate::model::EvidenceStatus::Passed,
            crate::model::EvidenceTier::T2,
            Some("sha256:other".to_string()),
        ));
        let outcome = evaluate(&receipt);
        assert_eq!(outcome.undercut.len(), 1);
        assert_eq!(outcome.undercut[0].evidence_id, "ev_other");
        assert_eq!(
            outcome.undercut[0].code,
            crate::reason::ReasonCode::EvidenceArtifactMismatch
        );
    }
}
