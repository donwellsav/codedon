//! Root-relative paths: the only path shape a file request may carry.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::AbsolutePath;
use super::PathError;
use super::rules::{MAX_PATH_TEXT, validate_component};
use super::style::{PathStyle, host_style};

/// A path relative to a workspace root.
///
/// The canonical form is forward-slash separated with no leading separator; the empty string
/// is the root itself (`is_root`). `..` is never representable: a relative path is refused at
/// parse time, so containment is a property of the type rather than a check every handler has
/// to remember.
///
/// `Display` renders the root as `.` (so messages read `./src` rather than `/src`); the JSON
/// form is the canonical string, and the root is `""` on the wire.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct RootRelativePath(String);

impl RootRelativePath {
    /// The root directory itself (the empty relative path).
    #[must_use]
    pub fn root() -> Self {
        Self(String::new())
    }

    /// Parse a relative path in the host's dialect.
    pub fn parse(input: &str) -> Result<Self, PathError> {
        Self::parse_with_style(input, host_style())
    }

    /// Parse a relative path in an explicit dialect.
    ///
    /// Both `/` and (on Windows) `\` are accepted as separators; `.` segments are dropped and
    /// empty segments are collapsed. Absolute input, drive prefixes and any `..` are refused.
    pub fn parse_with_style(input: &str, style: PathStyle) -> Result<Self, PathError> {
        if input.contains('\0') {
            return Err(PathError::Nul);
        }
        if input.chars().count() > MAX_PATH_TEXT {
            return Err(PathError::TooLong { max: MAX_PATH_TEXT });
        }
        let text = if style.is_windows() {
            input.replace('\\', "/")
        } else {
            input.to_string()
        };
        let text = text.trim();
        if text.is_empty() || text == "." {
            return Ok(Self::root());
        }
        if text.starts_with('/') {
            return Err(PathError::NotRelative);
        }
        let mut segments: Vec<&str> = Vec::new();
        for part in text.split('/') {
            match part {
                "" | "." => {}
                ".." => return Err(PathError::Traversal),
                _ => {
                    validate_component(style, part)?;
                    segments.push(part);
                }
            }
        }
        Self::from_canonical(&segments.join("/")).ok_or(PathError::Traversal)
    }

    /// Build from an already-normalised canonical form.
    ///
    /// Used by [`AbsolutePath::strip_prefix`], whose components were validated when the
    /// absolute path was parsed. Returns `None` for anything that is not a canonical relative
    /// path (leading separator, empty interior component, `..`, NUL, over-long).
    pub(crate) fn from_canonical(form: &str) -> Option<Self> {
        if form.chars().count() > MAX_PATH_TEXT || form.contains('\0') {
            return None;
        }
        if form.is_empty() {
            return Some(Self::root());
        }
        if form.starts_with('/') {
            return None;
        }
        for part in form.split('/') {
            if part.is_empty() || part == "." || part == ".." {
                return None;
            }
        }
        Some(Self(form.to_string()))
    }

    /// The canonical string (empty for the root).
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// True when this is the root directory itself.
    #[must_use]
    pub fn is_root(&self) -> bool {
        self.0.is_empty()
    }

    /// The components, in order (empty for the root).
    #[must_use]
    pub fn segments(&self) -> Vec<&str> {
        if self.is_root() {
            Vec::new()
        } else {
            self.0.split('/').collect()
        }
    }

    /// The parent relative path (`None` for the root).
    #[must_use]
    pub fn parent(&self) -> Option<Self> {
        if self.is_root() {
            return None;
        }
        match self.0.rfind('/') {
            Some(index) => Self::from_canonical(&self.0[..index]),
            None => Some(Self::root()),
        }
    }

    /// The final component (`None` for the root).
    #[must_use]
    pub fn file_name(&self) -> Option<&str> {
        if self.is_root() {
            None
        } else {
            self.0.rsplit('/').next()
        }
    }

    /// Append a relative path.
    pub fn join(&self, other: &RootRelativePath) -> Result<Self, PathError> {
        if other.is_root() {
            return Ok(self.clone());
        }
        let form = if self.is_root() {
            other.0.clone()
        } else {
            format!("{}/{}", self.0, other.0)
        };
        Self::from_canonical(&form).ok_or(PathError::Traversal)
    }

    /// This path relative to `base`, if it is inside `base`.
    #[must_use]
    pub fn strip_prefix(&self, base: &RootRelativePath) -> Option<Self> {
        if base.is_root() {
            return Some(self.clone());
        }
        let self_segments = self.segments();
        let base_segments = base.segments();
        if self_segments.len() < base_segments.len() {
            return None;
        }
        for (outer, inner) in base_segments.iter().zip(self_segments.iter()) {
            if outer != inner {
                return None;
            }
        }
        Self::from_canonical(&self_segments[base_segments.len()..].join("/"))
    }

    /// Resolve against an absolute root.
    pub fn to_absolute(&self, root: &AbsolutePath) -> Result<AbsolutePath, PathError> {
        root.join(self)
    }
}

