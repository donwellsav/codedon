//! # codedon-jobs
//!
//! Durable jobs, workflow runs/gates and check runs (phase B3 of [`docs/PARITY.md`]).
//!
//! ## Why this crate exists
//!
//! The step-10 engine shipped the job *vocabulary* and the `jobs` table, no runner; it shipped a
//! staged *copy* with a naive apply and a probe that hard-coded three rows. B3 is the phase that
//! makes those surfaces honest: a job that survives a restart and says `interrupted`, a workflow
//! run whose gate is durable engine state, a check whose diagnostics are parsed from cargo's own
//! JSON, and a staged workspace whose apply cannot silently overwrite a changed root.
//!
//! The crate owns the machines and the pure pieces. The engine (`codedond`) owns the SQLite rows,
//! the SSE events and the routes; it supplies [`runner::JobSink`], [`workflow::WorkflowHost`] and
//! [`check::CheckHost`] implementations. The crate deliberately **does not**:
//!
//! * run a shell: every child is an argv list (a `.cmd`/`.bat` program is wrapped
//!   `COMSPEC /c` with the argv kept a list, the step-10 rule);
//! * claim limits it did not apply: `win32job 2.1.0` exposes kill-on-close and a working-set cap
//!   only, so process-count/job-memory/CPU limits are `record`ed, never `limited`;
//! * retry automatically: a failed `command` step may have side effects, so a resume is allowed
//!   only for steps the definition marks `"resume":"safe"`, and there is no circuit breaker.
//!
//! ## Modules
//!
//! | module | contents |
//! | --- | --- |
//! | [`redact`] | argv/userinfo/assignment redaction with a stable rule id (no secret in SQLite) |
//! | [`log`] | the 500 KB capped job log with a truncation marker and a bounded tail reader |
//! | [`process`] | argv-only spawn + the per-job tree guard (Windows Job Object / Unix process group) |
//! | [`runner`] | the durable job state machine, admission governor, cancel/retry/recovery |
//! | [`check`] | the cargo `check`/`test`/`clippy` plans, rustc/libtest parsers and `check-result/1` |
//! | [`workflow`] | `workflow/2` definitions, validated DAG, templates, run/gate machine, receipt |
//!
//! [`docs/PARITY.md`]: https://github.com/codedon/codedon/blob/main/docs/PARITY.md

#![forbid(missing_docs)]

pub mod check;
pub mod log;
pub mod process;
pub mod redact;
pub mod runner;
pub mod tasks;
pub mod workflow;

/// The semantic version of this crate, as compiled.
#[must_use]
pub fn crate_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// The current UTC time as the model's wire timestamp (the crate's one clock).
#[must_use]
pub fn now() -> codedon_model::Timestamp {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    codedon_model::Timestamp::from_unix_millis(i64::try_from(millis).unwrap_or(0)).unwrap_or_else(
        |_| codedon_model::Timestamp::from_unix_millis(0).expect("the Unix epoch is a timestamp"),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn crate_version_is_not_empty() {
        assert!(!super::crate_version().is_empty());
    }
}
