//! **Computer use** — the native permissive driver behind the Inspect activity and the
//! `computer_*` MCP tools.
//!
//! This crate is the *driver*, not the agent: it observes a desktop (top-level windows/apps, an
//! accessibility-tree snapshot, a window screenshot) and injects actions (UI Automation patterns
//! and, with explicit consent, raw text/key input). It returns evidence ("the action was sent and
//! the tree changed") rather than a bare `success: true`.
//!
//! # Platform policy
//!
//! * **Windows** is implemented natively on the Microsoft `windows` bindings (MIT OR Apache-2.0):
//!   UI Automation for the tree and the semantic patterns, Win32 for the process/window inventory
//!   and focus, GDI/`PrintWindow` for the screenshot, `SendInput` for T2 input. No PowerShell, no
//!   external helper, no AGPL/FSL component — see `docs/computer-use-app.md` §2.
//! * **macOS** is implemented natively on the `objc2` family (MIT / `Zlib OR Apache-2.0 OR MIT`):
//!   `CGWindowListCopyWindowInfo` + `NSRunningApplication` for the inventory, the Accessibility API
//!   (`AXUIElement`) for the tree and semantic actions, ScreenCaptureKit `SCScreenshotManager`
//!   (macOS 14+) with a `CGWindowListCreateImage` fallback, and `CGEvent` for T2 input. It is behind
//!   the operating system's TCC grants — Accessibility and Screen Recording — and reports their
//!   status through [`Capabilities`] with a typed, actionable error when they are missing. See
//!   `docs/computer-use-macos.md`.
//! * **Other platforms** (Linux ships the engine but not the desktop feature) return a typed
//!   [`Error::Unsupported`] with the platform and the reason. There is deliberately no fake success:
//!   the UI renders an honest "unavailable on this platform" state.
//! * A deterministic [`fake`] driver is always available for the contract tests and the UI
//!   fixtures; it is selected only by an explicit environment opt-in and reports itself as
//!   `driver: "fake"`.
//!
//! # Safety tiers
//!
//! | tier | operations | rule |
//! | --- | --- | --- |
//! | **T0** read-only | windows/apps, tree, screenshot, wait, audit | always allowed |
//! | **T1** semantic actions | UIA Invoke/Toggle/SetValue/Select/Expand/Collapse/Scroll | allowed; no focus steal |
//! | **T2** raw input | text, keys | requires explicit `consent`, the target window must already be foreground, and system shortcuts are refused |
//!
//! Independently of the tier, a target that is a password manager, an elevated process, or
//! inaccessible (access denied opening the process) is refused with a typed reason. The engine
//! enforces the same rules on its side; the driver is the backstop.
//!
//! # Threading
//!
//! Every driver call is synchronous and self-contained (a UI Automation object is created and
//! released inside one call, and a snapshot is re-resolved by path rather than by holding COM
//! element pointers across threads). The engine calls these methods from a blocking pool.
//! `Driver` is therefore `Send + Sync` and the snapshot registry is internally synchronised.

#![deny(missing_docs)]

pub mod fake;
mod image;

pub use fake::FakeDriver;
pub mod safety;

#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use windows::WindowsDriver;

#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "macos")]
pub use macos::{MacosDriver, accessibility_trusted, screen_recording_allowed};

mod unsupported;

use std::sync::Arc;

/// The maximum tree depth a snapshot may request.
pub const MAX_TREE_DEPTH: u32 = 48;
/// The default tree depth.
pub const DEFAULT_TREE_DEPTH: u32 = 8;
/// The maximum node count a snapshot may request.
pub const MAX_TREE_NODES: u32 = 4000;
/// The default node count.
pub const DEFAULT_TREE_NODES: u32 = 800;
/// The maximum snapshot registry size retained for action re-resolution.
pub const MAX_RETAINED_SNAPSHOTS: usize = 16;
/// The maximum text a T2 type request may carry.
pub const MAX_TEXT_BYTES: usize = 4096;
/// The maximum number of key names in one T2 key request.
pub const MAX_KEYS: usize = 8;
/// The maximum screenshot byte length (PNG).
pub const MAX_SCREENSHOT_BYTES: usize = 24 * 1024 * 1024;
/// The default wait timeout.
pub const DEFAULT_WAIT_MS: u64 = 5000;
/// The maximum wait timeout.
pub const MAX_WAIT_MS: u64 = 60_000;

