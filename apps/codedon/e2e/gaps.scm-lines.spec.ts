/**
 * The SCM gap phase (per-line staging + the Info/Outline inspector) — browser evidence.
 *
 * Runs in both Playwright projects (chromium = WebView2 proxy, webkit = WKWebView proxy) against the
 * production bundle with the typed command bridge. It asserts:
 *
 * - individual added/removed lines and a shift-click range can be selected, staged and discarded,
 *   and the recorded `git_line_decision` request names exactly the selected hunk lines;
 * - the inspector's React Aria Info/Outline tabs show the engine's file facts, use the language
 *   server when it answers, fall back to the tree-sitter route when it does not, and a symbol click
 *   opens the file at its line;
 * - keyboard: Space toggles a line checkbox, Escape clears the selection;
 * - axe (wcag2a/aa) zero on both browsers.
 */
import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";

import { installBridge } from "./bridge";
import { installScmBridge } from "./scmBridge";

interface RecordedCall {
  command: string;
  args?: {
    query?: Record<string, unknown>;
    request?: Record<string, unknown>;
  };
}

async function openScm(page: Page): Promise<void> {
  await installBridge(page);
  await installScmBridge(page);
  await page.goto("/");
  await page.getByRole("button", { name: "Source control" }).click();
  await expect(page.getByRole("region", { name: "Source control", exact: true })).toBeVisible();
  await expect(page.getByTestId("scm-branch")).toBeVisible();
}

async function calls(page: Page): Promise<RecordedCall[]> {
  return page.evaluate(
    () =>
      (window as unknown as { __CODEDON_E2E_CALLS__?: RecordedCall[] }).__CODEDON_E2E_CALLS__ ?? [],
  );
}

async function lastCommand(page: Page, command: string): Promise<RecordedCall | undefined> {
  const all = await calls(page);
  return [...all].reverse().find((call) => call.command === command);
}

async function expectNoAxe(page: Page): Promise<void> {
  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
  expect(results.violations).toEqual([]);
}

async function selectReadme(page: Page): Promise<void> {
  await page.getByRole("button", { name: "modified: README.md" }).click();
  await expect(page.getByTestId("scm-unified")).toBeVisible();
}

test("the diff selects individual lines and a shift range, then stages and discards them", async ({
  page,
}) => {
  await openScm(page);
  await selectReadme(page);

  // The hunk gives every changed line a named checkbox; context lines have none.
  const added = page.getByRole("checkbox", { name: /Select added line 3: pub fields/ });
  await expect(added).toBeVisible();
  await expect(page.getByRole("checkbox", { name: /Select context line 1/ })).toHaveCount(0);

  await added.check();
  await expect(page.getByTestId("scm-selection-count")).toContainText("1 selected");
  // The panel polls every 5 s; a refetch rebuilds the row objects but must not clear a live
  // selection (the selection's identity is the stable row key + content-derived hunk id).
  await page.waitForTimeout(5_500);
  await expect(page.getByTestId("scm-selection-count")).toContainText("1 selected");
  await page.getByRole("button", { name: "Stage selected", exact: true }).click();
  await expect(page.getByTestId("scm-note")).toContainText("staged 1 line");
  const staged = await lastCommand(page, "git_line_decision");
  expect(staged?.args?.request).toMatchObject({
    decision: "stage",
    path: "README.md",
    staged: false,
    base_sha256: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
    selection: [{ hunk_id: "a".repeat(40), lines: [2] }],
  });

  // Shift+click extends the selection to a contiguous range of changed lines.
  await page.getByRole("checkbox", { name: /Select added line 3: pub fields/ }).click();
  const addedSecond = page.getByRole("checkbox", { name: /Select added line 4: pub created/ });
  await addedSecond.click({ modifiers: ["Shift"] });
  await expect(page.getByTestId("scm-selection-count")).toContainText("2 selected");

  // The discard is the destructive verb: a modal confirmation first, no command before it.
  await page.getByRole("button", { name: "Discard selected", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "Discard 2 selected lines?" });
  await expect(dialog).toBeVisible();
  const before = (await calls(page)).filter(
    (call) => call.command === "git_line_decision" && call.args?.request?.decision === "discard",
  );
  expect(before).toHaveLength(0);
  await dialog.getByRole("button", { name: "Discard 2 lines" }).click();
  await expect
    .poll(async () => {
      const all = await calls(page);
      return all.some(
        (call) =>
          call.command === "git_line_decision" && call.args?.request?.decision === "discard",
      );
    })
    .toBe(true);
  await expect(page.getByTestId("scm-note")).toContainText("discarded 2 lines from the work tree");
  const discarded = await lastCommand(page, "git_line_decision");
  expect(discarded?.args?.request).toMatchObject({
    decision: "discard",
    selection: [{ hunk_id: "a".repeat(40), lines: [2, 3] }],
  });

  // Keyboard: Space toggles the focused line checkbox, Escape clears the selection.
  const checkbox = page.getByRole("checkbox", { name: /Select removed line 2/ });
  await checkbox.focus();
  await page.keyboard.press(" ");
  await expect(page.getByTestId("scm-selection-count")).toContainText("1 selected");
  await page.getByTestId("scm-hunk-list").focus();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("scm-selection-count")).toContainText("0 selected");

  await expectNoAxe(page);
});

test("the inspector shows Info, then the Outline from the server or the tree-sitter fallback", async ({
  page,
}) => {
  await openScm(page);
  await selectReadme(page);

  const inspector = page.getByRole("region", { name: "File inspector" });
  await expect(inspector).toBeVisible();
  await expect(page.getByRole("tablist", { name: "File inspector tabs" })).toBeVisible();
  await expect(page.getByRole("tab", { name: "Info" })).toHaveAttribute("aria-selected", "true");
  await expect(page.getByTestId("scm-info-path")).toHaveText("README.md");
  await expect(page.getByTestId("scm-info-language")).toHaveText("markdown");
  await expect(page.getByTestId("scm-info-encoding")).toHaveText("UTF-8");
  await expect(page.getByTestId("scm-info-staged")).toHaveText("unchanged");
  await expect(page.getByTestId("scm-info-unstaged")).toHaveText("+3 −3");

  // README.md has no documentSymbol provider in the fixture, so the engine's tree-sitter route
  // answers and the panel names it rather than pretending a server answered.
  await page.getByRole("tab", { name: "Outline" }).click();
  await expect(page.getByTestId("scm-outline-source")).toContainText("tree-sitter fallback");
  const heading = page.getByRole("button", { name: /Getting started · heading · line 1/ });
  await expect(heading).toBeVisible();
  await heading.click();
  await expect
    .poll(async () => (await lastCommand(page, "document_open"))?.args?.query?.path)
    .toBe("README.md");

  // Opening a symbol leaves the SCM activity for the editor; return to the panel for the second
  // file. The staged Rust file has a language server, so its documentSymbol list is what the
  // Outline shows (the fallback is only for languages without a server).
  await page.getByRole("button", { name: "Source control" }).click();
  await expect(page.getByTestId("scm-branch")).toBeVisible();
  await page.getByRole("button", { name: "modified: src/lib.rs" }).click();
  await page.getByRole("tab", { name: "Outline" }).click();
  await expect(page.getByTestId("scm-outline-source")).toContainText("language server");
  const symbol = page.getByRole("button", { name: /b · function · line 2/ });
  await expect(symbol).toBeVisible();
  await symbol.click();
  await expect
    .poll(async () => (await lastCommand(page, "document_open"))?.args?.query?.path)
    .toBe("src/lib.rs");

  await expectNoAxe(page);
});
