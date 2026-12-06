import type { JSX } from "react";
import { Button, Dialog, Heading, Modal, ModalOverlay } from "react-aria-components";

import { useShellController, useShellState } from "./useShell";

/**
 * The close guard for dirty tabs. Closing is never allowed to discard an edit silently: the dialog
 * lists every affected file and offers Save all, Don’t save, or Cancel. It is the single prompt for
 * a single tab and for the close-family commands (others/right/all).
 */
export function ClosePrompt(): JSX.Element | null {
  const state = useShellState();
  const controller = useShellController();
  const ids = state.closePrompt;
  if (ids === null) {
    return null;
  }
  const titles = ids.map((id) => state.tabs.tabs.find((tab) => tab.id === id)?.title ?? id);
  const dirty = ids.filter((id) => state.documents[id]?.dirty === true);
  return (
    <ModalOverlay
      className="cd-dialog-backdrop"
      isOpen
      isDismissable
      onOpenChange={(open) => {
        if (!open) {
          void controller.resolveClosePrompt("cancel");
        }
      }}
    >
      <Modal className="cd-modal">
        <Dialog className="cd-dialog" aria-label="Unsaved changes">
          <Heading slot="title" className="cd-dialog-title">
            Save changes before closing?
          </Heading>
          <p className="cd-dialog-detail">
            {dirty.length === 1
              ? "This file has unsaved changes."
              : `${dirty.length} files have unsaved changes.`}
          </p>
          <ul className="cd-close-list" aria-label="Files with unsaved changes">
            {titles.map((title, index) => (
              <li key={ids[index]}>{title}</li>
            ))}
          </ul>
          <div className="cd-dialog-actions">
            <Button
              className="cd-button"
              onPress={() => {
                void controller.resolveClosePrompt("cancel");
              }}
            >
              Cancel
            </Button>
            <Button
              className="cd-button cd-button-danger"
              onPress={() => {
                void controller.resolveClosePrompt("discard");
              }}
            >
              Don’t save
            </Button>
            <Button
              className="cd-button cd-button-primary"
              onPress={() => {
                void controller.resolveClosePrompt("save");
              }}
            >
              Save all
            </Button>
          </div>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
