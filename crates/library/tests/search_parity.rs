//! Gate G2: semantic replay of the old library's search and record projections.
//!
//! The reference fixture (`tests/fixtures/search_parity.json`) is produced from the old repo's own
//! Python ranker (`tools/b1_reference_dump.py` runs `scraplibrary/tools/studio.py`), so this test
//! compares against the implementation the old engine ported, not against a second copy of our own
//! code. The test is skipped (with a printed reason) when the old checkout is absent — CI runs it
//! with `CODEDON_LIBRARY_ROOT` pointing at a fixture copy of the generated data.
//!
//! Differences are recorded in `contract/v1/CHANGELOG.md` when they are deliberate: server-side
//! sort over the whole filtered set is the one intentional behaviour change (research §5.4).

mod common;

use codedon_library::{Library, SearchRequest};
use serde_json::Value;

/// Open the library under test: the real checkout when present, else the synthetic root built
/// from the same old-engine projections. The second value is `true` when it is synthetic.
fn open_library() -> (tempfile::TempDir, bool, Library) {
    let (temp, synthetic) = common::root();
    let root = if synthetic {
        temp.path().to_path_buf()
    } else {
        common::real_root().expect("a real root was found by common::root")
    };
    let library = Library::open(&root).expect("open the library root");
    (temp, synthetic, library)
}

fn fixture() -> Value {
    common::fixture()
}

#[test]
fn search_pages_equal_the_old_engine_ranker() {
    let (_temp, synthetic, library) = open_library();
    if synthetic {
        eprintln!("G2 runs against the synthetic root built from the old engine's projections");
    }
    let fixture = fixture();
    let mut checked = 0usize;
    for expected in fixture["pages"].as_array().expect("pages") {
        let request = &expected["request"];
        let query = request["query"].as_str().unwrap_or_default();
        let search = SearchRequest {
            query: query.to_string(),
            kind: request["kind"].as_str().unwrap_or_default().to_string(),
            category: request["category"].as_str().unwrap_or_default().to_string(),
            build: request["build"].as_str().unwrap_or_default().to_string(),
            sort: "relevance".to_string(),
            offset: request["offset"].as_u64().unwrap_or(0) as usize,
            limit: request["limit"].as_u64().unwrap_or(24) as usize,
        };
        let page = library.search(&search).expect("search");
        assert_eq!(
            page.total,
            expected["total"].as_u64().unwrap() as usize,
            "total for {search:?}"
        );
        assert_eq!(
            page.returned,
            expected["returned"].as_u64().unwrap() as usize,
            "returned for {search:?}"
        );
        assert_eq!(page.has_more, expected["has_more"].as_bool().unwrap());
        let expected_rows = expected["results"].as_array().expect("results");
        for (index, row) in expected_rows.iter().enumerate() {
            let actual = &page.entries[index];
            assert_eq!(
                actual.id,
                row["id"].as_str().unwrap(),
                "row {index} of {search:?}"
            );
            assert_eq!(actual.kind, row["kind"].as_str().unwrap());
            assert_eq!(
                actual.category,
                row["category"].as_str().unwrap_or_default()
            );
            assert_eq!(actual.title, row["title"].as_str().unwrap_or_default());
            assert_eq!(
                actual.license,
                row["license"].as_str().unwrap_or_default(),
                "licence for {}",
                actual.id
            );
            assert_eq!(actual.build, row["build"].as_str().unwrap_or_default());
            assert_eq!(
                actual.closure_size,
                row["closure_size"].as_u64().unwrap() as usize
            );
            assert_eq!(actual.file_count, row["file_count"].as_u64().unwrap());
            assert_eq!(actual.lines, row["lines"].as_u64().unwrap());
            let expected_score = row["score"].as_f64().unwrap();
            assert!(
                (actual.score - expected_score).abs() < 1e-9,
                "score for {}: {} != {expected_score}",
                actual.id,
                actual.score
            );
            let expected_matched: Vec<&str> = row["matched"]
                .as_array()
                .unwrap()
                .iter()
                .map(|term| term.as_str().unwrap())
                .collect();
            let actual_matched: Vec<&str> = actual.matched.iter().map(String::as_str).collect();
            assert_eq!(
                actual_matched, expected_matched,
                "matched for {}",
                actual.id
            );
            checked += 1;
        }
        // Facets and counts come from the same filtered set.
        for (actual, expected) in page.facets.kinds.iter().zip(
            expected["facets"]["kinds"]
                .as_array()
                .expect("kind facets")
                .iter(),
        ) {
            assert_eq!(actual.value, expected["value"].as_str().unwrap());
            assert_eq!(actual.count, expected["count"].as_u64().unwrap());
        }
        for (actual, expected) in page.facets.categories.iter().zip(
            expected["facets"]["categories"]
                .as_array()
                .expect("category facets")
                .iter(),
        ) {
            assert_eq!(actual.value, expected["value"].as_str().unwrap());
            assert_eq!(actual.count, expected["count"].as_u64().unwrap());
        }
        for (actual, expected) in page.facets.builds.iter().zip(
            expected["facets"]["builds"]
                .as_array()
                .expect("build facets")
                .iter(),
        ) {
            assert_eq!(actual.value, expected["value"].as_str().unwrap());
            assert_eq!(actual.count, expected["count"].as_u64().unwrap());
        }
    }
    assert!(checked > 0, "the fixture must exercise rows");
    eprintln!("G2 search parity: {checked} ranked rows compared");
}

