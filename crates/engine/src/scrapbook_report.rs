//! The scrapbook report: **one typed document, two renderers** (Markdown and PDF).
//!
//! Phase B8.7 shipped the Markdown report and answered `GET /v1/scrapbooks/{id}/report.pdf` with the
//! dated `report_pdf_unavailable` refusal because the build had no PDF renderer. This module closes
//! that gap without a second content model: [`ScrapbookReport`] is built once from the catalogue
//! record (title, generated date, catalogue summary, note, entry rows) and both renderers walk the
//! same fields, so the PDF cannot silently drift from the Markdown.
//!
//! # The PDF renderer
//!
//! Drawn directly with `pdf-writer` 0.15.0 (MIT OR Apache-2.0): a step-by-step writer, no browser,
//! no Python, no child process, no network. The three fonts are the PDF **base-14** faces
//! (Helvetica, Helvetica-Bold, Courier) with `/WinAnsiEncoding`, so no font bytes are embedded —
//! which is what keeps two renders of one catalogue byte-identical. The document has no clock: the
//! generated date and the `/CreationDate`/`/ModDate` metadata come from the catalogue record's
//! `updated_at`, and no `/ID` is written.
//!
//! Content bounds: at most [`MAX_REPORT_ENTRIES`] entry rows (the same cap as the Markdown report;
//! the remainder is stated, never silently dropped), one line per path, and at most
//! [`MAX_PDF_PAGES`] pages (unreachable with the entry cap — it is a hard fail-safe, and hitting it
//! adds a truncation note). Every value is laid out on one ellipsised line, so a hostile catalogue
//! cannot turn a page into an unbounded wrap.
//!
//! Escaping/encoding: Markdown table cells escape `|`, backticks and control characters; PDF strings
//! go through [`pdf_writer::Str`], which escapes parentheses/backslashes (or emits a hex string when
//! unbalanced), and every character is encoded into WinAnsi first — Latin-1 passes through, the
//! Windows-1252 punctuation block is mapped, and anything else becomes `?` (a documented limit of
//! not embedding a Unicode font).
//!
//! # What the report contains
//!
//! * the title (`Scrapbook: <name>`) and the generated date;
//! * the catalogue summary: id, root, path, files, directories, bytes, detected licence;
//! * the record's honest note (a truncated catalogue, oversized files) when present;
//! * every catalogued file: path, size in bytes, SHA-256, language and the root licence;
//! * the number of entries the renderer did not list (above the cap).

use pdf_writer::{Content, Date, Finish, Name, Pdf, Rect, Ref, Str, TextStr};

/// The most catalogue entries either renderer lists (the same bound as the Markdown report).
pub const MAX_REPORT_ENTRIES: usize = 2000;
/// A hard page bound for the PDF renderer. The entry cap keeps a real report far below it; reaching
/// it stops the entry list and states the truncation, so no catalogue can produce an unbounded PDF.
pub const MAX_PDF_PAGES: usize = 240;

/// A4 portrait, in PDF points (1/72 inch).
const PAGE_WIDTH: f32 = 595.28;
/// A4 portrait height, in PDF points.
const PAGE_HEIGHT: f32 = 841.89;
/// The page margin.
const MARGIN: f32 = 44.0;

/// The regular (body) font's resource name.
const FONT_REGULAR: Name<'static> = Name(b"F1");
/// The bold (heading) font's resource name.
const FONT_BOLD: Name<'static> = Name(b"F2");
/// The monospace (digest/metadata) font's resource name.
const FONT_MONO: Name<'static> = Name(b"F3");

/// One catalogued file in the report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportEntry {
    /// The workspace-relative path.
    pub path: String,
    /// The file size in bytes.
    pub bytes: u64,
    /// The file's lowercase SHA-256 hex.
    pub sha256: String,
    /// The detected language label, when known.
    pub language: Option<String>,
    /// The root licence the catalogue detected, when any.
    pub licence: Option<String>,
}

