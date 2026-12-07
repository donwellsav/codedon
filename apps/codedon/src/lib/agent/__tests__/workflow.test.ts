/**
 * The B8.8 workflow view-model tests: presets, MCP wiring, review/hunks, history/resume, adapter
 * install and the receipt bridge. Every fixture is contract-shaped (the same JSON the engine sends),
 * so a wire rename is a failing test rather than a silently undefined field.
 */
import { describe, expect, it } from "vitest";

import type {
  AgentAdaptersResponse,
  AgentConfigResponse,
  AgentHistoryResponse,
  AgentInstallResponse,
  AgentMcpResponse,
  AgentPresetsResponse,
  AgentReceiptDraftView,
  AgentReviewResponse,
} from "../wire";
import {
  AGENT_TABS,
  adapterRows,
  argvLine,
  attributionLabel,
  configResultModel,
  configTrustModel,
  decisionLabel,
  decisionVerb,
  historyRows,
  installJobModel,
  jobProgressLine,
  mcpWiringModel,
  presetDetectionLine,
  presetLaunchLine,
  presetResumeLine,
  presetRows,
  receiptDraftModel,
  resumeModeFor,
  reviewHeadline,
  shellQuote,
} from "../workflow";

const presets: AgentPresetsResponse = {
  detection: { cached: false, age_ms: 0, ttl_ms: 60_000, stale: false },
  presets: [
    {
      id: "claude",
      name: "Claude Code",
      program: "claude",
      detected: true,
      path: "C:/tools/claude.cmd",
      version: "2.1.290",
      version_timeout: false,
      args_default: [],
      docs: "https://docs.anthropic.com",
      tui: true,
      mcp: {
        supported: true,
        kind: "json_mcp_servers",
        scope: "project",
        file: ".mcp.json",
        global_file: "~/.claude.json",
        launch_args: ["--mcp-config"],
        note: "project file is auto-discovered",
      },
      resume: { mode: "flag", argv: ["--resume"] },
      launch_argv: ["C:/tools/claude.cmd"],
      mcp_config_file: ".mcp.json",
      mcp_wired: false,
    },
    {
      id: "aider",
      name: "aider",
      program: "aider",
      detected: false,
      version_timeout: false,
      args_default: [],
      docs: "https://aider.chat",
      tui: true,
      mcp: {
        supported: false,
        kind: "none",
        scope: "none",
        launch_args: [],
        note: "no MCP client",
      },
      resume: { mode: "none", argv: [], reason: "no documented resume" },
      launch_argv: ["aider"],
      mcp_wired: false,
    },
    {
      id: "custom",
      name: "Custom…",
      program: "",
      detected: false,
      version_timeout: false,
      args_default: [],
      docs: "",
      tui: true,
      mcp: { supported: false, kind: "generic", scope: "generic", launch_args: [] },
      resume: { mode: "none", argv: [] },
      launch_argv: [],
      mcp_wired: false,
    },
  ],
};

const mcp: AgentMcpResponse = {
  server: {
    program: "C:/codedon/codedon-mcp.exe",
    args: [],
    env: {
      CODEDON_ENGINE_URL: "http://127.0.0.1:7777",
      CODEDON_ENGINE_TOKEN_FILE: "C:/data/engine.token",
    },
    source: "installed",
  },
  snippets: [
    {
      preset: "claude",
      format: "json",
      scope: "project",
      path: ".mcp.json",
      content: '{"mcpServers":{"codedon":{}}}',
      written: true,
    },
    {
      preset: "claude",
      format: "json",
      scope: "global",
      path: "~/.claude.json",
      content: '{"mcpServers":{"codedon":{}}}',
      written: false,
    },
    {
      preset: "codex",
      format: "toml",
      scope: "global",
      path: "~/.codex/config.toml",
      content: "[mcp_servers.codedon]",
      written: false,
    },
    {
      preset: "opencode",
      format: "json",
      scope: "project",
      path: "opencode.json",
      content: '{"mcp":{"codedon":{}}}',
      written: true,
    },
    {
      preset: "generic",
      format: "json",
      scope: "generic",
      content: '{"mcpServers":{"codedon":{}}}',
      written: false,
    },
  ],
};

