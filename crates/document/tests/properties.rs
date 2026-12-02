//! Property tests for the position/EOL/line-index laws (research G7-1).
//!
//! The generated corpus is deliberately the one that breaks naive implementations: ASCII mixed
//! with CJK, emoji (BMP and astral, i.e. surrogate pairs), combining marks, tabs, and all three
//! terminators — including mixed runs and no trailing terminator. For every generated document the
//! tests assert:
//!
//! 1. `EolMap::scan`/`apply` is byte-identical to the input;
//! 2. `Position → ByteOffset → Position` and `UTF-16 offset → ByteOffset → UTF-16 offset` round-trip;
//! 3. an incremental `LineIndex` rebuild equals a full rebuild;
//! 4. an unedited `DocumentText::serialize` is byte-identical;
//! 5. a UTF-16 offset inside a surrogate pair is refused, never clamped.

use codedon_document::{DocumentText, Eol, EolMap, LineIndex, Position, T1_MAX_LINES, Tier};
use proptest::prelude::*;

/// The characters a line may contain. Everything here is valid UTF-8 by construction.
fn text_char() -> impl Strategy<Value = char> {
    prop_oneof![
        8 => proptest::char::range('a', 'z'),
        2 => proptest::char::range('0', '9'),
        1 => Just('\t'),
        1 => Just(' '),
        2 => proptest::char::range('\u{4e00}', '\u{9fff}'),
        1 => proptest::char::range('\u{3040}', '\u{309f}'),
        1 => Just('\u{1f600}'),  // astral: a surrogate pair in UTF-16
        1 => Just('\u{1f1ef}'),  // astral regional indicator
        1 => Just('\u{0301}'),   // combining acute
        1 => Just('\u{feff}'),   // ZWNBSP inside a line (not the BOM position)
    ]
}

fn line_text() -> impl Strategy<Value = String> {
    proptest::collection::vec(text_char(), 0..12).prop_map(|chars| chars.into_iter().collect())
}

/// One line and the terminator choice after it: 0 = LF, 1 = CRLF, 2 = CR, 3 = none.
fn parts() -> impl Strategy<Value = Vec<(String, u8)>> {
    proptest::collection::vec((line_text(), 0..=3_u8), 0..8)
}

fn terminator_of(choice: u8) -> Option<Eol> {
    match choice {
        0 => Some(Eol::Lf),
        1 => Some(Eol::CrLf),
        2 => Some(Eol::Cr),
        _ => None,
    }
}

