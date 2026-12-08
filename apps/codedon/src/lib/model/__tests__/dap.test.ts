/**
 * The Debug view-model unit tests (G-B4-16): state/verb gating, breakpoint labels and staleness,
 * variable flattening with the generation fence and paging merge, console history/transcript, the
 * ANSI stripper and the adapter-missing text.
 */
import { describe, expect, it } from "vitest";

import type { DapBreakpointView } from "../../api/generated/DapBreakpointView";
import type { DapConfigResponse } from "../../api/generated/DapConfigResponse";
import type { DapFrameView } from "../../api/generated/DapFrameView";
import type { DapProcessView } from "../../api/generated/DapProcessView";
import type { DapScopeView } from "../../api/generated/DapScopeView";
import type { DapSessionView } from "../../api/generated/DapSessionView";
import type { DapVariableView } from "../../api/generated/DapVariableView";
import type { DapVariablesResponse } from "../../api/generated/DapVariablesResponse";
import {
  adapterOption,
  appendEvaluation,
  appendOutput,
  attachConfigDefault,
  attachConfigWithPid,
  attachPidKey,
  attachPidValue,
  breakpointState,
  breakpointsByFile,
  breakpointInput,
  breakpointInputsWithField,
  canSetVariable,
  clampSourceLine,
  compoundResultLine,
  compoundResultSummary,
  compoundRows,
  compoundStartReason,
  dapOutputLineOf,
  exceptionFilterPayload,
  exceptionFilterRows,
  filterConditions,
  flattenVariables,
  frameLabel,
  frameSource,
  functionBreakpointInput,
  functionBreakpointState,
  historyEntry,
  importSourceLine,
  importSummary,
  inlineValueLabel,
  inlineValuesAtLine,
  logPointEditable,
  logPointReason,
  mergeVariablePage,
  nextVariablePage,
  persistedFilters,
  processLabel,
  pushHistory,
  runToCursorReason,
  sessionState,
  setVariableReason,
  sourceLines,
  stopSummary,
  stripAnsi,
  unsupportedNotes,
  verbEnabled,
  verbReason,
  type ConsoleEntry,
} from "../dap";
import type { DapAdapterInfo } from "../../api/generated/DapAdapterInfo";

function session(overrides: Partial<DapSessionView> = {}): DapSessionView {
  return {
    id: "dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
    workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
    adapter: "python",
    adapter_label: "Python (debugpy)",
    adapter_path: "C:/Python/python.exe",
    adapter_version: "1.8.22",
    transport: "stdio",
    request: "launch",
    state: "stopped",
    created_at: "2026-12-02T11:41:42.123Z",
    updated_at: "2026-12-02T11:41:43.123Z",
    program: "C:/work/proj/main.py",
    cwd: "C:/work/proj",
    capabilities: {
      configuration_done: true,
      terminate: true,
      restart: false,
      variable_paging: true,
      variable_type: true,
      set_variable: true,
      conditional_breakpoints: true,
      hit_conditional_breakpoints: true,
      log_points: true,
      inline_values: true,
      function_breakpoints: true,
      exception_filter_options: true,
      ansi_styling: false,
      cancel: false,
      exception_filters: ["uncaught:Uncaught Exceptions", "raised:Raised Exceptions"],
    },
    stop_generation: 1,
    last_stop: { reason: "breakpoint", thread: 1, all_threads_stopped: true },
    terminal_sessions: [],
    ...overrides,
  };
}

function breakpoint(overrides: Partial<DapBreakpointView> = {}): DapBreakpointView {
  return {
    path: "main.py",
    line: 7,
    enabled: true,
    verified: true,
    stale: false,
    ...overrides,
  };
}

function variable(name: string, reference = 0, value = "1"): DapVariableView {
  return {
    name,
    value,
    variables_reference: reference,
    truncated: false,
  };
}

function page(
  generation: number,
  start: number,
  variables: DapVariableView[],
): DapVariablesResponse {
  return { reference: 100, start, variables, more: false, generation };
}

