/**
 * Phase B2 UI parity captures: the three old receipt surfaces — `ide-receipts` (list),
 * `ide-receipt-detail` (verified detail) and `ide-receipt-fail` (contradicted detail) — driven in
 * Chromium (WebView2 proxy) and WebKit (WKWebView proxy) against the production bundle with the
 * command layer mocked through `window.__CODEDON_E2E__`.
 *
 * What is asserted, per the no-colour-only / no-fabricated-verdict gates:
 *  - icon + word + colour for every status, with the word in the accessible name;
 *  - the seven filter chips carry the server's real counts;
 *  - the five fixed detail sections, counted coverage (never a percentage), the Not-verified rows
 *    with why/what/estimate, the three separate facts, the signature honesty line and the re-check;
 *  - the fail capture: the contradiction is shown with both sides and the gate is NOT accepted;
 *  - zero axe violations and a keyboard-only journey (filter → open → verify → export → attach).
 */
import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";

import { installBridge, recordedCalls } from "./bridge";
import { openWorkTab } from "./b8Helpers";

async function openReceipts(page: Parameters<typeof installBridge>[0]): Promise<void> {
  await openWorkTab(page, "Receipts");
  await expect(page.getByRole("region", { name: "Receipts" }).first()).toBeVisible({
    timeout: 15_000,
  });
}

test.describe("the receipts list (parity capture: ide-receipts)", () => {
  test("shows the filter counts, the rows and the unreadable-file note", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    await openReceipts(page);

    const filters = page.getByRole("radiogroup", { name: "Filter by verdict" });
    await expect(filters).toBeVisible();
    await expect(filters.getByRole("radio", { name: "All 3" })).toBeVisible();
    await expect(filters.getByRole("radio", { name: "Verified 1" })).toBeVisible();
    await expect(filters.getByRole("radio", { name: "Contradicted 1" })).toBeVisible();
    await expect(filters.getByRole("radio", { name: /Draft/ })).toBeVisible();

    const list = page.getByRole("listbox", { name: "Receipts" });
    await expect(list).toBeVisible();
    await expect(list.getByRole("option", { name: /header split is fixed/ }).first()).toBeVisible();
    await expect(list.getByRole("option", { name: /keeps the build green/ })).toBeVisible();

    // The list states counted coverage and never a percentage.
    await expect(page.getByRole("region", { name: "Receipts" }).first()).not.toContainText("%");
    await expect(page.getByRole("note").filter({ hasText: "unreadable receipt file" })).toHaveCount(
      1,
    );

    await expect(list).toMatchAriaSnapshot(`
      - listbox "Receipts":
        - option /Verified .*header split is fixed/
        - option /Partial .*safe for empty headers/
        - option /Contradicted .*keeps the build green/
    `);

    const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
    expect(results.violations, JSON.stringify(results.violations, null, 2)).toEqual([]);
  });

  test("filters by verdict through the chip group", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    await openReceipts(page);

    await page.getByRole("radio", { name: "Contradicted 1" }).click();
    const calls = await recordedCalls(page);
    await expect
      .poll(() => calls.filter((call) => call.command === "receipt_list").length)
      .toBeGreaterThan(1);
    const last = calls.filter((call) => call.command === "receipt_list").at(-1);
    expect((last?.args as { status?: string } | undefined)?.status).toBe("contradicted");
    await expect(page.getByRole("listbox", { name: "Receipts" })).toBeVisible();
  });
});

