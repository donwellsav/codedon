/**
 * The library view-models (phase B1).
 *
 * These types mirror the `/v1/library` wire shapes the shell proxies; they are view-model types,
 * never a second source of rules. The rules live in the engine and its library consumer: the
 * ranker, the facet counts, the licence gate and the report coverage are all decided there.
 *
 * What this module owns:
 *  - the pager derived from the **observed** page size (the old engine's page-local bug is not
 *    reintroduced; research §5.4);
 *  - the compare tray rows (6 fields, 2–3 records);
 *  - the record view's identity/provenance rows;
 *  - matched-term highlighting using the server's `matched[]` terms, never re-tokenised here;
 *  - honest labels: `recorded` vs `re-checked`, evidence bands as evidence.
 */

export interface LibraryFacet {
  value: string;
  count: number;
}

export interface LibraryFacets {
  kinds: LibraryFacet[];
  categories: LibraryFacet[];
  builds: LibraryFacet[];
}

export interface LibraryCounts {
  kind: Record<string, number>;
  category: Record<string, number>;
  build: Record<string, number>;
}

export interface LibraryEntryRow {
  id: string;
  kind: string;
  category: string;
  title: string;
  summary: string;
  tags: string[];
  highlight: boolean;
  language?: string;
  license: string;
  build: string;
  build_checked_at?: string;
  closure_size: number;
  file_count: number;
  lines: number;
  score: number;
  matched: string[];
}

export interface LibrarySearchResponse {
  query: string;
  total: number;
  returned: number;
  offset: number;
  limit: number;
  has_more: boolean;
  sort: string;
  counts: LibraryCounts;
  facets: LibraryFacets;
  entries: LibraryEntryRow[];
}

export interface LibrarySearchQuery {
  q?: string;
  kind?: string;
  category?: string;
  build?: string;
  sort?: string;
  offset?: number;
  limit?: number;
}

/** `GET /v1/library/entries/{id}/context` query. */
export interface LibraryContextQuery {
  max_bytes?: number;
}

/** `GET /v1/library/evidence` query (comma-separated ids). */
export interface LibraryEvidenceQuery {
  ids?: string;
}

/** `GET /v1/library/formats` query. */
export interface LibraryFormatsQuery {
  q?: string;
}

/** `POST /v1/library/licence-bundle` request. */
export interface LibraryLicenceBundleRequest {
  workspace: string;
  path: string;
  ids: string[];
}

export interface LibraryBuildInfo {
  status: string;
  checked_at?: string;
  rc?: number;
}

export interface LibrarySource {
  repo: string;
  commit: string;
  paths: string[];
  url?: string;
}

export interface LibraryLicenseEvidence {
  scope: string;
  files: { path: string; sha256: string; spdx: string }[];
  payload_licence_files: string[];
  reason?: string;
}

export interface LibraryClosureMember {
  package: string;
  id?: string;
  title?: string;
  kind?: string;
  build?: string;
  resolved: boolean;
}

export interface LibraryRisk {
  score: number;
  band: string;
  unsafe_blocks: number;
  panic_family: number;
  lines: number;
  panic_per_kloc: number;
  doc_coverage: number;
  tests: number;
}

export interface LibraryLimitation {
  kind: string;
  text: string;
  file: string;
  line: number;
}

export interface LibraryLimitations {
  format: string;
  total: number;
  items: LibraryLimitation[];
}

export interface LibraryFriction {
  area: string;
  symptom: string;
  found_during: string;
  note?: string;
}

export interface LibraryPayloadSummary {
  hash?: string;
  files: number;
  bytes: number;
  example_file?: string;
  test_file?: string;
}

export interface LibraryPublicEntry {
  id: string;
  kind: string;
  package?: string;
  dir?: string;
  category: string;
  title: string;
  summary: string;
  tags: string[];
  highlight: boolean;
  language?: string;
  entry_file?: string;
  closure: string[];
  deps: string[];
  license: string;
  source: LibrarySource;
  notes: string;
  lines: number;
  tests: number;
  file_count: number;
  bytes: number;
  scrap_path: string;
  build: LibraryBuildInfo;
}

export interface LibraryRecordResponse {
  entry: LibraryPublicEntry;
  scrap_md?: string;
  scrap_md_available: boolean;
  scrap_md_truncated: boolean;
  closure: LibraryClosureMember[];
  license: string;
  license_note?: string;
  license_evidence?: LibraryLicenseEvidence;
  build: LibraryBuildInfo;
  source: LibrarySource;
  source_url?: string;
  risk?: LibraryRisk;
  limitations: LibraryLimitations;
  frictions: LibraryFriction[];
  payload: LibraryPayloadSummary;
  /** Real usage snippets from the generated usage/examples indexes (empty when none recorded). */
  snippets: LibrarySnippetView[];
  snippet_total: number;
  snippets_truncated: boolean;
}

