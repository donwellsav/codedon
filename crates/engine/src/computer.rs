//! The engine's computer-use composition root: one driver instance, the safety policy the routes
//! re-check, and the append-only action log.
//!
//! The driver (`codedon-computer`) owns the platform calls; this module owns everything the product
//! promises around them:
//!
//! * **the action log** — `<data>/computer-audit.jsonl`, one `ComputerAuditEntryView` per line,
//!   appended on every T1/T2 mutation and never rewritten. The file is durable (survives a restart)
//!   and the in-memory mirror is bounded (newest 500 entries) so `GET /v1/computer/audit` is a
//!   bounded read, not an unbounded scan of an ever-growing file. `retained`/`truncated` make that
//!   bound explicit.
//! * **the engine-side safety re-check** — the routes validate the target (password manager,
//!   elevated, inaccessible), the per-call T2 consent, the closed key vocabulary and the system
//!   shortcuts *before* the driver is asked. The driver repeats the checks (defence in depth); a
//!   router bug must not be able to bypass the policy.
//! * **the typed error mapping** — a driver refusal becomes the one wire envelope with a
//!   `details.refusal` field, so an agent can distinguish `password_manager` from `elevated`
//!   without parsing prose. It never retries a refusal.

use std::collections::BTreeMap;
use std::collections::VecDeque;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use codedon_api::{
    ComputerActionKind, ComputerAuditEntryView, ComputerAuditQuery, ComputerAuditResponse,
    ComputerBounds, ComputerCapabilitiesView, ComputerSafetyView, ComputerScrollAmountView,
    ComputerStatusResponse, ComputerTierView,
};
use codedon_computer::{
    Action, Bounds, Capabilities, Driver, Error as DriverError, Outcome, ScrollAmount, Tier,
    WindowInfo,
};
use codedon_model::Timestamp;

use crate::http::error::{error_response, error_response_details};
use axum::response::Response;
use codedon_api::ErrorCode;

/// The audit log file name inside the engine's data directory.
pub const AUDIT_FILE: &str = "computer-audit.jsonl";
/// How many audit entries the in-memory mirror keeps.
pub const AUDIT_RETAINED: usize = 500;
/// The default `GET /v1/computer/audit` page size.
pub const AUDIT_DEFAULT_LIMIT: u32 = 50;
/// The maximum `GET /v1/computer/audit` page size.
pub const AUDIT_MAX_LIMIT: u32 = 200;

/// The engine-side computer-use runtime.
pub struct ComputerService {
    driver: Arc<dyn Driver>,
    audit: Mutex<AuditLog>,
    log_path: PathBuf,
    sequence: AtomicU64,
}

impl std::fmt::Debug for ComputerService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ComputerService")
            .field("driver", &self.driver.capabilities().driver)
            .field("audit_entries", &self.audit_count())
            .finish()
    }
}

struct AuditLog {
    entries: VecDeque<ComputerAuditEntryView>,
}

impl AuditLog {
    fn load(path: &PathBuf) -> Self {
        let mut entries = VecDeque::new();
        if let Ok(text) = std::fs::read_to_string(path) {
            // A malformed line is skipped (never a panic): the log is an audit trail, and a
            // truncated final line after a crash must not break the engine.
            for line in text
                .lines()
                .rev()
                .take(AUDIT_RETAINED)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
            {
                if let Ok(entry) = serde_json::from_str::<ComputerAuditEntryView>(line) {
                    entries.push_back(entry);
                }
            }
        }
        while entries.len() > AUDIT_RETAINED {
            entries.pop_front();
        }
        Self { entries }
    }
}

impl ComputerService {
    /// Build the runtime from the environment-selected driver and load the bounded audit mirror.
    #[must_use]
    pub fn start(data_dir: &codedon_model::AbsolutePath) -> Self {
        let log_path = data_dir
            .join_component(AUDIT_FILE)
            .map(|path| PathBuf::from(path.as_str()))
            .unwrap_or_else(|_| PathBuf::from(AUDIT_FILE));
        let audit = AuditLog::load(&log_path);
        Self {
            driver: codedon_computer::driver(),
            audit: Mutex::new(audit),
            log_path,
            sequence: AtomicU64::new(0),
        }
    }

