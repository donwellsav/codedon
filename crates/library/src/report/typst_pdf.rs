//! The embedded Typst → PDF renderer (feature `pdf`).
//!
//! `typst` 0.15.1 is compiled into the engine: no browser, no Python, no child process. The world
//! supplies exactly the bundled `typst-assets` fonts (Libertinus Serif, New Computer Modern,
//! DejaVu Sans Mono) and a pinned timestamp, which is what makes two renders byte-identical
//! (research §6.4/§6.5). The `.typ` source is returned alongside the PDF so a reader can audit it.
//!
//! The font assets are **not** Apache-2.0 (they are OFL-1.1/GUST/DejaVu terms): the written
//! exception and notices are in `deny.toml`, `LICENSES/` and `THIRD_PARTY.md`.

use std::sync::LazyLock;

use crate::report::{Block, ReportModel};
use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};

/// The result of one PDF render.
#[derive(Debug, Clone)]
pub struct PdfRender {
    /// The PDF bytes.
    pub bytes: Vec<u8>,
    /// The Typst source the bytes were rendered from (emitted for audit).
    pub source: String,
    /// The page count.
    pub page_count: u32,
}

static LIBRARY: LazyLock<LazyHash<Library>> = LazyLock::new(|| LazyHash::new(Library::default()));
static BOOK: LazyLock<LazyHash<FontBook>> = LazyLock::new(|| LazyHash::new(build_book().0));
static FONTS: LazyLock<Vec<Font>> = LazyLock::new(|| build_book().1);

fn build_book() -> (FontBook, Vec<Font>) {
    let mut book = FontBook::new();
    let mut fonts = Vec::new();
    for data in typst_assets::fonts() {
        if let Some(font) = Font::new(Bytes::new(data), 0) {
            book.push(font.info().clone());
            fonts.push(font);
        }
    }
    (book, fonts)
}

struct ReportWorld {
    main: FileId,
    text: String,
    today: Datetime,
}

impl World for ReportWorld {
    fn library(&self) -> &LazyHash<Library> {
        &LIBRARY
    }

    fn book(&self) -> &LazyHash<FontBook> {
        &BOOK
    }

    fn main(&self) -> FileId {
        self.main
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main {
            Ok(Source::new(id, self.text.clone()))
        } else {
            Err(FileError::NotFound(std::path::PathBuf::from(
                id.vpath().get_without_slash(),
            )))
        }
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        if id == self.main {
            Ok(Bytes::from_string(self.text.clone()))
        } else {
            Err(FileError::NotFound(std::path::PathBuf::from(
                id.vpath().get_without_slash(),
            )))
        }
    }

    fn font(&self, index: usize) -> Option<Font> {
        FONTS.get(index).cloned()
    }

    fn today(&self, _offset: Option<typst::foundations::Duration>) -> Option<Datetime> {
        Some(self.today)
    }
}

/// Render the report model to PDF bytes, with the pinned timestamp.
///
/// `pinned_epoch_seconds` is the timestamp decision: `SOURCE_DATE_EPOCH` when set (CI), else the
/// catalog's `generated_at` converted to epoch seconds by the caller. Using one value for both the
/// document date and the PDF metadata is what keeps the bytes stable.
pub fn render(model: &ReportModel, pinned_epoch_seconds: i64) -> Result<PdfRender, String> {
    compile_typst(
        typst_source(model),
        pinned_epoch_seconds,
        "codedon library report",
    )
}

/// Render arbitrary plain text (for example a Markdown report) as a Unicode PDF.
///
/// The text is emitted through [`typst_string`] per line, so report data can never be parsed as
/// Typst markup. This exists for the scrapbook/repo reports, whose old `pdf-writer` renderer used
/// base-14 WinAnsi fonts and corrupted non-Latin text.
pub fn render_plain(
    title: &str,
    text: &str,
    pinned_epoch_seconds: i64,
) -> Result<PdfRender, String> {
    let mut source = String::new();
    source.push_str("#set page(paper: \"a4\", margin: (x: 13mm, y: 13mm), numbering: \"1 / 1\")\n");
    source.push_str("#set text(font: (\"Libertinus Serif\",), size: 8.4pt, lang: \"en\")\n");
    source.push_str("#set par(justify: false, leading: 0.55em)\n");
    source.push_str("= #(");
    source.push_str(&typst_string(title));
    source.push_str(")\n\n");
    source.push_str("#for line in (");
    for (index, line) in text.lines().enumerate() {
        if index > 0 {
            source.push_str(", ");
        }
        source.push_str(&typst_string(line));
    }
    source.push_str(") [#raw(line, block: false) \\ ]\n");
    compile_typst(source, pinned_epoch_seconds, "codedon report")
}

