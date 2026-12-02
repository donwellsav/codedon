//! The B2 fail-closed table (research `docs/research/phase-b2-receipts.md` §4.3, 22 cases).
//!
//! Each case is a receipt the product can really produce, and the state/reason the verdict engine
//! must produce for it. The numbers are the research document's; the test names carry them.

use codedon_model::ReceiptVerdict;
use codedon_receipt::document::ReceiptDocument;
use codedon_receipt::export::{export_dsse, svr_statement};
use codedon_receipt::model::{
    ClaimKind, Collection, CommitState, EvidenceKind, EvidenceStatus, EvidenceTier, Material,
    Owner, Producer, ProducerRole, RecheckSignature, SignatureStatus,
};
use codedon_receipt::reason::ReasonCode;
use codedon_receipt::recheck::{Observation, acceptance, evaluate, signature_status};
use codedon_receipt::tests_support::{evidence, prose, sample_receipt, sample_v1_receipt};
use codedon_receipt::verdict::{derive, verify};

fn has_reason(derived: &codedon_receipt::verdict::DerivedVerdict, code: ReasonCode) -> bool {
    derived.reasons.iter().any(|reason| reason.code == code)
}

#[test]
fn case_1_an_independent_t2_run_on_an_intact_baseline_is_verified() {
    let receipt = sample_receipt();
    let derived = derive(&receipt);
    assert_eq!(derived.state, ReceiptVerdict::Verified);
    assert!(has_reason(&derived, ReasonCode::Ok));
    assert!(verify(&receipt).is_ok());
}

#[test]
fn case_2_an_edited_test_file_is_unassessable() {
    let mut receipt = sample_receipt();
    receipt.admissibility.test_files_touched_by_producer = vec!["tests/header.rs".to_string()];
    let derived = derive(&receipt);
    assert_eq!(derived.state, ReceiptVerdict::Unassessable);
    assert!(has_reason(&derived, ReasonCode::TestFilesEdited));
    assert!(
        derived
            .admissibility
            .inadmissible
            .iter()
            .all(|row| { row.reason == ReasonCode::TestFilesEdited })
    );
}

#[test]
fn case_3_an_added_skip_marker_is_unassessable() {
    let mut receipt = sample_receipt();
    receipt.admissibility.skips_added = true;
    let derived = derive(&receipt);
    assert_eq!(derived.state, ReceiptVerdict::Unassessable);
    assert!(has_reason(&derived, ReasonCode::SuiteSkipsAdded));
}

#[test]
fn case_4_a_changed_suite_hash_is_unassessable() {
    let mut receipt = sample_receipt();
    receipt.admissibility.suite_sha256 = Some("7".repeat(64));
    receipt.admissibility.declared_suite_sha256 = Some("6".repeat(64));
    let derived = derive(&receipt);
    assert_eq!(derived.state, ReceiptVerdict::Unassessable);
    assert!(has_reason(&derived, ReasonCode::SuiteHashChanged));
}

#[test]
fn case_5_an_artefact_mismatch_is_unassessable() {
    let mut receipt = sample_receipt();
    for record in &mut receipt.evidence {
        record.artifact_sha256 = Some("8".repeat(64));
    }
    let derived = derive(&receipt);
    assert_eq!(derived.state, ReceiptVerdict::Unassessable);
    assert!(has_reason(&derived, ReasonCode::EvidenceArtifactMismatch));
}

#[test]
fn case_6_workspace_drift_is_a_recheck_fact_that_blocks_acceptance() {
    let mut receipt = sample_receipt();
    let mut observed = clean_observation(&receipt);
    observed.artifact_sha256 = Some("9".repeat(64));
    observed.materials = vec![Material {
        path: "src/lib.rs".to_string(),
        sha256: "9".repeat(64),
    }];
    let recheck = evaluate(&receipt, &observed);
    assert_eq!(recheck.drift.changed, vec!["src/lib.rs"]);
    assert!(!recheck.is_current());
    receipt.recheck = Some(recheck);
    // The sealed state is preserved as historical; acceptance is blocked.
    assert_eq!(derive(&receipt).state, ReceiptVerdict::Verified);
    let gate = acceptance(&receipt, true);
    assert!(!gate.accepted);
    assert!(gate.blocked_by.contains(&ReasonCode::ArtifactDrifted));
}

