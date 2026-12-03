/**
 * The command palette and quick open (phase B6): one React Aria `Autocomplete` + `ListBox` with
 * sections, driven by the pure `buildPalette` view-model. Ranked rows come from `rank.ts`; chords
 * come from the resolved keymap snapshot (never a literal); the footer repeats the live shortcuts.
 *
 * Modes: `palette` (commands), `quickopen` (files; empty query = recent files) and `unified`
 * (commands + files + symbols, with VS Code-style `>` `@` `#` `:` prefixes).
 */
import {
  Autocomplete,
  Dialog,
  Input,
  ListBox,
  ListBoxSection,
  Modal,
  ModalOverlay,
  SearchField,
  Header,
  ListBoxItem,
} from "react-aria-components";
import type { JSX } from "react";
import { useEffect, useMemo, useRef, useState } from "react";

import type { CommandId } from "../lib/model/commands";
import { COMMANDS } from "../lib/model/commands";
import { buildPalette, type PaletteRow } from "../lib/model/quickOpen";
import type { ShellState } from "../lib/model/shellReducer";
import { useShellController, useShellDispatch, useShellState } from "./useShell";

/** The closed `when` set, resolved against the shell state (research §6.1). */
export function commandAvailable(state: ShellState, command: CommandId): boolean {
  switch (COMMANDS[command].when) {
    case "always":
      return true;
    case "whenTab":
      return state.tabs.activeId !== null;
    case "whenWorkspace":
      return state.workspaces.items.length > 0;
    case "whenWorkspaceTrusted":
      return state.workspaces.items.some((workspace) => workspace.trusted);
    case "whenEngineReady":
      return state.engine.status?.state === "ready";
  }
}

export function CommandPalette(): JSX.Element | null {
  const state = useShellState();
  const controller = useShellController();
  const dispatch = useShellDispatch();
  const [query, setQuery] = useState("");
  const inputRef = useRef<HTMLInputElement | null>(null);
  const mode = state.paletteMode;

  useEffect(() => {
    if (!state.paletteOpen) {
      return;
    }
    setQuery("");
    void controller.runtime.paletteSearch(mode, "");
  }, [controller, mode, state.paletteOpen]);

  const view = useMemo(() => {
    const activeWorkspace =
      state.tabs.tabs.find((tab) => tab.id === state.tabs.activeId)?.workspace ??
      state.workspaces.openIds.at(-1) ??
      state.workspaces.items.at(-1)?.id ??
      null;
    return buildPalette({
      mode,
      query,
      available: (command) => commandAvailable(state, command),
      keymap: state.keymap,
      files: state.paletteCandidates.files,
      symbols: state.paletteCandidates.symbols,
      recentFiles: state.paletteCandidates.recent,
      recentCommands: state.recentCommands.filter((id): id is CommandId => id in COMMANDS),
      workspace: activeWorkspace,
      now: Date.now(),
      truncatedFiles: state.paletteCandidates.truncatedFiles,
      truncatedSymbols: state.paletteCandidates.truncatedSymbols,
      indexState: state.engine.status?.health?.engineState === "ready" ? "ready" : null,
      hasWorkspace: state.workspaces.items.length > 0,
    });
  }, [mode, query, state]);

  if (!state.paletteOpen) {
    return null;
  }

  const runRow = (row: PaletteRow): void => {
    dispatch({ type: "palette/close" });
    if (row.command !== undefined) {
      controller.runCommand(row.command, "palette");
      return;
    }
    if (row.workspace !== undefined && row.path !== undefined) {
      void controller.openFile(row.workspace, row.path);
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
        <Dialog
          className="cd-dialog cd-palette"
          aria-label={mode === "quickopen" ? "Quick open" : "Command palette"}
        >
          <Autocomplete
            inputValue={query}
            onInputChange={(value) => {
              setQuery(value);
              void controller.runtime.paletteSearch(mode, value);
            }}
          >
            <SearchField
              className="cd-palette-combobox"
              aria-label="Search commands, files and symbols"
            >
              <Input
                ref={inputRef}
                className="cd-palette-input"
                placeholder={
                  mode === "quickopen" ? "Type a file name…" : "Type a command, file or symbol…"
                }
                autoFocus
                aria-keyshortcuts="> @ # :"
              />
            </SearchField>
            <div
              className="cd-palette-scroll"
              tabIndex={0}
              role="group"
              aria-label="Palette results region"
            >
              <ListBox
                className="cd-palette-list"
                aria-label="Results"
                renderEmptyState={() => view.empty ?? "No results"}
                onAction={(key) => {
                  const row = findRow(view.sections, String(key));
                  if (row !== null) {
                    runRow(row);
                  }
                }}
              >
                {view.sections.map((section) => (
                  <ListBoxSection key={section.key} id={section.key} className="cd-palette-section">
                    <Header className="cd-palette-section-header">{section.label}</Header>
                    {section.rows.map((row) => (
                      <ListBoxItem
                        key={row.id}
                        id={row.id}
                        textValue={row.label}
                        className="cd-palette-item"
                      >
                        <span className="cd-palette-label">{row.label}</span>
                        {row.category !== undefined ? (
                          <span className="cd-chip">{row.category}</span>
                        ) : null}
                        {row.description !== undefined ? (
                          <span className="cd-palette-description">{row.description}</span>
                        ) : null}
                        {row.chord !== null && row.chord !== undefined ? (
                          <span className="cd-palette-shortcut">{row.chord}</span>
                        ) : null}
                      </ListBoxItem>
                    ))}
                  </ListBoxSection>
                ))}
              </ListBox>
            </div>
          </Autocomplete>
          {view.empty !== null ? (
            <div className="cd-palette-empty" role="status">
              <p>{view.empty}</p>
              {view.emptyAction !== null ? (
                <button
                  type="button"
                  className="cd-button"
                  onClick={() => {
                    dispatch({ type: "palette/close" });
                    controller.runCommand(view.emptyAction!.command, "palette");
                  }}
                >
                  {view.emptyAction.label}
                </button>
              ) : null}
            </div>
          ) : null}
          <p className="cd-palette-hint" aria-live="polite">
            {view.countLabel} · {view.footer}
          </p>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

function findRow(sections: ReadonlyArray<{ rows: PaletteRow[] }>, id: string): PaletteRow | null {
  for (const section of sections) {
    const row = section.rows.find((candidate) => candidate.id === id);
    if (row !== undefined) {
      return row;
    }
  }
  return null;
}
