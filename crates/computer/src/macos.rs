//! The macOS driver: CoreGraphics window inventory, Accessibility API (`AXUIElement`) tree and
//! semantic actions, ScreenCaptureKit / CoreGraphics window screenshots and `CGEvent` tier-T2 input.
//!
//! # Why the `objc2` bindings directly
//!
//! The alternatives are Cua Driver (MIT driver core, but its own contract requires the *app that owns
//! the TCC grants* to spawn the daemon, which is not `codedond`), the Swift-wrapping
//! `screencapturekit` crate (compiles a Swift shim, so the CI build needs Xcode steps) and the stale
//! `accessibility`/`accessibility-sys` pair. The `objc2` family is pure Rust (no Swift build), MIT or
//! `Zlib OR Apache-2.0 OR MIT`, and already partly in the workspace lock. Versions and the decision
//! record are `docs/research/remaining-alternatives.md` §1; the delivery limits are
//! `docs/computer-use-macos.md`.
//!
//! # Lifetime rules that make this sound
//!
//! Every CoreFoundation / AX / SCK object is created **inside one call** and dropped before it
//! returns; no AX element pointer is stored in a snapshot. A snapshot stores the element's tree path
//! (`0.2.1`), and an action re-resolves the live element from the window. That is why the driver can
//! be `Send + Sync` and why a stale snapshot is a typed error rather than a use-after-free.
//!
//! # TCC identity
//!
//! Accessibility and Screen Recording are granted to the *responsible process* and its designated
//! requirement, not to a path. The engine must therefore be launched by `codedon.app`; a directly
//! spawned `codedond` gets its own TCC identity and the grants will not follow. Status reports the
//! permission state through [`Capabilities`] and every refusal names the System Settings pane and
//! the exact deep link (`docs/computer-use-macos.md` §3).
#![allow(unsafe_code)]

use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::{AnyThread, available};
use objc2_app_kit::{NSRunningApplication, NSWorkspace};
use objc2_application_services::{AXError, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType, CGPoint, CGRect,
    CGSize, Type as CoreFoundationType,
};
use objc2_core_graphics::{
    CGDataProvider, CGEvent, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation,
    CGImage, CGImageAlphaInfo, CGImageByteOrderInfo, CGPreflightScreenCaptureAccess, CGWindowID,
    CGWindowImageOption, CGWindowListCopyWindowInfo, CGWindowListOption,
};
use objc2_foundation::{NSError, NSURL};
use objc2_screen_capture_kit::{
    SCContentFilter, SCScreenshotConfiguration, SCScreenshotManager, SCScreenshotOutput,
    SCShareableContent,
};

use crate::image::{encode_png, sha256_hex};
use crate::safety::{
    check_target, is_password_manager, is_password_manager_bundle, validate_keys, validate_text,
    virtual_key,
};
use crate::{
    Action, ActionRequest, AppInfo, Bounds, Capabilities, Driver, Error, KeyRequest,
    MAX_RETAINED_SNAPSHOTS, MAX_SCREENSHOT_BYTES, Node, Outcome, Screenshot, ScrollAmount,
    Snapshot, SnapshotLimits, TextRequest, WaitFor, WaitOutcome, WaitRequest, WindowInfo,
};

/// The largest window dimension a screenshot may allocate.
const MAX_SCREENSHOT_DIMENSION: u32 = 4096;
/// The maximum number of top-level windows one inventory call reports.
const MAX_WINDOWS: usize = 512;
/// How long an action waits for an observable tree change before reporting `effect_verified:false`.
const ACTION_SETTLE_MS: u64 = 500;
/// The polling interval for waits and action verification.
const POLL_MS: u64 = 60;
/// The maximum characters retained in one node name/value.
const MAX_TEXT_LEN: usize = 256;
/// The System Settings deep link for the Accessibility grant.
pub const ACCESSIBILITY_SETTINGS_URL: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";
/// The System Settings deep link for the Screen Recording grant.
pub const SCREEN_RECORDING_SETTINGS_URL: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture";

/// The driver bound to the `objc2` bindings.
#[derive(Debug)]
pub struct MacosDriver {
    snapshots: Mutex<SnapshotRegistry>,
}

#[derive(Debug)]
struct SnapshotRegistry {
    order: VecDeque<String>,
    counter: u64,
}

impl SnapshotRegistry {
    fn new() -> Self {
        Self {
            order: VecDeque::new(),
            counter: 0,
        }
    }

    fn register(&mut self) -> String {
        self.counter = self.counter.saturating_add(1);
        let id = format!("snap-mac-{}", self.counter);
        self.order.push_back(id.clone());
        while self.order.len() > MAX_RETAINED_SNAPSHOTS {
            self.order.pop_front();
        }
        id
    }

    fn contains(&self, id: &str) -> bool {
        self.order.iter().any(|candidate| candidate == id)
    }
}

impl Default for MacosDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl MacosDriver {
    /// A driver over the current desktop. No accessibility object is created here; each call creates
    /// and releases its own and the process's TCC grants are checked per call.
    #[must_use]
    pub fn new() -> Self {
        Self {
            snapshots: Mutex::new(SnapshotRegistry::new()),
        }
    }

    fn registry(&self) -> Result<std::sync::MutexGuard<'_, SnapshotRegistry>, Error> {
        self.snapshots
            .lock()
            .map_err(|_| Error::Driver("the snapshot registry is poisoned".to_string()))
    }

    fn require_snapshot(&self, snapshot: &str) -> Result<(), Error> {
        if self.registry()?.contains(snapshot) {
            Ok(())
        } else {
            Err(Error::StaleSnapshot(snapshot.to_string()))
        }
    }

    fn checked_window(&self, window: i64) -> Result<WindowInfo, Error> {
        let info = window_info(window)?;
        check_target(&info)?;
        Ok(info)
    }

    fn register_snapshot(&self) -> Result<String, Error> {
        Ok(self.registry()?.register())
    }

    /// Build a snapshot without registering it (the wait/poll path).
    fn build_snapshot(&self, window: i64, limits: SnapshotLimits) -> Result<Snapshot, Error> {
        require_accessibility()?;
        let info = self.checked_window(window)?;
        let names = AxNames::new();
        let root_element = ax_window_element(info.pid, window, &info, &names)?;
        let mut walk = Walk::new(limits);
        let node = build_node(
            &root_element,
            "0",
            0,
            limits,
            &names,
            &mut walk,
            info.bounds,
        );
        let node_count = u32::try_from(node.subtree_len()).unwrap_or(u32::MAX);
        Ok(Snapshot {
            snapshot_id: String::new(),
            window: info,
            root: node,
            node_count,
            truncated: walk.truncated,
            depth_truncated: walk.depth_truncated,
        })
    }

    /// Build a small tree digest for effect verification (tier T2 and action settle).
    fn tree_digest(&self, window: i64) -> Result<u64, Error> {
        require_accessibility()?;
        let info = window_info(window)?;
        let names = AxNames::new();
        let root = ax_window_element(info.pid, window, &info, &names)?;
        let limits = SnapshotLimits {
            max_depth: 3,
            max_nodes: 200,
        };
        let mut walk = Walk::new(limits);
        let node = build_node(&root, "0", 0, limits, &names, &mut walk, info.bounds);
        Ok(digest_node(&node))
    }

    fn wait_for_digest_change(&self, window: i64, before: u64) -> Result<bool, Error> {
        let deadline = Instant::now() + Duration::from_millis(ACTION_SETTLE_MS);
        loop {
            if self.tree_digest(window)? != before {
                return Ok(true);
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            std::thread::sleep(Duration::from_millis(POLL_MS));
        }
    }
}

impl Driver for MacosDriver {
    fn capabilities(&self) -> Capabilities {
        let accessibility = accessibility_trusted();
        let screen_recording = screen_recording_allowed();
        let reason = if !accessibility {
            Some(accessibility_hint())
        } else if !screen_recording {
            Some(screen_recording_hint())
        } else {
            None
        };
        Capabilities {
            platform: "macos".to_string(),
            driver: "axscreencapture".to_string(),
            available: accessibility,
            tree: accessibility,
            screenshot: screen_recording,
            semantic_actions: accessibility,
            raw_input: accessibility,
            waits: accessibility,
            requires_consent: true,
            reason,
        }
    }

    fn list_windows(&self) -> Result<Vec<WindowInfo>, Error> {
        let rows = cg_window_list()?;
        let accessibility = accessibility_trusted();
        let mut titles: HashMap<u32, HashMap<i64, String>> = HashMap::new();
        let mut windows = Vec::new();
        for row in rows {
            let identity = process_identity(row.pid, &row.owner_name);
            let title = if row.title.is_empty() {
                if accessibility {
                    titles
                        .entry(row.pid)
                        .or_insert_with(|| ax_window_titles_for_pid(row.pid))
                        .get(&row.window_id)
                        .cloned()
                        .unwrap_or_default()
                } else {
                    String::new()
                }
            } else {
                row.title
            };
            windows.push(WindowInfo {
                window_id: row.window_id,
                pid: row.pid,
                process_name: identity.name,
                title,
                class_name: identity.bundle_id,
                bounds: bounds_from_cg(row.bounds),
                visible: row.onscreen && row.alpha > 0.0,
                elevated: identity.elevated,
                accessible: identity.accessible,
                password_manager: identity.password_manager,
            });
        }
        Ok(windows)
    }

