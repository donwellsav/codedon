import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// Vite 8 (Rolldown) — docs/research/step-6-ui-stack.md §5.1.
//
// `base: './'` keeps every emitted asset URL relative to the webview scheme
// (`tauri://localhost/` on macOS, `http://tauri.localhost/` on Windows; Tauri 2.13 fixed the
// trailing-slash mismatch). `target` is the webview floor, not a browser matrix: WebView2 Evergreen
// on Windows 11 and macOS 15's WebKit — an unsupported syntax becomes a build error instead of a
// runtime `undefined` on the oldest supported engine.
export default defineConfig({
  plugins: [react()],
  base: "./",
  // Tauri prints its own Rust/CLI output; do not wipe it.
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: {
      // `src-tauri` is Rust; watching it only restarts Vite for nothing.
      ignored: ["**/src-tauri/**"],
    },
  },
  build: {
    target: ["chrome124", "safari17.4"],
    outDir: "dist",
    emptyOutDir: true,
    // Uploaded to the crash-symbol store at step 12; never served to the webview.
    sourcemap: "hidden",
    rollupOptions: {
      output: {
        // Keep the initial shell chunk small (the step-7 editor and step-9 terminal are separate
        // chunks). The measured React+RAC shell is 144.1 KiB gzip (research §4.2).
        manualChunks(id) {
          if (!id.includes("node_modules")) {
            return undefined;
          }
          if (
            id.includes("react-aria") ||
            id.includes("react-stately") ||
            id.includes("react-aria-components")
          ) {
            return "vendor-aria";
          }
          if (id.includes("@tanstack")) {
            return "vendor-aria";
          }
          if (id.includes("react-dom") || id.includes("/react/")) {
            return "vendor-react";
          }
          // CodeMirror + Lezer are deliberately NOT forced into one manual chunk: the editor is
          // reached only through the dynamically imported `<Editor>`, and `@codemirror/language-data`
          // loads each grammar as its own dynamic chunk. Collapsing them here would defeat that
          // laziness (research §4.8 rule 5 / G7-12: language packs must be lazy chunks).
          return undefined;
        },
      },
    },
  },
});
