/**
 * The terminal-agent workflow view model (phase B8.8).
 *
 * The engine owns every rule (detection, merge/backup/refusals, attribution, npm argv, history
 * bounds). This module only turns the wire rows into strings a panel can paint and decides which
 * buttons are enabled. It is pure: no DOM, no IPC, so the Vitest suite exercises the same functions
 * the panel uses.
 *
 * Two honesty rules are encoded here rather than in JSX:
 *
 * 1. **A launch line is the CLI's own argv.** The preset catalogue carries `program`,
 *    `args_default` and a documented resume argv; this module quotes them and never invents a flag.
 *    MCP injection (`--mcp-config`) is added by the engine's launch data only when a config file
 *    exists, not here.
 * 2. **A review hunk decision is accept or revert.** `stage` is the accept and `discard` the
 *    revert; `unstage` is not a review action and the panel never offers it.
 */
import type {
  AgentAdapterView,
  AgentAdaptersResponse,
  AgentConfigResponse,
  AgentHistoryResponse,
  AgentHistoryRowView,
  AgentInstallResponse,
  AgentMcpResponse,
  AgentMcpSnippetView,
  AgentPresetView,
  AgentPresetsResponse,
  AgentReceiptDraftView,
  AgentReviewResponse,
  AgentReviewRowView,
} from "./wire";

/** The agent-panel tabs (`ide-agents`: Chat / Evidence / Policy / Review / Changes). */
export type AgentTab = "chat" | "plan" | "context" | "evidence" | "policy" | "review" | "changes";

/** The tab strip, in the reference product's order. */
export const AGENT_TABS: readonly { id: AgentTab; label: string; hint: string }[] = [
  {
    id: "chat",
    label: "Chat",
    hint: "ACP transcript, permission cards, queue and the composer",
  },
  {
    id: "plan",
    label: "Plan",
    hint: "Editable, durable plan; approve before it can start",
  },
  {
    id: "context",
    label: "Context",
    hint: "AGENTS.md rules, reusable skills and the project MCP registry",
  },
  {
    id: "evidence",
    label: "Evidence",
    hint: "The transcript's tool cards indexed per action; an index, not a receipt",
  },
  {
    id: "policy",
    label: "Policy",
    hint: "Dry-run the engine's permission matrix and pending requests under another policy",
  },
  {
    id: "review",
    label: "Review",
    hint: "Changed paths with per-hunk accept/revert, a Git snapshot with hint attribution",
  },
  {
    id: "changes",
    label: "Changes",
    hint: "The staged workspace, history/resume, adapter install and the receipt bridge",
  },
];

/** One terminal-launch preset row. */
export interface PresetRow {
  id: string;
  label: string;
  /** `detected · <version>` or the missing reason. */
  detail: string;
  /** True when launch is offered. */
  detected: boolean;
  /** The quoted **exact** command line the terminal runs (engine-computed argv). */
  command?: string;
  /** The exact argv behind `command` (the launcher shows it verbatim, no re-quoting guess). */
  launchArgv?: string[];
  /** The documented MCP wiring the launch argv would carry, when the project file is wired. */
  wiredNote?: string;
  /** The quoted resume command, only where the CLI documents one. */
  resumeCommand?: string;
  /** The resume label (`Resume with --resume`), only where documented. */
  resumeLabel?: string;
  /** Why a missing CLI stays listed. */
  disabledReason?: string;
}

/** Quote one argv value for a POSIX/`cmd` command line (the PTY runs a shell). */
export function shellQuote(value: string): string {
  if (value.length === 0) return '""';
  if (/^[A-Za-z0-9_@%+=:,./\\-]+$/.test(value)) return value;
  return `"${value.replace(/(["\\$`])/g, "\\$1")}"`;
}

/** Quote an argv into one shell command line. */
export function argvLine(argv: readonly string[]): string {
  return argv.map(shellQuote).join(" ");
}

/**
 * The terminal launch line for a preset: the engine's **exact** `launch_argv` when it sent one
 * (program/shim plus the documented MCP injection when the project config is wired), else the
 * program plus its default args. `custom` has no program and is never offered here.
 */
export function presetLaunchLine(preset: AgentPresetView): string | undefined {
  if (preset.launch_argv.length > 0) return argvLine(preset.launch_argv);
  if (preset.id === "custom" || preset.program.length === 0) return undefined;
  return argvLine([preset.path ?? preset.program, ...preset.args_default]);
}

