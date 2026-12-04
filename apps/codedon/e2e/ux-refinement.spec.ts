/**
 * UX-refinement evidence and gates (the 2026 chrome pass).
 *
 * Three jobs, all against the production Vite bundle in Chromium (WebView2 proxy) and WebKit
 * (WKWebView proxy):
 *
 *  1. **Captures** (`UX_CAPTURE=before|after`): the four audited surfaces — the coding shell, the
 *     Settings destination, Home and the bottom panel — at 1280x720 and 1440x900, plus empty-state
 *     variants and the full accessibility tree (`ariaSnapshot()`), written to
 *     `docs/evidence/ux/`. The capture pass is Chromium-only (the WebView2 proxy is the Windows
 *     target and the deterministic screenshot source); the assertions run in both projects.
 *  2. **Measurements**: the chrome heights, the editor's share of the viewport, target sizes and
 *     overflow/clipping facts that the refinement claims are checked by, written to
 *     `docs/evidence/ux/measurements-<pass>.json` and asserted here so a regression fails the suite.
 *  3. **Gates**: zero axe wcag2a/aa violations on each audited surface, stable aria snapshots for
 *     the shell landmarks, the resize handles' keyboard path and a keyboard-only chrome journey.
 *
 * The standards the numbers refer to are in `docs/ux-refinement.md` (VS Code modern UI 2026, Zed,
 * JetBrains New UI compact mode, Apple HIG, Microsoft Fluent).
 */
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";

import { installBridge } from "./bridge";
import { openMain, openReadme } from "./b8Helpers";

/** `before` / `after` for the evidence paths; `after` when unset. */
const PASS = process.env.UX_PASS === "before" ? "before" : "after";
/** Set to `before` or `after` to write the screenshots and aria snapshots. */
const CAPTURE = process.env.UX_CAPTURE ?? null;

const UX_DIR = join(import.meta.dirname, "..", "..", "..", "docs", "evidence", "ux");

type Surface = "shell" | "settings" | "home" | "panel";

const VIEWPORTS = [
  { width: 1280, height: 720 },
  { width: 1440, height: 900 },
] as const;

function ensureDir(path: string): void {
  mkdirSync(path, { recursive: true });
}

/** The shell as a developer sees it while coding: two tabs, the second one dirty and active. */
async function openCodingShell(page: Page): Promise<void> {
  await installBridge(page);
  await page.goto("/");
  await expect(page.getByTestId("engine-state")).toContainText("Ready");
  await openReadme(page);
  await openMain(page);
  // A dirty buffer is the ordinary state this chrome must read well in: type into the active tab.
  await page.locator(".cm-content").click();
  await page.keyboard.press("ControlOrMeta+End");
  await page.keyboard.type(" // dirty");
  await expect(page.locator(".cd-editor-title")).toContainText("●");
}

async function openSettingsSurface(page: Page): Promise<void> {
  await installBridge(page);
  await page.goto("/");
  await expect(page.getByTestId("engine-state")).toContainText("Ready");
  await page
    .getByRole("navigation", { name: "Primary" })
    .getByRole("button", { name: "Settings" })
    .click();
  await expect(page.getByRole("region", { name: "Settings" })).toBeVisible();
  await expect(page.getByRole("tab", { name: "Appearance" })).toBeVisible();
}

async function openHomeSurface(page: Page): Promise<void> {
  await installBridge(page);
  await page.goto("/");
  await expect(page.getByTestId("engine-state")).toContainText("Ready");
  await page
    .getByRole("navigation", { name: "Primary" })
    .getByRole("button", { name: "Home" })
    .click();
  await expect(page.getByRole("region", { name: "Home" })).toBeVisible();
}

async function openPanelSurface(page: Page): Promise<void> {
  await openCodingShell(page);
  await page.keyboard.press("Control+Shift+T");
  await expect(page.getByRole("region", { name: "Bottom dock" })).toBeVisible();
  await expect(page.getByRole("region", { name: "Task picker" })).toBeVisible();
}

async function openSurface(page: Page, surface: Surface): Promise<void> {
  switch (surface) {
    case "shell":
      await openCodingShell(page);
      break;
    case "settings":
      await openSettingsSurface(page);
      break;
    case "home":
      await openHomeSurface(page);
      break;
    case "panel":
      await openPanelSurface(page);
      break;
  }
}

