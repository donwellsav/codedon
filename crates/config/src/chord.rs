//! The chord grammar, the platform display/accelerator forms, and the W3C physical code.
//!
//! The file form is one canonical string (research §5.2):
//!
//! ```text
//! chord    := (modifier "+")+ key  |  "[" Code "]"
//! sequence := chord (" " chord)*
//! modifier := Ctrl | Alt | Shift | Meta | Mod        (case-insensitive on read)
//! key      := single printable ASCII (not "-", "+" or whitespace) | named key | F1..F24
//! ```
//!
//! `Mod` is resolved at *match* time (`Meta` on macOS, `Ctrl` on Windows) so a keymap file is
//! cross-platform. The physical identity is a W3C [`Code`]; a logical binding such as `Mod+P`
//! accepts either `event.key == "p"` or `event.code == "KeyP"`, which is what makes a QWERTZ or
//! AZERTY user press what their keycaps say (research §5.2). `[KeyP]` is the physical-only form.

use serde::Serialize;
use std::fmt;

use keyboard_types::Code;

/// The host platform, for `Mod` resolution and display/accelerator strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    /// Windows (`Mod` = Ctrl; display `Ctrl+Shift+P`).
    Windows,
    /// macOS (`Mod` = Meta; display `⇧⌘P`).
    Macos,
    /// Linux (`Mod` = Ctrl; display `Ctrl+Shift+P`).
    Linux,
}

impl Platform {
    /// The platform this build runs on.
    #[must_use]
    pub const fn current() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self::Macos
        }
        #[cfg(target_os = "windows")]
        {
            Self::Windows
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            Self::Linux
        }
    }

    /// The `Mod` modifier for this platform.
    #[must_use]
    pub const fn mod_is_meta(self) -> bool {
        matches!(self, Self::Macos)
    }

    /// The serialized platform label used in the artifact vectors.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Macos => "macos",
            Self::Linux => "linux",
        }
    }

    /// Parse a snapshot/artifact platform label (`windows`, `macos`, `linux`).
    #[must_use]
    pub fn parse(label: &str) -> Option<Self> {
        match label.trim().to_ascii_lowercase().as_str() {
            "windows" => Some(Self::Windows),
            "macos" => Some(Self::Macos),
            "linux" => Some(Self::Linux),
            _ => None,
        }
    }
}

/// The four real modifiers (plus the portable `Mod` alias, resolved later).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mods {
    /// Control.
    pub ctrl: bool,
    /// Alt / Option.
    pub alt: bool,
    /// Shift.
    pub shift: bool,
    /// Meta / Command / Super / Windows.
    pub meta: bool,
    /// The portable "Mod" alias: Meta on macOS, Ctrl elsewhere.
    pub portability: bool,
}

impl Mods {
    /// No modifiers.
    #[must_use]
    pub const fn none() -> Self {
        Self {
            ctrl: false,
            alt: false,
            shift: false,
            meta: false,
            portability: false,
        }
    }

    /// The effective modifiers on `platform` (the `Mod` alias expanded).
    #[must_use]
    pub fn effective(self, platform: Platform) -> Self {
        if self.portability {
            if platform.mod_is_meta() {
                Self { meta: true, ..self }
            } else {
                Self { ctrl: true, ..self }
            }
        } else {
            self
        }
    }

    /// Whether at least one real modifier is set (the WCAG 2.1.4 / sequence-prefix rule).
    #[must_use]
    pub fn is_empty(self) -> bool {
        !self.ctrl && !self.alt && !self.shift && !self.meta
    }

    fn canonical_parts(self) -> Vec<&'static str> {
        // Canonical order: the portable `Mod` first, then the explicit modifiers.
        let mut parts: Vec<&'static str> = Vec::new();
        if self.portability {
            parts.push("Mod");
        }
        if self.ctrl {
            parts.push("Ctrl");
        }
        if self.alt {
            parts.push("Alt");
        }
        if self.shift {
            parts.push("Shift");
        }
        if self.meta {
            parts.push("Meta");
        }
        parts
    }
}

