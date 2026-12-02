/**
 * The terminal panel: one xterm.js surface per durable session.
 *
 * Renderer composition is explicit (the step-7 CodeMirror rule): `@xterm/xterm` + WebGL + fit +
 * search + web-links + unicode11, imported dynamically so a 200×60 pane does not cost the first
 * paint. The DOM renderer is the honest fallback when WebGL2 is unavailable or the context is lost;
 * the difference is reported in the status line, never a silent switch (canvas does not exist in
 * xterm.js 6 — step-9 research §4.7).
 *
 * Bytes arrive on the raw Tauri Channel produced by `terminal_attach`; control events arrive on a
 * separate JSON Channel. The daemon is authoritative for snapshots: the attach response's `seed`
 * (rehydrate → snapshot → frame restore) is written **first**, and the shell drops DATA frames at or
 * below the snapshot watermark before they reach this component.
 */
import { useCallback, useEffect, useRef, useState } from "react";

import {
  createPaneChannels,
  terminalAttach,
  terminalKill,
  terminalResize,
  terminalWrite,
} from "../lib/api/transport";

import { TerminalByteSink, bytesPerSecond } from "../lib/terminal/byteSink";
import { judge } from "../lib/terminal/pasteGuard";
import {
  DEFAULT_GEOMETRY,
  layout,
  newTermSessionId,
  removeLeaf,
  sessions,
  singlePaneTab,
  splitGeometry,
  type Geometry,
  type PaneTree,
  type SplitDirection,
  type TermSessionId,
} from "../lib/terminal/panes";

/** One pane's diagnostics, shown in the panel status line. */
export interface PaneStatus {
  sessionId: TermSessionId;
  renderer: "webgl" | "dom";
  screenReaderMode: boolean;
  bytesPerSecond: number;
  exited: boolean;
  exitCode?: number | undefined;
  message?: string | undefined;
}

/** A shell the launcher offers (custom argv always possible). */
export interface ShellPreset {
  id: string;
  label: string;
  command?: string;
}

/** Props the app shell passes in. */
export interface TerminalPanelProps {
  workspaceId?: string;
  initialCwd?: string;
  screenReaderMode?: boolean;
  presets?: ShellPreset[];
  onStatus?: (status: PaneStatus) => void;
}

interface PaneHandles {
  dispose: () => void;
}

/** Cell size defaults used before `fit` runs, so the first attach has a sane geometry. */
const INITIAL_GEOMETRY: Geometry = DEFAULT_GEOMETRY;

