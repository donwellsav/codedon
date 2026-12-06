/**
 * Phase B8.10 — the 35-surface parity evidence suite.
 *
 * One test per **old** capture (`scraplibrary/docs/img/ide-*.png`, the no-cut list), each of which
 * both asserts the rebuilt surface (roles, labels, the engine call it makes) and writes the
 * committed artefact the parity harness checks:
 *
 *   docs/evidence/parity/ide-<name>.png        the Chromium (WebView2 proxy) capture
 *   docs/evidence/parity/ide-<name>.aria.txt   the accessibility tree snapshot of the same moment
 *
 * It drives the **production Vite bundle** through the typed `window.__CODEDON_E2E__` bridge, exactly
 * like the per-phase capture suites. It does not replace those suites: the behavioural assertions
 * (and their WebKit runs) live in `b6.spec.ts`, `b8.*.spec.ts`, `terminal.spec.ts`, `agent.spec.ts`,
 * `scm.spec.ts`, `debug.spec.ts`, `b5.spec.ts`, `library.spec.ts` and `receipts.spec.ts`; this file
 * is the one place the 35-name mapping is exercised end to end so `tools/parity.ps1` can be run
 * against it.
 *
 * One surface is native-only: `ide-menu`. The OS menu is a Tauri native menu outside the webview, so
 * the committed capture is the in-app **menu model** — the Keys table whose labels/chords are the
 * same table `apps/codedon/src-tauri/src/menu.rs` builds the native menu from. The Rust menu tests
 * assert the native half; the reason is repeated in `docs/parity/REPORT.md`.
 */
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";

import { openApp, openMain, openReadme } from "./b8Helpers";
import { installBridge } from "./bridge";
import { installScmBridge } from "./scmBridge";

/** The committed parity capture directory (relative to the repo root). */
const CAPTURE_DIR = join(import.meta.dirname, "..", "..", "..", "docs", "evidence", "parity");

const TERM_A = "term-01ARZ3NDEKTSV4RRFFQ69G5FAV";
const TERM_B = "term-01ARZ3NDEKTSV4RRFFQ69G5FAW";

/** The terminal layouts are the same persisted records the product restores. */
function layoutJson(
  tabs: Array<{
    tabId: string;
    sessionId: string;
    label: string;
    kind: "shell" | "agent" | "app";
  }>,
): string {
  return JSON.stringify({
    version: 1,
    tabs: tabs.map((tab) => ({ ...tab, cwd: "C:/work/proj", tail: "" })),
    activeTabId: tabs[0]?.tabId,
    updatedAt: "2026-12-03T10:00:00.000Z",
  });
}

test.beforeEach(({ page }, testInfo) => {
  void page;
  test.skip(testInfo.project.name !== "chromium", "the committed captures are the Chromium set");
});

// ── helpers ────────────────────────────────────────────────────────────────────────────────────

/** Write the capture and the aria snapshot the parity harness pairs with it. */
async function capture(page: Page, name: string): Promise<void> {
  mkdirSync(CAPTURE_DIR, { recursive: true });
  await page.screenshot({ path: join(CAPTURE_DIR, `${name}.png`), fullPage: true });
  const aria = await page.locator("body").ariaSnapshot();
  writeFileSync(join(CAPTURE_DIR, `${name}.aria.txt`), `${aria}\n`, "utf8");
}

/** Settings opens from the activity bar's Settings button. */
async function openSettings(page: Page): Promise<void> {
  await page.getByRole("button", { name: "Settings" }).click();
  await expect(page.getByRole("region", { name: "Settings" })).toBeVisible({ timeout: 15_000 });
}

/** Switch the settings rail to one section. */
async function openSettingsSection(page: Page, name: string): Promise<void> {
  await page.getByRole("tablist", { name: "Settings sections" }).getByRole("tab", { name }).click();
}