interface Box {
  x: number;
  y: number;
  width: number;
  height: number;
  fontSize: string;
  lineHeight: string;
  padding: string;
  gap: string;
}

interface Measurement {
  surface: Surface;
  pass: string;
  browser: string;
  viewport: { width: number; height: number };
  boxes: Record<string, Box | null>;
  editorViewportShare: number;
  documentOverflowX: number;
  clippedChrome: string[];
  smallTargets: Array<{ label: string; width: number; height: number }>;
  chrome: {
    chromeRows: number;
    tabStripHeight: number | null;
    lspBarHeight: number | null;
    editorToolbarHeight: number | null;
  };
}

/** Read the layout facts the refinement is measured against. */
async function measure(page: Page, surface: Surface): Promise<Measurement> {
  const value = await page.evaluate(() => {
    const visible = (element: Element): boolean => {
      const rect = element.getBoundingClientRect();
      const style = getComputedStyle(element);
      return rect.width > 0 && rect.height > 0 && style.visibility !== "hidden";
    };
    const boxOf = (selector: string): Box | null => {
      const element = document.querySelector(selector);
      if (element === null || !visible(element)) {
        return null;
      }
      const rect = element.getBoundingClientRect();
      const style = getComputedStyle(element);
      return {
        x: Math.round(rect.x * 100) / 100,
        y: Math.round(rect.y * 100) / 100,
        width: Math.round(rect.width * 100) / 100,
        height: Math.round(rect.height * 100) / 100,
        fontSize: style.fontSize,
        lineHeight: style.lineHeight,
        padding: style.padding,
        gap: style.gap,
      };
    };
    const selectors = [
      ".cd-shell",
      ".cd-activity",
      ".cd-activity-button",
      ".cd-sidebar",
      ".cd-sidebar-header",
      ".cd-main",
      ".cd-tab-strip",
      ".cd-tab",
      ".cd-editor-toolbar",
      ".cd-lsp-bar",
      ".cd-breadcrumbs",
      ".cd-editor-host",
      ".cd-dock",
      ".cd-dock-tabbar",
      ".cd-status",
      ".cd-status-item",
      ".cd-dock-resizer",
      ".cd-sidebar-resizer",
    ] as const;
    const boxes: Record<string, Box | null> = {};
    for (const selector of selectors) {
      boxes[selector] = boxOf(selector);
    }

    const viewportWidth = window.innerWidth;
    const viewportHeight = window.innerHeight;
    // Chrome regions must sit fully inside the viewport at both audited sizes.
    const chromeSelectors = [".cd-activity", ".cd-sidebar", ".cd-tab-strip", ".cd-status"];
    const clippedChrome: string[] = [];
    for (const selector of chromeSelectors) {
      const element = document.querySelector(selector);
      if (element === null || !visible(element)) {
        continue;
      }
      const rect = element.getBoundingClientRect();
      if (
        rect.left < -0.5 ||
        rect.top < -0.5 ||
        rect.right > viewportWidth + 0.5 ||
        rect.bottom > viewportHeight + 0.5
      ) {
        clippedChrome.push(
          `${selector} @ ${Math.round(rect.left)},${Math.round(rect.top)} ${Math.round(rect.width)}x${Math.round(rect.height)}`,
        );
      }
    }

    // Interactive chrome smaller than the 24x24 WCAG 2.2 target minimum (2.5.8) is listed, not
    // failed: the audit reports the number so the refinement can shrink it.
    const smallTargets: Array<{ label: string; width: number; height: number }> = [];
    const targetSelectors = [
      ".cd-activity-button",
      ".cd-icon-button",
      ".cd-status-item",
      ".cd-tab",
      ".cd-tab-close",
      ".cd-tab-action",
      ".cd-dock-tab",
      ".cd-dock-close",
      ".cd-sidebar-resizer",
      ".cd-dock-resizer",
    ];
    for (const selector of targetSelectors) {
      for (const element of document.querySelectorAll(selector)) {
        if (!visible(element)) {
          continue;
        }
        const rect = element.getBoundingClientRect();
        if (rect.width < 24 || rect.height < 24) {
          smallTargets.push({
            label: `${selector} ${(element.textContent ?? "").trim().slice(0, 22)}`,
            width: Math.round(rect.width * 10) / 10,
            height: Math.round(rect.height * 10) / 10,
          });
        }
      }
    }

    const editorHost = document.querySelector(".cd-editor-host");
    const editorHeight = editorHost === null ? 0 : editorHost.getBoundingClientRect().height;
    const tabStrip = document.querySelector(".cd-tab-strip");
    const lspBar = document.querySelector(".cd-lsp-bar");
    const toolbar = document.querySelector(".cd-editor-toolbar");
    const dock = document.querySelector(".cd-dock");

    return {
      boxes,
      editorViewportShare:
        viewportHeight === 0 ? 0 : Math.round((editorHeight / viewportHeight) * 1000) / 1000,
      documentOverflowX: Math.max(document.documentElement.scrollWidth, document.body.scrollWidth),
      clippedChrome,
      smallTargets,
      viewport: { width: viewportWidth, height: viewportHeight },
      chrome: {
        chromeRows:
          (tabStrip === null ? 0 : 1) +
          (toolbar === null ? 0 : 1) +
          (lspBar === null ? 0 : 1) +
          (dock === null ? 0 : 1) +
          2,
        tabStripHeight:
          tabStrip === null ? null : Math.round(tabStrip.getBoundingClientRect().height),
        lspBarHeight: lspBar === null ? null : Math.round(lspBar.getBoundingClientRect().height),
        editorToolbarHeight:
          toolbar === null ? null : Math.round(toolbar.getBoundingClientRect().height),
      },
    };
  });
  return {
    surface,
    pass: PASS,
    browser: test.info().project.name,
    ...value,
  } as Measurement;
}

