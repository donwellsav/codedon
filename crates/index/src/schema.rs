//! `code.db`: the index schema, its pragmas, and its analyzer identity.
//!
//! `code.db` is a **separate SQLite file** from `codedon.db` (architecture §8.1:
//! `<workspace>/.codedon/index/code.db — FTS5 index, disposable, rebuildable`). It has its own
//! lifecycle (delete → rebuild, never migrate), its own pragmas tuned for bulk insert, and it
//! stores **no file content** (research E87): the three FTS5 tables are contentless
//! (`content=''`) with `contentless_delete=1` so the watcher can replace a row, and snippets are
//! rebuilt from a bounded re-read of the visible page.
//!
//! ## The shape and why
//!
//! | object | purpose |
//! | --- | --- |
//! | `meta` | `schema_version`, `analyzer_version`, `built_at_ms`, `files_total`, `root_key` |
//! | `files` | the first-class file list: quick open + every search join |
//! | `symbols` | definition rows (never references — "find references" is LSP's, not the index's) |
//! | `body` (fts5) | `path` + source text, `unicode61 remove_diacritics 2`, `prefix='2 3'`, `detail=full` |
//! | `names` (fts5) | symbol names, **own tokenizer** `tokenchars '_$'` so `parse_document` stays one token |
//! | `paths` (fts5) | trigram index for substring path search (quick open candidates) |
//!
//! The vocabulary measurement behind the two tokenizers is in the step-8 research (E77):
//! `unicode61` splits identifiers at `_`, so a symbol query for `parse_document` silently matches
//! `parse` + `document`; preserving `_` multiplies the term vocabulary 4.5–6× but makes the exact
//! identifier exact (24 loose phrase hits → 2 exact on the measured term).
//!
//! `body` keeps `detail=full` deliberately: `detail=none` refuses phrase queries (measured), and a
//! code search wants `"unsafe fn"` / `"SELECT id"`. The ~16 MB difference at 20k files is the
//! right trade for a disposable local index.
//!
//! ## Rowid invariant
//!
//! FTS5 contentless tables have no content to derive a rowid from, so **the caller supplies it**.
//! The index uses `files.id` as the rowid of `body` and `paths`, and `symbols.id` as the rowid of
//! `names`. That makes delete-by-file a single `DELETE ... WHERE rowid = ?` and keeps the join
//! explicit.

/// The file name of the index database inside `<workspace>/.codedon/index/`.
pub const CODE_DB_FILE: &str = "code.db";

/// The directory name under `<workspace>/.codedon/`.
pub const INDEX_DIR_NAME: &str = "index";

/// The `PRAGMA user_version` of the code.db schema.
///
/// A database from a different value is **deleted and rebuilt**, never migrated (the file is
/// disposable by construction). Bumping this without bumping [`ANALYZER_VERSION`] is a bug: the
/// analyzer identity is what invalidates the index when the grammar/query pack changes.
pub const SCHEMA_VERSION: u32 = 1;

/// The identity of the *analyzer* that produced the rows: schema + grammar pack + query pack.
///
/// A mismatch with the running binary triggers a rebuild (research §3.5 step 1), because a grammar
/// bump can rename a node and silently change symbols. `tree-sitter` 0.27.2 and the query pack are
/// part of the identity, exactly like a migration checksum.
pub const ANALYZER_VERSION: &str = concat!(
    "codedon-index/",
    env!("CARGO_PKG_VERSION"),
    ";schema=1;tree-sitter=0.27.2;queries=8.1.0"
);