/** The terminal panel opens from `Ctrl+Shift+J` into the shared bottom dock. */
async function openTerminalDock(page: Page): Promise<void> {
  await page.getByRole("navigation", { name: "Primary" }).waitFor();
  await page.keyboard.press("Control+Shift+J");
  const region = page.getByRole("region", { name: "Terminal" }).first();
  if (!(await region.isVisible().catch(() => false))) {
    await page.keyboard.press("Control+Shift+J");
  }
  await region.waitFor({ state: "visible" });
}

const WORK_TABS = new Set(["Library", "Projects", "Receipts", "Jobs", "Workflows", "Changes"]);

/** The activity-bar destination; Work-hub surfaces are one button plus an internal tab. */
async function openActivity(page: Page, name: string): Promise<void> {
  const nav = page.getByRole("navigation", { name: "Primary" });
  if (WORK_TABS.has(name)) {
    await nav.getByRole("button", { name: "Work", exact: true }).click();
    await page
      .getByRole("tablist", { name: "Work surfaces" })
      .getByRole("tab", { name, exact: true })
      .click();
    return;
  }
  await nav.getByRole("button", { name, exact: true }).click();
}

/** The B5 Tools activity's Tasks tab runs a durable task and shows its bounded log tail. */
async function runTaskForOutput(page: Page): Promise<void> {
  await openActivity(page, "Tools");
  await expect(page.getByRole("region", { name: "Tasks" }).first()).toBeVisible({
    timeout: 15_000,
  });
  await page.getByRole("button", { name: /Test cargo:test/ }).click();
  await page.getByRole("button", { name: "Run task" }).click();
  await expect(page.getByLabel("Task log")).toContainText("[stderr] error[E0308]");
}

// ── the 35 captures ───────────────────────────────────────────────────────────────────────────

test("ide-home — recent workspaces, the start checklist, the receipts strip and the library cards", async ({
  page,
}) => {
  await openApp(page);
  await openActivity(page, "Home");
  const home = page.getByRole("region", { name: "Home" });
  await expect(home).toBeVisible();
  await expect(home.getByTestId("onboarding")).toBeVisible();
  await expect(home.getByText("Recent workspaces")).toBeVisible();
  // Phase B8.11: the old capture's receipts strip and "start from the library" footer.
  await expect(home.getByTestId("home-receipt-row")).toHaveCount(3);
  await expect(home.getByTestId("home-starter-card")).toHaveCount(2);
  await expect(home.getByRole("button", { name: "Clone repository…" })).toBeVisible();
  await expect(home.getByRole("button", { name: "Open the library" })).toBeVisible();
  await capture(page, "ide-home");
});

test("ide-projects — the Projects rail and a project's Status/Artifacts/Test", async ({ page }) => {
  await openApp(page, { projectTest: true });
  await openActivity(page, "Projects");
  const region = page.getByRole("region", { name: "Projects" });
  await region.getByRole("button", { name: /b8-app/ }).click();
  await expect(region.getByRole("region", { name: "Project detail" })).toContainText("bundle.zip");
  await expect(region.getByRole("region", { name: "Project detail" })).toContainText("Passed");
  await capture(page, "ide-projects");
});

test("ide-explorer — the Explorer with the file context menu open", async ({ page }) => {
  await openApp(page);
  await expect(page.getByRole("region", { name: "Explorer" })).toBeVisible();
  await expect(page.getByRole("row", { name: /README\.md/ })).toBeVisible();
  await page.getByRole("button", { name: "Actions for README.md" }).click();
  await expect(page.getByRole("menu", { name: "Actions for README.md" })).toBeVisible();
  await capture(page, "ide-explorer");
});

test("ide-library — facets, result count and the row columns", async ({ page }) => {
  await openApp(page);
  await openActivity(page, "Library");
  await expect(page.getByTestId("library-status")).toContainText("322 entries");
  await expect(page.getByTestId("library-count")).toContainText("1–2 of 322");
  await expect(page.getByRole("table", { name: "Library entries" })).toContainText("craft-aaf");
  await capture(page, "ide-library");
});

