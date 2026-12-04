/**
 * Gap phase reposcrap: the native repository scraper's view-models.
 *
 * These mirror `/v1/repos/scrap*` (schema revision 28). The engine clones, detects, licence-gates,
 * hashes, writes and indexes; this module only formats rows and the honesty labels.
 */

/** The pinned source of one scrapbook. */
export interface ReposcrapSourceView {
  url: string;
  commit: string;
  branch: string;
}

/** The detected licence and the policy's decision. */
export interface ReposcrapLicenceView {
  spdx?: string;
  components: string[];
  /** `detected` | `none` | `unknown`. */
  status: string;
  source?: string;
  /** `allow-listed` | `restricted` | `unknown` under `policy: "all"`. */
  risk?: string;
}

/** The optional `cargo check` result; `unverified` is never a pass. */
export interface ReposcrapBuildView {
  /** `pass` | `fail` | `unverified`. */
  status: string;
  reason?: string;
}

/** One detected candidate. */
export interface ReposcrapCandidateView {
  id: string;
  /** `crate` | `package` | `module` | `doc`. */
  kind: string;
  /** `rust` | `javascript` | `typescript` | `python` | `markdown`. */
  language: string;
  title: string;
  summary: string;
  dir: string;
  entry?: string;
  deps: string[];
  closure: string[];
  files: number;
  bytes: number;
  lines: number;
  tests: number;
  licence: ReposcrapLicenceView;
  index_only: boolean;
  extraction_reason?: string;
  payload_path?: string;
  hash?: string;
  build: ReposcrapBuildView;
}

/** The `cargo check` counts. */
export interface ReposcrapCheckSummaryView {
  pass: number;
  fail: number;
  unverified: number;
}

/** One scrapbook's persisted-search-index status. */
export interface ReposcrapIndexView {
  /** `ready` | `stale` | `missing` | `corrupt` | `rebuilding`. */
  state: string;
  commit: string;
  rows: number;
  files: number;
  candidates: number;
  indexed_at: string;
  db_bytes: number;
  truncated: boolean;
}

/** The last clone check's observation. */
export interface ReposcrapLastCheckView {
  at: string;
  local_commit: string;
  remote_commit: string;
  up_to_date: boolean;
}

/** The clone watcher's status. */
export interface ReposcrapWatcherView {
  available: boolean;
  watched: number;
  debounce_ms: number;
}

/** One scrapbook row. */
export interface ReposcrapBookView {
  name: string;
  url: string;
  commit: string;
  previous_commit?: string;
  branch: string;
  commit_date: string;
  clone_date: string;
  depth: number;
  /** `cloning` | `added` | `scanned` | `extracted` | `failed`. */
  status: string;
  /** `permissive` | `index-only` | `all`. */
  policy: string;
  candidates: number;
  files: number;
  bytes: number;
  index_only: boolean;
  licence?: string;
  refreshed_at?: string;
  refresh_count: number;
  checked?: ReposcrapCheckSummaryView;
  /** The persisted per-book FTS5 index status. */
  index: ReposcrapIndexView;
  /** True when the clone/upstream moved past the pin (watcher or an explicit check). */
  update_available: boolean;
  /** True when the watcher may refresh automatically (default off). */
  auto_refresh: boolean;
  last_check?: ReposcrapLastCheckView;
  note?: string;
}

/** `GET /v1/repos/scrap`. */
export interface ReposcrapListResponse {
  books: ReposcrapBookView[];
  total: number;
  watcher: ReposcrapWatcherView;
}

/** `POST /v1/repos/scrap`. */
export interface ReposcrapAddRequest {
  url: string;
  name?: string;
  depth?: number;
  branch?: string;
  force?: boolean;
  confirm?: string;
}

/** The answer of an add/scan/extract/refresh start: the row plus its durable job id. */
export interface ReposcrapJobResponse {
  book: ReposcrapBookView;
  job: { id: string; phase: string; kind: string; label?: string };
}

/** `POST /v1/repos/scrap/{name}/extract`. */
export interface ReposcrapExtractRequest {
  policy?: string;
  check?: boolean;
  max_bytes?: number;
  confirm?: string;
}

/** `POST /v1/repos/scrap/{name}/refresh`. */
export interface ReposcrapRefreshRequest {
  fetch?: boolean;
  dry_run?: boolean;
  report?: boolean;
  policy?: string;
  confirm?: string;
}

/** One file-level row in a refresh plan. */
export interface ReposcrapFileChangeView {
  status: string;
  path: string;
}

/** The candidate-level plan of one refresh. */
export interface ReposcrapRefreshPlanView {
  format: string;
  old_commit: string;
  new_commit: string;
  commit_range: string;
  branch: string;
  commit_date: string;
  up_to_date: boolean;
  added: string[];
  removed: string[];
  changed: string[];
  unchanged: string[];
  payloads_updated: string[];
  payloads_removed: string[];
  file_changes: ReposcrapFileChangeView[];
  files_changed: number;
  insertions: number;
  deletions: number;
}

/** `POST /v1/repos/scrap/{name}/refresh`. */
export interface ReposcrapRefreshResponse {
  book: ReposcrapBookView;
  dry_run: boolean;
  up_to_date: boolean;
  plan?: ReposcrapRefreshPlanView;
  job?: { id: string; phase: string; kind: string; label?: string };
  report_written: boolean;
}

/** One documentation file. */
export interface ReposcrapDocView {
  path: string;
  bytes: number;
  sha256: string;
  reference: boolean;
}

