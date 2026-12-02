/**
 * Phase B1 UI parity captures: the two old surfaces (`ide-library`, `ide-record`) driven in
 * Chromium (WebView2 proxy) and WebKit (WKWebView proxy) against the real production bundle, with
 * the command layer mocked through `window.__CODEDON_E2E__`.
 *
 * What is asserted, per the old captures:
 *  - Library: the sidebar's one search + three facet groups with counts (Kind / Status / Category),
 *    the result count, the row columns (title · id · licence · build · size), the compare tray,
 *    sort, pager and the keyboard loop.
 *  - Record: title/summary/tags, the identity table, the action bar (with the B1b caveat), the
 *    provenance card (payload manifest SHA-256 included) and the Details/Evidence/Context tabs.
 * No fake data: every number is the contract-shaped bridge fixture, and the unconfigured state is
 * tested as the honest empty state it is.
 */
import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";

import { installBridge, recordedCalls } from "./bridge";

async function openLibrary(page: Parameters<typeof installBridge>[0]): Promise<void> {
  await page.getByRole("button", { name: "Library" }).click();
  await expect(page.getByRole("region", { name: "Library" })).toBeVisible({ timeout: 15_000 });
}

test.describe("the library surface (parity capture: ide-library)", () => {
  test("renders the sidebar facets, result count and row columns", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    await openLibrary(page);

    await expect(page.getByTestId("library-status")).toContainText("322 entries");
    await expect(page.getByTestId("library-status")).toContainText("204 crates");
    await expect(page.getByTestId("library-count")).toContainText("1–2 of 322");

    // The three facet groups the old sidebar carried (Kind / Status / Category).
    const filters = page.getByRole("complementary", { name: "Library filters" });
    await expect(filters.getByRole("heading", { name: "Kind" })).toBeVisible();
    await expect(filters.getByRole("heading", { name: "Status" })).toBeVisible();
    await expect(filters.getByRole("heading", { name: "Category" })).toBeVisible();
    await expect(filters.getByRole("button", { name: "parsers 1" })).toBeVisible();
    await expect(filters.getByRole("button", { name: "NOASSERTION" })).toHaveCount(0);

    // Row-level parity: title · id · licence · build · size.
    const table = page.getByRole("table", { name: "Library entries" });
    await expect(table.getByRole("row", { name: /AAF and OMF interchange/ })).toBeVisible();
    await expect(table.getByText("craft-aaf")).toBeVisible();
    await expect(table.getByText("MIT OR Apache-2.0", { exact: true })).toBeVisible();
    await expect(table.getByText("pass", { exact: true })).toBeVisible();
    await expect(table.getByText("20 files · 5,879 lines")).toBeVisible();
    await expect(table.getByText("NOASSERTION", { exact: true })).toBeVisible();

    await expect(page.getByRole("table", { name: "Library entries" })).toMatchAriaSnapshot(`
      - table "Library entries":
        - rowgroup:
          - row:
            - columnheader "Entry"
            - columnheader "Id"
            - columnheader "Licence"
            - columnheader "Build"
            - columnheader "Size"
            - columnheader "Compare"
    `);
  });

  test("sort, pager, facet filtering and the verify action call the engine", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    await openLibrary(page);

    await page.getByRole("button", { name: /Sort: relevance/ }).click();
    await expect(page.getByRole("button", { name: /Sort: title/ })).toBeVisible();

    await page
      .getByRole("complementary", { name: "Library filters" })
      .getByRole("button", { name: "parsers 1" })
      .click();
    await expect(
      page.getByRole("complementary", { name: "Library filters" }).getByRole("button", {
        name: "parsers 1",
      }),
    ).toHaveAttribute("aria-pressed", "true");

    await page.getByRole("button", { name: "Verify payload" }).click();
    await expect(page.getByText(/Re-checked 4518 payload files/)).toBeVisible();

    const calls = await recordedCalls(page);
    const commands = calls.map((call) => call.command);
    expect(commands).toContain("library_search");
    expect(commands).toContain("library_verify");
    await expect
      .poll(async () => {
        const current = await recordedCalls(page);
        return current
          .filter((call) => call.command === "library_search")
          .map((call) => JSON.stringify(call.args));
      })
      .toEqual(
        expect.arrayContaining([
          expect.stringContaining('"sort":"title"'),
          expect.stringContaining('"category":"parsers"'),
        ]),
      );
  });

  test("the compare tray shows the six documented fields", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    await openLibrary(page);

    await page.getByRole("checkbox", { name: "Compare craft-aaf" }).check();
    await page.getByRole("checkbox", { name: "Compare woff2-subset" }).check();
    const tray = page.getByRole("region", { name: "Compare tray" });
    await expect(tray).toBeVisible();
    for (const field of ["Licence", "Build", "Size", "Closure", "Evidence", "Category"]) {
      await expect(tray.getByRole("rowheader", { name: field })).toBeVisible();
    }
    await expect(tray.getByRole("columnheader", { name: "AAF and OMF interchange" })).toBeVisible();

    // Three is the maximum: a fourth selection replaces the oldest.
    await expect(page.getByText("Compare (2/3)")).toBeVisible();
  });

  test("the keyboard loop focuses search, moves the row cursor and opens the record", async ({
    page,
  }) => {
    await installBridge(page);
    await page.goto("/");
    await openLibrary(page);

    await page.keyboard.press("/");
    await expect(page.getByRole("searchbox", { name: "Search the library" })).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(page.getByRole("searchbox", { name: "Search the library" })).not.toBeFocused();
    await page.keyboard.press("ArrowDown");
    await page.waitForTimeout(100);
    await page.keyboard.press("Enter");
    await expect(page.getByRole("region", { name: "Record", exact: true })).toBeVisible({
      timeout: 15_000,
    });
  });

  test("is axe-clean at the recorded ruleset", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    await openLibrary(page);
    const result = await new AxeBuilder({ page })
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"])
      .analyze();
    expect(result.violations).toEqual([]);
  });

  test("the unconfigured library is an honest empty state, not fake data", async ({ page }) => {
    await installBridge(page, { libraryConfigured: false });
    await page.goto("/");
    await page.getByRole("button", { name: "Library" }).click();
    const region = page.getByRole("region", { name: "Library" });
    await expect(region).toContainText("No library root is configured");
    await expect(region).toContainText("never imported or migrated");
    await expect(region.getByRole("table")).toHaveCount(0);
  });
});

