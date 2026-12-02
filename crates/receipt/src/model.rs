//! The `receipt/2` evidence model.
//!
//! `receipt/2` is the B2 schema: it restores the facts the old product's detail surface rendered
//! and that receipt/1 collapsed or dropped — the **actionable** "not checked, why, what would
//! verify it, how long, who" rows, per-evidence `captured_at` and `required`, the baseline suite
//! pin, the workspace id, a recorded seal, the collection state and a separate `recheck` block
//! (research `docs/research/phase-b2-receipts.md` §4.2).
//!
//! # What is deliberately *not* read from the stored verdict
//!
//! The collector declares admissibility **inputs** in the top-level [`AdmissibilityFacts`] block;
//! the derivation computes the [`Admissibility`] output. The stored [`Verdict`] is a seal-time
//! snapshot, never an input: `derive` must be a pure function of the receipt's evidence, subject,
//! claim and limits (research §3.3 D2). Freshness is computed from `created_at` +
//! `evidence[].captured_at` + `limits.max_age_s`, not copied from `verdict.freshness`.
//!
//! # Versioning
//!
//! Every type is `deny_unknown_fields`: an unknown field on a signed document must fail closed.
//! A v1 document is read by [`crate::v1`] and upcast for display by [`crate::document`]; it is
//! never rewritten as v2, and export selects the predicate URI from the document's schema.

use codedon_model::ReceiptId;
use codedon_model::time::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::reason::{ReasonCode, Severity};

/// The `schema` value every receipt/2 document carries.
pub const RECEIPT_SCHEMA: &str = "codedon.dev/receipt/2";
/// The `schema_version` value receipt/2 writes.
pub const SCHEMA_VERSION: &str = "2.0.0";
/// The largest bounded material list a receipt carries (research §7.2).
pub const MAX_MATERIALS: usize = 500;
/// The largest bounded suite-file list the baseline pins (research §4.2).
pub const MAX_SUITE_FILES: usize = 500;

/// The tool that authored the receipt.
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
    /// The workspace id: the list→workspace link that survives a renamed folder.
    pub id: String,
    /// The absolute workspace root at capture time.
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
    /// Whether the working tree differed from the recorded manifest when the receipt was sealed.
    pub dirty: bool,
    /// SHA-256 of the artefact the verdict is about (the tree manifest digest).
    pub artifact_sha256: String,
    /// Files bound into the subject (a bounded list; the manifest digest is the full binding).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub materials: Vec<Material>,
}

impl ReceiptSubject {
    /// The commit the receipt is bound to, when it is a clean commit receipt.
    #[must_use]
    pub fn commit_if_clean(&self) -> Option<&str> {
        if self.dirty {
            None
        } else {
            self.commit.as_deref()
        }
    }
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
}

/// The closed claim-kind vocabulary (receipt/2). Task kind and claim kind were conflated in v1.
///
/// Deserialization tolerates an unknown value as [`ClaimKind::Custom`] so a receipt/1 upcast or an
/// imported document stays readable and **visible**; [`validate`] refuses `Custom` on write, so the
/// engine can never issue one.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ClaimKind {
    /// The artefact exists.
    Exists,
    /// The project builds.
    Build,
    /// The licence permits the use.
    Licence,
    /// The suite passes.
    Test,
    /// The behaviour claim.
    Behaviour,
    /// No regression against the baseline.
    Regression,
    /// The performance envelope holds.
    Performance,
    /// A security property holds.
    Security,
    /// The provenance chain holds.
    Provenance,
    /// The implementation matches the specification.
    Spec,
    /// A human reviewed it.
    Review,
    /// A value this build does not know (read-only; never written).
    Custom(String),
}

impl ClaimKind {
    /// Every known kind, in floor order (the UI's closed list).
    pub const ALL: [Self; 11] = [
        Self::Exists,
        Self::Build,
        Self::Licence,
        Self::Test,
        Self::Behaviour,
        Self::Regression,
        Self::Performance,
        Self::Security,
        Self::Provenance,
        Self::Spec,
        Self::Review,
    ];

    /// Parse a claim kind; an unknown value becomes [`ClaimKind::Custom`].
    #[must_use]
    pub fn parse(text: &str) -> Self {
        match text {
            "exists" => Self::Exists,
            "build" => Self::Build,
            "licence" => Self::Licence,
            "test" => Self::Test,
            "behaviour" => Self::Behaviour,
            "regression" => Self::Regression,
            "performance" => Self::Performance,
            "security" => Self::Security,
            "provenance" => Self::Provenance,
            "spec" => Self::Spec,
            "review" => Self::Review,
            other => Self::Custom(other.to_string()),
        }
    }

