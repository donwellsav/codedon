//! The persisted per-book search index: one SQLite FTS5 database per scrapbook at
//! `<data>/reposcrap/<name>/index.db`.
//!
//! # Why per book
//!
//! The first implementation kept one `<data>/reposcrap.db` for every book and rebuilt a stale
//! book inline on the search path, so one large extract made every later search wait and a corrupt
//! file could take the whole catalogue down. This module replaces that with the v2 shape:
//!
//! * every scrapbook owns `<book>/index.db`, inside its own confined directory, so deleting a
//!   scrapbook (a directory removal) deletes its index and a corrupt index can only affect its book;
//! * extract/refresh update the index **incrementally** — one transaction that deletes and
//!   re-inserts only the candidates whose `(hash, payload path)` changed, leaving every unchanged
//!   candidate's rows untouched;
//! * search never rebuilds, it reads what is stored or falls back to the bounded linear scan for
//!   that one book;
//! * a reindex job rebuilds one book from scratch (the repair path for a corrupt file).
//!
//! # Bounds
//!
//! The index is a cache, so it is bounded on purpose: at most [`Limits::max_rows`] line rows, at
//! most [`Limits::max_files`] files and [`Limits::max_line_chars`] characters of stored line text
//! per row. Hitting a bound stops indexing and records `truncated: true` in `index_meta`; a search
//! then answers from what was stored, never from a silent claim of completeness.
//!
//! # Corruption
//!
//! Opening runs `PRAGMA quick_check`. When it fails, the file is quarantined (`index.db.corrupt`)
//! and removed; the book is reported as `corrupt`/`missing` and the next reindex recreates a fresh
//! database. A SQLite build without FTS5 is a capability issue, not corruption: the caller falls
//! back to the linear scan and the response reports `fts5: false` honestly.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use codedon_api::ErrorCode;

use super::extract::Catalog;
use super::walk;

/// The database file name inside one scrapbook directory.
pub const DB_FILE: &str = "index.db";
/// The quarantine suffix a corrupt database is renamed to before it is removed.
pub const CORRUPT_SUFFIX: &str = ".corrupt";
/// The default line-row cap of one book's index (2,000,000 non-empty lines).
pub const DEFAULT_MAX_ROWS: u64 = 2_000_000;
/// The default indexed-file cap of one book's index.
pub const DEFAULT_MAX_FILES: u64 = 20_000;
/// The default stored characters per line (the same bound the search returns).
pub const DEFAULT_MAX_LINE_CHARS: usize = 400;

/// The index's bounds. The production paths use [`Default`]; tests use a smaller instance to prove
/// the truncation flag without writing millions of rows.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// The most line rows stored across the whole book.
    pub max_rows: u64,
    /// The most files read into the index across the whole book.
    pub max_files: u64,
    /// The stored and returned characters per line.
    pub max_line_chars: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_rows: DEFAULT_MAX_ROWS,
            max_files: DEFAULT_MAX_FILES,
            max_line_chars: DEFAULT_MAX_LINE_CHARS,
        }
    }
}

/// The database path of one scrapbook.
#[must_use]
pub fn db_path(book_dir: &Path) -> PathBuf {
    book_dir.join(DB_FILE)
}

/// One scrapbook the indexer may read (the same shape the searcher takes).
pub struct Book<'a> {
    /// The scrapbook name.
    pub name: &'a str,
    /// The pinned commit (the index's freshness key).
    pub commit: &'a str,
    /// The scrapbook directory (`<data>/reposcrap/<name>`).
    pub book_dir: &'a Path,
    /// The clone working tree (the source for index-only candidates).
    pub clone_root: &'a Path,
    /// The extracted catalogue.
    pub catalog: &'a Catalog,
}

impl Book<'_> {
    /// The path and text of one catalogued file: payload bytes when copied, the clone otherwise.
    fn read_file(&self, candidate: &super::detect::Candidate, relative: &str) -> Option<String> {
        let path = if let Some(payload) = candidate.payload_path.as_deref() {
            self.book_dir.join(payload).join(relative)
        } else {
            self.clone_root.join(relative)
        };
        walk::read_text(&path, relative)
    }
}

