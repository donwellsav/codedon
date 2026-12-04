//! The native repository scraper's wire surface: add → scan → extract → refresh, plus
//! search/context/list/report (schema revision 28, gap phase reposcrap).
//!
//! The old product's repo scrapes were produced by a Python `reposcrap` worker. The rebuild ships
//! no Python (PARITY:131), so this is the native replacement for that four-phase pipeline:
//!
//! * **add** clones a git URL shallowly into `<data>/reposcrap/<name>/repo` and records its
//!   `url`/`commit`/`branch`/`commit_date`/`clone_date` in `meta.json`;
//! * **scan** detects Rust workspace/package candidates, JS/TS package candidates, Python modules,
//!   documentation and CI, and writes `scan.json` — it copies nothing;
//! * **extract** applies the licence policy per candidate and writes the scrapbook (`scraps/`,
//!   `catalog.json`, `inventory.min.json`, `llms.txt`, `ATTRIBUTION.md`, the report) with
//!   per-candidate hashes and an optional `cargo check`;
//! * **refresh** fetches and fast-forwards (refusing a diverged clone), diffs candidates and
//!   rewrites only what changed, with a `CHANGES.md` log.
//!
//! Every request type is fail-closed (`deny_unknown_fields`), every optional field is omitted when
//! absent, and every numeric field is `u64` on the wire. The route table entries live in
//! [`crate::routes`]; the engine implementation is `crates/engine/src/reposcrap`.

use serde::{Deserialize, Serialize};

/// The `meta.json` format marker this build reads and writes.
pub const REPOSCRAP_FORMAT: &str = "codedon-reposcrap/1";
/// The `scan.json` format marker.
pub const REPOSCRAP_SCAN_FORMAT: &str = "reposcrap-scan/1";
/// The `catalog.json` format marker.
pub const REPOSCRAP_CATALOG_FORMAT: &str = "reposcrap-catalog/1";
/// The search result format marker.
pub const REPOSCRAP_SEARCH_FORMAT: &str = "reposcrap-search/1";
/// The context pack format marker.
pub const REPOSCRAP_CONTEXT_FORMAT: &str = "repo-context/1";
/// The refresh plan format marker.
pub const REPOSCRAP_REFRESH_FORMAT: &str = "reposcrap-refresh/1";
/// The manual "check now" answer's format marker.
pub const REPOSCRAP_CHECK_FORMAT: &str = "reposcrap-check/1";
/// The persisted search index's format marker (one SQLite database per scrapbook).
pub const REPOSCRAP_INDEX_FORMAT: &str = "reposcrap-index/1";

/// The default total payload budget for one extract, in bytes (32 MiB).
pub const REPOSCRAP_DEFAULT_MAX_BYTES: u64 = 32 * 1024 * 1024;
/// The largest accepted total payload budget, in bytes (1 GiB).
pub const REPOSCRAP_MAX_MAX_BYTES: u64 = 1024 * 1024 * 1024;
/// The default context pack budget, in bytes (8 KiB).
pub const REPOSCRAP_CONTEXT_DEFAULT_BYTES: u64 = 8 * 1024;
/// The smallest context pack budget, in bytes.
pub const REPOSCRAP_CONTEXT_MIN_BYTES: u64 = 512;
/// The largest context pack budget, in bytes (64 KiB).
pub const REPOSCRAP_CONTEXT_MAX_BYTES: u64 = 64 * 1024;
/// The page size of the candidate list in `GET /v1/repos/scrap/{name}`.
pub const REPOSCRAP_CANDIDATE_PAGE: u32 = 500;
/// The search page size cap.
pub const REPOSCRAP_SEARCH_LIMIT: u32 = 1000;

// ── shared views ───────────────────────────────────────────────────────────────────────────

/// A scrapbook's pinned source: the clone URL and the commit/branch it records.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReposcrapSourceView {
    /// The remote URL exactly as recorded (a local path is recorded as a `file://` URL).
    pub url: String,
    /// The pinned commit (`git rev-parse HEAD` at add/refresh time).
    pub commit: String,
    /// The tracked branch name (never a commit range).
    pub branch: String,
}

/// How one candidate's licence was detected and what the policy decided.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReposcrapLicenceView {
    /// The SPDX expression when exactly one component was detected (`MIT`, `Apache-2.0`, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spdx: Option<String>,
    /// Every component of a detected dual expression, in detection order.
    #[serde(default)]
    pub components: Vec<String>,
    /// `detected` | `none` (no licence file) | `unknown` (unrecognised text).
    pub status: String,
    /// The licence file path relative to the candidate directory (or the repository root), when
    /// detected from a file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// `unknown` or `restricted` when `policy: "all"` copied material the gate would refuse
    /// (`policy: "permissive"` never copies it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk: Option<String>,
}

