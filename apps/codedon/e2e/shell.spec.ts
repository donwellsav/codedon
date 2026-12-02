/**
 * Browser-level suite: the production Vite build driven in Chromium (WebView2 proxy) and WebKit
 * (WKWebView proxy), with the command layer mocked through `window.__CODEDON_E2E__`.
 *
 * What it proves (step-6 gate G6-4):
 *  - the shell renders its real layout with engine data;
 *  - the a11y tree is what we think it is (`toMatchAriaSnapshot`);
 *  - axe reports zero violations on the shell, the tree and the command palette;
 *  - a keyboard-only journey works: Ctrl+K → filter → Enter → the engine command is invoked;
 *  - the "no shell" state is honest when the bridge is absent (no fabricated connectivity).
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";

import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";

const appRoot = join(import.meta.dirname, "..");

interface GoldenRecord {
  workspace: Record<string, unknown>;
}

function goldenWorkspace(): GoldenRecord {
  const path = join(appRoot, "..", "..", "contract", "v1", "golden", "Workspace.json");
  return { workspace: JSON.parse(readFileSync(path, "utf8")) as Record<string, unknown> };
}

/** The E2E bridge, installed before any app script runs. */
async function installBridge(page: Page): Promise<void> {
  const workspace = goldenWorkspace().workspace as {
    id: string;
    name: string;
    root: { path: string };
    trusted: boolean;
    created_at: string;
    last_opened_at?: string;
  };
  const status = {
    state: "ready",
    source: "spawned",
    attempt: 0,
    nextRetryInMs: null,
    lastError: null,
    health: {
      engineVersion: "0.1.0",
      engineState: "ready",
      contractVersion: "v1",
      schemaRevision: 3,
      dbUserVersion: 3,
      pid: 4242,
      startedAt: "2026-12-02T11:41:42.123Z",
      uptimeMs: 1500,
      dataDir: "C:/Users/Dev/AppData/Local/codedon",
      registeredWorkspaces: 1,
      openWorkspaces: 1,
      watcherRoots: 1,
      ringEntries: 4,
    },
    restartDeferredReason: null,
    diagnostics: {
      dataDir: "C:/Users/Dev/AppData/Local/codedon",
      recordPath: "C:/Users/Dev/AppData/Local/codedon/engine.json",
      logPath: "C:/Users/Dev/AppData/Local/codedon/engine.log",
      stderrTail: [],
      engineBinary: "C:/repo/target/debug/codedond.exe",
      failures: 0,
    },
    shellContractVersion: "v1",
    shellVersion: "0.1.0",
  };
  const workspaces = {
    workspaces: [
      {
        id: workspace.id,
        name: workspace.name,
        root: workspace.root,
        trusted: workspace.trusted,
        created_at: workspace.created_at,
        ...(workspace.last_opened_at === undefined
          ? {}
          : { last_opened_at: workspace.last_opened_at }),
      },
    ],
  };
  const rootListing = {
    workspace: workspace.id,
    path: "",
    entries: [
      { path: "src", kind: "directory", meta: { size: 0 } },
      { path: "README.md", kind: "file", meta: { size: 42 } },
    ],
    truncated: false,
  };
  const srcListing = {
    workspace: workspace.id,
    path: "src",
    entries: [{ path: "src/main.rs", kind: "file", meta: { size: 12 } }],
    truncated: false,
  };
  const readResponse = {
    workspace: workspace.id,
    entry: { path: "src/main.rs", kind: "file", meta: { size: 12 } },
    content: "fn main() {}\n",
    truncated: false,
  };

  await page.addInitScript(
    ({ statusFixture, workspaceFixture, rootFixture, srcFixture, readFixture }) => {
      const calls: Array<{ command: string; args?: Record<string, unknown> }> = [];
      (window as unknown as { __CODEDON_E2E_CALLS__: typeof calls }).__CODEDON_E2E_CALLS__ = calls;
      (window as unknown as { __CODEDON_E2E__: unknown }).__CODEDON_E2E__ = {
        async invoke(command: string, args?: Record<string, unknown>) {
          calls.push({ command, ...(args === undefined ? {} : { args }) });
          switch (command) {
            case "engine_status":
              return statusFixture;
            case "engine_health":
              return {
                ok: true,
                state: "ready",
                contract: { version: "v1", schemaRevision: 3 },
                engine: {
                  version: "0.1.0",
                  pid: 4242,
                  startedAt: "2026-12-02T11:41:42.123Z",
                  uptimeMs: 1500,
                },
                dataDir: "C:/Users/Dev/AppData/Local/codedon",
              };
            case "workspace_list":
              return workspaceFixture;
            case "workspace_open":
              return {
                workspace: workspaceFixture.workspaces[0],
                openedAt: "2026-12-02T11:41:42.123Z",
              };
            case "files_list": {
              const query = args?.query as { path?: string } | undefined;
              return query?.path === "src" ? srcFixture : rootFixture;
            }
            case "files_read":
              return readFixture;
            case "app_info":
              return {
                version: "0.1.0",
                contractVersion: "v1",
                schemaRevision: 3,
                platform: "windows",
                arch: "x86_64",
                dataDir: "C:/Users/Dev/AppData/Local/codedon",
                recordPath: "C:/Users/Dev/AppData/Local/codedon/engine.json",
                engineBinary: "C:/repo/target/debug/codedond.exe",
                identifier: "dev.codedon.desktop",
              };
            case "engine_restart":
              return statusFixture;
            default:
              return undefined;
          }
        },
      };
    },
    {
      statusFixture: status,
      workspaceFixture: workspaces,
      rootFixture: rootListing,
      srcFixture: srcListing,
      readFixture: readResponse,
    },
  );
}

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
    await expect(page.getByRole("navigation", { name: "Primary" })).toMatchAriaSnapshot(`
      - navigation "Primary":
        - list:
          - listitem:
            - button "Explorer" [pressed]
          - listitem:
            - button "Search" [disabled]
          - listitem:
            - button "About and diagnostics"
    `);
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
    await page.getByRole("combobox").fill("restart");
    // Keyboard filtering: the ranked list narrows to the one matching command, and Enter runs it.
    await expect(page.getByRole("option", { name: /Restart Engine/ })).toBeVisible();
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("Enter");
    await expect(dialog).toBeHidden();
    const calls = await page.evaluate(
      () =>
        (window as unknown as { __CODEDON_E2E_CALLS__: Array<{ command: string }> })
          .__CODEDON_E2E_CALLS__,
    );
    expect(calls.map((call) => call.command)).toContain("engine_restart");
  });

  test("opens a file into the read-only preview", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    await page.getByRole("row", { name: /README\.md/ }).click();
    await expect(page.getByTestId("file-preview")).toBeVisible();
    await expect(page.getByText("Read-only preview")).toBeVisible();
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
