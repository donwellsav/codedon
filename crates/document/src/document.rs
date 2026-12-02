//! [`DocumentText`] — a decoded document with its index, EOL map, encoding decision and stamp.
//!
//! One `DocumentText` is opened per tab. It owns the normalized text (`'\n'` terminators), the
//! [`LineIndex`] used for every position crossing, the [`EolMap`] that puts the original line
//! endings back on save, and the [`Meta`] the UI displays (encoding/BOM/EOL/lossy/tier).
//!
//! The type never touches the filesystem: the engine route reads bytes and supplies a
//! [`FileStamp`]; the crate answers "what is this document" and "what bytes would a save produce".
//! That split is what lets the whole save path be property-tested against a real temp dir *and*
//! unit-tested without one.

use codedon_model::BufferId;

use crate::encoding::{self, Bom, Detected, EncodingKind};
use crate::eol::{Eol, EolKind, EolMap};
use crate::error::DocumentError;
use crate::line_index::LineIndex;
use crate::position::{ByteOffset, CharIndex, Position};
use crate::save::FileStamp;
use crate::tier::{
    DegradeReason, MAX_EOL_RUNS, T1_MAX_BYTES, T1_MAX_LINES, T2_MAX_BYTES, Tier,
    ensure_writable_size,
};

/// What the UI and the wire need to know about an open document (`DocumentMeta` on the wire).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Meta {
    /// The encoding the bytes were decoded from.
    pub encoding: EncodingKind,
    /// The BOM the file had (re-emitted on save).
    pub bom: Option<Bom>,
    /// The document-wide EOL kind (`EolMap` is the authority for mixed files).
    pub eol: EolKind,
    /// True when decoding replaced malformed bytes: the buffer is **read-only**.
    pub lossy: bool,
    /// True when this buffer may be saved (lossless and not the read-only viewer).
    pub writable: bool,
    /// The large-file tier.
    pub tier: Tier,
    /// Why the document is not T1 (empty for T1).
    pub tier_reasons: Vec<DegradeReason>,
    /// Number of logical lines.
    pub line_count: u32,
    /// The stamp of the bytes this document was opened from (`None` for a new/unsaved document).
    pub base: Option<FileStamp>,
    /// False only for the streamed viewer (T3), which has no line index.
    pub line_index_ready: bool,
}

impl Meta {
    /// The dominant terminator's CM6 `lineSeparator` value, or `None` for a terminator-free file
    /// (CodeMirror then keeps its default, which is the same choice this crate makes on save:
    /// there are no terminators to preserve).
    #[must_use]
    pub fn dominant_line_separator(&self, eol: &EolMap) -> Option<&'static str> {
        eol.dominant().map(Eol::as_str)
    }

    /// A one-line human note for the status bar (empty for a normal T1 writable UTF-8 file).
    #[must_use]
    pub fn status_note(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.lossy {
            parts.push("invalid bytes: opened read-only".to_string());
        }
        if self.encoding != EncodingKind::Utf8 {
            parts.push(format!("encoding {}", self.encoding.label()));
        }
        if self.bom.is_some() {
            parts.push("BOM".to_string());
        }
        if self.eol != EolKind::Lf {
            parts.push(format!("{} line endings", self.eol.label()));
        }
        if self.tier != Tier::T1 {
            parts.push(format!(
                "{}: large file, syntax features limited",
                self.tier.label()
            ));
        }
        parts.join(" · ")
    }
}

/// A decoded document: normalized text + line index + EOL map + encoding decision.
#[derive(Debug, Clone)]
pub struct DocumentText {
    id: BufferId,
    text: String,
    eol: EolMap,
    index: LineIndex,
    detected: Detected,
    meta: Meta,
}