    fn list_apps(&self) -> Result<Vec<AppInfo>, Error> {
        let mut apps: Vec<AppInfo> = Vec::new();
        for window in self.list_windows()? {
            if let Some(app) = apps.iter_mut().find(|app| app.pid == window.pid) {
                app.window_count = app.window_count.saturating_add(1);
                app.elevated = app.elevated || window.elevated;
                app.password_manager = app.password_manager || window.password_manager;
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
        apps.sort_by_key(|app| app.pid);
        Ok(apps)
    }

    fn snapshot(&self, window: i64, limits: SnapshotLimits) -> Result<Snapshot, Error> {
        let mut snapshot = self.build_snapshot(window, limits)?;
        snapshot.snapshot_id = self.register_snapshot()?;
        Ok(snapshot)
    }

    fn screenshot(&self, window: i64) -> Result<Screenshot, Error> {
        require_screen_recording()?;
        let info = self.checked_window(window)?;
        let (png, width, height) = capture_window(window, &info)?;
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
        require_accessibility()?;
        let info = self.checked_window(request.window)?;
        self.require_snapshot(&request.snapshot)?;
        let names = AxNames::new();
        let root = ax_window_element(info.pid, request.window, &info, &names)?;
        let before = element_signature(&root, &request.element, &names).ok();
        let target = resolve_element(&root, &request.element, &names)?;
        apply_action(&target, &request.action, &names)?;
        let expected_value = match &request.action {
            Action::SetValue(value) => Some(value.clone()),
            _ => None,
        };
        let deadline = Instant::now() + Duration::from_millis(ACTION_SETTLE_MS);
        let mut verified = false;
        let mut observed = String::new();
        loop {
            let current = element_signature(&root, &request.element, &names).ok();
            match (&before, &current) {
                (None, None) => {}
                (None, Some(_)) => {
                    verified = true;
                    observed = "the element appeared".to_string();
                }
                (Some(_), None) => {
                    verified = true;
                    observed = "the element is no longer in the tree".to_string();
                }
                (Some(before), Some(after)) if before != after => {
                    verified = true;
                    observed = format!("the element changed from `{before}` to `{after}`");
                }
                (Some(_), Some(after)) => {
                    if let Some(value) = &expected_value
                        && after.contains(&format!("value={value}|"))
                    {
                        verified = true;
                        observed = format!("the value is now `{value}`");
                    }
                }
            }
            if verified || Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(POLL_MS));
        }
        let after = self.snapshot(request.window, SnapshotLimits::default())?;
        if observed.is_empty() {
            observed = format!(
                "`{}` on `{}` returned; no observable accessibility-tree change in \
                 {ACTION_SETTLE_MS} ms",
                request.action.as_str(),
                info.title
            );
        }
        Ok(Outcome {
            sent: true,
            effect_verified: verified,
            detail: observed,
            snapshot_after: Some(after.snapshot_id),
            screenshot_sha256: None,
            foreground_changed: false,
        })
    }

    fn type_text(&self, request: &TextRequest) -> Result<Outcome, Error> {
        validate_text(request)?;
        require_accessibility()?;
        let info = self.checked_window(request.window)?;
        let names = AxNames::new();
        require_focus(request.window, info.pid)?;
        if let Some(element) = &request.element {
            let root = ax_window_element(info.pid, request.window, &info, &names)?;
            let target = resolve_element(&root, element, &names)?;
            focus_element(&target, &names)?;
        }
        let before = self.tree_digest(request.window)?;
        send_text(&request.text)?;
        if request.submit {
            send_keys(&[], &["enter".to_string()])?;
        }
        let verified = self.wait_for_digest_change(request.window, before)?;
        let after = self.snapshot(request.window, SnapshotLimits::default())?;
        Ok(Outcome {
            sent: true,
            effect_verified: verified,
            detail: if verified {
                format!(
                    "typed {} characters into `{}`; the accessibility tree changed",
                    request.text.chars().count(),
                    info.title
                )
            } else {
                format!(
                    "CGEvent accepted {} characters for `{}`; no tree change was exposed within \
                     {ACTION_SETTLE_MS} ms",
                    request.text.chars().count(),
                    info.title
                )
            },
            snapshot_after: Some(after.snapshot_id),
            screenshot_sha256: None,
            foreground_changed: false,
        })
    }

    fn press_keys(&self, request: &KeyRequest) -> Result<Outcome, Error> {
        if !request.consent {
            return Err(Error::ConsentRequired);
        }
        validate_keys(request).map_err(|refusal| Error::Refused {
            code: "system_shortcut",
            reason: refusal.reason(),
        })?;
        require_accessibility()?;
        let info = self.checked_window(request.window)?;
        require_focus(request.window, info.pid)?;
        let before = self.tree_digest(request.window)?;
        let modifiers: Vec<String> = request
            .modifiers
            .iter()
            .map(|modifier| modifier.as_str().to_string())
            .collect();
        send_keys(&modifiers, &request.keys)?;
        let verified = self.wait_for_digest_change(request.window, before)?;
        let after = self.snapshot(request.window, SnapshotLimits::default())?;
        let pressed = format!("{}+{}", modifiers.join("+"), request.keys.join("+"));
        Ok(Outcome {
            sent: true,
            effect_verified: verified,
            detail: if verified {
                format!(
                    "pressed {pressed} in `{}`; the accessibility tree changed",
                    info.title
                )
            } else {
                format!(
                    "CGEvent accepted {pressed} for `{}`; no tree change was exposed within \
                     {ACTION_SETTLE_MS} ms",
                    info.title
                )
            },
            snapshot_after: Some(after.snapshot_id),
            screenshot_sha256: None,
            foreground_changed: false,
        })
    }

    fn wait(&self, request: &WaitRequest) -> Result<WaitOutcome, Error> {
        let timeout = request.timeout_ms.min(crate::MAX_WAIT_MS);
        let deadline = Instant::now() + Duration::from_millis(timeout);
        let started = Instant::now();
        loop {
            let info = window_info(request.window)?;
            let matched = match &request.wait_for {
                WaitFor::WindowTitle(text) => {
                    info.title.to_lowercase().contains(&text.to_lowercase())
                }
                WaitFor::Text(text) => {
                    require_accessibility()?;
                    check_target(&info)?;
                    let snapshot =
                        self.build_snapshot(request.window, SnapshotLimits::default())?;
                    tree_contains(&snapshot.root, text, false)
                }
                WaitFor::Enabled(text) => {
                    require_accessibility()?;
                    check_target(&info)?;
                    let snapshot =
                        self.build_snapshot(request.window, SnapshotLimits::default())?;
                    tree_contains(&snapshot.root, text, true)
                }
            };
            if matched || Instant::now() >= deadline {
                let final_snapshot = self.snapshot(request.window, SnapshotLimits::default())?;
                return Ok(WaitOutcome {
                    matched,
                    waited_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(0),
                    snapshot_after: final_snapshot.snapshot_id,
                    node_count: final_snapshot.node_count,
                });
            }
            std::thread::sleep(Duration::from_millis(POLL_MS));
        }
    }
}

// ── permissions ─────────────────────────────────────────────────────────────────────────────

/// True when this process currently holds the Accessibility (AX) TCC grant.
#[must_use]
pub fn accessibility_trusted() -> bool {
    // SAFETY: `AXIsProcessTrusted` takes no arguments and only reads the current process's TCC
    // state; it cannot dereference caller memory.
    unsafe { objc2_application_services::AXIsProcessTrusted() }
}

/// True when this process currently holds the Screen Recording TCC grant.
#[must_use]
pub fn screen_recording_allowed() -> bool {
    CGPreflightScreenCaptureAccess()
}

fn accessibility_hint() -> String {
    format!(
        "Accessibility permission is not granted to this process (kAXErrorAPIDisabled, -25211). \
         Open System Settings → Privacy & Security → Accessibility, enable codedon, then restart \
         the engine; a directly spawned codedond does not inherit the app's TCC identity. \
         Deep link: {ACCESSIBILITY_SETTINGS_URL}"
    )
}

fn screen_recording_hint() -> String {
    format!(
        "Screen Recording permission is not granted to this process, so window screenshots are \
         unavailable. Open System Settings → Privacy & Security → Screen Recording, enable \
         codedon, then restart the engine; macOS 15 may periodically request re-consent. \
         Deep link: {SCREEN_RECORDING_SETTINGS_URL}"
    )
}

fn permission_error(permission: &'static str, hint: String) -> Error {
    Error::Refused {
        code: permission,
        reason: hint,
    }
}

fn require_accessibility() -> Result<(), Error> {
    if accessibility_trusted() {
        Ok(())
    } else {
        Err(permission_error(
            "permission_accessibility",
            accessibility_hint(),
        ))
    }
}

fn require_screen_recording() -> Result<(), Error> {
    if screen_recording_allowed() {
        Ok(())
    } else {
        Err(permission_error(
            "permission_screen_recording",
            screen_recording_hint(),
        ))
    }
}

fn ax_error(error: AXError, context: &str) -> Error {
    match error {
        AXError::APIDisabled => permission_error("permission_accessibility", accessibility_hint()),
        AXError::InvalidUIElement => Error::Driver(format!(
            "{context}: the accessibility element is no longer valid; take a fresh snapshot"
        )),
        AXError::CannotComplete => Error::Driver(format!(
            "{context}: the target application did not answer the accessibility request"
        )),
        other => Error::Driver(format!("{context}: accessibility error {other:?}")),
    }
}

// ── window / process inventory (CoreGraphics + AppKit) ─────────────────────────────────────

struct CgWindowRow {
    window_id: i64,
    pid: u32,
    title: String,
    owner_name: String,
    bounds: CGRect,
    alpha: f64,
    onscreen: bool,
}

fn truncate_text(value: &str) -> String {
    let mut text: String = value.chars().take(MAX_TEXT_LEN).collect();
    if value.chars().count() > MAX_TEXT_LEN {
        text.push('…');
    }
    text
}

fn bounds_from_cg(rect: CGRect) -> Bounds {
    let x = rect.origin.x.round();
    let y = rect.origin.y.round();
    let width = rect.size.width.round();
    let height = rect.size.height.round();
    Bounds {
        x: clamp_i32(x),
        y: clamp_i32(y),
        width: u32::try_from(width.max(0.0) as i64).unwrap_or(0),
        height: u32::try_from(height.max(0.0) as i64).unwrap_or(0),
    }
}

fn clamp_i32(value: f64) -> i32 {
    if value <= f64::from(i32::MIN) {
        i32::MIN
    } else if value >= f64::from(i32::MAX) {
        i32::MAX
    } else {
        value as i32
    }
}

/// Read one value out of a `CFDictionary` whose keys are strings.
fn dict_string_value(dict: &CFDictionary, key: &CFString) -> Option<String> {
    let typed: &CFDictionary<CFType, CFType> = unsafe {
        // SAFETY: a CGWindowList description dictionary is a CFDictionary whose keys are CFStrings;
        // reinterpreting the generic parameters does not change the object.
        dict.cast_unchecked()
    };
    let value = typed.get(key)?;
    Some(truncate_text(
        &value.downcast_ref::<CFString>()?.to_string(),
    ))
}

fn dict_number_i64(dict: &CFDictionary, key: &CFString) -> Option<i64> {
    let typed: &CFDictionary<CFType, CFType> = unsafe {
        // SAFETY: same contract as `dict_string_value`.
        dict.cast_unchecked()
    };
    typed.get(key)?.downcast_ref::<CFNumber>()?.as_i64()
}

fn dict_bool(dict: &CFDictionary, key: &CFString) -> Option<bool> {
    let typed: &CFDictionary<CFType, CFType> = unsafe {
        // SAFETY: same contract as `dict_string_value`.
        dict.cast_unchecked()
    };
    typed
        .get(key)?
        .downcast_ref::<CFBoolean>()
        .map(CFBoolean::as_bool)
}

fn cg_window_list() -> Result<Vec<CgWindowRow>, Error> {
    let options =
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let array = CGWindowListCopyWindowInfo(options, 0).ok_or_else(|| {
        Error::Driver("CGWindowListCopyWindowInfo returned no window list".to_string())
    })?;
    // SAFETY: CGWindowListCopyWindowInfo returns a CFArray of CFDictionary descriptions.
    let dictionaries: &CFArray<CFDictionary> = unsafe { array.cast_unchecked() };
    // SAFETY: these CoreGraphics `kCGWindow*` symbols are immutable framework CFString constants;
    // reading the static reference cannot alias or invalidate caller data.
    let (number_key, pid_key, layer_key, bounds_key, name_key, owner_key, alpha_key, onscreen_key) = unsafe {
        (
            objc2_core_graphics::kCGWindowNumber,
            objc2_core_graphics::kCGWindowOwnerPID,
            objc2_core_graphics::kCGWindowLayer,
            objc2_core_graphics::kCGWindowBounds,
            objc2_core_graphics::kCGWindowName,
            objc2_core_graphics::kCGWindowOwnerName,
            objc2_core_graphics::kCGWindowAlpha,
            objc2_core_graphics::kCGWindowIsOnscreen,
        )
    };
    let mut rows = Vec::new();
    for dict in dictionaries.iter().take(MAX_WINDOWS) {
        let Some(window_id) = dict_number_i64(&dict, number_key) else {
            continue;
        };
        let Some(pid) = dict_number_i64(&dict, pid_key) else {
            continue;
        };
        let Some(layer) = dict_number_i64(&dict, layer_key) else {
            continue;
        };
        // Layer 0 is the normal application window plane. Menu bars, the Dock, tooltips, control
        // centre and wallpaper live on other layers and are not actionable app windows.
        if layer != 0 || window_id <= 0 || window_id > i64::from(u32::MAX) {
            continue;
        }
        let bounds_pointer: Option<*const CFDictionary> = {
            let typed: &CFDictionary<CFType, CFType> = unsafe {
                // SAFETY: same CFDictionary contract as `dict_number_i64`.
                dict.cast_unchecked()
            };
            typed.get(bounds_key).and_then(|value| {
                value
                    .downcast_ref::<CFDictionary>()
                    .map(|bounds| bounds as *const CFDictionary)
            })
        };
        let Some(bounds_pointer) = bounds_pointer else {
            continue;
        };
        let mut rect = CGRect::ZERO;
        // SAFETY: `bounds_pointer` points into the CFDictionary value kept alive by `dict`;
        // CGRectMakeWithDictionaryRepresentation only reads it and writes into `rect`.
        let decoded = unsafe {
            objc2_core_graphics::CGRectMakeWithDictionaryRepresentation(
                Some(&*bounds_pointer),
                &raw mut rect,
            )
        };
        if !decoded || rect.is_empty() {
            continue;
        }
        let title = dict_string_value(&dict, name_key).unwrap_or_default();
        let owner_name = dict_string_value(&dict, owner_key).unwrap_or_default();
        let alpha = {
            let typed: &CFDictionary<CFType, CFType> = unsafe {
                // SAFETY: same CFDictionary contract as `dict_number_i64`.
                dict.cast_unchecked()
            };
            typed
                .get(alpha_key)
                .and_then(|value| value.downcast_ref::<CFNumber>().and_then(CFNumber::as_f64))
                .unwrap_or(1.0)
        };
        let onscreen = dict_bool(&dict, onscreen_key).unwrap_or(true);
        rows.push(CgWindowRow {
            window_id,
            pid: u32::try_from(pid).unwrap_or(0),
            title,
            owner_name,
            bounds: rect,
            alpha,
            onscreen,
        });
    }
    Ok(rows)
}

struct ProcessIdentity {
    name: String,
    bundle_id: String,
    elevated: bool,
    accessible: bool,
    password_manager: bool,
}

/// `(alive, protected)`: a signal-0 probe checks existence and signal permission without sending a
/// signal. `EPERM` means the target belongs to another user or a protected process and is recorded
/// as elevated/inaccessible (macOS has no integrity level of its own).
fn probe_process(pid: u32) -> (bool, bool) {
    if pid == 0 {
        return (false, true);
    }
    let result = unsafe {
        // SAFETY: signal 0 performs only the existence/permission check; it never delivers a signal.
        libc::kill(pid as libc::pid_t, 0)
    };
    if result == 0 {
        return (true, false);
    }
    let error = std::io::Error::last_os_error().raw_os_error();
    if error == Some(libc::EPERM) {
        (true, true)
    } else {
        (false, false)
    }
}

fn process_identity(pid: u32, fallback_name: &str) -> ProcessIdentity {
    let application =
        NSRunningApplication::runningApplicationWithProcessIdentifier(pid as libc::pid_t);
    let localized = application
        .as_ref()
        .and_then(|application| application.localizedName())
        .map(|name| name.to_string())
        .unwrap_or_default();
    let bundle_id = application
        .as_ref()
        .and_then(|application| application.bundleIdentifier())
        .map(|bundle| bundle.to_string())
        .unwrap_or_default();
    let executable = application
        .as_ref()
        .and_then(|application| application.executableURL())
        .and_then(|url| executable_name(&url));
    let name = executable
        .filter(|name| !name.is_empty())
        .or_else(|| Some(localized.clone()).filter(|name| !name.is_empty()))
        .unwrap_or_else(|| fallback_name.to_string());
    let (alive, protected) = probe_process(pid);
    let password_manager = is_password_manager(&name)
        || is_password_manager(&localized)
        || is_password_manager_bundle(&bundle_id);
    ProcessIdentity {
        name: truncate_text(&name),
        bundle_id: truncate_text(&bundle_id),
        elevated: protected,
        accessible: alive && !protected,
        password_manager,
    }
}

fn executable_name(url: &NSURL) -> Option<String> {
    url.lastPathComponent().map(|name| name.to_string())
}

fn window_info(window_id: i64) -> Result<WindowInfo, Error> {
    let rows = cg_window_list()?;
    let row = rows
        .into_iter()
        .find(|row| row.window_id == window_id)
        .ok_or(Error::WindowNotFound(window_id))?;
    let identity = process_identity(row.pid, &row.owner_name);
    let title = if row.title.is_empty() && accessibility_trusted() {
        ax_window_titles_for_pid(row.pid)
            .remove(&window_id)
            .unwrap_or_default()
    } else {
        row.title
    };
    Ok(WindowInfo {
        window_id,
        pid: row.pid,
        process_name: identity.name,
        title,
        class_name: identity.bundle_id,
        bounds: bounds_from_cg(row.bounds),
        visible: row.onscreen && row.alpha > 0.0,
        elevated: identity.elevated,
        accessible: identity.accessible,
        password_manager: identity.password_manager,
    })
}

fn require_focus(window_id: i64, pid: u32) -> Result<(), Error> {
    let workspace = NSWorkspace::sharedWorkspace();
    let frontmost = workspace.frontmostApplication();
    if frontmost
        .as_ref()
        .is_some_and(|application| application.processIdentifier() == pid as libc::pid_t)
    {
        return Ok(());
    }
    Err(Error::FocusRequired(window_id))
}

// ── Accessibility names and attribute helpers ─────────────────────────────────────────────

/// The CFString attribute/action names the driver uses. AX has no generated constants for these in
/// `objc2-application-services` 0.3.2 (the header exposes them as CFString externs that the binding
/// generator skips), so they are the documented `AX*` spellings. They are built once per call
/// because CoreFoundation strings are not `Send + Sync` and cannot be stored in a static.
struct AxNames {
    role: CFRetained<CFString>,
    title: CFRetained<CFString>,
    description: CFRetained<CFString>,
    value: CFRetained<CFString>,
    enabled: CFRetained<CFString>,
    children: CFRetained<CFString>,
    position: CFRetained<CFString>,
    size: CFRetained<CFString>,
    focused: CFRetained<CFString>,
    selected: CFRetained<CFString>,
    expanded: CFRetained<CFString>,
    windows: CFRetained<CFString>,
    window_number: CFRetained<CFString>,
    press: CFRetained<CFString>,
    expand: CFRetained<CFString>,
    collapse: CFRetained<CFString>,
    increment: CFRetained<CFString>,
    decrement: CFRetained<CFString>,
    scroll_up_page: CFRetained<CFString>,
    scroll_down_page: CFRetained<CFString>,
    scroll_left_page: CFRetained<CFString>,
    scroll_right_page: CFRetained<CFString>,
}

fn name(value: &'static str) -> CFRetained<CFString> {
    CFString::from_static_str(value)
}

impl AxNames {
    fn new() -> Self {
        Self {
            role: name("AXRole"),
            title: name("AXTitle"),
            description: name("AXDescription"),
            value: name("AXValue"),
            enabled: name("AXEnabled"),
            children: name("AXChildren"),
            position: name("AXPosition"),
            size: name("AXSize"),
            focused: name("AXFocused"),
            selected: name("AXSelected"),
            expanded: name("AXExpanded"),
            windows: name("AXWindows"),
            window_number: name("AXWindowNumber"),
            press: name("AXPress"),
            expand: name("AXExpand"),
            collapse: name("AXCollapse"),
            increment: name("AXIncrement"),
            decrement: name("AXDecrement"),
            scroll_up_page: name("AXScrollUpByPage"),
            scroll_down_page: name("AXScrollDownByPage"),
            scroll_left_page: name("AXScrollLeftByPage"),
            scroll_right_page: name("AXScrollRightByPage"),
        }
    }
}

fn copy_attribute(
    element: &AXUIElement,
    attribute: &CFString,
) -> Result<Option<CFRetained<CFType>>, Error> {
    let mut raw: *const CFType = std::ptr::null();
    // SAFETY: `element` and `attribute` are live for the call; `raw` is a valid out-parameter that
    // receives a +1 reference on kAXErrorSuccess and is left null otherwise.
    let error = unsafe { element.copy_attribute_value(attribute, NonNull::from(&mut raw)) };
    if error == AXError::Success {
        let Some(pointer) = NonNull::new(raw.cast_mut()) else {
            return Ok(None);
        };
        // SAFETY: a successful copy returns a +1 reference; `CFRetained` takes ownership of it.
        Ok(Some(unsafe { CFRetained::from_raw(pointer) }))
    } else if error == AXError::APIDisabled {
        Err(permission_error(
            "permission_accessibility",
            accessibility_hint(),
        ))
    } else {
        // AttributeUnsupported / NoValue / InvalidUIElement on one node are absence, not failure.
        Ok(None)
    }
}

fn attribute_string(element: &AXUIElement, attribute: &CFString) -> Result<Option<String>, Error> {
    Ok(copy_attribute(element, attribute)?
        .and_then(|value| value.downcast_ref::<CFString>().map(ToString::to_string))
        .map(|value| truncate_text(&value)))
}

fn attribute_bool(element: &AXUIElement, attribute: &CFString) -> Option<bool> {
    copy_attribute(element, attribute)
        .ok()
        .flatten()
        .and_then(|value| value.downcast_ref::<CFBoolean>().map(CFBoolean::as_bool))
}

fn attribute_number(element: &AXUIElement, attribute: &CFString) -> Option<i64> {
    copy_attribute(element, attribute)
        .ok()
        .flatten()
        .and_then(|value| value.downcast_ref::<CFNumber>().and_then(CFNumber::as_i64))
}

fn attribute_elements(
    element: &AXUIElement,
    attribute: &CFString,
) -> Result<Vec<CFRetained<AXUIElement>>, Error> {
    let Some(value) = copy_attribute(element, attribute)? else {
        return Ok(Vec::new());
    };
    let Some(array) = value.downcast_ref::<CFArray>() else {
        return Ok(Vec::new());
    };
    // SAFETY: AXChildren/AXWindows are documented CFArrays of AXUIElementRef values.
    let elements: &CFArray<AXUIElement> = unsafe { array.cast_unchecked() };
    Ok(elements.to_vec())
}

fn attribute_settable(element: &AXUIElement, attribute: &CFString) -> Option<bool> {
    let mut settable: u8 = 0;
    // SAFETY: `element` and `attribute` are live; `settable` is a valid out-parameter for a Boolean.
    let error = unsafe { element.is_attribute_settable(attribute, NonNull::from(&mut settable)) };
    if error == AXError::Success {
        Some(settable != 0)
    } else {
        None
    }
}

fn action_names(element: &AXUIElement) -> Vec<String> {
    let mut raw: *const CFArray = std::ptr::null();
    // SAFETY: `element` is live and `raw` is a valid out-parameter; on success it receives a +1
    // CFArray of CFString action names.
    let error = unsafe { element.copy_action_names(NonNull::from(&mut raw)) };
    if error != AXError::Success {
        return Vec::new();
    }
    let Some(pointer) = NonNull::new(raw.cast_mut()) else {
        return Vec::new();
    };
    // SAFETY: successful copy returns a +1 reference; `CFRetained` takes ownership.
    let array = unsafe { CFRetained::from_raw(pointer) };
    // SAFETY: AX action names are CFStrings.
    let names: &CFArray<CFString> = unsafe { array.cast_unchecked() };
    names.iter().map(|name| name.to_string()).collect()
}

fn perform(element: &AXUIElement, action: &CFString) -> Result<(), Error> {
    // SAFETY: `element` and `action` are live; AXUIElementPerformAction is the documented request.
    let error = unsafe { element.perform_action(action) };
    if error == AXError::Success {
        Ok(())
    } else if error == AXError::ActionUnsupported {
        Err(Error::UnsupportedAction("the accessibility action"))
    } else {
        Err(ax_error(error, "the accessibility action failed"))
    }
}

fn set_attribute(element: &AXUIElement, attribute: &CFString, value: &CFType) -> Result<(), Error> {
    // SAFETY: `element` and `attribute` are live, and `value` is a CFType of the attribute's
    // documented type; the AX call neither retains nor frees it.
    let error = unsafe { element.set_attribute_value(attribute, value) };
    if error == AXError::Success {
        Ok(())
    } else {
        Err(ax_error(
            error,
            "setting the accessibility attribute failed",
        ))
    }
}

fn set_bool(element: &AXUIElement, attribute: &CFString, value: bool) -> Result<(), Error> {
    let boolean = CFBoolean::new(value);
    let value: &CFType = boolean;
    set_attribute(element, attribute, value)
}

fn set_text(element: &AXUIElement, attribute: &CFString, text: &str) -> Result<(), Error> {
    let string = CFString::from_str(text);
    let value: &CFType = &string;
    set_attribute(element, attribute, value)
}

fn ax_point(element: &AXUIElement, attribute: &CFString) -> Option<CGPoint> {
    let value = copy_attribute(element, attribute).ok().flatten()?;
    let ax_value = value.downcast_ref::<AXValue>()?;
    let mut point = CGPoint::default();
    // SAFETY: `ax_value` is a live AXValue and `point` is a writable CGPoint; the call fails
    // (returns false) when the stored type is not CGPoint and writes nothing.
    let decoded = unsafe {
        ax_value.value(
            AXValueType::CGPoint,
            NonNull::from(&mut point).cast::<c_void>(),
        )
    };
    if decoded { Some(point) } else { None }
}

fn ax_size(element: &AXUIElement, attribute: &CFString) -> Option<CGSize> {
    let value = copy_attribute(element, attribute).ok().flatten()?;
    let ax_value = value.downcast_ref::<AXValue>()?;
    let mut size = CGSize::default();
    // SAFETY: same contract as `ax_point`, with the CGSize type.
    let decoded = unsafe {
        ax_value.value(
            AXValueType::CGSize,
            NonNull::from(&mut size).cast::<c_void>(),
        )
    };
    if decoded { Some(size) } else { None }
}

fn element_bounds(element: &AXUIElement, names: &AxNames) -> Option<Bounds> {
    let point = ax_point(element, &names.position)?;
    let size = ax_size(element, &names.size)?;
    if !(size.width > 0.0 && size.height > 0.0) {
        return None;
    }
    Some(Bounds {
        x: clamp_i32(point.x),
        y: clamp_i32(point.y),
        width: u32::try_from(size.width.round().max(0.0) as i64).unwrap_or(0),
        height: u32::try_from(size.height.round().max(0.0) as i64).unwrap_or(0),
    })
}

fn attribute_value_text(element: &AXUIElement, names: &AxNames) -> Option<String> {
    let value = copy_attribute(element, &names.value).ok().flatten()?;
    if let Some(string) = value.downcast_ref::<CFString>() {
        let text = truncate_text(&string.to_string());
        return if text.is_empty() { None } else { Some(text) };
    }
    if let Some(number) = value.downcast_ref::<CFNumber>() {
        if let Some(integer) = number.as_i64() {
            return Some(integer.to_string());
        }
        if let Some(float) = number.as_f64() {
            return Some(format!("{float}"));
        }
        return None;
    }
    value
        .downcast_ref::<CFBoolean>()
        .map(|boolean| if boolean.as_bool() { "true" } else { "false" }.to_string())
}

/// The AX application element for one pid, or a typed error when Accessibility is not granted.
fn ax_application(pid: u32) -> Result<CFRetained<AXUIElement>, Error> {
    // SAFETY: AXUIElementCreateApplication takes a pid and returns a +1 AXUIElementRef; it never
    // dereferences caller memory.
    Ok(unsafe { AXUIElement::new_application(pid as libc::pid_t) })
}

/// The AX window element matching a CGWindowID. Joins on the documented `AXWindowNumber` attribute
/// first, then on the window rectangle, and accepts a single-window app as the last resort.
fn ax_window_element(
    pid: u32,
    window_id: i64,
    info: &WindowInfo,
    names: &AxNames,
) -> Result<CFRetained<AXUIElement>, Error> {
    let application = ax_application(pid)?;
    let windows = attribute_elements(&application, &names.windows)?;
    for window in &windows {
        if attribute_number(window, &names.window_number) == Some(window_id) {
            return Ok(window.clone());
        }
    }
    if let Some(window) = windows.iter().find(|window| {
        element_bounds(window, names).is_some_and(|bounds| bounds_close(bounds, info.bounds))
    }) {
        return Ok(window.clone());
    }
    if windows.len() == 1 {
        return Ok(windows[0].clone());
    }
    Err(Error::Driver(format!(
        "the accessibility tree did not expose window `{}` (the window may be minimized, on \
         another Space, or its application may not support the AX windows attribute)",
        info.title
    )))
}

fn bounds_close(left: Bounds, right: Bounds) -> bool {
    const TOLERANCE: i64 = 2;
    let close = |a: i32, b: i32| (i64::from(a) - i64::from(b)).abs() <= TOLERANCE;
    let close_size = |a: u32, b: u32| (i64::from(a) - i64::from(b)).abs() <= TOLERANCE;
    close(left.x, right.x)
        && close(left.y, right.y)
        && close_size(left.width, right.width)
        && close_size(left.height, right.height)
}

fn ax_window_titles_for_pid(pid: u32) -> HashMap<i64, String> {
    let names = AxNames::new();
    let mut titles = HashMap::new();
    let Ok(application) = ax_application(pid) else {
        return titles;
    };
    let Ok(windows) = attribute_elements(&application, &names.windows) else {
        return titles;
    };
    for window in windows {
        let Some(number) = attribute_number(&window, &names.window_number) else {
            continue;
        };
        let Some(title) = attribute_string(&window, &names.title).ok().flatten() else {
            continue;
        };
        if !title.is_empty() {
            titles.insert(number, title);
        }
    }
    titles
}

// ── snapshot tree ───────────────────────────────────────────────────────────────────────────

struct Walk {
    limits: SnapshotLimits,
    seen: u32,
    truncated: bool,
    depth_truncated: bool,
}

impl Walk {
    fn new(limits: SnapshotLimits) -> Self {
        Self {
            limits,
            seen: 0,
            truncated: false,
            depth_truncated: false,
        }
    }

