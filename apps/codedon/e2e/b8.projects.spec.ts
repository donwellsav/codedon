/**
 * Phase B8.7 UI gate: the Projects activity and the RecordView "Use in project" flow, in both
 * Playwright projects (Chromium = WebView2 proxy, WebKit = WKWebView proxy) against the production
 * bundle and the typed `window.__CODEDON_E2E__` command layer.
 *
 * What the old `ide-projects` capture's function requires: the Projects/Clones/Scrapbooks rail, a
 * project's Status/Checks/Artifacts detail, the build form, clone actions and the scrapbook
 * catalogue. The RecordView action bar's "Use in project" is enabled on the B5 scaffold/vend route
 * and starts a durable job. axe runs at wcag2a/wcag2aa and the keyboard path reaches the activity.
 */
import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";

import { expectCommand, openApp, recorded } from "./b8Helpers";

async function openProjects(page: Parameters<typeof openApp>[0]): Promise<void> {
  await page
    .getByRole("navigation", { name: "Primary" })
    .getByRole("button", { name: "Projects" })
    .click();
  await expect(page.getByRole("region", { name: "Projects" })).toBeVisible();
}

test.describe("the Projects activity (parity capture: ide-projects)", () => {
  test("renders the rail, a project's status and its artifacts", async ({ page }) => {
    await openApp(page, { projectTest: true });
    await openProjects(page);
    const region = page.getByRole("region", { name: "Projects" });

    // The three orchestration families are the old rail's Projects/Clones/Scrapbooks.
    await expect(region.getByRole("tab", { name: /Projects/ })).toBeVisible();
    await expect(region.getByRole("tab", { name: /Clones/ })).toBeVisible();
    await expect(region.getByRole("tab", { name: /Scrapbooks/ })).toBeVisible();

    // The fixture project row and its detail (Status / Artifacts sections).
    await region.getByRole("button", { name: /b8-app/ }).click();
    const detail = region.getByRole("region", { name: "Project detail" });
    await expect(detail).toContainText("Ready");
    await expect(detail).toContainText("alpha-crate, beta-part");
    await expect(detail.getByRole("table")).toContainText("bundle.zip");
    await expect(detail).toContainText("licence-bundle.zip");
    await expect(detail.getByRole("button", { name: "Rebuild" })).toBeEnabled();
    await expect(region.getByRole("button", { name: "Build project" })).toBeEnabled();
    // The project detail carries the engine's test status (the fixture check record's `pass`).
    await expect(detail).toContainText("Test");
    await expect(detail).toContainText("Passed");
    await expect(detail).toContainText("check-0192f3c4a5b67c8d9e0fa1b2c3d4e5f9");

    const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
    expect(results.violations).toEqual([]);
  });

  test("runs the project test through the check family, then links to Jobs and Problems", async ({
    page,
  }) => {
    await openApp(page, { projectTest: true });
    await openProjects(page);
    const region = page.getByRole("region", { name: "Projects" });
    await region.getByRole("button", { name: /b8-app/ }).click();
    const detail = region.getByRole("region", { name: "Project detail" });

    await detail.getByRole("button", { name: "Test b8-app" }).click();
    await expect(region.getByRole("status")).toContainText("Test job");
    // The action is the existing checks route with the project's directory as the cwd — no new
    // project route and no locally invented result.
    const call = await expectCommand(page, "checks_start");
    expect(call.args).toMatchObject({
      request: {
        kind: "test",
        path: "b8-app",
        refresh: false,
        root: expect.stringMatching(/^ws-/),
      },
    });

    // The two links the task asks for: Jobs (the durable job) and the Problems dock (the result).
    await detail.getByRole("button", { name: "Open jobs" }).click();
    await expect(page.getByRole("region", { name: "Jobs" })).toBeVisible();
    await openProjects(page);
    await region.getByRole("button", { name: /b8-app/ }).click();
    await detail.getByRole("button", { name: "Open problems" }).click();
    await expect(page.getByRole("region", { name: "Problems" }).first()).toBeVisible();

    const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
    expect(results.violations).toEqual([]);
  });

  test("starts a build from the form and records the confirmed command", async ({ page }) => {
    await openApp(page);
    await openProjects(page);
    const region = page.getByRole("region", { name: "Projects" });
    await region.getByRole("textbox", { name: "Project name" }).fill("second-app");
    await region.getByRole("textbox", { name: "Project picks" }).fill("alpha-crate, beta-part");
    await region.getByRole("button", { name: "Build project" }).click();
    await expect(region.getByRole("status")).toContainText("Build job");
    const call = await expectCommand(page, "project_create");
    expect(call.args).toMatchObject({
      request: {
        name: "second-app",
        picks: ["alpha-crate", "beta-part"],
        confirm: "call",
      },
    });
  });

  test("clones call the engine with the confirmation token", async ({ page }) => {
    await openApp(page);
    await openProjects(page);
    const region = page.getByRole("region", { name: "Projects" });
    await region.getByRole("tab", { name: /Clones/ }).click();
    await region.getByRole("textbox", { name: "Clone URL" }).fill("https://example.test/new.git");
    await region.getByRole("button", { name: "Clone", exact: true }).click();
    await expect(region.getByRole("status")).toContainText("Clone job");
    const create = await expectCommand(page, "clone_create");
    expect(create.args).toMatchObject({
      request: { url: "https://example.test/new.git", confirm: "call" },
    });

    // The fixture row's Pull action is the same confirmed proxy.
    await region.getByRole("button", { name: "Pull demo" }).click();
    const pull = await expectCommand(page, "clone_pull");
    expect(pull.args).toMatchObject({ name: "demo", request: { confirm: "call" } });
  });

  test("a scrapbook catalogue filters without inventing rows", async ({ page }) => {
    await openApp(page);
    await openProjects(page);
    const region = page.getByRole("region", { name: "Projects" });
    await region.getByRole("tab", { name: /Scrapbooks/ }).click();
    await region.getByRole("button", { name: /demo-catalogue/ }).click();
    const detail = region.getByRole("region", { name: "Scrapbook detail" });
    await expect(detail.getByRole("table", { name: "Catalogue" })).toContainText("src/lib.rs");
    await expect(detail).toContainText("MIT");
    await detail.getByRole("searchbox", { name: "Filter catalogue" }).fill("rust");
    await expect(detail.getByRole("table", { name: "Catalogue" })).toContainText("src/lib.rs");
    await expect(detail.getByRole("table", { name: "Catalogue" })).not.toContainText("README.md");
    const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
    expect(results.violations).toEqual([]);
  });

  test("downloads the scrapbook report as a real PDF and as Markdown", async ({ page }) => {
    await openApp(page);
    await openProjects(page);
    const region = page.getByRole("region", { name: "Projects" });
    await region.getByRole("tab", { name: /Scrapbooks/ }).click();
    await region.getByRole("button", { name: /demo-catalogue/ }).click();
    const detail = region.getByRole("region", { name: "Scrapbook detail" });
    await expect(detail).toContainText("report.md");
    await expect(detail).toContainText("PDF rendered on demand");

    // The PDF download is the engine's bytes through the shell; the UI saves them as a Blob under
    // the engine-suggested name and reports the SHA-256 the engine published.
    const pdfDownload = page.waitForEvent("download");
    await detail.getByRole("button", { name: "Download PDF report for demo-catalogue" }).click();
    const pdf = await pdfDownload;
    expect(pdf.suggestedFilename()).toBe("sb-0192f3c4a5b67c8d9e0f-report.pdf");
    const pdfCall = await expectCommand(page, "scrapbook_report");
    expect(pdfCall.args).toMatchObject({
      id: "sb-0192f3c4a5b67c8d9e0f",
      format: "pdf",
    });
    await expect(region.getByRole("status")).toContainText("sha256");
    await expect(region.getByRole("status")).toContainText("report.pdf");

    const mdDownload = page.waitForEvent("download");
    await detail
      .getByRole("button", { name: "Download Markdown report for demo-catalogue" })
      .click();
    const markdown = await mdDownload;
    expect(markdown.suggestedFilename()).toBe("sb-0192f3c4a5b67c8d9e0f-report.md");

    const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
    expect(results.violations).toEqual([]);
  });

  test("the keyboard reaches the activity and its tabs", async ({ page }) => {
    await openApp(page);
    const button = page
      .getByRole("navigation", { name: "Primary" })
      .getByRole("button", { name: "Projects" });
    await button.focus();
    await page.keyboard.press("Enter");
    await expect(page.getByRole("region", { name: "Projects" })).toBeVisible();
    const clonesTab = page.getByRole("tab", { name: /Clones/ });
    await clonesTab.focus();
    await page.keyboard.press("Enter");
    await expect(clonesTab).toHaveAttribute("aria-selected", "true");
  });
});