    /// Build with an explicit driver (tests and the fake-driver gate).
    #[must_use]
    pub fn with_driver(data_dir: &codedon_model::AbsolutePath, driver: Arc<dyn Driver>) -> Self {
        let mut service = Self::start(data_dir);
        service.driver = driver;
        service
    }

    /// The active driver.
    #[must_use]
    pub fn driver(&self) -> &Arc<dyn Driver> {
        &self.driver
    }

    /// The driver capabilities, projected onto the wire.
    #[must_use]
    pub fn capabilities_view(&self) -> ComputerCapabilitiesView {
        capabilities_view(self.driver.capabilities())
    }

    /// The safety policy, projected onto the wire.
    #[must_use]
    pub fn safety_view(&self) -> ComputerSafetyView {
        safety_view()
    }

    /// `GET /v1/computer/status`.
    #[must_use]
    pub fn status(&self) -> ComputerStatusResponse {
        ComputerStatusResponse {
            capabilities: self.capabilities_view(),
            safety: self.safety_view(),
            audit_entries: self.audit_count(),
            audit_log: AUDIT_FILE.to_string(),
        }
    }

    /// How many audit entries the bounded mirror holds.
    #[must_use]
    pub fn audit_count(&self) -> u32 {
        self.audit
            .lock()
            .map(|audit| u32::try_from(audit.entries.len()).unwrap_or(u32::MAX))
            .unwrap_or(0)
    }

    /// Find one listed window, refusing a target the policy does not allow.
    pub fn find_window(&self, window: i64) -> Result<WindowInfo, Response> {
        let windows = self.driver.list_windows().map_err(driver_error)?;
        let info = windows
            .into_iter()
            .find(|candidate| candidate.window_id == window)
            .ok_or_else(|| {
                error_response(
                    ErrorCode::ComputerWindowNotFound,
                    format!("no top-level window with id {window}"),
                )
            })?;
        codedon_computer::safety::check_target(&info).map_err(driver_error)?;
        Ok(info)
    }

    /// Append one mutation's audit entry and answer the receipt fields the route needs.
    pub fn record(
        &self,
        tier: Tier,
        action: &str,
        window: i64,
        element: Option<String>,
        _snapshot_before: Option<String>,
        outcome: &Outcome,
    ) -> (String, String) {
        let sequence = self
            .sequence
            .fetch_add(1, Ordering::SeqCst)
            .saturating_add(1);
        let at = now_rfc3339();
        let audit_id = format!(
            "audit-{}-{sequence:06}",
            at.chars()
                .filter(|character| character.is_ascii_digit())
                .collect::<String>()
        );
        let entry = ComputerAuditEntryView {
            audit_id: audit_id.clone(),
            at: at.clone(),
            tier: tier.as_str().to_string(),
            action: action.to_string(),
            window,
            element,
            sent: outcome.sent,
            effect_verified: outcome.effect_verified,
            detail: outcome.detail.clone(),
        };
        if let Ok(mut audit) = self.audit.lock() {
            audit.entries.push_back(entry.clone());
            while audit.entries.len() > AUDIT_RETAINED {
                audit.entries.pop_front();
            }
        }
        self.append(&entry);
        (audit_id, at)
    }

