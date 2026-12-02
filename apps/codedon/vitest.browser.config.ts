/**
 * Vitest browser mode: the only environment where CodeMirror 6 **view** code can be tested.
 *
 * jsdom has no layout engine (`getBoundingClientRect`/`getClientRects` return zeros), and CM6's
 * viewport, measurement phase, `coordsAtPos` and scroll logic are geometry (research E72). State and
 * view-model tests stay in the node suite; the extension/view tests here run in a real Chromium and a
 * real WebKit, the same two engines the product ships on (WebView2 / WKWebView).
 */
import { defineConfig } from "vitest/config";
import { playwright } from "@vitest/browser-playwright";

export default defineConfig({
  test: {
    include: ["src/**/*.browser.test.{ts,tsx}"],
    exclude: ["e2e/**", "node_modules/**"],
    browser: {
      enabled: true,
      headless: true,
      provider: playwright(),
      instances: [{ browser: "chromium" }, { browser: "webkit" }],
      screenshotFailures: false,
    },
  },
});