describe("session state and verb gating", () => {
  it("labels each engine state and never calls a failed session running", () => {
    expect(sessionState("stopped")).toEqual({ label: "Paused", tone: "warn" });
    expect(sessionState("running")).toEqual({ label: "Running", tone: "ok" });
    expect(sessionState("failed")).toEqual({ label: "Failed", tone: "fail" });
    expect(sessionState("initializing").label).toBe("Starting");
  });

  it("only offers stepping while paused and pause while running", () => {
    const paused = session({ state: "stopped" });
    expect(verbEnabled(paused, "continue")).toBe(true);
    expect(verbEnabled(paused, "stepOver")).toBe(true);
    expect(verbEnabled(paused, "pause")).toBe(false);
    const running = session({ state: "running" });
    expect(verbEnabled(running, "continue")).toBe(false);
    expect(verbEnabled(running, "pause")).toBe(true);
    expect(verbEnabled(running, "evaluate")).toBe(false);
    // restart is only offered when the adapter advertises it.
    expect(verbEnabled(session({ state: "stopped" }), "restart")).toBe(false);
    const restartable = session({
      state: "stopped",
      capabilities: { ...session().capabilities, restart: true },
    });
    expect(verbEnabled(restartable, "restart")).toBe(true);
    expect(verbEnabled(session({ state: "terminated" }), "stop")).toBe(false);
    expect(verbReason(session({ state: "running" }), "continue")).toContain("paused");
    expect(verbReason(null, "stepOver")).toContain("Start a debug session");
  });

  it("summarises the stop with the adapter's description second", () => {
    expect(stopSummary(session())).toBe("breakpoint · thread 1");
    expect(
      stopSummary(
        session({
          last_stop: {
            reason: "exception",
            description: "ZeroDivisionError",
            thread: 1,
            all_threads_stopped: true,
          },
        }),
      ),
    ).toBe("exception · ZeroDivisionError · thread 1");
    expect(stopSummary(session({ last_stop: undefined }))).toBeNull();
  });

  it("renders a frame outside the workspace with the adapter's absolute path", () => {
    expect(frameLabel({ id: 1, name: "main", path: "main.py", line: 7 })).toBe("main · main.py:7");
    expect(frameLabel({ id: 1, name: "x", absolute_path: "C:/outside.rs", line: 2 })).toBe(
      "x · C:/outside.rs:2",
    );
  });

  it("names the capability gaps instead of faking an affordance", () => {
    const notes = unsupportedNotes(
      session({
        capabilities: {
          ...session().capabilities,
          variable_paging: false,
          restart: false,
          terminate: false,
        },
      }),
    );
    expect(notes.length).toBe(3);
    expect(notes.join(" ")).toContain("page variables");
  });
});

describe("breakpoints", () => {
  it("labels verified, relocated, unverified, stale and disabled points", () => {
    expect(breakpointState(breakpoint()).label).toBe("Verified");
    expect(breakpointState(breakpoint({ verified_line: 8 })).label).toBe("Verified at line 8");
    expect(
      breakpointState(breakpoint({ verified: false, message: "no code at line 9" })).label,
    ).toBe("no code at line 9");
    expect(breakpointState(breakpoint({ stale: true })).tone).toBe("stale");
    expect(breakpointState(breakpoint({ enabled: false })).tone).toBe("disabled");
  });

  it("groups and sorts rows by file and line", () => {
    const groups = breakpointsByFile([
      breakpoint({ path: "b.py", line: 3 }),
      breakpoint({ path: "a.py", line: 9 }),
      breakpoint({ path: "a.py", line: 2 }),
    ]);
    expect(groups.map((group) => group.path)).toEqual(["b.py", "a.py"]);
    expect(groups[1]?.rows.map((row) => row.line)).toEqual([2, 9]);
  });
});

