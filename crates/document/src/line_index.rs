//! [`LineIndex`] — the one table both directions of every position crossing use.
//!
//! Two `Vec<u32>` of equal length `lines + 1`: the byte offset of each line start and the UTF-16
//! offset of each line start. For a 400k-line, 8 MiB file that is ~3.2 MB of index, built once on
//! open, and every crossing is O(log n) to find the line plus O(line length) to count inside it.
//!
//! # UTF-16 in, bytes out
//!
//! CodeMirror documents count **UTF-16 code units**, and a line break always counts as one unit
//! even when the file's terminator is CRLF. This crate stores the text with every terminator
//! normalized to `'\n'` (see [`EolMap`](crate::EolMap)), so the normalized text's UTF-16 length is
//! exactly the CM6 document length and an absolute CM6 offset is `utf16_line_start + utf16_col`.
//!
//! # Refusals, not clamps
//!
//! - A byte offset inside a multi-byte UTF-8 sequence is [`DocumentError::InvalidByteOffset`].
//! - A UTF-16 offset inside a surrogate pair is [`DocumentError::InvalidUtf16`] (or
//!   [`DocumentError::SurrogateSplit`] for a `(line, column)` position).
//! - A column past the line's end is [`DocumentError::PositionOutOfRange`].
//!
//! Never `min(len)` and never `lossy`.

use memchr::memchr_iter;

use crate::error::DocumentError;
use crate::position::{ByteOffset, CharIndex, Position};

/// Byte starts and UTF-16 starts for every line of a normalized document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineIndex {
    /// Byte offset of each line start. `line_starts[len]` is absent; the text length is the end.
    byte_starts: Vec<u32>,
    /// UTF-16 code-unit offset of each line start.
    utf16_starts: Vec<u32>,
    /// Total bytes in the indexed text.
    byte_len: u32,
    /// Total UTF-16 code units in the indexed text.
    utf16_len: u32,
}

impl LineIndex {
    /// Build the index for a normalized text (terminators are `'\n'`; see
    /// [`EolMap::scan`](crate::EolMap::scan)).
    #[must_use]
    pub fn new(text: &str) -> Self {
        let byte_len = u32::try_from(text.len()).unwrap_or(u32::MAX);
        let mut byte_starts: Vec<u32> = Vec::with_capacity(estimate_lines(text));
        byte_starts.push(0);
        for newline in memchr_iter(b'\n', text.as_bytes()) {
            let next = u32::try_from(newline + 1).unwrap_or(u32::MAX);
            byte_starts.push(next);
        }
        let line_count = byte_starts.len();

        // Second pass: walk the characters once, recording the UTF-16 offset at every line start.
        let mut utf16_starts: Vec<u32> = Vec::with_capacity(line_count);
        let mut utf16 = 0_u32;
        let mut next_line = 0_usize;
        for (byte, character) in text.char_indices() {
            while next_line < line_count
                && usize::try_from(byte_starts[next_line]).unwrap_or(0) == byte
            {
                utf16_starts.push(utf16);
                next_line += 1;
            }
            utf16 = utf16.saturating_add(character.len_utf16() as u32);
        }
        // Lines that begin at the end of the text (a trailing newline creates one) and the
        // theoretical case of more line starts than characters.
        while next_line < line_count {
            utf16_starts.push(utf16);
            next_line += 1;
        }
        Self {
            byte_starts,
            utf16_starts,
            byte_len,
            utf16_len: utf16,
        }
    }

    /// The number of lines (a trailing newline creates a final empty line, as in CM6).
    #[must_use]
    pub fn line_count(&self) -> u32 {
        u32::try_from(self.byte_starts.len()).unwrap_or(u32::MAX)
    }

    /// The normalized text's byte length.
    #[must_use]
    pub const fn byte_len(&self) -> u32 {
        self.byte_len
    }

    /// The normalized text's UTF-16 length (the CM6 document length).
    #[must_use]
    pub const fn utf16_len(&self) -> u32 {
        self.utf16_len
    }

    /// The byte offset a line starts at.
    #[must_use]
    pub fn line_start_byte(&self, line: u32) -> Option<u32> {
        self.byte_starts.get(usize::try_from(line).ok()?).copied()
    }

    /// The UTF-16 offset a line starts at.
    #[must_use]
    pub fn line_start_utf16(&self, line: u32) -> Option<u32> {
        self.utf16_starts.get(usize::try_from(line).ok()?).copied()
    }

    /// The `(byte_start, byte_end)` range of a line, excluding its terminator.
    #[must_use]
    pub fn line_byte_range(&self, line: u32) -> Option<(u32, u32)> {
        let start = self.line_start_byte(line)?;
        let end = match self.line_start_byte(line.checked_add(1)?) {
            Some(next) => next.saturating_sub(1),
            None if line + 1 == self.line_count() => self.byte_len,
            None => return None,
        };
        Some((start, end.max(start)))
    }

