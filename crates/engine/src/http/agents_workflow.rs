//! `/v1/agents/*` terminal-launch and review handlers (schema revision 18, phase B8.8).
//!
//! The agent session machine (`/v1/agents/sessions*`) predates this module; this is the *terminal
//! agent workflow* half the old desktop had around it:
//!
//! | route | what it actually does |
//! | --- | --- |
//! | `GET /v1/agents/presets` | probes `PATH` for the eight documented CLIs and one bounded `--version` each; data only, nothing is launched |
//! | `GET /v1/agents/mcp` | resolves the engine's own MCP server command and renders the documented snippets; no file is written |
//! | `POST /v1/agents/config` | the project-scope MCP writer: merge, atomically write, `.bak-<UTC stamp>`, VCS/secret refusals, `agent.config` audit. Global scope returns a snippet and **writes nothing** |
//! | `GET /v1/agents/review` | a git status + per-row diff-stat snapshot with the ACP attribution heuristic |
//! | `GET|POST /v1/agents/review/hunks` | the *same* parser and hunk ids as `/v1/git/hunks`, with attribution rows; `stage` is the review's accept and `discard` its revert |
//! | `GET /v1/agents/adapters`, `POST …/install` | the two pinned ACP npm packages; install runs exactly the pinned argv behind `CODEDON_NPM` and never the network by itself |
//! | `GET /v1/agents/history`, `GET …/sessions/{id}/history`, `POST …/sessions/{id}/resume` | the persisted history sidecar, the bounded transcript, and a `session/load`/`session/resume` start |
//! | `POST /v1/agents/receipt-draft` | the receipt-bridge draft (a draft, never verified) |
//!
//! The engine still never spawns a preset: a preset launch is the shell's PTY. What this module adds
//! is the *data and file* half (detection, snippets, config, review, install, history), which is
//! exactly what the old `/api/agents/*` and `/api/acp/adapters*` routes did.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::Response;
use codedon_agents::adapters::{CliDetection, detect_cli};
use codedon_agents::workflow::{self, McpServer, WorkflowError};
use codedon_api::{
    AgentAdapterView, AgentAdaptersQuery, AgentAdaptersResponse, AgentConfigRequest,
    AgentConfigResponse, AgentHistoryQuery, AgentHistoryResponse, AgentHistoryResumeRequest,
    AgentHistoryRowView, AgentInstallRequest, AgentInstallResponse, AgentMcpResponse,
    AgentMcpServerView, AgentMcpSnippetView, AgentPresetDetectionView, AgentPresetMcpView,
    AgentPresetResumeView, AgentPresetView, AgentPresetsQuery, AgentPresetsResponse,
    AgentReceiptDraftRequest, AgentReceiptDraftResponse, AgentReceiptDraftView, AgentResumeMode,
    AgentResumeRequest, AgentReviewQuery, AgentReviewResponse, AgentReviewRowView,
    AgentReviewSummaryView, AgentSessionHistoryResponse, AgentSessionResponse, AgentStartRequest,
    ErrorCode, GitHunkDecisionRequest, GitHunkDecisionView, GitHunksQuery,
};
use codedon_core::git::{GitErrorKind, GitFileStatus, GitRepo, RepoPath};
use codedon_jobs::runner::JobSpec;
use codedon_model::{AgentPolicy, EventType, JobPhase, RootRelativePath, Timestamp, Workspace};
use serde_json::json;

use crate::agents::AgentHistoryEntry;
use crate::http::AppState;
use crate::http::error;
use crate::http::extract::{ApiJson, ApiQuery};

/// `GET /v1/agents/presets`.
pub const AGENT_PRESETS_PATH: &str = "/v1/agents/presets";
/// `GET /v1/agents/mcp`.
pub const AGENT_MCP_PATH: &str = "/v1/agents/mcp";
/// `POST /v1/agents/config`.
pub const AGENT_CONFIG_PATH: &str = "/v1/agents/config";
/// `GET /v1/agents/review`.
pub const AGENT_REVIEW_PATH: &str = "/v1/agents/review";
/// `GET|POST /v1/agents/review/hunks`.
pub const AGENT_REVIEW_HUNKS_PATH: &str = "/v1/agents/review/hunks";
/// `GET /v1/agents/adapters`.
pub const AGENT_ADAPTERS_PATH: &str = "/v1/agents/adapters";
/// `POST /v1/agents/adapters/install`.
pub const AGENT_ADAPTER_INSTALL_PATH: &str = "/v1/agents/adapters/install";
/// `GET /v1/agents/history`.
pub const AGENT_HISTORY_PATH: &str = "/v1/agents/history";
/// `GET /v1/agents/sessions/{id}/history`.
pub const AGENT_SESSION_HISTORY_PATH: &str = "/v1/agents/sessions/{id}/history";
/// `POST /v1/agents/sessions/{id}/resume`.
pub const AGENT_SESSION_RESUME_PATH: &str = "/v1/agents/sessions/{id}/resume";
/// `POST /v1/agents/receipt-draft`.
pub const AGENT_RECEIPT_DRAFT_PATH: &str = "/v1/agents/receipt-draft";

/// The fixed attribution note (the reference product's wording, kept verbatim so the labelled
/// heuristic reads the same in both products).
pub const REVIEW_ATTRIBUTION_NOTE: &str = "a path is linked to an agent session when the engine wrote it (confirmed) or when a reported write-tool location changed during that session's turn (likely); the agent runs as the user, so this is a hint, not proof";

/// The npm executable override (`CODEDON_NPM`), used by tests and an operator who has a pinned npm.
pub const NPM_ENV: &str = "CODEDON_NPM";

/// The install directory inside the workspace (`<root>/tools/acp`).
pub const ACP_INSTALL_DIR: &str = "tools/acp";

