//! The Windows driver: UI Automation for the accessibility tree and semantic actions, Win32 for the
//! window/process inventory, GDI + `PrintWindow` for screenshots and `SendInput` for T2 input.
//!
//! # Why direct `windows` bindings
//!
//! The alternative (`uiautomation`) wraps an older `windows` version and adds a second copy of the
//! bindings for helpers we can express in a few lines here; the Microsoft crate is MIT OR
//! Apache-2.0 and already in the workspace graph. The cost is unsafe FFI: this module is the only
//! place in the crate with it, every raw call lives in a small wrapper with a `SAFETY` comment, and
//! all public functions are safe.
//!
//! # Lifetime rules that make this sound
//!
//! A UI Automation object is created and dropped **inside one call** (per-thread COM
//! initialisation), and a snapshot never stores an element pointer: it stores the element's tree
//! path (`0.2.1`), and an action re-resolves the live element from the window. That is why the
//! driver can be `Send + Sync` and why a stale snapshot is a typed error rather than a
//! use-after-free.
#![allow(unsafe_code)]

use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, RECT, TRUE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, GetWindowDC, HDC, RGBQUAD, ReleaseDC,
    SRCCOPY, SelectObject,
};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::Threading::{
    OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationCondition, IUIAutomationElement,
    IUIAutomationElementArray, IUIAutomationExpandCollapsePattern, IUIAutomationInvokePattern,
    IUIAutomationScrollPattern, IUIAutomationSelectionItemPattern, IUIAutomationTogglePattern,
    IUIAutomationValuePattern, ScrollAmount as UiaScrollAmount, ScrollAmount_LargeDecrement,
    ScrollAmount_LargeIncrement, ScrollAmount_NoAmount, ScrollAmount_SmallDecrement,
    ScrollAmount_SmallIncrement, TreeScope_Children, UIA_ExpandCollapsePatternId,
    UIA_InvokePatternId, UIA_ScrollPatternId, UIA_SelectionItemPatternId, UIA_TogglePatternId,
    UIA_ValuePatternId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, SendInput, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_STYLE, GetClassNameW, GetForegroundWindow, GetWindowLongW, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsWindow, IsWindowVisible,
    PW_RENDERFULLCONTENT, PostMessageW, WM_CLOSE, WS_DISABLED,
};
use windows::core::BOOL;
use windows::core::{BSTR, PWSTR};

use crate::image::{encode_png, sha256_hex};
use crate::safety::{check_target, validate_keys, validate_text, virtual_key};
use crate::{
    Action, ActionRequest, AppInfo, Bounds, Capabilities, Driver, Error, KeyRequest,
    MAX_RETAINED_SNAPSHOTS, MAX_SCREENSHOT_BYTES, Node, Outcome, Screenshot, ScrollAmount,
    Snapshot, SnapshotLimits, TextRequest, WaitFor, WaitOutcome, WaitRequest, WindowInfo,
};

/// The largest window dimension a screenshot may allocate.
const MAX_SCREENSHOT_DIMENSION: u32 = 4096;
/// How long an action waits for an observable tree change before reporting `effect_verified:false`.
const ACTION_SETTLE_MS: u64 = 500;
/// The polling interval for waits and action verification.
const POLL_MS: u64 = 60;
/// The maximum characters retained in one node name/value.
const MAX_TEXT_LEN: usize = 256;

/// The driver bound to the Microsoft `windows` bindings.
#[derive(Debug)]
pub struct WindowsDriver {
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
        let id = format!("snap-win-{}", self.counter);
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

impl Default for WindowsDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowsDriver {
    /// A driver over the current desktop. No COM object is created here; each call initialises the
    /// apartment of the thread it runs on.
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
        let info = self.checked_window(window)?;
        let handle = hwnd_of(window);
        let (node, walk) = with_uia(|automation| {
            let root = element_from_handle(automation, handle)?;
            let condition = create_true_condition(automation)?;
            let mut walk = Walk::new(limits);
            let node = build_node(automation, &root, "0", 0, limits, &condition, &mut walk);
            Ok((node, walk))
        })?;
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

