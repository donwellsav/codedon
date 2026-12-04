/**
 * Gap phase reposcrap browser gate: the Scrapbooks surface (add → scan → extract → refresh,
 * search/context/report).
 *
 * Everything runs against the production Vite bundle through the typed `window.__CODEDON_E2E__`
 * bridge (Chromium = WebView2 proxy, WebKit = WKWebView proxy). The assertions are the engine
 * commands the panel issues, the honest labels it paints, accessibility (axe wcag2a/2aa) and
 * keyboard operation. The committed captures are written by `gaps.reposcrap.captures.spec.ts`.
 */
import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";

import { openApp } from "./b8Helpers";
import { recordedCalls } from "./bridge";

async function openLibrary(page: Page): Promise<void> {
  await page
    .getByRole("navigation", { name: "Primary" })
    .getByRole("button", { name: "Library", exact: true })
    .click();
  await expect(page.getByRole("region", { name: "Library" })).toBeVisible({ timeout: 15_000 });
}

async function openScrapbooks(page: Page): Promise<void> {
  await openLibrary(page);
  await page
    .getByRole("navigation", { name: "Library surfaces" })
    .getByRole("button", { name: "Scrapbooks" })
    .click();
  await expect(page.getByRole("region", { name: "Scrapbooks" })).toBeVisible();
}

async function axe(page: Page): Promise<void> {
  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
  expect(results.violations).toEqual([]);
}

function commands(page: Page): Promise<string[]> {
  return recordedCalls(page).then((calls) => calls.map((call) => call.command));
}