    fn take(&mut self) -> bool {
        if self.seen >= self.limits.max_nodes {
            self.truncated = true;
            return false;
        }
        self.seen = self.seen.saturating_add(1);
        true
    }
}

fn build_node(
    element: &AXUIElement,
    path: &str,
    depth: u32,
    limits: SnapshotLimits,
    names: &AxNames,
    walk: &mut Walk,
    window_bounds: Bounds,
) -> Node {
    if !walk.take() {
        return truncated_node(path);
    }
    let role = attribute_string(element, &names.role)
        .ok()
        .flatten()
        .map_or_else(|| "unknown".to_string(), |raw| role_name(&raw));
    let value = attribute_value_text(element, names);
    let title = attribute_string(element, &names.title).ok().flatten();
    let description = attribute_string(element, &names.description).ok().flatten();
    let node_name = title
        .filter(|title| !title.is_empty())
        .or_else(|| description.filter(|description| !description.is_empty()))
        .or_else(|| {
            if matches!(role.as_str(), "static_text" | "text" | "heading") {
                value.clone()
            } else {
                None
            }
        })
        .unwrap_or_default();
    let enabled = attribute_bool(element, &names.enabled).unwrap_or(true);
    let bounds = element_bounds(element, names);
    let offscreen = is_offscreen(bounds, window_bounds);
    let actions = action_names(element);
    let value_settable = attribute_settable(element, &names.value) == Some(true);
    let selected_settable = attribute_settable(element, &names.selected) == Some(true);
    let expanded = attribute_bool(element, &names.expanded);
    let patterns = project_patterns(
        &role,
        &actions,
        value_settable,
        selected_settable,
        expanded.is_some(),
    );
    let mut node = Node {
        id: path.to_string(),
        role,
        name: node_name,
        value,
        enabled,
        offscreen,
        patterns,
        bounds,
        children: Vec::new(),
    };
    let children = attribute_elements(element, &names.children).unwrap_or_default();
    if depth >= limits.max_depth {
        if !children.is_empty() {
            walk.depth_truncated = true;
        }
        return node;
    }
    for (index, child) in children.iter().enumerate() {
        if walk.seen >= limits.max_nodes {
            walk.truncated = true;
            break;
        }
        let child_path = format!("{path}.{index}");
        node.children.push(build_node(
            child,
            &child_path,
            depth + 1,
            limits,
            names,
            walk,
            window_bounds,
        ));
    }
    node
}

fn truncated_node(path: &str) -> Node {
    Node {
        id: path.to_string(),
        role: "truncated".to_string(),
        name: String::new(),
        value: None,
        enabled: false,
        offscreen: false,
        patterns: Vec::new(),
        bounds: None,
        children: Vec::new(),
    }
}

/// Map an AX role (`AXButton`, `AXTextField`, …) to the crate's stable lower-case role vocabulary.
fn role_name(raw: &str) -> String {
    let trimmed = raw.strip_prefix("AX").unwrap_or(raw);
    let mut out = String::with_capacity(trimmed.len() + 4);
    let mut previous_upper = false;
    for character in trimmed.chars() {
        if character.is_ascii_uppercase() {
            let starts_word = !out.is_empty() && !previous_upper;
            if starts_word {
                out.push('_');
            }
            out.push(character.to_ascii_lowercase());
            previous_upper = true;
        } else if character.is_ascii_alphanumeric() {
            out.push(character.to_ascii_lowercase());
            previous_upper = false;
        } else {
            previous_upper = false;
        }
    }
    if out.is_empty() {
        "unknown".to_string()
    } else {
        out
    }
}

/// Whether an element rectangle is outside the target window. AX has no off-screen flag, so this is
/// a pure geometric projection (a zero/absent rectangle is also off-screen).
fn is_offscreen(bounds: Option<Bounds>, window: Bounds) -> bool {
    let Some(bounds) = bounds else {
        return true;
    };
    if !bounds.is_visible_area() {
        return true;
    }
    let left = i64::from(bounds.x);
    let top = i64::from(bounds.y);
    let right = left + i64::from(bounds.width);
    let bottom = top + i64::from(bounds.height);
    let window_left = i64::from(window.x);
    let window_top = i64::from(window.y);
    let window_right = window_left + i64::from(window.width);
    let window_bottom = window_top + i64::from(window.height);
    right <= window_left || left >= window_right || bottom <= window_top || top >= window_bottom
}

/// Project the AX action names and settable attributes onto the crate's bounded pattern list. Only
/// patterns the T1 `apply_action` can actually perform are advertised.
fn project_patterns(
    role: &str,
    actions: &[String],
    value_settable: bool,
    selected_settable: bool,
    has_expanded: bool,
) -> Vec<String> {
    let has = |action: &str| actions.iter().any(|name| name.eq_ignore_ascii_case(action));
    let mut patterns = Vec::new();
    if has("AXPress") {
        patterns.push("invoke".to_string());
    }
    if matches!(role, "check_box" | "switch") && (has("AXPress") || value_settable) {
        patterns.push("toggle".to_string());
    }
    let editable = matches!(
        role,
        "text_field" | "text_area" | "search_field" | "secure_text_field" | "combo_box"
    );
    if editable && value_settable {
        patterns.push("set_value".to_string());
    }
    if selected_settable
        || (matches!(
            role,
            "radio_button" | "tab" | "menu_item" | "list_item" | "outline_row" | "row"
        ) && has("AXPress"))
    {
        patterns.push("select".to_string());
    }
    if has("AXExpand") || has("AXCollapse") || has_expanded {
        patterns.push("expand_collapse".to_string());
    }
    let scroll_action = actions.iter().any(|name| name.starts_with("AXScroll"));
    let incremental_scroll = (has("AXIncrement") || has("AXDecrement"))
        && matches!(role, "scroll_bar" | "slider" | "scroll_area");
    if scroll_action || incremental_scroll {
        patterns.push("scroll".to_string());
    }
    patterns
}

fn resolve_element(
    root: &AXUIElement,
    path: &str,
    names: &AxNames,
) -> Result<CFRetained<AXUIElement>, Error> {
    let mut parts = path.split('.');
    if parts.next() != Some("0") {
        return Err(Error::ElementNotFound(path.to_string()));
    }
    let mut current: CFRetained<AXUIElement> = CoreFoundationType::retain(root);
    for part in parts {
        let index: usize = part
            .parse()
            .map_err(|_| Error::ElementNotFound(path.to_string()))?;
        let children = attribute_elements(&current, &names.children)?;
        current = children
            .into_iter()
            .nth(index)
            .ok_or_else(|| Error::ElementNotFound(path.to_string()))?;
    }
    Ok(current)
}

fn element_signature(root: &AXUIElement, path: &str, names: &AxNames) -> Result<String, Error> {
    let element = resolve_element(root, path, names)?;
    let role = attribute_string(&element, &names.role)
        .ok()
        .flatten()
        .map_or_else(|| "unknown".to_string(), |raw| role_name(&raw));
    Ok(format!(
        "role={role}|name={}|value={}|enabled={}|selected={:?}|expanded={:?}|",
        attribute_string(&element, &names.title)
            .ok()
            .flatten()
            .unwrap_or_default(),
        attribute_value_text(&element, names).unwrap_or_default(),
        attribute_bool(&element, &names.enabled).unwrap_or(true),
        attribute_bool(&element, &names.selected),
        attribute_bool(&element, &names.expanded)
    ))
}

fn digest_node(node: &Node) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in node
        .role
        .bytes()
        .chain(node.name.bytes())
        .chain(node.value.as_deref().unwrap_or_default().bytes())
        .chain([u8::from(node.enabled)])
    {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    for child in &node.children {
        hash ^= digest_node(child);
    }
    hash
}

fn tree_contains(node: &Node, text: &str, enabled_required: bool) -> bool {
    let needle = text.to_lowercase();
    let text_match = node.name.to_lowercase().contains(&needle)
        || node
            .value
            .as_deref()
            .is_some_and(|value| value.to_lowercase().contains(&needle));
    (text_match && (!enabled_required || node.enabled))
        || node
            .children
            .iter()
            .any(|child| tree_contains(child, text, enabled_required))
}

// ── semantic actions (tier T1) ───────────────────────────────────────────────────────────────

fn apply_action(element: &AXUIElement, action: &Action, names: &AxNames) -> Result<(), Error> {
    let actions = action_names(element);
    let has = |needle: &str| actions.iter().any(|name| name.eq_ignore_ascii_case(needle));
    match action {
        Action::Invoke => {
            if !has("AXPress") {
                return Err(Error::UnsupportedAction("invoke"));
            }
            perform(element, &names.press)
        }
        Action::Toggle => {
            if has("AXPress") {
                return perform(element, &names.press);
            }
            if attribute_settable(element, &names.value) == Some(true) {
                // Check boxes expose a numeric AXValue; use a number when that is what is there and a
                // boolean otherwise.
                if let Some(current) = attribute_number(element, &names.value) {
                    let next = CFNumber::new_i64(i64::from(current == 0));
                    let value: &CFType = &next;
                    return set_attribute(element, &names.value, value);
                }
                let current = attribute_bool(element, &names.value).unwrap_or(false);
                return set_bool(element, &names.value, !current);
            }
            Err(Error::UnsupportedAction("toggle"))
        }
        Action::SetValue(value) => match attribute_settable(element, &names.value) {
            Some(true) => set_text(element, &names.value, value),
            Some(false) => Err(Error::Refused {
                code: "read_only",
                reason: "the element's value is read-only".to_string(),
            }),
            None => Err(Error::UnsupportedAction("set_value")),
        },
        Action::Select => {
            if attribute_settable(element, &names.selected) == Some(true) {
                return set_bool(element, &names.selected, true);
            }
            if has("AXPress") {
                return perform(element, &names.press);
            }
            Err(Error::UnsupportedAction("select"))
        }
        Action::Expand => {
            if has("AXExpand") {
                return perform(element, &names.expand);
            }
            if attribute_settable(element, &names.expanded) == Some(true) {
                return set_bool(element, &names.expanded, true);
            }
            Err(Error::UnsupportedAction("expand"))
        }
        Action::Collapse => {
            if has("AXCollapse") {
                return perform(element, &names.collapse);
            }
            if attribute_settable(element, &names.expanded) == Some(true) {
                return set_bool(element, &names.expanded, false);
            }
            Err(Error::UnsupportedAction("collapse"))
        }
        Action::Scroll {
            horizontal,
            vertical,
        } => scroll_element(element, &actions, *horizontal, *vertical, names),
    }
}

fn scroll_element(
    element: &AXUIElement,
    actions: &[String],
    horizontal: ScrollAmount,
    vertical: ScrollAmount,
    names: &AxNames,
) -> Result<(), Error> {
    // Both axes are attempted; a scroll request is one action per axis (as on Windows) and the
    // short-circuit must not skip the second axis.
    let vertical_done = apply_scroll_axis(element, actions, vertical, true, names)?;
    let horizontal_done = apply_scroll_axis(element, actions, horizontal, false, names)?;
    if vertical_done || horizontal_done {
        Ok(())
    } else {
        Err(Error::UnsupportedAction("scroll"))
    }
}

/// Run one axis of a scroll request. Returns whether an accessibility action was performed.
fn apply_scroll_axis(
    element: &AXUIElement,
    actions: &[String],
    amount: ScrollAmount,
    vertical: bool,
    names: &AxNames,
) -> Result<bool, Error> {
    let has = |needle: &str| actions.iter().any(|name| name.eq_ignore_ascii_case(needle));
    let (forward, small) = match amount {
        ScrollAmount::NoAmount => return Ok(false),
        ScrollAmount::SmallIncrement => (true, true),
        ScrollAmount::LargeIncrement => (true, false),
        ScrollAmount::SmallDecrement => (false, true),
        ScrollAmount::LargeDecrement => (false, false),
    };
    // A small scroll prefers the single-step action; a large scroll prefers the page action. Either
    // falls back to the other when the element does not expose it.
    let incremental = || {
        if forward && has("AXIncrement") {
            perform(element, &names.increment).map(|()| true)
        } else if !forward && has("AXDecrement") {
            perform(element, &names.decrement).map(|()| true)
        } else {
            Ok(false)
        }
    };
    let (page_name, page) = match (vertical, forward) {
        (true, true) => ("AXScrollDownByPage", &names.scroll_down_page),
        (true, false) => ("AXScrollUpByPage", &names.scroll_up_page),
        (false, true) => ("AXScrollRightByPage", &names.scroll_right_page),
        (false, false) => ("AXScrollLeftByPage", &names.scroll_left_page),
    };
    let page_scroll = || {
        if has(page_name) {
            perform(element, page).map(|()| true)
        } else {
            Ok(false)
        }
    };
    if small {
        if incremental()? {
            return Ok(true);
        }
        page_scroll()
    } else if page_scroll()? {
        Ok(true)
    } else {
        incremental()
    }
}

fn focus_element(element: &AXUIElement, names: &AxNames) -> Result<(), Error> {
    if attribute_settable(element, &names.focused) != Some(true) {
        return Err(Error::Driver(
            "the element does not expose a settable AXFocused attribute".to_string(),
        ));
    }
    set_bool(element, &names.focused, true)
}

// ── screenshots (ScreenCaptureKit, CGWindowListCreateImage fallback) ────────────────────────

const SCREENSHOT_TIMEOUT_MS: u64 = 5000;

fn capture_window(window_id: i64, info: &WindowInfo) -> Result<(Vec<u8>, u32, u32), Error> {
    let width = info.bounds.width;
    let height = info.bounds.height;
    if width == 0 || height == 0 {
        return Err(Error::Refused {
            code: "window_not_capturable",
            reason: format!(
                "the window `{}` has a zero-size rectangle (minimized or hidden)",
                info.title
            ),
        });
    }
    if width > MAX_SCREENSHOT_DIMENSION || height > MAX_SCREENSHOT_DIMENSION {
        return Err(Error::Refused {
            code: "screenshot_too_large",
            reason: format!(
                "the window is {width}x{height}; a screenshot is capped at \
                 {MAX_SCREENSHOT_DIMENSION} in each dimension"
            ),
        });
    }
    let mut sck_error = None;
    if available!(macos = 14.0) {
        match sck_capture_window(window_id) {
            Ok(capture) => return finish_capture(capture),
            Err(error) => sck_error = Some(error),
        }
    }
    match cg_capture_window(window_id) {
        Ok(capture) => finish_capture(capture),
        Err(error) => {
            let mut reason = error.to_string();
            if let Some(sck) = sck_error {
                reason = format!(
                    "{reason}; ScreenCaptureKit also failed: {sck} (the window may be minimized, \
                     off-Space, or protected, or Screen Recording may have been revoked)"
                );
            }
            Err(Error::Refused {
                code: "window_not_capturable",
                reason,
            })
        }
    }
}

fn finish_capture(
    (rgba, width, height): (Vec<u8>, u32, u32),
) -> Result<(Vec<u8>, u32, u32), Error> {
    let png = encode_png(width, height, &rgba).map_err(Error::Driver)?;
    if png.len() > MAX_SCREENSHOT_BYTES {
        return Err(Error::Refused {
            code: "screenshot_too_large",
            reason: format!("the PNG is {} bytes, above the cap", png.len()),
        });
    }
    Ok((png, width, height))
}

/// Capture one window through `SCScreenshotManager.captureScreenshotWithFilter` (macOS 14+), reading
/// ShareableContent first and chaining the two completion handlers. Both handlers run on SCK's own
/// queue; this thread blocks on a channel until the second one reports pixels or the bounded timeout
/// expires.
fn sck_capture_window(window_id: i64) -> Result<(Vec<u8>, u32, u32), String> {
    let (sender, receiver) = std::sync::mpsc::channel::<Result<(Vec<u8>, u32, u32), String>>();
    let outer_sender = sender.clone();
    let outer: RcBlock<dyn Fn(*mut SCShareableContent, *mut NSError) + 'static> = RcBlock::new(
        move |content: *mut SCShareableContent, error: *mut NSError| {
            if !error.is_null() || content.is_null() {
                let _ = outer_sender.send(Err(
                    "SCShareableContent did not return the shareable window list".to_string(),
                ));
                return;
            }
            // SAFETY: the completion handler contract passes a valid, live SCShareableContent for
            // the duration of this call.
            let content: &SCShareableContent = unsafe { &*content };
            // SAFETY: the object is live; the windows array is retained by this call.
            let windows = unsafe { content.windows() };
            let target = windows.iter().find(|window| {
                // SAFETY: `window` is a live SCWindow from the retained array.
                (unsafe { window.windowID() }) == window_id as CGWindowID
            });
            let Some(target) = target else {
                let _ = outer_sender.send(Err(
                    "ScreenCaptureKit did not list the target window (it may be minimized, on \
                     another Space, or not shareable)"
                        .to_string(),
                ));
                return;
            };
            // SAFETY: `target` is a live SCWindow and filters are created against it; the filter
            // retains what it needs.
            let filter = unsafe {
                SCContentFilter::initWithDesktopIndependentWindow(SCContentFilter::alloc(), &target)
            };
            // SAFETY: `SCScreenshotConfiguration::new` is the documented initialiser; the setters
            // only mutate the freshly created object.
            let configuration = unsafe {
                let configuration = SCScreenshotConfiguration::new();
                configuration.setShowsCursor(false);
                configuration.setIgnoreShadows(true);
                configuration.setIgnoreClipping(true);
                configuration
            };
            let inner_sender = outer_sender.clone();
            let inner: RcBlock<dyn Fn(*mut SCScreenshotOutput, *mut NSError) + 'static> =
                RcBlock::new(
                    move |output: *mut SCScreenshotOutput, error: *mut NSError| {
                        if !error.is_null() || output.is_null() {
                            let _ = inner_sender
                                .send(Err("SCScreenshotManager returned no image".to_string()));
                            return;
                        }
                        // SAFETY: the completion handler contract passes a valid, live
                        // SCScreenshotOutput for the duration of this call.
                        let output: &SCScreenshotOutput = unsafe { &*output };
                        // SAFETY: the output is live; `sdrImage` returns a retained image.
                        let image = unsafe { output.sdrImage() };
                        let Some(image) = image else {
                            let _ = inner_sender
                                .send(Err("the screenshot has no SDR image".to_string()));
                            return;
                        };
                        let _ = inner_sender.send(rgba_from_cgimage(&image));
                    },
                );
            // SAFETY: `filter` and `configuration` are live for this call, and ScreenCaptureKit
            // copies the block; the RcBlock is kept alive until the outer wait returns.
            unsafe {
                SCScreenshotManager::captureScreenshotWithFilter_configuration_completionHandler(
                    &filter,
                    &configuration,
                    Some(&*inner),
                );
            }
        },
    );
    // SAFETY: ScreenCaptureKit copies the block; the RcBlock stays alive until this function
    // returns from `recv_timeout`.
    unsafe {
        SCShareableContent::getShareableContentWithCompletionHandler(&outer);
    }
    receiver
        .recv_timeout(Duration::from_millis(SCREENSHOT_TIMEOUT_MS))
        .map_err(|_| {
            format!("ScreenCaptureKit did not complete within {SCREENSHOT_TIMEOUT_MS} ms")
        })?
}

