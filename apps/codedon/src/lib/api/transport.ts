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

import type { EngineEventFrame } from "./generated/EngineEventFrame";
import type { EventsSubscribeRequest } from "./generated/EventsSubscribeRequest";
import type { EventsSubscribeResponse } from "./generated/EventsSubscribeResponse";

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
  async startEventStream(_request, _onFrame, onEnd): Promise<() => Promise<void>> {
    // No SSE in the browser suite; the honest behaviour is an explicit end, not a fake stream.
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
