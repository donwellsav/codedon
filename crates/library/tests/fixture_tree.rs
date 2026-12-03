//! Synthetic library-root integration tests: the validation rules, the read paths, the write
//! gates and the tree-immutability proof, without depending on the 136 GiB old checkout.
//!
//! CI runs these on Windows and macOS; the real-tree parity gate (`tests/search_parity.rs`) is the
//! one that needs `CODEDON_LIBRARY_ROOT` or the sibling `scraplibrary`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use codedon_library::root::sha256_hex;
use codedon_library::{Library, LibraryError, SearchRequest, VerifyReport};

struct Fixture {
    dir: tempfile::TempDir,
}

impl Fixture {
    fn build() -> Self {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let root = dir.path();
        std::fs::create_dir_all(root.join("catalog")).expect("catalog dir");
        std::fs::create_dir_all(root.join("docs")).expect("docs dir");
        std::fs::create_dir_all(root.join("bundles")).expect("bundles dir");
        std::fs::create_dir_all(root.join("LICENSES")).expect("licences dir");
        std::fs::create_dir_all(root.join("scraps/crate/alpha-crate/payload")).expect("alpha");
        std::fs::create_dir_all(root.join("scraps/part/beta-part/payload")).expect("beta");
        std::fs::create_dir_all(root.join("scraps/doc/gamma-doc/payload")).expect("gamma");

        let mut files = Vec::new();
        write(
            root,
            "LICENSES/MIT.txt",
            "MIT License\n\nCopyright (c) demo\n",
        );
        write(
            root,
            "manifest.json",
            r#"{"library":"scraplibrary","version":2,"source_root":"../repos"}"#,
        );

        let alpha_payload = b"pub fn parse(input: &[u8]) -> usize { input.len() }\n".to_vec();
        let beta_payload = b"# A part that reads text\n".to_vec();
        let gamma_payload = b"# A doc entry\n".to_vec();
        write_bytes(
            root,
            "scraps/crate/alpha-crate/payload/lib.rs",
            &alpha_payload,
        );
        write_bytes(
            root,
            "scraps/crate/alpha-crate/payload/Cargo.toml",
            b"[package]\nname = \"alpha-crate\"\n",
        );
        write_bytes(
            root,
            "scraps/part/beta-part/payload/readme.md",
            &beta_payload,
        );
        write_bytes(root, "scraps/doc/gamma-doc/payload/doc.md", &gamma_payload);
        write(
            root,
            "scraps/crate/alpha-crate/SCRAP.md",
            "# alpha-crate\n\nA demo crate.\n",
        );
        write(root, "scraps/part/beta-part/SCRAP.md", "# beta-part\n");
        write(root, "scraps/doc/gamma-doc/SCRAP.md", "# gamma-doc\n");

        files.push(file_record("payload\\lib.rs", &alpha_payload));
        files.push(file_record(
            "payload\\Cargo.toml",
            b"[package]\nname = \"alpha-crate\"\n",
        ));
        let alpha = entry(
            "alpha-crate",
            "crate",
            "parsers",
            "Alpha parser",
            "MIT OR Apache-2.0",
            files,
            true,
        );
        let beta = entry(
            "beta-part",
            "part",
            "agents",
            "Beta part",
            "NOASSERTION",
            vec![file_record("payload\\readme.md", &beta_payload)],
            false,
        );
        let gamma = entry(
            "gamma-doc",
            "doc",
            "shipping",
            "Gamma doc",
            "MIT",
            vec![file_record("payload\\doc.md", &gamma_payload)],
            false,
        );
        let entries = vec![alpha, beta, gamma];
        let total_files: u64 = entries
            .iter()
            .map(|entry| entry["file_count"].as_u64().unwrap_or(0))
            .sum();
        let total_bytes: u64 = entries
            .iter()
            .map(|entry| entry["bytes"].as_u64().unwrap_or(0))
            .sum();
        let stats = serde_json::json!({
            "scraps": 3,
            "files": total_files,
            "bytes": total_bytes,
            "by_kind": {
                "crate": {"scraps": 1, "files": 2, "bytes": 0},
                "part": {"scraps": 1, "files": 1, "bytes": 0},
                "doc": {"scraps": 1, "files": 1, "bytes": 0}
            },
            "by_category": {},
            "repos": 1,
            "lines": 40,
            "tests": 2,
            "licenses": {"MIT OR Apache-2.0": 1, "NOASSERTION": 1, "MIT": 1}
        });
        let catalog = serde_json::json!({
            "library": "scraplibrary",
            "version": 2,
            "generated_at": "2026-11-28T09:58:53+00:00",
            "source_commits": {"demo-repo": "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef"},
            "stats": stats,
            "entries": entries,
            "buildability": {}
        });
        write(
            root,
            "catalog/catalog.json",
            &serde_json::to_string_pretty(&catalog).expect("catalog json"),
        );
        write(
            root,
            "catalog/buildability.json",
            r#"{"alpha-crate":{"status":"pass","checked_at":"2026-11-25T07:18:09+00:00","rc":0}}"#,
        );
        write(
            root,
            "catalog/quality.json",
            r#"{"crates":{"alpha-crate":{"lines":40,"unsafe":0,"panic_family":2,"doc_coverage":0.5,"tests":2,"risk_score":6.5}}}"#,
        );
        write(
            root,
            "catalog/format-gaps.json",
            r#"{"crates":{"alpha-crate":{"format":".demo","hits":[{"kind":"unsupported-feature","text":"demo gap signal","file":"payload/lib.rs","line":1}],"counts":{"total":1}}}}"#,
        );
        write(
            root,
            "catalog/formats.md",
            "| crate | group | formats | access | apps | lines | build |\n\
             | --- | --- | --- | --- | --- | --- | --- |\n\
             | `alpha-crate` | parsers | .demo | read | 1 | 40 | pass |\n",
        );
        write(
            root,
            "catalog/usage.json",
            r#"{"alpha-crate":{"apps":["demo-app"],"count":1,"sites":[{"app":"demo-app","file":"src/main.rs","line":7,"snippet":"alpha_crate::parse(&data)"}]}}"#,
        );
        write(
            root,
            "catalog/examples.json",
            r#"{"alpha-crate":[{"file":"README.md","code":"alpha_crate::parse(&data);","origin":"README"}]}"#,
        );
        write(
            root,
            "catalog/api-signatures.json",
            r#"{"crates":{"alpha-crate":[{"name":"parse","sig":"pub fn parse(input: &[u8]) -> usize","file":"src/lib.rs"}]},"types":{"alpha-crate":[{"name":"Options","sig":"pub struct Options","file":"src/lib.rs"}]}}"#,
        );
        write(
            root,
            "catalog/api.json",
            r#"{"total":2,"crates":{"alpha-crate":[["fn","parse","src/lib.rs"]]}}"#,
        );
        write(
            root,
            "docs/claims.md",
            "# Claims ledger\n\nGenerated: 2026-12-02T10:24:45+00:00\n\n\
             | id | claim | status | evidence |\n| --- | --- | --- | --- |\n\
             | `counts` | Three demo entries. | pass | stats.scraps=3 |\n\
             | `hashes` | Payload matches. | pass | verify |\n",
        );
        write(
            root,
            "docs/frictions.md",
            "| crate / area | friction | found by |\n| --- | --- | --- |\n\
             | `alpha-crate` | `parse` returns len | demo |\n",
        );
        write(
            root,
            "ATTRIBUTION.md",
            "| Repository | Commit | Scraps | Recorded licence(s) |\n| --- | --- | --- | --- |\n\
             | [`storytold/demo-repo`](https://example.invalid) | `deadbeef` | 3 | MIT OR Apache-2.0; NOASSERTION |\n\n\
             ## Records with no licence evidence\n\n\
             - `beta-part` (`storytold/demo-repo`) — demo has no licence file; not cleared for reuse\n",
        );
        write(
            root,
            "bundles/basic.json",
            r#"{"id":"basic","title":"Basic","description":"A demo bundle","picks":["alpha-crate","beta-part","missing-pick"],"notes":["demo note"]}"#,
        );
        write(root, "NOTICE", "codedon demo library fixture\n");
        Fixture { dir }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn library(&self) -> Library {
        Library::open(self.path()).expect("the fixture library opens")
    }
}

fn write(root: &Path, relative: &str, text: &str) {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("parent");
    }
    std::fs::write(path, text).expect("write fixture file");
}

