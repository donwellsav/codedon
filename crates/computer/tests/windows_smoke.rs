//! The real-Windows smoke: drive the **actual** driver against the Rust Win32 helper window.
//!
//! This is the feature's proof, not a mock: it spawns `computer-test-window` (built from this crate
//! by `cargo test`), finds the window through the real window inventory, takes a real UI Automation
//! snapshot, captures real pixels, sets a value and invokes a button through UI Automation, waits
//! for the label the helper updates, proves the system-shortcut refusal, and closes the window
//! through `WM_CLOSE`.
//!
//! It needs no PowerShell, no external driver, no admin rights and no network.

#![cfg(windows)]

use std::process::{Child, Command};
use std::time::{Duration, Instant};

use codedon_computer::{
    Action, ActionRequest, Driver, KeyRequest, SnapshotLimits, TextRequest, WaitFor, WaitRequest,
    WindowInfo, WindowsDriver,
};

/// The helper window's title (the contract documented in `src/bin/test_window.rs`).
const TEST_WINDOW_TITLE: &str = "codedon computer test window";
/// How long to wait for the helper to create its window.
const SPAWN_TIMEOUT: Duration = Duration::from_secs(15);

fn spawn_window() -> Child {
    Command::new(env!("CARGO_BIN_EXE_computer-test-window"))
        .spawn()
        .expect("the test window helper must spawn")
}

fn find_window(driver: &WindowsDriver) -> WindowInfo {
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
            "the helper window `{TEST_WINDOW_TITLE}` did not appear"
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
#[ignore = "needs an interactive Windows desktop: GitHub runners have no visible desktop, so the helper window cannot appear; run manually on a signed candidate"]
fn the_real_windows_driver_observes_and_controls_a_real_window() {
    let mut child = spawn_window();
    let driver = WindowsDriver::new();

    let window = find_window(&driver);
    assert_eq!(window.pid, child.id(), "the window belongs to the helper");
    assert!(window.visible, "the helper window is visible");
    assert!(
        window.bounds.width >= 300 && window.bounds.height >= 200,
        "the window rectangle is real: {:?}",
        window.bounds
    );
    assert!(!window.password_manager);
    assert!(window.accessible);
    assert!(!window.elevated, "the test runs unelevated");

    // list_apps groups the window under the helper process.
    let apps = driver.list_apps().expect("list apps");
    assert!(
        apps.iter()
            .any(|app| app.pid == child.id() && app.window_count >= 1),
        "the helper process is in the app inventory"
    );

    // The accessibility tree exposes the real controls.
    let snapshot = driver
        .snapshot(window.window_id, SnapshotLimits::default())
        .expect("snapshot");
    assert!(
        snapshot.node_count >= 4,
        "tree nodes: {}",
        snapshot.node_count
    );
    assert!(
        find_node(&snapshot.root, "button").is_some(),
        "a button is in the tree: {:#?}",
        snapshot.root
    );
    let edit = find_node(&snapshot.root, "edit").expect("an edit control");
    let edit_id = edit.id.clone();
    assert!(
        edit.patterns.iter().any(|pattern| pattern == "set_value"),
        "the edit advertises set_value"
    );
    let button = find_node(&snapshot.root, "button").expect("the button");
    let button_id = button.id.clone();
    assert!(
        button.patterns.iter().any(|pattern| pattern == "invoke"),
        "the button advertises invoke"
    );

    // Two captures of the same pixels are byte-identical (the screenshot digest is real).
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

    // SetValue through UI Automation (tier T1).
    let set = driver
        .action(&ActionRequest {
            window: window.window_id,
            snapshot: snapshot.snapshot_id.clone(),
            element: edit_id.clone(),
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
        find_node(&after_set.root, "edit")
            .and_then(|node| node.value.clone())
            .is_some_and(|value| value.contains("Ada Lovelace")),
        "the edit's value is in the tree: {:#?}",
        after_set.root
    );

    // Invoke the button and wait for the helper's label update (tier T1 + T0).
    let invoke = driver
        .action(&ActionRequest {
            window: window.window_id,
            snapshot: after_set.snapshot_id,
            element: button_id,
            action: Action::Invoke,
        })
        .expect("invoke action");
    assert!(invoke.sent, "the invoke was sent: {}", invoke.detail);
    let waited = driver
        .wait(&WaitRequest {
            window: window.window_id,
            wait_for: WaitFor::Text("clicked 1".to_string()),
            timeout_ms: 5000,
        })
        .expect("wait for the label");
    assert!(
        waited.matched,
        "the helper label changed to `clicked 1` ({waited:?})"
    );

    // T2 raw input: the focus rule is explicit. The helper takes the foreground at startup.
    let typed = driver.type_text(&TextRequest {
        window: window.window_id,
        text: "hello".to_string(),
        element: Some(edit_id),
        submit: false,
        consent: true,
    });
    match typed {
        Ok(outcome) => assert!(outcome.sent, "{}", outcome.detail),
        Err(error) if error.code() == "computer_focus_required" => {
            // A headless/CI session can refuse to give a spawned process the foreground; the rule
            // is the point, so a typed refusal is an accepted outcome and is reported honestly.
            eprintln!("T2 focus rule refused the input in this session: {error}");
        }
        Err(error) => panic!("unexpected T2 error: {error}"),
    }

    // The system-shortcut policy is enforced by the real driver too.
    let refused = driver
        .press_keys(&KeyRequest {
            window: window.window_id,
            modifiers: vec![codedon_computer::Modifier::Alt],
            keys: vec!["f4".to_string()],
            consent: true,
        })
        .expect_err("Alt+F4 must be refused");
    assert_eq!(refused.code(), "system_shortcut");

    // A stale snapshot cannot be acted on.
    let stale = driver
        .action(&ActionRequest {
            window: window.window_id,
            snapshot: "snap-win-does-not-exist".to_string(),
            element: "0.0".to_string(),
            action: Action::Invoke,
        })
        .expect_err("stale snapshot");
    assert_eq!(stale.code(), "computer_snapshot_stale");

    // Close through the ordinary WM_CLOSE path; the helper posts WM_QUIT and exits 0.
    WindowsDriver::close_window(window.window_id).expect("close the helper window");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = child.try_wait().expect("child status") {
            assert!(status.success(), "the helper exited cleanly: {status:?}");
            break;
        }
        assert!(Instant::now() < deadline, "the helper window did not close");
        std::thread::sleep(Duration::from_millis(100));
    }
}
