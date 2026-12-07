//! The engine's workspace services: one index per open workspace and one language-server pool per
//! workspace, with the wire projection helpers.
//!
//! This is the composition root's half of step 8: `codedon-index` and `codedon-lsp` are libraries
//! that know nothing about HTTP, and this module turns their typed results into the `/v1` shapes.
//! The services own the async plumbing the libraries deliberately do not: `spawn_blocking` for the
//! index (SQLite + tree-sitter are blocking), the LSP manager's `tokio` tasks for diagnostics, and
//! the event-bus publications (`index.*`, `lsp.diagnostics`).

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use codedon_api::{
    ContentSearchHit, ContentSearchRequest, ContentSearchResponse, DapCreateRequest,
    DapSessionView, ErrorCode, IndexLimitView, IndexStatusResponse, LspCodeLensCommandView,
    LspCodeLensView, LspCodeLensesRequest, LspCodeLensesResponse, LspConfigDetectRequest,
    LspConfigImportRequest, LspConfigImportResponse, LspConfigResponse, LspConfigServerView,
    LspConfigUpdateRequest, LspDebugLensOutcomeView, LspDebugLensPlanView,
    LspDebugLensStartRequest, LspDebugLensStartResponse, LspDebugLensStatusResponse,
    LspDidChangeRequest, LspDidCloseRequest, LspDidOpenRequest, LspEditApplyRequest,
    LspEditApplyResponse, LspEditPlanView, LspEditPreviewRequest, LspExecuteCommandRequest,
    LspExecuteCommandResponse, LspImportSkipView, LspInlayHintView, LspInlayHintsRequest,
    LspInlayHintsResponse, LspPlannedFileView, LspPosition, LspPullDiagnosticView,
    LspPullDiagnosticsRequest, LspPullDiagnosticsResponse, LspRange, LspRefusedFileView,
    LspRequest, LspRequestResponse, LspRestartResponse, LspSemanticTokenView,
    LspSemanticTokensRequest, LspSemanticTokensResponse, LspServerEntryView, LspServersResponse,
    LspWorkspaceConfigView, LspWorkspaceSymbolView, LspWorkspaceSymbolsRequest,
    LspWorkspaceSymbolsResponse, PathCandidate, PathSearchQuery, PathSearchResponse, SearchSnippet,
    SymbolSearchHit, SymbolSearchQuery, SymbolSearchResponse,
};
use codedon_core::Core;
use codedon_jobs::runner::JobSpec;
use codedon_lsp::client::file_uri_to_path;
use codedon_lsp::{
    EditPlan, EditPlans, InlayHintEditLookup, LspClient, LspConfig, LspError, LspPool,
    PoolDiagnostics, REGISTRY, ServerEntry, apply_semantic_token_edits, code_lens_resolve_params,
    code_lenses_from_value, command_is_mutating, debug_plan,
    decode_semantic_token_data_with_legend, encode_semantic_tokens, inlay_hint_edits_at,
    inlay_hints_from_value, is_client_runnable_command, is_debug_command, is_runnable_command,
    pull_diagnostics_from_value, resolved_code_lens_from_value, runnable_plan,
    semantic_token_reply_from_value, workspace_symbols_from_value,
};
use codedon_model::{EventType, JobId, JobPhase, RootRelativePath, WorkspaceId};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// A service failure, still typed (the HTTP layer owns the envelope).
#[derive(Debug, thiserror::Error)]
pub enum ServiceError {
    /// Core refused (unknown workspace, untrusted workspace, fs boundary, …).
    #[error(transparent)]
    Core(#[from] codedon_core::CoreError),
    /// The index failed or refused.
    #[error(transparent)]
    Index(#[from] codedon_index::IndexError),
    /// The language server failed or refused.
    #[error(transparent)]
    Lsp(#[from] LspError),
    /// The debugger service refused a code-lens debug launch (no adapter, no session slot, …).
    #[error(transparent)]
    Dap(#[from] crate::dap::DapServiceError),
    /// The search query was rejected.
    #[error(transparent)]
    Query(#[from] codedon_index::QueryError),
    /// The workspace must be trusted before a server may run project code (research E90).
    #[error("the workspace is not trusted; language servers are not started for untrusted folders")]
    WorkspaceNotTrusted,
    /// The workspace-scope LSP configuration is unreadable or has an unsupported shape.
    #[error("the workspace LSP configuration is not usable: {reason}")]
    LspConfigInvalid {
        /// The reason.
        reason: String,
    },
    /// A plan/workspace mismatch.
    #[error("the edit plan belongs to another workspace")]
    PlanWorkspaceMismatch,
    /// The LSP configuration could not be persisted.
    #[error("the LSP configuration could not be saved: {reason}")]
    Persistence {
        /// The OS error.
        reason: String,
    },
}

impl ServiceError {
    /// The wire code.
    #[must_use]
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::Core(_) => ErrorCode::Internal,
            Self::Index(error) => index_code(error),
            Self::Lsp(error) => lsp_code(error),
            Self::Dap(error) => error.code(),
            Self::Query(error) => match error {
                codedon_index::QueryError::UnknownMode(_) => ErrorCode::SearchQueryInvalid,
                _ => ErrorCode::SearchQueryInvalid,
            },
            Self::WorkspaceNotTrusted => ErrorCode::WorkspaceNotTrusted,
            Self::PlanWorkspaceMismatch => ErrorCode::LspEditPlanExpired,
            Self::LspConfigInvalid { .. } => ErrorCode::InvalidRequest,
            Self::Persistence { .. } => ErrorCode::Internal,
        }
    }

    /// A response body for the envelope (details include ids/reasons, never content).
    #[must_use]
    pub fn message(&self) -> String {
        self.to_string()
    }

    /// Code-specific details.
    #[must_use]
    pub fn details(&self) -> BTreeMap<String, Value> {
        let mut details = BTreeMap::new();
        match self {
            Self::Lsp(LspError::Timeout { method, elapsed_ms }) => {
                details.insert("method".to_string(), json!(method));
                details.insert("elapsed_ms".to_string(), json!(elapsed_ms));
            }
            Self::Lsp(LspError::EditStale { path }) => {
                details.insert("path".to_string(), json!(path));
            }
            Self::Lsp(LspError::EditTargetRefused { path, reason }) => {
                details.insert("path".to_string(), json!(path));
                details.insert("reason".to_string(), json!(reason));
            }
            Self::Lsp(LspError::CapabilityMissing { method }) => {
                details.insert("method".to_string(), json!(method));
            }
            Self::Lsp(LspError::CommandRefused { command, reason }) => {
                details.insert("command".to_string(), json!(command));
                details.insert("reason".to_string(), json!(reason));
            }
            Self::Lsp(LspError::ServerNotFound { id }) => {
                details.insert("server".to_string(), json!(id));
            }
            Self::Lsp(LspError::ConfirmationRequired { command }) => {
                details.insert("command".to_string(), json!(command));
            }
            Self::Dap(error) => {
                // The DAP error carries the adapter id / reason in its message; the debug-lens
                // refusal is the same typed shape the Debug dock reports.
                details.insert("reason".to_string(), json!(error.to_string()));
            }
            Self::LspConfigInvalid { reason } => {
                details.insert("reason".to_string(), json!(reason));
            }
            Self::Index(codedon_index::IndexError::Limit { kind }) => {
                details.insert("limit".to_string(), json!(kind));
            }
            Self::Index(codedon_index::IndexError::Core(error)) => {
                details.insert("core_code".to_string(), json!(error.code()));
            }
            Self::Core(error) => {
                details.insert("core_code".to_string(), json!(error.code()));
            }
            _ => {}
        }
        details
    }
}

fn index_code(error: &codedon_index::IndexError) -> ErrorCode {
    match error {
        codedon_index::IndexError::NotReady => ErrorCode::IndexNotReady,
        codedon_index::IndexError::Limit { .. } => ErrorCode::IndexLimit,
        codedon_index::IndexError::InvalidQuery(_) => ErrorCode::SearchQueryInvalid,
        codedon_index::IndexError::Core(core) => match core {
            codedon_core::CoreError::WorkspaceNotTrusted { .. } => ErrorCode::WorkspaceNotTrusted,
            codedon_core::CoreError::UnknownWorkspace { .. } => ErrorCode::WorkspaceNotFound,
            _ => ErrorCode::Internal,
        },
        _ => ErrorCode::Internal,
    }
}

fn lsp_code(error: &LspError) -> ErrorCode {
    match error {
        LspError::ServerNotFound { .. } | LspError::ServerDisabled { .. } => {
            ErrorCode::LspServerNotFound
        }
        LspError::Spawn { .. } | LspError::Framing { .. } | LspError::ServerExited { .. } => {
            ErrorCode::LspServerFailed
        }
        LspError::Timeout { .. } => ErrorCode::LspTimeout,
        LspError::Cancelled => ErrorCode::LspCancelled,
        LspError::CapabilityMissing { .. } => ErrorCode::LspCapabilityMissing,
        LspError::CommandRefused { .. } => ErrorCode::LspCapabilityMissing,
        LspError::EditStale { .. } => ErrorCode::LspEditStale,
        LspError::EditTargetRefused { .. } => ErrorCode::LspEditTargetRefused,
        LspError::PlanExpired { .. } | LspError::PlanConsumed { .. } => {
            ErrorCode::LspEditPlanExpired
        }
        LspError::ConfirmationRequired { .. } => ErrorCode::LspConfirmationRequired,
        LspError::Rpc { .. } => ErrorCode::LspServerFailed,
        LspError::PositionEncoding { .. } | LspError::InvalidInitialize { .. } => {
            ErrorCode::LspServerFailed
        }
        LspError::Document(_) | LspError::Core(_) | LspError::Io { .. } => ErrorCode::Internal,
    }
}

// ── index service ────────────────────────────────────────────────────────────────────────────

impl std::fmt::Debug for IndexService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("IndexService")
            .field(
                "entries",
                &self.entries.lock().map(|map| map.len()).unwrap_or(0),
            )
            .finish()
    }
}

struct IndexEntry {
    indexer: Arc<codedon_index::Indexer>,
    building: Arc<AtomicBool>,
}

/// One index per workspace, opened lazily and built in the background.
pub struct IndexService {
    core: Arc<Core>,
    entries: Mutex<HashMap<WorkspaceId, Arc<IndexEntry>>>,
}

impl IndexService {
    /// Build the service over the engine's core.
    #[must_use]
    pub fn new(core: Arc<Core>) -> Arc<Self> {
        Arc::new(Self {
            core,
            entries: Mutex::new(HashMap::new()),
        })
    }

    fn entry(&self, workspace: &WorkspaceId) -> Result<Arc<IndexEntry>, ServiceError> {
        {
            let entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(entry) = entries.get(workspace) {
                return Ok(Arc::clone(entry));
            }
        }
        let summary = self.core.workspace(workspace)?;
        let case_insensitive =
            codedon_core::registry::probe_volume(summary.root.path()).case_insensitive;
        let indexer = codedon_index::Indexer::open(
            summary.root.path(),
            codedon_index::IndexerConfig {
                case_insensitive,
                ..codedon_index::IndexerConfig::default()
            },
        )?;
        let entry = Arc::new(IndexEntry {
            indexer,
            building: Arc::new(AtomicBool::new(false)),
        });
        self.entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(workspace.clone(), Arc::clone(&entry));
        // A cold index starts building immediately; the status reports `building`, never an empty
        // result pretending the workspace has no matches.
        if !entry
            .indexer
            .status()
            .map(|status| status.state == codedon_index::IndexState::Ready)
            .unwrap_or(false)
        {
            self.spawn_build(workspace.clone(), Arc::clone(&entry));
        }
        Ok(entry)
    }

    fn spawn_build(&self, workspace: WorkspaceId, entry: Arc<IndexEntry>) {
        if entry.building.swap(true, Ordering::SeqCst) {
            return;
        }
        let core = Arc::clone(&self.core);
        let indexer = Arc::clone(&entry.indexer);
        let building = Arc::clone(&entry.building);
        let (progress_tx, mut progress_rx) = tokio::sync::mpsc::unbounded_channel();
        let blocking = tokio::task::spawn_blocking(move || {
            indexer.build_with_progress(move |progress| {
                let _ = progress_tx.send(progress);
            })
        });
        tokio::spawn(async move {
            let started = Instant::now();
            while let Some(progress) = progress_rx.recv().await {
                // Coarse progress: every batch (the indexer's batch is 256 files).
                let _ = core.bus().publish_payload(
                    EventType::IndexProgress,
                    Some(workspace.clone()),
                    json!({
                        "workspace": workspace.as_str(),
                        "state": "building",
                        "files_indexed": progress.files_indexed,
                        "files_total": progress.files_total,
                    }),
                );
            }
            let outcome = blocking.await;
            let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            building.store(false, Ordering::SeqCst);
            match outcome {
                Ok(Ok(codedon_index::BuildOutcome::Cancelled { files_indexed })) => {
                    let _ = core.bus().publish_payload(
                        EventType::IndexRebuilt,
                        Some(workspace.clone()),
                        json!({
                            "workspace": workspace.as_str(),
                            "state": "degraded",
                            "files_indexed": files_indexed,
                            "detail": "cancelled",
                        }),
                    );
                }
                Ok(Ok(codedon_index::BuildOutcome::Limited { files_indexed })) => {
                    let _ = core.bus().publish_payload(
                        EventType::IndexLimit,
                        Some(workspace.clone()),
                        json!({
                            "workspace": workspace.as_str(),
                            "state": "limit",
                            "files_indexed": files_indexed,
                            "detail": "index_limit",
                        }),
                    );
                }
                Ok(Ok(codedon_index::BuildOutcome::Complete {
                    files_indexed,
                    skipped,
                })) => {
                    let _ = core.bus().publish_payload(
                        EventType::IndexReady,
                        Some(workspace.clone()),
                        json!({
                            "workspace": workspace.as_str(),
                            "state": "ready",
                            "files_indexed": files_indexed,
                            "elapsed_ms": elapsed_ms,
                            "detail": format!("skipped={skipped}"),
                        }),
                    );
                }
                Ok(Err(error)) => {
                    tracing::warn!(code = error.code(), error = %error, "index.build_failed");
                    let _ = core.bus().publish_payload(
                        EventType::IndexRebuilt,
                        Some(workspace.clone()),
                        json!({
                            "workspace": workspace.as_str(),
                            "state": "degraded",
                            "detail": error.code(),
                        }),
                    );
                }
                Err(join_error) => {
                    tracing::warn!(error = %join_error, "index.build_join_failed");
                }
            }
        });
    }

    /// `GET /v1/index/status`.
    pub async fn status(
        &self,
        workspace: &WorkspaceId,
    ) -> Result<IndexStatusResponse, ServiceError> {
        let entry = self.entry(workspace)?;
        let indexer = Arc::clone(&entry.indexer);
        let workspace = workspace.clone();
        let status = tokio::task::spawn_blocking(move || indexer.status())
            .await
            .map_err(|error| codedon_index::IndexError::Unavailable(error.to_string()))??;
        Ok(IndexStatusResponse {
            workspace,
            state: status.state.as_str().to_string(),
            files_indexed: status.files_indexed,
            files_total: status.files_total,
            bytes_indexed: status.bytes_indexed,
            built_at: status
                .built_at_ms
                .and_then(|millis| codedon_model::Timestamp::from_unix_millis(millis).ok()),
            analyzer_version: status.analyzer_version,
            limits: IndexLimitView {
                max_files: status.limits.max_files,
                max_file_bytes: status.limits.max_file_bytes,
                max_total_bytes: status.limits.max_total_bytes,
            },
        })
    }

    /// `POST /v1/index/rebuild`: idempotent, returns whether a build was already running.
    pub async fn rebuild(&self, workspace: &WorkspaceId) -> Result<(String, bool), ServiceError> {
        let entry = self.entry(workspace)?;
        let coalesced = entry.building.load(Ordering::SeqCst);
        if !coalesced {
            self.spawn_build(workspace.clone(), Arc::clone(&entry));
        }
        Ok(("building".to_string(), coalesced))
    }