/** Hide the caret so the captures are deterministic without hiding focus rings. */
async function freezeForCapture(page: Page): Promise<void> {
  await page.addStyleTag({
    content: "*, *::before, *::after { caret-color: transparent !important; }",
  });
  // The active element is blurred so a blinking caret never lands in a capture. This must not wait
  // for a CodeMirror instance: Settings and Home have none.
  await page.evaluate(() => {
    if (document.activeElement instanceof HTMLElement) {
      document.activeElement.blur();
    }
  });
}

test.describe("UX evidence captures", () => {
  test("captures the four audited surfaces and their accessibility trees", async ({
    page,
    browserName,
  }) => {
    // Eight production-bundle navigations (two of them mount CodeMirror) exceed the 30 s default.
    test.setTimeout(240_000);
    test.skip(CAPTURE === null, "set UX_CAPTURE=before|after to write the evidence files");
    test.skip(browserName !== "chromium", "the capture source is the Chromium/WebView2 proxy");

    ensureDir(UX_DIR);
    ensureDir(join(UX_DIR, "aria"));

    for (const viewport of VIEWPORTS) {
      await page.setViewportSize(viewport);
      for (const surface of ["shell", "settings", "home", "panel"] as const) {
        await openSurface(page, surface);
        await freezeForCapture(page);
        const suffix = viewport.width === 1280 ? `-${viewport.width}x${viewport.height}` : "";
        await page.screenshot({
          path: join(UX_DIR, `${PASS}-${surface}${suffix}.png`),
          animations: "disabled",
        });
        if (viewport.width === 1440) {
          writeFileSync(
            join(UX_DIR, "aria", `${PASS}-${surface}.yml`),
            await page.locator("body").ariaSnapshot(),
          );
          const measurement = await measure(page, surface);
          writeFileSync(
            join(UX_DIR, "measurements", `${PASS}-${surface}.json`),
            `${JSON.stringify(measurement, null, 2)}\n`,
          );
        }
      }
    }

    // The first-run empty states are evidence too: an honest empty state is part of the chrome.
    await page.setViewportSize({ width: 1440, height: 900 });
    await installBridge(page, { emptyWorkspaces: true });
    await page.goto("/");
    await page
      .getByRole("navigation", { name: "Primary" })
      .getByRole("button", { name: "Home" })
      .click();
    await expect(page.getByRole("region", { name: "Home" })).toBeVisible();
    await page.screenshot({
      path: join(UX_DIR, `${PASS}-home-empty.png`),
      animations: "disabled",
    });
    await page.getByRole("button", { name: "Explorer" }).click();
    await expect(page.getByRole("region", { name: "Explorer" })).toBeVisible();
    await page.screenshot({
      path: join(UX_DIR, `${PASS}-sidebar-empty.png`),
      animations: "disabled",
    });
    writeFileSync(
      join(UX_DIR, "aria", `${PASS}-home-empty.yml`),
      await page.locator("body").ariaSnapshot(),
    );
  });
});

