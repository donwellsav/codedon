//! The engine's job composition root (phase B3): the `JobRunner`, its persistence/SSE consumer,
//! the read projections and the startup reconciliation.
//!
//! `codedon-jobs` owns the state machine, the process guard and the log format; it deliberately
//! owns no database, no event bus and no wire types. This module is the seam: every
//! [`RunnerNotice`] it sends is committed Tier-0 to the `jobs` row **before** the `job.phase` frame
//! is published and before the runner's awaitable ack resolves (G-B3-9). That order is what makes
//! a crash recoverable: the durable row is never behind a client's view of it.
//!
//! ## What is read from where
//!
//! * **live** — the runner's in-memory map is authoritative for this run's rows (it is the same
//!   row the consumer persists, so a just-settled job is never one poll behind);
//! * **persisted** — `codedon-storage`'s `jobs`/`job_logs_meta` rows survive a restart; the list
//!   route merges persisted rows with the live map (live wins);
//! * **the log** — a file under `<data>/logs/jobs/<job-id>.log`; the meta row is a coalesced
//!   counter, the file is the truth, so the view reads the file's length and truncation marker.
//!
//! ## Recovery
//!
//! [`JobService::reconcile`] runs once before the engine announces `ready`: every persisted
//! `queued|running` row becomes `interrupted` through [`JobRunner::recover_row`] — the only
//! producer of that phase — with `previous_phase` and the recovery sentence in its result. A
//! settled row is never rewritten. The row commits through the same consumer, so the SSE frame and
//! the row agree even during startup.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use codedon_api::{
    ErrorCode, JobCancelResponse, JobLimitsView, JobListQuery, JobListResponse, JobLogChunk,
    JobLogMetaView, JobLogQuery, JobRetryResponse, JobView,
};
use codedon_jobs::log;
use codedon_jobs::runner::{
    CancelOutcome, JobRow, JobRunner, JobSpec, Retryable, RunnerConfig, RunnerNotice, RunnerStats,
};
use codedon_model::{AbsolutePath, EventType, JobId, JobPhase, Timestamp};
use codedon_storage::{ReadOnly, Write, WriteHandle};
use tokio::sync::mpsc;
use tracing::{debug, warn};

use crate::b3::now;

/// The largest page a list route may return (the contract's 500 bound).
pub const MAX_JOB_PAGE: usize = 500;
/// The default page size (the contract's default).
pub const DEFAULT_JOB_PAGE: usize = 100;
/// The `jobs.payload` key that makes a settled row retryable on the same host: the absolute cwd.
///
/// The wire never carries an absolute cwd (`cwd` is a `workspace:<id>` label) and the stored row
/// deliberately has no cwd column; the payload is engine-internal and holds the one fact a retry
/// needs. Environment **values** are never persisted (architecture §8.4), so a retried job starts
/// with the empty env unless its kind's env is derivable (checks derive their three cargo vars).
pub const RETRY_CWD_KEY: &str = "retry_cwd";

/// What one bounded retention/orphan-log pass did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct JobReapReport {
    /// Settled rows deleted beyond the retention window.
    pub rows_deleted: usize,
    /// Log files removed with those rows.
    pub logs_pruned: usize,
    /// Log files removed because their row was already gone.
    pub orphan_logs: usize,
    /// True when a bound was reached or a single delete failed: work remains for the next pass.
    pub skipped: bool,
}

/// The engine-side job service: one runner plus the projections the `/v1/jobs` routes serve.
pub struct JobService {
    runner: JobRunner,
    core: Arc<codedon_core::Core>,
    data_dir: PathBuf,
    writer: Option<WriteHandle>,
    /// Warm, bounded log readers: the Jobs panel polls `GET /v1/jobs/{id}/log`, and a cold
    /// `File::open` of a ~500 KB log on a Defender-scanned volume is the measured p95 cost of that
    /// route (see `docs/gaps-perf.md`). The cache is behind one mutex because a log read is a
    /// bounded seek/read; it never holds a destination file.
    log_cache: Arc<std::sync::Mutex<log::LogCache>>,
}

impl std::fmt::Debug for JobService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("JobService")
            .field("data_dir", &self.data_dir)
            .finish_non_exhaustive()
    }
}

impl JobService {
    /// Build the runner, spawn the persistence/SSE consumer, and return the service.
    ///
    /// The consumer task is the only writer of `jobs` rows and the only publisher of `job.phase`
    /// and `job.log_meta`; the runner's own awaitable ack is what closes the loop.
    #[must_use]
    pub fn start(core: Arc<codedon_core::Core>, writer: Option<WriteHandle>) -> Arc<Self> {
        let data_dir = PathBuf::from(core.data_dir().as_str());
        let (notices, receiver) = mpsc::unbounded_channel();
        let runner = JobRunner::new(RunnerConfig::default(), data_dir.clone(), notices);
        // The same cache handle serves the routes and the git settle hook (which scrubs a remote
        // job's log of credentials after it settles, then evicts the cached reader).
        let log_cache = Arc::new(std::sync::Mutex::new(log::LogCache::with_default_capacity()));
        tokio::spawn(consume(
            receiver,
            writer.clone(),
            Arc::clone(&core),
            data_dir.clone(),
            Arc::clone(&log_cache),
        ));
        Arc::new(Self {
            runner,
            core,
            data_dir,
            writer,
            log_cache,
        })
    }

