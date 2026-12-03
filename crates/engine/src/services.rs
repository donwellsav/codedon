//! The engine's workspace services: one index per open workspace and one language-server pool per
//! workspace, with the wire projection helpers.
//!
//! This is the composition root's half of step 8: `codedon-index` and `codedon-lsp` are libraries
//! that know nothing about HTTP, and this module turns their typed results into the `/v1` shapes.
//! The services own the async plumbing the libraries deliberately do not: `spawn_blocking` for the
//! index (SQLite + tree-sitter are blocking), the LSP manager's `tokio` tasks for diagnostics, and
//! the event-bus publications (`index.*`, `lsp.diagnostics`).

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use codedon_api::{
    ContentSearchHit, ContentSearchRequest, ContentSearchResponse, ErrorCode, IndexLimitView,
    IndexStatusResponse, LspDidChangeRequest, LspDidCloseRequest, LspDidOpenRequest,
    LspEditApplyRequest, LspEditApplyResponse, LspEditPlanView, LspEditPreviewRequest,
    LspPlannedFileView, LspPosition, LspRange, LspRefusedFileView, LspRequest, LspRequestResponse,
    LspRestartResponse, LspServerEntryView, LspServersResponse, PathCandidate, PathSearchQuery,
    PathSearchResponse, SearchSnippet, SymbolSearchHit, SymbolSearchQuery, SymbolSearchResponse,
};
use codedon_core::Core;
use codedon_lsp::client::file_uri_to_path;
use codedon_lsp::{
    EditPlan, EditPlans, LspClient, LspConfig, LspError, LspPool, PoolDiagnostics, ServerEntry,
};
use codedon_model::{EventType, RootRelativePath, WorkspaceId};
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
    /// The search query was rejected.
    #[error(transparent)]
    Query(#[from] codedon_index::QueryError),
    /// The workspace must be trusted before a server may run project code (research E90).
    #[error("the workspace is not trusted; language servers are not started for untrusted folders")]
    WorkspaceNotTrusted,
    /// A plan/workspace mismatch.
    #[error("the edit plan belongs to another workspace")]
    PlanWorkspaceMismatch,
}

