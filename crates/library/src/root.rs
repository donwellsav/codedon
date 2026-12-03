//! The library root: discovery, the read allow-list, the catalog digest, and confined opens.
//!
//! **This module never walks the library tree.** The old checkout is 136 GiB on the measurement
//! host (77 GiB `engine/target`, 47 GiB `desktop/target`), so a recursive scan is a multi-minute,
//! multi-GB operation and a product-safety bug (research §3.1, risk B1-R9). Everything B1 reads is
//! an **explicit allow-listed path**: the twelve generated data files, `bundles/*.json` (one
//! directory level), and per-record files reached from a catalog entry (`SCRAP.md`, its payload).
//!
//! The root is opened **read-only**: no path in this module opens a file for writing. Writes exist
//! only in [`crate::copy`] and [`crate::licence_bundle`], both into a caller-chosen target.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::error::LibraryError;
use crate::model;
use crate::paths;

/// The environment variable that points a dev/test build at a library root.
///
/// Discovery order is `CODEDON_LIBRARY_ROOT` → the configured root the engine passes in. A shipped
/// build never defaults to `../scraplibrary`: the empty state says "pick a library folder"
/// (research §3.3).
pub const ROOT_ENV: &str = "CODEDON_LIBRARY_ROOT";

/// A data file B1 reads, relative to the root, and whether its absence is fatal.
const ALLOWED_FILES: [(&str, bool); 21] = [
    // The data contract and the entry universe.
    ("manifest.json", true),
    ("catalog/catalog.json", true),
    ("catalog/buildability.json", true),
    // Reuse evidence (the record's risk/limitations) and the format matrix.
    ("catalog/quality.json", true),
    ("catalog/format-gaps.json", true),
    ("catalog/formats.md", true),
    // Lazy surfaces: usage/examples/API fuel the context pack and the record snippets.
    ("catalog/usage.json", false),
    ("catalog/examples.json", false),
    ("catalog/api.json", false),
    ("catalog/api-signatures.json", false),
    // Phase B1b extras: the old `tools/make_extras.py` indexes. Optional, display-only, and
    // deliberately outside `catalog_digest` (they are generated presentation, not the data contract
    // the record model reads).
    ("catalog/wiki.json", false),
    ("catalog/workflows.json", false),
    ("catalog/corpora.json", false),
    ("catalog/tools.json", false),
    ("catalog/dependencies.json", false),
    ("catalog/app-docs.json", false),
    ("catalog/languages.json", false),
    // The claims ledger and observed frictions.
    ("docs/claims.md", true),
    ("docs/frictions.md", true),
    // Attribution and licence texts (the report and the licence bundle read these).
    ("ATTRIBUTION.md", true),
    ("NOTICE", false),
];

/// The data files covered by `catalog_digest` (research §3.3 item 8): every generated JSON/Markdown
/// file B1 reads, plus `bundles/*.json`. `manifest.json` is validated separately and included so a
/// manifest edit is visible too; `ATTRIBUTION.md`/`NOTICE` are derived presentation and excluded
/// by the research's list.
const DIGEST_FILES: [&str; 12] = [
    "catalog/catalog.json",
    "catalog/buildability.json",
    "catalog/quality.json",
    "catalog/format-gaps.json",
    "catalog/usage.json",
    "catalog/examples.json",
    "catalog/api.json",
    "catalog/api-signatures.json",
    "catalog/formats.md",
    "docs/claims.md",
    "docs/frictions.md",
    "manifest.json",
];

/// The one-level bundle directory.
const BUNDLES_DIR: &str = "bundles";

/// A validated library root with its allow-listed data files held in memory.
///
/// The bytes are read once at open and parsed lazily by [`crate::catalog::Catalog::load`] and the
/// evidence loaders, so the digest covers exactly what the app reads and a rebuilt tree cannot
/// change a half-parsed model.
pub struct LibraryRoot {
    path: PathBuf,
    /// Canonical root path, used for containment checks.
    canonical: PathBuf,
    files: BTreeMap<&'static str, Vec<u8>>,
    bundles: Vec<(String, Vec<u8>)>,
    digest: String,
    manifest: Manifest,
    /// The pinned source clones (`../repos` by default), when present. Licence evidence for
    /// `repo-root` scope lives there; a published clone without it skips those re-hashes (the old
    /// `verify` does the same and says so).
    source_root: Option<PathBuf>,
}

