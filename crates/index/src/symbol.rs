//! Symbol rows: the pure half of symbol extraction.
//!
//! The parser ([`crate::parser`]) turns a tree-sitter capture set into [`SymbolDraft`]s; this
//! module owns what a symbol *is*: the closed [`SymbolKind`] vocabulary, the capture-name mapping,
//! the validation/dedupe/clip rules ([`finalize`]), and the pure line-scanner fallback for the
//! languages with no usable grammar crate ([`fallback_symbols`]).
//!
//! Keeping this half pure is what makes the TypeScript regression (research E79: the grammar's own
//! `tags.scm` finds 0 definitions because it matches `function_signature` rather than
//! `function_declaration`) a unit test rather than an integration discovery: a captured node's
//! kind → symbol row is arithmetic, and the parser tests only have to prove the query matched the
//! right nodes.
//!
//! **Definitions only.** References are not stored: "find references" is an LSP feature served by
//! the language server, and the index is approximate by design (research §3.4). Storing
//! approximate references would be a second, often-wrong answer to the same question.

use crate::lang::Language;

/// The closed symbol-kind vocabulary (the `symbols.kind` column and the wire's `SymbolHit.kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SymbolKind {
    /// A free function.
    Function,
    /// A method/associated function.
    Method,
    /// A struct.
    Struct,
    /// An enum.
    Enum,
    /// A trait/protocol/interface-with-methods.
    Trait,
    /// A class.
    Class,
    /// An interface.
    Interface,
    /// A type alias / typedef.
    TypeAlias,
    /// A module/namespace/package.
    Module,
    /// A constant.
    Constant,
    /// A variable/static/field worth finding.
    Variable,
    /// A macro.
    Macro,
    /// A config/JSON/YAML key.
    Key,
    /// A Markdown heading.
    Heading,
    /// A SQL table/view.
    Table,
    /// Anything the generic heuristic recognised as a definition but could not classify.
    Other,
}

impl SymbolKind {
    /// The wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Function => "function",
            Self::Method => "method",
            Self::Struct => "struct",
            Self::Enum => "enum",
            Self::Trait => "trait",
            Self::Class => "class",
            Self::Interface => "interface",
            Self::TypeAlias => "type",
            Self::Module => "module",
            Self::Constant => "constant",
            Self::Variable => "variable",
            Self::Macro => "macro",
            Self::Key => "key",
            Self::Heading => "heading",
            Self::Table => "table",
            Self::Other => "other",
        }
    }

    /// Parse a wire string (the `kinds` filter). Unknown kinds are `None`.
    #[must_use]
    pub fn parse_kind(text: &str) -> Option<Self> {
        Some(match text {
            "function" => Self::Function,
            "method" => Self::Method,
            "struct" => Self::Struct,
            "enum" => Self::Enum,
            "trait" => Self::Trait,
            "class" => Self::Class,
            "interface" => Self::Interface,
            "type" => Self::TypeAlias,
            "module" => Self::Module,
            "constant" => Self::Constant,
            "variable" => Self::Variable,
            "macro" => Self::Macro,
            "key" => Self::Key,
            "heading" => Self::Heading,
            "table" => Self::Table,
            "other" => Self::Other,
            _ => return None,
        })
    }

    /// True for the kinds a "go to symbol" list shows first (the symbol-search kind boost).
    #[must_use]
    pub const fn is_definition(self) -> bool {
        !matches!(self, Self::Variable | Self::Other)
    }

    /// Every kind, in wire order (the contract golden and the filter parser).
    #[must_use]
    pub const fn all() -> &'static [SymbolKind] {
        &[
            Self::Function,
            Self::Method,
            Self::Struct,
            Self::Enum,
            Self::Trait,
            Self::Class,
            Self::Interface,
            Self::TypeAlias,
            Self::Module,
            Self::Constant,
            Self::Variable,
            Self::Macro,
            Self::Key,
            Self::Heading,
            Self::Table,
            Self::Other,
        ]
    }
}

/// The longest symbol name the index stores, in characters (`symbols.name` is bounded so a
/// generated file cannot make the index huge).
pub const MAX_SYMBOL_NAME_CHARS: usize = 200;
/// The most symbols one file may contribute.
pub const MAX_SYMBOLS_PER_FILE: usize = 2_000;