#[test]
fn case_7_two_disagreeing_runs_are_contradicted() {
    let mut receipt = sample_receipt();
    let mut failure = evidence(
        "ev_slow",
        EvidenceKind::Test,
        EvidenceStatus::Failed,
        EvidenceTier::T2,
        Some(receipt.subject.artifact_sha256.clone()),
    );
    failure.check_id = Some("test".to_string());
    receipt.evidence.push(failure);
    let derived = derive(&receipt);
    assert_eq!(derived.state, ReceiptVerdict::Contradicted);
    assert!(has_reason(&derived, ReasonCode::ConflictUnresolved));
    assert!(
        derived
            .contradictions
            .iter()
            .any(|row| row.kind == codedon_receipt::model::ContradictionKind::Conflict)
    );
}

#[test]
fn case_8_one_admissible_failure_is_contradicted() {
    let mut receipt = sample_receipt();
    receipt.evidence = vec![evidence(
        "ev_test",
        EvidenceKind::Test,
        EvidenceStatus::Failed,
        EvidenceTier::T2,
        Some(receipt.subject.artifact_sha256.clone()),
    )];
    let derived = derive(&receipt);
    assert_eq!(derived.state, ReceiptVerdict::Contradicted);
    assert!(has_reason(&derived, ReasonCode::NegativeEvidence));
}

#[test]
fn case_9_only_the_agents_own_turn_is_partial() {
    let mut receipt = sample_receipt();
    receipt.checks.clear();
    receipt.evidence = vec![evidence(
        "ev_turn",
        EvidenceKind::AgentTurn,
        EvidenceStatus::Passed,
        EvidenceTier::T4,
        Some(receipt.subject.artifact_sha256.clone()),
    )];
    receipt.evidence[0].producer = Producer {
        role: ProducerRole::Agent,
        id: "claude-code-acp".to_string(),
        session: Some("sess-1".to_string()),
    };
    let derived = derive(&receipt);
    assert_eq!(derived.state, ReceiptVerdict::Partial);
    assert!(has_reason(&derived, ReasonCode::SelfAttestedOnly));
}

#[test]
fn case_10_prose_only_is_unverified() {
    let mut receipt = sample_receipt();
    receipt.evidence = vec![prose("ev_prose")];
    let derived = derive(&receipt);
    assert_eq!(derived.state, ReceiptVerdict::Unverified);
    assert!(has_reason(&derived, ReasonCode::ProseOnly));
    assert!(!derived.prose_used_as_evidence);
}

#[test]
fn case_11_a_regression_claim_without_a_baseline_is_unverified() {
    let mut receipt = sample_receipt();
    receipt.claim.kind = ClaimKind::Regression;
    receipt.baseline = None;
    receipt.evidence.clear();
    let derived = derive(&receipt);
    assert_eq!(derived.state, ReceiptVerdict::Unverified);
    assert!(has_reason(&derived, ReasonCode::BaselineAbsent));
}

#[test]
fn case_12_a_missing_tool_is_unverified() {
    let mut receipt = sample_receipt();
    for record in &mut receipt.evidence {
        record.status = EvidenceStatus::Unavailable;
        record.exit_code = None;
    }
    let derived = derive(&receipt);
    assert_eq!(derived.state, ReceiptVerdict::Unverified);
    assert!(has_reason(&derived, ReasonCode::ToolUnavailable));
    assert!(
        derived
            .unverified
            .iter()
            .any(|row| row.owner == Owner::Tool)
    );
}

