//! The **managed-install** directory contract (adapter self-install, `docs/gaps-adapter-install.md`).
//!
//! The shell downloads an adapter on request and extracts it under
//! `<data>/dap/adapters/<id>/<version>/`; this module is the *reader* half the engine and the
//! registry use so a fetched adapter is detected exactly like a user-configured one. Nothing here
//! writes or downloads: the shell is the only installer, and the engine only reads the record the
//! shell leaves behind.
//!
//! # The on-disk contract (schema 1)
//!
//! ```text
//! <data>/dap/adapters/<id>/
//!   <version>/                     # the immutable install root; replaced atomically on update
//!     install.json                 # the record below
//!     ...                          # the archive's members, paths preserved
//!   .staging-<uuid>/               # never detected; incomplete
//!   .old-<uuid>/                   # never detected; being replaced
//! ```
//!
//! `install.json` is the **only** source of truth for a managed install: the directory name alone
//! is not trusted (a half-written or hand-made tree is ignored). The record is written *inside*
//! the staging directory before the atomic rename, so a record can only exist on a complete tree.
//!
//! The engine never verifies the artifact hash again (it has no copy of the artifact); it reports
//! the record's `sha256` so the UI can show the same digest the installer verified. A record whose
//! fields do not validate is ignored with a `dap.install_record_invalid` log line, never guessed.
//!
//! # Why `env`
//!
//! `debugpy` is installed with `python -m pip --target` (research §6): the package lives in a
//! private site directory and is launched through the interpreter that installed it. The record
//! therefore names an **absolute** interpreter as `program` and carries `PYTHONPATH=<site>`. The
//! other three artifacts name a program relative to the install root and no environment.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The record file inside an install root.
pub const INSTALL_RECORD_FILE: &str = "install.json";
/// The record schema this crate reads. A newer schema is ignored (the shell upgrades the record).
pub const INSTALL_SCHEMA: u32 = 1;
/// The `.staging-*` / `.old-*` prefixes the installer uses; a directory starting with `.` is never
/// an install.
const HIDDEN_PREFIX: char = '.';

/// Why a managed-install record was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InstallRecordError {
    /// The file is missing or unreadable.
    #[error("the install record is unreadable: {0}")]
    Unreadable(String),
    /// The file is not JSON or does not match the record shape.
    #[error("the install record is not valid JSON: {0}")]
    Malformed(String),
    /// The record names a schema this crate does not read.
    #[error("the install record schema {0} is not supported")]
    UnsupportedSchema(u32),
    /// The record's id does not match the directory it was found in.
    #[error("the install record names adapter {record:?} but was found under {directory:?}")]
    IdMismatch {
        /// The adapter id the record names.
        record: String,
        /// The adapter id of the directory.
        directory: String,
    },
    /// The artifact digest is not a lowercase 64-character SHA-256.
    #[error("the install record's artifact digest {0:?} is not a SHA-256")]
    BadDigest(String),
    /// The program is not named, or (for a relative program) is not inside the install root.
    #[error("the install record's program {program:?} is not usable: {reason}")]
    BadProgram {
        /// The recorded program.
        program: String,
        /// Why it was refused.
        reason: String,
    },
}

/// The artifact facts the installer verified before extracting.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InstallArtifact {
    /// The artifact file name as published (`codelldb-win32-x64.vsix`, …).
    pub file: String,
    /// The pinned download URL.
    pub url: String,
    /// The pinned SHA-256 (lowercase hex) the installer checked **before** extracting.
    pub sha256: String,
    /// The artifact's byte length (the installer's download size gate).
    pub bytes: u64,
    /// `zip` or `tar.gz`.
    pub archive: String,
}

