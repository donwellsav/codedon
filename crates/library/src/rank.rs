//! The old catalog ranker, ported exactly.
//!
//! This is **not** BM25 and not full-text (research §5.1). It is a substring scorer over six
//! fields, ported from the old engine (`engine/src/catalog.rs::rank` / `tools/studio.py`):
//!
//! * terms are `[a-z0-9]+` runs of the lower-cased query, length > 1, minus 49 stopwords;
//! * `idf = 1 + total / (1 + document_frequency)`; a document counts once per term whose any
//!   field **contains** it as a substring;
//! * weights: id 3.0, tags 2.0, title 1.6, summary 0.7, notes 0.3, category 0.5;
//! * the score is the sum over terms; equal scores break on id; rows carry `score` rounded to two
//!   decimals and the sorted, deduped matched terms;
//! * an empty query ranks curated `highlight` entries first, then by id.
//!
//! Replacing this with FTS5 `bm25` would change answers in exactly the cases the old UI was built
//! around (`pdf` matching `pdfcraft` by substring). The pure function takes no IO and no clock, and
//! the golden test in `tests/rank_parity.rs` pins it against the old repo's own Python ranker.

use std::collections::{HashMap, HashSet};

/// The old engine's stopword list (49 words).
pub const STOPWORDS: [&str; 49] = [
    "the", "and", "for", "with", "that", "this", "from", "into", "over", "under", "about", "your",
    "you", "are", "was", "will", "can", "all", "any", "how", "what", "when", "where", "which",
    "who", "why", "not", "but", "out", "use", "using", "used", "via", "its", "it", "is", "of",
    "to", "in", "on", "at", "as", "by", "or", "an", "be", "do", "so", "we",
];

/// The six searchable projections of one entry, lower-cased as the old engine did.
#[derive(Debug, Clone, Default)]
pub struct SearchFields {
    /// The id lower-cased with `-` replaced by a space.
    pub id: String,
    /// The title.
    pub title: String,
    /// Tags joined by spaces.
    pub tags: String,
    /// The summary.
    pub summary: String,
    /// The notes.
    pub notes: String,
    /// The category.
    pub category: String,
}

impl SearchFields {
    /// Build the projection for one entry.
    #[must_use]
    pub fn from_parts(
        id: &str,
        title: &str,
        tags: &[String],
        summary: &str,
        notes: &str,
        category: &str,
    ) -> Self {
        Self {
            id: id.to_ascii_lowercase().replace('-', " "),
            title: title.to_ascii_lowercase(),
            tags: tags
                .iter()
                .map(|tag| tag.as_str())
                .collect::<Vec<_>>()
                .join(" ")
                .to_ascii_lowercase(),
            summary: summary.to_ascii_lowercase(),
            notes: notes.to_ascii_lowercase(),
            category: category.to_ascii_lowercase(),
        }
    }

    fn contains(&self, term: &str) -> bool {
        self.id.contains(term)
            || self.title.contains(term)
            || self.tags.contains(term)
            || self.summary.contains(term)
            || self.notes.contains(term)
            || self.category.contains(term)
    }

    fn score_term(&self, term: &str, idf: f64) -> Option<f64> {
        let mut score = 0.0;
        let mut hit = false;
        if self.id.contains(term) {
            score += 3.0 * idf;
            hit = true;
        }
        if self.tags.contains(term) {
            score += 2.0 * idf;
            hit = true;
        }
        if self.title.contains(term) {
            score += 1.6 * idf;
            hit = true;
        }
        if self.summary.contains(term) {
            score += 0.7 * idf;
            hit = true;
        }
        if self.notes.contains(term) {
            score += 0.3 * idf;
            hit = true;
        }
        if self.category.contains(term) {
            score += 0.5 * idf;
            hit = true;
        }
        hit.then_some(score)
    }
}

/// The tokenizer: `[a-z0-9]+` runs, > 1 char, minus stopwords, in query order.
#[must_use]
pub fn terms(query: &str) -> Vec<String> {
    let lower = query.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut current = String::new();
    for character in lower.chars() {
        if character.is_ascii_alphanumeric() {
            current.push(character);
        } else if !current.is_empty() {
            let term = std::mem::take(&mut current);
            if term.len() > 1 && !STOPWORDS.contains(&term.as_str()) {
                out.push(term);
            }
        }
    }
    if !current.is_empty() && current.len() > 1 && !STOPWORDS.contains(&current.as_str()) {
        out.push(current);
    }
    out
}

/// One ranked row: the raw score, the entry index, and the matched terms (sorted, deduped).
#[derive(Debug, Clone, PartialEq)]
pub struct Ranked {
    /// The raw score (before the wire's two-decimal rounding).
    pub score: f64,
    /// The entry index in the catalog's `entries` slice.
    pub index: usize,
    /// Terms that hit at least one field.
    pub matched: Vec<String>,
}

