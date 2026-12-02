//! Volume classification: refuse a data directory where SQLite's WAL is not safe.
//!
//! SQLite's own documentation and the architecture (§8.2) both say the same thing: WAL mode does
//! not work correctly on network filesystems, and a Windows user with a redirected
//! `%LOCALAPPDATA%` is a real support case. The check therefore runs **before** the database is
//! opened or the engine lock is taken (research §8.9 order: resolve → volume → lock → open →
//! verify WAL), so a refused start touches nothing on the remote volume.
//!
//! # What can be established without a platform crate
//!
//! The full check is `GetDriveTypeW` on Windows and `statfs` on macOS, and both need `unsafe`
//! FFI (`[workspace.lints] unsafe_code = "forbid"`). That belongs to `codedon-platform` (a later
//! scaffold step) which opts out of the workspace lint deliberately. What this module *can*
//! establish portably — and does, fail-closed — is the case the path itself proves:
//!
//! - a Windows UNC path (`//server/share/…`, `\\server\share\…`) is a network path by definition;
//! - POSIX `//host/share` is not a local single-root path on this product's targets.
//!
//! A drive letter whose volume happens to be remotely mapped, and a local path inside a cloud-sync
//! folder, are **not** detected here. The second net is the `journal_mode=WAL` readback at open:
//! a filesystem that silently refuses WAL is a startup failure, not a tolerated fallback. The
//! remaining detection is recorded as step-4 evidence open item (owned by `codedon-platform`).

use codedon_model::{AbsolutePath, PathStyle};

use crate::error::{Result, StorageError};

/// What this build can prove about the volume a data directory lives on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VolumeKind {
    /// A path this build cannot prove is remote. This includes mapped drive letters and
    /// cloud-sync folders: the WAL readback at open is the second net.
    Local,
    /// A UNC path: a network share by definition, and WAL is not safe there.
    Network,
}

impl VolumeKind {
    /// The `doctor` label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Network => "network (UNC)",
        }
    }
}

/// Classify `data_dir` from its path alone.
///
/// This is deliberately syntax-driven (the canonical form's style), so the same answer holds in
/// unit tests on any host: a UNC path is a network path whether the test runs on Windows or macOS.
#[must_use]
pub fn classify(data_dir: &AbsolutePath) -> VolumeKind {
    if data_dir.style() == PathStyle::Windows && data_dir.as_str().starts_with("//") {
        // `//server/share` (both UNC dialects normalise to this canonical form).
        return VolumeKind::Network;
    }
    VolumeKind::Local
}

/// Refuse a data directory this build cannot store a WAL database on.
pub fn ensure_local(data_dir: &AbsolutePath) -> Result<()> {
    match classify(data_dir) {
        VolumeKind::Local => Ok(()),
        VolumeKind::Network => Err(StorageError::DataDirNotLocal {
            path: data_dir.as_str().to_string(),
            reason: "the path is a UNC/network share; SQLite WAL requires a local disk. Move the \
                     codedon data directory to a local disk (Windows: a local %LOCALAPPDATA%, \
                     macOS: a local ~/Library/Application Support)"
                .to_string(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::{VolumeKind, classify, ensure_local};
    use codedon_model::AbsolutePath;

    #[test]
    fn a_local_drive_and_a_posix_home_are_local() {
        for path in [
            "C:/Users/dev/AppData/Local/codedon",
            "/home/dev/.local/share/codedon",
        ] {
            let parsed = AbsolutePath::parse(path).expect("absolute path");
            assert_eq!(classify(&parsed), VolumeKind::Local, "{path}");
            assert!(ensure_local(&parsed).is_ok(), "{path}");
        }
    }

    #[test]
    fn a_unc_path_is_refused_as_not_local() {
        // Both input dialects normalise to the same canonical UNC form, and the answer does not
        // depend on which OS is running the test.
        for path in ["//server/share/codedon", r"\\server\share\codedon"] {
            let parsed = AbsolutePath::parse(path).expect("absolute path");
            assert!(parsed.as_str().starts_with("//"), "{path} -> {parsed}");
            assert_eq!(classify(&parsed), VolumeKind::Network, "{path}");
            let error = ensure_local(&parsed).expect_err("a UNC data dir is refused");
            assert_eq!(error.code(), "data_dir_not_local");
            assert!(error.to_string().contains("local disk"), "{error}");
        }
    }

    #[test]
    fn the_volume_label_is_never_empty() {
        assert!(!VolumeKind::Local.as_str().is_empty());
        assert!(!VolumeKind::Network.as_str().is_empty());
    }
}
