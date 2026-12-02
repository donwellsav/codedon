/**
 * The command palette (Ctrl/Cmd+K): a React Aria `ComboBox` over a virtualized-ish `ListBox`, inside a
 * modal `Dialog`. Keyboard-first and screen-reader-correct by construction (research §4.4); the
 * ranking is the pure `rankPalette` function.
 */
import {
  ComboBox,
  Dialog,
  Input,
  ListBox,
  ListBoxItem,
  Modal,
  ModalOverlay,
  Popover,
} from "react-aria-components";
import type { JSX } from "react";
import { useState } from "react";

import { rankPalette } from "../lib/model/palette";
import { useShellController, useShellDispatch, useShellState } from "./useShell";

export function CommandPalette(): JSX.Element | null {
  const state = useShellState();
  const controller = useShellController();
  const dispatch = useShellDispatch();
  const [query, setQuery] = useState("");

  if (!state.paletteOpen) {
    return null;
  }

  const items = rankPalette(query);

  const run = (kind: string): void => {
    dispatch({ type: "palette/close" });
    setQuery("");
    switch (kind) {
      case "openWorkspaceDialog":
        controller.dispatchUiAction({ kind: "openWorkspaceDialog" });
        break;
      case "openCommandPalette":
        dispatch({ type: "palette/open" });
        break;
      case "focusSidebar":
        controller.dispatchUiAction({ kind: "focusSidebar" });
        break;
      case "toggleSidebar":
        controller.dispatchUiAction({ kind: "toggleSidebar" });
        break;
      case "restartEngine":
        controller.dispatchUiAction({ kind: "restartEngine" });
        break;
      case "refreshWorkspaces":
        void controller
          .refreshWorkspaces()
          .then(() => dispatch({ type: "announce", text: "Workspaces refreshed." }));
        break;
      case "showAbout":
        controller.dispatchUiAction({ kind: "showAbout" });
        break;
      default:
        break;
    }
  };

  return (
    <ModalOverlay
      className="cd-overlay"
      isOpen
      onOpenChange={(open) => {
        if (!open) {
          dispatch({ type: "palette/close" });
        }
      }}
      isDismissable
    >
      <Modal className="cd-modal cd-palette-modal">
        <Dialog className="cd-dialog cd-palette" aria-label="Command palette">
          <ComboBox
            className="cd-palette-combobox"
            inputValue={query}
            onInputChange={setQuery}
            items={items}
            allowsCustomValue={false}
            onSelectionChange={(key) => {
              if (key !== null) {
                run(String(key));
              }
            }}
            aria-label="Commands"
          >
            <Input
              className="cd-palette-input"
              placeholder="Type a command…"
              autoFocus
              aria-label="Type a command"
            />
            <Popover className="cd-palette-popover" placement="bottom">
              <ListBox
                className="cd-palette-list"
                aria-label="Matching commands"
                items={items}
                renderEmptyState={() => "No matching command"}
              >
                {(item) => (
                  <ListBoxItem id={item.kind} textValue={item.label} className="cd-palette-item">
                    <span className="cd-palette-label">{item.label}</span>
                    {item.shortcut !== null ? (
                      <span className="cd-palette-shortcut">{item.shortcut}</span>
                    ) : null}
                  </ListBoxItem>
                )}
              </ListBox>
            </Popover>
          </ComboBox>
          <p className="cd-palette-hint" aria-hidden="true">
            Type to filter · Enter to run · Esc to close
          </p>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
