/**
 * The terminal session/tab model (phase B8.2).
 *
 * The durable unit is the `term-<ULID>` session the daemon owns; everything here is presentation:
 * a tab tag (shell / agent / app), the derived status word, the needs-you inbox, the side-tab
 * layout decision and the launcher rows. The rules are pure so the dock, the palette and the
 * Vitest suite exercise the same functions without a DOM or an IPC call.
 *
 * Two honesty rules are encoded here rather than in the component:
 *
 * 1. A status word is either **declared** by the session (OSC 7501, carried by the daemon) or
 *    **derived** from the daemon's facts. `unknown` is a real answer — a session the daemon has no
 *    live process for is never painted as `working`.
 * 2. The inbox only lists sessions that need a human (blocked / needs-you / exited / done), sorted
 *    by urgency; a plain quiet shell is not "needs you", it is just a tab.
 */

/** The launcher tag of a tab. */
export type TerminalKind = "shell" | "agent" | "app";

/** The closed status vocabulary the tab strip, the inbox and the status line paint. */
export type TerminalStatus =
  "starting" | "working" | "waiting" | "attention" | "exited" | "done" | "unknown";

/** Where a status word came from: the session declared it, the host derived it, or the documented
 * fallback attention heuristic guessed it (always labelled `heuristic` in the UI — never a claim of
 * certainty). */
export type TerminalStatusSource = "declared" | "derived" | "heuristic";

/** One session row as the shell's command layer reports it (camelCase Tauri shape). */
export interface TerminalSessionFacts {
  sessionId: string;
  isAlive: boolean;
  state: string;
  exitCode?: number | undefined;
  declaredStatus?: string | undefined;
  statusSource: string;
  cwd?: string | undefined;
  commandLine: string;
  cols: number;
  rows: number;
  focused?: boolean | undefined;
}

/** The status one session is painted with, plus its provenance. */
export interface DerivedStatus {
  status: TerminalStatus;
  source: TerminalStatusSource;
}

/**
 * Derive the status word for one session.
 *
 * Declared status wins when the daemon reports one; the closed vocabulary maps `blocked` → the
 * tab strip's `attention` word (a human is needed) and passes `working`/`idle`/`done` through.
 * Without a declaration the host uses the facts it has: an exited process is `done` with code 0,
 * `exited` otherwise, and a live session with no output timing fact is `starting` — never
 * "working", because the engine has not observed work.
 */
export function statusFromSession(facts: TerminalSessionFacts): DerivedStatus {
  const declared = facts.declaredStatus?.trim().toLowerCase();
  if (declared === "blocked") {
    return { status: "attention", source: "declared" };
  }
  if (declared === "working" || declared === "idle" || declared === "done") {
    if (declared === "idle" && !facts.isAlive) {
      return { status: facts.exitCode === 0 ? "done" : "exited", source: "derived" };
    }
    // The declared `idle` vocabulary is exactly the tab strip's `waiting` (quiet, not finished).
    const status: TerminalStatus = declared === "idle" ? "waiting" : declared;
    return { status, source: "declared" };
  }
  if (!facts.isAlive || facts.state === "exited") {
    return {
      status: facts.exitCode === 0 ? "done" : "exited",
      source: "derived",
    };
  }
  if (facts.state === "running") {
    return { status: "starting", source: "derived" };
  }
  return { status: "unknown", source: "derived" };
}

/** One open tab: a durable session id plus its presentation tag. */
export interface TerminalTabModel {
  tabId: string;
  sessionId: string;
  label: string;
  kind: TerminalKind;
  /** The detected agent preset id (`claude`, `codex`, …) for an agent tab. */
  preset?: string | undefined;
  cwd?: string | undefined;
  /** The launch argv line for the persisted record (never executed here). */
  command?: string | undefined;
  status: TerminalStatus;
  statusSource: TerminalStatusSource;
}

/** A tab's one-line status for the strip (`● working · declared`). */
export function tabStatusLine(tab: TerminalTabModel): string {
  return `${statusWord(tab.status)} · ${tab.statusSource}`;
}

