import { describe, expect, it } from "vitest";

import {
  defaultLabel,
  inboxBadge,
  inboxNeedsHuman,
  inboxRows,
  launcherRows,
  nextAttentionTab,
  resolveTabLayout,
  resumeSupport,
  sideListTarget,
  sideTabAccessibleName,
  sideTabRows,
  statusDot,
  statusFromSession,
  statusWord,
  tabForKey,
  tabStatusLine,
  TUI_APP_CATALOGUE,
  unfocusedNotice,
  type HarnessRow,
  presetLauncherRows,
  presetResumeRow,
  recentLauncherRows,
  type PresetLaunchRow,
  type TerminalSessionFacts,
  type TerminalTabModel,
} from "../session";

function facts(overrides: Partial<TerminalSessionFacts> = {}): TerminalSessionFacts {
  return {
    sessionId: "term-01ARZ3NDEKTSV4RRFFQ69G5FAV",
    isAlive: true,
    state: "running",
    statusSource: "heuristic",
    commandLine: "pwsh -NoLogo",
    cols: 120,
    rows: 30,
    ...overrides,
  };
}

function tab(overrides: Partial<TerminalTabModel> = {}): TerminalTabModel {
  return {
    tabId: "tab-1",
    sessionId: "term-01ARZ3NDEKTSV4RRFFQ69G5FAV",
    label: "pwsh · proj",
    kind: "shell",
    status: "working",
    statusSource: "derived",
    ...overrides,
  };
}

describe("status derivation", () => {
  it("prefers a declared status and maps blocked to the attention word", () => {
    expect(statusFromSession(facts({ declaredStatus: "blocked" }))).toEqual({
      status: "attention",
      source: "declared",
    });
    expect(statusFromSession(facts({ declaredStatus: "working" }))).toEqual({
      status: "working",
      source: "declared",
    });
    expect(statusFromSession(facts({ declaredStatus: "done" }))).toEqual({
      status: "done",
      source: "declared",
    });
  });

  it("derives done/exited from the exit code and never calls a live session working by default", () => {
    expect(statusFromSession(facts({ isAlive: false, exitCode: 0 }))).toEqual({
      status: "done",
      source: "derived",
    });
    expect(statusFromSession(facts({ isAlive: false, exitCode: 2 }))).toEqual({
      status: "exited",
      source: "derived",
    });
    expect(statusFromSession(facts())).toEqual({ status: "starting", source: "derived" });
    expect(statusFromSession(facts({ state: "mystery" }))).toEqual({
      status: "unknown",
      source: "derived",
    });
  });

  it("paints a word for every status (never colour-only)", () => {
    for (const status of [
      "starting",
      "working",
      "waiting",
      "attention",
      "exited",
      "done",
      "unknown",
    ] as const) {
      expect(statusWord(status).length).toBeGreaterThan(0);
      expect(statusDot(status).length).toBeGreaterThan(0);
    }
    expect(tabStatusLine(tab({ status: "attention" }))).toBe("needs you · derived");
  });
});

describe("the needs-you inbox", () => {
  it("only lists sessions a human must act on, sorted by urgency", () => {
    const rows = inboxRows(
      [
        tab({ tabId: "a", sessionId: "term-a", label: "blocked", status: "attention" }),
        tab({ tabId: "b", sessionId: "term-b", label: "quiet", status: "working" }),
        tab({ tabId: "c", sessionId: "term-c", label: "finished", status: "done" }),
        tab({ tabId: "d", sessionId: "term-d", label: "crashed", status: "exited" }),
      ],
      [facts({ sessionId: "term-e", isAlive: false, exitCode: 3 })],
    );
    expect(rows.map((row) => row.bucket)).toEqual(["blocked", "exited", "exited", "done"]);
    expect(rows[0]?.sessionId).toBe("term-a");
    expect(rows.find((row) => row.sessionId === "term-e")?.unopened).toBe(true);
    expect(rows.some((row) => row.sessionId === "term-b")).toBe(false);
  });

  it("counts only blocked/needs-you rows in the badge", () => {
    const rows = inboxRows([
      tab({ tabId: "a", sessionId: "term-a", status: "attention" }),
      tab({ tabId: "b", sessionId: "term-b", status: "waiting" }),
      tab({ tabId: "c", sessionId: "term-c", status: "done" }),
    ]);
    expect(inboxNeedsHuman(rows)).toBe(2);
    expect(inboxBadge(rows)).toBe("2 need you");
    expect(inboxBadge([])).toBeNull();
  });

  it("does not guess a status for an unopened live session that declared nothing", () => {
    const rows = inboxRows([], [facts({ sessionId: "term-live" })]);
    expect(rows).toEqual([]);
  });
});