/// A screen rectangle in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Bounds {
    /// Left edge (screen coordinates).
    pub x: i32,
    /// Top edge (screen coordinates).
    pub y: i32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

impl Bounds {
    /// A rectangle from a Win32-style `(left, top, right, bottom)` tuple.
    #[must_use]
    pub fn from_edges(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            x: left,
            y: top,
            width: u32::try_from(right.saturating_sub(left)).unwrap_or(0),
            height: u32::try_from(bottom.saturating_sub(top)).unwrap_or(0),
        }
    }

    /// True when the rectangle has a non-zero area.
    #[must_use]
    pub const fn is_visible_area(&self) -> bool {
        self.width > 0 && self.height > 0
    }
}

/// One top-level window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowInfo {
    /// A stable-for-the-lifetime-of-the-window identifier (the Win32 `HWND` value).
    pub window_id: i64,
    /// The owning process id.
    pub pid: u32,
    /// The executable's file name (`notepad.exe`), or a placeholder when inaccessible.
    pub process_name: String,
    /// The window title.
    pub title: String,
    /// The Win32 window class.
    pub class_name: String,
    /// The window rectangle.
    pub bounds: Bounds,
    /// Whether the window is visible.
    pub visible: bool,
    /// Whether the owning process token is elevated (or could not be opened).
    pub elevated: bool,
    /// Whether the owning process could be opened for limited query (false = inaccessible).
    pub accessible: bool,
    /// Whether the process name is on the bounded password-manager list.
    pub password_manager: bool,
}

impl WindowInfo {
    /// True when the window is a normal, actionable target. The driver refuses the rest with a
    /// typed reason; this helper is for the UI's disabled state and the engine's pre-check.
    #[must_use]
    pub const fn actionable(&self) -> bool {
        !self.password_manager && !self.elevated && self.accessible
    }
}

/// One application (a process with one or more windows).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppInfo {
    /// The process id.
    pub pid: u32,
    /// The executable's file name.
    pub name: String,
    /// The number of top-level windows.
    pub window_count: u32,
    /// Whether any window's process is elevated (or inaccessible).
    pub elevated: bool,
    /// Whether the process is on the password-manager list.
    pub password_manager: bool,
}

/// One accessibility-tree node, with a snapshot-scoped element id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    /// The element id, stable within its snapshot (`0`, `0.2`, `0.2.1`, …). It is a tree path, so
    /// an action re-resolves the live element instead of holding a COM pointer across calls.
    pub id: String,
    /// The UI Automation role (a stable lower-case name such as `button`, `edit`, `text`).
    pub role: String,
    /// The accessible name (trimmed to a bounded length).
    pub name: String,
    /// The current value, when the element exposes a value pattern.
    pub value: Option<String>,
    /// Whether the element is enabled.
    pub enabled: bool,
    /// Whether the element is off-screen.
    pub offscreen: bool,
    /// The supported action names (`invoke`, `toggle`, `set_value`, `select`, `expand_collapse`,
    /// `scroll`); the UI enables only those controls.
    pub patterns: Vec<String>,
    /// The element rectangle, in screen coordinates.
    pub bounds: Option<Bounds>,
    /// Child nodes (bounded).
    pub children: Vec<Node>,
}

impl Node {
    /// Count every node in this subtree (including itself).
    #[must_use]
    pub fn subtree_len(&self) -> usize {
        1 + self.children.iter().map(Node::subtree_len).sum::<usize>()
    }

    /// Find a node by id in this subtree.
    #[must_use]
    pub fn find(&self, id: &str) -> Option<&Node> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter().find_map(|child| child.find(id))
    }

    /// The number of children.
    #[must_use]
    pub fn child_count(&self) -> usize {
        self.children.len()
    }
}

/// A bounded label for a hint used by safety refusals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    /// Read-only observation.
    ReadOnly,
    /// UI Automation semantic action.
    Semantic,
    /// Raw text/key input (requires explicit consent).
    RawInput,
}

impl Tier {
    /// The wire spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "t0",
            Self::Semantic => "t1",
            Self::RawInput => "t2",
        }
    }
}

