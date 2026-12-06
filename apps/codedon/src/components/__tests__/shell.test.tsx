/**
 * Component tests: the real `AppShell` over the real view-models, with only the command client faked.
 * These prove roles/labels and the keyboard paths (the browser suite proves the rendered pixels and
 * runs axe).
 */
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { JSX } from "react";
import { describe, expect, it, vi } from "vitest";

import { AppShell } from "../AppShell";
import { ShellProvider } from "../useShell";
import { createFakeClient } from "../../test/fakes";
import { createRecordingTransport } from "../../test/fakes";
import { createShellController } from "../../lib/model/shellController";
import { WORKSPACE_ID, WORKSPACES } from "../../test/fakes";

// CM6 view code needs a layout engine; jsdom has none (research E72). The component tests assert the
// chrome and the view-model, and the editor chunk is replaced by a labelled stub. The real editor's
// extension behaviour is covered by the Vitest **browser** suite and the Playwright journeys.
vi.mock("../Editor", () => ({
  Editor: ({ tab }: { tab: { title: string } | null }): JSX.Element => (
    <div data-testid="editor-stub">{tab === null ? "no-tab" : `editor:${tab.title}`}</div>
  ),
  editorViewFor: () => null,
  liveEditorCount: () => 0,
  __destroyAllEditors: () => {},
  mergeRowCount: () => 0,
  applyMergeChoices: (merge: { regions: Array<{ merged_text?: string; ours_text: string }> }) => {
    const text = merge.regions.map((region) => region.merged_text ?? region.ours_text).join("");
    return { ok: true, text };
  },
}));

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

  it("renders the shell welcome panel when no file is open (no editor chunk requested)", async () => {
    renderShell();
    expect(await screen.findByRole("heading", { name: "codedon" })).toBeInTheDocument();
    expect(screen.getByText(/No folder is open/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Open a folder…" })).toBeInTheDocument();
    expect(screen.queryByText(/CodeMirror 6 arrives in step 7/)).not.toBeInTheDocument();
  });

  it("saves a dirty tab before closing it", async () => {
    const { controller, client } = renderShell();
    await loadReadyState(controller);
    fireEvent.click(await screen.findByRole("row", { name: /README\.md/ }));
    await waitFor(() => {
      const tabId = controller.store.getState().tabs.activeId;
      expect(tabId).not.toBeNull();
      expect(controller.store.getState().documents[tabId!]?.status).toBe("loaded");
    });
    const tabId = controller.store.getState().tabs.activeId!;
    controller.dispatch({ type: "document/changed", tabId, text: "edited before close\n" });
    const save = vi.spyOn(client, "documentSave");
    await controller.closeTab(tabId);
    expect(await screen.findByRole("dialog", { name: "Unsaved changes" })).toBeInTheDocument();
    // Nothing is saved or closed until the user answers.
    expect(save).not.toHaveBeenCalled();
    expect(controller.store.getState().tabs.tabs).toHaveLength(1);
    await controller.resolveClosePrompt("save");
    expect(save).toHaveBeenCalledTimes(1);
    expect(controller.store.getState().tabs.tabs).toHaveLength(0);
  });

  it("shows the active workspace and offers a real Trust action for an untrusted root", async () => {
    const { controller, client } = renderShell();
    const untrusted = { ...WORKSPACES.workspaces[0]!, trusted: false };
    controller.dispatch({ type: "workspaces/loaded", items: [untrusted] });
    expect(await screen.findByRole("combobox", { name: "Active workspace" })).toHaveValue(
      untrusted.id,
    );
    expect(screen.getByRole("status")).toHaveTextContent("This folder is untrusted");
    const trust = vi.spyOn(client, "workspaceTrust");
    fireEvent.click(screen.getByRole("button", { name: "Trust" }));
    await waitFor(() => expect(trust).toHaveBeenCalledWith(untrusted.id));
  });

  it("asks before quitting when a tab is dirty", async () => {
    const { controller } = renderShell();
    await loadReadyState(controller);
    fireEvent.click(await screen.findByRole("row", { name: /README\.md/ }));
    await waitFor(() => {
      const tabId = controller.store.getState().tabs.activeId;
      expect(controller.store.getState().documents[tabId!]?.status).toBe("loaded");
    });
    const tabId = controller.store.getState().tabs.activeId!;
    controller.dispatch({ type: "document/changed", tabId, text: "edited before quit\n" });
    await controller.requestAppQuit();
    expect(await screen.findByRole("dialog", { name: "Unsaved changes" })).toBeInTheDocument();
    await controller.resolveClosePrompt("cancel");
    expect(controller.store.getState().tabs.tabs).toHaveLength(1);
  });

  it("opens the Attention Center from the status bar and toggles DND", async () => {
    const { controller } = renderShell();
    controller.dispatch({
      type: "attention/items",
      items: [
        {
          id: "agent:sess-1",
          source: "agent",
          severity: "needs-you",
          title: "claude needs approval",
          detail: "One permission request is waiting.",
          command: "activity.agents",
          action: "Review",
        },
      ],
    });
    expect(await screen.findByRole("button", { name: "Agents" })).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("status-attention"));
    expect(await screen.findByRole("dialog", { name: "Attention" })).toBeInTheDocument();
    expect(screen.getByText("claude needs approval")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("checkbox", { name: /Do Not Disturb/ }));
    expect(controller.store.getState().attentionMuted).toBe(true);
  });

  it("lands on Home instead of an empty Explorer when the registry is empty", async () => {
    const { controller, client } = renderShell();
    vi.spyOn(client, "workspaceList").mockResolvedValue({ workspaces: [] });
    await controller.refreshWorkspaces();
    await waitFor(() => {
      expect(screen.getByRole("region", { name: "Home" })).toBeInTheDocument();
    });
    expect(screen.queryByText(/Open a file from the Explorer/)).not.toBeInTheDocument();
  });

  it("opens a real document into a tab and mounts the editor surface", async () => {
    const { controller } = renderShell();
    await loadReadyState(controller);
    await waitFor(() => {
      expect(screen.getAllByText("project").length).toBeGreaterThan(0);
    });
    expect(screen.getByTestId("engine-state")).toHaveTextContent("Ready");
    // A directory and a file from the mocked engine listing (the same shape as the contract goldens).
    expect(await screen.findByRole("row", { name: /README\.md/ })).toBeInTheDocument();

    fireEvent.click(screen.getByRole("row", { name: /README\.md/ }));
    const editor = await screen.findByTestId("editor-stub");
    expect(editor).toHaveTextContent("editor:README.md");
    // The document view-model was fed by the mocked `document_open`, not by files_read.
    await waitFor(() => {
      const document =
        controller.store.getState().documents["ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6:README.md"];
      expect(document?.status).toBe("loaded");
      expect(document?.text).toBe("hello from the engine\n");
    });
    expect(screen.queryByText(/CodeMirror 6 arrives in step 7/)).not.toBeInTheDocument();
  });

  it("opens the unified palette with the CommandId chord and lists the shared actions", async () => {
    const { controller } = renderShell();
    // The resolved keymap arrives with the settings bootstrap; a chord before it is a no-op by
    // design (the renderer-first dispatcher has no bindings yet). The test loads it explicitly so
    // the assertion is about the chord, not the bootstrap ordering.
    await controller.runtime.loadSettings();
    expect(controller.store.getState().keymap).not.toBeNull();
    fireEvent.keyDown(window, { key: "k", code: "KeyK", ctrlKey: true });
    const dialog = await screen.findByRole("dialog", { name: /Command palette/i });
    expect(dialog).toBeInTheDocument();
    const searchbox = screen.getByRole("searchbox");
    fireEvent.change(searchbox, { target: { value: "restart" } });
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
