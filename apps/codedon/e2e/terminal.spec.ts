/**
 * Phase B8.2 terminal-in-the-app gate (Chromium = WebView2 proxy, WebKit = WKWebView proxy).
 *
 * What is asserted, and why it is the real surface rather than a mock of it: the production bundle
 * runs against the shell's typed command layer (`window.__CODEDON_E2E__`), the pane attaches through
 * the same raw-byte Channel contract the Tauri shell uses, and every claim below is read from the
 * app's own DOM/model — the dock tab, the daemon diagnostics line, the accessible output log, the
 * launcher, the paste guard, the restore prompt, the needs-you inbox, the side tabs, the search and
 * the transcript download.
 *
 * Honesty rules mirrored from the product:
 *  - a saved layout is only offered back (never auto-launched) and says "the processes are gone"
 *    when the daemon no longer holds it;
 *  - a reattach keeps the same `term-<ULID>`;
 *  - the paste guard asks before a multi-line paste runs, and Cancel is the focused action;
 *  - a session that declared `blocked` is in the inbox as `declared`, not guessed.
 */
import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Locator, type Page } from "@playwright/test";

import { installBridge, recordedCalls } from "./bridge";

const TERM_A = "term-01ARZ3NDEKTSV4RRFFQ69G5FAV";
const TERM_B = "term-01ARZ3NDEKTSV4RRFFQ69G5FAW";

function layoutJson(
  tabs: Array<{
    tabId: string;
    sessionId: string;
    label: string;
    kind: "shell" | "agent" | "app";
    tail?: string;
    command?: string;
    preset?: string;
  }>,
): string {
  return JSON.stringify({
    version: 1,
    tabs: tabs.map((tab) => ({
      tabId: tab.tabId,
      sessionId: tab.sessionId,
      label: tab.label,
      kind: tab.kind,
      cwd: "C:/work/proj",
      ...(tab.command === undefined ? {} : { command: tab.command }),
      ...(tab.preset === undefined ? {} : { preset: tab.preset }),
      tail: tab.tail ?? "",
    })),
    activeTabId: tabs[0]?.tabId,
    updatedAt: "2026-12-02T20:00:00.000Z",
  });
}

async function openTerminalDock(page: Page): Promise<void> {
  // Wait for the shell's keymap to be live before pressing a chord (the settings/keymap snapshot
  // arrives asynchronously; a chord before it is ignored, which is the product's own behaviour).
  await expect(page.getByRole("navigation", { name: "Primary" })).toBeVisible();
  const region = page.getByRole("region", { name: "Terminal" }).first();
  await page.keyboard.press("Control+Shift+J");
  if (!(await region.isVisible().catch(() => false))) {
    await page.keyboard.press("Control+Shift+J");
  }
  await expect(region).toBeVisible({ timeout: 15_000 });
}

async function backendLine(page: Page): Promise<Locator> {
  return page.getByText(/terminal backend: daemon/);
}

/** Dispatch a paste event with a clipboard payload the app's own guard reads (no OS clipboard). */
async function pasteText(page: Page, text: string): Promise<void> {
  const pane = page.locator(".cd-terminal-pane").first();
  await pane.waitFor({ state: "attached" });
  await pane.evaluate((element, clipboardText) => {
    const event = new Event("paste", { bubbles: true, cancelable: true });
    Object.defineProperty(event, "clipboardData", {
      value: { getData: () => clipboardText },
    });
    element.dispatchEvent(event);
  }, text);
}

async function expectNoAxeViolations(page: Page): Promise<void> {
  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
  expect(results.violations, JSON.stringify(results.violations, null, 2)).toEqual([]);
}

