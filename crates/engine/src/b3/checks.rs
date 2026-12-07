//! The engine's check runner composition root (phase B3): `/v1/checks` over
//! `codedon-jobs::check`.
//!
//! A check is a cargo child with a parser, so it is executed **as a job** (admission, bounded log,
//! tree guard, durability) and the engine owns the completion: when the job settles, the log file
//! (the runner's captured stdout/stderr lines) is reassembled into a [`codedon_jobs::check::CheckCapture`],
//! the `check-result/1` record is built, stored and published as `check.finished`. The 30 s cache
//! key is the workspace/root/kind/package/cwd tuple, exactly as the crate defines it.
//!
//! ## In-flight checks
//!
//! `POST /v1/checks` answers `202` with the check id and job id before the child finishes; the
//! record appears in `GET /v1/checks` when it settles. A client that wants live progress watches
//! the job (`GET /v1/jobs/{id}/log` + `job.phase`). A cache hit re-answers with the cached record's
//! id and the job that produced it (no second child is spawned), which is why the cache is a cache
//! of *records*, not of processes.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use codedon_api::{
    CheckDiagnosticView, CheckListQuery, CheckListResponse, CheckRequest, CheckResultView,
    CheckStartResponse, CheckSummaryView, ErrorCode,
};
use codedon_core::confine::{self, ConfineError};
use codedon_jobs::check::{
    self, CACHE_TTL_S, CHECK_TIMEOUT_S, CacheKey, CheckCache, CheckCapture, CheckKind, CheckPlan,
    CheckResult,
};
use codedon_jobs::log::{self, TRUNCATION_MARKER};
use codedon_model::{EventType, JobId, RootRelativePath, WorkspaceId, WorkspaceRoot};
use codedon_storage::{ReadOnly, Write, WriteHandle};
use tokio::sync::Mutex as AsyncMutex;
use tracing::{debug, warn};

use crate::b3::jobs::check_spec;
use crate::b3::{JobService, now};

/// The most finished check records one list returns (the contract's 100 bound).
pub const MAX_CHECK_PAGE: usize = 100;
/// The pending-check admission cap the `check_limit` code names (the runner itself caps two
/// concurrent cargo children; this bounds the queue the UI can create).
pub const MAX_PENDING_CHECKS: usize = 8;

struct Inflight {
    key: CacheKey,
}

/// The engine-side check service.
pub struct CheckService {
    core: Arc<codedon_core::Core>,
    jobs: Arc<JobService>,
    writer: Option<WriteHandle>,
    cache: Mutex<CheckCache>,
    inflight: AsyncMutex<BTreeMap<String, Inflight>>,
}

impl std::fmt::Debug for CheckService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CheckService")
            .finish_non_exhaustive()
    }
}

impl CheckService {
    /// Build the service (the runner already exists; checks share its admission governor).
    #[must_use]
    pub fn new(
        core: Arc<codedon_core::Core>,
        jobs: Arc<JobService>,
        writer: Option<WriteHandle>,
    ) -> Arc<Self> {
        Arc::new(Self {
            core,
            jobs,
            writer,
            cache: Mutex::new(CheckCache::default()),
            inflight: AsyncMutex::new(BTreeMap::new()),
        })
    }

