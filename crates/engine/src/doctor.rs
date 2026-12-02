//! `codedond doctor` — the observability surface a user or a support engineer actually runs.
//!
//! It prints resolved paths, lock state, discovery-record validity, port, contract pair, log path and
//! platform, and **never a token** (research §10.3). A check that cannot be answered honestly is
//! `info` or `warn`, never a fake `ok`; any `fail` makes the process exit `5`.
//!
//! The report is deliberately engine-local: no database `user_version`, no journal mode and no
//! volume type yet, because those arrive with storage (`codedon-storage`, step 4) and
//! `codedon-platform`. The shape already has room for them.

use std::path::Path;
use std::time::Duration;

use codedon_api::{CONTRACT_VERSION, SCHEMA_REVISION};
use serde::Serialize;

use crate::client::{EngineClient, pretty_json};
use crate::config::LOG_MAX_FILE_BYTES;
use crate::data_dir::{self, DataDirSource};
use crate::error::StartupError;
use crate::lock;
use crate::logging::LOG_FILE_NAME;
use crate::record::EngineRecord;
use crate::token;

/// The status of one doctor check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    /// Working as intended.
    Ok,
    /// Not applicable or not configured yet; not a problem.
    Info,
    /// Works, but something deserves attention.
    Warn,
    /// Broken; `doctor` exits `5`.
    Fail,
}

impl CheckStatus {
    /// The three-letter label used by the human output.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Fail => "fail",
        }
    }

    /// True for [`CheckStatus::Fail`].
    #[must_use]
    pub const fn is_failure(self) -> bool {
        matches!(self, Self::Fail)
    }
}

/// One line of the report.
#[derive(Debug, Clone, Serialize)]
pub struct Check {
    /// Stable machine name (`data_dir`, `lock`, `token`, …).
    pub name: &'static str,
    /// The status.
    pub status: CheckStatus,
    /// Human detail; never a secret.
    pub detail: String,
}

impl Check {
    fn new(name: &'static str, status: CheckStatus, detail: impl Into<String>) -> Self {
        Self {
            name,
            status,
            detail: detail.into(),
        }
    }
}

/// The full doctor report.
#[derive(Debug, Clone, Serialize)]
pub struct DoctorReport {
    /// The engine version printing the report.
    pub engine_version: String,
    /// The contract this build speaks.
    pub contract: ContractPair,
    /// Every check, in output order.
    pub checks: Vec<Check>,
}

/// The contract pair printed by `doctor` and health.
#[derive(Debug, Clone, Serialize)]
pub struct ContractPair {
    /// The wire version (`v1`).
    pub version: String,
    /// The schema revision.
    pub schema_revision: u32,
}

impl DoctorReport {
    /// True when at least one check failed.
    #[must_use]
    pub fn failed(&self) -> bool {
        self.checks.iter().any(|check| check.status.is_failure())
    }

    /// Count the checks with `status`.
    #[must_use]
    pub fn count(&self, status: CheckStatus) -> usize {
        self.checks
            .iter()
            .filter(|check| check.status == status)
            .count()
    }

    /// Render the human report.
    #[must_use]
    pub fn render(&self) -> String {
        let mut text = String::new();
        text.push_str(&format!(
            "codedond doctor — engine {}, contract {} (schema revision {})\n",
            self.engine_version, self.contract.version, self.contract.schema_revision
        ));
        for check in &self.checks {
            text.push_str(&format!(
                "  {:<5} {:<16} {}\n",
                check.status.label(),
                check.name,
                check.detail
            ));
        }
        text.push_str(&format!(
            "{} checks: {} ok, {} info, {} warn, {} failed\n",
            self.checks.len(),
            self.count(CheckStatus::Ok),
            self.count(CheckStatus::Info),
            self.count(CheckStatus::Warn),
            self.count(CheckStatus::Fail)
        ));
        text
    }

    /// Render the report as JSON (`doctor --json`).
    #[must_use]
    pub fn render_json(&self) -> String {
        pretty_json(&serde_json::json!({
            "ok": !self.failed(),
            "engine_version": self.engine_version,
            "contract": self.contract,
            "checks": self.checks,
            "summary": {
                "total": self.checks.len(),
                "ok": self.count(CheckStatus::Ok),
                "info": self.count(CheckStatus::Info),
                "warn": self.count(CheckStatus::Warn),
                "failed": self.count(CheckStatus::Fail),
            },
        }))
    }
}

