//! Static detection: the `scan` phase. Nothing is copied and no repository code runs.
//!
//! Detection reads only manifests and text files:
//!
//! * **Rust** — root `Cargo.toml`: a `[package]` candidate for the root package and one for every
//!   `[workspace] members` entry (literal paths or globs, with `exclude` honoured). Each candidate
//!   records its name/description, entry guess, external dependencies, the transitive closure over
//!   internal path dependencies, and its payload (manifest, build script, declared
//!   lib/bin/test/bench/example targets and `src/`).
//! * **JavaScript/TypeScript** — root `package.json`: `workspaces` (`[...]` or `{packages: [...]}`)
//!   entries become `package` candidates; a repository without workspaces becomes one root package.
//! * **Python** — `pyproject.toml` (PEP 621 or Poetry) or `setup.py` produces one `module`
//!   candidate.
//! * **Docs** — `README*`, root-level Markdown, `docs/**` and the reference directories
//!   (`rfcs/`, `adr/`, `architecture/`, …), capped at [`MAX_DOCS`] and deduped by content hash.
//! * **Licences** — `LICENSE*`/`LICENCE*`/`COPYING*`/`UNLICENSE*` at the repository root and at or
//!   above each candidate directory (the nearest one wins, which is what makes a monorepo's
//!   per-package licences work).
//! * **CI** — common workflow paths, inventoried only and never treated as code.
//!
//! The scan is deterministic: the walker sorts, candidate order is root package first then
//! declaration order, and every count is a projection of the files it read.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::Path;

use globset::Glob;
use serde::{Deserialize, Serialize};

use super::licence::{Licence, classify, is_licence_file};
use super::walk::{self, MAX_CANDIDATES, MAX_DOCS, MAX_TEXT_FILE_BYTES, MAX_WALK_ENTRIES};

/// One payload file a candidate intends to carry (recorded by scan; hashed by extract).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PayloadFile {
    /// The repository-relative source path.
    pub path: String,
    /// The source file's size.
    #[serde(default)]
    pub bytes: u64,
    /// The content SHA-256, when the extractor hashed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// Whether the bytes were copied into `payload/`.
    #[serde(default)]
    pub copied: bool,
}

/// The recorded `cargo check` result for one candidate.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildRecord {
    /// `pass` | `fail` | `unverified`.
    #[serde(default = "unverified_status")]
    pub status: String,
    /// Why it was not attempted, or the bounded failure text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

fn unverified_status() -> String {
    "unverified".to_string()
}

impl BuildRecord {
    /// The wire projection.
    #[must_use]
    pub fn view(&self) -> codedon_api::ReposcrapBuildView {
        codedon_api::ReposcrapBuildView {
            status: self.status.clone(),
            reason: self.reason.clone(),
        }
    }
}

/// One detected candidate, as `scan.json` and `catalog.json` record it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
    /// `crate` | `package` | `module` | `doc`.
    pub kind: String,
    /// `rust` | `javascript` | `typescript` | `python` | `markdown`.
    pub language: String,
    /// The stable id (`crate-<slug>`).
    pub id: String,
    /// The package/module/doc title.
    pub title: String,
    /// A one-line description.
    pub summary: String,
    /// The source-relative directory (`""` = repository root).
    pub dir: String,
    /// The entry file (repository-relative), when detected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    /// Ecosystem entry-point declarations (`src/lib.rs`, `package.json main`, `__main__.py`, …).
    #[serde(default)]
    pub entry_points: Vec<String>,
    /// Declared external dependencies, one `name version` line each.
    #[serde(default)]
    pub deps: Vec<String>,
    /// Internal candidate ids this candidate depends on directly.
    #[serde(default)]
    pub internal_deps: Vec<String>,
    /// Transitive closure over internal dependencies (excluding the candidate itself).
    #[serde(default)]
    pub closure: Vec<String>,
    /// The payload plan (recorded by scan, filled with hashes by extract).
    #[serde(default)]
    pub payload: Vec<PayloadFile>,
    /// Payload file count.
    #[serde(default)]
    pub files: u64,
    /// Payload bytes.
    #[serde(default)]
    pub bytes: u64,
    /// Counted source lines.
    #[serde(default)]
    pub lines: u64,
    /// Heuristic test count.
    #[serde(default)]
    pub tests: u64,
    /// The detected licence.
    #[serde(default)]
    pub licence: Licence,
    /// True when the candidate has no copied payload.
    #[serde(default)]
    pub index_only: bool,
    /// Why it is index-only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extraction_reason: Option<String>,
    /// The payload directory relative to the scrapbook (`scraps/<id>/payload`), when copied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload_path: Option<String>,
    /// The SHA-256 over the catalogued `(path, sha256)` pairs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
    /// The recorded `cargo check`.
    #[serde(default)]
    pub build: BuildRecord,
}

impl Candidate {
    /// The wire projection, including the policy verdict's risk word.
    #[must_use]
    pub fn view(&self, risk: Option<&str>) -> codedon_api::ReposcrapCandidateView {
        let mut licence = self.licence.view();
        licence.risk = risk.map(str::to_string);
        codedon_api::ReposcrapCandidateView {
            id: self.id.clone(),
            kind: self.kind.clone(),
            language: self.language.clone(),
            title: self.title.clone(),
            summary: self.summary.clone(),
            dir: self.dir.clone(),
            entry: self.entry.clone(),
            deps: self.deps.clone(),
            closure: self.closure.clone(),
            files: self.files,
            bytes: self.bytes,
            lines: self.lines,
            tests: self.tests,
            licence,
            index_only: self.index_only,
            extraction_reason: self.extraction_reason.clone(),
            payload_path: self.payload_path.clone(),
            hash: self.hash.clone(),
            build: self.build.view(),
        }
    }

    /// Recompute `files`/`bytes` from the payload plan.
    pub fn recount(&mut self) {
        self.files = u64::try_from(self.payload.len()).unwrap_or(u64::MAX);
        self.bytes = self.payload.iter().map(|file| file.bytes).sum();
    }
}