impl fmt::Display for RootRelativePath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_root() {
            formatter.write_str(".")
        } else {
            formatter.write_str(&self.0)
        }
    }
}

impl FromStr for RootRelativePath {
    type Err = PathError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

impl TryFrom<&str> for RootRelativePath {
    type Error = PathError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl Serialize for RootRelativePath {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for RootRelativePath {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = <String as Deserialize>::deserialize(deserializer)?;
        Self::parse(&raw).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::RootRelativePath;
    use crate::path::{AbsolutePath, PathError, PathStyle};

    fn parse(input: &str) -> RootRelativePath {
        RootRelativePath::parse_with_style(input, PathStyle::Posix).expect("valid relative path")
    }

    #[test]
    fn normalises_separators_and_dot_segments() {
        assert_eq!(parse("./src//main.rs/").as_str(), "src/main.rs");
        assert_eq!(parse("src/./main.rs").as_str(), "src/main.rs");
        assert_eq!(parse("").as_str(), "");
        assert_eq!(parse(".").as_str(), "");
        assert_eq!(parse("src/main.rs").segments(), vec!["src", "main.rs"]);
    }

    #[test]
    fn windows_separators_are_accepted_but_reserved_names_are_not() {
        let path =
            RootRelativePath::parse_with_style(r"src\main.rs", PathStyle::Windows).expect("valid");
        assert_eq!(path.as_str(), "src/main.rs");
        assert!(RootRelativePath::parse_with_style(r"src\CON.txt", PathStyle::Windows).is_err());
        assert!(RootRelativePath::parse_with_style("src/CON", PathStyle::Windows).is_err());
        assert!(RootRelativePath::parse_with_style(r"src\nul ", PathStyle::Windows).is_err());
        // The same component is a normal POSIX file name.
        assert!(RootRelativePath::parse_with_style("src/CON", PathStyle::Posix).is_ok());
    }

    #[test]
    fn traversal_and_absolute_input_are_refused() {
        for input in ["..", "a/../b", "../a", "a/.."] {
            assert!(
                matches!(
                    RootRelativePath::parse_with_style(input, PathStyle::Posix),
                    Err(PathError::Traversal)
                ),
                "{input:?} must be refused as traversal"
            );
        }
        for input in ["/etc/passwd", "/"] {
            assert!(
                matches!(
                    RootRelativePath::parse_with_style(input, PathStyle::Posix),
                    Err(PathError::NotRelative)
                ),
                "{input:?} must be refused as absolute"
            );
        }
        assert!(matches!(
            RootRelativePath::parse_with_style(r"\rooted", PathStyle::Windows),
            Err(PathError::NotRelative)
        ));
        assert!(matches!(
            RootRelativePath::parse_with_style("\u{0}a", PathStyle::Posix),
            Err(PathError::Nul)
        ));
    }

    #[test]
    fn root_has_no_parent_or_name_and_renders_as_dot() {
        let root = RootRelativePath::root();
        assert!(root.is_root());
        assert_eq!(root.parent(), None);
        assert_eq!(root.file_name(), None);
        assert_eq!(root.to_string(), ".");
        assert_eq!(root.segments(), Vec::<&str>::new());
    }

    #[test]
    fn parent_and_file_name() {
        let path = parse("src/bin/main.rs");
        assert_eq!(path.parent().expect("parent").as_str(), "src/bin");
        assert_eq!(path.file_name(), Some("main.rs"));
        assert_eq!(parse("src").parent().expect("parent").as_str(), "");
        assert_eq!(parse("src").parent().expect("parent").to_string(), ".");
    }

    #[test]
    fn join_and_strip_prefix_round_trip() {
        let base = parse("src");
        let child = parse("bin/main.rs");
        let joined = base.join(&child).expect("join");
        assert_eq!(joined.as_str(), "src/bin/main.rs");
        assert_eq!(joined.strip_prefix(&base), Some(child));
        assert_eq!(
            joined.strip_prefix(&RootRelativePath::root()),
            Some(joined.clone())
        );
        assert_eq!(parse("src").strip_prefix(&parse("src/bin")), None);
    }

    #[test]
    fn resolves_against_an_absolute_root() {
        let root = AbsolutePath::parse("/srv/proj").expect("absolute");
        let path = parse("src/main.rs");
        let absolute = path.to_absolute(&root).expect("absolute");
        assert_eq!(absolute.as_str(), "/srv/proj/src/main.rs");
    }

    #[test]
    fn serde_round_trip_uses_the_canonical_string() {
        let path = parse("src/main.rs");
        let json = serde_json::to_string(&path).expect("serialise");
        assert_eq!(json, "\"src/main.rs\"");
        let parsed: RootRelativePath = serde_json::from_str(&json).expect("deserialise");
        assert_eq!(parsed, path);
        let root = RootRelativePath::root();
        assert_eq!(serde_json::to_string(&root).expect("serialise"), "\"\"");
        assert!(serde_json::from_str::<RootRelativePath>("\"../escape\"").is_err());
        assert!(serde_json::from_str::<RootRelativePath>("\"/absolute\"").is_err());
    }
}
