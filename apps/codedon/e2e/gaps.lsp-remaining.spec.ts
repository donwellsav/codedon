/**
 * Schema revision 23 LSP close-out — browser evidence.
 *
 * What this proves beyond the fake-matrix/unit gates:
 *  - code lenses render as real, keyboard-focusable buttons; a mutating command asks for
 *    confirmation and its workspace edit is a preview plan, never an implicit write;
 *  - signature help triggers on `(` / `,`, shows every overload and the active parameter, cycles with
 *    the keyboard and closes with Escape;
 *  - pull diagnostics merge with the push stream in the Problems panel;
 *  - the Settings language-server table writes to the per-workspace layer when that scope is chosen.
 *
 * The committed captures (`docs/evidence/gaps-lsp-remaining/*.png`) are Chromium only, the same rule
 * as the other capture suites.
 */
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { expect, test } from "@playwright/test";

import { expectCommand, expectNoAxe, openApp, openReadme } from "./b8Helpers";

const CAPTURE_DIR = join(
  import.meta.dirname,
  "..",
  "..",
  "..",
  "docs",
  "evidence",
  "gaps-lsp-remaining",
);

const pullDiagnostics = [
  {
    line: 2,
    character: 0,
    endLine: 2,
    endCharacter: 5,
    severity: 1,
    source: "rust-analyzer",
    code: "E0308",
    message: "pulled: mismatched types",
  },
];