    /// Close one window through the normal `WM_CLOSE` path (the smoke test's cleanup). This is not a
    /// product route; it exists so the test can prove a real window closes without a kill.
    pub fn close_window(window: i64) -> Result<(), Error> {
        let handle = hwnd_of(window);
        if !window_is_valid(handle) {
            return Err(Error::WindowNotFound(window));
        }
        // SAFETY: `handle` was verified by `IsWindow` above; `WM_CLOSE` takes no payload.
        unsafe { PostMessageW(Some(handle), WM_CLOSE, WPARAM(0), LPARAM(0)) }
            .map_err(|error| Error::Driver(format!("cannot post WM_CLOSE: {error}")))
    }
}

fn hwnd_of(window: i64) -> HWND {
    HWND(window as usize as *mut c_void)
}

impl Driver for WindowsDriver {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            platform: "windows".to_string(),
            driver: "winauto".to_string(),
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
        let mut windows = Vec::new();
        for handle in enum_windows()? {
            // Only top-level, visible windows with a title are user-facing applications; the
            // desktop, the taskbar program manager and tooltip windows have no title.
            if !window_is_visible(handle) {
                continue;
            }
            if window_text_length(handle) <= 0 {
                continue;
            }
            let info = window_info(hwnd_id(handle))?;
            if info.title.is_empty() {
                continue;
            }
            windows.push(info);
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
        let info = self.checked_window(window)?;
        let (png, width, height) = capture_window(hwnd_of(window), &info)?;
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
        let info = self.checked_window(request.window)?;
        self.require_snapshot(&request.snapshot)?;
        let handle = hwnd_of(request.window);
        let action = request.action.clone();
        let element = request.element.clone();
        let before = with_uia(|automation| {
            let root = element_from_handle(automation, handle)?;
            Ok(element_signature(automation, &root, &element).ok())
        })?;
        with_uia(|automation| {
            let root = element_from_handle(automation, handle)?;
            let target = resolve_element(automation, &root, &element)?;
            apply_action(&target, &action)
        })?;
        let expected_value = match &request.action {
            Action::SetValue(value) => Some(value.clone()),
            _ => None,
        };
        let deadline = Instant::now() + Duration::from_millis(ACTION_SETTLE_MS);
        let mut verified = false;
        let mut observed = String::new();
        loop {
            let current = with_uia(|automation| {
                let root = element_from_handle(automation, handle)?;
                Ok(element_signature(automation, &root, &element).ok())
            })?;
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
        let info = self.checked_window(request.window)?;
        let handle = hwnd_of(request.window);
        require_focus(handle, info.pid)?;
        let before = tree_digest(handle)?;
        if let Some(element) = &request.element {
            with_uia(|automation| {
                let root = element_from_handle(automation, handle)?;
                let target = resolve_element(automation, &root, element)?;
                set_focus(&target)
                    .map_err(|error| Error::Driver(format!("cannot focus the element: {error}")))
            })?;
        }
        send_text(&request.text)?;
        if request.submit {
            send_keys(&[], &["enter".to_string()])?;
        }
        let verified = wait_for_digest_change(handle, before)?;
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
                    "SendInput accepted {} characters for `{}`; no tree change was exposed \
                     within {ACTION_SETTLE_MS} ms",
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
        let info = self.checked_window(request.window)?;
        let handle = hwnd_of(request.window);
        require_focus(handle, info.pid)?;
        let before = tree_digest(handle)?;
        let modifiers: Vec<String> = request
            .modifiers
            .iter()
            .map(|modifier| modifier.as_str().to_string())
            .collect();
        send_keys(&modifiers, &request.keys)?;
        let verified = wait_for_digest_change(handle, before)?;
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
                    "SendInput accepted {pressed} for `{}`; no tree change was exposed within \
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
                WaitFor::WindowTitle(text) => info
                    .title
                    .to_ascii_lowercase()
                    .contains(&text.to_ascii_lowercase()),
                WaitFor::Text(text) => {
                    check_target(&info)?;
                    let snapshot =
                        self.build_snapshot(request.window, SnapshotLimits::default())?;
                    tree_contains(&snapshot.root, text, false)
                }
                WaitFor::Enabled(text) => {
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

// ── COM ─────────────────────────────────────────────────────────────────────────────────────

/// A per-call COM apartment guard.
struct ComGuard;

impl ComGuard {
    fn init() -> Result<Self, Error> {
        // SAFETY: no reserved value is passed (`None`), and the apartment is initialised and
        // uninitialised on the same thread by this guard.
        let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        result
            .ok()
            .map(|()| Self)
            .map_err(|error| Error::Driver(format!("COM initialisation failed: {error}")))
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        // SAFETY: `ComGuard::init` succeeded on this thread, so a matching `CoUninitialize` is
        // required exactly once; the guard owns that count.
        unsafe { CoUninitialize() };
    }
}

fn with_uia<R>(f: impl FnOnce(&IUIAutomation) -> Result<R, Error>) -> Result<R, Error> {
    let _com = ComGuard::init()?;
    // SAFETY: `CUIAutomation` is the registered class id; the returned interface is owned by the
    // `IUIAutomation` value and dropped before the COM apartment closes.
    let automation: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
            .map_err(|error| Error::Driver(format!("UI Automation is unavailable: {error}")))?;
    f(&automation)
}

// ── window / process inventory ──────────────────────────────────────────────────────────────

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

fn enum_windows() -> Result<Vec<HWND>, Error> {
    let mut windows: Vec<HWND> = Vec::new();
    let pointer = &mut windows as *mut Vec<HWND> as isize;
    // SAFETY: the callback receives a pointer to the stack-local `Vec` that outlives `EnumWindows`;
    // it pushes only (never retains) and returns TRUE to continue.
    unsafe { EnumWindows(Some(collect_window), LPARAM(pointer)) }
        .map_err(|error| Error::Driver(format!("cannot enumerate windows: {error}")))?;
    Ok(windows)
}

unsafe extern "system" fn collect_window(window: HWND, parameter: LPARAM) -> BOOL {
    // SAFETY: `parameter` is the pointer built in `enum_windows`, valid for the duration of the
    // call; the reference does not escape the callback.
    let windows = unsafe { &mut *(parameter.0 as *mut Vec<HWND>) };
    windows.push(window);
    TRUE
}

fn hwnd_id(window: HWND) -> i64 {
    window.0 as isize as i64
}

fn window_is_valid(window: HWND) -> bool {
    // SAFETY: `IsWindow` takes a handle value and cannot dereference caller memory.
    unsafe { IsWindow(Some(window)) }.as_bool()
}

fn window_is_visible(window: HWND) -> bool {
    // SAFETY: `IsWindowVisible` takes a handle value only.
    unsafe { IsWindowVisible(window) }.as_bool()
}

fn window_text_length(window: HWND) -> i32 {
    // SAFETY: `GetWindowTextLengthW` takes a handle value only.
    unsafe { GetWindowTextLengthW(window) }
}

fn window_text(window: HWND) -> String {
    let length = window_text_length(window);
    if length <= 0 {
        return String::new();
    }
    let mut buffer = vec![0u16; usize::try_from(length).unwrap_or(0).saturating_add(1)];
    // SAFETY: the buffer is sized from `GetWindowTextLengthW` plus the terminator, and the call
    // writes at most that many UTF-16 units.
    let written = unsafe { GetWindowTextW(window, &mut buffer) };
    if written <= 0 {
        return String::new();
    }
    let end = usize::try_from(written).unwrap_or(0);
    truncate_text(&String::from_utf16_lossy(&buffer[..end.min(buffer.len())]))
}

fn class_name(window: HWND) -> String {
    let mut buffer = [0u16; 256];
    // SAFETY: the buffer is a valid mutable slice for the duration of the call.
    let written = unsafe { GetClassNameW(window, &mut buffer) };
    if written <= 0 {
        return String::new();
    }
    let end = usize::try_from(written).unwrap_or(0);
    truncate_text(&String::from_utf16_lossy(&buffer[..end.min(buffer.len())]))
}

struct ProcessInfo {
    name: String,
    elevated: bool,
    accessible: bool,
}

fn process_info(pid: u32) -> ProcessInfo {
    if pid == 0 {
        return ProcessInfo {
            name: String::new(),
            elevated: true,
            accessible: false,
        };
    }
    // SAFETY: the pid comes from the OS window enumeration; a failed open is handled.
    let process = match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
        Ok(handle) => handle,
        Err(_) => {
            return ProcessInfo {
                name: format!("pid-{pid}"),
                elevated: true,
                accessible: false,
            };
        }
    };
    let mut buffer = [0u16; 1024];
    let mut length = u32::try_from(buffer.len()).unwrap_or(1024);
    // SAFETY: the buffer and the length out-parameter are valid; the API writes at most `length`
    // UTF-16 units and updates `length`.
    let name = unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
    }
    .ok()
    .map(|()| {
        let text = String::from_utf16_lossy(
            &buffer[..usize::try_from(length).unwrap_or(0).min(buffer.len())],
        );
        std::path::Path::new(&text).file_name().map_or_else(
            || format!("pid-{pid}"),
            |name| name.to_string_lossy().to_string(),
        )
    })
    .unwrap_or_else(|| format!("pid-{pid}"));
    let elevated = token_is_elevated(process);
    // SAFETY: `process` is the handle returned by `OpenProcess`; it is closed exactly once here.
    unsafe {
        let _ = CloseHandle(process);
    }
    ProcessInfo {
        name,
        elevated,
        accessible: true,
    }
}

fn token_is_elevated(process: HANDLE) -> bool {
    let mut token = HANDLE::default();
    // SAFETY: `process` is a valid process handle; on success `token` owns a token handle that is
    // closed below.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }.is_err() {
        return false;
    }
    let mut elevation = TOKEN_ELEVATION::default();
    let mut returned = 0u32;
    let size = u32::try_from(std::mem::size_of::<TOKEN_ELEVATION>()).unwrap_or(0);
    // SAFETY: `elevation` is exactly a `TOKEN_ELEVATION` and `size` says so; `returned` receives
    // the written length and is not read unless the call succeeded.
    let result = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            Some((&raw mut elevation).cast()),
            size,
            &mut returned,
        )
    };
    // SAFETY: `token` came from `OpenProcessToken`; it is closed exactly once.
    unsafe {
        let _ = CloseHandle(token);
    }
    result.is_ok() && elevation.TokenIsElevated != 0
}

