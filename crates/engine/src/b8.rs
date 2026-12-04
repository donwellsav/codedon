//! Phase B8.7's composition root: projects, clones/repos and scrapbooks — the library → project →
//! artifact loop.
//!
//! # The three records
//!
//! * a **project** is a stored definition (`spec`) plus a destination directory under a registered
//!   workspace and the artifact files a build produced. A build is a native durable job: the
//!   library's scaffold runs in a blocking task, the job settles, the record stores the artifact
//!   digest;
//! * a **clone** is a real `git clone` under `<data>/b8/clones/<name>`; pull is
//!   `fetch` + `merge --ff-only`, checkout is `git checkout <validated ref>`; each is argv-only
//!   (no shell) and confined to that directory;
//! * a **scrapbook** is a native catalogue of one registered workspace directory: path, size,
//!   SHA-256, language and the root licence for every file, plus a generated Markdown report, a
//!   real PDF report (the same typed document) and a deterministic STORE zip.
//!
//! # Where the truth lives
//!
//! The built project tree and the clone directory are the truth; the row in
//! `<data>/b8/records.json` is the index (the same "files are truth, the row is the index" rule
//! phases B3/B5 use). The index is written atomically (temp file + rename) so a crash leaves the
//! previous complete index, never a half-written one. This is deliberate: the old engine's
//! `projects`/`scrapbooks` rows were a store of *definitions*, and the build outputs were always
//! files beside them.
//!
//! # Confinement and trust
//!
//! Every workspace id goes through [`B5Runtime::scaffold_root`], which refuses an unknown or
//! untrusted workspace. A project name is a `[A-Za-z0-9_-]` directory component joined below that
//! root (never a client path); a scrapbook `path` is a normalised workspace-relative path that
//! cannot ascend. Clone names are derived from the URL and validated the same way; clone
//! directories are always below `<data>/b8/clones`, never a caller path.
//!
//! # The scrapbook report
//!
//! A catalogue's report is one typed document rendered two ways (`src/scrapbook_report.rs`): the
//! Markdown artifact cached beside the catalogue (`report.md`) and `GET
//! /v1/scrapbooks/{id}/report.pdf`, rendered on demand by the in-process `pdf-writer` renderer —
//! no browser, no child process, deterministic bytes, with its SHA-256 answered as the `ETag`.
//! B8.7's dated `report_pdf_unavailable` refusal is retired.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use codedon_api::{
    CloneCheckoutRequest, CloneCheckoutResponse, CloneCreateRequest, CloneDeleteResponse,
    CloneJobResponse, CloneListResponse, ClonePullRequest, CloneView, ErrorCode,
    ProjectActionRequest, ProjectArtifactView, ProjectBuildResponse, ProjectBuildView,
    ProjectCreateRequest, ProjectDeleteResponse, ProjectLicenceBundleRequest,
    ProjectLicenceBundleResponse, ProjectListResponse, ProjectSpecRequest, ProjectSpecResponse,
    ProjectSpecView, ProjectUpdateRequest, ProjectView, RepoImportRequest, RepoImportResponse,
    RepoIndexCreateRequest, RepoIndexDeleteResponse, RepoIndexListResponse, RepoIndexQuery,
    RepoIndexResponse, RepoIndexView, ScrapbookAddRequest, ScrapbookCreateRequest,
    ScrapbookDeleteResponse, ScrapbookEntryView, ScrapbookGetResponse, ScrapbookImportRequest,
    ScrapbookListResponse, ScrapbookRemoveRequest, ScrapbookView,
};
use codedon_jobs::runner::NativeJob;
use codedon_model::{JobPhase, Timestamp};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::b3::{JobService, now};
use crate::b5::B5Runtime;
use crate::scrapbook_report::{MAX_REPORT_ENTRIES, ReportEntry, ScrapbookReport};

/// The old contract's pick cap for one project.
pub const MAX_PROJECT_PICKS: usize = 24;
/// The most entries one scrapbook catalogue holds.
pub const MAX_SCRAPBOOK_ENTRIES: usize = 20_000;
/// The most entries one `GET /v1/scrapbooks/{id}` response carries.
pub const CATALOGUE_PAGE: usize = 200;
/// Files larger than this are catalogued without a hash (an honest, sized skip).
pub const MAX_HASH_BYTES: u64 = 64 * 1024 * 1024;
/// The artifact zip cap (a scaffold writes a workspace, not a payload library).
pub const MAX_ARTIFACT_BYTES: u64 = 128 * 1024 * 1024;
/// The `records.json` index file below `<data>/b8`.
const STORE_FILE: &str = "records.json";
/// The catalogue file below `<data>/b8/scrapbooks/<id>`.
const CATALOGUE_FILE: &str = "catalogue.json";
/// The exported-catalogue format marker (`import` accepts exactly this).
pub const SCRAPBOOK_FORMAT: &str = "codedon-scrapbook/1";

/// The phase B8.7 services, held by [`crate::http::AppState`].
pub struct WorkflowRuntime {
    /// `<data>/b8` — every record, artifact and catalogue this phase owns.
    data_dir: PathBuf,
    /// Durable jobs (a build/clone/pull is a native job).
    jobs: Arc<JobService>,
    /// Workspace resolution and trust (never re-implemented here).
    b5: Arc<B5Runtime>,
    /// The durable index (replaced atomically on every write).
    store: Mutex<Store>,
    /// The configured library, when the feature is compiled and a root is set.
    #[cfg(feature = "library")]
    library: Option<Arc<codedon_library::Library>>,
}

