/**
 * The command dispatcher (phase B6): one keypress runs a command exactly once.
 *
 * Shortcuts are renderer-first: the webview runs every chord, *and* the native menu keeps
 * accelerators for discoverability. A keypress can therefore reach the dispatcher twice (keydown and
 * the menu event) within a few milliseconds; the dedupe window collapses that echo. The window is
 * `(command id, monotonic ms)` with 50 ms (research §5.7); the test presses a key with the native
 * path simulated and asserts one run.
 */

import { COMMANDS, type CommandId } from "./commands";

/** Where an invocation came from (the dedupe is source-agnostic: one command, one run). */
export type DispatchSource = "key" | "menu" | "palette";

/** The dedupe window in milliseconds. */
export const DEDUPE_WINDOW_MS = 50;

export interface DispatchRecord {
  command: string;
  at: number;
  source: DispatchSource;
}

/** Should an invocation be suppressed because the same command just ran? */
export function shouldSuppress(
  history: readonly DispatchRecord[],
  command: string,
  now: number,
  windowMs: number = DEDUPE_WINDOW_MS,
): boolean {
  return history.some((record) => record.command === command && now - record.at < windowMs);
}

/**
 * The dispatcher: records every run and suppresses an echo of the same command inside the window.
 * It does not decide *what* a command does (the runtime owns that); it only guarantees one run per
 * physical keypress.
 */
export class CommandDispatcher {
  private history: DispatchRecord[] = [];

  constructor(
    private readonly run: (command: string, source: DispatchSource) => void,
    private readonly now: () => number = () =>
      typeof performance === "undefined" ? Date.now() : performance.now(),
    private readonly windowMs: number = DEDUPE_WINDOW_MS,
  ) {}

  /** Try to dispatch; returns false when the invocation was an echo. */
  dispatch(command: string, source: DispatchSource): boolean {
    const now = this.now();
    this.history = this.history.filter((record) => now - record.at < this.windowMs);
    if (shouldSuppress(this.history, command, now, this.windowMs)) {
      return false;
    }
    this.history.push({ command, at: now, source });
    this.run(command, source);
    return true;
  }

  /** The recorded invocations (for the tests and the "which command ran" inspector). */
  records(): readonly DispatchRecord[] {
    return this.history;
  }
}

/** Repeatable commands may fire on key auto-repeat; the dispatcher's caller checks this. */
export function isRepeatable(command: string): boolean {
  return (
    (COMMANDS as Record<string, { repeatable?: boolean } | undefined>)[command as CommandId]
      ?.repeatable ?? false
  );
}
