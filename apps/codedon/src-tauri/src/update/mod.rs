//! The update state machine, its `UpdateStatus` contract, configuration and local state.
//!
//! The **network** path (the Tauri updater plugin) lives in `commands/update.rs`; this module owns
//! everything that can be decided without IO, which is most of the risk:
//!
//! * the status contract the About/Settings rows render (B6 designed it, B7 fills it);
//! * the static feed's extra fields, platform selection, version/downgrade guard, rollout cohort and
//!   security-minimum rule ([`feed`]);
//! * the two verification layers ([`verify`]) — minisign and the OS publisher check;
//! * the local state file (`run/cohort.json`, `<root>/update/previous.json`) and its bounds;
//! * the install idle-gate rule.
//!
//! The user-visible rules, in order:
//!
//! 1. `unconfigured` has **no button** (no dead control).
//! 2. Checking never installs; downloading and installing are separate explicit actions.
//! 3. An install is refused while the engine is busy or a terminal session is live, with the reason
//!    in the error details; `force` is an explicit second action that names the cost.
//! 4. A failed check is not "up to date": the state is `failed` with a stable code.
//! 5. A downgrade is never offered (`allowDowngrades: false` in the plugin *and* a local check).

pub mod feed;
pub mod verify;

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::paths::AppPaths;

/// The shell's current channel (a feed field; switching is an explicit user action).
pub const DEFAULT_CHANNEL: &str = "stable";

/// The per-install release-note channel metadata shipped in `update.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateMeta {
    /// The channel this build follows.
    pub channel: String,
    /// Accepted publisher names (Windows Authenticode subject CNs / macOS signer identities).
    #[serde(default)]
    pub publishers: Vec<String>,
    /// The pinned macOS Team ID, when known.
    #[serde(default)]
    pub team_id: Option<String>,
    /// Require a notarization ticket on macOS.
    #[serde(default)]
    pub require_notarization: bool,
    /// A human note shown when the updater is unconfigured (honesty: name what is missing).
    #[serde(default)]
    pub unconfigured_note: Option<String>,
}

impl Default for UpdateMeta {
    fn default() -> Self {
        Self {
            channel: DEFAULT_CHANNEL.to_string(),
            publishers: vec!["codedon contributors".to_string()],
            team_id: None,
            require_notarization: true,
            unconfigured_note: None,
        }
    }
}

/// A typed update failure. `code` is a stable string the UI maps and the tests assert.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("{code}: {message}")]
pub struct UpdateFailure {
    /// The stable error code.
    pub code: String,
    /// The human message (never a URL with a query string).
    pub message: String,
}

impl UpdateFailure {
    /// Build a failure.
    #[must_use]
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }

    /// The `unconfigured` failure: no feed, no updater.
    #[must_use]
    pub fn unconfigured(reason: impl Into<String>) -> Self {
        Self::new("update_not_configured", reason)
    }
}

/// The update status the About row and the Settings update section render.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum UpdateStatus {
    /// This build has no update feed/key. The UI shows the reason and **no button**.
    Unconfigured {
        /// The running shell version.
        current_version: String,
        /// Why updates are not configured.
        reason: String,
    },
    /// No update announced (or the last check found none). Offers "Check for updates".
    Idle {
        /// The running shell version.
        current_version: String,
        /// The available version, when the last check announced one that was held by rollout.
        #[serde(skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        available_version: Option<String>,
    },
    /// A newer release is offered. Offers "Download".
    Available {
        /// The running shell version.
        current_version: String,
        /// The available version.
        available_version: String,
        /// Release notes.
        #[serde(skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        notes: Option<String>,
        /// True when the feed's `min_supported_version` requires this release.
        #[ts(type = "boolean")]
        required: bool,
    },
    /// The artifact is downloading; `received`/`total` are bytes (total unknown ⇒ absent).
    Downloading {
        /// The running shell version.
        current_version: String,
        /// The version being downloaded.
        available_version: String,
        /// Bytes received so far.
        #[ts(type = "number")]
        received: u64,
        /// Total bytes, when the server sent a length.
        #[serde(skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        #[ts(type = "number")]
        total: Option<u64>,
    },
    /// The artifact is downloaded, both signatures verified, and the device is idle-eligible.
    /// Offers "Restart to update".
    Ready {
        /// The running shell version.
        current_version: String,
        /// The version on disk.
        available_version: String,
        /// What the platform check learned (recorded, shown in the log/doctor, not a claim).
        signer: Option<String>,
    },
    /// A check/download/install failed. The UI shows the code and message; `retryable` decides
    /// whether a "Try again" control is honest.
    Failed {
        /// The running shell version.
        current_version: String,
        /// The typed failure code.
        code: String,
        /// The failure message.
        message: String,
        /// True when retrying the same action can plausibly succeed.
        #[ts(type = "boolean")]
        retryable: bool,
    },
}