    /// Wait until no build is running (tests and the rebuild route's completion observation).
    pub async fn wait_idle(&self, workspace: &WorkspaceId, timeout: std::time::Duration) -> bool {
        let Ok(entry) = self.entry(workspace) else {
            return false;
        };
        let deadline = Instant::now() + timeout;
        while entry.building.load(Ordering::SeqCst) {
            if Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        true
    }

    /// `POST /v1/search/content`.
    pub async fn content_search(
        &self,
        workspace: &WorkspaceId,
        request: &ContentSearchRequest,
    ) -> Result<ContentSearchResponse, ServiceError> {
        let entry = self.entry(workspace)?;
        let status = {
            let indexer = Arc::clone(&entry.indexer);
            tokio::task::spawn_blocking(move || indexer.status())
                .await
                .map_err(|error| codedon_index::IndexError::Unavailable(error.to_string()))??
        };
        let regex_mode = request.regex == Some(true);
        // The regex fallback is a bounded walk over real files, so it does not need a built FTS
        // index; FTS mode still reports `index_not_ready` honestly.
        if status.state == codedon_index::IndexState::Cold && !regex_mode {
            return Err(ServiceError::Index(codedon_index::IndexError::NotReady));
        }
        let mut spec = codedon_index::QuerySpec::new(vec![request.query.clone()]);
        if let Some(mode) = &request.mode {
            spec = spec.with_mode(codedon_index::SearchMode::parse(mode)?);
        }
        if let Some(langs) = &request.langs {
            spec = spec.with_langs(langs.clone());
        }
        if let Some(glob) = &request.path_glob {
            spec = spec.with_path_glob(Some(glob.clone()));
        }
        if let Some(glob) = &request.exclude_glob {
            spec = spec.with_exclude_glob(Some(glob.clone()));
        }
        if let Some(context_lines) = request.context_lines {
            spec = spec.with_context_lines(context_lines);
        }
        if let Some(case_sensitive) = request.case_sensitive {
            spec = spec.with_case_sensitive(case_sensitive);
        }
        if let Some(limit) = request.limit_files {
            spec = spec.with_limit(limit);
        }
        let spec = spec.normalized()?;
        let indexer = Arc::clone(&entry.indexer);
        let pattern = request.query.clone();
        let started = Instant::now();
        let result = tokio::task::spawn_blocking(move || {
            if regex_mode {
                indexer.search_content_regex(&pattern, &spec)
            } else {
                indexer.search_content(&spec)
            }
        })
        .await
        .map_err(|error| codedon_index::IndexError::Unavailable(error.to_string()))??;
        let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        Ok(ContentSearchResponse {
            hits: result
                .hits
                .into_iter()
                .map(|hit| ContentSearchHit {
                    path: hit.path,
                    lang: hit.lang,
                    score: hit.score,
                    matches: hit.matches,
                    snippets: hit
                        .snippets
                        .into_iter()
                        .map(|snippet| SearchSnippet {
                            line: snippet.line,
                            column_utf16: snippet.column_utf16,
                            ranges: snippet.ranges,
                            preview: snippet.preview,
                            context_before: snippet.context_before,
                            context_after: snippet.context_after,
                        })
                        .collect(),
                })
                .collect(),
            truncated: result.truncated,
            total_hits: result.total_hits,
            duration_ms,
        })
    }

    /// `GET /v1/search/symbols`.
    pub async fn symbol_search(
        &self,
        query: &SymbolSearchQuery,
    ) -> Result<SymbolSearchResponse, ServiceError> {
        let entry = self.entry(&query.workspace)?;
        let mut kinds = Vec::new();
        if let Some(text) = &query.kinds {
            for kind in text.split(',') {
                if let Some(kind) = codedon_index::SymbolKind::parse_kind(kind.trim()) {
                    kinds.push(kind);
                } else {
                    return Err(ServiceError::Query(codedon_index::QueryError::UnknownMode(
                        kind.trim().to_string(),
                    )));
                }
            }
        }
        let spec = codedon_index::QuerySpec::new(vec![query.q.clone()])
            .with_prefix(true)
            .with_limit(query.limit.unwrap_or(50))
            .normalized()?;
        let indexer = Arc::clone(&entry.indexer);
        let started = Instant::now();
        let result = tokio::task::spawn_blocking(move || {
            indexer.search_symbols(&spec, &codedon_index::SymbolQuery { kinds })
        })
        .await
        .map_err(|error| codedon_index::IndexError::Unavailable(error.to_string()))??;
        let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        Ok(SymbolSearchResponse {
            hits: result
                .hits
                .into_iter()
                .map(|hit| SymbolSearchHit {
                    path: hit.path,
                    name: hit.name,
                    kind: hit.kind.as_str().to_string(),
                    container: hit.container,
                    line: hit.line,
                })
                .collect(),
            truncated: result.truncated,
            duration_ms,
        })
    }

    /// `GET /v1/search/paths` (candidates only: the UI ranks them, research E88).
    pub async fn path_search(
        &self,
        query: &PathSearchQuery,
    ) -> Result<PathSearchResponse, ServiceError> {
        let entry = self.entry(&query.workspace)?;
        let mut spec = codedon_index::QuerySpec::new(vec![query.q.clone()])
            .with_limit(query.limit.unwrap_or(200));
        if let Some(glob) = &query.exclude_glob {
            spec = spec.with_exclude_glob(Some(glob.clone()));
        }
        let spec = spec.normalized()?;
        let indexer = Arc::clone(&entry.indexer);
        let result = tokio::task::spawn_blocking(move || indexer.search_paths(&spec))
            .await
            .map_err(|error| codedon_index::IndexError::Unavailable(error.to_string()))??;
        Ok(PathSearchResponse {
            candidates: result
                .hits
                .into_iter()
                .map(|hit| PathCandidate {
                    path: hit.path,
                    lang: hit.lang,
                })
                .collect(),
            truncated: result.truncated,
        })
    }
}

// ── lsp service ─────────────────────────────────────────────────────────────────────────────

/// The bounded set of started Debug-lens jobs this engine run maps to a DAP session.
///
/// A `debug_lens` job is a durable B3 build (`cargo … --message-format=json`); when it settles the
/// engine maps the job's bounded log back to the one compiled artifact and starts the DAP session
/// (schema revision 44). The mapping is deliberately in memory: a DAP session cannot outlive the
/// engine process either, so a restart reports `debug_lens_session_lost` from the durable job row
/// instead of pretending a session exists. Entries are bounded FIFO; the job rows themselves are
/// retained/pruned by the B3 service.
const DEBUG_LENS_JOBS_MAX: usize = 64;

/// How long the mapper waits for a job to leave `queued|running` before giving up honestly.
///
/// The cargo build itself is bounded by [`crate::debug_lens::DEBUG_BUILD_TIMEOUT`]; this outer
/// bound only covers time spent queued behind other jobs. The mapper polls the public job view
/// every [`DEBUG_LENS_POLL`], never the runner's 10 ms settle loop.
const DEBUG_LENS_WAIT_MAX: Duration = Duration::from_secs(4 * 60 * 60);
/// How often the mapper reads `GET /v1/jobs/{id}`'s projection while the job runs.
const DEBUG_LENS_POLL: Duration = Duration::from_millis(500);

/// Everything the mapper needs to turn a settled build log into a DAP launch.
#[derive(Debug, Clone)]
struct DebugLensBuild {
    /// The owning workspace.
    workspace: WorkspaceId,
    /// The workspace root (the build cwd, the DAP `cwd` and the containment root).
    root: std::path::PathBuf,
    /// True for a test/bench runnable: only cargo's test-profile artifact is debuggable.
    wants_test: bool,
    /// The adapter detected at start (`codelldb` or `lldb-dap`).
    adapter: String,
    /// The runnable label (the DAP launch name).
    label: String,
    /// The runnable's bounded debuggee arguments.
    executable_args: Vec<String>,
    /// The runnable's allow-listed environment.
    environment: BTreeMap<String, String>,
}

/// What the engine has decided about one started Debug-lens job.
#[derive(Debug, Clone)]
enum DebugLensOutcome {
    /// The build is queued/running (or just settled and the mapper is resolving it).
    Pending,
    /// The build succeeded and a real DAP session was started (at most once).
    Started(Box<DapSessionView>),
    /// The build succeeded but no debuggee/session could be produced; `refusal` is the typed token.
    Refused {
        /// The stable token (`debug_target_unresolved`, `dap_adapter_not_found`, …).
        refusal: String,
        /// The engine's sentence.
        message: String,
    },
    /// The build job itself failed (`debug_build_failed` / `debug_build_timeout`).
    Failed {
        /// The stable token.
        refusal: String,
        /// The engine's sentence.
        message: String,
    },
    /// The user cancelled the build; no session was started.
    Cancelled,
    /// The engine stopped before the job settled; no session was started.
    Interrupted,
}

/// One mapped Debug-lens job: the plan it was started with and the mapper's decision.
#[derive(Debug)]
struct DebugLensJobState {
    /// The wire plan (echoed by the status route).
    plan: LspDebugLensPlanView,
    /// The mapping outcome.
    outcome: DebugLensOutcome,
}

/// The bounded, in-memory map of Debug-lens jobs (see [`DEBUG_LENS_JOBS_MAX`]).
#[derive(Debug, Default)]
struct DebugLensJobs {
    /// The states, keyed by job id.
    states: HashMap<JobId, DebugLensJobState>,
    /// Insertion order, for the FIFO bound.
    order: VecDeque<JobId>,
}

impl DebugLensJobs {
    /// Insert a started job, evicting a settled mapping first and the oldest live one only when
    /// every entry is still pending (64 concurrent debug builds is already the product's DAP cap).
    fn insert(&mut self, job: JobId, state: DebugLensJobState) {
        if self.states.insert(job.clone(), state).is_none() {
            self.order.push_back(job);
        }
        while self.states.len() > DEBUG_LENS_JOBS_MAX {
            let settled = self.order.iter().position(|id| {
                self.states
                    .get(id)
                    .is_some_and(|state| !matches!(state.outcome, DebugLensOutcome::Pending))
            });
            let victim = match settled {
                Some(index) => self.order.remove(index),
                None => self.order.pop_front(),
            };
            let Some(victim) = victim else {
                break;
            };
            self.states.remove(&victim);
        }
    }

    /// One job's state, if this run still maps it.
    fn get(&self, job: &JobId) -> Option<&DebugLensJobState> {
        self.states.get(job)
    }

    /// Record the mapper's decision (a no-op when the entry was evicted meanwhile).
    fn set_outcome(&mut self, job: &JobId, outcome: DebugLensOutcome) {
        if let Some(state) = self.states.get_mut(job) {
            state.outcome = outcome;
        }
    }
}

/// The wire projection of one outcome (the status route's body).
fn debug_lens_outcome_view(outcome: &DebugLensOutcome) -> LspDebugLensOutcomeView {
    match outcome {
        DebugLensOutcome::Pending => LspDebugLensOutcomeView {
            state: "pending".to_string(),
            session: None,
            refusal: None,
            message: None,
        },
        DebugLensOutcome::Started(session) => LspDebugLensOutcomeView {
            state: "started".to_string(),
            session: Some((**session).clone()),
            refusal: None,
            message: None,
        },
        DebugLensOutcome::Refused { refusal, message } => LspDebugLensOutcomeView {
            state: "refused".to_string(),
            session: None,
            refusal: Some(refusal.clone()),
            message: Some(message.clone()),
        },
        DebugLensOutcome::Failed { refusal, message } => LspDebugLensOutcomeView {
            state: "failed".to_string(),
            session: None,
            refusal: Some(refusal.clone()),
            message: Some(message.clone()),
        },
        DebugLensOutcome::Cancelled => LspDebugLensOutcomeView {
            state: "cancelled".to_string(),
            session: None,
            refusal: None,
            message: Some(
                "the debug build was cancelled; no debug session was started".to_string(),
            ),
        },
        DebugLensOutcome::Interrupted => LspDebugLensOutcomeView {
            state: "interrupted".to_string(),
            session: None,
            refusal: None,
            message: Some(
                "the engine stopped before the debug build settled; no debug session was started"
                    .to_string(),
            ),
        },
    }
}

/// The engine's sentence for an artifact-resolution refusal.
fn debug_target_message(refusal: crate::debug_lens::DebugTargetRefusal) -> String {
    match refusal {
        crate::debug_lens::DebugTargetRefusal::NoArtifact => {
            "the cargo build reported no executable artifact to debug".to_string()
        }
        crate::debug_lens::DebugTargetRefusal::Ambiguous { candidates } => format!(
            "the cargo build reported {candidates} executable artifacts; a debug launch needs \
             exactly one"
        ),
        crate::debug_lens::DebugTargetRefusal::OutputTruncated => {
            "the build's bounded job log was truncated, so the compiled artifact set cannot be \
             proven; narrow the runnable and retry"
                .to_string()
        }
    }
}

/// One workspace's language servers, document-sync bookkeeping and edit plans.
pub struct LspService {
    core: Arc<Core>,
    /// The persisted **user** layer (`<data>/lsp.json`) — what the config route owns by default.
    configured: Mutex<PersistedLspConfig>,
    /// The per-workspace layer cache (`<root>/.codedon/lsp.json`), loaded on first use.
    workspace_layers: Mutex<HashMap<WorkspaceId, WorkspaceConfigLayer>>,
    /// The test-only server override (`CODEDON_TEST_LSP_SERVER`), reapplied after every rebuild so
    /// a config edit in a test does not lose the fake server. Never set by the product.
    test_override: Option<codedon_lsp::ServerOverride>,
    /// The engine data directory (the persistence root the constructor does not receive).
    data_dir: std::path::PathBuf,
    pools: Mutex<HashMap<WorkspaceId, Arc<LspPool>>>,
    documents: Mutex<HashMap<(WorkspaceId, RootRelativePath), (String, i64)>>,
    /// Schema revision 26: the last full semantic-token data per document plus its `resultId`, so a
    /// delta-capable server can answer a one-edit splice instead of recomputing the document. A
    /// stale id is dropped and the request falls back to `full`; the map is never consulted across a
    /// server restart (the restart paths clear it).
    semantic_cache: Mutex<HashMap<(WorkspaceId, RootRelativePath), SemanticTokenCache>>,
    plans: EditPlans,
    /// The durable job runner: a known safe code-lens runnable becomes a real codedon job (cargo
    /// test/run/…), never a fire-and-forget child of the engine or a server-owned spawn.
    jobs: Arc<crate::b3::jobs::JobService>,
    /// The debugger service: a debug lens's bounded build is followed by a real DAP launch through
    /// this service (same detection/session/event path as the Debug dock).
    dap: Arc<crate::dap::DapService>,
    /// Schema revision 44: the started Debug-lens build jobs this engine run maps to a DAP session.
    /// Bounded FIFO (see [`DEBUG_LENS_JOBS_MAX`]); the DAP session is started at most once per job.
    debug_jobs: Arc<Mutex<DebugLensJobs>>,
}

/// The cached semantic-token state used for `full/delta` requests (schema revision 26).
#[derive(Debug, Clone)]
struct SemanticTokenCache {
    /// The `resultId` the server sent with the data this cache holds.
    result_id: Option<String>,
    /// The flat five-`u32`-per-token data array, exactly as the server sent it.
    data: Vec<u32>,
    /// The language whose server produced it (a document can move servers after a config change).
    language: String,
}

impl std::fmt::Debug for LspService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("LspService").finish_non_exhaustive()
    }
}

impl LspService {
    /// Build the service. A test launch can point the registry at the fake server through
    /// `CODEDON_TEST_LSP_SERVER` / `CODEDON_TEST_LSP_ARGS` (the same rule as the other test hooks:
    /// never used by the product, documented in the evidence).
    #[must_use]
    pub fn new(
        core: Arc<Core>,
        jobs: Arc<crate::b3::jobs::JobService>,
        dap: Arc<crate::dap::DapService>,
    ) -> Arc<Self> {
        let data_dir = std::path::PathBuf::from(core.data_dir().as_str());
        let configured = PersistedLspConfig::load(&data_dir);
        let mut test_override = None;
        if let Ok(server) = std::env::var("CODEDON_TEST_LSP_SERVER") {
            let args = std::env::var("CODEDON_TEST_LSP_ARGS").unwrap_or_default();
            test_override = Some(codedon_lsp::ServerOverride {
                path: Some(std::path::PathBuf::from(server)),
                args: args.split_whitespace().map(str::to_string).collect(),
                ..codedon_lsp::ServerOverride::default()
            });
        }
        let service = Arc::new(Self {
            core,
            configured: Mutex::new(configured),
            workspace_layers: Mutex::new(HashMap::new()),
            test_override,
            data_dir,
            pools: Mutex::new(HashMap::new()),
            documents: Mutex::new(HashMap::new()),
            semantic_cache: Mutex::new(HashMap::new()),
            plans: EditPlans::new(),
            jobs,
            dap,
            debug_jobs: Arc::new(Mutex::new(DebugLensJobs::default())),
        });
        // Schema revision 26: watch the two configuration layers for external edits. The task holds
        // only a weak reference, so a dropped service stops the watch with it.
        service.spawn_config_watcher();
        service
    }

    /// Start the configuration watcher task (schema revision 26).
    ///
    /// The watcher polls the two layer files (`<data>/lsp.json` and every known workspace's
    /// `.codedon/lsp.json`) every [`CONFIG_WATCH_POLL`], waits for [`CONFIG_WATCH_DEBOUNCE`] of
    /// quiet after a change, then applies only the layers whose **parsed** configuration differs
    /// from what the service holds. An engine-written file is already reflected in memory, so the
    /// watcher never restarts a server twice for one settings write.
    fn spawn_config_watcher(self: &Arc<Self>) {
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let weak = Arc::downgrade(self);
        handle.spawn(async move {
            let mut debounce = ConfigWatchDebounce::default();
            loop {
                tokio::time::sleep(CONFIG_WATCH_POLL).await;
                let Some(service) = weak.upgrade() else {
                    break;
                };
                let current = service.watched_config();
                if debounce.observe(current, Instant::now()) {
                    service.apply_watched_config().await;
                }
            }
        });
    }

    /// The current content fingerprints of every watched configuration file.
    fn watched_config(&self) -> WatchedConfig {
        let user = content_fingerprint(&self.data_dir.join(LSP_CONFIG_FILE));
        let mut workspaces = HashMap::new();
        for workspace in self.watched_workspaces() {
            let Some(path) = self.workspace_config_path(&workspace) else {
                continue;
            };
            workspaces.insert(workspace, content_fingerprint(&path));
        }
        WatchedConfig { user, workspaces }
    }

    /// The workspaces whose layer file the watcher reads: every live pool plus every cached layer.
    fn watched_workspaces(&self) -> Vec<WorkspaceId> {
        let mut workspaces: Vec<WorkspaceId> = self
            .pools
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .keys()
            .cloned()
            .collect();
        for workspace in self
            .workspace_layers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .keys()
        {
            if !workspaces.contains(workspace) {
                workspaces.push(workspace.clone());
            }
        }
        workspaces
    }

    /// The native path of one workspace's `.codedon/lsp.json` (for fingerprinting only).
    fn workspace_config_path(&self, workspace: &WorkspaceId) -> Option<std::path::PathBuf> {
        let summary = self.core.workspace(workspace).ok()?;
        Some(
            std::path::PathBuf::from(summary.root.path().as_str())
                .join(".codedon")
                .join(WORKSPACE_CONFIG_FILE),
        )
    }

