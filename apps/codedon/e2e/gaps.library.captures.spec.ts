/**
 * Phase B1b committed captures (Chromium = the WebView2 proxy).
 *
 *  - `ide-library-extras`: the Extras surface (wiki rows + the honest unavailable index);
 *  - `ide-library-repos`: the native repository scraper (catalogue + search);
 *  - `ide-record-snippets`: the record's Snippets tab with real call sites/examples.
 *
 * The existing `ide-library`, `ide-record` and `ide-tools` parity captures are refreshed by
 * `parity.captures.spec.ts` (the Library nav and the record's fourth tab are visible in them).
 */
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { expect, test } from "@playwright/test";

import { openApp } from "./b8Helpers";

const CAPTURE_DIR = join(import.meta.dirname, "..", "..", "..", "docs", "evidence", "b8.12");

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

async function openLibrary(page: Parameters<typeof openApp>[0]): Promise<void> {
  await page
    .getByRole("navigation", { name: "Primary" })
    .getByRole("button", { name: "Library", exact: true })
    .click();
  await expect(page.getByRole("region", { name: "Library" })).toBeVisible({ timeout: 15_000 });
}

test("ide-library-extras: the seven indexes and an honest unavailable one", async ({ page }) => {
  await openApp(page);
  await openLibrary(page);
  await page
    .getByRole("navigation", { name: "Library surfaces" })
    .getByRole("button", { name: "Extras" })
    .click();
  await expect(page.getByRole("region", { name: "Library extras" })).toBeVisible();
  await expect(page.getByRole("table", { name: "Wiki pages rows" })).toBeVisible();
  await capture(page, "ide-library-extras");
});

test("ide-library-repos: the native repository catalogue and search", async ({ page }) => {
  await openApp(page);
  await openLibrary(page);
  await page
    .getByRole("navigation", { name: "Library surfaces" })
    .getByRole("button", { name: "Repositories" })
    .click();
  await expect(page.getByRole("region", { name: "Repositories" })).toBeVisible();
  await expect(page.getByTestId("repo-index-title")).toHaveText("craft-libs");
  await page.getByRole("searchbox", { name: "Search the repository catalogue" }).fill("src");
  await expect(page.getByTestId("repo-index-count")).toContainText("1 entries");
  await capture(page, "ide-library-repos");
});

test("ide-record-snippets: real call sites and examples with copy actions", async ({ page }) => {
  await openApp(page);
  await openLibrary(page);
  await page.getByRole("button", { name: "Open AAF and OMF interchange" }).click();
  const record = page.getByRole("region", { name: "Record", exact: true });
  await record.getByRole("tab", { name: "Snippets" }).click();
  await expect(record.getByTestId("record-snippet-count")).toContainText("3 of 3 snippets");
  await capture(page, "ide-record-snippets");
});
