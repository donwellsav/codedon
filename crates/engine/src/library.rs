//! The engine's library runtime: one open library, the verify cache, the report cache, and the
//! typed mapping from `codedon-library`'s model to the `/v1/library` wire types.
//!
//! Boundary rules (architecture §1 rule 1, §3.5 W4; research §3.3):
//!
//! * the library root comes from `CODEDON_LIBRARY_ROOT` (a shipped build never guesses one);
//! * nothing here writes the library root; the two write routes write into a registered workspace;
//! * verification is an explicit, bounded action with its own in-flight guard and cache;
//! * every wire type lives in `codedon-api` — this module is the mapping, and no library type
//!   reaches `codedon-model`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use codedon_api::{
    LibraryAttributionResponse, LibraryAttributionRow, LibraryBuildInfo, LibraryBundlePickView,
    LibraryBundleView, LibraryBundlesResponse, LibraryClaimView, LibraryClaimsResponse,
    LibraryClosureMember, LibraryContextResponse, LibraryCopiedFile, LibraryCopyResponse,
    LibraryCounts, LibraryEntryCounts, LibraryEntryRow, LibraryEvidencePick,
    LibraryEvidenceResponse, LibraryEvidenceSummary, LibraryExtraResponse, LibraryExtraRow,
    LibraryExtraView, LibraryExtrasResponse, LibraryFacet, LibraryFacets, LibraryFileResponse,
    LibraryFormatRow, LibraryFormatsCounts, LibraryFormatsResponse, LibraryFriction,
    LibraryLicenceBundleResponse, LibraryLicenceCount, LibraryLicenceDecision,
    LibraryLicenceSummary, LibraryLicenseEvidence, LibraryLicenseFile, LibraryLimitation,
    LibraryLimitations, LibraryNoAssertionRow, LibraryPayloadSummary, LibraryPublicEntry,
    LibraryRecordResponse, LibraryReportResponse, LibraryReportStatus, LibraryRisk,
    LibrarySearchResponse, LibrarySnippetView, LibrarySource, LibraryStatusResponse,
    LibraryVerifyResponse, LibraryVerifySummary,
};
use codedon_library::model;
use codedon_library::report::ReportModel;
use codedon_library::{Library, LibraryError, ReportArtifacts, SearchRequest};

/// The environment variable that points the engine at a library root.
pub const ROOT_ENV: &str = "CODEDON_LIBRARY_ROOT";

/// Why a library operation is unavailable to this runtime.
#[derive(Debug, Clone)]
pub enum Unavailable {
    /// No root is configured.
    NotConfigured,
    /// The root was configured but could not be opened/read.
    Failed {
        /// The closed error code.
        code: &'static str,
        /// The human-readable reason.
        message: String,
        /// Extra details (digest pairs, paths).
        details: Vec<(&'static str, String)>,
    },
}

impl Unavailable {
    /// The reason for a status response's `detail`.
    #[must_use]
    pub fn detail(&self) -> String {
        match self {
            Self::NotConfigured => {
                "no library root is configured; set CODEDON_LIBRARY_ROOT to a scraplibrary data \
                 root (the library is read in place and never migrated)"
                    .to_string()
            }
            Self::Failed { message, .. } => message.clone(),
        }
    }
}

/// The report artifact cache (all three renderings of one model).
pub struct CachedReport {
    /// The typed model.
    pub model: ReportModel,
    /// The PDF bytes (present when the `pdf` feature is compiled in).
    pub pdf: Option<Vec<u8>>,
    /// The page count.
    pub page_count: Option<u32>,
    /// The HTML document.
    pub html: String,
    /// The Markdown document.
    pub markdown: String,
    /// The Typst source.
    pub typst_source: String,
}

/// The engine's one library consumer.
pub struct LibraryRuntime {
    root: Option<String>,
    opened: Option<Arc<Library>>,
    failure: Option<Unavailable>,
    verify_cache: Mutex<Option<codedon_library::VerifyReport>>,
    verifying: AtomicBool,
    report_cache: Mutex<Option<Arc<CachedReport>>>,
}

impl std::fmt::Debug for LibraryRuntime {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LibraryRuntime")
            .field("root", &self.root)
            .field("opened", &self.opened.is_some())
            .field("failure", &self.failure)
            .finish_non_exhaustive()
    }
}