test.describe("the RecordView use-in-project flow (parity capture: ide-record)", () => {
  test("opens the dialog and starts the scaffold job with this record's pick", async ({ page }) => {
    await openApp(page);
    await page
      .getByRole("navigation", { name: "Primary" })
      .getByRole("button", { name: "Library" })
      .click();
    await page.getByRole("button", { name: "Open AAF and OMF interchange" }).click();
    const record = page.getByRole("region", { name: "Record", exact: true });
    await record.getByRole("button", { name: "Use in project" }).click();
    const dialog = page.getByRole("dialog", { name: "Use in project" });
    await expect(dialog).toBeVisible();
    await dialog.getByRole("textbox", { name: "Use-in-project name" }).fill("from-record");
    await dialog.getByRole("button", { name: "Start job" }).click();
    await expect(record.getByRole("status")).toContainText("Scaffold job");
    const call = await expectCommand(page, "library_scaffold");
    expect(call.args).toMatchObject({
      request: { project: "from-record", confirm: "call" },
    });
    // The modal closes when the job starts; wait for that before re-opening it.
    await expect(dialog).toBeHidden();

    // The mode switch is real: vend targets one existing folder.
    await record.getByRole("button", { name: "Use in project" }).click();
    const vendDialog = page.getByRole("dialog", { name: "Use in project" });
    await vendDialog.getByRole("tab", { name: "Vendor into folder" }).click();
    await vendDialog.getByRole("textbox", { name: "Use-in-project name" }).fill("vendor");
    await vendDialog.getByRole("button", { name: "Start job" }).click();
    const vend = await expectCommand(page, "library_vend");
    expect(vend.args).toMatchObject({ request: { dest: "vendor", confirm: "call" } });

    const calls = await recorded(page);
    expect(calls.map((entry) => entry.command)).toContain("library_vend");
    const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
    expect(results.violations).toEqual([]);
  });
});