    /// `POST /v1/checks`: submit the cargo child (or answer from the 30 s cache).
    ///
    /// `request.path` runs the check in a workspace-relative directory (the Projects activity's
    /// **Test** action passes the project's directory); the default is the workspace root, where
    /// [`check::check_cwd`] still finds the first Cargo manifest. The path is confined below the
    /// registered root by `codedon_core::confine`, so `..`, an absolute path and a symlink escape
    /// are typed refusals before anything is spawned; a directory without a `Cargo.toml` answers
    /// `check_not_cargo` (the engine runs Cargo checks only — it never guesses another ecosystem's
    /// test command).
    pub async fn start(
        self: &Arc<Self>,
        request: &CheckRequest,
    ) -> Result<CheckStartResponse, ErrorCode> {
        let workspace = self.workspace(&request.root)?;
        if !workspace.trusted {
            return Err(ErrorCode::WorkspaceNotTrusted);
        }
        let kind = match request.kind.as_deref() {
            None => CheckKind::Check,
            Some(kind) => CheckKind::parse(kind).ok_or(ErrorCode::CheckInvalidKind)?,
        };
        let root = std::path::PathBuf::from(workspace.root.path().as_str());
        let base = match request.path.as_deref() {
            None => root.clone(),
            Some(text) => {
                let relative = RootRelativePath::parse(text).map_err(|_| ErrorCode::InvalidPath)?;
                if relative.is_root() {
                    root.clone()
                } else {
                    confine::resolve_inside(&root, &relative).map_err(confine_code)?
                }
            }
        };
        let cwd = check::check_cwd(&base).ok_or(ErrorCode::CheckNotCargo)?;
        let plan = check::plan(kind, &cwd, request.package.as_deref(), false);
        let key = CacheKey::new(
            workspace.id.as_str(),
            workspace.id.as_str(),
            kind,
            request.package.clone(),
            cwd.clone(),
        );
        if let Some(cached) = self.cached(&key, request.refresh) {
            let job = self
                .stored_record(&cached.id)
                .ok()
                .and_then(|record| record.and_then(|record| record.job_id));
            if let Some(job) = job {
                return Ok(CheckStartResponse {
                    check: cached.id,
                    job: job.as_str().to_string(),
                });
            }
        }
        {
            let inflight = self.inflight.lock().await;
            if inflight.len() >= MAX_PENDING_CHECKS {
                return Err(ErrorCode::CheckLimit);
            }
        }
        let timeout_s = request
            .timeout_s
            .unwrap_or(CHECK_TIMEOUT_S)
            .clamp(1, CHECK_TIMEOUT_S);
        let check_id = format!("check-{}", uuid::Uuid::now_v7());
        let label = match request.path.as_deref() {
            Some(path) => format!(
                "cargo {} ({}/{})",
                kind.as_str(),
                workspace.name,
                path.trim_matches('/')
            ),
            None => format!("cargo {} ({})", kind.as_str(), workspace.name),
        };
        let spec = check_spec(workspace.id.clone(), &plan, &label, timeout_s);
        let job = self.jobs.submit(&spec).await?;
        self.inflight
            .lock()
            .await
            .insert(check_id.clone(), Inflight { key });
        {
            let service = Arc::clone(self);
            let check_id = check_id.clone();
            let job_id = job.id.clone();
            let workspace_id = workspace.id.clone();
            let root_clone = root.clone();
            let root_label = format!("workspace:{}", workspace.id);
            tokio::spawn(async move {
                service
                    .complete(
                        check_id,
                        job_id,
                        workspace_id,
                        root_clone,
                        root_label,
                        plan,
                        timeout_s,
                    )
                    .await;
            });
        }
        Ok(CheckStartResponse {
            check: check_id,
            job: job.id.as_str().to_string(),
        })
    }

    /// `GET /v1/checks`.
    pub fn list(&self, query: &CheckListQuery) -> Result<CheckListResponse, ErrorCode> {
        let limit = query
            .limit
            .map_or(MAX_CHECK_PAGE, |limit| limit as usize)
            .clamp(1, MAX_CHECK_PAGE);
        let filter = query.root.as_deref().map(|root| {
            if root.starts_with("workspace:") {
                root.to_string()
            } else {
                format!("workspace:{root}")
            }
        });
        let records = ReadOnly::open(self.core.data_dir())
            .map_err(|_| ErrorCode::Internal)?
            .checks(filter.as_deref(), limit)
            .map_err(|_| ErrorCode::Internal)?;
        let checks = records
            .iter()
            .map(view_of_record)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(CheckListResponse { checks })
    }

    /// The job ids behind failed/error check records (the attention list uses these to suppress a
    /// duplicate job row: one failed check is one needs-you item).
    pub fn failed_job_ids(&self) -> Result<BTreeSet<String>, ErrorCode> {
        let records = ReadOnly::open(self.core.data_dir())
            .map_err(|_| ErrorCode::Internal)?
            .checks(None, 100)
            .map_err(|_| ErrorCode::Internal)?;
        Ok(records
            .into_iter()
            .filter(|record| record.status != "pass")
            .filter_map(|record| record.job_id.map(|job| job.as_str().to_string()))
            .collect())
    }

    /// `GET /v1/checks/{id}`.
    pub fn get(&self, id: &str) -> Result<CheckResultView, ErrorCode> {
        let record = self.stored_record(id)?.ok_or(ErrorCode::CheckNotFound)?;
        view_of_record(&record)
    }

    fn stored_record(&self, id: &str) -> Result<Option<codedon_storage::CheckRecord>, ErrorCode> {
        ReadOnly::open(self.core.data_dir())
            .map_err(|_| ErrorCode::Internal)?
            .check(id)
            .map_err(|_| ErrorCode::Internal)
    }

