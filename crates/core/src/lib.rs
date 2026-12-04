//! # codedon-core
//!
//! The engine's domain layer (§3.3): **workspace registry**, **confined filesystem boundary**,
//! **filesystem watcher**, **event bus with a replayable ring**, and the (step 5b) argv-only git
//! helper and job runner. It sits below the engine and above the vocabulary crate:
//!
//! ```text
//! codedond (engine)  ──►  codedon-core  ──►  codedon-model
//!        │
//!        └──────────────►  codedon-storage
//! ```
//!
//! ## The model-only edge is load-bearing
//!
//! `codedon-core` depends on `codedon-model` **only** (architecture §3.2 rule 2 and
//! `tools/check_dag.py`). In particular:
//!
//! - it never names `codedon-api` types: the engine maps [`CoreError`] to the wire's `ErrorCode` in
//!   one place, and renders SSE from the model/`ApiEvent` types;
//! - it never names `codedon-storage` types: the registry emits [`registry::RegistryCommand`]s and
//!   the engine (the only crate allowed to depend on the data layer, and already
//!   `codedond → codedon-storage`) persists them through the step-4 write-behind.
//!
//! This is the composition-root seam research §10.3 chose over a `core → storage` edge: ~40 lines on
//! each side, no SQL-owning types in core's public API, and the DAG gate's guarantee stays intact.
//!
//! ## What lives here (scaffold step 5)
//!
//! | module | contents |
//! | --- | --- |
//! | [`registry`] | workspace registrations, trust, marker file, volume-sensitive root identity, limits, forbidden roots, `RegistryCommand` |
//! | [`boundary`] | the confined filesystem: canonical containment, symlink/junction refusal, VCS/secret policy, caps, atomic writes, SHA-256 |
//! | [`ignore`] | the `ignore`-based walker and the shared per-path matcher (gitignore semantics) |
//! | [`watch`] | one `notify` supervisor for all roots: debounce, rename stitching, lazy bounded `FileIdCache`, rescan/overflow gaps |
//! | [`event`] | the event bus: a bounded ring of `Event`/`Gap` frames, broadcast fan-out, `Last-Event-ID` replay and gap classification |
//! | [`secret`] | the hand-rolled secret classifier and its policy matrix |
//! | [`rename`] | pure swap-safe bulk-rename planning (ported from rustyfiles, MIT) |
//! | [`git`] | the argv-only git reader/writer behind the SCM panel (status/diff/hunks/log/branches and the four mutations), phase B8.1 |
//! | [`digest`], [`fs_path`], [`error`] | SHA-256 streaming, the OS path boundary, `CoreError` |
//!
//! ## The security property, stated once
//!
//! Every leaf access canonicalises the parent and containment-checks it against the canonical root;
//! a symlink/junction leaf is refused for reads and mutations; VCS internals and `.codedon/` are
//! refused everywhere; writes are atomic and capped at 1 MiB. See [`boundary`] for the matrix and
//! `docs/scaffold-step5-evidence.md` for the gate evidence.
//!
//! ## Runtime model
//!
//! The registry, boundary and event ring are synchronous and cheap; the engine calls them from
//! `spawn_blocking` (filesystem syscalls) or directly (registry/list). Only the watcher runs in the
//! background: [`Core::start`] spawns its pump task on the current tokio runtime, so core is
//! constructed inside `codedond serve` after storage is open.

#![forbid(missing_docs)]

pub mod boundary;
pub mod confine;
pub mod digest;
pub mod error;
pub mod event;
pub mod fs_path;
pub mod git;
pub mod ignore;
pub mod process;
pub mod registry;
pub mod rename;
pub mod secret;
pub mod secrets;
pub mod stage;
pub mod watch;

mod core;

pub use boundary::{DocumentBytes, FileStamp, WindowRead, WorkspaceFs};
pub use core::{Core, CoreConfig, CoreLimits, CoreStats};
pub use error::{CoreError, ForbiddenReason, LimitKind};
pub use event::{EventBus, Frame, ReplayOutcome, RingStats, Subscription};
pub use registry::{
    RegistryCommand, RegistryMutation, WorkspaceRecord, WorkspaceTrustRecord, WorkspaceView,
};
pub use stage::{
    APPLY_JOURNAL_FILE, APPLY_JOURNAL_MAX_BYTES, APPLY_JOURNAL_SCHEMA, ApplyJournal,
    ApplyJournalRow, ApplyOutcome, ApplyPhase, ApplyRecovery, ApplyRecoveryKind, CopyMode,
    JournalAction, ProbeReport, ProbeRow, Stage, StageCapabilities, StageError, StageKind,
    StageLimits, StageManifest, StageStatus, apply_journal_path, apply_stage, apply_temporary_name,
    changed_paths, create_stage, diff, discard_stage, journalled_stage_ids, load_stage, probe,
    read_apply_journal, reconcile_stage, recover_apply, stage_dir, write_apply_journal,
};
pub use watch::{WatcherStats, WatcherStatus};

/// The semantic version of this crate, as compiled.
#[must_use]
pub fn crate_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    #[test]
    fn crate_version_is_not_empty() {
        assert!(!super::crate_version().is_empty());
    }
}