/// How long one adapter install may run (the durable job's timeout).
const INSTALL_TIMEOUT: Duration = Duration::from_secs(120);
/// The bounded terminal-preset detection cache lifetime (the reference product's 60 s rule).
pub const PRESET_CACHE_TTL: Duration = Duration::from_secs(60);
/// The most review rows one snapshot returns (the whole diff-stat is per row).
const REVIEW_ROW_CAP: usize = 200;
/// The most transcript rows one history read returns.
const HISTORY_EVENT_CAP: usize = 2_000;

fn refuse(code: ErrorCode, message: impl Into<String>) -> Response {
    error::error_response(code, message)
}

fn workflow_refused(failure: WorkflowError) -> Response {
    let (code, message) = match failure {
        WorkflowError::McpUnsupported { .. } => (ErrorCode::InvalidRequest, failure.to_string()),
        WorkflowError::GlobalOnly { .. } => (ErrorCode::InvalidRequest, failure.to_string()),
        WorkflowError::TargetRefused { .. } => (ErrorCode::FileSecretRefused, failure.to_string()),
        WorkflowError::InvalidExisting { .. } => (ErrorCode::InvalidRequest, failure.to_string()),
        WorkflowError::TooLarge { .. } => (ErrorCode::FileTierExceeded, failure.to_string()),
    };
    refuse(code, message)
}

fn resolve_workspace(
    state: &AppState,
    id: &codedon_model::WorkspaceId,
) -> Result<Workspace, Response> {
    state.core.workspace(id).map_err(error::core_error)
}

fn require_trust(workspace: &Workspace) -> Result<(), Response> {
    if workspace.trusted {
        return Ok(());
    }
    Err(refuse(
        ErrorCode::WorkspaceNotTrusted,
        format!(
            "workspace {} is not trusted; writing its agent configuration is refused until it is",
            workspace.id
        ),
    ))
}

fn root_path(workspace: &Workspace) -> PathBuf {
    PathBuf::from(workspace.root.path.as_str())
}

async fn audit(state: &AppState, kind: &str, detail: serde_json::Value) {
    let Some(writer) = state.writer.as_ref() else {
        return;
    };
    let Some(at) = crate::http::registry::now_timestamp().ok() else {
        return;
    };
    let record = codedon_storage::AuditRecord {
        at,
        kind: kind.to_string(),
        detail: Some(detail),
        session_id: None,
    };
    if let Err(failure) = writer
        .execute(codedon_storage::Write::AppendAudit(record))
        .await
    {
        tracing::warn!(kind, code = failure.code(), "agents.audit_write_failed");
    }
}

// ── presets ─────────────────────────────────────────────────────────────────────────────────

fn preset_view(
    preset: workflow::Preset,
    detection: Option<&CliDetection>,
    workspace_root: Option<&Path>,
) -> AgentPresetView {
    let (detected, path, version, version_timeout) =
        detection.map_or((false, None, None, false), |row| {
            (
                row.detected,
                row.path.clone(),
                row.version.clone(),
                row.version_timeout,
            )
        });
    // The project MCP file a launch may point at. "Wired" means the file exists, parses and carries
    // the `codedon` entry the config writer produced — exactly the case the documented launch flag
    // is for. An unparseable or foreign file is reported as not wired, never silently injected.
    let mcp_config_file = preset.mcp.file.clone();
    let project_config = workspace_root
        .zip(mcp_config_file.as_deref())
        .map(|(root, relative)| root.join(relative));
    let mcp_wired = project_config.as_deref().is_some_and(project_mcp_wired);
    let mut launch_argv = workflow::launch_with_mcp(
        &preset.id,
        if mcp_wired {
            project_config.as_deref()
        } else {
            None
        },
    )
    .unwrap_or_default();
    if let Some(resolved) = detection.and_then(|row| row.path.clone())
        && let Some(first) = launch_argv.first_mut()
    {
        // The panel runs the resolved absolute shim when detection found one (the argv stays exact).
        *first = resolved;
    }
    AgentPresetView {
        id: preset.id,
        name: preset.name,
        program: preset.program,
        detected,
        path,
        version,
        version_timeout,
        args_default: preset.args_default,
        docs: preset.docs,
        tui: preset.tui,
        mcp: AgentPresetMcpView {
            supported: preset.mcp.supported,
            kind: preset.mcp.kind,
            scope: preset.mcp.scope,
            file: preset.mcp.file,
            global_file: preset.mcp.global_file,
            launch_args: preset.mcp.launch_args,
            note: preset.mcp.note,
        },
        resume: AgentPresetResumeView {
            mode: preset.resume.mode,
            argv: preset.resume.argv,
            reason: preset.resume.reason,
        },
        launch_argv,
        mcp_config_file,
        mcp_wired,
    }
}

/// True when `path` is a bounded, parseable MCP config whose `mcpServers` object has `codedon`.
fn project_mcp_wired(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if metadata.len() > 128 * 1024 {
        return false;
    }
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    let Ok(json) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return false;
    };
    json.get("mcpServers")
        .and_then(serde_json::Value::as_object)
        .is_some_and(|servers| servers.contains_key("codedon"))
}

fn probe_presets() -> BTreeMap<String, CliDetection> {
    workflow::presets()
        .into_iter()
        .filter(|preset| preset.id != "custom")
        .map(|preset| {
            let detection = detect_cli(
                &preset.id,
                &preset.program,
                codedon_agents::adapters::PROBE_TIMEOUT,
            );
            (preset.id, detection)
        })
        .collect()
}

/// The bounded preset-detection cache: **one** snapshot with a TTL, so a launcher open does not
/// spawn a `--version` per CLI every time. It is bounded by construction (one entry, a fixed row
/// set) and the `refresh` query bypasses it without discarding the previous snapshot: if that
/// bypass probe fails, the honest answer is the stale rows plus the failure, not fabricated ones.
#[derive(Debug, Default)]
pub struct PresetCache {
    snapshot: Mutex<Option<(Instant, BTreeMap<String, CliDetection>)>>,
}

