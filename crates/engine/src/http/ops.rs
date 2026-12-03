//! The engine observability handlers (schema revision 25): `GET /v1/status`, `/v1/engine`,
//! `/v1/overview`, `/v1/connect` and `/v1/watch`.
//!
//! Every value here is read from the live engine: the lifecycle state, the process, the core
//! registry/watcher/ring, the existing families' stores and the compiled route table. Nothing is a
//! promised constant where a real observation exists. The two deliberate exceptions are documented
//! in [`crate::help`]-style static rows: the build `commit` (absent unless the build stamped one)
//! and the replaced scriptable watch family (reported as unsupported, never invented).

use std::collections::BTreeSet;
use std::process;
use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use codedon_api::{
    AgentLimitsView, BuildInfoView, CapabilitiesView, CapabilityFeaturesView, ConnectAuthView,
    ConnectContractView, ConnectMcpView, ConnectResponse, ConnectTransportView, ContractInfo,
    DesktopConnectionView, EngineDetailResponse, EngineInfo, EngineJobLimitsView, EngineLimitsView,
    ErrorCode, EventLimitsView, JobListQuery, LoopbackView, OverviewCountsView, OverviewResponse,
    ReceiptListQuery, RequestLimitsView, ScopeQuery, StatusResponse, WatchGapCountersView,
    WatchResponse, WatchRootView, WatchScriptableView, WatchStreamView, WatchSubscriptionView,
    WorkspaceCountsView, WorkspaceLimitsView,
};
use codedon_model::WorkspaceId;

use crate::http::AppState;
use crate::http::error;
use crate::http::extract::ApiQuery;

/// `GET /v1/status`.
pub const STATUS_PATH: &str = "/v1/status";
/// `GET /v1/engine`.
pub const ENGINE_PATH: &str = "/v1/engine";
/// `GET /v1/overview`.
pub const OVERVIEW_PATH: &str = "/v1/overview";
/// `GET /v1/connect`.
pub const CONNECT_PATH: &str = "/v1/connect";
/// `GET /v1/watch`.
pub const WATCH_PATH: &str = "/v1/watch";

/// The overview's page cap for the two paginated families (jobs, receipts). A count that needs
/// more than this many rows is reported as `null` with a note, never as a partial count.
const OVERVIEW_MAX_ROWS: u64 = 10_000;
/// The overview's page cap (defence in depth next to [`OVERVIEW_MAX_ROWS`]).
const OVERVIEW_MAX_PAGES: usize = 20;
/// The receipt page size the overview asks for (the route's own maximum).
const OVERVIEW_RECEIPT_PAGE: u32 = 200;

/// Every route family mounted under `/v1`, sorted and deduplicated.
fn route_families() -> Vec<String> {
    let mut families = BTreeSet::new();
    for route in codedon_api::ROUTES {
        let rest = route.path.strip_prefix("/v1/").unwrap_or(route.path);
        let family = rest.split('/').next().unwrap_or(rest);
        if !family.is_empty() {
            families.insert(family.to_string());
        }
    }
    families.into_iter().collect()
}

fn has_family(families: &[String], family: &str) -> bool {
    families.iter().any(|value| value == family)
}

fn features(families: &[String]) -> CapabilityFeaturesView {
    CapabilityFeaturesView {
        events: has_family(families, "events"),
        workspaces: has_family(families, "workspaces"),
        files: has_family(families, "files"),
        search: has_family(families, "search"),
        git: has_family(families, "git"),
        lsp: has_family(families, "lsp"),
        agents: has_family(families, "agents"),
        receipts: has_family(families, "receipts"),
        jobs: has_family(families, "jobs"),
        workflows: has_family(families, "workflows"),
        stages: has_family(families, "stages"),
        debug: has_family(families, "dap"),
        terminal: has_family(families, "terminal"),
        computer: has_family(families, "computer"),
        mcp: has_family(families, "mcp"),
        projects: has_family(families, "projects"),
        library: has_family(families, "library"),
        help: has_family(families, "help"),
    }
}

/// The capability summary derived from the mounted route table.
#[must_use]
pub fn capabilities() -> CapabilitiesView {
    let families = route_families();
    CapabilitiesView {
        routes: u32::try_from(codedon_api::ROUTES.len()).unwrap_or(u32::MAX),
        features: features(&families),
        families,
    }
}