/// A non-character key with a W3C `Code` identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NamedKey {
    /// `` ` `` / `~`
    Backquote,
    /// `-` / `_`
    Minus,
    /// `=` / `+`
    Equal,
    /// `[` / `{`
    BracketLeft,
    /// `]` / `}`
    BracketRight,
    /// `\` / `|`
    Backslash,
    /// `;` / `:`
    Semicolon,
    /// `'` / `"`
    Quote,
    /// `,` / `<`
    Comma,
    /// `.` / `>`
    Period,
    /// `/` / `?`
    Slash,
    /// Tab.
    Tab,
    /// Enter.
    Enter,
    /// Escape.
    Escape,
    /// Space.
    Space,
    /// Backspace.
    Backspace,
    /// Delete.
    Delete,
    /// Insert.
    Insert,
    /// Home.
    Home,
    /// End.
    End,
    /// Page Up.
    PageUp,
    /// Page Down.
    PageDown,
    /// Up arrow.
    ArrowUp,
    /// Down arrow.
    ArrowDown,
    /// Left arrow.
    ArrowLeft,
    /// Right arrow.
    ArrowRight,
}

impl NamedKey {
    /// The canonical spelling in a keymap file.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Backquote => "Backquote",
            Self::Minus => "Minus",
            Self::Equal => "Equal",
            Self::BracketLeft => "BracketLeft",
            Self::BracketRight => "BracketRight",
            Self::Backslash => "Backslash",
            Self::Semicolon => "Semicolon",
            Self::Quote => "Quote",
            Self::Comma => "Comma",
            Self::Period => "Period",
            Self::Slash => "Slash",
            Self::Tab => "Tab",
            Self::Enter => "Enter",
            Self::Escape => "Escape",
            Self::Space => "Space",
            Self::Backspace => "Backspace",
            Self::Delete => "Delete",
            Self::Insert => "Insert",
            Self::Home => "Home",
            Self::End => "End",
            Self::PageUp => "PageUp",
            Self::PageDown => "PageDown",
            Self::ArrowUp => "ArrowUp",
            Self::ArrowDown => "ArrowDown",
            Self::ArrowLeft => "ArrowLeft",
            Self::ArrowRight => "ArrowRight",
        }
    }

    /// The W3C physical code.
    #[must_use]
    pub const fn code(self) -> Code {
        match self {
            Self::Backquote => Code::Backquote,
            Self::Minus => Code::Minus,
            Self::Equal => Code::Equal,
            Self::BracketLeft => Code::BracketLeft,
            Self::BracketRight => Code::BracketRight,
            Self::Backslash => Code::Backslash,
            Self::Semicolon => Code::Semicolon,
            Self::Quote => Code::Quote,
            Self::Comma => Code::Comma,
            Self::Period => Code::Period,
            Self::Slash => Code::Slash,
            Self::Tab => Code::Tab,
            Self::Enter => Code::Enter,
            Self::Escape => Code::Escape,
            Self::Space => Code::Space,
            Self::Backspace => Code::Backspace,
            Self::Delete => Code::Delete,
            Self::Insert => Code::Insert,
            Self::Home => Code::Home,
            Self::End => Code::End,
            Self::PageUp => Code::PageUp,
            Self::PageDown => Code::PageDown,
            Self::ArrowUp => Code::ArrowUp,
            Self::ArrowDown => Code::ArrowDown,
            Self::ArrowLeft => Code::ArrowLeft,
            Self::ArrowRight => Code::ArrowRight,
        }
    }

    const ALL: &'static [Self] = &[
        Self::Backquote,
        Self::Minus,
        Self::Equal,
        Self::BracketLeft,
        Self::BracketRight,
        Self::Backslash,
        Self::Semicolon,
        Self::Quote,
        Self::Comma,
        Self::Period,
        Self::Slash,
        Self::Tab,
        Self::Enter,
        Self::Escape,
        Self::Space,
        Self::Backspace,
        Self::Delete,
        Self::Insert,
        Self::Home,
        Self::End,
        Self::PageUp,
        Self::PageDown,
        Self::ArrowUp,
        Self::ArrowDown,
        Self::ArrowLeft,
        Self::ArrowRight,
    ];

    fn from_name(value: &str) -> Option<Self> {
        let lowered = value.to_ascii_lowercase();
        Self::ALL
            .iter()
            .copied()
            .find(|key| key.name().to_ascii_lowercase() == lowered)
    }
}

/// The logical key of a chord.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// A printable character, canonicalised to uppercase ASCII for letters.
    Char(char),
    /// A named non-character key.
    Named(NamedKey),
    /// A function key, `F1`..=`F24`.
    Function(u8),
    /// A physical-only W3C code (`[KeyP]`), for layout-independent bindings.
    Code(Code),
}

