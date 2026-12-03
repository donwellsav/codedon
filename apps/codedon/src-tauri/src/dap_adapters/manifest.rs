//! The committed adapter-install manifest (`dap-adapters.json`, `docs/gaps-adapter-install.md`).
//!
//! Every adapter the shell may **fetch** is named here with its pinned version, licence and artifact
//! SHA-256. The file is embedded in the binary (`include_str!`) so the shell cannot run with a
//! manifest that is not the reviewed one: a digest change is a source change, reviewable in the same
//! diff as the code that verifies it.
//!
//! Two rules are enforced by [`Manifest::validate`] rather than by convention:
//!
//! 1. **No artifact ships with the installer.** The manifest is data about a *download*; the bundle
//!    never contains an adapter, so a bundler regression cannot ship one.
//! 2. **`detect_only` rows carry no artifact and a typed reason.** `lldb-dap` is the one such row
//!    (LLVM has no standalone artifact and no macOS asset); the status surface shows its exact
//!    manual instruction instead of a download that would need an administrator.
//!
//! `python` is a `pip` row, not an archive: pip resolves and downloads the wheel itself, so the pin
//! is a set of acceptable wheel SHA-256 values fed to `pip --require-hashes` (the archive rows are
//! verified by the shell's own reqwest download instead).

use std::collections::BTreeMap;

/// The manifest this build embeds. Relative to `Cargo.toml`, so the file travels with the crate.
pub const MANIFEST_JSON: &str = include_str!("../../dap-adapters.json");

/// The manifest schema this build understands.
pub const MANIFEST_SCHEMA: u32 = 1;

/// Why the manifest was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ManifestError {
    /// The embedded JSON does not parse.
    #[error("the adapter manifest is not valid JSON: {0}")]
    Malformed(String),
    /// The schema is not the one this build understands.
    #[error("the adapter manifest schema {0} is not supported")]
    UnsupportedSchema(u32),
    /// A row is inconsistent (an artifact without a digest, a duplicate id, …).
    #[error("the adapter manifest row {id:?} is invalid: {reason}")]
    Invalid {
        /// The row's id (or `"<root>"`).
        id: String,
        /// What is wrong.
        reason: String,
    },
}

/// One adapter the installer may fetch (or the one it deliberately will not).
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct AdapterSpec {
    /// The registry id (`python`, `codelldb`, `go`, `dotnet`, `lldb-dap`).
    pub id: String,
    /// The display label.
    pub label: String,
    /// The languages it debugs.
    #[serde(default)]
    pub languages: Vec<String>,
    /// The pinned version (`1.12.3`, `3.2.0-1092`, `LLVM 23.1.7`).
    pub version: String,
    /// The licence label.
    pub licence: String,
    /// A one-sentence licence note (what is redistributed into the data directory).
    #[serde(default)]
    pub licence_note: String,
    /// The human release/source page.
    pub source: String,
    /// `archive`, `pip` or `detect_only`.
    pub kind: String,
    /// The per-platform artifacts of an `archive` row.
    #[serde(default)]
    pub artifacts: BTreeMap<String, ArtifactSpec>,
    /// The `pip` row's pin.
    #[serde(default)]
    pub pip: Option<PipSpec>,
    /// The record's adapter argv suffix (the registry owns the DAP suffix; this is the adapter's
    /// own arguments, e.g. `-m debugpy.adapter`).
    #[serde(default)]
    pub args: Vec<String>,
    /// The exact manual instruction (always shown; the only instruction for `detect_only`).
    pub manual: String,
    /// The typed reason for a `detect_only` row.
    #[serde(default)]
    pub reason: Option<String>,
}

impl AdapterSpec {
    /// The artifact for the running platform, if this row has one.
    #[must_use]
    pub fn artifact(&self) -> Option<&ArtifactSpec> {
        self.artifacts.get(platform_key()?)
    }

    /// True when the installer can act on this row on this host.
    #[must_use]
    pub fn installable(&self) -> bool {
        match self.kind.as_str() {
            "archive" => self.artifact().is_some(),
            "pip" => self.pip.is_some(),
            _ => false,
        }
    }
}