/// What the optional `cargo check` observed. `unverified` is never a pass.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReposcrapBuildView {
    /// `pass` | `fail` | `unverified`.
    pub status: String,
    /// Why it was not attempted, or the command's bounded error text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl ReposcrapBuildView {
    /// The honest "not attempted" state.
    #[must_use]
    pub fn unverified(reason: impl Into<String>) -> Self {
        Self {
            status: "unverified".to_string(),
            reason: Some(reason.into()),
        }
    }
}

/// One detected candidate: a Rust crate/package, a JS/TS package, a Python module or a doc.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReposcrapCandidateView {
    /// The stable candidate id (`crate-<slug>`, `package-<slug>`, `module-<slug>`, `doc-<slug>`).
    pub id: String,
    /// `crate` | `package` | `module` | `doc`.
    pub kind: String,
    /// `rust` | `javascript` | `typescript` | `python` | `markdown`.
    pub language: String,
    /// The package/module/doc title.
    pub title: String,
    /// A one-line description from the manifest or the doc's first heading/paragraph.
    pub summary: String,
    /// The source-relative directory (`""` for the repository root).
    pub dir: String,
    /// The entry file the detector guessed, when any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    /// Declared external dependency names/versions as recorded.
    #[serde(default)]
    pub deps: Vec<String>,
    /// Internal candidate ids this candidate's path dependencies reach (transitive).
    #[serde(default)]
    pub closure: Vec<String>,
    /// Payload file count.
    pub files: u64,
    /// Payload bytes (the sum of the file sizes considered).
    pub bytes: u64,
    /// Counted lines of the payload's source files.
    pub lines: u64,
    /// Heuristic test count (`#[test]`, `it(`/`test(`, `def test_`).
    pub tests: u64,
    /// The detected licence and the policy's decision.
    pub licence: ReposcrapLicenceView,
    /// True when the bytes were not copied (no payload).
    pub index_only: bool,
    /// Why the candidate is index-only (a licence verdict, the budget, `policy: index-only`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extraction_reason: Option<String>,
    /// The payload directory relative to the scrapbook, when copied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload_path: Option<String>,
    /// The SHA-256 over the candidate's catalogued `(source path, content hash)` pairs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
    /// The recorded `cargo check` result.
    pub build: ReposcrapBuildView,
}

/// One scrapbook row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReposcrapBookView {
    /// The scrapbook name (also its directory below `<data>/reposcrap`).
    pub name: String,
    /// The remote URL.
    pub url: String,
    /// The pinned commit.
    pub commit: String,
    /// The commit the previous refresh was pinned to, when the book has been refreshed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_commit: Option<String>,
    /// The tracked branch.
    pub branch: String,
    /// The pinned commit's date (RFC 3339 UTC).
    pub commit_date: String,
    /// When the clone finished (RFC 3339 UTC).
    pub clone_date: String,
    /// The clone depth (`0` means full history).
    pub depth: u32,
    /// `cloning` | `added` (cloned, not scanned) | `scanned` | `extracted` | `failed`.
    pub status: String,
    /// The last extraction policy (`permissive` | `index-only` | `all`).
    pub policy: String,
    /// Detected candidates.
    pub candidates: u64,
    /// Catalogued payload files.
    pub files: u64,
    /// Catalogued payload bytes.
    pub bytes: u64,
    /// True when every candidate is index-only.
    pub index_only: bool,
    /// The repository-root licence, when detected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub licence: Option<String>,
    /// When the last refresh ran (RFC 3339 UTC), when it has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refreshed_at: Option<String>,
    /// How many refreshes have run.
    pub refresh_count: u32,
    /// The last `cargo check` counts, when `check` ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<ReposcrapCheckSummaryView>,
    /// The persisted per-book search index's status (always present; `state` says whether the
    /// stored index can answer a search).
    pub index: ReposcrapIndexView,
    /// True when the clone's git directory (HEAD/refs) or its recorded upstream ref has moved past
    /// the pinned commit, so a refresh would change something. Set by the clone watcher or by an
    /// explicit `check`; cleared by a successful refresh.
    pub update_available: bool,
    /// True when the clone watcher may auto-run a refresh as a B3 job (default off).
    pub auto_refresh: bool,
    /// The last explicit/watcher check's observation, when one has run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_check: Option<ReposcrapLastCheckView>,
    /// An honest note (a truncated scan, a skipped candidate).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// One scrapbook's persisted search index status.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReposcrapIndexView {
    /// `ready` (fresh and usable) | `stale` (built from another commit) | `missing` (never built or
    /// removed) | `corrupt` (quarantined; a rebuild is needed) | `rebuilding` (a reindex job owns it).
    pub state: String,
    /// The commit the stored index was built from (`""` when missing).
    pub commit: String,
    /// Indexed line rows.
    pub rows: u64,
    /// Indexed files.
    pub files: u64,
    /// Indexed candidates.
    pub candidates: u64,
    /// When the index was last written (RFC 3339 UTC; `""` when missing).
    pub indexed_at: String,
    /// The database file's size in bytes (`0` when missing).
    pub db_bytes: u64,
    /// True when a bound cut the indexed rows (a search still answers what was indexed).
    pub truncated: bool,
}

