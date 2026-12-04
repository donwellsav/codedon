/**
 * The paste-guard modal's component contract (jsdom; React Aria in the real bundle).
 *
 * This pins the parts the e2e suite cannot cheaply prove per keystroke without a full browser:
 * the modal's accessible name, the numbered preview with control pictures, the scope+count warning,
 * **Cancel focused on open**, Escape cancelling through the overlay, an explicit Send calling the
 * send callback, and focus returning to the element that opened it. The e2e suite runs the same
 * journey in Chromium and WebKit, plus axe and the byte-level write assertions.
 */
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";

import { PasteGuardDialog, type PasteGuardDialogProps } from "../PasteGuardDialog";

const TERM = "term-01ARZ3NDEKTSV4RRFFQ69G5FAV";

function renderDialog(overrides: Partial<PasteGuardDialogProps> = {}) {
  const onCancel = vi.fn();
  const onSend = vi.fn();
  const props: PasteGuardDialogProps = {
    text: "echo one\necho two\necho three",
    reason: "the paste contains 2 line break(s)",
    tabLabel: "terminal · project",
    sessionId: TERM,
    bracketedPaste: false,
    onCancel,
    onSend,
    ...overrides,
  };
  const view = render(<PasteGuardDialog {...props} />);
  return { ...view, onCancel, onSend };
}

describe("the paste-guard modal", () => {
  it("is a labelled modal with the numbered preview, the scope and the count", () => {
    renderDialog();
    const dialog = screen.getByRole("dialog", { name: "Run these 3 pasted lines?" });
    expect(dialog).toBeVisible();
    expect(dialog).toHaveTextContent("Sending 3 lines");
    expect(dialog).toHaveTextContent(
      "“terminal · project” (session term-01ARZ3NDEKTSV4RRFFQ69G5FAV)",
    );
  });

  it("numbers the pasted lines and shows control characters as caret escapes", () => {
    renderDialog({ text: "git add .\ngit push\nrm -rf\u0003 build", reason: "control" });
    const dialog = screen.getByRole("dialog");
    const rows = dialog.querySelectorAll("ol li");
    expect(rows).toHaveLength(3);
    expect(rows[0]).toHaveTextContent("git add .");
    expect(rows[1]).toHaveTextContent("git push");
    // ETX is `^C` — a glyph the monospace font paints (Unicode Control Pictures rendered as tofu).
    expect(rows[2]).toHaveTextContent("rm -rf^C build");
    expect(dialog).toHaveTextContent("Control characters are shown as caret escapes");
  });

  it("shows the hidden-line count above the 8-line cap", () => {
    const ten = Array.from({ length: 10 }, (_unused, index) => `line ${index + 1}`).join("\n");
    renderDialog({ text: ten });
    expect(screen.getByText(/2 more line\(s\) not shown/)).toBeInTheDocument();
  });

  it("focuses Cancel by default so Enter cannot send", () => {
    const { onCancel, onSend } = renderDialog();
    const cancel = screen.getByRole("button", { name: "Cancel" });
    expect(cancel).toHaveFocus();
    fireEvent.click(cancel);
    expect(onCancel).toHaveBeenCalledTimes(1);
    expect(onSend).not.toHaveBeenCalled();
  });

  it("cancels on Escape and sends nothing", () => {
    const { onCancel, onSend } = renderDialog();
    fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape", code: "Escape" });
    expect(onCancel).toHaveBeenCalled();
    expect(onSend).not.toHaveBeenCalled();
  });

  it("sends only on an explicit Send activation", () => {
    const { onCancel, onSend } = renderDialog();
    fireEvent.click(screen.getByRole("button", { name: "Send pasted text" }));
    expect(onSend).toHaveBeenCalledTimes(1);
    expect(onCancel).not.toHaveBeenCalled();
  });

  it("uses the live bracketed-paste rule in the note", () => {
    renderDialog({ bracketedPaste: true });
    expect(screen.getByRole("dialog")).toHaveTextContent("accepts bracketed paste");
  });

  it("restores focus to the element that opened it after Cancel", async () => {
    function Harness(): React.JSX.Element {
      const [open, setOpen] = useState(false);
      return (
        <>
          <button type="button" onClick={() => setOpen(true)}>
            terminal grid
          </button>
          {open ? (
            <PasteGuardDialog
              text={"one\ntwo"}
              reason="the paste contains 1 line break(s)"
              tabLabel="terminal"
              sessionId={TERM}
              bracketedPaste={false}
              onCancel={() => setOpen(false)}
              onSend={() => setOpen(false)}
            />
          ) : null}
        </>
      );
    }
    render(<Harness />);
    const trigger = screen.getByRole("button", { name: "terminal grid" });
    trigger.focus();
    fireEvent.click(trigger);
    const cancel = screen.getByRole("button", { name: "Cancel" });
    await waitFor(() => expect(cancel).toHaveFocus());
    fireEvent.click(cancel);
    await waitFor(() => expect(trigger).toHaveFocus());
  });
});
