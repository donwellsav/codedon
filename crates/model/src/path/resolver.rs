//! Symlink-aware path confinement.
//!
//! The model is pure (§3.2 rule 5): it never touches the filesystem. Confinement therefore
//! takes a [`PathResolver`] that the caller implements — `codedon-core` will implement it on
//! top of `std::fs::canonicalize`, tests implement it as a map. Two operations are defined,
//! because reads and mutations have different rules:
//!
//! - [`confine_read`] resolves the target (following symlinks) and requires the *resolved*
//!   path to be inside the resolved root. A link that points outside is an escape.
//! - [`confine_write`] additionally refuses a symlink at the leaf: a write must never be
//!   redirected by the thing it is replacing (the old engine's rule, kept).

use super::{AbsolutePath, PathError};

/// Resolves paths the way the filesystem would (following symlinks).
///
/// Implementations are expected to behave like `realpath`: resolve every symlink, and for a
/// path that does not exist yet, resolve the longest existing prefix and keep the rest
/// lexical. A failure is [`PathError::ResolveFailed`] with a message for the user.
pub trait PathResolver {
    /// The real path of `path`.
    fn resolve(&self, path: &AbsolutePath) -> Result<AbsolutePath, PathError>;

    /// Whether `path` itself is a symbolic link (no traversal).
    fn is_symlink(&self, path: &AbsolutePath) -> Result<bool, PathError>;
}

/// Resolve `target` and prove it is inside `root` after symlink resolution.
pub fn confine_read(
    resolver: &dyn PathResolver,
    root: &AbsolutePath,
    target: &AbsolutePath,
) -> Result<AbsolutePath, PathError> {
    let real_root = resolver.resolve(root)?;
    let real_target = resolver.resolve(target)?;
    if !real_root.contains(&real_target) {
        return Err(PathError::EscapesRootAt {
            path: real_target.as_str().to_string(),
        });
    }
    Ok(real_target)
}