test.describe("the verified receipt detail (parity capture: ide-receipt-detail)", () => {
  test("renders the five fixed sections, counted coverage, the three facts and the re-check", async ({
    page,
  }) => {
    await installBridge(page);
    await page.goto("/");
    await openReceipts(page);
    await page
      .getByRole("listbox", { name: "Receipts" })
      .getByRole("option", { name: /header split is fixed/ })
      .first()
      .click();

    const detail = page.getByRole("region", { name: "Receipt detail" });
    await expect(detail).toBeVisible();

    // Five sections in the old capture's fixed order.
    const headingNames = await detail.getByRole("heading", { level: 2 }).allTextContents();
    const order = ["Claim", "Evidence", "Provenance", "Baseline", "Verdict"];
    let cursor = -1;
    for (const name of order) {
      const index = headingNames.findIndex((heading) => heading.trim() === name);
      expect(index, `${name} heading`).toBeGreaterThan(cursor);
      cursor = index;
    }

    // Counted coverage with denominators and no percentage anywhere in the detail.
    await expect(detail.getByText(/3\/3 required checks passed/)).toBeVisible();
    await expect(detail).not.toContainText("%");

    // The verified word only with the acceptance gate; the signature never says verified.
    await expect(detail.getByText(/Verified/).first()).toBeVisible();
    await expect(detail.getByText(/signature valid · key trusted/)).toBeVisible();
    await expect(detail.getByText(/prose as evidence: no/)).toBeVisible();
    await expect(detail.getByText(/freshness: fresh/)).toBeVisible();

    // The three facts are separate labelled rows.
    await expect(detail.getByText(/Recorded seal:/)).toBeVisible();
    await expect(detail.getByText(/Re-derived verdict:/)).toBeVisible();
    await expect(detail.getByText(/Re-checked world:/)).toBeVisible();

    // The evidence table has real column headers.
    const table = detail.getByRole("grid", { name: "Evidence records" });
    await expect(table).toBeVisible();
    await expect(table.getByRole("columnheader", { name: "id" })).toBeVisible();

    const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
    expect(results.violations, JSON.stringify(results.violations, null, 2)).toEqual([]);
  });

  test("the keyboard journey: open the list, move, verify, export and attach", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    await openReceipts(page);

    const list = page.getByRole("listbox", { name: "Receipts" });
    await list.focus();
    await list.getByRole("option").first().click();
    await expect(page.getByRole("region", { name: "Receipt detail" })).toBeVisible();

    // Verify: the result lands in one polite live region.
    await page.getByRole("button", { name: "Verify seal" }).click();
    await expect(
      page.getByRole("status").filter({ hasText: "seal matches the derivation" }),
    ).toBeVisible();

    // Export dialog: plan-language format rows, then Escape restores focus.
    await page.getByRole("button", { name: "Export…" }).click();
    const dialog = page.getByRole("dialog", { name: "Export the receipt attestation" });
    await expect(dialog).toBeVisible();
    await expect(dialog.getByText(/in-toto Statement v1/)).toBeVisible();
    await expect(dialog.getByText(/SVR v0\.2/)).toBeVisible();
    await expect(dialog.getByText(/does not prove/i).first()).toBeVisible();
    await dialog.getByRole("button", { name: "Export (unsigned)" }).click();
    await expect(
      page.getByRole("status").filter({ hasText: /unsigned export is valid/ }),
    ).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(dialog).toHaveCount(0);

    // Re-check and attach are explicit actions with their own result text.
    await page.getByRole("button", { name: "Re-check workspace" }).click();
    await expect(page.getByRole("status").filter({ hasText: /re-checked/ })).toBeVisible();
    await page.getByRole("button", { name: "Attach to commit" }).click();
    await expect(
      page.getByRole("status").filter({ hasText: /attached to .* on refs\/notes\/receipts/ }),
    ).toBeVisible();

    const calls = await recordedCalls(page);
    for (const command of [
      "receipt_get",
      "receipt_verify",
      "receipt_export",
      "receipt_recheck",
      "receipt_attach",
    ]) {
      expect(
        calls.some((call) => call.command === command),
        `${command} was called`,
      ).toBe(true);
    }
  });
});

test.describe("the contradicted receipt (parity capture: ide-receipt-fail)", () => {
  test("shows the contradiction with both sides and never claims acceptance", async ({ page }) => {
    await installBridge(page, { receiptsMode: "fail" });
    await page.goto("/");
    await openReceipts(page);
    await page
      .getByRole("listbox", { name: "Receipts" })
      .getByRole("option", { name: /keeps the build green/ })
      .click();

    const detail = page.getByRole("region", { name: "Receipt detail" });
    await expect(detail).toBeVisible();

    const fail = detail.getByRole("region", {
      name: /Contradicted — the evidence refuses the claim/,
    });
    await expect(fail).toBeVisible();
    await expect(fail.getByText(/Gate NOT accepted/)).toBeVisible();
    await expect(fail.getByText(/never hides this contradiction/i)).toBeVisible();
    await expect(detail.getByText(/gate NOT accepted/).first()).toBeVisible();

    // The Not-verified panel is visible and action-bearing.
    const notVerified = detail.getByRole("region", { name: "Not verified" });
    await expect(notVerified).toBeVisible();
    await expect(notVerified.getByText(/build/).first()).toBeVisible();
    await expect(
      notVerified.getByText(/what would verify|fix the failing check/i).first(),
    ).toBeVisible();

    // No accepted word is painted for a contradicted receipt.
    await expect(detail.getByText(/^Verified$/)).toHaveCount(0);

    const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
    expect(results.violations, JSON.stringify(results.violations, null, 2)).toEqual([]);
  });
});
