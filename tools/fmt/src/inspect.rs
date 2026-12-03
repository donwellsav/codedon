//! `fmt_inspect`: a JSON summary per format family, using only what the adopted parsers expose.
//! Every value comes from the crate named in the field's family; nothing is inferred from names.

use std::collections::BTreeMap;
use std::sync::Arc;

use craft_wordmodel::{Block, Document, Paragraph, StyleSheet};
use serde_json::{Value, json};

use crate::detect::{Detection, Family};

/// Most sheets/slides/entries any inspector walks before reporting the rest as not counted.
const MAX_WALKED_SHEETS: usize = 200;

pub fn inspect(detection: &Detection, bytes: &[u8]) -> Result<Value, String> {
    let specific = match detection.family {
        Family::Image => inspect_image(bytes)?,
        Family::Psd => inspect_psd(bytes)?,
        Family::Docx => inspect_docx(bytes)?,
        Family::Xlsx => inspect_xlsx(bytes)?,
        Family::Zip => inspect_zip(bytes)?,
        Family::Pdf => inspect_pdf(bytes)?,
        Family::Markdown => inspect_markdown(bytes)?,
        Family::Html => inspect_html(bytes)?,
        Family::Text => inspect_text(bytes)?,
        Family::Unknown => inspect_fallback(bytes, detection)?,
    };
    Ok(serde_json::json!({
        "bytes": bytes.len(),
        "format": detection.name,
        "family": detection.family.as_str(),
        "detection": detection.json(),
        "inspect": specific,
    }))
}

/// No format-specific inspector. The honest answer is the evidence `fmt_detect` already has, not
/// an error: the file may well be valid in a format this server does not read.
fn inspect_fallback(bytes: &[u8], detection: &Detection) -> Result<Value, String> {
    Ok(json!({
        "extension": detection.extension,
        "sniff": detection.sniff,
        "mime": detection.mime,
        "inspector": null,
        "notes": [
            format!("no format-specific inspector for {}; only the signature/extension evidence is available", detection.name),
            "the server does not guess dimensions or structure it cannot read".to_string(),
        ],
        "bytes_considered": bytes.len(),
    }))
}

// ---------------------------------------------------------------- image

fn inspect_image(bytes: &[u8]) -> Result<Value, String> {
    let mut notes: Vec<String> = Vec::new();
    let mut info = json!({});
    match craft_image_codecs::inspect_raster(bytes) {
        Ok(Some(raster)) => {
            info["width"] = json!(raster.width);
            info["height"] = json!(raster.height);
            info["channels"] = json!(raster.channels);
            info["bits_per_sample"] = json!(raster.bits_per_sample);
            info["color_type"] = json!(format!("{:?}", raster.color_type));
            info["layout"] = json!(format!("{:?}", raster.color_type));
            info["palette_colors"] = json!(raster.palette.as_ref().map(Vec::len));
            info["transparent_index"] = json!(raster.transparent_index);
            info["decodable"] = json!(true);
        }
        Ok(None) => {
            notes.push("craft-image-codecs reports no header pixel model for this format".into());
        }
        Err(e) => {
            notes.push(format!("header inspection failed: {e}"));
        }
    }
    // Dimensions/layout when the header probe does not expose them (ICO and WebP per
    // docs/frictions.md). Decoding is bounded by the codec's own default Limits.
    if info.get("width").is_none() {
        match craft_image_codecs::decode(bytes) {
            Ok(image) => {
                let layout = format!("{:?}", image.layout());
                info["width"] = json!(image.width());
                info["height"] = json!(image.height());
                info["layout"] = json!(layout);
                info["channels"] = json!(image.layout().channels());
                info["sample_type"] = json!(format!("{:?}", image.sample_type()));
                info["decodable"] = json!(true);
                if !image.warnings.is_empty() {
                    info["decode_warnings"] = json!(image.warnings.len());
                }
            }
            Err(e) => {
                info["decodable"] = json!(false);
                notes.push(format!(
                    "the format is detected but this build cannot decode it: {e}"
                ));
            }
        }
    }
    if !notes.is_empty() {
        info["notes"] = json!(notes);
    }
    Ok(info)
}

// ---------------------------------------------------------------- PSD

fn inspect_psd(bytes: &[u8]) -> Result<Value, String> {
    let file =
        craft_psd::PsdFile::from_bytes(bytes).map_err(|e| format!("PSD parse failed: {e}"))?;
    let header = &file.header;
    let layers = file.layers().len();
    let groups = file
        .layer_tree()
        .iter()
        .filter(|node| node.is_group())
        .count();
    Ok(json!({
        "canvas": {"width": header.width, "height": header.height},
        "width": header.width,
        "height": header.height,
        "channels": header.channels,
        "depth": header.depth,
        "color_mode": color_mode_name(header.color_mode),
        "version": if header.version.is_psb() { "PSB" } else { "PSD" },
        "layer_count": layers,
        "layer_groups": groups,
        // The header is the file's declaration of its image data: colour model, sample depth and
        // per-pixel channel count.
        "image_data": {
            "color_mode": color_mode_name(header.color_mode),
            "depth": header.depth,
            "channels": header.channels,
        },
    }))
}