/// Resolve a mutation target and prove its parent is inside `root` and the leaf is not a
/// symlink.
///
/// Returns the real path to mutate (the resolved parent joined with the leaf name). A target
/// that does not exist yet is fine: its resolved parent is inside the root and the leaf name
/// is appended.
pub fn confine_write(
    resolver: &dyn PathResolver,
    root: &AbsolutePath,
    target: &AbsolutePath,
) -> Result<AbsolutePath, PathError> {
    let Some(name) = target.file_name() else {
        return Err(PathError::EscapesRootAt {
            path: target.as_str().to_string(),
        });
    };
    let name = name.to_string();
    let Some(parent) = target.parent() else {
        return Err(PathError::EscapesRootAt {
            path: target.as_str().to_string(),
        });
    };
    let real_root = resolver.resolve(root)?;
    let real_parent = resolver.resolve(&parent)?;
    if !real_root.contains(&real_parent) {
        return Err(PathError::EscapesRootAt {
            path: real_parent.as_str().to_string(),
        });
    }
    if resolver.is_symlink(target)? {
        return Err(PathError::SymlinkRefused {
            path: target.as_str().to_string(),
        });
    }
    real_parent.join_component(&name)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{PathResolver, confine_read, confine_write};
    use crate::path::{AbsolutePath, PathError};

    /// A fake filesystem: an exact-path symlink map.
    #[derive(Default)]
    struct FakeResolver {
        links: HashMap<String, String>,
    }

    impl FakeResolver {
        fn with(links: &[(&str, &str)]) -> Self {
            Self {
                links: links
                    .iter()
                    .map(|(from, to)| ((*from).to_string(), (*to).to_string()))
                    .collect(),
            }
        }

        fn path(text: &str) -> AbsolutePath {
            AbsolutePath::parse(text).expect("absolute path")
        }
    }

    impl PathResolver for FakeResolver {
        fn resolve(&self, path: &AbsolutePath) -> Result<AbsolutePath, PathError> {
            let mut current = path.clone();
            loop {
                if let Some(target) = self.links.get(current.as_str()) {
                    return Ok(Self::path(target));
                }
                let Some(parent) = current.parent() else {
                    // No symlink on any ancestor: the path resolves to itself.
                    return Ok(path.clone());
                };
                if let Some(target) = self.links.get(parent.as_str()) {
                    let base = Self::path(target);
                    let name = current.file_name().expect("non-root has a file name");
                    return base.join_component(name);
                }
                current = parent;
            }
        }

        fn is_symlink(&self, path: &AbsolutePath) -> Result<bool, PathError> {
            Ok(self.links.contains_key(path.as_str()))
        }
    }

    fn root() -> AbsolutePath {
        AbsolutePath::parse("/srv/proj").expect("root")
    }

    fn path(text: &str) -> AbsolutePath {
        AbsolutePath::parse(text).expect("path")
    }

    #[test]
    fn plain_paths_inside_the_root_are_accepted() {
        let resolver = FakeResolver::default();
        let target =
            confine_read(&resolver, &root(), &path("/srv/proj/src/main.rs")).expect("inside");
        assert_eq!(target.as_str(), "/srv/proj/src/main.rs");
        let writes =
            confine_write(&resolver, &root(), &path("/srv/proj/src/new.rs")).expect("inside");
        assert_eq!(writes.as_str(), "/srv/proj/src/new.rs");
        // The root itself is inside the root.
        assert!(confine_read(&resolver, &root(), &root()).is_ok());
    }

    #[test]
    fn sibling_prefixes_do_not_count_as_inside() {
        let resolver = FakeResolver::default();
        assert!(matches!(
            confine_read(&resolver, &root(), &path("/srv/project/x")),
            Err(PathError::EscapesRootAt { .. })
        ));
        assert!(matches!(
            confine_write(&resolver, &root(), &path("/srv/project/x")),
            Err(PathError::EscapesRootAt { .. })
        ));
    }

    #[test]
    fn a_symlink_that_escapes_the_root_is_refused_for_reads() {
        let resolver = FakeResolver::with(&[("/srv/proj/escape", "/etc")]);
        assert!(matches!(
            confine_read(&resolver, &root(), &path("/srv/proj/escape/passwd")),
            Err(PathError::EscapesRootAt { .. })
        ));
    }

    #[test]
    fn a_symlink_that_stays_inside_the_root_is_followed_for_reads() {
        let resolver = FakeResolver::with(&[("/srv/proj/link", "/srv/proj/real")]);
        let target =
            confine_read(&resolver, &root(), &path("/srv/proj/link/a.txt")).expect("inside");
        assert_eq!(target.as_str(), "/srv/proj/real/a.txt");
    }

    #[test]
    fn a_leaf_symlink_is_never_a_mutation_target() {
        let resolver = FakeResolver::with(&[("/srv/proj/link", "/srv/proj/real")]);
        assert!(matches!(
            confine_write(&resolver, &root(), &path("/srv/proj/link")),
            Err(PathError::SymlinkRefused { .. })
        ));
    }

    #[test]
    fn a_symlinked_parent_that_escapes_the_root_is_refused_for_writes() {
        let resolver = FakeResolver::with(&[("/srv/proj/escape", "/etc")]);
        assert!(matches!(
            confine_write(&resolver, &root(), &path("/srv/proj/escape/new.conf")),
            Err(PathError::EscapesRootAt { .. })
        ));
    }

    #[test]
    fn a_symlinked_root_is_resolved_before_comparison() {
        let resolver = FakeResolver::with(&[("/srv/link-root", "/srv/proj")]);
        let linked_root = path("/srv/link-root");
        let target =
            confine_read(&resolver, &linked_root, &path("/srv/link-root/a")).expect("inside");
        assert_eq!(target.as_str(), "/srv/proj/a");
    }

    #[test]
    fn a_root_that_cannot_be_resolved_is_an_error() {
        struct FailingResolver;
        impl PathResolver for FailingResolver {
            fn resolve(&self, path: &AbsolutePath) -> Result<AbsolutePath, PathError> {
                Err(PathError::ResolveFailed {
                    path: path.as_str().to_string(),
                    reason: "no such directory".to_string(),
                })
            }
            fn is_symlink(&self, _path: &AbsolutePath) -> Result<bool, PathError> {
                Ok(false)
            }
        }
        let failing = FailingResolver;
        assert!(matches!(
            confine_read(&failing, &root(), &path("/srv/proj/a")),
            Err(PathError::ResolveFailed { .. })
        ));
    }
}