    fn cached(&self, key: &CacheKey, refresh: bool) -> Option<CheckResult> {
        self.cache
            .lock()
            .ok()
            .and_then(|mut cache| cache.get(key, refresh))
    }

    fn workspace(&self, root: &str) -> Result<codedon_model::Workspace, ErrorCode> {
        let id = WorkspaceId::parse(root).map_err(|_| ErrorCode::InvalidRequest)?;
        self.core
            .workspace(&id)
            .map_err(|_| ErrorCode::WorkspaceNotFound)
    }

    /// The completion task: settle the job, parse the log, store and publish the record.
    #[allow(clippy::too_many_arguments)]
    async fn complete(
        self: Arc<Self>,
        check_id: String,
        job_id: JobId,
        workspace: WorkspaceId,
        root: std::path::PathBuf,
        root_label: String,
        plan: CheckPlan,
        timeout_s: u64,
    ) {
        let wait = Duration::from_secs(timeout_s + 30);
        let Some(row) = self.jobs.wait_for(&job_id, wait).await else {
            warn!(
                check = %check_id,
                job = %job_id,
                "checks.completion_wait_expired"
            );
            self.inflight.lock().await.remove(&check_id);
            return;
        };
        let log_path = self.jobs.log_file(&job_id);
        let log_path_clone = log_path.clone();
        let capture = match tokio::task::spawn_blocking(move || {
            std::fs::read_to_string(&log_path_clone).unwrap_or_default()
        })
        .await
        {
            Ok(text) => capture_from_log(&text, row.exit_code, row.elapsed_ms().unwrap_or(0)),
            Err(error) => {
                warn!(error = %error, "checks.log_join_failed");
                CheckCapture {
                    stdout: String::new(),
                    stderr: String::new(),
                    exit_code: row.exit_code,
                    truncated: false,
                    duration_ms: row.elapsed_ms().unwrap_or(0),
                }
            }
        };
        let result = check::assemble(check_id.clone(), &plan, &root, &capture, false, now());
        debug!(
            check = %check_id,
            status = %result.status,
            errors = result.summary.errors,
            warnings = result.summary.warnings,
            "checks.finished"
        );
        let record = codedon_storage::CheckRecord {
            id: result.id.clone(),
            workspace_id: Some(workspace),
            job_id: Some(job_id.clone()),
            root_label,
            kind: result.kind.as_str().to_string(),
            status: result.status.clone(),
            errors: result.summary.errors,
            warnings: result.summary.warnings,
            cached: result.cached,
            duration_ms: result.duration_ms,
            result: serde_json::to_value(&result).unwrap_or(serde_json::Value::Null),
            created_at: result.finished_at,
        };
        let workspace_id = record.workspace_id.clone();
        if let Some(writer) = &self.writer
            && let Err(error) = writer.execute(Write::UpsertCheck(record)).await
        {
            warn!(code = error.code(), error = %error, "checks.record_write_failed");
        }
        let payload = codedon_model::CheckEventPayload {
            check: result.id.clone(),
            job: Some(job_id.clone()),
            status: result.status.clone(),
            errors: result.summary.errors,
            warnings: result.summary.warnings,
            cached: result.cached,
        };
        let _ = self.core.bus().publish_event(
            EventType::CheckFinished,
            workspace_id,
            codedon_model::EventPayload::Check(payload),
        );
        // The cache key was recorded when the check started; a missing entry means the process
        // raced with shutdown, and the record above is already durable.
        if let Some(inflight) = self.inflight.lock().await.remove(&check_id)
            && let Ok(mut cache) = self.cache.lock()
        {
            cache.insert(inflight.key, result);
        }
    }

    /// Run one check to completion and return its record (a workflow `check` step's executor).
    ///
    /// Unlike `POST /v1/checks` this awaits the child, so it is bounded by the step's timeout and
    /// never populates the 30 s cache (a workflow step is an event, not a cacheable query).
    pub async fn run_inline(
        &self,
        workspace: WorkspaceId,
        plan: &CheckPlan,
        root: &std::path::Path,
        timeout: Duration,
    ) -> Result<CheckResult, ErrorCode> {
        let timeout_s = timeout.as_secs().clamp(1, CHECK_TIMEOUT_S);
        let spec = check_spec(
            workspace.clone(),
            plan,
            &format!("cargo {} (workflow step)", plan.kind.as_str()),
            timeout_s,
        );
        let job = self.jobs.submit(&spec).await?;
        let Some(row) = self
            .jobs
            .wait_for(&job.id, timeout + Duration::from_secs(20))
            .await
        else {
            let _ = self.jobs.cancel(&job.id).await;
            return Err(ErrorCode::CheckLimit);
        };
        let log_path = self.jobs.log_file(&job.id);
        let text = tokio::task::spawn_blocking(move || {
            std::fs::read_to_string(&log_path).unwrap_or_default()
        })
        .await
        .map_err(|_| ErrorCode::Internal)?;
        let capture = capture_from_log(&text, row.exit_code, row.elapsed_ms().unwrap_or(0));
        let id = format!("check-{}", uuid::Uuid::now_v7());
        Ok(check::assemble(id, plan, root, &capture, false, now()))
    }

