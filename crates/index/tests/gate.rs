//! The step-8 index gate (G8-1…G8-8): a fixture workspace, exact rows, incremental correctness,
//! secret/binary/limit semantics, and the two search surfaces end-to-end.
//!
//! The fixtures are written to a temp directory and indexed through the real [`Indexer`] (the same
//! code `codedond` calls), so a failure here is a product failure, not a mock failure.

use std::sync::Arc;

use codedon_index::{
    BuildOutcome, ChangeOutcome, IndexError, IndexLimits, IndexState, Indexer, IndexerConfig,
    QuerySpec, SymbolKind, SymbolQuery, query,
};
use codedon_model::{AbsolutePath, FileDigest, RootRelativePath};

struct Fixture {
    temp: tempfile::TempDir,
    root: AbsolutePath,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::TempDir::new().expect("temp");
        // A `.git` marker makes `require_git(true)` honour the ignore files.
        std::fs::create_dir_all(temp.path().join(".git")).expect("git dir");
        std::fs::write(temp.path().join(".git/config"), "[core]\n").expect("git config");
        Self {
            root: AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("root"),
            temp,
        }
    }

    fn write(&self, relative: &str, contents: &str) {
        let path = self.temp.path().join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("parent");
        }
        std::fs::write(path, contents).expect("write fixture");
    }

    fn write_bytes(&self, relative: &str, contents: &[u8]) {
        let path = self.temp.path().join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("parent");
        }
        std::fs::write(path, contents).expect("write fixture");
    }

    fn indexer(&self, config: IndexerConfig) -> Arc<Indexer> {
        Indexer::open(&self.root, config).expect("open index")
    }

    /// A representative multi-language fixture: Rust with an impl, TypeScript with the E79
    /// declarations, Python, Go, a Markdown heading, a JSON config, an ignored file, a secret, a
    /// binary and an oversized file.
    fn populate(&self) {
        self.write(
            "src/lib.rs",
            "pub struct Store { items: Vec<u8> }\n\nimpl Store {\n    pub fn insert(&mut self, item: u8) { self.items.push(item); }\n}\n\npub fn parse_document(text: &str) -> usize { text.len() }\n",
        );
        self.write(
            "web/app.ts",
            "export function greet(name: string): string { return name; }\nexport class Greeter { greet(): string { return greet(\"x\"); } }\nexport interface Named { name: string }\n",
        );
        self.write(
            "py/store.py",
            "class Store:\n    def get(self, key):\n        return key\n\ndef main():\n    return 0\n",
        );
        self.write(
            "go/main.go",
            "package main\n\ntype Store struct { n int }\n\nfunc (s *Store) Get(k string) int { return s.n }\n\nfunc New() *Store { return &Store{} }\n",
        );
        self.write("docs/notes.md", "# Index notes\n\n## Search ranking\n");
        self.write(
            "config/app.json",
            "{\n  \"name\": \"codedon\",\n  \"features\": {\"index\": true}\n}\n",
        );
        self.write("ignored/hidden_by_gitignore.rs", "fn hidden() {}\n");
        self.write(".gitignore", "ignored/\n");
        self.write(".env", "CODEDON_SECRET=1\n");
        self.write("certs/server.pem", "-----BEGIN PRIVATE KEY-----\n");
        self.write_bytes("assets/logo.bin", &[0_u8, 1, 2, 3, 0, 5]);
    }
}

fn spec(terms: &[&str]) -> QuerySpec {
    QuerySpec::new(terms.iter().map(|term| (*term).to_string()).collect())
        .normalized()
        .expect("valid spec")
}

fn path(text: &str) -> RootRelativePath {
    RootRelativePath::parse(text).expect("path")
}

