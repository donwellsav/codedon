/**
 * The doctor view-model (phase B6, research §9.2): shell-composed checks over existing routes and
 * shell facts. There is no `/v1/doctor` route; this module translates one snapshot per check into
 * the old product's "12 checks · N ok · W warnings · F failing · S skipped" surface.
 *
 * Every failing check names the actual reason (a typed code/message), never "unknown error". A hung
 * route is the controller's timeout and becomes `skipped` with the reason, so the doctor can never
 * hang. "Continue anyway" appears only when at least one check fails and the app is still usable.
 */

import type { KeymapSnapshot } from "./keymap";
import type { SettingsSnapshot } from "./settings";

export type CheckStatus = "ok" | "warn" | "fail" | "skip";

export interface DoctorCheck {
  id: string;
  label: string;
  status: CheckStatus;
  detail: string;
  action?: { label: string; command: string };
}

export interface DoctorCounts {
  checks: number;
  ok: number;
  warnings: number;
  failing: number;
  skipped: number;
}

export interface DoctorReport {
  checks: DoctorCheck[];
  counts: DoctorCounts;
  /** "14 checks · 12 ok · 1 warning · 1 failing · 0 skipped". */
  countsLine: string;
  /** Only when there is at least one failing check the app can live without. */
  continueAnyway: boolean;
  continueDetail: string | null;
}

/** The snapshot inputs the shell fans out for. All optional: a missing one is a skipped check. */
export interface DoctorInput {
  shell: { version: string; commit: string; platform: string; arch: string } | null;
  engine: {
    state: string;
    lastError?: string | null;
    health?: { schemaRevision: number; engineVersion: string } | null;
    shellContractRevision: number;
  } | null;
  dataDirProbe: { writable: boolean; directory: string; detail: string } | null;
  engineBinary: string | null;
  logTail: string[];
  settings: SettingsSnapshot | null;
  keymap: KeymapSnapshot | null;
  index: { workspace: string; state: string; filesIndexed: number } | null;
  lsp: { installed: number; failed: number; detail: string } | null;
  terminal: { available: boolean; detail: string } | null;
  mcp: { mounted: boolean; verified: boolean; detail: string } | null;
  workspaces: Array<{ name: string; trusted: boolean }> | null;
  update: { state: string; reason?: string } | null;
  /** Phase B7: the local crash monitor and its stored records (nothing is uploaded). */
  crash: { monitor: string; records: number; unacknowledged: boolean } | null;
  /** Per-check timeout marker (the controller sets it when the route did not answer). */
  timedOut: string[];
}

function timeoutCheck(id: string, label: string, timedOut: string[]): DoctorCheck | null {
  if (!timedOut.includes(id)) {
    return null;
  }
  return {
    id,
    label,
    status: "skip",
    detail: "the check did not answer within 2 s; the affected feature is unverified",
  };
}

function engineCheck(input: DoctorInput): DoctorCheck {
  const engine = input.engine;
  if (engine === null) {
    return {
      id: "engine-reachable",
      label: "Engine reachable",
      status: "fail",
      detail: "no engine status was observed (the supervisor is not running)",
      action: { label: "Restart engine", command: "engine.restart" },
    };
  }
  if (engine.state === "failed") {
    return {
      id: "engine-reachable",
      label: "Engine reachable",
      status: "fail",
      detail: engine.lastError ?? "the engine is in the failed state",
      action: { label: "Restart engine", command: "engine.restart" },
    };
  }
  if (engine.state === "restarting" || engine.state === "connecting") {
    return {
      id: "engine-reachable",
      label: "Engine reachable",
      status: "warn",
      detail: `the engine is ${engine.state}`,
      action: { label: "Restart engine", command: "engine.restart" },
    };
  }
  return {
    id: "engine-reachable",
    label: "Engine reachable",
    status: "ok",
    detail: `the engine is ${engine.state}`,
  };
}