impl std::fmt::Debug for WorkflowRuntime {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WorkflowRuntime")
            .field("data_dir", &self.data_dir)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct Store {
    #[serde(default)]
    projects: BTreeMap<String, ProjectRecord>,
    #[serde(default)]
    clones: BTreeMap<String, CloneRecord>,
    #[serde(default)]
    scrapbooks: BTreeMap<String, ScrapbookRecord>,
    /// Phase B1b (schema revision 20): the native repository scraper's catalogues.
    #[serde(default)]
    repo_indexes: BTreeMap<String, RepoIndexRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ProjectRecord {
    id: String,
    name: String,
    root: String,
    status: String,
    created_at: Timestamp,
    updated_at: Timestamp,
    spec: ProjectSpecView,
    dest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    build: Option<BuildRecord>,
    #[serde(default)]
    artifacts: Vec<ArtifactRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BuildRecord {
    job: String,
    status: String,
    #[serde(default)]
    files: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    artifact_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    artifact_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    started_at: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    finished_at: Option<Timestamp>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ArtifactRecord {
    name: String,
    path: String,
    bytes: u64,
    sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CloneRecord {
    name: String,
    url: String,
    path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    revision: Option<String>,
    status: String,
    created_at: Timestamp,
    updated_at: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ScrapbookRecord {
    id: String,
    name: String,
    root: String,
    path: String,
    status: String,
    created_at: Timestamp,
    updated_at: Timestamp,
    files: u32,
    directories: u32,
    bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    report_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bundle_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note: Option<String>,
    #[serde(default)]
    entries: Vec<ScrapbookEntryView>,
}

/// One native repository index (schema revision 20, phase B1b).
///
/// The old product's `reposcrap` Python worker is not shipped; this is the replacement: a bounded
/// scan of an owned clone or one registered workspace directory, recording path · bytes · sha256 ·
/// language · detected licence per file, and searchable. No Python, no network for a local index.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct RepoIndexRecord {
    id: String,
    name: String,
    source_kind: String,
    source: String,
    path: String,
    status: String,
    created_at: Timestamp,
    updated_at: Timestamp,
    files: u32,
    directories: u32,
    bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    licence: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note: Option<String>,
    #[serde(default)]
    entries: Vec<ScrapbookEntryView>,
    #[serde(default)]
    truncated: bool,
}

/// The exported catalogue `import` reads (the same shape `catalogue.json` carries).
#[derive(Debug, Clone, Serialize, Deserialize)]
struct ExportCatalogue {
    kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default)]
    entries: Vec<ScrapbookEntryView>,
}

impl Store {
    fn load(directory: &Path) -> Self {
        let path = directory.join(STORE_FILE);
        let Ok(text) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&text).unwrap_or_else(|error| {
            tracing::warn!(%error, "b8.records_unreadable");
            Self::default()
        })
    }

    fn save(&self, directory: &Path) -> Result<(), std::io::Error> {
        fs::create_dir_all(directory)?;
        let bytes = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        let temporary = directory.join(format!("{STORE_FILE}.tmp"));
        fs::write(&temporary, bytes)?;
        fs::rename(temporary, directory.join(STORE_FILE))
    }
}

impl WorkflowRuntime {
    /// Build the runtime, loading the durable index and the configured library handle.
    #[must_use]
    pub fn start(
        core: Arc<codedon_core::Core>,
        jobs: Arc<JobService>,
        b5: Arc<B5Runtime>,
    ) -> Arc<Self> {
        let data_dir = PathBuf::from(core.data_dir().as_str()).join("b8");
        let store = Store::load(&data_dir);
        #[cfg(feature = "library")]
        let library = b5.library();
        Arc::new(Self {
            data_dir,
            jobs,
            b5,
            store: Mutex::new(store),
            #[cfg(feature = "library")]
            library,
        })
    }

    fn locked(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn persist(&self, store: &Store) {
        if let Err(error) = store.save(&self.data_dir) {
            tracing::warn!(%error, "b8.records_save_failed");
        }
    }

    // ── projects ─────────────────────────────────────────────────────────────────────────────

    /// `GET /v1/projects`.
    #[must_use]
    pub fn list_projects(&self) -> ProjectListResponse {
        let store = self.locked();
        let mut projects: Vec<ProjectView> = store.projects.values().map(project_view).collect();
        projects.sort_by_key(|project| std::cmp::Reverse(project.updated_at));
        let total = u32::try_from(projects.len()).unwrap_or(u32::MAX);
        ProjectListResponse { projects, total }
    }

    /// `GET /v1/projects/{id}`.
    pub fn get_project(&self, id: &str) -> Result<ProjectView, ErrorCode> {
        let store = self.locked();
        store
            .projects
            .get(id)
            .map(project_view)
            .ok_or(ErrorCode::ProjectNotFound)
    }

    /// `POST /v1/projects` — write the definition, then start the scaffold job.
    pub async fn create_project(
        self: &Arc<Self>,
        request: &ProjectCreateRequest,
    ) -> Result<ProjectBuildResponse, ErrorCode> {
        require_confirm(request.confirm.as_deref())?;
        let root_path = self.b5.scaffold_root(&request.root)?;
        validate_project_name(&request.name)?;
        validate_picks(&request.picks)?;
        let dest = root_path.join(&request.name);
        if dest.exists() && !request.force {
            return Err(ErrorCode::FileExists);
        }
        {
            let store = self.locked();
            if store
                .projects
                .values()
                .any(|record| record.root == request.root && record.name == request.name)
            {
                return Err(ErrorCode::FileExists);
            }
        }
        let id = format!("prj-{}", mint_id());
        let spec = ProjectSpecView {
            name: request.name.clone(),
            picks: request.picks.clone(),
            ci: request.ci,
            check: "skipped".to_string(),
            force: request.force,
            offline: request.offline,
        };
        let native = self
            .jobs
            .runner()
            .submit_native(
                None,
                "project",
                Some(format!("scaffold {}", request.name)),
                "workspace:local".to_string(),
            )
            .await;
        let job = self.jobs.get(&native.row().id)?;
        let stamp = now();
        {
            let mut store = self.locked();
            store.projects.insert(
                id.clone(),
                ProjectRecord {
                    id: id.clone(),
                    name: request.name.clone(),
                    root: request.root.clone(),
                    status: "building".to_string(),
                    created_at: stamp,
                    updated_at: stamp,
                    spec,
                    dest: dest.display().to_string(),
                    build: Some(BuildRecord {
                        job: job.id.clone(),
                        status: "running".to_string(),
                        files: 0,
                        artifact_sha256: None,
                        artifact_bytes: None,
                        error: None,
                        started_at: Some(stamp),
                        finished_at: None,
                    }),
                    artifacts: Vec::new(),
                },
            );
            self.persist(&store);
        }
        self.clone().spawn_project_build(id.clone(), native);
        let project = self.get_project(&id)?;
        Ok(ProjectBuildResponse { project, job })
    }

    /// `POST /v1/projects/{id}/rebuild` — re-run the stored definition.
    pub async fn rebuild_project(
        self: &Arc<Self>,
        id: &str,
        request: &ProjectActionRequest,
    ) -> Result<ProjectBuildResponse, ErrorCode> {
        require_confirm(request.confirm.as_deref())?;
        let (spec, dest) = self.project_definition(id)?;
        self.start_build(id, spec, dest).await
    }

    /// `POST /v1/projects/{id}/update` — merge spec fields, then rebuild.
    pub async fn update_project(
        self: &Arc<Self>,
        id: &str,
        request: &ProjectUpdateRequest,
    ) -> Result<ProjectBuildResponse, ErrorCode> {
        require_confirm(request.confirm.as_deref())?;
        let (mut spec, dest) = self.project_definition(id)?;
        if let Some(name) = request.name.as_deref() {
            validate_project_name(name)?;
            spec.name = name.to_string();
        }
        if let Some(picks) = request.picks.as_ref() {
            validate_picks(picks)?;
            spec.picks = picks.clone();
        }
        if let Some(ci) = request.ci {
            spec.ci = ci;
        }
        {
            let mut store = self.locked();
            let Some(record) = store.projects.get_mut(id) else {
                return Err(ErrorCode::ProjectNotFound);
            };
            record.name = spec.name.clone();
            record.spec = spec.clone();
            record.updated_at = now();
            self.persist(&store);
        }
        self.start_build(id, spec, dest).await
    }

    /// `GET /v1/projects/{id}/spec`.
    pub fn project_spec(&self, id: &str) -> Result<ProjectSpecResponse, ErrorCode> {
        let store = self.locked();
        let record = store.projects.get(id).ok_or(ErrorCode::ProjectNotFound)?;
        Ok(ProjectSpecResponse {
            spec: record.spec.clone(),
        })
    }

    /// `POST /v1/projects/{id}/spec` — replace the definition without building.
    pub fn set_project_spec(
        &self,
        id: &str,
        request: &ProjectSpecRequest,
    ) -> Result<ProjectSpecResponse, ErrorCode> {
        validate_project_name(&request.name)?;
        validate_picks(&request.picks)?;
        let spec = ProjectSpecView {
            name: request.name.clone(),
            picks: request.picks.clone(),
            ci: request.ci,
            check: "skipped".to_string(),
            force: request.force,
            offline: request.offline,
        };
        let mut store = self.locked();
        let record = store
            .projects
            .get_mut(id)
            .ok_or(ErrorCode::ProjectNotFound)?;
        record.name = request.name.clone();
        record.spec = spec.clone();
        record.updated_at = now();
        self.persist(&store);
        Ok(ProjectSpecResponse { spec })
    }

    /// `DELETE /v1/projects/{id}` — remove the row and the built tree.
    pub fn delete_project(&self, id: &str) -> Result<ProjectDeleteResponse, ErrorCode> {
        let record = {
            let mut store = self.locked();
            let record = store
                .projects
                .remove(id)
                .ok_or(ErrorCode::ProjectNotFound)?;
            self.persist(&store);
            record
        };
        let mut removed = Vec::new();
        let destination = PathBuf::from(&record.dest);
        if destination.exists() && fs::remove_dir_all(&destination).is_ok() {
            removed.push(record.dest.clone());
        }
        let owned = self.data_dir.join("projects").join(id);
        if owned.exists() && fs::remove_dir_all(&owned).is_ok() {
            removed.push(owned.display().to_string());
        }
        removed.push(format!("project:{id}"));
        Ok(ProjectDeleteResponse {
            id: id.to_string(),
            removed,
        })
    }

    /// The artifact zip bytes for `GET /v1/projects/{id}/download`.
    pub fn project_download(&self, id: &str) -> Result<(Vec<u8>, String), ErrorCode> {
        let record = {
            let store = self.locked();
            store
                .projects
                .get(id)
                .cloned()
                .ok_or(ErrorCode::ProjectNotFound)?
        };
        let artifact = record
            .artifacts
            .iter()
            .find(|artifact| artifact.name == "bundle.zip")
            .ok_or(ErrorCode::ProjectArtifactMissing)?;
        let bytes = fs::read(&artifact.path).map_err(|_| ErrorCode::ProjectArtifactMissing)?;
        Ok((bytes, format!("{id}-bundle.zip")))
    }

    /// The licence-bundle zip bytes for `GET /v1/projects/{id}/bundle`.
    pub fn project_bundle(&self, id: &str) -> Result<(Vec<u8>, String), ErrorCode> {
        let response = self.build_licence_bundle(id)?;
        let bytes = fs::read(&response.target).map_err(|_| ErrorCode::ProjectArtifactMissing)?;
        Ok((bytes, format!("{id}-licence-bundle.zip")))
    }

    /// `POST /v1/projects/{id}/licence-bundle` — build the attribution bundle, answer its manifest.
    pub fn licence_bundle(
        &self,
        id: &str,
        request: &ProjectLicenceBundleRequest,
    ) -> Result<ProjectLicenceBundleResponse, ErrorCode> {
        require_confirm(request.confirm.as_deref())?;
        self.build_licence_bundle(id)
    }

    fn project_definition(&self, id: &str) -> Result<(ProjectSpecView, PathBuf), ErrorCode> {
        let store = self.locked();
        let record = store.projects.get(id).ok_or(ErrorCode::ProjectNotFound)?;
        Ok((record.spec.clone(), PathBuf::from(&record.dest)))
    }

    async fn start_build(
        self: &Arc<Self>,
        id: &str,
        spec: ProjectSpecView,
        dest: PathBuf,
    ) -> Result<ProjectBuildResponse, ErrorCode> {
        {
            let store = self.locked();
            let building = store
                .projects
                .get(id)
                .and_then(|record| record.build.as_ref())
                .is_some_and(|build| build.status == "running");
            if building {
                return Err(ErrorCode::ProjectBuilding);
            }
        }
        let native = self
            .jobs
            .runner()
            .submit_native(
                None,
                "project",
                Some(format!("scaffold {}", spec.name)),
                "workspace:local".to_string(),
            )
            .await;
        let job = self.jobs.get(&native.row().id)?;
        let stamp = now();
        {
            let mut store = self.locked();
            let record = store
                .projects
                .get_mut(id)
                .ok_or(ErrorCode::ProjectNotFound)?;
            record.status = "building".to_string();
            record.updated_at = stamp;
            record.dest = dest.display().to_string();
            record.build = Some(BuildRecord {
                job: job.id.clone(),
                status: "running".to_string(),
                files: 0,
                artifact_sha256: None,
                artifact_bytes: None,
                error: None,
                started_at: Some(stamp),
                finished_at: None,
            });
            self.persist(&store);
        }
        self.clone().spawn_project_build(id.to_string(), native);
        let project = self.get_project(id)?;
        Ok(ProjectBuildResponse { project, job })
    }

    fn spawn_project_build(self: Arc<Self>, id: String, native: NativeJob) {
        tokio::spawn(async move {
            self.run_project_build(&id, native).await;
        });
    }

    async fn run_project_build(self: Arc<Self>, id: &str, native: NativeJob) {
        let definition = {
            let store = self.locked();
            store
                .projects
                .get(id)
                .map(|record| (record.spec.clone(), PathBuf::from(&record.dest)))
        };
        let Some((spec, dest)) = definition else {
            native
                .finish(
                    JobPhase::Failed,
                    Some("project_not_found".to_string()),
                    None,
                )
                .await;
            return;
        };
        let stamp = now();
        match self.scaffold_files(dest.clone(), spec.clone()).await {
            Ok(files) => match self.write_project_artifact(id, &spec.name, &dest) {
                Ok(artifact) => {
                    let (sha, bytes) = (artifact.sha256.clone(), artifact.bytes);
                    {
                        let mut store = self.locked();
                        if let Some(record) = store.projects.get_mut(id) {
                            record.status = "ready".to_string();
                            record.updated_at = stamp;
                            record.artifacts.retain(|row| row.name != artifact.name);
                            record.artifacts.push(artifact);
                            if let Some(build) = record.build.as_mut() {
                                build.status = "ok".to_string();
                                build.files = files;
                                build.artifact_sha256 = Some(sha.clone());
                                build.artifact_bytes = Some(bytes);
                                build.finished_at = Some(stamp);
                            }
                        }
                        self.persist(&store);
                    }
                    let result = serde_json::json!({
                        "project": id,
                        "files": files,
                        "artifact_sha256": sha,
                        "artifact_bytes": bytes,
                    });
                    native.finish(JobPhase::Succeeded, None, Some(result)).await;
                }
                Err(code) => {
                    let message = code.as_str().to_string();
                    {
                        let mut store = self.locked();
                        if let Some(record) = store.projects.get_mut(id) {
                            record.status = "failed".to_string();
                            record.updated_at = stamp;
                            if let Some(build) = record.build.as_mut() {
                                build.status = "failed".to_string();
                                build.error = Some(message.clone());
                                build.finished_at = Some(stamp);
                            }
                        }
                        self.persist(&store);
                    }
                    native.finish(JobPhase::Failed, Some(message), None).await;
                }
            },
            Err(code) => {
                let message = code.as_str().to_string();
                {
                    let mut store = self.locked();
                    if let Some(record) = store.projects.get_mut(id) {
                        record.status = "failed".to_string();
                        record.updated_at = stamp;
                        if let Some(build) = record.build.as_mut() {
                            build.status = "failed".to_string();
                            build.error = Some(message.clone());
                            build.finished_at = Some(stamp);
                        }
                    }
                    self.persist(&store);
                }
                native.finish(JobPhase::Failed, Some(message), None).await;
            }
        }
    }

    /// Run the library scaffold and answer the number of files written.
    #[cfg(feature = "library")]
    async fn scaffold_files(&self, dest: PathBuf, spec: ProjectSpecView) -> Result<u32, ErrorCode> {
        let Some(library) = self.library.clone() else {
            return Err(ErrorCode::LibraryNotConfigured);
        };
        let options = codedon_library::ScaffoldOptions {
            name: Some(spec.name.clone()),
            picks: spec.picks.clone(),
            ci: spec.ci,
            check: spec.check.clone(),
            force: spec.force,
            offline: spec.offline,
            generated_at: now().format(),
        };
        let written = tokio::task::spawn_blocking(move || {
            let opened = codedon_library::Library::open(library.root().path())
                .map_err(|_| ErrorCode::LibraryUnreadable)?;
            let outcome =
                codedon_library::scaffold(opened.root(), opened.catalog(), &dest, &options)
                    .map_err(|error| map_library_code(error.code()))?;
            Ok::<u32, ErrorCode>(u32::try_from(outcome.files.len()).unwrap_or(u32::MAX))
        })
        .await
        .map_err(|_| ErrorCode::Internal)??;
        Ok(written)
    }

    #[cfg(not(feature = "library"))]
    async fn scaffold_files(
        &self,
        _dest: PathBuf,
        _spec: ProjectSpecView,
    ) -> Result<u32, ErrorCode> {
        Err(ErrorCode::LibraryNotConfigured)
    }

    fn write_project_artifact(
        &self,
        id: &str,
        name: &str,
        dest: &Path,
    ) -> Result<ArtifactRecord, ErrorCode> {
        let Some(tree) = scan_tree_for_zip(dest)? else {
            return Err(ErrorCode::LibraryScaffoldFailed);
        };
        if tree.bytes > MAX_ARTIFACT_BYTES {
            return Err(ErrorCode::LibraryScaffoldFailed);
        }
        let bytes = store_zip(tree.entries);
        let digest = sha256_hex(&bytes);
        let directory = self.data_dir.join("projects").join(id).join("artifacts");
        fs::create_dir_all(&directory).map_err(|_| ErrorCode::Internal)?;
        let path = directory.join(format!("{name}-bundle.zip"));
        fs::write(&path, &bytes).map_err(|_| ErrorCode::Internal)?;
        Ok(ArtifactRecord {
            name: "bundle.zip".to_string(),
            path: path.display().to_string(),
            bytes: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
            sha256: digest,
        })
    }

    fn build_licence_bundle(&self, id: &str) -> Result<ProjectLicenceBundleResponse, ErrorCode> {
        let record = {
            let store = self.locked();
            store
                .projects
                .get(id)
                .cloned()
                .ok_or(ErrorCode::ProjectNotFound)?
        };
        #[cfg(feature = "library")]
        {
            let Some(library) = self.library.clone() else {
                return Err(ErrorCode::LibraryNotConfigured);
            };
            let opened = codedon_library::Library::open(library.root().path())
                .map_err(|_| ErrorCode::LibraryUnreadable)?;
            let target = self
                .data_dir
                .join("projects")
                .join(id)
                .join("artifacts")
                .join("licence-bundle.zip");
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|_| ErrorCode::Internal)?;
            }
            let outcome = codedon_library::licence_bundle::licence_bundle(
                opened.root(),
                opened.catalog(),
                &record.spec.picks,
                &target,
            )
            .map_err(|error| map_library_code(error.code()))?;
            let artifact = ArtifactRecord {
                name: "licence-bundle.zip".to_string(),
                path: outcome.target.clone(),
                bytes: outcome.bytes,
                sha256: outcome.digest.clone(),
            };
            {
                let mut store = self.locked();
                if let Some(row) = store.projects.get_mut(id) {
                    row.artifacts
                        .retain(|artifact| artifact.name != "licence-bundle.zip");
                    row.artifacts.push(artifact);
                    row.updated_at = now();
                }
                self.persist(&store);
            }
            Ok(ProjectLicenceBundleResponse {
                project: id.to_string(),
                target: outcome.target,
                digest: outcome.digest,
                bytes: outcome.bytes,
                ids: outcome.ids,
            })
        }
        #[cfg(not(feature = "library"))]
        {
            let _ = record;
            Err(ErrorCode::LibraryNotConfigured)
        }
    }

    // ── clones and repos ─────────────────────────────────────────────────────────────────────

    /// `GET /v1/clones`.
    #[must_use]
    pub fn list_clones(&self) -> CloneListResponse {
        let store = self.locked();
        let mut clones: Vec<CloneView> = store.clones.values().map(clone_view).collect();
        clones.sort_by_key(|clone| std::cmp::Reverse(clone.created_at));
        CloneListResponse { clones }
    }

    /// `POST /v1/clones` — record the row, then run the `git clone` as a native job.
    pub async fn create_clone(
        self: &Arc<Self>,
        request: &CloneCreateRequest,
    ) -> Result<CloneJobResponse, ErrorCode> {
        require_confirm(request.confirm.as_deref())?;
        validate_url(&request.url)?;
        let name = match request.name.as_deref() {
            Some(name) => {
                validate_clone_name(name)?;
                name.to_string()
            }
            None => clone_name_from_url(&request.url)?,
        };
        let path = self.data_dir.join("clones").join(&name);
        {
            let store = self.locked();
            if store.clones.contains_key(&name) || path.exists() {
                return Err(ErrorCode::FileExists);
            }
        }
        fs::create_dir_all(self.data_dir.join("clones")).map_err(|_| ErrorCode::Internal)?;
        let native = self
            .jobs
            .runner()
            .submit_native(
                None,
                "clone",
                Some(format!("clone {name}")),
                "workspace:local".to_string(),
            )
            .await;
        let job = self.jobs.get(&native.row().id)?;
        let stamp = now();
        let record = CloneRecord {
            name: name.clone(),
            url: request.url.clone(),
            path: path.display().to_string(),
            branch: request.branch.clone(),
            revision: None,
            status: "cloning".to_string(),
            created_at: stamp,
            updated_at: stamp,
            last_error: None,
        };
        {
            let mut store = self.locked();
            store.clones.insert(name.clone(), record.clone());
            self.persist(&store);
        }
        let response = CloneJobResponse {
            clone: clone_view(&record),
            job,
        };
        self.clone().spawn_clone(
            name,
            request.url.clone(),
            request.branch.clone(),
            path,
            native,
        );
        Ok(response)
    }

    fn spawn_clone(
        self: Arc<Self>,
        name: String,
        url: String,
        branch: Option<String>,
        path: PathBuf,
        native: NativeJob,
    ) {
        tokio::spawn(async move {
            let outcome = tokio::task::spawn_blocking(move || {
                let mut arguments: Vec<String> = vec!["clone".to_string()];
                if let Some(branch) = branch.as_deref() {
                    arguments.push("--branch".to_string());
                    arguments.push(branch.to_string());
                }
                arguments.push("--".to_string());
                arguments.push(url);
                arguments.push(path.display().to_string());
                run_git(&arguments, None)
            })
            .await
            .map_err(|_| ErrorCode::Internal)
            .and_then(|inner| inner);
            let stamp = now();
            let result = {
                let mut store = self.locked();
                let outcome = store
                    .clones
                    .get_mut(&name)
                    .map(|record| record_clone_outcome(record, &outcome, stamp));
                self.persist(&store);
                outcome
            };
            match result {
                Some(Ok(result)) => native.finish(JobPhase::Succeeded, None, Some(result)).await,
                Some(Err(message)) => native.finish(JobPhase::Failed, Some(message), None).await,
                None => {
                    native
                        .finish(JobPhase::Failed, Some("clone_not_found".to_string()), None)
                        .await;
                }
            }
        });
    }

    /// `POST /v1/clones/{name}/pull` — fetch + fast-forward as a native job.
    pub async fn pull_clone(
        self: &Arc<Self>,
        name: &str,
        request: &ClonePullRequest,
    ) -> Result<CloneJobResponse, ErrorCode> {
        require_confirm(request.confirm.as_deref())?;
        let record = {
            let store = self.locked();
            store
                .clones
                .get(name)
                .cloned()
                .ok_or(ErrorCode::CloneNotFound)?
        };
        if record.status != "ready" {
            return Err(ErrorCode::InvalidRequest);
        }
        let native = self
            .jobs
            .runner()
            .submit_native(
                None,
                "pull",
                Some(format!("pull {name}")),
                "workspace:local".to_string(),
            )
            .await;
        let job = self.jobs.get(&native.row().id)?;
        let response = CloneJobResponse {
            clone: clone_view(&record),
            job,
        };
        let runtime = Arc::clone(self);
        let name = name.to_string();
        let path = PathBuf::from(&record.path);
        tokio::spawn(async move {
            let outcome = tokio::task::spawn_blocking(move || {
                let fetch = run_git(
                    &[
                        "-C".to_string(),
                        path.display().to_string(),
                        "fetch".to_string(),
                        "--prune".to_string(),
                        "origin".to_string(),
                    ],
                    None,
                );
                if let Ok((0, _)) = fetch {
                    return run_git(
                        &[
                            "-C".to_string(),
                            path.display().to_string(),
                            "merge".to_string(),
                            "--ff-only".to_string(),
                            "@{upstream}".to_string(),
                        ],
                        None,
                    );
                }
                fetch
            })
            .await
            .map_err(|_| ErrorCode::Internal)
            .and_then(|inner| inner);
            let stamp = now();
            let result = {
                let mut store = runtime.locked();
                let clone = store.clones.get(name.as_str()).cloned();
                let outcome = match clone {
                    Some(record) => {
                        let mut record = record;
                        let outcome = record_pull_outcome(&mut record, &outcome, stamp);
                        store.clones.insert(name.clone(), record);
                        Some(outcome)
                    }
                    None => None,
                };
                runtime.persist(&store);
                outcome
            };
            match result {
                Some(Ok(value)) => native.finish(JobPhase::Succeeded, None, Some(value)).await,
                Some(Err(message)) => native.finish(JobPhase::Failed, Some(message), None).await,
                None => {
                    native
                        .finish(JobPhase::Failed, Some("clone_not_found".to_string()), None)
                        .await;
                }
            }
        });
        Ok(response)
    }

    /// `POST /v1/clones/{name}/checkout` — switch the clone to one validated ref.
    pub async fn checkout_clone(
        &self,
        name: &str,
        request: &CloneCheckoutRequest,
    ) -> Result<CloneCheckoutResponse, ErrorCode> {
        require_confirm(request.confirm.as_deref())?;
        validate_revision(&request.revision)?;
        let record = {
            let store = self.locked();
            store
                .clones
                .get(name)
                .cloned()
                .ok_or(ErrorCode::CloneNotFound)?
        };
        let path = PathBuf::from(&record.path);
        let revision = request.revision.clone();
        let outcome = tokio::task::spawn_blocking(move || {
            run_git(
                &[
                    "-C".to_string(),
                    path.display().to_string(),
                    "checkout".to_string(),
                    revision,
                ],
                None,
            )
        })
        .await
        .map_err(|_| ErrorCode::Internal)??;
        if outcome.0 != 0 {
            let message = format!("git checkout exited {}: {}", outcome.0, tail(&outcome.1));
            {
                let mut store = self.locked();
                if let Some(record) = store.clones.get_mut(name) {
                    record.last_error = Some(message);
                    record.updated_at = now();
                }
                self.persist(&store);
            }
            return Err(ErrorCode::GitCheckoutFailed);
        }
        let path = PathBuf::from(&record.path);
        let head = git_output(&path, &["rev-parse", "HEAD"]);
        let mut store = self.locked();
        let record = store.clones.get_mut(name).ok_or(ErrorCode::CloneNotFound)?;
        record.revision = head;
        record.branch = Some(request.revision.clone());
        record.updated_at = now();
        record.last_error = None;
        let view = clone_view(record);
        self.persist(&store);
        Ok(CloneCheckoutResponse { clone: view })
    }

    /// `DELETE /v1/clones/{name}` — remove the row and the clone directory.
    pub fn delete_clone(&self, name: &str) -> Result<CloneDeleteResponse, ErrorCode> {
        let record = {
            let mut store = self.locked();
            let record = store.clones.remove(name).ok_or(ErrorCode::CloneNotFound)?;
            self.persist(&store);
            record
        };
        let mut removed = Vec::new();
        let path = PathBuf::from(&record.path);
        if path.starts_with(self.data_dir.join("clones"))
            && path.exists()
            && fs::remove_dir_all(&path).is_ok()
        {
            removed.push(record.path.clone());
        }
        removed.push(format!("clone:{name}"));
        Ok(CloneDeleteResponse {
            name: name.to_string(),
            removed,
        })
    }

    /// `POST /v1/repos` — clone, then optionally scaffold a project in the same job.
    pub async fn import_repo(
        self: &Arc<Self>,
        request: &RepoImportRequest,
    ) -> Result<RepoImportResponse, ErrorCode> {
        require_confirm(request.confirm.as_deref())?;
        validate_url(&request.url)?;
        let name = match request.name.as_deref() {
            Some(name) => {
                validate_clone_name(name)?;
                name.to_string()
            }
            None => clone_name_from_url(&request.url)?,
        };
        let chained = !request.picks.is_empty();
        if chained {
            if request.root.is_none() {
                return Err(ErrorCode::InvalidRequest);
            }
            validate_picks(&request.picks)?;
        }
        let project_name = request.project.clone().unwrap_or_else(|| name.clone());
        if chained {
            validate_project_name(&project_name)?;
        }
        let clone_path = self.data_dir.join("clones").join(&name);
        {
            let store = self.locked();
            if store.clones.contains_key(&name) || clone_path.exists() {
                return Err(ErrorCode::FileExists);
            }
        }
        let root = request.root.clone().unwrap_or_default();
        let root_path = if chained {
            Some(self.b5.scaffold_root(&root)?)
        } else {
            None
        };
        let dest = root_path.as_ref().map(|path| path.join(&project_name));
        if let Some(dest) = dest.as_ref()
            && dest.exists()
        {
            return Err(ErrorCode::FileExists);
        }
        fs::create_dir_all(self.data_dir.join("clones")).map_err(|_| ErrorCode::Internal)?;
        let native = self
            .jobs
            .runner()
            .submit_native(
                None,
                "clone",
                Some(format!("repos {name}")),
                "workspace:local".to_string(),
            )
            .await;
        let job = self.jobs.get(&native.row().id)?;
        let stamp = now();
        let clone = CloneRecord {
            name: name.clone(),
            url: request.url.clone(),
            path: clone_path.display().to_string(),
            branch: request.branch.clone(),
            revision: None,
            status: "cloning".to_string(),
            created_at: stamp,
            updated_at: stamp,
            last_error: None,
        };
        let project = dest.as_ref().map(|dest| {
            let id = format!("prj-{}", mint_id());
            ProjectRecord {
                id,
                name: project_name.clone(),
                root: root.clone(),
                status: "building".to_string(),
                created_at: stamp,
                updated_at: stamp,
                spec: ProjectSpecView {
                    name: project_name.clone(),
                    picks: request.picks.clone(),
                    ci: false,
                    check: "skipped".to_string(),
                    force: false,
                    offline: false,
                },
                dest: dest.display().to_string(),
                build: Some(BuildRecord {
                    job: job.id.clone(),
                    status: "running".to_string(),
                    files: 0,
                    artifact_sha256: None,
                    artifact_bytes: None,
                    error: None,
                    started_at: Some(stamp),
                    finished_at: None,
                }),
                artifacts: Vec::new(),
            }
        });
        {
            let mut store = self.locked();
            store.clones.insert(name.clone(), clone.clone());
            if let Some(project) = project.as_ref() {
                store.projects.insert(project.id.clone(), project.clone());
            }
            self.persist(&store);
        }
        let response = RepoImportResponse {
            clone: clone_view(&clone),
            project: project.as_ref().map(project_view),
            chained,
            job,
        };
        let runtime = Arc::clone(self);
        let url = request.url.clone();
        let branch = request.branch.clone();
        let project_id = project.as_ref().map(|project| project.id.clone());
        let spec = project.as_ref().map(|project| project.spec.clone());
        let dest = dest.clone();
        tokio::spawn(async move {
            let clone_outcome = tokio::task::spawn_blocking({
                let url = url.clone();
                let branch = branch.clone();
                let path = clone_path.clone();
                move || {
                    let mut arguments: Vec<String> = vec!["clone".to_string()];
                    if let Some(branch) = branch.as_deref() {
                        arguments.push("--branch".to_string());
                        arguments.push(branch.to_string());
                    }
                    arguments.push("--".to_string());
                    arguments.push(url);
                    arguments.push(path.display().to_string());
                    run_git(&arguments, None)
                }
            })
            .await
            .unwrap_or(Err(ErrorCode::Internal));
            let stamp = now();
            let clone_ok;
            {
                let mut store = runtime.locked();
                let existing = store.clones.get(name.as_str()).cloned();
                match existing {
                    Some(mut record) => {
                        clone_ok =
                            record_clone_ready(&mut record, &clone_outcome, &clone_path, stamp);
                        store.clones.insert(name.clone(), record);
                    }
                    None => clone_ok = false,
                }
                runtime.persist(&store);
            }
            let mut project_ok = None;
            if clone_ok
                && let Some(ref project_id_for_build) = project_id
                && let (Some(spec), Some(dest)) = (spec, dest)
            {
                let outcome = runtime.scaffold_files(dest, spec).await;
                let stamp = now();
                let ok = outcome.is_ok();
                {
                    let mut store = runtime.locked();
                    if let Some(record) = store.projects.get_mut(project_id_for_build.as_str()) {
                        record.updated_at = stamp;
                        match outcome {
                            Ok(files) => {
                                record.status = "ready".to_string();
                                if let Some(build) = record.build.as_mut() {
                                    build.status = "ok".to_string();
                                    build.files = files;
                                    build.finished_at = Some(stamp);
                                }
                            }
                            Err(code) => {
                                let message = code.as_str().to_string();
                                record.status = "failed".to_string();
                                if let Some(build) = record.build.as_mut() {
                                    build.status = "failed".to_string();
                                    build.error = Some(message);
                                    build.finished_at = Some(stamp);
                                }
                            }
                        }
                    }
                    runtime.persist(&store);
                }
                project_ok = Some(ok);
            }
            let result = serde_json::json!({
                "clone": name,
                "chained": project_ok.is_some(),
                "project": project_id,
                "scaffold_ok": project_ok,
            });
            let (phase, error) = match (clone_ok, project_ok) {
                (true, None | Some(true)) => (JobPhase::Succeeded, None),
                (true, Some(false)) => (
                    JobPhase::Failed,
                    Some("project_scaffold_failed".to_string()),
                ),
                (false, _) => (JobPhase::Failed, Some("clone_failed".to_string())),
            };
            native.finish(phase, error, Some(result)).await;
        });
        Ok(response)
    }

    // ── repository index (schema revision 20, phase B1b) ──────────────────────────────────────
    //
    // The old `reposcrap` Python worker is replaced by a native bounded scan. It never clones (the
    // B8.7 clone jobs do that); it indexes an engine-owned clone or one registered workspace
    // directory and keeps the catalogue so search does not re-scan.

    /// `GET /v1/repos/index`.
    #[must_use]
    pub fn list_repo_indexes(&self) -> RepoIndexListResponse {
        let store = self.locked();
        let mut repos: Vec<RepoIndexView> =
            store.repo_indexes.values().map(repo_index_view).collect();
        repos.sort_by_key(|repo| std::cmp::Reverse(repo.updated_at));
        let total = u64::try_from(repos.len()).unwrap_or(u64::MAX);
        RepoIndexListResponse { repos, total }
    }

    /// `GET /v1/repos/index/{id}` — the row plus one filtered catalogue page.
    pub fn get_repo_index(
        &self,
        id: &str,
        query: &RepoIndexQuery,
    ) -> Result<RepoIndexResponse, ErrorCode> {
        let store = self.locked();
        let record = store
            .repo_indexes
            .get(id)
            .ok_or(ErrorCode::RepoIndexNotFound)?;
        let needle = query.q.as_deref().unwrap_or("").trim().to_ascii_lowercase();
        let matching: Vec<&ScrapbookEntryView> = record
            .entries
            .iter()
            .filter(|entry| {
                needle.is_empty()
                    || entry.path.to_ascii_lowercase().contains(&needle)
                    || entry
                        .language
                        .as_deref()
                        .is_some_and(|language| language.to_ascii_lowercase().contains(&needle))
                    || entry
                        .licence
                        .as_deref()
                        .is_some_and(|licence| licence.to_ascii_lowercase().contains(&needle))
            })
            .collect();
        let total = u64::try_from(matching.len()).unwrap_or(u64::MAX);
        let filtered_total = matching.len();
        let limit = query.limit.unwrap_or(CATALOGUE_PAGE as u32).clamp(1, 500) as usize;
        let offset = (query.offset.unwrap_or(0) as usize).min(matching.len());
        let entries: Vec<ScrapbookEntryView> = matching
            .into_iter()
            .skip(offset)
            .take(limit)
            .cloned()
            .collect();
        let returned = u64::try_from(entries.len()).unwrap_or(u64::MAX);
        Ok(RepoIndexResponse {
            repo: repo_index_view(record),
            query: needle,
            total,
            returned,
            offset: u64::try_from(offset).unwrap_or(u64::MAX),
            limit: u64::try_from(limit).unwrap_or(u64::MAX),
            has_more: offset + entries.len() < filtered_total,
            entries,
            truncated: record.truncated,
        })
    }

    /// `POST /v1/repos/index` — index an owned clone or one registered workspace directory.
    pub async fn create_repo_index(
        self: &Arc<Self>,
        request: &RepoIndexCreateRequest,
    ) -> Result<RepoIndexResponse, ErrorCode> {
        require_confirm(request.confirm.as_deref())?;
        validate_index_name(&request.name)?;
        let (source_kind, source, scan_root) = match (&request.clone, &request.root) {
            (Some(clone), None) => {
                validate_clone_name(clone)?;
                let store = self.locked();
                let record = store.clones.get(clone).ok_or(ErrorCode::CloneNotFound)?;
                let path = PathBuf::from(&record.path);
                ("clone", clone.clone(), path)
            }
            (None, Some(root)) => {
                let root_path = self.b5.scaffold_root(root)?;
                let relative = normalise_relative(request.path.as_deref().unwrap_or(""))?;
                ("workspace", root.clone(), root_path.join(relative))
            }
            _ => return Err(ErrorCode::InvalidRequest),
        };
        if !scan_root.is_dir() {
            return Err(ErrorCode::FileNotFound);
        }
        let licence = detect_licence(&scan_root);
        let scan_root_clone = scan_root.clone();
        let scanned =
            tokio::task::spawn_blocking(move || scan_scrapbook(&scan_root_clone, licence))
                .await
                .map_err(|_| ErrorCode::Internal)??;
        let stamp = now();
        let truncated = scanned
            .note
            .as_deref()
            .is_some_and(|note| note.contains("truncated"));
        let record = RepoIndexRecord {
            id: format!("ri-{}", mint_id()),
            name: request.name.clone(),
            source_kind: source_kind.to_string(),
            source,
            path: scan_root.display().to_string(),
            status: "indexed".to_string(),
            created_at: stamp,
            updated_at: stamp,
            files: u32::try_from(scanned.entries.len()).unwrap_or(u32::MAX),
            directories: scanned.directories,
            bytes: scanned.bytes,
            licence: scanned
                .entries
                .iter()
                .find_map(|entry| entry.licence.clone()),
            note: scanned.note,
            truncated,
            entries: scanned.entries,
        };
        let id = record.id.clone();
        {
            let mut store = self.locked();
            store.repo_indexes.insert(id.clone(), record);
            self.persist(&store);
        }
        self.get_repo_index(&id, &RepoIndexQuery::default())
    }

    /// `DELETE /v1/repos/index/{id}` — drop the catalogue (the indexed tree is never written).
    pub fn delete_repo_index(&self, id: &str) -> Result<RepoIndexDeleteResponse, ErrorCode> {
        let mut store = self.locked();
        store
            .repo_indexes
            .remove(id)
            .ok_or(ErrorCode::RepoIndexNotFound)?;
        self.persist(&store);
        Ok(RepoIndexDeleteResponse {
            id: id.to_string(),
            removed: vec![format!("repo-index:{id}")],
        })
    }

    // ── scrapbooks ───────────────────────────────────────────────────────────────────────────

    /// `GET /v1/scrapbooks`.
    #[must_use]
    pub fn list_scrapbooks(&self) -> ScrapbookListResponse {
        let store = self.locked();
        let mut scrapbooks: Vec<ScrapbookView> =
            store.scrapbooks.values().map(scrapbook_view).collect();
        scrapbooks.sort_by_key(|scrapbook| std::cmp::Reverse(scrapbook.updated_at));
        let total = u32::try_from(scrapbooks.len()).unwrap_or(u32::MAX);
        ScrapbookListResponse { scrapbooks, total }
    }

    /// `GET /v1/scrapbooks/{id}` — the row plus the first page of the catalogue.
    pub fn get_scrapbook(&self, id: &str) -> Result<ScrapbookGetResponse, ErrorCode> {
        let store = self.locked();
        let record = store
            .scrapbooks
            .get(id)
            .ok_or(ErrorCode::ScrapbookNotFound)?;
        let entries: Vec<ScrapbookEntryView> = record
            .entries
            .iter()
            .take(CATALOGUE_PAGE)
            .cloned()
            .collect();
        let truncated = record.entries.len() > entries.len();
        Ok(ScrapbookGetResponse {
            scrapbook: scrapbook_view(record),
            entries,
            truncated,
        })
    }

    /// `POST /v1/scrapbooks` — index one registered workspace directory.
    pub async fn create_scrapbook(
        self: &Arc<Self>,
        request: &ScrapbookCreateRequest,
    ) -> Result<ScrapbookGetResponse, ErrorCode> {
        require_confirm(request.confirm.as_deref())?;
        let root_path = self.b5.scaffold_root(&request.root)?;
        let relative = normalise_relative(request.path.as_deref().unwrap_or(""))?;
        let scan_root = root_path.join(&relative);
        if !scan_root.is_dir() {
            return Err(ErrorCode::FileNotFound);
        }
        let id = format!("sb-{}", mint_id());
        let licence = detect_licence(&scan_root);
        let scan_root_clone = scan_root.clone();
        let scanned =
            tokio::task::spawn_blocking(move || scan_scrapbook(&scan_root_clone, licence))
                .await
                .map_err(|_| ErrorCode::Internal)??;
        let stamp = now();
        let record = ScrapbookRecord {
            id: id.clone(),
            name: request.name.clone(),
            root: request.root.clone(),
            path: relative,
            status: "indexed".to_string(),
            created_at: stamp,
            updated_at: stamp,
            files: u32::try_from(scanned.entries.len()).unwrap_or(u32::MAX),
            directories: scanned.directories,
            bytes: scanned.bytes,
            report_bytes: None,
            bundle_bytes: None,
            note: scanned.note,
            entries: scanned.entries,
        };
        let record = self.persist_catalogue(record)?;
        {
            let mut store = self.locked();
            store.scrapbooks.insert(id.clone(), record);
            self.persist(&store);
        }
        self.get_scrapbook(&id)
    }

    /// `POST /v1/scrapbooks/{id}/add` — re-index and replace the catalogue.
    pub async fn add_scrapbook(
        self: &Arc<Self>,
        id: &str,
        request: &ScrapbookAddRequest,
    ) -> Result<ScrapbookGetResponse, ErrorCode> {
        require_confirm(request.confirm.as_deref())?;
        let existing = {
            let store = self.locked();
            store
                .scrapbooks
                .get(id)
                .cloned()
                .ok_or(ErrorCode::ScrapbookNotFound)?
        };
        let root = request.root.clone().unwrap_or(existing.root.clone());
        let relative =
            normalise_relative(request.path.as_deref().unwrap_or(existing.path.as_str()))?;
        let root_path = self.b5.scaffold_root(&root)?;
        let scan_root = root_path.join(&relative);
        if !scan_root.is_dir() {
            return Err(ErrorCode::FileNotFound);
        }
        let licence = detect_licence(&scan_root);
        let scan_root_clone = scan_root.clone();
        let scanned =
            tokio::task::spawn_blocking(move || scan_scrapbook(&scan_root_clone, licence))
                .await
                .map_err(|_| ErrorCode::Internal)??;
        let stamp = now();
        let mut record = existing;
        record.root = root;
        record.path = relative;
        record.status = "indexed".to_string();
        record.updated_at = stamp;
        record.files = u32::try_from(scanned.entries.len()).unwrap_or(u32::MAX);
        record.directories = scanned.directories;
        record.bytes = scanned.bytes;
        record.note = scanned.note;
        record.entries = scanned.entries;
        let record = self.persist_catalogue(record)?;
        {
            let mut store = self.locked();
            store.scrapbooks.insert(id.to_string(), record);
            self.persist(&store);
        }
        self.get_scrapbook(id)
    }

    /// `POST /v1/scrapbooks/{id}/import` — merge an exported `codedon-scrapbook/1` catalogue.
    pub fn import_scrapbook(
        &self,
        id: &str,
        request: &ScrapbookImportRequest,
    ) -> Result<ScrapbookGetResponse, ErrorCode> {
        require_confirm(request.confirm.as_deref())?;
        let root_path = self.b5.scaffold_root(&request.root)?;
        let relative = normalise_relative(&request.path)?;
        let target = root_path.join(&relative);
        let bytes = fs::read(&target).map_err(|_| ErrorCode::FileNotFound)?;
        if bytes.len() > 16 * 1024 * 1024 {
            return Err(ErrorCode::FileTooLarge);
        }
        let catalogue: ExportCatalogue =
            serde_json::from_slice(&bytes).map_err(|_| ErrorCode::InvalidJson)?;
        if catalogue.kind != SCRAPBOOK_FORMAT {
            return Err(ErrorCode::InvalidRequest);
        }
        let record = {
            let mut store = self.locked();
            let record = store
                .scrapbooks
                .get_mut(id)
                .ok_or(ErrorCode::ScrapbookNotFound)?;
            let mut merged: BTreeMap<String, ScrapbookEntryView> = record
                .entries
                .iter()
                .cloned()
                .map(|entry| (entry.path.clone(), entry))
                .collect();
            for entry in catalogue.entries {
                merged.insert(entry.path.clone(), entry);
            }
            record.entries = merged.into_values().collect();
            if record.entries.len() > MAX_SCRAPBOOK_ENTRIES {
                record.entries.truncate(MAX_SCRAPBOOK_ENTRIES);
                record.note = Some(format!(
                    "the merged catalogue was truncated at {MAX_SCRAPBOOK_ENTRIES} entries"
                ));
            }
            record.files = u32::try_from(record.entries.len()).unwrap_or(u32::MAX);
            record.bytes = record.entries.iter().map(|entry| entry.bytes).sum();
            record.updated_at = now();
            record.clone()
        };
        let record = self.persist_catalogue(record)?;
        {
            let mut store = self.locked();
            store.scrapbooks.insert(id.to_string(), record);
            self.persist(&store);
        }
        self.get_scrapbook(id)
    }

    /// `POST /v1/scrapbooks/{id}/remove` — drop catalogue entries (confirm-gated).
    pub fn remove_scrapbook_entries(
        &self,
        id: &str,
        request: &ScrapbookRemoveRequest,
    ) -> Result<ScrapbookGetResponse, ErrorCode> {
        require_confirm(request.confirm.as_deref())?;
        let record = {
            let mut store = self.locked();
            let record = store
                .scrapbooks
                .get_mut(id)
                .ok_or(ErrorCode::ScrapbookNotFound)?;
            let wanted: std::collections::BTreeSet<&str> =
                request.entries.iter().map(String::as_str).collect();
            record
                .entries
                .retain(|entry| !wanted.contains(entry.path.as_str()));
            record.files = u32::try_from(record.entries.len()).unwrap_or(u32::MAX);
            record.bytes = record.entries.iter().map(|entry| entry.bytes).sum();
            record.updated_at = now();
            record.clone()
        };
        let record = self.persist_catalogue(record)?;
        {
            let mut store = self.locked();
            store.scrapbooks.insert(id.to_string(), record);
            self.persist(&store);
        }
        self.get_scrapbook(id)
    }

    /// `DELETE /v1/scrapbooks/{id}` — remove the row and its catalogue directory.
    pub fn delete_scrapbook(&self, id: &str) -> Result<ScrapbookDeleteResponse, ErrorCode> {
        {
            let mut store = self.locked();
            if store.scrapbooks.remove(id).is_none() {
                return Err(ErrorCode::ScrapbookNotFound);
            }
            self.persist(&store);
        }
        let mut removed = vec![format!("scrapbook:{id}")];
        let directory = self.data_dir.join("scrapbooks").join(id);
        if directory.exists() && fs::remove_dir_all(&directory).is_ok() {
            removed.push(directory.display().to_string());
        }
        Ok(ScrapbookDeleteResponse {
            id: id.to_string(),
            removed,
        })
    }

    /// `GET /v1/scrapbooks/{id}/report.md`.
    pub fn scrapbook_report(&self, id: &str) -> Result<Vec<u8>, ErrorCode> {
        let record = {
            let store = self.locked();
            store
                .scrapbooks
                .get(id)
                .cloned()
                .ok_or(ErrorCode::ScrapbookNotFound)?
        };
        let path = self
            .data_dir
            .join("scrapbooks")
            .join(&record.id)
            .join("report.md");
        fs::read(path).map_err(|_| ErrorCode::ProjectArtifactMissing)
    }

    /// `GET /v1/scrapbooks/{id}/report.pdf` — the same document rendered as a real PDF.
    ///
    /// Rendered on demand (the record is the truth, the bytes are deterministic) and answered with
    /// their SHA-256 so the route can publish a digest the caller can verify. No child process, no
    /// network, no clock: two requests for one catalogue return byte-identical output.
    pub fn scrapbook_report_pdf(&self, id: &str) -> Result<(Vec<u8>, String), ErrorCode> {
        let record = {
            let store = self.locked();
            store
                .scrapbooks
                .get(id)
                .cloned()
                .ok_or(ErrorCode::ScrapbookNotFound)?
        };
        let bytes = report_document(&record).pdf();
        let digest = sha256_hex(&bytes);
        Ok((bytes, digest))
    }

    /// `GET /v1/scrapbooks/{id}/bundle.zip` — build (and cache) the deterministic STORE zip.
    pub fn scrapbook_bundle(&self, id: &str) -> Result<Vec<u8>, ErrorCode> {
        let record = {
            let store = self.locked();
            store
                .scrapbooks
                .get(id)
                .cloned()
                .ok_or(ErrorCode::ScrapbookNotFound)?
        };
        let root = self.b5.scaffold_root(&record.root)?;
        let base = root.join(&record.path);
        let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
        let mut total: u64 = 0;
        for entry in &record.entries {
            if total > MAX_ARTIFACT_BYTES {
                break;
            }
            let Ok(relative) = normalise_relative(&entry.path) else {
                continue;
            };
            let path = base.join(&relative);
            if !path.starts_with(&base) {
                continue;
            }
            let Ok(metadata) = fs::metadata(&path) else {
                continue;
            };
            if !metadata.is_file() || metadata.len() > MAX_HASH_BYTES {
                continue;
            }
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            total += u64::try_from(bytes.len()).unwrap_or(0);
            entries.push((entry.path.clone(), bytes));
        }
        let bytes = store_zip(entries);
        let directory = self.data_dir.join("scrapbooks").join(&record.id);
        if fs::create_dir_all(&directory).is_ok() {
            let _ = fs::write(directory.join("bundle.zip"), &bytes);
            let mut store = self.locked();
            if let Some(row) = store.scrapbooks.get_mut(id) {
                row.bundle_bytes = Some(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
                row.updated_at = now();
            }
            self.persist(&store);
        }
        Ok(bytes)
    }

    fn persist_catalogue(&self, record: ScrapbookRecord) -> Result<ScrapbookRecord, ErrorCode> {
        let directory = self.data_dir.join("scrapbooks").join(&record.id);
        fs::create_dir_all(&directory).map_err(|_| ErrorCode::Internal)?;
        let export = ExportCatalogue {
            kind: SCRAPBOOK_FORMAT.to_string(),
            name: Some(record.name.clone()),
            entries: record.entries.clone(),
        };
        let catalogue = serde_json::to_vec_pretty(&export).map_err(|_| ErrorCode::Internal)?;
        fs::write(directory.join(CATALOGUE_FILE), catalogue).map_err(|_| ErrorCode::Internal)?;
        let report = render_report(&record);
        fs::write(directory.join("report.md"), &report).map_err(|_| ErrorCode::Internal)?;
        let mut record = record;
        record.report_bytes = Some(u64::try_from(report.len()).unwrap_or(u64::MAX));
        Ok(record)
    }
}

// ── record helpers (kept free functions so no lock is held across a borrow) ─────────────────

fn record_clone_ready(
    record: &mut CloneRecord,
    outcome: &Result<(i32, String), ErrorCode>,
    path: &Path,
    stamp: Timestamp,
) -> bool {
    match outcome {
        Ok((0, _)) => {
            record.status = "ready".to_string();
            record.updated_at = stamp;
            record.revision = git_output(path, &["rev-parse", "HEAD"]);
            if let Some(branch) = git_output(path, &["symbolic-ref", "--short", "-q", "HEAD"]) {
                record.branch = Some(branch);
            }
            record.last_error = None;
            true
        }
        Ok((exit, output)) => {
            record.status = "failed".to_string();
            record.updated_at = stamp;
            record.last_error = Some(format!("git clone exited {exit}: {}", tail(output)));
            false
        }
        Err(code) => {
            record.status = "failed".to_string();
            record.updated_at = stamp;
            record.last_error = Some(code.as_str().to_string());
            false
        }
    }
}

fn record_clone_outcome(
    record: &mut CloneRecord,
    outcome: &Result<(i32, String), ErrorCode>,
    stamp: Timestamp,
) -> Result<serde_json::Value, String> {
    let path = PathBuf::from(&record.path);
    let ready = record_clone_ready(record, outcome, &path, stamp);
    if ready {
        Ok(serde_json::json!({
            "clone": record.name,
            "path": record.path,
            "revision": record.revision,
        }))
    } else {
        Err(record
            .last_error
            .clone()
            .unwrap_or_else(|| "clone_failed".to_string()))
    }
}

fn record_pull_outcome(
    record: &mut CloneRecord,
    outcome: &Result<(i32, String), ErrorCode>,
    stamp: Timestamp,
) -> Result<serde_json::Value, String> {
    match outcome {
        Ok((0, _)) => {
            record.revision = git_output(Path::new(&record.path), &["rev-parse", "HEAD"]);
            record.updated_at = stamp;
            record.last_error = None;
            Ok(serde_json::json!({"clone": record.name, "revision": record.revision}))
        }
        Ok((exit, output)) => {
            let message = format!("git pull exited {exit}: {}", tail(output));
            record.last_error = Some(message.clone());
            record.updated_at = stamp;
            Err(message)
        }
        Err(code) => {
            let message = code.as_str().to_string();
            record.last_error = Some(message.clone());
            record.updated_at = stamp;
            Err(message)
        }
    }
}

// ── views ────────────────────────────────────────────────────────────────────────────────────

fn project_view(record: &ProjectRecord) -> ProjectView {
    ProjectView {
        id: record.id.clone(),
        name: record.name.clone(),
        root: record.root.clone(),
        status: record.status.clone(),
        created_at: record.created_at,
        updated_at: record.updated_at,
        spec: record.spec.clone(),
        build: record.build.as_ref().map(|build| ProjectBuildView {
            job: build.job.clone(),
            status: build.status.clone(),
            artifact_sha256: build.artifact_sha256.clone(),
            artifact_bytes: build.artifact_bytes,
            files: build.files,
            error: build.error.clone(),
            started_at: build.started_at,
            finished_at: build.finished_at,
        }),
        artifacts: record
            .artifacts
            .iter()
            .map(|artifact| ProjectArtifactView {
                name: artifact.name.clone(),
                path: artifact.path.clone(),
                bytes: artifact.bytes,
                sha256: artifact.sha256.clone(),
            })
            .collect(),
    }
}

fn clone_view(record: &CloneRecord) -> CloneView {
    CloneView {
        name: record.name.clone(),
        url: record.url.clone(),
        path: record.path.clone(),
        branch: record.branch.clone(),
        revision: record.revision.clone(),
        status: record.status.clone(),
        created_at: record.created_at,
        updated_at: record.updated_at,
        last_error: record.last_error.clone(),
    }
}

fn scrapbook_view(record: &ScrapbookRecord) -> ScrapbookView {
    ScrapbookView {
        id: record.id.clone(),
        name: record.name.clone(),
        root: record.root.clone(),
        path: record.path.clone(),
        status: record.status.clone(),
        files: record.files,
        directories: record.directories,
        bytes: record.bytes,
        created_at: record.created_at,
        updated_at: record.updated_at,
        report_bytes: record.report_bytes,
        bundle_bytes: record.bundle_bytes,
        note: record.note.clone(),
    }
}

// ── validation ───────────────────────────────────────────────────────────────────────────────

fn repo_index_view(record: &RepoIndexRecord) -> RepoIndexView {
    RepoIndexView {
        id: record.id.clone(),
        name: record.name.clone(),
        source_kind: record.source_kind.clone(),
        source: record.source.clone(),
        path: record.path.clone(),
        status: record.status.clone(),
        files: u64::from(record.files),
        directories: u64::from(record.directories),
        bytes: record.bytes,
        licence: record.licence.clone(),
        created_at: record.created_at,
        updated_at: record.updated_at,
        note: record.note.clone(),
    }
}

fn validate_index_name(name: &str) -> Result<(), ErrorCode> {
    if name.trim().is_empty() || name.len() > 120 || name.chars().any(|ch| ch.is_control()) {
        return Err(ErrorCode::InvalidRequest);
    }
    Ok(())
}

fn require_confirm(confirm: Option<&str>) -> Result<(), ErrorCode> {
    if confirm == Some("call") {
        Ok(())
    } else {
        Err(ErrorCode::ConfirmationRequired)
    }
}

fn validate_project_name(name: &str) -> Result<(), ErrorCode> {
    if name.is_empty()
        || name.len() > 64
        || name == "."
        || name == ".."
        || !name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
    {
        return Err(ErrorCode::InvalidRequest);
    }
    Ok(())
}

fn validate_clone_name(name: &str) -> Result<(), ErrorCode> {
    validate_project_name(name)
}

fn validate_picks(picks: &[String]) -> Result<(), ErrorCode> {
    if picks.is_empty() || picks.len() > MAX_PROJECT_PICKS {
        return Err(ErrorCode::InvalidRequest);
    }
    for pick in picks {
        let valid = !pick.is_empty()
            && pick.len() <= 80
            && pick.chars().all(|ch| {
                ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '.' | '_' | '-')
            });
        if !valid {
            return Err(ErrorCode::InvalidRequest);
        }
    }
    Ok(())
}

fn validate_url(url: &str) -> Result<(), ErrorCode> {
    let trimmed = url.trim();
    let prefix_ok = [
        "https://", "http://", "git://", "ssh://", "git@",
        // A local repository URL is read-only for the clone and the clone is always written below
        // `<data>/b8/clones`; it is what the hermetic engine gate clones.
        "file://",
    ]
    .iter()
    .any(|prefix| trimmed.starts_with(prefix));
    if !prefix_ok
        || trimmed.len() > 2048
        || trimmed
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control())
        || trimmed.contains(['\\', '\0'])
        || trimmed.starts_with('-')
    {
        return Err(ErrorCode::InvalidRequest);
    }
    Ok(())
}

