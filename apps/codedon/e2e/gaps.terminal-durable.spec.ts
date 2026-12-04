/**
 * gaps.terminal-durable — the in-process fallback's durable journal, heuristic attention and
 * Promote/Relaunch (Chromium = WebView2 proxy, WebKit = WKWebView proxy).
 *
 * The production bundle runs against the shell's typed command layer (`window.__CODEDON_E2E__`), so
 * every claim below is read from the app's own DOM/model:
 *
 * * a journal left by a previous run is offered as **read-only scrollback** (the process is gone),
 *   never as a reattach, and Reopen starts a fresh session with the recorded argv/cwd/env;
 * * a heuristic attention flag is painted `needs you (heuristic)`, appears in the needs-you inbox,
 *   and reuses the dock's single deduped notification path (one toast, not a poll storm);
 * * Relaunch in the daemon creates a **new** session with the same launch facts and only then ends
 *   the fallback; a refusal says the fallback was left running.
 */
import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";

import { installBridge, recordedCalls } from "./bridge";

const TERM_FALLBACK = "term-01ARZ3NDEKTSV4RRFFQ69G5FJ1";
const TERM_AGENT = "term-01ARZ3NDEKTSV4RRFFQ69G5FJ2";
const TERM_SHELL = "term-01ARZ3NDEKTSV4RRFFQ69G5FJ3";
const TERM_JOURNAL = "term-01ARZ3NDEKTSV4RRFFQ69G5FJ4";

const BLOCKED_ATTENTION = {
  heuristic: "codedon-fallback-attention/1",
  certainty: "heuristic" as const,
  reason: "blocked-prompt",
  pattern: "Continue? [y/N]",
  atMs: 1764740000500,
};

function layoutJson(
  tabs: Array<{ tabId: string; sessionId: string; label: string; kind: "shell" | "agent" | "app" }>,
): string {
  return JSON.stringify({
    version: 1,
    tabs: tabs.map((tab) => ({ ...tab, cwd: "C:/work/proj", tail: "" })),
    activeTabId: tabs[0]?.tabId,
    updatedAt: "2026-12-03T20:00:00.000Z",
  });
}

async function openTerminalDock(page: Page): Promise<void> {
  await expect(page.getByRole("navigation", { name: "Primary" })).toBeVisible();
  const region = page.getByRole("region", { name: "Terminal" }).first();
  await page.keyboard.press("Control+Shift+J");
  if (!(await region.isVisible().catch(() => false))) {
    await page.keyboard.press("Control+Shift+J");
  }
  await expect(region).toBeVisible({ timeout: 15_000 });
}

async function expectNoAxeViolations(page: Page): Promise<void> {
  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
  expect(results.violations, JSON.stringify(results.violations, null, 2)).toEqual([]);
}

test.describe("the durable fallback journal (capture: ide-terminal-restore)", () => {
  test("offers previous-run scrollback read-only and Reopen starts a fresh session with the recorded launch", async ({
    page,
  }) => {
    await installBridge(page, {
      terminal: {
        output: "pwsh: ready\r\n",
        fallback: {
          journals: [
            {
              sessionId: TERM_JOURNAL,
              commandLine: "claude --resume",
              argv: ["C:/bin/claude.cmd", "--resume"],
              cwd: "C:/work/proj",
              env: { CODEDON_MARKER: "value" },
              state: "exited",
              exitCode: 7,
              text: "earlier fallback output\r\nC:/work/proj> ",
            },
          ],
        },
      },
    });
    await page.goto("/");
    await openTerminalDock(page);

    // No live terminal is created automatically: the journal offer is the first thing.
    const offer = page.getByRole("dialog", { name: "Fallback journals" });
    await expect(offer).toBeVisible();
    await expect(offer).toContainText("history");
    await expect(offer).toContainText("process is gone");
    await expect(offer).toContainText("read-only");
    await expect(offer).toContainText("claude.cmd · proj");
    // The journal is read (read-only) and never attached as a live session.
    await offer.getByRole("button", { name: /Open read-only scrollback/ }).click();
    const readOnly = page.getByRole("group", { name: /read-only journal/ });
    await expect(readOnly).toBeVisible();
    await expect(readOnly).toContainText("The process is gone.");
    await expect(readOnly).toContainText("earlier fallback output");
    await expect(readOnly).toContainText("exited");
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        return calls.filter((call) => call.command === "terminal_fallback_restore").length;
      })
      .toBe(1);
    expect((await recordedCalls(page)).some((call) => call.command === "terminal_attach")).toBe(
      false,
    );

    // Reopen is a fresh session: the recorded argv/cwd/env travel on the attach request.
    await readOnly.getByRole("button", { name: /Reopen/ }).click();
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        return calls
          .filter((call) => call.command === "terminal_attach")
          .map(
            (call) => call.args as { argv?: string[]; cwd?: string; env?: Record<string, string> },
          )
          .map((body) => ({ argv: body.argv, cwd: body.cwd, env: body.env }));
      })
      .toContainEqual({
        argv: ["C:/bin/claude.cmd", "--resume"],
        cwd: "C:/work/proj",
        env: { CODEDON_MARKER: "value" },
      });
    await expect(readOnly).toBeHidden();
    await expectNoAxeViolations(page);
  });
});

