//! The engine's staged-workspace composition root (phase B3): `/v1/stages` over
//! `codedon-core::stage`.
//!
//! `stage.json` is the truth and the `sandbox_stages` row is its index (S2). This module therefore
//! always loads the manifest before answering a detail/diff/apply request, and only ever treats
//! the row as a list projection. The measured tier/backend/limitations a `StageView` carries come
//! from [`codedon_core::stage::probe`] — a real six-row measurement cached per engine run — never
//! from configuration (the research's "the badge must not lie" rule).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use codedon_api::{
    ErrorCode, StageApplyRequest, StageApplyResponse, StageCreateRequest, StageDiffQuery,
    StageDiffResponse, StageDiscardResponse, StageListResponse, StageProbeResponse, StageProbeRow,
    StageRefreshResponse, StageView,
};
use codedon_core::stage::{
    self, ApplyOutcome, CopyMode, ProbeReport, STAGE_MAX_BYTES, STAGE_MAX_FILES, STAGE_SKIP_DIRS,
    Stage, StageError, StageKind, StageManifest,
};
use codedon_model::{AbsolutePath, WorkspaceId};
use codedon_storage::{ReadOnly, Write, WriteHandle};
use tracing::warn;

use crate::b3::now;

/// The largest number of stages a list route returns (the contract has no page parameter).
pub const MAX_STAGE_PAGE: usize = 100;

/// The engine-side stage service: the manifest store, the row index, the probe cache and the SSE
/// publication.
pub struct StageService {
    core: Arc<codedon_core::Core>,
    data_dir: PathBuf,
    writer: Option<WriteHandle>,
    probe: Mutex<Option<Arc<ProbeReport>>>,
}

impl std::fmt::Debug for StageService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("StageService")
            .field("data_dir", &self.data_dir)
            .finish_non_exhaustive()
    }
}

impl StageService {
    /// Build the service. The probe runs lazily (the first view/detail/probe request) because it
    /// opens a real child process and a control TCP connection.
    #[must_use]
    pub fn new(core: Arc<codedon_core::Core>, writer: Option<WriteHandle>) -> Arc<Self> {
        Arc::new(Self {
            data_dir: PathBuf::from(core.data_dir().as_str()),
            core,
            writer,
            probe: Mutex::new(None),
        })
    }

    /// The cached measured probe, running it once when absent.
    pub async fn probe_report(&self) -> Arc<ProbeReport> {
        if let Ok(guard) = self.probe.lock()
            && let Some(report) = guard.as_ref()
        {
            return Arc::clone(report);
        }
        let data = self.data_dir.clone();
        let report = tokio::task::spawn_blocking(move || stage::probe(&data))
            .await
            .unwrap_or_else(|error| {
                warn!(error = %error, "stages.probe_join_failed");
                ProbeReport {
                    rows: Vec::new(),
                    tier: codedon_model::SandboxTier::T0,
                    backend: "unmeasured".to_string(),
                    capabilities: codedon_core::stage::StageCapabilities {
                        fs: false,
                        network_denied: false,
                        process_limits: false,
                    },
                    limitations: vec!["the probe could not run".to_string()],
                    measured_at: now().format(),
                }
            });
        let report = Arc::new(report);
        if let Ok(mut guard) = self.probe.lock() {
            *guard = Some(Arc::clone(&report));
        }
        report
    }

    /// `GET /v1/stages`.
    pub async fn list(&self) -> Result<StageListResponse, ErrorCode> {
        let report = self.probe_report().await;
        let rows = self.rows()?;
        let stages = rows.iter().map(|record| view(record, &report)).collect();
        Ok(StageListResponse { stages })
    }

    /// `GET /v1/stages/{id}`.
    ///
    /// The detail route is the one place the row is converged from the truth: the manifest is
    /// re-read and `changed` is recomputed from the stage tree, so the Changes panel never shows a
    /// stale counter after the operator (or an agent) edited a staged file.
    pub async fn get(&self, id: &str) -> Result<StageView, ErrorCode> {
        let record = self.require(id)?;
        let report = self.probe_report().await;
        let data = self.data_dir.clone();
        let stage_id = id.to_string();
        let live = tokio::task::spawn_blocking(move || {
            let stage = stage::load_stage(&data, &stage_id).ok()?;
            let changed = u64::try_from(stage::changed_paths(&stage).len()).unwrap_or(u64::MAX);
            Some((stage, changed))
        })
        .await
        .map_err(|_| ErrorCode::Internal)?;
        let record = match live {
            Some((stage, changed)) => {
                let workspace = record.workspace_id.clone();
                self.persist(&stage, workspace, changed)
                    .await
                    .unwrap_or(record)
            }
            None => record,
        };
        Ok(view(&record, &report))
    }

