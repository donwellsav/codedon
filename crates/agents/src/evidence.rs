//! The evidence a turn produces: a **T4 draft**, never a verdict.
//!
//! `receipt-design.md` rule: an agent turn is T4 at best — the transcript proves the turn happened
//! and what the adapter *reported*; it never proves a claim is true. This module builds the data the
//! engine hands to `codedon-receipt` (`evidence[].kind = agent_turn`); the verdict engine derives the
//! state and the independence floor caps it.
//!
//! The data-only split is deliberate: this crate does not depend on `codedon-receipt` (the engine is
//! the composition root), and the receipt crate has no idea what an ACP turn is.

use serde::{Deserialize, Serialize};

use crate::AgentErrorCode;

/// The receipt evidence kind string for an ACP turn.
pub const AGENT_TURN_EVIDENCE_KIND: &str = "agent_turn";

/// One permission reference inside a tool-call record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionRef {
    /// The engine's permission record id (`pm-<n>`).
    pub request_id: String,
    /// The recorded decision.
    pub decision: String,
    /// The policy hash the approval was bound to.
    pub policy_sha256: String,
    /// The engine-minted nonce.
    pub nonce: String,
}

/// One tool call the adapter reported.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallEvidence {
    /// The adapter's `toolCallId`.
    pub id: String,
    /// The tool kind.
    pub kind: Option<String>,
    /// The tool title.
    pub title: String,
    /// The final status (`pending`, `in_progress`, `completed`, `failed`).
    pub status: String,
    /// The absolute locations the call named.
    pub locations: Vec<String>,
    /// SHA-256 of the adapter's `rawInput`, when it exposed one; the arguments themselves are never
    /// stored.
    pub raw_input_sha256: Option<String>,
    /// The permission that was answered for it, when one was.
    pub permission: Option<PermissionRef>,
}

/// One settled tool call replayed against a proposed policy (dry-run, not a grant).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyReplayEntry {
    /// The adapter's `toolCallId`.
    pub tool_call_id: String,
    /// The tool title.
    pub title: String,
    /// The adapter's tool kind.
    pub tool_kind: Option<String>,
    /// Derived category.
    pub category: String,
    /// Whether every named location is inside the session cwd.
    pub inside_cwd: bool,
    /// The decision the user actually gave, when a permission was answered.
    pub observed_decision: Option<String>,
    /// What the proposed policy would do.
    pub proposed_route: String,
    /// The one-line policy reason.
    pub reason: String,
}

/// The approved plan that started the turn, when one did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnPlanEvidence {
    /// The plan revision that was approved.
    pub revision: u64,
    /// The plan title.
    pub title: String,
    /// The approved step texts, in order.
    pub steps: Vec<String>,
    /// When the plan was approved.
    pub approved_at: String,
}

/// The whole turn evidence draft.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnEvidence {
    /// The codedon session.
    pub session: String,
    /// The harness id.
    pub harness: String,
    /// The resolved adapter identity.
    pub adapter_version: String,
    /// The policy.
    pub policy: String,
    /// The derived tier.
    pub tier: String,
    /// The turn id.
    pub turn_id: String,
    /// When the turn started (RFC 3339).
    pub started_at: String,
    /// When the turn ended.
    pub ended_at: String,
    /// The normalised stop reason (evidence status derives from this, never guesses).
    pub stop_reason: String,
    /// The receipt evidence status (`passed` | `not_run` | `errored` | `unknown`).
    pub status: String,
    /// SHA-256 of the prompt text.
    pub prompt_sha256: String,
    /// The transcript path, relative to the workspace when possible.
    pub transcript_path: String,
    /// The transcript line count.
    pub transcript_lines: u64,
    /// SHA-256 of the transcript bytes.
    pub transcript_sha256: String,
    /// The tool calls the adapter reported.
    pub tool_calls: Vec<ToolCallEvidence>,
    /// Paths that changed during the turn — a **heuristic**, never proof.
    pub changed_paths: Vec<String>,
    /// Always `heuristic` (the agent runs as the user; `step-10 §4.10`).
    pub attribution: String,
    /// The approved plan that started this exact turn, when the turn came from the Plan tab.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<TurnPlanEvidence>,
}

impl TurnEvidence {
    /// The evidence id inside the receipt.
    #[must_use]
    pub fn evidence_id(&self) -> String {
        format!("ev_{}", self.turn_id)
    }

    /// The receipt evidence kind.
    #[must_use]
    pub fn evidence_kind(&self) -> &'static str {
        AGENT_TURN_EVIDENCE_KIND
    }

    /// A limitation sentence the receipt must carry (the T4 cap, stated).
    #[must_use]
    pub fn limitation(&self) -> String {
        format!(
            "the {} turn proves the turn ran and what {} reported; it does not verify the claim",
            self.harness, self.adapter_version
        )
    }
}

/// Why a turn could not produce evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceError {
    /// The machine error code.
    pub code: AgentErrorCode,
    /// The sentence.
    pub message: String,
}

#[cfg(test)]
mod tests {
    use super::TurnEvidence;

    fn sample() -> TurnEvidence {
        TurnEvidence {
            session: "sess-1".into(),
            harness: "claude-code".into(),
            adapter_version: "claude-code-acp@0.16.2".into(),
            policy: "workspace-write".into(),
            tier: "t2".into(),
            turn_id: "turn-1".into(),
            started_at: "2026-12-02T11:41:42.000Z".into(),
            ended_at: "2026-12-02T11:42:42.000Z".into(),
            stop_reason: "end_turn".into(),
            status: "passed".into(),
            prompt_sha256: "a".repeat(64),
            transcript_path: "agent-sessions/sess-1/events.jsonl".into(),
            transcript_lines: 12,
            transcript_sha256: "b".repeat(64),
            tool_calls: Vec::new(),
            changed_paths: vec!["src/lib.rs".into()],
            attribution: "heuristic".into(),
            plan: None,
        }
    }

    #[test]
    fn the_turn_evidence_is_t4_and_named() {
        let evidence = sample();
        assert_eq!(evidence.evidence_kind(), "agent_turn");
        assert_eq!(evidence.evidence_id(), "ev_turn-1");
        assert!(evidence.limitation().contains("does not verify"));
        assert_eq!(evidence.attribution, "heuristic");
    }
}
