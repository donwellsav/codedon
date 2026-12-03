//! `/v1/library/*` wire types (contract schema revision 8, phase B1).
//!
//! The library is a **consumer** (architecture §1 rule 1, §3.5 W4): these types live here so the UI
//! and MCP bindings are generated from the contract, while the implementation stays in
//! `codedon-library` (which this crate does not depend on) and the engine maps between them.
//!
//! Conventions match the rest of `/v1`: `snake_case` strings, optional fields omitted when absent,
//! timestamps RFC 3339 UTC, digests lowercase hex or the contract's `fnv1a128:` prefix. Read
//! responses are typed bodies; errors use the one envelope and the closed code vocabulary.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use codedon_model::WorkspaceId;

// ── status ────────────────────────────────────────────────────────────────────────────────

/// `GET /v1/library/status` — the configured root, its identity and the recorded split.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryStatusResponse {
    /// Whether a library root is configured. When false, every other library route answers
    /// `library_not_configured` and the UI shows the pick-a-folder empty state.
    pub configured: bool,
    /// The configured root (absolute, as opened).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    /// SHA-256 over the allow-listed generated files the library reads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_digest: Option<String>,
    /// The catalog's recorded `generated_at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generated_at: Option<String>,
    /// Entry counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entries: Option<LibraryEntryCounts>,
    /// The recorded licence split.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub licence: Option<LibraryLicenceSummary>,
    /// The last explicit verify run, when one is cached.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_verified: Option<LibraryVerifySummary>,
    /// The report availability.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<LibraryReportStatus>,
    /// Why the library is not configured, when it is not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Entry counts on the status route.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryEntryCounts {
    /// Total entries.
    pub total: u64,
    /// Crates.
    pub crates: u64,
    /// Parts.
    pub parts: u64,
    /// Docs.
    pub docs: u64,
    /// Payload files.
    pub files: u64,
    /// Payload bytes.
    pub bytes: u64,
}

/// The recorded licence split.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryLicenceSummary {
    /// Entries backed by a licence file.
    pub backed: u64,
    /// Entries recorded `NOASSERTION`.
    pub noassertion: u64,
    /// Distinct recorded expressions.
    pub distinct: u64,
    /// The recorded counts, most common first.
    pub top: Vec<LibraryLicenceCount>,
}

/// One recorded licence count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryLicenceCount {
    /// The SPDX expression (or `NOASSERTION`).
    pub license: String,
    /// The count.
    pub count: u64,
}

/// The last verify run's summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryVerifySummary {
    /// When the run happened.
    pub at: String,
    /// True when no problems were found.
    pub ok: bool,
    /// Payload files hashed.
    pub files: u64,
    /// Problems found.
    pub problems: u64,
    /// Licence evidence files re-hashed (0 when the pinned clones are absent).
    pub licence_files: u64,
    /// The catalog digest the run was bound to.
    pub catalog_digest: String,
    /// Measured duration.
    pub duration_ms: u64,
}

/// The report availability.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryReportStatus {
    /// Whether the PDF renderer is compiled in.
    pub pdf_available: bool,
    /// The report digest, when one has been rendered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
    /// The PDF page count, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_count: Option<u32>,
    /// The Typst version the PDF renders with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub typst_version: Option<String>,
}

// ── search ────────────────────────────────────────────────────────────────────────────────

/// `GET /v1/library/entries` query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibrarySearchQuery {
    /// The query text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub q: Option<String>,
    /// `crate` | `part` | `doc`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// A category.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// A recorded build status.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
    /// `relevance` (default) | `title` | `id` | `kind` | `status` — over the whole filtered set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort: Option<String>,
    /// Offset (0..=100,000).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<u32>,
    /// Page size (1..=100, default 100).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// `GET /v1/library/entries` response (the old `/api/library` shape, typed).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibrarySearchResponse {
    /// The query, echoed.
    pub query: String,
    /// Total rows after filtering.
    pub total: u64,
    /// Rows at this offset.
    pub returned: u64,
    /// Offset.
    pub offset: u64,
    /// Clamped limit.
    pub limit: u64,
    /// Whether more rows follow.
    pub has_more: bool,
    /// The sort key used.
    pub sort: String,
    /// Counts over the filtered rows.
    pub counts: LibraryCounts,
    /// Facets over the filtered rows.
    pub facets: LibraryFacets,
    /// The rows.
    pub entries: Vec<LibraryEntryRow>,
}

