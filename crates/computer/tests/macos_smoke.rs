//! The real-macOS smoke: drive the **actual** driver against the Rust AppKit helper window.
//!
//! This is the feature's proof, not a mock: it spawns `computer-test-window` (built from this crate
//! by `cargo test`), finds the window through the real CoreGraphics inventory, takes a real
//! Accessibility snapshot, captures real pixels twice, sets the text field's value through the AX
//! API, proves the stale-snapshot and system-shortcut refusals, and terminates the helper through
//! the standard `terminate:` action.
//!
//! # Manual gate (why `#[ignore]`)
//!
//! macOS attributes Accessibility and Screen Recording to the *responsible process* and its
//! designated requirement, and a GitHub-hosted runner cannot grant TCC (SIP on, protected `TCC.db`).
//! The test is therefore ignored in CI and must be run by hand on a logged-in Mac that has granted
//! both permissions to the test binary (or, for the product, to `codedon.app`). When either grant is
//! missing the test prints the exact System Settings pane and returns without failing, so an
//! ungranted local run reports the state honestly instead of a red herring. See
//! `docs/computer-use-macos.md` §6.

#![cfg(target_os = "macos")]

use std::process::{Child, Command};
use std::time::{Duration, Instant};

use codedon_computer::{
    Action, ActionRequest, Driver, KeyRequest, MacosDriver, Modifier, SnapshotLimits, TextRequest,
    WindowInfo,
};

/// The helper window's title (the contract documented in `src/bin/test_window.rs`).
const TEST_WINDOW_TITLE: &str = "codedon computer test window";
/// How long to wait for the helper to create its window.
const SPAWN_TIMEOUT: Duration = Duration::from_secs(20);

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn spawn_window() -> ChildGuard {
    let child = Command::new(env!("CARGO_BIN_EXE_computer-test-window"))
        .spawn()
        .expect("the test window helper must spawn");
    ChildGuard(child)
}

