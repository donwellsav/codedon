/**
 * The keybinding-editor view model (the `Settings → Keys` surface).
 *
 * The Rust resolver owns the precedence, conflicts and reserved-chord rules; this module only
 * arranges the resolved snapshot for display and validates an imported keymap before the shell
 * writes it. It is framework-free (the repo's `lib/model/**` boundary) so the cases are Vitest
 * tests, not screenshots.
 *
 * The four lists the old product's keymap editor had, and this one keeps:
 *  - every command grouped by category, with the live chord(s) and the binding's `when` context;
 *  - the unbound commands (a command with no binding at all — a coverage error, shown, never hidden);
 *  - the problems/conflicts the resolver reported (`snapshot.problems`, `snapshot.conflicts`);
 *  - the reserved chords for the current platform, so the recorder can name the rule it refuses.
 */
import { COMMAND_IDS, COMMANDS, commandLabel, type CommandId } from "./commands";
import {
  contextLabel,
  KEYMAP_CONTEXTS,
  parseChord,
  platformSequence,
  type KeymapBinding,
  type KeymapContext,
  type KeymapSnapshot,
} from "./keymap";

/** Hidden hooks used by the shell's `keymap_inspect` response (Rust `KeymapInspection`). */
export interface KeymapInspectionMatch {
  command: string;
  context: KeymapContext;
  source: "default" | "user" | "legacy";
  group: number;
  active: boolean;
}

export interface KeymapInspection {
  sequence: string;
  matches: KeymapInspectionMatch[];
  winner?: string | null;
  reason?: string | null;
}

/** One binding as the editor paints it. */
export interface KeymapBindingView {
  sequence: string;
  display: string;
  context: KeymapContext;
  source: KeymapBinding["source"];
  accelerator?: string;
}

/** One command row. */
export interface KeymapCommandRow {
  command: CommandId;
  label: string;
  category: string;
  description: string;
  action: string;
  bindings: KeymapBindingView[];
  unbound: boolean;
  /** The first problem that names a chord of this command, when one does. */
  problem?: string;
}

/** A category group in display order. */
export interface KeymapCategoryGroup {
  category: string;
  rows: KeymapCommandRow[];
}

/** The whole editor model. */
export interface KeymapEditorModel {
  rows: KeymapCommandRow[];
  groups: KeymapCategoryGroup[];
  totalCommands: number;
  boundCommands: number;
  bindingCount: number;
  unbound: KeymapCommandRow[];
  conflictCount: number;
  problemCount: number;
  reserved: KeymapSnapshot["reserved"];
}

/** The category order the keymap editor uses (most-used surfaces first). */
const CATEGORY_ORDER = [
  "View",
  "File",
  "Go",
  "Preferences",
  "Workspace",
  "Engine",
  "Help",
  "Developer",
];

function categoryRank(category: string): number {
  const index = CATEGORY_ORDER.indexOf(category);
  return index === -1 ? CATEGORY_ORDER.length : index;
}

/** A primary-first order: the chord with a real modifier before a bare function key. */
function bindingRank(binding: KeymapBindingView): [number, number, string] {
  const modified = /(^| )(Mod|Ctrl|Alt|Meta|Shift)\+/.test(binding.sequence) ? 0 : 1;
  return [binding.source === "user" ? 0 : 1, modified, binding.sequence];
}

/** Every binding of one command, primary first (the shell's `bindings` order as a tie-break). */
export function commandBindings(
  snapshot: KeymapSnapshot | null,
  command: string,
): KeymapBindingView[] {
  if (snapshot === null) {
    return [];
  }
  return snapshot.bindings
    .filter((binding) => binding.command === command)
    .map((binding) => ({
      sequence: binding.sequence,
      display: binding.display,
      context: binding.context,
      source: binding.source,
      ...(binding.accelerator === undefined ? {} : { accelerator: binding.accelerator }),
    }))
    .sort((left, right) => {
      const [leftSource, leftModifier, leftSequence] = bindingRank(left);
      const [rightSource, rightModifier, rightSequence] = bindingRank(right);
      return (
        leftSource - rightSource ||
        leftModifier - rightModifier ||
        leftSequence.localeCompare(rightSequence)
      );
    });
}

