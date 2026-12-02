//! The permission policy: the 18-cell matrix plus the remembered-kind case.
//!
//! The matrix is a **consent gate in front of the adapter's own permission system**, not a kernel
//! sandbox. It is pure: no IO and no clock, which is what makes the whole matrix a table-driven
//! unit test (G10-4).
//!
//! Category mapping from the ACP `toolCall.kind` (lowercased): `read|search|think → read`,
//! `edit|delete|move → write`, `execute → exec`, `fetch → network`, anything else → `other`
//! (missing kind → `other`, fail-closed).

use codedon_model::AgentPolicy;
use serde::{Deserialize, Serialize};

/// The category a tool call falls into.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolCategory {
    /// Reads and searches.
    Read,
    /// Edits, deletes and moves.
    Write,
    /// Process execution.
    Exec,
    /// Network access.
    Network,
    /// Anything the adapter did not classify.
    Other,
}

impl ToolCategory {
    /// Map the ACP `toolCall.kind` vocabulary. Unknown/missing → [`ToolCategory::Other`].
    #[must_use]
    pub fn from_tool_kind(kind: Option<&str>) -> Self {
        match kind.map(str::to_ascii_lowercase).as_deref() {
            Some("read" | "search" | "think") => Self::Read,
            Some("edit" | "delete" | "move") => Self::Write,
            Some("execute") => Self::Exec,
            Some("fetch") => Self::Network,
            _ => Self::Other,
        }
    }

    /// The wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Exec => "exec",
            Self::Network => "network",
            Self::Other => "other",
        }
    }
}

/// What the policy says to do with one request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Route {
    /// Answer the adapter with an allow option.
    Allow,
    /// Answer the adapter with a reject option.
    Deny,
    /// Ask the user; a missing answerer blocks (and is recorded `unavailable`, never a grant).
    Prompt,
}

impl Route {
    /// The wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Deny => "deny",
            Self::Prompt => "prompt",
        }
    }
}

/// The engine's decision for one permission request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    /// Allow this action once.
    AllowOnce,
    /// Allow this action and remember the tool kind for the session.
    AllowAlways,
    /// Deny this action.
    Deny,
    /// The request was cancelled (turn cancelled, session closed).
    Cancelled,
    /// No answerer was available; **never a grant**.
    Unavailable,
}

impl Decision {
    /// The audit wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AllowOnce => "allow_once",
            Self::AllowAlways => "allow_always",
            Self::Deny => "deny",
            Self::Cancelled => "cancelled",
            Self::Unavailable => "unavailable",
        }
    }

    /// True for the two allow outcomes.
    #[must_use]
    pub const fn is_allow(self) -> bool {
        matches!(self, Self::AllowOnce | Self::AllowAlways)
    }
}

/// One row of the 18-cell matrix (3 policies × 6 category/inside combinations).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatrixRow {
    /// The session policy.
    pub policy: AgentPolicy,
    /// The tool category.
    pub category: ToolCategory,
    /// `Some(true)` inside the session cwd, `Some(false)` outside, `None` for categories whose
    /// inside/outside distinction does not apply.
    pub inside_cwd: Option<bool>,
    /// The route for that cell.
    pub route: Route,
}

