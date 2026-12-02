//! The shell's connection-state vocabulary and the status payload the UI renders.
//!
//! This is the step-6 gate's observable (architecture §14 step 6): the window shows
//! `connecting → ready`, and killing the engine moves it to `restarting` and back without losing
//! the window. The state machine lives in [`super::supervisor`]; this module is its data.
//!
//! Serialization policy (research §10.1: pick one and test it): options are **always present** in
//! this payload and `null` when absent, so the generated TypeScript type is `T | null` and the UI
//! never has to distinguish "missing" from "null". The contract wire types (`codedon-api`) keep
//! their own omit-when-absent rule; this is a shell-local payload, not the wire.

use serde::{Deserialize, Serialize};

/// The shell's view of the engine connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ConnectionState {
    /// Starting, or attaching to an engine that is not answering yet.
    Connecting,
    /// The engine answered `/v1/health` with a `ready`/`degraded` state.
    Ready,
    /// The engine went away; the supervisor is backing off before the next attempt.
    Restarting,
    /// The failure budget is exhausted (or the contract mismatch is fatal): no automatic retries.
    Failed,
}

impl ConnectionState {
    /// The wire name (also the TypeScript value).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Connecting => "connecting",
            Self::Ready => "ready",
            Self::Restarting => "restarting",
            Self::Failed => "failed",
        }
    }
}

/// How the current connection was established.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum EngineSource {
    /// The shell spawned the engine (it owns the child and may stop it).
    Spawned,
    /// A record existed and the engine answered: the shell attached without spawning (the engine
    /// was started by the CLI, a previous window, or a test).
    Attached,
}

/// A short error carried in the status (never the full engine detail — that is in the diagnostics).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct StatusError {
    /// The stable code (engine or shell vocabulary).
    pub code: String,
    /// The human message.
    pub message: String,
    /// Whether the supervisor's next attempt may succeed.
    pub retryable: bool,
}

/// The parts of `GET /v1/health` the status bar and the diagnostics dialog show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct EngineHealthSnapshot {
    /// The `codedond` package version.
    pub engine_version: String,
    /// The engine's lifecycle state (`starting`, `ready`, `degraded`, `stopping`).
    pub engine_state: String,
    /// The wire contract (`v1`).
    pub contract_version: String,
    /// The contract schema revision.
    pub schema_revision: u32,
    /// The storage `PRAGMA user_version` the engine opened.
    pub db_user_version: u32,
    /// The engine's pid (informational; nothing signals it).
    pub pid: u32,
    /// When the engine started (RFC 3339 UTC).
    pub started_at: String,
    /// Milliseconds since `started_at` at the time of the probe.
    #[ts(type = "number")]
    pub uptime_ms: u64,
    /// The resolved data directory, when the engine reports it.
    pub data_dir: Option<String>,
    /// Registered workspaces, when the engine has a live core.
    #[ts(type = "number | null")]
    pub registered_workspaces: Option<u64>,
    /// Open workspaces (live watchers).
    #[ts(type = "number | null")]
    pub open_workspaces: Option<u64>,
    /// Watched roots.
    #[ts(type = "number | null")]
    pub watcher_roots: Option<u64>,
    /// Retained event-ring entries.
    #[ts(type = "number | null")]
    pub ring_entries: Option<u64>,
}

impl EngineHealthSnapshot {
    /// Project a health response into the status snapshot.
    #[must_use]
    pub fn from_health(health: &codedon_api::HealthResponse, db_user_version: u32) -> Self {
        let core = health.core.unwrap_or_default();
        Self {
            engine_version: health.engine.version.clone(),
            engine_state: health.state.as_str().to_string(),
            contract_version: health.contract.version.clone(),
            schema_revision: health.contract.schema_revision,
            db_user_version,
            pid: health.engine.pid.unwrap_or_default(),
            started_at: health.engine.started_at.format(),
            uptime_ms: health.engine.uptime_ms,
            data_dir: health
                .data_dir
                .as_ref()
                .map(|path| path.as_str().to_string()),
            registered_workspaces: health.core.map(|_| core.registered_workspaces),
            open_workspaces: health.core.map(|_| core.open_workspaces),
            watcher_roots: health.core.map(|_| core.watcher_roots),
            ring_entries: health.core.map(|_| core.ring_entries),
        }
    }
}

