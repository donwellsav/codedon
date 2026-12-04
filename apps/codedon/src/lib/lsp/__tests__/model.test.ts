import { describe, expect, it } from "vitest";

import {
  checkProblemRows,
  checkSeverity,
  clientLensCommand,
  codeActionEntries,
  codeLensRows,
  completionEntries,
  configServerJson,
  configSourceLabel,
  effectiveSignatureTriggers,
  filterProblems,
  hoverText,
  inlayHintRows,
  lintRows,
  locationsFrom,
  lspProblemRows,
  mergeDiagnosticSets,
  outlineFrom,
  parseConfigJson,
  planSummary,
  problemCounts,
  problemPosition,
  pullDiagnosticRows,
  runnableJobId,
  runnablePreview,
  runnableResultArgv,
  semanticTokenRows,
  severityName,
  signatureHelpView,
  signatureTriggersFrom,
  symbolKindName,
  workspaceConfigStatus,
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

// ── schema revision 23: code lenses, signature help, pull diagnostics, workspace scope ──────

describe("the schema-revision-23 LSP projections", () => {
  it("projects code lenses with command classification and honest refusals", () => {
    const rows = codeLensRows([
      {
        line: 3,
        character: 0,
        end_line: 3,
        end_character: 9,
        title: "2 references",
        command: {
          id: "rust-analyzer.showReferences",
          title: "2 references",
          arguments: ["file:///work/src/lib.rs"],
          mutating: false,
          executable: true,
        },
      },
      {
        line: 7,
        character: 0,
        end_line: 7,
        end_character: 0,
        title: "Unresolved code lens",
        refused: "unresolved",
      },
      {
        line: 9,
        character: 0,
        end_line: 9,
        end_character: 4,
        title: "Run tests",
        command: {
          id: "rust-analyzer.run",
          title: "Run tests",
          arguments: [],
          mutating: true,
          executable: false,
        },
        refused: "client_command",
      },
    ]);
    expect(rows[0].executable).toBe(true);
    expect(rows[0].mutating).toBe(false);
    expect(rows[0].arguments).toEqual(["file:///work/src/lib.rs"]);
    expect(rows[1].executable).toBe(false);
    expect(rows[1].refused).toBe("unresolved");
    expect(rows[2].mutating).toBe(true);
    expect(rows[2].commandId).toBe("rust-analyzer.run");
  });

  it("projects signature help overloads and the active parameter", () => {
    const view = signatureHelpView({
      signatures: [
        {
          label: "insert(item: u8) -> bool",
          documentation: { kind: "markdown", value: "Insert one item." },
          parameters: [{ label: "item: u8" }, { label: "count: usize" }],
        },
        { label: "insert(item: u8, count: usize) -> bool" },
      ],
      activeSignature: 1,
      activeParameter: 0,
    });
    expect(view).not.toBeNull();
    expect(view?.signatures).toHaveLength(2);
    expect(view?.activeSignature).toBe(1);
    expect(view?.activeParameter).toBe(0);
    expect(view?.signatures[0].documentation).toBe("Insert one item.");
    expect(view?.signatures[0].parameters[1].label).toBe("count: usize");
    // An unrenderable result is no popup, not a half panel.
    expect(signatureHelpView(null)).toBeNull();
    expect(signatureHelpView({ signatures: [] })).toBeNull();
    expect(signatureHelpView({ nope: true })).toBeNull();
  });

  it("projects pull diagnostics and the unsupported fallback", () => {
    const supported = pullDiagnosticRows({
      supported: true,
      document_version: 4,
      result_id: "result-2",
      unchanged: false,
      truncated: false,
      diagnostics: [
        {
          range: { start: { line: 1, character: 2 }, end: { line: 1, character: 8 } },
          severity: 1,
          source: "rust-analyzer",
          code: "E0308",
          message: "mismatched types",
        },
      ],
    });
    expect(supported.supported).toBe(true);
    expect(supported.documentVersion).toBe(4);
    expect(supported.resultId).toBe("result-2");
    expect(supported.diagnostics[0].severity).toBe(1);
    const unsupported = pullDiagnosticRows({
      supported: false,
      diagnostics: [],
      truncated: false,
      unchanged: false,
    });
    expect(unsupported.supported).toBe(false);
    expect(unsupported.diagnostics).toEqual([]);
  });

  it("merges push and pull sets without duplicating a problem", () => {
    const range = { start: { line: 1, character: 0 }, end: { line: 1, character: 4 } };
    const push = {
      path: "src/lib.rs",
      documentVersion: 3,
      truncated: false,
      stale: false,
      diagnostics: [
        { range, severity: 1, source: "rust-analyzer", code: "E1", message: "same" },
        { range, severity: 2, source: "clippy", code: "C1", message: "push only" },
      ],
    };
    const pull = {
      path: "src/lib.rs",
      documentVersion: 4,
      truncated: false,
      stale: true,
      diagnostics: [{ range, severity: 1, source: "rust-analyzer", code: "E1", message: "same" }],
    };
    const merged = mergeDiagnosticSets(push, pull, "src/lib.rs");
    expect(merged?.diagnostics).toHaveLength(2);
    expect(merged?.documentVersion).toBe(4);
    expect(merged?.stale).toBe(true);
    expect(mergeDiagnosticSets(undefined, pull, "src/lib.rs")).toBe(pull);
    expect(mergeDiagnosticSets(push, undefined, "src/lib.rs")).toBe(push);
  });

  it("labels config sources and the workspace layer honestly", () => {
    expect(configSourceLabel("workspace")).toBe("workspace");
    expect(configSourceLabel("registry")).toBe("registry");
    expect(workspaceConfigStatus(undefined)).toContain("unknown");
    expect(workspaceConfigStatus({ path: ".codedon/lsp.json", present: false })).toContain(
      "not written yet",
    );
    expect(
      workspaceConfigStatus({ path: ".codedon/lsp.json", present: true, error: "bad json" }),
    ).toContain("unreadable");
  });
});

// ── schema revision 26: client-side lens commands and server signature triggers ─────────────

describe("the schema-revision-26 LSP polish projections", () => {
  function lens(overrides: Partial<Parameters<typeof codeLensRows>[0][number]> = {}) {
    return codeLensRows([
      {
        line: 0,
        character: 0,
        end_line: 0,
        end_character: 4,
        title: "2 references",
        command: {
          id: "editor.action.showReferences",
          title: "2 references",
          arguments: [
            "file:///C:/work/proj/src/lib.rs",
            { line: 2, character: 4 },
            [
              {
                uri: "file:///C:/work/proj/src/main.rs",
                range: { start: { line: 2, character: 4 }, end: { line: 2, character: 8 } },
              },
              {
                uri: "file:///C:/work/proj/src/other.rs",
                range: { start: { line: 7, character: 0 }, end: { line: 7, character: 3 } },
              },
            ],
          ],
          mutating: false,
          executable: false,
        },
        refused: "client_command",
        ...overrides,
      },
    ])[0];
  }

  it("maps known client-side lens commands to navigable locations", () => {
    const mapped = clientLensCommand(lens());
    expect(mapped).not.toBeNull();
    expect(mapped?.commandId).toBe("editor.action.showReferences");
    expect(mapped?.locations).toEqual([
      { path: "/C:/work/proj/src/main.rs", line: 3, column: 5 },
      { path: "/C:/work/proj/src/other.rs", line: 8, column: 1 },
    ]);
    // A single-location `goToLocation` command maps from [uri, position].
    const goTo = codeLensRows([
      {
        line: 0,
        character: 0,
        end_line: 0,
        end_character: 1,
        title: "go",
        command: {
          id: "editor.action.goToLocation",
          title: "go",
          arguments: ["file:///C:/work/proj/src/lib.rs", { line: 9, character: 2 }],
          mutating: false,
          executable: false,
        },
        refused: "client_command",
      },
    ])[0];
    expect(clientLensCommand(goTo)?.locations).toEqual([
      { path: "/C:/work/proj/src/lib.rs", line: 10, column: 3 },
    ]);
    // A bare `showReferences` id (some servers spell it without a namespace) maps too.
    const bare = lens();
    expect(
      clientLensCommand({
        ...bare,
        commandId: "showReferences",
      })?.locations,
    ).toHaveLength(2);
    // An executable lens is the engine's to run, not the client's to map.
    expect(
      clientLensCommand(lens({ executable: true, command: undefined, refused: undefined })),
    ).toBeNull();
  });

  it("leaves unknown client-side commands as typed refusals", () => {
    const unknown = codeLensRows([
      {
        line: 0,
        character: 0,
        end_line: 0,
        end_character: 1,
        title: "Reveal",
        command: {
          id: "some.unknown.command",
          title: "Reveal",
          arguments: [],
          mutating: false,
          executable: false,
        },
        refused: "client_command",
      },
    ])[0];
    expect(clientLensCommand(unknown)).toBeNull();
    // A known command with no parseable arguments is mapped but reports no locations.
    const empty = lens({ command: undefined, refused: undefined });
    expect(clientLensCommand(empty)).toBeNull();
  });

  it("reads the server's signature triggers with the client fallback", () => {
    expect(signatureTriggersFrom({ supported: true, triggerCharacters: [";", "<"] })).toEqual([
      ";",
      "<",
    ]);
    expect(signatureTriggersFrom({ supported: false, triggerCharacters: [] })).toBeNull();
    expect(signatureTriggersFrom(null)).toBeNull();
    expect(signatureTriggersFrom({ nope: true })).toBeNull();
    expect(effectiveSignatureTriggers([";"])).toEqual([";"]);
    expect(effectiveSignatureTriggers(null)).toEqual(["(", ","]);
    expect(effectiveSignatureTriggers([])).toEqual(["(", ","]);
  });
});
// ── real code-lens round: runnable preview and job result ───────────────────────────────────

describe("the real code-lens runnable projection", () => {
  function runLens(argument: unknown): ReturnType<typeof codeLensRows>[number] {
    return codeLensRows([
      {
        line: 4,
        character: 4,
        end_line: 4,
        end_character: 12,
        title: "▶︎ Run Test",
        command: {
          id: "rust-analyzer.runSingle",
          title: "▶︎ Run Test",
          arguments: [argument],
          mutating: true,
          executable: true,
        },
      },
    ])[0];
  }

  const cargoRunnable = {
    label: "test tests::adds_numbers",
    kind: "cargo",
    args: {
      cargoArgs: ["test", "--package", "probe", "--lib"],
      executableArgs: ["tests::adds_numbers", "--exact"],
      cwd: "C:\\work",
      overrideCargo: null,
      environment: { RUSTC_TOOLCHAIN: "C:\\rust" },
    },
  };

  it("previews the shell-free cargo argv the engine will submit", () => {
    expect(runnablePreview(runLens(cargoRunnable))).toEqual({
      label: "test tests::adds_numbers",
      argv: [
        "cargo",
        "test",
        "--package",
        "probe",
        "--lib",
        "--",
        "tests::adds_numbers",
        "--exact",
      ],
      cwd: "C:\\work",
    });
    // A non-cargo runnable is not previewable: the dialog keeps the generic confirmation text.
    expect(runnablePreview(runLens({ kind: "shell", args: { program: "cmd" } }))).toBeNull();
    expect(runnablePreview(runLens("not an object"))).toBeNull();
    // Not the runnable command: the preview never applies to another lens.
    expect(runnablePreview({ ...runLens(cargoRunnable), commandId: "fake.rename" })).toBeNull();
  });

  it("reads the durable job id and argv from the engine's run result", () => {
    const result = {
      codedon: {
        kind: "job",
        argv: ["cargo", "test", "--lib"],
        job: { id: "job-01", kind: "lsp_runnable", phase: "running" },
      },
    };
    expect(runnableJobId(result)).toBe("job-01");
    expect(runnableResultArgv(result)).toEqual(["cargo", "test", "--lib"]);
    expect(runnableJobId({ plan: {} })).toBeNull();
    expect(runnableJobId({ codedon: { kind: "job" } })).toBeNull();
    expect(runnableResultArgv({ codedon: { kind: "job", argv: [1] } })).toBeNull();
  });
});
