//! A synthetic library root built from the committed parity fixture.
//!
//! CI does not carry the 136 GiB old checkout, so the semantic-replay (G2) and report (G5) gates
//! build a root whose 322 entries are the **old engine's own projections** (captured into
//! `tests/fixtures/search_parity.json` by `tools/b1_reference_dump.py`) and whose generated files
//! satisfy the loader's validation. The real-data run is the same test with
//! `CODEDON_LIBRARY_ROOT` set; it additionally compares payload digests, which cannot be
//! reconstructed from the projection alone.

// Each integration-test file uses a different subset of these helpers.
#![allow(dead_code)]

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

/// The fixture document (the old Python ranker's output).
pub fn fixture() -> Value {
    serde_json::from_str(include_str!("../fixtures/search_parity.json")).expect("parity fixture")
}

/// The real checkout when available. `CODEDON_PARITY_SYNTHETIC=1` forces the synthetic root (the
/// CI approximation; used to prove the gate runs without the old checkout).
pub fn real_root() -> Option<PathBuf> {
    if std::env::var("CODEDON_PARITY_SYNTHETIC").as_deref() == Ok("1") {
        return None;
    }
    if let Ok(value) = std::env::var("CODEDON_LIBRARY_ROOT") {
        let path = PathBuf::from(value);
        if path.join("catalog/catalog.json").is_file() {
            return Some(path);
        }
    }
    let candidate = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("..")
        .join("scraplibrary");
    candidate
        .join("catalog/catalog.json")
        .is_file()
        .then_some(candidate)
}

/// Build the synthetic root. Returns the temp dir plus whether it is synthetic.
pub fn root() -> (tempfile::TempDir, bool) {
    if real_root().is_some() {
        // A temp dir is still returned so callers have one type; it is empty.
        let temp = tempfile::TempDir::new().expect("temp");
        return (temp, false);
    }
    let temp = tempfile::TempDir::new().expect("temp");
    build(temp.path());
    (temp, true)
}

