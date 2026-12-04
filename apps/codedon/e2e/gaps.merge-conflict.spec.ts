/**
 * The merge-conflict editor gap phases — browser evidence.
 *
 * Runs in both Playwright projects (chromium = WebView2 proxy, webkit = WKWebView proxy) against the
 * production bundle with the typed command bridge. It asserts:
 *
 * - the Merge surface: the operation summary, the conflicted-file list, the three read-only side
 *   panes (base/ours/theirs) and the symlink row's target panes (no dereference);
 * - per-region accept ours/theirs/both from the keyboard, composed into the editable resolution;
 * - the unsaved-resolution guard when another file is selected;
 * - Save and mark resolved (a conditional write with `base_sha256` + `confirm`) and the refreshed
 *   summary;
 * - the whole-side cases: binary (no decoded text, digest/size metadata), delete/modify (a missing
 *   side) and a submodule gitlink, each behind a typed confirmation dialog that names the side and
 *   performs `git_conflict_action` with `confirm: true`;
 * - a custom `conflict-marker-size` that is named and parsed;
 * - `git am` detection, abort and continue under the same gating as merge/rebase/cherry-pick;
 * - Continue when no conflicted files remain, and the typed-empty state;
 * - axe (wcag2a/aa) zero in both browsers.
 */
import { mkdirSync } from "node:fs";
import { join } from "node:path";

import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";

import { installBridge } from "./bridge";
import { installScmBridge } from "./scmBridge";
import {
  SCM_CONFLICTS_AM,
  SCM_CONFLICTS_CUSTOM,
  SCM_CONFLICTS_EMPTY,
  SCM_CONFLICTS_NONE,
  SCM_CONFLICTS_WHOLE,
  SCM_CONFLICT_DATA_AM,
  SCM_CONFLICT_DATA_CUSTOM,
  SCM_CONFLICT_DATA_WHOLE,
} from "./scmFixtures";

interface RecordedCall {
  command: string;
  args?: {
    query?: Record<string, unknown>;
    request?: Record<string, unknown>;
    id?: string;
  };
}

/** The committed capture directory (Chromium = the WebView2 proxy, written once per surface). */
const CAPTURE_DIR = join(
  import.meta.dirname,
  "..",
  "..",
  "..",
  "docs",
  "evidence",
  "merge-conflict",
);

async function capture(page: Page, project: string, name: string): Promise<void> {
  if (project !== "chromium") {
    return;
  }
  mkdirSync(CAPTURE_DIR, { recursive: true });
  await page.screenshot({ path: join(CAPTURE_DIR, `${name}.png`), fullPage: true });
}

async function expectNoAxe(page: Page): Promise<void> {
  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
  expect(results.violations).toEqual([]);
}

async function lastCommand(page: Page, command: string): Promise<RecordedCall | undefined> {
  const calls = await page.evaluate(
    () =>
      (window as unknown as { __CODEDON_E2E_CALLS__?: RecordedCall[] }).__CODEDON_E2E_CALLS__ ?? [],
  );
  return [...calls].reverse().find((call) => call.command === command);
}

async function openMerge(
  page: Page,
  options: Parameters<typeof installScmBridge>[1] = {},
): Promise<void> {
  await installBridge(page);
  await installScmBridge(page, options);
  await page.goto("/");
  await page.getByRole("button", { name: "Source control" }).click();
  await expect(page.getByRole("region", { name: "Source control", exact: true })).toBeVisible();
  await page.getByRole("tab", { name: "Merge" }).click();
  await expect(page.getByTestId("scm-merge")).toBeVisible();
}