    /// Apply externally edited configuration layers: reload, reconfigure and restart.
    async fn apply_watched_config(&self) {
        // The user layer first: it applies to every workspace.
        let persisted = PersistedLspConfig::load(&self.data_dir);
        let user_changed = {
            let mut configured = self
                .configured
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if *configured == persisted {
                false
            } else {
                *configured = persisted;
                true
            }
        };
        if user_changed {
            tracing::info!("lsp.config_watched_reload");
            self.rebuild_config(None);
            self.restart_running(None).await;
            self.stop_now_disabled(None).await;
        }
        // Then each workspace layer. A layer that was never loaded has no stale in-memory value, so
        // it is cached silently (there is nothing to restart for it).
        for workspace in self.watched_workspaces() {
            let Ok(fresh) = self.read_workspace_layer(&workspace) else {
                continue;
            };
            let changed = {
                let mut layers = self
                    .workspace_layers
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                match layers.get(&workspace) {
                    Some(cached)
                        if cached.persisted == fresh.persisted && cached.view == fresh.view =>
                    {
                        false
                    }
                    Some(_) => {
                        layers.insert(workspace.clone(), fresh);
                        true
                    }
                    None => {
                        layers.insert(workspace.clone(), fresh);
                        false
                    }
                }
            };
            if changed {
                tracing::info!(workspace = %workspace.as_str(), "lsp.workspace_config_watched_reload");
                self.rebuild_config(Some(&workspace));
                self.restart_running(Some(&workspace)).await;
                self.stop_now_disabled(Some(&workspace)).await;
            }
        }
    }

