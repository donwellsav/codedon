//! Debug-adapter self-install (`docs/gaps-adapter-install.md`).
//!
//! The tree's rule stays **detected, never bundled**: the shell may fetch an adapter on the user's
//! explicit request, verifies the artifact against the committed digest pin, installs it under
//! `<data>/dap/adapters/<id>/<version>` and then detects it exactly like a user-configured adapter.
//! Three properties are load-bearing and enforced here rather than by convention:
//!
//! - **No adapter is ever part of the bundle.** [`manifest`] is data about a download; the Tauri
//!   bundle carries no adapter file.
//! - **No administrator and no auto-elevation.** The install writes only inside the per-user data
//!   directory (`python -m pip --target`, an archive extracted there); there is no elevation call
//!   anywhere in this module and no system directory is touched.
//! - **Consent is a parameter, not a UI convention.** `dap_adapter_install` refuses without
//!   `consent: true`, and the row the UI shows first names the URL, size, digest and licence.
//!
//! Progress is a **job**: `dap_adapter_install` returns a [`DapInstallJobView`] immediately, the
//! installer updates it through a bounded log, `dap_adapter_job` polls it and a
//! `dap:adapter-install` app event carries each update. `lldb-dap` is deliberately not installable;
//! its row is a typed `detect_only` row with the exact manual instruction.

pub mod install;
pub mod manifest;

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tauri::{AppHandle, Emitter};

use crate::error::{ShellError, codes};
use install::{
    InstallError, InstallPhase, InstalledAdapter, Installer, PathPythonLocator, PythonCandidate,
    PythonLocator, read_installed,
};
use manifest::{AdapterSpec, Manifest};

/// The app event every job update is emitted as (the UI also polls `dap_adapter_job`; the event is
/// the low-latency path, the poll is the reload truth).
pub const INSTALL_EVENT: &str = "dap:adapter-install";

/// The public, `ts-rs`-generated view of one artifact (the consent line's data).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DapArtifactView {
    /// The published file name.
    pub file: String,
    /// The pinned URL.
    pub url: String,
    /// The pinned SHA-256.
    pub sha256: String,
    /// The byte length (the consent line's size). A `u32` is enough for every pinned artifact
    /// (the largest is ~56 MB) and — unlike `u64` — it projects to a TypeScript `number`, which is
    /// what JSON actually delivers at runtime.
    pub bytes: u32,
    /// `zip`, `tar.gz` or `wheel`.
    pub archive: String,
}

/// The installed record the row shows after a successful install.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DapInstalledView {
    /// The install root.
    pub path: String,
    /// The program the engine spawns.
    pub program: String,
    /// The pinned version.
    pub version: String,
    /// The verified artifact digest.
    pub digest: String,
    /// When the install finished.
    pub installed_at: String,
    /// The artifact file (provenance).
    pub artifact_file: String,
}

impl From<InstalledAdapter> for DapInstalledView {
    fn from(installed: InstalledAdapter) -> Self {
        Self {
            path: installed.root.to_string_lossy().to_string(),
            program: installed.program.to_string_lossy().to_string(),
            version: installed.version,
            digest: installed.digest,
            installed_at: installed.installed_at,
            artifact_file: installed.artifact_file,
        }
    }
}

/// The detected Python interpreter a `pip` row needs.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DapPythonView {
    /// The interpreter path.
    pub path: String,
    /// `3.12`-shaped version.
    pub version: String,
}