const review: AgentReviewResponse = {
  workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
  summary: {
    branch: "main",
    total: 3,
    staged: 1,
    unstaged: 2,
    insertions: 12,
    deletions: 4,
    check_hint: "cargo check",
  },
  rows: [
    {
      path: "src/lib.rs",
      status: "modified",
      staged: false,
      added: 10,
      removed: 3,
      agent_session: "sess-0192f3c4a5b67c8d9e0fa1b2c3d4e5f7",
      agent_session_confidence: "confirmed",
      agent_session_source: "fs_write",
    },
    { path: "README.md", status: "untracked", staged: false, added: 2, removed: 1 },
  ],
  total_rows: 3,
  truncated: false,
  attribution_note: "a heuristic, not proof",
  generated_at: "2026-12-02T12:00:00.000Z",
};

const adapters: AgentAdaptersResponse = {
  adapters: [
    {
      id: "claude-code-acp",
      name: "Claude Code ACP",
      package: "@zed-industries/claude-code-acp",
      pin: "@zed-industries/claude-code-acp@0.16.2",
      installed: true,
      path: "C:/ws/tools/acp/node_modules/.bin/claude-code-acp.cmd",
      version: "0.16.2",
      install_hint: "npm i -D @zed-industries/claude-code-acp@0.16.2",
      docs: "https://github.com/zed-industries/claude-code-acp",
    },
    {
      id: "codex-acp",
      name: "Codex ACP",
      package: "@zed-industries/codex-acp",
      pin: "@zed-industries/codex-acp@0.16.0",
      installed: false,
      install_hint: "npm i -D @zed-industries/codex-acp@0.16.0",
      docs: "https://github.com/zed-industries/codex-acp",
    },
  ],
  npm: true,
  install_dir: "C:/ws/tools/acp",
  note: "the adapter is the agent vendor's package",
};

const history: AgentHistoryResponse = {
  rows: [
    {
      session: "sess-0192f3c4a5b67c8d9e0fa1b2c3d4e5f7",
      workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
      harness: "claude-code",
      adapter: "claude-code-acp@0.16.2",
      policy: "workspace-write",
      root: "C:/ws",
      state: "closed",
      created_at: "2026-12-02T11:00:00.000Z",
      updated_at: "2026-12-02T12:00:00.000Z",
      turns: 4,
      last_stop: "end_turn",
      acp_session: "acp-1",
      live: false,
      resumable: true,
    },
    {
      session: "sess-0192f3c4a5b67c8d9e0fa1b2c3d4e5f8",
      harness: "codex",
      adapter: "codex-acp",
      policy: "full",
      root: "C:/ws",
      state: "prompting",
      created_at: "2026-12-02T12:30:00.000Z",
      updated_at: "2026-12-02T12:31:00.000Z",
      turns: 1,
      live: true,
      resumable: false,
    },
  ],
  live: 1,
};

const install: AgentInstallResponse = {
  adapter: "codex-acp",
  job: {
    id: "job-0192f3c4a5b67c8d9e0fa1b2c3d4e5fc",
    kind: "adapter_install",
    phase: "running",
    cancel_requested: false,
    argv: ["npm.cmd", "install", "--prefix", "C:/ws/tools/acp"],
    argv_redacted: false,
    cwd: "workspace:ws-1",
    env_names: [],
    created_at: "2026-12-03T11:41:42.000Z",
    started_at: "2026-12-03T11:41:42.000Z",
    duration_ms: 1200,
    retryable: false,
    log: { path: "C:/data/logs/jobs/install.log", bytes: 128, truncated: false },
  },
  command: ["npm.cmd", "install", "--prefix", "C:/ws/tools/acp", "--no-audit", "--no-fund"],
  install_dir: "C:/ws/tools/acp",
  npm: true,
  note: "the adapter is the agent vendor's package; the durable job's log is its stdout/stderr",
};

const draft: AgentReceiptDraftView = {
  status: "draft",
  verified: false,
  command: "claude --resume",
  cwd: "C:/ws",
  exit_code: 0,
  output_sha256: "a".repeat(64),
  output_bytes: 42,
  output_truncated: false,
  note: "not a receipt",
};

