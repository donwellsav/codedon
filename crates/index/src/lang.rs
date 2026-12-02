//! Language identity for the index: extension detection, the grammar map, and the query pack map.
//!
//! The index's language id (`files.lang`) is the index's own vocabulary, not an OS MIME type and
//! not a Lezer language id. It is what `files.lang`, the `langs` search filter and the analyzer
//! identity speak, so a change here is a rebuild of `code.db` (the analyzer version is part of the
//! index identity, see [`crate::schema::ANALYZER_VERSION`]).
//!
//! ## The pack rule (research E78/E79)
//!
//! - Nine languages have a **first-party tag query** in `resources/queries/<lang>.scm`, derived
//!   from the grammar's published query and corrected where that query is wrong. The TypeScript
//!   case is the recorded reason: `tree-sitter-typescript 0.23.2`'s own `tags.scm` extracts **0**
//!   definitions from 600 ordinary TypeScript files because it matches `function_signature` and
//!   not `function_declaration` — our query matches the real declaration nodes.
//! - Grammar-only languages (C#, Ruby, PHP, Bash, Elixir, JSON, YAML, HTML, CSS, XML) are parsed
//!   and extracted through the generic definition-node heuristic in [`crate::parser`]; the body
//!   index works for all of them regardless.
//! - Markdown/TOML/SQL have no usable grammar crate (research §3.4); they use the pure
//!   [`crate::symbol::fallback_symbols`] line scanner.
//!
//! A grammar bump is a recorded upgrade with a symbol-golden diff; the ABI is asserted by a unit
//! test over [`Grammar::all`] (`TREE_SITTER_MIN_COMPATIBLE_LANGUAGE_VERSION` is 13,
//! `TREE_SITTER_LANGUAGE_VERSION` is 15 for tree-sitter 0.27.2).

use codedon_model::RootRelativePath;

/// The index language id. `Text` is the catch-all (indexed for body search, no symbols).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Language {
    /// Rust (`.rs`).
    Rust,
    /// TypeScript (`.ts`).
    TypeScript,
    /// TSX (`.tsx`).
    Tsx,
    /// JavaScript/JSX (`.js`, `.mjs`, `.cjs`, `.jsx`).
    JavaScript,
    /// Python (`.py`, `.pyi`).
    Python,
    /// Go (`.go`).
    Go,
    /// C (`.c`, `.h`).
    C,
    /// C++ (`.cc`, `.cpp`, `.cxx`, `.hpp`, `.hh`, `.hxx`).
    Cpp,
    /// Java (`.java`).
    Java,
    /// C# (`.cs`).
    CSharp,
    /// Ruby (`.rb`).
    Ruby,
    /// PHP (`.php`).
    Php,
    /// Shell (`.sh`, `.bash`, `.zsh`).
    Bash,
    /// Elixir (`.ex`, `.exs`).
    Elixir,
    /// JSON (`.json`, `.jsonc`).
    Json,
    /// YAML (`.yaml`, `.yml`).
    Yaml,
    /// HTML (`.html`, `.htm`).
    Html,
    /// CSS (`.css`).
    Css,
    /// XML (`.xml`, `.xsd`, `.xsl`, `.svg`).
    Xml,
    /// Markdown (`.md`, `.markdown`, `.mdx`): body search + heading fallback symbols.
    Markdown,
    /// TOML (`.toml`): body search + table fallback symbols.
    Toml,
    /// SQL (`.sql`): body search + DDL/function fallback symbols.
    Sql,
    /// Anything else: body search only.
    Text,
}

/// The grammar a [`Language`] parses with, when it has one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grammar {
    /// `tree-sitter-rust` 0.24.2.
    Rust,
    /// `tree-sitter-typescript` 0.23.2 (`LANGUAGE_TYPESCRIPT`).
    TypeScript,
    /// `tree-sitter-typescript` 0.23.2 (`LANGUAGE_TSX`).
    Tsx,
    /// `tree-sitter-javascript` 0.25.0.
    JavaScript,
    /// `tree-sitter-python` 0.25.0.
    Python,
    /// `tree-sitter-go` 0.25.0.
    Go,
    /// `tree-sitter-c` 0.24.2.
    C,
    /// `tree-sitter-cpp` 0.23.4.
    Cpp,
    /// `tree-sitter-java` 0.23.5.
    Java,
    /// `tree-sitter-c-sharp` 0.24.0.
    CSharp,
    /// `tree-sitter-ruby` 0.23.1.
    Ruby,
    /// `tree-sitter-php` 0.25.2 (`LANGUAGE_PHP`).
    Php,
    /// `tree-sitter-bash` 0.25.1.
    Bash,
    /// `tree-sitter-elixir` 0.3.5.
    Elixir,
    /// `tree-sitter-json` 0.24.8.
    Json,
    /// `tree-sitter-yaml` 0.7.2.
    Yaml,
    /// `tree-sitter-html` 0.23.2.
    Html,
    /// `tree-sitter-css` 0.25.0.
    Css,
    /// `tree-sitter-xml` 0.7.0 (`LANGUAGE_XML`).
    Xml,
}