/// Counts over the filtered rows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryCounts {
    /// Counts per kind (all three keys present).
    pub kind: BTreeMap<String, u64>,
    /// Counts per category (every catalog category present).
    pub category: BTreeMap<String, u64>,
    /// Counts per recorded build status (all four keys present).
    pub build: BTreeMap<String, u64>,
}

/// Facet values and counts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryFacets {
    /// Kind facets.
    pub kinds: Vec<LibraryFacet>,
    /// Category facets, most common first.
    pub categories: Vec<LibraryFacet>,
    /// Build facets.
    pub builds: Vec<LibraryFacet>,
}

/// One facet value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryFacet {
    /// The value.
    pub value: String,
    /// The count over the filtered rows.
    pub count: u64,
}

/// One search row (the old result object).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryEntryRow {
    /// The scrap id.
    pub id: String,
    /// `crate` | `part` | `doc`.
    pub kind: String,
    /// The category.
    pub category: String,
    /// The title.
    pub title: String,
    /// The summary.
    pub summary: String,
    /// Tags.
    pub tags: Vec<String>,
    /// Curated highlight.
    pub highlight: bool,
    /// Language.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// The recorded licence expression.
    pub license: String,
    /// The recorded build status.
    pub build: String,
    /// When the build was checked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_checked_at: Option<String>,
    /// Closure size.
    pub closure_size: u64,
    /// Payload files.
    pub file_count: u64,
    /// Lines.
    pub lines: u64,
    /// The ranker's score (two decimals).
    pub score: f64,
    /// The matched terms (sorted, deduped).
    pub matched: Vec<String>,
}

// ── record ───────────────────────────────────────────────────────────────────────────────

/// `GET /v1/library/entries/{id}` — the record (the old `/api/scrap/{id}` shape, typed).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryRecordResponse {
    /// The public entry projection.
    pub entry: LibraryPublicEntry,
    /// The record Markdown (≤400,000 bytes), when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scrap_md: Option<String>,
    /// Whether the record Markdown exists.
    pub scrap_md_available: bool,
    /// Whether it was truncated at the cap.
    pub scrap_md_truncated: bool,
    /// Resolved closure members.
    pub closure: Vec<LibraryClosureMember>,
    /// The recorded licence expression.
    pub license: String,
    /// The recorded licence note (NOASSERTION only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license_note: Option<String>,
    /// The licence evidence recorded at generation time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license_evidence: Option<LibraryLicenseEvidence>,
    /// The recorded build result.
    pub build: LibraryBuildInfo,
    /// The upstream source.
    pub source: LibrarySource,
    /// The browsable source URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    /// Reuse-risk evidence (absent for non-crates).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk: Option<LibraryRisk>,
    /// Mined limitations.
    pub limitations: LibraryLimitations,
    /// At most five observed frictions.
    pub frictions: Vec<LibraryFriction>,
    /// The deterministic payload identity.
    pub payload: LibraryPayloadSummary,
    /// The record's real usage snippets (call sites first, then doc examples); empty when the
    /// generated usage/examples indexes have no entry for this id.
    pub snippets: Vec<LibrarySnippetView>,
    /// The recorded snippet count before the per-record cap.
    pub snippet_total: u64,
    /// Whether the per-record cap cut any snippet.
    pub snippets_truncated: bool,
}

/// The public entry projection (21 fields + build).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryPublicEntry {
    /// The scrap id.
    pub id: String,
    /// `crate` | `part` | `doc`.
    pub kind: String,
    /// The Cargo package name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    /// The upstream directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    /// The category.
    pub category: String,
    /// The title.
    pub title: String,
    /// The summary.
    pub summary: String,
    /// Tags.
    pub tags: Vec<String>,
    /// Curated highlight.
    pub highlight: bool,
    /// Language.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// The start-here file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_file: Option<String>,
    /// Sibling packages.
    pub closure: Vec<String>,
    /// Declared dependencies.
    pub deps: Vec<String>,
    /// The recorded licence expression.
    pub license: String,
    /// The upstream source.
    pub source: LibrarySource,
    /// The generator's notes.
    pub notes: String,
    /// Lines.
    pub lines: u64,
    /// Tests.
    pub tests: u64,
    /// Payload files.
    pub file_count: u64,
    /// Payload bytes.
    pub bytes: u64,
    /// The record path.
    pub scrap_path: String,
    /// The recorded build.
    pub build: LibraryBuildInfo,
}