/// One index write's report: what the transaction actually did.
#[derive(Debug, Clone, Default)]
pub struct WriteReport {
    /// The book name.
    pub name: String,
    /// The commit the index now records.
    pub commit: String,
    /// When the write finished (RFC 3339 UTC).
    pub indexed_at: String,
    /// Line rows now stored.
    pub rows: u64,
    /// Files now indexed.
    pub files: u64,
    /// Candidates now indexed.
    pub candidates: u64,
    /// Candidates whose rows were rewritten by this pass.
    pub changed: u64,
    /// Candidate rows dropped because the catalogue no longer lists them.
    pub removed: u64,
    /// True when a bound cut the indexed rows.
    pub truncated: bool,
    /// True when a corrupt database was quarantined and recreated first.
    pub recovered: bool,
}

/// Why an index could not answer a read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexIssue {
    /// The file exists but failed `quick_check`; it was quarantined.
    Corrupt,
    /// This SQLite build has no FTS5, so no FTS index can exist.
    NoFts5,
}

/// One stored candidate's identity: the incremental update key.
#[derive(Debug, Clone, PartialEq, Eq)]
struct StoredCandidate {
    hash: Option<String>,
    payload_path: Option<String>,
    kind: String,
}

/// The schema. The FTS5 virtual table creation is also the capability probe.
const SCHEMA: &str = "\
CREATE TABLE IF NOT EXISTS index_meta (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    format TEXT NOT NULL,
    name TEXT NOT NULL,
    commit_sha TEXT NOT NULL,
    indexed_at TEXT NOT NULL,
    rows INTEGER NOT NULL,
    files INTEGER NOT NULL,
    candidates INTEGER NOT NULL,
    truncated INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS candidate_rows (
    id TEXT PRIMARY KEY,
    hash TEXT,
    payload_path TEXT,
    kind TEXT NOT NULL,
    rows INTEGER NOT NULL,
    files INTEGER NOT NULL
);
CREATE VIRTUAL TABLE IF NOT EXISTS lines USING fts5(
    candidate UNINDEXED, kind UNINDEXED, path UNINDEXED, payload_path UNINDEXED,
    line UNINDEXED, text,
    tokenize = 'unicode61 remove_diacritics 2'
);";

