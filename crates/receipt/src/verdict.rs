//! The derived verdict for receipt/2: the nine rules, as explicit steps, over a receipt whose
//! stored verdict is **not** an input.
//!
//! Rules (see `receipt-design.md`, preserved by B2):
//!
//! 1. prose is never evidence;
//! 2. admissibility precedes status (undercutters remove records before the tally);
//! 3. contradiction dominates (an admissible negative or an unresolved conflict is terminal);
//! 4. coverage ceilings (a required check not run/errored caps below `verified`);
//! 5. the per-kind independence floor (T1 for security/provenance, T2 for code claims, T3 for
//!    exists/licence/review);
//! 6. stochastic checks need `limits.min_agreeing_runs` agreeing runs;
//! 7. every downgrade records a closed [`crate::reason::ReasonCode`];
//! 8. an approval/waiver never promotes a claim (except as the evidence of a `review` claim);
//! 9. there is no probability field, ever.
//!
//! The B2 correctness fix is what this function *reads*: evidence `captured_at`, `required`,
//! subject bindings, the collector-declared [`crate::model::AdmissibilityFacts`] and
//! `limits` — never `receipt.verdict.*`. That makes `derive` self-contained (research §3.3 D2), and
//! [`verify`] compares the whole derived verdict against the seal (D1) with the derived digest
//! reported.

use std::collections::{BTreeMap, BTreeSet};

use codedon_model::ReceiptVerdict;

use crate::admissibility::{self, AdmissibilityOutcome};
use crate::model::{
    Admissibility, CheckSpec, ClaimKind, CollectionState, Contradiction, ContradictionKind,
    Coverage, Evidence, EvidenceKind, EvidenceStatus, EvidenceTier, Freshness, Independence,
    NotRun, Owner, Producer, Reason, Receipt, Tally, Unverified, Verdict,
};
use crate::reason::{ReasonCode, Severity};

/// The evaluator identity recorded in every derived receipt/2 verdict.
pub const COMPUTED_BY: &str = "codedon-receipt/2";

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
    /// Contradictions, with both sides.
    pub contradictions: Vec<Contradiction>,
    /// The counted tally.
    pub tally: Tally,
    /// Why the state is what it is.
    pub reasons: Vec<Reason>,
    /// What is not verified and what would verify it.
    pub unverified: Vec<Unverified>,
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
            tally: self.tally,
            reasons: self.reasons.clone(),
            unverified: self.unverified.clone(),
            admissibility: self.admissibility.clone(),
            prose_used_as_evidence: self.prose_used_as_evidence,
            computed_by: self.computed_by.clone(),
        }
    }

    /// True when the stored verdict is exactly this derivation (the seal's integrity check).
    #[must_use]
    pub fn matches(&self, stored: &Verdict) -> bool {
        self.to_verdict() == *stored
    }

    /// The SHA-256 of the canonical derived-verdict JSON (the seal comparison's evidence).
    #[must_use]
    pub fn digest(&self) -> String {
        verdict_digest(&self.to_verdict())
    }
}

