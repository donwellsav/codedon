//! Record projection, the evidence batch, and the licence decision for write paths.

use crate::catalog::Catalog;
use crate::error::LibraryError;
use crate::evidence::Evidence;
use crate::model;
use crate::root::LibraryRoot;

/// Build one record (the old `/api/scrap/{id}` shape).
pub fn record(
    root: &LibraryRoot,
    catalog: &Catalog,
    evidence: &Evidence,
    id: &str,
) -> Result<model::LibraryRecord, LibraryError> {
    if !crate::catalog::valid_scrap_id(id) {
        return Err(LibraryError::InvalidScrapId(id.to_string()));
    }
    let entry = catalog
        .entry(id)
        .ok_or_else(|| LibraryError::UnknownScrap(id.to_string()))?;
    let (scrap_md, scrap_md_available, scrap_md_truncated) = root.read_scrap_md(&entry.scrap_path);
    let source = entry.source.clone();
    let is_crate = entry.kind == "crate";
    let risk = is_crate.then(|| evidence.risk(id)).flatten();
    let limitations = if is_crate {
        evidence.limitations(id)
    } else {
        model::Limitations::empty()
    };
    let licence = entry.license.clone().unwrap_or_default();
    Ok(model::LibraryRecord {
        entry: catalog.public_entry(entry),
        scrap_md,
        scrap_md_available,
        scrap_md_truncated,
        closure: catalog.closure(entry),
        license: licence,
        license_note: entry.license_note.clone(),
        build: catalog.build_info(entry),
        source_url: source.url.clone(),
        source,
        risk,
        limitations,
        frictions: evidence.frictions(id),
        payload: Catalog::payload_summary(entry),
    })
}

/// Resolve the licence decision for one entry with the write-path gate.
#[must_use]
pub fn licence_decision(entry: &model::Entry) -> model::LicenceDecision {
    crate::spdx::decide(
        entry.license.as_deref().unwrap_or(""),
        entry.license_note.as_deref(),
    )
}

/// The batch evidence read for the compare/project tray (≤24 ids, deduped, unknown reported).
pub fn evidence_batch(
    catalog: &Catalog,
    evidence: &Evidence,
    requested: &[String],
) -> Result<model::EvidenceBatch, LibraryError> {
    if requested.is_empty() {
        return Err(LibraryError::InvalidPath(
            "ids is required (comma-separated scrap ids)".to_string(),
        ));
    }
    if requested.len() > model::MAX_EVIDENCE_IDS {
        return Err(LibraryError::TooManyIds {
            requested: requested.len(),
            max: model::MAX_EVIDENCE_IDS,
        });
    }
    let mut picks = Vec::new();
    let mut unknown = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for id in requested {
        if !crate::catalog::valid_scrap_id(id) {
            return Err(LibraryError::InvalidScrapId(id.clone()));
        }
        if seen.contains(&id.as_str()) {
            continue;
        }
        seen.push(id.as_str());
        let Some(entry) = catalog.entry(id) else {
            unknown.push(id.clone());
            continue;
        };
        if entry.kind == "crate" {
            let risk = evidence.risk(id);
            let limitations = evidence.limitations(id);
            picks.push(model::EvidencePick {
                id: id.clone(),
                risk_band: risk.as_ref().map(|risk| risk.band.clone()),
                risk_score: risk.as_ref().map(|risk| risk.score),
                limitation_total: limitations.total,
            });
        } else {
            picks.push(model::EvidencePick {
                id: id.clone(),
                risk_band: None,
                risk_score: None,
                limitation_total: 0,
            });
        }
    }
    let summary = model::EvidenceSummary {
        picks: picks.len(),
        with_limitations: picks
            .iter()
            .filter(|pick| pick.limitation_total > 0)
            .count(),
        high_risk: picks
            .iter()
            .filter(|pick| pick.risk_band.as_deref() == Some("high"))
            .count(),
    };
    Ok(model::EvidenceBatch {
        summary,
        picks,
        unknown,
    })
}

/// The attribution surface with the licence files on disk.
#[must_use]
pub fn attribution(root: &LibraryRoot, catalog: &Catalog) -> model::Attribution {
    let mut attribution = catalog.attribution().clone();
    attribution.licence_files = root.licence_files();
    attribution
}