fn color_mode_name(mode: craft_psd::ColorMode) -> String {
    use craft_psd::ColorMode;
    match mode {
        ColorMode::Bitmap => "bitmap",
        ColorMode::Grayscale => "grayscale",
        ColorMode::Indexed => "indexed",
        ColorMode::Rgb => "rgb",
        ColorMode::Cmyk => "cmyk",
        ColorMode::Multichannel => "multichannel",
        ColorMode::Duotone => "duotone",
        ColorMode::Lab => "lab",
        other => return format!("{other:?}").to_lowercase(),
    }
    .to_string()
}

// ---------------------------------------------------------------- DOCX / word model

#[derive(Debug, Default)]
pub struct BlockStats {
    pub paragraphs: usize,
    pub tables: usize,
    pub table_rows: usize,
    pub headings: usize,
    pub heading_levels: BTreeMap<u8, usize>,
    pub chars: usize,
}

pub fn block_stats(blocks: &[Arc<Block>], styles: &StyleSheet) -> BlockStats {
    let mut stats = BlockStats::default();
    walk_blocks(blocks, styles, &mut stats);
    stats
}

fn walk_blocks(blocks: &[Arc<Block>], styles: &StyleSheet, stats: &mut BlockStats) {
    for block in blocks {
        match &**block {
            Block::Para(paragraph) => {
                stats.paragraphs += 1;
                stats.chars += paragraph.text.chars().count();
                if let Some(level) = heading_level(paragraph, styles) {
                    stats.headings += 1;
                    *stats.heading_levels.entry(level).or_insert(0) += 1;
                }
            }
            Block::Table(table) => {
                stats.tables += 1;
                stats.table_rows += table.rows.len();
                for row in &table.rows {
                    for cell in &row.cells {
                        walk_blocks(&cell.blocks, styles, stats);
                    }
                }
            }
        }
    }
}

/// A heading is a paragraph whose own outline level or whose style chain's outline level is in
/// 0..=8 (Word's Body Text is 9). The `HeadingN` id fallback covers files whose style sheet the
/// reader did not resolve.
fn heading_level(paragraph: &Paragraph, styles: &StyleSheet) -> Option<u8> {
    if let Some(level) = paragraph.props.outline_level
        && level < 9
    {
        return Some(level + 1);
    }
    if let Some(id) = paragraph.props.style.as_deref() {
        for style in styles.chain(id) {
            if let Some(level) = style.para.outline_level
                && level < 9
            {
                return Some(level + 1);
            }
        }
        if let Some(number) = id.strip_prefix("Heading")
            && let Ok(level) = number.parse::<u8>()
            && (1..=9).contains(&level)
        {
            return Some(level);
        }
    }
    None
}

fn core_properties(document: &Document) -> Value {
    let core = &document.core;
    let mut out = serde_json::Map::new();
    let pairs = [
        ("title", &core.title),
        ("subject", &core.subject),
        ("creator", &core.creator),
        ("keywords", &core.keywords),
        ("description", &core.description),
        ("category", &core.category),
        ("last_modified_by", &core.last_modified_by),
        ("created", &core.created),
        ("modified", &core.modified),
    ];
    for (key, value) in pairs {
        if !value.is_empty() {
            out.insert(key.into(), json!(value));
        }
    }
    if core.revision != 0 {
        out.insert("revision".into(), json!(core.revision));
    }
    Value::Object(out)
}

fn document_summary(document: &Document) -> Value {
    let stats = block_stats(&document.body, &document.styles);
    let mut summary = json!({
        "paragraphs": stats.paragraphs,
        "tables": stats.tables,
        "table_rows": stats.table_rows,
        "headings": stats.headings,
        "heading_levels": stats.heading_levels,
        "chars": stats.chars,
        "words": document.word_count(),
        "sections": document.sections().len(),
        "core_properties": core_properties(document),
    });
    if let Some(object) = summary.as_object_mut() {
        object.retain(|_, value| !value.is_null());
    }
    summary
}

fn inspect_docx(bytes: &[u8]) -> Result<Value, String> {
    let document = craft_docx::read(bytes).map_err(|e| format!("DOCX read failed: {e}"))?;
    let mut summary = document_summary(&document);
    // The same counts a conversion's drop report uses, from the same model.
    summary["constructs"] = crate::drop::Constructs::of(&document, true).to_json();
    summary["extractable"] = json!(
        "the word model holds the text of footnotes/endnotes, comments and headers/footers, and the \
         bytes of embedded pictures, so in principle all of it is extractable; fmt_extract_text returns \
         only the body story, and fmt_convert reports each construct it does not carry under `dropped` \
         rather than letting the output look complete"
    );
    Ok(summary)
}

fn inspect_markdown(bytes: &[u8]) -> Result<Value, String> {
    let text = String::from_utf8_lossy(bytes);
    let document = craft_markdown::import(&text);
    let mut summary = document_summary(&document);
    summary["lines"] = json!(text.lines().count());
    Ok(summary)
}

