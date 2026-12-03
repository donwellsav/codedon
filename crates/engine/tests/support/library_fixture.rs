//! A small generated library root for the engine's `/v1/library` integration gate.
//!
//! It mirrors the shape the old repo generates (catalog + evidence + claims + attribution + one
//! bundle + a payload with recorded hashes), so the routes run against a real library model. Tests
//! that compare with the old product use `CODEDON_LIBRARY_ROOT`; this fixture is what CI runs.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use tempfile::TempDir;

/// One built fixture root.
pub struct LibraryFixture {
    /// Owns the temporary directory.
    pub temp: TempDir,
}

impl LibraryFixture {
    /// The root path (native).
    pub fn path(&self) -> &Path {
        self.temp.path()
    }

    /// The root path as the environment value the engine reads.
    pub fn env_value(&self) -> String {
        self.temp.path().to_string_lossy().to_string()
    }

    /// Build the fixture tree.
    pub fn build() -> Self {
        Self::build_with(false)
    }

    /// Build the fixture with a **buildable** `alpha-crate` payload: the crate carries a real
    /// `Cargo.toml` and one passing unit test, so a project scaffolded from it can run `cargo test`
    /// as a real job (the Projects activity's Test gate). The default fixture keeps the historical
    /// manifest-less payload that the `/v1/library` route assertions pin.
    pub fn build_buildable() -> Self {
        Self::build_with(true)
    }