impl Grammar {
    /// Every grammar in the pack, for the ABI assertion and the pack golden.
    #[must_use]
    pub const fn all() -> &'static [Grammar] {
        &[
            Self::Rust,
            Self::TypeScript,
            Self::Tsx,
            Self::JavaScript,
            Self::Python,
            Self::Go,
            Self::C,
            Self::Cpp,
            Self::Java,
            Self::CSharp,
            Self::Ruby,
            Self::Php,
            Self::Bash,
            Self::Elixir,
            Self::Json,
            Self::Yaml,
            Self::Html,
            Self::Css,
            Self::Xml,
        ]
    }

    /// The compiled tree-sitter language.
    ///
    /// The grammar crates expose a `LanguageFn` constant; `Language::new` is the only conversion.
    /// This function is the **one** place a grammar crate is named, so the pack is data.
    #[must_use]
    pub fn language(self) -> tree_sitter::Language {
        use tree_sitter::Language as TsLanguage;
        match self {
            Self::Rust => TsLanguage::new(tree_sitter_rust::LANGUAGE),
            Self::TypeScript => TsLanguage::new(tree_sitter_typescript::LANGUAGE_TYPESCRIPT),
            Self::Tsx => TsLanguage::new(tree_sitter_typescript::LANGUAGE_TSX),
            Self::JavaScript => TsLanguage::new(tree_sitter_javascript::LANGUAGE),
            Self::Python => TsLanguage::new(tree_sitter_python::LANGUAGE),
            Self::Go => TsLanguage::new(tree_sitter_go::LANGUAGE),
            Self::C => TsLanguage::new(tree_sitter_c::LANGUAGE),
            Self::Cpp => TsLanguage::new(tree_sitter_cpp::LANGUAGE),
            Self::Java => TsLanguage::new(tree_sitter_java::LANGUAGE),
            Self::CSharp => TsLanguage::new(tree_sitter_c_sharp::LANGUAGE),
            Self::Ruby => TsLanguage::new(tree_sitter_ruby::LANGUAGE),
            Self::Php => TsLanguage::new(tree_sitter_php::LANGUAGE_PHP),
            Self::Bash => TsLanguage::new(tree_sitter_bash::LANGUAGE),
            Self::Elixir => TsLanguage::new(tree_sitter_elixir::LANGUAGE),
            Self::Json => TsLanguage::new(tree_sitter_json::LANGUAGE),
            Self::Yaml => TsLanguage::new(tree_sitter_yaml::LANGUAGE),
            Self::Html => TsLanguage::new(tree_sitter_html::LANGUAGE),
            Self::Css => TsLanguage::new(tree_sitter_css::LANGUAGE),
            Self::Xml => TsLanguage::new(tree_sitter_xml::LANGUAGE_XML),
        }
    }

    /// The grammar's ABI version (asserted compatible at test time, recorded in the evidence).
    #[must_use]
    pub fn abi_version(self) -> usize {
        self.language().abi_version()
    }
}