describe("variables", () => {
  const scopes: DapScopeView[] = [
    { name: "Locals", variables_reference: 100, named_variables: 2, expensive: false },
  ];

  it("flattens only expanded containers", () => {
    const pages = new Map<number, DapVariablesResponse>([
      [100, page(1, 0, [variable("items", 101), variable("s")])],
      [101, page(1, 0, [variable("0"), variable("1")])],
    ]);
    const collapsed = flattenVariables(scopes, pages, new Set(), 1);
    expect(collapsed.map((row) => row.name)).toEqual(["Locals"]);
    const expanded = flattenVariables(scopes, pages, new Set([100, 101]), 1);
    expect(expanded.map((row) => row.name)).toEqual(["Locals", "items", "0", "1", "s"]);
    expect(expanded[2]?.depth).toBe(2);
  });

  it("drops a page whose generation is stale (a refresh, not a merge)", () => {
    const expanded = new Set([100]);
    const pages = new Map<number, DapVariablesResponse>([[100, page(1, 0, [variable("old")])]]);
    expect(flattenVariables(scopes, pages, expanded, 2)).toEqual([
      expect.objectContaining({ name: "Locals" }),
    ]);
  });

  it("merges later pages but replaces on generation change or a first page", () => {
    const first = page(3, 0, [variable("a"), variable("b")]);
    const second = page(3, 2, [variable("c")]);
    const merged = mergeVariablePage(first, second);
    expect(merged.variables.map((entry) => entry.name)).toEqual(["a", "b", "c"]);
    expect(
      mergeVariablePage(first, page(4, 2, [variable("z")])).variables.map((v) => v.name),
    ).toEqual(["z"]);
    expect(
      mergeVariablePage(first, page(3, 0, [variable("only")])).variables.map((v) => v.name),
    ).toEqual(["only"]);
    expect(nextVariablePage(100, 2, 3)).toEqual({
      reference: 100,
      start: 2,
      count: 100,
      generation: 3,
    });
  });
});

describe("console and output", () => {
  it("strips ANSI defensively", () => {
    expect(stripAnsi("\u001b[31mred\u001b[0m plain")).toBe("red plain");
    expect(stripAnsi("before\u001b]0;title\u0007after")).toBe("beforeafter");
    expect(stripAnsi("héllo 中文")).toBe("héllo 中文");
    expect(stripAnsi("partial\u001b[31")).toBe("partial");
  });

  it("appends output lines and bounds the transcript", () => {
    const entries = appendOutput([], {
      id: "e1",
      category: "stdout",
      text: "\u001b[32mone\u001b[0m\ntwo\n",
      line: null,
      column: null,
    });
    expect(entries.map((entry) => entry.text)).toEqual(["one", "two"]);
    expect(entries[0]?.category).toBe("stdout");
    let flood: ConsoleEntry[] = [];
    for (let index = 0; index < 4100; index += 1) {
      flood = appendOutput(flood, {
        id: `f${index}`,
        category: "stdout",
        text: `line ${index}`,
        line: null,
        column: null,
      });
    }
    expect(flood.length).toBe(4000);
    expect(flood[flood.length - 1]?.text).toBe("line 4099");
  });

  it("records an adapter error as an inline transcript row", () => {
    const entries = appendEvaluation([], "r1", "len(items)", {
      success: false,
      result: "name 'items' is not defined",
      type: null,
    });
    expect(entries[0]).toMatchObject({ kind: "error", expression: "len(items)" });
    expect(entries[0]?.text).toContain("not defined");
  });

  it("keeps a bounded REPL history and cycles it", () => {
    let history: string[] = [];
    for (let index = 0; index < 205; index += 1) {
      history = pushHistory(history, `expr${index}`);
    }
    expect(history.length).toBe(200);
    expect(historyEntry(history, 0)).toBe("expr204");
    expect(historyEntry(history, 1)).toBe("expr203");
    expect(historyEntry(history, 999)).toBe("expr5");
    expect(pushHistory(history, "   ")).toBe(history);
  });
});