fn validate_revision(revision: &str) -> Result<(), ErrorCode> {
    if revision.is_empty()
        || revision.len() > 200
        || revision.starts_with('-')
        || !revision.chars().all(|ch| {
            ch.is_ascii_alphanumeric()
                || matches!(ch, '.' | '_' | '-' | '/' | '@' | '{' | '}' | '^' | '~')
        })
    {
        return Err(ErrorCode::InvalidRequest);
    }
    Ok(())
}

/// Normalise a workspace-relative path: forward slashes, no `..`, no absolute prefix.
fn normalise_relative(value: &str) -> Result<String, ErrorCode> {
    let slash = value.replace('\\', "/");
    if slash.starts_with('/') || slash.starts_with('~') || slash.contains(':') {
        return Err(ErrorCode::InvalidPath);
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in slash.split('/') {
        match part {
            "" | "." => continue,
            ".." => return Err(ErrorCode::PathEscapesRoot),
            other => {
                if other.contains('\0') {
                    return Err(ErrorCode::InvalidPath);
                }
                parts.push(other);
            }
        }
    }
    Ok(parts.join("/"))
}

fn clone_name_from_url(url: &str) -> Result<String, ErrorCode> {
    let trimmed = url.trim().trim_end_matches('/');
    let candidate = if let Some(rest) = trimmed.strip_prefix("git@") {
        rest.rsplit(':').next().unwrap_or(rest)
    } else {
        trimmed.rsplit('/').next().unwrap_or(trimmed)
    };
    let candidate = candidate.trim_end_matches(".git");
    let mut name: String = candidate
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                ch
            } else {
                '-'
            }
        })
        .collect();
    while name.starts_with('-') || name.starts_with('_') {
        name.remove(0);
    }
    if name.is_empty() {
        return Err(ErrorCode::InvalidRequest);
    }
    name.truncate(64);
    validate_clone_name(&name)?;
    Ok(name)
}

