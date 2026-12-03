//! The offline Help catalog (`GET /v1/help`, `/v1/help/{topic}`).
//!
//! The nine topics are **static assets compiled into the engine**: each Markdown body is an
//! `include_str!` of `docs/help/<file>.md` at the repository root, so the packaged app has offline
//! help with no filesystem dependency, no network and no "docs missing" state. The ids, titles,
//! summaries and tags are declared here next to the include so the catalog and the content cannot
//! drift silently (a unit test asserts every body's H1 matches its title).
//!
//! The topic ids are a stable contract: the UI links to `/v1/help/<id>`, and the order of [`TOPICS`]
//! is the documented reading order. Search is deliberately the old route's small offline filter:
//! whitespace-separated terms, every term must appear in the title, summary, tags or body,
//! case-insensitive. No index, no ranking, no fuzzy matching.

/// One help topic: stable metadata plus the embedded Markdown body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HelpTopic {
    /// The stable id (`/v1/help/<id>`).
    pub id: &'static str,
    /// The display title (must match the body's H1).
    pub title: &'static str,
    /// One sentence describing what the topic covers.
    pub summary: &'static str,
    /// Lowercase tags for filtering/grouping.
    pub tags: &'static [&'static str],
    /// The static asset path the body came from (repository-relative).
    pub source: &'static str,
    /// The embedded Markdown body.
    pub body: &'static str,
}

/// The compiled-in Help catalog, in reading order.
pub const TOPICS: &[HelpTopic] = &[
    HelpTopic {
        id: "keyboard",
        title: "Keyboard",
        summary: "The command, keybinding and palette model.",
        tags: &["keys", "palette", "commands", "shortcuts"],
        source: "docs/help/keyboard.md",
        body: include_str!("../../../docs/help/keyboard.md"),
    },
    HelpTopic {
        id: "terminal",
        title: "Terminal",
        summary: "The durable terminal dock, the daemon fallback and agent terminal control.",
        tags: &["terminal", "sessions", "daemon"],
        source: "docs/help/terminal.md",
        body: include_str!("../../../docs/help/terminal.md"),
    },
    HelpTopic {
        id: "agents",
        title: "Agents",
        summary: "ACP sessions, the prompt queue, permissions, review and staging.",
        tags: &["agents", "acp", "sessions", "review"],
        source: "docs/help/agents-guide.md",
        body: include_str!("../../../docs/help/agents-guide.md"),
    },
    HelpTopic {
        id: "receipts",
        title: "Receipts",
        summary: "Claims, evidence, verdicts, collection and export.",
        tags: &["receipts", "evidence", "verification"],
        source: "docs/help/receipts.md",
        body: include_str!("../../../docs/help/receipts.md"),
    },
    HelpTopic {
        id: "library",
        title: "Library",
        summary: "The scrap catalogue: search, records, copy/scaffold/vend and verification.",
        tags: &["library", "catalogue", "records"],
        source: "docs/help/library.md",
        body: include_str!("../../../docs/help/library.md"),
    },
    HelpTopic {
        id: "projects",
        title: "Projects",
        summary: "Projects, artifacts, clones and scrapbooks.",
        tags: &["projects", "clones", "scrapbooks"],
        source: "docs/help/projects.md",
        body: include_str!("../../../docs/help/projects.md"),
    },
    HelpTopic {
        id: "search",
        title: "Search",
        summary: "Quick open, the code index, symbol search, replace and the bounded regex scan.",
        tags: &["search", "index", "symbols", "replace"],
        source: "docs/help/search.md",
        body: include_str!("../../../docs/help/search.md"),
    },
    HelpTopic {
        id: "debug",
        title: "Debug",
        summary: "DAP adapters, launch/attach, breakpoints, variables and stepping.",
        tags: &["debug", "dap", "breakpoints"],
        source: "docs/help/debug.md",
        body: include_str!("../../../docs/help/debug.md"),
    },
    HelpTopic {
        id: "computer",
        title: "Computer",
        summary: "Desktop observation and control: windows, accessibility tree, screenshots, actions.",
        tags: &["computer", "desktop", "accessibility", "inspect"],
        source: "docs/help/computer.md",
        body: include_str!("../../../docs/help/computer.md"),
    },
];

/// The largest accepted search query (characters). A longer query is refused rather than truncated.
pub const MAX_QUERY_CHARS: usize = 200;

/// The longest accepted topic id (characters); ids are short slugs.
pub const MAX_TOPIC_ID_CHARS: usize = 64;

/// The needle for a search query, treating whitespace-only as absent.
#[must_use]
pub fn needle(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|value| !value.is_empty())
}

