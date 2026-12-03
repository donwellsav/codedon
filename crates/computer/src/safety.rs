//! Safety policy shared by every driver and enforced again by the engine.
//!
//! The rules are deliberately simple data, not heuristics:
//!
//! * a bounded password-manager name list (a target that looks like a credential store is refused
//!   for every tier, including screenshots and trees);
//! * an elevated or inaccessible process is refused (a medium-integrity agent cannot drive it, and
//!   pretending otherwise invites a UIPI failure at the worst time);
//! * tier T2 raw input requires explicit consent, an already-foreground target and a bounded key
//!   vocabulary; the operating system's own shortcuts (`Alt+F4`, `Alt+Tab`, `Ctrl+Esc`,
//!   `Ctrl+Shift+Esc`, `Alt+Space`, …) are refused because they act on the session, not the app.
//!
//! The lists are `const` on purpose: the UI shows the same names, the docs quote them and a test
//! pins them.

use crate::{Error, KeyRequest, MAX_KEYS, Modifier, TextRequest, WindowInfo};

/// The bounded password-manager executable-name list (lower-case, without `.exe`).
///
/// A match is the executable stem equal to one of these names, or a stem that starts with one of
/// the unambiguous product names (`keepassxc`, `bitwarden`, …). This is a screenshot/privacy rule,
/// not a claim that the list is complete: an unknown manager is not detected, and the UI says so.
pub const PASSWORD_MANAGER_NAMES: &[&str] = &[
    "1password",
    "1passwordcli",
    "agilebits",
    "bitwarden",
    "dashlane",
    "enpass",
    "keepass",
    "keepass2",
    "keepassxc",
    "keeper",
    "keeperpasswordmanager",
    "lastpass",
    "nordpass",
    "onepassword",
    "passbolt",
    "passwordmanager",
    "protonpass",
    "roboform",
    "safeincloud",
    "stickypassword",
    "truekey",
    "zoho vault",
];

/// True when a process executable name is on the bounded password-manager list.
#[must_use]
pub fn is_password_manager(process_name: &str) -> bool {
    let lower = process_name.to_ascii_lowercase();
    let stem = lower.strip_suffix(".exe").unwrap_or(lower.as_str()).trim();
    PASSWORD_MANAGER_NAMES.iter().any(|name| {
        stem == *name
            || stem.starts_with(&format!("{name} "))
            || stem.starts_with(&format!("{name}-"))
            || stem.starts_with(&format!("{name}_"))
    })
}

/// True when a macOS bundle identifier names one of the bounded password managers.
///
/// macOS attributes a target by its bundle identifier (`com.1password.1password`,
/// `com.bitwarden.desktop`, …), not by an `.exe` stem, so the Windows list is matched against each
/// dotted bundle segment instead. The list is the same one (one place for the policy); a segment
/// matches when it is a listed name or starts with it. Like [`is_password_manager`], an unknown
/// manager is not detected and the UI says so.
#[must_use]
pub fn is_password_manager_bundle(bundle_id: &str) -> bool {
    let lower = bundle_id.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    lower.split('.').any(|segment| {
        PASSWORD_MANAGER_NAMES
            .iter()
            .any(|name| segment == *name || segment.starts_with(name))
    })
}

/// The refusal a target carries, if any. This is the **one** place the target policy lives; the
/// Windows driver and the fake driver both call it, and the engine calls it again on the listed
/// window before an action.
pub fn check_target(window: &WindowInfo) -> Result<(), Error> {
    if window.password_manager {
        return Err(Error::Refused {
            code: "password_manager",
            reason: format!(
                "`{}` is on the bounded password-manager list; screenshots, trees and actions on \
                 credential stores are refused",
                window.process_name
            ),
        });
    }
    if !window.accessible {
        return Err(Error::Refused {
            code: "inaccessible",
            reason: format!(
                "the process `{}` could not be opened for query (protected, higher integrity or \
                 already gone); an inaccessible target is refused",
                window.process_name
            ),
        });
    }
    if window.elevated {
        return Err(Error::Refused {
            code: "elevated",
            reason: format!(
                "`{}` is running elevated (or its token could not be queried); this build refuses \
                 elevated targets rather than failing later behind UIPI",
                window.process_name
            ),
        });
    }
    Ok(())
}

