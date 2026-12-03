//! `/v1/projects`, `/v1/clones`, `/v1/repos` and `/v1/scrapbooks` — the B8.7 orchestration
//! surface (schema revision 17).
//!
//! The old engine's last proxied write families, rebuilt natively:
//!
//! | family | routes |
//! | --- | --- |
//! | projects | list/create/get/delete, `rebuild`, `update`, `spec` GET+POST, `download`, `bundle`, `licence-bundle` |
//! | clones/repos | `POST /v1/repos` (clone + project in one job), `GET`/`POST /v1/clones`, `pull`, `checkout`, `DELETE` |
//! | scrapbooks | list/create/get, `add`, `import`, `remove`, `DELETE`, `report.md`, `report.pdf`, `bundle.zip` |
//!
//! A project record is the durable index; the built tree and its artifacts are files under the
//! engine's data directory. A clone is a real `git clone` under `<data>/clones/<name>`. A scrapbook
//! is a native catalogue (path/size/sha256/language/licence per file) of one registered workspace
//! directory, with a generated Markdown report and a deterministic STORE zip.
//!
//! # Refusal rules (the old contract's, kept)
//!
//! Every mutating route requires `confirm: "call"` — the B5 scaffold/vend rule. A root is always a
//! **registered, trusted workspace id**, never a client-supplied path (except a scrapbook's
//! workspace-relative `path`, which is confined below the workspace root). `report.pdf` renders the
//! same typed report document as `report.md` with the in-process `pdf-writer` renderer (B8.7's dated
//! `report_pdf_unavailable` refusal is retired; the closed code stays in the vocabulary).

use serde::{Deserialize, Serialize};

use codedon_model::Timestamp;

// ── projects ───────────────────────────────────────────────────────────────────────────────

/// The stored definition of a project (`/spec`): what will be scaffolded on the next build.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectSpecView {
    /// The project name.
    pub name: String,
    /// The library picks, in catalog order (1–24).
    pub picks: Vec<String>,
    /// Whether the scaffold emits a CI workflow.
    pub ci: bool,
    /// The recorded check value (`skipped` in this build: the check is a separate job).
    pub check: String,
    /// Replace an existing destination on the next build.
    pub force: bool,
    /// Record that the build runs without network access.
    pub offline: bool,
}

/// One artifact file recorded for a project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectArtifactView {
    /// The artifact's name (`bundle.zip` / `licence-bundle.zip`).
    pub name: String,
    /// The artifact's absolute path on the engine host.
    pub path: String,
    /// The artifact's size in bytes.
    pub bytes: u64,
    /// The artifact's SHA-256 (lowercase hex).
    pub sha256: String,
}

/// The most recent build of a project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectBuildView {
    /// The durable job that ran the scaffold.
    pub job: String,
    /// `queued` | `running` | `ok` | `failed`.
    pub status: String,
    /// The artefact zip's SHA-256 when the build succeeded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_sha256: Option<String>,
    /// The artefact zip's size in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_bytes: Option<u64>,
    /// Files written by the scaffold.
    pub files: u32,
    /// Why the build failed, when it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// When the build started (RFC 3339).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<Timestamp>,
    /// When the build settled (RFC 3339).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<Timestamp>,
}

/// One project row (the old `projects` table's public shape plus the artifact availability).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectView {
    /// The project id (`prj-…`).
    pub id: String,
    /// The project name.
    pub name: String,
    /// The registered workspace id the project is built in.
    pub root: String,
    /// `idle` | `building` | `ready` | `failed`.
    pub status: String,
    /// When the project row was created (RFC 3339).
    pub created_at: Timestamp,
    /// When the project row last changed (RFC 3339).
    pub updated_at: Timestamp,
    /// The stored definition.
    pub spec: ProjectSpecView,
    /// The most recent build, when one ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<ProjectBuildView>,
    /// The artifacts present on disk.
    pub artifacts: Vec<ProjectArtifactView>,
}

/// `GET /v1/projects`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectListResponse {
    /// The project rows, newest first.
    pub projects: Vec<ProjectView>,
    /// The number returned.
    pub total: u32,
}