fn engine_info(state: &AppState) -> EngineInfo {
    EngineInfo {
        version: crate::engine_version().to_string(),
        pid: Some(process::id()),
        started_at: state.started_at,
        uptime_ms: state.uptime_ms(),
    }
}

fn to_u64(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}

fn to_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// The build facts. `commit` is the build stamp when the build provides one and explicit `null`
/// otherwise — it is never read from the checkout or guessed.
fn build_info() -> BuildInfoView {
    BuildInfoView {
        package: env!("CARGO_PKG_NAME").to_string(),
        profile: if cfg!(debug_assertions) {
            "debug".to_string()
        } else {
            "release".to_string()
        },
        target_os: std::env::consts::OS.to_string(),
        target_arch: std::env::consts::ARCH.to_string(),
        commit: option_env!("CODEDON_BUILD_COMMIT").map(str::to_string),
    }
}

fn request_limits() -> RequestLimitsView {
    RequestLimitsView {
        body_bytes: u64::try_from(crate::config::BODY_LIMIT_BYTES).unwrap_or(u64::MAX),
        write_body_bytes: u64::try_from(crate::config::WRITE_BODY_LIMIT_BYTES).unwrap_or(u64::MAX),
        document_body_bytes: u64::try_from(crate::config::DOCUMENT_BODY_LIMIT_BYTES)
            .unwrap_or(u64::MAX),
        body_deadline_ms: u64::try_from(crate::config::BODY_DEADLINE.as_millis())
            .unwrap_or(u64::MAX),
    }
}

fn workspace_limits(core: &codedon_core::Core) -> WorkspaceLimitsView {
    let limits = core.limits();
    let caps = core.caps();
    WorkspaceLimitsView {
        max_registered: to_u64(limits.max_workspaces),
        max_open: to_u64(limits.max_open_workspaces),
        fs_write_bytes: caps.write_bytes,
        fs_read_default_bytes: caps.read_default_bytes,
        fs_read_max_bytes: caps.read_max_bytes,
        fs_list_default_entries: to_u64(caps.list_default_entries),
        fs_list_max_entries: to_u64(caps.list_max_entries),
    }
}

fn job_limits() -> EngineJobLimitsView {
    EngineJobLimitsView {
        max_running: to_u64(codedon_jobs::runner::MAX_RUNNING),
        max_running_checks: to_u64(codedon_jobs::runner::MAX_RUNNING_CHECKS),
        max_page: to_u64(crate::b3::jobs::MAX_JOB_PAGE),
        log_cap_bytes: codedon_jobs::log::LOG_CAP_BYTES,
        retention_rows: to_u64(crate::b3::jobs::JobService::RETENTION_ROWS),
        task_timeout_s: codedon_jobs::runner::TASK_TIMEOUT_S,
        check_timeout_s: codedon_jobs::runner::CHECK_TIMEOUT_S,
    }
}

fn agent_limits() -> AgentLimitsView {
    AgentLimitsView {
        sessions_per_workspace: to_u64(codedon_agents::service::SESSION_LIMIT),
        turn_clock_s: codedon_agents::service::TURN_TIMEOUT.as_secs(),
        pending_permission_deadline_s: codedon_agents::service::PENDING_PERMISSION_TIMEOUT
            .as_secs(),
        queue_max: to_u64(codedon_agents::queue::MAX_UNSENT),
        queued_chars_max: to_u64(codedon_agents::queue::MAX_QUEUED_CHARS),
        direct_chars_max: to_u64(codedon_agents::queue::MAX_DIRECT_CHARS),
        stage_max_files: codedon_agents::sandbox::STAGE_MAX_FILES,
        stage_max_bytes: codedon_agents::sandbox::STAGE_MAX_BYTES,
    }
}

fn event_limits() -> EventLimitsView {
    EventLimitsView {
        ring_entries: to_u64(codedon_core::event::RING_MAX_ENTRIES),
        ring_bytes: to_u64(codedon_core::event::RING_MAX_BYTES),
        max_frame_bytes: to_u64(codedon_core::event::MAX_FRAME_BYTES),
        max_subscribers: to_u64(codedon_core::event::MAX_SUBSCRIBERS),
    }
}

