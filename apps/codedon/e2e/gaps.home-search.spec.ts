/**
 * Phase B8.11 — the Home/Start and Search-depth browser evidence (Chromium = WebView2, WebKit =
 * WKWebView proxy).
 *
 * Home: a real `receipt_create` + `receipt_verify` journey (the row's verdict is the engine's), the
 * library starter cards, the clone action and the intent→project Start flow.
 * MRU: `Ctrl+Tab` / `Ctrl+Shift+Tab` freeze the use-ordered list, show the visible switcher and
 * persist the order in the versioned webview record.
 * Search depth: exclude glob, the bounded regex content fallback (never FTS semantics), context
 * lines and the result count — asserted at the request boundary, not just visually.
 */
import { expect, test } from "@playwright/test";

import { expectCommand, expectNoAxe, openApp, openMain, openReadme } from "./b8Helpers";

const MRU_KEY = "codedon:tab-mru/v1";

async function goHome(page: Parameters<typeof openApp>[0]): Promise<void> {
  await page
    .getByRole("navigation", { name: "Primary" })
    .getByRole("button", { name: "Home" })
    .click();
  await expect(page.getByRole("region", { name: "Home" })).toBeVisible();
}

async function goSearch(page: Parameters<typeof openApp>[0]): Promise<void> {
  await page
    .getByRole("navigation", { name: "Primary" })
    .getByRole("button", { name: "Search" })
    .click();
  await expect(page.getByRole("region", { name: "Search" })).toBeVisible();
}

test.describe("Home/Start (B8.11)", () => {
  test("creates and verifies a workspace receipt with the engine's verdict", async ({ page }) => {
    await openApp(page);
    await goHome(page);

    // The strip renders the receipt rows the engine returned (verdicts, not local guesses).
    const rows = page.getByTestId("home-receipt-row");
    await expect(rows).toHaveCount(3);
    await expect(
      page.locator('[data-testid="home-receipt-row"][data-verdict="verified"]'),
    ).toHaveCount(1);
    await expect(
      page.locator('[data-testid="home-receipt-row"][data-verdict="contradicted"]'),
    ).toHaveCount(1);

    await page.getByRole("button", { name: "Create workspace receipt" }).click();
    const created = await expectCommand(page, "receipt_create");
    expect(created.args).toMatchObject({
      request: {
        workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
        claim: { kind: "workspace" },
      },
    });
    await expect(page.getByTestId("home-notice")).toContainText("created");

    await page.getByRole("button", { name: "Verify newest" }).click();
    const verified = await expectCommand(page, "receipt_verify");
    expect((verified.args as { receipt?: string }).receipt).toBe(
      "rcpt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
    );
    await expect(page.getByTestId("home-notice")).toContainText(
      "the stored verdict matches the derived one",
    );
    await expectNoAxe(page);
  });

  test("starts a project from a library category (scaffold) and opens the workspace", async ({
    page,
  }) => {
    await openApp(page);
    await goHome(page);

    const cards = page.getByTestId("home-starter-card");
    await expect(cards).toHaveCount(2);
    await expect(cards.first()).toContainText("Parsers");
    await cards.first().click();

    const dialog = page.getByRole("dialog", { name: "Start a project from the library" });
    await expect(dialog).toBeVisible();
    await expect(dialog.getByText("picks: craft-aaf")).toBeVisible();
    await dialog.getByRole("textbox", { name: "Start project name" }).fill("parser-app");
    await dialog.getByRole("button", { name: "Start", exact: true }).click();

    const scaffold = await expectCommand(page, "library_scaffold");
    expect(scaffold.args).toMatchObject({
      request: {
        root: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
        project: "parser-app",
        picks: ["craft-aaf"],
        confirm: "call",
      },
    });
    await expectCommand(page, "workspace_open");
    // The Start flow opens the destination workspace, so the workspace activity is the visible
    // continuation of the flow (the Home notice is not asserted after the navigation).
    await expect(page.getByRole("region", { name: "Explorer" })).toBeVisible();
    await expectNoAxe(page);
  });

  test("registers a chosen folder and scaffolds a sample workspace", async ({ page }) => {
    await openApp(page);
    await goHome(page);
    await page.getByTestId("home-starter-card").first().click();
    const dialog = page.getByRole("dialog", { name: "Start a project from the library" });
    await dialog.getByRole("tab", { name: "Create sample workspace" }).click();
    await dialog.getByRole("button", { name: /Choose a folder/ }).click();
    await expect(dialog.getByTestId("home-sample-folder")).toContainText("C:/work/sample-project");
    await dialog.getByRole("textbox", { name: "Start project name" }).fill("sample-app");
    await dialog.getByRole("button", { name: "Create and open" }).click();

    const created = await expectCommand(page, "workspace_create");
    expect(created.args).toMatchObject({
      request: { path: "C:/work/sample-project", trust: true },
    });
    const scaffold = await expectCommand(page, "library_scaffold");
    expect((scaffold.args as { request?: { project?: string } }).request?.project).toBe(
      "sample-app",
    );
    await expectCommand(page, "workspace_open");
    await expectNoAxe(page);
  });

  test("clones a repository through clone_create and opens the library action", async ({
    page,
  }) => {
    await openApp(page);
    await goHome(page);

    await page.getByRole("button", { name: "Open the library" }).click();
    await expect(page.getByRole("region", { name: "Library" })).toBeVisible();
    await goHome(page);

    await page.getByRole("button", { name: "Clone repository…" }).click();
    const dialog = page.getByRole("dialog", { name: "Clone repository" });
    await dialog.getByRole("textbox", { name: "Clone URL" }).fill("https://example.test/name.git");
    await dialog.getByRole("button", { name: "Clone", exact: true }).click();
    const clone = await expectCommand(page, "clone_create");
    expect(clone.args).toMatchObject({
      request: { url: "https://example.test/name.git", name: "name", confirm: "call" },
    });
    await expect(page.getByTestId("home-notice")).toContainText("Clone job");
    await expectNoAxe(page);
  });
});