test.describe("the terminal dock (capture: ide-panel-terminal)", () => {
  test("opens from the command chord with the daemon diagnostics line and a live shell", async ({
    page,
  }) => {
    await installBridge(page, { terminal: { output: "pwsh: ready\r\nC:/work/proj> " } });
    await page.goto("/");
    await openTerminalDock(page);

    // The dock hosts the panel as a fifth tab; the backend line names the daemon, not a guess.
    await expect(await backendLine(page)).toBeVisible();
    await expect(page.getByText(/daemon \(codedon-terminald pid 4242/)).toBeVisible();
    // The first tab was created and attached: the accessible log carries the streamed output.
    const log = page.getByRole("log", { name: "Terminal output log" });
    await expect.poll(async () => (await log.textContent()) ?? "").toContain("pwsh: ready");
    await expect(page.getByRole("group", { name: "Terminal tabs" })).toBeVisible();
    await expect(page.getByRole("button", { name: "New terminal" })).toBeVisible();
    await expectNoAxeViolations(page);
  });

  test("launches a detected agent from the launcher and tags the tab", async ({ page }) => {
    await installBridge(page, { terminal: { output: "pwsh: ready\r\n" } });
    await page.goto("/");
    await openTerminalDock(page);

    await page.getByRole("button", { name: "New terminal" }).click();
    const dialog = page.getByRole("dialog", { name: "New terminal" });
    await expect(dialog).toBeVisible();
    // The detected CLI row is enabled; a missing one stays listed with its reason.
    await expect(dialog.getByRole("button", { name: "Claude Code", exact: true })).toBeEnabled();
    await dialog.getByRole("button", { name: "Claude Code", exact: true }).click();

    await expect(page.getByRole("dialog", { name: "New terminal" })).toBeHidden();
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        return calls
          .filter((call) => call.command === "terminal_attach")
          .map((call) => (call.args as { command?: string | null })?.command);
      })
      .toContain("C:/bin/claude.cmd");
    // The TUI catalogue is listed too, and the launcher's own argv is what is attached.
    await expect(
      page.getByRole("region", { name: "Agent tabs" }).getByRole("button", { name: /Claude Code/ }),
    ).toBeVisible();
    await expectNoAxeViolations(page);
  });

  test("guards a multi-line paste behind a modal, with Cancel focused", async ({ page }) => {
    await installBridge(page, { terminal: { output: "pwsh: ready\r\n" } });
    await page.goto("/");
    await openTerminalDock(page);

    await pasteText(page, "echo one\necho two\necho three");
    const dialog = page.getByRole("dialog", { name: /Run these 3 pasted lines\?/ });
    await expect(dialog).toBeVisible();
    // The numbered preview is the pasted text, and the line-break rule is stated in words.
    await expect(dialog.locator("ol li")).toHaveCount(3);
    await expect(dialog).toContainText("each line break is an Enter");
    // Cancel is the focused action (Enter/Escape cancel and nothing reaches the PTY).
    const focusedText = await page.evaluate(() => document.activeElement?.textContent ?? "");
    expect(focusedText).toContain("Cancel");

    await dialog.getByRole("button", { name: "Send pasted text" }).click();
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        return calls
          .filter((call) => call.command === "terminal_write")
          .map((call) => (call.args as { data?: string })?.data);
      })
      .toContain("echo one\necho two\necho three");
    await expectNoAxeViolations(page);
  });
});

test.describe("reattach and restore (captures: ide-terminal-live, ide-terminal-restore)", () => {
  test("offers the saved layout, reattaches the same term id and replays the earlier output", async ({
    page,
  }) => {
    await installBridge(page, {
      terminal: {
        mode: "reattach",
        layout: layoutJson([
          {
            tabId: "tab-live",
            sessionId: TERM_A,
            label: "pwsh · proj",
            kind: "shell",
            tail: "earlier output before restart",
            command: "pwsh",
          },
        ]),
        sessions: [
          {
            sessionId: TERM_A,
            alive: true,
            cwd: "C:/work/proj",
            commandLine: "pwsh -NoLogo",
            output: "earlier output before restart\r\n",
          },
        ],
      },
    });
    await page.goto("/");
    await openTerminalDock(page);

    const restore = page.getByRole("dialog", { name: "Restore terminals?" });
    await expect(restore).toBeVisible();
    await expect(restore).toContainText("still running — reattach");
    await restore.getByRole("button", { name: "Restore all" }).click();

    // The same durable id is attached (not a new session), and the daemon's snapshot output is
    // painted — the earlier output survived the restart.
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        return calls
          .filter((call) => call.command === "terminal_attach")
          .map((call) => (call.args as { sessionId?: string })?.sessionId);
      })
      .toContain(TERM_A);
    const log = page.getByRole("log", { name: "Terminal output log" });
    await expect
      .poll(async () => (await log.textContent()) ?? "")
      .toContain("earlier output before restart");
    await expect(page.getByRole("status").filter({ hasText: "Restored 1 terminal" })).toBeVisible({
      timeout: 5_000,
    });
    await expectNoAxeViolations(page);
  });

  test("a layout the daemon no longer holds says the processes are gone", async ({ page }) => {
    await installBridge(page, {
      terminal: {
        layout: layoutJson([
          {
            tabId: "tab-gone",
            sessionId: TERM_A,
            label: "pwsh · proj",
            kind: "shell",
            tail: "saved tail above a fresh prompt",
            command: "pwsh",
          },
        ]),
        sessions: [],
      },
    });
    await page.goto("/");
    await openTerminalDock(page);

    const restore = page.getByRole("dialog", { name: "Restore terminals?" });
    await expect(restore).toBeVisible();
    await expect(restore).toContainText("The processes are gone");
    await expect(restore).toContainText("saved output tail above a fresh prompt");
    // Not now restores nothing and still records the honest summary.
    await restore.getByRole("button", { name: "Not now" }).click();
    await expect(page.getByRole("dialog", { name: "Restore terminals?" })).toBeHidden();
    await expectNoAxeViolations(page);
  });
});

