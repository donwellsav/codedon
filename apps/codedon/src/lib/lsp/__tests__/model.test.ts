import { describe, expect, it } from "vitest";

import {
  checkProblemRows,
  checkSeverity,
  codeActionEntries,
  completionEntries,
  configServerJson,
  filterProblems,
  hoverText,
  inlayHintRows,
  lintRows,
  locationsFrom,
  lspProblemRows,
  outlineFrom,
  parseConfigJson,
  planSummary,
  problemCounts,
  problemPosition,
  semanticTokenRows,
  severityName,
  symbolKindName,
  workspaceSymbolRows,
  type ProblemRow,
} from "../model";
import type { DiagnosticsState } from "../../model/indexLsp";

const lspState: DiagnosticsState = {
  "src/lib.rs": {
    path: "src/lib.rs",
    documentVersion: 3,
    truncated: false,
    stale: false,
    diagnostics: [
      {
        range: { start: { line: 4, character: 2 }, end: { line: 4, character: 8 } },
        severity: 1,
        source: "rust-analyzer",
        code: "E0308",
        message: "mismatched types",
      },
      {
        range: { start: { line: 9, character: 0 }, end: { line: 9, character: 3 } },
        severity: 2,
        message: "unused variable",
      },
    ],
  },
  "src/stale.rs": {
    path: "src/stale.rs",
    documentVersion: 1,
    truncated: false,
    stale: true,
    diagnostics: [
      {
        range: { start: { line: 0, character: 0 }, end: { line: 0, character: 1 } },
        severity: 1,
        message: "stale",
      },
    ],
  },
};

describe("LSP result projections", () => {
  it("projects hover contents from every wire shape", () => {
    expect(hoverText("plain")).toBe("plain");
    expect(hoverText({ contents: "markdown" })).toBe("markdown");
    expect(hoverText({ contents: { kind: "markdown", value: "`fn`" } })).toBe("`fn`");
    expect(hoverText({ contents: ["a", { value: "b" }] })).toBe("a\nb");
    expect(hoverText(null)).toBeNull();
    expect(hoverText({ contents: 3 })).toBeNull();
  });

  it("projects completion items and drops malformed entries", () => {
    const entries = completionEntries({
      items: [
        { label: "foo", detail: "fn()", kind: 3, insertText: "foo()" },
        { detail: "no label" },
        { label: "bar" },
      ],
    });
    expect(entries).toEqual([
      { label: "foo", detail: "fn()", kind: 3, insertText: "foo()" },
      { label: "bar", detail: null, kind: null, insertText: "bar" },
    ]);
    expect(completionEntries([{ label: "a" }, { label: "b" }], 1)).toHaveLength(1);
  });

  it("normalises definition/reference locations", () => {
    expect(
      locationsFrom({
        uri: "file:///work/src/lib.rs",
        range: { start: { line: 1, character: 2 }, end: { line: 1, character: 5 } },
      }),
    ).toEqual([{ path: "/work/src/lib.rs", line: 2, column: 3 }]);
    expect(
      locationsFrom([
        { targetUri: "file:///a.rs", targetSelectionRange: { start: { line: 0, character: 0 } } },
        { nope: true },
      ]),
    ).toEqual([{ path: "/a.rs", line: 1, column: 1 }]);
    expect(locationsFrom(null)).toEqual([]);
  });

  it("flattens document symbols into an outline", () => {
    const outline = outlineFrom([
      {
        name: "mod",
        kind: 2,
        range: { start: { line: 0, character: 0 } },
        selectionRange: { start: { line: 0, character: 4 } },
        children: [
          {
            name: "run",
            kind: 12,
            selectionRange: { start: { line: 3, character: 7 } },
          },
        ],
      },
      { name: "loose", kind: 13, selectionRange: { start: { line: 9, character: 0 } } },
    ]);
    expect(outline).toEqual([
      { name: "mod", kind: "module", line: 1, level: 0 },
      { name: "run", kind: "function", line: 4, level: 1 },
      { name: "loose", kind: "variable", line: 10, level: 0 },
    ]);
  });

  it("summarises an edit plan", () => {
    expect(
      planSummary({
        title: "Rename `a` to `b`",
        files: [
          { path: "a.rs", edits: 1, changed: true },
          { path: "b.rs", edits: 1, changed: false },
        ],
        refused: [{ path: "file:///etc/passwd", reason: "outside_root" }],
        total_bytes: 42,
      }),
    ).toBe("Rename `a` to `b`: 1 file(s), 42 byte(s) · 1 refused");
  });
});