impl LibraryRuntime {
    /// Open the library named by `CODEDON_LIBRARY_ROOT` (never a guessed default).
    #[must_use]
    pub fn from_env() -> Self {
        let root = std::env::var(ROOT_ENV)
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        let Some(root) = root else {
            return Self::unconfigured();
        };
        let started = Instant::now();
        match Library::open(&root) {
            Ok(library) => {
                tracing::info!(
                    root = %root,
                    digest = %library.catalog_digest(),
                    entries = library.catalog().entries().len(),
                    open_ms = started.elapsed().as_millis() as u64,
                    "library.opened"
                );
                Self {
                    root: Some(root),
                    opened: Some(Arc::new(library)),
                    failure: None,
                    verify_cache: Mutex::new(None),
                    verifying: AtomicBool::new(false),
                    report_cache: Mutex::new(None),
                }
            }
            Err(error) => {
                tracing::warn!(root = %root, code = error.code(), error = %error, "library.open_failed");
                Self {
                    root: Some(root),
                    opened: None,
                    failure: Some(unavailable(&error)),
                    verify_cache: Mutex::new(None),
                    verifying: AtomicBool::new(false),
                    report_cache: Mutex::new(None),
                }
            }
        }
    }

    /// A runtime with no library (unit tests and core-only builds).
    #[must_use]
    pub fn unconfigured() -> Self {
        Self {
            root: None,
            opened: None,
            failure: None,
            verify_cache: Mutex::new(None),
            verifying: AtomicBool::new(false),
            report_cache: Mutex::new(None),
        }
    }

    /// The configured root path (`CODEDON_LIBRARY_ROOT`), when one was set.
    #[must_use]
    pub fn root(&self) -> Option<&str> {
        self.root.as_deref()
    }

    /// The open library, or why it is unavailable.
    pub fn library(&self) -> Result<Arc<Library>, Unavailable> {
        match (&self.opened, &self.failure) {
            (Some(library), _) => Ok(Arc::clone(library)),
            (None, Some(failure)) => Err(failure.clone()),
            (None, None) => Err(Unavailable::NotConfigured),
        }
    }

    /// The status row. A changed catalog digest is reported in `detail`, never hidden.
    #[must_use]
    pub fn status(&self) -> LibraryStatusResponse {
        let Ok(library) = self.library() else {
            let failure = self.failure.clone();
            return LibraryStatusResponse {
                configured: self.root.is_some(),
                root: self.root.clone(),
                catalog_digest: None,
                generated_at: None,
                entries: None,
                licence: None,
                last_verified: self.cached_verify(),
                report: Some(LibraryReportStatus {
                    pdf_available: cfg!(feature = "library"),
                    digest: None,
                    page_count: None,
                    typst_version: None,
                }),
                detail: Some(
                    failure
                        .map(|failure| failure.detail())
                        .unwrap_or_else(|| Unavailable::NotConfigured.detail()),
                ),
            };
        };
        let mut status = library.status();
        let mut detail = status.detail.take();
        if let Err(error) = library.check_drift() {
            detail = Some(format!(
                "{} (library_drifted: the loaded model keeps the last good snapshot)",
                error
            ));
        }
        let report = self.cached_report_status();
        LibraryStatusResponse {
            configured: true,
            root: status.root.take(),
            catalog_digest: status.catalog_digest.take(),
            generated_at: status.generated_at.take(),
            entries: status.entries.map(|entries| LibraryEntryCounts {
                total: entries.total,
                crates: entries.crates,
                parts: entries.parts,
                docs: entries.docs,
                files: entries.files,
                bytes: entries.bytes,
            }),
            licence: status.licence.map(|licence| LibraryLicenceSummary {
                backed: licence.backed,
                noassertion: licence.noassertion,
                distinct: licence.distinct,
                top: licence
                    .top
                    .into_iter()
                    .map(|count| LibraryLicenceCount {
                        license: count.license,
                        count: count.count,
                    })
                    .collect(),
            }),
            last_verified: self.cached_verify(),
            report: Some(report),
            detail,
        }
    }