const config: AgentConfigResponse = {
  preset: "claude",
  scope: "project",
  written: true,
  path: "C:/ws/.mcp.json",
  backup: "C:/ws/.mcp.json.bak-20261202T120000Z",
  merged: true,
  unchanged: false,
  content: '{"mcpServers":{"codedon":{}}}',
  format: "json",
};

describe("agent tabs", () => {
  it("names the reference tabs plus the action evidence rail", () => {
    expect(AGENT_TABS.map((tab) => tab.id)).toEqual([
      "chat",
      "plan",
      "context",
      "evidence",
      "policy",
      "review",
      "changes",
    ]);
    expect(AGENT_TABS.map((tab) => tab.label)).toEqual([
      "Chat",
      "Plan",
      "Context",
      "Evidence",
      "Policy",
      "Review",
      "Changes",
    ]);
  });
});

describe("presets and launch lines", () => {
  it("quotes argv values so a path with a space stays one argument", () => {
    expect(shellQuote("C:/Program Files/cli.exe")).toBe('"C:/Program Files/cli.exe"');
    expect(shellQuote("plain")).toBe("plain");
    expect(argvLine(["claude", "--resume"])).toBe("claude --resume");
  });

  it("builds launch lines from the detected path and the documented resume argv", () => {
    const claude = presets.presets[0]!;
    expect(presetLaunchLine(claude)).toBe("C:/tools/claude.cmd");
    expect(presetResumeLine(claude)).toBe("C:/tools/claude.cmd --resume");
  });

  it("does not invent a resume where none is documented", () => {
    const aider = presets.presets[1]!;
    expect(presetLaunchLine(aider)).toBe("aider");
    expect(presetResumeLine(aider)).toBeUndefined();
  });

  it("never offers custom and marks a missing CLI with its reason", () => {
    const rows = presetRows(presets);
    expect(rows.map((row) => row.id)).toEqual(["claude", "aider"]);
    expect(rows[0]?.detected).toBe(true);
    expect(rows[0]?.resumeCommand).toBe("C:/tools/claude.cmd --resume");
    expect(rows[1]?.disabledReason).toBe("not installed");
    expect(rows[1]?.resumeCommand).toBeUndefined();
  });

  it("runs the engine's exact launch argv, including the one documented MCP injection", () => {
    const wired: AgentPresetsResponse = {
      ...presets,
      presets: presets.presets.map((preset) =>
        preset.id === "claude"
          ? {
              ...preset,
              launch_argv: ["C:/tools/claude.cmd", "--mcp-config", "C:/ws/.mcp.json"],
              mcp_wired: true,
              mcp_config_file: ".mcp.json",
            }
          : preset,
      ),
    };
    expect(presetLaunchLine(wired.presets[0]!)).toBe(
      "C:/tools/claude.cmd --mcp-config C:/ws/.mcp.json",
    );
    expect(presetRows(wired)[0]?.wiredNote).toContain("MCP: .mcp.json is wired");
    // A preset with no documented launch flag never gains one, even when a file exists.
    expect(presetRows(wired)[1]?.wiredNote).toBeUndefined();
  });

  it("says whether detection was fresh, cached or stale, never pretending", () => {
    expect(presetDetectionLine(presets)).toContain("probed now");
    expect(
      presetDetectionLine({
        ...presets,
        detection: { cached: true, age_ms: 12_000, ttl_ms: 60_000, stale: false },
      }),
    ).toContain("cached 12 s ago");
    expect(
      presetDetectionLine({
        ...presets,
        detection: {
          cached: true,
          age_ms: 90_000,
          ttl_ms: 60_000,
          stale: true,
          error: "the preset detection probe failed",
        },
      }),
    ).toContain("detection stale");
  });
});