/// `POST /v1/projects`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectCreateRequest {
    /// The registered, trusted workspace id the project is created in.
    pub root: String,
    /// The project name (a `[A-Za-z0-9_-]` directory name below the root).
    pub name: String,
    /// The library picks (1–24).
    pub picks: Vec<String>,
    /// Emit a CI workflow.
    #[serde(default)]
    pub ci: bool,
    /// Replace an existing destination.
    #[serde(default)]
    pub force: bool,
    /// Build without network access (recorded, not enforced by the native scaffold).
    #[serde(default)]
    pub offline: bool,
    /// `"call"` — the B5 write confirmation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

/// `POST /v1/projects/{id}/update` — the spec-only write (no build).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectUpdateRequest {
    /// The new name, when changing it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The new picks, when changing them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picks: Option<Vec<String>>,
    /// The new CI flag, when changing it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ci: Option<bool>,
    /// `"call"` — the B5 write confirmation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

/// `POST /v1/projects/{id}/rebuild` (and the confirmation shared by the action routes).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectActionRequest {
    /// `"call"` — the B5 write confirmation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

/// `POST /v1/projects/{id}/spec` — replace the definition without building.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectSpecRequest {
    /// The project name.
    pub name: String,
    /// The library picks (1–24).
    pub picks: Vec<String>,
    /// Emit a CI workflow.
    #[serde(default)]
    pub ci: bool,
    /// Replace an existing destination on the next build.
    #[serde(default)]
    pub force: bool,
    /// Build without network access on the next build.
    #[serde(default)]
    pub offline: bool,
}

/// `GET|POST /v1/projects/{id}/spec`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectSpecResponse {
    /// The stored definition.
    pub spec: ProjectSpecView,
}

/// The 202 answer of `POST /v1/projects`, `rebuild` and `update` when a build job was started.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectBuildResponse {
    /// The project row after the write.
    pub project: ProjectView,
    /// The durable build job.
    pub job: crate::jobs::JobView,
}

/// `DELETE /v1/projects/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectDeleteResponse {
    /// The project id.
    pub id: String,
    /// What was removed, as paths or labels.
    pub removed: Vec<String>,
}

/// `POST /v1/projects/{id}/licence-bundle` — build the attribution bundle and answer its manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectLicenceBundleRequest {
    /// A registered, trusted workspace id the bundle file is written beside (the project's root by
    /// default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    /// A `[A-Za-z0-9_-]` destination directory below that root (default: the project name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dest: Option<String>,
    /// `"call"` — the B5 write confirmation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

/// `POST /v1/projects/{id}/licence-bundle` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectLicenceBundleResponse {
    /// The project id.
    pub project: String,
    /// The written zip path.
    pub target: String,
    /// Its SHA-256.
    pub digest: String,
    /// Its size in bytes.
    pub bytes: u64,
    /// The scrap ids included.
    pub ids: Vec<String>,
}

// ── clones and repos ──────────────────────────────────────────────────────────────────────

/// One clone row (`<data>/clones/<name>`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloneView {
    /// The clone's name (also its directory below `<data>/clones`).
    pub name: String,
    /// The remote URL exactly as recorded.
    pub url: String,
    /// The clone's absolute path.
    pub path: String,
    /// The branch checked out, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The HEAD revision, when the clone finished.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// `cloning` | `ready` | `failed`.
    pub status: String,
    /// When the row was created.
    pub created_at: Timestamp,
    /// When the row last changed.
    pub updated_at: Timestamp,
    /// Why the last clone/pull/checkout failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

/// `GET /v1/clones`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloneListResponse {
    /// The clone rows, newest first.
    pub clones: Vec<CloneView>,
}

/// `POST /v1/clones`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloneCreateRequest {
    /// The remote URL (https or git/ssh; no local paths and no leading dash).
    pub url: String,
    /// The clone name (default: the URL's last path segment).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The branch to clone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// `"call"` — the B5 write confirmation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

/// The 202 answer of the clone/pull routes: the row plus the durable git job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloneJobResponse {
    /// The clone row at the moment the job started.
    pub clone: CloneView,
    /// The durable job.
    pub job: crate::jobs::JobView,
}

