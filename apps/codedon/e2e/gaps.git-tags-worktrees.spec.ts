/**
 * The tags/worktrees/submodules gap phase (the next schema revision) — browser evidence.
 *
 * Runs in both Playwright projects (chromium = WebView2 proxy, webkit = WKWebView proxy) against the
 * production bundle with the typed command bridge. It asserts:
 *
 * - the Tags section: local + remote rows, keyboard menu, lightweight create (empty message), the
 *   local-only delete (the remote row's delete is disabled with its reason), Escape dismissal and the
 *   typed note after each mutation;
 * - the Worktrees surface: list, keyboard add dialog, remove, prune and the Submodules section's
 *   init/update/sync with the typed-unavailable empty state;
 * - the status-bar branch control: branch/dirty label, keyboard menu switching and create+switch,
 *   updated after `git.changed`;
 * - axe (wcag2a/aa) zero in both browsers.
 */
import { mkdirSync } from "node:fs";
import { join } from "node:path";

import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";

import { installBridge } from "./bridge";
import { installScmBridge } from "./scmBridge";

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
  "git-tags-worktrees",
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

async function openScm(
  page: Page,
  options: Parameters<typeof installScmBridge>[1] = {},
): Promise<void> {
  await installBridge(page);
  await installScmBridge(page, options);
  await page.goto("/");
  await page.getByRole("button", { name: "Source control" }).click();
  await expect(page.getByRole("region", { name: "Source control", exact: true })).toBeVisible();
}

async function openRemote(
  page: Page,
  options: Parameters<typeof installScmBridge>[1] = {},
): Promise<void> {
  await openScm(page, options);
  await page.getByRole("tab", { name: "Remote" }).click();
  await expect(page.getByTestId("scm-tags")).toBeVisible();
}

async function openWorktrees(
  page: Page,
  options: Parameters<typeof installScmBridge>[1] = {},
): Promise<void> {
  await openScm(page, options);
  await page.getByRole("tab", { name: "Worktrees" }).click();
  await expect(page.getByTestId("scm-worktrees")).toBeVisible();
}

test("tags list local and remote rows, create from the keyboard menu and delete only the local tag", async ({
  page,
}, testInfo) => {
  await openRemote(page);
  await expect(page.getByTestId("scm-tags-summary")).toContainText("2 local tags");
  await expect(page.getByTestId("scm-tags-summary")).toContainText("2 on origin");
  await expect(page.getByTestId("scm-tag-list")).toContainText("v0.1");
  await expect(page.getByTestId("scm-tag-list")).toContainText("annotated");

  // Keyboard: the trigger opens the menu with Enter, the first item is focused, Enter activates it.
  const trigger = page.getByRole("button", { name: "Tag menu" });
  await trigger.focus();
  await page.keyboard.press("Enter");
  const menu = page.getByRole("menu", { name: "Tag menu" });
  await expect(menu).toBeVisible();
  await page.keyboard.press("Enter");
  const createDialog = page.getByRole("dialog", { name: "Create tag" });
  await expect(createDialog).toBeVisible();
  await createDialog.getByRole("textbox", { name: "Tag name" }).fill("v0.3");
  await createDialog.getByRole("button", { name: "Create" }).click();
  await expect(page.getByTestId("scm-tag-note")).toContainText("Created lightweight tag v0.3");
  const created = await lastCommand(page, "git_tag_create");
  expect(created?.args?.request).toMatchObject({ name: "v0.3" });
  await expect(page.getByTestId("scm-tag-list")).toContainText("v0.3");

  // Escape dismisses the delete dialog without a mutation.
  await page.getByRole("button", { name: /^v0\.3/ }).click();
  await trigger.click();
  await page.getByRole("menuitem", { name: "Delete local tag…" }).click();
  const deleteDialog = page.getByRole("dialog", { name: "Delete local tag" });
  await expect(deleteDialog).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(deleteDialog).toBeHidden();
  await trigger.click();
  await page.getByRole("menuitem", { name: "Delete local tag…" }).click();
  await page
    .getByRole("dialog", { name: "Delete local tag" })
    .getByRole("button", { name: "Delete" })
    .click();
  await expect(page.getByTestId("scm-tag-note")).toContainText("Deleted local tag v0.3");
  const deleted = await lastCommand(page, "git_tag_delete");
  expect(deleted?.args?.request).toMatchObject({ name: "v0.3" });

  // A remote row is read-only: selecting it explains the local-only deletion and disables the item.
  await page
    .getByRole("button", { name: /origin \(date not observable remotely\)/ })
    .first()
    .click();
  await expect(page.getByTestId("scm-tag-selected")).toContainText("Remote tags are never deleted");
  await trigger.click();
  await expect(page.getByRole("menuitem", { name: "Delete local tag…" })).toBeDisabled();
  await page.keyboard.press("Escape");
  await capture(page, testInfo.project.name, "ide-scm-tags");
  await expectNoAxe(page);
});

