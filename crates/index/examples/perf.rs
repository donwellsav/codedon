//! The step-8 index performance harness (gate G8-5/G8-7 measurements).
//!
//! ```text
//! cargo run --release -p codedon-index --example perf -- 20000 60
//! ```
//!
//! Generates a deterministic synthetic workspace (xorshift64* seed 0x51ED2701, the same shape the
//! step-8 research used), builds the index through the real [`codedon_index::Indexer`], and reports
//! the numbers the evidence doc quotes: build time, `code.db` size, and p50/p95 for content, symbol
//! and path search. Nothing here writes into the repository; the workspace is a temp directory.
//!
//! The numbers are a live measurement of **this** build (release profile, no LTO guarantee for an
//! example), not a stored baseline: `docs/scaffold-step8-evidence.md` records the command and host.

use std::time::Instant;

use codedon_index::{Indexer, IndexerConfig, QuerySpec, SymbolQuery};
use codedon_model::AbsolutePath;

fn main() {
    let mut args = std::env::args().skip(1);
    let files: usize = args
        .next()
        .and_then(|value| value.parse().ok())
        .unwrap_or(20_000);
    let lines: usize = args
        .next()
        .and_then(|value| value.parse().ok())
        .unwrap_or(60);

    let temp = tempfile::TempDir::new().expect("temp workspace");
    std::fs::create_dir_all(temp.path().join(".git")).expect("git dir");
    std::fs::write(temp.path().join(".git/config"), "[core]\n").expect("git config");
    let generated = Instant::now();
    let total_bytes = generate(temp.path(), files, lines);
    println!(
        "fixture: {files} files, {:.1} MiB, generated in {:?}",
        total_bytes as f64 / (1024.0 * 1024.0),
        generated.elapsed()
    );

    let root = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("root");
    let indexer = Indexer::open(&root, IndexerConfig::default()).expect("open index");
    let build_started = Instant::now();
    let outcome = indexer.build().expect("build");
    let build = build_started.elapsed();
    println!(
        "build: {:?} ({:.0} files/s), outcome {outcome:?}",
        build,
        files as f64 / build.as_secs_f64().max(1e-9)
    );
    let db_path = temp.path().join(".codedon").join("index").join("code.db");
    let db_size = std::fs::metadata(&db_path)
        .map(|meta| meta.len())
        .unwrap_or(0);
    println!(
        "code.db: {:.1} MiB ({:.2}x of text)",
        db_size as f64 / (1024.0 * 1024.0),
        db_size as f64 / total_bytes.max(1) as f64
    );

    let queries = [
        "document",
        "function",
        "user_id",
        "handle_request",
        "SELECT",
        "café",
        "value",
        "store",
        "config",
        "result",
        "error",
        "index",
        "parse",
        "handler",
        "cache",
        "buffer",
        "queue",
        "worker",
        "signal",
        "render",
    ];
    let mut ranked = Vec::new();
    let mut content = Vec::new();
    let mut symbols = Vec::new();
    let mut paths = Vec::new();
    for query in queries {
        let spec = QuerySpec::new(vec![query.to_string()])
            .normalized()
            .expect("spec");
        let started = Instant::now();
        let result = indexer.search_content_ranked(&spec).expect("ranked search");
        ranked.push((started.elapsed(), result.hits.len()));
        let started = Instant::now();
        let result = indexer.search_content(&spec).expect("content search");
        content.push((started.elapsed(), result.hits.len()));
        let started = Instant::now();
        let result = indexer
            .search_symbols(&spec, &SymbolQuery::default())
            .expect("symbol search");
        symbols.push((started.elapsed(), result.hits.len()));
        let started = Instant::now();
        let result = indexer.search_paths(&spec).expect("path search");
        paths.push((started.elapsed(), result.hits.len()));
    }
    report("content-rank", &ranked);
    report("content+snippets", &content);
    report("symbol", &symbols);
    report("path", &paths);

    // Incremental: 200 changed files with a different digest.
    let started = Instant::now();
    let mut changed = 0_u32;
    for index in 0..200 {
        let relative =
            codedon_model::RootRelativePath::parse(&format!("src/file{index}.rs")).expect("path");
        let text = format!("// changed {index}\nfn changed_{index}() {{}}\n");
        std::fs::write(temp.path().join(relative.as_str()), text).expect("write");
        if indexer.sync_file(&relative, None).expect("sync")
            == codedon_index::ChangeOutcome::Indexed
        {
            changed += 1;
        }
    }
    let elapsed = started.elapsed();
    println!(
        "incremental: {changed} files in {:?} ({:.3} ms/file)",
        elapsed,
        elapsed.as_secs_f64() * 1000.0 / changed.max(1) as f64
    );

    // Size after closing the writer: SQLite checkpoints the WAL on the last connection close, so
    // measuring before the drop would include uncheckpointed pages.
    drop(indexer);
    let db_size = std::fs::metadata(&db_path)
        .map(|meta| meta.len())
        .unwrap_or(0);
    println!(
        "code.db after close: {:.1} MiB ({:.2}x of text)",
        db_size as f64 / (1024.0 * 1024.0),
        db_size as f64 / total_bytes.max(1) as f64
    );
}

