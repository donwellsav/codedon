//! `codedond doctor` — the observability surface a user or a support engineer actually runs.
//!
//! It prints resolved paths, lock state, discovery-record validity, port, contract pair, log path,
//! platform, and (scaffold step 4) the storage story: the bundled SQLite version and features, the
//! database path and schema version, `PRAGMA quick_check`, `journal_mode`/WAL size (with a
//! TRUNCATE checkpoint when the engine is stopped), the pre-migration snapshots, the crash-draft
//! journal and the clean-shutdown marker. It **never prints a token** (research §10.3). A check
//! that cannot be answered honestly is `info` or `warn`, never a fake `ok`; any `fail` makes the
//! process exit `5`.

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
                    "{} (pid {}, port {}, engine {}, contract {}, schema db v{})",
                    record_path.as_ref().map_or_else(
                        |_| "<unknown>".to_string(),
                        |path| path.as_str().to_string()
                    ),
                    record.pid,
                    record.port,
                    record.version,
                    record.contract_version,
                    record.schema.db_user_version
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
    let mut core_health: Option<codedon_api::CoreHealth> = None;
    match &record {
        Some(record) => {
            let client = EngineClient::new(record.port, Duration::from_secs(2));
            match client.health() {
                Ok(health) => {
                    core_health = health.core;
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

    // 6. Storage: SQLite, the database file and schema, WAL, backups, draft journal, marker.
    checks.extend(storage_checks(&data_dir, lock_held));

    // 6b. Registry: the persisted registrations (`codedon-core`'s startup load reads these rows).
    checks.push(workspace_check(&data_dir));

    // 6c. Core: the live registry/watcher/ring counters the engine reports in `/v1/health`.
    //     Absent when no engine answered; the registry check above still reports the persisted rows.
    match core_health {
        Some(core) => {
            let status = if core.watcher_degraded {
                CheckStatus::Warn
            } else {
                CheckStatus::Ok
            };
            checks.push(Check::new(
                "core",
                status,
                format!(
                    "{} registered / {} open workspace(s); ring {} frame(s) / {} bytes, {} subscriber(s); {} watched root(s){}",
                    core.registered_workspaces,
                    core.open_workspaces,
                    core.ring_entries,
                    bytes_label(core.ring_bytes),
                    core.subscribers,
                    core.watcher_roots,
                    if core.watcher_degraded {
                        " (DEGRADED: a watcher is polling or failed)"
                    } else {
                        ""
                    }
                ),
            ));
        }
        None => checks.push(Check::new(
            "core",
            CheckStatus::Info,
            "not reported: the engine did not answer (a stopped engine has no live counters)",
        )),
    }

    // 7. Log file: path and bounded size.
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

/// The registry check: the persisted workspace rows the engine loads at startup.
///
/// This is read from the database (not from the engine's memory) so it works whether an engine is
/// running or not; the live open/ring/watcher counters are the separate `core` check.
fn workspace_check(data_dir: &codedon_model::AbsolutePath) -> Check {
    let reader = match codedon_storage::db::ReadOnly::open(data_dir) {
        Ok(reader) => reader,
        Err(error) => {
            return Check::new(
                "workspaces",
                CheckStatus::Info,
                format!("not read: {error}"),
            );
        }
    };
    match reader.workspaces() {
        Ok(rows) => {
            let trusted = rows.iter().filter(|row| row.trusted_at.is_some()).count();
            let missing = rows
                .iter()
                .filter(|row| std::fs::metadata(row.root.to_string()).is_err())
                .count();
            let status = if missing > 0 {
                CheckStatus::Warn
            } else {
                CheckStatus::Ok
            };
            Check::new(
                "workspaces",
                status,
                format!(
                    "{} registered, {} trusted{}",
                    rows.len(),
                    trusted,
                    if missing > 0 {
                        format!(", {missing} root(s) MISSING on disk")
                    } else {
                        String::new()
                    }
                ),
            )
        }
        Err(error) => Check::new("workspaces", CheckStatus::Fail, format!("{error}")),
    }
}

fn bytes_label(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

/// The storage half of the report (scaffold step 4): SQLite version, the database and its schema,
/// integrity, the WAL, the pre-migration backups, the draft journal and the clean-shutdown marker.
///
/// A missing database is normal on a fresh install (`info`, not a failure); every check that finds
/// a real inconsistency (`fail`) makes `doctor` exit 5.
fn storage_checks(data_dir: &codedon_model::AbsolutePath, lock_held: bool) -> Vec<Check> {
    let mut checks = Vec::new();

    // SQLite itself: the bundled engine, and the features the storage/index steps need.
    match codedon_storage::db::features() {
        Ok(features) => checks.push(Check::new(
            "sqlite",
            if features.fts5 && features.json {
                CheckStatus::Ok
            } else {
                CheckStatus::Fail
            },
            format!(
                "SQLite {} (bundled), FTS5 {}, JSON {}",
                features.sqlite_version,
                if features.fts5 { "yes" } else { "MISSING" },
                if features.json { "yes" } else { "MISSING" }
            ),
        )),
        Err(error) => checks.push(Check::new("sqlite", CheckStatus::Fail, format!("{error}"))),
    }

    // The database file and the migration ledger.
    let inspection = match codedon_storage::db::inspect(data_dir) {
        Ok(inspection) => inspection,
        Err(error) => {
            checks.push(Check::new(
                "database",
                CheckStatus::Fail,
                format!("{error}"),
            ));
            None
        }
    };
    let latest = codedon_storage::latest_version();
    match &inspection {
        Some(database) => {
            let mut status = CheckStatus::Ok;
            let mut detail = format!(
                "{} (schema v{}, {}, {} migration{})",
                database.path,
                database.user_version,
                bytes_label(database.bytes),
                database.migrations.len(),
                if database.migrations.len() == 1 {
                    ""
                } else {
                    "s"
                }
            );
            if database.user_version > latest {
                status = CheckStatus::Fail;
                detail = format!(
                    "{} has schema v{} but this binary supports at most v{latest}; update codedond",
                    database.path, database.user_version
                );
            } else if database.user_version < latest {
                status = CheckStatus::Warn;
                detail = format!(
                    "{detail}; {} pending migration(s) apply on the next engine start",
                    latest - database.user_version
                );
            }
            checks.push(Check::new("database", status, detail));

            // Integrity: `doctor` is the on-demand tool, so a quick_check is paid here and never
            // on every launch (architecture §10.3: quick_check only after an unclean shutdown).
            match codedon_storage::db::ReadOnly::open(data_dir) {
                Ok(reader) => match reader.quick_check() {
                    Ok(rows) if rows.iter().all(|row| row == "ok") => checks.push(Check::new(
                        "db_integrity",
                        CheckStatus::Ok,
                        "PRAGMA quick_check: ok",
                    )),
                    Ok(rows) => checks.push(Check::new(
                        "db_integrity",
                        CheckStatus::Fail,
                        format!("PRAGMA quick_check: {}", rows.join("; ")),
                    )),
                    Err(error) => checks.push(Check::new(
                        "db_integrity",
                        CheckStatus::Fail,
                        format!("{error}"),
                    )),
                },
                Err(error) => checks.push(Check::new(
                    "db_integrity",
                    CheckStatus::Fail,
                    format!("{error}"),
                )),
            }

            // The WAL: mode and size now, and a TRUNCATE checkpoint when no engine owns the file.
            let wal = codedon_storage::db::wal_bytes(data_dir);
            let mode = database.journal_mode.clone();
            if lock_held {
                checks.push(Check::new(
                    "db_journal",
                    CheckStatus::Ok,
                    format!(
                        "journal_mode {mode}, WAL {} (the running engine checkpoints at shutdown)",
                        bytes_label(wal)
                    ),
                ));
            } else {
                match codedon_storage::checkpoint_if_idle(data_dir) {
                    Ok(checkpoint) if checkpoint.is_complete() => checks.push(Check::new(
                        "db_journal",
                        CheckStatus::Ok,
                        format!(
                            "journal_mode {mode}, WAL {}; checkpoint(TRUNCATE) {checkpoint}",
                            bytes_label(wal)
                        ),
                    )),
                    Ok(checkpoint) => checks.push(Check::new(
                        "db_journal",
                        CheckStatus::Warn,
                        format!("journal_mode {mode}; checkpoint incomplete: {checkpoint}"),
                    )),
                    Err(error) => checks.push(Check::new(
                        "db_journal",
                        CheckStatus::Fail,
                        format!("cannot checkpoint the WAL: {error}"),
                    )),
                }
            }
        }
        None => {
            checks.push(Check::new(
                "database",
                CheckStatus::Info,
                "no codedon.db yet (created on the first engine start)",
            ));
            checks.push(Check::new(
                "db_integrity",
                CheckStatus::Info,
                "not checked: there is no database yet",
            ));
            checks.push(Check::new(
                "db_journal",
                CheckStatus::Info,
                "not checked: there is no database yet",
            ));
        }
    }

    // Pre-migration snapshots (newest two are kept).
    let backups_dir = data_dir.join_component(codedon_storage::BACKUPS_DIR);
    match backups_dir {
        Ok(path) => {
            let snapshots = codedon_storage::migrations::list_snapshots(std::path::Path::new(
                &path.to_string(),
            ));
            if snapshots.is_empty() {
                checks.push(Check::new(
                    "backups",
                    CheckStatus::Info,
                    format!("{} (no pre-migration snapshots yet)", path.as_str()),
                ));
            } else {
                checks.push(Check::new(
                    "backups",
                    CheckStatus::Ok,
                    format!(
                        "{} snapshot(s); newest {}",
                        snapshots.len(),
                        snapshots.last().map_or("<unknown>", String::as_str)
                    ),
                ));
            }
        }
        Err(error) => checks.push(Check::new("backups", CheckStatus::Fail, format!("{error}"))),
    }

    // The crash-draft journal and the clean-shutdown marker.
    let marker_present = codedon_storage::CleanShutdownMarker::new(data_dir)
        .map(|marker| marker.exists())
        .unwrap_or(false);
    checks.push(Check::new(
        "clean_shutdown",
        CheckStatus::Ok,
        if marker_present {
            "clean-shutdown marker present (the last exit was clean)".to_string()
        } else if lock_held {
            "an engine is running (the marker is written at shutdown; absent after a kill)"
                .to_string()
        } else {
            "no marker (first run or an unclean exit; the next start runs PRAGMA quick_check)"
                .to_string()
        },
    ));
    match codedon_storage::DraftJournal::new(data_dir, codedon_storage::DraftCaps::default()) {
        Ok(journal) => match journal.stats() {
            Ok(stats) => {
                let status = if !marker_present && stats.files > 0 && !lock_held {
                    // Drafts exist and the last exit was unclean: the next start will offer them.
                    CheckStatus::Warn
                } else {
                    CheckStatus::Ok
                };
                checks.push(Check::new(
                    "drafts",
                    status,
                    format!(
                        "{} draft file(s) in {} workspace(s), {}",
                        stats.files,
                        stats.workspaces,
                        bytes_label(stats.bytes)
                    ),
                ));
            }
            Err(error) => checks.push(Check::new("drafts", CheckStatus::Fail, format!("{error}"))),
        },
        Err(error) => checks.push(Check::new("drafts", CheckStatus::Fail, format!("{error}"))),
    }

    checks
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
