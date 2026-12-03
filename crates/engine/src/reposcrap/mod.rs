//! The native repository scraper: `add` → `scan` → `extract` → `refresh`, plus
//! search/context/list/report.
//!
//! # What this replaces
//!
//! The old product's repo scrapes were produced by a Python `reposcrap` worker (`tools/reposcrap.py`
//! and `docs/repo-scrapper.md` in the scrap library). The rebuild ships no Python (PARITY:131), so
//! this module is the native implementation of that four-phase pipeline:
//!
//! * [`add`](ReposcrapRuntime::add) clones a git URL shallowly into
//!   `<data>/reposcrap/<name>/repo` and records `url`/`commit`/`branch`/`commit_date`/`clone_date`
//!   in `meta.json`; an existing name is refused unless `force`.
//! * [`scan`](ReposcrapRuntime::scan) statically detects Rust workspace/package candidates,
//!   JS/TS package candidates, Python modules, documentation and CI, and writes `scan.json`. It
//!   copies nothing and runs no repository code.
//! * [`extract`](ReposcrapRuntime::extract) re-applies detection, gates each candidate by licence
//!   policy (`permissive` / `index-only` / `all`), writes the payload trees, per-candidate
//!   `SCRAP.md` records with hashes, `catalog.json`, `inventory.min.json`, `llms.txt`,
//!   `ATTRIBUTION.md` and `REPORT.md`, and optionally runs `cargo check` (recorded honestly as
//!   pass/fail/unverified).
//! * [`refresh`](ReposcrapRuntime::refresh) fetches and fast-forwards (refusing a diverged clone),
//!   diffs candidates by hash and rewrites only what changed, with a `CHANGES.md` tool log. A dry
//!   run reads the target tree through `git archive` and writes nothing.
//!
//! # Confinement
//!
//! Every scrapbook lives below `<data>/reposcrap`; the name is validated as `[a-z0-9._-]` before it
//! is joined, and every git child is argv-only with a bounded wall clock and captured output. No
//! request path reaches a shell, the network is touched only when the caller asks for a clone or a
//! fetch, and `--check` is the only path that executes scraped code.
//!
//! # Where the truth lives
//!
//! The clone directory and the written scrapbook files are the truth; `meta.json` is the index (the
//! same "files are truth, the row is the index" rule B3/B5/B8 use). Jobs run on the B3 durable
//! runner, so a scan/extract/refresh is observable through `GET /v1/jobs/{id}` like every other
//! long action.

mod context;
mod detect;
mod extract;
mod git;
mod licence;
mod refresh;
mod report;
mod search;
mod walk;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use codedon_api::ErrorCode;
use codedon_api::{
    JobView, ReposcrapAddRequest, ReposcrapBookView, ReposcrapCandidateView, ReposcrapCiView,
    ReposcrapContextQuery, ReposcrapContextResponse, ReposcrapDeleteResponse, ReposcrapDocView,
    ReposcrapExtractRequest, ReposcrapGetResponse, ReposcrapJobResponse, ReposcrapListResponse,
    ReposcrapRefreshPlanView, ReposcrapRefreshRequest, ReposcrapRefreshResponse,
};
use codedon_jobs::runner::NativeJob;
use codedon_model::JobPhase;
use serde::{Deserialize, Serialize};

use crate::b3::{JobService, now};

use self::detect::{Candidate, ScanResult};
use self::extract::Catalog;
use self::licence::Policy;

/// The directory below the engine data directory that owns every scrapbook.
pub const DIR_NAME: &str = "reposcrap";
/// The longest accepted scrapbook name.
pub const MAX_NAME: usize = 64;
/// The shallow-clone depth cap.
pub const MAX_DEPTH: u32 = 1000;
/// The default shallow depth.
pub const DEFAULT_DEPTH: u32 = 1;

/// One scrapbook's `meta.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Meta {
    format: String,
    name: String,
    url: String,
    #[serde(default)]
    commit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    previous_commit: Option<String>,
    #[serde(default)]
    branch: String,
    #[serde(default)]
    commit_date: String,
    #[serde(default)]
    clone_date: String,
    #[serde(default)]
    depth: u32,
    #[serde(default = "default_policy")]
    policy: String,
    #[serde(default = "default_status")]
    status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    refreshed_at: Option<String>,
    #[serde(default)]
    refresh_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_refresh: Option<LastRefresh>,
    #[serde(default)]
    candidates: u64,
    #[serde(default)]
    files: u64,
    #[serde(default)]
    bytes: u64,
    #[serde(default)]
    payload_bytes: u64,
    #[serde(default)]
    index_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    licence: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    checked: Option<codedon_api::ReposcrapCheckSummaryView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note: Option<String>,
    #[serde(default)]
    updated_at: String,
}

fn default_policy() -> String {
    "permissive".to_string()
}

fn default_status() -> String {
    "added".to_string()
}

impl Meta {
    fn fresh(name: &str, url: &str, depth: u32, branch: Option<&str>) -> Self {
        Self {
            format: codedon_api::REPOSCRAP_FORMAT.to_string(),
            name: name.to_string(),
            url: url.to_string(),
            commit: String::new(),
            previous_commit: None,
            branch: branch.unwrap_or("").to_string(),
            commit_date: String::new(),
            clone_date: String::new(),
            depth,
            policy: default_policy(),
            status: "cloning".to_string(),
            refreshed_at: None,
            refresh_count: 0,
            last_refresh: None,
            candidates: 0,
            files: 0,
            bytes: 0,
            payload_bytes: 0,
            index_only: true,
            licence: None,
            checked: None,
            note: None,
            updated_at: now_string(),
        }
    }
}

/// One refresh's recorded diff.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct LastRefresh {
    from: String,
    to: String,
    at: String,
    added: u64,
    removed: u64,
    changed: u64,
    unchanged: u64,
}

/// The gap-phase reposcrap runtime, held by [`crate::http::AppState`].
pub struct ReposcrapRuntime {
    /// `<data>/reposcrap` — every scrapbook this runtime owns.
    data_dir: PathBuf,
    /// `<data>/reposcrap.db` — the search index (a cache; never inside a scrapbook).
    index_path: PathBuf,
    /// The B3 durable job runner (every long action is a native job).
    jobs: Arc<JobService>,
    /// Serialises long scrapbook operations (add/scan/extract/refresh).
    gate: tokio::sync::Mutex<()>,
}

impl std::fmt::Debug for ReposcrapRuntime {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ReposcrapRuntime")
            .field("data_dir", &self.data_dir)
            .field("index_path", &self.index_path)
            .finish_non_exhaustive()
    }
}