describe("tab navigation and layout", () => {
  const tabs = [
    tab({ tabId: "t1", sessionId: "term-1", status: "attention", kind: "agent" }),
    tab({ tabId: "t2", sessionId: "term-2", status: "working", kind: "shell" }),
    tab({ tabId: "t3", sessionId: "term-3", status: "attention", kind: "app" }),
  ];

  it("finds the next attention tab, wrapping and skipping shells", () => {
    expect(nextAttentionTab(tabs, null)).toBe("t1");
    expect(nextAttentionTab(tabs, "t1")).toBe("t3");
    expect(nextAttentionTab(tabs, "t3")).toBe("t1");
    expect(nextAttentionTab([], null)).toBeNull();
  });

  it("maps Alt+1..9 to tab positions", () => {
    expect(tabForKey(tabs, "Digit2")).toBe("t2");
    expect(tabForKey(tabs, "Alt+Digit3")).toBe("t3");
    expect(tabForKey(tabs, "Digit9")).toBeNull();
    expect(tabForKey(tabs, "KeyN")).toBeNull();
  });

  it("resolves the side-list layout from count, width and preference", () => {
    expect(resolveTabLayout(6, 900, "auto")).toBe("horizontal");
    expect(resolveTabLayout(7, 900, "auto")).toBe("vertical");
    expect(resolveTabLayout(2, 600, "auto")).toBe("vertical");
    expect(resolveTabLayout(2, 0, "auto")).toBe("horizontal");
    expect(resolveTabLayout(8, 1200, "horizontal")).toBe("horizontal");
    expect(resolveTabLayout(0, 100, "vertical")).toBe("vertical");
    const rows = sideTabRows(tabs, "t2");
    expect(rows.map((row) => row.active)).toEqual([false, true, false]);
    expect(rows[0]?.dot).toBe("◆");
  });
});