impl UpdateStatus {
    /// The running version the status names.
    #[must_use]
    pub fn current_version(&self) -> &str {
        match self {
            Self::Unconfigured {
                current_version, ..
            }
            | Self::Idle {
                current_version, ..
            }
            | Self::Available {
                current_version, ..
            }
            | Self::Downloading {
                current_version, ..
            }
            | Self::Ready {
                current_version, ..
            }
            | Self::Failed {
                current_version, ..
            } => current_version,
        }
    }

    /// True when the status means "there is a downloaded, verified artifact".
    #[must_use]
    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready { .. })
    }

    /// The stable UI state name.
    #[must_use]
    pub fn state(&self) -> &'static str {
        match self {
            Self::Unconfigured { .. } => "unconfigured",
            Self::Idle { .. } => "idle",
            Self::Available { .. } => "available",
            Self::Downloading { .. } => "downloading",
            Self::Ready { .. } => "ready",
            Self::Failed { .. } => "failed",
        }
    }
}

/// The update configuration: where the feed is, what key signs it, and who the platform signer must
/// be. Everything credential-shaped stays out of the repository: the pubkey is public, the
/// endpoints come from the (release-overlay) Tauri config.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateConfig {
    /// The feed endpoints (empty = unconfigured).
    pub endpoints: Vec<String>,
    /// The minisign public key (base64 of the public-key text).
    pub pubkey: String,
    /// The channel this build follows.
    pub channel: String,
    /// Accepted publisher names.
    pub publishers: Vec<String>,
    /// The pinned macOS Team ID.
    pub team_id: Option<String>,
    /// Require a notarization ticket on macOS.
    pub require_notarization: bool,
    /// The running version (from Tauri's package info, i.e. the same source the installer used).
    pub current_version: String,
    /// The local rollout bucket (0..99).
    pub cohort: u8,
    /// A note shown when unconfigured.
    pub note: Option<String>,
}

impl UpdateConfig {
    /// True when a feed and a public key are configured.
    #[must_use]
    pub fn is_configured(&self) -> bool {
        !self.endpoints.is_empty() && !self.pubkey.trim().is_empty()
    }

    /// The unconfigured reason, naming exactly what is missing.
    #[must_use]
    pub fn unconfigured_reason(&self) -> String {
        let mut missing = Vec::new();
        if self.endpoints.is_empty() {
            missing.push("no update feed endpoint is configured");
        }
        if self.pubkey.trim().is_empty() {
            missing.push("no update signing public key is configured");
        }
        let base = missing.join("; ");
        match self.note.as_deref() {
            Some(note) if !note.trim().is_empty() => format!("{base}. {note}"),
            _ => format!("{base}. This build cannot check for updates."),
        }
    }

    /// The status this configuration starts in.
    #[must_use]
    pub fn initial_status(&self) -> UpdateStatus {
        if self.is_configured() {
            UpdateStatus::Idle {
                current_version: self.current_version.clone(),
                available_version: None,
            }
        } else {
            UpdateStatus::Unconfigured {
                current_version: self.current_version.clone(),
                reason: self.unconfigured_reason(),
            }
        }
    }
}

