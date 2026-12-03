//! Data-directory resolution.
//!
//! One engine owns exactly one data directory (architecture §2.5, research §7.4). Resolution order:
//!
//! 1. an explicit path (`--data-dir`, used by the tests and by an operator);
//! 2. the `CODEDON_DATA_DIR` environment variable;
//! 3. the platform default — Windows `%LOCALAPPDATA%\dev.codedon.desktop\data`, macOS
//!    `~/Library/Application Support/dev.codedon.desktop/data`;
//! 4. (other Unices, for development only) `$XDG_DATA_HOME/dev.codedon.desktop/data` or
//!    `~/.local/share/dev.codedon.desktop/data`.
//!
//! Phase B7 moved this from `%LOCALAPPDATA%\codedon` (which was also the NSIS install directory) to
//! Tauri's identifier-named `app_local_data_dir()` root plus a `data/` child. The shell always passes
//! `--data-dir` explicitly; this default exists so `codedond status` run by hand sees the same
//! database the window sees.
//!
//! The path is validated with [`codedon_model::AbsolutePath`] — the same path algebra the API
//! uses — so a data dir that Win32 cannot address unambiguously is refused here rather than
//! producing surprising directory names later. A relative override is a hard error: the engine's
//! working directory is not stable across launches (the Tauri shell spawns it), so a relative data
//! dir would silently create two engines with two databases.

use std::env;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use codedon_model::{AbsolutePath, PathError};

/// The environment variable that overrides the data directory.
pub const OVERRIDE_ENV: &str = "CODEDON_DATA_DIR";

/// The application directory name inside the platform's per-user data location: the Tauri bundle
/// identifier (phase B7). The engine's own files live in the `data/` child of this root.
pub const APP_DIR_NAME: &str = "dev.codedon.desktop";

/// The engine data directory inside the mutable root (B7 layout).
pub const DATA_DIR_NAME: &str = "data";

/// Where a resolved data directory came from (reported by `doctor`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataDirSource {
    /// The `--data-dir` argument.
    Argument,
    /// The `CODEDON_DATA_DIR` environment variable.
    Environment,
    /// The platform default (`%LOCALAPPDATA%`, `~/Library/Application Support`).
    PlatformDefault,
}

impl DataDirSource {
    /// The human label used by `doctor` and the step-3 evidence.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Argument => "--data-dir",
            Self::Environment => "CODEDON_DATA_DIR",
            Self::PlatformDefault => "platform default",
        }
    }
}

/// Why a data directory could not be resolved or created.
#[derive(Debug, thiserror::Error)]
pub enum DataDirError {
    /// The path is relative (or empty).
    #[error("the codedon data directory must be an absolute path, found {path:?}")]
    NotAbsolute {
        /// The offending path, as given.
        path: String,
    },
    /// The path is absolute but not representable by the path algebra (NUL, reserved name, …).
    #[error("the codedon data directory {path:?} is not a valid path: {source}")]
    Invalid {
        /// The offending path, as given.
        path: String,
        /// The path-algebra error.
        source: PathError,
    },
    /// No platform directory could be found and no override was given.
    #[error("cannot determine the codedon data directory: {reason}")]
    Unresolved {
        /// What was missing (e.g. `LOCALAPPDATA` is not set).
        reason: String,
    },
    /// The directory exists but could not be created or checked.
    #[error("cannot create the data directory {path}: {source}")]
    Create {
        /// The directory path.
        path: String,
        /// The OS error.
        source: io::Error,
    },
}

/// Resolve the data directory: explicit argument, then `CODEDON_DATA_DIR`, then the platform
/// default.
pub fn resolve(explicit: Option<&Path>) -> Result<AbsolutePath, DataDirError> {
    if let Some(path) = explicit {
        return validate(path.to_path_buf());
    }
    if let Some(value) = env::var_os(OVERRIDE_ENV) {
        return validate(PathBuf::from(value));
    }
    validate(platform_default()?)
}

/// Resolve the data directory and say where it came from (for `doctor`).
pub fn resolve_with_source(
    explicit: Option<&Path>,
) -> Result<(AbsolutePath, DataDirSource), DataDirError> {
    if let Some(path) = explicit {
        return Ok((validate(path.to_path_buf())?, DataDirSource::Argument));
    }
    if let Some(value) = env::var_os(OVERRIDE_ENV) {
        return Ok((validate(PathBuf::from(value))?, DataDirSource::Environment));
    }
    Ok((
        validate(platform_default()?)?,
        DataDirSource::PlatformDefault,
    ))
}