/// One downloadable archive.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ArtifactSpec {
    /// The published file name.
    pub file: String,
    /// The pinned URL.
    pub url: String,
    /// The pinned artifact SHA-256 (lowercase hex), verified **before** extraction.
    pub sha256: String,
    /// The exact byte length.
    pub bytes: u64,
    /// `zip` or `tar.gz`.
    pub archive: String,
    /// The member prefixes to extract; empty extracts every regular file.
    #[serde(default)]
    pub members: Vec<String>,
    /// The program, relative to the install root.
    pub program: String,
}

/// The `python -m pip --target` pin for debugpy.
///
/// One **exact wheel** is pinned (the universal `py2.py3-none-any` wheel, which works on every
/// supported platform), so pip installs one artifact whose SHA-256 the shell can state and verify
/// with `--require-hashes`. `--target` keeps the package inside the codedon data directory; nothing
/// is installed system-wide and no administrator is involved.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct PipSpec {
    /// The PyPI package name.
    pub package: String,
    /// The package's `requires_python` floor, for the pre-install interpreter check.
    pub requires_python: String,
    /// The pinned wheel file name.
    pub wheel_file: String,
    /// The pinned wheel URL (files.pythonhosted.org; never a query at runtime).
    pub wheel_url: String,
    /// The wheel's SHA-256, fed to pip's `--require-hashes`.
    pub wheel_sha256: String,
    /// The wheel's byte length (the progress/size display and a sanity bound).
    pub wheel_bytes: u64,
}

impl PipSpec {
    /// The pinned wheel as the one artifact record the install writes.
    #[must_use]
    pub fn artifact(&self) -> ArtifactSpec {
        ArtifactSpec {
            file: self.wheel_file.clone(),
            url: self.wheel_url.clone(),
            sha256: self.wheel_sha256.clone(),
            bytes: self.wheel_bytes,
            archive: "wheel".to_string(),
            members: Vec::new(),
            program: String::new(),
        }
    }
}

/// The parsed manifest.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct Manifest {
    /// The schema.
    pub schema: u32,
    /// When the pins were recorded.
    pub generated: String,
    /// The rows, in display order.
    pub adapters: Vec<AdapterSpec>,
}

impl Manifest {
    /// Parse and validate the embedded manifest.
    pub fn load() -> Result<Self, ManifestError> {
        Self::parse(MANIFEST_JSON)
    }

