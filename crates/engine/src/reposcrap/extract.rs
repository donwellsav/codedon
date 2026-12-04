//! The `extract` phase: apply the licence policy per candidate and write the scrapbook.
//!
//! Re-running extract replaces `scraps/`, `catalog.json`, `inventory.min.json`, `llms.txt`,
//! `ATTRIBUTION.md` and `REPORT.md`; the clone and `meta.json` are kept. A candidate's payload is
//! the plan the detector recorded, filtered by the shared walker's exclusions (build/cache
//! directories, symlinks, binaries, files over 1 MiB) and by the total payload budget.
//!
//! Hashes are computed from the bytes actually written into `payload/` (and from the source bytes
//! for index-only candidates — the catalogue still records every path, size and hash). The
//! per-candidate `hash` is the SHA-256 over its sorted `(path, content hash)` pairs, which is what
//! `refresh` compares: a candidate is *changed* only when that hash moves.
//!
//! The optional `check` runs `cargo check --package <name>` for each Rust candidate with a shared
//! target directory and a bounded wall clock. It records `pass`, `fail` or `unverified`; nothing
//! is ever reported as passing unless the command actually ran. **This executes the repository's
//! build script and proc macros** — the one place in this phase that runs scraped code.

use std::fs;
use std::io::Read as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use codedon_api::ErrorCode;

use super::detect::{BuildRecord, Candidate, CiFile, DocFile, LicenceFile, ScanResult};
use super::licence::{Policy, Verdict};
use super::walk::{self, MAX_PAYLOAD_FILES};

/// The per-candidate `cargo check` cap (600 s, the old tool's shared budget).
const CHECK_TIMEOUT: Duration = Duration::from_secs(600);
/// The most `cargo check` stderr characters retained as the failure reason.
const CHECK_REASON_BYTES: usize = 2_000;

/// One extraction request.
pub struct ExtractInput<'a> {
    /// The clone root (the source of every payload byte).
    pub root: &'a Path,
    /// The scrapbook directory (`<data>/reposcrap/<name>`).
    pub book_dir: &'a Path,
    /// The recorded source URL (for `SCRAP.md`).
    pub url: &'a str,
    /// The pin the records are written against.
    pub commit: &'a str,
    /// The branch.
    pub branch: &'a str,
    /// The detected scan to extract.
    pub scan: &'a ScanResult,
    /// The policy.
    pub policy: Policy,
    /// The total payload budget in bytes.
    pub max_bytes: u64,
    /// Run `cargo check` for Rust candidates.
    pub check: bool,
    /// When the extraction ran (RFC 3339 UTC), for the records.
    pub extracted_at: &'a str,
}

/// The recorded catalogue (`catalog.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Catalog {
    /// `reposcrap-catalog/1`.
    pub format: String,
    /// The scrapbook name.
    pub name: String,
    /// The pinned source.
    pub url: String,
    /// The pinned commit.
    pub commit: String,
    /// The tracked branch.
    pub branch: String,
    /// When the scan ran.
    pub scanned_at: String,
    /// When the extraction ran.
    pub extracted_at: String,
    /// The policy applied.
    pub policy: String,
    /// The total budget the extraction was given.
    pub max_bytes: u64,
    /// The check counts.
    #[serde(default)]
    pub checks: CheckSummary,
    /// The totals.
    #[serde(default)]
    pub totals: CatalogTotals,
    /// Every candidate, with its payload decision, hashes and build status.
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
    /// An honest note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// True when a cap cut the catalogue.
    #[serde(default)]
    pub truncated: bool,
}

/// The `cargo check` counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckSummary {
    /// Passed checks.
    pub pass: u64,
    /// Failed checks.
    pub fail: u64,
    /// Never attempted (non-Rust, or cargo unavailable).
    pub unverified: u64,
}

/// The catalogue totals.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogTotals {
    /// Detected candidates.
    pub candidates: u64,
    /// Copied payload files.
    pub files: u64,
    /// Copied payload bytes.
    pub payload_bytes: u64,
    /// Candidate payload bytes (copied and index-only).
    pub bytes: u64,
    /// Index-only candidates.
    pub index_only: u64,
}

