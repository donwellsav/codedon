//! The **pure** query layer: `QuerySpec` → FTS5 `MATCH` expression, ranking parameters, caps,
//! path filters, and the snippet arithmetic.
//!
//! Nothing in this module touches the filesystem, the clock or SQLite: it takes a request-shaped
//! value and returns a string/struct. That is what makes the search goldens deterministic
//! (architecture §3.2 rule 5, V1; research E86), and it is where the FTS5 escaping lives — the
//! one thing an agent writes wrong, per the research record (§3.2: "the escaping rules … are
//! exactly the kind of thing an agent writes wrong").
//!
//! ## The three surfaces, one builder
//!
//! | surface | builder | table | ranking |
//! | --- | --- | --- | --- |
//! | content | [`build_match`] | `body` | `bm25(body, path_weight, body_weight)` |
//! | symbol | [`build_symbol_match`] | `names` | exact > prefix > tokenized, kind boost |
//! | quick open | [`trigram_expression`] / [`glob_to_like`] | `paths` / `files.path` | TS view-model |
//!
//! ## Rules that are tested
//!
//! - no term can escape quoting: every term goes through [`fts_phrase`], which wraps it in double
//!   quotes and doubles embedded quotes; a term containing `"`, `*`, `(`, `AND` or `-` is data;
//! - a query is never empty and never unbounded: [`QuerySpec::normalized`] rejects an empty term
//!   list and clamps the limit to `1..=MAX_LIMIT_FILES`;
//! - the glob filter is a **bound LIKE parameter**, never concatenated SQL: [`glob_to_like`]
//!   translates `*`/`?` and escapes `%`/`_`/`\`, and the caller always passes `ESCAPE '\'`;
//! - `phrase` mode joins the terms into one FTS5 phrase (so `"unsafe fn"` is contiguous), `all`
//!   is `AND`, `any` is `OR`.

use std::fmt;

/// The maximum number of file hits a single content search may return.
pub const MAX_LIMIT_FILES: u16 = 100;
/// The default page size for content search (the UI shows 20; 50 buys one scroll without a trip).
pub const DEFAULT_LIMIT_FILES: u16 = 50;
/// The symbol-search page cap.
pub const MAX_LIMIT_SYMBOLS: u16 = 100;
/// The quick-open candidate cap (the UI ranks them; research E88).
pub const MAX_LIMIT_PATHS: u16 = 200;
/// `total_hits` is exact up to this many matches and reported as `>= N` beyond it.
pub const MAX_TOTAL_HITS: u32 = 10_000;
/// Snippets built per file (the visible page is 20 files; 3 lines each is the palette's shape).
pub const MAX_SNIPPETS_PER_FILE: usize = 3;
/// The longest preview string, in UTF-16 code units.
pub const PREVIEW_UTF16_MAX: usize = 240;
/// The `bm25` weight of the `path` column in the `body` table: a file-name hit outranks a comment.
pub const BODY_PATH_WEIGHT: f64 = 8.0;
/// The `bm25` weight of the source-text column.
pub const BODY_BODY_WEIGHT: f64 = 1.0;
/// The exact-name boost for symbol ranking (added to the negated `bm25` score).
pub const SYMBOL_EXACT_BOOST: f64 = 10.0;
/// The boost for definition kinds a programmer searches for first.
pub const SYMBOL_KIND_BOOST: f64 = 1.0;
/// The most terms one query may carry (a keystroke burst is one search; research E94).
pub const MAX_TERMS: usize = 8;
/// The longest single term accepted, in characters.
pub const MAX_TERM_CHARS: usize = 128;
/// The longest accepted query text, in characters.
pub const MAX_QUERY_CHARS: usize = 512;
/// The minimum query length for the trigram path index (a trigram needs 3 characters).
pub const TRIGRAM_MIN_CHARS: usize = 3;
/// The most context lines a snippet may carry on one side (the UI offers 0–5).
pub const MAX_CONTEXT_LINES: u8 = 5;

/// Which FTS5 table a query targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchTarget {
    /// `body`: paths + source text (`unicode61`).
    /// `names`: symbol names (`tokenchars '_$'`).
    Content,
    /// `names`: symbol names, identifiers preserved.
    Symbol,
}