/** The word painted for a status (never a colour-only signal). */
export function statusWord(status: TerminalStatus): string {
  switch (status) {
    case "starting":
      return "starting";
    case "working":
      return "working";
    case "waiting":
      return "waiting";
    case "attention":
      return "needs you";
    case "exited":
      return "exited";
    case "done":
      return "done";
    case "unknown":
      return "unknown";
  }
}

/**
 * The painted word plus its provenance when the provenance changes what the word means: a heuristic
 * `attention` is `needs you (heuristic)` and can never be read as a declared status.
 */
export function statusWordWithSource(status: TerminalStatus, source: TerminalStatusSource): string {
  return source === "heuristic" ? `${statusWord(status)} (heuristic)` : statusWord(status);
}

/** The dot glyph for a status (the word is always also painted beside it). */
export function statusDot(status: TerminalStatus): string {
  switch (status) {
    case "attention":
      return "◆";
    case "exited":
    case "done":
      return "■";
    case "starting":
    case "unknown":
      return "○";
    default:
      return "●";
  }
}

/** One row of the needs-you inbox. */
export interface InboxRow {
  sessionId: string;
  tabId?: string | undefined;
  label: string;
  kind: TerminalKind;
  /** The inbox bucket, in the order the dialog lists them. */
  bucket: "blocked" | "needs-you" | "exited" | "done";
  status: TerminalStatus;
  statusSource: TerminalStatusSource;
  /** True when the session has no open tab (the row offers Reattach). */
  unopened: boolean;
}

const BUCKET_ORDER: Record<InboxRow["bucket"], number> = {
  blocked: 0,
  "needs-you": 1,
  exited: 2,
  done: 3,
};

/**
 * Build the needs-you inbox from the open tabs plus the daemon's unopened sessions.
 *
 * Open tabs are passed first so their labels/kind are authoritative; a daemon row with no tab is
 * reported with `unopened:true` (the dialog's Reattach action). Only the four "a human is wanted"
 * states appear: a quiet shell is a tab, not an inbox row. Rows are sorted by bucket, then by the
 * label so the order is stable in tests.
 */
export function inboxRows(
  tabs: readonly TerminalTabModel[],
  daemonRows: readonly TerminalSessionFacts[] = [],
): InboxRow[] {
  const rows: InboxRow[] = [];
  const seen = new Set<string>();
  for (const tab of tabs) {
    seen.add(tab.sessionId);
    const bucket = bucketFor(tab.status);
    if (bucket === null) continue;
    rows.push({
      sessionId: tab.sessionId,
      tabId: tab.tabId,
      label: tab.label,
      kind: tab.kind,
      bucket,
      status: tab.status,
      statusSource: tab.statusSource,
      unopened: false,
    });
  }
  for (const facts of daemonRows) {
    if (seen.has(facts.sessionId)) continue;
    const derived = statusFromSession(facts);
    const bucket = bucketFor(derived.status);
    if (bucket === null) continue;
    rows.push({
      sessionId: facts.sessionId,
      label: defaultLabel(facts.commandLine, facts.cwd),
      kind: "shell",
      bucket,
      status: derived.status,
      statusSource: derived.source,
      unopened: true,
    });
  }
  rows.sort((left, right) => {
    const byBucket = BUCKET_ORDER[left.bucket] - BUCKET_ORDER[right.bucket];
    if (byBucket !== 0) return byBucket;
    return left.label.localeCompare(right.label);
  });
  return rows;
}

function bucketFor(status: TerminalStatus): InboxRow["bucket"] | null {
  switch (status) {
    case "attention":
      return "blocked";
    case "waiting":
      return "needs-you";
    case "exited":
      return "exited";
    case "done":
      return "done";
    default:
      return null;
  }
}

/** The badge only counts rows a human must act on (blocked + needs-you), never completions. */
export function inboxNeedsHuman(rows: readonly InboxRow[]): number {
  return rows.filter((row) => row.bucket === "blocked" || row.bucket === "needs-you").length;
}

/** The tab badge text (`2 need you`) or `null` when nothing needs a human. */
export function inboxBadge(rows: readonly InboxRow[]): string | null {
  const count = inboxNeedsHuman(rows);
  if (count === 0) return null;
  return `${count} need you`;
}