/** One inventoried CI file. */
export interface ReposcrapCiView {
  path: string;
  bytes: number;
}

/** `GET /v1/repos/scrap/{name}`. */
export interface ReposcrapGetResponse {
  book: ReposcrapBookView;
  candidates: ReposcrapCandidateView[];
  docs: ReposcrapDocView[];
  ci: ReposcrapCiView[];
  truncated: boolean;
}

/** `GET /v1/repos/scrap/search` query. */
export interface ReposcrapSearchQuery {
  q?: string;
  book?: string;
  ext?: string;
  limit?: number;
  /** `fts` (default) | `scan` | `regex`. */
  mode?: string;
  rebuild?: boolean;
}

/** One search hit (a matching line in a catalogued file). */
export interface ReposcrapSearchHitView {
  book: string;
  candidate: string;
  kind: string;
  path: string;
  payload_path?: string;
  line: number;
  text: string;
  score: number;
}

/** `GET /v1/repos/scrap/search`. */
export interface ReposcrapSearchResponse {
  format: string;
  query: string;
  mode: string;
  fts5: boolean;
  book?: string;
  ext: string[];
  limit: number;
  count: number;
  results: ReposcrapSearchHitView[];
}

/** `GET /v1/repos/scrap/{name}/context/{id}` query. */
export interface ReposcrapContextQuery {
  max_bytes?: number;
}

/** One public symbol the context pack found. */
export interface ReposcrapSymbolView {
  name: string;
  kind: string;
  file: string;
  line: number;
  signature: string;
}

/** `GET /v1/repos/scrap/{name}/context/{id}`. */
export interface ReposcrapContextResponse {
  format: string;
  book: string;
  id: string;
  kind: string;
  title: string;
  summary: string;
  source: ReposcrapSourceView;
  licence?: string;
  policy: string;
  index_only: boolean;
  payload_dir: string;
  entry?: string;
  symbols: ReposcrapSymbolView[];
  wiring: string[];
  risks: string[];
  how_to_copy: string;
  markdown: string;
  bytes: number;
  max_bytes: number;
  trimmed: string[];
  truncated: boolean;
}

/** `DELETE /v1/repos/scrap/{name}`. */
export interface ReposcrapDeleteResponse {
  name: string;
  removed: string[];
}

/** `POST /v1/repos/scrap/{name}/check` — the manual "Check now" answer. */
export interface ReposcrapCheckResponse {
  format: string;
  book: ReposcrapBookView;
  update_available: boolean;
  local_commit: string;
  remote_commit: string;
  /** True when `git fetch` ran (false for a clone with no remote). */
  fetched: boolean;
  checked_at: string;
}

/** `POST /v1/repos/scrap/{name}/watch` — the persisted auto-refresh preference. */
export interface ReposcrapWatchRequest {
  auto_refresh: boolean;
  confirm?: string;
}

/** A short status word for one book's persisted index (the engine's `state` is the truth). */
export function indexStateLabel(index: ReposcrapIndexView): string {
  switch (index.state) {
    case "ready":
      return `index ready · ${index.rows.toLocaleString()} lines`;
    case "stale":
      return "index stale (built from another commit)";
    case "corrupt":
      return "index corrupt (rebuild needed)";
    case "rebuilding":
      return "index rebuilding…";
    default:
      return "index missing (rebuild to search it fast)";
  }
}

/** The update-available sentence; never claims an update when the clone has not moved. */
export function updateAvailableLabel(book: ReposcrapBookView): string {
  if (book.update_available) {
    return "update available — the clone or its upstream moved past the pin";
  }
  return "up to date with the recorded pin";
}

/** The clone watcher's state, including its honest unavailability. */
export function watcherLabel(watcher: ReposcrapWatcherView | undefined): string {
  if (watcher === undefined || !watcher.available) {
    return "clone watcher unavailable — use Check now";
  }
  return `watching ${watcher.watched} clone(s), ${watcher.debounce_ms} ms debounce`;
}

/** A short status word for a book (the engine's `status` is already the truth). */
export function bookStatusLabel(status: string): string {
  switch (status) {
    case "cloning":
      return "cloning…";
    case "added":
      return "cloned · not scanned";
    case "scanned":
      return "scanned · not extracted";
    case "extracted":
      return "extracted";
    case "failed":
      return "failed";
    default:
      return status;
  }
}

/** A byte count formatted like the rest of the catalogue surfaces. */
export function formatReposcrapBytes(bytes: number): string {
  if (bytes < 1024) {
    return `${bytes} B`;
  }
  if (bytes < 1024 * 1024) {
    return `${(bytes / 1024).toFixed(1)} KiB`;
  }
  return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
}

/** The build-status label; `unverified` is never painted as a pass. */
export function buildStatusLabel(status: string): string {
  switch (status) {
    case "pass":
      return "cargo check passed";
    case "fail":
      return "cargo check failed";
    default:
      return "not verified";
  }
}

/** The licence label including the policy risk when there is one. */
export function licenceLabel(licence: ReposcrapLicenceView): string {
  const expression = licence.spdx ?? (licence.status === "none" ? "none" : licence.status);
  return licence.risk === undefined ? expression : `${expression} · risk ${licence.risk}`;
}

/** Why a candidate was not copied, or "payload copied". */
export function extractionLabel(candidate: ReposcrapCandidateView): string {
  if (!candidate.index_only) {
    return "payload copied";
  }
  return `index-only: ${candidate.extraction_reason ?? "not copied"}`;
}
