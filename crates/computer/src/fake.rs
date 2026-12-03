//! The deterministic fake driver.
//!
//! It exists so the engine/MCP/UI contract can be exercised without a desktop, and so the safety
//! refusals (password manager, elevated, inaccessible, stale snapshot, consent, system shortcut,
//! focus) have tests that do not depend on the machine's real windows. It is **opt-in only**
//! (`CODEDON_COMPUTER_DRIVER=fake` / [`crate::fake_driver`]) and reports `driver: "fake"`, so a
//! product launch can never mistake it for the real driver.
//!
//! State is deterministic: a fixed window set, a fixed tree, and effects that are simple arithmetic
//! (`click_count`, `edit` value, toggle state). The ids and bytes are therefore stable across runs,
//! except for the monotonically increasing snapshot counter.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::image::{encode_png, sha256_hex};
use crate::safety::{check_target, is_password_manager, validate_keys, validate_text};
use crate::{
    Action, ActionRequest, AppInfo, Bounds, Capabilities, Driver, Error, KeyRequest,
    MAX_RETAINED_SNAPSHOTS, Node, Outcome, Screenshot, ScrollAmount, Snapshot, SnapshotLimits,
    TextRequest, WaitFor, WaitOutcome, WaitRequest, WindowInfo,
};

/// The fake application window.
pub const FAKE_WINDOW: i64 = 9001;
/// The fake password-manager window (a safety-refusal fixture).
pub const FAKE_PASSWORD_MANAGER_WINDOW: i64 = 9002;
/// The fake elevated window (a safety-refusal fixture).
pub const FAKE_ELEVATED_WINDOW: i64 = 9003;
/// The fake inaccessible window (a safety-refusal fixture).
pub const FAKE_INACCESSIBLE_WINDOW: i64 = 9004;

#[derive(Debug)]
struct FakeState {
    label: String,
    edit: String,
    checked: bool,
    click_count: u32,
    snapshots: VecDeque<String>,
    snapshot_counter: u64,
}

impl FakeState {
    fn new() -> Self {
        Self {
            label: "Ready".to_string(),
            edit: String::new(),
            checked: false,
            click_count: 0,
            snapshots: VecDeque::new(),
            snapshot_counter: 0,
        }
    }

    fn window(&self, window_id: i64) -> Option<WindowInfo> {
        let row = match window_id {
            FAKE_WINDOW => (
                "fakeapp.exe",
                "Fake App",
                1000,
                Bounds {
                    x: 40,
                    y: 40,
                    width: 480,
                    height: 320,
                },
                true,
                true,
            ),
            FAKE_PASSWORD_MANAGER_WINDOW => (
                "KeePass.exe",
                "KeePass — Vault",
                1001,
                Bounds {
                    x: 560,
                    y: 40,
                    width: 420,
                    height: 300,
                },
                true,
                true,
            ),
            FAKE_ELEVATED_WINDOW => (
                "adminconsole.exe",
                "Administrator: Console",
                1002,
                Bounds {
                    x: 40,
                    y: 400,
                    width: 480,
                    height: 300,
                },
                true,
                true,
            ),
            FAKE_INACCESSIBLE_WINDOW => (
                "protected.exe",
                "Protected Window",
                1003,
                Bounds {
                    x: 560,
                    y: 400,
                    width: 480,
                    height: 300,
                },
                false,
                false,
            ),
            _ => return None,
        };
        let (process_name, title, pid, bounds, elevated, accessible) = row;
        Some(WindowInfo {
            window_id,
            pid,
            process_name: process_name.to_string(),
            title: title.to_string(),
            class_name: "FakeWindowClass".to_string(),
            bounds,
            visible: true,
            elevated: elevated && window_id == FAKE_ELEVATED_WINDOW,
            accessible,
            password_manager: is_password_manager(process_name),
        })
    }