    /// Stop servers that the (reloaded) configuration switched off.
    async fn stop_now_disabled(&self, only: Option<&WorkspaceId>) {
        let pools: Vec<(WorkspaceId, Arc<LspPool>)> = self
            .pools
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|(workspace, _)| only.is_none_or(|only| only == *workspace))
            .map(|(workspace, pool)| (workspace.clone(), Arc::clone(pool)))
            .collect();
        for (workspace, pool) in pools {
            let Ok(config) = self.effective_config(&workspace) else {
                continue;
            };
            for id in pool.running() {
                if !config.is_enabled(&id) {
                    pool.stop(&id).await;
                }
            }
        }
        // A stopped server's documents are gone with its process; the next request re-opens them.
        self.forget_documents(only);
    }

    /// Apply the test-only fake-server override to every known server (a no-op in a product
    /// launch). It sets the path (and the test argv when one was given) on the **existing** layer
    /// entry, so a test can still exercise a workspace layer's `initializationOptions`/args.
    fn apply_test_override(&self, config: &mut LspConfig) {
        let Some(override_) = &self.test_override else {
            return;
        };
        for descriptor in REGISTRY {
            let entry = config
                .overrides
                .entry(descriptor.id.to_string())
                .or_default();
            if let Some(path) = &override_.path {
                entry.path = Some(path.clone());
            }
            if !override_.args.is_empty() {
                entry.args.clone_from(&override_.args);
            }
        }
    }

    /// The effective configuration for one workspace: compiled defaults < the user layer
    /// (`<data>/lsp.json`) < the workspace layer (`<root>/.codedon/lsp.json`) < the test hook.
    fn effective_config(&self, workspace: &WorkspaceId) -> Result<LspConfig, ServiceError> {
        let mut config = LspConfig::default();
        self.configured
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .apply_to(&mut config);
        let layer = self.workspace_layer(workspace)?;
        layer.persisted.apply_to(&mut config);
        self.apply_test_override(&mut config);
        Ok(config)
    }

    /// Load (or return the cached) workspace-scope layer.
    fn workspace_layer(
        &self,
        workspace: &WorkspaceId,
    ) -> Result<WorkspaceConfigLayer, ServiceError> {
        if let Some(layer) = self
            .workspace_layers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(workspace)
            .cloned()
        {
            return Ok(layer);
        }
        let layer = self.read_workspace_layer(workspace)?;
        self.workspace_layers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(workspace.clone(), layer.clone());
        Ok(layer)
    }

    /// Read one workspace layer from disk, without touching the cache (the config watcher's view).
    fn read_workspace_layer(
        &self,
        workspace: &WorkspaceId,
    ) -> Result<WorkspaceConfigLayer, ServiceError> {
        let summary = self.core.workspace(workspace)?;
        let mut view = LspWorkspaceConfigView {
            path: WORKSPACE_CONFIG_PATH.to_string(),
            present: false,
            error: None,
        };
        let mut persisted = PersistedLspConfig::default();
        match self.read_workspace_config_file(workspace, summary.root.path()) {
            Ok(Some(text)) => {
                view.present = true;
                match parse_workspace_config(&text) {
                    Ok(parsed) => persisted = parsed,
                    Err(reason) => {
                        tracing::warn!(%reason, "lsp.workspace_config_unreadable");
                        view.error = Some(reason);
                    }
                }
            }
            Ok(None) => {}
            Err(reason) => {
                view.error = Some(reason);
            }
        }
        Ok(WorkspaceConfigLayer { persisted, view })
    }

    /// Read `<root>/.codedon/lsp.json` directly.
    ///
    /// The core fs boundary deliberately refuses `.codedon` (it is engine-owned state, not a user
    /// document). This path therefore does its own containment check: the resolved `.codedon`
    /// directory must stay inside the workspace root and neither it nor the file may be a symlink.
    fn read_workspace_config_file(
        &self,
        workspace: &WorkspaceId,
        root: &codedon_model::AbsolutePath,
    ) -> Result<Option<String>, String> {
        let workspace_root = std::path::PathBuf::from(root.as_str());
        let directory = workspace_root.join(".codedon");
        match std::fs::symlink_metadata(&directory) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err("`.codedon` is a symlink; refusing to follow it".to_string());
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.to_string()),
        }
        let real_root =
            std::fs::canonicalize(&workspace_root).map_err(|error| error.to_string())?;
        let real_directory =
            std::fs::canonicalize(&directory).map_err(|error| error.to_string())?;
        if !real_directory.starts_with(&real_root) {
            return Err("`.codedon` resolves outside the workspace root".to_string());
        }
        let file = real_directory.join(WORKSPACE_CONFIG_FILE);
        match std::fs::symlink_metadata(&file) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err("`.codedon/lsp.json` is a symlink; refusing to follow it".to_string());
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.to_string()),
        }
        let _ = workspace;
        std::fs::read_to_string(&file)
            .map(Some)
            .map_err(|error| error.to_string())
    }

    /// Forget one workspace's cached layer (a config write or a re-read).
    fn forget_workspace_layer(&self, workspace: &WorkspaceId) {
        self.workspace_layers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(workspace);
    }

    /// Push the effective configuration into every live pool. A workspace-scoped rebuild touches
    /// one pool; a user-layer rebuild touches all of them.
    fn rebuild_config(&self, only: Option<&WorkspaceId>) {
        let pools: Vec<(WorkspaceId, Arc<LspPool>)> = self
            .pools
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|(workspace, _)| only.is_none_or(|only| only == *workspace))
            .map(|(workspace, pool)| (workspace.clone(), Arc::clone(pool)))
            .collect();
        for (workspace, pool) in pools {
            if let Ok(config) = self.effective_config(&workspace) {
                pool.reconfigure(config);
            }
        }
    }

    /// Restart the servers that are actually running, so a configuration change takes effect (a
    /// reconfigure alone would leave the old argv/env in the live process).
    async fn restart_running(&self, only: Option<&WorkspaceId>) {
        let pools: Vec<(WorkspaceId, Arc<LspPool>)> = self
            .pools
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|(workspace, _)| only.is_none_or(|only| only == *workspace))
            .map(|(workspace, pool)| (workspace.clone(), Arc::clone(pool)))
            .collect();
        for (workspace, pool) in pools {
            let Ok(config) = self.effective_config(&workspace) else {
                continue;
            };
            for id in pool.running() {
                if !config.is_enabled(&id) {
                    continue;
                }
                if let Err(error) = pool.restart(&id).await {
                    tracing::warn!(%error, server = %id, "lsp.config_restart_failed");
                }
            }
        }
        // A restarted process cannot validate a `resultId` minted by its predecessor, and it has
        // never been told about the documents the old process had open: forgetting the open-document
        // bookkeeping makes the next request send `did_open` again instead of a `didChange` for a
        // document the new process does not know. Without this, a real server answers
        // `ContentModified` (rust-analyzer: "file not loaded") forever after a config-change restart.
        self.forget_documents(only);
        self.semantic_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// Drop the engine's open-document bookkeeping (and semantic-token cache) for one workspace or
    /// all of them, so the next request re-opens the document on the current process.
    fn forget_documents(&self, only: Option<&WorkspaceId>) {
        self.documents
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(workspace, _), _| only.is_none_or(|only| only != workspace));
        if let Some(workspace) = only {
            self.semantic_cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .retain(|(cached_workspace, _), _| cached_workspace != workspace);
        }
    }

    fn persist_config(&self) -> Result<(), ServiceError> {
        self.configured
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .save(&self.data_dir)
            .map_err(|error| ServiceError::Persistence {
                reason: error.to_string(),
            })
    }

    /// Persist one workspace's layer to `<root>/.codedon/lsp.json` through the workspace's
    /// fs boundary (the same atomic temp→rename and secret policy as every other write).
    fn persist_workspace_config(
        &self,
        workspace: &WorkspaceId,
        layer: &PersistedLspConfig,
    ) -> Result<(), ServiceError> {
        let summary = self.core.workspace(workspace)?;
        // Preserve every other key in the workspace file: the LSP layer owns only `lsp.servers`,
        // and a rewrite must not erase another subsystem's workspace settings.
        let mut document = match self.read_workspace_config_file(workspace, summary.root.path()) {
            Ok(Some(text)) => serde_json::from_str::<Value>(&text)
                .ok()
                .filter(Value::is_object)
                .unwrap_or_else(|| json!({})),
            _ => json!({}),
        };
        if !document.is_object() {
            document = json!({});
        }
        if !document.get("lsp").is_some_and(Value::is_object) {
            document["lsp"] = json!({ "servers": {} });
        }
        document["lsp"]["servers"] = serde_json::to_value(&layer.servers).map_err(|error| {
            ServiceError::LspConfigInvalid {
                reason: error.to_string(),
            }
        })?;
        let bytes = serde_json::to_vec_pretty(&document).map_err(|error| {
            ServiceError::LspConfigInvalid {
                reason: error.to_string(),
            }
        })?;
        self.write_workspace_config_file(workspace, summary.root.path(), &bytes)
            .map_err(|reason| ServiceError::Persistence { reason })
    }

    /// Write `<root>/.codedon/lsp.json` atomically, with the same containment/symlink
    /// checks as the read (the core boundary refuses `.codedon` by design; this is engine-owned
    /// state, not a user document).
    fn write_workspace_config_file(
        &self,
        _workspace: &WorkspaceId,
        root: &codedon_model::AbsolutePath,
        bytes: &[u8],
    ) -> Result<(), String> {
        let workspace_root = std::path::PathBuf::from(root.as_str());
        let real_root =
            std::fs::canonicalize(&workspace_root).map_err(|error| error.to_string())?;
        let directory = workspace_root.join(".codedon");
        match std::fs::symlink_metadata(&directory) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err("`.codedon` is a symlink; refusing to write through it".to_string());
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(&directory).map_err(|error| error.to_string())?;
            }
            Err(error) => return Err(error.to_string()),
        }
        let real_directory =
            std::fs::canonicalize(&directory).map_err(|error| error.to_string())?;
        if !real_directory.starts_with(&real_root) {
            return Err("`.codedon` resolves outside the workspace root".to_string());
        }
        let target = real_directory.join(WORKSPACE_CONFIG_FILE);
        if std::fs::symlink_metadata(&target)
            .is_ok_and(|metadata| metadata.file_type().is_symlink())
        {
            return Err(
                "`.codedon/lsp.json` is a symlink; refusing to write through it".to_string(),
            );
        }
        let temporary = real_directory.join("lsp.json.tmp");
        let _ = std::fs::remove_file(&temporary);
        std::fs::write(&temporary, bytes).map_err(|error| error.to_string())?;
        std::fs::rename(&temporary, &target).map_err(|error| error.to_string())
    }

    /// Build the config route's view from one pool's status entries.
    fn config_response(
        &self,
        workspace: &WorkspaceId,
        entries: &[ServerEntry],
        language: Option<&str>,
    ) -> LspConfigResponse {
        let configured = self
            .configured
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let layer = self.workspace_layer(workspace).unwrap_or_default();
        let config = self.effective_config(workspace).unwrap_or_default();
        let mut servers = Vec::new();
        for descriptor in REGISTRY {
            if let Some(language) = language
                && !descriptor.languages.contains(&language)
            {
                continue;
            }
            let entry = entries.iter().find(|entry| entry.id == descriptor.id);
            let source = if layer.persisted.servers.contains_key(descriptor.id) {
                "workspace"
            } else if configured.servers.contains_key(descriptor.id) {
                "user"
            } else {
                "registry"
            };
            // The route shows the *user/workspace layers* (what the settings editor owns), not the
            // test-only fake-server override: in a product launch the two are the same, and a test
            // must be able to see the imported path it just wrote.
            let stored = layer
                .persisted
                .servers
                .get(descriptor.id)
                .or_else(|| configured.servers.get(descriptor.id));
            servers.push(LspConfigServerView {
                id: descriptor.id.to_string(),
                languages: descriptor
                    .languages
                    .iter()
                    .map(|language| (*language).to_string())
                    .collect(),
                enabled: config.is_enabled(descriptor.id),
                path: stored.and_then(|server| server.path.clone()),
                args: stored
                    .and_then(|server| server.args.clone())
                    .unwrap_or_default(),
                env_keys: stored
                    .and_then(|server| server.env.as_ref())
                    .map(|env| env.keys().cloned().collect())
                    .unwrap_or_default(),
                initialization_options: stored
                    .and_then(|server| server.initialization_options.clone()),
                install_hint: Some(descriptor.install_hint.to_string()),
                state: entry.map_or("unknown".to_string(), |entry| {
                    entry.state.as_str().to_string()
                }),
                version: entry.and_then(|entry| entry.version.clone()),
                source: source.to_string(),
            });
        }
        LspConfigResponse {
            servers,
            max_servers_total: u32::try_from(config.max_servers_total).unwrap_or(u32::MAX),
            max_servers_per_root: u32::try_from(config.max_servers_per_root).unwrap_or(u32::MAX),
            workspace: Some(layer.view),
        }
    }

    async fn config_entries(
        &self,
        workspace: &WorkspaceId,
    ) -> Result<Vec<ServerEntry>, ServiceError> {
        self.core.workspace(workspace)?;
        let pool = self.pool(workspace)?;
        tokio::task::spawn_blocking(move || pool.entries(None))
            .await
            .map_err(|error| LspError::Spawn {
                reason: error.to_string(),
            })
            .map_err(ServiceError::from)
    }

    /// `GET /v1/lsp/config`.
    pub async fn config(
        &self,
        workspace: &WorkspaceId,
        language: Option<&str>,
    ) -> Result<LspConfigResponse, ServiceError> {
        let entries = self.config_entries(workspace).await?;
        Ok(self.config_response(workspace, &entries, language))
    }

    /// The layer a config write targets.
    fn config_scope(scope: Option<&str>) -> Result<&'static str, ServiceError> {
        match scope.unwrap_or("user") {
            "user" => Ok("user"),
            "workspace" => Ok("workspace"),
            other => Err(ServiceError::LspConfigInvalid {
                reason: format!("unknown LSP config scope `{other}` (user | workspace)"),
            }),
        }
    }

    /// Apply one request's server changes to a layer; returns the ids switched off.
    fn apply_changes(
        layer: &mut PersistedLspConfig,
        changes: &[codedon_api::LspServerConfigChange],
    ) -> Vec<String> {
        let mut disabled = Vec::new();
        for change in changes {
            if change.reset == Some(true) {
                layer.servers.remove(&change.id);
                continue;
            }
            let entry = layer.servers.entry(change.id.clone()).or_default();
            if let Some(enabled) = change.enabled {
                entry.enabled = Some(enabled);
                if !enabled {
                    disabled.push(change.id.clone());
                }
            }
            if let Some(path) = &change.path {
                entry.path = if path.trim().is_empty() {
                    None
                } else {
                    Some(path.clone())
                };
            }
            if let Some(args) = &change.args {
                entry.args = Some(args.clone());
            }
            if let Some(env) = &change.env {
                entry.env = Some(env.clone());
            }
            if let Some(options) = &change.initialization_options {
                entry.initialization_options = if options.is_null() {
                    None
                } else {
                    Some(options.clone())
                };
            }
        }
        disabled
    }

    /// `PUT /v1/lsp/config`.
    pub async fn set_config(
        &self,
        request: &LspConfigUpdateRequest,
    ) -> Result<LspConfigResponse, ServiceError> {
        self.core.workspace(&request.workspace)?;
        self.require_trusted(&request.workspace)?;
        let scope = Self::config_scope(request.scope.as_deref())?;
        let disabled = if scope == "workspace" {
            let mut layer = self.workspace_layer(&request.workspace)?.persisted;
            let disabled = Self::apply_changes(&mut layer, &request.servers);
            self.persist_workspace_config(&request.workspace, &layer)?;
            self.forget_workspace_layer(&request.workspace);
            disabled
        } else {
            let disabled = {
                let mut configured = self
                    .configured
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                Self::apply_changes(&mut configured, &request.servers)
            };
            self.persist_config()?;
            disabled
        };
        self.rebuild_config(Some(&request.workspace));
        // A reconfigure only changes the next start; restart what is running so the edited
        // argv/env is actually in effect (the config route's documented behaviour).
        self.restart_running(Some(&request.workspace)).await;
        self.stop_disabled(&disabled).await;
        let entries = self.config_entries(&request.workspace).await?;
        Ok(self.config_response(&request.workspace, &entries, None))
    }

    async fn stop_disabled(&self, ids: &[String]) {
        if ids.is_empty() {
            return;
        }
        let pools: Vec<Arc<LspPool>> = self
            .pools
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .cloned()
            .collect();
        for pool in pools {
            for id in ids {
                pool.stop(id).await;
            }
        }
        self.semantic_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// `POST /v1/lsp/config/import` — import an old configuration document into one layer.
    pub async fn import_config(
        &self,
        request: &LspConfigImportRequest,
    ) -> Result<LspConfigImportResponse, ServiceError> {
        self.core.workspace(&request.workspace)?;
        self.require_trusted(&request.workspace)?;
        let scope = Self::config_scope(request.scope.as_deref())?;
        let (imported_servers, skipped) = PersistedLspConfig::from_import(&request.config);
        let imported: Vec<String> = imported_servers.keys().cloned().collect();
        if scope == "workspace" {
            let mut layer = self.workspace_layer(&request.workspace)?.persisted;
            for (id, server) in imported_servers {
                layer.servers.insert(id, server);
            }
            self.persist_workspace_config(&request.workspace, &layer)?;
            self.forget_workspace_layer(&request.workspace);
        } else {
            {
                let mut configured = self
                    .configured
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                for (id, server) in imported_servers {
                    configured.servers.insert(id, server);
                }
            }
            self.persist_config()?;
        }
        self.rebuild_config(Some(&request.workspace));
        self.restart_running(Some(&request.workspace)).await;
        let entries = self.config_entries(&request.workspace).await?;
        Ok(LspConfigImportResponse {
            imported,
            skipped,
            config: self.config_response(&request.workspace, &entries, None),
        })
    }

    /// `POST /v1/lsp/config/detect` — invalidate the detection cache and re-probe.
    pub async fn detect(
        &self,
        request: &LspConfigDetectRequest,
    ) -> Result<LspServersResponse, ServiceError> {
        self.core.workspace(&request.workspace)?;
        let pool = self.pool(&request.workspace)?;
        pool.invalidate_detection();
        let entries = tokio::task::spawn_blocking(move || pool.entries(None))
            .await
            .map_err(|error| LspError::Spawn {
                reason: error.to_string(),
            })?;
        Ok(LspServersResponse {
            servers: entries.into_iter().map(server_view).collect(),
        })
    }

    // ── B8.5 follow-up: workspace symbols, inlay hints, semantic tokens ──────────────────

    /// Shared lazy `didOpen` for the overlay requests (the same rule as `LspRequest`).
    // The document-open step needs the workspace, path, version, text, client, URI and language;
    // splitting it into a bag struct would only move the same seven facts behind a new type.
    #[allow(clippy::too_many_arguments)]
    async fn open_document(
        &self,
        workspace: &WorkspaceId,
        path: &RootRelativePath,
        version: Option<i64>,
        text: Option<&str>,
        client: &LspClient,
        uri: &str,
        language: &str,
    ) -> Result<(), ServiceError> {
        {
            let documents = self
                .documents
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if documents.contains_key(&(workspace.clone(), path.clone())) {
                return Ok(());
            }
        }
        let body = match text {
            Some(text) => text.to_string(),
            None => self.core.read(workspace, path, None)?.content,
        };
        let version = version.unwrap_or(1);
        client.did_open(uri, language, version, &body);
        self.documents
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                (workspace.clone(), path.clone()),
                (language.to_string(), version),
            );
        Ok(())
    }

    /// `POST /v1/lsp/workspace_symbols`.
    pub async fn workspace_symbols(
        &self,
        request: &LspWorkspaceSymbolsRequest,
    ) -> Result<LspWorkspaceSymbolsResponse, ServiceError> {
        self.require_trusted(&request.workspace)?;
        let pool = self.pool(&request.workspace)?;
        let client = match request.language.as_deref() {
            Some(language) if !language.is_empty() => pool.ensure_for_language(language).await?,
            _ => pool.ensure_any().await?,
        };
        if !client.supports_workspace_symbols() {
            return Err(ServiceError::Lsp(LspError::CapabilityMissing {
                method: "workspace/symbol".to_string(),
            }));
        }
        let result = client
            .request_retrying(
                "workspace/symbol",
                json!({ "query": request.query }),
                std::time::Duration::from_millis(
                    self.effective_config(&request.workspace)?
                        .deadlines
                        .interactive_ms,
                ),
            )
            .await?;
        let symbols = workspace_symbols_from_value(&result, |uri, line, character| {
            let (line, character) =
                client.position_from_server(uri, u64::from(line), u64::from(character));
            (
                u32::try_from(line).unwrap_or(u32::MAX),
                u32::try_from(character).unwrap_or(u32::MAX),
            )
        });
        let summary = self.core.workspace(&request.workspace)?;
        let root = std::path::PathBuf::from(summary.root.path().as_str());
        let limit = usize::try_from(request.limit.unwrap_or(200))
            .unwrap_or(200)
            .min(codedon_lsp::MAX_WORKSPACE_SYMBOLS);
        let mut views = Vec::new();
        let mut refused = 0_u32;
        let mut truncated = false;
        for symbol in symbols {
            if views.len() >= limit {
                truncated = true;
                break;
            }
            let Some(relative) = file_uri_to_path(&symbol.uri).and_then(|native| {
                native.strip_prefix(&root).ok().map(|relative| {
                    relative
                        .components()
                        .map(|component| component.as_os_str().to_string_lossy().to_string())
                        .collect::<Vec<_>>()
                        .join("/")
                })
            }) else {
                refused = refused.saturating_add(1);
                continue;
            };
            let Ok(path) = RootRelativePath::parse(&relative) else {
                refused = refused.saturating_add(1);
                continue;
            };
            views.push(LspWorkspaceSymbolView {
                name: symbol.name,
                kind: symbol.kind,
                container_name: symbol.container_name,
                path,
                line: symbol.line,
                character: symbol.character,
            });
        }
        Ok(LspWorkspaceSymbolsResponse {
            symbols: views,
            truncated,
            refused,
        })
    }

    /// `POST /v1/lsp/inlay_hints`.
    pub async fn inlay_hints(
        &self,
        request: &LspInlayHintsRequest,
    ) -> Result<LspInlayHintsResponse, ServiceError> {
        self.require_trusted(&request.workspace)?;
        let language = Self::language_of(&request.path);
        let pool = self.pool(&request.workspace)?;
        let client = pool.ensure_for_language(&language).await?;
        if !client.supports_inlay_hints() {
            return Err(ServiceError::Lsp(LspError::CapabilityMissing {
                method: "inlayHint".to_string(),
            }));
        }
        let uri = self.uri_for(&request.workspace, &request.path)?;
        self.open_document(
            &request.workspace,
            &request.path,
            request.version,
            request.text.as_deref(),
            &client,
            &uri,
            &language,
        )
        .await?;
        // `textDocument/inlayHint` is a **range** request; a missing range must mean the whole
        // document, not a collapsed range at 0:0. The fake server ignored the range and answered
        // anyway, but a real server (rust-analyzer, typescript-language-server) honours it and
        // returns nothing for a zero-width range at the document start — found by the real-server
        // run (docs/gaps-real-lsp.md). The open document's text is the range source.
        let range = match request.range {
            Some(range) => range_json(Some(range), None),
            None => {
                let text = client
                    .document_text(&uri)
                    .or_else(|| request.text.clone())
                    .unwrap_or_default();
                full_document_range(&text)
            }
        };
        let result = client
            .request_document_retrying(
                "textDocument/inlayHint",
                json!({
                    "textDocument": { "uri": uri },
                    "range": range,
                }),
                &uri,
                std::time::Duration::from_millis(
                    self.effective_config(&request.workspace)?
                        .deadlines
                        .interactive_ms,
                ),
            )
            .await?;
        let raw_len = result.as_array().map_or(0, Vec::len);
        let hints = inlay_hints_from_value(&result)
            .into_iter()
            .map(|hint| LspInlayHintView {
                line: hint.line,
                character: hint.character,
                label: hint.label,
                kind: hint.kind,
                tooltip: hint.tooltip,
                padding_left: hint.padding_left,
                padding_right: hint.padding_right,
            })
            .collect();
        Ok(LspInlayHintsResponse {
            hints,
            truncated: raw_len > codedon_lsp::MAX_INLAY_HINTS,
        })
    }

    /// `POST /v1/lsp/semantic_tokens`.
    ///
    /// Schema revision 26: a server that advertises `full/delta` is asked for a delta when the
    /// engine holds that document's previous `resultId` + data; a server that advertises only
    /// `range` is asked for a full-document range; everything else uses `full`. Any delta failure
    /// (a stale `resultId` is LSP `ContentModified`) drops the cache and falls back to `full`, so a
    /// wrong cache can never paint stale colours. The wire response stays the decoded token list —
    /// the delta is an engine-internal optimisation, not a new contract surface.
    pub async fn semantic_tokens(
        &self,
        request: &LspSemanticTokensRequest,
    ) -> Result<LspSemanticTokensResponse, ServiceError> {
        self.require_trusted(&request.workspace)?;
        let language = Self::language_of(&request.path);
        let pool = self.pool(&request.workspace)?;
        let client = pool.ensure_for_language(&language).await?;
        let Some(legend) = client.semantic_tokens_legend() else {
            return Err(ServiceError::Lsp(LspError::CapabilityMissing {
                method: "semanticTokens".to_string(),
            }));
        };
        let uri = self.uri_for(&request.workspace, &request.path)?;
        self.open_document(
            &request.workspace,
            &request.path,
            request.version,
            request.text.as_deref(),
            &client,
            &uri,
            &language,
        )
        .await?;
        let deadline = std::time::Duration::from_millis(
            self.effective_config(&request.workspace)?
                .deadlines
                .interactive_ms,
        );
        let key = (request.workspace.clone(), request.path.clone());
        let cached = if client.supports_semantic_token_delta() {
            self.semantic_cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&key)
                .filter(|cache| cache.language == language && cache.result_id.is_some())
                .cloned()
        } else {
            None
        };
        let mut data: Option<Vec<u32>> = None;
        let mut result_id: Option<String> = None;
        if let Some(cached) = &cached {
            let previous = cached.result_id.clone().unwrap_or_default();
            let outcome = client
                // Deliberately NOT the retrying variant: a stale `resultId` is also answered
                // `ContentModified`, and the engine wants to fall back to `full` immediately
                // rather than spend the retry budget on a delta it can never apply.
                .request_document(
                    "textDocument/semanticTokens/full/delta",
                    json!({
                        "textDocument": { "uri": uri },
                        "previousResultId": previous,
                    }),
                    &uri,
                    deadline,
                )
                .await;
            match outcome {
                Ok(value) => match semantic_token_reply_from_value(&value) {
                    Ok(reply) => {
                        result_id = reply.result_id;
                        if let Some(edits) = &reply.edits {
                            match apply_semantic_token_edits(&cached.data, edits) {
                                Ok(applied) => data = Some(applied),
                                Err(reason) => {
                                    tracing::warn!(%reason, "lsp.semantic_delta_unusable");
                                }
                            }
                        } else {
                            // The server fell back to a full token set for the delta request.
                            data = Some(encode_semantic_tokens(&reply.tokens));
                        }
                    }
                    Err(reason) => {
                        tracing::warn!(%reason, "lsp.semantic_delta_malformed");
                    }
                },
                Err(error) => {
                    // A stale `resultId` (ContentModified) or any other hop failure: the cache is
                    // untrustworthy, so drop it and request a full set below.
                    tracing::debug!(%error, "lsp.semantic_delta_failed");
                    self.semantic_cache
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .remove(&key);
                }
            }
        }
        if data.is_none() {
            let (method, params) = if client.supports_semantic_tokens_full() {
                (
                    "textDocument/semanticTokens/full",
                    json!({ "textDocument": { "uri": uri } }),
                )
            } else if client.supports_semantic_token_range() {
                // A range-only server: ask for the whole document as one range. `request_document`
                // translates the UTF-16 range into the server's encoding.
                let text = client
                    .document_text(&uri)
                    .or_else(|| request.text.clone())
                    .unwrap_or_default();
                (
                    "textDocument/semanticTokens/range",
                    json!({
                        "textDocument": { "uri": uri },
                        "range": full_document_range(&text),
                    }),
                )
            } else {
                return Err(ServiceError::Lsp(LspError::CapabilityMissing {
                    method: "semanticTokens/full".to_string(),
                }));
            };
            let value = client
                .request_document_retrying(method, params, &uri, deadline)
                .await?;
            let reply = semantic_token_reply_from_value(&value).map_err(|reason| {
                ServiceError::Lsp(LspError::Rpc {
                    method: method.to_string(),
                    error: codedon_lsp::ResponseError {
                        code: -32000,
                        message: reason,
                        data: None,
                    },
                })
            })?;
            if reply.edits.is_some() {
                return Err(ServiceError::Lsp(LspError::Rpc {
                    method: method.to_string(),
                    error: codedon_lsp::ResponseError {
                        code: -32000,
                        message: "a full/range request answered with a delta".to_string(),
                        data: None,
                    },
                }));
            }
            result_id = reply.result_id;
            data = Some(encode_semantic_tokens(&reply.tokens));
        }
        let data = data.unwrap_or_default();
        let tokens = decode_semantic_token_data_with_legend(&data, &legend, |line, character| {
            let (line, character) =
                client.position_from_server(&uri, u64::from(line), u64::from(character));
            (
                u32::try_from(line).unwrap_or(u32::MAX),
                u32::try_from(character).unwrap_or(u32::MAX),
            )
        })
        .map_err(|reason| {
            ServiceError::Lsp(LspError::Rpc {
                method: "textDocument/semanticTokens/full".to_string(),
                error: codedon_lsp::ResponseError {
                    code: -32000,
                    message: reason,
                    data: None,
                },
            })
        })?;
        let raw_tokens = data.len() / 5;
        self.semantic_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                key,
                SemanticTokenCache {
                    result_id,
                    data,
                    language,
                },
            );
        Ok(LspSemanticTokensResponse {
            tokens: tokens
                .into_iter()
                .map(|token| LspSemanticTokenView {
                    line: token.line,
                    character: token.character,
                    length: token.length,
                    token_type: token.token_type,
                    modifiers: token.modifiers,
                })
                .collect(),
            truncated: raw_tokens > codedon_lsp::MAX_SEMANTIC_TOKENS,
        })
    }

    /// `POST /v1/lsp/code_lenses`: the document's lenses, command-resolved.
    ///
    /// A lens the server did not resolve is sent through `codeLens/resolve` **only when the server
    /// advertises a resolve provider**; a lens that stays unresolved is a read-only row with its
    /// reason, never a dead control. A resolved command is executable only when the server's
    /// `executeCommandProvider` advertises that exact id (the engine will not send an arbitrary
    /// command).
    pub async fn code_lenses(
        &self,
        request: &LspCodeLensesRequest,
    ) -> Result<LspCodeLensesResponse, ServiceError> {
        self.require_trusted(&request.workspace)?;
        let language = Self::language_of(&request.path);
        let pool = self.pool(&request.workspace)?;
        let client = pool.ensure_for_language(&language).await?;
        if !client.supports_code_lens() {
            return Err(ServiceError::Lsp(LspError::CapabilityMissing {
                method: "codeLens".to_string(),
            }));
        }
        let uri = self.uri_for(&request.workspace, &request.path)?;
        self.open_document(
            &request.workspace,
            &request.path,
            request.version,
            request.text.as_deref(),
            &client,
            &uri,
            &language,
        )
        .await?;
        let deadline = std::time::Duration::from_millis(
            self.effective_config(&request.workspace)?
                .deadlines
                .interactive_ms,
        );
        let result = client
            .request_document_retrying(
                "textDocument/codeLens",
                json!({ "textDocument": { "uri": uri } }),
                &uri,
                deadline,
            )
            .await?;
        let raw_len = result.as_array().map_or(0, Vec::len);
        let lenses = code_lenses_from_value(&result);
        let resolve = client.supports_code_lens_resolve();
        let advertised = client.execute_command_ids().unwrap_or_default();
        let mut views = Vec::with_capacity(lenses.len());
        for mut lens in lenses {
            let mut refused: Option<String> = None;
            if lens.command.is_none() {
                if resolve {
                    let params = code_lens_resolve_params(&lens, |line, character| {
                        let (line, character) =
                            client.position_to_server(&uri, u64::from(line), u64::from(character));
                        (
                            u32::try_from(line).unwrap_or(u32::MAX),
                            u32::try_from(character).unwrap_or(u32::MAX),
                        )
                    });
                    match client
                        .request_retrying("codeLens/resolve", params, deadline)
                        .await
                    {
                        Ok(value) => {
                            if let Some(resolved) = resolved_code_lens_from_value(&value)
                                && resolved.command.is_some()
                            {
                                lens = resolved;
                            }
                        }
                        Err(error) => {
                            tracing::warn!(%error, "lsp.code_lens_resolve_failed");
                            refused = Some("resolve_failed".to_string());
                        }
                    }
                }
                if lens.command.is_none() && refused.is_none() {
                    refused = Some("unresolved".to_string());
                }
            }
            let command = lens.command.as_ref().map(|id| {
                // Two rust-analyzer lenses are **client-side** commands rust-analyzer never executes
                // (it answers `workspace/executeCommand` for both with `-32601 unknown request`):
                // `runSingle` (a bounded cargo job, or a confirmed snapshot-update job) and
                // `debugSingle` (a bounded build followed by a real DAP launch). The engine either
                // maps the lens's one runnable argument to a bounded plan or shows the typed
                // refusal; it is executable even though the server does not advertise it.
                let classification = if is_runnable_command(id) {
                    Some(runnable_plan(&lens.arguments).map(|_| ()))
                } else if is_debug_command(id) {
                    Some(debug_plan(&lens.arguments).map(|_| ()))
                } else {
                    None
                };
                let executable = match &classification {
                    Some(Ok(())) => true,
                    _ => advertised.contains(id),
                };
                if !executable && refused.is_none() && classification.is_none() {
                    refused = Some("client_command".to_string());
                }
                if let Some(Err(reason)) = classification {
                    refused = Some(reason.as_str().to_string());
                }
                LspCodeLensCommandView {
                    id: id.clone(),
                    title: lens.title.clone().unwrap_or_else(|| id.clone()),
                    arguments: lens.arguments.clone(),
                    // Running project code (and starting a debug session) is always confirmed.
                    mutating: is_client_runnable_command(id) || command_is_mutating(id),
                    executable,
                }
            });
            let title = command
                .as_ref()
                .map(|command| command.title.clone())
                .or_else(|| lens.title.clone())
                .unwrap_or_else(|| "Unresolved code lens".to_string());
            views.push(LspCodeLensView {
                line: lens.line,
                character: lens.character,
                end_line: lens.end_line,
                end_character: lens.end_character,
                title,
                command,
                refused,
            });
        }
        Ok(LspCodeLensesResponse {
            lenses: views,
            truncated: raw_len > codedon_lsp::MAX_CODE_LENSES,
            resolved: resolve,
        })
    }

    /// `POST /v1/lsp/execute_command`: run one advertised server command.
    ///
    /// A **known safe runnable** (`rust-analyzer.runSingle` carrying a cargo runnable) is mapped to
    /// a durable codedon job, never forwarded to the server: the command is client-side, its argv is
    /// built from a closed allow-list (cargo test/run/bench/check/build/clippy/nextest), it runs in
    /// the workspace root and its environment is allow-listed. A runnable the engine cannot map is a
    /// typed [`LspError::CommandRefused`]. Every run needs `confirm: "run"`.
    ///
    /// An **advertised server command** needs `confirm: "run"` when it is mutating; a command no
    /// configured server advertises is a typed capability refusal. When the result carries a
    /// `WorkspaceEdit`, the engine returns a **preview plan** instead of applying it (the edit still
    /// goes through `edit/apply`).
    pub async fn execute_command(
        &self,
        request: &LspExecuteCommandRequest,
    ) -> Result<LspExecuteCommandResponse, ServiceError> {
        self.require_trusted(&request.workspace)?;
        if is_runnable_command(&request.command) {
            let arguments = request.arguments.as_deref().unwrap_or_default();
            let plan = runnable_plan(arguments).map_err(|reason| {
                ServiceError::Lsp(LspError::CommandRefused {
                    command: request.command.clone(),
                    reason: reason.as_str().to_string(),
                })
            })?;
            // A plain run and a snapshot update are different actions with different tones: the
            // update rewrites expectations in the workspace, so it has its own token.
            let required = if plan.update_test {
                "update-test"
            } else {
                "run"
            };
            if request.confirm.as_deref() != Some(required) {
                return Err(ServiceError::Lsp(LspError::ConfirmationRequired {
                    command: request.command.clone(),
                }));
            }
            return self
                .run_runnable(&request.workspace, &request.command, &plan)
                .await;
        }
        if is_debug_command(&request.command) {
            let arguments = request.arguments.as_deref().unwrap_or_default();
            let plan = debug_plan(arguments).map_err(|reason| {
                ServiceError::Lsp(LspError::CommandRefused {
                    command: request.command.clone(),
                    reason: reason.as_str().to_string(),
                })
            })?;
            if request.confirm.as_deref() != Some("debug") {
                return Err(ServiceError::Lsp(LspError::ConfirmationRequired {
                    command: request.command.clone(),
                }));
            }
            return self
                .run_debug(&request.workspace, &request.command, &plan)
                .await;
        }
        let pool = self.pool(&request.workspace)?;
        // Schema revision 26: per-language server selection. `workspace/executeCommand` carries no
        // document, but its arguments usually name one (a `file://` URI); when they do, the command
        // runs on that document's language server instead of "the first enabled server". A command
        // without a locatable document keeps the documented first-enabled fallback.
        let client = match command_arguments_language(request.arguments.as_deref(), &pool) {
            Some(language) => pool.ensure_for_language(&language).await?,
            None => pool.ensure_any().await?,
        };
        let Some(advertised) = client.execute_command_ids() else {
            return Err(ServiceError::Lsp(LspError::CapabilityMissing {
                method: "workspace/executeCommand".to_string(),
            }));
        };
        if !advertised.iter().any(|id| id == &request.command) {
            return Err(ServiceError::Lsp(LspError::CapabilityMissing {
                method: format!("workspace/executeCommand `{}`", request.command),
            }));
        }
        let mutating = command_is_mutating(&request.command);
        if mutating && request.confirm.as_deref() != Some("run") {
            return Err(ServiceError::Lsp(LspError::ConfirmationRequired {
                command: request.command.clone(),
            }));
        }
        let mut params = json!({ "command": request.command });
        if let Some(arguments) = &request.arguments {
            params["arguments"] = Value::Array(arguments.clone());
        }
        let deadline = std::time::Duration::from_millis(
            self.effective_config(&request.workspace)?.deadlines.edit_ms,
        );
        let result = client
            .request_retrying("workspace/executeCommand", params, deadline)
            .await?;
        let mut plan = None;
        if result.get("changes").is_some() || result.get("documentChanges").is_some() {
            let edit: lsp_types::WorkspaceEdit =
                serde_json::from_value(result.clone()).map_err(|error| LspError::Rpc {
                    method: "workspace/executeCommand".to_string(),
                    error: codedon_lsp::ResponseError {
                        code: -32000,
                        message: format!("the command's WorkspaceEdit is not usable: {error}"),
                        data: None,
                    },
                })?;
            let summary = self.core.workspace(&request.workspace)?;
            let fs = self.core.workspace_boundary(&request.workspace)?;
            let preview = self.plans.preview(
                summary.root.path(),
                &fs,
                format!("Command `{}`", request.command),
                &edit,
            )?;
            plan = Some(plan_view(&preview));
        }
        Ok(LspExecuteCommandResponse {
            command: request.command.clone(),
            mutating,
            result,
            plan,
        })
    }

    /// Run one client-side code-lens runnable as a durable codedon job.
    ///
    /// The plan is shell-free (`cargo <args>`), its working directory must be the workspace root,
    /// and its environment is already allow-listed by [`codedon_lsp::runnable_plan`]. The job is
    /// bounded by the runner's task timeout, is visible in `/v1/jobs` with its bounded log, and can
    /// be cancelled/retried like every other durable job — the response carries the submitted
    /// [`codedon_api::JobView`] so the UI can link to it.
    async fn run_runnable(
        &self,
        workspace: &WorkspaceId,
        command: &str,
        plan: &codedon_lsp::RunnablePlan,
    ) -> Result<LspExecuteCommandResponse, ServiceError> {
        let summary = self.core.workspace(workspace)?;
        let root = std::path::Path::new(summary.root.path().as_str());
        if let Some(cwd) = &plan.cwd
            && !same_directory(std::path::Path::new(cwd), root)
        {
            return Err(ServiceError::Lsp(LspError::CommandRefused {
                command: command.to_string(),
                reason: "runnable_cwd_outside_workspace".to_string(),
            }));
        }
        let spec = JobSpec::task(
            Some(workspace.clone()),
            plan.argv.clone(),
            root.to_path_buf(),
            format!("workspace:{}", workspace.as_str()),
        )
        // A snapshot update rewrites test expectations, so it keeps its own job kind: the Jobs panel
        // and the editor banner can say which action ran without parsing the label.
        .with_kind(if plan.update_test {
            "lsp_update_test"
        } else {
            "lsp_runnable"
        })
        .with_label(plan.label.clone())
        .with_env(plan.environment.clone());
        let row = self
            .jobs
            .submit(&spec)
            .await
            .map_err(|code| ServiceError::Persistence {
                reason: format!("the run job could not be submitted ({code})"),
            })?;
        let job = self
            .jobs
            .get(&row.id)
            .map_err(|code| ServiceError::Persistence {
                reason: format!("the run job could not be read back ({code})"),
            })?;
        let job_value = serde_json::to_value(&job).map_err(|error| ServiceError::Persistence {
            reason: format!("the run job view is not serialisable: {error}"),
        })?;
        Ok(LspExecuteCommandResponse {
            command: command.to_string(),
            mutating: true,
            result: json!({
                // The engine's own typed run result rides in the opaque `result` value: a job that
                // is already visible through `/v1/jobs`, its exact argv, and the planned label.
                "codedon": {
                    "kind": "job",
                    "update_test": plan.update_test,
                    "argv": plan.argv,
                    "job": job_value,
                }
            }),
            plan: None,
        })
    }

    /// Run one client-side code-lens **debug** runnable: a bounded build, then a real DAP session.
    ///
    /// The command is client-side (`rust-analyzer.debugSingle`), so it is never forwarded to the
    /// language server. The sequence is:
    ///
    /// 1. detect a Rust-capable debug adapter (CodeLLDB, then lldb-dap) through the DAP service;
    ///    nothing installed is the typed `dap_adapter_not_found` refusal, never a guessed debugger;
    /// 2. run the bounded build plan (`cargo test/bench/run` turned into a build with
    ///    `--message-format=json`), capped in time, output and exit status;
    /// 3. resolve the **one** compiled executable cargo reported and prove it is inside the trusted
    ///    workspace (zero/several candidates or an outside program are typed refusals);
    /// 4. start a real DAP `launch` session with the CodeLLDB/lldb-dap configuration shape and
    ///    return the session view, exactly like the Debug dock's create path.
    async fn run_debug(
        &self,
        workspace: &WorkspaceId,
        command: &str,
        plan: &codedon_lsp::DebugPlan,
    ) -> Result<LspExecuteCommandResponse, ServiceError> {
        let refuse = |reason: &str| {
            ServiceError::Lsp(LspError::CommandRefused {
                command: command.to_string(),
                reason: reason.to_string(),
            })
        };
        let summary = self.core.workspace(workspace)?;
        let root = std::path::Path::new(summary.root.path().as_str());
        if let Some(cwd) = &plan.cwd
            && !same_directory(std::path::Path::new(cwd), root)
        {
            return Err(refuse("debug_cwd_outside_workspace"));
        }
        let detection = self.dap.adapters().await;
        let Some(adapter) = crate::debug_lens::select_adapter(&detection.adapters) else {
            return Err(ServiceError::Dap(
                crate::dap::DapServiceError::AdapterNotFound {
                    adapter: crate::debug_lens::RUST_DEBUG_ADAPTERS
                        .first()
                        .copied()
                        .unwrap_or("codelldb")
                        .to_string(),
                    reason: format!(
                        "no Rust debug adapter detected ({}); install CodeLLDB or lldb-dap",
                        crate::debug_lens::RUST_DEBUG_ADAPTERS.join(" or ")
                    ),
                },
            ));
        };
        let adapter_id = adapter.id.clone();
        let Some((program, arguments)) = plan.build_argv.split_first() else {
            return Err(refuse("debug_build_failed"));
        };
        let mut build = tokio::process::Command::new(program);
        build
            .args(arguments)
            .current_dir(root)
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true);
        codedon_core::process::hide_console_tokio(&mut build);
        for (name, value) in &plan.environment {
            build.env(name, value);
        }
        tracing::info!(
            argv = ?plan.build_argv,
            adapter = adapter_id.as_str(),
            "lsp.debug_lens_build"
        );
        let output = match tokio::time::timeout(
            crate::debug_lens::DEBUG_BUILD_TIMEOUT,
            build.output(),
        )
        .await
        {
            Ok(Ok(output)) => output,
            Ok(Err(error)) => {
                tracing::warn!(%error, "lsp.debug_lens_build_spawn_failed");
                return Err(refuse("debug_build_failed"));
            }
            Err(_) => {
                tracing::warn!("lsp.debug_lens_build_timeout");
                return Err(refuse("debug_build_timeout"));
            }
        };
        if output.stdout.len() + output.stderr.len()
            > crate::debug_lens::MAX_DEBUG_BUILD_OUTPUT_BYTES
        {
            return Err(refuse("debug_build_output_too_large"));
        }
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            tracing::warn!(
                status = ?output.status.code(),
                stderr = %stderr.chars().take(2_000).collect::<String>(),
                "lsp.debug_lens_build_failed"
            );
            return Err(refuse("debug_build_failed"));
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        let compiled = crate::debug_lens::executable_from_build(&stdout, plan.wants_test)
            .map_err(|refusal| refuse(refusal.as_str()))?;
        let Some(compiled) = crate::debug_lens::program_inside_workspace(root, &compiled) else {
            return Err(refuse("debug_program_outside_workspace"));
        };
        let config = crate::debug_lens::launch_config(
            &plan.label,
            &compiled,
            &plan.executable_args,
            root,
            &plan.environment,
        );
        let create = codedon_api::DapCreateRequest {
            workspace: workspace.clone(),
            adapter: adapter_id.clone(),
            request: "launch".to_string(),
            config,
            name: Some(plan.label.clone()),
            breakpoints: Vec::new(),
            watches: Vec::new(),
            file: None,
            exception_filters: Vec::new(),
            exception_filter_options: Vec::new(),
            function_breakpoints: Vec::new(),
        };
        let session = self.dap.create(&create).await?;
        let session_value =
            serde_json::to_value(&session).map_err(|error| ServiceError::Persistence {
                reason: format!("the debug session view is not serialisable: {error}"),
            })?;
        Ok(LspExecuteCommandResponse {
            command: command.to_string(),
            mutating: true,
            result: json!({
                "codedon": {
                    "kind": "debug",
                    "adapter": adapter_id,
                    "argv": plan.build_argv,
                    "launch": {
                        "program": compiled.to_string_lossy(),
                        "args": plan.executable_args,
                        "cwd": root.to_string_lossy(),
                    },
                    "session": session_value,
                }
            }),
            plan: None,
        })
    }

    /// `POST /v1/lsp/code_lens/debug/start`: start the Debug lens's bounded build as a durable B3
    /// job and return immediately (`202`).
    ///
    /// The old synchronous path on `execute_command` (`confirm: "debug"`) still exists for
    /// compatibility; this route is the non-blocking product flow. The sequence up to acceptance:
    ///
    /// 1. re-derive the bounded build plan from the lens's own runnable (`codedon_lsp::debug_plan`)
    ///    and require the explicit `confirm: "debug"` token;
    /// 2. detect a Rust-capable adapter **before** any build (nothing installed is the typed
    ///    `dap_adapter_not_found`, exactly like the old path);
    /// 3. submit `kind:"debug_lens"` with the plan's argv/environment and the 180 s build timeout;
    /// 4. record the mapping and spawn the mapper that waits for the job, resolves the compiled
    ///    artifact from the job's bounded log and starts the DAP session at most once.
    ///
    /// A `GET /v1/jobs/{id}` row is the authoritative queued/running/terminal phase; the status
    /// route (`debug_lens_status`) carries the eventual session or typed refusal.
    pub async fn start_debug_lens(
        self: &Arc<Self>,
        request: &LspDebugLensStartRequest,
    ) -> Result<LspDebugLensStartResponse, ServiceError> {
        self.require_trusted(&request.workspace)?;
        let refuse = |reason: &str| {
            ServiceError::Lsp(LspError::CommandRefused {
                command: codedon_lsp::RUST_ANALYZER_DEBUG_SINGLE.to_string(),
                reason: reason.to_string(),
            })
        };
        let plan = debug_plan(&request.arguments).map_err(|reason| refuse(reason.as_str()))?;
        if request.confirm.as_deref() != Some("debug") {
            return Err(ServiceError::Lsp(LspError::ConfirmationRequired {
                command: codedon_lsp::RUST_ANALYZER_DEBUG_SINGLE.to_string(),
            }));
        }
        let summary = self.core.workspace(&request.workspace)?;
        let root = std::path::PathBuf::from(summary.root.path().as_str());
        if let Some(cwd) = &plan.cwd
            && !same_directory(std::path::Path::new(cwd), &root)
        {
            return Err(refuse("debug_cwd_outside_workspace"));
        }
        // The adapter is chosen before the build so a host without CodeLLDB/lldb-dap refuses
        // immediately instead of building for 180 s and then failing.
        let detection = self.dap.adapters().await;
        let Some(adapter) = crate::debug_lens::select_adapter(&detection.adapters) else {
            return Err(ServiceError::Dap(
                crate::dap::DapServiceError::AdapterNotFound {
                    adapter: crate::debug_lens::RUST_DEBUG_ADAPTERS
                        .first()
                        .copied()
                        .unwrap_or("codelldb")
                        .to_string(),
                    reason: format!(
                        "no Rust debug adapter detected ({}); install CodeLLDB or lldb-dap",
                        crate::debug_lens::RUST_DEBUG_ADAPTERS.join(" or ")
                    ),
                },
            ));
        };
        let adapter_id = adapter.id.clone();
        let spec = JobSpec::task(
            Some(request.workspace.clone()),
            plan.build_argv.clone(),
            root.clone(),
            format!("workspace:{}", request.workspace.as_str()),
        )
        // The dedicated kind lets the Jobs panel and the status route tell a debug build apart from
        // an ordinary runnable, without parsing the label.
        .with_kind("debug_lens")
        .with_label(plan.label.clone())
        .with_env(plan.environment.clone())
        .with_timeout(crate::debug_lens::DEBUG_BUILD_TIMEOUT);
        let row = self
            .jobs
            .submit(&spec)
            .await
            .map_err(|code| ServiceError::Persistence {
                reason: format!("the debug-lens build job could not be submitted ({code})"),
            })?;
        let job = self
            .jobs
            .get(&row.id)
            .map_err(|code| ServiceError::Persistence {
                reason: format!("the debug-lens build job could not be read back ({code})"),
            })?;
        let plan_view = LspDebugLensPlanView {
            command: codedon_lsp::RUST_ANALYZER_DEBUG_SINGLE.to_string(),
            label: plan.label.clone(),
            build_argv: plan.build_argv.clone(),
            executable_args: plan.executable_args.clone(),
            wants_test: plan.wants_test,
            cwd: plan.cwd.clone(),
            env_names: plan.environment.keys().cloned().collect(),
            adapter: adapter_id.clone(),
        };
        let build = DebugLensBuild {
            workspace: request.workspace.clone(),
            root,
            wants_test: plan.wants_test,
            adapter: adapter_id,
            label: plan.label.clone(),
            executable_args: plan.executable_args.clone(),
            environment: plan.environment.clone(),
        };
        {
            let mut jobs = self
                .debug_jobs
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            jobs.insert(
                row.id.clone(),
                DebugLensJobState {
                    plan: plan_view.clone(),
                    outcome: DebugLensOutcome::Pending,
                },
            );
        }
        self.spawn_debug_lens_mapper(row.id.clone(), build);
        Ok(LspDebugLensStartResponse {
            job,
            plan: plan_view,
        })
    }

    /// `GET /v1/lsp/code_lens/debug/{id}`: the engine-held mapping for one `debug_lens` job.
    ///
    /// Idempotent by construction: the mapper stores the started session/refusal once, so polling
    /// again returns the same id. When this run holds no mapping (the engine restarted, or the
    /// entry was evicted), the durable job row is authoritative: a settled `succeeded` job can no
    /// longer start a session, so it reports the typed `debug_lens_session_lost` instead of
    /// silently creating a second one. `Ok(None)` means "not a debug-lens job".
    pub fn debug_lens_status(
        &self,
        job: &JobId,
    ) -> Result<Option<LspDebugLensStatusResponse>, ServiceError> {
        {
            let jobs = self
                .debug_jobs
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(state) = jobs.get(job) {
                return Ok(Some(LspDebugLensStatusResponse {
                    job: job.as_str().to_string(),
                    plan: Some(state.plan.clone()),
                    outcome: debug_lens_outcome_view(&state.outcome),
                }));
            }
        }
        let view = match self.jobs.get(job) {
            Ok(view) => view,
            Err(ErrorCode::JobNotFound) => return Ok(None),
            Err(code) => {
                return Err(ServiceError::Persistence {
                    reason: format!("the job row could not be read ({code})"),
                });
            }
        };
        if view.kind != "debug_lens" {
            return Ok(None);
        }
        // No mapping in this engine run: map the durable phase as honestly as it allows. A
        // succeeded build whose mapper is gone (restart) is never re-run implicitly.
        let outcome = match JobPhase::parse(&view.phase) {
            Ok(JobPhase::Queued | JobPhase::Running) => DebugLensOutcome::Pending,
            Ok(JobPhase::Failed) => {
                if view.error.as_deref() == Some(codedon_jobs::runner::TIMEOUT_ERROR) {
                    DebugLensOutcome::Failed {
                        refusal: "debug_build_timeout".to_string(),
                        message: "the bounded cargo build timed out".to_string(),
                    }
                } else {
                    DebugLensOutcome::Failed {
                        refusal: "debug_build_failed".to_string(),
                        message: view.error.clone().unwrap_or_else(|| {
                            "the cargo build failed before a debuggee was produced".to_string()
                        }),
                    }
                }
            }
            Ok(JobPhase::Cancelled) => DebugLensOutcome::Cancelled,
            Ok(JobPhase::Interrupted) => DebugLensOutcome::Interrupted,
            Ok(JobPhase::Succeeded) | Err(_) => DebugLensOutcome::Refused {
                refusal: "debug_lens_session_lost".to_string(),
                message: "the build settled but this engine run no longer holds its mapping (the \
                          engine restarted); start the debug lens again"
                    .to_string(),
            },
        };
        Ok(Some(LspDebugLensStatusResponse {
            job: job.as_str().to_string(),
            plan: None,
            outcome: debug_lens_outcome_view(&outcome),
        }))
    }

    /// Spawn the one mapper task for a started Debug-lens job.
    fn spawn_debug_lens_mapper(self: &Arc<Self>, job: JobId, build: DebugLensBuild) {
        let jobs = Arc::clone(&self.jobs);
        let dap = Arc::clone(&self.dap);
        let states = Arc::clone(&self.debug_jobs);
        tokio::spawn(async move {
            let outcome = crate::services::await_debug_lens_job(&jobs, &job).await;
            let outcome = match outcome {
                DebugLensJobPoll::Settled(view) => {
                    crate::services::map_debug_lens_settled(&jobs, &dap, &job, &build, &view).await
                }
                DebugLensJobPoll::Unsettled => DebugLensOutcome::Failed {
                    refusal: "debug_build_unsettled".to_string(),
                    message: "the debug build did not settle within its bounded window; the job \
                              row in the Jobs panel is authoritative"
                        .to_string(),
                },
            };
            states
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .set_outcome(&job, outcome);
        });
    }

    /// `POST /v1/lsp/diagnostics`: one `textDocument/diagnostic` pull.
    ///
    /// A push-only server answers `supported: false` (the UI keeps the `publishDiagnostics` stream);
    /// that is a fallback, not an error. A malformed report is a typed failure: an empty "all
    /// fixed" result would clear real diagnostics.
    pub async fn pull_diagnostics(
        &self,
        request: &LspPullDiagnosticsRequest,
    ) -> Result<LspPullDiagnosticsResponse, ServiceError> {
        self.require_trusted(&request.workspace)?;
        let language = Self::language_of(&request.path);
        let pool = self.pool(&request.workspace)?;
        let client = pool.ensure_for_language(&language).await?;
        if !client.supports_pull_diagnostics() {
            return Ok(LspPullDiagnosticsResponse {
                supported: false,
                document_version: request.version,
                result_id: None,
                diagnostics: Vec::new(),
                truncated: false,
                unchanged: false,
            });
        }
        let uri = self.uri_for(&request.workspace, &request.path)?;
        self.open_document(
            &request.workspace,
            &request.path,
            request.version,
            request.text.as_deref(),
            &client,
            &uri,
            &language,
        )
        .await?;
        let document_version = request.version.or_else(|| {
            self.documents
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&(request.workspace.clone(), request.path.clone()))
                .map(|(_, version)| *version)
        });
        let mut params = json!({ "textDocument": { "uri": uri } });
        if let Some(previous) = &request.previous_result_id {
            params["previousResultId"] = json!(previous);
        }
        let result = client
            .request_document_retrying(
                "textDocument/diagnostic",
                params,
                &uri,
                std::time::Duration::from_millis(
                    self.effective_config(&request.workspace)?
                        .deadlines
                        .interactive_ms,
                ),
            )
            .await?;
        let report = pull_diagnostics_from_value(&result).map_err(|reason| LspError::Rpc {
            method: "textDocument/diagnostic".to_string(),
            error: codedon_lsp::ResponseError {
                code: -32000,
                message: reason,
                data: None,
            },
        })?;
        Ok(LspPullDiagnosticsResponse {
            supported: true,
            document_version,
            result_id: report.result_id,
            diagnostics: report
                .diagnostics
                .into_iter()
                .map(|diagnostic| LspPullDiagnosticView {
                    range: LspRange {
                        start: LspPosition {
                            line: diagnostic.range.start.line,
                            character: diagnostic.range.start.character,
                        },
                        end: LspPosition {
                            line: diagnostic.range.end.line,
                            character: diagnostic.range.end.character,
                        },
                    },
                    severity: diagnostic.severity,
                    source: diagnostic.source,
                    code: diagnostic.code,
                    message: diagnostic.message,
                })
                .collect(),
            truncated: report.truncated,
            unchanged: report.unchanged,
        })
    }

    fn pool(&self, workspace: &WorkspaceId) -> Result<Arc<LspPool>, ServiceError> {
        {
            let pools = self.pools.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(pool) = pools.get(workspace) {
                return Ok(Arc::clone(pool));
            }
        }
        let summary = self.core.workspace(workspace)?;
        let pool = LspPool::new(
            summary.root.path().clone(),
            self.effective_config(workspace)?,
        );
        let core = Arc::clone(&self.core);
        let workspace_events = workspace.clone();
        let root = summary.root.path().clone();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<PoolDiagnostics>();
        pool.set_diagnostics_sink(tx);
        tokio::spawn(async move {
            while let Some(batch) = rx.recv().await {
                let path = file_uri_to_path(&batch.event.uri)
                    .and_then(|path| {
                        path.strip_prefix(std::path::Path::new(root.as_str()))
                            .ok()
                            .map(|relative| {
                                relative
                                    .components()
                                    .map(|component| {
                                        component.as_os_str().to_string_lossy().to_string()
                                    })
                                    .collect::<Vec<_>>()
                                    .join("/")
                            })
                    })
                    .and_then(|relative| RootRelativePath::parse(&relative).ok());
                let diagnostics: Vec<Value> = batch
                    .event
                    .diagnostics
                    .iter()
                    .map(|diagnostic| {
                        json!({
                            "range": {
                                "start": {
                                    "line": diagnostic.range.start.line,
                                    "character": diagnostic.range.start.character,
                                },
                                "end": {
                                    "line": diagnostic.range.end.line,
                                    "character": diagnostic.range.end.character,
                                },
                            },
                            "severity": diagnostic.severity.map(|severity| serde_json::to_value(severity).unwrap_or(Value::Null)),
                            "source": diagnostic.source.clone(),
                            "code": diagnostic.code.as_ref().map(|code| match code {
                                lsp_types::NumberOrString::Number(number) => number.to_string(),
                                lsp_types::NumberOrString::String(text) => text.clone(),
                            }),
                            "message": diagnostic.message.clone(),
                        })
                    })
                    .collect();
                let _ = core.bus().publish_payload(
                    EventType::LspDiagnostics,
                    Some(workspace_events.clone()),
                    json!({
                        "workspace": workspace_events.as_str(),
                        "server": batch.server,
                        "path": path.as_ref().map(RootRelativePath::as_str),
                        "document_version": batch.event.version,
                        "diagnostics": diagnostics,
                        "truncated": batch.event.truncated,
                    }),
                );
            }
        });
        self.pools
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(workspace.clone(), Arc::clone(&pool));
        Ok(pool)
    }

    fn require_trusted(&self, workspace: &WorkspaceId) -> Result<(), ServiceError> {
        let summary = self.core.workspace(workspace)?;
        if !summary.trusted {
            return Err(ServiceError::WorkspaceNotTrusted);
        }
        Ok(())
    }

    fn language_of(path: &RootRelativePath) -> String {
        codedon_index::Language::detect(path).id().to_string()
    }

    /// `GET /v1/lsp/servers`.
    pub async fn servers(
        &self,
        workspace: &WorkspaceId,
        language: Option<&str>,
    ) -> Result<LspServersResponse, ServiceError> {
        self.core.workspace(workspace)?;
        let language = language.map(str::to_string);
        let pool = self.pool(workspace)?;
        let entries = tokio::task::spawn_blocking(move || pool.entries(language.as_deref()))
            .await
            .map_err(|error| LspError::Spawn {
                reason: error.to_string(),
            })?;
        Ok(LspServersResponse {
            servers: entries.into_iter().map(server_view).collect(),
        })
    }

    /// `POST /v1/lsp/servers/{id}/restart`.
    pub async fn restart(
        &self,
        workspace: &WorkspaceId,
        id: &str,
    ) -> Result<LspRestartResponse, ServiceError> {
        self.require_trusted(workspace)?;
        let pool = self.pool(workspace)?;
        pool.restart(id).await?;
        // The new process never saw the old process's `did_open`s (see `restart_running`).
        self.forget_documents(Some(workspace));
        let entries = pool.entries(None);
        let server = entries
            .into_iter()
            .find(|entry| entry.id == id)
            .ok_or_else(|| LspError::ServerNotFound { id: id.to_string() })?;
        Ok(LspRestartResponse {
            server: server_view(server),
        })
    }

    /// `POST /v1/lsp/did_open`.
    pub async fn did_open(&self, request: &LspDidOpenRequest) -> Result<(), ServiceError> {
        self.require_trusted(&request.workspace)?;
        let pool = self.pool(&request.workspace)?;
        let client = pool.ensure_for_language(&request.language).await?;
        let uri = self.uri_for(&request.workspace, &request.path)?;
        client.did_open(&uri, &request.language, request.version, &request.text);
        self.documents
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                (request.workspace.clone(), request.path.clone()),
                (request.language.clone(), request.version),
            );
        Ok(())
    }

    /// `POST /v1/lsp/did_change`.
    pub async fn did_change(&self, request: &LspDidChangeRequest) -> Result<(), ServiceError> {
        self.require_trusted(&request.workspace)?;
        let language = self
            .documents
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&(request.workspace.clone(), request.path.clone()))
            .map(|(language, _)| language.clone())
            .unwrap_or_else(|| Self::language_of(&request.path));
        let pool = self.pool(&request.workspace)?;
        let client = pool.ensure_for_language(&language).await?;
        let uri = self.uri_for(&request.workspace, &request.path)?;
        // After a server restart the engine's bookkeeping is dropped on purpose; the UI may still
        // send a change for a document the new process has not seen. `didChange` for an unopened
        // document is a protocol violation (a real server answers `ContentModified`), so open it.
        let tracked = client.document_text(&uri).is_some()
            && self
                .documents
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains_key(&(request.workspace.clone(), request.path.clone()));
        if tracked {
            client.did_change_full(&uri, request.version, &request.text);
        } else {
            client.did_open(&uri, &language, request.version, &request.text);
        }
        self.documents
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                (request.workspace.clone(), request.path.clone()),
                (language, request.version),
            );
        Ok(())
    }

    /// `POST /v1/lsp/did_close`.
    pub async fn did_close(&self, request: &LspDidCloseRequest) -> Result<(), ServiceError> {
        let pool = self.pool(&request.workspace)?;
        let uri = self.uri_for(&request.workspace, &request.path)?;
        let language = self
            .documents
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&(request.workspace.clone(), request.path.clone()))
            .map(|(language, _)| language)
            .unwrap_or_else(|| Self::language_of(&request.path));
        if let Ok(client) = pool.ensure_for_language(&language).await {
            client.did_close(&uri);
        }
        self.semantic_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&(request.workspace.clone(), request.path.clone()));
        Ok(())
    }

    /// `POST /v1/lsp/request`: one method hop.
    pub async fn request(&self, request: &LspRequest) -> Result<LspRequestResponse, ServiceError> {
        self.require_trusted(&request.workspace)?;
        let language = Self::language_of(&request.path);
        let pool = self.pool(&request.workspace)?;
        // Schema revision 26: a capability probe rather than a document verb. The server's own
        // `signatureHelpProvider.triggerCharacters` are read through the same generic route (no new
        // route or wire type): the editor triggers on the server's characters, not a hard-coded set.
        if request.method == "signatureTriggers" {
            let client = pool.ensure_for_language(&language).await?;
            let triggers = client
                .signature_help_trigger_characters()
                .unwrap_or_default();
            return Ok(LspRequestResponse {
                result: json!({
                    "supported": !triggers.is_empty(),
                    "triggerCharacters": triggers,
                }),
                cancelled: false,
                duration_ms: 0,
            });
        }
        let client = pool.ensure_for_language(&language).await?;
        let uri = self.uri_for(&request.workspace, &request.path)?;
        self.ensure_document_open(&request.workspace, request, &client, &uri, &language)
            .await?;
        let method = format!("textDocument/{}", normalize_method(&request.method)?);
        require_capability(&client, &method)?;
        let params = request_params(&uri, request)?;
        let started = Instant::now();
        let result = client
            .request_document_retrying(
                &method,
                params,
                &uri,
                std::time::Duration::from_millis(
                    self.effective_config(&request.workspace)?
                        .deadlines
                        .interactive_ms,
                ),
            )
            .await;
        let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        // A real server may advertise a provider and still answer `MethodNotFound` for a particular
        // document (a language without that feature, a file outside its project). That is the same
        // product answer as a missing capability — a typed refusal — not an opaque server failure.
        let result = result.map_err(|error| {
            if error.is_method_not_found() {
                ServiceError::Lsp(LspError::CapabilityMissing {
                    method: method.clone(),
                })
            } else {
                ServiceError::Lsp(error)
            }
        })?;
        Ok(LspRequestResponse {
            result,
            cancelled: false,
            duration_ms,
        })
    }

    async fn ensure_document_open(
        &self,
        workspace: &WorkspaceId,
        request: &LspRequest,
        client: &LspClient,
        uri: &str,
        language: &str,
    ) -> Result<(), ServiceError> {
        {
            let documents = self
                .documents
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            // Both sides must agree: the engine's bookkeeping *and* the live client's own document
            // table. A restart or a crash replaces the process (whose table is empty) while the
            // engine's map survives, so trusting the map alone sends `didChange`/requests for a
            // document the current process has never opened (rust-analyzer answers
            // `ContentModified` forever).
            if documents.contains_key(&(workspace.clone(), request.path.clone()))
                && client.document_text(uri).is_some()
            {
                return Ok(());
            }
        }
        let text = match &request.text {
            Some(text) => text.clone(),
            None => {
                let read = self.core.read(workspace, &request.path, None)?;
                read.content
            }
        };
        let version = request.version.unwrap_or(1);
        client.did_open(uri, language, version, &text);
        self.documents
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                (workspace.clone(), request.path.clone()),
                (language.to_string(), version),
            );
        Ok(())
    }

    /// `POST /v1/lsp/edit/preview`.
    #[allow(clippy::mutable_key_type)] // lsp-types' `Uri` holds an atomically-refcounted string
    pub async fn preview(
        &self,
        request: &LspEditPreviewRequest,
    ) -> Result<LspEditPlanView, ServiceError> {
        self.require_trusted(&request.workspace)?;
        let language = Self::language_of(&request.path);
        let pool = self.pool(&request.workspace)?;
        let client = pool.ensure_for_language(&language).await?;
        let uri = self.uri_for(&request.workspace, &request.path)?;
        let summary = self.core.workspace(&request.workspace)?;
        let fs = self.core.workspace_boundary(&request.workspace)?;
        // The edit request must describe the text the server holds. When the live client has the
        // document, keep it in sync with a `didChange` rather than a second `didOpen` (a duplicate
        // `didOpen` for an open document is a protocol violation; the old code sent one on every
        // preview). When it does not (a restart dropped the bookkeeping) read the file and open it.
        let existing = client.document_text(&uri);
        let text = match &existing {
            Some(text) => text.clone(),
            None => {
                self.core
                    .read(&request.workspace, &request.path, None)?
                    .content
            }
        };
        let version = request_version(&self.documents, &request.workspace, &request.path);
        if existing.is_some() {
            client.did_change_full(&uri, version, &text);
        } else {
            client.did_open(&uri, &language, version, &text);
        }
        self.documents
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                (request.workspace.clone(), request.path.clone()),
                (language.clone(), version),
            );
        let deadline = std::time::Duration::from_millis(
            self.effective_config(&request.workspace)?.deadlines.edit_ms,
        );
        let (title, edit) = match request.action.as_str() {
            "rename" => {
                let position = request
                    .position
                    .ok_or_else(|| LspError::EditTargetRefused {
                        path: request.path.as_str().to_string(),
                        reason: "missing_position".to_string(),
                    })?;
                let new_name =
                    request
                        .new_name
                        .clone()
                        .ok_or_else(|| LspError::EditTargetRefused {
                            path: request.path.as_str().to_string(),
                            reason: "missing_new_name".to_string(),
                        })?;
                let result = client
                    .request_document_retrying(
                        "textDocument/rename",
                        json!({
                            "textDocument": { "uri": uri },
                            "position": { "line": position.line, "character": position.character },
                            "newName": new_name,
                        }),
                        &uri,
                        deadline,
                    )
                    .await?;
                let edit: lsp_types::WorkspaceEdit =
                    serde_json::from_value(result).map_err(|error| LspError::Rpc {
                        method: "textDocument/rename".to_string(),
                        error: codedon_lsp::ResponseError {
                            code: -32000,
                            message: format!("the server's WorkspaceEdit is not usable: {error}"),
                            data: None,
                        },
                    })?;
                (
                    format!(
                        "Rename to `{}`",
                        request.new_name.clone().unwrap_or_default()
                    ),
                    edit,
                )
            }
            "format" => {
                let result = client
                    .request_document_retrying(
                        "textDocument/formatting",
                        json!({
                            "textDocument": { "uri": uri },
                            "options": { "tabSize": 4, "insertSpaces": true },
                        }),
                        &uri,
                        deadline,
                    )
                    .await?;
                let edits: Vec<lsp_types::TextEdit> =
                    serde_json::from_value(result).unwrap_or_default();
                let mut changes = std::collections::HashMap::new();
                if !edits.is_empty() {
                    changes.insert(
                        uri.parse::<lsp_types::Uri>()
                            .map_err(|_| LspError::EditTargetRefused {
                                path: request.path.as_str().to_string(),
                                reason: "invalid_uri".to_string(),
                            })?,
                        edits,
                    );
                }
                (
                    "Format document".to_string(),
                    lsp_types::WorkspaceEdit {
                        changes: Some(changes),
                        document_changes: None,
                        change_annotations: None,
                    },
                )
            }
            "code_action" => {
                let analysis_uri: lsp_types::Uri =
                    uri.parse().map_err(|_| LspError::EditTargetRefused {
                        path: request.path.as_str().to_string(),
                        reason: "invalid_uri".to_string(),
                    })?;
                let result = client
                    .request_document_retrying(
                        "textDocument/codeAction",
                        json!({
                            "textDocument": { "uri": uri },
                            "range": range_json(request.range, request.position),
                            "context": request.context.clone().unwrap_or_else(|| json!({"diagnostics": []})),
                        }),
                        &uri,
                        deadline,
                    )
                    .await?;
                let actions: Vec<Value> = serde_json::from_value(result).unwrap_or_default();
                let index = usize::try_from(request.index.unwrap_or(0)).unwrap_or(0);
                let action = actions
                    .get(index)
                    .ok_or_else(|| LspError::EditTargetRefused {
                        path: request.path.as_str().to_string(),
                        reason: "unknown_code_action".to_string(),
                    })?;
                let edit_value =
                    action
                        .get("edit")
                        .cloned()
                        .ok_or_else(|| LspError::EditTargetRefused {
                            path: analysis_uri.as_str().to_string(),
                            reason: "code_action_without_edit".to_string(),
                        })?;
                let edit: lsp_types::WorkspaceEdit =
                    serde_json::from_value(edit_value).map_err(|error| LspError::Rpc {
                        method: "textDocument/codeAction".to_string(),
                        error: codedon_lsp::ResponseError {
                            code: -32000,
                            message: format!("the action's edit is not usable: {error}"),
                            data: None,
                        },
                    })?;
                (
                    action
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("Code action")
                        .to_string(),
                    edit,
                )
            }
            "inlay_hint" => {
                // Schema revision 26: an inlay hint that carries `textEdits` is acceptable. The
                // engine re-requests the hint at the caller's position (a hint the server no longer
                // offers is never accepted from a stale UI), and turns its edits into the ordinary
                // preview plan: the caller still calls `edit/apply` to write.
                let position = request
                    .position
                    .ok_or_else(|| LspError::EditTargetRefused {
                        path: request.path.as_str().to_string(),
                        reason: "missing_position".to_string(),
                    })?;
                let result = client
                    .request_document_retrying(
                        "textDocument/inlayHint",
                        json!({
                            "textDocument": { "uri": uri },
                            "range": {
                                "start": { "line": position.line, "character": position.character },
                                "end": { "line": position.line, "character": position.character },
                            },
                        }),
                        &uri,
                        deadline,
                    )
                    .await?;
                match inlay_hint_edits_at(&result, position.line, position.character) {
                    InlayHintEditLookup::Found(edits) => {
                        let target: lsp_types::Uri =
                            uri.parse().map_err(|_| LspError::EditTargetRefused {
                                path: request.path.as_str().to_string(),
                                reason: "invalid_uri".to_string(),
                            })?;
                        let mut changes = std::collections::HashMap::new();
                        changes.insert(target, edits);
                        (
                            "Accept inlay hint".to_string(),
                            lsp_types::WorkspaceEdit {
                                changes: Some(changes),
                                document_changes: None,
                                change_annotations: None,
                            },
                        )
                    }
                    InlayHintEditLookup::NoEdits => {
                        return Err(ServiceError::Lsp(LspError::EditTargetRefused {
                            path: request.path.as_str().to_string(),
                            reason: "inlay_hint_without_edit".to_string(),
                        }));
                    }
                    InlayHintEditLookup::NoHint => {
                        return Err(ServiceError::Lsp(LspError::EditTargetRefused {
                            path: request.path.as_str().to_string(),
                            reason: "no_inlay_hint".to_string(),
                        }));
                    }
                }
            }
            other => {
                return Err(ServiceError::Lsp(LspError::CapabilityMissing {
                    method: other.to_string(),
                }));
            }
        };
        let plan = self.plans.preview(summary.root.path(), &fs, title, &edit)?;
        Ok(plan_view(&plan))
    }

    /// `POST /v1/lsp/edit/apply`.
    pub async fn apply(
        &self,
        request: &LspEditApplyRequest,
    ) -> Result<LspEditApplyResponse, ServiceError> {
        self.require_trusted(&request.workspace)?;
        let fs = self.core.workspace_boundary(&request.workspace)?;
        let summary = self.core.workspace(&request.workspace)?;
        let outcome = self
            .plans
            .apply(summary.root.path(), &fs, &request.plan_id)?;
        Ok(LspEditApplyResponse {
            applied: outcome.applied,
            unchanged: outcome.unchanged,
        })
    }

    /// Shut every server down (engine shutdown / workspace close).
    pub async fn shutdown(&self) {
        let pools: Vec<Arc<LspPool>> = {
            let pools = self.pools.lock().unwrap_or_else(PoisonError::into_inner);
            pools.values().cloned().collect()
        };
        for pool in pools {
            pool.shutdown_all().await;
        }
        self.semantic_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    fn uri_for(
        &self,
        workspace: &WorkspaceId,
        path: &RootRelativePath,
    ) -> Result<String, ServiceError> {
        let summary = self.core.workspace(workspace)?;
        // A root-relative path uses `/` as its canonical separator; joining it as one Windows
        // component would be refused, so join it as a native path (Path understands `/`).
        let absolute = std::path::PathBuf::from(summary.root.path().as_str()).join(path.as_str());
        Ok(codedon_lsp::path_to_file_uri(&absolute))
    }
}

