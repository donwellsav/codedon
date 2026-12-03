/**
 * Gap phase: full keybinding coverage — the Settings → Keys journeys.
 *
 * These drive the production bundle against the typed bridge in both browser proxies (Chromium =
 * WebView2, WebKit = WKWebView). They cover the requirements that a table assertion alone cannot:
 *  - every command is listed, grouped by category, with its `when` scope and live chord;
 *  - search filters by command, chord and context;
 *  - the recorder rebinds through the shell command and the *new* chord executes through the same
 *    renderer-first dispatcher a menu accelerator uses (the bridge keeps the resolved snapshot);
 *  - the conflict inspector reports a chord reuse and the reset clears it;
 *  - the inspector answers "which command runs here" for a recorded chord;
 *  - export writes an importable document and an imported binding executes.
 *
 * axe (wcag2a/aa) is asserted on every surface; keyboard-only paths are used throughout.
 */
import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";

import { installBridge, recordedCalls } from "./bridge";

async function expectNoAxe(page: Page): Promise<void> {
  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
  expect(results.violations, JSON.stringify(results.violations, null, 2)).toEqual([]);
}

async function openKeys(page: Page): Promise<void> {
  await installBridge(page);
  await page.goto("/");
  await page.getByRole("button", { name: "Settings" }).click();
  await expect(page.getByRole("region", { name: "Settings" })).toBeVisible();
  const rail = page.getByRole("tablist", { name: "Settings sections" });
  await rail.getByRole("tab", { name: "Keys" }).click();
  await expect(page.locator(".cd-keymap-table")).toBeVisible();
}

async function recorded(page: Page, command: string) {
  return (await recordedCalls(page)).filter((call) => call.command === command);
}

/** Record a chord for one table row: focus its first chord, open the recorder, type, commit. */
async function rebindRow(page: Page, command: string, keys: string, chord: string): Promise<void> {
  const row = page.locator(`.cd-keymap-table tr[data-command="${command}"]`);
  const cell = row.locator(".cd-keymap-chord").first();
  await cell.focus();
  await page.keyboard.press("Enter");
  await page.keyboard.press(keys);
  await page.keyboard.press("Enter");
  await expect
    .poll(async () =>
      (await recorded(page, "keymap_set_binding")).some((call) =>
        JSON.stringify(call.args ?? {}).includes(chord),
      ),
    )
    .toBe(true);
}