    fn append(&self, entry: &ComputerAuditEntryView) {
        let Ok(line) = serde_json::to_string(entry) else {
            tracing::warn!("computer.audit.serialize_failed");
            return;
        };
        let write = || -> std::io::Result<()> {
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.log_path)?;
            file.write_all(line.as_bytes())?;
            file.write_all(b"\n")
        };
        if let Err(error) = write() {
            // The action already happened; failing the request over a log write would hide that.
            // The in-memory mirror still has the entry and the failure is visible in the log.
            tracing::warn!(error = %error, "computer.audit.append_failed");
        }
    }

    /// `GET /v1/computer/audit` — a bounded page, newest first.
    #[must_use]
    pub fn audit(&self, query: &ComputerAuditQuery) -> ComputerAuditResponse {
        let limit = query
            .limit
            .unwrap_or(AUDIT_DEFAULT_LIMIT)
            .clamp(1, AUDIT_MAX_LIMIT);
        let offset = query.offset.unwrap_or(0);
        let Ok(audit) = self.audit.lock() else {
            return ComputerAuditResponse {
                entries: Vec::new(),
                total: 0,
                retained: 0,
                truncated: false,
            };
        };
        let matching: Vec<&ComputerAuditEntryView> = audit
            .entries
            .iter()
            .rev()
            .filter(|entry| query.window.is_none_or(|window| entry.window == window))
            .collect();
        let total = u32::try_from(matching.len()).unwrap_or(u32::MAX);
        let start = usize::try_from(offset).unwrap_or(0).min(matching.len());
        let page: Vec<ComputerAuditEntryView> = matching
            .into_iter()
            .skip(start)
            .take(usize::try_from(limit).unwrap_or(50))
            .cloned()
            .collect();
        ComputerAuditResponse {
            truncated: u32::try_from(start.saturating_add(page.len())).unwrap_or(u32::MAX) < total,
            entries: page,
            total,
            retained: u32::try_from(audit.entries.len()).unwrap_or(u32::MAX),
        }
    }
}

/// Project driver capabilities onto the wire type.
#[must_use]
pub fn capabilities_view(capabilities: Capabilities) -> ComputerCapabilitiesView {
    ComputerCapabilitiesView {
        platform: capabilities.platform,
        driver: capabilities.driver,
        available: capabilities.available,
        tree: capabilities.tree,
        screenshot: capabilities.screenshot,
        semantic_actions: capabilities.semantic_actions,
        raw_input: capabilities.raw_input,
        waits: capabilities.waits,
        requires_consent: capabilities.requires_consent,
        reason: capabilities.reason,
    }
}

/// Project the safety policy onto the wire type.
#[must_use]
pub fn safety_view() -> ComputerSafetyView {
    let password_managers = codedon_computer::safety::PASSWORD_MANAGER_NAMES
        .iter()
        .map(|name| (*name).to_string())
        .collect();
    ComputerSafetyView {
        tiers: vec![
            ComputerTierView {
                tier: Tier::ReadOnly.as_str().to_string(),
                label: "read-only".to_string(),
                actions: [
                    "status",
                    "apps",
                    "windows",
                    "tree",
                    "screenshot",
                    "wait",
                    "audit",
                ]
                .iter()
                .map(|action| (*action).to_string())
                .collect(),
                requires_consent: false,
            },
            ComputerTierView {
                tier: Tier::Semantic.as_str().to_string(),
                label: "semantic actions".to_string(),
                actions: [
                    "invoke",
                    "toggle",
                    "set_value",
                    "select",
                    "expand",
                    "collapse",
                    "scroll",
                ]
                .iter()
                .map(|action| (*action).to_string())
                .collect(),
                requires_consent: false,
            },
            ComputerTierView {
                tier: Tier::RawInput.as_str().to_string(),
                label: "raw input".to_string(),
                actions: ["type", "key"]
                    .iter()
                    .map(|action| (*action).to_string())
                    .collect(),
                requires_consent: true,
            },
        ],
        password_managers,
        blocked_shortcuts: [
            "alt+f4",
            "alt+tab",
            "alt+shift+tab",
            "alt+escape",
            "alt+space",
            "ctrl+escape",
            "ctrl+shift+escape",
            "ctrl+alt+delete",
        ]
        .iter()
        .map(|shortcut| (*shortcut).to_string())
        .collect(),
        consent_per_call: true,
    }
}

/// Project a driver bounds value onto the wire type.
#[must_use]
pub fn bounds_view(bounds: Bounds) -> ComputerBounds {
    ComputerBounds {
        x: bounds.x,
        y: bounds.y,
        width: bounds.width,
        height: bounds.height,
    }
}

