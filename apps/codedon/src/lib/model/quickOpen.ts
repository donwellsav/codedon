/**
 * The palette / quick-open view-model (phase B6, research §6.2/§6.5): one component, three modes,
 * VS Code-style prefix modes, sections (Recent/Commands/Files/Symbols), live chords and honest
 * counts. Ranking is `rank.ts`; this module composes candidates, sections, caps and empty states.
 *
 * Command chords are never literals: they come from the resolved keymap snapshot (defaults come from
 * `contract/default-keymap.json` through the same snapshot), so the palette footer, the menu and the
 * dispatcher can never disagree.
 */

import { COMMAND_IDS, COMMANDS, commandLabel, type CommandId } from "./commands";
import type { KeymapSnapshot } from "./keymap";
import { primaryChord } from "./keymap";
import { rankItems, type RankItem } from "./rank";

/** The three entry points (the old product had two overlays; VS Code has three). */
export type PaletteMode = "palette" | "quickopen" | "unified";

/** The prefix modes inside the input. */
export type PrefixMode = "commands" | "symbols" | "content" | "line" | "mixed";

export interface PrefixParse {
  mode: PrefixMode;
  /** The text after the prefix. */
  text: string;
  /** The prefix character, for the mode chip. */
  prefix: string | null;
}

/** Parse `>` (commands), `@` (symbols), `#` (content search) and `:` (go to line). */
export function parsePrefix(query: string): PrefixParse {
  const trimmed = query;
  if (trimmed.startsWith(">")) {
    return { mode: "commands", text: trimmed.slice(1).trim(), prefix: ">" };
  }
  if (trimmed.startsWith("@")) {
    return { mode: "symbols", text: trimmed.slice(1).trim(), prefix: "@" };
  }
  if (trimmed.startsWith("#")) {
    return { mode: "content", text: trimmed.slice(1).trim(), prefix: "#" };
  }
  if (trimmed.startsWith(":")) {
    return { mode: "line", text: trimmed.slice(1).trim(), prefix: ":" };
  }
  return { mode: "mixed", text: trimmed.trim(), prefix: null };
}

/** A candidate file from the engine (`GET /v1/search/paths`). */
export interface FileCandidate {
  path: string;
  lang: string;
}

/** A symbol hit from the engine (`GET /v1/search/symbols`). */
export interface SymbolCandidate {
  path: string;
  name: string;
  kind: string;
  container?: string;
  line: number;
}

/** A recent file row (`GET /v1/recent/files`). */
export interface RecentFile {
  path: string;
  opened_at: string;
}

/** One rendered palette row. */
export interface PaletteRow {
  id: string;
  section: "recent" | "commands" | "files" | "symbols";
  label: string;
  description?: string;
  path?: string;
  /** The command to run (commands rows). */
  command?: string;
  /** The live chord hint (commands rows). */
  chord?: string | null;
  /** The category pill (commands rows). */
  category?: string;
  /** The symbol kind pill. */
  kind?: string;
  /** The workspace for file/symbol rows. */
  workspace?: string;
  line?: number;
}

export interface PaletteSection {
  key: PaletteRow["section"];
  label: string;
  rows: PaletteRow[];
}

export interface PaletteInput {
  mode: PaletteMode;
  query: string;
  /** The availability predicate (`when` resolved against shell state). */
  available: (command: CommandId) => boolean;
  /** The live keymap snapshot (null before it loads). */
  keymap: KeymapSnapshot | null;
  files: FileCandidate[];
  symbols: SymbolCandidate[];
  recentFiles: RecentFile[];
  recentCommands: CommandId[];
  /** The workspace id the file/symbol rows belong to. */
  workspace: string | null;
  /** `now` for the recency bonus (ms). */
  now: number;
  /** The engine truncated the file/symbol candidate lists. */
  truncatedFiles?: boolean;
  truncatedSymbols?: boolean;
  /** Empty-state reasons. */
  indexState?: string | null;
  hasWorkspace?: boolean;
}

export interface PaletteView {
  mode: PaletteMode;
  prefix: PrefixMode;
  sections: PaletteSection[];
  /** The actual rendered row count (never a fabricated total). */
  count: number;
  countLabel: string;
  footer: string;
  /** The empty state sentence (null when there are rows). */
  empty: string | null;
  /** A route command for the empty state's action (e.g. rebuild the index). */
  emptyAction: { label: string; command: string } | null;
  contentQuery: string | null;
}

const SECTION_LABELS: Record<PaletteRow["section"], string> = {
  recent: "Recent",
  commands: "Commands",
  files: "Files",
  symbols: "Symbols",
};

const MAX_COMMANDS = 60;
const MAX_FILES = 200;
const MAX_SYMBOLS = 100;

function basename(path: string): string {
  const segments = path.split("/");
  return segments[segments.length - 1] ?? path;
}

function dirname(path: string): string {
  const index = path.lastIndexOf("/");
  return index < 0 ? "" : path.slice(0, index);
}

function ageOf(iso: string | undefined, now: number): number | undefined {
  if (iso === undefined) {
    return undefined;
  }
  const parsed = Date.parse(iso);
  return Number.isNaN(parsed) ? undefined : Math.max(0, now - parsed);
}

