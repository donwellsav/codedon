/**
 * Phase B8.11 committed captures (Chromium = the WebView2 proxy).
 *
 * Two new artefacts that have no old-capture name of their own:
 *  - `ide-start`: the Home "Start" surface (receipts strip + library starter cards + the clone and
 *    open-library actions), which fills the old `ide-home` partial;
 *  - `ide-tab-switcher`: the global MRU switcher list that Ctrl+Tab opens.
 *
 * `ide-home` and `ide-search` are updated in their existing capture suites
 * (`parity.captures.spec.ts`, `b8.captures.spec.ts`); this file adds the two surfaces the old
 * capture set did not have.
 */
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { expect, test } from "@playwright/test";

import { openApp, openMain, openReadme } from "./b8Helpers";

const CAPTURE_DIR = join(import.meta.dirname, "..", "..", "..", "docs", "evidence", "b8.11");

test.beforeEach(({ browserName }, testInfo) => {
  void browserName;
  test.skip(testInfo.project.name !== "chromium", "the committed captures are the Chromium set");
});

async function capture(page: Parameters<typeof openApp>[0], name: string): Promise<void> {
  mkdirSync(CAPTURE_DIR, { recursive: true });
  await page.screenshot({ path: join(CAPTURE_DIR, `${name}.png`), fullPage: true });
  const aria = await page.locator("body").ariaSnapshot();
  writeFileSync(join(CAPTURE_DIR, `${name}.aria.txt`), `${aria}\n`, "utf8");
}

test("ide-start: the receipts strip, the library starter cards and the Start actions", async ({
  page,
}) => {
  await openApp(page);
  await page
    .getByRole("navigation", { name: "Primary" })
    .getByRole("button", { name: "Home" })
    .click();
  const home = page.getByRole("region", { name: "Home" });
  await expect(home.getByTestId("home-receipt-row")).toHaveCount(3);
  await expect(home.getByTestId("home-starter-card")).toHaveCount(2);
  await expect(home.getByRole("button", { name: "Clone repository…" })).toBeVisible();
  await capture(page, "ide-start");
});

test("ide-start-dialog: the intent → project Start dialog", async ({ page }) => {
  await openApp(page);
  await page
    .getByRole("navigation", { name: "Primary" })
    .getByRole("button", { name: "Home" })
    .click();
  await page.getByTestId("home-starter-card").first().click();
  await expect(
    page.getByRole("dialog", { name: "Start a project from the library" }),
  ).toBeVisible();
  await capture(page, "ide-start-dialog");
});

test("ide-tab-switcher: the MRU switcher list after Ctrl+Tab", async ({ page }) => {
  await openApp(page);
  await openReadme(page);
  await openMain(page);
  await page.keyboard.press("Control+Tab");
  const switcher = page.getByTestId("tab-switcher");
  await expect(switcher).toBeVisible();
  await expect(switcher.getByTestId("tab-switcher-row")).toHaveCount(2);
  await capture(page, "ide-tab-switcher");
});