impl Key {
    /// The W3C physical code this logical key can also be matched by.
    #[must_use]
    pub fn code(self) -> Option<Code> {
        match self {
            Self::Char(character) => char_code(character),
            Self::Named(named) => Some(named.code()),
            Self::Function(number) => function_code(number),
            Self::Code(code) => Some(code),
        }
    }

    /// The canonical spelling inside a chord.
    #[must_use]
    pub fn text(self) -> String {
        match self {
            Self::Char(character) => match character {
                ' ' => "Space".to_string(),
                other => other.to_string(),
            },
            Self::Named(named) => named.name().to_string(),
            Self::Function(number) => format!("F{number}"),
            Self::Code(code) => format!("[{code:?}]"),
        }
    }

    /// Whether this key produces a character (the WCAG 2.1.4 rule refuses a bare character binding).
    #[must_use]
    pub const fn is_character(self) -> bool {
        matches!(self, Self::Char(_))
    }
}

fn char_code(character: char) -> Option<Code> {
    let upper = character.to_ascii_uppercase();
    let code = match upper {
        'A' => Code::KeyA,
        'B' => Code::KeyB,
        'C' => Code::KeyC,
        'D' => Code::KeyD,
        'E' => Code::KeyE,
        'F' => Code::KeyF,
        'G' => Code::KeyG,
        'H' => Code::KeyH,
        'I' => Code::KeyI,
        'J' => Code::KeyJ,
        'K' => Code::KeyK,
        'L' => Code::KeyL,
        'M' => Code::KeyM,
        'N' => Code::KeyN,
        'O' => Code::KeyO,
        'P' => Code::KeyP,
        'Q' => Code::KeyQ,
        'R' => Code::KeyR,
        'S' => Code::KeyS,
        'T' => Code::KeyT,
        'U' => Code::KeyU,
        'V' => Code::KeyV,
        'W' => Code::KeyW,
        'X' => Code::KeyX,
        'Y' => Code::KeyY,
        'Z' => Code::KeyZ,
        '0' => Code::Digit0,
        '1' => Code::Digit1,
        '2' => Code::Digit2,
        '3' => Code::Digit3,
        '4' => Code::Digit4,
        '5' => Code::Digit5,
        '6' => Code::Digit6,
        '7' => Code::Digit7,
        '8' => Code::Digit8,
        '9' => Code::Digit9,
        '`' => Code::Backquote,
        '-' => Code::Minus,
        '=' => Code::Equal,
        '[' => Code::BracketLeft,
        ']' => Code::BracketRight,
        '\\' => Code::Backslash,
        ';' => Code::Semicolon,
        '\'' => Code::Quote,
        ',' => Code::Comma,
        '.' => Code::Period,
        '/' => Code::Slash,
        _ => return None,
    };
    Some(code)
}

fn function_code(number: u8) -> Option<Code> {
    let code = match number {
        1 => Code::F1,
        2 => Code::F2,
        3 => Code::F3,
        4 => Code::F4,
        5 => Code::F5,
        6 => Code::F6,
        7 => Code::F7,
        8 => Code::F8,
        9 => Code::F9,
        10 => Code::F10,
        11 => Code::F11,
        12 => Code::F12,
        13 => Code::F13,
        14 => Code::F14,
        15 => Code::F15,
        16 => Code::F16,
        17 => Code::F17,
        18 => Code::F18,
        19 => Code::F19,
        20 => Code::F20,
        21 => Code::F21,
        22 => Code::F22,
        23 => Code::F23,
        24 => Code::F24,
        _ => return None,
    };
    Some(code)
}

/// One stroke: modifiers plus a logical key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chord {
    /// The modifiers as written (`Mod` stays a flag until matching).
    pub mods: Mods,
    /// The logical key.
    pub key: Key,
}

impl Chord {
    /// Is this a physical-only `[Code]` binding?
    #[must_use]
    pub const fn physical_only(&self) -> bool {
        matches!(self.key, Key::Code(_))
    }

    /// The canonical text (`Mod+Shift+P`).
    #[must_use]
    pub fn canonical(&self) -> String {
        self.render(&|mods, key| {
            let mut parts = mods.canonical_parts();
            parts.push(key);
            parts.join("+")
        })
    }

