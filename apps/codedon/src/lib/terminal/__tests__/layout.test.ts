import { describe, expect, it } from "vitest";

import {
  AGENT_SKIP_NOTE,
  ALT_SCREEN_SKIP_NOTE,
  captureLayout,
  cutTail,
  LAYOUT_VERSION,
  parseLayout,
  PROCESSES_GONE_BANNER,
  restorePlan,
  restoreSummary,
  serializeLayout,
  TAIL_LIMIT_PER_TAB,
  tailBudget,
  type LayoutTabInput,
  type PersistedLayout,
} from "../layout";

function input(overrides: Partial<LayoutTabInput> = {}): LayoutTabInput {
  return {
    tabId: "tab-1",
    sessionId: "term-01ARZ3NDEKTSV4RRFFQ69G5FAV",
    label: "pwsh · proj",
    kind: "shell",
    cwd: "C:/work/proj",
    command: "pwsh",
    rawTail: "$ echo hi\r\nhi\r\n$ ",
    altScreenSeen: false,
    ...overrides,
  };
}

function layout(): PersistedLayout {
  return captureLayout([input()], new Date("2026-12-02T20:00:00.000Z"));
}

describe("the bounded raw tail", () => {
  it("cuts at a line start and never splits a surrogate pair", () => {
    expect(cutTail("one\ntwo\nthree", 100)).toBe("one\ntwo\nthree");
    expect(cutTail("aaa\nbbbb\ncccc", 9)).toBe("cccc");
    const emoji = "x".repeat(5) + "😀" + "y".repeat(20);
    const cut = cutTail(emoji, 20);
    expect(cut).not.toMatch(/^[\uDC00-\uDFFF]/);
  });

  it("shares 1 MiB across the tabs and caps each at 256 KiB", () => {
    expect(tailBudget(1)).toBe(TAIL_LIMIT_PER_TAB);
    expect(tailBudget(4)).toBe(TAIL_LIMIT_PER_TAB);
    expect(tailBudget(8)).toBe(128 * 1024);
    const many = Array.from({ length: 8 }, (_unused, index) =>
      input({ tabId: `tab-${index}`, sessionId: `term-${index}` }),
    );
    const captured = captureLayout(many, new Date("2026-12-02T20:00:00Z"));
    expect(captured.tabs).toHaveLength(8);
    expect(captured.version).toBe(LAYOUT_VERSION);
  });

  it("never persists an agent tail or an alternate-screen buffer, and says why", () => {
    const captured = captureLayout(
      [
        input({ tabId: "agent", kind: "agent", rawTail: "secret transcript" }),
        input({ tabId: "alt", rawTail: "raw alt", altScreenSeen: true }),
        input({ tabId: "quiet", rawTail: "" }),
      ],
      new Date("2026-12-02T20:00:00Z"),
    );
    const agent = captured.tabs.find((tab) => tab.tabId === "agent");
    expect(agent?.tail).toBe("");
    expect(agent?.tailSkip).toBe("agent-tab");
    const alt = captured.tabs.find((tab) => tab.tabId === "alt");
    expect(alt?.tailSkip).toBe("alt-screen");
    expect(captured.tabs.find((tab) => tab.tabId === "quiet")?.tailSkip).toBe("no-output");
    expect(AGENT_SKIP_NOTE).toContain("belongs to the agent");
    expect(ALT_SCREEN_SKIP_NOTE).toContain("alternate-screen");
  });
});

describe("the persisted record", () => {
  it("round trips through serialization", () => {
    const captured = layout();
    const parsed = parseLayout(serializeLayout(captured));
    expect(parsed).toEqual(captured);
    expect(parsed?.tabs[0]?.tail).toContain("echo hi");
  });

  it("refuses a malformed, unknown-version or oversized record instead of guessing", () => {
    expect(parseLayout(null)).toBeNull();
    expect(parseLayout("")).toBeNull();
    expect(parseLayout("{not json")).toBeNull();
    expect(parseLayout(JSON.stringify({ version: 99, tabs: [] }))).toBeNull();
    expect(
      parseLayout(
        JSON.stringify({
          version: 1,
          tabs: [
            {
              tabId: "t",
              sessionId: "s",
              label: "l",
              kind: "shell",
              tail: "x".repeat(TAIL_LIMIT_PER_TAB + 1),
            },
          ],
          updatedAt: "",
        }),
      ),
    ).toBeNull();
    expect(
      parseLayout(
        JSON.stringify({
          version: 1,
          tabs: [{ tabId: "t", sessionId: "s", label: "l", kind: "nope", tail: "" }],
        }),
      ),
    ).toBeNull();
  });
});

