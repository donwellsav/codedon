//! Generate the Phase B1 library report artifacts from a library root.
//!
//! ```text
//! cargo run -p codedon-library --features pdf --example gen_report -- \
//!     --root ../scraplibrary --out docs/report
//! ```
//!
//! Writes `report.pdf` (feature `pdf`), `report.html`, `report.md`, `report.typ` and
//! `report.manifest.json`. The manifest carries the coverage facts the report gate asserts
//! (every id exactly once, claims rows, attribution rows, licence split, NOASSERTION notes).
//! Deterministic: the timestamp is the catalog's `generated_at` unless `SOURCE_DATE_EPOCH` is set.

use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut root: Option<PathBuf> = None;
    let mut out = PathBuf::from("docs/report");
    let mut args = std::env::args().skip(1);
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--root" => root = args.next().map(PathBuf::from),
            "--out" => out = args.next().map(PathBuf::from).unwrap_or(out),
            "--help" | "-h" => {
                println!("usage: gen_report --root <library-root> [--out <directory>]");
                return Ok(());
            }
            other => return Err(format!("unknown argument {other:?}").into()),
        }
    }
    let root = root
        .or_else(|| {
            std::env::var("CODEDON_LIBRARY_ROOT")
                .ok()
                .map(PathBuf::from)
        })
        .ok_or("no --root and no CODEDON_LIBRARY_ROOT")?;
    let started = std::time::Instant::now();
    let library = codedon_library::Library::open(&root)?;
    let model = library.report_model();
    #[cfg(feature = "pdf")]
    if std::env::var("CODEDON_DUMP_TYPST").is_ok() {
        std::fs::create_dir_all(&out)?;
        let source = codedon_library::report::typst_pdf::typst_source(&model);
        std::fs::write(out.join("report.typ"), source)?;
        println!(
            "wrote {} (typst source dump)",
            out.join("report.typ").display()
        );
    }
    let artifacts = codedon_library::render_model(&model)?;
    std::fs::create_dir_all(&out)?;
    let write = |name: &str, bytes: &[u8]| -> Result<(), Box<dyn std::error::Error>> {
        let path = out.join(name);
        std::fs::write(&path, bytes)?;
        println!("wrote {} ({} bytes)", path.display(), bytes.len());
        Ok(())
    };
    write("report.html", artifacts.html.as_bytes())?;
    write("report.md", artifacts.markdown.as_bytes())?;
    write("report.typ", artifacts.typst_source.as_bytes())?;
    let pdf_bytes = {
        #[cfg(feature = "pdf")]
        {
            artifacts.pdf.as_deref()
        }
        #[cfg(not(feature = "pdf"))]
        {
            None
        }
    };
    if let Some(pdf) = pdf_bytes {
        write("report.pdf", pdf)?;
    }
    // Coverage facts, computed from the model rather than hard-coded.
    let ids = model.catalog_ids();
    let mut sorted = ids.clone();
    sorted.sort();
    sorted.dedup();
    let unique = sorted.len() == ids.len();
    let attribution_rows = library.attribution();
    let claims = library.claims().claims.len();
    let attribution = attribution_rows.repositories.len();
    let licence = library.catalog().licence_summary();
    let noassertion_notes: Vec<String> = attribution_rows
        .noassertion
        .iter()
        .map(|row| row.note.clone())
        .collect();
    let manifest = serde_json::json!({
        "format": "codedon-library-report-manifest/1",
        "catalog_digest": library.catalog_digest(),
        "generated_at": model.generated_at,
        "report_digest": model.digest,
        "typst_version": model.typst_version,
        "fonts": model.fonts,
        "artifacts": {
            "pdf": pdf_bytes.is_some(),
            "html_bytes": artifacts.html.len(),
            "markdown_bytes": artifacts.markdown.len(),
            "pdf_bytes": pdf_bytes.map(|bytes| bytes.len()),
            "page_count": artifacts.page_count,
        },
        "coverage": {
            "ids": ids.len(),
            "unique_ids": unique,
            "claims": claims,
            "attribution_repositories": attribution,
            "licences_backed": licence.backed,
            "licences_noassertion": licence.noassertion,
            "noassertion_notes": noassertion_notes,
            "formats_rows": library.catalog().formats().rows.len(),
            "bundles": library.bundles().len(),
            "remediation": "every id appears exactly once; page count is not a parity gate",
        },
    });
    write(
        "report.manifest.json",
        serde_json::to_string_pretty(&manifest)?.as_bytes(),
    )?;
    println!(
        "report: {} ids, {} claims, {} attribution rows, {}/{} licences, {:.0} ms",
        ids.len(),
        claims,
        attribution,
        licence.backed,
        licence.noassertion,
        started.elapsed().as_millis()
    );
    Ok(())
}