/** The terminal panel. */
export function TerminalPanel(props: TerminalPanelProps): React.JSX.Element {
  const [tree, setTree] = useState<PaneTree>(() =>
    singlePaneTab("tab-1", newTermSessionId(), INITIAL_GEOMETRY),
  );
  const [status, setStatus] = useState<Record<string, PaneStatus>>({});
  const panes = useRef(new Map<TermSessionId, PaneHandles>());
  const container = useRef<HTMLDivElement | null>(null);
  const screenReaderMode = props.screenReaderMode ?? false;

  const updateStatus = useCallback(
    (sessionId: TermSessionId, patch: Partial<PaneStatus>) => {
      setStatus((current) => ({
        ...current,
        [sessionId]: {
          sessionId,
          renderer: "dom",
          screenReaderMode,
          bytesPerSecond: 0,
          exited: false,
          ...current[sessionId],
          ...patch,
        },
      }));
    },
    [screenReaderMode],
  );

  const mountPane = useCallback(
    async (sessionId: TermSessionId, cwd?: string, command?: string) => {
      const host = container.current;
      if (!host) return;
      const element = document.createElement("div");
      element.className = "terminal-pane";
      element.style.width = "100%";
      element.style.height = "100%";
      host.append(element);

      const [
        { Terminal },
        { FitAddon },
        { WebglAddon },
        { SearchAddon },
        { WebLinksAddon },
        { Unicode11Addon },
      ] = await Promise.all([
        import("@xterm/xterm"),
        import("@xterm/addon-fit"),
        import("@xterm/addon-webgl"),
        import("@xterm/addon-search"),
        import("@xterm/addon-web-links"),
        import("@xterm/addon-unicode11"),
      ]);

      const term = new Terminal({
        cols: INITIAL_GEOMETRY.cols,
        rows: INITIAL_GEOMETRY.rows,
        scrollback: 10_000,
        screenReaderMode,
        allowProposedApi: true, // unicode11 activation reads term.unicode.activeVersion
        smoothScrollDuration: 0,
        cursorBlink: true,
        fontFamily: "ui-monospace, SFMono-Regular, Menlo, Consolas, monospace",
        fontSize: 13,
        theme: { background: "#11131a", foreground: "#e6e8ef" },
      });
      const fit = new FitAddon();
      const search = new SearchAddon();
      const unicode11 = new Unicode11Addon();
      term.loadAddon(fit);
      term.loadAddon(search);
      term.loadAddon(unicode11);
      term.unicode.activeVersion = "11";
      term.loadAddon(new WebLinksAddon((_event, uri) => void openValidatedUri(uri)));
      term.open(element);

      let renderer: "webgl" | "dom" = "dom";
      const webgl = new WebglAddon();
      webgl.onContextLoss(() => {
        webgl.dispose();
        updateStatus(sessionId, {
          renderer: "dom",
          message: "WebGL context lost; using DOM renderer",
        });
      });
      try {
        term.loadAddon(webgl);
        renderer = "webgl";
      } catch (error) {
        updateStatus(sessionId, {
          renderer: "dom",
          message: `WebGL unavailable (${String(error)}); using the DOM renderer`,
        });
      }
      fit.fit();

      const sink = new TerminalByteSink({ write: (bytes) => term.write(bytes) });
      const channels = createPaneChannels();
      const output = channels.output;
      output.onmessage = (message) => sink.push(message);
      const events = channels.events;
      events.onmessage = (event) => {
        if (event.type === "exit") {
          const payload = event.payload as { code?: number } | undefined;
          updateStatus(sessionId, {
            exited: true,
            exitCode: payload?.code ?? 0,
            message: "process exited",
          });
        } else if (event.type === "gap") {
          updateStatus(sessionId, {
            message: `output dropped (${String(event.droppedBytes)} bytes)`,
          });
        } else if (event.type === "streamClosed") {
          updateStatus(sessionId, { message: String(event.message ?? "terminal stream closed") });
        }
      };

      const attached = await terminalAttach({
        sessionId,
        cols: term.cols,
        rows: term.rows,
        cwd: cwd ?? props.initialCwd,
        command,
        workspace: props.workspaceId,
        channels,
      });
      if (attached.seed.length > 0) term.write(attached.seed);

      term.onData((data) => void terminalWrite(sessionId, data).catch(() => undefined));
      element.addEventListener("paste", (event) => {
        const text = event.clipboardData?.getData("text/plain") ?? "";
        if (!text) return;
        event.preventDefault();
        const decision = judge(text, term.modes.bracketedPasteMode);
        if (decision.kind === "ask") {
          const confirmed = window.confirm(`Paste ${decision.reason}. Send anyway?`);
          if (!confirmed) return;
        }
        void terminalWrite(sessionId, decision.text).catch(() => undefined);
      });

      let lastGeometry: Geometry = { cols: term.cols, rows: term.rows };
      const observer = new ResizeObserver(() => {
        fit.fit();
        const next: Geometry = { cols: term.cols, rows: term.rows };
        if (next.cols !== lastGeometry.cols || next.rows !== lastGeometry.rows) {
          lastGeometry = next;
          void terminalResize(sessionId, next.cols, next.rows).catch(() => undefined);
        }
      });
      observer.observe(element);

      const started = performance.now();
      const rateTimer = window.setInterval(() => {
        const snapshot = sink.snapshot();
        const next: PaneStatus = {
          sessionId,
          renderer,
          screenReaderMode,
          bytesPerSecond: bytesPerSecond(snapshot, performance.now() - started),
          exited: false,
          message: snapshot.jsonChunks > 0 ? "byte channel used JSON encoding (bug)" : undefined,
        };
        setStatus((current) => ({ ...current, [sessionId]: { ...next, ...current[sessionId] } }));
        props.onStatus?.(next);
      }, 1000);

      panes.current.set(sessionId, {
        dispose: () => {
          window.clearInterval(rateTimer);
          observer.disconnect();
          webgl.dispose();
          term.dispose();
          element.remove();
        },
      });
      updateStatus(sessionId, { renderer, message: attached.isNew ? "new session" : "reattached" });
    },
    [props.initialCwd, props.onStatus, props.workspaceId, screenReaderMode, updateStatus],
  );

  const initialSession = sessions(tree)[0] ?? "";
  useEffect(() => {
    void mountPane(initialSession);
    const mounted = panes.current;
    return () => {
      for (const handles of mounted.values()) handles.dispose();
      mounted.clear();
    };
    // The initial pane mounts exactly once per panel.
  }, []);

  const focused = initialSession ?? "";
  const focusedStatus = focused ? status[focused] : undefined;

  return (
    <section className="terminal-panel" aria-label="Terminal">
      <header className="terminal-toolbar">
        <span className="terminal-tab" role="tab" aria-selected="true">
          {tree.tabId}
        </span>
        <button
          type="button"
          aria-label="New terminal tab"
          onClick={() => {
            const sessionId = newTermSessionId();
            setTree({
              tabId: `tab-${Date.now()}`,
              root: { kind: "leaf", session: sessionId, geometry: INITIAL_GEOMETRY },
            });
            void mountPane(sessionId);
          }}
        >
          +
        </button>
        <button
          type="button"
          aria-label="Split pane right"
          onClick={() => void splitPane("horizontal")}
        >
          Split →
        </button>
        <button
          type="button"
          aria-label="Split pane down"
          onClick={() => void splitPane("vertical")}
        >
          Split ↓
        </button>
        <button
          type="button"
          aria-label="Close terminal tab"
          onClick={() => {
            if (!focused) return;
            panes.current.get(focused)?.dispose();
            panes.current.delete(focused);
            void terminalKill(focused).catch(() => undefined);
            setTree((current) => {
              removeLeaf(current, focused);
              return { ...current };
            });
          }}
        >
          ×
        </button>
      </header>
      <div className="terminal-surface" ref={container} />
      <footer className="terminal-status" aria-live="polite">
        {focusedStatus
          ? `${focusedStatus.renderer} renderer · ${focusedStatus.bytesPerSecond.toFixed(0)} B/s · ${
              focusedStatus.message ?? "running"
            }`
          : "connecting…"}
      </footer>
    </section>
  );

  async function splitPane(direction: SplitDirection): Promise<void> {
    const target = sessions(tree)[0];
    if (!target) return;
    const sessionId = newTermSessionId();
    const next: PaneTree = structuredClone(tree);
    const root = next.root;
    if (root.kind === "leaf") {
      const [first, second] = splitGeometry(root.geometry, direction, 0.5);
      next.root = {
        kind: "split",
        direction,
        ratio: 0.5,
        first: { kind: "leaf", session: root.session, geometry: first },
        second: { kind: "leaf", session: sessionId, geometry: second },
      };
      setTree(next);
      await mountPane(sessionId);
      return;
    }
    layout(next, { cols: 200, rows: 60 });
    setTree(next);
    await mountPane(sessionId);
  }
}

/** Open only http/https links; everything else is refused (OSC 8 policy, research §8.4). */
async function openValidatedUri(uri: string): Promise<void> {
  let parsed: URL;
  try {
    parsed = new URL(uri);
  } catch {
    return;
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") return;
  // Opening a link goes through the shell's opener plugin in a follow-up; refusing here is the
  // security policy (only http/https), never a `window.open` fallback for a terminal-controlled URI.
  void uri;
}
