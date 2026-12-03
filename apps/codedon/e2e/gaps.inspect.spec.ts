/**
 * Schema revision 22 — the Inspect activity browser evidence (Chromium = WebView2, WebKit = WKWebView
 * proxy).
 *
 * The real bundle runs against the typed E2E bridge: the window inventory, the bounded accessibility
 * tree, the screenshot with element overlays, the semantic actions (Invoke/SetValue), the tier-T2
 * consent gate, the action log and the typed unavailable state. Assertions are on semantics
 * (roles/labels/aria), not pixels; axe runs on the full surface; one keyboard journey proves the tree
 * is operable without a mouse.
 */
import { expect, test } from "@playwright/test";

import { expectNoAxe, openApp } from "./b8Helpers";

async function goInspect(page: Parameters<typeof openApp>[0]): Promise<void> {
  await page
    .getByRole("navigation", { name: "Primary" })
    .getByRole("button", { name: "Inspect" })
    .click();
  await expect(page.getByRole("region", { name: "Inspect" })).toBeVisible();
}

test.describe("Inspect (schema revision 22)", () => {
  test("lists windows, snapshots the tree and draws the screenshot overlays", async ({ page }) => {
    await openApp(page);
    await goInspect(page);

    // The driver is the deterministic fake in the e2e bridge; the view says so instead of
    // pretending it observes the real desktop.
    await expect(page.getByText(/deterministic/)).toBeVisible();
    await expect(page.getByText(/fake driver/)).toBeVisible();

    const rail = page.getByRole("complementary", { name: "Windows" });
    await expect(rail.getByRole("button", { name: /fakeapp\.exe/ })).toBeVisible();
    // A password-manager window is listed with its refusal and cannot be selected.
    const vault = rail.getByRole("button", { name: /KeePass/ });
    await expect(vault).toBeVisible();
    await expect(vault).toBeDisabled();

    await rail.getByRole("button", { name: /fakeapp\.exe/ }).click();
    const tree = page.getByRole("tree", { name: "Accessibility tree" });
    await expect(tree).toBeVisible();
    await expect(tree.getByRole("treeitem").first()).toContainText("window");
    await expect(tree.getByRole("treeitem", { name: /Run test action/ })).toBeVisible();

    // The screenshot preview and at least one element overlay are drawn from the tree bounds.
    const screenshot = page.getByRole("img", { name: /Screenshot of fakeapp\.exe/ });
    await expect(screenshot).toBeVisible();
    await expect(page.locator(".cd-inspect-box").first()).toBeVisible();

    // The size + digest line comes from the engine response.
    await expect(page.getByText(/480×320 · sha256/)).toBeVisible();

    await expectNoAxe(page);
  });

  test("SetValue runs through the action route and the action log records it", async ({ page }) => {
    await openApp(page);
    await goInspect(page);
    await page.getByRole("button", { name: /fakeapp\.exe/ }).click();

    const tree = page.getByRole("tree", { name: "Accessibility tree" });
    await tree.getByRole("treeitem", { name: /Name/ }).click();
    const actions = page.getByRole("region", { name: "Element actions" });
    await expect(actions.getByRole("button", { name: "SetValue" })).toBeVisible();
    await actions.getByRole("textbox", { name: "SetValue value" }).fill("Ada");
    await actions.getByRole("button", { name: "SetValue" }).click();

    // The last receipt is the engine's evidence, and the re-read tree shows the new value.
    await expect(page.getByRole("region", { name: "Last receipt" })).toContainText("set_value");
    await expect(page.getByRole("region", { name: "Last receipt" })).toContainText("verified");
    await expect(tree.getByRole("treeitem", { name: /Name/ })).toContainText("Ada");

    const audit = page.getByRole("region", { name: "Action log" });
    await expect(audit.getByRole("table")).toContainText("set_value");
    await expect(audit.getByRole("table")).toContainText("yes");

    await expectNoAxe(page);
  });

  test("Invoke updates the tree and the receipt", async ({ page }) => {
    await openApp(page);
    await goInspect(page);
    await page.getByRole("button", { name: /fakeapp\.exe/ }).click();
    const tree = page.getByRole("tree", { name: "Accessibility tree" });
    await tree.getByRole("treeitem", { name: /Run test action/ }).click();
    await page
      .getByRole("region", { name: "Element actions" })
      .getByRole("button", { name: "invoke" })
      .click();
    await expect(page.getByRole("region", { name: "Last receipt" })).toContainText("invoke");
    await expect(tree.getByRole("treeitem", { name: /clicked 1/ })).toBeVisible();
  });

  test("tier T2 input is gated by explicit consent", async ({ page }) => {
    await openApp(page);
    await goInspect(page);
    await page.getByRole("button", { name: /fakeapp\.exe/ }).click();

    const actions = page.getByRole("region", { name: "Element actions" });
    const typeButton = actions.getByRole("button", { name: "Type text" });
    await expect(typeButton).toBeDisabled();
    await actions.getByRole("textbox", { name: "Text to type" }).fill("hello");
    await expect(typeButton).toBeDisabled();

    await actions.getByText(/I understand this sends real keyboard input/).click();
    await expect(actions.getByRole("checkbox", { name: /I understand/ })).toBeChecked();
    await expect(typeButton).toBeEnabled();
    await typeButton.click();
    const receipt = page.getByRole("region", { name: "Last receipt" });
    await expect(receipt).toContainText("t2");
    await expect(receipt).toContainText("type");

    // The key chord is parsed before the call: a system shortcut is an inline refusal.
    await actions.getByRole("textbox", { name: "Key chord" }).fill("Alt+F4");
    await actions.getByRole("button", { name: "Press keys" }).click();
    await expect(page.getByRole("alert")).toContainText("system shortcut");

    await actions.getByRole("textbox", { name: "Key chord" }).fill("Ctrl+Shift+Enter");
    await actions.getByRole("button", { name: "Press keys" }).click();
    await expect(receipt).toContainText("key");
  });

  test("the accessibility tree is operable from the keyboard", async ({ page }) => {
    await openApp(page);
    await goInspect(page);
    await page.getByRole("button", { name: /fakeapp\.exe/ }).click();
    const tree = page.getByRole("tree", { name: "Accessibility tree" });
    const root = tree.getByRole("treeitem").first();
    await root.focus();
    await expect(tree.getByRole("treeitem")).toHaveCount(5);
    await page.keyboard.press("ArrowLeft");
    await expect(tree.getByRole("treeitem")).toHaveCount(1);
    await page.keyboard.press("ArrowRight");
    await expect(tree.getByRole("treeitem")).toHaveCount(5);
    // Enter selects the focused element, which reveals its actions.
    await tree.getByRole("treeitem", { name: /Run test action/ }).focus();
    await page.keyboard.press("Enter");
    await expect(
      page.getByRole("region", { name: "Element actions" }).getByRole("button", { name: "invoke" }),
    ).toBeVisible();
  });

  test("an unavailable driver renders the typed unsupported state", async ({ page }) => {
    await openApp(page, { computer: { mode: "unavailable" } });
    await goInspect(page);
    await expect(page.getByRole("region", { name: "Computer use unavailable" })).toContainText(
      "unavailable on this platform",
    );
    await expect(page.getByText(/macOS returns a typed unsupported/)).toBeVisible();
    // No window inventory is fabricated when the driver is unavailable.
    await expect(page.getByRole("button", { name: /fakeapp\.exe/ })).toHaveCount(0);
    await expectNoAxe(page);
  });
});