    /// The wire string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Exists => "exists",
            Self::Build => "build",
            Self::Licence => "licence",
            Self::Test => "test",
            Self::Behaviour => "behaviour",
            Self::Regression => "regression",
            Self::Performance => "performance",
            Self::Security => "security",
            Self::Provenance => "provenance",
            Self::Spec => "spec",
            Self::Review => "review",
            Self::Custom(value) => value,
        }
    }

    /// True when this build knows the kind (a `Custom` kind is read-only and caps the verdict).
    #[must_use]
    pub const fn is_known(&self) -> bool {
        !matches!(self, Self::Custom(_))
    }

    /// The independence floor for this claim kind (research §7.3), if any.
    #[must_use]
    pub fn floor(&self) -> Option<EvidenceTier> {
        match self {
            Self::Security | Self::Provenance => Some(EvidenceTier::T1),
            Self::Exists | Self::Licence => Some(EvidenceTier::T3),
            Self::Review => Some(EvidenceTier::T3),
            Self::Test
            | Self::Behaviour
            | Self::Regression
            | Self::Performance
            | Self::Spec
            | Self::Build => Some(EvidenceTier::T2),
            Self::Custom(_) => None,
        }
    }
}

impl Serialize for ClaimKind {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ClaimKind {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Ok(Self::parse(&text))
    }
}

/// The structured claim: what is being asserted, and what it is not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Claim {
    /// The outcome claimed, in prose (prose is the claim, never evidence).
    pub outcome: String,
    /// The closed claim kind.
    pub kind: ClaimKind,
    /// The condition under which the claim is true.
    pub truth_condition: String,
    /// What the change does.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub does: Vec<String>,
    /// What the change explicitly does not do (the falsifiable narrowness).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub does_not: Vec<String>,
    /// The check ids the claim requires. Empty means "every collected check evidence kind".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_checks: Vec<String>,
}

/// The evidence kinds receipt/2 admits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceKind {
    /// A test run.
    Test,
    /// A build/check run.
    Build,
    /// A command run (engine argv or a terminal session).
    Command,
    /// An agent ACP turn (T4 at best: it proves the turn happened).
    AgentTurn,
    /// An imported computer-use UI action log.
    UiAction,
    /// A human approval (never promotes a claim; it may be the evidence of a `review` claim).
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
            Self::Command => "command",
            Self::AgentTurn => "agent_turn",
            Self::UiAction => "ui_action",
            Self::Approval => "approval",
            Self::Prose => "prose",
        }
    }

    /// True for the kinds a coverage claim can be counted against.
    #[must_use]
    pub const fn is_check(self) -> bool {
        matches!(self, Self::Test | Self::Build | Self::Command)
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

impl EvidenceStatus {
    /// The wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Errored => "errored",
            Self::NotRun => "not_run",
            Self::Unavailable => "unavailable",
            Self::Unknown => "unknown",
        }
    }
}

/// The five evidence tiers (T1 strongest, T5 never admitted).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum EvidenceTier {
    /// T1: an independent external producer (CI/import).
    #[serde(rename = "T1")]
    T1,
    /// T2: a verifier re-runs the pinned suite.
    #[serde(rename = "T2")]
    T2,
    /// T3: a human re-run (or an imported computer-use observation).
    #[serde(rename = "T3")]
    T3,
    /// T4: an agent-reported run (proves a command ran; caps the claim).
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

    /// The ordinal rank (T1 = 1 … T5 = 5); a lower rank is a stronger oracle.
    #[must_use]
    pub const fn rank(self) -> u8 {
        match self {
            Self::T1 => 1,
            Self::T2 => 2,
            Self::T3 => 3,
            Self::T4 => 4,
            Self::T5 => 5,
        }
    }

    /// True when this tier meets or exceeds `floor` (T1 meets every floor).
    #[must_use]
    pub const fn meets(self, floor: Self) -> bool {
        self.rank() <= floor.rank()
    }

    /// The wire string (`T1`…`T5`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::T1 => "T1",
            Self::T2 => "T2",
            Self::T3 => "T3",
            Self::T4 => "T4",
            Self::T5 => "T5",
        }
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
    /// True for a stochastic check (needs `limits.min_agreeing_runs` agreeing runs).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stochastic: bool,
    /// The run/attempt number within a repeated check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<u32>,
    /// When the evidence was captured (required in receipt/2: staleness is computable).
    pub captured_at: Timestamp,
    /// True for a check the claim requires (default true).
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub required: bool,
    /// True when the captured output was truncated by the collector's cap.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub output_truncated: bool,
    /// The producer.
    pub producer: Producer,
}

const fn default_true() -> bool {
    true
}

const fn is_true(value: &bool) -> bool {
    *value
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

/// The pre-change baseline, including the receipt/2 suite pin.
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
    /// SHA-256 of the pinned suite (the oracle's identity).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suite_sha256: Option<String>,
    /// The skip/ignore markers the suite pin counted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suite_skip_markers: Vec<String>,
    /// The suite files, bounded (the full set is the suite digest).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suite_files: Vec<String>,
    /// SHA-256 of the artefact the baseline was captured against.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_sha256: Option<String>,
}