test.describe("the documented fallback attention heuristic (capture: ide-terminal-inbox)", () => {
  test("labels a heuristic flag in the tab and inbox and raises one deduped toast", async ({
    page,
  }) => {
    await installBridge(page, {
      terminal: {
        output: "claude: ready\r\n",
        layout: layoutJson([
          { tabId: "tab-agent", sessionId: TERM_AGENT, label: "Claude Code", kind: "agent" },
          { tabId: "tab-shell", sessionId: TERM_SHELL, label: "pwsh · proj", kind: "shell" },
        ]),
        fallback: {
          sessions: [
            {
              sessionId: TERM_AGENT,
              alive: true,
              commandLine: "claude",
              cwd: "C:/work/proj",
              argv: ["claude"],
              attention: BLOCKED_ATTENTION,
            },
          ],
        },
      },
    });
    await page.goto("/");
    await openTerminalDock(page);
    const restore = page.getByRole("dialog", { name: "Restore terminals?" });
    await expect(restore).toBeVisible();
    await restore.getByRole("button", { name: "Restore all" }).click();

    // The heuristic status is labelled in the tab strip; it never claims a declared status.
    const strip = page.getByRole("group", { name: "Terminal tabs" });
    await expect(strip.getByRole("button", { name: /Claude Code/ })).toContainText(
      "needs you (heuristic)",
      { timeout: 15_000 },
    );
    const inboxButton = page
      .locator(".cd-terminal-actions")
      .getByRole("button", { name: /Sessions that need you/ });
    await expect(inboxButton).toContainText("1 need you");
    await inboxButton.click();
    const inbox = page.getByRole("dialog", { name: "Sessions that need you" });
    await expect(inbox).toBeVisible();
    await expect(inbox).toContainText("needs you · heuristic");

    // Focusing the shell leaves the agent unfocused: exactly one labelled toast, deduped.
    await inbox.getByRole("button", { name: "Close" }).click();
    await strip.getByRole("button", { name: /pwsh · proj/ }).click();
    await expect(page.getByText(/Claude Code: needs you \(heuristic\)/).first()).toBeVisible({
      timeout: 15_000,
    });
    await page.waitForTimeout(4_500);
    const bodies = (await recordedCalls(page))
      .filter((call) => call.command === "notification_show")
      .map((call) => (call.args as { request?: { body?: string } })?.request?.body ?? "");
    expect(
      bodies.filter((body) => body.includes("Claude Code: needs you (heuristic)")),
    ).toHaveLength(1);
    await expectNoAxeViolations(page);
  });
});