fn compile_typst(
    source: String,
    pinned_epoch_seconds: i64,
    creator: &str,
) -> Result<PdfRender, String> {
    let (year, month, day, hour, minute, second) = civil_from_epoch(pinned_epoch_seconds);
    let today = Datetime::from_ymd_hms(year, month, day, hour, minute, second)
        .ok_or_else(|| "the pinned timestamp is not a representable date".to_string())?;
    let main = RootedPath::new(
        VirtualRoot::Project,
        VirtualPath::new("report.typ").map_err(|error| format!("virtual path: {error}"))?,
    )
    .intern();
    let world = ReportWorld {
        main,
        text: source.clone(),
        today,
    };
    let warned = typst::compile::<typst_layout::PagedDocument>(&world);
    let document = warned
        .output
        .map_err(|errors| format_diagnostics(&errors[..]))?;
    let options = typst_pdf::PdfOptions {
        ident: typst::foundations::Smart::Auto,
        creator: typst::foundations::Smart::Custom(Some(format!(
            "{creator} (Typst {})",
            crate::report::TYPST_VERSION
        ))),
        timestamp: Some(typst_pdf::Timestamp::new_utc(today)),
        ..typst_pdf::PdfOptions::default()
    };
    let bytes = typst_pdf::pdf(&document, &options)
        .map_err(|error| format!("the PDF exporter failed: {error:?}"))?;
    let page_count = u32::try_from(document.pages().len()).unwrap_or(u32::MAX);
    Ok(PdfRender {
        bytes,
        source,
        page_count,
    })
}

fn format_diagnostics(errors: &[typst::diag::SourceDiagnostic]) -> String {
    let mut out = String::from("the Typst document did not compile:");
    for error in errors.iter().take(8) {
        out.push_str(&format!("\n  {:?}: {}", error.severity, error.message));
    }
    out
}

