//! Computer-use routes (schema revision 22).
//!
//! The Inspect activity and the `computer_*` MCP tools speak these types. The driver is the
//! `codedon-computer` crate (native Windows UI Automation, native macOS Accessibility/
//! ScreenCaptureKit; other platforms are a typed unsupported); the engine
//! is the composition root that enforces safety and consent, persists the append-only action log
//! and maps driver outcomes into receipts.
//!
//! # The safety model these types express
//!
//! * **T0** — [`ComputerStatusResponse`], apps/windows, [`ComputerTreeResponse`],
//!   [`ComputerScreenshotResponse`], waits and the audit: read-only, always allowed for an
//!   actionable target.
//! * **T1** — [`ComputerActionRequest`] runs exactly one UI Automation pattern on one element of a
//!   named snapshot. Nothing raw crosses the wire.
//! * **T2** — [`ComputerTypeRequest`] and [`ComputerKeyRequest`] require `consent: true` in the
//!   body; the engine refuses without it even if the UI forgot, and the key vocabulary is closed
//!   (no arbitrary virtual keys, system shortcuts refused).
//!
//! Every mutation answers with a [`ComputerReceiptView`]: driver, tier, action, before/after
//! snapshot ids, `sent`, `effect_verified` and the audit id. "The call returned" is never reported
//! as "the effect happened".
//!
//! Optional fields are omitted when absent (the contract convention).

use serde::{Deserialize, Serialize};

// ── status / safety ─────────────────────────────────────────────────────────────────────────

/// What this build's driver can do (and, when it cannot, the typed reason).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerCapabilitiesView {
    /// The operating system (`windows`, `macos`, …).
    pub platform: String,
    /// The driver implementation (`winauto`, `fake`, `unsupported`).
    pub driver: String,
    /// Whether observation and actions are available at all.
    pub available: bool,
    /// Whether the accessibility tree is available.
    pub tree: bool,
    /// Whether window screenshots are available.
    pub screenshot: bool,
    /// Whether tier T1 semantic actions are available.
    pub semantic_actions: bool,
    /// Whether tier T2 raw input is available (still requires per-call consent).
    pub raw_input: bool,
    /// Whether waits are available.
    pub waits: bool,
    /// Whether the build requires per-call consent for T2 (always true today).
    pub requires_consent: bool,
    /// Why the platform is unavailable (only when `available` is false), or the actionable cause of
    /// a degraded capability (the macOS driver reports a missing Screen Recording grant here while
    /// `available` stays true because the accessibility tree and actions still work).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// One safety tier, as the UI's legend and the docs present it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerTierView {
    /// `t0` | `t1` | `t2`.
    pub tier: String,
    /// A short label (`read-only`, `semantic actions`, `raw input`).
    pub label: String,
    /// The operations that belong to the tier.
    pub actions: Vec<String>,
    /// Whether this tier needs explicit consent.
    pub requires_consent: bool,
}

/// The safety policy the engine enforces, published so the UI can explain a refusal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerSafetyView {
    /// The tiers in order.
    pub tiers: Vec<ComputerTierView>,
    /// The bounded password-manager executable list.
    pub password_managers: Vec<String>,
    /// The system shortcuts that are always refused.
    pub blocked_shortcuts: Vec<String>,
    /// Whether the engine has recorded any T2 consent in this process (it is per call, so this is
    /// the UI's own gate state; the engine always re-checks the body).
    pub consent_per_call: bool,
}

/// `GET /v1/computer/status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerStatusResponse {
    /// The driver capabilities.
    pub capabilities: ComputerCapabilitiesView,
    /// The safety policy.
    pub safety: ComputerSafetyView,
    /// How many audit entries the bounded in-memory/log view currently has.
    pub audit_entries: u32,
    /// The audit log file name inside the data directory.
    pub audit_log: String,
}

// ── apps / windows ──────────────────────────────────────────────────────────────────────────

/// A screen rectangle in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerBounds {
    /// Left edge.
    pub x: i32,
    /// Top edge.
    pub y: i32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

/// One top-level window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerWindowView {
    /// The window identifier (Win32 `HWND` value on Windows).
    pub window_id: i64,
    /// The owning process id.
    pub pid: u32,
    /// The executable file name.
    pub process_name: String,
    /// The window title.
    pub title: String,
    /// The Win32 window class.
    pub class_name: String,
    /// The window rectangle.
    pub bounds: ComputerBounds,
    /// Whether the window is visible.
    pub visible: bool,
    /// Whether the process is elevated (or could not be queried).
    pub elevated: bool,
    /// Whether the process could be opened for query.
    pub accessible: bool,
    /// Whether the process is on the bounded password-manager list.
    pub password_manager: bool,
}