fn engine_limits(state: &AppState) -> EngineLimitsView {
    EngineLimitsView {
        request: request_limits(),
        workspace: workspace_limits(&state.core),
        jobs: job_limits(),
        agents: agent_limits(),
        events: event_limits(),
    }
}

/// Resolve the optional `?workspace=` scope, mapping a malformed id to `invalid_query` and an
/// unknown one to `workspace_not_found`.
fn scoped_workspace(
    state: &AppState,
    query: &ScopeQuery,
) -> Result<Option<codedon_model::Workspace>, Response> {
    let Some(raw) = query.workspace_id() else {
        return Ok(None);
    };
    let id = WorkspaceId::parse(raw).map_err(|parse_error| {
        error::error_response_with(
            ErrorCode::InvalidQuery,
            format!("the workspace query is not a workspace id: {parse_error}"),
            Some(("workspace", serde_json::json!(raw))),
        )
    })?;
    state
        .core
        .workspace(&id)
        .map(Some)
        .map_err(error::core_error)
}

/// `GET /v1/status` — lifecycle state, contract, optional workspace scope and the capability
/// summary.
pub async fn status(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<ScopeQuery>,
) -> Response {
    let workspace = match scoped_workspace(&state, &query) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    let workspaces = match state.core.stats() {
        Ok(stats) => Some(WorkspaceCountsView {
            registered: to_u64(stats.registered_workspaces),
            open: to_u64(stats.open_workspaces),
            max_registered: to_u64(state.core.limits().max_workspaces),
            max_open: to_u64(state.core.limits().max_open_workspaces),
        }),
        Err(core_error) => {
            tracing::warn!(code = core_error.code(), error = %core_error, "status.core_stats_failed");
            None
        }
    };
    let body = StatusResponse {
        ok: true,
        state: state.engine_state(),
        contract: ContractInfo::current(),
        engine: engine_info(&state),
        workspace,
        workspaces,
        capabilities: capabilities(),
    };
    error::json_response(StatusCode::OK, &body)
}

/// `GET /v1/engine` — build, process, data directory and the real limits.
pub async fn engine(State(state): State<Arc<AppState>>) -> Response {
    let detail = EngineDetailResponse {
        ok: true,
        state: state.engine_state(),
        contract: ContractInfo::current(),
        version: crate::engine_version().to_string(),
        build: build_info(),
        data_dir: state.data_dir.clone(),
        pid: Some(process::id()),
        started_at: state.started_at,
        uptime_ms: state.uptime_ms(),
        limits: engine_limits(&state),
    };
    error::json_response(StatusCode::OK, &detail)
}

/// Count the durable jobs, optionally scoped to one workspace.
fn count_jobs(state: &AppState, workspace: Option<&str>) -> Result<u64, String> {
    let mut count: u64 = 0;
    let mut scanned: u64 = 0;
    let mut after: Option<String> = None;
    for _page in 0..OVERVIEW_MAX_PAGES {
        let query = JobListQuery {
            status: None,
            kind: None,
            limit: Some(to_u32(crate::b3::jobs::MAX_JOB_PAGE)),
            after: after.clone(),
        };
        let page = state
            .b3
            .jobs
            .list(&query)
            .map_err(|code| format!("the job list was refused ({code:?})"))?;
        scanned += to_u64(page.jobs.len());
        count += to_u64(
            page.jobs
                .iter()
                .filter(|job| workspace.is_none_or(|id| job.workspace.as_deref() == Some(id)))
                .count(),
        );
        let Some(next) = page.next_after else {
            return Ok(count);
        };
        if scanned >= OVERVIEW_MAX_ROWS {
            return Err(format!(
                "the row scan cap ({OVERVIEW_MAX_ROWS}) was reached"
            ));
        }
        after = Some(next);
    }
    Err(format!(
        "the page cap ({OVERVIEW_MAX_PAGES} pages) was reached"
    ))
}

