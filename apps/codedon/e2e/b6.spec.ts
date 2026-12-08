/**
 * Phase B6 UI parity captures: Settings (appearance/editor/keys), settings search, About, the
 * command palette, quick open, Home/onboarding, the doctor and first-run.
 *
 * Run in both browser proxies (Chromium = WebView2, WebKit = WKWebView) like the other captures.
 * Every surface is asserted for roles/labels and with axe (wcag2a/aa); the keymap rebind proof
 * dispatches through the real renderer-first dispatcher (the bridge answers the shell commands).
 */
import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";

import { installBridge, recordedCalls } from "./bridge";

async function expectNoAxe(page: Page): Promise<void> {
  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
  expect(results.violations, JSON.stringify(results.violations, null, 2)).toEqual([]);
}

async function openSettings(page: Page): Promise<void> {
  await installBridge(page);
  await page.goto("/");
  await page.getByRole("button", { name: "Settings" }).click();
  await expect(page.getByRole("region", { name: "Settings" })).toBeVisible();
}

async function openSection(page: Page, name: string): Promise<void> {
  const rail = page.getByRole("tablist", { name: "Settings sections" });
  await rail.getByRole("tab", { name }).click();
}

test.describe("Settings (capture: ide-settings)", () => {
  test("paints the schema sections with live controls, no dead rows and no axe violations", async ({
    page,
  }) => {
    await openSettings(page);
    const region = page.getByRole("region", { name: "Settings" });
    await expect(region.getByText("Theme").first()).toBeVisible();
    await expect(region.getByRole("radio", { name: "Light" })).toBeVisible();
    // The deferred row is catalogued but never painted (the no-dead-controls rule).
    await expect(region.getByText("Format on save")).toHaveCount(0);
    const rows = region.locator("[data-setting-id]");
    const count = await rows.count();
    expect(count).toBeGreaterThan(0);
    for (let index = 0; index < count; index += 1) {
      await expect(
        rows.nth(index).locator("button, input, [role='switch'], [role='radiogroup']").first(),
      ).toBeVisible();
    }
    await openSection(page, "Editor");
    await expect(region.getByRole("switch", { name: "Insert spaces" })).toBeVisible();
    await openSection(page, "Keys");
    await expect(page.locator(".cd-keymap-table")).toBeVisible();
    await expectNoAxe(page);
  });

  test("the Network section toggles engine-mediated offline mode and shows the ledger", async ({
    page,
  }) => {
    await openSettings(page);
    await openSection(page, "Network");
    await expect(page.getByRole("region", { name: "Network egress" })).toBeVisible();
    await expect(page.getByTestId("egress-mode")).toContainText("online");
    const offline = page.getByRole("switch", { name: "Offline mode" });
    await offline.focus();
    await page.keyboard.press("Space");
    await expect(page.getByTestId("egress-mode")).toContainText("offline");
    await expect(page.getByRole("table", { name: "Egress ledger" })).toBeVisible();
    await expect(page.getByRole("table", { name: "Egress ledger" })).toContainText("mode.set");
    await expectNoAxe(page);
  });

  test("searches the catalog and opens the matching section", async ({ page }) => {
    await openSettings(page);
    const search = page.getByRole("searchbox", { name: "Search settings" });
    await search.fill("keymap");
    await expect(page.getByText(/matching row/)).toBeVisible();
    await page.getByRole("button", { name: /Open Keys/ }).click();
    await expect(page.locator(".cd-keymap-table")).toBeVisible();
    await expectNoAxe(page);
  });

  test("rebinds a command with the recorder and saves through the shell", async ({ page }) => {
    await openSettings(page);
    await openSection(page, "Keys");
    const table = page.locator(".cd-keymap-table");
    const firstChord = table.locator(".cd-keymap-chord").first();
    await firstChord.focus();
    await page.keyboard.press("Enter");
    await page.keyboard.press("Control+Alt+P");
    await page.keyboard.press("Enter");
    await expect
      .poll(
        async () =>
          (await recordedCalls(page)).filter((call) => call.command === "keymap_set_binding")
            .length,
      )
      .toBeGreaterThan(0);
    const call = (await recordedCalls(page)).find(
      (candidate) => candidate.command === "keymap_set_binding",
    );
    expect(JSON.stringify(call?.args)).toContain("Alt");
  });

  test("shows the About facts and opens the bundled licences", async ({ page }) => {
    await openSettings(page);
    await openSection(page, "About");
    await expect(page.getByText("a9ab05f")).toBeVisible();
    await expect(page.getByTestId("about-updates")).toContainText("no update channel");
    await page.getByRole("button", { name: "Third-party licences" }).click();
    const dialog = page.getByRole("dialog", { name: "Third-party licences" });
    await expect(dialog).toBeVisible();
    await expect(dialog.getByRole("tab", { name: "Rust workspace" })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    await expectNoAxe(page);
  });

  test("runs the doctor and reports the measured counts", async ({ page }) => {
    await openSettings(page);
    await openSection(page, "Help");
    await page.getByRole("button", { name: "Run doctor" }).click();
    await expect(page.getByText(/checks · \d+ ok/).first()).toBeVisible();
    await expect(page.locator(".cd-doctor-row[data-status]").first()).toBeVisible();
    await expectNoAxe(page);
  });
});

test.describe("the command palette and quick open (captures: palette, quickopen)", () => {
  test("opens the palette on its chord, filters commands and runs one", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    await page.keyboard.press("Control+Shift+P");
    const dialog = page.getByRole("dialog", { name: "Command palette" });
    await expect(dialog).toBeVisible();
    await page
      .getByRole("searchbox", { name: "Search commands, files and symbols" })
      .fill("restart");
    const restart = page.getByRole("option", { name: /Restart Engine/ });
    await expect(restart).toBeVisible();
    await restart.click();
    await expect
      .poll(
        async () =>
          (await recordedCalls(page)).filter((call) => call.command === "engine_restart").length,
      )
      .toBeGreaterThan(0);
    await expectNoAxe(page);
  });

  test("quick open lists recent files for an empty query and opens a ranked file", async ({
    page,
  }) => {
    await installBridge(page);
    await page.goto("/");
    await page.keyboard.press("Control+P");
    const dialog = page.getByRole("dialog", { name: "Quick open" });
    await expect(dialog).toBeVisible();
    const search = dialog.getByRole("searchbox");
    await expect(dialog.getByRole("option", { name: /README\.md/ })).toBeVisible();
    await search.fill("read");
    const option = dialog.getByRole("option", { name: /README\.md/ });
    await expect(option).toBeVisible();
    await option.click();
    await expect
      .poll(
        async () =>
          (await recordedCalls(page)).filter((call) => call.command === "document_open").length,
      )
      .toBeGreaterThan(0);
    await expectNoAxe(page);
  });
});

test.describe("Home, onboarding and first run (capture: home, first-run)", () => {
  test("shows recent workspaces, the start checklist and the setup facts", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    await page.getByRole("button", { name: "Home" }).click();
    const home = page.getByRole("region", { name: "Home" });
    await expect(home).toBeVisible();
    await expect(home.getByTestId("onboarding")).toBeVisible();
    await expect(home.getByText("Recent workspaces")).toBeVisible();
    await expect(home.getByRole("button", { name: "Open a folder…" })).toBeVisible();
    await expectNoAxe(page);
  });

  test("first run keeps the honest empty state and still reaches Settings", async ({ page }) => {
    await installBridge(page, { emptyWorkspaces: true });
    await page.goto("/");
    await page.getByRole("button", { name: "Home" }).click();
    const home = page.getByRole("region", { name: "Home" });
    await expect(home.getByTestId("home-empty")).toBeVisible();
    await page
      .getByRole("navigation", { name: "Primary" })
      .getByRole("button", { name: "Settings" })
      .click();
    await expect(page.getByRole("region", { name: "Settings" })).toBeVisible();
    await expectNoAxe(page);
  });
});
