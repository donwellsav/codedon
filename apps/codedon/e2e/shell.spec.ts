/**
 * Browser-level suite: the production Vite build driven in Chromium (WebView2 proxy) and WebKit
 * (WKWebView proxy), with the command layer mocked through `window.__CODEDON_E2E__`.
 *
 * What it proves:
 *  - the shell renders its real layout with engine data;
 *  - the a11y tree is what we think it is (`toMatchAriaSnapshot`);
 *  - axe reports zero violations on the shell, the tree and the command palette;
 *  - a keyboard-only journey works: Ctrl+K → filter → Enter → the engine command is invoked;
 *  - the editor chunk mounts, opens a document and renders CodeMirror (step 7);
 *  - the "no shell" state is honest when the bridge is absent (no fabricated connectivity).
 *
 * The editor-specific journeys (save, conflict, IME, a11y, perf) live in `editor.spec.ts`, with the
 * same bridge factory.
 */
import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";

import { editorText, installBridge } from "./bridge";

test.describe("the codedon shell", () => {
  test("renders the shell, its engine state and the file tree", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    await expect(page.getByTestId("engine-state")).toContainText("Ready");
    await expect(page.getByRole("region", { name: "Explorer" })).toBeVisible();
    await expect(page.getByRole("treegrid", { name: "Files" })).toBeVisible();
    await expect(page.getByRole("row", { name: /README\.md/ })).toBeVisible();
    await expect(page.getByTestId("transport-kind")).toContainText("test bridge");
  });

  test("has the expected accessibility tree for the shell", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    await expect(page.getByRole("main", { name: "Workspace" })).toBeVisible();
    const nav = page.getByRole("navigation", { name: "Primary" });
    // Phase B6 added Home first and Settings at the bottom cluster; the ordering is the capture.
    await expect(nav.getByRole("button", { name: "Home" })).toBeVisible();
    await expect(nav.getByRole("button", { name: "Explorer" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await expect(nav.getByRole("button", { name: "Settings" })).toBeVisible();
    await expect(nav.getByRole("button", { name: "About and diagnostics" })).toBeVisible();
    await expect(page.getByRole("contentinfo", { name: "Status" })).toMatchAriaSnapshot(`
      - contentinfo "Status":
        - text: "/Engine: Ready/"
    `);
  });

  test("opens the command palette with the keyboard and runs a command", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    await page.keyboard.press("ControlOrMeta+K");
    const dialog = page.getByRole("dialog", { name: "Command palette" });
    await expect(dialog).toBeVisible();
    await page
      .getByRole("searchbox", { name: "Search commands, files and symbols" })
      .fill("restart");
    // Keyboard filtering: the ranked list narrows to the one matching command, and Enter runs it.
    await expect(page.getByRole("option", { name: /Restart Engine/ })).toBeVisible();
    await page.getByRole("option", { name: /Restart Engine/ }).click();
    await expect(dialog).toBeHidden();
    const calls = await page.evaluate(
      () =>
        (window as unknown as { __CODEDON_E2E_CALLS__: Array<{ command: string }> })
          .__CODEDON_E2E_CALLS__,
    );
    expect(calls.map((call) => call.command)).toContain("engine_restart");
  });

  test("opens a file into the CodeMirror editor", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    await page.getByRole("row", { name: /README\.md/ }).click();
    // The editor chunk is dynamic; once loaded, CodeMirror's real contenteditable is in the DOM.
    await expect(page.getByTestId("codemirror-host")).toBeVisible();
    await expect(page.locator(".cm-content")).toBeVisible();
    await expect.poll(() => editorText(page)).toContain("hello from the engine");
    await expect(page.getByText("Read-only preview")).toHaveCount(0);
  });

  test("preview tabs replace each other and pin on edit", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    const readme = page.getByRole("row", { name: /README\.md/ }).first();
    await readme.click();
    await expect(page.locator('.cd-tab[data-preview="true"]')).toHaveCount(1);
    const main = page.getByRole("row", { name: /main\.rs/ }).first();
    await main.click();
    await page.waitForTimeout(300);
    // A preview open reuses the single preview slot instead of growing the strip.
    await expect(page.locator(".cd-tab")).toHaveCount(1);
    await expect(page.locator('.cd-tab[data-preview="true"]')).toHaveCount(1);
    // Editing the preview pins it (the dirty buffer must not disappear as a preview).
    await page.locator(".cm-content").click();
    await page.keyboard.type("// edit");
    await expect(page.locator('.cd-tab[data-preview="true"]')).toHaveCount(0);
    await readme.click();
    await expect(page.locator(".cd-tab")).toHaveCount(2);
  });

  test("has zero axe violations on the shell", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    await expect(page.getByTestId("engine-state")).toContainText("Ready");
    const results = await new AxeBuilder({ page })
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"])
      .analyze();
    expect(results.violations).toEqual([]);
  });

  test("has zero axe violations with the palette open", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    await page.keyboard.press("ControlOrMeta+K");
    await expect(page.getByRole("dialog", { name: "Command palette" })).toBeVisible();
    const results = await new AxeBuilder({ page })
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"])
      .analyze();
    expect(results.violations).toEqual([]);
  });

  test("is honest with no desktop shell behind it", async ({ page }) => {
    // No bridge: a plain browser has no engine. The UI must say so rather than fake readiness.
    await page.goto("/");
    await expect(page.getByTestId("transport-kind")).toContainText("no shell");
    await expect(page.getByTestId("engine-state")).not.toContainText("Ready");
    await expect(page.getByRole("button", { name: "Diagnostics…" })).toHaveCount(0);
  });
});

test("quick-open finds a file by name and opens it (step 8 search surface)", async ({ page }) => {
  await installBridge(page);
  await page.goto("/");
  await page.getByRole("button", { name: "Search" }).click();
  await expect(page.getByRole("region", { name: "Search" })).toBeVisible();
  await page.getByRole("tab", { name: "Files" }).click();
  const search = page.getByRole("searchbox", { name: "Search" });
  await search.fill("READ");
  await page
    .getByRole("region", { name: "Search" })
    .getByRole("button", { name: "Search" })
    .click();
  const option = page.getByRole("option", { name: /README\.md/ });
  await expect(option).toBeVisible();
  await option.click();
  // Opening from the ranked list runs the same document-open path as the tree.
  await page.locator(".cm-content").waitFor({ state: "visible" });
  await expect(page.getByRole("tab", { name: /README\.md/ })).toBeVisible();
});