    /// The platform display string (`Ctrl+Shift+P` / `⇧⌘P`).
    #[must_use]
    pub fn display(&self, platform: Platform) -> String {
        if platform.mod_is_meta() {
            self.render(&|mods, key| {
                let effective = mods.effective(platform);
                let mut text = String::new();
                if effective.ctrl {
                    text.push('⌃');
                }
                if effective.alt {
                    text.push('⌥');
                }
                if effective.shift {
                    text.push('⇧');
                }
                if effective.meta {
                    text.push('⌘');
                }
                text.push_str(key);
                text
            })
        } else {
            self.render(&|mods, key| {
                let effective = mods.effective(platform);
                let mut parts: Vec<&str> = Vec::new();
                if effective.ctrl {
                    parts.push("Ctrl");
                }
                if effective.alt {
                    parts.push("Alt");
                }
                if effective.shift {
                    parts.push("Shift");
                }
                if effective.meta {
                    parts.push("Meta");
                }
                parts.push(key);
                parts.join("+")
            })
        }
    }

    /// The native-menu accelerator string (Tauri accepts `CmdOrCtrl` for the portable modifier).
    #[must_use]
    pub fn accelerator(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.mods.portability {
            parts.push("CmdOrCtrl".to_string());
        }
        if self.mods.ctrl {
            parts.push("Ctrl".to_string());
        }
        if self.mods.alt {
            parts.push("Alt".to_string());
        }
        if self.mods.shift {
            parts.push("Shift".to_string());
        }
        if self.mods.meta {
            parts.push("Meta".to_string());
        }
        parts.push(self.accelerator_key());
        parts.join("+")
    }

    fn accelerator_key(&self) -> String {
        match self.key {
            Key::Char(character) if character.is_ascii_alphanumeric() => {
                character.to_ascii_uppercase().to_string()
            }
            other => other
                .code()
                .map(|code| format!("{code:?}"))
                .unwrap_or_else(|| other.text()),
        }
    }

    fn render(&self, render: &dyn Fn(Mods, &str) -> String) -> String {
        render(self.mods, &self.key.text())
    }
}

/// A multi-stroke sequence (`Mod+K Mod+C`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sequence {
    /// The strokes, in order.
    pub chords: Vec<Chord>,
}

impl Sequence {
    /// The canonical text (`Mod+K Mod+C`).
    #[must_use]
    pub fn canonical(&self) -> String {
        self.chords
            .iter()
            .map(Chord::canonical)
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The platform display text.
    #[must_use]
    pub fn display(&self, platform: Platform) -> String {
        self.chords
            .iter()
            .map(|chord| chord.display(platform))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// A sequence with more than one stroke.
    #[must_use]
    pub fn is_sequence(&self) -> bool {
        self.chords.len() > 1
    }
}

impl fmt::Display for Sequence {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.canonical())
    }
}

/// A chord parse failure with the offending token.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct ChordError {
    /// The token that failed.
    pub token: String,
    /// What was wrong.
    pub message: String,
}

impl ChordError {
    fn new(token: &str, message: impl Into<String>) -> Self {
        Self {
            token: token.to_string(),
            message: message.into(),
        }
    }
}

/// Parse one canonical chord string.
pub fn parse_chord(text: &str) -> Result<Chord, ChordError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(ChordError::new(text, "an empty chord is not a binding"));
    }
    let mut parts: Vec<&str> = text.split('+').collect();
    // `[KeyP]` alone, or `Mod+[KeyP]`: the bracketed part is always the last part.
    let key_part = parts.pop().ok_or_else(|| ChordError::new(text, "no key"))?;
    let mut mods = Mods::none();
    for modifier in parts {
        let lowered = modifier.trim().to_ascii_lowercase();
        match lowered.as_str() {
            "ctrl" | "control" | "ctl" => mods.ctrl = true,
            "alt" | "option" | "opt" => mods.alt = true,
            "shift" => mods.shift = true,
            "meta" | "cmd" | "command" | "super" | "win" => mods.meta = true,
            "mod" => mods.portability = true,
            other => {
                return Err(ChordError::new(
                    modifier,
                    format!("`{other}` is not a modifier (Ctrl, Alt, Shift, Meta, Mod)"),
                ));
            }
        }
    }
    if mods.portability && (mods.ctrl || mods.meta) {
        return Err(ChordError::new(
            text,
            "`Mod` already means Ctrl (Windows/Linux) or Meta (macOS); do not combine it with Ctrl/Meta",
        ));
    }
    let key = parse_key(key_part.trim()).map_err(|error| ChordError {
        token: text.to_string(),
        message: error.message,
    })?;
    Ok(Chord { mods, key })
}

