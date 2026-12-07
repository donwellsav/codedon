/**
 * The one transport abstraction. **The only module in `src/` that imports `@tauri-apps/api`**
 * (research §5.4 boundary rule; enforced by ESLint `no-restricted-imports`).
 *
 * Three implementations:
 *
 * 1. **Tauri** (the product): `invoke` for requests, `Channel` for the engine event stream, `listen`
 *    for low-rate app events (menu actions, engine state).
 * 2. **E2E bridge** (`window.__CODEDON_E2E__`): injected by the Playwright suite with
 *    `page.addInitScript`, so the browser tests drive the real UI with a mocked command layer and an
 *    aria/axe surface, without shipping any fixture in the bundle.
 * 3. **Unavailable**: a plain browser (`pnpm dev` opened by hand) has no shell. Every call rejects
 *    with a `shell_unavailable` error and the UI says so — it never fabricates connectivity.
 */
import { invoke, Channel } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";

import type { EngineEventFrame } from "./generated/EngineEventFrame";
import type { EventsSubscribeRequest } from "./generated/EventsSubscribeRequest";
import type { EventsSubscribeResponse } from "./generated/EventsSubscribeResponse";

/**
 * Listen for the native window close request. The handler must call `preventDefault()` before it
 * returns to keep the window open. In the browser/E2E transports there is no native window, so this
 * is a no-op and the component keeps working.
 */
export async function onCloseRequested(
  handler: (event: { preventDefault(): void }) => void,
): Promise<() => void> {
  if (typeof globalThis === "undefined" || !("__TAURI_INTERNALS__" in globalThis)) {
    return () => undefined;
  }
  return getCurrentWindow().onCloseRequested(handler);
}

/**
 * Exit through the typed shell command. This is the only way the webview may quit: the command
 * stops the engine cleanly, and it is reachable only after the dirty-buffer guard resolves.
 */
export async function appExit(): Promise<void> {
  await invoke("app_exit");
}

/** The shape of a rejection: `{ ok: false, code, message, retryable, details? }` (Tauri delivers it
 * as the serialized `ShellError`). */
export interface CommandFailure {
  ok: false;
  code: string;
  message: string;
  retryable: boolean;
  details?: unknown;
}

/** The E2E bridge contract installed by the browser tests. */
export interface E2EBridge {
  invoke(
    command: string,
    args?: Record<string, unknown> | ArrayBuffer | Uint8Array,
    options?: InvokeOptions,
  ): Promise<unknown>;
  /**
   * Optional typed event frames the bridge replays to the shell's subscription before the stream
   * ends. Phase B8.5 uses this to drive the Problems merge from an `lsp.diagnostics` frame with the
   * engine's exact envelope shape (never a UI side channel).
   */
  events?: EngineEventFrame[];
  /**
   * Optional live event subscription (gaps-dap-source): when present the browser suite can emit
   * engine frames (`emitEvent`) after an action, exactly as the engine's SSE stream would. The
   * static `events` replay still runs first.
   */
  subscribeEvents?(listener: (frame: EngineEventFrame) => void): () => void;
  /** Emit one engine frame to every live subscription (no-op without `subscribeEvents`). */
  emitEvent?(frame: EngineEventFrame): void;
}

/** Per-call options; only `headers` is used (the raw-body save's metadata header). */
export interface InvokeOptions {
  headers?: Record<string, string>;
}

declare global {
  interface Window {
    __CODEDON_E2E__?: E2EBridge;
  }
}

export interface Transport {
  /** Invoke one allowlisted command. */
  invoke<T>(
    command: string,
    args?: Record<string, unknown> | ArrayBuffer | Uint8Array,
    options?: InvokeOptions,
  ): Promise<T>;
  /** Subscribe to a low-rate app event (`ui:action`, `engine:state`). */
  listen<T>(event: string, handler: (payload: T) => void): Promise<UnlistenFn>;
  /** Start the engine event stream; resolves to the unsubscribe function. */
  startEventStream(
    request: EventsSubscribeRequest,
    onFrame: (frame: EngineEventFrame) => void,
    onEnd: (reason: string) => void,
  ): Promise<() => Promise<void>>;
  /** Which implementation is active (status bar / diagnostics show it). */
  readonly kind: "tauri" | "e2e" | "unavailable";
}