    /// `POST /v1/stages`.
    pub async fn create(&self, request: &StageCreateRequest) -> Result<StageView, ErrorCode> {
        let workspace = self.workspace(&request.root)?;
        if !workspace.trusted {
            return Err(ErrorCode::WorkspaceNotTrusted);
        }
        let root = PathBuf::from(workspace.root.path().as_str());
        let data = self.data_dir.clone();
        let label = request.label.clone();
        let created = tokio::task::spawn_blocking(move || stage::create_stage(&data, &root, label))
            .await
            .map_err(|_| ErrorCode::Internal)?
            .map_err(stage_error)?;
        let record = self
            .persist(&created, Some(workspace.id.clone()), 0)
            .await?;
        self.publish(&record, "created", None);
        self.audit(
            "stage.create",
            serde_json::json!({
                "stage": record.id,
                "workspace": workspace.id.as_str(),
                "kind": record.kind,
                "files": record.files,
                "bytes": record.bytes,
            }),
        )
        .await;
        let report = self.probe_report().await;
        Ok(view(&record, &report))
    }

    /// `DELETE /v1/stages/{id}`: remove the tree and the index row; never the root.
    pub async fn discard(&self, id: &str) -> Result<StageDiscardResponse, ErrorCode> {
        let record = self.require(id)?;
        let data = self.data_dir.clone();
        let stage_id = id.to_string();
        tokio::task::spawn_blocking(move || {
            let loaded = stage::load_stage(&data, &stage_id);
            match loaded {
                Ok(stage) => stage::discard_stage(&stage),
                // The tree is already gone; removing the index row is the remaining work.
                Err(StageError::NotFound { .. }) => Ok(()),
                Err(error) => Err(error),
            }
        })
        .await
        .map_err(|_| ErrorCode::Internal)?
        .map_err(stage_error)?;
        if let Some(writer) = &self.writer {
            let _ = writer
                .execute(Write::DeleteStage(
                    codedon_storage::OpaqueId::parse(id.to_string())
                        .map_err(|_| ErrorCode::Internal)?,
                ))
                .await;
        }
        self.publish_deleted(&record);
        self.audit("stage.discard", serde_json::json!({ "stage": id }))
            .await;
        Ok(StageDiscardResponse {
            stage: id.to_string(),
            root_unchanged: true,
        })
    }

    /// `GET /v1/stages/{id}/diff`.
    pub async fn diff(
        &self,
        id: &str,
        query: &StageDiffQuery,
    ) -> Result<StageDiffResponse, ErrorCode> {
        self.require(id)?;
        let data = self.data_dir.clone();
        let stage_id = id.to_string();
        let filter = query.paths.clone();
        let (mut files, files_truncated, hunks_truncated) =
            tokio::task::spawn_blocking(move || {
                let stage = stage::load_stage(&data, &stage_id).map_err(stage_error)?;
                Ok::<_, ErrorCode>(stage::diff(&stage))
            })
            .await
            .map_err(|_| ErrorCode::Internal)??;
        if let Some(filter) = filter {
            let wanted: BTreeSet<&str> = filter
                .split(',')
                .map(str::trim)
                .filter(|path| !path.is_empty())
                .collect();
            files.retain(|file| {
                file.new_path
                    .as_ref()
                    .or(file.old_path.as_ref())
                    .is_some_and(|path| wanted.contains(path.as_str()))
            });
        }
        Ok(StageDiffResponse {
            files,
            files_truncated,
            hunks_truncated,
        })
    }

