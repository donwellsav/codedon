//! The context pack: a deterministic, byte-budgeted Markdown prompt insert.
//!
//! The old product's `context_pack` (`engine/src/context.rs`) is the single most reused library
//! artifact by agents, so its *shape* is preserved exactly: section order, the eight render
//! quotas, the fixed 15-step trim ladder, byte accounting and the honest footer. The content
//! assembly here is a port of the same sections over the same generated files; call-site/API
//! extraction is simpler than the old 2,145-line implementation and recorded as a limit (B1
//! evidence, "context pack: structure parity, simplified extraction").
//!
//! Determinism rules: no clock, no randomness, catalog order and id order only. The same entry and
//! the same budget always produce the same bytes, which is what makes it a golden-test surface.

use crate::catalog::Catalog;
use crate::evidence::Evidence;
use crate::model;
use crate::root::LibraryRoot;

/// The default byte budget (old engine: 8,192).
pub const DEFAULT_BYTES: i64 = 8_192;
/// The minimum accepted budget (old engine: 512).
pub const MIN_BYTES: i64 = 512;
/// The maximum accepted budget (old engine: 65,536).
pub const MAX_BYTES: i64 = 65_536;

const QUOTA_KEYS: [&str; 8] = [
    "functions",
    "types",
    "usage",
    "examples",
    "notes",
    "limitations",
    "frictions",
    "questions",
];
const QUOTA_DEFAULTS: [i64; 8] = [8, 4, 4, 2, 2, 3, 3, 3];
/// The old engine's trim ladder: (quota key, value), applied in order while over budget.
const TRIM_STEPS: [(&str, i64); 15] = [
    ("notes", 1),
    ("examples", 1),
    ("frictions", 2),
    ("examples", 0),
    ("frictions", 1),
    ("limitations", 2),
    ("types", 3),
    ("types", 2),
    ("functions", 7),
    ("functions", 6),
    ("functions", 5),
    ("functions", 4),
    ("usage", 3),
    ("usage", 2),
    ("limitations", 1),
];

#[derive(Debug, Clone, Copy)]
struct Quotas {
    functions: i64,
    types: i64,
    usage: i64,
    examples: i64,
    notes: i64,
    limitations: i64,
    frictions: i64,
    questions: i64,
}

impl Default for Quotas {
    fn default() -> Self {
        Self {
            functions: 8,
            types: 4,
            usage: 4,
            examples: 2,
            notes: 2,
            limitations: 3,
            frictions: 3,
            questions: 3,
        }
    }
}

impl Quotas {
    fn get(&self, key: &str) -> i64 {
        match key {
            "functions" => self.functions,
            "types" => self.types,
            "usage" => self.usage,
            "examples" => self.examples,
            "notes" => self.notes,
            "limitations" => self.limitations,
            "frictions" => self.frictions,
            "questions" => self.questions,
            _ => 0,
        }
    }

    fn set(&mut self, key: &str, value: i64) {
        match key {
            "functions" => self.functions = value,
            "types" => self.types = value,
            "usage" => self.usage = value,
            "examples" => self.examples = value,
            "notes" => self.notes = value,
            "limitations" => self.limitations = value,
            "frictions" => self.frictions = value,
            "questions" => self.questions = value,
            _ => {}
        }
    }
}

#[derive(Debug, Clone, Default)]
struct Facts {
    functions: Vec<ApiItem>,
    types: Vec<ApiItem>,
    usage: Vec<UsageSite>,
    usage_count: u64,
    usage_apps: Vec<String>,
    examples: Vec<Example>,
    notes: Vec<String>,
    limitations: model::Limitations,
    frictions: Vec<model::Friction>,
    closure: Vec<model::ClosureMember>,
    build: model::BuildInfo,
    build_record: Option<model::BuildRecord>,
    risk: Option<model::Risk>,
    questions: Vec<String>,
}

#[derive(Debug, Clone)]
struct ApiItem {
    name: String,
    sig: String,
    file: String,
}

