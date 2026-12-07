/**
 * The editor surface: CodeMirror 6 mounted eagerly inside the existing tab panel (step-7 hand-off
 * item 1), plus the product chrome around it — status note, external-change banner, conflict dialog,
 * merge panel and the read-only large-file viewer.
 *
 * Mount policy:
 *  - one `EditorView` per open tab, kept in a module-level map so switching tabs preserves selection
 *    and undo history (the tab panel unmounts, the view does not);
 *  - a tab close disposes the view through the controller (`document_close` releases the engine
 *    session too);
 *  - no `React.lazy` on the editor: the chunk is loaded by the initial route's dynamic import of
 *    this component, but once a file is open the mount is synchronous (step-7 hand-off item 1).
 *
 * Product rules do not live here: the controller owns save/conflict/reload, `document.ts` owns the
 * state machine, and this component renders state and calls the controller.
 */
import { EditorView } from "@codemirror/view";
import { useCallback, useEffect, useMemo, useRef, useState, type JSX } from "react";

import {
  createEditorState,
  reconfigureLanguage,
  setMinimap,
  type EditorSelection,
  type EditorTier,
} from "../lib/editor/extensions";
import {
  applyCodeLenses,
  applyDiagnostics,
  applyInlayHints,
  applySemanticTokens,
  forgetInlayHints,
  offsetAt,
  rememberInlayHints,
  setSignatureTriggers,
  signatureTriggersFor,
  type LspEditorProviders,
} from "./editor/lspExtensions";
import { registerDapView, setFocusedDapView, unregisterDapView } from "../lib/editor/dapGutter";
import { EDITOR_CSP_NONCE } from "../lib/editor/csp";
import { minimapPlugin } from "../lib/editor/minimap";
import { displayText, dominantLineSeparator, protocolText } from "../lib/editor/primary";
import { loadLanguageFor, staticLanguageFor } from "../lib/editor/languages";
import {
  applyMergeChoices,
  canSave,
  conflictActions,
  conflictTitle,
  documentStatusNote,
  mergeRegionLabel,
  type DocumentState,
} from "../lib/model/document";
import type { Tab } from "../lib/model/tabs";
import {
  clientLensCommand,
  codeLensAction,
  codeLensRows,
  completionEntries,
  debugLensOutcome,
  debugLensOutcomeSettled,
  debugLensPreview,
  effectiveSignatureTriggers,
  hoverText,
  inlayHintRows,
  lintRows,
  mergeDiagnosticSets,
  pullDiagnosticRows,
  runnableIsUpdateTest,
  runnableJobId,
  runnablePreview,
  runnableResultArgv,
  semanticTokenRows,
  signatureHelpView,
  signatureTriggersFrom,
  updateTestLensPreview,
  type CodeLensRow,
  type DebugLensOutcome,
  type LocationEntry,
} from "../lib/lsp/model";

import { useCommandClient, useShellController, useShellDispatch, useShellState } from "./useShell";
import {
  capSelection,
  buildQuickAskPrompt,
  queueQuickAsk,
  selectionSha256,
  type QuickAskAction,
} from "../lib/agent/quickAsk";
import { SelectionToolbar } from "./editor/SelectionToolbar";
import { EditorLspBar, workspaceRelative } from "./editor/EditorLspBar";
import { EmptyEditor } from "./EmptyEditor";

/** The LSP language id for a path (the engine's index language vocabulary). */
function languageForLsp(path: string): string | null {
  const extension = path.slice(path.lastIndexOf(".") + 1).toLowerCase();
  const known: Record<string, string> = {
    rs: "rust",
    ts: "typescript",
    tsx: "typescriptreact",
    js: "javascript",
    jsx: "javascriptreact",
    py: "python",
    go: "go",
    c: "c",
    h: "c",
    cpp: "cpp",
    cc: "cpp",
    hpp: "cpp",
    java: "java",
    cs: "csharp",
    rb: "ruby",
    php: "php",
    css: "css",
    scss: "scss",
    html: "html",
    json: "json",
    md: "markdown",
    toml: "toml",
    yaml: "yaml",
    yml: "yaml",
    sh: "shellscript",
    ps1: "powershell",
  };
  return known[extension] ?? null;
}

/** The document key the LSP hint/trigger caches use (workspace + path). */
function lspDocumentKey(workspace: string, path: string): string {
  return `${workspace}:${path}`;
}

/** The live views, keyed by tab id, so a tab switch keeps undo history and selection. */
const views = new Map<string, EditorView>();

/** The last pull-diagnostics `resultId` per document (schema revision 23). */
const pullResultIds = new Map<string, string>();

/** When the editor chunk finished loading (for the perf evidence; harmless otherwise). */
const moduleLoadedAt = typeof performance === "undefined" ? 0 : performance.now();

/** The editor timing sink the Playwright perf harness reads (set only when the perf probe is on). */
interface EditorTiming {
  tabId: string;
  chunkReadyAt: number;
  mountRequestedAt: number;
  stateMs: number;
  viewMs: number;
  firstPaintAt: number;
}

declare global {
  interface Window {
    __CODEDON_EDITOR_TIMING__?: EditorTiming[];
  }
}

/** Record one mount's timings when the perf harness is watching. */
function recordTiming(sample: EditorTiming): void {
  if (typeof window === "undefined" || window.__CODEDON_PERF__ === undefined) {
    return;
  }
  (window.__CODEDON_EDITOR_TIMING__ ??= []).push(sample);
}

/** The display separator each live view was created with (needed for the normalized save text). */
const tabSeparators = new Map<string, string | null>();

/** Build the configured state for one document. */
function stateFor(
  document: DocumentState,
  path: string,
  separator: string | null,
  hooks: {
    onText: (text: string) => void;
    onSave: () => void;
    onSelection?: (selection: EditorSelection) => void;
  },
  minimap: boolean,
  lsp?: LspEditorProviders,
  onCodeLens?: (row: CodeLensRow) => void,
) {
  const tier = (document.meta?.tier ?? "t1") as EditorTier;
  const readOnly = document.meta?.writable !== true || tier === "t3";
  const staticLanguage = readOnly || tier !== "t1" ? null : staticLanguageFor(path);
  return createEditorState({
    path,
    // CM6's `lineSeparator` is exclusive: the document must use the configured separator or it
    // becomes one long line. The wire text is normalized, so convert to the file's dominant
    // terminator for display (and back with `protocolText` before it is saved/merged).
    text: displayText(document.text, separator),
    lineSeparator: separator,
    readOnly,
    tier,
    minimap,
    cspNonce: EDITOR_CSP_NONCE,
    ariaLabel: `${path}${document.dirty ? " (modified)" : ""}`,
    describedBy: "cd-editor-status-note",
    language: staticLanguage,
    onTextChanged: (text) => hooks.onText(protocolText(text, separator)),
    onSelection: (position) => hooks.onSelection?.(position),
    onSave: hooks.onSave,
    ...(lsp === undefined || readOnly || tier !== "t1" ? {} : { lsp }),
    ...(onCodeLens === undefined || readOnly || tier !== "t1" ? {} : { onCodeLens }),
    ...(lsp === undefined || readOnly || tier !== "t1"
      ? {}
      : { signatureTriggers: (): readonly string[] | null => signatureTriggersFor(path) }),
  });
}

