//! Updater commands: check, download, install, cancel — the only place the update state machine
//! touches the network or an installer.
//!
//! The layering is deliberate: this module owns the Tauri/plugin calls, `crate::update` owns every
//! decision, and `crate::update::verify` owns the two signature layers. The commands return the
//! `UpdateStatus` they produced (a failed check is an `Ok(failed status)`, not a command error:
//! "could not check" is a state the UI renders, while a refused *action* — installing while busy —
//! is a typed `ShellError`).
//!
//! Every command takes only an `AppHandle` and its real arguments; the managed states are fetched
//! inside, so the generated `commands.json` names the same arguments the webview sends.

use std::path::PathBuf;

use tauri::{AppHandle, Manager};
use tauri_plugin_updater::UpdaterExt;

use crate::commands::CommandResult;
use crate::commands::app::AppState;
use crate::error::{ShellError, codes};
use crate::paths::AppPaths;
use crate::terminal::TerminalState;
use crate::update::feed::{self, CheckDecision};
use crate::update::verify::{self, OsPlatformChecker, PlatformChecker};
use crate::update::{
    CHECK_INTERVAL_MS, CheckOutcome, IdleGate, LocalUpdateState, Pending, PreviousDownload,
    UpdateFailure, UpdateState, UpdateStatus, download_path,
};

/// `update_status` — the current state; never returns a network error.
#[tauri::command]
pub fn update_status(app: AppHandle) -> CommandResult<UpdateStatus> {
    Ok(app.state::<UpdateState>().status())
}

/// `update_check` — fetch the feed and decide whether to offer the announced release.
///
/// `manual` is the user's explicit action: it bypasses the staged-rollout gate (a user who asks is
/// always told what exists), while the automatic path honours it.
#[tauri::command]
pub async fn update_check(app: AppHandle, manual: Option<bool>) -> CommandResult<UpdateStatus> {
    let state = app.state::<UpdateState>();
    let config = state.config().clone();
    if !config.is_configured() {
        return Ok(state.status());
    }
    let updater = app.updater().map_err(|error| {
        ShellError::new(
            "update_not_configured",
            format!("the updater is not usable in this build: {error}"),
        )
    })?;
    let found = match updater.check().await {
        Ok(found) => found,
        Err(error) => {
            let failure = check_failure(&error);
            return Ok(state.record_check(CheckOutcome::Failed(failure)));
        }
    };
    let Some(update) = found else {
        state.record_check_local();
        return Ok(state.record_check(CheckOutcome::UpToDate));
    };
    let manifest = match feed::FeedManifest::parse(&update.raw_json) {
        Ok(manifest) => manifest,
        Err(error) => {
            return Ok(state.record_check(CheckOutcome::Failed(UpdateFailure::new(
                error.code,
                error.message,
            ))));
        }
    };
    if manifest.version != update.version {
        return Ok(state.record_check(CheckOutcome::Failed(UpdateFailure::new(
            "update_feed_invalid",
            format!(
                "the manifest announces {} but the plugin selected {}",
                manifest.version, update.version
            ),
        ))));
    }
    let platform = match manifest.select(feed::os_name(), feed::arch_name(), feed::bundle_type()) {
        Ok(platform) => platform,
        Err(error) => {
            return Ok(state.record_check(CheckOutcome::Failed(UpdateFailure::new(
                error.code,
                error.message,
            ))));
        }
    };
    let decision = feed::decide_check(
        &manifest,
        &config.current_version,
        &config.channel,
        config.cohort,
        manual.unwrap_or(false),
    );
    state.record_check_local();
    Ok(match decision {
        CheckDecision::UpToDate => state.record_check(CheckOutcome::UpToDate),
        CheckDecision::Held { rollout } => state.record_check(CheckOutcome::Held {
            version: manifest.version.clone(),
            rollout,
        }),
        CheckDecision::Offer {
            version: _,
            required,
        } => {
            let notes = manifest.notes.clone().map(|notes| {
                if required {
                    format!(
                        "{notes}\n\nThis release is required: the installed version is below the \
                         feed's minimum supported version."
                    )
                } else {
                    notes
                }
            });
            let pending = Pending {
                update,
                manifest,
                platform,
                bytes: None,
                facts: None,
                path: None,
            };
            state.offer(pending, notes)
        }
    })
}