/// The report document both renderers consume.
///
/// The model holds no clock and no paths outside the record: every field is a stable projection of
/// the catalogue, so `markdown()` and `pdf()` are deterministic functions of this value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScrapbookReport {
    /// The document title (`Scrapbook: <name>`).
    pub title: String,
    /// The one-line provenance sentence.
    pub subtitle: String,
    /// The catalogue's `updated_at`, canonical RFC 3339 UTC.
    pub generated_at: String,
    /// The catalogue summary rows, in display order.
    pub summary: Vec<(String, String)>,
    /// The record's honest note, when it has one.
    pub note: Option<String>,
    /// The entries this renderer lists (at most [`MAX_REPORT_ENTRIES`]).
    pub entries: Vec<ReportEntry>,
    /// The number of entries in the catalogue **before** the cap.
    pub total_entries: usize,
}

impl ScrapbookReport {
    /// The number of entries listed.
    #[must_use]
    pub fn shown(&self) -> usize {
        self.entries.len()
    }

    /// The number of catalogued entries the renderers do not list.
    #[must_use]
    pub fn hidden(&self) -> usize {
        self.total_entries.saturating_sub(self.entries.len())
    }

    /// Render the document as Markdown (the `report.md` artifact).
    #[must_use]
    pub fn markdown(&self) -> String {
        let mut report = String::new();
        report.push_str(&format!("# {}\n\n", self.title));
        report.push_str(&format!(
            "{} Generated on {}.\n\n",
            self.subtitle, self.generated_at
        ));
        for (label, value) in &self.summary {
            // The three path-shaped facts are code-formatted in Markdown; the renderers share the
            // plain value, so the PDF shows the same text without markup.
            if matches!(label.as_str(), "id" | "root" | "path") {
                report.push_str(&format!("- {label}: `{}`\n", code_text(value)));
            } else {
                report.push_str(&format!("- {label}: {value}\n"));
            }
        }
        report.push('\n');
        if let Some(note) = self.note.as_deref() {
            report.push_str(&format!("> {}\n\n", one_line(note, usize::MAX)));
        }
        report.push_str("| path | bytes | sha256 | language | licence |\n");
        report.push_str("| --- | ---: | --- | --- | --- |\n");
        for entry in &self.entries {
            report.push_str(&format!(
                "| {} | {} | {} | {} | {} |\n",
                markdown_cell(&format!("`{}`", code_text(&entry.path))),
                entry.bytes,
                markdown_cell(&format!("`{}`", code_text(&entry.sha256))),
                markdown_cell(entry.language.as_deref().unwrap_or("-")),
                markdown_cell(entry.licence.as_deref().unwrap_or("-")),
            ));
        }
        if self.hidden() > 0 {
            report.push_str(&format!("\n({} more entries not shown)\n", self.hidden()));
        }
        report
    }

    /// Render the document as a PDF (`report.pdf`).
    ///
    /// Infallible by construction: every operation is an in-memory buffer write. Two calls on the
    /// same value return byte-identical output.
    #[must_use]
    pub fn pdf(&self) -> Vec<u8> {
        // The base-14 renderer is Latin-1 only. When the report contains a character it cannot
        // encode, render the same Markdown through the bundled Typst engine instead of printing
        // `?` (the library feature is on in the product build).
        if unicode_required(&self.markdown())
            && let Some(bytes) = unicode_pdf(&self.title, &self.markdown(), &self.generated_at)
        {
            return bytes;
        }
        let layout = self.layout();
        let page_count = layout.pages.len();
        debug_assert!(page_count <= MAX_PDF_PAGES);

        // Object ids: catalog, page tree, three fonts, document info, then one page + one content
        // stream per page. Ids are assigned in a fixed order, so the bytes are stable.
        let catalog_id = Ref::new(1);
        let pages_id = Ref::new(2);
        let regular_id = Ref::new(3);
        let bold_id = Ref::new(4);
        let mono_id = Ref::new(5);
        let info_id = Ref::new(6);
        let mut next = 7;
        let mut page_ids = Vec::with_capacity(page_count);
        let mut content_ids = Vec::with_capacity(page_count);
        for _ in 0..page_count {
            page_ids.push(Ref::new(next));
            next += 1;
            content_ids.push(Ref::new(next));
            next += 1;
        }

        let mut pdf = Pdf::new();
        pdf.catalog(catalog_id).pages(pages_id);
        pdf.pages(pages_id)
            .kids(page_ids.iter().copied())
            .count(i32::try_from(page_count).unwrap_or(i32::MAX));
        for (index, page_id) in page_ids.iter().enumerate() {
            let mut page = pdf.page(*page_id);
            page.parent(pages_id);
            page.media_box(Rect::new(0.0, 0.0, PAGE_WIDTH, PAGE_HEIGHT));
            page.contents(content_ids[index]);
            page.resources()
                .fonts()
                .pair(FONT_REGULAR, regular_id)
                .pair(FONT_BOLD, bold_id)
                .pair(FONT_MONO, mono_id);
            page.finish();
        }
        pdf.type1_font(regular_id)
            .base_font(Name(b"Helvetica"))
            .encoding_predefined(Name(b"WinAnsiEncoding"));
        pdf.type1_font(bold_id)
            .base_font(Name(b"Helvetica-Bold"))
            .encoding_predefined(Name(b"WinAnsiEncoding"));
        pdf.type1_font(mono_id)
            .base_font(Name(b"Courier"))
            .encoding_predefined(Name(b"WinAnsiEncoding"));
        {
            let mut info = pdf.document_info(info_id);
            info.title(TextStr(&self.title));
            info.author(TextStr("codedon"));
            info.creator(TextStr("codedon native scrapbook catalogue"));
            info.producer(TextStr("codedon (pdf-writer 0.15.0)"));
            if let Some(date) = pdf_date(&self.generated_at) {
                info.creation_date(date);
                info.modified_date(date);
            }
        }
        for (index, content) in layout.pages.iter().enumerate() {
            pdf.stream(content_ids[index], content.as_slice());
        }
        pdf.finish()
    }