/// One documentation candidate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocFile {
    /// The repository-relative path.
    pub path: String,
    /// The file size.
    pub bytes: u64,
    /// The content SHA-256 (the dedupe key).
    pub sha256: String,
    /// Reference material (an RFC, ADR or architecture note).
    pub reference: bool,
}

/// One inventoried CI file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CiFile {
    /// The repository-relative path.
    pub path: String,
    /// The file size.
    pub bytes: u64,
}

/// One classified licence file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LicenceFile {
    /// The repository-relative path.
    pub path: String,
    /// The classifier's verdict.
    pub licence: Licence,
}

/// The complete `scan` result (`scan.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanResult {
    /// `reposcrap-scan/1`.
    pub format: String,
    /// The scrapbook name.
    pub name: String,
    /// When the scan ran (RFC 3339 UTC).
    pub scanned_at: String,
    /// The pinned commit.
    pub commit: String,
    /// The tracked branch.
    pub branch: String,
    /// The detected candidates.
    pub candidates: Vec<Candidate>,
    /// The documentation inventory.
    #[serde(default)]
    pub docs: Vec<DocFile>,
    /// The CI inventory.
    #[serde(default)]
    pub ci: Vec<CiFile>,
    /// Every classified licence file.
    #[serde(default)]
    pub licences: Vec<LicenceFile>,
    /// An honest note (a truncated walk, the 400-candidate cap).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// True when a cap cut the scan.
    #[serde(default)]
    pub truncated: bool,
}

/// The known CI file paths/prefixes (`inventoried`, never a candidate).
const CI_PATHS: &[&str] = &[
    ".github/workflows/",
    ".gitlab-ci.yml",
    ".travis.yml",
    "Jenkinsfile",
    "azure-pipelines.yml",
    "appveyor.yml",
    ".circleci/config.yml",
    "bitbucket-pipelines.yml",
    ".drone.yml",
    "cloudbuild.yaml",
    "Makefile",
];

/// Scan one extracted tree (a clone working tree or a `git archive` extract).
#[must_use]
pub fn scan(root: &Path, name: &str, commit: &str, branch: &str, now: &str) -> ScanResult {
    let walked = walk::walk(root);
    let mut note: Option<String> = None;
    let mut truncated = walked.truncated;
    if walked.truncated {
        note = Some(format!(
            "the walk stopped at {MAX_WALK_ENTRIES} entries; the catalogue is truncated"
        ));
    }
    let licences = detect_licences(root, &walked.files);
    let (docs, docs_truncated) = detect_docs(root, &walked.files);
    if docs_truncated {
        truncated = true;
    }
    let mut candidates = Vec::new();
    detect_rust(root, &mut candidates, &licences);
    detect_javascript(root, &mut candidates, &licences);
    detect_python(root, &mut candidates, &licences);
    for doc in &docs {
        candidates.push(doc_candidate(root, doc, &licences));
    }
    if candidates.len() > MAX_CANDIDATES {
        candidates.truncate(MAX_CANDIDATES);
        truncated = true;
        note = Some(format!(
            "more than {MAX_CANDIDATES} candidates were found; the list is capped (a safety valve, \
             not a completeness guarantee)"
        ));
    }
    assign_ids(&mut candidates);
    resolve_closure(&mut candidates);

    let ci = detect_ci(&walked.files);
    for candidate in &mut candidates {
        candidate.recount();
    }

    ScanResult {
        format: codedon_api::REPOSCRAP_SCAN_FORMAT.to_string(),
        name: name.to_string(),
        scanned_at: now.to_string(),
        commit: commit.to_string(),
        branch: branch.to_string(),
        candidates,
        docs,
        ci,
        licences,
        note,
        truncated,
    }
}

/// Classify every licence-like file the walk saw.
fn detect_licences(root: &Path, files: &[walk::WalkEntry]) -> Vec<LicenceFile> {
    let mut output = Vec::new();
    for file in files {
        let name = file.path.rsplit('/').next().unwrap_or(&file.path);
        if !is_licence_file(name) {
            continue;
        }
        let Some(text) = walk::read_text(&root.join(&file.path), &file.path) else {
            output.push(LicenceFile {
                path: file.path.clone(),
                licence: Licence::unknown(Some(file.path.clone())),
            });
            continue;
        };
        let licence = classify(&text, Some(file.path.clone()));
        output.push(LicenceFile {
            path: file.path.clone(),
            licence,
        });
    }
    output.sort_by(|left, right| left.path.cmp(&right.path));
    output
}

/// The effective licence for a candidate directory: the nearest licence file at or above it,
/// falling back to the repository root.
fn effective_licence(directory: &str, licences: &[LicenceFile]) -> Licence {
    let mut current = Some(directory.to_string());
    while let Some(directory) = current {
        for entry in licences {
            let entry_dir = entry
                .path
                .rsplit_once('/')
                .map(|(parent, _)| parent)
                .unwrap_or("");
            if entry_dir == directory {
                return entry.licence.clone();
            }
        }
        current = directory
            .rsplit_once('/')
            .map(|(parent, _)| parent.to_string());
        if directory.is_empty() {
            break;
        }
    }
    // Root-level licence with no directory.
    licences
        .iter()
        .find(|entry| !entry.path.contains('/'))
        .map(|entry| entry.licence.clone())
        .unwrap_or_else(Licence::none)
}

