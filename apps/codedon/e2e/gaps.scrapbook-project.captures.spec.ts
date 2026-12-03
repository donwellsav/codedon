/**
 * Gap-phase committed captures (Chromium = the WebView2 proxy).
 *
 * Two surfaces the old capture set did not have and the two gaps introduce:
 *  - `ide-projects-test`: the project detail with the engine's test status and the **Test** action
 *    (the existing checks family run in the project's directory), beside Open jobs/Open problems;
 *  - `ide-scrapbook-report`: the scrapbook detail with the real report downloads (Markdown + the
 *    in-process PDF) and the report summary.
 *
 * `ide-projects` itself is refreshed by `parity.captures.spec.ts` (the same fixture now carries the
 * test check record); this file is the evidence for the two new actions.
 */
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { expect, test } from "@playwright/test";

import { openApp } from "./b8Helpers";

const CAPTURE_DIR = join(
  import.meta.dirname,
  "..",
  "..",
  "..",
  "docs",
  "evidence",
  "gaps-scrapbook-project",
);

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

test("ide-projects-test: the project detail with the engine's test status and the Test action", async ({
  page,
}) => {
  await openApp(page, { projectTest: true });
  await page
    .getByRole("navigation", { name: "Primary" })
    .getByRole("button", { name: "Projects" })
    .click();
  const region = page.getByRole("region", { name: "Projects" });
  await region.getByRole("button", { name: /b8-app/ }).click();
  const detail = region.getByRole("region", { name: "Project detail" });
  await expect(detail).toContainText("Passed");
  await expect(detail.getByRole("button", { name: "Test b8-app" })).toBeEnabled();
  await expect(detail.getByRole("button", { name: "Open problems" })).toBeEnabled();
  await capture(page, "ide-projects-test");
});

test("ide-scrapbook-report: the scrapbook detail with the Markdown/PDF report downloads", async ({
  page,
}) => {
  await openApp(page);
  await page
    .getByRole("navigation", { name: "Primary" })
    .getByRole("button", { name: "Projects" })
    .click();
  const region = page.getByRole("region", { name: "Projects" });
  await region.getByRole("tab", { name: /Scrapbooks/ }).click();
  await region.getByRole("button", { name: /demo-catalogue/ }).click();
  const detail = region.getByRole("region", { name: "Scrapbook detail" });
  await expect(detail).toContainText("PDF rendered on demand");
  await expect(
    detail.getByRole("button", { name: "Download PDF report for demo-catalogue" }),
  ).toBeEnabled();
  await expect(
    detail.getByRole("button", { name: "Download Markdown report for demo-catalogue" }),
  ).toBeEnabled();
  await capture(page, "ide-scrapbook-report");
});
