/**
 * The Settings → Keys view-model gates: grouping by category, unbound detection, search, the
 * export document (which must round-trip through the import validator), import refusal rules and
 * the inspector summary. No React is involved, so these are the cases the UI cannot silently drop.
 */
import { describe, expect, it } from "vitest";

import { COMMAND_IDS } from "../commands";
import { KEYMAP_SNAPSHOT, keymapSnapshot } from "../../../test/b6Fakes";
import {
  commandBindings,
  filterKeymapRows,
  inspectionSummary,
  keymapConflictView,
  keymapCountLine,
  keymapEditorModel,
  keymapExportDocument,
  parseKeymapImport,
} from "../keymapEditor";
import type { KeymapSnapshot } from "../keymap";

describe("the keymap editor model", () => {
  it("lists every command, grouped by category, with no command hidden", () => {
    const model = keymapEditorModel(KEYMAP_SNAPSHOT);
    expect(model.totalCommands).toBe(COMMAND_IDS.length);
    expect(model.rows.map((row) => row.command).sort()).toEqual([...COMMAND_IDS].sort());
    expect(model.boundCommands).toBe(COMMAND_IDS.length);
    expect(model.unbound).toHaveLength(0);
    expect(model.bindingCount).toBe(KEYMAP_SNAPSHOT.bindings.length);
    // Every row belongs to exactly one group and the groups follow the fixed order.
    const grouped = model.groups.flatMap((group) => group.rows.map((row) => row.command));
    expect(grouped.sort()).toEqual([...COMMAND_IDS].sort());
    const categories = model.groups.map((group) => group.category);
    expect(categories[0]).toBe("View");
    expect(new Set(categories).size).toBe(categories.length);
    for (const group of model.groups) {
      for (const row of group.rows) {
        expect(row.category).toBe(group.category);
      }
    }
  });

  it("shows the primary chord first and the alternate after it", () => {
    const palette = commandBindings(KEYMAP_SNAPSHOT, "command.palette");
    expect(palette.length).toBe(2);
    expect(palette[0]?.sequence).toBe("Mod+Shift+P");
    expect(palette[1]?.sequence).toBe("F1");
    const terminal = commandBindings(KEYMAP_SNAPSHOT, "dock.terminal");
    expect(terminal.map((binding) => binding.sequence)).toEqual([
      "Ctrl+Backquote",
      "Ctrl+J",
      "Mod+Shift+J",
    ]);
    expect(commandBindings(KEYMAP_SNAPSHOT, "nope.command")).toEqual([]);
  });

  it("shows the binding's when context", () => {
    const model = keymapEditorModel(KEYMAP_SNAPSHOT);
    const nextTab = model.rows.find((row) => row.command === "tab.next");
    expect(nextTab?.bindings.map((binding) => binding.context)).toEqual(
      expect.arrayContaining(["global", "editor"]),
    );
    const problems = model.rows.find((row) => row.command === "activity.problems");
    expect(problems?.bindings.map((binding) => binding.context)).toContain("editor");
  });

  it("reports unbound commands instead of hiding them", () => {
    const snapshot: KeymapSnapshot = {
      ...KEYMAP_SNAPSHOT,
      bindings: KEYMAP_SNAPSHOT.bindings.filter((binding) => binding.command !== "keymap.inspect"),
    };
    const model = keymapEditorModel(snapshot);
    expect(model.unbound.map((row) => row.command)).toEqual(["keymap.inspect"]);
    expect(model.boundCommands).toBe(COMMAND_IDS.length - 1);
    expect(keymapCountLine(model)).toContain("1 unbound");
  });

  it("filters by label, category, chord and context", () => {
    const model = keymapEditorModel(KEYMAP_SNAPSHOT);
    const byLabel = filterKeymapRows(model.rows, "command palette");
    expect(byLabel.map((row) => row.command)).toContain("command.palette");
    const byChord = filterKeymapRows(model.rows, "ctrl+shift+g");
    expect(byChord.map((row) => row.command)).toContain("activity.changes");
    const byContext = filterKeymapRows(model.rows, "terminal focused");
    expect(byContext.map((row) => row.command)).toContain("dock.terminal");
    expect(filterKeymapRows(model.rows, "no-such-thing")).toEqual([]);
    expect(filterKeymapRows(model.rows, "  ")).toHaveLength(model.rows.length);
  });

  it("counts conflicts and passes the resolver's problems through", () => {
    const conflicted: KeymapSnapshot = {
      ...KEYMAP_SNAPSHOT,
      conflicts: [
        {
          sequence: "Mod+Shift+E",
          context: "global",
          commands: ["view.explorer", "view.search"],
          winner: "view.search",
          severity: "error",
        },
      ],
      problems: [
        {
          code: "conflict",
          severity: "error",
          message: "Mod+Shift+E is bound to view.explorer, view.search",
          binding: "Mod+Shift+E",
        },
      ],
    };
    const model = keymapEditorModel(conflicted);
    expect(model.conflictCount).toBe(1);
    expect(model.problemCount).toBe(1);
    const view = keymapConflictView(conflicted);
    expect(view.conflicts[0]?.winner).toBe("view.search");
    expect(view.problems[0]?.code).toBe("conflict");
    expect(view.reserved.some((chord) => chord.sequence === "Mod+W")).toBe(true);
  });
});

