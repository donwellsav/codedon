//! # codedon-library
//!
//! Phase B1 of [`docs/PARITY.md`]: the library is a **consumer** of the old product's generated
//! data, never a layer in the core (architecture §1 rule 1, §3.5 W4). This crate:
//!
//! * opens a *configured library root* read-only, validates the generated catalog (version,
//!   counts, ids, paths, licence evidence, the claims table) and computes a `catalog_digest` over
//!   exactly the files it reads;
//! * serves typed models: entries, records, the exact old ranker and its facets, the format
//!   matrix, starter bundles, the claims ledger, attribution, reuse evidence and context packs;
//! * verifies payload hashes and licence evidence **only** as an explicit action (55.6 s cold for
//!   4,518 files / 76 MB on the measurement host);
//! * writes exactly two artifacts, both into a caller-chosen target: a licence-gated payload copy
//!   and a deterministic licence-bundle ZIP (never the library root);
//! * renders one typed [`report::ReportModel`] three ways: embedded Typst → PDF (feature `pdf`),
//!   self-contained HTML, and Markdown.
//!
//! It depends on **no** other workspace crate (the DAG gate has the rule). The engine is the only
//! crate that links it, behind the non-default `library` feature; route types live in
//! `codedon-api`, and no library type enters `codedon-model` (§15 R15).
//!
//! ## The boundary, in one sentence
//!
//! There is no import and no migration: the old generated files are the data contract, so the risk
//! "did we lose data migrating it?" cannot exist — the read parity gate replaces it.

#![forbid(missing_docs)]

pub mod catalog;
pub mod context_pack;
pub mod copy;
pub mod error;
pub mod evidence;
pub mod extras;
pub mod licence_bundle;
pub mod model;
pub mod paths;
pub mod rank;
pub mod records;
pub mod report;
pub mod root;
pub mod scaffold;
pub mod snippets;
pub mod spdx;
pub mod verify;

use std::path::Path;

pub use catalog::{Catalog, SearchRequest};
pub use error::LibraryError;
pub use evidence::Evidence;
pub use extras::{Extra, ExtraPage, ExtraRow, ExtraSummary};
pub use model::{LibraryPage, LibraryRecord};
pub use root::LibraryRoot;
pub use scaffold::{ScaffoldOptions, ScaffoldOutcome, VendOutcome, scaffold, vend};
pub use snippets::{Snippet, Snippets};
pub use verify::VerifyReport;

/// The most entry ids one explicit verification may name (a workflow route step's entry set).
///
/// The whole catalog is the default scope; a caller-named set exists so a workflow can verify the
/// entries it used. The cap keeps one route step's work bounded before the library layer is reached.
pub const MAX_VERIFY_ENTRIES: usize = 4_096;

/// One open library: the root, its validated catalog, and the lazy evidence model.
pub struct Library {
    root: LibraryRoot,
    catalog: Catalog,
    evidence: Evidence,
}

impl std::fmt::Debug for Library {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Library")
            .field("root", &self.root.path())
            .field("digest", &self.root.digest())
            .field("entries", &self.catalog.entries().len())
            .finish_non_exhaustive()
    }
}

