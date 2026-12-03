//! The typed-unsupported driver for every platform this build does not implement (today: macOS and
//! Linux). It never fakes success: status says `available: false` with the platform and the reason,
//! and every operation returns [`Error::Unsupported`]. The UI renders that state as unavailable;
//! the MCP tools return the same typed reason.

use crate::{
    ActionRequest, AppInfo, Capabilities, Driver, Error, KeyRequest, Screenshot, Snapshot,
    SnapshotLimits, TextRequest, WaitOutcome, WaitRequest, WindowInfo,
};

/// A driver that reports the honest unsupported state.
#[derive(Debug, Clone)]
pub struct UnsupportedDriver {
    reason: String,
}

impl UnsupportedDriver {
    /// Build the driver with the reason the status route reports.
    #[must_use]
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
        }
    }

    fn error(&self) -> Error {
        let platform = std::env::consts::OS.to_string();
        Error::Unsupported {
            platform,
            reason: self.reason.clone(),
        }
    }
}

impl Driver for UnsupportedDriver {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            platform: std::env::consts::OS.to_string(),
            driver: "unsupported".to_string(),
            available: false,
            tree: false,
            screenshot: false,
            semantic_actions: false,
            raw_input: false,
            waits: false,
            requires_consent: true,
            reason: Some(self.reason.clone()),
        }
    }

    fn list_windows(&self) -> Result<Vec<WindowInfo>, Error> {
        Err(self.error())
    }

    fn list_apps(&self) -> Result<Vec<AppInfo>, Error> {
        Err(self.error())
    }

    fn snapshot(&self, _window: i64, _limits: SnapshotLimits) -> Result<Snapshot, Error> {
        Err(self.error())
    }

    fn screenshot(&self, _window: i64) -> Result<Screenshot, Error> {
        Err(self.error())
    }

    fn action(&self, _request: &ActionRequest) -> Result<crate::Outcome, Error> {
        Err(self.error())
    }

    fn type_text(&self, _request: &TextRequest) -> Result<crate::Outcome, Error> {
        Err(self.error())
    }

    fn press_keys(&self, _request: &KeyRequest) -> Result<crate::Outcome, Error> {
        Err(self.error())
    }

    fn wait(&self, _request: &WaitRequest) -> Result<WaitOutcome, Error> {
        Err(self.error())
    }
}

#[cfg(test)]
mod tests {
    use super::UnsupportedDriver;
    use crate::Driver;

    #[test]
    fn the_unsupported_driver_is_honest_on_every_operation() {
        let driver = UnsupportedDriver::new("not implemented on this platform");
        let capabilities = driver.capabilities();
        assert!(!capabilities.available);
        assert!(!capabilities.tree);
        assert!(!capabilities.screenshot);
        assert!(capabilities.reason.is_some());
        assert_eq!(
            driver.list_windows().expect_err("unsupported").code(),
            "computer_unavailable"
        );
        assert!(
            driver
                .screenshot(1)
                .expect_err("unsupported")
                .to_string()
                .contains("unavailable")
        );
    }
}