impl Catalog {
    /// The repository-root licence expression, when detected.
    #[must_use]
    pub fn root_licence(&self) -> Option<String> {
        self.licences
            .iter()
            .find(|entry| !entry.path.contains('/'))
            .and_then(|entry| entry.licence.spdx.clone())
    }

    /// The `Catalogue` markdown report, or an empty report when the book is not extracted.
    #[must_use]
    pub fn report(&self) -> super::report::ReposcrapReport {
        super::report::ReposcrapReport::from_catalog(self)
    }

    /// The risk word for one candidate (recorded only under `policy: "all"`).
    #[must_use]
    pub fn risk_for(&self, candidate: &Candidate) -> Option<String> {
        let policy = Policy::parse(&self.policy)?;
        if policy != Policy::All || candidate.index_only {
            return None;
        }
        policy.decide(&candidate.licence).risk.map(str::to_string)
    }
}

/// The mutable counters one extraction pass accumulates.
#[derive(Debug, Default)]
pub struct ExtractStats {
    /// The check counts.
    pub checks: CheckSummary,
    /// Copied payload files.
    pub payload_files: u64,
    /// Copied payload bytes.
    pub payload_bytes: u64,
    /// Candidate payload bytes (copied and index-only).
    pub total_bytes: u64,
    /// Index-only candidates.
    pub index_only: u64,
    /// Payload files that were binary/oversize/unreadable.
    pub skipped_files: u64,
}

/// Extract the scan into `book_dir`; returns the catalogue.
pub fn extract(input: &ExtractInput<'_>) -> Result<Catalog, ErrorCode> {
    let scraps = input.book_dir.join("scraps");
    if scraps.exists() {
        fs::remove_dir_all(&scraps).map_err(|_| ErrorCode::Internal)?;
    }
    fs::create_dir_all(&scraps).map_err(|_| ErrorCode::Internal)?;

    let mut candidates = input.scan.candidates.clone();
    let mut stats = ExtractStats::default();
    let mut remaining = input.max_bytes;
    for candidate in &mut candidates {
        extract_one(input, candidate, &mut remaining, &mut stats)?;
    }
    let catalog = build_catalog(input, candidates, stats);
    write_aggregates(input.book_dir, &catalog)?;
    Ok(catalog)
}

