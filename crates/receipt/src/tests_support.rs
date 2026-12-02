//! Fixtures for the receipt crate's tests and for engine integration tests.
//!
//! These are *inputs*, never expected outputs: every test derives the verdict from them, so a
//! change in the rules shows up as a diff, not as an automatically-accepted golden. The one
//! exception is [`sample_v1_receipt`], which is sealed by the **v1** derivation: it exists to prove
//! the dual reader still verifies a receipt/1 document with its own rules.

use codedon_model::ReceiptId;
use codedon_model::time::Timestamp;

use crate::model::{
    AdmissibilityFacts, Baseline, BaselineCheck, CheckSpec, Claim, ClaimKind, Collection, Evidence,
    EvidenceKind, EvidenceStatus, EvidenceTier, Limits, Producer, ProducerRole, Receipt,
    ReceiptSubject, Seal, Signing, Task, Tool, WorkspaceRef,
};

/// A 64-hex artefact digest used by the fixtures.
pub const ARTIFACT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
/// A 64-hex suite digest used by the fixtures.
pub const SUITE: &str = "5555555555555555555555555555555555555555555555555555555555555555";

fn created() -> Timestamp {
    Timestamp::parse("2026-12-02T11:41:42.000Z").expect("timestamp")
}

/// When the fixture evidence was captured (one minute before creation).
#[must_use]
pub fn captured() -> Timestamp {
    Timestamp::parse("2026-12-02T11:40:42.000Z").expect("timestamp")
}

/// One evidence record with the usual fields filled in.
#[must_use]
pub fn evidence(
    id: &str,
    kind: EvidenceKind,
    status: EvidenceStatus,
    tier: EvidenceTier,
    artifact_sha256: Option<String>,
) -> Evidence {
    Evidence {
        id: id.to_string(),
        check_id: Some(match kind {
            EvidenceKind::Test => "test".to_string(),
            EvidenceKind::Build => "build".to_string(),
            other => other.as_str().to_string(),
        }),
        kind,
        status,
        tier,
        tool: "cargo test".to_string(),
        argv: vec!["cargo".to_string(), "test".to_string()],
        exit_code: Some(0),
        duration_ms: Some(4123),
        stdout_sha256: Some("b".repeat(64)),
        stderr_sha256: None,
        format: Some("cargo-text".to_string()),
        detail: None,
        artifact_sha256,
        stochastic: false,
        run: None,
        captured_at: captured(),
        required: true,
        output_truncated: false,
        producer: Producer {
            role: ProducerRole::Verifier,
            id: "codedon".to_string(),
            session: None,
        },
    }
}

/// A T5 prose record (never evidence).
#[must_use]
pub fn prose(id: &str) -> Evidence {
    let mut record = evidence(
        id,
        EvidenceKind::Prose,
        EvidenceStatus::Passed,
        EvidenceTier::T5,
        None,
    );
    record.check_id = None;
    record.argv.clear();
    record.exit_code = None;
    record.tool = "agent message".to_string();
    record
}

fn check(id: &str, argv: &[&str], estimate_s: u64, why: &str, what: &str) -> CheckSpec {
    CheckSpec {
        id: id.to_string(),
        argv: argv.iter().map(|part| (*part).to_string()).collect(),
        cwd: None,
        timeout_s: Some(900),
        format: Some("cargo-text".to_string()),
        required: true,
        why: Some(why.to_string()),
        what_would_verify: Some(what.to_string()),
        estimate_s: Some(estimate_s),
    }
}

