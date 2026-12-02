//! The report's Markdown renderer (for copy/paste and for the MCP report result).
//!
//! Deterministic like the other two: it walks the same [`crate::report::ReportModel`] block list.
//! Table cells escape `|` so a title can never break the table, and newlines in cells become
//! spaces (the model's rows already carry one-line values where needed).

use crate::report::{Block, ReportModel};

/// Render the model as Markdown.
#[must_use]
pub fn render(model: &ReportModel) -> String {
    let mut out = String::new();
    out.push_str("# ");
    out.push_str(&escape_inline(&model.title));
    out.push_str("\n\n");
    out.push_str(&escape_inline(&model.subtitle));
    out.push_str("\n\n");
    out.push_str(&format!(
        "*generated {} · catalog `{}` · report `{}`*\n\n",
        escape_inline(&model.generated_at),
        escape_inline(&model.catalog_digest),
        escape_inline(&model.digest)
    ));
    for block in &model.blocks {
        match block {
            Block::Heading { level, text } => {
                if *level == 1 {
                    continue;
                }
                let hashes = "#".repeat((*level as usize).min(6));
                out.push_str(&format!("{hashes} {}\n\n", escape_inline(text)));
            }
            Block::Paragraph { text } => {
                out.push_str(&escape_inline(text));
                out.push_str("\n\n");
            }
            Block::Note { text } => {
                out.push_str("> ");
                out.push_str(&escape_inline(text));
                out.push_str("\n\n");
            }
            Block::Bullets { items } => {
                for item in items {
                    out.push_str("- ");
                    out.push_str(&escape_inline(item));
                    out.push('\n');
                }
                out.push('\n');
            }
            Block::Table {
                caption,
                columns,
                rows,
            } => {
                out.push_str(&format!("**{}**\n\n", escape_inline(caption)));
                out.push_str("| ");
                out.push_str(
                    &columns
                        .iter()
                        .map(|column| escape_cell(column))
                        .collect::<Vec<_>>()
                        .join(" | "),
                );
                out.push_str(" |\n| ");
                out.push_str(
                    &columns
                        .iter()
                        .map(|_| "---")
                        .collect::<Vec<_>>()
                        .join(" | "),
                );
                out.push_str(" |\n");
                for row in rows {
                    out.push_str("| ");
                    out.push_str(
                        &row.iter()
                            .map(|cell| escape_cell(cell))
                            .collect::<Vec<_>>()
                            .join(" | "),
                    );
                    out.push_str(" |\n");
                }
                out.push('\n');
            }
        }
    }
    out
}

fn escape_cell(text: &str) -> String {
    text.replace('|', "\\|")
        .replace('\n', " ")
        .replace('\r', "")
}

fn escape_inline(text: &str) -> String {
    text.replace('\\', "\\\\").replace('`', "\\`")
}

#[cfg(test)]
mod tests {
    use super::render;
    use crate::report::{Block, ReportModel};

    #[test]
    fn markdown_escapes_table_pipes() {
        let model = ReportModel {
            title: "t".to_string(),
            subtitle: "s".to_string(),
            format: "f".to_string(),
            digest: "d".to_string(),
            catalog_digest: "c".to_string(),
            generated_at: "g".to_string(),
            typst_version: "0.15.1".to_string(),
            fonts: vec![],
            blocks: vec![Block::Table {
                caption: "Catalog".to_string(),
                columns: vec!["Id".to_string()],
                rows: vec![vec!["a|b".to_string()]],
            }],
        };
        let markdown = render(&model);
        assert!(markdown.contains("a\\|b"));
        assert_eq!(markdown, render(&model));
    }
}
