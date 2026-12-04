//! Code search across scrapbooks: reads each book's persisted SQLite FTS5 index, with a bounded
//! filesystem linear fallback for a book whose index is missing, stale or corrupt.
//!
//! What is indexed is exactly what a candidate's catalogue already lists: the payload bytes of a
//! copied candidate, or the pinned clone for an index-only candidate. One row per non-empty line is
//! stored with the candidate id/kind, source path, line number and line text, so a hit always
//! agrees with `catalog.json` — a file the extractor excluded is not silently searchable.
//!
//! Modes:
//!
//! * `fts` (default) — an FTS5 `MATCH` query over the line text, ordered by FTS5's `bm25` rank.
//!   An invalid expression is retried as the quoted tokens joined by `AND` (the old tool's rule).
//! * `scan` — a literal, case-insensitive substring over each line in the filesystem.
//! * `regex` — a Rust regular expression over each line.
//!
//! A search never rebuilds an index implicitly (that is what made the first implementation block
//! on the search path): a book whose index cannot answer is scanned linearly for that call, and the
//! response reports `fts5: false` / `mode: "scan"` honestly. `rebuild: true` is the explicit
//! compatibility form that rebuilds the selected books first; the UI's **Refresh index** button
//! uses the durable `reindex` job instead.

use std::collections::BTreeSet;

use codedon_api::ErrorCode;
use codedon_api::{ReposcrapSearchHitView, ReposcrapSearchResponse};
use regex::Regex;

use super::index;
use super::index::Book;
use super::walk;

/// The default result cap.
pub const DEFAULT_LIMIT: u32 = 20;
/// The hard result cap.
pub const MAX_LIMIT: u32 = 1000;
/// The longest line text returned (the same bound the index stores).
pub const MAX_LINE_CHARS: usize = index::DEFAULT_MAX_LINE_CHARS;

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

/// One raw FTS hit (before the book name is attached).
pub(super) struct Hit {
    pub candidate: String,
    pub kind: String,
    pub path: String,
    pub payload_path: Option<String>,
    pub line: u64,
    pub text: String,
    pub score: f64,
}

/// Search the selected scrapbooks.
pub fn search(
    books: &[Book<'_>],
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
            rebuild_books(books)?;
        }
        return Ok(response);
    }
    let regex = if mode == "regex" {
        Some(Regex::new(&response.query).map_err(|_| ErrorCode::InvalidQuery)?)
    } else {
        None
    };

    if mode != "scan" && mode != "regex" {
        let mut indexed: Vec<ReposcrapSearchHitView> = Vec::new();
        let mut scanned: Vec<ReposcrapSearchHitView> = Vec::new();
        let mut used_fts = false;
        for book in books {
            match fts_book(book, input, limit)? {
                Some(hits) => {
                    used_fts = true;
                    indexed.extend(hits);
                }
                None => scanned.extend(scan_book(book, input, &response.query, None, limit)?),
            }
        }
        if used_fts {
            indexed.extend(scanned);
            sort_hits(&mut indexed);
            indexed.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
            response.fts5 = true;
            response.count = u64::try_from(indexed.len()).unwrap_or(u64::MAX);
            response.results = indexed;
            return Ok(response);
        }
        // No book had a usable index: the linear scan answers every selected book.
        let results = scan_books(books, input, &response.query, None, limit)?;
        response.mode = "scan".to_string();
        response.count = u64::try_from(results.len()).unwrap_or(u64::MAX);
        response.results = results;
        return Ok(response);
    }
    let results = scan_books(books, input, &response.query, regex.as_ref(), limit)?;
    response.count = u64::try_from(results.len()).unwrap_or(u64::MAX);
    response.results = results;
    Ok(response)
}

/// Sort hits by bm25 score (lower is better), then deterministically by every identity field.
fn sort_hits(hits: &mut [ReposcrapSearchHitView]) {
    hits.sort_by(|left, right| {
        left.score
            .partial_cmp(&right.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.book.cmp(&right.book))
            .then_with(|| left.candidate.cmp(&right.candidate))
            .then_with(|| left.path.cmp(&right.path))
            .then_with(|| left.line.cmp(&right.line))
    });
}

