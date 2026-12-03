/**
 * The workspace-symbol picker (phase B8.5 follow-up): `workspace/symbol` over the engine's
 * `lsp_workspace_symbols` command, with the server's locations projected to workspace paths.
 *
 * Design rules:
 *  - the query is server-side (`workspace/symbol` takes the text); the picker is bounded by the
 *    engine's cap and shows `truncated`/`refused` honestly;
 *  - a result outside the workspace root is refused by the engine, so every row opens a real file;
 *  - keyboard: the search field owns focus, Enter searches, ArrowDown moves into the result list,
 *    Escape closes (React Aria's modal handles the focus trap and dismissal);
 *  - accessibility: a labelled dialog, a labelled result list, and each row is a real button whose
 *    accessible name is `name — container (kind)`.
 */
import type { JSX } from "react";
import { useCallback, useEffect, useRef, useState } from "react";
import {
  Button,
  Dialog,
  Header,
  Input,
  Label,
  Modal,
  ModalOverlay,
  SearchField,
} from "react-aria-components";

import { useCommandClient } from "../useShell";
import { workspaceSymbolRows, type WorkspaceSymbolRow } from "../../lib/lsp/model";

export function WorkspaceSymbolPicker({
  workspace,
  language,
  onOpen,
  onClose,
}: {
  workspace: string;
  language: string | null;
  onOpen: (row: WorkspaceSymbolRow) => void;
  onClose: () => void;
}): JSX.Element {
  const client = useCommandClient();
  const [query, setQuery] = useState("");
  const [rows, setRows] = useState<WorkspaceSymbolRow[]>([]);
  const [truncated, setTruncated] = useState(false);
  const [refused, setRefused] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const listRef = useRef<HTMLUListElement | null>(null);
  const firstResultRef = useRef<HTMLButtonElement | null>(null);

  const search = useCallback(
    async (text: string): Promise<void> => {
      setBusy(true);
      setError(null);
      try {
        const response = await client.lspWorkspaceSymbols({
          workspace,
          query: text,
          ...(language === null ? {} : { language }),
          limit: 100,
        });
        setRows(workspaceSymbolRows(response.symbols));
        setTruncated(response.truncated);
        setRefused(response.refused);
      } catch (failure) {
        setError(failure instanceof Error ? failure.message : String(failure));
        setRows([]);
      } finally {
        setBusy(false);
      }
    },
    [client, language, workspace],
  );

  useEffect(() => {
    void search("");
  }, [search]);

  return (
    <ModalOverlay
      className="cd-overlay"
      isOpen
      onOpenChange={(open) => (open ? undefined : onClose())}
      isDismissable
    >
      <Modal className="cd-modal cd-symbol-modal">
        <Dialog className="cd-dialog" aria-label="Workspace symbols">
          {({ close }) => (
            <>
              <Header className="cd-dialog-title">Workspace symbols</Header>
              <p className="cd-muted">
                The language server answers; a symbol outside the workspace root is refused rather
                than opened.
              </p>
              <SearchField
                className="cd-field"
                aria-label="Search workspace symbols"
                value={query}
                onChange={setQuery}
              >
                <Label className="cd-field-label">Search symbols</Label>
                <Input
                  className="cd-input"
                  placeholder="Symbol name…"
                  autoFocus
                  onKeyDown={(event) => {
                    if (event.key === "Enter") {
                      event.preventDefault();
                      void search(query);
                    }
                    if (event.key === "ArrowDown" && rows.length > 0) {
                      event.preventDefault();
                      firstResultRef.current?.focus();
                    }
                  }}
                />
              </SearchField>
              <div className="cd-dialog-actions">
                <Button className="cd-button" isDisabled={busy} onPress={() => void search(query)}>
                  {busy ? "Searching…" : "Search"}
                </Button>
                <Button className="cd-button" onPress={close}>
                  Close
                </Button>
              </div>
              {error !== null ? (
                <p className="cd-error" role="alert">
                  {error}
                </p>
              ) : null}
              <p className="cd-muted" role="status" data-testid="workspace-symbol-count">
                {rows.length} symbol(s)
                {truncated ? " · truncated by the engine cap" : ""}
                {refused > 0 ? ` · ${refused} outside the workspace refused` : ""}
              </p>
              <ul
                className="cd-symbol-results"
                aria-label="Workspace symbol results"
                ref={listRef}
                onKeyDown={(event) => {
                  if (event.key === "Escape") {
                    close();
                  }
                }}
              >
                {rows.map((row, index) => (
                  <li key={`${row.path}:${row.line}:${row.column}:${row.name}:${index}`}>
                    <button
                      ref={index === 0 ? firstResultRef : undefined}
                      type="button"
                      className="cd-symbol-row"
                      aria-label={`${row.label} at ${row.path}:${row.line}:${row.column}`}
                      onClick={() => {
                        onOpen(row);
                        close();
                      }}
                    >
                      <span className="cd-symbol-name">{row.label}</span>
                      <span className="cd-symbol-path">
                        {row.path}:{row.line}:{row.column}
                      </span>
                    </button>
                  </li>
                ))}
              </ul>
              {rows.length === 0 && !busy && error === null ? (
                <p className="cd-muted">No symbols matched.</p>
              ) : null}
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
