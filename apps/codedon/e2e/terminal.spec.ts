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

/**
 * Dispatch a real `paste` event with a clipboard payload the app's own guard reads (no OS
 * clipboard). Returns `dispatchEvent`'s result: `false` proves the app called `preventDefault` on
 * the paste path (xterm never sees it), which is the wiring under test.
 */
async function pasteText(page: Page, text: string): Promise<boolean> {
  const pane = page.locator(".cd-terminal-pane").first();
  await pane.waitFor({ state: "attached" });
  // The pane registers its paste listener after `terminal_attach` resolves; wait for the attach's
  // streamed output so the event reaches the app's own handler rather than a pre-attach hole.
  const log = page.getByRole("log", { name: "Terminal output log" }).first();
  await expect.poll(async () => (await log.textContent()) ?? "").toContain("pwsh: ready");
  return pane.evaluate((element, clipboardText) => {
    const event = new Event("paste", { bubbles: true, cancelable: true });
    Object.defineProperty(event, "clipboardData", {
      value: { getData: () => clipboardText },
    });
    return element.dispatchEvent(event);
  }, text);
}

/** The `terminal_write` payloads the bridge has seen, in order. */
async function terminalWrites(page: Page): Promise<string[]> {
  const calls = await recordedCalls(page);
  return calls
    .filter((call) => call.command === "terminal_write")
    .map((call) => (call.args as { data?: string })?.data ?? "");
}

/** Focus the live pane's xterm helper textarea (the element a paste is delivered from). */
async function focusPane(page: Page): Promise<void> {
  const textarea = page.locator(".cd-terminal-pane textarea").first();
  await textarea.waitFor({ state: "attached" });
  await textarea.focus();
}

async function expectNoAxeViolations(page: Page): Promise<void> {
  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
  expect(results.violations, JSON.stringify(results.violations, null, 2)).toEqual([]);
}