/// The result of one check that the state machine records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckOutcome {
    /// Up to date.
    UpToDate,
    /// Held by the rollout (shown honestly, with no download control).
    Held {
        /// The announced version.
        version: String,
        /// The rollout percent.
        rollout: Option<u8>,
    },
    /// Offered.
    Available {
        /// The announced version.
        version: String,
        /// Release notes.
        notes: Option<String>,
        /// Required by the security minimum.
        required: bool,
    },
    /// Failed.
    Failed(UpdateFailure),
}

/// The pending artifact while it is downloaded and verified. The plugin's `Update` is kept so
/// `install` can run its own signed-version check again over exactly the bytes we verified.
pub struct Pending {
    /// The plugin update handle.
    pub update: tauri_plugin_updater::Update,
    /// The parsed feed.
    pub manifest: feed::FeedManifest,
    /// The selected platform entry.
    pub platform: feed::SelectedPlatform,
    /// The verified bytes.
    pub bytes: Option<Vec<u8>>,
    /// The platform facts from `codedon-osverify`.
    pub facts: Option<verify::PlatformFacts>,
    /// The on-disk copy (for the audit/rollback record).
    pub path: Option<PathBuf>,
}

impl std::fmt::Debug for Pending {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Pending")
            .field("version", &self.update.version)
            .field("platform", &self.platform.key)
            .field("bytes", &self.bytes.as_ref().map(Vec::len))
            .field("facts", &self.facts)
            .field("path", &self.path)
            .finish()
    }
}

/// The managed update state: the status contract plus at most one pending artifact.
pub struct UpdateState {
    config: UpdateConfig,
    status: Mutex<UpdateStatus>,
    pending: Mutex<Option<Pending>>,
}

impl std::fmt::Debug for UpdateState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("UpdateState")
            .field("config", &self.config)
            .field("status", &self.status())
            .finish()
    }
}

impl UpdateState {
    /// Build the state from a configuration.
    #[must_use]
    pub fn new(config: UpdateConfig) -> Self {
        let status = config.initial_status();
        Self {
            config,
            status: Mutex::new(status),
            pending: Mutex::new(None),
        }
    }

    /// The configuration.
    #[must_use]
    pub fn config(&self) -> &UpdateConfig {
        &self.config
    }

    /// The current status.
    #[must_use]
    pub fn status(&self) -> UpdateStatus {
        self.status
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }

    fn set_status(&self, status: UpdateStatus) -> UpdateStatus {
        let mut guard = self
            .status
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        *guard = status.clone();
        status
    }

    /// Record a check outcome and return the status it produced.
    #[must_use]
    pub fn record_check(&self, outcome: CheckOutcome) -> UpdateStatus {
        let current = self.config.current_version.clone();
        let status = match outcome {
            CheckOutcome::UpToDate => UpdateStatus::Idle {
                current_version: current,
                available_version: None,
            },
            CheckOutcome::Held { version, .. } => UpdateStatus::Idle {
                current_version: current,
                available_version: Some(version),
            },
            CheckOutcome::Available {
                version,
                notes,
                required,
            } => UpdateStatus::Available {
                current_version: current,
                available_version: version,
                notes,
                required,
            },
            CheckOutcome::Failed(failure) => UpdateStatus::Failed {
                current_version: current,
                code: failure.code,
                message: failure.message,
                retryable: true,
            },
        };
        self.set_status(status)
    }

    /// Store an offered update and return the `available` status.
    ///
    /// The pending handle is kept until the download starts so the About row can offer "Download"
    /// without re-checking the feed.
    pub fn offer(&self, pending: Pending, notes: Option<String>) -> UpdateStatus {
        let version = pending.update.version.clone();
        let required = pending.manifest.below_minimum(&self.config.current_version);
        *self
            .pending
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = Some(pending);
        self.set_status(UpdateStatus::Available {
            current_version: self.config.current_version.clone(),
            available_version: version,
            notes,
            required,
        })
    }

