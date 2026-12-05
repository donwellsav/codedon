//! `GET /v1/health` — engine state, contract identity and process facts.
//!
//! Health is the handshake's observable surface: the UI polls (or streams) it to move between
//! `connecting`, `ready`, `restarting` and `failed` (§14 step 6), and checks
//! [`HealthResponse::contract`] against its generated bindings before trusting any other
//! route. A mismatch is [`crate::ErrorCode::ContractMismatch`], never a silent downgrade.

use serde::{Deserialize, Serialize};

use codedon_model::{AbsolutePath, Timestamp};

pub use crate::contract::ContractInfo;

/// The lifecycle state of the engine process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineState {
    /// Bound and answering, but not fully initialized (migrations, watcher, index warm-up).
    Starting,
    /// Every service is up; every route may be used.
    Ready,
    /// Running but one or more non-critical services are down (the UI shows a banner).
    Degraded,
    /// Shutting down; new requests are refused.
    Stopping,
}

impl EngineState {
    /// The wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Ready => "ready",
            Self::Degraded => "degraded",
            Self::Stopping => "stopping",
        }
    }
}

/// Facts about the engine process itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineInfo {
    /// The engine crate version (`codedond` package version).
    pub version: String,
    /// The listening process id, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    /// When the process started.
    pub started_at: Timestamp,
    /// Milliseconds since `started_at`.
    pub uptime_ms: u64,
}

/// The `codedon-core` counters health exposes (scaffold step 5; schema revision 3).
///
/// The engine fills these from its live core; `doctor` prints them, so a support bundle can show
/// the registry, watcher and event-ring state without reading engine memory (research E38). They
/// are optional so a storage-less/test engine and an older fixture stay valid.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreHealth {
    /// Registered workspaces.
    #[serde(default)]
    pub registered_workspaces: u64,
    /// Open workspaces (live watchers).
    #[serde(default)]
    pub open_workspaces: u64,
    /// Retained event-ring frames.
    #[serde(default)]
    pub ring_entries: u64,
    /// Retained event-ring bytes.
    #[serde(default)]
    pub ring_bytes: u64,
    /// Live SSE subscribers.
    #[serde(default)]
    pub subscribers: u64,
    /// Roots the watcher is following.
    #[serde(default)]
    pub watcher_roots: u64,
    /// True when at least one watched root is degraded or failed.
    #[serde(default)]
    pub watcher_degraded: bool,
}

/// The phase B3 job/check counters (the `codedon-jobs` runner), additive and optional.
///
/// The counters are the live runner's (`RunnerStats`), not a database count: a job that just
/// settled is already reflected, and a restart resets them to zero while the durable rows survive.
/// They are optional so a storage-less test engine and an older fixture stay valid.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobHealth {
    /// Running jobs (children and native runs).
    #[serde(default)]
    pub running: u64,
    /// Jobs waiting for an admission slot.
    #[serde(default)]
    pub queued: u64,
    /// Running cargo checks (the interactive class of the runner).
    #[serde(default)]
    pub running_checks: u64,
}

/// The `GET /v1/health` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthResponse {
    /// Always `true` for a health response (errors use the error envelope).
    pub ok: bool,
    /// Lifecycle state.
    pub state: EngineState,
    /// The contract this engine speaks.
    pub contract: ContractInfo,
    /// Process facts.
    pub engine: EngineInfo,
    /// The resolved data directory, so `doctor`/support can show it. Absent for a
    /// storage-less test engine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_dir: Option<AbsolutePath>,
    /// Core counters, when the engine has a live core (the `doctor` observability surface).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub core: Option<CoreHealth>,
    /// Phase B3 job/check counters, when the engine has a live runner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jobs: Option<JobHealth>,
}

impl HealthResponse {
    /// Build a health response.
    #[must_use]
    pub fn new(state: EngineState, engine: EngineInfo) -> Self {
        Self {
            ok: true,
            state,
            contract: ContractInfo::current(),
            engine,
            data_dir: None,
            core: None,
            jobs: None,
        }
    }

    /// Attach the resolved data directory.
    #[must_use]
    pub fn with_data_dir(mut self, data_dir: AbsolutePath) -> Self {
        self.data_dir = Some(data_dir);
        self
    }

    /// Attach the live core counters.
    #[must_use]
    pub fn with_core(mut self, core: CoreHealth) -> Self {
        self.core = Some(core);
        self
    }

    /// Attach the phase B3 job/check counters.
    #[must_use]
    pub fn with_jobs(mut self, jobs: JobHealth) -> Self {
        self.jobs = Some(jobs);
        self
    }

    /// True when every service is up.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        self.ok && self.state == EngineState::Ready
    }
}

#[cfg(test)]
mod tests {
    use super::{EngineInfo, EngineState, HealthResponse};
    use crate::contract::{CONTRACT_VERSION, ContractInfo, SCHEMA_REVISION};
    use codedon_model::Timestamp;

    fn engine() -> EngineInfo {
        EngineInfo {
            version: "0.1.1".to_string(),
            pid: Some(4242),
            started_at: Timestamp::parse("2026-12-02T11:41:42.000Z").expect("time"),
            uptime_ms: 1_500,
        }
    }

    #[test]
    fn health_carries_the_contract_identity() {
        let health = HealthResponse::new(EngineState::Ready, engine());
        assert!(health.ok);
        assert!(health.is_ready());
        assert_eq!(health.contract.version, CONTRACT_VERSION);
        assert_eq!(health.contract.schema_revision, SCHEMA_REVISION);
        assert_eq!(health.contract, ContractInfo::current());
    }

    #[test]
    fn health_round_trips_and_omits_absent_optional_fields() {
        let health = HealthResponse::new(EngineState::Degraded, engine());
        let json = serde_json::to_string(&health).expect("json");
        assert!(!json.contains("data_dir"));
        let parsed: HealthResponse = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, health);
    }

    #[test]
    fn engine_states_are_a_closed_vocabulary() {
        for (state, text) in [
            (EngineState::Starting, "starting"),
            (EngineState::Ready, "ready"),
            (EngineState::Degraded, "degraded"),
            (EngineState::Stopping, "stopping"),
        ] {
            assert_eq!(state.as_str(), text);
            assert_eq!(
                serde_json::to_string(&state).expect("json"),
                format!("\"{text}\"")
            );
        }
        assert!(serde_json::from_str::<EngineState>("\"unknown\"").is_err());
    }
}