describe("the keymap export/import contract", () => {
  it("exports every effective binding in a document the importer accepts", () => {
    const document = keymapExportDocument(KEYMAP_SNAPSHOT);
    const parsed = JSON.parse(document) as {
      schema: string;
      groups: Array<{ context: string; bindings: Record<string, string> }>;
    };
    expect(parsed.schema).toBe("codedon-keymap/1");
    const flat = parsed.groups.flatMap((group) =>
      Object.entries(group.bindings).map(([sequence, command]) => ({
        context: group.context,
        sequence,
        command,
      })),
    );
    expect(flat.length).toBe(KEYMAP_SNAPSHOT.bindings.length);
    const plan = parseKeymapImport(document, KEYMAP_SNAPSHOT);
    expect(plan.problems).toEqual([]);
    expect(plan.refused).toBe(0);
    expect(plan.bindings).toHaveLength(KEYMAP_SNAPSHOT.bindings.length);
    expect(plan.bindings).toContainEqual({
      command: "command.palette",
      sequence: "Mod+Shift+P",
      context: "global",
    });
  });

  it("refuses reserved, unknown, malformed and duplicate bindings with a reason each", () => {
    const plan = parseKeymapImport(
      JSON.stringify({
        groups: [
          {
            context: "global",
            bindings: {
              "Mod+W": "tab.close",
              "Nope+P": "quick.open",
              "Ctrl+Alt+U": "nope.command",
              "Ctrl+Alt+Y": "quick.open",
            },
          },
          { context: "global", bindings: { "Ctrl+Alt+Y": "file.save" } },
          { context: "not-a-context", bindings: { "Ctrl+Alt+Z": "file.save" } },
          { context: "global", bindings: "nope" },
          { context: "global", bindings: { "Ctrl+Alt+N": "file.save" } },
        ],
      }),
      KEYMAP_SNAPSHOT,
    );
    expect(plan.refused).toBe(6);
    expect(plan.problems.join("\n")).toContain("reserved");
    expect(plan.problems.join("\n")).toContain("unknown command");
    expect(plan.problems.join("\n")).toContain("not a valid chord");
    expect(plan.problems.join("\n")).toContain("unknown context");
    expect(plan.problems.join("\n")).toContain("has no `bindings` object");
    expect(plan.bindings).toEqual([
      { command: "quick.open", sequence: "Ctrl+Alt+Y", context: "global" },
      { command: "file.save", sequence: "Ctrl+Alt+N", context: "global" },
    ]);
  });

  it("keeps the macOS reserved set out of a Windows import and in a macOS one", () => {
    const text = JSON.stringify({
      groups: [{ context: "global", bindings: { "Mod+Space": "command.palette" } }],
    });
    const windows = parseKeymapImport(text, keymapSnapshot("windows"));
    expect(windows.refused).toBe(0);
    expect(windows.bindings).toHaveLength(1);
    const macos = parseKeymapImport(text, keymapSnapshot("macos"));
    expect(macos.refused).toBe(1);
    expect(macos.problems[0]).toContain("macOS");
  });

  it("explains the inspector result", () => {
    expect(
      inspectionSummary({
        sequence: "Mod+Shift+E",
        matches: [
          {
            command: "view.explorer",
            context: "global",
            source: "default",
            group: 0,
            active: true,
          },
        ],
        winner: "view.explorer",
      }),
    ).toBe("Mod+Shift+E runs view.explorer.");
    expect(inspectionSummary({ sequence: "Mod+Shift+Q", matches: [] })).toContain("unbound");
    expect(
      inspectionSummary({
        sequence: "Ctrl+PageDown",
        matches: [
          { command: "tab.next", context: "editor", source: "default", group: 4, active: false },
        ],
      }),
    ).toContain("not in the current context");
  });
});