/** Change a seeded daemon session's facts between the panel's 4 s polls (the bridge mutator). */
async function setTerminalStatus(
  page: Page,
  sessionId: string,
  patch: Record<string, unknown>,
): Promise<void> {
  await page.evaluate(
    ({ sessionId, patch }) => {
      (
        window as unknown as {
          __CODEDON_E2E_SET_TERMINAL_STATUS__?: (
            id: string,
            value: Record<string, unknown>,
          ) => void;
        }
      ).__CODEDON_E2E_SET_TERMINAL_STATUS__?.(sessionId, patch);
    },
    { sessionId, patch },
  );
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
    // The shell shows that the agent control environment is injected — and never its token.
    const footer = page.locator(".cd-terminal-status");
    await expect(footer).toContainText("control env: available (token hidden)");
    await expect(footer).not.toContainText("CODEDON_TERMINAL_TOKEN=");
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
    // The launcher/help explains the injected control environment and its token rule.
    await expect(dialog).toContainText("CODEDON_TERMINAL_SESSION");
    await expect(dialog).toContainText("never displayed");
    await expect(dialog).not.toContainText("CODEDON_TERMINAL_TOKEN=");
    // The detected CLI row is enabled; a missing one stays listed with its reason.
    await expect(dialog.getByRole("button", { name: "Claude Code", exact: true })).toBeEnabled();
    await dialog.getByRole("button", { name: "Claude Code", exact: true }).click();

    await expect(page.getByRole("dialog", { name: "New terminal" })).toBeHidden();
    // The launcher's row argv is what is attached — as a verbatim array (`exec-argv-v1`), never a
    // shell-quoted command line.
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        return calls
          .filter((call) => call.command === "terminal_attach")
          .map((call) => (call.args as { argv?: string[] | null })?.argv);
      })
      .toContainEqual(["C:/bin/claude.cmd"]);
    // The TUI catalogue is listed too, and the launcher's own argv is what is attached.
    await expect(
      page.getByRole("region", { name: "Agent tabs" }).getByRole("button", { name: /Claude Code/ }),
    ).toBeVisible();
    await expectNoAxeViolations(page);
  });

  test("shows the exact argv and the honest detection cache line, and Refresh bypasses it", async ({
    page,
  }) => {
    await installBridge(page, { terminal: { output: "pwsh: ready\r\n" } });
    await page.goto("/");
    await openTerminalDock(page);

    await page.getByRole("button", { name: "New terminal" }).click();
    const launcher = page.getByRole("dialog", { name: "New terminal" });
    await expect(launcher).toBeVisible();
    // The exact argv is printed per agent row (not a re-quoted guess), and the raw array is the
    // element's accessible label — the displayed line is auditable against the request.
    const claudeArgv = launcher.getByLabel('argv ["C:/bin/claude.cmd"]');
    await expect(claudeArgv).toBeVisible();
    await expect(claudeArgv).toHaveText("C:/bin/claude.cmd");
    // The detection line says the rows came from the bounded cache; it never pretends otherwise.
    await expect(launcher.getByText(/detection cached 12 s ago/)).toBeVisible();
    await launcher.getByRole("button", { name: /Refresh agent detection/ }).click();
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        return calls
          .filter((call) => call.command === "agent_presets")
          .map((call) => (call.args as { query?: { refresh?: boolean } })?.query?.refresh);
      })
      .toContain(true);
    await expectNoAxeViolations(page);
  });

  test("launches the exact argv array (exec-argv-v1), never a shell-quoted command line", async ({
    page,
  }) => {
    await installBridge(page, { terminal: { output: "claude: ready\r\n" } });
    await page.goto("/");
    await openTerminalDock(page);

    await page.getByRole("button", { name: "New terminal" }).click();
    const launcher = page.getByRole("dialog", { name: "New terminal" });
    await launcher.getByRole("button", { name: "OpenAI Codex CLI", exact: true }).click();

    // The attach request carries the verbatim array; the legacy shell `command` form is null.
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        const attached = calls.filter((call) => call.command === "terminal_attach");
        return attached.map((call) => {
          const body = call.args as { argv?: string[] | null; command?: string | null };
          return { argv: body.argv, command: body.command ?? null };
        });
      })
      .toContainEqual({ argv: ["C:/bin/codex.cmd"], command: null });
    await expectNoAxeViolations(page);
  });

  test("a wired project MCP file appends the documented --mcp-config injection to the launch", async ({
    page,
  }) => {
    await installBridge(page, {
      terminal: { output: "pwsh: ready\r\n" },
      agentMcpWired: true,
    });
    await page.goto("/");
    await openTerminalDock(page);

    await page.getByRole("button", { name: "New terminal" }).click();
    const launcher = page.getByRole("dialog", { name: "New terminal" });
    await launcher.getByRole("button", { name: "Claude Code", exact: true }).click();
    // The PTY receives exactly that argv (the documented flag, no invented one) **as an array**:
    // terminald minor 4 `exec-argv-v1`, so no value is re-quoted or shell-split.
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        return calls
          .filter((call) => call.command === "terminal_attach")
          .map((call) => {
            const body = call.args as { argv?: string[] | null; command?: string | null };
            return { argv: body.argv, command: body.command ?? null };
          });
      })
      .toContainEqual({
        argv: ["C:/bin/claude.cmd", "--mcp-config", "C:/work/proj/.mcp.json"],
        command: null,
      });
    await expectNoAxeViolations(page);
  });

  test("guards a multi-line paste behind a modal, with Cancel focused", async ({ page }) => {
    await installBridge(page, { terminal: { output: "pwsh: ready\r\n" } });
    await page.goto("/");
    await openTerminalDock(page);
    await expect(await backendLine(page)).toBeVisible();

    // The paste is a real `paste` event; `false` means the app called preventDefault, so xterm's
    // own handler never sees the clipboard text — the guard owns the path.
    expect(await pasteText(page, "echo one\necho two\necho three")).toBe(false);
    const dialog = page.getByRole("dialog", { name: /Run these 3 pasted lines\?/ });
    await expect(dialog).toBeVisible();
    // The numbered preview is the pasted text, and the line-break rule is stated in words.
    await expect(dialog.locator("ol li")).toHaveCount(3);
    await expect(dialog).toContainText("each line break is an Enter");
    // The warning names the destination: the tab label, the full durable session id and the count.
    await expect(dialog).toContainText("Sending 3 lines to");
    await expect(dialog).toContainText(/session term-[0-9A-HJKMNP-TV-Z]{26}/);
    // Cancel is the focused action (Enter/Escape cancel and nothing reaches the PTY).
    const focusedText = await page.evaluate(() => document.activeElement?.textContent ?? "");
    expect(focusedText).toContain("Cancel");
    // Focus is trapped: Tab stays inside the dialog and never reaches the toolbar behind it.
    for (let index = 0; index < 4; index += 1) {
      await page.keyboard.press("Tab");
      expect(
        await page.evaluate(() => document.activeElement?.closest('[role="dialog"]') !== null),
      ).toBe(true);
    }
    await expectNoAxeViolations(page);
  });

  test("Cancel writes nothing and restores focus to the terminal grid", async ({ page }) => {
    await installBridge(page, { terminal: { output: "pwsh: ready\r\n" } });
    await page.goto("/");
    await openTerminalDock(page);
    await expect(await backendLine(page)).toBeVisible();
    await focusPane(page);

    await pasteText(page, "echo one\necho two");
    const dialog = page.getByRole("dialog", { name: /Run these 2 pasted lines\?/ });
    await expect(dialog).toBeVisible();
    await dialog.getByRole("button", { name: "Cancel" }).click();
    await expect(dialog).toBeHidden();

    // Nothing was written to the PTY: a cancelled paste never becomes terminal bytes.
    await expect.poll(() => terminalWrites(page)).toEqual([]);
    // React Aria's focus scope gives focus back to the pane (the xterm helper textarea) that opened
    // the dialog, so the user can keep typing immediately.
    await expect
      .poll(async () =>
        page.evaluate(() => document.activeElement?.closest(".cd-terminal-pane") !== null),
      )
      .toBe(true);
  });

  test("Enter on the default-focused Cancel does not send, and Escape cancels", async ({
    page,
  }) => {
    await installBridge(page, { terminal: { output: "pwsh: ready\r\n" } });
    await page.goto("/");
    await openTerminalDock(page);
    await expect(await backendLine(page)).toBeVisible();

    // Enter is what a paste's final line break stands for; with Cancel focused it cancels.
    await pasteText(page, "rm -rf build\ncargo test");
    const dialog = page.getByRole("dialog", { name: /Run these 2 pasted lines\?/ });
    await expect(dialog).toBeVisible();
    await page.keyboard.press("Enter");
    await expect(dialog).toBeHidden();
    await expect.poll(() => terminalWrites(page)).toEqual([]);

    // Escape cancels too, and never sends.
    await pasteText(page, "rm -rf build\ncargo test");
    await expect(dialog).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    await expect.poll(() => terminalWrites(page)).toEqual([]);
  });

  test("Send writes the exact break-stripped paste bytes", async ({ page }) => {
    await installBridge(page, { terminal: { output: "pwsh: ready\r\n" } });
    await page.goto("/");
    await openTerminalDock(page);
    await expect(await backendLine(page)).toBeVisible();

    // The clipboard's final line break is stripped when bracketed paste is off, so a two-line paste
    // runs one line and waits; the bytes are exactly the paste minus that one break.
    await pasteText(page, "echo one\necho two\n");
    const dialog = page.getByRole("dialog", { name: /Run these 2 pasted lines\?/ });
    await expect(dialog).toBeVisible();
    await dialog.getByRole("button", { name: "Send pasted text" }).click();
    await expect(dialog).toBeHidden();

    await expect.poll(() => terminalWrites(page)).toContain("echo one\necho two");
    const writes = await terminalWrites(page);
    expect(writes).not.toContain("echo one\necho two\n");
    expect(writes.filter((data) => data === "echo one\necho two")).toHaveLength(1);
  });

  test("escapes control characters and names the session in the warning", async ({ page }) => {
    await installBridge(page, { terminal: { output: "pwsh: ready\r\n" } });
    await page.goto("/");
    await openTerminalDock(page);
    await expect(await backendLine(page)).toBeVisible();

    await pasteText(page, "safe\u0003rm -rf/ build");
    const dialog = page.getByRole("dialog", { name: /Run these 1 pasted line\?/ });
    await expect(dialog).toBeVisible();
    await expect(dialog).toContainText("control characters");
    // Every control byte is a visible caret escape: ETX is `^C`, never an invisible command.
    await expect(dialog.locator("ol li code")).toHaveText("safe^Crm -rf/ build");
    await expect(dialog).toContainText("Control characters are shown as caret escapes");
    await expect(dialog).toContainText(/session term-[0-9A-HJKMNP-TV-Z]{26}/);
    await expectNoAxeViolations(page);
  });

  test("leaves a single-line paste and a plain Enter untouched by the guard", async ({ page }) => {
    await installBridge(page, { terminal: { output: "pwsh: ready\r\n" } });
    await page.goto("/");
    await openTerminalDock(page);
    await expect(await backendLine(page)).toBeVisible();

    // A single-line paste is not risky: no dialog, the text is written as-is.
    await pasteText(page, "echo hi");
    await expect(page.getByRole("dialog", { name: /Run these/ })).toHaveCount(0);
    await expect.poll(() => terminalWrites(page)).toContain("echo hi");

    // A keyboard Enter (not a paste) is still the terminal's own input path: `\r` reaches the PTY.
    await focusPane(page);
    await page.keyboard.press("Enter");
    await expect.poll(() => terminalWrites(page)).toContain("\r");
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

  test("moves the side-list selection and focus with Alt+Shift+↑/↓", async ({ page }) => {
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
    const tabButtons = strip.getByRole("button");
    await expect(tabButtons).toHaveCount(8);
    // Wait for the restore dialog to be gone and the vertical layout/listener state settled before
    // the chord: the panel's capture listener re-registers with the new layout after the render.
    await expect(page.getByRole("dialog", { name: "Restore terminals?" })).toBeHidden();
    await expect(strip).toHaveClass(/cd-terminal-tabstrip-vertical/);
    // Start from a known row (restore leaves the last row active), then step one down.
    await tabButtons.nth(0).click();
    await expect(tabButtons.nth(0)).toHaveAttribute("aria-pressed", "true");
    await page.keyboard.press("Alt+Shift+ArrowDown");
    await expect(tabButtons.nth(1)).toHaveAttribute("aria-pressed", "true");
    // Focus lands on the selected row after the newly active pane's own grid focus has run.
    await expect
      .poll(async () =>
        page.evaluate(() => document.activeElement?.getAttribute("aria-label") ?? ""),
      )
      .toContain("pwsh · proj 2");
    // Up from the second row: it steps back to the first row (no wrap needed here).
    await page.keyboard.press("Alt+Shift+ArrowUp");
    await expect(tabButtons.nth(0)).toHaveAttribute("aria-pressed", "true");
    // The Alt+1…9 chord still selects by position (no conflict with the arrow chord).
    await page.keyboard.press("Alt+5");
    await expect(tabButtons.nth(4)).toHaveAttribute("aria-pressed", "true");
    await expectNoAxeViolations(page);
  });
});

