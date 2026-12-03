/**
 * Phase B5 UI parity captures: the Tools activity (Tasks/Tools/Convert/Recipes/Scan) and the shared
 * bottom dock, driven in the production bundle (Chromium = WebView2 proxy, WebKit = WKWebView
 * proxy) with the command layer answered by `window.__CODEDON_E2E__`.
 *
 * What is asserted, per the no-fabricated-fact / no-colour-only rules:
 *  - the detected task list is the engine's, and a typed argument line becomes **argv values** —
 *    `; rm -rf /` is four values, never a command string;
 *  - a task run is a durable job and its log tail is the engine's escaped text;
 *  - a tool card carries the detection vocabulary, and a mutating action needs both the consent
 *    grant and the `confirm:"call"` token;
 *  - the convert sheet validates the filename and shows the dropped-content report;
 *  - a recipe run requires the explicit confirmation, and the README is the library's;
 *  - the scan table groups the engine's findings and never shows matched text (the engine never
 *    sends it);
 *  - the dock's four tabs are real React Aria tabs: keyboard traversal, a close control, and no
 *    axe violations.
 */
import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";

import { installBridge, recordedCalls } from "./bridge";

async function openToolsActivity(page: Parameters<typeof installBridge>[0]): Promise<void> {
  const button = page.getByRole("button", { name: "Tools" });
  await button.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("region", { name: "Tasks" }).first()).toBeVisible({
    timeout: 15_000,
  });
}

async function expectNoAxeViolations(page: Parameters<typeof installBridge>[0]): Promise<void> {
  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
  expect(results.violations, JSON.stringify(results.violations, null, 2)).toEqual([]);
}