/// The policy matrix: **18 cells**. `read` always allows (denying reads pushes a harness to its own
/// file APIs, where the gate cannot see it); `write` inside the cwd is the workspace-write case;
/// everything else follows the consent table.
#[must_use]
pub fn matrix() -> Vec<MatrixRow> {
    let policies = [
        AgentPolicy::ReadOnly,
        AgentPolicy::WorkspaceWrite,
        AgentPolicy::Full,
    ];
    let mut rows = Vec::with_capacity(18);
    for policy in policies {
        rows.push(MatrixRow {
            policy,
            category: ToolCategory::Read,
            inside_cwd: None,
            route: Route::Allow,
        });
        rows.push(MatrixRow {
            policy,
            category: ToolCategory::Write,
            inside_cwd: Some(true),
            route: match policy {
                AgentPolicy::ReadOnly => Route::Deny,
                AgentPolicy::WorkspaceWrite | AgentPolicy::Full => Route::Allow,
            },
        });
        rows.push(MatrixRow {
            policy,
            category: ToolCategory::Write,
            inside_cwd: Some(false),
            route: match policy {
                AgentPolicy::ReadOnly => Route::Deny,
                AgentPolicy::WorkspaceWrite => Route::Prompt,
                AgentPolicy::Full => Route::Allow,
            },
        });
        for category in [
            ToolCategory::Exec,
            ToolCategory::Network,
            ToolCategory::Other,
        ] {
            rows.push(MatrixRow {
                policy,
                category,
                inside_cwd: None,
                route: match policy {
                    AgentPolicy::ReadOnly => Route::Deny,
                    AgentPolicy::WorkspaceWrite => Route::Prompt,
                    AgentPolicy::Full => Route::Allow,
                },
            });
        }
    }
    rows
}

/// The route for one cell.
#[must_use]
pub fn route(policy: AgentPolicy, category: ToolCategory, inside_cwd: bool) -> Route {
    match (policy, category) {
        // Rule 1: reads always allow, even under read-only.
        (_, ToolCategory::Read) => Route::Allow,
        (AgentPolicy::ReadOnly, _) => Route::Deny,
        (AgentPolicy::Full, _) => Route::Allow,
        (AgentPolicy::WorkspaceWrite, ToolCategory::Write) => {
            if inside_cwd {
                Route::Allow
            } else {
                Route::Prompt
            }
        }
        (AgentPolicy::WorkspaceWrite, _) => Route::Prompt,
    }
}

/// Per-session remembered kinds (`allow_always` on a kind allows that exact kind until restart).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RememberedKinds {
    kinds: Vec<ToolCategory>,
}

impl RememberedKinds {
    /// Record a kind.
    pub fn remember(&mut self, category: ToolCategory) {
        if !self.kinds.contains(&category) {
            self.kinds.push(category);
        }
    }

    /// Whether a kind was remembered.
    #[must_use]
    pub fn contains(&self, category: ToolCategory) -> bool {
        self.kinds.contains(&category)
    }

    /// Clear (a restart clears the session's remembered kinds).
    pub fn clear(&mut self) {
        self.kinds.clear();
    }

    /// The remembered kinds, in insertion order.
    #[must_use]
    pub fn kinds(&self) -> &[ToolCategory] {
        &self.kinds
    }
}

/// The final route for a request, after the remembered kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PolicyDecision {
    /// What to do without the user.
    pub route: Route,
    /// True when a remembered kind caused an `Allow`.
    pub remembered: bool,
    /// The human sentence used in the card and the audit record.
    pub reason: &'static str,
}

impl PolicyDecision {
    /// Whether the decision needs the user.
    #[must_use]
    pub fn needs_user(self) -> bool {
        self.route == Route::Prompt
    }
}

/// Decide one permission request.
///
/// Order (the old engine's, which is what passed the tests): (1) a remembered kind allows;
/// (2) the matrix; (3) `full` resolves every cell to allow.
#[must_use]
pub fn decide(
    policy: AgentPolicy,
    remembered: &RememberedKinds,
    category: ToolCategory,
    inside_cwd: bool,
) -> PolicyDecision {
    if remembered.contains(category) {
        return PolicyDecision {
            route: Route::Allow,
            remembered: true,
            reason: "remembered approval for this tool kind",
        };
    }
    let route = route(policy, category, inside_cwd);
    let reason = match (policy, category, route) {
        (_, ToolCategory::Read, _) => "reads are always allowed",
        (AgentPolicy::ReadOnly, _, Route::Deny) => {
            "the read-only policy denies writes, execution, network and other tools"
        }
        (AgentPolicy::ReadOnly, _, _) => "the read-only policy allows this request",
        (AgentPolicy::Full, _, _) => "the full policy allows this request (local process warning)",
        (AgentPolicy::WorkspaceWrite, ToolCategory::Write, Route::Allow) => {
            "workspace-write allows writes inside the session folder"
        }
        (AgentPolicy::WorkspaceWrite, ToolCategory::Write, _) => {
            "workspace-write asks before writing outside the session folder"
        }
        (AgentPolicy::WorkspaceWrite, _, Route::Prompt) => {
            "workspace-write asks before execution, network and unclassified tools"
        }
        (AgentPolicy::WorkspaceWrite, _, Route::Deny) => "the policy denies this request",
        (_, _, _) => "the policy allows this request",
    };
    PolicyDecision {
        route,
        remembered: false,
        reason,
    }
}