impl ReposcrapRuntime {
    /// Build the runtime for one engine run.
    #[must_use]
    pub fn start(core: &codedon_core::Core, jobs: Arc<JobService>) -> Arc<Self> {
        let data_dir = PathBuf::from(core.data_dir().as_str()).join(DIR_NAME);
        let index_path = PathBuf::from(core.data_dir().as_str()).join("reposcrap.db");
        Arc::new(Self {
            data_dir,
            index_path,
            jobs,
            gate: tokio::sync::Mutex::new(()),
        })
    }

    // ── list / get / delete ────────────────────────────────────────────────────────────────

    /// `GET /v1/repos/scrap` — every scrapbook, newest first.
    #[must_use]
    pub fn list(&self) -> ReposcrapListResponse {
        let mut books: Vec<ReposcrapBookView> = Vec::new();
        if let Ok(read) = std::fs::read_dir(&self.data_dir) {
            for entry in read.filter_map(Result::ok) {
                if !entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
                    continue;
                }
                let meta = read_meta(&entry.path()).ok();
                if let Some(meta) = meta {
                    books.push(book_view(&meta));
                }
            }
        }
        books.sort_by_key(|book| std::cmp::Reverse(book.clone_date.clone()));
        let total = u64::try_from(books.len()).unwrap_or(u64::MAX);
        ReposcrapListResponse { books, total }
    }

    /// `GET /v1/repos/scrap/{name}` — the row plus the recorded candidates.
    pub fn get(&self, name: &str) -> Result<ReposcrapGetResponse, ErrorCode> {
        let book_dir = self.book_dir(name)?;
        let meta = read_meta(&book_dir)?;
        let catalog = read_catalog(&book_dir).ok();
        let scan = read_scan(&book_dir).ok();
        // A scan after an extract leaves the catalogue stale on purpose (scan copies nothing); the
        // row's `status: "scanned"` says the newer detection is the honest one to show.
        let prefer_scan = meta.status == "scanned";
        let (candidates, docs, ci, truncated) =
            if !prefer_scan && let Some(catalog) = catalog.as_ref() {
                let views: Vec<ReposcrapCandidateView> = catalog
                    .candidates
                    .iter()
                    .take(usize::try_from(codedon_api::REPOSCRAP_CANDIDATE_PAGE).unwrap_or(200))
                    .map(|candidate| candidate.view(catalog.risk_for(candidate).as_deref()))
                    .collect();
                (
                    views,
                    catalog
                        .docs
                        .iter()
                        .map(|doc| ReposcrapDocView {
                            path: doc.path.clone(),
                            bytes: doc.bytes,
                            sha256: doc.sha256.clone(),
                            reference: doc.reference,
                        })
                        .collect(),
                    catalog
                        .ci
                        .iter()
                        .map(|file| ReposcrapCiView {
                            path: file.path.clone(),
                            bytes: file.bytes,
                        })
                        .collect(),
                    catalog.candidates.len() > 500,
                )
            } else if let Some(scan) = scan.as_ref() {
                let views: Vec<ReposcrapCandidateView> = scan
                    .candidates
                    .iter()
                    .take(usize::try_from(codedon_api::REPOSCRAP_CANDIDATE_PAGE).unwrap_or(500))
                    .map(|candidate| candidate.view(None))
                    .collect();
                (
                    views,
                    scan.docs
                        .iter()
                        .map(|doc| ReposcrapDocView {
                            path: doc.path.clone(),
                            bytes: doc.bytes,
                            sha256: doc.sha256.clone(),
                            reference: doc.reference,
                        })
                        .collect(),
                    scan.ci
                        .iter()
                        .map(|file| ReposcrapCiView {
                            path: file.path.clone(),
                            bytes: file.bytes,
                        })
                        .collect(),
                    scan.candidates.len() > 500,
                )
            } else {
                (Vec::new(), Vec::new(), Vec::new(), false)
            };
        Ok(ReposcrapGetResponse {
            book: book_view(&meta),
            candidates,
            docs,
            ci,
            truncated,
        })
    }

    /// `DELETE /v1/repos/scrap/{name}` — remove the row, the clone and the scrapbook files.
    pub fn delete(&self, name: &str) -> Result<ReposcrapDeleteResponse, ErrorCode> {
        let book_dir = self.book_dir(name)?;
        if !book_dir.exists() {
            return Err(ErrorCode::ReposcrapNotFound);
        }
        std::fs::remove_dir_all(&book_dir).map_err(|_| ErrorCode::Internal)?;
        Ok(ReposcrapDeleteResponse {
            name: name.to_string(),
            removed: vec![format!("scrapbook:{name}"), format!("clone:{name}")],
        })
    }

    // ── add ───────────────────────────────────────────────────────────────────────────────

    /// `POST /v1/repos/scrap` — clone a git URL shallowly and record its metadata.
    pub async fn add(
        self: &Arc<Self>,
        request: &ReposcrapAddRequest,
    ) -> Result<ReposcrapJobResponse, ErrorCode> {
        require_confirm(request.confirm.as_deref())?;
        validate_url(&request.url)?;
        let name = match request.name.as_deref() {
            Some(name) => {
                validate_name(name)?;
                name.to_string()
            }
            None => default_name(&request.url)?,
        };
        let depth = request.depth.unwrap_or(DEFAULT_DEPTH).min(MAX_DEPTH);
        if let Some(branch) = request.branch.as_deref() {
            validate_branch(branch)?;
        }
        let book_dir = self.book_dir(&name)?;
        if book_dir.exists() {
            if !request.force {
                return Err(ErrorCode::ReposcrapExists);
            }
            std::fs::remove_dir_all(&book_dir).map_err(|_| ErrorCode::Internal)?;
        }
        std::fs::create_dir_all(book_dir.join("repo")).map_err(|_| ErrorCode::Internal)?;
        let meta = Meta::fresh(&name, &request.url, depth, request.branch.as_deref());
        write_meta(&book_dir, &meta)?;
        let (native, job) = self.submit(Kind::Add, &name).await?;
        let response = ReposcrapJobResponse {
            book: book_view(&meta),
            job: job.clone(),
        };
        let runtime = Arc::clone(self);
        let url = request.url.clone();
        let branch = request.branch.clone();
        let repo = book_dir.join("repo");
        tokio::spawn(async move {
            {
                let _guard = runtime.gate.lock().await;
                let mut arguments: Vec<String> = vec!["clone".to_string()];
                if depth > 0 {
                    arguments.push("--depth".to_string());
                    arguments.push(depth.to_string());
                }
                if let Some(branch) = branch.as_deref() {
                    arguments.push("--branch".to_string());
                    arguments.push(branch.to_string());
                    arguments.push("--single-branch".to_string());
                }
                arguments.push("--no-recurse-submodules".to_string());
                arguments.push("--".to_string());
                arguments.push(url.clone());
                arguments.push(repo.to_string_lossy().to_string());
                let outcome = git::run(&arguments, None, Duration::from_secs(600)).await;
                let mut meta = read_meta(&book_dir)
                    .unwrap_or_else(|_| Meta::fresh(&name, &url, depth, branch.as_deref()));
                let (phase, error, result) = match outcome {
                    Ok(output) if output.success() => {
                        let commit = git::head_commit(&repo).await.unwrap_or_default();
                        let branch_name = match branch.clone() {
                            Some(branch) => branch,
                            None => git::current_branch(&repo).await.unwrap_or_default(),
                        };
                        let commit_date: String =
                            git::commit_date(&repo, &commit).await.unwrap_or_default();
                        meta.commit = commit.clone();
                        meta.branch = branch_name;
                        meta.commit_date = commit_date;
                        meta.clone_date = now_string();
                        meta.status = "added".to_string();
                        meta.updated_at = now_string();
                        let _ = write_meta(&book_dir, &meta);
                        (
                            JobPhase::Succeeded,
                            None,
                            Some(serde_json::json!({
                                "book": name,
                                "commit": commit,
                                "clone": true,
                            })),
                        )
                    }
                    Ok(output) => {
                        let message = output.last_error_line();
                        meta.status = "failed".to_string();
                        meta.note = Some(message.clone());
                        meta.updated_at = now_string();
                        let _ = write_meta(&book_dir, &meta);
                        (
                            JobPhase::Failed,
                            Some(format!("clone_failed: {message}")),
                            None,
                        )
                    }
                    Err(code) => {
                        meta.status = "failed".to_string();
                        meta.note = Some(code.as_str().to_string());
                        meta.updated_at = now_string();
                        let _ = write_meta(&book_dir, &meta);
                        (
                            JobPhase::Failed,
                            Some(format!("clone_failed: {}", code.as_str())),
                            None,
                        )
                    }
                };
                native.finish(phase, error, result).await;
            }
        });
        Ok(response)
    }

    // ── scan ──────────────────────────────────────────────────────────────────────────────

    /// `POST /v1/repos/scrap/{name}/scan` — static detection; writes `scan.json`.
    pub async fn scan(self: &Arc<Self>, name: &str) -> Result<ReposcrapJobResponse, ErrorCode> {
        let book_dir = self.book_dir(name)?;
        let meta = read_meta(&book_dir)?;
        ensure_clone(&book_dir)?;
        let (native, job) = self.submit(Kind::Scan, name).await?;
        let response = ReposcrapJobResponse {
            book: book_view(&meta),
            job: job.clone(),
        };
        let runtime = Arc::clone(self);
        let name_owned = name.to_string();
        tokio::spawn(async move {
            let _guard = runtime.gate.lock().await;
            let book_dir = book_dir.clone();
            let outcome =
                tokio::task::spawn_blocking(move || run_scan(&book_dir, &name_owned)).await;
            settle(native, outcome).await;
        });
        Ok(response)
    }

    // ── extract ───────────────────────────────────────────────────────────────────────────

    /// `POST /v1/repos/scrap/{name}/extract` — apply the licence policy and write the scrapbook.
    pub async fn extract(
        self: &Arc<Self>,
        name: &str,
        request: &ReposcrapExtractRequest,
    ) -> Result<ReposcrapJobResponse, ErrorCode> {
        require_confirm(request.confirm.as_deref())?;
        let book_dir = self.book_dir(name)?;
        let mut meta = read_meta(&book_dir)?;
        ensure_clone(&book_dir)?;
        let policy = parse_policy(request.policy.as_deref(), &meta.policy)?;
        let max_bytes = request
            .max_bytes
            .unwrap_or(codedon_api::REPOSCRAP_DEFAULT_MAX_BYTES)
            .clamp(1, codedon_api::REPOSCRAP_MAX_MAX_BYTES);
        meta.policy = policy.as_str().to_string();
        meta.updated_at = now_string();
        write_meta(&book_dir, &meta)?;
        let (native, job) = self.submit(Kind::Extract, name).await?;
        let response = ReposcrapJobResponse {
            book: book_view(&meta),
            job: job.clone(),
        };
        let runtime = Arc::clone(self);
        let check = request.check;
        tokio::spawn(async move {
            let _guard = runtime.gate.lock().await;
            let outcome = tokio::task::spawn_blocking(move || {
                run_extract(&book_dir, policy, max_bytes, check)
            })
            .await;
            settle(native, outcome).await;
        });
        Ok(response)
    }

    // ── refresh ──────────────────────────────────────────────────────────────────────────

    /// `POST /v1/repos/scrap/{name}/refresh` — plan synchronously, apply as a job.
    pub async fn refresh(
        self: &Arc<Self>,
        name: &str,
        request: &ReposcrapRefreshRequest,
    ) -> Result<ReposcrapRefreshResponse, ErrorCode> {
        require_confirm(request.confirm.as_deref())?;
        let book_dir = self.book_dir(name)?;
        let meta = read_meta(&book_dir)?;
        ensure_clone(&book_dir)?;
        let catalog = read_catalog(&book_dir)?;
        let repo = book_dir.join("repo");
        let fetch = request.fetch.unwrap_or(true);
        let policy = parse_policy(request.policy.as_deref(), &catalog.policy)?;
        let branch = meta.branch.clone();
        if fetch {
            let output = git::run(
                &[
                    "-C".to_string(),
                    repo.to_string_lossy().to_string(),
                    "fetch".to_string(),
                    "--prune".to_string(),
                ],
                None,
                Duration::from_secs(300),
            )
            .await?;
            if !output.success() {
                return Err(ErrorCode::GitError);
            }
        }
        let Some(upstream) = git::upstream_ref(&repo, &branch).await else {
            // No upstream (e.g. a local fixture with no remote): plan against HEAD only.
            let head = git::head_commit(&repo).await?;
            let diff = compare_clone(&repo, &catalog)?;
            let plan = plan_view(
                &meta,
                &head,
                &head,
                &meta.commit_date,
                &diff,
                &[],
                None,
                request.dry_run,
            );
            let response = ReposcrapRefreshResponse {
                book: book_view(&meta),
                dry_run: request.dry_run,
                up_to_date: diff.is_empty() && head == meta.commit,
                plan: Some(plan),
                job: None,
                report_written: false,
            };
            return Ok(response);
        };
        let target = git::resolve(&repo, &upstream).await?;
        let old = git::head_commit(&repo).await?;
        let ancestor = git::is_ancestor(&repo, &old, &target).await?;
        if !ancestor {
            return Err(ErrorCode::ReposcrapDiverged);
        }
        let commit_date = git::commit_date(&repo, &target).await.unwrap_or_default();
        let file_changes = if old == target {
            Vec::new()
        } else {
            git::name_status(&repo, &old, &target).await?
        };
        let (insertions, deletions) = if old == target {
            (0, 0)
        } else {
            git::numstat(&repo, &old, &target).await?
        };
        let diff = if old != target {
            // The plan reads the *target* tree (a git archive extract reads nothing into the clone
            // working tree); the apply job re-reads it after the fast-forward.
            compare_archive(&repo, &target, &catalog)?
        } else {
            compare_clone(&repo, &catalog)?
        };
        let up_to_date = old == target && diff.is_empty();
        let plan = plan_view(
            &meta,
            &old,
            &target,
            &commit_date,
            &diff,
            &file_changes,
            Some((insertions, deletions)),
            request.dry_run,
        );
        if up_to_date || request.dry_run {
            return Ok(ReposcrapRefreshResponse {
                book: book_view(&meta),
                dry_run: request.dry_run,
                up_to_date,
                plan: Some(plan),
                job: None,
                report_written: false,
            });
        }
        let (native, job) = self.submit(Kind::Refresh, name).await?;
        let response = ReposcrapRefreshResponse {
            book: book_view(&meta),
            dry_run: false,
            up_to_date: false,
            plan: Some(plan.clone()),
            job: Some(job.clone()),
            report_written: false,
        };
        let runtime = Arc::clone(self);
        let target_clone = target.clone();
        let old_clone = old.clone();
        let branch_clone = branch.clone();
        let commit_date_clone = commit_date.clone();
        let policy_word = policy.as_str().to_string();
        let files_for_changes = file_changes.clone();
        let report = request.report;
        tokio::spawn(async move {
            let _guard = runtime.gate.lock().await;
            let book_dir_for_index = book_dir.clone();
            let merge_target = target_clone.clone();
            let repo_for_merge = repo.clone();
            if old_clone != target_clone {
                let output = git::run(
                    &[
                        "-C".to_string(),
                        repo_for_merge.to_string_lossy().to_string(),
                        "merge".to_string(),
                        "--ff-only".to_string(),
                        merge_target,
                    ],
                    None,
                    Duration::from_secs(300),
                )
                .await;
                match output {
                    Ok(output) if output.success() => {}
                    Ok(output) => {
                        native
                            .finish(
                                JobPhase::Failed,
                                Some(format!(
                                    "ff_only_merge_failed: {}",
                                    output.last_error_line()
                                )),
                                None,
                            )
                            .await;
                        return;
                    }
                    Err(code) => {
                        native
                            .finish(
                                JobPhase::Failed,
                                Some(format!("ff_only_merge_failed: {}", code.as_str())),
                                None,
                            )
                            .await;
                        return;
                    }
                }
            }
            let outcome = tokio::task::spawn_blocking(move || {
                run_refresh_apply(
                    &book_dir,
                    &catalog,
                    &target_clone,
                    &old_clone,
                    &branch_clone,
                    &commit_date_clone,
                    &policy_word,
                    &files_for_changes,
                    (insertions, deletions),
                    report,
                )
            })
            .await;
            if matches!(outcome, Ok(Ok(_))) {
                let index_path = runtime.index_path.clone();
                let book_dir = book_dir_for_index;
                let _ = tokio::task::spawn_blocking(move || {
                    if let Ok(catalog) = read_catalog(&book_dir) {
                        let repo = book_dir.join("repo");
                        let book = search::IndexBook {
                            name: &catalog.name,
                            commit: &catalog.commit,
                            book_dir: &book_dir,
                            clone_root: &repo,
                            catalog: &catalog,
                        };
                        let _ = search::reindex_book(&index_path, &book);
                    }
                })
                .await;
            }
            settle(native, outcome).await;
        });
        Ok(response)
    }

    // ── search / context / report ─────────────────────────────────────────────────────────

    /// `GET /v1/repos/scrap/search` — code search across scrapbooks.
    pub async fn search(
        &self,
        query: &codedon_api::ReposcrapSearchQuery,
    ) -> Result<codedon_api::ReposcrapSearchResponse, ErrorCode> {
        let owned = self.owned_books(query.book.as_deref())?;
        let index_path = self.index_path.clone();
        let input = search::SearchInput {
            query: query.q.clone().unwrap_or_default(),
            book: query.book.clone(),
            ext: split_extensions(query.ext.as_deref()),
            limit: query.limit,
            mode: query.mode.clone(),
            rebuild: query.rebuild,
        };
        tokio::task::spawn_blocking(move || {
            let books: Vec<search::IndexBook<'_>> = owned.iter().map(OwnedBook::as_index).collect();
            search::search(&index_path, &books, &input)
        })
        .await
        .map_err(|_| ErrorCode::Internal)?
    }

    /// `GET /v1/repos/scrap/{name}/context/{id}` — a bounded, deterministic context pack.
    pub async fn context(
        &self,
        name: &str,
        id: &str,
        query: &ReposcrapContextQuery,
    ) -> Result<ReposcrapContextResponse, ErrorCode> {
        let book_dir = self.book_dir(name)?;
        let catalog = read_catalog(&book_dir)?;
        let candidate = catalog
            .candidates
            .iter()
            .find(|candidate| candidate.id == id)
            .ok_or(ErrorCode::ReposcrapCandidateNotFound)?
            .clone();
        let max_bytes = query
            .max_bytes
            .unwrap_or(codedon_api::REPOSCRAP_CONTEXT_DEFAULT_BYTES)
            .clamp(
                codedon_api::REPOSCRAP_CONTEXT_MIN_BYTES,
                codedon_api::REPOSCRAP_CONTEXT_MAX_BYTES,
            );
        tokio::task::spawn_blocking(move || {
            let repo = book_dir.join("repo");
            let input = context::ContextInput {
                book_dir: &book_dir,
                clone_root: &repo,
                catalog: &catalog,
                candidate: &candidate,
                max_bytes,
            };
            context::build(&input)
        })
        .await
        .map_err(|_| ErrorCode::Internal)?
    }

    /// `GET /v1/repos/scrap/{name}/report.md` — the Markdown report.
    pub fn report_markdown(&self, name: &str) -> Result<String, ErrorCode> {
        let catalog = read_catalog(&self.book_dir(name)?)?;
        Ok(catalog.report().markdown())
    }

    /// `GET /v1/repos/scrap/{name}/report.pdf` — the deterministic PDF report.
    pub fn report_pdf(&self, name: &str) -> Result<Vec<u8>, ErrorCode> {
        let catalog = read_catalog(&self.book_dir(name)?)?;
        Ok(catalog.report().pdf())
    }

    // ── helpers ─────────────────────────────────────────────────────────────────────────

    /// One book's owned view for the searcher.
    fn owned_books(&self, only: Option<&str>) -> Result<Vec<OwnedBook>, ErrorCode> {
        if let Some(name) = only {
            let book_dir = self.book_dir(name)?;
            let catalog = read_catalog(&book_dir)?;
            let clone_root = book_dir.join("repo");
            return Ok(vec![OwnedBook {
                book_dir,
                clone_root,
                catalog,
            }]);
        }
        let mut books = Vec::new();
        if let Ok(read) = std::fs::read_dir(&self.data_dir) {
            let mut directories: Vec<PathBuf> = read
                .filter_map(Result::ok)
                .filter(|entry| entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false))
                .map(|entry| entry.path())
                .collect();
            directories.sort();
            for book_dir in directories {
                if let Ok(catalog) = read_catalog(&book_dir) {
                    let clone_root = book_dir.join("repo");
                    books.push(OwnedBook {
                        book_dir,
                        clone_root,
                        catalog,
                    });
                }
            }
        }
        Ok(books)
    }

    /// The confined directory of one scrapbook.
    fn book_dir(&self, name: &str) -> Result<PathBuf, ErrorCode> {
        validate_name(name)?;
        let path = self.data_dir.join(name);
        if !path.starts_with(&self.data_dir) {
            return Err(ErrorCode::PathEscapesRoot);
        }
        Ok(path)
    }

    /// Submit one native job row and return its handle and wire view.
    async fn submit(&self, kind: Kind, name: &str) -> Result<(NativeJob, JobView), ErrorCode> {
        let native = self
            .jobs
            .runner()
            .submit_native(
                None,
                kind.as_str(),
                Some(format!("reposcrap {name}")),
                "workspace:local".to_string(),
            )
            .await;
        let job = self.jobs.get(&native.row().id)?;
        Ok((native, job))
    }
}