test.describe("the global MRU tab switcher (B8.11)", () => {
  test("Ctrl+Tab cycles use order and shows the switcher; the order is persisted", async ({
    page,
  }) => {
    await openApp(page);
    await openReadme(page);
    await openMain(page);

    await page.keyboard.press("Control+Tab");
    const switcher = page.getByTestId("tab-switcher");
    await expect(switcher).toBeVisible();
    await expect(switcher).toHaveRole("dialog");
    await expect(switcher).toHaveAccessibleName("Recently used tabs");
    const rows = switcher.getByTestId("tab-switcher-row");
    await expect(rows).toHaveCount(2);
    // MRU order: the active main.rs is first, README.md second; the first Ctrl+Tab highlights the
    // previously used README.md and activates it.
    await expect(rows.nth(0)).toContainText("main.rs");
    await expect(rows.nth(1)).toContainText("README.md");
    await expect(rows.nth(1)).toHaveAttribute("aria-selected", "true");
    await expect(page.getByRole("tab", { name: /README\.md/ })).toHaveAttribute(
      "aria-selected",
      "true",
    );

    // Keep the reverse chord inside the switcher's 3 s idle window. A loaded runner can take longer
    // than that through the assertions above; if the switcher closed, the next chord opens a fresh
    // session and the following one steps it back to row 0.
    for (let attempt = 0; attempt < 4; attempt += 1) {
      if (!(await switcher.isVisible())) {
        await page.keyboard.press("Control+Shift+Tab");
        await page.waitForTimeout(150);
        continue;
      }
      if ((await rows.nth(0).getAttribute("aria-selected", { timeout: 1_000 })) === "true") {
        break;
      }
      await page.keyboard.press("Control+Shift+Tab");
      await page.waitForTimeout(150);
    }
    await expect(switcher).toBeVisible();
    await expect(rows.nth(0)).toHaveAttribute("aria-selected", "true");
    await expect(page.getByRole("tab", { name: /main\.rs/ })).toHaveAttribute(
      "aria-selected",
      "true",
    );

    // Escape closes the switcher.
    await page.keyboard.press("Escape");
    await expect(switcher).toBeHidden();

    // The axe scan runs after the switcher closes: it takes seconds on a loaded runner and the
    // switcher auto-closes after 3 s idle.
    await expectNoAxe(page);

    // The versioned record names the use order (most recent first).
    const stored = await page.evaluate((key) => window.localStorage.getItem(key), MRU_KEY);
    expect(stored).not.toBeNull();
    const record = JSON.parse(stored as string) as { version: number; order: string[] };
    expect(record.version).toBe(1);
    expect(record.order[0]).toBe("ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6:src/main.rs");
    expect(record.order).toContain("ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6:README.md");
  });

  test("the switcher list is a real listbox: arrow keys move, Enter commits", async ({ page }) => {
    await openApp(page);
    await openReadme(page);
    await openMain(page);
    await page.keyboard.press("Control+Tab");
    const switcher = page.getByTestId("tab-switcher");
    await expect(switcher.getByRole("listbox", { name: "Recently used tabs" })).toBeVisible();
    // The first Ctrl+Tab highlighted README.md (index 1); ArrowDown wraps to main.rs (index 0).
    await page.keyboard.press("ArrowDown");
    await expect(page.getByRole("tab", { name: /main\.rs/ })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    await page.keyboard.press("Enter");
    await expect(switcher).toBeHidden();
    await expectNoAxe(page);
  });
});

test.describe("Search depth (B8.11)", () => {
  test("content search sends exclude/regex/context and renders context lines and the count", async ({
    page,
  }) => {
    await openApp(page);
    await goSearch(page);
    await page.locator(".cd-search-filters > summary").click();
    await page.getByRole("searchbox", { name: "Search file contents" }).fill("hel+o");
    await page.getByRole("textbox", { name: "Include glob" }).fill("src/**/*.rs");
    await page.getByRole("textbox", { name: "Exclude glob" }).fill("target/**");
    // The checkbox input is visually fused to its label; clicking the label is the user path.
    await page.getByText("Regular expression", { exact: true }).click();
    await expect(page.getByRole("checkbox", { name: "Regular expression" })).toBeChecked();
    await page.getByRole("spinbutton", { name: "Context lines" }).fill("2");
    await expect(page.getByTestId("search-regex-note")).toHaveCount(0);
    await page
      .getByRole("region", { name: "Search" })
      .getByRole("button", { name: "Search" })
      .click();

    const call = await expectCommand(page, "search_content");
    expect(call.args).toMatchObject({
      request: {
        query: "hel+o",
        path_glob: "src/**/*.rs",
        exclude_glob: "target/**",
        regex: true,
        context_lines: 2,
      },
    });
    // A regex query never sends the FTS term mode.
    expect((call.args as { request?: { mode?: string } }).request?.mode).toBeUndefined();

    await expect(page.getByTestId("search-result-count")).toContainText("3 matches in 2 files");
    await expect(page.getByTestId("search-summary")).toContainText("2 file(s)");
    const snippets = page.getByTestId("search-snippet").first();
    await expect(snippets).toContainText("// entry point");
    await expect(snippets).toContainText("fn main() { hello(); }");
    await expect(snippets).toContainText("fn other() {}");
    await expectNoAxe(page);
  });

  test("search content scrolls inside the sidebar and never under the status bar", async ({
    page,
  }) => {
    await openApp(page);
    await goSearch(page);
    await page.getByRole("searchbox", { name: "Search file contents" }).fill("hello");
    await page.locator(".cd-search-filters > summary").click();
    await page.getByRole("button", { name: "Replace in files…" }).click();
    const sidebar = page.locator('.cd-sidebar[aria-label="Search"]');
    const status = page.getByRole("contentinfo", { name: "Status" });
    const sidebarBox = await sidebar.boundingBox();
    const statusBox = await status.boundingBox();
    expect(sidebarBox).not.toBeNull();
    expect(statusBox).not.toBeNull();
    expect(sidebarBox!.y + sidebarBox!.height).toBeLessThanOrEqual(statusBox!.y + 1);
    const overflow = await sidebar.evaluate((element) => ({
      overflowY: getComputedStyle(element).overflowY,
      scrollHeight: element.scrollHeight,
      clientHeight: element.clientHeight,
    }));
    expect(overflow.overflowY).toBe("auto");
    expect(overflow.clientHeight).toBeGreaterThan(0);
    await expectNoAxe(page);
  });

  test("files mode sends the exclude glob to search_paths", async ({ page }) => {
    await openApp(page);
    await goSearch(page);
    await page.getByRole("tab", { name: "Files" }).click();
    await page.locator(".cd-search-filters > summary").click();
    await page.getByRole("searchbox", { name: "Search" }).fill("lib");
    await page.getByRole("textbox", { name: "Exclude glob" }).fill("target/**");
    await page
      .getByRole("region", { name: "Search" })
      .getByRole("button", { name: "Search" })
      .click();
    const call = await expectCommand(page, "search_paths");
    expect((call.args as { query?: { exclude_glob?: string; q?: string } }).query).toMatchObject({
      q: "lib",
      exclude_glob: "target/**",
    });
    await expectNoAxe(page);
  });

  test("keyboard submits the content query and keeps the regex mode accessible", async ({
    page,
  }) => {
    await openApp(page);
    await goSearch(page);
    const query = page.getByRole("searchbox", { name: "Search file contents" });
    await query.fill("hello");
    await query.press("Enter");
    await expect(page.getByTestId("search-result-count")).toBeVisible();
    await page.locator(".cd-search-filters > summary").click();
    const regex = page.getByRole("checkbox", { name: "Regular expression" });
    await regex.focus();
    await page.keyboard.press("Space");
    await expect(regex).toBeChecked();
    await expect(page.getByTestId("search-regex-note")).toHaveCount(0);
    await expectNoAxe(page);
  });
});