test("ide-record — identity, the action bar, provenance and the inspector tabs", async ({
  page,
}) => {
  await openApp(page);
  await openActivity(page, "Library");
  await page.getByRole("button", { name: "Open AAF and OMF interchange" }).click();
  const record = page.getByRole("region", { name: "Record", exact: true });
  await expect(record).toContainText("Payload manifest SHA-256");
  await expect(record.getByRole("button", { name: /Use in project/ })).toBeEnabled();
  await capture(page, "ide-record");
});

test("ide-search — exclude/regex/context results and the replace preview", async ({ page }) => {
  await openApp(page);
  await openActivity(page, "Search");
  await page.getByRole("searchbox", { name: "Search file contents" }).fill("hel+o");
  await page.locator(".cd-search-filters > summary").click();
  await page.getByRole("textbox", { name: "Include glob" }).fill("src/**/*.rs");
  await page.getByRole("textbox", { name: "Exclude glob" }).fill("target/**");
  await page.getByText("Regular expression", { exact: true }).click();
  await expect(page.getByRole("checkbox", { name: "Regular expression" })).toBeChecked();
  await page.getByRole("spinbutton", { name: "Context lines" }).fill("2");
  await page
    .getByRole("region", { name: "Search" })
    .getByRole("button", { name: "Search" })
    .click();
  await expect(page.getByTestId("search-summary")).toContainText("2 file(s)");
  await expect(page.getByTestId("search-result-count")).toContainText("3 matches in 2 files");
  await page.getByRole("button", { name: "Replace in files…" }).click();
  await page.getByRole("textbox", { name: "Find" }).fill("hello");
  await page.getByRole("textbox", { name: "Replace with" }).fill("hi");
  await page.getByRole("button", { name: "Preview", exact: true }).click();
  await expect(page.getByTestId("replace-summary")).toContainText("would change");
  await capture(page, "ide-search");
});

test("ide-quickopen — the quick-open palette lists ranked files", async ({ page }) => {
  await openApp(page);
  await page.keyboard.press("Control+P");
  const dialog = page.getByRole("dialog", { name: "Quick open" });
  await expect(dialog).toBeVisible();
  await dialog.getByRole("searchbox").fill("read");
  await expect(dialog.getByRole("option", { name: /README\.md/ })).toBeVisible();
  await capture(page, "ide-quickopen");
});

test("ide-scm — the Source control rail, its groups, the diff and the Info/Outline inspector", async ({
  page,
}) => {
  await installBridge(page);
  await installScmBridge(page);
  await page.goto("/");
  await page.getByRole("button", { name: "Source control" }).click();
  await expect(page.getByTestId("scm-branch")).toContainText("main");
  await expect(page.getByTestId("scm-counts")).toContainText("1 staged");
  await page.getByRole("textbox", { name: "Commit message" }).fill("update the parser");
  await expect(page.getByRole("button", { name: "Commit" })).toBeEnabled();
  // The gap phase's inspector: the old capture's right pane, now Info/Outline over the selected file.
  await page.getByRole("button", { name: "modified: README.md" }).click();
  await expect(page.getByTestId("scm-info-path")).toHaveText("README.md");
  await capture(page, "ide-scm");
});