/// Count the stored receipts, optionally scoped to one workspace. The receipt store computes its
/// chip counts over the whole store, so the scoped count sums the filtered page rows instead.
async fn count_receipts(state: &AppState, workspace: Option<&str>) -> Result<u64, String> {
    let mut count: u64 = 0;
    let mut scanned: u64 = 0;
    let mut cursor: Option<String> = None;
    for _page in 0..OVERVIEW_MAX_PAGES {
        let query = ReceiptListQuery {
            status: None,
            workspace: workspace.map(str::to_string),
            search: None,
            limit: Some(OVERVIEW_RECEIPT_PAGE),
            cursor: cursor.clone(),
        };
        let page = state.receipts.list(&query).await.map_err(|failure| {
            format!(
                "the receipt store could not be read ({})",
                failure.code().as_str()
            )
        })?;
        scanned += to_u64(page.receipts.len());
        count += to_u64(page.receipts.len());
        let Some(next) = page.next_cursor else {
            return Ok(count);
        };
        if scanned >= OVERVIEW_MAX_ROWS {
            return Err(format!(
                "the row scan cap ({OVERVIEW_MAX_ROWS}) was reached"
            ));
        }
        cursor = Some(next);
    }
    Err(format!(
        "the page cap ({OVERVIEW_MAX_PAGES} pages) was reached"
    ))
}

/// The library-entry count: `Some` only when the library is compiled, configured and its status
/// carries entry counts. `None` (with a note) otherwise — never zero for "not configured".
fn count_library(state: &AppState) -> Result<Option<u64>, String> {
    #[cfg(feature = "library")]
    {
        let status = state.library.status();
        if !status.configured {
            return Err("the library root is not configured".to_string());
        }
        match status.entries {
            Some(entries) => Ok(Some(entries.total)),
            None => Err(status
                .detail
                .unwrap_or_else(|| "the library status carries no entry counts".to_string())),
        }
    }
    #[cfg(not(feature = "library"))]
    {
        let _ = state;
        Err("the engine was built without the library feature".to_string())
    }
}

/// `GET /v1/overview` — real counts across the existing families.
pub async fn overview(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<ScopeQuery>,
) -> Response {
    let workspace = match scoped_workspace(&state, &query) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    let workspace_id = workspace
        .as_ref()
        .map(|workspace| workspace.id.as_str().to_string());
    let workspace_scope = workspace_id.as_deref();

    let mut notes: Vec<String> = Vec::new();

    let workspaces = match state.core.stats() {
        Ok(stats) => Some(to_u64(stats.registered_workspaces)),
        Err(core_error) => {
            tracing::warn!(code = core_error.code(), error = %core_error, "overview.core_stats_failed");
            notes.push("workspaces: the core registry state could not be read".to_string());
            None
        }
    };

    let projects = {
        let listed = state.b8.list_projects();
        Some(to_u64(
            listed
                .projects
                .iter()
                .filter(|project| workspace_scope.is_none_or(|id| project.root == id))
                .count(),
        ))
    };

    let jobs = match count_jobs(&state, workspace_scope) {
        Ok(count) => Some(count),
        Err(reason) => {
            notes.push(format!("jobs: {reason}"));
            None
        }
    };

    let receipts = match count_receipts(&state, workspace_scope).await {
        Ok(count) => Some(count),
        Err(reason) => {
            notes.push(format!("receipts: {reason}"));
            None
        }
    };

    let library_entries = match count_library(&state) {
        Ok(count) => count,
        Err(reason) => {
            notes.push(format!("library_entries: {reason}"));
            None
        }
    };

    let body = OverviewResponse {
        ok: true,
        workspace: workspace_id,
        counts: OverviewCountsView {
            workspaces,
            projects,
            jobs,
            receipts,
            library_entries,
        },
        notes,
    };
    error::json_response(StatusCode::OK, &body)
}

