//! Phase B5's composition root: tasks, tools, convert, security scan and recipes.
//!
//! The pure pieces live below the engine — [`codedon_jobs::tasks`] (detection plans),
//! [`codedon_core::secrets`] (the content scan), `codedon-library`'s scaffold/vend, and
//! [`codedon_mcp_host`] (the fmtmcp/REA MCP clients). This module is the seam to the engine: it
//! resolves a `root` label through the core registry (**no client path ever reaches a child**),
//! submits every run through the B3 job runner (one spawn path), persists the small durable facts
//! (consent grants, last runs, recipe evidence) under the data dir, and publishes the two new
//! events.
//!
//! ## What is deliberately simple here
//!
//! * **One `codedon-mcp-host` connection per conversion**, not a long-lived sidecar session. A
//!   conversion is rare and a fresh child keeps the root arguments obvious (`--read-root` and
//!   `--write-root` are the conversion's own temp directory, never the user's tree). The
//!   long-lived-session alternative is recorded as an optimisation, not a missing capability.
//! * **The tool registry is detection, not installation**: Floorplan/Rust Anything/REA are read
//!   from the environment, a configured directory or `PATH`; nothing is bundled. A card that
//!   says `missing` is the honest answer.
//! * **Consent is a grant, not a prompt**: the mutating/network tier is stored per tool
//!   (`b5/consents.json`) and a run also needs `confirm:"call"`; the engine never asks a question
//!   in the middle of a job.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use codedon_api::{
    ConvertCapabilitiesResponse, ConvertDroppedView, ConvertFileRequest, ConvertFileTargetRequest,
    ConvertRequest, ConvertResponse, ConvertTargetView, ConvertToolResponse, ErrorCode, JobView,
    RecipeDetailResponse, RecipeListResponse, RecipeRunRequest, RecipeRunResponse, RecipeRunView,
    RecipeView, ScaffoldRequest, ScaffoldResponse, SecurityFindingView, SecurityScanResponse,
    SecuritySkippedView, TaskListResponse, TaskRunRequest, TaskStartResponse, TaskView,
    ToolActionView, ToolConsentRequest, ToolConsentResponse, ToolDocView, ToolRunRequest,
    ToolRunResponse, ToolRunView, ToolView, ToolsResponse, VendRequest, VendResponse,
};
use codedon_jobs::process;
use codedon_jobs::runner::JobSpec;
use codedon_jobs::tasks::{Detector, ProcessJustProbe, TaskDetection, TaskError, TaskPlan};
use codedon_mcp_host::fmt::{self, FmtSidecar, SidecarConfig};
use codedon_model::{
    EventType, JobPhase, ToolConsentEventPayload, ToolStatusEventPayload, Workspace, WorkspaceId,
};
// Phase B5 persistence (migration 0003): the consent grants, the last run per tool and the last
// evidence run per recipe are Tier-0 rows; `<data>/b5/state.json` is no longer written.
use codedon_storage::{
    ReadOnly, RecipeRunRecord, TaskRunRecord, ToolConsentRecord, ToolRunRecord, Write, WriteHandle,
};
use serde_json::{Value, json};
use tracing::debug;

use crate::b3::{JobService, now};

/// The detection cache lifetime (`GET /v1/tools` warm).
pub const TOOLS_CACHE: Duration = Duration::from_secs(30);
/// The per-action wall clock (task 30 min is the runner's; a tool action is 300 s, a build 20 min).
pub const TOOL_TIMEOUT: Duration = Duration::from_secs(300);
/// The Rust Anything build clock (the old 1,200 s).
pub const BUILD_TIMEOUT: Duration = Duration::from_secs(1_200);
/// The recipe run clock (the old 600 s).
pub const RECIPE_TIMEOUT: Duration = Duration::from_secs(600);
/// The README text a recipe detail returns.
pub const RECIPE_README_CAP: usize = 32 * 1024;

/// The durable facts this phase keeps under `<data>/b5/`.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct Persisted {
    /// Tool id → whether the mutating/network tier is granted.
    consents: BTreeMap<String, bool>,
    /// Tool id → its last run.
    last_runs: BTreeMap<String, PersistedRun>,
    /// Recipe id → its last evidence run.
    recipes: BTreeMap<String, PersistedRecipeRun>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct PersistedRun {
    job: String,
    action: String,
    started_at: String,
    finished_at: Option<String>,
    exit_code: Option<i32>,
    ok: bool,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct PersistedRecipeRun {
    job: String,
    recipe: String,
    exit_code: Option<i32>,
    duration_ms: Option<u64>,
    ran_at: String,
    allow_network: bool,
    evidence_path: Option<String>,
}

/// A cached detection snapshot.
struct DetectionCache {
    at: Instant,
    tools: Vec<ToolView>,
    environment: BTreeMap<String, String>,
}

/// The REA server the engine launched (pid + guard), stopped only if it is ours.
struct ReaProcess {
    url: Option<String>,
    process: Option<process::SpawnedJob>,
}

/// The phase B5 services.
pub struct B5Runtime {
    core: Arc<codedon_core::Core>,
    jobs: Arc<JobService>,
    /// The one storage writer (Tier-0 for consent/run/audit rows). `None` only in unit tests that
    /// construct a runtime without storage.
    writer: Option<WriteHandle>,
    detector: Detector,
    data_dir: PathBuf,
    state: Mutex<Persisted>,
    detection: Mutex<Option<DetectionCache>>,
    rea: Mutex<ReaProcess>,
    /// The library root when the library feature is compiled and a root is configured.
    #[cfg(feature = "library")]
    library: Option<Arc<codedon_library::Library>>,
}

impl std::fmt::Debug for B5Runtime {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("B5Runtime")
            .field("data_dir", &self.data_dir)
            .finish_non_exhaustive()
    }
}

impl B5Runtime {
    /// Build the services. `detector` is configurable so tests can inject a fake `just` probe.
    #[must_use]
    pub fn start(
        core: Arc<codedon_core::Core>,
        jobs: Arc<JobService>,
        writer: Option<WriteHandle>,
        #[cfg(feature = "library")] library: Option<Arc<codedon_library::Library>>,
    ) -> Arc<Self> {
        let data_dir = PathBuf::from(core.data_dir().as_str());
        let mut detector = Detector::new(Some(Box::new(ProcessJustProbe::new())));
        if !just_present() {
            detector = Detector::new(None);
        }
        // Migration 0003 is the store now; the loaded rows are the small in-memory view the
        // synchronous `with_state`/`recipe_view` paths read (the SQL rows remain the truth).
        let state = load_persisted(&data_dir);
        Arc::new(Self {
            core,
            jobs,
            writer,
            detector,
            data_dir,
            state: Mutex::new(state),
            detection: Mutex::new(None),
            rea: Mutex::new(ReaProcess {
                url: std::env::var("REA_MCP_URL").ok(),
                process: None,
            }),
            #[cfg(feature = "library")]
            library,
        })
    }

    /// Shut the launched REA server down (engine shutdown).
    pub fn shutdown(&self) {
        if let Ok(mut rea) = self.rea.lock()
            && let Some(mut child) = rea.process.take()
        {
            child.kill_tree();
        }
    }

    // ── roots ────────────────────────────────────────────────────────────────────────────

    /// Resolve a `root` label (`ws-…` or `workspace:ws-…`) through the core registry.
    fn workspace(&self, label: &str) -> Result<Workspace, ErrorCode> {
        let raw = label.strip_prefix("workspace:").unwrap_or(label);
        let id = WorkspaceId::parse(raw).map_err(|_| ErrorCode::InvalidRequest)?;
        self.core
            .workspace(&id)
            .map_err(|_| ErrorCode::WorkspaceNotFound)
    }

    fn workspace_path(workspace: &Workspace) -> PathBuf {
        PathBuf::from(workspace.root.path().as_str())
    }

    // ── tasks ────────────────────────────────────────────────────────────────────────────

    /// `GET /v1/tasks`: detection for one root.
    pub fn tasks(&self, root: &str, refresh: bool) -> Result<TaskListResponse, ErrorCode> {
        let workspace = self.workspace(root)?;
        let path = Self::workspace_path(&workspace);
        let detection = self.detector.detect(&path, refresh).map_err(task_error)?;
        Ok(task_response(&workspace, detection))
    }

    /// `POST /v1/tasks/run`: resolve a task id + argument values and submit it as a job.
    pub async fn run_task(
        self: &Arc<Self>,
        request: &TaskRunRequest,
    ) -> Result<TaskStartResponse, ErrorCode> {
        let workspace = self.workspace(&request.root)?;
        if !workspace.trusted {
            return Err(ErrorCode::WorkspaceNotTrusted);
        }
        let path = Self::workspace_path(&workspace);
        let resolved = self
            .detector
            .resolve(&path, &request.task_id, &request.args)
            .map_err(task_error)?;
        let root_label = format!("workspace:{}", workspace.id);
        let spec = JobSpec::task(
            Some(workspace.id.clone()),
            resolved.argv.clone(),
            resolved.cwd.clone(),
            root_label.clone(),
        )
        .with_label(resolved.task.label.clone());
        let row = self
            .jobs
            .submit(&spec)
            .await
            .map_err(|_| ErrorCode::Internal)?;
        let job = self.jobs.get(&row.id)?;
        // The task-run index and the `task.run` audit line are Tier-0: the same transaction that
        // records the run commits the audit kind (the job row itself is the argv truth).
        if let Some(writer) = &self.writer {
            writer
                .execute(Write::UpsertTaskRun(TaskRunRecord {
                    root_label: root_label.clone(),
                    task_id: request.task_id.clone(),
                    job_id: job.id.clone(),
                    created_at: now(),
                }))
                .await
                .map_err(|_| ErrorCode::Internal)?;
        }
        self.append_audit(
            "task.run",
            json!({
                "root": format!("workspace:{}", workspace.id),
                "task": request.task_id,
                "job": job.id,
                "args": request.args.len(),
            }),
        )
        .await?;
        Ok(TaskStartResponse {
            job,
            task: task_view(&resolved.task),
        })
    }

    // ── tools ───────────────────────────────────────────────────────────────────────────

