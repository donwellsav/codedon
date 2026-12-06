/**
 * Phase B1b browser gate: the Library extras indexes, the native repository scraper and the
 * record's real usage snippets.
 *
 * Everything runs against the production Vite bundle through the typed `window.__CODEDON_E2E__`
 * bridge (Chromium = WebView2 proxy, WebKit = WKWebView proxy). Accessibility (axe wcag2a/2aa),
 * keyboard operation and the exact engine commands are asserted; the committed captures are
 * written by `gaps.library.captures.spec.ts`.
 */
import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";

import { openApp } from "./b8Helpers";
import { recordedCalls } from "./bridge";

/** The Work hub, then the Library surface. */
async function openActivity(page: Page, name: string): Promise<void> {
  const nav = page.getByRole("navigation", { name: "Primary" });
  if (name === "Library") {
    await nav.getByRole("button", { name: "Work", exact: true }).click();
    await page
      .getByRole("tablist", { name: "Work surfaces" })
      .getByRole("tab", { name: "Library", exact: true })
      .click();
    return;
  }
  await nav.getByRole("button", { name, exact: true }).click();
}

async function openLibrary(page: Page): Promise<void> {
  await openActivity(page, "Library");
  await expect(page.getByRole("region", { name: "Library" })).toBeVisible({ timeout: 15_000 });
}

async function axe(page: Page): Promise<void> {
  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
  expect(results.violations).toEqual([]);
}