/// One documentation candidate: the Markdown file itself, subject to the same licence gate.
fn doc_candidate(root: &Path, doc: &DocFile, licences: &[LicenceFile]) -> Candidate {
    let directory = doc
        .path
        .rsplit_once('/')
        .map(|(parent, _)| parent.to_string())
        .unwrap_or_default();
    let title = doc.path.clone();
    Candidate {
        kind: "doc".to_string(),
        language: "markdown".to_string(),
        id: format!("doc-{}", walk::slug(title.trim_end_matches(".md"))),
        title,
        summary: first_paragraph(root, &doc.path),
        dir: directory.clone(),
        entry: Some(doc.path.clone()),
        entry_points: vec![doc.path.clone()],
        deps: Vec::new(),
        internal_deps: Vec::new(),
        closure: Vec::new(),
        payload: vec![PayloadFile {
            path: doc.path.clone(),
            bytes: doc.bytes,
            sha256: Some(doc.sha256.clone()),
            copied: false,
        }],
        files: 1,
        bytes: doc.bytes,
        lines: 0,
        tests: 0,
        licence: effective_licence(&directory, licences),
        index_only: true,
        extraction_reason: None,
        payload_path: None,
        hash: None,
        build: BuildRecord {
            status: "unverified".to_string(),
            reason: Some("documentation candidates are never built by extract".to_string()),
        },
    }
}

/// The first non-heading paragraph of a Markdown file (bounded).
fn first_paragraph(root: &Path, relative: &str) -> String {
    let Some(text) = walk::read_text(&root.join(relative), relative) else {
        return String::new();
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("```") {
            continue;
        }
        return line.chars().take(200).collect();
    }
    String::new()
}

/// Push a candidate with its licence resolved.
fn push_candidate(
    candidates: &mut Vec<Candidate>,
    mut candidate: Candidate,
    licences: &[LicenceFile],
) {
    candidate.licence = effective_licence(&candidate.dir, licences);
    candidates.push(candidate);
}

// ── Rust ───────────────────────────────────────────────────────────────────────────────────

/// Detect the root package and every workspace member.
fn detect_rust(root: &Path, candidates: &mut Vec<Candidate>, licences: &[LicenceFile]) {
    let Some(text) = read_manifest(root, "Cargo.toml") else {
        return;
    };
    let Ok(manifest) = toml::from_str::<toml::Value>(&text) else {
        return;
    };
    let mut directories: Vec<String> = Vec::new();
    if manifest.get("package").is_some() {
        directories.push(String::new());
    }
    if let Some(workspace) = manifest.get("workspace") {
        let excludes = string_array(workspace.get("exclude"));
        let members = string_array(workspace.get("members"));
        if !members.is_empty() {
            let all_manifests = walk::walk(root);
            let manifest_dirs: Vec<String> = all_manifests
                .files
                .iter()
                .filter(|file| file.path == "Cargo.toml" || file.path.ends_with("/Cargo.toml"))
                .map(|file| {
                    file.path
                        .rsplit_once('/')
                        .map(|(parent, _)| parent.to_string())
                        .unwrap_or_default()
                })
                .collect();
            for member in members {
                for directory in expand_member(&member, &manifest_dirs, &excludes) {
                    if !directories.contains(&directory) {
                        directories.push(directory);
                    }
                }
            }
        }
    }
    for directory in directories {
        let relative = if directory.is_empty() {
            "Cargo.toml".to_string()
        } else {
            format!("{directory}/Cargo.toml")
        };
        let Some(manifest_text) = read_manifest(root, &relative) else {
            continue;
        };
        let Ok(value) = toml::from_str::<toml::Value>(&manifest_text) else {
            continue;
        };
        if value.get("package").is_none() {
            continue;
        }
        if let Some(candidate) = rust_candidate(root, &directory, &value) {
            push_candidate(candidates, candidate, licences);
        }
    }
}

/// Expand one `workspace.members` entry (a literal directory or a glob) against the manifests the
/// walk found.
fn expand_member(member: &str, manifest_dirs: &[String], excludes: &[String]) -> Vec<String> {
    let member = walk::normalise(member);
    let excluded = |directory: &str| {
        excludes.iter().any(|pattern| {
            let pattern = walk::normalise(pattern);
            directory == pattern
                || Glob::new(&pattern).is_ok_and(|glob| glob.compile_matcher().is_match(directory))
        })
    };
    if !member.contains('*') && !member.contains('?') && !member.contains('[') {
        return if manifest_dirs.contains(&member) && !excluded(&member) {
            vec![member]
        } else {
            Vec::new()
        };
    }
    let Ok(glob) = Glob::new(&member) else {
        return Vec::new();
    };
    let matcher = glob.compile_matcher();
    let mut matched: Vec<String> = manifest_dirs
        .iter()
        .filter(|directory| matcher.is_match(directory) && !excluded(directory))
        .cloned()
        .collect();
    matched.sort();
    matched.dedup();
    matched
}