/// The recorded build projection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryBuildInfo {
    /// `pass` | `fail` | `vend-failed` | `unverified` | `n/a`.
    pub status: String,
    /// When the check ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<String>,
    /// The exit code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rc: Option<i64>,
}

/// A resolved closure member.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryClosureMember {
    /// The Cargo package.
    pub package: String,
    /// The resolved id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The resolved title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The resolved kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// The resolved build status.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
    /// Whether it resolved.
    pub resolved: bool,
}

/// The upstream source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibrarySource {
    /// The repository name.
    pub repo: String,
    /// The pinned commit.
    pub commit: String,
    /// The source paths.
    pub paths: Vec<String>,
    /// The browsable URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// The recorded licence evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryLicenseEvidence {
    /// `repo-root` | `source` | `override` | `none`.
    pub scope: String,
    /// The evidence files.
    pub files: Vec<LibraryLicenseFile>,
    /// Payload-relative licence files.
    pub payload_licence_files: Vec<String>,
    /// The override reason, when `scope = "override"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// One recorded licence file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryLicenseFile {
    /// The repository-relative path.
    pub path: String,
    /// The recorded SHA-256.
    pub sha256: String,
    /// The classified SPDX value (empty for a notice/brand file).
    pub spdx: String,
}

/// Reuse-risk evidence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryRisk {
    /// The recorded score.
    pub score: f64,
    /// `low` | `moderate` | `elevated` | `high`.
    pub band: String,
    /// `unsafe` occurrences.
    pub unsafe_blocks: u64,
    /// Panic-family occurrences.
    pub panic_family: u64,
    /// Lines.
    pub lines: u64,
    /// Panic-family per 1,000 lines.
    pub panic_per_kloc: f64,
    /// Documented-item ratio.
    pub doc_coverage: f64,
    /// Tests.
    pub tests: u64,
}

/// Mined limitations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryLimitations {
    /// The formats mined from.
    pub format: String,
    /// Total signals recorded.
    pub total: u64,
    /// At most six items, clipped to 160 characters.
    pub items: Vec<LibraryLimitation>,
}

/// One mined limitation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryLimitation {
    /// The classifier's kind.
    pub kind: String,
    /// The text.
    pub text: String,
    /// The payload-relative file.
    pub file: String,
    /// Line number.
    pub line: u64,
}

/// One observed friction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryFriction {
    /// The crate/area.
    pub area: String,
    /// The symptom.
    pub symptom: String,
    /// How it was found.
    pub found_during: String,
    /// The parenthesised note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// The deterministic payload identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryPayloadSummary {
    /// SHA-256 over the sorted `path:sha256\n` manifest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
    /// Payload files.
    pub files: u64,
    /// Payload bytes.
    pub bytes: u64,
    /// The first example-like file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub example_file: Option<String>,
    /// The first test-like file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_file: Option<String>,
}

// ── payload file ────────────────────────────────────────────────────────────────────────

/// `GET /v1/library/entries/{id}/file` query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryFileQuery {
    /// The payload-relative path.
    pub path: String,
}

/// `GET /v1/library/entries/{id}/file` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryFileResponse {
    /// The normalized payload-relative path.
    pub path: String,
    /// A language hint.
    pub language: String,
    /// Lines.
    pub line_count: u64,
    /// SHA-256 of the bytes read.
    pub sha256: String,
    /// The UTF-8 content (≤256 KiB).
    pub content: String,
    /// The content split into lines.
    pub lines: Vec<String>,
    /// The read root tag (`scrap:<id>`).
    pub root: String,
}

// ── context ─────────────────────────────────────────────────────────────────────────────

/// `GET /v1/library/entries/{id}/context` query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryContextQuery {
    /// The budget, clamped to 512..=65,536 (default 8,192).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_bytes: Option<i64>,
}

