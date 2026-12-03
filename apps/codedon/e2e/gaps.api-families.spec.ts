/**
 * Gap work — the missing engine API families as a UI surface (schema revision 25).
 *
 * The engine now serves `/v1/status`, `/v1/engine`, `/v1/overview`, `/v1/connect`, `/v1/watch` and
 * the offline `/v1/help` catalog. The Help activity consumes the catalog and About consumes the
 * engine detail probe; this spec drives the production bundle through the typed bridge in Chromium
 * (the WebView2 proxy) and WebKit (the WKWebView proxy), and writes the committed Chromium capture.
 */
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { expect, test, type Page } from "@playwright/test";

import { expectNoAxe, openApp } from "./b8Helpers";

const CAPTURE_DIR = join(
  import.meta.dirname,
  "..",
  "..",
  "..",
  "docs",
  "evidence",
  "gaps-api-families",
);

function primary(page: Page) {
  return page.getByRole("navigation", { name: "Primary" });
}

test.describe("the Help activity", () => {
  test("lists the nine offline topics, filters them and reads one", async ({ page }) => {
    await openApp(page);
    await primary(page).getByRole("button", { name: "Help" }).click();
    const region = page.getByRole("region", { name: "Help" });
    await expect(region).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId("help-count")).toHaveText("9 topics");
    const topics = region.getByRole("listbox", { name: "Help topics" });
    await expect(topics.getByRole("option")).toHaveCount(9);
    await expect(topics.getByRole("option").first()).toContainText("Keyboard");

    // The engine's offline filter is server-side: the count and the rows both reflect the query.
    const search = region.getByRole("searchbox", { name: "Search help" });
    await search.fill("receipt");
    await expect(page.getByTestId("help-count")).toHaveText("1 topic");
    await expect(topics.getByRole("option")).toHaveCount(1);
    await expect(topics.getByRole("option").first()).toContainText("Receipts");

    await search.fill("");
    await expect(page.getByTestId("help-count")).toHaveText("9 topics");
    await topics.getByRole("option", { name: /Terminal/ }).click();
    const reader = region.getByRole("article", { name: "Terminal" });
    await expect(reader.getByRole("heading", { name: "Terminal", level: 2 })).toBeVisible();
    await expect(reader).toContainText("durable");
    await expect(reader).toContainText("docs/help/terminal.md");
  });

  test("keeps the axe gate at zero violations", async ({ page }) => {
    await openApp(page);
    await primary(page).getByRole("button", { name: "Help" }).click();
    await expect(page.getByRole("region", { name: "Help" })).toBeVisible();
    await page.getByRole("searchbox", { name: "Search help" }).fill("terminal");
    await expect(page.getByRole("listbox", { name: "Help topics" })).toBeVisible();
    await expectNoAxe(page);
  });

  test("captures ide-help", async ({ page }, testInfo) => {
    test.skip(testInfo.project.name !== "chromium", "the committed captures are the Chromium set");
    await openApp(page);
    await primary(page).getByRole("button", { name: "Help" }).click();
    const region = page.getByRole("region", { name: "Help" });
    await expect(region).toBeVisible({ timeout: 15_000 });
    await region
      .getByRole("listbox", { name: "Help topics" })
      .getByRole("option", { name: /Terminal/ })
      .click();
    const reader = region.getByRole("article", { name: "Terminal" });
    await expect(reader.getByRole("heading", { name: "Terminal", level: 2 })).toBeVisible();
    await expect(reader).toContainText("durable");
    mkdirSync(CAPTURE_DIR, { recursive: true });
    await page.screenshot({ path: join(CAPTURE_DIR, "ide-help.png"), fullPage: true });
    const aria = await page.locator("body").ariaSnapshot();
    writeFileSync(join(CAPTURE_DIR, "ide-help.aria.txt"), `${aria}\n`, "utf8");
  });
});

test.describe("About reads the engine detail probe", () => {
  test("shows the engine build, data directory and limits", async ({ page }) => {
    await openApp(page);
    await primary(page).getByRole("button", { name: "About and diagnostics" }).click();
    const dialog = page.getByRole("dialog", { name: "About codedon" });
    await expect(dialog).toBeVisible();
    await expect(dialog.getByText("Engine build and limits")).toBeVisible();
    await expect(dialog.getByText("release · windows/x86_64")).toBeVisible();
    await expect(dialog.getByText("5ffc4b0")).toBeVisible();
    await expect(dialog.getByText("Data directory (engine)")).toBeVisible();
    await expect(dialog.getByText("16,777,216 bytes")).toBeVisible();
    await expectNoAxe(page);
  });
});