impl Language {
    /// The source-file mapping: every language in the index vocabulary.
    #[must_use]
    pub const fn all() -> &'static [Language] {
        &[
            Self::Rust,
            Self::TypeScript,
            Self::Tsx,
            Self::JavaScript,
            Self::Python,
            Self::Go,
            Self::C,
            Self::Cpp,
            Self::Java,
            Self::CSharp,
            Self::Ruby,
            Self::Php,
            Self::Bash,
            Self::Elixir,
            Self::Json,
            Self::Yaml,
            Self::Html,
            Self::Css,
            Self::Xml,
            Self::Markdown,
            Self::Toml,
            Self::Sql,
            Self::Text,
        ]
    }

    /// The wire/index id (`rust`, `typescript`, …).
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::TypeScript => "typescript",
            Self::Tsx => "tsx",
            Self::JavaScript => "javascript",
            Self::Python => "python",
            Self::Go => "go",
            Self::C => "c",
            Self::Cpp => "cpp",
            Self::Java => "java",
            Self::CSharp => "csharp",
            Self::Ruby => "ruby",
            Self::Php => "php",
            Self::Bash => "bash",
            Self::Elixir => "elixir",
            Self::Json => "json",
            Self::Yaml => "yaml",
            Self::Html => "html",
            Self::Css => "css",
            Self::Xml => "xml",
            Self::Markdown => "markdown",
            Self::Toml => "toml",
            Self::Sql => "sql",
            Self::Text => "text",
        }
    }

    /// Parse an index language id. Unknown ids are `None` (the store validates filters so a typo
    /// never becomes an empty result pretending success).
    #[must_use]
    pub fn from_id(text: &str) -> Option<Self> {
        Self::all().iter().copied().find(|lang| lang.id() == text)
    }

    /// The grammar, when the language has one.
    #[must_use]
    pub const fn grammar(self) -> Option<Grammar> {
        match self {
            Self::Rust => Some(Grammar::Rust),
            Self::TypeScript => Some(Grammar::TypeScript),
            Self::Tsx => Some(Grammar::Tsx),
            Self::JavaScript => Some(Grammar::JavaScript),
            Self::Python => Some(Grammar::Python),
            Self::Go => Some(Grammar::Go),
            Self::C => Some(Grammar::C),
            Self::Cpp => Some(Grammar::Cpp),
            Self::Java => Some(Grammar::Java),
            Self::CSharp => Some(Grammar::CSharp),
            Self::Ruby => Some(Grammar::Ruby),
            Self::Php => Some(Grammar::Php),
            Self::Bash => Some(Grammar::Bash),
            Self::Elixir => Some(Grammar::Elixir),
            Self::Json => Some(Grammar::Json),
            Self::Yaml => Some(Grammar::Yaml),
            Self::Html => Some(Grammar::Html),
            Self::Css => Some(Grammar::Css),
            Self::Xml => Some(Grammar::Xml),
            Self::Markdown | Self::Toml | Self::Sql | Self::Text => None,
        }
    }

    /// True when this language has a first-party tag query (see the module docs for the pack rule).
    #[must_use]
    pub const fn has_query(self) -> bool {
        matches!(
            self,
            Self::Rust
                | Self::TypeScript
                | Self::Tsx
                | Self::JavaScript
                | Self::Python
                | Self::Go
                | Self::C
                | Self::Cpp
                | Self::Java
        )
    }

    /// True when the language contributes symbol rows at all (query, heuristic or line scanner).
    #[must_use]
    pub const fn has_symbols(self) -> bool {
        !matches!(self, Self::Text)
    }

    /// Detect the index language of a workspace-relative path.
    ///
    /// Extension-driven with a small filename table; case-insensitive because Windows and macOS
    /// compare names that way. `.env` never reaches this function in practice (the secret filter
    /// runs first), but `.toml`/`.json` do — config files are searchable and their keys are not
    /// symbols.
    #[must_use]
    pub fn detect(path: &RootRelativePath) -> Self {
        let text = path.as_str();
        let name = text.rsplit('/').next().unwrap_or(text);
        let folded = name.to_ascii_lowercase();
        if let Some(language) = match folded.as_str() {
            "cargo.toml" | "pyproject.toml" => Some(Self::Toml),
            "package.json" | "tsconfig.json" | "package-lock.json" => Some(Self::Json),
            _ => None,
        } {
            return language;
        }
        let Some(extension) = folded.rsplit_once('.').map(|(_, extension)| extension) else {
            return Self::Text;
        };
        match extension {
            "rs" => Self::Rust,
            "ts" | "mts" | "cts" => Self::TypeScript,
            "tsx" => Self::Tsx,
            "js" | "mjs" | "cjs" | "jsx" => Self::JavaScript,
            "py" | "pyi" => Self::Python,
            "go" => Self::Go,
            "c" | "h" => Self::C,
            "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" => Self::Cpp,
            "java" => Self::Java,
            "cs" => Self::CSharp,
            "rb" => Self::Ruby,
            "php" => Self::Php,
            "sh" | "bash" | "zsh" => Self::Bash,
            "ex" | "exs" => Self::Elixir,
            "json" | "jsonc" => Self::Json,
            "yaml" | "yml" => Self::Yaml,
            "html" | "htm" => Self::Html,
            "css" => Self::Css,
            "xml" | "xsd" | "xsl" | "svg" => Self::Xml,
            "md" | "markdown" | "mdx" => Self::Markdown,
            "toml" => Self::Toml,
            "sql" => Self::Sql,
            _ => Self::Text,
        }
    }
}