impl ServiceError {
    /// The wire code.
    #[must_use]
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::Core(_) => ErrorCode::Internal,
            Self::Index(error) => index_code(error),
            Self::Lsp(error) => lsp_code(error),
            Self::Query(error) => match error {
                codedon_index::QueryError::UnknownMode(_) => ErrorCode::SearchQueryInvalid,
                _ => ErrorCode::SearchQueryInvalid,
            },
            Self::WorkspaceNotTrusted => ErrorCode::WorkspaceNotTrusted,
            Self::PlanWorkspaceMismatch => ErrorCode::LspEditPlanExpired,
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
            Self::Lsp(LspError::ServerNotFound { id }) => {
                details.insert("server".to_string(), json!(id));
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
        LspError::ServerNotFound { .. } => ErrorCode::LspServerNotFound,
        LspError::Spawn { .. } | LspError::Framing { .. } | LspError::ServerExited { .. } => {
            ErrorCode::LspServerFailed
        }
        LspError::Timeout { .. } => ErrorCode::LspTimeout,
        LspError::Cancelled => ErrorCode::LspCancelled,
        LspError::CapabilityMissing { .. } => ErrorCode::LspCapabilityMissing,
        LspError::EditStale { .. } => ErrorCode::LspEditStale,
        LspError::EditTargetRefused { .. } => ErrorCode::LspEditTargetRefused,
        LspError::PlanExpired { .. } | LspError::PlanConsumed { .. } => {
            ErrorCode::LspEditPlanExpired
        }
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
        if status.state == codedon_index::IndexState::Cold {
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
        if let Some(case_sensitive) = request.case_sensitive {
            spec = spec.with_case_sensitive(case_sensitive);
        }
        if let Some(limit) = request.limit_files {
            spec = spec.with_limit(limit);
        }
        let spec = spec.normalized()?;
        let indexer = Arc::clone(&entry.indexer);
        let started = Instant::now();
        let result = tokio::task::spawn_blocking(move || indexer.search_content(&spec))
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
        let spec = codedon_index::QuerySpec::new(vec![query.q.clone()])
            .with_limit(query.limit.unwrap_or(200))
            .normalized()?;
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

/// One workspace's language servers, document-sync bookkeeping and edit plans.
pub struct LspService {
    core: Arc<Core>,
    config: LspConfig,
    pools: Mutex<HashMap<WorkspaceId, Arc<LspPool>>>,
    documents: Mutex<HashMap<(WorkspaceId, RootRelativePath), (String, i64)>>,
    plans: EditPlans,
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
    pub fn new(core: Arc<Core>) -> Arc<Self> {
        let mut config = LspConfig::default();
        if let Ok(server) = std::env::var("CODEDON_TEST_LSP_SERVER") {
            let args = std::env::var("CODEDON_TEST_LSP_ARGS").unwrap_or_default();
            let override_ = codedon_lsp::ServerOverride {
                path: Some(std::path::PathBuf::from(server)),
                args: args.split_whitespace().map(str::to_string).collect(),
                ..codedon_lsp::ServerOverride::default()
            };
            for id in [
                "rust-analyzer",
                "typescript-language-server",
                "pyright",
                "gopls",
                "clangd",
                "bash-language-server",
                "yaml-language-server",
                "json-language-server",
                "csharp-ls",
            ] {
                config.overrides.insert(id.to_string(), override_.clone());
            }
        }
        Arc::new(Self {
            core,
            config,
            pools: Mutex::new(HashMap::new()),
            documents: Mutex::new(HashMap::new()),
            plans: EditPlans::new(),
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
        let pool = LspPool::new(summary.root.path().clone(), self.config.clone());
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
        client.did_change_full(&uri, request.version, &request.text);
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
        Ok(())
    }

    /// `POST /v1/lsp/request`: one method hop.
    pub async fn request(&self, request: &LspRequest) -> Result<LspRequestResponse, ServiceError> {
        self.require_trusted(&request.workspace)?;
        let language = Self::language_of(&request.path);
        let pool = self.pool(&request.workspace)?;
        let client = pool.ensure_for_language(&language).await?;
        let uri = self.uri_for(&request.workspace, &request.path)?;
        self.ensure_document_open(&request.workspace, request, &client, &uri, &language)
            .await?;
        let method = format!("textDocument/{}", normalize_method(&request.method)?);
        require_capability(&client, &method)?;
        let params = request_params(&uri, request)?;
        let started = Instant::now();
        let result = client
            .request_document(
                &method,
                params,
                &uri,
                std::time::Duration::from_millis(self.config.deadlines.interactive_ms),
            )
            .await;
        let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        Ok(LspRequestResponse {
            result: result?,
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
            if documents.contains_key(&(workspace.clone(), request.path.clone())) {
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
        let text = {
            let documents = self
                .documents
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            documents
                .get(&(request.workspace.clone(), request.path.clone()))
                .map(|_| ())
                .and(client.document_text(&uri))
        };
        if let Some(text) = &text {
            let version = request_version(&self.documents, &request.workspace, &request.path);
            client.did_open(&uri, &language, version, text);
            self.documents
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(
                    (request.workspace.clone(), request.path.clone()),
                    (language.clone(), version),
                );
        }
        let deadline = std::time::Duration::from_millis(self.config.deadlines.edit_ms);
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
                    .request_document(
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
                    .request_document(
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
                    .request_document(
                        "textDocument/codeAction",
                        json!({
                            "textDocument": { "uri": uri },
                            "range": range_json(None, request.position),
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
            "range": range_json(None, request.position),
            "context": request
                .context
                .clone()
                .unwrap_or_else(|| json!({ "diagnostics": [] })),
        }),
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