/// The last clone check's observation: the local HEAD and the recorded upstream ref.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReposcrapLastCheckView {
    /// When the check ran (RFC 3339 UTC).
    pub at: String,
    /// The clone's local HEAD at check time.
    pub local_commit: String,
    /// The recorded upstream (`refs/remotes/origin/<branch>`) commit, or the local HEAD when the
    /// clone has no upstream ref.
    pub remote_commit: String,
    /// True when the two agree with the pinned commit.
    pub up_to_date: bool,
}

/// The watcher's status, as the list route reports it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReposcrapWatcherView {
    /// True when the platform filesystem watcher is active (false means only explicit checks run).
    pub available: bool,
    /// How many scrapbook git directories are watched.
    pub watched: u64,
    /// The debounce window in milliseconds.
    pub debounce_ms: u64,
}

/// `POST /v1/repos/scrap/{name}/check` — fetch (when possible) and record whether a refresh would
/// change anything. Writes nothing but `meta.json`; never plans, merges or re-extracts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReposcrapCheckResponse {
    /// `reposcrap-check/1`.
    pub format: String,
    /// The scrapbook row after the check.
    pub book: ReposcrapBookView,
    /// True when the clone/upstream has advanced past the pin.
    pub update_available: bool,
    /// The clone's local HEAD.
    pub local_commit: String,
    /// The upstream ref's commit (or the local HEAD when there is no upstream ref).
    pub remote_commit: String,
    /// True when `git fetch` ran (false for a clone with no remote, or when a fetch was refused).
    pub fetched: bool,
    /// When the check ran (RFC 3339 UTC).
    pub checked_at: String,
}

/// `POST /v1/repos/scrap/{name}/watch` — set the watcher's auto-refresh preference.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReposcrapWatchRequest {
    /// When true the watcher may run a refresh as a B3 job when the clone advances.
    pub auto_refresh: bool,
    /// `"call"` — the write confirmation every mutating route requires.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

/// The `cargo check` outcome counts for one extraction.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReposcrapCheckSummaryView {
    /// Candidates whose check passed.
    pub pass: u64,
    /// Candidates whose check failed.
    pub fail: u64,
    /// Candidates never attempted (non-Rust, or cargo unavailable).
    pub unverified: u64,
}

/// `GET /v1/repos/scrap` — the scrapbooks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReposcrapListResponse {
    /// The rows, newest first.
    pub books: Vec<ReposcrapBookView>,
    /// The count.
    pub total: u64,
    /// The clone watcher's status.
    pub watcher: ReposcrapWatcherView,
}

/// `POST /v1/repos/scrap` — clone a git URL into `<data>/reposcrap/<name>/repo`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReposcrapAddRequest {
    /// The git URL (a local path is accepted and converted to a `file://` URL).
    pub url: String,
    /// The scrapbook name; defaults to the URL basename sanitised to `[a-z0-9._-]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The shallow depth (`1` default; `0` clones full history).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<u32>,
    /// The branch/ref to clone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Replace an existing clone with a fresh one.
    #[serde(default)]
    pub force: bool,
    /// `"call"` — the write confirmation every mutating route requires.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

/// The answer of an `add`/`scan`/`extract`/`refresh` route: the row plus its durable job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReposcrapJobResponse {
    /// The scrapbook row at the moment the job started.
    pub book: ReposcrapBookView,
    /// The durable native job (poll `GET /v1/jobs/{id}`).
    pub job: crate::jobs::JobView,
}