/// A planned check: what the engine would run, and what it would prove (the actionable row's data).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckSpec {
    /// The check id (`test`, `build`, `clippy`, …).
    pub id: String,
    /// The argv the engine runs (no shell).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub argv: Vec<String>,
    /// The root-relative working directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// The timeout in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_s: Option<u64>,
    /// The output format the collector parses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// True when the claim requires this check.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub required: bool,
    /// Why the check exists (the "why" of the Not-verified row).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// What would verify it (the "what would verify it" of the Not-verified row).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub what_would_verify: Option<String>,
    /// How long a run is expected to take, in seconds (the estimate of the row).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimate_s: Option<u64>,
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
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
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
    /// Who approved it (the local OS user; explicitly not an authenticated identity).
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

/// A required check that did not run, with the action that would verify it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotRun {
    /// The check id.
    pub check_id: String,
    /// Why it did not run.
    pub why: String,
    /// What would verify it.
    pub what_would_verify: String,
    /// How long the run is expected to take, in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimate_s: Option<u64>,
}

/// Who owns the next action on an unverified row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Owner {
    /// Re-run the check with a verifier (engine or CLI).
    Rerun,
    /// Install the tool the check needs.
    Tool,
    /// A human must decide (accept the risk, or run an independent check).
    Human,
    /// The collector must repair the evidence path.
    Collector,
}

/// One actionable "what is not verified and what would verify it" row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Unverified {
    /// The check id the row is about (`claim` for a whole-claim row).
    pub check_id: String,
    /// Why it is not verified.
    pub why: String,
    /// What would verify it.
    pub what_would_verify: String,
    /// How long the action is expected to take, in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimate_s: Option<u64>,
    /// Who owns the action.
    pub owner: Owner,
}

/// The coverage facts (not a score).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Coverage {
    /// The required check ids.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required: Vec<String>,
    /// The check ids that ran (passed, failed, errored or were unavailable).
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
    /// The required checks that did not run, with their actionable rows.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_run: Vec<NotRun>,
    /// `full`, `partial` or `none`.
    pub grade: String,
    /// passed / required, or 0.0 when nothing is required (shown as `passed/required`, never a %).
    pub ratio: f64,
}

impl Coverage {
    /// True when every required check ran and passed.
    #[must_use]
    pub fn is_full(&self) -> bool {
        self.grade == "full"
    }

    /// The counted coverage line (`3/5 required checks passed`).
    #[must_use]
    pub fn counted(&self) -> String {
        format!(
            "{}/{} required checks passed",
            self.passed.len(),
            self.required.len()
        )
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
    /// The strongest admissible positive tier in the tally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub best_tier: Option<EvidenceTier>,
}

/// The freshness facts (derived from `created_at` + `captured_at` + `limits.max_age_s`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Freshness {
    /// The artefact the receipt is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_sha256: Option<String>,
    /// The artefact the positive evidence was produced against.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_artifact_sha256: Option<String>,
    /// Age of the oldest counted evidence in seconds.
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
    pub code: ReasonCode,
    /// How the code affected the verdict.
    pub severity: Severity,
    /// A sentence explaining it.
    pub detail: String,
    /// The evidence ids the reason names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence_ids: Vec<String>,
}

/// The collector-declared admissibility **inputs** (top-level; never read from the stored verdict).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdmissibilityFacts {
    /// True when the evaluator (the pinned suite) was locked.
    pub evaluator_locked: bool,
    /// SHA-256 of the suite actually run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suite_sha256: Option<String>,
    /// SHA-256 of the suite the receipt declares.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared_suite_sha256: Option<String>,
    /// The test files the producer touched (paths; non-empty undercuts the suite evidence).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub test_files_touched_by_producer: Vec<String>,
    /// True when the producer added skips to the suite.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub skips_added: bool,
    /// Flaky check ids, as declared by the collector.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flaky: Vec<String>,
}

impl Default for AdmissibilityFacts {
    fn default() -> Self {
        Self {
            evaluator_locked: true,
            suite_sha256: None,
            declared_suite_sha256: None,
            test_files_touched_by_producer: Vec::new(),
            skips_added: false,
            flaky: Vec::new(),
        }
    }
}

/// One evidence record removed from the tally by an undercutter (the derived admissibility output).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Inadmissible {
    /// The removed evidence id.
    pub evidence_id: String,
    /// Why it was removed.
    pub reason: ReasonCode,
    /// A sentence for the UI.
    pub detail: String,
}

/// The admissibility facts as **derived** (collector inputs plus the records they removed).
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
    /// The test files the producer touched.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub test_files_touched_by_producer: Vec<String>,
    /// True when the producer added skips.
    pub skips_added: bool,
    /// Flaky check ids.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flaky: Vec<String>,
    /// The evidence records this block removed from the tally.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inadmissible: Vec<Inadmissible>,
}