    /// Take the offered artifact and move the status to `downloading`.
    pub fn take_pending_for_download(&self) -> Option<Pending> {
        let mut guard = self
            .pending
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let pending = guard.take()?;
        let version = pending.update.version.clone();
        *self
            .status
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = UpdateStatus::Downloading {
            current_version: self.config.current_version.clone(),
            available_version: version,
            received: 0,
            total: None,
        };
        Some(pending)
    }

    /// True when an offered artifact is waiting to be downloaded.
    #[must_use]
    pub fn has_pending(&self) -> bool {
        self.pending
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .is_some()
    }

    /// Load the configuration from the Tauri config (plugin section + the compiled `update.json`
    /// metadata) and the local cohort.
    #[must_use]
    pub fn load(app: &tauri::AppHandle, paths: &AppPaths) -> Self {
        let plugin = app
            .config()
            .plugins
            .0
            .get("updater")
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        let endpoints = plugin
            .get("endpoints")
            .and_then(|value| value.as_array())
            .map(|array| {
                array
                    .iter()
                    .filter_map(|value| value.as_str().map(str::to_string))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let pubkey = plugin
            .get("pubkey")
            .and_then(|value| value.as_str())
            .unwrap_or_default()
            .to_string();
        let meta: UpdateMeta = serde_json::from_str(include_str!("../../update.json"))
            .unwrap_or_else(|_| UpdateMeta::default());
        let local = LocalUpdateState::load_or_create(paths);
        let config = UpdateConfig {
            endpoints,
            pubkey,
            channel: meta.channel,
            publishers: meta.publishers,
            team_id: meta.team_id,
            require_notarization: meta.require_notarization,
            current_version: app.package_info().version.to_string(),
            cohort: local.cohort,
            note: meta.unconfigured_note,
        };
        Self::new(config)
    }

    /// Update the download progress (called from the plugin's chunk callback).
    pub fn set_progress(&self, received: u64, total: Option<u64>) -> UpdateStatus {
        let current = self.status();
        let (available_version, current_version) = match &current {
            UpdateStatus::Downloading {
                current_version,
                available_version,
                ..
            } => (available_version.clone(), current_version.clone()),
            _ => (
                self.config.current_version.clone(),
                self.config.current_version.clone(),
            ),
        };
        self.set_status(UpdateStatus::Downloading {
            current_version,
            available_version,
            received,
            total,
        })
    }

    /// Mark the verified bytes ready.
    pub fn mark_ready(
        &self,
        bytes: Vec<u8>,
        facts: verify::PlatformFacts,
        path: PathBuf,
    ) -> UpdateStatus {
        let (version, signer) = {
            let mut guard = self
                .pending
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            let Some(pending) = guard.as_mut() else {
                return self.fail(UpdateFailure::new(
                    "update_state_invalid",
                    "no download is pending; start the download again",
                ));
            };
            pending.bytes = Some(bytes);
            pending.facts = Some(facts.clone());
            pending.path = Some(path);
            (pending.update.version.clone(), facts.publisher)
        };
        self.set_status(UpdateStatus::Ready {
            current_version: self.config.current_version.clone(),
            available_version: version,
            signer,
        })
    }

    /// Record a failure and discard the pending artifact (a failed verification must not leave bytes
    /// that a later install could use).
    #[must_use]
    pub fn fail(&self, failure: UpdateFailure) -> UpdateStatus {
        if let Some(pending) = self
            .pending
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
            && let Some(path) = pending.path
        {
            let _ = std::fs::remove_file(&path);
        }
        self.set_status(UpdateStatus::Failed {
            current_version: self.config.current_version.clone(),
            code: failure.code,
            message: failure.message,
            retryable: true,
        })
    }

    /// Take the pending artifact's install inputs, if one is ready.
    pub fn take_ready(&self) -> Option<(tauri_plugin_updater::Update, Vec<u8>)> {
        let mut guard = self
            .pending
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let pending = guard.take()?;
        let bytes = pending.bytes?;
        Some((pending.update, bytes))
    }

    /// Discard any pending download and return to idle.
    pub fn cancel(&self) -> UpdateStatus {
        if let Some(pending) = self
            .pending
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
            && let Some(path) = pending.path
        {
            let _ = std::fs::remove_file(&path);
        }
        let idle = UpdateStatus::Idle {
            current_version: self.config.current_version.clone(),
            available_version: None,
        };
        self.set_status(idle)
    }

    /// Mark the install as started. The process normally exits from here (Windows NSIS / macOS
    /// bundle swap + relaunch), so this status is only visible if the installer refuses to start.
    pub fn mark_installing(&self) -> UpdateStatus {
        self.set_status(UpdateStatus::Downloading {
            current_version: self.config.current_version.clone(),
            available_version: self.config.current_version.clone(),
            received: 0,
            total: None,
        })
    }
}

/// The local update state file (`run/update.json`): the cohort and the last check time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalUpdateState {
    /// Schema tag.
    pub schema: String,
    /// The stable local rollout bucket (0..99), generated once.
    pub cohort: u8,
    /// Unix milliseconds of the last completed check.
    #[serde(default)]
    pub last_check_ms: Option<u64>,
}

/// The local-state schema tag.
pub const LOCAL_STATE_SCHEMA: &str = "update-state/1";

impl LocalUpdateState {
    /// Load the state or create one with a fresh random cohort.
    ///
    /// Entropy failure is not fatal: a clock-derived bucket is still uniform enough for a rollout,
    /// is local-only and is not an identifier, and the honest fallback is recorded in the file.
    #[must_use]
    pub fn load_or_create(paths: &AppPaths) -> Self {
        let path = paths.run.join("update.json");
        if let Ok(raw) = std::fs::read_to_string(&path)
            && let Ok(state) = serde_json::from_str::<Self>(&raw)
            && state.schema == LOCAL_STATE_SCHEMA
        {
            return state;
        }
        let cohort = getrandom::u32()
            .map(|value| (value % 100) as u8)
            .unwrap_or_else(|_| {
                let nanos = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|duration| duration.subsec_nanos())
                    .unwrap_or(0);
                (nanos % 100) as u8
            });
        let state = Self {
            schema: LOCAL_STATE_SCHEMA.to_string(),
            cohort,
            last_check_ms: None,
        };
        let _ = state.save(paths);
        state
    }