fn validate(path: PathBuf) -> Result<AbsolutePath, DataDirError> {
    if !path.is_absolute() {
        return Err(DataDirError::NotAbsolute {
            path: path.to_string_lossy().to_string(),
        });
    }
    let text = path.to_string_lossy();
    AbsolutePath::parse_host(&text).map_err(|source| DataDirError::Invalid {
        path: text.to_string(),
        source,
    })
}

fn platform_default() -> Result<PathBuf, DataDirError> {
    #[cfg(target_os = "windows")]
    {
        let base = required_env("LOCALAPPDATA")?;
        Ok(PathBuf::from(base).join(APP_DIR_NAME).join(DATA_DIR_NAME))
    }
    #[cfg(target_os = "macos")]
    {
        let home = required_env("HOME")?;
        let base = AbsolutePath::parse_host(&home.to_string_lossy()).map_err(|source| {
            DataDirError::Invalid {
                path: home.to_string_lossy().to_string(),
                source,
            }
        })?;
        let relative =
            RootRelativePath::parse("Library/Application Support/dev.codedon.desktop/data")
                .map_err(|source| DataDirError::Invalid {
                    path: format!(
                        "{}/Library/Application Support/dev.codedon.desktop/data",
                        base.as_str()
                    ),
                    source,
                })?;
        let joined = base
            .join(&relative)
            .map_err(|source| DataDirError::Invalid {
                path: base.as_str().to_string(),
                source,
            })?;
        Ok(PathBuf::from(joined.to_string()))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        // Development hosts only (the product ships Windows and macOS). XDG first, then HOME.
        let base = match env::var_os("XDG_DATA_HOME") {
            Some(value) if !value.is_empty() => PathBuf::from(value),
            _ => {
                let home = required_env("HOME")?;
                PathBuf::from(home).join(".local").join("share")
            }
        };
        Ok(base.join(APP_DIR_NAME).join(DATA_DIR_NAME))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
    {
        Err(DataDirError::Unresolved {
            reason: "this platform has no per-user data directory; set CODEDON_DATA_DIR"
                .to_string(),
        })
    }
}

fn required_env(name: &str) -> Result<OsString, DataDirError> {
    env::var_os(name)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| DataDirError::Unresolved {
            reason: format!("{name} is not set; set {OVERRIDE_ENV} to choose a data directory"),
        })
}

/// Create the data directory (and its parents) if it does not exist.
pub fn ensure(directory: &AbsolutePath) -> Result<(), DataDirError> {
    let path = directory.to_string();
    std::fs::create_dir_all(&path).map_err(|source| DataDirError::Create {
        path: path.clone(),
        source,
    })
}

/// The OS family, for `doctor`. Kept local because `codedon-platform` (the real home of this)
/// arrives with its own scaffold step.
#[must_use]
pub const fn platform_name() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "windows"
    }
    #[cfg(target_os = "macos")]
    {
        "macos"
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        "unix"
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
    {
        "unknown"
    }
}

/// The CPU architecture, for `doctor`.
#[must_use]
pub const fn platform_arch() -> &'static str {
    std::env::consts::ARCH
}

#[cfg(test)]
mod tests {
    use super::{DataDirError, resolve, validate};
    use std::path::PathBuf;

    #[test]
    fn a_relative_override_is_refused() {
        let error = resolve(Some(std::path::Path::new("relative/dir"))).expect_err("relative");
        assert!(matches!(error, DataDirError::NotAbsolute { .. }));
    }

    #[test]
    fn an_absolute_override_is_accepted() {
        #[cfg(windows)]
        let path = PathBuf::from(r"C:\Users\dev\AppData\Local\codedon");
        #[cfg(not(windows))]
        let path = PathBuf::from("/home/dev/.local/share/codedon");
        let resolved = validate(path).expect("absolute path");
        assert!(resolved.as_str().starts_with('/') || resolved.as_str().contains(':'));
    }

    #[test]
    fn an_invalid_absolute_path_is_refused() {
        // A NUL is not representable in a path; the path algebra refuses it.
        #[cfg(windows)]
        let path = PathBuf::from("C:\\bad\\nul\u{0}");
        #[cfg(not(windows))]
        let path = PathBuf::from("/bad/nul\u{0}");
        assert!(validate(path).is_err());
    }

    #[test]
    fn the_platform_name_is_never_empty() {
        assert!(!super::platform_name().is_empty());
        assert!(!super::platform_arch().is_empty());
    }
}