/// How a contradiction arose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContradictionKind {
    /// Admissible negative evidence.
    Negative,
    /// Two admissible runs of the same check disagree.
    Conflict,
}

/// One contradiction, with both sides' evidence ids (no winner is ever chosen).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contradiction {
    /// The check id.
    pub check_id: String,
    /// Negative or conflict.
    pub kind: ContradictionKind,
    /// The evidence ids on both sides.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence_ids: Vec<String>,
    /// A sentence for the UI.
    pub detail: String,
}

/// Counted evidence, not a score.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tally {
    /// Admissible positive records.
    pub positive: u32,
    /// Admissible negative records.
    pub negative: u32,
    /// Records that neither passed nor failed (not run, unavailable, unknown, approval).
    pub neither: u32,
    /// Records involved in an unresolved conflict.
    pub conflict: u32,
}

/// When the collection finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollectionState {
    /// The collector is still running (a crash leaves this state on disk).
    Open,
    /// The collection finished.
    Complete,
    /// The collection was interrupted (startup reconciliation found an open collect).
    Interrupted,
}

/// The collect lifecycle of a receipt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Collection {
    /// The state.
    pub state: CollectionState,
    /// How many times collection was attempted.
    pub attempts: u32,
    /// When collection started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<Timestamp>,
    /// When collection finished (absent while open or when interrupted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<Timestamp>,
}

impl Collection {
    /// A complete collection with one attempt.
    #[must_use]
    pub fn complete(at: Timestamp) -> Self {
        Self {
            state: CollectionState::Complete,
            attempts: 1,
            started_at: Some(at),
            finished_at: Some(at),
        }
    }

    /// An open collection (written before the engine runs a check).
    #[must_use]
    pub fn open(at: Timestamp, attempts: u32) -> Self {
        Self {
            state: CollectionState::Open,
            attempts,
            started_at: Some(at),
            finished_at: None,
        }
    }

    /// True when the receipt's collection may still be running or was interrupted.
    #[must_use]
    pub fn is_incomplete(&self) -> bool {
        !matches!(self.state, CollectionState::Complete)
    }
}

/// The recorded seal (a lifecycle event, not a file mtime).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Seal {
    /// When the receipt was sealed.
    pub sealed_at: Timestamp,
    /// Who sealed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sealed_by: Option<String>,
}

/// The state of the commit a receipt names, as observed by a re-check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommitState {
    /// The commit exists in the repository.
    Present,
    /// The commit is absent (garbage-collected or another repository).
    Missing,
    /// The commit exists but is not an ancestor of the current HEAD (a rewrite orphaned it).
    Orphaned,
    /// The workspace is not a git repository (or no commit was recorded).
    NotGit,
    /// The re-check could not determine it.
    Unknown,
}

/// The signature's state, as re-verified (never the author-claimed `signing.status`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignatureStatus {
    /// The receipt is unsigned (valid and honest).
    Unsigned,
    /// The signature verifies against the embedded public key.
    Valid,
    /// The signature does not verify (tampered bytes or wrong key).
    Invalid,
    /// A signature is present but cannot be checked (missing key / disabled build).
    Unverifiable,
}

/// The signature facts of a re-check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecheckSignature {
    /// The re-verified state.
    pub state: SignatureStatus,
    /// The signing key id, when there is a signature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
    /// Whether the local trust store trusts that key (`None` = not looked up).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trusted: Option<bool>,
    /// A sentence for the UI (e.g. why it is unverifiable).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Paths that differ from the recorded manifest.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Drift {
    /// Paths whose bytes changed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed: Vec<String>,
    /// Paths that appeared.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<String>,
    /// Paths that disappeared.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<String>,
}

impl Drift {
    /// True when nothing differs.
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.changed.is_empty() && self.added.is_empty() && self.removed.is_empty()
    }

    /// Every drifted path, sorted.
    #[must_use]
    pub fn paths(&self) -> Vec<String> {
        let mut paths: Vec<String> = self
            .changed
            .iter()
            .chain(self.added.iter())
            .chain(self.removed.iter())
            .cloned()
            .collect();
        paths.sort();
        paths
    }
}

/// The third verification fact: does the world still match what the receipt recorded?
///
/// This block is **never** an input to the derivation. It is produced by an explicit re-check
/// (workspace manifest, pinned suite, commit, signature trust) and displayed separately
/// (research §9.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recheck {
    /// When the re-check ran.
    pub checked_at: Timestamp,
    /// Whether the workspace root could be read at all.
    pub root_available: bool,
    /// The observed artefact manifest digest, when it could be computed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_sha256: Option<String>,
    /// Whether the observed artefact matches the recorded one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_match: Option<bool>,
    /// The observed suite digest, when it could be computed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suite_sha256: Option<String>,
    /// Whether the observed suite matches the recorded pin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suite_match: Option<bool>,
    /// The commit's state.
    pub commit_state: CommitState,
    /// The signature's state.
    pub signature: RecheckSignature,
    /// The drifted paths.
    #[serde(default)]
    pub drift: Drift,
}