/// The SHA-256 of a stored verdict's canonical JSON.
#[must_use]
pub fn verdict_digest(verdict: &Verdict) -> String {
    use sha2::Digest as _;
    let bytes = serde_json::to_vec(verdict).unwrap_or_default();
    hex::encode(sha2::Sha256::digest(&bytes))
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
        independence: Independence::default(),
        freshness: Freshness::default(),
        contradictions: Vec::new(),
        tally: Tally::default(),
        reasons: vec![Reason {
            code: ReasonCode::NotChecked,
            severity: Severity::Info,
            detail: "no evidence has been collected yet".to_string(),
            evidence_ids: Vec::new(),
        }],
        unverified: vec![Unverified {
            check_id: "claim".to_string(),
            why: "nothing has been checked yet".to_string(),
            what_would_verify: "run the required checks against this artefact".to_string(),
            estimate_s: None,
            owner: Owner::Rerun,
        }],
        admissibility: Admissibility {
            evaluator_locked: true,
            suite_sha256: None,
            declared_suite_sha256: None,
            test_files_touched_by_producer: Vec::new(),
            skips_added: false,
            flaky: Vec::new(),
            inadmissible: Vec::new(),
        },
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

fn seconds_between(
    later: codedon_model::time::Timestamp,
    earlier: codedon_model::time::Timestamp,
) -> u64 {
    let delta = later
        .as_unix_millis()
        .saturating_sub(earlier.as_unix_millis());
    u64::try_from(delta / 1000).unwrap_or(u64::MAX)
}

fn check_estimate(checks: &[CheckSpec]) -> Option<u64> {
    let total: u64 = checks.iter().filter_map(|check| check.estimate_s).sum();
    (total > 0).then_some(total)
}

fn estimate_for(receipt: &Receipt, check_id: &str) -> Option<u64> {
    receipt
        .check_spec(check_id)
        .and_then(|check| check.estimate_s)
}

/// The floor row for a whole-claim action.
fn floor_row(receipt: &Receipt, why: String, what: String, owner: Owner) -> Unverified {
    Unverified {
        check_id: "claim".to_string(),
        why,
        what_would_verify: what,
        estimate_s: check_estimate(&receipt.checks),
        owner,
    }
}

/// Derive the verdict of a receipt/2 document.
#[must_use]
pub fn derive(receipt: &Receipt) -> DerivedVerdict {
    let outcome: AdmissibilityOutcome = admissibility::evaluate(receipt);
    let undercut_ids: BTreeSet<&str> = outcome
        .undercut
        .iter()
        .map(|undercut| undercut.evidence_id.as_str())
        .collect();
    let any_undercut = !outcome.undercut.is_empty() || !outcome.global_reasons.is_empty();

    // Rule 1 + rule 2: prose is never evidence; undercut records are removed before the tally.
    let considered: Vec<&Evidence> = receipt
        .evidence
        .iter()
        .filter(|evidence| evidence.kind != EvidenceKind::Prose)
        .filter(|evidence| !undercut_ids.contains(evidence.id.as_str()))
        .collect();
    let prose_only = !receipt.evidence.is_empty()
        && receipt.evidence.iter().all(|evidence| {
            evidence.kind == EvidenceKind::Prose || undercut_ids.contains(evidence.id.as_str())
        });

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

    let review_claim = receipt.claim.kind == ClaimKind::Review;
    let required: Vec<String> = receipt.required_check_ids();

    // Coverage counts check-kind records (plus a human approval for a `review` claim).
    let mut passed: BTreeSet<String> = BTreeSet::new();
    let mut failed: BTreeSet<String> = BTreeSet::new();
    let mut errored: BTreeSet<String> = BTreeSet::new();
    let mut unavailable: BTreeSet<String> = BTreeSet::new();
    let mut positive_by_check: BTreeMap<String, Vec<&Evidence>> = BTreeMap::new();
    let mut negative_by_check: BTreeMap<String, Vec<&Evidence>> = BTreeMap::new();
    let mut tally = Tally::default();
    let mut conflict_ids: BTreeSet<String> = BTreeSet::new();

    for evidence in &considered {
        let check = evidence.check().to_string();
        let positive = is_positive(receipt, evidence);
        let negative = evidence.is_negative();
        if positive {
            tally.positive += 1;
        } else if negative {
            tally.negative += 1;
        } else {
            tally.neither += 1;
        }
        let counts =
            evidence.kind.is_check() || (review_claim && evidence.kind == EvidenceKind::Approval);
        if !counts {
            continue;
        }
        match evidence.status {
            EvidenceStatus::Passed => {
                passed.insert(check.clone());
                positive_by_check.entry(check).or_default().push(evidence);
            }
            EvidenceStatus::Failed => {
                failed.insert(check.clone());
                negative_by_check.entry(check).or_default().push(evidence);
            }
            EvidenceStatus::Errored => {
                errored.insert(check.clone());
                negative_by_check.entry(check).or_default().push(evidence);
            }
            EvidenceStatus::Unavailable => {
                unavailable.insert(check);
            }
            EvidenceStatus::NotRun | EvidenceStatus::Unknown => {}
        }
    }

    let run: BTreeSet<String> = passed
        .iter()
        .chain(failed.iter())
        .chain(errored.iter())
        .chain(unavailable.iter())
        .cloned()
        .collect();
    let required_set: BTreeSet<&str> = required.iter().map(String::as_str).collect();
    let required_passed: BTreeSet<&str> = passed
        .iter()
        .map(String::as_str)
        .filter(|check| required_set.contains(check))
        .collect();
    let not_run: Vec<NotRun> = required
        .iter()
        .filter(|check| !run.contains(*check))
        .map(|check| not_run_row(receipt, check))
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
        passed: passed.iter().cloned().collect(),
        failed: failed.iter().cloned().collect(),
        errored: errored.iter().cloned().collect(),
        not_run,
        grade: coverage_grade.to_string(),
        ratio,
    };

    // Rule 3: contradiction dominates. Both sides are recorded; no winner is chosen.
    let mut contradictions: Vec<Contradiction> = Vec::new();
    for (check, negatives) in &negative_by_check {
        let positives = positive_by_check.get(check);
        let kind = if positives.is_some_and(|rows| !rows.is_empty()) {
            ContradictionKind::Conflict
        } else {
            ContradictionKind::Negative
        };
        let mut ids: Vec<String> = negatives
            .iter()
            .map(|evidence| evidence.id.clone())
            .collect();
        if let Some(positives) = positives {
            ids.extend(positives.iter().map(|evidence| evidence.id.clone()));
        }
        ids.sort();
        contradictions.push(Contradiction {
            check_id: check.clone(),
            kind,
            evidence_ids: ids,
            detail: match kind {
                ContradictionKind::Conflict => {
                    format!("check `{check}` has both admissible passes and admissible failures")
                }
                ContradictionKind::Negative => {
                    format!("check `{check}` has admissible negative evidence")
                }
            },
        });
        conflict_ids.extend(negatives.iter().map(|evidence| evidence.id.clone()));
    }
    if !contradictions.is_empty() {
        for contradiction in &contradictions {
            let code = match contradiction.kind {
                ContradictionKind::Conflict => ReasonCode::ConflictUnresolved,
                ContradictionKind::Negative => ReasonCode::NegativeEvidence,
            };
            reasons.push(reason(
                code,
                contradiction.detail.clone(),
                contradiction.evidence_ids.clone(),
            ));
        }
        tally.conflict = u32::try_from(conflict_ids.len()).unwrap_or(u32::MAX);
        let freshness = freshness_of(receipt, &considered);
        let independence = independence_of(receipt, &considered);
        return finish(
            ReceiptVerdict::Contradicted,
            coverage,
            independence,
            freshness,
            contradictions,
            tally,
            reasons,
            Vec::new(),
            outcome.facts,
        );
    }

    // Rule 6: a stochastic check needs agreeing runs; its disagreement would already be a conflict.
    let mut stochastic_cap = false;
    let mut stochastic_rows: Vec<Unverified> = Vec::new();
    let min_runs = receipt.limits.min_agreeing_runs.max(1);
    let stochastic_ids: BTreeSet<String> = considered
        .iter()
        .filter(|evidence| evidence.stochastic)
        .map(|evidence| evidence.check().to_string())
        .collect();
    for check in &stochastic_ids {
        let runs: Vec<&Evidence> = considered
            .iter()
            .filter(|evidence| evidence.stochastic && evidence.check() == check)
            .copied()
            .collect();
        let agree = runs
            .iter()
            .filter(|evidence| evidence.status == EvidenceStatus::Passed)
            .count();
        let disagree = runs
            .iter()
            .filter(|evidence| evidence.status == EvidenceStatus::Failed)
            .count();
        if disagree > 0 {
            contradictions.push(Contradiction {
                check_id: check.clone(),
                kind: ContradictionKind::Conflict,
                evidence_ids: runs.iter().map(|evidence| evidence.id.clone()).collect(),
                detail: format!("stochastic check `{check}` produced both passes and failures"),
            });
        } else if u32::try_from(agree).unwrap_or(u32::MAX) < min_runs {
            stochastic_cap = true;
            reasons.push(reason(
                ReasonCode::InsufficientRuns,
                format!("stochastic check `{check}` has {agree} agreeing runs (needs {min_runs})"),
                runs.iter().map(|evidence| evidence.id.clone()).collect(),
            ));
            stochastic_rows.push(Unverified {
                check_id: check.clone(),
                why: format!("only {agree} of {min_runs} required agreeing runs"),
                what_would_verify: format!("re-run `{check}` until {min_runs} runs agree"),
                estimate_s: estimate_for(receipt, check),
                owner: Owner::Rerun,
            });
        }
    }
    if !contradictions.is_empty() {
        for contradiction in &contradictions {
            reasons.push(reason(
                ReasonCode::ConflictUnresolved,
                contradiction.detail.clone(),
                contradiction.evidence_ids.clone(),
            ));
        }
        tally.conflict = u32::try_from(conflict_ids.len()).unwrap_or(u32::MAX);
        let freshness = freshness_of(receipt, &considered);
        let independence = independence_of(receipt, &considered);
        return finish(
            ReceiptVerdict::Contradicted,
            coverage,
            independence,
            freshness,
            contradictions,
            tally,
            reasons,
            Vec::new(),
            outcome.facts,
        );
    }

    let freshness = freshness_of(receipt, &considered);
    let independence = independence_of(receipt, &considered);
    let best_tier = considered
        .iter()
        .filter(|evidence| is_positive(receipt, evidence))
        .map(|evidence| evidence.tier)
        .min_by_key(|tier| tier.rank());
    let mut unverified: Vec<Unverified> = Vec::new();

    // Rule 8: an approval/waiver never promotes a claim that is not a `review`.
    let waiver = considered
        .iter()
        .any(|evidence| evidence.kind == EvidenceKind::Approval)
        && !review_claim;

    if tally.positive == 0 {
        if any_undercut {
            reasons.push(reason(
                ReasonCode::Malformed,
                "nothing admissible survived the undercutters".to_string(),
                Vec::new(),
            ));
            unverified.push(Unverified {
                check_id: "claim".to_string(),
                why: "every evidence record was removed by an admissibility rule".to_string(),
                what_would_verify:
                    "restore a locked evaluator, the declared suite and the recorded artefact, then re-run the checks"
                        .to_string(),
                estimate_s: check_estimate(&receipt.checks),
                owner: Owner::Collector,
            });
            return finish(
                ReceiptVerdict::Unassessable,
                coverage,
                independence,
                freshness,
                contradictions,
                tally,
                reasons,
                unverified,
                outcome.facts,
            );
        }
        let state = if prose_only {
            reasons.push(reason(
                ReasonCode::ProseOnly,
                "only T5 prose was offered; prose is never evidence".to_string(),
                Vec::new(),
            ));
            unverified.push(Unverified {
                check_id: "claim".to_string(),
                why: "the only record is agent prose, which is never evidence".to_string(),
                what_would_verify: "run the required checks with a verifier".to_string(),
                estimate_s: check_estimate(&receipt.checks),
                owner: Owner::Rerun,
            });
            ReceiptVerdict::Unverified
        } else if receipt.collection.is_incomplete() {
            // An interrupted collect is an incomplete evidence set, not a clean empty draft
            // (research §4.3 case 20): it is `partial`, never `unverified`-as-if-nothing-happened.
            reasons.push(reason(
                ReasonCode::CollectionInterrupted,
                "the collection did not finish; the evidence set is incomplete".to_string(),
                Vec::new(),
            ));
            reasons.push(reason(
                ReasonCode::NoEvidence,
                "no admissible evidence survived the interrupted collect".to_string(),
                Vec::new(),
            ));
            unverified.push(Unverified {
                check_id: "claim".to_string(),
                why: "the collect run did not finish".to_string(),
                what_would_verify: "re-issue the receipt with a complete collect".to_string(),
                estimate_s: check_estimate(&receipt.checks),
                owner: Owner::Collector,
            });
            ReceiptVerdict::Partial
        } else if !considered.is_empty()
            && considered
                .iter()
                .all(|evidence| evidence.status == EvidenceStatus::Unavailable)
        {
            reasons.push(reason(
                ReasonCode::ToolUnavailable,
                "the tool the claim needs was unavailable".to_string(),
                considered
                    .iter()
                    .map(|evidence| evidence.id.clone())
                    .collect(),
            ));
            unverified.push(Unverified {
                check_id: "claim".to_string(),
                why: "the tool the claim needs is not installed".to_string(),
                what_would_verify: "install the tool and re-run the checks".to_string(),
                estimate_s: check_estimate(&receipt.checks),
                owner: Owner::Tool,
            });
            ReceiptVerdict::Unverified
        } else if receipt.baseline.is_none() && receipt.claim.kind != ClaimKind::Build {
            reasons.push(reason(
                ReasonCode::BaselineAbsent,
                "no pre-change baseline was captured".to_string(),
                Vec::new(),
            ));
            unverified.push(Unverified {
                check_id: "claim".to_string(),
                why: "there is no pre-change baseline to compare against".to_string(),
                what_would_verify: "capture a pre-change baseline, then re-run the checks"
                    .to_string(),
                estimate_s: check_estimate(&receipt.checks),
                owner: Owner::Rerun,
            });
            ReceiptVerdict::Unverified
        } else {
            reasons.push(reason(
                ReasonCode::NoEvidence,
                "no admissible evidence was collected".to_string(),
                Vec::new(),
            ));
            unverified.push(Unverified {
                check_id: "claim".to_string(),
                why: "no admissible evidence was collected".to_string(),
                what_would_verify: "run the required checks and bind the evidence to this artefact"
                    .to_string(),
                estimate_s: check_estimate(&receipt.checks),
                owner: Owner::Rerun,
            });
            ReceiptVerdict::Unverified
        };
        return finish(
            state,
            coverage,
            independence,
            freshness,
            contradictions,
            tally,
            reasons,
            unverified,
            outcome.facts,
        );
    }

    // Positive evidence survives. Every capping rule now decides between `verified` and `partial`.
    let mut capped = stochastic_cap || waiver || any_undercut;
    if !receipt.claim.kind.is_known() {
        capped = true;
        reasons.push(reason(
            ReasonCode::Malformed,
            format!(
                "claim kind `{}` is not in the receipt/2 vocabulary",
                receipt.claim.kind.as_str()
            ),
            Vec::new(),
        ));
    }
    if receipt.collection.state != CollectionState::Complete {
        capped = true;
        reasons.push(reason(
            ReasonCode::CollectionInterrupted,
            "the collection did not finish; the evidence set is incomplete".to_string(),
            Vec::new(),
        ));
        unverified.push(Unverified {
            check_id: "claim".to_string(),
            why: "the collect run did not finish".to_string(),
            what_would_verify: "re-issue the receipt with a complete collect".to_string(),
            estimate_s: check_estimate(&receipt.checks),
            owner: Owner::Collector,
        });
    }
    if !coverage.is_full() {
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
                    coverage
                        .not_run
                        .iter()
                        .map(|row| row.check_id.clone())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                Vec::new(),
            ));
        }
    }
    if waiver {
        reasons.push(reason(
            ReasonCode::WaiverAccepted,
            "an approval/waiver was recorded; it accepts the result but never verifies it"
                .to_string(),
            Vec::new(),
        ));
    }
    if let Some(floor) = receipt.claim.kind.floor() {
        let floors_met = required.iter().all(|check| {
            positive_by_check.get(check).is_some_and(|rows| {
                rows.iter()
                    .any(|evidence| evidence.tier.meets(floor) && evidence.tier != EvidenceTier::T5)
            })
        }) && !required.is_empty();
        if !floors_met {
            capped = true;
            let code = if best_tier == Some(EvidenceTier::T4)
                || considered
                    .iter()
                    .filter(|evidence| is_positive(receipt, evidence))
                    .all(|evidence| evidence.producer.role == crate::model::ProducerRole::Agent)
            {
                ReasonCode::SelfAttestedOnly
            } else {
                ReasonCode::IndependenceFloor
            };
            reasons.push(reason(
                code,
                format!(
                    "the `{}` claim needs a {} oracle; the strongest evidence was {}",
                    receipt.claim.kind.as_str(),
                    floor.as_str(),
                    best_tier.map_or("none".to_string(), |tier| tier.as_str().to_string())
                ),
                Vec::new(),
            ));
            let independent = floor == EvidenceTier::T1;
            unverified.push(floor_row(
                receipt,
                format!(
                    "the strongest evidence is below the {} floor",
                    floor.as_str()
                ),
                if independent {
                    "run an independent (T1, external/CI) check over every required check"
                        .to_string()
                } else {
                    "run a verifier re-run (T2) over every required check".to_string()
                },
                if independent {
                    Owner::Human
                } else {
                    Owner::Rerun
                },
            ));
        }
    }
    if freshness.stale {
        capped = true;
        reasons.push(reason(
            ReasonCode::StaleEvidence,
            "the evidence is older than the allowed age".to_string(),
            Vec::new(),
        ));
        unverified.push(floor_row(
            receipt,
            "the evidence is stale".to_string(),
            "re-run the required checks to refresh the evidence".to_string(),
            Owner::Rerun,
        ));
    }
    if let Some(check) = unavailable.iter().next() {
        capped = true;
        reasons.push(reason(
            ReasonCode::ToolUnavailable,
            format!("check `{check}` could not run because its tool is unavailable"),
            Vec::new(),
        ));
    }
    unverified.extend(stochastic_rows);

    if capped {
        finish(
            ReceiptVerdict::Partial,
            coverage,
            independence,
            freshness,
            contradictions,
            tally,
            reasons,
            unverified,
            outcome.facts,
        )
    } else {
        reasons.push(reason(
            ReasonCode::Ok,
            "every required check ran and passed with admissible evidence at or above its floor",
            considered
                .iter()
                .filter(|evidence| is_positive(receipt, evidence))
                .map(|evidence| evidence.id.clone())
                .collect(),
        ));
        finish(
            ReceiptVerdict::Verified,
            coverage,
            independence,
            freshness,
            contradictions,
            tally,
            reasons,
            unverified,
            outcome.facts,
        )
    }
}

