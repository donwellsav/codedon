//! Absolute paths: syntax, canonical form, normalisation and comparison.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::rules::{MAX_PATH_TEXT, is_drive_letter, validate_component};
use super::style::{PathStyle, host_style};
use super::{PathError, RootRelativePath};

/// An absolute path on this machine.
///
/// Internally the path is stored in the canonical forward-slash form
/// (`C:/Users/dev`, `//server/share/x`, `/home/dev`); `Display` renders the native form.
///
/// Equality and hashing use the comparison key: on Windows that is the ASCII-lowercased
/// canonical form (the filesystem is case-insensitive), on POSIX it is the exact form.
#[derive(Debug, Clone)]
pub struct AbsolutePath {
    style: PathStyle,
    form: String,
}

impl AbsolutePath {
    /// Parse a path, inferring the dialect from its syntax.
    ///
    /// A path is Windows-flavoured when it names a drive (`X:/…`) or a UNC share (`//…`);
    /// everything else is POSIX. The inference is syntax-driven on every host, so a
    /// `C:/…` path parses identically on macOS — which is what makes the wire deterministic.
    pub fn parse(input: &str) -> Result<Self, PathError> {
        Self::parse_with_style(input, infer_style(input))
    }

    /// Parse a path supplied by the local machine in the host's dialect.
    ///
    /// Use this for form input (a folder picker, a CLI argument). Wire fields use
    /// [`AbsolutePath::parse`], whose syntax-driven inference keeps the contract deterministic
    /// across platforms.
    pub fn parse_host(input: &str) -> Result<Self, PathError> {
        Self::parse_with_style(input, host_style())
    }

    /// Parse a path in an explicit dialect.
    pub fn parse_with_style(input: &str, style: PathStyle) -> Result<Self, PathError> {
        if input.is_empty() {
            return Err(PathError::Empty);
        }
        if input.contains('\0') {
            return Err(PathError::Nul);
        }
        if input.chars().count() > MAX_PATH_TEXT {
            return Err(PathError::TooLong { max: MAX_PATH_TEXT });
        }
        let mut text = input.to_string();
        match style {
            PathStyle::Posix => Self::parse_posix(&text),
            PathStyle::Windows => {
                text = text.replace('\\', "/");
                if let Some(rest) = text.strip_prefix("//?/UNC/") {
                    text = format!("//{rest}");
                } else if let Some(rest) = text.strip_prefix("//?/") {
                    text = rest.to_string();
                } else if text.starts_with("//./") {
                    return Err(PathError::Unsupported {
                        what: "device namespace paths (`\\\\.\\`) are refused",
                    });
                }
                Self::parse_windows(&text)
            }
        }
    }

    fn parse_posix(text: &str) -> Result<Self, PathError> {
        let body = text.strip_prefix('/').ok_or(PathError::NotAbsolute)?;
        let segments = resolve_segments(body.split('/'), PathStyle::Posix)?;
        Self::from_canonical(PathStyle::Posix, &render("/", &segments))
    }

    fn parse_windows(text: &str) -> Result<Self, PathError> {
        if let Some(body) = text.strip_prefix("//") {
            let parts: Vec<&str> = body.split('/').filter(|part| !part.is_empty()).collect();
            let Some(server) = parts.first() else {
                return Err(PathError::UncIncomplete);
            };
            let Some(share) = parts.get(1) else {
                return Err(PathError::UncIncomplete);
            };
            validate_component(PathStyle::Windows, server)?;
            validate_component(PathStyle::Windows, share)?;
            let segments = resolve_segments(parts[2..].iter().copied(), PathStyle::Windows)?;
            let mut form = format!("//{server}/{share}");
            if !segments.is_empty() {
                form.push('/');
                form.push_str(&segments.join("/"));
            }
            return Self::from_canonical(PathStyle::Windows, &form);
        }

        let bytes = text.as_bytes();
        if bytes.len() < 2
            || !is_drive_letter(text.chars().next().unwrap_or('\0'))
            || bytes[1] != b':'
        {
            return Err(PathError::NotAbsolute);
        }
        // A drive-relative path (`C:`) is not an absolute path, and neither is `C:foo`.
        if bytes.len() == 2 || bytes[2] != b'/' {
            return Err(PathError::NotAbsolute);
        }
        let letter = text
            .chars()
            .next()
            .expect("length checked above")
            .to_ascii_uppercase();
        let body = &text[3..];
        let segments = resolve_segments(body.split('/'), PathStyle::Windows)?;
        Self::from_canonical(
            PathStyle::Windows,
            &render(&format!("{letter}:/"), &segments),
        )
    }