#[test]
fn every_record_projection_matches_the_old_engine() {
    let (_temp, synthetic, library) = open_library();
    if synthetic {
        eprintln!("G2 runs against the synthetic root built from the old engine's projections");
    }
    let fixture = fixture();
    let records = fixture["records"].as_array().expect("records");
    let mut checked = 0usize;
    for expected in records {
        let id = expected["id"].as_str().unwrap();
        let record = library.record(id).expect("record");
        let entry = &record.entry;
        assert_eq!(entry.id, id);
        assert_eq!(entry.kind, expected["kind"].as_str().unwrap());
        assert_eq!(
            entry.category,
            expected["category"].as_str().unwrap_or_default()
        );
        assert_eq!(entry.title, expected["title"].as_str().unwrap_or_default());
        assert_eq!(
            entry.summary,
            expected["summary"].as_str().unwrap_or_default()
        );
        assert_eq!(
            entry.license,
            expected["license"].as_str().unwrap_or_default()
        );
        assert_eq!(entry.notes, expected["notes"].as_str().unwrap_or_default());
        assert_eq!(entry.lines, expected["lines"].as_u64().unwrap_or(0));
        assert_eq!(entry.tests, expected["tests"].as_u64().unwrap_or(0));
        assert_eq!(
            entry.file_count,
            expected["file_count"].as_u64().unwrap_or(0)
        );
        assert_eq!(entry.bytes, expected["bytes"].as_u64().unwrap_or(0));
        assert_eq!(
            entry.scrap_path,
            expected["scrap_path"].as_str().unwrap_or_default()
        );
        assert_eq!(
            entry.closure,
            expected["closure"]
                .as_array()
                .unwrap()
                .iter()
                .map(|value| value.as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        );
        assert_eq!(
            entry.deps,
            expected["deps"]
                .as_array()
                .unwrap()
                .iter()
                .map(|value| value.as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        );
        assert_eq!(
            entry.source.repo,
            expected["source"]["repo"].as_str().unwrap()
        );
        assert_eq!(
            entry.source.commit,
            expected["source"]["commit"].as_str().unwrap()
        );
        assert_eq!(
            entry.source.url,
            expected["source"]["url"].as_str().map(str::to_string)
        );
        assert_eq!(
            record.build.status,
            expected["build"]["status"].as_str().unwrap()
        );
        if !synthetic {
            assert_eq!(
                record.payload.hash,
                expected["payload_hash"].as_str().map(str::to_string),
                "payload digest for {id}"
            );
        }
        checked += 1;
    }
    assert_eq!(checked, 322, "the fixture carries all 322 records");
    eprintln!("G2 record parity: {checked} projections compared");
}

#[test]
fn counts_and_licence_split_match_the_fixture() {
    let (_temp, synthetic, library) = open_library();
    if synthetic {
        eprintln!("G2 runs against the synthetic root built from the old engine's projections");
    }
    let fixture = fixture();
    let catalog = library.catalog();
    assert_eq!(
        catalog.entries().len(),
        fixture["counts"]["entries"].as_u64().unwrap() as usize
    );
    let summary = library.status().licence.expect("licence summary");
    assert_eq!(summary.backed, 316);
    assert_eq!(summary.noassertion, 6);
    for (name, expected) in fixture["licences"].as_object().unwrap() {
        let actual = summary
            .top
            .iter()
            .find(|count| &count.license == name)
            .map(|count| count.count)
            .unwrap_or(0);
        assert_eq!(actual, expected.as_u64().unwrap(), "licence {name}");
    }
    // Every one of the 322 entries is reachable by id; the kind counts are the fixture's.
    for expected in fixture["records"].as_array().unwrap() {
        let id = expected["id"].as_str().unwrap();
        assert!(catalog.entry(id).is_some(), "{id} must be reachable");
    }
    let ids: Vec<&str> = catalog
        .entries()
        .iter()
        .map(|entry| entry.id.as_str())
        .collect();
    assert_eq!(ids.len(), 322);
    assert_eq!(catalog.claims().claims.len(), 174);
    assert_eq!(catalog.attribution().repositories.len(), 29);
    assert_eq!(catalog.formats().rows.len(), 204);
    assert_eq!(catalog.bundles().len(), 6);
}