fn is_positive(receipt: &Receipt, evidence: &Evidence) -> bool {
    if evidence.is_positive() {
        // An approval is never positive evidence for a non-review claim (rule 8).
        if evidence.kind == EvidenceKind::Approval {
            return receipt.claim.kind == ClaimKind::Review
                && evidence.producer.role == crate::model::ProducerRole::Human;
        }
        return true;
    }
    false
}

fn not_run_row(receipt: &Receipt, check_id: &str) -> NotRun {
    let spec = receipt.check_spec(check_id);
    NotRun {
        check_id: check_id.to_string(),
        why: spec
            .and_then(|check| check.why.clone())
            .unwrap_or_else(|| "the required check did not run".to_string()),
        what_would_verify: spec
            .and_then(|check| check.what_would_verify.clone())
            .unwrap_or_else(|| format!("run `{check_id}` and bind the evidence to this artefact")),
        estimate_s: spec.and_then(|check| check.estimate_s),
    }
}

fn freshness_of(receipt: &Receipt, considered: &[&Evidence]) -> Freshness {
    let max_age_s = (receipt.limits.max_age_s > 0).then_some(receipt.limits.max_age_s);
    let oldest = considered
        .iter()
        .map(|evidence| evidence.captured_at)
        .min()
        .or_else(|| {
            receipt
                .evidence
                .iter()
                .filter(|evidence| evidence.kind != EvidenceKind::Prose)
                .map(|evidence| evidence.captured_at)
                .min()
        });
    let age_s = oldest.map(|oldest| seconds_between(receipt.created_at, oldest));
    let stale = matches!((age_s, max_age_s), (Some(age), Some(max)) if age > max);
    Freshness {
        artifact_sha256: Some(receipt.subject.artifact_sha256.clone()),
        evidence_artifact_sha256: considered
            .iter()
            .find(|evidence| is_positive(receipt, evidence))
            .and_then(|evidence| evidence.artifact_sha256.clone())
            .or_else(|| Some(receipt.subject.artifact_sha256.clone())),
        age_s,
        max_age_s,
        stale,
    }
}