    /// Persist the state through a temp file + rename.
    pub fn save(&self, paths: &AppPaths) -> std::io::Result<()> {
        let path = paths.run.join("update.json");
        let temporary = paths.run.join("update.json.tmp");
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        std::fs::write(&temporary, bytes)?;
        std::fs::rename(&temporary, path)
    }

    /// Record that a check completed at `now_ms`.
    pub fn record_check(&mut self, paths: &AppPaths, now_ms: u64) {
        self.last_check_ms = Some(now_ms);
        let _ = self.save(paths);
    }
}

/// True when a check is due: never checked, or the last check is at least `interval_ms` ago.
#[must_use]
pub fn check_due(last_check_ms: Option<u64>, now_ms: u64, interval_ms: u64) -> bool {
    match last_check_ms {
        None => true,
        Some(last) => now_ms.saturating_sub(last) >= interval_ms,
    }
}

/// The default automatic-check interval (24 h). The B7 build only checks on an explicit action; the
/// value is recorded and the cadence rule is unit-tested for the automatic path.
pub const CHECK_INTERVAL_MS: u64 = 24 * 60 * 60 * 1000;

/// The install idle gate: an install may proceed only when the engine reports idle **and** no
/// terminal session is live, unless the caller explicitly forced it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdleGate {
    /// True when the engine's activity gate is open (no agent turn/job lease).
    pub engine_idle: bool,
    /// The number of live terminal sessions.
    pub live_sessions: usize,
}

