//! Test-fixture generator for `tools/test_fmtmcp.py`.
//!
//! Builds the formats the MCP server inspects/converts from the *same adopted crates*, so the
//! fixtures are real files rather than hand-rolled approximations:
//! - sample.docx  from a craft-wordmodel `Document` through `craft_docx::write`
//! - features.docx from a `Document` that carries a footnote, an endnote, a comment thread with a
//!   reply, a tracked insertion and deletion, an inline picture, a page field, a header, a footer,
//!   a text box and a section break — the constructs the converters' drop report counts. Written by
//!   the same `craft_docx::write`, so the fixture is a real round-trip of the model (`craft_docx`
//!   keeps every one of them; no hand-rolled OOXML was needed)
//! - sample.xlsx  from `craft_xlsx::testing::workbook` (behind this package's `fixtures` feature)
//! - sample.zip   from `craft_zip::Writer`
//! - sample.psd   from `craft_psd::PsdBuilder`
//! - sample.pdf   a minimal hand-written PDF 1.4 (there is no writer feature in this build; the
//!                fixture is a byte-level authoring aid, not a parser claim)
//! - sample.md / sample.html / sample.txt as plain text files
//!
//! Usage: `fixtures --out DIR`

use std::path::PathBuf;
use std::sync::Arc;

use craft_wordmodel::para::{Float, NoteKind, ShapeKind};
use craft_wordmodel::{
    Block, Cell, CharProps, Comment, Document, InlineObject, Paragraph, PartKind, Revision,
    RevisionKind, SectionProps, Table,
};

fn main() {
    let mut out = PathBuf::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => match args.next() {
                Some(dir) => out = PathBuf::from(dir),
                None => fail("--out needs a directory"),
            },
            other => fail(&format!(
                "unknown argument `{other}`; usage: fixtures --out DIR"
            )),
        }
    }
    if out.as_os_str().is_empty() {
        fail("usage: fixtures --out DIR");
    }
    if let Err(e) = std::fs::create_dir_all(&out) {
        fail(&format!("cannot create `{}`: {e}", out.display()));
    }
    let mut written = Vec::new();
    let mut failures = Vec::new();
    let cases: Vec<(&str, Result<Vec<u8>, String>)> = vec![
        ("sample.docx", docx()),
        ("features.docx", features_docx()),
        ("sample.xlsx", xlsx()),
        ("sample.zip", zip()),
        ("sample.psd", psd()),
        ("sample.pdf", Ok(pdf())),
        (
            "sample.md",
            Ok(b"# Title\n\nSome *emphasis* and a [link](https://example.com).\n\n| A | B |\n|---|---|\n| 1 | 2 |\n"
                .to_vec()),
        ),
        (
            "sample.html",
            Ok(b"<!doctype html><html><head><title>T</title></head><body><h1>Title</h1><p>Hello &amp; welcome.</p></body></html>"
                .to_vec()),
        ),
        ("sample.txt", Ok(b"plain text fixture\nsecond line\n".to_vec())),
    ];
    for (name, result) in cases {
        match result {
            Ok(bytes) => {
                let path = out.join(name);
                if let Err(e) = std::fs::write(&path, &bytes) {
                    failures.push(format!("{name}: {e}"));
                } else {
                    written.push(serde_json::json!({"name": name, "bytes": bytes.len()}));
                }
            }
            Err(message) => failures.push(format!("{name}: {message}")),
        }
    }
    println!(
        "{}",
        serde_json::json!({"out": out.display().to_string(), "written": written, "failures": failures})
    );
    if !failures.is_empty() {
        std::process::exit(1);
    }
}

fn fail(message: &str) -> ! {
    eprintln!("fixtures: {message}");
    std::process::exit(2)
}