    /// `GET /v1/tools`: the detection cards (30 s cache; `refresh` bypasses it).
    pub async fn tools(self: &Arc<Self>, refresh: bool) -> Result<ToolsResponse, ErrorCode> {
        if !refresh
            && let Ok(cache) = self.detection.lock()
            && let Some(cache) = cache.as_ref()
            && cache.at.elapsed() < TOOLS_CACHE
        {
            return Ok(ToolsResponse {
                tools: self.with_state(&cache.tools),
                generated_at: now().format(),
                cached: true,
                environment: cache.environment.clone(),
            });
        }
        let runtime = Arc::clone(self);
        let (tools, environment) = tokio::task::spawn_blocking(move || runtime.detect_tools())
            .await
            .map_err(|_| ErrorCode::Internal)?;
        if let Ok(mut cache) = self.detection.lock() {
            *cache = Some(DetectionCache {
                at: Instant::now(),
                tools: tools.clone(),
                environment: environment.clone(),
            });
        }
        self.publish_statuses(&tools);
        Ok(ToolsResponse {
            tools: self.with_state(&tools),
            generated_at: now().format(),
            cached: false,
            environment,
        })
    }

    /// `GET /v1/tools/{id}`: one card.
    pub async fn tool(self: &Arc<Self>, id: &str) -> Result<ToolView, ErrorCode> {
        let response = self.tools(false).await?;
        response
            .tools
            .into_iter()
            .find(|tool| tool.id == id)
            .ok_or(ErrorCode::ToolMissing)
    }

    /// `POST /v1/tools/consent`: grant or revoke the mutating/network tier.
    ///
    /// The grant is a **Tier-0** row (`tool_consents`) plus an audit line in the same transaction:
    /// a consent is a security decision, so it is durable before the response and survives a
    /// restart. The response and the `tool.consent` event are published only after the commit.
    pub async fn consent(
        &self,
        request: &ToolConsentRequest,
    ) -> Result<ToolConsentResponse, ErrorCode> {
        let granted = match request.action.as_str() {
            "grant" => true,
            "revoke" => false,
            _ => return Err(ErrorCode::InvalidRequest),
        };
        if !TOOL_IDS.contains(&request.tool.as_str()) {
            return Err(ErrorCode::ToolMissing);
        }
        {
            let mut state = self.state.lock().map_err(|_| ErrorCode::Internal)?;
            state.consents.insert(request.tool.clone(), granted);
        }
        let at = now();
        if let Some(writer) = &self.writer {
            writer
                .execute(Write::UpsertToolConsent(ToolConsentRecord {
                    tool: request.tool.clone(),
                    granted,
                    granted_at: at,
                    updated_at: at,
                }))
                .await
                .map_err(|_| ErrorCode::Internal)?;
            self.append_audit(
                "tool.consent",
                json!({"tool": request.tool, "granted": granted, "tier": "mutating"}),
            )
            .await?;
        }
        self.publish_consent(&request.tool, granted);
        Ok(ToolConsentResponse {
            tool: request.tool.clone(),
            granted,
            tier: "mutating".to_string(),
        })
    }

    fn consented(&self, tool: &str) -> bool {
        self.state
            .lock()
            .ok()
            .and_then(|state| state.consents.get(tool).copied())
            .unwrap_or(false)
    }

    /// `POST /v1/tools/{id}/run`: one typed action, always answered with a durable job.
    pub async fn run_tool(
        self: &Arc<Self>,
        id: &str,
        request: &ToolRunRequest,
    ) -> Result<ToolRunResponse, ErrorCode> {
        if !TOOL_IDS.contains(&id) {
            return Err(ErrorCode::ToolMissing);
        }
        let tier = action_tier(id, &request.action).ok_or(ErrorCode::ToolNotReady)?;
        if tier == Tier::Mutating {
            if !self.consented(id) {
                return Err(ErrorCode::ToolConsentRequired);
            }
            if request.confirm.as_deref() != Some("call") {
                return Err(ErrorCode::ConfirmationRequired);
            }
        }
        let response = match (id, request.action.as_str()) {
            ("floorplan", "map") => self.run_floorplan(request).await,
            ("rust-anything", "build") => self.run_rust_build(request).await,
            ("rust-anything", "analyze") => self.run_rust_analyze(request).await,
            ("rea", "install") => self.run_rea_install(request).await,
            ("rea", "launch") => self.run_rea_launch(request).await,
            ("rea", "stop") => self.run_rea_stop().await,
            ("rea", "connect") => self.run_rea_native(request, "connect").await,
            ("rea", "tools") => self.run_rea_native(request, "tools").await,
            ("rea", "call") => self.run_rea_native(request, "call").await,
            _ => Err(ErrorCode::ToolNotReady),
        }?;
        // Every action that answered with a durable job is recorded once here: the card's
        // last-run view, the Tier-0 `tool_runs` row and the action's audit line.
        self.record_run(&response.tool, &response.action, &response.job)
            .await;
        Ok(response)
    }

    fn tool_root(&self, request: &ToolRunRequest) -> Result<(Workspace, PathBuf), ErrorCode> {
        let root = request.root.as_deref().ok_or(ErrorCode::InvalidRequest)?;
        let workspace = self.workspace(root)?;
        let path = Self::workspace_path(&workspace);
        Ok((workspace, path))
    }

    #[allow(clippy::too_many_arguments)] // one action is one call; a struct would hide the argv
    async fn submit_action(
        self: &Arc<Self>,
        workspace: Option<WorkspaceId>,
        kind: &str,
        label: String,
        argv: Vec<String>,
        cwd: PathBuf,
        cwd_label: String,
        timeout: Duration,
        env: BTreeMap<String, String>,
        wait: bool,
    ) -> Result<ToolRunResponse, ErrorCode> {
        let spec = JobSpec::task(workspace, argv, cwd, cwd_label)
            .with_kind(kind)
            .with_label(label)
            .with_timeout(timeout)
            .with_env(env);
        let row = self
            .jobs
            .submit(&spec)
            .await
            .map_err(|_| ErrorCode::Internal)?;
        let job_id = row.id.clone();
        let job = if wait {
            let _ = self.jobs.wait_for(&job_id, Duration::from_secs(60)).await;
            self.jobs.get(&job_id).or_else(|_| self.jobs.get(&job_id))?
        } else {
            self.jobs.get(&job_id)?
        };
        Ok(ToolRunResponse {
            tool: String::new(),
            action: String::new(),
            result: None,
            job,
        })
    }

    async fn run_floorplan(
        self: &Arc<Self>,
        request: &ToolRunRequest,
    ) -> Result<ToolRunResponse, ErrorCode> {
        let card = self.tool("floorplan").await?;
        if card.status != "ready" {
            return Err(ErrorCode::ToolNotReady);
        }
        let (workspace, root_path) = self.tool_root(request)?;
        let skill_dir = card
            .path
            .as_deref()
            .and_then(|path| PathBuf::from(path).parent().map(Path::to_path_buf))
            .and_then(|scripts| scripts.parent().map(Path::to_path_buf))
            .ok_or(ErrorCode::ToolMissing)?;
        let scan = skill_dir.join("scripts").join("scan.mjs");
        let out_dir = self
            .data_dir
            .join("maps")
            .join(workspace.id.as_str())
            .join(".cache");
        std::fs::create_dir_all(&out_dir).map_err(|_| ErrorCode::Internal)?;
        let mut env = BTreeMap::new();
        env.insert("FLOORPLAN_UNATTENDED".to_string(), "1".to_string());
        let node =
            codedon_mcp_host::spawn::resolve_program("node").ok_or(ErrorCode::ToolMissing)?;
        let argv = vec![
            node.display().to_string(),
            scan.display().to_string(),
            root_path.display().to_string(),
            "--out".to_string(),
            out_dir.join("scan.json").display().to_string(),
            "--json".to_string(),
        ];
        let mut response = self
            .submit_action(
                Some(workspace.id.clone()),
                "tool_floorplan",
                "Floorplan map".to_string(),
                argv,
                skill_dir,
                format!("workspace:{}", workspace.id),
                TOOL_TIMEOUT,
                env,
                request.wait,
            )
            .await?;
        response.tool = "floorplan".to_string();
        response.action = "map".to_string();
        let scan_path = out_dir.join("scan.json");
        response.result = Some(json!({
            "scan_file": scan_path.display().to_string(),
            "needs_agent": !root_path.join("floorplan").join("architecture.json").is_file(),
            "map_dir": self.data_dir.join("maps").join(workspace.id.as_str()).display().to_string(),
        }));
        Ok(response)
    }

    async fn rust_card_source(&self) -> Result<(PathBuf, bool, Option<PathBuf>), ErrorCode> {
        // (directory, built, binary)
        let bin = std::env::var_os("RUST_ANYTHING_BIN").map(PathBuf::from);
        if let Some(bin) = bin
            && bin.is_file()
        {
            let dir = bin.parent().map(Path::to_path_buf).unwrap_or_default();
            return Ok((dir, true, Some(bin)));
        }
        if let Some(dir) = std::env::var_os("RUST_ANYTHING_DIR").map(PathBuf::from) {
            let candidate = if cfg!(windows) {
                dir.join("target/release/rust-anything.exe")
            } else {
                dir.join("target/release/rust-anything")
            };
            if candidate.is_file() {
                return Ok((dir, true, Some(candidate)));
            }
            return Ok((dir, false, None));
        }
        Err(ErrorCode::ToolMissing)
    }

    async fn run_rust_build(
        self: &Arc<Self>,
        request: &ToolRunRequest,
    ) -> Result<ToolRunResponse, ErrorCode> {
        let (dir, _built, _bin) = self.rust_card_source().await?;
        let cargo =
            codedon_mcp_host::spawn::resolve_program("cargo").ok_or(ErrorCode::ToolMissing)?;
        let argv = vec![
            cargo.display().to_string(),
            "build".to_string(),
            "--release".to_string(),
            "--locked".to_string(),
        ];
        let mut response = self
            .submit_action(
                None,
                "tool_rust_build",
                "Build the Rust Anything CLI".to_string(),
                argv,
                dir,
                "workspace:local".to_string(),
                BUILD_TIMEOUT,
                BTreeMap::new(),
                request.wait,
            )
            .await?;
        response.tool = "rust-anything".to_string();
        response.action = "build".to_string();
        Ok(response)
    }