/// The deprecated-but-present fallback for macOS 12/13 (and for a ScreenCaptureKit failure on 14+).
#[allow(deprecated)]
fn cg_capture_window(window_id: i64) -> Result<(Vec<u8>, u32, u32), Error> {
    // CGRectNull: origin (inf, inf), zero size. With kCGWindowListOptionIncludingWindow this asks
    // CGWindowListCreateImage for the whole window regardless of its screen rectangle.
    let null_rect = CGRect::new(
        CGPoint::new(f64::INFINITY, f64::INFINITY),
        CGSize::new(0.0, 0.0),
    );
    let image = objc2_core_graphics::CGWindowListCreateImage(
        null_rect,
        CGWindowListOption::OptionIncludingWindow,
        window_id as CGWindowID,
        CGWindowImageOption::BoundsIgnoreFraming | CGWindowImageOption::BestResolution,
    )
    .ok_or_else(|| {
        Error::Driver(
            "CGWindowListCreateImage returned no image (the window may be minimized, off-Space, \
             or Screen Recording may have been revoked)"
                .to_string(),
        )
    })?;
    rgba_from_cgimage(&image).map_err(Error::Driver)
}

/// How the 32-bit pixels of a `CGImage` are laid out in memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PixelLayout {
    /// Bytes are B, G, R, A.
    Bgra,
    /// Bytes are A, R, G, B.
    Argb,
    /// Bytes are A, B, G, R.
    Abgr,
    /// Bytes are R, G, B, A.
    Rgba,
    /// Bytes are B, G, R, X.
    Bgrx,
    /// Bytes are R, G, B, X.
    Rgbx,
}