    fn tree(&self) -> Node {
        let label = Node {
            id: "0.0".to_string(),
            role: "text".to_string(),
            name: self.label.clone(),
            value: None,
            enabled: true,
            offscreen: false,
            patterns: vec![],
            bounds: Some(Bounds {
                x: 64,
                y: 72,
                width: 200,
                height: 20,
            }),
            children: vec![],
        };
        let button = Node {
            id: "0.1".to_string(),
            role: "button".to_string(),
            name: "Run test action".to_string(),
            value: None,
            enabled: true,
            offscreen: false,
            patterns: vec!["invoke".to_string()],
            bounds: Some(Bounds {
                x: 64,
                y: 100,
                width: 140,
                height: 32,
            }),
            children: vec![],
        };
        let edit = Node {
            id: "0.2".to_string(),
            role: "edit".to_string(),
            name: "Name".to_string(),
            value: Some(self.edit.clone()),
            enabled: true,
            offscreen: false,
            patterns: vec!["set_value".to_string()],
            bounds: Some(Bounds {
                x: 64,
                y: 140,
                width: 240,
                height: 28,
            }),
            children: vec![],
        };
        let check = Node {
            id: "0.3".to_string(),
            role: "check_box".to_string(),
            name: "Enable notifications".to_string(),
            value: Some(if self.checked { "on" } else { "off" }.to_string()),
            enabled: true,
            offscreen: false,
            patterns: vec!["toggle".to_string()],
            bounds: Some(Bounds {
                x: 64,
                y: 176,
                width: 240,
                height: 24,
            }),
            children: vec![],
        };
        let item = Node {
            id: "0.4".to_string(),
            role: "list_item".to_string(),
            name: "Item one".to_string(),
            value: None,
            enabled: true,
            offscreen: false,
            patterns: vec!["select".to_string()],
            bounds: None,
            children: vec![],
        };
        let branch = Node {
            id: "0.5".to_string(),
            role: "tree_item".to_string(),
            name: "Branch".to_string(),
            value: None,
            enabled: true,
            offscreen: false,
            patterns: vec!["expand_collapse".to_string()],
            bounds: None,
            children: vec![],
        };
        let pane = Node {
            id: "0.6".to_string(),
            role: "pane".to_string(),
            name: "Scrollable".to_string(),
            value: None,
            enabled: true,
            offscreen: false,
            patterns: vec!["scroll".to_string()],
            bounds: None,
            children: vec![],
        };
        Node {
            id: "0".to_string(),
            role: "window".to_string(),
            name: "Fake App".to_string(),
            value: None,
            enabled: true,
            offscreen: false,
            patterns: vec![],
            bounds: Some(Bounds {
                x: 40,
                y: 40,
                width: 480,
                height: 320,
            }),
            children: vec![label, button, edit, check, item, branch, pane],
        }
    }

    fn register_snapshot(&mut self) -> String {
        self.snapshot_counter = self.snapshot_counter.saturating_add(1);
        let id = format!("snap-fake-{}", self.snapshot_counter);
        self.snapshots.push_back(id.clone());
        while self.snapshots.len() > MAX_RETAINED_SNAPSHOTS {
            self.snapshots.pop_front();
        }
        id
    }

    fn known_snapshot(&self, id: &str) -> bool {
        self.snapshots.iter().any(|candidate| candidate == id)
    }
}

/// The deterministic fake driver.
pub struct FakeDriver {
    state: Mutex<FakeState>,
}

impl Default for FakeDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeDriver {
    /// A fresh fake desktop.
    #[must_use]
    pub fn new() -> Self {
        Self {
            state: Mutex::new(FakeState::new()),
        }
    }

    fn locked(&self) -> Result<std::sync::MutexGuard<'_, FakeState>, Error> {
        self.state
            .lock()
            .map_err(|_| Error::Driver("the fake driver state is poisoned".to_string()))
    }

    fn checked_window(state: &FakeState, window: i64) -> Result<WindowInfo, Error> {
        let info = state.window(window).ok_or(Error::WindowNotFound(window))?;
        // The fake fixtures intentionally include a password manager and an elevated target, so the
        // same policy the real driver applies is exercised here.
        check_target(&info)?;
        Ok(info)
    }

    fn node<'a>(root: &'a Node, id: &str) -> Result<&'a Node, Error> {
        root.find(id)
            .ok_or_else(|| Error::ElementNotFound(id.to_string()))
    }
}

