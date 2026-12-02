//! The catalog: load, validate, index, search, and the sibling read models (claims, attribution,
//! bundles, the format matrix).
//!
//! Validation happens **once at open** and fails closed with the documented code (research §3.3):
//! version/identity, counts, ids, kinds, paths, licence evidence, the claims table. Payload hashes
//! are **not** checked here — that is the explicit `library_verify` action (55.6 s measured).

use std::collections::{BTreeMap, HashMap};

use crate::error::LibraryError;
use crate::model;
use crate::paths;
use crate::rank::{self, SearchFields};
use crate::root::LibraryRoot;

/// The old engine's query cap (`MAX_QUERY_CHARS`).
pub const MAX_QUERY_CHARS: usize = 200;
/// The default page size (old route default 24; the B1 product default is 100, research §5.4).
pub const DEFAULT_LIMIT: usize = 100;
/// The hard page cap.
pub const MAX_LIMIT: usize = 100;
/// The offset cap (old route: 0..=100,000).
pub const MAX_OFFSET: usize = 100_000;

/// A search request, already normalized by the route.
#[derive(Debug, Clone, Default)]
pub struct SearchRequest {
    /// The query (truncated to [`MAX_QUERY_CHARS`]).
    pub query: String,
    /// `crate` | `part` | `doc` or empty.
    pub kind: String,
    /// A category or empty.
    pub category: String,
    /// A build status or empty.
    pub build: String,
    /// `relevance` (default) | `title` | `id` | `kind` | `status`.
    pub sort: String,
    /// Offset.
    pub offset: usize,
    /// Limit (clamped to 1..=[`MAX_LIMIT`]).
    pub limit: usize,
}

/// The loaded catalog plus the indices the routes use.
pub struct Catalog {
    raw: model::Catalog,
    buildability: BTreeMap<String, model::BuildRecord>,
    build_infos: Vec<model::BuildInfo>,
    by_id: HashMap<String, usize>,
    by_package: HashMap<String, usize>,
    fields: Vec<SearchFields>,
    ids: Vec<String>,
    categories: Vec<String>,
    claims: model::ClaimsLedger,
    attribution: model::Attribution,
    bundles: Vec<model::Bundle>,
    formats: model::Formats,
    licence_summary: model::LicenceSummary,
    build_counts: BTreeMap<String, u64>,
}

impl std::fmt::Debug for Catalog {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Catalog")
            .field("entries", &self.raw.entries.len())
            .field("categories", &self.categories.len())
            .field("claims", &self.claims.claims.len())
            .field("bundles", &self.bundles.len())
            .field("formats", &self.formats.rows.len())
            .finish_non_exhaustive()
    }
}

impl Catalog {
    /// Load and validate the catalog from an open root.
    pub fn load(root: &LibraryRoot, rechecked: Vec<String>) -> Result<Self, LibraryError> {
        let catalog_bytes = root.file("catalog/catalog.json").ok_or_else(|| {
            LibraryError::Unreadable("catalog/catalog.json is missing".to_string())
        })?;
        let raw: model::Catalog = serde_json::from_slice(catalog_bytes)
            .map_err(|error| LibraryError::Unreadable(format!("catalog.json: {error}")))?;
        if raw.library != model::LIBRARY_NAME {
            return Err(LibraryError::Unsupported(format!(
                "catalog library is {:?}, expected {:?}",
                raw.library,
                model::LIBRARY_NAME
            )));
        }
        if raw.version != u64::from(model::KNOWN_VERSION) {
            return Err(LibraryError::Unsupported(format!(
                "catalog version {} is unknown (known: {})",
                raw.version,
                model::KNOWN_VERSION
            )));
        }
        if raw.entries.is_empty() {
            return Err(LibraryError::Unsupported(
                "the catalog has no entries".to_string(),
            ));
        }

        // `catalog/buildability.json` wins over the copy embedded in catalog.json (old engine).
        let buildability: BTreeMap<String, model::BuildRecord> =
            match root.file("catalog/buildability.json") {
                Some(bytes) => serde_json::from_slice(bytes).map_err(|error| {
                    LibraryError::Unreadable(format!("catalog/buildability.json: {error}"))
                })?,
                None => raw.buildability.clone(),
            };

        let mut by_id = HashMap::with_capacity(raw.entries.len());
        let mut by_package: HashMap<String, usize> = HashMap::new();
        let mut fields = Vec::with_capacity(raw.entries.len());
        let mut ids = Vec::with_capacity(raw.entries.len());
        let mut build_infos = Vec::with_capacity(raw.entries.len());
        let mut build_counts: BTreeMap<String, u64> = BTreeMap::new();
        for (index, entry) in raw.entries.iter().enumerate() {
            validate_entry(root, entry)?;
            if by_id.insert(entry.id.clone(), index).is_some() {
                return Err(LibraryError::Unsupported(format!(
                    "duplicate catalog id {:?}",
                    entry.id
                )));
            }
            if let Some(package) = entry.package.as_deref().filter(|value| !value.is_empty()) {
                by_package.entry(package.to_string()).or_insert(index);
            }
            fields.push(SearchFields::from_parts(
                &entry.id,
                &entry.title,
                &entry.tags,
                &entry.summary,
                &entry.notes,
                &entry.category,
            ));
            ids.push(entry.id.clone());
            let info = build_info(entry, &buildability);
            *build_counts.entry(info.status.clone()).or_insert(0) += 1;
            build_infos.push(info);
        }
        validate_counts(&raw)?;

        let categories = category_order(&raw.entries);
        let claims = parse_claims(&root.text("docs/claims.md").unwrap_or_default(), rechecked)?;
        let attribution = parse_attribution(
            &root.text("ATTRIBUTION.md").unwrap_or_default(),
            &raw.entries,
        )?;
        let bundles = parse_bundles(root, &by_id, &raw.entries)?;
        let formats = parse_formats(&root.text("catalog/formats.md").unwrap_or_default());
        let licence_summary = licence_summary(&raw.entries);

        Ok(Self {
            raw,
            buildability,
            build_infos,
            by_id,
            by_package,
            fields,
            ids,
            categories,
            claims,
            attribution,
            bundles,
            formats,
            licence_summary,
            build_counts,
        })
    }