type DocumentVersions = Mutex<HashMap<(WorkspaceId, RootRelativePath), (String, i64)>>;

/// What the Debug-lens mapper observed while waiting for its build job.
enum DebugLensJobPoll {
    /// The job reached a terminal phase (the job view is the authoritative row).
    Settled(Box<codedon_api::JobView>),
    /// The bounded wait expired or the job disappeared from the store without settling.
    Unsettled,
}

/// Wait for one `debug_lens` job to settle through the public job projection.
///
/// A 500 ms poll keeps the mapper cheap: the runner's own `wait_for` polls at 10 ms, which is right
/// for a caller about to use the row and wrong for a job that can spend minutes queued behind other
/// work. The wait bound is [`DEBUG_LENS_WAIT_MAX`]; the cargo build's own timeout is the plan's.
async fn await_debug_lens_job(jobs: &crate::b3::jobs::JobService, job: &JobId) -> DebugLensJobPoll {
    let deadline = tokio::time::Instant::now() + DEBUG_LENS_WAIT_MAX;
    loop {
        match jobs.get(job) {
            Ok(view) => {
                if JobPhase::parse(&view.phase).is_ok_and(JobPhase::is_terminal) {
                    return DebugLensJobPoll::Settled(Box::new(view));
                }
            }
            Err(ErrorCode::JobNotFound) => return DebugLensJobPoll::Unsettled,
            Err(_) => {
                // A transient read failure: the durable row may still be there on the next tick.
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return DebugLensJobPoll::Unsettled;
        }
        tokio::time::sleep(DEBUG_LENS_POLL).await;
    }
}

/// Map one settled `debug_lens` job to a DAP session or a typed refusal.
///
/// A failed/cancelled/interrupted build never starts a session. A successful build's bounded job
/// log is parsed with the same artifact rule the synchronous path uses
/// ([`crate::debug_lens::executable_from_job_log`] → [`crate::debug_lens::compiled_artifacts`]); the
/// one executable is canonicalised inside the trusted workspace and launched through the same DAP
/// service the Debug dock uses. The mapper runs exactly once per job.
async fn map_debug_lens_settled(
    jobs: &crate::b3::jobs::JobService,
    dap: &Arc<crate::dap::DapService>,
    job: &JobId,
    build: &DebugLensBuild,
    view: &codedon_api::JobView,
) -> DebugLensOutcome {
    match JobPhase::parse(&view.phase) {
        Ok(JobPhase::Succeeded) => {}
        Ok(JobPhase::Failed) => {
            if view.error.as_deref() == Some(codedon_jobs::runner::TIMEOUT_ERROR) {
                return DebugLensOutcome::Failed {
                    refusal: "debug_build_timeout".to_string(),
                    message: "the bounded cargo build timed out; no debug session was started"
                        .to_string(),
                };
            }
            return DebugLensOutcome::Failed {
                refusal: "debug_build_failed".to_string(),
                message: view.error.clone().unwrap_or_else(|| {
                    "the cargo build failed; no debug session was started".to_string()
                }),
            };
        }
        Ok(JobPhase::Cancelled) => return DebugLensOutcome::Cancelled,
        Ok(JobPhase::Interrupted) => return DebugLensOutcome::Interrupted,
        // An unsettled/invalid phase cannot be mapped to a session; the job row is authoritative.
        Ok(JobPhase::Queued | JobPhase::Running) | Err(_) => {
            return DebugLensOutcome::Failed {
                refusal: "debug_build_unsettled".to_string(),
                message: "the debug build is not in a settled phase; no debug session was started"
                    .to_string(),
            };
        }
    }
    // The runner finishes the log before it commits the terminal phase, so the retained log is
    // complete (or explicitly truncated) by now.
    let log_path = jobs.log_file(job);
    let read = tokio::task::spawn_blocking(move || {
        let meta = codedon_jobs::log::log_meta(&log_path);
        let text = std::fs::read_to_string(&log_path);
        (meta, text)
    })
    .await;
    let (meta, text) = match read {
        Ok(pair) => pair,
        Err(error) => {
            return DebugLensOutcome::Failed {
                refusal: "debug_build_failed".to_string(),
                message: format!("the build's job log could not be read back: {error}"),
            };
        }
    };
    let truncated = match meta {
        Ok((_, truncated)) => truncated,
        Err(error) => {
            return DebugLensOutcome::Failed {
                refusal: "debug_build_failed".to_string(),
                message: format!("the build's job log metadata could not be read: {error}"),
            };
        }
    };
    let text = match text {
        Ok(text) => text,
        Err(error) => {
            return DebugLensOutcome::Failed {
                refusal: "debug_build_failed".to_string(),
                message: format!("the build's job log could not be read: {error}"),
            };
        }
    };
    let executable =
        match crate::debug_lens::executable_from_job_log(&text, truncated, build.wants_test) {
            Ok(executable) => executable,
            Err(refusal) => {
                return DebugLensOutcome::Refused {
                    refusal: refusal.as_str().to_string(),
                    message: debug_target_message(refusal),
                };
            }
        };
    let Some(program) = crate::debug_lens::program_inside_workspace(&build.root, &executable)
    else {
        return DebugLensOutcome::Refused {
            refusal: "debug_program_outside_workspace".to_string(),
            message: "the compiled artifact is outside the trusted workspace".to_string(),
        };
    };
    let config = crate::debug_lens::launch_config(
        &build.label,
        &program,
        &build.executable_args,
        &build.root,
        &build.environment,
    );
    let create = DapCreateRequest {
        workspace: build.workspace.clone(),
        adapter: build.adapter.clone(),
        request: "launch".to_string(),
        config,
        name: Some(build.label.clone()),
        breakpoints: Vec::new(),
        watches: Vec::new(),
        file: None,
        exception_filters: Vec::new(),
        exception_filter_options: Vec::new(),
        function_breakpoints: Vec::new(),
    };
    match dap.create(&create).await {
        Ok(session) => DebugLensOutcome::Started(Box::new(session)),
        Err(error) => {
            // The typed DAP refusal (no adapter installed / no session slot / a refused launch)
            // is reported as the same typed token the synchronous path used.
            let refusal = if matches!(&error, crate::dap::DapServiceError::AdapterNotFound { .. }) {
                "dap_adapter_not_found"
            } else {
                "debug_session_failed"
            };
            DebugLensOutcome::Refused {
                refusal: refusal.to_string(),
                message: error.to_string(),
            }
        }
    }
}

fn request_version(
    documents: &DocumentVersions,
    workspace: &WorkspaceId,
    path: &RootRelativePath,
) -> i64 {
    documents
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&(workspace.clone(), path.clone()))
        .map(|(_, version)| *version)
        .unwrap_or(1)
}

