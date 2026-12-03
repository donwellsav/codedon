/**
 * Playwright configuration — the browser-level evidence layer (research §5.5, §8.2).
 *
 * Two projects, one suite:
 *  - **chromium**: the WebView2 proxy (Windows ships Chromium);
 *  - **webkit**: the WKWebView proxy (macOS ships WebKit). It is a proxy, not WKWebView — the real
 *    app is exercised by the launch smoke and (step 12) WDIO, and `docs/scaffold-step6-evidence.md`
 *    says exactly that.
 *
 * The suite drives the production Vite build (`vite build` + `vite preview`) and injects the command
 * layer through `page.addInitScript` (the `window.__CODEDON_E2E__` bridge in
 * `src/lib/api/transport.ts`). No fixture ever enters the bundle.
 */
import { defineConfig, devices } from "@playwright/test";

const PORT = 4173;

export default defineConfig({
  testDir: "./e2e",
  fullyParallel: true,
  // Phase B2 adds a 10-test receipt capture pair. On this host the default worker count (one per
  // core, two projects) oversubscribes WebKit under parallel load and produced IME/palette flakes;
  // a bounded pool keeps the same suite deterministic. It is a test-infrastructure setting only.
  workers: 4,
  forbidOnly: !!process.env.CI,
  // The browser proxies occasionally flake under parallel load (WebKit IME/agent panels on this
  // host, recorded since B2). One retry is test-infrastructure only; every failure still surfaces
  // in the report when it is deterministic.
  retries: 1,
  reporter: process.env.CI ? [["list"], ["html", { open: "never" }]] : "list",
  use: {
    baseURL: `http://127.0.0.1:${PORT}`,
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
  },
  projects: [
    {
      name: "chromium",
      use: {
        ...devices["Desktop Chrome"],
        // The full Chromium build (not the headless shell): it exposes the experimental CDP IME
        // domain the IME gate needs (`Input.imeSetComposition`/`imeCommitComposition`), and it is
        // closer to WebView2 than the shell build.
        channel: "chromium",
      },
    },
    { name: "webkit", use: { ...devices["Desktop Safari"] } },
  ],
  webServer: {
    command: "pnpm build && pnpm preview --port 4173 --strictPort --host 127.0.0.1",
    url: `http://127.0.0.1:${PORT}`,
    reuseExistingServer: !process.env.CI,
    timeout: 120_000,
  },
});
