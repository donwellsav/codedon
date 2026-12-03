/**
 * Bulk rename: pure name computation, validation and the dialog's model (phase B8.3).
 *
 * Ported from the product's `desktop/gpui/src/file_rename.rs`, itself adapted from **rustyfiles**
 * (MIT, © 2026 Özer Güzel; `crates/rf-core/src/rename.rs`). The upstream file manager's engine is the
 * authority for the four modes, the per-item validation and the dialog's rules; this module is the
 * DOM-free half (the Rust engine re-validates and executes on `POST /v1/files/rename_batch`, so the
 * client can never be the authority for a write).
 *
 * Deliberate differences kept from the old port: English messages, `{date}` formatted in UTC (no
 * timezone dependency), `.`/`..` refused as names, and no Turkish locale.
 */

/** One entry to rename: its current name, whether it is a directory, and its modified time. */
export interface RenameItem {
  name: string;
  isDir: boolean;
  /** Milliseconds since the Unix epoch (0 when unknown); used by `{date}`. */
  modifiedMs: number;
}

/** Why one requested name is refused. `key` is the stable taxonomy string. */
export type RenameError =
  | { key: "empty"; message: string }
  | { key: "invalid_chars"; message: string }
  | { key: "trailing_dot_space"; message: string }
  | { key: "reserved"; message: string }
  | { key: "too_long"; message: string }
  | { key: "duplicate"; message: string }
  | { key: "exists"; message: string }
  | { key: "bad_regex"; message: string };

const EMPTY: RenameError = { key: "empty", message: "the name is empty" };
const INVALID: RenameError = {
  key: "invalid_chars",
  message: 'invalid character: < > : " / \\ | ? * or a control character',
};
const TRAILING: RenameError = {
  key: "trailing_dot_space",
  message: "the name cannot end with a dot or a space",
};
const RESERVED_ERROR: RenameError = { key: "reserved", message: "reserved Windows device name" };
const TOO_LONG: RenameError = {
  key: "too_long",
  message: "the name is longer than 255 characters",
};
const DUPLICATE: RenameError = {
  key: "duplicate",
  message: "another item in the batch ends with this name",
};
const EXISTS: RenameError = { key: "exists", message: "a sibling entry already has this name" };

const RESERVED = [
  "CON",
  "PRN",
  "AUX",
  "NUL",
  "COM1",
  "COM2",
  "COM3",
  "COM4",
  "COM5",
  "COM6",
  "COM7",
  "COM8",
  "COM9",
  "LPT1",
  "LPT2",
  "LPT3",
  "LPT4",
  "LPT5",
  "LPT6",
  "LPT7",
  "LPT8",
  "LPT9",
];

/** `[stem, ext-with-dot]`; a leading dot alone (`.gitignore`) is not an extension. */
export function splitExtension(name: string, isDir: boolean): [string, string] {
  if (isDir) {
    return [name, ""];
  }
  const index = name.lastIndexOf(".");
  return index > 0 ? [name.slice(0, index), name.slice(index)] : [name, ""];
}

/** Title case: the first character of every alphanumeric run is upper case, the rest lower. */
export function titleCase(text: string): string {
  const out: string[] = [];
  let word = "";
  const flush = (): void => {
    if (word.length === 0) {
      return;
    }
    const [first, ...rest] = [...word];
    out.push((first ?? "").toUpperCase(), rest.join("").toLowerCase());
    word = "";
  };
  for (const character of text) {
    if (/[\p{L}\p{N}]/u.test(character)) {
      word += character;
    } else {
      flush();
      out.push(character);
    }
  }
  flush();
  return out.join("");
}

/** `YYYY-MM-DD` in UTC for epoch milliseconds (empty when unknown). */
export function formatDateMs(modifiedMs: number): string {
  if (modifiedMs <= 0) {
    return "";
  }
  const date = new Date(modifiedMs);
  const year = date.getUTCFullYear();
  const month = String(date.getUTCMonth() + 1).padStart(2, "0");
  const day = String(date.getUTCDate()).padStart(2, "0");
  return `${String(year).padStart(4, "0")}-${month}-${day}`;
}

/**
 * Expand `{token}` placeholders with `lookup`; an unknown token is kept literally, so a typo shows
 * in the preview instead of vanishing.
 */
export function expandTemplate(pattern: string, lookup: (token: string) => string | null): string {
  let out = "";
  let rest = pattern;
  for (;;) {
    const open = rest.indexOf("{");
    if (open < 0) {
      return out + rest;
    }
    out += rest.slice(0, open);
    const after = rest.slice(open + 1);
    const close = after.indexOf("}");
    if (close < 0) {
      return out + rest.slice(open);
    }
    const token = after.slice(0, close);
    const value = lookup(token);
    out += value === null ? `{${token}}` : value;
    rest = after.slice(close + 1);
  }
}