impl Library {
    /// Open and validate a library root.
    ///
    /// The `rechecked` list is the claims the loader itself re-checks (counts, ids, paths, licence
    /// backing, records). Everything else in the ledger is displayed as *recorded*.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, LibraryError> {
        let root = LibraryRoot::open(path)?;
        let rechecked = rechecked_claims(&root);
        let catalog = Catalog::load(&root, rechecked)?;
        let evidence = Evidence::load(&root)?;
        Ok(Self {
            root,
            catalog,
            evidence,
        })
    }

    /// Open the root named by `CODEDON_LIBRARY_ROOT`, when set.
    pub fn from_env() -> Result<Option<Self>, LibraryError> {
        match LibraryRoot::from_env()? {
            Some(root) => {
                let rechecked = rechecked_claims(&root);
                let catalog = Catalog::load(&root, rechecked)?;
                let evidence = Evidence::load(&root)?;
                Ok(Some(Self {
                    root,
                    catalog,
                    evidence,
                }))
            }
            None => Ok(None),
        }
    }

    /// The library root.
    #[must_use]
    pub fn root(&self) -> &LibraryRoot {
        &self.root
    }

    /// The validated catalog.
    #[must_use]
    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    /// The reuse evidence.
    #[must_use]
    pub fn evidence(&self) -> &Evidence {
        &self.evidence
    }

    /// The catalog digest.
    #[must_use]
    pub fn catalog_digest(&self) -> &str {
        self.root.digest()
    }

    /// The status surface.
    #[must_use]
    pub fn status(&self) -> model::Status {
        let stats = &self.catalog.raw().stats;
        let licence = self.catalog.licence_summary().clone();
        model::Status {
            configured: true,
            root: Some(self.root.path().display().to_string()),
            catalog_digest: Some(self.root.digest().to_string()),
            generated_at: Some(self.catalog.raw().generated_at.clone()),
            entries: Some(model::StatusCounts {
                total: stats.scraps,
                crates: stats.by_kind.get("crate").map_or(0, |bucket| bucket.scraps),
                parts: stats.by_kind.get("part").map_or(0, |bucket| bucket.scraps),
                docs: stats.by_kind.get("doc").map_or(0, |bucket| bucket.scraps),
                files: stats.files,
                bytes: stats.bytes,
            }),
            licence: Some(licence),
            last_verified: None,
            report: Some(model::ReportStatus {
                pdf_available: cfg!(feature = "pdf"),
                digest: None,
                page_count: None,
                typst_version: cfg!(feature = "pdf").then(|| report::TYPST_VERSION.to_string()),
            }),
            detail: None,
        }
    }

    /// Search with the old ranker and facets.
    pub fn search(&self, request: &SearchRequest) -> Result<model::LibraryPage, LibraryError> {
        self.catalog.search(request)
    }

    /// One record.
    pub fn record(&self, id: &str) -> Result<model::LibraryRecord, LibraryError> {
        records::record(&self.root, &self.catalog, &self.evidence, id)
    }

    /// One context pack.
    pub fn context_pack(
        &self,
        id: &str,
        max_bytes: Option<&str>,
    ) -> Result<model::ContextPack, LibraryError> {
        context_pack::context_pack(&self.root, &self.catalog, &self.evidence, id, max_bytes)
    }

    /// The batch evidence read.
    pub fn evidence_batch(&self, ids: &[String]) -> Result<model::EvidenceBatch, LibraryError> {
        records::evidence_batch(&self.catalog, &self.evidence, ids)
    }

    /// The format matrix, filtered.
    #[must_use]
    pub fn formats(&self, query: &str) -> model::Formats {
        self.catalog.search_formats(query)
    }

    /// The seven old "extras" indexes (unavailable ones included with their reason).
    pub fn extras(&self) -> Result<Vec<extras::Extra>, LibraryError> {
        extras::list(&self.root)
    }

    /// One extras index by id.
    pub fn extra(&self, id: &str) -> Result<extras::Extra, LibraryError> {
        extras::get(&self.root, id)
    }

    /// The record's usage snippets (real call sites and doc examples; empty when none are recorded).
    pub fn snippets(&self, id: &str) -> Result<snippets::Snippets, LibraryError> {
        if !catalog::valid_scrap_id(id) {
            return Err(LibraryError::InvalidScrapId(id.to_string()));
        }
        if self.catalog.entry(id).is_none() {
            return Err(LibraryError::UnknownScrap(id.to_string()));
        }
        snippets::SnippetIndex::load(&self.root).map(|index| index.for_record(id))
    }

    /// The starter bundles.
    #[must_use]
    pub fn bundles(&self) -> &[model::Bundle] {
        self.catalog.bundles()
    }

    /// The claims ledger.
    #[must_use]
    pub fn claims(&self) -> &model::ClaimsLedger {
        self.catalog.claims()
    }

    /// The attribution surface.
    #[must_use]
    pub fn attribution(&self) -> model::Attribution {
        records::attribution(&self.root, &self.catalog)
    }

    /// One payload text file.
    pub fn payload_file(
        &self,
        id: &str,
        path: &str,
    ) -> Result<model::PayloadFileView, LibraryError> {
        let entry = self
            .catalog
            .entry(id)
            .ok_or_else(|| LibraryError::UnknownScrap(id.to_string()))?;
        self.root.read_payload_file(entry, path)
    }

    /// Re-hash the payload and licence evidence (explicit action; never an open-time check).
    pub fn verify(&self, progress: impl FnMut(usize, usize)) -> VerifyReport {
        let started = std::time::Instant::now();
        let report = self.root.verify(self.catalog.entries(), progress);
        report.finish(now_rfc3339(), started.elapsed().as_millis() as u64)
    }

    /// Re-hash a **subset** of the catalog (a workflow `library.verify` route step names an entry
    /// set). An empty `ids` means the whole catalog, the same scope [`Self::verify`] has.
    ///
    /// Unknown ids are a typed refusal, never silently dropped: a verification that covered fewer
    /// entries than the caller asked for would be a fake pass. The report's `entries`,
    /// `catalog_digest` and `problems` are the same shape the full run produces.
    pub fn verify_entries(
        &self,
        ids: &[String],
        progress: impl FnMut(usize, usize),
    ) -> Result<VerifyReport, LibraryError> {
        if ids.len() > MAX_VERIFY_ENTRIES {
            return Err(LibraryError::TooManyIds {
                requested: ids.len(),
                max: MAX_VERIFY_ENTRIES,
            });
        }
        let started = std::time::Instant::now();
        let selected: Vec<model::Entry> = if ids.is_empty() {
            self.catalog.entries().to_vec()
        } else {
            let mut seen = std::collections::BTreeSet::new();
            let mut selected = Vec::with_capacity(ids.len());
            for id in ids {
                if !seen.insert(id.as_str()) {
                    // A repeated id is verified once; the entry set is a set.
                    continue;
                }
                let entry = self
                    .catalog
                    .entry(id)
                    .ok_or_else(|| LibraryError::UnknownScrap(id.to_string()))?;
                selected.push(entry.clone());
            }
            selected
        };
        let report = self.root.verify(&selected, progress);
        Ok(report.finish(now_rfc3339(), started.elapsed().as_millis() as u64))
    }

    /// The payload copy (licence-gated).
    pub fn copy(&self, id: &str, target: &Path) -> Result<copy::CopyOutcome, LibraryError> {
        copy::copy_entry(&self.root, &self.catalog, id, target)
    }

    /// The licence bundle ZIP (licence-gated).
    pub fn licence_bundle(
        &self,
        ids: &[String],
        target: &Path,
    ) -> Result<licence_bundle::LicenceBundleOutcome, LibraryError> {
        licence_bundle::licence_bundle(&self.root, &self.catalog, ids, target)
    }

    /// Build the typed report model.
    #[must_use]
    pub fn report_model(&self) -> report::ReportModel {
        report::build(&self.root, &self.catalog)
    }

    /// Render the report three ways (PDF only with feature `pdf`).
    pub fn render_report(&self) -> Result<ReportArtifacts, LibraryError> {
        let model = self.report_model();
        render_model(&model)
    }

    /// Re-check the catalog digest (drift is reported, never hidden).
    pub fn check_drift(&self) -> Result<(), LibraryError> {
        self.root.check_drift()
    }
}

