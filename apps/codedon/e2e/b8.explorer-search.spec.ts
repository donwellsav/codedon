/**
 * Phase B8.3 files/explorer + B8.4 search/replace — browser evidence.
 *
 * Proves the Explorer's context menu, the create/rename/delete dialogs, the bulk-rename preview and
 * its Apply gate, the three engine search surfaces, and replace-in-files preview → apply. axe is
 * zero on every surface; the recorded command args are asserted (the bridge sees exactly what the
 * shell would send to the engine).
 */
import { expect, test } from "@playwright/test";

import { expectCommand, expectNoAxe, explorerActionsFor, openApp, openReadme } from "./b8Helpers";

test.describe("the Explorer (B8.3)", () => {
  test("offers the old IDE's file actions in the context menu, with no axe violations", async ({
    page,
  }) => {
    await openApp(page);
    await expect(page.getByRole("region", { name: "Explorer" })).toBeVisible();

    await page.getByRole("button", { name: explorerActionsFor("README.md") }).click();
    const menu = page.getByRole("menu", { name: "Actions for README.md" });
    await expect(menu).toBeVisible();
    for (const item of [
      "Rename…",
      "Delete…",
      "Replace in File…",
      "Copy Relative Path",
      "Reveal in Explorer",
    ]) {
      await expect(menu.getByRole("menuitem", { name: item })).toBeVisible();
    }
    await expect(menu).toMatchAriaSnapshot(`
      - menu "Actions for README.md":
        - menuitem "Rename…"
        - menuitem "Delete…"
        - menuitem "Replace in File…"
        - menuitem "Copy Relative Path"
        - menuitem "Reveal in Explorer"
    `);
    await expectNoAxe(page);
    await page.keyboard.press("Escape");
    await expect(menu).toBeHidden();
  });

  test("creates a folder and a file through the typed commands", async ({ page }) => {
    await openApp(page);
    await page.getByRole("button", { name: "New folder" }).click();
    const folderDialog = page.getByRole("dialog", { name: "New folder" });
    await expect(folderDialog).toBeVisible();
    await folderDialog.getByRole("textbox", { name: "Name" }).fill("docs");
    await folderDialog.getByRole("button", { name: "Create" }).click();
    const mkdir = await expectCommand(page, "files_mkdir");
    expect(mkdir.args).toMatchObject({ request: { path: "docs", parents: true } });
    await expect(folderDialog).toBeHidden();

    await page.getByRole("button", { name: "New file" }).click();
    const fileDialog = page.getByRole("dialog", { name: "New file" });
    await fileDialog.getByRole("textbox", { name: "Name" }).fill("notes.md");
    await fileDialog.getByRole("button", { name: "Create" }).click();
    const write = await expectCommand(page, "files_write");
    expect(write.args).toMatchObject({ request: { path: "notes.md", create: true } });
    await expectNoAxe(page);
  });

  test("renames and deletes with an explicit confirmation", async ({ page }) => {
    await openApp(page);
    await page.getByRole("button", { name: explorerActionsFor("README.md") }).click();
    await page.getByRole("menuitem", { name: "Rename…" }).click();
    const renameDialog = page.getByRole("dialog", { name: "Rename README.md" });
    await renameDialog.getByRole("textbox", { name: "New name" }).fill("GUIDE.md");
    await renameDialog.getByRole("button", { name: "Rename" }).click();
    const renamed = await expectCommand(page, "files_rename");
    expect(renamed.args).toMatchObject({ request: { from: "README.md", to: "GUIDE.md" } });

    await page.getByRole("button", { name: explorerActionsFor("README.md") }).click();
    await page.getByRole("menuitem", { name: "Delete…" }).click();
    const deleteDialog = page.getByRole("dialog", { name: "Delete README.md" });
    await expect(deleteDialog).toBeVisible();
    await deleteDialog.getByRole("button", { name: "Delete" }).click();
    const deleted = await expectCommand(page, "files_delete");
    expect(deleted.args).toMatchObject({ request: { path: "README.md", recursive: false } });
  });

  test("bulk rename previews counts and errors and never applies a blocked batch", async ({
    page,
  }) => {
    await openApp(page);
    await page.getByRole("button", { name: "Bulk rename" }).click();
    const dialog = page.getByRole("dialog", { name: "Bulk rename" });
    await expect(dialog).toBeVisible();
    // The default mode changes nothing: 0 renamable, Apply disabled.
    await expect(page.getByTestId("bulk-rename-counts")).toContainText("0 of 2 can be renamed");
    await expect(dialog.getByRole("button", { name: "Apply" })).toBeDisabled();

    // A blocked name keeps the batch at 0/2 and Apply disabled — the engine is never called.
    await dialog.getByRole("textbox", { name: "Find" }).fill("README");
    await dialog.getByRole("textbox", { name: "Replace with" }).fill("bad?");
    await expect(page.getByTestId("bulk-rename-counts")).toContainText("0 of 2 can be renamed");
    await expect(page.getByTestId("bulk-rename-counts")).toContainText("1 blocked");
    await expect(dialog.getByRole("button", { name: "Apply" })).toBeDisabled();

    // A valid replacement makes exactly one row renamable and opens Apply.
    await dialog.getByRole("textbox", { name: "Replace with" }).fill("GUIDE");
    await expect(page.getByTestId("bulk-rename-counts")).toContainText("1 of 2 can be renamed");
    await expect(dialog.getByRole("button", { name: "Apply" })).toBeEnabled();
    await expectNoAxe(page);
    await dialog.getByRole("button", { name: "Apply" }).click();
    const batch = await expectCommand(page, "files_rename_batch");
    const request = (
      batch.args as {
        request?: { dir?: string; dry_run?: boolean; confirm?: boolean; items?: unknown[] };
      }
    )?.request;
    expect(request).toMatchObject({ dir: "", dry_run: false, confirm: true });
    expect(request?.items).toContainEqual({ from: "README.md", to: "GUIDE.md" });
  });
});