    async fn run_rust_analyze(
        self: &Arc<Self>,
        request: &ToolRunRequest,
    ) -> Result<ToolRunResponse, ErrorCode> {
        let (dir, built, bin) = self.rust_card_source().await?;
        if !built {
            return Err(ErrorCode::ToolNotReady);
        }
        let bin = bin.ok_or(ErrorCode::ToolMissing)?;
        let (workspace, root_path) = self.tool_root(request)?;
        let argv = vec![
            bin.display().to_string(),
            "analyze".to_string(),
            root_path.display().to_string(),
            "--json".to_string(),
        ];
        let mut response = self
            .submit_action(
                Some(workspace.id.clone()),
                "tool_rust_analyze",
                "Analyze a Rust port plan".to_string(),
                argv,
                dir,
                format!("workspace:{}", workspace.id),
                TOOL_TIMEOUT,
                BTreeMap::new(),
                request.wait,
            )
            .await?;
        response.tool = "rust-anything".to_string();
        response.action = "analyze".to_string();
        response.result = Some(json!({"plan_source": "json", "fallback": false}));
        Ok(response)
    }

    fn npm(&self) -> Result<PathBuf, ErrorCode> {
        codedon_mcp_host::spawn::resolve_program("npm").ok_or(ErrorCode::ToolMissing)
    }

    async fn run_rea_install(
        self: &Arc<Self>,
        request: &ToolRunRequest,
    ) -> Result<ToolRunResponse, ErrorCode> {
        let npm = self.npm()?;
        let prefix = self.data_dir.join("tools").join("rea");
        std::fs::create_dir_all(&prefix).map_err(|_| ErrorCode::Internal)?;
        let argv = vec![
            npm.display().to_string(),
            "install".to_string(),
            "--prefix".to_string(),
            prefix.display().to_string(),
            "--no-audit".to_string(),
            "--no-fund".to_string(),
            "--save-exact".to_string(),
            "rea-agents@6.9.0".to_string(),
        ];
        let mut response = self
            .submit_action(
                None,
                "tool_rea_install",
                "Install REA 6.9.0".to_string(),
                argv,
                prefix.clone(),
                "workspace:local".to_string(),
                BUILD_TIMEOUT,
                BTreeMap::new(),
                request.wait,
            )
            .await?;
        response.tool = "rea".to_string();
        response.action = "install".to_string();
        response.result =
            Some(json!({"install_dir": prefix.display().to_string(), "version": "6.9.0"}));
        Ok(response)
    }

    fn rea_entry(&self) -> PathBuf {
        self.data_dir
            .join("tools/rea/node_modules/rea-agents/scripts/rea.mjs")
    }

    async fn run_rea_launch(
        self: &Arc<Self>,
        _request: &ToolRunRequest,
    ) -> Result<ToolRunResponse, ErrorCode> {
        if let Some(url) = self.rea.lock().ok().and_then(|rea| rea.url.clone()) {
            let job = self
                .finish_native(
                    "tool_rea_launch",
                    "REA launch",
                    Ok(json!({"url": url, "already_running": true})),
                )
                .await?;
            return Ok(ToolRunResponse {
                tool: "rea".to_string(),
                action: "launch".to_string(),
                job,
                result: Some(json!({"url": null, "already_running": true})),
            });
        }
        let entry = self.rea_entry();
        if !entry.is_file() {
            return Err(ErrorCode::ReaNotInstalled);
        }
        let node =
            codedon_mcp_host::spawn::resolve_program("node").ok_or(ErrorCode::ToolMissing)?;
        let argv = vec![
            node.display().to_string(),
            entry.display().to_string(),
            "mcp".to_string(),
            "--http".to_string(),
            "--host".to_string(),
            "127.0.0.1".to_string(),
            "--port".to_string(),
            "7799".to_string(),
        ];
        let plan = process::plan(&argv, &BTreeMap::new(), &self.data_dir.join("tools/rea"))
            .map_err(|_| ErrorCode::Internal)?;
        let child = process::spawn(&plan).map_err(|_| ErrorCode::ToolMissing)?;
        let url = "http://127.0.0.1:7799/mcp".to_string();
        if let Ok(mut rea) = self.rea.lock() {
            rea.url = Some(url.clone());
            rea.process = Some(child);
        }
        let job = self
            .finish_native(
                "tool_rea_launch",
                "REA launch",
                Ok(json!({"url": url, "host": "127.0.0.1", "port": 7799})),
            )
            .await?;
        Ok(ToolRunResponse {
            tool: "rea".to_string(),
            action: "launch".to_string(),
            job,
            result: Some(json!({"url": url, "host": "127.0.0.1", "port": 7799})),
        })
    }

    async fn run_rea_stop(self: &Arc<Self>) -> Result<ToolRunResponse, ErrorCode> {
        let stopped = {
            let mut rea = self.rea.lock().map_err(|_| ErrorCode::Internal)?;
            rea.url = None;
            match rea.process.take() {
                Some(mut child) => {
                    child.kill_tree();
                    true
                }
                None => false,
            }
        };
        let job = self
            .finish_native("tool_rea_stop", "REA stop", Ok(json!({"stopped": stopped})))
            .await?;
        Ok(ToolRunResponse {
            tool: "rea".to_string(),
            action: "stop".to_string(),
            job,
            result: Some(json!({"stopped": stopped})),
        })
    }

    async fn run_rea_native(
        self: &Arc<Self>,
        request: &ToolRunRequest,
        action: &str,
    ) -> Result<ToolRunResponse, ErrorCode> {
        let url = self
            .rea
            .lock()
            .ok()
            .and_then(|rea| rea.url.clone())
            .ok_or(ErrorCode::ReaUnreachable)?;
        let token = std::env::var("REA_MCP_TOKEN").ok();
        let client = codedon_mcp_host::rea::ReaClient::connect(
            &url,
            token.as_deref(),
            false,
            Duration::from_secs(10),
        )
        .await
        .map_err(host_error)?;
        let result = match action {
            "connect" => Ok(json!({
                "url": url,
                "protocol_version": client.identity().protocol_version,
                "server": client.identity().name,
                "tools": client.identity().tools,
            })),
            "tools" => client
                .tools()
                .await
                .map(|tools| json!({"tools": tools}))
                .map_err(host_error),
            "call" => {
                let name = request.action.clone();
                let _ = name;
                Err(ErrorCode::InvalidRequest)
            }
            _ => Err(ErrorCode::InvalidRequest),
        };
        client.close().await;
        let result = result?;
        let job = self
            .finish_native(
                &format!("tool_rea_{action}"),
                &format!("REA {action}"),
                Ok(result.clone()),
            )
            .await?;
        Ok(ToolRunResponse {
            tool: "rea".to_string(),
            action: action.to_string(),
            job,
            result: Some(result),
        })
    }

    async fn finish_native(
        self: &Arc<Self>,
        kind: &str,
        label: &str,
        result: Result<Value, ErrorCode>,
    ) -> Result<JobView, ErrorCode> {
        let native = self
            .jobs
            .runner()
            .submit_native(
                None,
                kind,
                Some(label.to_string()),
                "workspace:local".to_string(),
            )
            .await;
        let id = native.row().id.clone();
        match result {
            Ok(value) => native.finish(JobPhase::Succeeded, None, Some(value)).await,
            Err(code) => {
                native
                    .finish(JobPhase::Failed, Some(code.as_str().to_string()), None)
                    .await
            }
        }
        self.jobs.get(&id)
    }

    /// Record one completed/accepted tool action: the in-memory card view, the Tier-0
    /// `tool_runs` row and the action's audit line (never an argument value).
    async fn record_run(&self, tool: &str, action: &str, job: &JobView) {
        if let Ok(mut state) = self.state.lock() {
            state.last_runs.insert(
                tool.to_string(),
                PersistedRun {
                    job: job.id.clone(),
                    action: action.to_string(),
                    started_at: job.created_at.clone(),
                    finished_at: job.finished_at.clone(),
                    exit_code: job.exit_code,
                    ok: job.phase == "succeeded",
                },
            );
        }
        if let Some(writer) = &self.writer {
            let record = ToolRunRecord {
                tool: tool.to_string(),
                action: action.to_string(),
                job_id: job.id.clone(),
                root_label: job.cwd.clone(),
                started_at: Some(job.created_at.clone()),
                finished_at: job.finished_at.clone(),
                exit_code: job.exit_code,
                ok: job.phase == "succeeded",
                created_at: now(),
            };
            if let Err(error) = writer.execute(Write::UpsertToolRun(record)).await {
                debug!(error = %error, tool, action, "tool run persistence failed");
                return;
            }
        }
        let kind = match (tool, action) {
            ("rust-anything", "build") => "tool.build",
            ("rea", "install") => "tool.install",
            ("rea", "launch") => "tool.launch",
            ("rea", "stop") => "tool.stop",
            ("rea", _) => "tool.rea_call",
            _ => "tool.run",
        };
        let _ = self
            .append_audit(
                kind,
                json!({"tool": tool, "action": action, "job": job.id, "phase": job.phase}),
            )
            .await;
    }

    /// Append one Tier-0 audit line. A runtime without storage (unit tests) is a no-op.
    async fn append_audit(&self, kind: &str, detail: Value) -> Result<(), ErrorCode> {
        let Some(writer) = &self.writer else {
            return Ok(());
        };
        writer
            .execute(Write::AppendAudit(codedon_storage::AuditRecord {
                at: now(),
                kind: kind.to_string(),
                detail: Some(detail),
                session_id: None,
            }))
            .await
            .map_err(|_| ErrorCode::Internal)?;
        Ok(())
    }

    fn with_state(&self, tools: &[ToolView]) -> Vec<ToolView> {
        let Ok(state) = self.state.lock() else {
            return tools.to_vec();
        };
        tools
            .iter()
            .map(|tool| {
                let mut tool = tool.clone();
                tool.consent_granted = state.consents.get(&tool.id).copied().unwrap_or(false);
                tool.last_run = state.last_runs.get(&tool.id).map(|run| ToolRunView {
                    job: run.job.clone(),
                    action: run.action.clone(),
                    started_at: run.started_at.clone(),
                    finished_at: run.finished_at.clone(),
                    exit_code: run.exit_code,
                    ok: run.ok,
                });
                tool
            })
            .collect()
    }