/// Run every check. Resolution failures are fatal (the report cannot be produced); a bad check is a
/// failed check, not an error.
pub fn run(data_dir_override: Option<&Path>) -> Result<DoctorReport, StartupError> {
    let (data_dir, source) = data_dir::resolve_with_source(data_dir_override)?;
    let mut checks = Vec::new();

    checks.push(Check::new(
        "platform",
        CheckStatus::Ok,
        format!(
            "{} {} ({} and macOS are the supported targets)",
            data_dir::platform_name(),
            data_dir::platform_arch(),
            "Windows"
        ),
    ));

    // 1. The data directory: resolved, created, writable.
    let ensure_result = data_dir::ensure(&data_dir);
    match &ensure_result {
        Ok(()) => checks.push(Check::new(
            "data_dir",
            CheckStatus::Ok,
            format!("{} (source: {})", data_dir.as_str(), source_label(source)),
        )),
        Err(error) => checks.push(Check::new(
            "data_dir",
            CheckStatus::Fail,
            format!("{error}"),
        )),
    }
    if ensure_result.is_ok() {
        checks.push(probe_writable(&data_dir));
    } else {
        checks.push(Check::new(
            "data_dir_writable",
            CheckStatus::Info,
            "not probed: the data directory is not usable",
        ));
    }

    // 2. The single-instance lock.
    let lock_held = match lock::is_held(&data_dir) {
        Ok(held) => {
            checks.push(Check::new(
                "lock",
                CheckStatus::Ok,
                if held {
                    "held by a running engine (single instance is working)"
                } else {
                    "free (no engine owns this data directory)"
                },
            ));
            held
        }
        Err(error) => {
            checks.push(Check::new("lock", CheckStatus::Fail, format!("{error}")));
            false
        }
    };

    // 3. The discovery record.
    let record_path = EngineRecord::path(&data_dir);
    let record = match &record_path {
        Ok(path) => match EngineRecord::read(path) {
            Ok(record) => record,
            Err(error) => {
                checks.push(Check::new("record", CheckStatus::Fail, format!("{error}")));
                None
            }
        },
        Err(error) => {
            checks.push(Check::new("record", CheckStatus::Fail, format!("{error}")));
            None
        }
    };
    match &record {
        Some(record) => {
            checks.push(Check::new(
                "record",
                CheckStatus::Ok,
                format!(
                    "{} (pid {}, port {}, engine {}, contract {})",
                    record_path.as_ref().map_or_else(
                        |_| "<unknown>".to_string(),
                        |path| path.as_str().to_string()
                    ),
                    record.pid,
                    record.port,
                    record.version,
                    record.contract_version
                ),
            ));
            if !lock_held {
                checks.push(Check::new(
                    "record_liveness",
                    CheckStatus::Warn,
                    "engine.json exists but the lock is free: the record is stale (the engine stopped \
                     without cleaning up)",
                ));
            }
        }
        None => checks.push(Check::new(
            "record",
            CheckStatus::Info,
            "no engine.json (no engine is running for this data directory)",
        )),
    }

    // 4. The token file: existence, shape and permissions — never the value.
    let token_path = match &record {
        Some(record) => record.token_path().ok(),
        None => token::token_path(&data_dir).ok(),
    };
    match &token_path {
        Some(path) if std::fs::metadata(path.to_string()).is_ok() => {
            match token::permissions(path) {
                Ok(permissions) if permissions.is_owner_only() => checks.push(Check::new(
                    "token",
                    CheckStatus::Ok,
                    format!("{} ({permissions})", path.as_str()),
                )),
                Ok(permissions) => checks.push(Check::new(
                    "token",
                    CheckStatus::Fail,
                    format!(
                        "{} is not owner-only: {permissions}; the engine rewrites it 0600 on the next start",
                        path.as_str()
                    ),
                )),
                Err(error) => checks.push(Check::new("token", CheckStatus::Fail, format!("{error}"))),
            }
        }
        Some(path) => checks.push(Check::new(
            "token",
            CheckStatus::Info,
            format!(
                "{} does not exist (written on the next engine start)",
                path.as_str()
            ),
        )),
        None => checks.push(Check::new(
            "token",
            CheckStatus::Info,
            "the token path cannot be resolved",
        )),
    }

    // 5. Liveness + contract handshake over HTTP, when a record says an engine should be there.
    match &record {
        Some(record) => {
            let client = EngineClient::new(record.port, Duration::from_secs(2));
            match client.health() {
                Ok(health) => {
                    checks.push(Check::new(
                        "health",
                        CheckStatus::Ok,
                        format!(
                            "127.0.0.1:{} answered: state {}, uptime {} ms",
                            record.port,
                            health.state.as_str(),
                            health.engine.uptime_ms
                        ),
                    ));
                    if health.contract.version == CONTRACT_VERSION {
                        checks.push(Check::new(
                            "contract",
                            CheckStatus::Ok,
                            format!(
                                "engine and codedond both speak {CONTRACT_VERSION} (schema revision {})",
                                health.contract.schema_revision
                            ),
                        ));
                    } else {
                        checks.push(Check::new(
                            "contract",
                            CheckStatus::Fail,
                            format!(
                                "engine speaks {} but this binary speaks {CONTRACT_VERSION}",
                                health.contract.version
                            ),
                        ));
                    }
                }
                Err(error) => {
                    checks.push(Check::new("health", CheckStatus::Fail, format!("{error}")));
                    checks.push(Check::new(
                        "contract",
                        CheckStatus::Info,
                        "not checked: the engine did not answer",
                    ));
                }
            }
        }
        None => {
            checks.push(Check::new(
                "health",
                CheckStatus::Info,
                "not running (no engine.json)",
            ));
            checks.push(Check::new(
                "contract",
                CheckStatus::Ok,
                format!(
                    "this binary speaks {CONTRACT_VERSION} (schema revision {SCHEMA_REVISION})"
                ),
            ));
        }
    }

    // 6. Log file: path and bounded size.
    match data_dir.join_component(LOG_FILE_NAME) {
        Ok(path) => {
            let display = path.to_string();
            match std::fs::metadata(&display) {
                Ok(metadata) if metadata.len() > LOG_MAX_FILE_BYTES / 2 => checks.push(Check::new(
                    "log",
                    CheckStatus::Warn,
                    format!(
                        "{} is {} bytes; rotation keeps at most {} MiB per file",
                        path.as_str(),
                        metadata.len(),
                        LOG_MAX_FILE_BYTES / (1024 * 1024)
                    ),
                )),
                Ok(_) => checks.push(Check::new(
                    "log",
                    CheckStatus::Ok,
                    format!("{} (bounded, rotating)", path.as_str()),
                )),
                Err(_) => checks.push(Check::new(
                    "log",
                    CheckStatus::Info,
                    format!("{} does not exist yet", path.as_str()),
                )),
            }
        }
        Err(error) => checks.push(Check::new("log", CheckStatus::Fail, format!("{error}"))),
    }

    Ok(DoctorReport {
        engine_version: crate::engine_version().to_string(),
        contract: ContractPair {
            version: CONTRACT_VERSION.to_string(),
            schema_revision: SCHEMA_REVISION,
        },
        checks,
    })
}

