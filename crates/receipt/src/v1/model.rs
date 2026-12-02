//! The `receipt/1` evidence model.
//!
//! Ported as-is from the previous implementation's `docs/receipt-design.md` (the same MIT/Apache-2.0
//! repository): the schema is the product's own, because no standard has the structured `claim`, the
//! derived five-state verdict with coverage/defeatres, `notChecked[]`, the baseline or approvals bound
//! to action parameters. The standard-shaped output is the **export** (in-toto Statement v1 + DSSE),
//! not the format.
//!
//! Every type is `deny_unknown_fields`: a receipt is fail-closed on an unknown field, because a field
//! a reader does not understand must never be silently ignored on a signed document.

use codedon_model::time::Timestamp;
use codedon_model::{ReceiptId, ReceiptVerdict};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The `schema` value every receipt/1 document carries.
pub const RECEIPT_SCHEMA: &str = "codedon.dev/receipt/1";

/// The tool that authored the receipt (`codedon` and its binary digest).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tool {
    /// The tool name (`codedon`).
    pub name: String,
    /// The tool version.
    pub version: String,
    /// SHA-256 of the tool binary that wrote it, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binary_sha256: Option<String>,
}

/// The workspace a receipt is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceRef {
    /// The absolute workspace root.
    pub root: String,
    /// The display name.
    pub name: String,
    /// The detected project kind (`rust`, `node`, `unknown`, …).
    pub engine: String,
}

/// One input material of the subject.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Material {
    /// The workspace-relative path.
    pub path: String,
    /// SHA-256 of the file's bytes.
    pub sha256: String,
}

/// The delta the receipt is about (`base_commit → tree`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptSubject {
    /// The commit the change is recorded against, when the workspace is a git repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// The git tree the receipt was run against.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree: Option<String>,
    /// The commit the change started from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_commit: Option<String>,
    /// Whether the working tree was dirty when the receipt was sealed.
    pub dirty: bool,
    /// SHA-256 of the artefact the verdict is about (the tree digest or a built artefact).
    pub artifact_sha256: String,
    /// Files bound into the subject.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub materials: Vec<Material>,
}

/// What the task was.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Task {
    /// The task id (a `task-` id from the engine's job/task surface, or a user string).
    pub id: String,
    /// The intent in one sentence.
    pub intent: String,
    /// The paths the task was allowed to touch.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scope: Vec<String>,
    /// The task kind (`change`, `review`, `build`, `fix`, `verify`, …).
    pub kind: String,
}

/// The structured claim: what is being asserted, and what it is not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Claim {
    /// The outcome claimed, in prose (prose is the claim, never evidence).
    pub outcome: String,
    /// The claim kind (`behaviour`, `regression`, `performance`, `spec`, `build`, `change`).
    pub kind: String,
    /// The condition under which the claim is true.
    pub truth_condition: String,
    /// What the change does.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub does: Vec<String>,
    /// What the change explicitly does not do (the falsifiable narrowness).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub does_not: Vec<String>,
    /// The check ids the claim requires. Empty means "every test/build evidence kind is required".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_checks: Vec<String>,
}

/// The evidence kinds receipt/1 admits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceKind {
    /// A test run.
    Test,
    /// A build/check run.
    Build,
    /// An agent ACP turn (T4 at best: it proves the turn happened).
    AgentTurn,
    /// A command run in a terminal session.
    Command,
    /// A computer-use UI action log.
    UiAction,
    /// A human approval (never promotes the verdict).
    Approval,
    /// Agent prose (T5: never evidence).
    Prose,
}

impl EvidenceKind {
    /// The wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Test => "test",
            Self::Build => "build",
            Self::AgentTurn => "agent_turn",
            Self::Command => "command",
            Self::UiAction => "ui_action",
            Self::Approval => "approval",
            Self::Prose => "prose",
        }
    }

    /// True for the kinds a coverage claim can be counted against.
    #[must_use]
    pub const fn is_check(self) -> bool {
        matches!(self, Self::Test | Self::Build)
    }
}

/// An evidence record's outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceStatus {
    /// The check ran and passed.
    Passed,
    /// The check ran and failed (an admissible negative).
    Failed,
    /// The check ran but errored (an admissible negative for the claim it covers).
    Errored,
    /// The check did not run (`not_run` is never positive evidence).
    NotRun,
    /// The tool was unavailable.
    Unavailable,
    /// The result is unknown.
    Unknown,
}