/// A receipt/2 document that derives as `verified`: independent T2 test+build evidence bound to
/// the artefact, full coverage of the declared checks, fresh, with a baseline suite pin.
#[must_use]
pub fn sample_receipt() -> Receipt {
    let mut receipt = Receipt::new(
        ReceiptId::parse("rcpt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("id"),
        created(),
        Tool {
            name: "codedon".to_string(),
            version: "0.1.0".to_string(),
            binary_sha256: Some("c".repeat(64)),
        },
        WorkspaceRef {
            id: "ws_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string(),
            root: "C:/work/proj".to_string(),
            name: "proj".to_string(),
            engine: "rust".to_string(),
        },
        ReceiptSubject {
            commit: Some("d".repeat(40)),
            tree: Some("e".repeat(40)),
            base_commit: Some("f".repeat(40)),
            dirty: false,
            artifact_sha256: ARTIFACT.to_string(),
            materials: vec![crate::model::Material {
                path: "src/lib.rs".to_string(),
                sha256: "1".repeat(64),
            }],
        },
        Task {
            id: "task-1".to_string(),
            intent: "fix the header split".to_string(),
            scope: vec!["src/lib.rs".to_string()],
        },
        Claim {
            outcome: "the header split is fixed and a regression test exists".to_string(),
            kind: ClaimKind::Behaviour,
            truth_condition: "the pinned suite passes against the artefact".to_string(),
            does: vec!["split the header from the body".to_string()],
            does_not: vec!["change the public API".to_string()],
            required_checks: vec!["test".to_string(), "build".to_string()],
        },
    );
    receipt.checks = vec![
        check(
            "test",
            &["cargo", "test", "--locked"],
            40,
            "the claimed behaviour is only verified by the pinned suite",
            "run the pinned test suite against this artefact",
        ),
        check(
            "build",
            &["cargo", "check", "--locked"],
            12,
            "the change must still compile",
            "run `cargo check` against this artefact",
        ),
    ];
    receipt.evidence = vec![
        evidence(
            "ev_test",
            EvidenceKind::Test,
            EvidenceStatus::Passed,
            EvidenceTier::T2,
            Some(ARTIFACT.to_string()),
        ),
        evidence(
            "ev_build",
            EvidenceKind::Build,
            EvidenceStatus::Passed,
            EvidenceTier::T2,
            Some(ARTIFACT.to_string()),
        ),
    ];
    receipt.baseline = Some(Baseline {
        base_commit: Some("f".repeat(40)),
        checks: vec![
            BaselineCheck {
                id: "test".to_string(),
                status: EvidenceStatus::Passed,
                evidence_sha256: "2".repeat(64),
            },
            BaselineCheck {
                id: "build".to_string(),
                status: EvidenceStatus::Passed,
                evidence_sha256: "3".repeat(64),
            },
        ],
        captured_at: captured(),
        captured_by: "codedon".to_string(),
        suite_sha256: Some(SUITE.to_string()),
        suite_skip_markers: vec!["#[ignore".to_string()],
        suite_files: vec!["tests/header.rs".to_string()],
        artifact_sha256: Some(ARTIFACT.to_string()),
    });
    receipt.admissibility = AdmissibilityFacts {
        evaluator_locked: true,
        suite_sha256: Some(SUITE.to_string()),
        declared_suite_sha256: Some(SUITE.to_string()),
        test_files_touched_by_producer: Vec::new(),
        skips_added: false,
        flaky: Vec::new(),
    };
    receipt.limits = Limits {
        max_age_s: 3600,
        min_agreeing_runs: 3,
    };
    receipt.collection = Collection::complete(created());
    receipt.sealed = Some(Seal {
        sealed_at: created(),
        sealed_by: Some("codedon".to_string()),
    });
    receipt.signing = Signing::unsigned();
    receipt.verdict = crate::verdict::derive(&receipt).to_verdict();
    receipt
}

/// A receipt/1 document sealed by the legacy derivation (for the dual-reader tests).
#[must_use]
pub fn sample_v1_receipt() -> crate::v1::Receipt {
    use crate::v1::model::{
        Baseline as V1Baseline, BaselineCheck as V1BaselineCheck, Claim as V1Claim,
        Coverage as V1Coverage, Evidence as V1Evidence, Freshness as V1Freshness,
        Independence as V1Independence, Producer as V1Producer, ReceiptSubject as V1Subject,
        Signing as V1Signing, Task as V1Task, Tool as V1Tool, WorkspaceRef as V1Workspace,
    };
    let created = created();
    let mut receipt = crate::v1::Receipt::new_draft(
        ReceiptId::parse("rcpt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f7").expect("id"),
        created,
        V1Tool {
            name: "codedon".to_string(),
            version: "0.1.0".to_string(),
            binary_sha256: None,
        },
        V1Workspace {
            root: "C:/work/proj".to_string(),
            name: "proj".to_string(),
            engine: "rust".to_string(),
        },
        V1Subject {
            commit: Some("d".repeat(40)),
            tree: Some("e".repeat(40)),
            base_commit: Some("f".repeat(40)),
            dirty: false,
            artifact_sha256: ARTIFACT.to_string(),
            materials: Vec::new(),
        },
        V1Task {
            id: "task-1".to_string(),
            intent: "fix the header split".to_string(),
            scope: Vec::new(),
            kind: "change".to_string(),
        },
        V1Claim {
            outcome: "the header split is fixed".to_string(),
            kind: "behaviour".to_string(),
            truth_condition: "the pinned suite passes".to_string(),
            does: Vec::new(),
            does_not: Vec::new(),
            required_checks: vec!["test".to_string(), "build".to_string()],
        },
    );
    let mut record = V1Evidence {
        id: "ev_test".to_string(),
        check_id: Some("test".to_string()),
        kind: crate::v1::EvidenceKind::Test,
        status: crate::v1::EvidenceStatus::Passed,
        tier: crate::v1::EvidenceTier::T2,
        tool: "cargo test".to_string(),
        argv: vec!["cargo".to_string(), "test".to_string()],
        exit_code: Some(0),
        duration_ms: Some(4123),
        stdout_sha256: Some("b".repeat(64)),
        stderr_sha256: None,
        format: Some("cargo-text".to_string()),
        detail: None,
        artifact_sha256: Some(ARTIFACT.to_string()),
        stochastic: false,
        run: None,
        producer: V1Producer {
            role: crate::v1::ProducerRole::Verifier,
            id: "codedon".to_string(),
            session: None,
        },
    };
    let build = {
        let mut build = record.clone();
        build.id = "ev_build".to_string();
        build.check_id = Some("build".to_string());
        build.kind = crate::v1::EvidenceKind::Build;
        build
    };
    record.check_id = Some("test".to_string());
    receipt.evidence = vec![record, build];
    receipt.baseline = Some(V1Baseline {
        base_commit: Some("f".repeat(40)),
        checks: vec![
            V1BaselineCheck {
                id: "test".to_string(),
                status: crate::v1::EvidenceStatus::Passed,
                evidence_sha256: "2".repeat(64),
            },
            V1BaselineCheck {
                id: "build".to_string(),
                status: crate::v1::EvidenceStatus::Passed,
                evidence_sha256: "3".repeat(64),
            },
        ],
        captured_at: created,
        captured_by: "codedon".to_string(),
    });
    receipt.verdict.coverage = V1Coverage {
        required: vec!["test".to_string(), "build".to_string()],
        run: vec!["build".to_string(), "test".to_string()],
        passed: vec!["build".to_string(), "test".to_string()],
        failed: Vec::new(),
        errored: Vec::new(),
        not_run: Vec::new(),
        grade: "full".to_string(),
        ratio: 1.0,
    };
    receipt.verdict.independence = V1Independence {
        grade: "independent".to_string(),
        oracle: Some("pinned_suite".to_string()),
        producers: vec![V1Producer {
            role: crate::v1::ProducerRole::Verifier,
            id: "codedon".to_string(),
            session: None,
        }],
        distinct_sessions: 0,
        oracle_editable_by_producer: false,
    };
    receipt.verdict.freshness = V1Freshness {
        artifact_sha256: Some(ARTIFACT.to_string()),
        evidence_artifact_sha256: Some(ARTIFACT.to_string()),
        age_s: Some(60),
        max_age_s: Some(3600),
        stale: false,
    };
    receipt.signing = V1Signing::unsigned();
    receipt.verdict = crate::v1::derive(&receipt).to_verdict();
    receipt
}

/// A v2 receipt that is internally inconsistent: the stored verdict was edited after sealing.
#[must_use]
pub fn tampered_stored_verdict() -> Receipt {
    let mut receipt = sample_receipt();
    receipt.verdict.unverified.push(crate::model::Unverified {
        check_id: "claim".to_string(),
        why: "edited after the seal".to_string(),
        what_would_verify: "nothing".to_string(),
        estimate_s: None,
        owner: crate::model::Owner::Human,
    });
    receipt
}

#[cfg(test)]
mod tests {
    use super::{ARTIFACT, sample_receipt, sample_v1_receipt};

    #[test]
    fn the_v2_fixture_is_self_consistent() {
        let receipt = sample_receipt();
        receipt.validate().expect("valid v2 fixture");
        assert_eq!(
            receipt.verdict.state,
            codedon_model::ReceiptVerdict::Verified
        );
        assert_eq!(receipt.subject.artifact_sha256, ARTIFACT);
        assert!(crate::verdict::verify(&receipt).is_ok());
    }

    #[test]
    fn the_v1_fixture_is_sealed_by_the_legacy_derivation() {
        let receipt = sample_v1_receipt();
        assert!(crate::v1::verify(&receipt).is_ok());
        assert_eq!(
            receipt.verdict.state,
            codedon_model::ReceiptVerdict::Verified
        );
    }
}