/// One report rendering (the artifact set).
pub struct ReportArtifacts {
    /// The typed model the artifacts were rendered from.
    pub model: report::ReportModel,
    /// The Typst source.
    pub typst_source: String,
    /// The HTML document.
    pub html: String,
    /// The Markdown document.
    pub markdown: String,
    /// The PDF and its page count, when the `pdf` feature is compiled in.
    #[cfg(feature = "pdf")]
    pub pdf: Option<Vec<u8>>,
    /// The PDF page count, when rendered.
    pub page_count: Option<u32>,
    /// Why the PDF is unavailable, when it is.
    pub pdf_unavailable: Option<String>,
}

/// Render one model to all artifact forms.
pub fn render_model(model: &report::ReportModel) -> Result<ReportArtifacts, LibraryError> {
    let typst_source = {
        #[cfg(feature = "pdf")]
        {
            report::typst_pdf::typst_source(model)
        }
        #[cfg(not(feature = "pdf"))]
        {
            render_typst_source_without_engine(model)
        }
    };
    let html = report::html::render(model);
    let markdown = report::markdown::render(model);
    #[cfg(feature = "pdf")]
    {
        let epoch = report_epoch(model)?;
        let rendered =
            report::typst_pdf::render(model, epoch).map_err(LibraryError::ReportFailed)?;
        Ok(ReportArtifacts {
            model: model.clone(),
            typst_source,
            html,
            markdown,
            pdf: Some(rendered.bytes),
            page_count: Some(rendered.page_count),
            pdf_unavailable: None,
        })
    }
    #[cfg(not(feature = "pdf"))]
    {
        Ok(ReportArtifacts {
            model: model.clone(),
            typst_source,
            html,
            markdown,
            page_count: None,
            pdf_unavailable: Some(
                "PDF rendering is not compiled into this build (feature `pdf`)".to_string(),
            ),
        })
    }
}

