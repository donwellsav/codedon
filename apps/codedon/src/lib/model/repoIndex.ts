/**
 * The native repository-scraper index view-models (phase B1b).
 *
 * These mirror `/v1/repos/index*`. The engine does the bounded scan, the sha256 hashing, the
 * licence detection and the search; this module only formats rows and the honesty labels.
 */

/** `POST /v1/repos/index` — index an owned clone or one registered workspace directory. */
export interface RepoIndexCreateRequest {
  name: string;
  root?: string;
  path?: string;
  clone?: string;
  confirm?: string;
}

/** One indexed repository row. */
export interface RepoIndexView {
  id: string;
  name: string;
  /** `workspace` (a registered directory) or `clone` (an engine-owned clone). */
  source_kind: string;
  source: string;
  path: string;
  status: string;
  files: number;
  directories: number;
  bytes: number;
  licence?: string;
  created_at: string;
  updated_at: string;
  note?: string;
}

/** `GET /v1/repos/index`. */
export interface RepoIndexListResponse {
  repos: RepoIndexView[];
  total: number;
}

/** `GET /v1/repos/index/{id}` query. */
export interface RepoIndexQuery {
  q?: string;
  offset?: number;
  limit?: number;
}

/** One catalogue entry (the same row shape a scrapbook catalogue uses). */
export interface RepoIndexEntryView {
  path: string;
  kind: string;
  bytes: number;
  sha256: string;
  language?: string;
  licence?: string;
}

/** `GET /v1/repos/index/{id}`. */
export interface RepoIndexResponse {
  repo: RepoIndexView;
  query: string;
  total: number;
  returned: number;
  offset: number;
  limit: number;
  has_more: boolean;
  entries: RepoIndexEntryView[];
  truncated: boolean;
}

/** `DELETE /v1/repos/index/{id}`. */
export interface RepoIndexDeleteResponse {
  id: string;
  removed: string[];
}

/** Format a byte count the way every catalogue surface does (KiB/MiB, one decimal). */
export function formatIndexBytes(bytes: number): string {
  if (bytes < 1024) {
    return `${bytes} B`;
  }
  const units = ["KiB", "MiB", "GiB", "TiB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value.toFixed(value >= 10 ? 0 : 1)} ${units[unit]}`;
}

/** The catalogue's size cell: files, directories and bytes from the recorded row. */
export function repoSizeLabel(repo: RepoIndexView): string {
  const dirs = repo.directories === 1 ? "1 directory" : `${repo.directories} directories`;
  return `${repo.files} files · ${dirs} · ${formatIndexBytes(repo.bytes)}`;
}

/** The licence cell: the detected SPDX id, or the honest "not detected". */
export function repoLicenceLabel(repo: RepoIndexView): string {
  return repo.licence ?? "not detected";
}

/** Why an index is not ready to search (never an invented empty catalogue). */
export function repoIndexUnavailableReason(repo: RepoIndexView): string | null {
  if (repo.status === "indexed") {
    return null;
  }
  return `the catalogue status is \`${repo.status}\`; no rows are shown`;
}

/**
 * The index row count label, e.g. `12 of 4,518 entries` — `total` is the filtered count and
 * `returned` the page.
 */
export function repoEntryCountLabel(
  response: Pick<RepoIndexResponse, "total" | "returned">,
): string {
  if (response.returned === response.total) {
    return `${response.total} entries`;
  }
  return `${response.returned} of ${response.total} entries`;
}