/// The first-party tag query for a language, when it has one.
///
/// The files are `include_str!`-embedded so a shipped binary never reads its own resources at
/// runtime, and a missing/corrupt query is a compile error.
#[must_use]
pub fn tag_query(language: Language) -> Option<&'static str> {
    match language {
        Language::Rust => Some(include_str!("../resources/queries/rust.scm")),
        Language::TypeScript => Some(include_str!("../resources/queries/typescript.scm")),
        Language::Tsx => Some(include_str!("../resources/queries/tsx.scm")),
        Language::JavaScript => Some(include_str!("../resources/queries/javascript.scm")),
        Language::Python => Some(include_str!("../resources/queries/python.scm")),
        Language::Go => Some(include_str!("../resources/queries/go.scm")),
        Language::C => Some(include_str!("../resources/queries/c.scm")),
        Language::Cpp => Some(include_str!("../resources/queries/cpp.scm")),
        Language::Java => Some(include_str!("../resources/queries/java.scm")),
        _ => None,
    }
}

/// The languages with a first-party query, for the pack golden.
#[must_use]
pub fn query_pack() -> Vec<(Language, &'static str)> {
    Language::all()
        .iter()
        .copied()
        .filter_map(|language| tag_query(language).map(|query| (language, query)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(text: &str) -> RootRelativePath {
        RootRelativePath::parse(text).expect("relative path")
    }

    #[test]
    fn detection_covers_the_pack() {
        let cases = [
            ("src/main.rs", Language::Rust),
            ("a/b/c.ts", Language::TypeScript),
            ("a/b/c.tsx", Language::Tsx),
            ("a/b/c.mjs", Language::JavaScript),
            ("a/b/c.py", Language::Python),
            ("a/b/c.go", Language::Go),
            ("a/b/c.cpp", Language::Cpp),
            ("a/b/c.h", Language::C),
            ("a/b/c.java", Language::Java),
            ("a/b/c.cs", Language::CSharp),
            ("a/b/c.rb", Language::Ruby),
            ("a/b/c.php", Language::Php),
            ("a/b/c.sh", Language::Bash),
            ("a/b/c.ex", Language::Elixir),
            ("a/b/c.json", Language::Json),
            ("a/b/c.yaml", Language::Yaml),
            ("a/b/c.html", Language::Html),
            ("a/b/c.css", Language::Css),
            ("a/b/c.xml", Language::Xml),
            ("README.md", Language::Markdown),
            ("Cargo.toml", Language::Toml),
            ("schema.sql", Language::Sql),
            ("LICENSE", Language::Text),
        ];
        for (text, expected) in cases {
            assert_eq!(Language::detect(&path(text)), expected, "{text}");
        }
    }

    #[test]
    fn every_language_id_round_trips() {
        for language in Language::all() {
            assert_eq!(Language::from_id(language.id()), Some(*language));
        }
        assert_eq!(Language::from_id("brainfuck"), None);
    }

    #[test]
    fn the_grammar_abi_is_compatible() {
        // TREE_SITTER_MIN_COMPATIBLE_LANGUAGE_VERSION is 13; TREE_SITTER_LANGUAGE_VERSION is 15.
        for grammar in Grammar::all() {
            let abi = grammar.abi_version();
            assert!(
                (13..=15).contains(&abi),
                "{grammar:?} grammar ABI {abi} is outside 13..=15"
            );
        }
    }

    #[test]
    fn the_query_pack_covers_the_recorded_languages() {
        let pack = query_pack();
        assert_eq!(pack.len(), 9);
        let languages: Vec<&str> = pack.iter().map(|(language, _)| language.id()).collect();
        for expected in [
            "rust",
            "typescript",
            "tsx",
            "javascript",
            "python",
            "go",
            "c",
            "cpp",
            "java",
        ] {
            assert!(
                languages.contains(&expected),
                "{expected} missing from {languages:?}"
            );
        }
        for (_, query) in pack {
            assert!(!query.trim().is_empty());
            assert!(
                query.contains("@definition."),
                "query has no definition capture"
            );
        }
    }
}