fn write_bytes(root: &Path, relative: &str, bytes: &[u8]) {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("parent");
    }
    std::fs::write(path, bytes).expect("write fixture file");
}

fn file_record(path: &str, bytes: &[u8]) -> serde_json::Value {
    serde_json::json!({
        "path": path,
        "sha256": sha256_hex(bytes),
        "bytes": bytes.len(),
    })
}

fn entry(
    id: &str,
    kind: &str,
    category: &str,
    title: &str,
    license: &str,
    files: Vec<serde_json::Value>,
    highlight: bool,
) -> serde_json::Value {
    let mut entry = serde_json::json!({
        "id": id,
        "kind": kind,
        "category": category,
        "title": title,
        "summary": format!("{title} summary"),
        "tags": ["demo", kind],
        "highlight": highlight,
        "language": "Rust",
        "entry": "payload/lib.rs",
        "closure": [],
        "deps": [],
        "license": license,
        "notes": "demo notes",
        "lines": 40,
        "tests": 2,
        "file_count": files.len(),
        "bytes": files.iter().filter_map(|file| file["bytes"].as_u64()).sum::<u64>(),
        "scrap_path": format!("scraps/{kind}/{id}"),
        "source": {
            "repo": "demo-repo",
            "commit": "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef",
            "paths": ["crates/demo"],
            "url": "https://example.invalid/demo"
        },
        "files": files,
        "build": "pass"
    });
    if license == "NOASSERTION" {
        entry["license_note"] = serde_json::Value::String(
            "demo has no licence file; not cleared for reuse".to_string(),
        );
        entry["license_evidence"] =
            serde_json::json!({"scope": "none", "files": [], "payload_licence_files": []});
    } else {
        let mut evidence_files = vec![serde_json::json!({
            "path": "LICENSE-MIT",
            "sha256": sha256_hex(b"MIT License\n"),
            "spdx": "MIT"
        })];
        if license.contains("Apache-2.0") {
            evidence_files.push(serde_json::json!({
                "path": "LICENSE-APACHE",
                "sha256": sha256_hex(b"Apache License\n"),
                "spdx": "Apache-2.0"
            }));
        }
        entry["license_evidence"] = serde_json::json!({
            "scope": "repo-root",
            "files": evidence_files,
            "payload_licence_files": []
        });
    }
    entry
}