fn parse_key(text: &str) -> Result<Key, ChordError> {
    if text.is_empty() {
        return Err(ChordError::new(text, "no key after the modifiers"));
    }
    if let Some(inner) = text
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
    {
        let code = inner
            .parse::<Code>()
            .map_err(|_| ChordError::new(text, format!("`{inner}` is not a W3C key code")))?;
        return Ok(Key::Code(code));
    }
    if let Some(named) = NamedKey::from_name(text) {
        return Ok(Key::Named(named));
    }
    let lowered = text.to_ascii_lowercase();
    if let Some(digits) = lowered.strip_prefix('f')
        && let Ok(number) = digits.parse::<u8>()
        && (1..=24).contains(&number)
    {
        return Ok(Key::Function(number));
    }
    let mut characters = text.chars();
    if let (Some(character), None) = (characters.next(), characters.next())
        && character.is_ascii_graphic()
        && character != '+'
        && character != '-'
        && character != ' '
    {
        let canonical = if character.is_ascii_alphabetic() {
            character.to_ascii_uppercase()
        } else {
            character
        };
        return Ok(Key::Char(canonical));
    }
    Err(ChordError::new(
        text,
        format!("`{text}` is not a key (a printable character, a named key, or F1-F24)"),
    ))
}

/// Parse a sequence (`Mod+K Mod+C`); whitespace separates strokes.
pub fn parse_sequence(text: &str) -> Result<Sequence, ChordError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(ChordError::new(text, "an empty sequence is not a binding"));
    }
    let mut chords = Vec::new();
    for token in trimmed.split_whitespace() {
        chords.push(parse_chord(token)?);
    }
    Ok(Sequence { chords })
}

/// The WCAG 2.1.4 / sequence-prefix rule: a lone character key must not be a binding unless it is a
/// non-character key, and the first stroke of a sequence must carry a modifier (or be a
/// non-character key). Returns the reason when the rule is violated.
#[must_use]
pub fn wcag_violation(sequence: &Sequence) -> Option<&'static str> {
    let first = sequence.chords.first()?;
    if sequence.is_sequence() {
        if first.mods.effective(Platform::Windows).is_empty() && first.key.is_character() {
            return Some(
                "a sequence's first stroke must include a modifier unless it is a non-character key (WCAG 2.1.4)",
            );
        }
        None
    } else if first.mods.effective(Platform::Windows).is_empty() && first.key.is_character() {
        Some(
            "a bare character binding is refused (WCAG 2.1.4: character key shortcuts must be remappable)",
        )
    } else {
        None
    }
}

/// One cross-language conformance vector (`contract/keymap-vectors.json`).
#[derive(Debug, Clone, Serialize)]
pub struct ChordVector {
    /// The canonical input text.
    pub text: String,
    /// The canonical re-serialisation (must round-trip).
    pub canonical: String,
    /// Serialized effective modifier flags (`windows` platform, `Mod` expanded).
    pub mods: Vec<&'static str>,
    /// The logical key, as `{kind, value}`.
    pub key: KeyVector,
    /// The W3C physical code, when the logical key maps to one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// Whether this is a physical-only `[Code]` binding.
    pub physical_only: bool,
    /// Windows display string.
    pub display_windows: String,
    /// macOS display string.
    pub display_macos: String,
    /// Native-menu accelerator string.
    pub accelerator: String,
    /// The sequence length (1 for a single chord).
    pub strokes: usize,
}

/// The key half of a [`ChordVector`].
#[derive(Debug, Clone, Serialize)]
pub struct KeyVector {
    /// `char` / `named` / `function` / `code`.
    pub kind: &'static str,
    /// The key spelling.
    pub value: String,
}