/// `update_download` — download the offered artifact and run both verification layers.
#[tauri::command]
pub async fn update_download(app: AppHandle) -> CommandResult<UpdateStatus> {
    let state = app.state::<UpdateState>();
    let paths = app.state::<AppPaths>();
    let config = state.config().clone();
    let Some(pending) = state.take_pending_for_download() else {
        return Ok(state.fail(UpdateFailure::new(
            "update_not_available",
            "there is no offered update to download; check for updates first",
        )));
    };
    let Pending {
        update,
        manifest,
        platform,
        ..
    } = pending;

    // Download. The plugin verifies the minisign signature before returning the bytes.
    let bytes = match update.download(|_received, _total| {}, || {}).await {
        Ok(bytes) => bytes,
        Err(error) => return Ok(state.fail(check_failure(&error))),
    };
    let version = update.version.clone();

    // Layer 1 again: our own minisign verification, with the version binding.
    if let Err(failure) =
        verify::verify_minisign(&bytes, &platform, &config.pubkey, &manifest.version)
    {
        return Ok(state.fail(failure));
    }
    // The plugin's `install` and `verify` also enforce `requireSignedVersion` against its config.
    if let Err(error) = update.verify(&bytes) {
        return Ok(state.fail(check_failure(&error)));
    }

    // Write the artifact to the data root (never the install directory) and hash it.
    let destination = download_path(&paths, &version, &platform.url);
    if let Some(parent) = destination.parent()
        && let Err(error) = std::fs::create_dir_all(parent)
    {
        return Ok(state.fail(UpdateFailure::new(
            "update_disk_full",
            format!("cannot create the update directory: {error}"),
        )));
    }
    if let Err(error) = std::fs::write(&destination, &bytes) {
        return Ok(state.fail(UpdateFailure::new(
            "update_disk_full",
            format!("cannot write the downloaded artifact: {error}"),
        )));
    }
    let sha256 = match crate::runtime::sha256_file(&destination) {
        Ok(sha256) => sha256,
        Err(error) => {
            let _ = std::fs::remove_file(&destination);
            return Ok(state.fail(UpdateFailure::new(
                "update_artifact_unreadable",
                format!("cannot hash the downloaded artifact: {error}"),
            )));
        }
    };

    // Layer 2: the OS publisher check on the bytes that would be installed.
    let checker = OsPlatformChecker {
        publishers: config.publishers.clone(),
        team_id: config.team_id.clone(),
        require_notarization: config.require_notarization,
    };
    let (verified_path, cleanup) = match prepare_artifact(&bytes, &destination, &paths.update) {
        Ok(prepared) => prepared,
        Err(failure) => {
            let _ = std::fs::remove_file(&destination);
            return Ok(state.fail(failure));
        }
    };
    let facts = match checker.check(&verified_path) {
        Ok(facts) => facts,
        Err(failure) => {
            let _ = std::fs::remove_file(&destination);
            if let Some(cleanup) = cleanup {
                let _ = std::fs::remove_dir_all(cleanup);
            }
            return Ok(state.fail(failure));
        }
    };
    if let Some(cleanup) = cleanup {
        let _ = std::fs::remove_dir_all(cleanup);
    }
    let _ = PreviousDownload::record(
        &paths,
        &version,
        &destination,
        &sha256,
        facts.publisher.clone(),
        unix_ms(),
    );
    Ok(state.mark_ready(bytes, facts, destination))
}

