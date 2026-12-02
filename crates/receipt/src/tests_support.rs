//! Fixtures for the receipt crate's tests and for engine integration tests.
//!
//! These are *inputs*, never expected outputs: every test derives the verdict from them, so a
//! change in the rules shows up as a diff, not as an automatically-accepted golden.

use codedon_model::ReceiptId;
use codedon_model::time::Timestamp;

use crate::model::{
    Baseline, BaselineCheck, Claim, Coverage, Evidence, EvidenceKind, EvidenceStatus, EvidenceTier,
    Freshness, Independence, Producer, ProducerRole, Receipt, ReceiptSubject, Signing, Task, Tool,
    WorkspaceRef,
};

/// A 64-hex artefact digest used by the fixtures.
pub const ARTIFACT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn timestamp() -> Timestamp {
    Timestamp::parse("2026-12-02T11:41:42.000Z").expect("timestamp")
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

/// A receipt that derives as `verified`: independent T2 test+build evidence bound to the artefact,
/// full coverage of the required checks, fresh, with a baseline.
#[must_use]
pub fn sample_receipt() -> Receipt {
    let mut receipt = Receipt::new_draft(
        ReceiptId::parse("rcpt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("id"),
        timestamp(),
        Tool {
            name: "codedon".to_string(),
            version: "0.1.0".to_string(),
            binary_sha256: Some("c".repeat(64)),
        },
        WorkspaceRef {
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
            kind: "change".to_string(),
        },
        Claim {
            outcome: "the header split is fixed and a regression test exists".to_string(),
            kind: "behaviour".to_string(),
            truth_condition: "the pinned suite passes against the artefact".to_string(),
            does: vec!["split the header from the body".to_string()],
            does_not: vec!["change the public API".to_string()],
            required_checks: vec!["test".to_string(), "build".to_string()],
        },
    );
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
        captured_at: timestamp(),
        captured_by: "codedon".to_string(),
    });
    receipt.verdict.coverage = Coverage {
        required: vec!["test".to_string(), "build".to_string()],
        run: vec!["build".to_string(), "test".to_string()],
        passed: vec!["build".to_string(), "test".to_string()],
        failed: Vec::new(),
        errored: Vec::new(),
        not_run: Vec::new(),
        grade: "full".to_string(),
        ratio: 1.0,
    };
    receipt.verdict.independence = Independence {
        grade: "independent".to_string(),
        oracle: Some("pinned_suite".to_string()),
        producers: vec![Producer {
            role: ProducerRole::Verifier,
            id: "codedon".to_string(),
            session: None,
        }],
        distinct_sessions: 0,
        oracle_editable_by_producer: false,
    };
    receipt.verdict.freshness = Freshness {
        artifact_sha256: Some(ARTIFACT.to_string()),
        evidence_artifact_sha256: Some(ARTIFACT.to_string()),
        age_s: Some(60),
        max_age_s: Some(3600),
        stale: false,
    };
    receipt.signing = Signing::unsigned();
    // Seal the sample with the derivation so `verify` accepts it. `sample_receipt` is defined
    // before `verdict` in the module graph; using the function here is the point of the fixture.
    receipt.verdict = crate::verdict::derive(&receipt).to_verdict();
    receipt
}