    /// The runner (routes that start internal jobs use it directly).
    #[must_use]
    pub fn runner(&self) -> &JobRunner {
        &self.runner
    }

    /// The live counters `/v1/health` reports.
    #[must_use]
    pub fn stats(&self) -> RunnerStats {
        self.runner.stats()
    }

    /// The absolute log path for a job.
    #[must_use]
    pub fn log_path(&self, id: &JobId) -> PathBuf {
        log::log_path(&self.data_dir, id)
    }

    /// Startup reconciliation: persisted `queued|running` rows become `interrupted`.
    ///
    /// Returns the ids that were recovered. Runs before the engine serves, so no client can ever
    /// observe a stale `running` row from the previous run.
    pub async fn reconcile(&self) -> Vec<JobId> {
        let rows = match read_unsettled(&self.core) {
            Ok(rows) => rows,
            Err(error) => {
                warn!(error = %error, "jobs.recovery_read_failed");
                return Vec::new();
            }
        };
        let mut recovered = Vec::new();
        for record in rows {
            let row = row_from_record(&record);
            if let Some(row) = self.runner.recover_row(&row).await {
                recovered.push(row.id);
            }
        }
        if !recovered.is_empty() {
            warn!(count = recovered.len(), "jobs.recovered_as_interrupted");
        }
        recovered
    }

    /// The per-workspace job-row retention (the old product rule: 200 rows × ≤ 500 KB logs).
    pub const RETENTION_ROWS: usize = 200;
    /// The most retained rows one pass deletes (the rest wait for the next startup/idle tick).
    pub const REAP_BATCH: usize = 64;
    /// The most entries one orphan-log scan examines.
    pub const LOG_SCAN_MAX_ENTRIES: usize = 2_048;
    /// The most orphan log files one scan removes.
    pub const LOG_SCAN_MAX_REMOVALS: usize = 200;
    /// The most job ids one orphan scan loads; a full page makes the pass refuse to guess.
    pub const JOB_IDS_SCAN_LIMIT: usize = 10_000;

