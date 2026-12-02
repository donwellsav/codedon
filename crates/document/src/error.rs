//! Typed errors for every refusal this crate can make.
//!
//! Refusals are values, not panics and not clamped results: a position inside a surrogate pair, a
//! byte offset in the middle of a UTF-8 sequence, an over-cap file, an unmappable legacy character
//! and a merge over budget all surface here and are mapped to the `/v1` vocabulary by the engine.

/// Why a document operation was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DocumentError {
    /// The buffer looks binary (a NUL byte where no UTF-16 BOM explains it).
    #[error("the file is binary (a NUL byte in the first 8 KiB and no UTF-16 BOM)")]
    Binary,
    /// A BOM-less UTF-16 document: refused rather than guessed (research E59).
    #[error(
        "the file looks like UTF-16 without a BOM; open it as UTF-16LE/BE explicitly instead of \
         guessing"
    )]
    Utf16WithoutBom,
    /// `chardetng` named an encoding `encoding_rs` cannot construct (should not happen).
    #[error("the detected encoding {label:?} is not supported by the decoder")]
    UnsupportedEncoding {
        /// The detected encoding label.
        label: String,
    },
    /// A legacy save could not represent a character, so it would be written as `&#N;`.
    #[error(
        "the {encoding} encoding cannot represent the character at text offset {offset}; \
         convert the file to UTF-8 instead"
    )]
    Unmappable {
        /// The document encoding's label.
        encoding: &'static str,
        /// Byte offset into the normalized text of the first unmappable character.
        offset: u32,
        /// The character that could not be mapped.
        character: char,
    },
    /// Encoding then decoding did not reproduce the text: the save would corrupt the file.
    #[error(
        "re-decoding the encoded bytes changed the text at byte {offset} ({encoding}); the save \
         was refused"
    )]
    RoundTripMismatch {
        /// The document encoding's label.
        encoding: &'static str,
        /// Byte offset of the first difference.
        offset: u32,
    },
    /// A UTF-16 offset lands inside a surrogate pair, or past the end of the text.
    #[error("UTF-16 offset {offset} is not a character boundary (text has {length} code units)")]
    InvalidUtf16 {
        /// The offending code-unit offset.
        offset: u32,
        /// The total number of UTF-16 code units.
        length: u32,
    },
    /// A byte offset is out of range or splits a UTF-8 sequence.
    #[error("byte offset {offset} is not a character boundary (text has {length} bytes)")]
    InvalidByteOffset {
        /// The offending byte offset.
        offset: u32,
        /// The total number of bytes.
        length: u32,
    },
    /// A `(line, utf16_col)` position is out of range.
    #[error("position {line}:{utf16_col} is out of range (the document has {lines} lines)")]
    PositionOutOfRange {
        /// 0-based line.
        line: u32,
        /// 0-based UTF-16 column.
        utf16_col: u32,
        /// Number of lines in the document.
        lines: u32,
    },
    /// A UTF-16 column lands in the middle of a surrogate pair.
    #[error("UTF-16 column {utf16_col} on line {line} splits a surrogate pair")]
    SurrogateSplit {
        /// 0-based line.
        line: u32,
        /// The offending column.
        utf16_col: u32,
    },
    /// The EOL map does not describe the text it is applied to.
    #[error(
        "the EOL map describes {expected} line terminators but the text has {found}; refusing to \
         serialize a file whose line endings are unknown"
    )]
    EolMismatch {
        /// Terminators described by the map.
        expected: u64,
        /// Terminators found in the text.
        found: u64,
    },
    /// A malformed wire EOL map (`"412:crlf,1:lf"`).
    #[error("invalid EOL map {value:?}: {reason}")]
    InvalidEolMap {
        /// The offending value.
        value: String,
        /// Why it is invalid.
        reason: &'static str,
    },
    /// The file is above the largest document tier and may not be opened for editing.
    #[error("the file is {size} bytes, above the {limit}-byte document cap")]
    TierExceeded {
        /// The file size.
        size: u64,
        /// The cap that was exceeded.
        limit: u64,
    },
    /// A windowed (T3) read asked for a window the engine will not serve.
    #[error("the requested window ({max_lines} lines from line {start_line}) is above the cap")]
    WindowTooLarge {
        /// First line requested (0-based).
        start_line: u64,
        /// Lines requested.
        max_lines: u64,
    },
    /// The merge could not be computed precisely inside its budget.
    #[error("the merge exceeded its {budget_ms} ms budget; only coarse conflict regions are shown")]
    MergeOverBudget {
        /// The budget that was exceeded.
        budget_ms: u64,
    },
    /// The merge input is above the line cap that makes a precise merge safe.
    #[error(
        "the merge input is {lines} lines, above the {limit}-line cap; only coarse conflict \
         regions are shown"
    )]
    MergeTooLarge {
        /// The line count.
        lines: u64,
        /// The line cap.
        limit: u64,
    },
    /// An internal invariant was broken (a bug, reported rather than hidden).
    #[error("internal document invariant: {message}")]
    Internal {
        /// What invariant broke.
        message: String,
    },
}

