//! The Rust-only platform wiring: plugins and native services.
//!
//! Every plugin here is initialised **from Rust** and exposes no JavaScript API to the webview
//! (research §3.3/§3.5, E50): there is no `@tauri-apps/plugin-*` package in the shell bundle and
//! `capabilities/main.json` grants no `plugin:` permission. The webview asks for a *capability*
//! through a typed command ("choose a folder", "copy this text to the clipboard") and receives an
//! outcome; it never holds the OS handle.
//!
//! Deliberately absent: `tauri-plugin-fs`, `tauri-plugin-shell`, `tauri-plugin-http`,
//! `tauri-plugin-log` — not in the dependency tree at all (research §3.5). File access is the
//! engine's; shelling out is the engine's argv job runner; logging is `tracing` in Rust.
//!
//! Phase B7 adds `tauri-plugin-updater`, again Rust-side only: the webview gets no updater JS
//! binding, and every check/download/install is a typed command the user triggers. The plugin reads
//! its endpoint and minisign public key from the merged Tauri config; the release overlay is the
//! only file that supplies them, so an unsigned development build has no feed and reports
//! `unconfigured` honestly.

use tauri::Builder;
use tauri::Wry;

use tauri_plugin_autostart::MacosLauncher;

/// Register every plugin.
///
/// Order is a requirement, not a preference: `tauri-plugin-single-instance` **must be registered
/// first** (its docs, and architecture §2.5) so a second launch is forwarded to the running
/// instance before anything else initialises.
pub fn init(builder: Builder<Wry>) -> Builder<Wry> {
    builder
        .plugin(tauri_plugin_single_instance::init(|app, argv, cwd| {
            // A second launch forwards files/URLs; the running window focuses. The loser exits 0
            // (architecture §2.5) — the engine's own lock keeps exit 20 for a second *engine*.
            tracing::info!(argv = ?argv, cwd = %cwd, "single_instance.forwarded");
            if let Some(window) = tauri::Manager::get_webview_window(app, "main") {
                let _ = window.show();
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            // No extra arguments: autostart launches the UI, which starts/attaches the engine.
            None,
        ))
        .plugin(tauri_plugin_updater::Builder::new().build())
}

/// Install the process-wide rustls crypto provider exactly once.
///
/// `tauri-plugin-updater` selects reqwest's `rustls-no-provider` backend. Feature unification makes
/// every `reqwest::Client` in this process need a provider installed before it is built, even the
/// loopback engine client that speaks plain HTTP/1.1. Installing `ring`'s provider is idempotent and
/// happens before the supervisor starts.
pub fn install_crypto_provider() {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        if rustls::crypto::ring::default_provider()
            .install_default()
            .is_err()
        {
            tracing::debug!("a rustls crypto provider was already installed");
        }
    });
}

/// Prepare the tracing subscriber (Rust-side logging only; the webview gets no log API).
pub fn init_tracing() {
    use tracing_subscriber::EnvFilter;

    let filter = EnvFilter::try_from_env("CODEDON_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(true)
        .with_writer(std::io::stderr)
        .try_init();
}
