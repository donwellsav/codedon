/**
 * Gap work — the first-party editor minimap (research `remaining-alternatives.md` §2).
 *
 * Browser-level evidence in both projects (Chromium = the WebView2 proxy, WebKit = the WKWebView
 * proxy):
 *
 *  - the minimap is on by default and `aria-hidden` (decoration, no focus surface);
 *  - the Settings → Editor switch persists `editor.minimap` through `settings_set` and applies to
 *    the already-open document when the editor remounts;
 *  - the `editor.minimap.toggle` command (Ctrl/Cmd+Alt+N) toggles it again from the keyboard;
 *  - clicking and dragging the canvas moves the caret / selects a line range and scrolls the
 *    editor;
 *  - axe stays at zero violations with the minimap mounted;
 *  - the committed Chromium capture `docs/evidence/gaps-minimap/ide-minimap.png` (+ aria snapshot).
 *
 * The 50k-line budget is measured by the browser-mode suite (`minimap.browser.test.ts`) and the
 * existing 50k-line editor perf journey now runs with the minimap enabled (mount state 2026-12-03:
 * the extra plugin did not move the journaled numbers; see `docs/gaps-minimap.md` §5).
 */
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { expect, test, type Page } from "@playwright/test";

import { expectNoAxe, openApp, openReadme, recorded } from "./b8Helpers";

const CAPTURE_DIR = join(import.meta.dirname, "..", "..", "..", "docs", "evidence", "gaps-minimap");

/**
 * Lines the minimap needs to scroll (the default bridge document is one line).
 *
 * The indentation and length vary so the capture shows a real overview texture (uniform lines
 * project to a solid bar — correct, but not illustrative); every line still carries `item_<n>` so
 * the click/drag tests can read which line the caret landed on.
 */
function manyLines(count: number): string {
  const rows: string[] = [];
  for (let index = 0; index < count; index += 1) {
    const indent = "  ".repeat(index % 4);
    const tail = index % 5 === 0 ? ` // item_${index} tail` : "";
    rows.push(`${indent}fn item_${index}() -> u32 { ${index % 10} }${tail}`);
  }
  return `${rows.join("\n")}\n`;
}

/** The visible minimap canvas. */
function minimap(page: Page) {
  return page.getByTestId("editor-minimap");
}

/** The scroller's scroll position (null before CodeMirror mounts). */
async function scrollTop(page: Page): Promise<number> {
  return page.evaluate(() => document.querySelector(".cm-scroller")?.scrollTop ?? 0);
}

/** The line text under the caret's active-line decoration. */
async function activeLineText(page: Page): Promise<string> {
  return (await page.locator(".cm-activeLine").first().textContent()) ?? "";
}

async function openSettingsEditor(page: Page): Promise<void> {
  await page
    .getByRole("navigation", { name: "Primary" })
    .getByRole("button", { name: "Settings" })
    .click();
  await expect(page.getByRole("region", { name: "Settings" })).toBeVisible({ timeout: 15_000 });
  await page
    .getByRole("tablist", { name: "Settings sections" })
    .getByRole("tab", { name: "Editor" })
    .click();
}