    /// Parse and validate one manifest document.
    pub fn parse(text: &str) -> Result<Self, ManifestError> {
        let manifest: Self = serde_json::from_str(text)
            .map_err(|error| ManifestError::Malformed(error.to_string()))?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// The row for an id.
    #[must_use]
    pub fn adapter(&self, id: &str) -> Option<&AdapterSpec> {
        self.adapters.iter().find(|adapter| adapter.id == id)
    }

    /// The validation the manifest must pass at load time (a failed manifest is a build bug, not a
    /// user error — the tests assert it and the command reports it as `internal`).
    pub fn validate(&self) -> Result<(), ManifestError> {
        if self.schema != MANIFEST_SCHEMA {
            return Err(ManifestError::UnsupportedSchema(self.schema));
        }
        if self.generated.trim().is_empty() {
            return Err(ManifestError::Invalid {
                id: "<root>".to_string(),
                reason: "generated is empty".to_string(),
            });
        }
        let mut seen = std::collections::BTreeSet::new();
        for adapter in &self.adapters {
            let invalid = |reason: String| ManifestError::Invalid {
                id: adapter.id.clone(),
                reason,
            };
            if adapter.id.trim().is_empty() {
                return Err(invalid("the id is empty".to_string()));
            }
            if !seen.insert(adapter.id.as_str()) {
                return Err(invalid("the id is duplicated".to_string()));
            }
            if !adapter.source.starts_with("https://") {
                return Err(invalid(format!(
                    "the source {:?} is not an https URL",
                    adapter.source
                )));
            }
            if adapter.licence.trim().is_empty() {
                return Err(invalid("the licence is empty".to_string()));
            }
            if adapter.manual.trim().is_empty() {
                return Err(invalid("the manual instruction is empty".to_string()));
            }
            match adapter.kind.as_str() {
                "archive" => {
                    if adapter.artifacts.is_empty() {
                        return Err(invalid("an archive row has no artifacts".to_string()));
                    }
                    for (platform, artifact) in &adapter.artifacts {
                        if !is_platform(platform) {
                            return Err(invalid(format!("unknown platform key {platform:?}")));
                        }
                        validate_artifact(adapter, platform, artifact)?;
                    }
                }
                "pip" => {
                    let Some(pip) = &adapter.pip else {
                        return Err(invalid("a pip row has no pip spec".to_string()));
                    };
                    if pip.package.trim().is_empty() {
                        return Err(invalid("the pip package is empty".to_string()));
                    }
                    if !pip.wheel_url.starts_with("https://") {
                        return Err(invalid(format!(
                            "the pip wheel url {:?} is not https",
                            pip.wheel_url
                        )));
                    }
                    if !is_sha256_hex(&pip.wheel_sha256) {
                        return Err(invalid(format!(
                            "the pip wheel digest {:?} is not a lowercase SHA-256",
                            pip.wheel_sha256
                        )));
                    }
                    if pip.wheel_bytes == 0 || pip.wheel_file.trim().is_empty() {
                        return Err(invalid("the pip wheel pin is incomplete".to_string()));
                    }
                }
                "detect_only" => {
                    if !adapter.artifacts.is_empty() {
                        return Err(invalid(
                            "a detect_only row must not carry an artifact".to_string(),
                        ));
                    }
                    if adapter
                        .reason
                        .as_deref()
                        .map(str::trim)
                        .filter(|reason| !reason.is_empty())
                        .is_none()
                    {
                        return Err(invalid(
                            "a detect_only row needs a typed reason".to_string(),
                        ));
                    }
                }
                other => {
                    return Err(invalid(format!("unknown kind {other:?}")));
                }
            }
        }
        Ok(())
    }
}

fn validate_artifact(
    adapter: &AdapterSpec,
    platform: &str,
    artifact: &ArtifactSpec,
) -> Result<(), ManifestError> {
    let invalid = |reason: String| ManifestError::Invalid {
        id: adapter.id.clone(),
        reason: format!("{platform}: {reason}"),
    };
    if artifact.file.trim().is_empty() {
        return Err(invalid("the file name is empty".to_string()));
    }
    if !artifact.url.starts_with("https://") {
        return Err(invalid(format!("the url {:?} is not https", artifact.url)));
    }
    if !is_sha256_hex(&artifact.sha256) {
        return Err(invalid(format!(
            "the digest {:?} is not a lowercase SHA-256",
            artifact.sha256
        )));
    }
    if artifact.bytes == 0 {
        return Err(invalid("the byte length is zero".to_string()));
    }
    if !matches!(artifact.archive.as_str(), "zip" | "tar.gz") {
        return Err(invalid(format!("unknown archive {:?}", artifact.archive)));
    }
    if artifact.program.trim().is_empty() || artifact.program.contains("..") {
        return Err(invalid(format!("bad program {:?}", artifact.program)));
    }
    if artifact
        .members
        .iter()
        .any(|member| member.is_empty() || member.starts_with('/') || member.contains(".."))
    {
        return Err(invalid("bad member prefix".to_string()));
    }
    Ok(())
}

/// The running host's manifest platform key.
#[must_use]
pub fn platform_key() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("windows-x86_64"),
        ("macos", "aarch64") => Some("darwin-arm64"),
        ("macos", "x86_64") => Some("darwin-x86_64"),
        ("linux", "x86_64") => Some("linux-x86_64"),
        ("linux", "aarch64") => Some("linux-aarch64"),
        _ => None,
    }
}

fn is_platform(key: &str) -> bool {
    matches!(
        key,
        "windows-x86_64" | "darwin-arm64" | "darwin-x86_64" | "linux-x86_64" | "linux-aarch64"
    )
}