test("ide-debug — the Debug dock with a paused session", async ({ page }) => {
  // The dock's panes are a scroll region inside a fixed-height bottom dock; a taller viewport lets
  // the source pane (header, actions, inline values, line) be captured in the same frame.
  await page.setViewportSize({ width: 1280, height: 1400 });
  await openApp(page);
  const button = page.getByRole("button", { name: "Debug" }).first();
  await button.click();
  const tab = page.getByRole("tab", { name: "Debug" }).first();
  await tab.focus();
  await page.keyboard.press("Enter");
  const dock = page.getByRole("region", { name: "Debug" }).first();
  await expect(dock).toBeVisible({ timeout: 10_000 });
  await dock.getByRole("button", { name: "Start", exact: true }).click();
  await expect(dock.getByRole("status").first()).toContainText("Paused");
  await expect(page.getByRole("list", { name: "Stack frames" })).toBeVisible();
  // B4b depth is part of this capture now: the exception-filter controls, a verified function
  // breakpoint row and the variable edit affordance (the dock's pane scrolls to show them).
  await dock.getByRole("checkbox", { name: "Uncaught Exceptions" }).check();
  await dock.getByRole("textbox", { name: "Function name" }).fill("main");
  await dock.getByRole("textbox", { name: "Function breakpoint condition" }).fill("x > 1");
  await dock.getByRole("button", { name: "Add function breakpoint" }).click();
  const functionTable = page.getByRole("table", { name: "Function breakpoints" });
  await expect(functionTable).toContainText("main");
  await functionTable.scrollIntoViewIfNeeded();
  // B4c depth: the source pane renders the selected frame with the stopped line highlighted, and
  // the attach tab shows the bounded process browser (with the adapter-specific pid key note).
  const source = dock.getByRole("region", { name: "Source" });
  await expect(source).toContainText("debug source line 3");
  // gaps-dap-source: the pane's selected-line editing (a breakpoint set with F9), the adapter's
  // inline values beside the stopped line and the run-to-cursor action are in this capture.
  await expect(source).toContainText("items = [1, 2, 3]");
  const code = dock.locator(".cd-dap-source");
  await code.focus();
  await page.keyboard.press("F9");
  await expect(
    source.getByRole("button", { name: /^Remove breakpoint at line 3 \(Verified\)$/ }),
  ).toBeVisible();
  await expect(source.getByRole("button", { name: "Run to cursor at line 3" })).toBeVisible();
  await dock
    .getByRole("tablist", { name: "Session mode" })
    .getByRole("tab", { name: "Attach" })
    .click();
  await expect(dock.getByRole("table", { name: "Attachable processes" })).toContainText(
    "codedon-fake-dap.exe",
  );
  await dock.getByRole("radio", { name: "Select process codedon-fake-dap.exe (pid 9001)" }).check();
  // The pane is above the scrollable dock grid: bring it back for the committed capture.
  await dock.locator(".cd-dap-grid").evaluate((element) => {
    element.scrollTop = 0;
  });
  await dock.locator(".cd-dap-source-pane").evaluate((element) => {
    element.scrollTop = 0;
  });
  await dock.locator(".cd-dap-source").evaluate((element) => {
    // One line of scroll brings the stopped line (3) with its marker and inline values into frame.
    element.scrollTop = 17;
  });
  await capture(page, "ide-debug");
});

test("ide-agents — the agent panel with Chat / Review / Changes", async ({ page }) => {
  await openApp(page);
  await openActivity(page, "Agents");
  await expect(page.getByRole("region", { name: "Agents" })).toBeVisible();
  await page
    .getByRole("tablist", { name: "Agent surfaces" })
    .getByRole("tab", { name: "Review" })
    .click();
  await expect(page.getByRole("region", { name: "Agent review" })).toBeVisible();
  await capture(page, "ide-agents");
});

test("ide-agent-queue — the prompt queue strip beside the transcript", async ({ page }) => {
  await openApp(page);
  await openActivity(page, "Agents");
  const queue = page.getByRole("region", { name: "Prompt queue" });
  await expect(queue).toContainText("1 queued");
  await expect(queue).toContainText("run the tests");
  await expect(page.getByRole("log", { name: "Transcript" })).toBeVisible();
  await capture(page, "ide-agent-queue");
});

test("ide-panel-output — the bottom dock's Output tab with a job's log tail", async ({ page }) => {
  await openApp(page);
  await runTaskForOutput(page);
  await page.keyboard.press("Control+Shift+T");
  const dock = page.getByRole("region", { name: "Bottom dock" });
  await expect(dock).toBeVisible();
  await dock
    .getByRole("tablist", { name: "Bottom dock panels" })
    .getByRole("tab", { name: "Output" })
    .click();
  await expect(page.getByLabel("Output log")).toContainText("[stderr] error[E0308]");
  await capture(page, "ide-panel-output");
});

