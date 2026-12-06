/**
 * The editor's LSP bar (phase B8.5): breadcrumbs, the depth-verb actions, the rename preview/apply
 * and the outline.
 *
 * The component talks to the engine through the one typed command client (`lsp_request`,
 * `lsp_edit_preview`, `lsp_edit_apply`, `lsp_did_change`); every rule (capabilities, edit-plan
 * staleness, UTF-16 translation) stays in the engine. Results are rendered as the engine sent them:
 * a hover's text, a location list, a plan summary — never a fabricated diagnostic or edit.
 *
 * The outline is the server's `documentSymbol` projection (`outlineFrom`); a server that does not
 * implement it answers `lsp_capability_missing`, which the bar shows as its refusal.
 */
import type { JSX } from "react";
import { useMemo, useState } from "react";
import {
  Button,
  Input,
  Label,
  Menu,
  MenuItem,
  MenuTrigger,
  Popover,
  TextField,
} from "react-aria-components";
import type { EditorView } from "@codemirror/view";

import { useCommandClient, useShellController, useShellState } from "../useShell";
import type { Tab } from "../../lib/model/tabs";
import { parentOf, splitPath } from "../../lib/model/explorer";
import { canSave, documentStatusNote } from "../../lib/model/document";
import {
  codeActionEntries,
  hoverText,
  locationsFrom,
  outlineFrom,
  planSummary,
  type CodeActionEntry,
  type LocationEntry,
  type OutlineSymbol,
  type WorkspaceSymbolRow,
} from "../../lib/lsp/model";
import { ContextMenu } from "../ContextMenu";
import { WorkspaceSymbolPicker } from "./WorkspaceSymbolPicker";
import { inlayHintAt, offsetAt, positionAt } from "./lspExtensions";

interface LspResult {
  title: string;
  text: string;
  locations: LocationEntry[];
  plan?: { plan_id: string; title: string };
}