    /// The raw catalog document.
    #[must_use]
    pub fn raw(&self) -> &model::Catalog {
        &self.raw
    }

    /// The entries, in catalog order.
    #[must_use]
    pub fn entries(&self) -> &[model::Entry] {
        &self.raw.entries
    }

    /// One entry by id.
    #[must_use]
    pub fn entry(&self, id: &str) -> Option<&model::Entry> {
        self.by_id.get(id).map(|index| &self.raw.entries[*index])
    }

    /// One entry's index by id.
    #[must_use]
    pub fn entry_index(&self, id: &str) -> Option<usize> {
        self.by_id.get(id).copied()
    }

    /// The categories, most common first (ties keep first-seen order).
    #[must_use]
    pub fn categories(&self) -> &[String] {
        &self.categories
    }

    /// The parsed claims ledger.
    #[must_use]
    pub fn claims(&self) -> &model::ClaimsLedger {
        &self.claims
    }

    /// The attribution surface.
    #[must_use]
    pub fn attribution(&self) -> &model::Attribution {
        &self.attribution
    }

    /// The six starter bundles with picks resolved.
    #[must_use]
    pub fn bundles(&self) -> &[model::Bundle] {
        &self.bundles
    }

    /// The parsed read/write matrix.
    #[must_use]
    pub fn formats(&self) -> &model::Formats {
        &self.formats
    }

    /// The recorded licence split.
    #[must_use]
    pub fn licence_summary(&self) -> &model::LicenceSummary {
        &self.licence_summary
    }

    /// Recorded build counts by status.
    #[must_use]
    pub fn build_counts(&self) -> &BTreeMap<String, u64> {
        &self.build_counts
    }

    /// The recorded build record for one id (the context pack needs flags/patches).
    #[must_use]
    pub fn build_record(&self, id: &str) -> Option<&model::BuildRecord> {
        self.buildability.get(id)
    }

    /// The recorded build projection for one entry.
    #[must_use]
    pub fn build_info(&self, entry: &model::Entry) -> model::BuildInfo {
        self.build_infos
            .get(self.entry_index(&entry.id).unwrap_or(usize::MAX))
            .cloned()
            .unwrap_or_else(|| build_info(entry, &self.buildability))
    }

    /// The resolved closure of one entry.
    #[must_use]
    pub fn closure(&self, entry: &model::Entry) -> Vec<model::ClosureMember> {
        entry
            .closure
            .iter()
            .map(|package| match self.by_package.get(package).copied() {
                Some(index) => {
                    let target = &self.raw.entries[index];
                    model::ClosureMember {
                        package: package.clone(),
                        id: Some(target.id.clone()),
                        title: Some(target.title.clone()),
                        kind: Some(target.kind.clone()),
                        build: Some(self.build_info(target).status),
                        resolved: true,
                    }
                }
                None => model::ClosureMember {
                    package: package.clone(),
                    id: None,
                    title: None,
                    kind: None,
                    build: None,
                    resolved: false,
                },
            })
            .collect()
    }

    /// The public entry projection (the old `public_entry`: 21 fields + `build`).
    #[must_use]
    pub fn public_entry(&self, entry: &model::Entry) -> model::PublicEntry {
        model::PublicEntry {
            id: entry.id.clone(),
            kind: entry.kind.clone(),
            package: entry.package.clone(),
            dir: entry.dir.clone(),
            category: entry.category.clone(),
            title: entry.title.clone(),
            summary: entry.summary.clone(),
            tags: entry.tags.clone(),
            highlight: entry.highlight,
            language: entry.language.clone(),
            entry_file: entry.entry.clone(),
            closure: entry.closure.clone(),
            deps: entry.deps.clone(),
            license: entry.license.clone().unwrap_or_default(),
            source: entry.source.clone(),
            notes: entry.notes.clone(),
            lines: entry.lines,
            tests: entry.tests,
            file_count: entry.file_count,
            bytes: entry.bytes,
            scrap_path: entry.scrap_path.clone(),
            build: self.build_info(entry),
        }
    }

    /// The deterministic payload identity: SHA-256 over the sorted `path:sha256\n` manifest.
    #[must_use]
    pub fn payload_summary(entry: &model::Entry) -> model::PayloadSummary {
        payload_summary(entry)
    }