    fn cached_verify(&self) -> Option<LibraryVerifySummary> {
        self.verify_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(|report| LibraryVerifySummary {
                at: report.at.clone(),
                ok: report.ok,
                files: report.files,
                problems: report.problems.len() as u64,
                licence_files: report.licence_files,
                catalog_digest: report.catalog_digest.clone(),
                duration_ms: report.duration_ms,
            })
    }

    fn cached_report_status(&self) -> LibraryReportStatus {
        let cached = self
            .report_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        match cached {
            Some(report) => LibraryReportStatus {
                pdf_available: report.pdf.is_some(),
                digest: Some(report.model.digest.clone()),
                page_count: report.page_count,
                typst_version: Some(report.model.typst_version.clone()),
            },
            None => LibraryReportStatus {
                pdf_available: cfg!(feature = "library"),
                digest: None,
                page_count: None,
                typst_version: Some(codedon_library::report::TYPST_VERSION.to_string()),
            },
        }
    }

    /// Re-hash the payload and licence evidence. One run at a time; the result is cached by digest.
    pub fn verify(&self) -> Result<codedon_library::VerifyReport, Unavailable> {
        self.verify_entries(&[])
    }

    /// Re-hash a named entry set (empty = the whole catalog). One run at a time; the result is
    /// cached the same way the full verification is.
    ///
    /// The workflow `library.verify` route step calls this through a blocking task: it is the same
    /// B1 action the `POST /v1/library/verify` route runs, scoped to the entries the run names.
    pub fn verify_entries(
        &self,
        ids: &[String],
    ) -> Result<codedon_library::VerifyReport, Unavailable> {
        let library = self.library()?;
        if self.verifying.swap(true, Ordering::SeqCst) {
            return Err(Unavailable::Failed {
                code: "verify_in_progress",
                message: "a verification run is already in progress".to_string(),
                details: Vec::new(),
            });
        }
        let started = Instant::now();
        let outcome = library.verify_entries(ids, |_done, _total| {});
        self.verifying.store(false, Ordering::SeqCst);
        let report = outcome.map_err(|error| unavailable(&error))?;
        tracing::info!(
            ok = report.ok,
            files = report.files,
            entries = report.entries,
            problems = report.problems.len(),
            duration_ms = started.elapsed().as_millis() as u64,
            "library.verify"
        );
        *self
            .verify_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(report.clone());
        // A verify changes nothing in the model; the report cache is still valid, but the cached
        // status row must observe the new verification.
        Ok(report)
    }

    /// Render (or reuse) the report artifacts for the current catalog digest.
    pub fn report(&self) -> Result<Arc<CachedReport>, Unavailable> {
        let library = self.library()?;
        let cached = self
            .report_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(cached) = cached {
            return Ok(cached);
        }
        let started = Instant::now();
        let artifacts: ReportArtifacts = library
            .render_report()
            .map_err(|error| unavailable(&error))?;
        #[cfg(feature = "library")]
        let pdf = artifacts.pdf.clone();
        #[cfg(not(feature = "library"))]
        let pdf = None;
        let cached = Arc::new(CachedReport {
            model: artifacts.model,
            pdf,
            page_count: artifacts.page_count,
            html: artifacts.html,
            markdown: artifacts.markdown,
            typst_source: artifacts.typst_source,
        });
        tracing::info!(
            digest = %cached.model.digest,
            page_count = cached.page_count.unwrap_or(0),
            bytes = cached
                .pdf
                .as_ref()
                .map_or(0, Vec::len),
            render_ms = started.elapsed().as_millis() as u64,
            "library.report"
        );
        *self
            .report_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&cached));
        Ok(cached)
    }
}