describe("adapters", () => {
  it("shows the install hint and searched paths for a missing adapter", () => {
    const missing: DapAdapterInfo = {
      id: "lldb-dap",
      label: "LLDB DAP (LLVM)",
      languages: ["rust"],
      available: false,
      reason: "not_installed; searched: <PATH>",
      install_hint: "install an LLVM toolchain",
      licence: "Apache-2.0 WITH LLVM-exception",
      transport: "stdio",
    };
    const option = adapterOption(missing);
    expect(option.available).toBe(false);
    expect(option.label).toContain("not installed");
    expect(option.hint).toContain("install an LLVM toolchain");
    expect(option.hint).toContain("searched");
    const present = adapterOption({
      ...missing,
      available: true,
      version: "1.27.2",
      reason: undefined,
    });
    expect(present.label).toContain("1.27.2");
    expect(present.hint).toBeNull();
  });
});

describe("phase B4b: variables, filters, function breakpoints and the import report", () => {
  it("gates the variable edit on a paused session whose adapter advertises setVariable", () => {
    expect(canSetVariable(session())).toBe(true);
    expect(canSetVariable({ ...session(), state: "running" })).toBe(false);
    expect(
      canSetVariable({
        ...session(),
        capabilities: { ...session().capabilities, set_variable: false },
      }),
    ).toBe(false);
    expect(canSetVariable(null)).toBe(false);
    expect(setVariableReason(null)).toContain("Start a debug session");
    expect(setVariableReason(session())).toBeNull();
    expect(
      setVariableReason({
        ...session(),
        capabilities: { ...session().capabilities, set_variable: false },
      }),
    ).toContain("does not support");
  });

  it("parses the advertised filters and checks the client's enabled set without fabricating labels", () => {
    const rows = exceptionFilterRows(session(), new Set(["raised"]));
    expect(rows).toEqual([
      { id: "uncaught", label: "Uncaught Exceptions", enabled: false },
      { id: "raised", label: "Raised Exceptions", enabled: true },
    ]);
    expect(exceptionFilterRows(null, new Set())).toEqual([]);
    const unlabelled = exceptionFilterRows(
      {
        ...session(),
        capabilities: { ...session().capabilities, exception_filters: ["bare"] },
      },
      new Set(["bare"]),
    );
    expect(unlabelled).toEqual([{ id: "bare", label: "bare", enabled: true }]);
    expect(persistedFilters(["raised", "uncaught"]).has("raised")).toBe(true);
  });

  it("labels function breakpoint verification and drops empty options from the wire input", () => {
    expect(functionBreakpointState({ verified: true })).toEqual({
      tone: "verified",
      label: "Verified",
    });
    expect(functionBreakpointState({ verified: false, message: "no such function" })).toEqual({
      tone: "unverified",
      label: "no such function",
    });
    expect(functionBreakpointInput({ name: " main ", condition: "", hit_condition: "2" })).toEqual({
      name: "main",
      hit_condition: "2",
    });
    expect(functionBreakpointInput({ name: "main" })).toEqual({ name: "main" });
  });

  it("summarises the launch.json import without over-claiming", () => {
    const report = {
      sources: [
        { present: true, configs: 2 },
        { present: false, configs: 0 },
      ],
      imported: [{ name: "a" }],
      compounds: [{ name: "stack" }],
      skipped: ["b"],
    };
    expect(importSummary(report)).toBe(
      "Read 1 launch.json file: imported 1 configuration and 1 compound, skipped 1.",
    );
    expect(importSummary({ ...report, compounds: [] })).toBe(
      "Read 1 launch.json file: imported 1 configuration and 0 compounds, skipped 1.",
    );
    expect(
      importSourceLine({
        path: ".vscode/launch.json",
        present: false,
        configs: 0,
      }),
    ).toContain("not found");
    expect(
      importSourceLine({
        path: ".codedon/launch.json",
        present: true,
        configs: 2,
        compounds: 1,
        detail: "no `configurations` array",
      }),
    ).toContain("2 configurations and 1 compound — no `configurations` array");
  });
});