fn normalize_method(method: &str) -> Result<&'static str, ServiceError> {
    Ok(match method {
        "hover" => "hover",
        "completion" => "completion",
        "signature" => "signatureHelp",
        "definition" => "definition",
        "references" => "references",
        "documentSymbol" => "documentSymbol",
        "formatting" => "formatting",
        // Phase B8.5: the code-action list is a first-class generic request, so the shell can show
        // the actions and preview the chosen index (the edit routes only carry the index).
        "codeAction" => "codeAction",
        // B8.5 follow-up: code lenses are cheap as a read-only list (the commands they carry are
        // not executed: `workspace/executeCommand` is outside this surface), so they join the
        // document-scoped generic table without a dedicated route.
        "codeLens" => "codeLens",
        other => {
            return Err(ServiceError::Lsp(LspError::CapabilityMissing {
                method: other.to_string(),
            }));
        }
    })
}

fn require_capability(client: &LspClient, method: &str) -> Result<(), ServiceError> {
    let capabilities = client.capabilities().ok_or_else(|| {
        ServiceError::Lsp(LspError::CapabilityMissing {
            method: method.to_string(),
        })
    })?;
    let present = match method {
        "textDocument/hover" => capabilities.hover_provider.is_some(),
        "textDocument/completion" => capabilities.completion_provider.is_some(),
        "textDocument/signatureHelp" => capabilities.signature_help_provider.is_some(),
        "textDocument/definition" => capabilities.definition_provider.is_some(),
        "textDocument/references" => capabilities.references_provider.is_some(),
        "textDocument/documentSymbol" => capabilities.document_symbol_provider.is_some(),
        "textDocument/formatting" => capabilities.document_formatting_provider.is_some(),
        "textDocument/codeAction" => capabilities.code_action_provider.is_some(),
        "textDocument/codeLens" => capabilities.code_lens_provider.is_some(),
        _ => true,
    };
    if present {
        Ok(())
    } else {
        Err(ServiceError::Lsp(LspError::CapabilityMissing {
            method: method.to_string(),
        }))
    }
}

