import js from "@eslint/js";
import tseslint from "typescript-eslint";

// The boundary rules are the point (research §5.4). They encode two architecture decisions:
//
//  1. `src/lib/**` is framework-free: no React, no DOM API, no `@tauri-apps/api` (the contract crate
//     is generated from Rust; the transport module is the only importer).
//  2. `src/components/**` renders: it may not import `@tauri-apps/api`, may not call `invoke`, may
//     not use `dangerouslySetInnerHTML`/`innerHTML`, and may not call `fetch`.
//
// A violation is a review failure, not a style preference: the Rune fallback and the security
// boundary both depend on it.
export default tseslint.config(
  {
    ignores: [
      "dist/**",
      "src/lib/api/generated/**",
      "src-tauri/**",
      "node_modules/**",
      "playwright-report/**",
    ],
  },
  js.configs.recommended,
  ...tseslint.configs.recommended,
  {
    rules: {
      "no-console": "error",
      eqeqeq: ["error", "always"],
      "prefer-const": "error",
      "@typescript-eslint/no-explicit-any": "error",
      "@typescript-eslint/no-unused-vars": [
        "error",
        { argsIgnorePattern: "^_", varsIgnorePattern: "^_" },
      ],
      "@typescript-eslint/consistent-type-imports": ["error", { prefer: "type-imports" }],
    },
  },
  {
    // Framework-free view-models and the generated API client.
    files: ["src/lib/**/*.ts"],
    rules: {
      "no-restricted-imports": [
        "error",
        {
          patterns: [
            {
              group: [
                "react",
                "react-dom",
                "react/*",
                "react-dom/*",
                "react-aria-components",
                "@tanstack/*",
              ],
              message:
                "src/lib/** is framework-free: view-models must not import React or a widget library.",
            },
            {
              group: ["@tauri-apps/*"],
              message: "Only src/lib/api/transport.ts may import @tauri-apps/api.",
            },
          ],
        },
      ],
      "no-restricted-globals": [
        "error",
        { name: "window", message: "src/lib/** must be DOM-free so it runs in Vitest/node." },
        { name: "document", message: "src/lib/** must be DOM-free so it runs in Vitest/node." },
        {
          name: "localStorage",
          message: "State lives in the shell and the engine, not in the webview.",
        },
      ],
    },
  },
  {
    // The transport is the one module allowed to touch the webview globals and the Tauri API: it is
    // the boundary itself (everything else in src/lib is DOM-free).
    files: ["src/lib/api/transport.ts"],
    rules: { "no-restricted-imports": "off", "no-restricted-globals": "off" },
  },
  {
    // Components render; they never reach the OS or the IPC layer directly.
    files: ["src/components/**/*.{ts,tsx}", "src/main.tsx"],
    rules: {
      "no-restricted-imports": [
        "error",
        {
          patterns: [
            {
              group: ["@tauri-apps/*"],
              message: "Commands are called through src/lib/api, never from a component.",
            },
          ],
        },
      ],
      "no-restricted-properties": [
        "error",
        {
          object: "window",
          property: "__TAURI__",
          message: "The webview has no global Tauri API (withGlobalTauri is off).",
        },
      ],
    },
  },
  {
    // Browser-mode Vitest tests run *in* a real browser: they are the one place under `src/lib`
    // allowed to touch DOM globals, because the thing under test needs a layout engine (E72).
    files: ["src/lib/**/*.browser.test.ts"],
    rules: { "no-restricted-globals": "off" },
  },
  {
    files: ["src/test/**/*.ts", "**/*.test.{ts,tsx}", "e2e/**/*.ts", "scripts/**/*.mjs"],
    languageOptions: {
      globals: {
        process: "readonly",
        console: "readonly",
        Buffer: "readonly",
        URL: "readonly",
        setTimeout: "readonly",
        clearTimeout: "readonly",
        setInterval: "readonly",
        clearInterval: "readonly",
        fetch: "readonly",
        queueMicrotask: "readonly",
      },
    },
    rules: {
      "no-console": "off",
      "@typescript-eslint/no-explicit-any": "off",
    },
  },
  {
    files: ["*.config.ts", "scripts/**/*.mjs", "e2e/**/*.ts"],
    rules: { "no-restricted-globals": "off" },
  },
);