/// Write one book's index, incrementally when it already exists.
///
/// A candidate is re-read only when its `(hash, payload path, kind)` changed; every other
/// candidate keeps its rows. `rebuild` first drops the whole book's rows (the reindex path).
pub fn write(book: &Book<'_>, limits: Limits, rebuild: bool) -> Result<WriteReport, ErrorCode> {
    let path = db_path(book.book_dir);
    let (mut connection, recovered) = open_for_write(&path)?;
    if ensure_schema(&connection).is_err() {
        return Err(ErrorCode::Unavailable);
    }
    let stored = read_candidates(&connection)?;
    let mut report = WriteReport {
        name: book.name.to_string(),
        commit: book.commit.to_string(),
        indexed_at: String::new(),
        rows: 0,
        files: 0,
        candidates: 0,
        changed: 0,
        removed: 0,
        truncated: false,
        recovered,
    };
    let transaction = connection.transaction().map_err(|_| ErrorCode::Internal)?;
    if rebuild {
        transaction
            .execute("DELETE FROM lines", [])
            .map_err(|_| ErrorCode::Internal)?;
        transaction
            .execute("DELETE FROM candidate_rows", [])
            .map_err(|_| ErrorCode::Internal)?;
        transaction
            .execute("DELETE FROM index_meta", [])
            .map_err(|_| ErrorCode::Internal)?;
    }
    let current: BTreeMap<String, &super::detect::Candidate> = book
        .catalog
        .candidates
        .iter()
        .map(|candidate| (candidate.id.clone(), candidate))
        .collect();
    for id in stored.keys() {
        if current.contains_key(id) {
            continue;
        }
        transaction
            .execute("DELETE FROM lines WHERE candidate = ?1", [id])
            .map_err(|_| ErrorCode::Internal)?;
        transaction
            .execute("DELETE FROM candidate_rows WHERE id = ?1", [id])
            .map_err(|_| ErrorCode::Internal)?;
        report.removed += 1;
    }
    let mut rows = 0u64;
    let mut files = 0u64;
    {
        let mut delete_lines = transaction
            .prepare("DELETE FROM lines WHERE candidate = ?1")
            .map_err(|_| ErrorCode::Internal)?;
        let mut delete_row = transaction
            .prepare("DELETE FROM candidate_rows WHERE id = ?1")
            .map_err(|_| ErrorCode::Internal)?;
        let mut insert_line = transaction
            .prepare(
                "INSERT INTO lines (candidate, kind, path, payload_path, line, text) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )
            .map_err(|_| ErrorCode::Internal)?;
        let mut insert_row = transaction
            .prepare(
                "INSERT INTO candidate_rows (id, hash, payload_path, kind, rows, files) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )
            .map_err(|_| ErrorCode::Internal)?;
        for candidate in &book.catalog.candidates {
            let unchanged = if rebuild {
                None
            } else {
                stored.get(&candidate.id).filter(|previous| {
                    previous.hash == candidate.hash
                        && previous.payload_path == candidate.payload_path
                        && previous.kind == candidate.kind
                })
            };
            if unchanged.is_some() {
                continue;
            }
            delete_lines
                .execute([&candidate.id])
                .map_err(|_| ErrorCode::Internal)?;
            delete_row
                .execute([&candidate.id])
                .map_err(|_| ErrorCode::Internal)?;
            report.changed += 1;
            let mut candidate_rows = 0u64;
            let mut candidate_files = 0u64;
            for file in &candidate.payload {
                if files >= limits.max_files || rows >= limits.max_rows {
                    report.truncated = true;
                    break;
                }
                let Some(text) = book.read_file(candidate, &file.path) else {
                    continue;
                };
                files += 1;
                candidate_files += 1;
                for (index, line) in text.lines().enumerate() {
                    if rows >= limits.max_rows {
                        report.truncated = true;
                        break;
                    }
                    if line.trim().is_empty() {
                        continue;
                    }
                    let line_number = i64::try_from(index + 1).unwrap_or(i64::MAX);
                    let line_text: String = line.chars().take(limits.max_line_chars).collect();
                    insert_line
                        .execute(rusqlite::params![
                            candidate.id,
                            candidate.kind,
                            file.path,
                            candidate.payload_path,
                            line_number,
                            line_text,
                        ])
                        .map_err(|_| ErrorCode::Internal)?;
                    rows += 1;
                    candidate_rows += 1;
                }
                if report.truncated {
                    break;
                }
            }
            insert_row
                .execute(rusqlite::params![
                    candidate.id,
                    candidate.hash,
                    candidate.payload_path,
                    candidate.kind,
                    i64::try_from(candidate_rows).unwrap_or(i64::MAX),
                    i64::try_from(candidate_files).unwrap_or(i64::MAX),
                ])
                .map_err(|_| ErrorCode::Internal)?;
        }
    }
    report.indexed_at = crate::b3::now().format();
    report.rows = query_sum(&transaction, "rows")?;
    report.files = query_sum(&transaction, "files")?;
    report.candidates = u64::try_from(current.len()).unwrap_or(u64::MAX);
    report.truncated = report.truncated || stored_meta(&transaction, "truncated").unwrap_or(false);
    transaction
        .execute("DELETE FROM index_meta", [])
        .map_err(|_| ErrorCode::Internal)?;
    transaction
        .execute(
            "INSERT INTO index_meta \
             (id, format, name, commit_sha, indexed_at, rows, files, candidates, truncated) \
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            rusqlite::params![
                codedon_api::REPOSCRAP_INDEX_FORMAT,
                report.name,
                report.commit,
                report.indexed_at,
                i64::try_from(report.rows).unwrap_or(i64::MAX),
                i64::try_from(report.files).unwrap_or(i64::MAX),
                i64::try_from(report.candidates).unwrap_or(i64::MAX),
                i64::from(report.truncated),
            ],
        )
        .map_err(|_| ErrorCode::Internal)?;
    transaction.commit().map_err(|_| ErrorCode::Internal)?;
    Ok(report)
}

/// The stored metadata a reader trusts: the commit the rows were built from. Only `commit` is read
/// by the search path; the rest is the status/test surface of the same row.
#[derive(Debug, Clone, Default)]
#[allow(dead_code)]
pub struct IndexMeta {
    /// Format marker.
    pub format: String,
    /// Book name.
    pub name: String,
    /// Pinned commit at index time.
    pub commit: String,
    /// When the index was written.
    pub indexed_at: String,
    /// Stored line rows.
    pub rows: u64,
    /// Stored files.
    pub files: u64,
    /// Stored candidates.
    pub candidates: u64,
    /// True when a bound cut the rows.
    pub truncated: bool,
}

/// Open a stored index for reading. `Ok(None)` means missing; an [`IndexIssue`] means the caller
/// must fall back to the linear scan for that book.
pub fn open_read(book_dir: &Path) -> Result<Option<(rusqlite::Connection, IndexMeta)>, IndexIssue> {
    let path = db_path(book_dir);
    if !path.is_file() {
        return Ok(None);
    }
    let connection = match rusqlite::Connection::open_with_flags(
        &path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) {
        Ok(connection) => connection,
        Err(_) => {
            quarantine(&path);
            return Err(IndexIssue::Corrupt);
        }
    };
    if !quick_check(&connection) {
        drop(connection);
        quarantine(&path);
        return Err(IndexIssue::Corrupt);
    }
    let meta = match read_meta(&connection) {
        Ok(Some(meta)) => meta,
        Ok(None) => return Ok(None),
        Err(IndexIssue::NoFts5) => return Err(IndexIssue::NoFts5),
        Err(issue) => return Err(issue),
    };
    Ok(Some((connection, meta)))
}

/// Run one FTS5 query against a stored book index.
///
/// `book_filter`/`extensions` are applied in SQL; `limit` bounds the rows. A missing FTS5 or a
/// malformed expression returns `Ok(None)` (the caller answers from the linear scan).
pub fn query(
    connection: &rusqlite::Connection,
    query: &str,
    extensions: &[String],
    limit: u32,
) -> Result<Option<Vec<super::search::Hit>>, ErrorCode> {
    let attempt = |expression: &str| -> Result<Vec<super::search::Hit>, rusqlite::Error> {
        let mut parameters: Vec<rusqlite::types::Value> = vec![
            rusqlite::types::Value::Text(expression.to_string()),
            rusqlite::types::Value::Integer(i64::from(limit)),
        ];
        let mut sql = String::from(
            "SELECT candidate, kind, path, payload_path, line, text, bm25(lines) FROM lines \
             WHERE lines MATCH ?1",
        );
        for extension in extensions {
            parameters.push(rusqlite::types::Value::Text(format!("%.{extension}")));
            sql.push_str(&format!(" AND path LIKE ?{}", parameters.len()));
        }
        sql.push_str(" ORDER BY bm25(lines) LIMIT ?2");
        let mut statement = connection.prepare(&sql)?;
        let mut rows = statement.query(rusqlite::params_from_iter(parameters.iter()))?;
        let mut hits = Vec::new();
        while let Some(row) = rows.next()? {
            let candidate: String = row.get(0)?;
            let kind: String = row.get(1)?;
            let path: String = row.get(2)?;
            let payload_path: Option<String> = row.get(3)?;
            let line: i64 = row.get(4)?;
            let text: String = row.get(5)?;
            let score: f64 = row.get(6)?;
            hits.push(super::search::Hit {
                candidate,
                kind,
                path,
                payload_path,
                line: u64::try_from(line).unwrap_or(0),
                text,
                score,
            });
        }
        Ok(hits)
    };
    match attempt(query) {
        Ok(hits) => Ok(Some(hits)),
        Err(_) => match attempt(&super::search::quote_tokens(query)) {
            Ok(hits) => Ok(Some(hits)),
            Err(_) => Ok(None),
        },
    }
}

/// Remove one book's index files (used by `delete`; the directory removal also does it).
pub fn remove(book_dir: &Path) {
    let path = db_path(book_dir);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(format!("{}{}", path.display(), "-wal"));
    let _ = std::fs::remove_file(format!("{}{}", path.display(), "-shm"));
}

/// The database file's size in bytes (0 when missing).
#[must_use]
pub fn db_bytes(book_dir: &Path) -> u64 {
    std::fs::metadata(db_path(book_dir))
        .map(|metadata| metadata.len())
        .unwrap_or_default()
}

/// Open (and create) one book's database for a write, recovering a corrupt file first.
fn open_for_write(path: &Path) -> Result<(rusqlite::Connection, bool), ErrorCode> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|_| ErrorCode::Internal)?;
    }
    let mut recovered = false;
    let connection = match rusqlite::Connection::open(path) {
        Ok(connection) => connection,
        Err(_) => {
            // The bytes are not even a SQLite header: quarantine them and start fresh.
            quarantine(path);
            recovered = true;
            rusqlite::Connection::open(path).map_err(|_| ErrorCode::Internal)?
        }
    };
    if quick_check(&connection) {
        return Ok((connection, recovered));
    }
    drop(connection);
    quarantine(path);
    recovered = true;
    let connection = rusqlite::Connection::open(path).map_err(|_| ErrorCode::Internal)?;
    if !quick_check(&connection) {
        return Err(ErrorCode::Internal);
    }
    Ok((connection, recovered))
}

