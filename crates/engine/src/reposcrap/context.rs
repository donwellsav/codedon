//! The context pack: one candidate, a deterministic, byte-bounded Markdown brief.
//!
//! The pack is what a person or an agent pastes before reusing a candidate. It is deliberately
//! boring and bounded:
//!
//! * **deterministic** — no timestamps, no absolute paths, fixed section order, files in catalogue
//!   order and symbols by file/line; two runs over the same scrapbook produce identical Markdown;
//! * **bounded** — a hard byte ceiling (default 8 KiB, clamp 512 B–64 KiB). When the pack does not
//!   fit, quotas shrink in a fixed order (usage examples, then API symbols beyond five, then a
//!   deterministic truncation marker), and `trimmed`/`truncated` report what happened;
//! * **evidence, not execution** — everything is read from `catalog.json` and the payload/clone.
//!   Nothing is built, tested, fetched or executed; `build.status` is carried through unchanged.
//!
//! Symbol discovery is a lexical scan (regex, not a parser) and usage examples are grep matches,
//! not compiled examples; the pack says so in place.

use std::path::{Path, PathBuf};

use codedon_api::ErrorCode;
use codedon_api::{ReposcrapContextResponse, ReposcrapSourceView, ReposcrapSymbolView};
use regex::Regex;

use super::detect::Candidate;
use super::extract::Catalog;
use super::walk;

/// One context request.
pub struct ContextInput<'a> {
    /// The scrapbook directory.
    pub book_dir: &'a Path,
    /// The clone working tree.
    pub clone_root: &'a Path,
    /// The catalogue (for provenance and sibling files).
    pub catalog: &'a Catalog,
    /// The candidate the pack is about.
    pub candidate: &'a Candidate,
    /// The hard ceiling in bytes.
    pub max_bytes: u64,
}

/// Build one context pack.
pub fn build(input: &ContextInput<'_>) -> Result<ReposcrapContextResponse, ErrorCode> {
    let max_bytes = input.max_bytes.clamp(
        codedon_api::REPOSCRAP_CONTEXT_MIN_BYTES,
        codedon_api::REPOSCRAP_CONTEXT_MAX_BYTES,
    );
    let files = candidate_text_files(input);
    let symbols = discover_symbols(&files, &input.candidate.language);
    let mut trimmed: Vec<String> = Vec::new();
    let mut truncated = false;

    let mut markdown = render(
        input,
        &symbols,
        &files,
        usize::MAX,
        &mut trimmed,
        &mut truncated,
    );
    if u64::try_from(markdown.len()).unwrap_or(u64::MAX) > max_bytes {
        // Fixed trim order: usage, then symbols beyond five, then a hard deterministic cut.
        markdown = render(input, &symbols, &files, 5, &mut trimmed, &mut truncated);
    }
    if u64::try_from(markdown.len()).unwrap_or(u64::MAX) > max_bytes {
        trimmed.push("deterministic truncation to the byte budget".to_string());
        truncated = true;
        let budget = usize::try_from(max_bytes).unwrap_or(usize::MAX);
        markdown = truncate_markdown(&markdown, budget);
    }
    let bytes = u64::try_from(markdown.len()).unwrap_or(u64::MAX);
    Ok(ReposcrapContextResponse {
        format: codedon_api::REPOSCRAP_CONTEXT_FORMAT.to_string(),
        book: input.catalog.name.clone(),
        id: input.candidate.id.clone(),
        kind: input.candidate.kind.clone(),
        title: input.candidate.title.clone(),
        summary: input.candidate.summary.clone(),
        source: ReposcrapSourceView {
            url: input.catalog.url.clone(),
            commit: input.catalog.commit.clone(),
            branch: input.catalog.branch.clone(),
        },
        licence: input.candidate.licence.spdx.clone(),
        policy: input.catalog.policy.clone(),
        index_only: input.candidate.index_only,
        payload_dir: input
            .candidate
            .payload_path
            .clone()
            .unwrap_or_else(|| format!("repo/{}", input.candidate.dir)),
        entry: input.candidate.entry.clone(),
        symbols,
        wiring: wiring(input),
        risks: risks(input, &files),
        how_to_copy: how_to_copy(input),
        markdown,
        bytes,
        max_bytes,
        trimmed,
        truncated,
    })
}

/// One readable candidate file (path + text).
struct TextFile {
    path: String,
    text: String,
}

/// Resolve one candidate-relative file from the payload or the clone.
fn candidate_file(input: &ContextInput<'_>, relative: &str) -> Option<String> {
    let path: PathBuf = if let Some(payload) = input.candidate.payload_path.as_deref() {
        input.book_dir.join(payload).join(relative)
    } else {
        input.clone_root.join(relative)
    };
    walk::read_text(&path, relative)
}