describe("the launcher", () => {
  const harnesses: HarnessRow[] = [
    { id: "claude", detected: true, adapter_path: "C:/bin/claude.exe", cli_version: "2.1.290" },
    { id: "codex", detected: false },
    { id: "gemini", detected: true, version_timeout: true },
  ];

  it("lists the shell, detected agents (missing ones disabled with a reason), apps, recent and custom", () => {
    const rows = launcherRows(harnesses, [{ label: "pwsh · proj", argv: ["pwsh"], kind: "shell" }]);
    expect(rows.filter((row) => row.group === "agents").map((row) => row.id)).toEqual([
      "agent:claude",
      "agent:codex",
      "agent:gemini",
    ]);
    expect(rows.find((row) => row.id === "agent:claude")?.detail).toBe("2.1.290");
    expect(rows.find((row) => row.id === "agent:codex")?.disabledReason).toBe("not installed");
    expect(rows.find((row) => row.id === "agent:gemini")?.detail).toBe("version timed out");
    expect(rows.filter((row) => row.group === "apps")).toHaveLength(TUI_APP_CATALOGUE.length);
    expect(rows.some((row) => row.group === "recent")).toBe(true);
    expect(rows.filter((row) => row.group === "custom")).toHaveLength(2);
    // The argv arrays are the launcher's contract: no invented flags for an interactive CLI.
    expect(rows.find((row) => row.id === "agent:claude")?.argv).toEqual(["C:/bin/claude.exe"]);
    expect(rows.find((row) => row.id === "app:lazygit")?.argv).toEqual(["lazygit"]);
    expect(rows.find((row) => row.id === "custom:argv")?.argv).toEqual([]);
  });

  it("offers resume only where the CLI documents it", () => {
    expect(resumeSupport("claude")).toMatchObject({ supported: true, argv: ["--resume"] });
    expect(resumeSupport("codex").argv).toEqual(["resume"]);
    expect(resumeSupport("opencode").argv).toEqual(["--continue"]);
    expect(resumeSupport("gemini")).toMatchObject({ supported: false, argv: [] });
    expect(resumeSupport("custom").reason).toContain("no resume flag");
  });

  it("builds the command · folder default label", () => {
    expect(defaultLabel("pwsh -NoLogo", "C:/work/proj")).toBe("pwsh · proj");
    expect(defaultLabel("", "C:/work/proj/")).toBe("proj");
    expect(defaultLabel("pwsh", undefined)).toBe("pwsh");
    expect(defaultLabel("", undefined)).toBe("terminal");
  });
});

describe("phase B8.8 preset launcher rows", () => {
  const presets: PresetLaunchRow[] = [
    {
      id: "claude",
      label: "Claude Code",
      program: "claude",
      path: "C:/Program Files/claude/claude.exe",
      detected: true,
      version: "2.1.290",
      versionTimeout: false,
      argsDefault: [],
      resumeArgv: ["--resume"],
      resumeMode: "flag",
      mcpWired: false,
    },
    {
      id: "opencode",
      label: "opencode",
      program: "opencode",
      detected: false,
      versionTimeout: false,
      argsDefault: [],
      resumeArgv: ["--continue"],
      resumeMode: "flag",
      mcpWired: false,
    },
    {
      id: "gemini",
      label: "Gemini CLI",
      program: "gemini",
      detected: true,
      versionTimeout: true,
      argsDefault: [],
      resumeArgv: [],
      resumeMode: "none",
      mcpWired: false,
    },
  ];

  it("launches the interactive CLI, not the ACP adapter, from the resolved path", () => {
    const rows = presetLauncherRows(presets);
    expect(rows.find((row) => row.id === "agent:claude")?.argv).toEqual([
      "C:/Program Files/claude/claude.exe",
    ]);
    expect(rows.find((row) => row.id === "agent:claude")?.preset).toBe("claude");
    expect(rows.find((row) => row.id === "agent:opencode")?.disabledReason).toBe("not installed");
    expect(rows.find((row) => row.id === "agent:gemini")?.detail).toBe("version timed out");
  });

  it("offers a resume row only where the engine reports a documented resume", () => {
    const claude = presetResumeRow(presets[0]!);
    expect(claude?.argv).toEqual(["C:/Program Files/claude/claude.exe", "--resume"]);
    expect(claude?.id).toBe("resume:claude");
    expect(presetResumeRow(presets[2]!)).toBeUndefined();
  });

  it("keeps the custom rows last and the shell first", () => {
    const rows = presetLauncherRows(presets);
    expect(rows[0]?.id).toBe("shell");
    expect(rows.at(-1)?.id).toBe("custom:shell");
    expect(rows.some((row) => row.id === "custom:argv")).toBe(true);
  });

  it("runs the engine's exact launch argv when it carries the documented MCP injection", () => {
    const wired: PresetLaunchRow = {
      ...presets[0]!,
      mcpWired: true,
      mcpConfigFile: ".mcp.json",
      launchArgv: ["C:/Program Files/claude/claude.exe", "--mcp-config", "C:/work/proj/.mcp.json"],
    };
    const row = presetLauncherRows([wired]).find((candidate) => candidate.id === "agent:claude");
    expect(row?.argv).toEqual([
      "C:/Program Files/claude/claude.exe",
      "--mcp-config",
      "C:/work/proj/.mcp.json",
    ]);
    expect(row?.detail).toContain("MCP .mcp.json wired");
    // No flag is invented for a preset whose engine argv does not carry one.
    const plain = presetLauncherRows([presets[1]!]).find((row) => row.id === "agent:opencode");
    expect(plain?.argv).toEqual(["opencode"]);
  });
});

