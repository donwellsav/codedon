/**
 * Gap phase reposcrap committed captures (Chromium = the WebView2 proxy).
 *
 *  - `ide-reposcrap`: the Scrapbooks surface over the extracted fixture book (candidate table,
 *    honest build/index-only labels, search);
 *  - `ide-reposcrap-refresh`: the same book after a dry-run refresh (the candidate-level plan).
 *
 * The PNG and the accessibility snapshot are written into `docs/evidence/reposcrap/`.
 */
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { expect, test } from "@playwright/test";

import { openApp } from "./b8Helpers";

const CAPTURE_DIR = join(import.meta.dirname, "..", "..", "..", "docs", "evidence", "reposcrap");

test.beforeEach(({ page }, testInfo) => {
  void page;
  test.skip(testInfo.project.name !== "chromium", "the committed captures are the Chromium set");
});

async function capture(page: Parameters<typeof openApp>[0], name: string): Promise<void> {
  mkdirSync(CAPTURE_DIR, { recursive: true });
  await page.screenshot({ path: join(CAPTURE_DIR, `${name}.png`), fullPage: true });
  const aria = await page.locator("body").ariaSnapshot();
  writeFileSync(join(CAPTURE_DIR, `${name}.aria.txt`), `${aria}\n`, "utf8");
}

async function openScrapbooks(page: Parameters<typeof openApp>[0]): Promise<void> {
  await page
    .getByRole("navigation", { name: "Primary" })
    .getByRole("button", { name: "Library", exact: true })
    .click();
  await expect(page.getByRole("region", { name: "Library" })).toBeVisible({ timeout: 15_000 });
  await page
    .getByRole("navigation", { name: "Library surfaces" })
    .getByRole("button", { name: "Scrapbooks" })
    .click();
  await expect(page.getByRole("region", { name: "Scrapbooks" })).toBeVisible();
}

test("ide-reposcrap: the extracted scrapbook and its candidate evidence", async ({ page }) => {
  await openApp(page);
  await openScrapbooks(page);
  const scrapbooks = page.getByRole("region", { name: "Scrapbooks" });
  await scrapbooks.getByRole("button", { name: /ripgrep/ }).click();
  await expect(scrapbooks.getByTestId("reposcrap-title")).toHaveText("ripgrep");
  await expect(scrapbooks.getByRole("table", { name: "Scrapbook candidates" })).toContainText(
    "crate-grep",
  );
  await expect(scrapbooks.getByRole("table", { name: "Scrapbook candidates" })).toContainText(
    "cargo check passed",
  );
  await scrapbooks.getByRole("searchbox", { name: "Search catalogued code" }).fill("fn search");
  await scrapbooks.getByRole("button", { name: "Search", exact: true }).click();
  await expect(scrapbooks.getByTestId("reposcrap-search")).toBeVisible();
  await capture(page, "ide-reposcrap");
});

test("ide-reposcrap-refresh: the dry-run plan", async ({ page }) => {
  await openApp(page);
  await openScrapbooks(page);
  const scrapbooks = page.getByRole("region", { name: "Scrapbooks" });
  await scrapbooks.getByRole("button", { name: /ripgrep/ }).click();
  await scrapbooks.getByRole("button", { name: "Refresh dry run" }).click();
  await expect(scrapbooks.getByTestId("reposcrap-plan")).toBeVisible();
  await expect(scrapbooks.getByTestId("reposcrap-plan")).toContainText("changed");
  await capture(page, "ide-reposcrap-refresh");
});