fn docx() -> Result<Vec<u8>, String> {
    let mut document =
        Document::from_text("Quarterly Report\nRevenue grew by 12%.\nCosts held flat.\n");
    if let Some(block) = document.body.get_mut(0)
        && let Block::Para(paragraph) = Arc::make_mut(block)
    {
        paragraph.props.style = Some("Heading1".into());
    }
    if let Some(block) = document.body.get_mut(2)
        && let Block::Para(paragraph) = Arc::make_mut(block)
    {
        paragraph.props.style = Some("Heading2".into());
    }
    let mut table = Table::new(2, 2, 420.0);
    table.rows[0].cells[0] = Cell::with_text("Item");
    table.rows[0].cells[1] = Cell::with_text("Amount");
    table.rows[1].cells[0] = Cell::with_text("Widget");
    table.rows[1].cells[1] = Cell::with_text("42");
    document.body.push(Arc::new(Block::Table(table)));
    // Keep the story ending in a paragraph (what editors expect).
    document
        .body
        .push(Arc::new(Block::Para(Paragraph::with_text(
            "End of report.",
            CharProps::default(),
        ))));
    document.core.title = "fmtmcp sample document".into();
    document.core.creator = "fmtmcp fixtures".into();
    document.core.created = "2026-01-02T03:04:05Z".into();
    document.core.modified = "2026-01-02T03:04:05Z".into();
    craft_docx::write(&document).map_err(|e| format!("DOCX write failed: {e}"))
}