fn find_window(driver: &MacosDriver) -> WindowInfo {
    let deadline = Instant::now() + SPAWN_TIMEOUT;
    loop {
        let windows = driver.list_windows().expect("list windows");
        if let Some(window) = windows
            .into_iter()
            .find(|window| window.title == TEST_WINDOW_TITLE)
        {
            return window;
        }
        assert!(
            Instant::now() < deadline,
            "the helper window `{TEST_WINDOW_TITLE}` did not appear; check Accessibility and Screen \
             Recording in System Settings and the manual gate in docs/computer-use-macos.md §6"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn find_node<'a>(
    node: &'a codedon_computer::Node,
    role: &str,
) -> Option<&'a codedon_computer::Node> {
    if node.role == role {
        return Some(node);
    }
    node.children
        .iter()
        .find_map(|child| find_node(child, role))
}

#[test]
#[ignore = "manual TCC gate: run on a logged-in Mac with Accessibility + Screen Recording granted"]
fn the_real_macos_driver_observes_and_controls_a_real_window() {
    if !codedon_computer::accessibility_trusted() {
        eprintln!(
            "SKIP: Accessibility is not granted. Enable this test binary in System Settings → \
             Privacy & Security → Accessibility. Deep link: \
             x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
        );
        return;
    }
    if !codedon_computer::screen_recording_allowed() {
        eprintln!(
            "SKIP: Screen Recording is not granted. Enable this test binary in System Settings → \
             Privacy & Security → Screen Recording. Deep link: \
             x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
        );
        return;
    }

    let mut child = spawn_window();
    let driver = MacosDriver::new();

    let window = find_window(&driver);
    assert_eq!(window.pid, child.0.id(), "the window belongs to the helper");
    assert!(window.visible, "the helper window is visible");
    assert!(
        window.bounds.width >= 300 && window.bounds.height >= 200,
        "the window rectangle is real: {:?}",
        window.bounds
    );
    assert!(!window.password_manager);
    assert!(window.accessible);
    assert!(!window.elevated, "the test runs unelevated");

    let apps = driver.list_apps().expect("list apps");
    assert!(
        apps.iter()
            .any(|app| app.pid == child.0.id() && app.window_count >= 1),
        "the helper process is in the app inventory"
    );

    // The accessibility tree exposes the real controls.
    let snapshot = driver
        .snapshot(window.window_id, SnapshotLimits::default())
        .expect("snapshot");
    assert!(
        snapshot.node_count >= 3,
        "tree nodes: {}",
        snapshot.node_count
    );
    assert_eq!(snapshot.window.window_id, window.window_id);
    let field = find_node(&snapshot.root, "text_field").expect("a text field");
    let field_id = field.id.clone();
    assert!(
        field.patterns.iter().any(|pattern| pattern == "set_value"),
        "the text field advertises set_value: {:?}",
        field.patterns
    );
    let button = find_node(&snapshot.root, "button").expect("the button");
    let button_id = button.id.clone();
    assert!(
        button.patterns.iter().any(|pattern| pattern == "invoke"),
        "the button advertises invoke: {:?}",
        button.patterns
    );

    // Two captures of an unchanged window are byte-identical (the screenshot digest is real).
    let first = driver.screenshot(window.window_id).expect("screenshot");
    let second = driver.screenshot(window.window_id).expect("screenshot");
    assert!(first.width > 0 && first.height > 0);
    assert_eq!(
        &first.png[..8],
        &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
    );
    assert_eq!(first.sha256.len(), 64);
    assert_eq!(
        first.sha256, second.sha256,
        "an unchanged window has an unchanged screenshot digest"
    );

    // SetValue through the Accessibility API (tier T1).
    let set = driver
        .action(&ActionRequest {
            window: window.window_id,
            snapshot: snapshot.snapshot_id.clone(),
            element: field_id.clone(),
            action: Action::SetValue("Ada Lovelace".to_string()),
        })
        .expect("set value action");
    assert!(set.sent, "the action was sent: {}", set.detail);
    assert!(
        set.effect_verified,
        "the value change is observable: {}",
        set.detail
    );
    let after_set = driver
        .snapshot(window.window_id, SnapshotLimits::default())
        .expect("snapshot after set");
    assert!(
        find_node(&after_set.root, "text_field")
            .and_then(|node| node.value.clone())
            .is_some_and(|value| value.contains("Ada Lovelace")),
        "the text field's value is in the tree: {:#?}",
        after_set.root
    );

    // T2 raw input: the focus rule is explicit. The helper takes the foreground at startup.
    let typed = driver.type_text(&TextRequest {
        window: window.window_id,
        text: "hello".to_string(),
        element: Some(field_id),
        submit: false,
        consent: true,
    });
    match typed {
        Ok(outcome) => assert!(outcome.sent, "{}", outcome.detail),
        Err(error) if error.code() == "computer_focus_required" => {
            // A headless/remote session can refuse to give the helper the foreground; the rule is
            // the point, so a typed refusal is an accepted outcome and is reported honestly.
            eprintln!("T2 focus rule refused the input in this session: {error}");
        }
        Err(error) => panic!("unexpected T2 error: {error}"),
    }

    // The system-shortcut policy is enforced by the real driver too.
    let refused = driver
        .press_keys(&KeyRequest {
            window: window.window_id,
            modifiers: vec![Modifier::Alt],
            keys: vec!["f4".to_string()],
            consent: true,
        })
        .expect_err("Alt+F4 must be refused");
    assert_eq!(refused.code(), "system_shortcut");

    // A stale snapshot cannot be acted on.
    let stale = driver
        .action(&ActionRequest {
            window: window.window_id,
            snapshot: "snap-mac-does-not-exist".to_string(),
            element: "0.0".to_string(),
            action: Action::Invoke,
        })
        .expect_err("stale snapshot");
    assert_eq!(stale.code(), "computer_snapshot_stale");

    // The helper's button runs the standard `terminate:` action, so invoking it ends the process.
    // That makes the action's *own* post-action snapshot race with application exit: a `sent` result
    // before the app disappears is fine, and a typed post-action error is fine too. The real proof is
    // the clean exit below (the press reached a real AX button and the target acted on it).
    let invoke = driver.action(&ActionRequest {
        window: window.window_id,
        snapshot: after_set.snapshot_id,
        element: button_id,
        action: Action::Invoke,
    });
    match invoke {
        Ok(outcome) => assert!(outcome.sent, "the invoke was sent: {}", outcome.detail),
        Err(error) => eprintln!(
            "the invoke returned `{}` before the app exited (expected for terminate:): {error}",
            error.code()
        ),
    }

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = child.0.try_wait().expect("child status") {
            assert!(status.success(), "the helper exited cleanly: {status:?}");
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the helper did not exit after its button was invoked"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}