/// `update_install` — restart-into-update, gated on idleness unless explicitly forced.
#[tauri::command]
pub async fn update_install(app: AppHandle, force: Option<bool>) -> CommandResult<UpdateStatus> {
    let state = app.state::<UpdateState>();
    let app_state = app.state::<AppState>();
    let terminal = app.state::<TerminalState>();
    if !state.status().is_ready() {
        return Ok(state.fail(UpdateFailure::new(
            "update_not_ready",
            "there is no downloaded and verified update to install",
        )));
    }
    let live_sessions = terminal.with(|manager| {
        manager
            .list(true, None)
            .map(|sessions| sessions.len())
            .unwrap_or(0)
    });
    let gate = IdleGate {
        engine_idle: app_state.supervisor().activity().is_idle(),
        live_sessions,
    };
    if !gate.is_open() && !force.unwrap_or(false) {
        return Err(ShellError::new(
            codes::UPDATE_INSTALL_DEFERRED,
            gate.deferred_reason()
                .unwrap_or_else(|| "the app is busy".to_string()),
        )
        .retryable()
        .with_details(serde_json::json!({
            "engineIdle": gate.engine_idle,
            "liveSessions": gate.live_sessions,
            "forceAvailable": true,
        })));
    }
    // Stop the engine gracefully: it writes its clean-shutdown marker and marks in-flight work
    // interrupted. The terminal daemon is deliberately *not* stopped (it outlives the shell and the
    // new build attaches to it).
    app_state.supervisor().shutdown().await;
    let Some((update, bytes)) = state.take_ready() else {
        return Ok(state.fail(UpdateFailure::new(
            "update_not_ready",
            "the verified artifact disappeared before install",
        )));
    };
    state.mark_installing();
    match update.install(&bytes) {
        Ok(()) => {
            // Windows: the NSIS installer restarts the app and this process exits inside `install`.
            // macOS: the bundle swap returned; relaunch into the new bundle.
            app.restart();
        }
        Err(error) => Ok(state.fail(install_failure(&error))),
    }
}

/// `update_cancel` — discard the offered/downloaded artifact and return to idle.
///
/// This is the single-update rollback the architecture promises: verification failure already
/// deletes the bytes; this command lets the user do the same before installing.
#[tauri::command]
pub fn update_cancel(app: AppHandle) -> CommandResult<UpdateStatus> {
    Ok(app.state::<UpdateState>().cancel())
}

fn check_failure(error: &tauri_plugin_updater::Error) -> UpdateFailure {
    use tauri_plugin_updater::Error as E;
    match error {
        E::EmptyEndpoints => UpdateFailure::unconfigured("the updater has no endpoints configured"),
        E::Reqwest(_) | E::Network(_) => UpdateFailure::new(
            "update_network",
            format!("could not reach the update server: {error}"),
        ),
        E::ReleaseNotFound => UpdateFailure::new(
            "update_feed_invalid",
            "the update feed did not return a valid release",
        ),
        E::TargetNotFound(_) | E::TargetsNotFound(_) => UpdateFailure::new(
            "update_feed_invalid",
            format!("the feed has no download for this platform: {error}"),
        ),
        E::Minisign(_) | E::Base64(_) | E::SignatureUtf8(_) => UpdateFailure::new(
            "update_signature_invalid",
            format!("the update signature did not verify: {error}"),
        ),
        E::SignedVersionMismatch { .. } | E::MissingSignedVersion => UpdateFailure::new(
            "update_signed_version_mismatch",
            format!("the signed version is not the announced version: {error}"),
        ),
        E::InsecureTransportProtocol => UpdateFailure::new(
            "update_feed_invalid",
            "the update endpoint does not use HTTPS",
        ),
        _ => UpdateFailure::new("update_feed_invalid", format!("the update failed: {error}")),
    }
}

fn install_failure(error: &tauri_plugin_updater::Error) -> UpdateFailure {
    use tauri_plugin_updater::Error as E;
    match error {
        E::AuthenticationFailed => UpdateFailure::new(
            "update_install_failed",
            "the administrator authorisation was cancelled",
        ),
        E::PreviousAppNotRestored(path) => UpdateFailure::new(
            "update_rollback_failed",
            format!(
                "the update failed and the previous app was kept at {}",
                path.display()
            ),
        ),
        _ => UpdateFailure::new(
            "update_install_failed",
            format!("the installer could not be started: {error}"),
        ),
    }
}