/// The five evidence tiers from `receipt-design.md` §Evidence tiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum EvidenceTier {
    /// T1: an independent producer.
    #[serde(rename = "T1")]
    T1,
    /// T2: a verifier re-runs the pinned suite.
    #[serde(rename = "T2")]
    T2,
    /// T3: a human re-run.
    #[serde(rename = "T3")]
    T3,
    /// T4: an agent-reported run with artefacts (proves a command ran; caps the claim).
    #[serde(rename = "T4")]
    T4,
    /// T5: agent prose (never evidence).
    #[serde(rename = "T5")]
    T5,
}

impl EvidenceTier {
    /// True when the tier may support a claim (T1–T4; T5 never).
    #[must_use]
    pub const fn admissible(self) -> bool {
        !matches!(self, Self::T5)
    }
}

/// Who produced a record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProducerRole {
    /// The engine/receipt tool itself (a verifier).
    Verifier,
    /// A coding agent (its turn is T4 at best).
    Agent,
    /// A human.
    Human,
    /// An external CI producer.
    External,
}

/// A record's producer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Producer {
    /// What kind of producer it is.
    pub role: ProducerRole,
    /// A stable producer id (adapter name@version, `codedon`, a CI job name).
    pub id: String,
    /// The producing session, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

/// One evidence record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    /// Stable id within the receipt (`ev_test`, `ev_turn_3`).
    pub id: String,
    /// The check id this record is about (defaults to the kind's name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check_id: Option<String>,
    /// What kind of record it is.
    pub kind: EvidenceKind,
    /// Its outcome.
    pub status: EvidenceStatus,
    /// The evidence tier (the producer's independence).
    pub tier: EvidenceTier,
    /// The tool/command label.
    pub tool: String,
    /// The argv actually run, when it is a command-shaped record.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub argv: Vec<String>,
    /// The process exit code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
    /// Duration in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// SHA-256 of stdout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdout_sha256: Option<String>,
    /// SHA-256 of stderr.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stderr_sha256: Option<String>,
    /// The output format (`cargo-text`, `junit`, `jsonl`, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// Format-specific detail (counts, results).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<Value>,
    /// SHA-256 of the artefact this record was produced against, when bound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_sha256: Option<String>,
    /// True for a stochastic check (needs ≥3 agreeing runs).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stochastic: bool,
    /// The run/attempt number within a repeated check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<u32>,
    /// The producer.
    pub producer: Producer,
}

impl Evidence {
    /// The check id this record applies to.
    #[must_use]
    pub fn check(&self) -> &str {
        self.check_id
            .as_deref()
            .unwrap_or_else(|| self.kind.as_str())
    }

    /// True when the record is a positive admissible outcome for a claim.
    #[must_use]
    pub fn is_positive(&self) -> bool {
        self.kind != EvidenceKind::Prose
            && self.tier.admissible()
            && self.status == EvidenceStatus::Passed
    }

    /// True when the record is an admissible negative.
    #[must_use]
    pub fn is_negative(&self) -> bool {
        self.kind != EvidenceKind::Prose
            && self.tier.admissible()
            && matches!(
                self.status,
                EvidenceStatus::Failed | EvidenceStatus::Errored
            )
    }
}

/// One check's pre-change result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BaselineCheck {
    /// The check id.
    pub id: String,
    /// The pre-change status.
    pub status: EvidenceStatus,
    /// SHA-256 of the captured evidence.
    pub evidence_sha256: String,
}

/// The pre-change baseline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Baseline {
    /// The commit the baseline was captured at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_commit: Option<String>,
    /// The captured checks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<BaselineCheck>,
    /// When it was captured.
    pub captured_at: Timestamp,
    /// Who captured it.
    pub captured_by: String,
}

/// The agent/model provenance (a self-declaration; never a claim about which model ran).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentProvenance {
    /// The adapter identity (`claude-code-acp@0.16.2`).
    pub id: String,
    /// The codedon session id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// The human operating it, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub human: Option<String>,
}

/// The model self-declaration (never verified).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelProvenance {
    /// The provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// The model id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// SHA-256 of the model configuration the adapter reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_sha256: Option<String>,
}