fn pixel_layout(alpha: CGImageAlphaInfo, byte_order: CGImageByteOrderInfo) -> Option<PixelLayout> {
    let first = alpha == CGImageAlphaInfo::PremultipliedFirst
        || alpha == CGImageAlphaInfo::First
        || alpha == CGImageAlphaInfo::NoneSkipFirst;
    let last = alpha == CGImageAlphaInfo::PremultipliedLast
        || alpha == CGImageAlphaInfo::Last
        || alpha == CGImageAlphaInfo::NoneSkipLast;
    let little = byte_order == CGImageByteOrderInfo::Order32Little;
    match (alpha, first, last, little) {
        (CGImageAlphaInfo::NoneSkipFirst, _, _, true) => Some(PixelLayout::Bgrx),
        (CGImageAlphaInfo::NoneSkipFirst, _, _, false) => Some(PixelLayout::Rgbx),
        (_, true, _, true) => Some(PixelLayout::Bgra),
        (_, true, _, false) => Some(PixelLayout::Argb),
        (_, _, true, true) => Some(PixelLayout::Abgr),
        (_, _, true, false) => Some(PixelLayout::Rgba),
        _ => None,
    }
}

/// Convert one CoreGraphics image to a top-down RGBA8 buffer, refusing formats the driver does not
/// understand rather than producing wrong colours.
fn rgba_from_cgimage(image: &CGImage) -> Result<(Vec<u8>, u32, u32), String> {
    let width = CGImage::width(Some(image));
    let height = CGImage::height(Some(image));
    let bits_per_component = CGImage::bits_per_component(Some(image));
    let bits_per_pixel = CGImage::bits_per_pixel(Some(image));
    let bytes_per_row = CGImage::bytes_per_row(Some(image));
    if width == 0 || height == 0 {
        return Err("the captured image has a zero dimension".to_string());
    }
    let width_u32 = u32::try_from(width).map_err(|_| "the capture is too wide".to_string())?;
    let height_u32 = u32::try_from(height).map_err(|_| "the capture is too tall".to_string())?;
    if width_u32.saturating_mul(height_u32)
        > MAX_SCREENSHOT_DIMENSION.saturating_mul(MAX_SCREENSHOT_DIMENSION)
    {
        return Err(format!(
            "the capture is {width_u32}x{height_u32} pixels, above the \
             {MAX_SCREENSHOT_DIMENSION}x{MAX_SCREENSHOT_DIMENSION} pixel budget"
        ));
    }
    if bits_per_component != 8 || bits_per_pixel != 32 {
        return Err(format!(
            "unsupported pixel format: {bits_per_component} bits per component, \
             {bits_per_pixel} bits per pixel"
        ));
    }
    let alpha = CGImage::alpha_info(Some(image));
    let byte_order = CGImage::byte_order_info(Some(image));
    let layout = pixel_layout(alpha, byte_order).ok_or_else(|| {
        format!("unsupported pixel layout: alpha {alpha:?}, byte order {byte_order:?}")
    })?;
    let provider = CGImage::data_provider(Some(image))
        .ok_or_else(|| "the captured image has no data provider".to_string())?;
    let data = CGDataProvider::data(Some(&provider))
        .ok_or_else(|| "the captured image has no pixel data".to_string())?;
    let bytes = data.to_vec();
    let needed = bytes_per_row
        .checked_mul(height)
        .ok_or_else(|| "the captured image size overflows".to_string())?;
    if bytes.len() < needed {
        return Err(format!(
            "the captured image is {} bytes; {width}x{height} at {bytes_per_row} bytes per row \
             needs {needed}",
            bytes.len()
        ));
    }
    if bytes_per_row < width.saturating_mul(4) {
        return Err("the captured image row is narrower than its width".to_string());
    }
    let mut rgba = vec![0u8; width_u32 as usize * height_u32 as usize * 4];
    let source_rows = bytes.chunks_exact(bytes_per_row);
    for (row_index, row) in source_rows.take(height).enumerate() {
        let source = &row[..width * 4];
        let target = &mut rgba[row_index * width * 4..(row_index + 1) * width * 4];
        let (source_pixels, _) = source.as_chunks::<4>();
        let (target_pixels, _) = target.as_chunks_mut::<4>();
        for (source_pixel, target_pixel) in source_pixels.iter().zip(target_pixels.iter_mut()) {
            let (red, green, blue, alpha) = match layout {
                PixelLayout::Bgra => (
                    source_pixel[2],
                    source_pixel[1],
                    source_pixel[0],
                    source_pixel[3],
                ),
                PixelLayout::Argb => (
                    source_pixel[1],
                    source_pixel[2],
                    source_pixel[3],
                    source_pixel[0],
                ),
                PixelLayout::Abgr => (
                    source_pixel[3],
                    source_pixel[2],
                    source_pixel[1],
                    source_pixel[0],
                ),
                PixelLayout::Rgba => (
                    source_pixel[0],
                    source_pixel[1],
                    source_pixel[2],
                    source_pixel[3],
                ),
                PixelLayout::Bgrx => (source_pixel[2], source_pixel[1], source_pixel[0], 0xFF),
                PixelLayout::Rgbx => (source_pixel[0], source_pixel[1], source_pixel[2], 0xFF),
            };
            target_pixel[0] = red;
            target_pixel[1] = green;
            target_pixel[2] = blue;
            target_pixel[3] = alpha;
        }
    }
    Ok((rgba, width_u32, height_u32))
}