/** True when the page is running inside a Tauri webview. */
export function isTauriEnvironment(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

function e2eBridge(): E2EBridge | null {
  if (typeof window === "undefined") {
    return null;
  }
  return window.__CODEDON_E2E__ ?? null;
}

/** Convert any thrown value into the one error shape the UI handles. */
export function toCommandFailure(error: unknown): CommandFailure {
  if (typeof error === "object" && error !== null) {
    const candidate = error as Partial<CommandFailure> & { error?: Partial<CommandFailure> };
    const body = candidate.ok === false ? candidate : candidate.error;
    if (body && typeof body.code === "string" && typeof body.message === "string") {
      return {
        ok: false,
        code: body.code,
        message: body.message,
        retryable: body.retryable ?? false,
        ...(body.details === undefined ? {} : { details: body.details }),
      };
    }
  }
  return {
    ok: false,
    code: "shell_unavailable",
    message: error instanceof Error ? error.message : String(error),
    retryable: false,
  };
}

const tauriTransport: Transport = {
  kind: "tauri",
  async invoke<T>(
    command: string,
    args?: Record<string, unknown> | ArrayBuffer | Uint8Array,
    options?: InvokeOptions,
  ): Promise<T> {
    // The raw-body save passes a Uint8Array with a metadata header; everything else is a named-arg
    // object. `invoke` accepts both payload shapes natively (Tauri 2 IPC).
    return invoke<T>(command, args as never, options as never);
  },
  async listen<T>(event: string, handler: (payload: T) => void): Promise<UnlistenFn> {
    return listen<T>(event, (payload) => handler(payload.payload));
  },
  async startEventStream(request, onFrame, onEnd): Promise<() => Promise<void>> {
    const channel = new Channel<EngineEventFrame>();
    channel.onmessage = (frame) => onFrame(frame);
    const response = await invoke<EventsSubscribeResponse>("events_subscribe", {
      channel,
      request,
    });
    return async () => {
      try {
        await invoke("events_unsubscribe", { subscriptionId: response.subscriptionId });
      } finally {
        onEnd("unsubscribed");
      }
    };
  },
};

const e2eTransport: Transport = {
  kind: "e2e",
  async invoke<T>(
    command: string,
    args?: Record<string, unknown> | ArrayBuffer | Uint8Array,
    options?: InvokeOptions,
  ): Promise<T> {
    const bridge = e2eBridge();
    if (bridge === null) {
      throw toCommandFailure(new Error("the E2E bridge disappeared"));
    }
    return bridge.invoke(command, args as never, options) as Promise<T>;
  },
  async listen<T>(_event: string, _handler: (payload: T) => void): Promise<UnlistenFn> {
    // The browser suite does not exercise menu delivery; the UI's engine state comes from polling.
    return () => {};
  },
  async startEventStream(_request, onFrame, onEnd): Promise<() => Promise<void>> {
    // The browser suite has no SSE. A bridge that declares typed frames replays them first (the
    // frame shape is the engine's own envelope), then the honest end-of-stream signal fires — the
    // UI never infers completion from a resolved promise. A bridge with a live subscription keeps
    // the stream open so a test can emit an engine frame after an action.
    const bridge = e2eBridge();
    const frames = bridge?.events ?? [];
    for (const frame of frames) {
      onFrame(frame);
    }
    if (bridge?.subscribeEvents !== undefined) {
      const stop = bridge.subscribeEvents(onFrame);
      return async () => {
        stop();
        onEnd("unsubscribed");
      };
    }
    queueMicrotask(() => onEnd("e2e-no-stream"));
    return async () => {};
  },
};

const unavailableTransport: Transport = {
  kind: "unavailable",
  async invoke<T>(
    _command: string,
    _args?: Record<string, unknown> | ArrayBuffer | Uint8Array,
    _options?: InvokeOptions,
  ): Promise<T> {
    throw {
      ok: false,
      code: "shell_unavailable",
      message:
        "This page is not running inside the codedon desktop shell, so no engine command can be invoked.",
      retryable: false,
    } satisfies CommandFailure;
  },
  async listen<T>(_event: string, _handler: (payload: T) => void): Promise<UnlistenFn> {
    return () => {};
  },
  async startEventStream(_request, _onFrame, onEnd): Promise<() => Promise<void>> {
    queueMicrotask(() => onEnd("no-shell"));
    return async () => {};
  },
};

/** Pick the transport for this page. */
export function createDefaultTransport(): Transport {
  if (isTauriEnvironment()) {
    return tauriTransport;
  }
  if (e2eBridge() !== null) {
    return e2eTransport;
  }
  return unavailableTransport;
}

// ── durable terminal (scaffold step 9) ──────────────────────────────────────────────────────
// The terminal pane's typed command surface and its two per-pane Channels. Only this module may
// construct a Tauri Channel, so the raw-byte invariant has one home.

/** What a raw Channel message can carry. */
export type TerminalRawMessage = ArrayBuffer | ArrayBufferView | Uint8Array | number[];
/** What `terminal_attach` returns. */
export interface AttachResponse {
  sessionId: string;
  isNew: boolean;
  pid: number | null;
  incarnationId: string;
  workspace: string | null;
  seed: string;
  historySeeded: boolean;
}

/** The diagnostics line the shell reports. */
export interface TerminalBackend {
  backend: string;
  line: string;
  unavailableReason?: string;
  /** Why the in-process PTY fallback was entered (`backend: "in-process"`). */
  fallbackReason?: string;
  /** How many sessions the in-process fallback currently owns (never durable). */
  inProcessSessions: number;
  executable?: string;
  executableSource?: string;
  buildSha256?: string;
  pid?: number;
  protocolVersion?: number;
  protocolMinor?: number;
  features: string[];
}

/** One session row. */
export interface TerminalSessionSummary {
  sessionId: string;
  incarnationId: string;
  state: string;
  shellState: string;
  isAlive: boolean;
  pid?: number;
  cwd?: string;
  cols: number;
  rows: number;
  createdAt: number;
  commandLine: string;
  exitCode?: number;
  endedAtMs?: number;
  declaredStatus?: string;
  statusSource: string;
  recordingBytes: number;
  recordingTruncated: boolean;
  workspace?: string;
  foregroundProcess?: string;
  focused?: boolean;
}

/** The transcript document the UI saves. */
export interface TerminalTranscript {
  fileName: string;
  text: string;
  sessionId: string;
  exitCode?: number;
  truncated: boolean;
  altScreenSeen: boolean;
}

/**
 * The in-process fallback's **heuristic** attention fact (never a declared status, never a claim of
 * certainty: `certainty` is always `"heuristic"` and `heuristic` names the documented rule/version).
 */
export interface FallbackAttentionFact {
  heuristic: string;
  certainty: "heuristic";
  reason: string;
  pattern: string;
  atMs: number;
}

/** One live in-process fallback session as `terminal_fallback_state` reports it. */
export interface FallbackSessionState {
  sessionId: string;
  isAlive: boolean;
  state: string;
  pid?: number | null;
  commandLine: string;
  cwd?: string | null;
  command?: string | null;
  argv?: string[] | null;
  env?: Record<string, string> | null;
  workspace?: string | null;
  exitCode?: number | null;
  attention?: FallbackAttentionFact | null;
  journalDir?: string | null;
  journalBytes: number;
  journalTotalBytes: number;
  journalTruncated: boolean;
}

/**
 * One fallback journal read from disk. Everything is read-only history: `processGone` and
 * `readOnly` are always true — the journal is never offered as a live reattach.
 */
export interface FallbackJournalRow {
  sessionId: string;
  incarnationId: string;
  commandLine: string;
  command?: string | null;
  argv?: string[] | null;
  cwd?: string | null;
  env?: Record<string, string> | null;
  workspace?: string | null;
  cols: number;
  rows: number;
  startedAtMs: number;
  endedAtMs?: number | null;
  exitCode?: number | null;
  state: string;
  successorSessionId?: string | null;
  journalBytes: number;
  journalTruncated: boolean;
  attention?: FallbackAttentionFact | null;
  processGone: boolean;
  readOnly: boolean;
  journalDir: string;
}

/** `terminal_fallback_state`: the fallback's own facts, plus the journals from previous runs. */
export interface TerminalFallbackState {
  instanceId: string;
  journalRoot: string;
  journalMaxBytes: number;
  fsyncIntervalMs: number;
  journalLimit: number;
  journalError?: string | null;
  attentionHeuristic: string;
  attentionQuietMs: number;
  sessions: FallbackSessionState[];
  restorable: FallbackJournalRow[];
}

/** `terminal_fallback_restore`: read-only scrollback from one journal. */
export interface FallbackRestore {
  journal: FallbackJournalRow;
  text: string;
  textTruncated: boolean;
  note: string;
}

/** `terminal_fallback_promote`: the new daemon session a fallback session was relaunched as. */
export interface FallbackPromotion {
  sourceSessionId: string;
  sessionId: string;
  incarnationId: string;
  pid?: number | null;
  workspace?: string | null;
  argv?: string[] | null;
  command?: string | null;
  cwd?: string | null;
  env?: Record<string, string> | null;
  fallbackEnded: boolean;
  line: string;
}

/** Route one terminal command through the **selected transport** (Tauri, the E2E bridge, or the
 * honest unavailable rejection). The terminal surface must be testable in the browser suite without
 * a second command path, so it shares the one abstraction every other command uses. */
function terminalInvoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  return createDefaultTransport().invoke<T>(command, args);
}