describe("the restore plan", () => {
  it("reattaches a matched live session by its stored daemon id", () => {
    const plan = restorePlan(layout(), [
      {
        sessionId: "term-01ARZ3NDEKTSV4RRFFQ69G5FAV",
        isAlive: true,
        cwd: "C:/work/proj",
        commandLine: "pwsh",
      },
    ]);
    expect(plan).toHaveLength(1);
    expect(plan[0]).toMatchObject({ action: "reattach", daemonKnown: true, live: true });
    expect(plan[0]?.reason).toContain("still running");
  });

  it("reopens a matched exited session with its last output, and a fresh shell otherwise", () => {
    const plan = restorePlan(layout(), [
      {
        sessionId: "term-01ARZ3NDEKTSV4RRFFQ69G5FAV",
        isAlive: false,
        exitCode: 0,
        cwd: "C:/work/proj",
        commandLine: "pwsh",
      },
    ]);
    expect(plan[0]).toMatchObject({ action: "reopen", daemonKnown: true, live: false });
    expect(plan[0]?.reason).toContain("exited while the app was away");
    const gone = restorePlan(layout(), []);
    expect(gone[0]?.daemonKnown).toBe(false);
    expect(gone[0]?.tail).toContain("echo hi");
    expect(gone[0]?.reason).toContain("saved output tail");
  });

  it("offers Resume only for a documented CLI, Relaunch otherwise, and Relaunch for apps", () => {
    const agentLayout = captureLayout([
      input({ tabId: "a", kind: "agent", preset: "claude", rawTail: "" }),
      input({ tabId: "b", kind: "agent", preset: "gemini", rawTail: "" }),
      input({ tabId: "c", kind: "app", preset: "lazygit", rawTail: "", altScreenSeen: true }),
    ]);
    const plan = restorePlan(agentLayout, []);
    expect(plan.find((row) => row.tabId === "a")?.action).toBe("resume");
    expect(plan.find((row) => row.tabId === "b")?.action).toBe("relaunch");
    expect(plan.find((row) => row.tabId === "b")?.reason).toContain("no resume flag");
    expect(plan.find((row) => row.tabId === "c")?.action).toBe("relaunch");
    expect(plan.find((row) => row.tabId === "c")?.reason).toContain("alternate-screen");
  });

  it("claims each daemon session at most once", () => {
    const twoTabs = captureLayout([
      input({ tabId: "a", sessionId: "term-same" }),
      input({ tabId: "b", sessionId: "term-same" }),
    ]);
    const plan = restorePlan(twoTabs, [
      { sessionId: "term-same", isAlive: true, commandLine: "pwsh" },
    ]);
    expect(plan.filter((row) => row.action === "reattach")).toHaveLength(1);
  });

  it("summarizes what was restored and states that the processes are gone", () => {
    const plan = restorePlan(layout(), []);
    const summary = restoreSummary(plan);
    expect(summary).toContain("Restored 1 terminal");
    expect(summary).toContain(PROCESSES_GONE_BANNER);
    expect(restoreSummary([])).toBe("Restored 0 terminals.");
  });
});

describe("the verbatim launch argv in the persisted record", () => {
  it("captures, serializes and parses the argv array without changing a value", () => {
    const argv = ["C:/Program Files/claude/claude.exe", "--mcp-config", "C:/work/proj/.mcp.json"];
    const captured = captureLayout([input({ argv })], new Date("2026-12-02T20:00:00Z"));
    expect(captured.tabs[0]?.argv).toEqual(argv);
    const parsed = parseLayout(serializeLayout(captured));
    expect(parsed?.tabs[0]?.argv).toEqual(argv);
    expect(parsed?.tabs[0]?.command).toBe("pwsh");
  });

  it("drops an oversized argv on parse rather than trusting an unbounded record", () => {
    const tooMany = Array.from({ length: 65 }, (_unused, index) => `arg${index}`);
    const record = layout() as unknown as {
      tabs: Array<Record<string, unknown>>;
      version: number;
      updatedAt: string;
    };
    record.tabs[0]!.argv = tooMany;
    const parsed = parseLayout(JSON.stringify(record));
    expect(parsed?.tabs[0]?.argv).toBeUndefined();
  });

  it("carries the argv into restore rows so a relaunch is still verbatim", () => {
    const argv = ["C:/bin/codex.cmd", "--flag with space"];
    const plan = restorePlan(
      captureLayout([input({ kind: "agent", preset: "codex", argv })], new Date()),
      [],
    );
    expect(plan[0]?.argv).toEqual(argv);
  });
});
