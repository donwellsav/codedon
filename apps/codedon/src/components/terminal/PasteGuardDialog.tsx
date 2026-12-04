/**
 * The paste-guard confirmation modal (the real dock's replacement for the old
 * `window.confirm` path).
 *
 * It is a React Aria `Modal` + `Dialog`, so the platform behaviours the old dialog had are the
 * library's rather than ad-hoc code: focus is trapped inside the dialog while it is open, Escape and
 * a click outside cancel, and focus returns to the element that had it (the terminal grid) when the
 * dialog closes. **Cancel is focused by default** and it is first in DOM order, so Enter — the key a
 * paste's final line break stands for — cancels instead of sending. Send is only reachable by an
 * explicit Tab/click, which is the whole point of the guard.
 *
 * The preview itself is the pure `pasteGuard` model: up to 8 lines × 120 characters, every C0/DEL
 * control character rendered as its Unicode Control Picture (`␛` for ESC, `␃` for ETX, `␡` for DEL),
 * the true line count, the hidden-line count, and a warning that names the **tab label and session
 * id** the text is about to reach.
 */
import { Button, Dialog, Heading, Modal, ModalOverlay } from "react-aria-components";

import {
  CONTROL_ESCAPE_NOTE,
  pastePreview,
  pastePreviewNote,
  pastePreviewTitle,
  pasteScopeLabel,
  pasteWarning,
} from "../../lib/terminal/pasteGuard";

export interface PasteGuardDialogProps {
  /** The clipboard text exactly as the paste event delivered it. */
  text: string;
  /** Why the guard asked (from `judge`): line breaks, control characters or the paste-end marker. */
  reason: string;
  /** The tab label and durable session id named in the warning. */
  tabLabel: string;
  sessionId: string;
  /** Whether the program requested bracketed paste (the note and the final-break rule differ). */
  bracketedPaste: boolean;
  /** Cancel/Escape/outside-click: nothing is written. */
  onCancel: () => void;
  /** Send: the exact text (already break-stripped when bracketed paste is off) reaches the PTY. */
  onSend: () => void;
}

export function PasteGuardDialog(props: PasteGuardDialogProps): React.JSX.Element {
  const preview = pastePreview(props.text);
  const title = pastePreviewTitle(preview);
  const scope = pasteScopeLabel(props.tabLabel, props.sessionId);
  return (
    <ModalOverlay
      className="cd-overlay"
      isOpen
      onOpenChange={(open) => {
        if (!open) props.onCancel();
      }}
      isDismissable
    >
      <Modal className="cd-modal">
        <Dialog className="cd-dialog cd-paste-guard" aria-label={title}>
          <Heading slot="title" className="cd-dialog-title">
            {title}
          </Heading>
          <p className="cd-dialog-detail cd-paste-guard-scope">{pasteWarning(preview, scope)}</p>
          <p className="cd-dialog-detail cd-paste-guard-reason">
            {props.reason}. {pastePreviewNote(preview, props.bracketedPaste)}
          </p>
          {preview.controls > 0 ? <p className="cd-muted">{CONTROL_ESCAPE_NOTE}</p> : null}
          <ol className="cd-terminal-paste-lines">
            {preview.lines.map((line) => (
              <li key={line.line} value={line.line}>
                <code>
                  {line.text}
                  {line.cut ? "…" : ""}
                </code>
              </li>
            ))}
          </ol>
          {preview.hiddenLines > 0 ? (
            <p className="cd-muted">… {preview.hiddenLines} more line(s) not shown</p>
          ) : null}
          <div className="cd-dialog-actions">
            {/* First focusable and auto-focused: Enter cancels, it never sends. */}
            <Button className="cd-button" autoFocus onPress={props.onCancel}>
              Cancel
            </Button>
            <Button className="cd-button" onPress={props.onSend} aria-label="Send pasted text">
              Send
            </Button>
          </div>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
