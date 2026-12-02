//! `FsPath` — the model's path vocabulary converted to what the OS calls.
//!
//! `codedon-model` owns the wire algebra (canonical forward-slash text). `codedon-core` owns the
//! operating system, and the two disagree about two things:
//!
//! 1. **Separators.** The model is forward-slash everywhere (so a golden file looks the same on
//!    Windows and macOS); the OS on Windows wants `\`.
//! 2. **Length.** `std::fs` on Windows with a plain path is limited by the host's long-path policy
//!    (usually `MAX_PATH` = 260). The way to remove that limit is the `\\?\` (`\\?\UNC\`) prefix,
//!    which also disables Win32's silent normalisation of trailing dots/spaces — the model already
//!    refuses those names, so the verbatim namespace is *safer* for us, not riskier.
//!
//! The rule implemented here (research §3.6, R5-5):
//!
//! - POSIX: the canonical text is the path (`/`-separated, no prefixing).
//! - Windows: replace `/` with `\`; if the result exceeds [`LONG_PATH_THRESHOLD`] UTF-16 units or is
//!   a UNC path, render it in the verbatim namespace so a machine with long paths disabled still
//!   works. A short local path stays in the plain namespace (maximum compatibility with tools and
//!   APIs that reject `\\?\`; every operation this crate performs accepts both).
//!
//! The prefix is **never** stored in the model or shown to a user: [`AbsolutePath`] strips it on
//! parse, and this module is `pub(crate)` except for the tests that prove the behaviour.

use std::path::{Path, PathBuf};

use codedon_model::AbsolutePath;

/// Above this many UTF-16 code units a Windows path is rendered verbatim (`\\?\`).
///
/// Below `MAX_PATH` (260) with headroom for the temporary file/backup names an atomic write puts
/// next to a target, so a write to a near-limit path does not fail on the temp file instead.
pub const LONG_PATH_THRESHOLD: usize = 240;

/// Render a model path as an OS path.
///
/// On Windows this is the one place `\\?\`/`\\?\UNC\` rendering happens; every `std::fs` call in
/// this crate goes through it. The returned `PathBuf` is only valid on the host OS.
#[must_use]
pub fn native(path: &AbsolutePath) -> PathBuf {
    native_string(path).into()
}

/// Render a model path as the OS path string (exposed for error messages and OS calls that take
/// `&str`).
#[must_use]
pub fn native_string(path: &AbsolutePath) -> String {
    let text = path.as_str();
    if cfg!(windows) {
        windows_native(text)
    } else {
        text.to_string()
    }
}

#[cfg(windows)]
fn windows_native(text: &str) -> String {
    let plain = text.replace('/', "\\");
    let utf16_len = plain.encode_utf16().count();
    let unc = plain.starts_with("\\\\");
    if utf16_len <= LONG_PATH_THRESHOLD && !unc {
        return plain;
    }
    if unc {
        // `\\server\share\x` becomes `\\?\UNC\server\share\x` (the leading two separators are
        // replaced, not repeated: the verbatim UNC prefix owns its own `UNC\`).
        format!("\\\\?\\UNC\\{}", plain.trim_start_matches('\\'))
    } else {
        format!("\\\\?\\{plain}")
    }
}

#[cfg(not(windows))]
fn windows_native(_text: &str) -> String {
    unreachable!("windows_native is only called under cfg(windows)")
}

/// Convert an OS path the OS just handed us (for example `std::fs::canonicalize`'s output) back to
/// the model's canonical absolute path.
///
/// Windows canonicalisation returns the verbatim `\\?\C:\…` form; the model's parser strips it and
/// normalises the separators, so this is a re-parse rather than a bespoke conversion.
pub fn model_path(path: &Path) -> Result<AbsolutePath, codedon_model::PathError> {
    let text = path.to_string_lossy();
    AbsolutePath::parse_host(&text)
}

/// True when this host is Windows (the dialect with verbatim path rendering).
#[must_use]
pub const fn is_windows() -> bool {
    cfg!(windows)
}

#[cfg(test)]
mod tests {
    use super::{LONG_PATH_THRESHOLD, model_path, native, native_string};
    use codedon_model::AbsolutePath;

    #[test]
    fn posix_paths_render_byte_identically() {
        if cfg!(windows) {
            return;
        }
        let path = AbsolutePath::parse("/home/dev/project/src/main.rs").expect("path");
        assert_eq!(native_string(&path), "/home/dev/project/src/main.rs");
        assert_eq!(
            native(&path).to_string_lossy(),
            "/home/dev/project/src/main.rs"
        );
    }

    #[test]
    fn windows_paths_use_backslashes_and_short_paths_stay_plain() {
        if !cfg!(windows) {
            return;
        }
        let path = AbsolutePath::parse(r"C:\Users\Dev\project\src\main.rs").expect("path");
        assert_eq!(native_string(&path), r"C:\Users\Dev\project\src\main.rs");
    }

    #[test]
    fn long_windows_paths_are_rendered_in_the_verbatim_namespace() {
        if !cfg!(windows) {
            return;
        }
        let mut text = String::from("C:/");
        while text.encode_utf16().count() < LONG_PATH_THRESHOLD + 40 {
            text.push_str("abcdefghij/");
        }
        text.push_str("file.txt");
        let path = AbsolutePath::parse(&text).expect("path");
        let rendered = native_string(&path);
        assert!(rendered.starts_with(r"\\?\C:\"), "{rendered}");
        assert!(!rendered.contains('/'), "{rendered}");
    }

    #[test]
    fn long_unc_windows_paths_use_the_verbatim_unc_prefix() {
        if !cfg!(windows) {
            return;
        }
        let mut text = String::from("//server/share/");
        while text.encode_utf16().count() < LONG_PATH_THRESHOLD + 40 {
            text.push_str("abcdefghij/");
        }
        text.push_str("file.txt");
        let path = AbsolutePath::parse(&text).expect("path");
        let rendered = native_string(&path);
        assert!(rendered.starts_with(r"\\?\UNC\server\share\"), "{rendered}");
    }

    #[test]
    fn canonical_output_round_trips_into_the_model() {
        let directory = tempfile::TempDir::new().expect("temp dir");
        let canonical = std::fs::canonicalize(directory.path()).expect("canonicalize");
        let path = model_path(&canonical).expect("model path");
        assert!(path.as_str().starts_with('/') || path.as_str().contains(":/"));
        assert!(!path.as_str().starts_with("//?/"), "{}", path.as_str());
    }
}