/// The parts of `manifest.json` B1 validates and needs.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct Manifest {
    /// The library identity (`scraplibrary`).
    #[serde(default)]
    pub library: String,
    /// The manifest version.
    #[serde(default)]
    pub version: u64,
    /// Where the pinned source clones live, relative to the library root.
    #[serde(default)]
    pub source_root: Option<String>,
    /// The documented licence policy.
    #[serde(default)]
    pub license_policy: Option<String>,
}

impl std::fmt::Debug for LibraryRoot {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LibraryRoot")
            .field("path", &self.path)
            .field("digest", &self.digest)
            .field("files", &self.files.len())
            .field("bundles", &self.bundles.len())
            .finish_non_exhaustive()
    }
}

impl LibraryRoot {
    /// Open and validate a library root from an explicit path.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, LibraryError> {
        let path = path.as_ref();
        if !path.is_dir() {
            return Err(LibraryError::Unreadable(format!(
                "the library root {} is not a directory",
                path.display()
            )));
        }
        let canonical = std::fs::canonicalize(path)
            .map_err(|error| LibraryError::Unreadable(format!("{}: {error}", path.display())))?;

        let mut files: BTreeMap<&'static str, Vec<u8>> = BTreeMap::new();
        for (relative, required) in ALLOWED_FILES {
            match std::fs::read(path.join(relative)) {
                Ok(bytes) => {
                    files.insert(relative, bytes);
                }
                Err(error) if !required && error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(LibraryError::Unreadable(format!("{relative}: {error}")));
                }
            }
        }

        let manifest_bytes = files
            .get("manifest.json")
            .cloned()
            .ok_or_else(|| LibraryError::Unreadable("manifest.json is missing".to_string()))?;
        let manifest: Manifest = serde_json::from_slice(&manifest_bytes)
            .map_err(|error| LibraryError::Unreadable(format!("manifest.json: {error}")))?;
        if manifest.library != model::LIBRARY_NAME {
            return Err(LibraryError::Unsupported(format!(
                "manifest library is {:?}, expected {:?}",
                manifest.library,
                model::LIBRARY_NAME
            )));
        }
        if manifest.version != u64::from(model::KNOWN_VERSION) {
            return Err(LibraryError::Unsupported(format!(
                "manifest version {} is unknown (known: {})",
                manifest.version,
                model::KNOWN_VERSION
            )));
        }

        let bundles = read_bundles(path)?;
        let digest = digest_of(&files, &bundles);

        let source_root = resolve_source_root(path, manifest.source_root.as_deref());
        Ok(Self {
            path: path.to_path_buf(),
            canonical,
            files,
            bundles,
            digest,
            manifest,
            source_root,
        })
    }

    /// Open the root named by `CODEDON_LIBRARY_ROOT`, when set.
    pub fn from_env() -> Result<Option<Self>, LibraryError> {
        match std::env::var(ROOT_ENV) {
            Ok(value) if !value.trim().is_empty() => Self::open(Path::new(value.trim())).map(Some),
            _ => Ok(None),
        }
    }

    /// The root as configured.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The canonical root path.
    #[must_use]
    pub fn canonical(&self) -> &Path {
        &self.canonical
    }

    /// The catalog digest (SHA-256 over the sorted allow-listed files).
    #[must_use]
    pub fn digest(&self) -> &str {
        &self.digest
    }

    /// The parsed manifest facts B1 validated.
    #[must_use]
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// One allow-listed data file's bytes.
    #[must_use]
    pub fn file(&self, relative: &str) -> Option<&[u8]> {
        self.files.get(relative).map(Vec::as_slice)
    }

    /// One allow-listed data file as UTF-8 (lossy only if the generated file is not UTF-8).
    #[must_use]
    pub fn text(&self, relative: &str) -> Option<String> {
        self.file(relative)
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
    }

    /// The bundle JSON files (name without extension, bytes), sorted by file name.
    #[must_use]
    pub fn bundles(&self) -> &[(String, Vec<u8>)] {
        &self.bundles
    }

    /// The licence texts shipped in `LICENSES/` (one directory level, sorted, file names only).
    #[must_use]
    pub fn licence_files(&self) -> Vec<String> {
        let directory = self.path.join("LICENSES");
        let Ok(entries) = std::fs::read_dir(&directory) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_type()
                    .map(|file_type| file_type.is_file())
                    .unwrap_or(false)
            })
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// Re-read one allow-listed data file from disk and compare its digest with the loaded model.
    ///
    /// The engine calls this on the status route; a mismatch is [`LibraryError::Drifted`] so a
    /// rebuilt tree is reported (with both digests), never silently served from stale bytes.
    pub fn check_drift(&self) -> Result<(), LibraryError> {
        let mut files: BTreeMap<&'static str, Vec<u8>> = BTreeMap::new();
        for (relative, required) in ALLOWED_FILES {
            match std::fs::read(self.path.join(relative)) {
                Ok(bytes) => {
                    files.insert(relative, bytes);
                }
                Err(error) if !required && error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(LibraryError::Unreadable(format!("{relative}: {error}")));
                }
            }
        }
        let bundles = read_bundles(&self.path)?;
        let actual = digest_of(&files, &bundles);
        if actual != self.digest {
            return Err(LibraryError::Drifted {
                expected: self.digest.clone(),
                actual,
            });
        }
        Ok(())
    }

    /// Read one record's `SCRAP.md`, capped, reporting availability and truncation.
    #[must_use]
    pub fn read_scrap_md(&self, scrap_path: &str) -> (Option<String>, bool, bool) {
        let relative = match paths::normalize(scrap_path) {
            Ok(relative) => format!("{relative}/SCRAP.md"),
            Err(_) => return (None, false, false),
        };
        let path = match paths::join_under(&self.path, &relative) {
            Ok(path) => path,
            Err(_) => return (None, false, false),
        };
        if !paths::descends_from(&self.path, &path) {
            return (None, false, false);
        }
        let Ok(meta) = std::fs::metadata(&path) else {
            return (None, false, false);
        };
        let Ok(bytes) = std::fs::read(&path) else {
            return (None, false, false);
        };
        let truncated = meta.len() as usize > model::MAX_SCRAP_MD_BYTES;
        let capped = if bytes.len() > model::MAX_SCRAP_MD_BYTES {
            &bytes[..model::MAX_SCRAP_MD_BYTES]
        } else {
            &bytes[..]
        };
        (
            Some(String::from_utf8_lossy(capped).into_owned()),
            true,
            truncated,
        )
    }

    /// Open one payload text file for the record's file route.
    ///
    /// The path is **payload-relative** and must normalize inside the scrap directory. The route's
    /// refusals are the old engine's: `invalid_path`, `secret_file`, `binary_file`,
    /// `payload_too_large`.
    pub fn read_payload_file(
        &self,
        entry: &model::Entry,
        recorded_path: &str,
    ) -> Result<model::PayloadFileView, LibraryError> {
        let normalized = paths::normalize(recorded_path)
            .map_err(|error| LibraryError::InvalidPath(error.to_string()))?;
        let scrap_relative = paths::normalize(&entry.scrap_path)
            .map_err(|error| LibraryError::InvalidPath(error.to_string()))?;
        let relative = format!("{scrap_relative}/{normalized}");
        let path = paths::join_under(&self.path, &relative)
            .map_err(|error| LibraryError::InvalidPath(error.to_string()))?;
        paths::canonical_under(&self.path, &path)
            .map_err(|_| LibraryError::InvalidPath(normalized.clone()))?;

        let file_name = normalized.rsplit('/').next().unwrap_or(&normalized);
        if is_secret_name(file_name) {
            return Err(LibraryError::SecretFile);
        }
        let bytes = std::fs::read(&path).map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => LibraryError::InvalidPath(normalized.clone()),
            _ => LibraryError::InvalidPath(format!("{normalized}: {error}")),
        })?;
        if bytes.len() > model::MAX_PAYLOAD_FILE_BYTES {
            return Err(LibraryError::PayloadTooLarge {
                size: bytes.len() as u64,
                cap: model::MAX_PAYLOAD_FILE_BYTES,
            });
        }
        if bytes.contains(&0) {
            return Err(LibraryError::BinaryFile);
        }
        let content = String::from_utf8(bytes.clone()).map_err(|_| LibraryError::BinaryFile)?;
        let lines: Vec<String> = content.lines().map(str::to_string).collect();
        Ok(model::PayloadFileView {
            path: normalized,
            language: entry.language.clone().unwrap_or_default(),
            line_count: lines.len(),
            sha256: sha256_hex(&bytes),
            content,
            lines,
            root: format!("scrap:{}", entry.id),
        })
    }

    /// Re-hash the payload files and licence evidence (the explicit `library_verify` action).
    ///
    /// Cost on the measurement host: **55.6 s cold for 4,518 files / 76 MB** (per-file open
    /// dominates). Never called at open; the caller runs it off the UI thread.
    pub fn verify(
        &self,
        entries: &[model::Entry],
        mut progress: impl FnMut(usize, usize),
    ) -> crate::verify::VerifyReport {
        let total: usize = entries.iter().map(|entry| entry.files.len()).sum();
        let mut report = crate::verify::VerifyReport::default();
        let mut processed = 0usize;
        for entry in entries {
            let scrap_relative = match paths::normalize(&entry.scrap_path) {
                Ok(relative) => relative,
                Err(error) => {
                    report
                        .problems
                        .push(format!("{}: bad scrap_path: {error}", entry.id));
                    continue;
                }
            };
            for file in &entry.files {
                processed += 1;
                progress(processed, total);
                let Ok(normalized) = paths::normalize(&file.path) else {
                    report.problems.push(format!(
                        "{}: invalid payload path {:?}",
                        entry.id, file.path
                    ));
                    continue;
                };
                let relative = format!("{scrap_relative}/{normalized}");
                let Ok(path) = paths::join_under(&self.path, &relative) else {
                    report
                        .problems
                        .push(format!("{}: escaping payload path {normalized}", entry.id));
                    continue;
                };
                match std::fs::read(&path) {
                    Ok(bytes) => {
                        report.files += 1;
                        if bytes.len() as u64 != file.bytes {
                            report.problems.push(format!(
                                "{}: size differs for {normalized}: {} != {}",
                                entry.id,
                                bytes.len(),
                                file.bytes
                            ));
                        } else if sha256_hex(&bytes) != file.sha256 {
                            report
                                .problems
                                .push(format!("{}: hash differs for {normalized}", entry.id));
                        } else {
                            report.bytes += bytes.len() as u64;
                        }
                    }
                    Err(error) => report
                        .problems
                        .push(format!("{}: missing {normalized}: {error}", entry.id)),
                }
            }
            // Licence evidence in the pinned source clones, when they are present (the old
            // `verify` re-hashes these and skips them when `../repos` is absent, saying so).
            if let Some(source_root) = &self.source_root
                && let Some(evidence) = &entry.license_evidence
            {
                for record in &evidence.files {
                    let repo_dir = source_root.join(&entry.source.repo);
                    if !repo_dir.is_dir() {
                        continue;
                    }
                    let Ok(normalized) = paths::normalize(&record.path) else {
                        report.problems.push(format!(
                            "{}: invalid licence evidence path {:?}",
                            entry.id, record.path
                        ));
                        continue;
                    };
                    let path = paths::join_under(&repo_dir, &normalized).or_else(|_| {
                        paths::join_under(
                            source_root,
                            &format!("{}/{}", entry.source.repo, normalized),
                        )
                    });
                    let Ok(path) = path else {
                        report.problems.push(format!(
                            "{}: escaping licence evidence path {normalized}",
                            entry.id
                        ));
                        continue;
                    };
                    match std::fs::read(&path) {
                        Ok(bytes) => {
                            report.licence_files += 1;
                            if sha256_hex(&bytes) != record.sha256 {
                                report.problems.push(format!(
                                    "{}: licence evidence changed: {normalized}",
                                    entry.id
                                ));
                            }
                        }
                        Err(error) => report.problems.push(format!(
                            "{}: licence evidence missing {normalized}: {error}",
                            entry.id
                        )),
                    }
                }
                for payload_relative in &evidence.payload_licence_files {
                    // Payload licence files are inside the scrap payload and are covered by the
                    // payload hash loop above; record their count so the report is honest.
                    if paths::normalize(payload_relative).is_ok() {
                        report.payload_licence_files += 1;
                    }
                }
            }
        }
        report.entries = entries.len();
        report.catalog_digest = self.digest.clone();
        report
    }
}

