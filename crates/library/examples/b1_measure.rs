//! Phase B1 measurements: the numbers quoted in `docs/scaffold-phase-b1-evidence.md`.
//!
//! ```text
//! cargo run -q -p codedon-library --features pdf --example b1_measure -- --root ../scraplibrary
//! cargo run -q -p codedon-library --features pdf --example b1_measure -- --root ../scraplibrary --verify
//! ```
//!
//! Deterministic input, wall-clock output: this is a measurement tool, not a gate. The gates are
//! the tests (`search_parity`, `fixture_tree`, `report_real`) and the write/no-write assertions.

use std::path::PathBuf;
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut root: Option<PathBuf> = None;
    let mut verify = false;
    let mut args = std::env::args().skip(1);
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--root" => root = args.next().map(PathBuf::from),
            "--verify" => verify = true,
            other => return Err(format!("unknown argument {other:?}").into()),
        }
    }
    let root = root
        .or_else(|| {
            std::env::var("CODEDON_LIBRARY_ROOT")
                .ok()
                .map(PathBuf::from)
        })
        .ok_or("no --root")?;
    let started = Instant::now();
    let library = codedon_library::Library::open(&root)?;
    let open_ms = started.elapsed().as_millis();

    let entries = library.catalog().entries().len();
    let files: u64 = library.catalog().raw().stats.files;
    let bytes = library.catalog().raw().stats.bytes;
    let mut search_total = 0u128;
    let queries = [
        "pdf",
        "parsers",
        "audio dsp",
        "docx word",
        "gpu",
        "font",
        "craft-aaf",
        "media",
        "platform",
        "agents",
    ];
    for query in queries {
        let request = codedon_library::SearchRequest {
            query: query.to_string(),
            limit: 24,
            ..Default::default()
        };
        let started = Instant::now();
        let page = library.search(&request)?;
        search_total += started.elapsed().as_micros();
        assert!(page.total > 0, "{query} returned nothing");
    }
    let search_avg_us = search_total / queries.len() as u128;
    let empty = codedon_library::SearchRequest::default();
    let started = Instant::now();
    let all_page = library.search(&empty)?;
    let empty_query_ms = started.elapsed().as_micros() as f64 / 1000.0;

    let started = Instant::now();
    for entry in library.catalog().entries() {
        let _ = library.record(&entry.id)?;
    }
    let record_all_ms = started.elapsed().as_millis();

    let started = Instant::now();
    let mut context_bytes = 0usize;
    for entry in library.catalog().entries().iter().take(10) {
        let pack = library.context_pack(&entry.id, None)?;
        context_bytes += pack.bytes;
    }
    let context_10_ms = started.elapsed().as_millis();

    let started = Instant::now();
    let report = library.report_model();
    let artifacts = codedon_library::render_model(&report)?;
    let report_ms = started.elapsed().as_millis();

    let mut verify_ms = serde_json::Value::Null;
    let mut verify_problems = serde_json::Value::Null;
    let mut verify_files = serde_json::Value::Null;
    let mut verify_licence_files = serde_json::Value::Null;
    if verify {
        let started = Instant::now();
        let report = library.verify(|_done, _total| {});
        verify_ms = serde_json::json!(started.elapsed().as_millis());
        verify_files = serde_json::json!(report.files);
        verify_licence_files = serde_json::json!(report.licence_files);
        verify_problems = serde_json::json!(report.problems.len());
    }

    let licence = library.catalog().licence_summary();
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "root": root.display().to_string(),
            "catalog_digest": library.catalog_digest(),
            "entries": entries,
            "payload_files": files,
            "payload_bytes": bytes,
            "open_ms": open_ms,
            "search_avg_us": search_avg_us,
            "empty_query_ms": empty_query_ms,
            "empty_query_total": all_page.total,
            "record_all_ms": record_all_ms,
            "context_10_ms": context_10_ms,
            "context_10_bytes": context_bytes,
            "report_ms": report_ms,
            "report_digest": report.digest,
            "report_page_count": artifacts.page_count,
            "report_pdf_bytes": artifacts.pdf.as_ref().map(Vec::len),
            "report_typst_chars": artifacts.typst_source.len(),
            "verify_ms": verify_ms,
            "verify_files": verify_files,
            "verify_licence_files": verify_licence_files,
            "verify_problems": verify_problems,
            "licences_backed": licence.backed,
            "licences_noassertion": licence.noassertion,
            "claims": library.claims().claims.len(),
            "attribution_repositories": library.attribution().repositories.len(),
            "formats_rows": library.catalog().formats().rows.len(),
            "bundles": library.bundles().len(),
        }))?
    );
    Ok(())
}
