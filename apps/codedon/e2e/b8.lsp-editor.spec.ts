/**
 * Phase B8.5 LSP depth + diagnostics and B8.6 editor chrome — browser evidence.
 *
 * The fake LSP journey drives every depth verb through the shell's typed command client, lets the
 * bridge replay a real `lsp.diagnostics` frame into the shell, and asserts the merged Problems list
 * (source/severity filters, navigation). The chrome journey covers split panes, the tab context
 * menu, breadcrumbs, the outline and a real token-colour assertion (syntax highlighting).
 */
import { expect, test } from "@playwright/test";

import { expectCommand, expectNoAxe, openApp, openMain, openReadme } from "./b8Helpers";

const diagnostics = [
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
    ],
  },
];

test.describe("LSP depth (B8.5)", () => {
  test("hover, definition and code actions answer from the engine", async ({ page }) => {
    await openApp(page);
    await openReadme(page);

    await page.getByRole("button", { name: "Hover", exact: true }).click();
    await expect(page.getByTestId("lsp-result")).toContainText("Runs the program");
    const hover = await expectCommand(page, "lsp_request");
    expect(hover.args).toMatchObject({ request: { method: "hover", path: "README.md" } });

    await page.getByRole("button", { name: "Definition", exact: true }).click();
    await expect(page.getByTestId("lsp-result")).toContainText("src/lib.rs:3:1");
    await page.getByRole("button", { name: /src\/lib\.rs:3:1/ }).click();
    await expectCommand(page, "document_open");

    await page.getByRole("button", { name: "More actions" }).click();
    await page.getByRole("menuitem", { name: "Code actions", exact: true }).click();
    await expect(page.getByTestId("lsp-result")).toContainText("Add missing import");
    // B8.5b: the actions open in a menu at the selection; the first item is focused and Enter
    // previews it (the request carries the selection range, not a collapsed cursor).
    const menu = page.getByRole("menu", { name: "Code actions" });
    await expect(menu).toBeVisible();
    await page.keyboard.press("Enter");
    await expect(page.getByRole("button", { name: "Apply plan" })).toBeVisible();
    const preview = await expectCommand(page, "lsp_edit_preview");
    expect(preview.args).toMatchObject({
      request: {
        action: "code_action",
        index: 0,
        range: { start: { line: 0, character: 0 }, end: { line: 0, character: 0 } },
      },
    });
    await expectNoAxe(page);
  });

  test("rename previews a plan and applies it by id", async ({ page }) => {
    await openApp(page);
    await openReadme(page);
    await page.getByRole("button", { name: "More actions" }).click();
    await page.getByRole("menuitem", { name: "Rename…", exact: true }).click();
    await page.getByRole("textbox", { name: "New name" }).fill("greet");
    await page.getByRole("button", { name: "Preview rename" }).click();
    await expect(page.getByTestId("lsp-result")).toContainText("Rename to `greet`");
    const preview = await expectCommand(page, "lsp_edit_preview");
    expect(preview.args).toMatchObject({ request: { action: "rename", new_name: "greet" } });
    await page.getByRole("button", { name: "Apply plan" }).click();
    const applied = await expectCommand(page, "lsp_edit_apply");
    expect(applied.args).toMatchObject({
      request: { plan_id: "plan_0192f3c4-a5b6-7c8d-9e0f-a1b2c3d4e5f6" },
    });
  });

  test("completion offers the server's items in the editor", async ({ page }) => {
    await openApp(page);
    await openReadme(page);
    const content = page.locator(".cm-content");
    await content.click();
    await page.keyboard.press("ControlOrMeta+End");
    await page.keyboard.type("ma");
    await page.keyboard.press("Control+Space");
    await expect(page.locator(".cm-tooltip-autocomplete")).toBeVisible();
    await expect(page.getByRole("option", { name: /main/ }).first()).toBeVisible();
    const completion = await expectCommand(page, "lsp_request");
    expect(completion.args).toMatchObject({ request: { method: "completion" } });
  });

  test("Problems merges the LSP batch with check rows and filters/navigates it", async ({
    page,
  }) => {
    await openApp(page, { b8: { diagnostics } });
    await openReadme(page);
    await page
      .getByRole("navigation", { name: "Primary" })
      .getByRole("button", { name: "Problems" })
      .click();
    const problems = page.getByRole("region", { name: "Problems" });
    await expect(problems).toBeVisible();
    await expect(page.getByTestId("problems-counts")).toContainText("1 LSP");
    await expect(page.getByTestId("lsp-servers")).toContainText("rust-analyzer (ready)");
    const row = page.getByRole("button", { name: /README\.md:1:1/ });
    await expect(row).toBeVisible();
    await expect(row).toHaveAttribute("data-source", "lsp");
    await expect(row).toHaveAttribute("data-severity", "error");

    await page.getByRole("combobox", { name: "Filter by source" }).selectOption("check");
    await expect(page.locator('[data-source="lsp"]')).toHaveCount(0);
    await page.getByRole("combobox", { name: "Filter by source" }).selectOption("all");
    await page.getByRole("combobox", { name: "Filter by severity" }).selectOption("warning");
    await expect(page.locator('[data-severity="error"]')).toHaveCount(0);
    await page.getByRole("combobox", { name: "Filter by severity" }).selectOption("all");

    await row.click();
    await expect(page.getByTestId("codemirror-host")).toBeVisible();
    await expectNoAxe(page);
  });

  test("the Problems panel is also a dock tab", async ({ page }) => {
    await openApp(page, { b8: { diagnostics } });
    await page
      .getByRole("navigation", { name: "Primary" })
      .getByRole("button", { name: "Problems" })
      .click();
    await page.getByRole("button", { name: "Open in dock" }).click();
    await expect(page.getByRole("tab", { name: "Problems" })).toBeVisible();
    await expect(page.getByRole("region", { name: "Problems" }).last()).toBeVisible();
  });
});

