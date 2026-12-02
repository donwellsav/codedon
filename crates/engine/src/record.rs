//! The discovery file, `engine.json`.
//!
//! `engine.json` is a **discovery hint, not an authority**: it tells the shell, the CLI and
//! `codedon-mcp` which loopback port an engine is listening on, where its bearer token lives, and
//! which contract and build it speaks. Liveness is always proven over HTTP (`GET /v1/health`), never
//! inferred from the file, and `pid` is informational — **no code path signals or kills a pid**
//! (research §7.1, architecture E6).
//!
//! The file is written exactly once per engine run, atomically (temp → `fsync` → rename) **after**
//! the listener is bound and **before** the server accepts requests, and it is removed on clean
//! shutdown. A file left behind by a crash is stale by definition; `status`/`doctor` say so and
//! `stop` refuses to treat it as a running engine.

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::process;

use codedon_model::{AbsolutePath, Timestamp};
use serde::{Deserialize, Serialize};

use crate::RECORD_FILE_NAME;

/// The schema facts `engine.json` carries so the shell and support can see the database version
/// without opening SQLite. Step 4 added this field; `engine.json` remains fail-closed on unknown
/// fields (it is our own file, and a shape change is a deliberate edit).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SchemaInfo {
    /// `PRAGMA user_version` after migrations — the newest migration this engine applied.
    pub db_user_version: u32,
}

/// The discovery record (`engine.json`). Exactly these fields; unknown fields fail closed because
/// this is our own file and a shape change is a deliberate edit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EngineRecord {
    /// The listening process id. **Informational only** — nothing signals it.
    pub pid: u32,
    /// The loopback port the engine is bound to (`127.0.0.1:<port>`).
    pub port: u16,
    /// The absolute path of the bearer-token file (`engine.token`, mode `0600` on Unix).
    pub token_path: String,
    /// The wire contract the engine speaks (`v1`).
    pub contract_version: String,
    /// When the engine started (RFC 3339 UTC, milliseconds).
    pub started_at: Timestamp,
    /// The `codedond` package version that wrote the record.
    pub version: String,
    /// The storage schema this run opened (`PRAGMA user_version`). Validated against the binary's
    /// newest migration: a record from a newer database is a shape this build must not trust.
    pub schema: SchemaInfo,
}

impl EngineRecord {
    /// Build a record for this process.
    #[must_use]
    pub fn new(
        port: u16,
        token_path: &AbsolutePath,
        started_at: Timestamp,
        db_user_version: u32,
    ) -> Self {
        Self {
            pid: process::id(),
            port,
            token_path: token_path.as_str().to_string(),
            contract_version: codedon_api::CONTRACT_VERSION.to_string(),
            started_at,
            version: crate::engine_version().to_string(),
            schema: SchemaInfo { db_user_version },
        }
    }

    /// The record path inside a data directory.
    pub fn path(data_dir: &AbsolutePath) -> Result<AbsolutePath, RecordError> {
        data_dir
            .join_component(RECORD_FILE_NAME)
            .map_err(|error| RecordError::Path {
                data_dir: data_dir.as_str().to_string(),
                message: error.to_string(),
            })
    }

    /// The token path as a validated absolute path.
    pub fn token_path(&self) -> Result<AbsolutePath, RecordError> {
        let path = AbsolutePath::parse(&self.token_path).map_err(|error| {
            RecordError::InvalidTokenPath {
                path: self.token_path.clone(),
                message: error.to_string(),
            }
        })?;
        Ok(path)
    }

    /// Parse and validate a record from JSON text.
    pub fn from_json(text: &str) -> Result<Self, RecordError> {
        let record: Self = serde_json::from_str(text).map_err(|error| RecordError::Parse {
            message: error.to_string(),
        })?;
        record.validate()?;
        Ok(record)
    }