/// Build one Rust crate candidate from its parsed manifest.
fn rust_candidate(root: &Path, directory: &str, manifest: &toml::Value) -> Option<Candidate> {
    let package = manifest.get("package")?;
    let name = package
        .get("name")
        .and_then(toml::Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            directory
                .rsplit('/')
                .next()
                .map(str::to_string)
                .filter(|value| !value.is_empty())
        })?;
    let description = package
        .get("description")
        .and_then(toml::Value::as_str)
        .unwrap_or("")
        .to_string();

    let mut payload: Vec<String> = vec![join(directory, "Cargo.toml")];
    if let Some(build) = package.get("build") {
        match build {
            toml::Value::String(path) => payload.push(join(directory, path)),
            toml::Value::Boolean(true) => payload.push(join(directory, "build.rs")),
            _ => {}
        }
    } else {
        payload.push(join(directory, "build.rs"));
    }

    let mut entry: Option<String> = None;
    let mut entry_points: Vec<String> = Vec::new();
    if let Some(lib) = manifest.get("lib") {
        let path = lib
            .get("path")
            .and_then(toml::Value::as_str)
            .unwrap_or("src/lib.rs");
        let path = join(directory, path);
        if exists(root, &path) {
            payload.push(path.clone());
            entry_points.push(path.clone());
            entry.get_or_insert(path);
        }
    } else {
        let path = join(directory, "src/lib.rs");
        if exists(root, &path) {
            payload.push(path.clone());
            entry_points.push(path.clone());
            entry = Some(path);
        }
    }
    collect_targets(
        root,
        directory,
        manifest,
        "bin",
        "src/main.rs",
        &mut payload,
        &mut entry_points,
        &mut entry,
    );
    collect_targets(
        root,
        directory,
        manifest,
        "test",
        "tests",
        &mut payload,
        &mut entry_points,
        &mut entry,
    );
    collect_targets(
        root,
        directory,
        manifest,
        "bench",
        "benches",
        &mut payload,
        &mut entry_points,
        &mut entry,
    );
    collect_targets(
        root,
        directory,
        manifest,
        "example",
        "examples",
        &mut payload,
        &mut entry_points,
        &mut entry,
    );

    // `src/**` and any declared target directories under the package.
    let src = join(directory, "src");
    let walked = walk::walk(root);
    for file in &walked.files {
        let under_src = file.path == src || file.path.starts_with(&format!("{src}/"));
        if under_src {
            payload.push(file.path.clone());
        }
    }

    let (deps, internal_deps_raw) = rust_dependencies(manifest, directory, root);
    let (lines, tests) = payload_stats(root, &payload, "rust");
    payload.sort();
    payload.dedup();
    let files = payload
        .iter()
        .map(|path| PayloadFile {
            path: path.clone(),
            bytes: fs::metadata(root.join(path))
                .map(|metadata| metadata.len())
                .unwrap_or(0),
            sha256: None,
            copied: false,
        })
        .collect::<Vec<_>>();

    Some(Candidate {
        kind: "crate".to_string(),
        language: "rust".to_string(),
        id: format!("crate-{}", walk::slug(&name)),
        title: name,
        summary: if description.is_empty() {
            "Rust crate".to_string()
        } else {
            description
        },
        dir: directory.to_string(),
        entry,
        entry_points,
        deps,
        internal_deps: internal_deps_raw,
        closure: Vec::new(),
        payload: files.clone(),
        files: u64::try_from(files.len()).unwrap_or(u64::MAX),
        bytes: files.iter().map(|file| file.bytes).sum(),
        lines,
        tests,
        licence: Licence::none(),
        index_only: true,
        extraction_reason: None,
        payload_path: None,
        hash: None,
        build: BuildRecord::default(),
    })
}

/// Collect one Cargo target table (`[[bin]]`, `[[test]]`, …), falling back to the conventional
/// directory when the manifest declares none.
#[allow(clippy::too_many_arguments)]
fn collect_targets(
    root: &Path,
    directory: &str,
    manifest: &toml::Value,
    table: &str,
    fallback: &str,
    payload: &mut Vec<String>,
    entry_points: &mut Vec<String>,
    entry: &mut Option<String>,
) {
    let entries = manifest.get(table).and_then(toml::Value::as_array);
    match entries {
        Some(array) if !array.is_empty() => {
            for item in array {
                let path = item
                    .get("path")
                    .and_then(toml::Value::as_str)
                    .map(|path| join(directory, path))
                    .unwrap_or_else(|| {
                        let name = item
                            .get("name")
                            .and_then(toml::Value::as_str)
                            .unwrap_or("target");
                        join(directory, &format!("{fallback}/{name}.rs"))
                    });
                if exists(root, &path) {
                    payload.push(path.clone());
                    entry_points.push(path.clone());
                    if table == "bin" {
                        entry.get_or_insert(path);
                    }
                }
            }
        }
        _ => {
            let path = join(directory, &format!("{fallback}/main.rs"));
            let path = if table == "bin" { path } else { String::new() };
            if !path.is_empty() && exists(root, &path) {
                payload.push(path.clone());
                entry_points.push(path.clone());
                entry.get_or_insert(path);
            }
        }
    }
}

/// The external dependency lines and internal path-dependency directories of one Cargo manifest.
fn rust_dependencies(
    manifest: &toml::Value,
    directory: &str,
    root: &Path,
) -> (Vec<String>, Vec<String>) {
    let mut external = Vec::new();
    let mut internal = Vec::new();
    for table in ["dependencies", "dev-dependencies", "build-dependencies"] {
        let Some(entries) = manifest.get(table).and_then(toml::Value::as_table) else {
            continue;
        };
        for (name, value) in entries {
            match value {
                toml::Value::String(version) => {
                    external.push(format!("{name} {version}"));
                }
                toml::Value::Table(details) => {
                    if let Some(path) = details.get("path").and_then(toml::Value::as_str) {
                        let relative = join(directory, path);
                        let canonical = normalise_join(root, &relative);
                        internal.push(canonical);
                    } else {
                        let version = details
                            .get("version")
                            .and_then(toml::Value::as_str)
                            .unwrap_or("*");
                        external.push(format!("{name} {version}"));
                    }
                }
                _ => external.push(name.clone()),
            }
        }
    }
    external.sort();
    internal.sort();
    internal.dedup();
    (external, internal)
}