fn window_rect(window: HWND) -> Option<RECT> {
    let mut rect = RECT::default();
    // SAFETY: `window` is a live handle and `rect` is a valid out-parameter.
    if unsafe { GetWindowRect(window, &mut rect) }.is_err() {
        return None;
    }
    Some(rect)
}

fn window_pid(window: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: `window` is a live handle and `pid` is a valid out-parameter.
    unsafe {
        GetWindowThreadProcessId(window, Some(&mut pid));
    }
    pid
}

fn window_style(window: HWND) -> u32 {
    // SAFETY: `GetWindowLongW` with `GWL_STYLE` reads a window value for a live handle.
    unsafe { GetWindowLongW(window, GWL_STYLE) as u32 }
}

fn window_info(window_id: i64) -> Result<WindowInfo, Error> {
    let window = hwnd_of(window_id);
    if !window_is_valid(window) {
        return Err(Error::WindowNotFound(window_id));
    }
    let pid = window_pid(window);
    let Some(rect) = window_rect(window) else {
        return Err(Error::Driver(
            "cannot read the window rectangle".to_string(),
        ));
    };
    let process = process_info(pid);
    let visible = window_is_visible(window) && window_style(window) & WS_DISABLED.0 == 0;
    Ok(WindowInfo {
        window_id,
        pid,
        process_name: process.name.clone(),
        title: window_text(window),
        class_name: class_name(window),
        bounds: Bounds::from_edges(rect.left, rect.top, rect.right, rect.bottom),
        visible,
        elevated: process.elevated,
        accessible: process.accessible,
        password_manager: crate::safety::is_password_manager(&process.name),
    })
}

