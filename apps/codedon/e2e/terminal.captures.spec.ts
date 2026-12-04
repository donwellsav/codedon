/**
 * Committed captures for the seven old `ide-terminal-*` surfaces (phase B8.2).
 *
 * These are **evidence artefacts**, not golden-image tests: each capture drives the production
 * bundle over the E2E bridge through the same state the corresponding Playwright assertion test
 * checks, then writes a PNG under `docs/evidence/b8.2/`. Only Chromium captures are committed
 * (WebView2 is the shipping webview on Windows; the WebKit suite proves the same surfaces with
 * assertions rather than a second set of images, because WKWebView is a proxy here — the step-6
 * evidence rule).
 */
import { mkdirSync } from "node:fs";
import { join } from "node:path";

import { expect, test, type Page } from "@playwright/test";

import { installBridge } from "./bridge";

const TERM_A = "term-01ARZ3NDEKTSV4RRFFQ69G5FAV";
const TERM_B = "term-01ARZ3NDEKTSV4RRFFQ69G5FAW";
const outputDir = join(import.meta.dirname, "..", "..", "..", "docs", "evidence", "b8.2");

function layoutJson(
  tabs: Array<{ tabId: string; sessionId: string; label: string; kind: "shell" | "agent" | "app" }>,
): string {
  return JSON.stringify({
    version: 1,
    tabs: tabs.map((tab) => ({ ...tab, cwd: "C:/work/proj", tail: "" })),
    activeTabId: tabs[0]?.tabId,
    updatedAt: "2026-12-02T20:00:00.000Z",
  });
}

async function openDock(page: Page): Promise<void> {
  await page.getByRole("navigation", { name: "Primary" }).waitFor();
  await page.keyboard.press("Control+Shift+J");
  const region = page.getByRole("region", { name: "Terminal" }).first();
  if (!(await region.isVisible().catch(() => false))) {
    await page.keyboard.press("Control+Shift+J");
  }
  await region.waitFor({ state: "visible" });
}

async function capture(page: Page, name: string): Promise<void> {
  mkdirSync(outputDir, { recursive: true });
  await page.screenshot({ path: join(outputDir, name), fullPage: false });
}

test.describe("terminal captures", () => {
  test.skip(({ browserName }) => browserName !== "chromium", "captures are the WebView2 proxy set");

  test("ide-terminal-launcher", async ({ page }) => {
    await installBridge(page, { terminal: { output: "pwsh: ready\r\n" } });
    await page.goto("/");
    await openDock(page);
    await page.getByRole("button", { name: "New terminal" }).click();
    await page.getByRole("dialog", { name: "New terminal" }).waitFor();
    await capture(page, "ide-terminal-launcher.png");
  });

  test("ide-terminal-agents", async ({ page }) => {
    await installBridge(page, {
      terminal: {
        sessions: [
          {
            sessionId: TERM_A,
            alive: true,
            declaredStatus: "working",
            cwd: "C:/work/proj",
            commandLine: "claude",
          },
        ],
        output: "claude: ready\r\n",
      },
    });
    await page.goto("/");
    await openDock(page);
    await page.getByRole("button", { name: "New terminal" }).click();
    await page
      .getByRole("dialog", { name: "New terminal" })
      .getByRole("button", { name: "Claude Code", exact: true })
      .click();
    await page
      .getByRole("group", { name: "Terminal tabs" })
      .getByRole("button", { name: /Claude Code/ })
      .waitFor();
    await capture(page, "ide-terminal-agents.png");
  });

  test("ide-terminal-live", async ({ page }) => {
    await installBridge(page, {
      terminal: {
        mode: "reattach",
        layout: layoutJson([
          { tabId: "tab-live", sessionId: TERM_A, label: "pwsh · proj", kind: "shell" },
        ]),
        sessions: [
          {
            sessionId: TERM_A,
            alive: true,
            cwd: "C:/work/proj",
            commandLine: "pwsh -NoLogo",
            output: "earlier output after a restart\r\nC:/work/proj> ",
          },
        ],
      },
    });
    await page.goto("/");
    await openDock(page);
    await page
      .getByRole("dialog", { name: "Restore terminals?" })
      .getByRole("button", { name: "Restore all" })
      .click();
    await page.getByRole("log", { name: "Terminal output log" }).waitFor();
    await capture(page, "ide-terminal-live.png");
  });

  test("ide-terminal-restore", async ({ page }) => {
    await installBridge(page, {
      terminal: {
        layout: layoutJson([
          { tabId: "tab-1", sessionId: TERM_A, label: "pwsh · proj", kind: "shell" },
          { tabId: "tab-2", sessionId: TERM_B, label: "Claude Code", kind: "agent" },
        ]),
        sessions: [],
      },
    });
    await page.goto("/");
    await openDock(page);
    await page.getByRole("dialog", { name: "Restore terminals?" }).waitFor();
    await capture(page, "ide-terminal-restore.png");
  });

  test("ide-terminal-paste-guard", async ({ page }) => {
    await installBridge(page, { terminal: { output: "pwsh: ready\r\n" } });
    await page.goto("/");
    await openDock(page);
    // Wait until the pane's paste listener exists (it is added after attach resolves).
    const log = page.getByRole("log", { name: "Terminal output log" }).first();
    await expect.poll(async () => (await log.textContent()) ?? "").toContain("pwsh: ready");
    const pane = page.locator(".cd-terminal-pane").first();
    await pane.waitFor({ state: "attached" });
    await pane.evaluate((element) => {
      const event = new Event("paste", { bubbles: true, cancelable: true });
      Object.defineProperty(event, "clipboardData", {
        // Multi-line **and** a control byte: the capture shows numbered lines, the `^C` escape and
        // the warning that names the tab/session and count.
        value: { getData: () => "git add .\ngit commit -m wip\ngit push\nrm -rf\u0003 build" },
      });
      element.dispatchEvent(event);
    });
    const dialog = page.getByRole("dialog", { name: /Run these 4 pasted lines\?/ });
    await dialog.waitFor();
    await dialog.getByText(/Sending 4 lines to/).waitFor();
    await capture(page, "ide-terminal-paste-guard.png");
  });

  test("ide-terminal-inbox", async ({ page }) => {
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
            commandLine: "cargo test",
          },
        ],
      },
    });
    await page.goto("/");
    await openDock(page);
    await page.getByRole("button", { name: /Sessions that need you/ }).click();
    await page.getByRole("dialog", { name: "Sessions that need you" }).waitFor();
    await capture(page, "ide-terminal-inbox.png");
  });

  test("ide-terminal-side-tabs", async ({ page }) => {
    const tabs = Array.from({ length: 8 }, (_unused, index) => ({
      tabId: `tab-${index}`,
      sessionId: `term-01ARZ3NDEKTSV4RRFFQ69G5F${String(index).padStart(2, "0")}`,
      label: `pwsh · proj ${index + 1}`,
      kind: "shell" as const,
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
    await openDock(page);
    await page
      .getByRole("dialog", { name: "Restore terminals?" })
      .getByRole("button", { name: "Restore all" })
      .click();
    await page.getByRole("group", { name: "Terminal tabs" }).waitFor();
    await capture(page, "ide-terminal-side-tabs.png");
  });
});