fn mint_id() -> String {
    let uuid = uuid::Uuid::now_v7().simple().to_string();
    uuid[..20].to_string()
}

// ── git ──────────────────────────────────────────────────────────────────────────────────────

fn run_git(arguments: &[String], cwd: Option<&Path>) -> Result<(i32, String), ErrorCode> {
    let mut command = std::process::Command::new("git");
    command.args(arguments);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    command.stdin(std::process::Stdio::null());
    codedon_core::process::hide_console(&mut command);
    let output = command.output().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            ErrorCode::GitUnavailable
        } else {
            ErrorCode::GitError
        }
    })?;
    let mut text = String::from_utf8_lossy(&output.stdout).to_string();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    Ok((output.status.code().unwrap_or(-1), text))
}

fn git_output(path: &Path, arguments: &[&str]) -> Option<String> {
    let mut full: Vec<String> = vec!["-C".to_string(), path.display().to_string()];
    full.extend(arguments.iter().map(|value| (*value).to_string()));
    match run_git(&full, None) {
        Ok((0, output)) => {
            let trimmed = output.trim().to_string();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            }
        }
        _ => None,
    }
}

fn tail(text: &str) -> String {
    let trimmed = text.trim();
    let mut chars: Vec<char> = trimmed.chars().collect();
    if chars.len() > 400 {
        chars = chars.split_off(chars.len() - 400);
    }
    chars.into_iter().collect()
}