    /// The `(utf16_start, utf16_end)` range of a line, excluding its single-unit terminator.
    #[must_use]
    pub fn line_utf16_range(&self, line: u32) -> Option<(u32, u32)> {
        let start = self.line_start_utf16(line)?;
        let end = match self.line_start_utf16(line.checked_add(1)?) {
            Some(next) => next.saturating_sub(1),
            None if line + 1 == self.line_count() => self.utf16_len,
            None => return None,
        };
        Some((start, end.max(start)))
    }

    /// The 0-based line containing `byte`, or an error when the offset is out of range.
    pub fn line_of_byte(&self, byte: u32) -> Result<u32, DocumentError> {
        if byte > self.byte_len {
            return Err(DocumentError::InvalidByteOffset {
                offset: byte,
                length: self.byte_len,
            });
        }
        // partition_point: the number of line starts <= byte, minus one.
        let index = self.byte_starts.partition_point(|start| *start <= byte);
        Ok(u32::try_from(index.saturating_sub(1)).unwrap_or(0))
    }

    /// The 0-based line containing a UTF-16 offset.
    pub fn line_of_utf16(&self, offset: u32) -> Result<u32, DocumentError> {
        if offset > self.utf16_len {
            return Err(DocumentError::InvalidUtf16 {
                offset,
                length: self.utf16_len,
            });
        }
        let index = self.utf16_starts.partition_point(|start| *start <= offset);
        Ok(u32::try_from(index.saturating_sub(1)).unwrap_or(0))
    }

    /// `(line, utf16 column)` → byte offset.
    pub fn position_to_byte(
        &self,
        text: &str,
        position: Position,
    ) -> Result<ByteOffset, DocumentError> {
        let (line_start, _) =
            self.line_byte_range(position.line)
                .ok_or(DocumentError::PositionOutOfRange {
                    line: position.line,
                    utf16_col: position.utf16_col,
                    lines: self.line_count(),
                })?;
        let line_end = self.line_end_byte(position.line);
        let slice =
            &text[usize::try_from(line_start).unwrap_or(0)..usize::try_from(line_end).unwrap_or(0)];
        let mut utf16 = 0_u32;
        for (byte, character) in slice.char_indices() {
            if utf16 == position.utf16_col {
                return Ok(ByteOffset(
                    line_start.saturating_add(u32::try_from(byte).unwrap_or(u32::MAX)),
                ));
            }
            if character.len_utf16() == 2 && utf16 + 1 == position.utf16_col {
                return Err(DocumentError::SurrogateSplit {
                    line: position.line,
                    utf16_col: position.utf16_col,
                });
            }
            utf16 = utf16.saturating_add(character.len_utf16() as u32);
        }
        if utf16 == position.utf16_col {
            Ok(ByteOffset(line_end))
        } else {
            Err(DocumentError::PositionOutOfRange {
                line: position.line,
                utf16_col: position.utf16_col,
                lines: self.line_count(),
            })
        }
    }

    /// Byte offset → `(line, utf16 column)`.
    pub fn byte_to_position(
        &self,
        text: &str,
        byte: ByteOffset,
    ) -> Result<Position, DocumentError> {
        let line = self.line_of_byte(byte.0)?;
        let line_start = self.line_start_byte(line).unwrap_or(0);
        let start = usize::try_from(line_start).unwrap_or(0);
        let end = usize::try_from(byte.0).unwrap_or(0);
        if start > text.len()
            || end > text.len()
            || !text.is_char_boundary(start)
            || !text.is_char_boundary(end)
        {
            return Err(DocumentError::InvalidByteOffset {
                offset: byte.0,
                length: self.byte_len,
            });
        }
        let utf16_col = text[start..end]
            .chars()
            .map(|character| character.len_utf16() as u32)
            .sum::<u32>();
        Ok(Position::new(line, utf16_col))
    }

    /// An absolute UTF-16 offset (a CM6 position) → byte offset.
    pub fn utf16_to_byte(&self, text: &str, offset: u32) -> Result<ByteOffset, DocumentError> {
        let line = self.line_of_utf16(offset)?;
        let line_start = self.line_start_utf16(line).unwrap_or(0);
        let position = Position::new(line, offset.saturating_sub(line_start));
        self.position_to_byte(text, position)
    }

    /// A byte offset → absolute UTF-16 offset (a CM6 position).
    pub fn byte_to_utf16(&self, text: &str, byte: ByteOffset) -> Result<u32, DocumentError> {
        let position = self.byte_to_position(text, byte)?;
        let line_start = self.line_start_utf16(position.line).unwrap_or(0);
        Ok(line_start.saturating_add(position.utf16_col))
    }

