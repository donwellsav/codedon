//! Reuse evidence: reuse-risk (`catalog/quality.json`), mined limitations
//! (`catalog/format-gaps.json`) and observed frictions (`docs/frictions.md`).
//!
//! This is **evidence, not a verdict** — the old product's own wording, preserved. The band is a
//! heuristic recorded at generation time; the app never re-runs the analyser and never says a
//! crate is safe or unsafe.

use std::collections::HashMap;

use crate::error::LibraryError;
use crate::model;
use crate::root::LibraryRoot;

/// Why evidence loading failed.
#[derive(Debug, thiserror::Error)]
pub enum EvidenceError {
    /// A required evidence file is missing or malformed.
    #[error("{0}")]
    Unreadable(String),
}

impl From<EvidenceError> for LibraryError {
    fn from(error: EvidenceError) -> Self {
        Self::Unreadable(error.to_string())
    }
}

/// The loaded evidence maps.
#[derive(Debug, Default)]
pub struct Evidence {
    quality: HashMap<String, serde_json::Value>,
    gaps: HashMap<String, serde_json::Value>,
    frictions: HashMap<String, Vec<model::Friction>>,
}

impl Evidence {
    /// Load quality/format-gaps (required) and frictions (required) from the root.
    pub fn load(root: &LibraryRoot) -> Result<Self, EvidenceError> {
        let quality = load_crates(
            root.file("catalog/quality.json").ok_or_else(|| {
                EvidenceError::Unreadable("catalog/quality.json is missing".to_string())
            })?,
            "catalog/quality.json",
        )?;
        let gaps = load_crates(
            root.file("catalog/format-gaps.json").ok_or_else(|| {
                EvidenceError::Unreadable("catalog/format-gaps.json is missing".to_string())
            })?,
            "catalog/format-gaps.json",
        )?;
        let frictions_text = root
            .text("docs/frictions.md")
            .ok_or_else(|| EvidenceError::Unreadable("docs/frictions.md is missing".to_string()))?;
        let frictions = parse_frictions(&frictions_text);
        Ok(Self {
            quality,
            gaps,
            frictions,
        })
    }

    /// The old record's `risk` object, when quality evidence exists.
    #[must_use]
    pub fn risk(&self, id: &str) -> Option<model::Risk> {
        let record = self.quality.get(id)?.as_object()?;
        let score = record
            .get("risk_score")
            .and_then(serde_json::Value::as_f64)?;
        let lines = record
            .get("lines")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let panic_family = record
            .get("panic_family")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let panic_per_kloc = if lines > 0 {
            ((panic_family as f64 * 1000.0 / lines as f64) * 10.0).round() / 10.0
        } else {
            0.0
        };
        let doc_coverage = record
            .get("doc_coverage")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0);
        let doc_coverage = (doc_coverage * 10_000.0).round() / 10_000.0;
        Some(model::Risk {
            score: (score * 10.0).round() / 10.0,
            band: risk_band(score).to_string(),
            unsafe_blocks: record
                .get("unsafe")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0),
            panic_family,
            lines,
            panic_per_kloc,
            doc_coverage,
            tests: record
                .get("tests")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0),
        })
    }

    /// The old record's `limitations` object (at most [`model::MAX_LIMITATIONS`], clipped).
    #[must_use]
    pub fn limitations(&self, id: &str) -> model::Limitations {
        let Some(record) = self.gaps.get(id) else {
            return model::Limitations::empty();
        };
        let hits: Vec<&serde_json::Value> = record
            .get("hits")
            .and_then(serde_json::Value::as_array)
            .map(|hits| hits.iter().filter(|hit| hit.is_object()).collect())
            .unwrap_or_default();
        let mut total = record
            .get("counts")
            .and_then(|counts| counts.get("total"))
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        if total == 0 && !hits.is_empty() {
            total = hits.len() as u64;
        }
        let items = hits
            .iter()
            .take(model::MAX_LIMITATIONS)
            .map(|hit| model::Limitation {
                kind: hit
                    .get("kind")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("signal")
                    .to_string(),
                text: clip_chars(
                    hit.get("text")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or(""),
                    model::MAX_LIMITATION_CHARS,
                ),
                file: hit
                    .get("file")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                line: hit
                    .get("line")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0),
            })
            .collect();
        model::Limitations {
            format: record
                .get("format")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_string(),
            total,
            items,
        }
    }

    /// At most [`model::MAX_FRICTIONS`] frictions for one crate.
    #[must_use]
    pub fn frictions(&self, id: &str) -> Vec<model::Friction> {
        self.frictions
            .get(id)
            .map(|rows| rows.iter().take(model::MAX_FRICTIONS).cloned().collect())
            .unwrap_or_default()
    }
}