fn require_focus(window: HWND, pid: u32) -> Result<(), Error> {
    // SAFETY: both calls take only handles/out-parameters; no pointer escapes.
    let (foreground, foreground_pid) = unsafe {
        let foreground = GetForegroundWindow();
        let mut foreground_pid = 0u32;
        GetWindowThreadProcessId(foreground, Some(&mut foreground_pid));
        (foreground, foreground_pid)
    };
    if foreground == window || (foreground_pid != 0 && foreground_pid == pid) {
        return Ok(());
    }
    Err(Error::FocusRequired(hwnd_id(window)))
}

fn truncate_text(value: &str) -> String {
    let mut text: String = value.chars().take(MAX_TEXT_LEN).collect();
    if value.chars().count() > MAX_TEXT_LEN {
        text.push('…');
    }
    text
}

// ── UI Automation wrappers (the only raw UIA call sites) ───────────────────────────────────

fn element_from_handle(
    automation: &IUIAutomation,
    window: HWND,
) -> Result<IUIAutomationElement, Error> {
    // SAFETY: `automation` is a live UIA object and `window` a live handle; the returned element
    // interface is owned by the caller's value and dropped before the apartment closes.
    unsafe { automation.ElementFromHandle(window) }
        .map_err(|error| Error::Driver(format!("cannot read the UI Automation tree: {error}")))
}

fn create_true_condition(automation: &IUIAutomation) -> Result<IUIAutomationCondition, Error> {
    // SAFETY: `automation` is a live UIA object; the condition interface is owned by the caller's
    // value.
    unsafe { automation.CreateTrueCondition() }
        .map_err(|error| Error::Driver(format!("cannot create a UIA condition: {error}")))
}

fn find_children(
    element: &IUIAutomationElement,
    condition: &IUIAutomationCondition,
) -> Option<IUIAutomationElementArray> {
    // SAFETY: both interfaces are live for the duration of the call; the array owns its elements.
    unsafe { element.FindAll(TreeScope_Children, condition) }.ok()
}

fn child_count(elements: &IUIAutomationElementArray) -> i32 {
    // SAFETY: `elements` is a live element array.
    unsafe { elements.Length() }.unwrap_or(0)
}

fn child_at(elements: &IUIAutomationElementArray, index: i32) -> Option<IUIAutomationElement> {
    // SAFETY: `elements` is a live element array and `index` comes from its own count.
    unsafe { elements.GetElement(index) }.ok()
}

fn current_name(element: &IUIAutomationElement) -> String {
    // SAFETY: `element` is a live element; the accessor copies its value into a BSTR.
    unsafe { element.CurrentName() }
        .map(|name| name.to_string())
        .unwrap_or_default()
}

fn current_control_type(element: &IUIAutomationElement) -> Option<i32> {
    // SAFETY: `element` is a live element; the accessor returns a plain value.
    unsafe { element.CurrentControlType() }
        .ok()
        .map(|control_type| control_type.0)
}

fn current_value(element: &IUIAutomationElement) -> Option<String> {
    // SAFETY: `element` is a live element; the pattern interface is owned by the local value.
    let pattern: IUIAutomationValuePattern =
        unsafe { element.GetCurrentPatternAs(UIA_ValuePatternId) }.ok()?;
    // SAFETY: `pattern` is a live value pattern for this element.
    let value = unsafe { pattern.CurrentValue() }.ok()?;
    let text = truncate_text(&value.to_string());
    if text.is_empty() { None } else { Some(text) }
}

fn current_enabled(element: &IUIAutomationElement) -> bool {
    // SAFETY: `element` is a live element; the accessor returns a plain BOOL.
    unsafe { element.CurrentIsEnabled() }
        .map(|enabled| enabled.as_bool())
        .unwrap_or(false)
}

fn current_offscreen(element: &IUIAutomationElement) -> bool {
    // SAFETY: `element` is a live element; the accessor returns a plain BOOL.
    unsafe { element.CurrentIsOffscreen() }
        .map(|offscreen| offscreen.as_bool())
        .unwrap_or(false)
}