    /// Bounded retention + orphan-log reaping (startup and the idle sweep).
    ///
    /// Retention deletes the oldest **settled** rows beyond [`Self::RETENTION_ROWS`] per workspace
    /// (a running row counts toward the window but is never deleted by it) together with each
    /// row's log file; the storage write and the file removal are both idempotent. The orphan scan
    /// removes a `logs/jobs/<id>.log` whose row is gone (a crash between row delete and file
    /// delete); it only ever deletes a name that parses as a job id, and refuses entirely when the
    /// id page is full (it cannot then prove any file is orphaned).
    pub async fn reap(&self) -> JobReapReport {
        let mut report = JobReapReport::default();
        let ids = match ReadOnly::open(self.core.data_dir())
            .and_then(|db| db.jobs_over_retention(Self::RETENTION_ROWS, Self::REAP_BATCH))
        {
            Ok(ids) => ids,
            Err(error) => {
                warn!(error = %error, "jobs.retention_read_failed");
                return report;
            }
        };
        if ids.len() >= Self::REAP_BATCH {
            report.skipped = true;
        }
        for id in ids {
            if let Some(writer) = &self.writer
                && let Err(error) = writer.execute(Write::DeleteJob(id.clone())).await
            {
                warn!(code = error.code(), error = %error, "jobs.retention_delete_failed");
                report.skipped = true;
                continue;
            }
            // The runner map outlives the persisted row; forget it too or the live overlay would
            // keep a deleted row in `/v1/jobs` until the process restarts.
            self.runner.forget(&id);
            self.log_cache
                .lock()
                .map(|mut cache| cache.invalidate(&log::log_path(&self.data_dir, &id)))
                .ok();
            match std::fs::remove_file(log::log_path(&self.data_dir, &id)) {
                Ok(()) => report.logs_pruned += 1,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    warn!(job = %id, error = %error, "jobs.retention_log_delete_failed");
                    report.skipped = true;
                }
            }
            report.rows_deleted += 1;
        }
        let (orphans, skipped) = self.prune_orphan_logs();
        report.orphan_logs = orphans;
        report.skipped |= skipped;
        report
    }

    /// Remove log files whose job row is gone, bounded (see [`Self::reap`]).
    fn prune_orphan_logs(&self) -> (usize, bool) {
        let directory = self.data_dir.join("logs").join("jobs");
        if !directory.is_dir() {
            return (0, false);
        }
        let ids = match ReadOnly::open(self.core.data_dir())
            .and_then(|db| db.job_ids(Self::JOB_IDS_SCAN_LIMIT))
        {
            Ok(ids) => ids,
            Err(error) => {
                warn!(error = %error, "jobs.orphan_scan_read_failed");
                return (0, true);
            }
        };
        if ids.len() >= Self::JOB_IDS_SCAN_LIMIT {
            warn!(
                scanned = ids.len(),
                "jobs.orphan_scan_refused: the id page is full"
            );
            return (0, true);
        }
        let known: std::collections::BTreeSet<JobId> = ids.into_iter().collect();
        let Ok(entries) = std::fs::read_dir(&directory) else {
            return (0, true);
        };
        let mut removed = 0usize;
        let mut skipped = false;
        for (examined, entry) in entries.enumerate() {
            if examined >= Self::LOG_SCAN_MAX_ENTRIES {
                skipped = true;
                break;
            }
            let Ok(entry) = entry else {
                skipped = true;
                continue;
            };
            let name = entry.file_name().to_string_lossy().to_string();
            let Some(stem) = name.strip_suffix(".log") else {
                continue;
            };
            let Ok(id) = JobId::parse(stem) else {
                // Not a job log name; never delete something this pass does not understand.
                continue;
            };
            if known.contains(&id) {
                continue;
            }
            if removed >= Self::LOG_SCAN_MAX_REMOVALS {
                skipped = true;
                break;
            }
            match std::fs::remove_file(entry.path()) {
                Ok(()) => removed += 1,
                Err(error) => {
                    warn!(job = %id, error = %error, "jobs.orphan_log_delete_failed");
                    skipped = true;
                }
            }
        }
        (removed, skipped)
    }

    /// `GET /v1/jobs`.
    pub fn list(&self, query: &JobListQuery) -> Result<JobListResponse, ErrorCode> {
        let limit = query
            .limit
            .map_or(DEFAULT_JOB_PAGE, |limit| limit as usize)
            .clamp(1, MAX_JOB_PAGE);
        let status = query
            .status
            .as_deref()
            .filter(|status| !status.is_empty() && *status != "all");
        if let Some(status) = status
            && JobPhase::parse(status).is_err()
        {
            return Err(ErrorCode::InvalidRequest);
        }
        let after = match query.after.as_deref() {
            Some(after) => Some(JobId::parse(after).map_err(|_| ErrorCode::InvalidRequest)?),
            None => None,
        };
        let after_created = match &after {
            Some(after) => Some(read_job(&self.core, after)?.map(|record| record.created_at)),
            None => None,
        };
        let mut rows = read_jobs(&self.core, MAX_JOB_PAGE)?;
        for row in self.runner.live_rows() {
            let record = record_from_row(&row);
            match rows.iter_mut().find(|existing| existing.id == row.id) {
                Some(existing) => {
                    let mut merged = record;
                    if merged.payload.is_none() {
                        merged.payload = existing.payload.clone();
                    }
                    *existing = merged;
                }
                None => rows.push(record),
            }
        }
        rows.sort_by(|left, right| {
            right
                .created_at
                .as_unix_millis()
                .cmp(&left.created_at.as_unix_millis())
                .then_with(|| right.id.as_str().cmp(left.id.as_str()))
        });
        let filtered: Vec<_> = rows
            .into_iter()
            .filter(|record| {
                status.is_none_or(|status| record.phase.as_str() == status)
                    && query.kind.as_deref().is_none_or(|kind| record.kind == kind)
            })
            .filter(|record| match (&after, after_created) {
                (Some(after), Some(Some(after_created))) => {
                    (record.created_at.as_unix_millis(), record.id.as_str())
                        < (after_created.as_unix_millis(), after.as_str())
                }
                _ => true,
            })
            .take(limit + 1)
            .collect();
        let next_after = if filtered.len() > limit {
            filtered
                .get(limit - 1)
                .map(|record| record.id.as_str().to_string())
        } else {
            None
        };
        let jobs = filtered
            .iter()
            .take(limit)
            .map(|record| self.view(record))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(JobListResponse { jobs, next_after })
    }

    /// `GET /v1/jobs/{id}`.
    pub fn get(&self, id: &JobId) -> Result<JobView, ErrorCode> {
        let record = self.require(id)?;
        self.view(&record)
    }

    /// The row a route sees: this run's live copy first, else the persisted one.
    fn row(&self, id: &JobId) -> Result<Option<codedon_storage::JobRecord>, ErrorCode> {
        if let Some(row) = self.runner.row(id) {
            let mut record = record_from_row(&row);
            if record.payload.is_none() {
                record.payload = read_job(&self.core, id)?.and_then(|stored| stored.payload);
            }
            return Ok(Some(record));
        }
        read_job(&self.core, id)
    }

    /// The persisted record by id, or the contract's not-found code.
    pub fn require(&self, id: &JobId) -> Result<codedon_storage::JobRecord, ErrorCode> {
        self.row(id)?.ok_or(ErrorCode::JobNotFound)
    }

    /// The persisted record by id, when it exists (checks and workflow steps use it).
    pub fn record(&self, id: &JobId) -> Result<Option<codedon_storage::JobRecord>, ErrorCode> {
        self.row(id)
    }

    /// The wire view of one row.
    fn view(&self, record: &codedon_storage::JobRecord) -> Result<JobView, ErrorCode> {
        let live = self.runner.row(&record.id);
        let phase = live.as_ref().map_or(record.phase, |row| row.phase);
        let cancel_requested = live
            .as_ref()
            .map_or(record.cancel_requested, |row| row.cancel_requested);
        let (retryable, retry_refusal) = retry_state(record, live.as_ref());
        let log = self.log_meta(&record.id);
        Ok(JobView {
            id: record.id.as_str().to_string(),
            workspace: record.workspace_id.as_ref().map(ToString::to_string),
            kind: record.kind.clone(),
            label: record.label.clone(),
            phase: phase.as_str().to_string(),
            cancel_requested,
            argv: record.argv.clone(),
            argv_redacted: record.argv_redacted,
            cwd: record.cwd_label.clone(),
            env_names: record.env_names.clone(),
            created_at: record.created_at.format(),
            started_at: record.started_at.map(Timestamp::format),
            finished_at: record.finished_at.map(Timestamp::format),
            duration_ms: live
                .as_ref()
                .and_then(JobRow::elapsed_ms)
                .or_else(|| elapsed_ms(record)),
            exit_code: live
                .as_ref()
                .and_then(|row| row.exit_code)
                .or(record.exit_code),
            error: live
                .as_ref()
                .and_then(|row| row.error.clone())
                .or_else(|| record.error.clone()),
            result: live
                .as_ref()
                .and_then(|row| row.result.clone())
                .or_else(|| record.result.clone()),
            retryable,
            retry_refusal,
            retried_from: record
                .retried_from
                .as_ref()
                .map(|id| id.as_str().to_string()),
            log,
            limits: limits_from_result(record.result.as_ref(), live.as_ref()),
        })
    }

    /// The log metadata: the file's true length and truncation marker, not the coalesced counter.
    ///
    /// Reads at most the marker header. The old shape read the whole file for every row of a list
    /// response (up to 500 × 500 KB).
    fn log_meta(&self, id: &JobId) -> JobLogMetaView {
        let path = self.log_path(id);
        let (bytes, truncated) = log::log_meta(&path).unwrap_or((0, false));
        JobLogMetaView {
            path: path.to_string_lossy().to_string(),
            bytes,
            truncated,
        }
    }

    /// `POST /v1/jobs/{id}/cancel`.
    pub async fn cancel(&self, id: &JobId) -> Result<JobCancelResponse, ErrorCode> {
        if self.row(id)?.is_none() {
            return Err(ErrorCode::JobNotFound);
        }
        match self.runner.cancel(id).await {
            CancelOutcome::Accepted => {
                let phase = self
                    .runner
                    .row(id)
                    .map_or(JobPhase::Running, |row| row.phase);
                Ok(JobCancelResponse {
                    job: id.as_str().to_string(),
                    phase: phase.as_str().to_string(),
                    cancel_requested: true,
                })
            }
            CancelOutcome::NotFound | CancelOutcome::AlreadyRequested => {
                Err(ErrorCode::JobNotCancellable)
            }
            CancelOutcome::Settled { .. } => Err(ErrorCode::JobNotCancellable),
        }
    }

    /// `POST /v1/jobs/{id}/retry`: a new job from the stored argv and recorded cwd.
    pub async fn retry(&self, id: &JobId) -> Result<JobRetryResponse, ErrorCode> {
        let record = self.require(id)?;
        let (retryable, refusal) = retry_state(&record, self.runner.row(id).as_ref());
        if !retryable {
            let redacted = refusal
                .as_deref()
                .is_some_and(|reason| reason.contains("redacted"));
            return Err(if redacted {
                ErrorCode::JobArgvRedacted
            } else {
                ErrorCode::JobNotRetryable
            });
        }
        let cwd = record
            .payload
            .as_ref()
            .and_then(|payload| payload.get(RETRY_CWD_KEY))
            .and_then(serde_json::Value::as_str)
            .map(PathBuf::from)
            .ok_or(ErrorCode::JobNotRetryable)?;
        let cwd_label = record
            .cwd_label
            .clone()
            .unwrap_or_else(|| "workspace:local".to_string());
        let mut spec = JobSpec::task(
            record.workspace_id.clone(),
            record.argv.clone(),
            cwd,
            cwd_label,
        )
        .with_kind(record.kind.clone());
        if let Some(label) = &record.label
            && !label.is_empty()
        {
            spec = spec.with_label(label.clone());
        }
        if record.kind == "check" {
            // A check's env is the plan's fixed three cargo variables, never a secret.
            spec = spec.with_env(check_env());
        } else if record.kind == crate::git_jobs::REMOTE_JOB_KIND {
            // A retried network verb keeps the prompt-free, locale-stable environment the original
            // submission used: a retry must never become a credential-prompt path.
            spec = spec.with_env(codedon_core::git::network_env());
        }
        let submitted = self
            .runner
            .submit(&JobSpec {
                retried_from: Some(id.clone()),
                ..spec
            })
            .await
            .map_err(|_| ErrorCode::InvalidRequest)?;
        Ok(JobRetryResponse {
            job: submitted.id.as_str().to_string(),
            retried_from: id.as_str().to_string(),
        })
    }

    /// `GET /v1/jobs/{id}/log`: a bounded tail or a byte-offset chunk.
    ///
    /// The read goes through [`log::LogCache`]: the Jobs panel polls this route at 500 ms while its
    /// log pane is open, and a cold open of a ~500 KB log is the p95 of the route. The cache keeps
    /// the warm handle and reopens only when the log's cap rewrite replaced the file.
    pub fn log_chunk(&self, id: &JobId, query: &JobLogQuery) -> Result<JobLogChunk, ErrorCode> {
        if self.row(id)?.is_none() {
            return Err(ErrorCode::JobNotFound);
        }
        let path = self.log_path(id);
        if !path.exists() {
            return Ok(JobLogChunk {
                data: String::new(),
                next_offset: 0,
                eof: true,
                truncated: false,
                bytes: 0,
                lines: 0,
            });
        }
        let mut cache = self.log_cache.lock().map_err(|_| ErrorCode::Internal)?;
        if let Some(lines) = query.lines {
            let lines = (lines as usize).clamp(1, log::TAIL_MAX_LINES);
            let tail = cache
                .tail_lines(&path, lines)
                .map_err(|_| ErrorCode::Internal)?;
            return Ok(JobLogChunk {
                data: tail.text,
                next_offset: tail.bytes,
                eof: true,
                truncated: tail.truncated,
                bytes: tail.bytes,
                lines: u32::try_from(tail.lines).unwrap_or(u32::MAX),
            });
        }
        let offset = query.offset.unwrap_or(0);
        let max = query
            .max
            .map_or(65_536, |max| max as usize)
            .clamp(1, 262_144);
        let read = cache
            .tail_from(&path, offset, max)
            .map_err(|_| ErrorCode::Internal)?;
        Ok(JobLogChunk {
            lines: u32::try_from(read.data.lines().count()).unwrap_or(u32::MAX),
            data: read.data,
            next_offset: read.next_offset,
            eof: read.eof,
            truncated: read.truncated,
            bytes: read.bytes,
        })
    }

    /// Submit a job the engine built (checks, workflow steps) and record its retry context.
    ///
    /// Returns the submitted row; the retry cwd is written as the row's engine-internal payload,
    /// which is a coalesced write (the phase consumer already committed the row itself).
    pub async fn submit(&self, spec: &JobSpec) -> Result<JobRow, ErrorCode> {
        let cwd = spec.cwd.to_string_lossy().to_string();
        let submitted = self
            .runner
            .submit(spec)
            .await
            .map_err(|_| ErrorCode::InvalidRequest)?;
        if let Some(writer) = &self.writer {
            let mut record = record_from_row(&submitted);
            record.payload = Some(serde_json::json!({ RETRY_CWD_KEY: cwd }));
            if let Err(error) = writer.execute(Write::UpsertJob(record)).await {
                warn!(code = error.code(), error = %error, "jobs.retry_context_failed");
            }
        }
        Ok(submitted)
    }

    /// Cancel every live job (engine shutdown, before the storage flush).
    pub async fn cancel_all(&self) {
        self.runner.cancel_all().await;
    }

    /// Wait for one job to settle (the check completion task and workflow steps).
    pub async fn wait_for(&self, id: &JobId, timeout: std::time::Duration) -> Option<JobRow> {
        self.runner.wait_for(id, timeout).await
    }

    /// The absolute log path of a job (the check parser reads the file).
    #[must_use]
    pub fn log_file(&self, id: &JobId) -> PathBuf {
        self.log_path(id)
    }
}

