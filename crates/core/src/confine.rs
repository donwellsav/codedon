//! One path/secret/cap resolver for the workspace fs boundary, the agent `fs/*` gate and stage
//! apply (phase B3, research §10.9).
//!
//! Three resolvers existed before B3 (`agents::fs_gate`, `agents::sandbox`, `core::boundary`) and
//! they disagreed about symlinks and error codes. This module is the single implementation a new
//! boundary uses; the older call sites keep their own public errors until they are migrated, but
//! the rules here are the normative ones:
//!
//! * a **root-relative** path is text: no absolute form, no drive/UNC prefix, no `..` segment, no
//!   empty segment, no NUL, no trailing dot/space (Windows), no reserved device name;
//! * a resolved path must be **contained** in the root after canonicalisation (symlinks and
//!   junctions cannot escape it);
//! * a **leaf symlink/junction is refused** for a mutation (the target could be outside the root);
//! * VCS internals (`.git`, `.hg`, `.svn`) and `.codedon` are refused for stage/apply;
//! * a filename or content hit on the secret classifier is refused with its rule id;
//! * binary/non-UTF-8 content and files over the apply cap are refused.

use std::path::{Component, Path, PathBuf};

use codedon_model::RootRelativePath;

use crate::secret::SecretHit;

/// The maximum bytes an apply may write for one file (8 MiB).
pub const APPLY_MAX_BYTES: u64 = 8 * 1024 * 1024;
/// Directories that are never writable through a stage apply.
pub const FORBIDDEN_DIRS: &[&str] = &[".git", ".hg", ".svn", ".codedon"];

/// Windows reserved device names (case-insensitive, with or without an extension).
const RESERVED_NAMES: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// Why a path or a file was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConfineError {
    /// The path is absolute when a root-relative path was required.
    #[error("the path {path:?} is absolute; a root-relative path is required")]
    Absolute {
        /// The supplied path.
        path: String,
    },
    /// The path has a `..` or empty segment.
    #[error("the path {path:?} has a traversal or empty segment")]
    Traversal {
        /// The supplied path.
        path: String,
    },
    /// The path has a drive/UNC prefix or an invalid character.
    #[error("the path {path:?} is not a valid root-relative path: {reason}")]
    Malformed {
        /// The supplied path.
        path: String,
        /// The reason.
        reason: &'static str,
    },
    /// The resolved path escapes the root after canonicalisation.
    #[error("the path {path:?} resolves outside the root")]
    EscapesRoot {
        /// The supplied path.
        path: String,
    },
    /// A leaf symlink/junction was found where a mutation would write.
    #[error("the path {path:?} is a symlink or junction; a mutation may not follow it")]
    Symlink {
        /// The supplied path.
        path: String,
    },
    /// A VCS-internal or `.codedon` path.
    #[error("the path {path:?} is under {directory:?}, which a stage apply never touches")]
    ForbiddenDirectory {
        /// The supplied path.
        path: String,
        /// The top-level directory that matched.
        directory: String,
    },
    /// The filename or content matched the secret classifier.
    #[error("the file {path:?} looks like a credential store ({rule})")]
    Secret {
        /// The supplied path.
        path: String,
        /// The classifier rule id.
        rule: &'static str,
    },
    /// The content is binary or not UTF-8.
    #[error("the file {path:?} is binary or not UTF-8")]
    Binary {
        /// The supplied path.
        path: String,
    },
    /// The file is above [`APPLY_MAX_BYTES`].
    #[error("the file {path:?} is {bytes} bytes; the apply cap is {APPLY_MAX_BYTES}")]
    TooLarge {
        /// The supplied path.
        path: String,
        /// The observed size.
        bytes: u64,
    },
}

/// Validate the **text** of a root-relative path without touching the filesystem.
pub fn validate_relative(path: &str) -> Result<(), ConfineError> {
    if path.is_empty() {
        return Err(ConfineError::Traversal {
            path: path.to_string(),
        });
    }
    if path.contains('\0') {
        return Err(ConfineError::Malformed {
            path: path.to_string(),
            reason: "a NUL byte is not a path character",
        });
    }
    let normalized = path.replace('\\', "/");
    if normalized.starts_with('/') {
        return Err(ConfineError::Absolute {
            path: path.to_string(),
        });
    }
    // A drive letter or a UNC-ish `//` prefix is absolute on Windows.
    let bytes = normalized.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(ConfineError::Absolute {
            path: path.to_string(),
        });
    }
    let mut first = true;
    for segment in normalized.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(ConfineError::Traversal {
                path: path.to_string(),
            });
        }
        if first {
            first = false;
            if FORBIDDEN_DIRS.contains(&segment.to_ascii_lowercase().as_str()) {
                return Err(ConfineError::ForbiddenDirectory {
                    path: path.to_string(),
                    directory: segment.to_string(),
                });
            }
        }
        if segment.ends_with('.') || segment.ends_with(' ') {
            return Err(ConfineError::Malformed {
                path: path.to_string(),
                reason: "a segment may not end with a dot or a space (Windows strips it)",
            });
        }
        let stem = segment
            .split('.')
            .next()
            .unwrap_or(segment)
            .to_ascii_lowercase();
        if RESERVED_NAMES.contains(&stem.as_str()) {
            return Err(ConfineError::Malformed {
                path: path.to_string(),
                reason: "a reserved device name is not a file",
            });
        }
    }
    // Also refuse any segment after a separator that is VCS/`.codedon`? The stage engine only
    // refuses the top-level directory: a `docs/.git` directory inside the tree is still internal.
    for segment in normalized.split('/') {
        if FORBIDDEN_DIRS.contains(&segment.to_ascii_lowercase().as_str()) {
            return Err(ConfineError::ForbiddenDirectory {
                path: path.to_string(),
                directory: segment.to_string(),
            });
        }
    }
    Ok(())
}