// ── tier T2 input (CGEvent) ─────────────────────────────────────────────────────────────────

fn event_source() -> Option<CFRetained<CGEventSource>> {
    CGEventSource::new(CGEventSourceStateID::HIDSystemState)
}

fn post_key_event(
    source: Option<&CGEventSource>,
    key_code: u16,
    down: bool,
    flags: CGEventFlags,
) -> Result<(), Error> {
    let event = CGEvent::new_keyboard_event(source, key_code, down)
        .ok_or_else(|| Error::Driver("CGEventCreateKeyboardEvent returned no event".to_string()))?;
    CGEvent::set_flags(Some(&event), flags);
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
    Ok(())
}

fn send_text(text: &str) -> Result<(), Error> {
    let source = event_source();
    for character in text.chars() {
        match character {
            '\n' => {
                post_key_event(source.as_deref(), 36, true, CGEventFlags::empty())?;
                post_key_event(source.as_deref(), 36, false, CGEventFlags::empty())?;
            }
            '\t' => {
                post_key_event(source.as_deref(), 48, true, CGEventFlags::empty())?;
                post_key_event(source.as_deref(), 48, false, CGEventFlags::empty())?;
            }
            other => send_unicode_character(source.as_deref(), other)?,
        }
    }
    Ok(())
}

