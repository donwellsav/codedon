//! Phase B3's composition root: durable jobs, checks, workflow runs and staged workspaces.
//!
//! The four services in this module are the seam between the pure B3 crates and the engine:
//!
//! | service | crate | what the engine owns |
//! | --- | --- | --- |
//! | [`JobService`] | `codedon-jobs::runner` | Tier-0 `jobs` rows, `job.phase`/`job.log_meta` SSE, startup `interrupted` recovery |
//! | [`checks::CheckService`] | `codedon-jobs::check` | cargo child as a job, `check-result/1` records, `check.finished`, the 30 s cache |
//! | [`workflows`] | `codedon-jobs::workflow` | the `NextAction` driver, run/step/gate rows, `workflow.*` SSE, the receipt file |
//! | [`workflow_evidence`] | `codedon-jobs::workflow` + `crate::receipts` | a run's executed steps as bounded, digest-bearing B2 `workflow` evidence for `receipt.seal` |
//! | [`stages`] | `codedon-core::stage` | `stage.json` index rows, the measured probe cache, `stage.changed`, apply/discard, apply-journal crash reconciliation (startup and next open) |
//!
//! Startup order matters: the job runner must exist before the check service (checks are jobs),
//! and both before the workflow service (workflow steps are jobs and checks). Reconciliation runs
//! after all four exist and before the engine announces `ready`, so no client observes a stale
//! `running` row from the previous process.

pub mod checks;
pub mod jobs;
pub mod stages;
pub mod workflow_evidence;
pub mod workflows;

use std::sync::Arc;

pub use checks::CheckService;
pub use jobs::JobService;
pub use stages::StageService;
pub use workflows::{WorkflowRefusal, WorkflowService};

use codedon_model::Timestamp;
use codedon_storage::WriteHandle;

/// The current UTC time as the model's wire timestamp (the engine's one B3 clock).
#[must_use]
pub fn now() -> Timestamp {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    Timestamp::from_unix_millis(i64::try_from(millis).unwrap_or(0))
        .unwrap_or_else(|_| Timestamp::from_unix_millis(0).expect("the Unix epoch is a timestamp"))
}

/// The four B3 services, held by [`crate::http::AppState`].
pub struct B3Runtime {
    /// Durable jobs (the runner and its projections).
    pub jobs: Arc<JobService>,
    /// Check runs (cargo children + `check-result/1`).
    pub checks: Arc<CheckService>,
    /// Workflow definitions, runs, gates and receipts.
    pub workflows: Arc<WorkflowService>,
    /// Staged workspaces and the measured probe.
    pub stages: Arc<StageService>,
}

impl std::fmt::Debug for B3Runtime {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("B3Runtime").finish_non_exhaustive()
    }
}

impl B3Runtime {
    /// Build the four services and spawn the job consumer.
    ///
    /// The receipt store and the library runtime are **phase-B1/B2 stores the workflow executor
    /// uses** (`receipt.seal`, `library.verify` route steps): they are passed in, never constructed
    /// here, so one store is shared with the `/v1/receipts` and `/v1/library` routes.
    #[must_use]
    pub fn start(
        core: Arc<codedon_core::Core>,
        writer: Option<WriteHandle>,
        receipts: Arc<crate::receipts::ReceiptStore>,
        #[cfg(feature = "library")] library: Option<Arc<crate::library::LibraryRuntime>>,
    ) -> Arc<Self> {
        let jobs = JobService::start(Arc::clone(&core), writer.clone());
        let checks = CheckService::new(Arc::clone(&core), Arc::clone(&jobs), writer.clone());
        let workflows = WorkflowService::new(
            Arc::clone(&core),
            writer.clone(),
            Arc::clone(&jobs),
            Arc::clone(&checks),
            receipts,
            #[cfg(feature = "library")]
            library,
        );
        let stages = StageService::new(Arc::clone(&core), writer);
        Arc::new(Self {
            jobs,
            checks,
            workflows,
            stages,
        })
    }

    /// Startup reconciliation: jobs `queued|running` and workflow runs that were active become
    /// `interrupted` before the engine serves, and a stage left mid-apply by a crash is rolled
    /// forward (or back) from its durable apply journal.
    pub async fn reconcile(&self) {
        let recovered = self.jobs.reconcile().await;
        if !recovered.is_empty() {
            tracing::warn!(jobs = recovered.len(), "b3.jobs_reconciled");
        }
        self.workflows.reconcile().await;
        let stages = self.stages.reconcile().await;
        if !stages.recovered.is_empty() || !stages.failures.is_empty() || stages.skipped > 0 {
            tracing::warn!(
                recovered = stages.recovered.len(),
                failed = stages.failures.len(),
                skipped = stages.skipped,
                "b3.stage_apply_reconcile"
            );
        }
    }

    /// Bounded maintenance: job-row retention + orphan log files, then orphan stage trees/rows.
    ///
    /// Runs once at startup (with `stage_grace` zero: no create can be in flight before the
    /// listener serves) and once per idle tick (with the stage grace window, so a create concurrent
    /// with the sweep is never reaped). Every part is bounded; a bound that is reached only leaves
    /// work for the next tick.
    pub async fn reap(&self, stage_grace: std::time::Duration) {
        let jobs = self.jobs.reap().await;
        if jobs.rows_deleted > 0 || jobs.orphan_logs > 0 {
            tracing::info!(
                rows = jobs.rows_deleted,
                logs = jobs.logs_pruned,
                orphan_logs = jobs.orphan_logs,
                skipped = jobs.skipped,
                "b3.job_retention"
            );
        } else if jobs.skipped {
            tracing::debug!("b3.job_retention_bounded");
        }
        match self.stages.reap_orphans(stage_grace).await {
            Ok(report) => {
                if !report.orphan_dirs.is_empty() || !report.missing_trees.is_empty() {
                    tracing::warn!(
                        removed = report.orphan_dirs.len(),
                        missing_rows = report.missing_trees.len(),
                        young = report.young_dirs.len(),
                        skipped = report.skipped,
                        "b3.stage_orphans_reaped"
                    );
                }
            }
            Err(error) => tracing::warn!(error = ?error, "b3.stage_reap_failed"),
        }
    }

    /// Cancel every live job and settle every active run on shutdown (before the storage flush).
    pub async fn shutdown(&self) {
        self.jobs.cancel_all().await;
    }
}
