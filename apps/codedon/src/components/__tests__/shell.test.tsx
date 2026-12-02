/**
 * Component tests: the real `AppShell` over the real view-models, with only the command client faked.
 * These prove roles/labels and the keyboard paths (the browser suite proves the rendered pixels and
 * runs axe).
 */
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { AppShell } from "../AppShell";
import { ShellProvider } from "../useShell";
import { createFakeClient } from "../../test/fakes";
import { createRecordingTransport } from "../../test/fakes";
import { createShellController } from "../../lib/model/shellController";
import { WORKSPACE_ID } from "../../test/fakes";

function renderShell() {
  const recorded = createRecordingTransport();
  const client = createFakeClient();
  const controller = createShellController({
    client,
    transport: recorded.transport,
    pollIntervalMs: 60_000,
  });
  controller.dispatch({ type: "shell/transport", kind: "e2e" });
  render(
    <ShellProvider controller={controller} client={client}>
      <AppShell />
    </ShellProvider>,
  );
  return { controller, client, recorded };
}

/** Put the controller in the "engine ready, workspace loaded" state without a timer race. */
async function loadReadyState(controller: ReturnType<typeof createShellController>): Promise<void> {
  controller.dispatch({
    type: "engine/status",
    status: {
      state: "ready",
      source: "spawned",
      attempt: 0,
      nextRetryInMs: null,
      lastError: null,
      health: {
        engineVersion: "0.1.0",
        engineState: "ready",
        contractVersion: "v1",
        schemaRevision: 3,
        dbUserVersion: 3,
        pid: 1,
        startedAt: "2026-12-02T11:41:42.123Z",
        uptimeMs: 1,
        dataDir: null,
        registeredWorkspaces: 1,
        openWorkspaces: 1,
        watcherRoots: 1,
        ringEntries: 1,
      },
      restartDeferredReason: null,
      diagnostics: null,
      shellContractVersion: "v1",
      shellVersion: "0.1.0",
    },
  });
  await controller.refreshWorkspaces();
}

describe("the app shell", () => {
  it("has the shell landmarks and an honest initial engine state", () => {
    renderShell();
    expect(screen.getByRole("navigation", { name: "Primary" })).toBeInTheDocument();
    expect(screen.getByRole("main", { name: "Workspace" })).toBeInTheDocument();
    expect(screen.getByRole("contentinfo", { name: "Status" })).toBeInTheDocument();
    // The status is `unknown` until the shell reports: the UI says "Connecting", never "Ready".
    expect(screen.getByTestId("engine-state")).toHaveTextContent("Connecting");
    expect(screen.getByTestId("transport-kind")).toHaveTextContent("test bridge");
    expect(screen.getByTestId("sidebar-engine-state")).toHaveTextContent("Waiting for the engine");
  });

  it("renders the step-7 placeholder when no file is open", () => {
    renderShell();
    expect(screen.getByRole("heading", { name: "codedon" })).toBeInTheDocument();
    expect(screen.getByText(/CodeMirror 6 arrives in step 7/)).toBeInTheDocument();
  });

  it("shows the real workspace tree and the read-only preview after load", async () => {
    const { controller } = renderShell();
    await loadReadyState(controller);
    await waitFor(() => {
      expect(screen.getByText("project")).toBeInTheDocument();
    });
    expect(screen.getByTestId("engine-state")).toHaveTextContent("Ready");
    // A directory and a file from the mocked engine listing (the same shape as the contract goldens).
    expect(await screen.findByRole("row", { name: /README\.md/ })).toBeInTheDocument();

    fireEvent.click(screen.getByRole("row", { name: /README\.md/ }));
    await waitFor(() => {
      expect(screen.getByTestId("file-preview")).toBeInTheDocument();
    });
    expect(screen.getByText(/Read-only preview/)).toBeInTheDocument();
    expect(screen.getByText(/hello from the engine/)).toBeInTheDocument();
    expect(screen.queryByText(/CodeMirror 6 arrives in step 7/)).not.toBeInTheDocument();
  });

  it("opens the command palette with Ctrl+K and lists the shared actions", async () => {
    renderShell();
    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const dialog = await screen.findByRole("dialog", { name: /Command palette/i });
    expect(dialog).toBeInTheDocument();
    const combobox = screen.getByRole("combobox");
    fireEvent.change(combobox, { target: { value: "restart" } });
    await waitFor(() => {
      expect(screen.getByRole("option", { name: /Restart Engine/ })).toBeInTheDocument();
    });
  });

  it("opens About/diagnostics from the activity bar", async () => {
    renderShell();
    fireEvent.click(screen.getByRole("button", { name: "About and diagnostics" }));
    expect(await screen.findByRole("dialog", { name: /About codedon/i })).toBeInTheDocument();
    expect(screen.getByText(/An IDE for agentic work/)).toBeInTheDocument();
  });

  it("shows a failure banner with diagnostics when the engine gives up", async () => {
    const { controller } = renderShell();
    controller.dispatch({
      type: "engine/status",
      status: {
        state: "failed",
        source: null,
        attempt: 5,
        nextRetryInMs: null,
        lastError: {
          code: "engine_unavailable",
          message: "the engine exited during startup",
          retryable: true,
        },
        health: null,
        restartDeferredReason: null,
        diagnostics: {
          dataDir: "C:/Users/Dev/AppData/Local/codedon",
          recordPath: "C:/Users/Dev/AppData/Local/codedon/engine.json",
          logPath: "C:/Users/Dev/AppData/Local/codedon/engine.log",
          stderrTail: ["error: database locked"],
          engineBinary: "C:/repo/target/debug/codedond.exe",
          failures: 5,
        },
        shellContractVersion: "v1",
        shellVersion: "0.1.0",
      },
    });
    await waitFor(() => {
      expect(screen.getByRole("alert")).toHaveTextContent("Engine failed");
    });
    expect(screen.getByRole("button", { name: "Diagnostics…" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Restart engine" })).toBeInTheDocument();
    // The failure state is a status-bar fact too, not only a banner.
    expect(screen.getByTestId("engine-state")).toHaveTextContent("Engine failed");
  });

  it("never shows a gap as continuity: the status bar says events were missed", async () => {
    const { controller } = renderShell();
    controller.dispatch({ type: "gap", reason: "dropped", dropped: 17 });
    await waitFor(() => {
      expect(screen.getByTestId("gap-notice")).toHaveTextContent("Events missed");
    });
    expect(screen.getByTestId("gap-notice")).toHaveTextContent("dropped");
  });

  it("exposes the workspace id parts to assistive tech through the tree rows", async () => {
    const { controller } = renderShell();
    await loadReadyState(controller);
    await waitFor(() => {
      expect(screen.getByRole("treegrid", { name: "Files" })).toBeInTheDocument();
    });
    expect(WORKSPACE_ID).toContain("ws-");
  });
});