/// The job kinds this runtime submits.
#[derive(Debug, Clone, Copy)]
enum Kind {
    Add,
    Scan,
    Extract,
    Refresh,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Add => "reposcrap_add",
            Self::Scan => "reposcrap_scan",
            Self::Extract => "reposcrap_extract",
            Self::Refresh => "reposcrap_refresh",
        }
    }
}

/// One book owned by the searcher (the catalog is kept alive for the `IndexBook` borrows).
struct OwnedBook {
    book_dir: PathBuf,
    clone_root: PathBuf,
    catalog: Catalog,
}

impl OwnedBook {
    fn as_index(&self) -> search::IndexBook<'_> {
        search::IndexBook {
            name: &self.catalog.name,
            commit: &self.catalog.commit,
            book_dir: &self.book_dir,
            clone_root: &self.clone_root,
            catalog: &self.catalog,
        }
    }
}

// ── blocking phase runners ────────────────────────────────────────────────────────────────

/// Scan the clone and write `scan.json`.
fn run_scan(book_dir: &Path, name: &str) -> Result<serde_json::Value, ErrorCode> {
    let mut meta = read_meta(book_dir)?;
    let scanned = detect::scan(
        &book_dir.join("repo"),
        name,
        &meta.commit,
        &meta.branch,
        &now_string(),
    );
    write_json(&book_dir.join("scan.json"), &scanned)?;
    meta.candidates = u64::try_from(scanned.candidates.len()).unwrap_or(u64::MAX);
    meta.files = scanned
        .candidates
        .iter()
        .map(|candidate| candidate.files)
        .sum();
    meta.bytes = scanned
        .candidates
        .iter()
        .map(|candidate| candidate.bytes)
        .sum();
    meta.payload_bytes = 0;
    meta.index_only = true;
    meta.licence = root_licence(&scanned);
    meta.status = "scanned".to_string();
    meta.note = scanned.note.clone();
    meta.updated_at = now_string();
    write_meta(book_dir, &meta)?;
    Ok(serde_json::json!({
        "book": name,
        "candidates": meta.candidates,
        "docs": scanned.docs.len(),
        "ci": scanned.ci.len(),
        "truncated": scanned.truncated,
    }))
}