fn check_env() -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    env.insert("CARGO_TERM_COLOR".to_string(), "never".to_string());
    env.insert("CARGO_TERM_PROGRESS_WHEN".to_string(), "never".to_string());
    env.insert("NO_COLOR".to_string(), "1".to_string());
    env
}

fn elapsed_ms(record: &codedon_storage::JobRecord) -> Option<u64> {
    let started = record.started_at?;
    let finished = record.finished_at.unwrap_or_else(now);
    Some(u64::try_from((finished.as_unix_millis() - started.as_unix_millis()).max(0)).unwrap_or(0))
}

fn limits_from_result(
    result: Option<&serde_json::Value>,
    live: Option<&JobRow>,
) -> Option<JobLimitsView> {
    if let Some(row) = live
        && let Some(limits) = &row.limits
    {
        return Some(JobLimitsView {
            kill_on_close: limits.kill_on_close,
            working_set_bytes: limits.working_set_bytes,
            assignment_race: limits.assignment_race,
            limitations: limits.limitations.clone(),
        });
    }
    let limits = result?.get("limits")?;
    Some(JobLimitsView {
        kill_on_close: limits
            .get("kill_on_close")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        working_set_bytes: limits
            .get("working_set_bytes")
            .and_then(serde_json::Value::as_u64),
        assignment_race: limits
            .get("assignment_race")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        limitations: Vec::new(),
    })
}