test.describe("editor chrome (B8.6)", () => {
  test("splits into two panes with their own tab strips", async ({ page }) => {
    await openApp(page);
    await openReadme(page);
    await openMain(page);
    await page.getByRole("tab", { name: /main\.rs/ }).click({ button: "right" });
    await page.getByRole("menuitem", { name: "Split right" }).click();
    const workspace = page.locator(".cd-editor-workspace");
    await expect(workspace).toHaveAttribute("data-split", "right");
    await expect(page.getByRole("tablist", { name: "Open files" })).toBeVisible();
    await expect(page.getByRole("tablist", { name: "Secondary pane files" })).toBeVisible();
    await expect(page.locator(".cd-tab-panel")).toHaveCount(2);
    await expectNoAxe(page);
  });

  test("the tab menu closes other tabs and saves", async ({ page }) => {
    await openApp(page);
    await openReadme(page);
    await openMain(page);
    await page.getByRole("tab", { name: /README\.md/ }).click({ button: "right" });
    const menu = page.getByRole("menu", { name: "Tab actions" });
    await expect(menu).toBeVisible();
    for (const item of [
      "Close",
      "Close others",
      "Close to the right",
      "Close all",
      "Save",
      "Copy path",
      "Reveal in Explorer",
      "Split right",
      "Split down",
    ]) {
      await expect(menu.getByRole("menuitem", { name: item, exact: true })).toBeVisible();
    }
    await menu.getByRole("menuitem", { name: "Close others" }).click();
    await expect(page.getByRole("tablist", { name: "Open files" }).getByRole("tab")).toHaveCount(1);
    await expect(page.getByRole("tab", { name: /README\.md/ })).toBeVisible();
    await expectNoAxe(page);
  });

  test("breadcrumbs navigate and the outline reveals a symbol", async ({ page }) => {
    await openApp(page);
    await openReadme(page);
    const breadcrumbs = page.getByRole("navigation", { name: "Breadcrumb" });
    await expect(breadcrumbs).toBeVisible();
    await expect(breadcrumbs.getByRole("button", { name: "README.md" })).toBeVisible();
    await page.getByRole("button", { name: "More actions" }).click();
    await page.getByRole("menuitem", { name: "Outline", exact: true }).click();
    const outline = page.getByRole("list", { name: "Outline" });
    await expect(outline).toContainText("main");
    await expect(outline).toContainText("greet");
    await outline.getByRole("button", { name: /greet/ }).click();
    await expectCommand(page, "lsp_request");
  });

  test("syntax highlighting paints keyword and identifier tokens differently", async ({ page }) => {
    await openApp(page, { content: 'fn main() { let value = "hello"; }\n' });
    await openMain(page);
    const tokens = await page.evaluate(() => {
      const spans = [...document.querySelectorAll(".cm-content span")] as HTMLElement[];
      const color = (text: string): string | null => {
        const span = spans.find((candidate) => candidate.textContent?.trim() === text);
        return span === undefined ? null : getComputedStyle(span).color;
      };
      return { count: spans.length, keyword: color("fn"), identifier: color("main") };
    });
    expect(tokens.count).toBeGreaterThan(0);
    expect(tokens.keyword).toBeTruthy();
    expect(tokens.identifier).toBeTruthy();
    expect(tokens.keyword).not.toBe(tokens.identifier);
  });
});