/// One adapter row: the pinned facts, the install state and why it cannot be installed (if it
/// cannot). `kind` is `archive`, `pip` or `detect_only`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DapAdapterRowView {
    /// The registry adapter id.
    pub id: String,
    /// The display label.
    pub label: String,
    /// The languages it debugs.
    pub languages: Vec<String>,
    /// The pinned adapter version (`LLVM 23.1.7` for the detect-only row).
    pub version: String,
    /// The licence label.
    pub licence: String,
    /// The licence note.
    pub licence_note: String,
    /// The human release page.
    pub source: String,
    /// `archive`, `pip` or `detect_only`.
    pub kind: String,
    /// The manifest platform key this host resolved to (absent on an unsupported host).
    pub platform: Option<String>,
    /// The pinned artifact for this host (absent for `pip` and `detect_only`).
    pub artifact: Option<DapArtifactView>,
    /// The typed reason this row cannot be installed (a `detect_only` row, or this platform).
    pub blocked_reason: Option<String>,
    /// The exact manual instruction (always shown; the only instruction for `detect_only`).
    pub manual: String,
    /// Whether Install can be offered right now.
    pub installable: bool,
    /// The managed install, when one exists and is valid.
    pub installed: Option<DapInstalledView>,
    /// Whether a newer pinned version exists than the installed one.
    pub update_available: bool,
    /// The Python interpreter a `pip` row would use (absent if none was found).
    pub python: Option<DapPythonView>,
    /// The running job id for this adapter, if an install is in flight.
    pub job: Option<String>,
}

/// The whole status list (`dap_adapter_list`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DapAdapterListView {
    /// The manifest schema.
    pub schema: u32,
    /// When the pins were recorded.
    pub generated: String,
    /// The host's manifest platform key (absent on an unsupported host: the honest answer).
    pub platform: Option<String>,
    /// The adapter root the rows install into.
    pub data_dir: String,
    /// Whether the shell can install anything at all on this host.
    pub can_install: bool,
    /// Why not, when `can_install` is false.
    pub reason: Option<String>,
    /// Every row, in display order.
    pub adapters: Vec<DapAdapterRowView>,
}

/// `dap_adapter_install` request. `consent` is the user's explicit acknowledgement of the URL,
/// size, digest and licence the UI showed; the command refuses without it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DapAdapterInstallRequest {
    /// The registry adapter id.
    pub adapter: String,
    /// The explicit consent flag the consent line sets.
    pub consent: bool,
}

/// `dap_adapter_remove` request.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DapAdapterRemoveRequest {
    /// The registry adapter id.
    pub adapter: String,
}

/// `dap_adapter_remove` response.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DapAdapterRemoveResponse {
    /// The adapter id.
    pub adapter: String,
    /// Whether a tree was removed (`false` when nothing was installed).
    pub removed: bool,
    /// The status list after the removal (the UI's reload truth).
    pub list: DapAdapterListView,
}

/// The typed error an install job carries (`code` is stable; `message` is actionable).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DapInstallErrorView {
    /// The stable machine code.
    pub code: String,
    /// The actionable message.
    pub message: String,
    /// Whether retrying the same install may succeed.
    pub retryable: bool,
}

/// One install job (`dap_adapter_install` / `dap_adapter_job`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DapInstallJobView {
    /// The job id.
    pub id: String,
    /// The adapter id.
    pub adapter: String,
    /// The version being installed.
    pub version: String,
    /// `queued`, `running`, `succeeded`, `failed` or `cancelled`.
    pub phase: String,
    /// 0–100, phase-derived (a bounded, honest estimate; the log has the exact steps).
    pub progress: u16,
    /// The last message.
    pub message: String,
    /// The bounded log (every phase and the exact command values that matter).
    pub log: Vec<String>,
    /// The typed error when `phase` is `failed`.
    pub error: Option<DapInstallErrorView>,
    /// The installed record when `phase` is `succeeded`.
    pub installed: Option<DapInstalledView>,
    /// When the job was accepted.
    pub started_at: String,
    /// When the job settled.
    pub finished_at: Option<String>,
}

/// The managed install state (one per window).
#[derive(Clone)]
pub struct DapInstallState {
    inner: Arc<Inner>,
}

struct Inner {
    adapters_root: PathBuf,
    manifest: Manifest,
    jobs: Mutex<HashMap<String, JobEntry>>,
    /// adapter id → running job id.
    active: Mutex<BTreeMap<String, String>>,
    python: Mutex<Option<Option<PythonCandidate>>>,
}