/// One managed install, as written by the shell installer.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InstallRecord {
    /// The record schema (`1`).
    pub schema: u32,
    /// The registry adapter id (`python`, `codelldb`, `go`, `dotnet`).
    pub id: String,
    /// The pinned adapter version (`1.12.3`, `3.2.0-1092`, …).
    pub version: String,
    /// The adapter's licence label.
    pub licence: String,
    /// Where the artifact came from (the human release page).
    pub source_url: String,
    /// Which artifact was installed (and the digest that was verified).
    pub artifact: InstallArtifact,
    /// The program to spawn: an absolute path (`debugpy`'s interpreter) or a path relative to the
    /// install root (`extension/adapter/codelldb.exe`, `netcoredbg/netcoredbg.exe`, `dlv`).
    pub program: String,
    /// Arguments that belong to the adapter itself (`-m debugpy.adapter`, …).
    #[serde(default)]
    pub args: Vec<String>,
    /// Extra environment the adapter needs (`PYTHONPATH` for a `pip --target` debugpy).
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// When the install finished (RFC 3339 UTC, written by the shell).
    pub installed_at: String,
}

impl InstallRecord {
    /// Parse and validate a record for the given adapter directory name.
    pub fn parse(text: &str, directory_id: &str) -> Result<Self, InstallRecordError> {
        let record: Self = serde_json::from_str(text)
            .map_err(|error| InstallRecordError::Malformed(error.to_string()))?;
        if record.schema != INSTALL_SCHEMA {
            return Err(InstallRecordError::UnsupportedSchema(record.schema));
        }
        if record.id != directory_id {
            return Err(InstallRecordError::IdMismatch {
                record: record.id,
                directory: directory_id.to_string(),
            });
        }
        if record.version.trim().is_empty() || record.version.contains(['/', '\\']) {
            return Err(InstallRecordError::Malformed(format!(
                "version {:?} is not a directory name",
                record.version
            )));
        }
        if !is_sha256_hex(&record.artifact.sha256) {
            return Err(InstallRecordError::BadDigest(record.artifact.sha256));
        }
        if record.program.trim().is_empty() {
            return Err(InstallRecordError::BadProgram {
                program: record.program,
                reason: "the record names no program".to_string(),
            });
        }
        Ok(record)
    }

    /// The spawn program resolved against the install root.
    ///
    /// An absolute recorded program (`debugpy`'s interpreter) is returned as-is; a relative one is
    /// joined to the root and must stay inside it (no `..`, no absolute escape). The caller checks
    /// existence separately, because a missing program is a reportable *unavailable* state rather
    /// than a malformed record.
    pub fn resolve_program(&self, root: &Path) -> Result<PathBuf, InstallRecordError> {
        let candidate = Path::new(&self.program);
        if candidate.is_absolute() {
            return Ok(candidate.to_path_buf());
        }
        let joined = root.join(candidate);
        let normalized = normalize(&joined);
        let normalized_root = normalize(root);
        if !normalized.starts_with(&normalized_root) {
            return Err(InstallRecordError::BadProgram {
                program: self.program.clone(),
                reason: format!("it escapes the install root {}", root.display()),
            });
        }
        Ok(normalized)
    }
}

/// One install found on disk, with its record and resolved program path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedInstall {
    /// The install root (`<data>/dap/adapters/<id>/<version>`).
    pub root: PathBuf,
    /// The validated record.
    pub record: InstallRecord,
    /// The resolved program path (not necessarily existing; the caller probes it).
    pub program: PathBuf,
}

impl ManagedInstall {
    /// The artifact digest the installer verified (`sha256`, lowercase hex).
    #[must_use]
    pub fn digest(&self) -> &str {
        &self.record.artifact.sha256
    }

    /// The pinned version from the record.
    #[must_use]
    pub fn version(&self) -> &str {
        &self.record.version
    }

    /// Extra environment the adapter needs.
    #[must_use]
    pub fn env(&self) -> &BTreeMap<String, String> {
        &self.record.env
    }

    /// The adapter's own arguments.
    #[must_use]
    pub fn args(&self) -> &[String] {
        &self.record.args
    }
}