    /// Render the record as the exact bytes written to disk (compact JSON + `\n`).
    pub fn to_json(&self) -> Result<Vec<u8>, RecordError> {
        let mut bytes = serde_json::to_vec(self).map_err(|error| RecordError::Serialise {
            message: error.to_string(),
        })?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    fn validate(&self) -> Result<(), RecordError> {
        if self.port == 0 {
            return Err(RecordError::Invalid {
                message: "port is 0; the record does not describe a bound engine".to_string(),
            });
        }
        if self.contract_version.is_empty() {
            return Err(RecordError::Invalid {
                message: "contract_version is empty".to_string(),
            });
        }
        if self.version.is_empty() {
            return Err(RecordError::Invalid {
                message: "version is empty".to_string(),
            });
        }
        if self.schema.db_user_version == 0 {
            return Err(RecordError::Invalid {
                message:
                    "schema.db_user_version is 0; the engine always migrates to at least version 1"
                        .to_string(),
            });
        }
        self.token_path()?;
        Ok(())
    }

    /// Write the record atomically: a sibling temp file, `fsync`, then rename over `engine.json`.
    ///
    /// On Unix the temp file is created `0600` and the parent directory is `fsync`ed after the
    /// rename, so a crash either leaves the old record or the new one — never a torn file.
    pub fn write_atomic(&self, path: &AbsolutePath) -> Result<(), RecordError> {
        let directory = path.parent().ok_or_else(|| RecordError::Invalid {
            message: format!("record path has no parent directory: {path:?}"),
        })?;
        let temp_name = format!("{RECORD_FILE_NAME}.tmp-{}", process::id());
        let temp_path =
            directory
                .join_component(&temp_name)
                .map_err(|error| RecordError::Path {
                    data_dir: directory.as_str().to_string(),
                    message: error.to_string(),
                })?;
        let bytes = self.to_json()?;

        let display = temp_path.to_string();
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let write_result = (|| -> Result<(), io::Error> {
            let mut file = options.open(&display)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            Ok(())
        })();
        if let Err(source) = write_result {
            let _ = std::fs::remove_file(&display);
            return Err(RecordError::Write {
                path: display,
                source,
            });
        }
        let target = path.to_string();
        std::fs::rename(&display, &target).map_err(|source| RecordError::Write {
            path: target.clone(),
            source,
        })?;
        sync_directory(&directory.to_string());
        Ok(())
    }

    /// Read a record, or `Ok(None)` when the file does not exist.
    pub fn read(path: &AbsolutePath) -> Result<Option<Self>, RecordError> {
        let display = path.to_string();
        let text = match std::fs::read_to_string(&display) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(source) => {
                return Err(RecordError::Read {
                    path: display,
                    source,
                });
            }
        };
        Self::from_json(&text)
            .map(Some)
            .map_err(|error| match error {
                RecordError::Parse { message } | RecordError::Invalid { message } => {
                    RecordError::Parse {
                        message: format!("{display}: {message}"),
                    }
                }
                other => other,
            })
    }

    /// Remove the record on clean shutdown. A missing record is not an error.
    pub fn remove(path: &AbsolutePath) -> Result<(), RecordError> {
        let display = path.to_string();
        match std::fs::remove_file(&display) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(source) => Err(RecordError::Write {
                path: display,
                source,
            }),
        }
    }
}

/// Best-effort `fsync` of a directory so a rename is durable (Unix only; Windows has no equivalent
/// that `std` exposes, and `MoveFileEx` flushes metadata with the file's own `fsync`).
fn sync_directory(directory: &str) {
    #[cfg(unix)]
    use std::fs::File;
    #[cfg(unix)]
    {
        if let Ok(handle) = File::open(directory) {
            let _ = handle.sync_all();
        }
    }
    #[cfg(not(unix))]
    {
        let _ = directory;
    }
}

/// Why `engine.json` could not be read, parsed or written.
#[derive(Debug, thiserror::Error)]
pub enum RecordError {
    /// The file exists but is not the record this build understands.
    #[error("engine.json is not a valid engine record: {message}")]
    Parse {
        /// The serde/validation message.
        message: String,
    },
    /// A field is present and typed but semantically impossible.
    #[error("engine.json is invalid: {message}")]
    Invalid {
        /// What is wrong.
        message: String,
    },
    /// The recorded token path is not a valid absolute path.
    #[error("engine.json token_path {path:?} is not a valid absolute path: {message}")]
    InvalidTokenPath {
        /// The value from the record.
        path: String,
        /// The path-algebra message.
        message: String,
    },
    /// The record could not be read.
    #[error("cannot read {path}: {source}")]
    Read {
        /// The record path.
        path: String,
        /// The OS error.
        source: io::Error,
    },
    /// The record could not be written.
    #[error("cannot write {path}: {source}")]
    Write {
        /// The record path.
        path: String,
        /// The OS error.
        source: io::Error,
    },
    /// The record could not be serialised.
    #[error("cannot serialise the engine record: {message}")]
    Serialise {
        /// The serde message.
        message: String,
    },
    /// The record path could not be built from the data directory.
    #[error("cannot build the engine record path under {data_dir:?}: {message}")]
    Path {
        /// The data directory.
        data_dir: String,
        /// The path-algebra message.
        message: String,
    },
}

#[cfg(test)]
mod tests {
    use super::{EngineRecord, RecordError};
    use codedon_model::{AbsolutePath, Timestamp};

    fn temp_dir() -> (tempfile::TempDir, AbsolutePath) {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let path = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("absolute path");
        (temp, path)
    }

    fn stamp() -> Timestamp {
        Timestamp::parse("2026-12-02T11:22:33.123Z").expect("timestamp")
    }