    /// Lay the document out into finished page content streams.
    fn layout(&self) -> Layout {
        let mut layout = Layout::new(format!("codedon scrapbook report · {}", self.title));
        // Title, provenance and generated date.
        layout.text(FONT_BOLD, &ellipsize(&self.title, 58), 17.0, 20.0);
        layout.text(FONT_REGULAR, &ellipsize(&self.subtitle, 118), 9.0, 12.0);
        layout.text(
            FONT_MONO,
            &format!("Generated (UTC): {}", self.generated_at),
            8.0,
            11.0,
        );
        layout.gap(8.0);
        // The catalogue summary.
        layout.heading("Catalogue summary");
        for (label, value) in &self.summary {
            layout.text(
                FONT_REGULAR,
                &ellipsize(&format!("{label}: {value}"), 112),
                8.5,
                11.5,
            );
        }
        if let Some(note) = self.note.as_deref() {
            layout.gap(4.0);
            layout.text(
                FONT_REGULAR,
                &ellipsize(&format!("Note: {}", one_line(note, usize::MAX)), 112),
                8.0,
                11.0,
            );
        }
        layout.gap(6.0);
        layout.heading(&format!(
            "Entries ({}{})",
            self.shown(),
            if self.hidden() > 0 {
                format!(" of {}", self.total_entries)
            } else {
                String::new()
            }
        ));
        layout.text(
            FONT_MONO,
            "path · sha256 · bytes · language · licence",
            6.5,
            9.0,
        );
        layout.gap(3.0);

        let mut listed = 0usize;
        for entry in &self.entries {
            // The hard fail-safe: keep the PDF bounded even if the entry cap or page metrics change.
            if layout.pages.len() + 1 >= MAX_PDF_PAGES {
                break;
            }
            layout.entry(&entry.path, &entry_meta(entry));
            listed += 1;
        }
        let not_listed = self.hidden() + (self.entries.len() - listed);
        if not_listed > 0 {
            layout.gap(5.0);
            layout.text(
                FONT_REGULAR,
                &format!("({not_listed} more entries not shown)"),
                8.5,
                11.5,
            );
        }
        layout.finish()
    }
}

/// Lay out one page at a time into finished content streams.
struct Layout {
    /// Finished pages, in order.
    pages: Vec<Vec<u8>>,
    /// The content stream of the page being filled.
    current: Content,
    /// The current baseline position (`Td` coordinates are absolute on the first line).
    y: f32,
    /// Whether the current page has no text line yet (the first line sets the absolute position).
    fresh: bool,
    /// The footer text written at the bottom of every page.
    footer: String,
}