    /// A byte offset → Unicode scalar index.
    pub fn byte_to_char(&self, text: &str, byte: ByteOffset) -> Result<CharIndex, DocumentError> {
        let end = usize::try_from(byte.0).unwrap_or(usize::MAX);
        if end > text.len() || !text.is_char_boundary(end) {
            return Err(DocumentError::InvalidByteOffset {
                offset: byte.0,
                length: self.byte_len,
            });
        }
        Ok(CharIndex(
            u32::try_from(text[..end].chars().count()).unwrap_or(u32::MAX),
        ))
    }

    /// A Unicode scalar index → byte offset.
    pub fn char_to_byte(&self, text: &str, index: CharIndex) -> Result<ByteOffset, DocumentError> {
        match text
            .char_indices()
            .nth(usize::try_from(index.0).unwrap_or(usize::MAX))
        {
            Some((byte, _)) => Ok(ByteOffset(u32::try_from(byte).unwrap_or(u32::MAX))),
            None if usize::try_from(index.0).unwrap_or(usize::MAX) == text.chars().count() => {
                Ok(ByteOffset(self.byte_len))
            }
            None => Err(DocumentError::InvalidByteOffset {
                offset: index.0,
                length: self.byte_len,
            }),
        }
    }

    /// Validate that a CM6 document offset exists and does not split a surrogate pair.
    ///
    /// The save path calls this with the offset the webview's transaction reports, so a lone
    /// surrogate is refused at the exact position before any bytes are produced.
    pub fn validate_utf16(&self, text: &str, offset: u32) -> Result<(), DocumentError> {
        self.utf16_to_byte(text, offset).map(|_| ())
    }

    /// Rebuild the index after an edit, reusing the untouched prefix.
    ///
    /// `edit_start_byte` is the byte offset the edit begins at in the **old** text. Every line that
    /// starts at or before that offset is reused (the edit cannot have moved those bytes); the
    /// suffix from the edited line's start is scanned once, in both units at the same time. The
    /// result is asserted equal to [`LineIndex::new`] on the new text by the property tests — the
    /// incremental path is a performance shape, not a second source of truth.
    #[must_use]
    pub fn rebuild_after_edit(&self, new_text: &str, edit_start_byte: u32) -> Self {
        let Ok(edit_line) = self.line_of_byte(edit_start_byte.min(self.byte_len)) else {
            return Self::new(new_text);
        };
        let Some(prefix_byte) = self.line_start_byte(edit_line) else {
            return Self::new(new_text);
        };
        if edit_line == 0 {
            return Self::new(new_text);
        }
        let prefix_utf16 = self.line_start_utf16(edit_line).unwrap_or(0);
        let prefix_index = usize::try_from(prefix_byte).unwrap_or(usize::MAX);
        let edit_index = usize::try_from(edit_start_byte).unwrap_or(usize::MAX);
        if prefix_index > new_text.len() || edit_index > new_text.len() {
            return Self::new(new_text);
        }
        if !new_text.is_char_boundary(prefix_index) || !new_text.is_char_boundary(edit_index) {
            return Self::new(new_text);
        }

        let mut byte_starts: Vec<u32> =
            self.byte_starts[..=usize::try_from(edit_line).unwrap_or(0)].to_vec();
        let mut utf16_starts: Vec<u32> =
            self.utf16_starts[..=usize::try_from(edit_line).unwrap_or(0)].to_vec();

        let suffix = &new_text[prefix_index..];
        let mut utf16 = prefix_utf16;
        for (relative, character) in suffix.char_indices() {
            utf16 = utf16.saturating_add(character.len_utf16() as u32);
            if character == '\n' {
                let next_byte = prefix_byte
                    .saturating_add(u32::try_from(relative).unwrap_or(u32::MAX))
                    .saturating_add(1);
                byte_starts.push(next_byte);
                utf16_starts.push(utf16);
            }
        }
        Self {
            byte_starts,
            utf16_starts,
            byte_len: u32::try_from(new_text.len()).unwrap_or(u32::MAX),
            utf16_len: utf16,
        }
    }

    fn line_end_byte(&self, line: u32) -> u32 {
        match self.line_byte_range(line) {
            Some((_, end)) => end,
            None => self.byte_len,
        }
    }
}

/// A cheap line-count estimate for the index's initial capacity (one 64th of the bytes).
fn estimate_lines(text: &str) -> usize {
    text.len() / 64 + 1
}

#[cfg(test)]
mod tests {
    use super::LineIndex;
    use crate::error::DocumentError;
    use crate::position::{ByteOffset, CharIndex, Position};