describe("side-list keyboard navigation", () => {
  const tabs = [
    tab({ tabId: "t1", label: "one" }),
    tab({ tabId: "t2", label: "two" }),
    tab({ tabId: "t3", label: "three" }),
  ];

  it("steps down/up and wraps at both ends", () => {
    expect(sideListTarget(tabs, "t1", "down")).toBe("t2");
    expect(sideListTarget(tabs, "t3", "down")).toBe("t1");
    expect(sideListTarget(tabs, "t1", "up")).toBe("t3");
    expect(sideListTarget(tabs, null, "down")).toBe("t1");
    expect(sideListTarget([], "t1", "down")).toBeNull();
  });

  it("names a side row with its kind and status word, never colour-only", () => {
    const row = sideTabRows(tabs, "t2")[1]!;
    expect(sideTabAccessibleName(row)).toBe("two (shell) — working, active");
    const attention = sideTabRows([tab({ status: "attention" })], "t1")[0]!;
    expect(sideTabAccessibleName(attention)).toContain("needs you");
  });
});

describe("unfocused agent notifications", () => {
  it("raises one deduped notice per tab/status for an unfocused agent tab", () => {
    const agent = tab({ tabId: "a1", kind: "agent", status: "attention", label: "Claude Code" });
    const first = unfocusedNotice(agent, "t1");
    const second = unfocusedNotice(agent, "t1");
    expect(first).not.toBeNull();
    expect(first?.key).toBe("a1:attention");
    expect(second?.key).toBe(first?.key);
    expect(first?.title).toBe("Agent needs you");
    expect(first?.line).toBe("Claude Code: needs you");
  });

  it("does not raise for the active tab, a quiet tab, a shell, or a running state", () => {
    const agent = tab({ tabId: "a1", kind: "agent", status: "attention" });
    expect(unfocusedNotice(agent, "a1")).toBeNull();
    expect(unfocusedNotice(tab({ kind: "shell", status: "exited" }), "t1")).toBeNull();
    expect(unfocusedNotice(tab({ kind: "agent", status: "working" }), "t1")).toBeNull();
  });

  it("raises a distinct notice when the agent finishes", () => {
    const exited = tab({ tabId: "a1", kind: "agent", status: "exited", label: "Codex" });
    expect(unfocusedNotice(exited, "t1")?.key).toBe("a1:exited");
    expect(unfocusedNotice(exited, "t1")?.title).toBe("Terminal finished");
  });
});

describe("the launcher's recent sessions", () => {
  it("uses the persisted verbatim argv instead of re-splitting a command string", () => {
    const rows = recentLauncherRows([
      {
        label: "Claude Code",
        kind: "agent",
        argv: ["C:/Program Files/claude/claude.exe", "--mcp-config", "C:/work/proj/.mcp.json"],
        command: "C:/Program Files/claude/claude.exe --mcp-config C:/work/proj/.mcp.json",
      },
      { label: "pwsh", kind: "shell", command: "pwsh -NoLogo" },
    ]);
    expect(rows[0]?.argv).toEqual([
      "C:/Program Files/claude/claude.exe",
      "--mcp-config",
      "C:/work/proj/.mcp.json",
    ]);
    // A legacy record without argv keeps the old command-string fallback.
    expect(rows[1]?.argv).toEqual(["pwsh", "-NoLogo"]);
  });
});