/// Whether a stored row may be retried, and the sentence when it may not.
fn retry_state(
    record: &codedon_storage::JobRecord,
    live: Option<&JobRow>,
) -> (bool, Option<String>) {
    if record.argv_redacted {
        return (
            false,
            Some("the stored argv was redacted; retry would need the secret retyped".to_string()),
        );
    }
    if record.kind == "native" || record.kind == "workflow" {
        return (
            false,
            Some("the work is restarted from its own route".to_string()),
        );
    }
    let verdict = match live {
        Some(row) => row.retryable(),
        None => row_from_record(record).retryable(),
    };
    match verdict {
        Retryable::Yes => {
            let has_cwd = record
                .payload
                .as_ref()
                .is_some_and(|payload| payload.get(RETRY_CWD_KEY).is_some());
            if has_cwd {
                (true, None)
            } else {
                // A row from before the retry context existed cannot be restarted on the same
                // cwd; refusing is honest, silently using the root is not.
                (
                    false,
                    Some(
                        "the job's working directory was not recorded; submit it again".to_string(),
                    ),
                )
            }
        }
        Retryable::No { reason, .. } => (false, Some(reason.to_string())),
    }
}

fn read_jobs(
    core: &codedon_core::Core,
    limit: usize,
) -> Result<Vec<codedon_storage::JobRecord>, ErrorCode> {
    ReadOnly::open(core.data_dir())
        .map_err(|_| ErrorCode::Internal)?
        .jobs(limit)
        .map_err(|_| ErrorCode::Internal)
}