/// The candidate's readable payload files, in catalogue order.
fn candidate_text_files(input: &ContextInput<'_>) -> Vec<TextFile> {
    let mut files = Vec::new();
    for file in &input.candidate.payload {
        if files.len() >= 400 {
            break;
        }
        if let Some(text) = candidate_file(input, &file.path) {
            files.push(TextFile {
                path: file.path.clone(),
                text,
            });
        }
    }
    files
}

// ── API surface ────────────────────────────────────────────────────────────────────────────

/// The per-language declaration regexes (lexical, not a parser).
fn symbol_regex(language: &str) -> Option<Regex> {
    let pattern = match language {
        "rust" => {
            r"(?m)^\s*pub\s+(?:async\s+)?(?:unsafe\s+)?(fn|struct|enum|trait|type|const|mod)\s+([A-Za-z_][A-Za-z0-9_]*)"
        }
        "javascript" | "typescript" => {
            r"(?m)^\s*export\s+(?:default\s+)?(?:async\s+)?(?:function|class|const|let|interface|type|enum)\s+([A-Za-z_$][A-Za-z0-9_$]*)"
        }
        "python" => r"(?m)^(?:async\s+)?(def|class)\s+([A-Za-z_][A-Za-z0-9_]*)",
        _ => return None,
    };
    Regex::new(pattern).ok()
}

/// Up to ten public symbols, symbols by file/line (deterministic).
fn discover_symbols(files: &[TextFile], language: &str) -> Vec<ReposcrapSymbolView> {
    let Some(regex) = symbol_regex(language) else {
        return Vec::new();
    };
    let mut symbols = Vec::new();
    for file in files {
        for (index, line) in file.text.lines().enumerate() {
            let Some(captures) = regex.captures(line) else {
                continue;
            };
            let (kind, name) = if captures.len() == 3 {
                (
                    captures.get(1).map(|value| value.as_str()).unwrap_or("fn"),
                    captures.get(2).map(|value| value.as_str()).unwrap_or(""),
                )
            } else {
                (
                    "function",
                    captures.get(1).map(|value| value.as_str()).unwrap_or(""),
                )
            };
            if name.is_empty() {
                continue;
            }
            symbols.push(ReposcrapSymbolView {
                name: name.to_string(),
                kind: kind.to_string(),
                file: file.path.clone(),
                line: u64::try_from(index + 1).unwrap_or(u64::MAX),
                signature: line.trim().chars().take(160).collect(),
            });
            if symbols.len() >= 10 {
                return symbols;
            }
        }
    }
    symbols
}

// ── usage examples ────────────────────────────────────────────────────────────────────────

/// Up to three README/doc/test lines that mention a discovered symbol (grep, not execution).
fn usage_examples(input: &ContextInput<'_>, symbols: &[ReposcrapSymbolView]) -> Vec<String> {
    let names: Vec<&str> = symbols
        .iter()
        .take(3)
        .map(|symbol| symbol.name.as_str())
        .collect();
    if names.is_empty() {
        return Vec::new();
    }
    let mut examples = Vec::new();
    // README/docs first (they are where usage lives), then the candidate's own test-shaped files.
    for doc in &input.catalog.docs {
        let Some(text) = walk::read_text(&input.clone_root.join(&doc.path), &doc.path) else {
            continue;
        };
        for (index, line) in text.lines().enumerate() {
            if names.iter().any(|name| line.contains(name)) {
                examples.push(format!(
                    "`{}:{}` — {}",
                    doc.path,
                    index + 1,
                    line.trim().chars().take(160).collect::<String>()
                ));
                if examples.len() >= 3 {
                    return examples;
                }
            }
        }
    }
    for file in &input.candidate.payload {
        let lower = file.path.to_ascii_lowercase();
        if !(lower.contains("test") || lower.contains("example") || lower.contains("readme")) {
            continue;
        }
        let Some(text) = candidate_file(input, &file.path) else {
            continue;
        };
        for (index, line) in text.lines().enumerate() {
            if names.iter().any(|name| line.contains(name)) {
                examples.push(format!(
                    "`{}:{}` — {}",
                    file.path,
                    index + 1,
                    line.trim().chars().take(160).collect::<String>()
                ));
                if examples.len() >= 3 {
                    return examples;
                }
            }
        }
    }
    examples
}

// ── wiring and risks ──────────────────────────────────────────────────────────────────────