/// Map a library failure to the runtime's unavailable shape.
#[must_use]
pub fn unavailable(error: &LibraryError) -> Unavailable {
    Unavailable::Failed {
        code: error.code(),
        message: error.to_string(),
        details: error.details(),
    }
}

// ── wire mapping ──────────────────────────────────────────────────────────────────────────

/// Map a search page.
#[must_use]
pub fn search_response(page: model::LibraryPage) -> LibrarySearchResponse {
    LibrarySearchResponse {
        query: page.query,
        total: page.total as u64,
        returned: page.returned as u64,
        offset: page.offset as u64,
        limit: page.limit as u64,
        has_more: page.has_more,
        sort: page.sort,
        counts: LibraryCounts {
            kind: page.counts.kind,
            category: page.counts.category,
            build: page.counts.build,
        },
        facets: LibraryFacets {
            kinds: facets(page.facets.kinds),
            categories: facets(page.facets.categories),
            builds: facets(page.facets.builds),
        },
        entries: page.entries.into_iter().map(entry_row).collect(),
    }
}

fn facets(values: Vec<model::Facet>) -> Vec<LibraryFacet> {
    values
        .into_iter()
        .map(|facet| LibraryFacet {
            value: facet.value,
            count: facet.count,
        })
        .collect()
}

fn entry_row(row: model::SearchRow) -> LibraryEntryRow {
    LibraryEntryRow {
        id: row.id,
        kind: row.kind,
        category: row.category,
        title: row.title,
        summary: row.summary,
        tags: row.tags,
        highlight: row.highlight,
        language: row.language,
        license: row.license,
        build: row.build,
        build_checked_at: row.build_checked_at,
        closure_size: row.closure_size as u64,
        file_count: row.file_count,
        lines: row.lines,
        score: row.score,
        matched: row.matched,
    }
}

/// Map a record.
#[must_use]
pub fn record_response(record: model::LibraryRecord) -> LibraryRecordResponse {
    LibraryRecordResponse {
        entry: public_entry(record.entry),
        scrap_md: record.scrap_md,
        scrap_md_available: record.scrap_md_available,
        scrap_md_truncated: record.scrap_md_truncated,
        closure: record
            .closure
            .into_iter()
            .map(|member| LibraryClosureMember {
                package: member.package,
                id: member.id,
                title: member.title,
                kind: member.kind,
                build: member.build,
                resolved: member.resolved,
            })
            .collect(),
        license: record.license,
        license_note: record.license_note,
        license_evidence: None,
        build: build_info(record.build),
        source: source(record.source),
        source_url: record.source_url,
        risk: record.risk.map(risk),
        limitations: limitations(record.limitations),
        frictions: record.frictions.into_iter().map(friction).collect(),
        payload: payload(record.payload),
        snippets: Vec::new(),
        snippet_total: 0,
        snippets_truncated: false,
    }
}

/// Map one record with its licence evidence and its real usage snippets (the read route includes
/// both for the inspector; the snippet block is the generated `usage.json`/`examples.json` data).
#[must_use]
pub fn record_response_with_evidence(
    record: model::LibraryRecord,
    entry: Option<&model::Entry>,
    snippets: codedon_library::Snippets,
) -> LibraryRecordResponse {
    let mut response = record_response(record);
    response.snippets = snippets
        .items
        .into_iter()
        .map(|snippet| LibrarySnippetView {
            kind: snippet.kind.to_string(),
            app: snippet.app,
            file: snippet.file,
            line: snippet.line,
            text: snippet.text,
            origin: snippet.origin,
        })
        .collect();
    response.snippet_total = snippets.total;
    response.snippets_truncated = snippets.truncated;
    if let Some(entry) = entry {
        response.license_evidence =
            entry
                .license_evidence
                .as_ref()
                .map(|evidence| LibraryLicenseEvidence {
                    scope: evidence.scope.clone(),
                    files: evidence
                        .files
                        .iter()
                        .map(|file| LibraryLicenseFile {
                            path: file.path.clone(),
                            sha256: file.sha256.clone(),
                            spdx: file.spdx.clone(),
                        })
                        .collect(),
                    payload_licence_files: evidence.payload_licence_files.clone(),
                    reason: evidence.reason.clone(),
                });
    }
    response
}

