//! What a document conversion carries and what it leaves behind.
//!
//! The counts come from the `craft_wordmodel::Document` a reader produced — its parts, comments,
//! revisions, inline objects and sections — never from names or guesses about the source bytes.
//! A target that cannot carry a construct reports it as dropped instead of pretending the output
//! is complete.
//!
//! Scope of each count (all "body story" counts include paragraphs inside table cells; they do
//! not reach into secondary stories, which are counted as their own construct):
//! - `notes`: footnote/endnote stories in `Document::parts`.
//! - `comments`: entries in `Document::comments` (each has its own part).
//! - `revisions`: distinct revision records in `Document::revisions`. The reader shares one
//!   record per (kind, author, date, move name), so two changes stamped the same share one record.
//! - `text_boxes`: `PartKind::TextBox` stories.
//! - `images`: `InlineObject::Image` in the body story.
//! - `sections`: `Document::sections()`, i.e. section breaks plus the last section; page setup.
//! - `fields`: `InlineObject::Field` plus `InlineObject::FieldStart` range-field markers in the
//!   body story.
//! - `headers` / `footers`: `PartKind::Header` / `PartKind::Footer` stories.

use std::sync::Arc;

use craft_wordmodel::{Block, Document, InlineObject, PartKind};
use serde_json::{Value, json};

/// Deepest table nesting walked. The model bounds table nesting itself; this is a belt-and-braces
/// loop guard so a hostile model can never recurse without end.
const MAX_DEPTH: usize = 32;

/// The constructs a word-model document holds, counted once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Constructs {
    pub notes: usize,
    pub comments: usize,
    pub revisions: usize,
    pub text_boxes: usize,
    pub images: usize,
    pub sections: usize,
    pub fields: usize,
    pub headers: usize,
    pub footers: usize,
}

impl Constructs {
    /// Count what `document` holds.
    ///
    /// `page_setup`: whether the source format has page setup of its own. DOCX does; Markdown and
    /// HTML do not — their imported model still has Word's default last section, and counting
    /// that as a source construct would be a lie.
    pub fn of(document: &Document, page_setup: bool) -> Constructs {
        let mut counts = Constructs {
            sections: if page_setup {
                document.sections().len()
            } else {
                0
            },
            ..Constructs::default()
        };
        for part in document.parts.values() {
            match part.kind {
                PartKind::Footnote | PartKind::Endnote => counts.notes += 1,
                PartKind::TextBox => counts.text_boxes += 1,
                PartKind::Header => counts.headers += 1,
                PartKind::Footer => counts.footers += 1,
                // A comment's story is counted through `Document::comments`, its owner.
                PartKind::Comment => {}
            }
        }
        counts.comments = document.comments.len();
        counts.revisions = document.revisions.len();
        walk(&document.body, &mut counts, 0);
        counts
    }

    /// The counts as the JSON object both tools report.
    pub fn to_json(self) -> Value {
        json!({
            "notes": self.notes,
            "comments": self.comments,
            "revisions": self.revisions,
            "text_boxes": self.text_boxes,
            "images": self.images,
            "sections": self.sections,
            "fields": self.fields,
            "headers": self.headers,
            "footers": self.footers,
        })
    }
}

fn walk(blocks: &[Arc<Block>], counts: &mut Constructs, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    for block in blocks {
        match &**block {
            Block::Para(paragraph) => {
                for object in &paragraph.objects {
                    match object {
                        InlineObject::Image { .. } => counts.images += 1,
                        InlineObject::Field { .. } | InlineObject::FieldStart { .. } => {
                            counts.fields += 1
                        }
                        _ => {}
                    }
                }
            }
            Block::Table(table) => {
                for row in &table.rows {
                    for cell in &row.cells {
                        walk(&cell.blocks, counts, depth + 1);
                    }
                }
            }
        }
    }
}

/// The output format a conversion writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Markdown,
    Text,
    Html,
}