#[derive(Debug, Clone)]
struct UsageSite {
    app: String,
    file: String,
    line: u64,
    snippet: String,
}

#[derive(Debug, Clone)]
struct Example {
    file: String,
    code: String,
    origin: String,
}

/// Generate one context pack. `raw_max_bytes` is the route's query value.
pub fn context_pack(
    root: &LibraryRoot,
    catalog: &Catalog,
    evidence: &Evidence,
    id: &str,
    raw_max_bytes: Option<&str>,
) -> Result<model::ContextPack, crate::LibraryError> {
    if !crate::catalog::valid_scrap_id(id) {
        return Err(crate::LibraryError::InvalidScrapId(id.to_string()));
    }
    let entry = catalog
        .entry(id)
        .ok_or_else(|| crate::LibraryError::UnknownScrap(id.to_string()))?;
    let cap = clamp_max_bytes(raw_max_bytes)?;
    let facts = collect(root, catalog, evidence, entry);
    let mut quotas = Quotas::default();
    let mut trimmed_list = trimmed(&facts, &quotas);
    let mut markdown = render(catalog, entry, &facts, &quotas, &trimmed_list, cap);
    for (key, value) in TRIM_STEPS {
        if markdown.len() as i64 <= cap {
            break;
        }
        if quotas.get(key) > value {
            quotas.set(key, value);
            trimmed_list = trimmed(&facts, &quotas);
            markdown = render(catalog, entry, &facts, &quotas, &trimmed_list, cap);
        }
    }
    let mut truncated = false;
    if markdown.len() as i64 > cap {
        let (cut, was_truncated) = truncate(&markdown, cap, id);
        markdown = cut;
        truncated = was_truncated;
    }
    let bytes = markdown.len();
    Ok(model::ContextPack {
        id: entry.id.clone(),
        markdown,
        bytes,
        max_bytes: cap,
        trimmed: trimmed_list,
        truncated,
    })
}

fn clamp_max_bytes(raw: Option<&str>) -> Result<i64, crate::LibraryError> {
    let Some(raw) = raw else {
        return Ok(DEFAULT_BYTES);
    };
    if raw.trim().is_empty() {
        return Ok(DEFAULT_BYTES);
    }
    let value: i64 = raw.trim().parse().map_err(|_| {
        crate::LibraryError::InvalidPath("max_bytes must be an integer".to_string())
    })?;
    Ok(value.clamp(MIN_BYTES, MAX_BYTES))
}