describe("Problems merge", () => {
  it("merges LSP and check rows, excluding stale LSP batches", () => {
    const lsp = lspProblemRows(lspState);
    expect(lsp).toHaveLength(2);
    expect(lsp[0]).toMatchObject({
      source: "lsp",
      sourceName: "rust-analyzer",
      path: "src/lib.rs",
      line: 5,
      column: 3,
      severity: "error",
      code: "E0308",
    });
    const checks = checkProblemRows([
      {
        file: "src/lib.rs",
        line: 9,
        column: 1,
        level: "warning",
        message: "dead code",
        code: "W1",
      },
    ]);
    const merged = [...lsp, ...checks];
    expect(problemCounts(merged)).toMatchObject({
      errors: 1,
      warnings: 2,
      files: 1,
      lsp: 2,
      check: 1,
    });
    expect(filterProblems(merged, { source: "lsp", severity: "all" })).toHaveLength(2);
    expect(filterProblems(merged, { source: "all", severity: "error" })).toHaveLength(1);
    expect(filterProblems(merged, { source: "check", severity: "warning" })[0]?.sourceName).toBe(
      "cargo",
    );
    expect(problemPosition(lsp[0]!)).toBe("src/lib.rs:5:3");
    expect(severityName(4)).toBe("hint");
    expect(checkSeverity("note")).toBe("info");
  });

  it("produces the editor's lint rows from the same diagnostics", () => {
    const rows: ProblemRow[] = lspProblemRows(lspState);
    expect(rows).toHaveLength(2);
    const document = lspState["src/lib.rs"];
    const lint = lintRows(document, (line, character) => line * 100 + character);
    expect(lint).toEqual([
      {
        from: 402,
        to: 408,
        severity: "error",
        message: "mismatched types",
        source: "rust-analyzer",
      },
      { from: 900, to: 903, severity: "warning", message: "unused variable", source: "LSP" },
    ]);
    expect(lintRows(lspState["src/stale.rs"], () => 0)).toEqual([]);
    expect(lintRows(undefined, () => 0)).toEqual([]);
  });
});

describe("phase B8.5 follow-up projections", () => {
  it("projects workspace symbols with 1-based positions and readable labels", () => {
    const rows = workspaceSymbolRows([
      {
        name: "parse_document",
        kind: 12,
        container_name: "index",
        path: "src/lib.rs",
        line: 7,
        character: 3,
      },
      { name: "Store", kind: 23, path: "src/store.rs", line: 0, character: 0 },
    ]);
    expect(rows[0]?.label).toBe("parse_document — index (function)");
    expect(rows[0]?.line).toBe(8);
    expect(rows[0]?.column).toBe(4);
    expect(rows[1]?.label).toBe("Store (struct)");
    expect(rows[1]?.containerName).toBeNull();
    expect(symbolKindName(999)).toBe("symbol");
  });

  it("projects inlay hints and semantic tokens for the CM6 layer", () => {
    const hints = inlayHintRows([
      {
        line: 2,
        character: 5,
        label: "name: String",
        kind: "parameter",
        padding_left: true,
        padding_right: false,
      },
      {
        line: 3,
        character: 0,
        label: "42",
        kind: "type",
        padding_left: false,
        padding_right: true,
      },
    ]);
    expect(hints[0]).toEqual({
      line: 2,
      character: 5,
      label: "name: String",
      kind: "parameter",
      tooltip: null,
      paddingLeft: true,
      paddingRight: false,
    });
    expect(hints[1]?.kind).toBe("type");

    const tokens = semanticTokenRows([
      {
        line: 1,
        character: 4,
        length: 2,
        token_type: "keyword",
        modifiers: ["readonly"],
      },
    ]);
    expect(tokens[0]).toEqual({
      line: 1,
      character: 4,
      length: 2,
      tokenType: "keyword",
      modifiers: ["readonly"],
    });
  });

  it("reads code actions with their indices and preferred flag", () => {
    const actions = codeActionEntries([
      { title: "Add missing import", kind: "quickfix", isPreferred: true },
      { title: "Extract function" },
      { notATitle: true },
    ]);
    expect(actions).toEqual([
      { index: 0, title: "Add missing import", kind: "quickfix", preferred: true },
      { index: 1, title: "Extract function", kind: null, preferred: false },
    ]);
    expect(codeActionEntries(null)).toEqual([]);
  });

  it("round-trips the per-server options JSON and refuses malformed text", () => {
    const text = configServerJson({
      id: "rust-analyzer",
      languages: ["rust"],
      enabled: true,
      args: [],
      env_keys: [],
      install_hint: "x",
      state: "ready",
      source: "user",
      initialization_options: { checkOnSave: false },
    });
    expect(JSON.parse(text)).toEqual({ checkOnSave: false });
    expect(parseConfigJson(text)).toEqual({ ok: true, value: { checkOnSave: false } });
    expect(parseConfigJson("  ")).toEqual({ ok: true, value: null });
    const bad = parseConfigJson("{not json");
    expect(bad.ok).toBe(false);
    if (!bad.ok) {
      expect(bad.error.length).toBeGreaterThan(0);
    }
    expect(
      configServerJson({
        id: "gopls",
        languages: ["go"],
        enabled: true,
        args: [],
        env_keys: [],
        state: "available",
        source: "registry",
      }),
    ).toBe("");
  });
});