/** Build the editor model from the resolved snapshot. A command with no binding is not hidden. */
export function keymapEditorModel(snapshot: KeymapSnapshot | null): KeymapEditorModel {
  const rows: KeymapCommandRow[] = COMMAND_IDS.map((command) => {
    const spec = COMMANDS[command];
    const bindings = commandBindings(snapshot, command);
    const problem =
      snapshot === null
        ? undefined
        : snapshot.problems.find(
            (candidate) =>
              candidate.binding !== undefined &&
              bindings.some((binding) => binding.sequence === candidate.binding),
          )?.message;
    return {
      command,
      label: commandLabel(command),
      category: spec.category,
      description: spec.description,
      action: spec.action,
      bindings,
      unbound: bindings.length === 0,
      ...(problem === undefined ? {} : { problem }),
    };
  });
  const groups: KeymapCategoryGroup[] = [];
  for (const row of rows) {
    const group = groups.find((candidate) => candidate.category === row.category);
    if (group === undefined) {
      groups.push({ category: row.category, rows: [row] });
    } else {
      group.rows.push(row);
    }
  }
  groups.sort((left, right) => categoryRank(left.category) - categoryRank(right.category));
  return {
    rows,
    groups,
    totalCommands: rows.length,
    boundCommands: rows.filter((row) => !row.unbound).length,
    bindingCount: rows.reduce((total, row) => total + row.bindings.length, 0),
    unbound: rows.filter((row) => row.unbound),
    conflictCount: snapshot?.conflicts.length ?? 0,
    problemCount: snapshot?.problems.length ?? 0,
    reserved: snapshot?.reserved ?? [],
  };
}

/** Filter by label, command id, category, chord or `when` context. */
export function filterKeymapRows(rows: KeymapCommandRow[], query: string): KeymapCommandRow[] {
  const needle = query.trim().toLowerCase();
  if (needle.length === 0) {
    return rows;
  }
  return rows.filter(
    (row) =>
      row.label.toLowerCase().includes(needle) ||
      row.command.toLowerCase().includes(needle) ||
      row.category.toLowerCase().includes(needle) ||
      row.bindings.some(
        (binding) =>
          binding.sequence.toLowerCase().includes(needle) ||
          binding.display.toLowerCase().includes(needle) ||
          binding.context.includes(needle) ||
          contextLabel(binding.context).toLowerCase().includes(needle),
      ),
  );
}

/** The count line under the table ("56 bindings · 48 commands · 0 conflicts · 0 unbound"). */
export function keymapCountLine(model: KeymapEditorModel): string {
  const noun = (count: number, word: string): string => `${count} ${word}${count === 1 ? "" : "s"}`;
  return [
    noun(model.bindingCount, "binding"),
    noun(model.boundCommands, "bound command"),
    model.unbound.length === 0 ? "no unbound commands" : `${model.unbound.length} unbound`,
    model.conflictCount === 0 ? "no conflicts" : noun(model.conflictCount, "conflict"),
  ].join(" · ");
}

/** The export document: the current *effective* bindings as an importable `keymap.json` value. */
export function keymapExportDocument(snapshot: KeymapSnapshot): string {
  const byContext = new Map<KeymapContext, Map<string, string>>();
  for (const binding of snapshot.bindings) {
    let bindings = byContext.get(binding.context);
    if (bindings === undefined) {
      bindings = new Map();
      byContext.set(binding.context, bindings);
    }
    // A later binding of the same chord in the same context wins (the resolver's rule); keep the
    // last write so the exported file round-trips to the same resolved snapshot.
    bindings.set(binding.sequence, binding.command);
  }
  const groups = KEYMAP_CONTEXTS.filter((context) => byContext.has(context)).map((context) => {
    const bindings = byContext.get(context)!;
    return {
      context,
      bindings: Object.fromEntries(
        [...bindings.entries()].sort(([left], [right]) => left.localeCompare(right)),
      ),
    };
  });
  return `${JSON.stringify({ schema: "codedon-keymap/1", groups }, null, 2)}\n`;
}

/** One importable binding the shell still has to write. */
export interface KeymapImportBinding {
  command: string;
  sequence: string;
  context: KeymapContext;
}

/** The validated import plan (the caller writes the bindings through `keymap_set_binding`). */
export interface KeymapImportPlan {
  bindings: KeymapImportBinding[];
  groups: number;
  refused: number;
  problems: string[];
}