impl Recheck {
    /// True when the re-check itself is usable (the root was read).
    #[must_use]
    pub fn is_usable(&self) -> bool {
        self.root_available
    }

    /// True when the world still matches the receipt.
    ///
    /// A receipt describes an artefact, a suite and (when it names one) a commit. "Current" means:
    /// the root was available, the artefact matched, the suite did not differ, the commit was not
    /// missing/orphaned, and the signature was not invalid. Signature *trust* is informational:
    /// an unknown key never changes a verdict (research §4.3 case 22).
    #[must_use]
    pub fn is_current(&self) -> bool {
        self.root_available
            && self.artifact_match == Some(true)
            && self.suite_match != Some(false)
            && !matches!(
                self.commit_state,
                CommitState::Missing | CommitState::Orphaned | CommitState::Unknown
            )
            && self.signature.state != SignatureStatus::Invalid
    }

    /// The closed reason codes this re-check reports (drift facts are not derivation inputs).
    #[must_use]
    pub fn reasons(&self) -> Vec<ReasonCode> {
        let mut codes = Vec::new();
        if !self.root_available {
            codes.push(ReasonCode::VerifierUnavailable);
        }
        if self.artifact_match == Some(false) {
            codes.push(ReasonCode::ArtifactDrifted);
        }
        if self.suite_match == Some(false) {
            codes.push(ReasonCode::SuiteDrifted);
        }
        if matches!(
            self.commit_state,
            CommitState::Missing | CommitState::Orphaned
        ) {
            codes.push(ReasonCode::ArtifactDrifted);
        }
        if self.signature.state == SignatureStatus::Valid && self.signature.trusted == Some(false) {
            codes.push(ReasonCode::SignatureTrustUnknown);
        }
        if self.signature.state == SignatureStatus::Unverifiable {
            codes.push(ReasonCode::SignatureTrustUnknown);
        }
        codes
    }
}

/// The signature block. `status` is **author-claimed** and ignored by verification: validity and
/// trust are computed live and reported in [`Recheck::signature`] / the verify response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signing {
    /// `unsigned` or `minisign`.
    pub profile: String,
    /// The author's claim (`unsigned` or `signed`); never trusted by a verifier.
    pub status: String,
    /// The minisign public key (base64), when signed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_key: Option<String>,
    /// The minisign key id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
    /// The minisign signature box (base64), over the unsigned receipt bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature_b64: Option<String>,
    /// When it was signed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signed_at: Option<Timestamp>,
    /// SHA-256 of the payload the signature covers (the receipt bytes with `signing` reset).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signed_payload_sha256: Option<String>,
    /// When a verifier last verified the signature (written only by a verify run).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_at: Option<Timestamp>,
    /// Who verified it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_by: Option<String>,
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
            signed_payload_sha256: None,
            verified_at: None,
            verified_by: None,
        }
    }

    /// True when a signature is present.
    #[must_use]
    pub fn is_signed(&self) -> bool {
        self.profile == "minisign" && self.signature_b64.is_some()
    }
}

/// A git-notes attachment record (one JSONL line on `refs/notes/receipts`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoteLink {
    /// The notes ref (`refs/notes/receipts`).
    #[serde(rename = "ref")]
    pub ref_name: String,
    /// The commit the note is attached to.
    pub commit_oid: String,
    /// SHA-256 of the JSONL line that carries this attachment.
    pub note_line_sha256: String,
    /// When it was attached.
    pub attached_at: Timestamp,
}

/// External links.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Links {
    /// The commit (same as subject.commit, repeated for the commit-message workflow).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// A pull request URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<String>,
    /// A workflow receipt (phase B3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_receipt: Option<String>,
    /// A DSSE attestation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attestation: Option<String>,
    /// The receipt this one re-runs (`links.previous_receipt`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_receipt: Option<ReceiptId>,
    /// The git-notes attachment, when one was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<NoteLink>,
}

/// The staleness/agreement policy, stored so a verifier can reproduce the rule set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    /// The maximum age of counted evidence in seconds (0 = no limit).
    pub max_age_s: u64,
    /// How many agreeing runs a stochastic check needs.
    pub min_agreeing_runs: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_age_s: 7 * 24 * 60 * 60,
            min_agreeing_runs: 3,
        }
    }
}