impl Layout {
    fn new(footer: String) -> Self {
        let mut current = Content::new();
        current.begin_text();
        Self {
            pages: Vec::new(),
            current,
            y: PAGE_HEIGHT - MARGIN,
            fresh: true,
            footer,
        }
    }

    /// Break the page when the next line would cross the bottom margin.
    fn ensure(&mut self, leading: f32) {
        if self.fresh {
            return;
        }
        if self.y - leading < MARGIN + 14.0 {
            self.end_page();
            self.start_page();
        }
    }

    /// Write one line and advance the baseline.
    fn text(&mut self, font: Name, text: &str, size: f32, leading: f32) {
        self.ensure(leading);
        if self.fresh {
            self.current
                .set_font(font, size)
                .next_line(MARGIN, self.y)
                .set_leading(-leading);
            self.fresh = false;
        } else {
            self.current.set_font(font, size).next_line_using_leading();
        }
        self.current.show(Str(&win_ansi(text)));
        self.y -= leading;
    }

    /// A bold section heading.
    fn heading(&mut self, text: &str) {
        self.gap(5.0);
        self.text(FONT_BOLD, &ellipsize(text, 96), 10.5, 14.0);
    }

    /// One catalogue entry: the path line and the digest/metadata line.
    fn entry(&mut self, path: &str, meta: &str) {
        // Keep the two lines of one entry on the same page when they fit there.
        self.ensure(10.0 + 8.5 + 3.0);
        self.text(FONT_REGULAR, &ellipsize(path, 112), 8.0, 10.0);
        self.text(FONT_MONO, &ellipsize(meta, 122), 6.5, 8.5);
        self.gap(3.0);
    }

    /// Vertical space; a page break is taken by the next line if the space is not there.
    fn gap(&mut self, points: f32) {
        self.y -= points;
    }

    fn end_page(&mut self) {
        // The footer is the last absolute line of the page; the page number is 1-based.
        let number = self.pages.len() + 1;
        self.current
            .set_font(FONT_MONO, 7.0)
            .next_line(MARGIN, MARGIN * 0.55)
            .show(Str(&win_ansi(&format!(
                "{} · page {number}",
                ellipsize(&self.footer, 110)
            ))));
        self.current.end_text();
        let finished = std::mem::replace(&mut self.current, Content::new());
        self.pages.push(finished.finish().into_vec());
    }

    fn start_page(&mut self) {
        self.current = Content::new();
        self.current.begin_text();
        self.y = PAGE_HEIGHT - MARGIN;
        self.fresh = true;
    }

    fn finish(mut self) -> Layout {
        self.end_page();
        self
    }
}

/// The digest/metadata line of one entry, in Courier.
fn entry_meta(entry: &ReportEntry) -> String {
    format!(
        "sha256 {}  {} B  {}  {}",
        entry.sha256,
        entry.bytes,
        entry.language.as_deref().unwrap_or("-"),
        entry.licence.as_deref().unwrap_or("-"),
    )
}

/// Ellipsise to `max` characters (never splits a code point; the ellipsis counts as one).
fn ellipsize(text: &str, max: usize) -> String {
    let flat = one_line(text, usize::MAX);
    if flat.chars().count() <= max {
        flat
    } else {
        let mut clipped: String = flat.chars().take(max.saturating_sub(1)).collect();
        clipped.push('…');
        clipped
    }
}

/// Flatten whitespace/controls to single spaces and keep at most `max` characters.
fn one_line(text: &str, max: usize) -> String {
    let mut out = String::with_capacity(text.len().min(max.max(16)));
    let mut written = 0usize;
    let mut space = false;
    for character in text.chars() {
        if character.is_whitespace() || character.is_control() {
            space = !out.is_empty();
            continue;
        }
        if space {
            out.push(' ');
            written += 1;
            space = false;
        }
        out.push(character);
        written += 1;
        if written >= max {
            break;
        }
    }
    out
}

/// Escape text used inside a Markdown table cell.
fn markdown_cell(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '|' => out.push_str("\\|"),
            '\n' | '\r' | '\t' => out.push(' '),
            character if character.is_control() => out.push(' '),
            character => out.push(character),
        }
    }
    out
}

/// Text placed inside a Markdown code span (a backtick would end it early).
fn code_text(text: &str) -> String {
    one_line(text, usize::MAX).replace('`', "'")
}