impl IdleGate {
    /// True when an install may proceed without the force flag.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.engine_idle && self.live_sessions == 0
    }

    /// The reason an install is deferred, or `None` when it is open.
    #[must_use]
    pub fn deferred_reason(&self) -> Option<String> {
        if self.is_open() {
            return None;
        }
        let mut reasons = Vec::new();
        if !self.engine_idle {
            reasons.push("the engine has active work".to_string());
        }
        if self.live_sessions > 0 {
            reasons.push(format!(
                "{} live terminal session(s); agent CLIs keep running, but the shell restart detaches them",
                self.live_sessions
            ));
        }
        Some(reasons.join("; "))
    }
}

/// Where a downloaded artifact is written before verification/installation.
#[must_use]
pub fn download_path(paths: &AppPaths, version: &str, url: &str) -> PathBuf {
    let file = url
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty() && !name.contains('?'))
        .unwrap_or("codedon-update.bin");
    let file = file.split('?').next().unwrap_or(file);
    paths.update.join(version).join(file)
}

/// The previous-download record (`<root>/update/previous.json`) used for the support/rollback story.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviousDownload {
    /// Schema tag.
    pub schema: String,
    /// The version that was attempted.
    pub version: String,
    /// The artifact path (inside the data root).
    pub path: String,
    /// The artifact SHA-256.
    pub sha256: String,
    /// The platform signer facts (recorded, not a claim).
    pub signer: Option<String>,
    /// Unix milliseconds.
    pub at_ms: u64,
}

impl PreviousDownload {
    /// Record a verified download (best effort; a failure to write is logged by the caller).
    pub fn record(
        paths: &AppPaths,
        version: &str,
        path: &Path,
        sha256: &str,
        signer: Option<String>,
        at_ms: u64,
    ) -> std::io::Result<()> {
        let record = Self {
            schema: "update-previous/1".to_string(),
            version: version.to_string(),
            path: path.to_string_lossy().into_owned(),
            sha256: sha256.to_string(),
            signer,
            at_ms,
        };
        let destination = paths.update.join("previous.json");
        let temporary = paths.update.join("previous.json.tmp");
        let bytes = serde_json::to_vec_pretty(&record)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        std::fs::write(&temporary, bytes)?;
        std::fs::rename(&temporary, destination)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CHECK_INTERVAL_MS, CheckOutcome, IdleGate, LOCAL_STATE_SCHEMA, LocalUpdateState,
        UpdateConfig, UpdateFailure, UpdateState, UpdateStatus, check_due, download_path,
    };
    use crate::paths::AppPaths;

    fn config(configured: bool) -> UpdateConfig {
        UpdateConfig {
            endpoints: if configured {
                vec!["https://feed.example/codedon/stable/latest.json".to_string()]
            } else {
                Vec::new()
            },
            pubkey: if configured {
                "cHVia2V5".to_string()
            } else {
                String::new()
            },
            channel: "stable".to_string(),
            publishers: vec!["codedon contributors".to_string()],
            team_id: None,
            require_notarization: true,
            current_version: "0.1.0".to_string(),
            cohort: 7,
            note: None,
        }
    }

    #[test]
    fn an_unconfigured_build_is_honest_and_has_no_button_affordance() {
        let state = UpdateState::new(config(false));
        let status = state.status();
        assert_eq!(status.state(), "unconfigured");
        assert!(matches!(status, UpdateStatus::Unconfigured { .. }));
        if let UpdateStatus::Unconfigured { reason, .. } = &status {
            assert!(reason.contains("feed"), "{reason}");
            assert!(reason.contains("public key"), "{reason}");
        }
        assert!(!state.config().is_configured());
    }

    #[test]
    fn a_configured_build_starts_idle() {
        let state = UpdateState::new(config(true));
        let status = state.status();
        assert_eq!(status.state(), "idle");
        assert_eq!(status.current_version(), "0.1.0");
    }