/// The stored verdict (derived at seal time; a later verify re-derives and compares the whole).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Verdict {
    /// The derived state.
    pub state: codedon_model::ReceiptVerdict,
    /// The coverage facts.
    pub coverage: Coverage,
    /// The independence facts.
    pub independence: Independence,
    /// The freshness facts.
    pub freshness: Freshness,
    /// Contradictions, with both sides.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contradictions: Vec<Contradiction>,
    /// The counted tally.
    pub tally: Tally,
    /// Why the verdict is what it is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<Reason>,
    /// What is not verified and what would verify it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unverified: Vec<Unverified>,
    /// The admissibility facts (derived).
    pub admissibility: Admissibility,
    /// True only if prose was used as evidence (it never is; the guard reads this flag).
    pub prose_used_as_evidence: bool,
    /// The evaluator identity (`codedon-receipt/2`).
    pub computed_by: String,
}

/// The receipt/2 document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    /// The schema (`codedon.dev/receipt/2`).
    pub schema: String,
    /// The schema version (`2.0.0`).
    pub schema_version: String,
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
    /// The planned checks (the actionable rows' data).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<CheckSpec>,
    /// The evidence records.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<Evidence>,
    /// The pre-change baseline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<Baseline>,
    /// The provenance.
    #[serde(default)]
    pub provenance: Provenance,
    /// The collector-declared admissibility inputs.
    #[serde(default)]
    pub admissibility: AdmissibilityFacts,
    /// The derived verdict (as sealed).
    pub verdict: Verdict,
    /// The collect lifecycle.
    pub collection: Collection,
    /// The recorded seal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sealed: Option<Seal>,
    /// The third verification fact, once a re-check ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recheck: Option<Recheck>,
    /// The staleness/agreement policy.
    #[serde(default)]
    pub limits: Limits,
    /// Extra limitations (each states what the receipt cannot prove).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub limitations: Vec<String>,
    /// The signature block.
    pub signing: Signing,
    /// External links.
    #[serde(default)]
    pub links: Links,
}