/// True when the base-14 WinAnsi renderer would have to replace a character with `?`.
fn unicode_required(text: &str) -> bool {
    text.chars().any(|character| {
        let code = character as u32;
        if code <= 0x7f {
            return false;
        }
        if (0x00a0..=0x00ff).contains(&code) {
            return false;
        }
        !matches!(
            character,
            '€' | '‚'
                | 'ƒ'
                | '„'
                | '…'
                | '†'
                | '‡'
                | 'ˆ'
                | '‰'
                | 'Š'
                | '‹'
                | 'Œ'
                | 'Ž'
                | '‘'
                | '’'
                | '“'
                | '”'
                | '•'
                | '–'
                | '—'
                | '˜'
                | '™'
                | 'š'
                | '›'
                | 'œ'
                | 'ž'
                | 'Ÿ'
        )
    })
}

#[cfg(feature = "library")]
fn unicode_pdf(title: &str, markdown: &str, generated_at: &str) -> Option<Vec<u8>> {
    let epoch = codedon_library::report::typst_pdf::epoch_from_rfc3339(generated_at).ok()?;
    codedon_library::report::typst_pdf::render_plain(title, markdown, epoch)
        .ok()
        .map(|rendered| rendered.bytes)
}

#[cfg(not(feature = "library"))]
fn unicode_pdf(_title: &str, _markdown: &str, _generated_at: &str) -> Option<Vec<u8>> {
    None
}

/// Encode text for a base-14 font with `/WinAnsiEncoding` (Windows-1252).
///
/// Latin-1 (`U+00A0..=U+00FF`) and ASCII keep their code point; the Windows-1252 0x80–0x9F
/// punctuation block is mapped; control characters become spaces; anything else becomes `?` (this
/// renderer embeds no Unicode font, and a replacement is stated rather than invented glyphs).
fn win_ansi(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for character in text.chars() {
        let code = u32::from(character);
        match character {
            '\n' | '\r' | '\t' => out.push(b' '),
            character if character.is_control() => out.push(b' '),
            _ if code <= 0x7e => out.push(u8::try_from(code).unwrap_or(b'?')),
            '\u{20ac}' => out.push(0x80),
            '\u{201a}' => out.push(0x82),
            '\u{0192}' => out.push(0x83),
            '\u{201e}' => out.push(0x84),
            '\u{2026}' => out.push(0x85),
            '\u{2020}' => out.push(0x86),
            '\u{2021}' => out.push(0x87),
            '\u{02c6}' => out.push(0x88),
            '\u{2030}' => out.push(0x89),
            '\u{0160}' => out.push(0x8a),
            '\u{2039}' => out.push(0x8b),
            '\u{0152}' => out.push(0x8c),
            '\u{017d}' => out.push(0x8e),
            '\u{2018}' => out.push(0x91),
            '\u{2019}' => out.push(0x92),
            '\u{201c}' => out.push(0x93),
            '\u{201d}' => out.push(0x94),
            '\u{2022}' => out.push(0x95),
            '\u{2013}' => out.push(0x96),
            '\u{2014}' => out.push(0x97),
            '\u{02dc}' => out.push(0x98),
            '\u{2122}' => out.push(0x99),
            '\u{0161}' => out.push(0x9a),
            '\u{203a}' => out.push(0x9b),
            '\u{0153}' => out.push(0x9c),
            '\u{017e}' => out.push(0x9e),
            '\u{0178}' => out.push(0x9f),
            _ if (0xa0..=0xff).contains(&code) => out.push(u8::try_from(code).unwrap_or(b'?')),
            _ => out.push(b'?'),
        }
    }
    out
}