/// Ensure a scan exists (re-running detection when the book was only added) and extract it.
fn run_extract(
    book_dir: &Path,
    policy: Policy,
    max_bytes: u64,
    check: bool,
) -> Result<serde_json::Value, ErrorCode> {
    let mut meta = read_meta(book_dir)?;
    let repo = book_dir.join("repo");
    ensure_clone(book_dir)?;
    let scan = match read_scan(book_dir) {
        Ok(scan) if scan.commit == meta.commit => scan,
        _ => {
            let scanned =
                detect::scan(&repo, &meta.name, &meta.commit, &meta.branch, &now_string());
            write_json(&book_dir.join("scan.json"), &scanned)?;
            scanned
        }
    };
    let input = extract::ExtractInput {
        root: &repo,
        book_dir,
        url: &meta.url,
        commit: &meta.commit,
        branch: &meta.branch,
        scan: &scan,
        policy,
        max_bytes,
        check,
        extracted_at: &now_string(),
    };
    let catalog = extract::extract(&input)?;
    meta.policy = policy.as_str().to_string();
    meta.status = "extracted".to_string();
    meta.candidates = catalog.totals.candidates;
    meta.files = catalog.totals.files;
    meta.bytes = catalog.totals.bytes;
    meta.payload_bytes = catalog.totals.payload_bytes;
    meta.index_only = catalog.totals.index_only == catalog.totals.candidates;
    meta.licence = catalog.root_licence();
    meta.checked = Some(codedon_api::ReposcrapCheckSummaryView {
        pass: catalog.checks.pass,
        fail: catalog.checks.fail,
        unverified: catalog.checks.unverified,
    });
    meta.note = catalog.note.clone();
    meta.updated_at = now_string();
    write_meta(book_dir, &meta)?;
    Ok(serde_json::json!({
        "book": meta.name,
        "policy": meta.policy,
        "candidates": meta.candidates,
        "files": meta.files,
        "payload_bytes": meta.payload_bytes,
        "index_only": meta.index_only,
        "checks": meta.checked,
    }))
}