    /// Search with the old ranker, old facet semantics and the deliberate server-side sort.
    pub fn search(&self, request: &SearchRequest) -> Result<model::LibraryPage, LibraryError> {
        let query: String = request.query.chars().take(MAX_QUERY_CHARS).collect();
        let kind = request.kind.trim();
        let category = request.category.trim();
        let build = request.build.trim();
        if !kind.is_empty() && !model::KINDS.contains(&kind) {
            return Err(LibraryError::InvalidPath(format!(
                "kind must be crate, part or doc (got {kind:?})"
            )));
        }
        if !build.is_empty() && !model::BUILD_STATES.contains(&build) {
            return Err(LibraryError::InvalidPath(format!(
                "unknown build filter {build:?}"
            )));
        }
        let sort = match request.sort.as_str() {
            "" | "relevance" => "relevance",
            "title" | "id" | "kind" | "status" => request.sort.as_str(),
            other => {
                return Err(LibraryError::InvalidPath(format!(
                    "unknown sort key {other:?}"
                )));
            }
        };
        let offset = request.offset.min(MAX_OFFSET);
        let limit = request.limit.clamp(1, MAX_LIMIT);

        let ranked = if query.is_empty() {
            rank::rank_empty(
                &self
                    .raw
                    .entries
                    .iter()
                    .map(|entry| entry.highlight)
                    .collect::<Vec<_>>(),
                &self.ids,
            )
        } else {
            rank::rank(&query, &self.fields, &self.ids)
        };
        let filtered: Vec<&rank::Ranked> = ranked
            .iter()
            .filter(|row| {
                let entry = &self.raw.entries[row.index];
                if !kind.is_empty() && entry.kind != kind {
                    return false;
                }
                if !category.is_empty() && entry.category != category {
                    return false;
                }
                if !build.is_empty() && self.build_infos[row.index].status != build {
                    return false;
                }
                true
            })
            .collect();

        // Facets and counts are computed over the **filtered** set (old semantics).
        let mut kind_counts: BTreeMap<String, u64> = BTreeMap::new();
        let mut category_counts: BTreeMap<String, u64> = BTreeMap::new();
        let mut build_counts: BTreeMap<String, u64> = BTreeMap::new();
        for row in &filtered {
            let entry = &self.raw.entries[row.index];
            *kind_counts.entry(entry.kind.clone()).or_insert(0) += 1;
            let category = if entry.category.is_empty() {
                "uncategorised".to_string()
            } else {
                entry.category.clone()
            };
            *category_counts.entry(category).or_insert(0) += 1;
            *build_counts
                .entry(self.build_infos[row.index].status.clone())
                .or_insert(0) += 1;
        }

        let mut ordered: Vec<&rank::Ranked> = filtered.clone();
        match sort {
            "relevance" => {}
            "title" => ordered.sort_by(|left, right| {
                let left_title = self.raw.entries[left.index].title.to_ascii_lowercase();
                let right_title = self.raw.entries[right.index].title.to_ascii_lowercase();
                left_title.cmp(&right_title).then_with(|| {
                    self.raw.entries[left.index]
                        .id
                        .cmp(&self.raw.entries[right.index].id)
                })
            }),
            "id" => ordered.sort_by(|left, right| {
                self.raw.entries[left.index]
                    .id
                    .cmp(&self.raw.entries[right.index].id)
            }),
            "kind" => ordered.sort_by(|left, right| {
                let left_kind = &self.raw.entries[left.index].kind;
                let right_kind = &self.raw.entries[right.index].kind;
                left_kind.cmp(right_kind).then_with(|| {
                    self.raw.entries[left.index]
                        .id
                        .cmp(&self.raw.entries[right.index].id)
                })
            }),
            "status" => ordered.sort_by(|left, right| {
                let left_status = &self.build_infos[left.index].status;
                let right_status = &self.build_infos[right.index].status;
                left_status.cmp(right_status).then_with(|| {
                    self.raw.entries[left.index]
                        .id
                        .cmp(&self.raw.entries[right.index].id)
                })
            }),
            _ => {}
        }

        let total = ordered.len();
        let page: Vec<&rank::Ranked> = ordered.iter().skip(offset).take(limit).copied().collect();
        let entries: Vec<model::SearchRow> = page
            .iter()
            .map(|row| {
                let entry = &self.raw.entries[row.index];
                let info = &self.build_infos[row.index];
                model::SearchRow {
                    id: entry.id.clone(),
                    kind: entry.kind.clone(),
                    category: entry.category.clone(),
                    title: entry.title.clone(),
                    summary: entry.summary.clone(),
                    tags: entry.tags.clone(),
                    highlight: entry.highlight,
                    language: entry.language.clone(),
                    license: entry.license.clone().unwrap_or_default(),
                    build: info.status.clone(),
                    build_checked_at: info.checked_at.clone(),
                    closure_size: entry.closure.len(),
                    file_count: entry.file_count,
                    lines: entry.lines,
                    score: rank::round_score(row.score),
                    matched: row.matched.clone(),
                }
            })
            .collect();

        let mut counts_kind = BTreeMap::new();
        for value in model::KINDS {
            counts_kind.insert(
                value.to_string(),
                kind_counts.get(value).copied().unwrap_or(0),
            );
        }
        let mut counts_category = BTreeMap::new();
        for name in &self.categories {
            counts_category.insert(
                name.clone(),
                category_counts.get(name).copied().unwrap_or(0),
            );
        }
        let mut counts_build = BTreeMap::new();
        for value in model::BUILD_STATES {
            counts_build.insert(
                value.to_string(),
                build_counts.get(value).copied().unwrap_or(0),
            );
        }
        let facets = model::Facets {
            kinds: model::KINDS
                .iter()
                .map(|value| model::Facet {
                    value: (*value).to_string(),
                    count: kind_counts.get(*value).copied().unwrap_or(0),
                })
                .collect(),
            categories: self
                .categories
                .iter()
                .map(|name| model::Facet {
                    value: name.clone(),
                    count: category_counts.get(name).copied().unwrap_or(0),
                })
                .collect(),
            builds: model::BUILD_STATES
                .iter()
                .map(|value| model::Facet {
                    value: (*value).to_string(),
                    count: build_counts.get(*value).copied().unwrap_or(0),
                })
                .collect(),
        };
        Ok(model::LibraryPage {
            query,
            total,
            returned: entries.len(),
            offset,
            limit,
            has_more: offset + entries.len() < total,
            sort: sort.to_string(),
            counts: model::SearchCounts {
                kind: counts_kind,
                category: counts_category,
                build: counts_build,
            },
            facets,
            entries,
        })
    }

