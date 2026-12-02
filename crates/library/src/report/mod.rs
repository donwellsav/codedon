//! The report: one typed model, three renderers (Typst→PDF, HTML, Markdown).
//!
//! The old 194-page PDF is **not reproduced**: its source HTML is not in the repository, it was a
//! HeadlessChrome 158 print, and its TOC used AGPL PyMuPDF tooling (research §6.1). What B1 owes
//! parity on is **content coverage**, and that is what this model makes machine-checkable: every one
//! of the 322 ids appears exactly once, the claims ledger's rows appear, the 29 attribution rows
//! appear, the 316/6 licence split and the six `NOASSERTION` notes appear verbatim.
//!
//! Determinism: the model has no clock; the PDF's timestamp is pinned to `SOURCE_DATE_EPOCH` or the
//! catalog's `generated_at`, fonts are the bundled pinned set, entries are sorted by id, and the
//! renderers walk the block list in order. Two renders are byte-identical (G5).

pub mod html;
pub mod markdown;
#[cfg(feature = "pdf")]
pub mod typst_pdf;

use serde::{Deserialize, Serialize};

use crate::catalog::Catalog;
use crate::model;
use crate::root::LibraryRoot;

/// One block of the report. The three renderers consume exactly this AST.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Block {
    /// A heading; level 1 is the cover title.
    Heading {
        /// 1–3.
        level: u8,
        /// The text.
        text: String,
    },
    /// A paragraph.
    Paragraph {
        /// The text.
        text: String,
    },
    /// A table.
    Table {
        /// The caption (also the accessible name).
        caption: String,
        /// Column headers.
        columns: Vec<String>,
        /// Rows, in the model's deterministic order.
        rows: Vec<Vec<String>>,
    },
    /// A bullet list.
    Bullets {
        /// The items.
        items: Vec<String>,
    },
    /// An honest note (a limit, a provenance fact).
    Note {
        /// The text.
        text: String,
    },
}

/// The typed report model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportModel {
    /// The report title.
    pub title: String,
    /// The one-line subtitle.
    pub subtitle: String,
    /// The model format id.
    pub format: String,
    /// SHA-256 of the canonical JSON of this model (the report artifact's identity).
    pub digest: String,
    /// The library catalog digest the report was built from.
    pub catalog_digest: String,
    /// The library's recorded generation time.
    pub generated_at: String,
    /// The canonical Typst version pinned for the PDF renderer.
    pub typst_version: String,
    /// The pinned font set (the PDF gate asserts it).
    pub fonts: Vec<String>,
    /// The blocks, in render order.
    pub blocks: Vec<Block>,
}

impl ReportModel {
    /// The canonical JSON used for the digest and the coverage test.
    #[must_use]
    pub fn canonical_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Every id the catalog table carries (for the coverage gate).
    #[must_use]
    pub fn catalog_ids(&self) -> Vec<String> {
        let mut ids = Vec::new();
        for block in &self.blocks {
            if let Block::Table { caption, rows, .. } = block
                && caption == "Catalog"
            {
                for row in rows {
                    if let Some(id) = row.first() {
                        ids.push(id.clone());
                    }
                }
            }
        }
        ids
    }
}

/// The pinned Typst version (exact).
pub const TYPST_VERSION: &str = "0.15.1";
/// The pinned font families the bundled `typst-assets` provides. The PDF gate asserts the embedded
/// set; the licence exception and notices live in `deny.toml`, `LICENSES/` and `THIRD_PARTY.md`.
pub const FONTS: [&str; 3] = [
    "Libertinus Serif",
    "New Computer Modern",
    "DejaVu Sans Mono",
];