/// Scan one adapter's directory for the newest **valid** managed install.
///
/// "Newest" is the highest version by numeric component comparison (`3.2.0-1092` > `3.1.9`); an
/// unparsable directory is considered only after every parsable one. A directory without a valid
/// record is never returned, so an interrupted install (a `.staging-*` tree, or a tree whose
/// record was never written) cannot be detected.
#[must_use]
pub fn scan(root: &Path, id: &str) -> Option<ManagedInstall> {
    let base = root.join(id);
    let entries = std::fs::read_dir(&base).ok()?;
    let mut candidates: Vec<(VersionKey, std::path::PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with(HIDDEN_PREFIX) || !entry.path().is_dir() {
            continue;
        }
        candidates.push((VersionKey::parse(&name), entry.path()));
    }
    candidates.sort_by(|left, right| right.0.cmp(&left.0).then(left.1.cmp(&right.1)));
    for (_, directory) in candidates {
        let record_path = directory.join(INSTALL_RECORD_FILE);
        let text = match std::fs::read_to_string(&record_path) {
            Ok(text) => text,
            Err(error) => {
                tracing::warn!(
                    path = %record_path.display(),
                    error = %error,
                    "dap.install_record_unreadable"
                );
                continue;
            }
        };
        let record = match InstallRecord::parse(&text, id) {
            Ok(record) => record,
            Err(error) => {
                tracing::warn!(
                    path = %record_path.display(),
                    error = %error,
                    "dap.install_record_invalid"
                );
                continue;
            }
        };
        let Ok(program) = record.resolve_program(&directory) else {
            continue;
        };
        return Some(ManagedInstall {
            root: directory,
            record,
            program,
        });
    }
    None
}

/// A version ordering key: numeric runs compared numerically, everything else byte-wise.
///
/// `1.12.3` → components `[1, 12, 3]`; `3.2.0-1092` → `[3, 2, 0, 1092]`; a leading `v` is
/// stripped. A directory that is not version-shaped sorts below every version-shaped one.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct VersionKey {
    shape: bool,
    parts: Vec<u64>,
    text: String,
}

impl VersionKey {
    fn parse(raw: &str) -> Self {
        let text = raw.trim_start_matches(['v', 'V']).to_string();
        let mut parts = Vec::new();
        let mut current = String::new();
        for character in text.chars() {
            if character.is_ascii_digit() {
                current.push(character);
            } else if !current.is_empty() {
                if let Ok(value) = current.parse() {
                    parts.push(value);
                }
                current.clear();
            }
        }
        if !current.is_empty()
            && let Ok(value) = current.parse()
        {
            parts.push(value);
        }
        Self {
            shape: !parts.is_empty(),
            parts,
            text,
        }
    }
}