test.describe("Promote / Relaunch in the daemon", () => {
  test("relaunches a fallback session as a new daemon session with the same argv/cwd/env", async ({
    page,
  }) => {
    await installBridge(page, {
      terminal: {
        backend: "in-process",
        output: "pwsh: ready\r\n",
        layout: layoutJson([
          { tabId: "tab-fallback", sessionId: TERM_FALLBACK, label: "pwsh · proj", kind: "shell" },
        ]),
        fallback: {
          sessions: [
            {
              sessionId: TERM_FALLBACK,
              alive: true,
              commandLine: "pwsh -NoLogo",
              cwd: "C:/work/proj",
              argv: ["pwsh", "-NoLogo"],
              env: { CODEDON_MARKER: "value" },
            },
          ],
        },
      },
    });
    await page.goto("/");
    await openTerminalDock(page);
    // The saved fallback layout is offered (the process is live in this app run).
    const restore = page.getByRole("dialog", { name: "Restore terminals?" });
    await expect(restore).toBeVisible();
    await restore.getByRole("button", { name: "Restore all" }).click();
    const banner = page.getByRole("status").filter({ hasText: "In-process terminal fallback" });
    await expect(banner).toBeVisible();

    // The daemon becomes available: the mixed banner offers the one-click relaunch.
    await page.getByRole("button", { name: "Start the codedon terminal daemon" }).click();
    const mixed = page.getByRole("status").filter({
      hasText: "In-process fallback session(s) still running",
    });
    await expect(mixed).toBeVisible();
    await expect(mixed).toContainText("same argv, cwd and environment");
    await mixed.getByRole("button", { name: /Relaunch pwsh · proj in the daemon/ }).click();

    // The shell was asked to promote the source session, and the new id was attached with the
    // preserved launch facts — a new argv session, not a reattach of the old one.
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        return calls
          .filter((call) => call.command === "terminal_fallback_promote")
          .map((call) => (call.args as { sessionId?: string })?.sessionId);
      })
      .toEqual([TERM_FALLBACK]);
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        return calls
          .filter((call) => call.command === "terminal_attach")
          .map(
            (call) =>
              call.args as {
                sessionId?: string;
                argv?: string[];
                cwd?: string;
                env?: Record<string, string>;
              },
          )
          .filter((body) => body.sessionId === "term-fixture-promoted-01ARZ")
          .map((body) => ({ argv: body.argv, cwd: body.cwd, env: body.env }));
      })
      .toContainEqual({
        argv: ["pwsh", "-NoLogo"],
        cwd: "C:/work/proj",
        env: { CODEDON_MARKER: "value" },
      });
    // The promotion's honest line is announced (new session; cwd/env preserved).
    await expect(
      page.getByText(/relaunched fallback session .* in the daemon/).first(),
    ).toBeVisible({
      timeout: 15_000,
    });
    await expectNoAxeViolations(page);
  });

  test("a refused relaunch keeps the fallback session and says it was left running", async ({
    page,
  }) => {
    await installBridge(page, {
      terminal: {
        backend: "in-process",
        output: "pwsh: ready\r\n",
        layout: layoutJson([
          { tabId: "tab-fallback", sessionId: TERM_FALLBACK, label: "pwsh · proj", kind: "shell" },
        ]),
        fallback: {
          sessions: [
            {
              sessionId: TERM_FALLBACK,
              alive: true,
              commandLine: "pwsh -NoLogo",
              cwd: "C:/work/proj",
              argv: ["pwsh", "-NoLogo"],
            },
          ],
          promoteFails: true,
        },
      },
    });
    await page.goto("/");
    await openTerminalDock(page);
    await page
      .getByRole("dialog", { name: "Restore terminals?" })
      .getByRole("button", { name: "Restore all" })
      .click();
    await page.getByRole("button", { name: "Start the codedon terminal daemon" }).click();
    const mixed = page.getByRole("status").filter({
      hasText: "In-process fallback session(s) still running",
    });
    await expect(mixed).toBeVisible();
    await mixed.getByRole("button", { name: /Relaunch pwsh · proj in the daemon/ }).click();

    await expect(
      page
        .getByText(/Relaunch in the daemon failed: .*The fallback session was left running/)
        .first(),
    ).toBeVisible({ timeout: 15_000 });
    // The fallback session is still listed and no new session was attached.
    await expect(mixed.getByText("pwsh · proj")).toBeVisible();
    expect(
      (await recordedCalls(page)).some(
        (call) =>
          call.command === "terminal_attach" &&
          (call.args as { sessionId?: string })?.sessionId === "term-fixture-promoted-01ARZ",
      ),
    ).toBe(false);
    await expectNoAxeViolations(page);
  });
});