test("conflicts list three-way panes and a resolution is composed, saved and marked resolved by keyboard", async ({
  page,
}, testInfo) => {
  await openMerge(page);
  await expect(page.getByTestId("scm-merge-summary")).toContainText("2 conflicted files");
  await expect(page.getByTestId("scm-merge-summary")).toContainText("merge in progress");

  const row = page.getByTestId("scm-merge-file-src-lib-rs");
  await row.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("scm-merge-base")).toContainText("pub fn a() {}");
  await expect(page.getByTestId("scm-merge-ours")).toContainText("pub fn ours() {}");
  await expect(page.getByTestId("scm-merge-theirs")).toContainText("pub fn theirs() {}");
  const resolution = page.getByTestId("scm-merge-resolution");
  await expect(resolution).toHaveValue(/<<<<<<< HEAD/);
  // The whole-side actions are present but the text editor is the primary route here.
  await expect(page.getByTestId("scm-merge-keep-ours")).toBeEnabled();

  // The unsaved-resolution guard: editing then selecting another file asks before discarding.
  await resolution.fill("edited\n");
  await page.getByTestId("scm-merge-file-assets-logo-bin").click();
  const guard = page.getByRole("dialog", { name: "Discard unsaved resolution?" });
  await expect(guard).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(guard).toBeHidden();
  await expect(row).toHaveAttribute("aria-current", "true");

  // Per-region choices are keyboard operable and compose the resolution buffer.
  await page.getByTestId("scm-region-0-ours").focus();
  await page.keyboard.press("Enter");
  await expect(resolution).toHaveValue("pub fn a() {}\npub fn ours() {}\n");
  await expect(page.getByTestId("scm-merge-save")).toBeEnabled();
  await page.getByTestId("scm-region-0-theirs").focus();
  await page.keyboard.press("Enter");
  await expect(resolution).toHaveValue("pub fn a() {}\npub fn theirs() {}\n");
  await page.getByTestId("scm-region-0-both").focus();
  await page.keyboard.press("Enter");
  await expect(resolution).toHaveValue("pub fn a() {}\npub fn ours() {}\npub fn theirs() {}\n");
  await page.getByTestId("scm-region-0-ours").click();

  // The capture shows the surface's main state: three panes, the whole-side actions, the region
  // row, the composed resolution and the enabled save.
  await expect(page.getByTestId("scm-merge-ours")).toContainText("pub fn ours() {}");
  await capture(page, testInfo.project.name, "ide-merge");

  // Save + mark resolved: a conditional write (base digest + confirm), then stage.
  await page.getByTestId("scm-merge-save").focus();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("scm-merge-note")).toContainText("Resolved src/lib.rs");
  await expect(page.getByTestId("scm-merge-note")).toContainText("1 conflicted file remaining");
  await expect(page.getByTestId("scm-merge-summary")).toContainText("1 conflicted file");
  const saved = await lastCommand(page, "git_conflict_resolve");
  expect(saved?.args?.request).toMatchObject({
    path: "src/lib.rs",
    confirm: true,
    base_sha256: "d".repeat(64),
  });

  // A symlink conflict is data now: its target panes are shown (the link is never dereferenced)
  // and a whole side can be kept.
  await page.getByTestId("scm-merge-file-assets-logo-bin").click();
  await expect(page.getByTestId("scm-merge-ours")).toContainText("symbolic link → target-ours");
  await expect(page.getByTestId("scm-merge-theirs")).toContainText("symbolic link → target-theirs");
  await expect(page.getByTestId("scm-merge-keep-theirs")).toBeEnabled();
  await expect(page.getByTestId("scm-merge-resolution")).toHaveCount(0);
  await expectNoAxe(page);
});