test.describe("Library extras (phase B1b)", () => {
  test("lists the seven indexes, shows an unavailable one honestly and never invents rows", async ({
    page,
  }) => {
    await openApp(page);
    await openLibrary(page);

    const nav = page.getByRole("navigation", { name: "Library surfaces" });
    await expect(nav.getByRole("button", { name: "Catalogue" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await nav.getByRole("button", { name: "Extras" }).click();

    const extras = page.getByRole("region", { name: "Library extras" });
    await expect(extras).toBeVisible();
    const indexes = extras.getByRole("group", { name: "Extras indexes" });
    await expect(indexes.getByRole("button", { name: /Wiki pages/ })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    // The fixture root carries wiki but not workflows: the unavailable index is listed, not faked.
    await expect(indexes.getByRole("button", { name: /CI workflows/ })).toBeVisible();
    await expect(extras.getByTestId("library-extra-count")).toContainText("3 of 3 rows");
    await expect(extras.getByTestId("library-extra-note")).toContainText("no licence file");
    await expect(extras.getByRole("table", { name: "Wiki pages rows" })).toContainText(
      "Open a document",
    );

    // Filtering calls the engine with the query.
    await extras.getByRole("searchbox", { name: "Filter Wiki pages" }).fill("wordcraft");
    await expect(extras.getByRole("table", { name: "Wiki pages rows" })).toBeVisible();
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        return calls
          .filter((call) => call.command === "library_extra")
          .map((call) => JSON.stringify(call.args ?? {}));
      })
      .toEqual(expect.arrayContaining([expect.stringContaining('"q":"wordcraft"')]));

    // The unavailable index shows its missing-file reason, not an empty success.
    await indexes.getByRole("button", { name: /CI workflows/ }).click();
    await expect(extras).toContainText("catalog/workflows.json");
    await axe(page);
  });

  test("is keyboard reachable: Tab to the surfaces, Enter to switch, and the extras search", async ({
    page,
  }) => {
    await openApp(page);
    await openLibrary(page);
    const nav = page.getByRole("navigation", { name: "Library surfaces" });
    const extras = nav.getByRole("button", { name: "Extras" });
    await extras.focus();
    await expect(extras).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(page.getByRole("region", { name: "Library extras" })).toBeVisible();
    // `/` focuses the extras filter.
    await page.locator("body").click({ position: { x: 5, y: 5 } });
    await page.keyboard.press("/");
    await expect(page.getByRole("searchbox", { name: "Filter Wiki pages" })).toBeFocused();
    await axe(page);
  });
});

test.describe("Native repository scraper (phase B1b)", () => {
  test("lists indexes, searches the catalogue and deletes one through the engine", async ({
    page,
  }) => {
    await openApp(page);
    await openLibrary(page);
    await page
      .getByRole("navigation", { name: "Library surfaces" })
      .getByRole("button", { name: "Repositories" })
      .click();

    const repos = page.getByRole("region", { name: "Repositories" });
    await expect(repos).toBeVisible();
    await expect(repos.getByTestId("repo-index-title")).toHaveText("craft-libs");
    await expect(repos.getByText(/licence: MIT OR Apache-2.0/)).toBeVisible();
    await expect(repos.getByTestId("repo-index-count")).toContainText("3 entries");
    await expect(repos.getByRole("table", { name: "Repository catalogue" })).toContainText(
      "src/lib.rs",
    );

    // Search is a real engine call.
    await repos.getByRole("searchbox", { name: "Search the repository catalogue" }).fill("toml");
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        return calls
          .filter((call) => call.command === "repo_index_get")
          .map((call) => JSON.stringify(call.args ?? {}));
      })
      .toEqual(expect.arrayContaining([expect.stringContaining('"q":"toml"')]));

    // Delete calls the engine and the row disappears from the list.
    await repos.getByRole("button", { name: "Delete index" }).click();
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        return calls.map((call) => call.command);
      })
      .toEqual(expect.arrayContaining(["repo_index_delete"]));
    await expect(repos.getByRole("button", { name: /craft-libs/ })).toHaveCount(0);
    await axe(page);
  });

  test("validates the add form and creates an index with the confirm token", async ({ page }) => {
    await openApp(page);
    await openLibrary(page);
    await page
      .getByRole("navigation", { name: "Library surfaces" })
      .getByRole("button", { name: "Repositories" })
      .click();
    const repos = page.getByRole("region", { name: "Repositories" });
    await repos.getByRole("button", { name: "Add repository…" }).click();
    const form = repos.getByRole("form", { name: "Add repository index" });

    // No name → the honest validation message, no engine call.
    await form.getByRole("button", { name: "Index repository" }).click();
    await expect(form.getByRole("alert")).toContainText("Give the index a name");

    await form.getByRole("textbox", { name: "Name" }).fill("new-index");
    const select = form.getByRole("combobox", { name: "Workspace" });
    await select.selectOption({ index: 1 });
    await form.getByRole("button", { name: "Index repository" }).click();
    await expect
      .poll(async () => {
        const calls = await recordedCalls(page);
        return calls
          .filter((call) => call.command === "repo_index_create")
          .map((call) => JSON.stringify(call.args ?? {}));
      })
      .toEqual(
        expect.arrayContaining([
          expect.stringContaining('"confirm":"call"'),
          expect.stringContaining('"name":"new-index"'),
        ]),
      );
    await expect(repos.getByTestId("repo-index-title")).toHaveText("new-index");
    await axe(page);
  });

  test("is reachable without a library root: the scraper does not need the library", async ({
    page,
  }) => {
    await openApp(page, { libraryConfigured: false });
    await openLibrary(page);
    await expect(
      page.getByText("No library root is configured. The library is read in place"),
    ).toBeVisible();
    await page
      .getByRole("navigation", { name: "Library surfaces" })
      .getByRole("button", { name: "Repositories" })
      .click();
    await expect(page.getByRole("region", { name: "Repositories" })).toBeVisible();
    await expect(page.getByTestId("repo-index-title")).toHaveText("craft-libs");
    await axe(page);
  });
});

test.describe("Record usage snippets (phase B1b)", () => {
  test("shows the recorded call sites, copies one and reports the count", async ({ page }) => {
    await openApp(page);
    await openLibrary(page);
    await page.getByRole("button", { name: "Open AAF and OMF interchange" }).click();
    const record = page.getByRole("region", { name: "Record", exact: true });
    await record.getByRole("tab", { name: "Snippets" }).click();

    await expect(record.getByTestId("record-snippet-count")).toContainText("3 of 3 snippets");
    const snippets = record.getByRole("list", { name: "Usage snippets" });
    await expect(snippets.getByRole("listitem")).toHaveCount(3);
    await expect(snippets).toContainText("crates/interchange/src/aaf.rs:66");
    await expect(snippets).toContainText("craft_aaf");
    await expect(snippets.getByText("call site").first()).toBeVisible();
    await expect(snippets.getByText("example").first()).toBeVisible();

    await snippets.getByRole("button", { name: "Copy snippet from aaf/README.md" }).click();
    await expect(record.getByText(/Example copied to the clipboard/)).toBeVisible();
    await axe(page);
  });
});