/// Prepare the artifact for the platform check.
///
/// On Windows/Linux the downloaded bytes are the installer and are checked directly. On macOS the
/// artifact is `<App>.app.tar.gz`; the updater plugin extracts it itself, so the shell extracts it
/// with the system `tar` into a temp directory on the same data root to check the actual bundle
/// signature. Returns the path to check and an optional temp directory to clean up.
#[cfg(target_os = "macos")]
fn prepare_artifact(
    bytes: &[u8],
    destination: &std::path::Path,
    update_root: &std::path::Path,
) -> Result<(PathBuf, Option<PathBuf>), UpdateFailure> {
    let is_app_archive = destination
        .file_name()
        .map(|name| name.to_string_lossy().ends_with(".app.tar.gz"))
        .unwrap_or(false);
    if !is_app_archive {
        return Ok((destination.to_path_buf(), None));
    }
    let staging = update_root.join(format!("verify-{}", std::process::id()));
    std::fs::create_dir_all(&staging).map_err(|error| {
        UpdateFailure::new(
            "update_disk_full",
            format!("cannot create the verification directory: {error}"),
        )
    })?;
    let archive = staging.join("app.tar.gz");
    std::fs::write(&archive, bytes).map_err(|error| {
        UpdateFailure::new(
            "update_disk_full",
            format!("cannot write the update archive: {error}"),
        )
    })?;
    let status = std::process::Command::new("/usr/bin/tar")
        .arg("-xzf")
        .arg(&archive)
        .arg("-C")
        .arg(&staging)
        .status()
        .map_err(|error| {
            let _ = std::fs::remove_dir_all(&staging);
            UpdateFailure::new(
                "update_artifact_unreadable",
                format!("cannot run tar: {error}"),
            )
        })?;
    if !status.success() {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(UpdateFailure::new(
            "update_artifact_unreadable",
            "the update archive could not be extracted",
        ));
    }
    let app = std::fs::read_dir(&staging).ok().and_then(|read| {
        read.flatten()
            .map(|entry| entry.path())
            .find(|path| path.extension().is_some_and(|extension| extension == "app"))
    });
    match app {
        Some(app) => Ok((app, Some(staging))),
        None => {
            let _ = std::fs::remove_dir_all(&staging);
            Err(UpdateFailure::new(
                "update_artifact_unreadable",
                "the update archive contains no .app bundle",
            ))
        }
    }
}

/// On Windows the downloaded installer is verified directly.
#[cfg(not(target_os = "macos"))]
fn prepare_artifact(
    _bytes: &[u8],
    destination: &std::path::Path,
    _update_root: &std::path::Path,
) -> Result<(PathBuf, Option<PathBuf>), UpdateFailure> {
    Ok((destination.to_path_buf(), None))
}

impl UpdateState {
    /// Record the local last-check time after a completed check (best effort).
    fn record_check_local(&self) {
        if let Ok(paths) = AppPaths::resolve(None) {
            let mut local = LocalUpdateState::load_or_create(&paths);
            local.record_check(&paths, unix_ms());
        }
    }
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

/// The automatic-check cadence helper: true when a check is due (the B7 build only checks on an
/// explicit action, but the rule is wired and tested so enabling it later is not a rewrite).
#[must_use]
pub fn auto_check_due(paths: &AppPaths) -> bool {
    let local = LocalUpdateState::load_or_create(paths);
    crate::update::check_due(local.last_check_ms, unix_ms(), CHECK_INTERVAL_MS)
}

#[cfg(test)]
mod tests {
    use super::check_failure;

    #[test]
    fn updater_errors_map_to_stable_codes() {
        use tauri_plugin_updater::Error as E;
        assert_eq!(
            check_failure(&E::EmptyEndpoints).code,
            "update_not_configured"
        );
        assert_eq!(
            check_failure(&E::ReleaseNotFound).code,
            "update_feed_invalid"
        );
        assert_eq!(
            check_failure(&E::TargetNotFound("windows-x86_64".into())).code,
            "update_feed_invalid"
        );
        assert_eq!(
            check_failure(&E::MissingSignedVersion).code,
            "update_signed_version_mismatch"
        );
        assert_eq!(
            check_failure(&E::SignedVersionMismatch {
                signed: "0.1.0".into(),
                announced: "0.2.0".into()
            })
            .code,
            "update_signed_version_mismatch"
        );
    }
}