function commandRows(input: PaletteInput, ids: CommandId[]): PaletteRow[] {
  const items: Array<RankItem & { command: CommandId }> = [];
  ids.forEach((command, index) => {
    const spec = COMMANDS[command];
    items.push({
      id: command,
      label: spec.label,
      description: `${spec.description} ${spec.keywords.join(" ")}`,
      index,
      command,
    });
  });
  const ranked = rankItems(items, input.query.startsWith(">") ? input.query.slice(1) : input.query);
  return ranked.slice(0, MAX_COMMANDS).map(({ item }) => {
    const command = item.command;
    const spec = COMMANDS[command];
    return {
      id: `command:${command}`,
      section: "commands" as const,
      label: spec.label,
      description: spec.description,
      command,
      chord: primaryChord(input.keymap, command),
      category: spec.category,
    };
  });
}

function fileRows(input: PaletteInput, files: FileCandidate[]): PaletteRow[] {
  interface RankedFile extends RankItem {
    file: FileCandidate;
  }
  const withAge = files.map((file, index): RankedFile => {
    const recent = input.recentFiles.find((candidate) => candidate.path === file.path);
    const ageMs = ageOf(recent?.opened_at, input.now);
    const rankItem: RankedFile = {
      id: file.path,
      label: basename(file.path),
      description: dirname(file.path),
      path: file.path,
      index,
      file,
    };
    if (ageMs !== undefined) {
      rankItem.ageMs = ageMs;
    }
    return rankItem;
  });
  const ranked = rankItems(withAge, input.query);
  return ranked.slice(0, MAX_FILES).map(({ item }) => {
    const row: PaletteRow = {
      id: `file:${item.file.path}`,
      section: "files",
      label: basename(item.file.path),
      description: dirname(item.file.path),
      path: item.file.path,
      kind: item.file.lang,
    };
    if (input.workspace !== null) {
      row.workspace = input.workspace;
    }
    return row;
  });
}

function symbolRows(input: PaletteInput): PaletteRow[] {
  interface RankedSymbol extends RankItem {
    symbol: SymbolCandidate;
  }
  const withIndex = input.symbols.map((symbol, index): RankedSymbol => ({
    id: `${symbol.path}:${symbol.line}:${symbol.name}`,
    label: symbol.name,
    description: `${symbol.kind}${symbol.container === undefined ? "" : ` · ${symbol.container}`} · ${symbol.path}`,
    path: symbol.path,
    index,
    symbol,
  }));
  const ranked = rankItems(withIndex, input.query);
  return ranked.slice(0, MAX_SYMBOLS).map(({ item }) => {
    const row: PaletteRow = {
      id: `symbol:${item.symbol.path}:${item.symbol.line}:${item.symbol.name}`,
      section: "symbols",
      label: item.symbol.name,
      description: `${item.symbol.kind}${item.symbol.container === undefined ? "" : ` · ${item.symbol.container}`} · ${item.symbol.path}`,
      path: item.symbol.path,
      kind: item.symbol.kind,
      line: item.symbol.line,
    };
    if (input.workspace !== null) {
      row.workspace = input.workspace;
    }
    return row;
  });
}

function recentFileRows(input: PaletteInput): PaletteRow[] {
  if (input.query.trim().length > 0) {
    return [];
  }
  return input.recentFiles.slice(0, 20).map((file) => {
    const row: PaletteRow = {
      id: `file:${file.path}`,
      section: "recent",
      label: basename(file.path),
      description: dirname(file.path),
      path: file.path,
    };
    if (input.workspace !== null) {
      row.workspace = input.workspace;
    }
    return row;
  });
}

function recentCommandRows(input: PaletteInput): PaletteRow[] {
  if (input.query.trim().length > 0) {
    return [];
  }
  return input.recentCommands
    .filter((command) => input.available(command))
    .slice(0, 5)
    .map((command) => ({
      id: `command:${command}`,
      section: "recent" as const,
      label: commandLabel(command),
      description: COMMANDS[command].description,
      command,
      chord: primaryChord(input.keymap, command),
      category: COMMANDS[command].category,
    }));
}

function group(rows: PaletteRow[]): PaletteSection[] {
  const order: PaletteRow["section"][] = ["recent", "commands", "files", "symbols"];
  const sections: PaletteSection[] = [];
  for (const key of order) {
    const sectionRows = rows.filter((row) => row.section === key);
    if (sectionRows.length > 0) {
      sections.push({ key, label: SECTION_LABELS[key], rows: sectionRows });
    }
  }
  return sections;
}

/** The chord text the footer shows, from the snapshot (never a literal). */
export function footerShortcuts(input: PaletteInput): string {
  const palette = primaryChord(input.keymap, "command.palette");
  const quick = primaryChord(input.keymap, "quick.open");
  const parts = ["↑↓ Enter Esc"];
  if (quick !== null) {
    parts.push(`${quick} files`);
  }
  if (palette !== null) {
    parts.push(`${palette} commands`);
  }
  return parts.join(" · ");
}