impl PresetCache {
    /// An empty cache.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The cached rows and their age in milliseconds.
    fn cached(&self) -> Option<(BTreeMap<String, CliDetection>, u64)> {
        let guard = self
            .snapshot
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        guard.as_ref().map(|(at, rows)| {
            let age = u64::try_from(at.elapsed().as_millis()).unwrap_or(u64::MAX);
            (rows.clone(), age)
        })
    }

    fn store(&self, rows: BTreeMap<String, CliDetection>) {
        let mut guard = self
            .snapshot
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        *guard = Some((Instant::now(), rows));
    }

    /// Drop the snapshot (an explicit operator/test reset; the HTTP `refresh` query only bypasses).
    pub fn clear(&self) {
        let mut guard = self
            .snapshot
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        *guard = None;
    }
}

fn cache_ttl_ms() -> u64 {
    u64::try_from(PRESET_CACHE_TTL.as_millis()).unwrap_or(u64::MAX)
}

async fn detect_presets(
    state: &AppState,
    force: bool,
) -> Result<(BTreeMap<String, CliDetection>, AgentPresetDetectionView), String> {
    let cached = state.preset_cache.cached();
    if !force
        && let Some((rows, age)) = cached.clone()
        && age < cache_ttl_ms()
    {
        return Ok((
            rows,
            AgentPresetDetectionView {
                cached: true,
                age_ms: Some(age),
                ttl_ms: cache_ttl_ms(),
                stale: false,
                error: None,
            },
        ));
    }
    match tokio::task::spawn_blocking(probe_presets).await {
        Ok(rows) => {
            state.preset_cache.store(rows.clone());
            Ok((
                rows,
                AgentPresetDetectionView {
                    cached: false,
                    age_ms: Some(0),
                    ttl_ms: cache_ttl_ms(),
                    stale: false,
                    error: None,
                },
            ))
        }
        Err(join_error) => {
            let error = format!("the preset detection probe failed: {join_error}");
            match cached {
                Some((rows, age)) => Ok((
                    rows,
                    AgentPresetDetectionView {
                        cached: true,
                        age_ms: Some(age),
                        ttl_ms: cache_ttl_ms(),
                        stale: true,
                        error: Some(error),
                    },
                )),
                None => Err(error),
            }
        }
    }
}

/// `GET /v1/agents/presets`.
///
/// Detection plays over the bounded cache above; the row's `launch_argv` is the exact argv the
/// launcher runs, including the one documented `--mcp-config <abs>` injection (Claude Code only)
/// when the project `.mcp.json` is actually wired. Nothing is launched here.
pub async fn presets(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<AgentPresetsQuery>,
) -> Response {
    let workspace_root = match &query.workspace {
        Some(id) => match resolve_workspace(&state, id) {
            Ok(workspace) => Some(root_path(&workspace)),
            Err(response) => return response,
        },
        None => None,
    };
    let (detections, detection) = match detect_presets(&state, query.refresh).await {
        Ok(answer) => answer,
        Err(error) => return refuse(ErrorCode::Internal, error),
    };
    let presets = workflow::presets()
        .into_iter()
        .map(|preset| {
            let detection = detections.get(&preset.id);
            preset_view(preset, detection, workspace_root.as_deref())
        })
        .collect::<Vec<_>>();
    error::json_response(StatusCode::OK, &AgentPresetsResponse { presets, detection })
}

// ── MCP wiring ──────────────────────────────────────────────────────────────────────────────

/// The MCP server command: the engine's own stdio binary plus the env it needs to reach this run.
///
/// The token itself is never rendered: only the **token file path** (`<data>/engine.token`) that
/// the shell writes with owner-only permissions. A client that cannot read it simply fails closed.
fn mcp_server(state: &AppState) -> AgentMcpServerView {
    let (program, source) = crate::http::mcp::resolved_stdio_command().map_or_else(
        || ("codedon-mcp".to_string(), "path".to_string()),
        |resolved| {
            let sibling = std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_path_buf));
            let installed = resolved
                .parent()
                .is_some_and(|parent| sibling.as_deref() == Some(parent));
            (
                resolved.display().to_string(),
                if installed {
                    "installed".to_string()
                } else {
                    "path".to_string()
                },
            )
        },
    );
    let token_file = state
        .data_dir
        .join_component(crate::TOKEN_FILE_NAME)
        .map(|path| path.as_str().to_string())
        .unwrap_or_else(|_| "<data>/engine.token".to_string());
    let mut env = BTreeMap::new();
    env.insert(
        "CODEDON_ENGINE_URL".to_string(),
        format!("http://127.0.0.1:{}", state.port),
    );
    env.insert("CODEDON_ENGINE_TOKEN_FILE".to_string(), token_file);
    AgentMcpServerView {
        program,
        args: Vec::new(),
        env,
        source,
    }
}

/// `GET /v1/agents/mcp`.
pub async fn mcp(State(state): State<Arc<AppState>>) -> Response {
    let server = mcp_server(&state);
    let mcp = McpServer {
        program: server.program.clone(),
        args: server.args.clone(),
        env: server.env.clone(),
    };
    let snippets = workflow::mcp_snippets(&mcp)
        .into_iter()
        .map(|snippet| AgentMcpSnippetView {
            preset: snippet.preset,
            format: snippet.format,
            scope: snippet.scope,
            path: snippet.path,
            content: snippet.content,
            written: snippet.written,
        })
        .collect();
    error::json_response(StatusCode::OK, &AgentMcpResponse { server, snippets })
}

// ── the config writer ───────────────────────────────────────────────────────────────────────

fn utc_backup_stamp(now: Timestamp) -> String {
    // RFC 3339 `2026-12-02T12:00:00.000Z` → the reference product's `20261202T120000Z`.
    let text = now.format();
    let digits: String = text
        .chars()
        .filter(|character| character.is_ascii_digit())
        .collect();
    if digits.len() >= 14 {
        format!("{}T{}Z", &digits[0..8], &digits[8..14])
    } else {
        digits
    }
}

