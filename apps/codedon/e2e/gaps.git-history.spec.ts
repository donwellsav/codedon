/**
 * The git-history gap phase (blame, history graph, remote verbs) — browser evidence.
 *
 * Runs in both Playwright projects (chromium = WebView2 proxy, webkit = WKWebView proxy) against
 * the production bundle with the typed command bridge. It asserts:
 *
 * - the five SCM surfaces are React Aria tabs and keyboard-reachable (ArrowRight moves);
 * - History paints the engine's lanes/edges, opens a commit's detail, and previews a changed file
 *   at that commit read-only;
 * - Blame reads the editor's open file, shows the strip and opens the commit dialog (hover title +
 *   press), with the engine's rows;
 * - Remote lists the remotes, explains why a verb is disabled, runs fetch and shows the bounded
 *   progress log; a branch with no upstream gets an explained refusal instead of a dead button;
 * - axe (wcag2a/aa) zero on both browsers.
 */
import { mkdirSync } from "node:fs";
import { join } from "node:path";

import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";

import { openReadme } from "./b8Helpers";
import { installBridge } from "./bridge";
import { installScmBridge } from "./scmBridge";
import { SCM_REMOTES_NO_UPSTREAM } from "./scmFixtures";

interface RecordedCall {
  command: string;
  args?: {
    query?: Record<string, unknown>;
    request?: Record<string, unknown>;
  };
}

async function openScm(page: Page, overrides?: { remotes?: unknown }): Promise<void> {
  await installBridge(page);
  await installScmBridge(page, overrides);
  await page.goto("/");
  await page.getByRole("button", { name: "Source control" }).click();
  await expect(page.getByRole("region", { name: "Source control", exact: true })).toBeVisible();
  await expect(page.getByTestId("scm-branch")).toBeVisible();
}

async function lastCommand(page: Page, command: string): Promise<RecordedCall | undefined> {
  const calls = await page.evaluate(
    () =>
      (window as unknown as { __CODEDON_E2E_CALLS__?: RecordedCall[] }).__CODEDON_E2E_CALLS__ ?? [],
  );
  return [...calls].reverse().find((call) => call.command === command);
}

/** The committed capture directory (Chromium = the WebView2 proxy, written once per surface). */
const CAPTURE_DIR = join(import.meta.dirname, "..", "..", "..", "docs", "evidence", "git-history");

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

test("the seven SCM surfaces are tabs and the History graph opens a commit's files", async ({
  page,
}, testInfo) => {
  await openScm(page);
  const tabs = page.getByRole("tablist", { name: "Source control surfaces" });
  await expect(tabs.getByRole("tab")).toHaveCount(7);
  await expect(tabs.getByRole("tab", { name: "Changes" })).toHaveAttribute("aria-selected", "true");

  // Keyboard: ArrowRight moves from Changes to History and activates it.
  await tabs.getByRole("tab", { name: "Changes" }).focus();
  await page.keyboard.press("ArrowRight");
  await expect(tabs.getByRole("tab", { name: "History" })).toHaveAttribute("aria-selected", "true");
  await expect(page.getByTestId("scm-history-summary")).toContainText("3 commits");
  const history = await lastCommand(page, "git_history");
  expect(history?.args?.query).toMatchObject({ workspace: expect.stringContaining("ws-") });

  // Commit-to-commit diff: two revisions produce the bounded compare listing and patch.
  const compare = page.getByRole("group", { name: "Compare revisions" });
  await compare.getByLabel("From").fill("HEAD~1");
  await compare.getByLabel("To").fill("HEAD");
  await compare.getByRole("button", { name: "Compare revisions" }).click();
  await expect(page.getByTestId("scm-history-compare")).toContainText("README.md");
  await expect(page.getByTestId("scm-history-compare-patch")).toContainText(
    "diff --git a/README.md b/README.md",
  );
  const compared = await lastCommand(page, "git_compare");
  expect(compared?.args?.query).toMatchObject({ from: "HEAD~1", to: "HEAD" });

  // The engine's graph edges are painted: two nodes have a parent edge on this page.
  const svgLines = page.locator(".cd-scm-graph-svg line");
  await expect(svgLines).toHaveCount(2);

  // Selecting a merge commit loads its detail; its changed files include a rename and a binary.
  await page.getByRole("button", { name: /aaaaaaa · merge the scm panel/ }).click();
  await expect(page.getByTestId("scm-commit-title")).toContainText("merge the scm panel");
  await expect(page.getByTestId("scm-commit-meta")).toContainText("2 parents");
  const detail = await lastCommand(page, "git_commit_detail");
  expect(detail?.args?.query).toMatchObject({ sha: "a".repeat(40) });
  await expect(page.getByRole("button", { name: /modified README\.md/ })).toBeVisible();
  await expect(page.getByRole("button", { name: /renamed src\/lib\.rs/ })).toBeVisible();

  // A changed file previews read-only at that commit (the engine's `git_show`).
  await page.getByRole("button", { name: /modified README\.md/ }).click();
  await expect(page.getByTestId("scm-show")).toContainText("The SCM panel is here.");
  const show = await lastCommand(page, "git_show");
  expect(show?.args?.query).toMatchObject({ sha: "a".repeat(40), path: "README.md" });
  await capture(page, testInfo.project.name, "ide-scm-history");
  await expectNoAxe(page);
});