fn read_unsettled(
    core: &codedon_core::Core,
) -> Result<Vec<codedon_storage::JobRecord>, codedon_storage::StorageError> {
    ReadOnly::open(core.data_dir())?.jobs_unsettled()
}

fn read_job(
    core: &codedon_core::Core,
    id: &JobId,
) -> Result<Option<codedon_storage::JobRecord>, ErrorCode> {
    ReadOnly::open(core.data_dir())
        .map_err(|_| ErrorCode::Internal)?
        .job(id)
        .map_err(|_| ErrorCode::Internal)
}

/// Map a runner row onto the storage record (`updated_at` is the commit time; payload is empty).
#[must_use]
pub fn record_from_row(row: &JobRow) -> codedon_storage::JobRecord {
    codedon_storage::JobRecord {
        id: row.id.clone(),
        workspace_id: row.workspace.clone(),
        kind: row.kind.clone(),
        phase: row.phase,
        created_at: row.created_at,
        updated_at: now(),
        payload: None,
        label: row.label.clone(),
        started_at: row.started_at,
        finished_at: row.finished_at,
        exit_code: row.exit_code,
        error: row.error.clone(),
        cancel_requested: row.cancel_requested,
        argv: row.argv_redacted.clone(),
        argv_redacted: row.argv_masked,
        cwd_label: Some(row.cwd_label.clone()),
        env_names: row.env_names.clone(),
        result: row.result.clone(),
        retried_from: row.retried_from.clone(),
    }
}

/// Map a persisted record onto the runner's row shape (recovery and retry).
#[must_use]
pub fn row_from_record(record: &codedon_storage::JobRecord) -> JobRow {
    JobRow {
        id: record.id.clone(),
        workspace: record.workspace_id.clone(),
        kind: record.kind.clone(),
        label: record.label.clone(),
        phase: record.phase,
        cancel_requested: record.cancel_requested,
        argv_redacted: record.argv.clone(),
        argv_retryable: !record.argv_redacted,
        argv_masked: record.argv_redacted,
        cwd_label: record.cwd_label.clone().unwrap_or_default(),
        env_names: record.env_names.clone(),
        exit_code: record.exit_code,
        error: record.error.clone(),
        result: record.result.clone(),
        created_at: record.created_at,
        started_at: record.started_at,
        finished_at: record.finished_at,
        retried_from: record.retried_from.clone(),
        limits: None,
    }
}