impl Driver for FakeDriver {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            platform: std::env::consts::OS.to_string(),
            driver: "fake".to_string(),
            available: true,
            tree: true,
            screenshot: true,
            semantic_actions: true,
            raw_input: true,
            waits: true,
            requires_consent: true,
            reason: None,
        }
    }

    fn list_windows(&self) -> Result<Vec<WindowInfo>, Error> {
        let state = self.locked()?;
        Ok([
            FAKE_WINDOW,
            FAKE_PASSWORD_MANAGER_WINDOW,
            FAKE_ELEVATED_WINDOW,
            FAKE_INACCESSIBLE_WINDOW,
        ]
        .into_iter()
        .filter_map(|window| state.window(window))
        .collect())
    }

    fn list_apps(&self) -> Result<Vec<AppInfo>, Error> {
        let windows = self.list_windows()?;
        let mut apps: Vec<AppInfo> = Vec::new();
        for window in windows {
            if let Some(app) = apps.iter_mut().find(|app| app.pid == window.pid) {
                app.window_count = app.window_count.saturating_add(1);
                app.elevated = app.elevated || window.elevated;
            } else {
                apps.push(AppInfo {
                    pid: window.pid,
                    name: window.process_name.clone(),
                    window_count: 1,
                    elevated: window.elevated,
                    password_manager: window.password_manager,
                });
            }
        }
        Ok(apps)
    }

    fn snapshot(&self, window: i64, limits: SnapshotLimits) -> Result<Snapshot, Error> {
        let mut state = self.locked()?;
        let info = Self::checked_window(&state, window)?;
        let mut root = state.tree();
        // The fake tree is always fully within the caps; the truncation flags are still computed so
        // the response shape is exercised.
        let mut count = 0u32;
        let mut depth_truncated = false;
        truncate(&mut root, 0, limits, &mut count, &mut depth_truncated);
        let snapshot_id = state.register_snapshot();
        let node_count = root.subtree_len();
        Ok(Snapshot {
            snapshot_id,
            window: info,
            root,
            node_count: u32::try_from(node_count).unwrap_or(u32::MAX),
            truncated: u32::try_from(node_count).unwrap_or(u32::MAX) >= limits.max_nodes,
            depth_truncated,
        })
    }

    fn screenshot(&self, window: i64) -> Result<Screenshot, Error> {
        let state = self.locked()?;
        let info = Self::checked_window(&state, window)?;
        let width = 96u32;
        let height = 64u32;
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                let click = u8::try_from(state.click_count % 200).unwrap_or(0);
                rgba.push(u8::try_from(x % 256).unwrap_or(0));
                rgba.push(u8::try_from(y % 256).unwrap_or(0));
                rgba.push(click);
                rgba.push(0xFF);
            }
        }
        let png = encode_png(width, height, &rgba).map_err(Error::Driver)?;
        let sha256 = sha256_hex(&png);
        Ok(Screenshot {
            window,
            png,
            width,
            height,
            sha256,
            bounds: info.bounds,
        })
    }

    fn action(&self, request: &ActionRequest) -> Result<Outcome, Error> {
        let mut state = self.locked()?;
        Self::checked_window(&state, request.window)?;
        if !state.known_snapshot(&request.snapshot) {
            return Err(Error::StaleSnapshot(request.snapshot.clone()));
        }
        let tree = state.tree();
        let node = Self::node(&tree, &request.element)?.clone();
        // Every fake action must be supported by the target node's advertised patterns.
        let required = match &request.action {
            Action::Invoke => "invoke",
            Action::Toggle => "toggle",
            Action::SetValue(_) => "set_value",
            Action::Select => "select",
            Action::Expand | Action::Collapse => "expand_collapse",
            Action::Scroll { .. } => "scroll",
        };
        if !node.patterns.iter().any(|pattern| pattern == required) {
            return Err(Error::UnsupportedAction(required));
        }
        let detail = match &request.action {
            Action::Invoke => {
                state.click_count = state.click_count.saturating_add(1);
                state.label = format!("clicked {}", state.click_count);
                format!("invoked `{}`; label is now `{}`", node.name, state.label)
            }
            Action::Toggle => {
                state.checked = !state.checked;
                format!(
                    "toggled `{}`; value is now `{}`",
                    node.name,
                    if state.checked { "on" } else { "off" }
                )
            }
            Action::SetValue(value) => {
                state.edit.clone_from(value);
                format!("set `{}` to `{value}`", node.name)
            }
            Action::Select => format!("selected `{}`", node.name),
            Action::Expand => format!("expanded `{}`", node.name),
            Action::Collapse => format!("collapsed `{}`", node.name),
            Action::Scroll {
                horizontal,
                vertical,
            } => format!(
                "scrolled `{}` by {}, {}",
                node.name,
                scroll_label(*horizontal),
                scroll_label(*vertical)
            ),
        };
        let snapshot_after = state.register_snapshot();
        Ok(Outcome {
            sent: true,
            effect_verified: true,
            detail,
            snapshot_after: Some(snapshot_after),
            screenshot_sha256: None,
            foreground_changed: false,
        })
    }

    fn type_text(&self, request: &TextRequest) -> Result<Outcome, Error> {
        validate_text(request)?;
        let state = self.locked()?;
        let info = Self::checked_window(&state, request.window)?;
        // The fake driver models the explicit-focus rule: the caller must have focused the element
        // (or the fake window is considered focused for the normal target only).
        if request.window != FAKE_WINDOW {
            return Err(Error::FocusRequired(request.window));
        }
        if let Some(element) = &request.element
            && !element.starts_with("0.")
        {
            return Err(Error::ElementNotFound(element.clone()));
        }
        Ok(Outcome {
            sent: true,
            effect_verified: false,
            detail: format!(
                "typed {} characters into `{}` (fake: no real input is sent)",
                request.text.chars().count(),
                info.title
            ),
            snapshot_after: None,
            screenshot_sha256: None,
            foreground_changed: false,
        })
    }

    fn press_keys(&self, request: &KeyRequest) -> Result<Outcome, Error> {
        if !request.consent {
            return Err(Error::ConsentRequired);
        }
        validate_keys(request).map_err(|refusal| {
            let code = match refusal {
                crate::safety::KeyRefusal::SystemShortcut { .. } => "system_shortcut",
                crate::safety::KeyRefusal::UnknownKey { .. }
                | crate::safety::KeyRefusal::TooManyKeys
                | crate::safety::KeyRefusal::NoFocus => "key_not_allowed",
            };
            Error::Refused {
                code,
                reason: refusal.reason(),
            }
        })?;
        let state = self.locked()?;
        let info = Self::checked_window(&state, request.window)?;
        if request.window != FAKE_WINDOW {
            return Err(Error::FocusRequired(request.window));
        }
        let keys = request
            .keys
            .iter()
            .map(|key| key.trim().to_ascii_lowercase())
            .collect::<Vec<_>>();
        Ok(Outcome {
            sent: true,
            effect_verified: false,
            detail: format!(
                "pressed {} on `{}` (fake: no real input is sent)",
                keys.join("+"),
                info.title
            ),
            snapshot_after: None,
            screenshot_sha256: None,
            foreground_changed: false,
        })
    }

    fn wait(&self, request: &WaitRequest) -> Result<WaitOutcome, Error> {
        let deadline =
            Instant::now() + Duration::from_millis(request.timeout_ms.min(crate::MAX_WAIT_MS));
        let started = Instant::now();
        loop {
            let (matched, snapshot_after, node_count) = {
                let mut state = self.locked()?;
                let info = Self::checked_window(&state, request.window)?;
                let tree = state.tree();
                let matched = match &request.wait_for {
                    WaitFor::Text(text) => tree_contains(&tree, text),
                    WaitFor::Enabled(text) => tree_contains_enabled(&tree, text),
                    WaitFor::WindowTitle(text) => info
                        .title
                        .to_ascii_lowercase()
                        .contains(&text.to_ascii_lowercase()),
                };
                let id = state.register_snapshot();
                (matched, id, tree.subtree_len())
            };
            if matched || Instant::now() >= deadline {
                return Ok(WaitOutcome {
                    matched,
                    waited_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(0),
                    snapshot_after,
                    node_count: u32::try_from(node_count).unwrap_or(u32::MAX),
                });
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn truncate(
    node: &mut Node,
    depth: u32,
    limits: SnapshotLimits,
    count: &mut u32,
    depth_truncated: &mut bool,
) {
    *count = count.saturating_add(1);
    if depth >= limits.max_depth && !node.children.is_empty() {
        node.children.clear();
        *depth_truncated = true;
        return;
    }
    for child in &mut node.children {
        if *count >= limits.max_nodes {
            *depth_truncated = true;
            break;
        }
        truncate(child, depth + 1, limits, count, depth_truncated);
    }
}

fn scroll_label(amount: ScrollAmount) -> &'static str {
    amount.as_str()
}

fn tree_contains(node: &Node, text: &str) -> bool {
    let needle = text.to_ascii_lowercase();
    node.name.to_ascii_lowercase().contains(&needle)
        || node
            .value
            .as_deref()
            .is_some_and(|value| value.to_ascii_lowercase().contains(&needle))
        || node.children.iter().any(|child| tree_contains(child, text))
}

fn tree_contains_enabled(node: &Node, text: &str) -> bool {
    let needle = text.to_ascii_lowercase();
    (node.enabled && node.name.to_ascii_lowercase().contains(&needle))
        || node
            .children
            .iter()
            .any(|child| tree_contains_enabled(child, text))
}

#[cfg(test)]
mod tests {
    use super::{
        FAKE_ELEVATED_WINDOW, FAKE_INACCESSIBLE_WINDOW, FAKE_PASSWORD_MANAGER_WINDOW, FAKE_WINDOW,
        FakeDriver,
    };
    use crate::{
        Action, ActionRequest, Driver, KeyRequest, Modifier, SnapshotLimits, TextRequest, WaitFor,
        WaitRequest,
    };

    fn ready() -> (FakeDriver, crate::Snapshot) {
        let driver = FakeDriver::new();
        let snapshot = driver
            .snapshot(FAKE_WINDOW, SnapshotLimits::default())
            .expect("snapshot");
        (driver, snapshot)
    }

    #[test]
    fn the_fake_desktop_lists_windows_and_apps() {
        let driver = FakeDriver::new();
        let windows = driver.list_windows().expect("windows");
        assert_eq!(windows.len(), 4);
        assert_eq!(windows[0].title, "Fake App");
        assert!(windows[1].password_manager);
        assert!(windows[2].elevated);
        assert!(!windows[3].accessible);
        let apps = driver.list_apps().expect("apps");
        assert_eq!(apps.len(), 4);
        assert_eq!(driver.capabilities().driver, "fake");
    }

    #[test]
    fn the_tree_is_bounded_and_has_stable_snapshot_ids() {
        let (driver, snapshot) = ready();
        assert_eq!(snapshot.root.subtree_len(), 8);
        assert_eq!(snapshot.node_count, 8);
        assert!(!snapshot.truncated);
        assert!(snapshot.snapshot_id.starts_with("snap-fake-"));
        let limited = driver
            .snapshot(
                FAKE_WINDOW,
                SnapshotLimits {
                    max_depth: 1,
                    max_nodes: 100,
                },
            )
            .expect("limited");
        // The root is depth 0 and its direct children are depth 1; no grandchild may appear.
        assert!(!limited.root.children.is_empty());
        assert!(
            limited
                .root
                .children
                .iter()
                .all(|child| child.children.is_empty())
        );
        let node_limited = driver
            .snapshot(
                FAKE_WINDOW,
                SnapshotLimits {
                    max_depth: 8,
                    max_nodes: 3,
                },
            )
            .expect("node-limited");
        assert!(node_limited.truncated);
    }

    #[test]
    fn a_set_value_action_changes_the_tree() {
        let (driver, snapshot) = ready();
        let outcome = driver
            .action(&ActionRequest {
                window: FAKE_WINDOW,
                snapshot: snapshot.snapshot_id.clone(),
                element: "0.2".to_string(),
                action: Action::SetValue("Ada".to_string()),
            })
            .expect("set value");
        assert!(outcome.sent && outcome.effect_verified);
        let after = driver
            .snapshot(FAKE_WINDOW, SnapshotLimits::default())
            .expect("after");
        assert_eq!(
            after.root.find("0.2").and_then(|node| node.value.clone()),
            Some("Ada".to_string())
        );
    }

    #[test]
    fn invoke_updates_the_label_and_an_unknown_pattern_is_typed() {
        let (driver, snapshot) = ready();
        let outcome = driver
            .action(&ActionRequest {
                window: FAKE_WINDOW,
                snapshot: snapshot.snapshot_id.clone(),
                element: "0.1".to_string(),
                action: Action::Invoke,
            })
            .expect("invoke");
        assert!(outcome.detail.contains("clicked 1"));
        let err = driver
            .action(&ActionRequest {
                window: FAKE_WINDOW,
                snapshot: snapshot.snapshot_id,
                element: "0.0".to_string(),
                action: Action::Invoke,
            })
            .expect_err("unsupported");
        assert_eq!(err.code(), "computer_action_unsupported");
    }

    #[test]
    fn safety_refusals_are_typed_and_screenshots_carry_a_digest() {
        let driver = FakeDriver::new();
        for window in [
            FAKE_PASSWORD_MANAGER_WINDOW,
            FAKE_ELEVATED_WINDOW,
            FAKE_INACCESSIBLE_WINDOW,
        ] {
            let error = driver
                .snapshot(window, SnapshotLimits::default())
                .expect_err("refused");
            assert!(
                matches!(
                    error.code(),
                    "password_manager" | "elevated" | "inaccessible"
                ),
                "{window}: {}",
                error.code()
            );
        }
        let screenshot = driver.screenshot(FAKE_WINDOW).expect("screenshot");
        assert_eq!(
            &screenshot.png[..8],
            &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
        );
        assert_eq!(screenshot.sha256.len(), 64);
        assert_eq!((screenshot.width, screenshot.height), (96, 64));
    }

    #[test]
    fn raw_input_requires_consent_and_refuses_system_shortcuts() {
        let driver = FakeDriver::new();
        let refused = driver
            .type_text(&TextRequest {
                window: FAKE_WINDOW,
                text: "hello".into(),
                element: None,
                submit: false,
                consent: false,
            })
            .expect_err("consent");
        assert_eq!(refused.code(), "computer_consent_required");
        let keys = driver
            .press_keys(&KeyRequest {
                window: FAKE_WINDOW,
                modifiers: vec![Modifier::Alt],
                keys: vec!["f4".into()],
                consent: true,
            })
            .expect_err("shortcut");
        assert_eq!(keys.code(), "system_shortcut");
        assert!(
            driver
                .press_keys(&KeyRequest {
                    window: FAKE_WINDOW,
                    modifiers: vec![],
                    keys: vec!["Enter".into()],
                    consent: true,
                })
                .is_ok()
        );
        assert_eq!(
            driver
                .type_text(&TextRequest {
                    window: FAKE_ELEVATED_WINDOW,
                    text: "x".into(),
                    element: None,
                    submit: false,
                    consent: true,
                })
                .expect_err("elevated")
                .code(),
            "elevated"
        );
    }

    #[test]
    fn wait_matches_text_and_times_out_honestly() {
        let driver = FakeDriver::new();
        let matched = driver
            .wait(&WaitRequest {
                window: FAKE_WINDOW,
                wait_for: WaitFor::WindowTitle("fake app".into()),
                timeout_ms: 100,
            })
            .expect("wait");
        assert!(matched.matched);
        assert!(matched.waited_ms < 100);
        let timeout = driver
            .wait(&WaitRequest {
                window: FAKE_WINDOW,
                wait_for: WaitFor::Text("nope-not-present".into()),
                timeout_ms: 25,
            })
            .expect("wait");
        assert!(!timeout.matched);
        assert!(timeout.waited_ms >= 20);
    }

    #[test]
    fn a_stale_snapshot_is_refused() {
        let driver = FakeDriver::new();
        let error = driver
            .action(&ActionRequest {
                window: FAKE_WINDOW,
                snapshot: "snap-fake-999".into(),
                element: "0.1".into(),
                action: Action::Invoke,
            })
            .expect_err("stale");
        assert_eq!(error.code(), "computer_snapshot_stale");
    }

    #[test]
    fn the_key_cap_is_enforced() {
        let driver = FakeDriver::new();
        let error = driver
            .press_keys(&KeyRequest {
                window: FAKE_WINDOW,
                modifiers: vec![],
                keys: vec!["a".into(); crate::MAX_KEYS + 1],
                consent: true,
            })
            .expect_err("too many");
        assert_eq!(error.code(), "key_not_allowed");
    }
}
