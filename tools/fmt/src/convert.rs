//! `fmt_convert`: the conversion pairs this build can actually perform.
//!
//! Supported (decided by the *detected* source family and the output extension):
//! - raster image -> any image format `craft-image-codecs` reports as writable (png, jpg, webp, bmp,
//!   gif, tiff, tga, ico, pnm, dds, qoi, exr, hdr, fits, dpx, cin, iff, jls, jxl in the default build)
//! - docx -> md / txt / html (craft_markdown::export, plain_text, craft_html::doc::export)
//! - markdown -> txt / html / md (imported once through craft-wordmodel)
//! - html -> txt / md (craft_html::doc::import then the word model)
//! - plain text -> txt
//!
//! The word-model conversions also report what the target could not carry: a `dropped` object of
//! construct counts and a `report` sentence built from the same counts (see `drop.rs`).
//!
//! Everything else is refused with the list of pairs this build supports.

use craft_wordmodel::StoryRef;
use serde_json::{Value, json};

use crate::detect::{self, Detection, Family};
use crate::drop::{self, Target};

pub fn convert(
    source: &Detection,
    bytes: &[u8],
    out_name: &str,
) -> Result<(Vec<u8>, Value), String> {
    let extension = detect::extension_of(out_name).ok_or_else(|| {
        format!("`out` needs a file extension to name the target format: {out_name}")
    })?;
    match source.family {
        Family::Image => convert_image(source, bytes, &extension, out_name),
        Family::Docx => convert_docx(source, bytes, &extension, out_name),
        Family::Markdown => convert_markdown(source, bytes, &extension, out_name),
        Family::Html => convert_html(source, bytes, &extension, out_name),
        Family::Text => {
            if matches!(extension.as_str(), "txt" | "text") {
                Ok((bytes.to_vec(), report(source, "TEXT", out_name, Vec::new())))
            } else {
                Err(unsupported(source, &extension))
            }
        }
        Family::Psd => Err(format!(
            "PSD conversion is not implemented: a PSD needs a compositing policy (which layers, blend modes, \
             colour management) and this server does not choose one; `fmt_inspect` reports the canvas, layer \
             count and image data types instead"
        )),
        Family::Pdf => Err(
            "PDF conversion is not implemented: writing PDF needs craft-pdf's `write` feature and the patched \
             krilla tree, which this build does not vendor"
                .into(),
        ),
        Family::Xlsx => Err(
            "XLSX conversion is not implemented: the crate reads and writes workbooks but there is no \
             spreadsheet-to-text policy here that would not silently drop cells"
                .into(),
        ),
        Family::Zip => Err(
            "ZIP conversion is not implemented: rewriting an archive would need an explicit entry policy"
                .into(),
        ),
        Family::Unknown => Err(format!(
            "cannot convert `{}`: its format was not recognized (detection: {})",
            source.name,
            source.json()
        )),
    }
}

fn report(source: &Detection, to: &str, out: &str, notes: Vec<String>) -> Value {
    let mut value = json!({
        "from": source.name,
        "from_family": source.family.as_str(),
        "to": to,
        "out": out,
        "notes": notes,
    });
    if source.extension_mismatch {
        value["detection_note"] =
            json!("the file extension disagrees with the bytes; the bytes were converted");
    }
    value
}

/// Attach the target's drop report to a conversion result. `target` is the word-model output
/// format; `constructs` is what the imported document holds.
fn with_drop_report(mut value: Value, constructs: drop::Constructs, target: Target) -> Value {
    let report = drop::report(constructs, target);
    value["dropped"] = report.dropped;
    value["report"] = json!(report.report);
    value
}

fn unsupported(source: &Detection, extension: &str) -> String {
    let targets = match source.family {
        Family::Image => "any writable image extension: png, jpg/jpeg, webp, bmp, gif, tiff, tga, ico, pnm, dds, qoi, exr, hdr, fits, dpx, cin, iff, jls, jxl".to_string(),
        Family::Docx => "md, txt, html".to_string(),
        Family::Markdown => "md, txt, html".to_string(),
        Family::Html => "txt, md".to_string(),
        Family::Text => "txt".to_string(),
        _ => "nothing (this family is not convertible)".to_string(),
    };
    format!(
        "cannot convert {} to `.{extension}`: this build converts it only to {targets}",
        source.name
    )
}