/** The next agent/app tab whose status is `attention`, wrapping; `null` when there is none. */
export function nextAttentionTab(
  tabs: readonly TerminalTabModel[],
  activeTabId: string | null,
): string | null {
  const candidates = tabs.filter((tab) => tab.kind !== "shell" && tab.status === "attention");
  if (candidates.length === 0) return null;
  const activeIndex =
    activeTabId === null ? -1 : candidates.findIndex((tab) => tab.tabId === activeTabId);
  return candidates[(activeIndex + 1) % candidates.length]?.tabId ?? null;
}

/** The tab a keyboard target selects, or `null` for an out-of-range chord. */
export function tabForKey(tabs: readonly TerminalTabModel[], key: string): string | null {
  const match = /^(?:Digit|Numpad)?([1-9])$/.exec(key.replace(/^Alt\+/, ""));
  if (!match || match[1] === undefined) return null;
  const index = Number.parseInt(match[1], 10) - 1;
  return tabs[index]?.tabId ?? null;
}

/** The side-list layout decision. */
export type TabLayout = "horizontal" | "vertical";

/** The narrow-panel threshold the old panel used for the automatic side list. */
export const SIDE_LIST_MIN_TABS = 7;
/** The width below which the automatic layout prefers the side list. */
export const SIDE_LIST_NARROW_PX = 720;

/**
 * Resolve the tab layout: an explicit preference always wins; `auto` paints the vertical side list
 * at 7+ tabs or in a panel narrower than 720 px. Zero/NaN widths are "not measured yet" and stay
 * horizontal, so the first frame does not flip.
 */
export function resolveTabLayout(
  tabCount: number,
  panelWidth: number,
  preference: TabLayout | "auto",
): TabLayout {
  if (preference !== "auto") return preference;
  if (tabCount >= SIDE_LIST_MIN_TABS) return "vertical";
  if (Number.isFinite(panelWidth) && panelWidth > 0 && panelWidth < SIDE_LIST_NARROW_PX) {
    return "vertical";
  }
  return "horizontal";
}

/** A row of the vertical side list. */
export interface SideTabRow {
  tabId: string;
  label: string;
  kind: TerminalKind;
  dot: string;
  status: TerminalStatus;
  statusSource: TerminalStatusSource;
  active: boolean;
}

/** The side list's rows (the horizontal strip paints the same tabs itself). */
export function sideTabRows(
  tabs: readonly TerminalTabModel[],
  activeTabId: string | null,
): SideTabRow[] {
  return tabs.map((tab) => ({
    tabId: tab.tabId,
    label: tab.label,
    kind: tab.kind,
    dot: statusDot(tab.status),
    status: tab.status,
    statusSource: tab.statusSource,
    active: tab.tabId === activeTabId,
  }));
}

/**
 * The tab an `Alt+Shift+↑/↓` chord selects in the vertical side list, wrapping at the ends.
 *
 * The chord is deliberately **not** `Alt+1…9` (those keep selecting by position); it steps one row
 * at a time, which is what the old panel's side-list navigation did. `null` means there is no list
 * to move in — the caller leaves the key to the terminal.
 */
export function sideListTarget(
  tabs: readonly TerminalTabModel[],
  activeTabId: string | null,
  direction: "up" | "down",
): string | null {
  if (tabs.length === 0) return null;
  const current = tabs.findIndex((tab) => tab.tabId === activeTabId);
  const step = direction === "up" ? -1 : 1;
  const next =
    current < 0 ? (step > 0 ? 0 : tabs.length - 1) : (current + step + tabs.length) % tabs.length;
  return tabs[next]?.tabId ?? null;
}

/** The accessible name of one side-list row: label, kind and the status **word** (plus `heuristic`
 * when the word came from the documented fallback heuristic, never a certainty). */
export function sideTabAccessibleName(row: SideTabRow): string {
  const source = row.statusSource === "heuristic" ? " (heuristic)" : "";
  return `${row.label} (${row.kind}) — ${statusWord(row.status)}${source}${row.active ? ", active" : ""}`;
}

/** One raised notification for an unfocused agent/app tab. */
export interface UnfocusedNotice {
  /** The dedupe key: one notice per tab and status kind. */
  key: string;
  title: string;
  line: string;
}

