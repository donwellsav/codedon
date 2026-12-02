//! Admissibility for receipt/2: the undercutters that subtract evidence **before** the tally.
//!
//! Verdict rule 2 ("admissibility precedes status"): an undercutting fact does not turn a pass into
//! a failure — it removes the record from the argument, and if nothing admissible survives the
//! verdict is `unassessable`.
//!
//! The B2 correction (research §3.3 D2) is where the facts come from: only the receipt's
//! *collector-declared* [`AdmissibilityFacts`] block and the document's own subject/evidence
//! bindings. The stored `verdict.admissibility` is never read — it is the seal-time output this
//! module reproduces.

use crate::model::{Admissibility, AdmissibilityFacts, Inadmissible, Receipt};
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
    /// The derived facts (collector inputs plus the removed records).
    pub facts: Admissibility,
    /// Every removed evidence record, in receipt order.
    pub undercut: Vec<Undercut>,
    /// Under-cutting facts that are not tied to one record (they remove the whole check set).
    pub global_reasons: Vec<(ReasonCode, String)>,
}

/// Evaluate the undercutters for a receipt from its declared facts and bindings.
#[must_use]
pub fn evaluate(receipt: &Receipt) -> AdmissibilityOutcome {
    let declared: &AdmissibilityFacts = &receipt.admissibility;
    let mut undercut = Vec::new();
    let mut global_reasons = Vec::new();

    if !declared.evaluator_locked {
        global_reasons.push((
            ReasonCode::EvaluatorUnlocked,
            "the evaluator was not locked; no check result can be admitted".to_string(),
        ));
    }
    let suite_changed = matches!(
        (
            declared.suite_sha256.as_deref(),
            declared.declared_suite_sha256.as_deref(),
        ),
        (Some(run), Some(declared_hash)) if run != declared_hash
    );
    if suite_changed {
        global_reasons.push((
            ReasonCode::SuiteHashChanged,
            "the suite hash differs from the declared hash".to_string(),
        ));
    }
    if !declared.test_files_touched_by_producer.is_empty() {
        global_reasons.push((
            ReasonCode::TestFilesEdited,
            format!(
                "the producer edited the test files it is checked against: {}",
                declared.test_files_touched_by_producer.join(", ")
            ),
        ));
    }
    if declared.skips_added {
        global_reasons.push((
            ReasonCode::SuiteSkipsAdded,
            "the producer added skips to the suite".to_string(),
        ));
    }

    let admitted_checks = declared.evaluator_locked
        && !suite_changed
        && declared.test_files_touched_by_producer.is_empty()
        && !declared.skips_added;
    let global_code = if !declared.evaluator_locked {
        ReasonCode::EvaluatorUnlocked
    } else if suite_changed {
        ReasonCode::SuiteHashChanged
    } else if !declared.test_files_touched_by_producer.is_empty() {
        ReasonCode::TestFilesEdited
    } else {
        ReasonCode::SuiteSkipsAdded
    };

    for evidence in &receipt.evidence {
        // Rule 1: prose is never evidence. It is not an "undercut" — it was never admissible — and
        // the verdict reports a prose-only receipt by its own branch.
        if evidence.kind == crate::model::EvidenceKind::Prose {
            continue;
        }
        if !admitted_checks && evidence.kind.is_check() {
            undercut.push(Undercut {
                evidence_id: evidence.id.clone(),
                code: global_code,
                detail: format!(
                    "evidence `{}` removed: {}",
                    evidence.id,
                    global_code.as_str()
                ),
            });
            continue;
        }
        if let Some(bound) = evidence.artifact_sha256.as_deref()
            && bound != receipt.subject.artifact_sha256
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

    let inadmissible = undercut
        .iter()
        .map(|entry| Inadmissible {
            evidence_id: entry.evidence_id.clone(),
            reason: entry.code,
            detail: entry.detail.clone(),
        })
        .collect();
    AdmissibilityOutcome {
        facts: Admissibility {
            evaluator_locked: declared.evaluator_locked,
            suite_sha256: declared.suite_sha256.clone(),
            declared_suite_sha256: declared.declared_suite_sha256.clone(),
            test_files_touched_by_producer: declared.test_files_touched_by_producer.clone(),
            skips_added: declared.skips_added,
            flaky: declared.flaky.clone(),
            inadmissible,
        },
        undercut,
        global_reasons,
    }
}

/// The removed evidence ids in receipt order.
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
        assert!(evaluate(&sample_receipt()).undercut.is_empty());
    }

    #[test]
    fn edited_tests_remove_the_check_evidence_and_are_global() {
        let mut receipt = sample_receipt();
        receipt.admissibility.test_files_touched_by_producer = vec!["tests/it.rs".to_string()];
        let outcome = evaluate(&receipt);
        assert_eq!(outcome.undercut.len(), receipt.evidence.len());
        assert_eq!(
            outcome.undercut[0].code,
            crate::reason::ReasonCode::TestFilesEdited
        );
        assert_eq!(
            outcome.global_reasons[0].0,
            crate::reason::ReasonCode::TestFilesEdited
        );
        assert_eq!(outcome.facts.inadmissible.len(), outcome.undercut.len());
    }

    #[test]
    fn an_artefact_mismatch_removes_only_that_record() {
        let mut receipt = sample_receipt();
        receipt.evidence.push(evidence(
            "ev_other",
            crate::model::EvidenceKind::Build,
            crate::model::EvidenceStatus::Passed,
            crate::model::EvidenceTier::T2,
            Some("b".repeat(64)),
        ));
        let outcome = evaluate(&receipt);
        assert_eq!(outcome.undercut.len(), 1);
        assert_eq!(outcome.undercut[0].evidence_id, "ev_other");
        assert_eq!(
            outcome.undercut[0].code,
            crate::reason::ReasonCode::EvidenceArtifactMismatch
        );
    }

    #[test]
    fn the_declared_facts_never_come_from_the_stored_verdict() {
        let mut receipt = sample_receipt();
        receipt.verdict.admissibility.evaluator_locked = false;
        assert!(
            evaluate(&receipt).undercut.is_empty(),
            "the stored verdict block is not an input"
        );
        receipt.admissibility.evaluator_locked = false;
        assert!(!evaluate(&receipt).undercut.is_empty());
    }
}