fn tree_manifest(root: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    fn walk(base: &Path, current: &Path, out: &mut BTreeMap<String, String>) {
        let Ok(entries) = std::fs::read_dir(current) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(base, &path, out);
            } else {
                let relative = path
                    .strip_prefix(base)
                    .expect("under base")
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(relative, sha256_hex(&std::fs::read(&path).expect("read")));
            }
        }
    }
    walk(root, root, &mut out);
    out
}

#[test]
fn the_root_opens_and_every_read_model_is_populated() {
    let fixture = Fixture::build();
    let library = fixture.library();
    let status = library.status();
    assert!(status.configured);
    assert_eq!(status.entries.as_ref().unwrap().total, 3);
    assert_eq!(status.entries.as_ref().unwrap().crates, 1);
    assert_eq!(status.licence.as_ref().unwrap().backed, 2);
    assert_eq!(status.licence.as_ref().unwrap().noassertion, 1);

    let page = library
        .search(&SearchRequest {
            query: "alpha".to_string(),
            limit: 10,
            ..SearchRequest::default()
        })
        .expect("search");
    assert_eq!(page.total, 1);
    assert_eq!(page.entries[0].id, "alpha-crate");
    assert_eq!(page.entries[0].build, "pass");
    assert!(page.entries[0].score > 0.0);
    assert_eq!(page.entries[0].matched, vec!["alpha"]);

    let record = library.record("alpha-crate").expect("record");
    assert_eq!(record.entry.title, "Alpha parser");
    assert_eq!(record.build.status, "pass");
    assert_eq!(record.risk.as_ref().unwrap().band, "low");
    assert_eq!(record.limitations.total, 1);
    assert_eq!(record.frictions.len(), 1);
    assert_eq!(record.payload.files, 2);
    assert!(record.payload.hash.is_some());
    assert!(record.scrap_md_available);
    assert_eq!(library.record("beta-part").unwrap().license, "NOASSERTION");

    let pack = library
        .context_pack("alpha-crate", Some("8192"))
        .expect("pack");
    assert!(
        pack.markdown
            .contains("# Scrap context pack: `alpha-crate`")
    );
    assert!(pack.markdown.contains("## Risks (evidence, not verdicts)"));
    assert_eq!(pack.bytes, pack.markdown.len());
    assert!(!pack.truncated);

    let formats = library.formats("demo");
    assert_eq!(formats.total, 1);
    assert_eq!(formats.rows[0].crate_name, "alpha-crate");

    let bundles = library.bundles();
    assert_eq!(bundles.len(), 1);
    assert_eq!(bundles[0].pick_count, 3);
    assert_eq!(bundles[0].known_pick_count, 2);

    assert_eq!(library.claims().claims.len(), 2);
    let attribution = library.attribution();
    assert_eq!(attribution.repositories.len(), 1);
    assert_eq!(attribution.noassertion.len(), 1);
    assert!(attribution.licence_files.contains(&"MIT.txt".to_string()));

    let evidence = library
        .evidence_batch(&["alpha-crate".to_string(), "nope".to_string()])
        .expect("batch");
    assert_eq!(evidence.picks.len(), 1);
    assert_eq!(evidence.unknown, vec!["nope"]);
}