    /// `POST /v1/stages/{id}/apply`.
    pub async fn apply(
        &self,
        id: &str,
        request: &StageApplyRequest,
    ) -> Result<StageApplyResponse, ErrorCode> {
        let record = self.require(id)?;
        let accept = accept_set(request)?;
        let data = self.data_dir.clone();
        let stage_id = id.to_string();
        let (stage, outcome) = tokio::task::spawn_blocking(move || {
            let mut stage = stage::load_stage(&data, &stage_id).map_err(stage_error)?;
            let outcome = stage::apply_stage(&mut stage, accept.as_ref()).map_err(stage_error)?;
            Ok::<_, ErrorCode>((stage, outcome))
        })
        .await
        .map_err(|_| ErrorCode::Internal)??;
        let updated = self.persist(&stage, record.workspace_id.clone(), 0).await?;
        let root_unchanged = outcome.applied.is_empty() && outcome.deleted.is_empty();
        self.publish(&updated, "applied", None);
        self.audit(
            "stage.apply",
            serde_json::json!({
                "stage": updated.id,
                "workspace": updated.workspace_id.as_ref().map(WorkspaceId::as_str),
                "applied": outcome.applied.len(),
                "deleted": outcome.deleted.len(),
                "unchanged": outcome.unchanged.len(),
                "root_unchanged": root_unchanged,
            }),
        )
        .await;
        let report = self.probe_report().await;
        Ok(StageApplyResponse {
            stage: view(&updated, &report),
            applied: outcome.applied,
            unchanged: outcome.unchanged,
            deleted: outcome.deleted,
            root_unchanged,
        })
    }

    /// `POST /v1/stages/{id}/refresh`: pull root edits into a copy stage.
    ///
    /// A git-worktree stage is pinned to `HEAD` and reports `supported:false` with the reason; a
    /// copy stage re-syncs every root path under the same caps as creation and reports the paths
    /// edited on both sides as `conflicts` (the operator resolves them by editing the stage).
    pub async fn refresh(&self, id: &str) -> Result<StageRefreshResponse, ErrorCode> {
        let record = self.require(id)?;
        let report = self.probe_report().await;
        let data = self.data_dir.clone();
        let stage_id = id.to_string();
        let (supported, reason, conflicts, updated) = tokio::task::spawn_blocking(move || {
            let mut stage = stage::load_stage(&data, &stage_id).map_err(stage_error)?;
            if stage.manifest.kind != StageKind::Copy {
                return Ok::<_, ErrorCode>((
                    false,
                    Some(
                        "refresh is not supported: a git-worktree stage is pinned to HEAD; \
                         create a new stage to see later root edits"
                            .to_string(),
                    ),
                    Vec::new(),
                    stage,
                ));
            }
            let conflicts = refresh_copy(&mut stage).map_err(stage_error)?;
            Ok((true, None, conflicts, stage))
        })
        .await
        .map_err(|_| ErrorCode::Internal)??;
        let changed = u64::try_from(stage::changed_paths(&updated).len()).unwrap_or(u64::MAX);
        let record = self
            .persist(&updated, record.workspace_id.clone(), changed)
            .await?;
        self.publish(&record, "refreshed", None);
        self.audit(
            "stage.refresh",
            serde_json::json!({ "stage": record.id, "supported": supported }),
        )
        .await;
        Ok(StageRefreshResponse {
            supported,
            reason,
            conflicts,
            stage: view(&record, &report),
        })
    }

    /// `POST /v1/stages/{id}/probe`: measure again and answer with the fresh rows.
    pub async fn probe(&self) -> Result<StageProbeResponse, ErrorCode> {
        let data = self.data_dir.clone();
        let report = tokio::task::spawn_blocking(move || stage::probe(&data))
            .await
            .map_err(|_| ErrorCode::Internal)?;
        let report = Arc::new(report);
        if let Ok(mut guard) = self.probe.lock() {
            *guard = Some(Arc::clone(&report));
        }
        Ok(probe_response(&report))
    }

    /// The most stage index ids one orphan pass loads; a full page refuses the pass.
    pub const STAGE_IDS_SCAN_LIMIT: usize = 4_096;

