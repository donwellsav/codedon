//! `/v1/index/*` and `/v1/search/*` wire types (contract schema revision 5, scaffold step 8).
//!
//! The engine owns the index; the types here are the projections the UI renders. Conventions match
//! the rest of the contract: snake_case enum strings, optional fields omitted when absent, and every
//! response carries the honesty fields (`truncated`, `total_hits`, `duration_ms`) so a search never
//! silently drops results (research E94).

use serde::{Deserialize, Serialize};

use codedon_model::{RootRelativePath, Timestamp, WorkspaceId};

/// `GET /v1/index/status` query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndexStatusQuery {
    /// The workspace whose index is reported.
    pub workspace: WorkspaceId,
}

/// The caps in force for one workspace index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndexLimitView {
    /// Maximum files.
    pub max_files: u64,
    /// Maximum file size in bytes.
    pub max_file_bytes: u64,
    /// Maximum total bytes.
    pub max_total_bytes: u64,
}

/// `GET /v1/index/status` — the index lifecycle and counters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndexStatusResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// `cold` | `building` | `ready` | `degraded` | `limit`.
    pub state: String,
    /// Rows in `files`.
    pub files_indexed: u64,
    /// Files the last walk found.
    pub files_total: u64,
    /// Bytes indexed.
    pub bytes_indexed: u64,
    /// When the last complete build finished.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub built_at: Option<Timestamp>,
    /// The analyzer identity that produced the rows (a change means a rebuild, not a migration).
    pub analyzer_version: String,
    /// The caps.
    pub limits: IndexLimitView,
}

/// `POST /v1/index/rebuild` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndexRebuildRequest {
    /// The workspace to rebuild.
    pub workspace: WorkspaceId,
}

/// `POST /v1/index/rebuild` response (`202 Accepted`; the build is a background job).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IndexRebuildResponse {
    /// The workspace.
    pub workspace: WorkspaceId,
    /// The state the rebuild starts in (`building`).
    pub state: String,
    /// True when a build was already running (the request is idempotent).
    pub coalesced: bool,
}

/// `POST /v1/search/content` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContentSearchRequest {
    /// The workspace to search.
    pub workspace: WorkspaceId,
    /// The query text (terms separated by whitespace).
    pub query: String,
    /// `all` | `any` | `phrase` (default `all`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    /// Language ids to keep, when filtering.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub langs: Option<Vec<String>>,
    /// A workspace-relative path glob (`src/**/*.rs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path_glob: Option<String>,
    /// A workspace-relative path glob to exclude (`target/**`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclude_glob: Option<String>,
    /// Treat `query` as a regular expression and use the engine's **bounded scan fallback**
    /// (FTS5 has no regex syntax; the fallback walks a capped file set, never fakes FTS).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regex: Option<bool>,
    /// Context lines around a matching line in each snippet (`0..=5`, default 0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_lines: Option<u8>,
    /// Case-sensitive snippet matching (FTS5 itself is case-insensitive).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub case_sensitive: Option<bool>,
    /// Page size (clamped by the engine: `1..=100`, default 50).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_files: Option<u16>,
}

/// One highlighted range inside a snippet, in UTF-16 code units.
pub type SnippetRange = [u16; 2];

/// A bounded re-read snippet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchSnippet {
    /// One-based line number.
    pub line: u32,
    /// UTF-16 column of the first match on that line.
    pub column_utf16: u32,
    /// The UTF-16 ranges of the matched terms inside `preview` (flat `[start, end]` pairs).
    pub ranges: Vec<u16>,
    /// The bounded preview text.
    pub preview: String,
    /// Context lines before the matched line (`context_lines` on the request), oldest first.
    #[serde(default)]
    pub context_before: Vec<String>,
    /// Context lines after the matched line, in file order.
    #[serde(default)]
    pub context_after: Vec<String>,
}

/// One file hit from a content search.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContentSearchHit {
    /// The root-relative path.
    pub path: RootRelativePath,
    /// The language id.
    pub lang: String,
    /// `-bm25`: higher is better.
    pub score: f64,
    /// Occurrences on the visible page, when the file was re-read (`None` = not counted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matches: Option<u32>,
    /// The snippets built from a bounded re-read.
    pub snippets: Vec<SearchSnippet>,
}

/// `POST /v1/search/content` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContentSearchResponse {
    /// The visible page.
    pub hits: Vec<ContentSearchHit>,
    /// True when more hits exist than were returned.
    pub truncated: bool,
    /// Exact up to the cap (10,000), then the cap itself.
    pub total_hits: u32,
    /// How long the search took, in milliseconds.
    pub duration_ms: u64,
}

/// `GET /v1/search/symbols` query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolSearchQuery {
    /// The workspace to search.
    pub workspace: WorkspaceId,
    /// The symbol text.
    pub q: String,
    /// A comma-separated kind filter (`function,struct`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kinds: Option<String>,
    /// Page size (clamped `1..=100`, default 50).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u16>,
}

/// One symbol hit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolSearchHit {
    /// The root-relative path.
    pub path: RootRelativePath,
    /// The symbol name.
    pub name: String,
    /// The symbol kind.
    pub kind: String,
    /// The containing definition, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    /// One-based line.
    pub line: u32,
}

/// `GET /v1/search/symbols` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolSearchResponse {
    /// The hits.
    pub hits: Vec<SymbolSearchHit>,
    /// True when the page was cut at the limit.
    pub truncated: bool,
    /// How long the search took, in milliseconds.
    pub duration_ms: u64,
}

/// `GET /v1/search/paths` query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathSearchQuery {
    /// The workspace to search.
    pub workspace: WorkspaceId,
    /// The path fragment.
    pub q: String,
    /// A workspace-relative glob to exclude (`target/**`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclude_glob: Option<String>,
    /// Candidate cap (clamped `1..=200`, default 200).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u16>,
}

/// One quick-open candidate. The UI ranks these (research E88); the engine does not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathCandidate {
    /// The root-relative path.
    pub path: RootRelativePath,
    /// The language id.
    pub lang: String,
}

/// `GET /v1/search/paths` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathSearchResponse {
    /// The path-ordered candidates.
    pub candidates: Vec<PathCandidate>,
    /// True when the candidate page was cut at the limit.
    pub truncated: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optional_fields_are_omitted_when_absent() {
        let request = ContentSearchRequest {
            workspace: WorkspaceId::parse("ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("id"),
            query: "parse_document".to_string(),
            mode: None,
            langs: None,
            path_glob: None,
            exclude_glob: None,
            regex: None,
            context_lines: None,
            case_sensitive: None,
            limit_files: None,
        };
        let json = serde_json::to_string(&request).expect("serialise");
        assert!(!json.contains("mode"), "{json}");
        let parsed: ContentSearchRequest = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, request);
    }

    #[test]
    fn a_hit_round_trips_with_its_snippets() {
        let hit = ContentSearchHit {
            path: RootRelativePath::parse("src/lib.rs").expect("path"),
            lang: "rust".to_string(),
            score: 1.25,
            matches: Some(2),
            snippets: vec![SearchSnippet {
                line: 7,
                column_utf16: 11,
                ranges: vec![11, 24],
                preview: "pub fn parse_document() {}".to_string(),
                context_before: Vec::new(),
                context_after: Vec::new(),
            }],
        };
        let json = serde_json::to_string(&hit).expect("serialise");
        let parsed: ContentSearchHit = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, hit);
    }
}