    pub(crate) fn from_canonical(style: PathStyle, form: &str) -> Result<Self, PathError> {
        if form.chars().count() > MAX_PATH_TEXT {
            return Err(PathError::TooLong { max: MAX_PATH_TEXT });
        }
        Ok(Self {
            style,
            form: form.to_string(),
        })
    }

    /// The dialect this path was parsed in.
    #[must_use]
    pub fn style(&self) -> PathStyle {
        self.style
    }

    /// The canonical forward-slash form: the wire and database representation.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.form
    }

    /// True when this path is a filesystem root (`/`, `C:/`, `//server/share`).
    #[must_use]
    pub fn is_root(&self) -> bool {
        self.form.len() == self.root_len()
    }

    /// The filesystem root this path belongs to (`/`, `C:/`, `//server/share`).
    #[must_use]
    pub fn root(&self) -> Self {
        let root = self.root_text();
        Self {
            style: self.style,
            form: root.to_string(),
        }
    }

    /// The parent directory, or `None` for a root.
    #[must_use]
    pub fn parent(&self) -> Option<Self> {
        let root_len = self.root_len();
        let index = self.form.rfind('/')?;
        if index >= root_len {
            return Some(Self {
                style: self.style,
                form: self.form[..index].to_string(),
            });
        }
        if self.is_root() {
            None
        } else {
            Some(self.root())
        }
    }

    /// The final component, or `None` for a root.
    #[must_use]
    pub fn file_name(&self) -> Option<&str> {
        if self.is_root() {
            return None;
        }
        self.form.rsplit('/').find(|part| !part.is_empty())
    }

    /// The components below the root, in order.
    #[must_use]
    pub fn segments(&self) -> Vec<&str> {
        self.tail()
            .split('/')
            .filter(|part| !part.is_empty())
            .collect()
    }

    /// Resolve a validated relative path against this directory.
    ///
    /// The relative path's components are re-validated under *this* path's dialect, so a
    /// relative path parsed on POSIX cannot smuggle a Windows-reserved name into a Windows
    /// target.
    pub fn join(&self, relative: &RootRelativePath) -> Result<Self, PathError> {
        if relative.is_root() {
            return Ok(self.clone());
        }
        for component in relative.as_str().split('/') {
            validate_component(self.style, component)?;
        }
        let form = if self.form.ends_with('/') {
            format!("{}{}", self.form, relative.as_str())
        } else {
            format!("{}/{}", self.form, relative.as_str())
        };
        Self::from_canonical(self.style, &form)
    }

    /// Append one already-validated file-name component.
    ///
    /// Used by path-confinement helpers, which know the final component's text but not that it
    /// was parsed as a [`RootRelativePath`].
    pub fn join_component(&self, name: &str) -> Result<Self, PathError> {
        if name.is_empty() {
            return Err(PathError::Empty);
        }
        if name == "." || name == ".." {
            return Err(PathError::Traversal);
        }
        if name.contains('/') || (self.style.is_windows() && name.contains('\\')) {
            return Err(PathError::InvalidCharacter {
                component: name.to_string(),
                character: '/',
            });
        }
        validate_component(self.style, name)?;
        let form = if self.form.ends_with('/') {
            format!("{}{name}", self.form)
        } else {
            format!("{}/{}", self.form, name)
        };
        Self::from_canonical(self.style, &form)
    }

    /// This path relative to `base`, if it is inside `base` (lexically).
    ///
    /// This is a syntax check only; it cannot see symlinks. For containment that follows
    /// links, use [`super::confine_read`] / [`super::confine_write`] with a
    /// [`super::PathResolver`].
    #[must_use]
    pub fn strip_prefix(&self, base: &AbsolutePath) -> Option<RootRelativePath> {
        if self.style != base.style || !same_root(self.style, self.root_text(), base.root_text()) {
            return None;
        }
        let self_segments = self.segments();
        let base_segments = base.segments();
        if self_segments.len() < base_segments.len() {
            return None;
        }
        for (outer, inner) in base_segments.iter().zip(self_segments.iter()) {
            if !same_component(self.style, outer, inner) {
                return None;
            }
        }
        let remainder = self_segments[base_segments.len()..].join("/");
        RootRelativePath::from_canonical(&remainder)
    }

    /// Lexical containment: true when `child` is this path or below it.
    ///
    /// Symlinks are invisible here by construction; use [`super::confine_read`] when the
    /// filesystem can be consulted.
    #[must_use]
    pub fn contains(&self, child: &AbsolutePath) -> bool {
        child.strip_prefix(self).is_some()
    }

    /// The comparison key used for equality and hashing.
    ///
    /// Windows: ASCII-lowercased canonical form (case-insensitive comparison).
    /// POSIX: the canonical form unchanged (case-sensitive comparison).
    #[must_use]
    pub fn comparison_key(&self) -> String {
        if self.style.is_windows() {
            self.form.to_ascii_lowercase()
        } else {
            self.form.clone()
        }
    }

    /// True when both paths name the same location in their dialect.
    #[must_use]
    pub fn is_same_path(&self, other: &AbsolutePath) -> bool {
        self == other
    }

    /// A UI string with `home` abbreviated to `~` when this path is under it.
    #[must_use]
    pub fn display_with_home(&self, home: Option<&AbsolutePath>) -> String {
        if let Some(home) = home
            && let Some(relative) = self.strip_prefix(home)
        {
            return if relative.is_root() {
                "~".to_string()
            } else if self.style.is_windows() {
                format!("~\\{}", relative.as_str().replace('/', "\\"))
            } else {
                format!("~/{}", relative.as_str())
            };
        }
        self.to_string()
    }

    fn root_len(&self) -> usize {
        match self.style {
            PathStyle::Posix => 1,
            PathStyle::Windows => {
                if self.form.starts_with("//") {
                    // //server/share — the root ends after the share.
                    let after = &self.form[2..];
                    let Some(server_end) = after.find('/') else {
                        return self.form.len();
                    };
                    let share_start = server_end + 1;
                    match after[share_start..].find('/') {
                        Some(share_end) => 2 + share_start + share_end,
                        None => self.form.len(),
                    }
                } else {
                    // `X:/` — always three characters in canonical form.
                    3
                }
            }
        }
    }

    fn root_text(&self) -> &str {
        &self.form[..self.root_len()]
    }

    fn tail(&self) -> &str {
        let tail = &self.form[self.root_len()..];
        tail.strip_prefix('/').unwrap_or(tail)
    }
}