impl SearchTarget {
    /// The wire/telemetry name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Content => "content",
            Self::Symbol => "symbol",
        }
    }
}

/// How the terms combine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SearchMode {
    /// Every term must match (FTS5 implicit conjunction).
    #[default]
    All,
    /// Any term may match.
    Any,
    /// The terms are one contiguous phrase.
    Phrase,
}

impl SearchMode {
    /// The wire name (`all`/`any`/`phrase`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Any => "any",
            Self::Phrase => "phrase",
        }
    }

    /// Parse the wire name. Unknown values fail closed.
    pub fn parse(text: &str) -> Result<Self, QueryError> {
        match text {
            "all" => Ok(Self::All),
            "any" => Ok(Self::Any),
            "phrase" => Ok(Self::Phrase),
            other => Err(QueryError::UnknownMode(other.to_string())),
        }
    }
}

/// A validated search request: what the store needs to build one statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuerySpec {
    /// The terms after [`QuerySpec::normalized`] (never empty, never longer than the caps).
    pub terms: Vec<String>,
    /// How the terms combine.
    pub mode: SearchMode,
    /// Expand identifier-shaped terms as prefixes (`parse_doc` → `"parse_doc"*`).
    pub prefix: bool,
    /// Language ids to keep (`["rust", "typescript"]`), empty = all.
    pub langs: Vec<String>,
    /// A workspace-relative glob (`src/**/*.rs`) to keep, translated for LIKE by [`glob_to_like`].
    pub path_glob: Option<String>,
    /// A workspace-relative glob to exclude (`target/**`), translated for LIKE by [`glob_to_like`].
    pub exclude_glob: Option<String>,
    /// Context lines shown before/after a content snippet (`0` = the matched line only, cap 5).
    pub context_lines: u8,
    /// The page size, clamped to `1..=MAX_LIMIT_FILES` (or the symbol/path cap by the caller).
    pub limit: u16,
    /// Case-sensitive snippet matching (FTS5 itself is always case-insensitive).
    pub case_sensitive: bool,
}

impl QuerySpec {
    /// Build a spec with the defaults (all-terms mode, no filters, default page size).
    #[must_use]
    pub fn new(terms: Vec<String>) -> Self {
        Self {
            terms,
            mode: SearchMode::All,
            prefix: false,
            langs: Vec::new(),
            path_glob: None,
            exclude_glob: None,
            context_lines: 0,
            limit: DEFAULT_LIMIT_FILES,
            case_sensitive: false,
        }
    }

    /// Set the combination mode.
    #[must_use]
    pub fn with_mode(mut self, mode: SearchMode) -> Self {
        self.mode = mode;
        self
    }

    /// Enable or disable prefix expansion.
    #[must_use]
    pub fn with_prefix(mut self, prefix: bool) -> Self {
        self.prefix = prefix;
        self
    }

    /// Set the language filter.
    #[must_use]
    pub fn with_langs(mut self, langs: Vec<String>) -> Self {
        self.langs = langs;
        self
    }

    /// Set the path glob filter (the raw glob; the store translates it with [`glob_to_like`]).
    #[must_use]
    pub fn with_path_glob(mut self, glob: Option<String>) -> Self {
        self.path_glob = glob;
        self
    }

    /// Set the exclude glob filter (the raw glob; the store translates it with [`glob_to_like`]).
    #[must_use]
    pub fn with_exclude_glob(mut self, glob: Option<String>) -> Self {
        self.exclude_glob = glob;
        self
    }

    /// Set how many context lines a snippet carries before/after the matched line.
    #[must_use]
    pub fn with_context_lines(mut self, context_lines: u8) -> Self {
        self.context_lines = context_lines;
        self
    }

    /// Set the page size (clamped by [`QuerySpec::normalized`]).
    #[must_use]
    pub fn with_limit(mut self, limit: u16) -> Self {
        self.limit = limit;
        self
    }

    /// Set case-sensitive snippet matching.
    #[must_use]
    pub fn with_case_sensitive(mut self, case_sensitive: bool) -> Self {
        self.case_sensitive = case_sensitive;
        self
    }

