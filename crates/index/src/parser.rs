//! The tree-sitter side of symbol extraction: parsers, the per-language query cache, and the
//! generic definition-node heuristic.
//!
//! ## Two measured constraints (research E78)
//!
//! 1. **Query compilation is the cost, not parsing.** A `Query::new` inside the per-file loop
//!    measured 32 files/s on C++ (≈ 19 s for 623 files) because the C++ query is 30.2 ms to
//!    compile; compiled once per language, the same corpus runs at 2,578 files/s. Queries are
//!    therefore compiled lazily **once per process per language** and cached.
//! 2. **Parsing may be approximate.** The index is not the editor: the result feeds a search
//!    index, so a heuristic capture is acceptable where a grammar query is missing, and every row
//!    records the language it came from (`files.lang`) so a later grammar upgrade can reindex
//!    exactly those files.
//!
//! ## The extraction order
//!
//! 1. a first-party tag query ([`crate::lang::tag_query`]) when the language has one;
//! 2. the generic definition-node heuristic for the grammar-only languages (C#, Ruby, PHP, Bash,
//!    Elixir, JSON, YAML, HTML, CSS, XML);
//! 3. the pure line-scanner fallback ([`crate::symbol::fallback_symbols`]) for Markdown/TOML/SQL.
//!
//! A query that fails to compile is a **contained** failure: it is logged and the language falls
//! back to the heuristic, so a malformed query in a future pack cannot disable the index. The
//! per-language goldens are what prove the query matched the nodes it claims to.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use tree_sitter::{Node, Parser, Query, QueryCursor, StreamingIterator};

use crate::lang::{self, Language};
use crate::symbol::{self, SymbolDraft, SymbolKind, SymbolRow};

/// The most nodes one file's parse may visit in the heuristic walk (a bound on pathological
/// generated files; a normal file visits a few thousand).
const MAX_HEURISTIC_NODES: usize = 200_000;

/// The shared syntax engine: one compiled [`Query`] per language for the process lifetime.
///
/// The query cache is behind a `Mutex` only so two `spawn_blocking` batches cannot compile the same
/// language twice; once populated it is read-only and contention-free.
#[derive(Debug, Default)]
pub struct SyntaxEngine {
    queries: Mutex<HashMap<&'static str, Option<Arc<Query>>>>,
}

impl SyntaxEngine {
    /// A fresh engine (used by tests that assert the cold path).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The process-wide engine, compiled once.
    #[must_use]
    pub fn shared() -> Arc<Self> {
        static ENGINE: OnceLock<Arc<SyntaxEngine>> = OnceLock::new();
        Arc::clone(ENGINE.get_or_init(|| Arc::new(SyntaxEngine::new())))
    }

    /// The compiled query for a language, compiling it on first use.
    ///
    /// Returns `None` for a language with no query. A compilation failure is logged and cached as
    /// `None` (the heuristic takes over) rather than retried per file.
    fn query(&self, language: Language) -> Option<Arc<Query>> {
        let key = language.id();
        {
            let cache = self.queries.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(entry) = cache.get(key) {
                return entry.clone();
            }
        }
        let compiled = match (language.grammar(), lang::tag_query(language)) {
            (Some(grammar), Some(source)) => match Query::new(&grammar.language(), source) {
                Ok(query) => Some(Arc::new(query)),
                Err(error) => {
                    tracing::warn!(
                        language = language.id(),
                        error = %error,
                        "index.query_compile_failed; falling back to the heuristic"
                    );
                    None
                }
            },
            _ => None,
        };
        let mut cache = self.queries.lock().unwrap_or_else(PoisonError::into_inner);
        cache.insert(key, compiled.clone());
        compiled
    }