test.describe("the needs-you inbox (capture: ide-terminal-inbox)", () => {
  test("lists a declared blocked session and reattaches it", async ({ page }) => {
    await installBridge(page, {
      terminal: {
        output: "pwsh: ready\r\n",
        sessions: [
          {
            sessionId: TERM_B,
            alive: true,
            declaredStatus: "blocked",
            cwd: "C:/work/proj",
            commandLine: "pwsh -NoLogo",
          },
          {
            sessionId: TERM_A,
            alive: false,
            exitCode: 3,
            cwd: "C:/src/other",
            commandLine: "cargo test -NoLogo",
          },
        ],
      },
    });
    await page.goto("/");
    await openTerminalDock(page);

    // Blocked + needs-you rows are the badge; completions are not.
    await expect(page.getByRole("button", { name: /Sessions that need you/ })).toContainText(
      "1 need you",
    );
    await page.getByRole("button", { name: /Sessions that need you/ }).click();
    const dialog = page.getByRole("dialog", { name: "Sessions that need you" });
    await expect(dialog).toBeVisible();
    await expect(dialog).toContainText("pwsh · proj");
    await expect(dialog).toContainText("needs you · declared");
    await expect(dialog).toContainText("exited · derived");

    await dialog.getByRole("button", { name: "Reattach pwsh · proj" }).click();
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        return calls
          .filter((call) => call.command === "terminal_attach")
          .map((call) => (call.args as { sessionId?: string })?.sessionId);
      })
      .toContain(TERM_B);
    await expectNoAxeViolations(page);
  });
});

test.describe("tab ergonomics (capture: ide-terminal-side-tabs)", () => {
  test("paints the vertical side list at eight terminals and switches with Alt+3", async ({
    page,
  }) => {
    const tabs = Array.from({ length: 8 }, (_unused, index) => ({
      tabId: `tab-${index}`,
      sessionId: `term-01ARZ3NDEKTSV4RRFFQ69G5F${String(index).padStart(2, "0")}`,
      label: `pwsh · proj ${index + 1}`,
      kind: "shell" as const,
      command: "pwsh",
    }));
    await installBridge(page, {
      terminal: {
        mode: "reattach",
        layout: layoutJson(tabs),
        sessions: tabs.map((tab, index) => ({
          sessionId: tab.sessionId,
          alive: true,
          cwd: "C:/work/proj",
          commandLine: "pwsh -NoLogo",
          output: `ready ${index + 1}\r\n`,
        })),
      },
    });
    await page.goto("/");
    await openTerminalDock(page);
    await page
      .getByRole("dialog", { name: "Restore terminals?" })
      .getByRole("button", { name: "Restore all" })
      .click();

    const strip = page.getByRole("group", { name: "Terminal tabs" });
    await expect(strip).toHaveClass(/cd-terminal-tabstrip-vertical/);
    const tabButtons = strip.getByRole("button");
    await expect(tabButtons).toHaveCount(8);
    await page.keyboard.press("Alt+3");
    await expect(tabButtons.nth(2)).toHaveAttribute("aria-pressed", "true");
    await expectNoAxeViolations(page);
  });
});

test.describe("splits, search and transcripts", () => {
  test("splits into two panes, searches the captured output and downloads a transcript", async ({
    page,
  }) => {
    await installBridge(page, {
      terminal: {
        output: "pwsh: ready\r\nERROR: boom\r\nC:/work/proj> ",
        transcript: "# codedon terminal transcript\nsession: term-fixture\n\nERROR: boom\n",
      },
    });
    await page.goto("/");
    await openTerminalDock(page);

    // Split right: a second real session is attached and the pane tree paints two leaves.
    await page.getByRole("button", { name: "Split right" }).click();
    await expect(page.locator(".cd-terminal-pane")).toHaveCount(2);
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        return new Set(
          calls
            .filter((call) => call.command === "terminal_attach")
            .map((call) => (call.args as { sessionId?: string })?.sessionId),
        ).size;
      })
      .toBeGreaterThanOrEqual(2);

    // A viewport resize re-measures the grid and resizes the PTY through the shell command.
    await page.setViewportSize({ width: 1000, height: 760 });
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        return calls.some((call) => call.command === "terminal_resize");
      })
      .toBe(true);

    // Search runs over the pane's captured output and reports a real match count.
    await page.getByRole("button", { name: "Find in terminal output" }).click();
    const searchInput = page.getByPlaceholder("Search the captured output");
    await searchInput.fill("boom");
    await searchInput.press("Enter");
    await expect(page.getByRole("status").filter({ hasText: "1 of 1" })).toBeVisible();

    // Save transcript… shows the daemon's document and downloads the exact text.
    await page.getByRole("button", { name: "Save transcript" }).click();
    const dialog = page.getByRole("dialog", { name: "Save transcript" });
    await expect(dialog).toBeVisible();
    await expect(dialog).toContainText("codedon-transcript-");
    await expect(dialog).toContainText("ERROR: boom");
    const downloadPromise = page.waitForEvent("download");
    await dialog.getByRole("button", { name: "Download transcript" }).click();
    const download = await downloadPromise;
    expect(download.suggestedFilename()).toContain("codedon-transcript-");
    await expectNoAxeViolations(page);
  });
});