test.describe("UX measurements", () => {
  test("chrome layout stays inside the viewport at 1280x720 and 1440x900", async ({ page }) => {
    ensureDir(join(UX_DIR, "measurements"));
    const measurements: Measurement[] = [];
    for (const viewport of VIEWPORTS) {
      await page.setViewportSize(viewport);
      for (const surface of ["shell", "settings", "home", "panel"] as const) {
        await openSurface(page, surface);
        const measurement = await measure(page, surface);
        measurements.push(measurement);
        writeFileSync(
          join(UX_DIR, "measurements", `${PASS}-${surface}-${viewport.width}.json`),
          `${JSON.stringify(measurement, null, 2)}\n`,
        );
      }
    }

    for (const measurement of measurements) {
      const { width, height } = measurement.viewport;
      expect
        .soft(measurement.documentOverflowX, `${measurement.surface}@${width} overflows`)
        .toBeLessThanOrEqual(width + 1);
      expect
        .soft(measurement.clippedChrome, `${measurement.surface}@${width}x${height} clipped chrome`)
        .toEqual([]);
    }

    // The coding shell keeps the majority of the 1280x720 window for the editor buffer.
    const shell720 = measurements.find(
      (entry) => entry.surface === "shell" && entry.viewport.width === 1280,
    );
    expect(shell720).toBeDefined();
    expect(shell720?.editorViewportShare ?? 0).toBeGreaterThanOrEqual(0.45);
    // The bottom dock must leave the editor usable (and be usable itself) at the shortest size.
    const panel720 = measurements.find(
      (entry) => entry.surface === "panel" && entry.viewport.width === 1280,
    );
    expect(panel720).toBeDefined();
    expect(panel720?.boxes[".cd-dock"]?.height ?? 0).toBeGreaterThanOrEqual(180);
    expect(panel720?.editorViewportShare ?? 0).toBeGreaterThanOrEqual(0.18);
  });

  test("compact density tightens the chrome through the tokens, not per-component CSS", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1280, height: 720 });
    await openCodingShell(page);
    const chrome = await page.evaluate(() => {
      const read = (selector: string): number => {
        const element = document.querySelector(selector);
        return element === null ? 0 : Math.round(element.getBoundingClientRect().height);
      };
      const widthOf = (selector: string): number => {
        const element = document.querySelector(selector);
        return element === null ? 0 : Math.round(element.getBoundingClientRect().width);
      };
      const before = {
        activityWidth: widthOf(".cd-activity"),
        tabStrip: read(".cd-tabbar"),
        status: read(".cd-status"),
      };
      document.documentElement.dataset.density = "compact";
      const after = {
        activityWidth: widthOf(".cd-activity"),
        tabStrip: read(".cd-tabbar"),
        status: read(".cd-status"),
      };
      delete document.documentElement.dataset.density;
      return { before, after };
    });
    expect(chrome.after.activityWidth).toBeLessThan(chrome.before.activityWidth);
    expect(chrome.after.tabStrip).toBeLessThan(chrome.before.tabStrip);
    expect(chrome.after.status).toBeLessThan(chrome.before.status);
  });
});