/// The context pack response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryContextResponse {
    /// The scrap id.
    pub id: String,
    /// The Markdown.
    pub markdown: String,
    /// Its byte length.
    pub bytes: u64,
    /// The clamped budget.
    pub max_bytes: i64,
    /// What the quota ladder cut (`functions 8→4`).
    pub trimmed: Vec<String>,
    /// Whether the byte truncation marker was appended.
    pub truncated: bool,
}

// ── plan ───────────────────────────────────────────────────────────────────────────────

/// `GET /v1/library/plan` query: what the caller needs, as catalog search terms.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryPlanQuery {
    /// The need, in the caller's words (searched with the catalog ranker).
    pub need: String,
    /// Maximum candidates (clamped 1..=50, default 10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// The plan response: a projection of the catalog search plus any starter bundle the candidates
/// satisfy. No model ran; `warnings` state what a copy/scaffold would need to re-check.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryPlanResponse {
    /// The need, echoed.
    pub need: String,
    /// The ranked candidates (a search page).
    pub candidates: Vec<LibraryEntryRow>,
    /// Total candidates the ranker found.
    pub total: u64,
    /// The starter bundle whose resolved picks overlap the candidates most, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nearest_bundle: Option<LibraryPlanBundle>,
    /// Honest warnings about the candidate set (NOASSERTION records, unverified builds).
    pub warnings: Vec<String>,
    /// What this is: a catalog projection, not a plan that ran anything.
    pub note: String,
}

/// The starter bundle nearest to a plan, with its overlap count.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryPlanBundle {
    /// The bundle (picks resolved against the catalog).
    pub bundle: LibraryBundleView,
    /// How many of the bundle's resolved picks appear in the candidates.
    pub overlap: u64,
}

// ── evidence batch ──────────────────────────────────────────────────────────────────────
/// `GET /v1/library/evidence` query (comma-separated ids).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryEvidenceQuery {
    /// Comma-separated scrap ids (≤24, deduped).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ids: Option<String>,
}

/// The evidence batch response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryEvidenceResponse {
    /// The summary.
    pub summary: LibraryEvidenceSummary,
    /// Resolved picks.
    pub picks: Vec<LibraryEvidencePick>,
    /// Unknown ids, in request order.
    pub unknown: Vec<String>,
}

/// The batch summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryEvidenceSummary {
    /// Picks resolved.
    pub picks: u64,
    /// Picks with at least one limitation.
    pub with_limitations: u64,
    /// Picks whose band is `high`.
    pub high_risk: u64,
}

/// One evidence pick.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryEvidencePick {
    /// The scrap id.
    pub id: String,
    /// The risk band (non-crates carry none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk_band: Option<String>,
    /// The risk score.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk_score: Option<f64>,
    /// Mined limitation count.
    pub limitation_total: u64,
}

// ── bundles ─────────────────────────────────────────────────────────────────────────────

/// `GET /v1/library/bundles`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryBundlesResponse {
    /// The bundles, file-name order.
    pub bundles: Vec<LibraryBundleView>,
    /// The count.
    pub total: u64,
}

/// One starter bundle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryBundleView {
    /// The id.
    pub id: String,
    /// The title.
    pub title: String,
    /// The description.
    pub description: String,
    /// The notes.
    pub notes: Vec<String>,
    /// The picks.
    pub picks: Vec<LibraryBundlePickView>,
    /// Pick count.
    pub pick_count: u64,
    /// Resolved pick count.
    pub known_pick_count: u64,
}

/// One bundle pick.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryBundlePickView {
    /// The pick id as written.
    pub id: String,
    /// Whether it resolved.
    pub resolved: bool,
    /// The resolved title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The resolved kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// The resolved licence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
}

// ── formats ─────────────────────────────────────────────────────────────────────────────

/// `GET /v1/library/formats` query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryFormatsQuery {
    /// The query text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub q: Option<String>,
}

/// The format matrix response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryFormatsResponse {
    /// The query, echoed and lower-cased.
    pub query: String,
    /// Matching rows.
    pub total: u64,
    /// The rows.
    pub rows: Vec<LibraryFormatRow>,
    /// The capability groups, most rows first.
    pub groups: Vec<String>,
    /// Counts.
    pub counts: LibraryFormatsCounts,
}