fn request_params(uri: &str, request: &LspRequest) -> Result<Value, ServiceError> {
    let position = request.position;
    let position_json =
        position.map(|position| json!({ "line": position.line, "character": position.character }));
    Ok(match request.method.as_str() {
        "hover" | "signature" | "definition" => json!({
            "textDocument": { "uri": uri },
            "position": position_json.ok_or_else(|| LspError::EditTargetRefused {
                path: uri.to_string(),
                reason: "missing_position".to_string(),
            })?,
        }),
        "references" => json!({
            "textDocument": { "uri": uri },
            "position": position_json.ok_or_else(|| LspError::EditTargetRefused {
                path: uri.to_string(),
                reason: "missing_position".to_string(),
            })?,
            "context": request
                .context
                .clone()
                .unwrap_or_else(|| json!({ "includeDeclaration": true })),
        }),
        "completion" => json!({
            "textDocument": { "uri": uri },
            "position": position_json.unwrap_or_else(|| json!({"line": 0, "character": 0})),
            "context": request
                .context
                .clone()
                .unwrap_or_else(|| json!({ "triggerKind": 1 })),
        }),
        "documentSymbol" => json!({ "textDocument": { "uri": uri } }),
        "formatting" => json!({
            "textDocument": { "uri": uri },
            "options": { "tabSize": 4, "insertSpaces": true },
        }),
        "codeAction" => json!({
            "textDocument": { "uri": uri },
            // The editor sends the selection: a collapsed cursor cannot express a refactor of a
            // selected range (B8.5's follow-up fixed the collapsed-range limit).
            "range": range_json(request.range, request.position),
            "context": request
                .context
                .clone()
                .unwrap_or_else(|| json!({ "diagnostics": [] })),
        }),
        "codeLens" => json!({ "textDocument": { "uri": uri } }),
        _ => Value::Null,
    })
}