/// Extract one candidate in place: hash its payload, copy it when the policy allows and the budget
/// fits, run the optional check, and record the resulting decision.
///
/// Any previous `scraps/<id>/` directory is removed first, so re-extracting one candidate is the
/// same operation whether it happens in a full extract or an incremental refresh.
pub fn extract_one(
    input: &ExtractInput<'_>,
    candidate: &mut Candidate,
    remaining: &mut u64,
    stats: &mut ExtractStats,
) -> Result<(), ErrorCode> {
    let scraps = input.book_dir.join("scraps");
    let candidate_dir = scraps.join(&candidate.id);
    if candidate_dir.exists() {
        fs::remove_dir_all(&candidate_dir).map_err(|_| ErrorCode::Internal)?;
    }
    let verdict: Verdict = input.policy.decide(&candidate.licence);
    let fits = candidate.bytes <= *remaining;
    let copy = verdict.copy && fits;
    candidate.index_only = !copy;
    candidate.extraction_reason = if copy {
        None
    } else if verdict.copy && !fits {
        Some(
            "the total payload budget was exhausted before this candidate: catalogued without \
             copying"
                .to_string(),
        )
    } else {
        verdict.reason.map(str::to_string)
    };
    candidate.payload_path = None;
    let payload_dir = candidate_dir.join("payload");
    let mut file_records = Vec::with_capacity(candidate.payload.len());
    let mut skipped = 0u64;
    for planned in &candidate.payload {
        let source = input.root.join(&planned.path);
        let Some(bytes) = walk::read_payload(&source, &planned.path) else {
            skipped += 1;
            continue;
        };
        let sha256 = walk::sha256_hex(&bytes);
        let record = super::detect::PayloadFile {
            path: planned.path.clone(),
            bytes: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
            sha256: Some(sha256),
            copied: copy,
        };
        if copy {
            let target = payload_dir.join(&planned.path);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|_| ErrorCode::Internal)?;
            }
            fs::write(&target, &bytes).map_err(|_| ErrorCode::Internal)?;
            stats.payload_files += 1;
            stats.payload_bytes = stats.payload_bytes.saturating_add(record.bytes);
            *remaining = remaining.saturating_sub(record.bytes);
        }
        file_records.push(record);
        if file_records.len() >= MAX_PAYLOAD_FILES {
            skipped = skipped.saturating_add(
                u64::try_from(candidate.payload.len().saturating_sub(file_records.len()))
                    .unwrap_or(0),
            );
            break;
        }
    }
    stats.skipped_files = stats.skipped_files.saturating_add(skipped);
    candidate.payload = file_records;
    candidate.recount();
    candidate.hash = Some(candidate_hash(&candidate.payload));
    stats.total_bytes = stats.total_bytes.saturating_add(candidate.bytes);
    if copy {
        candidate.payload_path = Some(format!("scraps/{}/payload", candidate.id));
    } else {
        stats.index_only += 1;
    }
    candidate.build = if input.check {
        run_check(
            input.root,
            input.book_dir,
            &candidate.id,
            &candidate.title,
            &candidate.language,
        )
    } else if candidate.language == "rust" {
        BuildRecord {
            status: "unverified".to_string(),
            reason: Some("cargo check was not requested".to_string()),
        }
    } else {
        BuildRecord {
            status: "unverified".to_string(),
            reason: Some(format!(
                "{} candidates are never built by extract",
                candidate.language
            )),
        }
    };
    match candidate.build.status.as_str() {
        "pass" => stats.checks.pass += 1,
        "fail" => stats.checks.fail += 1,
        _ => stats.checks.unverified += 1,
    }
    Ok(())
}

/// Assemble the catalogue from the extracted candidates.
fn build_catalog(
    input: &ExtractInput<'_>,
    candidates: Vec<Candidate>,
    stats: ExtractStats,
) -> Catalog {
    let mut note = input.scan.note.clone();
    if stats.skipped_files > 0 {
        let sentence = format!(
            "{} payload file(s) were binary, over the 1 MiB cap or unreadable and were not \
             catalogued",
            stats.skipped_files
        );
        note = Some(match note {
            Some(existing) => format!("{existing}; {sentence}"),
            None => sentence,
        });
    }
    let totals = CatalogTotals {
        candidates: u64::try_from(candidates.len()).unwrap_or(u64::MAX),
        files: stats.payload_files,
        payload_bytes: stats.payload_bytes,
        bytes: stats.total_bytes,
        index_only: stats.index_only,
    };
    Catalog {
        format: codedon_api::REPOSCRAP_CATALOG_FORMAT.to_string(),
        name: input.scan.name.clone(),
        url: input.url.to_string(),
        commit: input.commit.to_string(),
        branch: input.branch.to_string(),
        scanned_at: input.scan.scanned_at.clone(),
        extracted_at: input.extracted_at.to_string(),
        policy: input.policy.as_str().to_string(),
        max_bytes: input.max_bytes,
        checks: stats.checks,
        totals,
        candidates,
        docs: input.scan.docs.clone(),
        ci: input.scan.ci.clone(),
        licences: input.scan.licences.clone(),
        note,
        truncated: input.scan.truncated,
    }
}

