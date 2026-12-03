//! Code search across scrapbooks: a SQLite FTS5 index with a filesystem linear fallback.
//!
//! What is indexed is exactly what a candidate's catalogue already lists: the payload bytes of a
//! copied candidate, or the pinned clone for an index-only candidate. One row per non-empty line is
//! stored with the scrapbook, candidate id/kind, source path, line number and line text, so a hit
//! always agrees with `catalog.json` — a file the extractor excluded is not silently searchable.
//!
//! Modes:
//!
//! * `fts` (default) — an FTS5 `MATCH` query over the line text, ordered by FTS5's `bm25` rank.
//!   An invalid expression is retried as the quoted tokens joined by `AND` (the old tool's rule).
//! * `scan` — a literal, case-insensitive substring over each line in the filesystem.
//! * `regex` — a Rust regular expression over each line.
//!
//! When SQLite was built without FTS5 (or the index cannot be opened), `fts` answers from the same
//! linear scan and the response reports `fts5: false` / `mode: "scan"` honestly.

use std::collections::BTreeSet;
use std::path::Path;

use codedon_api::ErrorCode;
use codedon_api::{ReposcrapSearchHitView, ReposcrapSearchResponse};
use regex::Regex;

use super::extract::Catalog;
use super::walk;

/// The default result cap.
pub const DEFAULT_LIMIT: u32 = 20;
/// The hard result cap.
pub const MAX_LIMIT: u32 = 1000;
/// The most lines one source file contributes to the index.
const MAX_LINES_PER_FILE: usize = 200_000;
/// The longest line text stored/returned.
const MAX_LINE_CHARS: usize = 400;

/// One scrapbook the searcher may read.
pub struct IndexBook<'a> {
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

/// One search request.
#[derive(Debug, Clone, Default)]
pub struct SearchInput {
    /// The query text.
    pub query: String,
    /// One book name; `None` searches every book.
    pub book: Option<String>,
    /// The extension filter (`rs,py`).
    pub ext: Vec<String>,
    /// The result cap.
    pub limit: Option<u32>,
    /// `fts` | `scan` | `regex`.
    pub mode: Option<String>,
    /// Rebuild the selected books' index before searching.
    pub rebuild: bool,
}

/// Search the selected scrapbooks.
pub fn search(
    index_path: &Path,
    books: &[IndexBook<'_>],
    input: &SearchInput,
) -> Result<ReposcrapSearchResponse, ErrorCode> {
    let limit = input.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let mode = input
        .mode
        .as_deref()
        .unwrap_or("fts")
        .trim()
        .to_ascii_lowercase();
    let mut response = ReposcrapSearchResponse {
        format: codedon_api::REPOSCRAP_SEARCH_FORMAT.to_string(),
        query: input.query.trim().to_string(),
        mode: mode.clone(),
        fts5: false,
        book: input.book.clone(),
        ext: input.ext.clone(),
        limit,
        count: 0,
        results: Vec::new(),
    };
    if response.query.is_empty() {
        // A queryless call is the rebuild-only form the old tool had; it answers zero hits.
        if input.rebuild {
            index_books(index_path, books)?;
        }
        return Ok(response);
    }
    let regex = if mode == "regex" {
        Some(Regex::new(&response.query).map_err(|_| ErrorCode::InvalidQuery)?)
    } else {
        None
    };

    if mode != "scan" && mode != "regex" {
        match search_fts(
            index_path,
            books,
            input,
            &response.query,
            limit,
            input.rebuild,
        ) {
            Ok(Some(mut results)) => {
                response.fts5 = true;
                results.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
                response.count = u64::try_from(results.len()).unwrap_or(u64::MAX);
                response.results = results;
                return Ok(response);
            }
            Ok(None) => {
                // SQLite has no FTS5 in this build: fall back to the linear scan.
                response.mode = "scan".to_string();
            }
            Err(ErrorCode::InvalidQuery) => {
                // The FTS expression could not be repaired; the scan still answers.
                response.mode = "scan".to_string();
            }
            Err(error) => return Err(error),
        }
    }
    let results = scan_files(books, input, &response.query, regex.as_ref(), limit)?;
    response.count = u64::try_from(results.len()).unwrap_or(u64::MAX);
    response.results = results;
    Ok(response)
}

/// Rebuild one book's index rows (used by refresh so the index follows the pin).
pub fn reindex_book(index_path: &Path, book: &IndexBook<'_>) -> Result<(), ErrorCode> {
    let Ok(mut connection) = open(index_path) else {
        // A missing index is not an error for a refresh: the next search builds it on demand.
        return Ok(());
    };
    ensure_schema(&mut connection)?;
    write_book(&mut connection, book)
}

/// Open (and create) the index database.
fn open(path: &Path) -> Result<rusqlite::Connection, ErrorCode> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|_| ErrorCode::Internal)?;
    }
    rusqlite::Connection::open(path).map_err(|_| ErrorCode::Internal)
}