function contractCheck(input: DoctorInput): DoctorCheck {
  if (input.engine === null) {
    return {
      id: "contract-pair",
      label: "Contract pair",
      status: "skip",
      detail: "no engine handshake yet",
    };
  }
  const engineRevision = input.engine.health?.schemaRevision;
  if (engineRevision === undefined) {
    return {
      id: "contract-pair",
      label: "Contract pair",
      status: "warn",
      detail: "the engine's revision is not visible yet",
    };
  }
  if (engineRevision !== input.engine.shellContractRevision) {
    return {
      id: "contract-pair",
      label: "Contract pair",
      status: "fail",
      detail: `shell revision ${input.engine.shellContractRevision} vs engine revision ${engineRevision}; quit and update`,
      action: { label: "About", command: "about.open" },
    };
  }
  return {
    id: "contract-pair",
    label: "Contract pair",
    status: "ok",
    detail: `both sides speak schema revision ${engineRevision}`,
  };
}

function dataDirCheck(input: DoctorInput): DoctorCheck {
  const probe = input.dataDirProbe;
  if (probe === null) {
    return {
      id: "data-dir",
      label: "Data directory writable",
      status: "skip",
      detail: "the writability probe did not run",
    };
  }
  return {
    id: "data-dir",
    label: "Data directory writable",
    status: probe.writable ? "ok" : "fail",
    detail: `${probe.detail} (${probe.directory})`,
    ...(probe.writable ? {} : { action: { label: "Reveal folder", command: "settings.openFile" } }),
  };
}

function settingsCheck(input: DoctorInput): DoctorCheck {
  const snapshot = input.settings;
  if (snapshot === null) {
    return {
      id: "settings",
      label: "Settings parse",
      status: "skip",
      detail: "the settings snapshot did not load",
    };
  }
  if (snapshot.errors.length > 0) {
    return {
      id: "settings",
      label: "Settings parse",
      status: "fail",
      detail: `${snapshot.errors.length} problem(s); the first is ${snapshot.errors[0]!.message}`,
      action: { label: "Open settings.json", command: "settings.openFile" },
    };
  }
  if (snapshot.warnings.length > 0) {
    return {
      id: "settings",
      label: "Settings parse",
      status: "warn",
      detail: `${snapshot.warnings.length} warning(s); the first is ${snapshot.warnings[0]!.message}`,
      action: { label: "Open settings.json", command: "settings.openFile" },
    };
  }
  return {
    id: "settings",
    label: "Settings parse",
    status: "ok",
    detail: "settings.json parsed and validated",
  };
}

function keymapCheck(input: DoctorInput): DoctorCheck {
  const snapshot = input.keymap;
  if (snapshot === null) {
    return {
      id: "keymap",
      label: "Keymap parse",
      status: "skip",
      detail: "the keymap snapshot did not load",
    };
  }
  const errors = snapshot.problems.filter((problem) => problem.severity === "error");
  if (errors.length > 0) {
    return {
      id: "keymap",
      label: "Keymap parse",
      status: "fail",
      detail: `${errors.length} keymap problem(s); the first is ${errors[0]!.message}`,
      action: { label: "Open keymap", command: "keymap.openFile" },
    };
  }
  if (snapshot.conflicts.length > 0) {
    return {
      id: "keymap",
      label: "Keymap parse",
      status: "warn",
      detail: `${snapshot.conflicts.length} conflicting binding(s); the settings keymap editor can fix them`,
      action: { label: "Keyboard shortcuts", command: "keymap.open" },
    };
  }
  const warnings = snapshot.problems.filter((problem) => problem.severity === "warning");
  if (warnings.length > 0) {
    return {
      id: "keymap",
      label: "Keymap parse",
      status: "warn",
      detail: `${warnings.length} keymap warning(s); the first is ${warnings[0]!.message}`,
    };
  }
  return {
    id: "keymap",
    label: "Keymap parse",
    status: "ok",
    detail: `${snapshot.bindings.length} binding(s), no conflicts`,
  };
}

