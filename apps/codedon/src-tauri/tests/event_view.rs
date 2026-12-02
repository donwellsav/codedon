//! The event-view wire gate: the shell's SSE frame views parse the **contract goldens**.
//!
//! The engine's event values are `codedon-model` types with hand-written serializers, so `ts-rs`
//! cannot derive their TypeScript; the shell parses them into the views in
//! `src/engine/event_view.rs`. This test closes the drift: every golden the engine's own contract
//! test byte-compares is parsed here, and re-serialized to the identical JSON. A wire change without
//! a matching view fails here, before any UI sees it.

use std::path::{Path, PathBuf};

use codedon_shell::engine::{EngineEventView, SseGapView};

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("..")
        .join("contract")
        .join("v1")
        .join("golden")
}

fn read_golden(name: &str) -> serde_json::Value {
    let path = golden_dir().join(format!("{name}.json"));
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    serde_json::from_str(&text)
        .unwrap_or_else(|error| panic!("{} is not JSON: {error}", path.display()))
}

#[test]
fn the_event_envelope_golden_parses_into_the_view_and_round_trips() {
    let json = read_golden("EventEnvelope");
    let view: EngineEventView =
        serde_json::from_value(json.clone()).expect("the envelope view parses the contract golden");
    assert!(!view.id.is_empty());
    assert!(!view.event_type.is_empty());
    let re_serialized = serde_json::to_value(&view).expect("view serializes");
    assert_eq!(
        re_serialized, json,
        "the view must round-trip the wire shape"
    );
}

#[test]
fn the_gap_golden_parses_into_the_view_and_requires_a_resync() {
    let json = read_golden("SseGap");
    let view: SseGapView =
        serde_json::from_value(json.clone()).expect("the gap view parses the contract golden");
    assert!(!view.id.is_empty());
    assert!(!view.reason.is_empty());
    assert!(view.requires_resync());
    let re_serialized = serde_json::to_value(&view).expect("view serializes");
    assert_eq!(
        re_serialized, json,
        "the view must round-trip the wire shape"
    );
}

#[test]
fn every_gap_reason_in_the_contract_vocabulary_round_trips() {
    // The golden is `{"reasons": [...]}` (the vocabulary type is a small document, not a bare array).
    let vocabulary = read_golden("GapReasonVocabulary");
    let reasons = vocabulary["reasons"]
        .as_array()
        .expect("the vocabulary golden carries a reasons array")
        .iter()
        .map(|value| value.as_str().expect("a reason string").to_string())
        .collect::<Vec<_>>();
    assert_eq!(reasons.len(), 6, "the closed vocabulary has six reasons");
    for reason in reasons {
        let json =
            serde_json::json!({ "id": "evt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6", "reason": reason });
        let gap: SseGapView = serde_json::from_value(json).expect("gap reason");
        assert_eq!(gap.reason, reason);
        assert!(gap.requires_resync());
    }
}