test("whole-side actions resolve a binary, a delete/modify and a submodule by keyboard", async ({
  page,
}, testInfo) => {
  await openMerge(page, {
    conflicts: SCM_CONFLICTS_WHOLE,
    conflictData: SCM_CONFLICT_DATA_WHOLE,
  });
  await expect(page.getByTestId("scm-merge-summary")).toContainText("3 conflicted files");

  // Binary: no decoded text; size/mode/digest metadata; keep-theirs behind a typed confirmation.
  await page.getByTestId("scm-merge-file-blob-bin").focus();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("scm-merge-ours")).toContainText("(binary:");
  await expect(page.getByTestId("scm-merge-read-note")).toContainText("never decoded");
  await expect(page.getByTestId("scm-merge-resolution")).toHaveCount(0);
  const keepTheirs = page.getByTestId("scm-merge-keep-theirs");
  await keepTheirs.focus();
  await page.keyboard.press("Enter");
  const keepDialog = page.getByRole("dialog", { name: "Keep their version of blob.bin?" });
  await expect(keepDialog).toBeVisible();
  await expect(keepDialog).toContainText("No content is decoded");
  await page.keyboard.press("Escape");
  await expect(keepDialog).toBeHidden();
  await keepTheirs.focus();
  await page.keyboard.press("Enter");
  await page
    .getByRole("dialog", { name: "Keep their version of blob.bin?" })
    .getByRole("button", { name: "Keep theirs" })
    .click();
  await expect(page.getByTestId("scm-merge-note")).toContainText("Kept their version of blob.bin");
  await expect(page.getByTestId("scm-merge-note")).toContainText("2 conflicted files remaining");
  const kept = await lastCommand(page, "git_conflict_action");
  expect(kept?.args?.request).toMatchObject({
    path: "blob.bin",
    action: "keep_theirs",
    confirm: true,
  });

  // Delete/modify: the missing side is stated and cannot be kept; delete is confirmed and typed.
  await page.getByTestId("scm-merge-file-README-md").focus();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("scm-merge-ours")).toContainText("(no ours stage)");
  await expect(page.getByTestId("scm-merge-keep-ours")).toBeDisabled();
  const remove = page.getByTestId("scm-merge-delete");
  await remove.focus();
  await page.keyboard.press("Enter");
  const deleteDialog = page.getByRole("dialog", { name: "Delete README.md?" });
  await expect(deleteDialog).toContainText("git rm");
  await deleteDialog.getByRole("button", { name: "Delete path" }).click();
  await expect(page.getByTestId("scm-merge-note")).toContainText("Deleted README.md");
  await expect(page.getByTestId("scm-merge-summary")).toContainText("1 conflicted file");
  const deleted = await lastCommand(page, "git_conflict_action");
  expect(deleted?.args?.request).toMatchObject({
    path: "README.md",
    action: "delete",
    confirm: true,
  });

  // Submodule: no work-tree read; the gitlink side is kept and the conflict count reaches zero.
  await page.getByTestId("scm-merge-file-vendor-sub").focus();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("scm-merge-file-meta")).toContainText("submodule");
  await expect(page.getByTestId("scm-merge-ours")).toContainText("submodule gitlink →");
  await capture(page, testInfo.project.name, "ide-merge-whole");
  await page.getByTestId("scm-merge-keep-ours").focus();
  await page.keyboard.press("Enter");
  await page
    .getByRole("dialog", { name: "Keep our version of vendor-sub?" })
    .getByRole("button", { name: "Keep ours" })
    .click();
  await expect(page.getByTestId("scm-merge-note")).toContainText(
    "no conflicted files remain — continue when ready",
  );
  await expect(page.getByTestId("scm-merge-continue")).toBeEnabled();
  await expectNoAxe(page);
});

test("a custom conflict-marker size is named and parsed from the keyboard", async ({ page }) => {
  await openMerge(page, {
    conflicts: SCM_CONFLICTS_CUSTOM,
    conflictData: SCM_CONFLICT_DATA_CUSTOM,
  });
  await page.getByTestId("scm-merge-file-notes-txt").focus();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("scm-merge-file-meta")).toContainText("1 × 8 characters");
  await expect(page.getByTestId("scm-merge-read-note")).toContainText(
    "conflict-marker-size=8 (8-character markers)",
  );
  await page.getByTestId("scm-region-0-theirs").focus();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("scm-merge-resolution")).toHaveValue("line 1\ntheirs\n");
  await expect(page.getByTestId("scm-merge-save")).toBeEnabled();
  await expectNoAxe(page);
});