/// Apply one refresh to the working tree (the fast-forward already happened).
#[allow(clippy::too_many_arguments)]
fn run_refresh_apply(
    book_dir: &Path,
    old_catalog: &Catalog,
    new_commit: &str,
    old_commit: &str,
    branch: &str,
    commit_date: &str,
    policy_word: &str,
    file_changes: &[(String, String)],
    line_delta: (u64, u64),
    report: bool,
) -> Result<serde_json::Value, ErrorCode> {
    let mut meta = read_meta(book_dir)?;
    let repo = book_dir.join("repo");
    let policy = Policy::parse(policy_word).unwrap_or(Policy::Permissive);
    let scan = detect::scan(&repo, &meta.name, new_commit, branch, &now_string());
    let diff = refresh::compare(old_catalog, &scan, &repo);
    let mut old_by_id: BTreeMap<String, Candidate> = old_catalog
        .candidates
        .iter()
        .map(|candidate| (candidate.id.clone(), candidate.clone()))
        .collect();
    let mut candidates: Vec<Candidate> = Vec::new();
    // The refresh re-applies the recorded payload budget to the *changed* set: unchanged payload
    // trees are not re-copied, so their bytes are already spent.
    let mut remaining = old_catalog.max_bytes;
    let mut stats = extract::ExtractStats::default();
    for candidate in &diff.candidates {
        let is_changed = diff.added.contains(&candidate.id) || diff.changed.contains(&candidate.id);
        if !is_changed && let Some(previous) = old_by_id.remove(&candidate.id) {
            // Unchanged: keep the payload tree and the recorded build status byte-for-byte.
            let mut kept = candidate.clone();
            kept.payload = previous.payload.clone();
            kept.hash = previous.hash.clone();
            kept.payload_path = previous.payload_path.clone();
            kept.index_only = previous.index_only;
            kept.extraction_reason = previous.extraction_reason.clone();
            kept.build = previous.build.clone();
            kept.recount();
            stats.total_bytes = stats.total_bytes.saturating_add(kept.bytes);
            if kept.index_only {
                stats.index_only += 1;
            } else {
                stats.payload_files = stats
                    .payload_files
                    .saturating_add(u64::try_from(kept.payload.len()).unwrap_or(0));
                stats.payload_bytes = stats.payload_bytes.saturating_add(kept.bytes);
                remaining = remaining.saturating_sub(kept.bytes);
            }
            candidates.push(kept);
            continue;
        }
        let mut changed = candidate.clone();
        let input = extract::ExtractInput {
            root: &repo,
            book_dir,
            url: &meta.url,
            commit: new_commit,
            branch,
            scan: &scan,
            policy,
            max_bytes: old_catalog.max_bytes,
            check: false,
            extracted_at: &now_string(),
        };
        extract::extract_one(&input, &mut changed, &mut remaining, &mut stats)?;
        candidates.push(changed);
    }
    // Removed candidates lose their records and payloads.
    for id in &diff.removed {
        let directory = book_dir.join("scraps").join(id);
        if directory.exists() {
            std::fs::remove_dir_all(&directory).map_err(|_| ErrorCode::Internal)?;
        }
    }
    let checks = extract::CheckSummary {
        pass: u64::try_from(
            candidates
                .iter()
                .filter(|candidate| candidate.build.status == "pass")
                .count(),
        )
        .unwrap_or(u64::MAX),
        fail: u64::try_from(
            candidates
                .iter()
                .filter(|candidate| candidate.build.status == "fail")
                .count(),
        )
        .unwrap_or(u64::MAX),
        unverified: u64::try_from(
            candidates
                .iter()
                .filter(|candidate| {
                    candidate.build.status != "pass" && candidate.build.status != "fail"
                })
                .count(),
        )
        .unwrap_or(u64::MAX),
    };
    let catalog = Catalog {
        format: codedon_api::REPOSCRAP_CATALOG_FORMAT.to_string(),
        name: meta.name.clone(),
        url: meta.url.clone(),
        commit: new_commit.to_string(),
        branch: branch.to_string(),
        scanned_at: scan.scanned_at.clone(),
        extracted_at: now_string(),
        policy: policy_word.to_string(),
        max_bytes: old_catalog.max_bytes,
        checks,
        totals: extract::CatalogTotals {
            candidates: u64::try_from(candidates.len()).unwrap_or(u64::MAX),
            files: stats.payload_files,
            payload_bytes: stats.payload_bytes,
            bytes: stats.total_bytes,
            index_only: stats.index_only,
        },
        candidates,
        docs: scan.docs.clone(),
        ci: scan.ci.clone(),
        licences: scan.licences.clone(),
        note: scan.note.clone(),
        truncated: scan.truncated,
    };
    extract::write_aggregates(book_dir, &catalog)?;
    let refreshed_at = now_string();
    let changes = refresh::changes_markdown(
        &meta.name,
        old_commit,
        new_commit,
        branch,
        commit_date,
        policy_word,
        &diff,
        file_changes,
        line_delta.0,
        line_delta.1,
        false,
        &refreshed_at,
    );
    extract::write_atomic(&book_dir.join("CHANGES.md"), changes.as_bytes())?;
    if report || book_dir.join("REPORT.pdf").exists() {
        let bytes = catalog.report().pdf();
        extract::write_atomic(&book_dir.join("REPORT.pdf"), &bytes)?;
    }
    meta.commit = new_commit.to_string();
    meta.previous_commit = Some(old_commit.to_string());
    meta.branch = branch.to_string();
    meta.commit_date = commit_date.to_string();
    meta.status = "extracted".to_string();
    meta.policy = policy_word.to_string();
    meta.refreshed_at = Some(refreshed_at.clone());
    meta.refresh_count = meta.refresh_count.saturating_add(1);
    meta.last_refresh = Some(LastRefresh {
        from: old_commit.to_string(),
        to: new_commit.to_string(),
        at: refreshed_at,
        added: u64::try_from(diff.added.len()).unwrap_or(0),
        removed: u64::try_from(diff.removed.len()).unwrap_or(0),
        changed: u64::try_from(diff.changed.len()).unwrap_or(0),
        unchanged: u64::try_from(diff.unchanged.len()).unwrap_or(0),
    });
    meta.candidates = catalog.totals.candidates;
    meta.files = catalog.totals.files;
    meta.bytes = catalog.totals.bytes;
    meta.payload_bytes = catalog.totals.payload_bytes;
    meta.index_only = catalog.totals.index_only == catalog.totals.candidates;
    meta.licence = catalog.root_licence();
    meta.checked = Some(codedon_api::ReposcrapCheckSummaryView {
        pass: catalog.checks.pass,
        fail: catalog.checks.fail,
        unverified: catalog.checks.unverified,
    });
    meta.updated_at = now_string();
    write_meta(book_dir, &meta)?;
    Ok(serde_json::json!({
        "book": meta.name,
        "old_commit": old_commit,
        "new_commit": new_commit,
        "added": diff.added.len(),
        "removed": diff.removed.len(),
        "changed": diff.changed.len(),
        "unchanged": diff.unchanged.len(),
        "changes_md": "CHANGES.md",
        "report_written": report,
    }))
}