test.describe("Reposcrap scrapbooks (gap phase)", () => {
  test("lists the books, scans, extracts and shows the plan through engine jobs", async ({
    page,
  }) => {
    await openApp(page);
    await openScrapbooks(page);

    const scrapbooks = page.getByRole("region", { name: "Scrapbooks" });
    const rail = scrapbooks.getByRole("group", { name: "Scrapbooks" });
    // The extracted book is selected first (newest clone date) and its engine row is painted.
    await expect(rail.getByRole("button", { name: /demo/ })).toBeVisible();
    await expect(rail.getByRole("button", { name: /ripgrep/ })).toBeVisible();
    // Select the extracted book and assert the recorded state.
    await rail.getByRole("button", { name: /ripgrep/ }).click();
    await expect(scrapbooks.getByTestId("reposcrap-title")).toHaveText("ripgrep");
    await expect(scrapbooks.getByText(/extracted/)).toBeVisible();
    await expect(scrapbooks.getByText(/policy permissive/)).toBeVisible();
    await expect(scrapbooks.getByRole("table", { name: "Scrapbook candidates" })).toContainText(
      "crate-grep",
    );
    // The index-only candidate says why, and the build label is honest.
    await expect(scrapbooks.getByRole("table", { name: "Scrapbook candidates" })).toContainText(
      "index-only",
    );
    await expect(scrapbooks.getByRole("table", { name: "Scrapbook candidates" })).toContainText(
      "cargo check passed",
    );

    // Scan/Extract are engine calls; the panel polls job_get until it settles.
    await scrapbooks.getByRole("button", { name: "Scan", exact: true }).click();
    await expect
      .poll(() => commands(page))
      .toEqual(expect.arrayContaining(["reposcrap_scan", "job_get"]));
    await expect(scrapbooks.getByTestId("reposcrap-notice")).toContainText("Scan finished");

    await scrapbooks.getByRole("button", { name: "Extract", exact: true }).click();
    await expect.poll(() => commands(page)).toEqual(expect.arrayContaining(["reposcrap_extract"]));
    await expect(scrapbooks.getByTestId("reposcrap-notice")).toContainText("Extract finished");
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        const extract = calls.find((call) => call.command === "reposcrap_extract");
        return JSON.stringify(extract?.args ?? {});
      })
      .toContain('"confirm":"call"');

    // A dry run returns the plan and writes nothing (the panel paints the candidate diff).
    await scrapbooks.getByRole("button", { name: "Refresh dry run" }).click();
    await expect(scrapbooks.getByTestId("reposcrap-plan")).toBeVisible();
    await expect(scrapbooks.getByTestId("reposcrap-plan")).toContainText("crate-grep");
    await expect(scrapbooks.getByTestId("reposcrap-notice")).toContainText("Dry run");

    // Apply: the panel asks for the job and reports the applied refresh.
    await scrapbooks.getByRole("button", { name: "Refresh", exact: true }).click();
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        const refreshes = calls.filter((call) => call.command === "reposcrap_refresh");
        return JSON.stringify(refreshes.at(-1)?.args ?? {});
      })
      .toContain('"dry_run":false');
    await expect(scrapbooks.getByTestId("reposcrap-notice")).toContainText("Refresh applied");

    // Report downloads use the engine's exact bytes (the shell returns base64).
    await scrapbooks.getByRole("button", { name: "Report .md" }).click();
    await expect.poll(() => commands(page)).toEqual(expect.arrayContaining(["reposcrap_report"]));
    await expect(scrapbooks.getByTestId("reposcrap-notice")).toContainText("Downloaded");

    // Context pack: a real engine call, bounded and shown verbatim.
    await scrapbooks.getByRole("button", { name: "Context pack for crate-grep" }).click();
    await expect(scrapbooks.getByTestId("reposcrap-context")).toContainText("Context pack");
    await expect(scrapbooks.getByTestId("reposcrap-context")).toContainText("crate-grep");
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        const context = calls.find((call) => call.command === "reposcrap_context");
        return JSON.stringify(context?.args ?? {});
      })
      .toContain('"id":"crate-grep"');

    // Search: FTS mode, an extension filter, and the hit line.
    await scrapbooks.getByRole("searchbox", { name: "Search catalogued code" }).fill("fn search");
    await scrapbooks.getByRole("textbox", { name: "Extensions" }).fill("rs");
    await scrapbooks.getByRole("button", { name: "Search", exact: true }).click();
    await expect(scrapbooks.getByTestId("reposcrap-search")).toContainText(
      "crates/grep/src/lib.rs",
    );
    await expect(scrapbooks.getByTestId("reposcrap-search")).toContainText("fts5");
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        const search = calls.find((call) => call.command === "reposcrap_search");
        return JSON.stringify(search?.args ?? {});
      })
      .toContain('"ext":"rs"');

    await axe(page);
  });

  test("shows the persisted index, rebuilds it, checks the clone and persists auto-refresh", async ({
    page,
  }) => {
    await openApp(page);
    await openScrapbooks(page);
    const scrapbooks = page.getByRole("region", { name: "Scrapbooks" });
    const rail = scrapbooks.getByRole("group", { name: "Scrapbooks" });
    await rail.getByRole("button", { name: /ripgrep/ }).click();
    await expect(scrapbooks.getByTestId("reposcrap-title")).toHaveText("ripgrep");

    // The stored per-book index status is painted from the row, never guessed from the query.
    await expect(scrapbooks.getByTestId("reposcrap-index")).toContainText("index ready");
    await expect(scrapbooks.getByTestId("reposcrap-index")).toContainText("4,210 lines");
    await expect(scrapbooks.getByTestId("reposcrap-watcher")).toContainText("watching 2 clone(s)");
    await expect(scrapbooks.getByTestId("reposcrap-update")).toContainText("up to date");

    // Refresh index is the durable reindex job (the engine rebuilds; the panel polls job_get).
    await scrapbooks.getByRole("button", { name: "Refresh index" }).click();
    await expect.poll(() => commands(page)).toEqual(expect.arrayContaining(["reposcrap_reindex"]));
    await expect(scrapbooks.getByTestId("reposcrap-notice")).toContainText("Index rebuilt");

    // Check now runs the engine's fetch/compare and paints the update-available state.
    await scrapbooks.getByRole("button", { name: "Check now" }).click();
    await expect.poll(() => commands(page)).toEqual(expect.arrayContaining(["reposcrap_check"]));
    await expect(scrapbooks.getByTestId("reposcrap-update")).toContainText("update available");
    await expect(rail.getByTestId("reposcrap-update-ripgrep")).toBeVisible();
    await expect(scrapbooks.getByTestId("reposcrap-notice")).toContainText("Update available");

    // The auto-refresh preference is persisted through the engine, not held in the panel.
    const autoRefresh = scrapbooks.getByRole("checkbox", {
      name: "Auto-refresh when the clone advances",
    });
    await expect(autoRefresh).not.toBeChecked();
    await autoRefresh.check();
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        const watch = calls.find((call) => call.command === "reposcrap_watch");
        return JSON.stringify(watch?.args ?? {});
      })
      .toContain('"auto_refresh":true');
    await expect(autoRefresh).toBeChecked();
    await expect(scrapbooks.getByTestId("reposcrap-notice")).toContainText("Auto-refresh on");
    await axe(page);
  });

  test("validates the add form, sends the confirm token and deletes a book", async ({ page }) => {
    await openApp(page);
    await openScrapbooks(page);
    const scrapbooks = page.getByRole("region", { name: "Scrapbooks" });

    await scrapbooks.getByRole("button", { name: "Add scrapbook…" }).click();
    await scrapbooks.getByRole("button", { name: "Clone into a scrapbook" }).click();
    await expect(scrapbooks.getByRole("alert")).toContainText("Paste a git URL");

    await scrapbooks
      .getByRole("textbox", { name: "Git URL or local repository path" })
      .fill("https://example.test/demo.git");
    await scrapbooks
      .getByRole("textbox", { name: "Name (default: the URL basename)" })
      .fill("demo2");
    await scrapbooks.getByRole("button", { name: "Clone into a scrapbook" }).click();
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        const add = calls.find((call) => call.command === "reposcrap_add");
        return JSON.stringify(add?.args ?? {});
      })
      .toContain('"confirm":"call"');
    await expect
      .poll(() => commands(page))
      .toEqual(expect.arrayContaining(["reposcrap_add", "job_get"]));

    // Delete removes the row from the engine list.
    await scrapbooks.getByRole("button", { name: /demo2/ }).click();
    await scrapbooks.getByRole("button", { name: "Delete scrapbook" }).click();
    await expect.poll(() => commands(page)).toEqual(expect.arrayContaining(["reposcrap_delete"]));
    await expect(scrapbooks.getByRole("button", { name: /demo2/ })).toHaveCount(0);
    await axe(page);
  });

  test("is keyboard reachable, and the surface works with no library root", async ({ page }) => {
    await openApp(page, { libraryConfigured: false });
    await openLibrary(page);
    const nav = page.getByRole("navigation", { name: "Library surfaces" });
    const scrapbooksButton = nav.getByRole("button", { name: "Scrapbooks" });
    await scrapbooksButton.focus();
    await expect(scrapbooksButton).toBeFocused();
    await page.keyboard.press("Enter");
    // The scraper does not need a library root: the surface is reachable and lists books.
    await expect(page.getByRole("region", { name: "Scrapbooks" })).toBeVisible();
    await expect(
      page.getByRole("region", { name: "Scrapbooks" }).getByRole("button", { name: /ripgrep/ }),
    ).toBeVisible();
    // The watch controls are keyboard reachable too: focus Check now and press Enter.
    const checkNow = page
      .getByRole("region", { name: "Scrapbooks" })
      .getByRole("button", { name: "Check now" });
    await checkNow.focus();
    await expect(checkNow).toBeFocused();
    await page.keyboard.press("Enter");
    await expect.poll(() => commands(page)).toEqual(expect.arrayContaining(["reposcrap_check"]));
    await axe(page);
  });
});
