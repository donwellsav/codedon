/**
 * Schema revision 22 committed capture: `ide-inspect`, the Inspect activity (the desktop driver's
 * window list, accessibility tree, screenshot with element overlays, semantic actions, the tier-T2
 * consent gate and the action log). Chromium only, like the other committed captures.
 */
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { expect, test } from "@playwright/test";

import { openApp } from "./b8Helpers";

const CAPTURE_DIR = join(import.meta.dirname, "..", "..", "..", "docs", "evidence", "parity");

test.beforeEach(({ browserName }, testInfo) => {
  void browserName;
  test.skip(testInfo.project.name !== "chromium", "the committed captures are the Chromium set");
});

test("ide-inspect: the window list, tree, screenshot overlay, actions and action log", async ({
  page,
}) => {
  await openApp(page);
  await page
    .getByRole("navigation", { name: "Primary" })
    .getByRole("button", { name: "Inspect" })
    .click();
  const region = page.getByRole("region", { name: "Inspect" });
  await expect(region).toBeVisible();
  await region.getByRole("button", { name: /fakeapp\.exe/ }).click();
  const tree = page.getByRole("tree", { name: "Accessibility tree" });
  await tree.getByRole("treeitem", { name: /Name/ }).click();
  await page
    .getByRole("region", { name: "Element actions" })
    .getByRole("textbox", { name: "SetValue value" })
    .fill("Ada Lovelace");
  await page
    .getByRole("region", { name: "Element actions" })
    .getByRole("button", { name: "SetValue" })
    .click();
  await expect(page.getByRole("region", { name: "Last receipt" })).toContainText("set_value");
  await page
    .getByRole("region", { name: "Element actions" })
    .getByText(/I understand this sends real keyboard input/)
    .click();

  mkdirSync(CAPTURE_DIR, { recursive: true });
  await page.screenshot({ path: join(CAPTURE_DIR, "ide-inspect.png"), fullPage: true });
  const aria = await page.locator("body").ariaSnapshot();
  writeFileSync(join(CAPTURE_DIR, "ide-inspect.aria.txt"), `${aria}\n`, "utf8");
});