fn report(label: &str, samples: &[(std::time::Duration, usize)]) {
    let mut millis: Vec<f64> = samples
        .iter()
        .map(|(elapsed, _)| elapsed.as_secs_f64() * 1000.0)
        .collect();
    millis.sort_by(f64::total_cmp);
    let p50 = millis[millis.len() / 2];
    let p95 = millis[(millis.len() * 95 / 100).min(millis.len() - 1)];
    let hits: usize = samples.iter().map(|(_, hits)| *hits).sum();
    println!(
        "{label}: p50 {p50:.2} ms, p95 {p95:.2} ms over {} queries ({hits} hits)",
        samples.len()
    );
}

/// Deterministic synthetic source files (xorshift64* seed 0x51ED2701), mixed-language shape.
fn generate(root: &std::path::Path, files: usize, lines: usize) -> u64 {
    const WORDS: &[&str] = &[
        "store",
        "config",
        "result",
        "error",
        "index",
        "parse",
        "handler",
        "cache",
        "buffer",
        "queue",
        "worker",
        "signal",
        "render",
        "document",
        "user_id",
        "handle_request",
        "value",
        "let",
        "fn",
        "impl",
        "struct",
        "return",
        "match",
        "if",
        "else",
        "for",
        "while",
        "async",
        "await",
        "mut",
        "pub",
        "use",
        "mod",
        "trait",
        "enum",
    ];
    let mut state: u64 = 0x51ED_2701;
    let mut next = || {
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        state.wrapping_mul(0x2545_F491_4F6C_DD1D)
    };
    let mut total = 0_u64;
    let extensions = ["rs", "ts", "py", "go", "cpp"];
    for index in 0..files {
        let extension = extensions[index % extensions.len()];
        let mut text = String::with_capacity(lines * 40);
        for line in 0..lines {
            let word_a = WORDS[(next() as usize) % WORDS.len()];
            let word_b = WORDS[(next() as usize) % WORDS.len()];
            let number = next() % 1000;
            match extension {
                "rs" => {
                    if line == 0 {
                        text.push_str(&format!("pub fn function_{index}() -> usize {{\n"));
                    } else if line + 1 == lines {
                        text.push_str("}\n");
                    } else {
                        text.push_str(&format!(
                            "    let {word_a} = call_{word_b}({number}); // {word_a} {word_b}\n"
                        ));
                    }
                }
                "ts" => text.push_str(&format!(
                    "export function handler_{index}_{line}() {{ return {word_a}_{word_b}({number}); }}\n"
                )),
                "py" => text.push_str(&format!(
                    "def method_{index}_{line}():\n    return {word_a}_{word_b} + {number}\n"
                )),
                "go" => text.push_str(&format!(
                    "func Function{index}{line}() int {{ return {number} }}\n"
                )),
                _ => text.push_str(&format!(
                    "int handler_{index}_{line}() {{ return {word_a}_{word_b} + {number}; }}\n"
                )),
            }
        }
        let path = root.join(format!("src/file{index}.{extension}"));
        if index == 0 {
            std::fs::create_dir_all(root.join("src")).expect("src dir");
        }
        std::fs::write(&path, &text).expect("write fixture");
        total += text.len() as u64;
    }
    total
}
