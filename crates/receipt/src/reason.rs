//! The closed reason-code vocabulary.
//!
//! Every verdict downgrade records one of these; an unknown code is a deserialization error.
//! The vocabulary is closed on purpose: a receipt that says "why" in prose is not machine-checkable,
//! and a new code is a reviewed change to this file (`receipt-design.md` verdict rule 7).

use serde::{Deserialize, Serialize};

/// How a reason affected the verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// The reason alone forces `contradicted` or `unassessable`.
    Blocking,
    /// The reason caps the verdict below `verified`.
    Capping,
    /// The reason is recorded but changes no state.
    Info,
}

/// One closed reason code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasonCode {
    /// Everything required ran and passed.
    Ok,
    /// No evidence records at all.
    NoEvidence,
    /// Only T5 prose was offered.
    ProseOnly,
    /// The pre-change baseline is absent.
    BaselineAbsent,
    /// A tool the claim needs was unavailable.
    ToolUnavailable,
    /// Some required checks ran and passed; not all.
    CoverageIncomplete,
    /// A required check did not run.
    NotRun,
    /// A check errored.
    Errored,
    /// The evidence does not meet the independence floor for the claim kind.
    IndependenceFloor,
    /// All positive evidence came from the agent's own session.
    SelfAttestedOnly,
    /// A stochastic check has fewer than three agreeing runs.
    InsufficientRuns,
    /// The evidence is older than the allowed age.
    StaleEvidence,
    /// The producer edited the test files the claim is checked against.
    TestFilesEdited,
    /// The pinned suite hash differs from the declared one.
    SuiteHashChanged,
    /// The producer added skips to the suite.
    SuiteSkipsAdded,
    /// An evidence record was produced against a different artefact.
    EvidenceArtifactMismatch,
    /// Two admissible sources disagree.
    ConflictUnresolved,
    /// Admissible negative evidence exists.
    NegativeEvidence,
    /// A human waived the requirement (never promotes).
    WaiverAccepted,
    /// The evaluator was not locked.
    EvaluatorUnlocked,
    /// The stored verdict differs from the re-derived one.
    VerdictMismatch,
    /// The receipt is malformed for the operation.
    Malformed,
    /// The claim was not checked at all.
    NotChecked,
    // ── receipt/2 additions (phase B2, research §4.2) ───────────────────────────────────
    /// The engine stopped in the middle of a collect; the receipt is incomplete, never clean.
    CollectionInterrupted,
    /// The workspace artefact no longer matches what the receipt recorded (a re-check fact).
    ArtifactDrifted,
    /// The pinned suite no longer matches the baseline (a re-check fact).
    SuiteDrifted,
    /// The signature is valid but the signing key is not trusted here (informational).
    SignatureTrustUnknown,
    /// A verifier was needed to re-check but is unavailable (git, keyring, workspace root).
    VerifierUnavailable,
}