/** `terminal_backend`. */
export function terminalBackend(): Promise<TerminalBackend> {
  return terminalInvoke<TerminalBackend>("terminal_backend");
}

/** `terminal_start_daemon` — retry the attach-or-spawn probe and return the honest new status. */
export function terminalStartDaemon(): Promise<TerminalBackend> {
  return terminalInvoke<TerminalBackend>("terminal_start_daemon");
}

/** `terminal_list`. */
export function terminalList(
  includeExited = false,
  workspace?: string,
): Promise<TerminalSessionSummary[]> {
  return terminalInvoke<TerminalSessionSummary[]>("terminal_list", {
    includeExited,
    workspace: workspace ?? null,
  });
}

/** The two Channels one pane needs. */
export interface PaneChannels {
  /** Raw terminal bytes (`InvokeResponseBody::Raw` on the shell side). */
  output: Channel<TerminalRawMessage>;
  /** Control JSON: `exit`, `gap`, `streamClosed`. */
  events: Channel<Record<string, unknown>>;
}

/** Create the pane's channels. */
export function createPaneChannels(): PaneChannels {
  if (isTauriEnvironment() || e2eBridge() === null) {
    const output = new Channel<TerminalRawMessage>();
    const events = new Channel<Record<string, unknown>>();
    return { output, events };
  }
  // The browser suite has no `__TAURI_INTERNALS__`, so Tauri's `Channel` constructor cannot mint
  // a callback id. The bridge owns the command layer there: it receives these plain objects and
  // calls `.onmessage` exactly as the Rust side would, so the pane's byte path is the same one the
  // product uses (never a second rendering path).
  return {
    output: plainChannel<TerminalRawMessage>(),
    events: plainChannel<Record<string, unknown>>(),
  };
}