/// `POST /v1/agents/config` — the project-scope MCP writer.
///
/// Every refusal is typed and the file is never replaced silently: an existing file needs
/// `overwrite:true`, its bytes become `.bak-<UTC stamp>`, and its other servers/top-level keys are
/// preserved. Global-only CLIs (Codex) and scopeless presets (aider/omp/custom) return the snippet
/// with `written:false`; a `scope:"global"` request is refused the same way by returning the
/// snippet — the engine never writes a home-directory config.
pub async fn config(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<AgentConfigRequest>,
) -> Response {
    let workspace = match resolve_workspace(&state, &request.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    let snippet = mcp_server(&state);
    let mcp = McpServer {
        program: snippet.program.clone(),
        args: snippet.args.clone(),
        env: snippet.env.clone(),
    };
    let Some(preset) = workflow::preset_by_id(&request.preset) else {
        return refuse(
            ErrorCode::InvalidRequest,
            format!("no preset `{}` in the terminal catalogue", request.preset),
        );
    };
    // A snippet-only read, a global scope, a global-only CLI or a preset without any config all
    // answer the same honest way: here is the content, nothing was written.
    let scope = request.scope.as_str();
    let snippet_only = request.confirm == "snippet" || scope == "global";
    let global_only = preset.mcp.file.is_none();
    if snippet_only || global_only || !preset.mcp.supported {
        let content = if preset.mcp.kind == "toml" {
            workflow::render_codex_toml(&mcp)
        } else {
            workflow::render_json_mcp_servers(&mcp)
        };
        let note = preset.mcp.note.clone().or_else(|| {
            if !preset.mcp.supported {
                Some(
                    "this CLI has no MCP client; the generic snippet is all codedon can offer"
                        .to_string(),
                )
            } else {
                Some("user-level configuration is shown as a snippet and never written".to_string())
            }
        });
        return error::json_response(
            StatusCode::OK,
            &AgentConfigResponse {
                preset: preset.id,
                scope: "snippet".to_string(),
                written: false,
                path: preset.mcp.global_file.clone(),
                backup: None,
                merged: false,
                unchanged: false,
                content,
                format: if preset.mcp.kind == "toml" {
                    "toml".to_string()
                } else {
                    "json".to_string()
                },
                note,
            },
        );
    }
    if scope != "project" {
        return refuse(
            ErrorCode::InvalidRequest,
            format!(
                "`scope` must be `project` (got `{scope}`); global configuration is never written"
            ),
        );
    }
    if request.confirm != "write" {
        return refuse(
            ErrorCode::InvalidRequest,
            "`confirm` must be `write` to write a config file (use `snippet` to render only)",
        );
    }
    if let Err(response) = require_trust(&workspace) {
        return response;
    }
    let Some(file) = preset.mcp.file.clone() else {
        return refuse(
            ErrorCode::InvalidRequest,
            format!("`{}` has no project-scope configuration file", preset.id),
        );
    };
    if let Err(failure) = workflow::check_target(&file) {
        return workflow_refused(failure);
    }
    let root = root_path(&workspace);
    let target = root.join(&file);
    let existing = match tokio::fs::read_to_string(&target).await {
        Ok(text) => Some(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return refuse(
                ErrorCode::Internal,
                format!(
                    "cannot read the existing config {}: {error}",
                    target.display()
                ),
            );
        }
    };
    if existing.is_some() && !request.overwrite {
        return refuse(
            ErrorCode::InvalidRequest,
            format!(
                "{} exists; pass overwrite:true to replace it (a .bak copy is kept)",
                target.display()
            ),
        );
    }
    let merged = match workflow::merge_project_config(&preset.id, existing.as_deref(), &mcp) {
        Ok(merged) => merged,
        Err(failure) => return workflow_refused(failure),
    };
    if let Some(parent) = target.parent()
        && let Err(error) = tokio::fs::create_dir_all(parent).await
    {
        return refuse(
            ErrorCode::Internal,
            format!("cannot create {}: {error}", parent.display()),
        );
    }
    let now = crate::http::registry::now_timestamp().unwrap_or(Timestamp::EPOCH);
    let backup_path = existing
        .as_ref()
        .map(|_| target.with_file_name(workflow::backup_name(&file, &utc_backup_stamp(now))));
    if let (Some(bytes), Some(backup)) = (existing.as_ref(), backup_path.as_ref())
        && let Err(error) = tokio::fs::write(backup, bytes.as_bytes()).await
    {
        return refuse(
            ErrorCode::Internal,
            format!("cannot write the backup {}: {error}", backup.display()),
        );
    }
    let temp = target.with_file_name(format!(
        "{}.tmp-{}",
        target
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("config"),
        std::process::id()
    ));
    let write = async {
        tokio::fs::write(&temp, merged.content.as_bytes()).await?;
        tokio::fs::rename(&temp, &target).await
    }
    .await;
    if let Err(error) = write {
        let _ = tokio::fs::remove_file(&temp).await;
        return refuse(
            ErrorCode::Internal,
            format!("cannot write {}: {error}", target.display()),
        );
    }
    audit(
        &state,
        "agent.config",
        json!({
            "preset": preset.id,
            "path": target.to_string_lossy(),
            "scope": "project",
            "backup": backup_path.as_ref().map(|path| path.to_string_lossy().to_string()),
            "merged": merged.merged,
        }),
    )
    .await;
    error::json_response(
        StatusCode::OK,
        &AgentConfigResponse {
            preset: preset.id,
            scope: "project".to_string(),
            written: true,
            path: Some(target.to_string_lossy().to_string()),
            backup: backup_path.map(|path| path.to_string_lossy().to_string()),
            merged: merged.merged,
            unchanged: merged.unchanged,
            content: merged.content,
            format: "json".to_string(),
            note: None,
        },
    )
}

// ── review ──────────────────────────────────────────────────────────────────────────────────

fn git_refused(failure: codedon_core::git::GitError) -> Response {
    let code = match failure.kind() {
        GitErrorKind::Unavailable => ErrorCode::GitUnavailable,
        GitErrorKind::NotRepository => ErrorCode::GitNotRepository,
        GitErrorKind::ProtectedPath => ErrorCode::GitProtectedPath,
        GitErrorKind::SecretPath => ErrorCode::FileSecretRefused,
        GitErrorKind::PathNotFound => ErrorCode::FileNotFound,
        GitErrorKind::InvalidPath => ErrorCode::InvalidPath,
        _ => ErrorCode::GitError,
    };
    refuse(code, failure.message().to_string())
}

fn status_name(status: GitFileStatus) -> String {
    match status {
        GitFileStatus::Added => "added",
        GitFileStatus::Modified => "modified",
        GitFileStatus::Deleted => "deleted",
        GitFileStatus::Renamed => "renamed",
        GitFileStatus::Copied => "copied",
        GitFileStatus::TypeChanged => "type_changed",
        GitFileStatus::Unmerged => "unmerged",
        GitFileStatus::Untracked => "untracked",
        GitFileStatus::Ignored => "ignored",
        GitFileStatus::Unknown => "unknown",
    }
    .to_string()
}

fn root_relative(path: &RepoPath) -> Option<RootRelativePath> {
    RootRelativePath::parse(path.as_str()).ok()
}

/// `GET /v1/agents/review` — the change banner's snapshot.
///
/// The reference product's shape: branch, changed/staged counts, insertions/deletions, one row per
/// changed path with the ACP attribution heuristic. It is a **Git snapshot**, not a per-session
/// diff: it says "what changed in the workspace", never "what this agent did". Row cap 200.
pub async fn review(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<AgentReviewQuery>,
) -> Response {
    let workspace = match resolve_workspace(&state, &query.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    let workspace_id = workspace.id.clone();
    let root = root_path(&workspace);
    let service = state.agents.service().clone();
    let root_for_work = root.clone();
    let work = move || {
        let repo = GitRepo::open(&root_for_work)?;
        let status = repo.status()?;
        let mut rows = Vec::new();
        let mut insertions: u64 = 0;
        let mut deletions: u64 = 0;
        let total_rows = u64::try_from(status.files.len()).unwrap_or(u64::MAX);
        let mut truncated = false;
        for row in status.files.iter().take(REVIEW_ROW_CAP) {
            let (added, removed) = repo
                .diff(&row.path, row.staged, Some(0))
                .map(|diff| {
                    let mut added = 0u64;
                    let mut removed = 0u64;
                    for hunk in &diff.hunks {
                        for line in &hunk.lines {
                            match line.kind {
                                codedon_core::git::HunkLineKind::Added => added += 1,
                                codedon_core::git::HunkLineKind::Removed => removed += 1,
                                codedon_core::git::HunkLineKind::Context => {}
                            }
                        }
                    }
                    (added, removed)
                })
                .unwrap_or((0, 0));
            insertions += added;
            deletions += removed;
            let Some(path) = root_relative(&row.path) else {
                continue;
            };
            let old_path = row.old_path.as_ref().and_then(root_relative);
            rows.push((
                AgentReviewRowView {
                    path,
                    old_path,
                    status: status_name(row.status),
                    staged: row.staged,
                    added,
                    removed,
                    agent_session: None,
                    agent_session_confidence: None,
                    agent_session_source: None,
                },
                row.path.clone(),
            ));
        }
        if status.files.len() > REVIEW_ROW_CAP {
            truncated = true;
        }
        Ok::<_, codedon_core::git::GitError>((
            status, rows, insertions, deletions, total_rows, truncated,
        ))
    };
    let outcome = tokio::task::spawn_blocking(work).await;
    let (status, rows, insertions, deletions, total_rows, truncated) = match outcome {
        Ok(Ok(value)) => value,
        Ok(Err(failure)) => return git_refused(failure),
        Err(join_error) => {
            return refuse(
                ErrorCode::Internal,
                format!("the review worker panicked: {join_error}"),
            );
        }
    };
    // Attribution: one heuristic lookup per row, against the live service's map.
    let mut attributed = Vec::with_capacity(rows.len());
    for (mut row, repo_path) in rows {
        let absolute = root.join(repo_path.as_str());
        if let Some(record) = service.attribution_for(&absolute).await {
            row.agent_session = Some(record.session);
            row.agent_session_confidence = Some(record.confidence.to_string());
            row.agent_session_source = Some(record.source.to_string());
        }
        attributed.push(row);
    }
    let check_hint = if root.join("Cargo.toml").is_file() {
        Some("cargo check".to_string())
    } else {
        None
    };
    let generated_at = crate::http::registry::now_timestamp().unwrap_or(state.started_at);
    error::json_response(
        StatusCode::OK,
        &AgentReviewResponse {
            workspace: workspace_id,
            summary: AgentReviewSummaryView {
                branch: status.branch.clone(),
                total: total_rows,
                staged: u64::from(status.summary.staged),
                unstaged: u64::from(status.summary.changed.saturating_sub(status.summary.staged)),
                insertions,
                deletions,
                check_hint,
            },
            rows: attributed,
            total_rows,
            truncated,
            attribution_note: REVIEW_ATTRIBUTION_NOTE.to_string(),
            generated_at: generated_at.format(),
        },
    )
}

/// `GET /v1/agents/review/hunks` — the same rows and hunk ids as `/v1/git/hunks`, with attribution.
pub async fn review_hunks(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<GitHunksQuery>,
) -> Response {
    crate::http::git::hunks(State(state), ApiQuery(query)).await
}

/// `POST /v1/agents/review/hunks` — accept (`stage`) or revert (`discard`) exactly one hunk.
///
/// The mapping is the review loop's vocabulary: the reference product's `accept` was
/// `git apply --cached` (stage) and `revert` was `git apply -R` (discard). `unstage` is not a
/// review decision and is refused before any git process starts.
pub async fn decide_review_hunk(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<GitHunkDecisionRequest>,
) -> Response {
    if request.decision == GitHunkDecisionView::Unstage {
        return refuse(
            ErrorCode::InvalidRequest,
            "a review hunk decision is `stage` (accept) or `discard` (revert); `unstage` is not a review action",
        );
    }
    crate::http::git::decide_hunk(State(state), ApiJson(request)).await
}

// ── adapters ────────────────────────────────────────────────────────────────────────────────

fn resolve_on_path(program: &str) -> Option<PathBuf> {
    if Path::new(program).is_absolute() {
        return Path::new(program).is_file().then(|| PathBuf::from(program));
    }
    let path = std::env::var_os("PATH")?;
    let extensions: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD;.PS1".to_string())
            .split(';')
            .map(|extension| extension.to_ascii_lowercase())
            .collect()
    } else {
        vec![String::new()]
    };
    for directory in std::env::split_paths(&path) {
        let base = directory.join(program);
        if base.is_file() {
            return Some(base);
        }
        if cfg!(windows) {
            for extension in &extensions {
                let candidate = directory.join(format!("{program}{extension}"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn npm_program() -> Option<String> {
    if let Ok(override_program) = std::env::var(NPM_ENV)
        && !override_program.trim().is_empty()
    {
        return Some(override_program);
    }
    resolve_on_path(if cfg!(windows) { "npm.cmd" } else { "npm" })
        .or_else(|| resolve_on_path("npm"))
        .map(|path| path.display().to_string())
}

fn probe_binary_version(bin: &Path) -> Option<String> {
    let mut command = std::process::Command::new(bin);
    command
        .arg("--version")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .stdin(std::process::Stdio::null());
    codedon_core::process::hide_console(&mut command);
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() { None } else { Some(text) }
}

fn install_dir(workspace: &Workspace) -> PathBuf {
    root_path(workspace).join(ACP_INSTALL_DIR)
}

/// `GET /v1/agents/adapters`.
pub async fn adapters(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<AgentAdaptersQuery>,
) -> Response {
    let workspace = match &query.workspace {
        Some(id) => match resolve_workspace(&state, id) {
            Ok(workspace) => Some(workspace),
            Err(response) => return response,
        },
        None => None,
    };
    let prefix = workspace.as_ref().map(install_dir);
    let rows = workflow::adapter_pins()
        .into_iter()
        .map(|pin| {
            let installed_bin = prefix
                .as_ref()
                .map(|prefix| workflow::install_bin(prefix, &pin))
                .filter(|path| path.is_file());
            let on_path = resolve_on_path(&pin.bin);
            let path = installed_bin.clone().or(on_path);
            let version = path.as_ref().and_then(|path| probe_binary_version(path));
            AgentAdapterView {
                id: pin.id,
                name: pin.name,
                package: pin.package,
                pin: pin.pin,
                installed: path.is_some(),
                path: path.map(|path| path.display().to_string()),
                version,
                install_hint: pin.install_hint,
                docs: pin.docs,
            }
        })
        .collect();
    error::json_response(
        StatusCode::OK,
        &AgentAdaptersResponse {
            adapters: rows,
            npm: npm_program().is_some(),
            install_dir: prefix
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| format!("<workspace>/{ACP_INSTALL_DIR}")),
            note: "the adapter is the agent vendor's package and runs with your privileges; codedon only writes its files and probes its binary".to_string(),
        },
    )
}

/// `POST /v1/agents/adapters/install` — validate the pinned argv, then run it as a durable job.
///
/// The request no longer holds the npm run: the pinned argv is submitted to the B3 job runner as a
/// `adapter_install` command job (120 s class timeout), so its stdout/stderr is the job log, it can
/// be cancelled through `/v1/jobs/{id}/cancel`, retried through `/v1/jobs/{id}/retry`, and a crash
/// mid-install settles as `interrupted` rather than disappearing. The cheap preflight refusals
/// (unknown pin, already installed, npm missing) stay synchronous because no work has started yet.
pub async fn install_adapter(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<AgentInstallRequest>,
) -> Response {
    let workspace = match resolve_workspace(&state, &request.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    if let Err(response) = require_trust(&workspace) {
        return response;
    }
    let Some(pin) = workflow::adapter_by_id(&request.adapter) else {
        return refuse(
            ErrorCode::AgentUnknownAdapter,
            format!("`{}` is not a pinned adapter", request.adapter),
        );
    };
    if let Err(refusal) = state.egress.check("agent.install", Some(pin.name.as_str())) {
        return refuse(ErrorCode::OfflineMode, refusal.message);
    }
    let prefix = install_dir(&workspace);
    let bin = workflow::install_bin(&prefix, &pin);
    if bin.is_file() {
        return refuse(
            ErrorCode::AgentAdapterReady,
            format!(
                "{} is already installed at {}; remove it to reinstall",
                pin.name,
                bin.display()
            ),
        );
    }
    let Some(npm) = npm_program() else {
        return refuse(
            ErrorCode::AgentNpmMissing,
            format!(
                "npm was not found on PATH; install it and retry, or run `{}` yourself",
                pin.install_hint
            ),
        );
    };
    let argv = workflow::install_argv(&npm, &prefix, &pin);
    let job_spec = JobSpec {
        workspace: Some(request.workspace.clone()),
        kind: "adapter_install".to_string(),
        label: Some(format!("install {}", pin.id)),
        argv: argv.clone(),
        cwd: root_path(&workspace),
        cwd_label: format!("workspace:{}", workspace.id),
        env: BTreeMap::new(),
        timeout: INSTALL_TIMEOUT,
        retried_from: None,
    };
    let submitted = match state.b3.jobs.submit(&job_spec).await {
        Ok(row) => row,
        Err(code) => {
            return refuse(
                code,
                format!("the adapter install job was not accepted: {code:?}"),
            );
        }
    };
    let job = match state.b3.jobs.get(&submitted.id) {
        Ok(job) => job,
        Err(code) => return refuse(code, "the accepted install job could not be read back"),
    };
    // The ACP registry's detection cache is invalidated when this job settles; a retry is a new job
    // and the file-based `GET /v1/agents/adapters` probe needs no cache to see the binary.
    let watcher = Arc::clone(&state);
    let job_id = submitted.id.clone();
    let audit_adapter = pin.id.clone();
    let audit_pin = pin.pin.clone();
    let audit_prefix = prefix.display().to_string();
    tokio::spawn(async move {
        let settled = watcher
            .b3
            .jobs
            .wait_for(&job_id, INSTALL_TIMEOUT + Duration::from_secs(30))
            .await;
        if let Some(row) = settled {
            let installed = row.phase == JobPhase::Succeeded;
            if installed {
                let _ = watcher.agents.service().harnesses(true);
            }
            audit(
                &watcher,
                "agent.adapter.install",
                json!({
                    "adapter": audit_adapter,
                    "pin": audit_pin,
                    "prefix": audit_prefix,
                    "job": row.id.as_str(),
                    "phase": row.phase.as_str(),
                    "exit_code": row.exit_code,
                    "timed_out": row.result.as_ref().and_then(|result| result.get("timed_out")).cloned(),
                    "interrupted": row.result.as_ref().and_then(|result| result.get("interrupted")).cloned(),
                }),
            )
            .await;
        }
    });
    error::json_response(
        StatusCode::ACCEPTED,
        &AgentInstallResponse {
            adapter: pin.id,
            job,
            command: argv,
            install_dir: prefix.display().to_string(),
            npm: true,
            note: "the adapter is the agent vendor's package and runs with your privileges; the durable job's log is its stdout/stderr and the cancellation/retry routes are the job ones".to_string(),
        },
    )
}

// ── history and resume ─────────────────────────────────────────────────────────────────────

fn history_row(entry: &AgentHistoryEntry, live: bool) -> AgentHistoryRowView {
    AgentHistoryRowView {
        session: entry.id.clone(),
        workspace: entry.workspace.clone(),
        harness: entry.harness.clone(),
        adapter: entry.adapter.clone(),
        policy: entry.policy.clone(),
        root: entry.root.clone(),
        state: entry.state.clone(),
        created_at: entry.created_at.clone(),
        updated_at: entry.updated_at.clone(),
        exit_code: entry.exit_code,
        turns: entry.turns,
        last_stop: entry.last_stop.clone(),
        acp_session: entry.acp_session.clone(),
        live,
        resumable: !live && entry.acp_session.is_some(),
    }
}

/// `GET /v1/agents/history`.
pub async fn history(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<AgentHistoryQuery>,
) -> Response {
    let limit = usize::try_from(query.limit.clamp(1, 200)).unwrap_or(50);
    let persisted = state.agents.history().await;
    let live_views = state.agents.service().list().await;
    let live_ids: std::collections::BTreeSet<String> =
        live_views.iter().map(|view| view.id.clone()).collect();
    let mut rows: Vec<AgentHistoryRowView> = persisted
        .iter()
        .filter(|entry| {
            query
                .workspace
                .as_ref()
                .is_none_or(|workspace| entry.workspace.as_deref() == Some(workspace.as_str()))
        })
        .map(|entry| history_row(entry, live_ids.contains(&entry.id)))
        .collect();
    // A session started in this process may not have reached the sidecar yet; the live rows are
    // authoritative and are merged in without duplicating a persisted row.
    for view in &live_views {
        if rows.iter().any(|row| row.session == view.id) {
            continue;
        }
        if let Some(workspace) = query.workspace.as_ref()
            && view.workspace.as_deref() != Some(workspace.as_str())
        {
            continue;
        }
        rows.push(AgentHistoryRowView {
            session: view.id.clone(),
            workspace: view.workspace.clone(),
            harness: view.harness.clone(),
            adapter: view.adapter.clone(),
            policy: view.policy.as_str().to_string(),
            root: view.root.clone(),
            state: view.state.as_str().to_string(),
            created_at: view.created_at.clone(),
            updated_at: view.updated_at.clone(),
            exit_code: view.exit_code,
            turns: 0,
            last_stop: None,
            acp_session: view.acp_session.clone(),
            live: true,
            resumable: false,
        });
    }
    rows.sort_by(|left, right| right.created_at.cmp(&left.created_at));
    rows.truncate(limit);
    let live = u64::try_from(rows.iter().filter(|row| row.live).count()).unwrap_or(0);
    error::json_response(StatusCode::OK, &AgentHistoryResponse { rows, live })
}

/// `GET /v1/agents/sessions/{id}/history` — the persisted transcript, bounded.
pub async fn session_history(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let live = state.agents.service().get(&id).await.is_ok();
    let persisted = state.agents.history().await;
    let known = persisted.iter().any(|entry| entry.id == id);
    if !live && !known {
        return refuse(
            ErrorCode::AgentSessionNotFound,
            format!("no session `{id}` is live or persisted in the history"),
        );
    }
    let (events, truncated) = state.agents.history_events(&id, HISTORY_EVENT_CAP).await;
    let rows = events
        .into_iter()
        .map(|row| codedon_api::AgentEventView {
            seq: row.seq,
            ts: row.ts,
            kind: row.kind,
            payload: row.payload,
        })
        .collect();
    error::json_response(
        StatusCode::OK,
        &AgentSessionHistoryResponse {
            session: id,
            events: rows,
            truncated,
            live,
        },
    )
}

/// `POST /v1/agents/sessions/{id}/resume` — a `session/load`/`session/resume` start.
///
/// The engine never persists prompt text (turn rows keep a digest only), so `replay` is refused
/// with the same honest `agent_load_unsupported` the start route uses. A live session is refused
/// (`agent_session_active`): resume starts a **fresh** engine session against the adapter's
/// persisted conversation and never restarts one silently.
pub async fn resume_session(
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    ApiJson(request): ApiJson<AgentHistoryResumeRequest>,
) -> Response {
    if state.agents.service().get(&id).await.is_ok() {
        return refuse(
            ErrorCode::AgentSessionActive,
            format!("session `{id}` is live; resume applies to a persisted session"),
        );
    }
    let persisted = state.agents.history().await;
    let Some(entry) = persisted.into_iter().find(|entry| entry.id == id) else {
        return refuse(
            ErrorCode::AgentSessionNotFound,
            format!("no persisted session `{id}` in the history"),
        );
    };
    let mode = match request.mode.as_str() {
        "load" => AgentResumeMode::Load,
        "resume" => AgentResumeMode::Resume,
        "replay" => {
            return refuse(
                ErrorCode::AgentLoadUnsupported,
                "replay needs the recorded prompt texts, which the engine never persists (turn rows store a SHA-256 only); use mode `load` or `resume`",
            );
        }
        other => {
            return refuse(
                ErrorCode::InvalidRequest,
                format!("`mode` must be `load` or `resume` (got `{other}`)"),
            );
        }
    };
    let Some(acp_session) = entry.acp_session.clone() else {
        return refuse(
            ErrorCode::AgentLoadUnsupported,
            format!(
                "session `{id}` never reported an adapter session id; there is nothing for the adapter to load"
            ),
        );
    };
    let Some(harness) = Some(entry.harness.clone()).filter(|harness| !harness.is_empty()) else {
        return refuse(
            ErrorCode::InvalidRequest,
            "the persisted row has no harness id; resume cannot rebuild the start request",
        );
    };
    let Some(workspace_text) = entry.workspace.clone() else {
        return refuse(
            ErrorCode::InvalidRequest,
            "the persisted row has no workspace; resume needs the owning workspace",
        );
    };
    let policy = AgentPolicy::parse(&entry.policy).unwrap_or(AgentPolicy::WorkspaceWrite);
    let request = AgentStartRequest {
        harness,
        workspace: workspace_text,
        policy,
        staged: request
            .staged
            .unwrap_or_else(|| entry.sandbox.starts_with("staged:")),
        resume: Some(AgentResumeRequest {
            mode,
            acp_session: Some(acp_session),
        }),
        model: None,
        reasoning_effort: None,
        isolation: None,
    };
    let minted = codedon_model::SessionId::mint().to_string();
    let prepared = match state.agents.prepare_start(&request, &minted).await {
        Ok(prepared) => prepared,
        Err(refusal) => return refuse(refusal.code, refusal.message),
    };
    let stage = prepared.stage.clone();
    match state.agents.service().start(prepared).await {
        Ok(view) => {
            let _ = state.core.bus().publish_payload(
                EventType::AgentStarted,
                view.workspace
                    .as_deref()
                    .and_then(|text| codedon_model::WorkspaceId::parse(text).ok()),
                json!({
                    "session": view.id,
                    "method": "session/resumed",
                    "summary": format!("resumed {}", view.harness),
                }),
            );
            error::json_response(
                StatusCode::OK,
                &AgentSessionResponse {
                    session: crate::agents::session_view(view),
                },
            )
        }
        Err(failure) => {
            if let Some(stage) = stage {
                let _ = tokio::task::spawn_blocking(move || {
                    let _ = codedon_agents::sandbox::discard_stage(&stage);
                })
                .await;
            }
            crate::http::agents::agent_error(failure)
        }
    }
}

// ── receipt bridge ─────────────────────────────────────────────────────────────────────────

/// `POST /v1/agents/receipt-draft` — a terminal session's facts as a draft (never verified).
pub async fn receipt_draft(
    State(state): State<Arc<AppState>>,
    ApiJson(request): ApiJson<AgentReceiptDraftRequest>,
) -> Response {
    let workspace = match resolve_workspace(&state, &request.workspace) {
        Ok(workspace) => workspace,
        Err(response) => return response,
    };
    let cwd = request
        .cwd
        .clone()
        .unwrap_or_else(|| workspace.root.path.as_str().to_string());
    if request.command.trim().is_empty() {
        return refuse(
            ErrorCode::InvalidRequest,
            "`command` is empty; a receipt draft names the command line it describes",
        );
    }
    let draft = workflow::receipt_draft(
        &request.command,
        &cwd,
        request.exit_code,
        request.output.as_bytes(),
        request.started_at.as_deref(),
        request.ended_at.as_deref(),
    );
    error::json_response(
        StatusCode::OK,
        &AgentReceiptDraftResponse {
            draft: AgentReceiptDraftView {
                status: draft.status,
                verified: draft.verified,
                command: draft.command,
                cwd: draft.cwd,
                exit_code: draft.exit_code,
                output_sha256: draft.output_sha256,
                output_bytes: draft.output_bytes,
                output_truncated: draft.output_truncated,
                started_at: draft.started_at,
                ended_at: draft.ended_at,
                note: draft.note,
            },
        },
    )
}

#[cfg(test)]
mod tests {
    use codedon_api::ROUTES;

    #[test]
    fn every_b88_route_is_in_the_contract_table() {
        for path in [
            super::AGENT_PRESETS_PATH,
            super::AGENT_MCP_PATH,
            super::AGENT_CONFIG_PATH,
            super::AGENT_REVIEW_PATH,
            super::AGENT_REVIEW_HUNKS_PATH,
            super::AGENT_ADAPTERS_PATH,
            super::AGENT_ADAPTER_INSTALL_PATH,
            super::AGENT_HISTORY_PATH,
            super::AGENT_SESSION_HISTORY_PATH,
            super::AGENT_SESSION_RESUME_PATH,
            super::AGENT_RECEIPT_DRAFT_PATH,
        ] {
            assert!(
                ROUTES.iter().any(|route| route.path == path),
                "{path} is not a contract route"
            );
        }
    }

    #[test]
    fn the_backup_stamp_matches_the_reference_shape() {
        let parsed = codedon_model::Timestamp::parse("2026-12-02T12:00:05.000Z").expect("ts");
        assert_eq!(super::utc_backup_stamp(parsed), "20261202T120005Z");
    }
}