fn independence_of(receipt: &Receipt, considered: &[&Evidence]) -> Independence {
    let positives: Vec<&&Evidence> = considered
        .iter()
        .filter(|evidence| is_positive(receipt, evidence))
        .collect();
    let mut producers: Vec<Producer> = Vec::new();
    let mut sessions: BTreeSet<&str> = BTreeSet::new();
    for evidence in &positives {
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
            .all(|producer| producer.role == crate::model::ProducerRole::Agent);
    let oracle_editable = !receipt
        .admissibility
        .test_files_touched_by_producer
        .is_empty();
    let grade = if producers.is_empty() {
        "none"
    } else if all_agent {
        "self_attested"
    } else if oracle_editable {
        "same_session"
    } else {
        "independent"
    };
    let best_tier = positives
        .iter()
        .map(|evidence| evidence.tier)
        .min_by_key(|tier| tier.rank());
    Independence {
        grade: grade.to_string(),
        oracle: receipt
            .claim
            .kind
            .floor()
            .map(|floor| format!("floor:{}", floor.as_str())),
        producers,
        distinct_sessions: u32::try_from(sessions.len()).unwrap_or(u32::MAX),
        oracle_editable_by_producer: oracle_editable,
        best_tier,
    }
}

#[allow(clippy::too_many_arguments)]
fn finish(
    state: ReceiptVerdict,
    coverage: Coverage,
    independence: Independence,
    freshness: Freshness,
    contradictions: Vec<Contradiction>,
    tally: Tally,
    reasons: Vec<Reason>,
    unverified: Vec<Unverified>,
    admissibility: Admissibility,
) -> DerivedVerdict {
    DerivedVerdict {
        state,
        coverage,
        independence,
        freshness,
        contradictions,
        tally,
        reasons,
        unverified,
        admissibility,
        prose_used_as_evidence: false,
        computed_by: COMPUTED_BY.to_string(),
    }
}

/// Re-derive a receipt/2 document and compare the **whole** verdict against the stored seal.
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
                derived.digest()
            ),
        })
    }
}