fn public_entry(entry: model::PublicEntry) -> LibraryPublicEntry {
    LibraryPublicEntry {
        id: entry.id,
        kind: entry.kind,
        package: entry.package,
        dir: entry.dir,
        category: entry.category,
        title: entry.title,
        summary: entry.summary,
        tags: entry.tags,
        highlight: entry.highlight,
        language: entry.language,
        entry_file: entry.entry_file,
        closure: entry.closure,
        deps: entry.deps,
        license: entry.license,
        source: source(entry.source),
        notes: entry.notes,
        lines: entry.lines,
        tests: entry.tests,
        file_count: entry.file_count,
        bytes: entry.bytes,
        scrap_path: entry.scrap_path,
        build: build_info(entry.build),
    }
}

fn build_info(info: model::BuildInfo) -> LibraryBuildInfo {
    LibraryBuildInfo {
        status: info.status,
        checked_at: info.checked_at,
        rc: info.rc,
    }
}

fn source(source: model::Source) -> LibrarySource {
    LibrarySource {
        repo: source.repo,
        commit: source.commit,
        paths: source.paths,
        url: source.url,
    }
}

fn risk(risk: model::Risk) -> LibraryRisk {
    LibraryRisk {
        score: risk.score,
        band: risk.band,
        unsafe_blocks: risk.unsafe_blocks,
        panic_family: risk.panic_family,
        lines: risk.lines,
        panic_per_kloc: risk.panic_per_kloc,
        doc_coverage: risk.doc_coverage,
        tests: risk.tests,
    }
}

fn limitations(limitations: model::Limitations) -> LibraryLimitations {
    LibraryLimitations {
        format: limitations.format,
        total: limitations.total,
        items: limitations
            .items
            .into_iter()
            .map(|item| LibraryLimitation {
                kind: item.kind,
                text: item.text,
                file: item.file,
                line: item.line,
            })
            .collect(),
    }
}

fn friction(friction: model::Friction) -> LibraryFriction {
    LibraryFriction {
        area: friction.area,
        symptom: friction.symptom,
        found_during: friction.found_during,
        note: friction.note,
    }
}

fn payload(payload: model::PayloadSummary) -> LibraryPayloadSummary {
    LibraryPayloadSummary {
        hash: payload.hash,
        files: payload.files as u64,
        bytes: payload.bytes,
        example_file: payload.example_file,
        test_file: payload.test_file,
    }
}

/// Map a payload file.
#[must_use]
pub fn file_response(file: model::PayloadFileView) -> LibraryFileResponse {
    LibraryFileResponse {
        path: file.path,
        language: file.language,
        line_count: file.line_count as u64,
        sha256: file.sha256,
        content: file.content,
        lines: file.lines,
        root: file.root,
    }
}

/// Map a context pack.
#[must_use]
pub fn context_response(pack: model::ContextPack) -> LibraryContextResponse {
    LibraryContextResponse {
        id: pack.id,
        markdown: pack.markdown,
        bytes: pack.bytes as u64,
        max_bytes: pack.max_bytes,
        trimmed: pack.trimmed,
        truncated: pack.truncated,
    }
}