/// Build the report model from an open library.
#[must_use]
pub fn build(root: &LibraryRoot, catalog: &Catalog) -> ReportModel {
    let raw = catalog.raw();
    let stats = &raw.stats;
    let licence = catalog.licence_summary();
    let claims = catalog.claims();
    let attribution = catalog.attribution();
    let bundles = catalog.bundles();
    let formats = catalog.formats();
    let mut blocks: Vec<Block> = Vec::new();

    blocks.push(Block::Heading {
        level: 1,
        text: "codedon library report".to_string(),
    });
    blocks.push(Block::Paragraph {
        text: format!(
            "The scrap library as this build reads it: {} entries, {} payload files, {} recorded \
             licence files and {} NOASSERTION records. Generated from the library's own generated \
             data, not from a copied or migrated database.",
            stats.scraps, stats.files, licence.backed, licence.noassertion
        ),
    });
    blocks.push(Block::Note {
        text: format!(
            "Catalog digest {}. Report model digest {}. The PDF's timestamp is pinned (see \
             Provenance); page count is not a parity gate — content coverage is.",
            root.digest(),
            "-" // replaced after the model is built
        ),
    });

    blocks.push(Block::Heading {
        level: 2,
        text: "Method and honesty".to_string(),
    });
    blocks.push(Block::Paragraph {
        text: "This build is a read-only consumer of the library's generated files. It does not \
               import, migrate or copy the 76 MB payload at open; it does not re-run the vendored \
               build checks; and it never calls the recorded `pass` a verification by this app."
            .to_string(),
    });
    blocks.push(Block::Bullets {
        items: vec![
            "`recorded` means the library's generator recorded it; it is shown as recorded."
                .to_string(),
            "`re-checked by codedon` is reserved for the explicit verify action (payload hashes, licence evidence files, counts)."
                .to_string(),
            "Reuse-risk bands and mined limitations are evidence, not verdicts.".to_string(),
            "Copies and licence bundles refuse NOASSERTION records; no notice is invented."
                .to_string(),
        ],
    });

    blocks.push(Block::Heading {
        level: 2,
        text: "Counts".to_string(),
    });
    blocks.push(Block::Table {
        caption: "Counts".to_string(),
        columns: vec!["Measure".to_string(), "Value".to_string()],
        rows: vec![
            row2("Entries", stats.scraps.to_string()),
            row2(
                "By kind",
                format!(
                    "crate {}/{} · part {}/{} · doc {}/{}",
                    stats.by_kind.get("crate").map_or(0, |bucket| bucket.scraps),
                    format_kinds(stats, "crate"),
                    stats.by_kind.get("part").map_or(0, |bucket| bucket.scraps),
                    format_kinds(stats, "part"),
                    stats.by_kind.get("doc").map_or(0, |bucket| bucket.scraps),
                    format_kinds(stats, "doc"),
                ),
            ),
            row2("Payload files", stats.files.to_string()),
            row2("Payload bytes", stats.bytes.to_string()),
            row2("Source repositories", stats.repos.to_string()),
            row2("Lines", stats.lines.to_string()),
            row2("Tests (recorded)", stats.tests.to_string()),
            row2(
                "Recorded licences",
                format!(
                    "{} backed · {} NOASSERTION",
                    licence.backed, licence.noassertion
                ),
            ),
            row2("Claims ledger rows", claims.claims.len().to_string()),
            row2(
                "Attribution repositories",
                attribution.repositories.len().to_string(),
            ),
            row2("Format matrix rows", formats.rows.len().to_string()),
            row2("Starter bundles", bundles.len().to_string()),
        ],
    });

    blocks.push(Block::Heading {
        level: 2,
        text: "Build status (recorded, not re-run)".to_string(),
    });
    let mut build_rows = Vec::new();
    let mut statuses: Vec<(&String, &u64)> = catalog.build_counts().iter().collect();
    statuses.sort_by(|left, right| left.0.cmp(right.0));
    for (status, count) in statuses {
        build_rows.push(row2(status, count.to_string()));
    }
    blocks.push(Block::Table {
        caption: "Build status".to_string(),
        columns: vec!["Status".to_string(), "Entries".to_string()],
        rows: build_rows,
    });
    blocks.push(Block::Note {
        text:
            "`pass` means the vendored `cargo check` succeeded at generation time. The 204 crate \
               checks were not re-run by this app."
                .to_string(),
    });

    blocks.push(Block::Heading {
        level: 2,
        text: "Catalog".to_string(),
    });
    let mut entries: Vec<&model::Entry> = raw.entries.iter().collect();
    entries.sort_by(|left, right| left.id.cmp(&right.id));
    let mut catalog_rows = Vec::with_capacity(entries.len());
    for entry in &entries {
        catalog_rows.push(vec![
            entry.id.clone(),
            entry.kind.clone(),
            entry.category.clone(),
            one_line(&entry.title, 110),
            entry.license.clone().unwrap_or_default(),
            catalog.build_info(entry).status,
            entry.lines.to_string(),
            entry.file_count.to_string(),
        ]);
    }
    blocks.push(Block::Table {
        caption: "Catalog".to_string(),
        columns: vec![
            "Id".to_string(),
            "Kind".to_string(),
            "Category".to_string(),
            "Title".to_string(),
            "Licence".to_string(),
            "Build".to_string(),
            "Lines".to_string(),
            "Files".to_string(),
        ],
        rows: catalog_rows,
    });

    blocks.push(Block::Heading {
        level: 2,
        text: "Licences".to_string(),
    });
    blocks.push(Block::Table {
        caption: "Recorded licences".to_string(),
        columns: vec!["Licence".to_string(), "Entries".to_string()],
        rows: licence
            .top
            .iter()
            .map(|count| row2(&count.license, count.count.to_string()))
            .collect(),
    });
    let mut noassertion_notes: Vec<String> = Vec::new();
    for row in &attribution.noassertion {
        noassertion_notes.push(format!("- `{}` (`{}`) — {}", row.id, row.repo, row.note));
    }
    blocks.push(Block::Bullets {
        items: noassertion_notes,
    });
    blocks.push(Block::Note {
        text: format!(
            "{} entries are backed by a recorded licence file; {} are NOASSERTION and are refused \
             by copy and the licence bundle. The notes above are the records' verbatim reasons.",
            licence.backed, licence.noassertion
        ),
    });

    blocks.push(Block::Heading {
        level: 2,
        text: "Attribution".to_string(),
    });
    blocks.push(Block::Table {
        caption: "Attribution".to_string(),
        columns: vec![
            "Repository".to_string(),
            "Commit".to_string(),
            "Scraps".to_string(),
            "Licences".to_string(),
        ],
        rows: attribution
            .repositories
            .iter()
            .map(|row| {
                vec![
                    row.repo.clone(),
                    row.commit.clone(),
                    row.scraps.to_string(),
                    row.licenses.clone(),
                ]
            })
            .collect(),
    });
    blocks.push(Block::Bullets {
        items: if attribution.licence_files.is_empty() {
            vec!["Licence texts: none listed under `LICENSES/`".to_string()]
        } else {
            vec![format!(
                "Licence texts in `LICENSES/`: {}",
                attribution.licence_files.join(", ")
            )]
        },
    });

    blocks.push(Block::Heading {
        level: 2,
        text: "Claims ledger".to_string(),
    });
    blocks.push(Block::Paragraph {
        text: format!(
            "{} claims as recorded by the library's generator ({}), with this app's re-checked \
             subset marked.",
            claims.claims.len(),
            claims.generated_at
        ),
    });
    blocks.push(Block::Table {
        caption: "Claims".to_string(),
        columns: vec![
            "Claim".to_string(),
            "Status".to_string(),
            "Evidence".to_string(),
            "Re-checked by codedon".to_string(),
        ],
        rows: claims
            .claims
            .iter()
            .map(|claim| {
                vec![
                    claim.claim.clone(),
                    claim.status.clone(),
                    claim.evidence.clone(),
                    if claims.rechecked.contains(&claim.id) {
                        "yes".to_string()
                    } else {
                        "recorded".to_string()
                    },
                ]
            })
            .collect(),
    });

    blocks.push(Block::Heading {
        level: 2,
        text: "Format matrix".to_string(),
    });
    blocks.push(Block::Table {
        caption: "Formats".to_string(),
        columns: vec![
            "Crate".to_string(),
            "Group".to_string(),
            "Formats".to_string(),
            "Access".to_string(),
            "Apps".to_string(),
            "Lines".to_string(),
            "Build".to_string(),
        ],
        rows: formats
            .rows
            .iter()
            .map(|row| {
                vec![
                    row.crate_name.clone(),
                    row.group.clone(),
                    row.formats.clone(),
                    row.access.clone(),
                    row.apps.to_string(),
                    row.lines.to_string(),
                    row.build.clone(),
                ]
            })
            .collect(),
    });

    blocks.push(Block::Heading {
        level: 2,
        text: "Starter bundles".to_string(),
    });
    blocks.push(Block::Table {
        caption: "Bundles".to_string(),
        columns: vec![
            "Bundle".to_string(),
            "Title".to_string(),
            "Picks".to_string(),
            "Resolved".to_string(),
        ],
        rows: bundles
            .iter()
            .map(|bundle| {
                vec![
                    bundle.id.clone(),
                    bundle.title.clone(),
                    bundle.pick_count.to_string(),
                    bundle.known_pick_count.to_string(),
                ]
            })
            .collect(),
    });

    blocks.push(Block::Heading {
        level: 2,
        text: "Provenance".to_string(),
    });
    let mut provenance = vec![
        row2("Catalog digest", root.digest().to_string()),
        row2("Catalog generated_at", raw.generated_at.clone()),
        row2("Report format", "codedon-library-report/1".to_string()),
        row2("Typst version (pinned)", TYPST_VERSION.to_string()),
        row2("Fonts (pinned)", FONTS.join(", ")),
    ];
    let mut repos: Vec<(&String, &String)> = raw.source_commits.iter().collect();
    repos.sort_by(|left, right| left.0.cmp(right.0));
    for (repo, commit) in repos {
        provenance.push(row2(&format!("pin {repo}"), commit.clone()));
    }
    blocks.push(Block::Table {
        caption: "Provenance".to_string(),
        columns: vec!["Fact".to_string(), "Value".to_string()],
        rows: provenance,
    });

    blocks.push(Block::Heading {
        level: 2,
        text: "What this is not".to_string(),
    });
    blocks.push(Block::Bullets {
        items: vec![
            "Not a migration: the library stays where it is and is read in place.".to_string(),
            "Not a re-verification: payload hashes are re-checked only by the explicit verify action."
                .to_string(),
            "Not the old 194-page hand-authored report; page count is not a parity gate."
                .to_string(),
            "Not a licence opinion: the recorded evidence and the SPDX policy decide, not prose."
                .to_string(),
            "Not complete: compiled format proxies, scaffold/vend jobs and repo tools are later phases (B5/B1b)."
                .to_string(),
        ],
    });

    let mut model = ReportModel {
        title: "codedon library report".to_string(),
        subtitle: format!(
            "{} entries · {} claims · {} attribution rows · {}/{} licences",
            raw.entries.len(),
            claims.claims.len(),
            attribution.repositories.len(),
            licence.backed,
            licence.noassertion
        ),
        format: "codedon-library-report/1".to_string(),
        digest: String::new(),
        catalog_digest: root.digest().to_string(),
        generated_at: raw.generated_at.clone(),
        typst_version: TYPST_VERSION.to_string(),
        fonts: FONTS.iter().map(|font| (*font).to_string()).collect(),
        blocks,
    };
    // Replace the placeholder digest note now that every block exists: the model digest is the
    // hash of the model without its own digest, so it must be computed on a clone with a marker.
    let mut without_digest = model.clone();
    without_digest.digest = "-".to_string();
    let digest = crate::root::sha256_hex(without_digest.canonical_json().as_bytes());
    for block in &mut model.blocks {
        if let Block::Note { text } = block
            && text.contains("Report model digest -")
        {
            *text = text.replace(
                "Report model digest -",
                &format!("Report model digest {digest}"),
            );
        }
    }
    model.digest = digest;
    model
}

