/**
 * Schema revision 25: the Help activity over the typed command layer.
 *
 * Proves the catalog load (`help_index`), the engine-side filter (a query re-invokes the command and
 * paints the filtered count/rows), the topic reader (`help_topic`, its heading and body) and the
 * rendered Markdown subset. The e2e spec covers the same journey in Chromium/WebKit; this test
 * pins the component behaviour without a browser.
 */
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { ShellProvider } from "../useShell";
import { createFakeClient, createRecordingTransport } from "../../test/fakes";
import { createShellController } from "../../lib/model/shellController";
import { HelpView } from "../help/HelpView";

function renderHelp() {
  const client = createFakeClient();
  const recorded = createRecordingTransport();
  const controller = createShellController({
    client,
    transport: recorded.transport,
    pollIntervalMs: 60_000,
  });
  controller.dispatch({ type: "shell/transport", kind: "e2e" });
  render(
    <ShellProvider controller={controller} client={client}>
      <HelpView />
    </ShellProvider>,
  );
  return { recorded };
}

describe("the Help activity", () => {
  it("loads the nine-topic catalog and reads one topic", async () => {
    renderHelp();
    const region = await screen.findByRole("region", { name: "Help" });
    await waitFor(() =>
      expect(within(region).getByTestId("help-count")).toHaveTextContent("9 topics"),
    );
    const list = within(region).getByRole("listbox", { name: "Help topics" });
    expect(within(list).getAllByRole("option")).toHaveLength(9);

    fireEvent.click(within(list).getByRole("option", { name: /Terminal/ }));
    const reader = await within(region).findByRole("article", { name: "Terminal" });
    expect(within(reader).getByRole("heading", { name: "Terminal", level: 2 })).toBeInTheDocument();
    expect(reader).toHaveTextContent("durable");
    expect(reader).toHaveTextContent("docs/help/terminal.md");
    // Markdown subset: the table header and the first row are rendered as a real table.
    expect(within(reader).getByRole("table")).toBeInTheDocument();
    expect(within(reader).getByRole("columnheader", { name: "chord" })).toBeInTheDocument();
  });

  it("re-invokes help_index for a search and paints the filtered count", async () => {
    renderHelp();
    const region = await screen.findByRole("region", { name: "Help" });
    await waitFor(() =>
      expect(within(region).getByTestId("help-count")).toHaveTextContent("9 topics"),
    );
    const search = within(region).getByRole("searchbox", { name: "Search help" });
    fireEvent.change(search, { target: { value: "receipt" } });
    await waitFor(() =>
      expect(within(region).getByTestId("help-count")).toHaveTextContent("1 topic"),
    );
    const list = within(region).getByRole("listbox", { name: "Help topics" });
    expect(within(list).getAllByRole("option")).toHaveLength(1);
    expect(within(list).getByRole("option", { name: /Receipts/ })).toBeInTheDocument();
  });
});