fn convert_image(
    source: &Detection,
    bytes: &[u8],
    extension: &str,
    out_name: &str,
) -> Result<(Vec<u8>, Value), String> {
    let format = craft_image_codecs::from_extension(extension)
        .ok_or_else(|| unsupported(source, extension))?;
    let caps = craft_image_codecs::caps(format);
    if !caps.write {
        return Err(format!(
            "`craft-image-codecs` cannot write {} in this build; writable formats here: {}",
            format.name(),
            writable_extensions()
        ));
    }
    let image = craft_image_codecs::decode(bytes)
        .map_err(|e| format!("cannot decode {} for conversion: {e}", source.name))?;
    let notes: Vec<String> = craft_image_codecs::fidelity_warnings(&image, format)
        .iter()
        .map(ToString::to_string)
        .collect();
    let options = craft_image_codecs::EncodeOptions::default();
    let encoded = craft_image_codecs::encode(&image, format, &options)
        .map_err(|e| format!("{} encoding failed: {e}", format.name()))?;
    Ok((
        encoded,
        report(source, &format.name().to_uppercase(), out_name, notes),
    ))
}

fn writable_extensions() -> String {
    let mut out = Vec::new();
    for format in craft_image_codecs::Format::ALL {
        if craft_image_codecs::caps(format).write {
            out.push(format.extensions().first().copied().unwrap_or("?"));
        }
    }
    out.join(", ")
}

fn convert_docx(
    source: &Detection,
    bytes: &[u8],
    extension: &str,
    out_name: &str,
) -> Result<(Vec<u8>, Value), String> {
    let document = craft_docx::read(bytes).map_err(|e| format!("DOCX read failed: {e}"))?;
    // DOCX has page setup of its own; the model's last section is a real source construct.
    let constructs = drop::Constructs::of(&document, true);
    match extension {
        "md" | "markdown" => {
            let text = craft_markdown::export(&document);
            let target = Target::Markdown;
            Ok((
                text.into_bytes(),
                with_drop_report(
                    report(source, "MARKDOWN", out_name, Vec::new()),
                    constructs,
                    target,
                ),
            ))
        }
        "txt" | "text" => {
            let text = document.plain_text(StoryRef::Body);
            Ok((
                text.into_bytes(),
                with_drop_report(
                    report(source, "TEXT", out_name, Vec::new()),
                    constructs,
                    Target::Text,
                ),
            ))
        }
        "html" | "htm" => {
            let text = craft_html::doc::export(&document);
            Ok((
                text.into_bytes(),
                with_drop_report(
                    report(source, "HTML", out_name, Vec::new()),
                    constructs,
                    Target::Html,
                ),
            ))
        }
        _ => Err(unsupported(source, extension)),
    }
}

fn convert_markdown(
    source: &Detection,
    bytes: &[u8],
    extension: &str,
    out_name: &str,
) -> Result<(Vec<u8>, Value), String> {
    let text = String::from_utf8_lossy(bytes);
    let document = craft_markdown::import(&text);
    // Markdown has no page setup: the model's default section is not a source construct.
    let constructs = drop::Constructs::of(&document, false);
    match extension {
        "txt" | "text" => {
            let plain = document.plain_text(StoryRef::Body);
            Ok((
                plain.into_bytes(),
                with_drop_report(
                    report(source, "TEXT", out_name, Vec::new()),
                    constructs,
                    Target::Text,
                ),
            ))
        }
        "html" | "htm" => {
            let html = craft_html::doc::export(&document);
            Ok((
                html.into_bytes(),
                with_drop_report(
                    report(source, "HTML", out_name, Vec::new()),
                    constructs,
                    Target::Html,
                ),
            ))
        }
        "md" | "markdown" => {
            let markdown = craft_markdown::export(&document);
            Ok((
                markdown.into_bytes(),
                with_drop_report(
                    report(
                        source,
                        "MARKDOWN",
                        out_name,
                        vec!["re-serialized through the word model".into()],
                    ),
                    constructs,
                    Target::Markdown,
                ),
            ))
        }
        _ => Err(unsupported(source, extension)),
    }
}

fn convert_html(
    source: &Detection,
    bytes: &[u8],
    extension: &str,
    out_name: &str,
) -> Result<(Vec<u8>, Value), String> {
    let text = craft_html::doc::decode(bytes);
    let document = craft_html::doc::import(&text);
    // HTML has no page setup: the model's default section is not a source construct.
    let constructs = drop::Constructs::of(&document, false);
    match extension {
        "txt" | "text" => {
            let plain = document.plain_text(StoryRef::Body);
            Ok((
                plain.into_bytes(),
                with_drop_report(
                    report(source, "TEXT", out_name, Vec::new()),
                    constructs,
                    Target::Text,
                ),
            ))
        }
        "md" | "markdown" => {
            let markdown = craft_markdown::export(&document);
            Ok((
                markdown.into_bytes(),
                with_drop_report(
                    report(source, "MARKDOWN", out_name, Vec::new()),
                    constructs,
                    Target::Markdown,
                ),
            ))
        }
        _ => Err(unsupported(source, extension)),
    }
}