/// The runner's notice consumer: persist, publish, ack — in that order.
async fn consume(
    mut notices: mpsc::UnboundedReceiver<RunnerNotice>,
    writer: Option<WriteHandle>,
    core: Arc<codedon_core::Core>,
    data_dir: PathBuf,
    log_cache: Arc<std::sync::Mutex<log::LogCache>>,
) {
    while let Some(notice) = notices.recv().await {
        match notice {
            RunnerNotice::Phase { row, previous, ack } => {
                let mut record = record_from_row(&row);
                // The retry context (the absolute cwd) is an engine-internal `payload` field.
                // Every phase transition rewrites the row, so the previous payload is carried
                // forward instead of being erased by the runner's row shape.
                if record.payload.is_none() {
                    record.payload = read_job(&core, &row.id)
                        .ok()
                        .flatten()
                        .and_then(|stored| stored.payload);
                }
                let result = match &writer {
                    Some(writer) => writer
                        .execute(Write::UpsertJob(record))
                        .await
                        .map(|_| ())
                        .map_err(|error| error.to_string()),
                    None => Ok(()),
                };
                if result.is_ok() {
                    publish_phase(&core, &row, previous);
                    // A settled git job is finalized out of band: a remote job's log is scrubbed of
                    // credentials, the typed outcome is audited and a successful ref move publishes
                    // `git.changed` (the SCM panel's refresh signal). Retried git jobs go through
                    // the same hook because it parses the stored argv rather than a live plan.
                    if row.kind == crate::git_jobs::REMOTE_JOB_KIND && row.phase.is_terminal() {
                        let core = Arc::clone(&core);
                        let writer = writer.clone();
                        let data_dir = data_dir.clone();
                        let cache = Arc::clone(&log_cache);
                        let settled = row.clone();
                        tokio::spawn(async move {
                            crate::git_jobs::after_settle(core, writer, data_dir, cache, settled)
                                .await;
                        });
                    }
                }
                let _ = ack.send(result);
            }
            RunnerNotice::LogMeta {
                job,
                bytes,
                truncated,
            } => {
                if let Some(writer) = &writer
                    && let Ok(log_path) =
                        AbsolutePath::parse_host(&log::log_path(&data_dir, &job).to_string_lossy())
                {
                    let record = codedon_storage::JobLogMetaRecord {
                        job_id: job.clone(),
                        log_path,
                        bytes,
                        truncated,
                        updated_at: now(),
                    };
                    let _ = writer.queue(Write::UpsertJobLogMeta(record));
                }
                let payload = codedon_model::JobLogMetaEventPayload {
                    job,
                    bytes,
                    truncated,
                };
                let _ = core.bus().publish_event(
                    EventType::JobLogMeta,
                    None,
                    codedon_model::EventPayload::JobLogMeta(payload),
                );
            }
        }
    }
    debug!("jobs.notice_consumer_stopped");
}

fn publish_phase(core: &codedon_core::Core, row: &JobRow, previous: Option<JobPhase>) {
    let payload = codedon_model::JobPhaseEventPayload {
        job: row.id.clone(),
        workspace: row.workspace.clone(),
        phase: row.phase,
        previous,
        exit_code: row.exit_code,
        cancel_requested: row.cancel_requested,
        message: row.error.clone(),
    };
    let _ = core.bus().publish_event(
        EventType::JobPhase,
        row.workspace.clone(),
        codedon_model::EventPayload::JobPhase(payload),
    );
}

/// The check service's job submission helper: a check's job argv/cwd/label.
#[must_use]
pub fn check_spec(
    workspace: codedon_model::WorkspaceId,
    plan: &codedon_jobs::check::CheckPlan,
    label: &str,
    timeout_s: u64,
) -> JobSpec {
    let mut env = BTreeMap::new();
    for (name, value) in &plan.env {
        env.insert(name.clone(), value.clone());
    }
    JobSpec::task(
        Some(workspace),
        plan.argv.clone(),
        plan.cwd.clone(),
        "workspace:check",
    )
    .with_kind("check")
    .with_label(label)
    .with_env(env)
    .with_timeout(std::time::Duration::from_secs(timeout_s.clamp(1, 600)))
}

/// A path inside the data directory (stages, workflow run dirs).
#[must_use]
pub fn data_path(data_dir: &Path, parts: &[&str]) -> PathBuf {
    let mut path = data_dir.to_path_buf();
    for part in parts {
        path.push(part);
    }
    path
}

#[cfg(test)]
mod tests {
    use super::{JobService, log};
    use codedon_model::{AbsolutePath, JobId, JobPhase, Timestamp};
    use codedon_storage::{ReadOnly, Storage, Write};
    use std::sync::Arc;

    fn settled(id: JobId, created_at: Timestamp) -> codedon_storage::JobRecord {
        codedon_storage::JobRecord {
            id,
            workspace_id: None,
            kind: "task".to_string(),
            phase: JobPhase::Succeeded,
            created_at,
            updated_at: created_at,
            payload: None,
            label: None,
            started_at: Some(created_at),
            finished_at: Some(created_at),
            exit_code: Some(0),
            error: None,
            cancel_requested: false,
            argv: vec!["echo".to_string(), "hello".to_string()],
            argv_redacted: false,
            cwd_label: Some("workspace:test".to_string()),
            env_names: Vec::new(),
            result: None,
            retried_from: None,
        }
    }