describe("MCP wiring", () => {
  it("lists every preset and marks project rows writable", () => {
    const model = mcpWiringModel(mcp);
    expect(model.rows.map((row) => row.preset)).toContain("claude");
    expect(model.rows.map((row) => row.preset)).toContain("aider");
    const claude = model.rows.find((row) => row.preset === "claude");
    expect(claude?.writable).toBe(true);
    expect(claude?.path).toBe(".mcp.json");
    expect(model.serverLine).toContain("CODEDON_ENGINE_URL=http://127.0.0.1:7777");
  });

  it("marks unsupported CLIs read-only and says so", () => {
    const model = mcpWiringModel(mcp);
    const aider = model.rows.find((row) => row.preset === "aider");
    expect(aider?.unsupported).toBe(true);
    expect(aider?.writable).toBe(false);
  });

  it("the trust dialog names the exact file and never claims to start the agent", () => {
    const model = mcpWiringModel(mcp);
    const claude = model.rows.find((row) => row.preset === "claude")!;
    const trust = configTrustModel(claude, "C:/ws/");
    expect(trust.target).toBe("C:/ws/.mcp.json");
    expect(trust.lines.join(" ")).toContain("full local privileges");
    expect(trust.disabledReason).toBeUndefined();
    const aider = model.rows.find((row) => row.preset === "aider")!;
    expect(configTrustModel(aider).disabledReason).toBe("no documented configuration file");
  });

  it("a global-only row is snippet-only", () => {
    const model = mcpWiringModel(mcp);
    const codex = model.rows.find((row) => row.preset === "codex")!;
    const trust = configTrustModel(codex);
    expect(trust.disabledReason).toBe("user-level configuration is snippet-only");
  });
});

describe("review and hunks", () => {
  it("paints the reference summary line", () => {
    expect(reviewHeadline(review)).toBe("3 changed · 1 staged · +12 / -4 · main");
  });

  it("labels attribution and a manual edit", () => {
    expect(attributionLabel(review.rows[0]!)).toContain("confirmed");
    expect(attributionLabel(review.rows[0]!)).toContain("sess-");
    expect(attributionLabel(review.rows[1]!)).toBe("manual edit");
  });

  it("accept is stage and revert is discard", () => {
    expect(decisionLabel("stage")).toBe("Accept hunk");
    expect(decisionLabel("discard")).toBe("Revert hunk");
    expect(decisionVerb("stage")).toBe("accepted");
    expect(decisionVerb("discard")).toBe("reverted");
  });
});

describe("changes: history, install and receipt bridge", () => {
  it("offers resume only on a persisted row with an adapter session", () => {
    const rows = historyRows(history);
    expect(rows[0]?.canResume).toBe(true);
    expect(resumeModeFor(history.rows[0]!)).toBe("load");
    expect(rows[1]?.canResume).toBe(false);
    expect(rows[1]?.activeReason).toContain("live");
  });

  it("disables install when the adapter is ready or npm is missing", () => {
    const rows = adapterRows(adapters);
    expect(rows[0]?.disabledReason).toBe("already installed");
    expect(rows[1]?.action).toBe("install");
    const noNpm = adapterRows({ ...adapters, npm: false });
    expect(noNpm[1]?.disabledReason).toBe("npm is not on PATH");
  });

  it("reports the durable install job's argv, phase and log facts", () => {
    const running = installJobModel(install);
    expect(running.headline).toContain("codex-acp install job running");
    expect(running.running).toBe(true);
    expect(running.facts.join(" ")).toContain("--no-audit");
    expect(running.facts.join(" ")).toContain("install dir C:/ws/tools/acp");
    expect(jobProgressLine(install.job)).toContain("running");
    const failed = installJobModel({
      ...install,
      job: {
        ...install.job,
        phase: "failed",
        exit_code: 7,
        error: "exit code 7",
        finished_at: "2026-12-03T11:41:44.000Z",
      },
    });
    expect(failed.headline).toContain("failed");
    expect(failed.running).toBe(false);
    expect(failed.facts.join(" ")).toContain("error exit code 7");
  });

  it("reports a config write with its backup and merge", () => {
    const result = configResultModel(config);
    expect(result.headline).toBe("claude: MCP wired");
    expect(result.facts.join(" ")).toContain("backup C:/ws/.mcp.json.bak-");
    expect(configResultModel({ ...config, written: false }).headline).toContain("snippet only");
  });

  it("keeps the receipt draft a draft", () => {
    const result = receiptDraftModel(draft);
    expect(result.headline).toContain("draft");
    expect(result.facts.join(" ")).toContain("output SHA-256");
    expect(result.note).toBe("not a receipt");
  });
});
