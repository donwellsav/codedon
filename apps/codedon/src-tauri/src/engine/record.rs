//! The `engine.json` discovery record — a mirror of the engine's own type.
//!
//! The shell cannot depend on the `codedond` crate (that would link the server, its SQLite and its
//! async runtime into the window), so the record is re-declared here with the engine's exact field
//! set and `deny_unknown_fields`. Two mechanisms keep the mirror honest:
//!
//! 1. **A committed fixture captured from a real engine run** (`tests/fixtures/engine.json`) is
//!    parsed by a test; a field added to the engine's record makes the shell's `deny_unknown_fields`
//!    parse fail, so the shell must be updated in the same change.
//! 2. The shell **does not trust** the record: liveness is always proven over HTTP
//!    (`GET /v1/health`), and `pid` is informational. No code path signals or kills a pid
//!    (architecture §2.5).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::EngineError;

/// The discovery file name inside the data directory.
pub const RECORD_FILE_NAME: &str = "engine.json";
/// The token file name inside the data directory (referenced by the record as an absolute path).
pub const TOKEN_FILE_NAME: &str = "engine.token";

/// The storage schema the engine opened, as `engine.json` records it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SchemaInfo {
    /// `PRAGMA user_version` after migrations.
    pub db_user_version: u32,
}

/// The discovery record (`engine.json`). Exactly the engine's fields.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EngineRecord {
    /// The listening process id. Informational only — nothing signals it.
    pub pid: u32,
    /// The loopback port the engine is bound to.
    pub port: u16,
    /// The absolute path of the bearer-token file.
    pub token_path: String,
    /// The wire contract the engine speaks (`v1`).
    pub contract_version: String,
    /// When the engine started (RFC 3339 UTC, milliseconds).
    pub started_at: String,
    /// The `codedond` package version that wrote the record.
    pub version: String,
    /// The storage schema this run opened.
    pub schema: SchemaInfo,
}

impl EngineRecord {
    /// The discovery-record path inside a data directory.
    #[must_use]
    pub fn path(data_dir: &Path) -> PathBuf {
        data_dir.join(RECORD_FILE_NAME)
    }

    /// The token path, resolved against nothing (the engine writes an absolute path).
    #[must_use]
    pub fn token_path(&self) -> PathBuf {
        PathBuf::from(&self.token_path)
    }

    /// Parse and validate a record from JSON text.
    pub fn from_json(text: &str) -> Result<Self, EngineError> {
        let record: Self =
            serde_json::from_str(text).map_err(|error| EngineError::InvalidRecord {
                message: error.to_string(),
            })?;
        record.validate()?;
        Ok(record)
    }

    fn validate(&self) -> Result<(), EngineError> {
        if self.port == 0 {
            return Err(EngineError::InvalidRecord {
                message: "port is 0; the record does not describe a bound engine".to_string(),
            });
        }
        if self.contract_version.is_empty() {
            return Err(EngineError::InvalidRecord {
                message: "contract_version is empty".to_string(),
            });
        }
        if self.token_path.is_empty() {
            return Err(EngineError::InvalidRecord {
                message: "token_path is empty".to_string(),
            });
        }
        Ok(())
    }
}

/// Read the discovery record for a data directory.
///
/// A missing file is [`EngineError::NotRunning`] (no engine has ever run here, or the last one shut
/// down cleanly and removed it); an unreadable or malformed file is
/// [`EngineError::InvalidRecord`] and the supervisor treats it as "stale, try a spawn".
pub fn read(data_dir: &Path) -> Result<EngineRecord, EngineError> {
    let path = EngineRecord::path(data_dir);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(EngineError::NotRunning {
                path: path.to_string_lossy().to_string(),
            });
        }
        Err(error) => {
            return Err(EngineError::InvalidRecord {
                message: format!("cannot read {}: {error}", path.display()),
            });
        }
    };
    EngineRecord::from_json(&text)
}

/// True when a discovery record exists at all (used to decide attach-vs-spawn).
#[must_use]
pub fn exists(data_dir: &Path) -> bool {
    EngineRecord::path(data_dir).is_file()
}

#[cfg(test)]
mod tests {
    use super::EngineRecord;

    const VALID: &str = r#"{
        "pid": 4242,
        "port": 53535,
        "token_path": "C:/Users/dev/AppData/Local/codedon/engine.token",
        "contract_version": "v1",
        "started_at": "2026-12-02T11:41:42.000Z",
        "version": "0.1.0",
        "schema": {"db_user_version": 3}
    }"#;

    #[test]
    fn the_captured_engine_record_fixture_parses() {
        // Captured from a real `codedond` run during scaffold step 6 (`--smoke` data directory):
        // if the engine's record shape gains/renames a field, the shell mirror's
        // `deny_unknown_fields` parse fails here, before any launch.
        let text = include_str!("../../tests/fixtures/engine.json");
        let record = EngineRecord::from_json(text).expect("the captured engine.json parses");
        assert_eq!(record.contract_version, codedon_api::CONTRACT_VERSION);
        assert!(record.port > 0);
        assert_eq!(record.schema.db_user_version, 1);
    }

    #[test]
    fn the_engine_record_parses() {
        let record = EngineRecord::from_json(VALID).expect("record");
        assert_eq!(record.port, 53535);
        assert_eq!(record.contract_version, "v1");
        assert_eq!(record.schema.db_user_version, 3);
    }

    #[test]
    fn unknown_fields_are_refused_so_a_shape_change_is_loud() {
        let with_extra = VALID.replace(
            "\"version\": \"0.1.0\",",
            "\"version\": \"0.1.0\", \"new_field\": 1,",
        );
        assert!(EngineRecord::from_json(&with_extra).is_err());
    }

    #[test]
    fn a_zero_port_is_refused() {
        let broken = VALID.replace("\"port\": 53535", "\"port\": 0");
        let error = EngineRecord::from_json(&broken).expect_err("port 0");
        assert_eq!(error.code(), "engine_record_invalid");
    }

    #[test]
    fn a_missing_contract_version_is_refused() {
        let broken = VALID.replace(
            "\"contract_version\": \"v1\",",
            "\"contract_version\": \"\",",
        );
        assert!(EngineRecord::from_json(&broken).is_err());
    }
}