    fn publish_statuses(&self, tools: &[ToolView]) {
        for tool in tools {
            let payload = ToolStatusEventPayload {
                tool: tool.id.clone(),
                status: tool.status.clone(),
                source: tool.source.clone(),
                version: tool.version.clone(),
            };
            let Ok(value) = serde_json::to_value(&payload) else {
                continue;
            };
            if let Err(error) = self
                .core
                .bus()
                .publish_payload(EventType::ToolStatus, None, value)
            {
                debug!(error = %error, tool = %tool.id, "tool.status publish failed");
            }
        }
    }

    fn publish_consent(&self, tool: &str, granted: bool) {
        let payload = ToolConsentEventPayload {
            tool: tool.to_string(),
            granted,
            tier: "mutating".to_string(),
        };
        if let Ok(value) = serde_json::to_value(&payload)
            && let Err(error) = self
                .core
                .bus()
                .publish_payload(EventType::ToolConsent, None, value)
        {
            debug!(error = %error, tool, "tool.consent publish failed");
        }
    }

    // ── convert ─────────────────────────────────────────────────────────────────────────

    /// `GET /v1/convert/capabilities`: the sidecar's own capability document, projected.
    pub async fn convert_capabilities(
        self: &Arc<Self>,
    ) -> Result<ConvertCapabilitiesResponse, ErrorCode> {
        let config = self.convert_sidecar_config()?;
        if !config.present() {
            return Ok(ConvertCapabilitiesResponse {
                server: json!({"name": "fmtmcp", "version": null}),
                tools: fmt::FORMAT_TOOLS
                    .iter()
                    .map(|tool| (*tool).to_string())
                    .collect(),
                targets: convert_targets(),
                capabilities: Value::Null,
                available: false,
                unavailable_reason: Some(format!(
                    "the fmtmcp sidecar is not built at {}",
                    config.program.display()
                )),
            });
        }
        let sidecar = FmtSidecar::new(config);
        let result = sidecar.capabilities().await;
        let identity = sidecar.identity().await.ok();
        sidecar.close().await;
        let call = result.map_err(host_error)?;
        let value = call
            .require_ok()
            .map_err(host_error)?
            .json()
            .unwrap_or(Value::Null);
        Ok(ConvertCapabilitiesResponse {
            server: json!({"name": "fmtmcp", "version": identity.as_ref().and_then(|id| id.version.clone())}),
            tools: fmt::FORMAT_TOOLS
                .iter()
                .map(|tool| (*tool).to_string())
                .collect(),
            targets: convert_targets(),
            capabilities: fmt::capability_matrix(&value),
            available: true,
            unavailable_reason: None,
        })
    }

    /// `POST /v1/convert`: format conversion through a one-call fmtmcp sidecar.
    pub async fn convert(
        self: &Arc<Self>,
        request: &ConvertRequest,
    ) -> Result<ConvertResponse, ErrorCode> {
        let workspace = self.workspace(&request.root)?;
        if !fmt::valid_convert_filename(&request.filename) {
            return Err(ErrorCode::ConvertInvalidInput);
        }
        let target = request.target.as_str();
        if !matches!(target, "md" | "txt" | "html") {
            return Err(ErrorCode::ConvertUnsupportedPair);
        }
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(request.content_base64.as_bytes())
            .map_err(|_| ErrorCode::ConvertInvalidInput)?;
        if bytes.len() > fmt::MAX_CONVERT_INPUT {
            return Err(ErrorCode::ConversionTooLarge);
        }
        let work = self
            .data_dir
            .join("convert")
            .join(uuid::Uuid::now_v7().to_string());
        let input = work.join(&request.filename);
        std::fs::create_dir_all(&work).map_err(|_| ErrorCode::Internal)?;
        std::fs::write(&input, &bytes).map_err(|_| ErrorCode::Internal)?;
        let program = self.fmtmcp_program();
        let output_name = format!(
            "{}.{target}",
            request
                .filename
                .rsplit_once('.')
                .map(|(stem, _)| stem)
                .unwrap_or(&request.filename)
        );
        let output = work.join(&output_name);
        let config = SidecarConfig::new(program.clone(), work.clone(), work.clone(), work.clone());
        let response = if config.present() {
            let sidecar = FmtSidecar::new(config);
            let result = sidecar
                .convert(&input, &output, target)
                .await
                .map_err(HostErrorLite::Host);
            sidecar.close().await;
            result
        } else {
            Err(HostErrorLite::Missing)
        };
        let call = match response {
            Ok(call) => call,
            Err(error) => {
                let _ = std::fs::remove_dir_all(&work);
                return Err(match error {
                    HostErrorLite::Missing => ErrorCode::ToolMissing,
                    HostErrorLite::Host(error) => host_error(error),
                });
            }
        };
        let call = call.require_ok().map_err(host_error)?;
        let (content, size) = fmt::read_output(&output).map_err(host_error)?;
        let mut dropped = Vec::new();
        if let Some(report) = call.json()
            && let Some(items) = report.get("dropped").and_then(Value::as_array)
        {
            {
                for item in items {
                    dropped.push(ConvertDroppedView {
                        kind: item
                            .get("kind")
                            .and_then(Value::as_str)
                            .unwrap_or("content")
                            .to_string(),
                        reason: item
                            .get("reason")
                            .and_then(Value::as_str)
                            .unwrap_or("the target cannot represent it")
                            .to_string(),
                    });
                }
            }
        }
        let _ = std::fs::remove_dir_all(&work);
        let root_label = format!("workspace:{}", workspace.id);
        let _ = root_label;
        let response = ConvertResponse {
            ok: true,
            target: target.to_string(),
            filename: output_name,
            content,
            dropped,
            report: call.json().unwrap_or(Value::Null),
            bytes: size,
            server_version: self.sidecar_version_hint(),
        };
        // The audit records the target/bytes/filename (a conversion is content the user asked for;
        // no source bytes or dropped content are ever logged).
        self.append_audit(
            "tool.convert",
            json!({
                "root": format!("workspace:{}", workspace.id),
                "target": target,
                "filename": request.filename,
                "bytes": response.bytes,
                "dropped": response.dropped.len(),
            }),
        )
        .await?;
        Ok(response)
    }

    fn convert_sidecar_config(&self) -> Result<SidecarConfig, ErrorCode> {
        let work = self.data_dir.join("convert");
        std::fs::create_dir_all(&work).map_err(|_| ErrorCode::Internal)?;
        Ok(SidecarConfig::new(
            self.fmtmcp_program(),
            work.clone(),
            work.clone(),
            work,
        ))
    }

    fn fmtmcp_program(&self) -> PathBuf {
        if let Some(program) = std::env::var_os("CODEDON_FMTMCP_BIN") {
            return PathBuf::from(program);
        }
        let exe = if cfg!(windows) {
            "fmtmcp.exe"
        } else {
            "fmtmcp"
        };
        if let Some(manifest) = option_env!("CARGO_MANIFEST_DIR") {
            let root = Path::new(manifest).parent().and_then(Path::parent);
            if let Some(root) = root {
                for profile in ["release", "debug"] {
                    let candidate = root.join("tools/fmt/target").join(profile).join(exe);
                    if candidate.is_file() {
                        return candidate;
                    }
                }
            }
        }
        self.data_dir.join("tools").join("fmt").join(exe)
    }

    fn sidecar_version_hint(&self) -> String {
        "2.0.0".to_string()
    }

    // ── the fmtmcp tools (schema revision 20, phase B1b) ──────────────────────────────────

    /// Resolve one workspace file for a sidecar read: relative, confined, a regular file.
    fn sidecar_file(
        &self,
        root_label: &str,
        path: &str,
    ) -> Result<(PathBuf, PathBuf, String), ErrorCode> {
        let workspace = self.workspace(root_label)?;
        if !workspace.trusted {
            return Err(ErrorCode::WorkspaceNotTrusted);
        }
        let relative =
            codedon_model::RootRelativePath::parse(path).map_err(|_| ErrorCode::InvalidPath)?;
        if relative.is_root() {
            return Err(ErrorCode::InvalidPath);
        }
        let root_path = Self::workspace_path(&workspace);
        let absolute = root_path.join(relative.as_str());
        if !absolute.is_file() {
            return Err(ErrorCode::FileNotFound);
        }
        Ok((root_path, absolute, relative.as_str().to_string()))
    }

    /// Call one of the sidecar's file tools with the workspace as its only read root.
    async fn fmt_tool(
        &self,
        root_label: &str,
        path: &str,
        tool: &str,
        max_chars: Option<u64>,
    ) -> Result<ConvertToolResponse, ErrorCode> {
        let (root_path, absolute, relative) = self.sidecar_file(root_label, path)?;
        let work = self.data_dir.join("convert");
        std::fs::create_dir_all(&work).map_err(|_| ErrorCode::Internal)?;
        let config = SidecarConfig::new(self.fmtmcp_program(), root_path, work.clone(), work);
        if !config.present() {
            return Err(ErrorCode::ToolMissing);
        }
        let sidecar = FmtSidecar::new(config);
        let result = match tool {
            "fmt_detect" => sidecar.detect(&absolute).await,
            "fmt_inspect" => sidecar.inspect(&absolute).await,
            "fmt_extract_text" => sidecar.extract_text(&absolute, max_chars).await,
            _ => return Err(ErrorCode::InvalidRequest),
        };
        sidecar.close().await;
        let call = result
            .map_err(host_error)?
            .require_ok()
            .map_err(host_error)?;
        Ok(ConvertToolResponse {
            tool: tool.to_string(),
            path: relative,
            result: call
                .structured
                .clone()
                .or_else(|| call.json())
                .unwrap_or(Value::Null),
            text: call.text.clone(),
            truncated: call.truncated,
        })
    }

    /// `POST /v1/convert/detect` — `fmt_detect`.
    pub async fn convert_detect(
        &self,
        request: &ConvertFileRequest,
    ) -> Result<ConvertToolResponse, ErrorCode> {
        self.fmt_tool(&request.root, &request.path, "fmt_detect", None)
            .await
    }

    /// `POST /v1/convert/inspect` — `fmt_inspect`.
    pub async fn convert_inspect(
        &self,
        request: &ConvertFileRequest,
    ) -> Result<ConvertToolResponse, ErrorCode> {
        self.fmt_tool(&request.root, &request.path, "fmt_inspect", None)
            .await
    }