test.describe("LSP remaining (schema revision 23)", () => {
  test("code lenses are keyboard-focusable and mutating commands are confirmed", async ({
    page,
  }) => {
    await openApp(page);
    await openReadme(page);

    const lens = page.getByRole("button", { name: "2 references", exact: true });
    await expect(lens).toBeVisible();
    await lens.focus();
    await page.keyboard.press("Enter");
    const run = await expectCommand(page, "lsp_execute_command");
    expect(run.args).toMatchObject({
      request: { command: "rust-analyzer.showReferences" },
    });
    await expect(page.getByTestId("code-lens-status")).toContainText("Ran");
    // A lens whose command the bridge did not resolve is read-only text, not a dead control.
    await expect(page.locator(".cd-code-lens-readonly")).toContainText("Unresolved code lens");

    // The mutating lens opens the confirmation dialog (role=alertdialog, labelled).
    const mutating = page.getByRole("button", { name: /Rename this/ });
    await mutating.click();
    const dialog = page.getByRole("alertdialog", { name: /Confirm code lens command/ });
    await expect(dialog).toBeVisible();
    await page.getByRole("button", { name: "Run command" }).click();
    const confirmed = await expectCommand(page, "lsp_execute_command");
    expect(confirmed.args).toMatchObject({
      request: { command: "rust-analyzer.rename", confirm: "run" },
    });
    // The command's edit is a preview: nothing is applied until the plan is accepted.
    const plan = page.getByRole("dialog", { name: /Code lens edit preview/ });
    await expect(plan).toBeVisible();
    await page.getByRole("button", { name: "Cancel" }).click();
    await expectNoAxe(page);
  });

  test("a debug lens starts a durable build job and then reports its DAP session", async ({
    page,
  }) => {
    await openApp(page);
    await openReadme(page);

    // The Debug lens is a real focusable button whose tooltip names the action class.
    const debug = page.locator('.cd-code-lens-button[data-action="debug"]');
    await expect(debug).toBeVisible();
    await expect(debug).toHaveAttribute("data-command", "rust-analyzer.debugSingle");
    await expect(debug).toHaveAttribute("aria-label", /starts a debug session/);
    // Keyboard activation, not just a mouse click.
    await debug.focus();
    await page.keyboard.press("Enter");

    const dialog = page.getByRole("alertdialog", { name: /Confirm code lens command/ });
    await expect(dialog).toBeVisible();
    await expect(dialog).toContainText("Build and debug?");
    // The confirmation previews the bounded cargo build, not a vague promise.
    await expect(page.getByTestId("code-lens-debug-argv")).toContainText("cargo test");
    await expect(page.getByTestId("code-lens-debug-argv")).toContainText("--message-format=json");
    await expect(page.getByTestId("code-lens-debug-args")).toContainText("reads_markdown");

    // Nothing is built or launched before the confirmation click.
    await page.getByRole("button", { name: "Build and debug" }).click();
    // Schema revision 44: the start route returns immediately with the durable build job (202).
    const started = await expectCommand(page, "lsp_debug_lens_start");
    expect(started.args).toMatchObject({
      request: { confirm: "debug", arguments: expect.any(Array) },
    });
    const banner = page.getByTestId("code-lens-debug");
    await expect(banner).toContainText("build job job-");
    // While the build is queued/running the banner offers Cancel (it never blocks the webview).
    await expect(page.getByTestId("code-lens-debug-cancel")).toBeVisible();

    // The engine's status mapping eventually starts the real DAP session and the poll reports it.
    const status = await expectCommand(page, "lsp_debug_lens_status");
    expect(status.args).toMatchObject({ id: expect.stringMatching(/^job-/) });
    await expect(banner).toContainText("debug session dap_", { timeout: 10_000 });
    await expect(banner).toContainText("codelldb");
    await expect(banner.getByRole("button", { name: "Open Debug" })).toBeVisible();
    await expect(page.getByTestId("code-lens-debug-cancel")).toHaveCount(0);
    await expectNoAxe(page);
  });

  test("a running debug build can be cancelled and starts no session", async ({ page }) => {
    await openApp(page);
    await openReadme(page);

    await page.locator('.cd-code-lens-button[data-action="debug"]').click();
    await page.getByRole("button", { name: "Build and debug" }).click();
    await expectCommand(page, "lsp_debug_lens_start");
    const banner = page.getByTestId("code-lens-debug");
    await expect(banner).toContainText("build job job-");
    const cancel = page.getByTestId("code-lens-debug-cancel");
    await expect(cancel).toBeVisible();

    // Cancel goes through the existing durable job route, never a client-side abort.
    await cancel.click();
    const cancelled = await expectCommand(page, "job_cancel");
    expect(cancelled.args).toMatchObject({ id: expect.stringMatching(/^job-/) });
    await expect(banner).toContainText("cancelled", { timeout: 10_000 });
    await expect(banner).not.toContainText("debug session dap_");
    await expect(page.getByTestId("code-lens-debug-cancel")).toHaveCount(0);
    await expectNoAxe(page);
  });

  test("an update-test lens warns, requires its own token and starts a job", async ({ page }) => {
    await openApp(page);
    await openReadme(page);

    const update = page.locator('.cd-code-lens-button[data-action="update-test"]');
    await expect(update).toBeVisible();
    await expect(update).toHaveAttribute("aria-label", /rewrites test snapshots/);
    await update.click();

    const dialog = page.getByRole("alertdialog", { name: /Confirm code lens command/ });
    await expect(dialog).toBeVisible();
    await expect(dialog).toContainText("Update test snapshots?");
    await expect(page.getByTestId("code-lens-update-argv")).toContainText("cargo test");
    await expect(page.getByTestId("code-lens-update-env")).toHaveText("UPDATE_EXPECT");
    await page.getByRole("button", { name: "Update snapshots" }).click();
    const started = await expectCommand(
      page,
      "lsp_execute_command",
      (call) =>
        (call.args as { request?: { confirm?: string } }).request?.confirm === "update-test",
    );
    expect(started.args).toMatchObject({
      request: {
        command: "rust-analyzer.runSingle",
        confirm: "update-test",
      },
    });
    await expect(page.getByTestId("code-lens-status")).toContainText("snapshot update");
    await expect(page.getByTestId("code-lens-job")).toContainText("snapshot update");
    await expectNoAxe(page);
  });

  test("signature help triggers on typing, shows overloads and closes with Escape", async ({
    page,
  }) => {
    await openApp(page);
    await openReadme(page);
    const content = page.locator(".cm-content");
    await content.click();
    await page.keyboard.press("ControlOrMeta+End");
    await page.keyboard.type("(");
    const panel = page.locator(".cd-signature-help");
    await expect(panel).toBeVisible();
    await expect(panel).toContainText("Signature 1 of 2");
    await expect(panel).toContainText("greet(name: string) -> string");
    const active = panel.locator(".cd-signature-parameter-active");
    await expect(active).toContainText("excited: bool");
    await expect(page.locator(".cm-content")).toBeFocused();
    await page.keyboard.press("Alt+ArrowDown");
    await expect(panel).toContainText("Signature 2 of 2");
    await page.keyboard.press("Escape");
    await expect(panel).toHaveCount(0);
    const signature = await expectCommand(page, "lsp_request");
    expect(signature.args).toMatchObject({ request: { method: "signature" } });
    await expectNoAxe(page);
  });

  test("pull diagnostics merge with the push stream in Problems", async ({ page }) => {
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
                code: "pushed",
                message: "pushed diagnostic",
              },
            ],
          },
        ],
        pullDiagnostics,
      },
    });
    await openReadme(page);
    await expectCommand(page, "lsp_pull_diagnostics");
    await page
      .getByRole("navigation", { name: "Primary" })
      .getByRole("button", { name: "Problems" })
      .click();
    const problems = page.getByRole("region", { name: "Problems" });
    await expect(problems).toBeVisible();
    await expect(page.getByRole("button", { name: /README\.md:1:1/ })).toBeVisible();
    await expect(page.getByRole("button", { name: /README\.md:3:1/ })).toBeVisible();
    await expect(page.getByTestId("problems-counts")).toContainText("2 LSP");
    await expectNoAxe(page);
  });

  test("Settings writes language-server changes to the workspace layer", async ({ page }) => {
    await openApp(page);
    await page.getByRole("button", { name: "Settings" }).click();
    await page.getByRole("tab", { name: "Language servers" }).click();
    const section = page.getByRole("region", { name: "Language servers" });
    await expect(section).toBeVisible();
    await expect(section.getByTestId("lsp-workspace-layer")).toContainText("not written yet");
    await section.getByRole("button", { name: "This workspace" }).click();
    const toggle = section.getByRole("switch", { name: "Enable rust-analyzer" });
    await toggle.focus();
    await page.keyboard.press("Space");
    const change = await expectCommand(page, "lsp_config_set");
    expect(change.args).toMatchObject({
      request: { scope: "workspace", servers: [{ id: "rust-analyzer", enabled: false }] },
    });
    await expect(section.getByTestId("lsp-workspace-layer")).toContainText(".codedon/lsp.json");
    await expect(section.getByTestId("lsp-source-rust-analyzer")).toContainText("workspace");
    await expectNoAxe(page);
  });
});