/// The wiring lines: how to depend on the candidate, its declared runtime version and its deps.
fn wiring(input: &ContextInput<'_>) -> Vec<String> {
    let mut lines = Vec::new();
    let copy_path = input
        .candidate
        .payload_path
        .clone()
        .unwrap_or_else(|| format!("repo/{}", input.candidate.dir));
    match input.candidate.language.as_str() {
        "rust" => {
            lines.push(format!("cargo add --path {copy_path}"));
            let manifest = candidate_file(input, &format!("{}/Cargo.toml", input.candidate.dir));
            if let Some(text) = manifest
                && let Ok(value) = toml::from_str::<toml::Value>(&text)
            {
                if let Some(edition) = value
                    .get("package")
                    .and_then(|package| package.get("edition"))
                    .and_then(toml::Value::as_str)
                {
                    lines.push(format!("edition {edition}"));
                }
                if let Some(rust) = value
                    .get("package")
                    .and_then(|package| package.get("rust-version"))
                    .and_then(toml::Value::as_str)
                {
                    lines.push(format!("rust-version {rust}"));
                }
            }
        }
        "javascript" | "typescript" => {
            lines.push(format!("npm install ./{copy_path}"));
            if let Some(text) =
                candidate_file(input, &format!("{}/package.json", input.candidate.dir))
                && let Ok(value) = serde_json::from_str::<serde_json::Value>(&text)
                && let Some(node) = value
                    .get("engines")
                    .and_then(|engines| engines.get("node"))
                    .and_then(serde_json::Value::as_str)
            {
                lines.push(format!("engines.node {node}"));
            }
        }
        "python" => {
            lines.push(format!("pip install ./{copy_path}"));
        }
        _ => {
            lines.push(format!("copy from {copy_path}"));
        }
    }
    for dep in input.candidate.deps.iter().take(5) {
        lines.push(format!("dependency: `{dep}`"));
    }
    if !input.candidate.closure.is_empty() {
        lines.push(format!(
            "internal closure: {}",
            input.candidate.closure.join(", ")
        ));
    }
    lines.push(format!(
        "licence: {} ({})",
        input.candidate.licence.spdx.as_deref().unwrap_or("none"),
        input.candidate.licence.status
    ));
    lines
}

/// The risk lines: licence, size, generated-file ratio and TODO/FIXME counts.
fn risks(input: &ContextInput<'_>, files: &[TextFile]) -> Vec<String> {
    let mut lines = Vec::new();
    let licence = input.candidate.licence.spdx.as_deref().unwrap_or("none");
    if input.candidate.index_only {
        lines.push(format!(
            "index-only: {licence}; no payload was copied — {}",
            input
                .candidate
                .extraction_reason
                .as_deref()
                .unwrap_or("not copied")
        ));
    } else if super::licence::allowed(
        input
            .candidate
            .licence
            .components
            .first()
            .map(String::as_str)
            .unwrap_or(""),
    ) {
        lines.push(format!(
            "licence: {licence} (allow-listed; keep the notice)"
        ));
    } else {
        lines.push(format!(
            "licence: {licence} — not on the permissive allowlist; review before reuse"
        ));
    }
    lines.push(format!(
        "size: {} files · {} bytes · {} lines · {} heuristic tests",
        input.candidate.files, input.candidate.bytes, input.candidate.lines, input.candidate.tests
    ));
    if !files.is_empty() {
        let generated = files
            .iter()
            .filter(|file| walk::looks_generated(&file.path, &file.text))
            .count();
        if generated > 0 {
            lines.push(format!(
                "{generated}/{} scanned files look generated or vendored (path/header heuristic)",
                files.len()
            ));
        }
    }
    let mut todos = 0u64;
    for file in files {
        todos = todos.saturating_add(
            u64::try_from(
                file.text
                    .matches("TODO")
                    .count()
                    .saturating_add(file.text.matches("FIXME").count()),
            )
            .unwrap_or(u64::MAX),
        );
    }
    if todos > 0 {
        lines.push(format!("{todos} TODO/FIXME marker(s) in the payload"));
    }
    lines.push(format!(
        "build: {} — evidence, not a claim",
        input.candidate.build.status
    ));
    lines
}

/// The "how to copy" skeleton.
fn how_to_copy(input: &ContextInput<'_>) -> String {
    format!(
        "Copy `{}` into your project and adapt the imports. Payloads are verbatim upstream code; \
         never edit them in place. Then run your own build and tests — this pack never claims the \
         candidate compiles or is API-compatible.",
        input
            .candidate
            .payload_path
            .clone()
            .unwrap_or_else(|| format!("repo/{}", input.candidate.dir))
    )
}