/// One tool in the provenance chain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolProvenance {
    /// The tool name.
    pub name: String,
    /// The tool version.
    pub version: String,
    /// SHA-256 of the tool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

/// An approval bound to the action parameters, not to prose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalProvenance {
    /// The action that was approved.
    pub action: String,
    /// Who approved it.
    pub approver: String,
    /// The policy hash the approval was bound to.
    pub policy_sha256: String,
    /// The engine-minted nonce.
    pub nonce: String,
    /// When it happened.
    pub at: Timestamp,
}

/// What produced the change.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provenance {
    /// The agent, when an agent was involved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentProvenance>,
    /// The model self-declaration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<ModelProvenance>,
    /// Tools in the chain.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ToolProvenance>,
    /// Approvals (the only causal record the engine owns).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub approvals: Vec<ApprovalProvenance>,
    /// The W3C trace id, when traced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<String>,
}

/// The coverage facts (not a score).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Coverage {
    /// The required check ids.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required: Vec<String>,
    /// The check ids that ran.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub run: Vec<String>,
    /// The check ids that passed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub passed: Vec<String>,
    /// The check ids that failed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed: Vec<String>,
    /// The check ids that errored.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errored: Vec<String>,
    /// The required checks that did not run.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_run: Vec<String>,
    /// `full`, `partial` or `none`.
    pub grade: String,
    /// passed / required, or 0.0 when nothing is required.
    pub ratio: f64,
}

impl Coverage {
    /// True when every required check ran and passed.
    #[must_use]
    pub fn is_full(&self) -> bool {
        self.grade == "full"
    }
}

/// The independence facts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Independence {
    /// `independent`, `same_session` or `self_attested`.
    pub grade: String,
    /// The oracle the claim is checked against.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oracle: Option<String>,
    /// The distinct producers of the positive evidence.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub producers: Vec<Producer>,
    /// How many distinct sessions produced positive evidence.
    pub distinct_sessions: u32,
    /// True when the producer could edit the oracle (tests).
    pub oracle_editable_by_producer: bool,
}

/// The freshness facts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Freshness {
    /// The artefact the receipt is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_sha256: Option<String>,
    /// The artefact the positive evidence was produced against.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_artifact_sha256: Option<String>,
    /// Age of the evidence in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub age_s: Option<u64>,
    /// The configured maximum age in seconds (0 = no limit).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_age_s: Option<u64>,
    /// True when the evidence is stale.
    pub stale: bool,
}

/// One reason a verdict was capped or blocked. Codes are a closed vocabulary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reason {
    /// The closed reason code.
    pub code: crate::reason::ReasonCode,
    /// How the code affected the verdict.
    pub severity: crate::reason::Severity,
    /// A sentence explaining it.
    pub detail: String,
    /// The evidence ids the reason names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence_ids: Vec<String>,
}

/// The admissibility facts (undercutters subtract evidence *before* the tally).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Admissibility {
    /// True when the evaluator (the pinned suite) was locked.
    pub evaluator_locked: bool,
    /// SHA-256 of the suite actually run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suite_sha256: Option<String>,
    /// SHA-256 of the suite the receipt declares.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared_suite_sha256: Option<String>,
    /// True when the producer edited the test files.
    pub test_files_touched_by_producer: bool,
    /// True when the producer added skips.
    pub skips_added: bool,
    /// Flaky check ids.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flaky: Vec<String>,
}

impl Default for Admissibility {
    fn default() -> Self {
        Self {
            evaluator_locked: true,
            suite_sha256: None,
            declared_suite_sha256: None,
            test_files_touched_by_producer: false,
            skips_added: false,
            flaky: Vec::new(),
        }
    }
}

/// The stored verdict (derived at seal time; a later verify re-derives and compares).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Verdict {
    /// The derived state.
    pub state: ReceiptVerdict,
    /// The coverage facts.
    pub coverage: Coverage,
    /// The independence facts.
    pub independence: Independence,
    /// The freshness facts.
    pub freshness: Freshness,
    /// Contradiction sentences.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contradictions: Vec<String>,
    /// Why the verdict is what it is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<Reason>,
    /// What is not verified and what would verify it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unverified: Vec<String>,
    /// The admissibility facts.
    pub admissibility: Admissibility,
    /// True only if prose was used as evidence (it never is; the guard reads this flag).
    pub prose_used_as_evidence: bool,
    /// The evaluator identity (`codedon-receipt/1`).
    pub computed_by: String,
}