impl DocumentText {
    /// Open a document from file bytes.
    ///
    /// Refuses a file above the T2 cap (`file_tier_exceeded`; the streamed T3 viewer is an engine
    /// window, not a full open), a binary file, BOM-less UTF-16, and an undecodable file. Encodings
    /// that decode with replacements open **lossily**, which makes them read-only rather than
    /// silently re-encoded on save.
    pub fn open(bytes: &[u8], base: Option<FileStamp>) -> Result<Self, DocumentError> {
        let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        if size > T2_MAX_BYTES {
            return Err(DocumentError::TierExceeded {
                size,
                limit: T2_MAX_BYTES,
            });
        }
        let detected = encoding::detect(bytes)?;
        let line_count_u64 = detected.line_count();
        let mut tier = Tier::classify(size, line_count_u64);
        let mut tier_reasons: Vec<DegradeReason> = Vec::new();
        if size > T1_MAX_BYTES {
            tier_reasons.push(DegradeReason::LargeBytes);
        }
        if line_count_u64 > T1_MAX_LINES {
            tier_reasons.push(DegradeReason::ManyLines);
        }
        if detected.eol.run_count() > MAX_EOL_RUNS {
            // A pathologically alternating file: the map itself is the problem. Keep the map (never
            // lose it silently) but degrade the editor, which is what makes the cost visible.
            if tier == Tier::T1 {
                tier = Tier::T2;
            }
            tier_reasons.push(DegradeReason::VaryingEol);
        }
        if tier.is_read_only() {
            tier_reasons.push(DegradeReason::ReadOnlyViewer);
        }
        let line_count = u32::try_from(line_count_u64).unwrap_or(u32::MAX);
        let index = LineIndex::new(&detected.text);
        let meta = Meta {
            encoding: detected.encoding,
            bom: detected.bom,
            eol: detected.eol.kind(),
            lossy: detected.lossy,
            writable: !detected.lossy && !tier.is_read_only(),
            tier,
            tier_reasons,
            line_count,
            base,
            line_index_ready: !tier.is_read_only(),
        };
        Ok(Self {
            id: BufferId::mint(),
            text: detected.text.clone(),
            eol: detected.eol.clone(),
            index,
            detected,
            meta,
        })
    }

    /// The buffer id (stable across renames: the crash-draft journal keys on it).
    #[must_use]
    pub fn id(&self) -> &BufferId {
        &self.id
    }

    /// The normalized text: every terminator is `'\n'`; its UTF-16 length is the CM6 document
    /// length.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The document metadata.
    #[must_use]
    pub fn meta(&self) -> &Meta {
        &self.meta
    }

    /// The EOL run map (the authority on save).
    #[must_use]
    pub fn eol(&self) -> &EolMap {
        &self.eol
    }

    /// The line index.
    #[must_use]
    pub fn index(&self) -> &LineIndex {
        &self.index
    }

    /// The number of logical lines.
    #[must_use]
    pub fn line_count(&self) -> u32 {
        self.index.line_count()
    }