#[test]
fn verify_hashes_payload_and_reports_clean_results() {
    let fixture = Fixture::build();
    let library = fixture.library();
    let report: VerifyReport = library.verify(|_, _| {});
    assert!(report.ok, "problems: {:?}", report.problems);
    assert_eq!(report.files, 4);
    assert_eq!(report.entries, 3);
    assert_eq!(report.catalog_digest, library.catalog_digest());

    // Corruption is reported, never repaired.
    let payload = fixture
        .path()
        .join("scraps/crate/alpha-crate/payload/lib.rs");
    std::fs::write(&payload, b"changed\n").expect("corrupt");
    let report = library.verify(|_, _| {});
    assert!(!report.ok);
    assert!(
        report
            .problems
            .iter()
            .any(|problem| problem.contains("alpha-crate"))
    );
    assert_eq!(std::fs::read(&payload).unwrap(), b"changed\n");
}

#[test]
fn verify_entries_covers_the_named_set_only_and_refuses_unknown_ids() {
    let fixture = Fixture::build();
    let library = fixture.library();

    // The named set is hashed; an entry outside it is not touched (corrupting it stays invisible
    // to this run, which is the honest scope the caller asked for).
    let beta = fixture
        .path()
        .join("scraps/part/beta-part/payload/readme.md");
    std::fs::write(&beta, b"tampered\n").expect("corrupt");
    let report = library
        .verify_entries(&["alpha-crate".to_string()], |_, _| {})
        .expect("subset verify");
    assert!(report.ok, "problems: {:?}", report.problems);
    assert_eq!(report.entries, 1);
    assert_eq!(report.files, 2);
    assert!(report.catalog_digest == library.catalog_digest());

    // The full run sees the corruption the subset did not.
    let full = library.verify(|_, _| {});
    assert!(!full.ok);

    // An unknown id is a typed refusal, never a silently smaller set.
    let error = library
        .verify_entries(&["does-not-exist".to_string()], |_, _| {})
        .expect_err("unknown id");
    assert_eq!(error.code(), "unknown_scrap");

    // An empty set keeps the full-catalog scope (the same action the verify button runs).
    let all = library
        .verify_entries(&[], |_, _| {})
        .expect("empty set means all");
    assert_eq!(all.entries, 3);
    assert!(!all.ok);
}

#[test]
fn a_full_read_exercise_does_not_touch_the_source_tree() {
    let fixture = Fixture::build();
    let before = tree_manifest(fixture.path());
    let library = fixture.library();
    let _ = library.search(&SearchRequest::default()).expect("search");
    for entry in library.catalog().entries() {
        let _ = library.record(&entry.id).expect("record");
        let _ = library.context_pack(&entry.id, None).expect("context");
    }
    let target = tempfile::TempDir::new().expect("copy target");
    let _ = library.copy("alpha-crate", target.path()).expect("copy");
    let bundle = target.path().join("licence-bundle.zip");
    let _ = library
        .licence_bundle(&["alpha-crate".to_string()], &bundle)
        .expect("bundle");
    let _ = library.verify(|_, _| {});
    let _ = library.render_report().expect("report");
    let after = tree_manifest(fixture.path());
    assert_eq!(before, after, "no read path may write the library root");
}

