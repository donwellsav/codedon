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
import { Fragment, useCallback, useEffect, useMemo, useRef, useState } from "react";

import type { DapAdapterInfo } from "../../lib/api/generated/DapAdapterInfo";
import type { DapBreakpointInput } from "../../lib/api/generated/DapBreakpointInput";
import type { DapBreakpointView } from "../../lib/api/generated/DapBreakpointView";
import type { DapCompoundStartResponse } from "../../lib/api/generated/DapCompoundStartResponse";
import type { DapConfigImportResponse } from "../../lib/api/generated/DapConfigImportResponse";
import type { DapConfigResponse } from "../../lib/api/generated/DapConfigResponse";
import type { DapFrameView } from "../../lib/api/generated/DapFrameView";
import type { DapFunctionBreakpointInput } from "../../lib/api/generated/DapFunctionBreakpointInput";
import type { DapFunctionBreakpointView } from "../../lib/api/generated/DapFunctionBreakpointView";
import type { DapInlineValueView } from "../../lib/api/generated/DapInlineValueView";
import type { DapProcessView } from "../../lib/api/generated/DapProcessView";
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
  attachConfigDefault,
  attachConfigWithPid,
  attachPidKey,
  attachPidValue,
  breakpointInput,
  breakpointInputsWithField,
  breakpointState,
  breakpointsByFile,
  canSetVariable,
  clampSourceLine,
  compoundResultLine,
  compoundResultSummary,
  compoundRows,
  compoundStartReason,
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
  processLabel,
  pushHistory,
  runToCursorReason,
  sessionState,
  sourceLines,
  stopSummary,
  unsupportedNotes,
  verbEnabled,
  verbReason,
  type BreakpointEditField,
  type CompoundRow,
  type ConsoleEntry,
  type FrameSource,
  type VariableRow,
} from "../../lib/model/dap";
import { useCommandClient, useShellController, useShellDispatch, useShellState } from "../useShell";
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
  const controller = useShellController();
  const shell = useShellState();
  const dispatch = useShellDispatch();
  const workspace = useMemo(
    () =>
      shell.activeWorkspace ?? shell.workspaces.openIds[0] ?? shell.workspaces.items[0]?.id ?? null,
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
  // ── phase B4c: the attach tab, the process browser and the source pane ─────────────────────
  const [mode, setMode] = useState<"launch" | "attach">("launch");
  const [attachJson, setAttachJson] = useState(() =>
    JSON.stringify(attachConfigDefault(), null, 2),
  );
  const [attachPid, setAttachPid] = useState<number | null>(null);
  const [processFilter, setProcessFilter] = useState("");
  const [processes, setProcesses] = useState<DapProcessView[]>([]);
  const [processTotal, setProcessTotal] = useState(0);
  const [processTruncated, setProcessTruncated] = useState(false);
  const [processNote, setProcessNote] = useState<string | null>(null);
  const [processError, setProcessError] = useState<string | null>(null);
  const [processLoading, setProcessLoading] = useState(false);
  const sourceRef = useRef<HTMLDivElement | null>(null);
  // ── gaps-dap-source: the source pane's selected line, inline values and run-to-cursor ───────
  const [sourceCursorLine, setSourceCursorLine] = useState<number | null>(null);
  const [inlineValues, setInlineValues] = useState<DapInlineValueView[]>([]);
  const [inlineValuesNote, setInlineValuesNote] = useState<string | null>(null);
  const [runToCursorNotice, setRunToCursorNotice] = useState<string | null>(null);
  // ── phase B4b: function breakpoints, exception filters, launch.json import, variable edits ──
  const [functionBreakpoints, setFunctionBreakpoints] = useState<DapFunctionBreakpointView[]>([]);
  const [exceptionFilters, setExceptionFilters] = useState<Set<string>>(new Set());
  const [exceptionConditions, setExceptionConditions] = useState<Map<string, string>>(new Map());
  const [sourceView, setSourceView] = useState<{
    phase: "idle" | "loading" | "ready" | "outside" | "error";
    source: FrameSource | null;
    content: string;
    truncated: boolean;
    message: string | null;
  }>({ phase: "idle", source: null, content: "", truncated: false, message: null });
  const [importReport, setImportReport] = useState<DapConfigImportResponse | null>(null);
  // ── schema revision 45: compound launch configurations ─────────────────────────────────────
  const [compoundBusy, setCompoundBusy] = useState<string | null>(null);
  const [compoundResult, setCompoundResult] = useState<DapCompoundStartResponse | null>(null);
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
      setExceptionConditions(filterConditions(loaded.exception_filter_options));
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
        if (chosen.request === "attach") {
          const pid = attachPidValue(chosen.config);
          setAttachJson(JSON.stringify(chosen.config, null, 2));
          setAttachPid(pid);
          if (pid !== null) {
            setMode("attach");
          }
        }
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

  // ── the source pane: the selected (or top) frame's file, read-only ────────────────────────
  const selectedFrameView = useMemo(
    () => frames.find((frame) => frame.id === selectedFrame) ?? frames[0] ?? null,
    [frames, selectedFrame],
  );
  const frameSourceRef = useMemo(() => frameSource(selectedFrameView), [selectedFrameView]);
  useEffect(() => {
    if (workspace === null || frameSourceRef === null) {
      setSourceView({ phase: "idle", source: null, content: "", truncated: false, message: null });
      return;
    }
    if (frameSourceRef.kind === "absolute") {
      setSourceView({
        phase: "outside",
        source: frameSourceRef,
        content: "",
        truncated: false,
        message:
          "This frame's source is outside the workspace; it is shown but never opened or read.",
      });
      return;
    }
    if (frameSourceRef.kind === "reference") {
      if (sessionId === null) {
        setSourceView({
          phase: "idle",
          source: null,
          content: "",
          truncated: false,
          message: null,
        });
        return;
      }
      let cancelled = false;
      setSourceView({
        phase: "loading",
        source: frameSourceRef,
        content: "",
        truncated: false,
        message: null,
      });
      void client
        .dapSource(sessionId, { source_reference: frameSourceRef.reference })
        .then((response) => {
          if (!cancelled) {
            setSourceView({
              phase: "ready",
              source: frameSourceRef,
              content: response.content,
              truncated: response.truncated,
              message:
                response.mime_type === null || response.mime_type === undefined
                  ? null
                  : `Adapter-provided source (${response.mime_type})`,
            });
          }
        })
        .catch((failure: unknown) => {
          if (!cancelled) {
            setSourceView({
              phase: "error",
              source: frameSourceRef,
              content: "",
              truncated: false,
              message: errorText(failure),
            });
          }
        });
      return () => {
        cancelled = true;
      };
    }
    let cancelled = false;
    setSourceView({
      phase: "loading",
      source: frameSourceRef,
      content: "",
      truncated: false,
      message: null,
    });
    void client
      .filesRead({ workspace, path: frameSourceRef.path, max_bytes: 256 * 1024 })
      .then((response) => {
        if (!cancelled) {
          setSourceView({
            phase: "ready",
            source: frameSourceRef,
            content: response.content,
            truncated: response.truncated,
            message: response.truncated
              ? "The file is larger than the read cap; the source view shows a prefix."
              : null,
          });
        }
      })
      .catch((failure: unknown) => {
        if (!cancelled) {
          setSourceView({
            phase: "error",
            source: frameSourceRef,
            content: "",
            truncated: false,
            message: errorText(failure),
          });
        }
      });
    return () => {
      cancelled = true;
    };
  }, [client, frameSourceRef, sessionId, workspace]);

  // ── gaps-dap-source: the source pane's selected line and the adapter's inline values ────────
  const selectedFrameLine = selectedFrameView?.line ?? null;
  const sourceFilePath = sourceView.source?.kind === "file" ? sourceView.source.path : null;
  useEffect(() => {
    if (sourceView.phase !== "ready") {
      setSourceCursorLine(null);
      setRunToCursorNotice(null);
      return;
    }
    if (selectedFrameLine !== null) {
      // The stop (or the selected frame) sets the starting line; the user can then move it.
      setSourceCursorLine(selectedFrameLine);
    }
  }, [sourceView.phase, sourceView.source, selectedFrameLine]);

  const inlineValuesSupported = current?.capabilities.inline_values ?? false;
  useEffect(() => {
    setInlineValues([]);
    setInlineValuesNote(null);
    if (sessionId === null || current?.state !== "stopped") {
      return;
    }
    if (!inlineValuesSupported) {
      // The honest documentation of the unsupported case: no round-trip, no invented values.
      setInlineValuesNote(
        "Inline values are unavailable: the adapter does not advertise supportsInlineValues.",
      );
      return;
    }
    if (selectedFrameView === null || sourceView.phase !== "ready") {
      return;
    }
    let cancelled = false;
    const generation = current.stop_generation;
    void client
      .dapInlineValues(sessionId, {
        frame: selectedFrameView.id,
        line: selectedFrameView.line,
        generation,
      })
      .then((response) => {
        if (!cancelled) {
          setInlineValues(response.values);
        }
      })
      .catch((failure: unknown) => {
        if (!cancelled) {
          setInlineValuesNote(errorText(failure));
        }
      });
    return () => {
      cancelled = true;
    };
  }, [
    client,
    current?.state,
    current?.stop_generation,
    inlineValuesSupported,
    selectedFrameView,
    sessionId,
    sourceView.phase,
  ]);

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

  /** Load the bounded attach process list through the engine (read-only, unprivileged). */
  const refreshProcesses = useCallback(
    (filter: string) => {
      if (workspace === null) {
        setProcessError("No workspace is open. Open a folder first.");
        return;
      }
      setProcessLoading(true);
      setProcessError(null);
      void client
        .dapProcesses({
          workspace,
          ...(filter.trim() === "" ? {} : { filter: filter.trim() }),
          limit: 100,
        })
        .then((response) => {
          setProcesses(response.processes);
          setProcessTotal(response.total);
          setProcessTruncated(response.truncated);
          setProcessNote(response.note ?? null);
        })
        .catch((failure: unknown) => {
          setProcesses([]);
          setProcessTotal(0);
          setProcessTruncated(false);
          setProcessNote(null);
          setProcessError(errorText(failure));
        })
        .finally(() => {
          setProcessLoading(false);
        });
    },
    [client, workspace],
  );
  // The attach tab lists once when it is first opened (an explicit Refresh re-lists).
  useEffect(() => {
    if (mode === "attach" && processes.length === 0 && !processLoading && processError === null) {
      refreshProcesses(processFilter);
    }
  }, [mode, workspace, processes.length, processLoading, processError]);

  /**
   * Persist the exception filters/conditions for the workspace when no session is live. The
   * engine's `setExceptionBreakpoints` route persists both while a session runs; this path keeps
   * the next-session truth across a webview reload.
   */
  const persistDebugConfig = useCallback(
    async (enabled: ReadonlySet<string>, conditions: ReadonlyMap<string, string>) => {
      const loaded = config.data;
      if (workspace === null || loaded === null) {
        return;
      }
      const payload = exceptionFilterPayload(enabled, conditions);
      const breakpointsForWire = breakpointsByFile(breakpointsRef.current).map((group) => ({
        path: group.path,
        breakpoints: group.rows.map((row) => breakpointInput(row)),
      }));
      const response = await client.dapConfigSet({
        workspace,
        launch_configs: loaded.launch_configs,
        compounds: loaded.compounds ?? [],
        ...(loaded.last === null || loaded.last === undefined ? {} : { last: loaded.last }),
        watches,
        breakpoints: breakpointsForWire,
        adapter_overrides: loaded.adapter_overrides,
        exception_filters: payload.filters,
        exception_filter_options: payload.filter_options,
        function_breakpoints: functionBreakpoints.map((row) => functionBreakpointInput(row)),
      });
      setExceptionFilters(new Set(response.exception_filters));
      setExceptionConditions(filterConditions(response.exception_filter_options));
      config.reload();
    },
    [client, config, functionBreakpoints, watches, workspace],
  );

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
      const filterPayload = exceptionFilterPayload(exceptionFilters, exceptionConditions);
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
        exception_filters: filterPayload.filters,
        exception_filter_options: filterPayload.filter_options,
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
    exceptionConditions,
    exceptionFilters,
    functionBreakpoints,
    run,
    sessions,
    watches,
    workspace,
  ]);

  const attach = useCallback(async () => {
    if (workspace === null) {
      setActionError("No workspace is open. Open a folder first.");
      return;
    }
    let parsed: unknown;
    try {
      parsed = JSON.parse(attachJson) as unknown;
    } catch (failure) {
      setActionError(`The attach configuration is not JSON: ${errorText(failure)}`);
      return;
    }
    if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
      setActionError("The attach configuration must be a JSON object.");
      return;
    }
    const pid = attachPidValue(parsed);
    if (pid === null) {
      setActionError("Select an attachable process first (it supplies a typed pid).");
      return;
    }
    const filterPayload = exceptionFilterPayload(exceptionFilters, exceptionConditions);
    await run(async () => {
      const created = await client.dapSessionCreate({
        workspace,
        adapter: adapterId,
        request: "attach",
        config: parsed as Record<string, unknown>,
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
        exception_filters: filterPayload.filters,
        exception_filter_options: filterPayload.filter_options,
        function_breakpoints: functionBreakpoints.map((row) =>
          functionBreakpointInput(row),
        ) as DapFunctionBreakpointInput[],
      });
      setSessionId(created.id);
      setNotice(`Attached with ${created.adapter_label} to pid ${pid}.`);
      consoleId.current += 1;
      setConsoleEntries((entries) => [
        ...entries,
        {
          id: `attach:${consoleId.current}`,
          kind: "notice",
          category: null,
          text: `Attached to process ${pid}`,
        },
      ]);
      sessions.reload();
    });
  }, [
    adapterId,
    attachJson,
    breakpoints,
    client,
    exceptionConditions,
    exceptionFilters,
    functionBreakpoints,
    run,
    sessions,
    watches,
    workspace,
  ]);

  const selectProcess = useCallback(
    (row: DapProcessView) => {
      let parsed: unknown;
      try {
        parsed = JSON.parse(attachJson) as unknown;
      } catch (failure) {
        setActionError(`Fix the attach configuration JSON first: ${errorText(failure)}`);
        return;
      }
      if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
        setActionError("The attach configuration must be a JSON object.");
        return;
      }
      setAttachPid(row.pid);
      setAttachJson(
        JSON.stringify(
          attachConfigWithPid(parsed as Record<string, unknown>, adapterId, row.pid),
          null,
          2,
        ),
      );
      setNotice(`Selected ${processLabel(row)} for the attach configuration.`);
    },
    [adapterId, attachJson],
  );

  // Changing the adapter while a process is selected rewrites the pid under that adapter's key.
  useEffect(() => {
    if (attachPid === null) {
      return;
    }
    setAttachJson((current) => {
      try {
        const parsed = JSON.parse(current) as unknown;
        if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
          return current;
        }
        return JSON.stringify(
          attachConfigWithPid(parsed as Record<string, unknown>, adapterId, attachPid),
          null,
          2,
        );
      } catch {
        return current;
      }
    });
  }, [adapterId, attachPid]);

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
        ? existing.filter((entry) => entry.line !== line).map((entry) => breakpointInput(entry))
        : [...existing.map((entry) => breakpointInput(entry)), { line, enabled: true }];
      announceDap(
        already ? `Breakpoint removed at line ${line}` : `Breakpoint set at line ${line}`,
      );
      void setFileBreakpoints(path, next);
    },
    [setFileBreakpoints],
  );

  /**
   * Run to the source pane's selected line: the engine installs a temporary breakpoint, continues
   * and removes it at the next stop. An adapter refusal is the engine's typed error, shown verbatim —
   * the dock never fabricates a stop.
   */
  const runToCursor = useCallback(
    (line: number) => {
      if (sessionId === null || current === null) {
        setActionError("Run to cursor needs a paused debug session.");
        return;
      }
      if (sourceView.source?.kind !== "file") {
        setActionError("Run to cursor needs a workspace file in the source pane.");
        return;
      }
      const source = sourceView.source;
      void run(async () => {
        const response = await client.dapRunToCursor(sessionId, {
          path: source.path,
          line,
          generation: current.stop_generation,
        });
        setRunToCursorNotice(
          `Run to cursor: continuing to ${response.path}:${response.line}${
            response.verified_line !== null && response.verified_line !== response.line
              ? ` (the adapter verified line ${response.verified_line})`
              : ""
          }; the temporary breakpoint is removed at the next stop.`,
        );
      });
    },
    [client, current, run, sessionId, sourceView.source],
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
   * Edit one breakpoint's condition/hit count/log message. The engine replaces a source's whole set,
   * so the whole file's rows are re-sent with the one field changed.
   */
  const editBreakpointOption = useCallback(
    (row: DapBreakpointView, field: BreakpointEditField, value: string) => {
      const sameFile = breakpointsRef.current.filter((entry) => entry.path === row.path);
      void setFileBreakpoints(
        row.path,
        breakpointInputsWithField(sameFile, row.line, field, value),
      );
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

  /** Apply one filter set/condition set: live through the route, otherwise persist the config. */
  const applyExceptionFilters = useCallback(
    (next: ReadonlySet<string>, conditions: ReadonlyMap<string, string>) => {
      setExceptionFilters(new Set(next));
      setExceptionConditions(new Map(conditions));
      if (sessionId === null) {
        void run(async () => {
          await persistDebugConfig(next, conditions);
          setNotice("Exception filters saved for this workspace.");
        });
        return;
      }
      void run(async () => {
        const payload = exceptionFilterPayload(next, conditions);
        const response = await client.dapExceptionBreakpoints(sessionId, payload);
        setExceptionFilters(new Set(response.filters));
        setExceptionConditions(filterConditions(response.filter_options));
        setNotice(
          `Exception filters: ${response.filters.length === 0 ? "none" : response.filters.join(", ")}`,
        );
      });
    },
    [client, persistDebugConfig, run, sessionId],
  );

  /**
   * Toggle one exception filter. A live session applies it immediately (the adapter must advertise
   * it); with no session the choice is persisted in the workspace's `debug.json`.
   */
  const toggleExceptionFilter = useCallback(
    (id: string) => {
      const next = new Set(exceptionFilters);
      if (next.has(id)) {
        next.delete(id);
      } else {
        next.add(id);
      }
      applyExceptionFilters(next, exceptionConditions);
    },
    [applyExceptionFilters, exceptionConditions, exceptionFilters],
  );

  /** Commit one filter's condition (Enter or blur). An empty value removes the condition. */
  const editExceptionCondition = useCallback(
    (id: string, value: string) => {
      const conditions = new Map(exceptionConditions);
      const trimmed = value.trim();
      if (trimmed === "") {
        conditions.delete(id);
      } else {
        conditions.set(id, trimmed);
      }
      applyExceptionFilters(exceptionFilters, conditions);
    },
    [applyExceptionFilters, exceptionConditions, exceptionFilters],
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
        if (first.request === "attach") {
          setAttachJson(JSON.stringify(first.config, null, 2));
          setAttachPid(attachPidValue(first.config));
          setMode("attach");
        }
      }
      config.reload();
    });
  }, [client, config, run, workspace]);

  /**
   * Start every member of one stored compound. The engine answers one result per referenced
   * configuration; the report lists each (a session id or the typed refusal) and the first started
   * session becomes the panel's active session. Nothing is claimed about a member that refused.
   */
  const startCompound = useCallback(
    (row: CompoundRow) => {
      if (workspace === null) {
        setActionError("No workspace is open. Open a folder first.");
        return;
      }
      const reason = compoundStartReason(row, true);
      if (reason !== null) {
        setActionError(reason);
        return;
      }
      setCompoundBusy(row.name);
      setCompoundResult(null);
      void run(async () => {
        const filterPayload = exceptionFilterPayload(exceptionFilters, exceptionConditions);
        try {
          const result = await client.dapCompoundStart({
            workspace,
            name: row.name,
            breakpoints: breakpointsByFile(breakpoints).map((group) => ({
              path: group.path,
              breakpoints: group.rows.map((entry) => breakpointInput(entry)),
            })),
            watches,
            exception_filters: filterPayload.filters,
            exception_filter_options: filterPayload.filter_options,
            function_breakpoints: functionBreakpoints.map((entry) =>
              functionBreakpointInput(entry),
            ) as DapFunctionBreakpointInput[],
          });
          setCompoundResult(result);
          setNotice(compoundResultSummary(result));
          const first = result.results.find((entry) => entry.session !== undefined);
          if (first?.session !== undefined) {
            setSessionId(first.session);
          }
          sessions.reload();
        } finally {
          setCompoundBusy(null);
        }
      });
    },
    [
      breakpoints,
      client,
      exceptionConditions,
      exceptionFilters,
      functionBreakpoints,
      run,
      sessions,
      watches,
      workspace,
    ],
  );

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
            return;
          }
          if (
            (document.activeElement as HTMLElement | null)?.classList.contains("cd-dap-source") &&
            sourceFilePath !== null &&
            sourceCursorLine !== null
          ) {
            event.preventDefault();
            toggleBreakpoint(sourceFilePath, sourceCursorLine);
          }
          return;
        case "F10":
          event.preventDefault();
          if (event.ctrlKey || event.metaKey) {
            // Ctrl+F10 = run to the source pane's current line (the engine's temporary breakpoint).
            if (sourceFilePath !== null && sourceCursorLine !== null) {
              runToCursor(sourceCursorLine);
            }
          } else {
            void step("next");
          }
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
            return;
          }
          // F2 on the source pane focuses the selected breakpoint's condition field (the inline
          // editor is the pane's own AT path; the gutter itself is aria-hidden).
          if (active?.classList.contains("cd-dap-source") && sourceFilePath !== null) {
            const editor = sourceRef.current?.querySelector<HTMLFormElement>(
              "[data-dap-source-editor]",
            );
            if (editor !== null && editor !== undefined) {
              event.preventDefault();
              editor.querySelector<HTMLInputElement>("input")?.focus();
            }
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
  }, [
    current?.state,
    editingVariable,
    props,
    runToCursor,
    sessionId,
    sourceCursorLine,
    sourceFilePath,
    start,
    step,
    toggleBreakpoint,
  ]);

  // ── render ─────────────────────────────────────────────────────────────────────────────
  const adapterOptions = adapters.data?.adapters ?? [];
  const compoundList = useMemo(() => compoundRows(config.data), [config.data]);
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
  const sourceText = sourceView.phase === "ready" ? sourceLines(sourceView.content) : [];
  const sourceLine =
    sourceView.source === null ? 1 : clampSourceLine(sourceView.source.line, sourceText.length);
  const sourcePath =
    sourceView.source?.kind === "file" || sourceView.source?.kind === "absolute"
      ? sourceView.source.path
      : null;
  const selectedProcess = processes.find((row) => row.pid === attachPid) ?? null;
  // ── gaps-dap-source: the selected source line, its breakpoint and the pane's console notes ───
  const sourceFileBreakpoints =
    sourceFilePath === null
      ? []
      : breakpoints.filter((breakpoint) => breakpoint.path === sourceFilePath);
  const cursorLine =
    sourceCursorLine === null
      ? sourceLine
      : clampSourceLine(sourceCursorLine, Math.max(sourceText.length, 1));
  const cursorBreakpoint =
    sourceFileBreakpoints.find((breakpoint) => breakpoint.line === cursorLine) ?? null;
  const runToCursorBlocked = runToCursorReason(
    current,
    sourceView.source?.kind ?? null,
    cursorLine,
  );
  const logEditable = logPointEditable(current);
  const logReason = logPointReason(current);
  const shellConsole: ConsoleEntry[] = useMemo(
    () =>
      sessionId === null
        ? []
        : shell.dapConsole
            .filter((line) => line.session === sessionId)
            .map((line) => ({
              id: `shell:${line.id}`,
              kind: "output" as const,
              category: line.category,
              text: line.text,
            })),
    [sessionId, shell.dapConsole],
  );
  const consoleRows = [...shellConsole, ...consoleEntries];

  /** Move the source pane's selected line and keep it visible (the F9/Ctrl+F10 target). */
  const moveSourceCursor = (next: number): void => {
    const clamped = clampSourceLine(next, Math.max(sourceText.length, 1));
    setSourceCursorLine(clamped);
    requestAnimationFrame(() => {
      sourceRef.current
        ?.querySelector(`[data-dap-source-line="${clamped}"]`)
        ?.scrollIntoView({ block: "nearest" });
    });
  };
  const processCount = processTruncated
    ? `${processes.length} of ${processTotal} processes`
    : `${processTotal} process${processTotal === 1 ? "" : "es"}`;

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
            .join(" · ")}{" "}
          Install a digest-pinned adapter in Settings → Adapters, or use the manual instruction.
        </p>
      ) : null}
      {selectedAdapter !== undefined && !selectedAdapter.available ? (
        <p className="cd-dap-notice" role="note">
          {selectedAdapter.label} is not installed: {adapterOption(selectedAdapter).hint}{" "}
          {selectedAdapter.id === "lldb-dap"
            ? "lldb-dap is detection-only (no standalone artifact): `xcode-select --install` (macOS), `winget install LLVM.LLVM` (Windows) or your Linux LLVM package, then reopen the Debug dock."
            : "Settings → Adapters can fetch the pinned artifact."}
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
        <section className="cd-dap-pane cd-dap-session-pane" aria-label="Session configuration">
          <div
            className="cd-dap-tabs"
            role="tablist"
            aria-label="Session mode"
            onKeyDown={(event) => {
              if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) {
                return;
              }
              event.preventDefault();
              const next = mode === "launch" ? "attach" : "launch";
              setMode(next);
              requestAnimationFrame(() => {
                document.getElementById(`cd-dap-tab-${next}`)?.focus();
              });
            }}
          >
            <button
              type="button"
              role="tab"
              id="cd-dap-tab-launch"
              aria-selected={mode === "launch"}
              aria-controls="cd-dap-panel-launch"
              tabIndex={mode === "launch" ? 0 : -1}
              onClick={() => setMode("launch")}
            >
              Launch
            </button>
            <button
              type="button"
              role="tab"
              id="cd-dap-tab-attach"
              aria-selected={mode === "attach"}
              aria-controls="cd-dap-panel-attach"
              tabIndex={mode === "attach" ? 0 : -1}
              onClick={() => setMode("attach")}
            >
              Attach
            </button>
          </div>
          <div
            role="tabpanel"
            id="cd-dap-panel-launch"
            aria-labelledby="cd-dap-tab-launch"
            hidden={mode !== "launch"}
          >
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
                {(importReport.compounds ?? []).length === 0 ? null : (
                  <ul aria-label="Imported compounds">
                    {(importReport.compounds ?? []).map((compound) => (
                      <li key={`${compound.source}:${compound.name}`}>
                        {compound.name} starts {compound.configurations.join(", ")} (
                        {compound.source})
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

            <div
              className="cd-dap-compounds"
              role="group"
              aria-label="Compound launch configurations"
              data-testid="dap-compounds"
            >
              <h3 className="cd-dap-section-title">Compounds</h3>
              <p className="cd-dap-muted">
                A compound starts each configuration it names as its own independent debug session;
                a member that fails is reported with its typed reason, never as a session.
              </p>
              {compoundList.length === 0 ? (
                <p className="cd-dap-muted" data-testid="dap-compounds-empty">
                  No compounds are stored. Import a launch.json that declares <code>compounds</code>
                  .
                </p>
              ) : (
                <ul
                  className="cd-dap-compound-list"
                  aria-label="Stored compounds"
                  data-testid="dap-compound-list"
                >
                  {compoundList.map((row) => {
                    const reason = compoundStartReason(row, workspace !== null);
                    const reasonId = `cd-dap-compound-reason-${row.name.replace(/\s+/g, "-")}`;
                    return (
                      <li key={row.name} className="cd-dap-compound-row">
                        <span className="cd-dap-compound-label">{row.label}</span>
                        <span className="cd-dap-muted">
                          {row.configurations.length === 0
                            ? "no configurations"
                            : row.configurations.join(", ")}
                        </span>
                        <button
                          type="button"
                          disabled={
                            busy || compoundBusy !== null || reason !== null || workspace === null
                          }
                          aria-describedby={reason === null ? undefined : reasonId}
                          title={reason ?? `Start ${row.name} as independent sessions`}
                          onClick={() => startCompound(row)}
                        >
                          {compoundBusy === row.name ? "Starting…" : "Start compound"}
                        </button>
                        {reason === null ? null : (
                          <span className="cd-dap-muted" id={reasonId}>
                            {reason}
                          </span>
                        )}
                      </li>
                    );
                  })}
                </ul>
              )}
              {compoundResult === null ? null : (
                <div
                  className="cd-dap-compound-report"
                  role="group"
                  aria-label="Compound start report"
                  data-testid="dap-compound-report"
                >
                  <p role="status">{compoundResultSummary(compoundResult)}</p>
                  <ul aria-label="Compound start results">
                    {compoundResult.results.map((result) => (
                      <li key={result.configuration}>{compoundResultLine(result)}</li>
                    ))}
                  </ul>
                </div>
              )}
            </div>
          </div>
          <div
            role="tabpanel"
            id="cd-dap-panel-attach"
            aria-labelledby="cd-dap-tab-attach"
            hidden={mode !== "attach"}
          >
            <textarea
              aria-label="Attach configuration JSON"
              className="cd-dap-json"
              spellCheck={false}
              value={attachJson}
              onChange={(event) => setAttachJson(event.target.value)}
            />
            <p className="cd-dap-muted">
              The adapter's own argv fields pass through; the selected process adds{" "}
              <code>{attachPidKey(adapterId)}</code> for {adapterId}. Attaching never elevates.
            </p>
            <form
              className="cd-dap-process-filter"
              onSubmit={(event) => {
                event.preventDefault();
                refreshProcesses(processFilter);
              }}
            >
              <input
                aria-label="Filter processes by name or pid"
                placeholder="filter by name or pid"
                value={processFilter}
                onChange={(event) => setProcessFilter(event.target.value)}
              />
              <button type="submit" disabled={busy || processLoading || workspace === null}>
                {processLoading ? "Loading…" : "Refresh processes"}
              </button>
            </form>
            {processError !== null ? (
              <p className="cd-dap-error" role="alert">
                {processError}
              </p>
            ) : null}
            {processes.length === 0 && !processLoading && processError === null ? (
              <p className="cd-dap-muted">
                No matching processes. Refresh, or clear the filter; protected processes are not
                listed.
              </p>
            ) : null}
            {processes.length > 0 ? (
              <table className="cd-dap-processes-table" aria-label="Attachable processes">
                <thead>
                  <tr>
                    <th scope="col">Name</th>
                    <th scope="col">PID</th>
                    <th scope="col">Architecture</th>
                    <th scope="col">Select</th>
                  </tr>
                </thead>
                <tbody>
                  {processes.map((row) => (
                    <tr key={row.pid}>
                      <td>{row.name}</td>
                      <td>{row.pid}</td>
                      <td>{row.arch ?? "unknown"}</td>
                      <td>
                        <input
                          type="radio"
                          name="cd-dap-attach-process"
                          aria-label={`Select process ${row.name} (pid ${row.pid})`}
                          checked={attachPid === row.pid}
                          onChange={() => selectProcess(row)}
                        />
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            ) : null}
            {processNote !== null ? <p className="cd-dap-muted">{processNote}</p> : null}
            {processes.length > 0 || processLoading ? (
              <p className="cd-dap-muted" role="status">
                {processLoading ? "Loading processes…" : processCount}
              </p>
            ) : null}
            <p role="status" className="cd-dap-selected-process">
              {selectedProcess === null
                ? "No process selected."
                : `Selected: ${processLabel(selectedProcess)}`}
            </p>
            <button
              type="button"
              onClick={() => void attach()}
              disabled={busy || attachPid === null || workspace === null}
              title="Attach the selected adapter to the selected process"
            >
              Attach to selected process
            </button>
          </div>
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
              {frames.map((frame, index) => (
                <li key={frame.id}>
                  <button
                    type="button"
                    id={`cd-dap-frame-${frame.id}`}
                    className="cd-dap-frame"
                    aria-pressed={selectedFrame === frame.id}
                    onClick={() => setSelectedFrame(frame.id)}
                    onKeyDown={(event) => {
                      const delta =
                        event.key === "ArrowDown"
                          ? 1
                          : event.key === "ArrowUp"
                            ? -1
                            : event.key === "Home"
                              ? -index
                              : event.key === "End"
                                ? frames.length - 1 - index
                                : 0;
                      if (delta === 0) {
                        return;
                      }
                      event.preventDefault();
                      const next = frames[Math.min(Math.max(index + delta, 0), frames.length - 1)];
                      if (next !== undefined) {
                        setSelectedFrame(next.id);
                        document.getElementById(`cd-dap-frame-${next.id}`)?.focus();
                      }
                    }}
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

        <section className="cd-dap-pane cd-dap-source-pane" aria-label="Source" tabIndex={0}>
          <h2>Source</h2>
          {sourceView.phase === "idle" ? (
            <p className="cd-dap-muted">Select a paused stack frame to see its source.</p>
          ) : sourceView.phase === "loading" ? (
            <p className="cd-dap-muted" role="status">
              Reading the source…
            </p>
          ) : sourceView.phase === "outside" ? (
            <p className="cd-dap-muted">{sourceView.message}</p>
          ) : sourceView.phase === "error" ? (
            <p className="cd-dap-error" role="alert">
              {sourceView.message}
            </p>
          ) : (
            <>
              <div className="cd-dap-source-head">
                {sourceView.source?.kind === "file" && workspace !== null ? (
                  <button
                    type="button"
                    className="cd-dap-source-path"
                    aria-label={`Open ${sourceView.source.path} in the editor`}
                    onClick={() => {
                      if (sourceView.source?.kind !== "file" || workspace === null) {
                        return;
                      }
                      const source = sourceView.source;
                      void controller.openFileAt(
                        workspace,
                        source.path,
                        source.line,
                        source.column,
                      );
                    }}
                  >
                    {sourceView.source.path}
                  </button>
                ) : (
                  <code>{sourcePath ?? "adapter-provided source"}</code>
                )}
                <span className="cd-dap-muted">
                  line {cursorLine} selected of {sourceText.length}
                </span>
              </div>
              {sourceView.message !== null ? (
                <p className="cd-dap-muted">{sourceView.message}</p>
              ) : null}
              {sourceFilePath !== null ? (
                <div
                  className="cd-dap-source-actions"
                  role="group"
                  aria-label="Source line actions"
                >
                  <button
                    type="button"
                    aria-label={`${cursorBreakpoint === null ? "Set" : "Remove"} breakpoint at line ${cursorLine}`}
                    onClick={() => toggleBreakpoint(sourceFilePath, cursorLine)}
                  >
                    {cursorBreakpoint === null ? "Set breakpoint" : "Remove breakpoint"}
                  </button>
                  <button
                    type="button"
                    aria-label={`Run to cursor at line ${cursorLine}`}
                    disabled={runToCursorBlocked !== null || busy}
                    title={runToCursorBlocked ?? "Run to the selected line (Ctrl+F10)"}
                    onClick={() => runToCursor(cursorLine)}
                  >
                    Run to cursor
                  </button>
                </div>
              ) : null}
              {inlineValuesNote !== null ? (
                <p className="cd-dap-muted" role="note">
                  {inlineValuesNote}
                </p>
              ) : null}
              {runToCursorNotice !== null ? (
                <p className="cd-dap-notice" role="status">
                  {runToCursorNotice}
                </p>
              ) : null}
              <div
                ref={sourceRef}
                className="cd-dap-source"
                tabIndex={0}
                aria-label={`Source${sourcePath === null ? "" : ` of ${sourcePath}`}`}
                onKeyDown={(event) => {
                  const box = event.currentTarget;
                  const jump = event.shiftKey ? 10 : 1;
                  switch (event.key) {
                    case "ArrowDown":
                      event.preventDefault();
                      moveSourceCursor(cursorLine + jump);
                      return;
                    case "ArrowUp":
                      event.preventDefault();
                      moveSourceCursor(cursorLine - jump);
                      return;
                    case "PageDown":
                      event.preventDefault();
                      box.scrollBy({ top: box.clientHeight });
                      return;
                    case "PageUp":
                      event.preventDefault();
                      box.scrollBy({ top: -box.clientHeight });
                      return;
                    case "Home":
                      event.preventDefault();
                      moveSourceCursor(1);
                      box.scrollTop = 0;
                      return;
                    case "End":
                      event.preventDefault();
                      moveSourceCursor(sourceText.length);
                      box.scrollTop = box.scrollHeight;
                      return;
                    case "Enter":
                      if (sourceView.source?.kind === "file" && workspace !== null) {
                        event.preventDefault();
                        const source = sourceView.source;
                        void controller.openFileAt(
                          workspace,
                          source.path,
                          cursorLine,
                          source.column,
                        );
                      }
                      return;
                    default:
                      return;
                  }
                }}
              >
                {sourceText.map((text, index) => {
                  const number = index + 1;
                  const isStopped = number === sourceLine;
                  const isCursor = number === cursorLine;
                  const breakpoint =
                    sourceFileBreakpoints.find((row) => row.line === number) ?? null;
                  const presentation = breakpoint === null ? null : breakpointState(breakpoint);
                  const values = inlineValuesAtLine(inlineValues, number);
                  return (
                    <Fragment key={number}>
                      <div
                        className={`cd-dap-source-line${isStopped ? " cd-dap-source-line-current" : ""}${
                          isCursor ? " cd-dap-source-line-cursor" : ""
                        }`}
                        data-dap-source-line={number}
                        data-dap-source-cursor={isCursor ? "true" : undefined}
                        aria-current={isStopped ? "true" : undefined}
                        onClick={() => setSourceCursorLine(number)}
                      >
                        {sourceFilePath !== null ? (
                          <button
                            type="button"
                            className={`cd-dap-source-bp${
                              presentation === null ? "" : ` cd-dap-source-bp-${presentation.tone}`
                            }`}
                            aria-pressed={breakpoint !== null}
                            aria-label={`${breakpoint === null ? "Set" : "Remove"} breakpoint at line ${number}${
                              presentation === null ? "" : ` (${presentation.label})`
                            }`}
                            onClick={(event) => {
                              event.stopPropagation();
                              setSourceCursorLine(number);
                              toggleBreakpoint(sourceFilePath, number);
                            }}
                          >
                            {breakpoint === null ? "○" : "●"}
                          </button>
                        ) : (
                          <span className="cd-dap-source-bp" aria-hidden="true" />
                        )}
                        <span className="cd-dap-source-number" aria-hidden="true">
                          {number}
                        </span>
                        <span className="cd-dap-source-text">{text.length === 0 ? " " : text}</span>
                        {values.map((value) => (
                          <span
                            key={`${value.line}:${value.name ?? value.text}`}
                            className="cd-dap-inline-value"
                          >
                            {inlineValueLabel(value)}
                          </span>
                        ))}
                        {breakpoint !== null && presentation !== null ? (
                          <span className="cd-dap-source-state">{presentation.label}</span>
                        ) : null}
                      </div>
                      {isCursor && breakpoint !== null && sourceFilePath !== null ? (
                        <form
                          key={`editor-${number}`}
                          data-dap-source-editor="true"
                          className="cd-dap-source-editor"
                          aria-label={`Edit breakpoint at line ${number}`}
                          onSubmit={(event) => event.preventDefault()}
                        >
                          <label>
                            <span className="cd-dap-option-label">Condition</span>
                            <input
                              key={`${number}:condition:${breakpoint.condition ?? ""}`}
                              aria-label={`Condition for ${sourceFilePath}:${number}`}
                              defaultValue={breakpoint.condition ?? ""}
                              placeholder="always"
                              spellCheck={false}
                              onBlur={(event) =>
                                editBreakpointOption(breakpoint, "condition", event.target.value)
                              }
                              onKeyDown={(event) => {
                                if (event.key === "Enter") {
                                  event.preventDefault();
                                  editBreakpointOption(
                                    breakpoint,
                                    "condition",
                                    event.currentTarget.value,
                                  );
                                  event.currentTarget.blur();
                                }
                              }}
                            />
                          </label>
                          <label>
                            <span className="cd-dap-option-label">Hit count</span>
                            <input
                              key={`${number}:hit:${breakpoint.hit_condition ?? ""}`}
                              aria-label={`Hit count for ${sourceFilePath}:${number}`}
                              defaultValue={breakpoint.hit_condition ?? ""}
                              placeholder="every hit"
                              spellCheck={false}
                              onBlur={(event) =>
                                editBreakpointOption(
                                  breakpoint,
                                  "hit_condition",
                                  event.target.value,
                                )
                              }
                              onKeyDown={(event) => {
                                if (event.key === "Enter") {
                                  event.preventDefault();
                                  editBreakpointOption(
                                    breakpoint,
                                    "hit_condition",
                                    event.currentTarget.value,
                                  );
                                  event.currentTarget.blur();
                                }
                              }}
                            />
                          </label>
                          <label>
                            <span className="cd-dap-option-label">Log message</span>
                            <input
                              key={`${number}:log:${breakpoint.log_message ?? ""}`}
                              aria-label={`Log message for ${sourceFilePath}:${number}`}
                              defaultValue={breakpoint.log_message ?? ""}
                              placeholder="log point message"
                              spellCheck={false}
                              disabled={!logEditable}
                              title={logReason ?? undefined}
                              onBlur={(event) =>
                                editBreakpointOption(breakpoint, "log_message", event.target.value)
                              }
                              onKeyDown={(event) => {
                                if (event.key === "Enter") {
                                  event.preventDefault();
                                  editBreakpointOption(
                                    breakpoint,
                                    "log_message",
                                    event.currentTarget.value,
                                  );
                                  event.currentTarget.blur();
                                }
                              }}
                            />
                          </label>
                          <button type="submit">Apply</button>
                          <button
                            type="button"
                            aria-label={`Remove breakpoint at ${sourceFilePath}:${number}`}
                            onClick={() => toggleBreakpoint(sourceFilePath, number)}
                          >
                            Remove
                          </button>
                        </form>
                      ) : null}
                    </Fragment>
                  );
                })}
              </div>
              <p className="cd-dap-sr" aria-live="polite">
                {sourcePath ?? "adapter-provided source"}, line {cursorLine} selected
                {cursorBreakpoint === null ? "" : `, ${breakpointState(cursorBreakpoint).label}`}
              </p>
            </>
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
                  <div key={filter.id} className="cd-dap-filter-row">
                    <label>
                      <input
                        type="checkbox"
                        checked={filter.enabled}
                        disabled={busy}
                        onChange={() => toggleExceptionFilter(filter.id)}
                      />
                      <span>{filter.label}</span>
                    </label>
                    {filter.enabled &&
                    (current === null || current.capabilities.exception_filter_options) ? (
                      <label className="cd-dap-filter-condition">
                        <span className="cd-dap-option-label">Condition</span>
                        <input
                          key={`${filter.id}:${exceptionConditions.get(filter.id) ?? ""}`}
                          aria-label={`Condition for ${filter.label}`}
                          defaultValue={exceptionConditions.get(filter.id) ?? ""}
                          placeholder="no condition"
                          spellCheck={false}
                          onBlur={(event) => editExceptionCondition(filter.id, event.target.value)}
                          onKeyDown={(event) => {
                            if (event.key === "Enter") {
                              event.preventDefault();
                              editExceptionCondition(filter.id, event.currentTarget.value);
                              event.currentTarget.blur();
                            }
                          }}
                        />
                      </label>
                    ) : null}
                  </div>
                ))}
              </fieldset>
              <p className="cd-dap-muted">
                {current === null
                  ? "Applied to the next debug session; conditions are sent only when the adapter advertises filter options."
                  : current.capabilities.exception_filter_options
                    ? "Applied immediately; filter conditions are sent with the enabled set."
                    : "Applied immediately. The adapter does not advertise filter conditions."}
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
                          <label>
                            <span className="cd-dap-option-label">Log message</span>
                            <input
                              key={`${row.path}:${row.line}:log:${row.log_message ?? ""}`}
                              aria-label={`Log message for ${row.path}:${row.line}`}
                              defaultValue={row.log_message ?? ""}
                              placeholder="log point message"
                              spellCheck={false}
                              disabled={!logEditable}
                              title={logReason ?? undefined}
                              onBlur={(event) =>
                                editBreakpointOption(row, "log_message", event.target.value)
                              }
                              onKeyDown={(event) => {
                                if (event.key === "Enter") {
                                  event.preventDefault();
                                  editBreakpointOption(
                                    row,
                                    "log_message",
                                    event.currentTarget.value,
                                  );
                                  event.currentTarget.blur();
                                }
                              }}
                            />
                          </label>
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
                                  .map((entry) => breakpointInput(entry)),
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
          <button
            type="button"
            onClick={() => {
              setConsoleEntries([]);
              dispatch({ type: "dap/output-clear" });
            }}
          >
            Clear
          </button>
        </div>
        <div className="cd-dap-transcript" role="log" aria-live="polite" aria-label="Debug output">
          {consoleRows.length === 0 ? (
            <p className="cd-dap-muted">Console output appears here.</p>
          ) : (
            consoleRows.map((entry) => (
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