function emptyState(
  input: PaletteInput,
  prefix: PrefixMode,
): { empty: string | null; action: { label: string; command: string } | null } {
  if (input.mode === "quickopen" && input.hasWorkspace !== true) {
    return {
      empty: "No workspace open — open a folder to search its files.",
      action: { label: "Open folder…", command: "workspace.open" },
    };
  }
  if (
    (input.mode === "quickopen" || input.mode === "unified") &&
    input.truncatedFiles !== true &&
    input.files.length === 0
  ) {
    if (
      input.indexState !== null &&
      input.indexState !== undefined &&
      input.indexState !== "ready"
    ) {
      return {
        empty: "No files match — the index has not been built yet.",
        action: { label: "Rebuild index", command: "activity.jobs" },
      };
    }
  }
  if (prefix === "commands") {
    return {
      empty: `No command matches “${input.query.slice(1).trim()}”. Try a shorter query.`,
      action: null,
    };
  }
  if (prefix === "symbols") {
    return { empty: `No symbol matches “${input.query.slice(1).trim()}”.`, action: null };
  }
  return {
    empty: `No results for “${input.query.trim()}”. Try a shorter query, or > for commands.`,
    action: null,
  };
}

/** Build the whole palette view from the candidates. */
export function buildPalette(input: PaletteInput): PaletteView {
  const parse = parsePrefix(input.query);
  const rows: PaletteRow[] = [];
  let prefix: PrefixMode;

  if (parse.mode === "content") {
    // `#` routes the query to the Search activity; the palette does not build a second search UI.
    return {
      mode: input.mode,
      prefix: "content",
      sections: [],
      count: 0,
      countLabel: `Search for “${parse.text}”`,
      footer: footerShortcuts(input),
      empty: "Press Enter to search the workspace content.",
      emptyAction: { label: "Search content", command: "view.search" },
      contentQuery: parse.text,
    };
  }
  if (parse.mode === "line") {
    return {
      mode: input.mode,
      prefix: "line",
      sections: [],
      count: 0,
      countLabel: parse.text.length === 0 ? "Type a line number" : `Go to line ${parse.text}`,
      footer: footerShortcuts(input),
      empty: "Go to line runs in the focused editor.",
      emptyAction: null,
      contentQuery: null,
    };
  }

  const queryText = parse.mode === "mixed" ? parse.text : parse.text;
  const effective: PaletteInput = { ...input, query: queryText };
  const commandIds = COMMAND_IDS.filter((command) => input.available(command));

  if (input.mode === "palette" || parse.mode === "commands") {
    if (queryText.length === 0 && input.mode === "palette") {
      rows.push(...recentCommandRows(effective));
    }
    rows.push(...commandRows(effective, commandIds));
    prefix = "commands";
  } else if (input.mode === "quickopen") {
    if (queryText.length === 0) {
      rows.push(...recentFileRows(effective));
    } else if (queryText.length >= 2) {
      rows.push(...fileRows(effective, input.files));
    } else if (input.files.length > 0) {
      // One typed character: rank the already-known candidates only (no engine call, §6.5).
      rows.push(...fileRows(effective, input.files));
    }
    prefix = "mixed";
  } else if (parse.mode === "symbols") {
    rows.push(...symbolRows(effective));
    prefix = "symbols";
  } else {
    // unified: recents on an empty query, then commands + files + symbols.
    if (queryText.length === 0) {
      rows.push(...recentCommandRows(effective));
      rows.push(...recentFileRows(effective));
    }
    rows.push(...commandRows(effective, commandIds));
    if (queryText.length >= 2) {
      rows.push(...fileRows(effective, input.files));
      rows.push(...symbolRows(effective));
    } else if (input.files.length > 0) {
      rows.push(...fileRows(effective, input.files));
    }
    prefix = "mixed";
  }

  // A command row must not appear twice (recent + list) at an empty query.
  const seen = new Set<string>();
  const uniqueRows = rows
    .filter((row) => {
      const command = row.command;
      if (row.section !== "recent") {
        return true;
      }
      if (command !== undefined) {
        const other = rows.some(
          (candidate) => candidate.command === command && candidate.section !== "recent",
        );
        if (other) {
          return false;
        }
      }
      return true;
    })
    .filter((row) => {
      if (seen.has(row.id)) {
        return false;
      }
      seen.add(row.id);
      return true;
    });

  const sections = group(uniqueRows);
  const count = uniqueRows.length;
  const truncation: string[] = [];
  if (input.truncatedFiles === true) {
    truncation.push("more files match — refine");
  }
  if (input.truncatedSymbols === true) {
    truncation.push("more symbols match — refine");
  }
  const countLabel = `${count} result${count === 1 ? "" : "s"}${truncation.length > 0 ? ` · ${truncation.join(" · ")}` : ""}`;
  const empty = count === 0 ? emptyState(effective, prefix) : { empty: null, action: null };
  return {
    mode: input.mode,
    prefix,
    sections,
    count,
    countLabel,
    footer: footerShortcuts(input),
    empty: empty.empty,
    emptyAction: empty.action,
    contentQuery: null,
  };
}
