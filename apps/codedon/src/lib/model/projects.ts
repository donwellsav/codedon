/**
 * Phase B8.7's view model: the project/clone/scrapbook wire shapes and the pure helpers the
 * Projects surface and the RecordView "Use in project" dialog share.
 *
 * These types mirror `crates/api/src/projects.rs` (schema revision 17). They are hand-written
 * rather than generated: the contract's generated bindings cover the types that have golden
 * fixtures, and these additive types are route-tested by the engine gate instead (recorded in
 * `docs/scaffold-b8.7-evidence.md` §7). The shapes stay honest: every optional field the engine
 * omits is optional here.
 */

/** A project's stored definition (`/v1/projects/{id}/spec`). */
export interface ProjectSpec {
  name: string;
  picks: string[];
  ci: boolean;
  check: string;
  force: boolean;
  offline: boolean;
}

/** One artifact file present on disk for a project. */
export interface ProjectArtifact {
  name: string;
  path: string;
  bytes: number;
  sha256: string;
}

/** The most recent build of a project. */
export interface ProjectBuild {
  job: string;
  status: string;
  artifact_sha256?: string;
  artifact_bytes?: number;
  files: number;
  error?: string;
  started_at?: string;
  finished_at?: string;
}

/** One project row. */
export interface Project {
  id: string;
  name: string;
  root: string;
  status: string;
  created_at: string;
  updated_at: string;
  spec: ProjectSpec;
  build?: ProjectBuild;
  artifacts: ProjectArtifact[];
}

/** `GET /v1/projects`. */
export interface ProjectListResponse {
  projects: Project[];
  total: number;
}

/** The engine's `JobView` fields the Projects surface reads (the full type is generated). */
export interface JobLite {
  id: string;
  kind: string;
  label?: string;
  phase: string;
  error?: string;
  result?: unknown;
}

/** `POST /v1/projects`. */
export interface ProjectCreateRequest {
  root: string;
  name: string;
  picks: string[];
  ci?: boolean;
  force?: boolean;
  offline?: boolean;
  confirm?: string;
}

/** `POST /v1/projects/{id}/rebuild` and the other confirmation-only actions. */
export interface ProjectActionRequest {
  confirm?: string;
}

/** `POST /v1/projects/{id}/update`. */
export interface ProjectUpdateRequest {
  name?: string;
  picks?: string[];
  ci?: boolean;
  confirm?: string;
}

/** `GET|POST /v1/projects/{id}/spec`. */
export interface ProjectSpecResponse {
  spec: ProjectSpec;
}

/** The 202 answer of a project build. */
export interface ProjectBuildResponse {
  project: Project;
  job: JobLite;
}

/** `DELETE /v1/projects/{id}`. */
export interface ProjectDeleteResponse {
  id: string;
  removed: string[];
}

/** `POST /v1/projects/{id}/licence-bundle`. */
export interface ProjectLicenceBundleRequest {
  root?: string;
  dest?: string;
  confirm?: string;
}

/** `POST /v1/projects/{id}/licence-bundle`. */
export interface ProjectLicenceBundleResponse {
  project: string;
  target: string;
  digest: string;
  bytes: number;
  ids: string[];
}

/** One clone row. */
export interface Clone {
  name: string;
  url: string;
  path: string;
  branch?: string;
  revision?: string;
  status: string;
  created_at: string;
  updated_at: string;
  last_error?: string;
}

/** `GET /v1/clones`. */
export interface CloneListResponse {
  clones: Clone[];
}

/** `POST /v1/clones`. */
export interface CloneCreateRequest {
  url: string;
  name?: string;
  branch?: string;
  confirm?: string;
}

/** The 202 answer of the clone/pull routes. */
export interface CloneJobResponse {
  clone: Clone;
  job: JobLite;
}

/** `POST /v1/clones/{name}/pull`. */
export interface ClonePullRequest {
  confirm?: string;
}

/** `POST /v1/clones/{name}/checkout`. */
export interface CloneCheckoutRequest {
  revision: string;
  confirm?: string;
}

/** `POST /v1/clones/{name}/checkout` response. */
export interface CloneCheckoutResponse {
  clone: Clone;
}

/** `DELETE /v1/clones/{name}`. */
export interface CloneDeleteResponse {
  name: string;
  removed: string[];
}

/** One file in a scrapbook catalogue. */
export interface ScrapbookEntry {
  path: string;
  kind: string;
  bytes: number;
  sha256: string;
  language?: string;
  licence?: string;
}

/** One scrapbook row. */
export interface Scrapbook {
  id: string;
  name: string;
  root: string;
  path: string;
  status: string;
  files: number;
  directories: number;
  bytes: number;
  created_at: string;
  updated_at: string;
  report_bytes?: number;
  bundle_bytes?: number;
  note?: string;
}

/** `GET /v1/scrapbooks`. */
export interface ScrapbookListResponse {
  scrapbooks: Scrapbook[];
  total: number;
}