/// Every topic whose title, summary, tags or body contains every whitespace-separated term of
/// `query`, in reading order. An absent/empty query returns the whole catalog.
#[must_use]
pub fn matching(query: Option<&str>) -> Vec<&'static HelpTopic> {
    let Some(query) = needle(query) else {
        return TOPICS.iter().collect();
    };
    let terms: Vec<String> = query
        .split_whitespace()
        .map(|term| term.to_ascii_lowercase())
        .collect();
    if terms.is_empty() {
        return TOPICS.iter().collect();
    }
    TOPICS
        .iter()
        .filter(|topic| {
            let title = topic.title.to_ascii_lowercase();
            let summary = topic.summary.to_ascii_lowercase();
            let tags = topic.tags.join(" ").to_ascii_lowercase();
            let body = topic.body.to_ascii_lowercase();
            terms.iter().all(|term| {
                title.contains(term)
                    || summary.contains(term)
                    || tags.contains(term)
                    || body.contains(term)
            })
        })
        .collect()
}

/// One topic by its stable id. The id is trimmed of surrounding whitespace/slashes; an unknown or
/// malformed id is `None` (the route turns that into `help_topic_not_found` with the known ids).
#[must_use]
pub fn find(id: &str) -> Option<&'static HelpTopic> {
    let id = id.trim().trim_matches('/');
    if id.is_empty() || id.chars().count() > MAX_TOPIC_ID_CHARS {
        return None;
    }
    TOPICS.iter().find(|topic| topic.id == id)
}

/// The stable ids, in reading order (the `details.topics` list of a not-found refusal).
#[must_use]
pub fn ids() -> Vec<&'static str> {
    TOPICS.iter().map(|topic| topic.id).collect()
}

#[cfg(test)]
mod tests {
    use super::{MAX_QUERY_CHARS, TOPICS, find, ids, matching, needle};

    #[test]
    fn the_catalog_has_the_nine_documented_topics_in_reading_order() {
        assert_eq!(
            ids(),
            vec![
                "keyboard", "terminal", "agents", "receipts", "library", "projects", "search",
                "debug", "computer",
            ]
        );
    }

    #[test]
    fn every_topic_body_starts_with_its_title_as_an_h1() {
        for topic in TOPICS {
            let first = topic.body.lines().next().unwrap_or_default();
            assert_eq!(
                first,
                format!("# {}", topic.title),
                "{}: the embedded body's H1 must match the catalog title",
                topic.id
            );
            assert!(!topic.body.trim().is_empty(), "{} is empty", topic.id);
            assert!(
                topic.source.starts_with("docs/help/") && topic.source.ends_with(".md"),
                "{}: source must be a docs/help static asset",
                topic.id
            );
        }
    }

    #[test]
    fn ids_are_unique_and_short_slugs() {
        let mut seen = std::collections::BTreeSet::new();
        for topic in TOPICS {
            assert!(seen.insert(topic.id), "duplicate topic id {}", topic.id);
            assert!(
                topic
                    .id
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
                "{} is not a slug",
                topic.id
            );
        }
    }

    #[test]
    fn an_empty_query_returns_the_catalog_and_the_needle_is_trimmed() {
        assert_eq!(needle(Some("   ")), None);
        assert_eq!(needle(Some(" agent ")), Some("agent"));
        assert_eq!(matching(None).len(), TOPICS.len());
        assert_eq!(matching(Some("")).len(), TOPICS.len());
        assert_eq!(matching(Some("  \t ")).len(), TOPICS.len());
    }

    #[test]
    fn search_requires_every_term_and_is_case_insensitive() {
        // `daemon` is a real body term in both the terminal and debug topics; the filter is
        // case-insensitive and returns every topic the term appears in.
        let daemon = matching(Some("DAEMON"));
        assert!(daemon.iter().any(|topic| topic.id == "terminal"));
        assert!(daemon.iter().any(|topic| topic.id == "debug"));

        let queue = matching(Some("agents queue"));
        assert!(queue.iter().any(|topic| topic.id == "agents"));

        // No topic contains both terms; the filter is an intersection, not a union.
        assert!(matching(Some("keyboard rustfmt-only-term")).is_empty());
    }

    #[test]
    fn find_trims_slashes_and_refuses_unknown_ids() {
        assert_eq!(find("/debug/").map(|topic| topic.id), Some("debug"));
        assert_eq!(find(" debug ").map(|topic| topic.id), Some("debug"));
        assert!(find("").is_none());
        assert!(find("does-not-exist").is_none());
    }

    #[test]
    fn the_query_cap_is_large_enough_for_the_documented_use() {
        // A runtime read of the constant (not an `assert!` on a literal, which clippy rejects).
        let cap = std::hint::black_box(MAX_QUERY_CHARS);
        assert!(cap >= 64);
    }
}
