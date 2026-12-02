//! The report's self-contained HTML renderer (inline CSS, no scripts, no external fonts).
//!
//! The in-app preview loads this document in a sandboxed iframe without `allow-scripts`; the engine
//! serves the bytes with the report digest as the `ETag`. It is a rendering of the same
//! [`crate::report::ReportModel`] the PDF and Markdown use, never a second source.

use crate::report::{Block, ReportModel};

/// Render the model as one HTML document.
#[must_use]
pub fn render(model: &ReportModel) -> String {
    let mut out = String::with_capacity(model.blocks.len() * 512);
    out.push_str("<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">");
    out.push_str("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">");
    out.push_str("<title>");
    out.push_str(&escape(&model.title));
    out.push_str("</title><style>");
    out.push_str(CSS);
    out.push_str("</style></head><body><main>");
    out.push_str("<header><p class=\"kicker\">codedon library report</p><h1>");
    out.push_str(&escape(&model.title));
    out.push_str("</h1><p class=\"subtitle\">");
    out.push_str(&escape(&model.subtitle));
    out.push_str("</p><p class=\"meta\">generated ");
    out.push_str(&escape(&model.generated_at));
    out.push_str(" · catalog ");
    out.push_str(&escape(&model.catalog_digest));
    out.push_str("</p></header>");
    for block in &model.blocks {
        match block {
            Block::Heading { level, text } => {
                if *level == 1 {
                    // The cover already carries the level-1 title.
                    continue;
                }
                let tag = if *level == 2 { "h2" } else { "h3" };
                out.push_str(&format!("<{tag}>"));
                out.push_str(&escape(text));
                out.push_str(&format!("</{tag}>"));
            }
            Block::Paragraph { text } => {
                out.push_str("<p>");
                out.push_str(&escape(text));
                out.push_str("</p>");
            }
            Block::Note { text } => {
                out.push_str("<p class=\"note\">");
                out.push_str(&escape(text));
                out.push_str("</p>");
            }
            Block::Bullets { items } => {
                out.push_str("<ul>");
                for item in items {
                    out.push_str("<li>");
                    out.push_str(&escape(item));
                    out.push_str("</li>");
                }
                out.push_str("</ul>");
            }
            Block::Table {
                caption,
                columns,
                rows,
            } => {
                out.push_str("<table><caption>");
                out.push_str(&escape(caption));
                out.push_str("</caption><thead><tr>");
                for column in columns {
                    out.push_str("<th scope=\"col\">");
                    out.push_str(&escape(column));
                    out.push_str("</th>");
                }
                out.push_str("</tr></thead><tbody>");
                for row in rows {
                    out.push_str("<tr>");
                    for cell in row {
                        out.push_str("<td>");
                        out.push_str(&escape(cell));
                        out.push_str("</td>");
                    }
                    out.push_str("</tr>");
                }
                out.push_str("</tbody></table>");
            }
        }
    }
    out.push_str("</main></body></html>\n");
    out
}

const CSS: &str = "body{font:14px/1.5 Georgia,'Times New Roman',serif;color:#1b1b1f;background:#fbfaf8;margin:0}\
main{max-width:72rem;margin:0 auto;padding:2rem 2.5rem 4rem}\
header{border-bottom:2px solid #1b1b1f;padding-bottom:1rem;margin-bottom:1.25rem}\
.kicker{font:600 11px/1.4 system-ui,sans-serif;letter-spacing:.14em;text-transform:uppercase;color:#6b6b76;margin:0}\
h1{font-size:2.1rem;line-height:1.15;margin:.2rem 0 .4rem}h2{font-size:1.4rem;margin:2rem 0 .5rem;border-bottom:1px solid #d8d5cf;padding-bottom:.25rem}\
h3{font-size:1.05rem;margin:1.2rem 0 .35rem}.subtitle{font-size:1.05rem;color:#3a3a42;margin:.2rem 0}\
.meta{font:12px/1.4 ui-monospace,SFMono-Regular,Menlo,monospace;color:#6b6b76;word-break:break-all}\
.note{border-left:3px solid #9a7b4f;padding:.4rem .75rem;background:#f5f0e6;color:#4a3b22;font-size:13px}\
table{border-collapse:collapse;width:100%;margin:.6rem 0 1.2rem;font-size:12.5px}\
caption{text-align:left;font:600 12px/1.4 system-ui,sans-serif;color:#565660;padding:.2rem 0}\
th,td{border:1px solid #d8d5cf;padding:.28rem .45rem;text-align:left;vertical-align:top;word-break:break-word}\
th{background:#efece6;font:600 12px/1.4 system-ui,sans-serif;position:sticky;top:0}\
tr:nth-child(even) td{background:#f7f5f1}ul{margin:.35rem 0 1rem;padding-left:1.4rem}li{margin:.15rem 0}";

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(character),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::render;
    use crate::report::{Block, ReportModel};

    fn model() -> ReportModel {
        ReportModel {
            title: "T <&>".to_string(),
            subtitle: "s".to_string(),
            format: "codedon-library-report/1".to_string(),
            digest: "d".to_string(),
            catalog_digest: "c".to_string(),
            generated_at: "g".to_string(),
            typst_version: "0.15.1".to_string(),
            fonts: vec!["Libertinus Serif".to_string()],
            blocks: vec![
                Block::Heading {
                    level: 2,
                    text: "Counts".to_string(),
                },
                Block::Table {
                    caption: "Catalog".to_string(),
                    columns: vec!["Id".to_string()],
                    rows: vec![vec!["a<b".to_string()]],
                },
            ],
        }
    }

    #[test]
    fn html_escapes_data_and_has_no_script() {
        let html = render(&model());
        assert!(html.contains("T &lt;&amp;&gt;"));
        assert!(html.contains("a&lt;b"));
        assert!(!html.contains("<script"));
        assert!(html.contains("<table>"));
    }

    #[test]
    fn html_is_deterministic() {
        assert_eq!(render(&model()), render(&model()));
    }
}