/**
 * Validate an imported `keymap.json` against the live snapshot before anything is written.
 *
 * Accepted shape: `{ "groups": [{ "context": "global", "bindings": { "Mod+Shift+P": "command.palette" } }] }`
 * (the same shape the shell reads, so the export round-trips). Reserved chords, unknown commands,
 * unknown contexts, malformed chords and two commands claiming one chord in one context are
 * refused per binding and reported, never silently dropped.
 */
export function parseKeymapImport(text: string, snapshot: KeymapSnapshot): KeymapImportPlan {
  const problems: string[] = [];
  let document: unknown;
  try {
    document = JSON.parse(text);
  } catch (error) {
    return {
      bindings: [],
      groups: 0,
      refused: 0,
      problems: [`The file is not JSON: ${error instanceof Error ? error.message : String(error)}`],
    };
  }
  const groupsValue = (document as { groups?: unknown }).groups;
  if (!Array.isArray(groupsValue)) {
    return {
      bindings: [],
      groups: 0,
      refused: 0,
      problems: ["The keymap must be an object with a `groups` array."],
    };
  }
  const bindings: KeymapImportBinding[] = [];
  const claimed = new Map<string, string>();
  let refused = 0;
  groupsValue.forEach((raw, groupIndex) => {
    const group = raw as { context?: unknown; bindings?: unknown };
    const context = typeof group.context === "string" ? group.context : "global";
    if (!KEYMAP_CONTEXTS.includes(context as KeymapContext)) {
      refused += 1;
      problems.push(`Group ${groupIndex}: unknown context \`${context}\`.`);
      return;
    }
    if (
      group.bindings === null ||
      typeof group.bindings !== "object" ||
      Array.isArray(group.bindings)
    ) {
      refused += 1;
      problems.push(`Group ${groupIndex}: the group has no \`bindings\` object.`);
      return;
    }
    for (const [sequence, command] of Object.entries(group.bindings as Record<string, unknown>)) {
      if (typeof command !== "string" || !COMMAND_IDS.includes(command as CommandId)) {
        refused += 1;
        problems.push(`\`${sequence}\` binds an unknown command \`${String(command)}\`.`);
        continue;
      }
      let canonical: string;
      try {
        canonical = parseChord(sequence).canonical;
      } catch (error) {
        refused += 1;
        problems.push(
          `\`${sequence}\` is not a valid chord: ${error instanceof Error ? error.message : String(error)}`,
        );
        continue;
      }
      if (snapshot.reserved.some((reserved) => reserved.sequence === canonical)) {
        refused += 1;
        const reason = snapshot.reserved.find(
          (reserved) => reserved.sequence === canonical,
        )?.reason;
        problems.push(`\`${canonical}\` is reserved: ${reason ?? "the platform owns it"}.`);
        continue;
      }
      const claim = `${context}|${platformSequence(canonical, snapshot.platform)}`;
      const previous = claimed.get(claim);
      if (previous !== undefined) {
        if (previous !== command) {
          refused += 1;
          problems.push(
            `\`${canonical}\` in the ${context} context is claimed by both \`${previous}\` and \`${command}\`.`,
          );
        }
        continue;
      }
      claimed.set(claim, command);
      bindings.push({ command, sequence: canonical, context: context as KeymapContext });
    }
  });
  return { bindings, groups: groupsValue.length, refused, problems };
}

/** The conflict/inspector panel model. */
export interface KeymapConflictView {
  sequence: string;
  context: KeymapContext;
  commands: string[];
  winner: string;
  severity: "error";
}

export function keymapConflictView(snapshot: KeymapSnapshot): {
  conflicts: KeymapConflictView[];
  problems: KeymapSnapshot["problems"];
  reserved: KeymapSnapshot["reserved"];
} {
  return {
    conflicts: snapshot.conflicts,
    problems: snapshot.problems,
    reserved: snapshot.reserved,
  };
}

/** A stable one-line description of an inspection ("Mod+Shift+E → view.explorer (global)"). */
export function inspectionSummary(inspection: KeymapInspection): string {
  if (inspection.matches.length === 0) {
    return inspection.reason ?? `${inspection.sequence} is unbound.`;
  }
  if (inspection.winner === undefined || inspection.winner === null) {
    return inspection.reason ?? `${inspection.sequence} is bound, but not in the current context.`;
  }
  return `${inspection.sequence} runs ${inspection.winner}.`;
}