/// `PRAGMA` statements applied to every `code.db` connection, in this order.
///
/// WAL is verified by readback (the step-4 discipline); `mmap_size=0` is explicit (no mmap);
/// `journal_size_limit`/`wal_autocheckpoint` keep a build's WAL from growing without bound;
/// `foreign_keys=ON` is what makes `symbols` cascade when a file row is deleted.
pub const PRAGMAS: &[&str] = &[
    "PRAGMA journal_mode = WAL",
    "PRAGMA synchronous = NORMAL",
    "PRAGMA foreign_keys = ON",
    "PRAGMA temp_store = MEMORY",
    "PRAGMA cache_size = -16000",
    "PRAGMA mmap_size = 0",
    "PRAGMA wal_autocheckpoint = 1000",
    "PRAGMA journal_size_limit = 16777216",
    "PRAGMA trusted_schema = OFF",
    "PRAGMA busy_timeout = 5000",
];

/// The DDL, in dependency order. Applied inside one transaction on a fresh file and guarded by
/// [`SCHEMA_VERSION`] on every open.
pub const DDL: &[&str] = &[
    "CREATE TABLE meta (
         key   TEXT PRIMARY KEY,
         value TEXT NOT NULL
     ) STRICT",
    "CREATE TABLE files (
         id            INTEGER PRIMARY KEY,
         path          TEXT NOT NULL UNIQUE,
         lang          TEXT NOT NULL,
         size          INTEGER NOT NULL,
         digest        BLOB NOT NULL,
         mtime_ms      INTEGER NOT NULL,
         indexed_at_ms INTEGER NOT NULL
     ) STRICT",
    "CREATE INDEX files_lang ON files(lang)",
    "CREATE TABLE symbols (
         id         INTEGER PRIMARY KEY,
         file_id    INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
         name       TEXT NOT NULL,
         kind       TEXT NOT NULL,
         container  TEXT,
         line       INTEGER NOT NULL,
         byte_start INTEGER NOT NULL,
         byte_end   INTEGER NOT NULL
     ) STRICT",
    "CREATE INDEX symbols_file_id ON symbols(file_id)",
    "CREATE INDEX symbols_name ON symbols(name)",
    // `path` is a column in `body` on purpose: a hit in the file name is the same query as a hit in
    // the text, with a higher `bm25` weight (query::BODY_PATH_WEIGHT).
    //
    // Two measured FTS5 DDL constraints (recorded in docs/scaffold-step8-evidence.md):
    //   1. the `=` in an fts5 option must not be surrounded by spaces (`content = ''` fails with
    //      "vtable constructor failed");
    //   2. the whole `CREATE VIRTUAL TABLE` argument list must be on **one logical line** — a
    //      newline inside the fts5 argument list fails the same way — so it is one long string
    //      here rather than a pretty-printed one.
    "CREATE VIRTUAL TABLE content USING fts5(path, text, content='', contentless_delete=1, tokenize=\"unicode61 remove_diacritics 2\", prefix='2 3', detail=full)",
    "CREATE VIRTUAL TABLE names USING fts5(name, content='', contentless_delete=1, tokenize=\"unicode61 remove_diacritics 2 tokenchars '_$'\", prefix='2 3', detail=full)",
    "CREATE VIRTUAL TABLE paths USING fts5(path, content='', contentless_delete=1, tokenize='trigram')",
];

/// The tables a fresh `code.db` must contain (used by the schema test and by the open-time check).
pub const TABLES: &[&str] = &["meta", "files", "symbols", "content", "names", "paths"];

/// Meta keys written by the indexer.
pub mod meta_keys {
    /// The `PRAGMA user_version` mirror (a cheap readback without pragma parsing).
    pub const SCHEMA_VERSION: &str = "schema_version";
    /// The analyzer identity that produced the rows.
    pub const ANALYZER_VERSION: &str = "analyzer_version";
    /// When the last complete build finished (Unix ms).
    pub const BUILT_AT_MS: &str = "built_at_ms";
    /// The file count the last build walked.
    pub const FILES_TOTAL: &str = "files_total";
    /// The workspace root key the DB belongs to (a moved `.codedon` directory is refused).
    pub const ROOT_KEY: &str = "root_key";
    /// True when the last build was cancelled before finishing.
    pub const PARTIAL: &str = "partial";
}