/// The vectors every implementation must agree on (generated to `contract/keymap-vectors.json`).
///
/// The set deliberately covers: every modifier and both `Mod` resolutions, every key class
/// (character, named, function, physical-only), punctuation, a two-stroke sequence, and the
/// reserved macOS chords (their *presence* is a warning, not a parse failure — the file loads).
#[must_use]
pub fn chord_vectors() -> Vec<ChordVector> {
    const TEXTS: &[&str] = &[
        "Mod+Shift+P",
        "Mod+P",
        "Mod+,",
        "Mod+K Mod+C",
        "F1",
        "Mod+Enter",
        "Ctrl+Alt+Delete",
        "Shift+ArrowUp",
        "Mod+/",
        "Mod+Backquote",
        "Mod+[KeyP]",
        "Alt+Space",
        "Mod+Shift+1",
        "Escape",
    ];
    TEXTS
        .iter()
        .map(|text| {
            let sequence = parse_sequence(text).expect("vectors parse");
            let chord = sequence.chords[0];
            let effective = chord.mods.effective(Platform::Windows);
            let mut mods = Vec::new();
            if effective.ctrl {
                mods.push("ctrl");
            }
            if effective.alt {
                mods.push("alt");
            }
            if effective.shift {
                mods.push("shift");
            }
            if effective.meta {
                mods.push("meta");
            }
            let key = match chord.key {
                Key::Char(value) => KeyVector {
                    kind: "char",
                    value: value.to_string(),
                },
                Key::Named(named) => KeyVector {
                    kind: "named",
                    value: named.name().to_string(),
                },
                Key::Function(number) => KeyVector {
                    kind: "function",
                    value: format!("F{number}"),
                },
                Key::Code(code) => KeyVector {
                    kind: "code",
                    value: format!("{code:?}"),
                },
            };
            ChordVector {
                text: (*text).to_string(),
                canonical: sequence.canonical(),
                mods,
                key,
                code: chord.key.code().map(|code| format!("{code:?}")),
                physical_only: chord.physical_only(),
                display_windows: sequence.display(Platform::Windows),
                display_macos: sequence.display(Platform::Macos),
                accelerator: chord.accelerator(),
                strokes: sequence.chords.len(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chords_round_trip_through_canonical_text() {
        for vector in chord_vectors() {
            let sequence = parse_sequence(&vector.text).expect("parse");
            assert_eq!(sequence.canonical(), vector.canonical, "{}", vector.text);
            assert_eq!(
                parse_sequence(&vector.canonical).expect("reparse"),
                sequence,
                "{} is not stable",
                vector.text
            );
            assert_eq!(sequence.chords.len(), vector.strokes);
        }
    }

    #[test]
    fn mod_resolves_per_platform() {
        let sequence = parse_sequence("Mod+Shift+P").expect("parse");
        assert_eq!(sequence.display(Platform::Windows), "Ctrl+Shift+P");
        assert_eq!(sequence.display(Platform::Macos), "⇧⌘P");
        assert_eq!(sequence.chords[0].accelerator(), "CmdOrCtrl+Shift+P");
    }

    #[test]
    fn the_canonical_form_rejects_loose_spellings() {
        for text in ["ctrl-p", "Ctrl+P+P", "Hyper+P", "Mod+", "F25", "Mod+Ctrl+P"] {
            assert!(parse_chord(text).is_err(), "{text} was accepted");
        }
        // Case-insensitive on read, canonical on write.
        assert_eq!(
            parse_chord("ctrl+shift+p").expect("parse").canonical(),
            "Ctrl+Shift+P"
        );
    }

    #[test]
    fn physical_only_bindings_keep_their_code() {
        let chord = parse_chord("Mod+[KeyP]").expect("parse");
        assert!(chord.physical_only());
        assert_eq!(chord.key.code(), Some(Code::KeyP));
        assert_eq!(chord.canonical(), "Mod+[KeyP]");
    }

    #[test]
    fn character_keys_also_have_a_physical_code() {
        let chord = parse_chord("Mod+P").expect("parse");
        assert_eq!(chord.key.code(), Some(Code::KeyP));
        let comma = parse_chord("Mod+,").expect("parse");
        assert_eq!(comma.key.code(), Some(Code::Comma));
        assert_eq!(comma.accelerator(), "CmdOrCtrl+Comma");
    }

    #[test]
    fn the_wcag_rule_refuses_bare_characters_but_allows_named_keys() {
        assert!(wcag_violation(&parse_sequence("E").expect("parse")).is_some());
        assert!(wcag_violation(&parse_sequence("Escape").expect("parse")).is_none());
        assert!(wcag_violation(&parse_sequence("Mod+K Mod+C").expect("parse")).is_none());
        assert!(wcag_violation(&parse_sequence("K Mod+C").expect("parse")).is_some());
    }
}
