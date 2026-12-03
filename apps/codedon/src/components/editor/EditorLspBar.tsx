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
import { Button, Input, Label, TextField } from "react-aria-components";
import type { EditorView } from "@codemirror/view";

import { useCommandClient, useShellController, useShellState } from "../useShell";
import type { Tab } from "../../lib/model/tabs";
import { parentOf, splitPath } from "../../lib/model/explorer";
import {
  hoverText,
  locationsFrom,
  outlineFrom,
  planSummary,
  type LocationEntry,
  type OutlineSymbol,
} from "../../lib/lsp/model";
import { offsetAt, positionAt } from "./lspExtensions";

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

  const segments = useMemo(() => splitPath(tab.path), [tab.path]);

  const position = (): { line: number; character: number } | null => {
    const view = getView();
    if (view === null) {
      return null;
    }
    return positionAt(view.state, view.state.selection.main.head);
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
      const response = await client.lspRequest({
        workspace: tab.workspace,
        path: tab.path,
        method,
        position: at,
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
          const actions = normalizeCodeActions(response.result);
          if (actions.length === 0) {
            setResult({
              title: "Code actions",
              text: "The server offered no code action at the cursor.",
              locations: [],
            });
            break;
          }
          setResult({
            title: "Code actions",
            text: actions.map((action, index) => `${index + 1}. ${action.title}`).join("\n"),
            locations: [],
          });
          // Offer the first action's edit as a preview: the list itself is shown above.
          const plan = await client.lspEditPreview({
            workspace: tab.workspace,
            action: "code_action",
            path: tab.path,
            position: at,
            index: 0,
            range: {
              start: { line: at.line, character: at.character },
              end: { line: at.line, character: at.character },
            },
          });
          setResult({
            title: "Code actions",
            text: `${actions.map((action, index) => `${index + 1}. ${action.title}`).join("\n")}\n\n${planSummary(plan)}`,
            locations: [],
            plan: { plan_id: plan.plan_id, title: plan.title },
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

  return (
    <div className="cd-lsp-bar" role="region" aria-label="Language server">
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
        <Button className="cd-button" isDisabled={busy} onPress={() => void runVerb("formatting")}>
          Format
        </Button>
        <Button className="cd-button" isDisabled={busy} onPress={() => void runVerb("codeAction")}>
          Code actions
        </Button>
        <Button
          className="cd-button"
          isDisabled={busy}
          onPress={() => void runVerb("documentSymbol")}
        >
          Outline
        </Button>
        <Button
          className="cd-button"
          isDisabled={busy}
          onPress={() => {
            setRenameOpen(!renameOpen);
          }}
        >
          Rename…
        </Button>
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

/** The `codeAction` result's titles, defensively (the server's own schema). */
function normalizeCodeActions(result: unknown): Array<{ title: string }> {
  if (!Array.isArray(result)) {
    return [];
  }
  return result
    .map((entry) => {
      if (typeof entry !== "object" || entry === null) {
        return null;
      }
      const title = (entry as { title?: unknown }).title;
      return typeof title === "string" ? { title } : null;
    })
    .filter((entry): entry is { title: string } => entry !== null);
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
  const original = path.replace(/\\/g, "/");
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
