//! Phase B4's composition root: the debugger.
//!
//! The engine owns everything the webview must not: the adapter process (argv only, through the
//! step-8 guard), the DAP session, the persisted launch/breakpoint/watch configuration in the data
//! directory, the protocol trace and the `dap.*` event stream. The shell gets typed requests and
//! events; a DAP message, command name, seq, adapter socket or pid never crosses the wire.
//!
//! # What lives here
//!
//! | concern | owner |
//! | --- | --- |
//! | adapter detection and spawn | `codedon-dap` (`detect`, `transport`) |
//! | the session machine, deadlines, paging, reverse-request plumbing | `codedon-dap` (`session`) |
//! | trust gate, session cap, configuration files, event publishing, `runInTerminal` through the terminal daemon | this module |
//!
//! # Trust and consent
//!
//! Debugging is arbitrary code execution (research phase B4 §8.1): a session is created only for a
//! **trusted** workspace, only through the explicit `POST /v1/dap/sessions` route (there is no MCP
//! tool and no automatic session), and the adapter runs with the scrubbed environment
//! `codedon-lsp::transport` gives every child. The adapter's own argv is recorded redacted.
//!
//! # `runInTerminal`
//!
//! The adapter may ask the client to run the debuggee in a terminal. The engine creates a real
//! `codedon-terminald` session with the **argv form** (protocol minor 4, `exec-argv-v1`) — never a
//! shell string — capped at 2 terminals per debug session, with the cwd inside the workspace, and
//! publishes `dap.terminal` so the UI shows a normal terminal tab. `startDebugging` is refused with
//! a typed answer; the parent session continues.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use codedon_api::{
    DAP_PROCESSES_MAX, DapAdapterInfo, DapAdapterOverrideView, DapAdaptersResponse,
    DapBreakpointInput, DapBreakpointView, DapBreakpointsRequest, DapBreakpointsResponse,
    DapCapabilitiesView, DapCloseResponse, DapCompoundConfigResultView, DapCompoundErrorView,
    DapCompoundStartRequest, DapCompoundStartResponse, DapCompoundView, DapConfigImportRequest,
    DapConfigImportResponse, DapConfigQuery, DapConfigResponse, DapConfigSetRequest,
    DapCreateRequest, DapEvaluateRequest, DapEvaluateResponse, DapExceptionBreakpointsRequest,
    DapExceptionBreakpointsResponse, DapFrameView, DapFunctionBreakpointInput,
    DapFunctionBreakpointView, DapFunctionBreakpointsRequest, DapFunctionBreakpointsResponse,
    DapImportSourceView, DapImportedCompoundView, DapImportedConfigView, DapInlineValueView,
    DapInlineValuesRequest, DapInlineValuesResponse, DapLaunchConfigView, DapProcessView,
    DapProcessesQuery, DapProcessesResponse, DapProtocolInfo, DapRestartResponse,
    DapRunToCursorRequest, DapRunToCursorResponse, DapScopeView, DapScopesQuery, DapScopesResponse,
    DapSessionView, DapSessionsQuery, DapSessionsResponse, DapSetVariableRequest,
    DapSetVariableResponse, DapSourceRequest, DapSourceResponse, DapStackQuery, DapStackResponse,
    DapStepRequest, DapStepResponse, DapStopView, DapThreadView, DapThreadsResponse,
    DapVariableView, DapVariablesQuery, DapVariablesResponse, ErrorCode,
};
use codedon_core::Core;
use codedon_dap::PROTOCOL_META;
use codedon_dap::detect::{AdapterOverride, Detector};
use codedon_dap::session::{
    self, BreakpointEntry, DapError, DapEvent, DapSession, DapState, OutputCategory, SessionFailure,
};
use codedon_dap::transport::{AdapterLaunch, TransportMode};
use codedon_dap::types::{
    Capabilities, ExceptionFilterOptions, FunctionBreakpoint, InitializeRequestArguments,
    InlineValue,
};
use codedon_model::{
    AbsolutePath, DapSessionId, RootRelativePath, TermSessionId, Timestamp, WorkspaceId,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

mod process;

/// Per-workspace live debug sessions (research §6.4: 1 per workspace).
pub const SESSIONS_PER_WORKSPACE: usize = 1;
/// Engine-wide live debug sessions (research §6.4: 2).
pub const SESSIONS_ENGINE: usize = 2;
/// Configurations one compound may reference (a compound is a small batch, not a fleet).
pub const COMPOUND_CONFIGS_MAX: usize = 8;
/// Engine-wide live debug sessions a compound start may reach (schema revision 45).
///
/// A compound is the explicit multi-target start the DAP `startDebugging` semantics describe, so it
/// gets its own batch budget: the ordinary single-start caps (2 engine-wide, 1 per workspace) would
/// refuse every compound with more than one member. Each member is still an ordinary session with
/// every existing capability and limit; the compound budget only raises the *count* for the batch
/// this route starts, and a member that would exceed it is reported as a typed per-member refusal.
pub const COMPOUND_SESSIONS_ENGINE: usize = 16;
/// Per-workspace live debug sessions a compound start may reach (a compound has `COMPOUND_CONFIGS_MAX`
/// members, so this is the same bound expressed per workspace).
pub const COMPOUND_SESSIONS_PER_WORKSPACE: usize = COMPOUND_CONFIGS_MAX;
/// The cap on a compound name or one referenced configuration name (a launch.json label).
const COMPOUND_NAME_BYTES: usize = 256;
/// Terminals an adapter may create per debug session (`runInTerminal` cap).
pub const TERMINALS_PER_SESSION: usize = 2;
/// The engine's per-variable value cap: the SSE frame cap is 64 KiB, so a value is 64 KiB at most.
pub const VARIABLE_VALUE_BYTES: usize = 64 * 1024;
/// The bounded `source` fetch cap.
pub const SOURCE_CONTENT_BYTES: usize = 256 * 1024;
/// Inline values returned for one stop (a UI annotation layer, not a second variables tree).
pub const INLINE_VALUES_MAX: usize = 50;
/// One inline value's text cap (a rendered value is shown beside a source line).
pub const INLINE_VALUE_BYTES: usize = 4 * 1024;
/// One published output line's cap (a debuggee can print a very long line).
pub const OUTPUT_LINE_BYTES: usize = 8 * 1024;
/// The terminal daemon data-directory override the engine's terminal routes already honour.
pub const TERMINAL_DATA_DIR_ENV: &str = "CODEDON_TERMINAL_DATA_DIR";
/// Function breakpoints per session: a UI list, not a symbol search.
pub const FUNCTION_BREAKPOINTS_MAX: usize = 64;
/// Exception-filter conditions per session (one per enabled filter, with headroom).
const EXCEPTION_FILTER_OPTIONS_MAX: usize = 64;
/// A breakpoint condition/hit condition/log message bound (an adapter can be handed this text).
pub const BREAKPOINT_EXPRESSION_BYTES: usize = 4 * 1024;
/// A variable name accepted by `setVariable`.
pub const VARIABLE_NAME_BYTES: usize = 256;
/// The launch.json files the import reads, in merge order (the codedon file wins by name).
const IMPORT_SOURCES: [(&str, &str); 2] = [
    (".vscode/launch.json", "vscode"),
    (".codedon/launch.json", "codedon"),
];
/// The largest launch.json accepted by the import.
const IMPORT_FILE_BYTES: usize = 512 * 1024;

/// Why a debug request failed. Each variant maps to one closed error code.
#[derive(Debug, thiserror::Error)]
pub enum DapServiceError {
    /// No usable adapter with that id was detected.
    #[error("no usable debug adapter {adapter:?}: {reason}")]
    AdapterNotFound {
        /// The requested adapter id.
        adapter: String,
        /// The detection reason (including the searched paths).
        reason: String,
    },
    /// The adapter could not be started or crashed.
    #[error("the debug adapter failed: {0}")]
    AdapterFailed(String),
    /// The adapter never became ready.
    #[error("the debug adapter did not become ready")]
    AdapterNotReady,
    /// No such session (or it was closed).
    #[error("no debug session with that id")]
    SessionNotFound,
    /// The session cap refused the session.
    #[error("the debug session cap is reached")]
    SessionLimit,
    /// The adapter refused a request.
    #[error("{0}")]
    RequestFailed(String),
    /// A request deadline elapsed.
    #[error("{0}")]
    Timeout(String),
    /// The workspace is not trusted.
    #[error("the workspace is not trusted; debugging runs project code with your privileges")]
    LaunchRefused,
    /// The platform denied the attach.
    #[error("{0}")]
    AttachDenied(String),
    /// A reverse request this build refuses.
    #[error("{0}")]
    ReverseUnsupported(String),
    /// A reverse request could not be fulfilled.
    #[error("{0}")]
    ReverseFailed(String),
    /// The launch/attach configuration is invalid.
    #[error("{0}")]
    ConfigInvalid(String),
    /// The session is not in a state that allows the request.
    #[error("{0}")]
    InvalidState(String),
    /// The variables reference belongs to a previous stop.
    #[error("the variable reference belongs to a previous stop; refresh the variables view")]
    StaleReference,
    /// A core refusal (unknown/untrusted workspace, path escape, …).
    #[error(transparent)]
    Core(#[from] codedon_core::CoreError),
    /// The host could not answer a read-only platform probe (process listing).
    #[error("{0}")]
    Unavailable(String),
    /// An unexpected engine-side failure.
    #[error("{0}")]
    Internal(String),
}

impl DapServiceError {
    /// The wire code.
    #[must_use]
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::AdapterNotFound { .. } => ErrorCode::DapAdapterNotFound,
            Self::AdapterFailed(_) => ErrorCode::DapAdapterFailed,
            Self::AdapterNotReady => ErrorCode::DapAdapterNotReady,
            Self::SessionNotFound => ErrorCode::DapSessionNotFound,
            Self::SessionLimit => ErrorCode::DapSessionLimit,
            Self::RequestFailed(_) => ErrorCode::DapRequestFailed,
            Self::Timeout(_) => ErrorCode::DapTimeout,
            Self::LaunchRefused => ErrorCode::DapLaunchRefused,
            Self::AttachDenied(_) => ErrorCode::DapAttachDenied,
            Self::ReverseUnsupported(_) => ErrorCode::DapReverseRequestUnsupported,
            Self::ReverseFailed(_) => ErrorCode::DapReverseRequestFailed,
            Self::ConfigInvalid(_) => ErrorCode::DapConfigInvalid,
            Self::InvalidState(_) => ErrorCode::DapRequestFailed,
            Self::StaleReference => ErrorCode::DapRequestFailed,
            Self::Core(_) => ErrorCode::Internal,
            Self::Unavailable(_) => ErrorCode::Unavailable,
            Self::Internal(_) => ErrorCode::Internal,
        }
    }
}

impl From<DapError> for DapServiceError {
    fn from(error: DapError) -> Self {
        match error {
            DapError::AdapterFailed(reason) => Self::AdapterFailed(reason),
            DapError::AdapterNotReady => Self::AdapterNotReady,
            DapError::RequestFailed {
                command, message, ..
            } => Self::RequestFailed(format!("the adapter refused `{command}`: {message}")),
            DapError::Timeout {
                command,
                elapsed_ms,
            } => Self::Timeout(format!("`{command}` did not answer within {elapsed_ms} ms")),
            DapError::InvalidState { command, state } => {
                Self::InvalidState(format!("`{command}` is not valid in the {state} state"))
            }
            DapError::Disconnected(message) => Self::RequestFailed(message),
            DapError::Framing(error) => Self::AdapterFailed(error.to_string()),
            DapError::StaleReference => Self::StaleReference,
            DapError::CapabilityMissing(capability) => {
                Self::RequestFailed(format!("the adapter does not support {capability}"))
            }
            DapError::Crashed { code, tail } => {
                Self::AdapterFailed(format!("the adapter crashed (code {code:?}) {tail}"))
            }
            DapError::Closed => Self::SessionNotFound,
        }
    }
}