impl Receipt {
    /// A new, sealed receipt with an empty evidence set and an unsigned signature block.
    ///
    /// The caller fills `checks`/`evidence`/`baseline`/`provenance`, then seals with
    /// [`crate::verdict::derive`]. A draft that has not collected should use
    /// [`Collection::open`] and set `verdict` to [`crate::verdict::empty_verdict`].
    #[must_use]
    pub fn new(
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
            schema_version: SCHEMA_VERSION.to_string(),
            id,
            created_at,
            tool,
            workspace,
            subject,
            task,
            claim,
            checks: Vec::new(),
            evidence: Vec::new(),
            baseline: None,
            provenance: Provenance::default(),
            admissibility: AdmissibilityFacts::default(),
            verdict: crate::verdict::empty_verdict(),
            collection: Collection::complete(created_at),
            sealed: Some(Seal {
                sealed_at: created_at,
                sealed_by: Some("codedon".to_string()),
            }),
            recheck: None,
            limits: Limits::default(),
            limitations: Vec::new(),
            signing: Signing::unsigned(),
            links: Links::default(),
        }
    }

    /// The canonical stored bytes (struct field order; the signature covers these with `signing`
    /// reset — see [`crate::sign::signed_payload`]).
    #[must_use]
    pub fn canonical_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }

    /// The SHA-256 of the canonical stored bytes.
    #[must_use]
    pub fn sha256(&self) -> String {
        use sha2::Digest as _;
        hex::encode(sha2::Sha256::digest(self.canonical_bytes()))
    }

    /// The check ids this receipt requires: the claim's explicit list, else the required specs,
    /// else every collected check-kind id, else `claim` (so a green verdict cannot ignore checks).
    #[must_use]
    pub fn required_check_ids(&self) -> Vec<String> {
        if !self.claim.required_checks.is_empty() {
            return self.claim.required_checks.clone();
        }
        let mut ids: Vec<String> = self
            .checks
            .iter()
            .filter(|check| check.required)
            .map(|check| check.id.clone())
            .collect();
        if ids.is_empty() {
            let mut seen = std::collections::BTreeSet::new();
            for evidence in &self.evidence {
                if evidence.kind.is_check() {
                    seen.insert(evidence.check().to_string());
                }
            }
            ids = seen.into_iter().collect();
        }
        if ids.is_empty() {
            ids.push("claim".to_string());
        }
        ids
    }

    /// The planned check with that id.
    #[must_use]
    pub fn check_spec(&self, check_id: &str) -> Option<&CheckSpec> {
        self.checks.iter().find(|check| check.id == check_id)
    }

    /// Validate the document before it is written or exported.
    ///
    /// This is the "closed on write, tolerant on read" boundary: an imported or upcast document may
    /// carry a custom claim kind, but the engine may never issue one.
    pub fn validate(&self) -> Result<(), ModelError> {
        if self.schema != RECEIPT_SCHEMA {
            return Err(ModelError::Schema {
                schema: self.schema.clone(),
            });
        }
        if self.schema_version != SCHEMA_VERSION {
            return Err(ModelError::SchemaVersion {
                version: self.schema_version.clone(),
            });
        }
        if !self.claim.kind.is_known() {
            return Err(ModelError::ClaimKindUnknown {
                kind: self.claim.kind.as_str().to_string(),
            });
        }
        if !is_hex(&self.subject.artifact_sha256, 64) {
            return Err(ModelError::Digest {
                field: "subject.artifact_sha256".to_string(),
            });
        }
        for field in [
            &self.subject.commit,
            &self.subject.tree,
            &self.subject.base_commit,
        ]
        .into_iter()
        .flatten()
        {
            if !is_hex(field, 40) && !is_hex(field, 64) {
                return Err(ModelError::Oid {
                    value: field.clone(),
                });
            }
        }
        if self.subject.materials.len() > MAX_MATERIALS {
            return Err(ModelError::TooMany {
                field: "subject.materials".to_string(),
                limit: MAX_MATERIALS,
            });
        }
        if let Some(baseline) = &self.baseline
            && baseline.suite_files.len() > MAX_SUITE_FILES
        {
            return Err(ModelError::TooMany {
                field: "baseline.suite_files".to_string(),
                limit: MAX_SUITE_FILES,
            });
        }
        let mut evidence_ids = std::collections::BTreeSet::new();
        for evidence in &self.evidence {
            if !evidence_ids.insert(evidence.id.as_str()) {
                return Err(ModelError::Duplicate {
                    field: format!("evidence.id `{}`", evidence.id),
                });
            }
            if !evidence.tier.admissible() && evidence.status == EvidenceStatus::Passed {
                // Allowed to be recorded (it is prose-like), but never as a `passed` claim: the
                // derivation strips it. Refusing it on write is stricter and clearer.
                if evidence.kind == EvidenceKind::Prose && evidence.status != EvidenceStatus::NotRun
                {
                    return Err(ModelError::ProseAsEvidence {
                        evidence_id: evidence.id.clone(),
                    });
                }
            }
            if let Some(digest) = &evidence.artifact_sha256
                && !is_hex(digest, 64)
            {
                return Err(ModelError::Digest {
                    field: format!("evidence `{}` artifact_sha256", evidence.id),
                });
            }
        }
        let mut check_ids = std::collections::BTreeSet::new();
        for check in &self.checks {
            if !check_ids.insert(check.id.as_str()) {
                return Err(ModelError::Duplicate {
                    field: format!("check.id `{}`", check.id),
                });
            }
        }
        if !matches!(self.signing.profile.as_str(), "unsigned" | "minisign") {
            return Err(ModelError::Signing {
                detail: format!("unknown signing profile `{}`", self.signing.profile),
            });
        }
        if self.signing.profile == "minisign"
            && (self.signing.public_key.is_none() || self.signing.signature_b64.is_none())
        {
            return Err(ModelError::Signing {
                detail: "a minisign profile needs a public key and a signature".to_string(),
            });
        }
        Ok(())
    }
}