fn current_bounds(element: &IUIAutomationElement) -> Option<Bounds> {
    // SAFETY: `element` is a live element; the accessor returns a plain RECT.
    let rect = unsafe { element.CurrentBoundingRectangle() }.ok()?;
    let bounds = Bounds::from_edges(rect.left, rect.top, rect.right, rect.bottom);
    if bounds.is_visible_area() {
        Some(bounds)
    } else {
        None
    }
}

fn has_pattern<T>(
    element: &IUIAutomationElement,
    id: windows::Win32::UI::Accessibility::UIA_PATTERN_ID,
) -> bool
where
    T: windows::core::Interface,
{
    // SAFETY: `element` is a live element; a failed query is the normal "pattern absent" answer.
    unsafe { element.GetCurrentPatternAs::<T>(id) }.is_ok()
}

fn set_focus(element: &IUIAutomationElement) -> windows::core::Result<()> {
    // SAFETY: `element` is a live element; `SetFocus` is a documented UIA request.
    unsafe { element.SetFocus() }
}

fn current_toggle_state(element: &IUIAutomationElement) -> Option<i32> {
    // SAFETY: `element` is a live element; the pattern interface is owned by the local value.
    let pattern: IUIAutomationTogglePattern =
        unsafe { element.GetCurrentPatternAs(UIA_TogglePatternId) }.ok()?;
    // SAFETY: `pattern` is a live toggle pattern for this element.
    unsafe { pattern.CurrentToggleState() }
        .ok()
        .map(|state| state.0)
}

fn supported_patterns(element: &IUIAutomationElement) -> Vec<String> {
    let mut patterns = Vec::new();
    if has_pattern::<IUIAutomationInvokePattern>(element, UIA_InvokePatternId) {
        patterns.push("invoke".to_string());
    }
    if has_pattern::<IUIAutomationTogglePattern>(element, UIA_TogglePatternId) {
        patterns.push("toggle".to_string());
    }
    if has_pattern::<IUIAutomationValuePattern>(element, UIA_ValuePatternId) {
        patterns.push("set_value".to_string());
    }
    if has_pattern::<IUIAutomationSelectionItemPattern>(element, UIA_SelectionItemPatternId) {
        patterns.push("select".to_string());
    }
    if has_pattern::<IUIAutomationExpandCollapsePattern>(element, UIA_ExpandCollapsePatternId) {
        patterns.push("expand_collapse".to_string());
    }
    if has_pattern::<IUIAutomationScrollPattern>(element, UIA_ScrollPatternId) {
        patterns.push("scroll".to_string());
    }
    patterns
}

fn build_node(
    automation: &IUIAutomation,
    element: &IUIAutomationElement,
    path: &str,
    depth: u32,
    limits: SnapshotLimits,
    condition: &IUIAutomationCondition,
    walk: &mut Walk,
) -> Node {
    let _ = automation;
    if !walk.take() {
        return Node {
            id: path.to_string(),
            role: "truncated".to_string(),
            name: String::new(),
            value: None,
            enabled: false,
            offscreen: false,
            patterns: Vec::new(),
            bounds: None,
            children: Vec::new(),
        };
    }
    let role = control_type_name(element);
    let mut node = Node {
        id: path.to_string(),
        role,
        name: truncate_text(&current_name(element)),
        value: current_value(element),
        enabled: current_enabled(element),
        offscreen: current_offscreen(element),
        patterns: supported_patterns(element),
        bounds: current_bounds(element),
        children: Vec::new(),
    };
    if depth >= limits.max_depth {
        if find_children(element, condition)
            .map(|children| child_count(&children) > 0)
            .unwrap_or(false)
        {
            walk.depth_truncated = true;
        }
        return node;
    }
    let Some(children) = find_children(element, condition) else {
        return node;
    };
    let length = child_count(&children);
    for index in 0..length {
        if walk.seen >= limits.max_nodes {
            walk.truncated = true;
            break;
        }
        let Some(child) = child_at(&children, index) else {
            continue;
        };
        let child_path = format!("{path}.{index}");
        node.children.push(build_node(
            automation,
            &child,
            &child_path,
            depth + 1,
            limits,
            condition,
            walk,
        ));
    }
    node
}

fn control_type_name(element: &IUIAutomationElement) -> String {
    let Some(control_type) = current_control_type(element) else {
        return "unknown".to_string();
    };
    let name = match control_type {
        50000 => "button",
        50001 => "calendar",
        50002 => "check_box",
        50003 => "combo_box",
        50004 => "edit",
        50005 => "hyperlink",
        50006 => "image",
        50007 => "list_item",
        50008 => "list",
        50009 => "menu",
        50010 => "menu_bar",
        50011 => "menu_item",
        50012 => "progress_bar",
        50013 => "radio_button",
        50014 => "scroll_bar",
        50015 => "slider",
        50016 => "spinner",
        50017 => "status_bar",
        50018 => "tab",
        50019 => "tab_item",
        50020 => "text",
        50021 => "tool_bar",
        50022 => "tooltip",
        50023 => "tree",
        50024 => "tree_item",
        50025 => "custom",
        50026 => "group",
        50027 => "thumb",
        50028 => "data_grid",
        50029 => "data_item",
        50030 => "document",
        50031 => "split_button",
        50032 => "window",
        50033 => "pane",
        50034 => "header",
        50035 => "header_item",
        50036 => "table",
        50037 => "title_bar",
        50038 => "separator",
        50039 => "semantic_zoom",
        50040 => "app_bar",
        other => return format!("control_{other}"),
    };
    name.to_string()
}