/** `GET /v1/scrapbooks/{id}`. */
export interface ScrapbookGetResponse {
  scrapbook: Scrapbook;
  entries: ScrapbookEntry[];
  truncated: boolean;
}

/** `POST /v1/scrapbooks`. */
export interface ScrapbookCreateRequest {
  name: string;
  root: string;
  path?: string;
  confirm?: string;
}

/** `POST /v1/scrapbooks/{id}/add`. */
export interface ScrapbookAddRequest {
  root?: string;
  path?: string;
  confirm?: string;
}

/** `DELETE /v1/scrapbooks/{id}`. */
export interface ScrapbookDeleteResponse {
  id: string;
  removed: string[];
}

// ── pure view helpers (Vitest; no DOM) ──────────────────────────────────────────────────────

/** A human label for a project lifecycle status. */
export function projectStatusLabel(status: string): string {
  switch (status) {
    case "building":
      return "Building";
    case "ready":
      return "Ready";
    case "failed":
      return "Failed";
    default:
      return "Idle";
  }
}

/** A human label for a build status. */
export function buildStatusLabel(status: string): string {
  switch (status) {
    case "running":
      return "running";
    case "ok":
      return "succeeded";
    case "failed":
      return "failed";
    default:
      return status;
  }
}

/** Bytes as a short human string (the same shape the Library and Tools surfaces use). */
export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) {
    return "0 B";
  }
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
  return `${value.toFixed(value >= 10 ? 1 : 2)} ${units[unit]}`;
}

/** The artifact rows the detail pane shows (name, size, digest, path). */
export function artifactRows(project: Project): ProjectArtifact[] {
  return [...project.artifacts].sort((left, right) => left.name.localeCompare(right.name));
}

/** True when the project has the artifact a download/bundle action would read. */
export function hasArtifact(project: Project, name = "bundle.zip"): boolean {
  return project.artifacts.some((artifact) => artifact.name === name);
}

/**
 * The engine's project-name rule: a `[A-Za-z0-9_-]` directory component, 1–64 characters.
 * Returns a sentence when invalid, `null` when valid.
 */
export function projectNameError(name: string): string | null {
  if (name.length === 0) {
    return "a project name is required";
  }
  if (name.length > 64) {
    return "the name is longer than 64 characters";
  }
  if (!/^[A-Za-z0-9_-]+$/.test(name)) {
    return "use letters, digits, '-' and '_' only (it is a directory name)";
  }
  return null;
}

/** The engine's pick rule: 1–24 lowercase ids of `[a-z0-9._-]`, 1–80 characters. */
export function picksError(picks: string[]): string | null {
  if (picks.length === 0) {
    return "pick at least one library record";
  }
  if (picks.length > 24) {
    return "at most 24 picks fit one project";
  }
  for (const pick of picks) {
    if (!/^[a-z0-9][a-z0-9._-]{0,79}$/.test(pick)) {
      return `"${pick}" is not a library id`;
    }
  }
  return null;
}

/** Split a comma/whitespace separated pick list (the form's input) into ids. */
export function parsePicks(text: string): string[] {
  const seen = new Set<string>();
  const picks: string[] = [];
  for (const part of text.split(/[\s,]+/)) {
    const value = part.trim();
    if (value.length === 0 || seen.has(value)) {
      continue;
    }
    seen.add(value);
    picks.push(value);
  }
  return picks;
}

/** The RecordView dialog's default: a new project from exactly this record. */
export function scaffoldPicks(recordId: string): string[] {
  return [recordId];
}

/** A short commit label (7 characters) or a dash. */
export function shortRevision(revision: string | undefined): string {
  if (revision === undefined || revision.length === 0) {
    return "-";
  }
  return revision.slice(0, 7);
}

/** The clone rows a status filter keeps (`all` keeps every row). */
export function filterClones(clones: Clone[], status: string): Clone[] {
  if (status === "all") {
    return clones;
  }
  return clones.filter((clone) => clone.status === status);
}

/** Case-insensitive catalogue filter over path and language. */
export function filterScrapbookEntries(entries: ScrapbookEntry[], query: string): ScrapbookEntry[] {
  const needle = query.trim().toLowerCase();
  if (needle.length === 0) {
    return entries;
  }
  return entries.filter(
    (entry) =>
      entry.path.toLowerCase().includes(needle) ||
      (entry.language ?? "").toLowerCase().includes(needle),
  );
}

/** The licence a catalogue detected at its root, when every entry carries one. */
export function scrapbookLicence(entries: ScrapbookEntry[]): string | undefined {
  return entries.find((entry) => entry.licence !== undefined)?.licence;
}

/** The detail-pane counters of one project (files and artifacts). */
export function projectCounts(project: Project): {
  files: number;
  artifacts: number;
  picks: number;
} {
  return {
    files: project.build?.files ?? 0,
    artifacts: project.artifacts.length,
    picks: project.spec.picks.length,
  };
}
