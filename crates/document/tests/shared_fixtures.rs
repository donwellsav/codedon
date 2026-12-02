//! Shared-fixture gate: the position mapping in Rust and the UTF-16 helpers in TypeScript read the
//! **same** `fixtures/editor/positions.json` (step-7 research §3.2: "a golden fixture set used by
//! both Rust and the TS adapter tests so the two sides cannot drift").
//!
//! The Rust side is authoritative; the TypeScript test (`src/lib/editor/__tests__/primary.test.ts`)
//! asserts the same numbers through `@codemirror/state`.

use std::path::PathBuf;

use codedon_document::{EolMap, LineIndex, Position};
use serde_json::Value;

fn fixtures_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
        .join("editor")
        .join("positions.json")
}

fn fixtures() -> Value {
    let text = std::fs::read_to_string(fixtures_path()).expect("the shared fixture file exists");
    serde_json::from_str(&text).expect("the shared fixture file is JSON")
}

#[test]
fn the_shared_position_fixtures_map_exactly() {
    let fixtures = fixtures();
    let cases = fixtures["cases"].as_array().expect("cases");
    assert!(!cases.is_empty(), "the shared fixture set is empty");
    for case in cases {
        let name = case["name"].as_str().expect("name");
        let text = case["text"].as_str().expect("text");
        let index = LineIndex::new(text);
        for position in case["positions"].as_array().expect("positions") {
            let line = u32::try_from(position["line"].as_u64().expect("line")).expect("u32");
            let column = u32::try_from(position["utf16Col"].as_u64().expect("col")).expect("u32");
            let expected =
                u32::try_from(position["byteOffset"].as_u64().expect("byte")).expect("u32");
            let mapped = index
                .position_to_byte(text, Position::new(line, column))
                .unwrap_or_else(|error| panic!("{name}: ({line},{column}) refused: {error}"));
            assert_eq!(mapped.get(), expected, "{name}: ({line},{column})");
            assert_eq!(
                index.byte_to_position(text, mapped).expect("back"),
                Position::new(line, column),
                "{name}: round-trip ({line},{column})"
            );
        }
        for position in case["surrogateSplits"].as_array().expect("surrogateSplits") {
            let line = u32::try_from(position["line"].as_u64().expect("line")).expect("u32");
            let column = u32::try_from(position["utf16Col"].as_u64().expect("col")).expect("u32");
            assert!(
                index
                    .position_to_byte(text, Position::new(line, column))
                    .is_err(),
                "{name}: the surrogate split at ({line},{column}) must be refused"
            );
        }
    }
}

#[test]
fn the_shared_eol_fixtures_round_trip() {
    let fixtures = fixtures();
    for case in fixtures["eolMaps"].as_array().expect("eolMaps") {
        let original = case["original"].as_str().expect("original");
        let normalized = case["normalized"].as_str().expect("normalized");
        let wire = case["wire"].as_str().expect("wire");
        let (scanned, map) = EolMap::scan(original);
        assert_eq!(&scanned, normalized, "{original:?}");
        assert_eq!(map.encode_wire(), wire, "{original:?}");
        assert_eq!(
            map.apply(&scanned).expect("apply"),
            original,
            "{original:?}"
        );
        let dominant = match case["dominant"].as_str() {
            Some("lf") => Some(codedon_document::Eol::Lf),
            Some("crlf") => Some(codedon_document::Eol::CrLf),
            Some("cr") => Some(codedon_document::Eol::Cr),
            _ => None,
        };
        assert_eq!(map.dominant(), dominant, "{original:?}");
    }
}