/// Render parts into (original file text, the normalized text the crate should produce).
///
/// Every non-final line gets an explicit terminator (choice 3 on a non-final line means LF): a
/// bare `\r` followed by a forced `\n` would *be* a CRLF in the bytes, which would make the
/// generator produce ambiguous input rather than a document.
fn render(parts: &[(String, u8)]) -> (String, String) {
    let mut original = String::new();
    let mut normalized = String::new();
    let last_index = parts.len().saturating_sub(1);
    for (index, (line, choice)) in parts.iter().enumerate() {
        original.push_str(line);
        normalized.push_str(line);
        // A bare `\r` immediately followed by an empty line whose terminator begins with `\n`
        // would *be* a CRLF in the bytes. Upgrade that choice to CRLF so the generator always
        // produces an unambiguous document (the map cannot represent the ambiguous byte string).
        let next_is_empty = parts
            .get(index + 1)
            .is_some_and(|(next, _)| next.is_empty());
        let mut terminator = match terminator_of(*choice) {
            Some(eol) => Some(eol),
            None if index == last_index => None,
            None => Some(Eol::Lf),
        };
        if terminator == Some(Eol::Cr) && next_is_empty {
            terminator = Some(Eol::CrLf);
        }
        if let Some(eol) = terminator {
            original.push_str(eol.as_str());
            normalized.push('\n');
        }
    }
    (original, normalized)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    #[test]
    fn eol_map_scan_apply_is_byte_identical(parts in parts()) {
        let (original, normalized) = render(&parts);
        let (scanned, map) = EolMap::scan(&original);
        prop_assert_eq!(&scanned, &normalized);
        prop_assert_eq!(map.apply(&scanned).expect("apply"), original);
    }

    #[test]
    fn position_and_utf16_round_trip(parts in parts()) {
        let (original, _) = render(&parts);
        let doc = DocumentText::open(original.as_bytes(), None).expect("open");
        for line in 0..doc.line_count().min(8) {
            let range = doc.index().line_utf16_range(line).expect("range");
            let width = range.1.saturating_sub(range.0).min(16);
            for column in 0..=width {
                let position = Position::new(line, column);
                let Ok(byte) = doc.position_to_byte(position) else {
                    // A column inside a surrogate pair (or past a short line) must be refused.
                    continue;
                };
                prop_assert_eq!(doc.byte_to_position(byte).expect("back"), position);
                let utf16 = doc.byte_to_utf16(byte).expect("utf16");
                prop_assert_eq!(doc.utf16_to_byte(utf16).expect("byte"), byte);
            }
        }
    }

    #[test]
    fn every_byte_boundary_round_trips(parts in parts()) {
        let (original, _) = render(&parts);
        let doc = DocumentText::open(original.as_bytes(), None).expect("open");
        let text = doc.text().to_string();
        for (bytes, _) in text.char_indices().chain(std::iter::once((text.len(), 'x'))) {
            let offset = codedon_document::ByteOffset(u32::try_from(bytes).unwrap());
            let position = doc.byte_to_position(offset).expect("position");
            prop_assert_eq!(doc.position_to_byte(position).expect("byte"), offset);
        }
        // A byte inside a multi-byte character is refused, not clamped.
        for (bytes, character) in text.char_indices() {
            if character.len_utf8() > 1 {
                let inside = codedon_document::ByteOffset(u32::try_from(bytes + 1).unwrap());
                prop_assert!(doc.byte_to_position(inside).is_err());
            }
        }
    }

    #[test]
    fn incremental_line_index_equals_a_full_rebuild(parts in parts()) {
        let (original, _) = render(&parts);
        let doc = DocumentText::open(original.as_bytes(), None).expect("open");
        let text = doc.text().to_string();
        let line = doc.line_count() / 2;
        let (start, _) = doc.index().line_byte_range(line).expect("line");
        let start_index = usize::try_from(start).unwrap().min(text.len());
        let mut edited = String::new();
        edited.push_str(&text[..start_index]);
        edited.push_str("inserted\nline\n");
        edited.push_str(&text[start_index..]);
        let incremental = doc.index().rebuild_after_edit(&edited, start);
        let full = LineIndex::new(&edited);
        prop_assert_eq!(incremental, full);
    }

    #[test]
    fn an_unedited_save_is_byte_identical(parts in parts()) {
        let (original, _) = render(&parts);
        let doc = DocumentText::open(original.as_bytes(), None).expect("open");
        prop_assert_eq!(doc.serialize().expect("serialize"), original.as_bytes());
    }

    #[test]
    fn a_surrogate_split_is_refused(parts in parts()) {
        let (original, _) = render(&parts);
        let doc = DocumentText::open(original.as_bytes(), None).expect("open");
        let text = doc.text().to_string();
        for (index, character) in text.char_indices() {
            if character.len_utf16() != 2 {
                continue;
            }
            let utf16 = doc
                .byte_to_utf16(codedon_document::ByteOffset(u32::try_from(index).unwrap()))
                .expect("utf16");
            prop_assert!(doc.validate_utf16(utf16).is_ok());
            prop_assert!(doc.validate_utf16(utf16 + 1).is_err(), "the second unit of a pair must split");
        }
    }

    #[test]
    fn tiers_match_the_documented_thresholds(
        size in 0_u64..=codedon_document::T2_MAX_BYTES + 1,
        lines in 0_u64..500_000,
    ) {
        let tier = Tier::classify(size, lines);
        if size > codedon_document::T2_MAX_BYTES {
            prop_assert_eq!(tier, Tier::T3);
        } else if size > codedon_document::T1_MAX_BYTES || lines > T1_MAX_LINES {
            prop_assert_eq!(tier, Tier::T2);
        } else {
            prop_assert_eq!(tier, Tier::T1);
        }
    }
}