fn row2(key: &str, value: String) -> Vec<String> {
    vec![key.to_string(), value]
}

fn format_kinds(stats: &model::Stats, kind: &str) -> String {
    stats
        .by_kind
        .get(kind)
        .map(|bucket| bucket.files.to_string())
        .unwrap_or_else(|| "0".to_string())
}

fn one_line(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        flat
    } else {
        let mut clipped: String = flat.chars().take(max.saturating_sub(1)).collect();
        clipped.push('…');
        clipped
    }
}

#[cfg(test)]
pub(crate) fn build_test_model() -> ReportModel {
    ReportModel {
        title: "codedon library report".to_string(),
        subtitle: "test".to_string(),
        format: "codedon-library-report/1".to_string(),
        digest: "test".to_string(),
        catalog_digest: "catalog".to_string(),
        generated_at: "2026-11-28T09:58:53+00:00".to_string(),
        typst_version: TYPST_VERSION.to_string(),
        fonts: FONTS.iter().map(|font| (*font).to_string()).collect(),
        blocks: vec![
            Block::Heading {
                level: 1,
                text: "codedon library report".to_string(),
            },
            Block::Paragraph {
                text: "one paragraph with #markup and [brackets]".to_string(),
            },
            Block::Table {
                caption: "Catalog".to_string(),
                columns: vec!["Id".to_string(), "Kind".to_string()],
                rows: vec![vec!["craft-aaf".to_string(), "crate".to_string()]],
            },
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::{Block, FONTS, ReportModel, TYPST_VERSION};

    #[test]
    fn the_catalog_ids_are_read_from_the_table() {
        let model = ReportModel {
            title: "t".to_string(),
            subtitle: "s".to_string(),
            format: "f".to_string(),
            digest: "d".to_string(),
            catalog_digest: "c".to_string(),
            generated_at: "g".to_string(),
            typst_version: TYPST_VERSION.to_string(),
            fonts: FONTS.iter().map(|font| (*font).to_string()).collect(),
            blocks: vec![Block::Table {
                caption: "Catalog".to_string(),
                columns: vec!["Id".to_string()],
                rows: vec![vec!["craft-aaf".to_string()], vec!["craft-aep".to_string()]],
            }],
        };
        assert_eq!(model.catalog_ids(), vec!["craft-aaf", "craft-aep"]);
    }
}