/**
 * The notice an agent/app tab raises while it is **not** the active tab: `attention` (needs you) or a
 * finished (`exited`/`done`) run. A shell tab is quiet; the active tab is in front of the user. The
 * key dedupes the raise so a polling status cannot produce a toast storm.
 *
 * A `heuristic` status (the in-process fallback's documented attention rule) uses the same key and
 * the same single notification path as a declared status — the notice line says `(heuristic)` so the
 * two can never be confused, and no second toast mechanism exists.
 */
export function unfocusedNotice(
  tab: TerminalTabModel,
  activeTabId: string | null,
): UnfocusedNotice | null {
  if (tab.kind === "shell" || tab.tabId === activeTabId) return null;
  const raised = tab.status === "attention" || tab.status === "exited" || tab.status === "done";
  if (!raised) return null;
  const heuristic = tab.statusSource === "heuristic" ? " (heuristic)" : "";
  return {
    key: `${tab.tabId}:${tab.status}`,
    title: tab.status === "attention" ? "Agent needs you" : "Terminal finished",
    line: `${tab.label}: ${statusWord(tab.status)}${heuristic}`,
  };
}

/** One TUI app the launcher offers (probed on PATH by the engine's tool detection). */
export interface TuiApp {
  id: string;
  label: string;
  command: string;
}

/** The TUI-app catalogue the launcher lists; a missing program is still listed (a launcher row,
 * not an error) because the user may install it. */
export const TUI_APP_CATALOGUE: readonly TuiApp[] = [
  { id: "lazygit", label: "lazygit", command: "lazygit" },
  { id: "tig", label: "tig", command: "tig" },
  { id: "htop", label: "htop", command: "htop" },
  { id: "btop", label: "btop", command: "btop" },
  { id: "ncdu", label: "ncdu", command: "ncdu" },
  { id: "vim", label: "vim", command: "vim" },
  { id: "tmux", label: "tmux", command: "tmux" },
  { id: "yazi", label: "yazi", command: "yazi" },
  { id: "ranger", label: "ranger", command: "ranger" },
];

/** One row of the launcher menu, in groups. */
export interface LauncherRow {
  group: "shell" | "agents" | "apps" | "recent" | "custom";
  id: string;
  label: string;
  /** The argv the row launches (never a shell string: the daemon execs this array verbatim). */
  argv: string[];
  kind: TerminalKind;
  preset?: string | undefined;
  /** A missing agent CLI is listed with this reason and its action is disabled. */
  disabledReason?: string | undefined;
  detail?: string | undefined;
}

/** The detected-agent row shape the engine's `agent_harnesses` command reports. */
export interface HarnessRow {
  id: string;
  detected: boolean;
  adapter_path?: string | undefined;
  cli_version?: string | undefined;
  version_timeout?: boolean | undefined;
  detail?: string | undefined;
}

/**
 * Build the launcher rows: the platform shell, the detected coding agents (a missing CLI stays
 * listed with its reason), the TUI catalogue, the caller's recent sessions and the two custom rows.
 *
 * The argv arrays are the whole contract: an agent preset launches its program with no invented
 * flags (the old docs' rule), a TUI app launches its command, and `custom` is always empty — the
 * dialog asks for the argv instead of guessing one.
 */
export function launcherRows(
  harnesses: readonly HarnessRow[],
  recent: readonly { label: string; argv: string[]; kind: TerminalKind }[] = [],
): LauncherRow[] {
  const rows: LauncherRow[] = [
    {
      group: "shell",
      id: "shell",
      label: "New terminal",
      argv: [],
      kind: "shell",
      detail: "The platform shell in the active workspace folder",
    },
  ];
  for (const harness of harnesses) {
    const detected = harness.detected;
    rows.push({
      group: "agents",
      id: `agent:${harness.id}`,
      label: agentLabel(harness.id),
      argv: [harness.adapter_path ?? harness.id],
      kind: "agent",
      preset: harness.id,
      ...(detected
        ? {
            detail:
              harness.version_timeout === true
                ? "version timed out"
                : (harness.cli_version ?? "detected"),
          }
        : { disabledReason: "not installed" }),
    });
  }
  for (const app of TUI_APP_CATALOGUE) {
    rows.push({
      group: "apps",
      id: `app:${app.id}`,
      label: app.label,
      argv: [app.command],
      kind: "app",
      preset: app.id,
    });
  }
  for (const [index, session] of recent.entries()) {
    rows.push({
      group: "recent",
      id: `recent:${index}`,
      label: session.label,
      argv: session.argv,
      kind: session.kind,
    });
  }
  rows.push(
    {
      group: "custom",
      id: "custom:argv",
      label: "Custom argv…",
      argv: [],
      kind: "shell",
      detail: "Type the whole argv; each value is one argument, no shell",
    },
    {
      group: "custom",
      id: "custom:shell",
      label: "Custom shell…",
      argv: [],
      kind: "shell",
      detail: "Type a command line the platform shell will run",
    },
  );
  return rows;
}