/** The terminal resume line for a preset, only where the CLI documents it. */
export function presetResumeLine(preset: AgentPresetView): string | undefined {
  const base = presetLaunchLine(preset);
  if (base === undefined || preset.resume.mode === "none") return undefined;
  const program = preset.path ?? preset.program;
  return argvLine([program, ...preset.resume.argv]);
}

/** The launch/resume rows for the panel and the terminal launcher. */
export function presetRows(response: AgentPresetsResponse): PresetRow[] {
  return response.presets
    .filter((preset) => preset.id !== "custom")
    .map((preset) => {
      const command = presetLaunchLine(preset);
      const resumeCommand = presetResumeLine(preset);
      const detail = preset.detected
        ? preset.version_timeout
          ? "version timed out (no version guessed)"
          : (preset.version ?? "detected on PATH")
        : `not installed · ${preset.program}`;
      const wiredNote =
        preset.mcp_wired && preset.launch_argv.length > 0
          ? `MCP: ${preset.mcp_config_file ?? ".mcp.json"} is wired, so the launch adds the documented ${preset.mcp.launch_args.join(" ")} <abs path>`
          : undefined;
      return {
        id: preset.id,
        label: preset.name,
        detail,
        detected: preset.detected,
        ...(command === undefined ? {} : { command }),
        ...(preset.launch_argv.length === 0 ? {} : { launchArgv: preset.launch_argv }),
        ...(wiredNote === undefined ? {} : { wiredNote }),
        ...(resumeCommand === undefined ? {} : { resumeCommand }),
        ...(resumeCommand === undefined
          ? {}
          : { resumeLabel: `Resume with ${preset.resume.argv.join(" ")}` }),
        ...(preset.detected ? {} : { disabledReason: "not installed" }),
      };
    });
}

/**
 * One honest sentence about the detection cache: fresh, cached (with its age) or stale after a
 * failed refresh. A cached row is never painted as if it had just been probed.
 */
export function presetDetectionLine(response: AgentPresetsResponse): string {
  const detection = response.detection;
  const ttl = Math.round(detection.ttl_ms / 1000);
  if (detection.error !== undefined) {
    const age =
      detection.age_ms === undefined ? "" : ` (rows ${Math.round(detection.age_ms / 1000)} s old)`;
    return `${detection.stale ? "detection stale" : "detection failed"}${age}: ${detection.error}`;
  }
  if (detection.cached && detection.age_ms !== undefined) {
    return `detection cached ${Math.round(detection.age_ms / 1000)} s ago · TTL ${ttl} s · Refresh re-probes PATH`;
  }
  return `detection probed now · cache TTL ${ttl} s`;
}

/** One MCP wiring row (a preset plus its target file and what a write would do). */
export interface McpWiringRow {
  preset: string;
  label: string;
  scope: string;
  /** The file the writer would touch, or the user-level file for a snippet-only row. */
  path?: string;
  /** True when the writer may write this row's file. */
  writable: boolean;
  /** True when the CLI has no MCP client. */
  unsupported: boolean;
  note?: string;
  /** The snippet text (used by the trust dialog and the copy action). */
  content?: string;
}

/** The MCP wiring card: the resolved server plus one row per preset. */
export interface McpWiringModel {
  serverLine: string;
  sourceLine: string;
  rows: McpWiringRow[];
  /** The snippets the panel shows in the "snippet" dialog. */
  snippets: AgentMcpSnippetView[];
}

/** Build the MCP card from the engine snapshot. */
export function mcpWiringModel(response: AgentMcpResponse): McpWiringModel {
  const byPreset = new Map<string, AgentMcpSnippetView>();
  for (const snippet of response.snippets) {
    const existing = byPreset.get(snippet.preset);
    if (existing === undefined || snippet.scope === "project") {
      byPreset.set(snippet.preset, snippet);
    }
  }
  const serverLine = [response.server.program, ...response.server.args].join(" ");
  const envLine = Object.entries(response.server.env)
    .map(([key, value]) => `${key}=${value}`)
    .join(" ");
  const presets: readonly string[] = [
    "claude",
    "codex",
    "opencode",
    "gemini",
    "cursor-agent",
    "aider",
    "omp",
    "custom",
  ];
  const labels: Record<string, string> = {
    claude: "Claude Code",
    codex: "OpenAI Codex CLI",
    opencode: "opencode",
    gemini: "Gemini CLI",
    "cursor-agent": "Cursor Agent CLI",
    aider: "aider",
    omp: "omp",
    custom: "Custom…",
  };
  const rows = presets.map((id): McpWiringRow => {
    const snippet = byPreset.get(id);
    const unsupported = snippet === undefined;
    return {
      preset: id,
      label: labels[id] ?? id,
      scope: snippet?.scope ?? (unsupported ? "none" : "snapshot"),
      ...(snippet?.path === undefined ? {} : { path: snippet.path }),
      writable: snippet?.written === true,
      unsupported,
      ...(unsupported
        ? { note: "no MCP configuration is documented for this preset; copy the generic snippet" }
        : {}),
      ...(snippet === undefined ? {} : { content: snippet.content }),
    };
  });
  return {
    serverLine: envLine.length === 0 ? serverLine : `${serverLine} · ${envLine}`,
    sourceLine: `resolved ${response.server.source}`,
    rows,
    snippets: response.snippets,
  };
}