    /// Validate and normalise: trim, drop empty terms, cap counts/lengths, clamp the limit.
    ///
    /// This is the only constructor the store accepts, so "a query is never empty and never
    /// unbounded" is a property of the type, not a convention at the call site.
    pub fn normalized(&self) -> Result<Self, QueryError> {
        let mut terms = Vec::with_capacity(self.terms.len());
        for raw in &self.terms {
            let term = raw.trim();
            if term.is_empty() {
                continue;
            }
            if term.chars().count() > MAX_TERM_CHARS {
                return Err(QueryError::TermTooLong {
                    limit: MAX_TERM_CHARS,
                });
            }
            if terms.len() >= MAX_TERMS {
                return Err(QueryError::TooManyTerms { limit: MAX_TERMS });
            }
            terms.push(term.to_string());
        }
        if terms.is_empty() {
            return Err(QueryError::EmptyQuery);
        }
        let total: usize = terms.iter().map(|term| term.chars().count()).sum();
        if total > MAX_QUERY_CHARS {
            return Err(QueryError::QueryTooLong {
                limit: MAX_QUERY_CHARS,
            });
        }
        let mut langs: Vec<String> = self
            .langs
            .iter()
            .map(|lang| lang.trim().to_ascii_lowercase())
            .filter(|lang| !lang.is_empty() && lang.len() <= 40)
            .collect();
        langs.sort();
        langs.dedup();
        if langs.len() > 32 {
            return Err(QueryError::TooManyLanguages { limit: 32 });
        }
        let path_glob = self
            .path_glob
            .as_ref()
            .map(|glob| glob.trim().to_string())
            .filter(|glob| !glob.is_empty());
        if let Some(glob) = &path_glob
            && glob.chars().count() > 512
        {
            return Err(QueryError::GlobTooLong { limit: 512 });
        }
        let exclude_glob = self
            .exclude_glob
            .as_ref()
            .map(|glob| glob.trim().to_string())
            .filter(|glob| !glob.is_empty());
        if let Some(glob) = &exclude_glob
            && glob.chars().count() > 512
        {
            return Err(QueryError::GlobTooLong { limit: 512 });
        }
        Ok(Self {
            terms,
            mode: self.mode,
            prefix: self.prefix,
            langs,
            path_glob,
            exclude_glob,
            context_lines: self.context_lines.min(MAX_CONTEXT_LINES),
            limit: self.limit.clamp(1, MAX_LIMIT_FILES),
            case_sensitive: self.case_sensitive,
        })
    }

    /// The quick-open length rule: a 1-character query is "recent files", not a path search.
    #[must_use]
    pub fn is_path_short(&self) -> bool {
        self.terms
            .iter()
            .map(|term| term.chars().count())
            .sum::<usize>()
            < TRIGRAM_MIN_CHARS
    }
}

/// A validated query error; `search_query_invalid` on the wire.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum QueryError {
    /// Nothing but whitespace was submitted.
    #[error("the search query is empty")]
    EmptyQuery,
    /// More terms than [`MAX_TERMS`].
    #[error("the query has more than {limit} terms")]
    TooManyTerms {
        /// The cap.
        limit: usize,
    },
    /// One term longer than [`MAX_TERM_CHARS`].
    #[error("a query term is longer than {limit} characters")]
    TermTooLong {
        /// The cap.
        limit: usize,
    },
    /// The whole query longer than [`MAX_QUERY_CHARS`].
    #[error("the query is longer than {limit} characters")]
    QueryTooLong {
        /// The cap.
        limit: usize,
    },
    /// More than 32 language ids.
    #[error("more than {limit} language filters")]
    TooManyLanguages {
        /// The cap.
        limit: usize,
    },
    /// A path glob longer than 512 characters.
    #[error("the path glob is longer than {limit} characters")]
    GlobTooLong {
        /// The cap.
        limit: usize,
    },
    /// An unknown `mode` value.
    #[error("unknown search mode `{0}`")]
    UnknownMode(String),
    /// A regular expression that the bounded content fallback refused to compile.
    #[error("invalid regular expression: {0}")]
    InvalidRegex(String),
}
impl QueryError {
    /// The stable code (`search_query_invalid`).
    #[must_use]
    pub const fn code(&self) -> &'static str {
        "search_query_invalid"
    }
}