/// What a support dialog needs when the supervisor gives up (architecture §2.4: one dialog with
/// the log path, the last 20 stderr lines and a Copy diagnostics button — never a silent loop).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct EngineDiagnostics {
    /// The data directory the shell used.
    pub data_dir: String,
    /// The engine's discovery record path.
    pub record_path: String,
    /// The engine log file path, when the engine ever wrote one.
    pub log_path: Option<String>,
    /// The last (at most 20) stderr lines the shell captured.
    pub stderr_tail: Vec<String>,
    /// The engine binary the shell used, when it spawned one.
    pub engine_binary: Option<String>,
    /// The failure count that exhausted the budget (5 in 60 s by default).
    pub failures: u32,
}

/// The complete connection status the UI polls and the supervisor publishes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct EngineStatus {
    /// The connection state.
    pub state: ConnectionState,
    /// How the current connection was made, when there is one.
    pub source: Option<EngineSource>,
    /// The attempt counter inside the current failure budget (0 when healthy).
    pub attempt: u32,
    /// How long until the next automatic attempt, when the supervisor is waiting.
    #[ts(type = "number | null")]
    pub next_retry_in_ms: Option<u64>,
    /// The last failure, when the last attempt failed.
    pub last_error: Option<StatusError>,
    /// The engine health snapshot, when the engine is answering.
    pub health: Option<EngineHealthSnapshot>,
    /// Why a restart is waiting (the idle gate), when one is.
    pub restart_deferred_reason: Option<String>,
    /// Diagnostics, populated when the supervisor gives up.
    pub diagnostics: Option<EngineDiagnostics>,
    /// The contract version this shell implements (shown in the status bar with the engine's).
    pub shell_contract_version: String,
    /// The shell's own version (diagnostics dialog).
    pub shell_version: String,
}

impl EngineStatus {
    /// The initial `connecting` status for a shell that has not attempted a connection yet.
    #[must_use]
    pub fn connecting(data_dir: &std::path::Path) -> Self {
        Self {
            state: ConnectionState::Connecting,
            source: None,
            attempt: 0,
            next_retry_in_ms: None,
            last_error: None,
            health: None,
            restart_deferred_reason: None,
            diagnostics: Some(EngineDiagnostics {
                data_dir: data_dir.to_string_lossy().to_string(),
                record_path: super::record::EngineRecord::path(data_dir)
                    .to_string_lossy()
                    .to_string(),
                log_path: Some(data_dir.join("engine.log").to_string_lossy().to_string()),
                stderr_tail: Vec::new(),
                engine_binary: None,
                failures: 0,
            }),
            shell_contract_version: codedon_api::CONTRACT_VERSION.to_string(),
            shell_version: env!("CARGO_PKG_VERSION").to_string(),
        }
    }

    /// True when the engine is answering and the UI may issue engine commands.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        self.state == ConnectionState::Ready
    }
}

#[cfg(test)]
mod tests {
    use super::{ConnectionState, EngineStatus};

    #[test]
    fn the_state_machine_vocabulary_is_closed() {
        for (state, text) in [
            (ConnectionState::Connecting, "connecting"),
            (ConnectionState::Ready, "ready"),
            (ConnectionState::Restarting, "restarting"),
            (ConnectionState::Failed, "failed"),
        ] {
            assert_eq!(state.as_str(), text);
            assert_eq!(
                serde_json::to_string(&state).expect("json"),
                format!("\"{text}\"")
            );
        }
        assert!(serde_json::from_str::<ConnectionState>("\"unknown\"").is_err());
    }

    #[test]
    fn the_initial_status_is_connecting_and_carries_the_contract_pair() {
        let status = EngineStatus::connecting(std::path::Path::new("/data"));
        assert_eq!(status.state, ConnectionState::Connecting);
        assert!(!status.is_ready());
        assert_eq!(status.shell_contract_version, codedon_api::CONTRACT_VERSION);
        assert!(status.health.is_none());
        let json = serde_json::to_value(&status).expect("json");
        assert_eq!(json["state"], "connecting");
        // Options are always present as null on this payload (the UI type is `T | null`).
        assert!(json["health"].is_null());
        assert!(json["source"].is_null());
    }
}