const AGENT_LABELS: Record<string, string> = {
  claude: "Claude Code",
  "claude-code": "Claude Code",
  codex: "OpenAI Codex CLI",
  "codex-cli": "OpenAI Codex CLI",
  opencode: "opencode",
  gemini: "Gemini CLI",
  "gemini-cli": "Gemini CLI",
  aider: "aider",
  "cursor-agent": "Cursor Agent CLI",
  omp: "omp",
  custom: "Custom…",
};

/** The display label for a detected agent preset (falls back to the id). */
export function agentLabel(preset: string): string {
  return AGENT_LABELS[preset] ?? preset;
}

/**
 * One row of the terminal-agent catalogue the launcher renders (phase B8.8).
 *
 * This is the engine's `GET /v1/agents/presets` projection, not the ACP harness registry: a
 * terminal preset launches the interactive CLI (`claude`), while the ACP harness row names the
 * adapter binary (`claude-code-acp`). The launcher must not substitute one for the other.
 */
export interface PresetLaunchRow {
  id: string;
  label: string;
  program: string;
  /** The resolved absolute shim path, when detected. */
  path?: string | undefined;
  detected: boolean;
  version?: string | undefined;
  versionTimeout: boolean;
  argsDefault: string[];
  /** The engine-computed **exact** launch argv (shim + documented MCP injection when wired). */
  launchArgv?: string[] | undefined;
  /** True when the project `.mcp.json` exists, parses and carries the codedon entry. */
  mcpWired: boolean;
  /** The project config file the injection points at, when wired. */
  mcpConfigFile?: string | undefined;
  resumeArgv: string[];
  resumeMode: string;
}

/**
 * Build the launcher's agent rows from the preset catalogue.
 *
 * The argv arrives from the engine as the exact launch argv (program/shim, plus the documented
 * `--mcp-config <abs>` injection for Claude Code when the project file is actually wired). Nothing
 * is invented here: a CLI with no documented resume keeps a disabled resume row and the reason is
 * the engine's sentence, not a guess.
 */
export function presetLauncherRows(
  presets: readonly PresetLaunchRow[],
  recent: readonly { label: string; argv: string[]; kind: TerminalKind }[] = [],
): LauncherRow[] {
  const rows: LauncherRow[] = [
    {
      group: "shell",
      id: "shell",
      label: "New terminal",
      argv: [],
      kind: "shell",
      detail: "The platform shell in the active workspace folder",
    },
  ];
  for (const preset of presets) {
    const program = preset.path ?? preset.program;
    const exact = preset.launchArgv ?? [];
    const argv = exact.length > 0 ? [...exact] : [program, ...preset.argsDefault];
    const detail = preset.detected
      ? preset.versionTimeout
        ? "version timed out"
        : (preset.version ?? "detected")
      : undefined;
    const wired =
      preset.mcpWired && exact.length > 0
        ? `MCP ${preset.mcpConfigFile ?? ".mcp.json"} wired`
        : undefined;
    rows.push({
      group: "agents",
      id: `agent:${preset.id}`,
      label: preset.label,
      argv,
      kind: "agent",
      preset: preset.id,
      ...(detail === undefined
        ? {}
        : { detail: wired === undefined ? detail : `${detail} · ${wired}` }),
      ...(preset.detected ? {} : { disabledReason: "not installed" }),
    });
  }
  for (const app of TUI_APP_CATALOGUE) {
    rows.push({
      group: "apps",
      id: `app:${app.id}`,
      label: app.label,
      argv: [app.command],
      kind: "app",
      preset: app.id,
    });
  }
  for (const [index, session] of recent.entries()) {
    rows.push({
      group: "recent",
      id: `recent:${index}`,
      label: session.label,
      argv: session.argv,
      kind: session.kind,
    });
  }
  rows.push(
    {
      group: "custom",
      id: "custom:argv",
      label: "Custom argv…",
      argv: [],
      kind: "shell",
      detail: "Type the whole argv; each value is one argument, no shell",
    },
    {
      group: "custom",
      id: "custom:shell",
      label: "Custom shell…",
      argv: [],
      kind: "shell",
      detail: "Type a command line the platform shell will run",
    },
  );
  return rows;
}

