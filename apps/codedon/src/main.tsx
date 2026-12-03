/**
 * The webview bootstrap. It mounts the shell, starts the view-model, counts CSP violations and tells
 * the Rust side the UI is real (`app_ready` → the window is shown, and the launch smoke records the
 * proof).
 *
 * There is no product logic here: state lives in `src/lib/model/**`, commands in `src/lib/api/**`,
 * rendering in `src/components/**`.
 */
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

import "./styles/tokens.css";
import "./styles/global.css";

import { AppShell } from "./components/AppShell";
import { ShellProvider } from "./components/useShell";
import { createCommandClient } from "./lib/api/commands";
import { createDefaultTransport } from "./lib/api/transport";
import { createShellController } from "./lib/model/shellController";

/** CSP violations observed since boot (the packaged-build gate is "zero"). */
const cspViolations: string[] = [];
document.addEventListener("securitypolicyviolation", (event) => {
  cspViolations.push(`${event.violatedDirective} ${event.blockedURI}`);
});

const startedAt = performance.now();
const transport = createDefaultTransport();
const client = createCommandClient(transport);
const controller = createShellController({ client, transport });

const container = document.getElementById("root");
if (container === null) {
  throw new Error("the shell root element (#root) is missing from index.html");
}

createRoot(container).render(
  <StrictMode>
    <ShellProvider controller={controller} client={client}>
      <AppShell />
    </ShellProvider>
  </StrictMode>,
);

controller.start();

/**
 * Report the mount to the shell. Two animation frames wait for the first paint, so the report means
 * "the shell is on screen", not "React ran". A rejection means there is no shell (a plain browser):
 * the UI already says "no shell" in the status bar, so this is deliberately silent.
 */
const reportReady = (): void => {
  const status = controller.store.getState().engine.status;
  void client
    .appReady({
      rendered: true,
      cspViolations: cspViolations.length,
      renderMs: Math.round(performance.now() - startedAt),
      engineState: status?.state ?? "unknown",
      theme: document.documentElement.dataset.theme ?? "dark",
      viewportWidth: window.innerWidth,
      viewportHeight: window.innerHeight,
      userAgent: navigator.userAgent,
    })
    .catch(() => {
      // No desktop shell: the status bar shows "no shell" and the engine banner explains it.
    });
};

requestAnimationFrame(() => {
  requestAnimationFrame(reportReady);
});