/// The PDF document date for a canonical RFC 3339 **UTC** timestamp, when it parses.
///
/// PDF dates have no sub-second field; the value is UTC (`Z`), matching the record's canonical form.
/// A non-UTC offset is refused rather than silently treated as UTC: the scrape record is always
/// canonical, so an offset means the caller's value is not the record's, and no date is invented.
fn pdf_date(timestamp: &str) -> Option<Date> {
    let bytes = timestamp.as_bytes();
    // `YYYY-MM-DDTHH:MM:SS[.fff]Z` is 20..=24 bytes; the fixed fields are all ASCII digits.
    if bytes.len() < 20 {
        return None;
    }
    let suffix = timestamp.get(19..)?;
    let okay_suffix = suffix.is_empty()
        || suffix.eq_ignore_ascii_case("Z")
        || (suffix.starts_with('.')
            && suffix.ends_with(['Z', 'z'])
            && suffix[1..suffix.len() - 1]
                .bytes()
                .all(|byte| byte.is_ascii_digit()));
    if !okay_suffix {
        return None;
    }
    let number = |start: usize, end: usize| -> Option<u16> {
        timestamp.get(start..end)?.parse::<u16>().ok()
    };
    let month = number(5, 7)?;
    let day = number(8, 10)?;
    let hour = number(11, 13)?;
    let minute = number(14, 16)?;
    let second = number(17, 19)?;
    let year = number(0, 4)?;
    Some(
        Date::new(year)
            .month(u8::try_from(month).ok()?)
            .day(u8::try_from(day).ok()?)
            .hour(u8::try_from(hour).ok()?)
            .minute(u8::try_from(minute).ok()?)
            .second(u8::try_from(second).ok()?)
            .utc_offset_hour(0),
    )
}

#[cfg(test)]
mod tests {
    use super::{
        MAX_PDF_PAGES, MAX_REPORT_ENTRIES, ReportEntry, ScrapbookReport, ellipsize, pdf_date,
        unicode_required, win_ansi,
    };

    fn entry(index: usize) -> ReportEntry {
        ReportEntry {
            path: format!("src/module{index}.rs"),
            bytes: 21 + index as u64,
            sha256: format!("{index:064x}"),
            language: Some("rust".to_string()),
            licence: Some("MIT".to_string()),
        }
    }

    fn report(entries: usize) -> ScrapbookReport {
        ScrapbookReport {
            title: "Scrapbook: demo-catalogue".to_string(),
            subtitle: "Generated by codedon's native catalogue (no repository scraper was run)."
                .to_string(),
            generated_at: "2026-12-02T11:41:44.123Z".to_string(),
            summary: vec![
                ("id".to_string(), "sb-0192".to_string()),
                ("root".to_string(), "workspace:demo".to_string()),
                ("files".to_string(), entries.to_string()),
                ("bytes".to_string(), "4096".to_string()),
                ("licence".to_string(), "MIT".to_string()),
            ],
            note: None,
            entries: (0..entries).map(entry).collect(),
            total_entries: entries,
        }
    }

    #[test]
    fn markdown_carries_the_summary_and_every_entry_field() {
        let markdown = report(2).markdown();
        assert!(markdown.starts_with("# Scrapbook: demo-catalogue\n"));
        assert!(markdown.contains("Generated on 2026-12-02T11:41:44.123Z."));
        assert!(markdown.contains("- files: 2"));
        assert!(markdown.contains("- licence: MIT"));
        assert!(markdown.contains("| path | bytes | sha256 | language | licence |"));
        assert!(markdown.contains("`src/module0.rs`"));
        assert!(
            markdown.contains("`0000000000000000000000000000000000000000000000000000000000000000`")
        );
        assert!(markdown.contains("| 21 |"));
        assert!(markdown.contains("| rust | MIT |"));
        assert!(!markdown.contains("more entries not shown"));
    }

    #[test]
    fn markdown_escapes_table_and_code_span_characters() {
        let mut model = report(1);
        model.entries[0].path = "src/a|b`c\n.rs".to_string();
        let markdown = model.markdown();
        assert!(markdown.contains("`src/a\\|b'c .rs`"), "{markdown}");
        assert!(
            !markdown.contains("| src/a|b"),
            "an unescaped pipe must not break the table row"
        );
    }

    #[test]
    fn markdown_states_the_hidden_entries() {
        let mut model = report(MAX_REPORT_ENTRIES);
        model.total_entries = MAX_REPORT_ENTRIES + 7;
        assert!(model.markdown().contains("(7 more entries not shown)"));
    }