/// Scan the clone's working tree and compare against its catalogue.
fn compare_clone(repo: &Path, catalog: &Catalog) -> Result<refresh::RefreshDiff, ErrorCode> {
    let meta = read_meta(repo.parent().ok_or(ErrorCode::Internal)?)?;
    let scan = detect::scan(repo, &meta.name, &meta.commit, &meta.branch, &now_string());
    Ok(refresh::compare(catalog, &scan, repo))
}

/// Dry-run: extract the target commit's tree with `git archive`, scan it and compare.
fn compare_archive(
    repo: &Path,
    target: &str,
    catalog: &Catalog,
) -> Result<refresh::RefreshDiff, ErrorCode> {
    let book_dir = repo.parent().ok_or(ErrorCode::Internal)?;
    let meta = read_meta(book_dir)?;
    let archive = run_git_archive(repo, target)?;
    let temporary = book_dir.join(format!(".refresh-{}", std::process::id()));
    if temporary.exists() {
        std::fs::remove_dir_all(&temporary).map_err(|_| ErrorCode::Internal)?;
    }
    let result = (|| {
        refresh::extract_tar(&archive, &temporary)?;
        let scan = detect::scan(&temporary, &meta.name, target, &meta.branch, &now_string());
        Ok(refresh::compare(catalog, &scan, &temporary))
    })();
    let _ = std::fs::remove_dir_all(&temporary);
    result
}