fn collect(
    root: &LibraryRoot,
    catalog: &Catalog,
    evidence: &Evidence,
    entry: &model::Entry,
) -> Facts {
    let mut facts = Facts {
        limitations: evidence.limitations(&entry.id),
        frictions: evidence.frictions(&entry.id),
        closure: catalog.closure(entry),
        build: catalog.build_info(entry),
        build_record: catalog.build_record(&entry.id).cloned(),
        risk: evidence.risk(&entry.id),
        ..Facts::default()
    };
    if !entry.notes.trim().is_empty() {
        facts.notes.push(entry.notes.trim().to_string());
    }
    if !entry.title.trim().is_empty() && !entry.summary.trim().is_empty() {
        // The summary is rendered separately; notes keep only generator notes.
    }
    // API surface: `api-signatures.json` (lazy parse; the file is only read on this route).
    if let Some(text) = root.text("catalog/api-signatures.json")
        && let Ok(value) = serde_json::from_str::<serde_json::Value>(&text)
    {
        if let Some(functions) = value
            .get("crates")
            .and_then(|crates| crates.get(&entry.id))
            .and_then(serde_json::Value::as_array)
        {
            for function in functions {
                facts.functions.push(ApiItem {
                    name: string_of(function.get("name")),
                    sig: string_of(function.get("sig")),
                    file: string_of(function.get("file")),
                });
            }
        }
        if let Some(types) = value
            .get("types")
            .and_then(|types| types.get(&entry.id))
            .and_then(serde_json::Value::as_array)
        {
            for item in types {
                facts.types.push(ApiItem {
                    name: string_of(item.get("name")),
                    sig: string_of(item.get("sig")),
                    file: string_of(item.get("file")),
                });
            }
        }
    }
    // Real call sites: `usage.json` is keyed directly by crate id.
    if let Some(text) = root.text("catalog/usage.json")
        && let Ok(value) = serde_json::from_str::<serde_json::Value>(&text)
        && let Some(record) = value.get(&entry.id)
    {
        facts.usage_count = record
            .get("count")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        facts.usage_apps = record
            .get("apps")
            .and_then(serde_json::Value::as_array)
            .map(|apps| {
                apps.iter()
                    .filter_map(serde_json::Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if let Some(sites) = record.get("sites").and_then(serde_json::Value::as_array) {
            for site in sites {
                facts.usage.push(UsageSite {
                    app: string_of(site.get("app")),
                    file: string_of(site.get("file")),
                    line: site
                        .get("line")
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(0),
                    snippet: string_of(site.get("snippet")),
                });
            }
        }
    }
    // README/doc examples: `examples.json` is keyed directly by crate id.
    if let Some(text) = root.text("catalog/examples.json")
        && let Ok(value) = serde_json::from_str::<serde_json::Value>(&text)
        && let Some(items) = value.get(&entry.id).and_then(serde_json::Value::as_array)
    {
        for item in items {
            facts.examples.push(Example {
                file: string_of(item.get("file")),
                code: string_of(item.get("code")),
                origin: string_of(item.get("origin")),
            });
        }
    }
    let package = entry.package.clone().unwrap_or_else(|| entry.id.clone());
    facts.questions = vec![
        format!(
            "What does the full record say? `scraplib show {id}`",
            id = entry.id
        ),
        format!("Which closure crates does `{package}` need, and are they all pass?"),
        "Which limitations apply to the format I actually need?".to_string(),
    ];
    facts
}

fn string_of(value: Option<&serde_json::Value>) -> String {
    value
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn available(key: &str, facts: &Facts) -> i64 {
    match key {
        "functions" => facts.functions.len() as i64,
        "types" => facts.types.len() as i64,
        "usage" => facts.usage.len() as i64,
        "examples" => facts.examples.len() as i64,
        "notes" => facts.notes.len() as i64,
        "limitations" => facts.limitations.items.len() as i64,
        "frictions" => facts.frictions.len() as i64,
        "questions" => facts.questions.len() as i64,
        _ => 0,
    }
}

fn trimmed(facts: &Facts, quotas: &Quotas) -> Vec<String> {
    let mut out = Vec::new();
    for (index, key) in QUOTA_KEYS.iter().enumerate() {
        let quota = quotas.get(key);
        let cap = QUOTA_DEFAULTS[index].min(available(key, facts));
        if quota < cap {
            out.push(format!("{key} {cap}→{quota}"));
        }
    }
    out
}

#[allow(clippy::too_many_lines)]
fn render(
    catalog: &Catalog,
    entry: &model::Entry,
    facts: &Facts,
    quotas: &Quotas,
    trimmed_list: &[String],
    max_bytes: i64,
) -> String {
    let mut out: Vec<String> = Vec::new();
    let clip = |value: &str, max: usize| -> String {
        let flat = value.split_whitespace().collect::<Vec<_>>().join(" ");
        if flat.chars().count() <= max {
            flat
        } else {
            let mut clipped: String = flat.chars().take(max.saturating_sub(1)).collect();
            clipped.push('…');
            clipped
        }
    };
    fn push(out: &mut Vec<String>, line: impl Into<String>) {
        out.push(line.into());
    }
    fn blank(out: &mut Vec<String>) {
        out.push(String::new());
    }

    push(&mut out, format!("# Scrap context pack: `{}`", entry.id));
    push(&mut out, String::new());
    push(&mut out, "## Identity".to_string());
    push(&mut out, format!("- id: `{}`", entry.id));
    push(
        &mut out,
        format!("- kind / category: {} / {}", entry.kind, entry.category),
    );
    push(&mut out, format!("- title: {}", clip(&entry.title, 240)));
    push(
        &mut out,
        format!("- licence: {}", entry.license.clone().unwrap_or_default()),
    );
    push(
        &mut out,
        format!(
            "- build: {} (recorded{})",
            facts.build.status,
            facts
                .build
                .checked_at
                .as_deref()
                .map(|checked| format!(", checked {checked}"))
                .unwrap_or_default()
        ),
    );
    push(
        &mut out,
        format!(
            "- source: `{}@{}`",
            entry.source.repo,
            clip(&entry.source.commit, 40)
        ),
    );
    push(
        &mut out,
        format!(
            "- scale: {} lines, {} tests, {} files, {} bytes",
            entry.lines, entry.tests, entry.file_count, entry.bytes
        ),
    );
    if !entry.tags.is_empty() {
        push(&mut out, format!("- tags: {}", entry.tags.join(", ")));
    }
    blank(&mut out);

    push(&mut out, "## What it is".to_string());
    push(&mut out, clip(&entry.summary, 600));
    if quotas.notes > 0 {
        for note in facts.notes.iter().take(quotas.notes.max(0) as usize) {
            blank(&mut out);
            push(&mut out, clip(note, 700));
        }
    }
    blank(&mut out);

    push(&mut out, "## Entry point".to_string());
    if let Some(entry_file) = &entry.entry {
        push(
            &mut out,
            format!(
                "- start at `{entry_file}` (payload-relative; upstream `{}`)",
                entry
                    .source
                    .paths
                    .first()
                    .cloned()
                    .unwrap_or_else(|| entry_file.clone())
            ),
        );
    } else {
        push(
            &mut out,
            "- no entry file recorded; read the payload's README first",
        );
    }
    if !facts.closure.is_empty() {
        let resolved: Vec<String> = facts
            .closure
            .iter()
            .map(|member| {
                if member.resolved {
                    format!(
                        "{} ({})",
                        member.package,
                        member.build.clone().unwrap_or_default()
                    )
                } else {
                    format!("{} (unresolved)", member.package)
                }
            })
            .collect();
        push(&mut out, format!("- closure: {}", resolved.join(", ")));
    }
    blank(&mut out);

    if !facts.functions.is_empty() || !facts.types.is_empty() {
        let function_quota = quotas.functions.max(0) as usize;
        let type_quota = quotas.types.max(0) as usize;
        push(
            &mut out,
            format!(
                "## API surface ({} functions, {} types)",
                facts.functions.len(),
                facts.types.len()
            ),
        );
        // Functions grouped by file, in recorded order.
        let mut files: Vec<String> = Vec::new();
        for function in &facts.functions {
            if !files.contains(&function.file) {
                files.push(function.file.clone());
            }
        }
        let mut shown = 0;
        for file in files {
            let items: Vec<&ApiItem> = facts
                .functions
                .iter()
                .filter(|item| item.file == file)
                .take(function_quota.saturating_sub(shown))
                .collect();
            if items.is_empty() {
                continue;
            }
            push(&mut out, format!("### `{file}`"));
            for item in items {
                shown += 1;
                push(
                    &mut out,
                    format!("- `{}` — {}", item.name, clip(&item.sig, 180)),
                );
            }
        }
        for item in facts.types.iter().take(type_quota) {
            push(
                &mut out,
                format!(
                    "- type `{}` ({}) — {}",
                    item.name,
                    item.file,
                    clip(&item.sig, 160)
                ),
            );
        }
        blank(&mut out);
    }

    if !facts.usage.is_empty() && quotas.usage > 0 {
        push(&mut out, "## Usage (real call sites)".to_string());
        if !facts.usage_apps.is_empty() {
            push(
                &mut out,
                format!(
                    "{} real call site(s) across {} app(s): {}",
                    facts.usage_count,
                    facts.usage_apps.len(),
                    facts.usage_apps.join(", ")
                ),
            );
        }
        for site in facts.usage.iter().take(quotas.usage.max(0) as usize) {
            push(
                &mut out,
                format!(
                    "- {} `{}:{}` — {}",
                    site.app,
                    site.file,
                    site.line,
                    clip(&site.snippet, 220)
                ),
            );
        }
        blank(&mut out);
    }

    if !facts.examples.is_empty() && quotas.examples > 0 {
        push(&mut out, "## README examples".to_string());
        for example in facts.examples.iter().take(quotas.examples.max(0) as usize) {
            push(
                &mut out,
                format!("From `{}` ({}):", example.file, example.origin),
            );
            push(&mut out, "```rust".to_string());
            for line in clip(&example.code, 700).lines() {
                push(&mut out, line.to_string());
            }
            push(&mut out, "```".to_string());
        }
        blank(&mut out);
    }

    push(&mut out, "## Closure and build".to_string());
    push(
        &mut out,
        format!(
            "- recorded build: {} ({}; rc {})",
            facts.build.status,
            facts.build.checked_at.as_deref().unwrap_or("no date"),
            facts
                .build
                .rc
                .map_or_else(|| "n/a".to_string(), |rc| rc.to_string())
        ),
    );
    if let Some(record) = &facts.build_record {
        if let Some(flags) = &record.flags {
            push(&mut out, format!("- vend flags: `{flags}`"));
        }
        if record.patches == Some(true) {
            push(
                &mut out,
                "- upstream patches were applied to make the vendored check pass",
            );
        }
    }
    if facts.closure.is_empty() {
        push(&mut out, "- closure: none (vendors standalone)");
    } else {
        let unresolved = facts
            .closure
            .iter()
            .filter(|member| !member.resolved)
            .count();
        push(
            &mut out,
            format!(
                "- closure: {} crate(s), {unresolved} unresolved",
                facts.closure.len()
            ),
        );
    }
    blank(&mut out);

    push(&mut out, "## Risks (evidence, not verdicts)".to_string());
    if let Some(risk) = &facts.risk {
        push(
            &mut out,
            format!(
                "- reuse-risk: {} (score {}) — unsafe {}, panic-family {}, {:.1}/kloc, doc coverage {:.1}%",
                risk.band,
                risk.score,
                risk.unsafe_blocks,
                risk.panic_family,
                risk.panic_per_kloc,
                risk.doc_coverage * 100.0
            ),
        );
    } else {
        push(
            &mut out,
            "- reuse-risk: not profiled (non-crate or no quality record)",
        );
    }
    if quotas.limitations > 0 {
        if facts.limitations.total == 0 {
            push(&mut out, "- mined limitations: none recorded");
        } else {
            push(
                &mut out,
                format!(
                    "- mined limitations: {} recorded, {} shown",
                    facts.limitations.total,
                    facts
                        .limitations
                        .items
                        .len()
                        .min(quotas.limitations.max(0) as usize)
                ),
            );
            for limitation in facts
                .limitations
                .items
                .iter()
                .take(quotas.limitations.max(0) as usize)
            {
                push(
                    &mut out,
                    format!(
                        "  - [{}] {} ({}:{})",
                        limitation.kind,
                        clip(&limitation.text, 200),
                        limitation.file,
                        limitation.line
                    ),
                );
            }
        }
    }
    if quotas.frictions > 0 && !facts.frictions.is_empty() {
        push(&mut out, "- observed frictions:");
        for friction in facts
            .frictions
            .iter()
            .take(quotas.frictions.max(0) as usize)
        {
            push(
                &mut out,
                format!(
                    "  - {} (found by {})",
                    clip(&friction.symptom, 200),
                    friction.found_during
                ),
            );
        }
    }
    blank(&mut out);

    push(&mut out, "## How to use it".to_string());
    let package = entry.package.clone().unwrap_or_else(|| entry.id.clone());
    push(
        &mut out,
        format!(
            "```toml\n# Cargo.toml\n{package} = {{ path = \"vendor/{id}\" }}\n```",
            id = entry.id
        ),
    );
    if let Some(example) = &facts.usage.first() {
        push(
            &mut out,
            format!(
                "The closest real call is `{}` at `{}:{}`.",
                example.app, example.file, example.line
            ),
        );
    }
    push(
        &mut out,
        "Licence and provenance travel with the copy; see the record's Evidence tab before copying."
            .to_string(),
    );
    blank(&mut out);

    push(
        &mut out,
        "## Next questions if this pack is insufficient".to_string(),
    );
    for (index, question) in facts
        .questions
        .iter()
        .take(quotas.questions.max(0) as usize)
        .enumerate()
    {
        push(&mut out, format!("{}. \"{question}\"", index + 1));
    }
    blank(&mut out);
    push(&mut out, "---".to_string());
    let mut footer = format!(
        "Built from catalog evidence within a {max_bytes}-byte budget; no build, test or licence review ran here."
    );
    if !trimmed_list.is_empty() {
        footer.push_str(&format!(" Trimmed: {}.", trimmed_list.join(", ")));
    }
    push(&mut out, footer);
    push(
        &mut out,
        format!("Full record: `/v1/library/entries/{}`", entry.id),
    );
    let _ = catalog;
    format!("{}\n", out.join("\n"))
}

fn truncate(markdown: &str, max_bytes: i64, id: &str) -> (String, bool) {
    let marker = format!(
        "\n\n…[context pack truncated to the byte budget; see /v1/library/entries/{id} for the full record]\n"
    );
    let budget = max_bytes - marker.len() as i64;
    if budget < 1 {
        let clipped: String = marker
            .trim()
            .chars()
            .take(max_bytes.max(0) as usize)
            .collect();
        return (clipped, true);
    }
    let bytes = markdown.as_bytes();
    let mut end = (budget as usize).min(bytes.len());
    while end > 0 && !markdown.is_char_boundary(end) {
        end -= 1;
    }
    let text = &markdown[..end];
    let cut = match text.rfind('\n') {
        Some(position) if position > 0 => &text[..position],
        _ => text,
    };
    (format!("{}{}", cut.trim_end(), marker), true)
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_BYTES, Quotas, clamp_max_bytes, trimmed, truncate};

    #[test]
    fn the_budget_is_clamped_like_the_old_route() {
        assert_eq!(clamp_max_bytes(None).expect("default"), DEFAULT_BYTES);
        assert_eq!(clamp_max_bytes(Some("")).expect("empty"), DEFAULT_BYTES);
        assert_eq!(clamp_max_bytes(Some("10")).expect("low"), 512);
        assert_eq!(clamp_max_bytes(Some("999999")).expect("high"), 65_536);
        assert!(clamp_max_bytes(Some("nope")).is_err());
    }

    #[test]
    fn truncation_appends_an_honest_marker_and_respects_the_budget() {
        let markdown = (0..100)
            .map(|index| format!("line {index}"))
            .collect::<Vec<_>>()
            .join("\n");
        let (cut, truncated) = truncate(&markdown, 512, "craft-aaf");
        assert!(truncated);
        assert!(cut.len() <= 512);
        assert!(cut.contains("context pack truncated"));
    }

    #[test]
    fn quota_trims_are_named_like_the_old_pack() {
        let facts = super::Facts {
            functions: vec![super::ApiItem {
                name: "read".to_string(),
                sig: String::new(),
                file: "src/lib.rs".to_string(),
            }],
            ..Default::default()
        };
        let quotas = Quotas {
            functions: 0,
            ..Default::default()
        };
        let trim = trimmed(&facts, &quotas);
        assert!(trim.iter().any(|row| row.starts_with("functions 1→0")));
    }
}