/// Normalise a `dir/../other` style relative path lexically (no filesystem access).
fn normalise_join(root: &Path, relative: &str) -> String {
    let _ = root;
    let mut parts: Vec<&str> = Vec::new();
    let normalised = walk::normalise(relative);
    for part in normalised.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

// ── JavaScript / TypeScript ────────────────────────────────────────────────────────────────

fn detect_javascript(root: &Path, candidates: &mut Vec<Candidate>, licences: &[LicenceFile]) {
    let Some(text) = read_manifest(root, "package.json") else {
        return;
    };
    let Ok(manifest) = serde_json::from_str::<serde_json::Value>(&text) else {
        return;
    };
    let mut directories: Vec<String> = Vec::new();
    let workspaces = manifest.get("workspaces");
    if let Some(value) = workspaces {
        let patterns: Vec<String> = match value {
            serde_json::Value::Array(items) => items
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_string)
                .collect(),
            serde_json::Value::Object(object) => object
                .get("packages")
                .and_then(serde_json::Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(serde_json::Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        let walked = walk::walk(root);
        let package_dirs: Vec<String> = walked
            .files
            .iter()
            .filter(|file| file.path == "package.json" || file.path.ends_with("/package.json"))
            .map(|file| {
                file.path
                    .rsplit_once('/')
                    .map(|(parent, _)| parent.to_string())
                    .unwrap_or_default()
            })
            .collect();
        for pattern in patterns {
            for directory in expand_member(&pattern, &package_dirs, &[]) {
                if !directories.contains(&directory) {
                    directories.push(directory);
                }
            }
        }
    }
    if directories.is_empty() {
        directories.push(String::new());
    }
    for directory in directories {
        let manifest_path = join(&directory, "package.json");
        let Some(text) = read_manifest(root, &manifest_path) else {
            continue;
        };
        let Ok(manifest) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        if let Some(mut candidate) = javascript_candidate(root, &directory, &manifest) {
            candidate.licence = effective_licence(&candidate.dir, licences);
            candidates.push(candidate);
        }
    }
}

fn javascript_candidate(
    root: &Path,
    directory: &str,
    manifest: &serde_json::Value,
) -> Option<Candidate> {
    let name = manifest
        .get("name")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            directory
                .rsplit('/')
                .next()
                .map(str::to_string)
                .filter(|value| !value.is_empty())
        })?;
    let description = manifest
        .get("description")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .to_string();
    let mut payload: Vec<String> = vec![join(directory, "package.json")];
    for file in walk::walk(root).files {
        let parent = file
            .path
            .rsplit_once('/')
            .map(|(parent, _)| parent)
            .unwrap_or("");
        let name = file.path.rsplit('/').next().unwrap_or(&file.path);
        let lower = name.to_ascii_lowercase();
        let direct = parent == directory;
        let config = direct
            && (lower.starts_with("readme")
                || lower.starts_with("tsconfig")
                || lower.starts_with(".babelrc")
                || lower.starts_with(".eslintrc")
                || lower.starts_with(".prettierrc")
                || lower.starts_with(".npmrc")
                || lower.starts_with(".nvmrc")
                || lower.ends_with(".config.js")
                || lower.ends_with(".config.ts")
                || lower.ends_with(".config.mjs")
                || lower.ends_with(".config.cjs")
                || lower == "index.js"
                || lower == "index.ts"
                || lower.starts_with("license")
                || lower.starts_with("licence"));
        let under_code = (directory.is_empty()
            && (file.path.starts_with("src/") || file.path.starts_with("lib/")))
            || (!directory.is_empty()
                && (file.path.starts_with(&format!("{directory}/src/"))
                    || file.path.starts_with(&format!("{directory}/lib/"))));
        if config || under_code {
            payload.push(file.path.clone());
        }
    }
    // A package without src/ or lib/ carries its own text files (bounded by the walker).
    if payload.len() <= 1 {
        for file in walk::walk(root).files {
            let inside = directory.is_empty()
                || file.path == directory
                || file.path.starts_with(&format!("{directory}/"));
            let direct = directory.is_empty()
                || file
                    .path
                    .rsplit_once('/')
                    .is_some_and(|(parent, _)| parent == directory);
            if inside && direct {
                payload.push(file.path.clone());
            }
        }
    }
    let (deps, internal_deps) = javascript_dependencies(manifest, directory);
    let mut entry_points = Vec::new();
    let mut entry = None;
    for key in ["source", "module", "main", "browser", "types"] {
        if let Some(value) = manifest.get(key).and_then(serde_json::Value::as_str) {
            let path = join(directory, value.trim_start_matches("./"));
            let path = if exists(root, &path) {
                path
            } else {
                continue;
            };
            entry_points.push(path.clone());
            entry.get_or_insert(path);
        }
    }
    let (lines, tests) = payload_stats(root, &payload, "javascript");
    payload.sort();
    payload.dedup();
    let payload = payload
        .into_iter()
        .map(|path| PayloadFile {
            bytes: fs::metadata(root.join(&path))
                .map(|metadata| metadata.len())
                .unwrap_or(0),
            path,
            sha256: None,
            copied: false,
        })
        .collect::<Vec<_>>();
    let language = if payload
        .iter()
        .any(|file| walk::language_of(&file.path) == Some("typescript"))
    {
        "typescript"
    } else {
        "javascript"
    };
    Some(Candidate {
        kind: "package".to_string(),
        language: language.to_string(),
        id: format!("package-{}", walk::slug(&name)),
        title: name,
        summary: if description.is_empty() {
            "JavaScript package".to_string()
        } else {
            description
        },
        dir: directory.to_string(),
        entry,
        entry_points,
        deps,
        internal_deps,
        closure: Vec::new(),
        files: u64::try_from(payload.len()).unwrap_or(u64::MAX),
        bytes: payload.iter().map(|file| file.bytes).sum(),
        payload,
        lines,
        tests,
        licence: Licence::none(),
        index_only: true,
        extraction_reason: None,
        payload_path: None,
        hash: None,
        build: BuildRecord::default(),
    })
}

fn javascript_dependencies(
    manifest: &serde_json::Value,
    directory: &str,
) -> (Vec<String>, Vec<String>) {
    let mut external = Vec::new();
    let mut internal = Vec::new();
    for table in [
        "dependencies",
        "devDependencies",
        "peerDependencies",
        "optionalDependencies",
    ] {
        let Some(object) = manifest.get(table).and_then(serde_json::Value::as_object) else {
            continue;
        };
        for (name, value) in object {
            let version = value.as_str().unwrap_or("*");
            if version.starts_with("workspace:") {
                internal.push(format!("name:{name}"));
            } else if version.starts_with("file:") || version.starts_with("link:") {
                let relative = version
                    .split_once(':')
                    .map(|(_, path)| path.trim())
                    .unwrap_or("");
                internal.push(normalise_join(Path::new(""), &join(directory, relative)));
            } else {
                external.push(format!("{name} {version}"));
            }
        }
    }
    external.sort();
    internal.sort();
    internal.dedup();
    (external, internal)
}

// ── Python ─────────────────────────────────────────────────────────────────────────────────

fn detect_python(root: &Path, candidates: &mut Vec<Candidate>, licences: &[LicenceFile]) {
    let pyproject = read_manifest(root, "pyproject.toml");
    let setup_py = read_manifest(root, "setup.py");
    let setup_cfg = read_manifest(root, "setup.cfg");
    if pyproject.is_none() && setup_py.is_none() && setup_cfg.is_none() {
        return;
    }
    let mut name: Option<String> = None;
    let mut description = String::new();
    let mut deps: Vec<String> = Vec::new();
    let mut requires_python: Option<String> = None;
    if let Some(text) = pyproject.as_deref()
        && let Ok(value) = toml::from_str::<toml::Value>(text)
    {
        if let Some(project) = value.get("project") {
            name = project
                .get("name")
                .and_then(toml::Value::as_str)
                .map(str::to_string);
            description = project
                .get("description")
                .and_then(toml::Value::as_str)
                .unwrap_or("")
                .to_string();
            deps.extend(string_array(project.get("dependencies")));
            requires_python = project
                .get("requires-python")
                .and_then(toml::Value::as_str)
                .map(str::to_string);
        }
        if let Some(poetry) = value.get("tool").and_then(|tool| tool.get("poetry")) {
            name = name.or_else(|| {
                poetry
                    .get("name")
                    .and_then(toml::Value::as_str)
                    .map(str::to_string)
            });
            description = if description.is_empty() {
                poetry
                    .get("description")
                    .and_then(toml::Value::as_str)
                    .unwrap_or("")
                    .to_string()
            } else {
                description
            };
            if let Some(table) = poetry.get("dependencies").and_then(toml::Value::as_table) {
                for (dep, value) in table {
                    if dep == "python" {
                        continue;
                    }
                    let version = value
                        .as_str()
                        .map(str::to_string)
                        .or_else(|| {
                            value
                                .get("version")
                                .and_then(toml::Value::as_str)
                                .map(str::to_string)
                        })
                        .unwrap_or_else(|| "*".to_string());
                    deps.push(format!("{dep} {version}"));
                }
            }
        }
    }
    let mut payload: Vec<String> = Vec::new();
    for manifest in ["pyproject.toml", "setup.py", "setup.cfg", "MANIFEST.in"] {
        if exists(root, manifest) {
            payload.push(manifest.to_string());
        }
    }
    for file in walk::walk(root).files {
        let name = file
            .path
            .rsplit('/')
            .next()
            .unwrap_or(&file.path)
            .to_ascii_lowercase();
        if (name.starts_with("requirements") && name.ends_with(".txt"))
            || name.starts_with("readme")
        {
            payload.push(file.path.clone());
        }
    }
    let module_dir = name.as_deref().map(|name| {
        let normalised = name.replace('-', "_").to_ascii_lowercase();
        let candidates = [
            format!("src/{normalised}"),
            normalised.clone(),
            "src".to_string(),
            String::new(),
        ];
        candidates
            .into_iter()
            .find(|directory| {
                let path = if directory.is_empty() {
                    root.to_path_buf()
                } else {
                    root.join(directory)
                };
                path.join("__init__.py").exists()
                    || path.join("__main__.py").exists()
                    || (directory.is_empty()
                        && fs::read_dir(&path)
                            .map(|read| {
                                read.filter_map(Result::ok).any(|entry| {
                                    entry.file_name().to_string_lossy().ends_with(".py")
                                })
                            })
                            .unwrap_or(false))
            })
            .unwrap_or_default()
    });
    let directory = module_dir.unwrap_or_default();
    for file in walk::walk(root).files {
        let inside = directory.is_empty() || file.path.starts_with(&format!("{directory}/"));
        if inside && file.path.to_ascii_lowercase().ends_with(".py") {
            payload.push(file.path.clone());
        }
    }
    payload.sort();
    payload.dedup();
    let (lines, tests) = payload_stats(root, &payload, "python");
    let payload = payload
        .into_iter()
        .map(|path| PayloadFile {
            bytes: fs::metadata(root.join(&path))
                .map(|metadata| metadata.len())
                .unwrap_or(0),
            path,
            sha256: None,
            copied: false,
        })
        .collect::<Vec<_>>();
    let package_name = name.unwrap_or_else(|| {
        directory
            .rsplit('/')
            .next()
            .filter(|value| !value.is_empty())
            .unwrap_or("python-module")
            .to_string()
    });
    let mut entry_points = Vec::new();
    let mut entry = None;
    for candidate in ["__main__.py", "__init__.py"] {
        let path = if directory.is_empty() {
            candidate.to_string()
        } else {
            join(&directory, candidate)
        };
        if exists(root, &path) {
            entry_points.push(path.clone());
            entry.get_or_insert(path);
        }
    }
    if let Some(requires) = requires_python {
        deps.push(format!("python {requires}"));
    }
    deps.sort();
    deps.dedup();
    let mut candidate = Candidate {
        kind: "module".to_string(),
        language: "python".to_string(),
        id: format!("module-{}", walk::slug(&package_name)),
        title: package_name,
        summary: if description.is_empty() {
            "Python module".to_string()
        } else {
            description
        },
        dir: directory,
        entry,
        entry_points,
        deps,
        internal_deps: Vec::new(),
        closure: Vec::new(),
        files: u64::try_from(payload.len()).unwrap_or(u64::MAX),
        bytes: payload.iter().map(|file| file.bytes).sum(),
        payload,
        lines,
        tests,
        licence: Licence::none(),
        index_only: true,
        extraction_reason: None,
        payload_path: None,
        hash: None,
        build: BuildRecord::default(),
    };
    candidate.licence = effective_licence(&candidate.dir, licences);
    candidates.push(candidate);
}

// ── docs and CI ───────────────────────────────────────────────────────────────────────────

/// Collect the documentation candidates (deduped by content hash, capped).
fn detect_docs(root: &Path, files: &[walk::WalkEntry]) -> (Vec<DocFile>, bool) {
    let mut docs: Vec<DocFile> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for file in files {
        if !walk::is_doc_path(&file.path) || file.bytes > MAX_TEXT_FILE_BYTES {
            continue;
        }
        let Some(text) = walk::read_text(&root.join(&file.path), &file.path) else {
            continue;
        };
        let sha256 = walk::sha256_hex(text.as_bytes());
        if !seen.insert(sha256.clone()) {
            continue;
        }
        docs.push(DocFile {
            path: file.path.clone(),
            bytes: file.bytes,
            sha256,
            reference: walk::is_reference_doc(&file.path),
        });
        if docs.len() >= MAX_DOCS {
            return (docs, true);
        }
    }
    (docs, false)
}

fn detect_ci(files: &[walk::WalkEntry]) -> Vec<CiFile> {
    files
        .iter()
        .filter(|file| {
            CI_PATHS.iter().any(|path| {
                if path.ends_with('/') {
                    file.path.starts_with(path)
                } else if path.contains('/') {
                    file.path == *path || file.path.ends_with(&format!("/{path}"))
                } else {
                    file.path == *path || file.path.starts_with(&format!("{path} "))
                }
            })
        })
        .map(|file| CiFile {
            path: file.path.clone(),
            bytes: file.bytes,
        })
        .collect()
}

// ── helpers ────────────────────────────────────────────────────────────────────────────────

/// Read one manifest below the scan root (bounded, text only).
fn read_manifest(root: &Path, relative: &str) -> Option<String> {
    let path = root.join(relative);
    let metadata = fs::symlink_metadata(&path).ok()?;
    if !metadata.file_type().is_file() || metadata.len() > MAX_TEXT_FILE_BYTES * 4 {
        return None;
    }
    fs::read_to_string(path).ok()
}

/// Join a candidate directory with a package-relative path (forward slashes).
fn join(directory: &str, relative: &str) -> String {
    if directory.is_empty() {
        walk::normalise(relative)
    } else if relative.is_empty() {
        directory.to_string()
    } else {
        walk::normalise(&format!("{directory}/{relative}"))
    }
}

/// True when the scan root carries that file.
fn exists(root: &Path, relative: &str) -> bool {
    !relative.is_empty() && fs::symlink_metadata(root.join(relative)).is_ok()
}

/// Count lines/tests over a payload plan's text files of one language.
fn payload_stats(root: &Path, payload: &[String], language: &str) -> (u64, u64) {
    let mut lines = 0u64;
    let mut tests = 0u64;
    for relative in payload {
        let Some(text) = walk::read_text(&root.join(relative), relative) else {
            continue;
        };
        let (file_lines, file_tests) = walk::lines_and_tests(language, &text);
        lines = lines.saturating_add(file_lines);
        tests = tests.saturating_add(file_tests);
    }
    (lines, tests)
}

/// A `toml` array of strings.
fn string_array(value: Option<&toml::Value>) -> Vec<String> {
    value
        .and_then(toml::Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(toml::Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Give every candidate a unique id (a collision gets a numeric suffix).
fn assign_ids(candidates: &mut [Candidate]) {
    let mut used: BTreeMap<String, u32> = BTreeMap::new();
    for candidate in candidates {
        let base = candidate.id.clone();
        let count = used.entry(base.clone()).or_insert(0);
        *count += 1;
        if *count > 1 {
            candidate.id = format!("{base}-{}", *count);
        }
    }
}

/// Resolve internal dependencies to candidate ids and compute each candidate's transitive closure.
fn resolve_closure(candidates: &mut [Candidate]) {
    let directory_to_id: BTreeMap<String, String> = candidates
        .iter()
        .map(|candidate| (candidate.dir.clone(), candidate.id.clone()))
        .collect();
    let title_to_id: BTreeMap<String, String> = candidates
        .iter()
        .map(|candidate| (candidate.title.clone(), candidate.id.clone()))
        .collect();
    let mut edges: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for candidate in candidates.iter() {
        let mut targets = BTreeSet::new();
        for internal in &candidate.internal_deps {
            let resolved = if let Some(name) = internal.strip_prefix("name:") {
                title_to_id.get(name)
            } else {
                directory_to_id.get(internal)
            };
            if let Some(id) = resolved
                && *id != candidate.id
            {
                targets.insert(id.clone());
            }
        }
        edges.insert(candidate.id.clone(), targets);
    }
    let mut closures: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for candidate in candidates.iter() {
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut queue: VecDeque<String> = edges
            .get(&candidate.id)
            .map(|targets| targets.iter().cloned().collect())
            .unwrap_or_default();
        while let Some(id) = queue.pop_front() {
            if !seen.insert(id.clone()) {
                continue;
            }
            if let Some(next) = edges.get(&id) {
                for target in next {
                    if !seen.contains(target) {
                        queue.push_back(target.clone());
                    }
                }
            }
        }
        seen.remove(&candidate.id);
        closures.insert(candidate.id.clone(), seen.into_iter().collect());
    }
    for candidate in candidates.iter_mut() {
        candidate.internal_deps = edges
            .get(&candidate.id)
            .map(|targets| targets.iter().cloned().collect())
            .unwrap_or_default();
        candidate.closure = closures.remove(&candidate.id).unwrap_or_default();
    }
}

#[cfg(test)]
mod tests {
    use super::scan;
    use std::fs;
    use std::path::Path;

    fn write(root: &Path, relative: &str, text: &str) {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("parent");
        }
        fs::write(path, text).expect("write");
    }

    fn fixture(root: &Path) {
        write(
            root,
            "Cargo.toml",
            "[package]\nname = \"rootcrate\"\ndescription = \"root\"\n\n[workspace]\nmembers = [\"crates/*\"]\nexclude = [\"crates/skipped\"]\n",
        );
        write(root, "Cargo.lock", "# lock\n");
        write(root, "src/lib.rs", "pub fn root() {}\n#[test]\nfn t() {}\n");
        write(
            root,
            "crates/alpha/Cargo.toml",
            "[package]\nname = \"alpha\"\ndescription = \"alpha crate\"\n\n[dependencies]\nbeta = { path = \"../beta\" }\nserde = \"1\"\nserde_json = { version = \"1\", features = [\"preserve_order\"] }\n",
        );
        write(root, "crates/alpha/src/lib.rs", "pub fn alpha() {}\n");
        write(
            root,
            "crates/beta/Cargo.toml",
            "[package]\nname = \"beta\"\n\n[dependencies]\n",
        );
        write(root, "crates/beta/src/lib.rs", "pub fn beta() {}\n");
        write(
            root,
            "crates/skipped/Cargo.toml",
            "[package]\nname = \"skipped\"\n",
        );
        write(
            root,
            "package.json",
            "{\"name\": \"web\", \"workspaces\": [\"packages/*\"], \"dependencies\": {\"react\": \"^19\"}}\n",
        );
        write(
            root,
            "packages/ui/package.json",
            "{\"name\": \"@demo/ui\", \"main\": \"src/index.ts\", \"dependencies\": {\"@demo/core\": \"workspace:*\"}}\n",
        );
        write(
            root,
            "packages/ui/src/index.ts",
            "export function button(): void {}\n",
        );
        write(
            root,
            "packages/core/package.json",
            "{\"name\": \"@demo/core\"}\n",
        );
        write(
            root,
            "packages/core/src/index.ts",
            "export const core = 1;\n",
        );
        write(
            root,
            "pyproject.toml",
            "[project]\nname = \"pytool\"\ndescription = \"python tool\"\ndependencies = [\"requests>=2\"]\nrequires-python = \">=3.11\"\n",
        );
        write(root, "src/pytool/__init__.py", "def main():\n    pass\n");
        write(
            root,
            "src/pytool/__main__.py",
            "from . import main\nmain()\n",
        );
        write(root, "README.md", "# Demo monorepo\n");
        write(root, "docs/guide.md", "# Guide\n");
        write(root, "rfcs/0001-arch.md", "# RFC\n");
        write(root, "docs/guide-copy.md", "# Guide\n");
        write(
            root,
            "LICENSE",
            "MIT License\n\nPermission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the \"Software\"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:\n\nThe above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.\n",
        );
        write(
            root,
            "crates/alpha/LICENSE",
            "Apache License\nVersion 2.0, January 2004\n",
        );
        write(root, ".github/workflows/ci.yml", "on: push\n");
        write(root, "target/debug/junk.rs", "fn junk() {}\n");
        write(root, "node_modules/dep/index.js", "module.exports = 1;\n");
        write(root, ".env", "SECRET=1\n");
    }

    #[test]
    fn detects_rust_javascript_python_docs_licences_and_ci() {
        let temp = tempfile::TempDir::new().expect("temp");
        fixture(temp.path());
        let result = scan(temp.path(), "demo", "abc", "main", "2026-12-03T00:00:00Z");
        let ids: Vec<&str> = result.candidates.iter().map(|c| c.id.as_str()).collect();
        assert!(ids.contains(&"crate-rootcrate"), "{ids:?}");
        assert!(ids.contains(&"crate-alpha"), "{ids:?}");
        assert!(ids.contains(&"crate-beta"), "{ids:?}");
        assert!(
            !ids.contains(&"crate-skipped"),
            "workspace exclude honoured"
        );
        assert!(ids.iter().any(|id| id.starts_with("package-")), "{ids:?}");
        assert!(ids.contains(&"package-demo-ui"), "{ids:?}");
        assert!(ids.contains(&"package-demo-core"), "{ids:?}");
        assert!(ids.iter().any(|id| id.starts_with("module-")), "{ids:?}");

        let alpha = result
            .candidates
            .iter()
            .find(|c| c.id == "crate-alpha")
            .expect("alpha");
        assert_eq!(alpha.closure, vec!["crate-beta".to_string()]);
        assert_eq!(alpha.licence.spdx.as_deref(), Some("Apache-2.0"));
        let root = result
            .candidates
            .iter()
            .find(|c| c.id == "crate-rootcrate")
            .expect("root");
        assert_eq!(root.licence.spdx.as_deref(), Some("MIT"));
        assert!(root.bytes > 0);
        assert!(root.tests >= 1);

        let ui = result
            .candidates
            .iter()
            .find(|c| c.id == "package-demo-ui")
            .expect("ui");
        assert_eq!(ui.language, "typescript");
        assert_eq!(ui.closure, vec!["package-demo-core".to_string()]);
        assert!(ui.entry.is_some());

        let module = result
            .candidates
            .iter()
            .find(|c| c.kind == "module")
            .expect("module");
        assert_eq!(module.language, "python");
        assert!(module.entry.is_some());

        // Docs are deduped by content and reference material is marked.
        let docs: Vec<&str> = result.docs.iter().map(|doc| doc.path.as_str()).collect();
        assert!(docs.contains(&"README.md"), "{docs:?}");
        assert!(docs.contains(&"rfcs/0001-arch.md"), "{docs:?}");
        assert!(
            !(docs.contains(&"docs/guide.md") && docs.contains(&"docs/guide-copy.md")),
            "one content hash is kept once: {docs:?}"
        );
        assert!(result.docs.iter().any(|doc| doc.reference));

        assert!(
            result
                .ci
                .iter()
                .any(|file| file.path == ".github/workflows/ci.yml")
        );
        assert!(
            result
                .candidates
                .iter()
                .all(|candidate| !candidate.payload.iter().any(|file| {
                    file.path.starts_with("target/") || file.path.starts_with("node_modules/")
                })),
            "excluded directories are never payload"
        );
    }
}