function expandPattern(
  pattern: string,
  n: number,
  stem: string,
  ext: string,
  date: string,
): string {
  return expandTemplate(pattern, (token) => {
    if (token === "name") {
      return stem;
    }
    if (token === "ext") {
      return ext.replace(/^\./, "");
    }
    if (token === "date") {
      return date;
    }
    if (token === "n") {
      return String(n);
    }
    if (token.startsWith("n:")) {
      const width = Number(token.slice(2));
      if (Number.isInteger(width) && width > 0) {
        return String(n).padStart(Math.min(width, 32), "0");
      }
      return null;
    }
    return null;
  });
}

/** Validate one file name with the Windows rules (every platform: the product ships both). */
export function validateName(name: string): RenameError | null {
  if (name.trim().length === 0) {
    return EMPTY;
  }
  if (name === "." || name === "..") {
    return INVALID;
  }
  // eslint-disable-next-line no-control-regex -- the Windows name rule refuses control characters
  if (/[<>:"/\\|?*\u0000-\u001f]/.test(name)) {
    return INVALID;
  }
  if (name.endsWith(".") || name.endsWith(" ")) {
    return TRAILING;
  }
  const base = (name.split(".")[0] ?? "").trimEnd().toUpperCase();
  if (RESERVED.includes(base)) {
    return RESERVED_ERROR;
  }
  if ([...name].length > 255) {
    return TOO_LONG;
  }
  return null;
}

/** The four mode tabs. */
export type ModeTab = "find_replace" | "pattern" | "case" | "prefix_suffix";
export const MODE_TABS: readonly ModeTab[] = ["find_replace", "pattern", "case", "prefix_suffix"];
export const MODE_LABELS: Record<ModeTab, string> = {
  find_replace: "Find & replace",
  pattern: "Pattern",
  case: "Case",
  prefix_suffix: "Prefix / suffix",
};

/** The case modes the Case tab offers. */
export type CaseKind = "lower" | "upper" | "title";
export const CASE_KINDS: readonly CaseKind[] = ["lower", "upper", "title"];
export const CASE_LABELS: Record<CaseKind, string> = {
  lower: "lower case",
  upper: "UPPER CASE",
  title: "Title Case",
};

/** The live field values the dialog collects (one flat record: the tabs share the items). */
export interface RenameFields {
  tab: ModeTab;
  includeExt: boolean;
  // find & replace
  find: string;
  replace: string;
  caseInsensitive: boolean;
  regex: boolean;
  // pattern
  pattern: string;
  start: number;
  step: number;
  // case
  caseKind: CaseKind;
  // prefix / suffix
  prefix: string;
  suffix: string;
}

export const DEFAULT_FIELDS: RenameFields = {
  tab: "find_replace",
  includeExt: false,
  find: "",
  replace: "",
  caseInsensitive: true,
  regex: false,
  pattern: "{name}",
  start: 1,
  step: 1,
  caseKind: "lower",
  prefix: "",
  suffix: "",
};

/** The spec `compute` reads: the mode fields plus the sibling names outside the batch. */
export interface RenameSpec {
  fields: RenameFields;
  /** Sibling names that are not part of the batch (collision check, case-insensitive). */
  existing: readonly string[];
}

/** The transformed candidate for one item plus its refusal (if any). */
export interface PreviewRow {
  name: string;
  newName: string;
  error: RenameError | null;
  /** True when the computed name differs from the current one. */
  changed: boolean;
}

export interface Counts {
  total: number;
  renamable: number;
  errors: number;
  changed: number;
}

/** `{n}`/`{n:03}` counter, `{name}` stem, `{ext}`, `{date}`; refusals are the mode's own error. */
function buildRegex(fields: RenameFields): RegExp | RenameError {
  if (fields.find.length === 0) {
    return /$^/;
  }
  const source = fields.regex ? fields.find : fields.find.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const flags = fields.caseInsensitive ? "gi" : "g";
  try {
    return new RegExp(source, flags);
  } catch (error) {
    return {
      key: "bad_regex",
      message: `invalid regular expression: ${String(error)}`.slice(0, 200),
    };
  }
}

function replaceAll(text: string, matcher: RegExp, replacement: string, regex: boolean): string {
  if (regex) {
    return text.replace(matcher, replacement);
  }
  // A literal replacement must not interpret `$1`/`$&`/`$<name>`.
  return text.replace(matcher, () => replacement);
}

function transform(
  item: RenameItem,
  index: number,
  spec: RenameSpec,
  matcher: RegExp | RenameError,
): { name: string; error: RenameError | null } {
  const { fields } = spec;
  const [stem, ext] = splitExtension(item.name, item.isDir);
  const target = fields.includeExt ? item.name : stem;
  const tail = fields.includeExt ? "" : ext;
  let body: string;
  switch (fields.tab) {
    case "find_replace": {
      if (matcher instanceof RegExp) {
        body = replaceAll(target, matcher, fields.replace, fields.regex);
      } else {
        return { name: item.name, error: matcher };
      }
      break;
    }
    case "pattern": {
      const n = fields.start + fields.step * index;
      const date = fields.pattern.includes("{date") ? formatDateMs(item.modifiedMs) : "";
      body = expandPattern(fields.pattern, n, fields.includeExt ? item.name : stem, ext, date);
      break;
    }
    case "case": {
      const [words, extPart] = fields.includeExt
        ? splitExtension(target, item.isDir)
        : [target, ""];
      let cased: string;
      if (fields.caseKind === "lower") {
        cased = words.toLowerCase();
      } else if (fields.caseKind === "upper") {
        cased = words.toUpperCase();
      } else {
        cased = titleCase(words);
      }
      body = `${cased}${fields.caseKind === "upper" ? extPart.toUpperCase() : extPart.toLowerCase()}`;
      break;
    }
    case "prefix_suffix": {
      body = `${fields.prefix}${target}${fields.suffix}`;
      break;
    }
  }
  return { name: `${body}${tail}`, error: null };
}

/**
 * Compute the preview rows: same length and order as `items`, with per-row validation, duplicate
 * and sibling-collision detection. An unchanged name is valid and `changed:false`.
 */
export function computePreview(items: readonly RenameItem[], spec: RenameSpec): PreviewRow[] {
  const matcher = buildRegex(spec.fields);
  const rows = items.map((item, index) => {
    const transformed = transform(item, index, spec, matcher);
    if (transformed.error !== null) {
      return {
        name: item.name,
        newName: item.name,
        error: transformed.error,
        changed: false,
      };
    }
    const error = validateName(transformed.name);
    return {
      name: item.name,
      newName: transformed.name,
      error,
      changed: transformed.name !== item.name,
    };
  });
  const counts = new Map<string, number>();
  const unchanged = new Set<string>();
  for (const row of rows) {
    if (row.error === null) {
      const key = row.newName.toLowerCase();
      if (row.changed) {
        counts.set(key, (counts.get(key) ?? 0) + 1);
      } else {
        // An unchanged row stays where it is, so its name is still occupied by this batch.
        unchanged.add(key);
      }
    }
  }
  const existing = new Set(spec.existing.map((name) => name.toLowerCase()));
  for (const row of rows) {
    if (row.error !== null || !row.changed) {
      continue;
    }
    const key = row.newName.toLowerCase();
    if ((counts.get(key) ?? 0) > 1) {
      row.error = DUPLICATE;
    } else if (existing.has(key) || unchanged.has(key)) {
      row.error = EXISTS;
    }
  }
  return rows;
}

/** The dialog's count line: "N of M can be renamed". */
export function countsOf(rows: readonly PreviewRow[]): Counts {
  return {
    total: rows.length,
    renamable: rows.filter((row) => row.error === null && row.changed).length,
    errors: rows.filter((row) => row.error !== null).length,
    changed: rows.filter((row) => row.error === null && row.changed).length,
  };
}

/** The Apply gate: at least one renamable row and no errors anywhere in the batch. */
export function canApply(rows: readonly PreviewRow[]): boolean {
  const counts = countsOf(rows);
  return counts.renamable > 0 && counts.errors === 0;
}

/** The status word the preview table paints for one row. */
export function rowStatus(row: PreviewRow): string {
  if (row.error !== null) {
    return "blocked";
  }
  return row.changed ? "rename" : "unchanged";
}

/** The exact request body `files_rename_batch` receives (the engine re-validates it). */
export function renameBatchRequest(
  workspace: string,
  dir: string,
  rows: readonly PreviewRow[],
  dryRun: boolean,
): {
  workspace: string;
  dir: string;
  items: Array<{ from: string; to: string }>;
  dry_run: boolean;
  confirm: boolean;
} {
  return {
    workspace,
    dir,
    items: rows.map((row) => ({ from: row.name, to: row.newName })),
    dry_run: dryRun,
    confirm: !dryRun,
  };
}