fn range_json(range: Option<LspRange>, position: Option<LspPosition>) -> Value {
    let position = position.unwrap_or(LspPosition {
        line: 0,
        character: 0,
    });
    let range = range.unwrap_or(LspRange {
        start: position,
        end: position,
    });
    json!({
        "start": { "line": range.start.line, "character": range.start.character },
        "end": { "line": range.end.line, "character": range.end.character },
    })
}

/// The whole document as a UTF-16 range (a range-only semantic-token server's request).
fn full_document_range(text: &str) -> Value {
    let line = u32::try_from(text.matches('\n').count()).unwrap_or(u32::MAX);
    let character = u32::try_from(
        text.rsplit('\n')
            .next()
            .unwrap_or_default()
            .encode_utf16()
            .count(),
    )
    .unwrap_or(u32::MAX);
    json!({
        "start": { "line": 0, "character": 0 },
        "end": { "line": line, "character": character },
    })
}

const LSP_CONFIG_FILE: &str = "lsp.json";
/// The workspace-scope configuration file (relative to the workspace root).
const WORKSPACE_CONFIG_PATH: &str = ".codedon/lsp.json";
/// The workspace config file name inside `.codedon`.
const WORKSPACE_CONFIG_FILE: &str = "lsp.json";
/// How often the configuration watcher samples the layer files (schema revision 26).
const CONFIG_WATCH_POLL: std::time::Duration = std::time::Duration::from_millis(200);
/// How much quiet time a changed file must show before the watcher applies it (debounce).
const CONFIG_WATCH_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(250);

/// One watcher sample: a content fingerprint per watched file (`0` = absent).
#[derive(Debug, Clone, PartialEq, Eq)]
struct WatchedConfig {
    /// The user layer (`<data>/lsp.json`).
    user: u64,
    /// One fingerprint per workspace's `.codedon/lsp.json`.
    workspaces: HashMap<WorkspaceId, u64>,
}

/// The watcher's debounce state machine (pure, so the timing rule is unit-tested).
#[derive(Debug, Default)]
struct ConfigWatchDebounce {
    /// The last sample the watcher settled on (the file state the service's memory reflects).
    last: Option<WatchedConfig>,
    /// A changed sample that is waiting to become stable.
    candidate: Option<WatchedConfig>,
    /// When the candidate was first observed.
    candidate_since: Option<Instant>,
}

impl ConfigWatchDebounce {
    /// Feed one sample; `true` means "the changed sample stayed stable for the debounce window".
    ///
    /// A sample that differs from the last settled one starts (or restarts) the debounce; a stable
    /// sample that is still the candidate only fires after [`CONFIG_WATCH_DEBOUNCE`]. This is what
    /// keeps an editor's multi-write (truncate + write, or several settings changes in a row) from
    /// restarting a server per write.
    fn observe(&mut self, sample: WatchedConfig, now: Instant) -> bool {
        match &self.last {
            None => {
                self.last = Some(sample);
                false
            }
            Some(previous) if *previous == sample => {
                let stable = self.candidate.as_ref() == Some(&sample)
                    && self
                        .candidate_since
                        .is_some_and(|since| now.duration_since(since) >= CONFIG_WATCH_DEBOUNCE);
                if stable {
                    self.candidate = None;
                    self.candidate_since = None;
                }
                stable
            }
            Some(_) => {
                self.last = Some(sample.clone());
                self.candidate = Some(sample);
                self.candidate_since = Some(now);
                false
            }
        }
    }
}

/// A stable FNV-1a fingerprint of one file's bytes (`0` when the file cannot be read/absent).
fn content_fingerprint(path: &std::path::Path) -> u64 {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let Ok(bytes) = std::fs::read(path) else {
        return 0;
    };
    let mut hash = OFFSET;
    for byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}

/// One workspace's loaded configuration layer plus the view the config route reports.
#[derive(Debug, Clone, PartialEq, Eq)]
struct WorkspaceConfigLayer {
    /// The parsed `lsp.servers` map.
    persisted: PersistedLspConfig,
    /// The honest layer state (path, presence, parse error).
    view: LspWorkspaceConfigView,
}

impl Default for WorkspaceConfigLayer {
    fn default() -> Self {
        Self {
            persisted: PersistedLspConfig::default(),
            view: LspWorkspaceConfigView {
                path: WORKSPACE_CONFIG_PATH.to_string(),
                present: false,
                error: None,
            },
        }
    }
}

/// Parse a `<root>/.codedon/lsp.json` document.
///
/// The `lsp` section is the layer we own; a file without one is an empty layer. A syntactically
/// valid file whose `lsp` section is the wrong shape is a typed error (the layer is ignored and the
/// config route shows the reason).
fn parse_workspace_config(text: &str) -> Result<PersistedLspConfig, String> {
    let value: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
    let Some(lsp) = value.get("lsp") else {
        return Ok(PersistedLspConfig::default());
    };
    serde_json::from_value(lsp.clone()).map_err(|error| format!("lsp: {error}"))
}

/// One server's user layer (the subset of [`codedon_lsp::ServerOverride`] the config route owns).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct PersistedServer {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    args: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    env: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    initialization_options: Option<Value>,
    /// The `workspace/configuration` settings (a section map, or the primary section's value).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    settings: Option<Value>,
}

/// The persisted LSP configuration (`<data>/lsp.json`), stable across launches.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct PersistedLspConfig {
    #[serde(default)]
    servers: BTreeMap<String, PersistedServer>,
}

impl PersistedLspConfig {
    fn load(directory: &std::path::Path) -> Self {
        let path = directory.join(LSP_CONFIG_FILE);
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&text).unwrap_or_else(|error| {
            tracing::warn!(%error, "lsp.config_unreadable");
            Self::default()
        })
    }

    fn save(&self, directory: &std::path::Path) -> Result<(), std::io::Error> {
        std::fs::create_dir_all(directory)?;
        let bytes = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        let temporary = directory.join(format!("{LSP_CONFIG_FILE}.tmp"));
        std::fs::write(&temporary, bytes)?;
        std::fs::rename(temporary, directory.join(LSP_CONFIG_FILE))
    }

    /// Merge this layer **over** the configuration (compiled defaults or a lower layer).
    ///
    /// A field the layer does not carry is not a reset: the lower layer's value survives. That is
    /// what makes `<root>/.codedon/lsp.json` a layer rather than a replacement.
    fn apply_to(&self, config: &mut LspConfig) {
        for (id, server) in &self.servers {
            let override_ = config.overrides.entry(id.clone()).or_default();
            if let Some(path) = &server.path {
                override_.path = Some(std::path::PathBuf::from(path));
            }
            if let Some(args) = &server.args {
                override_.args.clone_from(args);
            }
            if let Some(env) = &server.env {
                override_.env.clone_from(env);
            }
            if let Some(options) = &server.initialization_options {
                override_.initialization_options = Some(options.clone());
            }
            if let Some(settings) = &server.settings {
                override_.settings = Some(settings.clone());
            }
            if let Some(enabled) = server.enabled {
                config.set_enabled(id, enabled);
            }
        }
    }

    /// Parse the three accepted old-config shapes. Unknown server ids are skipped with a reason so
    /// the user sees exactly what did not import; a good entry never fails because a later one is
    /// malformed.
    fn from_import(value: &Value) -> (BTreeMap<String, PersistedServer>, Vec<LspImportSkipView>) {
        let mut imported = BTreeMap::new();
        let mut skipped = Vec::new();
        if let Some(servers) = value.pointer("/lsp/servers").and_then(Value::as_object) {
            for (id, entry) in servers {
                add_import(&mut imported, &mut skipped, id, entry);
            }
        } else if let Some(servers) = value.get("servers").and_then(Value::as_array) {
            for (index, entry) in servers.iter().enumerate() {
                match entry.get("id").and_then(Value::as_str) {
                    Some(id) => add_import(&mut imported, &mut skipped, id, entry),
                    None => skipped.push(LspImportSkipView {
                        id: format!("servers[{index}]"),
                        reason: "missing_id".to_string(),
                    }),
                }
            }
        } else if let Some(servers) = value.get("servers").and_then(Value::as_object) {
            for (id, entry) in servers {
                add_import(&mut imported, &mut skipped, id, entry);
            }
        } else if let Some(object) = value.as_object() {
            // A bare object keyed by server id (the old `lsp.json` shape).
            for (id, entry) in object {
                if id == "lsp" || id == "servers" {
                    continue;
                }
                add_import(&mut imported, &mut skipped, id, entry);
            }
        } else {
            skipped.push(LspImportSkipView {
                id: "/".to_string(),
                reason: "unknown_shape".to_string(),
            });
        }
        (imported, skipped)
    }
}

/// One imported entry: unknown ids are skipped with a reason, a malformed value never aborts the
/// rest of the document.
fn add_import(
    imported: &mut BTreeMap<String, PersistedServer>,
    skipped: &mut Vec<LspImportSkipView>,
    id: &str,
    entry: &Value,
) {
    if !REGISTRY.iter().any(|descriptor| descriptor.id == id) {
        skipped.push(LspImportSkipView {
            id: id.to_string(),
            reason: "unknown_server".to_string(),
        });
        return;
    }
    match imported_server(entry) {
        Ok(server) => {
            imported.insert(id.to_string(), server);
        }
        Err(reason) => skipped.push(LspImportSkipView {
            id: id.to_string(),
            reason: reason.to_string(),
        }),
    }
}

fn imported_server(value: &Value) -> Result<PersistedServer, &'static str> {
    let object = value.as_object().ok_or("not_an_object")?;
    let mut server = PersistedServer::default();
    if let Some(enabled) = object.get("enabled") {
        server.enabled = Some(enabled.as_bool().ok_or("bad_enabled")?);
    }
    if let Some(path) = object.get("path") {
        server.path = Some(path.as_str().ok_or("bad_path")?.to_string());
    }
    if let Some(args) = object.get("args") {
        let array = args.as_array().ok_or("bad_args")?;
        let mut values = Vec::new();
        for arg in array {
            values.push(arg.as_str().ok_or("bad_args")?.to_string());
        }
        server.args = Some(values);
    }
    if let Some(env) = object.get("env") {
        let map = env.as_object().ok_or("bad_env")?;
        let mut values = BTreeMap::new();
        for (key, value) in map {
            values.insert(key.clone(), value.as_str().ok_or("bad_env")?.to_string());
        }
        server.env = Some(values);
    }
    if let Some(options) = object.get("initializationOptions") {
        server.initialization_options = Some(options.clone());
    }
    if let Some(settings) = object.get("settings") {
        if !settings.is_object() {
            return Err("bad_settings");
        }
        server.settings = Some(settings.clone());
    }
    Ok(server)
}

/// True when two paths name the same directory (canonicalised when both exist; Windows compares
/// case-insensitively, matching its filesystem).
fn same_directory(left: &std::path::Path, right: &std::path::Path) -> bool {
    let canonical =
        |path: &std::path::Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let left = canonical(left);
    let right = canonical(right);
    #[cfg(windows)]
    {
        left.to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        left == right
    }
}

/// The language of the document a `workspace/executeCommand` argument list names, when one does.
///
/// Command arguments are the command's own schema (typically `[uri, position, …]`), so the scan is
/// shape-based: the first `file://` URI under the workspace root whose language has an enabled
/// server selects that server. No URI is never guessed into a language.
fn command_arguments_language(arguments: Option<&[Value]>, pool: &LspPool) -> Option<String> {
    fn visit(value: &Value, root: &std::path::Path, pool: &LspPool, out: &mut Option<String>) {
        if out.is_some() {
            return;
        }
        match value {
            Value::String(text) if text.starts_with("file://") => {
                let Some(path) = file_uri_to_path(text) else {
                    return;
                };
                let Ok(relative) = path.strip_prefix(root) else {
                    return;
                };
                let relative = relative
                    .components()
                    .map(|component| component.as_os_str().to_string_lossy().to_string())
                    .collect::<Vec<_>>()
                    .join("/");
                if relative.is_empty() {
                    return;
                }
                let Ok(path) = RootRelativePath::parse(&relative) else {
                    return;
                };
                let language = LspService::language_of(&path);
                if pool.accepts_language(&language) {
                    *out = Some(language);
                }
            }
            Value::Array(items) => {
                for item in items {
                    visit(item, root, pool, out);
                }
            }
            Value::Object(map) => {
                for item in map.values() {
                    visit(item, root, pool, out);
                }
            }
            _ => {}
        }
    }
    let root = std::path::PathBuf::from(pool.root().as_str());
    let mut language = None;
    for argument in arguments.unwrap_or_default() {
        visit(argument, &root, pool, &mut language);
        if language.is_some() {
            break;
        }
    }
    language
}

fn server_view(entry: ServerEntry) -> LspServerEntryView {
    LspServerEntryView {
        id: entry.id,
        languages: entry.languages,
        state: entry.state.as_str().to_string(),
        version: entry.version,
        pid: entry.pid,
        install_hint: entry.install_hint,
        last_error: entry.last_error,
        position_encoding: entry.position_encoding,
    }
}

fn plan_view(plan: &EditPlan) -> LspEditPlanView {
    LspEditPlanView {
        plan_id: plan.plan_id.clone(),
        title: plan.title.clone(),
        files: plan
            .edits
            .iter()
            .map(|file| LspPlannedFileView {
                path: file.path.clone(),
                base_sha256: file.base_sha256.clone(),
                edits: u32::try_from(file.edits.len()).unwrap_or(u32::MAX),
                changed: file.replacement != file.original,
            })
            .collect(),
        total_bytes: plan.total_bytes,
        refused: plan
            .refused
            .iter()
            .map(|refused| LspRefusedFileView {
                path: refused.path.clone(),
                reason: refused.reason.to_string(),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn methods_are_the_lsp_names_and_unknown_ones_are_typed() {
        assert_eq!(normalize_method("hover").expect("hover"), "hover");
        assert_eq!(
            normalize_method("signature").expect("signature"),
            "signatureHelp"
        );
        // Phase B8.5: the code-action list is a first-class generic request (the edit routes only
        // carry an index, so the shell needs the list to offer a choice).
        assert_eq!(
            normalize_method("codeAction").expect("codeAction"),
            "codeAction"
        );
        assert!(matches!(
            normalize_method("teleport"),
            Err(ServiceError::Lsp(LspError::CapabilityMissing { .. }))
        ));
    }

    #[test]
    fn error_codes_are_the_closed_vocabulary() {
        assert_eq!(
            ServiceError::Index(codedon_index::IndexError::NotReady).code(),
            ErrorCode::IndexNotReady
        );
        assert_eq!(
            ServiceError::Lsp(LspError::Timeout {
                method: "x".into(),
                elapsed_ms: 1
            })
            .code(),
            ErrorCode::LspTimeout
        );
        assert_eq!(
            ServiceError::Lsp(LspError::EditStale {
                path: "a.rs".into()
            })
            .code(),
            ErrorCode::LspEditStale
        );
        assert_eq!(
            ServiceError::Lsp(LspError::EditTargetRefused {
                path: "x".into(),
                reason: "outside_root".into()
            })
            .code(),
            ErrorCode::LspEditTargetRefused
        );
        assert_eq!(
            ServiceError::Lsp(LspError::PlanExpired {
                plan_id: "plan_x".into()
            })
            .code(),
            ErrorCode::LspEditPlanExpired
        );
    }

    #[test]
    fn the_config_watch_debounce_settles_multi_write_edits() {
        fn sample(user: u64) -> WatchedConfig {
            WatchedConfig {
                user,
                workspaces: HashMap::new(),
            }
        }
        let base = Instant::now();
        let mut debounce = ConfigWatchDebounce::default();
        // The first sample is the baseline: nothing to reload.
        assert!(!debounce.observe(sample(1), base));
        // A change is observed but not applied until it has been quiet for the window.
        assert!(!debounce.observe(sample(2), base));
        assert!(!debounce.observe(sample(2), base + std::time::Duration::from_millis(100)));
        // A second write inside the window restarts the debounce...
        assert!(!debounce.observe(sample(3), base + std::time::Duration::from_millis(150)));
        assert!(!debounce.observe(sample(3), base + std::time::Duration::from_millis(300)));
        // ...and only the stable final state fires, exactly once.
        assert!(debounce.observe(sample(3), base + std::time::Duration::from_millis(450)));
        assert!(!debounce.observe(sample(3), base + std::time::Duration::from_millis(500)));
        // A later edit fires again after its own quiet window.
        assert!(!debounce.observe(sample(4), base + std::time::Duration::from_millis(600)));
        assert!(debounce.observe(sample(4), base + std::time::Duration::from_millis(900)));
    }

    #[test]
    fn the_whole_document_range_is_the_default_inlay_hint_range() {
        // A real server honours the `range` of `textDocument/inlayHint`; a collapsed range at 0:0
        // (the old default when the caller sent none) returns nothing. The range must cover the
        // whole document, including a last line without a trailing newline.
        let range = full_document_range("pub fn a() {}\npub fn b() {}");
        assert_eq!(range["start"]["line"], 0);
        assert_eq!(range["start"]["character"], 0);
        assert_eq!(range["end"]["line"], 1);
        assert_eq!(range["end"]["character"], 13);
        let trailing = full_document_range("one\ntwo\n");
        assert_eq!(trailing["end"]["line"], 2);
        assert_eq!(trailing["end"]["character"], 0);
        // A non-ASCII last line counts UTF-16 units, not bytes.
        let emoji = full_document_range("x\n// 😀");
        assert_eq!(emoji["end"]["line"], 1);
        assert_eq!(emoji["end"]["character"], 5);
    }

    #[test]
    fn server_views_carry_the_install_hint_for_unavailable_servers() {
        let view = server_view(ServerEntry {
            id: "rust-analyzer".to_string(),
            languages: vec!["rust".to_string()],
            state: codedon_lsp::ServerState::NotInstalled,
            version: None,
            pid: None,
            install_hint: Some("rustup component add rust-analyzer".to_string()),
            last_error: Some("not_installed".to_string()),
            position_encoding: None,
            stats: None,
        });
        assert_eq!(view.state, "not_installed");
        assert!(view.install_hint.is_some());
    }
}