fn map_library_code(code: &str) -> ErrorCode {
    match code {
        "licence_not_permitted" => ErrorCode::LicenceNotPermitted,
        "unknown_scrap" => ErrorCode::UnknownScrap,
        "library_manifest_invalid" => ErrorCode::LibraryManifestInvalid,
        "library_not_configured" => ErrorCode::LibraryNotConfigured,
        _ => ErrorCode::LibraryScaffoldFailed,
    }
}

// ── the scrapbook scanner ────────────────────────────────────────────────────────────────────

struct ScanOutcome {
    entries: Vec<ScrapbookEntryView>,
    directories: u32,
    bytes: u64,
    note: Option<String>,
}

const SKIP_DIRECTORIES: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    "node_modules",
    "target",
    "dist",
    "build",
    ".venv",
    "__pycache__",
    ".next",
    ".cache",
];

fn scan_scrapbook(base: &Path, licence: Option<String>) -> Result<ScanOutcome, ErrorCode> {
    let mut entries = Vec::new();
    let mut directories: u32 = 0;
    let mut bytes: u64 = 0;
    let mut skipped_large: u32 = 0;
    let mut stack: Vec<PathBuf> = vec![base.to_path_buf()];
    let mut visited: u32 = 0;
    while let Some(directory) = stack.pop() {
        let Ok(read) = fs::read_dir(&directory) else {
            continue;
        };
        for item in read.flatten() {
            visited += 1;
            if visited > 200_000 {
                return Err(ErrorCode::InvalidRequest);
            }
            let path = item.path();
            let Ok(file_type) = item.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            let name = item.file_name().to_string_lossy().to_string();
            if name.starts_with(".codedon") {
                continue;
            }
            if file_type.is_dir() {
                if SKIP_DIRECTORIES.contains(&name.as_str()) {
                    continue;
                }
                directories = directories.saturating_add(1);
                stack.push(path);
                continue;
            }
            if !file_type.is_file() || is_secret_name(&name) {
                continue;
            }
            let Ok(relative) = path.strip_prefix(base) else {
                continue;
            };
            let relative_path = relative
                .components()
                .filter_map(|component| match component {
                    std::path::Component::Normal(value) => {
                        Some(value.to_string_lossy().to_string())
                    }
                    _ => None,
                })
                .collect::<Vec<String>>()
                .join("/");
            let Ok(metadata) = item.metadata() else {
                continue;
            };
            bytes = bytes.saturating_add(metadata.len());
            if metadata.len() > MAX_HASH_BYTES {
                skipped_large = skipped_large.saturating_add(1);
                continue;
            }
            let Ok(digest) = hash_file(&path) else {
                skipped_large = skipped_large.saturating_add(1);
                continue;
            };
            entries.push(ScrapbookEntryView {
                path: relative_path.clone(),
                kind: "file".to_string(),
                bytes: metadata.len(),
                sha256: digest,
                language: language_for(&relative_path),
                licence: licence.clone(),
            });
            if entries.len() >= MAX_SCRAPBOOK_ENTRIES {
                return Ok(ScanOutcome {
                    entries,
                    directories,
                    bytes,
                    note: Some(format!(
                        "the catalogue was truncated at {MAX_SCRAPBOOK_ENTRIES} entries; \
                         {skipped_large} oversized/unreadable files were skipped"
                    )),
                });
            }
        }
    }
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    let note = (skipped_large > 0).then(|| {
        format!(
            "{skipped_large} file(s) exceeded the 64 MiB hash cap and were catalogued without a digest"
        )
    });
    Ok(ScanOutcome {
        entries,
        directories,
        bytes,
        note,
    })
}