/// Map an evidence batch.
#[must_use]
pub fn evidence_response(batch: model::EvidenceBatch) -> LibraryEvidenceResponse {
    LibraryEvidenceResponse {
        summary: LibraryEvidenceSummary {
            picks: batch.summary.picks as u64,
            with_limitations: batch.summary.with_limitations as u64,
            high_risk: batch.summary.high_risk as u64,
        },
        picks: batch
            .picks
            .into_iter()
            .map(|pick| LibraryEvidencePick {
                id: pick.id,
                risk_band: pick.risk_band,
                risk_score: pick.risk_score,
                limitation_total: pick.limitation_total,
            })
            .collect(),
        unknown: batch.unknown,
    }
}

/// Map the bundles.
#[must_use]
pub fn bundles_response(bundles: &[model::Bundle]) -> LibraryBundlesResponse {
    LibraryBundlesResponse {
        bundles: bundles
            .iter()
            .map(|bundle| LibraryBundleView {
                id: bundle.id.clone(),
                title: bundle.title.clone(),
                description: bundle.description.clone(),
                notes: bundle.notes.clone(),
                picks: bundle
                    .picks
                    .iter()
                    .map(|pick| LibraryBundlePickView {
                        id: pick.id.clone(),
                        resolved: pick.resolved,
                        title: pick.title.clone(),
                        kind: pick.kind.clone(),
                        license: pick.license.clone(),
                    })
                    .collect(),
                pick_count: bundle.pick_count as u64,
                known_pick_count: bundle.known_pick_count as u64,
            })
            .collect(),
        total: bundles.len() as u64,
    }
}

/// Map the format matrix.
#[must_use]
pub fn formats_response(formats: model::Formats) -> LibraryFormatsResponse {
    LibraryFormatsResponse {
        query: formats.query,
        total: formats.total as u64,
        rows: formats
            .rows
            .into_iter()
            .map(|row| LibraryFormatRow {
                crate_name: row.crate_name,
                group: row.group,
                formats: row.formats,
                access: row.access,
                apps: row.apps,
                lines: row.lines,
                build: row.build,
            })
            .collect(),
        groups: formats.groups,
        counts: LibraryFormatsCounts {
            access: formats.counts.access,
            build: formats.counts.build,
            group: formats.counts.group,
        },
    }
}

/// Map the claims ledger.
#[must_use]
pub fn claims_response(claims: &model::ClaimsLedger) -> LibraryClaimsResponse {
    LibraryClaimsResponse {
        generated_at: claims.generated_at.clone(),
        claims: claims
            .claims
            .iter()
            .map(|claim| LibraryClaimView {
                id: claim.id.clone(),
                claim: claim.claim.clone(),
                status: claim.status.clone(),
                evidence: claim.evidence.clone(),
            })
            .collect(),
        rechecked: claims.rechecked.clone(),
    }
}

/// Map the attribution surface.
#[must_use]
pub fn attribution_response(attribution: model::Attribution) -> LibraryAttributionResponse {
    LibraryAttributionResponse {
        repositories: attribution
            .repositories
            .into_iter()
            .map(|row| LibraryAttributionRow {
                repo: row.repo,
                commit: row.commit,
                scraps: row.scraps,
                licenses: row.licenses,
            })
            .collect(),
        noassertion: attribution
            .noassertion
            .into_iter()
            .map(|row| LibraryNoAssertionRow {
                id: row.id,
                repo: row.repo,
                note: row.note,
            })
            .collect(),
        licence_files: attribution.licence_files,
    }
}

/// Map the report metadata.
#[must_use]
pub fn report_response(report: &CachedReport) -> LibraryReportResponse {
    let sections = report
        .model
        .blocks
        .iter()
        .filter_map(|block| match block {
            codedon_library::report::Block::Heading { level, text } if *level >= 2 => {
                Some(text.clone())
            }
            _ => None,
        })
        .collect();
    LibraryReportResponse {
        digest: report.model.digest.clone(),
        catalog_digest: report.model.catalog_digest.clone(),
        generated_at: report.model.generated_at.clone(),
        pdf_available: report.pdf.is_some(),
        typst_version: report.model.typst_version.clone(),
        page_count: report.page_count,
        sections,
    }
}