/// Render one term as an FTS5 string literal: `"..."`, with embedded quotes doubled.
///
/// A term is **data**, never syntax: `-`, `*`, `(`, `)`, `AND`, `NEAR` and `"` inside it are
/// literal characters after this function. `*` is never emitted here — prefix expansion is the
/// caller's explicit decision ([`build_match`] / [`build_symbol_match`]).
#[must_use]
pub fn fts_phrase(term: &str) -> String {
    let mut out = String::with_capacity(term.len() + 2);
    out.push('"');
    for character in term.chars() {
        if character == '"' {
            out.push('"');
        }
        out.push(character);
    }
    out.push('"');
    out
}

/// One term plus its FTS5 literal, with prefix expansion applied when requested.
fn term_literal(term: &str, prefix: bool) -> String {
    let mut literal = fts_phrase(term);
    if prefix && !term.chars().all(|character| character.is_whitespace()) {
        literal.push('*');
    }
    literal
}

/// Build the `MATCH` expression for the `body` FTS5 table.
///
/// `phrase` mode is one quoted phrase (terms joined by a space); `all` is `AND`; `any` is `OR`.
/// Prefix expansion in `phrase` mode applies to the phrase as a whole (FTS5 applies `*` to the
/// final token of a phrase), which is the behaviour a typeahead wants.
#[must_use]
pub fn build_match(spec: &QuerySpec) -> String {
    match spec.mode {
        SearchMode::Phrase => {
            let joined = spec.terms.join(" ");
            term_literal(&joined, spec.prefix)
        }
        SearchMode::All => spec
            .terms
            .iter()
            .map(|term| term_literal(term, spec.prefix))
            .collect::<Vec<_>>()
            .join(" AND "),
        SearchMode::Any => spec
            .terms
            .iter()
            .map(|term| term_literal(term, spec.prefix))
            .collect::<Vec<_>>()
            .join(" OR "),
    }
}

/// Build the `MATCH` expression for the `names` FTS5 table (symbol search).
///
/// An identifier-shaped term is broadened to `("exact") OR ("exact"*)` so an exact name always
/// ranks above a prefix candidate; the ranking boost itself is [`SYMBOL_EXACT_BOOST`]. Non-exact
/// terms keep the query mode's combination.
#[must_use]
pub fn build_symbol_match(spec: &QuerySpec) -> String {
    if !spec.prefix || spec.mode == SearchMode::Phrase || spec.terms.len() != 1 {
        return build_match(spec);
    }
    let term = &spec.terms[0];
    let exact = fts_phrase(term);
    let prefix = term_literal(term, true);
    format!("({exact}) OR ({prefix})")
}

/// Translate a workspace-relative glob into a SQL `LIKE` pattern for `files.path`.
///
/// `*` → `%`, `?` → `_`; `%`, `_` and `\` in the glob are escaped with `\`. The caller **must**
/// pass `ESCAPE '\'` and bind the result, never concatenate it into SQL. `**` collapses to `%`
/// (`**/*.rs` and `*.rs` both mean "any path ending in .rs" at this layer; the engine's UI shows
/// the matcher it actually used).
#[must_use]
pub fn glob_to_like(glob: &str) -> String {
    let mut out = String::with_capacity(glob.len() + 2);
    let mut chars = glob.chars().peekable();
    while let Some(character) = chars.next() {
        match character {
            '*' => {
                while chars.peek() == Some(&'*') {
                    let _ = chars.next();
                }
                out.push('%');
            }
            '?' => out.push('_'),
            '%' | '_' | '\\' => {
                out.push('\\');
                out.push(character);
            }
            other => out.push(other),
        }
    }
    out
}

/// Build the FTS5 expression for the trigram `paths` table, or `None` when the query is shorter
/// than a trigram (the caller then uses the `LIKE` fallback).
///
/// The query is one quoted phrase: the trigram tokenizer matches it as a substring, which is what
/// "open a file called *handler*" means.
#[must_use]
pub fn trigram_expression(spec: &QuerySpec) -> Option<String> {
    let text = spec.terms.join(" ");
    if text.chars().count() < TRIGRAM_MIN_CHARS {
        return None;
    }
    Some(fts_phrase(&text))
}

/// The negation of an FTS5 `bm25()` value: higher is better, so the wire's `score` sorts descending
/// while the SQL orders `bm25(...)` ascending.
#[must_use]
pub fn score_from_bm25(bm25: f64) -> f64 {
    -bm25
}

