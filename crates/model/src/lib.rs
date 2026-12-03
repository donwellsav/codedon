//! # codedon-model
//!
//! The vocabulary crate (§3.2 rule 1): typed ids, path algebra, workspace/file/diff types and
//! the event/receipt vocabulary, with **no IO, no formatting and no product policy**. Every
//! other first-party crate may depend on it; it depends on no other workspace crate, ever.
//! Its third-party dependencies are exactly `serde`, `serde_json`, `thiserror` and `uuid`.
//!
//! ## What lives here
//!
//! | module | contents |
//! | --- | --- |
//! | [`id`] | typed, prefixed UUID ids (`ws-`, `sess-`, `rcpt_`, `job-`, `evt_`) |
//! | [`time`] | [`time::Timestamp`], canonical RFC 3339 UTC milliseconds |
//! | [`path`] | [`path::AbsolutePath`], [`path::RootRelativePath`], [`path::FileUri`] and symlink-aware confinement |
//! | [`file`] | [`file::FileEntry`], [`file::FileKind`], [`file::FileMeta`], [`file::FileDigest`] |
//! | [`diff`] | [`diff::FileDiff`], [`diff::Hunk`], [`diff::DiffLine`] |
//! | [`workspace`] | [`workspace::Workspace`], [`workspace::WorkspaceRoot`] |
//! | [`event`] | [`event::EventEnvelope`] and the typed payload family |
//! | [`receipt`] | receipt *references* only — verdict derivation is `codedon-receipt` |
//! | [`job`] | the job phase vocabulary |
//!
//! ## Purity rules this crate is held to (checked by review and by the DAG gate)
//!
//! - No `std::fs`, no `std::net`, no clock (`std::time::SystemTime`) — a timestamp is a value
//!   the caller supplies; a path resolution is a trait the caller implements.
//! - No formatting of user data beyond `Display`/serde; the crate does not decide what a
//!   workspace name looks like (that is `codedon-core` policy).
//! - `unsafe_code = "forbid"` from `[workspace.lints]`.
//!
//! ## The name for a "session"
//!
//! [`id::SessionId`] covers both agent sessions and terminal sessions; `sess-` is the shared
//! prefix so a log line is unambiguous when it carries only an id, and the owning crate
//! (`codedon-agents` / `codedon-terminal`) decides which it is.

#![forbid(missing_docs)]

pub mod agent;
pub mod diff;
pub mod event;
pub mod file;
pub mod id;
pub mod job;
pub mod path;
pub mod receipt;
pub mod time;
pub mod workspace;

pub use agent::{
    AgentPolicy, AgentSessionState, QueuePhase, QueueState, SandboxTier, TurnStopReason,
};
pub use diff::{DiffLine, DiffLineKind, FileDiff, Hunk};
pub use event::{
    AgentEventPayload, CheckEventPayload, DapBreakpointEntryPayload,
    DapBreakpointsChangedEventPayload, DapContinuedEventPayload, DapExitedEventPayload,
    DapOutputEventPayload, DapStoppedEventPayload, DapTerminalEventPayload,
    DapTerminatedEventPayload, DapThreadSummary, DapThreadsChangedEventPayload, EventEnvelope,
    EventError, EventFamily, EventPayload, EventType, FileEventPayload, GapReason,
    GitChangedEventPayload, IndexEventPayload, JobEventPayload, JobLogMetaEventPayload,
    JobPhaseEventPayload, LspEventPayload, LspWireDiagnostic, LspWirePosition, LspWireRange,
    SseGap, StageEventPayload, ToolConsentEventPayload, ToolStatusEventPayload,
    WorkflowGateEventPayload, WorkflowRunEventPayload, WorkspaceEventPayload,
};
pub use file::{DigestError, FileDigest, FileEntry, FileKind, FileKindError, FileMeta};
pub use id::{
    BUFFER_ID_PREFIX, BufferId, DAP_SESSION_ID_PREFIX, DapSessionId, EVENT_ID_PREFIX, EventId,
    IdError, JOB_ID_PREFIX, JobId, RECEIPT_ID_PREFIX, ReceiptId, SESSION_ID_PREFIX, SessionId,
    TERM_SESSION_ID_LEN, TERM_SESSION_ID_PREFIX, TermSessionId, WORKSPACE_ID_PREFIX, WorkspaceId,
};
pub use job::{JobPhase, JobPhaseError};
pub use path::{
    AbsolutePath, FileUri, MAX_PATH_TEXT, PathError, PathResolver, PathStyle, RootRelativePath,
    confine_read, confine_write, host_style,
};
pub use receipt::{ReceiptRef, ReceiptVerdict};
pub use time::{Timestamp, TimestampError};
pub use workspace::{Workspace, WorkspaceRoot};

/// The semantic version of this crate, as compiled.
#[must_use]
pub fn crate_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::{WORKSPACE_ID_PREFIX, crate_version};

    #[test]
    fn workspace_ids_use_the_documented_prefix() {
        assert_eq!(WORKSPACE_ID_PREFIX, "ws-");
    }

    #[test]
    fn crate_version_is_not_empty() {
        assert!(!crate_version().is_empty());
    }
}
