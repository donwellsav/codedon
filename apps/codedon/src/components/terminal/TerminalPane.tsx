/**
 * One terminal pane: the xterm.js renderer over a raw Tauri byte Channel, with an honest fallback
 * and a bounded text mirror (phase B8.2).
 *
 * The renderer composition is the step-9 rule: `@xterm/xterm` + WebGL + fit + search + web-links +
 * unicode11, imported dynamically so the initial chunk does not carry them. The DOM renderer is the
 * fallback when WebGL2 is unavailable; if the renderer module cannot load at all, a plain `<pre>`
 * text pane is painted from the mirror and the status line says `text fallback` — it never pretends
 * a grid exists. A visually-hidden `role="log"` mirror gives screen readers (and the browser test)
 * a stable output log independent of the renderer.
 *
 * Bytes arrive on the attach command's raw Channel; control JSON arrives on its event Channel. The
 * pane **never** owns the PTY: closing it detaches (the daemon keeps the session), and an explicit
 * tab close kills it.
 */
import type { FitAddon as FitAddonType } from "@xterm/addon-fit";
import type { SearchAddon as SearchAddonType } from "@xterm/addon-search";
import type { Terminal as XTermTerminal } from "@xterm/xterm";
import { useCallback, useEffect, useRef, useState } from "react";

import {
  createPaneChannels,
  terminalAttach,
  terminalResize,
  terminalWrite,
} from "../../lib/api/transport";
import { TerminalByteSink, bytesPerSecond, toBytes } from "../../lib/terminal/byteSink";
import { DEFAULT_GEOMETRY, type Geometry } from "../../lib/terminal/panes";
import type { PaneStatus } from "../../lib/terminal/session";
import { appendBounded, makeDecoder, stripAnsi } from "../../lib/terminal/text";

/** One paste request: the clipboard text as the paste event delivered it, before the guard. */
export interface PendingPaste {
  sessionId: string;
  text: string;
  /** The program's live bracketed-paste mode when the paste arrived (`term.modes`). */
  bracketedPaste: boolean;
}

/** The imperative bits the toolbar may use for one pane. */
export interface PaneSearchHandle {
  findNext: (query: string) => boolean;
  findPrevious: (query: string) => boolean;
  focus: () => void;
  clear: () => void;
}

export interface TerminalPaneProps {
  sessionId: string;
  cwd?: string | undefined;
  command?: string | undefined;
  /** The verbatim argv the launcher chose (`exec-argv-v1`); never rendered as a shell line. */
  argv?: string[] | undefined;
  /** Extra environment variables preserved into the child process. */
  env?: Record<string, string> | undefined;
  workspace?: string | undefined;
  screenReaderMode?: boolean | undefined;
  /** A restored tail replayed above the fresh prompt (bounded by the persisted record). */
  seedText?: string | undefined;
  active: boolean;
  onStatus: (status: PaneStatus) => void;
  /** The escape-stripped mirror, for search / transcript / persistence / inbox. */
  onMirror: (sessionId: string, text: string) => void;
  onPasteRequest: (paste: PendingPaste) => void;
  onSearchHandle?: (sessionId: string, handle: PaneSearchHandle | null) => void;
}

const INITIAL_GEOMETRY: Geometry = DEFAULT_GEOMETRY;

