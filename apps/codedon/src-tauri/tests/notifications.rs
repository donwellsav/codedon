//! The Windows notification operator gate.
//!
//! `notification_show` is a thin wrapper over `tauri-plugin-notification`. Playwright proves the
//! **consumer** end of that path (the dock calls `notification_show` exactly once per deduped raise),
//! but a browser has no OS notification platform. This gate closes the remaining half without WDIO:
//! it builds a real Tauri app on the in-process `MockRuntime`, registers the **production**
//! notification plugin, and calls the **same** [`codedon_shell::commands::app::show_notification`]
//! function the command calls, with a real `AppHandle`.
//!
//! What it proves, exactly:
//!
//! - the plugin is initialised and reachable from an `AppHandle` (the wiring the shell ships);
//! - the notification platform accepted the request (`show()` returned `Ok`).
//!
//! What it does **not** prove: that Windows rendered a toast. On Windows the plugin queues the
//! toast on a background task and returns immediately, and the OS decides whether to display it
//! (Focus Assist, `ToastEnabled`, notification permission). A real rendered toast still needs an
//! operator on a desktop host whose notifications are on; the exact runner and the host check are
//! in `tools/verify-windows-toast.ps1` and `docs/gaps-terminal-fallback.md`.
//!
//! Runner (`#[ignore]` by default so the headless gate never pops an OS toast):
//!
//! ```text
//! cargo test --manifest-path apps/codedon/src-tauri/Cargo.toml \
//!   --test notifications -- --ignored --nocapture
//! ```
#![cfg(windows)]

use std::time::Duration;

use codedon_shell::commands::app::{NotificationRequest, show_notification};

#[test]
#[ignore = "operator gate: sends a real notification through the production Windows plugin; needs a desktop host"]
fn notification_show_reaches_the_windows_notification_platform() {
    let app = tauri::test::mock_builder()
        .plugin(tauri_plugin_notification::init())
        .build(tauri::generate_context!())
        .expect("build a Tauri app with the production notification plugin");
    let request = NotificationRequest {
        title: "codedon notification gate".into(),
        body: "The production notification_show path reached the Windows notification platform."
            .into(),
    };
    let accepted = show_notification(app.handle(), &request);
    // The plugin dispatches the platform call on a background task; give it time to run before the
    // process exits even when the mock runtime drops the app.
    std::thread::sleep(Duration::from_secs(3));
    assert!(
        accepted,
        "notification_show reported a refusal; enable notifications for this session and re-run"
    );
    println!(
        "notification_show accepted the request: the Windows notification platform was called. \
         Rendering the toast is the operator's visual check (ToastEnabled / Focus Assist)."
    );
}