    /// Bounded startup/idle orphan repair: remove stage trees no index row names and drop index
    /// rows whose tree is gone. `stage.json` stays truth; the row is only an index.
    ///
    /// The pass refuses to guess when the id page is full (a missing id would then be
    /// indistinguishable from one beyond the page, and deleting a live tree is unacceptable).
    pub async fn reap_orphans(
        &self,
        grace: std::time::Duration,
    ) -> Result<stage::StageReapReport, ErrorCode> {
        let ids = ReadOnly::open(self.core.data_dir())
            .map_err(|_| ErrorCode::Internal)?
            .stage_ids(Self::STAGE_IDS_SCAN_LIMIT)
            .map_err(|_| ErrorCode::Internal)?;
        if ids.len() >= Self::STAGE_IDS_SCAN_LIMIT {
            return Err(ErrorCode::Internal);
        }
        let known: BTreeSet<String> = ids.into_iter().collect();
        let data = self.data_dir.clone();
        let known_for_scan = known.clone();
        let report =
            tokio::task::spawn_blocking(move || stage::reap_orphans(&data, &known_for_scan, grace))
                .await
                .map_err(|_| ErrorCode::Internal)?
                .map_err(stage_error)?;
        for id in &report.missing_trees {
            if let Some(writer) = &self.writer
                && let Ok(opaque) = codedon_storage::OpaqueId::parse(id.clone())
            {
                let _ = writer.execute(Write::DeleteStage(opaque)).await;
            }
        }
        Ok(report)
    }

    fn rows(&self) -> Result<Vec<codedon_storage::StageRecord>, ErrorCode> {
        ReadOnly::open(self.core.data_dir())
            .map_err(|_| ErrorCode::Internal)?
            .stages(MAX_STAGE_PAGE)
            .map_err(|_| ErrorCode::Internal)
    }

    fn require(&self, id: &str) -> Result<codedon_storage::StageRecord, ErrorCode> {
        ReadOnly::open(self.core.data_dir())
            .map_err(|_| ErrorCode::Internal)?
            .stage(id)
            .map_err(|_| ErrorCode::Internal)?
            .ok_or(ErrorCode::StageNotFound)
    }

    fn workspace(&self, root: &str) -> Result<codedon_model::Workspace, ErrorCode> {
        let id = WorkspaceId::parse(root).map_err(|_| ErrorCode::InvalidRequest)?;
        self.core
            .workspace(&id)
            .map_err(|_| ErrorCode::WorkspaceNotFound)
    }

    /// Persist the `stage.json` index row from the manifest (the manifest is already on disk).
    async fn persist(
        &self,
        stage: &Stage,
        workspace: Option<WorkspaceId>,
        changed: u64,
    ) -> Result<codedon_storage::StageRecord, ErrorCode> {
        let manifest = &stage.manifest;
        let record = record_from_manifest(manifest, workspace, changed)?;
        if let Some(writer) = &self.writer
            && let Err(error) = writer.execute(Write::UpsertStage(record.clone())).await
        {
            warn!(code = error.code(), error = %error, "stages.index_write_failed");
        }
        Ok(record)
    }

    fn publish(&self, record: &codedon_storage::StageRecord, detail: &str, note: Option<String>) {
        let payload = codedon_model::StageEventPayload {
            stage: record.id.clone(),
            workspace: record.workspace_id.clone(),
            status: record.status.clone(),
            files: record.files,
            changed: record.changed,
            detail: note.or_else(|| Some(detail.to_string())),
        };
        let _ = self.core.bus().publish_event(
            codedon_model::EventType::StageChanged,
            record.workspace_id.clone(),
            codedon_model::EventPayload::Stage(payload),
        );
    }

    fn publish_deleted(&self, record: &codedon_storage::StageRecord) {
        let payload = codedon_model::StageEventPayload {
            stage: record.id.clone(),
            workspace: record.workspace_id.clone(),
            status: "deleted".to_string(),
            files: 0,
            changed: 0,
            detail: Some("discarded; the root was not touched".to_string()),
        };
        let _ = self.core.bus().publish_event(
            codedon_model::EventType::StageChanged,
            record.workspace_id.clone(),
            codedon_model::EventPayload::Stage(payload),
        );
    }

    async fn audit(&self, kind: &str, detail: serde_json::Value) {
        if let Some(writer) = &self.writer {
            let record = codedon_storage::AuditRecord {
                at: now(),
                kind: kind.to_string(),
                detail: Some(detail),
                session_id: None,
            };
            let _ = writer.execute(Write::AppendAudit(record)).await;
        }
    }
}