    /// The format matrix filtered by the old substring semantics.
    #[must_use]
    pub fn search_formats(&self, query: &str) -> model::Formats {
        let trimmed = query.trim().to_ascii_lowercase();
        let terms = format_terms(&trimmed);
        let rows: Vec<model::FormatRow> = if trimmed.is_empty() || terms.is_empty() {
            self.formats.rows.clone()
        } else {
            self.formats
                .rows
                .iter()
                .filter(|row| {
                    let haystack = format!(
                        "{} {} {} {}",
                        row.crate_name, row.group, row.formats, row.access
                    )
                    .to_ascii_lowercase();
                    terms.iter().all(|term| haystack.contains(term))
                })
                .cloned()
                .collect()
        };
        let mut counts = model::FormatsCounts::default();
        for row in &rows {
            *counts.access.entry(row.access.clone()).or_insert(0) += 1;
            *counts.build.entry(row.build.clone()).or_insert(0) += 1;
            *counts.group.entry(row.group.clone()).or_insert(0) += 1;
        }
        model::Formats {
            query: trimmed,
            total: rows.len(),
            rows,
            groups: self.formats.groups.clone(),
            counts,
        }
    }
}

fn validate_entry(root: &LibraryRoot, entry: &model::Entry) -> Result<(), LibraryError> {
    // The old engine's refusal rule for ids, applied to the data itself.
    if !valid_scrap_id(&entry.id) {
        return Err(LibraryError::Unsupported(format!(
            "invalid catalog id {:?}",
            entry.id
        )));
    }
    if !model::KINDS.contains(&entry.kind.as_str()) {
        return Err(LibraryError::Unsupported(format!(
            "{}: kind {:?} is not crate/part/doc",
            entry.id, entry.kind
        )));
    }
    if entry.category.is_empty() {
        return Err(LibraryError::Unsupported(format!(
            "{}: empty category",
            entry.id
        )));
    }
    let scrap_relative = paths::normalize(&entry.scrap_path)
        .map_err(|error| LibraryError::Unsupported(format!("{}: scrap_path: {error}", entry.id)))?;
    let scrap_dir = paths::join_under(root.path(), &scrap_relative)
        .map_err(|error| LibraryError::Unsupported(format!("{}: scrap_path: {error}", entry.id)))?;
    if !scrap_dir.is_dir() {
        return Err(LibraryError::Unreadable(format!(
            "{}: scrap directory {} is missing",
            entry.id,
            scrap_dir.display()
        )));
    }
    if entry.file_count != entry.files.len() as u64 {
        return Err(LibraryError::Unsupported(format!(
            "{}: file_count {} != {} records",
            entry.id,
            entry.file_count,
            entry.files.len()
        )));
    }
    for file in &entry.files {
        let normalized = paths::normalize(&file.path).map_err(|error| {
            LibraryError::Unsupported(format!(
                "{}: payload path {:?}: {error}",
                entry.id, file.path
            ))
        })?;
        if !normalized.starts_with("payload/") {
            return Err(LibraryError::Unsupported(format!(
                "{}: payload path {:?} is outside payload/",
                entry.id, file.path
            )));
        }
        if file.sha256.len() != 64 || !file.sha256.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(LibraryError::Unsupported(format!(
                "{}: malformed payload hash for {}",
                entry.id, normalized
            )));
        }
        let joined = paths::join_under(&scrap_dir, &normalized).map_err(|error| {
            LibraryError::Unsupported(format!(
                "{}: payload path {}: {error}",
                entry.id, normalized
            ))
        })?;
        if !paths::descends_from(&scrap_dir, &joined) {
            return Err(LibraryError::Unsupported(format!(
                "{}: payload path {} escapes its scrap",
                entry.id, normalized
            )));
        }
    }
    // Licence evidence: a recorded expression and file-backed evidence; NOASSERTION only with a
    // non-empty note; an unbacked permissive claim is an error (the old audit rule).
    let license = entry.license.as_deref().unwrap_or("").trim();
    if license.is_empty() {
        return Err(LibraryError::Unsupported(format!(
            "{}: no licence recorded",
            entry.id
        )));
    }
    if crate::spdx::is_noassertion(license) {
        if entry
            .license_note
            .as_deref()
            .unwrap_or("")
            .trim()
            .is_empty()
        {
            return Err(LibraryError::Unsupported(format!(
                "{}: NOASSERTION without a license_note",
                entry.id
            )));
        }
    } else {
        let evidence = entry.license_evidence.as_ref().ok_or_else(|| {
            LibraryError::Unsupported(format!("{}: licence claim without evidence", entry.id))
        })?;
        validate_evidence(entry, evidence, license)?;
    }
    Ok(())
}