/// One match position inside a file, with the line/column the UI needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatchSpan {
    /// Byte offset of the match start in the file's text.
    pub byte_start: usize,
    /// Byte offset one past the match end.
    pub byte_end: usize,
    /// Zero-based line index.
    pub line: u32,
    /// UTF-16 code-unit column within that line.
    pub column_utf16: u32,
}

/// One bounded re-read snippet, in the wire's shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snippet {
    /// One-based line number of the first match in the snippet.
    pub line: u32,
    /// UTF-16 column of the first match on that line.
    pub column_utf16: u32,
    /// UTF-16 ranges of the matched terms inside [`Snippet::preview`].
    pub ranges: Vec<u16>,
    /// The bounded preview text (at most [`PREVIEW_UTF16_MAX`] UTF-16 units, `…` when clipped).
    pub preview: String,
    /// The context lines before the matched line (`context_lines` on the request), oldest first.
    pub context_before: Vec<String>,
    /// The context lines after the matched line, in file order.
    pub context_after: Vec<String>,
}

/// Find the first `cap` matches of a spec's terms in a text, with line/UTF-16 positions.
///
/// Matching is the same tokenizer *policy* as the FTS tables at the level the UI can see: terms are
/// matched as case-insensitive substrings (for `remove_diacritics` we do not fold accents here —
/// the snippet is a display aid, the index is the authority), phrase mode requires the terms
/// contiguous, and overlapping occurrences are not double counted.
///
/// This is a pure function of `(spec, text)`; the store never exposes file text.
#[must_use]
pub fn find_matches(spec: &QuerySpec, text: &str, cap: usize) -> Vec<MatchSpan> {
    if cap == 0 || text.is_empty() {
        return Vec::new();
    }
    let needle_terms: Vec<String> = match spec.mode {
        SearchMode::Phrase => vec![spec.terms.join(" ")],
        SearchMode::All | SearchMode::Any => spec.terms.clone(),
    };
    let haystack: String = if spec.case_sensitive {
        text.to_string()
    } else {
        text.to_lowercase()
    };
    let mut spans: Vec<MatchSpan> = Vec::new();
    // Line starts, so each match's line/UTF-16 column is O(log lines).
    let mut line_starts: Vec<usize> = vec![0];
    for (offset, byte) in text.bytes().enumerate() {
        if byte == b'\n' {
            line_starts.push(offset + 1);
        }
    }
    for needle in &needle_terms {
        let needle = if spec.case_sensitive {
            needle.clone()
        } else {
            needle.to_lowercase()
        };
        if needle.is_empty() {
            continue;
        }
        let mut search_from = 0_usize;
        while let Some(relative) = haystack[search_from..].find(&needle) {
            let byte_start = search_from + relative;
            let byte_end = byte_start + needle.len();
            let line = line_starts.partition_point(|start| *start <= byte_start) - 1;
            let line_start = line_starts[line];
            let column_utf16 = text[line_start..byte_start].encode_utf16().count();
            spans.push(MatchSpan {
                byte_start,
                byte_end,
                line: u32::try_from(line).unwrap_or(u32::MAX),
                column_utf16: u32::try_from(column_utf16).unwrap_or(u32::MAX),
            });
            if spans.len() >= cap {
                spans.sort_by_key(|span| (span.line, span.column_utf16));
                spans.dedup_by_key(|span| (span.line, span.column_utf16));
                return spans;
            }
            search_from = byte_end.max(byte_start + 1);
            if search_from >= haystack.len() {
                break;
            }
        }
    }
    spans.sort_by_key(|span| (span.line, span.column_utf16));
    spans.dedup_by_key(|span| (span.line, span.column_utf16));
    spans.truncate(cap);
    spans
}

