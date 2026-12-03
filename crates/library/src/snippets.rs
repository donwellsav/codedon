//! The record's **usage snippets**: the old record detail's call-site and example blocks.
//!
//! Two generated files fuel them and nothing else:
//!
//! * `catalog/usage.json` — one real app call site per row (`app`, `file`, `line`, `snippet`);
//! * `catalog/examples.json` — README/doc example code blocks (`file`, `code`, `origin`).
//!
//! Both are keyed by scrap id. There is **no invented snippet**: a record with no entry in either
//! file has an empty list, and the UI says so. The snippet text is bounded ([`MAX_SNIPPET_CHARS`])
//! and the number of rows is bounded ([`MAX_SNIPPETS`]); the recorded total is reported so the UI
//! can say what was cut. Parsing is lazy and cached per open library by the engine runtime.

use std::collections::HashMap;

use serde::Deserialize;

use crate::error::LibraryError;
use crate::root::LibraryRoot;

/// The most snippets one record returns.
pub const MAX_SNIPPETS: usize = 8;
/// The most characters one snippet carries.
pub const MAX_SNIPPET_CHARS: usize = 4000;

/// One usage snippet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snippet {
    /// `call-site` (a real app call) or `example` (a README/doc code block).
    pub kind: &'static str,
    /// The app whose source contains the call site (empty for an example).
    pub app: String,
    /// The recorded file.
    pub file: String,
    /// The recorded line (0 for an example block).
    pub line: u64,
    /// The code or the call-site text, bounded.
    pub text: String,
    /// Where the text was recorded (`README`, `docs`, `doc-comment`; empty for a call site).
    pub origin: String,
}

/// One record's snippet block.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snippets {
    /// The snippets, call sites first.
    pub items: Vec<Snippet>,
    /// The recorded total before the cap.
    pub total: u64,
    /// Whether the cap cut anything.
    pub truncated: bool,
}

/// The two generated snippet indexes.
#[derive(Debug, Default)]
pub struct SnippetIndex {
    usage: HashMap<String, UsageEntry>,
    examples: HashMap<String, Vec<Example>>,
}

#[derive(Debug, Deserialize)]
struct UsageEntry {
    #[serde(default)]
    sites: Vec<UsageSite>,
}

#[derive(Debug, Deserialize)]
struct UsageSite {
    #[serde(default)]
    app: String,
    #[serde(default)]
    file: String,
    #[serde(default)]
    line: u64,
    #[serde(default)]
    snippet: String,
}

#[derive(Debug, Deserialize)]
struct Example {
    #[serde(default)]
    file: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    origin: String,
}

impl SnippetIndex {
    /// Load both indexes. Either file may be absent independently (an older root); an empty index
    /// is the honest answer.
    pub fn load(root: &LibraryRoot) -> Result<Self, LibraryError> {
        let usage: HashMap<String, UsageEntry> = match root.file("catalog/usage.json") {
            Some(bytes) => serde_json::from_slice(bytes).map_err(|error| {
                LibraryError::Unreadable(format!("catalog/usage.json: {error}"))
            })?,
            None => HashMap::new(),
        };
        let examples: HashMap<String, Vec<Example>> = match root.file("catalog/examples.json") {
            Some(bytes) => serde_json::from_slice(bytes).map_err(|error| {
                LibraryError::Unreadable(format!("catalog/examples.json: {error}"))
            })?,
            None => HashMap::new(),
        };
        Ok(Self { usage, examples })
    }

    /// The snippet block for one record (call sites first, then examples).
    #[must_use]
    pub fn for_record(&self, id: &str) -> Snippets {
        let usage_sites = self
            .usage
            .get(id)
            .map(|entry| entry.sites.as_slice())
            .unwrap_or_default();
        let examples = self.examples.get(id).map(Vec::as_slice).unwrap_or_default();
        let total = u64::try_from(usage_sites.len() + examples.len()).unwrap_or(u64::MAX);
        let mut items: Vec<Snippet> = Vec::new();
        for site in usage_sites {
            items.push(Snippet {
                kind: "call-site",
                app: site.app.clone(),
                file: site.file.clone(),
                line: site.line,
                text: clip(&site.snippet),
                origin: String::new(),
            });
        }
        for example in examples {
            items.push(Snippet {
                kind: "example",
                app: String::new(),
                file: example.file.clone(),
                line: 0,
                text: clip(&example.code),
                origin: example.origin.clone(),
            });
        }
        let truncated = items.len() > MAX_SNIPPETS;
        items.truncate(MAX_SNIPPETS);
        Snippets {
            items,
            total,
            truncated,
        }
    }
}

fn clip(text: &str) -> String {
    if text.chars().count() <= MAX_SNIPPET_CHARS {
        return text.to_string();
    }
    let mut out: String = text
        .chars()
        .take(MAX_SNIPPET_CHARS.saturating_sub(1))
        .collect();
    out.push('…');
    out
}