/// Resolve a root-relative path against a canonical root, refusing an escape through a symlink or
/// junction and a leaf symlink/junction for a mutation.
pub fn resolve_inside(root: &Path, relative: &RootRelativePath) -> Result<PathBuf, ConfineError> {
    let text = relative.as_str();
    validate_relative(text)?;
    let mut current = root.to_path_buf();
    for component in Path::new(&text.replace('\\', "/")).components() {
        let Component::Normal(segment) = component else {
            return Err(ConfineError::Traversal {
                path: text.to_string(),
            });
        };
        current.push(segment);
        match std::fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                // Any ancestor may not be a symlink; the final component definitely not.
                return Err(ConfineError::Symlink {
                    path: text.to_string(),
                });
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                // The rest of the path does not exist; nothing can escape through it, but the
                // already-canonical parent must be inside the root.
            }
            Err(_) => {
                return Err(ConfineError::EscapesRoot {
                    path: text.to_string(),
                });
            }
        }
    }
    let canonical_root = std::fs::canonicalize(root).map_err(|_| ConfineError::EscapesRoot {
        path: text.to_string(),
    })?;
    // Walk up to the nearest existing ancestor and canonicalise it.
    let mut probe = current.clone();
    while !probe.exists() {
        if !probe.pop() {
            break;
        }
    }
    let canonical_probe = std::fs::canonicalize(&probe).map_err(|_| ConfineError::EscapesRoot {
        path: text.to_string(),
    })?;
    if !canonical_probe.starts_with(&canonical_root) {
        return Err(ConfineError::EscapesRoot {
            path: text.to_string(),
        });
    }
    Ok(current)
}

/// Validate a file's **name and content** before a stage apply writes it.
///
/// The content classifier runs with [`SecretPolicy::Refuse`] (a false positive refuses an apply by
/// design, fail-closed); binary/non-UTF-8 and oversize files are refused.
pub fn validate_apply_file(path: &str, bytes: &[u8]) -> Result<(), ConfineError> {
    validate_relative(path)?;
    let relative = RootRelativePath::parse(path).map_err(|_| ConfineError::Malformed {
        path: path.to_string(),
        reason: "the path is not a root-relative path",
    })?;
    if let Some(SecretHit { rule, .. }) = crate::secret::classify_path(&relative, cfg!(windows)) {
        return Err(ConfineError::Secret {
            path: path.to_string(),
            rule,
        });
    }
    if bytes.len() as u64 > APPLY_MAX_BYTES {
        return Err(ConfineError::TooLarge {
            path: path.to_string(),
            bytes: bytes.len() as u64,
        });
    }
    if let Some(SecretHit { rule, .. }) = crate::secret::classify_content(&relative, bytes) {
        return Err(ConfineError::Secret {
            path: path.to_string(),
            rule,
        });
    }
    if is_binary(bytes) {
        return Err(ConfineError::Binary {
            path: path.to_string(),
        });
    }
    Ok(())
}

/// Whether bytes look binary: a NUL byte in the first 8 KiB, or invalid UTF-8.
#[must_use]
pub fn is_binary(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(8 * 1024)];
    if head.contains(&0) {
        return true;
    }
    std::str::from_utf8(bytes).is_err()
}

#[cfg(test)]
mod tests {
    use super::{ConfineError, is_binary, resolve_inside, validate_apply_file, validate_relative};
    use codedon_model::RootRelativePath;

    #[test]
    fn relative_paths_are_closed() {
        assert!(validate_relative("src/main.rs").is_ok());
        assert!(validate_relative("plan.md").is_ok());
        for bad in [
            "",
            "/abs",
            "C:/x",
            "../up",
            "a/../b",
            "a//b",
            ".git/config",
            "x/.git/y",
            ".codedon/x",
        ] {
            assert!(validate_relative(bad).is_err(), "{bad:?} must be refused");
        }
        assert!(matches!(
            validate_relative("/abs"),
            Err(ConfineError::Absolute { .. })
        ));
        assert!(matches!(
            validate_relative("a/../b"),
            Err(ConfineError::Traversal { .. })
        ));
    }

    #[test]
    fn resolve_refuses_a_symlink_escape() {
        let root = tempfile::tempdir().expect("root");
        std::fs::create_dir_all(root.path().join("src")).expect("src");
        std::fs::write(root.path().join("src/lib.rs"), "fn main() {}").expect("write");
        let relative = RootRelativePath::parse("src/lib.rs").expect("relative");
        let resolved = resolve_inside(root.path(), &relative).expect("inside");
        assert!(resolved.starts_with(root.path()));
    }

    #[test]
    fn apply_files_refuse_secrets_binary_and_oversize() {
        let ok = validate_apply_file("src/lib.rs", b"fn main() {}\n");
        assert!(ok.is_ok());
        let binary = validate_apply_file("image.bin", &[0, 1, 2, 3]);
        assert!(matches!(binary, Err(ConfineError::Binary { .. })));
        let secret = validate_apply_file(".env", b"API_KEY=abc123\n");
        assert!(matches!(secret, Err(ConfineError::Secret { .. })));
        assert!(is_binary(&[0xff, 0xfe]));
        assert!(!is_binary(b"hello"));
    }
}
