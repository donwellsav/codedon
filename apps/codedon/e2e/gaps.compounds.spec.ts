/**
 * Schema revision 45: compound launch configurations (the browser evidence).
 *
 * Contract for this spec:
 *  - imported compounds appear in the Debug dock (the stored list is the engine's config truth);
 *  - a compound with a dangling reference is explained and its Start action is disabled;
 *  - Start compound sends `dap_compound_start` and the report shows **one row per referenced
 *    configuration**, with the started session and the typed per-member refusal (never a fake
 *    success);
 *  - the Debug dock is axe-clean (wcag2a/aa).
 *
 * Runs in both Playwright projects against the production bundle with the typed command bridge.
 */
import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";

import { installBridge, recordedCalls } from "./bridge";

async function openDebugDock(page: Page): Promise<void> {
  await page.getByRole("button", { name: "Debug" }).first().click();
  const tab = page.getByRole("tab", { name: "Debug" }).first();
  await tab.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("region", { name: "Debug" }).first()).toBeVisible({
    timeout: 10_000,
  });
}

test("compounds list, explain a dangling reference and start with per-member results", async ({
  page,
}) => {
  await installBridge(page, { dapCompoundMode: "partial" });
  await page.goto("/");
  await openDebugDock(page);

  // The stored compounds are the engine's config truth, with their member counts.
  const compounds = page.getByTestId("dap-compounds");
  await expect(compounds).toBeVisible();
  const list = page.getByRole("list", { name: "Stored compounds" });
  await expect(list).toContainText("Full stack");
  await expect(list).toContainText("Partial stack");
  await expect(list).toContainText("Dangling");

  // A compound that names a configuration with no stored row is explained, and never started.
  const dangling = list.getByRole("listitem").filter({ hasText: "Dangling" });
  await expect(dangling).toContainText("Not stored: C++: native");
  await expect(dangling.getByRole("button", { name: "Start compound" })).toBeDisabled();

  // Starting the partial compound reports both members: the session and the typed refusal.
  const partial = list.getByRole("listitem").filter({ hasText: "Partial stack" });
  await partial.getByRole("button", { name: "Start compound" }).click();
  const report = page.getByRole("group", { name: "Compound start report" });
  await expect(report).toBeVisible();
  await expect(report.getByRole("status")).toContainText(
    "Started 1 of 2 configurations for Partial stack; 1 refused.",
  );
  await expect(report).toContainText("session dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f01");
  await expect(report).toContainText("refused — dap_adapter_not_found");
  await expect(report).toContainText('no usable debug adapter "python"');

  const calls = await recordedCalls(page);
  const start = calls.find((call) => call.command === "dap_compound_start");
  expect(start?.args?.request).toMatchObject({ name: "Partial stack" });

  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
  expect(results.violations, JSON.stringify(results.violations, null, 2)).toEqual([]);
});

test("a successful compound starts its only member and reports the session", async ({ page }) => {
  await installBridge(page, { dapCompoundMode: "ok" });
  await page.goto("/");
  await openDebugDock(page);
  const list = page.getByRole("list", { name: "Stored compounds" });
  const full = list.getByRole("listitem").filter({ hasText: "Full stack" });
  await full.getByRole("button", { name: "Start compound" }).click();
  const report = page.getByRole("group", { name: "Compound start report" });
  await expect(report.getByRole("status")).toContainText(
    "Started 1 of 1 configuration for Full stack.",
  );
  await expect(report).toContainText("session dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f01");
});