test("ide-panel-problems — LSP rows merged into the Problems panel", async ({ page }) => {
  await openApp(page, {
    b8: {
      diagnostics: [
        {
          path: "README.md",
          documentVersion: 1,
          diagnostics: [
            {
              line: 0,
              character: 0,
              endLine: 0,
              endCharacter: 5,
              severity: 1,
              source: "rust-analyzer",
              code: "E0308",
              message: "mismatched types",
            },
            {
              line: 1,
              character: 2,
              endLine: 1,
              endCharacter: 8,
              severity: 2,
              source: "rust-analyzer",
              code: "unused_variables",
              message: "unused variable: `engine`",
            },
          ],
        },
      ],
    },
  });
  await openReadme(page);
  await openActivity(page, "Problems");
  await expect(page.getByTestId("problems-counts")).toContainText("2 LSP");
  await capture(page, "ide-panel-problems");
});

test("ide-panel-terminal — the bottom dock's Terminal panel with a live shell", async ({
  page,
}) => {
  await openApp(page, { terminal: { output: "pwsh: ready\r\nC:/work/proj> " } });
  await openTerminalDock(page);
  await expect(page.getByRole("group", { name: "Terminal tabs" })).toBeVisible();
  await expect(page.getByRole("log", { name: "Terminal output log" }).first()).toContainText(
    "pwsh: ready",
  );
  await capture(page, "ide-panel-terminal");
});

test("ide-menu — the native-menu model: the Keys table the shell menu is built from", async ({
  page,
}) => {
  await openApp(page);
  await openSettings(page);
  await openSettingsSection(page, "Keys");
  const table = page.locator(".cd-keymap-table");
  await expect(table).toBeVisible();
  // The native menu's labels/chords are resolved from this same command table (`menu.rs`).
  await expect(
    table.getByRole("rowheader", { name: "Command Palette", exact: true }),
  ).toBeVisible();
  await expect(table).toContainText("Ctrl+Shift+P");
  await expect(
    table.getByRole("rowheader", { name: "Open Workspace…", exact: true }),
  ).toBeVisible();
  await capture(page, "ide-menu");
});

test("ide-palette — the command palette with live chords", async ({ page }) => {
  await openApp(page);
  await page.keyboard.press("Control+Shift+P");
  const dialog = page.getByRole("dialog", { name: "Command palette" });
  await expect(dialog).toBeVisible();
  await dialog
    .getByRole("searchbox", { name: "Search commands, files and symbols" })
    .fill("restart");
  await expect(page.getByRole("option", { name: /Restart Engine/ })).toBeVisible();
  await capture(page, "ide-palette");
});

test("ide-tab-menu — the editor tab context menu", async ({ page }) => {
  await openApp(page);
  await openReadme(page);
  await openMain(page);
  await page.getByRole("tab", { name: /README\.md/ }).click({ button: "right" });
  await expect(page.getByRole("menu", { name: "Tab actions" })).toBeVisible();
  await capture(page, "ide-tab-menu");
});