/// Explicitly rebuild the selected books' indexes (the `rebuild: true` compatibility form).
fn rebuild_books(books: &[Book<'_>]) -> Result<(), ErrorCode> {
    for book in books {
        let report = index::write(book, index::Limits::default(), true)?;
        super::record_index(book.book_dir, &report)?;
    }
    Ok(())
}

/// Query one book's stored index. `Ok(None)` means the book has no usable index for this commit.
fn fts_book(
    book: &Book<'_>,
    input: &SearchInput,
    limit: u32,
) -> Result<Option<Vec<ReposcrapSearchHitView>>, ErrorCode> {
    if input.rebuild
        && let Ok(report) = index::write(book, index::Limits::default(), true)
    {
        let _ = super::record_index(book.book_dir, &report);
    }
    let opened = match index::open_read(book.book_dir) {
        Ok(Some(opened)) => opened,
        Ok(None) => return Ok(None),
        Err(index::IndexIssue::Corrupt) => {
            super::note_index_corrupt(book.book_dir);
            return Ok(None);
        }
        Err(_) => return Ok(None),
    };
    let (connection, meta) = opened;
    if meta.commit != book.commit {
        // Built from another pin: the linear scan is the honest answer until a reindex runs.
        return Ok(None);
    }
    let extensions = normalised_extensions(input);
    let Some(hits) = index::query(&connection, &input.query, &extensions, limit)? else {
        return Ok(None);
    };
    Ok(Some(
        hits.into_iter()
            .map(|hit| ReposcrapSearchHitView {
                book: book.name.to_string(),
                candidate: hit.candidate,
                kind: hit.kind,
                path: hit.path,
                payload_path: hit.payload_path,
                line: hit.line,
                text: hit.text.chars().take(MAX_LINE_CHARS).collect(),
                score: hit.score,
            })
            .collect(),
    ))
}

/// The normalised extension filter (`rs`, not `.rs`).
fn normalised_extensions(input: &SearchInput) -> Vec<String> {
    input
        .ext
        .iter()
        .map(|ext| ext.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|ext| {
            !ext.is_empty()
                && ext
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric())
        })
        .collect()
}

/// The linear filesystem fallback over every selected book.
fn scan_books(
    books: &[Book<'_>],
    input: &SearchInput,
    query: &str,
    regex: Option<&Regex>,
    limit: u32,
) -> Result<Vec<ReposcrapSearchHitView>, ErrorCode> {
    let mut results = Vec::new();
    for book in books {
        results.extend(scan_book(book, input, query, regex, limit)?);
        if results.len() >= usize::try_from(limit).unwrap_or(usize::MAX) {
            break;
        }
    }
    Ok(results)
}

/// The linear filesystem fallback over one book.
fn scan_book(
    book: &Book<'_>,
    input: &SearchInput,
    query: &str,
    regex: Option<&Regex>,
    limit: u32,
) -> Result<Vec<ReposcrapSearchHitView>, ErrorCode> {
    let needle = query.to_ascii_lowercase();
    let extensions: BTreeSet<String> = normalised_extensions(input).into_iter().collect();
    let mut results = Vec::new();
    'candidates: for candidate in &book.catalog.candidates {
        for file in &candidate.payload {
            if !extensions.is_empty() {
                let Some(extension) = file.path.rsplit('.').next() else {
                    continue;
                };
                if !extensions.contains(&extension.to_ascii_lowercase()) {
                    continue;
                }
            }
            let path = if let Some(payload) = candidate.payload_path.as_deref() {
                book.book_dir.join(payload).join(&file.path)
            } else {
                book.clone_root.join(&file.path)
            };
            let Some(text) = walk::read_text(&path, &file.path) else {
                continue;
            };
            for (index, line) in text.lines().enumerate() {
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
                    path: file.path.clone(),
                    payload_path: candidate.payload_path.clone(),
                    line: u64::try_from(index + 1).unwrap_or(u64::MAX),
                    text: line.chars().take(MAX_LINE_CHARS).collect(),
                    score: 0.0,
                });
                if results.len() >= usize::try_from(limit).unwrap_or(usize::MAX) {
                    break 'candidates;
                }
            }
        }
    }
    Ok(results)
}

/// Quote the word tokens of an invalid FTS expression and `AND` them (the old tool's retry).
pub(super) fn quote_tokens(query: &str) -> String {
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