/// The pinned report timestamp: `SOURCE_DATE_EPOCH` in CI, else the catalog's `generated_at`.
#[cfg(feature = "pdf")]
fn report_epoch(model: &report::ReportModel) -> Result<i64, LibraryError> {
    if let Ok(raw) = std::env::var("SOURCE_DATE_EPOCH")
        && let Ok(seconds) = raw.trim().parse::<i64>()
    {
        return Ok(seconds);
    }
    report::typst_pdf::epoch_from_rfc3339(&model.generated_at).map_err(LibraryError::ReportFailed)
}

#[cfg(not(feature = "pdf"))]
fn render_typst_source_without_engine(model: &report::ReportModel) -> String {
    // The source is still useful without the engine (audit, diffing). It mirrors the shape the
    // feature-gated renderer emits for the same blocks without Typst-specific setup.
    let mut out = String::from("// Typst source is only compiled with the `pdf` feature.\n");
    for block in &model.blocks {
        match block {
            report::Block::Heading { level, text } => {
                out.push_str(&format!(
                    "{} {text}\n\n",
                    "=".repeat((*level as usize).min(6))
                ));
            }
            report::Block::Paragraph { text } | report::Block::Note { text } => {
                out.push_str(&format!("{text}\n\n"))
            }
            report::Block::Bullets { items } => {
                for item in items {
                    out.push_str(&format!("- {item}\n"));
                }
                out.push('\n');
            }
            report::Block::Table { columns, rows, .. } => {
                out.push_str(&format!(
                    "// table: {} cols, {} rows\n\n",
                    columns.len(),
                    rows.len()
                ));
            }
        }
    }
    out
}

fn rechecked_claims(root: &LibraryRoot) -> Vec<String> {
    let mut rechecked = Vec::new();
    if root.file("catalog/catalog.json").is_some() {
        rechecked.extend(
            [
                "counts",
                "hashes",
                "licences",
                "licence-evidence",
                "repos",
                "formats",
                "bundles",
            ]
            .iter()
            .map(|claim| (*claim).to_string()),
        );
    }
    rechecked
}

fn now_rfc3339() -> String {
    // Millisecond UTC without a time crate: the system clock is projected through the same civil
    // conversion the report uses, then formatted. Clock use is confined to this one explicit
    // action (verify); the catalog and report models never read the clock.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let epoch = i64::try_from(now.as_millis() / 1000).unwrap_or(0);
    let (year, month, day, hour, minute, second) = civil_from_epoch(epoch);
    format!(
        "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{:03}Z",
        now.subsec_millis()
    )
}

/// Civil date/time from epoch seconds (UTC), shared by the verify stamp and the report.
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
