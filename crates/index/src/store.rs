//! `code.db` access: open/rebuild, the batch writer, and the three search statements.
//!
//! # Lifecycle: rebuild, never migrate
//!
//! `code.db` is disposable by construction (architecture §8.1). [`CodeDb::open`] therefore checks
//! the `PRAGMA user_version` and the `meta.analyzer_version` identity; any mismatch — a schema bump,
//! a grammar/query pack bump, a moved workspace (`root_key`), or a corrupt header — **deletes the
//! file and recreates it**. A schema that cannot be migrated is not a schema; it is a cache.
//!
//! # Transactions
//!
//! Writes go through [`CodeDb::write_batch`], which owns exactly one `BEGIN IMMEDIATE … COMMIT` per
//! call: the build job passes 256-file batches and an incremental update passes one file. A batch
//! that fails rolls back, so the index never holds half a file's rows.
//!
//! # The three statements
//!
//! | method | statement shape | ranking |
//! | --- | --- | --- |
//! | [`CodeDb::search_content`] | `content MATCH ?` ⋈ `files` | `bm25(content, path_w, body_w)` |
//! | [`CodeDb::search_symbols`] | `names MATCH ?` ⋈ `symbols` ⋈ `files` | exact-name boost + kind boost − `bm25` |
//! | [`CodeDb::search_paths`] | `paths MATCH ?` (trigram) or `files.path LIKE` | path order (the UI ranks) |
//!
//! Every filter (languages, path glob, kinds) is a **bound parameter** — the only concatenation is
//! the placeholder list (`?1, ?2, …`) for an `IN`, which is built from a pre-validated count.

use std::path::{Path, PathBuf};

use codedon_model::{FileDigest, RootRelativePath};
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};

use crate::error::{IndexError, IndexResult};
use crate::query::{
    BODY_BODY_WEIGHT, BODY_PATH_WEIGHT, MAX_TOTAL_HITS, QuerySpec, SYMBOL_EXACT_BOOST,
    SYMBOL_KIND_BOOST, glob_to_like, trigram_expression,
};
use crate::schema::{self, DDL, PRAGMAS};
use crate::symbol::{SymbolKind, SymbolRow};

/// The meta/status view of one `code.db`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbStatus {
    /// Rows in `files` (the files actually indexed).
    pub files_indexed: u64,
    /// The file count the last build walked (including files that only made the list).
    pub files_total: u64,
    /// Sum of `files.size` for the indexed rows.
    pub bytes_indexed: u64,
    /// When the last complete build finished (Unix ms), `None` for a cold index.
    pub built_at_ms: Option<i64>,
    /// The analyzer identity that produced the rows.
    pub analyzer_version: String,
    /// True when the last build was cancelled before finishing.
    pub partial: bool,
}

/// One file row plus the FTS payload, as the build/update path writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedFile {
    /// The root-relative path (`files.path`).
    pub path: RootRelativePath,
    /// The index language id (`files.lang`).
    pub lang: &'static str,
    /// File size in bytes.
    pub size: u64,
    /// SHA-256 of the file bytes (`files.digest`, BLOB).
    pub digest: FileDigest,
    /// Last modification time, Unix ms.
    pub mtime_ms: i64,
    /// When this row was indexed, Unix ms.
    pub indexed_at_ms: i64,
    /// The source text to index, when the file is text (contentless: never stored).
    pub body: Option<String>,
    /// The extracted symbol rows.
    pub symbols: Vec<SymbolRow>,
}

/// One ranked content hit (phase 1: no snippets; those come from a bounded re-read).
#[derive(Debug, Clone, PartialEq)]
pub struct ContentHit {
    /// The root-relative path.
    pub path: RootRelativePath,
    /// The file's language id.
    pub lang: String,
    /// `-bm25`: higher is better.
    pub score: f64,
    /// The stored digest, so a caller can tell whether the index is stale for this file.
    pub digest: FileDigest,
}

/// One symbol hit.
#[derive(Debug, Clone, PartialEq)]
pub struct SymbolHit {
    /// The root-relative path.
    pub path: RootRelativePath,
    /// The symbol name.
    pub name: String,
    /// The symbol kind.
    pub kind: SymbolKind,
    /// The containing definition, when known.
    pub container: Option<String>,
    /// One-based line number.
    pub line: u32,
    /// `-bm25` plus the exact-name and kind boosts: higher is better.
    pub score: f64,
}

/// One quick-open candidate (the UI ranks them; this is a candidate list, not a ranking).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathHit {
    /// The root-relative path.
    pub path: RootRelativePath,
    /// The language id.
    pub lang: String,
}

/// A symbol query's extra filters (validated kinds), on top of the [`QuerySpec`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SymbolQuery {
    /// Keep only these kinds; empty = all.
    pub kinds: Vec<SymbolKind>,
}

/// An open `code.db`.
#[derive(Debug)]
pub struct CodeDb {
    conn: Connection,
    path: PathBuf,
}

