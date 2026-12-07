/**
 * Phase B8.8 browser evidence: the Agents panel's Chat / Review / Changes tabs, MCP wiring trust
 * dialog, per-hunk accept/revert, history/resume, adapter install and the receipt draft, plus the
 * terminal's AGENTS strip and preset launcher.
 *
 * Both Playwright projects run this suite (Chromium = the WebView2 proxy, WebKit = the WKWebView
 * proxy). Every assertion is over the typed bridge (the same command layer the product uses); no
 * assertion claims a model turn ran.
 */
import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";

import { installBridge, recordedCalls } from "./bridge";

async function openAgents(page: Page): Promise<void> {
  await installBridge(page);
  await page.goto("/");
  await expect(page.getByTestId("engine-state")).toContainText("Ready");
  await page
    .getByRole("navigation", { name: "Primary" })
    .getByRole("button", { name: "Agents" })
    .click();
  await expect(page.getByRole("region", { name: "Agents" })).toBeVisible();
}

async function noAxeViolations(page: Page): Promise<void> {
  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
  expect(results.violations).toEqual([]);
}

async function lastCall(page: Page, command: string): Promise<Record<string, unknown> | undefined> {
  const calls = await page.evaluate(
    () =>
      (window as unknown as { __CODEDON_E2E_CALLS__?: { command: string; args?: unknown }[] })
        .__CODEDON_E2E_CALLS__ ?? [],
  );
  return [...calls].reverse().find((call) => call.command === command) as
    Record<string, unknown> | undefined;
}

test("the agent panel exposes its surfaces and no axe violations", async ({ page }) => {
  await openAgents(page);
  const tabs = page.getByRole("tablist", { name: "Agent surfaces" });
  await expect(tabs.getByRole("tab")).toHaveText([
    "Chat",
    "Plan",
    "Context",
    "Evidence",
    "Policy",
    "Review",
    "Changes",
  ]);
  await expect(
    page.getByRole("tablist", { name: "Agent surfaces" }).getByRole("tab", { name: "Chat" }),
  ).toHaveAttribute("aria-selected", "true");
  await noAxeViolations(page);
});

test("the start form offers the harness's declared model and reasoning choices", async ({
  page,
}) => {
  await openAgents(page);
  const model = page.getByLabel("Model");
  const effort = page.getByLabel("Reasoning effort");
  await expect(model).toHaveValue("fast");
  await expect(model.locator("option")).toHaveText(["fast", "smart"]);
  await expect(effort).toHaveValue("low");
  await expect(effort.locator("option")).toHaveText(["low", "high"]);
  const isolation = page.getByLabel("Isolation");
  await expect(isolation).toHaveValue("staged");
  await expect(isolation.locator("option")).toHaveText([
    "Staged copy",
    "Git worktree (real branch)",
  ]);
  // The selected session records the model it was launched with.
  await expect(page.getByRole("region", { name: "Selected session" })).toContainText("model fast");
  await expect(page.getByRole("region", { name: "Selected session" })).toContainText("effort low");
});

test("the Context tab exposes rules, skills and the MCP registry", async ({ page }) => {
  await openAgents(page);
  await page
    .getByRole("tablist", { name: "Agent surfaces" })
    .getByRole("tab", { name: "Context" })
    .click();
  const panel = page.getByRole("region", { name: "Agent context", exact: false });
  await expect(page.getByRole("region", { name: "Repository rules" })).toBeVisible();
  await expect(page.getByRole("region", { name: "Skills" })).toBeVisible();
  await expect(page.getByRole("region", { name: "MCP server registry" })).toBeVisible();
  await expect(
    page.getByRole("textbox", { name: "Repository rules", exact: true }),
  ).not.toHaveValue("");
  await expect(panel).toContainText("No skills yet");
  await noAxeViolations(page);
});