#[test]
fn case_13_a_required_check_not_run_is_partial_with_an_actionable_row() {
    let mut receipt = sample_receipt();
    receipt.claim.required_checks = vec![
        "test".to_string(),
        "build".to_string(),
        "clippy".to_string(),
    ];
    let derived = derive(&receipt);
    assert_eq!(derived.state, ReceiptVerdict::Partial);
    assert!(has_reason(&derived, ReasonCode::CoverageIncomplete));
    let row = derived
        .coverage
        .not_run
        .iter()
        .find(|row| row.check_id == "clippy")
        .expect("clippy row");
    assert!(!row.why.is_empty());
    assert!(!row.what_would_verify.is_empty());
}

#[test]
fn case_14_a_stochastic_check_with_one_run_is_partial() {
    let mut receipt = sample_receipt();
    receipt.claim.kind = ClaimKind::Performance;
    receipt.claim.required_checks = vec!["perf".to_string()];
    let mut run = evidence(
        "ev_perf",
        EvidenceKind::Test,
        EvidenceStatus::Passed,
        EvidenceTier::T2,
        Some(receipt.subject.artifact_sha256.clone()),
    );
    run.check_id = Some("perf".to_string());
    run.stochastic = true;
    run.run = Some(1);
    receipt.evidence = vec![run];
    let derived = derive(&receipt);
    assert_eq!(derived.state, ReceiptVerdict::Partial);
    assert!(has_reason(&derived, ReasonCode::InsufficientRuns));
    assert!(
        derived
            .unverified
            .iter()
            .any(|row| row.check_id == "perf" && row.owner == Owner::Rerun)
    );
}

#[test]
fn case_15_a_waiver_never_changes_the_state() {
    let mut receipt = sample_receipt();
    let mut approval = evidence(
        "ev_waiver",
        EvidenceKind::Approval,
        EvidenceStatus::Passed,
        EvidenceTier::T3,
        None,
    );
    approval.producer.role = ProducerRole::Human;
    receipt.evidence.push(approval);
    let derived = derive(&receipt);
    assert_eq!(derived.state, ReceiptVerdict::Partial);
    assert!(has_reason(&derived, ReasonCode::WaiverAccepted));
}

#[test]
fn case_16_a_security_claim_at_t2_and_a_licence_claim_at_t4_both_cap() {
    let mut security = sample_receipt();
    security.claim.kind = ClaimKind::Security;
    let derived = derive(&security);
    assert_eq!(derived.state, ReceiptVerdict::Partial);
    assert!(has_reason(&derived, ReasonCode::IndependenceFloor));

    let mut licence = sample_receipt();
    licence.claim.kind = ClaimKind::Licence;
    for record in &mut licence.evidence {
        record.tier = EvidenceTier::T4;
    }
    let derived = derive(&licence);
    assert_eq!(derived.state, ReceiptVerdict::Partial);
    assert!(
        has_reason(&derived, ReasonCode::SelfAttestedOnly)
            || has_reason(&derived, ReasonCode::IndependenceFloor)
    );
}

#[test]
fn case_17_stale_evidence_caps_at_partial() {
    let mut receipt = sample_receipt();
    receipt.limits.max_age_s = 30;
    for record in &mut receipt.evidence {
        record.captured_at =
            codedon_model::time::Timestamp::parse("2026-12-01T00:00:00.000Z").expect("ts");
    }
    let derived = derive(&receipt);
    assert_eq!(derived.state, ReceiptVerdict::Partial);
    assert!(derived.freshness.stale);
    assert!(has_reason(&derived, ReasonCode::StaleEvidence));
}

#[test]
fn case_18_editing_the_stored_verdict_breaks_verification() {
    let mut receipt = sample_receipt();
    receipt.verdict.reasons.clear();
    let error = verify(&receipt).expect_err("tampered reasons");
    assert!(error.detail.contains("verdict sha256"));
    receipt = sample_receipt();
    receipt
        .verdict
        .unverified
        .push(codedon_receipt::model::Unverified {
            check_id: "claim".to_string(),
            why: "injected".to_string(),
            what_would_verify: "nothing".to_string(),
            estimate_s: None,
            owner: Owner::Human,
        });
    assert!(verify(&receipt).is_err());
    receipt = sample_receipt();
    receipt.verdict.coverage.run.clear();
    assert!(verify(&receipt).is_err());
    receipt = sample_receipt();
    receipt.verdict.freshness.age_s = Some(1);
    assert!(verify(&receipt).is_err());
}