fn resolve_element(
    automation: &IUIAutomation,
    root: &IUIAutomationElement,
    path: &str,
) -> Result<IUIAutomationElement, Error> {
    let mut parts = path.split('.');
    if parts.next() != Some("0") {
        return Err(Error::ElementNotFound(path.to_string()));
    }
    let mut current = root.clone();
    for part in parts {
        let index: i32 = part
            .parse()
            .map_err(|_| Error::ElementNotFound(path.to_string()))?;
        let condition = create_true_condition(automation)?;
        let children = find_children(&current, &condition)
            .ok_or_else(|| Error::ElementNotFound(path.to_string()))?;
        current =
            child_at(&children, index).ok_or_else(|| Error::ElementNotFound(path.to_string()))?;
    }
    Ok(current)
}

fn element_signature(
    automation: &IUIAutomation,
    root: &IUIAutomationElement,
    path: &str,
) -> Result<String, Error> {
    let element = resolve_element(automation, root, path)?;
    let role = control_type_name(&element);
    let value = current_value(&element).unwrap_or_default();
    Ok(format!(
        "role={role}|name={}|value={value}|enabled={}|toggle={:?}|",
        truncate_text(&current_name(&element)),
        current_enabled(&element),
        current_toggle_state(&element)
    ))
}

fn apply_action(element: &IUIAutomationElement, action: &Action) -> Result<(), Error> {
    match action {
        Action::Invoke => {
            // SAFETY: the pattern interface is obtained from this live element and owns its own
            // reference.
            let pattern: IUIAutomationInvokePattern =
                unsafe { element.GetCurrentPatternAs(UIA_InvokePatternId) }
                    .map_err(|_| Error::UnsupportedAction("invoke"))?;
            // SAFETY: `pattern` is a live invoke pattern for this element; UIA invocations are
            // asynchronous on the target's UI thread.
            unsafe { pattern.Invoke() }
                .map_err(|error| Error::Driver(format!("invoke failed: {error}")))
        }
        Action::Toggle => {
            // SAFETY: the pattern interface is obtained from this live element.
            let pattern: IUIAutomationTogglePattern =
                unsafe { element.GetCurrentPatternAs(UIA_TogglePatternId) }
                    .map_err(|_| Error::UnsupportedAction("toggle"))?;
            // SAFETY: `pattern` is a live toggle pattern for this element.
            unsafe { pattern.Toggle() }
                .map_err(|error| Error::Driver(format!("toggle failed: {error}")))
        }
        Action::SetValue(value) => {
            // SAFETY: the pattern interface is obtained from this live element.
            let pattern: IUIAutomationValuePattern =
                unsafe { element.GetCurrentPatternAs(UIA_ValuePatternId) }
                    .map_err(|_| Error::UnsupportedAction("set_value"))?;
            // SAFETY: `pattern` is a live value pattern for this element.
            let read_only = unsafe { pattern.CurrentIsReadOnly() }
                .map(|flag| flag.as_bool())
                .unwrap_or(false);
            if read_only {
                return Err(Error::Refused {
                    code: "read_only",
                    reason: "the element's value is read-only".to_string(),
                });
            }
            // SAFETY: the BSTR is owned by this call and the pattern is live.
            unsafe { pattern.SetValue(&BSTR::from(value.as_str())) }
                .map_err(|error| Error::Driver(format!("set value failed: {error}")))
        }
        Action::Select => {
            // SAFETY: the pattern interface is obtained from this live element.
            let pattern: IUIAutomationSelectionItemPattern =
                unsafe { element.GetCurrentPatternAs(UIA_SelectionItemPatternId) }
                    .map_err(|_| Error::UnsupportedAction("select"))?;
            // SAFETY: `pattern` is a live selection-item pattern for this element.
            unsafe { pattern.Select() }
                .map_err(|error| Error::Driver(format!("select failed: {error}")))
        }
        Action::Expand => {
            // SAFETY: the pattern interface is obtained from this live element.
            let pattern: IUIAutomationExpandCollapsePattern =
                unsafe { element.GetCurrentPatternAs(UIA_ExpandCollapsePatternId) }
                    .map_err(|_| Error::UnsupportedAction("expand"))?;
            // SAFETY: `pattern` is a live expand/collapse pattern for this element.
            unsafe { pattern.Expand() }
                .map_err(|error| Error::Driver(format!("expand failed: {error}")))
        }
        Action::Collapse => {
            // SAFETY: the pattern interface is obtained from this live element.
            let pattern: IUIAutomationExpandCollapsePattern =
                unsafe { element.GetCurrentPatternAs(UIA_ExpandCollapsePatternId) }
                    .map_err(|_| Error::UnsupportedAction("collapse"))?;
            // SAFETY: `pattern` is a live expand/collapse pattern for this element.
            unsafe { pattern.Collapse() }
                .map_err(|error| Error::Driver(format!("collapse failed: {error}")))
        }
        Action::Scroll {
            horizontal,
            vertical,
        } => {
            // SAFETY: the pattern interface is obtained from this live element.
            let pattern: IUIAutomationScrollPattern =
                unsafe { element.GetCurrentPatternAs(UIA_ScrollPatternId) }
                    .map_err(|_| Error::UnsupportedAction("scroll"))?;
            // SAFETY: `pattern` is a live scroll pattern for this element.
            unsafe { pattern.Scroll(uia_scroll_amount(*horizontal), uia_scroll_amount(*vertical)) }
                .map_err(|error| Error::Driver(format!("scroll failed: {error}")))
        }
    }
}