test("the Plan tab creates, approves and starts an editable plan", async ({ page }) => {
  await openAgents(page);
  await page
    .getByRole("tablist", { name: "Agent surfaces" })
    .getByRole("tab", { name: "Plan" })
    .click();
  const panel = page.getByTestId("agent-plan");
  await expect(panel).toBeVisible();
  await expect(page.getByTestId("agent-plan-state")).toContainText("no plan");

  await panel.getByLabel("Plan title").fill("Fix the failing test");
  await panel.getByRole("textbox", { name: "Step 1", exact: true }).fill("Read the failing test");
  await panel.getByRole("button", { name: "Add step" }).click();
  await panel.getByRole("textbox", { name: "Step 2", exact: true }).fill("Make the smallest fix");
  await panel.getByRole("button", { name: "Create draft" }).click();
  await expect(page.getByTestId("agent-plan-state")).toContainText("draft · revision 1");
  await expect(panel.getByRole("button", { name: "Start approved plan" })).toBeDisabled();

  await panel.getByRole("button", { name: "Approve plan" }).click();
  await expect(page.getByTestId("agent-plan-state")).toContainText("approved · revision 1");
  await expect(panel.getByRole("button", { name: "Start approved plan" })).toBeEnabled();
  await panel.getByRole("button", { name: "Start approved plan" }).click();
  await expect(page.getByTestId("agent-plan-state")).toContainText("started · revision 1");
  await expect(panel).toContainText("turn-plan-1");

  const write = await lastCall(page, "agent_plan_write");
  expect(write?.args).toMatchObject({
    request: { title: "Fix the failing test" },
  });
  await noAxeViolations(page);
});

test("review shows the git snapshot, heuristic attribution and performs accept/revert", async ({
  page,
}) => {
  await openAgents(page);
  await page
    .getByRole("tablist", { name: "Agent surfaces" })
    .getByRole("tab", { name: "Review" })
    .click();
  await expect(page.getByRole("region", { name: "Agent review" })).toBeVisible();
  await expect(page.locator(".cd-agent-review-summary")).toContainText(
    "3 changed · 1 staged · +12 / -4 · main",
  );
  await expect(page.getByText(/confirmed · fs_write · sess-/)).toBeVisible();
  await expect(page.getByText("manual edit")).toBeVisible();
  await noAxeViolations(page);
  const accept = page.getByRole("button", { name: "Accept hunk" }).first();
  await accept.click();
  await expect(page.locator('[aria-label="Agent review"]').getByRole("status")).toContainText(
    "accepted src/lib.rs hunk",
  );
  const call = await lastCall(page, "agent_review_hunk_decision");
  expect(call).toBeDefined();
  expect(JSON.stringify(call)).toContain('"decision":"stage"');
  await page.getByRole("button", { name: "Revert hunk" }).first().click();
  await expect(page.locator('[aria-label="Agent review"]').getByRole("status")).toContainText(
    "reverted",
  );
  const revert = await lastCall(page, "agent_review_hunk_decision");
  expect(JSON.stringify(revert)).toContain('"decision":"discard"');
});