    /// Extract a file's symbols with the query pack, the heuristic, or the line-scanner fallback.
    ///
    /// The result is finalised ([`crate::symbol::finalize`]) so it is exactly what the store
    /// inserts: names normalised, one row per definition node, bounded and sorted.
    #[must_use]
    pub fn symbols(&self, language: Language, source: &str) -> Vec<SymbolRow> {
        if !language.has_symbols() {
            return Vec::new();
        }
        let Some(grammar) = language.grammar() else {
            return symbol::fallback_symbols(language, source);
        };
        let mut parser = Parser::new();
        if parser.set_language(&grammar.language()).is_err() {
            return symbol::fallback_symbols(language, source);
        }
        let Some(tree) = parser.parse(source, None) else {
            return symbol::fallback_symbols(language, source);
        };
        let drafts = match self.query(language) {
            Some(query) => query_drafts(&query, &tree, source.as_bytes()),
            None => heuristic_drafts(language, &tree, source.as_bytes()),
        };
        symbol::finalize(drafts, source.len())
    }
}

/// Turn a compiled query's matches into drafts.
fn query_drafts(query: &Query, tree: &tree_sitter::Tree, source: &[u8]) -> Vec<SymbolDraft> {
    let capture_names = query.capture_names();
    let mut cursor = QueryCursor::new();
    let mut drafts = Vec::new();
    let mut matches = cursor.matches(query, tree.root_node(), source);
    while let Some(query_match) = matches.next() {
        let mut definition: Option<(&str, Node<'_>)> = None;
        let mut name: Option<Node<'_>> = None;
        let mut container: Option<Node<'_>> = None;
        for capture in query_match.captures() {
            let Some(capture_name) = capture_names.get(capture.index as usize) else {
                continue;
            };
            if capture_name.starts_with("definition") {
                if definition.is_none() {
                    definition = Some((capture_name, capture.node));
                }
            } else if *capture_name == "name" {
                name = Some(capture.node);
            } else if *capture_name == "container" {
                container = Some(capture.node);
            }
        }
        let (Some((capture_name, definition)), Some(name)) = (definition, name) else {
            continue;
        };
        let Some(kind) = symbol::kind_from_capture(capture_name) else {
            continue;
        };
        let Ok(name_text) = name.utf8_text(source) else {
            continue;
        };
        let container_text = container
            .and_then(|node| node.utf8_text(source).ok())
            .map(str::to_string);
        drafts.push(SymbolDraft {
            name: name_text.to_string(),
            kind,
            container: container_text,
            byte_start: definition.start_byte(),
            byte_end: definition.end_byte(),
            start_row: definition.start_position().row,
        });
    }
    drafts
}

/// The generic definition-node heuristic for grammar-only languages.
///
/// It recognises the tree-sitter node-kind conventions shared by (nearly) every grammar: a node
/// whose kind ends in `_declaration`, `_definition`, `_item` or `_specifier`, a class/interface/
/// enum/struct node, with a name found through the `name` field or the first identifier-like child.
/// JSON/YAML object members are the documented special case: a `pair`/`block_mapping_pair`'s key is
/// a findable symbol.
fn heuristic_drafts(
    language: Language,
    tree: &tree_sitter::Tree,
    source: &[u8],
) -> Vec<SymbolDraft> {
    let mut drafts = Vec::new();
    let mut cursor = tree.walk();
    let mut visited = 0_usize;
    loop {
        visited += 1;
        if visited > MAX_HEURISTIC_NODES {
            break;
        }
        let node = cursor.node();
        if let Some(draft) = heuristic_draft(language, node, source) {
            drafts.push(draft);
        }
        if cursor.goto_first_child() {
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return drafts;
            }
        }
    }
    drafts
}

fn heuristic_draft(language: Language, node: Node<'_>, source: &[u8]) -> Option<SymbolDraft> {
    let kind_text = node.kind();
    let (kind, is_definition) = classify_definition_kind(kind_text);
    if !is_definition {
        return None;
    }
    let name_node = name_node_for(language, node)?;
    let name = name_node.utf8_text(source).ok()?;
    let container = node
        .child_by_field_name("class")
        .or_else(|| node.child_by_field_name("type"))
        .and_then(|container| container.utf8_text(source).ok())
        .map(str::to_string);
    Some(SymbolDraft {
        name: name.to_string(),
        kind,
        container,
        byte_start: node.start_byte(),
        byte_end: node.end_byte(),
        start_row: node.start_position().row,
    })
}