/// True when the stored verdict is the derivation of the receipt's own fields.
#[must_use]
pub fn matches_stored(receipt: &Receipt) -> bool {
    verify(receipt).is_ok()
}

#[cfg(test)]
mod tests {
    use codedon_model::ReceiptVerdict;

    use super::{derive, verify};
    use crate::model::{ClaimKind, EvidenceKind, EvidenceStatus, EvidenceTier};
    use crate::tests_support::{evidence, prose, sample_receipt};

    #[test]
    fn the_accept_case_is_verified() {
        let receipt = sample_receipt();
        let derived = derive(&receipt);
        assert_eq!(derived.state, ReceiptVerdict::Verified);
        assert!(derived.unverified.is_empty());
        assert_eq!(derived.coverage.grade, "full");
        assert_eq!(derived.tally.positive, 2);
        assert_eq!(derived.independence.best_tier, Some(EvidenceTier::T2));
        assert!(verify(&receipt).is_ok());
    }

    #[test]
    fn prose_only_is_unverified_with_an_actionable_row() {
        let mut receipt = sample_receipt();
        receipt.evidence = vec![prose("ev_prose")];
        let derived = derive(&receipt);
        assert_eq!(derived.state, ReceiptVerdict::Unverified);
        assert!(
            derived
                .reasons
                .iter()
                .any(|reason| reason.code == crate::reason::ReasonCode::ProseOnly)
        );
        assert!(!derived.unverified.is_empty());
        assert!(!derived.unverified[0].what_would_verify.is_empty());
    }