    #[test]
    fn write_read_remove_round_trip() {
        let (temp, data_dir) = temp_dir();
        let record_path = EngineRecord::path(&data_dir).expect("record path");
        assert_eq!(EngineRecord::read(&record_path).expect("read"), None);

        let token_path = data_dir.join_component("engine.token").expect("token path");
        let record = EngineRecord::new(51892, &token_path, stamp(), 1);
        record.write_atomic(&record_path).expect("write");

        let parsed = EngineRecord::read(&record_path)
            .expect("read")
            .expect("present");
        assert_eq!(parsed, record);
        assert_eq!(parsed.port, 51892);
        assert_eq!(parsed.contract_version, codedon_api::CONTRACT_VERSION);
        assert_eq!(parsed.token_path().expect("token path"), token_path);

        // The on-disk form is compact JSON + one newline.
        let text = std::fs::read_to_string(record_path.to_string()).expect("read text");
        assert!(text.ends_with('\n'));
        assert!(!text.contains('\r'));
        assert_eq!(text.matches('\n').count(), 1);

        EngineRecord::remove(&record_path).expect("remove");
        assert!(!temp.path().join("engine.json").exists());
        // Removing twice is fine.
        EngineRecord::remove(&record_path).expect("remove twice");
    }

    #[test]
    fn a_second_write_replaces_the_record_atomically() {
        let (_temp, data_dir) = temp_dir();
        let record_path = EngineRecord::path(&data_dir).expect("record path");
        let token_path = data_dir.join_component("engine.token").expect("token path");
        let mut record = EngineRecord::new(50000, &token_path, stamp(), 1);
        record.write_atomic(&record_path).expect("first");
        record.port = 50001;
        record.write_atomic(&record_path).expect("second");
        let parsed = EngineRecord::read(&record_path)
            .expect("read")
            .expect("present");
        assert_eq!(parsed.port, 50001);
        // No temp files left behind.
        let leftovers: Vec<String> = std::fs::read_dir(_temp.path())
            .expect("read dir")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .to_string()
            })
            .filter(|name| name.contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty(), "temp files left: {leftovers:?}");
    }

    #[test]
    fn unknown_fields_and_bad_values_fail_closed() {
        let (_temp, data_dir) = temp_dir();
        let record_path = EngineRecord::path(&data_dir).expect("record path");
        let token_path = data_dir.join_component("engine.token").expect("token path");
        let record = EngineRecord::new(51892, &token_path, stamp(), 1);
        let text = String::from_utf8(record.to_json().expect("json")).expect("utf8");

        let with_unknown = text.replace('{', "{\"surprise\":1,");
        assert!(matches!(
            EngineRecord::from_json(&with_unknown),
            Err(RecordError::Parse { .. })
        ));
        assert!(EngineRecord::from_json(&text.replace("\"port\":51892", "\"port\":0")).is_err());
        assert!(EngineRecord::from_json("not json").is_err());
        assert!(EngineRecord::from_json("{}").is_err());

        // A corrupt record on disk is an error, not "not running".
        std::fs::write(record_path.to_string(), "{\"pid\":1}").expect("write corrupt");
        assert!(matches!(
            EngineRecord::read(&record_path),
            Err(RecordError::Parse { .. })
        ));
    }

    #[test]
    fn the_record_is_not_the_token() {
        let (_temp, data_dir) = temp_dir();
        let token_path = data_dir.join_component("engine.token").expect("token path");
        let record = EngineRecord::new(51892, &token_path, stamp(), 1);
        let text = String::from_utf8(record.to_json().expect("json")).expect("utf8");
        // The record carries the token *path*, never a secret value.
        assert!(text.contains("engine.token"));
        assert!(!text.contains("token\":\""));
    }

    #[test]
    fn the_record_carries_the_storage_schema_version() {
        let (_temp, data_dir) = temp_dir();
        let token_path = data_dir.join_component("engine.token").expect("token path");
        let record = EngineRecord::new(51892, &token_path, stamp(), 1);
        assert_eq!(record.schema.db_user_version, 1);
        let text = String::from_utf8(record.to_json().expect("json")).expect("utf8");
        // Step 4 added `schema.db_user_version` to the discovery file.
        assert!(
            text.contains("\"schema\":{\"db_user_version\":1}"),
            "{text}"
        );
        assert_eq!(
            EngineRecord::from_json(&text).expect("round trip").schema,
            record.schema
        );
        // A zero version cannot describe a migrated database and fails closed.
        let zero = text.replace("\"db_user_version\":1", "\"db_user_version\":0");
        assert!(matches!(
            EngineRecord::from_json(&zero),
            Err(RecordError::Invalid { .. })
        ));
        // An old record without the field also fails closed (the shape changed deliberately).
        let legacy = text.replace("\"schema\":{\"db_user_version\":1}", "\"schema\":{}");
        assert!(EngineRecord::from_json(&legacy).is_err());
    }
}
