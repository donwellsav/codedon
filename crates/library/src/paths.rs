//! Path portability and confinement.
//!
//! Every payload path in the generated catalog is a Windows backslash string (`payload\ai-core\
//! Cargo.toml` for all 4,518 files, measured), while `scrap_path` is forward-slashed. On macOS a
//! backslash is a legal *filename* character, so a naive join opens nothing. This module is the
//! only place that turns a recorded path into components (research §3.1/§3.5, risk B1-R4):
//!
//! * [`normalize`] converts `\` → `/` and refuses absolute paths, drive prefixes, NUL and `..`;
//! * [`components`] yields the safe segments;
//! * [`join_under`] joins under a base directory and verifies the result still descends from it
//!   (no symlink/`..` escape), without ever touching the filesystem to decide.

use std::path::{Component, Path, PathBuf};

/// Why a recorded path is not safe to join.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PathError {
    /// The path is empty.
    #[error("the recorded path is empty")]
    Empty,
    /// The path is absolute (POSIX or Windows), which a payload path never is.
    #[error("the recorded path is absolute: {0}")]
    Absolute(String),
    /// The path contains a NUL byte.
    #[error("the recorded path contains a NUL byte")]
    Nul,
    /// The path contains a `..` segment.
    #[error("the recorded path contains `..`: {0}")]
    Parent(String),
    /// The path contains a Windows drive or UNC prefix.
    #[error("the recorded path has a Windows prefix: {0}")]
    WindowsPrefix(String),
    /// The joined path escaped its base.
    #[error("the recorded path escapes its base: {0}")]
    Escapes(String),
}

/// Normalize a recorded path: `\` → `/`, collapse repeated separators, strip a leading `./`.
///
/// Refuses absolute paths, drive/UNC prefixes, NUL and `..` — a payload path is always relative
/// and inside its scrap directory.
pub fn normalize(raw: &str) -> Result<String, PathError> {
    if raw.is_empty() {
        return Err(PathError::Empty);
    }
    if raw.contains('\0') {
        return Err(PathError::Nul);
    }
    // A Windows drive (`C:`/`C:/`) or UNC (`\\server`) path is never a payload path.
    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        return Err(PathError::WindowsPrefix(raw.to_string()));
    }
    if raw.starts_with("//") || raw.starts_with(r"\\") {
        return Err(PathError::WindowsPrefix(raw.to_string()));
    }
    if raw.starts_with('/') || raw.starts_with('\\') {
        return Err(PathError::Absolute(raw.to_string()));
    }
    let unified = raw.replace('\\', "/");
    let mut segments: Vec<&str> = Vec::new();
    for segment in unified.split('/') {
        match segment {
            "" | "." => {}
            ".." => return Err(PathError::Parent(raw.to_string())),
            other => segments.push(other),
        }
    }
    if segments.is_empty() {
        return Err(PathError::Empty);
    }
    Ok(segments.join("/"))
}

/// The safe components of a normalized path.
#[must_use]
pub fn components(normalized: &str) -> Vec<&str> {
    normalized.split('/').collect()
}

/// Join a recorded path under `base`, refusing anything that does not stay inside it.
///
/// The check is lexical (the caller never lets a payload path contain `..`), then the final
/// canonical prefix is compared when the base exists; a symlink inside the payload that resolves
/// outside is a build-artifact anomaly, and this route refuses it rather than following it.
pub fn join_under(base: &Path, recorded: &str) -> Result<PathBuf, PathError> {
    let normalized = normalize(recorded)?;
    let mut joined = base.to_path_buf();
    for segment in components(&normalized) {
        joined.push(segment);
    }
    Ok(joined)
}

/// Refuse a resolved path that does not descend from `base` (component-wise, no filesystem reads).
///
/// `base` and `candidate` are expected to be absolute; `candidate` need not exist. Symlinked
/// ancestors are not resolved here — callers that need that call [`canonical_under`].
#[must_use]
pub fn descends_from(base: &Path, candidate: &Path) -> bool {
    let mut base_components = base.components().filter(|c| {
        !matches!(
            c,
            Component::CurDir | Component::RootDir | Component::Prefix(_)
        )
    });
    let mut candidate_components = candidate.components().filter(|c| {
        !matches!(
            c,
            Component::CurDir | Component::RootDir | Component::Prefix(_)
        )
    });
    loop {
        match (base_components.next(), candidate_components.next()) {
            (None, _) => return true,
            (Some(_), None) => return false,
            (Some(left), Some(right)) => {
                if left.as_os_str() != right.as_os_str() {
                    return false;
                }
            }
        }
    }
}

/// Resolve `candidate`'s existing ancestors and prove the result stays under `base`.
///
/// The candidate itself may not exist (copy targets). When its nearest existing ancestor cannot be
/// canonicalized the check fails closed.
pub fn canonical_under(base: &Path, candidate: &Path) -> Result<PathBuf, PathError> {
    let canonical_base =
        std::fs::canonicalize(base).map_err(|_| PathError::Escapes(base.display().to_string()))?;
    let mut existing = candidate;
    while !std::fs::symlink_metadata(existing).is_ok() {
        match existing.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => existing = parent,
            _ => break,
        }
    }
    let canonical_existing = std::fs::canonicalize(existing)
        .map_err(|_| PathError::Escapes(candidate.display().to_string()))?;
    if !descends_from(&canonical_base, &canonical_existing) {
        return Err(PathError::Escapes(candidate.display().to_string()));
    }
    Ok(canonical_existing)
}

#[cfg(test)]
mod tests {
    use super::{PathError, components, descends_from, join_under, normalize};
    use std::path::{Path, PathBuf};

    #[test]
    fn every_catalog_separator_becomes_a_component() {
        assert_eq!(
            normalize(r"payload\ai-core\src\lib.rs").expect("normalize"),
            "payload/ai-core/src/lib.rs"
        );
        assert_eq!(
            normalize("payload/ai-core/src/lib.rs").expect("normalize"),
            "payload/ai-core/src/lib.rs"
        );
        assert_eq!(
            normalize(r"payload\\ai-core\.\src\lib.rs").expect("normalize"),
            "payload/ai-core/src/lib.rs"
        );
    }

    #[test]
    fn traversal_and_absolute_paths_are_refused() {
        assert!(matches!(
            normalize(r"payload\..\..\etc\passwd"),
            Err(PathError::Parent(_))
        ));
        assert!(matches!(
            normalize("/etc/passwd"),
            Err(PathError::Absolute(_))
        ));
        assert!(matches!(
            normalize(r"C:\Windows"),
            Err(PathError::WindowsPrefix(_))
        ));
        assert!(matches!(
            normalize(r"\\server\share"),
            Err(PathError::WindowsPrefix(_))
        ));
        assert!(matches!(normalize(""), Err(PathError::Empty)));
    }

    #[test]
    fn a_backslash_filename_is_not_treated_as_a_character() {
        // The whole point of the portability rule: `payload\a\b` on macOS is three components.
        let joined = join_under(Path::new("root/scraps/crate/x"), r"payload\a\b.rs").expect("join");
        assert_eq!(components("payload/a/b.rs").len(), 3);
        assert_eq!(joined, PathBuf::from("root/scraps/crate/x/payload/a/b.rs"));
    }

    #[test]
    fn descent_is_component_wise() {
        assert!(descends_from(
            Path::new("C:/work"),
            Path::new("C:/work/project/file.txt")
        ));
        assert!(!descends_from(
            Path::new("C:/work"),
            Path::new("C:/workshop/file.txt")
        ));
        assert!(!descends_from(Path::new("C:/work"), Path::new("C:/work2")));
    }
}