impl DocumentError {
    /// The `/v1` error code this refusal maps to, as the engine will report it.
    ///
    /// The mapping lives here so the wire vocabulary and the crate cannot drift silently; the
    /// engine turns it into `codedon_api::ErrorCode`.
    #[must_use]
    pub const fn wire_code(&self) -> &'static str {
        match self {
            Self::Binary | Self::Utf16WithoutBom | Self::UnsupportedEncoding { .. } => {
                "file_encoding_unsupported"
            }
            Self::Unmappable { .. } => "file_encoding_unmappable",
            Self::RoundTripMismatch { .. }
            | Self::InvalidUtf16 { .. }
            | Self::SurrogateSplit { .. } => "invalid_utf16",
            Self::InvalidByteOffset { .. } | Self::PositionOutOfRange { .. } => "invalid_request",
            Self::EolMismatch { .. } | Self::InvalidEolMap { .. } => "invalid_request",
            Self::TierExceeded { .. } => "file_tier_exceeded",
            Self::WindowTooLarge { .. } => "invalid_request",
            Self::MergeOverBudget { .. } | Self::MergeTooLarge { .. } => "file_too_large",
            Self::Internal { .. } => "internal",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::DocumentError;

    #[test]
    fn every_error_maps_to_a_known_wire_code() {
        let cases = [
            DocumentError::Binary,
            DocumentError::Utf16WithoutBom,
            DocumentError::UnsupportedEncoding {
                label: "x".to_string(),
            },
            DocumentError::Unmappable {
                encoding: "windows-1252",
                offset: 0,
                character: '☃',
            },
            DocumentError::RoundTripMismatch {
                encoding: "windows-1252",
                offset: 0,
            },
            DocumentError::InvalidUtf16 {
                offset: 0,
                length: 0,
            },
            DocumentError::InvalidByteOffset {
                offset: 0,
                length: 0,
            },
            DocumentError::PositionOutOfRange {
                line: 0,
                utf16_col: 0,
                lines: 0,
            },
            DocumentError::SurrogateSplit {
                line: 0,
                utf16_col: 0,
            },
            DocumentError::EolMismatch {
                expected: 0,
                found: 0,
            },
            DocumentError::InvalidEolMap {
                value: String::new(),
                reason: "x",
            },
            DocumentError::TierExceeded { size: 0, limit: 0 },
            DocumentError::WindowTooLarge {
                start_line: 0,
                max_lines: 0,
            },
            DocumentError::MergeOverBudget { budget_ms: 0 },
            DocumentError::MergeTooLarge { lines: 0, limit: 0 },
            DocumentError::Internal {
                message: String::new(),
            },
        ];
        for error in cases {
            let code = error.wire_code();
            assert!(
                code.chars().all(|character| character.is_ascii_lowercase()
                    || character.is_ascii_digit()
                    || character == '_'),
                "{code}"
            );
        }
    }
}
