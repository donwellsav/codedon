//! The three position units that cross a process boundary, and why they are distinct types.
//!
//! | type | unit | who speaks it |
//! | --- | --- | --- |
//! | [`Position`] | line + **UTF-16** column, both 0-based | CodeMirror 6, LSP (`positionEncoding: utf-16` is the default and must always be supported) |
//! | [`ByteOffset`] | byte index into the UTF-8 text | Rust strings, `similar`, the search index |
//! | [`CharIndex`] | Unicode scalar index | DAP / LSP servers negotiating utf-32 |
//!
//! These are newtypes rather than `u32` aliases so a caller cannot silently pass one where another
//! is expected — the bug class this crate exists to prevent is a silent off-by-N in exactly the
//! files users care about (CJK, emoji, CRLF). The conversions live on [`LineIndex`], which is the
//! only type that can perform them.
//!
//! [`LineIndex`]: crate::LineIndex

/// A `(line, UTF-16 column)` position; both are **0-based**, matching CodeMirror and LSP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Position {
    /// 0-based line number.
    pub line: u32,
    /// 0-based column in UTF-16 code units.
    pub utf16_col: u32,
}

impl Position {
    /// Build a position.
    #[must_use]
    pub const fn new(line: u32, utf16_col: u32) -> Self {
        Self { line, utf16_col }
    }

    /// The start of the document.
    #[must_use]
    pub const fn zero() -> Self {
        Self {
            line: 0,
            utf16_col: 0,
        }
    }

    /// The LSP-shaped tuple `(line, character)`.
    #[must_use]
    pub const fn as_lsp(self) -> (u32, u32) {
        (self.line, self.utf16_col)
    }
}

impl std::fmt::Display for Position {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}:{}", self.line, self.utf16_col)
    }
}

/// A byte index into the document's UTF-8 text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct ByteOffset(pub u32);

impl ByteOffset {
    /// The raw index.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

impl std::fmt::Display for ByteOffset {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "@{}", self.0)
    }
}

/// A Unicode scalar index into the document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct CharIndex(pub u32);

impl CharIndex {
    /// The raw index.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

impl std::fmt::Display for CharIndex {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "#{}", self.0)
    }
}