    /// The CM6 `lineSeparator` value for this document.
    #[must_use]
    pub fn line_separator(&self) -> Option<&'static str> {
        self.meta.dominant_line_separator(&self.eol)
    }

    /// Re-stamp the document after a save without rebuilding it.
    pub fn set_base(&mut self, base: Option<FileStamp>) {
        self.meta.base = base;
    }

    /// Replace the text after an edit (the incremental path the tests compare to a full rebuild).
    ///
    /// The caller is the engine's (future) edit route; the webview path rebuilds the document only
    /// on open, so this exists for the line-index property tests and for step 8's agent edits.
    pub fn replace_text(
        &mut self,
        new_text: String,
        edit_start_byte: u32,
    ) -> Result<(), DocumentError> {
        let index = self.index.rebuild_after_edit(&new_text, edit_start_byte);
        self.index = index;
        self.text = new_text;
        self.meta.line_count = self.index.line_count();
        Ok(())
    }

    // ── position crossings (every one of them goes through the LineIndex) ─────────────────────

    /// `(line, utf16 col)` → byte offset.
    pub fn position_to_byte(&self, position: Position) -> Result<ByteOffset, DocumentError> {
        self.index.position_to_byte(&self.text, position)
    }

    /// Byte offset → `(line, utf16 col)`.
    pub fn byte_to_position(&self, byte: ByteOffset) -> Result<Position, DocumentError> {
        self.index.byte_to_position(&self.text, byte)
    }

    /// Absolute CM6 (UTF-16) offset → byte offset.
    pub fn utf16_to_byte(&self, offset: u32) -> Result<ByteOffset, DocumentError> {
        self.index.utf16_to_byte(&self.text, offset)
    }

    /// Byte offset → absolute CM6 (UTF-16) offset.
    pub fn byte_to_utf16(&self, byte: ByteOffset) -> Result<u32, DocumentError> {
        self.index.byte_to_utf16(&self.text, byte)
    }

    /// Byte offset → Unicode scalar index.
    pub fn byte_to_char(&self, byte: ByteOffset) -> Result<CharIndex, DocumentError> {
        self.index.byte_to_char(&self.text, byte)
    }

    /// Unicode scalar index → byte offset.
    pub fn char_to_byte(&self, index: CharIndex) -> Result<ByteOffset, DocumentError> {
        self.index.char_to_byte(&self.text, index)
    }

    /// Validate a CM6 document offset without converting it (the save path's surrogate guard).
    pub fn validate_utf16(&self, offset: u32) -> Result<(), DocumentError> {
        self.index.validate_utf16(&self.text, offset)
    }

    // ── save ─────────────────────────────────────────────────────────────────────────────────

    /// The bytes a save of this document would produce.
    ///
    /// This is where "byte-identical when unedited" is true: the EOL map re-emits the original
    /// terminators, the BOM is re-emitted, UTF-16 is hand-encoded, and every legacy/UTF-16 save is
    /// re-decoded and compared (an unmappable character or a round-trip mismatch is an error).
    /// Above the tier cap it refuses **before** producing bytes.
    pub fn serialize(&self) -> Result<Vec<u8>, DocumentError> {
        if !self.meta.writable {
            // A lossy buffer never writes: there is no representation of the bytes it could not read.
            return Err(DocumentError::Internal {
                message: "this document is read-only (lossy decode or the streamed viewer tier)"
                    .to_string(),
            });
        }
        let bytes = encoding::encode(&self.text, &self.eol, self.meta.encoding, self.meta.bom)?;
        ensure_writable_size(u64::try_from(bytes.len()).unwrap_or(u64::MAX))?;
        Ok(bytes)
    }

    /// Explicitly convert the document to another encoding (the "Save as UTF-8" repair action).
    ///
    /// Conversion is the only way out of a legacy encoding, and it is an explicit, recorded act:
    /// the engine writes the returned bytes and re-reads the file, so the new base digest describes
    /// the converted file. Returns the converted text and the bytes to write.
    pub fn convert(
        &self,
        encoding: EncodingKind,
        bom: Option<Bom>,
    ) -> Result<(DocumentText, Vec<u8>), DocumentError> {
        if let Some(bom) = bom
            && bom.encoding() != encoding
        {
            return Err(DocumentError::Internal {
                message: "the BOM does not match the conversion encoding".to_string(),
            });
        }
        // A lossy buffer keeps its U+FFFD characters: conversion is explicit and the user sees them.
        let bytes = encoding::encode(&self.text, &self.eol, encoding, bom)?;
        ensure_writable_size(u64::try_from(bytes.len()).unwrap_or(u64::MAX))?;
        let decoded = encoding::detect(&bytes)?;
        let mut converted = Self::open(&bytes, None)?;
        converted.detected = decoded;
        converted.meta.lossy = false;
        converted.meta.writable = true;
        converted.meta.base = None;
        Ok((converted, bytes))
    }

    /// The UTF-16 length of the document (the CM6 document length).
    #[must_use]
    pub fn utf16_len(&self) -> u32 {
        self.index.utf16_len()
    }
}

#[cfg(test)]
mod tests {
    use super::DocumentText;
    use crate::encoding::{Bom, EncodingKind};
    use crate::eol::EolKind;
    use crate::error::DocumentError;
    use crate::position::Position;
    use crate::save::FileStamp;
    use crate::tier::Tier;
    use codedon_model::FileDigest;

    fn stamp() -> FileStamp {
        FileStamp {
            size: 4,
            modified_ms: Some(1_700_000_000_000),
            digest: FileDigest::parse(
                "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
            )
            .expect("digest"),
        }
    }

    #[test]
    fn open_classifies_and_preserves_meta() {
        let doc = DocumentText::open(b"fn main() {}\n", Some(stamp())).expect("open");
        assert_eq!(doc.meta().encoding, EncodingKind::Utf8);
        assert_eq!(doc.meta().bom, None);
        assert_eq!(doc.meta().eol, EolKind::Lf);
        assert!(!doc.meta().lossy);
        assert!(doc.meta().writable);
        assert_eq!(doc.meta().tier, Tier::T1);
        assert!(doc.meta().line_index_ready);
        assert_eq!(doc.line_count(), 2);
        assert_eq!(doc.meta().base, Some(stamp()));
        assert_eq!(doc.text(), "fn main() {}\n");
        assert_eq!(doc.id().as_str().len(), 36);
    }