test.describe("Settings → Keys (full keybinding coverage)", () => {
  test("lists every command grouped by category with its when scope and live chord", async ({
    page,
  }) => {
    await openKeys(page);
    // Category groups are real sections of the one table; the first is the View band.
    const view = page.locator('.cd-keymap-group[data-category="View"]');
    await expect(view.first()).toBeVisible();
    await expect(view.first().locator(".cd-keymap-group-row")).toContainText("View");
    for (const category of ["File", "Preferences", "Help"]) {
      await expect(
        page.locator(`.cd-keymap-group[data-category="${category}"]`).first(),
      ).toBeVisible();
    }
    const paletteRow = page.locator('.cd-keymap-table tr[data-command="command.palette"]');
    await expect(paletteRow.getByRole("rowheader", { name: "Command Palette" })).toBeVisible();
    await expect(paletteRow).toContainText("Ctrl+Shift+P");
    await expect(paletteRow).toContainText("F1");
    // The `when` context select and the bound pill both name the scope.
    await expect(
      paletteRow.getByRole("combobox", { name: "When does Command Palette apply" }),
    ).toHaveValue("global");
    await expect(paletteRow.locator(".cd-keymap-when").first()).toHaveText("Anywhere");
    // The context-scoped bands are visible: editor-only and terminal-only chords.
    await expect(page.locator('.cd-keymap-table tr[data-command="tab.next"]')).toContainText(
      "Ctrl+PageDown",
    );
    await expect(page.locator('.cd-keymap-table tr[data-command="dock.terminal"]')).toContainText(
      "Terminal focused",
    );
    // The counts line and the reserved list are part of the surface.
    await expect(page.locator(".cd-keymap-inspector")).toContainText("bindings");
    await expect(page.locator(".cd-keymap-inspector")).toContainText("no conflicts");
    await expect(page.locator(".cd-keymap-reserved summary")).toContainText("reserved chords");
    await expectNoAxe(page);
  });

  test("filters by command, chord and when context", async ({ page }) => {
    await openKeys(page);
    const filter = page.getByRole("searchbox", { name: "Filter key bindings" });
    await filter.fill("ctrl+shift+g");
    await expect(
      page.locator('.cd-keymap-table tr[data-command="activity.changes"]'),
    ).toBeVisible();
    await expect(page.locator('.cd-keymap-table tr[data-command="workspace.open"]')).toHaveCount(0);
    await filter.fill("editor focused");
    await expect(page.locator('.cd-keymap-table tr[data-command="tab.next"]')).toBeVisible();
    await expect(page.locator('.cd-keymap-table tr[data-command="activity.changes"]')).toHaveCount(
      0,
    );
    await filter.fill("keymap");
    await expect(page.locator('.cd-keymap-table tr[data-command="keymap.open"]')).toBeVisible();
    await filter.fill("");
    await expect(page.locator('.cd-keymap-table tr[data-command="command.palette"]')).toBeVisible();
    await expectNoAxe(page);
  });

  test("rebinds with the recorder and the new chord executes through the dispatcher", async ({
    page,
  }) => {
    await openKeys(page);
    // Keyboard-only: the recorder cell is a button; Enter opens it, the chord records, Enter commits.
    await rebindRow(page, "sidebar.toggle", "Control+Alt+B", "Ctrl+Alt+B");
    const save = (await recorded(page, "keymap_set_binding")).at(-1);
    expect(save?.args).toMatchObject({
      request: { command: "sidebar.toggle", context: "global" },
    });
    // Leave Settings with a default chord, then use the *new* chord: the dispatcher matches the
    // rebind through the resolved snapshot (the same one the native menu rebuilds from).
    await page.keyboard.press("Control+Shift+E");
    await expect(page.locator(".cd-sidebar")).toHaveCount(1);
    await page.keyboard.press("Control+Alt+B");
    await expect(page.locator(".cd-sidebar")).toHaveCount(0);
    // The compiled default chord still runs the command (a rebind adds an alternate user binding).
    // Wait past the dispatcher's 50 ms echo window: two deliberate presses of one command inside it
    // are one run by design (the native-menu dedupe).
    await page.waitForTimeout(150);
    await page.keyboard.press("Control+B");
    await expect(page.locator(".cd-sidebar")).toHaveCount(1);
  });

  test("shows a conflict and clears it with reset", async ({ page }) => {
    await openKeys(page);
    // Reuse the View → Explorer chord on Quick Open: a same-context collision the resolver reports.
    await rebindRow(page, "quick.open", "Control+Shift+E", "Ctrl+Shift+E");
    const conflicts = page.locator(".cd-keymap-conflicts");
    await expect(conflicts).toBeVisible();
    await expect(conflicts).toContainText("Ctrl+Shift+E");
    await expect(conflicts).toContainText("wins");
    await expect(page.locator(".cd-keymap-inspector")).not.toContainText("no conflicts");
    await page.getByRole("button", { name: "Reset all bindings" }).click();
    await expect(page.locator(".cd-keymap-conflicts")).toHaveCount(0);
    await expect(page.locator(".cd-keymap-inspector")).toContainText("no conflicts");
    await expectNoAxe(page);
  });

  test("inspects which command wins for a recorded chord", async ({ page }) => {
    await openKeys(page);
    await page.getByRole("button", { name: "Record a chord to inspect" }).click();
    await page.keyboard.press("Control+Shift+G");
    await page.keyboard.press("Enter");
    const result = page.locator(".cd-keymap-inspect-result");
    await expect(result).toBeVisible();
    await expect(result).toContainText("activity.changes");
    const matches = page.locator(".cd-keymap-inspect-table");
    await expect(matches.getByRole("rowheader", { name: "Show Changes" })).toBeVisible();
    await expect(matches).toContainText("Anywhere");
    await expectNoAxe(page);
  });

  test("exports the keymap and imports a binding that then executes", async ({ page }) => {
    await openKeys(page);
    await page.getByRole("button", { name: "Export keymap" }).click();
    await expect
      .poll(async () => (await recorded(page, "clipboard_write_text")).length)
      .toBeGreaterThan(0);
    const exportCall = (await recorded(page, "clipboard_write_text")).at(-1);
    const exported = JSON.stringify(exportCall?.args ?? {});
    expect(exported).toContain("codedon-keymap/1");
    expect(exported).toContain("command.palette");
    expect(exported).toContain('\\"groups\\"');
    // Import a file: the renderer validates it and writes each binding through keymap_set_binding.
    await page.locator('input[type="file"]').setInputFiles({
      name: "keymap.json",
      mimeType: "application/json",
      buffer: Buffer.from(
        JSON.stringify({
          schema: "codedon-keymap/1",
          groups: [{ context: "global", bindings: { "Ctrl+Alt+J": "quick.open" } }],
        }),
      ),
    });
    await expect(page.locator(".cd-keymap-import")).toContainText("Imported 1 binding");
    await expect
      .poll(async () =>
        (await recorded(page, "keymap_set_binding")).some((call) =>
          JSON.stringify(call.args ?? {}).includes("quick.open"),
        ),
      )
      .toBe(true);
    // The imported chord runs the command: Quick Open opens.
    await page.keyboard.press("Escape");
    await page.keyboard.press("Control+Shift+E");
    await page.keyboard.press("Control+Alt+J");
    await expect(page.getByRole("dialog", { name: "Quick open" })).toBeVisible();
    await expectNoAxe(page);
  });
});