/// Find the identifier node for a heuristic definition.
fn name_node_for(language: Language, node: Node<'_>) -> Option<Node<'_>> {
    if let Some(name) = node.child_by_field_name("name") {
        return Some(name);
    }
    match node.kind() {
        "pair" => node
            .child_by_field_name("key")
            .or_else(|| node.named_child(0)),
        "block_mapping_pair" => node
            .child_by_field_name("key")
            .or_else(|| node.named_child(0)),
        _ => {
            let _ = language;
            let count = node.named_child_count().min(8);
            for index in 0..count {
                let child = node.named_child(u32::try_from(index).ok()?)?;
                let kind = child.kind();
                if kind.contains("identifier")
                    || kind.ends_with("_name")
                    || kind == "word"
                    || kind == "constant"
                {
                    return Some(child);
                }
            }
            None
        }
    }
}

/// Classify a node kind into a [`SymbolKind`] and whether it is definition-shaped.
fn classify_definition_kind(kind: &str) -> (SymbolKind, bool) {
    // JSON/YAML object members: the key is the findable symbol.
    if kind == "pair" || kind == "block_mapping_pair" {
        return (SymbolKind::Key, true);
    }
    let is_definition = kind.ends_with("_declaration")
        || kind.ends_with("_definition")
        || kind.ends_with("_item")
        || kind.ends_with("_specifier")
        || matches!(
            kind,
            "class" | "module" | "namespace" | "enum" | "interface" | "struct"
        );
    if !is_definition {
        return (SymbolKind::Other, false);
    }
    let kind_sym = if kind.contains("method") || kind.contains("constructor") {
        SymbolKind::Method
    } else if kind.contains("interface") {
        SymbolKind::Interface
    } else if kind.contains("class") {
        SymbolKind::Class
    } else if kind.contains("struct") {
        SymbolKind::Struct
    } else if kind.contains("enum") {
        SymbolKind::Enum
    } else if kind.contains("trait") {
        SymbolKind::Trait
    } else if kind.contains("module") || kind.contains("namespace") || kind.contains("package") {
        SymbolKind::Module
    } else if kind.contains("macro") {
        SymbolKind::Macro
    } else if kind.contains("const") {
        SymbolKind::Constant
    } else if kind.contains("variable") || kind.contains("var") || kind.ends_with("_item") {
        SymbolKind::Variable
    } else if kind.contains("function") || kind.ends_with("_declaration") {
        SymbolKind::Function
    } else {
        SymbolKind::Other
    };
    (kind_sym, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(engine: &SyntaxEngine, language: Language, source: &str) -> Vec<String> {
        engine
            .symbols(language, source)
            .into_iter()
            .map(|row| row.name)
            .collect()
    }

    #[test]
    fn rust_queries_find_functions_structs_traits_and_methods() {
        let source = r#"
pub struct Point { x: f64, y: f64 }

pub trait Shape {
    fn area(&self) -> f64;
}

impl Shape for Point {
    fn area(&self) -> f64 { self.x * self.y }
}

pub fn origin() -> Point { Point { x: 0.0, y: 0.0 } }

macro_rules! twice { ($x:expr) => { $x * 2 }; }
const MAX: usize = 3;
"#;
        let engine = SyntaxEngine::new();
        let rows = engine.symbols(Language::Rust, source);
        let found: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        for expected in ["Point", "Shape", "area", "origin", "twice", "MAX"] {
            assert!(
                found.contains(&expected),
                "{expected} missing from {found:?}"
            );
        }
        let area = rows
            .iter()
            .find(|row| row.name == "area" && row.container.as_deref() == Some("Point"))
            .expect("Point::area");
        assert_eq!(area.kind, SymbolKind::Method);
    }

    #[test]
    fn typescript_finds_declarations_the_shipped_tags_query_misses() {
        // Research E79: the grammar's own tags.scm yields 0 definitions for this file.
        let source = r#"
export function greet(name: string): string { return `hi ${name}`; }
export class Greeter {
  constructor(private readonly name: string) {}
  greet(): string { return greet(this.name); }
}
export interface Named { name: string }
export enum Kind { A, B }
export type Id = string;
const helper = (value: number) => value * 2;
"#;
        let engine = SyntaxEngine::new();
        let found = names(&engine, Language::TypeScript, source);
        for expected in ["greet", "Greeter", "Named", "Kind", "Id", "helper"] {
            assert!(
                found.contains(&expected.to_string()),
                "{expected} missing from {found:?}"
            );
        }
        let rows = engine.symbols(Language::TypeScript, source);
        let greeter = rows
            .iter()
            .find(|row| row.name == "Greeter")
            .expect("Greeter");
        assert_eq!(greeter.kind, SymbolKind::Class);
    }

    #[test]
    fn python_finds_classes_functions_and_methods() {
        let source =
            "class Store:\n    def get(self, key):\n        return 1\n\ndef main():\n    pass\n";
        let engine = SyntaxEngine::new();
        let rows = engine.symbols(Language::Python, source);
        let found: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert!(found.contains(&"Store"));
        assert!(found.contains(&"get"));
        assert!(found.contains(&"main"));
    }

    #[test]
    fn go_finds_types_methods_and_functions() {
        let source = "package main\n\ntype Store struct { n int }\n\nfunc New() *Store { return &Store{} }\n\nfunc (s *Store) Get(k string) int { return s.n }\n";
        let engine = SyntaxEngine::new();
        let rows = engine.symbols(Language::Go, source);
        let found: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        for expected in ["Store", "New", "Get"] {
            assert!(
                found.contains(&expected),
                "{expected} missing from {found:?}"
            );
        }
    }

    #[test]
    fn c_and_cpp_find_functions_and_types() {
        let engine = SyntaxEngine::new();
        let c = "struct Point { int x; };\nint area(struct Point *p) { return p->x; }\n";
        let rows = engine.symbols(Language::C, c);
        let found: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert!(found.contains(&"Point"), "{found:?}");
        assert!(found.contains(&"area"), "{found:?}");

        let cpp = "class Widget {\npublic:\n  void draw();\n};\nvoid Widget::draw() {}\n";
        let rows = engine.symbols(Language::Cpp, cpp);
        let found: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert!(found.contains(&"Widget"), "{found:?}");
        assert!(found.contains(&"draw"), "{found:?}");
    }

    #[test]
    fn java_finds_classes_and_methods() {
        let source =
            "package a;\n\npublic class Store {\n  public int get(String key) { return 1; }\n}\n";
        let engine = SyntaxEngine::new();
        let rows = engine.symbols(Language::Java, source);
        let found: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert!(found.contains(&"Store"), "{found:?}");
        assert!(found.contains(&"get"), "{found:?}");
    }

    #[test]
    fn the_heuristic_covers_a_grammar_only_language() {
        let source = "class Widget { void draw() {} }\n";
        let engine = SyntaxEngine::new();
        let found = names(&engine, Language::CSharp, source);
        assert!(found.contains(&"Widget".to_string()), "{found:?}");
    }

    #[test]
    fn json_and_yaml_keys_are_symbols() {
        let engine = SyntaxEngine::new();
        let json = "{\n  \"name\": \"codedon\",\n  \"scripts\": {\"build\": \"vite\"}\n}\n";
        let found = names(&engine, Language::Json, json);
        assert!(found.contains(&"name".to_string()), "{found:?}");
        let yaml = "name: codedon\nscripts:\n  build: vite\n";
        let found = names(&engine, Language::Yaml, yaml);
        assert!(!found.is_empty(), "yaml keys: {found:?}");
    }

    #[test]
    fn markdown_uses_the_line_scanner() {
        let engine = SyntaxEngine::new();
        let found = names(&engine, Language::Markdown, "# Title\n## Section\n");
        assert_eq!(found, vec!["Title", "Section"]);
    }

    #[test]
    fn every_first_party_query_compiles() {
        let engine = SyntaxEngine::new();
        for (language, _) in lang::query_pack() {
            assert!(
                engine.query(language).is_some(),
                "the {} tag query does not compile",
                language.id()
            );
        }
    }

    #[test]
    fn the_query_is_compiled_once_per_language() {
        let engine = SyntaxEngine::new();
        let first = engine.query(Language::Rust);
        let second = engine.query(Language::Rust);
        assert!(first.is_some());
        assert!(
            Arc::ptr_eq(&first.expect("query"), &second.expect("query")),
            "the query cache must return the same compiled query"
        );
    }
}