// ── the persisted per-workspace configuration ───────────────────────────────────────────────

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DebugFile {
    #[serde(default)]
    launch_configs: Vec<StoredConfig>,
    /// The compound launch configurations (schema revision 45).
    #[serde(default)]
    compounds: Vec<StoredCompound>,
    #[serde(default)]
    last: Option<String>,
    #[serde(default)]
    watches: Vec<String>,
    #[serde(default)]
    breakpoints: Vec<StoredBreakpoint>,
    #[serde(default)]
    adapter_overrides: BTreeMap<String, String>,
    #[serde(default)]
    exception_filters: Vec<String>,
    /// The remembered per-filter conditions (only enabled ids are stored).
    #[serde(default)]
    exception_filter_options: Vec<codedon_api::DapExceptionFilterOption>,
    #[serde(default)]
    function_breakpoints: Vec<StoredFunctionBreakpoint>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredFunctionBreakpoint {
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    condition: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hit_condition: Option<String>,
}

impl From<&DapFunctionBreakpointInput> for StoredFunctionBreakpoint {
    fn from(input: &DapFunctionBreakpointInput) -> Self {
        Self {
            name: input.name.clone(),
            condition: input.condition.clone(),
            hit_condition: input.hit_condition.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredConfig {
    name: String,
    adapter: String,
    request: String,
    config: Value,
}

impl From<&DapLaunchConfigView> for StoredConfig {
    fn from(view: &DapLaunchConfigView) -> Self {
        Self {
            name: view.name.clone(),
            adapter: view.adapter.clone(),
            request: view.request.clone(),
            config: view.config.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredCompound {
    name: String,
    configurations: Vec<String>,
}

impl From<&DapCompoundView> for StoredCompound {
    fn from(view: &DapCompoundView) -> Self {
        Self {
            name: view.name.clone(),
            configurations: view.configurations.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredBreakpoint {
    path: String,
    line: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    column: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    condition: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hit_condition: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    log_message: Option<String>,
    #[serde(default = "default_true")]
    enabled: bool,
}

fn default_true() -> bool {
    true
}

// ── the live session's engine-side metadata ────────────────────────────────────────────────

struct SessionMeta {
    workspace: WorkspaceId,
    adapter: String,
    adapter_label: String,
    adapter_path: String,
    adapter_version: Option<String>,
    transport: String,
    request: String,
    /// The compound that started this session, when one did (schema revision 45).
    compound: Option<String>,
    created_at: Timestamp,
    updated_at: Timestamp,
    program: Option<String>,
    cwd: String,
    breakpoints: BTreeMap<String, Vec<DapBreakpointInput>>,
    /// The exception filters this session was created with (sent during configuration).
    exception_filters: Vec<String>,
    /// The per-filter conditions this session was created with (sent only when advertised).
    exception_filter_options: Vec<codedon_api::DapExceptionFilterOption>,
    /// The function breakpoints this session was created with.
    function_breakpoints: Vec<DapFunctionBreakpointInput>,
    terminal_sessions: Vec<TermSessionId>,
    failure: Option<String>,
    closed: bool,
}

/// A run-to-cursor in flight: the temporary point to remove when the real stop arrives.
#[derive(Debug)]
struct PendingRunToCursor {
    /// The target source.
    path: RootRelativePath,
    /// The requested 1-based target line.
    line: i64,
    /// The breakpoint set to restore at the next stop (None when an existing point was reused).
    previous: Option<Vec<DapBreakpointInput>>,
    /// The adapter's verified line for the temporary point (after relocation), when it verified.
    verified_line: Option<i64>,
    /// The source digest the temporary point was set against.
    source_sha256: Option<String>,
}

struct DapRuntime {
    id: DapSessionId,
    session: DapSession,
    root: PathBuf,
    /// The `launch`/`attach` command, kept for the configuration phase.
    launch_command: String,
    /// The adapter's launch/attach arguments after `${…}` substitution.
    launch_arguments: Value,
    /// True once the `launch`/`attach` request has been written (the engine sends it immediately
    /// after `initialize` answers, because debugpy waits for it before sending `initialized`).
    launch_sent: std::sync::atomic::AtomicBool,
    /// The run-to-cursor in flight (at most one; a second request while pending is refused).
    run_to_cursor: Mutex<Option<PendingRunToCursor>>,
    meta: Mutex<SessionMeta>,
}

impl std::fmt::Debug for DapRuntime {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("DapRuntime").finish_non_exhaustive()
    }
}

impl DapRuntime {
    fn meta(&self) -> std::sync::MutexGuard<'_, SessionMeta> {
        self.meta.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

// ── the service ────────────────────────────────────────────────────────────────────────────

/// The engine's debugger service.
pub struct DapService {
    core: Arc<Core>,
    data_dir: PathBuf,
    detector: Arc<Detector>,
    /// The shell installer's adapter root (`<data>/dap/adapters`); the detector probes it, and a
    /// change here invalidates the 60 s detection cache (an install finished while the window was
    /// open must be visible without waiting for a TTL).
    install_root: PathBuf,
    install_root_seen: Mutex<Option<std::time::SystemTime>>,
    sessions: Mutex<HashMap<DapSessionId, Arc<DapRuntime>>>,
}

impl std::fmt::Debug for DapService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DapService")
            .field(
                "sessions",
                &self
                    .sessions
                    .lock()
                    .map(|map| map.len())
                    .unwrap_or_default(),
            )
            .finish_non_exhaustive()
    }
}

impl DapService {
    /// Build the service for one engine run.
    #[must_use]
    pub fn new(core: Arc<Core>, data_dir: &codedon_model::AbsolutePath) -> Arc<Self> {
        let data_dir = PathBuf::from(data_dir.as_str());
        let install_root = data_dir.join("dap").join("adapters");
        Arc::new(Self {
            core,
            data_dir,
            detector: Arc::new(Detector::new().with_install_root(install_root.clone())),
            install_root,
            install_root_seen: Mutex::new(None),
            sessions: Mutex::new(HashMap::new()),
        })
    }

    /// The shell installer's adapter root (`<data>/dap/adapters`).
    #[must_use]
    pub fn install_root(&self) -> &Path {
        &self.install_root
    }

    /// Invalidate the detection cache when the managed-install root changed since the last scan.
    ///
    /// The shell installs into this directory while the window is open; the detector caches for
    /// 60 s, so without this the Debug dock would report `not_installed` for up to a minute after a
    /// successful install. A directory that does not exist is a valid "no managed installs" state.
    fn refresh_managed_installs(&self) {
        let modified = std::fs::metadata(&self.install_root)
            .and_then(|metadata| metadata.modified())
            .ok();
        let mut seen = self
            .install_root_seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if *seen != modified {
            *seen = modified;
            self.detector.invalidate();
        }
    }

    fn config_path(&self, workspace: &WorkspaceId) -> PathBuf {
        self.data_dir
            .join("workspaces")
            .join(workspace.as_str())
            .join("debug.json")
    }

    fn read_file(&self, workspace: &WorkspaceId) -> DebugFile {
        let path = self.config_path(workspace);
        match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|error| {
                tracing::warn!(path = %path.display(), error = %error, "dap.config_unreadable");
                DebugFile::default()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => DebugFile::default(),
            Err(error) => {
                tracing::warn!(path = %path.display(), error = %error, "dap.config_read_failed");
                DebugFile::default()
            }
        }
    }

    fn write_file(&self, workspace: &WorkspaceId, file: &DebugFile) -> Result<(), DapServiceError> {
        let path = self.config_path(workspace);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| {
                DapServiceError::Internal(format!("cannot create {}: {error}", parent.display()))
            })?;
        }
        let text = serde_json::to_string_pretty(file)
            .map_err(|error| DapServiceError::Internal(format!("config serialise: {error}")))?;
        // Same-directory temp + rename, the engine's atomic-write policy for small state files.
        let temporary = path.with_extension("json.tmp");
        std::fs::write(&temporary, text.as_bytes()).map_err(|error| {
            DapServiceError::Internal(format!("cannot write {}: {error}", temporary.display()))
        })?;
        std::fs::rename(&temporary, &path).map_err(|error| {
            DapServiceError::Internal(format!("cannot replace {}: {error}", path.display()))
        })?;
        Ok(())
    }

    fn root_of(&self, workspace: &WorkspaceId) -> Result<(PathBuf, bool), DapServiceError> {
        let summary = self.core.workspace(workspace)?;
        Ok((native_workspace_root(summary.root.path()), summary.trusted))
    }

    fn live_sessions(&self) -> Vec<Arc<DapRuntime>> {
        self.sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .filter(|runtime| !runtime.meta().closed && runtime.session.state().is_live())
            .cloned()
            .collect()
    }

    // ── adapters ─────────────────────────────────────────────────────────────────────────

    /// `GET /v1/dap/adapters`: the registry probed with the 60 s cache (blocking probes run off the
    /// async runtime).
    pub async fn adapters(&self) -> DapAdaptersResponse {
        let protocol = DapProtocolInfo {
            spec: PROTOCOL_META.spec.to_string(),
            schema_sha256: PROTOCOL_META.schema_sha256.to_string(),
            definitions: PROTOCOL_META.definitions as u32,
        };
        if std::env::var("CODEDON_TEST_DAP_ADAPTER").is_ok() {
            let adapters = ["python", "lldb-dap", "codelldb", "go", "dotnet"]
                .iter()
                .filter_map(|id| test_detection(id))
                .map(|detection| adapter_info(&detection))
                .collect();
            return DapAdaptersResponse {
                protocol,
                adapters,
                probed_at: crate::b3::now(),
            };
        }
        self.refresh_managed_installs();
        let detector = Arc::clone(&self.detector);
        let detections = tokio::task::spawn_blocking(move || detector.detect_all())
            .await
            .unwrap_or_default();
        DapAdaptersResponse {
            protocol,
            adapters: detections.iter().map(adapter_info).collect(),
            probed_at: crate::b3::now(),
        }
    }

    // ── the attach process browser ─────────────────────────────────────────────────────

    /// `GET /v1/dap/processes`: the bounded attach process browser.
    ///
    /// Read-only and unprivileged: the engine lists what the OS exposes, filters and pages the
    /// result, and never opens a handle or asks for elevation. A probe failure is a typed
    /// `unavailable`, not an empty success.
    pub async fn processes(
        &self,
        query: &DapProcessesQuery,
    ) -> Result<DapProcessesResponse, DapServiceError> {
        // The route is scoped to a real workspace (the same root the attach would run in); this
        // also keeps the route from being a host-wide process oracle for an unregistered caller.
        self.root_of(&query.workspace)?;
        let filter = match query
            .filter
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
        {
            Some(text) => {
                if text.len() > 128 {
                    return Err(DapServiceError::ConfigInvalid(
                        "the process filter is longer than 128 bytes".to_string(),
                    ));
                }
                Some(text.to_lowercase())
            }
            None => None,
        };
        let limit = query.limit.unwrap_or(100).clamp(1, DAP_PROCESSES_MAX) as usize;
        let rows: Vec<process::ProcessRow> = process::enumerate_processes()
            .await
            .map_err(DapServiceError::Unavailable)?
            .into_iter()
            // Pid 0 is the platform's idle/kernel pseudo-process; it has no attachable address.
            .filter(|row| row.pid != 0)
            .collect();
        let mut matching: Vec<&process::ProcessRow> = rows
            .iter()
            .filter(|row| match &filter {
                Some(filter) => {
                    row.name.to_lowercase().contains(filter) || row.pid.to_string().contains(filter)
                }
                None => true,
            })
            .collect();
        matching.sort_by(|left, right| {
            left.name
                .to_lowercase()
                .cmp(&right.name.to_lowercase())
                .then(left.pid.cmp(&right.pid))
        });
        let total = u64::try_from(matching.len()).unwrap_or(u64::MAX);
        let truncated = matching.len() > limit;
        let unknown_arch = matching.iter().filter(|row| row.arch.is_none()).count();
        let rows = matching
            .into_iter()
            .take(limit)
            .map(|row| DapProcessView {
                pid: row.pid,
                name: row.name.clone(),
                arch: row.arch.clone(),
            })
            .collect();
        Ok(DapProcessesResponse {
            processes: rows,
            total,
            truncated,
            note: (unknown_arch > 0).then(|| {
                format!(
                    "{unknown_arch} process{} exposed no readable executable image; their architecture is unknown",
                    if unknown_arch == 1 { "" } else { "es" }
                )
            }),
        })
    }

    // ── configuration ───────────────────────────────────────────────────────────────────

    /// `GET /v1/dap/config`.
    pub fn config(&self, query: &DapConfigQuery) -> Result<DapConfigResponse, DapServiceError> {
        let (root, _trusted) = self.root_of(&query.workspace)?;
        let file = self.read_file(&query.workspace);
        let mut breakpoints: Vec<DapBreakpointView> = Vec::new();
        for stored in &file.breakpoints {
            let stale = match RootRelativePath::parse(&stored.path) {
                Ok(path) => self.source_changed(&root, &path, None),
                Err(error) => {
                    tracing::warn!(path = %stored.path, error = %error, "dap.stored_breakpoint_invalid");
                    continue;
                }
            };
            let Ok(path) = RootRelativePath::parse(&stored.path) else {
                continue;
            };
            breakpoints.push(DapBreakpointView {
                path,
                line: stored.line,
                column: stored.column,
                condition: stored.condition.clone(),
                hit_condition: stored.hit_condition.clone(),
                log_message: stored.log_message.clone(),
                enabled: stored.enabled,
                verified: false,
                verified_line: None,
                message: None,
                adapter_id: None,
                stale,
            });
        }
        let detected = self.detected_suggestion(&root, query.file.as_ref());
        Ok(DapConfigResponse {
            workspace: query.workspace.clone(),
            launch_configs: file
                .launch_configs
                .iter()
                .map(|stored| DapLaunchConfigView {
                    name: stored.name.clone(),
                    adapter: stored.adapter.clone(),
                    request: stored.request.clone(),
                    config: stored.config.clone(),
                    basis: None,
                })
                .collect(),
            compounds: file
                .compounds
                .iter()
                .map(|stored| DapCompoundView {
                    name: stored.name.clone(),
                    configurations: stored.configurations.clone(),
                })
                .collect(),
            last: file.last,
            watches: file.watches,
            breakpoints,
            adapter_overrides: file
                .adapter_overrides
                .iter()
                .map(|(adapter, path)| DapAdapterOverrideView {
                    adapter: adapter.clone(),
                    path: path.clone(),
                })
                .collect(),
            exception_filters: file.exception_filters.clone(),
            exception_filter_options: file.exception_filter_options.clone(),
            function_breakpoints: file
                .function_breakpoints
                .iter()
                .map(|stored| DapFunctionBreakpointView {
                    name: stored.name.clone(),
                    condition: stored.condition.clone(),
                    hit_condition: stored.hit_condition.clone(),
                    verified: false,
                    message: None,
                    adapter_id: None,
                    line: None,
                })
                .collect(),
            detected,
        })
    }

    /// `PUT /v1/dap/config`: validate every launch configuration and the breakpoint paths, then
    /// write the file atomically.
    pub fn set_config(
        &self,
        request: &DapConfigSetRequest,
    ) -> Result<DapConfigResponse, DapServiceError> {
        let (root, _trusted) = self.root_of(&request.workspace)?;
        let context = codedon_dap::config::SubstitutionContext {
            workspace_folder: Some(root.clone()),
            file: None,
            relative_file: None,
        };
        let mut stored_configs = Vec::new();
        for view in &request.launch_configs {
            let launch = codedon_dap::config::LaunchConfig {
                name: view.name.clone(),
                adapter: view.adapter.clone(),
                request: codedon_dap::config::RequestKind::parse(&view.request)
                    .map_err(|error| DapServiceError::ConfigInvalid(error.to_string()))?,
                config: view.config.clone(),
            };
            codedon_dap::config::validate(&launch, &root, &context)
                .map_err(|error| DapServiceError::ConfigInvalid(error.to_string()))?;
            stored_configs.push(StoredConfig::from(view));
        }
        let stored_compounds = validate_compounds(&request.compounds, &stored_configs)?;
        let mut stored_breakpoints = Vec::new();
        for set in &request.breakpoints {
            for input in &set.breakpoints {
                stored_breakpoints.push(StoredBreakpoint {
                    path: set.path.as_str().to_string(),
                    line: input.line,
                    column: input.column,
                    condition: input.condition.clone(),
                    hit_condition: input.hit_condition.clone(),
                    log_message: input.log_message.clone(),
                    enabled: input.enabled,
                });
            }
        }
        let file = DebugFile {
            launch_configs: stored_configs,
            compounds: stored_compounds,
            last: request.last.clone(),
            watches: request.watches.clone(),
            breakpoints: stored_breakpoints,
            adapter_overrides: request
                .adapter_overrides
                .iter()
                .map(|view| (view.adapter.clone(), view.path.clone()))
                .collect(),
            exception_filters: validate_exception_filters(&request.exception_filters, None)?,
            exception_filter_options: validate_exception_filter_options(
                &request.exception_filter_options,
                &request.exception_filters,
                None,
                None,
            )?,
            function_breakpoints: request
                .function_breakpoints
                .iter()
                .map(StoredFunctionBreakpoint::from)
                .collect(),
        };
        validate_function_breakpoints(&request.function_breakpoints)?;
        self.write_file(&request.workspace, &file)?;
        self.config(&DapConfigQuery {
            workspace: request.workspace.clone(),
            file: None,
        })
    }

    /// `POST /v1/dap/config/import`: read and merge `.vscode/launch.json` and
    /// `.codedon/launch.json` into the stored configurations.
    ///
    /// This is a **file import**, not an execution path: nothing is spawned, the adapter registry is
    /// only used to map VS Code `type` strings to registry ids, and every candidate configuration is
    /// run through the same validator a stored configuration passes. A candidate that does not
    /// validate is reported in `skipped` with its reason instead of being written.
    pub fn import_config(
        &self,
        request: &DapConfigImportRequest,
    ) -> Result<DapConfigImportResponse, DapServiceError> {
        let (root, _trusted) = self.root_of(&request.workspace)?;
        let mut file = self.read_file(&request.workspace);
        let (sources, imported, imported_compounds, mut skipped) = import_launch_files(&root);
        for row in &imported {
            let stored = StoredConfig {
                name: row.name.clone(),
                adapter: row.adapter.clone(),
                request: row.request.clone(),
                config: row.config.clone(),
            };
            match file
                .launch_configs
                .iter_mut()
                .find(|existing| existing.name == row.name)
            {
                Some(existing) => *existing = stored,
                None => file.launch_configs.push(stored),
            }
        }
        // A compound is merged only when every configuration it names resolves against the merged
        // stored set (the import just merged both files' configurations). A compound with a missing
        // reference is reported in `skipped` and never stored: its start would fail for that member,
        // and inventing a configuration is not honest.
        let stored_names: BTreeSet<String> = file
            .launch_configs
            .iter()
            .map(|stored| stored.name.clone())
            .collect();
        let mut accepted_compounds = Vec::new();
        for compound in imported_compounds {
            let missing: Vec<&String> = compound
                .configurations
                .iter()
                .filter(|name| !stored_names.contains(*name))
                .collect();
            if !missing.is_empty() {
                skipped.push(format!(
                    "{}: compound {:?}: no stored launch configuration named {}",
                    compound.source,
                    compound.name,
                    missing
                        .iter()
                        .map(|name| format!("{name:?}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
                continue;
            }
            let stored = StoredCompound {
                name: compound.name.clone(),
                configurations: compound.configurations.clone(),
            };
            match file
                .compounds
                .iter_mut()
                .find(|existing| existing.name == compound.name)
            {
                Some(existing) => *existing = stored,
                None => file.compounds.push(stored),
            }
            accepted_compounds.push(compound);
        }
        if !imported.is_empty() || !accepted_compounds.is_empty() {
            if file.last.is_none() {
                file.last = imported.first().map(|row| row.name.clone());
            }
            self.write_file(&request.workspace, &file)?;
        }
        let config = self.config(&DapConfigQuery {
            workspace: request.workspace.clone(),
            file: None,
        })?;
        Ok(DapConfigImportResponse {
            workspace: request.workspace.clone(),
            sources,
            imported,
            compounds: accepted_compounds,
            skipped,
            config,
        })
    }

    /// `POST /v1/dap/compounds/start`: start every configuration a stored compound names, each as
    /// its own independent debug session (the DAP `startDebugging` semantics).
    ///
    /// The route is a batch and reports honestly: every referenced configuration is attempted once,
    /// in declared order, and each result either carries the created session or the typed refusal
    /// that member hit. A member's failure never rolls back an earlier member and never turns a
    /// missing session into a fake one. The compound's start itself (trust, an unknown compound
    /// name) is the ordinary typed refusal.
    pub async fn start_compound(
        self: &Arc<Self>,
        request: &DapCompoundStartRequest,
    ) -> Result<DapCompoundStartResponse, DapServiceError> {
        let (_root, trusted) = self.root_of(&request.workspace)?;
        if !trusted {
            return Err(DapServiceError::LaunchRefused);
        }
        if request.name.is_empty() {
            return Err(DapServiceError::ConfigInvalid(
                "a compound name must not be empty".to_string(),
            ));
        }
        if request.name.len() > COMPOUND_NAME_BYTES {
            return Err(DapServiceError::ConfigInvalid(format!(
                "the compound name is {} bytes; the cap is {COMPOUND_NAME_BYTES}",
                request.name.len()
            )));
        }
        let file = self.read_file(&request.workspace);
        let compound = file
            .compounds
            .iter()
            .find(|stored| stored.name == request.name)
            .cloned()
            .ok_or_else(|| {
                DapServiceError::ConfigInvalid(format!(
                    "no stored compound named {:?}; import a launch.json or add one",
                    request.name
                ))
            })?;
        let mut results: Vec<DapCompoundConfigResultView> =
            Vec::with_capacity(compound.configurations.len());
        let mut started = 0u32;
        for configuration in &compound.configurations {
            let Some(stored) = file
                .launch_configs
                .iter()
                .find(|stored| &stored.name == configuration)
            else {
                results.push(DapCompoundConfigResultView {
                    configuration: configuration.clone(),
                    session: None,
                    error: Some(DapCompoundErrorView {
                        code: ErrorCode::DapConfigInvalid,
                        message: format!(
                            "no stored launch configuration named {configuration:?}; the compound cannot start it"
                        ),
                    }),
                });
                continue;
            };
            let create = DapCreateRequest {
                workspace: request.workspace.clone(),
                adapter: stored.adapter.clone(),
                request: stored.request.clone(),
                config: stored.config.clone(),
                name: Some(stored.name.clone()),
                breakpoints: request.breakpoints.clone(),
                watches: request.watches.clone(),
                file: request.file.clone(),
                exception_filters: request.exception_filters.clone(),
                exception_filter_options: request.exception_filter_options.clone(),
                function_breakpoints: request.function_breakpoints.clone(),
            };
            match self.create_inner(&create, Some(&compound.name)).await {
                Ok(view) => {
                    started += 1;
                    results.push(DapCompoundConfigResultView {
                        configuration: configuration.clone(),
                        session: Some(view.id),
                        error: None,
                    });
                }
                Err(error) => results.push(DapCompoundConfigResultView {
                    configuration: configuration.clone(),
                    session: None,
                    error: Some(DapCompoundErrorView {
                        code: error.code(),
                        message: error.to_string(),
                    }),
                }),
            }
        }
        let failed = u32::try_from(results.len()).unwrap_or(u32::MAX) - started;
        tracing::info!(
            workspace = request.workspace.as_str(),
            compound = request.name.as_str(),
            members = results.len(),
            started,
            failed,
            "dap.compound_started"
        );
        Ok(DapCompoundStartResponse {
            workspace: request.workspace.clone(),
            compound: compound.name,
            results,
        })
    }

    fn detected_suggestion(
        &self,
        root: &Path,
        active: Option<&RootRelativePath>,
    ) -> Vec<DapLaunchConfigView> {
        let mut entries = Vec::new();
        if let Ok(directory) = std::fs::read_dir(root) {
            for entry in directory.flatten().take(256) {
                entries.push(entry.file_name().to_string_lossy().to_string());
            }
        }
        let mut suggestions = Vec::new();
        if let Some(detected) = codedon_dap::config::detect_workspace(root, &entries) {
            suggestions.push(DapLaunchConfigView {
                name: detected.name,
                adapter: detected.adapter.to_string(),
                request: match detected.request {
                    codedon_dap::config::RequestKind::Launch => "launch".to_string(),
                    codedon_dap::config::RequestKind::Attach => "attach".to_string(),
                },
                config: detected.config,
                basis: Some(detected.basis),
            });
        }
        if let Some(active) = active
            && active.as_str().ends_with(".py")
            && !suggestions.iter().any(|view| view.adapter == "python")
        {
            suggestions.push(DapLaunchConfigView {
                name: format!("Python: {}", active.as_str()),
                adapter: "python".to_string(),
                request: "launch".to_string(),
                config: json!({
                    "program": active.as_str(),
                    "args": [],
                    "cwd": "${workspaceFolder}",
                    "console": "internalConsole",
                }),
                basis: Some("the active file is Python".to_string()),
            });
        }
        suggestions
    }

    // ── sessions ───────────────────────────────────────────────────────────────────────

    /// `POST /v1/dap/sessions`: trust check, cap, detection, validation, spawn, handshake.
    pub async fn create(
        self: &Arc<Self>,
        request: &DapCreateRequest,
    ) -> Result<DapSessionView, DapServiceError> {
        self.create_inner(request, None).await
    }

    /// The create path shared by a single start and a compound member.
    ///
    /// `compound` names the compound that is starting this member (schema revision 45). A single
    /// start keeps the ordinary caps (2 engine-wide, 1 per workspace); a compound member gets the
    /// batch budget ([`COMPOUND_SESSIONS_ENGINE`]/[`COMPOUND_SESSIONS_PER_WORKSPACE`]) because a
    /// compound's whole point is to start several targets at once. Every other rule is identical.
    async fn create_inner(
        self: &Arc<Self>,
        request: &DapCreateRequest,
        compound: Option<&str>,
    ) -> Result<DapSessionView, DapServiceError> {
        let (root, trusted) = self.root_of(&request.workspace)?;
        if !trusted {
            return Err(DapServiceError::LaunchRefused);
        }
        let live = self.live_sessions();
        let per_workspace = live
            .iter()
            .filter(|runtime| runtime.meta().workspace == request.workspace)
            .count();
        let (engine_cap, workspace_cap) = match compound {
            Some(_) => (COMPOUND_SESSIONS_ENGINE, COMPOUND_SESSIONS_PER_WORKSPACE),
            None => (SESSIONS_ENGINE, SESSIONS_PER_WORKSPACE),
        };
        if live.len() >= engine_cap || per_workspace >= workspace_cap {
            return Err(DapServiceError::SessionLimit);
        }
        let file = self.read_file(&request.workspace);
        let overrides: BTreeMap<String, AdapterOverride> = file
            .adapter_overrides
            .iter()
            .map(|(adapter, path)| {
                (
                    adapter.clone(),
                    AdapterOverride {
                        path: Some(PathBuf::from(path)),
                        ..AdapterOverride::default()
                    },
                )
            })
            .collect();
        let requested_adapter = request.adapter.clone();
        let detection = if let Some(detection) = test_detection(&requested_adapter) {
            // The test hook (`CODEDON_TEST_DAP_ADAPTER`): a real fake DAP binary, never used by the
            // product, exactly like `CODEDON_TEST_LSP_SERVER`. It still runs as a real child over
            // real stdio/TCP; only detection is bypassed.
            detection
        } else {
            let detector =
                Detector::with_overrides(overrides).with_install_root(self.install_root.clone());
            let adapter = requested_adapter.clone();
            tokio::task::spawn_blocking(move || detector.detect(&adapter))
                .await
                .map_err(|error| DapServiceError::Internal(error.to_string()))?
        };
        if !detection.available {
            return Err(DapServiceError::AdapterNotFound {
                adapter: requested_adapter,
                reason: detection
                    .reason
                    .unwrap_or_else(|| "not_installed".to_string()),
            });
        }
        let request_kind = codedon_dap::config::RequestKind::parse(&request.request)
            .map_err(|error| DapServiceError::ConfigInvalid(error.to_string()))?;
        // Validate the remembered exception-filter conditions before any adapter is spawned: a
        // condition for an id that is not enabled, or a duplicate, is a configuration refusal.
        let exception_filter_options = validate_exception_filter_options(
            &request.exception_filter_options,
            &request.exception_filters,
            None,
            None,
        )?;
        let context = codedon_dap::config::SubstitutionContext {
            workspace_folder: Some(root.clone()),
            file: request.file.as_ref().map(|path| root.join(path.as_str())),
            relative_file: request.file.as_ref().map(|path| path.as_str().to_string()),
        };
        let launch_config = codedon_dap::config::LaunchConfig {
            name: request
                .name
                .clone()
                .unwrap_or_else(|| request.adapter.clone()),
            adapter: request.adapter.clone(),
            request: request_kind,
            config: request.config.clone(),
        };
        let validated =
            codedon_dap::config::validate(&launch_config, &root, &context).map_err(|error| {
                // The attach refusal is a policy answer, not a parse error: keep the typed code.
                match error {
                    codedon_dap::config::ConfigError::AttachPidMissing
                    | codedon_dap::config::ConfigError::AttachPidInvalid => {
                        DapServiceError::AttachDenied(format!("attach needs a typed pid: {error}"))
                    }
                    other => DapServiceError::ConfigInvalid(other.to_string()),
                }
            })?;
        if request.request == "attach" {
            // The platform denial wording is the adapter's; the engine records the *intent* so a
            // failed attach can be mapped to `dap_attach_denied` by the reverse/exit path.
            tracing::info!(
                workspace = request.workspace.as_str(),
                pid = validated.process_id,
                "dap.attach_requested"
            );
        }
        let transport = match detection.transport.as_str() {
            "tcp" => TransportMode::ListenLine,
            _ => TransportMode::Stdio,
        };
        let argv = if std::env::var("CODEDON_TEST_DAP_ADAPTER").is_ok() {
            detection.argv.clone()
        } else {
            codedon_dap::detect::launch_argv(&detection, &transport)
        };
        tracing::info!(
            adapter = request.adapter.as_str(),
            argv = ?codedon_dap::session::redact_argv(&argv),
            transport = transport_label(transport),
            "dap.adapter_spawn"
        );
        // A managed install may need environment of its own (`PYTHONPATH` for a `pip --target`
        // debugpy); the launch configuration's `env` is applied last, so a user override wins.
        let mut adapter_env: BTreeMap<String, String> = detection.env.clone();
        adapter_env.extend(
            validated
                .env
                .iter()
                .map(|(key, value)| (key.clone(), value.clone())),
        );
        let adapter_launch = AdapterLaunch {
            adapter: request.adapter.clone(),
            argv,
            cwd: Some(root.clone()),
            env: adapter_env,
            transport,
        };
        let (session, events) = session::connect(adapter_launch).await.map_err(|error| {
            let service_error: DapServiceError = error.into();
            match service_error {
                DapServiceError::AdapterNotReady => DapServiceError::AdapterNotReady,
                other => other,
            }
        })?;
        let now = crate::b3::now();
        let meta = SessionMeta {
            workspace: request.workspace.clone(),
            adapter: request.adapter.clone(),
            adapter_label: detection.label.clone(),
            adapter_path: detection
                .path
                .clone()
                .unwrap_or_else(|| detection.argv.first().cloned().unwrap_or_default()),
            adapter_version: detection.version.clone(),
            transport: transport_label(transport).to_string(),
            request: request.request.clone(),
            compound: compound.map(str::to_string),
            created_at: now,
            updated_at: now,
            program: validated
                .program
                .as_ref()
                .map(|path| path.to_string_lossy().to_string()),
            cwd: validated.cwd.to_string_lossy().to_string(),
            breakpoints: group_breakpoints(&request.breakpoints),
            exception_filters: validate_exception_filters(&request.exception_filters, None)?,
            exception_filter_options,
            function_breakpoints: {
                validate_function_breakpoints(&request.function_breakpoints)?;
                request.function_breakpoints.clone()
            },
            terminal_sessions: Vec::new(),
            failure: None,
            closed: false,
        };
        let id = DapSessionId::mint();
        let runtime = Arc::new(DapRuntime {
            id: id.clone(),
            session: session.clone(),
            root: root.clone(),
            launch_command: launch_config.request.command().to_string(),
            launch_arguments: launch_arguments_with_program(
                &validated.passthrough,
                validated.program.as_deref(),
            ),
            launch_sent: std::sync::atomic::AtomicBool::new(false),
            run_to_cursor: Mutex::new(None),
            meta: Mutex::new(meta),
        });
        self.sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id.clone(), Arc::clone(&runtime));
        // The event loop owns the receiver for the session's whole life.
        self.spawn_event_loop(Arc::clone(&runtime), events);
        // The handshake runs off the request path: the route answers `201` with the session in
        // `initializing`, and the `dap.*` events report every subsequent transition.
        Arc::clone(self).spawn_handshake(Arc::clone(&runtime));
        // Persist the per-project state the session was created with (the old product remembered
        // the last config, the watches, the breakpoints, the exception filters and the function
        // breakpoints per project).
        self.persist_session_state(request);
        tracing::info!(
            session = id.as_str(),
            workspace = request.workspace.as_str(),
            adapter = request.adapter.as_str(),
            "dap.session_created"
        );
        Ok(self.view_from(&id, &runtime))
    }

    /// Merge a session's remembered state into the workspace's `debug.json`.
    fn persist_session_state(&self, request: &DapCreateRequest) {
        let workspace = &request.workspace;
        let last = request.name.as_deref();
        let watches = &request.watches;
        let breakpoints = &request.breakpoints;
        let exception_filters = &request.exception_filters;
        let exception_filter_options = &request.exception_filter_options;
        let function_breakpoints = &request.function_breakpoints;
        let mut file = self.read_file(workspace);
        if let Some(last) = last {
            file.last = Some(last.to_string());
        }
        if !watches.is_empty() {
            file.watches = watches.to_vec();
        }
        for set in breakpoints {
            file.breakpoints
                .retain(|stored| stored.path != set.path.as_str());
            for input in &set.breakpoints {
                file.breakpoints.push(StoredBreakpoint {
                    path: set.path.as_str().to_string(),
                    line: input.line,
                    column: input.column,
                    condition: input.condition.clone(),
                    hit_condition: input.hit_condition.clone(),
                    log_message: input.log_message.clone(),
                    enabled: input.enabled,
                });
            }
        }
        if !exception_filters.is_empty() {
            file.exception_filters = exception_filters.to_vec();
            file.exception_filter_options = exception_filter_options.to_vec();
        }
        if !function_breakpoints.is_empty() {
            file.function_breakpoints = function_breakpoints
                .iter()
                .map(StoredFunctionBreakpoint::from)
                .collect();
        }
        if let Err(error) = self.write_file(workspace, &file) {
            tracing::warn!(error = %error, "dap.config_write_failed");
        }
    }

    /// `GET /v1/dap/sessions`.
    pub fn sessions(&self, query: &DapSessionsQuery) -> DapSessionsResponse {
        let mut sessions: Vec<DapSessionView> = self
            .sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|(_, runtime)| match &query.workspace {
                Some(workspace) => &runtime.meta().workspace == workspace,
                None => true,
            })
            .map(|(id, runtime)| self.view_from(id, runtime))
            .collect();
        sessions.sort_by_key(|session| std::cmp::Reverse(session.created_at));
        DapSessionsResponse { sessions }
    }

    /// `GET /v1/dap/sessions/{id}`.
    pub fn view(&self, id: &DapSessionId) -> Result<DapSessionView, DapServiceError> {
        let runtime = self.runtime(id)?;
        Ok(self.view_from(id, &runtime))
    }

    fn runtime(&self, id: &DapSessionId) -> Result<Arc<DapRuntime>, DapServiceError> {
        self.sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(id)
            .cloned()
            .ok_or(DapServiceError::SessionNotFound)
    }

    fn view_from(&self, id: &DapSessionId, runtime: &DapRuntime) -> DapSessionView {
        let meta = runtime.meta();
        let state = runtime.session.state();
        let capabilities = runtime.session.capabilities();
        let last_stop = runtime.session.last_stop().map(|stop| DapStopView {
            reason: stop.reason,
            description: stop.description,
            thread: stop.thread_id,
            all_threads_stopped: stop.all_threads_stopped.unwrap_or(false),
        });
        DapSessionView {
            id: id.clone(),
            workspace: meta.workspace.clone(),
            adapter: meta.adapter.clone(),
            adapter_label: meta.adapter_label.clone(),
            adapter_path: meta.adapter_path.clone(),
            adapter_version: meta.adapter_version.clone(),
            transport: meta.transport.clone(),
            request: meta.request.clone(),
            compound: meta.compound.clone(),
            state: state.as_str().to_string(),
            created_at: meta.created_at,
            updated_at: meta.updated_at,
            program: meta.program.clone(),
            cwd: meta.cwd.clone(),
            capabilities: capabilities_view(&capabilities),
            stop_generation: runtime.session.stop_generation(),
            last_stop,
            exit_code: runtime.session.exit_code(),
            failure: meta.failure.clone().or_else(|| {
                runtime
                    .session
                    .failure()
                    .map(|failure: SessionFailure| failure.message)
            }),
            terminal_sessions: meta.terminal_sessions.clone(),
        }
    }

    /// `DELETE /v1/dap/sessions/{id}`: answer `202 disconnecting` and tear down in the background.
    pub fn close(&self, id: &DapSessionId) -> Result<DapCloseResponse, DapServiceError> {
        let runtime = self.runtime(id)?;
        {
            let mut meta = runtime.meta();
            if meta.closed {
                return Ok(DapCloseResponse {
                    session: id.clone(),
                    state: "disconnecting".to_string(),
                });
            }
            meta.closed = true;
            meta.updated_at = crate::b3::now();
        }
        // A run-to-cursor cannot be honoured on a closing session; drop it without pretending it
        // stopped (the close is the outcome).
        *runtime
            .run_to_cursor
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        let id = id.clone();
        let runtime = Arc::clone(&runtime);
        let spawn_id = id.clone();
        tokio::spawn(async move {
            runtime.session.close(true).await;
            tracing::info!(session = spawn_id.as_str(), "dap.session_closed");
        });
        Ok(DapCloseResponse {
            session: id,
            state: "disconnecting".to_string(),
        })
    }

    // ── breakpoints ────────────────────────────────────────────────────────────────────

    /// `POST /v1/dap/sessions/{id}/breakpoints`.
    pub async fn set_breakpoints(
        &self,
        id: &DapSessionId,
        request: &DapBreakpointsRequest,
    ) -> Result<DapBreakpointsResponse, DapServiceError> {
        let runtime = self.runtime(id)?;
        let state = runtime.session.state();
        let capabilities = runtime.session.capabilities();
        let gate = !matches!(
            state,
            DapState::Created | DapState::Initializing | DapState::Configuring
        );
        validate_breakpoint_inputs(
            &request.breakpoints,
            if gate { Some(&capabilities) } else { None },
        )?;
        let absolute = runtime.root.join(request.path.as_str());
        let digest = match &request.source_sha256 {
            Some(digest) => Some(digest.clone()),
            None => self.digest_of(&absolute),
        };
        let entries: Vec<BreakpointEntry> = breakpoint_entries(&request.breakpoints);
        runtime
            .session
            .set_breakpoints(&request.path, &absolute, entries, digest.clone())
            .await?;
        {
            let mut meta = runtime.meta();
            meta.breakpoints.insert(
                request.path.as_str().to_string(),
                request.breakpoints.clone(),
            );
            meta.updated_at = crate::b3::now();
        }
        let verification = runtime.session.breakpoints();
        let entries = verification
            .get(request.path.as_str())
            .cloned()
            .unwrap_or_default();
        let stale = match &digest {
            Some(_) => false,
            None => false,
        };
        let views: Vec<DapBreakpointView> = request
            .breakpoints
            .iter()
            .enumerate()
            .map(|(index, input)| match entries.get(index) {
                Some(entry) => breakpoint_view(&request.path, input, entry, stale),
                None => breakpoint_view(
                    &request.path,
                    input,
                    &BreakpointEntry {
                        line: input.line,
                        column: input.column,
                        condition: input.condition.clone(),
                        hit_condition: input.hit_condition.clone(),
                        log_message: input.log_message.clone(),
                        enabled: input.enabled,
                        verified: false,
                        verified_line: None,
                        adapter_id: None,
                        message: None,
                    },
                    stale,
                ),
            })
            .collect();
        self.persist_breakpoints(&runtime, &request.path, &request.breakpoints);
        self.publish_breakpoints(&runtime, &request.path, &views);
        Ok(DapBreakpointsResponse {
            path: request.path.clone(),
            breakpoints: views,
            generation: runtime.session.stop_generation(),
        })
    }

    // ── threads / stack / scopes / variables ─────────────────────────────────────────

    /// `GET /v1/dap/sessions/{id}/threads`.
    pub async fn threads(&self, id: &DapSessionId) -> Result<DapThreadsResponse, DapServiceError> {
        let runtime = self.runtime(id)?;
        let response = runtime.session.threads().await?;
        Ok(DapThreadsResponse {
            threads: response
                .threads
                .iter()
                .map(|thread| DapThreadView {
                    id: thread.id,
                    name: thread.name.clone(),
                })
                .collect(),
            generation: runtime.session.stop_generation(),
        })
    }

    /// `GET /v1/dap/sessions/{id}/stack`.
    pub async fn stack(
        &self,
        id: &DapSessionId,
        query: &DapStackQuery,
    ) -> Result<DapStackResponse, DapServiceError> {
        let runtime = self.runtime(id)?;
        let response = runtime
            .session
            .stack_trace(
                query.thread,
                query.start.unwrap_or(0),
                query.levels.unwrap_or(20),
            )
            .await?;
        Ok(DapStackResponse {
            frames: response
                .stack_frames
                .iter()
                .map(|frame| frame_view(&runtime.root, frame))
                .collect(),
            total_frames: response.total_frames,
            generation: runtime.session.stop_generation(),
        })
    }

    /// `GET /v1/dap/sessions/{id}/scopes`.
    pub async fn scopes(
        &self,
        id: &DapSessionId,
        query: &DapScopesQuery,
    ) -> Result<DapScopesResponse, DapServiceError> {
        let runtime = self.runtime(id)?;
        let response = runtime.session.scopes(query.frame).await?;
        Ok(DapScopesResponse {
            frame: query.frame,
            scopes: response
                .scopes
                .iter()
                .map(|scope| DapScopeView {
                    name: scope.name.clone(),
                    variables_reference: scope.variables_reference,
                    named_variables: scope.named_variables,
                    indexed_variables: scope.indexed_variables,
                    expensive: scope.expensive.unwrap_or(false),
                })
                .collect(),
            generation: runtime.session.stop_generation(),
        })
    }

    /// `GET /v1/dap/sessions/{id}/variables`: paged, generation-fenced, value-capped.
    pub async fn variables(
        &self,
        id: &DapSessionId,
        query: &DapVariablesQuery,
    ) -> Result<DapVariablesResponse, DapServiceError> {
        let runtime = self.runtime(id)?;
        let start = query.start.unwrap_or(0).max(0);
        let count = query.count.unwrap_or(codedon_dap::session::VARIABLES_PAGE);
        let response = runtime
            .session
            .variables(
                query.reference,
                query.filter.clone(),
                start,
                count,
                query.generation,
            )
            .await?;
        let variables: Vec<DapVariableView> = response
            .variables
            .iter()
            .map(|variable| {
                let (value, truncated) = truncate_value(&variable.value, VARIABLE_VALUE_BYTES);
                DapVariableView {
                    name: variable.name.clone(),
                    value,
                    r#type: variable.r#type.clone(),
                    variables_reference: variable.variables_reference,
                    named_variables: variable.named_variables,
                    indexed_variables: variable.indexed_variables,
                    evaluate_name: variable.evaluate_name.clone(),
                    truncated,
                }
            })
            .collect();
        let more =
            variables.len() as i64 >= count.clamp(1, codedon_dap::session::VARIABLES_PAGE_MAX);
        Ok(DapVariablesResponse {
            reference: query.reference,
            start,
            variables,
            more,
            generation: runtime.session.stop_generation(),
        })
    }

    // ── evaluate / step / restart / source ───────────────────────────────────────────

    // ── B4b: variable writes, exception filters and function breakpoints ──────────────────

    /// `POST /v1/dap/sessions/{id}/variables`: the DAP `setVariable` write.
    ///
    /// The value is an **expression the adapter evaluates**; the engine relays it and never evals
    /// anything itself. An adapter that did not advertise `supportsSetVariable` is a typed refusal
    /// (the UI gates the edit on the same capability, so this is the defense in depth).
    pub async fn set_variable(
        &self,
        id: &DapSessionId,
        request: &DapSetVariableRequest,
    ) -> Result<DapSetVariableResponse, DapServiceError> {
        let runtime = self.runtime(id)?;
        if !runtime.session.capabilities().supports_set_variable {
            return Err(DapServiceError::RequestFailed(
                "the adapter does not advertise setVariable; the variable view is read-only"
                    .to_string(),
            ));
        }
        if request.reference <= 0 {
            return Err(DapServiceError::ConfigInvalid(
                "setVariable needs a container reference greater than 0".to_string(),
            ));
        }
        validate_variable_name(&request.name)?;
        if request.value.is_empty() {
            return Err(DapServiceError::ConfigInvalid(
                "setVariable needs a non-empty value expression".to_string(),
            ));
        }
        if request.value.len() > VARIABLE_VALUE_BYTES {
            return Err(DapServiceError::ConfigInvalid(format!(
                "the value expression is {} bytes; the cap is {VARIABLE_VALUE_BYTES}",
                request.value.len()
            )));
        }
        let response = runtime
            .session
            .set_variable(
                request.reference,
                &request.name,
                &request.value,
                request.generation,
            )
            .await?;
        runtime.meta().updated_at = crate::b3::now();
        let (value, _truncated) = truncate_value(&response.value, VARIABLE_VALUE_BYTES);
        Ok(DapSetVariableResponse {
            reference: request.reference,
            name: request.name.clone(),
            value,
            r#type: response.r#type,
            variables_reference: response.variables_reference,
            generation: runtime.session.stop_generation(),
        })
    }

    /// `POST /v1/dap/sessions/{id}/exception_breakpoints`: enable adapter-advertised filters.
    pub async fn set_exception_breakpoints(
        &self,
        id: &DapSessionId,
        request: &DapExceptionBreakpointsRequest,
    ) -> Result<DapExceptionBreakpointsResponse, DapServiceError> {
        let runtime = self.runtime(id)?;
        let capabilities = runtime.session.capabilities();
        let advertised: Vec<String> = capabilities
            .exception_breakpoint_filters
            .iter()
            .map(|filter| filter.filter.clone())
            .collect();
        if advertised.is_empty() {
            return Err(DapServiceError::RequestFailed(
                "the adapter advertises no exception breakpoint filters".to_string(),
            ));
        }
        let filters = validate_exception_filters(&request.filters, Some(&advertised))?;
        let normalized_options = validate_exception_filter_options(
            &request.filter_options,
            &filters,
            Some(&advertised),
            Some(&capabilities),
        )?;
        let mut options = Vec::new();
        for option in &normalized_options {
            options.push(ExceptionFilterOptions {
                filter_id: option.filter.clone(),
                condition: option.condition.clone(),
            });
        }
        runtime
            .session
            .set_exception_breakpoints(filters.clone(), options.clone())
            .await?;
        runtime.meta().updated_at = crate::b3::now();
        // Remember the enabled ids and their conditions for the next session in this workspace.
        {
            let workspace = runtime.meta().workspace.clone();
            let mut file = self.read_file(&workspace);
            file.exception_filters = filters.clone();
            file.exception_filter_options = normalized_options.clone();
            if let Err(error) = self.write_file(&workspace, &file) {
                tracing::warn!(error = %error, "dap.config_write_failed");
            }
        }
        Ok(DapExceptionBreakpointsResponse {
            filters,
            filter_options: normalized_options,
            generation: runtime.session.stop_generation(),
        })
    }

    /// `POST /v1/dap/sessions/{id}/function_breakpoints`: replace the whole function breakpoint set.
    pub async fn set_function_breakpoints(
        &self,
        id: &DapSessionId,
        request: &DapFunctionBreakpointsRequest,
    ) -> Result<DapFunctionBreakpointsResponse, DapServiceError> {
        let runtime = self.runtime(id)?;
        if !runtime.session.capabilities().supports_function_breakpoints {
            return Err(DapServiceError::RequestFailed(
                "the adapter does not advertise function breakpoints".to_string(),
            ));
        }
        validate_function_breakpoints(&request.breakpoints)?;
        let requested: Vec<FunctionBreakpoint> = request
            .breakpoints
            .iter()
            .map(|input| FunctionBreakpoint {
                name: input.name.clone(),
                condition: input.condition.clone(),
                hit_condition: input.hit_condition.clone(),
            })
            .collect();
        let response = runtime.session.set_function_breakpoints(requested).await?;
        runtime.meta().updated_at = crate::b3::now();
        let views = function_breakpoint_views(&request.breakpoints, &response.breakpoints);
        {
            let workspace = runtime.meta().workspace.clone();
            let mut file = self.read_file(&workspace);
            file.function_breakpoints = request
                .breakpoints
                .iter()
                .map(StoredFunctionBreakpoint::from)
                .collect();
            if let Err(error) = self.write_file(&workspace, &file) {
                tracing::warn!(error = %error, "dap.config_write_failed");
            }
        }
        Ok(DapFunctionBreakpointsResponse {
            breakpoints: views,
            generation: runtime.session.stop_generation(),
        })
    }

    /// `POST /v1/dap/sessions/{id}/evaluate`.
    pub async fn evaluate(
        &self,
        id: &DapSessionId,
        request: &DapEvaluateRequest,
    ) -> Result<DapEvaluateResponse, DapServiceError> {
        let runtime = self.runtime(id)?;
        let context = match request.context.as_str() {
            "watch" | "repl" | "hover" | "variables" | "clipboard" => request.context.clone(),
            other => {
                return Err(DapServiceError::ConfigInvalid(format!(
                    "evaluate context {other:?} is not watch/repl/hover/variables/clipboard"
                )));
            }
        };
        let result = runtime
            .session
            .evaluate(&request.expression, request.frame, &context)
            .await?;
        Ok(DapEvaluateResponse {
            expression: result.expression,
            success: result.success,
            result: result.text,
            r#type: result.r#type,
            variables_reference: result.variables_reference,
        })
    }

    /// `POST /v1/dap/sessions/{id}/step`.
    pub async fn step(
        &self,
        id: &DapSessionId,
        request: &DapStepRequest,
    ) -> Result<DapStepResponse, DapServiceError> {
        let runtime = self.runtime(id)?;
        let thread = request
            .thread
            .or_else(|| runtime.session.last_stop().and_then(|stop| stop.thread_id))
            .ok_or_else(|| {
                DapServiceError::InvalidState(
                    "the session has no stopped thread; pass `thread`".to_string(),
                )
            })?;
        match request.kind.as_str() {
            "continue" => {
                runtime.session.continue_(thread).await?;
            }
            "next" => runtime.session.next(thread).await?,
            "step_in" => runtime.session.step_in(thread).await?,
            "step_out" => runtime.session.step_out(thread).await?,
            "pause" => runtime.session.pause(thread).await?,
            other => {
                return Err(DapServiceError::ConfigInvalid(format!(
                    "step kind {other:?} is not continue/next/step_in/step_out/pause"
                )));
            }
        }
        Ok(DapStepResponse {
            session: id.clone(),
            state: runtime.session.state().as_str().to_string(),
            generation: runtime.session.stop_generation(),
        })
    }

    /// `POST /v1/dap/sessions/{id}/restart`.
    pub async fn restart(&self, id: &DapSessionId) -> Result<DapRestartResponse, DapServiceError> {
        let runtime = self.runtime(id)?;
        // DAP's RestartArguments carries the launch/attach configuration the session was created
        // with; CodeLLDB requires it (its restart handler deserializes `arguments` as the launch
        // config and a missing key is a hard adapter failure on the real binary).
        runtime
            .session
            .restart(Some(runtime.launch_arguments.clone()))
            .await?;
        Ok(DapRestartResponse {
            session: self.view_from(id, &runtime),
        })
    }

    /// `POST /v1/dap/sessions/{id}/source`: a bounded read-only fetch.
    pub async fn source(
        &self,
        id: &DapSessionId,
        request: &DapSourceRequest,
    ) -> Result<DapSourceResponse, DapServiceError> {
        let runtime = self.runtime(id)?;
        let response = runtime.session.source(request.source_reference).await?;
        let (content, truncated) = truncate_value(&response.content, SOURCE_CONTENT_BYTES);
        Ok(DapSourceResponse {
            source_reference: request.source_reference,
            content,
            mime_type: response.mime_type,
            truncated,
        })
    }

    /// `POST /v1/dap/sessions/{id}/inline_values`: the adapter's `inlineValues` at a stop.
    ///
    /// An `InlineValueText` is already rendered by the adapter; a lookup/evaluatable form is an
    /// **expression** the engine resolves through the adapter's `evaluate` (the adapter evaluates,
    /// the engine relays) — never a value the engine invents. The stop generation is a fence, and an
    /// adapter that did not advertise `supportsInlineValues` is a typed refusal.
    pub async fn inline_values(
        &self,
        id: &DapSessionId,
        request: &DapInlineValuesRequest,
    ) -> Result<DapInlineValuesResponse, DapServiceError> {
        let runtime = self.runtime(id)?;
        if request.frame <= 0 {
            return Err(DapServiceError::ConfigInvalid(
                "inline values need a positive frame id".to_string(),
            ));
        }
        if request.line <= 0 {
            return Err(DapServiceError::ConfigInvalid(
                "inline values need a positive stopped line".to_string(),
            ));
        }
        let current_generation = runtime.session.stop_generation();
        if let Some(requested) = request.generation
            && requested != current_generation
        {
            return Err(DapServiceError::StaleReference);
        }
        let capabilities = runtime.session.capabilities();
        if !capabilities.supports_inline_values {
            return Err(DapServiceError::RequestFailed(
                "the adapter does not support inline values (supportsInlineValues is not advertised)"
                    .to_string(),
            ));
        }
        let response = runtime.session.inline_values(request.frame).await?;
        let mut values = Vec::new();
        for value in response.inline_values.into_iter().take(INLINE_VALUES_MAX) {
            match value {
                InlineValue::Text { text, range } => {
                    let (text, truncated) = truncate_value(&text, INLINE_VALUE_BYTES);
                    if truncated {
                        tracing::debug!(session = id.as_str(), "dap.inline_value_truncated");
                    }
                    values.push(DapInlineValueView {
                        line: range.start.line.max(0) + 1,
                        end_line: Some(range.end.line.max(0) + 1),
                        text,
                        name: None,
                        evaluated: false,
                    });
                }
                InlineValue::VariableLookup {
                    variable_name,
                    frame_id,
                    ..
                } => {
                    let frame = frame_id.unwrap_or(request.frame);
                    let row =
                        resolve_inline_expression(&runtime, &variable_name, frame, request.line)
                            .await?;
                    values.push(row);
                }
                InlineValue::EvaluatableExpression { expression, range } => {
                    let line = range
                        .map(|range| range.start.line.max(0) + 1)
                        .unwrap_or(request.line);
                    let row = resolve_inline_expression(&runtime, &expression, request.frame, line)
                        .await?;
                    values.push(row);
                }
            }
        }
        Ok(DapInlineValuesResponse {
            frame: request.frame,
            values,
            generation: current_generation,
        })
    }

    /// `POST /v1/dap/sessions/{id}/run_to_cursor`: a temporary source breakpoint + continue.
    ///
    /// The point is verified by the adapter **before** the continue: an unverified temporary point
    /// is a typed refusal and the previous set is restored, so the engine never starts a run it
    /// cannot honour. The point is removed at the next stop and its outcome is published as a
    /// console line (the real stop, or the first stop that happened instead).
    pub async fn run_to_cursor(
        &self,
        id: &DapSessionId,
        request: &DapRunToCursorRequest,
    ) -> Result<DapRunToCursorResponse, DapServiceError> {
        let runtime = self.runtime(id)?;
        if request.line <= 0 {
            return Err(DapServiceError::ConfigInvalid(
                "run to cursor needs a positive target line".to_string(),
            ));
        }
        if runtime.session.state() != DapState::Stopped {
            return Err(DapServiceError::InvalidState(
                "run to cursor needs a paused session".to_string(),
            ));
        }
        if runtime
            .run_to_cursor
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
        {
            return Err(DapServiceError::InvalidState(
                "a run-to-cursor is already pending for this session".to_string(),
            ));
        }
        let generation = runtime.session.stop_generation();
        if let Some(requested) = request.generation
            && requested != generation
        {
            return Err(DapServiceError::StaleReference);
        }
        let absolute = runtime.root.join(request.path.as_str());
        if let Some(expected) = request.source_sha256.as_deref() {
            match self.digest_of(&absolute) {
                Some(current) if current != expected => {
                    return Err(DapServiceError::ConfigInvalid(
                        "the source changed since the target line was read; refresh the source pane"
                            .to_string(),
                    ));
                }
                Some(_) => {}
                None => {
                    return Err(DapServiceError::ConfigInvalid(format!(
                        "cannot read {} to verify the run-to-cursor target",
                        request.path.as_str()
                    )));
                }
            }
        }
        let thread = request
            .thread
            .or_else(|| runtime.session.last_stop().and_then(|stop| stop.thread_id))
            .ok_or_else(|| {
                DapServiceError::InvalidState(
                    "the session has no stopped thread; pass `thread`".to_string(),
                )
            })?;
        let existing = runtime
            .meta()
            .breakpoints
            .get(request.path.as_str())
            .cloned()
            .unwrap_or_default();
        let already = existing
            .iter()
            .any(|point| point.line == request.line && point.enabled);
        let digest = self.digest_of(&absolute);
        let (previous, verified_line) = if already {
            // A user breakpoint already sits on the target line: no temporary point is needed, and
            // the set must not be touched when the stop arrives.
            (None, None)
        } else {
            let mut with_temporary = existing.clone();
            with_temporary.push(DapBreakpointInput {
                line: request.line,
                column: None,
                condition: None,
                hit_condition: None,
                log_message: None,
                enabled: true,
            });
            let response = runtime
                .session
                .set_breakpoints(
                    &request.path,
                    &absolute,
                    breakpoint_entries(&with_temporary),
                    digest.clone(),
                )
                .await?;
            match response.breakpoints.last() {
                Some(point) if point.verified => (Some(existing), point.line),
                Some(point) => {
                    let reason = point
                        .message
                        .clone()
                        .unwrap_or_else(|| "the adapter gave no reason".to_string());
                    self.restore_breakpoints(&runtime, &request.path, &absolute, &existing, digest)
                        .await;
                    return Err(DapServiceError::RequestFailed(format!(
                        "the adapter did not verify a temporary breakpoint at line {}: {reason}",
                        request.line
                    )));
                }
                None => {
                    self.restore_breakpoints(&runtime, &request.path, &absolute, &existing, digest)
                        .await;
                    return Err(DapServiceError::RequestFailed(format!(
                        "the adapter returned no breakpoint row for the temporary point at line {}",
                        request.line
                    )));
                }
            }
        };
        *runtime
            .run_to_cursor
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(PendingRunToCursor {
            path: request.path.clone(),
            line: request.line,
            previous,
            verified_line,
            source_sha256: request.source_sha256.clone(),
        });
        if let Err(error) = runtime.session.continue_(thread).await {
            // The continue never reached the adapter (or it refused): drop the pending run and put
            // the user's set back, so the table/gutter do not show a point nobody will hit.
            let pending = runtime
                .run_to_cursor
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            if let Some(pending) = pending
                && let Some(previous) = pending.previous
            {
                self.restore_breakpoints(
                    &runtime,
                    &pending.path,
                    &absolute,
                    &previous,
                    pending.source_sha256,
                )
                .await;
            }
            return Err(error.into());
        }
        self.publish_important(
            &runtime,
            id,
            &format!(
                "Run to cursor: continuing to {}:{} (a temporary breakpoint is removed at the next stop).",
                request.path.as_str(),
                request.line
            ),
        );
        Ok(DapRunToCursorResponse {
            session: id.clone(),
            state: runtime.session.state().as_str().to_string(),
            path: request.path.clone(),
            line: request.line,
            verified_line,
            generation: runtime.session.stop_generation(),
        })
    }

    /// End every session on engine shutdown: a debuggee must not outlive the engine.
    pub async fn shutdown(&self) {
        let runtimes: Vec<Arc<DapRuntime>> = self
            .sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .cloned()
            .collect();
        for runtime in runtimes {
            runtime.session.close(true).await;
        }
        self.sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    // ── internals ─────────────────────────────────────────────────────────────────────

    fn digest_of(&self, path: &Path) -> Option<String> {
        codedon_core::digest::digest_file(path)
            .ok()
            .map(|(digest, _)| digest.as_str().to_string())
    }

    fn source_changed(&self, root: &Path, path: &RootRelativePath, digest: Option<&str>) -> bool {
        match digest {
            Some(recorded) => self
                .digest_of(&root.join(path.as_str()))
                .is_some_and(|current| current != recorded),
            None => false,
        }
    }

    /// Re-send a breakpoint set without leaving a trace in the persisted configuration (the
    /// run-to-cursor temporary point is restored through this path).
    async fn restore_breakpoints(
        &self,
        runtime: &Arc<DapRuntime>,
        path: &RootRelativePath,
        absolute: &Path,
        previous: &[DapBreakpointInput],
        digest: Option<String>,
    ) {
        if let Err(error) = runtime
            .session
            .set_breakpoints(path, absolute, breakpoint_entries(previous), digest)
            .await
        {
            tracing::warn!(
                session = runtime.id.as_str(),
                path = path.as_str(),
                error = %error,
                "dap.breakpoints_restore_failed"
            );
        }
    }

    /// The next real stop (or the end of the program) for a pending run-to-cursor: remove the
    /// temporary point and state the actual outcome. A request that never reaches a stop is never
    /// reported as one.
    async fn finish_run_to_cursor(&self, runtime: &Arc<DapRuntime>, stopped: bool) {
        let pending = runtime
            .run_to_cursor
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let Some(pending) = pending else {
            return;
        };
        let id = runtime.id.clone();
        if !stopped {
            self.publish_important(
                runtime,
                &id,
                &format!(
                    "Run to cursor: the program ended before reaching {}:{}.",
                    pending.path.as_str(),
                    pending.line
                ),
            );
            return;
        }
        // Describe the real stop before restoring the user's set: an adapter may re-derive stack
        // metadata from the current breakpoint set when it answers `stackTrace`.
        let thread = runtime.session.last_stop().and_then(|stop| stop.thread_id);
        let frame = match thread {
            Some(thread) => runtime
                .session
                .stack_trace(thread, 0, 1)
                .await
                .ok()
                .and_then(|response| {
                    response
                        .stack_frames
                        .into_iter()
                        .next()
                        .map(|frame| frame_view(&runtime.root, &frame))
                }),
            None => None,
        };
        let target = pending.verified_line.unwrap_or(pending.line);
        let message = match frame {
            Some(frame) => {
                let path = frame
                    .path
                    .as_ref()
                    .map(|path| path.as_str().to_string())
                    .or_else(|| frame.absolute_path.clone())
                    .unwrap_or_else(|| "(unknown source)".to_string());
                let hit = frame
                    .path
                    .as_ref()
                    .is_some_and(|path| path.as_str() == pending.path.as_str())
                    && frame.line == target;
                if hit {
                    format!("Run to cursor: stopped at {path}:{}.", frame.line)
                } else {
                    format!(
                        "Run to cursor: stopped at {path}:{} instead of the requested {}:{} (another breakpoint or step was hit first).",
                        frame.line,
                        pending.path.as_str(),
                        pending.line
                    )
                }
            }
            None => format!(
                "Run to cursor: the session stopped, but the engine could not read the stack to confirm line {}.",
                pending.line
            ),
        };
        if let Some(previous) = pending.previous.clone() {
            let absolute = runtime.root.join(pending.path.as_str());
            self.restore_breakpoints(
                runtime,
                &pending.path,
                &absolute,
                &previous,
                pending.source_sha256.clone(),
            )
            .await;
        }
        self.publish_important(runtime, &id, &message);
    }

    fn persist_breakpoints(
        &self,
        runtime: &DapRuntime,
        path: &RootRelativePath,
        breakpoints: &[DapBreakpointInput],
    ) {
        let workspace = runtime.meta().workspace.clone();
        let mut file = self.read_file(&workspace);
        file.breakpoints
            .retain(|stored| stored.path != path.as_str());
        for input in breakpoints {
            file.breakpoints.push(StoredBreakpoint {
                path: path.as_str().to_string(),
                line: input.line,
                column: input.column,
                condition: input.condition.clone(),
                hit_condition: input.hit_condition.clone(),
                log_message: input.log_message.clone(),
                enabled: input.enabled,
            });
        }
        if let Err(error) = self.write_file(&workspace, &file) {
            tracing::warn!(error = %error, "dap.config_write_failed");
        }
    }

    fn spawn_handshake(self: &Arc<Self>, runtime: Arc<DapRuntime>) {
        // Only `initialize` here: the configuration phase is opened by the adapter's `initialized`
        // event (debugpy answers `launch` only after `configurationDone`), and the event loop calls
        // `configure` when it arrives. The launch command and arguments live on the runtime.
        // Only `initialize` opens the exchange; the launch request is sent as soon as it answers.
        let adapter = runtime.meta().adapter.clone();
        let id = runtime.id.clone();
        tokio::spawn(async move {
            let initialize = InitializeRequestArguments::codedon().with_adapter(adapter);
            if let Err(error) = runtime.session.initialize(initialize).await {
                tracing::warn!(session = id.as_str(), error = %error, "dap.initialize_failed");
                return;
            }
            // debugpy sends `initialized` only after it has seen launch/attach; lldb-dap sends it
            // immediately. Sending the launch request here satisfies both (the configuration phase
            // still opens on the `initialized` event). The `swap` guarantees exactly one send even
            // if `configure` races with this task.
            if !runtime
                .launch_sent
                .swap(true, std::sync::atomic::Ordering::SeqCst)
            {
                let command = runtime.launch_command.clone();
                let arguments = runtime.launch_arguments.clone();
                if let Err(error) = runtime.session.send_launch(&command, arguments) {
                    tracing::warn!(session = id.as_str(), error = %error, "dap.launch_send_failed");
                }
            }
        });
    }

    fn spawn_event_loop(
        self: &Arc<Self>,
        runtime: Arc<DapRuntime>,
        events: tokio::sync::mpsc::UnboundedReceiver<DapEvent>,
    ) {
        let service = Arc::clone(self);
        tokio::spawn(async move {
            service.run_event_loop(runtime, events).await;
        });
    }

    async fn run_event_loop(
        self: &Arc<Self>,
        runtime: Arc<DapRuntime>,
        mut events: tokio::sync::mpsc::UnboundedReceiver<DapEvent>,
    ) {
        let id = runtime.id.clone();
        while let Some(event) = events.recv().await {
            self.handle_event(&runtime, event).await;
        }
        tracing::info!(session = id.as_str(), "dap.event_stream_ended");
    }

    async fn handle_event(self: &Arc<Self>, runtime: &Arc<DapRuntime>, event: DapEvent) {
        let id = runtime.id.clone();
        match event {
            DapEvent::Initialized => {
                // The configuration phase is spawned, not awaited inline: a real adapter may send
                // a reverse request (`runInTerminal`/`startDebugging`) while the configuration
                // requests are in flight, and the event loop must stay free to answer it or the
                // two sides deadlock (the fake's `--mode=run-in-terminal*` proves this path).
                let service = Arc::clone(self);
                let runtime = Arc::clone(runtime);
                tokio::spawn(async move {
                    service.configure(&runtime).await;
                });
            }
            DapEvent::Stopped(stop) => {
                // Settle a pending run-to-cursor first (remove the temporary point and read the real
                // stop), so the state the UI observes on `dap.stopped` is already the settled set.
                self.finish_run_to_cursor(runtime, true).await;
                let generation = runtime.session.stop_generation();
                self.publish(
                    runtime,
                    codedon_model::EventType::DapStopped,
                    codedon_model::DapStoppedEventPayload {
                        session: id.clone(),
                        reason: stop.reason.clone(),
                        description: stop.description.clone(),
                        thread: stop.thread_id,
                        all_threads_stopped: stop.all_threads_stopped.unwrap_or(false),
                        generation,
                    },
                );
                self.publish_threads(runtime).await;
            }
            DapEvent::Continued(continued) => {
                self.publish(
                    runtime,
                    codedon_model::EventType::DapContinued,
                    codedon_model::DapContinuedEventPayload {
                        session: id.clone(),
                        thread: continued.thread_id,
                        all_threads_continued: continued.all_threads_continued.unwrap_or(true),
                        generation: runtime.session.stop_generation(),
                    },
                );
            }
            DapEvent::Output(output) => {
                let category = OutputCategory::parse(output.category.as_deref());
                if !category.is_user_visible() {
                    tracing::debug!(
                        session = id.as_str(),
                        text = %output.output,
                        "dap.telemetry"
                    );
                    return;
                }
                for line in runtime.session.push_output(&output) {
                    let (text, _truncated) = truncate_value(&line.text, OUTPUT_LINE_BYTES);
                    self.publish(
                        runtime,
                        codedon_model::EventType::DapOutput,
                        codedon_model::DapOutputEventPayload {
                            session: id.clone(),
                            category: line.category.as_str().to_string(),
                            text,
                            line: line.line,
                            column: line.column,
                        },
                    );
                }
            }
            DapEvent::Breakpoint(event) => {
                let path = self.path_for_adapter_source(runtime, &event);
                if let Some(path) = path {
                    let views = self.breakpoint_views(runtime, &path);
                    self.publish_breakpoints(runtime, &path, &views);
                }
            }
            DapEvent::Thread(_) => {
                self.publish_threads(runtime).await;
            }
            DapEvent::Process(_) | DapEvent::Module(_) | DapEvent::Invalidated(_) => {}
            DapEvent::Capabilities(_) => {}
            DapEvent::Exited(exited) => {
                self.publish(
                    runtime,
                    codedon_model::EventType::DapExited,
                    codedon_model::DapExitedEventPayload {
                        session: id.clone(),
                        exit_code: Some(exited.exit_code),
                    },
                );
            }
            DapEvent::Terminated { forced } => {
                self.publish(
                    runtime,
                    codedon_model::EventType::DapTerminated,
                    codedon_model::DapTerminatedEventPayload {
                        session: id.clone(),
                        forced,
                        reason: None,
                    },
                );
                self.finish_run_to_cursor(runtime, false).await;
            }
            DapEvent::AdapterExited { code, stderr_tail } => {
                {
                    let mut meta = runtime.meta();
                    meta.failure = Some(match &stderr_tail {
                        tail if tail.is_empty() => {
                            format!("the debug adapter exited unexpectedly (code {code:?})")
                        }
                        tail => format!("the debug adapter exited unexpectedly: {tail}"),
                    });
                    meta.updated_at = crate::b3::now();
                }
                // A failed attach is a policy answer, not a crash: the adapter's exit is the only
                // signal the engine gets, and the message names the platform requirement.
                let failure = runtime.meta().failure.clone().unwrap_or_default();
                self.publish(
                    runtime,
                    codedon_model::EventType::DapTerminated,
                    codedon_model::DapTerminatedEventPayload {
                        session: id.clone(),
                        forced: false,
                        reason: Some(failure),
                    },
                );
                self.finish_run_to_cursor(runtime, false).await;
            }
            DapEvent::ReverseRequest {
                request_seq,
                command,
                arguments,
            } => {
                self.handle_reverse(runtime, &id, request_seq, &command, arguments)
                    .await;
            }
            DapEvent::LaunchResolved {
                command,
                success,
                message,
            } => {
                if success {
                    tracing::debug!(
                        session = id.as_str(),
                        command = command.as_str(),
                        "dap.launch_accepted"
                    );
                } else {
                    let message =
                        message.unwrap_or_else(|| "the adapter refused the launch".into());
                    tracing::warn!(
                        session = id.as_str(),
                        command = command.as_str(),
                        message = message.as_str(),
                        "dap.launch_refused"
                    );
                    // Keep the adapter's reason in the session view and in the console, so a launch
                    // refusal is a visible inline error rather than a silent no-op.
                    {
                        let mut meta = runtime.meta();
                        if meta.failure.is_none() {
                            meta.failure = Some(message.clone());
                            meta.updated_at = crate::b3::now();
                        }
                    }
                    self.publish_important(runtime, &id, &message);
                }
            }
            DapEvent::StateChanged(state) => {
                tracing::debug!(session = id.as_str(), state = state.as_str(), "dap.state");
            }
            DapEvent::UnknownEvent { event, .. } => {
                // An unmodelled event is kept inspectable in the protocol trace, never actioned.
                tracing::debug!(
                    session = id.as_str(),
                    event = event.as_str(),
                    "dap.unknown_event"
                );
            }
        }
    }

    /// The configuration phase, opened by the adapter's `initialized` event (not by the launch
    /// response: debugpy answers `launch` only after `configurationDone`).
    async fn configure(self: &Arc<Self>, runtime: &Arc<DapRuntime>) {
        let id = runtime.id.clone();
        let command = runtime.launch_command.clone();
        let breakpoints = runtime.meta().breakpoints.clone();
        let launch_arguments = runtime.launch_arguments.clone();
        // The launch request is normally already in flight (the handshake sends it right after the
        // initialize response, which debugpy requires). Only send it here for an adapter that never
        // got it, and never twice.
        if !runtime
            .launch_sent
            .swap(true, std::sync::atomic::Ordering::SeqCst)
            && let Err(error) = runtime.session.send_launch(&command, launch_arguments)
        {
            tracing::warn!(session = id.as_str(), error = %error, "dap.launch_send_failed");
            return;
        }
        // Send the current breakpoint set for every file with points (DAP replaces a source's set).
        // The adapter's capabilities are known by now (the `initialized` event opened this phase): a
        // log point on an adapter that does not advertise log points is sent as an ordinary
        // breakpoint with a log line rather than silently misrepresented.
        let capabilities = runtime.session.capabilities();
        let mut dropped_log_points = 0usize;
        for (path, inputs) in &breakpoints {
            let Ok(relative) = RootRelativePath::parse(path) else {
                continue;
            };
            let absolute = runtime.root.join(relative.as_str());
            let mut entries: Vec<BreakpointEntry> = breakpoint_entries(inputs);
            for entry in &mut entries {
                if entry.log_message.is_some() && !capabilities.supports_log_points {
                    entry.log_message = None;
                    dropped_log_points += 1;
                }
            }
            let digest = self.digest_of(&absolute);
            if let Err(error) = runtime
                .session
                .set_breakpoints(&relative, &absolute, entries, digest)
                .await
            {
                tracing::warn!(session = id.as_str(), path = path.as_str(), error = %error, "dap.breakpoints_failed");
            }
        }
        if dropped_log_points > 0 {
            tracing::warn!(
                session = id.as_str(),
                dropped = dropped_log_points,
                "dap.log_points_not_advertised"
            );
            self.publish_important(
                runtime,
                &id,
                "Log points: the adapter does not advertise log points; the points at those lines are ordinary breakpoints.",
            );
        }
        // Exception filters: the session's remembered set, filtered to the ids the adapter
        // advertises; an empty remembered set falls back to the adapter's own defaults. A stored
        // filter the adapter no longer advertises is dropped with a log line, never sent blindly.
        let remembered = runtime.meta().exception_filters.clone();
        let advertised: Vec<String> = capabilities
            .exception_breakpoint_filters
            .iter()
            .map(|filter| filter.filter.clone())
            .collect();
        if !caps_advertises_filters(&capabilities) {
            tracing::debug!(session = id.as_str(), "dap.no_exception_filters");
        } else {
            let filters: Vec<String> = if remembered.is_empty() {
                capabilities
                    .exception_breakpoint_filters
                    .iter()
                    .filter(|filter| filter.default)
                    .map(|filter| filter.filter.clone())
                    .collect()
            } else {
                remembered
                    .iter()
                    .filter(|filter| advertised.contains(filter))
                    .cloned()
                    .collect()
            };
            let dropped = remembered
                .iter()
                .filter(|filter| !advertised.contains(filter))
                .count();
            if dropped > 0 {
                tracing::warn!(
                    session = id.as_str(),
                    dropped,
                    "dap.exception_filters_not_advertised"
                );
            }
            // Conditions are a DAP 1.60+ refinement: send only the remembered ones whose filter is
            // both enabled and still advertised, and only when the adapter advertises the feature.
            let remembered_options = runtime.meta().exception_filter_options.clone();
            let options: Vec<codedon_dap::types::ExceptionFilterOptions> =
                if capabilities.supports_exception_filter_options {
                    remembered_options
                        .iter()
                        .filter(|option| {
                            filters.contains(&option.filter) && advertised.contains(&option.filter)
                        })
                        .map(|option| codedon_dap::types::ExceptionFilterOptions {
                            filter_id: option.filter.clone(),
                            condition: option.condition.clone(),
                        })
                        .collect()
                } else if !remembered_options.is_empty() {
                    tracing::warn!(
                        session = id.as_str(),
                        "dap.exception_filter_options_not_advertised"
                    );
                    Vec::new()
                } else {
                    Vec::new()
                };
            if let Err(error) = runtime
                .session
                .set_exception_breakpoints(filters, options)
                .await
            {
                tracing::warn!(session = id.as_str(), error = %error, "dap.exception_breakpoints_failed");
            }
        }
        // Function breakpoints: only when the adapter advertises them (a typed request on the route
        // refuses otherwise, so a stored set is never sent blindly either).
        let function_inputs = runtime.meta().function_breakpoints.clone();
        if !function_inputs.is_empty() {
            if capabilities.supports_function_breakpoints {
                let requested: Vec<FunctionBreakpoint> = function_inputs
                    .iter()
                    .map(|input| FunctionBreakpoint {
                        name: input.name.clone(),
                        condition: input.condition.clone(),
                        hit_condition: input.hit_condition.clone(),
                    })
                    .collect();
                if let Err(error) = runtime.session.set_function_breakpoints(requested).await {
                    tracing::warn!(session = id.as_str(), error = %error, "dap.function_breakpoints_failed");
                }
            } else {
                tracing::warn!(
                    session = id.as_str(),
                    "dap.function_breakpoints_not_supported"
                );
            }
        }
        if let Err(error) = runtime.session.configuration_done().await {
            tracing::warn!(session = id.as_str(), error = %error, "dap.configuration_done_failed");
        }
    }

    async fn publish_threads(&self, runtime: &Arc<DapRuntime>) {
        let id = runtime.id.clone();
        let Ok(response) = runtime.session.threads().await else {
            return;
        };
        let threads: Vec<codedon_model::DapThreadSummary> = response
            .threads
            .iter()
            .map(|thread| codedon_model::DapThreadSummary {
                id: thread.id,
                name: thread.name.clone(),
            })
            .collect();
        self.publish(
            runtime,
            codedon_model::EventType::DapThreadsChanged,
            codedon_model::DapThreadsChangedEventPayload {
                session: id,
                threads,
            },
        );
    }

    fn path_for_adapter_source(
        &self,
        runtime: &DapRuntime,
        event: &codedon_dap::types::BreakpointEvent,
    ) -> Option<RootRelativePath> {
        let source = event.breakpoint.source.as_ref()?.path.as_ref()?;
        let source_path = PathBuf::from(source);
        let meta = runtime.meta();
        for path in meta.breakpoints.keys() {
            if runtime.root.join(path) == source_path {
                return RootRelativePath::parse(path).ok();
            }
        }
        source_path
            .strip_prefix(&runtime.root)
            .ok()
            .and_then(|relative| {
                let text = relative
                    .components()
                    .map(|component| component.as_os_str().to_string_lossy().to_string())
                    .collect::<Vec<_>>()
                    .join("/");
                RootRelativePath::parse(&text).ok()
            })
    }

    fn breakpoint_views(
        &self,
        runtime: &DapRuntime,
        path: &RootRelativePath,
    ) -> Vec<DapBreakpointView> {
        let meta = runtime.meta();
        let inputs = meta
            .breakpoints
            .get(path.as_str())
            .cloned()
            .unwrap_or_default();
        let store = runtime.session.breakpoints();
        let entries = store.get(path.as_str()).cloned().unwrap_or_default();
        let mut views = Vec::new();
        for (index, input) in inputs.iter().enumerate() {
            match entries.get(index) {
                Some(entry) => views.push(breakpoint_view(path, input, entry, false)),
                None => views.push(breakpoint_view(
                    path,
                    input,
                    &BreakpointEntry {
                        line: input.line,
                        column: input.column,
                        condition: input.condition.clone(),
                        hit_condition: input.hit_condition.clone(),
                        log_message: input.log_message.clone(),
                        enabled: input.enabled,
                        verified: false,
                        verified_line: None,
                        adapter_id: None,
                        message: None,
                    },
                    false,
                )),
            }
        }
        views
    }

    fn publish_breakpoints(
        &self,
        runtime: &DapRuntime,
        path: &RootRelativePath,
        views: &[DapBreakpointView],
    ) {
        let id = runtime.id.clone();
        let breakpoints: Vec<codedon_model::DapBreakpointEntryPayload> = views
            .iter()
            .map(|view| codedon_model::DapBreakpointEntryPayload {
                line: view.line,
                verified: view.verified,
                verified_line: view.verified_line,
                enabled: view.enabled,
            })
            .collect();
        self.publish(
            runtime,
            codedon_model::EventType::DapBreakpointsChanged,
            codedon_model::DapBreakpointsChangedEventPayload {
                session: id,
                path: path.clone(),
                breakpoints,
            },
        );
    }

    fn publish<P: Serialize>(
        &self,
        runtime: &DapRuntime,
        event_type: codedon_model::EventType,
        payload: P,
    ) {
        let workspace = runtime.meta().workspace.clone();
        let value = match serde_json::to_value(&payload) {
            Ok(value) => value,
            Err(error) => {
                tracing::warn!(error = %error, "dap.event_serialise_failed");
                return;
            }
        };
        if let Err(error) = self
            .core
            .bus()
            .publish_payload(event_type, Some(workspace), value)
        {
            tracing::warn!(error = %error, event = event_type.as_str(), "dap.event_publish_failed");
        }
    }

    // ── reverse requests ─────────────────────────────────────────────────────────────

    async fn handle_reverse(
        &self,
        runtime: &Arc<DapRuntime>,
        id: &DapSessionId,
        request_seq: i64,
        command: &str,
        arguments: Value,
    ) {
        let session = &runtime.session;
        match command {
            "runInTerminal" => match self.run_in_terminal(runtime, id, &arguments).await {
                Ok(response) => {
                    if let Err(error) = session
                        .respond(
                            request_seq,
                            Ok(serde_json::to_value(response).unwrap_or(Value::Null)),
                        )
                        .await
                    {
                        tracing::warn!(error = %error, "dap.reverse_respond_failed");
                    }
                }
                Err(message) => {
                    tracing::warn!(
                        session = id.as_str(),
                        reason = message.as_str(),
                        "dap.run_in_terminal_refused"
                    );
                    let _ = session.respond(request_seq, Err(message.clone())).await;
                    self.publish_important(
                        runtime,
                        id,
                        &format!("runInTerminal refused: {message}"),
                    );
                }
            },
            "startDebugging" => {
                // The engine starts a compound through its own explicit route
                // (`POST /v1/dap/compounds/start`), so it never needs an adapter to ask for a
                // child session: the reverse request stays a typed refusal, by design.
                let message = "an adapter cannot start child sessions; start a compound configuration instead";
                tracing::info!(
                    session = id.as_str(),
                    reason = message,
                    "dap.start_debugging_refused"
                );
                let _ = session.respond(request_seq, Err(message.to_string())).await;
                self.publish_important(runtime, id, &format!("startDebugging refused: {message}"));
            }
            other => {
                let message = format!("reverse request `{other}` is not supported by codedon");
                let _ = session.respond(request_seq, Err(message.clone())).await;
                self.publish_important(runtime, id, &message);
            }
        }
    }

    async fn run_in_terminal(
        &self,
        runtime: &Arc<DapRuntime>,
        id: &DapSessionId,
        arguments: &Value,
    ) -> Result<Value, String> {
        let parsed: codedon_dap::types::RunInTerminalRequestArguments =
            serde_json::from_value(arguments.clone())
                .map_err(|error| format!("invalid runInTerminal arguments: {error}"))?;
        let (root, trusted) = {
            let meta = runtime.meta();
            let summary = self
                .core
                .workspace(&meta.workspace)
                .map_err(|error| error.to_string())?;
            (PathBuf::from(summary.root.path().as_str()), summary.trusted)
        };
        if !trusted {
            return Err("the workspace is not trusted".to_string());
        }
        let prepared = validate_run_in_terminal(&parsed, &root)?;
        let (cwd, env, env_to_delete) = (prepared.cwd, prepared.env, prepared.env_to_delete);
        {
            let meta = runtime.meta();
            if meta.terminal_sessions.len() >= TERMINALS_PER_SESSION {
                return Err(format!(
                    "runInTerminal is capped at {TERMINALS_PER_SESSION} terminals per debug session"
                ));
            }
        }
        let title = parsed
            .title
            .clone()
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| format!("Debug: {}", runtime.meta().adapter));
        // argv only: the terminal daemon's new `exec-argv-v1` form. A shell string would mangle
        // spaces/quotes and reintroduce command injection (research phase B4 §4.9).
        let session_id = TermSessionId::mint();
        let workspace = runtime.meta().workspace.clone();
        let argv = parsed.args.clone();
        let terminal_session = session_id.clone();
        let cwd_text = cwd.to_string_lossy().to_string();
        let workspace_text = workspace.as_str().to_string();
        let created = tokio::task::spawn_blocking(move || {
            let explicit = std::env::var_os(TERMINAL_DATA_DIR_ENV).map(PathBuf::from);
            let paths = codedon_terminal::runtime::TerminalPaths::resolve(explicit.as_deref());
            let mut client =
                codedon_terminal::client::ControlClient::connect(&paths, "codedon-engine-dap")
                    .map_err(|error| error.to_string())?;
            let geometry = codedon_terminal::layout::Geometry::new(120, 30)
                .map_err(|error| error.to_string())?;
            let request = codedon_terminal::client::CreateRequest {
                session: terminal_session,
                geometry,
                cwd: Some(cwd_text),
                command: None,
                argv: Some(argv),
                env,
                env_to_delete,
                workspace: Some(workspace_text),
                attach_only: false,
            };
            client
                .create_or_attach(&request)
                .map_err(|error| error.to_string())
        })
        .await
        .map_err(|error| error.to_string())?;
        let attached = created?;
        let pid = attached.pid;
        {
            let mut meta = runtime.meta();
            meta.terminal_sessions.push(session_id.clone());
            meta.updated_at = crate::b3::now();
        }
        self.publish(
            runtime,
            codedon_model::EventType::DapTerminal,
            codedon_model::DapTerminalEventPayload {
                session: id.clone(),
                terminal_session: session_id,
                title: Some(title),
                workspace: Some(workspace),
            },
        );
        Ok(json!({
            "processId": pid.map(i64::from),
            "shellProcessId": pid.map(i64::from),
        }))
    }

    fn publish_important(&self, runtime: &Arc<DapRuntime>, id: &DapSessionId, text: &str) {
        self.publish(
            runtime,
            codedon_model::EventType::DapOutput,
            codedon_model::DapOutputEventPayload {
                session: id.clone(),
                category: "important".to_string(),
                text: text.to_string(),
                line: None,
                column: None,
            },
        );
    }
}

// ── free helpers ──────────────────────────────────────────────────────────────────────────

/// The test-only adapter override: a real fake-DAP binary supplied by the integration tests
/// (`CODEDON_TEST_DAP_ADAPTER` + `CODEDON_TEST_DAP_ARGS` + optional `CODEDON_TEST_DAP_TRANSPORT`).
/// Never set by the product; named in the B4 evidence.
fn test_detection(adapter: &str) -> Option<codedon_dap::detect::AdapterDetection> {
    let path = std::env::var("CODEDON_TEST_DAP_ADAPTER").ok()?;
    let args = std::env::var("CODEDON_TEST_DAP_ARGS").unwrap_or_default();
    let transport = match std::env::var("CODEDON_TEST_DAP_TRANSPORT").as_deref() {
        Ok("tcp") => "tcp",
        _ => "stdio",
    };
    let mut argv = vec![path.clone()];
    argv.extend(args.split_whitespace().map(str::to_string));
    Some(codedon_dap::detect::AdapterDetection {
        id: adapter.to_string(),
        label: format!("{adapter} (fake DAP)"),
        languages: vec!["python".to_string()],
        available: true,
        path: Some(path),
        argv,
        version: Some("fake-dap".to_string()),
        source: Some("explicit".to_string()),
        reason: None,
        install_hint: String::new(),
        licence: "MIT".to_string(),
        transport: transport.to_string(),
        digest: None,
        env: std::collections::BTreeMap::new(),
        install_support: codedon_dap::detect::InstallSupport::Managed,
        manual_install: String::new(),
    })
}

/// The validated `runInTerminal` payload: the cwd inside the workspace, and the env overrides/deletes.
#[derive(Debug)]
struct PreparedTerminal {
    cwd: PathBuf,
    env: Vec<(String, String)>,
    env_to_delete: Vec<String>,
}

/// Validate a `runInTerminal` reverse request **before** any terminal is created.
///
/// This is the refusal boundary the research calls out (phase B4 §4.9): the client never interprets
/// DAP argv through a shell, never accepts an empty argv, and never lets the adapter choose a cwd
/// outside the trusted workspace. The pure function is unit-tested for exactly those refusals.
fn validate_run_in_terminal(
    parsed: &codedon_dap::types::RunInTerminalRequestArguments,
    root: &Path,
) -> Result<PreparedTerminal, String> {
    if parsed.args_can_be_interpreted_by_shell == Some(true) {
        return Err(
            "codedon does not interpret DAP argv through a shell; send the argv verbatim"
                .to_string(),
        );
    }
    if parsed.args.is_empty() {
        return Err("runInTerminal needs a non-empty argv".to_string());
    }
    if parsed.args.iter().any(|argument| argument.is_empty()) {
        return Err("runInTerminal argv entries must be non-empty".to_string());
    }
    let cwd = match parsed.cwd.as_deref().filter(|cwd| !cwd.is_empty()) {
        Some(cwd) => {
            let candidate = PathBuf::from(cwd);
            let resolved = if candidate.is_absolute() {
                candidate
            } else {
                root.join(candidate)
            };
            if !path_inside(root, &resolved) {
                return Err(format!(
                    "runInTerminal cwd {} is outside the workspace root",
                    resolved.display()
                ));
            }
            resolved
        }
        None => root.to_path_buf(),
    };
    let mut env: Vec<(String, String)> = Vec::new();
    let mut env_to_delete: Vec<String> = Vec::new();
    if let Some(map) = &parsed.env {
        for (key, value) in map {
            match value {
                Value::String(text) => env.push((key.clone(), text.clone())),
                Value::Null => env_to_delete.push(key.clone()),
                other => {
                    return Err(format!(
                        "runInTerminal env {key} must be a string or null, got {other}"
                    ));
                }
            }
        }
    }
    Ok(PreparedTerminal {
        cwd,
        env,
        env_to_delete,
    })
}

fn adapter_info(detection: &codedon_dap::detect::AdapterDetection) -> DapAdapterInfo {
    DapAdapterInfo {
        id: detection.id.clone(),
        label: detection.label.clone(),
        languages: detection.languages.clone(),
        available: detection.available,
        path: detection.path.clone(),
        version: detection.version.clone(),
        source: detection.source.clone(),
        reason: detection.reason.clone(),
        install_hint: detection.install_hint.clone(),
        licence: detection.licence.clone(),
        transport: detection.transport.clone(),
        digest: detection.digest.clone(),
    }
}

fn capabilities_view(capabilities: &Capabilities) -> DapCapabilitiesView {
    DapCapabilitiesView {
        configuration_done: capabilities.supports_configuration_done_request,
        terminate: capabilities.supports_terminate_request,
        restart: capabilities.supports_restart_request,
        variable_paging: capabilities.supports_variable_paging,
        variable_type: capabilities.supports_variable_type,
        set_variable: capabilities.supports_set_variable,
        conditional_breakpoints: capabilities.supports_conditional_breakpoints,
        hit_conditional_breakpoints: capabilities.supports_hit_conditional_breakpoints,
        log_points: capabilities.supports_log_points,
        inline_values: capabilities.supports_inline_values,
        function_breakpoints: capabilities.supports_function_breakpoints,
        exception_filter_options: capabilities.supports_exception_filter_options,
        ansi_styling: capabilities.supports_ansi_styling,
        cancel: capabilities.supports_cancel_request,
        exception_filters: capabilities
            .exception_breakpoint_filters
            .iter()
            .map(|filter| format!("{}:{}", filter.filter, filter.label))
            .collect(),
    }
}

fn caps_advertises_filters(capabilities: &Capabilities) -> bool {
    !capabilities.exception_breakpoint_filters.is_empty()
}

/// The workspace root as the native OS path the adapters speak.
///
/// `AbsolutePath` stores forward slashes (`C:/work/proj`). That is fine for the engine's own
/// joins, but a real adapter reports and compares **native** paths: netcoredbg matches a
/// `setBreakpoints` source against the PDB's `C:\work\proj\Program.cs` exactly (a forward-slash
/// path stays an unresolved pending breakpoint and the debuggee runs straight through), and LLDB's
/// stack frames carry backslash paths the engine then could not map back to a workspace-relative
/// path. Normalising once here fixes breakpoints, frames, the source pane and the `program` the
/// adapter receives. Internal only: no wire type or path on the contract is affected.
fn native_workspace_root(path: &AbsolutePath) -> PathBuf {
    #[cfg(windows)]
    {
        PathBuf::from(path.as_str().replace('/', "\\"))
    }
    #[cfg(not(windows))]
    {
        PathBuf::from(path.as_str())
    }
}

/// The launch/attach arguments the adapter receives: the validated configuration with its
/// `program` replaced by the **resolved absolute path** the engine already computed.
///
/// Resolution is the engine's job (`program` is joined to the workspace root before it is checked),
/// but the adapter used to receive the raw relative string. debugpy/codelldb resolve it against the
/// `cwd` they are given; netcoredbg (real) shells out to `dotnet <program>` from its own working
/// directory and a relative `bin/Debug/...dll` is then "dotnet-bin/...dll does not exist" and the
/// debuggee exits 1 before any breakpoint. The absolute form is what every adapter accepts, and it
/// stays inside the trusted workspace because `program` was resolved there.
fn launch_arguments_with_program(passthrough: &Value, program: Option<&std::path::Path>) -> Value {
    let mut arguments = passthrough.clone();
    if let Some(program) = program
        && let Some(object) = arguments.as_object_mut()
        && object.contains_key("program")
    {
        object.insert(
            "program".to_string(),
            Value::String(program.to_string_lossy().to_string()),
        );
    }
    arguments
}

fn group_breakpoints(sets: &[DapBreakpointsRequest]) -> BTreeMap<String, Vec<DapBreakpointInput>> {
    let mut grouped: BTreeMap<String, Vec<DapBreakpointInput>> = BTreeMap::new();
    for set in sets {
        grouped
            .entry(set.path.as_str().to_string())
            .or_default()
            .extend(set.breakpoints.iter().cloned());
    }
    grouped
}

// ── B4b free helpers: validation and the launch.json import ───────────────────────────────

/// Validate a `setVariable` variable name: non-empty, bounded, no control characters (the name is
/// the adapter's own identifier, never a path or an expression the engine evaluates).
fn validate_variable_name(name: &str) -> Result<(), DapServiceError> {
    if name.is_empty() {
        return Err(DapServiceError::ConfigInvalid(
            "setVariable needs a non-empty variable name".to_string(),
        ));
    }
    if name.len() > VARIABLE_NAME_BYTES {
        return Err(DapServiceError::ConfigInvalid(format!(
            "the variable name is {} bytes; the cap is {VARIABLE_NAME_BYTES}",
            name.len()
        )));
    }
    if name.chars().any(char::is_control) {
        return Err(DapServiceError::ConfigInvalid(
            "the variable name contains a control character".to_string(),
        ));
    }
    Ok(())
}

/// Validate exception filter ids: bounded, deduplicated, and (when the adapter is known) restricted
/// to the ids it advertised.
fn validate_exception_filters(
    filters: &[String],
    advertised: Option<&[String]>,
) -> Result<Vec<String>, DapServiceError> {
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for filter in filters {
        if filter.is_empty() || filter.len() > 128 || filter.chars().any(char::is_control) {
            return Err(DapServiceError::ConfigInvalid(format!(
                "invalid exception filter id {filter:?}"
            )));
        }
        if let Some(advertised) = advertised
            && !advertised.iter().any(|known| known == filter)
        {
            return Err(DapServiceError::ConfigInvalid(format!(
                "filter {filter:?} was not advertised by the adapter ({})",
                advertised.join(", ")
            )));
        }
        if seen.insert(filter.clone()) {
            out.push(filter.clone());
        }
    }
    Ok(out)
}

/// Validate remembered exception-filter conditions: each names an enabled, bounded filter; the list
/// is capped and duplicate filters are refused (one condition per filter). When the adapter is
/// known, the ids must be advertised and the capability must be advertised too.
fn validate_exception_filter_options(
    options: &[codedon_api::DapExceptionFilterOption],
    enabled_filters: &[String],
    advertised: Option<&[String]>,
    capabilities: Option<&Capabilities>,
) -> Result<Vec<codedon_api::DapExceptionFilterOption>, DapServiceError> {
    if options.len() > EXCEPTION_FILTER_OPTIONS_MAX {
        return Err(DapServiceError::ConfigInvalid(format!(
            "{} exception filter conditions; the cap is {EXCEPTION_FILTER_OPTIONS_MAX}",
            options.len()
        )));
    }
    if let Some(capabilities) = capabilities
        && !capabilities.supports_exception_filter_options
        && !options.is_empty()
    {
        // Only a request that actually carries a **condition** needs the DAP 1.60 capability; the
        // plain filter ids are the original `setExceptionBreakpoints` shape that every adapter
        // accepts. debugpy (real) advertises filters but not filter options, so the live toggle
        // route must still send the ids; refusing every request here made the UI's filter checkboxes
        // a 502 against every real adapter that does not advertise the optional refinement.
        return Err(DapServiceError::RequestFailed(
            "the adapter does not advertise exception filter options".to_string(),
        ));
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for option in options {
        if option.filter.is_empty()
            || option.filter.len() > 128
            || option.filter.chars().any(char::is_control)
        {
            return Err(DapServiceError::ConfigInvalid(format!(
                "invalid exception filter id {:?}",
                option.filter
            )));
        }
        if !enabled_filters
            .iter()
            .any(|filter| filter == &option.filter)
        {
            return Err(DapServiceError::ConfigInvalid(format!(
                "a condition was supplied for exception filter {:?}, which is not enabled",
                option.filter
            )));
        }
        if let Some(advertised) = advertised
            && !advertised.iter().any(|known| known == &option.filter)
        {
            return Err(DapServiceError::ConfigInvalid(format!(
                "filter {:?} was not advertised by the adapter ({})",
                option.filter,
                advertised.join(", ")
            )));
        }
        if !seen.insert(option.filter.clone()) {
            return Err(DapServiceError::ConfigInvalid(format!(
                "exception filter {:?} has more than one condition",
                option.filter
            )));
        }
        match option.condition.as_deref().map(str::trim) {
            Some("") | None => {}
            Some(condition) => {
                if condition.len() > BREAKPOINT_EXPRESSION_BYTES {
                    return Err(DapServiceError::ConfigInvalid(format!(
                        "the filter condition for {:?} exceeds {BREAKPOINT_EXPRESSION_BYTES} bytes",
                        option.filter
                    )));
                }
                out.push(codedon_api::DapExceptionFilterOption {
                    filter: option.filter.clone(),
                    condition: Some(condition.to_string()),
                });
            }
        }
    }
    Ok(out)
}

/// Validate a function breakpoint set: non-empty bounded names, bounded expressions, and a cap on
/// the list (it is a UI table, not a symbol search).
fn validate_function_breakpoints(
    breakpoints: &[DapFunctionBreakpointInput],
) -> Result<(), DapServiceError> {
    if breakpoints.len() > FUNCTION_BREAKPOINTS_MAX {
        return Err(DapServiceError::ConfigInvalid(format!(
            "{} function breakpoints; the cap is {FUNCTION_BREAKPOINTS_MAX}",
            breakpoints.len()
        )));
    }
    let mut seen = std::collections::BTreeSet::new();
    for breakpoint in breakpoints {
        if breakpoint.name.is_empty() || breakpoint.name.len() > VARIABLE_NAME_BYTES {
            return Err(DapServiceError::ConfigInvalid(
                "a function breakpoint needs a non-empty name no longer than a variable name"
                    .to_string(),
            ));
        }
        if breakpoint.name.chars().any(char::is_control) {
            return Err(DapServiceError::ConfigInvalid(
                "a function breakpoint name contains a control character".to_string(),
            ));
        }
        if !seen.insert(breakpoint.name.clone()) {
            return Err(DapServiceError::ConfigInvalid(format!(
                "function breakpoint {:?} is listed twice",
                breakpoint.name
            )));
        }
        for (field, value) in [
            ("condition", breakpoint.condition.as_ref()),
            ("hit_condition", breakpoint.hit_condition.as_ref()),
        ] {
            if let Some(value) = value
                && value.len() > BREAKPOINT_EXPRESSION_BYTES
            {
                return Err(DapServiceError::ConfigInvalid(format!(
                    "the {field} for {:?} exceeds {BREAKPOINT_EXPRESSION_BYTES} bytes",
                    breakpoint.name
                )));
            }
        }
    }
    Ok(())
}

/// Project the requested function breakpoints beside the adapter's rows (one row per request, in
/// request order; a missing adapter row is an unverified row, never invented as verified).
fn function_breakpoint_views(
    requested: &[DapFunctionBreakpointInput],
    results: &[codedon_dap::types::Breakpoint],
) -> Vec<DapFunctionBreakpointView> {
    requested
        .iter()
        .enumerate()
        .map(|(index, input)| match results.get(index) {
            Some(result) => DapFunctionBreakpointView {
                name: input.name.clone(),
                condition: input.condition.clone(),
                hit_condition: input.hit_condition.clone(),
                verified: result.verified,
                message: result.message.clone(),
                adapter_id: result.id,
                line: result.line,
            },
            None => DapFunctionBreakpointView {
                name: input.name.clone(),
                condition: input.condition.clone(),
                hit_condition: input.hit_condition.clone(),
                verified: false,
                message: Some("the adapter returned no row for this function".to_string()),
                adapter_id: None,
                line: None,
            },
        })
        .collect()
}

/// Validate the compounds of one config set against its launch configurations.
///
/// The rules are the ones a start depends on: a non-empty unique name, at least one referenced
/// configuration and at most [`COMPOUND_CONFIGS_MAX`], no reference twice, and every reference is a
/// configuration in the same request. A violation is a whole-request refusal (`dap_config_invalid`)
/// with the offending name in the message, never a silently pruned compound.
fn validate_compounds(
    compounds: &[DapCompoundView],
    configurations: &[StoredConfig],
) -> Result<Vec<StoredCompound>, DapServiceError> {
    let names: BTreeSet<&str> = configurations
        .iter()
        .map(|stored| stored.name.as_str())
        .collect();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut validated = Vec::with_capacity(compounds.len());
    for compound in compounds {
        let name = compound.name.as_str();
        if name.trim().is_empty() {
            return Err(DapServiceError::ConfigInvalid(
                "a compound name must not be empty".to_string(),
            ));
        }
        if name.len() > COMPOUND_NAME_BYTES {
            return Err(DapServiceError::ConfigInvalid(format!(
                "the compound name {name:?} is {} bytes; the cap is {COMPOUND_NAME_BYTES}",
                name.len()
            )));
        }
        if !seen.insert(name) {
            return Err(DapServiceError::ConfigInvalid(format!(
                "the compound name {name:?} appears twice"
            )));
        }
        if compound.configurations.is_empty() {
            return Err(DapServiceError::ConfigInvalid(format!(
                "compound {name:?} starts no configurations; a compound references at least one"
            )));
        }
        if compound.configurations.len() > COMPOUND_CONFIGS_MAX {
            return Err(DapServiceError::ConfigInvalid(format!(
                "compound {name:?} references {} configurations; the cap is {COMPOUND_CONFIGS_MAX}",
                compound.configurations.len()
            )));
        }
        let mut members: BTreeSet<&str> = BTreeSet::new();
        for configuration in &compound.configurations {
            if configuration.trim().is_empty() {
                return Err(DapServiceError::ConfigInvalid(format!(
                    "compound {name:?} references an empty configuration name"
                )));
            }
            if configuration.len() > COMPOUND_NAME_BYTES {
                return Err(DapServiceError::ConfigInvalid(format!(
                    "compound {name:?} references a configuration name of {} bytes; the cap is \
                     {COMPOUND_NAME_BYTES}",
                    configuration.len()
                )));
            }
            if !members.insert(configuration) {
                return Err(DapServiceError::ConfigInvalid(format!(
                    "compound {name:?} references configuration {configuration:?} more than once"
                )));
            }
            if !names.contains(configuration.as_str()) {
                return Err(DapServiceError::ConfigInvalid(format!(
                    "compound {name:?} references configuration {configuration:?}, which is not a \
                     launch configuration in this request"
                )));
            }
        }
        validated.push(StoredCompound {
            name: name.to_string(),
            configurations: compound.configurations.clone(),
        });
    }
    Ok(validated)
}

/// One configuration parsed out of a launch.json before validation/merge.
#[derive(Debug, Clone, PartialEq)]
struct ParsedLaunchConfig {
    name: String,
    adapter: String,
    request: String,
    config: Value,
}

/// One compound parsed out of a launch.json before its configuration references are resolved
/// against the merged stored set (the import validates those references, and the start route
/// reports a missing one honestly).
#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedCompound {
    name: String,
    configurations: Vec<String>,
}

/// One launch.json file's parse outcome: the configuration rows plus the non-fatal reasons rows
/// were skipped (the caller turns those into the response's `skipped` list).
#[derive(Debug, Default)]
struct ParsedLaunchFile {
    configs: Vec<ParsedLaunchConfig>,
    compounds: Vec<ParsedCompound>,
    skipped: Vec<String>,
    detail: Option<String>,
    /// How many rows the `configurations` array declared (accepted or not).
    declared: u32,
    /// How many rows the `compounds` array declared (accepted or not).
    declared_compounds: u32,
}

/// Map a VS Code launch.json `type` onto a registry adapter id. Unknown vendors are an honest
/// skip, not a guess (the registry has five adapters; `cppdbg`/`node` are not among them).
fn adapter_for_vscode_type(kind: &str) -> Option<&'static str> {
    match kind {
        "python" | "debugpy" | "python3" | "ms-python.debugpy" => Some("python"),
        "lldb" | "lldb-dap" => Some("lldb-dap"),
        "codelldb" => Some("codelldb"),
        "go" | "dlv" => Some("go"),
        "dotnet" | "coreclr" | "netcoredbg" => Some("dotnet"),
        _ => None,
    }
}

/// Parse one launch.json text into candidate configurations. This is a pure function: no
/// filesystem, no adapter, no validation against the workspace (the caller does that with the same
/// validator a stored configuration passes).
fn parse_launch_json(text: &str) -> ParsedLaunchFile {
    let mut parsed = ParsedLaunchFile::default();
    let value: Value = match serde_json::from_str(text) {
        Ok(value) => value,
        Err(error) => {
            parsed.detail = Some(format!("not valid JSON: {error}"));
            return parsed;
        }
    };
    let Some(object) = value.as_object() else {
        parsed.detail = Some("the file is not a JSON object".to_string());
        return parsed;
    };
    parse_compounds(object, &mut parsed);
    let configurations = match object.get("configurations") {
        Some(Value::Array(rows)) => rows,
        Some(_) => {
            parsed.detail = Some("`configurations` is not an array".to_string());
            return parsed;
        }
        None => {
            parsed.detail = Some("no `configurations` array".to_string());
            return parsed;
        }
    };
    parsed.declared = u32::try_from(configurations.len()).unwrap_or(u32::MAX);
    for (index, row) in configurations.iter().enumerate() {
        let Some(config) = row.as_object() else {
            parsed
                .skipped
                .push(format!("configuration {index}: not a JSON object"));
            continue;
        };
        let name = config
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string);
        let Some(name) = name else {
            parsed
                .skipped
                .push(format!("configuration {index}: missing a `name`"));
            continue;
        };
        let Some(kind) = config.get("type").and_then(Value::as_str) else {
            parsed
                .skipped
                .push(format!("configuration {name:?}: missing a `type`"));
            continue;
        };
        let Some(adapter) = adapter_for_vscode_type(kind) else {
            parsed.skipped.push(format!(
                "configuration {name:?}: adapter type {kind:?} has no registry adapter \
                 (supported: python/debugpy, lldb/lldb-dap, codelldb, go/dlv, dotnet/coreclr)"
            ));
            continue;
        };
        let request = match config.get("request").and_then(Value::as_str) {
            None => "launch".to_string(),
            Some("launch") => "launch".to_string(),
            Some("attach") => "attach".to_string(),
            Some(other) => {
                parsed.skipped.push(format!(
                    "configuration {name:?}: request {other:?} is not launch/attach"
                ));
                continue;
            }
        };
        let mut arguments = config.clone();
        arguments.remove("name");
        arguments.remove("type");
        arguments.remove("request");
        parsed.configs.push(ParsedLaunchConfig {
            name,
            adapter: adapter.to_string(),
            request,
            config: Value::Object(arguments),
        });
    }
    parsed
}

/// Parse the `compounds` array of one launch.json object into candidate compounds.
///
/// Structural validation only (the caller resolves each reference against the merged stored set): a
/// compound must name itself, reference at least one configuration, reference each at most once and
/// stay within [`COMPOUND_CONFIGS_MAX`]. A malformed compound is reported as a skip reason, never
/// guessed at, and `preLaunchTask`/`postDebugTask` are reported as not imported because a compound
/// start runs no task.
fn parse_compounds(object: &serde_json::Map<String, Value>, parsed: &mut ParsedLaunchFile) {
    let Some(value) = object.get("compounds") else {
        return;
    };
    let Some(rows) = value.as_array() else {
        parsed
            .skipped
            .push("`compounds` is not an array".to_string());
        return;
    };
    parsed.declared_compounds = u32::try_from(rows.len()).unwrap_or(u32::MAX);
    for (index, row) in rows.iter().enumerate() {
        let Some(compound) = row.as_object() else {
            parsed
                .skipped
                .push(format!("compound {index}: not a JSON object"));
            continue;
        };
        let name = compound
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string);
        let Some(name) = name else {
            parsed
                .skipped
                .push(format!("compound {index}: missing a `name`"));
            continue;
        };
        let configurations = match compound.get("configurations") {
            Some(Value::Array(items)) if !items.is_empty() => {
                let mut names: Vec<String> = Vec::with_capacity(items.len());
                let mut invalid = None;
                for (position, item) in items.iter().enumerate() {
                    match item.as_str().map(str::trim).filter(|item| !item.is_empty()) {
                        Some(item) => names.push(item.to_string()),
                        None => {
                            invalid = Some(format!(
                                "compound {name:?}: configurations[{position}] is not a non-empty string"
                            ));
                            break;
                        }
                    }
                }
                if let Some(reason) = invalid {
                    parsed.skipped.push(reason);
                    continue;
                }
                names
            }
            Some(Value::Array(_)) => {
                parsed.skipped.push(format!(
                    "compound {name:?}: declares no configurations (a compound starts at least one)"
                ));
                continue;
            }
            Some(_) => {
                parsed.skipped.push(format!(
                    "compound {name:?}: `configurations` is not an array"
                ));
                continue;
            }
            None => {
                parsed.skipped.push(format!(
                    "compound {name:?}: missing a `configurations` array"
                ));
                continue;
            }
        };
        if configurations.len() > COMPOUND_CONFIGS_MAX {
            parsed.skipped.push(format!(
                "compound {name:?}: {} configurations; the cap is {COMPOUND_CONFIGS_MAX}",
                configurations.len()
            ));
            continue;
        }
        let mut seen = BTreeSet::new();
        let duplicate = configurations
            .iter()
            .find(|configuration| !seen.insert((*configuration).clone()));
        if let Some(duplicate) = duplicate {
            parsed.skipped.push(format!(
                "compound {name:?}: references configuration {duplicate:?} more than once"
            ));
            continue;
        }
        let ignored_tasks: Vec<&str> = ["preLaunchTask", "postDebugTask"]
            .into_iter()
            .filter(|key| compound.contains_key(*key))
            .collect();
        if !ignored_tasks.is_empty() {
            parsed.skipped.push(format!(
                "compound {name:?}: {} not imported (a compound start runs no task)",
                ignored_tasks
                    .iter()
                    .map(|key| format!("`{key}`"))
                    .collect::<Vec<_>>()
                    .join(" / ")
            ));
        }
        parsed.compounds.push(ParsedCompound {
            name,
            configurations,
        });
    }
}

/// Read both launch.json files for a workspace, validate every candidate with the same rules a
/// stored configuration passes, and answer the source report + accepted rows + skip reasons.
fn import_launch_files(
    root: &Path,
) -> (
    Vec<DapImportSourceView>,
    Vec<DapImportedConfigView>,
    Vec<DapImportedCompoundView>,
    Vec<String>,
) {
    let mut sources = Vec::new();
    let mut imported = Vec::new();
    let mut imported_compounds = Vec::new();
    let mut skipped = Vec::new();
    let context = codedon_dap::config::SubstitutionContext {
        workspace_folder: Some(root.to_path_buf()),
        file: None,
        relative_file: None,
    };
    for (relative, kind) in IMPORT_SOURCES {
        let Ok(path) = RootRelativePath::parse(relative) else {
            continue;
        };
        let mut source = DapImportSourceView {
            path,
            kind: kind.to_string(),
            present: false,
            configs: 0,
            compounds: 0,
            detail: None,
        };
        let absolute = root.join(relative);
        let bytes = match std::fs::read(&absolute) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                sources.push(source);
                continue;
            }
            Err(error) => {
                source.detail = Some(format!("cannot read the file: {error}"));
                sources.push(source);
                continue;
            }
        };
        if bytes.len() > IMPORT_FILE_BYTES {
            source.detail = Some(format!(
                "the file is {} bytes; the cap is {IMPORT_FILE_BYTES}",
                bytes.len()
            ));
            sources.push(source);
            continue;
        }
        let text = match std::str::from_utf8(&bytes) {
            Ok(text) => text,
            Err(error) => {
                source.detail = Some(format!("the file is not UTF-8: {error}"));
                sources.push(source);
                continue;
            }
        };
        source.present = true;
        let parsed = parse_launch_json(text);
        source.configs = parsed.declared;
        source.compounds = parsed.declared_compounds;
        source.detail.clone_from(&parsed.detail);
        for reason in &parsed.skipped {
            skipped.push(format!("{relative}: {reason}"));
        }
        for compound in parsed.compounds {
            imported_compounds.push(DapImportedCompoundView {
                name: compound.name,
                configurations: compound.configurations,
                source: relative.to_string(),
            });
        }
        for candidate in parsed.configs {
            let launch = codedon_dap::config::LaunchConfig {
                name: candidate.name.clone(),
                adapter: candidate.adapter.clone(),
                request: match codedon_dap::config::RequestKind::parse(&candidate.request) {
                    Ok(request) => request,
                    Err(error) => {
                        skipped.push(format!("{relative}: {}: {error}", candidate.name));
                        continue;
                    }
                },
                config: candidate.config.clone(),
            };
            match codedon_dap::config::validate(&launch, root, &context) {
                Ok(_) => imported.push(DapImportedConfigView {
                    name: candidate.name,
                    adapter: candidate.adapter,
                    request: candidate.request,
                    config: candidate.config,
                    source: relative.to_string(),
                }),
                Err(error) => skipped.push(format!(
                    "{relative}: configuration {:?}: {error}",
                    candidate.name
                )),
            }
        }
        sources.push(source);
    }
    (sources, imported, imported_compounds, skipped)
}

/// The DAP entries for a stored breakpoint set (the whole set per source, as DAP replaces it).
fn breakpoint_entries(inputs: &[DapBreakpointInput]) -> Vec<BreakpointEntry> {
    inputs
        .iter()
        .map(|input| BreakpointEntry {
            line: input.line,
            column: input.column,
            condition: input.condition.clone(),
            hit_condition: input.hit_condition.clone(),
            log_message: input.log_message.clone(),
            enabled: input.enabled,
            verified: false,
            verified_line: None,
            adapter_id: None,
            message: None,
        })
        .collect()
}

/// Validate one source's requested breakpoint set before it reaches the adapter.
///
/// The capability block is optional: during the configuration phase the adapter's capabilities are
/// known (the `initialized` event opened it), but a session that has not finished initializing must
/// not be refused for a capability it has not reported yet.
fn validate_breakpoint_inputs(
    inputs: &[DapBreakpointInput],
    capabilities: Option<&Capabilities>,
) -> Result<(), DapServiceError> {
    for input in inputs {
        if input.line < 1 {
            return Err(DapServiceError::ConfigInvalid(
                "a breakpoint needs a positive 1-based line".to_string(),
            ));
        }
        if let Some(column) = input.column
            && column < 1
        {
            return Err(DapServiceError::ConfigInvalid(
                "a breakpoint column is 1-based when present".to_string(),
            ));
        }
        for (label, text, allow_newlines) in [
            ("condition", input.condition.as_deref(), false),
            ("hit condition", input.hit_condition.as_deref(), false),
            ("log message", input.log_message.as_deref(), true),
        ] {
            let Some(text) = text else {
                continue;
            };
            if text.len() > BREAKPOINT_EXPRESSION_BYTES {
                return Err(DapServiceError::ConfigInvalid(format!(
                    "the breakpoint {label} is {} bytes; the cap is {BREAKPOINT_EXPRESSION_BYTES}",
                    text.len()
                )));
            }
            if text.chars().any(|character| {
                character.is_control() && !(allow_newlines && matches!(character, '\n' | '\t'))
            }) {
                return Err(DapServiceError::ConfigInvalid(format!(
                    "the breakpoint {label} contains a control character"
                )));
            }
        }
        if let Some(capabilities) = capabilities {
            if input.condition.is_some() && !capabilities.supports_conditional_breakpoints {
                return Err(DapServiceError::RequestFailed(
                    "the adapter does not support conditional breakpoints (supportsConditionalBreakpoints is not advertised)"
                        .to_string(),
                ));
            }
            if input.hit_condition.is_some() && !capabilities.supports_hit_conditional_breakpoints {
                return Err(DapServiceError::RequestFailed(
                    "the adapter does not support hit-count breakpoints (supportsHitConditionalBreakpoints is not advertised)"
                        .to_string(),
                ));
            }
            if input.log_message.is_some() && !capabilities.supports_log_points {
                return Err(DapServiceError::RequestFailed(
                    "the adapter does not support log points (supportsLogPoints is not advertised)"
                        .to_string(),
                ));
            }
        }
    }
    Ok(())
}

/// Resolve an adapter inline-value expression through the adapter's `evaluate` at the stopped
/// frame. An adapter-refused expression is a value row that says why; a transport failure propagates
/// (the pane then reports the session problem, not a fabricated value).
async fn resolve_inline_expression(
    runtime: &DapRuntime,
    expression: &str,
    frame: i64,
    line: i64,
) -> Result<DapInlineValueView, DapServiceError> {
    let result = runtime
        .session
        .evaluate(expression, Some(frame), "variables")
        .await?;
    let (text, _truncated) = truncate_value(&result.text, INLINE_VALUE_BYTES);
    Ok(DapInlineValueView {
        line,
        end_line: None,
        text,
        name: Some(expression.to_string()),
        evaluated: result.success,
    })
}

fn breakpoint_view(
    path: &RootRelativePath,
    input: &DapBreakpointInput,
    entry: &BreakpointEntry,
    stale: bool,
) -> DapBreakpointView {
    DapBreakpointView {
        path: path.clone(),
        line: input.line,
        column: input.column,
        condition: input.condition.clone(),
        hit_condition: input.hit_condition.clone(),
        log_message: input.log_message.clone(),
        enabled: input.enabled,
        verified: entry.verified,
        verified_line: entry.verified_line,
        message: entry.message.clone(),
        adapter_id: entry.adapter_id,
        stale,
    }
}

fn frame_view(root: &Path, frame: &codedon_dap::types::StackFrame) -> DapFrameView {
    let absolute = frame.source.as_ref().and_then(|source| source.path.clone());
    let (path, absolute_path) = match absolute {
        Some(absolute) => {
            let candidate = PathBuf::from(&absolute);
            match candidate.strip_prefix(root) {
                Ok(relative) => {
                    let text = relative
                        .components()
                        .map(|component| component.as_os_str().to_string_lossy().to_string())
                        .collect::<Vec<_>>()
                        .join("/");
                    match RootRelativePath::parse(&text) {
                        Ok(path) => (Some(path), None),
                        Err(_) => (None, Some(absolute.clone())),
                    }
                }
                // A frame outside the workspace is shown with the adapter's path and never opened.
                Err(_) => (None, Some(absolute.clone())),
            }
        }
        None => (None, None),
    };
    DapFrameView {
        id: frame.id,
        name: frame.name.clone(),
        path,
        absolute_path,
        source_reference: frame
            .source
            .as_ref()
            .and_then(|source| source.source_reference),
        line: frame.line,
        column: frame.column,
    }
}

fn transport_label(transport: TransportMode) -> &'static str {
    match transport {
        TransportMode::Stdio => "stdio",
        _ => "tcp",
    }
}

/// True when `candidate` is `root` or inside it, after textual `.`/`..` normalisation (no symlink
/// resolution: the workspace boundary is the trust boundary and a `..` escape must not be a guess).
fn path_inside(root: &Path, candidate: &Path) -> bool {
    fn normalize(path: &Path) -> PathBuf {
        let mut out = PathBuf::new();
        for component in path.components() {
            match component {
                std::path::Component::CurDir => {}
                std::path::Component::ParentDir => {
                    out.pop();
                }
                other => out.push(other.as_os_str()),
            }
        }
        out
    }
    let root = normalize(root);
    let candidate = normalize(candidate);
    candidate == root || candidate.starts_with(&root)
}

/// Truncate a string at a UTF-8 boundary, returning `(text, truncated)`.
fn truncate_value(value: &str, limit: usize) -> (String, bool) {
    if value.len() <= limit {
        return (value.to_string(), false);
    }
    let end = value
        .char_indices()
        .map(|(index, _)| index)
        .find(|index| *index >= limit)
        .unwrap_or(value.len());
    (format!("{}…", &value[..end]), true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// G-B4c: a frame's adapter-owned source keeps its `sourceReference`; a path outside the
    /// workspace is an absolute path only; an inside path is workspace-relative.
    #[test]
    fn frames_carry_the_source_reference_and_never_open_an_outside_path() {
        use codedon_dap::types::{Source, StackFrame};

        fn frame(path: Option<String>, reference: Option<i64>) -> StackFrame {
            StackFrame {
                id: 7,
                name: "main".into(),
                source: Some(Source {
                    name: None,
                    path,
                    source_reference: reference,
                    presentation_hint: None,
                }),
                line: 3,
                column: Some(2),
                end_line: None,
                end_column: None,
                presentation_hint: None,
            }
        }

        let root = Path::new(if cfg!(windows) {
            "C:/work/proj"
        } else {
            "/work/proj"
        });
        let referenced = frame_view(root, &frame(None, Some(42)));
        assert_eq!(referenced.source_reference, Some(42));
        assert!(referenced.path.is_none());
        assert!(referenced.absolute_path.is_none());

        let outside_path = if cfg!(windows) {
            "C:/sdk/src.rs".to_string()
        } else {
            "/sdk/src.rs".to_string()
        };
        let outside = frame_view(root, &frame(Some(outside_path), None));
        assert!(outside.path.is_none());
        assert!(outside.absolute_path.is_some());
        assert_eq!(outside.source_reference, None);

        let inside_path = root.join("src/main.py").to_string_lossy().to_string();
        let inside = frame_view(root, &frame(Some(inside_path), None));
        assert_eq!(
            inside.path,
            Some(RootRelativePath::parse("src/main.py").expect("path"))
        );
        assert!(inside.absolute_path.is_none());
    }

    #[test]
    fn exception_filter_options_must_name_an_enabled_filter() {
        let enabled = vec!["raised".to_string()];
        let option = |filter: &str, condition: &str| codedon_api::DapExceptionFilterOption {
            filter: filter.to_string(),
            condition: Some(condition.to_string()),
        };
        // A condition for an enabled filter is normalized (trimmed, empty omitted).
        let duplicate = validate_exception_filter_options(
            &[option("raised", "x > 0"), option("raised", "y > 1")],
            &enabled,
            None,
            None,
        );
        assert!(matches!(duplicate, Err(DapServiceError::ConfigInvalid(_))));
        let normalized = validate_exception_filter_options(
            &[option("raised", "  x > 0  ")],
            &enabled,
            None,
            None,
        )
        .expect("valid condition");
        assert_eq!(normalized[0].condition.as_deref(), Some("x > 0"));
        // A condition for a disabled filter is a configuration refusal, never forwarded.
        let refused =
            validate_exception_filter_options(&[option("uncaught", "y > 1")], &enabled, None, None);
        assert!(matches!(refused, Err(DapServiceError::ConfigInvalid(_))));
        // An unadvertised capability is a request refusal when a **condition** is requested, not a
        // silent drop; but the plain filter-id request (no conditions) is what every adapter
        // accepts, so it must pass without the optional 1.60 capability (debugpy is the real case).
        let capabilities = Capabilities {
            supports_exception_filter_options: false,
            ..Capabilities::default()
        };
        let refused = validate_exception_filter_options(
            &[option("raised", "x > 0")],
            &enabled,
            Some(&enabled),
            Some(&capabilities),
        );
        assert!(matches!(refused, Err(DapServiceError::RequestFailed(_))));
        let accepted =
            validate_exception_filter_options(&[], &enabled, Some(&enabled), Some(&capabilities));
        assert!(
            accepted
                .expect("plain filters need no filter-options capability")
                .is_empty()
        );
    }

    #[cfg(windows)]
    #[test]
    fn the_workspace_root_is_the_native_path_the_adapters_compare() {
        // netcoredbg matches setBreakpoints sources against PDB document paths (backslashes) and
        // LLDB reports backslash stack-frame paths; the engine's contract path is forward-slash.
        let path = AbsolutePath::parse_host("C:/work/proj").expect("absolute path");
        assert_eq!(
            native_workspace_root(&path),
            PathBuf::from("C:\\work\\proj")
        );
    }

    #[test]
    fn the_adapter_receives_the_resolved_absolute_program() {
        let root = if cfg!(windows) {
            Path::new("C:/work/proj")
        } else {
            Path::new("/work/proj")
        };
        let passthrough = json!({
            "program": "target/debug/app",
            "cwd": "C:/work/proj",
            "args": [],
        });
        let program = root.join("target/debug/app");
        let resolved = launch_arguments_with_program(&passthrough, Some(&program));
        assert_eq!(
            resolved["program"].as_str(),
            Some(program.to_string_lossy().as_ref()),
            "the relative program must be resolved to the absolute path the engine validated"
        );
        assert_eq!(resolved["cwd"], passthrough["cwd"]);
        // An attach configuration has no `program`; nothing is added and nothing else changes.
        let attach = json!({ "pid": 4242, "cwd": "C:/work/proj" });
        assert_eq!(
            launch_arguments_with_program(&attach, None),
            attach,
            "a config without `program` keeps its exact shape"
        );
        // A resolved program with no `program` key is a no-op too (never inject a key).
        let pid_only = json!({ "processId": 11 });
        assert_eq!(
            launch_arguments_with_program(&pid_only, Some(&program)),
            pid_only
        );
    }

    #[test]
    fn truncation_never_splits_a_utf8_character() {
        let text = "a".repeat(10) + &"🐳".repeat(10);
        let (value, truncated) = truncate_value(&text, 15);
        assert!(truncated);
        // One UTF-8 scalar (up to 4 bytes) may cross the limit before the cut, plus the ellipsis.\n        assert!(value.len() <= 15 + 3 + 3, "{value:?}");
        assert!(value.ends_with('…'));
        let (short, truncated) = truncate_value("abc", 10);
        assert_eq!(short, "abc");
        assert!(!truncated);
    }

    #[test]
    fn path_inside_normalises_dot_segments_and_refuses_escapes() {
        let root = Path::new("/work/proj");
        assert!(path_inside(root, Path::new("/work/proj")));
        assert!(path_inside(root, Path::new("/work/proj/src")));
        assert!(path_inside(root, Path::new("/work/proj/./src/../src")));
        assert!(!path_inside(root, Path::new("/work/proj-evil")));
        assert!(!path_inside(root, Path::new("/work/proj/../etc")));
        assert!(!path_inside(root, Path::new("/etc")));
    }

    /// G-B4-9: the shell-interpreted form is refused before any terminal exists, the cwd cannot
    /// escape the trusted workspace, and the argv/env pass through verbatim.
    #[test]
    fn run_in_terminal_refuses_shell_interpretation_and_a_cwd_escape() {
        let root = if cfg!(windows) {
            Path::new("C:/work/proj")
        } else {
            Path::new("/work/proj")
        };
        let shell =
            serde_json::from_value::<codedon_dap::types::RunInTerminalRequestArguments>(json!({
                "args": ["fake.exe", "&& echo injected"],
                "argsCanBeInterpretedByShell": true,
            }))
            .expect("arguments");
        let error = validate_run_in_terminal(&shell, root).expect_err("shell form");
        assert!(error.contains("through a shell"), "{error}");

        let escape = serde_json::from_value::<codedon_dap::types::RunInTerminalRequestArguments>(
            json!({ "args": ["fake.exe"], "cwd": "../outside" }),
        )
        .expect("arguments");
        let error = validate_run_in_terminal(&escape, root).expect_err("cwd escape");
        assert!(error.contains("outside the workspace root"), "{error}");

        let empty = serde_json::from_value::<codedon_dap::types::RunInTerminalRequestArguments>(
            json!({ "args": [] }),
        )
        .expect("arguments");
        assert!(validate_run_in_terminal(&empty, root).is_err());

        let ok =
            serde_json::from_value::<codedon_dap::types::RunInTerminalRequestArguments>(json!({
                "args": ["C:\\Program Files\\fake.exe", "--flag with space", "$HOME"],
                "cwd": "subdir",
                "env": { "KEEP": "1", "DROP": null },
            }))
            .expect("arguments");
        let prepared = validate_run_in_terminal(&ok, root).expect("valid");
        assert_eq!(prepared.cwd, root.join("subdir"));
        assert_eq!(prepared.env, vec![("KEEP".to_string(), "1".to_string())]);
        assert_eq!(prepared.env_to_delete, vec!["DROP".to_string()]);
        // The argv is never joined: its element boundaries survive validation unchanged.
        assert_eq!(ok.args.len(), 3);
        assert_eq!(ok.args[1], "--flag with space");
    }

    #[test]
    fn reverse_request_arguments_round_trip_into_the_dap_type() {
        let arguments = json!({
            "kind": "integrated",
            "title": "Debug Console",
            "cwd": "/work/proj",
            "args": ["C:\\Program Files\\python.exe", "-u", "main.py"],
            "env": { "A": "1", "B": null },
            "argsCanBeInterpretedByShell": false,
        });
        let parsed: codedon_dap::types::RunInTerminalRequestArguments =
            serde_json::from_value(arguments).expect("arguments");
        assert_eq!(parsed.args.len(), 3);
        assert_eq!(parsed.args[0], "C:\\Program Files\\python.exe");
        assert_eq!(parsed.args_can_be_interpreted_by_shell, Some(false));
        assert_eq!(parsed.env.as_ref().expect("env")["B"], Value::Null);
    }
}