    /// Retention keeps 200 rows per workspace and deletes the oldest settled rows with their logs;
    /// a log file whose row is gone is removed as well. Both are bounded and both are asserted.
    #[tokio::test]
    async fn retention_prunes_the_oldest_settled_rows_and_orphan_logs() {
        let temp = tempfile::tempdir().expect("temp");
        let data_dir = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("data dir");
        let storage = Storage::open(&data_dir).expect("storage");
        let writer = storage.writer().clone();
        let core = codedon_core::Core::start(codedon_core::CoreConfig::new(
            data_dir.clone(),
            super::now(),
        ))
        .expect("core");
        let service = JobService::start(Arc::clone(&core), Some(writer.clone()));
        let base = super::now().as_unix_millis();
        let mut created = Vec::new();
        for index in 0..(JobService::RETENTION_ROWS + 5) {
            let id = JobId::mint();
            let stamp = Timestamp::from_unix_millis(base + i64::try_from(index).expect("i64"))
                .expect("stamp");
            writer
                .execute(Write::UpsertJob(settled(id.clone(), stamp)))
                .await
                .expect("job row");
            let path = log::log_path(std::path::Path::new(data_dir.as_str()), &id);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("log dir");
            std::fs::write(&path, format!("line {index}\n")).expect("log");
            created.push(id);
        }
        // A log with no row (a crash between the row delete and the file delete).
        let orphan = JobId::mint();
        let orphan_path = log::log_path(std::path::Path::new(data_dir.as_str()), &orphan);
        std::fs::write(&orphan_path, "orphan\n").expect("orphan log");

        let report = service.reap().await;
        assert_eq!(report.rows_deleted, 5, "{report:?}");
        assert_eq!(report.logs_pruned, 5, "{report:?}");
        assert_eq!(report.orphan_logs, 1, "{report:?}");
        assert!(!report.skipped, "{report:?}");

        let remaining = ReadOnly::open(&data_dir)
            .expect("read")
            .jobs(500)
            .expect("jobs");
        assert_eq!(remaining.len(), JobService::RETENTION_ROWS);
        for (index, id) in created.iter().enumerate() {
            let kept = index >= 5;
            assert_eq!(
                remaining.iter().any(|record| &record.id == id),
                kept,
                "row {index}"
            );
            assert_eq!(
                log::log_path(std::path::Path::new(data_dir.as_str()), id).exists(),
                kept,
                "log {index}"
            );
        }
        assert!(!orphan_path.exists(), "the orphan log is removed");
        // The runner's live map must not resurrect a retained row.
        assert!(service.runner().row(&created[0]).is_none());
    }
}

#[cfg(test)]
mod perf {
    use super::{JobService, log};
    use codedon_api::JobLogQuery;
    use codedon_model::{AbsolutePath, JobId, JobPhase};
    use codedon_storage::{Storage, Write};
    use std::sync::Arc;

    /// A manual perf smoke (not a CI gate) for the warm log-tail route:
    /// `cargo test -p codedond perf_log_route -- --ignored --nocapture`.
    #[tokio::test]
    #[ignore = "perf smoke; run manually with --ignored --nocapture"]
    async fn perf_log_route_cold_vs_warm() {
        let temp = tempfile::tempdir().expect("temp");
        let data_dir = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("data dir");
        let storage = Storage::open(&data_dir).expect("storage");
        let writer = storage.writer().clone();
        let core = codedon_core::Core::start(codedon_core::CoreConfig::new(
            data_dir.clone(),
            super::now(),
        ))
        .expect("core");
        let service = JobService::start(Arc::clone(&core), Some(writer.clone()));
        let id = JobId::mint();
        let stamp = super::now();
        writer
            .execute(Write::UpsertJob(codedon_storage::JobRecord {
                id: id.clone(),
                workspace_id: None,
                kind: "task".to_string(),
                phase: JobPhase::Failed,
                created_at: stamp,
                updated_at: stamp,
                payload: None,
                label: None,
                started_at: Some(stamp),
                finished_at: Some(stamp),
                exit_code: Some(1),
                error: None,
                cancel_requested: false,
                argv: vec!["echo".to_string()],
                argv_redacted: false,
                cwd_label: Some("workspace:test".to_string()),
                env_names: Vec::new(),
                result: None,
                retried_from: None,
            }))
            .await
            .expect("row");
        let mut log =
            log::JobLog::create(std::path::Path::new(data_dir.as_str()), &id).expect("log");
        for index in 0..200_000 {
            log.append(
                log::Stream::Stderr,
                format!("line {index} from the child process\n").as_bytes(),
            )
            .expect("append");
        }
        log.finish().expect("finish");
        let query = JobLogQuery {
            offset: None,
            max: None,
            lines: Some(1_000),
        };
        let started = std::time::Instant::now();
        let first = service.log_chunk(&id, &query).expect("first tail");
        let first_ms = started.elapsed().as_secs_f64() * 1_000.0;
        assert!(first.lines > 0);
        let mut warm = Vec::new();
        for _ in 0..20 {
            let started = std::time::Instant::now();
            let tail = service.log_chunk(&id, &query).expect("tail");
            warm.push(started.elapsed().as_secs_f64() * 1_000.0);
            assert!(tail.lines > 0);
        }
        warm.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
        println!(
            "PERF route log tail {}B: first(cold)={first_ms:.2}ms warm p50={:.2}ms p95={:.2}ms",
            first.bytes,
            warm[warm.len() / 2],
            warm[(warm.len() * 95 / 100).min(warm.len() - 1)]
        );
    }
}