    fn build_with(buildable: bool) -> Self {
        let temp = TempDir::new().expect("library temp dir");
        let root = temp.path();
        std::fs::create_dir_all(root.join("catalog")).expect("catalog");
        std::fs::create_dir_all(root.join("docs")).expect("docs");
        std::fs::create_dir_all(root.join("bundles")).expect("bundles");
        std::fs::create_dir_all(root.join("LICENSES")).expect("licenses");
        std::fs::create_dir_all(root.join("scraps/crate/alpha-crate/payload")).expect("alpha");
        std::fs::create_dir_all(root.join("scraps/part/beta-part/payload")).expect("beta");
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

        let alpha_payload: &[u8] = if buildable {
            b"pub fn parse(input: &[u8]) -> usize { input.len() }\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn parses_a_slice() {\n        assert_eq!(super::parse(b\"abc\"), 3);\n    }\n}\n"
        } else {
            b"pub fn parse(input: &[u8]) -> usize { input.len() }\n"
        };
        write_bytes(
            root,
            "scraps/crate/alpha-crate/payload/lib.rs",
            alpha_payload,
        );
        write(root, "scraps/crate/alpha-crate/SCRAP.md", "# alpha-crate\n");
        let alpha_manifest = b"[package]\nname = \"alpha-crate\"\nversion = \"0.1.0\"\nedition = \"2021\"\nlicense = \"MIT OR Apache-2.0\"\npublish = false\n\n[lib]\npath = \"lib.rs\"\n\n[dependencies]\n";
        if buildable {
            write_bytes(
                root,
                "scraps/crate/alpha-crate/payload/Cargo.toml",
                alpha_manifest,
            );
        }
        let beta_payload = b"# beta part\n";
        write_bytes(
            root,
            "scraps/part/beta-part/payload/readme.md",
            beta_payload,
        );
        write(root, "scraps/part/beta-part/SCRAP.md", "# beta-part\n");

        let mut alpha_files = vec![serde_json::json!({
            "path": "payload\\lib.rs",
            "sha256": sha256_hex(alpha_payload),
            "bytes": alpha_payload.len(),
        })];
        if buildable {
            alpha_files.push(serde_json::json!({
                "path": "payload\\Cargo.toml",
                "sha256": sha256_hex(alpha_manifest),
                "bytes": alpha_manifest.len(),
            }));
        }
        let alpha_file_count = alpha_files.len() as u64;
        let alpha_bytes: u64 = alpha_files
            .iter()
            .filter_map(|file| file["bytes"].as_u64())
            .sum();
        let beta_files = vec![serde_json::json!({
            "path": "payload\\readme.md",
            "sha256": sha256_hex(beta_payload),
            "bytes": beta_payload.len(),
        })];
        let entries = vec![
            serde_json::json!({
                "id": "alpha-crate",
                "kind": "crate",
                "category": "parsers",
                "title": "Alpha parser",
                "summary": "A demo parser.",
                "package": "alpha-crate",
                "tags": ["demo", "parser"],
                "highlight": true,
                "language": "Rust",
                "entry": "src/lib.rs",
                "closure": [],
                "deps": [],
                "license": "MIT OR Apache-2.0",
                "license_evidence": {
                    "scope": "repo-root",
                    "files": [
                        {"path": "LICENSE-MIT", "sha256": sha256_hex(b"MIT License\n"), "spdx": "MIT"},
                        {"path": "LICENSE-APACHE", "sha256": sha256_hex(b"Apache License\n"), "spdx": "Apache-2.0"}
                    ],
                    "payload_licence_files": []
                },
                "notes": "demo notes",
                "lines": 40,
                "tests": 2,
                "file_count": alpha_file_count,
                "bytes": alpha_bytes,
                "scrap_path": "scraps/crate/alpha-crate",
                "source": {
                    "repo": "demo-repo",
                    "commit": "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef",
                    "paths": ["crates/demo"],
                    "url": "https://example.invalid/demo"
                },
                "files": alpha_files,
                "build": "pass"
            }),
            serde_json::json!({
                "id": "beta-part",
                "kind": "part",
                "category": "agents",
                "title": "Beta part",
                "summary": "A demo part.",
                "tags": ["demo"],
                "highlight": false,
                "language": "Rust",
                "entry": "readme.md",
                "closure": [],
                "deps": [],
                "license": "NOASSERTION",
                "license_note": "demo has no licence file; not cleared for reuse",
                "license_evidence": {"scope": "none", "files": [], "payload_licence_files": []},
                "notes": "",
                "lines": 4,
                "tests": 0,
                "file_count": 1,
                "bytes": beta_payload.len(),
                "scrap_path": "scraps/part/beta-part",
                "source": {
                    "repo": "demo-repo",
                    "commit": "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef",
                    "paths": ["crates/demo"],
                    "url": "https://example.invalid/demo"
                },
                "files": beta_files,
                "build": "n/a"
            }),
        ];
        let bytes: u64 = entries
            .iter()
            .map(|entry| entry["bytes"].as_u64().unwrap_or(0))
            .sum();
        let catalog = serde_json::json!({
            "library": "scraplibrary",
            "version": 2,
            "generated_at": "2026-11-28T09:58:53+00:00",
            "source_commits": {"demo-repo": "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef"},
            "stats": {
                "scraps": 2,
                "files": if buildable { 3 } else { 2 },
                "bytes": bytes,
                "by_kind": {
                    "crate": {"scraps": 1, "files": alpha_file_count, "bytes": if buildable { alpha_bytes } else { 0 }},
                    "part": {"scraps": 1, "files": 1, "bytes": 0},
                    "doc": {"scraps": 0, "files": 0, "bytes": 0}
                },
                "by_category": {},
                "repos": 1,
                "lines": 44,
                "tests": 2,
                "licenses": {"MIT OR Apache-2.0": 1, "NOASSERTION": 1}
            },
            "entries": entries,
            "buildability": {}
        });
        write(
            root,
            "catalog/catalog.json",
            &serde_json::to_string_pretty(&catalog).expect("catalog"),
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
            r#"{"crates":{"alpha-crate":{"format":".demo","hits":[],"counts":{"total":0}}}}"#,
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
        // Phase B1b: the extras indexes the engine's `/v1/library/extras` routes project.
        write(
            root,
            "catalog/wiki.json",
            r#"{"has_license":false,"pages":[{"path":"apps/demo/open.md","app":"demo","title":"Open","description":"Open a file."}]}"#,
        );
        write(
            root,
            "catalog/workflows.json",
            r#"{"has_license":false,"workflows":[{"file":"gate.yml","name":"Gate","triggers":["workflow_call"],"jobs":2,"inputs":1,"lines":42}]}"#,
        );
        write(
            root,
            "catalog/corpora.json",
            r#"[{"repo":"demo-corpus","files":2,"bytes":1024,"licences":["LICENSE-MIT"],"sha256sums":true,"licenses_tsv":false}]"#,
        );
        write(
            root,
            "catalog/tools.json",
            r#"{"total":1,"toolsets":[{"title":"Essentials","id":"core","count":1,"tools":[{"id":"core_target_open","title":"Open"}]}]}"#,
        );
        write(
            root,
            "catalog/dependencies.json",
            r#"{"resolved":1,"deps":[{"dep":"thiserror","version":"2","licence":"MIT OR Apache-2.0","used_by_crates":1,"flags":""}]}"#,
        );
        write(
            root,
            "catalog/app-docs.json",
            r#"[{"app":"demo","pages":1,"doc_list":[["Architecture","docs/architecture.md"]]}]"#,
        );
        write(
            root,
            "catalog/languages.json",
            r#"{"locales":1,"tsv_files":1,"lines":10,"per_locale":{"de":{"files":1,"lines":10}}}"#,
        );
        write(
            root,
            "catalog/api-signatures.json",
            r#"{"crates":{"alpha-crate":[{"name":"parse","sig":"pub fn parse(input: &[u8]) -> usize","file":"src/lib.rs"}]},"types":{}}"#,
        );
        write(root, "catalog/api.json", r#"{"total":1,"crates":{}}"#);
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
             | [`storytold/demo-repo`](https://example.invalid) | `deadbeef` | 2 | MIT OR Apache-2.0; NOASSERTION |\n\n\
             ## Records with no licence evidence\n\n\
             - `beta-part` (`storytold/demo-repo`) — demo has no licence file; not cleared for reuse\n",
        );
        write(
            root,
            "bundles/basic.json",
            r#"{"id":"basic","title":"Basic","description":"A demo bundle","picks":["alpha-crate","missing-pick"],"notes":[]}"#,
        );
        Self { temp }
    }
}

/// Lowercase SHA-256 hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn write(root: &Path, relative: &str, text: &str) {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("parent");
    }
    std::fs::write(path, text).expect("write");
}

fn write_bytes(root: &Path, relative: &str, bytes: &[u8]) {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("parent");
    }
    std::fs::write(path, bytes).expect("write");
}

/// A snapshot of every file under `root` (path → SHA-256) for no-write assertions.
pub fn tree_manifest(root: &Path) -> std::collections::BTreeMap<String, String> {
    fn walk(base: &Path, current: &Path, out: &mut std::collections::BTreeMap<String, String>) {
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
    let mut out = std::collections::BTreeMap::new();
    walk(root, root, &mut out);
    out
}

/// The fixture path as a `PathBuf` (convenience).
pub fn fixture_path(fixture: &LibraryFixture) -> PathBuf {
    fixture.path().to_path_buf()
}