fn source_label(source: DataDirSource) -> &'static str {
    source.as_str()
}

fn probe_writable(data_dir: &codedon_model::AbsolutePath) -> Check {
    let Ok(path) = data_dir.join_component("doctor.probe") else {
        return Check::new(
            "data_dir_writable",
            CheckStatus::Fail,
            "cannot build the probe path",
        );
    };
    let display = path.to_string();
    match std::fs::write(&display, b"probe") {
        Ok(()) => {
            let _ = std::fs::remove_file(&display);
            Check::new("data_dir_writable", CheckStatus::Ok, "writable")
        }
        Err(error) => Check::new(
            "data_dir_writable",
            CheckStatus::Fail,
            format!("cannot write to the data directory: {error}"),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::{Check, CheckStatus, ContractPair, DoctorReport};

    fn report() -> DoctorReport {
        DoctorReport {
            engine_version: "0.1.0".to_string(),
            contract: ContractPair {
                version: "v1".to_string(),
                schema_revision: 2,
            },
            checks: vec![
                Check::new("platform", CheckStatus::Ok, "windows x86_64"),
                Check::new("record", CheckStatus::Info, "none"),
                Check::new("token", CheckStatus::Warn, "absent"),
            ],
        }
    }

    #[test]
    fn a_report_without_failures_is_healthy() {
        let report = report();
        assert!(!report.failed());
        assert_eq!(report.count(CheckStatus::Ok), 1);
        assert_eq!(report.count(CheckStatus::Info), 1);
        assert_eq!(report.count(CheckStatus::Warn), 1);
        assert_eq!(report.count(CheckStatus::Fail), 0);
    }

    #[test]
    fn any_failure_makes_the_report_fail() {
        let mut report = report();
        report
            .checks
            .push(Check::new("health", CheckStatus::Fail, "refused"));
        assert!(report.failed());
        assert_eq!(report.count(CheckStatus::Fail), 1);
    }

    #[test]
    fn the_human_and_json_forms_carry_no_secret() {
        let report = report();
        let human = report.render();
        assert!(human.contains("codedond doctor"));
        assert!(human.contains("platform"));
        assert!(!human.to_lowercase().contains("bearer "));

        let json = report.render_json();
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("json");
        assert_eq!(parsed["ok"], true);
        assert_eq!(parsed["contract"]["version"], "v1");
        assert_eq!(parsed["summary"]["total"], 3);
    }
}
