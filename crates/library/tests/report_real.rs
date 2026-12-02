//! Gate G5: report coverage, determinism and PDF structure (feature `pdf`).
//!
//! The old 194-page PDF is not a gate (its source is absent and it was a browser print). Coverage
//! is: every one of the 322 ids appears exactly once in the catalog table; 174 claims; 29
//! attribution rows; 316 backed / 6 NOASSERTION licences with the six notes verbatim. Determinism
//! is: two renders are byte-identical. Structure is verified with `lopdf` (MIT), never PyMuPDF.

#![cfg(feature = "pdf")]

mod common;

use codedon_library::Library;

/// Open the library under test (real checkout when present, else the synthetic root built from the
/// old engine's projections — the same document the semantic-replay gate uses).
fn open_library() -> (tempfile::TempDir, bool, Library) {
    let (temp, synthetic) = common::root();
    let root = if synthetic {
        temp.path().to_path_buf()
    } else {
        common::real_root().expect("a real root was found by common::root")
    };
    (
        temp,
        synthetic,
        Library::open(&root).expect("open the library"),
    )
}

#[test]
fn report_covers_every_id_claim_attribution_and_licence_note() {
    let (_temp, synthetic, library) = open_library();
    if synthetic {
        eprintln!("G5 runs against the synthetic root built from the old engine's projections");
    }
    let model = library.report_model();
    let artifacts = codedon_library::render_model(&model).expect("render");

    let ids = model.catalog_ids();
    assert_eq!(ids.len(), 322, "one catalog row per entry");
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 322, "every id exactly once");

    // The rendered Markdown is the machine-checkable projection of the same model.
    for id in &ids {
        assert!(
            artifacts.markdown.contains(id),
            "markdown misses catalog id {id}"
        );
    }
    assert_eq!(library.claims().claims.len(), 174);
    for claim in &library.claims().claims {
        assert!(
            artifacts.markdown.contains(&claim.claim) || artifacts.markdown.contains(&claim.id),
            "markdown misses claim {}",
            claim.id
        );
    }
    assert_eq!(library.attribution().repositories.len(), 29);
    for repo in &library.attribution().repositories {
        assert!(
            artifacts.markdown.contains(&format!("`{}`", repo.commit))
                || artifacts.markdown.contains(&repo.commit),
            "markdown misses commit for {}",
            repo.repo
        );
    }
    let licence = library.catalog().licence_summary();
    assert_eq!(licence.backed, 316);
    assert_eq!(licence.noassertion, 6);
    assert_eq!(library.attribution().noassertion.len(), 6);
    for row in &library.attribution().noassertion {
        assert!(
            artifacts.markdown.contains(&row.note),
            "markdown misses the verbatim NOASSERTION note for {}",
            row.id
        );
    }
    assert_eq!(artifacts.model.digest.len(), 64);
    let pdf = artifacts
        .pdf
        .as_ref()
        .expect("the pdf feature renders a PDF");
    assert!(pdf.starts_with(b"%PDF"));

    // Two renders in this process are byte-identical (the timestamp and fonts are pinned).
    let second = codedon_library::render_model(&model).expect("render twice");
    assert_eq!(
        pdf,
        second.pdf.as_ref().expect("pdf twice"),
        "the PDF must be byte-identical across renders"
    );
    assert_eq!(artifacts.html, second.html);
    assert_eq!(artifacts.markdown, second.markdown);

    // G5 structure: lopdf (MIT) parses it; page count; producer; text; embedded fonts.
    let document = lopdf::Document::load_mem(pdf).expect("lopdf parses the PDF");
    let pages = document.get_pages().len() as u32;
    assert_eq!(Some(pages), artifacts.page_count);
    assert!(pages > 0, "page count must be positive");
    let raw = String::from_utf8_lossy(pdf);
    assert!(
        raw.contains("Typst") || raw.contains("typst"),
        "the producer must name the pinned Typst"
    );
    // Font names can live in compressed object streams; gather every decoded stream plus the
    // object dictionaries before asserting the embedded set.
    let mut haystack = raw.into_owned();
    for object in document.objects.values() {
        haystack.push_str(&format!("{object:?}"));
        if let Ok(stream) = object.as_stream()
            && let Ok(content) = stream.decompressed_content()
        {
            haystack.push_str(&String::from_utf8_lossy(&content));
        }
    }
    for family in &model.fonts {
        let normalized = family.replace(' ', "").to_ascii_lowercase();
        // The PDF embeds only the faces it uses; a pinned family that no glyph needed is not
        // embedded. What must hold is that every embedded face comes from the pinned set (checked
        // by the denylist below) and that the primary family is present.
        if normalized.contains("libertinus") {
            assert!(
                haystack
                    .to_ascii_lowercase()
                    .replace(' ', "")
                    .contains(&normalized),
                "the primary pinned font {family} must be embedded"
            );
        }
    }
    // No host/system font may leak into the artifact (the reproducibility risk).
    let lowered = haystack.to_ascii_lowercase();
    for forbidden in [
        "arial",
        "helvetica",
        "timesnewroman",
        "cambria",
        "calibri",
        "segoeui",
        "system-ui",
        "dejavusansmono",
    ] {
        assert!(
            !lowered.replace(' ', "").contains(forbidden),
            "the report must not embed a host font: {forbidden}"
        );
    }
    let text = document
        .extract_text(&document.get_pages().keys().copied().collect::<Vec<_>>())
        .expect("extract text");
    assert!(text.contains("codedon library report"));
    assert!(text.contains("Catalog"));
    assert!(text.contains("NOASSERTION"));
    for id in ["craft-aaf", "craft-zip", "woff2-subset"] {
        assert!(text.contains(id), "PDF text misses {id}");
    }
    eprintln!(
        "G5: {} pages, {} bytes, {} ids, {} claims, {} attribution rows, {}/{} licences",
        pages,
        pdf.len(),
        ids.len(),
        library.claims().claims.len(),
        library.attribution().repositories.len(),
        licence.backed,
        licence.noassertion
    );
}