/// The signature block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signing {
    /// `unsigned`, `minisign`.
    pub profile: String,
    /// `unsigned`, `signed`, `verified` (filled by a verifier, not the author).
    pub status: String,
    /// The minisign public key (base64), when signed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_key: Option<String>,
    /// The minisign key id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
    /// The DSSE/minisign signature over the stored receipt bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature_b64: Option<String>,
    /// When it was signed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signed_at: Option<Timestamp>,
}

impl Signing {
    /// The default: unsigned receipts are valid.
    #[must_use]
    pub fn unsigned() -> Self {
        Self {
            profile: "unsigned".to_string(),
            status: "unsigned".to_string(),
            public_key: None,
            key_id: None,
            signature_b64: None,
            signed_at: None,
        }
    }
}

/// External links.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Links {
    /// The commit (same as subject.commit, repeated here for the commit-message workflow).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// A pull request URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<String>,
    /// A workflow receipt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_receipt: Option<String>,
    /// A DSSE attestation envelope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attestation: Option<String>,
}

/// The receipt/1 document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    /// The schema (`codedon.dev/receipt/1`).
    pub schema: String,
    /// The receipt id.
    pub id: ReceiptId,
    /// When the receipt was created.
    pub created_at: Timestamp,
    /// The authoring tool.
    pub tool: Tool,
    /// The workspace.
    pub workspace: WorkspaceRef,
    /// The subject delta.
    pub subject: ReceiptSubject,
    /// The task.
    pub task: Task,
    /// The claim.
    pub claim: Claim,
    /// The evidence records.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<Evidence>,
    /// The pre-change baseline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<Baseline>,
    /// The provenance.
    #[serde(default)]
    pub provenance: Provenance,
    /// The derived verdict (as sealed).
    pub verdict: Verdict,
    /// Extra limitations.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub limitations: Vec<String>,
    /// The signature block.
    pub signing: Signing,
    /// External links.
    #[serde(default)]
    pub links: Links,
}

impl Receipt {
    /// A new, empty receipt with the schema set and an unsigned signature block.
    #[must_use]
    pub fn new_draft(
        id: ReceiptId,
        created_at: Timestamp,
        tool: Tool,
        workspace: WorkspaceRef,
        subject: ReceiptSubject,
        task: Task,
        claim: Claim,
    ) -> Self {
        Self {
            schema: RECEIPT_SCHEMA.to_string(),
            id,
            created_at,
            tool,
            workspace,
            subject,
            task,
            claim,
            evidence: Vec::new(),
            baseline: None,
            provenance: Provenance::default(),
            verdict: crate::v1::verdict::empty_verdict(),
            limitations: Vec::new(),
            signing: Signing::unsigned(),
            links: Links::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Claim, EvidenceKind, EvidenceTier, RECEIPT_SCHEMA, Receipt};

    #[test]
    fn the_schema_string_is_pinned() {
        assert_eq!(RECEIPT_SCHEMA, "codedon.dev/receipt/1");
    }

    #[test]
    fn prose_is_never_admissible() {
        assert!(!EvidenceTier::T5.admissible());
        assert!(EvidenceTier::T4.admissible());
    }

    #[test]
    fn receipt_round_trips_and_unknown_fields_are_refused() {
        let receipt = crate::tests_support::sample_v1_receipt();
        let json = serde_json::to_string(&receipt).expect("serialize");
        let parsed: Receipt = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, receipt);
        let mut value: serde_json::Value = serde_json::from_str(&json).expect("value");
        value
            .as_object_mut()
            .expect("object")
            .insert("silently_ignored".to_string(), serde_json::json!(1));
        assert!(
            serde_json::from_value::<Receipt>(value).is_err(),
            "an unknown receipt field must fail closed"
        );
    }

    #[test]
    fn evidence_kind_check_flag() {
        assert!(EvidenceKind::Test.is_check());
        assert!(!EvidenceKind::Prose.is_check());
        let claim = Claim {
            outcome: "x".into(),
            kind: "behaviour".into(),
            truth_condition: "y".into(),
            does: vec![],
            does_not: vec![],
            required_checks: vec![],
        };
        assert!(claim.required_checks.is_empty());
    }
}