/// Lowercase 64-character hex.
fn is_sha256_hex(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Lexical path normalisation (the installer writes real paths, so this only removes `.`/`..`
/// without touching the filesystem — a missing path must still be judgeable).
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        use std::path::Component;
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{INSTALL_RECORD_FILE, InstallRecord, InstallRecordError, ManagedInstall, scan};

    fn record_json(id: &str, version: &str, program: &str) -> String {
        format!(
            r#"{{"schema":1,"id":"{id}","version":"{version}","licence":"MIT",
            "source_url":"https://example.test/release","artifact":{{"file":"a.zip",
            "url":"https://example.test/a.zip","sha256":"{}","bytes":10,"archive":"zip"}},
            "program":"{program}","args":[],"env":{{}},"installed_at":"2026-12-03T00:00:00.000Z"}}"#,
            "a".repeat(64)
        )
    }

    fn make_install(root: &Path, id: &str, version: &str, program: &str, body: &str) {
        let directory = root.join(id).join(version);
        std::fs::create_dir_all(&directory).expect("create install dir");
        std::fs::write(directory.join(INSTALL_RECORD_FILE), body).expect("write record");
        if !program.is_empty() {
            let path = directory.join(program);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).expect("create program parent");
            }
            std::fs::write(path, b"stub").expect("write program");
        }
    }

    #[test]
    fn a_valid_record_is_found_with_its_digest_and_resolved_program() {
        let temporary = tempfile::tempdir().expect("tempdir");
        make_install(
            temporary.path(),
            "codelldb",
            "1.12.3",
            "extension/adapter/codelldb.exe",
            &record_json("codelldb", "1.12.3", "extension/adapter/codelldb.exe"),
        );
        let install = scan(temporary.path(), "codelldb").expect("install found");
        assert_eq!(install.version(), "1.12.3");
        assert_eq!(install.digest(), "a".repeat(64));
        assert_eq!(
            install.program,
            temporary
                .path()
                .join("codelldb")
                .join("1.12.3")
                .join("extension")
                .join("adapter")
                .join("codelldb.exe")
        );
    }

    #[test]
    fn the_highest_version_wins_and_staging_trees_are_ignored() {
        let temporary = tempfile::tempdir().expect("tempdir");
        make_install(
            temporary.path(),
            "go",
            "1.27.1",
            "dlv",
            &record_json("go", "1.27.1", "dlv"),
        );
        make_install(
            temporary.path(),
            "go",
            "1.27.2",
            "dlv",
            &record_json("go", "1.27.2", "dlv"),
        );
        std::fs::create_dir_all(temporary.path().join("go").join(".staging-deadbeef"))
            .expect("staging");
        std::fs::write(
            temporary
                .path()
                .join("go")
                .join(".staging-deadbeef")
                .join(INSTALL_RECORD_FILE),
            record_json("go", "9.9.9", "dlv"),
        )
        .expect("staging record");
        let install = scan(temporary.path(), "go").expect("install");
        assert_eq!(install.version(), "1.27.2");
    }

    #[test]
    fn an_absolute_program_is_kept_as_is_and_a_relative_escape_is_refused() {
        let temporary = tempfile::tempdir().expect("tempdir");
        let root = temporary.path().join("python").join("1.8.22");
        std::fs::create_dir_all(&root).expect("dir");
        let absolute = record_json("python", "1.8.22", "C:/Python/python.exe");
        let record = InstallRecord::parse(&absolute, "python").expect("record");
        assert_eq!(
            record.resolve_program(&root).expect("program"),
            std::path::PathBuf::from("C:/Python/python.exe")
        );
        let escape = record_json("python", "1.8.22", "../escape.exe");
        let record = InstallRecord::parse(&escape, "python").expect("record");
        assert!(matches!(
            record.resolve_program(&root),
            Err(InstallRecordError::BadProgram { .. })
        ));
    }

    #[test]
    fn a_record_with_a_bad_digest_or_wrong_id_is_refused() {
        let bad_digest =
            record_json("codelldb", "1.12.3", "codelldb").replace(&"a".repeat(64), &"A".repeat(64));
        assert!(matches!(
            InstallRecord::parse(&bad_digest, "codelldb"),
            Err(InstallRecordError::BadDigest(_))
        ));
        let mismatched = record_json("codelldb", "1.12.3", "codelldb");
        assert!(matches!(
            InstallRecord::parse(&mismatched, "go"),
            Err(InstallRecordError::IdMismatch { .. })
        ));
        let forward_schema =
            record_json("codelldb", "1.12.3", "codelldb").replace(r#""schema":1"#, r#""schema":2"#);
        assert!(matches!(
            InstallRecord::parse(&forward_schema, "codelldb"),
            Err(InstallRecordError::UnsupportedSchema(2))
        ));
    }

    #[test]
    fn a_version_without_a_record_is_not_an_install() {
        let temporary = tempfile::tempdir().expect("tempdir");
        make_install(temporary.path(), "dotnet", "3.2.0-1092", "", "");
        assert!(scan(temporary.path(), "dotnet").is_none());
        assert!(scan(temporary.path(), "absent").is_none());
    }

    #[test]
    fn managed_install_exposes_the_record_fields_the_engine_reports() {
        let temporary = tempfile::tempdir().expect("tempdir");
        make_install(
            temporary.path(),
            "dotnet",
            "3.2.0-1092",
            "netcoredbg/netcoredbg.exe",
            &record_json("dotnet", "3.2.0-1092", "netcoredbg/netcoredbg.exe"),
        );
        let install: ManagedInstall = scan(temporary.path(), "dotnet").expect("install");
        assert_eq!(install.version(), "3.2.0-1092");
        assert!(install.env().is_empty());
        assert!(install.args().is_empty());
    }
}
