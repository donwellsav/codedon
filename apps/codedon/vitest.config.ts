import { resolve } from "node:path";
import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";

// Vitest 5 (Vite 8 based) — docs/research/step-6-ui-stack.md §5.5:
// - view-model tests are plain TypeScript (the majority and the fastest);
// - component tests use jsdom + @testing-library/react with `invoke` mocked at the transport
//   boundary (never at the React layer), so the same view-models the app ships are exercised.
export default defineConfig({
  // Phase B6 imports the repository's THIRD_PARTY documents with `?raw` from outside the app root
  // (the licences dialog). Vite's dev server (Vitest) needs the repo root on the fs allow-list;
  // the production build already bundles them.
  server: {
    fs: {
      allow: [resolve(__dirname, "..", ".."), resolve(__dirname, ".")],
    },
  },
  plugins: [react()],
  test: {
    environment: "jsdom",
    globals: false,
    setupFiles: ["./src/test/setup.ts"],
    include: ["src/**/*.test.{ts,tsx}", "tests/**/*.test.{ts,tsx}"],
    // Browser-mode tests need a layout engine and run under `vitest.browser.config.ts` (E72).
    exclude: ["e2e/**", "node_modules/**", "src/**/*.browser.test.{ts,tsx}"],
    restoreMocks: true,
    clearMocks: true,
  },
});