    #[test]
    fn every_check_outcome_projects_to_the_status_contract() {
        let state = UpdateState::new(config(true));
        let up = state.record_check(CheckOutcome::UpToDate);
        assert_eq!(up.state(), "idle");

        let held = state.record_check(CheckOutcome::Held {
            version: "0.2.0".to_string(),
            rollout: Some(10),
        });
        assert_eq!(held.state(), "idle");
        assert!(matches!(
            held,
            UpdateStatus::Idle {
                available_version: Some(_),
                ..
            }
        ));

        let available = state.record_check(CheckOutcome::Available {
            version: "0.2.0".to_string(),
            notes: Some("fixes".to_string()),
            required: false,
        });
        assert_eq!(available.state(), "available");

        let failed = state.record_check(CheckOutcome::Failed(UpdateFailure::new(
            "update_network",
            "could not reach the update server",
        )));
        assert_eq!(failed.state(), "failed");
        if let UpdateStatus::Failed { code, .. } = &failed {
            assert_eq!(code, "update_network");
        }
    }

    #[test]
    fn the_serde_tags_match_the_typescript_union() {
        let json = serde_json::to_value(UpdateStatus::Downloading {
            current_version: "0.1.0".to_string(),
            available_version: "0.2.0".to_string(),
            received: 10,
            total: Some(20),
        })
        .expect("json");
        assert_eq!(json["state"], "downloading");
        assert_eq!(json["availableVersion"], "0.2.0");
        assert_eq!(json["received"], 10);
        let ready = serde_json::to_value(UpdateStatus::Ready {
            current_version: "0.1.0".to_string(),
            available_version: "0.2.0".to_string(),
            signer: None,
        })
        .expect("json");
        assert_eq!(ready["state"], "ready");
        let failed = serde_json::to_value(UpdateStatus::Failed {
            current_version: "0.1.0".to_string(),
            code: "update_signature_invalid".to_string(),
            message: "bad".to_string(),
            retryable: true,
        })
        .expect("json");
        assert_eq!(failed["state"], "failed");
    }

    #[test]
    fn the_idle_gate_defers_on_engine_work_and_live_sessions_and_names_the_cost() {
        let open = IdleGate {
            engine_idle: true,
            live_sessions: 0,
        };
        assert!(open.is_open());
        assert_eq!(open.deferred_reason(), None);

        let engine_busy = IdleGate {
            engine_idle: false,
            live_sessions: 0,
        };
        assert!(!engine_busy.is_open());
        assert!(
            engine_busy
                .deferred_reason()
                .expect("reason")
                .contains("engine")
        );

        let sessions = IdleGate {
            engine_idle: true,
            live_sessions: 2,
        };
        let reason = sessions.deferred_reason().expect("reason");
        assert!(reason.contains("2 live terminal session"), "{reason}");
        assert!(!sessions.is_open());
    }

    #[test]
    fn the_cohort_is_persisted_once_and_the_cadence_rule_is_bounded() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = AppPaths::new(temp.path().join("root"));
        paths.ensure().expect("ensure");
        let state = LocalUpdateState::load_or_create(&paths);
        assert_eq!(state.schema, LOCAL_STATE_SCHEMA);
        assert!(state.cohort < 100);
        let second = LocalUpdateState::load_or_create(&paths);
        assert_eq!(
            second.cohort, state.cohort,
            "the cohort is stable per install"
        );

        assert!(check_due(None, 0, CHECK_INTERVAL_MS));
        assert!(!check_due(
            Some(1000),
            1000 + CHECK_INTERVAL_MS - 1,
            CHECK_INTERVAL_MS
        ));
        assert!(check_due(
            Some(1000),
            1000 + CHECK_INTERVAL_MS,
            CHECK_INTERVAL_MS
        ));
    }

    #[test]
    fn the_download_path_stays_inside_the_update_directory() {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = AppPaths::new(temp.path().join("root"));
        let path = download_path(&paths, "0.2.0", "https://feed/codedon_0.2.0_x64-setup.exe");
        assert_eq!(
            path,
            paths
                .update
                .join("0.2.0")
                .join("codedon_0.2.0_x64-setup.exe")
        );
        let path = download_path(&paths, "0.2.0", "https://feed/download?name=../evil");
        assert!(path.starts_with(&paths.update));
        assert!(!path.to_string_lossy().contains(".."));
    }
}