    /// `POST /v1/convert/extract` — `fmt_extract_text`.
    pub async fn convert_extract(
        &self,
        request: &ConvertFileRequest,
    ) -> Result<ConvertToolResponse, ErrorCode> {
        self.fmt_tool(
            &request.root,
            &request.path,
            "fmt_extract_text",
            request.max_chars,
        )
        .await
    }

    /// `POST /v1/convert/file` — convert one workspace file by path (the MCP `fmt_convert` tool).
    ///
    /// It reuses the content route unchanged: the bytes are read here under the 5 MiB cap, then the
    /// same validator/conversion/audit path runs. This keeps exactly one conversion implementation.
    pub async fn convert_file(
        self: &Arc<Self>,
        request: &ConvertFileTargetRequest,
    ) -> Result<ConvertResponse, ErrorCode> {
        let (_, absolute, relative) = self.sidecar_file(&request.root, &request.path)?;
        let filename = relative
            .rsplit('/')
            .next()
            .unwrap_or(relative.as_str())
            .to_string();
        if !fmt::valid_convert_filename(&filename) {
            return Err(ErrorCode::ConvertInvalidInput);
        }
        let metadata = std::fs::metadata(&absolute).map_err(|_| ErrorCode::FileNotFound)?;
        if metadata.len() > fmt::MAX_CONVERT_INPUT as u64 {
            return Err(ErrorCode::ConversionTooLarge);
        }
        let bytes = std::fs::read(&absolute).map_err(|_| ErrorCode::Internal)?;
        use base64::Engine as _;
        let content_base64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
        self.convert(&ConvertRequest {
            root: request.root.clone(),
            filename,
            target: request.target.clone(),
            content_base64,
        })
        .await
    }

    // ── security scan ───────────────────────────────────────────────────────────────────

    /// `GET|POST /v1/security/scan`.
    pub async fn scan(self: &Arc<Self>, root: &str) -> Result<SecurityScanResponse, ErrorCode> {
        let workspace = self.workspace(root)?;
        let path = Self::workspace_path(&workspace);
        let absolute = match codedon_model::AbsolutePath::parse_host(&path.to_string_lossy()) {
            Ok(absolute) => absolute,
            Err(_) => return Err(ErrorCode::SecurityScanFailed),
        };
        let report = tokio::task::spawn_blocking(move || {
            codedon_core::secrets::scan_workspace(
                &absolute,
                &codedon_core::secrets::ScanLimits::default(),
            )
        })
        .await
        .map_err(|_| ErrorCode::SecurityScanFailed)?;
        let response = SecurityScanResponse {
            root: root.to_string(),
            findings: report
                .findings
                .iter()
                .map(|finding| SecurityFindingView {
                    path: finding.path.clone(),
                    kind: finding.kind.clone(),
                    line: finding.line,
                    rule: finding.rule.clone(),
                })
                .collect(),
            total: u32::try_from(report.total).unwrap_or(u32::MAX),
            scanned_files: u32::try_from(report.scanned_files).unwrap_or(u32::MAX),
            skipped: report
                .skipped
                .iter()
                .map(|skipped| SecuritySkippedView {
                    path: skipped.path.clone(),
                    reason: skipped.reason.clone(),
                })
                .collect(),
            skipped_total: u32::try_from(report.skipped_total).unwrap_or(u32::MAX),
            truncated: report.truncated,
            scanned_at: now().format(),
            notice: "findings carry a path, kind and line; the matched text is never returned, logged or stored".to_string(),
        };
        // The audit line records counts, never a finding's content (there is none to record).
        self.append_audit(
            "security.scan",
            json!({
                "root": root,
                "findings": response.total,
                "scanned_files": response.scanned_files,
                "truncated": response.truncated,
            }),
        )
        .await?;
        Ok(response)
    }

    // ── recipes ─────────────────────────────────────────────────────────────────────────

    fn library_root(&self) -> Option<PathBuf> {
        #[cfg(feature = "library")]
        if let Some(library) = &self.library {
            return Some(library.root().path().to_path_buf());
        }
        std::env::var_os("CODEDON_LIBRARY_ROOT").map(PathBuf::from)
    }

