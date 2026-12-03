//! The scrapbook report: one typed document rendered as Markdown **and** PDF.
//!
//! The PDF renderer is the existing phase B8.7/B1b path ([`crate::scrapbook_report`]): the same
//! `pdf-writer` base-14 document, no browser, no child process, no embedded font, deterministic
//! bytes. This module only projects a [`Catalog`] onto that document, so the Markdown `REPORT.md`
//! and the on-demand `REPORT.pdf` cannot drift: both walk the same fields.
//!
//! What the report contains: provenance and the licence gate's result, the candidate table
//! (kind, size, lines, tests, licence, extraction decision, build status), the documentation and
//! CI inventory counts, and the honest limits.

use crate::scrapbook_report::{MAX_REPORT_ENTRIES, ReportEntry, ScrapbookReport};

use super::extract::Catalog;
use super::licence::Policy;

/// One scrapbook's report document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReposcrapReport {
    /// The underlying typed document both renderers consume.
    pub document: ScrapbookReport,
}

impl ReposcrapReport {
    /// Project one catalogue.
    #[must_use]
    pub fn from_catalog(catalog: &Catalog) -> Self {
        let mut summary: Vec<(String, String)> = Vec::new();
        summary.push(("source".to_string(), catalog.url.clone()));
        summary.push(("commit".to_string(), catalog.commit.clone()));
        summary.push(("branch".to_string(), catalog.branch.clone()));
        summary.push(("scanned".to_string(), catalog.scanned_at.clone()));
        summary.push(("extracted".to_string(), catalog.extracted_at.clone()));
        summary.push(("policy".to_string(), catalog.policy.clone()));
        summary.push((
            "licence".to_string(),
            catalog
                .root_licence()
                .unwrap_or_else(|| "none detected".to_string()),
        ));
        summary.push((
            "payload budget".to_string(),
            format!("{} bytes", catalog.max_bytes),
        ));
        summary.push((
            "candidates".to_string(),
            format!(
                "{} ({} index-only)",
                catalog.totals.candidates, catalog.totals.index_only
            ),
        ));
        summary.push((
            "payload".to_string(),
            format!(
                "{} files · {} bytes",
                catalog.totals.files, catalog.totals.payload_bytes
            ),
        ));
        summary.push((
            "checks".to_string(),
            format!(
                "{} pass · {} fail · {} unverified",
                catalog.checks.pass, catalog.checks.fail, catalog.checks.unverified
            ),
        ));
        summary.push((
            "documentation".to_string(),
            format!(
                "{} docs ({} reference) · {} CI files",
                catalog.docs.len(),
                catalog.docs.iter().filter(|doc| doc.reference).count(),
                catalog.ci.len()
            ),
        ));
        summary.push(("limits".to_string(), limits(catalog).to_string()));

        let total = catalog.candidates.len();
        let entries: Vec<ReportEntry> = catalog
            .candidates
            .iter()
            .take(MAX_REPORT_ENTRIES)
            .map(|candidate| ReportEntry {
                path: if candidate.dir.is_empty() {
                    candidate.id.clone()
                } else {
                    format!("{} ({})", candidate.id, candidate.dir)
                },
                bytes: candidate.bytes,
                sha256: candidate.hash.clone().unwrap_or_else(|| "-".to_string()),
                language: Some(format!(
                    "{} · {} lines · {} tests",
                    candidate.language, candidate.lines, candidate.tests
                )),
                licence: Some(format!(
                    "{} · {}{} · {}",
                    candidate.licence.spdx.as_deref().unwrap_or("none"),
                    if candidate.index_only {
                        "index-only"
                    } else {
                        "copied"
                    },
                    catalog
                        .risk_for(candidate)
                        .map(|risk| format!(" · risk {risk}"))
                        .unwrap_or_default(),
                    candidate.build.status
                )),
            })
            .collect();
        Self {
            document: ScrapbookReport {
                title: format!("Reposcrap: {}", catalog.name),
                subtitle: format!(
                    "A licence-gated, hash-pinned scrapbook of {} ({}) produced by codedon's native \
                     repository scraper.",
                    catalog.url, catalog.commit
                ),
                generated_at: catalog.extracted_at.clone(),
                summary,
                note: catalog.note.clone(),
                entries,
                total_entries: total,
            },
        }
    }

