//! Data-directory resolution — the same rules the engine uses (`crates/engine/src/data_dir.rs`).
//!
//! The shell resolves the directory **once**, passes it to the spawned engine as `--data-dir`, and
//! reads `engine.json` from it. Two rules make the pair unambiguous:
//!
//! 1. the shell never relies on the engine's own default: it always passes `--data-dir`, so the
//!    engine and the shell cannot disagree about which database they mean;
//! 2. the order is still identical to the engine's (explicit → `CODEDON_DATA_DIR` → platform
//!    default) so a user who runs `codedond status` by hand sees the same engine the window sees.
//!
//! A relative path is refused: the shell's working directory is not stable across launches, and a
//! relative data dir would silently create two engines with two databases (the same reason the
//! engine refuses one).

use std::env;
use std::path::PathBuf;

/// The environment variable that overrides the data directory (the engine's own name).
pub const OVERRIDE_ENV: &str = "CODEDON_DATA_DIR";

/// The application directory name inside the platform's per-user data location.
pub const APP_DIR_NAME: &str = "codedon";

/// Why the data directory could not be resolved.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DataDirError {
    /// The path is relative or empty.
    #[error("the codedon data directory must be an absolute path, found {path:?}")]
    NotAbsolute {
        /// The offending path, as given.
        path: String,
    },
    /// No platform directory could be found.
    #[error("cannot determine the codedon data directory: {reason}")]
    Unresolved {
        /// What was missing.
        reason: String,
    },
}

/// Resolve the data directory: explicit argument, then `CODEDON_DATA_DIR`, then the platform
/// default.
pub fn resolve(explicit: Option<PathBuf>) -> Result<PathBuf, DataDirError> {
    resolve_with(explicit, &|name| env::var_os(name))
}

/// Resolve with an injectable environment reader (the tests use this instead of mutating the
/// process environment, which is unsafe under parallel tests).
pub fn resolve_with(
    explicit: Option<PathBuf>,
    env_lookup: &dyn Fn(&str) -> Option<std::ffi::OsString>,
) -> Result<PathBuf, DataDirError> {
    let candidate = if let Some(path) = explicit {
        path
    } else if let Some(value) = env_lookup(OVERRIDE_ENV) {
        PathBuf::from(value)
    } else {
        platform_default(env_lookup)?
    };
    if !candidate.is_absolute() {
        return Err(DataDirError::NotAbsolute {
            path: candidate.to_string_lossy().to_string(),
        });
    }
    Ok(candidate)
}

fn platform_default(
    env_lookup: &dyn Fn(&str) -> Option<std::ffi::OsString>,
) -> Result<PathBuf, DataDirError> {
    #[cfg(target_os = "windows")]
    {
        let base = require_env(env_lookup, "LOCALAPPDATA")?;
        Ok(PathBuf::from(base).join(APP_DIR_NAME))
    }
    #[cfg(target_os = "macos")]
    {
        let home = require_env(env_lookup, "HOME")?;
        Ok(PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join(APP_DIR_NAME))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Some(base) = env_lookup("XDG_DATA_HOME") {
            return Ok(PathBuf::from(base).join(APP_DIR_NAME));
        }
        let home = require_env(env_lookup, "HOME")?;
        Ok(PathBuf::from(home)
            .join(".local")
            .join("share")
            .join(APP_DIR_NAME))
    }
}

fn require_env(
    env_lookup: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    name: &str,
) -> Result<std::ffi::OsString, DataDirError> {
    env_lookup(name).ok_or_else(|| DataDirError::Unresolved {
        reason: format!("{name} is not set"),
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::ffi::OsString;
    use std::path::PathBuf;

    use super::{DataDirError, OVERRIDE_ENV, resolve_with};

    type EnvLookup = Box<dyn Fn(&str) -> Option<OsString>>;

    fn env(pairs: &[(&str, &str)]) -> EnvLookup {
        let map: BTreeMap<String, String> = pairs
            .iter()
            .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
            .collect();
        Box::new(move |name| map.get(name).map(|value| OsString::from(value.clone())))
    }

    /// A path that is absolute on the host running the tests (Windows needs a drive prefix).
    fn absolute(name: &str) -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(format!(r"C:\{name}"))
        } else {
            PathBuf::from(format!("/{name}"))
        }
    }

    #[test]
    fn the_explicit_argument_wins_over_the_environment() {
        let lookup = env(&[(
            OVERRIDE_ENV,
            if cfg!(windows) {
                r"C:\from\env"
            } else {
                "/from/env"
            },
        )]);
        let resolved = resolve_with(Some(absolute("from/argument")), &lookup).expect("resolve");
        assert_eq!(resolved, absolute("from/argument"));
    }

    #[test]
    fn the_environment_wins_over_the_platform_default() {
        let lookup = env(&[
            (
                OVERRIDE_ENV,
                if cfg!(windows) {
                    r"C:\from\env"
                } else {
                    "/from/env"
                },
            ),
            (
                "LOCALAPPDATA",
                if cfg!(windows) {
                    r"C:\from\platform"
                } else {
                    "/from/platform"
                },
            ),
            (
                "HOME",
                if cfg!(windows) {
                    r"C:\home\dev"
                } else {
                    "/home/dev"
                },
            ),
            ("XDG_DATA_HOME", "xdg"),
        ]);
        let resolved = resolve_with(None, &lookup).expect("resolve");
        assert_eq!(resolved, absolute("from/env"));
    }

    #[test]
    fn a_relative_override_is_refused() {
        let lookup = env(&[(OVERRIDE_ENV, "relative/data")]);
        let error = resolve_with(None, &lookup).expect_err("relative must be refused");
        assert!(matches!(error, DataDirError::NotAbsolute { .. }));
    }

    #[test]
    fn a_missing_platform_directory_is_a_named_failure() {
        let lookup = env(&[]);
        let error = resolve_with(None, &lookup).expect_err("no base directory");
        assert!(matches!(error, DataDirError::Unresolved { .. }));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn the_windows_default_is_localappdata_codedon() {
        let lookup = env(&[("LOCALAPPDATA", r"C:\Users\dev\AppData\Local")]);
        let resolved = resolve_with(None, &lookup).expect("resolve");
        assert_eq!(
            resolved,
            PathBuf::from(r"C:\Users\dev\AppData\Local").join("codedon")
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_macos_default_is_application_support() {
        let lookup = env(&[("HOME", "/Users/dev")]);
        let resolved = resolve_with(None, &lookup).expect("resolve");
        assert_eq!(
            resolved,
            PathBuf::from("/Users/dev/Library/Application Support/codedon")
        );
    }
}