fn accept_set(request: &StageApplyRequest) -> Result<Option<BTreeSet<String>>, ErrorCode> {
    let mut selected: BTreeSet<String> = request.paths.iter().cloned().collect();
    let mut has_decisions = false;
    for decision in &request.decisions {
        has_decisions = true;
        match decision.decision.as_str() {
            "accept" => {
                selected.insert(decision.path.clone());
            }
            "skip" => {
                selected.remove(&decision.path);
            }
            _ => return Err(ErrorCode::StageApplyRefused),
        }
    }
    if selected.is_empty() && !has_decisions && request.paths.is_empty() {
        return Ok(None);
    }
    if !request.decisions.is_empty()
        && request.decisions.iter().all(|row| row.decision == "skip")
        && !request.paths.is_empty()
    {
        // An explicit path list with only skip decisions selects nothing.
        return Ok(Some(BTreeSet::new()));
    }
    Ok(Some(selected))
}

fn view(record: &codedon_storage::StageRecord, report: &ProbeReport) -> StageView {
    StageView {
        id: record.id.clone(),
        workspace: record.workspace_id.as_ref().map(ToString::to_string),
        root: record
            .workspace_id
            .as_ref()
            .map(|id| format!("workspace:{id}"))
            .unwrap_or_else(|| "workspace:local".to_string()),
        kind: record.kind.clone(),
        status: record.status.clone(),
        files: record.files,
        bytes: record.bytes,
        changed: record.changed,
        copy_mode: record.copy_mode.clone(),
        label: record.label.clone(),
        created_at: record.created_at.format(),
        applied_at: record.applied_at.map(codedon_model::Timestamp::format),
        tier: report.tier.as_str().to_string(),
        backend: report.backend.clone(),
        limitations: report.limitations.clone(),
    }
}

fn probe_response(report: &ProbeReport) -> StageProbeResponse {
    StageProbeResponse {
        rows: report
            .rows
            .iter()
            .map(|row| StageProbeRow {
                id: row.id.clone(),
                expected: row.expected.clone(),
                observed: row.observed.clone(),
                pass: row.pass,
                detail: row.detail.clone(),
            })
            .collect(),
        tier: report.tier.as_str().to_string(),
        backend: report.backend.clone(),
        capabilities: codedon_api::StageCapabilities {
            fs: report.capabilities.fs,
            network_denied: report.capabilities.network_denied,
            process_limits: report.capabilities.process_limits,
        },
        limitations: report.limitations.clone(),
        measured_at: report.measured_at.clone(),
    }
}

fn record_from_manifest(
    manifest: &StageManifest,
    workspace: Option<WorkspaceId>,
    changed: u64,
) -> Result<codedon_storage::StageRecord, ErrorCode> {
    let root_path = AbsolutePath::parse(&manifest.root).map_err(|_| ErrorCode::Internal)?;
    let created_at =
        codedon_model::Timestamp::parse(&manifest.created_at).map_err(|_| ErrorCode::Internal)?;
    let applied_at = match manifest.applied_at.as_deref() {
        Some(applied_at) => {
            Some(codedon_model::Timestamp::parse(applied_at).map_err(|_| ErrorCode::Internal)?)
        }
        None => None,
    };
    Ok(codedon_storage::StageRecord {
        id: manifest.id.clone(),
        workspace_id: workspace,
        root_path,
        kind: manifest.kind.as_str().to_string(),
        status: manifest.status.as_str().to_string(),
        files: manifest.files,
        bytes: manifest.bytes,
        changed,
        copy_mode: Some(copy_mode_str(manifest.copy_mode).to_string()),
        label: None,
        created_at,
        updated_at: now(),
        applied_at,
    })
}

fn copy_mode_str(mode: CopyMode) -> &'static str {
    match mode {
        CopyMode::Worktree => "worktree",
        CopyMode::Reflink => "reflink",
        CopyMode::Copy => "copy",
    }
}