/// The maximum length of one key name in a T2 request.
pub const MAX_KEY_NAME_LEN: usize = 12;

/// The virtual-key code for a bounded key name (Windows VK values, platform-independent data).
///
/// Only this vocabulary is accepted. Unknown names are refused by [`validate_keys`]; the driver
/// never converts an arbitrary name into a raw virtual key.
#[must_use]
pub fn virtual_key(name: &str) -> Option<u16> {
    let lower = name.trim().to_ascii_lowercase();
    let single = lower.chars().next()?;
    if lower.chars().count() == 1 {
        if single.is_ascii_alphabetic() {
            return Some(u16::from(single.to_ascii_uppercase() as u8));
        }
        if single.is_ascii_digit() {
            return Some(u16::from(single as u8));
        }
        return None;
    }
    let code = match lower.as_str() {
        "enter" | "return" => 0x0D,
        "tab" => 0x09,
        "escape" | "esc" => 0x1B,
        "space" => 0x20,
        "backspace" => 0x08,
        "delete" | "del" => 0x2E,
        "insert" | "ins" => 0x2D,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" | "pgup" => 0x21,
        "pagedown" | "pgdn" => 0x22,
        "left" | "arrowleft" => 0x25,
        "up" | "arrowup" => 0x26,
        "right" | "arrowright" => 0x27,
        "down" | "arrowdown" => 0x28,
        _ => {
            let function = lower
                .strip_prefix('f')
                .and_then(|number| number.parse::<u16>().ok())?;
            if (1..=24).contains(&function) {
                return Some(0x70 + function - 1);
            }
            return None;
        }
    };
    Some(code)
}

/// Why a key request is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyRefusal {
    /// The key name is not in the bounded vocabulary.
    UnknownKey {
        /// The offending name.
        name: String,
    },
    /// Too many keys were requested.
    TooManyKeys,
    /// A system shortcut was requested.
    SystemShortcut {
        /// The shortcut, in readable form (`alt+f4`).
        shortcut: String,
    },
    /// The target is not focused.
    NoFocus,
}

impl KeyRefusal {
    /// The human reason.
    #[must_use]
    pub fn reason(&self) -> String {
        match self {
            Self::UnknownKey { name } => format!(
                "`{name}` is not in the bounded key vocabulary (letters, digits, enter, tab, \
                 escape, space, backspace, delete, insert, home, end, pageup, pagedown, arrows and \
                 F1–F24)"
            ),
            Self::TooManyKeys => format!("at most {MAX_KEYS} keys may be pressed in one request"),
            Self::SystemShortcut { shortcut } => format!(
                "`{shortcut}` is a system shortcut; it acts on the Windows session rather than on \
                 the app and is refused"
            ),
            Self::NoFocus => {
                "the target window is not the foreground window; raw input never steals focus"
                    .into()
            }
        }
    }
}

/// Validate the key vocabulary and the system-shortcut policy. Returns the readable shortcut name
/// when the combination is refused.
#[must_use]
pub fn blocked_shortcut(modifiers: &[Modifier], keys: &[String]) -> Option<String> {
    let mut names: Vec<&str> = Vec::new();
    if modifiers.contains(&Modifier::Alt) {
        names.push("alt");
    }
    if modifiers.contains(&Modifier::Control) {
        names.push("ctrl");
    }
    if modifiers.contains(&Modifier::Shift) {
        names.push("shift");
    }
    for key in keys {
        let lower = key.trim().to_ascii_lowercase();
        let mut combo = names.clone();
        combo.sort_unstable();
        let spelled = format!("{}+{}", combo.join("+"), lower);
        let combos: &[&str] = match lower.as_str() {
            "f4" => &["alt+f4"],
            "tab" => &["alt+tab", "alt+shift+tab", "ctrl+alt+tab"],
            "escape" | "esc" => &["alt+escape", "ctrl+escape", "ctrl+shift+escape"],
            "space" => &["alt+space"],
            "delete" | "del" => &["ctrl+alt+delete"],
            "f12" => &["ctrl+shift+f12"],
            _ => &[],
        };
        for candidate in combos {
            if combo_contains(candidate, &spelled) {
                return Some((*candidate).to_string());
            }
        }
    }
    None
}