impl ReasonCode {
    /// The wire string (`snake_case`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::NoEvidence => "no_evidence",
            Self::ProseOnly => "prose_only",
            Self::BaselineAbsent => "baseline_absent",
            Self::ToolUnavailable => "tool_unavailable",
            Self::CoverageIncomplete => "coverage_incomplete",
            Self::NotRun => "not_run",
            Self::Errored => "errored",
            Self::IndependenceFloor => "independence_floor",
            Self::SelfAttestedOnly => "self_attested_only",
            Self::InsufficientRuns => "insufficient_runs",
            Self::StaleEvidence => "stale_evidence",
            Self::TestFilesEdited => "test_files_edited",
            Self::SuiteHashChanged => "suite_hash_changed",
            Self::SuiteSkipsAdded => "suite_skips_added",
            Self::EvidenceArtifactMismatch => "evidence_artifact_mismatch",
            Self::ConflictUnresolved => "conflict_unresolved",
            Self::NegativeEvidence => "negative_evidence",
            Self::WaiverAccepted => "waiver_accepted",
            Self::EvaluatorUnlocked => "evaluator_unlocked",
            Self::VerdictMismatch => "verdict_mismatch",
            Self::Malformed => "malformed",
            Self::NotChecked => "not_checked",
            Self::CollectionInterrupted => "collection_interrupted",
            Self::ArtifactDrifted => "artifact_drifted",
            Self::SuiteDrifted => "suite_drifted",
            Self::SignatureTrustUnknown => "signature_trust_unknown",
            Self::VerifierUnavailable => "verifier_unavailable",
        }
    }

    /// The default severity of a code.
    #[must_use]
    pub const fn severity(self) -> Severity {
        match self {
            Self::NegativeEvidence
            | Self::ConflictUnresolved
            | Self::CollectionInterrupted
            | Self::ArtifactDrifted
            | Self::SuiteDrifted
            | Self::VerifierUnavailable => Severity::Blocking,
            Self::TestFilesEdited
            | Self::SuiteHashChanged
            | Self::SuiteSkipsAdded
            | Self::EvidenceArtifactMismatch
            | Self::EvaluatorUnlocked
            | Self::StaleEvidence
            | Self::VerdictMismatch
            | Self::Malformed => Severity::Blocking,
            Self::Ok | Self::SignatureTrustUnknown => Severity::Info,
            _ => Severity::Capping,
        }
    }

    /// The user-facing action class a code aggregates into (research §4.4: at most three).
    #[must_use]
    pub const fn action_class(self) -> ActionClass {
        match self {
            Self::Ok | Self::SignatureTrustUnknown => ActionClass::None,
            Self::ToolUnavailable | Self::VerifierUnavailable => ActionClass::InstallOrRepair,
            Self::NotRun
            | Self::CoverageIncomplete
            | Self::InsufficientRuns
            | Self::StaleEvidence
            | Self::Errored
            | Self::ProseOnly
            | Self::NoEvidence
            | Self::NotChecked
            | Self::CollectionInterrupted => ActionClass::Rerun,
            Self::IndependenceFloor
            | Self::SelfAttestedOnly
            | Self::BaselineAbsent
            | Self::WaiverAccepted => ActionClass::IndependentCheck,
            Self::TestFilesEdited
            | Self::SuiteHashChanged
            | Self::SuiteSkipsAdded
            | Self::EvidenceArtifactMismatch
            | Self::EvaluatorUnlocked
            | Self::ArtifactDrifted
            | Self::SuiteDrifted => ActionClass::RepairEvidence,
            Self::NegativeEvidence | Self::ConflictUnresolved => ActionClass::HumanDecision,
            Self::VerdictMismatch | Self::Malformed => ActionClass::Inspect,
        }
    }
}

/// The action class the UI aggregates a reason into (full list behind a count, research §4.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionClass {
    /// Nothing to do.
    None,
    /// Run the checks again (with an independent oracle).
    Rerun,
    /// Install a tool or repair the evidence path.
    InstallOrRepair,
    /// Run an independent verifier (T1/T2) over every required check.
    IndependentCheck,
    /// Restore the pinned suite / artefact the evidence was bound to.
    RepairEvidence,
    /// A human must decide (a contradiction or a negative result).
    HumanDecision,
    /// The stored record itself is inconsistent; inspect it.
    Inspect,
}

impl std::fmt::Display for ReasonCode {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::ReasonCode;

    #[test]
    fn codes_are_snake_case_and_unique() {
        let all = [
            ReasonCode::Ok,
            ReasonCode::NoEvidence,
            ReasonCode::ProseOnly,
            ReasonCode::BaselineAbsent,
            ReasonCode::ToolUnavailable,
            ReasonCode::CoverageIncomplete,
            ReasonCode::NotRun,
            ReasonCode::Errored,
            ReasonCode::IndependenceFloor,
            ReasonCode::SelfAttestedOnly,
            ReasonCode::InsufficientRuns,
            ReasonCode::StaleEvidence,
            ReasonCode::TestFilesEdited,
            ReasonCode::SuiteHashChanged,
            ReasonCode::SuiteSkipsAdded,
            ReasonCode::EvidenceArtifactMismatch,
            ReasonCode::ConflictUnresolved,
            ReasonCode::NegativeEvidence,
            ReasonCode::WaiverAccepted,
            ReasonCode::EvaluatorUnlocked,
            ReasonCode::VerdictMismatch,
            ReasonCode::Malformed,
            ReasonCode::NotChecked,
            ReasonCode::CollectionInterrupted,
            ReasonCode::ArtifactDrifted,
            ReasonCode::SuiteDrifted,
            ReasonCode::SignatureTrustUnknown,
            ReasonCode::VerifierUnavailable,
        ];
        let mut seen = std::collections::BTreeSet::new();
        for code in all {
            assert!(
                code.as_str()
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'),
                "{} is not snake_case",
                code.as_str()
            );
            assert!(seen.insert(code.as_str()), "duplicate {}", code.as_str());
        }
    }
}