fn is_secret_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.starts_with(".env") {
        return true;
    }
    let exact = [
        "id_rsa",
        "id_ed25519",
        "id_ecdsa",
        "id_dsa",
        "credentials",
        "credentials.json",
        "secrets.json",
        "keystore.jks",
        "truststore.jks",
        ".npmrc",
        ".pypirc",
        ".netrc",
        "auth.json",
    ];
    if exact.contains(&lower.as_str()) {
        return true;
    }
    matches!(
        lower.rsplit('.').next(),
        Some("pem" | "key" | "p12" | "pfx" | "jks" | "keystore")
    )
}

fn read_bundles(root: &Path) -> Result<Vec<(String, Vec<u8>)>, LibraryError> {
    let directory = root.join(BUNDLES_DIR);
    let entries = match std::fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(LibraryError::Unreadable(format!("bundles/: {error}")));
        }
    };
    // One directory level only: `bundles/README.md` is skipped, a nested directory is refused.
    let mut names: Vec<PathBuf> = Vec::new();
    for entry in entries {
        let entry =
            entry.map_err(|error| LibraryError::Unreadable(format!("bundles/: {error}")))?;
        let file_type = entry
            .file_type()
            .map_err(|error| LibraryError::Unreadable(format!("bundles/: {error}")))?;
        if !file_type.is_file() {
            continue;
        }
        let path = entry.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "json")
        {
            names.push(path);
        }
    }
    names.sort();
    let mut bundles = Vec::with_capacity(names.len());
    for path in names {
        let name = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        let bytes = std::fs::read(&path)
            .map_err(|error| LibraryError::Unreadable(format!("{}: {error}", path.display())))?;
        bundles.push((name, bytes));
    }
    Ok(bundles)
}