    #[test]
    fn a_failed_check_contradicts_with_both_sides() {
        let mut receipt = sample_receipt();
        let mut failure = evidence(
            "ev_fail",
            EvidenceKind::Test,
            EvidenceStatus::Failed,
            EvidenceTier::T2,
            Some(receipt.subject.artifact_sha256.clone()),
        );
        failure.check_id = Some("test".to_string());
        receipt.evidence.push(failure);
        let derived = derive(&receipt);
        assert_eq!(derived.state, ReceiptVerdict::Contradicted);
        let contradiction = derived
            .contradictions
            .iter()
            .find(|row| row.check_id == "test")
            .expect("test contradiction");
        assert_eq!(
            contradiction.kind,
            crate::model::ContradictionKind::Conflict
        );
        assert_eq!(contradiction.evidence_ids, vec!["ev_fail", "ev_test"]);
        assert_eq!(derived.unverified.len(), 0);
    }

    #[test]
    fn self_attested_evidence_is_partial() {
        let mut receipt = sample_receipt();
        for record in &mut receipt.evidence {
            record.producer = crate::model::Producer {
                role: crate::model::ProducerRole::Agent,
                id: "claude-code-acp@0.16.2".to_string(),
                session: Some("sess-1".to_string()),
            };
            record.tier = EvidenceTier::T4;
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
    fn a_security_claim_at_t2_is_partial_on_the_floor() {
        let mut receipt = sample_receipt();
        receipt.claim.kind = ClaimKind::Security;
        let derived = derive(&receipt);
        assert_eq!(derived.state, ReceiptVerdict::Partial);
        assert!(
            derived
                .reasons
                .iter()
                .any(|reason| reason.code == crate::reason::ReasonCode::IndependenceFloor)
        );
        assert_eq!(derived.independence.oracle.as_deref(), Some("floor:T1"));
    }

    #[test]
    fn a_licence_claim_at_t3_verifies() {
        let mut receipt = sample_receipt();
        receipt.claim.kind = ClaimKind::Licence;
        for record in &mut receipt.evidence {
            record.tier = EvidenceTier::T3;
            record.producer.role = crate::model::ProducerRole::Human;
        }
        let derived = derive(&receipt);
        assert_eq!(derived.state, ReceiptVerdict::Verified);
    }

    #[test]
    fn edited_tests_make_it_unassessable() {
        let mut receipt = sample_receipt();
        receipt.admissibility.test_files_touched_by_producer = vec!["tests/it.rs".to_string()];
        let derived = derive(&receipt);
        assert_eq!(derived.state, ReceiptVerdict::Unassessable);
        assert!(!derived.admissibility.inadmissible.is_empty());
    }

    #[test]
    fn stale_evidence_caps_at_partial() {
        let mut receipt = sample_receipt();
        receipt.limits.max_age_s = 30;
        receipt.evidence[0].captured_at =
            codedon_model::time::Timestamp::parse("2026-12-01T00:00:00.000Z").expect("ts");
        receipt.evidence[1].captured_at = receipt.evidence[0].captured_at;
        let derived = derive(&receipt);
        assert_eq!(derived.state, ReceiptVerdict::Partial);
        assert!(derived.freshness.stale);
        assert!(
            derived
                .reasons
                .iter()
                .any(|reason| reason.code == crate::reason::ReasonCode::StaleEvidence)
        );
    }

    #[test]
    fn an_interrupted_collection_caps_at_partial() {
        let mut receipt = sample_receipt();
        receipt.collection = crate::model::Collection::open(receipt.created_at, 1);
        let derived = derive(&receipt);
        assert_eq!(derived.state, ReceiptVerdict::Partial);
        assert!(
            derived
                .reasons
                .iter()
                .any(|reason| reason.code == crate::reason::ReasonCode::CollectionInterrupted)
        );
    }

    #[test]
    fn a_waiver_never_promotes() {
        let mut receipt = sample_receipt();
        receipt.evidence.push(evidence(
            "ev_approval",
            EvidenceKind::Approval,
            EvidenceStatus::Passed,
            EvidenceTier::T3,
            None,
        ));
        receipt.evidence.last_mut().expect("record").producer.role =
            crate::model::ProducerRole::Human;
        let derived = derive(&receipt);
        assert_eq!(derived.state, ReceiptVerdict::Partial);
        assert!(
            derived
                .reasons
                .iter()
                .any(|reason| reason.code == crate::reason::ReasonCode::WaiverAccepted)
        );
    }

    #[test]
    fn a_review_claim_with_a_human_approval_verifies() {
        let mut receipt = sample_receipt();
        receipt.claim.kind = ClaimKind::Review;
        receipt.claim.required_checks = vec!["review".to_string()];
        receipt.evidence = vec![evidence(
            "ev_approval",
            EvidenceKind::Approval,
            EvidenceStatus::Passed,
            EvidenceTier::T3,
            None,
        )];
        receipt.evidence[0].producer.role = crate::model::ProducerRole::Human;
        receipt.evidence[0].check_id = Some("review".to_string());
        let derived = derive(&receipt);
        assert_eq!(derived.state, ReceiptVerdict::Verified);
    }

    #[test]
    fn a_tampered_seal_fails_verification_with_a_digest() {
        let mut receipt = sample_receipt();
        assert!(verify(&receipt).is_ok());
        receipt.verdict.freshness.age_s = Some(999);
        let error = verify(&receipt).expect_err("tampered freshness");
        assert!(error.detail.contains("verdict sha256"));
    }

    #[test]
    fn every_downgrade_records_a_closed_reason() {
        let mut receipt = sample_receipt();
        receipt.evidence.clear();
        let derived = derive(&receipt);
        assert!(!derived.reasons.is_empty());
        assert!(
            derived
                .reasons
                .iter()
                .all(|reason| reason.code != crate::reason::ReasonCode::Ok)
        );
    }
}
