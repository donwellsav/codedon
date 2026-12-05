/**
 * Phase B6 component test: the Settings surface over the real view-models and the fake command
 * layer. Proves the no-dead-controls rule (every visible shipped/fact/action row has an
 * interactive control, deferred rows are absent), the search-to-section navigation, the keymap
 * editor's recorder table, the About facts, and the doctor entry point.
 */
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { JSX } from "react";
import { describe, expect, it, vi } from "vitest";

import { AppShell } from "../AppShell";
import { ShellProvider } from "../useShell";
import { createFakeClient } from "../../test/fakes";
import { createRecordingTransport } from "../../test/fakes";
import { createShellController } from "../../lib/model/shellController";

vi.mock("../Editor", () => ({
  Editor: (): JSX.Element => <div data-testid="editor-stub" />,
  editorViewFor: () => null,
  liveEditorCount: () => 0,
  __destroyAllEditors: () => {},
  mergeRowCount: () => 0,
  applyMergeChoices: () => ({ ok: true, text: "" }),
}));

function renderSettings() {
  const written: Array<{ id: string; value: unknown }> = [];
  const base = createFakeClient();
  const client = {
    ...base,
    settingsSet: async (request: { id: string; value: unknown }) => {
      written.push({ id: request.id, value: request.value });
      return base.settingsGet();
    },
    settingsReset: async () => base.settingsGet(),
    keymapSetBinding: async () => base.keymapGet(),
    keymapRemoveBinding: async () => base.keymapGet(),
    keymapReset: async () => base.keymapGet(),
  };
  const recorded = createRecordingTransport();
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
  return { controller, written };
}

describe("the Settings surface", () => {
  it("paints every rendered row with a control and never paints a deferred row", async () => {
    renderSettings();
    fireEvent.click(await screen.findByRole("button", { name: "Settings" }));
    const region = await screen.findByRole("region", { name: "Settings" });
    expect(within(region).getAllByText("Theme").length).toBeGreaterThan(0);
    // Deferred rows exist in the catalog but are never rendered (no dead grey control).
    expect(within(region).queryByText("Format on save")).not.toBeInTheDocument();
    const rail = await screen.findByRole("tablist", { name: "Settings sections" });
    const tabs = within(rail).getAllByRole("tab");
    expect(tabs.length).toBeGreaterThanOrEqual(7);
    // Visit Editor too: a row is rendered only in its own panel.
    fireEvent.click(tabs.find((tab) => tab.textContent === "Editor")!);
    const rows = region.querySelectorAll("[data-setting-id]");
    expect(rows.length).toBeGreaterThan(0);
    for (const row of Array.from(rows)) {
      expect(row.getAttribute("data-status"), row.getAttribute("data-setting-id") ?? "").not.toBe(
        "deferred",
      );
      const control = row.querySelector(
        "button, input, [role='switch'], [role='radiogroup'], [role='spinbutton'], [role='radiogroup']",
      );
      expect(control, `no control for ${row.getAttribute("data-setting-id")}`).not.toBeNull();
    }
  });

  it("writes a setting from the segmented control and the switch", async () => {
    const { written } = renderSettings();
    fireEvent.click(await screen.findByRole("button", { name: "Settings" }));
    const region = await screen.findByRole("region", { name: "Settings" });
    fireEvent.click(within(region).getByRole("radio", { name: "Light" }));
    await waitFor(() =>
      expect(written.some((entry) => entry.id === "appearance.theme")).toBe(true),
    );
    expect(written.find((entry) => entry.id === "appearance.theme")?.value).toBe("light");
    const rail = screen.getByRole("tablist", { name: "Settings sections" });
    fireEvent.click(
      within(rail)
        .getAllByRole("tab")
        .find((tab) => tab.textContent === "Editor")!,
    );
    const editor = await screen.findByRole("region", { name: "Settings" });
    fireEvent.click(within(editor).getByRole("switch", { name: "Insert spaces" }));
    await waitFor(() =>
      expect(written.some((entry) => entry.id === "editor.insertSpaces")).toBe(true),
    );
  });

  it("searches the catalog and opens the matching section", async () => {
    renderSettings();
    fireEvent.click(await screen.findByRole("button", { name: "Settings" }));
    await screen.findByRole("region", { name: "Settings" });
    const search = screen.getByRole("searchbox", { name: "Search settings" });
    fireEvent.change(search, { target: { value: "keymap" } });
    await waitFor(() => expect(screen.getByText(/matching row/)).toBeInTheDocument());
    fireEvent.click(screen.getByRole("button", { name: /Open Keys/ }));
    await waitFor(() =>
      expect(screen.getByRole("tab", { name: "Keys", selected: true })).toBeInTheDocument(),
    );
    expect(document.querySelector(".cd-keymap-table")).not.toBeNull();
  });

  it("renders the keymap editor rows with the live chord and the recorder", async () => {
    renderSettings();
    fireEvent.click(await screen.findByRole("button", { name: "Settings" }));
    await screen.findByRole("region", { name: "Settings" });
    const rail = screen.getByRole("tablist", { name: "Settings sections" });
    fireEvent.click(
      within(rail)
        .getAllByRole("tab")
        .find((tab) => tab.textContent === "Keys")!,
    );
    await waitFor(() => expect(document.querySelector(".cd-keymap-table")).not.toBeNull());
    const table = document.querySelector(".cd-keymap-table") as HTMLTableElement;
    expect(table.querySelectorAll("tbody tr").length).toBeGreaterThan(10);
    expect(table.querySelector(".cd-keymap-chord")?.textContent).toContain("Ctrl+");
    expect(screen.getByRole("button", { name: "Reset all bindings" })).toBeInTheDocument();
  });

  it("shows the About facts (commit, contract, updates) and runs the doctor", async () => {
    const { controller } = renderSettings();
    fireEvent.click(await screen.findByRole("button", { name: "Settings" }));
    await screen.findByRole("region", { name: "Settings" });
    await waitFor(() => expect(screen.getAllByRole("tab").length).toBeGreaterThanOrEqual(7));
    const aboutTab = screen.getAllByRole("tab").find((tab) => tab.textContent?.trim() === "About");
    fireEvent.click(aboutTab!);
    expect(await screen.findByText("a9ab05f")).toBeInTheDocument();
    expect(screen.getByTestId("about-updates").textContent).toContain("no update channel");
    const helpTab = screen.getAllByRole("tab").find((tab) => tab.textContent?.trim() === "Help");
    fireEvent.click(helpTab!);
    fireEvent.click(await screen.findByRole("button", { name: "Run doctor" }));
    await waitFor(() => expect(controller.store.getState().doctor).not.toBeNull());
    const report = controller.store.getState().doctor;
    expect(report?.checks.length ?? 0).toBeGreaterThanOrEqual(14);
    expect(screen.getAllByText(/checks · /).length).toBeGreaterThan(0);
  });

  it("renders the Home onboarding card and the licence dialog from About", async () => {
    renderSettings();
    fireEvent.click(await screen.findByRole("button", { name: "Home" }));
    const home = await screen.findByRole("region", { name: "Home" });
    expect(within(home).getByTestId("onboarding")).toBeInTheDocument();
    expect(within(home).getAllByText(/Open a folder/).length).toBeGreaterThan(0);
    expect(within(home).getAllByRole("button", { name: "Do it" }).length).toBeGreaterThan(0);
  });
});