test("Blame reads the open editor file and opens the commit dialog", async ({ page }, testInfo) => {
  await installBridge(page);
  await installScmBridge(page);
  await page.goto("/");
  await openReadme(page);
  await page.getByRole("button", { name: "Source control" }).click();
  await page.getByRole("tab", { name: "Blame" }).click();
  await expect(page.getByTestId("scm-blame-summary")).toContainText("README.md");
  await expect(page.getByTestId("scm-blame-summary")).toContainText("2 lines");
  const blame = await lastCommand(page, "git_blame");
  expect(blame?.args?.query).toMatchObject({ path: "README.md" });

  const row = page.getByRole("button", {
    name: /line 1: aaaaaaa Codedon Test, .* — merge the scm panel/,
  });
  await expect(row).toHaveAttribute("title", /merge the scm panel/);
  await row.click();
  await expect(page.getByTestId("scm-blame-commit")).toContainText("a".repeat(40));
  await expect(page.getByTestId("scm-blame-commit")).toContainText("Codedon Test");
  await capture(page, testInfo.project.name, "ide-scm-blame");
  await page.getByRole("button", { name: "Close" }).click();
  await expectNoAxe(page);
});

test("Remote lists the remotes and runs fetch as a durable job", async ({ page }, testInfo) => {
  await openScm(page);
  await page.getByRole("tab", { name: "Remote" }).click();
  await expect(page.getByTestId("scm-remote-list")).toContainText("origin");
  await expect(page.getByTestId("scm-remote-list")).toContainText("origin/main");
  await expect(page.getByRole("button", { name: "Pull (fast-forward)" })).toBeEnabled();
  await expect(page.getByRole("button", { name: "Push", exact: true })).toBeEnabled();

  await page.getByRole("button", { name: "Fetch", exact: true }).click();
  // The 202 job row is followed by polling, then the typed result is read.
  await expect(page.getByTestId("scm-remote-job")).toBeVisible();
  await expect(page.getByTestId("scm-remote-result")).toContainText("fetch: origin", {
    timeout: 5000,
  });
  await expect(page.getByTestId("scm-remote-job-log")).toContainText("From https://example.test");
  await expect(page.getByTestId("scm-remote-job-phase")).toContainText("succeeded");
  const fetch = await lastCommand(page, "git_fetch");
  expect(fetch?.args?.request).toMatchObject({ workspace: expect.stringContaining("ws-") });
  const job = await lastCommand(page, "job_get");
  expect(job?.args).toMatchObject({ id: expect.stringContaining("job-") });
  await capture(page, testInfo.project.name, "ide-scm-remote");
  await expectNoAxe(page);
});

test("a branch with no upstream explains the refusal instead of offering the verb", async ({
  page,
}) => {
  await openScm(page, { remotes: SCM_REMOTES_NO_UPSTREAM });
  await page.getByRole("tab", { name: "Remote" }).click();
  await expect(page.getByRole("button", { name: "Pull (fast-forward)" })).toBeDisabled();
  await expect(page.getByTestId("scm-remote")).toContainText("has no upstream");
  await expect(page.getByRole("button", { name: "Fetch", exact: true })).toBeEnabled();
  await expectNoAxe(page);
});
test("the Verify surface runs explicit checks and records the path states", async ({ page }) => {
  await openScm(page);
  await page.getByRole("tab", { name: "Verify" }).click();
  await expect(page.getByRole("region", { name: "Verification", exact: false })).toBeVisible();
  await page.getByLabel("Command (argv, no shell)").fill("git --version");
  await page.getByRole("button", { name: "Run verification" }).click();
  await expect(page.getByTestId("verification-verdict")).toContainText("passed");
  await expect(page.getByRole("region", { name: "Verification result" })).toContainText(
    "src/lib.rs",
  );
  await expect(page.getByRole("region", { name: "Verification result" })).toContainText(
    "unchanged",
  );
  const axe = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
  expect(axe.violations).toEqual([]);
});