fn validate_evidence(
    entry: &model::Entry,
    evidence: &model::LicenseEvidence,
    license: &str,
) -> Result<(), LibraryError> {
    if evidence.scope == "override" {
        if evidence.reason.as_deref().unwrap_or("").trim().is_empty() {
            return Err(LibraryError::Unsupported(format!(
                "{}: licence override without a reason",
                entry.id
            )));
        }
        return Ok(());
    }
    if evidence.files.is_empty() {
        return Err(LibraryError::Unsupported(format!(
            "{}: licence evidence lists no files",
            entry.id
        )));
    }
    let mut atoms: Vec<String> = Vec::new();
    let mut spdx_files = 0usize;
    for record in &evidence.files {
        let normalized = paths::normalize(&record.path).map_err(|error| {
            LibraryError::Unsupported(format!(
                "{}: licence evidence path {:?}: {error}",
                entry.id, record.path
            ))
        })?;
        if !normalized.starts_with("LICENSE")
            && !normalized.starts_with("LICENCE")
            && !normalized.starts_with("COPYING")
        {
            return Err(LibraryError::Unsupported(format!(
                "{}: licence evidence is not a LICENCE/COPYING file: {normalized}",
                entry.id
            )));
        }
        if record.sha256.len() != 64 || !record.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(LibraryError::Unsupported(format!(
                "{}: malformed licence evidence hash for {normalized}",
                entry.id
            )));
        }
        if record.spdx.trim().is_empty() {
            // The old policy only requires that *some* evidence file carries an SPDX value; a
            // brand/notice file (e.g. `LICENSE-brand.txt`) is legitimate evidence without one.
            continue;
        }
        spdx_files += 1;
        atoms.extend(expression_atoms(&record.spdx));
    }
    if spdx_files == 0 {
        return Err(LibraryError::Unsupported(format!(
            "{}: no licence evidence file carries an SPDX value",
            entry.id
        )));
    }
    let claimed = expression_atoms(license);
    if claimed.is_empty() {
        return Err(LibraryError::Unsupported(format!(
            "{}: unparseable licence expression {license:?}",
            entry.id
        )));
    }
    if !claimed.iter().all(|atom| atoms.contains(atom)) {
        return Err(LibraryError::Unsupported(format!(
            "{}: licence {license:?} is not backed by its evidence files",
            entry.id
        )));
    }
    for payload_relative in &evidence.payload_licence_files {
        let normalized = paths::normalize(payload_relative).map_err(|error| {
            LibraryError::Unsupported(format!(
                "{}: payload licence path {:?}: {error}",
                entry.id, payload_relative
            ))
        })?;
        if !normalized.starts_with("payload/") {
            return Err(LibraryError::Unsupported(format!(
                "{}: payload licence path {normalized} is outside payload/",
                entry.id
            )));
        }
    }
    Ok(())
}

fn expression_atoms(expression: &str) -> Vec<String> {
    let Ok(parsed) = crate::spdx::parse(expression) else {
        return Vec::new();
    };
    fn walk(expression: &crate::spdx::Expr, out: &mut Vec<String>) {
        match expression {
            crate::spdx::Expr::Licence { id, .. } => out.push(id.clone()),
            crate::spdx::Expr::With { licence, .. } => walk(licence, out),
            crate::spdx::Expr::And(left, right) | crate::spdx::Expr::Or(left, right) => {
                walk(left, out);
                walk(right, out);
            }
        }
    }
    let mut atoms = Vec::new();
    walk(&parsed, &mut atoms);
    atoms.sort();
    atoms.dedup();
    atoms
}

fn validate_counts(raw: &model::Catalog) -> Result<(), LibraryError> {
    if raw.stats.scraps != raw.entries.len() as u64 {
        return Err(LibraryError::Unsupported(format!(
            "stats.scraps {} != {} entries",
            raw.stats.scraps,
            raw.entries.len()
        )));
    }
    let files: u64 = raw.entries.iter().map(|entry| entry.file_count).sum();
    let bytes: u64 = raw.entries.iter().map(|entry| entry.bytes).sum();
    if raw.stats.files != 0 && raw.stats.files != files {
        return Err(LibraryError::Unsupported(format!(
            "stats.files {} != {files} payload files",
            raw.stats.files
        )));
    }
    if raw.stats.bytes != 0 && raw.stats.bytes != bytes {
        return Err(LibraryError::Unsupported(format!(
            "stats.bytes {} != {bytes} payload bytes",
            raw.stats.bytes
        )));
    }
    for kind in model::KINDS {
        let expected = raw
            .stats
            .by_kind
            .get(kind)
            .map(|bucket| bucket.scraps)
            .unwrap_or(0);
        let actual = raw
            .entries
            .iter()
            .filter(|entry| entry.kind == kind)
            .count() as u64;
        if expected != 0 && expected != actual {
            return Err(LibraryError::Unsupported(format!(
                "stats.by_kind.{kind} {expected} != {actual}"
            )));
        }
    }
    Ok(())
}

/// True when an id matches the old engine's refusal rule.
#[must_use]
pub fn valid_scrap_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > 80 {
        return false;
    }
    if !(bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit()) {
        return false;
    }
    bytes.iter().all(|byte| {
        byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'_' | b'-')
    })
}

fn build_info(
    entry: &model::Entry,
    buildability: &BTreeMap<String, model::BuildRecord>,
) -> model::BuildInfo {
    if entry.kind != "crate" {
        return model::BuildInfo::not_applicable();
    }
    let Some(record) = buildability.get(&entry.id) else {
        return model::BuildInfo::unverified();
    };
    let status = if model::BUILD_STATES.contains(&record.status.as_str()) {
        record.status.clone()
    } else {
        "unverified".to_string()
    };
    model::BuildInfo {
        status,
        checked_at: record.checked_at.clone(),
        rc: record.rc,
    }
}

fn payload_summary(entry: &model::Entry) -> model::PayloadSummary {
    let mut manifest: Vec<(String, String)> = entry
        .files
        .iter()
        .map(|file| (file.path.replace('\\', "/"), file.sha256.clone()))
        .collect();
    manifest.sort();
    let example = manifest
        .iter()
        .find(|(path, _)| {
            let lower = path.to_ascii_lowercase();
            lower
                .split('/')
                .any(|segment| segment == "examples" || segment == "example")
                || lower.starts_with("examples/")
        })
        .map(|(path, _)| path.clone());
    let test_file = manifest
        .iter()
        .find(|(path, _)| {
            let lower = path.to_ascii_lowercase();
            let name = lower.rsplit('/').next().unwrap_or("");
            lower.contains("/tests/")
                || name.ends_with("_test.rs")
                || name.ends_with("_tests.rs")
                || name == "tests.rs"
                || name == "test.rs"
        })
        .map(|(path, _)| path.clone());
    let hash = if manifest.is_empty() {
        None
    } else {
        let mut bytes = String::new();
        for (path, sha) in &manifest {
            bytes.push_str(path);
            bytes.push(':');
            bytes.push_str(sha);
            bytes.push('\n');
        }
        Some(crate::root::sha256_hex(bytes.as_bytes()))
    };
    model::PayloadSummary {
        hash,
        files: manifest.len(),
        bytes: entry.bytes,
        example_file: example,
        test_file,
    }
}