fn is_hex(value: &str, len: usize) -> bool {
    value.len() == len && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Why a receipt/2 document is not valid.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ModelError {
    /// The schema string is not `codedon.dev/receipt/2`.
    #[error("unsupported receipt schema `{schema}`")]
    Schema {
        /// The schema found.
        schema: String,
    },
    /// The schema version is not `2.0.0`.
    #[error("unsupported receipt schema_version `{version}`")]
    SchemaVersion {
        /// The version found.
        version: String,
    },
    /// The claim kind is not in the closed vocabulary (a read-only custom value).
    #[error("claim kind `{kind}` is not in the receipt/2 vocabulary")]
    ClaimKindUnknown {
        /// The unknown kind.
        kind: String,
    },
    /// A SHA-256 field is not 64 lowercase hex characters.
    #[error("`{field}` is not a SHA-256 digest")]
    Digest {
        /// The field name.
        field: String,
    },
    /// A git object id is not 40 or 64 hex characters.
    #[error("`{value}` is not a git object id")]
    Oid {
        /// The invalid value.
        value: String,
    },
    /// A bounded list exceeded its cap.
    #[error("`{field}` exceeds its limit of {limit}")]
    TooMany {
        /// The field name.
        field: String,
        /// The cap.
        limit: usize,
    },
    /// An id appears twice.
    #[error("duplicate {field}")]
    Duplicate {
        /// The field description.
        field: String,
    },
    /// Prose was offered as evidence with a passing status.
    #[error("evidence `{evidence_id}` is prose marked as a claim result; prose is never evidence")]
    ProseAsEvidence {
        /// The offending record.
        evidence_id: String,
    },
    /// The signing block is not self-consistent.
    #[error("the signing block is not self-consistent: {detail}")]
    Signing {
        /// What is wrong.
        detail: String,
    },
}

#[cfg(test)]
mod tests {
    use super::{
        ClaimKind, Collection, CollectionState, EvidenceTier, ModelError, RECEIPT_SCHEMA,
        SCHEMA_VERSION, is_hex,
    };

    #[test]
    fn the_schema_string_and_version_are_pinned() {
        assert_eq!(RECEIPT_SCHEMA, "codedon.dev/receipt/2");
        assert_eq!(SCHEMA_VERSION, "2.0.0");
    }

    #[test]
    fn the_claim_kind_vocabulary_is_the_eleven_known_kinds() {
        for kind in ClaimKind::ALL {
            assert!(kind.is_known());
            assert_eq!(ClaimKind::parse(kind.as_str()), kind);
        }
        assert_eq!(ClaimKind::ALL.len(), 11);
        assert!(!ClaimKind::parse("change").is_known());
        assert_eq!(ClaimKind::parse("change").as_str(), "change");
    }

    #[test]
    fn the_per_kind_floors_are_the_restored_table() {
        assert_eq!(ClaimKind::Security.floor(), Some(EvidenceTier::T1));
        assert_eq!(ClaimKind::Provenance.floor(), Some(EvidenceTier::T1));
        assert_eq!(ClaimKind::Exists.floor(), Some(EvidenceTier::T3));
        assert_eq!(ClaimKind::Licence.floor(), Some(EvidenceTier::T3));
        assert_eq!(ClaimKind::Behaviour.floor(), Some(EvidenceTier::T2));
        assert_eq!(ClaimKind::Build.floor(), Some(EvidenceTier::T2));
        assert_eq!(ClaimKind::Review.floor(), Some(EvidenceTier::T3));
        assert_eq!(ClaimKind::parse("change").floor(), None);
        assert!(EvidenceTier::T2.meets(EvidenceTier::T2));
        assert!(!EvidenceTier::T2.meets(EvidenceTier::T1));
        assert!(EvidenceTier::T1.meets(EvidenceTier::T3));
    }

    #[test]
    fn the_sample_receipt_validates_and_round_trips() {
        let receipt = crate::tests_support::sample_receipt();
        receipt.validate().expect("valid");
        let json = serde_json::to_string(&receipt).expect("serialize");
        let parsed: super::Receipt = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, receipt);
    }

    #[test]
    fn an_unknown_field_fails_closed() {
        let receipt = crate::tests_support::sample_receipt();
        let mut value = serde_json::to_value(&receipt).expect("value");
        value
            .as_object_mut()
            .expect("object")
            .insert("silently_ignored".to_string(), serde_json::json!(1));
        assert!(serde_json::from_value::<super::Receipt>(value).is_err());
    }

    #[test]
    fn a_custom_claim_kind_is_readable_but_refused_on_write() {
        let mut receipt = crate::tests_support::sample_receipt();
        receipt.claim.kind = ClaimKind::parse("change");
        let error = receipt.validate().expect_err("custom kind");
        assert!(matches!(error, ModelError::ClaimKindUnknown { .. }));
    }

    #[test]
    fn bounded_lists_are_refused_past_their_cap() {
        let mut receipt = crate::tests_support::sample_receipt();
        receipt.baseline.as_mut().expect("baseline").suite_files = (0..=super::MAX_SUITE_FILES)
            .map(|index| format!("t{index}.rs"))
            .collect();
        let error = receipt.validate().expect_err("too many");
        assert!(matches!(error, ModelError::TooMany { .. }));
    }

    #[test]
    fn duplicate_evidence_ids_are_refused() {
        let mut receipt = crate::tests_support::sample_receipt();
        let duplicate = receipt.evidence[0].clone();
        receipt.evidence.push(duplicate);
        let error = receipt.validate().expect_err("duplicate");
        assert!(matches!(error, ModelError::Duplicate { .. }));
    }

    #[test]
    fn prose_with_a_passing_status_is_refused_on_write() {
        let mut receipt = crate::tests_support::sample_receipt();
        receipt
            .evidence
            .push(crate::tests_support::prose("ev_prose"));
        let error = receipt.validate().expect_err("prose");
        assert!(matches!(error, ModelError::ProseAsEvidence { .. }));
    }

    #[test]
    fn a_collection_is_incomplete_until_it_finishes() {
        let at = codedon_model::time::Timestamp::parse("2026-12-02T11:00:00.000Z").expect("ts");
        let open = Collection::open(at, 1);
        assert!(open.is_incomplete());
        assert_eq!(open.state, CollectionState::Open);
        assert_eq!(Collection::complete(at).state, CollectionState::Complete);
    }

    #[test]
    fn hex_helper_is_exact() {
        assert!(is_hex(&"a".repeat(64), 64));
        assert!(!is_hex(&"a".repeat(63), 64));
        assert!(!is_hex(&"g".repeat(64), 64));
    }
}
