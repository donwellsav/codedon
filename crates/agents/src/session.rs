//! The session state machine (pure state, no IO).
//!
//! Transitions are the old engine's — the machine that passed 44 integration tests — plus the
//! step-10 additions (the `tier` field and the three resume modes). The machine never restarts an
//! adapter silently: `Halted`/`Exited` are user-visible and a restart is a user action.
//!
//! ```text
//!   create → Starting ──init ok──▶ Idle ──prompt──▶ Prompting ──settle──▶ Idle | Halted
//!                 │                  ▲                                        │
//!                 └─fail──▶ Exited   └────────────────────────────────────────┘
//!   any ──process exit──▶ Exited ──close──▶ Closed
//!   Halted ──restart──▶ Starting
//! ```

use codedon_model::{AgentSessionState, TurnStopReason};

use crate::clock::Timestamp;

/// One turn in flight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveTurn {
    /// `turn-<n>` (per session).
    pub id: String,
    /// The turn sequence number.
    pub seq: u64,
    /// When it started.
    pub started_at: Timestamp,
    /// Set when the settle path ran.
    pub stop_reason: Option<TurnStopReason>,
    /// True when the user asked to cancel it.
    pub cancel_requested: bool,
}

/// The state machine for one session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionMachine {
    state: AgentSessionState,
    turn: Option<ActiveTurn>,
    next_turn_seq: u64,
    exit_code: Option<i32>,
    exit_reason: Option<String>,
    /// `load`, `resume` or `replay` — what the session's resume used (recorded honestly).
    resume_mode: Option<String>,
}

impl Default for SessionMachine {
    fn default() -> Self {
        Self {
            state: AgentSessionState::Starting,
            turn: None,
            next_turn_seq: 1,
            exit_code: None,
            exit_reason: None,
            resume_mode: None,
        }
    }
}

impl SessionMachine {
    /// A session that has not started yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The current state.
    #[must_use]
    pub fn state(&self) -> AgentSessionState {
        self.state
    }

    /// The active turn, if any.
    #[must_use]
    pub fn turn(&self) -> Option<&ActiveTurn> {
        self.turn.as_ref()
    }

    /// The exit code, when the adapter exited.
    #[must_use]
    pub fn exit_code(&self) -> Option<i32> {
        self.exit_code
    }

    /// The exit reason, when the adapter exited.
    #[must_use]
    pub fn exit_reason(&self) -> Option<&str> {
        self.exit_reason.as_deref()
    }

    /// The resume mode recorded for this session.
    #[must_use]
    pub fn resume_mode(&self) -> Option<&str> {
        self.resume_mode.as_deref()
    }

    /// Set the resume mode (`load` / `resume` / `replay`).
    pub fn set_resume_mode(&mut self, mode: impl Into<String>) {
        self.resume_mode = Some(mode.into());
    }

    /// `Starting → Idle` once `initialize` + `session/new` succeeded.
    pub fn ready(&mut self) {
        if self.state == AgentSessionState::Starting {
            self.state = AgentSessionState::Idle;
        }
    }

    /// `Starting → Exited` when the start sequence failed.
    pub fn start_failed(&mut self, reason: impl Into<String>) {
        self.state = AgentSessionState::Exited;
        self.exit_reason = Some(reason.into());
    }

    /// `Idle → Prompting`, minting `turn-<n>`.
    pub fn begin_turn(&mut self, now: Timestamp) -> ActiveTurn {
        let seq = self.next_turn_seq;
        self.next_turn_seq += 1;
        let turn = ActiveTurn {
            id: format!("turn-{seq}"),
            seq,
            started_at: now,
            stop_reason: None,
            cancel_requested: false,
        };
        self.state = AgentSessionState::Prompting;
        self.turn = Some(turn.clone());
        turn
    }

    /// Request cancellation of the active turn. Returns true when there was a turn to cancel.
    pub fn request_cancel(&mut self) -> bool {
        let Some(turn) = self.turn.as_mut() else {
            return false;
        };
        turn.cancel_requested = true;
        true
    }

    /// The pre-cancel guard: true when a cancel arrived before the prompt was written, so the turn
    /// settles `cancelled` **without contacting the agent** (a late cancel can clear some agents'
    /// state and leave them waiting forever).
    #[must_use]
    pub fn pre_cancel_guard(&self) -> bool {
        self.turn
            .as_ref()
            .is_some_and(|turn| turn.cancel_requested && turn.stop_reason.is_none())
    }

    /// Settle the active turn and return to `Idle` (or `Halted` when the reason is `Error`).
    pub fn settle_turn(&mut self, reason: TurnStopReason) -> Option<ActiveTurn> {
        let mut turn = self.turn.take()?;
        turn.stop_reason = Some(reason);
        if reason == TurnStopReason::Error {
            self.state = AgentSessionState::Halted;
        } else {
            self.state = AgentSessionState::Idle;
        }
        Some(turn)
    }