fn send_unicode_character(source: Option<&CGEventSource>, character: char) -> Result<(), Error> {
    let mut utf16 = [0u16; 2];
    let units = character.encode_utf16(&mut utf16);
    let down = CGEvent::new_keyboard_event(source, 0, true)
        .ok_or_else(|| Error::Driver("CGEventCreateKeyboardEvent returned no event".to_string()))?;
    // SAFETY: `units` is a valid UTF-16 slice alive for the call and the length is its exact unit
    // count; the event is a live keyboard event.
    unsafe {
        CGEvent::keyboard_set_unicode_string(Some(&down), units.len() as _, units.as_ptr());
    }
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&down));
    post_key_event(source, 0, false, CGEventFlags::empty())
}

fn send_keys(modifiers: &[String], keys: &[String]) -> Result<(), Error> {
    let mut flags = CGEventFlags::empty();
    for modifier in modifiers {
        match modifier.as_str() {
            "shift" => flags |= CGEventFlags::MaskShift,
            "control" => flags |= CGEventFlags::MaskControl,
            "alt" => flags |= CGEventFlags::MaskAlternate,
            _ => {}
        }
    }
    let source = event_source();
    for key in keys {
        let virtual_key_code = virtual_key(key).ok_or_else(|| Error::Refused {
            code: "key_not_allowed",
            reason: format!("`{key}` is not in the bounded key vocabulary"),
        })?;
        let key_code = cg_keycode(virtual_key_code).ok_or_else(|| Error::Refused {
            code: "key_not_allowed",
            reason: format!("`{key}` has no macOS key equivalent"),
        })?;
        post_key_event(source.as_deref(), key_code, true, flags)?;
        post_key_event(source.as_deref(), key_code, false, flags)?;
    }
    Ok(())
}