fn category_order(entries: &[model::Entry]) -> Vec<String> {
    let mut order: Vec<(String, u64, usize)> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for entry in entries {
        let category = if entry.category.is_empty() {
            "uncategorised".to_string()
        } else {
            entry.category.clone()
        };
        match index.get(&category).copied() {
            Some(position) => order[position].1 += 1,
            None => {
                index.insert(category.clone(), order.len());
                order.push((category, 1, order.len()));
            }
        }
    }
    order.sort_by(|left, right| right.1.cmp(&left.1).then(left.2.cmp(&right.2)));
    order.into_iter().map(|(name, _, _)| name).collect()
}

fn licence_summary(entries: &[model::Entry]) -> model::LicenceSummary {
    let mut counts: BTreeMap<String, u64> = BTreeMap::new();
    let mut backed = 0u64;
    for entry in entries {
        let license = entry
            .license
            .clone()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "unspecified".to_string());
        if crate::spdx::is_noassertion(&license) {
            // not backed
        } else {
            backed += 1;
        }
        *counts.entry(license).or_insert(0) += 1;
    }
    let mut ordered: Vec<(String, u64)> = counts.into_iter().collect();
    ordered.sort_by(|left, right| right.1.cmp(&left.1).then(left.0.cmp(&right.0)));
    let noassertion = ordered
        .iter()
        .find(|(name, _)| name == crate::spdx::NOASSERTION)
        .map(|(_, count)| *count)
        .unwrap_or(0);
    model::LicenceSummary {
        backed,
        noassertion,
        distinct: ordered.len() as u64,
        top: ordered
            .into_iter()
            .take(6)
            .map(|(license, count)| model::LicenceCount { license, count })
            .collect(),
    }
}

/// Parse the claims ledger table (`| \`id\` | claim | status | evidence |`).
pub fn parse_claims(
    text: &str,
    rechecked: Vec<String>,
) -> Result<model::ClaimsLedger, LibraryError> {
    if text.trim().is_empty() {
        return Err(LibraryError::Unreadable(
            "docs/claims.md is empty or missing".to_string(),
        ));
    }
    let mut generated_at = String::new();
    let mut claims = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Generated:") {
            generated_at = rest.trim().to_string();
            continue;
        }
        if !trimmed.starts_with('|') || !trimmed.ends_with('|') {
            continue;
        }
        let cells: Vec<&str> = trimmed[1..trimmed.len() - 1]
            .split('|')
            .map(str::trim)
            .collect();
        if cells.len() < 4 {
            continue;
        }
        let id = cells[0].trim_matches('`').trim();
        if id.is_empty()
            || id
                .chars()
                .all(|character| character == '-' || character == ':' || character.is_whitespace())
            || id.eq_ignore_ascii_case("id")
        {
            continue;
        }
        if !id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        {
            continue;
        }
        claims.push(model::Claim {
            id: id.to_string(),
            claim: cells[1].to_string(),
            status: cells[2].to_string(),
            evidence: cells[3].to_string(),
        });
    }
    if claims.is_empty() {
        return Err(LibraryError::Unreadable(
            "docs/claims.md has no claim rows".to_string(),
        ));
    }
    Ok(model::ClaimsLedger {
        generated_at,
        claims,
        rechecked,
    })
}