test.describe("the Search activity (B8.4)", () => {
  test("content search renders engine hits and opens a result at its line", async ({ page }) => {
    await openApp(page);
    await page
      .getByRole("navigation", { name: "Primary" })
      .getByRole("button", { name: "Search" })
      .click();
    await expect(page.getByRole("region", { name: "Search" })).toBeVisible();
    await page.getByRole("searchbox", { name: "Search file contents" }).fill("hello");
    await page
      .getByRole("group", { name: "Search options" })
      .getByRole("button", { name: "Search" })
      .click();

    await expect(page.getByTestId("search-summary")).toContainText(
      "2 file(s) · 3 match(es) · 12 ms",
    );
    await expect(page.getByTestId("search-p95")).toContainText("p95");
    const command = await expectCommand(page, "search_content");
    expect(command.args).toMatchObject({
      request: { query: "hello", limit_files: 50 },
    });
    await page.getByRole("option", { name: /src\/main\.rs/ }).click();
    const opened = await expectCommand(page, "document_open");
    expect(opened.args).toMatchObject({ query: { path: "src/main.rs" } });
    await expect(page.getByTestId("codemirror-host")).toBeVisible();
    await expectNoAxe(page);
  });

  test("symbols and files query their own engine surfaces", async ({ page }) => {
    await openApp(page);
    await page
      .getByRole("navigation", { name: "Primary" })
      .getByRole("button", { name: "Search" })
      .click();
    await page.getByRole("tab", { name: "Symbols" }).click();
    await page.getByRole("searchbox", { name: "Search" }).fill("main");
    await page
      .getByRole("group", { name: "Search options" })
      .getByRole("button", { name: "Search" })
      .click();
    await expectCommand(page, "search_symbols");
    await expect(page.getByRole("option", { name: /main/ }).first()).toBeVisible();

    await page.getByRole("tab", { name: "Files" }).click();
    await page.getByRole("searchbox", { name: "Search" }).fill("lib");
    await page
      .getByRole("group", { name: "Search options" })
      .getByRole("button", { name: "Search" })
      .click();
    await expectCommand(page, "search_paths");
    await expectNoAxe(page);
  });

  test("replace in files previews and then applies only after the preview", async ({ page }) => {
    await openApp(page);
    await page
      .getByRole("navigation", { name: "Primary" })
      .getByRole("button", { name: "Search" })
      .click();
    await page.getByRole("button", { name: "Replace in files…" }).click();
    const find = page.getByRole("textbox", { name: "Find" });
    await find.fill("hello");
    await page.getByRole("textbox", { name: "Replace with" }).fill("hi");
    const apply = page.getByRole("button", { name: "Apply", exact: true });
    await expect(apply).toBeDisabled();
    await page.getByRole("button", { name: "Preview", exact: true }).click();
    await expect(page.getByTestId("replace-summary")).toContainText("would change");
    const previewCall = await expectCommand(page, "files_replace");
    expect(previewCall.args).toMatchObject({
      request: { find: "hello", replace: "hi", dry_run: true },
    });
    await expect(apply).toBeEnabled();
    await apply.click();
    const applied = await expectCommand(
      page,
      "files_replace",
      (call) => (call.args as { request?: { dry_run?: boolean } })?.request?.dry_run === false,
    );
    expect(applied.args).toMatchObject({ request: { dry_run: false } });
    await expectNoAxe(page);
  });
});

test("opening a file from the Explorer keeps the bulk-rename and search surfaces reachable", async ({
  page,
}) => {
  await openApp(page);
  await openReadme(page);
  await expect(page.getByRole("region", { name: "Explorer" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Bulk rename" })).toBeEnabled();
});