/// Rank the entries for `query`. Returns rows with `score > 0`, best first, ties on id.
#[must_use]
pub fn rank(query: &str, fields: &[SearchFields], ids: &[String]) -> Vec<Ranked> {
    let terms = terms(query);
    if terms.is_empty() {
        return Vec::new();
    }
    let total = fields.len() as f64;
    let mut document_frequency: HashMap<&str, f64> = HashMap::new();
    for field in fields {
        let mut seen: HashSet<&str> = HashSet::new();
        for term in &terms {
            if field.contains(term) {
                seen.insert(term.as_str());
            }
        }
        for term in seen {
            *document_frequency.entry(term).or_insert(0.0) += 1.0;
        }
    }
    let mut scored: Vec<Ranked> = Vec::new();
    for (index, field) in fields.iter().enumerate() {
        let mut score = 0.0;
        let mut matched: Vec<String> = Vec::new();
        for term in &terms {
            let idf = 1.0
                + (total
                    / (1.0
                        + document_frequency
                            .get(term.as_str())
                            .copied()
                            .unwrap_or(0.0)));
            if let Some(term_score) = field.score_term(term, idf) {
                score += term_score;
                matched.push(term.clone());
            }
        }
        if score > 0.0 {
            matched.sort();
            matched.dedup();
            scored.push(Ranked {
                score,
                index,
                matched,
            });
        }
    }
    scored.sort_by(|left, right| {
        right
            .score
            .partial_cmp(&left.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                ids.get(left.index)
                    .map(String::as_str)
                    .unwrap_or("")
                    .cmp(ids.get(right.index).map(String::as_str).unwrap_or(""))
            })
    });
    scored
}

/// The empty-query ranking: curated highlights first, then id order.
///
/// The old engine's rows all carry score `0` here (the highlight flag is the sort key, not a
/// score); the wire exposes that, so the port does too.
#[must_use]
pub fn rank_empty(highlights: &[bool], ids: &[String]) -> Vec<Ranked> {
    let mut rows: Vec<Ranked> = highlights
        .iter()
        .enumerate()
        .map(|(index, _highlight)| Ranked {
            score: 0.0,
            index,
            matched: Vec::new(),
        })
        .collect();
    rows.sort_by(|left, right| {
        highlights[left.index]
            .cmp(&highlights[right.index])
            .reverse()
            .then_with(|| {
                ids.get(left.index)
                    .map(String::as_str)
                    .unwrap_or("")
                    .cmp(ids.get(right.index).map(String::as_str).unwrap_or(""))
            })
    });
    rows
}

/// Round a score the way the wire does (`(score * 100).round() / 100`).
#[must_use]
pub fn round_score(score: f64) -> f64 {
    (score * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::{SearchFields, rank, rank_empty, round_score, terms};

    fn field(id: &str, title: &str, tags: &[&str], summary: &str, category: &str) -> SearchFields {
        SearchFields::from_parts(
            id,
            title,
            &tags
                .iter()
                .map(|tag| (*tag).to_string())
                .collect::<Vec<_>>(),
            summary,
            "",
            category,
        )
    }

    #[test]
    fn terms_are_lowercased_ascii_runs_without_stopwords() {
        assert_eq!(
            terms("PDF JavaScript integration"),
            vec!["pdf", "javascript", "integration"]
        );
        assert_eq!(terms("the of a b pdf"), vec!["pdf"]);
        assert_eq!(terms("x1 y2"), vec!["x1", "y2"]);
        assert!(terms("").is_empty());
    }

    #[test]
    fn substring_matching_is_the_port_choice() {
        let fields = vec![
            field(
                "pdfcraft",
                "PDF toolkit",
                &["pdf"],
                "read and write",
                "parsers",
            ),
            field(
                "craft-ai",
                "AI model",
                &["agents"],
                "shared model",
                "agents",
            ),
        ];
        let ids = vec!["pdfcraft".to_string(), "craft-ai".to_string()];
        let ranked = rank("pdf", &fields, &ids);
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].index, 0);
        assert_eq!(ranked[0].matched, vec!["pdf"]);
        // id (3.0) + tags (2.0) + title (1.6) = 6.6 × idf; idf = 1 + 2/(1+1) = 2.
        assert!((ranked[0].score - 13.2).abs() < 1e-9);
        assert!((round_score(ranked[0].score) - 13.2).abs() < 1e-9);
    }

    #[test]
    fn ties_break_on_id() {
        let fields = vec![
            field("b-entry", "widget", &[], "", "x"),
            field("a-entry", "widget", &[], "", "x"),
        ];
        let ids = vec!["b-entry".to_string(), "a-entry".to_string()];
        let ranked = rank("widget", &fields, &ids);
        assert_eq!(ranked.len(), 2);
        assert_eq!(ranked[0].index, 1);
        assert_eq!(ranked[1].index, 0);
    }

    #[test]
    fn empty_query_puts_highlights_first_then_id() {
        let ids = vec!["zzz".to_string(), "aaa".to_string(), "mmm".to_string()];
        let ranked = rank_empty(&[false, false, true], &ids);
        assert_eq!(ranked[0].index, 2);
        assert_eq!(ranked[1].index, 1);
        assert_eq!(ranked[2].index, 0);
    }
}
