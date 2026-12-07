//! Session-scoped plan artifacts: durable, editable, and explicitly approved before a turn.
//!
//! A plan is not an ACP `session/update` row: it is the user's editable artifact for a write-capable
//! turn. It lives in one atomically replaced JSON file per session under `<data>/agent-plans/`, so it
//! survives an engine restart without a database migration. The plan never starts a turn by itself;
//! only [`crate::service::AgentService::start_plan`] does that, and only while the plan is approved.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{AgentError, AgentErrorCode};

/// Maximum plan title length.
pub const MAX_PLAN_TITLE_CHARS: usize = 200;
/// Maximum number of steps in one plan.
pub const MAX_PLAN_STEPS: usize = 30;
/// Maximum characters in one step.
pub const MAX_PLAN_STEP_CHARS: usize = 1_000;

/// One editable plan step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanStep {
    /// Stable step id (`step-1`, or a client-provided `[A-Za-z0-9_-]` id).
    pub id: String,
    /// The step text.
    pub text: String,
}

/// One step supplied by the caller; `id` is optional and preserved when editing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanStepInput {
    /// An existing step id to keep, or `None` for a new step.
    pub id: Option<String>,
    /// The step text.
    pub text: String,
}

/// Where a plan is in its lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanState {
    /// Editable; not approved.
    Draft,
    /// Approved and runnable, but no turn has started.
    Approved,
    /// The approved plan has been sent as a turn (or queued).
    Started,
}

impl PlanState {
    /// The stable wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Approved => "approved",
            Self::Started => "started",
        }
    }
}

/// A durable plan artifact for one agent session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentPlan {
    /// The owning session.
    pub session: String,
    /// Monotonic revision; every edit increments it. Approval and start carry the expected revision.
    pub revision: u64,
    /// The plan title.
    pub title: String,
    /// The ordered steps.
    pub steps: Vec<PlanStep>,
    /// The lifecycle state.
    pub state: PlanState,
    /// Creation timestamp (RFC 3339).
    pub created_at: String,
    /// Last edit/approval/start timestamp.
    pub updated_at: String,
    /// Approval timestamp, when approved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_at: Option<String>,
    /// Start timestamp, when the plan was sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    /// The turn id, when the prompt was sent immediately (absent when queued).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
}

impl AgentPlan {
    /// The prompt text sent when the approved plan starts. It is a plain instruction with numbered
    /// steps; no hidden tool call and no local write happens here.
    #[must_use]
    pub fn prompt(&self) -> String {
        let steps = self
            .steps
            .iter()
            .enumerate()
            .map(|(index, step)| format!("{}. {}", index + 1, step.text))
            .collect::<Vec<_>>()
            .join("\n");
        format!(
            "Execute this approved plan. Follow the steps in order and keep changes inside the \
             workspace.\n\nPlan: {}\n\n{}",
            self.title, steps
        )
    }
}

/// The file-backed plan store.
#[derive(Debug, Clone)]
pub struct PlanStore {
    root: PathBuf,
}

impl PlanStore {
    /// A store under `<data>/agent-plans`.
    #[must_use]
    pub fn new(data_dir: &Path) -> Self {
        Self {
            root: data_dir.join("agent-plans"),
        }
    }