/// `GET /v1/computer/windows`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerWindowsResponse {
    /// The windows, in the driver's enumeration order.
    pub windows: Vec<ComputerWindowView>,
    /// True when the driver's own cap cut the list.
    pub truncated: bool,
}

/// One application (a process with at least one window).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerAppView {
    /// The process id.
    pub pid: u32,
    /// The executable file name.
    pub name: String,
    /// The number of top-level windows.
    pub window_count: u32,
    /// Whether the process is elevated (or could not be queried).
    pub elevated: bool,
    /// Whether the process is on the bounded password-manager list.
    pub password_manager: bool,
}

/// `GET /v1/computer/apps`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerAppsResponse {
    /// The applications.
    pub apps: Vec<ComputerAppView>,
}

// ── tree ───────────────────────────────────────────────────────────────────────────────────

/// `POST /v1/computer/tree` request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerTreeQuery {
    /// The target window id.
    pub window: i64,
    /// The maximum depth (the engine clamps it to the driver cap).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_depth: Option<u32>,
    /// The maximum node count (the engine clamps it to the driver cap).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_nodes: Option<u32>,
}

/// One accessibility-tree node with a snapshot-scoped element id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerNodeView {
    /// The element id, stable within its snapshot (`0`, `0.2`, `0.2.1`, …).
    pub id: String,
    /// The UI Automation role (`button`, `edit`, `text`, …).
    pub role: String,
    /// The accessible name.
    pub name: String,
    /// The current value, when the element exposes one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// Whether the element is enabled.
    pub enabled: bool,
    /// Whether the element is off-screen.
    pub offscreen: bool,
    /// The actions this element advertises (`invoke`, `set_value`, …).
    pub patterns: Vec<String>,
    /// The element rectangle, when it has a visible area.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<ComputerBounds>,
    /// The child nodes.
    pub children: Vec<ComputerNodeView>,
}

/// `POST /v1/computer/tree` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerTreeResponse {
    /// The snapshot id; an action must name it.
    pub snapshot: String,
    /// The window the snapshot was taken from.
    pub window: ComputerWindowView,
    /// The root node (the window element).
    pub root: ComputerNodeView,
    /// The number of nodes retained.
    pub node_count: u32,
    /// Whether the node budget cut the tree.
    pub truncated: bool,
    /// Whether the depth budget cut the tree.
    pub depth_truncated: bool,
}

// ── screenshot ─────────────────────────────────────────────────────────────────────────────

/// `GET /v1/computer/screenshot` query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerScreenshotQuery {
    /// The target window id.
    pub window: i64,
}

/// `GET /v1/computer/screenshot` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerScreenshotResponse {
    /// The window captured.
    pub window: i64,
    /// The image width in pixels.
    pub width: u32,
    /// The image height in pixels.
    pub height: u32,
    /// SHA-256 of the PNG bytes (lower-case hex).
    pub sha256: String,
    /// The captured window rectangle.
    pub bounds: ComputerBounds,
    /// The PNG bytes, base64-encoded. The UI renders this as a data URL; the digest above is the
    /// evidence identity.
    pub png_base64: String,
}

// ── actions ────────────────────────────────────────────────────────────────────────────────

/// The semantic (T1) action to run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerActionKind {
    /// Invoke (button, menu item, hyperlink).
    Invoke,
    /// Toggle (check box, switch).
    Toggle,
    /// Set the value of an edit/combo.
    SetValue,
    /// Select a list/tree item.
    Select,
    /// Expand.
    Expand,
    /// Collapse.
    Collapse,
    /// Scroll.
    Scroll,
}

/// A UI Automation scroll amount.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerScrollAmountView {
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

/// `POST /v1/computer/action` request: exactly one UI Automation pattern on one element.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerActionRequest {
    /// The target window id.
    pub window: i64,
    /// The snapshot the element id belongs to (stale snapshots are refused).
    pub snapshot: String,
    /// The element id (`0.2.1`).
    pub element: String,
    /// The action.
    pub action: ComputerActionKind,
    /// The value for `set_value`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// The horizontal amount for `scroll`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizontal: Option<ComputerScrollAmountView>,
    /// The vertical amount for `scroll`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical: Option<ComputerScrollAmountView>,
}

/// The evidence a driver returns for one action or input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerOutcomeView {
    /// Whether the platform accepted the call.
    pub sent: bool,
    /// Whether the driver observed the effect (a value/tree change). "The call returned" is never
    /// reported as verified.
    pub effect_verified: bool,
    /// What was observed.
    pub detail: String,
    /// A fresh snapshot id taken after the action, for chaining.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_after: Option<String>,
    /// A screenshot digest taken after the action, when requested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screenshot_sha256: Option<String>,
}