/// Lowercase 64-character hex.
#[must_use]
pub fn is_sha256_hex(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::{MANIFEST_JSON, Manifest, platform_key};

    #[test]
    fn the_embedded_manifest_is_valid_and_pins_every_artifact() {
        let manifest = Manifest::load().expect("the committed manifest is valid");
        assert_eq!(manifest.adapters.len(), 5);
        let ids: Vec<&str> = manifest
            .adapters
            .iter()
            .map(|adapter| adapter.id.as_str())
            .collect();
        assert_eq!(ids, vec!["python", "codelldb", "go", "dotnet", "lldb-dap"]);
        for adapter in &manifest.adapters {
            match adapter.kind.as_str() {
                "archive" => {
                    assert!(!adapter.artifacts.is_empty(), "{}", adapter.id);
                    for artifact in adapter.artifacts.values() {
                        assert_eq!(artifact.sha256.len(), 64, "{}", adapter.id);
                        assert!(artifact.bytes > 0);
                    }
                }
                "pip" => {
                    let pip = adapter.pip.as_ref().expect("pip");
                    assert_eq!(pip.package, "debugpy");
                    assert_eq!(pip.wheel_sha256.len(), 64, "one exact wheel is pinned");
                }
                "detect_only" => {
                    assert_eq!(adapter.id, "lldb-dap");
                    assert_eq!(adapter.reason.as_deref(), Some("no_standalone_artifact"));
                    assert!(adapter.manual.contains("xcode-select --install"));
                }
                other => panic!("unexpected kind {other}"),
            }
        }
    }

    #[test]
    fn every_platform_artifact_is_present_for_the_run_targets() {
        let manifest = Manifest::load().expect("manifest");
        // netcoredbg publishes no darwin-x86_64 archive; that platform is honestly unsupported
        // (the row reports `platform_unsupported` there), not silently substituted.
        let expected: &[(&str, &[&str])] = &[
            (
                "codelldb",
                &[
                    "windows-x86_64",
                    "darwin-arm64",
                    "darwin-x86_64",
                    "linux-x86_64",
                    "linux-aarch64",
                ],
            ),
            (
                "go",
                &[
                    "windows-x86_64",
                    "darwin-arm64",
                    "darwin-x86_64",
                    "linux-x86_64",
                    "linux-aarch64",
                ],
            ),
            (
                "dotnet",
                &[
                    "windows-x86_64",
                    "darwin-arm64",
                    "linux-x86_64",
                    "linux-aarch64",
                ],
            ),
        ];
        for (id, platforms) in expected {
            let adapter = manifest.adapter(id).expect(id);
            for platform in *platforms {
                assert!(
                    adapter.artifacts.contains_key(*platform),
                    "{id} has no {platform} artifact"
                );
            }
        }
        // The host this test runs on maps to a supported key (CI is Windows + macOS arm64).
        assert!(platform_key().is_some());
    }

    #[test]
    fn a_manifest_with_a_bad_digest_a_duplicate_id_or_a_detect_only_artifact_is_refused() {
        let base = MANIFEST_JSON.to_string();
        let bad_digest = base.replace(
            "a916e509308dac817732f63ca604a8b93ed29cd16f38a2fa9f0b64ed58e8f51a",
            &"A".repeat(64),
        );
        assert!(Manifest::parse(&bad_digest).is_err());
        let mut value: serde_json::Value = serde_json::from_str(&base).expect("json");
        let rows = value["adapters"].as_array_mut().expect("rows");
        let mut duplicate = rows[0].clone();
        duplicate["id"] = serde_json::json!("lldb-dap");
        rows.push(duplicate);
        assert!(Manifest::parse(&value.to_string()).is_err());
        let mut value: serde_json::Value = serde_json::from_str(&base).expect("json");
        let rows = value["adapters"].as_array_mut().expect("rows");
        let lldb = rows
            .iter_mut()
            .find(|row| row["id"] == "lldb-dap")
            .expect("lldb row");
        lldb["artifacts"] = serde_json::json!({
            "windows-x86_64": {
                "file": "x.zip",
                "url": "https://example.test/x.zip",
                "sha256": "b".repeat(64),
                "bytes": 1,
                "archive": "zip",
                "program": "x.exe",
            }
        });
        assert!(Manifest::parse(&value.to_string()).is_err());
    }

    #[test]
    fn an_artifact_with_a_parent_program_or_a_traversal_member_is_refused() {
        let base: serde_json::Value = serde_json::from_str(MANIFEST_JSON).expect("json");
        for mutate in [
            |artifact: &mut serde_json::Value| {
                artifact["program"] = serde_json::json!("../escape");
            },
            |artifact: &mut serde_json::Value| {
                artifact["members"] = serde_json::json!(["../etc/"]);
            },
            |artifact: &mut serde_json::Value| {
                artifact["url"] = serde_json::json!("http://plain.test/x.zip");
            },
        ] {
            let mut value = base.clone();
            let rows = value["adapters"].as_array_mut().expect("rows");
            let codelldb = rows
                .iter_mut()
                .find(|row| row["id"] == "codelldb")
                .expect("codelldb");
            let artifact = &mut codelldb["artifacts"]["windows-x86_64"];
            mutate(artifact);
            assert!(
                Manifest::parse(&value.to_string()).is_err(),
                "mutation should be refused"
            );
        }
    }
}