/// One format-matrix row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryFormatRow {
    /// The crate.
    pub crate_name: String,
    /// The capability group.
    pub group: String,
    /// The formats.
    pub formats: String,
    /// `read` | `write` | `read+write` | `?`.
    pub access: String,
    /// App consumers.
    pub apps: u64,
    /// Lines.
    pub lines: u64,
    /// The recorded build status.
    pub build: String,
}

/// Format-matrix counts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryFormatsCounts {
    /// Per access value.
    pub access: BTreeMap<String, u64>,
    /// Per build status.
    pub build: BTreeMap<String, u64>,
    /// Per group.
    pub group: BTreeMap<String, u64>,
}

// ── claims ──────────────────────────────────────────────────────────────────────────────

/// `GET /v1/library/claims`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryClaimsResponse {
    /// The ledger's recorded generation time.
    pub generated_at: String,
    /// The rows, in ledger order.
    pub claims: Vec<LibraryClaimView>,
    /// The claims this build re-checked itself (the rest are shown as recorded).
    pub rechecked: Vec<String>,
}

/// One claims-ledger row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryClaimView {
    /// The stable claim id.
    pub id: String,
    /// The claim.
    pub claim: String,
    /// `pass` | `fail` | `unknown`.
    pub status: String,
    /// The recorded evidence sentence.
    pub evidence: String,
}

// ── attribution ─────────────────────────────────────────────────────────────────────────

/// `GET /v1/library/attribution`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryAttributionResponse {
    /// One row per source repository, sorted by name.
    pub repositories: Vec<LibraryAttributionRow>,
    /// The NOASSERTION records with their verbatim reasons.
    pub noassertion: Vec<LibraryNoAssertionRow>,
    /// The licence texts shipped in `LICENSES/`.
    pub licence_files: Vec<String>,
}

/// One attribution row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryAttributionRow {
    /// The repository.
    pub repo: String,
    /// The pinned commit.
    pub commit: String,
    /// Scraps from it.
    pub scraps: u64,
    /// The recorded licence expression(s).
    pub licenses: String,
}

/// One NOASSERTION record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryNoAssertionRow {
    /// The scrap id.
    pub id: String,
    /// The repository.
    pub repo: String,
    /// The verbatim note.
    pub note: String,
}

// ── report ──────────────────────────────────────────────────────────────────────────────

/// `GET /v1/library/report` — metadata for the three artifact routes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryReportResponse {
    /// The report model digest (the artifact identity and the `ETag`).
    pub digest: String,
    /// The catalog digest.
    pub catalog_digest: String,
    /// The library's recorded generation time.
    pub generated_at: String,
    /// Whether the PDF format is available.
    pub pdf_available: bool,
    /// The pinned Typst version.
    pub typst_version: String,
    /// The PDF page count, when rendered (absent until the first artifact request).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_count: Option<u32>,
    /// The section headings, for a preview table of contents.
    pub sections: Vec<String>,
}

// ── write routes ────────────────────────────────────────────────────────────────────────

/// `POST /v1/library/entries/{id}/copy` — copy one payload under a registered workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryCopyRequest {
    /// The registered workspace the target is under.
    pub workspace: WorkspaceId,
    /// The target directory, workspace-relative.
    pub path: String,
}

/// One copied file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryCopiedFile {
    /// The target-relative path.
    pub path: String,
    /// SHA-256 of the bytes written.
    pub sha256: String,
    /// Bytes written.
    pub bytes: u64,
}

/// The copy response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryCopyResponse {
    /// The scrap id.
    pub id: String,
    /// The absolute target directory.
    pub target: String,
    /// The files written.
    pub files: Vec<LibraryCopiedFile>,
    /// File count.
    pub file_count: u64,
    /// Bytes written.
    pub bytes: u64,
    /// The licence decision that allowed the copy.
    pub licence: LibraryLicenceDecision,
    /// The attribution notice to keep with the copy.
    pub notice: String,
}

/// The licence-policy decision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryLicenceDecision {
    /// Whether the write path permits the record.
    pub permitted: bool,
    /// The recorded expression.
    pub expression: String,
    /// Why it was refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The allow-listed atoms that made it acceptable.
    pub permitted_by: Vec<String>,
}