#[test]
fn copy_is_licence_gated_and_hash_verified() {
    let fixture = Fixture::build();
    let library = fixture.library();
    let target = tempfile::TempDir::new().expect("target");
    let outcome = library
        .copy("alpha-crate", target.path())
        .expect("permitted copy");
    assert_eq!(outcome.file_count, 2);
    assert_eq!(outcome.files[0].path, "Cargo.toml");
    let copied = target.path().join("lib.rs");
    assert_eq!(
        sha256_hex(&std::fs::read(copied).expect("copied")),
        outcome
            .files
            .iter()
            .find(|file| file.path == "lib.rs")
            .expect("lib row")
            .sha256
    );
    assert!(outcome.notice.contains("MIT OR Apache-2.0"));

    let error = library
        .copy("beta-part", target.path())
        .expect_err("NOASSERTION must be refused");
    assert!(matches!(error, LibraryError::LicenceNotPermitted(_)));
    assert_eq!(error.code(), "licence_not_permitted");
}

#[test]
fn the_licence_bundle_is_a_deterministic_zip() {
    let fixture = Fixture::build();
    let library = fixture.library();
    let target = tempfile::TempDir::new().expect("target");
    let first = library
        .licence_bundle(
            &["alpha-crate".to_string(), "gamma-doc".to_string()],
            &target.path().join("bundle.zip"),
        )
        .expect("bundle");
    let first_bytes = std::fs::read(target.path().join("bundle.zip")).expect("zip");
    let second = library
        .licence_bundle(
            &["gamma-doc".to_string(), "alpha-crate".to_string()],
            &target.path().join("bundle2.zip"),
        )
        .expect("bundle");
    let second_bytes = std::fs::read(target.path().join("bundle2.zip")).expect("zip");
    assert_eq!(first.digest, second.digest);
    assert_eq!(
        first_bytes, second_bytes,
        "id order must not change the bytes"
    );
    assert_eq!(sha256_hex(&first_bytes), first.digest);
    // The four artifact groups are present.
    let text = String::from_utf8_lossy(&first_bytes);
    for name in [
        "README.md",
        "MANIFEST.json",
        "THIRD_PARTY_LICENSES.md",
        "LICENSES/MIT.txt",
    ] {
        assert!(text.contains(name), "bundle misses {name}");
    }
    assert!(text.contains("alpha-crate"));
    assert!(text.contains("storytold/demo-repo@") || text.contains("demo-repo@deadbeef"));

    let error = library
        .licence_bundle(&["beta-part".to_string()], &target.path().join("no.zip"))
        .expect_err("NOASSERTION bundle");
    assert_eq!(error.code(), "licence_not_permitted");
}

#[test]
fn the_report_covers_every_id_exactly_once_and_renders_deterministically() {
    let fixture = Fixture::build();
    let library = fixture.library();
    let artifacts = library.render_report().expect("report");
    let ids = artifacts.model.catalog_ids();
    assert_eq!(ids, vec!["alpha-crate", "beta-part", "gamma-doc"]);
    assert_eq!(artifacts.html, library.render_report().unwrap().html);
    assert_eq!(
        artifacts.markdown,
        library.render_report().unwrap().markdown
    );
    for id in &ids {
        assert!(
            artifacts.markdown.matches(&format!("`{id}`")).count() >= 1
                || artifacts.markdown.matches(id).count() >= 1,
            "markdown misses {id}"
        );
    }
    assert!(artifacts.markdown.contains("## Licences"));
    assert!(artifacts.markdown.contains("## Attribution"));
    assert!(artifacts.markdown.contains("## Claims ledger"));
    assert!(artifacts.markdown.contains("NOASSERTION"));
    assert_eq!(artifacts.model.digest.len(), 64);
    #[cfg(feature = "pdf")]
    {
        assert!(artifacts.pdf.is_some(), "the pdf feature must render a PDF");
        assert!(artifacts.page_count.unwrap_or(0) > 0);
    }
    #[cfg(not(feature = "pdf"))]
    {
        assert!(artifacts.pdf_unavailable.is_some());
    }
}