    fn text() -> &'static str {
        "abc\nde\n\u{1f600}x\n"
    }

    /// A position's absolute UTF-16 offset (the CM6 coordinate).
    fn position_to_utf16(index: &LineIndex, position: Position) -> u32 {
        index.line_start_utf16(position.line).unwrap_or(0) + position.utf16_col
    }

    #[test]
    fn lines_and_offsets_are_exact() {
        let index = LineIndex::new(text());
        assert_eq!(index.line_count(), 4);
        assert_eq!(index.byte_len(), 13);
        // "abc\n" = 4 units, "de\n" = 3, "😀x\n" = 4 (surrogate pair + x + newline)
        assert_eq!(index.utf16_len(), 11);
        assert_eq!(index.line_start_byte(0), Some(0));
        assert_eq!(index.line_start_byte(1), Some(4));
        assert_eq!(index.line_start_byte(2), Some(7));
        assert_eq!(index.line_start_byte(3), Some(13));
        assert_eq!(index.line_start_utf16(2), Some(7));
        assert_eq!(index.line_byte_range(2), Some((7, 12)));
        assert_eq!(index.line_utf16_range(2), Some((7, 10)));
    }

    #[test]
    fn position_and_byte_round_trip() {
        let index = LineIndex::new(text());
        let cases = [
            (Position::new(0, 0), 0_u32),
            (Position::new(1, 2), 6),
            (Position::new(2, 0), 7),
            // The surrogate pair is two UTF-16 units; column 2 is after it.
            (Position::new(2, 2), 11),
            (Position::new(3, 0), 13),
        ];
        for (position, byte) in cases {
            assert_eq!(
                index.position_to_byte(text(), position),
                Ok(ByteOffset(byte)),
                "{position}"
            );
            assert_eq!(
                index.byte_to_position(text(), ByteOffset(byte)),
                Ok(position),
                "{byte}"
            );
            let utf16 = position_to_utf16(&index, position);
            assert_eq!(index.utf16_to_byte(text(), utf16), Ok(ByteOffset(byte)));
            assert_eq!(index.byte_to_utf16(text(), ByteOffset(byte)), Ok(utf16));
        }
    }

    #[test]
    fn a_surrogate_split_is_refused() {
        let index = LineIndex::new(text());
        // Line 2 is "😀x"; its bytes are F0 9F 98 80. Column 1 is inside the pair.
        let error = index
            .position_to_byte(text(), Position::new(2, 1))
            .expect_err("surrogate split");
        assert!(matches!(
            error,
            DocumentError::SurrogateSplit { line: 2, .. }
        ));
        let error = index
            .utf16_to_byte(text(), 8)
            .expect_err("surrogate split via absolute offset");
        assert!(matches!(
            error,
            DocumentError::SurrogateSplit { line: 2, .. }
        ));
    }

    #[test]
    fn a_byte_inside_a_character_is_refused() {
        let index = LineIndex::new(text());
        for byte in [8_u32, 9, 10] {
            let error = index
                .byte_to_position(text(), ByteOffset(byte))
                .expect_err("mid-character");
            assert!(
                matches!(error, DocumentError::InvalidByteOffset { .. }),
                "{byte}"
            );
        }
        assert!(index.byte_to_position(text(), ByteOffset(127)).is_err());
    }

    #[test]
    fn out_of_range_positions_are_refused_not_clamped() {
        let index = LineIndex::new(text());
        assert!(matches!(
            index.position_to_byte(text(), Position::new(9, 0)),
            Err(DocumentError::PositionOutOfRange { .. })
        ));
        assert!(matches!(
            index.position_to_byte(text(), Position::new(0, 99)),
            Err(DocumentError::PositionOutOfRange { .. })
        ));
    }

    #[test]
    fn char_indices_round_trip() {
        let index = LineIndex::new(text());
        for char_index in 0..=10_u32 {
            let byte = index
                .char_to_byte(text(), CharIndex(char_index))
                .expect("char to byte");
            assert_eq!(index.byte_to_char(text(), byte), Ok(CharIndex(char_index)));
        }
        assert!(index.char_to_byte(text(), CharIndex(11)).is_err());
        assert!(index.byte_to_char(text(), ByteOffset(8)).is_err());
    }

    #[test]
    fn empty_and_one_line_documents() {
        let empty = LineIndex::new("");
        assert_eq!(empty.line_count(), 1);
        assert_eq!(empty.utf16_len(), 0);
        assert_eq!(
            empty.position_to_byte("", Position::zero()),
            Ok(ByteOffset(0))
        );
        let trailing = LineIndex::new("a\n");
        assert_eq!(trailing.line_count(), 2);
        assert_eq!(trailing.line_start_utf16(1), Some(2));
    }
}