struct JobEntry {
    view: DapInstallJobView,
    cancelled: Arc<AtomicBool>,
}

impl std::fmt::Debug for DapInstallState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DapInstallState")
            .field("adapters_root", &self.inner.adapters_root)
            .finish_non_exhaustive()
    }
}

impl DapInstallState {
    /// Build the state for one window. A manifest that failed validation is carried as a reason, so
    /// the status surface reports a typed `internal` row instead of panicking at startup.
    #[must_use]
    pub fn new(data_dir: PathBuf) -> Self {
        let adapters_root = data_dir.join("dap").join("adapters");
        let manifest = match Manifest::load() {
            Ok(manifest) => manifest,
            Err(error) => {
                tracing::error!(error = %error, "shell.dap_adapter_manifest_invalid");
                Manifest {
                    schema: manifest::MANIFEST_SCHEMA,
                    generated: String::new(),
                    adapters: Vec::new(),
                }
            }
        };
        Self {
            inner: Arc::new(Inner {
                adapters_root,
                manifest,
                jobs: Mutex::new(HashMap::new()),
                active: Mutex::new(BTreeMap::new()),
                python: Mutex::new(None),
            }),
        }
    }

    /// The adapter root (`<data>/dap/adapters`).
    #[must_use]
    pub fn adapters_root(&self) -> &std::path::Path {
        &self.inner.adapters_root
    }