/// Build up to `max_snippets` snippets for the visible page from a file's freshly read text.
///
/// The preview is the matched line, capped at [`PREVIEW_UTF16_MAX`] UTF-16 units (an appended `…`
/// marks the clip); `ranges` are the UTF-16 ranges of every match on that line inside the preview.
/// Snippets are ordered by line, one per line, at most `max_snippets`. `spec.context_lines` adds
/// context lines before/after the matched line (kept separate from `preview`, so the ranges stay
/// relative to the matched line).
#[must_use]
pub fn build_snippets(spec: &QuerySpec, text: &str, max_snippets: usize) -> Vec<Snippet> {
    if max_snippets == 0 {
        return Vec::new();
    }
    let matches = find_matches(spec, text, max_snippets.saturating_mul(8).max(64));
    snippets_from_spans(text, &matches, max_snippets, spec.context_lines)
}

/// Build snippets from already-located match spans (the bounded regex fallback's path).
#[must_use]
pub fn snippets_from_spans(
    text: &str,
    matches: &[MatchSpan],
    max_snippets: usize,
    context_lines: u8,
) -> Vec<Snippet> {
    if max_snippets == 0 || matches.is_empty() {
        return Vec::new();
    }
    // Group by line: the first match on a line is the anchor, the rest are highlights.
    let mut ordered: Vec<&MatchSpan> = matches.iter().collect();
    ordered.sort_by_key(|span| (span.line, span.column_utf16));
    let mut by_line: Vec<(u32, u32, Vec<MatchSpan>)> = Vec::new();
    for span in ordered {
        match by_line.last_mut() {
            Some((line, _column, spans)) if *line == span.line => spans.push(*span),
            _ => by_line.push((span.line, span.column_utf16, vec![*span])),
        }
        if by_line.len() > max_snippets {
            break;
        }
    }
    by_line.truncate(max_snippets);
    let line_starts = line_starts(text);
    let context = usize::from(context_lines.min(MAX_CONTEXT_LINES));
    let mut snippets = Vec::with_capacity(by_line.len());
    for (line, column_utf16, spans) in by_line {
        let Some(line_start) = line_starts.get(line as usize).copied() else {
            continue;
        };
        let line_end = line_starts
            .get(line as usize + 1)
            .copied()
            .unwrap_or(text.len());
        let mut raw = &text[line_start..line_end];
        if let Some(stripped) = raw.strip_suffix('\n') {
            raw = stripped;
        }
        if let Some(stripped) = raw.strip_suffix('\r') {
            raw = stripped;
        }
        // Clip the preview at PREVIEW_UTF16_MAX UTF-16 units without splitting a surrogate pair.
        let mut preview = String::new();
        let mut used = 0_usize;
        for character in raw.chars() {
            let units = character.len_utf16();
            if used + units > PREVIEW_UTF16_MAX {
                preview.push('…');
                break;
            }
            used += units;
            preview.push(character);
        }
        let preview_units = used;
        let mut ranges = Vec::with_capacity(spans.len() * 2);
        for span in spans {
            let start = span.column_utf16;
            if usize::try_from(start).unwrap_or(usize::MAX) > preview_units {
                continue;
            }
            let end = start
                + u32::try_from(text[span.byte_start..span.byte_end].encode_utf16().count())
                    .unwrap_or(0);
            let end = end.min(u32::try_from(preview_units).unwrap_or(u32::MAX));
            ranges.push(u16::try_from(start).unwrap_or(u16::MAX));
            ranges.push(u16::try_from(end).unwrap_or(u16::MAX));
        }
        let mut context_before = Vec::new();
        if context > 0 {
            let first = (line as usize).saturating_sub(context);
            for index in first..line as usize {
                if let Some(text) = line_text(text, &line_starts, index) {
                    context_before.push(text);
                }
            }
        }
        let mut context_after = Vec::new();
        if context > 0 {
            let last = line as usize + context;
            for index in line as usize + 1..=last {
                if let Some(text) = line_text(text, &line_starts, index) {
                    context_after.push(text);
                }
            }
        }
        snippets.push(Snippet {
            line: line + 1,
            column_utf16,
            ranges,
            preview,
            context_before,
            context_after,
        });
    }
    snippets
}

/// The byte offset of every line start (offset 0 and one past each `\n`).
#[must_use]
pub fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    for (offset, byte) in text.bytes().enumerate() {
        if byte == b'\n' {
            starts.push(offset + 1);
        }
    }
    starts
}

