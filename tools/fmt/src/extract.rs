//! `fmt_extract_text`: plain text for the families whose adopted crates can produce it.
//! PDF is deliberately unsupported (no interpreter in this build) and says so.

use craft_wordmodel::StoryRef;

use crate::detect::Family;

/// Extract plain text for `family`, refusing families with no text path.
pub fn extract(family: Family, bytes: &[u8]) -> Result<String, String> {
    match family {
        Family::Docx => {
            let document = craft_docx::read(bytes).map_err(|e| format!("DOCX read failed: {e}"))?;
            Ok(document.plain_text(StoryRef::Body))
        }
        Family::Markdown => {
            let text = String::from_utf8_lossy(bytes);
            let document = craft_markdown::import(&text);
            Ok(document.plain_text(StoryRef::Body))
        }
        Family::Html => {
            let text = craft_html::doc::decode(bytes);
            let document = craft_html::doc::import(&text);
            Ok(document.plain_text(StoryRef::Body))
        }
        Family::Text => Ok(String::from_utf8_lossy(bytes).into_owned()),
        Family::Pdf => Err(
            "PDF text extraction is not implemented in this build: reading characters needs the reader's \
             font/CMap interpreter (craft-pdf's `interpret` feature), which is not vendored. `fmt_inspect` \
             still reports the page count, version, encryption state and metadata."
                .into(),
        ),
        other => Err(format!(
            "no plain-text extractor for {}: this server extracts text from DOCX, Markdown, HTML and plain text",
            other.as_str()
        )),
    }
}

/// Cut `text` to at most `max_chars` characters on a char boundary. Returns the text and whether
/// it was cut.
pub fn truncate_chars(text: &str, max_chars: usize) -> (String, bool) {
    match text.char_indices().nth(max_chars) {
        Some((offset, _)) => (text[..offset].to_string(), true),
        None => (text.to_string(), false),
    }
}