/// The limits a snapshot request carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapshotLimits {
    /// Maximum recursion depth.
    pub max_depth: u32,
    /// Maximum number of nodes.
    pub max_nodes: u32,
}

impl Default for SnapshotLimits {
    fn default() -> Self {
        Self {
            max_depth: DEFAULT_TREE_DEPTH,
            max_nodes: DEFAULT_TREE_NODES,
        }
    }
}

impl SnapshotLimits {
    /// Clamp the requested limits to the crate caps.
    #[must_use]
    pub fn bounded(max_depth: Option<u32>, max_nodes: Option<u32>) -> Self {
        Self {
            max_depth: max_depth
                .unwrap_or(DEFAULT_TREE_DEPTH)
                .clamp(1, MAX_TREE_DEPTH),
            max_nodes: max_nodes
                .unwrap_or(DEFAULT_TREE_NODES)
                .clamp(1, MAX_TREE_NODES),
        }
    }
}

/// One accessibility-tree snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    /// The snapshot id; an action must name it so a stale observation cannot be acted on.
    pub snapshot_id: String,
    /// The window the tree was taken from.
    pub window: WindowInfo,
    /// The root node (the window element).
    pub root: Node,
    /// The number of nodes retained.
    pub node_count: u32,
    /// Whether the node budget cut the tree.
    pub truncated: bool,
    /// Whether the depth budget cut the tree.
    pub depth_truncated: bool,
}

/// A window screenshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screenshot {
    /// The window captured.
    pub window: i64,
    /// The PNG bytes.
    pub png: Vec<u8>,
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// SHA-256 of the PNG bytes (lower-case hex).
    pub sha256: String,
    /// The captured window rectangle.
    pub bounds: Bounds,
}

/// A UI Automation scroll amount.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollAmount {
    /// Do not scroll this axis.
    NoAmount,
    /// A small increment.
    SmallIncrement,
    /// A large increment.
    LargeIncrement,
    /// A small decrement.
    SmallDecrement,
    /// A large decrement.
    LargeDecrement,
}

impl ScrollAmount {
    /// The wire spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NoAmount => "no_amount",
            Self::SmallIncrement => "small_increment",
            Self::LargeIncrement => "large_increment",
            Self::SmallDecrement => "small_decrement",
            Self::LargeDecrement => "large_decrement",
        }
    }
}

/// A semantic action on one snapshot element (tier T1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Invoke (button, menu item, hyperlink).
    Invoke,
    /// Toggle (check box, switch).
    Toggle,
    /// Set the value of an edit/combo.
    SetValue(String),
    /// Select an item.
    Select,
    /// Expand (tree item, combo box).
    Expand,
    /// Collapse.
    Collapse,
    /// Scroll (horizontal, vertical amounts).
    Scroll {
        /// Horizontal amount.
        horizontal: ScrollAmount,
        /// Vertical amount.
        vertical: ScrollAmount,
    },
}

impl Action {
    /// The audit/event spelling.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Invoke => "invoke",
            Self::Toggle => "toggle",
            Self::SetValue(_) => "set_value",
            Self::Select => "select",
            Self::Expand => "expand",
            Self::Collapse => "collapse",
            Self::Scroll { .. } => "scroll",
        }
    }

    /// The safety tier (always [`Tier::Semantic`]).
    #[must_use]
    pub const fn tier(&self) -> Tier {
        Tier::Semantic
    }
}

/// A semantic action request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionRequest {
    /// The target window.
    pub window: i64,
    /// The snapshot the element id belongs to.
    pub snapshot: String,
    /// The element id (`0.2.1`).
    pub element: String,
    /// The action.
    pub action: Action,
}

/// The evidence a driver returns for an action or input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// Whether the platform accepted the call.
    pub sent: bool,
    /// Whether the driver observed the effect (a tree/value change after the action). "The call
    /// returned" is never reported as verified.
    pub effect_verified: bool,
    /// A human explanation of what was observed.
    pub detail: String,
    /// The id of a fresh snapshot taken after the action (registered for further actions).
    pub snapshot_after: Option<String>,
    /// SHA-256 of a screenshot taken after the action, when the caller asked for one.
    pub screenshot_sha256: Option<String>,
    /// Whether the foreground window changed across the action.
    pub foreground_changed: bool,
}