/// `POST /v1/repos/scrap/{name}/extract`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReposcrapExtractRequest {
    /// `permissive` (default) | `index-only` | `all`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<String>,
    /// Run `cargo check` for each Rust candidate (never reported as passing unless it ran).
    #[serde(default)]
    pub check: bool,
    /// The total payload budget in bytes (default 32 MiB, cap 1 GiB).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_bytes: Option<u64>,
    /// `"call"` — the write confirmation every mutating route requires.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

/// `POST /v1/repos/scrap/{name}/refresh`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReposcrapRefreshRequest {
    /// Fetch the tracked upstream first (`true` default; `false` merges the already-known ref).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fetch: Option<bool>,
    /// Plan only: read the target tree with `git archive`, write nothing.
    #[serde(default)]
    pub dry_run: bool,
    /// Regenerate `REPORT.md` (and `REPORT.pdf` when it already exists).
    #[serde(default)]
    pub report: bool,
    /// The extraction policy the refresh re-applies (default: the book's recorded policy).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<String>,
    /// `"call"` — the write confirmation every mutating route requires.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

/// One candidate-level change in a refresh.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReposcrapRefreshPlanView {
    /// `reposcrap-refresh/1`.
    pub format: String,
    /// The clone HEAD before the refresh.
    pub old_commit: String,
    /// The upstream commit the refresh targets.
    pub new_commit: String,
    /// `<old>..<new>`, empty when only candidate drift was found without HEAD moving.
    pub commit_range: String,
    /// The tracked branch.
    pub branch: String,
    /// The target commit's date.
    pub commit_date: String,
    /// True when the clone already was at the upstream commit and nothing changed.
    pub up_to_date: bool,
    /// The candidates that appeared.
    pub added: Vec<String>,
    /// The candidates that vanished.
    pub removed: Vec<String>,
    /// The candidates whose catalogued payload hash changed.
    pub changed: Vec<String>,
    /// The candidates that are byte-for-byte the same.
    pub unchanged: Vec<String>,
    /// The candidates whose payload was re-extracted (empty for a dry run).
    pub payloads_updated: Vec<String>,
    /// The candidates whose payload directory was removed (empty for a dry run).
    pub payloads_removed: Vec<String>,
    /// The file-level diff stat (`git diff --name-status`).
    #[serde(default)]
    pub file_changes: Vec<ReposcrapFileChangeView>,
    /// Files changed in the diff.
    pub files_changed: u64,
    /// Added lines in the diff, when `git diff --numstat` reported it.
    pub insertions: u64,
    /// Deleted lines in the diff.
    pub deletions: u64,
}

/// One `git diff --name-status` row in a refresh plan/log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReposcrapFileChangeView {
    /// `A` | `M` | `D` | `R`.
    pub status: String,
    /// The repository-relative path.
    pub path: String,
}

/// `POST /v1/repos/scrap/{name}/refresh` — a dry-run plan, or the row plus the refresh job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReposcrapRefreshResponse {
    /// The scrapbook row.
    pub book: ReposcrapBookView,
    /// True when this was a dry run (no bytes were written).
    pub dry_run: bool,
    /// True when the refresh found nothing to do.
    pub up_to_date: bool,
    /// The plan; always present for a dry run and for an immediate no-op.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<ReposcrapRefreshPlanView>,
    /// The durable job; absent for a dry run or an immediate no-op.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<crate::jobs::JobView>,
    /// Whether `REPORT.md` was regenerated.
    pub report_written: bool,
}

/// One detected documentation file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReposcrapDocView {
    /// The repository-relative path.
    pub path: String,
    /// The file size in bytes.
    pub bytes: u64,
    /// The content SHA-256 (dedupe key).
    pub sha256: String,
    /// True when the document is reference material (an RFC, ADR or architecture note).
    pub reference: bool,
}

/// One inventoried CI file (inventoried only, never treated as code).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReposcrapCiView {
    /// The repository-relative path.
    pub path: String,
    /// The file size in bytes.
    pub bytes: u64,
}

/// `GET /v1/repos/scrap/{name}` — the row plus the recorded scan/candidates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReposcrapGetResponse {
    /// The scrapbook row.
    pub book: ReposcrapBookView,
    /// The candidates (at most [`REPOSCRAP_CANDIDATE_PAGE`]).
    pub candidates: Vec<ReposcrapCandidateView>,
    /// The documentation inventory, when scanned.
    #[serde(default)]
    pub docs: Vec<ReposcrapDocView>,
    /// The CI inventory, when scanned.
    #[serde(default)]
    pub ci: Vec<ReposcrapCiView>,
    /// True when more candidates exist than this response carries.
    pub truncated: bool,
}