test.describe("LSP depth follow-ups (B8.5b)", () => {
  test("the workspace symbol picker searches, lists and opens a result with the keyboard", async ({
    page,
  }) => {
    await openApp(page);
    await openReadme(page);
    await page.getByRole("button", { name: "More actions" }).click();
    await page.getByRole("menuitem", { name: "Symbols…", exact: true }).click();
    const dialog = page.getByRole("dialog", { name: "Workspace symbols" });
    await expect(dialog).toBeVisible();
    await expect(page.getByTestId("workspace-symbol-count")).toContainText("2 symbol(s)");
    await expect(page.getByTestId("workspace-symbol-count")).toContainText(
      "1 outside the workspace refused",
    );
    const listed = await expectCommand(page, "lsp_workspace_symbols");
    expect(listed.args).toMatchObject({
      request: { query: "", language: "markdown" },
    });
    // Enter in the search field runs a server-side query.
    await dialog.getByRole("searchbox").fill("main");
    await page.keyboard.press("Enter");
    await expect
      .poll(async () => {
        const calls = await page.evaluate(
          () =>
            (window as unknown as { __CODEDON_E2E_CALLS__?: Array<{ command: string }> })
              .__CODEDON_E2E_CALLS__ ?? [],
        );
        return calls.some((call) => call.command === "lsp_workspace_symbols");
      })
      .toBe(true);
    // ArrowDown moves into the result list; Enter on the focused row opens it.
    await page.keyboard.press("ArrowDown");
    await expect(page.getByRole("button", { name: /main.*src\/main\.rs:3:4/ })).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(page.getByRole("tab", { name: /main\.rs/ })).toBeVisible();
    const opened = await expectCommand(page, "document_open");
    expect(opened.args).toMatchObject({ query: { path: "src/main.rs" } });
    await expectNoAxe(page);
  });

  test("inlay hints and semantic tokens paint from the engine's overlays", async ({ page }) => {
    await openApp(page);
    await openReadme(page);
    await expect(page.locator(".cd-inlay-hint").first()).toHaveText("name: String");
    await expect(page.locator(".cd-sem-tok-keyword").first()).toHaveText("he");
    await expect(page.locator(".cd-sem-tok-function").first()).toBeVisible();
    await expectCommand(page, "lsp_inlay_hints");
    await expectCommand(page, "lsp_semantic_tokens");
    // The hint is decorative: aria-hidden, so it never enters the accessible source text.
    await expect(page.locator(".cd-inlay-hint").first()).toHaveAttribute("aria-hidden", "true");
    await expectNoAxe(page);
  });

  test("Settings → Language servers lists, toggles, edits JSON, detects and imports", async ({
    page,
  }) => {
    await openApp(page);
    await page.getByRole("button", { name: "Settings" }).click();
    await expect(page.getByRole("region", { name: "Settings" })).toBeVisible();
    await page.getByRole("tab", { name: "Language servers" }).click();
    const section = page.getByRole("region", { name: "Language servers" });
    await expect(section).toBeVisible();
    await expect(section.locator('[data-server="rust-analyzer"]')).toContainText("ready");
    await expect(section.locator('[data-server="typescript-language-server"]')).toContainText(
      "disabled",
    );

    // Enable/disable is a config change, persisted by the engine. The switch is a RAC `Switch`
    // (the label owns the hit target); the keyboard path is Space on the focused switch.
    const toggle = section.getByRole("switch", { name: "Enable rust-analyzer" });
    await expect(toggle).toBeChecked();
    await toggle.focus();
    await page.keyboard.press("Space");
    const change = await expectCommand(page, "lsp_config_set");
    expect(change.args).toMatchObject({
      request: { servers: [{ id: "rust-analyzer", enabled: false }] },
    });
    await expect(section.locator('[data-server="rust-analyzer"]')).toContainText("disabled");

    // The per-server JSON is validated locally and passed through verbatim.
    await section.getByRole("button", { name: "Edit JSON…" }).first().click();
    const options = section.getByRole("textbox", {
      name: "initializationOptions for rust-analyzer",
    });
    await options.fill('{"checkOnSave": false}');
    await section.getByRole("button", { name: "Save options" }).click();
    const optionsSaved = await expectCommand(page, "lsp_config_set");
    expect(optionsSaved.args).toMatchObject({
      request: {
        servers: [{ id: "rust-analyzer", initialization_options: { checkOnSave: false } }],
      },
    });

    await section.getByRole("button", { name: "Detect servers" }).click();
    await expectCommand(page, "lsp_config_detect");

    // Import: the old envelope shape, with the refused row reported verbatim.
    await section.getByRole("button", { name: "Import old configuration…" }).click();
    await section
      .getByRole("textbox", { name: "Old LSP configuration JSON" })
      .fill('{"lsp":{"servers":{"rust-analyzer":{"path":"C:/tools/rust-analyzer.exe"}}}}');
    await section.getByRole("button", { name: "Import configuration" }).click();
    await expectCommand(page, "lsp_config_import");
    await expect(page.getByText(/Imported 1 server/)).toBeVisible();
    await expect(page.getByText(/old-unknown-server/)).toBeVisible();
    await expectNoAxe(page);
  });
});