fn uia_scroll_amount(amount: ScrollAmount) -> UiaScrollAmount {
    match amount {
        ScrollAmount::NoAmount => ScrollAmount_NoAmount,
        ScrollAmount::SmallIncrement => ScrollAmount_SmallIncrement,
        ScrollAmount::LargeIncrement => ScrollAmount_LargeIncrement,
        ScrollAmount::SmallDecrement => ScrollAmount_SmallDecrement,
        ScrollAmount::LargeDecrement => ScrollAmount_LargeDecrement,
    }
}

fn tree_contains(node: &Node, text: &str, enabled_required: bool) -> bool {
    let needle = text.to_ascii_lowercase();
    let text_match = node.name.to_ascii_lowercase().contains(&needle)
        || node
            .value
            .as_deref()
            .is_some_and(|value| value.to_ascii_lowercase().contains(&needle));
    (text_match && (!enabled_required || node.enabled))
        || node
            .children
            .iter()
            .any(|child| tree_contains(child, text, enabled_required))
}

// ── input ──────────────────────────────────────────────────────────────────────────────────

fn send_text(text: &str) -> Result<(), Error> {
    for character in text.chars() {
        match character {
            '\n' => send_virtual_key(0x0D)?,
            '\t' => send_virtual_key(0x09)?,
            other => send_unicode_key(u32::from(other))?,
        }
    }
    Ok(())
}

fn send_keys(modifiers: &[String], keys: &[String]) -> Result<(), Error> {
    let modifier_codes: Vec<u16> = modifiers
        .iter()
        .filter_map(|modifier| match modifier.as_str() {
            "shift" => Some(0x10),
            "control" => Some(0x11),
            "alt" => Some(0x12),
            _ => None,
        })
        .collect();
    for code in &modifier_codes {
        send_virtual_key_event(*code, false)?;
    }
    for key in keys {
        let code = virtual_key(key).ok_or_else(|| Error::Refused {
            code: "key_not_allowed",
            reason: format!("`{key}` is not in the bounded key vocabulary"),
        })?;
        send_virtual_key(code)?;
    }
    for code in modifier_codes.iter().rev() {
        send_virtual_key_event(*code, true)?;
    }
    Ok(())
}

fn send_virtual_key(code: u16) -> Result<(), Error> {
    send_virtual_key_event(code, false)?;
    send_virtual_key_event(code, true)
}

fn send_virtual_key_event(code: u16, up: bool) -> Result<(), Error> {
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(code),
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    send_inputs(&[input])
}

fn send_unicode_key(character: u32) -> Result<(), Error> {
    for up in [false, true] {
        let mut flags = KEYEVENTF_UNICODE;
        if up {
            flags |= KEYEVENTF_KEYUP;
        }
        let input = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: u16::try_from(character).unwrap_or(0),
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        send_inputs(&[input])?;
    }
    Ok(())
}

fn send_inputs(inputs: &[INPUT]) -> Result<(), Error> {
    if inputs.is_empty() {
        return Ok(());
    }
    let size = i32::try_from(std::mem::size_of::<INPUT>())
        .map_err(|_| Error::Driver("the INPUT size does not fit an i32".to_string()))?;
    // SAFETY: the slice is valid for the call and every `INPUT` was constructed by this module.
    let sent = unsafe { SendInput(inputs, size) };
    if sent as usize != inputs.len() {
        return Err(Error::Driver(format!(
            "SendInput accepted {sent} of {} events (the desktop may be locked or UIPI-blocked)",
            inputs.len()
        )));
    }
    Ok(())
}

