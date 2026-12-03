/**
 * The phase B8.7 committed captures (Chromium = the WebView2 proxy).
 *
 * Two surfaces the old product captured: `ide-projects` (the project/clone/scrapbook rail with a
 * project's Status and Artifacts) and `ide-record` (the record action bar with "Use in project"
 * enabled — the B8.7 change to the B1 record surface).
 */
import { mkdirSync } from "node:fs";
import { join } from "node:path";

import { expect, test } from "@playwright/test";

import { openApp } from "./b8Helpers";

const CAPTURE_DIR = join(import.meta.dirname, "..", "..", "..", "docs", "evidence", "b8.7");

async function capture(page: Parameters<typeof openApp>[0], name: string): Promise<void> {
  mkdirSync(CAPTURE_DIR, { recursive: true });
  await page.screenshot({ path: join(CAPTURE_DIR, `${name}.png`), fullPage: true });
}

test.beforeEach(({ browserName }, testInfo) => {
  void browserName;
  test.skip(testInfo.project.name !== "chromium", "the committed captures are the Chromium set");
});

test("ide-projects: the Projects rail and a project's Status/Artifacts/Test", async ({ page }) => {
  await openApp(page, { projectTest: true });
  await page
    .getByRole("navigation", { name: "Primary" })
    .getByRole("button", { name: "Projects" })
    .click();
  const region = page.getByRole("region", { name: "Projects" });
  await region.getByRole("button", { name: /b8-app/ }).click();
  await expect(region.getByRole("region", { name: "Project detail" })).toContainText("bundle.zip");
  await expect(region.getByRole("region", { name: "Project detail" })).toContainText("Passed");
  await capture(page, "ide-projects");
});

test("ide-record: the action bar with Use in project enabled", async ({ page }) => {
  await openApp(page);
  await page
    .getByRole("navigation", { name: "Primary" })
    .getByRole("button", { name: "Library" })
    .click();
  await page.getByRole("button", { name: "Open AAF and OMF interchange" }).click();
  const record = page.getByRole("region", { name: "Record", exact: true });
  await record.getByRole("button", { name: "Use in project" }).click();
  await expect(page.getByRole("dialog", { name: "Use in project" })).toBeVisible();
  await capture(page, "ide-record");
});