/// Render the model to Typst markup. Pure and deterministic; also emitted beside the PDF.
#[must_use]
pub fn typst_source(model: &ReportModel) -> String {
    let mut out = String::new();
    out.push_str("#set document(title: ");
    out.push_str(&quote(&model.title));
    out.push_str(", author: \"codedon\", keywords: (\"library\", \"catalog\", \"report\"))\n");
    out.push_str("#set page(paper: \"a4\", margin: (x: 13mm, y: 13mm), numbering: \"1 / 1\")\n");
    out.push_str("#set text(font: (\"Libertinus Serif\",), size: 8.4pt, lang: \"en\")\n");
    out.push_str("#set par(justify: false, leading: 0.55em)\n");
    out.push_str(
        "#set table(stroke: 0.4pt + rgb(\"#b9b4aa\"), inset: 2.6pt, fill: (x, y) => if calc.odd(y) { rgb(\"#f6f3ed\") } else { white })\n",
    );
    out.push_str("#show heading.where(level: 1): it => block(above: 0pt, below: 10pt, text(size: 18pt, weight: \"bold\", it))\n");
    out.push_str("#show heading.where(level: 2): it => block(above: 12pt, below: 5pt, text(size: 12.5pt, weight: \"bold\", it))\n");
    out.push_str("#outline(title: [Contents], depth: 2)\n");
    out.push_str("#pagebreak()\n\n");
    let mut skipped_title = false;
    for block in &model.blocks {
        match block {
            Block::Heading { level, text } => {
                if *level == 1 {
                    if skipped_title {
                        continue;
                    }
                    skipped_title = true;
                    out.push_str("= #(");
                    out.push_str(&typst_string(text));
                    out.push_str(")\n\n");
                } else {
                    let marker = if *level == 2 { "==" } else { "===" };
                    out.push_str(marker);
                    out.push_str(" #(");
                    out.push_str(&typst_string(text));
                    out.push_str(")\n\n");
                }
            }
            Block::Paragraph { text } => {
                out.push_str("#(");
                out.push_str(&typst_string(text));
                out.push_str(")\n\n");
            }
            Block::Note { text } => {
                out.push_str(
                    "#block(stroke: (left: 2pt + rgb(\"#9a7b4f\")), inset: (left: 6pt, y: 3pt), fill: rgb(\"#f5f0e6\"), width: 100%, [#(",
                );
                out.push_str(&typst_string(text));
                out.push_str(")])\n\n");
            }
            Block::Bullets { items } => {
                for item in items {
                    out.push_str("- #(");
                    out.push_str(&typst_string(item));
                    out.push_str(")\n");
                }
                out.push('\n');
            }
            Block::Table {
                caption,
                columns,
                rows,
            } => {
                out.push_str("#block(breakable: true)[\n");
                out.push_str("#table(\n  columns: ");
                out.push_str(&columns.len().to_string());
                out.push_str(",\n  align: left,\n  table.header(");
                for (index, column) in columns.iter().enumerate() {
                    if index > 0 {
                        out.push_str(", ");
                    }
                    out.push_str("[#(");
                    out.push_str(&typst_string(column));
                    out.push_str(")]");
                }
                out.push_str("),\n");
                for row in rows {
                    for cell in row {
                        out.push_str("[#(");
                        out.push_str(&typst_string(cell));
                        out.push_str(")],");
                    }
                    out.push('\n');
                }
                out.push_str(")\n");
                out.push_str("#figure(caption: [#(");
                out.push_str(&typst_string(caption));
                out.push_str(")])[#none]\n");
                out.push_str("]\n\n");
            }
        }
    }
    out
}

fn quote(text: &str) -> String {
    let escaped = text.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

/// Serialize arbitrary data as a Typst **string literal**.
///
/// The renderer emits every model text as `#("…")`, so no data character can ever be parsed as
/// Typst markup or code — the safety of a 322-row table of upstream prose depends on this, not on
/// escaping rules that the data might outgrow.
#[must_use]
pub fn typst_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for character in text.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' | '\r' | '\t' => out.push(' '),
            character if character.is_control() => out.push(' '),
            character => out.push(character),
        }
    }
    out.push('"');
    out
}

/// Escape data for Typst markup: characters with markup meaning become literals.
#[must_use]
pub fn typst_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for character in text.chars() {
        match character {
            '\\' | '#' | '$' | '*' | '_' | '`' | '<' | '>' | '@' | '[' | ']' | '~' => {
                out.push('\\');
                out.push(character);
            }
            '\n' | '\r' | '\t' => out.push(' '),
            _ => out.push(character),
        }
    }
    out
}