/// Parse `ATTRIBUTION.md` and cross-check it against the catalog.
pub fn parse_attribution(
    text: &str,
    entries: &[model::Entry],
) -> Result<model::Attribution, LibraryError> {
    let mut repositories = Vec::new();
    let mut noassertion = Vec::new();
    let mut in_noassertion_section = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("## ") {
            in_noassertion_section = trimmed.to_ascii_lowercase().contains("no licence");
            continue;
        }
        if in_noassertion_section {
            if let Some(rest) = trimmed.strip_prefix("- `") {
                if let Some((id, after)) = rest.split_once('`') {
                    let after = after.trim();
                    let after = after.strip_prefix('(').unwrap_or(after);
                    let (repo, note) = match after.split_once(')') {
                        Some((repo, note)) => (
                            repo.trim()
                                .trim_start_matches('`')
                                .trim_end_matches('`')
                                .trim()
                                .trim_start_matches("storytold/")
                                .to_string(),
                            note.trim().trim_start_matches('—').trim().to_string(),
                        ),
                        None => (String::new(), after.to_string()),
                    };
                    noassertion.push(model::NoAssertionRow {
                        id: id.trim().to_string(),
                        repo: repo.trim_start_matches("storytold/").to_string(),
                        note,
                    });
                }
                continue;
            }
            continue;
        }
        if !trimmed.starts_with("| [") {
            continue;
        }
        let cells: Vec<&str> = trimmed[1..trimmed.len() - 1]
            .split('|')
            .map(str::trim)
            .collect();
        if cells.len() < 4 {
            continue;
        }
        let repo_cell = cells[0];
        let repo = if let Some(start) = repo_cell.find('[') {
            let rest = &repo_cell[start + 1..];
            match rest.split_once(']') {
                Some((label, _)) => label
                    .trim()
                    .trim_matches('`')
                    .trim()
                    .trim_start_matches("storytold/")
                    .to_string(),
                None => continue,
            }
        } else {
            continue;
        };
        if repo == "Repository" {
            continue;
        }
        let commit = cells[1].trim_matches('`').trim().to_string();
        let scraps = cells[2].parse::<u64>().unwrap_or(0);
        repositories.push(model::AttributionRow {
            repo,
            commit,
            scraps,
            licenses: cells[3].to_string(),
        });
    }
    repositories.sort_by(|left, right| left.repo.cmp(&right.repo));
    // Cross-check: every catalog source repository appears, and the scrap counts agree.
    let mut catalog_repos: BTreeMap<String, u64> = BTreeMap::new();
    for entry in entries {
        *catalog_repos.entry(entry.source.repo.clone()).or_insert(0) += 1;
    }
    for row in &repositories {
        let recorded = catalog_repos.get(&row.repo).copied();
        if recorded.is_none_or(|count| count != row.scraps) {
            return Err(LibraryError::Unsupported(format!(
                "ATTRIBUTION.md row {} says {} scraps; catalog says {}",
                row.repo,
                row.scraps,
                recorded.map_or_else(|| "none".to_string(), |count| count.to_string())
            )));
        }
    }
    if repositories.len() != catalog_repos.len() {
        return Err(LibraryError::Unsupported(format!(
            "ATTRIBUTION.md lists {} repositories; the catalog has {}",
            repositories.len(),
            catalog_repos.len()
        )));
    }
    // The six NOASSERTION records are the catalog's, with their verbatim notes.
    let mut expected_noassertion: Vec<&model::Entry> = entries
        .iter()
        .filter(|entry| entry.license.as_deref() == Some(crate::spdx::NOASSERTION))
        .collect();
    if noassertion.len() != expected_noassertion.len() {
        return Err(LibraryError::Unsupported(format!(
            "ATTRIBUTION.md lists {} NOASSERTION records; the catalog has {}",
            noassertion.len(),
            expected_noassertion.len()
        )));
    }
    expected_noassertion.sort_by(|left, right| left.id.cmp(&right.id));
    noassertion.sort_by(|left, right| left.id.cmp(&right.id));
    for (row, entry) in noassertion.iter().zip(expected_noassertion.iter()) {
        if row.id != entry.id {
            return Err(LibraryError::Unsupported(format!(
                "ATTRIBUTION.md NOASSERTION id {} does not match catalog id {}",
                row.id, entry.id
            )));
        }
        let note = entry.license_note.clone().unwrap_or_default();
        if !row.note.is_empty()
            && !note.is_empty()
            && !note.contains(row.note.trim())
            && !row.note.trim().is_empty()
        {
            // The bullet's note is the catalog note verbatim; a mismatch is a drift signal.
            return Err(LibraryError::Unsupported(format!(
                "ATTRIBUTION.md note for {} differs from the catalog",
                row.id
            )));
        }
    }
    Ok(model::Attribution {
        repositories,
        noassertion,
        licence_files: Vec::new(),
    })
}

fn parse_bundles(
    root: &LibraryRoot,
    by_id: &HashMap<String, usize>,
    entries: &[model::Entry],
) -> Result<Vec<model::Bundle>, LibraryError> {
    #[derive(serde::Deserialize)]
    struct RawBundle {
        #[serde(default)]
        id: String,
        #[serde(default)]
        title: String,
        #[serde(default)]
        description: String,
        #[serde(default)]
        picks: Vec<String>,
        #[serde(default)]
        notes: Vec<String>,
    }
    let mut bundles = Vec::new();
    for (name, bytes) in root.bundles() {
        let raw: RawBundle = serde_json::from_slice(bytes)
            .map_err(|error| LibraryError::Unreadable(format!("bundles/{name}.json: {error}")))?;
        let picks: Vec<model::BundlePick> = raw
            .picks
            .iter()
            .map(|id| match by_id.get(id).copied() {
                Some(index) => {
                    let entry = &entries[index];
                    model::BundlePick {
                        id: id.clone(),
                        resolved: true,
                        title: Some(entry.title.clone()),
                        kind: Some(entry.kind.clone()),
                        license: entry.license.clone(),
                    }
                }
                None => model::BundlePick {
                    id: id.clone(),
                    resolved: false,
                    title: None,
                    kind: None,
                    license: None,
                },
            })
            .collect();
        let known = picks.iter().filter(|pick| pick.resolved).count();
        bundles.push(model::Bundle {
            id: if raw.id.is_empty() {
                name.clone()
            } else {
                raw.id
            },
            title: if raw.title.is_empty() {
                name.clone()
            } else {
                raw.title
            },
            description: raw.description,
            notes: raw.notes,
            pick_count: picks.len(),
            known_pick_count: known,
            picks,
        });
    }
    Ok(bundles)
}