    /// The file for one session. The session id comes from the live session map, but the path is
    /// still constrained to safe characters.
    #[must_use]
    pub fn path(&self, session: &str) -> PathBuf {
        let safe: String = session
            .chars()
            .map(|character| {
                if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
                    character
                } else {
                    '_'
                }
            })
            .collect();
        self.root.join(format!("{safe}.json"))
    }

    /// Load a plan, or `None` when none exists yet.
    pub fn load(&self, session: &str) -> Result<Option<AgentPlan>, AgentError> {
        let path = self.path(session);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(AgentError::new(
                    AgentErrorCode::PlanInvalid,
                    format!("could not read the plan for `{session}`: {error}"),
                ));
            }
        };
        let plan: AgentPlan = serde_json::from_slice(&bytes).map_err(|error| {
            AgentError::new(
                AgentErrorCode::PlanInvalid,
                format!("the stored plan for `{session}` is not valid: {error}"),
            )
        })?;
        if plan.session != session {
            return Err(AgentError::new(
                AgentErrorCode::PlanInvalid,
                format!(
                    "the stored plan belongs to `{}`, not `{session}`",
                    plan.session
                ),
            ));
        }
        Ok(Some(plan))
    }

    /// Atomically replace the plan file.
    pub fn save(&self, plan: &AgentPlan) -> Result<(), AgentError> {
        std::fs::create_dir_all(&self.root).map_err(|error| {
            AgentError::new(
                AgentErrorCode::PlanInvalid,
                format!("could not create the plan directory: {error}"),
            )
        })?;
        let path = self.path(&plan.session);
        let temporary = path.with_extension(format!("json.tmp-{}", std::process::id()));
        let bytes = serde_json::to_vec_pretty(plan).map_err(|error| {
            AgentError::new(
                AgentErrorCode::PlanInvalid,
                format!("could not serialize the plan: {error}"),
            )
        })?;
        std::fs::write(&temporary, bytes).map_err(|error| {
            AgentError::new(
                AgentErrorCode::PlanInvalid,
                format!("could not write the plan: {error}"),
            )
        })?;
        std::fs::rename(&temporary, &path).map_err(|error| {
            let _ = std::fs::remove_file(&temporary);
            AgentError::new(
                AgentErrorCode::PlanInvalid,
                format!("could not publish the plan: {error}"),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{AgentPlan, MAX_PLAN_STEPS, PlanState, PlanStep, PlanStore};
    use crate::AgentErrorCode;

    fn plan(session: &str) -> AgentPlan {
        AgentPlan {
            session: session.to_string(),
            revision: 1,
            title: "Ship it".to_string(),
            steps: vec![PlanStep {
                id: "step-1".to_string(),
                text: "Run the tests".to_string(),
            }],
            state: PlanState::Draft,
            created_at: "2026-12-07T00:00:00.000Z".to_string(),
            updated_at: "2026-12-07T00:00:00.000Z".to_string(),
            approved_at: None,
            started_at: None,
            turn_id: None,
        }
    }

    #[test]
    fn plan_round_trips_through_the_store() {
        let data = tempfile::TempDir::new().expect("data");
        let store = PlanStore::new(data.path());
        assert!(store.load("sess-1").expect("empty").is_none());
        store.save(&plan("sess-1")).expect("save");
        let loaded = store.load("sess-1").expect("load").expect("plan");
        assert_eq!(loaded, plan("sess-1"));
    }

    #[test]
    fn a_plan_for_another_session_is_refused() {
        let data = tempfile::TempDir::new().expect("data");
        let store = PlanStore::new(data.path());
        // Put a plan for another session at this session's path: identity must not be assumed.
        std::fs::create_dir_all(data.path().join("agent-plans")).expect("dir");
        let foreign = serde_json::to_vec(&plan("sess-2")).expect("json");
        std::fs::write(store.path("sess-1"), foreign).expect("write");
        let error = store.load("sess-1").expect_err("wrong session");
        assert_eq!(error.code, AgentErrorCode::PlanInvalid);
    }

    #[test]
    fn the_prompt_numbers_the_steps() {
        let mut model = plan("sess-1");
        model.steps = (1..=MAX_PLAN_STEPS)
            .map(|index| PlanStep {
                id: format!("step-{index}"),
                text: format!("do {index}"),
            })
            .collect();
        let prompt = model.prompt();
        assert!(prompt.contains("1. do 1"));
        assert!(prompt.contains("30. do 30"));
        assert!(prompt.contains("Plan: Ship it"));
    }
}