/// The text of one zero-based line, without its terminator, clipped to [`PREVIEW_UTF16_MAX`].
fn line_text(text: &str, starts: &[usize], index: usize) -> Option<String> {
    let start = *starts.get(index)?;
    let end = starts.get(index + 1).copied().unwrap_or(text.len());
    let mut line = &text[start..end];
    if let Some(stripped) = line.strip_suffix('\n') {
        line = stripped;
    }
    if let Some(stripped) = line.strip_suffix('\r') {
        line = stripped;
    }
    Some(clip_preview(line))
}

/// Clip a preview string at [`PREVIEW_UTF16_MAX`] UTF-16 units without splitting a surrogate pair.
#[must_use]
pub fn clip_preview(raw: &str) -> String {
    let mut preview = String::new();
    let mut used = 0_usize;
    for character in raw.chars() {
        let units = character.len_utf16();
        if used + units > PREVIEW_UTF16_MAX {
            preview.push('…');
            break;
        }
        used += units;
        preview.push(character);
    }
    preview
}

/// The line/UTF-16 position of a byte span, using a precomputed line index.
#[must_use]
pub fn span_at(text: &str, starts: &[usize], byte_start: usize, byte_end: usize) -> MatchSpan {
    let line = starts
        .partition_point(|start| *start <= byte_start)
        .saturating_sub(1);
    let line_start = starts.get(line).copied().unwrap_or(0);
    let column_utf16 = text
        .get(line_start..byte_start)
        .map(|prefix| prefix.encode_utf16().count())
        .unwrap_or(0);
    MatchSpan {
        byte_start,
        byte_end,
        line: u32::try_from(line).unwrap_or(u32::MAX),
        column_utf16: u32::try_from(column_utf16).unwrap_or(u32::MAX),
    }
}