// ── phase B4c: attach browser, source projection and filter conditions ──────────────────────
describe("phase B4c: the attach picker", () => {
  it("writes the pid under the adapter's own spelling, never both", () => {
    expect(attachPidKey("python")).toBe("processId");
    expect(attachPidKey("go")).toBe("processId");
    expect(attachPidKey("dotnet")).toBe("processId");
    expect(attachPidKey("lldb-dap")).toBe("pid");
    expect(attachPidKey("codelldb")).toBe("pid");
    expect(
      attachConfigWithPid({ processId: 1, cwd: "${workspaceFolder}" }, "lldb-dap", 4242),
    ).toEqual({ cwd: "${workspaceFolder}", pid: 4242 });
    expect(attachConfigWithPid({ pid: 1 }, "python", 4242)).toEqual({ processId: 4242 });
    expect(attachConfigDefault()).toEqual({ cwd: "${workspaceFolder}" });
  });

  it("reads a typed positive pid from either spelling and refuses everything else", () => {
    expect(attachPidValue({ processId: 42 })).toBe(42);
    expect(attachPidValue({ pid: 42 })).toBe(42);
    expect(attachPidValue({ processId: 0 })).toBeNull();
    expect(attachPidValue({ processId: -1 })).toBeNull();
    expect(attachPidValue({ processId: 1.5 })).toBeNull();
    expect(attachPidValue({ processId: "42" })).toBeNull();
    expect(attachPidValue(null)).toBeNull();
    expect(attachPidValue([42])).toBeNull();
  });

  it("labels an unknown architecture honestly instead of inventing one", () => {
    const known: DapProcessView = { pid: 4242, name: "python.exe", arch: "x86_64" };
    const unknown: DapProcessView = { pid: 7, name: "System" };
    expect(processLabel(known)).toBe("python.exe (pid 4242, x86_64)");
    expect(processLabel(unknown)).toBe("System (pid 7, architecture unknown)");
  });
});

describe("phase B4c: the source pane", () => {
  const frame = (overrides: Partial<DapFrameView> = {}): DapFrameView => ({
    id: 1000,
    name: "main",
    path: "src/main.py",
    line: 7,
    column: 2,
    ...overrides,
  });

  it("prefers the workspace file, then an adapter reference, then the outside path", () => {
    expect(frameSource(frame())).toEqual({
      kind: "file",
      path: "src/main.py",
      line: 7,
      column: 2,
    });
    expect(frameSource(frame({ path: undefined, source_reference: 42, line: 2 }))).toEqual({
      kind: "reference",
      reference: 42,
      line: 2,
      column: 2,
    });
    expect(
      frameSource(
        frame({ path: undefined, source_reference: undefined, absolute_path: "C:/sdk/x.rs" }),
      ),
    ).toEqual({ kind: "absolute", path: "C:/sdk/x.rs", line: 7, column: 2 });
    expect(frameSource(null)).toBeNull();
    expect(frameSource(frame({ path: undefined, source_reference: undefined }))).toBeNull();
  });

  it("splits lines without inventing a trailing empty line", () => {
    expect(sourceLines("a\nb\n")).toEqual(["a", "b"]);
    expect(sourceLines("a\r\nb")).toEqual(["a", "b"]);
    expect(sourceLines("")).toEqual([""]);
  });

  it("clamps a stale stop line into the rendered document", () => {
    expect(clampSourceLine(3, 5)).toBe(3);
    expect(clampSourceLine(99, 5)).toBe(5);
    expect(clampSourceLine(0, 5)).toBe(1);
    expect(clampSourceLine(4, 0)).toBe(1);
  });
});