/// Blocking `git archive` (dry runs read the tree without touching the clone).
fn run_git_archive(repo: &Path, target: &str) -> Result<Vec<u8>, ErrorCode> {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .arg("archive")
        .arg("--format=tar")
        .arg(target)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|_| ErrorCode::GitUnavailable)?;
    if !output.status.success() {
        return Err(ErrorCode::GitError);
    }
    if output.stdout.len() as u64 > refresh::MAX_ARCHIVE_BYTES {
        return Err(ErrorCode::GitOutputLimit);
    }
    Ok(output.stdout)
}

// ── job settlement ────────────────────────────────────────────────────────────────────────

/// Turn one blocking task's outcome into a job settlement.
async fn settle(
    native: NativeJob,
    outcome: Result<Result<serde_json::Value, ErrorCode>, tokio::task::JoinError>,
) {
    match outcome {
        Ok(Ok(value)) => native.finish(JobPhase::Succeeded, None, Some(value)).await,
        Ok(Err(code)) => {
            native
                .finish(
                    JobPhase::Failed,
                    Some(format!("{}: {}", code.as_str(), refusal_message(code))),
                    None,
                )
                .await;
        }
        Err(error) => {
            native
                .finish(
                    JobPhase::Failed,
                    Some(format!("the job panicked: {error}")),
                    None,
                )
                .await;
        }
    }
}

/// A typed refusal's prose (the job error text; codes stay stable).
fn refusal_message(code: ErrorCode) -> &'static str {
    match code {
        ErrorCode::GitUnavailable => "git is not installed or not on PATH",
        ErrorCode::GitTimeout => "a git command exceeded its deadline",
        ErrorCode::GitError => "a git command failed",
        ErrorCode::GitOutputLimit => "git output exceeded the cap",
        ErrorCode::FileTooLarge => "the tree exceeds the bounded extract cap",
        ErrorCode::PathEscapesRoot => "an archive entry tried to leave the extract directory",
        ErrorCode::UnsupportedMediaType => "the archive format is not supported",
        _ => "the scrapbook operation failed",
    }
}

// ── plan views ────────────────────────────────────────────────────────────────────────────

/// Build the wire plan for a refresh.
#[allow(clippy::too_many_arguments)]
fn plan_view(
    meta: &Meta,
    old_commit: &str,
    new_commit: &str,
    commit_date: &str,
    diff: &refresh::RefreshDiff,
    file_changes: &[(String, String)],
    line_delta: Option<(u64, u64)>,
    dry_run: bool,
) -> ReposcrapRefreshPlanView {
    let (insertions, deletions) = line_delta.unwrap_or((0, 0));
    ReposcrapRefreshPlanView {
        format: codedon_api::REPOSCRAP_REFRESH_FORMAT.to_string(),
        old_commit: old_commit.to_string(),
        new_commit: new_commit.to_string(),
        commit_range: if old_commit == new_commit {
            String::new()
        } else {
            format!("{old_commit}..{new_commit}")
        },
        branch: meta.branch.clone(),
        commit_date: commit_date.to_string(),
        up_to_date: old_commit == new_commit && diff.is_empty(),
        added: diff.added.clone(),
        removed: diff.removed.clone(),
        changed: diff.changed.clone(),
        unchanged: {
            let mut unchanged = diff.unchanged.clone();
            unchanged.truncate(200);
            unchanged
        },
        payloads_updated: if dry_run {
            Vec::new()
        } else {
            diff.added
                .iter()
                .chain(diff.changed.iter())
                .cloned()
                .collect()
        },
        payloads_removed: if dry_run {
            Vec::new()
        } else {
            diff.removed.clone()
        },
        file_changes: file_changes
            .iter()
            .take(200)
            .map(|(status, path)| codedon_api::ReposcrapFileChangeView {
                status: status.clone(),
                path: path.clone(),
            })
            .collect(),
        files_changed: u64::try_from(file_changes.len()).unwrap_or(u64::MAX),
        insertions,
        deletions,
    }
}

/// The repository-root licence expression, when detected.
fn root_licence(scan: &ScanResult) -> Option<String> {
    scan.licences
        .iter()
        .find(|entry| !entry.path.contains('/'))
        .and_then(|entry| entry.licence.spdx.clone())
}

// ── files ────────────────────────────────────────────────────────────────────────────────

/// `<book>/meta.json`.
fn read_meta(book_dir: &Path) -> Result<Meta, ErrorCode> {
    read_json(&book_dir.join("meta.json"))
}

/// Write `<book>/meta.json` atomically.
fn write_meta(book_dir: &Path, meta: &Meta) -> Result<(), ErrorCode> {
    write_json(&book_dir.join("meta.json"), meta)
}

/// `<book>/scan.json`.
fn read_scan(book_dir: &Path) -> Result<ScanResult, ErrorCode> {
    read_json(&book_dir.join("scan.json"))
}

/// `<book>/catalog.json`.
fn read_catalog(book_dir: &Path) -> Result<Catalog, ErrorCode> {
    read_json(&book_dir.join("catalog.json"))
}

/// Read one JSON artifact.
fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, ErrorCode> {
    let text = std::fs::read_to_string(path).map_err(|_| ErrorCode::ReposcrapNotFound)?;
    serde_json::from_str(&text).map_err(|_| ErrorCode::Internal)
}

