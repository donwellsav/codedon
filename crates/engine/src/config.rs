//! Engine limits and the resolved serve configuration.
//!
//! Every number here is a decision from `docs/research/step-3-engine-stack.md` §6.5, and each one is
//! enforced in exactly one place so the step-3 tests and later steps cannot disagree with the docs:
//!
//! | limit | value | where |
//! | --- | --- | --- |
//! | request body | 16 MiB | [`crate::http::build_router`] (`RequestBodyLimitLayer`) |
//! | request body deadline | 30 s total, not idle | [`crate::http::build_router`] (`RequestBodyDeadlineLayer`) |
//! | graceful shutdown deadline | 3 s | [`crate::serve`] |
//! | log file | 16 MiB × 5 files | [`crate::logging`] |
//! | token | 32 random bytes hex | [`crate::token`] |
//! | loopback bind | `127.0.0.1:0` | [`crate::serve`] |
//!
//! The two `CODEDON_TEST_*` overrides below exist only for the real-binary integration gate (a
//! 30-second body deadline cannot be exercised in a fast test) and are honoured **only** when
//! `CODEDON_TEST_HOOKS=1` switches the test-only routes on. A production launch never sets them.

use std::env;
use std::path::Path;
use std::time::Duration;

use codedon_model::AbsolutePath;

use crate::data_dir;
use crate::error::StartupError;

/// The request-body cap: 16 MiB (§2.3, research E4).
pub const BODY_LIMIT_BYTES: usize = 16 * 1024 * 1024;
/// The per-route cap for `PUT /v1/files/write`: 4 MiB, which is 4× the 1 MiB content cap so JSON
/// escaping (control characters can inflate 6×) cannot push a legal write over the body limit
/// (research §11.5).
pub const WRITE_BODY_LIMIT_BYTES: usize = 4 * 1024 * 1024;
/// The per-route cap for `PUT /v1/documents/save`: 96 MiB.
///
/// A T2 document may be 64 MiB of bytes; as JSON text its decoded form is at most ~64 MiB plus
/// escaping overhead, and the document crate refuses anything above its own 64 MiB cap before the
/// write. The route limit exists so the *extractor* never buffers an unbounded body (research E61;
/// the default 16 MiB limit would refuse a legal 20 MiB save).
pub const DOCUMENT_BODY_LIMIT_BYTES: usize = 96 * 1024 * 1024;
/// The total request-body deadline: 30 s, not an idle timeout (research E4).
pub const BODY_DEADLINE: Duration = Duration::from_secs(30);
/// How long shutdown may take before connections are aborted (research §4.4 step 7).
pub const SHUTDOWN_DEADLINE: Duration = Duration::from_secs(3);
/// How long the supervised-task drain may take before the process exits anyway.
pub const DRAIN_DEADLINE: Duration = Duration::from_secs(3);
/// One log file's cap: 16 MiB.
pub const LOG_MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
/// How many log files are kept (`engine.log` + `.1` … `.4`).
pub const LOG_MAX_FILES: usize = 5;
/// `codedond stop` waits this long for the engine to release the data dir before reporting failure.
pub const STOP_WAIT: Duration = Duration::from_secs(10);
/// The poll interval while waiting for a stopping engine.
pub const STOP_POLL: Duration = Duration::from_millis(100);

/// The environment variable that enables the test-only routes **and** the test-only limit overrides.
pub const TEST_HOOKS_ENV: &str = "CODEDON_TEST_HOOKS";
/// Test-only body-deadline override (milliseconds); honoured only with [`TEST_HOOKS_ENV`].
pub const TEST_BODY_DEADLINE_ENV: &str = "CODEDON_TEST_BODY_DEADLINE_MS";

/// The resolved configuration of one `codedond serve` run.
#[derive(Debug, Clone)]
pub struct ServeConfig {
    /// The data directory to own (`AbsolutePath`, validated).
    pub data_dir: AbsolutePath,
    /// Mirror logs to stderr even when it is not a terminal.
    pub verbose: bool,
    /// Register the test-only routes and honour the test-only limit overrides.
    pub test_hooks: bool,
    /// Request-body cap in bytes.
    pub body_limit_bytes: usize,
    /// Total request-body deadline.
    pub body_deadline: Duration,
    /// Bound on the graceful-shutdown phase.
    pub shutdown_deadline: Duration,
}

impl ServeConfig {
    /// Resolve the data directory and the limits from the arguments and the environment.
    pub fn resolve(data_dir_override: Option<&Path>, verbose: bool) -> Result<Self, StartupError> {
        let data_dir = data_dir::resolve(data_dir_override)?;
        Self::from_data_dir(data_dir, verbose)
    }

    /// Build a configuration for an already-resolved data directory.
    pub fn from_data_dir(data_dir: AbsolutePath, verbose: bool) -> Result<Self, StartupError> {
        let test_hooks = test_hooks_enabled();
        let body_deadline = if test_hooks {
            test_body_deadline().unwrap_or(BODY_DEADLINE)
        } else {
            BODY_DEADLINE
        };
        Ok(Self {
            data_dir,
            verbose,
            test_hooks,
            body_limit_bytes: BODY_LIMIT_BYTES,
            body_deadline,
            shutdown_deadline: SHUTDOWN_DEADLINE,
        })
    }
}

/// True when the test-only routes should exist in this process.
#[must_use]
pub fn test_hooks_enabled() -> bool {
    matches!(
        env::var(TEST_HOOKS_ENV).as_deref(),
        Ok("1" | "true" | "yes")
    )
}

fn test_body_deadline() -> Option<Duration> {
    let raw = env::var(TEST_BODY_DEADLINE_ENV).ok()?;
    let millis = raw.parse::<u64>().ok()?;
    Some(Duration::from_millis(millis.max(1)))
}

#[cfg(test)]
mod tests {
    use super::{BODY_DEADLINE, BODY_LIMIT_BYTES, LOG_MAX_FILES, ServeConfig, test_hooks_enabled};
    use codedon_model::AbsolutePath;

    fn data_dir() -> AbsolutePath {
        let temp = tempfile::TempDir::new().expect("temp dir");
        AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("absolute path")
    }

    #[test]
    fn defaults_are_the_researched_numbers() {
        let config = ServeConfig::from_data_dir(data_dir(), false).expect("config");
        assert_eq!(config.body_limit_bytes, 16 * 1024 * 1024);
        assert_eq!(config.body_limit_bytes, BODY_LIMIT_BYTES);
        assert_eq!(config.body_deadline, BODY_DEADLINE);
        assert_eq!(config.shutdown_deadline, std::time::Duration::from_secs(3));
        assert_eq!(LOG_MAX_FILES, 5);
        assert!(!config.verbose);
    }

    #[test]
    fn test_hooks_are_off_unless_the_environment_says_otherwise() {
        // Safe: no other test in this crate mutates this variable, and the test itself only reads.
        if std::env::var(super::TEST_HOOKS_ENV).is_err() {
            assert!(!test_hooks_enabled());
        }
    }
}