fn render(root: &str, segments: &[String]) -> String {
    if segments.is_empty() {
        if root.ends_with('/') {
            root.to_string()
        } else {
            format!("{root}/")
        }
    } else if root.ends_with('/') {
        format!("{root}{}", segments.join("/"))
    } else {
        format!("{root}/{}", segments.join("/"))
    }
}

fn resolve_segments<'a>(
    parts: impl Iterator<Item = &'a str>,
    style: PathStyle,
) -> Result<Vec<String>, PathError> {
    let mut resolved: Vec<String> = Vec::new();
    for part in parts {
        match part {
            "" | "." => {}
            ".." => {
                if resolved.pop().is_none() {
                    return Err(PathError::EscapesRoot);
                }
            }
            _ => {
                validate_component(style, part)?;
                resolved.push(part.to_string());
            }
        }
    }
    Ok(resolved)
}

fn same_root(style: PathStyle, left: &str, right: &str) -> bool {
    if style.is_windows() {
        left.eq_ignore_ascii_case(right)
    } else {
        left == right
    }
}

fn same_component(style: PathStyle, left: &str, right: &str) -> bool {
    if style.is_windows() {
        left.eq_ignore_ascii_case(right)
    } else {
        left == right
    }
}

fn infer_style(input: &str) -> PathStyle {
    let text = input.replace('\\', "/");
    let drive_prefixed = {
        let bytes = text.as_bytes();
        bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
    };
    if text.starts_with("//") || drive_prefixed || input.starts_with(r"\\?\") {
        PathStyle::Windows
    } else {
        PathStyle::Posix
    }
}

