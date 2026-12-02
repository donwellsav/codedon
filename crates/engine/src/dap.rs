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

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use codedon_api::{
    DapAdapterInfo, DapAdapterOverrideView, DapAdaptersResponse, DapBreakpointInput,
    DapBreakpointView, DapBreakpointsRequest, DapBreakpointsResponse, DapCapabilitiesView,
    DapCloseResponse, DapConfigQuery, DapConfigResponse, DapConfigSetRequest, DapCreateRequest,
    DapEvaluateRequest, DapEvaluateResponse, DapFrameView, DapLaunchConfigView, DapProtocolInfo,
    DapRestartResponse, DapScopeView, DapScopesQuery, DapScopesResponse, DapSessionView,
    DapSessionsQuery, DapSessionsResponse, DapSourceRequest, DapSourceResponse, DapStackQuery,
    DapStackResponse, DapStepRequest, DapStepResponse, DapStopView, DapThreadView,
    DapThreadsResponse, DapVariableView, DapVariablesQuery, DapVariablesResponse, ErrorCode,
};
use codedon_core::Core;
use codedon_dap::PROTOCOL_META;
use codedon_dap::detect::{AdapterOverride, Detector};
use codedon_dap::session::{
    self, BreakpointEntry, DapError, DapEvent, DapSession, OutputCategory, SessionFailure,
};
use codedon_dap::transport::{AdapterLaunch, TransportMode};
use codedon_dap::types::{Capabilities, InitializeRequestArguments};
use codedon_model::{DapSessionId, RootRelativePath, TermSessionId, Timestamp, WorkspaceId};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Per-workspace live debug sessions (research §6.4: 1 per workspace).
pub const SESSIONS_PER_WORKSPACE: usize = 1;
/// Engine-wide live debug sessions (research §6.4: 2).
pub const SESSIONS_ENGINE: usize = 2;
/// Terminals an adapter may create per debug session (`runInTerminal` cap).
pub const TERMINALS_PER_SESSION: usize = 2;
/// The engine's per-variable value cap: the SSE frame cap is 64 KiB, so a value is 64 KiB at most.
pub const VARIABLE_VALUE_BYTES: usize = 64 * 1024;
/// The bounded `source` fetch cap.
pub const SOURCE_CONTENT_BYTES: usize = 256 * 1024;
/// One published output line's cap (a debuggee can print a very long line).
pub const OUTPUT_LINE_BYTES: usize = 8 * 1024;
/// The terminal daemon data-directory override the engine's terminal routes already honour.
pub const TERMINAL_DATA_DIR_ENV: &str = "CODEDON_TERMINAL_DATA_DIR";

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
    #[serde(default)]
    last: Option<String>,
    #[serde(default)]
    watches: Vec<String>,
    #[serde(default)]
    breakpoints: Vec<StoredBreakpoint>,
    #[serde(default)]
    adapter_overrides: BTreeMap<String, String>,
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
    created_at: Timestamp,
    updated_at: Timestamp,
    program: Option<String>,
    cwd: String,
    breakpoints: BTreeMap<String, Vec<DapBreakpointInput>>,
    terminal_sessions: Vec<TermSessionId>,
    failure: Option<String>,
    closed: bool,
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
        Arc::new(Self {
            core,
            data_dir: PathBuf::from(data_dir.as_str()),
            detector: Arc::new(Detector::new()),
            sessions: Mutex::new(HashMap::new()),
        })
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
        Ok((PathBuf::from(summary.root.path().as_str()), summary.trusted))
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
            last: request.last.clone(),
            watches: request.watches.clone(),
            breakpoints: stored_breakpoints,
            adapter_overrides: request
                .adapter_overrides
                .iter()
                .map(|view| (view.adapter.clone(), view.path.clone()))
                .collect(),
        };
        self.write_file(&request.workspace, &file)?;
        self.config(&DapConfigQuery {
            workspace: request.workspace.clone(),
            file: None,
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
        let (root, trusted) = self.root_of(&request.workspace)?;
        if !trusted {
            return Err(DapServiceError::LaunchRefused);
        }
        let live = self.live_sessions();
        if live.len() >= SESSIONS_ENGINE
            || live
                .iter()
                .filter(|runtime| runtime.meta().workspace == request.workspace)
                .count()
                >= SESSIONS_PER_WORKSPACE
        {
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
            let detector = Detector::with_overrides(overrides);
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
        let adapter_launch = AdapterLaunch {
            adapter: request.adapter.clone(),
            argv,
            cwd: Some(root.clone()),
            env: validated
                .env
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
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
            created_at: now,
            updated_at: now,
            program: validated
                .program
                .as_ref()
                .map(|path| path.to_string_lossy().to_string()),
            cwd: validated.cwd.to_string_lossy().to_string(),
            breakpoints: group_breakpoints(&request.breakpoints),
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
            launch_arguments: validated.passthrough.clone(),
            launch_sent: std::sync::atomic::AtomicBool::new(false),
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
        // the last config, the watches and the breakpoints per project).
        self.persist_session_state(
            &request.workspace,
            request.name.as_deref(),
            &request.watches,
            &request.breakpoints,
        );
        tracing::info!(
            session = id.as_str(),
            workspace = request.workspace.as_str(),
            adapter = request.adapter.as_str(),
            "dap.session_created"
        );
        Ok(self.view_from(&id, &runtime))
    }

    /// Merge a session's remembered state into the workspace's `debug.json`.
    fn persist_session_state(
        &self,
        workspace: &WorkspaceId,
        last: Option<&str>,
        watches: &[String],
        breakpoints: &[DapBreakpointsRequest],
    ) {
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
        let absolute = runtime.root.join(request.path.as_str());
        let digest = match &request.source_sha256 {
            Some(digest) => Some(digest.clone()),
            None => self.digest_of(&absolute),
        };
        let entries: Vec<BreakpointEntry> = request
            .breakpoints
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
            .collect();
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
        runtime.session.restart().await?;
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
                Arc::clone(self).configure(runtime).await;
            }
            DapEvent::Stopped(stop) => {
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
        for (path, inputs) in &breakpoints {
            let Ok(relative) = RootRelativePath::parse(path) else {
                continue;
            };
            let absolute = runtime.root.join(relative.as_str());
            let entries: Vec<BreakpointEntry> = inputs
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
                .collect();
            let digest = self.digest_of(&absolute);
            if let Err(error) = runtime
                .session
                .set_breakpoints(&relative, &absolute, entries, digest)
                .await
            {
                tracing::warn!(session = id.as_str(), path = path.as_str(), error = %error, "dap.breakpoints_failed");
            }
        }
        // Exception filters: only the adapter's own defaults, and only when it advertises filters.
        let capabilities = runtime.session.capabilities();
        let filters: Vec<String> = capabilities
            .exception_breakpoint_filters
            .iter()
            .filter(|filter| filter.default)
            .map(|filter| filter.filter.clone())
            .collect();
        if !caps_advertises_filters(&capabilities) {
            tracing::debug!(session = id.as_str(), "dap.no_exception_filters");
        } else if let Err(error) = runtime.session.set_exception_breakpoints(filters).await {
            tracing::warn!(session = id.as_str(), error = %error, "dap.exception_breakpoints_failed");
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
                let message = "child debug sessions are not supported in this build";
                let _ = session.respond(request_seq, Err(message.to_string())).await;
                self.publish_important(
                    runtime,
                    id,
                    "startDebugging refused: child debug sessions are not supported in this build",
                );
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
    }
}

fn capabilities_view(capabilities: &Capabilities) -> DapCapabilitiesView {
    DapCapabilitiesView {
        configuration_done: capabilities.supports_configuration_done_request,
        terminate: capabilities.supports_terminate_request,
        restart: capabilities.supports_restart_request,
        variable_paging: capabilities.supports_variable_paging,
        variable_type: capabilities.supports_variable_type,
        conditional_breakpoints: capabilities.supports_conditional_breakpoints,
        hit_conditional_breakpoints: capabilities.supports_hit_conditional_breakpoints,
        log_points: capabilities.supports_log_points,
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