/** A Channel-shaped object for the E2E bridge (typed as the real Channel at the boundary). */
function plainChannel<T>(): Channel<T> {
  return {
    id: 0,
    onmessage: null,
    cleanupCallback: () => {},
  } as unknown as Channel<T>;
}

/** `terminal_attach`. */
export function terminalAttach(args: {
  sessionId: string;
  cols: number;
  rows: number;
  cwd?: string | undefined;
  command?: string | undefined;
  /** The verbatim argv (`exec-argv-v1`): one array entry per argument, never a shell line. */
  argv?: string[] | undefined;
  /** Extra environment variables preserved into the child. */
  env?: Record<string, string> | undefined;
  workspace?: string | undefined;
  channels: PaneChannels;
}): Promise<AttachResponse> {
  return terminalInvoke<AttachResponse>("terminal_attach", {
    sessionId: args.sessionId,
    cols: args.cols,
    rows: args.rows,
    cwd: args.cwd ?? null,
    command: args.command ?? null,
    argv: args.argv ?? null,
    env: args.env ?? null,
    workspace: args.workspace ?? null,
    onOutput: args.channels.output,
    onEvent: args.channels.events,
  });
}

/** `terminal_write`. */
export function terminalWrite(sessionId: string, data: string): Promise<unknown> {
  return terminalInvoke("terminal_write", { sessionId, data });
}