    /// `GET /v1/recipes`: the crates under `<library>/recipes/`.
    pub fn recipes(&self) -> Result<RecipeListResponse, ErrorCode> {
        let Some(root) = self.library_root() else {
            return Ok(RecipeListResponse {
                recipes: Vec::new(),
                root_configured: false,
                note: Some(
                    "no library root is configured; the recipes live in the library checkout"
                        .to_string(),
                ),
                generated_at: now().format(),
            });
        };
        let recipes_dir = root.join("recipes");
        let mut recipes = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&recipes_dir) {
            let mut dirs: Vec<PathBuf> = entries
                .flatten()
                .filter(|entry| entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false))
                .map(|entry| entry.path())
                .collect();
            dirs.sort();
            let state = self
                .state
                .lock()
                .ok()
                .map(|state| state.clone())
                .unwrap_or_default();
            for dir in dirs {
                if !dir.join("Cargo.toml").is_file() {
                    continue;
                }
                let Some(id) = dir
                    .file_name()
                    .and_then(|name| name.to_str())
                    .map(str::to_string)
                else {
                    continue;
                };
                recipes.push(recipe_view(&dir, &id, state.recipes.get(&id)));
            }
        }
        Ok(RecipeListResponse {
            recipes,
            root_configured: true,
            note: None,
            generated_at: now().format(),
        })
    }

    /// `GET /v1/recipes/{id}`.
    pub fn recipe(&self, id: &str) -> Result<RecipeDetailResponse, ErrorCode> {
        let Some(root) = self.library_root() else {
            return Err(ErrorCode::RecipeNotFound);
        };
        let dir = root.join("recipes").join(id);
        if !dir.join("Cargo.toml").is_file() || !is_safe_id(id) {
            return Err(ErrorCode::RecipeNotFound);
        }
        let state = self
            .state
            .lock()
            .ok()
            .map(|state| state.clone())
            .unwrap_or_default();
        let recipe = recipe_view(&dir, id, state.recipes.get(id));
        let readme = std::fs::read_to_string(dir.join("README.md"))
            .or_else(|_| std::fs::read_to_string(dir.join("readme.md")))
            .unwrap_or_default();
        let readme = codedon_mcp_host::truncate(&readme, RECIPE_README_CAP);
        let mut provenance = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with("SCRAP-") || name.starts_with("SCRAP-WORKSPACE") {
                    provenance.push(name);
                }
            }
        }
        provenance.sort();
        Ok(RecipeDetailResponse {
            recipe,
            readme,
            provenance,
        })
    }

    /// `POST /v1/recipes/{id}/run`: a `recipe` job in a fresh sandbox, offline by default.
    pub async fn run_recipe(
        self: &Arc<Self>,
        id: &str,
        request: &RecipeRunRequest,
    ) -> Result<RecipeRunResponse, ErrorCode> {
        if request.confirm.as_deref() != Some("call") {
            return Err(ErrorCode::ConfirmationRequired);
        }
        let Some(root) = self.library_root() else {
            return Err(ErrorCode::RecipeNotFound);
        };
        let source = root.join("recipes").join(id);
        if !source.join("Cargo.toml").is_file() || !is_safe_id(id) {
            return Err(ErrorCode::RecipeNotFound);
        }
        let job_id = codedon_model::JobId::mint();
        let sandbox = self.data_dir.join("recipes").join(id).join(job_id.as_str());
        copy_tree(&source, &sandbox, 0).map_err(|_| ErrorCode::Internal)?;
        let cargo =
            codedon_mcp_host::spawn::resolve_program("cargo").ok_or(ErrorCode::ToolMissing)?;
        let mut argv = vec![
            cargo.display().to_string(),
            "run".to_string(),
            "--quiet".to_string(),
        ];
        if !request.allow_network {
            argv.push("--offline".to_string());
        }
        let mut env = BTreeMap::new();
        env.insert(
            "CARGO_TARGET_DIR".to_string(),
            self.data_dir
                .join("recipes")
                .join(id)
                .join("target")
                .display()
                .to_string(),
        );
        env.insert("CARGO_TERM_COLOR".to_string(), "never".to_string());
        let spec = JobSpec::task(None, argv, sandbox.clone(), "workspace:local".to_string())
            .with_kind("recipe")
            .with_label(format!("Recipe {id}"))
            .with_timeout(RECIPE_TIMEOUT)
            .with_env(env);
        let row = self
            .jobs
            .submit(&spec)
            .await
            .map_err(|_| ErrorCode::Internal)?;
        let run_job = row.id.clone();
        let job = self.jobs.get(&run_job)?;
        let runtime = Arc::clone(self);
        let recipe_id = id.to_string();
        let allow_network = request.allow_network;
        tokio::spawn(async move {
            let _ = runtime
                .jobs
                .wait_for(&run_job, Duration::from_secs(700))
                .await;
            if let Ok(job) = runtime.jobs.get(&run_job) {
                let evidence = runtime.write_recipe_evidence(
                    &recipe_id,
                    &sandbox,
                    &run_job,
                    &job,
                    allow_network,
                );
                if let Ok(mut state) = runtime.state.lock() {
                    state.recipes.insert(
                        recipe_id.clone(),
                        PersistedRecipeRun {
                            job: run_job.as_str().to_string(),
                            recipe: recipe_id.clone(),
                            exit_code: job.exit_code,
                            duration_ms: job.duration_ms,
                            ran_at: now().format(),
                            allow_network,
                            evidence_path: evidence.clone(),
                        },
                    );
                }
                if let Some(writer) = &runtime.writer {
                    let row = RecipeRunRecord {
                        recipe: recipe_id.clone(),
                        job_id: run_job.as_str().to_string(),
                        exit_code: job.exit_code,
                        duration_ms: job.duration_ms,
                        ran_at: now().format(),
                        allow_network,
                        evidence_path: evidence.clone(),
                        created_at: now(),
                    };
                    let _ = writer.execute(Write::UpsertRecipeRun(row)).await;
                }
                let _ = runtime
                    .append_audit(
                        "recipe.run",
                        json!({
                            "recipe": recipe_id,
                            "job": run_job,
                            "exit_code": job.exit_code,
                            "allow_network": allow_network,
                            "evidence": evidence,
                        }),
                    )
                    .await;
            }
        });
        let recipe = recipe_view(&source, id, None);
        Ok(RecipeRunResponse {
            recipe,
            job,
            evidence_path: None,
        })
    }

    fn write_recipe_evidence(
        &self,
        recipe: &str,
        sandbox: &Path,
        job_id: &codedon_model::JobId,
        job: &JobView,
        allow_network: bool,
    ) -> Option<String> {
        let dir = self.data_dir.join("evidence").join("recipes");
        std::fs::create_dir_all(&dir).ok()?;
        let path = dir.join(format!("{recipe}-{}.json", job_id.as_str()));
        let mut artifacts = Vec::new();
        for candidate in [
            sandbox.join("Cargo.lock"),
            sandbox.join("target/Cargo.lock"),
        ] {
            if let Ok(bytes) = std::fs::read(&candidate) {
                use sha2::Digest as _;
                let mut hasher = sha2::Sha256::new();
                hasher.update(&bytes);
                artifacts.push(json!({
                    "path": candidate.display().to_string(),
                    "bytes": bytes.len(),
                    "sha256": hex::encode(hasher.finalize()),
                }));
            }
        }
        let log = self.jobs.log_path(job_id);
        if let Ok(bytes) = std::fs::read(&log) {
            use sha2::Digest as _;
            let mut hasher = sha2::Sha256::new();
            hasher.update(&bytes);
            artifacts.push(json!({
                "path": log.display().to_string(),
                "bytes": bytes.len(),
                "sha256": hex::encode(hasher.finalize()),
            }));
        }
        let document = json!({
            "schema": "recipe-evidence/1",
            "recipe": {"id": recipe},
            "run": {
                "job_id": job_id.as_str(),
                "started": job.started_at.clone(),
                "finished": job.finished_at.clone(),
                "exit_code": job.exit_code,
                "duration_ms": job.duration_ms,
            },
            "argv": job.argv.clone(),
            "offline": !allow_network,
            "cargo_version": null,
            "target_dir": self.data_dir.join("recipes").join(recipe).join("target").display().to_string(),
            "artifacts": artifacts,
            "limitations": [
                "the recipe's own build scripts ran as the engine user; there is no kernel sandbox",
                "this evidence is not a receipt/2 verdict; promote it via the receipts route if needed",
            ],
        });
        match serde_json::to_vec_pretty(&document) {
            Ok(bytes) => {
                std::fs::write(&path, bytes).ok()?;
                Some(path.display().to_string())
            }
            Err(_) => None,
        }
    }

    /// The workspace root a scaffold/vend writes under (the handler resolves it before the job).
    pub fn scaffold_root(&self, root_label: &str) -> Result<PathBuf, ErrorCode> {
        let workspace = self.workspace(root_label)?;
        if !workspace.trusted {
            return Err(ErrorCode::WorkspaceNotTrusted);
        }
        Ok(Self::workspace_path(&workspace))
    }

    // ── persistence ─────────────────────────────────────────────────────────────────────

    // The durable facts live in migration 0003's tables (`tool_consents`, `tool_runs`,
    // `recipe_runs`); the in-memory `Persisted` view is loaded once at start and updated as rows
    // are written. There is deliberately no second JSON file.

    // ── detection ───────────────────────────────────────────────────────────────────────

    /// The tool cards (blocking: the version probes are subprocesses).
    fn detect_tools(&self) -> (Vec<ToolView>, BTreeMap<String, String>) {
        let mut environment = BTreeMap::new();
        if let Some(node) = codedon_mcp_host::spawn::resolve_program("node") {
            environment.insert("node".to_string(), node.display().to_string());
        }
        if let Some(cargo) = codedon_mcp_host::spawn::resolve_program("cargo") {
            environment.insert("cargo".to_string(), cargo.display().to_string());
        }
        if let Some(npm) = codedon_mcp_host::spawn::resolve_program("npm") {
            environment.insert("npm".to_string(), npm.display().to_string());
        }
        if let Some(just) = codedon_mcp_host::spawn::resolve_program("just") {
            environment.insert("just".to_string(), just.display().to_string());
        }
        let tools = vec![
            self.floorplan_card(&environment),
            self.rust_anything_card(&environment),
            self.rea_card(),
            self.fmt_card(),
        ];
        (tools, environment)
    }

    fn floorplan_card(&self, environment: &BTreeMap<String, String>) -> ToolView {
        let mut notes = Vec::new();
        let mut path = None;
        let mut status = "missing";
        let mut source = "missing";
        let mut source_detail = None;
        let candidate = std::env::var_os("FLOORPLAN_SKILL_DIR")
            .or_else(|| std::env::var_os("FLOORPLAN_DIR"))
            .map(PathBuf::from);
        let node = environment.get("node");
        if let Some(directory) = candidate {
            source = "env";
            source_detail = Some(directory.display().to_string());
            let skill = if directory.join("scripts/scan.mjs").is_file() {
                Some(directory.clone())
            } else if directory
                .join("skills/floorplan/scripts/scan.mjs")
                .is_file()
            {
                Some(directory.join("skills/floorplan"))
            } else {
                None
            };
            match (skill, node) {
                (Some(skill), Some(_)) => {
                    path = Some(skill.join("scripts/scan.mjs").display().to_string());
                    status = "ready";
                }
                (Some(_), None) => {
                    status = "unavailable";
                    notes.push("the skill was found but `node` is not on PATH".to_string());
                }
                (None, _) => {
                    status = "unavailable";
                    notes.push("the configured directory has no `scripts/scan.mjs`".to_string());
                }
            }
        } else if node.is_some() {
            notes.push(
                "the Floorplan skill is not configured; it is not bundled in this build"
                    .to_string(),
            );
        }
        card(
            "floorplan",
            "Floorplan",
            "Maps a codebase into scan/graph/index files for an agent to describe.",
            "MIT",
            status,
            source,
            source_detail,
            None,
            path,
            BTreeMap::new(),
            vec![doc(
                "Upstream",
                "https://github.com/haydenschmitty/floorplan",
            )],
            vec![action(
                "map",
                "Map the project",
                Tier::ReadOnly,
                status == "ready",
                if status == "ready" {
                    Some("node <skill>/scripts/scan.mjs <root> --json")
                } else {
                    Some("the skill must be configured")
                },
            )],
            notes,
            if status == "ready" {
                "Ready: the skill and node were found.".to_string()
            } else {
                "Missing: set FLOORPLAN_SKILL_DIR to a Floorplan skill checkout.".to_string()
            },
        )
    }

    fn rust_anything_card(&self, environment: &BTreeMap<String, String>) -> ToolView {
        let mut notes = Vec::new();
        let mut status = "missing";
        let mut source = "missing";
        let mut source_detail = None;
        let mut path = None;
        let mut version = None;
        let mut detection = BTreeMap::new();
        if let Some(cargo) = environment.get("cargo") {
            detection.insert("cargo".to_string(), cargo.clone());
        }
        if let Some(bin) = std::env::var_os("RUST_ANYTHING_BIN").map(PathBuf::from) {
            if bin.is_file() {
                status = "ready";
                source = "env";
                path = Some(bin.display().to_string());
                version = version_probe(&bin);
                source_detail = Some(bin.display().to_string());
            } else {
                status = "unavailable";
                source = "env";
                notes.push(format!(
                    "RUST_ANYTHING_BIN points at {}, which is not a file",
                    bin.display()
                ));
            }
        } else if let Some(dir) = std::env::var_os("RUST_ANYTHING_DIR").map(PathBuf::from) {
            source = "configured";
            source_detail = Some(dir.display().to_string());
            let exe = if cfg!(windows) {
                "rust-anything.exe"
            } else {
                "rust-anything"
            };
            let candidate = dir.join("target/release").join(exe);
            if candidate.is_file() {
                status = "ready";
                path = Some(candidate.display().to_string());
                version = version_probe(&candidate);
            } else if dir.join("Cargo.toml").is_file() {
                status = "needs_build";
                notes.push("a source checkout was found; build the CLI first".to_string());
            } else {
                status = "unavailable";
                notes.push("the configured directory is not a rust-anything checkout".to_string());
            }
        } else if let Some(bin) = codedon_mcp_host::spawn::resolve_program("rust-anything") {
            status = "ready";
            source = "installed";
            path = Some(bin.display().to_string());
            version = version_probe(&bin);
        } else {
            notes.push(
                "no binary or checkout configured; the crate is not bundled in this build"
                    .to_string(),
            );
        }
        let built = status == "ready";
        card(
            "rust-anything",
            "Rust Anything",
            "Plans and checks a Rust port of another language's crate.",
            "MIT OR Apache-2.0",
            status,
            source,
            source_detail,
            version,
            path,
            detection,
            vec![doc(
                "Upstream",
                "https://github.com/erkamyaman/rust-anything",
            )],
            vec![
                action(
                    "build",
                    "Build CLI",
                    Tier::Mutating,
                    status == "needs_build" || (status == "ready" && false),
                    Some("cargo build --release --locked (fetches crates)"),
                ),
                action(
                    "analyze",
                    "Analyze port plan",
                    Tier::ReadOnly,
                    built,
                    Some(if built {
                        "rust-anything analyze <root> --json"
                    } else {
                        "build the CLI first"
                    }),
                ),
            ],
            notes,
            if built {
                "Ready: the CLI answered.".to_string()
            } else if status == "needs_build" {
                "Needs a build: the source checkout has no built CLI.".to_string()
            } else {
                "Missing: set RUST_ANYTHING_DIR to a checkout or install the CLI.".to_string()
            },
        )
    }

    fn rea_card(&self) -> ToolView {
        let mut notes = Vec::new();
        let mut status = "needs_install";
        let mut source = "configured";
        let mut source_detail = None;
        let mut version = Some("6.9.0".to_string());
        let mut detection = BTreeMap::new();
        let installed = std::fs::read_to_string(self.data_dir.join("tools/rea/installed.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok());
        let url = self.rea.lock().ok().and_then(|rea| rea.url.clone());
        if url.is_some() {
            status = "installed";
            source = "env";
            source_detail = url.clone();
            detection.insert("url".to_string(), url.unwrap_or_default());
            notes.push(
                "an MCP endpoint is configured; connect to check it, not just the port".to_string(),
            );
        } else if installed.is_some() || self.rea_entry().is_file() {
            status = "installed";
            source = "installed";
            source_detail = Some(self.rea_entry().display().to_string());
            notes.push("the package is installed; launch starts the MCP server".to_string());
        } else {
            notes.push(
                "the package is not installed; installing fetches rea-agents 6.9.0 (~325 MB) from npm"
                    .to_string(),
            );
        }
        detection.insert(
            "install_dir".to_string(),
            self.data_dir.join("tools/rea").display().to_string(),
        );
        card(
            "rea",
            "REA",
            "Reverse-engineering tools over MCP (Ghidra/JADX/REA bridges).",
            "MIT",
            status,
            source,
            source_detail,
            version.take(),
            None,
            detection,
            vec![doc("Upstream", "https://github.com/morluto/rea")],
            vec![
                action(
                    "install",
                    "Install 6.9.0",
                    Tier::Mutating,
                    true,
                    Some("npm install --save-exact rea-agents@6.9.0 (network)"),
                ),
                action(
                    "launch",
                    "Launch MCP server",
                    Tier::Mutating,
                    true,
                    Some("node rea.mjs mcp --http --host 127.0.0.1 --port 7799"),
                ),
                action(
                    "stop",
                    "Stop the server",
                    Tier::Mutating,
                    true,
                    Some("only a server this engine launched"),
                ),
                action(
                    "connect",
                    "Connect",
                    Tier::ReadOnly,
                    status == "installed",
                    Some("MCP initialize over loopback"),
                ),
                action(
                    "tools",
                    "List tools",
                    Tier::ReadOnly,
                    status == "installed",
                    Some("tools/list over loopback"),
                ),
                action(
                    "call",
                    "Call a tool",
                    Tier::ReadOnly,
                    status == "installed",
                    Some("read-only tools only; needs confirm"),
                ),
            ],
            notes,
            if status == "installed" {
                "Installed: launch or connect.".to_string()
            } else {
                "Needs install: the pin is recorded, the package is not bundled.".to_string()
            },
        )
    }

    fn fmt_card(&self) -> ToolView {
        let program = self.fmtmcp_program();
        let present = program.is_file();
        let mut notes = Vec::new();
        if !present {
            notes.push(format!(
                "the sidecar is not built at {}; run `cargo build` in tools/fmt",
                program.display()
            ));
        }
        card(
            "fmtmcp",
            "fmtmcp (sidecar)",
            "Format-aware MCP server: detect, inspect, extract text and convert documents.",
            "MIT OR Apache-2.0",
            if present { "ready" } else { "missing" },
            if present { "configured" } else { "missing" },
            Some(program.display().to_string()),
            if present {
                Some("2.0.0".to_string())
            } else {
                None
            },
            Some(program.display().to_string()),
            BTreeMap::new(),
            vec![doc("Our build", "tools/fmt/VENDORING.md")],
            vec![
                action(
                    "capabilities",
                    "Capabilities",
                    Tier::ReadOnly,
                    present,
                    Some("fmt_capabilities over MCP stdio"),
                ),
                action(
                    "convert",
                    "Convert a document",
                    Tier::Mutating,
                    present,
                    Some("POST /v1/convert"),
                ),
            ],
            notes,
            if present {
                "Ready: the sidecar is built.".to_string()
            } else {
                "Missing: build the tools/fmt workspace.".to_string()
            },
        )
    }
}

// ── helpers ─────────────────────────────────────────────────────────────────────────────────

/// The tool ids the registry serves.
pub const TOOL_IDS: [&str; 4] = ["floorplan", "rust-anything", "rea", "fmtmcp"];

/// A tool action's consent tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    /// Detection only.
    Detect,
    /// A read-only action: allowed, audited.
    ReadOnly,
    /// Mutating or network: an explicit per-tool grant + `confirm`.
    Mutating,
}

