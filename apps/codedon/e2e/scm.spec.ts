/**
 * The SCM panel (phase B8.1) — browser evidence: the `ide-scm` capture, the aria surface, axe zero,
 * the keyboard hunk matrix, the commit gate, the discard confirmation and the branch switch.
 *
 * Runs in both Playwright projects (chromium = WebView2 proxy, webkit = WKWebView proxy); the
 * captures are committed under `docs/evidence/b8.1/`. The command layer is the bridge's typed
 * fixture layer — the production bundle is what runs.
 */
import { mkdirSync } from "node:fs";
import { dirname, join } from "node:path";

import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";

import { installBridge } from "./bridge";
import { installScmBridge } from "./scmBridge";

const CAPTURE_DIR = join(import.meta.dirname, "..", "..", "..", "docs", "evidence", "b8.1");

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

async function capture(page: Page, project: string): Promise<void> {
  mkdirSync(CAPTURE_DIR, { recursive: true });
  const path = join(CAPTURE_DIR, `ide-scm-${project}.png`);
  await page.screenshot({ path, fullPage: true });
  mkdirSync(dirname(path), { recursive: true });
}
test("the rail shows the branch, the three groups and the commit gate, with no axe violations", async ({
  page,
}, testInfo) => {
  await openScm(page);

  await expect(page.getByTestId("scm-branch")).toContainText("main");
  await expect(page.getByTestId("scm-counts")).toContainText("1 staged");
  await expect(page.getByTestId("scm-counts")).toContainText("2 changes");
  await expect(page.getByTestId("scm-counts")).toContainText("1 untracked");

  // The rail is a labelled region tree: the branch line, the counts and the group lists are all
  // named (the full tree is asserted by the individual role queries; the snapshots pin the leaves).
  await expect(page.getByTestId("scm-branch")).toMatchAriaSnapshot(`
    - paragraph: main → origin/main ↑2 ↓1
  `);
  await expect(page.getByTestId("scm-counts")).toMatchAriaSnapshot(`
    - paragraph: 1 staged · 2 changes · 1 untracked
  `);
  await expect(page.getByRole("button", { name: "modified: README.md" })).toBeVisible();
  await expect(page.getByRole("button", { name: "modified: images/logo.bin" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Stage README.md" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Staged changes (1)" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Untracked (1)" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Recent commits" })).toBeVisible();

  // The commit box is disabled with its reason until a message exists.
  await expect(page.getByRole("button", { name: "Commit" })).toBeDisabled();
  await expect(page.getByText("a commit message is required")).toBeVisible();
  await page.getByRole("textbox", { name: "Commit message" }).fill("update the parser");
  await expect(page.getByRole("button", { name: "Commit" })).toBeEnabled();

  // The gap phase adds the inspector: selecting a file shows its Info facts beside the diff.
  await page.getByRole("button", { name: "modified: README.md" }).click();
  await expect(page.getByRole("region", { name: "File inspector" })).toBeVisible();
  await expect(page.getByTestId("scm-info-path")).toHaveText("README.md");

  await expectNoAxe(page);
  await capture(page, testInfo.project.name);
});

test("the hunk list stages, unstages and discards by keyboard, and every decision refetches", async ({
  page,
}) => {
  await openScm(page);

  const hunkList = page.getByTestId("scm-hunk-list");
  await expect(hunkList).toBeVisible();
  // The hunk list is one focus target; the keys only fire while it has focus.
  await hunkList.focus();
  await page.keyboard.press("s");
  await expect(page.getByTestId("scm-note")).toContainText("hunk staged");
  const staged = await lastCommand(page, "git_hunk_decision");
  expect(staged?.args?.request).toMatchObject({ decision: "stage", path: "README.md" });
  // The panel refetched: the staged README row now exists alongside the staged src/lib.rs row.
  await expect(page.getByRole("heading", { name: "Staged changes (2)" })).toBeVisible();

  // Move to the index-side hunk and unstage it (the wrong side would refuse; this is the right one).
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("u");
  await expect(page.getByTestId("scm-note")).toContainText("hunk unstaged");
  await expect(page.getByRole("heading", { name: "Staged changes (1)" })).toBeVisible();

  // D opens the confirmation and never discards without it (the cursor is on an unstaged hunk).
  await page.keyboard.press("d");
  const dialog = page.getByRole("dialog", { name: "Discard this hunk?" });
  await expect(dialog).toBeVisible();
  const discards = (await calls(page)).filter(
    (call) => call.command === "git_hunk_decision" && call.args?.request?.decision === "discard",
  );
  expect(discards).toHaveLength(0);
  await dialog.getByRole("button", { name: "Discard hunk" }).click();
  await expect
    .poll(async () => {
      const all = await calls(page);
      return all.some(
        (call) =>
          call.command === "git_hunk_decision" && call.args?.request?.decision === "discard",
      );
    })
    .toBe(true);
  await expectNoAxe(page);
});

test("the diff viewer, the review attribution and the branch switcher work", async ({ page }) => {
  await openScm(page);

  // Selecting the changed file opens the diff and the hunk details.
  await page.getByRole("button", { name: "modified: README.md" }).click();
  await expect(page.getByRole("region", { name: "Diff" })).toContainText("README.md");
  await expect(page.getByTestId("scm-unified")).toBeVisible();
  await page.getByRole("button", { name: "Split (merge)" }).click();
  await expect(page.getByTestId("scm-split")).toBeVisible();
  await page.getByRole("button", { name: "Unified" }).click();

  // The review toggle labels the attribution as heuristic, never as proof.
  await page.getByRole("button", { name: "Review and attribution" }).click();
  await expect(page.getByTestId("scm-attribution").first()).toContainText("heuristic, not proof");
  await expect(page.getByTestId("scm-attribution").first()).toContainText("likely");

  // The branch switcher asks the engine to check out; the fixture reports the new branch.
  await page.getByRole("combobox", { name: "Branch" }).selectOption("feature/scm");
  await expect
    .poll(async () => {
      const checkout = await lastCommand(page, "git_checkout");
      return checkout?.args?.request?.branch;
    })
    .toBe("feature/scm");

  // Bundle state is not silently assumed: the panel announces the checkout.
  await expect(page.getByTestId("scm-note")).toContainText("checked out");
  await expectNoAxe(page);
});

test("the commit flow calls git_commit and clears the box", async ({ page }) => {
  await openScm(page);
  await page.getByRole("textbox", { name: "Commit message" }).fill("update the parser\n\nbody");
  await page.getByRole("button", { name: "Commit" }).click();
  await expect(page.getByTestId("scm-note")).toContainText("committed");
  const commit = await lastCommand(page, "git_commit");
  expect(commit?.args?.request).toMatchObject({ message: "update the parser\n\nbody" });
  await expect(page.getByRole("textbox", { name: "Commit message" })).toHaveValue("");
});