/// Map a semantic action kind plus its parameters into the driver action, refusing a semantically
/// wrong body instead of silently ignoring an extra field.
pub fn action_from_wire(
    kind: ComputerActionKind,
    value: Option<String>,
    horizontal: Option<ComputerScrollAmountView>,
    vertical: Option<ComputerScrollAmountView>,
) -> Result<Action, Response> {
    match kind {
        ComputerActionKind::SetValue => {
            let value =
                value.ok_or_else(|| invalid_action("`set_value` requires a non-empty `value`"))?;
            if value.len() > codedon_computer::MAX_TEXT_BYTES {
                return Err(invalid_action("`value` is above the typed-text cap"));
            }
            Ok(Action::SetValue(value))
        }
        ComputerActionKind::Scroll => {
            let horizontal = horizontal.ok_or_else(|| {
                invalid_action("`scroll` requires `horizontal` (`no_amount` is a valid value)")
            })?;
            let vertical = vertical.ok_or_else(|| {
                invalid_action("`scroll` requires `vertical` (`no_amount` is a valid value)")
            })?;
            Ok(Action::Scroll {
                horizontal: scroll_from_wire(horizontal),
                vertical: scroll_from_wire(vertical),
            })
        }
        other => {
            if value.is_some() || horizontal.is_some() || vertical.is_some() {
                return Err(invalid_action(
                    "only `set_value` accepts `value` and only `scroll` accepts scroll amounts",
                ));
            }
            Ok(match other {
                ComputerActionKind::Invoke => Action::Invoke,
                ComputerActionKind::Toggle => Action::Toggle,
                ComputerActionKind::Select => Action::Select,
                ComputerActionKind::Expand => Action::Expand,
                ComputerActionKind::Collapse => Action::Collapse,
                ComputerActionKind::SetValue | ComputerActionKind::Scroll => unreachable!(),
            })
        }
    }
}

fn scroll_from_wire(amount: ComputerScrollAmountView) -> ScrollAmount {
    match amount {
        ComputerScrollAmountView::NoAmount => ScrollAmount::NoAmount,
        ComputerScrollAmountView::SmallIncrement => ScrollAmount::SmallIncrement,
        ComputerScrollAmountView::LargeIncrement => ScrollAmount::LargeIncrement,
        ComputerScrollAmountView::SmallDecrement => ScrollAmount::SmallDecrement,
        ComputerScrollAmountView::LargeDecrement => ScrollAmount::LargeDecrement,
    }
}

fn invalid_action(message: impl Into<String>) -> Response {
    error_response(ErrorCode::ComputerInvalidAction, message)
}

/// Map one driver failure onto the wire envelope. Refusals carry `details.refusal` so the caller can
/// branch without parsing prose; they are never retried by the engine.
pub fn driver_error(error: DriverError) -> Response {
    let code = match &error {
        DriverError::Unsupported { .. } => ErrorCode::ComputerUnavailable,
        DriverError::WindowNotFound(_) => ErrorCode::ComputerWindowNotFound,
        DriverError::Refused { code, .. } => {
            // The driver's refusal family: password manager, elevated, inaccessible, system
            // shortcut, key vocabulary and read-only values all share the one safe wire code.
            let _ = code;
            ErrorCode::ComputerRefused
        }
        DriverError::ConsentRequired => ErrorCode::ComputerConsentRequired,
        DriverError::StaleSnapshot(_) => ErrorCode::ComputerSnapshotStale,
        DriverError::ElementNotFound(_) => ErrorCode::ComputerElementNotFound,
        DriverError::UnsupportedAction(_) => ErrorCode::ComputerActionUnsupported,
        DriverError::FocusRequired(_) => ErrorCode::ComputerFocusRequired,
        DriverError::Timeout(_) => ErrorCode::ComputerTimeout,
        DriverError::Driver(_) => ErrorCode::ComputerDriverError,
    };
    let mut details: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    if let DriverError::Refused { code, .. } = &error {
        details.insert("refusal".to_string(), serde_json::json!(code));
    }
    if let DriverError::Unsupported { platform, .. } = &error {
        details.insert("platform".to_string(), serde_json::json!(platform));
    }
    if let DriverError::Timeout(millis) = &error {
        details.insert("timeout_ms".to_string(), serde_json::json!(millis));
    }
    if let DriverError::FocusRequired(window) = &error {
        details.insert("window".to_string(), serde_json::json!(window));
    }
    if let DriverError::UnsupportedAction(pattern) = &error {
        details.insert("pattern".to_string(), serde_json::json!(pattern));
    }
    if details.is_empty() {
        return error_response(code, error.to_string());
    }
    error_response_details(code, error.to_string(), details)
}