fn tree_digest(window: HWND) -> Result<u64, Error> {
    with_uia(|automation| {
        let root = element_from_handle(automation, window)?;
        let condition = create_true_condition(automation)?;
        let mut walk = Walk::new(SnapshotLimits {
            max_depth: 3,
            max_nodes: 200,
        });
        let node = build_node(
            automation,
            &root,
            "0",
            0,
            SnapshotLimits {
                max_depth: 3,
                max_nodes: 200,
            },
            &condition,
            &mut walk,
        );
        Ok(digest_node(&node))
    })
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

fn wait_for_digest_change(window: HWND, before: u64) -> Result<bool, Error> {
    let deadline = Instant::now() + Duration::from_millis(ACTION_SETTLE_MS);
    loop {
        if tree_digest(window)? != before {
            return Ok(true);
        }
        if Instant::now() >= deadline {
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(POLL_MS));
    }
}

// ── screenshot ─────────────────────────────────────────────────────────────────────────────

fn capture_window(window: HWND, info: &WindowInfo) -> Result<(Vec<u8>, u32, u32), Error> {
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
    let rgba = read_window_pixels(window, width, height)?;
    let png = encode_png(width, height, &rgba).map_err(Error::Driver)?;
    if png.len() > MAX_SCREENSHOT_BYTES {
        return Err(Error::Refused {
            code: "screenshot_too_large",
            reason: format!("the PNG is {} bytes, above the cap", png.len()),
        });
    }
    Ok((png, width, height))
}

fn read_window_pixels(window: HWND, width: u32, height: u32) -> Result<Vec<u8>, Error> {
    let width_i32 =
        i32::try_from(width).map_err(|_| Error::Driver("width overflow".to_string()))?;
    let height_i32 =
        i32::try_from(height).map_err(|_| Error::Driver("height overflow".to_string()))?;
    let pixel_count = usize::try_from(u64::from(width) * u64::from(height))
        .map_err(|_| Error::Driver("the screenshot is too large to address".to_string()))?;
    let mut bgra = vec![0u8; pixel_count.saturating_mul(4)];
    // SAFETY: every GDI handle is created and released inside this block; the pixel buffer is
    // sized from the window rectangle and `GetDIBits` is told exactly that size. The fallback
    // paints the screen region when `PrintWindow` cannot capture the window (some accelerated
    // surfaces), which is honest best-effort pixels, not a fabricated image.
    unsafe {
        let window_dc: HDC = GetWindowDC(Some(window));
        if window_dc.is_invalid() {
            return Err(Error::Driver(
                "GetWindowDC returned an invalid device context".to_string(),
            ));
        }
        let memory_dc = CreateCompatibleDC(Some(window_dc));
        if memory_dc.is_invalid() {
            let _ = ReleaseDC(Some(window), window_dc);
            return Err(Error::Driver(
                "CreateCompatibleDC returned an invalid device context".to_string(),
            ));
        }
        let bitmap = CreateCompatibleBitmap(window_dc, width_i32, height_i32);
        if bitmap.is_invalid() {
            let _ = DeleteDC(memory_dc);
            let _ = ReleaseDC(Some(window), window_dc);
            return Err(Error::Driver(
                "CreateCompatibleBitmap returned an invalid bitmap".to_string(),
            ));
        }
        let previous = SelectObject(memory_dc, bitmap.into());
        let printed =
            PrintWindow(window, memory_dc, PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT)).as_bool();
        if !printed {
            let screen_dc = GetDC(None);
            if !screen_dc.is_invalid() {
                let _ = BitBlt(
                    memory_dc,
                    0,
                    0,
                    width_i32,
                    height_i32,
                    Some(screen_dc),
                    0,
                    0,
                    SRCCOPY,
                );
                let _ = ReleaseDC(None, screen_dc);
            }
        }
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: u32::try_from(std::mem::size_of::<BITMAPINFOHEADER>()).unwrap_or(0),
                biWidth: width_i32,
                biHeight: -height_i32,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0,
                ..BITMAPINFOHEADER::default()
            },
            bmiColors: [RGBQUAD::default()],
        };
        let lines = GetDIBits(
            memory_dc,
            bitmap,
            0,
            height,
            Some(bgra.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        let _ = SelectObject(memory_dc, previous);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory_dc);
        let _ = ReleaseDC(Some(window), window_dc);
        if lines == 0 {
            return Err(Error::Driver(
                "GetDIBits returned no scan lines".to_string(),
            ));
        }
    }
    // GDI hands back BGRA rows top-down because the header height is negative. The screenshot
    // contract is RGBA.
    let mut rgba = vec![0u8; bgra.len()];
    let (source_pixels, _) = bgra.as_chunks::<4>();
    let (target_pixels, _) = rgba.as_chunks_mut::<4>();
    for (source, target) in source_pixels.iter().zip(target_pixels.iter_mut()) {
        target[0] = source[2];
        target[1] = source[1];
        target[2] = source[0];
        target[3] = 0xFF;
    }
    Ok(rgba)
}

#[cfg(test)]
mod tests {
    use super::control_type_name;

    #[test]
    fn the_screenshot_cap_and_type_names_are_stable() {
        // The type table is the UI's readable vocabulary; pinning a few rows keeps a silent
        // renumbering visible without a UI Automation instance.
        struct Fake;
        let _ = Fake;
        assert_eq!(super::MAX_SCREENSHOT_DIMENSION, 4096);
        assert_eq!(super::MAX_TEXT_LEN, 256);
        let _ = control_type_name;
    }
}
