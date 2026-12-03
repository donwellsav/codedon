//! The old library's **extras indexes**: wiki pages, CI workflows, corpora, the tool catalogue,
//! the dependency ledger, app docs and languages.
//!
//! The old product generated one JSON index per extra under `catalog/` (see the old
//! `tools/make_extras.py`). B1b surfaces them read-only: this module reads exactly those files,
//! projects each row into a labelled string table, and never invents a row. A file the configured
//! root does not carry makes its extra **unavailable** with the file name in the note — the honest
//! answer for a library generated before an index existed, rather than an empty "success".
//!
//! The files are optional in [`crate::root`] and are **not** part of `catalog_digest` (they are
//! presentation indexes generated from the pinned clones, not the data contract the record model
//! reads). That is stated on the response so a consumer never mistakes them for verified evidence.
//!
//! What this module owns: the read + row projection + substring search + paging. What it does not
//! own: the indexes themselves. There is no re-generation and no network.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::error::LibraryError;
use crate::root::LibraryRoot;

/// The most rows one detail response returns.
pub const MAX_PAGE: usize = 500;
/// The default page size.
pub const DEFAULT_PAGE: usize = 200;
/// The maximum characters one cell carries (a 4 KiB description cannot bloat a page).
pub const MAX_CELL_CHARS: usize = 2048;

/// One extra's identity and (when available) its size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtraSummary {
    /// Stable id (`wiki`, `workflows`, `corpora`, `tools`, `dependencies`, `app-docs`, `languages`).
    pub id: &'static str,
    /// Display title.
    pub title: &'static str,
    /// One-line description.
    pub description: &'static str,
    /// Whether the file was present and parsed.
    pub available: bool,
    /// Why it is unavailable (or a recorded caveat when it is available).
    pub note: Option<String>,
    /// Column labels, in display order.
    pub columns: Vec<&'static str>,
    /// Row count (0 when unavailable).
    pub rows: usize,
}

/// One projected row: ordered column labels and the values by label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtraRow {
    /// Values keyed by column label (deterministic order in the response).
    pub values: BTreeMap<String, String>,
}

/// One extra ready to page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extra {
    /// The summary.
    pub summary: ExtraSummary,
    /// Every row, in recorded order.
    pub rows: Vec<ExtraRow>,
}

/// One page of one extra.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtraPage {
    /// The extra's summary.
    pub summary: ExtraSummary,
    /// The query, echoed and trimmed.
    pub query: String,
    /// Rows after filtering.
    pub total: usize,
    /// Rows on this page.
    pub returned: usize,
    /// Offset.
    pub offset: usize,
    /// Clamped limit.
    pub limit: usize,
    /// Whether more rows follow.
    pub has_more: bool,
    /// The rows.
    pub rows: Vec<ExtraRow>,
}

/// The seven extras, in the old product's surface order.
pub const EXTRA_IDS: [&str; 7] = [
    "wiki",
    "workflows",
    "corpora",
    "tools",
    "dependencies",
    "app-docs",
    "languages",
];