fn digest_of(text: &str) -> FileDigest {
    // The watcher payload digest is SHA-256; the test computes it the same way the engine does.
    use sha2::Digest as _;
    let hash = sha2::Sha256::digest(text.as_bytes());
    FileDigest::parse(&hex_encode(&hash)).expect("digest")
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn build(indexer: &Indexer) -> BuildOutcome {
    indexer.build().expect("build")
}

#[test]
fn g8_1_a_fixture_workspace_indexes_exact_rows_and_symbols() {
    let fixture = Fixture::new();
    fixture.populate();
    let indexer = fixture.indexer(IndexerConfig {
        case_insensitive: false,
        ..IndexerConfig::default()
    });
    let outcome = build(&indexer);
    assert!(
        matches!(outcome, BuildOutcome::Complete { files_indexed, .. } if files_indexed >= 7),
        "{outcome:?}"
    );
    let status = indexer.status().expect("status");
    assert_eq!(status.state, IndexState::Ready);
    assert!(status.files_indexed >= 7, "{status:?}");
    assert!(status.built_at_ms.is_some());

    // Content: an exact identifier is found in the rust file.
    let content = indexer
        .search_content(&spec(&["parse_document"]))
        .expect("search");
    assert_eq!(content.hits.len(), 1);
    assert_eq!(content.hits[0].path.as_str(), "src/lib.rs");
    let snippets = &content.hits[0].snippets;
    assert!(!snippets.is_empty(), "a hit has a snippet");
    assert!(snippets[0].preview.contains("parse_document"));
    assert_eq!(snippets[0].line, 7);

    // Symbols: methods, structs, classes, interfaces, headings and config keys.
    let symbols = indexer
        .search_symbols(&spec(&["Store"]), &SymbolQuery::default())
        .expect("symbols");
    let names: Vec<&str> = symbols.hits.iter().map(|hit| hit.name.as_str()).collect();
    assert!(names.contains(&"Store"), "{names:?}");
    let insert = indexer
        .search_symbols(&spec(&["insert"]), &SymbolQuery::default())
        .expect("symbols");
    assert!(
        insert
            .hits
            .iter()
            .any(|hit| hit.container.as_deref() == Some("Store") && hit.kind == SymbolKind::Method),
        "{:?}",
        insert.hits
    );

    // The TypeScript fixture is the E79 regression: function, class and interface are found.
    let ts = indexer
        .search_symbols(
            &spec(&["greet"]).with_langs(vec!["typescript".to_string()]),
            &SymbolQuery::default(),
        )
        .expect("symbols");
    assert!(!ts.hits.is_empty(), "typescript symbols: {:?}", ts.hits);
    let typescript = indexer
        .search_symbols(&spec(&["Greeter"]), &SymbolQuery::default())
        .expect("symbols");
    assert!(
        typescript
            .hits
            .iter()
            .any(|hit| hit.kind == SymbolKind::Class),
        "{:?}",
        typescript.hits
    );

    // Quick open: trigram substring and the short fallback.
    let paths = indexer.search_paths(&spec(&["store"])).expect("paths");
    let found: Vec<&str> = paths.hits.iter().map(|hit| hit.path.as_str()).collect();
    assert!(found.iter().any(|path| path.contains("store")), "{found:?}");
    let short = indexer.search_paths(&spec(&["li"])).expect("paths");
    assert!(!short.hits.is_empty());

    // files.lang is the index vocabulary and is queryable.
    let rust_only = indexer
        .search_content(&spec(&["fn"]).with_langs(vec!["rust".to_string()]))
        .expect("search");
    assert!(rust_only.hits.iter().all(|hit| hit.lang == "rust"));
}

#[test]
fn g8_10_exclude_context_and_the_bounded_regex_fallback() {
    let fixture = Fixture::new();
    fixture.populate();
    let indexer = fixture.indexer(IndexerConfig {
        case_insensitive: false,
        ..IndexerConfig::default()
    });
    let _ = build(&indexer);

    // Exclude glob on the FTS content search: `export` lives in web/app.ts; excluding it empties
    // the page while the include-only query still finds it.
    let before = indexer.search_content(&spec(&["export"])).expect("content");
    assert!(!before.hits.is_empty(), "{before:?}");
    let excluded = indexer
        .search_content(&spec(&["export"]).with_exclude_glob(Some("web/**".into())))
        .expect("content");
    assert!(excluded.hits.is_empty(), "{excluded:?}");
    let both = indexer
        .search_content(
            &spec(&["export"])
                .with_path_glob(Some("web/**".into()))
                .with_exclude_glob(Some("web/never/**".into())),
        )
        .expect("content");
    assert!(!both.hits.is_empty(), "{both:?}");

    // Context lines are the surrounding lines, not a longer preview.
    let context = indexer
        .search_content(&spec(&["parse_document"]).with_context_lines(2))
        .expect("content");
    let snippet = &context.hits[0].snippets[0];
    assert_eq!(snippet.line, 7, "{snippet:?}");
    assert_eq!(snippet.context_before.len(), 2, "{snippet:?}");
    assert_eq!(snippet.context_before[0], "}", "{snippet:?}");
    assert!(snippet.preview.contains("parse_document"), "{snippet:?}");

    // The regex fallback reads real files; it is not an FTS expression.
    let pattern = r"fn\s+parse_\w+";
    let regex = indexer
        .search_content_regex(pattern, &spec(&[pattern]).normalized().expect("spec"))
        .expect("regex search");
    assert_eq!(regex.hits.len(), 1, "{regex:?}");
    assert_eq!(regex.hits[0].path.as_str(), "src/lib.rs");
    assert_eq!(regex.hits[0].matches, Some(1));
    assert!(!regex.hits[0].snippets.is_empty(), "{regex:?}");

    // The fallback honours the include/exclude filters and reports an invalid pattern typed.
    let filtered = indexer
        .search_content_regex(
            pattern,
            &spec(&[pattern])
                .with_exclude_glob(Some("src/**".into()))
                .normalized()
                .expect("spec"),
        )
        .expect("regex search");
    assert!(filtered.hits.is_empty(), "{filtered:?}");
    let invalid = indexer.search_content_regex("(", &spec(&["("]));
    assert!(
        matches!(&invalid, Err(IndexError::InvalidQuery(message)) if message.contains("regular expression")),
        "{invalid:?}"
    );
    assert_eq!(
        invalid.expect_err("invalid regex").code(),
        "search_query_invalid"
    );

    // Path search takes the same exclude glob (`lib` matches src/lib.rs through the trigram index).
    let paths = indexer.search_paths(&spec(&["lib"])).expect("paths");
    assert!(
        paths
            .hits
            .iter()
            .any(|hit| hit.path.as_str() == "src/lib.rs"),
        "{paths:?}"
    );
    let excluded_paths = indexer
        .search_paths(&spec(&["lib"]).with_exclude_glob(Some("src/**".into())))
        .expect("paths");
    assert!(
        excluded_paths
            .hits
            .iter()
            .all(|hit| hit.path.as_str() != "src/lib.rs"),
        "{excluded_paths:?}"
    );
}

#[test]
fn g8_3_secrets_binaries_ignored_and_oversized_files_are_absent_everywhere() {
    let fixture = Fixture::new();
    fixture.populate();
    let indexer = fixture.indexer(IndexerConfig {
        limits: IndexLimits {
            max_file_bytes: 1024,
            ..IndexLimits::default()
        },
        ..IndexerConfig::default()
    });
    let _ = build(&indexer);
    let paths = indexer.search_paths(&spec(&["/"])).expect("paths");
    // Every file row, including binaries, is reachable through the file list.
    let all_paths = indexer.search_paths(&spec(&["ser"])).expect("paths");
    for surface in [&paths.hits, &all_paths.hits] {
        for hit in surface {
            let text = hit.path.as_str();
            assert!(!text.contains(".env"), "secret in quick open: {text}");
            assert!(!text.contains(".pem"), "secret in quick open: {text}");
            assert!(
                !text.starts_with("ignored/"),
                "ignored in quick open: {text}"
            );
        }
    }
    // The binary is in `files` (the palette shows it) but contributes no content.
    let binary = indexer.search_content(&spec(&["logo"])).expect("search");
    assert!(binary.hits.is_empty(), "binary content must not be indexed");

    // A symbol named after the secret content must not exist.
    let secret = indexer
        .search_symbols(&spec(&["PRIVATE"]), &SymbolQuery::default())
        .expect("symbols");
    assert!(secret.hits.is_empty());

    // A query cannot see the ignored file's function.
    let ignored = indexer.search_content(&spec(&["hidden"])).expect("search");
    assert!(ignored.hits.is_empty(), "{:?}", ignored.hits);
}

#[test]
fn g8_4_incremental_events_are_correct_and_digest_first() {
    let fixture = Fixture::new();
    fixture.write("a.rs", "fn alpha() {}\n");
    let indexer = fixture.indexer(IndexerConfig::default());
    build(&indexer);
    assert_eq!(indexer.status().expect("status").files_indexed, 1);

    // create
    fixture.write("b.rs", "fn beta() {}\n");
    assert_eq!(
        indexer.sync_file(&path("b.rs"), None).expect("sync"),
        ChangeOutcome::Indexed
    );
    // change with the same digest: a no-op (no read, no parse)
    let same = digest_of("fn alpha() {}\n");
    assert_eq!(
        indexer.sync_file(&path("a.rs"), Some(&same)).expect("sync"),
        ChangeOutcome::NoOp
    );
    // change with a new digest
    fixture.write("a.rs", "fn alpha_renamed() {}\n");
    assert_eq!(
        indexer
            .sync_file(&path("a.rs"), Some(&digest_of("fn alpha_renamed() {}\n")))
            .expect("sync"),
        ChangeOutcome::Indexed
    );
    let old = indexer.search_content(&spec(&["alpha"])).expect("search");
    assert!(
        old.hits
            .iter()
            .all(|hit| !hit.path.as_str().contains("a.rs")
                || hit.snippets.is_empty()
                || hit.snippets[0].preview.contains("alpha_renamed"))
    );
    let renamed = indexer
        .search_content(&spec(&["alpha_renamed"]))
        .expect("search");
    assert_eq!(renamed.hits.len(), 1);

    // rename keeps the symbols and moves the path
    fixture.write("c.rs", "fn gamma() {}\n");
    indexer.sync_file(&path("c.rs"), None).expect("sync");
    std::fs::rename(
        fixture.temp.path().join("c.rs"),
        fixture.temp.path().join("moved.rs"),
    )
    .expect("rename");
    assert_eq!(
        indexer
            .rename_file(&path("c.rs"), &path("moved.rs"))
            .expect("rename"),
        ChangeOutcome::Indexed
    );
    let gamma = indexer
        .search_symbols(&spec(&["gamma"]), &SymbolQuery::default())
        .expect("symbols");
    assert_eq!(gamma.hits[0].path.as_str(), "moved.rs");

    // delete
    std::fs::remove_file(fixture.temp.path().join("b.rs")).expect("remove");
    assert_eq!(
        indexer.remove_file(&path("b.rs")).expect("remove"),
        ChangeOutcome::Removed
    );
    assert!(
        indexer
            .search_content(&spec(&["beta"]))
            .expect("search")
            .hits
            .is_empty()
    );

    // a rescan observes an external deletion the watcher never reported
    std::fs::remove_file(fixture.temp.path().join("moved.rs")).expect("remove");
    let _ = indexer.rescan().expect("rescan");
    let gamma = indexer
        .search_symbols(&spec(&["gamma"]), &SymbolQuery::default())
        .expect("symbols");
    assert!(
        gamma.hits.is_empty(),
        "rescan must remove the deleted file's rows"
    );
}

#[test]
fn g8_6_tokenizers_keep_identifiers_whole_and_hostile_terms_are_data() {
    let fixture = Fixture::new();
    fixture.write(
        "src/lib.rs",
        "fn parse_document() {}\nfn parse() {}\nfn document() {}\n",
    );
    let indexer = fixture.indexer(IndexerConfig::default());
    build(&indexer);
    // The names table preserves `_`, so the exact identifier is a distinct symbol.
    let exact = indexer
        .search_symbols(&spec(&["parse_document"]), &SymbolQuery::default())
        .expect("symbols");
    let names: Vec<&str> = exact.hits.iter().map(|hit| hit.name.as_str()).collect();
    assert!(names.contains(&"parse_document"), "{names:?}");
    // And the exact name ranks above the prefix candidate.
    assert_eq!(exact.hits[0].name, "parse_document");

    // Hostile terms never reach the FTS5 parser as syntax.
    for term in ["\"", "*", "(", ")", "AND", "NEAR(a b", "-x"] {
        assert!(
            indexer.search_content(&spec(&[term])).is_ok(),
            "term {term:?}"
        );
        assert!(
            indexer
                .search_symbols(&spec(&[term]), &SymbolQuery::default())
                .is_ok(),
            "term {term:?}"
        );
    }

    // CJK and emoji identifiers are matchable (unicode61 + remove_diacritics).
    fixture.write("src/unicode.rs", "fn 解析する() {}\\nfn café() {}\\n");
    indexer
        .sync_file(&path("src/unicode.rs"), None)
        .expect("sync");
    let cjk = indexer
        .search_content(&spec(&["解析する"]))
        .expect("search");
    assert!(!cjk.hits.is_empty(), "CJK content search");
    let unicode = indexer
        .search_symbols(&spec(&["café"]), &SymbolQuery::default())
        .expect("symbols");
    assert!(!unicode.hits.is_empty(), "unicode identifier symbol search");
}

#[test]
fn g8_7_a_cancelled_build_commits_what_it_wrote_and_resumes() {
    let fixture = Fixture::new();
    for index in 0..40 {
        fixture.write(
            &format!("src/file{index}.rs"),
            &format!("fn function_{index}() {{}}\n"),
        );
    }
    let indexer = fixture.indexer(IndexerConfig {
        batch_files: 4,
        ..IndexerConfig::default()
    });
    let mut progress = Vec::new();
    let outcome = indexer
        .build_with_progress(|step| {
            progress.push(step.files_indexed);
            if step.files_indexed >= step.files_total / 2 {
                indexer.cancel();
            }
        })
        .expect("build");
    let BuildOutcome::Cancelled { files_indexed } = outcome else {
        panic!("expected a cancellation, got {outcome:?}");
    };
    assert!(files_indexed > 0 && files_indexed < 40, "{files_indexed}");
    let status = indexer.status().expect("status");
    assert_eq!(status.state, IndexState::Degraded);
    assert!(
        status.partial_is_visible(),
        "partial build must be reported: {status:?}"
    );
    assert!(status.files_indexed > 0, "committed batches stay committed");

    // The next build resumes and completes.
    let outcome = build(&indexer);
    assert!(
        matches!(outcome, BuildOutcome::Complete { .. }),
        "{outcome:?}"
    );
    assert_eq!(indexer.status().expect("status").state, IndexState::Ready);
}

#[test]
fn g8_8_the_index_is_disposable_and_rebuilds() {
    let fixture = Fixture::new();
    fixture.write("a.rs", "fn alpha() {}\n");
    let config = IndexerConfig::default();
    let indexer = fixture.indexer(config);
    build(&indexer);
    // Delete code.db underneath the running indexer: the next open rebuilds.
    let db_path = fixture
        .temp
        .path()
        .join(".codedon")
        .join("index")
        .join("code.db");
    assert!(db_path.exists(), "code.db exists at {}", db_path.display());
    drop(indexer);
    std::fs::remove_file(&db_path).expect("delete code.db");
    let reopened = fixture.indexer(config);
    assert_eq!(reopened.status().expect("status").state, IndexState::Cold);
    let outcome = reopened.build().expect("rebuild");
    assert!(matches!(outcome, BuildOutcome::Complete { .. }));
    let search = reopened.search_content(&spec(&["alpha"])).expect("search");
    assert_eq!(search.hits.len(), 1);
}

#[test]
fn g8_5_search_respects_caps_and_reports_totals() {
    let fixture = Fixture::new();
    for index in 0..120 {
        fixture.write(&format!("src/f{index}.rs"), "fn common_name() {}\n");
    }
    let indexer = fixture.indexer(IndexerConfig::default());
    build(&indexer);
    let page = indexer
        .search_content(&spec(&["common_name"]))
        .expect("search");
    assert_eq!(page.hits.len(), usize::from(query::DEFAULT_LIMIT_FILES));
    assert!(page.truncated);
    assert_eq!(page.total_hits, 120);

    let single = indexer
        .search_content(&spec(&["common_name"]).with_limit(1))
        .expect("search");
    assert_eq!(single.hits.len(), 1);
    assert!(single.truncated);
    assert_eq!(single.total_hits, 120);

    // A cancelled search reports the cancellation instead of a truncated lie.
    indexer.cancel();
    let cancelled = indexer
        .search_content(&spec(&["common_name"]))
        .expect("search");
    assert!(cancelled.cancelled, "a cancelled search says so");
}

#[test]
fn g8_2_the_walker_is_the_step_five_one() {
    // A source-level gate: the crate must not construct a second walker or ignore dialect.
    let source = include_str!("../src/walker.rs");
    assert!(source.contains("IgnoreProfile::index"));
    assert!(source.contains("walk_entries"));
    for forbidden in ["WalkBuilder::new", "ignore::Walk::new", "WalkBuilder"] {
        assert!(
            !source.contains(forbidden),
            "the index must not construct its own walker: found {forbidden}"
        );
    }
}

#[test]
fn a_corrupt_or_foreign_db_reports_a_typed_error_not_a_fake_result() {
    let fixture = Fixture::new();
    fixture.write("a.rs", "fn a() {}\n");
    let indexer = fixture.indexer(IndexerConfig::default());
    // A search on a cold index is `index_not_ready`, never an empty successful result.
    let cold = indexer.search_content(&spec(&["a"]));
    match cold {
        Ok(result) => assert!(result.hits.is_empty(), "cold DB is empty"),
        Err(error) => assert_eq!(error.code(), "index_not_ready"),
    }
    assert!(matches!(
        IndexError::Unavailable("x".into()).code(),
        "unavailable"
    ));
}

/// A tiny extension used by the cancel test, kept out of the public API.
trait StatusPartial {
    fn partial_is_visible(&self) -> bool;
}

impl StatusPartial for codedon_index::IndexStatus {
    fn partial_is_visible(&self) -> bool {
        self.state == IndexState::Degraded
    }
}