/// The receipt every mutation answers with: what was sent and what was observed, plus the audit id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerReceiptView {
    /// The driver (`winauto` / `fake`).
    pub driver: String,
    /// The safety tier the action belongs to (`t1` / `t2`).
    pub tier: String,
    /// The action verb (`invoke`, `set_value`, `type`, `key`, …).
    pub action: String,
    /// The target window id.
    pub window: i64,
    /// The target element id, when the verb names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element: Option<String>,
    /// The snapshot the action was resolved against.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_before: Option<String>,
    /// The fresh snapshot id after the action.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_after: Option<String>,
    /// A screenshot digest, when one was taken.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screenshot_sha256: Option<String>,
    /// Whether the platform accepted the call.
    pub sent: bool,
    /// Whether the driver observed the effect.
    pub effect_verified: bool,
    /// What was observed.
    pub detail: String,
    /// When the action was recorded (RFC 3339 UTC with milliseconds).
    pub at: String,
    /// The audit-log entry id.
    pub audit_id: String,
}

/// `POST /v1/computer/action` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerActionResponse {
    /// The evidence.
    pub receipt: ComputerReceiptView,
}

/// `POST /v1/computer/type` request (T2; `consent` is required).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerTypeRequest {
    /// The target window id.
    pub window: i64,
    /// The text to type.
    pub text: String,
    /// An element to focus first (from the last snapshot), or the current focus.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element: Option<String>,
    /// Press Enter after the text.
    #[serde(default)]
    pub submit: bool,
    /// The caller's explicit consent for raw input.
    pub consent: bool,
}

/// `POST /v1/computer/type` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerTypeResponse {
    /// The evidence.
    pub receipt: ComputerReceiptView,
}

/// A keyboard modifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerKeyModifier {
    /// Shift.
    Shift,
    /// Control.
    Control,
    /// Alt.
    Alt,
}

/// `POST /v1/computer/key` request (T2; `consent` is required).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerKeyRequest {
    /// The target window id.
    pub window: i64,
    /// Modifiers held for every key.
    #[serde(default)]
    pub modifiers: Vec<ComputerKeyModifier>,
    /// The key names (`enter`, `tab`, `f4`, `a`, …): the bounded vocabulary only.
    pub keys: Vec<String>,
    /// The caller's explicit consent for raw input.
    pub consent: bool,
}

/// `POST /v1/computer/key` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerKeyResponse {
    /// The evidence.
    pub receipt: ComputerReceiptView,
}

/// What a wait polls for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerWaitKind {
    /// Any node whose name or value contains the text.
    Text,
    /// A node whose name contains the text and is enabled.
    Enabled,
    /// The window title contains the text.
    WindowTitle,
}

/// `POST /v1/computer/wait` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerWaitRequest {
    /// The target window id.
    pub window: i64,
    /// What to poll for.
    pub kind: ComputerWaitKind,
    /// The text/title to look for.
    pub text: String,
    /// The timeout in milliseconds (defaulted and capped by the engine).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

/// `POST /v1/computer/wait` response. A timeout is a result (`matched:false`), not an error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerWaitResponse {
    /// Whether the condition became true before the timeout.
    pub matched: bool,
    /// How long the poll took.
    pub waited_ms: u64,
    /// A fresh snapshot id (the matched observation, or the final one at timeout).
    pub snapshot: String,
    /// The number of nodes in that snapshot.
    pub node_count: u32,
}

// ── audit ──────────────────────────────────────────────────────────────────────────────────

/// `GET /v1/computer/audit` query.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerAuditQuery {
    /// Only entries for this window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<i64>,
    /// Page size (the engine defaults and caps it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// Page offset from the newest entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<u32>,
}

/// One append-only action-log entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerAuditEntryView {
    /// The entry id.
    pub audit_id: String,
    /// When the action was recorded (RFC 3339 UTC with milliseconds).
    pub at: String,
    /// The safety tier.
    pub tier: String,
    /// The action verb.
    pub action: String,
    /// The target window id.
    pub window: i64,
    /// The target element id, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element: Option<String>,
    /// Whether the platform accepted the call.
    pub sent: bool,
    /// Whether the driver observed the effect.
    pub effect_verified: bool,
    /// What was observed.
    pub detail: String,
}

/// `GET /v1/computer/audit` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputerAuditResponse {
    /// The page of entries, newest first.
    pub entries: Vec<ComputerAuditEntryView>,
    /// Total retained entries matching the filter.
    pub total: u32,
    /// The number of entries retained by the file reader (a bound, not a promise of history).
    pub retained: u32,
    /// True when the page cut the matching entries.
    pub truncated: bool,
}
