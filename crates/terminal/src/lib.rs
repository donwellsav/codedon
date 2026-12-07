//! # codedon-terminal
//!
//! The first-party client for the **vendored durable terminal daemon** (`codedon-terminald`,
//! Orca-derived, MIT — see `vendor/terminald/PROVENANCE.md`).
//!
//! The daemon owns the PTYs and the authoritative VT grid; this crate is the seam every other
//! codedon component uses to talk to it, so the shell and the engine agree on identity, attach
//! order and the shape of a restored session rather than each carrying a private copy:
//!
//! | module | owns |
//! | --- | --- |
//! | [`caps`] | the Hello feature vocabulary and the **minor-version negotiation** rule |
//! | [`frame`] | the `binary-v1` stream frame decoder (a data frame never becomes a JSON blob in the UI) |
//! | [`coalesce`] | the shell-side output coalescer: 16–64 KiB chunks, 4 ms quiet flush, bounded drop-with-gap |
//! | [`client`] | control + stream clients: attach/spawn, snapshot, pending output, write, resize, detach, kill, transcript |
//! | [`layout`] | [`model::TermSessionId`]-keyed pane tree, geometry math and the bounded restore record |
//! | [`runtime`] | the daemon data directory, the SHA-staged user-writable runtime directory, executable resolution and spawn |
//! | [`transcript`] | the honest "Save transcript…" document (header facts, bounded raw body, alt-screen caveat) |
//! | [`tools`] | the four agent verbs (`terminal_list/read/send/wait`) with their honesty rules |
//! | [`control_env`] | the documented `CODEDON_TERMINAL_*` environment a session receives so an agent inside can drive its own session through the operator CLI |
//!
//! ## The rules this crate encodes (and its tests pin)
//!
//! 1. **Attach order is fixed.** A reattach seeds the renderer with `rehydrateSequences` →
//!    `snapshotAnsi` → `frameRestoreAnsi`, as one contiguous write ([`client::restore_seed`]), and
//!    DATA frames whose `seq` is at or below the snapshot's `outputSequence` are dropped
//!    ([`client::should_forward`]) so a snapshot is never printed twice.
//! 2. **The protocol generation is frozen at 67.** Only the minor moves; a newer-only request
//!    against an older daemon returns [`TerminalError::UnsupportedInMinor`], never a silent
//!    degradation.
//! 3. **The daemon is not a persistence layer.** A restore record replayed after a daemon loss says
//!    [`layout::PROCESSES_GONE_BANNER`]; an alt-screen session's transcript says it is raw bytes,
//!    not a faithful frame replay.
//! 4. **Never kill a live daemon.** [`runtime`] stages by SHA and resolves which binary to spawn;
//!    the shell checks liveness before starting a second daemon.

#![forbid(missing_docs)]

pub mod caps;
pub mod client;
pub mod coalesce;
pub mod control_env;
pub mod frame;
pub mod layout;
pub mod runtime;
pub mod tools;
pub mod transcript;

// Re-export the vendored protocol and framing so no first-party code hand-parses a frame or
// re-declares a wire type. This is the "one implementation" rule of PROVENANCE.md patch P1.
pub use codedon_terminald::{endpoint, framing, protocol};

/// Everything that can go wrong between codedon and the terminal daemon.
#[derive(Debug, thiserror::Error)]
pub enum TerminalError {
    /// No daemon endpoint / token could be found, or the daemon refused the connection.
    #[error("terminal daemon unavailable: {0}")]
    DaemonUnavailable(String),
    /// A local I/O error (socket, file, spawn).
    #[error("terminal io error: {0}")]
    Io(#[from] std::io::Error),
    /// The daemon sent something this client cannot interpret.
    #[error("terminal protocol error: {0}")]
    Protocol(String),
    /// The daemon answered `ok:false` to a request.
    #[error("terminal daemon request failed: {0}")]
    Remote(String),
    /// The daemon did not answer within the client's bounded wait.
    #[error("terminal daemon timed out: {0}")]
    Timeout(String),
    /// The request needs a protocol minor newer than the one this daemon negotiated.
    ///
    /// The wording intentionally repeats the daemon's typed error prefix so a caller can match on
    /// either the variant or the string.
    #[error(
        "unsupported_in_protocol_minor: feature={feature} requires minor {required}, negotiated {negotiated}"
    )]
    UnsupportedInMinor {
        /// The closed feature word (`workspace-tag`, `cancel-after-ms`, …).
        feature: String,
        /// The minor the feature arrived in.
        required: u32,
        /// The minor actually negotiated with this daemon.
        negotiated: u32,
    },
    /// A session id is not alive (or was never on this daemon).
    #[error("terminal session not found: {0}")]
    SessionNotFound(String),
    /// The caller supplied an invalid value (dimensions, workspace tag, restore record).
    #[error("invalid terminal request: {0}")]
    Invalid(String),
    /// The agent tool refused to type into a permission/confirmation menu.
    #[error("agent_prompt_blocked: the screen looks like a permission/confirmation menu")]
    AgentPromptBlocked,
}

impl TerminalError {
    /// True when the failure is the typed newer-only-protocol condition.
    #[must_use]
    pub fn is_unsupported_in_minor(&self) -> bool {
        matches!(self, Self::UnsupportedInMinor { .. })
    }

    /// True when there is no usable daemon (the caller should print its fallback line and move to
    /// the in-process PTY).
    #[must_use]
    pub fn is_daemon_unavailable(&self) -> bool {
        matches!(self, Self::DaemonUnavailable(_))
    }
}

/// A convenience alias for the crate's fallible API.
pub type Result<T> = std::result::Result<T, TerminalError>;