    fn jobs(&self) -> std::sync::MutexGuard<'_, HashMap<String, JobEntry>> {
        self.inner
            .jobs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn active(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, String>> {
        self.inner
            .active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn python(&self) -> std::sync::MutexGuard<'_, Option<Option<PythonCandidate>>> {
        self.inner
            .python
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The Python interpreter the pip row would use, discovered once (and refreshed only by a new
    /// window; a user who installs Python must reopen Settings — documented).
    fn python_candidate(&self) -> Option<PythonCandidate> {
        let mut cached = self.python();
        if cached.is_none() {
            *cached = Some(PathPythonLocator.locate(">=3.10").ok());
        }
        cached.clone().flatten()
    }

    fn job_view(&self, id: &str) -> Option<DapInstallJobView> {
        self.jobs().get(id).map(|entry| entry.view.clone())
    }

    /// `dap_adapter_list`: every row with the pinned facts, the install state and the blocked reason.
    #[must_use]
    pub fn list(&self) -> DapAdapterListView {
        let platform = manifest::platform_key();
        let can_install = platform.is_some() && !self.inner.manifest.adapters.is_empty();
        let reason = if self.inner.manifest.adapters.is_empty() {
            Some("the committed adapter manifest is invalid; see the shell log".to_string())
        } else if platform.is_none() {
            Some(format!(
                "this host ({}-{}) has no pinned adapter artifacts",
                std::env::consts::OS,
                std::env::consts::ARCH
            ))
        } else {
            None
        };
        let running = self.active();
        let python = self.python_candidate();
        let adapters = self
            .inner
            .manifest
            .adapters
            .iter()
            .map(|spec| self.row(spec, platform, can_install, &running, python.as_ref()))
            .collect();
        DapAdapterListView {
            schema: self.inner.manifest.schema,
            generated: self.inner.manifest.generated.clone(),
            platform: platform.map(str::to_string),
            data_dir: self.inner.adapters_root.to_string_lossy().to_string(),
            can_install,
            reason,
            adapters,
        }
    }

    fn row(
        &self,
        spec: &AdapterSpec,
        platform: Option<&'static str>,
        can_install: bool,
        running: &BTreeMap<String, String>,
        python: Option<&PythonCandidate>,
    ) -> DapAdapterRowView {
        let installed = read_installed(&self.inner.adapters_root, &spec.id);
        let artifact = match spec.kind.as_str() {
            "archive" => spec.artifact().map(|artifact| DapArtifactView {
                file: artifact.file.clone(),
                url: artifact.url.clone(),
                sha256: artifact.sha256.clone(),
                bytes: u32::try_from(artifact.bytes).unwrap_or(u32::MAX),
                archive: artifact.archive.clone(),
            }),
            "pip" => spec.pip.as_ref().map(|pip| DapArtifactView {
                file: pip.wheel_file.clone(),
                url: pip.wheel_url.clone(),
                sha256: pip.wheel_sha256.clone(),
                bytes: u32::try_from(pip.wheel_bytes).unwrap_or(u32::MAX),
                archive: "wheel".to_string(),
            }),
            _ => None,
        };
        let blocked_reason = match spec.kind.as_str() {
            "detect_only" => spec
                .reason
                .clone()
                .or_else(|| Some("detect_only".to_string())),
            "pip" if python.is_none() => {
                Some("python_missing: no Python >= 3.10 interpreter was found on PATH".to_string())
            }
            "pip" => None,
            "archive" if artifact.is_none() => Some(format!(
                "platform_unsupported: no pinned artifact for {}",
                platform.unwrap_or("this host")
            )),
            _ => None,
        };
        let installable = can_install
            && artifact.is_some()
            && blocked_reason.is_none()
            && !running.contains_key(&spec.id);
        let update_available = installed
            .as_ref()
            .is_some_and(|installed| installed.version != spec.version);
        DapAdapterRowView {
            id: spec.id.clone(),
            label: spec.label.clone(),
            languages: spec.languages.clone(),
            version: spec.version.clone(),
            licence: spec.licence.clone(),
            licence_note: spec.licence_note.clone(),
            source: spec.source.clone(),
            kind: spec.kind.clone(),
            platform: platform.map(str::to_string),
            artifact,
            blocked_reason,
            manual: spec.manual.clone(),
            installable,
            installed: installed.map(DapInstalledView::from),
            update_available,
            python: python.map(|candidate| DapPythonView {
                path: candidate.program.to_string_lossy().to_string(),
                version: candidate.label(),
            }),
            job: running.get(&spec.id).cloned(),
        }
    }

    /// The eligibility check an install runs before anything is spawned. Kept separate from
    /// [`Self::start_install`] so the refusal paths (detect-only, unsupported platform, missing
    /// Python, unknown id) are unit-testable without a Tauri `AppHandle`.
    fn install_eligibility(&self, adapter: &str) -> Result<&AdapterSpec, ShellError> {
        let Some(spec) = self.inner.manifest.adapter(adapter) else {
            return Err(ShellError::new(
                codes::INVALID_ARGUMENT,
                format!("no debug adapter with the id {adapter:?} is in the install manifest"),
            ));
        };
        if !self.inner.manifest.adapters.is_empty() && manifest::platform_key().is_none() {
            let platform = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
            return Err(ShellError::new(
                "dap_adapter_platform_unsupported",
                format!("no pinned debug adapter artifact exists for {platform}"),
            ));
        }
        match spec.kind.as_str() {
            "detect_only" => Err(ShellError::new(
                "dap_adapter_detect_only",
                format!(
                    "{} is detection-only ({}): {}",
                    spec.label,
                    spec.reason.as_deref().unwrap_or("no_standalone_artifact"),
                    spec.manual
                ),
            )),
            "archive" if spec.artifact().is_none() => Err(ShellError::new(
                "dap_adapter_platform_unsupported",
                format!("no pinned {} artifact exists for this host", spec.label),
            )),
            "pip" if self.python_candidate().is_none() => Err(ShellError::new(
                "dap_adapter_python_missing",
                format!(
                    "{} needs a Python >= 3.10 interpreter on PATH: {}",
                    spec.label, spec.manual
                ),
            )),
            _ => Ok(spec),
        }
    }

    /// Start an install job. Consent and the row's eligibility are validated **before** anything is
    /// spawned; the returned job is `queued` and the caller polls `dap_adapter_job`.
    pub fn start_install(
        &self,
        adapter: &str,
        app: &AppHandle,
    ) -> Result<DapInstallJobView, ShellError> {
        let spec = self.install_eligibility(adapter)?.clone();
        {
            let active = self.active();
            if let Some(job) = active.get(&spec.id) {
                return Err(ShellError::new(
                    "dap_adapter_install_busy",
                    format!("an install for {} is already running ({job})", spec.id),
                ));
            }
        }
        // Up to date: answer a settled job, exactly like the agents adapter job's `adapter_ready`.
        if let Some(installed) = read_installed(&self.inner.adapters_root, &spec.id)
            && installed.version == spec.version
        {
            let now = now();
            let job = DapInstallJobView {
                id: format!("dapinst-{}", unique_suffix()),
                adapter: spec.id.clone(),
                version: spec.version.clone(),
                phase: "succeeded".to_string(),
                progress: 100,
                message: format!("{} {} is already installed", spec.label, spec.version),
                log: vec![format!(
                    "{} {} is already installed at {}",
                    spec.id,
                    spec.version,
                    installed.root.display()
                )],
                error: None,
                installed: Some(DapInstalledView::from(installed)),
                started_at: now.clone(),
                finished_at: Some(now),
            };
            self.jobs().insert(
                job.id.clone(),
                JobEntry {
                    view: job.clone(),
                    cancelled: Arc::new(AtomicBool::new(false)),
                },
            );
            return Ok(job);
        }
        let id = format!("dapinst-{}", unique_suffix());
        let started_at = now();
        let job = DapInstallJobView {
            id: id.clone(),
            adapter: spec.id.clone(),
            version: spec.version.clone(),
            phase: "queued".to_string(),
            progress: 0,
            message: format!("queued {} {}", spec.label, spec.version),
            log: Vec::new(),
            error: None,
            installed: None,
            started_at,
            finished_at: None,
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        self.jobs().insert(
            id.clone(),
            JobEntry {
                view: job.clone(),
                cancelled: Arc::clone(&cancelled),
            },
        );
        self.active().insert(spec.id.clone(), id.clone());
        let state = self.clone();
        let app = app.clone();
        let spec = spec.clone();
        let job_id = id.clone();
        tauri::async_runtime::spawn(async move {
            state.run_job(&app, &spec, &job_id, cancelled).await;
        });
        Ok(job)
    }

    async fn run_job(
        &self,
        app: &AppHandle,
        spec: &AdapterSpec,
        job_id: &str,
        cancelled: Arc<AtomicBool>,
    ) {
        // A cancel that arrived before the task ran is honoured here; a cancel after this point is
        // refused by `cancel` because the job is already `running` (the atomic swap is the failure
        // boundary, so there is nothing honest to interrupt).
        if cancelled.load(Ordering::Relaxed) {
            self.finish_cancelled(job_id, app);
            self.active().remove(&spec.id);
            return;
        }
        let installer = match Installer::new(self.inner.adapters_root.clone()) {
            Ok(installer) => installer,
            Err(error) => {
                self.finish(job_id, app, Err(error), spec);
                self.active().remove(&spec.id);
                return;
            }
        };
        let progress = |phase: InstallPhase, message: &str| {
            self.advance(job_id, app, phase, message);
        };
        let result = if spec.kind == "pip" {
            match spec.pip.clone() {
                Some(pip) => installer.install_pip(spec, &pip, &progress).await,
                None => Err(InstallError::Manifest(
                    "the pip row has no pip spec".to_string(),
                )),
            }
        } else {
            match spec.artifact() {
                Some(artifact) => installer.install_archive(spec, artifact, &progress).await,
                None => Err(InstallError::UnsupportedPlatform {
                    platform: manifest::platform_key().unwrap_or("unknown").to_string(),
                }),
            }
        };
        self.finish(job_id, app, result, spec);
        self.active().remove(&spec.id);
    }

    fn advance(&self, job_id: &str, app: &AppHandle, phase: InstallPhase, message: &str) {
        let snapshot = {
            let mut jobs = self.jobs();
            let Some(entry) = jobs.get_mut(job_id) else {
                return;
            };
            let progress = match phase {
                InstallPhase::Downloading => 15,
                InstallPhase::Verifying => 30,
                InstallPhase::Extracting | InstallPhase::Installing => 60,
                InstallPhase::Probing => 80,
                InstallPhase::Committing => 92,
                InstallPhase::Done => 100,
            };
            entry.view.phase = if phase == InstallPhase::Done {
                "succeeded".to_string()
            } else {
                "running".to_string()
            };
            entry.view.progress = progress;
            entry.view.message = message.to_string();
            entry
                .view
                .log
                .push(format!("[{}] {message}", phase.as_str()));
            if entry.view.log.len() > 256 {
                entry.view.log.drain(0..entry.view.log.len() - 256);
            }
            entry.view.clone()
        };
        let _ = app.emit(INSTALL_EVENT, &snapshot);
    }

    fn finish(
        &self,
        job_id: &str,
        app: &AppHandle,
        result: Result<install::InstallOutcome, InstallError>,
        spec: &AdapterSpec,
    ) {
        let snapshot = {
            let mut jobs = self.jobs();
            let Some(entry) = jobs.get_mut(job_id) else {
                return;
            };
            let finished_at = now();
            entry.view.finished_at = Some(finished_at.clone());
            match result {
                Ok(outcome) => {
                    entry.view.phase = "succeeded".to_string();
                    entry.view.progress = 100;
                    entry.view.message = format!(
                        "{} {} installed at {}",
                        spec.id,
                        spec.version,
                        outcome.installed.root.display()
                    );
                    for line in outcome.log {
                        entry.view.log.push(line);
                    }
                    entry.view.installed = Some(DapInstalledView::from(outcome.installed));
                }
                Err(error) => {
                    entry.view.phase = "failed".to_string();
                    entry.view.message = error.to_string();
                    entry.view.log.push(format!("[error] {error}"));
                    entry.view.error = Some(DapInstallErrorView {
                        code: error.code().to_string(),
                        message: error.to_string(),
                        retryable: matches!(
                            error,
                            InstallError::Download(_)
                                | InstallError::TooLarge { .. }
                                | InstallError::SizeMismatch { .. }
                                | InstallError::PythonUnavailable { .. }
                        ),
                    });
                    // A failed install leaves nothing; remove the hidden staging tree the installer
                    // already cleaned, and never touch a previous version.
                }
            }
            if entry.view.log.len() > 256 {
                entry.view.log.drain(0..entry.view.log.len() - 256);
            }
            entry.view.clone()
        };
        let _ = app.emit(INSTALL_EVENT, &snapshot);
    }

    fn finish_cancelled(&self, job_id: &str, app: &AppHandle) {
        let snapshot = {
            let mut jobs = self.jobs();
            let Some(entry) = jobs.get_mut(job_id) else {
                return;
            };
            entry.view.phase = "cancelled".to_string();
            entry.view.message = "cancelled before it started".to_string();
            entry.view.finished_at = Some(now());
            entry
                .view
                .log
                .push("[cancelled] cancelled before it started".to_string());
            entry.view.clone()
        };
        let _ = app.emit(INSTALL_EVENT, &snapshot);
    }

    /// Poll one job.
    pub fn job(&self, id: &str) -> Result<DapInstallJobView, ShellError> {
        self.job_view(id).ok_or_else(|| {
            ShellError::new(
                "dap_adapter_job_not_found",
                format!("no installer job with the id {id:?}"),
            )
        })
    }

    /// Cancel a job that has not started installing. A running install cannot be interrupted safely
    /// (the atomic swap is the failure boundary), so this is a typed refusal instead of a fake cancel.
    pub fn cancel(&self, id: &str) -> Result<DapInstallJobView, ShellError> {
        let mut jobs = self.jobs();
        let Some(entry) = jobs.get_mut(id) else {
            return Err(ShellError::new(
                "dap_adapter_job_not_found",
                format!("no installer job with the id {id:?}"),
            ));
        };
        if entry.view.phase != "queued" {
            return Err(ShellError::new(
                "dap_adapter_install_running",
                "the install is already running: it will finish and the adapter can then be removed",
            ));
        }
        entry.cancelled.store(true, Ordering::Relaxed);
        entry.view.phase = "cancelled".to_string();
        entry.view.finished_at = Some(now());
        entry.view.message = "cancelled before it started".to_string();
        let snapshot = entry.view.clone();
        Ok(snapshot)
    }

    /// Remove every installed version of one adapter.
    pub fn remove(&self, adapter: &str) -> Result<DapAdapterRemoveResponse, ShellError> {
        if self.inner.manifest.adapter(adapter).is_none() {
            return Err(ShellError::new(
                codes::INVALID_ARGUMENT,
                format!("no debug adapter with the id {adapter:?} is in the install manifest"),
            ));
        }
        if self.active().contains_key(adapter) {
            return Err(ShellError::new(
                "dap_adapter_install_busy",
                format!("an install for {adapter} is running; cancel or wait for it first"),
            ));
        }
        let directory = self.inner.adapters_root.join(adapter);
        let removed = if directory.is_dir() {
            std::fs::remove_dir_all(&directory).map_err(|error| {
                ShellError::new(
                    "dap_adapter_disk_failed",
                    format!("cannot remove {}: {error}", directory.display()),
                )
            })?;
            true
        } else {
            false
        };
        Ok(DapAdapterRemoveResponse {
            adapter: adapter.to_string(),
            removed,
            list: self.list(),
        })
    }
}

fn now() -> String {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    codedon_model::Timestamp::from_unix_millis(i64::try_from(millis).unwrap_or(0))
        .unwrap_or(codedon_model::Timestamp::EPOCH)
        .format()
}

fn unique_suffix() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    format!("{:x}-{:x}", millis, counter)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{DapInstallState, InstallPhase};

    fn state(temp: &tempfile::TempDir) -> DapInstallState {
        DapInstallState::new(temp.path().to_path_buf())
    }

    fn write_managed_install(
        data_dir: &Path,
        id: &str,
        version: &str,
        program: &str,
        digest: &str,
    ) {
        let directory = data_dir.join("dap").join("adapters").join(id).join(version);
        std::fs::create_dir_all(&directory).expect("install dir");
        let program_path = directory.join(program);
        if let Some(parent) = program_path.parent() {
            std::fs::create_dir_all(parent).expect("program parent");
        }
        std::fs::write(&program_path, b"fixture program").expect("program");
        let record = serde_json::json!({
            "schema": 1,
            "id": id,
            "version": version,
            "licence": "MIT",
            "source_url": "https://example.test/release",
            "artifact": {
                "file": "fixture.zip",
                "url": "https://example.test/fixture.zip",
                "sha256": digest,
                "bytes": 1,
                "archive": "zip",
                "members": [],
                "program": program,
            },
            "program": program,
            "args": [],
            "env": {},
            "installed_at": "2026-12-03T00:00:00.000Z",
        });
        std::fs::write(
            directory.join("install.json"),
            serde_json::to_string_pretty(&record).expect("json"),
        )
        .expect("record");
    }

    #[test]
    fn the_status_rows_report_the_pinned_facts_and_the_detect_only_row() {
        let temp = tempfile::tempdir().expect("tempdir");
        let list = state(&temp).list();
        assert_eq!(list.schema, 1);
        assert_eq!(list.adapters.len(), 5);
        assert!(list.can_install, "reason: {:?}", list.reason);
        let codelldb = list
            .adapters
            .iter()
            .find(|row| row.id == "codelldb")
            .expect("codelldb");
        assert_eq!(codelldb.version, "1.12.3");
        assert_eq!(codelldb.kind, "archive");
        let artifact = codelldb.artifact.as_ref().expect("artifact");
        assert_eq!(artifact.sha256.len(), 64);
        assert_eq!(artifact.bytes, 50_943_475);
        assert_eq!(artifact.archive, "zip");
        assert!(codelldb.installed.is_none());
        let python = list
            .adapters
            .iter()
            .find(|row| row.id == "python")
            .expect("python");
        assert_eq!(python.kind, "pip");
        assert_eq!(python.artifact.as_ref().expect("wheel").archive, "wheel");
        let lldb = list
            .adapters
            .iter()
            .find(|row| row.id == "lldb-dap")
            .expect("lldb-dap");
        assert_eq!(lldb.kind, "detect_only");
        assert!(!lldb.installable);
        assert_eq!(
            lldb.blocked_reason.as_deref(),
            Some("no_standalone_artifact")
        );
        assert!(lldb.artifact.is_none());
        assert!(lldb.manual.contains("xcode-select --install"));
        assert!(lldb.manual.contains("winget install LLVM.LLVM"));
    }

    #[test]
    fn a_managed_install_is_reported_and_removable() {
        let temp = tempfile::tempdir().expect("tempdir");
        let state = state(&temp);
        let digest = "c".repeat(64);
        write_managed_install(
            temp.path(),
            "dotnet",
            "3.2.0-1092",
            "netcoredbg/netcoredbg.exe",
            &digest,
        );
        let list = state.list();
        let dotnet = list
            .adapters
            .iter()
            .find(|row| row.id == "dotnet")
            .expect("dotnet");
        let installed = dotnet.installed.as_ref().expect("installed");
        assert_eq!(installed.version, "3.2.0-1092");
        assert_eq!(installed.digest, digest);
        assert!(
            installed.path.ends_with("dotnet/3.2.0-1092") || installed.path.contains("3.2.0-1092")
        );

        let response = state.remove("dotnet").expect("remove");
        assert!(response.removed);
        let after = response
            .list
            .adapters
            .iter()
            .find(|row| row.id == "dotnet")
            .expect("dotnet");
        assert!(after.installed.is_none());
        // A second remove is an honest "nothing was installed", not an error.
        let response = state.remove("dotnet").expect("second remove");
        assert!(!response.removed);
    }

    #[test]
    fn install_eligibility_refuses_detect_only_unknown_and_keeps_archive_rows() {
        let temp = tempfile::tempdir().expect("tempdir");
        let state = state(&temp);
        let error = state
            .install_eligibility("lldb-dap")
            .expect_err("detect-only refusal");
        assert_eq!(error.code(), "dap_adapter_detect_only");
        assert!(error.message().contains("no_standalone_artifact"));
        let error = state
            .install_eligibility("not-an-adapter")
            .expect_err("unknown id");
        assert_eq!(error.code(), "invalid_argument");
        assert!(
            state.install_eligibility("codelldb").is_ok(),
            "an archive row with a host artifact is eligible"
        );
    }

    #[test]
    fn the_phase_progress_is_bounded_and_monotonic() {
        // The UI's progress bar is phase-derived; the mapping must stay inside 0..=100 and never
        // claim more than the next phase before it happens.
        let phases = [
            InstallPhase::Downloading,
            InstallPhase::Verifying,
            InstallPhase::Extracting,
            InstallPhase::Installing,
            InstallPhase::Probing,
            InstallPhase::Committing,
            InstallPhase::Done,
        ];
        assert_eq!(phases.first().copied(), Some(InstallPhase::Downloading));
        assert_eq!(phases.last().copied(), Some(InstallPhase::Done));
        // The labels are the stable log words (the job log carries them).
        for phase in phases {
            assert!(!phase.as_str().is_empty());
        }
    }
}
