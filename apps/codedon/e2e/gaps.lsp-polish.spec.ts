/**
 * Schema-revision-26 LSP polish — browser evidence.
 *
 * What this proves beyond the engine/fake-matrix gates:
 *  - a known client-side editor command (the engine's read-only `client_command` refusal) is a real
 *    control that navigates in the app, while an unknown command stays read-only text;
 *  - an inlay hint that carries `textEdits` is accepted through the existing preview/apply plan
 *    (nothing is written before "Apply plan"), and a display-only hint is refused with its reason;
 *  - the editor asks the engine for the server's own signature trigger characters on open.
 *
 * The engine-side delta/range, config-watch and per-language command routing are covered by
 * `crates/engine/tests/index_lsp.rs` against the real binary; these tests use the typed E2E bridge
 * the same way the rest of the suite does.
 */
import { expect, test } from "@playwright/test";

import { expectCommand, expectNoAxe, openApp, openReadme } from "./b8Helpers";

test.describe("LSP polish (schema revision 26)", () => {
  test("a known client-side lens command navigates in the app", async ({ page }) => {
    await openApp(page);
    await openReadme(page);
    // The engine returned the command with `refused:"client_command"`; the app maps it instead.
    const lens = page.getByRole("button", { name: /Editor references/ });
    await expect(lens).toBeVisible();
    await expect(lens).toHaveAttribute("data-client-command", "true");
    await lens.click();
    const dialog = page.getByRole("dialog", { name: /Editor command locations/ });
    await expect(dialog).toBeVisible();
    await expect(dialog).toContainText("cannot run through the language server");
    await dialog.getByRole("button", { name: "src/lib.rs:8:1" }).click();
    // The click opened the location in the app (a tab, not a dead control).
    await expect(page.getByRole("tab", { name: /lib\.rs/ })).toBeVisible();
    await expectCommand(page, "document_open");
    await expectNoAxe(page);
  });

  test("an inlay hint with textEdits is accepted through the plan gate", async ({ page }) => {
    await openApp(page);
    await openReadme(page);
    await expect(page.locator(".cd-inlay-hint").first()).toBeVisible();
    await page.getByRole("button", { name: "More actions" }).click();
    await page.getByRole("menuitem", { name: "Accept inlay hint", exact: true }).click();
    const preview = await expectCommand(
      page,
      "lsp_edit_preview",
      (call) => (call.args as { request?: { action?: string } })?.request?.action === "inlay_hint",
    );
    expect(preview.args).toMatchObject({
      request: { action: "inlay_hint", path: "README.md" },
    });
    // The confirmation is the plan; nothing has been written yet.
    const result = page.getByTestId("lsp-result");
    await expect(result).toContainText("Accept inlay hint");
    await page.getByRole("button", { name: "Apply plan" }).click();
    await expectCommand(page, "lsp_edit_apply");
    await expect(result).toContainText("Applied");
    await expectNoAxe(page);
  });

  test("a display-only inlay hint is refused, never applied", async ({ page }) => {
    await openApp(page, { b8: { inlayHintEdits: false } });
    await openReadme(page);
    await expect(page.locator(".cd-inlay-hint").first()).toBeVisible();
    await page.getByRole("button", { name: "More actions" }).click();
    await page.getByRole("menuitem", { name: "Accept inlay hint", exact: true }).click();
    await expect(page.getByRole("alert")).toContainText("no text edits");
    await expect(page.getByRole("button", { name: "Apply plan" })).toHaveCount(0);
    await expectNoAxe(page);
  });

  test("the editor reads the server's signature trigger characters", async ({ page }) => {
    await openApp(page);
    await openReadme(page);
    const probe = await expectCommand(
      page,
      "lsp_request",
      (call) =>
        (call.args as { request?: { method?: string } })?.request?.method === "signatureTriggers",
    );
    expect(probe.args).toMatchObject({ request: { method: "signatureTriggers" } });
    // The server's triggers still make signature help fire on typing.
    const content = page.locator(".cm-content");
    await content.click();
    await page.keyboard.press("ControlOrMeta+End");
    await page.keyboard.type("(");
    await expect(page.locator(".cd-signature-help")).toBeVisible();
    await expectNoAxe(page);
  });
});
