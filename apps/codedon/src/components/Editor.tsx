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

import { createEditorState, reconfigureLanguage, type EditorTier } from "../lib/editor/extensions";
import {
  applyDiagnostics,
  applyInlayHints,
  applySemanticTokens,
  offsetAt,
  type LspEditorProviders,
} from "./editor/lspExtensions";
import { registerDapView, setFocusedDapView, unregisterDapView } from "../lib/editor/dapGutter";
import { EDITOR_CSP_NONCE } from "../lib/editor/csp";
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
  completionEntries,
  hoverText,
  inlayHintRows,
  lintRows,
  semanticTokenRows,
} from "../lib/lsp/model";

import { useCommandClient, useShellController, useShellDispatch, useShellState } from "./useShell";
import { EditorLspBar } from "./editor/EditorLspBar";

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

/** The live views, keyed by tab id, so a tab switch keeps undo history and selection. */
const views = new Map<string, EditorView>();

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
  hooks: { onText: (text: string) => void; onSave: () => void },
  lsp?: LspEditorProviders,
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
    cspNonce: EDITOR_CSP_NONCE,
    ariaLabel: `${path}${document.dirty ? " (modified)" : ""}`,
    describedBy: "cd-editor-status-note",
    language: staticLanguage,
    onTextChanged: (text) => hooks.onText(protocolText(text, separator)),
    onSave: hooks.onSave,
    ...(lsp === undefined || readOnly || tier !== "t1" ? {} : { lsp }),
  });
}

export function Editor({ tab }: { tab: Tab | null }): JSX.Element {
  const state = useShellState();
  const controller = useShellController();
  const dispatch = useShellDispatch();
  const client = useCommandClient();
  const hostRef = useRef<HTMLDivElement | null>(null);
  const document = tab === null ? undefined : state.documents[tab.id];
  const [mergeChoices, setMergeChoices] = useState<Map<number, "ours" | "theirs">>(new Map());
  const lspVersion = useRef(1);
  const lspText = useRef(document?.text ?? "");
  const lspTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const lspOpened = useRef<string | null>(null);

  const lspProviders = useMemo<LspEditorProviders | undefined>(() => {
    if (tab === null) {
      return undefined;
    }
    const request = (method: "hover" | "completion", at: { line: number; character: number }) =>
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
      try {
        const [hints, tokens] = await Promise.all([
          client.lspInlayHints(request),
          client.lspSemanticTokens(request),
        ]);
        if (views.get(current.id) !== view) {
          return;
        }
        applyInlayHints(view, inlayHintRows(hints.hints));
        applySemanticTokens(view, semanticTokenRows(tokens.tokens));
      } catch {
        // A missing capability or a stopped server is not an editor error: render no overlay.
      }
    },
    [client],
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
      },
      lspProviders,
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
      .then(() => refreshLspOverlays(tab))
      .catch(() => undefined);
  }, [client, document, refreshLspOverlays, tab]);

  // Phase B8.5: the Problems panel's LSP batch is the same state the editor paints in its gutter.
  useEffect(() => {
    if (tab === null) {
      return;
    }
    const view = views.get(tab.id);
    if (view === undefined) {
      return;
    }
    const documentDiagnostics = state.lspDiagnostics[tab.path];
    applyDiagnostics(
      view,
      lintRows(documentDiagnostics, (line, character) => offsetAt(view.state, { line, character })),
    );
  }, [state.lspDiagnostics, tab]);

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

  if (tab === null || document === undefined) {
    return (
      <section className="cd-editor cd-editor-placeholder" aria-label="Editor">
        <div className="cd-placeholder-card">
          <h1 className="cd-placeholder-title">codedon</h1>
          <p>
            Open a file from the Explorer to edit it. The editor is <strong>CodeMirror 6</strong>:
            the engine owns the bytes and the encoding decision, the editor owns the text.
          </p>
          <p className="cd-muted">
            Engine connection: {state.engine.status?.state ?? "unknown"} · workspaces and file
            listings come from <code>codedond</code>.
          </p>
        </div>
      </section>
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
      <EditorHeader tab={tab} document={document} note={note} />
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