/// `POST /v1/clones/{name}/pull`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClonePullRequest {
    /// `"call"` — the B5 write confirmation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

/// `POST /v1/clones/{name}/checkout`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloneCheckoutRequest {
    /// The local branch or revision to check out.
    pub revision: String,
    /// `"call"` — the B5 write confirmation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

/// `POST /v1/clones/{name}/checkout` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloneCheckoutResponse {
    /// The clone row after the checkout.
    pub clone: CloneView,
}

/// `DELETE /v1/clones/{name}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloneDeleteResponse {
    /// The clone name.
    pub name: String,
    /// What was removed.
    pub removed: Vec<String>,
}

/// `POST /v1/repos` — import one repository: clone, then (when picks are given) scaffold a project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepoImportRequest {
    /// The remote URL.
    pub url: String,
    /// The clone name (default: the URL's last path segment).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The branch to clone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The registered workspace id the project is built in (required with `picks`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    /// The project name (default: the clone name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// The library picks for the chained project build.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub picks: Vec<String>,
    /// `"call"` — the B5 write confirmation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

/// `POST /v1/repos` response: `chained` is `true` when the project build follows the clone in the
/// same job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepoImportResponse {
    /// The clone row.
    pub clone: CloneView,
    /// The project row when `picks` was non-empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectView>,
    /// Whether a project build was chained.
    pub chained: bool,
    /// The durable import job.
    pub job: crate::jobs::JobView,
}

// ── scrapbooks ────────────────────────────────────────────────────────────────────────────

/// One file in a scrapbook catalogue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScrapbookEntryView {
    /// The workspace-relative path.
    pub path: String,
    /// `file` | `directory`.
    pub kind: String,
    /// The file size in bytes.
    pub bytes: u64,
    /// The file's SHA-256.
    pub sha256: String,
    /// The detected language label, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// The SPDX licence detected at the catalogue root, when any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub licence: Option<String>,
}

/// One scrapbook row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScrapbookView {
    /// The scrapbook id (`sb-…`).
    pub id: String,
    /// The scrapbook name.
    pub name: String,
    /// The workspace id it was indexed from.
    pub root: String,
    /// The workspace-relative directory indexed.
    pub path: String,
    /// `indexed` | `stale`.
    pub status: String,
    /// Files in the catalogue.
    pub files: u32,
    /// Directories in the catalogue.
    pub directories: u32,
    /// Total bytes of the catalogued files.
    pub bytes: u64,
    /// When the scrapbook was created.
    pub created_at: Timestamp,
    /// When the catalogue last changed.
    pub updated_at: Timestamp,
    /// The generated `report.md` size, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_bytes: Option<u64>,
    /// The generated `bundle.zip` size, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_bytes: Option<u64>,
    /// An honest note (a skipped file family, a truncated catalogue).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// `GET /v1/scrapbooks`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScrapbookListResponse {
    /// The scrapbook rows, newest first.
    pub scrapbooks: Vec<ScrapbookView>,
    /// The number returned.
    pub total: u32,
}

/// `POST /v1/scrapbooks`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScrapbookCreateRequest {
    /// The scrapbook name.
    pub name: String,
    /// The registered, trusted workspace id to index.
    pub root: String,
    /// The workspace-relative directory to index (default: the root itself).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// `"call"` — the B5 write confirmation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

/// `POST /v1/scrapbooks/{id}/add` — re-index the same directory and merge the catalogue.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ScrapbookAddRequest {
    /// The registered workspace id, when re-pointing the scrapbook.
    pub root: Option<String>,
    /// The workspace-relative directory, when re-pointing the scrapbook.
    pub path: Option<String>,
    /// `"call"` — the B5 write confirmation.
    pub confirm: Option<String>,
}

/// `POST /v1/scrapbooks/{id}/import` — copy an exported `codedon-scrapbook/1` catalogue into the
/// scrapbook (the old engine's additive route: Python had no counterpart).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScrapbookImportRequest {
    /// The registered, trusted workspace id that holds the exported catalogue.
    pub root: String,
    /// The workspace-relative path of the exported `scrapbook.json`.
    pub path: String,
    /// `"call"` — the B5 write confirmation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

