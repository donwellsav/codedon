//! # codedon-index
//!
//! The engine-side **code index** (scaffold step 8, architecture §3.3 / §4.1 E2): the step-5
//! walker, a contentless FTS5 schema in `<workspace>/.codedon/index/code.db`, tree-sitter symbol
//! extraction with a first-party query pack, `bm25` ranking, and incremental updates driven by the
//! step-5 event bus.
//!
//! ```text
//! codedond (engine) ──► codedon-index ──► codedon-core (walker, fs boundary, watcher, events)
//!                            └──────────► codedon-model (paths, digests, ids)
//! ```
//!
//! ## The pure/IO split is the design (research E86)
//!
//! | module | purity | contents |
//! | --- | --- | --- |
//! | [`query`] | pure | `QuerySpec` → FTS5 `MATCH`, ranking weights, caps, glob translation, snippet arithmetic |
//! | [`schema`] | pure | the DDL, pragmas, `user_version`, analyzer identity |
//! | [`lang`] | pure | language detection, the grammar pack map, the query-pack map |
//! | [`symbol`] | pure | the symbol vocabulary, capture→row mapping, the line-scanner fallback |
//! | [`parser`] | IO (bounded) | tree-sitter parse + the compiled query cache |
//! | [`store`] | IO | `code.db`: open/rebuild, upsert, delete, the three search statements |
//! | [`walker`] | IO | the **step-5** `ignore` walker profile + the index's secret/size policy |
//! | [`indexer`] | IO | the build/update job: walk → parse → store, watcher events → store, search |
//!
//! The pure half is what makes the gate deterministic: search goldens are `(QuerySpec, fixture
//! rows) → expected expression`, and the TypeScript symbol regression is a unit test.
//!
//! ## What the index stores, and what it refuses to store
//!
//! - **No file content.** The FTS5 tables are contentless (`content=''`,
//!   `contentless_delete=1`); a snippet is rebuilt from a bounded re-read of the visible page
//!   (research E87). `code.db` is disposable and rebuildable by construction.
//! - **Definitions only.** References are LSP's job; an approximate second answer would disagree
//!   with the language server (research §3.4).
//! - **No secrets.** Files classified by `codedon_core::secret` (path or content) never enter the
//!   index, so they cannot appear in quick open, search or symbol results (architecture §8.4).
//! - **No second walker.** `codedon_core::ignore::walk_entries` with `IgnoreProfile::index` is the
//!   only walk (gate G8-2).
//!
//! ## Limits (all reported, never silent)
//!
//! [`IndexLimits`] caps file size, file count and total bytes; exceeding one is
//! [`IndexError::Limit`] and the wire's `index_limit` (409), never a truncated result pretending
//! success.

#![forbid(missing_docs)]

pub mod error;
pub mod indexer;
pub mod lang;
pub mod parser;
pub mod query;
pub mod schema;
pub mod store;
pub mod symbol;
pub mod walker;

pub use error::{IndexError, IndexResult};
pub use indexer::{
    BuildOutcome, BuildProgress, ChangeOutcome, ContentHitView, ContentSearchResult, IndexState,
    IndexStatus, Indexer, IndexerConfig, PathSearchResult, SymbolSearchResult,
};
pub use lang::{Grammar, Language};
pub use query::{
    MAX_CONTEXT_LINES, MatchSpan, QueryError, QuerySpec, SearchMode, SearchTarget, Snippet,
    build_match, build_snippets, build_symbol_match, clip_preview, find_matches, glob_to_like,
    line_starts, snippets_from_spans, span_at, trigram_expression,
};
pub use schema::{ANALYZER_VERSION, CODE_DB_FILE, SCHEMA_VERSION};
pub use store::{
    CodeDb, ContentHit, ContentSearch, DbStatus, IndexedFile, PathHit, PathSearch, SymbolHit,
    SymbolQuery, SymbolSearch,
};
pub use symbol::{SymbolKind, SymbolRow};
pub use walker::{IndexLimits, WalkFile, WalkPlan, WalkSkips};

/// The semantic version of this crate, as compiled.
#[must_use]
pub fn crate_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    #[test]
    fn crate_version_is_not_empty() {
        assert!(!super::crate_version().is_empty());
    }

    #[test]
    fn the_analyzer_identity_names_the_parse_stack() {
        let identity = super::schema::ANALYZER_VERSION;
        assert!(identity.contains("tree-sitter=0.27.2"));
        assert!(identity.contains("schema=1"));
    }
}