fn hash_file(path: &Path) -> Result<String, ErrorCode> {
    let file = fs::File::open(path).map_err(|_| ErrorCode::Internal)?;
    let mut reader = std::io::BufReader::new(file);
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = reader.read(&mut buffer).map_err(|_| ErrorCode::Internal)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn is_secret_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == ".env"
        || lower.starts_with(".env.")
        || lower == "id_rsa"
        || lower == "id_ed25519"
        || lower == "credentials"
        || lower == "credentials.json"
        || lower.ends_with(".pem")
        || lower.ends_with(".key")
        || lower.contains("secret")
        || lower.contains("token")
}

fn language_for(path: &str) -> Option<String> {
    let extension = path.rsplit('.').next()?.to_ascii_lowercase();
    let language = match extension.as_str() {
        "rs" => "rust",
        "ts" | "tsx" => "typescript",
        "js" | "jsx" | "mjs" | "cjs" => "javascript",
        "py" => "python",
        "go" => "go",
        "java" => "java",
        "kt" | "kts" => "kotlin",
        "c" | "h" => "c",
        "cc" | "cpp" | "hpp" => "cpp",
        "cs" => "csharp",
        "rb" => "ruby",
        "php" => "php",
        "swift" => "swift",
        "toml" => "toml",
        "json" => "json",
        "yaml" | "yml" => "yaml",
        "md" | "markdown" => "markdown",
        "html" | "htm" => "html",
        "css" => "css",
        "sh" | "bash" => "shell",
        "ps1" => "powershell",
        "sql" => "sql",
        "xml" => "xml",
        "tex" => "tex",
        _ => return None,
    };
    Some(language.to_string())
}