/// Map a stage failure onto the closed error vocabulary.
fn stage_error(error: StageError) -> ErrorCode {
    match error {
        StageError::NotFound { .. } => ErrorCode::StageNotFound,
        StageError::TooLarge { .. } => ErrorCode::StageTooLarge,
        StageError::Create(_) | StageError::Io(_) => ErrorCode::StageCreateFailed,
        StageError::StaleRoot { .. } => ErrorCode::StageStaleRoot,
        StageError::Applying => ErrorCode::StageApplying,
        StageError::ApplyRollback { .. } => ErrorCode::StageApplyRollback,
        StageError::RefreshUnsupported { .. } => ErrorCode::StageRefreshUnsupported,
        StageError::Refused(message) => {
            if message.contains("secret") || message.contains("credential") {
                ErrorCode::StageSensitiveFile
            } else if message.contains("binary") || message.contains("UTF-8") {
                ErrorCode::StageBinaryFile
            } else if message.contains("MiB") || message.contains("bytes") {
                ErrorCode::StageFileTooLarge
            } else {
                ErrorCode::StageApplyRefused
            }
        }
        StageError::Confine(_) => ErrorCode::StageInvalidPath,
    }
}

/// Re-sync a copy stage from its root. Returns the paths edited on both sides.
fn refresh_copy(stage: &mut Stage) -> Result<Vec<String>, StageError> {
    let root = PathBuf::from(&stage.manifest.root);
    let tree = stage.tree.clone();
    let mut conflicts = Vec::new();
    let mut baseline = stage.manifest.baseline.clone();
    let mut seen = BTreeSet::new();
    walk(root.as_path(), &mut |path| {
        let relative = path
            .strip_prefix(&root)
            .map_err(|_| StageError::Io("refresh walked outside the root".to_string()))?
            .to_string_lossy()
            .replace('\\', "/");
        if stage::is_internal(&relative) {
            return Ok(());
        }
        let stage_path = tree.join(relative.replace('/', std::path::MAIN_SEPARATOR_STR));
        let root_hash = stage::sha256_file(path);
        let baseline_hash = baseline.get(&relative).cloned();
        let stage_hash = stage::sha256_file(&stage_path);
        seen.insert(relative.clone());
        match (stage_hash, root_hash) {
            (Some(stage_hash), Some(root_hash)) => {
                if stage_hash == root_hash {
                    baseline.insert(relative, root_hash);
                } else if baseline_hash.as_deref() == Some(stage_hash.as_str()) {
                    // Only the root moved: pull it into the stage.
                    if let Some(parent) = stage_path.parent() {
                        std::fs::create_dir_all(parent)
                            .map_err(|error| StageError::Io(error.to_string()))?;
                    }
                    std::fs::copy(path, &stage_path)
                        .map_err(|error| StageError::Io(error.to_string()))?;
                    baseline.insert(relative, root_hash);
                } else if baseline_hash.as_deref() != Some(root_hash.as_str()) {
                    conflicts.push(relative.clone());
                }
            }
            (Some(stage_hash), None) => {
                // Deleted from the root after staging; keep a stage edit, otherwise drop it.
                if baseline_hash.as_deref() == Some(stage_hash.as_str()) {
                    let _ = std::fs::remove_file(&stage_path);
                    baseline.remove(&relative);
                } else {
                    conflicts.push(relative.clone());
                }
            }
            (None, Some(root_hash)) => {
                // New in the root (or deleted in the stage): copy it in unless the stage deleted
                // a path the root also changed.
                if baseline_hash.is_some() {
                    conflicts.push(relative.clone());
                } else {
                    if let Some(parent) = stage_path.parent() {
                        std::fs::create_dir_all(parent)
                            .map_err(|error| StageError::Io(error.to_string()))?;
                    }
                    std::fs::copy(path, &stage_path)
                        .map_err(|error| StageError::Io(error.to_string()))?;
                    baseline.insert(relative, root_hash);
                }
            }
            (None, None) => {}
        }
        Ok(())
    })?;
    // Paths the stage deleted stay deleted unless the root changed them (reported above).
    stage.manifest.deleted.retain(|path| !seen.contains(path));
    stage.manifest.baseline = baseline;
    let (files, bytes) = tree_size(&tree)?;
    stage.manifest.files = files;
    stage.manifest.bytes = bytes;
    if files > STAGE_MAX_FILES || bytes > STAGE_MAX_BYTES {
        return Err(StageError::TooLarge { files, bytes });
    }
    write_manifest(stage)?;
    Ok(conflicts)
}