test("the MCP trust dialog names the file, writes the config and shows the backup", async ({
  page,
}) => {
  await openAgents(page);
  await page
    .getByRole("tablist", { name: "Agent surfaces" })
    .getByRole("tab", { name: "Changes" })
    .click();
  await expect(page.getByRole("region", { name: "Changes and agent setup" })).toBeVisible();
  // Claude Code is the writable project-scope row.
  await page
    .getByRole("list", { name: "MCP wiring" })
    .getByRole("listitem")
    .filter({ hasText: "Claude Code" })
    .getByRole("button", { name: "Wire MCP…" })
    .click();
  const dialog = page.getByRole("dialog", { name: /Wire Claude Code to codedon's MCP server/ });
  await expect(dialog).toBeVisible();
  await expect(dialog).toContainText(".mcp.json");
  await expect(dialog).toContainText("full local privileges");
  await dialog.getByRole("button", { name: "Write the config" }).click();
  await expect(
    page.getByRole("region", { name: "Config result" }).getByRole("status"),
  ).toContainText("claude: MCP wired");
  const call = await lastCall(page, "agent_config_write");
  expect(JSON.stringify(call)).toContain('"confirm":"write"');
  await expect(page.getByText(/backup C:\/work\/proj\/\.mcp\.json\.bak-/)).toBeVisible();
  await noAxeViolations(page);
});

test("history offers protocol resume and an honest refusal path, and installs a pinned adapter", async ({
  page,
}) => {
  await openAgents(page);
  await page
    .getByRole("tablist", { name: "Agent surfaces" })
    .getByRole("tab", { name: "Changes" })
    .click();
  const history = page.getByRole("list", { name: "Session history" });
  await expect(history).toContainText("claude-code");
  const resumedRow = history
    .getByRole("listitem")
    .filter({ hasText: "codex" })
    .getByRole("button", { name: "Resume" });
  await expect(resumedRow).toBeEnabled();
  await resumedRow.click();
  await expect(
    page
      .getByRole("region", { name: "Changes and agent setup" })
      .getByText(/resumed with session\/load/),
  ).toBeVisible();
  const resumeCall = await lastCall(page, "agent_session_resume");
  expect(JSON.stringify(resumeCall)).toContain('"mode":"load"');
  // Install the one adapter that is not installed: the response is a durable job, so the panel
  // shows the job phase/log and settles it by polling `job_get` (there is no synchronous result).
  await page
    .getByRole("list", { name: "ACP adapters" })
    .getByRole("listitem")
    .filter({ hasText: "Codex ACP" })
    .getByRole("button", { name: "Install" })
    .click();
  const installJob = page.getByRole("region", { name: "Install job" });
  await expect(installJob.getByRole("status")).toContainText("codex-acp install job");
  await expect(installJob.getByRole("status")).toContainText("succeeded", { timeout: 10_000 });
  await expect(installJob.getByLabel("Install job log tail")).toContainText("added 1 package");
  const installCall = await lastCall(page, "agent_adapter_install");
  expect(JSON.stringify(installCall)).toContain('"adapter":"codex-acp"');
  const jobPolls = (await recordedCalls(page)).filter((call) => call.command === "job_get");
  expect(jobPolls.length).toBeGreaterThan(0);
});

test("the receipt bridge returns a draft, never a verified receipt", async ({ page }) => {
  await openAgents(page);
  await page
    .getByRole("tablist", { name: "Agent surfaces" })
    .getByRole("tab", { name: "Changes" })
    .click();
  await page.getByRole("button", { name: "Draft from the selected session" }).click();
  const draft = page.getByRole("region", { name: "Receipt draft" });
  await expect(draft).toBeVisible();
  await expect(draft).toContainText("draft · exit");
  await expect(draft).toContainText("output SHA-256");
  await expect(draft).toContainText("not a receipt");
  const call = await lastCall(page, "agent_receipt_draft");
  expect(call).toBeDefined();
});

test("the terminal launcher lists the presets and the AGENTS strip tags a launched agent tab", async ({
  page,
}) => {
  await openAgents(page);
  await page
    .getByRole("tablist", { name: "Agent surfaces" })
    .getByRole("tab", { name: "Changes" })
    .click();
  await page.getByRole("button", { name: "Open the terminal launcher" }).click();
  const launcher = page.getByRole("dialog", { name: "New terminal" });
  await expect(launcher).toBeVisible();
  await expect(launcher.getByRole("button", { name: "Claude Code", exact: true })).toBeVisible();
  await expect(launcher.getByRole("button", { name: /Resume Claude Code/ })).toBeVisible();
  await launcher.getByRole("button", { name: "Claude Code", exact: true }).click();
  const strip = page.getByRole("region", { name: "Agent tabs" });
  await expect(strip).toBeVisible();
  await expect(strip).toContainText("Claude Code");
  await expect(strip.getByRole("button", { name: /Sessions that need you/ })).toBeVisible();
  await noAxeViolations(page);
});
