/**
 * The remote-jobs & branch gap phase (schema revision 31) — browser evidence.
 *
 * Runs in both Playwright projects (chromium = WebView2 proxy, webkit = WKWebView proxy) against
 * the production bundle with the typed command bridge. It asserts:
 *
 * - the remote verbs are durable jobs: the 202 `JobView` is followed by polling, a typed refusal is
 *   rendered from the settled job (`git_auth_failed`), Retry starts a new job, and an interrupted
 *   job says the work is unknown instead of claiming success;
 * - the branch menu is keyboard-operable and its create/rename/delete dialogs are accessible,
 *   with the checked-out branch's protected delete explained;
 * - axe (wcag2a/aa) zero in both browsers.
 */
import { mkdirSync } from "node:fs";
import { join } from "node:path";

import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";

import { installBridge } from "./bridge";
import { installScmBridge, type ScmJobMode } from "./scmBridge";

interface RecordedCall {
  command: string;
  args?: {
    query?: Record<string, unknown>;
    request?: Record<string, unknown>;
    id?: string;
  };
}

async function openRemote(
  page: Page,
  options: { jobMode?: ScmJobMode; remotes?: unknown } = {},
): Promise<void> {
  await installBridge(page);
  await installScmBridge(page, options);
  await page.goto("/");
  await page.getByRole("button", { name: "Source control" }).click();
  await expect(page.getByRole("region", { name: "Source control", exact: true })).toBeVisible();
  await page.getByRole("tab", { name: "Remote" }).click();
  await expect(page.getByTestId("scm-remote-list")).toContainText("origin");
}

async function lastCommand(page: Page, command: string): Promise<RecordedCall | undefined> {
  const calls = await page.evaluate(
    () =>
      (window as unknown as { __CODEDON_E2E_CALLS__?: RecordedCall[] }).__CODEDON_E2E_CALLS__ ?? [],
  );
  return [...calls].reverse().find((call) => call.command === command);
}

/** The committed capture directory (Chromium = the WebView2 proxy, written once per surface). */
const CAPTURE_DIR = join(
  import.meta.dirname,
  "..",
  "..",
  "..",
  "docs",
  "evidence",
  "git-remote-jobs",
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

test("a failed durable remote job explains its typed refusal and retries as a new job", async ({
  page,
}, testInfo) => {
  await openRemote(page, { jobMode: "fail" });
  await page.getByRole("button", { name: "Fetch", exact: true }).click();
  // The job settles failed; the panel reads the typed refusal from the result route.
  await expect(page.getByTestId("scm-remote-failure")).toContainText("git_auth_failed", {
    timeout: 5000,
  });
  await expect(page.getByTestId("scm-remote-failure")).toContainText("never prompts");
  await expect(page.getByTestId("scm-remote-job-phase")).toContainText("failed");
  const fetch = await lastCommand(page, "git_fetch");
  expect(fetch?.args?.request).toMatchObject({ workspace: expect.stringContaining("ws-") });
  const result = await lastCommand(page, "git_remote_job");
  expect(result?.args?.id).toEqual(expect.stringContaining("job-"));

  // Retry submits a new durable job; the fake's retry succeeds and the panel follows the new id.
  await page.getByRole("button", { name: "Retry job" }).click();
  await expect(page.getByTestId("scm-remote-result")).toContainText("fetch: origin", {
    timeout: 5000,
  });
  const retry = await lastCommand(page, "job_retry");
  expect(retry?.args?.id).toEqual(expect.stringContaining("job-"));
  await capture(page, testInfo.project.name, "ide-scm-jobs");
  await expectNoAxe(page);
});

test("an interrupted remote job says the work is unknown and is never retried", async ({
  page,
}) => {
  await openRemote(page, { jobMode: "interrupted" });
  await page.getByRole("button", { name: "Fetch", exact: true }).click();
  await expect(page.getByTestId("scm-remote-job-phase")).toContainText(
    "whether the remote changed is unknown",
    { timeout: 5000 },
  );
  await expect(page.getByTestId("scm-remote-result")).toContainText("without claiming an outcome");
  await expect(page.getByRole("button", { name: "Retry job" })).toBeDisabled();
  await expect(page.getByTestId("scm-remote-job")).toContainText("never retried");
  await expectNoAxe(page);
});

test("the branch menu creates, renames and deletes branches through accessible dialogs", async ({
  page,
}, testInfo) => {
  await openRemote(page);
  await expect(page.getByTestId("scm-branches-summary")).toContainText("2 local");

  // Keyboard: the trigger opens the menu (Space/Enter activation) and the first item is focused.
  const trigger = page.getByTestId("scm-branches").getByRole("button", { name: "Branch menu" });
  await trigger.focus();
  await page.keyboard.press("Enter");
  const menu = page.getByRole("menu", { name: "Branch menu" });
  await expect(menu).toBeVisible();
  await page.keyboard.press("Enter");
  const createDialog = page.getByRole("dialog", { name: "Create branch" });
  await expect(createDialog).toBeVisible();
  await createDialog.getByRole("textbox", { name: "Branch name" }).fill("feature/created");
  await createDialog.getByRole("button", { name: "Create" }).click();
  await expect(page.getByTestId("scm-branch-note")).toContainText("Created branch feature/created");
  const created = await lastCommand(page, "git_branch_create");
  expect(created?.args?.request).toMatchObject({ name: "feature/created" });
  await expect(page.getByTestId("scm-branch-list")).toContainText("feature/created");

  // Select the new branch, rename it from the menu, then delete it.
  await page.getByRole("button", { name: /^feature\/created/ }).click();
  await trigger.click();
  await page.getByRole("menuitem", { name: "Rename branch…" }).click();
  const renameDialog = page.getByRole("dialog", { name: "Rename branch" });
  await expect(renameDialog).toBeVisible();
  await renameDialog.getByRole("textbox", { name: "New name" }).fill("feature/renamed");
  await renameDialog.getByRole("button", { name: "Rename" }).click();
  await expect(page.getByTestId("scm-branch-note")).toContainText("Renamed branch");
  const renamed = await lastCommand(page, "git_branch_rename");
  expect(renamed?.args?.request).toMatchObject({
    from: "feature/created",
    to: "feature/renamed",
  });

  await page.getByRole("button", { name: /^feature\/renamed/ }).click();
  await trigger.click();
  await page.getByRole("menuitem", { name: "Delete branch…" }).click();
  const deleteDialog = page.getByRole("dialog", { name: "Delete branch" });
  await expect(deleteDialog).toBeVisible();
  // Escape dismisses the modal without a mutation (the dialog is focus-trapped).
  await page.keyboard.press("Escape");
  await expect(deleteDialog).toBeHidden();
  await trigger.click();
  await page.getByRole("menuitem", { name: "Delete branch…" }).click();
  await page
    .getByRole("dialog", { name: "Delete branch" })
    .getByRole("button", { name: "Delete" })
    .click();
  await expect(page.getByTestId("scm-branch-note")).toContainText("Deleted feature/renamed");
  const deleted = await lastCommand(page, "git_branch_delete");
  expect(deleted?.args?.request).toMatchObject({ name: "feature/renamed" });

  // The checked-out branch is protected: selecting it explains why Delete is unavailable.
  await page.getByRole("button", { name: /^main · current/ }).click();
  await expect(page.getByTestId("scm-branch-selected")).toContainText("protected");
  await trigger.click();
  await expect(page.getByRole("menuitem", { name: "Delete branch…" })).toBeDisabled();
  await page.keyboard.press("Escape");
  await capture(page, testInfo.project.name, "ide-scm-branches");
  await expectNoAxe(page);
});