fn tree_size(tree: &Path) -> Result<(u64, u64), StageError> {
    let mut files = 0u64;
    let mut bytes = 0u64;
    walk(tree, &mut |path| {
        if let Ok(metadata) = std::fs::metadata(path)
            && metadata.is_file()
        {
            files += 1;
            bytes += metadata.len();
        }
        Ok(())
    })?;
    Ok((files, bytes))
}

fn write_manifest(stage: &Stage) -> Result<(), StageError> {
    let path = stage.dir.join("stage.json");
    let text = serde_json::to_string_pretty(&stage.manifest)
        .map_err(|error| StageError::Io(error.to_string()))?;
    std::fs::write(&path, text).map_err(|error| StageError::Io(error.to_string()))
}

fn walk(
    directory: &Path,
    visit: &mut dyn FnMut(&Path) -> Result<(), StageError>,
) -> Result<(), StageError> {
    let entries =
        std::fs::read_dir(directory).map_err(|error| StageError::Io(error.to_string()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let file_type = entry
            .file_type()
            .map_err(|error| StageError::Io(error.to_string()))?;
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            if STAGE_SKIP_DIRS.contains(&name.as_str()) || name == ".git" || name == ".codedon" {
                continue;
            }
            walk(&path, visit)?;
        } else if file_type.is_file() {
            visit(&path)?;
        }
    }
    Ok(())
}

/// The engine's job-facing stage record helper: a stage is "applying" while the engine writes.
#[must_use]
pub fn json_stage_error(error: &StageError) -> serde_json::Value {
    serde_json::json!({ "message": error.to_string() })
}

/// The stage manifest's status string (for logs; the wire uses the row's projection).
#[must_use]
pub fn status_of(manifest: &StageManifest) -> &'static str {
    manifest.status.as_str()
}

/// The `ApplyOutcome` helper for tests and logs.
#[must_use]
pub fn outcome_counts(outcome: &ApplyOutcome) -> (usize, usize, usize) {
    (
        outcome.applied.len(),
        outcome.unchanged.len(),
        outcome.deleted.len(),
    )
}

#[cfg(test)]
mod tests {
    use super::StageService;
    use codedon_model::{AbsolutePath, Timestamp};
    use codedon_storage::{ReadOnly, Storage, Write};
    use std::sync::Arc;

    fn stamp() -> Timestamp {
        super::now()
    }

    /// Startup/idle repair: a tree without a row is removed, and a row without a tree is dropped;
    /// the pass is bounded and never touches a root.
    #[tokio::test]
    async fn orphan_stage_trees_and_rows_are_reaped() {
        let temp = tempfile::tempdir().expect("temp");
        let data_dir = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("data dir");
        let storage = Storage::open(&data_dir).expect("storage");
        let writer = storage.writer().clone();
        let core =
            codedon_core::Core::start(codedon_core::CoreConfig::new(data_dir.clone(), stamp()))
                .expect("core");
        let service = StageService::new(Arc::clone(&core), Some(writer.clone()));
        // A tree with no index row.
        let stages_dir = std::path::PathBuf::from(data_dir.as_str()).join("stages");
        std::fs::create_dir_all(stages_dir.join("stage-orphan").join("tree")).expect("orphan tree");
        // An index row with no tree.
        writer
            .execute(Write::UpsertStage(codedon_storage::StageRecord {
                id: "stage-rowonly".to_string(),
                workspace_id: None,
                root_path: AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("root"),
                kind: "copy".to_string(),
                status: "ready".to_string(),
                files: 1,
                bytes: 1,
                changed: 0,
                copy_mode: Some("copy".to_string()),
                label: None,
                created_at: stamp(),
                updated_at: stamp(),
                applied_at: None,
            }))
            .await
            .expect("stage row");
        let report = service
            .reap_orphans(std::time::Duration::ZERO)
            .await
            .expect("reap");
        assert_eq!(report.orphan_dirs, vec!["stage-orphan".to_string()]);
        assert_eq!(report.missing_trees, vec!["stage-rowonly".to_string()]);
        assert!(!stages_dir.join("stage-orphan").exists());
        let row = ReadOnly::open(&data_dir)
            .expect("read")
            .stage("stage-rowonly")
            .expect("query");
        assert!(row.is_none(), "the missing-tree row is dropped");
    }
}