/// A DOCX that carries every construct the conversion drop report counts: a footnote, an endnote,
/// a comment thread with a reply, a tracked insertion and deletion, an inline picture, a PAGE
/// field, a header, a footer, a text box and a section break. Built through `craft_wordmodel` and
/// `craft_docx::write`, which keeps all of them, so this is a real round-trip of the model rather
/// than hand-rolled OOXML.
fn features_docx() -> Result<Vec<u8>, String> {
    let mut document = Document::new();
    document.core.title = "fmtmcp feature fixture".into();
    document.core.creator = "fmtmcp fixtures".into();

    // A real PNG for the inline picture: encoded by the adopted codec, embedded by the DOCX writer.
    let pixels: Vec<u8> = (0..8 * 6)
        .flat_map(|i| [(i % 8) as u8 * 30, (i / 8) as u8 * 40, 128])
        .collect();
    let png = craft_image_codecs::Image::from_raw(
        8,
        6,
        craft_image_codecs::ChannelLayout::Rgb,
        craft_image_codecs::SampleType::U8,
        pixels,
    )
    .and_then(|image| {
        craft_image_codecs::encode(
            &image,
            craft_image_codecs::Format::Png,
            &craft_image_codecs::EncodeOptions::default(),
        )
    })
    .map_err(|e| format!("PNG encode failed: {e}"))?;
    document.media.insert("inline.png".into(), Arc::new(png));

    // Tracked changes: one insertion and one deletion. Different dates keep them two distinct
    // revision records (the reader shares a record only for the same kind/author/date/move).
    document.revisions.push(Revision::new(
        RevisionKind::Insert,
        "Ada Lovelace",
        "2026-01-02T03:04:05Z",
    ));
    document.revisions.push(Revision::new(
        RevisionKind::Delete,
        "Ada Lovelace",
        "2026-01-02T03:04:06Z",
    ));

    // A footnote and an endnote story, and the references to them in the body.
    let note = document.add_part(
        PartKind::Footnote,
        vec![Arc::new(Block::Para(Paragraph::with_text(
            "Numbers are approximate.",
            CharProps::default(),
        )))],
    );
    let endnote = document.add_part(
        PartKind::Endnote,
        vec![Arc::new(Block::Para(Paragraph::with_text(
            "Method: see the appendix.",
            CharProps::default(),
        )))],
    );
    // A comment story with a reply; the body marks the range the thread is attached to.
    let comment_part = document.add_part(
        PartKind::Comment,
        vec![Arc::new(Block::Para(Paragraph::with_text(
            "Please tighten this sentence.",
            CharProps::default(),
        )))],
    );
    document.comments.insert(
        1,
        Comment {
            author: "Grace Hopper".into(),
            initials: "GH".into(),
            date: "2026-01-02T03:04:07Z".into(),
            part: comment_part,
            ..Comment::default()
        },
    );
    let reply_part = document.add_part(
        PartKind::Comment,
        vec![Arc::new(Block::Para(Paragraph::with_text(
            "Agreed — shorten it.",
            CharProps::default(),
        )))],
    );
    document.comments.insert(
        2,
        Comment {
            author: "Alan Turing".into(),
            initials: "AT".into(),
            date: "2026-01-02T03:04:08Z".into(),
            parent: Some(1),
            part: reply_part,
            ..Comment::default()
        },
    );
    // A header and a footer, referenced from the document's last section.
    let header = document.add_part(
        PartKind::Header,
        vec![Arc::new(Block::Para(Paragraph::with_text(
            "Internal memo — header",
            CharProps::default(),
        )))],
    );
    let footer = document.add_part(
        PartKind::Footer,
        vec![Arc::new(Block::Para(Paragraph::with_text(
            "Page footer",
            CharProps::default(),
        )))],
    );
    document.last_section.headers.default = Some(header);
    document.last_section.footers.default = Some(footer);
    // A text box story, referenced by an inline shape below.
    let boxed = document.add_part(
        PartKind::TextBox,
        vec![Arc::new(Block::Para(Paragraph::with_text(
            "Boxed callout",
            CharProps::default(),
        )))],
    );

    // Paragraph 1: a heading, a footnote and endnote reference and a cached PAGE field.
    let mut heading = Paragraph::with_text("Feature report", CharProps::default());
    heading.props.style = Some("Heading1".into());
    heading.push_text(" — the source", &CharProps::default());
    heading.push_object(
        InlineObject::NoteRef {
            kind: NoteKind::Footnote,
            id: note,
            custom: String::new(),
        },
        &CharProps::default(),
    );
    heading.push_object(
        InlineObject::NoteRef {
            kind: NoteKind::Endnote,
            id: endnote,
            custom: String::new(),
        },
        &CharProps::default(),
    );
    heading.push_text(" (page ", &CharProps::default());
    heading.push_object(
        InlineObject::Field {
            instr: "PAGE".into(),
            result: "1".into(),
            locked: false,
            dirty: false,
            code: false,
            form: String::new(),
        },
        &CharProps::default(),
    );
    heading.push_text(")", &CharProps::default());
    document.body.push(Arc::new(Block::Para(heading)));

    // Paragraph 2: a tracked insertion and a tracked deletion in ordinary prose. The deleted text
    // is what the converters must not pretend to carry.
    let mut tracked = Paragraph::with_text("The plan was ", CharProps::default());
    tracked.push_text(
        "sturdy",
        &CharProps {
            ins: Some(0),
            ..CharProps::default()
        },
    );
    tracked.push_text(" and ", &CharProps::default());
    tracked.push_text(
        "very ",
        &CharProps {
            del: Some(1),
            ..CharProps::default()
        },
    );
    tracked.push_text("costs held flat.", &CharProps::default());
    document.body.push(Arc::new(Block::Para(tracked)));

    // Paragraph 3: a comment range around a sentence.
    let mut commented = Paragraph::new();
    commented.push_object(InlineObject::CommentStart { id: 1 }, &CharProps::default());
    commented.push_text("Reviewed sentence.", &CharProps::default());
    commented.push_object(InlineObject::CommentEnd { id: 1 }, &CharProps::default());
    document.body.push(Arc::new(Block::Para(commented)));

    // A section break: the next section's page setup starts after this paragraph.
    let mut section_end = Paragraph::with_text("Section two.", CharProps::default());
    section_end.section = Some(Box::new(SectionProps::default()));
    document.body.push(Arc::new(Block::Para(section_end)));

    // Paragraph 4: an inline picture and a text box shape.
    let mut drawings = Paragraph::new();
    drawings.push_object(
        InlineObject::Image {
            media: "inline.png".into(),
            w: 96.0,
            h: 72.0,
            alt: "A codedon diagram".into(),
            float: Float::default(),
            crop: [0.0; 4],
            fx: Default::default(),
            ole: None,
        },
        &CharProps::default(),
    );
    drawings.push_object(
        InlineObject::Shape {
            kind: ShapeKind::TextBox,
            w: 160.0,
            h: 40.0,
            fill: None,
            stroke: None,
            stroke_width: 0.0,
            float: Float::default(),
            story: Some(boxed),
            freeform: None,
            effects: Default::default(),
            extra: Default::default(),
        },
        &CharProps::default(),
    );
    document.body.push(Arc::new(Block::Para(drawings)));
    document
        .body
        .push(Arc::new(Block::Para(Paragraph::with_text(
            "End of feature report.",
            CharProps::default(),
        ))));

    craft_docx::write(&document).map_err(|e| format!("features DOCX write failed: {e}"))
}