/// A symbol before validation: what the parser captured, before dedupe/clip/sort.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolDraft {
    /// The identifier as captured (may carry quotes/backticks for some languages).
    pub name: String,
    /// The kind derived from the capture name.
    pub kind: SymbolKind,
    /// The containing definition (impl/class/module), when the query captured one.
    pub container: Option<String>,
    /// Byte offset of the definition node's start.
    pub byte_start: usize,
    /// Byte offset one past the definition node's end.
    pub byte_end: usize,
    /// Zero-based start row.
    pub start_row: usize,
}

/// A validated symbol row: exactly what `symbols` stores and the wire returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolRow {
    /// The identifier.
    pub name: String,
    /// The kind.
    pub kind: SymbolKind,
    /// The containing definition, when known.
    pub container: Option<String>,
    /// One-based line number.
    pub line: u32,
    /// Byte offset of the definition start.
    pub byte_start: u32,
    /// Byte offset one past the definition end.
    pub byte_end: u32,
}

/// Map a capture name (`definition.function`, `definition.method`, …) to a [`SymbolKind`].
///
/// The capture vocabulary is first-party and fixed: `@definition.<kind>` with the kind names this
/// module accepts, plus `@name`/`@container` used for the identifier and the owner. A capture that
/// is not a `definition.` capture is not a symbol (references are deliberately filtered out — Go's
/// grammar, for example, captures 31k references over 574 files).
#[must_use]
pub fn kind_from_capture(capture: &str) -> Option<SymbolKind> {
    let suffix = capture.strip_prefix("definition.").or_else(|| {
        // `@definition` alone is the generic heuristic's tag.
        (capture == "definition").then_some("other")
    })?;
    Some(match suffix {
        "function" => SymbolKind::Function,
        "method" => SymbolKind::Method,
        "struct" => SymbolKind::Struct,
        "enum" => SymbolKind::Enum,
        "trait" => SymbolKind::Trait,
        "class" => SymbolKind::Class,
        "interface" => SymbolKind::Interface,
        "type" => SymbolKind::TypeAlias,
        "module" => SymbolKind::Module,
        "constant" => SymbolKind::Constant,
        "variable" => SymbolKind::Variable,
        "macro" => SymbolKind::Macro,
        "key" => SymbolKind::Key,
        "heading" => SymbolKind::Heading,
        "table" => SymbolKind::Table,
        _ => SymbolKind::Other,
    })
}

/// Normalise a captured name: trim whitespace, strip one layer of surrounding quotes/backticks (C#
/// verbatim identifiers, PHP variables keep their `$`), and reject empty/punctuation-only names.
#[must_use]
pub fn normalize_name(raw: &str) -> Option<String> {
    let mut name = raw.trim();
    for (open, close) in [('`', '`'), ('"', '"'), ('\'', '\'')] {
        if let Some(stripped) = name
            .strip_prefix(open)
            .and_then(|rest| rest.strip_suffix(close))
        {
            name = stripped.trim();
            break;
        }
    }
    if name.is_empty() {
        return None;
    }
    if name.chars().count() > MAX_SYMBOL_NAME_CHARS {
        return None;
    }
    if !name
        .chars()
        .any(|character| character.is_alphanumeric() || character == '_' || character == '$')
    {
        return None;
    }
    Some(name.to_string())
}