export function TerminalPane(props: TerminalPaneProps): React.JSX.Element {
  const host = useRef<HTMLDivElement | null>(null);
  const mirrorRef = useRef("");
  const [mirror, setMirror] = useState("");
  const [renderer, setRenderer] = useState<"webgl" | "dom" | "text">("dom");
  const [announcement, setAnnouncement] = useState("connecting…");
  const termRef = useRef<{
    focus: () => void;
    dispose: () => void;
    write: (data: string | Uint8Array) => void;
    /** The program's bracketed-paste mode at the moment the caller asks. */
    bracketedPasteMode: () => boolean;
  } | null>(null);
  const searchRef = useRef<PaneSearchHandle | null>(null);
  const activeRef = useRef(props.active);
  activeRef.current = props.active;
  const { onMirror, onPasteRequest, onSearchHandle, onStatus, screenReaderMode, seedText } = props;

  const appendMirror = useCallback(
    (chunk: string) => {
      const next = appendBounded(mirrorRef.current, chunk, 64 * 1024);
      mirrorRef.current = next;
      setMirror(next);
      onMirror(props.sessionId, next);
    },
    [onMirror, props.sessionId],
  );

  useEffect(() => {
    const element = host.current;
    if (element === null) return;
    let disposed = false;
    let observer: ResizeObserver | null = null;
    let rateTimer: number | null = null;
    let webglDispose: (() => void) | null = null;
    const started = performance.now();

    const report = (patch: Partial<PaneStatus>): void => {
      if (disposed) return;
      onStatus({
        sessionId: props.sessionId,
        renderer,
        screenReaderMode: screenReaderMode ?? false,
        bytesPerSecond: 0,
        exited: false,
        ...patch,
      });
    };

    const start = async (): Promise<void> => {
      let terminal: XTermTerminal | null = null;
      let fitAddon: FitAddonType | null = null;
      let searchAddon: SearchAddonType | null = null;
      try {
        const [{ Terminal }, { FitAddon }, { SearchAddon }, { WebLinksAddon }, { Unicode11Addon }] =
          await Promise.all([
            import("@xterm/xterm"),
            import("@xterm/addon-fit"),
            import("@xterm/addon-search"),
            import("@xterm/addon-web-links"),
            import("@xterm/addon-unicode11"),
          ]);
        if (disposed) return;
        terminal = new Terminal({
          cols: INITIAL_GEOMETRY.cols,
          rows: INITIAL_GEOMETRY.rows,
          scrollback: 10_000,
          screenReaderMode: screenReaderMode ?? false,
          allowProposedApi: true,
          smoothScrollDuration: 0,
          cursorBlink: true,
          fontFamily: "ui-monospace, SFMono-Regular, Menlo, Consolas, monospace",
          fontSize: 13,
          theme: { background: "#11131a", foreground: "#e6e8ef" },
        });
        fitAddon = new FitAddon();
        searchAddon = new SearchAddon();
        const unicode11 = new Unicode11Addon();
        terminal.loadAddon(fitAddon);
        terminal.loadAddon(searchAddon);
        terminal.loadAddon(unicode11);
        terminal.unicode.activeVersion = "11";
        terminal.loadAddon(new WebLinksAddon((_event, uri) => openValidatedUri(uri)));
        terminal.open(element);
        try {
          const { WebglAddon } = await import("@xterm/addon-webgl");
          if (disposed) return;
          const webgl = new WebglAddon();
          webgl.onContextLoss(() => {
            webgl.dispose();
            webglDispose = null;
            setRenderer("dom");
            report({ renderer: "dom", message: "WebGL context lost; using the DOM renderer" });
          });
          terminal.loadAddon(webgl);
          webglDispose = () => webgl.dispose();
          setRenderer("webgl");
        } catch (error) {
          report({
            renderer: "dom",
            message: `WebGL unavailable (${String(error)}); using the DOM renderer`,
          });
        }
        fitAddon.fit();
        termRef.current = {
          focus: () => terminal?.focus(),
          dispose: () => terminal?.dispose(),
          write: (data) => terminal?.write(data),
          bracketedPasteMode: () => terminal?.modes.bracketedPasteMode ?? false,
        };
        searchRef.current = {
          findNext: (query: string) =>
            searchAddon?.findNext(query, { incremental: false }) ?? false,
          findPrevious: (query: string) =>
            searchAddon?.findPrevious(query, { incremental: false }) ?? false,
          focus: () => terminal?.focus(),
          clear: () => searchAddon?.clearDecorations(),
        };
        onSearchHandle?.(props.sessionId, searchRef.current);
      } catch (error) {
        setRenderer("text");
        report({
          renderer: "text",
          message: `renderer unavailable (${String(error)}); using the text fallback`,
        });
      }

      const geometry: Geometry = terminal
        ? { cols: terminal.cols, rows: terminal.rows }
        : INITIAL_GEOMETRY;
      const channels = createPaneChannels();
      const decode = makeDecoder();
      const sink = new TerminalByteSink({
        write: (bytes: Uint8Array) => {
          if (terminal !== null) terminal.write(bytes);
          else appendMirror(new TextDecoder("utf-8", { fatal: false }).decode(bytes));
        },
      });
      channels.output.onmessage = (message) => {
        try {
          sink.push(message);
        } catch {
          return;
        }
        const text = decode(toBytes(message));
        if (text.length > 0) appendMirror(text);
      };
      channels.events.onmessage = (event) => {
        const type = event.type;
        if (type === "exit") {
          const payload = event.payload as { code?: number } | undefined;
          report({ exited: true, exitCode: payload?.code ?? 0, message: "process exited" });
        } else if (type === "gap") {
          report({ message: `output dropped (${String(event.droppedBytes)} bytes)` });
        } else if (type === "streamClosed") {
          report({ message: String(event.message ?? "terminal stream closed") });
        }
      };

      try {
        const attached = await terminalAttach({
          sessionId: props.sessionId,
          cols: geometry.cols,
          rows: geometry.rows,
          cwd: props.cwd,
          command: props.command,
          argv: props.argv,
          env: props.env,
          workspace: props.workspace,
          channels,
        });
        if (disposed) return;
        if (attached.seed.length > 0) {
          appendMirror(stripAnsi(attached.seed));
          terminal?.write(attached.seed);
        }
        if (seedText !== undefined && seedText.length > 0) {
          terminal?.write(`\r\n${seedText}\r\n`);
          appendMirror(seedText);
        }
        report({ message: attached.isNew ? "new session" : "reattached" });
        setAnnouncement(attached.isNew ? "new session" : "reattached");
      } catch {
        report({ message: "terminal backend unavailable", exited: true });
        setAnnouncement("terminal backend unavailable");
      }

      terminal?.onData((data) => {
        void terminalWrite(props.sessionId, data).catch(() => undefined);
      });
      element.addEventListener("paste", onPaste);

      if (terminal !== null) {
        observer = new ResizeObserver(() => {
          fitAddon?.fit();
          const next: Geometry = {
            cols: terminal?.cols ?? geometry.cols,
            rows: terminal?.rows ?? geometry.rows,
          };
          void terminalResize(props.sessionId, next.cols, next.rows).catch(() => undefined);
        });
        observer.observe(element);
      }
      rateTimer = window.setInterval(() => {
        const snapshot = sink.snapshot();
        report({
          bytesPerSecond: bytesPerSecond(snapshot, performance.now() - started),
          ...(snapshot.jsonChunks > 0 ? { message: "byte channel used JSON encoding (bug)" } : {}),
        });
      }, 1000);
      if (activeRef.current) terminal?.focus();
    };

    const onPaste = (event: ClipboardEvent): void => {
      const text = event.clipboardData?.getData("text/plain") ?? "";
      if (text.length === 0) return;
      // The app's own guard owns the paste: stopping xterm's handler is what lets the confirmation
      // sit between the clipboard and the PTY. The judge runs in the dock with the live bracketed
      // paste mode read here, exactly when the paste arrives.
      event.preventDefault();
      onPasteRequest({
        sessionId: props.sessionId,
        text,
        bracketedPaste: termRef.current?.bracketedPasteMode() ?? false,
      });
    };

    void start();

    return () => {
      disposed = true;
      if (rateTimer !== null) window.clearInterval(rateTimer);
      observer?.disconnect();
      element.removeEventListener("paste", onPaste);
      webglDispose?.();
      termRef.current?.dispose();
      termRef.current = null;
      searchRef.current = null;
      onSearchHandle?.(props.sessionId, null);
    };
    // A pane is mounted once per session id; callbacks are read through refs/closure above.
  }, [props.sessionId]);

  useEffect(() => {
    if (props.active) termRef.current?.focus();
  }, [props.active]);

  return (
    <div className="cd-terminal-pane-wrap" data-renderer={renderer}>
      <div className="cd-terminal-pane" ref={host} />
      {renderer === "text" ? (
        <pre className="cd-terminal-text-fallback" aria-label="Terminal output (text fallback)">
          {mirror}
        </pre>
      ) : null}
      <div className="cd-visually-hidden" role="log" aria-label="Terminal output log">
        {mirror.slice(-4000)}
      </div>
      <span className="cd-visually-hidden" role="status" aria-live="polite">
        {announcement}
      </span>
    </div>
  );
}

/** Open only http/https links; everything else is refused (OSC 8 policy, step-9 research §8.4). */
function openValidatedUri(uri: string): void {
  try {
    const parsed = new URL(uri);
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") return;
  } catch {
    return;
  }
  // The shell's opener plugin is a follow-up; refusing a non-http(s) URI is the security policy.
}