fn resolve_source_root(root: &Path, configured: Option<&str>) -> Option<PathBuf> {
    let configured = configured?;
    // `manifest.json` may point outside the library root (`../repos` in the old checkout): this is
    // the *one* value allowed to contain a leading `..`, because it is the library's own recorded
    // pointer to its pinned source clones, and it is resolved explicitly rather than walked.
    let mut joined = root.to_path_buf();
    for segment in configured.replace('\\', "/").split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                joined.pop();
            }
            _ if segment.contains('\0') => return None,
            other => joined.push(other),
        }
    }
    if joined.is_dir() {
        std::fs::canonicalize(joined).ok()
    } else {
        None
    }
}

/// The catalog digest: SHA-256 over `relpath\0bytes` for every digest file plus the sorted
/// bundles, in path order.
fn digest_of(files: &BTreeMap<&'static str, Vec<u8>>, bundles: &[(String, Vec<u8>)]) -> String {
    let mut hasher = Sha256::new();
    for relative in DIGEST_FILES {
        if let Some(bytes) = files.get(relative) {
            hasher.update(relative.as_bytes());
            hasher.update([0u8]);
            hasher.update((bytes.len() as u64).to_le_bytes());
            hasher.update(bytes);
        } else {
            // An absent optional file is part of the identity too: its absence is recorded.
            hasher.update(relative.as_bytes());
            hasher.update([1u8]);
        }
    }
    for (name, bytes) in bundles {
        hasher.update(BUNDLES_DIR.as_bytes());
        hasher.update(*b"/");
        hasher.update(name.as_bytes());
        hasher.update([0u8]);
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    }
    hex(&hasher.finalize())
}