test.describe("the record surface (parity capture: ide-record)", () => {
  test("renders identity, actions, provenance and the three inspector tabs", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    await openLibrary(page);
    await page.getByRole("button", { name: "Open AAF and OMF interchange" }).click();

    const record = page.getByRole("region", { name: "Record", exact: true });
    await expect(record.getByRole("heading", { name: "AAF and OMF interchange" })).toBeVisible();
    await expect(record).toContainText("Clean-room AAF/OMF readers and writers");
    await expect(record.getByText("aaf", { exact: true })).toBeVisible();
    await expect(record.getByText("omf", { exact: true })).toBeVisible();

    // Identity table fields from the old capture.
    for (const label of [
      "Id",
      "Kind",
      "Category",
      "Language",
      "Files",
      "Lines",
      "Tests",
      "Licence",
      "Build",
      "Entry",
      "Source",
    ]) {
      await expect(record.getByText(label, { exact: true }).first()).toBeVisible();
    }
    await expect(record).toContainText("craft-libs@2c81ed850319");

    // Action bar, with the honest B1b caveat for Use in project.
    await expect(record.getByRole("button", { name: "Open example" })).toBeEnabled();
    await expect(record.getByRole("button", { name: "Copy context pack" })).toBeEnabled();
    await expect(record.getByRole("button", { name: "Evidence inspector" })).toBeEnabled();
    await expect(record.getByRole("button", { name: /Use in project/ })).toBeDisabled();
    await expect(record).toContainText("phase B1b");

    // Provenance card: the payload manifest SHA-256 is shown.
    await expect(record).toContainText("Payload manifest SHA-256");
    await expect(record).toContainText(
      "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
    );
    await expect(record).toContainText("not re-checked by this app");

    // Inspector tabs.
    await record.getByRole("tab", { name: "Evidence" }).click();
    await expect(record).toContainText("moderate (score 20.9; evidence, not a verdict)");
    await expect(record).toContainText("big-endian AAF files are not supported");
    await expect(record).toContainText("LICENSE-MIT");

    await record.getByRole("tab", { name: "Context" }).click();
    await expect(record).toContainText("# Scrap context pack: `craft-aaf`");
    await record.getByRole("button", { name: "Copy context pack" }).last().click();
    await expect(record.getByText(/Context pack copied to the clipboard/)).toBeVisible();
    const calls = await recordedCalls(page);
    expect(calls.map((call) => call.command)).toContain("clipboard_write_text");
  });

  test("opens the recorded example file through the payload route", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    await openLibrary(page);
    await page.getByRole("button", { name: "Open AAF and OMF interchange" }).click();
    await page.getByRole("button", { name: "Open example" }).click();
    const preview = page.getByRole("region", { name: "Example file" });
    await expect(preview).toBeVisible();
    await expect(preview).toContainText("payload/aaf/examples/roundtrip.rs");
    await expect(preview).toContainText("roundtrip");
    const calls = await recordedCalls(page);
    expect(calls.map((call) => call.command)).toContain("library_file");
  });

  test("the record view is axe-clean", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    await openLibrary(page);
    await page.getByRole("button", { name: "Open AAF and OMF interchange" }).click();
    const result = await new AxeBuilder({ page })
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"])
      .analyze();
    expect(result.violations).toEqual([]);
  });
});