impl Extra {
    /// Load one extra from the root. `Ok(None)` when the backing file is absent (unavailable), so
    /// the caller can distinguish a missing index from a malformed one.
    fn load(root: &LibraryRoot, id: &str) -> Result<Option<Self>, LibraryError> {
        let (file, summary) = match id {
            "wiki" => (
                "catalog/wiki.json",
                ExtraSummary {
                    id: "wiki",
                    title: "Wiki pages",
                    description: "The craft-wiki documentation index: one row per page title, app, path and description.",
                    available: false,
                    note: None,
                    columns: vec!["title", "app", "path", "description"],
                    rows: 0,
                },
            ),
            "workflows" => (
                "catalog/workflows.json",
                ExtraSummary {
                    id: "workflows",
                    title: "CI workflows",
                    description: "The shared craft-common-actions workflow index: name, file, trigger, jobs, inputs and size.",
                    available: false,
                    note: None,
                    columns: vec!["name", "file", "trigger", "jobs", "inputs", "lines"],
                    rows: 0,
                },
            ),
            "corpora" => (
                "catalog/corpora.json",
                ExtraSummary {
                    id: "corpora",
                    title: "Corpora",
                    description: "The test corpora the library's oracles run against: repository, files, bytes and licence files.",
                    available: false,
                    note: None,
                    columns: vec![
                        "repo",
                        "files",
                        "bytes",
                        "licences",
                        "sha256sums",
                        "licenses_tsv",
                    ],
                    rows: 0,
                },
            ),
            "tools" => (
                "catalog/tools.json",
                ExtraSummary {
                    id: "tools",
                    title: "Tool catalogue",
                    description: "Every tool the old studio exposed, grouped by toolset (309 tools across 17 toolsets).",
                    available: false,
                    note: None,
                    columns: vec!["toolset", "toolset_id", "tool", "title"],
                    rows: 0,
                },
            ),
            "dependencies" => (
                "catalog/dependencies.json",
                ExtraSummary {
                    id: "dependencies",
                    title: "Dependencies",
                    description: "The resolved third-party dependency ledger: crate, version, recorded licence and how many library crates use it.",
                    available: false,
                    note: None,
                    columns: vec!["dep", "version", "licence", "used_by_crates", "flags"],
                    rows: 0,
                },
            ),
            "app-docs" => (
                "catalog/app-docs.json",
                ExtraSummary {
                    id: "app-docs",
                    title: "App docs",
                    description: "The app documentation index: one row per page across the 18 app doc sets.",
                    available: false,
                    note: None,
                    columns: vec!["app", "title", "path"],
                    rows: 0,
                },
            ),
            "languages" => (
                "catalog/languages.json",
                ExtraSummary {
                    id: "languages",
                    title: "Languages",
                    description: "The localisation catalogue: one row per locale with its translation file and line counts.",
                    available: false,
                    note: None,
                    columns: vec!["locale", "files", "lines"],
                    rows: 0,
                },
            ),
            _ => return Err(LibraryError::InvalidPath(format!("unknown extra `{id}`"))),
        };
        let Some(bytes) = root.file(file) else {
            let mut summary = summary;
            summary.note = Some(format!(
                "the configured library root has no `{file}` index; this library was generated \
                 before that extra existed"
            ));
            return Ok(Some(Self {
                summary,
                rows: Vec::new(),
            }));
        };
        let value: serde_json::Value = serde_json::from_slice(bytes)
            .map_err(|error| LibraryError::Unreadable(format!("{file}: {error}")))?;
        let (rows, note) = match id {
            "wiki" => wiki_rows(&value),
            "workflows" => workflow_rows(&value),
            "corpora" => corpora_rows(&value),
            "tools" => tool_rows(&value),
            "dependencies" => dependency_rows(&value),
            "app-docs" => app_doc_rows(&value),
            "languages" => language_rows(&value),
            _ => unreachable!("id validated above"),
        }
        .map_err(|message| LibraryError::Unreadable(format!("{file}: {message}")))?;
        let mut summary = summary;
        summary.available = true;
        summary.note = note;
        summary.rows = rows.len();
        Ok(Some(Self { summary, rows }))
    }

    /// Filter rows by a case-insensitive substring over every cell, then page.
    #[must_use]
    pub fn page(&self, query: &str, offset: usize, limit: usize) -> ExtraPage {
        let needle = query.trim().to_ascii_lowercase();
        let filtered: Vec<&ExtraRow> = if needle.is_empty() {
            self.rows.iter().collect()
        } else {
            self.rows
                .iter()
                .filter(|row| {
                    row.values
                        .values()
                        .any(|value| value.to_ascii_lowercase().contains(&needle))
                })
                .collect()
        };
        let total = filtered.len();
        let limit = limit.clamp(1, MAX_PAGE);
        let offset = offset.min(total);
        let rows: Vec<ExtraRow> = filtered
            .into_iter()
            .skip(offset)
            .take(limit)
            .cloned()
            .collect();
        let returned = rows.len();
        ExtraPage {
            summary: self.summary.clone(),
            query: query.trim().to_string(),
            total,
            returned,
            offset,
            limit,
            has_more: offset + returned < total,
            rows,
        }
    }
}