fn parse_formats(text: &str) -> model::Formats {
    let mut rows = Vec::new();
    for line in text.lines() {
        if !line.starts_with("| `") {
            continue;
        }
        let cells: Vec<&str> = line
            .trim()
            .trim_matches('|')
            .split('|')
            .map(str::trim)
            .collect();
        if cells.len() < 7 {
            continue;
        }
        rows.push(model::FormatRow {
            crate_name: cells[0].trim_matches('`').to_string(),
            group: cells[1].to_string(),
            formats: cells[2].to_string(),
            access: cells[3].to_string(),
            apps: cells[4].parse().unwrap_or(0),
            lines: cells[5].replace(',', "").parse().unwrap_or(0),
            build: cells[6].to_string(),
        });
    }
    let mut group_order: Vec<String> = Vec::new();
    let mut group_counts: HashMap<String, u64> = HashMap::new();
    for row in &rows {
        if !group_counts.contains_key(&row.group) {
            group_order.push(row.group.clone());
        }
        *group_counts.entry(row.group.clone()).or_insert(0) += 1;
    }
    let mut groups: Vec<(String, u64, usize)> = group_order
        .iter()
        .enumerate()
        .map(|(index, name)| {
            (
                name.clone(),
                group_counts.get(name).copied().unwrap_or(0),
                index,
            )
        })
        .collect();
    groups.sort_by(|left, right| right.1.cmp(&left.1).then(left.2.cmp(&right.2)));
    let mut counts = model::FormatsCounts::default();
    for row in &rows {
        *counts.access.entry(row.access.clone()).or_insert(0) += 1;
        *counts.build.entry(row.build.clone()).or_insert(0) += 1;
        *counts.group.entry(row.group.clone()).or_insert(0) += 1;
    }
    model::Formats {
        query: String::new(),
        total: rows.len(),
        rows,
        groups: groups.into_iter().map(|(name, _, _)| name).collect(),
        counts,
    }
}

fn format_terms(query: &str) -> Vec<String> {
    let mut terms = Vec::new();
    let mut current = String::new();
    for character in query.chars() {
        if character.is_ascii_alphanumeric() || matches!(character, '.' | '+' | '#') {
            current.push(character);
        } else if !current.is_empty() {
            terms.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        terms.push(current);
    }
    terms
}

#[cfg(test)]
mod tests {
    use super::{parse_attribution, parse_claims, parse_formats, valid_scrap_id};
    use crate::model::Entry;

    #[test]
    fn ids_match_the_old_refusal_rule() {
        for id in ["craft-aaf", "agent-question-inbox", "a", "craft-3d"] {
            assert!(valid_scrap_id(id), "{id}");
        }
        for id in [
            "",
            "Craft",
            " craft",
            ".hidden",
            "-start",
            "with space",
            &"a".repeat(81),
        ] {
            assert!(!valid_scrap_id(id), "{id:?}");
        }
    }

    #[test]
    fn the_claims_table_parses_rows_and_generated_at() {
        let text = "# Claims ledger\n\nGenerated: 2026-12-02T10:24:45+00:00\n\n\
                    | id | claim | status | evidence |\n| --- | --- | --- | --- |\n\
                    | `counts` | Catalog has 322 entries. | pass | catalog stats |\n\
                    | `hashes` | Every payload file matches. | pass | verify |\n";
        let ledger = parse_claims(text, vec!["counts".to_string()]).expect("parse");
        assert_eq!(ledger.generated_at, "2026-12-02T10:24:45+00:00");
        assert_eq!(ledger.claims.len(), 2);
        assert_eq!(ledger.claims[0].id, "counts");
        assert_eq!(ledger.claims[1].status, "pass");
        assert_eq!(ledger.rechecked, vec!["counts"]);
    }

    #[test]
    fn the_format_matrix_parses_seven_columns() {
        let text = "| crate | group | formats | access | apps | lines | build |\n\
                    | --- | --- | --- | --- | --- | --- | --- |\n\
                    | `craft-aaf` | parsers | .aaf, .omf | read+write | 2 | 5,879 | pass |\n\
                    | `craft-aep` | parsers | .aep | read | 1 | 17,496 | pass |\n";
        let formats = parse_formats(text);
        assert_eq!(formats.rows.len(), 2);
        assert_eq!(formats.rows[0].crate_name, "craft-aaf");
        assert_eq!(formats.rows[0].lines, 5879);
        assert_eq!(formats.groups, vec!["parsers"]);
    }

    fn entry(id: &str, repo: &str, license: &str) -> Entry {
        Entry {
            id: id.to_string(),
            kind: "crate".to_string(),
            category: "parsers".to_string(),
            title: id.to_string(),
            summary: String::new(),
            package: None,
            dir: None,
            tags: Vec::new(),
            closure: Vec::new(),
            deps: Vec::new(),
            highlight: false,
            language: None,
            entry: None,
            license: Some(license.to_string()),
            license_note: if license == "NOASSERTION" {
                Some("no licence file".to_string())
            } else {
                None
            },
            license_evidence: None,
            notes: String::new(),
            lines: 0,
            tests: 0,
            file_count: 0,
            bytes: 0,
            scrap_path: format!("scraps/crate/{id}"),
            source: crate::model::Source {
                repo: repo.to_string(),
                commit: "deadbeef".to_string(),
                paths: Vec::new(),
                url: None,
            },
            files: Vec::new(),
            build: None,
        }
    }

    #[test]
    fn attribution_must_agree_with_the_catalog() {
        let text = "| Repository | Commit | Scraps | Recorded licence(s) |\n\
                    | --- | --- | --- | --- |\n\
                    | [`storytold/craft-libs`](https://x) | `abc` | 2 | MIT OR Apache-2.0 |\n";
        let entries = vec![
            entry("a", "craft-libs", "MIT OR Apache-2.0"),
            entry("b", "craft-libs", "MIT OR Apache-2.0"),
        ];
        let attribution = parse_attribution(text, &entries).expect("parse");
        assert_eq!(attribution.repositories.len(), 1);
        assert_eq!(attribution.repositories[0].repo, "craft-libs");
        assert_eq!(attribution.repositories[0].scraps, 2);

        let wrong = "| Repository | Commit | Scraps | Recorded licence(s) |\n\
                     | --- | --- | --- | --- |\n\
                     | [`storytold/craft-libs`](https://x) | `abc` | 1 | MIT OR Apache-2.0 |\n";
        assert!(parse_attribution(wrong, &entries).is_err());
    }
}
