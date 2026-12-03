/**
 * The phase B8.8 committed captures (Chromium = the WebView2 proxy).
 *
 * Three captures: `ide-agents` updated to the Chat/Review/Changes panel (Review open),
 * `ide-agent-changes` for the MCP wiring/history/adapter/receipt half, and `ide-terminal-agents`
 * updated to the preset launcher plus the AGENTS strip.
 */
import { mkdirSync } from "node:fs";
import { join } from "node:path";

import { expect, test, type Page } from "@playwright/test";

import { installBridge } from "./bridge";

const DIR = join(import.meta.dirname, "..", "..", "..", "docs", "evidence", "b8.8");

async function capture(page: Page, name: string): Promise<void> {
  mkdirSync(DIR, { recursive: true });
  await page.screenshot({ path: join(DIR, `${name}.png`), fullPage: true });
}

async function openAgents(page: Page): Promise<void> {
  await installBridge(page);
  await page.goto("/");
  await expect(page.getByTestId("engine-state")).toContainText("Ready");
  await page
    .getByRole("navigation", { name: "Primary" })
    .getByRole("button", { name: "Agents" })
    .click();
  await expect(page.getByRole("region", { name: "Agents" })).toBeVisible();
}

test.beforeEach(async ({ page }, testInfo) => {
  void page;
  test.skip(testInfo.project.name !== "chromium", "the committed captures are the Chromium set");
});

test("ide-agents: Chat / Review / Changes with the review open", async ({ page }) => {
  await openAgents(page);
  await page
    .getByRole("tablist", { name: "Agent surfaces" })
    .getByRole("tab", { name: "Review" })
    .click();
  await expect(page.getByRole("region", { name: "Agent review" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Accept hunk" })).toBeVisible();
  await capture(page, "ide-agents");
});

test("ide-agent-changes: presets, MCP wiring, history and adapters", async ({ page }) => {
  await openAgents(page);
  await page
    .getByRole("tablist", { name: "Agent surfaces" })
    .getByRole("tab", { name: "Changes" })
    .click();
  await expect(page.getByRole("region", { name: "Changes and agent setup" })).toBeVisible();
  await page.getByRole("button", { name: "Wire MCP…" }).first().click();
  await expect(page.getByRole("dialog")).toBeVisible();
  await capture(page, "ide-agent-mcp-trust");
  await page.getByRole("button", { name: "Cancel" }).click();
  await capture(page, "ide-agent-changes");
});

test("ide-terminal-agents: the preset launcher and the AGENTS strip", async ({ page }) => {
  await openAgents(page);
  await page
    .getByRole("tablist", { name: "Agent surfaces" })
    .getByRole("tab", { name: "Changes" })
    .click();
  await page.getByRole("button", { name: "Open the terminal launcher" }).click();
  const launcher = page.getByRole("dialog", { name: "New terminal" });
  await expect(launcher).toBeVisible();
  await expect(launcher.getByRole("button", { name: /Resume Claude Code/ })).toBeVisible();
  await page.screenshot({ path: join(DIR, "ide-terminal-launcher.png"), fullPage: true });
  await launcher.getByRole("button", { name: "Claude Code", exact: true }).click();
  await expect(page.getByRole("region", { name: "Agent tabs" })).toBeVisible();
  await capture(page, "ide-terminal-agents");
});