/// Validate, bound and order a file's drafts into stored rows.
///
/// Rules (all tested): names normalised; byte ranges clipped to `source_len`; the end is at least
/// the start + 1; drafts with a non-finite row dropped; **one definition node is one symbol** —
/// drafts that agree on `(byte_start, name)` are merged, preferring the more specific kind
/// (`Method` over `Function`, `Struct` over `TypeAlias`: a Rust `impl` item and the `fn` inside it
/// both match, and C++ classes match both `class_specifier` and `declaration`) and keeping the
/// container when either draft has one; rows sorted by `(byte_start, name)`; at most
/// [`MAX_SYMBOLS_PER_FILE`] rows.
#[must_use]
pub fn finalize(drafts: Vec<SymbolDraft>, source_len: usize) -> Vec<SymbolRow> {
    /// Lower is more specific; used to break a same-node tie between kinds.
    const fn kind_rank(kind: SymbolKind) -> u8 {
        match kind {
            SymbolKind::Method => 0,
            SymbolKind::Struct
            | SymbolKind::Class
            | SymbolKind::Trait
            | SymbolKind::Interface
            | SymbolKind::Enum => 1,
            SymbolKind::Function => 2,
            SymbolKind::Module | SymbolKind::Macro | SymbolKind::Constant => 3,
            SymbolKind::TypeAlias => 4,
            SymbolKind::Variable => 5,
            SymbolKind::Key | SymbolKind::Heading | SymbolKind::Table => 6,
            SymbolKind::Other => 7,
        }
    }
    let mut rows: Vec<(u8, SymbolRow)> = Vec::with_capacity(drafts.len().min(MAX_SYMBOLS_PER_FILE));
    for draft in drafts {
        let Some(name) = normalize_name(&draft.name) else {
            continue;
        };
        let byte_start = draft.byte_start.min(source_len);
        let byte_end = if byte_start < source_len {
            draft.byte_end.clamp(byte_start + 1, source_len)
        } else {
            source_len
        };
        let line = u32::try_from(draft.start_row + 1).unwrap_or(u32::MAX);
        let container = draft
            .container
            .as_deref()
            .and_then(normalize_name)
            .filter(|container| container != &name);
        rows.push((
            kind_rank(draft.kind),
            SymbolRow {
                name,
                kind: draft.kind,
                container,
                line,
                byte_start: u32::try_from(byte_start).unwrap_or(u32::MAX),
                byte_end: u32::try_from(byte_end).unwrap_or(u32::MAX),
            },
        ));
        if rows.len() >= MAX_SYMBOLS_PER_FILE {
            break;
        }
    }
    rows.sort_by(|(left_rank, left), (right_rank, right)| {
        (left.byte_start, &left.name, *left_rank).cmp(&(right.byte_start, &right.name, *right_rank))
    });
    let mut merged: Vec<SymbolRow> = Vec::with_capacity(rows.len());
    for (_, row) in rows {
        match merged.last_mut() {
            Some(last) if last.byte_start == row.byte_start && last.name == row.name => {
                if last.container.is_none() && row.container.is_some() {
                    last.container = row.container;
                }
            }
            _ => merged.push(row),
        }
    }
    merged
}

/// The pure fallback symbol scanner for languages without a usable grammar crate.
///
/// It is deliberately a *line* scanner, not a regex engine: the fallback list is Markdown, TOML
/// and SQL, where definitions are line-shaped (`# heading`, `[table]`, `CREATE TABLE name`), and a
/// hand-written scanner is both testable and dependency-free. Everything else yields nothing —
/// which is honest: `files.lang` records the language, so a later grammar upgrade can reindex
/// exactly those files.
#[must_use]
pub fn fallback_symbols(language: Language, text: &str) -> Vec<SymbolRow> {
    let mut drafts = Vec::new();
    let mut byte_offset = 0_usize;
    for (row, line) in text.split('\n').enumerate() {
        let line_start = byte_offset;
        byte_offset += line.len() + 1;
        let trimmed = line.trim_start();
        match language {
            Language::Markdown => {
                let hashes = trimmed
                    .chars()
                    .take_while(|character| *character == '#')
                    .count();
                if (1..=6).contains(&hashes) {
                    let heading = trimmed[hashes..].trim();
                    if !heading.is_empty() {
                        drafts.push(SymbolDraft {
                            name: heading.to_string(),
                            kind: SymbolKind::Heading,
                            container: None,
                            byte_start: line_start,
                            byte_end: line_start + line.len(),
                            start_row: row,
                        });
                    }
                }
            }
            Language::Toml => {
                if let Some(name) = toml_section_name(trimmed) {
                    drafts.push(SymbolDraft {
                        name,
                        kind: SymbolKind::Key,
                        container: None,
                        byte_start: line_start,
                        byte_end: line_start + line.len(),
                        start_row: row,
                    });
                }
            }
            Language::Sql => {
                if let Some((name, kind)) = sql_definition(trimmed) {
                    drafts.push(SymbolDraft {
                        name,
                        kind,
                        container: None,
                        byte_start: line_start,
                        byte_end: line_start + line.len(),
                        start_row: row,
                    });
                }
            }
            _ => {}
        }
    }
    finalize(drafts, text.len())
}

fn toml_section_name(line: &str) -> Option<String> {
    let inner = match line.strip_prefix("[[") {
        Some(rest) => rest.strip_suffix("]]")?,
        None => line.strip_prefix('[')?.strip_suffix(']')?,
    };
    normalize_name(inner)
}

