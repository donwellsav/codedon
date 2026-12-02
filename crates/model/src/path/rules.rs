//! Component-level path rules for the two dialects.
//!
//! These functions are the single place the Windows-specific refusals live, so the absolute
//! and relative path parsers cannot disagree about them.

use super::PathError;

/// Longest path text this model represents, in characters.
///
/// Chosen well above `MAX_PATH` (260) so long paths are representable, and far below the
/// extended-length ceiling (32,767 UTF-16 units) so the canonical string stays a sane size
/// for JSON. A path over this limit is [`PathError::TooLong`], not truncated.
pub const MAX_PATH_TEXT: usize = 32_767;

/// Windows device names that are reserved in *every* directory, with or without an extension.
const WINDOWS_RESERVED_STEMS: &[&str] = &[
    "con", "prn", "aux", "nul", "conin$", "conout$", "com1", "com2", "com3", "com4", "com5",
    "com6", "com7", "com8", "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8",
    "lpt9",
];

/// Characters Win32 forbids in a file name component (besides control characters).
const WINDOWS_INVALID_CHARACTERS: &[char] = &['<', '>', ':', '"', '|', '?', '*'];

pub(crate) fn validate_component(
    style: super::PathStyle,
    component: &str,
) -> Result<(), PathError> {
    if component.is_empty() {
        return Ok(());
    }
    match style {
        super::PathStyle::Posix => Ok(()),
        super::PathStyle::Windows => validate_windows_component(component),
    }
}

fn validate_windows_component(component: &str) -> Result<(), PathError> {
    if component.ends_with('.') || component.ends_with(' ') {
        return Err(PathError::TrailingDotOrSpace {
            component: component.to_string(),
        });
    }
    for character in component.chars() {
        let forbidden = character.is_control() || WINDOWS_INVALID_CHARACTERS.contains(&character);
        if forbidden {
            return Err(PathError::InvalidCharacter {
                component: component.to_string(),
                character,
            });
        }
    }
    // Win32 reserves the device name in *any* directory and with any extension:
    // `CON`, `CON.txt`, `con.tar.gz` all name the console.
    let stem = component
        .split('.')
        .next()
        .unwrap_or(component)
        .to_ascii_lowercase();
    if WINDOWS_RESERVED_STEMS.contains(&stem.as_str()) {
        return Err(PathError::ReservedName {
            component: component.to_string(),
        });
    }
    Ok(())
}

pub(crate) fn is_drive_letter(character: char) -> bool {
    character.is_ascii_alphabetic()
}

#[cfg(test)]
mod tests {
    use super::{PathError, validate_component};
    use crate::path::PathStyle;

    #[test]
    fn windows_reserved_names_are_refused_at_any_extension() {
        for component in [
            "CON",
            "con",
            "Con",
            "PRN",
            "AUX",
            "NUL",
            "COM1",
            "com9",
            "LPT1",
            "CON.txt",
            "con.tar.gz",
            "CONIN$",
            "CONOUT$",
        ] {
            assert!(
                matches!(
                    validate_component(PathStyle::Windows, component),
                    Err(PathError::ReservedName { .. })
                ),
                "{component} must be reserved"
            );
        }
        assert!(validate_component(PathStyle::Windows, "console.txt").is_ok());
        assert!(validate_component(PathStyle::Windows, "COM10").is_ok());
        assert!(validate_component(PathStyle::Windows, "com0").is_ok());
    }

    #[test]
    fn posix_has_no_reserved_names() {
        assert!(validate_component(PathStyle::Posix, "CON").is_ok());
        assert!(validate_component(PathStyle::Posix, "con.txt").is_ok());
        assert!(validate_component(PathStyle::Posix, "name.").is_ok());
        assert!(validate_component(PathStyle::Posix, "name ").is_ok());
        assert!(validate_component(PathStyle::Posix, "a:b").is_ok());
    }

    #[test]
    fn windows_trailing_dot_and_space_are_refused() {
        for component in ["name.", "name ", "name. ", "name .."] {
            assert!(
                matches!(
                    validate_component(PathStyle::Windows, component),
                    Err(PathError::TrailingDotOrSpace { .. })
                ),
                "{component:?} must be refused"
            );
        }
        assert!(validate_component(PathStyle::Windows, "name.txt").is_ok());
    }

    #[test]
    fn windows_invalid_characters_are_refused() {
        for component in ["a<b", "a>b", "a:b", "a\"b", "a|b", "a?b", "a*b", "a\u{1}b"] {
            assert!(
                matches!(
                    validate_component(PathStyle::Windows, component),
                    Err(PathError::InvalidCharacter { .. })
                ),
                "{component:?} must be refused"
            );
        }
        assert!(validate_component(PathStyle::Windows, "a_b-c+d;e").is_ok());
    }
}