/** Count the `notification_show` calls whose body contains `text` (the bridge records every call). */
async function notificationBodies(page: Page): Promise<string[]> {
  const calls = await recordedCalls(page);
  return calls
    .filter((call) => call.command === "notification_show")
    .map((call) => (call.args as { request?: { body?: string } })?.request?.body ?? "");
}

test.describe("notifications: one deduped toast per unfocused agent raise", () => {
  test("raises once for attention and once for the exit, never on every poll", async ({ page }) => {
    await installBridge(page, {
      terminal: {
        mode: "reattach",
        layout: layoutJson([
          {
            tabId: "tab-live",
            sessionId: TERM_A,
            label: "Claude Code",
            kind: "agent",
            command: "claude",
          },
          { tabId: "tab-shell", sessionId: TERM_B, label: "pwsh · proj", kind: "shell" },
        ]),
        sessions: [
          {
            sessionId: TERM_A,
            alive: true,
            declaredStatus: "blocked",
            cwd: "C:/work/proj",
            commandLine: "claude",
            output: "claude: ready\r\n",
          },
          {
            sessionId: TERM_B,
            alive: true,
            cwd: "C:/work/proj",
            commandLine: "pwsh -NoLogo",
            output: "pwsh: ready\r\n",
          },
        ],
      },
    });
    await page.goto("/");
    await openTerminalDock(page);
    await page
      .getByRole("dialog", { name: "Restore terminals?" })
      .getByRole("button", { name: "Restore all" })
      .click();

    // The agent tab starts active, so its blocked status raises nothing. Focusing the shell tab
    // leaves the agent unfocused: exactly one attention toast, deduped across the polls that follow.
    const strip = page.getByRole("group", { name: "Terminal tabs" });
    await strip.getByRole("button", { name: /pwsh · proj/ }).click();
    await expect(page.getByText(/Claude Code: needs you/)).toBeVisible();
    await page.waitForTimeout(4_500); // one more daemon-facts poll would duplicate without the dedupe
    let bodies = await notificationBodies(page);
    expect(bodies.filter((body) => body.includes("Claude Code: needs you"))).toHaveLength(1);
    expect(bodies).toHaveLength(1);

    // The agent exits while still unfocused: a distinct status key raises exactly one more toast.
    await setTerminalStatus(page, TERM_A, {
      declaredStatus: undefined,
      isAlive: false,
      exitCode: 1,
    });
    await expect(page.getByText(/Claude Code: exited/)).toBeVisible({ timeout: 15_000 });
    await page.waitForTimeout(4_500);
    bodies = await notificationBodies(page);
    expect(bodies.filter((body) => body.includes("Claude Code: exited"))).toHaveLength(1);
    expect(bodies).toHaveLength(2);
    await expectNoAxeViolations(page);
  });
});