/// Write one JSON artifact atomically.
fn write_json<T: serde::Serialize>(path: &Path, value: &T) -> Result<(), ErrorCode> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|_| ErrorCode::Internal)?;
    extract::write_atomic(path, &bytes)
}

/// The wire row for one `meta.json`.
fn book_view(meta: &Meta) -> ReposcrapBookView {
    ReposcrapBookView {
        name: meta.name.clone(),
        url: meta.url.clone(),
        commit: meta.commit.clone(),
        previous_commit: meta.previous_commit.clone(),
        branch: meta.branch.clone(),
        commit_date: meta.commit_date.clone(),
        clone_date: meta.clone_date.clone(),
        depth: meta.depth,
        status: meta.status.clone(),
        policy: meta.policy.clone(),
        candidates: meta.candidates,
        files: meta.files,
        bytes: meta.bytes,
        index_only: meta.index_only,
        licence: meta.licence.clone(),
        refreshed_at: meta.refreshed_at.clone(),
        refresh_count: meta.refresh_count,
        checked: meta.checked.clone(),
        note: meta.note.clone(),
    }
}

// ── validation ───────────────────────────────────────────────────────────────────────────

/// Require the explicit write confirmation every mutating scrapbook route takes.
fn require_confirm(value: Option<&str>) -> Result<(), ErrorCode> {
    if value == Some("call") {
        Ok(())
    } else {
        Err(ErrorCode::ConfirmationRequired)
    }
}

/// Validate a scrapbook name (`[a-z0-9][a-z0-9._-]{0,63}`, no `..`).
pub fn validate_name(name: &str) -> Result<(), ErrorCode> {
    if name.is_empty() || name.len() > MAX_NAME || name == "." || name == ".." {
        return Err(ErrorCode::InvalidRequest);
    }
    let mut bytes = name.bytes();
    let Some(first) = bytes.next() else {
        return Err(ErrorCode::InvalidRequest);
    };
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return Err(ErrorCode::InvalidRequest);
    }
    if !bytes.all(|byte| {
        byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'_' | b'-')
    }) {
        return Err(ErrorCode::InvalidRequest);
    }
    if name.contains("..") {
        return Err(ErrorCode::InvalidRequest);
    }
    Ok(())
}

/// Validate a clone URL: an explicit remote scheme, or an existing local directory.
fn validate_url(url: &str) -> Result<(), ErrorCode> {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.len() > 4096 {
        return Err(ErrorCode::InvalidRequest);
    }
    if trimmed.chars().any(|character| {
        character == '\0' || character == '\n' || character == '\r' || character.is_control()
    }) {
        return Err(ErrorCode::InvalidRequest);
    }
    let lower = trimmed.to_ascii_lowercase();
    if ["https://", "http://", "ssh://", "git://", "file://"]
        .iter()
        .any(|prefix| lower.starts_with(prefix))
    {
        return Ok(());
    }
    // A local path is accepted (the old tool converted it to a `file://` URL; git accepts both).
    let path = Path::new(trimmed);
    if path.is_absolute() && path.exists() {
        return Ok(());
    }
    Err(ErrorCode::InvalidRequest)
}

/// A branch/ref name that cannot be an option or a range.
fn validate_branch(branch: &str) -> Result<(), ErrorCode> {
    if branch.is_empty() || branch.len() > 256 || branch.starts_with('-') {
        return Err(ErrorCode::InvalidRequest);
    }
    if branch.contains("..")
        || branch.contains(' ')
        || branch.contains('\0')
        || branch.chars().any(char::is_control)
    {
        return Err(ErrorCode::InvalidRequest);
    }
    Ok(())
}

/// The default scrapbook name: the URL basename, `.git` stripped, sanitised.
fn default_name(url: &str) -> Result<String, ErrorCode> {
    let trimmed = url.trim().trim_end_matches('/');
    let basename = trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(trimmed)
        .trim_end_matches(".git");
    let mut name = String::new();
    for character in basename.chars() {
        if character.is_ascii_alphanumeric() {
            name.extend(character.to_lowercase());
        } else if !name.ends_with('-') && !name.is_empty() {
            name.push('-');
        }
    }
    let name = name.trim_matches('-').to_string();
    if name.is_empty() {
        return Err(ErrorCode::InvalidRequest);
    }
    let mut name = name;
    name.truncate(MAX_NAME);
    name = name.trim_matches('-').to_string();
    validate_name(&name)?;
    Ok(name)
}

/// Parse the wire policy word, falling back to the book's recorded policy.
fn parse_policy(requested: Option<&str>, fallback: &str) -> Result<Policy, ErrorCode> {
    match requested {
        Some(word) => Policy::parse(word).ok_or(ErrorCode::InvalidRequest),
        None => Policy::parse(fallback).ok_or(ErrorCode::InvalidRequest),
    }
}

/// A comma-separated extension filter.
fn split_extensions(value: Option<&str>) -> Vec<String> {
    value
        .map(|value| {
            value
                .split(',')
                .map(|part| part.trim().trim_start_matches('.').to_ascii_lowercase())
                .filter(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric()))
                .collect()
        })
        .unwrap_or_default()
}

/// Ensure the clone directory exists and is a git work tree.
fn ensure_clone(book_dir: &Path) -> Result<(), ErrorCode> {
    let repo = book_dir.join("repo");
    if !repo.is_dir() || !repo.join(".git").exists() {
        return Err(ErrorCode::FileNotFound);
    }
    Ok(())
}

/// The canonical RFC 3339 UTC now.
fn now_string() -> String {
    now().format()
}

#[cfg(test)]
mod tests {
    use super::{default_name, split_extensions, validate_branch, validate_name, validate_url};

    #[test]
    fn names_are_confined_and_urls_are_not_options() {
        assert!(validate_name("repo-a").is_ok());
        assert!(validate_name("repo.a_b").is_ok());
        assert!(validate_name("Repo").is_err());
        assert!(validate_name("../escape").is_err());
        assert!(validate_name("").is_err());
        assert!(validate_name(&"a".repeat(65)).is_err());
        assert_eq!(
            default_name("https://github.com/BurntSushi/ripgrep.git").expect("name"),
            "ripgrep"
        );
        assert_eq!(
            default_name("https://example.test/Some_Repo/").expect("name"),
            "some-repo"
        );
        assert!(validate_url("https://example.test/a.git").is_ok());
        assert!(validate_url("--upload-pack=evil").is_err());
        assert!(validate_url("").is_err());
        assert!(validate_branch("main").is_ok());
        assert!(validate_branch("--depth=1").is_err());
        assert!(validate_branch("a..b").is_err());
        assert_eq!(
            split_extensions(Some("rs, PY ,.md")),
            vec!["rs", "py", "md"]
        );
        assert!(split_extensions(Some("r s")).is_empty());
    }
}