/** The queued launch line for a preset resume (`claude --resume`), when documented. */
export function presetResumeRow(preset: PresetLaunchRow): LauncherRow | undefined {
  if (preset.resumeMode === "none" || preset.resumeArgv.length === 0) return undefined;
  const program = preset.path ?? preset.program;
  return {
    group: "agents",
    id: `resume:${preset.id}`,
    label: `Resume ${preset.label}`,
    argv: [program, ...preset.resumeArgv],
    kind: "agent",
    preset: preset.id,
    detail: `documented resume: ${preset.resumeArgv.join(" ")}`,
  };
}

/** The resume support rule: only the CLIs that document a resume flag are offered Resume. */
const RESUME_PRESETS: Record<string, { argv: string[]; reason: string }> = {
  claude: { argv: ["--resume"], reason: "claude documents --resume" },
  codex: { argv: ["resume"], reason: "codex documents `codex resume`" },
  opencode: { argv: ["--continue"], reason: "opencode documents --continue" },
};

/** Does this agent preset document a resume path? */
export function resumeSupport(preset: string): {
  supported: boolean;
  argv: string[];
  reason: string;
} {
  const documented = RESUME_PRESETS[preset];
  if (documented === undefined) {
    return {
      supported: false,
      argv: [],
      reason: "this CLI documents no resume flag; Relaunch starts a fresh session",
    };
  }
  return { supported: true, argv: documented.argv, reason: documented.reason };
}

/** The `command · folder` default label for a pane (used when no rename is set). */
export function defaultLabel(commandLine: string, cwd?: string | undefined): string {
  const command = commandLine.trim().split(/\s+/)[0] ?? "";
  const folder =
    cwd
      ?.replace(/[\\/]+$/, "")
      .split(/[\\/]/)
      .pop() ?? "";
  if (command !== "" && folder !== "") return `${command} · ${folder}`;
  if (command !== "") return command;
  if (folder !== "") return folder;
  return "terminal";
}

/** One launcher "recent sessions" row read from the persisted layout. */
export function recentLauncherRows(
  layoutTabs: readonly {
    label: string;
    kind: TerminalKind;
    argv?: string[] | undefined;
    command?: string | undefined;
  }[],
): { label: string; argv: string[]; kind: TerminalKind }[] {
  return layoutTabs.slice(0, 5).map((tab) => ({
    label: tab.label,
    // The persisted argv is the verbatim launch array; the command string is only the legacy
    // fallback for records written before argv was persisted.
    argv:
      tab.argv !== undefined && tab.argv.length > 0
        ? [...tab.argv]
        : (tab.command ?? "").split(/\s+/).filter(Boolean),
    kind: tab.kind,
  }));
}

/** One pane's diagnostics line facts (renderer, throughput, exit state). */
export interface PaneStatus {
  sessionId: string;
  renderer: "webgl" | "dom" | "text";
  screenReaderMode: boolean;
  bytesPerSecond: number;
  exited: boolean;
  exitCode?: number | undefined;
  message?: string | undefined;
}

/** The one-line diagnostics text (`webgl renderer · 12 B/s · running`). */
export function paneStatusLine(status: PaneStatus | undefined): string {
  if (status === undefined) return "connecting…";
  const renderer = status.renderer === "text" ? "text fallback" : `${status.renderer} renderer`;
  const exit = status.exited ? ` · exit ${status.exitCode ?? "unknown"}` : "";
  return `${renderer} · ${status.bytesPerSecond.toFixed(0)} B/s · ${status.message ?? "running"}${exit}`;
}