/// Map the copy outcome.
#[must_use]
pub fn copy_response(outcome: codedon_library::copy::CopyOutcome) -> LibraryCopyResponse {
    LibraryCopyResponse {
        id: outcome.id,
        target: outcome.target,
        files: outcome
            .files
            .into_iter()
            .map(|file| LibraryCopiedFile {
                path: file.path,
                sha256: file.sha256,
                bytes: file.bytes,
            })
            .collect(),
        file_count: outcome.file_count as u64,
        bytes: outcome.bytes,
        licence: licence_decision(outcome.licence),
        notice: outcome.notice,
    }
}

/// Map the licence bundle outcome.
#[must_use]
pub fn licence_bundle_response(
    outcome: codedon_library::licence_bundle::LicenceBundleOutcome,
) -> LibraryLicenceBundleResponse {
    LibraryLicenceBundleResponse {
        target: outcome.target,
        digest: outcome.digest,
        bytes: outcome.bytes,
        ids: outcome.ids,
        files: outcome.files as u64,
    }
}

/// Map a licence decision.
#[must_use]
pub fn licence_decision(decision: model::LicenceDecision) -> LibraryLicenceDecision {
    LibraryLicenceDecision {
        permitted: decision.permitted,
        expression: decision.expression,
        reason: decision.reason,
        permitted_by: decision.permitted_by,
    }
}

/// Map a verify report.
#[must_use]
pub fn verify_response(report: &codedon_library::VerifyReport) -> LibraryVerifyResponse {
    LibraryVerifyResponse {
        ok: report.ok,
        at: report.at.clone(),
        files: report.files,
        bytes: report.bytes,
        entries: report.entries as u64,
        licence_files: report.licence_files,
        payload_licence_files: report.payload_licence_files,
        problems: report.problems.clone(),
        duration_ms: report.duration_ms,
        catalog_digest: report.catalog_digest.clone(),
    }
}

/// The search request from wire fields, clamped the way the library clamps.
#[must_use]
pub fn search_request(
    query: Option<&str>,
    kind: Option<&str>,
    category: Option<&str>,
    build: Option<&str>,
    sort: Option<&str>,
    offset: Option<u32>,
    limit: Option<u32>,
) -> SearchRequest {
    SearchRequest {
        query: query.unwrap_or_default().to_string(),
        kind: kind.unwrap_or_default().to_string(),
        category: category.unwrap_or_default().to_string(),
        build: build.unwrap_or_default().to_string(),
        sort: sort.unwrap_or("relevance").to_string(),
        offset: offset.unwrap_or(0) as usize,
        limit: limit.unwrap_or(codedon_library::catalog::DEFAULT_LIMIT as u32) as usize,
    }
}

/// Map the extras index list.
#[must_use]
pub fn extras_response(extras: Vec<codedon_library::Extra>) -> LibraryExtrasResponse {
    LibraryExtrasResponse {
        extras: extras
            .into_iter()
            .map(|extra| extra_view(extra.summary))
            .collect(),
    }
}

fn extra_view(summary: codedon_library::ExtraSummary) -> LibraryExtraView {
    LibraryExtraView {
        id: summary.id.to_string(),
        title: summary.title.to_string(),
        description: summary.description.to_string(),
        available: summary.available,
        note: summary.note,
        columns: summary.columns.into_iter().map(str::to_string).collect(),
        rows: summary.rows as u64,
    }
}

/// Map one extras page.
#[must_use]
pub fn extra_page_response(page: codedon_library::ExtraPage) -> LibraryExtraResponse {
    LibraryExtraResponse {
        extra: extra_view(page.summary),
        query: page.query,
        total: page.total as u64,
        returned: page.returned as u64,
        offset: page.offset as u64,
        limit: page.limit as u64,
        has_more: page.has_more,
        rows: page
            .rows
            .into_iter()
            .map(|row| LibraryExtraRow { values: row.values })
            .collect(),
    }
}