impl Tier {
    /// The wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Detect => "detect",
            Self::ReadOnly => "read_only",
            Self::Mutating => "mutating",
        }
    }
}

/// The tier of one tool action, when the action exists.
#[must_use]
pub fn action_tier(tool: &str, action: &str) -> Option<Tier> {
    Some(match (tool, action) {
        ("floorplan", "map") => Tier::ReadOnly,
        ("rust-anything", "build") => Tier::Mutating,
        ("rust-anything", "analyze") => Tier::ReadOnly,
        ("rea", "install" | "launch" | "stop") => Tier::Mutating,
        ("rea", "connect" | "tools" | "call") => Tier::ReadOnly,
        ("fmtmcp", "capabilities") => Tier::ReadOnly,
        ("fmtmcp", "convert") => Tier::Mutating,
        _ => return None,
    })
}

fn action(id: &str, label: &str, tier: Tier, enabled: bool, hint: Option<&str>) -> ToolActionView {
    ToolActionView {
        id: id.to_string(),
        label: label.to_string(),
        tier: tier.as_str().to_string(),
        enabled,
        hint: hint.map(str::to_string),
        needs_consent: tier == Tier::Mutating,
    }
}

fn doc(title: &str, url: &str) -> ToolDocView {
    ToolDocView {
        title: title.to_string(),
        url: url.to_string(),
    }
}

#[allow(clippy::too_many_arguments)]
fn card(
    id: &str,
    name: &str,
    purpose: &str,
    licence: &str,
    status: &str,
    source: &str,
    source_detail: Option<String>,
    version: Option<String>,
    path: Option<String>,
    detection: BTreeMap<String, String>,
    docs: Vec<ToolDocView>,
    actions: Vec<ToolActionView>,
    notes: Vec<String>,
    prompt: String,
) -> ToolView {
    ToolView {
        id: id.to_string(),
        name: name.to_string(),
        purpose: purpose.to_string(),
        licence: licence.to_string(),
        status: status.to_string(),
        source: source.to_string(),
        source_detail,
        version,
        path,
        detection,
        docs,
        actions,
        notes,
        last_run: None,
        consent_granted: false,
        prompt,
    }
}

fn convert_targets() -> Vec<ConvertTargetView> {
    vec![
        ConvertTargetView {
            id: "md".to_string(),
            label: "Markdown".to_string(),
            from: vec![
                "docx".to_string(),
                "md".to_string(),
                "html".to_string(),
                "htm".to_string(),
            ],
        },
        ConvertTargetView {
            id: "txt".to_string(),
            label: "Plain text".to_string(),
            from: vec![
                "docx".to_string(),
                "md".to_string(),
                "html".to_string(),
                "htm".to_string(),
            ],
        },
        ConvertTargetView {
            id: "html".to_string(),
            label: "HTML".to_string(),
            from: vec![
                "docx".to_string(),
                "md".to_string(),
                "html".to_string(),
                "htm".to_string(),
            ],
        },
    ]
}

/// A small wrapper so the copy path can report the sidecar being missing separately.
enum HostErrorLite {
    Missing,
    Host(codedon_mcp_host::HostError),
}

impl From<codedon_mcp_host::HostError> for HostErrorLite {
    fn from(error: codedon_mcp_host::HostError) -> Self {
        Self::Host(error)
    }
}

fn host_error(error: codedon_mcp_host::HostError) -> ErrorCode {
    match error.code() {
        "tool_missing" => ErrorCode::ToolMissing,
        "tool_protocol_mismatch" => ErrorCode::ToolProtocolMismatch,
        "tool_output_too_large" => ErrorCode::ToolOutputTooLarge,
        "rea_unreachable" => ErrorCode::ReaUnreachable,
        "rea_timeout" => ErrorCode::ReaTimeout,
        "rea_unauthorized" => ErrorCode::ReaUnauthorized,
        "rea_mcp_error" => ErrorCode::ReaMcpError,
        "rea_tool_denied" => ErrorCode::ReaToolDenied,
        "confirmation_required" => ErrorCode::ConfirmationRequired,
        _ => ErrorCode::ToolFailed,
    }
}

fn task_error(error: TaskError) -> ErrorCode {
    match error {
        TaskError::RootNotFound { .. } => ErrorCode::WorkspacePathMissing,
        TaskError::InvalidRoot { .. } => ErrorCode::TaskRootKind,
        TaskError::TaskNotFound { .. } => ErrorCode::TaskNotFound,
        TaskError::Argv(_) | TaskError::CwdEscape { .. } | TaskError::CwdMissing { .. } => {
            ErrorCode::TaskInvalid
        }
    }
}

/// A recipe directory name: a slug, never a path.
#[must_use]
pub fn is_safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 80
        && id
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit())
        && id.chars().all(|ch| {
            ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '.' | '_' | '-')
        })
}

fn just_present() -> bool {
    codedon_mcp_host::spawn::resolve_program("just").is_some()
}

fn version_probe(program: &Path) -> Option<String> {
    let mut command = std::process::Command::new(program);
    command
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    codedon_core::process::hide_console(&mut command);
    let mut child = command.spawn().ok()?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return None,
            Ok(None) if started.elapsed() > Duration::from_secs(2) => {
                let _ = child.kill();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => return None,
        }
    }
    let output = child.wait_with_output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines()
        .next()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
}

/// Load the durable B5 facts from migration 0003's tables.
///
/// The database is the truth; this returns the small in-memory view the synchronous card/recipe
/// paths paint. A missing database (a unit test with no storage) is the honest empty view.
fn load_persisted(data_dir: &Path) -> Persisted {
    let mut state = Persisted::default();
    let Ok(absolute) = codedon_model::AbsolutePath::parse_host(&data_dir.to_string_lossy()) else {
        return state;
    };
    let Ok(reader) = ReadOnly::open(&absolute) else {
        return state;
    };
    if let Ok(consents) = reader.tool_consents() {
        state.consents = consents;
    }
    if let Ok(runs) = reader.tool_runs(None, 400) {
        for run in runs {
            if state.last_runs.contains_key(&run.tool) {
                continue;
            }
            state.last_runs.insert(
                run.tool.clone(),
                PersistedRun {
                    job: run.job_id,
                    action: run.action,
                    started_at: run.started_at.unwrap_or_default(),
                    finished_at: run.finished_at,
                    exit_code: run.exit_code,
                    ok: run.ok,
                },
            );
        }
    }
    if let Ok(runs) = reader.recipe_runs(None, 500) {
        for run in runs {
            if state.recipes.contains_key(&run.recipe) {
                continue;
            }
            state.recipes.insert(
                run.recipe.clone(),
                PersistedRecipeRun {
                    job: run.job_id,
                    recipe: run.recipe,
                    exit_code: run.exit_code,
                    duration_ms: run.duration_ms,
                    ran_at: run.ran_at,
                    allow_network: run.allow_network,
                    evidence_path: run.evidence_path,
                },
            );
        }
    }
    state
}