/** One real call site or documentation example recorded for a record. */
export interface LibrarySnippetView {
  /** `call-site` (a real app call) or `example` (a recorded doc/README block). */
  kind: string;
  /** The app whose source contains the call site (empty for an example). */
  app: string;
  file: string;
  /** The recorded line (0 for an example block). */
  line: number;
  text: string;
  /** Where the text was recorded (`README`, `docs`, `doc-comment`; empty for a call site). */
  origin: string;
}

// ── extras (phase B1b): the old library's generated indexes ────────────────────────────────

/** `GET /v1/library/extras`. */
export interface LibraryExtrasResponse {
  extras: LibraryExtraView[];
}

/** One extras index's identity and availability. */
export interface LibraryExtraView {
  id: string;
  title: string;
  description: string;
  available: boolean;
  note?: string;
  columns: string[];
  rows: number;
}

/** `GET /v1/library/extras/{id}` query. */
export interface LibraryExtraQuery {
  q?: string;
  offset?: number;
  limit?: number;
}

/** `GET /v1/library/extras/{id}`. */
export interface LibraryExtraResponse {
  extra: LibraryExtraView;
  query: string;
  total: number;
  returned: number;
  offset: number;
  limit: number;
  has_more: boolean;
  rows: LibraryExtraRow[];
}

/** One extras row: values keyed by the view's column labels. */
export interface LibraryExtraRow {
  values: Record<string, string>;
}

export interface LibraryFileResponse {
  path: string;
  language: string;
  line_count: number;
  sha256: string;
  content: string;
  lines: string[];
  root: string;
}

export interface LibraryContextResponse {
  id: string;
  markdown: string;
  bytes: number;
  max_bytes: number;
  trimmed: string[];
  truncated: boolean;
}

export interface LibraryEvidencePick {
  id: string;
  risk_band?: string;
  risk_score?: number;
  limitation_total: number;
}

export interface LibraryEvidenceResponse {
  summary: { picks: number; with_limitations: number; high_risk: number };
  picks: LibraryEvidencePick[];
  unknown: string[];
}

export interface LibraryBundlePickView {
  id: string;
  resolved: boolean;
  title?: string;
  kind?: string;
  license?: string;
}

export interface LibraryBundleView {
  id: string;
  title: string;
  description: string;
  notes: string[];
  picks: LibraryBundlePickView[];
  pick_count: number;
  known_pick_count: number;
}

export interface LibraryBundlesResponse {
  bundles: LibraryBundleView[];
  total: number;
}

export interface LibraryFormatRow {
  crate_name: string;
  group: string;
  formats: string;
  access: string;
  apps: number;
  lines: number;
  build: string;
}

export interface LibraryFormatsResponse {
  query: string;
  total: number;
  rows: LibraryFormatRow[];
  groups: string[];
  counts: {
    access: Record<string, number>;
    build: Record<string, number>;
    group: Record<string, number>;
  };
}

export interface LibraryClaimView {
  id: string;
  claim: string;
  status: string;
  evidence: string;
}

export interface LibraryClaimsResponse {
  generated_at: string;
  claims: LibraryClaimView[];
  rechecked: string[];
}

export interface LibraryAttributionRow {
  repo: string;
  commit: string;
  scraps: number;
  licenses: string;
}

export interface LibraryNoAssertionRow {
  id: string;
  repo: string;
  note: string;
}

export interface LibraryAttributionResponse {
  repositories: LibraryAttributionRow[];
  noassertion: LibraryNoAssertionRow[];
  licence_files: string[];
}

export interface LibraryEntryCounts {
  total: number;
  crates: number;
  parts: number;
  docs: number;
  files: number;
  bytes: number;
}

export interface LibraryLicenceSummary {
  backed: number;
  noassertion: number;
  distinct: number;
  top: { license: string; count: number }[];
}

export interface LibraryVerifySummary {
  at: string;
  ok: boolean;
  files: number;
  problems: number;
  licence_files: number;
  catalog_digest: string;
  duration_ms: number;
}

export interface LibraryReportStatus {
  pdf_available: boolean;
  digest?: string;
  page_count?: number;
  typst_version?: string;
}

export interface LibraryStatusResponse {
  configured: boolean;
  root?: string;
  catalog_digest?: string;
  generated_at?: string;
  entries?: LibraryEntryCounts;
  licence?: LibraryLicenceSummary;
  last_verified?: LibraryVerifySummary;
  report?: LibraryReportStatus;
  detail?: string;
}