describe("phase B4c: exception-filter conditions", () => {
  it("round-trips the remembered conditions as a map", () => {
    const map = filterConditions([
      { filter: "raised", condition: "x > 0" },
      { filter: "uncaught", condition: "  " },
    ]);
    expect(map.get("raised")).toBe("x > 0");
    expect(map.has("uncaught")).toBe(false);
  });

  it("sends a condition only for an enabled filter", () => {
    const payload = exceptionFilterPayload(new Set(["raised"]), new Map([["uncaught", "y > 1"]]));
    expect(payload.filters).toEqual(["raised"]);
    expect(payload.filter_options).toEqual([]);
    expect(
      exceptionFilterPayload(
        new Set(["raised", "uncaught"]),
        new Map([
          ["raised", " x > 0 "],
          ["uncaught", ""],
        ]),
      ),
    ).toEqual({
      filters: ["raised", "uncaught"],
      filter_options: [{ filter: "raised", condition: "x > 0" }],
    });
  });
});

// ── gaps-dap-source: source-pane breakpoint editing, log points, run-to-cursor, inline values ──

describe("gaps-dap-source: breakpoint fields and log points", () => {
  it("projects a row to the wire input and drops empty optionals", () => {
    expect(breakpointInput(breakpoint())).toEqual({ line: 7, enabled: true });
    expect(
      breakpointInput(
        breakpoint({
          condition: "x > 1",
          hit_condition: "2",
          log_message: "x is {x}",
        }),
      ),
    ).toEqual({
      line: 7,
      enabled: true,
      condition: "x > 1",
      hit_condition: "2",
      log_message: "x is {x}",
    });
  });

  it("replaces one field on the target line only and removes an emptied field", () => {
    const rows = [
      breakpoint({ line: 7, condition: "x > 0" }),
      breakpoint({ line: 9, log_message: "log 9" }),
    ];
    expect(breakpointInputsWithField(rows, 7, "condition", "  ")).toEqual([
      { line: 7, enabled: true },
      { line: 9, enabled: true, log_message: "log 9" },
    ]);
    expect(breakpointInputsWithField(rows, 9, "log_message", "y is {y}")).toEqual([
      { line: 7, enabled: true, condition: "x > 0" },
      { line: 9, enabled: true, log_message: "y is {y}" },
    ]);
  });

  it("labels a log point and keeps the verified/unverified state word", () => {
    expect(breakpointState(breakpoint({ log_message: "x is {x}" })).label).toBe(
      "Log point · Verified",
    );
    expect(
      breakpointState(breakpoint({ log_message: "x is {x}", verified: false, message: "no code" }))
        .label,
    ).toBe("no code");
    expect(breakpointState(breakpoint({ log_message: "x is {x}" })).tone).toBe("verified");
  });

  it("reads the log-point capability for the disabled field's reason", () => {
    expect(logPointEditable(null)).toBe(true);
    expect(logPointEditable(session())).toBe(true);
    const limited = session({
      capabilities: { ...session().capabilities, log_points: false },
    });
    expect(logPointEditable(limited)).toBe(false);
    expect(logPointReason(limited)).toContain("log points");
    expect(logPointReason(session())).toBeNull();
  });
});

describe("gaps-dap-source: run-to-cursor gating", () => {
  it("needs a paused session, a workspace file and a positive line", () => {
    expect(runToCursorReason(null, "file", 7)).toContain("Start a debug session");
    expect(runToCursorReason(session({ state: "running" }), "file", 7)).toContain("paused");
    expect(runToCursorReason(session(), "reference", 7)).toContain("workspace file");
    expect(runToCursorReason(session(), "absolute", 7)).toContain("workspace file");
    expect(runToCursorReason(session(), "file", 0)).toContain("Select a source line");
    expect(runToCursorReason(session(), "file", 7)).toBeNull();
  });
});