fn task_response(workspace: &Workspace, detection: TaskDetection) -> TaskListResponse {
    TaskListResponse {
        root: format!("workspace:{}", workspace.id),
        root_kind: "workspace".to_string(),
        root_name: workspace.name.clone(),
        detected_from: detection.detected_from,
        tasks: detection.tasks.iter().map(task_view).collect(),
        warnings: detection.warnings,
        generated_at: now().format(),
        cached: detection.cached,
    }
}

fn task_view(task: &TaskPlan) -> TaskView {
    TaskView {
        id: task.id.clone(),
        kind: task.kind.as_str().to_string(),
        label: task.label.clone(),
        command: task.command.clone(),
        cwd: task.cwd.clone(),
        description: task.description.clone(),
        needs_args: task.needs_args,
        detected_from: task.detected_from.clone(),
    }
}

fn recipe_view(dir: &Path, id: &str, last: Option<&PersistedRecipeRun>) -> RecipeView {
    let readme = std::fs::read_to_string(dir.join("README.md")).unwrap_or_default();
    let title = readme
        .lines()
        .find_map(|line| line.strip_prefix("# ").map(str::trim))
        .filter(|title| !title.is_empty())
        .unwrap_or(id)
        .to_string();
    let description = readme
        .lines()
        .skip_while(|line| line.trim().is_empty() || line.starts_with('#'))
        .find(|line| !line.trim().is_empty())
        .map(|line| codedon_mcp_host::truncate(line.trim(), 240));
    let mut closure = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir.join("vendor")) {
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                closure.push(name.to_string());
            }
        }
    }
    closure.sort();
    let mut provenance = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str()
                && name.starts_with("SCRAP-")
            {
                provenance.push(name.to_string());
            }
        }
    }
    provenance.sort();
    RecipeView {
        id: id.to_string(),
        title,
        scrap_id: provenance
            .first()
            .and_then(|name| name.strip_prefix("SCRAP-"))
            .and_then(|name| name.strip_suffix(".md"))
            .map(str::to_string),
        closure,
        description,
        license: Some("MIT OR Apache-2.0".to_string()),
        last_run: last.map(|run| RecipeRunView {
            job: run.job.clone(),
            recipe: run.recipe.clone(),
            exit_code: run.exit_code,
            duration_ms: run.duration_ms,
            ran_at: run.ran_at.clone(),
            allow_network: run.allow_network,
            evidence_path: run.evidence_path.clone(),
        }),
    }
}

fn copy_tree(from: &Path, to: &Path, depth: u32) -> std::io::Result<()> {
    if depth > 8 {
        return Err(std::io::Error::other("the recipe tree is too deep"));
    }
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            // The library checkout's build output is never copied into the sandbox.
            if entry.file_name() == "target" {
                continue;
            }
            copy_tree(&entry.path(), &target, depth + 1)?;
        } else if entry.file_type()?.is_file() {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

// The two api types the scaffold/vend handlers use; kept out of the non-library build.
#[cfg(feature = "library")]
pub use library_jobs::{scaffold, vend};

#[cfg(feature = "library")]
impl B5Runtime {
    /// The library handle, when the feature is compiled and a root is configured.
    #[must_use]
    pub fn library(&self) -> Option<Arc<codedon_library::Library>> {
        self.library.clone()
    }

    /// The library root's recipes directory (for the scaffold template provenance).
    #[must_use]
    pub fn recipes_root(&self) -> Option<PathBuf> {
        self.library_root()
    }

    /// Submit a scaffold/vend native job.
    pub async fn submit_library_job(
        self: &Arc<Self>,
        kind: &str,
        label: String,
        wait: bool,
    ) -> JobView {
        let label_text = label.clone();
        let native = self
            .jobs
            .runner()
            .submit_native(None, kind, Some(label_text), "workspace:local".to_string())
            .await;
        let id = native.row().id.clone();
        if !wait && let Ok(job) = self.jobs.get(&id) {
            tokio::spawn(async move {
                let _ = native
                    .finish(JobPhase::Failed, Some("cancelled".to_string()), None)
                    .await;
            });
            return job;
        }
        if let Ok(job) = self.jobs.get(&id) {
            return job;
        }
        JobView {
            id: id.as_str().to_string(),
            workspace: None,
            kind: kind.to_string(),
            label: Some(label),
            phase: "running".to_string(),
            cancel_requested: false,
            argv: Vec::new(),
            argv_redacted: false,
            cwd: Some("workspace:local".to_string()),
            env_names: Vec::new(),
            created_at: now().format(),
            started_at: Some(now().format()),
            finished_at: None,
            duration_ms: None,
            exit_code: None,
            error: None,
            result: None,
            retryable: false,
            retry_refusal: Some("native work is restarted from its own route".to_string()),
            retried_from: None,
            log: codedon_api::JobLogMetaView {
                path: String::new(),
                bytes: 0,
                truncated: false,
            },
            limits: None,
        }
    }
}

#[cfg(feature = "library")]
mod library_jobs {
    use super::*;

    /// Run a scaffold as a native job (the library is synchronous; the job is the durability).
    pub async fn scaffold(
        runtime: &Arc<B5Runtime>,
        library: &codedon_library::Library,
        root_path: &Path,
        request: &ScaffoldRequest,
    ) -> Result<ScaffoldResponse, ErrorCode> {
        if request.confirm.as_deref() != Some("call") {
            return Err(ErrorCode::ConfirmationRequired);
        }
        let dest = safe_child(root_path, &request.project)?;
        let options = codedon_library::ScaffoldOptions {
            name: request.name.clone(),
            picks: request.picks.clone(),
            ci: request.ci,
            // The library does not run cargo; the check is the engine's follow-up job, so the
            // scaffold records `skipped` and the UI reports the check job separately.
            check: "skipped".to_string(),
            force: request.force,
            offline: request.offline,
            generated_at: now().format(),
        };
        let library_root = library.root().path().to_path_buf();
        let library_dest = dest.clone();
        let outcome = tokio::task::spawn_blocking(move || {
            match codedon_library::Library::open(&library_root) {
                Ok(opened) => codedon_library::scaffold(
                    opened.root(),
                    opened.catalog(),
                    &library_dest,
                    &options,
                )
                .map_err(|error| error.code().to_string()),
                Err(error) => Err(error.code().to_string()),
            }
        })
        .await
        .map_err(|_| ErrorCode::Internal)?;
        match outcome {
            Ok(outcome) => {
                let value = serde_json::to_value(&outcome).map_err(|_| ErrorCode::Internal)?;
                let job =
                    finish_library_job(runtime, "scaffold", "Scaffold", Ok(value.clone())).await?;
                Ok(ScaffoldResponse {
                    job,
                    outcome: Some(value),
                })
            }
            Err(code) => {
                let code = library_code(&code);
                let job = finish_library_job(runtime, "scaffold", "Scaffold", Err(code)).await?;
                Ok(ScaffoldResponse { job, outcome: None })
            }
        }
    }

    /// Run a vend as a native job.
    pub async fn vend(
        runtime: &Arc<B5Runtime>,
        library: &codedon_library::Library,
        root_path: &Path,
        id: &str,
        request: &VendRequest,
    ) -> Result<VendResponse, ErrorCode> {
        if request.confirm.as_deref() != Some("call") {
            return Err(ErrorCode::ConfirmationRequired);
        }
        let dest = safe_child(root_path, &request.dest)?;
        let library_root = library.root().path().to_path_buf();
        let library_dest = dest.clone();
        let library_id = id.to_string();
        let force = request.force;
        let outcome = tokio::task::spawn_blocking(move || {
            match codedon_library::Library::open(&library_root) {
                Ok(opened) => codedon_library::vend(
                    opened.root(),
                    opened.catalog(),
                    &library_id,
                    &library_dest,
                    force,
                )
                .map_err(|error| error.code().to_string()),
                Err(error) => Err(error.code().to_string()),
            }
        })
        .await
        .map_err(|_| ErrorCode::Internal)?;
        match outcome {
            Ok(outcome) => {
                let value = serde_json::to_value(&outcome).map_err(|_| ErrorCode::Internal)?;
                let job = finish_library_job(runtime, "vend", "Vend", Ok(value.clone())).await?;
                Ok(VendResponse {
                    job,
                    outcome: Some(value),
                })
            }
            Err(code) => {
                let code = library_code(&code);
                let job = finish_library_job(runtime, "vend", "Vend", Err(code)).await?;
                Ok(VendResponse { job, outcome: None })
            }
        }
    }

    async fn finish_library_job(
        runtime: &Arc<B5Runtime>,
        kind: &str,
        label: &str,
        result: Result<Value, ErrorCode>,
    ) -> Result<JobView, ErrorCode> {
        let ok = result.is_ok();
        let failure_code = result.as_ref().err().map(|code| code.as_str());
        let job = runtime.finish_native(kind, label, result).await?;
        let _ = runtime
            .append_audit(
                &format!("{kind}.run"),
                json!({"job": job.id, "ok": ok, "failure_code": failure_code}),
            )
            .await;
        Ok(job)
    }

    fn library_code(code: &str) -> ErrorCode {
        match code {
            "library_manifest_invalid" => ErrorCode::LibraryManifestInvalid,
            "unknown_scrap" => ErrorCode::UnknownScrap,
            "licence_not_permitted" => ErrorCode::LibraryScaffoldFailed,
            _ => ErrorCode::LibraryScaffoldFailed,
        }
    }

    fn safe_child(root: &Path, name: &str) -> Result<PathBuf, ErrorCode> {
        if name.is_empty()
            || name.contains(['/', '\\', ':', '\0', '.'])
            || !name
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
        {
            return Err(ErrorCode::InvalidRequest);
        }
        Ok(root.join(name))
    }
}