export function Editor({ tab }: { tab: Tab | null }): JSX.Element {
  const state = useShellState();
  const controller = useShellController();
  const dispatch = useShellDispatch();
  const client = useCommandClient();
  const hostRef = useRef<HTMLDivElement | null>(null);
  const document = tab === null ? undefined : state.documents[tab.id];
  // The `editor.minimap` setting (default on). The ref is read by the mount path so a settings
  // change never rebuilds the view; the effect below reconfigures the minimap compartment live.
  const minimapEnabled = state.settings?.effective.editor.minimap ?? true;
  const minimapRef = useRef(minimapEnabled);
  minimapRef.current = minimapEnabled;
  const documentTier = document?.meta?.tier ?? "t1";
  const [mergeChoices, setMergeChoices] = useState<Map<number, "ours" | "theirs">>(new Map());
  const [selection, setSelection] = useState<EditorSelection | null>(null);
  const [selectionBusy, setSelectionBusy] = useState(false);
  const lspVersion = useRef(1);
  const lspText = useRef(document?.text ?? "");
  const lspTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const lspOpened = useRef<string | null>(null);
  const runCodeLensRef = useRef<(row: CodeLensRow) => void>(() => undefined);
  const [lensPrompt, setLensPrompt] = useState<{
    row: CodeLensRow;
    action: "run" | "debug" | "update-test" | "command";
  } | null>(null);
  const [lensPlan, setLensPlan] = useState<{ planId: string; title: string } | null>(null);
  const [lensMessage, setLensMessage] = useState<string | null>(null);
  const [lensBusy, setLensBusy] = useState(false);
  const [lensJob, setLensJob] = useState<{
    id: string;
    label: string;
    phase: string;
    exitCode: number | null;
    argv: string[];
    updateTest: boolean;
  } | null>(null);
  // Schema revision 44: the Debug lens starts a durable build job (`debug_lens`) and the engine's
  // status route carries the eventual DAP session (or its typed refusal). `outcome` is null until
  // the engine maps the settled job; the job's own phase is polled from `/v1/jobs/{id}`.
  const [lensDebug, setLensDebug] = useState<{
    label: string;
    jobId: string;
    buildArgv: string[];
    adapter: string;
    phase: string;
    outcome: DebugLensOutcome | null;
  } | null>(null);
  const [clientCommand, setClientCommand] = useState<{
    title: string;
    locations: LocationEntry[];
  } | null>(null);
  const lensAction = lensPrompt?.action ?? null;
  const lensPreview = lensPrompt === null ? null : runnablePreview(lensPrompt.row);
  const lensDebugPreview = lensPrompt?.action === "debug" ? debugLensPreview(lensPrompt.row) : null;
  const lensUpdatePreview =
    lensPrompt?.action === "update-test" ? updateTestLensPreview(lensPrompt.row) : null;

  /** Run one advertised code-lens command (a mutating one is already confirmed by the caller). */
  const executeCodeLens = useCallback(
    async (
      row: CodeLensRow,
      action: "run" | "update-test" | "command",
      confirmed: boolean,
    ): Promise<void> => {
      if (tab === null || row.commandId === null) {
        return;
      }
      setLensBusy(true);
      setLensMessage(null);
      // Each mutating action has its own engine token: a plain run (and a snapshot update, which
      // rewrites test expectations) is a confirmed job. The Debug action has its own dedicated
      // job-based flow (`startDebugLens`), not this synchronous command path.
      const confirmToken = action === "update-test" ? "update-test" : "run";
      try {
        const response = await client.lspExecuteCommand({
          workspace: tab.workspace,
          command: row.commandId,
          ...(row.arguments.length === 0 ? {} : { arguments: row.arguments }),
          ...(row.mutating && confirmed ? { confirm: confirmToken } : {}),
        });
        if (response.plan !== undefined) {
          // The command's edit is never applied implicitly: it is previewed, then applied by id.
          setLensPlan({ planId: response.plan.plan_id, title: response.plan.title });
        } else {
          const jobId = runnableJobId(response.result);
          if (jobId !== null) {
            // A known safe runnable is a durable engine job; the banner links to the Jobs panel and
            // polls the job's real phase (no client-side optimism).
            const updateTest = runnableIsUpdateTest(response.result);
            setLensJob({
              id: jobId,
              label: row.title,
              phase: "queued",
              exitCode: null,
              argv: runnableResultArgv(response.result) ?? [],
              updateTest,
            });
            setLensMessage(
              updateTest
                ? `Started snapshot update as job ${jobId}.`
                : `Started ${row.title} as job ${jobId}.`,
            );
          } else {
            setLensMessage(`Ran ${response.command}.`);
          }
        }
      } catch (failure) {
        setLensMessage(failure instanceof Error ? failure.message : String(failure));
      } finally {
        setLensBusy(false);
      }
    },
    [client, tab],
  );

  /**
   * Start the Debug lens's build as a durable B3 job and return immediately (`202`).
   *
   * The cargo build is no longer run inside the request: the engine submits `kind:"debug_lens"`
   * and starts the DAP session when the job settles. The banner below polls the job's real phase
   * and the engine's status mapping (session id or typed refusal), and offers Cancel while the
   * build is queued/running.
   */
  const startDebugLens = useCallback(
    async (row: CodeLensRow): Promise<void> => {
      if (tab === null || row.commandId === null) {
        return;
      }
      setLensBusy(true);
      setLensMessage(null);
      try {
        const response = await client.lspDebugLensStart({
          workspace: tab.workspace,
          arguments: row.arguments,
          confirm: "debug",
        });
        setLensDebug({
          label: row.title,
          jobId: response.job.id,
          buildArgv: response.plan.build_argv,
          adapter: response.plan.adapter,
          phase: response.job.phase,
          outcome: null,
        });
        setLensMessage(
          `Started the debug build as job ${response.job.id}; the debug session starts when it settles.`,
        );
      } catch (failure) {
        setLensMessage(failure instanceof Error ? failure.message : String(failure));
      } finally {
        setLensBusy(false);
      }
    },
    [client, tab],
  );

  /** Ask the engine to cancel the running debug build (the shared `/v1/jobs/{id}/cancel` route). */
  const cancelDebugLens = useCallback(async (): Promise<void> => {
    if (lensDebug === null) {
      return;
    }
    try {
      await client.jobCancel(lensDebug.jobId);
      setLensMessage(`Cancelling debug build ${lensDebug.jobId}…`);
    } catch (failure) {
      setLensMessage(failure instanceof Error ? failure.message : String(failure));
    }
  }, [client, lensDebug]);

  const applyLensPlan = useCallback(async (): Promise<void> => {
    if (tab === null || lensPlan === null) {
      return;
    }
    setLensBusy(true);
    setLensMessage(null);
    try {
      const applied = await client.lspEditApply({
        workspace: tab.workspace,
        plan_id: lensPlan.planId,
      });
      setLensMessage(`Applied ${lensPlan.title}: ${applied.applied.length} file(s) written.`);
      setLensPlan(null);
      await controller.refreshWorkspaces();
    } catch (failure) {
      setLensMessage(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setLensBusy(false);
    }
  }, [client, controller, lensPlan, tab]);

  // Follow a code-lens job's real phase (the same `/v1/jobs/{id}` row the Jobs panel shows). The
  // poll stops on the engine's settled phases; a transient failure keeps the last known phase.
  useEffect(() => {
    if (lensJob === null) {
      return;
    }
    const settled =
      lensJob.phase === "succeeded" ||
      lensJob.phase === "failed" ||
      lensJob.phase === "cancelled" ||
      lensJob.phase === "interrupted";
    if (settled) {
      return;
    }
    const handle = setInterval(() => {
      void (async () => {
        try {
          const job = await client.jobGet(lensJob.id);
          setLensJob((current) =>
            current !== null && current.id === job.id
              ? {
                  id: job.id,
                  label: current.label,
                  phase: job.phase,
                  exitCode: job.exit_code ?? null,
                  argv: job.argv,
                  updateTest: current.updateTest,
                }
              : current,
          );
        } catch {
          // The job row can trail the submit; keep the last known phase and retry on the next tick.
        }
      })();
    }, 1000);
    return () => clearInterval(handle);
  }, [client, lensJob]);

  // Follow a started Debug-lens job: its real phase from `/v1/jobs/{id}` and the engine's mapping
  // from `GET /v1/lsp/code_lens/debug/{id}` (the eventual DAP session id or typed refusal). The
  // engine starts the session at most once, so a repeated status poll returns the same id. The
  // poll stops when the outcome is settled (pending is the only non-terminal mapping state).
  useEffect(() => {
    if (lensDebug === null) {
      return;
    }
    if (lensDebug.outcome !== null && debugLensOutcomeSettled(lensDebug.outcome)) {
      return;
    }
    const jobId = lensDebug.jobId;
    let disposed = false;
    let inFlight = false;
    const poll = async (): Promise<void> => {
      if (inFlight) {
        return;
      }
      inFlight = true;
      try {
        const [job, status] = await Promise.all([
          client.jobGet(jobId).catch(() => null),
          client.lspDebugLensStatus(jobId).catch(() => null),
        ]);
        if (disposed) {
          return;
        }
        const outcome = status === null ? null : debugLensOutcome(status);
        setLensDebug((current) => {
          if (current === null || current.jobId !== jobId) {
            return current;
          }
          const phase = job?.phase ?? current.phase;
          // Keep the previous object identity when nothing changed: the effect below depends on
          // this state, and a fresh-but-equal object would restart the poll on every tick.
          const nextOutcome =
            outcome === null
              ? current.outcome
              : current.outcome === null ||
                  current.outcome.state !== outcome.state ||
                  current.outcome.sessionId !== outcome.sessionId ||
                  current.outcome.refusal !== outcome.refusal
                ? outcome
                : current.outcome;
          if (phase === current.phase && nextOutcome === current.outcome) {
            return current;
          }
          return { ...current, phase, outcome: nextOutcome };
        });
      } finally {
        inFlight = false;
      }
    };
    void poll();
    const handle = setInterval(() => void poll(), 1000);
    return () => {
      disposed = true;
      clearInterval(handle);
    };
  }, [client, lensDebug]);

  const runCodeLens = useCallback(
    (row: CodeLensRow): void => {
      if (!row.executable) {
        // Schema revision 26: the closed set of client-side editor commands we know maps to in-app
        // navigation. Anything else keeps the engine's typed refusal as read-only text.
        const mapped = clientLensCommand(row);
        if (mapped === null) {
          setLensMessage(
            `“${row.title}” is read-only: ${row.refused ?? "the server does not advertise the command"}.`,
          );
          return;
        }
        if (mapped.locations.length === 0) {
          setLensMessage(
            `“${row.title}” (${mapped.commandId}) carried no location this app can open.`,
          );
          return;
        }
        const rootPath = state.workspaces.items.find((candidate) => candidate.id === tab?.workspace)
          ?.root?.path;
        const navigable = mapped.locations
          .map((location) => {
            const relative = workspaceRelative(location.path, rootPath);
            return relative === null ? null : { ...location, path: relative };
          })
          .filter((location): location is LocationEntry => location !== null);
        if (navigable.length === 0) {
          setLensMessage(`“${row.title}” points outside the workspace root.`);
          return;
        }
        if (navigable.length === 1) {
          const only = navigable[0];
          if (only !== undefined && tab !== null) {
            void controller.openFileAt(tab.workspace, only.path, only.line, only.column);
          }
          return;
        }
        setClientCommand({ title: row.title, locations: navigable });
        return;
      }
      if (row.mutating) {
        // The engine has already classified this lens; the editor only picks the confirmation tone:
        // debug (builds + starts a DAP session), snapshot update, or the generic mutating command.
        const action = codeLensAction(row);
        setLensPrompt({
          row,
          action:
            action === "debug" ? "debug" : action === "update-test" ? "update-test" : "command",
        });
        return;
      }
      void executeCodeLens(row, "command", false);
    },
    [controller, executeCodeLens, state.workspaces.items, tab],
  );
  runCodeLensRef.current = runCodeLens;

  const lspProviders = useMemo<LspEditorProviders | undefined>(() => {
    if (tab === null) {
      return undefined;
    }
    const request = (
      method: "hover" | "completion" | "signature",
      at: { line: number; character: number },
    ) =>
      client.lspRequest({
        workspace: tab.workspace,
        path: tab.path,
        method,
        position: at,
        version: lspVersion.current,
        text: lspText.current,
      });
    return {
      hover: async (at) => hoverText((await request("hover", at)).result),
      complete: async (at) =>
        completionEntries((await request("completion", at)).result).map((entry) => ({
          label: entry.label,
          detail: entry.detail,
          insertText: entry.insertText,
        })),
      signature: async (at) => signatureHelpView((await request("signature", at)).result),
      codeLens: (row) => runCodeLensRef.current(row),
    };
  }, [client, tab]);

  const scheduleLspChange = (text: string): void => {
    if (tab === null) {
      return;
    }
    lspText.current = text;
    if (lspTimer.current !== null) {
      clearTimeout(lspTimer.current);
    }
    lspTimer.current = setTimeout(() => {
      lspVersion.current += 1;
      void client
        .lspDidChange({
          workspace: tab.workspace,
          path: tab.path,
          version: lspVersion.current,
          text,
        })
        .then(() => refreshLspOverlays(tab))
        .catch(() => undefined);
    }, 400);
  };

  const refreshLspOverlays = useCallback(
    async (current: Tab): Promise<void> => {
      const view = views.get(current.id);
      if (view === null || view === undefined) {
        return;
      }
      const request = {
        workspace: current.workspace,
        path: current.path,
        version: lspVersion.current,
        text: lspText.current,
      };
      const previousPullResult = pullResultIds.get(current.path);
      const settled = await Promise.allSettled([
        client.lspInlayHints(request),
        client.lspSemanticTokens(request),
        client.lspCodeLenses(request),
        client.lspPullDiagnostics(
          previousPullResult === undefined
            ? request
            : { ...request, previous_result_id: previousPullResult },
        ),
      ]);
      if (views.get(current.id) !== view) {
        return;
      }
      const [hints, tokens, lenses, pulled] = settled;
      if (hints.status === "fulfilled") {
        const hintRows = inlayHintRows(hints.value.hints);
        // Schema revision 26: the "accept hint" command needs the painted hints to find the one
        // under the cursor; the widgets themselves stay display-only.
        rememberInlayHints(lspDocumentKey(current.workspace, current.path), hintRows);
        applyInlayHints(view, hintRows);
      }
      if (tokens.status === "fulfilled") {
        applySemanticTokens(view, semanticTokenRows(tokens.value.tokens));
      }
      if (lenses.status === "fulfilled") {
        applyCodeLenses(view, codeLensRows(lenses.value.lenses));
      }
      if (pulled.status === "fulfilled") {
        const rows = pullDiagnosticRows(pulled.value);
        if (rows.supported && !rows.unchanged) {
          if (rows.resultId === null) {
            pullResultIds.delete(current.path);
          } else {
            pullResultIds.set(current.path, rows.resultId);
          }
          dispatch({
            type: "lsp/pullDiagnostics",
            currentVersion: lspVersion.current,
            event: {
              path: current.path,
              document_version: rows.documentVersion,
              diagnostics: rows.diagnostics,
              truncated: pulled.value.truncated,
            },
          });
        }
      }
    },
    [client, dispatch],
  );

  // The latest save callback, without re-creating the editor state on every render.
  const saveRef = useRef<() => void>(() => {});
  saveRef.current = () => {
    if (tab === null) {
      return;
    }
    // `saveTab` uses the registered bridge for this tab, which converts the display text back to the
    // normalized wire text (the engine owns the EOL map) — and is split-pane-safe.
    void controller.saveTab(tab.id);
  };

  useEffect(() => {
    setMergeChoices(new Map());
  }, [document?.merge !== null && document?.merge !== undefined]);

  useEffect(() => {
    if (tab === null || document === undefined) {
      return;
    }
    if (document.status !== "loaded" || document.meta?.tier === "t3") {
      return;
    }
    const host = hostRef.current;
    if (host === null) {
      return;
    }
    const seedKey = `${tab.id}:${document.seed}`;
    const existing = views.get(tab.id);
    if (existing !== undefined && existing.dom.dataset.seed === seedKey) {
      if (existing.dom.parentElement !== host) {
        host.replaceChildren(existing.dom);
      }
      return;
    }
    existing?.destroy();
    views.delete(tab.id);
    tabSeparators.delete(tab.id);
    const separator = dominantLineSeparator(document.eolMap ?? "");
    tabSeparators.set(tab.id, separator);
    const mountRequestedAt = performance.now();
    const stateStarted = performance.now();
    const editorState = stateFor(
      document,
      tab.path,
      separator,
      {
        onText: (text) => {
          controller.dispatch({ type: "document/changed", tabId: tab.id, text });
          scheduleLspChange(text);
        },
        onSave: () => saveRef.current(),
        onSelection: (next) => {
          // The editor owns the selection; the status bar displays it. A window event keeps the
          // selection out of the shell's persisted view-model (it changes on every arrow key).
          window.dispatchEvent(
            new CustomEvent("codedon:editor-selection", {
              detail: {
                tabId: tab.id,
                line: next.line,
                column: next.column,
                from: next.from,
                to: next.to,
                fromLine: next.fromLine,
                toLine: next.toLine,
              },
            }),
          );
          // The inline toolbar is only for a real, non-empty range.
          setSelection(next.empty || next.text.trim().length === 0 ? null : next);
        },
      },
      minimapRef.current,
      lspProviders,
      runCodeLensRef.current,
    );
    const stateMs = performance.now() - stateStarted;
    const view = new EditorView({ state: editorState, parent: host });
    const viewMs = performance.now() - stateStarted - stateMs;
    requestAnimationFrame(() => {
      recordTiming({
        tabId: tab.id,
        chunkReadyAt: moduleLoadedAt,
        mountRequestedAt,
        stateMs,
        viewMs,
        firstPaintAt: performance.now(),
      });
    });
    view.dom.dataset.seed = seedKey;
    view.dom.dataset.dapPath = tab.path;
    views.set(tab.id, view);
    // Phase B4: register the view with the debugger decoration bus and mark it focused on focus so
    // `F9` has an unambiguous editor (the gutter is aria-hidden; this is the keyboard path).
    registerDapView(view);
    const onFocus = (): void => setFocusedDapView(view);
    view.dom.addEventListener("focusin", onFocus);
    controller.registerEditor(tab.id, {
      getText: () =>
        protocolText(view.state.sliceDoc(0, undefined), tabSeparators.get(tab.id) ?? null),
      setText: (text) => {
        view.dispatch({
          changes: {
            from: 0,
            to: view.state.doc.length,
            insert: displayText(text, tabSeparators.get(tab.id) ?? null),
          },
          userEvent: "input.merge",
        });
      },
      focus: () => view.focus(),
      dispose: () => {
        view.destroy();
        unregisterDapView(view);
        views.delete(tab.id);
        tabSeparators.delete(tab.id);
        pullResultIds.delete(tab.path);
        forgetInlayHints(lspDocumentKey(tab.workspace, tab.path));
        void client
          .lspDidClose({ workspace: tab.workspace, path: tab.path })
          .catch(() => undefined);
      },
    });
    // Language packs are chunked: a statically-imported language is already in the state; any other
    // known language is loaded on first open and swapped in through its Compartment.
    if (document.meta?.writable === true && (document.meta?.tier ?? "t1") === "t1") {
      const known = staticLanguageFor(tab.path);
      if (known === null) {
        void loadLanguageFor(tab.path).then((language) => {
          if (language !== null && views.get(tab.id) === view) {
            reconfigureLanguage(view, language);
          }
        });
      }
    }
    return () => {
      // The view deliberately outlives this effect: a tab switch re-attaches it in the next mount.
    };
  }, [controller, document, lspProviders, tab]);

  // The Settings switch and `editor.minimap.toggle` reconfigure the live view in place: only the
  // minimap plugin is destroyed/created, so selection and undo history survive (research §4.8).
  useEffect(() => {
    if (tab === null) {
      return;
    }
    const view = views.get(tab.id);
    if (view === undefined) {
      return;
    }
    const enabled = minimapEnabled && documentTier === "t1";
    // `EditorView.plugin` returns `null` (not `undefined`) for an absent plugin.
    const active = Boolean(view.plugin(minimapPlugin));
    if (active !== enabled) {
      setMinimap(view, enabled);
    }
  }, [documentTier, minimapEnabled, tab]);

  // Phase B8.5: tell the language server the document is open once per (tab, document seed), then
  // keep it in sync through the debounced full-text `did_change` above.
  useEffect(() => {
    if (tab === null || document === undefined || document.status !== "loaded") {
      return;
    }
    const key = `${tab.id}:${document.seed}`;
    if (lspOpened.current === key) {
      return;
    }
    lspOpened.current = key;
    lspVersion.current = 1;
    lspText.current = document.text;
    const language = languageForLsp(tab.path);
    if (language === null) {
      return;
    }
    void client
      .lspDidOpen({
        workspace: tab.workspace,
        path: tab.path,
        language,
        version: 1,
        text: document.text,
      })
      .then(async () => {
        // Schema revision 26: the server's own signature trigger characters. The probe rides the
        // existing generic request route; a server that does not answer leaves the `(`/`,` fallback.
        try {
          const probe = await client.lspRequest({
            workspace: tab.workspace,
            path: tab.path,
            method: "signatureTriggers",
            version: 1,
          });
          const triggers = signatureTriggersFrom(probe.result);
          setSignatureTriggers(
            lspDocumentKey(tab.workspace, tab.path),
            effectiveSignatureTriggers(triggers),
          );
        } catch {
          setSignatureTriggers(
            lspDocumentKey(tab.workspace, tab.path),
            effectiveSignatureTriggers(null),
          );
        }
        await refreshLspOverlays(tab);
      })
      .catch(() => undefined);
  }, [client, document, refreshLspOverlays, tab]);

  // Phase B8.5 + schema revision 23: the push (`publishDiagnostics`) and pull
  // (`textDocument/diagnostic`) sets are merged for the gutter; a pull-only server therefore paints
  // its rows through the same path as a push server.
  useEffect(() => {
    if (tab === null) {
      return;
    }
    const view = views.get(tab.id);
    if (view === undefined) {
      return;
    }
    const merged = mergeDiagnosticSets(
      state.lspDiagnostics[tab.path],
      state.lspPullDiagnostics[tab.path],
      tab.path,
    );
    applyDiagnostics(
      view,
      lintRows(merged, (line, character) => offsetAt(view.state, { line, character })),
    );
  }, [state.lspDiagnostics, state.lspPullDiagnostics, tab]);

  // Phase B8.6: a Problems/search hit asks the editor to reveal a position.
  useEffect(() => {
    const reveal = state.reveal;
    if (tab === null || reveal === null || reveal.tabId !== tab.id) {
      return;
    }
    const view = views.get(tab.id);
    if (view === undefined) {
      return;
    }
    const offset = offsetAt(view.state, {
      line: Math.max(0, reveal.line - 1),
      character: Math.max(0, reveal.column - 1),
    });
    view.dispatch({
      selection: { anchor: offset },
      effects: EditorView.scrollIntoView(offset, { y: "center" }),
      userEvent: "select.reveal",
    });
    view.focus();
    dispatch({ type: "reveal/clear" });
  }, [dispatch, state.reveal, tab]);

  const note = document === undefined ? "" : documentStatusNote(document);

  // Hide the toolbar when the tab changes, the editor scrolls, or Escape is pressed. The selection
  // offsets are meaningless after a tab switch, and a fixed toolbar must not float over new text.
  useEffect(() => {
    setSelection(null);
    setSelectionBusy(false);
  }, [tab?.id]);

  useEffect(() => {
    if (selection === null || tab === null) {
      return;
    }
    const view = views.get(tab.id);
    const scroller = view?.scrollDOM;
    const dismiss = (): void => setSelection(null);
    const onKey = (event: KeyboardEvent): void => {
      if (event.key === "Escape") {
        dismiss();
      }
    };
    scroller?.addEventListener("scroll", dismiss, { passive: true });
    window.addEventListener("keydown", onKey);
    return () => {
      scroller?.removeEventListener("scroll", dismiss);
      window.removeEventListener("keydown", onKey);
    };
  }, [selection, tab]);

  const askFromSelection = useCallback(
    async (action: QuickAskAction): Promise<void> => {
      if (selection === null || tab === null) {
        return;
      }
      const view = views.get(tab.id);
      if (view === null) {
        return;
      }
      setSelectionBusy(true);
      try {
        const full = selection.text;
        const sha256 = await selectionSha256(full);
        const capped = capSelection(full);
        const context = {
          path: tab.path,
          title: tab.title,
          fromLine: selection.fromLine,
          toLine: selection.toLine,
          text: capped.text,
          sha256,
          truncated: capped.truncated,
        };
        queueQuickAsk({
          action,
          context,
          prompt: buildQuickAskPrompt(context, action),
        });
        setSelection(null);
        controller.runCommand("activity.agents");
      } finally {
        setSelectionBusy(false);
      }
    },
    [controller, selection, tab],
  );

  if (tab === null || document === undefined) {
    return (
      <EmptyEditor
        engineState={state.engine.status?.state ?? "unknown"}
        hasWorkspace={state.workspaces.items.length > 0}
        onOpenWorkspace={() => controller.runCommand("workspace.open")}
        onQuickOpen={() => controller.runCommand("quick.open")}
        onExplorer={() => controller.runCommand("view.explorer")}
        onHome={() => controller.runCommand("view.home")}
        onPalette={() => controller.runCommand("command.palette")}
      />
    );
  }

  if (document.meta?.tier === "t3") {
    return (
      <section className="cd-editor" aria-label={`Editor: ${tab.title}`}>
        <EditorHeader tab={tab} document={document} note={note} />
        <pre className="cd-viewer" data-testid="large-file-viewer">
          {document.windowText}
        </pre>
        <div className="cd-editor-footer">
          <button
            type="button"
            className="cd-button"
            disabled={document.windowEof}
            onClick={() => {
              void controller.loadMoreWindow(tab.id);
            }}
          >
            {document.windowEof ? "End of file" : "Load more"}
          </button>
          <span className="cd-muted">
            read-only streamed viewer · {document.nextByte} bytes loaded
          </span>
        </div>
      </section>
    );
  }

  return (
    <section className="cd-editor" aria-label={`Editor: ${tab.title}`}>
      <EditorLspBar tab={tab} getView={() => views.get(tab.id) ?? null} />
      {document.status === "loading" ? (
        <p className="cd-muted cd-editor-loading">
          Reading {tab.path} from the engine (encoding, line endings, tier)…
        </p>
      ) : null}
      {document.status === "error" ? (
        <p className="cd-error" role="alert">
          {document.error}
        </p>
      ) : null}
      {document.externallyChanged ? (
        <div className="cd-editor-banner" role="status">
          <span className="cd-editor-banner-title">Changed on disk</span>
          <span className="cd-editor-banner-note">
            {document.dirty
              ? "You have unsaved edits. Saving will show merge / reload / overwrite options."
              : "The disk version is newer than this buffer."}
          </span>
          {document.dirty ? null : (
            <button
              type="button"
              className="cd-button"
              onClick={() => {
                void controller.reloadDocument(tab.id);
              }}
            >
              Reload
            </button>
          )}
        </div>
      ) : null}
      <div className="cd-editor-host" ref={hostRef} data-testid="codemirror-host" />
      {(() => {
        if (selection === null || tab === null) {
          return null;
        }
        const view = views.get(tab.id);
        const rect = view?.coordsAtPos(selection.from);
        if (rect === null || rect === undefined) {
          return null;
        }
        return (
          <SelectionToolbar
            rect={{ left: rect.left, top: rect.top }}
            fromLine={selection.fromLine}
            toLine={selection.toLine}
            busy={selectionBusy}
            onAction={(action) => void askFromSelection(action)}
            onDismiss={() => setSelection(null)}
          />
        );
      })()}
      {document.conflict !== null ? (
        <ConflictDialog
          document={document}
          onChoice={(choice) => {
            void controller.resolveConflict(tab.id, choice);
          }}
        />
      ) : null}
      {document.merge !== null ? (
        <MergePanel
          document={document}
          choices={mergeChoices}
          onToggle={(index, side) => {
            setMergeChoices((previous) => {
              const next = new Map(previous);
              next.set(index, side);
              return next;
            });
          }}
          onApply={() => {
            controller.applyMerge(tab.id, mergeChoices);
          }}
          onDismiss={() => {
            controller.dispatch({ type: "document/merge-dismiss", tabId: tab.id });
          }}
        />
      ) : null}
      {lensMessage === null ? null : (
        <p className="cd-editor-banner" role="status" data-testid="code-lens-status">
          {lensMessage}
        </p>
      )}
      {lensJob === null ? null : (
        <p className="cd-editor-banner" role="status" data-testid="code-lens-job">
          {`${lensJob.label}: job ${lensJob.id} — ${lensJob.phase}${
            lensJob.exitCode === null ? "" : ` (exit ${lensJob.exitCode})`
          }${lensJob.updateTest ? " (snapshot update)" : ""}`}{" "}
          <button
            type="button"
            className="cd-link"
            onClick={() => dispatch({ type: "activity/set", activity: "jobs" })}
          >
            Open Jobs
          </button>
          {lensJob.argv.length === 0 ? null : (
            <code className="cd-code-lens-argv"> {lensJob.argv.join(" ")}</code>
          )}
        </p>
      )}
      {lensDebug === null ? null : (
        <p className="cd-editor-banner" role="status" data-testid="code-lens-debug">
          {lensDebug.outcome !== null && lensDebug.outcome.state === "started" ? (
            <>
              {`${lensDebug.label}: debug session ${
                lensDebug.outcome.sessionId ?? "unknown"
              } (${lensDebug.outcome.adapter || lensDebug.adapter}) — ${
                lensDebug.outcome.sessionState ?? "initializing"
              }`}{" "}
              <button
                type="button"
                className="cd-link"
                onClick={() => controller.runCommand("dock.debug")}
              >
                Open Debug
              </button>
              {lensDebug.outcome.program === null ? null : (
                <code className="cd-code-lens-argv"> {lensDebug.outcome.program}</code>
              )}
            </>
          ) : lensDebug.outcome !== null &&
            (lensDebug.outcome.state === "refused" || lensDebug.outcome.state === "failed") ? (
            <>
              {`${lensDebug.label}: debug build ${lensDebug.outcome.state} — ${
                lensDebug.outcome.refusal ?? "debug_refused"
              }`}
              {lensDebug.outcome.message === null ? null : `. ${lensDebug.outcome.message}`}{" "}
              <button
                type="button"
                className="cd-link"
                onClick={() => dispatch({ type: "activity/set", activity: "jobs" })}
              >
                Open Jobs
              </button>
            </>
          ) : lensDebug.outcome !== null && lensDebug.outcome.state !== "pending" ? (
            <>
              {`${lensDebug.label}: ${lensDebug.outcome.state}${
                lensDebug.outcome.message === null ? "" : ` — ${lensDebug.outcome.message}`
              }`}{" "}
              <button
                type="button"
                className="cd-link"
                onClick={() => dispatch({ type: "activity/set", activity: "jobs" })}
              >
                Open Jobs
              </button>
            </>
          ) : (
            <>
              {`${lensDebug.label}: build job ${lensDebug.jobId} — ${lensDebug.phase}`}{" "}
              {lensDebug.phase === "queued" || lensDebug.phase === "running" ? (
                <>
                  <button
                    type="button"
                    className="cd-button"
                    data-testid="code-lens-debug-cancel"
                    onClick={() => void cancelDebugLens()}
                  >
                    Cancel
                  </button>{" "}
                </>
              ) : null}
              <button
                type="button"
                className="cd-link"
                onClick={() => dispatch({ type: "activity/set", activity: "jobs" })}
              >
                Open Jobs
              </button>
              <code className="cd-code-lens-argv"> {lensDebug.buildArgv.join(" ")}</code>
            </>
          )}
        </p>
      )}
      {lensPrompt !== null && lensAction === "debug" && lensDebugPreview !== null ? (
        <div
          className="cd-dialog cd-code-lens-dialog"
          role="alertdialog"
          aria-modal="true"
          aria-label={`Confirm code lens command: ${lensPrompt.row.title}`}
        >
          <h2 className="cd-dialog-title">Build and debug?</h2>
          <p>
            The code lens <strong>{lensPrompt.row.title}</strong> builds the runnable&apos;s target
            with <code>cargo</code> as a durable job (it can be cancelled while it runs) and then
            starts a real DAP session against the compiled executable. Nothing is built or started
            until you confirm.
          </p>
          <p>
            <code data-testid="code-lens-debug-argv">{lensDebugPreview.buildArgv.join(" ")}</code>
          </p>
          {lensDebugPreview.executableArgs.length === 0 ? null : (
            <p className="cd-muted">
              Debuggee arguments:{" "}
              <code data-testid="code-lens-debug-args">
                {lensDebugPreview.executableArgs.join(" ")}
              </code>
            </p>
          )}
          {lensDebugPreview.cwd === null ? null : (
            <p className="cd-muted">Working directory: {lensDebugPreview.cwd}</p>
          )}
          <p className="cd-muted">
            A detected CodeLLDB or lldb-dap adapter is required; without one the engine refuses with
            its typed <code>dap_adapter_not_found</code> and nothing runs.
          </p>
          <div className="cd-dialog-actions">
            <button
              type="button"
              className="cd-button cd-button-primary"
              disabled={lensBusy}
              onClick={() => {
                const row = lensPrompt.row;
                setLensPrompt(null);
                void startDebugLens(row);
              }}
            >
              Build and debug
            </button>
            <button type="button" className="cd-button" onClick={() => setLensPrompt(null)}>
              Cancel
            </button>
          </div>
        </div>
      ) : null}
      {lensPrompt !== null && lensAction === "update-test" && lensUpdatePreview !== null ? (
        <div
          className="cd-dialog cd-code-lens-dialog"
          role="alertdialog"
          aria-modal="true"
          aria-label={`Confirm code lens command: ${lensPrompt.row.title}`}
        >
          <h2 className="cd-dialog-title">Update test snapshots?</h2>
          <p>
            The code lens <strong>{lensPrompt.row.title}</strong> runs the test with
            rust-analyzer&apos;s snapshot-update environment and rewrites the expected snapshots in
            this workspace. Nothing runs until you confirm.
          </p>
          <p>
            <code data-testid="code-lens-update-argv">{lensUpdatePreview.argv.join(" ")}</code>
          </p>
          <p className="cd-muted">
            Update environment:{" "}
            <code data-testid="code-lens-update-env">
              {lensUpdatePreview.environment.join(", ")}
            </code>
          </p>
          {lensUpdatePreview.cwd === null ? null : (
            <p className="cd-muted">Working directory: {lensUpdatePreview.cwd}</p>
          )}
          <div className="cd-dialog-actions">
            <button
              type="button"
              className="cd-button cd-button-primary"
              disabled={lensBusy}
              onClick={() => {
                const row = lensPrompt.row;
                setLensPrompt(null);
                void executeCodeLens(row, "update-test", true);
              }}
            >
              Update snapshots
            </button>
            <button type="button" className="cd-button" onClick={() => setLensPrompt(null)}>
              Cancel
            </button>
          </div>
        </div>
      ) : null}
      {lensPrompt !== null && lensAction !== "debug" && lensAction !== "update-test" ? (
        <div
          className="cd-dialog cd-code-lens-dialog"
          role="alertdialog"
          aria-modal="true"
          aria-label={`Confirm code lens command: ${lensPrompt.row.title}`}
        >
          <h2 className="cd-dialog-title">
            {lensPreview === null ? "Run a mutating command?" : "Run project code?"}
          </h2>
          {lensPreview === null ? (
            <p>
              The code lens <strong>{lensPrompt.row.title}</strong> runs{" "}
              <code>{lensPrompt.row.commandId}</code>, which the engine classifies as a source
              mutation.
            </p>
          ) : (
            <>
              <p>
                The code lens <strong>{lensPrompt.row.title}</strong> starts a bounded codedon job.
                Nothing runs until you confirm.
              </p>
              <p>
                <code data-testid="code-lens-argv">{lensPreview.argv.join(" ")}</code>
              </p>
              {lensPreview.cwd === null ? null : (
                <p className="cd-muted">Working directory: {lensPreview.cwd}</p>
              )}
            </>
          )}
          <div className="cd-dialog-actions">
            <button
              type="button"
              className="cd-button cd-button-primary"
              disabled={lensBusy}
              onClick={() => {
                const prompt = lensPrompt;
                setLensPrompt(null);
                void executeCodeLens(prompt.row, "command", true);
              }}
            >
              {lensPreview === null ? "Run command" : "Run job"}
            </button>
            <button type="button" className="cd-button" onClick={() => setLensPrompt(null)}>
              Cancel
            </button>
          </div>
        </div>
      ) : null}
      {lensPlan === null ? null : (
        <div
          className="cd-dialog cd-code-lens-dialog"
          role="dialog"
          aria-modal="true"
          aria-label={`Code lens edit preview: ${lensPlan.title}`}
        >
          <h2 className="cd-dialog-title">Preview: {lensPlan.title}</h2>
          <p>
            The command returned a workspace edit. Nothing has been written; applying the plan
            re-checks every file digest first.
          </p>
          <div className="cd-dialog-actions">
            <button
              type="button"
              className="cd-button cd-button-primary"
              disabled={lensBusy}
              onClick={() => void applyLensPlan()}
            >
              Apply edit plan
            </button>
            <button type="button" className="cd-button" onClick={() => setLensPlan(null)}>
              Cancel
            </button>
          </div>
        </div>
      )}
      {clientCommand === null ? null : (
        <div
          className="cd-dialog cd-code-lens-dialog"
          role="dialog"
          aria-modal="true"
          aria-label={`Editor command locations: ${clientCommand.title}`}
        >
          <h2 className="cd-dialog-title">{clientCommand.title}</h2>
          <p className="cd-muted">
            This client-side editor command cannot run through the language server. Choose a
            location to open it in the app.
          </p>
          <ul className="cd-lsp-locations">
            {clientCommand.locations.map((location) => (
              <li key={`${location.path}:${location.line}:${location.column}`}>
                <button
                  type="button"
                  className="cd-link"
                  onClick={() => {
                    setClientCommand(null);
                    if (tab !== null) {
                      void controller.openFileAt(
                        tab.workspace,
                        location.path,
                        location.line,
                        location.column,
                      );
                    }
                  }}
                >
                  {location.path}:{location.line}:{location.column}
                </button>
              </li>
            ))}
          </ul>
          <div className="cd-dialog-actions">
            <button type="button" className="cd-button" onClick={() => setClientCommand(null)}>
              Close
            </button>
          </div>
        </div>
      )}
      <div className="cd-visually-hidden" id="cd-editor-status-note">
        {note}
      </div>
    </section>
  );
}

function EditorHeader({
  tab,
  document,
  note,
}: {
  tab: Tab;
  document: DocumentState;
  note: string;
}): JSX.Element {
  const controller = useShellController();
  return (
    <div className="cd-editor-toolbar">
      <span className="cd-editor-title">
        {tab.path}
        {document.dirty ? <span className="cd-editor-dirty"> ●</span> : null}
      </span>
      <span className="cd-editor-note" data-testid="document-meta">
        {note}
      </span>
      <button
        type="button"
        className="cd-button"
        disabled={!canSave(document)}
        onClick={() => {
          void controller.saveTab(tab.id);
        }}
        title="Save (Ctrl/Cmd+S)"
      >
        Save
      </button>
    </div>
  );
}

function ConflictDialog({
  document,
  onChoice,
}: {
  document: DocumentState;
  onChoice: (choice: "merge" | "reload" | "overwrite" | "cancel") => void;
}): JSX.Element {
  const conflict = document.conflict;
  const title = conflict === null ? "Save conflict" : conflictTitle(conflict.kind);
  const actions = conflict === null ? (["cancel"] as const) : conflictActions(conflict.kind);
  const first = useRef<HTMLButtonElement | null>(null);
  useEffect(() => {
    first.current?.focus();
  }, []);
  return (
    <div className="cd-dialog-backdrop">
      <div className="cd-dialog" role="dialog" aria-modal="true" aria-label={title}>
        <h2 className="cd-dialog-title">{title}</h2>
        <p className="cd-muted">
          The engine did not write anything. Choose how to resolve this save of{" "}
          <code>{document.path}</code>.
        </p>
        <div className="cd-dialog-actions">
          {actions.map((choice, index) => (
            <button
              key={choice}
              ref={index === 0 ? first : undefined}
              type="button"
              className={choice === "overwrite" ? "cd-button cd-button-danger" : "cd-button"}
              onClick={() => onChoice(choice)}
            >
              {choice === "merge"
                ? "Merge…"
                : choice === "reload"
                  ? "Reload (discard my edits)"
                  : choice === "overwrite"
                    ? "Overwrite on disk (destructive)"
                    : "Cancel"}
            </button>
          ))}
        </div>
      </div>
    </div>
  );
}

function MergePanel({
  document,
  choices,
  onToggle,
  onApply,
  onDismiss,
}: {
  document: DocumentState;
  choices: ReadonlyMap<number, "ours" | "theirs">;
  onToggle: (index: number, side: "ours" | "theirs") => void;
  onApply: () => void;
  onDismiss: () => void;
}): JSX.Element | null {
  const merge = document.merge;
  if (merge === null) {
    return null;
  }
  const result = applyMergeChoices(merge, choices);
  return (
    <div className="cd-merge-panel" role="region" aria-label="Merge conflicts">
      <h2 className="cd-dialog-title">
        {merge.conflicted ? `${merge.conflictCount} conflict(s)` : "No conflicts"}
        {merge.coarse ? " · coarse (merge budget exceeded)" : ""}
      </h2>
      <ol className="cd-merge-list">
        {merge.regions.map((region, index) => (
          <li
            key={`${region.ours.start}-${region.theirs.start}-${index}`}
            className="cd-merge-region"
          >
            <span className="cd-merge-label">{mergeRegionLabel(region)}</span>
            {region.resolution === "conflict" ? (
              <div className="cd-merge-choice" role="radiogroup" aria-label="Resolve this conflict">
                {(["ours", "theirs"] as const).map((side) => (
                  <label key={side}>
                    <input
                      type="radio"
                      name={`merge-${index}`}
                      checked={choices.get(index) === side}
                      onChange={() => onToggle(index, side)}
                    />
                    {side === "ours" ? "Use mine" : "Use theirs"}
                  </label>
                ))}
              </div>
            ) : null}
            <pre className="cd-merge-text">
              {region.resolution === "conflict"
                ? `--- mine ---\n${region.ours_text}\n--- theirs ---\n${region.theirs_text}`
                : (region.merged_text ?? region.ours_text)}
            </pre>
          </li>
        ))}
      </ol>
      <div className="cd-dialog-actions">
        <button
          type="button"
          className="cd-button"
          disabled={!result.ok}
          onClick={onApply}
          aria-describedby={result.ok ? undefined : "cd-merge-unresolved"}
        >
          Apply merge
        </button>
        <button type="button" className="cd-button" onClick={onDismiss}>
          Close
        </button>
        {result.ok ? null : (
          <span className="cd-muted" id="cd-merge-unresolved">
            {result.unresolved} conflict(s) still need a choice
          </span>
        )}
      </div>
    </div>
  );
}

/** Exposed for the Playwright IME/perf hooks: the live view of a tab (read-only accessor). */
export function editorViewFor(tabId: string): EditorView | null {
  return views.get(tabId) ?? null;
}

/** Exposed for tests: the number of live views (a leak is a failing number, not an impression). */
export function liveEditorCount(): number {
  return views.size;
}

/** Test-only teardown (Vitest browser mode mounts the component repeatedly). */
export function __destroyAllEditors(): void {
  for (const view of views.values()) {
    view.destroy();
  }
  views.clear();
  tabSeparators.clear();
}

/** The row count of the merge panel (used by the a11y test's aria snapshot). */
export function mergeRowCount(document: DocumentState): number {
  return document.merge?.regions.length ?? 0;
}

/** Re-exported so component tests can assert the same function the UI uses. */
export { applyMergeChoices };
