/**
 * Engine-connection view-model: pure helpers that turn the shell's `EngineStatus` into what the
 * status bar, banners and dialogs show. Framework-free and Vitest-tested in isolation.
 *
 * The rule this module encodes: the UI never invents connectivity. Every label is derived from the
 * supervisor's state machine (research §10.5), and a `null` status means "the shell has not reported
 * yet", which is a state of its own — never "ready".
 */
import type { EngineStatus } from "../api/generated/EngineStatus";
import type { ConnectionState } from "../api/generated/ConnectionState";

export type Tone = "ok" | "busy" | "warn" | "error" | "muted";

export interface ConnectionView {
  state: ConnectionState | "unknown";
  label: string;
  detail: string;
  tone: Tone;
  /** True while the shell should show a non-blocking banner about the engine. */
  banner: boolean;
}

const BASE_LABELS: Record<ConnectionState, string> = {
  connecting: "Connecting",
  ready: "Ready",
  restarting: "Restarting",
  failed: "Engine failed",
};

/** The status-bar label and tone for a status payload. */
export function connectionView(status: EngineStatus | null): ConnectionView {
  if (status === null) {
    return {
      state: "unknown",
      label: "Connecting",
      detail: "Waiting for the shell to report the engine state",
      tone: "busy",
      banner: false,
    };
  }
  const base = BASE_LABELS[status.state];
  switch (status.state) {
    case "ready": {
      const engine = status.health;
      const detail = engine
        ? `engine ${engine.engineVersion} · ${engine.engineState} · ${engine.contractVersion} rev ${engine.schemaRevision}`
        : "engine ready";
      const degraded = engine?.engineState === "degraded";
      return {
        state: "ready",
        label: degraded ? "Ready (degraded)" : "Ready",
        detail,
        tone: degraded ? "warn" : "ok",
        banner: degraded,
      };
    }
    case "connecting":
      return {
        state: "connecting",
        label: base,
        detail: "Starting the engine or attaching to a running one",
        tone: "busy",
        banner: true,
      };
    case "restarting": {
      const retry = status.nextRetryInMs;
      const deferred = status.restartDeferredReason;
      const detail = deferred
        ? deferred
        : retry !== null
          ? `Next attempt in ${formatDuration(retry)} (attempt ${status.attempt})`
          : `Attempt ${status.attempt}`;
      return { state: "restarting", label: base, detail, tone: "warn", banner: true };
    }
    case "failed":
      return {
        state: "failed",
        label: base,
        detail: status.lastError
          ? `${status.lastError.code}: ${status.lastError.message}`
          : "The engine could not be started",
        tone: "error",
        banner: true,
      };
  }
}

/** `1234` → `1.2 s`, `90000` → `1 m 30 s`. */
export function formatDuration(milliseconds: number | null): string {
  if (milliseconds === null || !Number.isFinite(milliseconds) || milliseconds < 0) {
    return "unknown";
  }
  if (milliseconds < 1000) {
    return `${Math.round(milliseconds)} ms`;
  }
  const seconds = milliseconds / 1000;
  if (seconds < 60) {
    return `${seconds < 10 ? seconds.toFixed(1) : Math.round(seconds)} s`;
  }
  const minutes = Math.floor(seconds / 60);
  const rest = Math.round(seconds % 60);
  return `${minutes} m ${rest} s`;
}

/** The contract pair shown in the status bar ("shell v1 · engine v1"). */
export function contractPair(status: EngineStatus | null): string {
  const shell = status?.shellContractVersion ?? "v1";
  const engine = status?.health?.contractVersion ?? null;
  return engine === null ? `shell ${shell}` : `shell ${shell} · engine ${engine}`;
}

/** The engine version shown in the status bar, or an honest "no engine" marker. */
export function engineVersionLabel(status: EngineStatus | null): string {
  return status?.health?.engineVersion ?? "no engine";
}

/** True when engine-backed panels (workspaces, files) may be fetched at all. */
export function canQueryEngine(status: EngineStatus | null): boolean {
  return status?.state === "ready";
}

/**
 * The diagnostics summary for the failed dialog: what to copy, what to open.
 * The UI shows the *facts*, never a guessed cause.
 */
export interface FailureSummary {
  code: string;
  message: string;
  retryable: boolean;
  dataDir: string | null;
  recordPath: string | null;
  logPath: string | null;
  stderrTail: string[];
  engineBinary: string | null;
  failures: number;
}

export function failureSummary(status: EngineStatus | null): FailureSummary | null {
  if (status === null || status.state !== "failed") {
    return null;
  }
  const error = status.lastError;
  const diagnostics = status.diagnostics;
  return {
    code: error?.code ?? "engine_unavailable",
    message: error?.message ?? "the engine could not be started",
    retryable: error?.retryable ?? true,
    dataDir: diagnostics?.dataDir ?? null,
    recordPath: diagnostics?.recordPath ?? null,
    logPath: diagnostics?.logPath ?? null,
    stderrTail: diagnostics?.stderrTail ?? [],
    engineBinary: diagnostics?.engineBinary ?? null,
    failures: diagnostics?.failures ?? 0,
  };
}

/** The text "Copy diagnostics" puts on the clipboard (no secrets: the token is never in status). */
export function diagnosticsText(summary: FailureSummary): string {
  const lines = [
    "codedon diagnostics",
    `code: ${summary.code}`,
    `message: ${summary.message}`,
    `failures: ${summary.failures}`,
    `data dir: ${summary.dataDir ?? "(unknown)"}`,
    `record: ${summary.recordPath ?? "(unknown)"}`,
    `log: ${summary.logPath ?? "(unknown)"}`,
    `engine binary: ${summary.engineBinary ?? "(not resolved)"}`,
    "stderr tail:",
    ...(summary.stderrTail.length === 0
      ? ["  (empty)"]
      : summary.stderrTail.map((line) => `  ${line}`)),
  ];
  return lines.join("\n");
}
