/**
 * Schema revision 25 fixtures shared by the component tests and the Playwright bridge: the
 * `/v1/engine` detail probe and the offline Help catalog. Pure data (no command client imports), so
 * the e2e project's typecheck can import it without pulling the app test double into that project.
 */
import type { EngineDetailResponse } from "../lib/api/generated/EngineDetailResponse";
import type { HelpIndexResponse } from "../lib/api/generated/HelpIndexResponse";
import type { HelpTopicResponse } from "../lib/api/generated/HelpTopicResponse";
import type { HelpTopicSummaryView } from "../lib/api/generated/HelpTopicSummaryView";

/** The `engine_info` fixture (the `/v1/engine` shape). */
export const ENGINE_DETAIL: EngineDetailResponse = {
  ok: true,
  state: "ready",
  contract: { version: "v1", schema_revision: 25 },
  version: "0.1.0",
  build: {
    package: "codedond",
    profile: "release",
    target_os: "windows",
    target_arch: "x86_64",
    commit: "5ffc4b0",
  },
  data_dir: "C:/Users/Dev/AppData/Local/codedon",
  pid: 4242,
  started_at: "2026-12-02T11:41:42.123Z",
  uptime_ms: 1_500,
  limits: {
    request: {
      body_bytes: 16_777_216,
      write_body_bytes: 4_194_304,
      document_body_bytes: 100_663_296,
      body_deadline_ms: 30_000,
    },
    workspace: {
      max_registered: 64,
      max_open: 8,
      fs_write_bytes: 1_048_576,
      fs_read_default_bytes: 1_048_576,
      fs_read_max_bytes: 4_194_304,
      fs_list_default_entries: 1_000,
      fs_list_max_entries: 5_000,
    },
    jobs: {
      max_running: 4,
      max_running_checks: 2,
      max_page: 500,
      log_cap_bytes: 500_000,
      retention_rows: 200,
      task_timeout_s: 1_800,
      check_timeout_s: 600,
    },
    agents: {
      sessions_per_workspace: 4,
      turn_clock_s: 1_800,
      pending_permission_deadline_s: 600,
      queue_max: 50,
      queued_chars_max: 32_000,
      direct_chars_max: 100_000,
      stage_max_files: 50_000,
      stage_max_bytes: 209_715_200,
    },
    events: {
      ring_entries: 4_096,
      ring_bytes: 33_554_432,
      max_frame_bytes: 65_536,
      max_subscribers: 8,
    },
  },
};

/** The nine-topic Help catalog rows (reading order). */
export const HELP_TOPICS: HelpTopicSummaryView[] = [
  {
    id: "keyboard",
    title: "Keyboard",
    summary: "The command, keybinding and palette model.",
    tags: ["keys", "palette", "commands", "shortcuts"],
    body_bytes: 4_096,
  },
  {
    id: "terminal",
    title: "Terminal",
    summary: "The durable terminal dock, the daemon fallback and agent terminal control.",
    tags: ["terminal", "sessions", "daemon"],
    body_bytes: 4_240,
  },
  {
    id: "agents",
    title: "Agents",
    summary: "ACP sessions, the prompt queue, permissions, review and staging.",
    tags: ["agents", "acp", "sessions", "review"],
    body_bytes: 4_562,
  },
  {
    id: "receipts",
    title: "Receipts",
    summary: "Claims, evidence, verdicts, collection and export.",
    tags: ["receipts", "evidence", "verification"],
    body_bytes: 4_340,
  },
  {
    id: "library",
    title: "Library",
    summary: "The scrap catalogue: search, records, copy/scaffold/vend and verification.",
    tags: ["library", "catalogue", "records"],
    body_bytes: 4_180,
  },
  {
    id: "projects",
    title: "Projects",
    summary: "Projects, artifacts, clones and scrapbooks.",
    tags: ["projects", "clones", "scrapbooks"],
    body_bytes: 3_920,
  },
  {
    id: "search",
    title: "Search",
    summary: "Quick open, the code index, symbol search, replace and the bounded regex scan.",
    tags: ["search", "index", "symbols", "replace"],
    body_bytes: 3_760,
  },
  {
    id: "debug",
    title: "Debug",
    summary: "DAP adapters, launch/attach, breakpoints, variables and stepping.",
    tags: ["debug", "dap", "breakpoints"],
    body_bytes: 4_010,
  },
  {
    id: "computer",
    title: "Computer",
    summary: "Desktop observation and control: windows, accessibility tree, screenshots, actions.",
    tags: ["computer", "desktop", "accessibility", "inspect"],
    body_bytes: 3_320,
  },
];

/** The `help_topic` fixture for the Terminal topic (a real body subset with every block kind). */
export const HELP_TERMINAL: HelpTopicResponse = {
  ok: true,
  topic: HELP_TOPICS[1]!,
  body: [
    "# Terminal",
    "",
    "The terminal is a **durable** session owned by `codedon-terminald`.",
    "",
    "## The dock",
    "",
    "- **New terminal** — a shell session in the workspace",
    "- **Agents** — the detected agent CLIs",
    "",
    "| chord | action |",
    "| --- | --- |",
    "| `Alt+1…9` | select a terminal tab |",
  ].join("\n"),
  source: "docs/help/terminal.md",
};

/** The `help_index` fixture (the full catalog, reading order). */
export const HELP_INDEX: HelpIndexResponse = {
  ok: true,
  count: HELP_TOPICS.length,
  topics: HELP_TOPICS,
};