/// Parse an RFC 3339 timestamp (the catalog's `generated_at`) into epoch seconds.
///
/// Only the shape the generated catalog uses is accepted (`YYYY-MM-DDTHH:MM:SS±HH:MM`, `Z`, or a
/// fractional second). A timestamp that does not parse is an error, never "now".
pub fn epoch_from_rfc3339(value: &str) -> Result<i64, String> {
    let bytes = value.as_bytes();
    if bytes.len() < 19 {
        return Err(format!("not an RFC 3339 timestamp: {value:?}"));
    }
    let field = |start: usize, end: usize| -> Result<i64, String> {
        value
            .get(start..end)
            .and_then(|part| part.parse::<i64>().ok())
            .ok_or_else(|| format!("not an RFC 3339 timestamp: {value:?}"))
    };
    let year = i32::try_from(field(0, 4)?).map_err(|_| "year".to_string())?;
    let month = u8::try_from(field(5, 7)?).map_err(|_| "month".to_string())?;
    let day = u8::try_from(field(8, 10)?).map_err(|_| "day".to_string())?;
    let hour = u8::try_from(field(11, 13)?).map_err(|_| "hour".to_string())?;
    let minute = u8::try_from(field(14, 16)?).map_err(|_| "minute".to_string())?;
    let second = u8::try_from(field(17, 19)?).map_err(|_| "second".to_string())?;
    let mut offset_seconds = 0i64;
    if let Some(rest) = value.get(19..) {
        let rest = rest.trim();
        if rest.is_empty() || rest == "Z" || rest == "z" {
            // UTC.
        } else if rest.starts_with('+') || rest.starts_with('-') {
            let sign = if rest.starts_with('-') { -1 } else { 1 };
            let digits: String = rest
                .chars()
                .skip(1)
                .take_while(|character| character.is_ascii_digit())
                .collect();
            if digits.len() >= 2 {
                let hours: i64 = digits[..2].parse().map_err(|_| "offset".to_string())?;
                let minutes: i64 = if digits.len() >= 4 {
                    digits[2..4].parse().map_err(|_| "offset".to_string())?
                } else {
                    0
                };
                offset_seconds = sign * (hours * 3600 + minutes * 60);
            }
        } else if !rest.starts_with('.') {
            return Err(format!("unsupported timestamp suffix: {rest:?}"));
        }
    }
    let days = days_from_civil(year, month, day)?;
    Ok(
        days * 86_400 + i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second)
            - offset_seconds,
    )
}

fn days_from_civil(year: i32, month: u8, day: u8) -> Result<i64, String> {
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return Err("date out of range".to_string());
    }
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month = i32::from(month);
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + i32::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    Ok(i64::from(era * 146_097 + day_of_era - 719_468))
}

/// The inverse: epoch seconds → (year, month, day, hour, minute, second), UTC.
#[must_use]
pub fn civil_from_epoch(seconds: i64) -> (i32, u8, u8, u8, u8, u8) {
    let days = seconds.div_euclid(86_400);
    let seconds_of_day = seconds.rem_euclid(86_400);
    let hour = u8::try_from(seconds_of_day / 3600).unwrap_or(0);
    let minute = u8::try_from((seconds_of_day % 3600) / 60).unwrap_or(0);
    let second = u8::try_from(seconds_of_day % 60).unwrap_or(0);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    let year = year + i64::from(month <= 2);
    (
        i32::try_from(year).unwrap_or(1970),
        u8::try_from(month).unwrap_or(1),
        u8::try_from(day).unwrap_or(1),
        hour,
        minute,
        second,
    )
}

#[cfg(test)]
mod tests {
    use super::{civil_from_epoch, epoch_from_rfc3339, typst_escape};
    use crate::report::build_test_model;

    #[test]
    fn markup_characters_are_escaped() {
        assert_eq!(typst_escape("a#b*c_d"), "a\\#b\\*c\\_d");
        assert_eq!(typst_escape("[x] $y$"), "\\[x\\] \\$y\\$");
        assert_eq!(typst_escape("line\nbreak"), "line break");
    }

    #[test]
    fn rfc3339_round_trips_to_epoch() {
        let epoch = epoch_from_rfc3339("2026-11-28T09:58:53+00:00").expect("epoch");
        assert_eq!(epoch, 1_795_859_933);
        let (year, month, day, hour, minute, second) = civil_from_epoch(epoch);
        assert_eq!(
            (year, month, day, hour, minute, second),
            (2026, 11, 28, 9, 58, 53)
        );
        assert_eq!(
            epoch_from_rfc3339("2026-11-28T04:58:53-05:00").expect("offset"),
            epoch
        );
        assert!(epoch_from_rfc3339("yesterday").is_err());
    }

    #[test]
    fn plain_text_render_handles_non_latin_characters() {
        let rendered =
            super::render_plain("Résumé — 東京", "Привет\nこんにちは\nCafé", 1_795_859_933)
                .expect("plain render");
        assert!(!rendered.bytes.is_empty());
        assert!(rendered.page_count >= 1);
    }

    #[test]
    fn the_typst_source_is_deterministic() {
        let model = build_test_model();
        let first = super::typst_source(&model);
        let second = super::typst_source(&model);
        assert_eq!(first, second);
        assert!(first.contains("#outline(title: [Contents]"));
    }
}
