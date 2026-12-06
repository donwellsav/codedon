/**
 * Shared helpers for the phase B8.3–B8.6 browser evidence (explorer, search, LSP, editor chrome).
 *
 * Every spec drives the production Vite bundle against the typed `window.__CODEDON_E2E__` bridge
 * (the same command layer the product uses), in both Playwright projects; the captures are written
 * by `b8.captures.spec.ts` from Chromium (the WebView2 proxy).
 */
import { mkdirSync } from "node:fs";
import { join } from "node:path";

import AxeBuilder from "@axe-core/playwright";
import { expect, type Page } from "@playwright/test";

import { installBridge, type BridgeOptions } from "./bridge";

/** The committed capture directory for this phase. */
export const B8_CAPTURE_DIR = join(
  import.meta.dirname,
  "..",
  "..",
  "..",
  "docs",
  "evidence",
  "b8.3-b8.6",
);

export interface RecordedCall {
  command: string;
  args?: Record<string, unknown>;
}

/** Install the bridge, load the bundle and wait for the engine to report ready. */
export async function openApp(page: Page, options: BridgeOptions = {}): Promise<void> {
  await installBridge(page, options);
  await page.goto("/");
  await expect(page.getByTestId("engine-state")).toContainText("Ready");
}

/** Open README.md from the tree and wait for CodeMirror. */
export async function openReadme(page: Page): Promise<void> {
  await page.getByRole("row", { name: /README\.md/ }).click();
  await expect(page.getByTestId("codemirror-host")).toBeVisible();
  await expect(page.locator(".cm-content")).toBeVisible();
}

/**
 * Open src/main.rs.
 *
 * Uses the Search activity's Files mode: the engine's `search_paths` candidates are the same
 * `openFile` path the Explorer uses, and the option click is the ordinary ListBox action (the b6
 * suite covers quick open; this helper also exercises B8.4's path search on the way).
 */
export async function openMain(page: Page): Promise<void> {
  await page
    .getByRole("navigation", { name: "Primary" })
    .getByRole("button", { name: "Search" })
    .click();
  await page.getByRole("tab", { name: "Files" }).click();
  await page.getByRole("searchbox", { name: "Search" }).fill("main");
  await page
    .getByRole("region", { name: "Search" })
    .getByRole("button", { name: "Search" })
    .click();
  await page
    .getByRole("option", { name: /src\/main\.rs/ })
    .first()
    .click();
  await expect(page.getByRole("tab", { name: /main\.rs/ })).toBeVisible();
  await expect(page.getByTestId("codemirror-host")).toBeVisible();
}

/** Open the Work hub and one of its internal surfaces. */
export async function openWorkTab(page: Page, tab: string): Promise<void> {
  await page
    .getByRole("navigation", { name: "Primary" })
    .getByRole("button", { name: "Work", exact: true })
    .click();
  await page
    .getByRole("tablist", { name: "Work surfaces" })
    .getByRole("tab", { name: tab, exact: true })
    .click();
}

/** Every command the bridge recorded, in order. */
export async function recorded(page: Page): Promise<RecordedCall[]> {
  return page.evaluate(
    () =>
      (window as unknown as { __CODEDON_E2E_CALLS__?: RecordedCall[] }).__CODEDON_E2E_CALLS__ ?? [],
  );
}

/** Poll until a command with a matching request shape was invoked. */
export async function expectCommand(
  page: Page,
  command: string,
  match?: (call: RecordedCall) => boolean,
): Promise<RecordedCall> {
  let found: RecordedCall | undefined;
  await expect
    .poll(
      async () => {
        const calls = await recorded(page);
        found = [...calls]
          .reverse()
          .find((call) => call.command === command && (match?.(call) ?? true));
        return found !== undefined;
      },
      { message: `waiting for ${command}` },
    )
    .toBe(true);
  return found as RecordedCall;
}

/** axe: zero wcag2a/wcag2aa violations. */
export async function expectNoAxe(page: Page): Promise<void> {
  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
  expect(results.violations).toEqual([]);
}

/** Write one committed capture. */
export async function capture(page: Page, name: string): Promise<void> {
  mkdirSync(B8_CAPTURE_DIR, { recursive: true });
  await page.screenshot({ path: join(B8_CAPTURE_DIR, `${name}.png`), fullPage: true });
}

/** The per-row Explorer action button's accessible name. */
export function explorerActionsFor(name: string): string {
  return `Actions for ${name}`;
}