/** What the trust dialog says before a config write. */
export interface ConfigTrustModel {
  preset: string;
  title: string;
  lines: string[];
  /** The exact file (inside the trusted root) the write targets. */
  target?: string;
  /** Disabled reason when the write is not offered at all. */
  disabledReason?: string;
}

/**
 * The trust dialog's content. It names the exact file and says that the agent already has local
 * privileges: the dialog is about the config write, not about starting the agent.
 */
export function configTrustModel(row: McpWiringRow, workspaceRoot?: string): ConfigTrustModel {
  const title = `Wire ${row.label} to codedon's MCP server`;
  if (row.unsupported || row.path === undefined) {
    return {
      preset: row.preset,
      title,
      lines: [
        row.note ??
          "This CLI has no documented MCP configuration; copy the generic snippet yourself.",
        "Nothing is written by codedon.",
      ],
      disabledReason: "no documented configuration file",
    };
  }
  const target =
    workspaceRoot === undefined ? row.path : `${workspaceRoot.replace(/[/\\]+$/, "")}/${row.path}`;
  if (!row.writable) {
    return {
      preset: row.preset,
      title,
      target,
      lines: [
        "This file is user-level configuration. codedon never writes a home-directory config.",
        "Copy the snippet into that file yourself.",
      ],
      disabledReason: "user-level configuration is snippet-only",
    };
  }
  return {
    preset: row.preset,
    title,
    target,
    lines: [
      `Writes ${row.path} inside the workspace you opened.`,
      "Existing servers and other keys are preserved; the previous bytes are kept as a .bak-<UTC stamp> copy.",
      "The agent already has full local privileges; this write only adds the library tools.",
    ],
  };
}

/** The summary line the review tab paints. */
export function reviewHeadline(response: AgentReviewResponse): string {
  const { summary } = response;
  const branch = summary.branch === undefined ? "detached HEAD" : summary.branch;
  const capped = response.truncated
    ? ` (${response.rows.length} of ${response.total_rows} rows shown)`
    : "";
  return `${summary.total} changed · ${summary.staged} staged · +${summary.insertions} / -${summary.deletions} · ${branch}${capped}`;
}

/** The attribution label for a review row; a row without a link is a manual edit. */
export function attributionLabel(row: AgentReviewRowView): string {
  if (row.agent_session === undefined) {
    return "manual edit";
  }
  return `${row.agent_session_confidence ?? "likely"} · ${row.agent_session_source ?? "session"} · ${row.agent_session}`;
}

/** One review hunk decision: `stage` is accept, `discard` is revert. */
export type ReviewDecision = "stage" | "discard";

/** The button label for a decision. */
export function decisionLabel(decision: ReviewDecision): string {
  return decision === "stage" ? "Accept hunk" : "Revert hunk";
}

/** The audit-operation name the review tab reports after a decision. */
export function decisionVerb(decision: ReviewDecision): string {
  return decision === "stage" ? "accepted" : "reverted";
}

/** What the Changes tab shows after a config write. */
export function configResultModel(response: AgentConfigResponse): {
  headline: string;
  facts: string[];
} {
  if (!response.written) {
    return {
      headline: `${response.preset}: snippet only (nothing written)`,
      facts: [
        response.note ?? "no project-scope configuration file is documented for this preset",
        response.path === undefined ? "generic snippet" : `would go in ${response.path}`,
      ],
    };
  }
  const facts = [
    `wrote ${response.path ?? "the project config"}`,
    response.merged ? "merged beside existing servers" : "created a new project config",
  ];
  if (response.backup !== undefined) facts.push(`backup ${response.backup}`);
  if (response.unchanged) facts.push("the codedon entry already matched");
  return { headline: `${response.preset}: MCP wired`, facts };
}