    /// The cache TTL (the UI shows "cached for 30 s" without duplicating the number).
    #[must_use]
    pub fn cache_ttl_s(&self) -> u64 {
        u64::from(CACHE_TTL_SECONDS)
    }
}

const CACHE_TTL_SECONDS: u32 = CACHE_TTL_S as u32;

/// Reassemble a job log into the parser's capture: strip the stream prefixes, split by stream.
fn capture_from_log(text: &str, exit_code: Option<i32>, duration_ms: u64) -> CheckCapture {
    let mut stdout = String::with_capacity(text.len());
    let mut stderr = String::new();
    let prefix_out = log::Stream::Stdout.prefix();
    let prefix_err = log::Stream::Stderr.prefix();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix(prefix_out) {
            stdout.push_str(rest);
            stdout.push('\n');
        } else if let Some(rest) = line.strip_prefix(prefix_err) {
            stderr.push_str(rest);
            stderr.push('\n');
        }
        // The truncation marker and unrelated engine lines are not parser input.
    }
    CheckCapture {
        stdout,
        stderr,
        exit_code,
        truncated: text.starts_with(TRUNCATION_MARKER),
        duration_ms,
    }
}

fn view_of_record(record: &codedon_storage::CheckRecord) -> Result<CheckResultView, ErrorCode> {
    let result: CheckResult =
        serde_json::from_value(record.result.clone()).map_err(|_| ErrorCode::Internal)?;
    Ok(CheckResultView {
        schema: result.schema,
        id: result.id,
        kind: result.kind.as_str().to_string(),
        status: result.status,
        exit_code: result.exit_code,
        duration_ms: result.duration_ms,
        diagnostics: result
            .diagnostics
            .into_iter()
            .map(|diagnostic| CheckDiagnosticView {
                path: diagnostic.path,
                line: diagnostic.line,
                column: diagnostic.column,
                end_line: diagnostic.end_line,
                end_column: diagnostic.end_column,
                level: diagnostic.level,
                message: diagnostic.message,
                code: diagnostic.code,
            })
            .collect(),
        summary: CheckSummaryView {
            errors: result.summary.errors,
            warnings: result.summary.warnings,
            ran: result.summary.ran,
        },
        output_sha256: result.output_sha256,
        output_tail: result.output_tail,
        truncated: result.truncated,
        timeout_s: result.timeout_s,
        cached: result.cached,
        command_args: result.command_args,
        cwd: result.cwd_root_relative,
        finished_at: result.finished_at.format(),
    })
}

/// The root a check request names (a workspace root), as the model type.
#[must_use]
pub fn root_of(workspace: &codedon_model::Workspace) -> WorkspaceRoot {
    workspace.root.clone()
}

/// Map a confinement refusal onto the closed wire vocabulary.
///
/// The check path is text the caller supplied under a registered, trusted workspace; a malformed,
/// absolute or escaping path is a 4xx with a stable code, never a silently different cwd.
fn confine_code(error: ConfineError) -> ErrorCode {
    match error {
        ConfineError::Absolute { .. }
        | ConfineError::Traversal { .. }
        | ConfineError::Malformed { .. }
        | ConfineError::ForbiddenDirectory { .. } => ErrorCode::InvalidPath,
        ConfineError::EscapesRoot { .. } | ConfineError::Symlink { .. } => {
            ErrorCode::PathEscapesRoot
        }
        // A check never reads content, so these variants are unreachable here; mapping them keeps
        // the match total without inventing a code.
        ConfineError::Secret { .. } => ErrorCode::FileSecretRefused,
        ConfineError::Binary { .. } => ErrorCode::FileBinary,
        ConfineError::TooLarge { .. } => ErrorCode::FileTooLarge,
    }
}