fn sql_definition(line: &str) -> Option<(String, SymbolKind)> {
    let folded = line.to_ascii_lowercase();
    for (prefix, kind) in [
        ("create table ", SymbolKind::Table),
        ("create or replace table ", SymbolKind::Table),
        ("create view ", SymbolKind::Table),
        ("create function ", SymbolKind::Function),
        ("create or replace function ", SymbolKind::Function),
        ("create index ", SymbolKind::Key),
        ("create trigger ", SymbolKind::Other),
    ] {
        if let Some(rest) = folded.strip_prefix(prefix) {
            // Take the identifier from the *original* text so case is preserved.
            let offset = prefix.len();
            let original = &line[offset..];
            let name: String = original
                .chars()
                .take_while(|character| {
                    character.is_alphanumeric() || matches!(character, '_' | '$' | '.')
                })
                .collect();
            if let Some(name) = normalize_name(&name) {
                return Some((name, kind));
            }
            let _ = rest;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(name: &str, kind: SymbolKind, start: usize, row: usize) -> SymbolDraft {
        SymbolDraft {
            name: name.to_string(),
            kind,
            container: None,
            byte_start: start,
            byte_end: start + 4,
            start_row: row,
        }
    }

    #[test]
    fn finalize_dedupes_clips_and_sorts() {
        let rows = finalize(
            vec![
                draft("b", SymbolKind::Function, 10, 2),
                draft("a", SymbolKind::Function, 10, 2),
                draft("a", SymbolKind::Function, 10, 2),
                draft("", SymbolKind::Function, 1, 0),
                draft("::", SymbolKind::Other, 1, 0),
                draft("far", SymbolKind::Function, 999, 9),
            ],
            20,
        );
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].name, "a");
        assert_eq!(rows[1].name, "b");
        assert_eq!(rows[2].name, "far");
        assert_eq!(rows[2].byte_end, 20, "clipped to source_len");
        assert_eq!(rows[2].line, 10);
    }

    #[test]
    fn capture_kinds_are_closed_and_definitions_only() {
        assert_eq!(
            kind_from_capture("definition.function"),
            Some(SymbolKind::Function)
        );
        assert_eq!(
            kind_from_capture("definition.type"),
            Some(SymbolKind::TypeAlias)
        );
        assert_eq!(
            kind_from_capture("definition.something-new"),
            Some(SymbolKind::Other)
        );
        assert_eq!(kind_from_capture("reference.call"), None);
        assert_eq!(kind_from_capture("name"), None);
        for kind in SymbolKind::all() {
            assert_eq!(SymbolKind::parse_kind(kind.as_str()), Some(*kind));
        }
    }

    #[test]
    fn normalizes_names_and_rejects_punctuation() {
        assert_eq!(normalize_name("  `foo` "), Some("foo".to_string()));
        assert_eq!(normalize_name("\"bar\""), Some("bar".to_string()));
        assert_eq!(normalize_name("$variable"), Some("$variable".to_string()));
        assert_eq!(normalize_name("   "), None);
        assert_eq!(normalize_name("::"), None);
        assert_eq!(normalize_name(&"x".repeat(MAX_SYMBOL_NAME_CHARS + 1)), None);
    }

    #[test]
    fn markdown_headings_are_symbols() {
        let text = "# Title\n\ntext\n## Section one\n### `code`\n";
        let rows = fallback_symbols(Language::Markdown, text);
        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, vec!["Title", "Section one", "code"]);
        assert!(rows.iter().all(|row| row.kind == SymbolKind::Heading));
        assert_eq!(rows[2].line, 5);
    }

    #[test]
    fn toml_tables_are_symbols() {
        let text = "[package]\nname = \"x\"\n[[bin]]\n";
        let rows = fallback_symbols(Language::Toml, text);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].name, "package");
        assert_eq!(rows[1].name, "bin");
    }

    #[test]
    fn sql_definitions_are_symbols() {
        let text = "CREATE TABLE users (id INT);\ncreate view v_users as select 1;\n";
        let rows = fallback_symbols(Language::Sql, text);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].name, "users");
        assert_eq!(rows[0].kind, SymbolKind::Table);
        assert_eq!(rows[1].name, "v_users");
    }
}