    #[test]
    fn the_pdf_is_parseable_deterministic_and_bounded() {
        let model = report(2);
        let first = model.pdf();
        let second = model.pdf();
        assert_eq!(first, second, "two renders must be byte-identical");
        assert!(first.starts_with(b"%PDF"));
        assert!(first.windows(b"%%EOF".len()).any(|w| w == b"%%EOF"));
        let document = lopdf::Document::load_mem(&first).expect("lopdf parses the PDF");
        let pages = document.get_pages();
        assert_eq!(pages.len(), 1);
        let text = document
            .extract_text(&pages.keys().copied().collect::<Vec<_>>())
            .expect("extract text");
        assert!(text.contains("Scrapbook: demo-catalogue"), "{text}");
        assert!(text.contains("2026-12-02T11:41:44.123Z"), "{text}");
        assert!(text.contains("src/module0.rs"), "{text}");
        assert!(text.contains(&format!("{:064x}", 0)), "{text}");
        assert!(text.contains("rust"), "{text}");
        assert!(text.contains("MIT"), "{text}");
        assert!(text.contains("page 1"), "{text}");
    }

    #[test]
    fn a_non_latin_report_uses_the_unicode_pdf_path() {
        let mut model = report(1);
        model.title.push_str(" 東京 — Привет");
        let bytes = model.pdf();
        assert!(bytes.starts_with(b"%PDF"));
        let document = lopdf::Document::load_mem(&bytes).expect("unicode PDF parses");
        assert!(!document.get_pages().is_empty());
        assert!(unicode_required(&model.title));
    }

    #[test]
    fn the_pdf_paginates_and_states_the_truncation() {
        // More entries than the cap: the PDF lists the cap, says how many were not shown, and the
        // page count stays inside the hard bound.
        let mut model = report(MAX_REPORT_ENTRIES);
        model.total_entries = MAX_REPORT_ENTRIES + 11;
        let bytes = model.pdf();
        let document = lopdf::Document::load_mem(&bytes).expect("lopdf parses the PDF");
        let pages = document.get_pages();
        assert!(pages.len() > 1, "a capped report spans pages");
        assert!(pages.len() <= MAX_PDF_PAGES);
        let text = document
            .extract_text(&pages.keys().copied().collect::<Vec<_>>())
            .expect("extract text");
        assert!(
            text.contains("(11 more entries not shown)"),
            "the truncation is stated"
        );
    }

    #[test]
    fn the_pdf_metadata_uses_the_pinned_timestamp_only() {
        let bytes = report(1).pdf();
        let raw = String::from_utf8_lossy(&bytes);
        assert!(raw.contains("codedon (pdf-writer 0.15.0)"));
        assert!(
            raw.contains("D:20261202114144Z"),
            "the pinned catalogue date is the PDF date"
        );
    }

    #[test]
    fn win_ansi_is_closed_and_stated() {
        assert_eq!(win_ansi("plain ascii"), b"plain ascii".to_vec());
        assert_eq!(win_ansi("naive\u{ef}"), b"naive\xef".to_vec());
        assert_eq!(win_ansi("a|b(c)\\"), b"a|b(c)\\".to_vec());
        assert_eq!(win_ansi("price \u{20ac}5"), b"price \x805".to_vec());
        assert_eq!(win_ansi("line\nbreak"), b"line break".to_vec());
        assert_eq!(win_ansi("\u{4e2d}"), b"?".to_vec());
    }

    #[test]
    fn ellipsis_is_bounded_and_utf8_safe() {
        assert_eq!(ellipsize("short", 10), "short");
        let clipped = ellipsize("abcdefghijklmnop", 8);
        assert_eq!(clipped.chars().count(), 8);
        assert!(clipped.ends_with('…'));
        assert_eq!(
            ellipsize("\u{4e2d}\u{6587}\u{4e2d}\u{6587}", 3)
                .chars()
                .count(),
            3
        );
    }

    #[test]
    fn dates_parse_or_fail_closed() {
        assert!(pdf_date("2026-12-02T11:41:44.123Z").is_some());
        assert!(pdf_date("2026-12-02T11:41:44Z").is_some());
        // A malformed value never invents a date.
        assert!(pdf_date("yesterday").is_none());
        assert!(pdf_date("2026-12-02").is_none());
        // The record's canonical form is UTC; a local offset is refused, not relabelled as UTC.
        assert!(pdf_date("2026-12-02T11:41:44+01:00").is_none());
    }
}