test.describe("the Tools activity (capture: ide-tools)", () => {
  test("picks a task, sends argv values, runs it and tails the log", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    await openToolsActivity(page);

    // The five surfaces are tabs; Tasks is the default.
    for (const name of ["Tasks", "Tools", "Convert", "Recipes", "Security scan"]) {
      await expect(page.getByRole("tab", { name })).toBeVisible();
    }
    const tasksRegion = page.getByRole("region", { name: "Tasks" }).first();
    await expect(tasksRegion.getByRole("heading", { name: "Tasks", level: 1 })).toBeVisible();
    // The groups are the closed kind vocabulary, with the engine's counts.
    await expect(page.getByRole("region", { name: "Build tasks" })).toBeVisible();
    await expect(page.getByRole("region", { name: "Test tasks" })).toBeVisible();
    await expect(page.getByRole("region", { name: "Script tasks" })).toBeVisible();
    await expect(tasksRegion).toContainText("3 detected task(s)");

    // Pick the parametrized task: the argument line appears only for a task that declares one.
    await page.getByRole("button", { name: /Test cargo:test/ }).click();
    const detail = page.getByRole("region", { name: "Task detail" });
    await expect(detail).toContainText("cargo test");
    await expect(detail).toContainText("Run the test suite");

    // `; rm -rf /` must reach the engine as four separate argument values.
    await page.getByLabel("Arguments (one line; each value is one argv entry)").fill("; rm -rf /");
    await expect(page.getByLabel("Argument preview")).toContainText("4 argument value(s)");
    await page.getByRole("button", { name: "Run task" }).click();

    await expect(page.getByRole("region", { name: "Task job" })).toBeVisible();
    await expect(page.getByLabel("Task log")).toContainText("[stderr] error[E0308]");
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        return calls
          .filter((call) => call.command === "task_run")
          .map((call) => (call.args as { request?: { args?: string[] } })?.request?.args)
          .find((args) => args !== undefined);
      })
      .toEqual([";", "rm", "-rf", "/"]);

    // No call ever carries a combined shell string.
    const calls = await recordedCalls(page);
    for (const call of calls.filter((entry) => entry.command === "task_run")) {
      const args = (call.args as { request?: { args?: string[] } })?.request?.args ?? [];
      expect(args.every((value) => !value.includes(" ; ") && value !== "; rm -rf /")).toBe(true);
    }

    // The engine's warnings are shown, not swallowed.
    await expect(page.getByRole("region", { name: "Detection warnings" })).toContainText(
      "outside the root",
    );

    await expectNoAxeViolations(page);
  });

  test("shows the tool cards, gates consent and sends the confirm token", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    await openToolsActivity(page);
    await page.getByRole("tab", { name: "Tools" }).click();

    const region = page.getByRole("region", { name: "Tools" }).first();
    await expect(region.getByRole("heading", { name: "Tools", level: 1 })).toBeVisible();
    const cards = page.getByRole("list", { name: "Tool cards" });
    await expect(cards.locator(":scope > li")).toHaveCount(4);

    // The card paints the detection vocabulary as words, and an unproven version as "unverified".
    await expect(region).toContainText("Needs install (missing)");
    await expect(region).toContainText("Needs build (configured)");
    await expect(region).toContainText("unverified");

    // Without the grant the mutating action is disabled with a spoken reason.
    const reaCard = cards
      .getByRole("listitem")
      .filter({ has: page.getByRole("heading", { name: "REA", exact: true }) });
    await expect(reaCard.getByRole("button", { name: /Install REA 6.9.0/ })).toBeDisabled();
    await expect(reaCard).toContainText("grant consent for the mutating/network tier first");

    // Grant: the engine records it (Tier-0) and the card updates from the command layer.
    await reaCard.getByRole("button", { name: "Grant consent" }).click();
    await expect(reaCard).toContainText("Consent granted");
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        return calls.some((call) => call.command === "tool_consent");
      })
      .toBe(true);

    // Then the action runs with the explicit confirm token.
    await reaCard.getByRole("button", { name: /Install REA 6.9.0/ }).click();
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        const run = calls.find((call) => call.command === "tool_run");
        return (run?.args as { request?: { confirm?: string; action?: string } })?.request;
      })
      .toMatchObject({ action: "install", confirm: "call" });

    // The last-run block appears from the engine's record (the bridge's card state).
    await expect(region).toContainText("No run recorded for this tool yet.");

    await expectNoAxeViolations(page);
  });

  test("converts a document and reports what was dropped", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    await openToolsActivity(page);
    await page.getByRole("tab", { name: "Convert" }).click();

    const region = page.getByRole("region", { name: "Convert" }).first();
    await expect(region.getByRole("heading", { name: "Convert", level: 1 })).toBeVisible();
    await page.getByLabel("Document").setInputFiles({
      name: "report.md",
      mimeType: "text/markdown",
      buffer: Buffer.from("# Report\n"),
    });
    await expect(region).toContainText("report.md");
    await page.getByLabel("Target format").selectOption("html");
    await page.getByRole("button", { name: "Convert" }).click();

    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        const convert = calls.find((call) => call.command === "convert");
        return (convert?.args as { request?: { filename?: string; target?: string } })?.request;
      })
      .toMatchObject({ filename: "report.md", target: "html" });

    const result = page.getByRole("region", { name: "Conversion result" });
    await expect(result).toContainText("report.html");
    await expect(result).toContainText("41");
    await expect(result.getByRole("table", { name: "Dropped content" })).toContainText("images");
    await expect(result.getByLabel("Converted content")).toContainText("<h1>Report</h1>");

    await expectNoAxeViolations(page);
  });

  test("runs a recipe only after the explicit confirmation", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    await openToolsActivity(page);
    await page.getByRole("tab", { name: "Recipes" }).click();

    await expect(page.getByRole("list", { name: "Recipes" })).toBeVisible();
    await page.getByRole("button", { name: /PSD round trip/ }).click();
    const detail = page.getByRole("region", { name: "Recipe detail" });
    await expect(detail.getByLabel("Recipe README")).toContainText("Decodes a PSD");
    await expect(detail.getByRole("button", { name: "Run recipe" })).toBeDisabled();

    await page.getByLabel("I confirm this evidence run").check();
    await page.getByRole("button", { name: "Run recipe" }).click();
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        const run = calls.find((call) => call.command === "recipe_run");
        return (run?.args as { request?: { confirm?: string; allow_network?: boolean } })?.request;
      })
      .toMatchObject({ confirm: "call", allow_network: false });

    await expectNoAxeViolations(page);
  });

  test("groups the security scan's findings and never shows matched text", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    await openToolsActivity(page);
    await page.getByRole("tab", { name: "Security scan" }).click();

    await page.getByRole("button", { name: "Scan workspace" }).click();
    const result = page.getByRole("region", { name: "Scan result" });
    await expect(result).toContainText("4 finding(s) in 42 scanned file(s); 1 skipped");
    await expect(result).toContainText("the matched text is never returned");
    const table = result.getByRole("table", { name: "Findings by rule" });
    await expect(table).toContainText("aws_access_key_id");
    await expect(table).toContainText("2");
    const list = result.getByRole("list", { name: "Findings" });
    await expect(list).toContainText("src/config.rs:3");
    await expect(result.getByRole("list", { name: "Skipped files" })).toContainText(
      "assets/blob.bin — binary",
    );

    await expectNoAxeViolations(page);
  });
});

test.describe("the shared bottom dock (capture: dock-tabs)", () => {
  test("opens Tasks/Tools/Output by keyboard and traverses the tabs", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    await page.getByRole("button", { name: "Explorer" }).waitFor({ state: "visible" });

    // Phase B5's chord opens the dock on Tasks.
    await page.keyboard.press("Control+Shift+T");
    const dock = page.getByRole("region", { name: "Bottom dock" });
    await expect(dock).toBeVisible();
    const tablist = dock.getByRole("tablist", { name: "Bottom dock panels" });
    for (const name of ["Tasks", "Tools", "Output", "Debug"]) {
      await expect(tablist.getByRole("tab", { name })).toBeVisible();
    }
    await expect(dock.getByRole("region", { name: "Task picker" })).toBeVisible();

    // Roving focus: ArrowRight moves from Tasks to Tools and the Tools panel renders the cards.
    await tablist.getByRole("tab", { name: "Tasks" }).focus();
    await page.keyboard.press("ArrowRight");
    await expect(tablist.getByRole("tab", { name: "Tools" })).toBeFocused();
    await expect(dock.getByRole("tabpanel")).toContainText("REA");

    // The close control is a labelled button, and a closed dock leaves the accessibility tree.
    await dock.getByRole("button", { name: "Close the bottom dock" }).click();
    await expect(page.getByRole("region", { name: "Bottom dock" })).toHaveCount(0);

    await expectNoAxeViolations(page);
  });
});