fn combo_contains(candidate: &str, spelled: &str) -> bool {
    // `candidate` is a canonical sorted combo; `spelled` is the sorted modifier prefix plus the
    // lower-case key. A requested combo matches when it has exactly the candidate's keys.
    candidate == spelled
}

/// Validate a T2 key request (vocabulary, caps and the system-shortcut policy).
pub fn validate_keys(request: &KeyRequest) -> Result<(), KeyRefusal> {
    if request.keys.is_empty() || request.keys.len() > crate::MAX_KEYS {
        return Err(KeyRefusal::TooManyKeys);
    }
    for key in &request.keys {
        if key.trim().is_empty() || key.len() > MAX_KEY_NAME_LEN || virtual_key(key).is_none() {
            return Err(KeyRefusal::UnknownKey { name: key.clone() });
        }
    }
    if let Some(shortcut) = blocked_shortcut(&request.modifiers, &request.keys) {
        return Err(KeyRefusal::SystemShortcut { shortcut });
    }
    Ok(())
}

/// The maximum length, in characters, of one T2 text request.
pub const MAX_TEXT_CHARS: usize = 1024;

/// Validate a T2 text request: bounded length, no NUL or control characters other than newline and
/// tab, and the consent flag.
pub fn validate_text(request: &TextRequest) -> Result<(), Error> {
    if !request.consent {
        return Err(Error::ConsentRequired);
    }
    if request.text.len() > crate::MAX_TEXT_BYTES {
        return Err(Error::Refused {
            code: "text_too_large",
            reason: format!(
                "the text is {} bytes; one type request is capped at {} bytes",
                request.text.len(),
                crate::MAX_TEXT_BYTES
            ),
        });
    }
    if request.text.chars().count() > MAX_TEXT_CHARS {
        return Err(Error::Refused {
            code: "text_too_large",
            reason: format!(
                "the text is {} characters; one type request is capped at {MAX_TEXT_CHARS}",
                request.text.chars().count()
            ),
        });
    }
    if request.text.contains('\0') {
        return Err(Error::Refused {
            code: "text_invalid",
            reason: "the text contains a NUL character".into(),
        });
    }
    if let Some(control) = request
        .text
        .chars()
        .find(|character| character.is_control() && *character != '\n' && *character != '\t')
    {
        return Err(Error::Refused {
            code: "text_invalid",
            reason: format!(
                "the text contains the control character U+{:04X}",
                u32::from(control)
            ),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        KeyRefusal, Modifier, PASSWORD_MANAGER_NAMES, blocked_shortcut, is_password_manager,
        validate_keys, validate_text, virtual_key,
    };
    use crate::{KeyRequest, TextRequest};

    fn window(name: &str) -> crate::WindowInfo {
        crate::WindowInfo {
            window_id: 1,
            pid: 1,
            process_name: name.into(),
            title: String::new(),
            class_name: String::new(),
            bounds: crate::Bounds::default(),
            visible: true,
            elevated: false,
            accessible: true,
            password_manager: is_password_manager(name),
        }
    }

    #[test]
    fn the_password_manager_list_is_bounded_and_matches_the_listed_names() {
        assert!(PASSWORD_MANAGER_NAMES.len() >= 15);
        assert!(is_password_manager("KeePass.exe"));
        assert!(is_password_manager("KeePassXC.exe"));
        assert!(is_password_manager("1Password.exe"));
        assert!(is_password_manager("Bitwarden.exe"));
        assert!(!is_password_manager("notepad.exe"));
        assert!(!is_password_manager("explorer.exe"));
        // The policy is a refusal for every tier, not just input.
        let error = super::check_target(&window("KeePass.exe")).expect_err("refused");
        assert_eq!(error.code(), "password_manager");
    }

    #[test]
    fn macos_bundle_identifiers_match_the_same_bounded_list() {
        // The list is one place for the policy; this pins the identity half macOS needs.
        assert!(super::is_password_manager_bundle("com.1password.1password"));
        assert!(super::is_password_manager_bundle("com.bitwarden.desktop"));
        assert!(super::is_password_manager_bundle(
            "com.agilebits.onepassword7"
        ));
        assert!(super::is_password_manager_bundle("org.keepassxc.keepassxc"));
        assert!(super::is_password_manager_bundle("com.lastpass.LastPass"));
        assert!(!super::is_password_manager_bundle("com.apple.Safari"));
        assert!(!super::is_password_manager_bundle("com.microsoft.VSCode"));
        assert!(!super::is_password_manager_bundle(""));
    }

    #[test]
    fn elevated_and_inaccessible_targets_are_refused() {
        let mut elevated = window("admin.exe");
        elevated.elevated = true;
        assert_eq!(
            super::check_target(&elevated).expect_err("refused").code(),
            "elevated"
        );
        let mut inaccessible = window("protected.exe");
        inaccessible.accessible = false;
        assert_eq!(
            super::check_target(&inaccessible)
                .expect_err("refused")
                .code(),
            "inaccessible"
        );
        assert!(super::check_target(&window("notepad.exe")).is_ok());
    }

    #[test]
    fn the_key_vocabulary_is_bounded() {
        assert_eq!(virtual_key("a"), Some(0x41));
        assert_eq!(virtual_key("Z"), Some(0x5A));
        assert_eq!(virtual_key("7"), Some(0x37));
        assert_eq!(virtual_key("enter"), Some(0x0D));
        assert_eq!(virtual_key("F24"), Some(0x87));
        assert_eq!(virtual_key("F25"), None);
        assert_eq!(virtual_key("volume_down"), None);
        assert_eq!(virtual_key("sleep"), None);
        assert_eq!(virtual_key("a very long name"), None);
    }

    #[test]
    fn system_shortcuts_are_refused() {
        for (modifiers, key, expected) in [
            (vec![Modifier::Alt], "f4", Some("alt+f4")),
            (vec![Modifier::Alt], "tab", Some("alt+tab")),
            (vec![Modifier::Control], "escape", Some("ctrl+escape")),
            (
                vec![Modifier::Control, Modifier::Shift],
                "escape",
                Some("ctrl+shift+escape"),
            ),
            (vec![Modifier::Alt], "space", Some("alt+space")),
        ] {
            let request = KeyRequest {
                window: 1,
                modifiers,
                keys: vec![key.to_string()],
                consent: true,
            };
            match validate_keys(&request) {
                Err(KeyRefusal::SystemShortcut { shortcut }) => {
                    assert_eq!(shortcut, expected.expect("expected shortcut"))
                }
                other => panic!("{key}: expected a system-shortcut refusal, got {other:?}"),
            }
        }
        assert!(matches!(
            validate_keys(&KeyRequest {
                window: 1,
                modifiers: vec![],
                keys: vec!["enter".into()],
                consent: true,
            }),
            Ok(())
        ));
        assert!(matches!(
            validate_keys(&KeyRequest {
                window: 1,
                modifiers: vec![],
                keys: vec!["sleep".into()],
                consent: true,
            }),
            Err(KeyRefusal::UnknownKey { .. })
        ));
    }

    #[test]
    fn blocked_shortcut_is_case_insensitive() {
        assert_eq!(
            blocked_shortcut(&[Modifier::Alt], &["F4".to_string()]).as_deref(),
            Some("alt+f4")
        );
    }

    #[test]
    fn text_requires_consent_and_refuses_control_characters() {
        let request = TextRequest {
            window: 1,
            text: "hello".into(),
            element: None,
            submit: false,
            consent: false,
        };
        assert_eq!(
            super::validate_text(&request).expect_err("consent").code(),
            "computer_consent_required"
        );
        let consented = TextRequest {
            consent: true,
            ..request
        };
        assert!(validate_text(&consented).is_ok());
        let with_nul = TextRequest {
            text: "a\0b".into(),
            ..consented.clone()
        };
        assert_eq!(
            super::validate_text(&with_nul).expect_err("nul").code(),
            "text_invalid"
        );
        let with_bell = TextRequest {
            text: "a\u{7}b".into(),
            ..consented
        };
        assert_eq!(
            super::validate_text(&with_bell).expect_err("bell").code(),
            "text_invalid"
        );
    }
}
