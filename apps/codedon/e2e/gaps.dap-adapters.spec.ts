/**
 * gaps-adapter-install UI gate: Settings → Debug adapters.
 *
 * The production bundle is driven through the E2E command bridge (the same layer every capture
 * uses). The shell-side installer is a **job**, so the "download" is the job's phase sequence the
 * bridge replays — the UI never fetches anything itself, which is one of the properties asserted
 * here. What the tests prove:
 *
 *  - every row shows its pinned version, licence and the consent line (artifact, size, SHA-256,
 *    URL) *before* Install, and an install without consent is refused with an actionable message;
 *  - `lldb-dap` is detection-only: no Install button, the typed `no_standalone_artifact` reason and
 *    the exact manual instruction;
 *  - Install runs as a job (progress + bounded log), the installed row shows the version, path and
 *    digest the installer verified, and Uninstall removes it;
 *  - a digest mismatch is an actionable refusal (never a retry prompt, never an installed row);
 *  - both proxies are axe-clean on the new section.
 */
import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";

import { installBridge, recordedCalls } from "./bridge";

const SHA = "a916e509308dac817732f63ca604a8b93ed29cd16f38a2fa9f0b64ed58e8f51a";

async function openAdapters(
  page: Page,
  mode: "idle" | "installed" | "digest_mismatch",
): Promise<void> {
  await installBridge(page, { dapInstallMode: mode });
  await page.goto("/");
  await page.getByRole("button", { name: "Settings" }).click();
  await expect(page.getByRole("region", { name: "Settings" })).toBeVisible();
  await page.getByRole("tab", { name: "Adapters" }).click();
  await expect(page.getByRole("region", { name: "Debug adapters" })).toBeVisible();
}

async function expectNoAxe(page: Page): Promise<void> {
  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
  expect(results.violations, JSON.stringify(results.violations, null, 2)).toEqual([]);
}

test.describe("Debug adapter install (gaps-adapter-install)", () => {
  test("pins, consents, installs through a job and uninstalls", async ({ page }) => {
    await openAdapters(page, "idle");
    const section = page.getByRole("region", { name: "Debug adapters" });
    await expect(page.getByTestId("dap-adapters-data-dir")).toContainText("dap/adapters");
    await expect(section).toContainText("detected, never bundled");

    // Every advertised row states its pinned version and licence; no row is colour-only.
    const list = page.getByRole("list", { name: "Debug adapters" });
    await expect(list.getByRole("listitem")).toHaveCount(5);
    const codelldb = page.getByRole("listitem", { name: "CodeLLDB adapter" });
    await expect(codelldb).toContainText("1.12.3 · MIT");
    await expect(codelldb).toContainText("Not installed");
    // The consent line names the artifact, size, digest, URL and licence before the button.
    const consent = page.getByTestId("dap-consent-codelldb");
    await expect(consent).toContainText("codelldb-win32-x64.vsix");
    await expect(consent).toContainText("50.9 MB");
    await expect(consent).toContainText(SHA);
    await expect(consent).toContainText(
      "https://github.com/vadimcn/codelldb/releases/download/v1.12.3/",
    );
    await expect(codelldb).toContainText("no administrator");

    // lldb-dap is detection-only: typed reason + the exact manual instruction, and no Install.
    const lldb = page.getByRole("listitem", { name: "LLDB DAP (LLVM) adapter" });
    await expect(lldb).toContainText("Detected, never downloaded");
    await expect(lldb).toContainText("no_standalone_artifact");
    await expect(lldb).toContainText("xcode-select --install");
    await expect(
      lldb.getByRole("button", { name: "Install LLDB DAP (LLVM)", exact: true }),
    ).toHaveCount(0);

    // Install without the explicit consent tick is refused with an actionable message.
    await codelldb.getByRole("button", { name: "Install CodeLLDB" }).click();
    await expect(section.getByRole("alert")).toContainText("Tick the consent line");
    await expect(codelldb).toContainText("Not installed");

    // The consented install is a job: queued, then running with progress and a bounded log.
    await codelldb.getByRole("checkbox").check();
    await codelldb.getByRole("button", { name: "Install CodeLLDB" }).click();
    const job = page.getByTestId("dap-job-codelldb");
    await expect(job.getByRole("status").first()).toContainText("Installing codelldb 1.12.3", {
      timeout: 10_000,
    });
    await expect(job.getByRole("progressbar")).toBeVisible();
    await expect(job.getByRole("list", { name: "Install log for codelldb" })).toContainText(
      "verifying sha256",
    );

    // On success the row shows the version, path and the digest the installer verified.
    const installed = page.getByTestId("dap-installed-codelldb");
    await expect(installed).toContainText("1.12.3", { timeout: 10_000 });
    await expect(installed).toContainText(SHA);
    await expect(installed).toContainText("dap/adapters/codelldb/1.12.3");
    await expect(job.getByRole("status").first()).toContainText("Installed codelldb 1.12.3");
    await expect(codelldb.getByRole("button", { name: "Reinstall CodeLLDB" })).toBeVisible();

    // Uninstall removes it; the row returns to the honest not-installed state.
    await codelldb.getByRole("button", { name: "Uninstall CodeLLDB" }).click();
    await expect(
      page.getByRole("status").filter({ hasText: "Removed the installed CodeLLDB" }),
    ).toBeVisible();
    await expect(codelldb).toContainText("Not installed");
    await expect(codelldb.getByTestId("dap-installed-codelldb")).toHaveCount(0);

    const calls = await recordedCalls(page);
    for (const command of [
      "dap_adapter_list",
      "dap_adapter_install",
      "dap_adapter_job",
      "dap_adapter_remove",
    ]) {
      expect(
        calls.some((call) => call.command === command),
        command,
      ).toBe(true);
    }

    await expectNoAxe(page);
  });

  test("a digest mismatch is an actionable refusal, not a retry prompt", async ({ page }) => {
    await openAdapters(page, "digest_mismatch");
    const codelldb = page.getByRole("listitem", { name: "CodeLLDB adapter" });
    await codelldb.getByRole("checkbox").check();
    await codelldb.getByRole("button", { name: "Install CodeLLDB" }).click();

    const alert = page
      .getByRole("region", { name: "Debug adapters" })
      .getByRole("alert")
      .filter({ hasText: "SHA-256" });
    await expect(alert).toContainText("SHA-256 did not match the committed pin", {
      timeout: 10_000,
    });
    await expect(alert).toContainText("Nothing was extracted");
    await expect(alert).toContainText("not a retry");
    // A refused download never produces an installed row or a digest the user could trust.
    await expect(page.getByTestId("dap-installed-codelldb")).toHaveCount(0);
    await expect(codelldb).toContainText("Not installed");

    await expectNoAxe(page);
  });

  test("an already-installed adapter offers Reinstall and shows its verified digest", async ({
    page,
  }) => {
    await openAdapters(page, "installed");
    const codelldb = page.getByRole("listitem", { name: "CodeLLDB adapter" });
    await expect(codelldb).toContainText("Installed");
    await expect(page.getByTestId("dap-installed-codelldb")).toContainText(SHA);
    await expect(codelldb.getByRole("button", { name: "Reinstall CodeLLDB" })).toBeVisible();
    await expect(codelldb.getByRole("button", { name: "Uninstall CodeLLDB" })).toBeVisible();
  });
});
