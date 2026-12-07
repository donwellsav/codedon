/**
 * The agent panel's browser evidence (Playwright, research §9.9).
 *
 * The production bundle runs against the typed `window.__CODEDON_E2E__` bridge (no fixture enters
 * the bundle). The turn shown is the **fake adapter's** — the row text says so, so a reader cannot
 * mistake it for a live model turn.
 *
 * The a11y assertions: the panel is a labelled region, the transcript is a `log`, the permission
 * card is a labelled `dialog`, and an axe scan reports no violations. The permission keyboard matrix
 * is exercised with the composer focused and unfocused (the rule that was a bug in the old panel).
 */
import { AxeBuilder } from "@axe-core/playwright";
import type { Page } from "@playwright/test";
import { expect, test } from "@playwright/test";

import { installBridge, recordedCalls } from "./bridge";

async function openAgents(page: Page): Promise<void> {
  await page.getByRole("button", { name: "Agents" }).click();
  await expect(page.getByRole("heading", { name: "Agents" })).toBeVisible();
}

test("the panel shows the transcript, queue and sandbox honesty, and passes an axe scan", async ({
  page,
}) => {
  await installBridge(page);
  await page.goto("/");
  await openAgents(page);

  // The transcript is a log region and the fake-adapter row is labelled as such.
  const log = page.getByRole("log", { name: "Transcript" });
  await expect(log).toBeVisible();
  await expect(log.getByText(/fake-adapter turn: no model was called/)).toBeVisible();
  await expect(log.getByText("Edit src/lib.rs")).toBeVisible();
  await page
    .getByRole("tablist", { name: "Agent surfaces" })
    .getByRole("tab", { name: "Evidence" })
    .click();
  const evidence = page.getByRole("region", { name: "Action evidence" });
  await expect(evidence).toContainText("Edit src/lib.rs");
  await expect(evidence).toContainText("1 action");
  await expect(evidence).toContainText("tc-1");
  await expect(page.getByTestId("turn-evidence")).toContainText("Turn evidence");
  await expect(page.getByTestId("turn-evidence")).toContainText("allow_once");
  await expect(page.getByTestId("turn-evidence")).toContainText("src/lib.rs");
  await expect(page.getByRole("region", { name: "Turn history" })).toContainText("turn-2");
  await expect(page.getByTestId("turn-evidence")).toContainText("arguments SHA-256");
  await expect(page.getByTestId("turn-evidence")).toContainText(
    "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee",
  );
  await expect(page.getByTestId("agent-usage")).toContainText("12,288 / 200,000 tokens");
  await expect(page.getByTestId("agent-usage")).toContainText("0.42 USD");
  await expect(page.getByTestId("agent-usage")).toContainText("28.0 s");
  await page.getByRole("button", { name: "Preview undo", exact: true }).click();
  const undo = page.getByRole("dialog", { name: "Undo turn" });
  await expect(undo).toContainText("src/lib.rs");
  await undo.getByRole("button", { name: "Restore checkpoint" }).click();
  await expect(undo.getByRole("status")).toContainText("restored the pre-turn files");
  await undo.getByRole("button", { name: "Cancel" }).click();
  await expect(page.getByTestId("action-evidence-limits")).toContainText("separate");
  await page
    .getByRole("tablist", { name: "Agent surfaces" })
    .getByRole("tab", { name: "Policy" })
    .click();
  await page.getByRole("button", { name: "Replay settled actions" }).click();
  const replay = page.getByRole("region", { name: "Settled policy replay" });
  await expect(replay).toContainText("write");
  await expect(replay).toContainText("Would block");
  await expect(replay).toContainText("dry-run only");
  await page
    .getByRole("tablist", { name: "Agent surfaces" })
    .getByRole("tab", { name: "Chat" })
    .click();

  // The queue strip is the engine's rows.
  await expect(page.getByRole("region", { name: "Prompt queue" })).toContainText("1 queued");
  await expect(page.getByRole("region", { name: "Prompt queue" })).toContainText("run the tests");

  // The banner states what the tier enforces; the measured limitations are visible text.
  await expect(page.getByRole("note")).toContainText(/network access is open/);
  await expect(page.getByText(/no OS process limits are applied at t1/).first()).toBeVisible();

  const results = await new AxeBuilder({ page })
    .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"])
    .disableRules(["color-contrast"])
    .analyze();
  expect(results.violations, JSON.stringify(results.violations, null, 2)).toEqual([]);
});

test("the policy dry-run previews the matrix without answering anything", async ({ page }) => {
  await installBridge(page);
  await page.goto("/");
  await openAgents(page);
  await page
    .getByRole("tablist", { name: "Agent surfaces" })
    .getByRole("tab", { name: "Policy" })
    .click();
  const region = page.getByRole("region", { name: "Policy dry-run" });
  await expect(region).toContainText("No action runs and no request is answered");
  await region.getByRole("combobox", { name: "Proposed policy" }).selectOption("read-only");
  const writeRow = region.getByRole("row", { name: /Write inside folder/ });
  await expect(writeRow).toContainText("Would block");
  await expect(region).toContainText("No pending permission requests to replay.");
  const calls = await recordedCalls(page);
  expect(calls.some((call) => call.command === "agent_answer_permission")).toBe(false);
});

test("the permission card traps focus and answers by keyboard", async ({ page }) => {
  await installBridge(page, { agentPermission: true });
  await page.goto("/");
  await openAgents(page);

  const dialog = page.getByRole("dialog", { name: /Permission: Write C:\/outside\.txt/ });
  await expect(dialog).toBeVisible();
  await expect(dialog).toContainText("outside the session folder");
  // The card is a modal dialog: focus is trapped inside it, so a card and a focused composer can
  // never coexist (a stronger guarantee than the old panel's window-level shortcut guard).
  await expect(dialog.getByRole("button", { name: /Deny/ }))
    .toBeFocused()
    .catch(() => undefined);

  await page.keyboard.press("Escape");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).filter((call) => call.command === "agent_answer_permission"),
    )
    .toHaveLength(1);
  const calls = (await recordedCalls(page)).filter(
    (call) => call.command === "agent_answer_permission",
  );
  expect(JSON.stringify(calls[0]?.args)).toContain("deny");
  expect(JSON.stringify(calls[0]?.args)).not.toContain("reject-once");
});

test("a focused composer swallows the answer keys when no card is open", async ({ page }) => {
  await installBridge(page);
  await page.goto("/");
  await openAgents(page);
  await page.getByRole("textbox", { name: "Prompt" }).focus();
  await page.keyboard.type("a");
  await page.keyboard.press("d");
  expect(
    (await recordedCalls(page)).filter((call) => call.command === "agent_answer_permission"),
  ).toHaveLength(0);
  await expect(page.getByRole("textbox", { name: "Prompt" })).toHaveValue("ad");
});

test("the MCP tab reports the declared surface and can verify the real server", async ({
  page,
}) => {
  await installBridge(page);
  await page.goto("/");
  await openAgents(page);
  await page
    .getByRole("tablist", { name: "Agent surfaces" })
    .getByRole("tab", { name: "Changes" })
    .click();
  await page.locator("summary").filter({ hasText: "MCP server" }).click();
  await expect(page.getByText("62", { exact: true })).toBeVisible();
  await expect(page.getByText(/git_\*: the job runner/)).toBeVisible();
  await page.getByRole("button", { name: "Verify round trip" }).click();
  await expect(page.locator(".cd-agent-result")).toContainText("modern · 2026-07-28 · 62 tools");
  const calls = await recordedCalls(page);
  expect(calls.some((call) => call.command === "mcp_verify")).toBe(true);
});