/// `GET /v1/connect` — loopback/desktop connection facts. The bearer token is never part of this
/// response; the token file **name** is a connection fact, its contents are not.
pub async fn connect(State(state): State<Arc<AppState>>) -> Response {
    let base_url = format!("http://127.0.0.1:{}", state.port);
    let mcp = state.mcp.status();
    let body = ConnectResponse {
        ok: true,
        loopback: LoopbackView {
            host: "127.0.0.1".to_string(),
            port: state.port,
            scheme: "http".to_string(),
            url: base_url.clone(),
            loopback_only: true,
        },
        auth: ConnectAuthView {
            required: true,
            scheme: "bearer".to_string(),
            header: crate::AUTHORIZATION_HEADER.to_string(),
            token_exposed: false,
            token_rotates_per_start: true,
        },
        contract: ConnectContractView {
            version: codedon_api::CONTRACT_VERSION.to_string(),
            schema_revision: codedon_api::SCHEMA_REVISION,
            header: codedon_api::CONTRACT_HEADER.to_string(),
        },
        transport: ConnectTransportView {
            protocol: "HTTP/1.1".to_string(),
            content_type: "application/json".to_string(),
            events_path: "/v1/events".to_string(),
            replay_path: "/v1/events/replay".to_string(),
        },
        mcp: ConnectMcpView {
            http_endpoint: format!("{base_url}{}", mcp.endpoint),
            status_path: mcp.endpoint.clone(),
            auth_required: true,
            tools: mcp.tools,
            resources: mcp.resources,
            templates: mcp.templates,
            tool_digest: mcp.tool_digest.clone(),
        },
        desktop: DesktopConnectionView {
            shell: "codedon".to_string(),
            bridge: "tauri".to_string(),
            data_dir: state.data_dir.clone(),
            record_file: crate::RECORD_FILE_NAME.to_string(),
            token_file: crate::TOKEN_FILE_NAME.to_string(),
            daemon: true,
        },
    };
    error::json_response(StatusCode::OK, &body)
}

/// `GET /v1/watch` — watcher state plus the index of the routes that replace the old scriptable
/// watch family.
pub async fn watch(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<ScopeQuery>,
) -> Response {
    let workspace = match scoped_workspace(&state, &query) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    let workspace_scope = workspace.as_ref().map(|workspace| workspace.id.as_str());

    let (available, detail, roots, gaps, stream) = match state.core.stats() {
        Ok(stats) => {
            let roots: Vec<WatchRootView> = stats
                .watcher
                .roots
                .iter()
                .filter(|root| workspace_scope.is_none_or(|id| root.workspace == id))
                .map(|root| {
                    let (status, reason) = match &root.status {
                        codedon_core::WatcherStatus::Active => ("active".to_string(), None),
                        codedon_core::WatcherStatus::Degraded { reason } => {
                            ("degraded".to_string(), Some(reason.clone()))
                        }
                        codedon_core::WatcherStatus::Failed { reason } => {
                            ("failed".to_string(), Some(reason.clone()))
                        }
                    };
                    WatchRootView {
                        workspace: root.workspace.clone(),
                        root: root.root.clone(),
                        backend: root.backend.as_str().to_string(),
                        status,
                        reason,
                        snapshot_entries: to_u64(root.snapshot_entries),
                    }
                })
                .collect();
            let gaps = WatchGapCountersView {
                rescan_gaps: stats.watcher.rescan_gaps,
                overflow_gaps: stats.watcher.overflow_gaps,
                dropped_batches: stats.watcher.dropped_batches,
                rescans: stats.watcher.rescans,
            };
            let stream = WatchStreamView {
                subscribers: to_u64(stats.ring.subscribers),
                max_subscribers: to_u64(stats.ring.max_subscribers),
                ring_entries: to_u64(stats.ring.retained_entries),
                ring_bytes: to_u64(stats.ring.retained_bytes),
                newest_seq: stats.ring.newest_seq,
                evicted: stats.ring.evicted,
            };
            (true, None, Some(roots), Some(gaps), Some(stream))
        }
        Err(core_error) => {
            tracing::warn!(code = core_error.code(), error = %core_error, "watch.core_stats_failed");
            (
                false,
                Some(format!(
                    "the core watcher state could not be read: {core_error}"
                )),
                None,
                None,
                None,
            )
        }
    };

    let body = WatchResponse {
        ok: true,
        available,
        detail,
        roots,
        gaps,
        stream,
        subscriptions: WatchSubscriptionView {
            supported: false,
            mechanism: "GET /v1/events (SSE) plus GET /v1/events/replay".to_string(),
            note: "The engine has no scriptable watch-subscription family; the core watcher \
                   publishes into the event stream, which every client consumes over SSE with \
                   replay/gap semantics."
                .to_string(),
        },
        scriptable: WatchScriptableView {
            start: false,
            stop: false,
            events: false,
            list: false,
            note: "The old /api/watch/{start,stop,events,list} family is replaced by the core \
                   watcher and the authenticated event stream; this read-only route is the index."
                .to_string(),
        },
    };
    error::json_response(StatusCode::OK, &body)
}