/** `terminal_resize`. */
export function terminalResize(sessionId: string, cols: number, rows: number): Promise<unknown> {
  return terminalInvoke("terminal_resize", { sessionId, cols, rows });
}

/** `terminal_detach`. */
export function terminalDetach(sessionId: string): Promise<unknown> {
  return terminalInvoke("terminal_detach", { sessionId });
}

/** `terminal_kill` (fenced when `expectedIncarnationId` is known). */
export function terminalKill(sessionId: string, expectedIncarnationId?: string): Promise<unknown> {
  return terminalInvoke("terminal_kill", {
    sessionId,
    expectedIncarnationId: expectedIncarnationId ?? null,
  });
}

/** `terminal_transcript`. */
export function terminalTranscript(sessionId: string): Promise<TerminalTranscript> {
  return terminalInvoke<TerminalTranscript>("terminal_transcript", { sessionId });
}

/** `terminal_wait`. A timeout is `satisfied:false`, never a rejected promise. */
export function terminalWait(
  sessionId: string,
  waitFor: "exit" | "idle" | "attention",
  timeoutMs?: number,
  idleMs?: number,
): Promise<{
  satisfied: boolean;
  awaiting: string;
  exitCode?: number;
  reason: string;
  outputSequence: number;
}> {
  return terminalInvoke("terminal_wait", {
    sessionId,
    waitFor,
    timeoutMs: timeoutMs ?? null,
    idleMs: idleMs ?? null,
  });
}

/**
 * `terminal_fallback_state` — the in-process fallback's own facts: live fallback sessions with the
 * **heuristic-labelled** attention fact and journal counters, the journal root/policy, and the
 * journals left by previous app instances (read-only scrollback, never a reattach).
 */
export function terminalFallbackState(): Promise<TerminalFallbackState> {
  return terminalInvoke<TerminalFallbackState>("terminal_fallback_state");
}

/** `terminal_fallback_restore` — one journal as read-only, sanitized scrollback + launch facts. */
export function terminalFallbackRestore(sessionId: string): Promise<FallbackRestore> {
  return terminalInvoke<FallbackRestore>("terminal_fallback_restore", { sessionId });
}

/**
 * `terminal_fallback_promote` — relaunch one live fallback session in the daemon as a **new**
 * session with the same argv/cwd/env. The shell kills the fallback only after the daemon confirms
 * the new session; a failure keeps it running and says so.
 */
export function terminalFallbackPromote(sessionId: string): Promise<FallbackPromotion> {
  return terminalInvoke<FallbackPromotion>("terminal_fallback_promote", { sessionId });
}