    #[test]
    fn unedited_save_is_byte_identical_for_every_encoding_and_eol() {
        let cases: Vec<Vec<u8>> = vec![
            b"plain\n".to_vec(),
            b"crlf\r\nlines\r\n".to_vec(),
            b"mixed\r\nline\nend\r".to_vec(),
            "cjk \u{3053}\u{3093}\u{306b}\u{3061}\u{306f}\n"
                .as_bytes()
                .to_vec(),
            "emoji \u{1f600}\n".as_bytes().to_vec(),
            {
                let mut bytes = Bom::Utf8.bytes().to_vec();
                bytes.extend_from_slice(b"bom\n");
                bytes
            },
            {
                let mut bytes = Bom::Utf16Le.bytes().to_vec();
                for unit in "utf16 \u{3053}\r\n".encode_utf16() {
                    bytes.extend_from_slice(&unit.to_le_bytes());
                }
                bytes
            },
        ];
        for bytes in cases {
            let doc = DocumentText::open(&bytes, None).expect("open");
            assert_eq!(doc.serialize().expect("serialize"), bytes);
        }
    }

    #[test]
    fn positions_map_through_the_document() {
        let doc = DocumentText::open("a\u{1f600}b\nc\n".as_bytes(), None).expect("open");
        let byte = doc.position_to_byte(Position::new(0, 3)).expect("byte");
        assert_eq!(doc.byte_to_utf16(byte).expect("utf16"), 3);
        assert!(doc.position_to_byte(Position::new(0, 2)).is_err());
        assert!(doc.validate_utf16(2).is_err());
        assert!(doc.validate_utf16(3).is_ok());
    }

    #[test]
    fn a_lossy_document_is_read_only_and_refuses_to_serialize() {
        let mut bytes = Bom::Utf16Le.bytes().to_vec();
        bytes.extend_from_slice(&[0x00, 0xD8, b'o', 0x00]);
        let doc = DocumentText::open(&bytes, None).expect("open");
        assert!(doc.meta().lossy);
        assert!(!doc.meta().writable);
        assert!(matches!(
            doc.serialize(),
            Err(DocumentError::Internal { .. })
        ));
        assert!(doc.meta().status_note().contains("read-only"));
    }

    #[test]
    fn conversion_rewrites_the_encoding_and_bom() {
        let mut bytes = b"caf".to_vec();
        bytes.push(0xE9);
        bytes.push(b'\n');
        let doc = DocumentText::open(&bytes, None).expect("open");
        assert_eq!(doc.meta().encoding.label(), "windows-1252");
        let (converted, utf8) = doc
            .convert(EncodingKind::Utf8, Some(Bom::Utf8))
            .expect("convert");
        assert_eq!(converted.meta().encoding, EncodingKind::Utf8);
        assert_eq!(converted.meta().bom, Some(Bom::Utf8));
        assert_eq!(utf8, "\u{feff}caf\u{00e9}\n".as_bytes());
        assert_eq!(converted.text(), "caf\u{00e9}\n");
    }

    #[test]
    fn a_file_above_the_t2_cap_is_refused_not_truncated() {
        let oversized = vec![b'a'; (crate::tier::T2_MAX_BYTES + 1) as usize];
        let error = DocumentText::open(&oversized, None).expect_err("oversize");
        assert!(matches!(error, DocumentError::TierExceeded { .. }));
        assert_eq!(error.wire_code(), "file_tier_exceeded");
    }

    #[test]
    fn replace_text_keeps_the_index_consistent() {
        let mut doc = DocumentText::open(b"one\ntwo\n", None).expect("open");
        doc.replace_text("one\nTWO!\nthree\n".to_string(), 4)
            .expect("edit");
        assert_eq!(doc.line_count(), 4);
        assert_eq!(
            doc.byte_to_position(crate::ByteOffset(9)).expect("pos"),
            Position::new(2, 0)
        );
    }
}