/// Lowercase hex of bytes.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// SHA-256 of bytes, lowercase hex.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex(&hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::{ALLOWED_FILES, DIGEST_FILES, is_secret_name, sha256_hex};

    #[test]
    fn the_allow_list_is_explicit_and_small() {
        // A regression that adds a recursive walk is the risk B1-R9 falsifier; this pins the
        // surface to the named files. B1b adds the seven optional extras indexes (still named
        // paths, still no walk; they are outside `DIGEST_FILES` by design).
        assert_eq!(ALLOWED_FILES.len(), 21);
        assert_eq!(DIGEST_FILES.len(), 12);
        assert!(ALLOWED_FILES.iter().all(|(path, _)| !path.contains("..")));
    }

    #[test]
    fn secret_shaped_names_are_refused() {
        for name in [
            ".env",
            ".env.local",
            "id_rsa",
            "server.pem",
            "keystore.p12",
            "credentials.json",
            "AUTH.JSON",
        ] {
            assert!(is_secret_name(name), "{name} should be secret-shaped");
        }
        for name in [
            "Cargo.toml",
            "lib.rs",
            "README.md",
            "LICENSE-MIT",
            "keyed.rs",
        ] {
            assert!(!is_secret_name(name), "{name} should not be secret-shaped");
        }
    }

    #[test]
    fn sha256_hex_is_lowercase_hex() {
        let digest = sha256_hex(b"");
        assert_eq!(
            digest,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }
}