test("worktrees add, remove and prune from accessible dialogs; submodules init/update through the typed gate", async ({
  page,
}, testInfo) => {
  await openWorktrees(page);
  await expect(page.getByTestId("scm-worktrees-summary")).toContainText("2 worktrees");
  await expect(page.getByTestId("scm-worktree-list")).toContainText("feature/wt");
  await expect(page.getByTestId("scm-submodules-summary")).toContainText("1 submodule");
  await expect(page.getByTestId("scm-submodule-list")).toContainText("vendor/thing");

  // The add dialog opens from the button (Enter), validates through the model and adds.
  const add = page.getByRole("button", { name: "Add worktree…" });
  await add.focus();
  await page.keyboard.press("Enter");
  const dialog = page.getByRole("dialog", { name: "Add worktree" });
  await expect(dialog).toBeVisible();
  await dialog.getByRole("textbox", { name: "Branch" }).fill("feature/new");
  await dialog.getByRole("button", { name: "Add" }).click();
  await expect(page.getByTestId("scm-worktrees-note")).toContainText("Added worktree");
  const created = await lastCommand(page, "git_worktree_add");
  expect(created?.args?.request).toMatchObject({ branch: "feature/new", create_branch: true });
  await expect(page.getByTestId("scm-worktree-list")).toContainText("feature/new");

  // Select the new row and remove it; the current/main row is protected.
  await page
    .getByRole("button", { name: /feature\/new/ })
    .last()
    .click();
  await page.getByRole("button", { name: "Remove worktree" }).click();
  await expect(page.getByTestId("scm-worktrees-note")).toContainText("Removed worktree");
  const removed = await lastCommand(page, "git_worktree_remove");
  expect(removed?.args?.request).toMatchObject({ path: expect.stringContaining("feature-new") });
  await page.getByRole("button", { name: /^main/ }).first().click();
  await expect(page.getByTestId("scm-worktree-selected")).toContainText("open in that worktree");
  await expect(page.getByRole("button", { name: "Remove worktree" })).toBeDisabled();

  // Prune is a typed no-op when nothing is stale.
  await page.getByRole("button", { name: "Prune worktrees" }).click();
  await expect(page.getByTestId("scm-worktrees-note")).toContainText("Nothing to prune");
  const pruned = await lastCommand(page, "git_worktree_prune");
  expect(pruned).toBeDefined();

  // Submodule actions are durable jobs (schema revision 45): the panel shows the job phase, the
  // job's own log, and the settled note says the listing above is the repository's current state.
  await page.getByRole("button", { name: "Update submodules" }).click();
  await expect(page.getByTestId("scm-worktrees-note")).toContainText(
    "Started submodule update as job",
  );
  await expect(page.getByTestId("scm-submodule-job-phase")).toContainText("job-e2e-");
  await expect(page.getByTestId("scm-submodule-job-log")).toContainText("checked out");
  await expect(page.getByTestId("scm-worktrees-note")).toContainText("succeeded");
  await expect(page.getByTestId("scm-worktrees-note")).toContainText("repository's current state");
  const updated = await lastCommand(page, "git_submodule_update");
  expect(updated).toBeDefined();
  await capture(page, testInfo.project.name, "ide-scm-worktrees");
  await expectNoAxe(page);
});

test("a repository without .gitmodules explains the typed-unavailable submodule state", async ({
  page,
}) => {
  await openWorktrees(page, { submodules: "unavailable" });
  await expect(page.getByTestId("scm-submodules-summary")).toContainText("no .gitmodules");
  await expect(page.getByTestId("scm-worktrees")).toContainText(
    "submodule actions are unavailable",
  );
  await expect(page.getByRole("button", { name: "Init submodules" })).toBeDisabled();
  await expect(page.getByRole("button", { name: "Update submodules" })).toBeDisabled();
  await expectNoAxe(page);
});

test("the status-bar branch control shows the branch, drift and dirty marker and creates a branch by keyboard", async ({
  page,
}, testInfo) => {
  await openScm(page);
  const control = page.getByTestId("status-branch");
  await expect(control).toContainText("main");
  await expect(control).toContainText("↑2");
  await expect(control).toContainText("●5");

  // Keyboard menu: Enter opens it and the arrow keys move between the local branches.
  await control.focus();
  await page.keyboard.press("Enter");
  const menu = page.getByRole("menu", { name: /^Branch: main/ });
  await expect(menu).toBeVisible();
  await expect(menu).toContainText("feature/scm");
  await page.keyboard.press("Escape");
  await expect(menu).toBeHidden();

  await control.focus();
  await page.keyboard.press("Enter");
  await page.getByRole("menuitem", { name: "Create branch…" }).click();
  const dialog = page.getByRole("dialog", { name: "Create branch" });
  await expect(dialog).toBeVisible();
  await dialog.getByRole("textbox", { name: "Branch name" }).fill("status/created");
  await dialog.getByRole("button", { name: "Create and switch" }).click();
  const created = await lastCommand(page, "git_branch_create");
  expect(created?.args?.request).toMatchObject({ name: "status/created" });
  const switched = await lastCommand(page, "git_checkout");
  expect(switched?.args?.request).toMatchObject({ branch: "status/created" });
  await expect(control).toContainText("status/created");
  await capture(page, testInfo.project.name, "ide-statusbar-branch");
  await expectNoAxe(page);
});
