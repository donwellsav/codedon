//! Single-instance exclusion with a kernel file lock.
//!
//! The engine takes an exclusive lock on `<data-dir>/engine.lock` **before** it writes anything
//! else, and holds it for the process lifetime. The OS releases it when the process dies, so:
//!
//! - a stale lock is impossible by construction (no start-time/nonce inference, no "is this pid
//!   still that process" check — research §7.2, architecture E6);
//! - a second engine on the same data directory exits **20** after printing one line naming the
//!   owner from `engine.json`;
//! - the lock file itself is harmless to leave behind, so it is never deleted.
//!
//! The primitive is `fs4` 1.1.1 (`LockFileEx` on Windows, `flock` on macOS) behind one safe API —
//! no `unsafe` in first-party code, which `[workspace.lints] unsafe_code = "forbid"` requires.
//! File locks are advisory: they exclude *our own* processes, which is exactly the threat (two
//! engines, one database), not an OS user who owns the files anyway.

use std::fs::{File, OpenOptions};
use std::io;

use codedon_model::AbsolutePath;

use crate::LOCK_FILE_NAME;

/// Why the engine lock is not ours.
#[derive(Debug, thiserror::Error)]
pub enum LockError {
    /// Another process already holds the lock (a second engine, or a racing first start).
    #[error("another codedond already holds {path}")]
    Held {
        /// The lock file path.
        path: String,
    },
    /// The lock file could not be opened or locked for a non-contention reason.
    #[error("cannot open the engine lock {path}: {source}")]
    Io {
        /// The lock file path.
        path: String,
        /// The OS error.
        source: io::Error,
    },
    /// The lock file path could not be built from the data directory.
    #[error("cannot build the engine lock path under {data_dir:?}: {message}")]
    Path {
        /// The data directory.
        data_dir: String,
        /// The path-algebra message.
        message: String,
    },
}

/// The path of the lock file for a data directory.
pub fn lock_path(data_dir: &AbsolutePath) -> Result<AbsolutePath, LockError> {
    data_dir
        .join_component(LOCK_FILE_NAME)
        .map_err(|error| LockError::Path {
            data_dir: data_dir.as_str().to_string(),
            message: error.to_string(),
        })
}

/// The held exclusive lock. Dropping it (closing the file) releases the lock.
#[derive(Debug)]
pub struct EngineLock {
    path: AbsolutePath,
    _file: File,
}

impl EngineLock {
    /// Take the exclusive lock for `data_dir`, without blocking.
    ///
    /// The data directory must already exist (the caller creates it first, so a missing directory
    /// is an `Io` error rather than an accidental second directory).
    pub fn acquire(data_dir: &AbsolutePath) -> Result<Self, LockError> {
        let path = lock_path(data_dir)?;
        let display = path.to_string();
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&display)
            .map_err(|source| LockError::Io {
                path: display.clone(),
                source,
            })?;
        // `fs4::FileExt::try_lock` returns `Err(TryLockError::WouldBlock)` on contention and
        // `Err(TryLockError::Error)` for a real I/O failure.
        match fs4::FileExt::try_lock(&file) {
            Ok(()) => Ok(Self { path, _file: file }),
            Err(fs4::TryLockError::WouldBlock) => Err(LockError::Held { path: display }),
            Err(fs4::TryLockError::Error(source)) => Err(LockError::Io {
                path: display,
                source,
            }),
        }
    }

    /// The lock file path.
    #[must_use]
    pub fn path(&self) -> &AbsolutePath {
        &self.path
    }
}

/// Whether another process currently holds the lock for `data_dir`.
///
/// Used by `status` (to distinguish "no engine" from "engine starting") and by `doctor`. The probe
/// takes the lock for an instant and releases it; it never leaves the data directory locked.
pub fn is_held(data_dir: &AbsolutePath) -> Result<bool, LockError> {
    let path = lock_path(data_dir)?;
    let display = path.to_string();
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&display)
        .map_err(|source| LockError::Io {
            path: display.clone(),
            source,
        })?;
    match fs4::FileExt::try_lock(&file) {
        Ok(()) => {
            // Release immediately; dropping the probe file handle is the unlock.
            drop(file);
            Ok(false)
        }
        Err(fs4::TryLockError::WouldBlock) => Ok(true),
        Err(fs4::TryLockError::Error(source)) => Err(LockError::Io {
            path: display,
            source,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::{EngineLock, LockError, is_held};
    use codedon_model::AbsolutePath;

    fn temp_dir() -> (tempfile::TempDir, AbsolutePath) {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let path = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("absolute path");
        (temp, path)
    }

    #[test]
    fn the_first_engine_takes_the_lock_and_a_second_is_refused() {
        let (_temp, data_dir) = temp_dir();
        let first = EngineLock::acquire(&data_dir).expect("first lock");
        assert!(!first.path().as_str().is_empty());

        let second = EngineLock::acquire(&data_dir).expect_err("second lock must be refused");
        assert!(matches!(second, LockError::Held { .. }));
        assert!(is_held(&data_dir).expect("probe"));

        drop(first);
        assert!(!is_held(&data_dir).expect("probe after release"));
        // And the released lock can be taken again.
        let again = EngineLock::acquire(&data_dir).expect("re-acquire");
        drop(again);
    }

    #[test]
    fn the_lock_file_is_left_behind_and_harmless() {
        let (temp, data_dir) = temp_dir();
        {
            let _lock = EngineLock::acquire(&data_dir).expect("lock");
        }
        let lock_file = temp.path().join("engine.lock");
        assert!(lock_file.exists(), "the lock file is never deleted");
        let second = EngineLock::acquire(&data_dir).expect("a leftover file is not a stale lock");
        drop(second);
    }
}