test.describe("the editor minimap", () => {
  test("is on by default, toggles from Settings and applies to the open editor", async ({
    page,
  }) => {
    await openApp(page, { content: manyLines(600) });
    await openReadme(page);
    const canvas = minimap(page);
    await expect(canvas).toBeVisible();
    // Decoration, not a focusable control: hidden from the accessibility tree.
    await expect(canvas).toHaveAttribute("aria-hidden", "true");
    await expect(canvas).toHaveAttribute("role", "presentation");
    await expect(canvas).toHaveAttribute("data-lines", "601");

    await openSettingsEditor(page);
    const toggle = page.getByRole("switch", { name: /Minimap/ });
    await expect(toggle).toBeVisible();
    await expect(toggle).toBeChecked();
    // The RAC label owns the hit target; the keyboard path is Space on the focused switch (the
    // same path the LSP-enable spec uses).
    await toggle.focus();
    await page.keyboard.press("Space");
    await expect
      .poll(async () => {
        const calls = await recorded(page);
        return calls.some(
          (call) =>
            call.command === "settings_set" &&
            (call.args as { request?: { id?: string; value?: unknown } } | undefined)?.request
              ?.id === "editor.minimap" &&
            (call.args as { request?: { value?: unknown } } | undefined)?.request?.value === false,
        );
      })
      .toBe(true);

    // Back to the document: the same live view is re-attached and the setting applied in place.
    await page
      .getByRole("navigation", { name: "Primary" })
      .getByRole("button", { name: "Explorer" })
      .click();
    await expect(canvas).toBeHidden();

    // The command path turns it back on without going through Settings (the palette row is the
    // webview-visible half of the command; the native View-menu entry and its `Mod+Alt+N` chord are
    // asserted by the Rust menu/keymap tests and the contract artifacts).
    await page.locator(".cm-content").click();
    await page.keyboard.press("Control+Shift+P");
    const palette = page.getByRole("dialog", { name: "Command palette" });
    await expect(palette).toBeVisible();
    await page
      .getByRole("searchbox", { name: "Search commands, files and symbols" })
      .fill("minimap");
    await page.getByRole("option", { name: /Toggle Minimap/ }).click();
    await expect(canvas).toBeVisible();
    await expect
      .poll(async () => {
        const calls = await recorded(page);
        return calls.some(
          (call) =>
            call.command === "settings_set" &&
            (call.args as { request?: { id?: string; value?: unknown } } | undefined)?.request
              ?.id === "editor.minimap" &&
            (call.args as { request?: { value?: unknown } } | undefined)?.request?.value === true,
        );
      })
      .toBe(true);
  });

  test("clicking a line moves the caret there and scrolls the editor", async ({ page }) => {
    await openApp(page, { content: manyLines(600) });
    await openReadme(page);
    await expect(minimap(page)).toBeVisible();
    await expect.poll(() => scrollTop(page)).toBe(0);
    const box = await minimap(page).boundingBox();
    expect(box).not.toBeNull();
    const clickY = box!.y + box!.height * 0.75;
    await page.mouse.click(box!.x + box!.width / 2, clickY);
    await expect.poll(() => scrollTop(page)).toBeGreaterThan(0);
    const line = await activeLineText(page);
    const index = Number(/item_(\d+)/.exec(line)?.[1] ?? -1);
    expect(index).toBeGreaterThan(350);
  });

  test("dragging selects a line range in the minimap", async ({ page }) => {
    await openApp(page, { content: manyLines(600) });
    await openReadme(page);
    await expect(minimap(page)).toBeVisible();
    const box = await minimap(page).boundingBox();
    expect(box).not.toBeNull();
    const x = box!.x + box!.width / 2;
    await page.mouse.move(x, box!.y + box!.height * 0.1);
    await page.mouse.down();
    await page.mouse.move(x, box!.y + box!.height * 0.5, { steps: 5 });
    await page.mouse.move(x, box!.y + box!.height * 0.85, { steps: 5 });
    await page.mouse.up();
    await expect.poll(() => scrollTop(page)).toBeGreaterThan(0);
    // drawSelection paints the non-empty range it just received.
    await expect(page.locator(".cm-selectionBackground").first()).toBeVisible();
    expect(await activeLineText(page)).toContain("fn item_");
  });

  test("leaves the axe gate at zero violations", async ({ page }) => {
    await openApp(page, { content: manyLines(300) });
    await openReadme(page);
    await expect(minimap(page)).toBeVisible();
    await expectNoAxe(page);
  });

  test("captures ide-minimap", async ({ page }, testInfo) => {
    test.skip(testInfo.project.name !== "chromium", "the committed captures are the Chromium set");
    await openApp(page, { content: manyLines(600) });
    await openReadme(page);
    await expect(minimap(page)).toBeVisible();
    await expect(minimap(page)).toHaveAttribute("data-draws", /\d+/);
    mkdirSync(CAPTURE_DIR, { recursive: true });
    await page.screenshot({ path: join(CAPTURE_DIR, "ide-minimap.png"), fullPage: true });
    const aria = await page.locator("body").ariaSnapshot();
    writeFileSync(join(CAPTURE_DIR, "ide-minimap.aria.txt"), `${aria}\n`, "utf8");
  });
});