/// `POST /v1/scrapbooks/{id}/remove` — remove catalogue entries (confirm-gated).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScrapbookRemoveRequest {
    /// The workspace-relative entry paths to remove.
    pub entries: Vec<String>,
    /// `"call"` — the B5 write confirmation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

/// `DELETE /v1/scrapbooks/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScrapbookDeleteResponse {
    /// The scrapbook id.
    pub id: String,
    /// What was removed.
    pub removed: Vec<String>,
}

/// `GET /v1/scrapbooks/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScrapbookGetResponse {
    /// The scrapbook row.
    pub scrapbook: ScrapbookView,
    /// The catalogue entries (bounded; `truncated` says when).
    pub entries: Vec<ScrapbookEntryView>,
    /// True when the catalogue holds more entries than the response carries.
    pub truncated: bool,
}

// ── repository scraper index (schema revision 20, phase B1b) ────────────────────────────────
//
// The old product's `reposcrap` Python worker is not shipped and never will be (PARITY:131). The
// rebuild's scraper is native: a bounded scan of an owned clone or one registered workspace
// directory, a durable catalogue (path · bytes · sha256 · language · detected licence) and a
// substring search over it. No network is used by a local index; a clone index reads only the
// clone the engine already owns.

/// `POST /v1/repos/index` — index an owned clone or one registered workspace directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepoIndexCreateRequest {
    /// The index name (a display label).
    pub name: String,
    /// The registered, trusted workspace id (with `path`) or an owned clone name (with `clone`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    /// The workspace-relative directory to index (default: the workspace root).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The name of an owned clone to index (`<data>/clones/<name>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clone: Option<String>,
    /// `"call"` — the B5 write confirmation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

/// One indexed repository row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepoIndexView {
    /// The index id (`ri-…`).
    pub id: String,
    /// The display name.
    pub name: String,
    /// `workspace` (a registered directory) or `clone` (an engine-owned clone).
    pub source_kind: String,
    /// The workspace id, or the clone name.
    pub source: String,
    /// The indexed directory's absolute path on the engine host.
    pub path: String,
    /// `indexed`.
    pub status: String,
    /// Catalogue entries.
    pub files: u64,
    /// Directories walked.
    pub directories: u64,
    /// Total bytes walked (including files too large to hash).
    pub bytes: u64,
    /// The SPDX licence detected at the index root, when any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub licence: Option<String>,
    /// When the index was built.
    pub created_at: Timestamp,
    /// When the catalogue last changed.
    pub updated_at: Timestamp,
    /// An honest note when the scan truncated or skipped files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// `GET /v1/repos/index` — the indexed repositories.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepoIndexListResponse {
    /// The rows, newest first.
    pub repos: Vec<RepoIndexView>,
    /// The count.
    pub total: u64,
}

/// `GET /v1/repos/index/{id}` query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct RepoIndexQuery {
    /// A case-insensitive substring over path, language and licence.
    pub q: Option<String>,
    /// Offset (default 0).
    pub offset: Option<u32>,
    /// Page size (1..=500, default 200).
    pub limit: Option<u32>,
}

/// `GET /v1/repos/index/{id}` — the row plus one catalogue page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepoIndexResponse {
    /// The repository row.
    pub repo: RepoIndexView,
    /// The query, echoed and trimmed.
    pub query: String,
    /// Entries after filtering.
    pub total: u64,
    /// Entries on this page.
    pub returned: u64,
    /// Offset.
    pub offset: u64,
    /// The clamped page size.
    pub limit: u64,
    /// Whether more entries follow.
    pub has_more: bool,
    /// The catalogue entries (the same row shape a scrapbook catalogue uses).
    pub entries: Vec<ScrapbookEntryView>,
    /// True when the catalogue holds more entries than the scan kept.
    pub truncated: bool,
}

/// `DELETE /v1/repos/index/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepoIndexDeleteResponse {
    /// The index id.
    pub id: String,
    /// What was removed.
    pub removed: Vec<String>,
}