test.describe("UX accessibility gates", () => {
  for (const surface of ["shell", "settings", "home", "panel"] as const) {
    test(`zero axe wcag2a/aa violations on the ${surface} surface`, async ({ page }) => {
      await page.setViewportSize({ width: 1280, height: 720 });
      await openSurface(page, surface);
      // The repository's own axe gate uses these tags too; wcag21a is where the 2.5.3 label rule
      // and the rest of the modern semantics live.
      const results = await new AxeBuilder({ page })
        .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"])
        .analyze();
      expect(results.violations.map((violation) => `${violation.id}: ${violation.help}`)).toEqual(
        [],
      );
    });
  }

  test("the shell keeps its landmark and chrome accessibility tree", async ({ page }) => {
    await page.setViewportSize({ width: 1280, height: 720 });
    await openCodingShell(page);
    const nav = page.getByRole("navigation", { name: "Primary" });
    await expect(nav).toMatchAriaSnapshot(`
      - navigation "Primary":
        - list:
          - listitem:
            - button "Home"
          - listitem:
            - button "Explorer"
          - listitem:
            - button "Search" [pressed]
          - listitem:
            - button "Source control"
        - list:
          - listitem:
            - button "Agents"
          - listitem:
            - button "Library"
          - listitem:
            - button "Projects"
          - listitem:
            - button "Receipts"
          - listitem:
            - button "Jobs"
        - list:
          - listitem:
            - button "Problems"
          - listitem:
            - button "Workflows"
          - listitem:
            - button "Changes"
          - listitem:
            - button "Tools"
        - list:
          - listitem:
            - button "Inspect"
          - listitem:
            - button "Help"
        - list:
          - listitem:
            - button "Debug"
          - listitem:
            - button "Settings"
          - listitem:
            - button "About and diagnostics"
    `);
    await expect(page.getByRole("tablist", { name: "Open files" })).toMatchAriaSnapshot(`
      - tablist "Open files":
        - tab "README.md"
        - tab "main.rs modified" [selected]
    `);
    await expect(page.getByRole("separator", { name: "Resize the sidebar" })).toBeVisible();
    await expect(page.getByRole("contentinfo", { name: "Status" })).toContainText("Ready");
    await expect(page.getByTestId("status-position")).toContainText("Ln ");
    await expect(page.getByTestId("status-language")).toContainText("rust");
    await expect(page.getByTestId("status-encoding")).toContainText("UTF-8");
    await expect(page.getByTestId("status-problems")).toBeEnabled();
  });

  test("a sidebar resize handle and a panel resize handle are keyboard operable", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1280, height: 720 });
    await openCodingShell(page);

    const sidebar = page.locator(".cd-sidebar");
    const sidebarWidthBefore = await sidebar.evaluate(
      (element) => element.getBoundingClientRect().width,
    );
    const sidebarHandle = page.getByRole("separator", { name: "Resize the sidebar" });
    await expect(sidebarHandle).toBeVisible();
    await sidebarHandle.focus();
    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("ArrowRight");
    await expect
      .poll(() => sidebar.evaluate((element) => element.getBoundingClientRect().width))
      .toBeGreaterThan(sidebarWidthBefore + 8);
    await page.keyboard.press("Home");
    await expect
      .poll(() => sidebar.evaluate((element) => element.getBoundingClientRect().width))
      .toBeLessThan(sidebarWidthBefore + 8);

    await page.keyboard.press("Control+Shift+T");
    const dock = page.locator(".cd-dock");
    const dockHeightBefore = await dock.evaluate(
      (element) => element.getBoundingClientRect().height,
    );
    const dockHandle = page.getByRole("separator", { name: "Resize the bottom panel" });
    await expect(dockHandle).toBeVisible();
    await dockHandle.focus();
    await page.keyboard.press("ArrowUp");
    await page.keyboard.press("ArrowUp");
    await expect
      .poll(() => dock.evaluate((element) => element.getBoundingClientRect().height))
      .toBeGreaterThan(dockHeightBefore + 8);
  });

  test("the chrome is keyboard reachable from the first Tab", async ({ page }) => {
    await page.setViewportSize({ width: 1280, height: 720 });
    // A fresh page: the sequential-focus starting point is the document, not the editor.
    await installBridge(page);
    await page.goto("/");
    await expect(page.getByTestId("engine-state")).toContainText("Ready");
    // Chromium's Tab reaches the skip link first; WebKit (the WKWebView proxy) starts at the first
    // button, which is the Home destination. Both are chrome, and both are reached without a mouse;
    // the test asserts the chrome is reachable, not a browser-specific first stop.
    const home = page
      .getByRole("navigation", { name: "Primary" })
      .getByRole("button", { name: "Home" });
    let reachedChrome = false;
    for (let presses = 0; presses < 4; presses += 1) {
      await page.keyboard.press("Tab");
      const focused = await page.evaluate(() => {
        const element = document.activeElement;
        return element instanceof HTMLElement
          ? `${element.tagName} ${element.getAttribute("aria-label") ?? element.textContent ?? ""}`
          : "";
      });
      if (
        focused.includes("Skip to editor") ||
        (await home.evaluate((el) => el === document.activeElement))
      ) {
        reachedChrome = true;
        break;
      }
    }
    expect(reachedChrome).toBe(true);
    // The command palette is reachable without the mouse and returns focus on Escape.
    await page.keyboard.press("ControlOrMeta+K");
    await expect(page.getByRole("dialog", { name: "Command palette" })).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.getByRole("dialog", { name: "Command palette" })).toBeHidden();
  });
});