impl Target {
    /// Human name for the report sentence.
    fn name(self) -> &'static str {
        match self {
            Target::Markdown => "Markdown",
            Target::Text => "plain text",
            Target::Html => "HTML",
        }
    }

    /// HTML embeds picture bytes as `data:` URIs, so it carries body images. Markdown writes a
    /// placeholder that names a media file this converter does not write, and text has no place
    /// for them: both leave the bytes behind.
    fn carries_images(self) -> bool {
        matches!(self, Target::Html)
    }
}

/// The `dropped` object and the `report` sentence for one conversion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DropReport {
    /// Counts of constructs the target did not carry, same keys as [`Constructs::to_json`].
    pub dropped: Value,
    /// One human sentence: what was not carried, or that everything counted was.
    pub report: String,
}

/// Decide what `constructs` loses when the target is `target`.
pub fn report(constructs: Constructs, target: Target) -> DropReport {
    let images = if target.carries_images() {
        0
    } else {
        constructs.images
    };
    let dropped = json!({
        "notes": constructs.notes,
        "comments": constructs.comments,
        "revisions": constructs.revisions,
        "text_boxes": constructs.text_boxes,
        "images": images,
        "sections": constructs.sections,
        "fields": constructs.fields,
        "headers": constructs.headers,
        "footers": constructs.footers,
    });
    DropReport {
        dropped,
        report: sentence(constructs, target, images),
    }
}

fn sentence(constructs: Constructs, target: Target, images: usize) -> String {
    // Counted once each, in a fixed order, so the sentence is stable across runs and platforms.
    let items: [(usize, String); 8] = [
        (
            constructs.notes,
            count_phrase(constructs.notes, "note", "notes"),
        ),
        (
            constructs.comments,
            count_phrase(constructs.comments, "comment", "comments"),
        ),
        (
            constructs.revisions,
            count_phrase(constructs.revisions, "tracked change", "tracked changes"),
        ),
        (
            constructs.text_boxes,
            count_phrase(constructs.text_boxes, "text box", "text boxes"),
        ),
        (
            constructs.sections,
            count_phrase(constructs.sections, "section", "sections"),
        ),
        (
            constructs.fields,
            count_phrase(constructs.fields, "field", "fields"),
        ),
        (
            constructs.headers,
            count_phrase(constructs.headers, "header", "headers"),
        ),
        (
            constructs.footers,
            count_phrase(constructs.footers, "footer", "footers"),
        ),
    ];
    let present: Vec<(usize, String)> = items.into_iter().filter(|(count, _)| *count > 0).collect();
    let mut clauses: Vec<String> = Vec::new();
    if !present.is_empty() {
        let phrases: Vec<&str> = present.iter().map(|(_, phrase)| phrase.as_str()).collect();
        let verb = if present.len() == 1 && present[0].0 == 1 {
            "was"
        } else {
            "were"
        };
        clauses.push(format!("{} {verb} not carried", join_phrases(&phrases)));
    }
    if images > 0 {
        let (phrase, verb) = if images == 1 {
            ("1 image".to_string(), "was")
        } else {
            (format!("{images} images"), "were")
        };
        let what = match target {
            Target::Markdown => "not extracted (only a placeholder link was written)",
            _ => "not carried",
        };
        clauses.push(format!("{phrase} {verb} {what}"));
    }
    // `plain_text` keeps tracked-deleted runs: the text survives, the revision identity does not.
    // Say so, or "tracked changes were not carried" over-states the loss for this target.
    if target == Target::Text && constructs.revisions > 0 {
        clauses
            .push("the deleted text is still included, only its revision history is lost".into());
    }
    if clauses.is_empty() {
        return format!(
            "nothing was dropped: every counted construct in the source was carried into the {}",
            target.name()
        );
    }
    clauses.join("; ")
}

fn count_phrase(count: usize, singular: &str, plural: &str) -> String {
    format!("{count} {}", if count == 1 { singular } else { plural })
}

fn join_phrases(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => (*one).to_string(),
        [a, b] => format!("{a} and {b}"),
        _ => {
            let (last, head) = items
                .split_last()
                .map_or((&"", &[][..]), |(last, head)| (last, head));
            format!("{} and {last}", head.join(", "))
        }
    }
}