/** One history row's presentation. */
export interface HistoryRowModel {
  session: string;
  label: string;
  detail: string;
  live: boolean;
  /** True when the protocol resume (`session/load`) is offered. */
  canResume: boolean;
  /** True when the adapter's id is known but the row is live (resume refused). */
  activeReason?: string;
}

/** Build the History rail rows. */
export function historyRows(response: AgentHistoryResponse): HistoryRowModel[] {
  return response.rows.map((row: AgentHistoryRowView) => {
    const stopped = row.last_stop === undefined ? "" : ` · last turn ${row.last_stop}`;
    return {
      session: row.session,
      label: `${row.harness} · ${row.policy}`,
      detail: `${row.state} · ${row.turns} turn(s)${stopped} · ${row.created_at}`,
      live: row.live,
      canResume: row.resumable,
      ...(row.live ? { activeReason: "live in this engine; close it before resuming" } : {}),
    };
  });
}

/**
 * The resume mode offered for a persisted row. `load` is the only default; `replay` is refused by
 * the engine because prompt texts are never persisted.
 */
export function resumeModeFor(row: AgentHistoryRowView): "load" | undefined {
  return row.resumable ? "load" : undefined;
}

/** One adapter row's install action state. */
export interface AdapterRowModel {
  id: string;
  label: string;
  detail: string;
  /** The button label; undefined means no install button (ready/missing npm). */
  action?: "install";
  disabledReason?: string;
  pin: string;
  installHint: string;
}

/** Build the adapter rows from the status snapshot. */
export function adapterRows(response: AgentAdaptersResponse): AdapterRowModel[] {
  return response.adapters.map((adapter: AgentAdapterView) => {
    const detail = adapter.installed
      ? `${adapter.path ?? "installed"}${adapter.version === undefined ? "" : ` · ${adapter.version}`}`
      : response.npm
        ? `not installed · runs ${adapter.install_hint}`
        : "not installed · npm is not on PATH";
    const disabledReason = adapter.installed
      ? "already installed"
      : response.npm
        ? undefined
        : "npm is not on PATH";
    return {
      id: adapter.id,
      label: adapter.name,
      detail,
      pin: adapter.pin,
      installHint: adapter.install_hint,
      ...(disabledReason === undefined ? { action: "install" as const } : { disabledReason }),
    };
  });
}

/** The honest headline for an adapter install **job** (the run is durable, not synchronous). */
export function installJobModel(response: AgentInstallResponse): {
  headline: string;
  facts: string[];
  note: string;
  /** True while the job can still settle (the panel keeps polling). */
  running: boolean;
} {
  const job = response.job;
  const running = job.phase === "queued" || job.phase === "running";
  const settled = job.finished_at === undefined ? "" : ` · finished ${job.finished_at}`;
  const exit = job.exit_code === undefined ? "" : ` · exit ${job.exit_code}`;
  return {
    headline: `${response.adapter} install job ${job.phase}${exit}${settled}`,
    facts: [
      `job ${job.id} · ${job.kind}${job.cancel_requested ? " · cancellation requested" : ""}`,
      `argv ${response.command.join(" ")}`,
      `install dir ${response.install_dir}`,
      ...(job.error === undefined ? [] : [`error ${job.error}`]),
    ],
    note: response.note,
    running,
  };
}

/** The one-line progress text for a durable install job (`running · 4 s · 2 KiB log`). */
export function jobProgressLine(job: {
  phase: string;
  duration_ms?: number | undefined;
  cancel_requested: boolean;
  log: { bytes: number; truncated: boolean };
}): string {
  const seconds = Math.round((job.duration_ms ?? 0) / 100) / 10;
  const cancel = job.cancel_requested ? " · cancelling…" : "";
  const truncated = job.log.truncated ? " · log truncated" : "";
  return `${job.phase} · ${seconds.toFixed(1)} s · ${job.log.bytes} B log${cancel}${truncated}`;
}

/** The receipt-bridge facts; every one is a draft fact, never a verdict. */
export function receiptDraftModel(draft: AgentReceiptDraftView): {
  headline: string;
  facts: string[];
  note: string;
} {
  return {
    headline: `draft · exit ${draft.exit_code} · ${draft.output_bytes} bytes captured`,
    facts: [
      `command ${draft.command}`,
      `cwd ${draft.cwd}`,
      `output SHA-256 ${draft.output_sha256}`,
      ...(draft.output_truncated ? ["the capture was cut at the 1 MiB draft cap"] : []),
    ],
    note: draft.note,
  };
}