export function EditorLspBar({
  tab,
  getView,
}: {
  tab: Tab;
  getView: () => EditorView | null;
}): JSX.Element {
  const client = useCommandClient();
  const controller = useShellController();
  const state = useShellState();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<LspResult | null>(null);
  const [renameOpen, setRenameOpen] = useState(false);
  const [newName, setNewName] = useState("");
  const [outline, setOutline] = useState<OutlineSymbol[] | null>(null);
  const [pickerOpen, setPickerOpen] = useState(false);
  const [actionMenu, setActionMenu] = useState<{
    x: number;
    y: number;
    actions: CodeActionEntry[];
  } | null>(null);

  const segments = useMemo(() => splitPath(tab.path), [tab.path]);

  const position = (): { line: number; character: number } | null => {
    const view = getView();
    if (view === null) {
      return null;
    }
    return positionAt(view.state, view.state.selection.main.head);
  };

  /** The editor's selection as a wire range (a collapsed cursor is a zero-length range). */
  const selectionRange = (): {
    start: { line: number; character: number };
    end: { line: number; character: number };
  } | null => {
    const view = getView();
    if (view === null) {
      return null;
    }
    const selection = view.state.selection.main;
    return {
      start: positionAt(view.state, selection.from),
      end: positionAt(view.state, selection.to),
    };
  };

  const runVerb = async (
    method: "hover" | "definition" | "references" | "formatting" | "codeAction" | "documentSymbol",
  ): Promise<void> => {
    const view = getView();
    const at = position();
    if (view === null || at === null) {
      setError("The editor is not ready for this document.");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const version = 1;
      const selection = selectionRange();
      const response = await client.lspRequest({
        workspace: tab.workspace,
        path: tab.path,
        method,
        position: at,
        ...(selection === null ? {} : { range: selection }),
        version,
        text: view.state.sliceDoc(0, undefined),
      });
      switch (method) {
        case "hover": {
          const text = hoverText(response.result);
          setResult({
            title: "Hover",
            text: text ?? "The server returned no hover text.",
            locations: [],
          });
          break;
        }
        case "definition":
        case "references": {
          const locations = locationsFrom(response.result);
          setResult({
            title: method === "definition" ? "Definitions" : "References",
            text:
              locations.length === 0
                ? "No locations."
                : `${locations.length} location(s) — choose one to open it.`,
            locations,
          });
          break;
        }
        case "formatting": {
          // Formatting is an edit plan: preview it, then apply (the engine re-checks staleness).
          const plan = await client.lspEditPreview({
            workspace: tab.workspace,
            action: "format",
            path: tab.path,
            range: {
              start: { line: 0, character: 0 },
              end: {
                line: view.state.doc.lines - 1,
                character: view.state.doc.line(view.state.doc.lines).length,
              },
            },
          });
          setResult({
            title: "Format document",
            text: planSummary(plan),
            locations: [],
            plan: { plan_id: plan.plan_id, title: plan.title },
          });
          break;
        }
        case "codeAction": {
          const actions = codeActionEntries(response.result);
          if (actions.length === 0) {
            setResult({
              title: "Code actions",
              text: "The server offered no code action at the selection.",
              locations: [],
            });
            break;
          }
          setResult({
            title: "Code actions",
            text: `${actions
              .map(
                (action, index) =>
                  `${index + 1}. ${action.title}${action.kind === null ? "" : ` (${action.kind})`}${action.preferred ? " · preferred" : ""}`,
              )
              .join("\n")}\n\nChoose an action in the menu to preview it.`,
            locations: [],
          });
          // The menu opens at the selection (not at the pointer): the server's actions are scoped
          // to the selected range, which the request now carries.
          const coords = view.coordsAtPos(view.state.selection.main.head);
          setActionMenu({
            x: coords?.left ?? 0,
            y: coords?.bottom ?? 0,
            actions,
          });
          break;
        }
        case "documentSymbol": {
          const symbols = outlineFrom(response.result);
          setOutline(symbols);
          setResult({
            title: "Outline",
            text:
              symbols.length === 0
                ? "The server returned no symbols."
                : `${symbols.length} symbol(s) in the outline.`,
            locations: [],
          });
          break;
        }
      }
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  };

  /**
   * Schema revision 26: accept the inlay hint at (or nearest to) the cursor.
   *
   * The hint widgets stay display-only; this command asks the engine to re-read the hint at that
   * position and prove it carries `textEdits`. The answer is an ordinary edit plan — nothing is
   * written until the user presses "Apply plan" (the same gate as rename/format).
   */
  const acceptInlayHint = async (): Promise<void> => {
    const at = position();
    if (at === null) {
      setError("The editor is not ready for this document.");
      return;
    }
    const hint = inlayHintAt(`${tab.workspace}:${tab.path}`, at.line, at.character);
    const target = hint === null ? at : { line: hint.line, character: hint.character };
    setBusy(true);
    setError(null);
    try {
      const plan = await client.lspEditPreview({
        workspace: tab.workspace,
        action: "inlay_hint",
        path: tab.path,
        position: target,
      });
      setResult({
        title: "Accept inlay hint",
        text: planSummary(plan),
        locations: [],
        plan: { plan_id: plan.plan_id, title: plan.title },
      });
    } catch (failure) {
      // A hint without `textEdits` is display-only: the engine refuses with its reason.
      setError(commandFailureMessage(failure));
    } finally {
      setBusy(false);
    }
  };

  const previewRename = async (): Promise<void> => {
    const at = position();
    if (at === null) {
      setError("Place the cursor on the symbol to rename.");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const plan = await client.lspEditPreview({
        workspace: tab.workspace,
        action: "rename",
        path: tab.path,
        position: at,
        new_name: newName,
      });
      setResult({
        title: "Rename",
        text: planSummary(plan),
        locations: [],
        plan: { plan_id: plan.plan_id, title: plan.title },
      });
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  };

  const applyPlan = async (): Promise<void> => {
    if (result?.plan === undefined) {
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const applied = await client.lspEditApply({
        workspace: tab.workspace,
        plan_id: result.plan.plan_id,
      });
      setResult({
        title: result.title,
        text: `Applied ${result.plan.title}: ${applied.applied.length} file(s) written, ${applied.unchanged.length} unchanged.`,
        locations: [],
      });
      await controller.refreshWorkspaces();
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  };

  /** Preview one action from the selection's code-action menu (the engine re-checks staleness). */
  const previewCodeAction = async (index: number, actions: CodeActionEntry[]): Promise<void> => {
    const at = position();
    const selection = selectionRange();
    if (at === null || selection === null) {
      setError("The editor is not ready for this document.");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const plan = await client.lspEditPreview({
        workspace: tab.workspace,
        action: "code_action",
        path: tab.path,
        position: at,
        index,
        range: selection,
      });
      setResult({
        title: "Code actions",
        text: `${actions.map((action, position_) => `${position_ + 1}. ${action.title}`).join("\n")}\n\n${planSummary(plan)}`,
        locations: [],
        plan: { plan_id: plan.plan_id, title: plan.title },
      });
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  };

  const openSymbol = (row: WorkspaceSymbolRow): void => {
    void controller.openFileAt(tab.workspace, row.path, row.line, row.column);
  };

  const reveal = (location: LocationEntry): void => {
    // The server names files with absolute `file://` paths; the shell's tabs and documents are
    // root-relative. A location outside the workspace root is shown but never opened (the engine
    // would refuse it anyway; this keeps the tab id and the aria wiring valid).
    const rootPath = state.workspaces.items.find((candidate) => candidate.id === tab.workspace)
      ?.root?.path;
    const relative = workspaceRelative(location.path, rootPath);
    if (relative === null) {
      setError(`The location ${location.path} is outside the workspace root.`);
      return;
    }
    void controller.openFileAt(tab.workspace, relative, location.line, location.column);
  };

  const document = state.documents[tab.id];
  const dirty = document?.dirty === true;
  const note = document === undefined ? "" : documentStatusNote(document);

  return (
    <div className="cd-lsp-bar" role="region" aria-label="Language server">
      {/* One chrome row: the breadcrumb path, the dirty marker, the engine's document note and Save.
          The old EditorHeader was a second 37 px band that repeated the same path; the 2026 pass
          folds it into the language bar so the code starts one row higher. */}
      <div className="cd-editor-row">
        <nav className="cd-breadcrumbs" aria-label="Breadcrumb">
          {segments.map((segment, index) => {
            const path = segments.slice(0, index + 1).join("/");
            const last = index === segments.length - 1;
            return (
              <span key={path} className="cd-breadcrumb-item">
                <button
                  type="button"
                  className="cd-breadcrumb"
                  aria-current={last ? "page" : undefined}
                  onClick={() => {
                    if (last) {
                      void controller.openFile(tab.workspace, tab.path);
                    } else {
                      void controller.revealPath(tab.workspace, path);
                    }
                  }}
                >
                  {segment}
                </button>
                {last ? null : <span aria-hidden="true"> › </span>}
              </span>
            );
          })}
        </nav>
        <span className="cd-editor-title" title={tab.path}>
          {dirty ? "●" : ""}
        </span>
        <span className="cd-editor-note" data-testid="document-meta">
          {note}
        </span>
        <button
          type="button"
          className="cd-button cd-editor-save"
          disabled={document === undefined || !canSave(document)}
          onClick={() => {
            void controller.saveTab(tab.id);
          }}
          title="Save (Ctrl/Cmd+S)"
        >
          Save
        </button>
      </div>
      <div className="cd-lsp-actions" role="group" aria-label="Language server actions">
        <Button className="cd-button" isDisabled={busy} onPress={() => void runVerb("hover")}>
          Hover
        </Button>
        <Button className="cd-button" isDisabled={busy} onPress={() => void runVerb("definition")}>
          Definition
        </Button>
        <Button className="cd-button" isDisabled={busy} onPress={() => void runVerb("references")}>
          References
        </Button>
        <MenuTrigger>
          <Button className="cd-button" isDisabled={busy}>
            More actions
          </Button>
          <Popover className="cd-menu-popover">
            <Menu
              aria-label="More language actions"
              onAction={(key) => {
                if (key === "format") {
                  void runVerb("formatting");
                } else if (key === "codeAction") {
                  void runVerb("codeAction");
                } else if (key === "outline") {
                  void runVerb("documentSymbol");
                } else if (key === "inlay") {
                  void acceptInlayHint();
                } else if (key === "symbols") {
                  setPickerOpen(true);
                } else if (key === "rename") {
                  setRenameOpen(!renameOpen);
                }
              }}
            >
              <MenuItem id="format">Format</MenuItem>
              <MenuItem id="codeAction">Code actions</MenuItem>
              <MenuItem id="outline">Outline</MenuItem>
              <MenuItem id="inlay">Accept inlay hint</MenuItem>
              <MenuItem id="symbols">Symbols…</MenuItem>
              <MenuItem id="rename">Rename…</MenuItem>
            </Menu>
          </Popover>
        </MenuTrigger>
        {result?.plan === undefined ? null : (
          <Button className="cd-button" isDisabled={busy} onPress={() => void applyPlan()}>
            Apply plan
          </Button>
        )}
      </div>
      {renameOpen ? (
        <div className="cd-lsp-rename">
          <TextField value={newName} onChange={setNewName} className="cd-field">
            <Label className="cd-field-label">New name</Label>
            <Input className="cd-input" />
          </TextField>
          <Button
            className="cd-button"
            isDisabled={busy || newName.trim().length === 0}
            onPress={() => void previewRename()}
          >
            Preview rename
          </Button>
        </div>
      ) : null}
      {error !== null ? (
        <p className="cd-error" role="alert">
          {error}
        </p>
      ) : null}
      {result === null ? null : (
        <div className="cd-lsp-result" role="status" data-testid="lsp-result">
          <strong>{result.title}</strong>
          <pre className="cd-lsp-result-text">{result.text}</pre>
          {result.locations.length === 0 ? null : (
            <ul className="cd-lsp-locations">
              {result.locations.map((location) => (
                <li key={`${location.path}:${location.line}:${location.column}`}>
                  <button type="button" className="cd-link" onClick={() => reveal(location)}>
                    {location.path}:{location.line}:{location.column}
                  </button>
                </li>
              ))}
            </ul>
          )}
        </div>
      )}
      {pickerOpen ? (
        <WorkspaceSymbolPicker
          workspace={tab.workspace}
          language={languageForTab(tab.path)}
          onOpen={openSymbol}
          onClose={() => setPickerOpen(false)}
        />
      ) : null}
      {actionMenu === null ? null : (
        <ContextMenu
          x={actionMenu.x}
          y={actionMenu.y}
          label="Code actions"
          items={actionMenu.actions.map((action) => ({
            id: String(action.index),
            label: action.preferred ? `${action.title} (preferred)` : action.title,
          }))}
          onAction={(id) => {
            const index = Number(id);
            if (Number.isInteger(index)) {
              void previewCodeAction(index, actionMenu.actions);
            }
          }}
          onClose={() => setActionMenu(null)}
        />
      )}
      {outline === null ? null : (
        <ul className="cd-outline" aria-label="Outline">
          {outline.map((symbol, index) => (
            <li
              key={`${symbol.name}-${index}`}
              style={{ paddingInlineStart: `${symbol.level * 12}px` }}
            >
              <button
                type="button"
                className="cd-link"
                onClick={() => {
                  controller.dispatch({
                    type: "tabs/reveal",
                    tabId: tab.id,
                    line: symbol.line,
                    column: 1,
                  });
                }}
              >
                {symbol.name} <span className="cd-chip">{symbol.kind}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

/** The human text of one command failure (an Error, or the bridge's typed refusal envelope). */
export function commandFailureMessage(failure: unknown): string {
  if (failure instanceof Error) {
    return failure.message;
  }
  if (typeof failure === "object" && failure !== null) {
    const message = (failure as { message?: unknown }).message;
    if (typeof message === "string" && message.length > 0) {
      return message;
    }
    const reason = (failure as { details?: { reason?: unknown } }).details?.reason;
    if (typeof reason === "string" && reason.length > 0) {
      return reason;
    }
  }
  return String(failure);
}

/** The editor's LSP language id for a path (the engine's vocabulary), or null. */
export function languageForTab(path: string): string | null {
  const extension = path.slice(path.lastIndexOf(".") + 1).toLowerCase();
  const known: Record<string, string> = {
    rs: "rust",
    ts: "typescript",
    tsx: "typescriptreact",
    js: "javascript",
    jsx: "javascriptreact",
    py: "python",
    go: "go",
    c: "c",
    h: "c",
    cpp: "cpp",
    cc: "cpp",
    hpp: "cpp",
    cs: "csharp",
    rb: "ruby",
    php: "php",
    css: "css",
    scss: "scss",
    html: "html",
    md: "markdown",
    toml: "toml",
    yaml: "yaml",
    yml: "yaml",
    json: "json",
    sh: "bash",
    ps1: "powershell",
  };
  return known[extension] ?? null;
}

/** The editor's saved-position helper, exported for the split test (same conversion). */
export function offsetFor(view: EditorView, line: number, column: number): number {
  return offsetAt(view.state, { line: line - 1, character: column - 1 });
}

/** Re-exported so tests can pin the breadcrumb parent rule. */
export { parentOf };

/**
 * Turn a server location (usually an absolute path from a `file://` URI) into a workspace-relative
 * path; `null` when it is not under the root. Separators and leading slashes are normalised, and a
 * Windows drive prefix is compared case-insensitively.
 */
export function workspaceRelative(path: string, rootPath: string | undefined): string | null {
  if (!path.startsWith("/") && !/^[A-Za-z]:[\\/]/.test(path)) {
    return path.replace(/^\.\//, "");
  }
  if (rootPath === undefined) {
    return null;
  }
  const normalized = path.replace(/\\/g, "/");
  // A `file:///C:/…` URI decodes to `/C:/…`; the drive-letter form has no leading slash.
  const original = /^\/[A-Za-z]:\//.test(normalized) ? normalized.slice(1) : normalized;
  const root = rootPath.replace(/\\/g, "/").replace(/\/+$/, "");
  const lowerPath = original.toLowerCase();
  const lowerRoot = root.toLowerCase();
  if (lowerPath === lowerRoot) {
    return "";
  }
  if (!lowerPath.startsWith(`${lowerRoot}/`)) {
    return null;
  }
  return original.slice(root.length + 1);
}