    /// The Markdown artifact (`REPORT.md`).
    #[must_use]
    pub fn markdown(&self) -> String {
        self.document.markdown()
    }

    /// The PDF artifact (deterministic bytes, no embedded font).
    #[must_use]
    pub fn pdf(&self) -> Vec<u8> {
        self.document.pdf()
    }
}

/// The honest limits sentence, which changes with the policy and the caps.
fn limits(catalog: &Catalog) -> &'static str {
    match Policy::parse(&catalog.policy) {
        Some(Policy::All) => {
            "Heuristic licence detection, not legal advice: policy \"all\" copied material the \
             permissive gate would refuse (see ATTRIBUTION.md). Detection is static; generated and \
             vendored trees are only excluded by directory name. Build status is evidence, never a \
             claim."
        }
        _ => {
            "Heuristic licence detection, not legal advice. Detection is static; generated and \
             vendored trees are only excluded by directory name. Build status is evidence, never a \
             claim; index-only candidates were not copied."
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ReposcrapReport;
    use crate::reposcrap::detect::{BuildRecord, Candidate};
    use crate::reposcrap::extract::{Catalog, CatalogTotals, CheckSummary};
    use crate::reposcrap::licence::Licence;

    fn catalog() -> Catalog {
        Catalog {
            format: codedon_api::REPOSCRAP_CATALOG_FORMAT.to_string(),
            name: "demo".to_string(),
            url: "https://example.test/demo".to_string(),
            commit: "abc123".to_string(),
            branch: "main".to_string(),
            scanned_at: "2026-01-02T03:04:05.000Z".to_string(),
            extracted_at: "2026-01-02T03:05:06.000Z".to_string(),
            policy: "permissive".to_string(),
            max_bytes: 1024,
            checks: CheckSummary::default(),
            totals: CatalogTotals {
                candidates: 1,
                files: 1,
                payload_bytes: 3,
                bytes: 3,
                index_only: 0,
            },
            candidates: vec![Candidate {
                kind: "crate".to_string(),
                language: "rust".to_string(),
                id: "crate-a".to_string(),
                title: "a".to_string(),
                summary: "a crate".to_string(),
                dir: String::new(),
                entry: None,
                entry_points: Vec::new(),
                deps: Vec::new(),
                internal_deps: Vec::new(),
                closure: Vec::new(),
                payload: Vec::new(),
                files: 1,
                bytes: 3,
                lines: 1,
                tests: 0,
                licence: Licence {
                    spdx: Some("MIT".to_string()),
                    components: vec!["MIT".to_string()],
                    status: "detected".to_string(),
                    source: Some("LICENSE".to_string()),
                },
                index_only: false,
                extraction_reason: None,
                payload_path: Some("scraps/crate-a/payload".to_string()),
                hash: Some("11".repeat(32)),
                build: BuildRecord::default(),
            }],
            docs: Vec::new(),
            ci: Vec::new(),
            licences: Vec::new(),
            note: None,
            truncated: false,
        }
    }

    #[test]
    fn report_markdown_and_pdf_are_produced_from_one_document() {
        let report = ReposcrapReport::from_catalog(&catalog());
        let markdown = report.markdown();
        assert!(markdown.contains("# Reposcrap: demo"));
        assert!(markdown.contains("crate-a"));
        assert!(markdown.contains("MIT"));
        let first = report.pdf();
        let second = report.pdf();
        assert_eq!(first, second);
        assert!(first.starts_with(b"%PDF-"));
        assert!(first.len() > 500);
    }
}