/**
 * Compose the report. Each input is one snapshot; a timed-out check is `skipped` with its reason.
 */
export function composeDoctor(input: DoctorInput): DoctorReport {
  const checks: DoctorCheck[] = [];
  checks.push({
    id: "shell",
    label: "Shell",
    status: "ok",
    detail:
      input.shell === null
        ? "the shell info is not available"
        : `codedon ${input.shell.version} (${input.shell.commit}) on ${input.shell.platform} ${input.shell.arch}`,
  });
  checks.push(
    timeoutCheck("engine-reachable", "Engine reachable", input.timedOut) ?? engineCheck(input),
  );
  checks.push(
    timeoutCheck("contract-pair", "Contract pair", input.timedOut) ?? contractCheck(input),
  );
  checks.push(
    timeoutCheck("data-dir", "Data directory writable", input.timedOut) ?? dataDirCheck(input),
  );
  checks.push(
    timeoutCheck("engine-binary", "Engine binary", input.timedOut) ??
      (input.engineBinary === null
        ? {
            id: "engine-binary",
            label: "Engine binary",
            status: "warn" as const,
            detail: "the engine binary has not been discovered yet",
            action: { label: "About", command: "about.open" },
          }
        : {
            id: "engine-binary",
            label: "Engine binary",
            status: "ok" as const,
            detail: input.engineBinary,
          }),
  );
  const lastError = [...input.logTail].reverse().find((line) => /error/i.test(line));
  checks.push({
    id: "engine-log",
    label: "Engine log",
    status: lastError === undefined ? "ok" : "warn",
    detail: lastError ?? "no error line in the captured log tail",
    ...(lastError === undefined
      ? {}
      : { action: { label: "Copy diagnostics", command: "help.copyDiagnostics" } }),
  });
  checks.push(timeoutCheck("settings", "Settings parse", input.timedOut) ?? settingsCheck(input));
  checks.push(timeoutCheck("keymap", "Keymap parse", input.timedOut) ?? keymapCheck(input));
  checks.push(
    timeoutCheck("index", "Index", input.timedOut) ??
      (input.index === null
        ? { id: "index", label: "Index", status: "skip" as const, detail: "no workspace is open" }
        : input.index.state === "ready"
          ? {
              id: "index",
              label: "Index",
              status: "ok" as const,
              detail: `${input.index.filesIndexed} files indexed`,
            }
          : {
              id: "index",
              label: "Index",
              status: (input.index.state === "degraded" || input.index.state === "limit"
                ? "warn"
                : "fail") as CheckStatus,
              detail: `the index is ${input.index.state}`,
              action: { label: "Jobs", command: "activity.jobs" },
            }),
  );
  checks.push(
    input.lsp === null
      ? { id: "lsp", label: "Language servers", status: "skip", detail: "no LSP snapshot" }
      : {
          id: "lsp",
          label: "Language servers",
          status: input.lsp.failed > 0 ? "warn" : "ok",
          detail: `${input.lsp.installed} installed, ${input.lsp.failed} failed — ${input.lsp.detail}`,
        },
  );
  checks.push(
    input.terminal === null
      ? { id: "terminal", label: "Terminal daemon", status: "skip", detail: "no terminal snapshot" }
      : {
          id: "terminal",
          label: "Terminal daemon",
          status: input.terminal.available ? "ok" : "fail",
          detail: input.terminal.detail,
        },
  );
  checks.push(
    input.mcp === null
      ? { id: "mcp", label: "MCP server", status: "skip", detail: "MCP is not configured" }
      : {
          id: "mcp",
          label: "MCP server",
          status: !input.mcp.mounted ? "skip" : input.mcp.verified ? "ok" : "warn",
          detail: input.mcp.detail,
          ...(input.mcp.mounted && !input.mcp.verified
            ? { action: { label: "Verify", command: "about.open" } }
            : {}),
        },
  );
  const untrusted = (input.workspaces ?? []).filter((workspace) => !workspace.trusted);
  checks.push(
    input.workspaces === null
      ? { id: "workspace-trust", label: "Workspace trust", status: "skip", detail: "no workspaces" }
      : untrusted.length === 0
        ? {
            id: "workspace-trust",
            label: "Workspace trust",
            status: "ok",
            detail: "every open workspace is trusted",
          }
        : {
            id: "workspace-trust",
            label: "Workspace trust",
            status: "warn",
            detail: `${untrusted.map((workspace) => workspace.name).join(", ")} untrusted: agents and jobs stay disabled`,
            action: { label: "Trust", command: "workspace.trust" },
          },
  );
  checks.push(
    input.update === null
      ? { id: "updates", label: "Updates", status: "skip", detail: "no update status" }
      : input.update.state === "unconfigured"
        ? {
            id: "updates",
            label: "Updates",
            status: "ok",
            detail: input.update.reason ?? "updates are configured by the packaging phase",
          }
        : {
            id: "updates",
            label: "Updates",
            status: input.update.state === "error" ? "warn" : "ok",
            detail: input.update.reason ?? `updates are ${input.update.state}`,
          },
  );
  checks.push(
    input.crash === null || input.crash === undefined
      ? {
          id: "crash-reporting",
          label: "Crash reporting",
          status: "skip",
          detail: "the crash status did not load",
        }
      : input.crash.monitor !== "running"
        ? {
            id: "crash-reporting",
            label: "Crash reporting",
            status: "warn",
            detail: "the crash monitor is unavailable; a crash would not write a local report",
          }
        : input.crash.unacknowledged
          ? {
              id: "crash-reporting",
              label: "Crash reporting",
              status: "warn",
              detail: `${input.crash.records} local crash record${input.crash.records === 1 ? "" : "s"} awaiting review (nothing is uploaded)`,
            }
          : {
              id: "crash-reporting",
              label: "Crash reporting",
              status: "ok",
              detail:
                input.crash.records === 0
                  ? "crash monitor running; no crash records"
                  : `${input.crash.records} local crash record${input.crash.records === 1 ? "" : "s"} stored locally`,
            },
  );
  return finish(checks);
}