/// Rename a corrupt database out of the way, then delete it. A locked file is left in place; the
/// next reindex retries (never a silent success).
fn quarantine(path: &Path) {
    let quarantine = PathBuf::from(format!("{}{}", path.display(), CORRUPT_SUFFIX));
    let _ = std::fs::remove_file(&quarantine);
    let moved = std::fs::rename(path, &quarantine).is_ok();
    if moved {
        let _ = std::fs::remove_file(&quarantine);
    } else {
        let _ = std::fs::remove_file(path);
    }
    let _ = std::fs::remove_file(format!("{}{}", path.display(), "-wal"));
    let _ = std::fs::remove_file(format!("{}{}", path.display(), "-shm"));
}

/// `PRAGMA quick_check` — the corruption probe (cheap enough for a cache open).
fn quick_check(connection: &rusqlite::Connection) -> bool {
    connection
        .query_row("PRAGMA quick_check(1)", [], |row| row.get::<_, String>(0))
        .map(|result| result == "ok")
        .unwrap_or(false)
}

/// Create the schema; `false` means this SQLite build cannot create FTS5.
fn ensure_schema(connection: &rusqlite::Connection) -> Result<(), IndexIssue> {
    connection
        .execute_batch(SCHEMA)
        .map_err(|_| IndexIssue::NoFts5)
}