test("ide-split — two editor panes, each with its own tab strip", async ({ page }) => {
  await openApp(page);
  await openReadme(page);
  await openMain(page);
  await page.getByRole("tab", { name: /main\.rs/ }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Split right" }).click();
  await expect(page.locator(".cd-editor-workspace")).toHaveAttribute("data-split", "right");
  await capture(page, "ide-split");
});

test("ide-settings — the Settings surface", async ({ page }) => {
  await openApp(page);
  await openSettings(page);
  await expect(
    page.getByRole("region", { name: "Settings" }).getByText("Theme").first(),
  ).toBeVisible();
  await capture(page, "ide-settings");
});

test("ide-settings-search — the catalog search and the jump to the matching section", async ({
  page,
}) => {
  await openApp(page);
  await openSettings(page);
  await page.getByRole("searchbox", { name: "Search settings" }).fill("keymap");
  await expect(page.getByText(/matching row/)).toBeVisible();
  await capture(page, "ide-settings-search");
});

test("ide-settings-about — the About facts and the bundled licences", async ({ page }) => {
  await openApp(page);
  await openSettings(page);
  await openSettingsSection(page, "About");
  await expect(page.getByTestId("about-updates")).toContainText("no update channel");
  await page.getByRole("button", { name: "Third-party licences" }).click();
  await expect(page.getByRole("dialog", { name: "Third-party licences" })).toBeVisible();
  await capture(page, "ide-settings-about");
});

test("ide-highlights — the editor's token colours and the outline", async ({ page }) => {
  await openApp(page, { content: 'fn main() { let value = "hello"; }\n' });
  await openMain(page);
  await page.getByRole("button", { name: "More actions" }).click();
    await page.getByRole("menuitem", { name: "Outline", exact: true }).click();
  await expect(page.getByRole("list", { name: "Outline" })).toBeVisible();
  await capture(page, "ide-highlights");
});

test("ide-bulk-rename — the dialog with counts, blocked rows and a disabled Apply", async ({
  page,
}) => {
  await openApp(page);
  await page.getByRole("button", { name: "Bulk rename" }).click();
  const dialog = page.getByRole("dialog", { name: "Bulk rename" });
  await expect(dialog).toBeVisible();
  await dialog.getByRole("textbox", { name: "Find" }).fill("README");
  await dialog.getByRole("textbox", { name: "Replace with" }).fill("bad?");
  await expect(page.getByTestId("bulk-rename-counts")).toContainText("0 of 2 can be renamed");
  await capture(page, "ide-bulk-rename");
});

test("ide-tools — the Tools activity's integration cards", async ({ page }) => {
  await openApp(page);
  await openActivity(page, "Tools");
  await expect(page.getByRole("region", { name: "Tasks" }).first()).toBeVisible({
    timeout: 15_000,
  });
  await page.getByRole("tab", { name: "Tools" }).click();
  const cards = page.getByRole("list", { name: "Tool cards" });
  await expect(cards.locator(":scope > li")).toHaveCount(4);
  await expect(page.getByRole("region", { name: "Tools" }).first()).toContainText(
    "Needs install (missing)",
  );
  await capture(page, "ide-tools");
});

test("ide-receipts — the filter counts and the receipt rows", async ({ page }) => {
  await openApp(page);
  await openActivity(page, "Receipts");
  const filters = page.getByRole("radiogroup", { name: "Filter by verdict" });
  await expect(filters.getByRole("radio", { name: "All 3" })).toBeVisible();
  const list = page.getByRole("listbox", { name: "Receipts" });
  await expect(list.getByRole("option", { name: /header split is fixed/ }).first()).toBeVisible();
  await capture(page, "ide-receipts");
});

test("ide-receipt-detail — the five sections, counted coverage and the three facts", async ({
  page,
}) => {
  await openApp(page);
  await openActivity(page, "Receipts");
  await page
    .getByRole("listbox", { name: "Receipts" })
    .getByRole("option", { name: /header split is fixed/ })
    .first()
    .click();
  const detail = page.getByRole("region", { name: "Receipt detail" });
  await expect(detail).toBeVisible();
  await expect(detail.getByText(/3\/3 required checks passed/)).toBeVisible();
  await expect(detail.getByText(/Recorded seal:/)).toBeVisible();
  await capture(page, "ide-receipt-detail");
});

test("ide-receipt-fail — the contradiction is shown and the gate is NOT accepted", async ({
  page,
}) => {
  await openApp(page, { receiptsMode: "fail" });
  await openActivity(page, "Receipts");
  await page
    .getByRole("listbox", { name: "Receipts" })
    .getByRole("option", { name: /keeps the build green/ })
    .click();
  const detail = page.getByRole("region", { name: "Receipt detail" });
  await expect(
    detail.getByRole("region", { name: /Contradicted — the evidence refuses the claim/ }),
  ).toBeVisible();
  await expect(detail.getByText(/Gate NOT accepted/).first()).toBeVisible();
  await capture(page, "ide-receipt-fail");
});

test("ide-terminal-launcher — the preset launcher", async ({ page }) => {
  await installBridge(page, { terminal: { output: "pwsh: ready\r\n" } });
  await page.goto("/");
  await openTerminalDock(page);
  await page.getByRole("button", { name: "New terminal" }).click();
  await expect(page.getByRole("dialog", { name: "New terminal" })).toBeVisible();
  await capture(page, "ide-terminal-launcher");
});

test("ide-terminal-agents — the preset launcher and the AGENTS strip", async ({ page }) => {
  await installBridge(page, {
    terminal: {
      sessions: [
        {
          sessionId: TERM_A,
          alive: true,
          declaredStatus: "working",
          cwd: "C:/work/proj",
          commandLine: "claude",
        },
      ],
      output: "claude: ready\r\n",
    },
  });
  await page.goto("/");
  await openTerminalDock(page);
  await page.getByRole("button", { name: "New terminal" }).click();
  await page
    .getByRole("dialog", { name: "New terminal" })
    .getByRole("button", { name: "Claude Code", exact: true })
    .click();
  await expect(page.getByRole("region", { name: "Agent tabs" })).toBeVisible();
  await capture(page, "ide-terminal-agents");
});

test("ide-terminal-live — the reattached live terminal after a restart", async ({ page }) => {
  await installBridge(page, {
    terminal: {
      mode: "reattach",
      layout: layoutJson([
        { tabId: "tab-live", sessionId: TERM_A, label: "pwsh · proj", kind: "shell" },
      ]),
      sessions: [
        {
          sessionId: TERM_A,
          alive: true,
          cwd: "C:/work/proj",
          commandLine: "pwsh -NoLogo",
          output: "earlier output after a restart\r\nC:/work/proj> ",
        },
      ],
    },
  });
  await page.goto("/");
  await openTerminalDock(page);
  await page
    .getByRole("dialog", { name: "Restore terminals?" })
    .getByRole("button", { name: "Restore all" })
    .click();
  await expect(page.getByRole("log", { name: "Terminal output log" }).first()).toContainText(
    "earlier output after a restart",
  );
  await capture(page, "ide-terminal-live");
});

test("ide-terminal-restore — the restore offer for a saved layout", async ({ page }) => {
  await installBridge(page, {
    terminal: {
      layout: layoutJson([
        { tabId: "tab-1", sessionId: TERM_A, label: "pwsh · proj", kind: "shell" },
        { tabId: "tab-2", sessionId: TERM_B, label: "Claude Code", kind: "agent" },
      ]),
      sessions: [],
    },
  });
  await page.goto("/");
  await openTerminalDock(page);
  await expect(page.getByRole("dialog", { name: "Restore terminals?" })).toBeVisible();
  await capture(page, "ide-terminal-restore");
});

test("ide-terminal-restore-scrollback — the restored scrollback is replayed", async ({ page }) => {
  const scrollback = Array.from(
    { length: 12 },
    (_unused, index) => `restored scrollback line ${index + 1}`,
  ).join("\r\n");
  await installBridge(page, {
    terminal: {
      mode: "reattach",
      layout: layoutJson([
        { tabId: "tab-sb", sessionId: TERM_A, label: "pwsh · scrollback", kind: "shell" },
      ]),
      sessions: [
        {
          sessionId: TERM_A,
          alive: true,
          cwd: "C:/work/proj",
          commandLine: "pwsh -NoLogo",
          output: `${scrollback}\r\nC:/work/proj> `,
        },
      ],
    },
  });
  await page.goto("/");
  await openTerminalDock(page);
  await page
    .getByRole("dialog", { name: "Restore terminals?" })
    .getByRole("button", { name: "Restore all" })
    .click();
  const log = page.getByRole("log", { name: "Terminal output log" }).first();
  await expect(log).toContainText("restored scrollback line 1");
  await expect(log).toContainText("restored scrollback line 12");
  await capture(page, "ide-terminal-restore-scrollback");
});

test("ide-terminal-paste-guard — the multi-line paste confirmation", async ({ page }) => {
  await installBridge(page, { terminal: { output: "pwsh: ready\r\n" } });
  await page.goto("/");
  await openTerminalDock(page);
  // Wait until the pane's paste listener exists (it is added after attach resolves).
  const log = page.getByRole("log", { name: "Terminal output log" }).first();
  await expect.poll(async () => (await log.textContent()) ?? "").toContain("pwsh: ready");
  const pane = page.locator(".cd-terminal-pane").first();
  await pane.waitFor({ state: "attached" });
  await pane.evaluate((element) => {
    const event = new Event("paste", { bubbles: true, cancelable: true });
    Object.defineProperty(event, "clipboardData", {
      // Multi-line **and** a control byte: the committed capture shows numbered lines, the `^C`
      // escape and the warning that names the tab/session and count (no `window.confirm`).
      value: { getData: () => "git add .\ngit commit -m wip\ngit push\nrm -rf\u0003 build" },
    });
    element.dispatchEvent(event);
  });
  const dialog = page.getByRole("dialog", { name: /Run these 4 pasted lines\?/ });
  await expect(dialog).toBeVisible();
  await expect(dialog.getByText(/Sending 4 lines to/)).toBeVisible();
  await capture(page, "ide-terminal-paste-guard");
});

test("ide-terminal-inbox — the sessions that need you", async ({ page }) => {
  await installBridge(page, {
    terminal: {
      output: "pwsh: ready\r\n",
      sessions: [
        {
          sessionId: TERM_B,
          alive: true,
          declaredStatus: "blocked",
          cwd: "C:/work/proj",
          commandLine: "pwsh -NoLogo",
        },
        {
          sessionId: TERM_A,
          alive: false,
          exitCode: 3,
          cwd: "C:/src/other",
          commandLine: "cargo test",
        },
      ],
    },
  });
  await page.goto("/");
  await openTerminalDock(page);
  await page.getByRole("button", { name: /Sessions that need you/ }).click();
  await expect(page.getByRole("dialog", { name: "Sessions that need you" })).toBeVisible();
  await capture(page, "ide-terminal-inbox");
});

test("ide-terminal-side-tabs — the vertical tab list at eight terminals", async ({ page }) => {
  const tabs = Array.from({ length: 8 }, (_unused, index) => ({
    tabId: `tab-${index}`,
    sessionId: `term-01ARZ3NDEKTSV4RRFFQ69G5F${String(index).padStart(2, "0")}`,
    label: `pwsh · proj ${index + 1}`,
    kind: "shell" as const,
  }));
  await installBridge(page, {
    terminal: {
      mode: "reattach",
      layout: layoutJson(tabs),
      sessions: tabs.map((tab, index) => ({
        sessionId: tab.sessionId,
        alive: true,
        cwd: "C:/work/proj",
        commandLine: "pwsh -NoLogo",
        output: `ready ${index + 1}\r\n`,
      })),
    },
  });
  await page.goto("/");
  await openTerminalDock(page);
  await page
    .getByRole("dialog", { name: "Restore terminals?" })
    .getByRole("button", { name: "Restore all" })
    .click();
  await expect(page.getByRole("group", { name: "Terminal tabs" })).toBeVisible();
  await capture(page, "ide-terminal-side-tabs");
});

// ── hygiene ───────────────────────────────────────────────────────────────────────────────────

test("the shell stays axe-clean at the parity baseline", async ({ page }) => {
  await openApp(page);
  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
  expect(results.violations, JSON.stringify(results.violations, null, 2)).toEqual([]);
});