/// Every extra, unavailable ones included (with the honest reason).
pub fn list(root: &LibraryRoot) -> Result<Vec<Extra>, LibraryError> {
    let mut extras = Vec::with_capacity(EXTRA_IDS.len());
    for id in EXTRA_IDS {
        if let Some(extra) = Extra::load(root, id)? {
            extras.push(extra);
        }
    }
    Ok(extras)
}

/// One extra by id.
pub fn get(root: &LibraryRoot, id: &str) -> Result<Extra, LibraryError> {
    Extra::load(root, id)?.ok_or_else(|| LibraryError::InvalidPath(format!("unknown extra `{id}`")))
}

// ── projections ──────────────────────────────────────────────────────────────────────────────

fn cell(value: &str) -> String {
    clip(value, MAX_CELL_CHARS)
}

fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn row(pairs: &[(&str, String)]) -> ExtraRow {
    ExtraRow {
        values: pairs
            .iter()
            .map(|(key, value)| ((*key).to_string(), value.clone()))
            .collect(),
    }
}

#[derive(Debug, Deserialize)]
struct WikiIndex {
    #[serde(default)]
    has_license: bool,
    #[serde(default)]
    pages: Vec<WikiPage>,
}

#[derive(Debug, Deserialize)]
struct WikiPage {
    #[serde(default)]
    path: String,
    #[serde(default)]
    app: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: String,
}

fn wiki_rows(value: &serde_json::Value) -> Result<(Vec<ExtraRow>, Option<String>), String> {
    let index: WikiIndex =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    let rows = index
        .pages
        .iter()
        .map(|page| {
            row(&[
                ("title", cell(&page.title)),
                ("app", cell(&page.app)),
                ("path", cell(&page.path)),
                ("description", cell(&page.description)),
            ])
        })
        .collect();
    let note = (!index.has_license).then(|| {
        "index only: the upstream craft-wiki repository ships no licence file, so this is titles, \
         paths and descriptions, not page text"
            .to_string()
    });
    Ok((rows, note))
}

#[derive(Debug, Deserialize)]
struct WorkflowIndex {
    #[serde(default)]
    has_license: bool,
    #[serde(default)]
    workflows: Vec<WorkflowRow>,
}

#[derive(Debug, Deserialize)]
struct WorkflowRow {
    #[serde(default)]
    file: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    triggers: Vec<String>,
    #[serde(default)]
    jobs: u64,
    #[serde(default)]
    inputs: u64,
    #[serde(default)]
    lines: u64,
}

fn workflow_rows(value: &serde_json::Value) -> Result<(Vec<ExtraRow>, Option<String>), String> {
    let index: WorkflowIndex =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    let rows = index
        .workflows
        .iter()
        .map(|workflow| {
            row(&[
                ("name", cell(&workflow.name)),
                ("file", cell(&workflow.file)),
                ("trigger", cell(&workflow.triggers.join(", "))),
                ("jobs", workflow.jobs.to_string()),
                ("inputs", workflow.inputs.to_string()),
                ("lines", workflow.lines.to_string()),
            ])
        })
        .collect();
    let note = (!index.has_license).then(|| {
        "index only: craft-common-actions ships no licence file; the extracted copies are \
         referenced by path, not redistributed"
            .to_string()
    });
    Ok((rows, note))
}

#[derive(Debug, Deserialize)]
struct CorpusRow {
    #[serde(default)]
    repo: String,
    #[serde(default)]
    files: u64,
    #[serde(default)]
    bytes: u64,
    #[serde(default)]
    licences: Vec<String>,
    #[serde(default)]
    sha256sums: bool,
    #[serde(default)]
    licenses_tsv: bool,
}

fn corpora_rows(value: &serde_json::Value) -> Result<(Vec<ExtraRow>, Option<String>), String> {
    let corpora: Vec<CorpusRow> =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    let rows = corpora
        .iter()
        .map(|corpus| {
            row(&[
                ("repo", cell(&corpus.repo)),
                ("files", corpus.files.to_string()),
                ("bytes", corpus.bytes.to_string()),
                ("licences", corpus.licences.join(", ")),
                ("sha256sums", yes(&corpus.sha256sums)),
                ("licenses_tsv", yes(&corpus.licenses_tsv)),
            ])
        })
        .collect();
    Ok((rows, None))
}