/// `GET /v1/repos/scrap/search` query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ReposcrapSearchQuery {
    /// The query text: FTS5 syntax in `fts` mode, a literal/regex in the scanning modes.
    pub q: Option<String>,
    /// One scrapbook name; absent searches every scrapbook.
    pub book: Option<String>,
    /// A comma-separated file-suffix filter (`rs,py`).
    pub ext: Option<String>,
    /// The result cap (1–1000, default 20).
    pub limit: Option<u32>,
    /// `fts` (default) | `scan` — `scan` is the filesystem linear fallback.
    pub mode: Option<String>,
    /// Rebuild the selected book's index before searching.
    pub rebuild: bool,
}

/// One search hit: a matching line in one catalogued file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReposcrapSearchHitView {
    /// The scrapbook name.
    pub book: String,
    /// The candidate id.
    pub candidate: String,
    /// The candidate kind.
    pub kind: String,
    /// The repository-relative source path.
    pub path: String,
    /// The payload path, when the candidate was copied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload_path: Option<String>,
    /// The 1-based line number.
    pub line: u64,
    /// The trimmed matching line (bounded).
    pub text: String,
    /// FTS5's bm25 score when the mode is `fts`.
    pub score: f64,
}

/// `GET /v1/repos/scrap/search` — one search document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReposcrapSearchResponse {
    /// `reposcrap-search/1`.
    pub format: String,
    /// The trimmed query.
    pub query: String,
    /// `fts` | `literal` | `regex` | `scan` — how the query was executed.
    pub mode: String,
    /// Whether SQLite FTS5 was usable (false means the linear scan answered).
    pub fts5: bool,
    /// The book filter, when one was requested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub book: Option<String>,
    /// The normalised extension filter.
    #[serde(default)]
    pub ext: Vec<String>,
    /// The clamped result cap.
    pub limit: u32,
    /// The number of hits returned.
    pub count: u64,
    /// The hits.
    pub results: Vec<ReposcrapSearchHitView>,
}

/// `GET /v1/repos/scrap/{name}/context/{id}` query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ReposcrapContextQuery {
    /// The hard byte ceiling of the emitted Markdown (default 8192, clamp 512–65536).
    pub max_bytes: Option<u64>,
}

/// One public symbol found by the context pack's lexical scan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReposcrapSymbolView {
    /// The symbol name.
    pub name: String,
    /// `fn` | `struct` | `enum` | `trait` | `type` | `const` | `class` | `interface` | `module`.
    pub kind: String,
    /// The file the symbol was found in (repository-relative).
    pub file: String,
    /// The 1-based line.
    pub line: u64,
    /// The declaration line, trimmed.
    pub signature: String,
}

/// `GET /v1/repos/scrap/{name}/context/{id}` — a bounded, deterministic paste-ready pack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReposcrapContextResponse {
    /// `repo-context/1`.
    pub format: String,
    /// The scrapbook name.
    pub book: String,
    /// The candidate id.
    pub id: String,
    /// The candidate kind.
    pub kind: String,
    /// The candidate title.
    pub title: String,
    /// The one-line summary.
    pub summary: String,
    /// The pinned source.
    pub source: ReposcrapSourceView,
    /// The detected licence expression, when any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub licence: Option<String>,
    /// The extraction policy.
    pub policy: String,
    /// True when no payload was copied.
    pub index_only: bool,
    /// The payload directory (or the clone path when index-only).
    pub payload_dir: String,
    /// The entry file, when detected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    /// Up to ten public symbols.
    #[serde(default)]
    pub symbols: Vec<ReposcrapSymbolView>,
    /// The wiring lines (`cargo add --path`, `npm install ./…`, the dependency line, versions).
    #[serde(default)]
    pub wiring: Vec<String>,
    /// The risk lines (licence, size, generated ratio, TODO/FIXME counts).
    #[serde(default)]
    pub risks: Vec<String>,
    /// The "how to copy" skeleton.
    pub how_to_copy: String,
    /// The exact Markdown the plain command emits; deterministic for the same inputs.
    pub markdown: String,
    /// The Markdown's UTF-8 length in bytes.
    pub bytes: u64,
    /// The requested ceiling.
    pub max_bytes: u64,
    /// What the budget forced out, in trim order.
    #[serde(default)]
    pub trimmed: Vec<String>,
    /// True when the pack was deterministically truncated.
    pub truncated: bool,
}

/// `DELETE /v1/repos/scrap/{name}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReposcrapDeleteResponse {
    /// The removed scrapbook name.
    pub name: String,
    /// What was removed (the clone, the scrapbook files).
    pub removed: Vec<String>,
}