/// Read every stored candidate's incremental-update key.
fn read_candidates(
    connection: &rusqlite::Connection,
) -> Result<BTreeMap<String, StoredCandidate>, ErrorCode> {
    let Ok(mut statement) =
        connection.prepare("SELECT id, hash, payload_path, kind FROM candidate_rows")
    else {
        return Ok(BTreeMap::new());
    };
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                StoredCandidate {
                    hash: row.get(1)?,
                    payload_path: row.get(2)?,
                    kind: row.get(3)?,
                },
            ))
        })
        .map_err(|_| ErrorCode::Internal)?;
    let mut stored = BTreeMap::new();
    for row in rows {
        let (id, candidate) = row.map_err(|_| ErrorCode::Internal)?;
        stored.insert(id, candidate);
    }
    Ok(stored)
}

/// Sum one integer column of `candidate_rows`.
fn query_sum(connection: &rusqlite::Connection, column: &str) -> Result<u64, ErrorCode> {
    let sql = format!("SELECT COALESCE(SUM({column}), 0) FROM candidate_rows");
    let value: i64 = connection
        .query_row(&sql, [], |row| row.get(0))
        .map_err(|_| ErrorCode::Internal)?;
    Ok(u64::try_from(value).unwrap_or(u64::MAX))
}

/// Read one `index_meta` field.
fn stored_meta(connection: &rusqlite::Connection, column: &str) -> Option<bool> {
    let sql = format!("SELECT {column} FROM index_meta WHERE id = 1");
    connection
        .query_row(&sql, [], |row| row.get::<_, i64>(0))
        .ok()
        .map(|value| value != 0)
}