describe("gaps-dap-source: inline values and the dap.output transcript", () => {
  it("finds values at a line and renders evaluated/unavailable/text labels", () => {
    const values = [
      { line: 7, text: "items = [1, 2, 3]", evaluated: false },
      { line: 7, text: "3", name: "n", evaluated: true },
      { line: 8, text: "cannot evaluate", name: "a + b", evaluated: false },
    ];
    expect(inlineValuesAtLine(values, 7).length).toBe(2);
    expect(inlineValuesAtLine(values, 8).length).toBe(1);
    expect(inlineValueLabel(values[0]!)).toBe("items = [1, 2, 3]");
    expect(inlineValueLabel(values[1]!)).toBe("n = 3");
    expect(inlineValueLabel(values[2]!)).toContain("unavailable");
    // A multi-line range also anchors at its end line.
    expect(
      inlineValuesAtLine([{ line: 7, end_line: 9, text: "x", evaluated: false }], 9).length,
    ).toBe(1);
  });

  it("projects a dap.output payload and drops an unknown shape", () => {
    const line = dapOutputLineOf(
      {
        session: "dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
        category: "important",
        text: "Run to cursor: stopped at main.py:12.",
        line: 12,
      },
      "evt_1",
    );
    expect(line).toEqual({
      id: "evt_1",
      session: "dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
      category: "important",
      text: "Run to cursor: stopped at main.py:12.",
      line: 12,
      column: null,
    });
    expect(dapOutputLineOf({ text: "no session" }, "evt_2")).toBeNull();
    expect(dapOutputLineOf(null, "evt_3")).toBeNull();
  });
});

// ── schema revision 45: compound launch configurations ──────────────────────────────────────
describe("schema revision 45: compound launch configurations", () => {
  function config(): DapConfigResponse {
    return {
      workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
      launch_configs: [
        {
          name: "Python: main",
          adapter: "python",
          request: "launch",
          config: { program: "main.py" },
        },
        {
          name: "C++: native",
          adapter: "codelldb",
          request: "launch",
          config: { program: "build/app" },
        },
      ],
      compounds: [
        { name: "Full stack", configurations: ["Python: main", "C++: native"] },
        { name: "Dangling", configurations: ["Python: main", "C++: gone"] },
      ],
      watches: [],
      breakpoints: [],
      adapter_overrides: [],
      exception_filters: [],
      exception_filter_options: [],
      function_breakpoints: [],
      detected: [],
    };
  }

  it("resolves a compound's references and explains a dangling one", () => {
    const rows = compoundRows(config());
    expect(rows.map((row) => row.name)).toEqual(["Full stack", "Dangling"]);
    expect(rows[0]?.missing).toEqual([]);
    expect(rows[0]?.label).toContain("2 configurations");
    expect(rows[1]?.missing).toEqual(["C++: gone"]);
    expect(compoundStartReason(rows[0]!, false)).toContain("Open a folder");
    expect(compoundStartReason(rows[0]!, true)).toBeNull();
    expect(compoundStartReason(rows[1]!, true)).toContain("C++: gone");
    expect(compoundStartReason(null, true)).toContain("Select a compound");
    expect(compoundRows(null)).toEqual([]);
  });

  it("summarises a batch with per-member sessions and typed refusals", () => {
    const started = {
      workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
      compound: "Full stack",
      results: [
        {
          configuration: "Python: main",
          session: "dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
        },
      ],
    };
    expect(compoundResultSummary(started)).toBe("Started 1 of 1 configuration for Full stack.");
    expect(compoundResultLine(started.results[0]!)).toContain("session dap_0192");
    const mixed = {
      ...started,
      results: [
        ...started.results,
        {
          configuration: "C++: native",
          error: { code: "dap_adapter_not_found", message: 'no usable debug adapter "codelldb"' },
        },
      ],
    };
    expect(compoundResultSummary(mixed)).toBe(
      "Started 1 of 2 configurations for Full stack; 1 refused.",
    );
    expect(compoundResultLine(mixed.results[1]!)).toContain("dap_adapter_not_found");
    expect(compoundResultLine(mixed.results[1]!)).toContain("refused");
  });
});