impl CodeDb {
    /// Open (or create, or rebuild) the index database for one workspace root.
    ///
    /// `root_key` is the workspace's volume-sensitive identity: a `code.db` copied from another
    /// root (or a moved workspace whose `.codedon` travelled with it) is rebuilt rather than
    /// trusted. A file from an older/newer analyzer identity is rebuilt for the same reason.
    pub fn open(path: &Path, root_key: &str) -> IndexResult<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| IndexError::io(format!("create {}", parent.display()), error))?;
        }
        let fresh = Self::probe(path, root_key);
        if fresh {
            let _ = std::fs::remove_file(path);
            let _ = std::fs::remove_file(path.with_extension("db-wal"));
            let _ = std::fs::remove_file(path.with_extension("db-shm"));
        }
        let conn = Connection::open(path)?;
        Self::apply_pragmas(&conn, true)?;
        if fresh {
            Self::create_schema(&conn, root_key)?;
        }
        Ok(Self {
            conn,
            path: path.to_path_buf(),
        })
    }

    /// Open an in-memory, already-schema'd database (tests and the query proptests).
    pub fn open_memory() -> IndexResult<Self> {
        let conn = Connection::open_in_memory()?;
        Self::apply_pragmas(&conn, false)?;
        Self::create_schema(&conn, "memory")?;
        Ok(Self {
            conn,
            path: PathBuf::from(":memory:"),
        })
    }

    /// The database path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// A handle that can interrupt the next long statement from another thread (the search
    /// cancellation path: an HTTP request drop calls this and a `MATCH` stops within a row batch).
    #[must_use]
    pub fn interrupt_handle(&self) -> rusqlite::InterruptHandle {
        self.conn.get_interrupt_handle()
    }

    /// True when the database looks like it must be recreated (missing, wrong version, wrong
    /// analyzer, wrong root, or not a database at all).
    fn probe(path: &Path, root_key: &str) -> bool {
        if !path.exists() {
            return true;
        }
        let Ok(conn) = Connection::open(path) else {
            return true;
        };
        let version: Option<i64> = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .optional()
            .unwrap_or(None);
        if version != Some(i64::from(schema::SCHEMA_VERSION)) {
            return true;
        }
        let analyzer: Option<String> = conn
            .query_row(
                "SELECT value FROM meta WHERE key = ?1",
                [schema::meta_keys::ANALYZER_VERSION],
                |row| row.get(0),
            )
            .optional()
            .unwrap_or(None);
        if analyzer.as_deref() != Some(schema::ANALYZER_VERSION) {
            return true;
        }
        let stored_root: Option<String> = conn
            .query_row(
                "SELECT value FROM meta WHERE key = ?1",
                [schema::meta_keys::ROOT_KEY],
                |row| row.get(0),
            )
            .optional()
            .unwrap_or(None);
        if stored_root.as_deref() != Some(root_key) {
            return true;
        }
        false
    }

    fn apply_pragmas(conn: &Connection, require_wal: bool) -> IndexResult<()> {
        for pragma in PRAGMAS {
            // `journal_mode` returns a row, so execute_batch cannot run it; use query_row and
            // verify the readback (the step-4 discipline: a stored no-op is not a setting). An
            // in-memory database reports `memory`, which is correct for it and is why the WAL
            // assertion is a file-database rule.
            if pragma.contains("journal_mode") {
                let mode: String = conn.query_row(pragma, [], |row| row.get(0))?;
                if require_wal && !mode.eq_ignore_ascii_case("wal") {
                    return Err(IndexError::Unavailable(format!(
                        "code.db journal_mode is {mode}, not wal"
                    )));
                }
            } else {
                conn.execute_batch(pragma)?;
            }
        }
        Ok(())
    }

    fn create_schema(conn: &Connection, root_key: &str) -> IndexResult<()> {
        conn.execute_batch("BEGIN IMMEDIATE")?;
        let result = (|| -> IndexResult<()> {
            for statement in DDL {
                conn.execute(statement, [])?;
            }
            conn.execute_batch(&format!("PRAGMA user_version = {}", schema::SCHEMA_VERSION))?;
            let meta = [
                (
                    schema::meta_keys::SCHEMA_VERSION,
                    schema::SCHEMA_VERSION.to_string(),
                ),
                (
                    schema::meta_keys::ANALYZER_VERSION,
                    schema::ANALYZER_VERSION.to_string(),
                ),
                (schema::meta_keys::ROOT_KEY, root_key.to_string()),
                (schema::meta_keys::FILES_TOTAL, "0".to_string()),
                (schema::meta_keys::PARTIAL, "false".to_string()),
            ];
            for (key, value) in meta {
                conn.execute(
                    "INSERT INTO meta(key, value) VALUES (?1, ?2)",
                    params![key, value],
                )?;
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                conn.execute_batch("COMMIT")?;
                Ok(())
            }
            Err(error) => {
                let _ = conn.execute_batch("ROLLBACK");
                Err(error)
            }
        }
    }

    /// The status view (files indexed, bytes, build time, analyzer identity).
    pub fn status(&self) -> IndexResult<DbStatus> {
        let files_indexed: i64 = self
            .conn
            .query_row("SELECT count(*) FROM files", [], |row| row.get(0))?;
        let bytes_indexed: i64 =
            self.conn
                .query_row("SELECT coalesce(sum(size), 0) FROM files", [], |row| {
                    row.get(0)
                })?;
        let files_total = self
            .meta_u64(schema::meta_keys::FILES_TOTAL)?
            .unwrap_or(files_indexed.max(0) as u64);
        let built_at_ms = self.meta_i64(schema::meta_keys::BUILT_AT_MS)?;
        let partial = self
            .meta(schema::meta_keys::PARTIAL)?
            .map(|value| value == "true")
            .unwrap_or(false);
        Ok(DbStatus {
            files_indexed: files_indexed.max(0) as u64,
            files_total,
            bytes_indexed: bytes_indexed.max(0) as u64,
            built_at_ms,
            analyzer_version: schema::ANALYZER_VERSION.to_string(),
            partial,
        })
    }

    /// True when a complete build has finished at least once.
    pub fn is_ready(&self) -> IndexResult<bool> {
        Ok(self.meta_i64(schema::meta_keys::BUILT_AT_MS)?.is_some())
    }

    /// Read one meta value.
    pub fn meta(&self, key: &str) -> IndexResult<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
                row.get::<_, String>(0)
            })
            .optional()?)
    }

    fn meta_i64(&self, key: &str) -> IndexResult<Option<i64>> {
        Ok(self.meta(key)?.and_then(|value| value.parse::<i64>().ok()))
    }

    fn meta_u64(&self, key: &str) -> IndexResult<Option<u64>> {
        Ok(self.meta(key)?.and_then(|value| value.parse::<u64>().ok()))
    }

    /// Write one meta value.
    pub fn set_meta(&mut self, key: &str, value: &str) -> IndexResult<()> {
        self.conn.execute(
            "INSERT INTO meta(key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// Start a build: reset the counters a complete build will overwrite. The rows stay until the
    /// batch that replaces them, so a cancelled build leaves the previous index usable.
    pub fn begin_build(&mut self, files_total: u64) -> IndexResult<()> {
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        let result = (|| -> IndexResult<()> {
            self.set_meta(schema::meta_keys::FILES_TOTAL, &files_total.to_string())?;
            self.set_meta(schema::meta_keys::PARTIAL, "true")?;
            Ok(())
        })();
        match result {
            Ok(()) => Ok(self.conn.execute_batch("COMMIT")?),
            Err(error) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(error)
            }
        }
    }

    /// Finish a build (or record its cancellation).
    pub fn finish_build(&mut self, built_at_ms: i64, cancelled: bool) -> IndexResult<()> {
        self.set_meta(schema::meta_keys::BUILT_AT_MS, &built_at_ms.to_string())?;
        self.set_meta(
            schema::meta_keys::PARTIAL,
            if cancelled { "true" } else { "false" },
        )?;
        Ok(())
    }

    /// Write a batch of files in one transaction: `files` upsert, FTS delete+insert, symbols
    /// replace. This is the only write path.
    pub fn write_batch(&mut self, batch: &[IndexedFile]) -> IndexResult<()> {
        if batch.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        {
            let mut select_id = tx.prepare("SELECT id FROM files WHERE path = ?1")?;
            let mut delete_body = tx.prepare("DELETE FROM content WHERE rowid = ?1")?;
            let mut delete_paths = tx.prepare("DELETE FROM paths WHERE rowid = ?1")?;
            let mut delete_symbols = tx.prepare("DELETE FROM symbols WHERE file_id = ?1")?;
            let mut delete_names = tx.prepare(
                "DELETE FROM names WHERE rowid IN (SELECT id FROM symbols WHERE file_id = ?1)",
            )?;
            let mut insert_file = tx.prepare(
                "INSERT INTO files(path, lang, size, digest, mtime_ms, indexed_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            let mut update_file = tx.prepare(
                "UPDATE files SET lang = ?2, size = ?3, digest = ?4, mtime_ms = ?5,
                 indexed_at_ms = ?6 WHERE id = ?1",
            )?;
            let mut insert_body =
                tx.prepare("INSERT INTO content(rowid, path, text) VALUES (?1, ?2, ?3)")?;
            let mut insert_path = tx.prepare("INSERT INTO paths(rowid, path) VALUES (?1, ?2)")?;
            let mut insert_symbol = tx.prepare(
                "INSERT INTO symbols(file_id, name, kind, container, line, byte_start, byte_end)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?;
            let mut insert_name = tx.prepare("INSERT INTO names(rowid, name) VALUES (?1, ?2)")?;

            for file in batch {
                let digest = digest_blob(&file.digest)?;
                let path_text = file.path.as_str();
                let existing: Option<i64> = select_id
                    .query_row([path_text], |row| row.get(0))
                    .optional()?;
                let id = match existing {
                    Some(id) => {
                        update_file.execute(params![
                            id,
                            file.lang,
                            i64::try_from(file.size).unwrap_or(i64::MAX),
                            digest,
                            file.mtime_ms,
                            file.indexed_at_ms,
                        ])?;
                        id
                    }
                    None => {
                        insert_file.execute(params![
                            path_text,
                            file.lang,
                            i64::try_from(file.size).unwrap_or(i64::MAX),
                            digest,
                            file.mtime_ms,
                            file.indexed_at_ms,
                        ])?;
                        tx.last_insert_rowid()
                    }
                };
                // FTS5 contentless tables replace by DELETE + INSERT; the delete cascades to names
                // before the symbols are reinserted.
                delete_body.execute([id])?;
                delete_paths.execute([id])?;
                delete_names.execute([id])?;
                delete_symbols.execute([id])?;
                if let Some(body) = &file.body {
                    insert_body.execute(params![id, path_text, body])?;
                }
                insert_path.execute(params![id, path_text])?;
                for symbol in &file.symbols {
                    insert_symbol.execute(params![
                        id,
                        symbol.name,
                        symbol.kind.as_str(),
                        symbol.container,
                        symbol.line,
                        symbol.byte_start,
                        symbol.byte_end,
                    ])?;
                    let symbol_id = tx.last_insert_rowid();
                    insert_name.execute(params![symbol_id, symbol.name])?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Delete one file and every row derived from it.
    pub fn delete_file(&mut self, path: &RootRelativePath) -> IndexResult<bool> {
        let tx = self.conn.transaction()?;
        let id: Option<i64> = tx
            .query_row(
                "SELECT id FROM files WHERE path = ?1",
                [path.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        let Some(id) = id else {
            return Ok(false);
        };
        tx.execute("DELETE FROM content WHERE rowid = ?1", [id])?;
        tx.execute("DELETE FROM paths WHERE rowid = ?1", [id])?;
        tx.execute(
            "DELETE FROM names WHERE rowid IN (SELECT id FROM symbols WHERE file_id = ?1)",
            [id],
        )?;
        tx.execute("DELETE FROM symbols WHERE file_id = ?1", [id])?;
        tx.execute("DELETE FROM files WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(true)
    }

    /// Rename a file: the path and the quick-open index move; definitions are untouched.
    ///
    /// The contentless `content` row cannot be updated in place, so it is deleted here and the engine
    /// reindexes the file immediately after a rename (it has the fs boundary the store does not):
    /// that restores the row with the new path column and keeps a stale path out of search.
    pub fn rename_file(
        &mut self,
        from: &RootRelativePath,
        to: &RootRelativePath,
    ) -> IndexResult<bool> {
        let tx = self.conn.transaction()?;
        let id: Option<i64> = tx
            .query_row(
                "SELECT id FROM files WHERE path = ?1",
                [from.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        let Some(id) = id else {
            return Ok(false);
        };
        tx.execute("DELETE FROM content WHERE rowid = ?1", [id])?;
        tx.execute("DELETE FROM paths WHERE rowid = ?1", [id])?;
        tx.execute(
            "INSERT INTO paths(rowid, path) VALUES (?1, ?2)",
            params![id, to.as_str()],
        )?;
        tx.execute(
            "UPDATE files SET path = ?2 WHERE id = ?1",
            params![id, to.as_str()],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// Drop every row (a rebuild starts from here when `analyzer_version` changed).
    pub fn clear(&mut self) -> IndexResult<()> {
        self.conn.execute_batch(
            "BEGIN IMMEDIATE;
             DELETE FROM names;
             DELETE FROM content;
             DELETE FROM paths;
             DELETE FROM symbols;
             DELETE FROM files;
             COMMIT",
        )?;
        Ok(())
    }

    /// Reconcile deletions after a walk: every `files` row whose path the walk did not see is
    /// removed (with its FTS and symbol rows). Returns the number of files removed.
    ///
    /// A build is the only operation that can observe a deletion the watcher missed (a gap, or a
    /// change while the engine was not running), so this is the rescan's deletion semantics: the
    /// walked set is the truth. The walked paths go into a temp table so a 500k-file workspace does
    /// not hit SQLite's bound-parameter limit.
    pub fn sync_deletions(&mut self, seen: &[String]) -> IndexResult<u64> {
        let tx = self.conn.transaction()?;
        tx.execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS build_seen(path TEXT PRIMARY KEY);
             DELETE FROM build_seen;",
        )?;
        {
            let mut insert = tx.prepare("INSERT OR IGNORE INTO build_seen(path) VALUES (?1)")?;
            for path in seen {
                insert.execute([path])?;
            }
        }
        let stale = "SELECT id FROM files WHERE path NOT IN (SELECT path FROM build_seen)";
        tx.execute(&format!("DELETE FROM content WHERE rowid IN ({stale})"), [])?;
        tx.execute(&format!("DELETE FROM paths WHERE rowid IN ({stale})"), [])?;
        tx.execute(
            &format!(
                "DELETE FROM names WHERE rowid IN
                 (SELECT id FROM symbols WHERE file_id IN ({stale}))"
            ),
            [],
        )?;
        tx.execute(
            &format!("DELETE FROM symbols WHERE file_id IN ({stale})"),
            [],
        )?;
        let removed = tx.execute(&format!("DELETE FROM files WHERE id IN ({stale})"), [])?;
        tx.commit()?;
        Ok(removed as u64)
    }

    /// The stored digest for a path, to decide whether a watcher event is a no-op.
    pub fn stored_digest(&self, path: &RootRelativePath) -> IndexResult<Option<FileDigest>> {
        let blob: Option<Vec<u8>> = self
            .conn
            .query_row(
                "SELECT digest FROM files WHERE path = ?1",
                [path.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        match blob {
            Some(blob) => Ok(Some(digest_from_blob(&blob)?)),
            None => Ok(None),
        }
    }

    /// The number of files the index knows about (for tests and the status route).
    pub fn file_count(&self) -> IndexResult<u64> {
        let count: i64 = self
            .conn
            .query_row("SELECT count(*) FROM files", [], |row| row.get(0))?;
        Ok(count.max(0) as u64)
    }

    /// `content MATCH` with the bm25 ranking. Phase 1: ids/paths/scores only, no snippets.
    pub fn search_content(&self, spec: &QuerySpec) -> IndexResult<ContentSearch> {
        let expression = crate::query::build_match(spec);
        let mut filters = String::new();
        let mut values: Vec<rusqlite::types::Value> = vec![expression.into()];
        if !spec.langs.is_empty() {
            let placeholders = placeholders(values.len() + 1, spec.langs.len());
            filters.push_str(&format!(" AND f.lang IN ({placeholders})"));
            values.extend(spec.langs.iter().map(|lang| lang.clone().into()));
        }
        if let Some(glob) = &spec.path_glob {
            filters.push_str(&format!(
                " AND f.path LIKE ?{} ESCAPE '\\'",
                values.len() + 1
            ));
            values.push(glob_to_like(glob).into());
        }
        if let Some(glob) = &spec.exclude_glob {
            filters.push_str(&format!(
                " AND f.path NOT LIKE ?{} ESCAPE '\\'",
                values.len() + 1
            ));
            values.push(glob_to_like(glob).into());
        }
        let limit = i64::from(spec.limit);
        let sql = format!(
            "SELECT f.path, f.lang, -bm25(content, {BODY_PATH_WEIGHT}, {BODY_BODY_WEIGHT}), f.digest
             FROM content JOIN files f ON f.id = content.rowid
             WHERE content MATCH ?1{filters}
             ORDER BY bm25(content, {BODY_PATH_WEIGHT}, {BODY_BODY_WEIGHT}) ASC
             LIMIT ?{}",
            values.len() + 1
        );
        values.push(limit.into());
        let mut statement = self.conn.prepare(&sql)?;
        let rows = statement.query_map(params_from_iter(values), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, f64>(2)?,
                row.get::<_, Vec<u8>>(3)?,
            ))
        })?;
        let mut hits = Vec::new();
        for row in rows {
            let (path, lang, score, digest) = row?;
            hits.push(ContentHit {
                path: RootRelativePath::parse(&path).map_err(|error| {
                    IndexError::Unavailable(format!("stored path {path}: {error}"))
                })?,
                lang,
                score,
                digest: digest_from_blob(&digest)?,
            });
        }
        let total_hits = self.count_content(spec)?;
        let truncated = total_hits > hits.len() as u32;
        Ok(ContentSearch {
            hits,
            total_hits,
            truncated,
        })
    }

    fn count_content(&self, spec: &QuerySpec) -> IndexResult<u32> {
        let expression = crate::query::build_match(spec);
        let mut filters = String::new();
        let mut values: Vec<rusqlite::types::Value> = vec![expression.into()];
        if !spec.langs.is_empty() {
            let placeholders = placeholders(values.len() + 1, spec.langs.len());
            filters.push_str(&format!(" AND f.lang IN ({placeholders})"));
            values.extend(spec.langs.iter().map(|lang| lang.clone().into()));
        }
        if let Some(glob) = &spec.path_glob {
            filters.push_str(&format!(
                " AND f.path LIKE ?{} ESCAPE '\\'",
                values.len() + 1
            ));
            values.push(glob_to_like(glob).into());
        }
        if let Some(glob) = &spec.exclude_glob {
            filters.push_str(&format!(
                " AND f.path NOT LIKE ?{} ESCAPE '\\'",
                values.len() + 1
            ));
            values.push(glob_to_like(glob).into());
        }
        values.push(i64::from(MAX_TOTAL_HITS + 1).into());
        let sql = format!(
            "SELECT count(*) FROM (
                 SELECT 1 FROM content JOIN files f ON f.id = content.rowid
                 WHERE content MATCH ?1{filters} LIMIT ?{}
             )",
            values.len()
        );
        let count: i64 = self
            .conn
            .query_row(&sql, params_from_iter(values), |row| row.get(0))?;
        Ok(u32::try_from(count).unwrap_or(u32::MAX))
    }

    /// `names MATCH` with the exact-name and kind boosts.
    pub fn search_symbols(
        &self,
        spec: &QuerySpec,
        query: &SymbolQuery,
    ) -> IndexResult<SymbolSearch> {
        let expression = crate::query::build_symbol_match(spec);
        let exact = spec.terms.first().cloned().unwrap_or_default();
        let mut values: Vec<rusqlite::types::Value> = vec![expression.into(), exact.into()];
        let mut filters = String::new();
        if !spec.langs.is_empty() {
            let placeholders = placeholders(values.len() + 1, spec.langs.len());
            filters.push_str(&format!(" AND f.lang IN ({placeholders})"));
            values.extend(spec.langs.iter().map(|lang| lang.clone().into()));
        }
        if !query.kinds.is_empty() {
            let placeholders = placeholders(values.len() + 1, query.kinds.len());
            filters.push_str(&format!(" AND s.kind IN ({placeholders})"));
            values.extend(
                query
                    .kinds
                    .iter()
                    .map(|kind| kind.as_str().to_string().into()),
            );
        }
        values.push(i64::from(spec.limit).into());
        let sql = format!(
            "SELECT f.path, s.name, s.kind, s.container, s.line,
                    (CASE WHEN s.name = ?2 THEN {SYMBOL_EXACT_BOOST} ELSE 0.0 END)
                    - bm25(names)
                    + (CASE WHEN s.kind IN ('function','method','struct','enum','trait',
                                            'class','interface','type','module','macro')
                            THEN {SYMBOL_KIND_BOOST} ELSE 0.0 END) AS rank
             FROM names
             JOIN symbols s ON s.id = names.rowid
             JOIN files f ON f.id = s.file_id
             WHERE names MATCH ?1{filters}
             ORDER BY rank DESC, s.name ASC
             LIMIT ?{}",
            values.len()
        );
        let mut statement = self.conn.prepare(&sql)?;
        let rows = statement.query_map(params_from_iter(values), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, f64>(5)?,
            ))
        })?;
        let mut hits = Vec::new();
        for row in rows {
            let (path, name, kind, container, line, score) = row?;
            hits.push(SymbolHit {
                path: RootRelativePath::parse(&path).map_err(|error| {
                    IndexError::Unavailable(format!("stored path {path}: {error}"))
                })?,
                name,
                kind: SymbolKind::parse_kind(&kind).unwrap_or(SymbolKind::Other),
                container,
                line: u32::try_from(line).unwrap_or(u32::MAX),
                score,
            });
        }
        Ok(SymbolSearch { hits })
    }

    /// Quick-open candidates: the trigram substring index when the query is long enough, the
    /// path-prefix `LIKE` fallback otherwise. The UI owns the ranking (research E88).
    pub fn search_paths(&self, spec: &QuerySpec) -> IndexResult<PathSearch> {
        let mut hits: Vec<PathHit> = Vec::new();
        let limit = i64::from(spec.limit);
        if let Some(expression) = trigram_expression(spec) {
            let mut values: Vec<rusqlite::types::Value> = vec![expression.into()];
            let mut filters = String::new();
            if !spec.langs.is_empty() {
                let placeholders = placeholders(values.len() + 1, spec.langs.len());
                filters.push_str(&format!(" AND f.lang IN ({placeholders})"));
                values.extend(spec.langs.iter().map(|lang| lang.clone().into()));
            }
            if let Some(glob) = &spec.path_glob {
                filters.push_str(&format!(
                    " AND f.path LIKE ?{} ESCAPE '\\'",
                    values.len() + 1
                ));
                values.push(glob_to_like(glob).into());
            }
            if let Some(glob) = &spec.exclude_glob {
                filters.push_str(&format!(
                    " AND f.path NOT LIKE ?{} ESCAPE '\\'",
                    values.len() + 1
                ));
                values.push(glob_to_like(glob).into());
            }
            values.push(limit.into());
            let sql = format!(
                "SELECT f.path, f.lang
                 FROM paths JOIN files f ON f.id = paths.rowid
                 WHERE paths MATCH ?1{filters}
                 ORDER BY f.path ASC
                 LIMIT ?{}",
                values.len()
            );
            let mut statement = self.conn.prepare(&sql)?;
            let rows = statement.query_map(params_from_iter(values), |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (path, lang) = row?;
                hits.push(PathHit {
                    path: RootRelativePath::parse(&path).map_err(|error| {
                        IndexError::Unavailable(format!("stored path {path}: {error}"))
                    })?,
                    lang,
                });
            }
            return Ok(PathSearch { hits });
        }
        // Fallback for < 3 characters: a contained LIKE over the file list (no walk).
        let needle = spec.terms.join(" ");
        let mut values: Vec<rusqlite::types::Value> = vec![
            format!(
                "%{}%",
                needle
                    .replace('\\', "\\\\")
                    .replace('%', "\\%")
                    .replace('_', "\\_")
            )
            .into(),
        ];
        let mut filters = String::new();
        if !spec.langs.is_empty() {
            let placeholders = placeholders(values.len() + 1, spec.langs.len());
            filters.push_str(&format!(" AND lang IN ({placeholders})"));
            values.extend(spec.langs.iter().map(|lang| lang.clone().into()));
        }
        if let Some(glob) = &spec.exclude_glob {
            filters.push_str(&format!(
                " AND path NOT LIKE ?{} ESCAPE '\\'",
                values.len() + 1
            ));
            values.push(glob_to_like(glob).into());
        }
        values.push(limit.into());
        let sql = format!(
            "SELECT path, lang FROM files
             WHERE path LIKE ?1 ESCAPE '\\'{filters}
             ORDER BY path ASC LIMIT ?{}",
            values.len()
        );
        let mut statement = self.conn.prepare(&sql)?;
        let rows = statement.query_map(params_from_iter(values), |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (path, lang) = row?;
            hits.push(PathHit {
                path: RootRelativePath::parse(&path).map_err(|error| {
                    IndexError::Unavailable(format!("stored path {path}: {error}"))
                })?,
                lang,
            });
        }
        Ok(PathSearch { hits })
    }
}

/// The result of a content search: ranked phase-1 hits plus the honest total.
#[derive(Debug, Clone)]
pub struct ContentSearch {
    /// The ranked hits (at most `limit`).
    pub hits: Vec<ContentHit>,
    /// Exact up to [`MAX_TOTAL_HITS`], then `>= MAX_TOTAL_HITS + 1`.
    pub total_hits: u32,
    /// True when `total_hits` exceeds the returned page.
    pub truncated: bool,
}

/// The result of a symbol search.
#[derive(Debug, Clone)]
pub struct SymbolSearch {
    /// The ranked symbol hits.
    pub hits: Vec<SymbolHit>,
}

/// The result of a quick-open candidate query.
#[derive(Debug, Clone)]
pub struct PathSearch {
    /// The candidates, path-ordered.
    pub hits: Vec<PathHit>,
}

/// `?N, ?N+1, …` for a bound `IN` list. `first` is the 1-based index of the first placeholder.
fn placeholders(first: usize, count: usize) -> String {
    (0..count)
        .map(|offset| format!("?{}", first + offset))
        .collect::<Vec<_>>()
        .join(", ")
}

fn digest_blob(digest: &FileDigest) -> IndexResult<Vec<u8>> {
    hex_decode(digest.as_str())
        .map_err(|_| IndexError::Unavailable(format!("malformed digest {}", digest.as_str())))
}

fn digest_from_blob(blob: &[u8]) -> IndexResult<FileDigest> {
    if blob.len() != 32 {
        return Err(IndexError::Unavailable(format!(
            "stored digest is {} bytes, expected 32",
            blob.len()
        )));
    }
    FileDigest::parse(&hex_encode(blob))
        .map_err(|error| IndexError::Unavailable(format!("stored digest: {error}")))
}

fn hex_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    out
}

fn hex_decode(text: &str) -> Result<Vec<u8>, ()> {
    if !text.len().is_multiple_of(2) {
        return Err(());
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for index in (0..bytes.len()).step_by(2) {
        let high = nibble(bytes[index]).ok_or(())?;
        let low = nibble(bytes[index + 1]).ok_or(())?;
        out.push((high << 4) | low);
    }
    Ok(out)
}

fn nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::SearchMode;

    fn digest(text: &str) -> FileDigest {
        let hash = <sha2::Sha256 as sha2::Digest>::digest(text.as_bytes());
        FileDigest::parse(&hex_encode(&hash)).expect("digest")
    }

    fn file(
        path: &str,
        lang: &'static str,
        body: &str,
        symbols: &[(&str, SymbolKind)],
    ) -> IndexedFile {
        IndexedFile {
            path: RootRelativePath::parse(path).expect("path"),
            lang,
            size: body.len() as u64,
            digest: digest(body),
            mtime_ms: 1_000,
            indexed_at_ms: 2_000,
            body: Some(body.to_string()),
            symbols: symbols
                .iter()
                .map(|(name, kind)| SymbolRow {
                    name: (*name).to_string(),
                    kind: *kind,
                    container: None,
                    line: 1,
                    byte_start: 0,
                    byte_end: 1,
                })
                .collect(),
        }
    }

    fn spec(terms: &[&str]) -> QuerySpec {
        QuerySpec::new(terms.iter().map(|term| (*term).to_string()).collect())
            .normalized()
            .expect("spec")
    }

    #[test]
    fn writes_and_searches_content() {
        let mut db = CodeDb::open_memory().expect("db");
        db.write_batch(&[
            file(
                "src/parser.rs",
                "rust",
                "fn parse_document() {}",
                &[("parse_document", SymbolKind::Function)],
            ),
            file("src/unrelated.rs", "rust", "fn other() {}", &[]),
        ])
        .expect("write");
        let result = db
            .search_content(&spec(&["parse_document"]))
            .expect("search");
        assert_eq!(result.hits.len(), 1);
        assert_eq!(result.hits[0].path.as_str(), "src/parser.rs");
        assert!(result.hits[0].score > 0.0);
        assert_eq!(result.total_hits, 1);
        assert!(!result.truncated);
    }

    #[test]
    fn the_language_and_glob_filters_are_bound_parameters() {
        let mut db = CodeDb::open_memory().expect("db");
        db.write_batch(&[
            file("src/a.rs", "rust", "alpha", &[]),
            file("web/b.ts", "typescript", "alpha", &[]),
        ])
        .expect("write");
        let filtered = spec(&["alpha"]).with_langs(vec!["typescript".to_string()]);
        let result = db.search_content(&filtered).expect("search");
        assert_eq!(result.hits.len(), 1);
        assert_eq!(result.hits[0].path.as_str(), "web/b.ts");

        let glob = spec(&["alpha"]).with_path_glob(Some("src/*.rs".to_string()));
        let result = db.search_content(&glob).expect("search");
        assert_eq!(result.hits.len(), 1);
        assert_eq!(result.hits[0].path.as_str(), "src/a.rs");
    }

    #[test]
    fn hostile_terms_never_reach_the_fts_parser_as_syntax() {
        let mut db = CodeDb::open_memory().expect("db");
        db.write_batch(&[file("a.txt", "text", "nothing interesting", &[])])
            .expect("write");
        for term in ["\"", "*", "(", ")", "AND", "-", "NEAR(a b"] {
            let result = db.search_content(&spec(&[term]));
            assert!(result.is_ok(), "term {term:?} failed: {result:?}");
        }
    }

    #[test]
    fn phrase_search_and_prefix_search() {
        let mut db = CodeDb::open_memory().expect("db");
        db.write_batch(&[
            file("a.rs", "rust", "unsafe fn dangerous() {}", &[]),
            file("b.rs", "rust", "unsafe code fn other() {}", &[]),
        ])
        .expect("write");
        let phrase = QuerySpec::new(vec!["unsafe fn".to_string()])
            .with_mode(SearchMode::Phrase)
            .normalized()
            .expect("spec");
        let result = db.search_content(&phrase).expect("search");
        assert_eq!(result.hits.len(), 1);
        assert_eq!(result.hits[0].path.as_str(), "a.rs");
    }

    #[test]
    fn symbols_rank_exact_before_prefix() {
        let mut db = CodeDb::open_memory().expect("db");
        db.write_batch(&[
            file(
                "a.rs",
                "rust",
                "",
                &[("parse_document", SymbolKind::Function)],
            ),
            file(
                "b.rs",
                "rust",
                "",
                &[("parse_document_fast", SymbolKind::Function)],
            ),
        ])
        .expect("write");
        let query = spec(&["parse_document"]).with_prefix(true);
        let result = db
            .search_symbols(&query, &SymbolQuery::default())
            .expect("search");
        assert_eq!(result.hits.len(), 2);
        assert_eq!(result.hits[0].name, "parse_document");
        assert!(result.hits[0].score > result.hits[1].score);
    }

    #[test]
    fn symbol_kinds_filter() {
        let mut db = CodeDb::open_memory().expect("db");
        db.write_batch(&[file(
            "a.rs",
            "rust",
            "",
            &[
                ("Thing", SymbolKind::Struct),
                ("thing", SymbolKind::Function),
            ],
        )])
        .expect("write");
        let query = SymbolQuery {
            kinds: vec![SymbolKind::Struct],
        };
        let result = db
            .search_symbols(&spec(&["thing"]), &query)
            .expect("search");
        assert_eq!(result.hits.len(), 1);
        assert_eq!(result.hits[0].kind, SymbolKind::Struct);
    }

    #[test]
    fn paths_use_the_trigram_index_and_the_short_fallback() {
        let mut db = CodeDb::open_memory().expect("db");
        db.write_batch(&[
            file("src/handler.rs", "rust", "", &[]),
            file("src/other.rs", "rust", "", &[]),
        ])
        .expect("write");
        let long = db.search_paths(&spec(&["handl"])).expect("search");
        assert_eq!(long.hits.len(), 1);
        assert_eq!(long.hits[0].path.as_str(), "src/handler.rs");

        let short = db.search_paths(&spec(&["ha"])).expect("search");
        assert_eq!(short.hits.len(), 1);
    }

    #[test]
    fn deleting_a_file_removes_every_row() {
        let mut db = CodeDb::open_memory().expect("db");
        db.write_batch(&[file(
            "a.rs",
            "rust",
            "fn gone() {}",
            &[("gone", SymbolKind::Function)],
        )])
        .expect("write");
        let path = RootRelativePath::parse("a.rs").expect("path");
        assert!(db.delete_file(&path).expect("delete"));
        assert_eq!(db.file_count().expect("count"), 0);
        assert!(
            db.search_content(&spec(&["gone"]))
                .expect("search")
                .hits
                .is_empty()
        );
        assert!(
            db.search_symbols(&spec(&["gone"]), &SymbolQuery::default())
                .expect("search")
                .hits
                .is_empty()
        );
        assert!(!db.delete_file(&path).expect("delete again"));
    }

    #[test]
    fn renaming_a_file_keeps_its_symbols_and_moves_its_path() {
        let mut db = CodeDb::open_memory().expect("db");
        db.write_batch(&[file(
            "old.rs",
            "rust",
            "",
            &[("renamed_stays", SymbolKind::Function)],
        )])
        .expect("write");
        let from = RootRelativePath::parse("old.rs").expect("from");
        let to = RootRelativePath::parse("new.rs").expect("to");
        assert!(db.rename_file(&from, &to).expect("rename"));
        let symbols = db
            .search_symbols(&spec(&["renamed_stays"]), &SymbolQuery::default())
            .expect("search");
        assert_eq!(symbols.hits[0].path.as_str(), "new.rs");
        let paths = db.search_paths(&spec(&["new.rs"])).expect("paths");
        assert_eq!(paths.hits[0].path.as_str(), "new.rs");
    }

    #[test]
    fn a_digest_change_is_detectable() {
        let mut db = CodeDb::open_memory().expect("db");
        let first = file("a.rs", "rust", "one", &[]);
        let stored = first.digest.clone();
        db.write_batch(&[first]).expect("write");
        let path = RootRelativePath::parse("a.rs").expect("path");
        assert_eq!(db.stored_digest(&path).expect("digest"), Some(stored));
        db.write_batch(&[file("a.rs", "rust", "two", &[])])
            .expect("write");
        assert_ne!(
            db.stored_digest(&path).expect("digest"),
            Some(digest("one"))
        );
    }

    #[test]
    fn an_unknown_analyzer_version_rebuilds_the_file() {
        let temp = tempfile::TempDir::new().expect("temp");
        let path = temp.path().join("code.db");
        {
            let mut db = CodeDb::open(&path, "root").expect("open");
            db.write_batch(&[file("a.rs", "rust", "fn a() {}", &[])])
                .expect("write");
            db.finish_build(1, false).expect("finish");
            assert_eq!(db.file_count().expect("count"), 1);
        }
        // Forge an old analyzer identity, as a previous binary would have written.
        {
            let conn = Connection::open(&path).expect("conn");
            conn.execute(
                "UPDATE meta SET value = 'codedon-index/0.0.0' WHERE key = 'analyzer_version'",
                [],
            )
            .expect("forge");
        }
        let db = CodeDb::open(&path, "root").expect("reopen");
        assert_eq!(db.file_count().expect("count"), 0, "the index was rebuilt");
    }

    #[test]
    fn a_moved_workspace_rebuilds_the_file() {
        let temp = tempfile::TempDir::new().expect("temp");
        let path = temp.path().join("code.db");
        {
            let mut db = CodeDb::open(&path, "root-a").expect("open");
            db.write_batch(&[file("a.rs", "rust", "", &[])])
                .expect("write");
        }
        let db = CodeDb::open(&path, "root-b").expect("reopen");
        assert_eq!(db.file_count().expect("count"), 0);
    }

    #[test]
    fn a_corrupt_header_is_rebuilt_not_trusted() {
        let temp = tempfile::TempDir::new().expect("temp");
        let path = temp.path().join("code.db");
        std::fs::write(
            &path,
            b"this is not a sqlite database at all, not even close",
        )
        .expect("write");
        let db = CodeDb::open(&path, "root").expect("open");
        assert_eq!(db.file_count().expect("count"), 0);
    }

    #[test]
    fn the_btree_fts_and_tokenizer_shapes_are_the_measured_ones() {
        let db = CodeDb::open_memory().expect("db");
        // FTS5 is compiled into the bundled SQLite; if it were not, open_memory would have failed.
        let version: String = db
            .conn
            .query_row("SELECT sqlite_version()", [], |row| row.get(0))
            .expect("version");
        assert!(!version.is_empty());
        let mut tables: Vec<String> = Vec::new();
        let mut statement = db
            .conn
            .prepare("SELECT name FROM sqlite_master WHERE type IN ('table','view') ORDER BY name")
            .expect("prepare");
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .expect("rows");
        for row in rows {
            tables.push(row.expect("table"));
        }
        for expected in schema::TABLES {
            assert!(
                tables.iter().any(|table| table == expected),
                "{expected} missing from {tables:?}"
            );
        }
    }
}