fn detect_licence(base: &Path) -> Option<String> {
    let mut names: Vec<String> = Vec::new();
    if let Ok(read) = fs::read_dir(base) {
        for item in read.flatten() {
            let name = item.file_name().to_string_lossy().to_string();
            let upper = name.to_ascii_uppercase();
            if upper.starts_with("LICEN") || upper.starts_with("COPYING") {
                names.push(name);
            }
        }
    }
    names.sort();
    for name in names {
        let path = base.join(&name);
        let Ok(metadata) = fs::metadata(&path) else {
            continue;
        };
        if !metadata.is_file() || metadata.len() > 256 * 1024 {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        if let Some(spdx) = spdx_from_text(&text) {
            return Some(spdx);
        }
    }
    None
}

fn spdx_from_text(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    if lower.contains("apache license") && lower.contains("version 2.0") {
        return Some("Apache-2.0".to_string());
    }
    if lower.contains("mit license") {
        return Some("MIT".to_string());
    }
    if lower.contains("mozilla public license") {
        return Some("MPL-2.0".to_string());
    }
    if lower.contains("gnu general public license") {
        if lower.contains("version 3") {
            return Some("GPL-3.0-only".to_string());
        }
        return Some("GPL-2.0-only".to_string());
    }
    if lower.contains("redistribution and use in source and binary forms") {
        if lower.contains("neither the name") {
            return Some("BSD-3-Clause".to_string());
        }
        return Some("BSD-2-Clause".to_string());
    }
    if lower.contains("isc license") {
        return Some("ISC".to_string());
    }
    None
}

/// The report document for one catalogue: the single source both renderers walk.
///
/// The same value feeds `report.md` (written when the catalogue changes) and `/report.pdf`
/// (rendered on demand), so the two artifacts cannot describe different catalogues. Entries are
/// capped at [`MAX_REPORT_ENTRIES`] and the cap is stated, never silent.
fn report_document(record: &ScrapbookRecord) -> ScrapbookReport {
    let licence = record
        .entries
        .iter()
        .find_map(|entry| entry.licence.clone())
        .unwrap_or_else(|| "no licence file was detected".to_string());
    let path = if record.path.is_empty() {
        ".".to_string()
    } else {
        record.path.clone()
    };
    ScrapbookReport {
        title: format!("Scrapbook: {}", record.name),
        subtitle: "Generated by codedon's native catalogue (no repository scraper was run)."
            .to_string(),
        generated_at: record.updated_at.format(),
        summary: vec![
            ("id".to_string(), record.id.clone()),
            ("root".to_string(), record.root.clone()),
            ("path".to_string(), path),
            ("files".to_string(), record.files.to_string()),
            ("directories".to_string(), record.directories.to_string()),
            ("bytes".to_string(), record.bytes.to_string()),
            ("licence".to_string(), licence),
        ],
        note: record.note.clone(),
        entries: record
            .entries
            .iter()
            .take(MAX_REPORT_ENTRIES)
            .map(|entry| ReportEntry {
                path: entry.path.clone(),
                bytes: entry.bytes,
                sha256: entry.sha256.clone(),
                language: entry.language.clone(),
                licence: entry.licence.clone(),
            })
            .collect(),
        total_entries: record.entries.len(),
    }
}

fn render_report(record: &ScrapbookRecord) -> String {
    report_document(record).markdown()
}

// ── the deterministic STORE zip ─────────────────────────────────────────────────────────────

/// One built tree flattened for the deterministic zip writer.
struct ArtifactTree {
    /// Sorted `(relative path, bytes)` pairs.
    entries: Vec<(String, Vec<u8>)>,
    /// The total uncompressed size.
    bytes: u64,
}

fn scan_tree_for_zip(base: &Path) -> Result<Option<ArtifactTree>, ErrorCode> {
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    let mut total: u64 = 0;
    let mut stack = vec![base.to_path_buf()];
    while let Some(directory) = stack.pop() {
        let Ok(read) = fs::read_dir(&directory) else {
            continue;
        };
        for item in read.flatten() {
            let path = item.path();
            let Ok(file_type) = item.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            if file_type.is_dir() {
                stack.push(path);
                continue;
            }
            if !file_type.is_file() {
                continue;
            }
            let Ok(relative) = path.strip_prefix(base) else {
                continue;
            };
            let name = relative
                .components()
                .filter_map(|component| match component {
                    std::path::Component::Normal(value) => {
                        Some(value.to_string_lossy().to_string())
                    }
                    _ => None,
                })
                .collect::<Vec<String>>()
                .join("/");
            let Ok(metadata) = item.metadata() else {
                continue;
            };
            if metadata.len() > MAX_HASH_BYTES {
                continue;
            }
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            total += u64::try_from(bytes.len()).unwrap_or(0);
            entries.push((name, bytes));
        }
    }
    if entries.is_empty() {
        return Ok(None);
    }
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(Some(ArtifactTree {
        entries,
        bytes: total,
    }))
}

fn store_zip(mut entries: Vec<(String, Vec<u8>)>) -> Vec<u8> {
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    let mut output: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    for (name, data) in &entries {
        let name_bytes = name.as_bytes();
        let crc = crc32(data);
        let size = u32::try_from(data.len()).unwrap_or(u32::MAX);
        let offset = u32::try_from(output.len()).unwrap_or(u32::MAX);
        push_u32(&mut output, 0x0403_4b50);
        push_u16(&mut output, 20);
        push_u16(&mut output, 0);
        push_u16(&mut output, 0);
        push_u16(&mut output, 0);
        push_u16(&mut output, 0x21);
        push_u32(&mut output, crc);
        push_u32(&mut output, size);
        push_u32(&mut output, size);
        push_u16(
            &mut output,
            u16::try_from(name_bytes.len()).unwrap_or(u16::MAX),
        );
        push_u16(&mut output, 0);
        output.extend_from_slice(name_bytes);
        output.extend_from_slice(data);

        push_u32(&mut central, 0x0201_4b50);
        push_u16(&mut central, 20);
        push_u16(&mut central, 20);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0x21);
        push_u32(&mut central, crc);
        push_u32(&mut central, size);
        push_u32(&mut central, size);
        push_u16(
            &mut central,
            u16::try_from(name_bytes.len()).unwrap_or(u16::MAX),
        );
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u32(&mut central, 0);
        push_u32(&mut central, offset);
        central.extend_from_slice(name_bytes);
    }
    let central_offset = u32::try_from(output.len()).unwrap_or(u32::MAX);
    let central_size = u32::try_from(central.len()).unwrap_or(u32::MAX);
    output.extend_from_slice(&central);
    push_u32(&mut output, 0x0605_4b50);
    push_u16(&mut output, 0);
    push_u16(&mut output, 0);
    push_u16(
        &mut output,
        u16::try_from(entries.len()).unwrap_or(u16::MAX),
    );
    push_u16(
        &mut output,
        u16::try_from(entries.len()).unwrap_or(u16::MAX),
    );
    push_u32(&mut output, central_size);
    push_u32(&mut output, central_offset);
    push_u16(&mut output, 0);
    output
}

fn push_u16(output: &mut Vec<u8>, value: u16) {
    output.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(output: &mut Vec<u8>, value: u32) {
    output.extend_from_slice(&value.to_le_bytes());
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}
