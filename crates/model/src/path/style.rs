//! Path style: which platform's syntax and rules a path follows.

use serde::{Deserialize, Serialize};

/// The platform path dialect a path is interpreted in.
///
/// Style is a *property of the path value*, not of the process: a Windows path parses the
/// same way on macOS (syntax-driven), which is what makes the contract goldens and the
/// generated bindings deterministic across platforms. Only `Display`/`FromStr` without an
/// explicit style consult the host (via [`host_style`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PathStyle {
    /// POSIX: `/`-separated, case-sensitive, no reserved names.
    Posix,
    /// Windows: drive or UNC rooted, `\` and `/` both accepted as separators,
    /// case-insensitive comparison, reserved names and trailing dot/space refused.
    Windows,
}

impl PathStyle {
    /// The separator this style displays.
    #[must_use]
    pub const fn separator(self) -> char {
        match self {
            Self::Posix => '/',
            Self::Windows => '\\',
        }
    }

    /// True for the Windows dialect.
    #[must_use]
    pub const fn is_windows(self) -> bool {
        matches!(self, Self::Windows)
    }
}

/// The style of the host this code is running on.
///
/// Used only where a path arrives without a style (form input, a wire field that must be
/// validated against the local filesystem). The contract types themselves never depend on
/// the host for their bytes.
#[must_use]
pub const fn host_style() -> PathStyle {
    if cfg!(windows) {
        PathStyle::Windows
    } else {
        PathStyle::Posix
    }
}

#[cfg(test)]
mod tests {
    use super::{PathStyle, host_style};

    #[test]
    fn host_style_matches_the_platform() {
        if cfg!(windows) {
            assert_eq!(host_style(), PathStyle::Windows);
            assert_eq!(host_style().separator(), '\\');
        } else {
            assert_eq!(host_style(), PathStyle::Posix);
            assert_eq!(host_style().separator(), '/');
        }
    }

    #[test]
    fn style_serialises_as_a_snake_case_string() {
        assert_eq!(
            serde_json::to_string(&PathStyle::Windows).expect("serialise"),
            "\"windows\""
        );
        assert_eq!(
            serde_json::to_string(&PathStyle::Posix).expect("serialise"),
            "\"posix\""
        );
    }
}