test("git am is detected, aborted and continued under the same gating", async ({ page }) => {
  await openMerge(page, {
    conflicts: SCM_CONFLICTS_AM,
    conflictData: SCM_CONFLICT_DATA_AM,
  });
  await expect(page.getByTestId("scm-merge-summary")).toContainText("git am in progress");
  const abort = page.getByTestId("scm-merge-abort");
  await expect(abort).toHaveText("Abort git am");
  await abort.focus();
  await page.keyboard.press("Enter");
  const dialog = page.getByRole("dialog", { name: "Abort git am" });
  await expect(dialog).toContainText("Abort git am?");
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  await abort.click();
  await page
    .getByRole("dialog", { name: "Abort git am" })
    .getByRole("button", { name: "Abort git am" })
    .click();
  await expect(page.getByTestId("scm-merge-note")).toContainText("Aborted git am.");
  const aborted = await lastCommand(page, "git_conflict_abort");
  expect(aborted?.args?.request).toMatchObject({ operation: "am" });
  await expectNoAxe(page);

  // Continue an `am` with no conflicted files left: the note names the operation.
  await openMerge(page, {
    conflicts: { ...SCM_CONFLICTS_EMPTY, operation: "am" },
  });
  await expect(page.getByTestId("scm-merge-empty")).toContainText("Continue the operation");
  const proceed = page.getByTestId("scm-merge-continue");
  await proceed.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("scm-merge-note")).toContainText("Continued git am; it finished.");
  await expect(page.getByTestId("scm-merge-summary")).toContainText(
    "No merge, rebase, cherry-pick or git am is in progress.",
  );
  await expectNoAxe(page);
});

test("continue finishes a merge with no conflicted files left", async ({ page }) => {
  await openMerge(page, { conflicts: SCM_CONFLICTS_EMPTY });
  await expect(page.getByTestId("scm-merge-summary")).toContainText("no conflicted files remain");
  await expect(page.getByTestId("scm-merge-empty")).toContainText("Continue the operation");
  const proceed = page.getByTestId("scm-merge-continue");
  await expect(proceed).toBeEnabled();
  await proceed.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("scm-merge-note")).toContainText("Continued the merge");
  const continued = await lastCommand(page, "git_conflict_continue");
  expect(continued?.args?.request).toMatchObject({});
  await expect(page.getByTestId("scm-merge-summary")).toContainText(
    "No merge, rebase, cherry-pick or git am is in progress.",
  );
  await expect(proceed).toBeDisabled();
  await expectNoAxe(page);
});

test("abort is confirmed by keyboard and the command names the operation", async ({ page }) => {
  await openMerge(page);
  const abort = page.getByTestId("scm-merge-abort");
  await expect(abort).toHaveText("Abort merge");
  await abort.focus();
  await page.keyboard.press("Enter");
  const dialog = page.getByRole("dialog", { name: "Abort merge" });
  await expect(dialog).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  await abort.click();
  await page
    .getByRole("dialog", { name: "Abort merge" })
    .getByRole("button", { name: "Abort merge" })
    .click();
  await expect(page.getByTestId("scm-merge-note")).toContainText("Aborted the merge");
  const aborted = await lastCommand(page, "git_conflict_abort");
  expect(aborted?.args?.request).toMatchObject({ operation: "merge" });
  await expect(abort).toBeDisabled();
  await expectNoAxe(page);
});

test("a repository with no operation shows the typed empty state", async ({ page }) => {
  await openMerge(page, { conflicts: SCM_CONFLICTS_NONE });
  await expect(page.getByTestId("scm-merge-summary")).toContainText(
    "No merge, rebase, cherry-pick or git am is in progress.",
  );
  await expect(page.getByTestId("scm-merge-empty")).toContainText(
    "No merge, rebase, cherry-pick or git am is in progress.",
  );
  await expect(page.getByTestId("scm-merge-continue")).toBeDisabled();
  await expect(page.getByTestId("scm-merge-abort")).toBeDisabled();
  await expectNoAxe(page);
});
