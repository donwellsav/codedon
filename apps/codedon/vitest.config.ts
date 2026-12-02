import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";

// Vitest 5 (Vite 8 based) — docs/research/step-6-ui-stack.md §5.5:
// - view-model tests are plain TypeScript (the majority and the fastest);
// - component tests use jsdom + @testing-library/react with `invoke` mocked at the transport
//   boundary (never at the React layer), so the same view-models the app ships are exercised.
export default defineConfig({
  plugins: [react()],
  test: {
    environment: "jsdom",
    globals: false,
    setupFiles: ["./src/test/setup.ts"],
    include: ["src/**/*.test.{ts,tsx}", "tests/**/*.test.{ts,tsx}"],
    exclude: ["e2e/**", "node_modules/**"],
    restoreMocks: true,
    clearMocks: true,
  },
});