impl PartialEq for AbsolutePath {
    fn eq(&self, other: &Self) -> bool {
        self.style == other.style && self.comparison_key() == other.comparison_key()
    }
}

impl Eq for AbsolutePath {}

impl std::hash::Hash for AbsolutePath {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.style.hash(state);
        self.comparison_key().hash(state);
    }
}

impl fmt::Display for AbsolutePath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.style.is_windows() {
            formatter.write_str(&self.form.replace('/', "\\"))
        } else {
            formatter.write_str(&self.form)
        }
    }
}

impl FromStr for AbsolutePath {
    type Err = PathError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

impl TryFrom<&str> for AbsolutePath {
    type Error = PathError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl Serialize for AbsolutePath {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for AbsolutePath {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = <String as Deserialize>::deserialize(deserializer)?;
        Self::parse(&raw).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::AbsolutePath;
    use crate::path::{PathError, PathStyle};

    fn parse(input: &str) -> AbsolutePath {
        AbsolutePath::parse(input).expect("valid absolute path")
    }

    #[test]
    fn posix_absolute_is_normalised() {
        let path = parse("/home/dev/./project//src/");
        assert_eq!(path.as_str(), "/home/dev/project/src");
        assert_eq!(path.style(), PathStyle::Posix);
        assert_eq!(path.to_string(), "/home/dev/project/src");
        assert_eq!(path.segments(), vec!["home", "dev", "project", "src"]);
        assert_eq!(path.file_name(), Some("src"));
    }

    #[test]
    fn windows_drive_letter_is_uppercased_and_separators_normalised() {
        let path = parse(r"c:\Users\Dev\project");
        assert_eq!(path.as_str(), "C:/Users/Dev/project");
        assert_eq!(path.to_string(), r"C:\Users\Dev\project");
        assert_eq!(path.segments(), vec!["Users", "Dev", "project"]);
    }

    #[test]
    fn windows_paths_compare_case_insensitively() {
        let upper = parse(r"C:\Users\Dev");
        let lower = parse("c:/users/dev");
        assert_eq!(upper, lower);
        assert!(upper.is_same_path(&lower));
        assert_eq!(upper.comparison_key(), "c:/users/dev");
    }

    #[test]
    fn posix_paths_compare_case_sensitively() {
        let upper = parse("/home/Dev");
        let lower = parse("/home/dev");
        assert_ne!(upper, lower);
    }

    #[test]
    fn unc_roots_and_children() {
        let root = parse(r"\\Server\Share");
        assert_eq!(root.as_str(), "//Server/Share");
        assert_eq!(root.to_string(), r"\\Server\Share");
        assert!(root.is_root());
        assert_eq!(root.root().as_str(), "//Server/Share");

        let child = parse(r"\\Server\Share\dir\file.txt");
        assert_eq!(child.as_str(), "//Server/Share/dir/file.txt");
        assert_eq!(child.to_string(), r"\\Server\Share\dir\file.txt");
        assert!(!child.is_root());
        assert_eq!(
            child.parent().expect("parent").as_str(),
            "//Server/Share/dir"
        );
        assert_eq!(
            child
                .parent()
                .expect("parent")
                .parent()
                .expect("root")
                .as_str(),
            "//Server/Share"
        );
        assert!(root.contains(&child));
    }

    #[test]
    fn incomplete_unc_is_refused() {
        assert!(matches!(
            AbsolutePath::parse(r"\\server"),
            Err(PathError::UncIncomplete)
        ));
        assert!(matches!(
            AbsolutePath::parse(r"\\server\"),
            Err(PathError::UncIncomplete)
        ));
    }

    #[test]
    fn dot_dot_is_resolved_and_cannot_escape() {
        assert_eq!(parse("/a/b/../c").as_str(), "/a/c");
        assert_eq!(parse(r"C:\a\b\..\c").as_str(), "C:/a/c");
        assert!(matches!(
            AbsolutePath::parse("/../etc"),
            Err(PathError::EscapesRoot)
        ));
        assert!(matches!(
            AbsolutePath::parse(r"C:\..\Windows"),
            Err(PathError::EscapesRoot)
        ));
        assert!(matches!(
            AbsolutePath::parse(r"\\server\share\..\x"),
            Err(PathError::EscapesRoot)
        ));
    }

    #[test]
    fn relative_and_drive_relative_are_not_absolute() {
        for input in ["a/b", "./a", "~", r"a\b", "C:", "C:foo", r"\rooted"] {
            assert!(
                AbsolutePath::parse(input).is_err(),
                "{input:?} must not be absolute"
            );
        }
    }

    #[test]
    fn verbatim_prefixes_are_normalised_away() {
        assert_eq!(parse(r"\\?\C:\Users\Dev").as_str(), "C:/Users/Dev");
        assert_eq!(
            parse(r"\\?\UNC\server\share\x").as_str(),
            "//server/share/x"
        );
        assert!(matches!(
            AbsolutePath::parse(r"\\.\PhysicalDrive0"),
            Err(PathError::Unsupported { .. })
        ));
    }

    #[test]
    fn roots_are_their_own_root_and_have_no_parent() {
        for input in ["/", "C:/", r"C:\", r"\\server\share"] {
            let root = parse(input);
            assert!(root.is_root(), "{input:?}");
            assert_eq!(root.root(), root);
            assert_eq!(root.parent(), None);
            assert_eq!(root.file_name(), None);
        }
    }

    #[test]
    fn join_and_strip_prefix_round_trip() {
        let root = parse(r"C:\Users\Dev\project");
        let relative = "src/main.rs".parse().expect("relative");
        let joined = root.join(&relative).expect("join");
        assert_eq!(joined.as_str(), "C:/Users/Dev/project/src/main.rs");
        assert_eq!(joined.strip_prefix(&root).expect("strip"), relative);
        assert!(root.contains(&joined));
    }

    #[test]
    fn contains_is_component_aware() {
        let root = parse("/srv/proj");
        assert!(root.contains(&root));
        assert!(root.contains(&parse("/srv/proj/a")));
        assert!(!root.contains(&parse("/srv/project")));
        assert!(!root.contains(&parse("/srv")));
    }

    #[test]
    fn display_with_home_abbreviates() {
        let home = parse(r"C:\Users\dev");
        assert_eq!(
            parse(r"C:\Users\dev\file.txt").display_with_home(Some(&home)),
            r"~\file.txt"
        );
        assert_eq!(parse(r"C:\Users\dev").display_with_home(Some(&home)), "~");
        assert_eq!(
            parse(r"D:\other").display_with_home(Some(&home)),
            r"D:\other"
        );
        assert_eq!(parse(r"D:\other").display_with_home(None), r"D:\other");
    }

    #[test]
    fn serde_is_a_canonical_string_and_fails_closed() {
        let path = parse(r"C:\Users\Dev");
        let json = serde_json::to_string(&path).expect("serialise");
        assert_eq!(json, "\"C:/Users/Dev\"");
        let parsed: AbsolutePath = serde_json::from_str(&json).expect("deserialise");
        assert_eq!(parsed, path);
        assert!(serde_json::from_str::<AbsolutePath>("\"relative/path\"").is_err());
        assert!(serde_json::from_str::<AbsolutePath>("\"/has\\u0000nul\"").is_err());
    }
}