#[cfg(feature = "fixtures")]
fn xlsx() -> Result<Vec<u8>, String> {
    let rows = r#"<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1"><v>42</v></c></row><row r="2"><c r="A2" t="s"><v>1</v></c><c r="B2"><v>3.5</v></c></row>"#;
    craft_xlsx::testing::workbook(
        &[
            ("Data", rows),
            ("Summary", r#"<row r="1"><c r="A1"><v>1</v></c></row>"#),
        ],
        &["Item", "Widget"],
    )
    .map_err(|e| format!("XLSX write failed: {e}"))
}

#[cfg(not(feature = "fixtures"))]
fn xlsx() -> Result<Vec<u8>, String> {
    Err("build the fixtures binary with `--features fixtures` to create sample.xlsx".into())
}

fn zip() -> Result<Vec<u8>, String> {
    let mut writer = craft_zip::Writer::new();
    writer
        .add(
            "mimetype",
            b"application/zip",
            craft_zip::Compression::Stored,
        )
        .map_err(|e| format!("ZIP write failed: {e}"))?;
    writer
        .add(
            "docs/readme.txt",
            b"hello from a zip\n",
            craft_zip::Compression::Deflated,
        )
        .map_err(|e| format!("ZIP write failed: {e}"))?;
    writer
        .add(
            "assets/pixel.bin",
            &[0u8, 1, 2, 3, 4, 5],
            craft_zip::Compression::Deflated,
        )
        .map_err(|e| format!("ZIP write failed: {e}"))?;
    writer
        .finish()
        .map_err(|e| format!("ZIP finish failed: {e}"))
}

fn psd() -> Result<Vec<u8>, String> {
    let width = 8u32;
    let height = 6u32;
    let pixels: Vec<u8> = (0..width * height)
        .flat_map(|i| {
            let x = i % width;
            let y = i / width;
            [((x * 30) & 0xff) as u8, ((y * 40) & 0xff) as u8, 128, 255]
        })
        .collect();
    let mut builder = craft_psd::PsdBuilder::new(width, height);
    builder.push_layer(craft_psd::LayerSpec::new(
        "Background",
        0,
        0,
        width,
        height,
        craft_psd::PixelData::Rgba8(pixels.clone()),
    ));
    builder.composite(craft_psd::PixelData::Rgba8(pixels));
    builder
        .to_bytes()
        .map_err(|e| format!("PSD write failed: {e}"))
}

/// A minimal valid PDF 1.4: catalog, page tree, one page, one content stream, one Type 1 font.
fn pdf() -> Vec<u8> {
    let stream = "BT /F1 24 Tf 20 100 Td (Hello PDF) Tj ET";
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>"
            .to_string(),
        format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    let mut out = String::from("%PDF-1.4\n");
    let mut offsets = Vec::new();
    for (index, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.push_str(&format!("{} 0 obj\n{body}\nendobj\n", index + 1));
    }
    let xref_at = out.len();
    out.push_str(&format!(
        "xref\n0 {}\n0000000000 65535 f \n",
        objects.len() + 1
    ));
    for offset in offsets {
        out.push_str(&format!("{offset:010} 00000 n \n"));
    }
    out.push_str(&format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_at}\n%%EOF\n",
        objects.len() + 1
    ));
    out.into_bytes()
}
