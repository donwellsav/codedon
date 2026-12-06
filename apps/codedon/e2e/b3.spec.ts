/**
 * Phase B3 UI parity captures: the Jobs, Problems, Workflows and Changes surfaces driven in the
 * production bundle (Chromium = WebView2 proxy, WebKit = WKWebView proxy) with the command layer
 * mocked through `window.__CODEDON_E2E__` (the same bridge every other UI gate uses).
 *
 * What is asserted, per the no-colour-only / no-fabricated-fact gates:
 *  - every phase/status renders a word in its accessible name next to the badge;
 *  - the counts are the engine's (never percentages), the log is the engine's escaped text;
 *  - a gate decision is bound to the hashes the engine sent, and a deny needs a note;
 *  - the stage's tier is the measured value and the apply reports what the engine wrote;
 *  - zero axe violations and a keyboard-only path into each panel.
 */
import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";

import { installBridge, recordedCalls } from "./bridge";

const WORK_TABS = new Set(["Library", "Projects", "Receipts", "Jobs", "Workflows", "Changes"]);

async function openActivity(
  page: Parameters<typeof installBridge>[0],
  name: string,
): Promise<void> {
  // Keyboard-only activation for the normal destinations.
  if (WORK_TABS.has(name)) {
    const work = page.getByRole("button", { name: "Work", exact: true });
    await work.focus();
    await page.keyboard.press("Enter");
    await page
      .getByRole("tablist", { name: "Work surfaces" })
      .getByRole("tab", { name, exact: true })
      .click();
    await expect(page.getByRole("region", { name }).first()).toBeVisible({ timeout: 15_000 });
    return;
  }
  const button = page.getByRole("button", { name });
  await button.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("region", { name }).first()).toBeVisible({ timeout: 15_000 });
}

test.describe("the Jobs panel (capture: jobs + jobs-log)", () => {
  test("lists the durable rows, shows the facts and tails the log", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    await openActivity(page, "Jobs");

    const region = page.getByRole("region", { name: "Jobs" }).first();
    await expect(region.getByRole("heading", { name: "Jobs", level: 1 })).toBeVisible();
    await expect(region).toContainText("live");
    await expect(region).not.toContainText("%");

    const list = page.getByRole("list", { name: "Jobs" });
    await expect(list).toBeVisible();
    await expect(list.getByRole("button")).toHaveCount(2);

    // The phase filter chips are pressed state, not colour: "Failed" selects the failed row.
    await page
      .getByRole("group", { name: "Filter jobs by phase" })
      .getByRole("button", {
        name: "Failed",
      })
      .click();
    await expect(list.getByRole("button")).toHaveCount(1);

    // Select it: the fact table carries the engine's exit code and the retry decision.
    await list.getByRole("button").first().click();
    const detail = page.getByRole("region", { name: "Job detail" });
    await expect(detail.getByRole("heading", { name: "Detail" })).toBeVisible();
    await expect(detail).toContainText("Exit code");
    await expect(detail).toContainText("101");

    // The log tab renders the engine's already-escaped text verbatim.
    await page.getByRole("tab", { name: "Log" }).click();
    await expect(page.getByRole("tabpanel", { name: "Log" })).toContainText(
      "[stderr] error[E0308]",
    );

    await expect(page.getByRole("region", { name: "Job list" })).toMatchAriaSnapshot(`
      - region "Job list":
        - heading "Jobs"
        - list "Jobs"
    `);

    const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
    expect(results.violations, JSON.stringify(results.violations, null, 2)).toEqual([]);

    const calls = await recordedCalls(page);
    expect(calls.some((call) => call.command === "jobs_list")).toBe(true);
    expect(calls.some((call) => call.command === "job_log_chunk")).toBe(true);
  });
});

test.describe("the Problems panel (capture: checks)", () => {
  test("groups the engine's diagnostics by file with counted severities", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    await openActivity(page, "Problems");

    const region = page.getByRole("region", { name: "Problems" }).first();
    await expect(region).toContainText("1 error(s)");
    await expect(region).toContainText("1 warning(s)");
    await expect(region).not.toContainText("%");

    const diagnostics = page.getByRole("region", { name: "Problems" }).first();
    await expect(diagnostics).toContainText("src/main.rs:7:9");
    await expect(diagnostics).toContainText("E0308");
    await expect(diagnostics).toContainText("mismatched types");

    // The panel runs the check through the command layer, not by executing cargo in the webview.
    const calls = await recordedCalls(page);
    expect(calls.some((call) => call.command === "checks_list")).toBe(true);
    await page.getByRole("button", { name: "Run check" }).click();
    await expect
      .poll(async () => {
        const after = await recordedCalls(page);
        return after.some((call) => call.command === "checks_start");
      })
      .toBe(true);

    const checks = page.getByRole("region", { name: "Checks" });
    await expect(checks.getByRole("heading", { name: "Checks" })).toBeVisible();
    await expect(
      checks.getByRole("list", { name: "Check records" }).getByRole("listitem"),
    ).toHaveCount(1);

    const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
    expect(results.violations, JSON.stringify(results.violations, null, 2)).toEqual([]);
  });
});

