//! What the engine observes: the agent machine never persists or publishes by itself.
//!
//! `codedon-agents` owns the machine; the engine owns SQLite, the event bus and the audit log. The
//! seam is this trait: every durable fact the machine changes is handed to the observer **in order**,
//! synchronously, before the HTTP response can observe it. The engine's implementation maps these
//! snapshots to `codedon-storage` writes and `codedon-model` events; a test observer records them.
//!
//! This is also why the crate needs no async persistence trait: the engine drains its own channel.

use codedon_model::{AgentPolicy, AgentSessionState, SandboxTier, TurnStopReason};
use serde::{Deserialize, Serialize};

use crate::queue::QueueView;

/// The session row the engine persists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSnapshot {
    /// `sess-…`.
    pub id: String,
    /// The owning workspace.
    pub workspace: Option<String>,
    /// The harness id.
    pub harness: String,
    /// The resolved adapter identity (`claude-code-acp@0.16.2`), when known.
    pub adapter: String,
    /// The session working directory (the stage tree for a staged session).
    pub cwd: String,
    /// The trusted workspace root.
    pub root: String,
    /// The policy.
    pub policy: AgentPolicy,
    /// The sandbox string (`none`, `staged:<id>`).
    pub sandbox: String,
    /// The derived tier.
    pub tier: SandboxTier,
    /// The state.
    pub state: AgentSessionState,
    /// The adapter's session id, when created.
    pub acp_session: Option<String>,
    /// The process exit code.
    pub exit_code: Option<i32>,
    /// The exit reason.
    pub exit_reason: Option<String>,
    /// When created.
    pub created_at: String,
    /// When it last changed.
    pub updated_at: String,
    /// When the adapter last did something.
    pub last_activity: String,
    /// The resume mode, when one was used.
    pub resume_mode: Option<String>,
}

/// The turn record the engine persists (the prompt text is never stored, only its digest).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnRecord {
    /// The owning session.
    pub session: String,
    /// `turn-<n>`.
    pub turn_id: String,
    /// The per-session sequence.
    pub seq: u64,
    /// SHA-256 of the prompt text.
    pub prompt_sha256: String,
    /// When it started.
    pub started_at: String,
    /// When it settled.
    pub ended_at: Option<String>,
    /// The normalised stop reason.
    pub stop_reason: Option<TurnStopReason>,
    /// The error sentence, when the turn errored.
    pub error: Option<String>,
}

/// The permission decision the engine persists (bound to the policy hash and a nonce).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionRecord {
    /// The owning session.
    pub session: String,
    /// `pm-<n>`.
    pub request_id: String,
    /// The adapter's tool call id this decision answers.
    pub tool_call_id: String,
    /// The active turn, when there is one.
    pub turn_id: Option<String>,
    /// The tool category.
    pub category: String,
    /// Whether the tool call was inside the session cwd.
    pub inside_cwd: bool,
    /// The decision (`allow_once`, `allow_always`, `deny`, `cancelled`, `unavailable`).
    pub decision: String,
    /// The SHA-256 of the policy that produced the decision.
    pub policy_sha256: String,
    /// The engine-minted nonce (never present in prose).
    pub nonce: String,
    /// The adapter's tool kind.
    pub tool_kind: Option<String>,
    /// The adapter's tool title.
    pub tool_title: Option<String>,
    /// When it was answered.
    pub at: String,
}

/// The queue snapshot the engine persists (and re-reads after a restart).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueSnapshot {
    /// The owning session.
    pub session: String,
    /// The read-side view (bounded previews).
    pub view: QueueView,
}

/// One transcript event, attributed to its session.
///
/// The ring event itself carries no session (`seq` is per session); the engine needs the owner to
/// publish a correctly attributed `agent.event` on its SSE bus.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionEvent {
    /// The owning session (`sess-…`).
    pub session: String,
    /// The retained transcript event (already bounded).
    pub event: crate::ring::AgentEvent,
}

/// One observation.
#[derive(Debug, Clone, PartialEq)]
pub enum AgentObserved {
    /// The session row changed.
    Session(SessionSnapshot),
    /// A turn started or settled.
    Turn(TurnRecord),
    /// A permission request was answered.
    Permission(PermissionRecord),
    /// The queue changed.
    Queue(QueueSnapshot),
    /// One transcript event was emitted (the engine mirrors it onto the SSE bus).
    Event(SessionEvent),
}

/// The engine's observation sink. Implementations must be synchronous and non-blocking.
pub trait AgentObserver: Send + Sync {
    /// Observe one change.
    fn observe(&self, observed: AgentObserved);
}

/// An observer that drops everything (unit tests and the shell's in-process probes).
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopObserver;

impl AgentObserver for NoopObserver {
    fn observe(&self, _observed: AgentObserved) {}
}

/// A recording observer (tests assert the order and content of the machine's durable facts).
#[derive(Debug, Default)]
pub struct RecordingObserver {
    observations: std::sync::Mutex<Vec<AgentObserved>>,
}

impl RecordingObserver {
    /// Every observation, in order.
    #[must_use]
    pub fn take(&self) -> Vec<AgentObserved> {
        std::mem::take(&mut *self.observations.lock().expect("observer lock"))
    }

    /// The session snapshots only.
    #[must_use]
    pub fn sessions(&self) -> Vec<SessionSnapshot> {
        self.observations
            .lock()
            .expect("observer lock")
            .iter()
            .filter_map(|observed| match observed {
                AgentObserved::Session(snapshot) => Some(snapshot.clone()),
                _ => None,
            })
            .collect()
    }
}

impl AgentObserver for RecordingObserver {
    fn observe(&self, observed: AgentObserved) {
        self.observations
            .lock()
            .expect("observer lock")
            .push(observed);
    }
}

impl AgentObserved {
    /// The event payload for the SSE mirror, when the observation is a transcript event.
    #[must_use]
    pub fn as_event(&self) -> Option<&SessionEvent> {
        match self {
            Self::Event(event) => Some(event),
            _ => None,
        }
    }
}
