//! Phase B1b: the extras indexes and the record usage snippets.
//!
//! The synthetic root carries small, real-shaped copies of the seven generated indexes and the
//! two snippet indexes. What is asserted: every old extra is surfaced (and an absent file is
//! reported unavailable, never empty), rows project the recorded fields, search/paging is over the
//! filtered set, and a record's snippets are the recorded call sites/examples — no invented text.

mod common;

use codedon_library::{Library, LibraryError};

fn open() -> (tempfile::TempDir, Library) {
    // Always the deterministic synthetic tree: the tests must not depend on a local old checkout.
    let temp = tempfile::TempDir::new().expect("temp dir");
    common::build(temp.path());
    let library = Library::open(temp.path()).expect("open synthetic library");
    (temp, library)
}

#[test]
fn every_extra_is_surfaced_with_its_rows() {
    let (_temp, library) = open();
    let extras = library.extras().expect("extras");
    let ids: Vec<&str> = extras.iter().map(|extra| extra.summary.id).collect();
    assert_eq!(
        ids,
        vec![
            "wiki",
            "workflows",
            "corpora",
            "tools",
            "dependencies",
            "app-docs",
            "languages"
        ]
    );
    assert!(extras.iter().all(|extra| extra.summary.available));
    let by_id = |id: &str| {
        extras
            .iter()
            .find(|extra| extra.summary.id == id)
            .expect("extra")
    };
    assert_eq!(by_id("wiki").rows.len(), 2);
    assert_eq!(by_id("workflows").rows.len(), 1);
    assert_eq!(by_id("corpora").rows.len(), 1);
    assert_eq!(by_id("tools").rows.len(), 2);
    assert_eq!(by_id("dependencies").rows.len(), 1);
    assert_eq!(by_id("app-docs").rows.len(), 1);
    assert_eq!(by_id("languages").rows.len(), 1);
    // The wiki index records that its upstream has no licence: that caveat is carried, verbatim.
    assert!(
        by_id("wiki")
            .summary
            .note
            .as_deref()
            .is_some_and(|note| note.contains("no licence file"))
    );
}

#[test]
fn an_absent_index_is_unavailable_with_the_file_name() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    common::build(temp.path());
    std::fs::remove_file(temp.path().join("catalog/wiki.json")).expect("remove wiki index");
    let library = Library::open(temp.path()).expect("open");
    let wiki = library.extra("wiki").expect("wiki extra");
    assert!(!wiki.summary.available);
    assert_eq!(wiki.summary.rows, 0);
    assert!(wiki.rows.is_empty());
    assert!(
        wiki.summary
            .note
            .as_deref()
            .is_some_and(|note| note.contains("catalog/wiki.json"))
    );
}

#[test]
fn pages_filter_and_report_over_the_whole_set() {
    let (_temp, library) = open();
    let wiki = library.extra("wiki").expect("wiki");
    let page = wiki.page("", 0, 1);
    assert_eq!(page.total, 2);
    assert_eq!(page.returned, 1);
    assert!(page.has_more);

    let filtered = wiki.page("wordcraft", 0, 200);
    assert_eq!(filtered.total, 1);
    assert_eq!(
        filtered.rows[0].values.get("title").map(String::as_str),
        Some("AI agents")
    );
    // The query is echoed and trimmed.
    assert_eq!(wiki.page("  vectorcraft ", 0, 200).query, "vectorcraft");
}

#[test]
fn an_unknown_extra_is_a_typed_error() {
    let (_temp, library) = open();
    match library.extra("nope") {
        Err(LibraryError::InvalidPath(message)) => assert!(message.contains("nope")),
        other => panic!("expected invalid path, got {other:?}"),
    }
}

#[test]
fn the_record_carries_real_call_sites_and_examples() {
    let (_temp, library) = open();
    let id = common::fixture()["records"][0]["id"]
        .as_str()
        .expect("fixture record id")
        .to_string();
    let snippets = library.snippets(&id).expect("snippets");
    assert_eq!(snippets.total, 3);
    assert!(!snippets.truncated);
    assert_eq!(snippets.items.len(), 3);
    assert_eq!(snippets.items[0].kind, "call-site");
    assert_eq!(snippets.items[0].app, "filmcraft");
    assert_eq!(snippets.items[0].line, 66);
    assert!(snippets.items[0].text.contains("from_project"));
    assert!(
        snippets
            .items
            .iter()
            .any(|snippet| snippet.kind == "example" && snippet.file == "aaf/README.md")
    );
    // Every snippet names where it was recorded; nothing is fabricated.
    assert!(
        snippets
            .items
            .iter()
            .all(|snippet| !snippet.text.is_empty())
    );
}

#[test]
fn a_record_without_recorded_snippets_is_empty_not_invented() {
    let (_temp, library) = open();
    // The fixture records usage for one id only; pick any other catalog entry.
    let indexed = common::fixture()["records"][0]["id"]
        .as_str()
        .expect("fixture record id")
        .to_string();
    let page = library
        .search(&codedon_library::SearchRequest {
            query: String::new(),
            kind: String::new(),
            category: String::new(),
            build: String::new(),
            sort: "id".to_string(),
            offset: 0,
            limit: 50,
        })
        .expect("search");
    let id = page
        .entries
        .iter()
        .map(|row| row.id.clone())
        .find(|candidate| candidate != &indexed)
        .expect("a second record");
    let snippets = library.snippets(&id).expect("snippets");
    assert_eq!(snippets.total, 0);
    assert!(snippets.items.is_empty());
}

#[test]
fn snippets_for_an_unknown_record_are_refused() {
    let (_temp, library) = open();
    match library.snippets("no-such-record") {
        Err(LibraryError::UnknownScrap(_)) => {}
        other => panic!("expected unknown scrap, got {other:?}"),
    }
    match library.snippets("NOT A VALID ID") {
        Err(LibraryError::InvalidScrapId(_)) => {}
        other => panic!("expected invalid scrap id, got {other:?}"),
    }
}