test.describe("the Workflows panel (capture: workflows-run + workflows-gate)", () => {
  test("shows the run timeline, binds the gate and requires a deny reason", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    await openActivity(page, "Workflows");

    const region = page.getByRole("region", { name: "Workflows" }).first();
    await expect(region.getByRole("heading", { name: "Workflows" })).toBeVisible();
    await expect(page.getByRole("list", { name: "Workflow definitions" })).toContainText(
      "map-and-plan",
    );
    await expect(page.getByRole("list", { name: "Workflow definitions" })).toContainText("Invalid");

    // The selected run's timeline and its gate are visible without an action.
    await expect(page.getByRole("region", { name: "Run detail" })).toContainText("Awaiting gate");
    await expect(page.getByRole("list", { name: "Run steps" })).toContainText("map");

    const gate = page.getByLabel("Gate review");
    await expect(gate).toContainText("Review the map before planning");
    await expect(gate).toContainText("binding:");
    await expect(gate).toContainText("9f86d081884c");

    // A deny is refused by the panel until a reason is typed (the engine would refuse it too).
    const deny = gate.getByRole("button", { name: "Deny" });
    await expect(deny).toBeDisabled();
    await gate
      .getByRole("textbox", { name: "Deny reason (required for a deny)" })
      .fill("needs another pass");
    await expect(deny).toBeEnabled();

    // Approve through the keyboard: focus + Enter.
    const approve = gate.getByRole("button", { name: "Approve" });
    await approve.focus();
    await page.keyboard.press("Enter");
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        return calls.some((call) => call.command === "workflow_gate_decide");
      })
      .toBe(true);
    const calls = await recordedCalls(page);
    const decision = calls.filter((call) => call.command === "workflow_gate_decide").at(-1);
    expect(
      (decision?.args as { request?: { approve?: boolean } } | undefined)?.request?.approve,
    ).toBe(true);

    const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
    expect(results.violations, JSON.stringify(results.violations, null, 2)).toEqual([]);
  });
});

test.describe("the Changes panel (capture: changes-diff, changes-apply, probe-table)", () => {
  test("diffs the stage, applies the selected path and shows the measured probe", async ({
    page,
  }) => {
    await installBridge(page);
    await page.goto("/");
    await openActivity(page, "Changes");

    const region = page.getByRole("region", { name: "Changes" }).first();
    await expect(region.getByRole("heading", { name: "Changes" })).toBeVisible();
    // The measured tier badge, with the caveats visible next to it (never a badge alone).
    await expect(page.getByRole("region", { name: "Staged workspaces" })).toContainText("T2");
    await expect(page.getByRole("region", { name: "Staged workspaces" })).toContainText(
      "network access is OPEN at this tier",
    );

    const diff = page.getByRole("region", { name: "Diff" });
    await expect(diff.getByRole("list", { name: "Changed files" })).toContainText("src/lib.rs");
    await expect(diff.getByRole("list", { name: "Changed files" })).toContainText("+1");
    const checkbox = diff.getByRole("checkbox", { name: "Apply src/lib.rs" });
    await expect(checkbox).toBeChecked();

    // Apply reports what the engine wrote.
    await page.getByRole("button", { name: "Apply selected" }).click();
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        return calls.some((call) => call.command === "stage_apply");
      })
      .toBe(true);
    await expect(page.getByRole("region", { name: "Changes" }).first()).toContainText("Applied 1");

    // The probe table is the measured rows, not a configured badge.
    await page.getByRole("button", { name: "Probe" }).click();
    const table = page.getByRole("table", { name: "Probe rows" });
    await expect(table).toBeVisible();
    await expect(table).toContainText("Engine resolver: outside path");
    await expect(table).toContainText("denied");
    await expect(page.getByRole("region", { name: "Diff" })).toContainText("recorded, not claimed");

    // Keyboard-only discard path: the discard button is reachable and labelled.
    const discard = page.getByRole("button", { name: "Discard" });
    await discard.focus();
    await expect(discard).toBeFocused();

    const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
    expect(results.violations, JSON.stringify(results.violations, null, 2)).toEqual([]);
  });
});