/// A T2 text input request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextRequest {
    /// The target window (must already be foreground).
    pub window: i64,
    /// The text to type (bounded by [`MAX_TEXT_BYTES`]).
    pub text: String,
    /// An element to focus first (from the last snapshot), or `None` for the current focus.
    pub element: Option<String>,
    /// Press Enter after the text.
    pub submit: bool,
    /// The caller's explicit consent for raw input.
    pub consent: bool,
}

/// A keyboard modifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modifier {
    /// Shift.
    Shift,
    /// Control.
    Control,
    /// Alt.
    Alt,
}

impl Modifier {
    /// The wire spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Shift => "shift",
            Self::Control => "control",
            Self::Alt => "alt",
        }
    }
}

/// A T2 key request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyRequest {
    /// The target window (must already be foreground).
    pub window: i64,
    /// Modifiers held for every key.
    pub modifiers: Vec<Modifier>,
    /// The key names (`enter`, `tab`, `f4`, `a`, …).
    pub keys: Vec<String>,
    /// The caller's explicit consent for raw input.
    pub consent: bool,
}

/// What a wait request polls for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WaitFor {
    /// Any node whose name or value contains the text (case-insensitive).
    Text(String),
    /// A node whose name contains the text **and** is enabled.
    Enabled(String),
    /// The window title contains the text (case-insensitive).
    WindowTitle(String),
}

/// A bounded wait request (tier T0).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitRequest {
    /// The target window.
    pub window: i64,
    /// What to poll for.
    pub wait_for: WaitFor,
    /// The timeout in milliseconds.
    pub timeout_ms: u64,
}

/// A wait result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitOutcome {
    /// Whether the condition became true before the timeout.
    pub matched: bool,
    /// How long the poll took.
    pub waited_ms: u64,
    /// A fresh snapshot taken when the condition matched (or the last one at timeout).
    pub snapshot_after: String,
    /// The number of nodes in the final snapshot.
    pub node_count: u32,
}

/// What a machine can do with this driver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capabilities {
    /// The operating system (`windows`, `macos`, …).
    pub platform: String,
    /// The driver implementation (`winauto`, `fake`, `unsupported`).
    pub driver: String,
    /// Whether observation and actions are available.
    pub available: bool,
    /// Whether the accessibility tree is available.
    pub tree: bool,
    /// Whether window screenshots are available.
    pub screenshot: bool,
    /// Whether tier T1 semantic actions are available.
    pub semantic_actions: bool,
    /// Whether tier T2 raw input is available (still requires consent per call).
    pub raw_input: bool,
    /// Whether waits are available.
    pub waits: bool,
    /// Whether the build requires per-call consent for tier T2.
    pub requires_consent: bool,
    /// Why the platform is unavailable (only when `available` is false). A driver may also use it to
    /// name a degraded capability's cause without declaring the platform unavailable — the macOS
    /// driver reports a missing Screen Recording grant here while `available` stays true.
    pub reason: Option<String>,
}

/// Why a driver call failed. Each variant maps to one stable engine error code; the engine adds the
/// prose. Refusals are typed data, never a bare string.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The platform is not supported by this build.
    #[error("computer use is unavailable on {platform}: {reason}")]
    Unsupported {
        /// The platform name.
        platform: String,
        /// The honest reason.
        reason: String,
    },
    /// No top-level window with that id.
    #[error("no window with id {0}")]
    WindowNotFound(i64),
    /// The target is refused by policy.
    #[error("the target is refused: {reason}")]
    Refused {
        /// A stable refusal code (`password_manager`, `elevated`, `inaccessible`,
        /// `system_shortcut`, `window_not_found`).
        code: &'static str,
        /// The human reason.
        reason: String,
    },
    /// Raw input was requested without explicit consent.
    #[error("tier T2 input requires explicit consent")]
    ConsentRequired,
    /// The snapshot expired or belongs to another window.
    #[error("snapshot `{0}` is stale; take a fresh tree snapshot")]
    StaleSnapshot(String),
    /// The element id is not in the snapshot.
    #[error("element `{0}` is not in the snapshot")]
    ElementNotFound(String),
    /// The element does not support the requested pattern.
    #[error("the element does not support {0}")]
    UnsupportedAction(&'static str),
    /// The target window is not the foreground window (raw input never steals focus).
    #[error("window {0} is not the foreground window")]
    FocusRequired(i64),
    /// The call timed out.
    #[error("the operation timed out after {0} ms")]
    Timeout(u64),
    /// The platform call failed.
    #[error("the computer driver failed: {0}")]
    Driver(String),
}