/// Map a Windows virtual-key value from the shared bounded vocabulary onto a macOS `CGKeyCode`.
fn cg_keycode(virtual_key_code: u16) -> Option<u16> {
    let letter = match virtual_key_code {
        0x41 => Some(0),  // A (kVK_ANSI_A)
        0x53 => Some(1),  // S
        0x44 => Some(2),  // D
        0x46 => Some(3),  // F
        0x48 => Some(4),  // H
        0x47 => Some(5),  // G
        0x5A => Some(6),  // Z
        0x58 => Some(7),  // X
        0x43 => Some(8),  // C
        0x56 => Some(9),  // V
        0x42 => Some(11), // B
        0x51 => Some(12), // Q
        0x57 => Some(13), // W
        0x45 => Some(14), // E
        0x52 => Some(15), // R
        0x59 => Some(16), // Y
        0x54 => Some(17), // T
        0x4F => Some(31), // O
        0x55 => Some(32), // U
        0x49 => Some(34), // I
        0x50 => Some(35), // P
        0x4C => Some(37), // L
        0x4A => Some(38), // J
        0x4B => Some(40), // K
        0x4E => Some(45), // N
        0x4D => Some(46), // M
        _ => None,
    };
    if letter.is_some() {
        return letter;
    }
    match virtual_key_code {
        0x30 => Some(29),  // 0
        0x31 => Some(18),  // 1
        0x32 => Some(19),  // 2
        0x33 => Some(20),  // 3
        0x34 => Some(21),  // 4
        0x35 => Some(23),  // 5
        0x36 => Some(22),  // 6
        0x37 => Some(26),  // 7
        0x38 => Some(28),  // 8
        0x39 => Some(25),  // 9
        0x0D => Some(36),  // Return
        0x09 => Some(48),  // Tab
        0x1B => Some(53),  // Escape
        0x20 => Some(49),  // Space
        0x08 => Some(51),  // Delete (backspace)
        0x2E => Some(117), // Forward delete
        0x2D => Some(114), // Insert (Help)
        0x24 => Some(115), // Home
        0x23 => Some(119), // End
        0x21 => Some(116), // Page up
        0x22 => Some(121), // Page down
        0x25 => Some(123), // Left
        0x27 => Some(124), // Right
        0x28 => Some(125), // Down
        0x26 => Some(126), // Up
        function if (0x70..=0x83).contains(&function) => {
            let index = function - 0x70; // F1 is 0x70
            [
                122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111, 105, 107, 113, 106, 64, 79,
                80, 90,
            ]
            .get(usize::from(index))
            .copied()
        }
        // F21–F24 have no standard CGKeyCode on Apple keyboards; the request is refused with the
        // typed key_not_allowed rather than silently pressing a different key.
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AxNames, Bounds, CGImageAlphaInfo, CGImageByteOrderInfo, PixelLayout, cg_keycode,
        is_offscreen, pixel_layout, project_patterns, role_name,
    };

    fn bounds(x: i32, y: i32, width: u32, height: u32) -> Bounds {
        Bounds {
            x,
            y,
            width,
            height,
        }
    }

    fn actions(names: &[&str]) -> Vec<String> {
        names.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn roles_are_mapped_to_the_stable_lower_case_vocabulary() {
        assert_eq!(role_name("AXButton"), "button");
        assert_eq!(role_name("AXTextField"), "text_field");
        assert_eq!(role_name("AXStaticText"), "static_text");
        assert_eq!(role_name("AXMenuItem"), "menu_item");
        assert_eq!(role_name("AXCheckBox"), "check_box");
        assert_eq!(role_name("AXScrollArea"), "scroll_area");
        assert_eq!(role_name("AXPopUpButton"), "pop_up_button");
        assert_eq!(role_name("AXRadioButton"), "radio_button");
        assert_eq!(role_name("AXUnknown"), "unknown");
        assert_eq!(role_name(""), "unknown");
    }

    #[test]
    fn patterns_are_only_advertised_when_the_action_can_run() {
        let button = project_patterns("button", &actions(&["AXPress"]), false, false, false);
        assert_eq!(button, vec!["invoke"]);
        let field = project_patterns("text_field", &actions(&["AXPress"]), true, false, false);
        assert_eq!(field, vec!["invoke", "set_value"]);
        let checkbox = project_patterns("check_box", &actions(&["AXPress"]), false, false, true);
        assert_eq!(checkbox, vec!["invoke", "toggle", "expand_collapse"]);
        let radio = project_patterns("radio_button", &actions(&["AXPress"]), false, true, false);
        assert_eq!(radio, vec!["invoke", "select"]);
        let scroll = project_patterns(
            "scroll_area",
            &actions(&["AXScrollDownByPage", "AXScrollUpByPage"]),
            false,
            false,
            false,
        );
        assert_eq!(scroll, vec!["scroll"]);
        let plain = project_patterns("group", &actions(&[]), false, false, false);
        assert!(plain.is_empty());
    }

    #[test]
    fn offscreen_is_a_geometric_projection() {
        let window = bounds(100, 100, 200, 100);
        assert!(!is_offscreen(Some(bounds(120, 120, 20, 20)), window));
        assert!(is_offscreen(Some(bounds(0, 0, 20, 20)), window));
        assert!(is_offscreen(Some(bounds(400, 120, 20, 20)), window));
        assert!(is_offscreen(Some(bounds(120, 0, 20, 20)), window));
        assert!(is_offscreen(Some(bounds(120, 300, 20, 20)), window));
        assert!(is_offscreen(Some(bounds(120, 120, 0, 0)), window));
        assert!(is_offscreen(None, window));
    }

    #[test]
    fn pixel_layouts_are_selected_from_alpha_and_byte_order() {
        assert_eq!(
            pixel_layout(
                CGImageAlphaInfo::PremultipliedFirst,
                CGImageByteOrderInfo::Order32Little
            ),
            Some(PixelLayout::Bgra)
        );
        assert_eq!(
            pixel_layout(
                CGImageAlphaInfo::PremultipliedLast,
                CGImageByteOrderInfo::Order32Little
            ),
            Some(PixelLayout::Abgr)
        );
        assert_eq!(
            pixel_layout(
                CGImageAlphaInfo::PremultipliedFirst,
                CGImageByteOrderInfo::Order32Big
            ),
            Some(PixelLayout::Argb)
        );
        assert_eq!(
            pixel_layout(
                CGImageAlphaInfo::PremultipliedLast,
                CGImageByteOrderInfo::Order32Big
            ),
            Some(PixelLayout::Rgba)
        );
        assert_eq!(
            pixel_layout(
                CGImageAlphaInfo::NoneSkipFirst,
                CGImageByteOrderInfo::Order32Little
            ),
            Some(PixelLayout::Bgrx)
        );
        assert_eq!(
            pixel_layout(CGImageAlphaInfo::None, CGImageByteOrderInfo::Order32Little),
            None
        );
    }

    #[test]
    fn key_codes_cover_the_shared_bounded_vocabulary_where_macos_has_an_equivalent() {
        assert_eq!(cg_keycode(0x41), Some(0));
        assert_eq!(cg_keycode(0x5A), Some(6));
        assert_eq!(cg_keycode(0x31), Some(18));
        assert_eq!(cg_keycode(0x0D), Some(36));
        assert_eq!(cg_keycode(0x09), Some(48));
        assert_eq!(cg_keycode(0x1B), Some(53));
        assert_eq!(cg_keycode(0x70), Some(122));
        assert_eq!(cg_keycode(0x7B), Some(111));
        assert_eq!(cg_keycode(0x83), Some(90));
        assert_eq!(cg_keycode(0x84), None);
        assert_eq!(cg_keycode(0x00), None);
    }

    #[test]
    fn ax_names_are_the_documented_spellings() {
        // The names are the AX API's public CFString attribute/action spellings; they are built per
        // call because CoreFoundation strings are not Send+Sync.
        let names = AxNames::new();
        assert_eq!(names.role.to_string(), "AXRole");
        assert_eq!(names.children.to_string(), "AXChildren");
        assert_eq!(names.press.to_string(), "AXPress");
        assert_eq!(names.scroll_down_page.to_string(), "AXScrollDownByPage");
    }
}