/// Create the two objects the index needs; the FTS5 table creation is the capability probe.
fn ensure_schema(connection: &mut rusqlite::Connection) -> Result<(), ErrorCode> {
    connection
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS books (
                name TEXT PRIMARY KEY,
                commit_sha TEXT NOT NULL,
                indexed_at TEXT NOT NULL,
                row_count INTEGER NOT NULL
            );
            CREATE VIRTUAL TABLE IF NOT EXISTS lines USING fts5(
                repo UNINDEXED, candidate UNINDEXED, kind UNINDEXED, path UNINDEXED,
                payload_path UNINDEXED, line UNINDEXED, text,
                tokenize = 'unicode61 remove_diacritics 2'
            );",
        )
        .map_err(|_| ErrorCode::Internal)
}

/// Index the selected books (rebuild or stale).
fn index_books(index_path: &Path, books: &[IndexBook<'_>]) -> Result<(), ErrorCode> {
    let mut connection = open(index_path)?;
    ensure_schema(&mut connection)?;
    for book in books {
        write_book(&mut connection, book)?;
    }
    Ok(())
}

/// Replace one book's rows with the catalogue's current files.
fn write_book(
    connection: &mut rusqlite::Connection,
    book: &IndexBook<'_>,
) -> Result<(), ErrorCode> {
    let transaction = connection.transaction().map_err(|_| ErrorCode::Internal)?;
    transaction
        .execute("DELETE FROM lines WHERE repo = ?1", [book.name])
        .map_err(|_| ErrorCode::Internal)?;
    transaction
        .execute("DELETE FROM books WHERE name = ?1", [book.name])
        .map_err(|_| ErrorCode::Internal)?;
    let mut rows = 0u64;
    {
        let mut insert = transaction
            .prepare(
                "INSERT INTO lines (repo, candidate, kind, path, payload_path, line, text) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )
            .map_err(|_| ErrorCode::Internal)?;
        for candidate in &book.catalog.candidates {
            for file in &candidate.payload {
                let Some((path, text)) = read_indexed_file(book, candidate, &file.path) else {
                    continue;
                };
                if candidate.payload.len() > walk::MAX_PAYLOAD_FILES {
                    continue;
                }
                for (index, line) in text.lines().take(MAX_LINES_PER_FILE).enumerate() {
                    if line.trim().is_empty() {
                        continue;
                    }
                    let line_number = i64::try_from(index + 1).unwrap_or(i64::MAX);
                    let line_text: String = line.chars().take(MAX_LINE_CHARS).collect();
                    insert
                        .execute(rusqlite::params![
                            book.name,
                            candidate.id,
                            candidate.kind,
                            path,
                            candidate.payload_path,
                            line_number,
                            line_text,
                        ])
                        .map_err(|_| ErrorCode::Internal)?;
                    rows += 1;
                }
            }
        }
    }
    transaction
        .execute(
            "INSERT INTO books (name, commit_sha, indexed_at, row_count) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![
                book.name,
                book.commit,
                crate::b3::now().format(),
                i64::try_from(rows).unwrap_or(i64::MAX)
            ],
        )
        .map_err(|_| ErrorCode::Internal)?;
    transaction.commit().map_err(|_| ErrorCode::Internal)
}

/// The path and text of one catalogued file: payload bytes when copied, the clone otherwise.
fn read_indexed_file(
    book: &IndexBook<'_>,
    candidate: &super::detect::Candidate,
    relative: &str,
) -> Option<(String, String)> {
    let path = if let Some(payload) = candidate.payload_path.as_deref() {
        book.book_dir.join(payload).join(relative)
    } else {
        book.clone_root.join(relative)
    };
    let text = walk::read_text(&path, relative)?;
    Some((relative.to_string(), text))
}

/// The FTS5 query path. `Ok(None)` means this SQLite has no FTS5.
fn search_fts(
    index_path: &Path,
    books: &[IndexBook<'_>],
    input: &SearchInput,
    query: &str,
    limit: u32,
    rebuild: bool,
) -> Result<Option<Vec<ReposcrapSearchHitView>>, ErrorCode> {
    let Ok(mut connection) = open(index_path) else {
        return Ok(None);
    };
    if ensure_schema(&mut connection).is_err() {
        return Ok(None);
    }
    for book in books {
        let recorded: Option<String> = connection
            .query_row(
                "SELECT commit_sha FROM books WHERE name = ?1",
                [book.name],
                |row| row.get(0),
            )
            .ok();
        if (rebuild || recorded.as_deref() != Some(book.commit))
            && write_book(&mut connection, book).is_err()
        {
            return Ok(None);
        }
    }
    let Some(mut results) = fts_query(&connection, input, query, limit)? else {
        return Ok(None);
    };
    results.sort_by(|left, right| {
        left.score
            .partial_cmp(&right.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.book.cmp(&right.book))
            .then_with(|| left.candidate.cmp(&right.candidate))
            .then_with(|| left.path.cmp(&right.path))
            .then_with(|| left.line.cmp(&right.line))
    });
    Ok(Some(results))
}

/// Execute one FTS5 query, retrying the quoted-token form once.
fn fts_query(
    connection: &rusqlite::Connection,
    input: &SearchInput,
    query: &str,
    limit: u32,
) -> Result<Option<Vec<ReposcrapSearchHitView>>, ErrorCode> {
    let attempt = |expression: &str| {
        let mut parameters: Vec<rusqlite::types::Value> = vec![
            rusqlite::types::Value::Text(expression.to_string()),
            rusqlite::types::Value::Integer(i64::from(limit)),
        ];
        let mut sql = String::from(
            "SELECT repo, candidate, kind, path, payload_path, line, text, bm25(lines) FROM lines \
             WHERE lines MATCH ?1",
        );
        if let Some(book) = input.book.as_deref() {
            parameters.push(rusqlite::types::Value::Text(book.to_string()));
            sql.push_str(&format!(" AND repo = ?{}", parameters.len()));
        }
        for ext in &input.ext {
            parameters.push(rusqlite::types::Value::Text(format!("%.{ext}")));
            sql.push_str(&format!(" AND path LIKE ?{}", parameters.len()));
        }
        sql.push_str(" ORDER BY bm25(lines) LIMIT ?2");
        let mut statement = connection.prepare(&sql)?;
        let mut rows = statement.query(rusqlite::params_from_iter(parameters.iter()))?;
        let mut results = Vec::new();
        while let Some(row) = rows.next()? {
            let book: String = row.get(0)?;
            let candidate: String = row.get(1)?;
            let kind: String = row.get(2)?;
            let path: String = row.get(3)?;
            let payload_path: Option<String> = row.get(4)?;
            let line: i64 = row.get(5)?;
            let text: String = row.get(6)?;
            let score: f64 = row.get(7)?;
            results.push(ReposcrapSearchHitView {
                book,
                candidate,
                kind,
                path,
                payload_path,
                line: u64::try_from(line).unwrap_or(0),
                text: text.chars().take(MAX_LINE_CHARS).collect(),
                score,
            });
        }
        Ok::<_, rusqlite::Error>(results)
    };
    match attempt(query) {
        Ok(results) => Ok(Some(results)),
        Err(_) => {
            let quoted = quote_tokens(query);
            match attempt(&quoted) {
                Ok(results) => Ok(Some(results)),
                Err(_) => Ok(None),
            }
        }
    }
}
/// Quote the word tokens of an invalid FTS expression and `AND` them (the old tool's retry).
fn quote_tokens(query: &str) -> String {
    let tokens: Vec<String> = query
        .split(|character: char| !(character.is_alphanumeric() || character == '_'))
        .filter(|token| !token.is_empty())
        .map(|token| format!("\"{token}\""))
        .collect();
    if tokens.is_empty() {
        "\"\"".to_string()
    } else {
        tokens.join(" AND ")
    }
}

/// The linear filesystem fallback.
fn scan_files(
    books: &[IndexBook<'_>],
    input: &SearchInput,
    query: &str,
    regex: Option<&Regex>,
    limit: u32,
) -> Result<Vec<ReposcrapSearchHitView>, ErrorCode> {
    let needle = query.to_ascii_lowercase();
    let extensions: BTreeSet<String> = input
        .ext
        .iter()
        .map(|ext| ext.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|ext| !ext.is_empty())
        .collect();
    let mut results = Vec::new();
    'books: for book in books {
        for candidate in &book.catalog.candidates {
            for file in &candidate.payload {
                if !extensions.is_empty() {
                    let Some(extension) = file.path.rsplit('.').next() else {
                        continue;
                    };
                    if !extensions.contains(&extension.to_ascii_lowercase()) {
                        continue;
                    }
                }
                let Some((path, text)) = read_indexed_file(book, candidate, &file.path) else {
                    continue;
                };
                for (index, line) in text.lines().take(MAX_LINES_PER_FILE).enumerate() {
                    let matches = match regex {
                        Some(regex) => regex.is_match(line),
                        None => line.to_ascii_lowercase().contains(&needle),
                    };
                    if !matches {
                        continue;
                    }
                    results.push(ReposcrapSearchHitView {
                        book: book.name.to_string(),
                        candidate: candidate.id.clone(),
                        kind: candidate.kind.clone(),
                        path: path.clone(),
                        payload_path: candidate.payload_path.clone(),
                        line: u64::try_from(index + 1).unwrap_or(u64::MAX),
                        text: line.chars().take(MAX_LINE_CHARS).collect(),
                        score: 0.0,
                    });
                    if results.len() >= usize::try_from(limit).unwrap_or(usize::MAX) {
                        break 'books;
                    }
                }
            }
        }
    }
    Ok(results)
}