/// Build the synthetic tree at `root` (also used by tests that need the fixture only).
pub fn build(root: &Path) {
    let document = fixture();
    let records = document["records"].as_array().expect("records");
    let mut entries = Vec::with_capacity(records.len());
    let mut formats_rows = String::new();
    let mut quality = serde_json::Map::new();
    let mut gaps = serde_json::Map::new();
    let mut buildability = serde_json::Map::new();
    let mut repos: std::collections::BTreeMap<String, (String, u64)> =
        std::collections::BTreeMap::new();
    let mut noassertion: Vec<(String, String)> = Vec::new();
    let mut licence_counts: std::collections::BTreeMap<String, u64> =
        std::collections::BTreeMap::new();

    for (index, record) in records.iter().enumerate() {
        let id = record["id"].as_str().unwrap();
        let kind = record["kind"].as_str().unwrap();
        let license = record["license"].as_str().unwrap_or("MIT OR Apache-2.0");
        let file_count = record["file_count"].as_u64().unwrap_or(0);
        let bytes = record["bytes"].as_u64().unwrap_or(0);
        let scrap_path = format!("scraps/{kind}/{id}");
        std::fs::create_dir_all(root.join(&scrap_path)).expect("scrap dir");
        std::fs::write(root.join(&scrap_path).join("SCRAP.md"), format!("# {id}\n"))
            .expect("scrap md");
        // Payload records whose sizes sum exactly to the recorded bytes; the loader validates the
        // shape and the sum, not the bytes (verify is the explicit action and is not part of G2).
        let mut files = Vec::new();
        let mut remaining = bytes;
        let per = bytes.checked_div(file_count).unwrap_or(0);
        for file_index in 0..file_count {
            let size = if file_index + 1 == file_count {
                remaining
            } else {
                per.min(remaining)
            };
            remaining -= size;
            files.push(json!({
                "path": format!("payload\\\\file-{file_index}.rs"),
                "sha256": "0".repeat(64),
                "bytes": size,
            }));
        }
        let evidence = if license == "NOASSERTION" {
            json!({"scope": "none", "files": [], "payload_licence_files": []})
        } else {
            let mut files = vec![json!({
                "path": "LICENSE-MIT",
                "sha256": "1".repeat(64),
                "spdx": "MIT"
            })];
            if license.contains("Apache-2.0") {
                files.push(json!({
                    "path": "LICENSE-APACHE",
                    "sha256": "2".repeat(64),
                    "spdx": "Apache-2.0"
                }));
            }
            json!({"scope": "repo-root", "files": files, "payload_licence_files": []})
        };
        let note = if license == "NOASSERTION" {
            // The six real notes, verbatim (the report gate asserts them).
            Some(noassertion_note(id))
        } else {
            None
        };
        if let Some(note) = note.clone() {
            noassertion.push((id.to_string(), note));
        }
        *licence_counts.entry(license.to_string()).or_insert(0) += 1;
        let repo = record["source"]["repo"].as_str().unwrap_or("unknown");
        let commit = record["source"]["commit"].as_str().unwrap_or("");
        let counter = repos
            .entry(repo.to_string())
            .or_insert((commit.to_string(), 0));
        counter.1 += 1;
        if kind == "crate" {
            formats_rows.push_str(&format!(
                "| `{}` | {} | .demo | read | 0 | {} | {} |\n",
                id,
                record["category"].as_str().unwrap_or("misc"),
                record["lines"].as_u64().unwrap_or(0),
                record["build"]["status"].as_str().unwrap_or("n/a")
            ));
            quality.insert(
                id.to_string(),
                json!({"lines": record["lines"].as_u64().unwrap_or(0), "unsafe": 0,
                       "panic_family": 0, "doc_coverage": 0.0, "tests": record["tests"], "risk_score": 0.0}),
            );
            gaps.insert(
                id.to_string(),
                json!({"format": ".demo", "hits": [], "counts": {"total": 0}}),
            );
            buildability.insert(
                id.to_string(),
                json!({"status": record["build"]["status"], "checked_at": record["build"]["checked_at"], "rc": 0}),
            );
        }
        let mut entry = json!({
            "id": id,
            "kind": kind,
            "category": record["category"],
            "title": record["title"],
            "summary": record["summary"],
            "tags": record["tags"],
            "highlight": record["highlight"],
            "language": record["language"],
            "entry": record["entry"],
            "package": record["package"],
            "dir": record["dir"],
            "closure": record["closure"],
            "deps": record["deps"],
            "license": license,
            "license_evidence": evidence,
            "notes": record["notes"],
            "lines": record["lines"].as_u64().unwrap_or(0),
            "tests": record["tests"].as_u64().unwrap_or(0),
            "file_count": file_count,
            "bytes": bytes,
            "scrap_path": scrap_path,
            "source": record["source"],
            "files": files,
            "build": record["build"]["status"],
        });
        if let Some(note) = note {
            entry["license_note"] = Value::String(note);
        }
        entries.push(entry);
        let _ = index;
    }
    let total_files: u64 = entries
        .iter()
        .map(|entry| entry["file_count"].as_u64().unwrap_or(0))
        .sum();
    let total_bytes: u64 = entries
        .iter()
        .map(|entry| entry["bytes"].as_u64().unwrap_or(0))
        .sum();
    let mut by_kind = serde_json::Map::new();
    for kind in ["crate", "part", "doc"] {
        let scraps = entries.iter().filter(|entry| entry["kind"] == kind).count() as u64;
        let bucket = json!({"scraps": scraps, "files": 0, "bytes": 0});
        by_kind.insert(kind.to_string(), bucket);
    }
    let catalog = json!({
        "library": "scraplibrary",
        "version": 2,
        "generated_at": "2026-11-28T09:58:53+00:00",
        "source_commits": repos.iter().map(|(repo, (commit, _))| (repo.clone(), json!(commit))).collect::<serde_json::Map<String, Value>>(),
        "stats": {
            "scraps": entries.len(),
            "files": total_files,
            "bytes": total_bytes,
            "by_kind": by_kind,
            "by_category": {},
            "repos": repos.len(),
            "lines": 0,
            "tests": 0,
            "licenses": licence_counts,
        },
        "entries": entries,
        "buildability": buildability,
    });
    write(
        root,
        "catalog/catalog.json",
        &serde_json::to_string_pretty(&catalog).unwrap(),
    );
    write(
        root,
        "catalog/buildability.json",
        &serde_json::to_string(&buildability).unwrap(),
    );
    write(
        root,
        "catalog/quality.json",
        &json!({"crates": quality}).to_string(),
    );
    write(
        root,
        "catalog/format-gaps.json",
        &json!({"crates": gaps}).to_string(),
    );
    let mut formats = String::from(
        "| crate | group | formats | access | apps | lines | build |\n| --- | --- | --- | --- | --- | --- | --- |\n",
    );
    formats.push_str(&formats_rows);
    write(root, "catalog/formats.md", &formats);
    // Phase B1b: real usage/examples for the first record and the seven extras indexes. The
    // dictionaries are small but shaped exactly like the old generator's files.
    let first_id = records[0]["id"].as_str().unwrap_or("craft-aaf");
    let mut usage = serde_json::Map::new();
    usage.insert(
        first_id.to_string(),
        json!({
            "apps": ["filmcraft", "soundcraft"],
            "count": 2,
            "sites": [
                {"app": "filmcraft", "file": "crates/interchange/src/aaf.rs", "line": 66,
                 "snippet": "let doc = comp::from_project(project, sequence, &name)?;"},
                {"app": "soundcraft", "file": "crates/audio/interchange.rs", "line": 118,
                 "snippet": "let parsed = craft_aaf::aaf::read(&bytes)?;"}
            ]
        }),
    );
    write(
        root,
        "catalog/usage.json",
        &Value::Object(usage).to_string(),
    );
    let mut examples = serde_json::Map::new();
    examples.insert(
        first_id.to_string(),
        json!([
            {"file": "aaf/README.md", "code": "use craft_aaf::aaf;\n\nlet parsed = aaf::read(&bytes)?;", "origin": "README"}
        ]),
    );
    write(
        root,
        "catalog/examples.json",
        &Value::Object(examples).to_string(),
    );
    write(
        root,
        "catalog/wiki.json",
        &json!({
            "has_license": false,
            "pages": [
                {"path": "apps/vectorcraft/open-a-document.md", "app": "vectorcraft",
                 "title": "Open a document", "description": "Open, place and import a file."},
                {"path": "apps/wordcraft/ai-agents.md", "app": "wordcraft",
                 "title": "AI agents", "description": "Let an AI assistant write documents."}
            ]
        })
        .to_string(),
    );
    write(
        root,
        "catalog/workflows.json",
        &json!({
            "has_license": false,
            "workflows": [
                {"file": "gate.yml", "name": "Gate", "triggers": ["workflow_call"],
                 "jobs": 6, "inputs": 49, "lines": 873}
            ]
        })
        .to_string(),
    );
    write(
        root,
        "catalog/corpora.json",
        &json!([{
            "repo": "photocraft-corpus", "files": 419, "bytes": 52970485,
            "licences": ["LICENSE-APACHE", "LICENSE-MIT"], "sha256sums": true, "licenses_tsv": false
        }])
        .to_string(),
    );
    write(
        root,
        "catalog/tools.json",
        &json!({
            "total": 2,
            "toolsets": [{"title": "Essentials", "id": "core", "count": 2, "tools": [
                {"id": "core_target_open", "title": "Open"},
                {"id": "core_target_close", "title": "Close"}
            ]}]
        })
        .to_string(),
    );
    write(
        root,
        "catalog/dependencies.json",
        &json!({
            "resolved": 1,
            "deps": [{"dep": "thiserror", "version": "2", "licence": "MIT OR Apache-2.0",
                      "used_by_crates": 108, "flags": ""}]
        })
        .to_string(),
    );
    write(
        root,
        "catalog/app-docs.json",
        &json!([{"app": "photocraft", "pages": 1,
                 "doc_list": [["Architecture overview", "docs/architecture.md"]]}])
        .to_string(),
    );
    write(
        root,
        "catalog/languages.json",
        &json!({"locales": 1, "tsv_files": 2, "lines": 100,
                "per_locale": {"de": {"files": 2, "lines": 100}}})
        .to_string(),
    );
    write(
        root,
        "catalog/api-signatures.json",
        r#"{"crates":{},"types":{}}"#,
    );
    write(root, "catalog/api.json", r#"{"total":0,"crates":{}}"#);
    // 174 claims, mirroring the ledger's shape.
    let mut claims = String::from(
        "# Claims ledger\n\nGenerated: 2026-12-02T10:24:45+00:00\n\n| id | claim | status | evidence |\n| --- | --- | --- | --- |\n",
    );
    for index in 0..174 {
        claims.push_str(&format!(
            "| `claim-{index}` | Recorded claim {index}. | pass | synthetic fixture row {index} |\n"
        ));
    }
    write(root, "docs/claims.md", &claims);
    write(
        root,
        "docs/frictions.md",
        "| crate / area | friction | found by |\n| --- | --- | --- |\n",
    );
    // Attribution: one row per repo, plus the six NOASSERTION bullets with their real notes.
    let mut attribution = String::from(
        "| Repository | Commit | Scraps | Recorded licence(s) |\n| --- | --- | --- | --- |\n",
    );
    for (repo, (commit, count)) in &repos {
        attribution.push_str(&format!(
            "| [`storytold/{repo}`](https://example.invalid) | `{commit}` | {count} | MIT OR Apache-2.0; NOASSERTION |\n"
        ));
    }
    attribution.push_str("\n## Records with no licence evidence\n\n");
    for (id, note) in &noassertion {
        let repo = records
            .iter()
            .find(|record| record["id"].as_str() == Some(id.as_str()))
            .and_then(|record| record["source"]["repo"].as_str())
            .unwrap_or("unknown");
        attribution.push_str(&format!("- `{id}` (`storytold/{repo}`) — {note}\n"));
    }
    write(root, "ATTRIBUTION.md", &attribution);
    write(
        root,
        "manifest.json",
        r#"{"library":"scraplibrary","version":2,"source_root":"../repos"}"#,
    );
    write(root, "LICENSES/MIT.txt", "MIT License\n");
    write(root, "NOTICE", "synthetic B1 fixture\n");
    std::fs::create_dir_all(root.join("bundles")).expect("bundles");
    for (index, name) in [
        "agent-automation",
        "cad-toolkit",
        "document-conversion",
        "media-pipeline",
        "pdf-toolkit",
        "photo-editor-core",
    ]
    .iter()
    .enumerate()
    {
        write(
            root,
            &format!("bundles/{name}.json"),
            &json!({"id": name, "title": format!("Bundle {index}"), "description": "", "picks": [], "notes": []})
                .to_string(),
        );
    }
}

fn noassertion_note(id: &str) -> String {
    match id {
        "woff2-subset" => "upstream repository has no root licence file; its only COPYING/LICENCE files are third-party (crates/harfbuzz-subset-sys/harfbuzz/COPYING, tests/data/ubuntu/LICENCE.txt); not cleared for reuse",
        "claude-cli-call-ledger" | "issue-urgency-score" | "pr-triage-truth-table" => "upstream repository has no root licence file (its Cargo.toml declares license = \"MIT\" but no licence text ships); not cleared for reuse",
        _ => "upstream repository has no root licence file; not cleared for reuse",
    }
    .to_string()
}

fn write(root: &Path, relative: &str, text: &str) {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("parent");
    }
    std::fs::write(path, text).expect("write fixture");
}