#[derive(Debug, Deserialize)]
struct ToolIndex {
    #[serde(default)]
    total: u64,
    #[serde(default)]
    toolsets: Vec<Toolset>,
}

#[derive(Debug, Deserialize)]
struct Toolset {
    #[serde(default)]
    title: String,
    #[serde(default)]
    id: String,
    #[serde(default)]
    tools: Vec<Tool>,
}

#[derive(Debug, Deserialize)]
struct Tool {
    #[serde(default)]
    id: String,
    #[serde(default)]
    title: String,
}

fn tool_rows(value: &serde_json::Value) -> Result<(Vec<ExtraRow>, Option<String>), String> {
    let index: ToolIndex =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    let mut rows = Vec::new();
    for toolset in &index.toolsets {
        for tool in &toolset.tools {
            rows.push(row(&[
                ("toolset", cell(&toolset.title)),
                ("toolset_id", cell(&toolset.id)),
                ("tool", cell(&tool.id)),
                ("title", cell(&tool.title)),
            ]));
        }
    }
    let note = (index.total != rows.len() as u64).then(|| {
        format!(
            "the index declares {} tools; {} rows were projected",
            index.total,
            rows.len()
        )
    });
    Ok((rows, note))
}

#[derive(Debug, Deserialize)]
struct DependencyIndex {
    #[serde(default)]
    deps: Vec<DependencyRow>,
    #[serde(default)]
    resolved: u64,
}

#[derive(Debug, Deserialize)]
struct DependencyRow {
    #[serde(default)]
    dep: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    licence: String,
    #[serde(default)]
    used_by_crates: u64,
    #[serde(default)]
    flags: String,
}

fn dependency_rows(value: &serde_json::Value) -> Result<(Vec<ExtraRow>, Option<String>), String> {
    let index: DependencyIndex =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    let rows = index
        .deps
        .iter()
        .map(|dependency| {
            row(&[
                ("dep", cell(&dependency.dep)),
                ("version", cell(&dependency.version)),
                ("licence", cell(&dependency.licence)),
                ("used_by_crates", dependency.used_by_crates.to_string()),
                ("flags", cell(&dependency.flags)),
            ])
        })
        .collect();
    let note = Some(format!(
        "{} dependency rows; the index records {} resolved from crates.io (a licence of `?` is \
         unresolved, not permissive)",
        index.deps.len(),
        index.resolved
    ));
    Ok((rows, note))
}

#[derive(Debug, Deserialize)]
struct AppDocs {
    #[serde(default)]
    app: String,
    #[serde(default)]
    doc_list: Vec<(String, String)>,
}

fn app_doc_rows(value: &serde_json::Value) -> Result<(Vec<ExtraRow>, Option<String>), String> {
    let apps: Vec<AppDocs> =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    let mut rows = Vec::new();
    for app in &apps {
        for (title, path) in &app.doc_list {
            rows.push(row(&[
                ("app", cell(&app.app)),
                ("title", cell(title)),
                ("path", cell(path)),
            ]));
        }
    }
    Ok((rows, None))
}

#[derive(Debug, Deserialize)]
struct LanguageIndex {
    #[serde(default)]
    per_locale: BTreeMap<String, LocaleCounts>,
}

#[derive(Debug, Deserialize)]
struct LocaleCounts {
    #[serde(default)]
    files: u64,
    #[serde(default)]
    lines: u64,
}

fn language_rows(value: &serde_json::Value) -> Result<(Vec<ExtraRow>, Option<String>), String> {
    let index: LanguageIndex =
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
    let rows = index
        .per_locale
        .iter()
        .map(|(locale, counts)| {
            row(&[
                ("locale", cell(locale)),
                ("files", counts.files.to_string()),
                ("lines", counts.lines.to_string()),
            ])
        })
        .collect();
    let note = Some(format!(
        "{} locales from the localisation report (a translation index, not bundled text)",
        index.per_locale.len()
    ));
    Ok((rows, note))
}

fn yes(value: &bool) -> String {
    if *value { "yes" } else { "no" }.to_string()
}