impl Error {
    /// The stable refusal/error code the engine maps onto its own vocabulary.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Unsupported { .. } => "computer_unavailable",
            Self::WindowNotFound(_) => "computer_window_not_found",
            Self::Refused { code, .. } => code,
            Self::ConsentRequired => "computer_consent_required",
            Self::StaleSnapshot(_) => "computer_snapshot_stale",
            Self::ElementNotFound(_) => "computer_element_not_found",
            Self::UnsupportedAction(_) => "computer_action_unsupported",
            Self::FocusRequired(_) => "computer_focus_required",
            Self::Timeout(_) => "computer_timeout",
            Self::Driver(_) => "computer_driver_error",
        }
    }
}

/// One computer-use driver. Every call is synchronous, self-contained and thread-safe.
pub trait Driver: Send + Sync {
    /// The capabilities this driver reports.
    fn capabilities(&self) -> Capabilities;

    /// List the top-level windows on this desktop.
    fn list_windows(&self) -> Result<Vec<WindowInfo>, Error>;

    /// List the processes that own at least one window.
    fn list_apps(&self) -> Result<Vec<AppInfo>, Error>;

    /// Take a bounded accessibility-tree snapshot of one window.
    fn snapshot(&self, window: i64, limits: SnapshotLimits) -> Result<Snapshot, Error>;

    /// Capture one window to PNG.
    fn screenshot(&self, window: i64) -> Result<Screenshot, Error>;

    /// Run one tier-T1 semantic action against a snapshot element.
    fn action(&self, request: &ActionRequest) -> Result<Outcome, Error>;

    /// Type text into the focused element of the target window (tier T2).
    fn type_text(&self, request: &TextRequest) -> Result<Outcome, Error>;

    /// Press keys in the target window (tier T2).
    fn press_keys(&self, request: &KeyRequest) -> Result<Outcome, Error>;

    /// Poll a bounded condition (tier T0).
    fn wait(&self, request: &WaitRequest) -> Result<WaitOutcome, Error>;
}

/// The environment variable that selects a driver. `fake` is test-only; the product launch never
/// sets it. `off` disables computer use with a typed reason.
pub const DRIVER_ENV: &str = "CODEDON_COMPUTER_DRIVER";

/// Build the driver this process should use.
///
/// * `CODEDON_COMPUTER_DRIVER=fake` → the deterministic [`fake::FakeDriver`] (tests, UI fixtures);
/// * `CODEDON_COMPUTER_DRIVER=off` → an unsupported driver with the "disabled by configuration"
///   reason;
/// * otherwise the native driver for the target platform: Windows, or a typed
///   [`Error::Unsupported`] on every other OS.
#[must_use]
pub fn driver() -> Arc<dyn Driver> {
    match std::env::var(DRIVER_ENV).as_deref() {
        Ok("fake") => Arc::new(fake::FakeDriver::new()),
        Ok("off") => Arc::new(unsupported::UnsupportedDriver::new(
            "computer use is disabled by configuration (CODEDON_COMPUTER_DRIVER=off)",
        )),
        _ => platform_driver(),
    }
}

/// Build the deterministic fake driver regardless of the environment (test/UI fixture entry point).
#[must_use]
pub fn fake_driver() -> Arc<dyn Driver> {
    Arc::new(fake::FakeDriver::new())
}

#[cfg(windows)]
fn platform_driver() -> Arc<dyn Driver> {
    Arc::new(windows::WindowsDriver::new())
}

#[cfg(target_os = "macos")]
fn platform_driver() -> Arc<dyn Driver> {
    Arc::new(macos::MacosDriver::new())
}

#[cfg(not(any(windows, target_os = "macos")))]
fn platform_driver() -> Arc<dyn Driver> {
    Arc::new(unsupported::UnsupportedDriver::new(
        "this build ships the native computer-use driver on Windows and macOS; this platform \
         returns a typed unsupported",
    ))
}