    /// `any → Halted` on a fatal transport error or a policy halt.
    pub fn halt(&mut self, reason: impl Into<String>) {
        self.state = AgentSessionState::Halted;
        self.exit_reason = Some(reason.into());
        if let Some(turn) = self.turn.as_mut() {
            turn.stop_reason = Some(TurnStopReason::Error);
        }
        self.turn = None;
    }

    /// `any → Exited` when the process exit is latched. `Exited` sessions stay listed and hold
    /// their slot until closed.
    pub fn exited(&mut self, code: Option<i32>, reason: impl Into<String>) {
        self.state = AgentSessionState::Exited;
        self.exit_code = code;
        self.exit_reason = Some(reason.into());
        if let Some(turn) = self.turn.as_mut() {
            turn.stop_reason = Some(TurnStopReason::Error);
        }
        self.turn = None;
    }

    /// `Halted|Exited → Starting` for a user restart. Refused while a turn is active.
    pub fn restart(&mut self) -> Result<(), crate::AgentError> {
        if self.turn.is_some() {
            return Err(crate::AgentError::new(
                crate::AgentErrorCode::TurnActive,
                "restart refused: a turn is active on this session",
            ));
        }
        if !matches!(
            self.state,
            AgentSessionState::Halted | AgentSessionState::Exited
        ) {
            return Err(crate::AgentError::new(
                crate::AgentErrorCode::InvalidState,
                "restart is only available for halted or exited sessions",
            ));
        }
        self.state = AgentSessionState::Starting;
        self.exit_code = None;
        self.exit_reason = None;
        Ok(())
    }

    /// `any → Closed`.
    pub fn closed(&mut self) {
        self.state = AgentSessionState::Closed;
        self.turn = None;
    }

    /// True when the session accepts a new prompt without queueing.
    #[must_use]
    pub fn accepts_prompt(&self) -> bool {
        !matches!(
            self.state,
            AgentSessionState::Starting
                | AgentSessionState::Prompting
                | AgentSessionState::Halted
                | AgentSessionState::Exited
                | AgentSessionState::Closed
        )
    }
}

#[cfg(test)]
mod tests {
    use codedon_model::{AgentSessionState, TurnStopReason};

    use super::SessionMachine;
    use crate::clock::timestamp;

    #[test]
    fn the_happy_path_is_starting_idle_prompting_idle() {
        let mut machine = SessionMachine::new();
        assert_eq!(machine.state(), AgentSessionState::Starting);
        machine.ready();
        assert_eq!(machine.state(), AgentSessionState::Idle);
        assert!(machine.accepts_prompt());
        let turn = machine.begin_turn(timestamp());
        assert_eq!(turn.id, "turn-1");
        assert_eq!(machine.state(), AgentSessionState::Prompting);
        assert!(!machine.accepts_prompt());
        let settled = machine
            .settle_turn(TurnStopReason::EndTurn)
            .expect("settled");
        assert_eq!(settled.id, "turn-1");
        assert_eq!(machine.state(), AgentSessionState::Idle);
        assert_eq!(machine.begin_turn(timestamp()).id, "turn-2");
    }

    #[test]
    fn exited_sessions_stay_listed_but_do_not_accept_prompts() {
        let mut machine = SessionMachine::new();
        machine.ready();
        machine.exited(Some(3), "adapter died");
        assert_eq!(machine.state(), AgentSessionState::Exited);
        assert_eq!(machine.exit_code(), Some(3));
        assert!(!machine.accepts_prompt());
        machine.restart().expect("restart from exited");
        assert_eq!(machine.state(), AgentSessionState::Starting);
    }

    #[test]
    fn restart_refuses_while_a_turn_is_active() {
        let mut machine = SessionMachine::new();
        machine.ready();
        machine.begin_turn(timestamp());
        let error = machine.restart().expect_err("refused");
        assert_eq!(error.code, crate::AgentErrorCode::TurnActive);
    }

    #[test]
    fn the_pre_cancel_guard_settles_without_contacting_the_agent() {
        let mut machine = SessionMachine::new();
        machine.ready();
        machine.begin_turn(timestamp());
        assert!(!machine.pre_cancel_guard());
        assert!(machine.request_cancel());
        assert!(machine.pre_cancel_guard());
        let settled = machine
            .settle_turn(TurnStopReason::Cancelled)
            .expect("settled");
        assert_eq!(settled.stop_reason, Some(TurnStopReason::Cancelled));
    }

    #[test]
    fn an_error_turn_halts_and_close_ends_the_session() {
        let mut machine = SessionMachine::new();
        machine.ready();
        machine.begin_turn(timestamp());
        machine.settle_turn(TurnStopReason::Error);
        assert_eq!(machine.state(), AgentSessionState::Halted);
        machine.closed();
        assert_eq!(machine.state(), AgentSessionState::Closed);
        assert!(!machine.accepts_prompt());
    }
}