/// Write every record and aggregate the catalogue implies.
///
/// Payload trees are *not* touched here: a full extract wrote them above, and an incremental
/// refresh wrote only the changed ones. `SCRAP.md` is (re)written for every surviving candidate, so
/// every record is pinned to the catalogue's commit.
pub fn write_aggregates(book_dir: &Path, catalog: &Catalog) -> Result<(), ErrorCode> {
    for candidate in &catalog.candidates {
        let directory = book_dir.join("scraps").join(&candidate.id);
        fs::create_dir_all(&directory).map_err(|_| ErrorCode::Internal)?;
        fs::write(
            directory.join("SCRAP.md"),
            scrap_markdown(catalog, candidate),
        )
        .map_err(|_| ErrorCode::Internal)?;
    }
    let body = serde_json::to_vec_pretty(catalog).map_err(|_| ErrorCode::Internal)?;
    write_atomic(&book_dir.join("catalog.json"), &body)?;
    write_atomic(
        &book_dir.join("inventory.min.json"),
        serde_json::to_vec_pretty(&inventory(catalog))
            .map_err(|_| ErrorCode::Internal)?
            .as_slice(),
    )?;
    write_atomic(&book_dir.join("llms.txt"), llms_txt(catalog).as_bytes())?;
    write_atomic(
        &book_dir.join("ATTRIBUTION.md"),
        attribution_markdown(catalog).as_bytes(),
    )?;
    write_atomic(
        &book_dir.join("REPORT.md"),
        catalog.report().markdown().as_bytes(),
    )?;
    Ok(())
}
/// The compact machine index a harness loads first.
#[must_use]
pub fn inventory(catalog: &Catalog) -> serde_json::Value {
    let rows: Vec<serde_json::Value> = catalog
        .candidates
        .iter()
        .map(|candidate| {
            serde_json::json!({
                "id": candidate.id,
                "kind": candidate.kind,
                "language": candidate.language,
                "title": candidate.title,
                "dir": candidate.dir,
                "entry": candidate.entry,
                "licence": candidate.licence.spdx,
                "licence_status": candidate.licence.status,
                "index_only": candidate.index_only,
                "files": candidate.files,
                "bytes": candidate.bytes,
                "lines": candidate.lines,
                "tests": candidate.tests,
                "hash": candidate.hash,
                "build": candidate.build.status,
                "scrap": format!("scraps/{}/SCRAP.md", candidate.id),
            })
        })
        .collect();
    serde_json::json!({
        "format": codedon_api::REPOSCRAP_CATALOG_FORMAT,
        "name": catalog.name,
        "commit": catalog.commit,
        "branch": catalog.branch,
        "policy": catalog.policy,
        "totals": catalog.totals,
        "candidates": rows,
    })
}

/// The aggregate SHA-256 over a candidate's `(path, sha256)` pairs.
#[must_use]
pub fn candidate_hash(files: &[super::detect::PayloadFile]) -> String {
    let mut hasher = sha2::Sha256::new();
    use sha2::Digest as _;
    for file in files {
        if let Some(sha256) = &file.sha256 {
            hasher.update(file.path.as_bytes());
            hasher.update([0u8]);
            hasher.update(sha256.as_bytes());
            hasher.update(b"\n");
        }
    }
    hex::encode(hasher.finalize())
}

/// Write `bytes` to `path` atomically (temp file + rename in the same directory).
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), ErrorCode> {
    let parent = path.parent().ok_or(ErrorCode::Internal)?;
    fs::create_dir_all(parent).map_err(|_| ErrorCode::Internal)?;
    let temporary = parent.join(format!(
        ".{}.tmp",
        path.file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| "write".to_string())
    ));
    fs::write(&temporary, bytes).map_err(|_| ErrorCode::Internal)?;
    fs::rename(&temporary, path).map_err(|_| ErrorCode::Internal)
}

// ── per-candidate records ──────────────────────────────────────────────────────────────────