/// Read the stored index metadata.
fn read_meta(connection: &rusqlite::Connection) -> Result<Option<IndexMeta>, IndexIssue> {
    // A valid SQLite file with no schema is a not-yet-built index, not corruption.
    let has_table = connection
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'index_meta'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .map(|count| count > 0)
        .unwrap_or(false);
    if !has_table {
        return Ok(None);
    }
    let result = connection.query_row(
        "SELECT format, name, commit_sha, indexed_at, rows, files, candidates, truncated \
         FROM index_meta WHERE id = 1",
        [],
        |row| {
            Ok(IndexMeta {
                format: row.get(0)?,
                name: row.get(1)?,
                commit: row.get(2)?,
                indexed_at: row.get(3)?,
                rows: u64::try_from(row.get::<_, i64>(4)?).unwrap_or(0),
                files: u64::try_from(row.get::<_, i64>(5)?).unwrap_or(0),
                candidates: u64::try_from(row.get::<_, i64>(6)?).unwrap_or(0),
                truncated: row.get::<_, i64>(7)? != 0,
            })
        },
    );
    match result {
        Ok(meta) => Ok(Some(meta)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(_) => Err(IndexIssue::Corrupt),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reposcrap::detect::{BuildRecord, Candidate, PayloadFile};
    use crate::reposcrap::extract::{Catalog, CatalogTotals, CheckSummary};
    use crate::reposcrap::licence::Licence;

    /// A candidate whose payload is `(relative path, text)`.
    fn candidate(
        id: &str,
        hash: &str,
        payload_path: Option<&str>,
        payload: Vec<(&str, &str)>,
    ) -> Candidate {
        Candidate {
            kind: "crate".to_string(),
            language: "rust".to_string(),
            id: id.to_string(),
            title: id.to_string(),
            summary: "test candidate".to_string(),
            dir: String::new(),
            entry: None,
            entry_points: Vec::new(),
            deps: Vec::new(),
            internal_deps: Vec::new(),
            closure: Vec::new(),
            payload: payload
                .into_iter()
                .map(|(path, text)| PayloadFile {
                    path: path.to_string(),
                    bytes: u64::try_from(text.len()).unwrap_or(0),
                    sha256: None,
                    copied: payload_path.is_some(),
                })
                .collect(),
            files: 1,
            bytes: 0,
            lines: 0,
            tests: 0,
            licence: Licence {
                spdx: None,
                components: Vec::new(),
                status: "none".to_string(),
                source: None,
            },
            index_only: payload_path.is_none(),
            extraction_reason: None,
            payload_path: payload_path.map(str::to_string),
            hash: Some(hash.to_string()),
            build: BuildRecord::default(),
        }
    }

    fn catalog(name: &str, candidates: Vec<Candidate>, commit: &str) -> Catalog {
        Catalog {
            format: "reposcrap-catalog/1".to_string(),
            name: name.to_string(),
            url: "https://example.test/repo".to_string(),
            commit: commit.to_string(),
            branch: "main".to_string(),
            scanned_at: "2026-01-01T00:00:00.000Z".to_string(),
            extracted_at: "2026-01-01T00:00:00.000Z".to_string(),
            policy: "permissive".to_string(),
            max_bytes: 1024,
            checks: CheckSummary::default(),
            totals: CatalogTotals::default(),
            candidates,
            docs: Vec::new(),
            ci: Vec::new(),
            licences: Vec::new(),
            note: None,
            truncated: false,
        }
    }

    fn temp_book() -> tempfile::TempDir {
        tempfile::TempDir::new().expect("temp book")
    }

    fn book<'a>(dir: &'a Path, name: &'a str, commit: &'a str, catalog: &'a Catalog) -> Book<'a> {
        Book {
            name,
            commit,
            book_dir: dir,
            clone_root: dir,
            catalog,
        }
    }

    #[test]
    fn incremental_update_only_rewrites_changed_candidates() {
        let temp = temp_book();
        let payload_a = temp.path().join("scraps/a/payload");
        let payload_b = temp.path().join("scraps/b/payload");
        std::fs::create_dir_all(&payload_a).expect("payload a");
        std::fs::create_dir_all(&payload_b).expect("payload b");
        std::fs::write(payload_a.join("a.rs"), "fn alpha() {}\n").expect("write a");
        std::fs::write(payload_b.join("b.rs"), "fn beta() {}\n").expect("write b");
        let first = catalog(
            "demo",
            vec![
                candidate(
                    "a",
                    "hash-a",
                    Some("scraps/a/payload"),
                    vec![("a.rs", "fn alpha() {}")],
                ),
                candidate(
                    "b",
                    "hash-b",
                    Some("scraps/b/payload"),
                    vec![("b.rs", "fn beta() {}")],
                ),
            ],
            "commit-1",
        );
        let report = write(
            &book(temp.path(), "demo", "commit-1", &first),
            Limits::default(),
            false,
        )
        .expect("first write");
        assert!(report.changed == 2 && !report.recovered);
        assert_eq!(report.rows, 2);

        // Unchanged: the second pass rewrites nothing.
        let second = write(
            &book(temp.path(), "demo", "commit-1", &first),
            Limits::default(),
            false,
        )
        .expect("second write");
        assert_eq!(second.changed, 0);

        // Only candidate `a` changes: candidate `b`'s rows are untouched by the transaction.
        std::fs::write(payload_a.join("a.rs"), "fn gamma() {}\n").expect("rewrite a");
        let mut changed = first.clone();
        changed.candidates[0].hash = Some("hash-a2".to_string());
        let third = write(
            &book(temp.path(), "demo", "commit-1", &changed),
            Limits::default(),
            false,
        )
        .expect("third write");
        assert_eq!(third.changed, 1);
        let (connection, meta) = open_read(temp.path()).expect("open").expect("index");
        assert_eq!(meta.rows, 2);
        let hits = query(&connection, "gamma", &[], 10)
            .expect("query")
            .expect("fts");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].candidate, "a");
    }

    #[test]
    fn corrupt_index_is_quarantined_and_rebuilt() {
        let temp = temp_book();
        let payload = temp.path().join("scraps/a/payload");
        std::fs::create_dir_all(&payload).expect("payload");
        std::fs::write(payload.join("a.rs"), "fn alpha() {}\n").expect("write");
        let catalog = catalog(
            "demo",
            vec![candidate(
                "a",
                "hash-a",
                Some("scraps/a/payload"),
                vec![("a.rs", "fn alpha() {}")],
            )],
            "commit-1",
        );
        write(
            &book(temp.path(), "demo", "commit-1", &catalog),
            Limits::default(),
            false,
        )
        .expect("write");
        // Not a database: the write path quarantines and recreates it.
        std::fs::write(db_path(temp.path()), b"this is not a sqlite database").expect("corrupt");
        let report = write(
            &book(temp.path(), "demo", "commit-1", &catalog),
            Limits::default(),
            true,
        )
        .expect("rebuild");
        assert!(report.recovered);
        let (connection, meta) = open_read(temp.path()).expect("open").expect("index");
        assert_eq!(meta.commit, "commit-1");
        assert!(
            query(&connection, "alpha", &[], 10)
                .expect("query")
                .is_some()
        );
        drop(connection);

        // The read path reports (and quarantines) a corrupt file without rebuilding it.
        std::fs::write(db_path(temp.path()), b"still not a sqlite database").expect("corrupt");
        assert_eq!(open_read(temp.path()).err(), Some(IndexIssue::Corrupt));
        assert!(
            !db_path(temp.path()).is_file(),
            "the corrupt file was renamed away, not silently trusted"
        );
    }

    #[test]
    fn bounds_stop_indexing_and_report_truncation() {
        let temp = temp_book();
        let payload = temp.path().join("payload");
        std::fs::create_dir_all(&payload).expect("payload");
        let text = "line one\nline two\nline three\n";
        std::fs::write(payload.join("a.rs"), text).expect("write");
        let catalog = catalog(
            "demo",
            vec![candidate(
                "a",
                "hash-a",
                Some("payload"),
                vec![("a.rs", text)],
            )],
            "commit-1",
        );
        let limits = Limits {
            max_rows: 1,
            max_files: 10,
            max_line_chars: 8,
        };
        let report = write(
            &book(temp.path(), "demo", "commit-1", &catalog),
            limits,
            false,
        )
        .expect("write");
        assert_eq!(report.rows, 1);
        assert!(report.truncated);
        let (connection, meta) = open_read(temp.path()).expect("open").expect("index");
        assert!(meta.truncated);
        let hits = query(&connection, "one", &[], 10)
            .expect("query")
            .expect("fts");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].text, "line one");
    }

    #[test]
    fn removed_candidates_are_dropped() {
        let temp = temp_book();
        let payload = temp.path().join("scraps/a/payload");
        std::fs::create_dir_all(&payload).expect("payload");
        std::fs::write(payload.join("a.rs"), "fn alpha() {}\n").expect("write");
        let with_a = catalog(
            "demo",
            vec![candidate(
                "a",
                "hash-a",
                Some("scraps/a/payload"),
                vec![("a.rs", "fn alpha() {}")],
            )],
            "commit-1",
        );
        write(
            &book(temp.path(), "demo", "commit-1", &with_a),
            Limits::default(),
            false,
        )
        .expect("write");
        let empty = catalog("demo", Vec::new(), "commit-2");
        let report = write(
            &book(temp.path(), "demo", "commit-2", &empty),
            Limits::default(),
            false,
        )
        .expect("write");
        assert_eq!(report.removed, 1);
        assert_eq!(report.rows, 0);
    }
}