#[test]
fn case_19_a_v1_document_is_readable_verifiable_and_says_what_is_missing() {
    let v1 = sample_v1_receipt();
    let bytes = serde_json::to_vec(&v1).expect("serialize");
    let document = ReceiptDocument::parse(&bytes).expect("parse");
    assert!(document.pre_v2());
    let verification = document.verify();
    assert!(verification.matches_stored);
    let view = document.view();
    assert!(
        view.limitations
            .iter()
            .any(|line| line.contains("receipt/1"))
    );
    assert!(view.checks.is_empty());
    assert!(
        view.verdict
            .unverified
            .iter()
            .all(|row| row.estimate_s.is_none())
    );
    // The export keeps the v1 predicate URI.
    let statement = codedon_receipt::export::export_statement(&document);
    assert_eq!(
        statement.predicate_type,
        codedon_receipt::export::PREDICATE_TYPE_V1
    );
    // A v1 receipt still has SVR properties (no VSA).
    let svr = svr_statement(&document);
    assert_eq!(
        svr["predicateType"],
        codedon_receipt::export::SVR_PREDICATE_TYPE
    );
}

#[test]
fn case_20_an_interrupted_collection_is_partial() {
    let mut receipt = sample_receipt();
    receipt.collection = Collection::open(receipt.created_at, 1);
    let derived = derive(&receipt);
    assert_eq!(derived.state, ReceiptVerdict::Partial);
    assert!(has_reason(&derived, ReasonCode::CollectionInterrupted));
    assert!(
        derived
            .unverified
            .iter()
            .any(|row| row.owner == Owner::Collector)
    );
}

#[test]
fn case_21_an_unsigned_receipt_is_valid_and_the_export_says_so() {
    let receipt = sample_receipt();
    assert_eq!(receipt.signing.profile, "unsigned");
    let document = ReceiptDocument::V2(Box::new(receipt));
    let envelope = export_dsse(&document);
    assert!(envelope.signatures.is_empty());
    assert!(!envelope.is_signed());
}

#[cfg(feature = "sign")]
#[test]
fn case_22_a_valid_signature_with_an_unknown_key_is_informational() {
    let key = codedon_receipt::sign::generate_keypair().expect("key");
    let mut receipt = sample_receipt();
    receipt.signing =
        codedon_receipt::sign::sign_receipt(&receipt, &key.secret_key_text).expect("sign");
    let verified = codedon_receipt::sign::verify_receipt(&receipt);
    assert!(verified.is_ok());
    let signature = signature_status(&receipt, verified.as_ref().copied(), Some(false));
    assert_eq!(signature.state, SignatureStatus::Valid);
    assert_eq!(signature.trusted, Some(false));
    // The verdict is unchanged by the signature.
    assert_eq!(derive(&receipt).state, ReceiptVerdict::Verified);
    let mut observed = clean_observation(&receipt);
    observed.signature = signature;
    let recheck = evaluate(&receipt, &observed);
    // Trust is informational: a valid-but-unknown key does not block acceptance.
    assert!(
        recheck
            .reasons()
            .contains(&ReasonCode::SignatureTrustUnknown)
    );
}

fn clean_observation(receipt: &codedon_receipt::model::Receipt) -> Observation {
    let suite = receipt
        .baseline
        .as_ref()
        .and_then(|baseline| baseline.suite_sha256.clone());
    Observation {
        checked_at: codedon_receipt::tests_support::captured(),
        root_available: true,
        artifact_sha256: Some(receipt.subject.artifact_sha256.clone()),
        materials: receipt.subject.materials.clone(),
        suite_sha256: suite,
        commit_state: CommitState::Present,
        signature: RecheckSignature {
            state: SignatureStatus::Unsigned,
            key_id: None,
            trusted: None,
            detail: None,
        },
    }
}