test.describe("no daemon: real in-process PTY fallback, never a fake daemon", () => {
  test("opens a shell in-process, says it is not durable, and starts the daemon on one click", async ({
    page,
  }) => {
    await installBridge(page, {
      terminal: { backend: "in-process", output: "pty fallback: ready\r\nC:/work/proj> " },
    });
    await page.goto("/");
    await openTerminalDock(page);

    const banner = page.getByRole("status").filter({ hasText: "In-process terminal fallback" });
    await expect(banner).toBeVisible();
    await expect(banner).toContainText("no codedon-terminald executable found");
    await expect(banner).toContainText("not durable");
    // The fallback is a real terminal: the pane attached and streamed output through the same raw
    // Channel as the daemon path.
    await expect(page.getByRole("log", { name: "Terminal output log" }).first()).toContainText(
      "pty fallback: ready",
    );
    // The footer names the backend and its session count; it never claims a daemon pid/protocol.
    await expect(page.locator(".cd-terminal-status")).toContainText(
      "terminal backend: in-process fallback",
    );
    await expect(page.getByText(/codedon-terminald pid/)).toHaveCount(0);

    await page.getByRole("button", { name: "Start the codedon terminal daemon" }).click();
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        return calls.some((call) => call.command === "terminal_start_daemon");
      })
      .toBe(true);
    await expect(page.getByText(/daemon \(codedon-terminald pid 4343/)).toBeVisible();
    await expectNoAxeViolations(page);
  });

  test("the last-resort unavailable state is still honest when even the fallback cannot start", async ({
    page,
  }) => {
    await installBridge(page, { terminal: { backend: "unavailable" } });
    await page.goto("/");
    await openTerminalDock(page);

    const alert = page.getByRole("alert").filter({ hasText: "Terminal backend unavailable" });
    await expect(alert).toBeVisible();
    await expect(alert).toContainText("no codedon-terminald executable found");
    await expect(alert).toContainText("Even the in-process PTY fallback could not be started");
    await expect(
      page.getByRole("button", { name: "Start the codedon terminal daemon" }),
    ).toBeVisible();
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