fn load_crates(
    bytes: &[u8],
    name: &str,
) -> Result<HashMap<String, serde_json::Value>, EvidenceError> {
    let value: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|error| EvidenceError::Unreadable(format!("{name}: {error}")))?;
    let Some(map) = value.get("crates").and_then(serde_json::Value::as_object) else {
        return Err(EvidenceError::Unreadable(format!(
            "{name}: no `crates` object"
        )));
    };
    Ok(map
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect())
}

fn risk_band(score: f64) -> &'static str {
    for (limit, label) in model::RISK_BANDS {
        if score < limit {
            return label;
        }
    }
    "high"
}

/// Clip to `max` characters, appending `…` when cut (the old engine's `clip_chars`).
#[must_use]
pub fn clip_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn parse_frictions(text: &str) -> HashMap<String, Vec<model::Friction>> {
    let mut out: HashMap<String, Vec<model::Friction>> = HashMap::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('|') || !trimmed.ends_with('|') {
            continue;
        }
        let cells: Vec<&str> = trimmed[1..trimmed.len() - 1]
            .split('|')
            .map(str::trim)
            .collect();
        if cells.len() != 3 {
            continue;
        }
        let head = cells[0].replace('`', "");
        let head = head.trim();
        if head.is_empty()
            || head.eq_ignore_ascii_case("crate / area")
            || head.chars().all(|character| "-: ".contains(character))
        {
            continue;
        }
        let lower = head.to_ascii_lowercase();
        let (area, note) = match lower.split_once('(') {
            Some((name, rest)) => (
                name.trim().to_string(),
                rest.trim_end_matches(')').trim().to_string(),
            ),
            None => (lower, String::new()),
        };
        if area.is_empty() || !crate::catalog::valid_scrap_id(&area) {
            continue;
        }
        out.entry(area.clone()).or_default().push(model::Friction {
            area,
            symptom: plain_cell(cells[1]),
            found_during: plain_cell(cells[2]),
            note: if note.is_empty() { None } else { Some(note) },
        });
    }
    out
}

fn plain_cell(text: &str) -> String {
    text.replace('`', "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::{Evidence, clip_chars, parse_frictions, risk_band};

    #[test]
    fn risk_bands_are_the_recorded_thresholds() {
        assert_eq!(risk_band(0.0), "low");
        assert_eq!(risk_band(9.9), "low");
        assert_eq!(risk_band(10.0), "moderate");
        assert_eq!(risk_band(29.9), "moderate");
        assert_eq!(risk_band(30.0), "elevated");
        assert_eq!(risk_band(59.9), "elevated");
        assert_eq!(risk_band(60.0), "high");
    }

    #[test]
    fn clipping_is_by_char_and_marks_the_cut() {
        assert_eq!(clip_chars("short", 10), "short");
        let clipped = clip_chars("abcdefghij", 5);
        assert_eq!(clipped.chars().count(), 5);
        assert!(clipped.ends_with('…'));
    }

    #[test]
    fn frictions_group_by_crate_and_strip_backticks() {
        let text = "| crate / area | friction | found by |\n| --- | --- | --- |\n\
                    | `craft-zip` | `Archive` has no `Debug` | agent run 4 |\n\
                    | `craft-pdf` (patched) | warnings swamp logs | agent run 4 |\n";
        let frictions = parse_frictions(text);
        assert_eq!(frictions.get("craft-zip").map(Vec::len), Some(1));
        assert_eq!(frictions["craft-pdf"][0].note.as_deref(), Some("patched"));
        assert!(!frictions["craft-zip"][0].symptom.contains('`'));
    }

    #[test]
    fn an_empty_evidence_set_returns_absent_not_fabricated() {
        let evidence = Evidence::default();
        assert!(evidence.risk("nope").is_none());
        assert_eq!(evidence.limitations("nope").total, 0);
        assert!(evidence.frictions("nope").is_empty());
    }
}