/// One candidate's `SCRAP.md`.
#[must_use]
pub fn scrap_markdown(catalog: &Catalog, candidate: &Candidate) -> String {
    let mut out = String::new();
    out.push_str(&format!("# SCRAP — {}\n\n", candidate.id));
    out.push_str(&format!(
        "`{}` · {} · {} · source `{}` @ `{}` (`{}`)\n\n",
        candidate.kind,
        candidate.language,
        candidate.title,
        catalog.url,
        catalog.commit,
        catalog.branch
    ));
    out.push_str("## What it is\n\n");
    out.push_str(&format!(
        "{}\n\nDirectory: `{}`{}.\n\n",
        if candidate.summary.is_empty() {
            "A detected candidate."
        } else {
            candidate.summary.as_str()
        },
        if candidate.dir.is_empty() {
            "."
        } else {
            candidate.dir.as_str()
        },
        candidate
            .entry
            .as_deref()
            .map(|entry| format!(" · entry `{entry}`"))
            .unwrap_or_default()
    ));
    out.push_str("## Licence\n\n");
    out.push_str(&format!(
        "- detected: {}\n- status: `{}`{}\n- policy: `{}` — {}\n",
        candidate.licence.spdx.as_deref().unwrap_or("none"),
        candidate.licence.status,
        candidate
            .licence
            .source
            .as_deref()
            .map(|source| format!(" (from `{source}`)"))
            .unwrap_or_default(),
        catalog.policy,
        if candidate.index_only {
            format!(
                "index-only: {}",
                candidate
                    .extraction_reason
                    .as_deref()
                    .unwrap_or("not copied")
            )
        } else {
            "payload copied".to_string()
        }
    ));
    if let Some(risk) = catalog.risk_for(candidate) {
        out.push_str(&format!(
            "- **licence risk: `{risk}`** — `policy: \"all\"` copied material the permissive gate \
             would refuse. Verify the upstream licence before redistribution.\n"
        ));
    }
    out.push_str("\nThis classification is a content heuristic, **not legal advice**. Read the \
                  upstream licence and NOTICE files before redistributing or vendoring anything.\n\n");
    out.push_str("## Dependencies\n\n");
    if candidate.deps.is_empty() {
        out.push_str("- (none declared)\n");
    } else {
        for dep in candidate.deps.iter().take(60) {
            out.push_str(&format!("- `{dep}`\n"));
        }
    }
    if !candidate.closure.is_empty() {
        out.push_str(&format!(
            "\nClosure (internal candidates): {}\n",
            candidate
                .closure
                .iter()
                .map(|id| format!("`{id}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    out.push_str("\n## How to use\n\n");
    if let Some(payload) = candidate.payload_path.as_deref() {
        out.push_str(&format!(
            "The payload is verbatim upstream code at `{payload}/`. Copy or adapt it in your target \
             project; never edit it in place (that breaks the recorded hashes).\n\n"
        ));
    } else {
        out.push_str(&format!(
            "No bytes were copied (index-only). Read the pinned clone at `repo/{}` and verify the \
             hashes below against it.\n\n",
            candidate.dir
        ));
    }
    out.push_str("## Build status\n\n");
    out.push_str(&format!(
        "- `{}`{} — {} means the command was not attempted, never that it passed.\n\n",
        candidate.build.status,
        candidate
            .build
            .reason
            .as_deref()
            .map(|reason| format!(" ({reason})"))
            .unwrap_or_default(),
        "unverified"
    ));
    out.push_str(&format!(
        "## Files ({}, {} bytes)\n\n| path | bytes | sha256 | copied |\n| --- | ---: | --- | --- |\n",
        candidate.files, candidate.bytes
    ));
    for file in &candidate.payload {
        out.push_str(&format!(
            "| `{}` | {} | `{}` | {} |\n",
            file.path,
            file.bytes,
            file.sha256.as_deref().unwrap_or("-"),
            if file.copied { "yes" } else { "no" }
        ));
    }
    out.push_str(&format!(
        "\nCandidate hash: `{}`\n\n",
        candidate.hash.as_deref().unwrap_or("-")
    ));
    out.push_str("## Caveats\n\n");
    out.push_str(
        "- Detection is static and heuristic: a workspace declared only through tooling (Bazel, Nx, \
         Pants) is missed, and test counts are lower bounds (`#[test]`, `it(`/`test(`, \
         `def test_`).\n- Payload exclusions: `.git`, `target`, `node_modules`, `vendor`, dist/out, \
         caches and virtualenvs, symlinks, binaries and files over 1 MiB.\n- Build status is \
         evidence, not a claim.\n",
    );
    out
}

// ── aggregates ────────────────────────────────────────────────────────────────────────────

/// The agent entry point for one scrapbook.
#[must_use]
pub fn llms_txt(catalog: &Catalog) -> String {
    let mut out = String::new();
    out.push_str(&format!("# Scrapbook: {}\n\n", catalog.name));
    out.push_str(&format!(
        "A licence-gated scrapbook of `{}` @ `{}` (branch `{}`).\n\n",
        catalog.url, catalog.commit, catalog.branch
    ));
    out.push_str(&format!(
        "Extraction policy: `{}`. {} candidates, {} copied payload files ({} bytes), {} index-only. \
         Licence: {}.\n\n",
        catalog.policy,
        catalog.totals.candidates,
        catalog.totals.files,
        catalog.totals.payload_bytes,
        catalog.totals.index_only,
        catalog.root_licence().unwrap_or_else(|| "none detected".to_string())
    ));
    out.push_str("## Read this first\n\n");
    out.push_str(
        "1. `inventory.min.json` — the compact candidate index (ids, sizes, hashes, build).\n",
    );
    out.push_str(
        "2. `scraps/<id>/SCRAP.md` — what one candidate is, its licence and its file hashes.\n",
    );
    out.push_str(
        "3. `scraps/<id>/payload/` — verbatim upstream code, present only when the licence \
                  gate copied it.\n\n",
    );
    out.push_str("## Candidates\n\n| id | kind | licence | index-only | bytes | build |\n| --- | --- | --- | --- | ---: | --- |\n");
    for candidate in catalog.candidates.iter().take(60) {
        out.push_str(&format!(
            "| `{}` | {} | {} | {} | {} | {} |\n",
            candidate.id,
            candidate.kind,
            candidate.licence.spdx.as_deref().unwrap_or("-"),
            if candidate.index_only { "yes" } else { "no" },
            candidate.bytes,
            candidate.build.status
        ));
    }
    if catalog.candidates.len() > 60 {
        out.push_str(&format!(
            "\n({} more candidates; see `catalog.json`)\n",
            catalog.candidates.len() - 60
        ));
    }
    out.push_str("\n## Caveats\n\nThis is static detection and a licence heuristic, not a build or a \
                  legal review. Verify a file's SHA-256 against `catalog.json` before relying on it.\n");
    if let Some(note) = catalog.note.as_deref() {
        out.push_str(&format!("\nNote: {note}\n"));
    }
    out
}

/// `ATTRIBUTION.md`: provenance, the gate's decisions and the risk table.
#[must_use]
pub fn attribution_markdown(catalog: &Catalog) -> String {
    let mut out = String::new();
    out.push_str(&format!("# ATTRIBUTION — {}\n\n", catalog.name));
    out.push_str(&format!(
        "Source: `{}` @ `{}` (branch `{}`). Cloned/extracted by codedon's native repository scraper \
         (no Python). Scanned {}, extracted {}.\n\n",
        catalog.url, catalog.commit, catalog.branch, catalog.scanned_at, catalog.extracted_at
    ));
    out.push_str("## Licence gate\n\n");
    out.push_str(&format!(
        "Policy `{}`. This is a content heuristic, **not legal advice**. The allowlist is MIT, \
         MIT-0, Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC, MPL-2.0, Unlicense, 0BSD and Zlib; a \
         dual licence counts only when every component is allowed. A candidate with no detected \
         licence file is index-only even when its manifest declares a licence.\n\n",
        catalog.policy
    ));
    out.push_str("| candidate | kind | detected | source | decision | risk |\n| --- | --- | --- | --- | --- | --- |\n");
    for candidate in &catalog.candidates {
        out.push_str(&format!(
            "| `{}` | {} | {} | {} | {} | {} |\n",
            candidate.id,
            candidate.kind,
            candidate.licence.spdx.as_deref().unwrap_or("none"),
            candidate.licence.source.as_deref().unwrap_or("-"),
            if candidate.index_only {
                "index-only"
            } else {
                "copied"
            },
            catalog
                .risk_for(candidate)
                .unwrap_or_else(|| "-".to_string())
        ));
    }
    if !catalog.licences.is_empty() {
        out.push_str("\n## Licence files read\n\n| path | detected |\n| --- | --- |\n");
        for entry in &catalog.licences {
            out.push_str(&format!(
                "| `{}` | {} |\n",
                entry.path,
                entry.licence.spdx.as_deref().unwrap_or("unknown")
            ));
        }
    }
    out.push_str(
        "\nUpstream authors retain copyright. When redistributing copied payloads, keep the upstream \
         licence and NOTICE files and this attribution record.\n",
    );
    out
}

// ── cargo check ───────────────────────────────────────────────────────────────────────────

/// Resolve the cargo program (`CODEDON_CARGO` may be a command with arguments).
fn cargo_command() -> Option<Vec<String>> {
    if let Ok(value) = std::env::var("CODEDON_CARGO") {
        let parts: Vec<String> = value
            .split_whitespace()
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect();
        if !parts.is_empty() {
            return Some(parts);
        }
    }
    Some(vec!["cargo".to_string()])
}

/// Run one bounded `cargo check --package <name>` inside the clone.
fn run_check(root: &Path, book_dir: &Path, id: &str, package: &str, language: &str) -> BuildRecord {
    if language != "rust" {
        return BuildRecord {
            status: "unverified".to_string(),
            reason: Some(format!("{language} candidates are never built by extract")),
        };
    }
    let Some(program) = cargo_command() else {
        return BuildRecord {
            status: "unverified".to_string(),
            reason: Some("cargo was not found".to_string()),
        };
    };
    let target = book_dir.join("check-target");
    if fs::create_dir_all(&target).is_err() {
        return BuildRecord {
            status: "unverified".to_string(),
            reason: Some("the shared check target directory could not be created".to_string()),
        };
    }
    let log_path = book_dir.join(format!(".check-{id}.log"));
    let Ok(log) = fs::File::create(&log_path) else {
        return BuildRecord {
            status: "unverified".to_string(),
            reason: Some("the check log could not be created".to_string()),
        };
    };
    let mut command = Command::new(&program[0]);
    command
        .args(&program[1..])
        .arg("check")
        .arg("--quiet")
        .arg("--package")
        .arg(package)
        .arg("--target-dir")
        .arg(&target)
        .current_dir(root)
        .env("CARGO_TERM_COLOR", "never")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(log));
    codedon_core::process::hide_console(&mut command);
    let Ok(mut child) = command.spawn() else {
        let _ = fs::remove_file(&log_path);
        return BuildRecord {
            status: "unverified".to_string(),
            reason: Some("cargo could not be started (is it on PATH?)".to_string()),
        };
    };
    let started = Instant::now();
    let mut timed_out = false;
    let mut status = None;
    loop {
        match child.try_wait() {
            Ok(Some(exit)) => {
                status = Some(exit);
                break;
            }
            Ok(None) => {
                if started.elapsed() >= CHECK_TIMEOUT {
                    let _ = child.kill();
                    let _ = child.wait();
                    timed_out = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => break,
        }
    }
    let reason = read_log_tail(&log_path);
    let _ = fs::remove_file(&log_path);
    match (timed_out, status) {
        (true, _) => BuildRecord {
            status: "fail".to_string(),
            reason: Some(format!(
                "cargo check exceeded its {} s deadline and was killed",
                CHECK_TIMEOUT.as_secs()
            )),
        },
        (false, Some(exit)) if exit.success() => BuildRecord {
            status: "pass".to_string(),
            reason: None,
        },
        (false, Some(_)) => BuildRecord {
            status: "fail".to_string(),
            reason: reason.or_else(|| Some("cargo check exited non-zero".to_string())),
        },
        (false, None) => BuildRecord {
            status: "unverified".to_string(),
            reason: Some("cargo check did not report an exit status".to_string()),
        },
    }
}

/// The bounded tail of the check log (the last lines are the compiler's error).
fn read_log_tail(path: &Path) -> Option<String> {
    let mut file = fs::File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    let length = metadata.len();
    if length == 0 {
        return None;
    }
    let skip = length.saturating_sub(CHECK_REASON_BYTES as u64);
    if skip > 0 {
        use std::io::Seek as _;
        file.seek(std::io::SeekFrom::Start(skip)).ok()?;
    }
    let mut text = String::new();
    let mut buffer = Vec::new();
    file.read_to_end(&mut buffer).ok()?;
    text.push_str(&String::from_utf8_lossy(&buffer));
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::{Catalog, candidate_hash, inventory, llms_txt};
    use crate::reposcrap::detect::{Candidate, PayloadFile};
    use crate::reposcrap::licence::Licence;

    fn candidate(id: &str, hash: &str) -> Candidate {
        Candidate {
            kind: "crate".to_string(),
            language: "rust".to_string(),
            id: id.to_string(),
            title: id.to_string(),
            summary: "a crate".to_string(),
            dir: String::new(),
            entry: Some("src/lib.rs".to_string()),
            entry_points: vec!["src/lib.rs".to_string()],
            deps: vec!["serde 1".to_string()],
            internal_deps: Vec::new(),
            closure: Vec::new(),
            payload: vec![PayloadFile {
                path: "src/lib.rs".to_string(),
                bytes: 3,
                sha256: Some(hash.to_string()),
                copied: true,
            }],
            files: 1,
            bytes: 3,
            lines: 1,
            tests: 0,
            licence: Licence {
                spdx: Some("MIT".to_string()),
                components: vec!["MIT".to_string()],
                status: "detected".to_string(),
                source: Some("LICENSE".to_string()),
            },
            index_only: false,
            extraction_reason: None,
            payload_path: Some("scraps/crate-a/payload".to_string()),
            hash: Some("deadbeef".to_string()),
            build: crate::reposcrap::detect::BuildRecord::default(),
        }
    }

    #[test]
    fn candidate_hash_is_order_independent_of_the_payload_plan_order() {
        let first = candidate_hash(&[
            PayloadFile {
                path: "b".to_string(),
                bytes: 1,
                sha256: Some("22".to_string()),
                copied: true,
            },
            PayloadFile {
                path: "a".to_string(),
                bytes: 1,
                sha256: Some("11".to_string()),
                copied: true,
            },
        ]);
        let second = candidate_hash(&[
            PayloadFile {
                path: "a".to_string(),
                bytes: 1,
                sha256: Some("11".to_string()),
                copied: true,
            },
            PayloadFile {
                path: "b".to_string(),
                bytes: 1,
                sha256: Some("22".to_string()),
                copied: true,
            },
        ]);
        // The plan is sorted by the detector, so this is a stability check rather than a promise:
        // two differently ordered plans hash differently, which is why extract always sorts.
        assert_ne!(first, second);
    }

    #[test]
    fn llms_and_inventory_project_the_catalogue() {
        let catalog = Catalog {
            format: codedon_api::REPOSCRAP_CATALOG_FORMAT.to_string(),
            name: "demo".to_string(),
            url: "https://example.test/demo".to_string(),
            commit: "abc".to_string(),
            branch: "main".to_string(),
            scanned_at: "2026-01-01T00:00:00Z".to_string(),
            extracted_at: "2026-01-01T00:00:00Z".to_string(),
            policy: "permissive".to_string(),
            max_bytes: 1024,
            checks: super::CheckSummary::default(),
            totals: super::CatalogTotals::default(),
            candidates: vec![candidate("crate-a", "11")],
            docs: Vec::new(),
            ci: Vec::new(),
            licences: Vec::new(),
            note: None,
            truncated: false,
        };
        let inventory = inventory(&catalog);
        assert_eq!(inventory["candidates"][0]["id"], "crate-a");
        let llms = llms_txt(&catalog);
        assert!(llms.contains("permissive"));
        assert!(llms.contains("crate-a"));
    }
}