fn now_rfc3339() -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0);
    Timestamp::from_unix_millis(millis)
        .unwrap_or(Timestamp::EPOCH)
        .format()
}

#[cfg(test)]
mod tests {
    use super::{AUDIT_RETAINED, ComputerService, action_from_wire, driver_error};
    use codedon_api::{
        ComputerActionKind, ComputerAuditQuery, ComputerScrollAmountView, ErrorCode,
    };
    use codedon_computer::{Action, FakeDriver};
    use std::sync::Arc;

    fn service() -> (ComputerService, codedon_model::AbsolutePath) {
        let raw = std::env::temp_dir()
            .join("codedon-computer-service-tests")
            .display()
            .to_string();
        let dir = codedon_model::AbsolutePath::parse(&raw).expect("temp dir");
        let service = ComputerService::with_driver(&dir, Arc::new(FakeDriver::new()));
        (service, dir)
    }

    #[test]
    fn the_status_projects_the_fake_driver_and_the_policy() {
        let (service, _dir) = service();
        let status = service.status();
        assert_eq!(status.capabilities.driver, "fake");
        assert!(status.capabilities.available);
        assert_eq!(status.safety.tiers.len(), 3);
        assert!(status.safety.consent_per_call);
        assert!(
            status
                .safety
                .password_managers
                .iter()
                .any(|name| name == "keepass")
        );
        assert_eq!(status.audit_log, "computer-audit.jsonl");
    }

    #[test]
    fn the_audit_log_is_bounded_and_newest_first() {
        let (service, _dir) = service();
        let outcome = codedon_computer::Outcome {
            sent: true,
            effect_verified: true,
            detail: "test".to_string(),
            snapshot_after: None,
            screenshot_sha256: None,
            foreground_changed: false,
        };
        for index in 0..(AUDIT_RETAINED + 5) {
            service.record(
                codedon_computer::Tier::Semantic,
                "invoke",
                9001,
                Some(format!("0.{index}")),
                Some("snap-fake-1".to_string()),
                &outcome,
            );
        }
        let page = service.audit(&ComputerAuditQuery {
            window: None,
            limit: Some(10),
            offset: None,
        });
        assert_eq!(page.entries.len(), 10);
        assert_eq!(page.retained as usize, AUDIT_RETAINED);
        assert!(page.truncated);
        assert_eq!(page.entries[0].tier, "t1");
        assert!(page.entries[0].at.ends_with('Z'));
        let filtered = service.audit(&ComputerAuditQuery {
            window: Some(1),
            limit: None,
            offset: None,
        });
        assert_eq!(filtered.total, 0);
    }

    #[test]
    fn semantically_wrong_action_bodies_are_refused() {
        let missing_value = action_from_wire(ComputerActionKind::SetValue, None, None, None)
            .expect_err("set_value needs a value");
        assert_eq!(
            missing_value.status().as_u16(),
            ErrorCode::ComputerInvalidAction.http_status()
        );
        let scroll_without_amounts = action_from_wire(
            ComputerActionKind::Scroll,
            None,
            None,
            Some(ComputerScrollAmountView::NoAmount),
        )
        .expect_err("scroll needs both axes");
        assert_eq!(scroll_without_amounts.status().as_u16(), 422);
        let extra_value = action_from_wire(
            ComputerActionKind::Invoke,
            Some("nope".to_string()),
            None,
            None,
        )
        .expect_err("invoke takes no value");
        assert_eq!(extra_value.status().as_u16(), 422);
        assert_eq!(
            action_from_wire(ComputerActionKind::Invoke, None, None, None).expect("invoke"),
            Action::Invoke
        );
    }

    #[test]
    fn driver_refusals_keep_their_refusal_code_in_details() {
        let response = driver_error(codedon_computer::Error::Refused {
            code: "password_manager",
            reason: "on the list".to_string(),
        });
        assert_eq!(response.status().as_u16(), 403);
        let response = driver_error(codedon_computer::Error::Unsupported {
            platform: "macos".to_string(),
            reason: "not shipped".to_string(),
        });
        assert_eq!(response.status().as_u16(), 501);
    }
}