test.describe("LSP remaining captures", () => {
  test.beforeEach(({ browserName }, testInfo) => {
    void browserName;
    test.skip(testInfo.project.name !== "chromium", "the committed captures are the Chromium set");
  });

  async function capture(page: Parameters<typeof openApp>[0], name: string): Promise<void> {
    mkdirSync(CAPTURE_DIR, { recursive: true });
    await page.screenshot({ path: join(CAPTURE_DIR, `${name}.png`), fullPage: true });
    const aria = await page.locator("body").ariaSnapshot();
    writeFileSync(join(CAPTURE_DIR, `${name}.aria.txt`), `${aria}\n`, "utf8");
  }

  test("ide-lsp-code-lens: rendered lenses with the mutating confirmation", async ({ page }) => {
    await openApp(page);
    await openReadme(page);
    await expect(page.getByRole("button", { name: "2 references", exact: true })).toBeVisible();
    await page.getByRole("button", { name: /Rename this/ }).click();
    await expect(
      page.getByRole("alertdialog", { name: /Confirm code lens command/ }),
    ).toBeVisible();
    await capture(page, "ide-lsp-code-lens");
  });

  test("ide-lsp-signature-help: overloads with the active parameter", async ({ page }) => {
    await openApp(page);
    await openReadme(page);
    const content = page.locator(".cm-content");
    await content.click();
    await page.keyboard.press("ControlOrMeta+End");
    await page.keyboard.type("(");
    await expect(page.locator(".cd-signature-help")).toBeVisible();
    await capture(page, "ide-lsp-signature-help");
  });
});