export interface LibraryVerifyResponse {
  ok: boolean;
  at: string;
  files: number;
  bytes: number;
  entries: number;
  licence_files: number;
  payload_licence_files: number;
  problems: string[];
  duration_ms: number;
  catalog_digest: string;
}

export interface LibraryLicenceDecision {
  permitted: boolean;
  expression: string;
  reason?: string;
  permitted_by: string[];
}

export interface LibraryCopyResponse {
  id: string;
  target: string;
  files: { path: string; sha256: string; bytes: number }[];
  file_count: number;
  bytes: number;
  licence: LibraryLicenceDecision;
  notice: string;
}

export interface LibraryLicenceBundleResponse {
  target: string;
  digest: string;
  bytes: number;
  ids: string[];
  files: number;
}

export type LibraryActivity = "library" | "record";

/** One compare-tray record with the six fields the old tray showed. */
export interface CompareRow {
  id: string;
  title: string;
  license: string;
  build: string;
  size: string;
  closure: string;
  evidence: string;
  best_for: string;
}

/** The page state derived from an observed page (never from the requested limit). */
export interface PagerState {
  page: number;
  pages: number;
  first: number;
  last: number;
  total: number;
  canPrevious: boolean;
  canNext: boolean;
}

/**
 * Derive the pager from the **observed** rows: the old engine clamped the limit, so using the
 * requested limit made later pages unreachable (the bug fixed in the old code, research §5.4).
 */
export function derivePager(response: LibrarySearchResponse): PagerState {
  const pageSize = Math.max(response.returned, 1);
  const page = Math.floor(response.offset / pageSize) + 1;
  const pages = Math.max(Math.ceil(response.total / pageSize), 1);
  return {
    page,
    pages,
    first: response.offset + (response.returned > 0 ? 1 : 0),
    last: response.offset + response.returned,
    total: response.total,
    canPrevious: response.offset > 0,
    canNext: response.has_more,
  };
}

