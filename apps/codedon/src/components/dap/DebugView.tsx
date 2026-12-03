/**
 * The Debug dock (phase B4): adapter picker, launch/attach configuration, transport controls, call
 * stack, scopes/variables, watch, the breakpoint table and the console/REPL.
 *
 * The panel is a **projection**: the engine's session view and `dap.*` events are truth (there is no
 * local state merge), `lib/model/dap.ts` owns the labels/gating, and the editor's gutter is driven
 * through `lib/editor/dapGutter.ts` (the CM6 gutter is aria-hidden, so the table and `F9` are the
 * assistive-technology paths — the old product's dock surface, ported).
 *
 * The adapter is never bundled and no session is created implicitly: with no adapter installed the
 * panel shows the detected list with the install hint (the old `adapter missing` state), and Start
 * is an explicit action.
 */
import type { JSX } from "react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import type { DapAdapterInfo } from "../../lib/api/generated/DapAdapterInfo";
import type { DapBreakpointInput } from "../../lib/api/generated/DapBreakpointInput";
import type { DapBreakpointView } from "../../lib/api/generated/DapBreakpointView";
import type { DapConfigImportResponse } from "../../lib/api/generated/DapConfigImportResponse";
import type { DapConfigResponse } from "../../lib/api/generated/DapConfigResponse";
import type { DapFrameView } from "../../lib/api/generated/DapFrameView";
import type { DapFunctionBreakpointInput } from "../../lib/api/generated/DapFunctionBreakpointInput";
import type { DapFunctionBreakpointView } from "../../lib/api/generated/DapFunctionBreakpointView";
import type { DapScopeView } from "../../lib/api/generated/DapScopeView";
import type { DapSessionView } from "../../lib/api/generated/DapSessionView";
import type { DapVariablesResponse } from "../../lib/api/generated/DapVariablesResponse";
import {
  announceDap,
  hasFocusedDapView,
  publishDapDecorations,
  setDapToggleHandler,
  toggleBreakpointAtCursor,
  type DapDecorationMap,
} from "../../lib/editor/dapGutter";
import {
  adapterOption,
  appendEvaluation,
  breakpointState,
  breakpointsByFile,
  canSetVariable,
  exceptionFilterRows,
  flattenVariables,
  frameLabel,
  functionBreakpointInput,
  functionBreakpointState,
  historyEntry,
  importSourceLine,
  importSummary,
  mergeVariablePage,
  pushHistory,
  sessionState,
  stopSummary,
  unsupportedNotes,
  verbEnabled,
  verbReason,
  type ConsoleEntry,
  type VariableRow,
} from "../../lib/model/dap";
import { useCommandClient, useShellState } from "../useShell";
import "./dap.css";

/** A polling helper for the dock (the engine is polled, never streamed here: the SSE ring is the
 * shell's event surface and the panel's own reads are cheap typed GETs). */
function usePoll<T>(
  load: (() => Promise<T>) | null,
  intervalMs: number,
  deps: ReadonlyArray<unknown>,
): { data: T | null; error: string | null; reload: () => void } {
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [tick, setTick] = useState(0);
  const loadRef = useRef(load);
  loadRef.current = load;
  useEffect(() => {
    let cancelled = false;
    async function run(): Promise<void> {
      const current = loadRef.current;
      if (current === null) {
        return;
      }
      try {
        const value = await current();
        if (!cancelled) {
          setData(value);
          setError(null);
        }
      } catch (failure) {
        if (!cancelled) {
          setError(failure instanceof Error ? failure.message : String(failure));
        }
      }
    }
    void run();
    const timer = setInterval(() => {
      void run();
    }, intervalMs);
    return () => {
      cancelled = true;
      clearInterval(timer);
    };
  }, [intervalMs, tick, ...deps]);
  return {
    data,
    error,
    reload: () => setTick((value) => value + 1),
  };
}

function errorText(failure: unknown): string {
  return failure instanceof Error ? failure.message : String(failure);
}

/** The default launch configuration for the picker: remembered config, else the first suggestion. */
function initialConfig(config: DapConfigResponse | null): string | null {
  if (config === null) {
    return null;
  }
  const last = config.last;
  if (
    last !== undefined &&
    last !== null &&
    config.launch_configs.some((entry) => entry.name === last)
  ) {
    return last;
  }
  return config.launch_configs[0]?.name ?? config.detected[0]?.name ?? null;
}