/** Count + wording ("N checks · …"), the continue-anyway guidance and the summary rows. */
export function finish(checks: DoctorCheck[]): DoctorReport {
  const counts: DoctorCounts = {
    checks: checks.length,
    ok: checks.filter((check) => check.status === "ok").length,
    warnings: checks.filter((check) => check.status === "warn").length,
    failing: checks.filter((check) => check.status === "fail").length,
    skipped: checks.filter((check) => check.status === "skip").length,
  };
  const countsLine = `${counts.checks} checks · ${counts.ok} ok · ${counts.warnings} warning${counts.warnings === 1 ? "" : "s"} · ${counts.failing} failing · ${counts.skipped} skipped`;
  const failing = checks.filter((check) => check.status === "fail");
  const continueAnyway = failing.length > 0;
  const continueDetail =
    failing.length === 0
      ? null
      : `You can continue; only the affected features are reduced (${failing
          .map((check) => check.label.toLowerCase())
          .join(", ")}).`;
  return { checks, counts, countsLine, continueAnyway, continueDetail };
}

/** The `diagnostics_copy` document (settings values only — no secrets exist in B6 settings). */
export function diagnosticsDocument(input: DoctorInput, report: DoctorReport): string {
  return JSON.stringify(
    {
      schema: "codedon-diagnostics/1",
      generatedAt: new Date().toISOString(),
      shell: input.shell,
      engine: input.engine,
      dataDir: input.dataDirProbe?.directory ?? null,
      settings: input.settings?.effective ?? null,
      keymapConflicts: input.keymap?.conflicts ?? [],
      doctor: report.checks,
      logTail: input.logTail.slice(-20),
    },
    null,
    2,
  );
}
