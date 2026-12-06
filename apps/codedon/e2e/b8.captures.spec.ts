/**
 * The phase B8.3–B8.6 committed captures (Chromium = the WebView2 proxy).
 *
 * Seven captures, one per old surface this phase restores: `ide-explorer`, `ide-bulk-rename`,
 * `ide-search`, `ide-panel-problems`, `ide-split`, `ide-tab-menu`, `ide-highlights`. They are written
 * from the production bundle against the typed bridge, exactly like the B8.1/B8.2 capture suites.
 */
import { expect, test } from "@playwright/test";

import { capture, openApp, openMain, openReadme } from "./b8Helpers";

const diagnostics = [
  {
    path: "README.md",
    documentVersion: 1,
    diagnostics: [
      {
        line: 0,
        character: 0,
        endLine: 0,
        endCharacter: 5,
        severity: 1,
        source: "rust-analyzer",
        code: "E0308",
        message: "mismatched types",
      },
      {
        line: 1,
        character: 2,
        endLine: 1,
        endCharacter: 8,
        severity: 2,
        source: "rust-analyzer",
        code: "unused_variables",
        message: "unused variable: `engine`",
      },
    ],
  },
];

test.beforeEach(({ browserName }, testInfo) => {
  void browserName;
  test.skip(testInfo.project.name !== "chromium", "the committed captures are the Chromium set");
});

test("ide-explorer: the Explorer with the context menu open", async ({ page }) => {
  await openApp(page);
  await expect(page.getByRole("region", { name: "Explorer" })).toBeVisible();
  await expect(page.getByRole("row", { name: /README\.md/ })).toBeVisible();
  await page.getByRole("button", { name: "Actions for README.md" }).click();
  await expect(page.getByRole("menu", { name: "Actions for README.md" })).toBeVisible();
  await capture(page, "ide-explorer");
});

test("ide-bulk-rename: the dialog with counts, blocked rows and a disabled Apply", async ({
  page,
}) => {
  await openApp(page);
  await page.getByRole("button", { name: "Bulk rename" }).click();
  const dialog = page.getByRole("dialog", { name: "Bulk rename" });
  await expect(dialog).toBeVisible();
  await dialog.getByRole("textbox", { name: "Find" }).fill("README");
  await dialog.getByRole("textbox", { name: "Replace with" }).fill("bad?");
  await expect(page.getByTestId("bulk-rename-counts")).toContainText("0 of 2 can be renamed");
  await capture(page, "ide-bulk-rename");
});

test("ide-search: content results with exclude/regex/context and the replace preview", async ({
  page,
}) => {
  await openApp(page);
  await page
    .getByRole("navigation", { name: "Primary" })
    .getByRole("button", { name: "Search" })
    .click();
  await page.getByRole("searchbox", { name: "Search file contents" }).fill("hel+o");
  await page.locator(".cd-search-filters > summary").click();
  await page.getByRole("textbox", { name: "Include glob" }).fill("src/**/*.rs");
  await page.getByRole("textbox", { name: "Exclude glob" }).fill("target/**");
  await page.getByText("Regular expression", { exact: true }).click();
  await expect(page.getByRole("checkbox", { name: "Regular expression" })).toBeChecked();
  await page.getByRole("spinbutton", { name: "Context lines" }).fill("2");
  await page
    .getByRole("region", { name: "Search" })
    .getByRole("button", { name: "Search" })
    .click();
  await expect(page.getByTestId("search-summary")).toContainText("2 file(s)");
  await expect(page.getByTestId("search-result-count")).toContainText("3 matches in 2 files");
  await page.getByRole("button", { name: "Replace in files…" }).click();
  await page.getByRole("textbox", { name: "Find" }).fill("hello");
  await page.getByRole("textbox", { name: "Replace with" }).fill("hi");
  await page.getByRole("button", { name: "Preview", exact: true }).click();
  await expect(page.getByTestId("replace-summary")).toContainText("would change");
  await capture(page, "ide-search");
});

test("ide-panel-problems: LSP rows merged into Problems", async ({ page }) => {
  await openApp(page, { b8: { diagnostics } });
  await openReadme(page);
  await page
    .getByRole("navigation", { name: "Primary" })
    .getByRole("button", { name: "Problems" })
    .click();
  await expect(page.getByTestId("problems-counts")).toContainText("2 LSP");
  await capture(page, "ide-panel-problems");
});

test("ide-split: two editor panes, each with its own tab strip", async ({ page }) => {
  await openApp(page);
  await openReadme(page);
  await openMain(page);
  await page.getByRole("tab", { name: /main\.rs/ }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Split right" }).click();
  await expect(page.locator(".cd-editor-workspace")).toHaveAttribute("data-split", "right");
  await capture(page, "ide-split");
});

test("ide-tab-menu: the tab context menu", async ({ page }) => {
  await openApp(page);
  await openReadme(page);
  await openMain(page);
  await page.getByRole("tab", { name: /README\.md/ }).click({ button: "right" });
  await expect(page.getByRole("menu", { name: "Tab actions" })).toBeVisible();
  await capture(page, "ide-tab-menu");
});

test("ide-highlights: the editor's token colours and outline", async ({ page }) => {
  await openApp(page, { content: 'fn main() { let value = "hello"; }\n' });
  await openMain(page);
  await page.getByRole("button", { name: "More actions" }).click();
    await page.getByRole("menuitem", { name: "Outline", exact: true }).click();
  await expect(page.getByRole("list", { name: "Outline" })).toBeVisible();
  await capture(page, "ide-highlights");
});

test("ide-lsp-symbols: the workspace symbol picker with a result list", async ({ page }) => {
  await openApp(page);
  await openReadme(page);
  await page.getByRole("button", { name: "More actions" }).click();
    await page.getByRole("menuitem", { name: "Symbols…", exact: true }).click();
  await expect(page.getByRole("dialog", { name: "Workspace symbols" })).toBeVisible();
  await expect(page.getByRole("button", { name: /main.*src\/main\.rs:3:4/ })).toBeVisible();
  await capture(page, "ide-lsp-symbols");
});

test("ide-lsp-settings: the Language servers settings table and JSON editor", async ({ page }) => {
  await openApp(page);
  await page.getByRole("button", { name: "Settings" }).click();
  await page.getByRole("tab", { name: "Language servers" }).click();
  const section = page.getByRole("region", { name: "Language servers" });
  await expect(section).toBeVisible();
  await section.getByRole("button", { name: "Edit JSON…" }).first().click();
  await expect(
    section.getByRole("textbox", { name: "initializationOptions for rust-analyzer" }),
  ).toBeVisible();
  await capture(page, "ide-lsp-settings");
});