/// One adapter-offered permission option, reduced to the two fields the engine uses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionOptionView {
    /// The adapter's opaque option id (never constructed by the engine).
    pub option_id: String,
    /// The human label the adapter offered.
    pub name: String,
    /// The kind the adapter declared (`allow_once`, `allow_always`, …).
    pub kind: String,
}

/// Select the adapter's `optionId` for a decision **by kind**, first occurrence wins.
///
/// The engine never invents an option id. For a deny it falls back to any `reject*` kind; with no
/// usable option the answer is `cancelled`, never a fabricated `selected`.
#[must_use]
pub fn select_option(options: &[PermissionOptionView], decision: Decision) -> Option<String> {
    let _wants_allow = decision.is_allow();
    let prefer: &[&str] = match decision {
        Decision::AllowOnce => &["allow_once", "allow_always"],
        Decision::AllowAlways => &["allow_always", "allow_once"],
        Decision::Deny => &["reject_once", "reject_always"],
        Decision::Cancelled | Decision::Unavailable => &[],
    };
    for kind in prefer {
        if let Some(option) = options.iter().find(|option| option.kind == *kind) {
            return Some(option.option_id.clone());
        }
    }
    if decision == Decision::Deny {
        // A deny decision may fall back to any reject kind, whichever the adapter offered.
        if let Some(option) = options
            .iter()
            .find(|option| option.kind.starts_with("reject"))
        {
            return Some(option.option_id.clone());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{
        Decision, PermissionOptionView, RememberedKinds, Route, ToolCategory, decide, matrix,
        route, select_option,
    };
    use codedon_model::AgentPolicy;

    #[test]
    fn the_matrix_has_exactly_eighteen_cells() {
        let rows = matrix();
        assert_eq!(rows.len(), 18, "3 policies x 6 cells");
        for row in &rows {
            assert_eq!(
                route(row.policy, row.category, row.inside_cwd.unwrap_or(false)),
                row.route,
                "matrix row disagrees with route(): {:?}",
                row
            );
        }
    }

    #[test]
    fn read_always_allows_even_read_only() {
        assert_eq!(
            route(AgentPolicy::ReadOnly, ToolCategory::Read, false),
            Route::Allow
        );
    }

    #[test]
    fn the_eighteen_cell_table() {
        let expected = [
            (
                AgentPolicy::ReadOnly,
                ToolCategory::Read,
                true,
                Route::Allow,
            ),
            (
                AgentPolicy::ReadOnly,
                ToolCategory::Write,
                true,
                Route::Deny,
            ),
            (
                AgentPolicy::ReadOnly,
                ToolCategory::Write,
                false,
                Route::Deny,
            ),
            (AgentPolicy::ReadOnly, ToolCategory::Exec, true, Route::Deny),
            (
                AgentPolicy::ReadOnly,
                ToolCategory::Network,
                true,
                Route::Deny,
            ),
            (
                AgentPolicy::ReadOnly,
                ToolCategory::Other,
                true,
                Route::Deny,
            ),
            (
                AgentPolicy::WorkspaceWrite,
                ToolCategory::Read,
                true,
                Route::Allow,
            ),
            (
                AgentPolicy::WorkspaceWrite,
                ToolCategory::Write,
                true,
                Route::Allow,
            ),
            (
                AgentPolicy::WorkspaceWrite,
                ToolCategory::Write,
                false,
                Route::Prompt,
            ),
            (
                AgentPolicy::WorkspaceWrite,
                ToolCategory::Exec,
                true,
                Route::Prompt,
            ),
            (
                AgentPolicy::WorkspaceWrite,
                ToolCategory::Network,
                true,
                Route::Prompt,
            ),
            (
                AgentPolicy::WorkspaceWrite,
                ToolCategory::Other,
                true,
                Route::Prompt,
            ),
            (AgentPolicy::Full, ToolCategory::Read, true, Route::Allow),
            (AgentPolicy::Full, ToolCategory::Write, true, Route::Allow),
            (AgentPolicy::Full, ToolCategory::Write, false, Route::Allow),
            (AgentPolicy::Full, ToolCategory::Exec, true, Route::Allow),
            (AgentPolicy::Full, ToolCategory::Network, true, Route::Allow),
            (AgentPolicy::Full, ToolCategory::Other, true, Route::Allow),
        ];
        for (policy, category, inside, want) in expected {
            assert_eq!(
                route(policy, category, inside),
                want,
                "{policy:?}/{category:?}/{inside}"
            );
        }
    }

    #[test]
    fn the_nineteenth_case_is_the_remembered_kind() {
        let mut remembered = RememberedKinds::default();
        // Without memory a workspace-write exec prompts.
        assert_eq!(
            decide(
                AgentPolicy::WorkspaceWrite,
                &remembered,
                ToolCategory::Exec,
                true
            )
            .route,
            Route::Prompt
        );
        remembered.remember(ToolCategory::Exec);
        let decision = decide(
            AgentPolicy::WorkspaceWrite,
            &remembered,
            ToolCategory::Exec,
            true,
        );
        assert_eq!(decision.route, Route::Allow);
        assert!(decision.remembered);
    }

    #[test]
    fn tool_kind_mapping_and_the_other_fallback() {
        assert_eq!(
            ToolCategory::from_tool_kind(Some("search")),
            ToolCategory::Read
        );
        assert_eq!(
            ToolCategory::from_tool_kind(Some("edit")),
            ToolCategory::Write
        );
        assert_eq!(
            ToolCategory::from_tool_kind(Some("execute")),
            ToolCategory::Exec
        );
        assert_eq!(
            ToolCategory::from_tool_kind(Some("fetch")),
            ToolCategory::Network
        );
        assert_eq!(
            ToolCategory::from_tool_kind(Some("weird")),
            ToolCategory::Other
        );
        assert_eq!(ToolCategory::from_tool_kind(None), ToolCategory::Other);
    }

    fn options() -> Vec<PermissionOptionView> {
        vec![
            PermissionOptionView {
                option_id: "opt-once".into(),
                name: "Allow once".into(),
                kind: "allow_once".into(),
            },
            PermissionOptionView {
                option_id: "opt-always".into(),
                name: "Always".into(),
                kind: "allow_always".into(),
            },
            PermissionOptionView {
                option_id: "opt-reject".into(),
                name: "Reject".into(),
                kind: "reject_once".into(),
            },
        ]
    }

    #[test]
    fn options_are_selected_by_kind_never_by_position_or_name() {
        let options = options();
        assert_eq!(
            select_option(&options, Decision::AllowOnce).as_deref(),
            Some("opt-once")
        );
        assert_eq!(
            select_option(&options, Decision::AllowAlways).as_deref(),
            Some("opt-always")
        );
        assert_eq!(
            select_option(&options, Decision::Deny).as_deref(),
            Some("opt-reject")
        );
        assert_eq!(select_option(&options, Decision::Cancelled), None);
        assert_eq!(select_option(&options, Decision::Unavailable), None);
    }

    #[test]
    fn an_empty_option_list_is_cancelled_not_selected() {
        assert_eq!(select_option(&[], Decision::AllowOnce), None);
        assert_eq!(select_option(&[], Decision::Deny), None);
    }

    #[test]
    fn a_deny_falls_back_to_any_reject_kind() {
        let options = vec![PermissionOptionView {
            option_id: "x".into(),
            name: "No".into(),
            kind: "reject_always".into(),
        }];
        assert_eq!(
            select_option(&options, Decision::Deny).as_deref(),
            Some("x")
        );
    }
}
