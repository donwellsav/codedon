/**
 * The in-app history-operation gap phase (schema revision 43) — browser evidence.
 *
 * Runs in both Playwright projects (chromium = WebView2 proxy, webkit = WKWebView proxy) against the
 * production bundle with the typed command bridge. It asserts:
 *
 * - the Remote surface starts a merge/rebase/cherry-pick in-app: the target dialog validates the
 *   revision, `git_operation` is recorded with the exact kind/target, a completed start reports the
 *   new head, and an in-progress operation disables the start control;
 * - a conflicted start is **not** claimed as success: it states the conflicted-file count and tells
 *   the user to resolve it in the Merge surface, which then shows the merge in progress;
 * - the History surface reverts a selected commit behind a confirmation, reporting the revert commit,
 *   and a conflicted revert points at the Merge surface;
 * - axe (wcag2a/aa) zero in both browsers.
 */
import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";

import { installBridge } from "./bridge";
import { installScmBridge } from "./scmBridge";
import { SCM_CONFLICTS_NONE } from "./scmFixtures";

interface RecordedCall {
  command: string;
  args?: {
    query?: Record<string, unknown>;
    request?: Record<string, unknown>;
    id?: string;
  };
}

async function openRemote(page: Page, options: Parameters<typeof installScmBridge>[1] = {}) {
  await installBridge(page);
  await installScmBridge(page, options);
  await page.goto("/");
  await page.getByRole("button", { name: "Source control" }).click();
  await expect(page.getByRole("region", { name: "Source control", exact: true })).toBeVisible();
  await page.getByRole("tab", { name: "Remote" }).click();
  await expect(page.getByTestId("scm-remote-list")).toContainText("origin");
}

async function openHistory(page: Page, options: Parameters<typeof installScmBridge>[1] = {}) {
  await installBridge(page);
  await installScmBridge(page, options);
  await page.goto("/");
  await page.getByRole("button", { name: "Source control" }).click();
  await expect(page.getByRole("region", { name: "Source control", exact: true })).toBeVisible();
  await page.getByRole("tab", { name: "History" }).click();
  await expect(page.getByTestId("scm-history")).toBeVisible();
  await page.locator(".cd-scm-graph-commit").first().click();
  await expect(page.getByTestId("scm-commit-title")).toBeVisible();
}

async function lastCommand(page: Page, command: string): Promise<RecordedCall | undefined> {
  const calls = await page.evaluate(
    () =>
      (window as unknown as { __CODEDON_E2E_CALLS__?: RecordedCall[] }).__CODEDON_E2E_CALLS__ ?? [],
  );
  return [...calls].reverse().find((call) => call.command === command);
}

async function expectNoAxe(page: Page): Promise<void> {
  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
  expect(results.violations).toEqual([]);
}

test("a merge is started in-app from the Remote surface and a completed start reports the new head", async ({
  page,
}) => {
  await openRemote(page, { conflicts: SCM_CONFLICTS_NONE });
  await expect(page.getByTestId("scm-start")).toBeVisible();
  const mergeButton = page.getByRole("button", { name: "Merge…" });
  await expect(mergeButton).toBeEnabled();
  await mergeButton.click();

  const dialog = page.getByRole("dialog", {
    name: "Merge a revision into the checked-out branch",
  });
  await expect(dialog).toBeVisible();
  const target = page.getByLabel("Target revision");
  await expect(page.getByRole("button", { name: "Start merge" })).toBeDisabled();
  await target.fill("feature");
  await expect(page.getByRole("button", { name: "Start merge" })).toBeEnabled();
  await page.getByRole("button", { name: "Start merge" }).click();

  await expect(page.getByTestId("scm-start-note")).toContainText("Merge completed");
  await expect(page.getByTestId("scm-start-note")).toContainText("9999999");
  const call = await lastCommand(page, "git_operation");
  expect(call?.args?.request).toMatchObject({ kind: "merge", target: "feature" });
  await expect(page.getByTestId("scm-start-conflict")).toHaveCount(0);
  await expectNoAxe(page);
});

test("a conflicted start is reported as conflicted and opens the merge editor state", async ({
  page,
}) => {
  await openRemote(page, { conflicts: SCM_CONFLICTS_NONE, startMode: "conflict" });
  await page.getByRole("button", { name: "Cherry-pick…" }).click();
  await page.getByLabel("Target revision").fill("feature");
  await page.getByRole("button", { name: "Start cherry-pick" }).click();

  // Never a success claim: the note names the conflict and points at the Merge surface.
  await expect(page.getByTestId("scm-start-note")).toContainText("stopped on 2 conflicted files");
  await expect(page.getByTestId("scm-start-note")).toContainText("Merge surface");
  await expect(page.getByTestId("scm-start-conflict")).toBeVisible();

  // The engine's `git.conflict` state is what the Merge surface paints.
  await page.getByRole("tab", { name: "Merge" }).click();
  await expect(page.getByTestId("scm-merge-summary")).toContainText("cherry-pick in progress");

  // The start verbs stay disabled while the operation is in progress.
  await page.getByRole("tab", { name: "Remote" }).click();
  await expect(page.getByTestId("scm-start-summary")).toContainText("in progress");
  await expect(page.getByRole("button", { name: "Merge…" })).toBeDisabled();
  await expectNoAxe(page);
});

test("a selected commit is reverted behind a confirmation and a revert conflict points at the Merge surface", async ({
  page,
}) => {
  await openHistory(page, { conflicts: SCM_CONFLICTS_NONE });
  const revert = page.getByRole("button", { name: "Revert commit…" });
  await expect(revert).toBeEnabled();
  await revert.click();

  const dialog = page.getByRole("dialog", { name: "Revert commit aaaaaaa?" });
  await expect(dialog).toBeVisible();
  await expect(dialog).toContainText("original commit is kept");
  await page.getByRole("button", { name: "Revert commit", exact: true }).click();

  await expect(page.getByTestId("scm-revert-note")).toContainText("Reverted as 8888888");
  const call = await lastCommand(page, "git_revert");
  expect(call?.args?.request).toMatchObject({ commit: "a".repeat(40) });
  await expectNoAxe(page);
});

test("a conflicted revert is never claimed as a success", async ({ page }) => {
  await openHistory(page, { conflicts: SCM_CONFLICTS_NONE, revertMode: "conflict" });
  await page.getByRole("button", { name: "Revert commit…" }).click();
  await page.getByRole("button", { name: "Revert commit", exact: true }).click();

  await expect(page.getByTestId("scm-revert-note")).toContainText("stopped on 1 conflicted file");
  await expect(page.getByTestId("scm-revert-conflict")).toBeVisible();
  await expect(page.getByTestId("scm-revert-note")).not.toContainText("Reverted as");
  await expectNoAxe(page);
});