fn inspect_html(bytes: &[u8]) -> Result<Value, String> {
    let text = craft_html::doc::decode(bytes);
    let document = craft_html::doc::import(&text);
    let mut summary = document_summary(&document);
    summary["source_charset_decoded"] = json!(true);
    Ok(summary)
}

fn inspect_text(bytes: &[u8]) -> Result<Value, String> {
    let lossy = String::from_utf8_lossy(bytes);
    let valid_utf8 = std::str::from_utf8(bytes).is_ok();
    let mut summary = json!({
        "chars": lossy.chars().count(),
        "lines": lossy.lines().count(),
        "words": craft_wordmodel::count_words(&lossy),
        "valid_utf8": valid_utf8,
    });
    if !valid_utf8 {
        summary["encoding"] = json!("utf-8 (decoded lossily: the file is not valid UTF-8)");
    }
    Ok(summary)
}

// ---------------------------------------------------------------- XLSX

fn inspect_xlsx(bytes: &[u8]) -> Result<Value, String> {
    let mut package = craft_xlsx::Package::open(bytes, &craft_xlsx::Limits::default())
        .map_err(|e| format!("XLSX open failed: {e}"))?;
    let workbook = package
        .workbook()
        .map_err(|e| format!("XLSX workbook read failed: {e}"))?;
    let mut sheets = Vec::new();
    let mut total_rows = 0u64;
    let mut max_columns = 0u32;
    let mut walked = 0usize;
    for entry in &workbook.sheets {
        if walked >= MAX_WALKED_SHEETS {
            break;
        }
        walked += 1;
        let mut rows = 0u64;
        let mut columns = 0u32;
        let part = package
            .sheet(entry, |row| {
                rows += 1;
                for cell in &row.cells {
                    columns = columns.max(cell.at.col + 1);
                }
                Ok(())
            })
            .map_err(|e| format!("XLSX sheet `{}` read failed: {e}", entry.name))?;
        let rows = rows.max(part.rows);
        total_rows += rows;
        max_columns = max_columns.max(columns);
        sheets.push(json!({
            "name": entry.name,
            "rows": rows,
            "columns": columns,
            "merges": part.merges.len(),
            "hidden": !matches!(entry.visibility, craft_xlsx::Visibility::Visible),
            "part": entry.part,
        }));
    }
    Ok(json!({
        "sheet_count": workbook.sheets.len(),
        "sheets": sheets,
        "sheets_walked": walked,
        "total_rows": total_rows,
        "max_columns": max_columns,
        "defined_names": workbook.defined_names.len(),
        "active_tab": workbook.active_tab,
    }))
}

// ---------------------------------------------------------------- ZIP

fn inspect_zip(bytes: &[u8]) -> Result<Value, String> {
    let archive = craft_zip::Archive::open(
        bytes,
        craft_zip::Limits {
            max_entries: 100_000,
            max_total_bytes: 512 << 20,
        },
    )
    .map_err(|e| format!("ZIP open failed: {e}"))?;
    let entries = archive.len();
    let mut names = Vec::new();
    let mut directories = 0usize;
    for name in archive.names() {
        if name.ends_with('/') {
            directories += 1;
        }
        if names.len() < 25 {
            names.push(name.to_string());
        }
    }
    let duplicates = archive.has_duplicate_names();
    Ok(json!({
        "entries": entries,
        "directory_entries": directories,
        "top_names": names,
        "duplicate_names": duplicates,
    }))
}

// ---------------------------------------------------------------- PDF

fn inspect_pdf(bytes: &[u8]) -> Result<Value, String> {
    let pdf = craft_pdf::open_slice(bytes, None).map_err(|e| format!("PDF open failed: {e}"))?;
    let metadata = pdf.metadata();
    let mut core = serde_json::Map::new();
    for (key, value) in [
        ("title", &metadata.title),
        ("author", &metadata.author),
        ("subject", &metadata.subject),
        ("creator", &metadata.creator),
        ("producer", &metadata.producer),
    ] {
        if let Some(value) = value {
            let text = String::from_utf8_lossy(value);
            let text = text.trim();
            if !text.is_empty() {
                core.insert(key.into(), json!(text));
            }
        }
    }
    Ok(json!({
        "pages": pdf.pages().len(),
        "pdf_version": pdf_version(pdf.version()),
        "encrypted": pdf.is_encrypted(),
        "metadata": Value::Object(core),
        "text_extractable": false,
        "text_extraction": "not implemented: extracting text needs the reader's interpreter (font and CMap decoding), \
                            which this build does not include; only the page structure is read",
    }))
}

fn pdf_version(version: craft_pdf::syntax::PdfVersion) -> &'static str {
    use craft_pdf::syntax::PdfVersion;
    match version {
        PdfVersion::Pdf10 => "1.0",
        PdfVersion::Pdf11 => "1.1",
        PdfVersion::Pdf12 => "1.2",
        PdfVersion::Pdf13 => "1.3",
        PdfVersion::Pdf14 => "1.4",
        PdfVersion::Pdf15 => "1.5",
        PdfVersion::Pdf16 => "1.6",
        PdfVersion::Pdf17 => "1.7",
        PdfVersion::Pdf20 => "2.0",
    }
}