// ── rendering ────────────────────────────────────────────────────────────────────────────

/// Render the pack. `symbol_limit` is the quota the byte budget allows (`usize::MAX` = no trim).
fn render(
    input: &ContextInput<'_>,
    symbols: &[ReposcrapSymbolView],
    files: &[TextFile],
    symbol_limit: usize,
    trimmed: &mut Vec<String>,
    _truncated: &mut bool,
) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "# Context pack — {} ({})\n\n",
        input.candidate.id, input.candidate.kind
    ));
    out.push_str("## Identity\n\n");
    out.push_str(&format!(
        "- book: `{}`\n- candidate: `{}` (`{}`, `{}`)\n- source: `{}` @ `{}` (`{}`)\n- licence: {} · policy `{}`{}\n- payload: {} files · {} bytes · {} lines · {} tests\n",
        input.catalog.name,
        input.candidate.id,
        input.candidate.kind,
        input.candidate.language,
        input.catalog.url,
        input.catalog.commit,
        input.catalog.branch,
        input.candidate.licence.spdx.as_deref().unwrap_or("none"),
        input.catalog.policy,
        if input.candidate.index_only {
            " · index-only"
        } else {
            ""
        },
        input.candidate.files,
        input.candidate.bytes,
        input.candidate.lines,
        input.candidate.tests
    ));
    out.push_str("\n## What it is\n\n");
    out.push_str(&format!(
        "{}\n\n",
        if input.candidate.summary.is_empty() {
            "A detected candidate."
        } else {
            input.candidate.summary.as_str()
        }
    ));
    out.push_str("## Entry points\n\n");
    let mut entries = input.candidate.entry_points.clone();
    if let Some(entry) = input.candidate.entry.clone()
        && !entries.contains(&entry)
    {
        entries.insert(0, entry);
    }
    if entries.is_empty() {
        out.push_str("- (no entry point detected)\n");
    } else {
        for entry in entries.iter().take(6) {
            out.push_str(&format!("- `{entry}`\n"));
        }
    }
    out.push_str("\n## API surface\n\n");
    if symbols.is_empty() {
        out.push_str("- (no public symbols matched the lexical scan)\n");
    } else {
        let shown = symbols.iter().take(symbol_limit).count();
        for symbol in symbols.iter().take(symbol_limit) {
            out.push_str(&format!(
                "- `{}` {} — `{}:{}`\n",
                symbol.name, symbol.kind, symbol.file, symbol.line
            ));
        }
        if shown < symbols.len() {
            trimmed.push(format!(
                "{} API symbols beyond the byte budget",
                symbols.len() - shown
            ));
        }
    }
    out.push_str("\n## Usage examples\n\n");
    if symbol_limit == usize::MAX {
        let examples = usage_examples(input, symbols);
        if examples.is_empty() {
            out.push_str("- (no README/doc/test line mentions a detected symbol)\n");
        } else {
            for example in examples {
                out.push_str(&format!("- {example}\n"));
            }
        }
    } else {
        trimmed.push("usage examples (the byte budget came first)".to_string());
    }
    out.push_str("\n## Wiring\n\n");
    for line in wiring(input) {
        out.push_str(&format!("- {line}\n"));
    }
    out.push_str("\n## Risks\n\n");
    for line in risks(input, files) {
        out.push_str(&format!("- {line}\n"));
    }
    out.push_str("\n## How to copy\n\n");
    out.push_str(&how_to_copy(input));
    out.push_str(
        "\n\nNo payload bytes are edited, built, tested, fetched or executed by this pack. Symbol \
         discovery and usage examples are lexical heuristics, not a parser; generated code, \
         macros, re-exports and conditional compilation can be missed. Build status is carried \
         through unchanged, so `unverified` stays unverified.\n",
    );
    out
}

/// Cut the Markdown at a newline before the byte budget, ending with an explicit marker.
fn truncate_markdown(markdown: &str, budget: usize) -> String {
    const MARKER: &str =
        "\n\n_(truncated to the byte budget; nothing outside the budget is implied)_\n";
    if budget <= MARKER.len() {
        return MARKER.chars().take(budget).collect();
    }
    let keep = budget - MARKER.len();
    let mut cut = 0usize;
    for (index, _) in markdown.char_indices() {
        if index > keep {
            break;
        }
        cut = index;
    }
    let slice = markdown.get(..cut).unwrap_or("");
    let slice = slice
        .rsplit_once('\n')
        .map(|(head, _)| head)
        .unwrap_or(slice);
    format!("{slice}{MARKER}")
}
