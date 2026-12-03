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
import type { DapConfigResponse } from "../../lib/api/generated/DapConfigResponse";
import type { DapFrameView } from "../../lib/api/generated/DapFrameView";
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
  flattenVariables,
  frameLabel,
  historyEntry,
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
  const generationRef = useRef<number>(0);
  const consoleId = useRef(0);

  // ── configuration/breakpoints/watches mirror (the engine is truth) ──────────────────────────
  useEffect(() => {
    const loaded = config.data;
    if (loaded === null || loaded === undefined) {
      return;
    }
    setBreakpoints(loaded.breakpoints);
    setWatches(loaded.watches);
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
            enabled: row.enabled,
          })),
        })),
        watches,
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
  }, [adapterId, breakpoints, client, configJson, configName, run, sessions, watches, workspace]);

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
        if (sessionId === null) {
          // No session yet: the table is the persisted set; it is sent during the next session.
          setBreakpoints((previous) => {
            const others = previous.filter((entry) => entry.path !== path);
            return [
              ...others,
              ...absolute.map((input) => ({
                path,
                line: input.line,
                ...(input.condition === null || input.condition === undefined
                  ? {}
                  : { condition: input.condition }),
                ...(input.hit_condition === null || input.hit_condition === undefined
                  ? {}
                  : { hit_condition: input.hit_condition }),
                ...(input.log_message === null || input.log_message === undefined
                  ? {}
                  : { log_message: input.log_message }),
                enabled: input.enabled,
                verified: false,
                stale: false,
              })),
            ];
          });
          return;
        }
        const response = await client.dapBreakpoints(sessionId, {
          path,
          breakpoints: absolute,
        });
        setBreakpoints((previous) => {
          const others = previous.filter((entry) => entry.path !== path);
          return [...others, ...response.breakpoints];
        });
      }),
    [client, run, sessionId],
  );

  const toggleBreakpoint = useCallback(
    (path: string, line: number) => {
      const existing = breakpoints.filter((entry) => entry.path === path);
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
        case "Escape":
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
  }, [current?.state, props, sessionId, start, step]);

  // ── render ─────────────────────────────────────────────────────────────────────────────
  const adapterOptions = adapters.data?.adapters ?? [];
  const state = sessionState(current?.state ?? (sessionId === null ? "created" : "created"));
  const variableRows = flattenVariables(scopes, pages, expanded, current?.stop_generation ?? 0);
  const groupedBreakpoints = breakpointsByFile(breakpoints);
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
                      <tr key={`${row.path}:${row.line}`}>
                        <td>{row.path}</td>
                        <td>{row.line}</td>
                        <td>{presentation.label}</td>
                        <td className="cd-dap-options">
                          {row.condition !== null && row.condition !== undefined
                            ? `if ${row.condition}`
                            : ""}
                          {row.hit_condition !== null && row.hit_condition !== undefined
                            ? ` hits ${row.hit_condition}`
                            : ""}
                          {row.log_message !== null && row.log_message !== undefined
                            ? ` log ${row.log_message}`
                            : ""}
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