/** Human size, as the old library rows showed (`1.3 MB`). */
export function formatBytes(bytes: number): string {
  if (bytes < 1024) {
    return `${bytes} B`;
  }
  const units = ["KB", "MB", "GB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value >= 10 ? value.toFixed(0) : value.toFixed(1)} ${units[unit]}`;
}

/** The compare row for one search row (the six documented fields). */
export function compareRow(row: LibraryEntryRow): CompareRow {
  return {
    id: row.id,
    title: row.title,
    license: row.license,
    build:
      row.build === "n/a"
        ? "n/a"
        : `${row.build}${row.build_checked_at ? ` · ${row.build_checked_at.slice(0, 10)}` : ""}`,
    size: formatBytes(row.lines > 0 ? row.lines * 40 : 0),
    closure: row.closure_size === 0 ? "none" : `${row.closure_size} crate(s)`,
    evidence: row.highlight ? "curated highlight" : "not curated",
    best_for: row.category,
  };
}

/** The compare table's fixed field list (order is the UI's contract). */
export const COMPARE_FIELDS: { key: keyof CompareRow; label: string }[] = [
  { key: "license", label: "Licence" },
  { key: "build", label: "Build" },
  { key: "size", label: "Size" },
  { key: "closure", label: "Closure" },
  { key: "evidence", label: "Evidence" },
  { key: "best_for", label: "Category" },
];

/** One identity row in the record view. */
export interface IdentityRow {
  label: string;
  value: string;
}

/** The record's identity table, in the old capture's order. */
export function identityRows(record: LibraryRecordResponse): IdentityRow[] {
  const entry = record.entry;
  const rows: IdentityRow[] = [
    { label: "Id", value: entry.id },
    { label: "Kind", value: entry.kind },
    { label: "Category", value: entry.category },
    { label: "Language", value: entry.language ?? "—" },
    { label: "Files", value: `${entry.file_count}` },
    { label: "Lines", value: `${entry.lines}` },
    { label: "Tests", value: `${entry.tests}` },
    { label: "Licence", value: record.license },
    {
      label: "Build",
      value:
        record.build.status === "n/a"
          ? "n/a"
          : `${record.build.status}${record.build.checked_at ? ` · checked ${record.build.checked_at.slice(0, 10)}` : ""}`,
    },
    { label: "Entry", value: entry.entry_file ?? "—" },
    { label: "Source", value: `${record.source.repo}@${record.source.commit.slice(0, 12)}` },
  ];
  return rows;
}

/** `recorded` is not `re-checked`: the label the UI must use. */
export function buildHonestyLabel(status: string): string {
  switch (status) {
    case "pass":
      return "recorded pass (vendored cargo check at generation time; not re-run here)";
    case "fail":
    case "vend-failed":
      return "recorded failure (not re-run here)";
    case "unverified":
      return "recorded unverified";
    default:
      return "not applicable";
  }
}

/** The record's evidence rows (risk, limitations, frictions) with honest labels. */
export function evidenceRows(record: LibraryRecordResponse): IdentityRow[] {
  const rows: IdentityRow[] = [];
  if (record.risk) {
    rows.push({
      label: "Reuse-risk",
      value: `${record.risk.band} (score ${record.risk.score}; evidence, not a verdict)`,
    });
    rows.push({
      label: "Risk counters",
      value: `unsafe ${record.risk.unsafe_blocks} · panic-family ${record.risk.panic_family} · ${record.risk.panic_per_kloc}/kloc · doc coverage ${(record.risk.doc_coverage * 100).toFixed(1)}% · ${record.risk.tests} tests`,
    });
  } else {
    rows.push({ label: "Reuse-risk", value: "not profiled (non-crate or no quality record)" });
  }
  rows.push({
    label: "Mined limitations",
    value:
      record.limitations.total === 0
        ? "none recorded"
        : `${record.limitations.total} recorded (${record.limitations.items.length} shown)`,
  });
  for (const limitation of record.limitations.items) {
    rows.push({
      label: limitation.kind,
      value: `${limitation.text} (${limitation.file}:${limitation.line})`,
    });
  }
  for (const friction of record.frictions) {
    rows.push({
      label: "Friction",
      value: `${friction.symptom} (found during ${friction.found_during})`,
    });
  }
  return rows;
}

/** The payload/provenance rows (the provenance card). */
export function provenanceRows(record: LibraryRecordResponse): IdentityRow[] {
  const rows: IdentityRow[] = [
    { label: "Source", value: `${record.source.repo}@${record.source.commit}` },
    { label: "Licence", value: record.license },
    {
      label: "Licence evidence",
      value:
        record.license_evidence === undefined
          ? "none recorded"
          : `${record.license_evidence.scope} (${record.license_evidence.files.length} file(s))`,
    },
    {
      label: "Payload manifest SHA-256",
      value: record.payload.hash ?? "none (empty payload)",
    },
    {
      label: "Payload",
      value: `${record.payload.files} files · ${formatBytes(record.payload.bytes)}`,
    },
    { label: "Verified", value: "not re-checked by this app (run Verify to re-hash)" },
  ];
  return rows;
}

/** A highlighted title/summary segment: the server's `matched[]` terms, case-insensitively. */
export interface HighlightSegment {
  text: string;
  match: boolean;
}

/** Split text on the server's matched terms without re-tokenising the query. */
export function highlightSegments(text: string, matched: string[]): HighlightSegment[] {
  const terms = matched.filter((term) => term.length > 0);
  if (terms.length === 0) {
    return [{ text, match: false }];
  }
  const lower = text.toLowerCase();
  const ranges: { start: number; end: number }[] = [];
  for (const term of terms) {
    const needle = term.toLowerCase();
    let from = 0;
    for (;;) {
      const at = lower.indexOf(needle, from);
      if (at < 0) {
        break;
      }
      ranges.push({ start: at, end: at + needle.length });
      from = at + needle.length;
    }
  }
  if (ranges.length === 0) {
    return [{ text, match: false }];
  }
  ranges.sort((left, right) => left.start - right.start);
  const merged: { start: number; end: number }[] = [];
  for (const range of ranges) {
    const last = merged[merged.length - 1];
    if (last !== undefined && range.start <= last.end) {
      last.end = Math.max(last.end, range.end);
    } else {
      merged.push({ ...range });
    }
  }
  const segments: HighlightSegment[] = [];
  let cursor = 0;
  for (const range of merged) {
    if (range.start > cursor) {
      segments.push({ text: text.slice(cursor, range.start), match: false });
    }
    segments.push({ text: text.slice(range.start, range.end), match: true });
    cursor = range.end;
  }
  if (cursor < text.length) {
    segments.push({ text: text.slice(cursor), match: false });
  }
  return segments;
}

/** The next sort key cycling through the documented server-side sorts. */
export function nextSort(current: string): string {
  const order = ["relevance", "title", "id", "kind", "status"];
  const index = order.indexOf(current);
  return order[(index + 1) % order.length] ?? "relevance";
}

/** Clamp a compare selection to the old tray's maximum (3), newest kept. */
export function toggleCompare(selection: string[], id: string): string[] {
  if (selection.includes(id)) {
    return selection.filter((entry) => entry !== id);
  }
  const next = [...selection, id];
  return next.slice(Math.max(0, next.length - 3));
}