impl fmt::Display for SearchMode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(terms: &[&str], mode: SearchMode) -> QuerySpec {
        QuerySpec::new(terms.iter().map(|term| (*term).to_string()).collect())
            .with_mode(mode)
            .normalized()
            .expect("valid spec")
    }

    #[test]
    fn fts_phrase_quotes_and_doubles() {
        assert_eq!(fts_phrase("parse"), "\"parse\"");
        assert_eq!(fts_phrase("a\"b"), "\"a\"\"b\"");
        assert_eq!(fts_phrase("AND OR NEAR - * ("), "\"AND OR NEAR - * (\"");
    }

    #[test]
    fn an_empty_query_is_refused_and_a_limit_is_clamped() {
        assert_eq!(
            QuerySpec::new(vec!["   ".into()]).normalized(),
            Err(QueryError::EmptyQuery)
        );
        let spec = QuerySpec::new(vec!["a".into()]).with_limit(0).normalized();
        assert_eq!(spec.expect("clamped").limit, 1);
        let spec = QuerySpec::new(vec!["a".into()])
            .with_limit(u16::MAX)
            .normalized();
        assert_eq!(spec.expect("clamped").limit, MAX_LIMIT_FILES);
    }

    #[test]
    fn every_mode_builds_valid_fts5() {
        assert_eq!(
            build_match(&spec(&["a", "b"], SearchMode::All)),
            "\"a\" AND \"b\""
        );
        assert_eq!(
            build_match(&spec(&["a", "b"], SearchMode::Any)),
            "\"a\" OR \"b\""
        );
        assert_eq!(
            build_match(&spec(&["unsafe", "fn"], SearchMode::Phrase)),
            "\"unsafe fn\""
        );
        assert_eq!(
            build_match(&spec(&["parse"], SearchMode::All).with_prefix(true)),
            "\"parse\"*"
        );
    }

    #[test]
    fn hostile_terms_stay_data() {
        for hostile in ["\"", "*", "(", ")", "AND", "-", "NEAR(", "a\"b*c"] {
            let expression = build_match(&spec(&[hostile], SearchMode::All));
            assert!(expression.starts_with('"') && expression.ends_with('"'));
            assert!(!expression.contains("AND") || hostile == "AND");
        }
    }

    #[test]
    fn symbol_match_adds_the_exact_alternative() {
        let spec = spec(&["parse_document"], SearchMode::All).with_prefix(true);
        assert_eq!(
            build_symbol_match(&spec),
            "(\"parse_document\") OR (\"parse_document\"*)"
        );
    }

    #[test]
    fn glob_translation_escapes_like_metacharacters() {
        assert_eq!(glob_to_like("src/**/*.rs"), "src/%/%.rs");
        assert_eq!(glob_to_like("a?c"), "a_c");
        assert_eq!(glob_to_like("100%_x"), "100\\%\\_x");
        assert_eq!(glob_to_like("a\\b"), "a\\\\b");
    }

    #[test]
    fn trigram_expression_requires_three_characters() {
        assert_eq!(trigram_expression(&spec(&["ha"], SearchMode::All)), None);
        assert_eq!(
            trigram_expression(&spec(&["handler"], SearchMode::All)),
            Some("\"handler\"".to_string())
        );
    }

    #[test]
    fn matches_carry_line_and_utf16_columns() {
        let text = "fn main() {\n    let x = 1;\n}\n";
        let spec = spec(&["let"], SearchMode::All);
        let matches = find_matches(&spec, text, 10);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].line, 1);
        assert_eq!(matches[0].column_utf16, 4);
        assert_eq!(&text[matches[0].byte_start..matches[0].byte_end], "let");
    }

    #[test]
    fn matches_count_utf16_units_not_chars() {
        // "é" is one char/one UTF-16 unit; "😀" is one char/two units.
        let text = "😀 é let\n";
        let spec = spec(&["let"], SearchMode::All);
        let matches = find_matches(&spec, text, 10);
        // "😀 " = 2 spaces units? 😀=2, space=1, é=1, space=1 → column 5
        assert_eq!(matches[0].column_utf16, 5);
    }

    #[test]
    fn snippets_clip_long_lines_and_keep_ranges_inside_the_preview() {
        let long = format!("let {} = 1;", "x".repeat(400));
        let text = format!("fn f() {{\n    {long}\n}}\n");
        let spec = spec(&["let"], SearchMode::All);
        let snippets = build_snippets(&spec, &text, 3);
        assert_eq!(snippets.len(), 1);
        assert_eq!(snippets[0].line, 2);
        assert!(snippets[0].preview.chars().count() <= PREVIEW_UTF16_MAX + 1);
        assert!(snippets[0].preview.ends_with('…'));
        assert_eq!(snippets[0].ranges, vec![4, 7]);
    }

    #[test]
    fn context_lines_are_bounded_and_kept_outside_the_match_preview() {
        let text = "one\ntwo\nthree\nlet x = 1;\nfive\nsix\nseven\n";
        let with_context = spec(&["let"], SearchMode::All).with_context_lines(2);
        let snippets = build_snippets(&with_context, text, 3);
        assert_eq!(snippets.len(), 1);
        // The matched line stays the preview; context is separate so `ranges` stay correct.
        assert_eq!(snippets[0].preview, "let x = 1;");
        assert_eq!(snippets[0].line, 4);
        assert_eq!(snippets[0].context_before, vec!["two", "three"]);
        assert_eq!(snippets[0].context_after, vec!["five", "six"]);
        // The context cap is five lines even when the request asks for more.
        let capped = spec(&["let"], SearchMode::All)
            .with_context_lines(250)
            .normalized()
            .expect("clamped");
        assert_eq!(capped.context_lines, MAX_CONTEXT_LINES);
        assert_eq!(capped.exclude_glob, None);
    }

    #[test]
    fn exclude_globs_are_trimmed_and_length_limited() {
        let spec = QuerySpec::new(vec!["x".into()])
            .with_exclude_glob(Some("  target/**  ".into()))
            .normalized()
            .expect("valid");
        assert_eq!(spec.exclude_glob.as_deref(), Some("target/**"));
        let too_long = QuerySpec::new(vec!["x".into()])
            .with_exclude_glob(Some("a".repeat(513)))
            .normalized();
        assert_eq!(too_long, Err(QueryError::GlobTooLong { limit: 512 }));
    }

    #[test]
    fn span_at_computes_lines_and_utf16_columns() {
        let text = "first\n😀 second\n";
        let starts = line_starts(text);
        let start = text.find("second").expect("offset");
        let span = span_at(text, &starts, start, start + "second".len());
        assert_eq!(span.line, 1);
        // "😀 " is two UTF-16 units plus one space = column 3.
        assert_eq!(span.column_utf16, 3);
        assert_eq!(&text[span.byte_start..span.byte_end], "second");
    }
}