/// `POST /v1/library/licence-bundle`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryLicenceBundleRequest {
    /// The registered workspace the target is under.
    pub workspace: WorkspaceId,
    /// The target file path, workspace-relative.
    pub path: String,
    /// The scrap ids to include (NOASSERTION ids are refused whole).
    pub ids: Vec<String>,
}

/// The licence-bundle response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryLicenceBundleResponse {
    /// The absolute target path.
    pub target: String,
    /// SHA-256 of the ZIP bytes.
    pub digest: String,
    /// ZIP size.
    pub bytes: u64,
    /// The included ids, sorted.
    pub ids: Vec<String>,
    /// Files in the ZIP.
    pub files: u64,
}

/// `POST /v1/library/verify` request (empty body: one verify per catalog digest).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryVerifyRequest {}

/// The verify response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryVerifyResponse {
    /// True when no problems were found.
    pub ok: bool,
    /// When the run happened.
    pub at: String,
    /// Payload files hashed.
    pub files: u64,
    /// Payload bytes hashed.
    pub bytes: u64,
    /// Entries covered.
    pub entries: u64,
    /// Licence evidence files re-hashed.
    pub licence_files: u64,
    /// Payload-relative licence files the records reference.
    pub payload_licence_files: u64,
    /// Problems, each naming the entry and path.
    pub problems: Vec<String>,
    /// Measured duration.
    pub duration_ms: u64,
    /// The catalog digest the run was bound to.
    pub catalog_digest: String,
}

// ── extras (schema revision 20, phase B1b) ────────────────────────────────────────────────

/// `GET /v1/library/extras` — the seven old library extras indexes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryExtrasResponse {
    /// The extras, in the old surface order. An index the root does not carry is listed with
    /// `available:false` and the reason in `note` (never omitted silently).
    pub extras: Vec<LibraryExtraView>,
}

/// One extras index's identity and availability.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryExtraView {
    /// Stable id (`wiki`, `workflows`, `corpora`, `tools`, `dependencies`, `app-docs`, `languages`).
    pub id: String,
    /// Display title.
    pub title: String,
    /// One-line description.
    pub description: String,
    /// Whether the backing generated file was present and parsed.
    pub available: bool,
    /// The reason it is unavailable, or the recorded caveat when it is available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Column labels, in display order.
    pub columns: Vec<String>,
    /// Row count (0 when unavailable).
    pub rows: u64,
}

/// `GET /v1/library/extras/{id}` query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryExtraQuery {
    /// Case-insensitive substring over every cell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub q: Option<String>,
    /// Offset (default 0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<u32>,
    /// Page size (1..=500, default 200).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// `GET /v1/library/extras/{id}` — one page of one extras index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryExtraResponse {
    /// The index (with its availability and recorded note).
    pub extra: LibraryExtraView,
    /// The query, echoed and trimmed.
    pub query: String,
    /// Rows after filtering.
    pub total: u64,
    /// Rows on this page.
    pub returned: u64,
    /// Offset.
    pub offset: u64,
    /// The clamped page size.
    pub limit: u64,
    /// Whether more rows follow.
    pub has_more: bool,
    /// The rows.
    pub rows: Vec<LibraryExtraRow>,
}

/// One extras row: values keyed by the view's column labels.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibraryExtraRow {
    /// Values by column label (deterministic key order).
    pub values: BTreeMap<String, String>,
}

// ── record snippets (schema revision 20, phase B1b) ───────────────────────────────────────

/// One usage snippet on a record: a real app call site or a recorded documentation example.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibrarySnippetView {
    /// `call-site` (a real app call) or `example` (a recorded doc/README block).
    pub kind: String,
    /// The app whose source contains the call site (empty for an example).
    pub app: String,
    /// The recorded file.
    pub file: String,
    /// The recorded line (0 for an example block).
    pub line: u64,
    /// The code or the call-site text, bounded by the library consumer.
    pub text: String,
    /// Where the text was recorded (`README`, `docs`, `doc-comment`; empty for a call site).
    pub origin: String,
}

#[cfg(test)]
mod tests {
    use super::LibrarySearchQuery;

    #[test]
    fn every_optional_query_field_is_omitted_when_absent() {
        let query = LibrarySearchQuery::default();
        assert_eq!(serde_json::to_string(&query).unwrap(), "{}");
    }
}
