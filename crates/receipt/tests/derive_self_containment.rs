//! G2: `derive` is a pure function of the receipt's evidence/subject/claim/limits.
//!
//! The stored verdict is a seal-time snapshot. B2's correctness fix (research §3.3 D2) is that the
//! derivation never reads it, so an attacker who edits `verdict.reasons`, `unverified`, `freshness`,
//! `coverage` details, `independence`, `tally`, `contradictions` or `admissibility` must not change
//! the derived state. This test mutates every one of those blocks with a seeded generator and
//! asserts the derivation is byte-identical; then it mutates the *inputs* and asserts the
//! derivation does react.

use codedon_receipt::model::{Collection, EvidenceStatus, EvidenceTier, Limits, Owner};
use codedon_receipt::tests_support::sample_receipt;
use codedon_receipt::verdict::derive;

/// A tiny deterministic LCG (no `rand` dependency, reproducible failures).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0
    }

    fn index(&mut self, len: usize) -> usize {
        usize::try_from(self.next() % len as u64).unwrap_or(0)
    }
}

#[test]
fn mutating_the_stored_verdict_never_changes_the_derivation() {
    let base = sample_receipt();
    let expected = derive(&base);
    let mut rng = Lcg(0x000c_0ded_0bb2_0001);
    for iteration in 0..300 {
        let mut receipt = base.clone();
        match rng.index(10) {
            0 => receipt.verdict.state = codedon_model::ReceiptVerdict::Verified,
            1 => receipt.verdict.reasons.clear(),
            2 => receipt
                .verdict
                .reasons
                .push(codedon_receipt::model::Reason {
                    code: codedon_receipt::reason::ReasonCode::Malformed,
                    severity: codedon_receipt::reason::Severity::Info,
                    detail: "injected".to_string(),
                    evidence_ids: Vec::new(),
                }),
            3 => receipt
                .verdict
                .unverified
                .push(codedon_receipt::model::Unverified {
                    check_id: "claim".to_string(),
                    why: "injected".to_string(),
                    what_would_verify: "nothing".to_string(),
                    estimate_s: Some(1),
                    owner: Owner::Human,
                }),
            4 => receipt.verdict.freshness.stale = !receipt.verdict.freshness.stale,
            5 => receipt.verdict.coverage.run.clear(),
            6 => receipt.verdict.independence.grade = "self_attested".to_string(),
            7 => {
                receipt.verdict.tally.positive = 99;
                receipt.verdict.tally.negative = 0;
            }
            8 => receipt
                .verdict
                .contradictions
                .push(codedon_receipt::model::Contradiction {
                    check_id: "claim".to_string(),
                    kind: codedon_receipt::model::ContradictionKind::Negative,
                    evidence_ids: Vec::new(),
                    detail: "injected".to_string(),
                }),
            _ => receipt.verdict.admissibility.evaluator_locked = false,
        }
        assert_eq!(
            derive(&receipt),
            expected,
            "the derivation changed after a stored-verdict mutation (iteration {iteration})"
        );
    }
}

#[test]
fn mutating_the_inputs_does_change_the_derivation() {
    let base = sample_receipt();
    let expected = derive(&base);

    let mut evidence = base.clone();
    evidence.evidence[0].status = EvidenceStatus::Failed;
    assert_ne!(derive(&evidence), expected);

    let mut tier = base.clone();
    for record in &mut tier.evidence {
        record.tier = EvidenceTier::T4;
    }
    assert_ne!(derive(&tier), expected);

    let mut captured = base.clone();
    for record in &mut captured.evidence {
        record.captured_at =
            codedon_model::time::Timestamp::parse("2026-12-01T00:00:00.000Z").expect("ts");
    }
    captured.limits = Limits {
        max_age_s: 30,
        min_agreeing_runs: 3,
    };
    assert_ne!(derive(&captured), expected);

    let mut collection = base.clone();
    collection.collection = Collection::open(collection.created_at, 1);
    assert_ne!(derive(&collection), expected);

    let mut claim = base.clone();
    claim.claim.kind = codedon_receipt::model::ClaimKind::Security;
    assert_ne!(derive(&claim), expected);

    let mut inadmissible = base.clone();
    inadmissible.admissibility.evaluator_locked = false;
    assert_ne!(derive(&inadmissible), expected);
}

#[test]
fn freshness_comes_from_captured_at_created_at_and_limits() {
    let mut receipt = sample_receipt();
    receipt.limits.max_age_s = 120;
    let derived = derive(&receipt);
    assert_eq!(derived.freshness.max_age_s, Some(120));
    assert_eq!(derived.freshness.age_s, Some(60));
    assert!(!derived.freshness.stale);

    receipt.limits.max_age_s = 30;
    let derived = derive(&receipt);
    assert!(derived.freshness.stale);

    receipt.limits.max_age_s = 0;
    let derived = derive(&receipt);
    assert_eq!(derived.freshness.max_age_s, None);
    assert!(!derived.freshness.stale);
}
