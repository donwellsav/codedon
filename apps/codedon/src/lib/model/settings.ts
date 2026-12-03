/**
 * The settings view-model (phase B6): the wire shapes, the theme resolution, and the per-row
 * provenance the Settings surface shows.
 *
 * Settings are shell-owned files; the webview only ever sees a resolved snapshot. Types mirror
 * `codedon_config::settings` (snake_case, like the contract).
 */

export type Theme = "system" | "dark" | "light";
export type Density = "comfortable" | "compact";
export type Motion = "system" | "reduce" | "full";

export interface Settings {
  version: number;
  appearance: { theme: Theme; density: Density; motion: Motion };
  editor: { tabSize: number; insertSpaces: boolean; wordWrap: boolean; minimap: boolean };
  workspace: { restoreSession: boolean; confirmDestructive: boolean };
  session: {
    version: number;
    tabs: Array<{ workspace: string; path: string }>;
    active: number;
    recentCommands: string[];
  };
  onboarding: { version: number; completed: string[]; skipped: boolean };
  diagnostics: {
    lastRunAt?: string;
    lastCounts?: { checks: number; ok: number; warnings: number; failing: number; skipped: number };
  };
  migration?: {
    from: string;
    at: string;
    source: string;
    warnings: string[];
    legacyWorkspaces: string[];
  };
}

/** One catalog row (the authored row model, `codedon_config::catalog`). */
export interface CatalogRow {
  id: string;
  section: string;
  label: string;
  description: string;
  keywords: string[];
  scope: "user" | "userandworkspace";
  control: "switch" | "segmented" | "number" | "action" | "fact" | "keymap";
  values: Array<[string, string]>;
  status:
    | { kind: "shipped" }
    | { kind: "fact" }
    | { kind: "action" }
    | { kind: "deferred"; reason: string; owner: string };
  source?: string;
  hidden: boolean;
}

export interface SettingsIssue {
  code: string;
  message: string;
  pointer: string;
  line?: number;
  column?: number;
}

export interface SettingsFileState {
  scope: string;
  path: string;
  exists: boolean;
  digest?: string;
  errors: number;
  warnings: number;
  ignored: boolean;
}

export type SettingsLayer = "default" | "user" | "workspace";

export interface SettingsSnapshot {
  schema: string;
  effective: Settings;
  provenance: Record<string, { source: SettingsLayer; path?: string }>;
  errors: SettingsIssue[];
  warnings: SettingsIssue[];
  files: SettingsFileState[];
  summary: string;
}

export interface SettingsSchemaDocument {
  schema: string;
  json_schema: unknown;
  catalog: CatalogRow[];
  defaults: Settings;
  files: { user: string; workspace: string };
  layers: string[];
}

/** The compiled default theme (kept in sync with the Rust `Default` impl by the snapshot read). */
export const DEFAULT_THEME: Theme = "dark";

/** The three theme values in cycle order (the `theme.toggle` command). */
export const THEME_CYCLE: Theme[] = ["system", "dark", "light"];

/** The next theme in the toggle cycle. */
export function nextTheme(theme: Theme): Theme {
  const index = THEME_CYCLE.indexOf(theme);
  return THEME_CYCLE[(index + 1) % THEME_CYCLE.length]!;
}

/** The concrete theme a choice resolves to on this device. */
export function resolvedTheme(theme: Theme, prefersDark: boolean): "dark" | "light" {
  if (theme === "system") {
    return prefersDark ? "dark" : "light";
  }
  return theme;
}

/** The `data-theme`/`color-scheme` value for a resolved theme. */
export function themeAttribute(theme: Theme, prefersDark: boolean): "dark" | "light" {
  return resolvedTheme(theme, prefersDark);
}

/** Read one dotted id out of the effective settings. */
export function settingValue(settings: Settings | null, id: string): unknown {
  if (settings === null) {
    return undefined;
  }
  let current: unknown = settings;
  for (const segment of id.split(".")) {
    if (typeof current !== "object" || current === null) {
      return undefined;
    }
    current = (current as Record<string, unknown>)[segment];
  }
  return current;
}

/** The provenance layer of one id (`default` when absent). */
export function settingSource(snapshot: SettingsSnapshot | null, id: string): SettingsLayer {
  return snapshot?.provenance[id]?.source ?? "default";
}

/** Is the id explicitly set (user or workspace)? */
export function isModified(snapshot: SettingsSnapshot | null, id: string): boolean {
  return settingSource(snapshot, id) !== "default";
}

/** The user file state (the digest the write path needs). */
export function fileState(
  snapshot: SettingsSnapshot | null,
  scope: "user" | "workspace",
): SettingsFileState | null {
  return snapshot?.files.find((file) => file.scope === scope) ?? null;
}

/** The rows a section paints (hidden and deferred rows never render — the no-dead-controls rule). */
export function visibleRows(catalog: CatalogRow[], section: string): CatalogRow[] {
  return catalog.filter(
    (row) => !row.hidden && row.section === section && row.status.kind !== "deferred",
  );
}

/** The sections in rail order (from the catalog, so a new section appears automatically). */
export function catalogSections(catalog: CatalogRow[]): string[] {
  const sections: string[] = [];
  for (const row of catalog) {
    if (!row.hidden && !sections.includes(row.section)) {
      sections.push(row.section);
    }
  }
  return sections;
}

/** The human label for a section id (kebab-case to words). */
export function sectionLabel(section: string): string {
  if (section === "lsp") {
    return "Language servers";
  }
  return section
    .split("-")
    .map((word) => word.charAt(0).toUpperCase() + word.slice(1))
    .join(" ");
}

/** The default value of an id from the schema document's defaults. */
export function defaultValue(document: SettingsSchemaDocument | null, id: string): unknown {
  return document === null ? undefined : settingValue(document.defaults, id);
}

/** The user-scope ids only (workspace files may not set them). */
export function isUserOnly(row: CatalogRow): boolean {
  return row.scope === "user";
}