#[test]
fn unknown_versions_duplicate_ids_and_escaping_paths_are_refused() {
    // Unknown manifest version.
    {
        let fixture = Fixture::build();
        write(
            fixture.path(),
            "manifest.json",
            r#"{"library":"scraplibrary","version":3}"#,
        );
        let error = Library::open(fixture.path()).expect_err("unknown version");
        assert_eq!(error.code(), "library_unsupported");
    }
    // Duplicate id.
    {
        let fixture = Fixture::build();
        let path = fixture.path().join("catalog/catalog.json");
        let mut catalog: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).expect("catalog");
        let entries = catalog["entries"].as_array_mut().unwrap();
        entries[1]["id"] = serde_json::Value::String("alpha-crate".to_string());
        std::fs::write(&path, serde_json::to_vec(&catalog).unwrap()).expect("write");
        let error = Library::open(fixture.path()).expect_err("duplicate id");
        assert_eq!(error.code(), "library_unsupported");
    }
    // A payload path that escapes its scrap directory.
    {
        let fixture = Fixture::build();
        let path = fixture.path().join("catalog/catalog.json");
        let mut catalog: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).expect("catalog");
        catalog["entries"][0]["files"][0]["path"] =
            serde_json::Value::String(r"payload\..\..\..\escape.rs".to_string());
        std::fs::write(&path, serde_json::to_vec(&catalog).unwrap()).expect("write");
        let error = Library::open(fixture.path()).expect_err("escaping path");
        assert_eq!(error.code(), "library_unsupported");
    }
    // NOASSERTION without the note the old policy requires.
    {
        let fixture = Fixture::build();
        let path = fixture.path().join("catalog/catalog.json");
        let mut catalog: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).expect("catalog");
        catalog["entries"][1]
            .as_object_mut()
            .unwrap()
            .remove("license_note");
        std::fs::write(&path, serde_json::to_vec(&catalog).unwrap()).expect("write");
        let error = Library::open(fixture.path()).expect_err("noassertion note");
        assert_eq!(error.code(), "library_unsupported");
    }
    // An id shape the old engine refuses.
    {
        let fixture = Fixture::build();
        let error = fixture.library().record("Not An Id").expect_err("bad id");
        assert_eq!(error.code(), "invalid_scrap_id");
        let error = fixture.library().record("nope").expect_err("unknown");
        assert_eq!(error.code(), "unknown_scrap");
    }
}

#[test]
fn payload_files_are_confined_and_classified() {
    let fixture = Fixture::build();
    let library = fixture.library();
    let view = library
        .payload_file("alpha-crate", "payload/lib.rs")
        .expect("payload file");
    assert_eq!(view.root, "scrap:alpha-crate");
    assert!(view.content.contains("pub fn parse"));
    assert_eq!(view.line_count, 1);

    let error = library
        .payload_file("alpha-crate", "../../manifest.json")
        .expect_err("escape");
    assert_eq!(error.code(), "invalid_path");

    let target = fixture.path().join("scraps/crate/alpha-crate/payload/.env");
    std::fs::write(&target, b"SECRET=1\n").expect("secret file");
    let error = library
        .payload_file("alpha-crate", "payload/.env")
        .expect_err("secret");
    assert_eq!(error.code(), "secret_file");

    let binary = fixture
        .path()
        .join("scraps/crate/alpha-crate/payload/blob.bin");
    std::fs::write(&binary, [0u8, 1, 2, 3]).expect("binary");
    let error = library
        .payload_file("alpha-crate", "payload/blob.bin")
        .expect_err("binary");
    assert_eq!(error.code(), "binary_file");
}

#[test]
fn drift_is_reported_with_both_digests() {
    let fixture = Fixture::build();
    let library = fixture.library();
    library.check_drift().expect("no drift yet");
    write(
        fixture.path(),
        "docs/claims.md",
        "# Claims ledger\n\nGenerated: 2026-12-03T00:00:00+00:00\n\n\
         | id | claim | status | evidence |\n| --- | --- | --- | --- |\n\
         | `counts` | Changed. | pass | stats.scraps=3 |\n",
    );
    let error = library.check_drift().expect_err("drift");
    assert_eq!(error.code(), "library_drifted");
    match error {
        LibraryError::Drifted { expected, actual } => {
            assert_eq!(expected, library.catalog_digest());
            assert_ne!(expected, actual);
            assert_eq!(actual.len(), 64);
        }
        other => panic!("unexpected error {other:?}"),
    }
    let _: PathBuf = fixture.path().to_path_buf();
}
