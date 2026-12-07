//! `codedon-agents` — the ACP v1 client and the engine-side agent machine.
//!
//! Two halves, one crate (§3.2 rule 5):
//!
//! * **pure** — [`policy`] (the 18-cell matrix + the remembered-kind 19th case), [`queue`] (the
//!   delivery machine), [`session`] (the state machine), [`transcript`] (the closed row-kind map),
//!   [`capabilities`] (the advertised set). No filesystem, no clock, no network: table-driven unit
//!   tests are the gate.
//! * **IO** — [`service`] (the ACP runtime: spawn, initialize, sessions, prompts, permissions, fs
//!   gate), [`spawn`] (argv + Job Object / process-group guard), [`adapters`] (registry and honest
//!   detection), [`sandbox`] (staged copies, the measured probe and the derived tier), [`ring`] and
//!   [`jsonl`] (the transcript), [`fs_gate`] (the only enforced write boundary).
//!
//! The engine is the composition root: it owns SQLite, the SSE bus and the routes, and it receives
//! every durable fact through [`observer::AgentObserver`]. This crate never depends on the wire
//! contract, storage or the engine.

pub mod adapters;
pub mod capabilities;
pub mod checkpoint;
pub mod clock;
pub mod error;
pub mod evidence;
pub mod fs_gate;
pub mod jsonl;
pub mod observer;
pub mod plan;
pub mod policy;
pub mod queue;
pub mod ring;
pub mod sandbox;
pub mod service;
pub mod session;
pub mod spawn;
pub mod transcript;
/// Phase B8.8: the terminal-agent workflow layer (presets, MCP wiring, config writer, adapter
/// install pins and the receipt-bridge draft). Pure: no filesystem, no process, no network.
pub mod workflow;
pub mod worktree;

pub use error::{AgentError, AgentErrorCode};
pub use evidence::{PermissionRef, ToolCallEvidence, TurnEvidence};
pub use observer::{
    AgentObserved, AgentObserver, NoopObserver, PermissionRecord, QueueSnapshot, RecordingObserver,
    SessionSnapshot, TurnRecord,
};
pub use queue::{
    MAX_DIRECT_CHARS, MAX_QUEUED_CHARS, MAX_UNSENT, QueueError, QueueItem, QueueItemView,
    QueueMachine, QueueView,
};
pub use service::{
    AgentService, AgentServiceConfig, AttributionRecord, LimitsView, PermissionView, PromptOutcome,
    ResumeRequest, SessionView, StartSessionRequest, TurnView,
};
pub use session::{ActiveTurn, SessionMachine};
pub use spawn::AppliedLimits;