export function DebugView(props: { onClose?: () => void }): JSX.Element {
  const client = useCommandClient();
  const shell = useShellState();
  const workspace = useMemo(
    () => shell.workspaces.openIds[0] ?? shell.workspaces.items[0]?.id ?? null,
    [shell.workspaces.openIds, shell.workspaces.items],
  );

  const adapters = usePoll<{ adapters: DapAdapterInfo[] }>(() => client.dapAdapters(), 5000, []);
  const config = usePoll<DapConfigResponse>(
    workspace === null ? null : () => client.dapConfig({ workspace }),
    5000,
    [workspace],
  );
  const sessions = usePoll<{ sessions: DapSessionView[] }>(
    workspace === null ? null : () => client.dapSessions({ workspace: workspace ?? undefined }),
    2000,
    [workspace],
  );

  const [sessionId, setSessionId] = useState<string | null>(null);
  const session = usePoll<DapSessionView>(
    sessionId === null ? null : () => client.dapSession(sessionId ?? ""),
    500,
    [sessionId],
  );
  const current = session.data;
  const [threads, setThreads] = useState<Array<{ id: number; name: string }>>([]);
  const [frames, setFrames] = useState<DapFrameView[]>([]);
  const [scopes, setScopes] = useState<DapScopeView[]>([]);
  const [pages, setPages] = useState<Map<number, DapVariablesResponse>>(new Map());
  const [expanded, setExpanded] = useState<Set<number>>(new Set());
  const [selectedFrame, setSelectedFrame] = useState<number | null>(null);
  const [selectedThread, setSelectedThread] = useState<number | null>(null);
  const [breakpoints, setBreakpoints] = useState<DapBreakpointView[]>([]);
  // A ref mirror: two inline breakpoint edits can arrive before the first response renders, and the
  // second edit must build on the first one's optimistic row.
  const breakpointsRef = useRef<DapBreakpointView[]>([]);
  const [watches, setWatches] = useState<string[]>([]);
  const [watchResults, setWatchResults] = useState<Map<string, string>>(new Map());
  const [consoleEntries, setConsoleEntries] = useState<ConsoleEntry[]>([]);
  const [replInput, setReplInput] = useState("");
  const [history, setHistory] = useState<string[]>([]);
  const [historyOffset, setHistoryOffset] = useState(0);
  const [configName, setConfigName] = useState<string | null>(null);
  const [configJson, setConfigJson] = useState("{}");
  const [adapterId, setAdapterId] = useState<string>("python");
  const [busy, setBusy] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  // ── phase B4b: function breakpoints, exception filters, launch.json import, variable edits ──
  const [functionBreakpoints, setFunctionBreakpoints] = useState<DapFunctionBreakpointView[]>([]);
  const [exceptionFilters, setExceptionFilters] = useState<Set<string>>(new Set());
  const [importReport, setImportReport] = useState<DapConfigImportResponse | null>(null);
  const [editingVariable, setEditingVariable] = useState<{
    reference: number;
    name: string;
    value: string;
  } | null>(null);
  const hydrated = useRef(false);
  const generationRef = useRef<number>(0);
  const consoleId = useRef(0);

  // ── configuration/breakpoints/watches mirror (the engine is truth) ──────────────────────────
  useEffect(() => {
    hydrated.current = false;
  }, [workspace]);
  useEffect(() => {
    const loaded = config.data;
    if (loaded === null || loaded === undefined) {
      return;
    }
    setBreakpoints(loaded.breakpoints);
    breakpointsRef.current = loaded.breakpoints;
    setWatches(loaded.watches);
    // The persisted exception filters and function breakpoints seed the next session; hydrate once
    // per workspace so the 5 s poll never overwrites a local edit.
    if (!hydrated.current) {
      hydrated.current = true;
      setFunctionBreakpoints(loaded.function_breakpoints ?? []);
      setExceptionFilters(new Set(loaded.exception_filters ?? []));
    }
    if (configName === null) {
      const name = initialConfig(loaded);
      setConfigName(name);
      const chosen =
        loaded.launch_configs.find((entry) => entry.name === name) ??
        loaded.detected.find((entry) => entry.name === name);
      if (chosen !== undefined) {
        setAdapterId(chosen.adapter);
        setConfigJson(JSON.stringify(chosen.config, null, 2));
      }
    }
  }, [config.data]);

  // A session created elsewhere (a reload) is adopted, never silently duplicated.
  useEffect(() => {
    const list = sessions.data?.sessions ?? [];
    const live = list.find(
      (entry) => !["terminated", "disconnected", "failed"].includes(entry.state),
    );
    if (live !== undefined && sessionId === null) {
      setSessionId(live.id);
    }
  }, [sessions.data, sessionId]);

  // ── the waterfall: on a new stop reload threads → stack → scopes ───────────────────────────
  const loadThreads = useCallback(async () => {
    if (sessionId === null || current === null) {
      return;
    }
    try {
      const response = await client.dapThreads(sessionId);
      setThreads(response.threads);
      const thread = response.threads[0]?.id ?? null;
      setSelectedThread(thread);
      if (thread !== null) {
        const stack = await client.dapStack(sessionId, { thread });
        setFrames(stack.frames);
        setSelectedFrame(stack.frames[0]?.id ?? null);
      }
    } catch (failure) {
      setActionError(errorText(failure));
    }
  }, [client, sessionId, current]);

  useEffect(() => {
    if (current === null) {
      return;
    }
    const generation = current.stop_generation;
    if (current.state === "stopped" && generation !== generationRef.current) {
      generationRef.current = generation;
      setPages(new Map());
      setExpanded(new Set());
      void loadThreads();
    }
    if (current.state === "running") {
      setFrames([]);
      setScopes([]);
      setPages(new Map());
    }
  }, [current, loadThreads]);

  // scopes for the selected frame
  useEffect(() => {
    if (sessionId === null || selectedFrame === null || current?.state !== "stopped") {
      return;
    }
    let cancelled = false;
    void client
      .dapScopes(sessionId, { frame: selectedFrame })
      .then((response) => {
        if (!cancelled) {
          setScopes(response.scopes);
        }
      })
      .catch((failure: unknown) => {
        if (!cancelled) {
          setActionError(errorText(failure));
        }
      });
    return () => {
      cancelled = true;
    };
  }, [client, sessionId, selectedFrame, current?.state]);

  // watch evaluation at every stop
  useEffect(() => {
    if (sessionId === null || current?.state !== "stopped" || watches.length === 0) {
      return;
    }
    let cancelled = false;
    const frame = selectedFrame ?? undefined;
    void Promise.all(
      watches.map(async (expression) => {
        try {
          const response = await client.dapEvaluate(sessionId, {
            expression,
            context: "watch",
            ...(frame === undefined ? {} : { frame }),
          });
          return [expression, response.success ? response.result : response.result] as const;
        } catch (failure) {
          return [expression, errorText(failure)] as const;
        }
      }),
    ).then((entries) => {
      if (!cancelled) {
        setWatchResults(new Map(entries));
      }
    });
    return () => {
      cancelled = true;
    };
  }, [client, sessionId, current?.state, current?.stop_generation, watches, selectedFrame]);

  // ── the editor decorations (breakpoints + stopped line) ───────────────────────────────────
  const decorations = useMemo<DapDecorationMap>(() => {
    const map: DapDecorationMap = {};
    for (const breakpoint of breakpoints) {
      const file = (map[breakpoint.path] ??= { lines: {}, stoppedLine: null });
      file.lines[breakpoint.line] = breakpointState(breakpoint).tone;
    }
    if (current?.state === "stopped") {
      const top = frames[0];
      const path = top?.path ?? null;
      if (path !== null && top !== undefined) {
        const file = (map[path] ??= { lines: {}, stoppedLine: null });
        file.stoppedLine = top.line;
      }
    }
    return map;
  }, [breakpoints, current?.state, frames]);
  useEffect(() => {
    publishDapDecorations(decorations);
  }, [decorations]);

  // ── actions ─────────────────────────────────────────────────────────────────────────────
  const run = useCallback(async (action: () => Promise<void>): Promise<void> => {
    setBusy(true);
    setActionError(null);
    try {
      await action();
    } catch (failure) {
      setActionError(errorText(failure));
    } finally {
      setBusy(false);
    }
  }, []);

  const start = useCallback(async () => {
    if (workspace === null) {
      setActionError("No workspace is open. Open a folder first.");
      return;
    }
    let parsed: unknown;
    try {
      parsed = JSON.parse(configJson) as unknown;
    } catch (failure) {
      setActionError(`The launch configuration is not JSON: ${errorText(failure)}`);
      return;
    }
    await run(async () => {
      const created = await client.dapSessionCreate({
        workspace,
        adapter: adapterId,
        request: "launch",
        config: parsed as Record<string, unknown>,
        ...(configName === null ? {} : { name: configName }),
        breakpoints: breakpointsByFile(breakpoints).map((group) => ({
          path: group.path,
          breakpoints: group.rows.map((row) => ({
            line: row.line,
            ...(row.condition === null || row.condition === undefined
              ? {}
              : { condition: row.condition }),
            ...(row.hit_condition === null || row.hit_condition === undefined
              ? {}
              : { hit_condition: row.hit_condition }),
            ...(row.log_message === null || row.log_message === undefined
              ? {}
              : { log_message: row.log_message }),
            enabled: row.enabled,
          })),
        })),
        watches,
        exception_filters: [...exceptionFilters],
        function_breakpoints: functionBreakpoints.map((row) =>
          functionBreakpointInput(row),
        ) as DapFunctionBreakpointInput[],
      });
      setSessionId(created.id);
      setNotice(`Session ${created.id} started (${created.adapter_label}).`);
      consoleId.current += 1;
      setConsoleEntries((entries) => [
        ...entries,
        {
          id: `start:${consoleId.current}`,
          kind: "notice",
          category: null,
          text: `Session ${created.id} started`,
        },
      ]);
      sessions.reload();
    });
  }, [
    adapterId,
    breakpoints,
    client,
    configJson,
    configName,
    exceptionFilters,
    functionBreakpoints,
    run,
    sessions,
    watches,
    workspace,
  ]);

  const step = useCallback(
    (kind: "continue" | "next" | "step_in" | "step_out" | "pause") =>
      run(async () => {
        if (sessionId === null) {
          throw new Error("Start a debug session first");
        }
        await client.dapStep(sessionId, {
          kind,
          ...(selectedThread === null ? {} : { thread: selectedThread }),
        });
        session.reload();
      }),
    [client, run, selectedThread, session, sessionId],
  );

  const stopSession = useCallback(
    () =>
      run(async () => {
        if (sessionId === null) {
          return;
        }
        await client.dapSessionClose(sessionId);
        setNotice("Closing the debug session…");
        setSessionId(null);
        session.reload();
        sessions.reload();
      }),
    [client, run, session, sessions, sessionId],
  );

  const restart = useCallback(
    () =>
      run(async () => {
        if (sessionId === null) {
          return;
        }
        const response = await client.dapRestart(sessionId);
        setNotice(`Restarted: ${sessionState(response.session.state).label}`);
      }),
    [client, run, sessionId],
  );

  const evaluate = useCallback(
    (expression: string, context: "repl" | "watch") =>
      run(async () => {
        if (sessionId === null) {
          return;
        }
        const response = await client.dapEvaluate(sessionId, {
          expression,
          context,
          ...(selectedFrame === null ? {} : { frame: selectedFrame }),
        });
        consoleId.current += 1;
        setConsoleEntries((entries) =>
          appendEvaluation(entries, `eval:${consoleId.current}`, expression, response),
        );
        if (context === "repl") {
          setHistory((entries) => pushHistory(entries, expression));
          setHistoryOffset(0);
        }
      }),
    [client, run, selectedFrame, sessionId],
  );

  const submitRepl = useCallback(async () => {
    const expression = replInput.trim();
    if (expression.length === 0) {
      return;
    }
    setReplInput("");
    await evaluate(expression, "repl");
  }, [evaluate, replInput]);

  const loadPage = useCallback(
    (reference: number) =>
      run(async () => {
        if (sessionId === null || current === null) {
          return;
        }
        const existing = pages.get(reference);
        const fetched = existing?.variables.length ?? 0;
        const response = await client.dapVariables(sessionId, {
          reference,
          start: fetched,
          count: 100,
          generation: current.stop_generation,
        });
        setPages((previous) => {
          const next = new Map(previous);
          next.set(reference, mergeVariablePage(previous.get(reference), response));
          return next;
        });
      }),
    [client, current, pages, run, sessionId],
  );

  const toggleExpand = useCallback(
    (reference: number, row: VariableRow) =>
      run(async () => {
        if (row.expandable && !pages.has(reference)) {
          await loadPage(reference);
        }
        setExpanded((previous) => {
          const next = new Set(previous);
          if (next.has(reference)) {
            next.delete(reference);
          } else {
            next.add(reference);
          }
          return next;
        });
      }),
    [loadPage, pages, run],
  );

  const setFileBreakpoints = useCallback(
    (path: string, next: DapBreakpointInput[]) =>
      run(async () => {
        const absolute = next;
        const rows = projectBreakpoints(breakpointsRef.current, path, absolute);
        breakpointsRef.current = rows;
        setBreakpoints(rows);
        if (sessionId === null) {
          // No session yet: the table is the persisted set; it is sent during the next session.
          return;
        }
        const response = await client.dapBreakpoints(sessionId, {
          path,
          breakpoints: absolute,
        });
        const settled = [...rows.filter((entry) => entry.path !== path), ...response.breakpoints];
        breakpointsRef.current = settled;
        setBreakpoints(settled);
      }),
    [client, run, sessionId],
  );

  const toggleBreakpoint = useCallback(
    (path: string, line: number) => {
      const existing = breakpointsRef.current.filter((entry) => entry.path === path);
      const already = existing.some((entry) => entry.line === line);
      const next = already
        ? existing.filter((entry) => entry.line !== line).map((entry) => toInput(entry))
        : [...existing.map((entry) => toInput(entry)), { line, enabled: true }];
      announceDap(
        already ? `Breakpoint removed at line ${line}` : `Breakpoint set at line ${line}`,
      );
      void setFileBreakpoints(path, next);
    },
    [breakpoints, setFileBreakpoints],
  );

  // ── phase B4b actions: setVariable, exception filters, function breakpoints, launch import ──

  /** Reload one container's first page (a value write can change its children). */
  const reloadContainer = useCallback(
    async (reference: number): Promise<void> => {
      if (sessionId === null || current === null) {
        return;
      }
      const response = await client.dapVariables(sessionId, {
        reference,
        start: 0,
        count: 100,
        generation: current.stop_generation,
      });
      setPages((previous) => {
        const next = new Map(previous);
        next.set(reference, mergeVariablePage(undefined, response));
        return next;
      });
    },
    [client, current, sessionId],
  );

  /**
   * Edit one breakpoint's condition/hit count. The engine replaces a source's whole set, so the
   * whole file's rows are re-sent with the one field changed.
   */
  const editBreakpointOption = useCallback(
    (row: DapBreakpointView, field: "condition" | "hit_condition", value: string) => {
      const sameFile = breakpointsRef.current.filter((entry) => entry.path === row.path);
      const next = sameFile.map((entry) => {
        const input = toInput(entry);
        if (entry.line !== row.line) {
          return input;
        }
        const trimmed = value.trim();
        if (field === "condition") {
          if (trimmed === "") {
            delete input.condition;
          } else {
            input.condition = trimmed;
          }
        } else if (trimmed === "") {
          delete input.hit_condition;
        } else {
          input.hit_condition = trimmed;
        }
        return input;
      });
      void setFileBreakpoints(row.path, next);
    },
    [setFileBreakpoints],
  );

  const updateFunctionBreakpoints = useCallback(
    (next: DapFunctionBreakpointView[]) => {
      if (sessionId === null) {
        setFunctionBreakpoints(next);
        return Promise.resolve();
      }
      return run(async () => {
        const response = await client.dapFunctionBreakpoints(sessionId, {
          breakpoints: next.map((row) => functionBreakpointInput(row)),
        });
        setFunctionBreakpoints(response.breakpoints);
      });
    },
    [client, run, sessionId],
  );

  const addFunctionBreakpoint = useCallback(
    (form: HTMLFormElement) => {
      const data = new FormData(form);
      const text = (name: string): string => {
        const value = data.get(name);
        return typeof value === "string" ? value.trim() : "";
      };
      const name = text("name");
      if (name.length === 0) {
        return;
      }
      if (functionBreakpoints.some((row) => row.name === name)) {
        setActionError(`Function breakpoint ${name} already exists`);
        return;
      }
      const condition = text("condition");
      const hitCount = text("hitCondition");
      void updateFunctionBreakpoints([
        ...functionBreakpoints,
        {
          name,
          ...(condition === "" ? {} : { condition }),
          ...(hitCount === "" ? {} : { hit_condition: hitCount }),
          verified: false,
        },
      ]);
      form.reset();
    },
    [functionBreakpoints, updateFunctionBreakpoints],
  );

  const removeFunctionBreakpoint = useCallback(
    (name: string) => {
      void updateFunctionBreakpoints(functionBreakpoints.filter((row) => row.name !== name));
    },
    [functionBreakpoints, updateFunctionBreakpoints],
  );

  const editFunctionBreakpointOption = useCallback(
    (row: DapFunctionBreakpointView, field: "condition" | "hit_condition", value: string) => {
      const trimmed = value.trim();
      void updateFunctionBreakpoints(
        functionBreakpoints.map((entry) => {
          if (entry.name !== row.name) {
            return entry;
          }
          const next: DapFunctionBreakpointView = { ...entry, verified: false };
          if (field === "condition") {
            if (trimmed === "") {
              delete next.condition;
            } else {
              next.condition = trimmed;
            }
          } else if (trimmed === "") {
            delete next.hit_condition;
          } else {
            next.hit_condition = trimmed;
          }
          return next;
        }),
      );
    },
    [functionBreakpoints, updateFunctionBreakpoints],
  );

  /**
   * Toggle one exception filter. A live session applies it immediately (the adapter must advertise
   * it); with no session the choice is persisted into the next `dap_session_create`.
   */
  const toggleExceptionFilter = useCallback(
    (id: string) => {
      const next = new Set(exceptionFilters);
      if (next.has(id)) {
        next.delete(id);
      } else {
        next.add(id);
      }
      setExceptionFilters(next);
      if (sessionId === null) {
        return;
      }
      void run(async () => {
        const response = await client.dapExceptionBreakpoints(sessionId, {
          filters: [...next],
          filter_options: [],
        });
        setExceptionFilters(new Set(response.filters));
        setNotice(
          `Exception filters: ${response.filters.length === 0 ? "none" : response.filters.join(", ")}`,
        );
      });
    },
    [client, exceptionFilters, run, sessionId],
  );

  /** Read the workspace's launch.json files into the configuration picker (no execution). */
  const importLaunchConfigs = useCallback(() => {
    if (workspace === null) {
      setActionError("No workspace is open. Open a folder first.");
      return;
    }
    void run(async () => {
      const report = await client.dapConfigImport({ workspace });
      setImportReport(report);
      setNotice(importSummary(report));
      const first = report.imported[0];
      if (first !== undefined) {
        setConfigName(first.name);
        setAdapterId(first.adapter);
        setConfigJson(JSON.stringify(first.config, null, 2));
      }
      config.reload();
    });
  }, [client, config, run, workspace]);

  /** Open the inline editor for one variable row. */
  const beginVariableEdit = useCallback((row: VariableRow) => {
    setEditingVariable({ reference: row.container, name: row.name, value: row.value });
  }, []);

  const commitVariableEdit = useCallback(
    (reference: number, name: string, value: string) => {
      if (sessionId === null || current === null) {
        return;
      }
      if (value === "") {
        setActionError("A new value expression cannot be empty");
        return;
      }
      void run(async () => {
        const response = await client.dapVariableSet(sessionId, {
          reference,
          name,
          value,
          generation: current.stop_generation,
        });
        setEditingVariable(null);
        await reloadContainer(reference);
        setNotice(`${response.name} = ${response.value}`);
      });
    },
    [client, current, reloadContainer, run, sessionId],
  );

  useEffect(() => {
    setDapToggleHandler(toggleBreakpoint);
    return () => {
      setDapToggleHandler(null);
    };
  }, [toggleBreakpoint]);

  // ── keyboard: F5/Shift+F5, F9, F10, F11, Shift+F11 (the old product's chords) ─────────────
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent): void => {
      switch (event.key) {
        case "F5":
          event.preventDefault();
          if (current?.state === "stopped") {
            void step("continue");
          } else if (sessionId === null) {
            void start();
          }
          return;
        case "F9":
          if (hasFocusedDapView() && toggleBreakpointAtCursor()) {
            event.preventDefault();
          }
          return;
        case "F10":
          event.preventDefault();
          void step("next");
          return;
        case "F11":
          event.preventDefault();
          void step(event.shiftKey ? "step_out" : "step_in");
          return;
        case "F2": {
          // The keyboard path for the new inline editors: F2 on a focused variable row opens the
          // value editor; F2 on a focused breakpoint/function row focuses its condition field.
          const active = document.activeElement as HTMLElement | null;
          const variableRow = active?.closest<HTMLElement>("[data-dap-var]") ?? null;
          if (variableRow !== null) {
            event.preventDefault();
            setEditingVariable({
              reference: Number(variableRow.dataset.dapReference ?? "0"),
              name: variableRow.dataset.dapName ?? "",
              value: variableRow.dataset.dapValue ?? "",
            });
            return;
          }
          const breakpointRow = active?.closest<HTMLElement>("[data-dap-breakpoint-row]") ?? null;
          if (breakpointRow !== null) {
            event.preventDefault();
            breakpointRow.querySelector<HTMLInputElement>("input")?.focus();
          }
          return;
        }
        case "Escape":
          if (editingVariable !== null) {
            event.preventDefault();
            setEditingVariable(null);
            return;
          }
          if (event.shiftKey && props.onClose !== undefined) {
            event.preventDefault();
            props.onClose();
          }
          return;
        default:
          return;
      }
    };
    // Capture phase: the debugger chords must win over the editor's own key handling when the
    // dock is open (F10/F5 would otherwise be swallowed by the focused CodeMirror surface).
    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
    };
  }, [current?.state, editingVariable, props, sessionId, start, step]);

  // ── render ─────────────────────────────────────────────────────────────────────────────
  const adapterOptions = adapters.data?.adapters ?? [];
  const state = sessionState(current?.state ?? (sessionId === null ? "created" : "created"));
  const variableRows = flattenVariables(scopes, pages, expanded, current?.stop_generation ?? 0);
  const groupedBreakpoints = breakpointsByFile(breakpoints);
  const adsFilterRows = exceptionFilterRows(current, exceptionFilters);
  const filterRows =
    adsFilterRows.length > 0
      ? adsFilterRows
      : [...exceptionFilters].sort().map((id) => ({
          id,
          label: `${id} (persisted; labels come from the adapter)`,
          enabled: true,
        }));
  const variableEditable = canSetVariable(current);
  const notes = current === null ? [] : unsupportedNotes(current);
  const selectedAdapter = adapterOptions.find((adapter) => adapter.id === adapterId);
  const missingAdapter =
    adapters.data !== null &&
    adapterOptions.length > 0 &&
    adapterOptions.every((adapter) => !adapter.available);

  return (
    <section className="cd-dap" role="region" aria-label="Debug">
      <header className="cd-dap-head">
        <h1 className="cd-dap-title">Debug</h1>
        <span className={`cd-dap-state cd-dap-state-${state.tone}`} role="status">
          {current === null ? "No session" : state.label}
        </span>
        <label className="cd-dap-field">
          <span>Adapter</span>
          <select
            aria-label="Debug adapter"
            value={adapterId}
            onChange={(event) => {
              const id = event.target.value;
              setAdapterId(id);
              const found = adapterOptions.find((adapter) => adapter.id === id);
              if (found !== undefined && !found.available) {
                setNotice(adapterOption(found).hint);
              }
            }}
          >
            {adapterOptions.length === 0 ? <option value={adapterId}>{adapterId}</option> : null}
            {adapterOptions.map((adapter) => (
              <option key={adapter.id} value={adapter.id} disabled={!adapter.available}>
                {adapterOption(adapter).label}
              </option>
            ))}
          </select>
        </label>
        <label className="cd-dap-field">
          <span>Configuration</span>
          <select
            aria-label="Launch configuration"
            value={configName ?? ""}
            onChange={(event) => {
              const name = event.target.value;
              setConfigName(name);
              const chosen =
                config.data?.launch_configs.find((entry) => entry.name === name) ??
                config.data?.detected.find((entry) => entry.name === name);
              if (chosen !== undefined) {
                setAdapterId(chosen.adapter);
                setConfigJson(JSON.stringify(chosen.config, null, 2));
              }
            }}
          >
            <option value="">(custom)</option>
            {[...(config.data?.launch_configs ?? []), ...(config.data?.detected ?? [])].map(
              (entry) => (
                <option key={`${entry.name}:${entry.adapter}`} value={entry.name}>
                  {entry.name}
                </option>
              ),
            )}
          </select>
        </label>
        <div className="cd-dap-toolbar" role="group" aria-label="Debug controls">
          <button
            type="button"
            onClick={() => void start()}
            disabled={
              busy ||
              (sessionId !== null &&
                current !== null &&
                !["terminated", "failed", "disconnected"].includes(current.state))
            }
            title="Start a debug session (F5 when idle)"
          >
            Start
          </button>
          <button
            type="button"
            onClick={() => void step("continue")}
            disabled={!verbEnabled(current, "continue") || busy}
            title={verbReason(current, "continue") ?? "Continue (F5)"}
          >
            Continue
          </button>
          <button
            type="button"
            onClick={() => void step("pause")}
            disabled={!verbEnabled(current, "pause") || busy}
            title={verbReason(current, "pause") ?? "Pause"}
          >
            Pause
          </button>
          <button
            type="button"
            onClick={() => void step("next")}
            disabled={!verbEnabled(current, "stepOver") || busy}
            title={verbReason(current, "stepOver") ?? "Step over (F10)"}
          >
            Step over
          </button>
          <button
            type="button"
            onClick={() => void step("step_in")}
            disabled={!verbEnabled(current, "stepIn") || busy}
            title={verbReason(current, "stepIn") ?? "Step into (F11)"}
          >
            Step in
          </button>
          <button
            type="button"
            onClick={() => void step("step_out")}
            disabled={!verbEnabled(current, "stepOut") || busy}
            title={verbReason(current, "stepOut") ?? "Step out (Shift+F11)"}
          >
            Step out
          </button>
          <button
            type="button"
            onClick={() => void restart()}
            disabled={!verbEnabled(current, "restart") || busy}
            title={verbReason(current, "restart") ?? "Restart"}
          >
            Restart
          </button>
          <button
            type="button"
            onClick={() => void stopSession()}
            disabled={!verbEnabled(current, "stop") || busy}
            title="Stop the debug session (Shift+F5)"
          >
            Stop
          </button>
          {props.onClose !== undefined ? (
            <button type="button" onClick={props.onClose} title="Close the Debug dock">
              Close
            </button>
          ) : null}
        </div>
      </header>

      {missingAdapter ? (
        <p className="cd-dap-notice" role="note">
          No debug adapter is installed.{" "}
          {adapterOptions
            .map((adapter) => adapterOption(adapter).hint)
            .filter((hint) => hint !== null)
            .join(" · ")}
        </p>
      ) : null}
      {selectedAdapter !== undefined && !selectedAdapter.available ? (
        <p className="cd-dap-notice" role="note">
          {selectedAdapter.label} is not installed: {adapterOption(selectedAdapter).hint}
        </p>
      ) : null}
      {current?.failure !== undefined && current?.failure !== null ? (
        <p className="cd-dap-error" role="alert">
          {current.failure}
        </p>
      ) : null}
      {actionError !== null ? (
        <p className="cd-dap-error" role="alert">
          {actionError}
        </p>
      ) : null}
      {notice !== null ? <p className="cd-dap-notice">{notice}</p> : null}
      {current?.last_stop !== undefined && current?.last_stop !== null ? (
        <p className="cd-dap-stop" role="status">
          Paused: {stopSummary(current)}
        </p>
      ) : null}

      <div className="cd-dap-grid">
        <section className="cd-dap-pane" aria-label="Launch configuration">
          <h2>Launch</h2>
          <textarea
            aria-label="Launch configuration JSON"
            className="cd-dap-json"
            spellCheck={false}
            value={configJson}
            onChange={(event) => setConfigJson(event.target.value)}
          />
          <p className="cd-dap-muted">
            The engine validates the mapped keys and passes the rest to the adapter.{" "}
            {config.data?.detected[0]?.basis ?? "No configuration was auto-detected."}
          </p>
          <div className="cd-dap-import" role="group" aria-label="Launch configuration import">
            <button
              type="button"
              onClick={() => void importLaunchConfigs()}
              disabled={busy || workspace === null}
              title="Read .vscode/launch.json and .codedon/launch.json into the picker (nothing is executed)"
            >
              Import launch.json
            </button>
            <span className="cd-dap-muted">
              Reads <code>.vscode/launch.json</code> and <code>.codedon/launch.json</code>; merges
              by name and validates each configuration. Nothing is launched.
            </span>
          </div>
          {importReport !== null ? (
            <div className="cd-dap-import-report" role="group" aria-label="Import report">
              <p role="status">{importSummary(importReport)}</p>
              <ul aria-label="Launch files read">
                {importReport.sources.map((source) => (
                  <li key={`${source.kind}:${source.path}`}>{importSourceLine(source)}</li>
                ))}
              </ul>
              {importReport.imported.length === 0 ? null : (
                <ul aria-label="Imported launch configurations">
                  {importReport.imported.map((row) => (
                    <li key={`${row.source}:${row.name}`}>
                      {row.name} ({row.adapter}, {row.source})
                    </li>
                  ))}
                </ul>
              )}
              {importReport.skipped.length === 0 ? null : (
                <ul className="cd-dap-warnings" aria-label="Skipped launch configurations">
                  {importReport.skipped.map((reason) => (
                    <li key={reason}>{reason}</li>
                  ))}
                </ul>
              )}
            </div>
          ) : null}
        </section>

        <section className="cd-dap-pane" aria-label="Call stack">
          <h2>Call stack</h2>
          <label className="cd-dap-field">
            <span>Thread</span>
            <select
              aria-label="Thread"
              value={selectedThread ?? ""}
              onChange={(event) => {
                const thread = Number(event.target.value);
                setSelectedThread(thread);
                if (sessionId !== null) {
                  void client
                    .dapStack(sessionId, { thread })
                    .then((response) => {
                      setFrames(response.frames);
                      setSelectedFrame(response.frames[0]?.id ?? null);
                    })
                    .catch((failure: unknown) => setActionError(errorText(failure)));
                }
              }}
            >
              {threads.length === 0 ? <option value="">(no threads)</option> : null}
              {threads.map((thread) => (
                <option key={thread.id} value={thread.id}>
                  {thread.name}
                </option>
              ))}
            </select>
          </label>
          {frames.length === 0 ? (
            <p className="cd-dap-muted">No stack frames: the session is not paused.</p>
          ) : (
            <ul className="cd-dap-frames" aria-label="Stack frames">
              {frames.map((frame) => (
                <li key={frame.id}>
                  <button
                    type="button"
                    className="cd-dap-frame"
                    aria-pressed={selectedFrame === frame.id}
                    onClick={() => setSelectedFrame(frame.id)}
                  >
                    {frameLabel(frame)}
                  </button>
                </li>
              ))}
            </ul>
          )}
          <h2>Variables</h2>
          {variableRows.length === 0 ? (
            <p className="cd-dap-muted">Expand a stopped frame to read its scopes.</p>
          ) : (
            <ul className="cd-dap-vars" role="tree" aria-label="Variables">
              {variableRows.map((row) => (
                <li
                  key={row.key}
                  role="treeitem"
                  aria-level={row.depth + 1}
                  aria-expanded={row.expandable ? expanded.has(row.reference) : undefined}
                  data-dap-var="true"
                  data-dap-name={row.name}
                  data-dap-value={row.value}
                  data-dap-reference={row.container}
                  style={{ paddingLeft: `${row.depth * 14}px` }}
                >
                  {row.expandable ? (
                    <button
                      type="button"
                      className="cd-dap-expand"
                      aria-label={`${expanded.has(row.reference) ? "Collapse" : "Expand"} ${row.name}`}
                      onClick={() => void toggleExpand(row.reference, row)}
                    >
                      {expanded.has(row.reference) ? "▾" : "▸"}
                    </button>
                  ) : (
                    <span className="cd-dap-expand" aria-hidden="true">
                      ·
                    </span>
                  )}
                  <span className="cd-dap-var-name">{row.name}</span>
                  <span className="cd-dap-var-value">
                    {row.value}
                    {row.truncated ? " …(truncated)" : ""}
                  </span>
                  {row.type !== null ? <span className="cd-dap-var-type">{row.type}</span> : null}
                  {variableEditable && row.type !== null && row.type !== "scope" ? (
                    editingVariable !== null &&
                    editingVariable.reference === row.container &&
                    editingVariable.name === row.name ? (
                      <form
                        className="cd-dap-inline-edit"
                        onSubmit={(event) => {
                          event.preventDefault();
                          void commitVariableEdit(
                            editingVariable.reference,
                            editingVariable.name,
                            editingVariable.value,
                          );
                        }}
                      >
                        <input
                          autoFocus
                          aria-label={`New value for ${row.name}`}
                          value={editingVariable.value}
                          onChange={(event) =>
                            setEditingVariable({
                              ...editingVariable,
                              value: event.target.value,
                            })
                          }
                          onKeyDown={(event) => {
                            if (event.key === "Escape") {
                              event.preventDefault();
                              setEditingVariable(null);
                            }
                          }}
                        />
                        <button type="submit">Set</button>
                        <button type="button" onClick={() => setEditingVariable(null)}>
                          Cancel
                        </button>
                      </form>
                    ) : (
                      <button
                        type="button"
                        className="cd-dap-var-edit"
                        aria-label={`Edit value of ${row.name}`}
                        onClick={() => beginVariableEdit(row)}
                        title={`Edit the value of ${row.name} (F2)`}
                      >
                        Edit
                      </button>
                    )
                  ) : null}
                </li>
              ))}
            </ul>
          )}
        </section>

        <section className="cd-dap-pane" aria-label="Watch and breakpoints">
          <h2>Watch</h2>
          <form
            className="cd-dap-watch-add"
            onSubmit={(event) => {
              event.preventDefault();
              const input = new FormData(event.currentTarget).get("expression");
              const expression = typeof input === "string" ? input.trim() : "";
              if (expression.length === 0) {
                return;
              }
              setWatches((entries) => [...entries, expression]);
              void evaluate(expression, "watch");
              event.currentTarget.reset();
            }}
          >
            <input name="expression" aria-label="Add a watch expression" placeholder="expression" />
            <button type="submit">Add watch</button>
          </form>
          {watches.length === 0 ? (
            <p className="cd-dap-muted">No watch expressions.</p>
          ) : (
            <ul className="cd-dap-watches" aria-label="Watch expressions">
              {watches.map((expression) => (
                <li key={expression}>
                  <span className="cd-dap-var-name">{expression}</span>
                  <span className="cd-dap-var-value">
                    {watchResults.get(expression) ?? "(not evaluated yet)"}
                  </span>
                  <button
                    type="button"
                    aria-label={`Remove watch ${expression}`}
                    onClick={() =>
                      setWatches((entries) => entries.filter((entry) => entry !== expression))
                    }
                  >
                    Remove
                  </button>
                </li>
              ))}
            </ul>
          )}

          <h2>Exception filters</h2>
          {filterRows.length === 0 ? (
            <p className="cd-dap-muted">
              No exception filters. Start a session whose adapter advertises filters to enable them.
            </p>
          ) : (
            <>
              <fieldset className="cd-dap-filters" aria-label="Exception filters">
                <legend className="cd-dap-sr">Exception filters</legend>
                {filterRows.map((filter) => (
                  <label key={filter.id}>
                    <input
                      type="checkbox"
                      checked={filter.enabled}
                      disabled={busy}
                      onChange={() => toggleExceptionFilter(filter.id)}
                    />
                    <span>{filter.label}</span>
                  </label>
                ))}
              </fieldset>
              <p className="cd-dap-muted">
                {current === null
                  ? "Applied to the next debug session."
                  : current.capabilities.exception_filter_options
                    ? "Applied immediately; filter conditions are not edited here."
                    : "Applied immediately."}
              </p>
            </>
          )}

          <h2>Breakpoints</h2>
          {groupedBreakpoints.length === 0 ? (
            <p className="cd-dap-muted">
              No breakpoints. Click the editor gutter, press F9 at a line, or add one below.
            </p>
          ) : (
            <table className="cd-dap-breakpoints-table" aria-label="Breakpoints">
              <thead>
                <tr>
                  <th scope="col">File</th>
                  <th scope="col">Line</th>
                  <th scope="col">State</th>
                  <th scope="col">Options</th>
                  <th scope="col">Remove</th>
                </tr>
              </thead>
              <tbody>
                {groupedBreakpoints.flatMap((group) =>
                  group.rows.map((row) => {
                    const presentation = breakpointState(row);
                    return (
                      <tr key={`${row.path}:${row.line}`} data-dap-breakpoint-row="true">
                        <td>{row.path}</td>
                        <td>{row.line}</td>
                        <td>{presentation.label}</td>
                        <td className="cd-dap-options">
                          <label>
                            <span className="cd-dap-option-label">Condition</span>
                            <input
                              key={`${row.path}:${row.line}:condition:${row.condition ?? ""}`}
                              aria-label={`Condition for ${row.path}:${row.line}`}
                              defaultValue={row.condition ?? ""}
                              placeholder="always"
                              spellCheck={false}
                              onBlur={(event) =>
                                editBreakpointOption(row, "condition", event.target.value)
                              }
                              onKeyDown={(event) => {
                                if (event.key === "Enter") {
                                  event.preventDefault();
                                  editBreakpointOption(row, "condition", event.currentTarget.value);
                                  event.currentTarget.blur();
                                }
                              }}
                            />
                          </label>
                          <label>
                            <span className="cd-dap-option-label">Hit count</span>
                            <input
                              key={`${row.path}:${row.line}:hit:${row.hit_condition ?? ""}`}
                              aria-label={`Hit count for ${row.path}:${row.line}`}
                              defaultValue={row.hit_condition ?? ""}
                              placeholder="every hit"
                              spellCheck={false}
                              onBlur={(event) =>
                                editBreakpointOption(row, "hit_condition", event.target.value)
                              }
                              onKeyDown={(event) => {
                                if (event.key === "Enter") {
                                  event.preventDefault();
                                  editBreakpointOption(
                                    row,
                                    "hit_condition",
                                    event.currentTarget.value,
                                  );
                                  event.currentTarget.blur();
                                }
                              }}
                            />
                          </label>
                          {row.log_message !== null && row.log_message !== undefined ? (
                            <span className="cd-dap-muted">log {row.log_message}</span>
                          ) : null}
                        </td>
                        <td>
                          <button
                            type="button"
                            aria-label={`Remove breakpoint at ${row.path}:${row.line}`}
                            onClick={() =>
                              void setFileBreakpoints(
                                row.path,
                                breakpoints
                                  .filter(
                                    (entry) =>
                                      !(entry.path === row.path && entry.line === row.line),
                                  )
                                  .map((entry) => toInput(entry)),
                              )
                            }
                          >
                            Remove
                          </button>
                        </td>
                      </tr>
                    );
                  }),
                )}
              </tbody>
            </table>
          )}
          <h2>Function breakpoints</h2>
          <form
            className="cd-dap-fn-add"
            onSubmit={(event) => {
              event.preventDefault();
              addFunctionBreakpoint(event.currentTarget);
            }}
          >
            <input
              name="name"
              aria-label="Function name"
              placeholder="function name"
              spellCheck={false}
              required
            />
            <input
              name="condition"
              aria-label="Function breakpoint condition"
              placeholder="condition (optional)"
              spellCheck={false}
            />
            <input
              name="hitCondition"
              aria-label="Function breakpoint hit count"
              placeholder="hit count (optional)"
              spellCheck={false}
            />
            <button type="submit" disabled={busy}>
              Add function breakpoint
            </button>
          </form>
          {functionBreakpoints.length === 0 ? (
            <p className="cd-dap-muted">
              No function breakpoints.
              {current === null
                ? " They are applied when a session starts."
                : current.capabilities.function_breakpoints
                  ? ""
                  : " The adapter does not advertise function breakpoints."}
            </p>
          ) : (
            <table className="cd-dap-functions-table" aria-label="Function breakpoints">
              <thead>
                <tr>
                  <th scope="col">Function</th>
                  <th scope="col">Condition</th>
                  <th scope="col">Hit count</th>
                  <th scope="col">State</th>
                  <th scope="col">Remove</th>
                </tr>
              </thead>
              <tbody>
                {functionBreakpoints.map((row) => {
                  const presentation = functionBreakpointState(row);
                  return (
                    <tr key={row.name} data-dap-breakpoint-row="true">
                      <td>{row.name}</td>
                      <td>
                        <input
                          key={`${row.name}:condition:${row.condition ?? ""}`}
                          aria-label={`Condition for function ${row.name}`}
                          defaultValue={row.condition ?? ""}
                          placeholder="always"
                          spellCheck={false}
                          onBlur={(event) =>
                            editFunctionBreakpointOption(row, "condition", event.target.value)
                          }
                          onKeyDown={(event) => {
                            if (event.key === "Enter") {
                              event.preventDefault();
                              editFunctionBreakpointOption(
                                row,
                                "condition",
                                event.currentTarget.value,
                              );
                              event.currentTarget.blur();
                            }
                          }}
                        />
                      </td>
                      <td>
                        <input
                          key={`${row.name}:hit:${row.hit_condition ?? ""}`}
                          aria-label={`Hit count for function ${row.name}`}
                          defaultValue={row.hit_condition ?? ""}
                          placeholder="every hit"
                          spellCheck={false}
                          onBlur={(event) =>
                            editFunctionBreakpointOption(row, "hit_condition", event.target.value)
                          }
                          onKeyDown={(event) => {
                            if (event.key === "Enter") {
                              event.preventDefault();
                              editFunctionBreakpointOption(
                                row,
                                "hit_condition",
                                event.currentTarget.value,
                              );
                              event.currentTarget.blur();
                            }
                          }}
                        />
                      </td>
                      <td>{presentation.label}</td>
                      <td>
                        <button
                          type="button"
                          aria-label={`Remove function breakpoint ${row.name}`}
                          onClick={() => removeFunctionBreakpoint(row.name)}
                        >
                          Remove
                        </button>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          )}
          {notes.length > 0 ? (
            <ul className="cd-dap-notes" aria-label="Adapter limitations">
              {notes.map((note) => (
                <li key={note}>{note}</li>
              ))}
            </ul>
          ) : null}
        </section>
      </div>

      <section className="cd-dap-console" aria-label="Debug console">
        <div className="cd-dap-console-head">
          <h2>Console</h2>
          <button type="button" onClick={() => setConsoleEntries([])}>
            Clear
          </button>
        </div>
        <div className="cd-dap-transcript" role="log" aria-live="polite" aria-label="Debug output">
          {consoleEntries.length === 0 ? (
            <p className="cd-dap-muted">Console output appears here.</p>
          ) : (
            consoleEntries.map((entry) => (
              <p key={entry.id} className={`cd-dap-entry cd-dap-entry-${entry.kind}`}>
                {entry.kind === "expression" || entry.kind === "error" ? (
                  <>
                    <span className="cd-dap-var-name">› {entry.expression}</span>{" "}
                    <span className="cd-dap-var-value">{entry.text}</span>
                    {entry.type !== null && entry.type !== undefined ? (
                      <span className="cd-dap-var-type"> : {entry.type}</span>
                    ) : null}
                  </>
                ) : (
                  entry.text
                )}
              </p>
            ))
          )}
        </div>
        <form
          className="cd-dap-repl"
          onSubmit={(event) => {
            event.preventDefault();
            void submitRepl();
          }}
        >
          <input
            aria-label="Evaluate an expression"
            placeholder="Evaluate an expression (Up/Down for history)"
            value={replInput}
            onChange={(event) => setReplInput(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "ArrowUp") {
                event.preventDefault();
                setHistoryOffset((offset) => offset + 1);
                setReplInput(historyEntry(history, historyOffset + 1));
              } else if (event.key === "ArrowDown") {
                event.preventDefault();
                const next = Math.max(historyOffset - 1, 0);
                setHistoryOffset(next);
                setReplInput(historyEntry(history, next));
              }
            }}
          />
          <button type="submit" disabled={!verbEnabled(current, "evaluate")}>
            Evaluate
          </button>
        </form>
        {verbEnabled(current, "evaluate") ? null : (
          <p className="cd-dap-muted">{verbReason(current, "evaluate")}</p>
        )}
      </section>
    </section>
  );
}

/** Project a file's requested breakpoints onto the table rows, preserving known verification. */
function projectBreakpoints(
  previous: DapBreakpointView[],
  path: string,
  inputs: DapBreakpointInput[],
): DapBreakpointView[] {
  const known = new Map(
    previous.filter((entry) => entry.path === path).map((entry) => [entry.line, entry] as const),
  );
  const others = previous.filter((entry) => entry.path !== path);
  const rows = inputs.map((input): DapBreakpointView => {
    const existing = known.get(input.line);
    const row: DapBreakpointView = {
      path,
      line: input.line,
      enabled: input.enabled,
      verified: existing?.verified ?? false,
      stale: existing?.stale ?? false,
    };
    if (input.condition !== null && input.condition !== undefined) {
      row.condition = input.condition;
    }
    if (input.hit_condition !== null && input.hit_condition !== undefined) {
      row.hit_condition = input.hit_condition;
    }
    if (input.log_message !== null && input.log_message !== undefined) {
      row.log_message = input.log_message;
    }
    if (existing?.verified_line !== undefined) {
      row.verified_line = existing.verified_line;
    }
    if (existing?.message !== undefined) {
      row.message = existing.message;
    }
    if (existing?.adapter_id !== undefined) {
      row.adapter_id = existing.adapter_id;
    }
    return row;
  });
  return [...others, ...rows];
}

/** A table row back to the wire input shape (the engine replaces a source's whole set). */
function toInput(row: DapBreakpointView): DapBreakpointInput {
  return {
    line: row.line,
    ...(row.column === null || row.column === undefined ? {} : { column: row.column }),
    ...(row.condition === null || row.condition === undefined ? {} : { condition: row.condition }),
    ...(row.hit_condition === null || row.hit_condition === undefined
      ? {}
      : { hit_condition: row.hit_condition }),
    ...(row.log_message === null || row.log_message === undefined
      ? {}
      : { log_message: row.log_message }),
    enabled: row.enabled,
  };
}
