import type { JSX } from "react";
/**
 * The Explorer (phase B8.3): the registered workspaces and the file tree, the context menu, the
 * create/rename/delete dialogs and the bulk-rename dialog.
 *
 * Every state is the engine's: "no engine", "loading", "no workspaces registered", "error" and the
 * real listing. A mutation goes through the typed command layer (`files_mkdir`/`files_write`/
 * `files_rename`/`files_delete`/`files_rename_batch`), then the tree reloads from the engine; the
 * dialog shows the engine's refusal, never a guessed success.
 *
 * The bulk-rename dialog's preview is the pure `lib/model/bulkRename.ts` port (the engine
 * re-validates and executes on `files_rename_batch`; the client is never the authority for a write).
 */
import { useEffect, useMemo, useState } from "react";
import {
  Button,
  Checkbox,
  Dialog,
  Heading,
  Input,
  Label,
  Modal,
  ModalOverlay,
  SearchField,
  Text,
  TextField,
  Tree,
  TreeItem,
  TreeItemContent,
} from "react-aria-components";

import type { FileEntry } from "../lib/api/generated/FileEntry";
import {
  DEFAULT_FIELDS,
  MODE_LABELS,
  MODE_TABS,
  CASE_KINDS,
  CASE_LABELS,
  canApply,
  computePreview,
  countsOf,
  renameBatchRequest,
  type ModeTab,
  type PreviewRow,
  type RenameFields,
  type RenameItem,
  type RenameSpec,
} from "../lib/model/bulkRename";
import { canQueryEngine } from "../lib/model/engineModel";
import {
  basename,
  createFileRequest,
  deleteConfirmationValid,
  deleteRequest,
  explorerActions,
  joinPath,
  languageChip,
  mkdirRequest,
  parentOf,
  quickNameHint,
  renameRequest,
  type ExplorerActionId,
  type ExplorerTarget,
} from "../lib/model/explorer";
import { defaultExpanded, type TreeNode } from "../lib/model/tree";
import { useCommandClient, useShellController, useShellDispatch, useShellState } from "./useShell";
import { ContextMenu } from "./ContextMenu";

interface MenuAnchor {
  target: ExplorerTarget;
  x: number;
  y: number;
}

type EditorEntry = {
  name: string;
  isDir: boolean;
  modifiedMs: number;
};

export function Sidebar(): JSX.Element {
  const state = useShellState();
  const controller = useShellController();
  const dispatch = useShellDispatch();
  const client = useCommandClient();
  const ready = canQueryEngine(state.engine.status);
  const [filter, setFilter] = useState("");
  const [menu, setMenu] = useState<MenuAnchor | null>(null);
  const [dialog, setDialog] = useState<
    | { kind: "create"; workspace: string; dir: string; entry: "file" | "folder" }
    | { kind: "rename"; workspace: string; path: string; name: string }
    | {
        kind: "delete";
        workspace: string;
        path: string;
        name: string;
        isDir: boolean;
      }
    | { kind: "bulk"; workspace: string; dir: string; entries: EditorEntry[] }
    | null
  >(null);

  const expanded = new Set(
    state.expanded.length === 0 ? defaultExpanded(state.tree) : state.expanded,
  );

  const openActions = (
    target: ExplorerTarget,
    event: { clientX: number; clientY: number },
  ): void => {
    setMenu({ target, x: event.clientX, y: event.clientY });
  };

  const createEntry = (workspace: string, dir: string, entry: "file" | "folder"): void => {
    setDialog({ kind: "create", workspace, dir, entry });
  };

  const runAction = (action: ExplorerActionId): void => {
    const target = menu?.target;
    setMenu(null);
    if (target === undefined) {
      return;
    }
    switch (action) {
      case "new_file":
        createEntry(target.workspace, target.kind === "directory" ? target.path : "", "file");
        break;
      case "new_folder":
        createEntry(target.workspace, target.kind === "directory" ? target.path : "", "folder");
        break;
      case "rename":
        setDialog({
          kind: "rename",
          workspace: target.workspace,
          path: target.path,
          name: target.name,
        });
        break;
      case "delete":
        setDialog({
          kind: "delete",
          workspace: target.workspace,
          path: target.path,
          name: target.name,
          isDir: target.kind === "directory",
        });
        break;
      case "bulk_rename": {
        const dir = target.kind === "directory" ? target.path : "";
        const listing = state.listings[`${target.workspace}:${dir}`];
        setDialog({
          kind: "bulk",
          workspace: target.workspace,
          dir,
          entries: (listing?.entries ?? []).map(toEditorEntry),
        });
        void client
          .filesList({ workspace: target.workspace, path: dir })
          .then((response) =>
            setDialog((current) =>
              current?.kind === "bulk"
                ? { ...current, entries: response.entries.map(toEditorEntry) }
                : current,
            ),
          )
          .catch(() => undefined);
        break;
      }
      case "replace_in_file":
        dispatch({ type: "activity/set", activity: "search" });
        dispatch({ type: "sidebar/show" });
        dispatch({
          type: "announce",
          text: `Replace in ${target.path}: open the Search activity.`,
        });
        break;
      case "copy_path":
        void copyPath(target.path, dispatch);
        break;
      case "reveal":
        void controller.revealPath(
          target.workspace,
          target.kind === "directory" ? target.path : parentOf(target.path),
        );
        break;
      default:
        break;
    }
  };

  const renderNodes = (nodes: TreeNode[], level: number): JSX.Element[] =>
    nodes.map((node) => {
      if (filter.trim().length > 0 && !subtreeMatches(node, filter.trim().toLowerCase())) {
        return null as unknown as JSX.Element;
      }
      const isDirectory = node.kind === "directory";
      const isExpanded = expanded.has(node.id);
      const children = isDirectory && isExpanded ? renderNodes(node.children, level + 1) : null;
      const target: ExplorerTarget = {
        workspace: node.workspace,
        path: node.path,
        name: node.name,
        kind: isDirectory ? "directory" : "file",
      };
      return (
        <TreeItem
          key={node.id}
          id={node.id}
          textValue={node.name}
          className="cd-tree-row"
          data-kind={node.kind}
          data-ignored={node.ignored}
          data-sensitive={node.sensitive}
          style={{ paddingInlineStart: `${8 + level * 14}px` }}
          onAction={() => {
            if (isDirectory) {
              void controller.toggleDirectory(node.workspace, node.path);
            } else {
              void controller.openFile(node.workspace, node.path, true);
            }
          }}
        >
          <TreeItemContent>
            <span
              className="cd-tree-entry"
              onClick={(event) => {
                if (isDirectory) {
                  return;
                }
                event.stopPropagation();
                void controller.openFile(node.workspace, node.path, true);
              }}
              onContextMenu={(event) => {
                event.preventDefault();
                openActions(target, event);
              }}
            >
              <span className="cd-tree-glyph" aria-hidden="true">
                {isDirectory ? (isExpanded ? "▾" : "▸") : "·"}
              </span>
              <span className="cd-tree-label">{node.name}</span>
              {isDirectory ? null : <span className="cd-chip">{languageChip(node.path)}</span>}
              {node.ignored ? <span className="cd-chip">ignored</span> : null}
              {node.sensitive ? <span className="cd-chip cd-chip-warn">sensitive</span> : null}
              {node.truncated ? <span className="cd-chip">truncated</span> : null}
              <button
                type="button"
                className="cd-tree-actions"
                aria-label={`Actions for ${node.name}`}
                onClick={(event) => {
                  // A plain button: a nested RAC pressable inside a TreeItem can swallow the press.
                  event.stopPropagation();
                  const rect = event.currentTarget.getBoundingClientRect();
                  openActions(target, { clientX: rect.left, clientY: rect.bottom });
                }}
              >
                ⋯
              </button>
            </span>
          </TreeItemContent>
          {children}
        </TreeItem>
      );
    });

  const roots = state.workspaces.items;
  const activeRoot =
    roots.find((workspace) => workspace.id === state.activeWorkspace) ?? roots[0] ?? null;
  const bulkDialog = dialog?.kind === "bulk" ? dialog : null;

  return (
    <section className="cd-sidebar" aria-label="Explorer">
      <header className="cd-sidebar-header">
        <h2 className="cd-sidebar-title">Explorer</h2>
        <div className="cd-explorer-toolbar" role="group" aria-label="File actions">
          <Button
            className="cd-icon-button"
            aria-label="New file"
            isDisabled={!ready || roots.length === 0}
            onPress={() => {
              const first = roots[0];
              if (first !== undefined) {
                createEntry(first.id, "", "file");
              }
            }}
          >
            ＋
          </Button>
          <Button
            className="cd-icon-button"
            aria-label="New folder"
            isDisabled={!ready || roots.length === 0}
            onPress={() => {
              const first = roots[0];
              if (first !== undefined) {
                createEntry(first.id, "", "folder");
              }
            }}
          >
            ▱
          </Button>
          <Button
            className="cd-icon-button"
            aria-label="Bulk rename"
            isDisabled={!ready || roots.length === 0}
            onPress={() => {
              const first = roots[0];
              if (first !== undefined) {
                setDialog({ kind: "bulk", workspace: first.id, dir: "", entries: [] });
              }
            }}
          >
            ⇄
          </Button>
          <Button
            className="cd-icon-button"
            aria-label="Refresh workspaces and files"
            onPress={() => {
              void controller.refreshWorkspaces();
            }}
            isDisabled={!ready}
          >
            ⟳
          </Button>
        </div>
      </header>

      {roots.length > 0 ? (
        <div className="cd-root-bar">
          <label className="cd-root-select">
            <span className="cd-visually-hidden">Active workspace</span>
            <select
              aria-label="Active workspace"
              value={activeRoot?.id ?? ""}
              onChange={(event) => {
                dispatch({ type: "workspace/activate", id: event.target.value });
              }}
            >
              {roots.map((workspace) => (
                <option key={workspace.id} value={workspace.id}>
                  {workspace.name}
                  {workspace.trusted ? "" : " (untrusted)"}
                </option>
              ))}
            </select>
          </label>
          {activeRoot === null || activeRoot.trusted ? null : (
            <Button
              className="cd-button cd-button-primary"
              onPress={() => {
                void controller.trustWorkspace(activeRoot.id);
              }}
            >
              Trust
            </Button>
          )}
        </div>
      ) : null}

      {activeRoot !== null && !activeRoot.trusted ? (
        <p className="cd-trust-banner" role="status">
          This folder is untrusted. Edits, terminals, jobs and agents stay disabled until you trust
          it.
        </p>
      ) : null}

      {!ready ? (
        <p className="cd-sidebar-note" data-testid="sidebar-engine-state">
          {state.engine.status === null
            ? "Waiting for the engine…"
            : `The engine is ${state.engine.status.state}; workspaces cannot be listed yet.`}
        </p>
      ) : null}

      {state.workspaces.status === "error" ? (
        <p className="cd-sidebar-note cd-error" role="alert">
          {state.workspaces.error}
        </p>
      ) : null}

      {state.workspaces.items.length === 0 && state.workspaces.status === "loaded" ? (
        <div className="cd-sidebar-empty">
          <p className="cd-sidebar-note">No folders open yet.</p>
          <Button
            className="cd-button"
            onPress={() => {
              void controller.openWorkspaceDialog();
            }}
          >
            Open a folder…
          </Button>
        </div>
      ) : null}

      {roots.length > 0 ? (
        <SearchField
          className="cd-search-field"
          aria-label="Filter files"
          value={filter}
          onChange={setFilter}
        >
          <Input placeholder="Filter files…" className="cd-search-input" />
        </SearchField>
      ) : null}

      {roots.length > 0 ? (
        <Tree
          aria-label="Files"
          className="cd-tree"
          selectionMode="single"
          selectedKeys={state.tabs.activeId === null ? new Set() : new Set([state.tabs.activeId])}
          onSelectionChange={(keys) => {
            const [first] = [...keys];
            if (typeof first === "string" && first.includes(":")) {
              void controller.activateTab(first);
            }
          }}
          expandedKeys={expanded}
          onExpandedChange={(keys) => {
            dispatch({
              type: "tree/set-expanded",
              ids: [...keys].filter((key): key is string => typeof key === "string"),
            });
          }}
        >
          {roots.map((workspace) => {
            const root = state.tree.roots.find((candidate) => candidate.workspace === workspace.id);
            if (root === undefined) {
              return (
                <TreeItem
                  key={`${workspace.id}:pending`}
                  id={`${workspace.id}:pending`}
                  textValue={workspace.name}
                  className="cd-tree-row"
                >
                  <TreeItemContent>
                    <span className="cd-tree-label cd-muted">
                      {state.listings[`${workspace.id}:`]?.status === "error"
                        ? "The engine could not list this workspace"
                        : `${workspace.name}: loading…`}
                    </span>
                  </TreeItemContent>
                </TreeItem>
              );
            }
            return (
              <TreeItem
                key={root.id}
                id={root.id}
                textValue={workspace.trusted ? workspace.name : `${workspace.name} (untrusted)`}
                className="cd-tree-row cd-tree-root"
                data-workspace={workspace.id}
                data-active={workspace.id === activeRoot?.id ? "true" : undefined}
              >
                <TreeItemContent>
                  <span
                    className="cd-tree-entry"
                    onContextMenu={(event) => {
                      event.preventDefault();
                      openActions(
                        { workspace: workspace.id, path: "", name: workspace.name, kind: "root" },
                        event,
                      );
                    }}
                  >
                    <span className="cd-tree-label cd-tree-workspace">
                      {workspace.name}
                      {workspace.trusted ? "" : " (untrusted)"}
                    </span>
                    <button
                      type="button"
                      className="cd-tree-actions"
                      aria-label={`Actions for ${workspace.name}`}
                      onClick={(event) => {
                        event.stopPropagation();
                        const rect = event.currentTarget.getBoundingClientRect();
                        openActions(
                          { workspace: workspace.id, path: "", name: workspace.name, kind: "root" },
                          { clientX: rect.left, clientY: rect.bottom },
                        );
                      }}
                    >
                      ⋯
                    </button>
                  </span>
                </TreeItemContent>
                {renderNodes(root.children, 1)}
              </TreeItem>
            );
          })}
        </Tree>
      ) : null}

      {menu === null ? null : (
        <ContextMenu
          x={menu.x}
          y={menu.y}
          label={`Actions for ${menu.target.name}`}
          items={explorerActions(menu.target).map((action) => ({
            id: action.id,
            label: action.label,
            ...(action.destructive === true ? { danger: true } : {}),
          }))}
          onAction={(id) => {
            runAction(id as ExplorerActionId);
          }}
          onClose={() => setMenu(null)}
        />
      )}

      {dialog?.kind === "create" ? (
        <CreateEntryDialog
          entry={dialog.entry}
          dir={dialog.dir}
          onClose={() => setDialog(null)}
          onSubmit={async (name) => {
            if (dialog.entry === "folder") {
              await client.filesMkdir(mkdirRequest(dialog.workspace, dialog.dir, name));
            } else {
              await client.filesWrite(createFileRequest(dialog.workspace, dialog.dir, name));
            }
            setDialog(null);
            await controller.refreshWorkspaces();
            dispatch({ type: "announce", text: `Created ${joinPath(dialog.dir, name)}.` });
          }}
        />
      ) : null}

      {dialog?.kind === "rename" ? (
        <RenameEntryDialog
          name={dialog.name}
          onClose={() => setDialog(null)}
          onSubmit={async (name) => {
            await client.filesRename(renameRequest(dialog.workspace, dialog.path, name));
            setDialog(null);
            await controller.refreshWorkspaces();
            dispatch({ type: "announce", text: `Renamed ${dialog.path} to ${name}.` });
          }}
        />
      ) : null}

      {dialog?.kind === "delete" ? (
        <DeleteEntryDialog
          name={dialog.name}
          isDir={dialog.isDir}
          onClose={() => setDialog(null)}
          onSubmit={async (recursive) => {
            await client.filesDelete(
              deleteRequest(dialog.workspace, dialog.path, dialog.isDir, recursive),
            );
            setDialog(null);
            await controller.refreshWorkspaces();
            dispatch({ type: "announce", text: `Deleted ${dialog.path}.` });
          }}
        />
      ) : null}

      {bulkDialog === null ? null : (
        <BulkRenameDialog
          workspace={bulkDialog.workspace}
          dir={bulkDialog.dir}
          initialEntries={bulkDialog.entries}
          onClose={() => setDialog(null)}
          onApply={async (rows) => {
            const response = await client.filesRenameBatch(
              renameBatchRequest(bulkDialog.workspace, bulkDialog.dir, rows, false),
            );
            setDialog(null);
            await controller.refreshWorkspaces();
            dispatch({
              type: "announce",
              text: response.applied
                ? `Renamed ${response.renamable} entr${response.renamable === 1 ? "y" : "ies"}.`
                : `The engine refused the batch (${response.errors} error(s)).`,
            });
          }}
        />
      )}
    </section>
  );
}

function toEditorEntry(entry: FileEntry): EditorEntry {
  const modified = entry.meta.modified;
  return {
    name: basename(entry.path),
    isDir: entry.kind === "directory",
    modifiedMs: typeof modified === "string" ? Date.parse(modified) || 0 : 0,
  };
}

function subtreeMatches(node: TreeNode, needle: string): boolean {
  if (node.name.toLowerCase().includes(needle) || node.path.toLowerCase().includes(needle)) {
    return true;
  }
  return node.children.some((child) => subtreeMatches(child, needle));
}

async function copyPath(
  path: string,
  dispatch: ReturnType<typeof useShellDispatch>,
): Promise<void> {
  try {
    await navigator.clipboard.writeText(path);
    dispatch({ type: "announce", text: `Copied ${path || "(workspace root)"} to the clipboard.` });
  } catch {
    dispatch({
      type: "announce",
      text: `The clipboard is unavailable; the path is ${path || "(workspace root)"}.`,
    });
  }
}

// ── dialogs ─────────────────────────────────────────────────────────────────────────────────

function ExplorerDialogShell(props: {
  title: string;
  onClose: () => void;
  children: React.ReactNode;
}): JSX.Element {
  return (
    <ModalOverlay
      className="cd-overlay"
      isOpen
      isDismissable
      onOpenChange={(open) => (!open ? props.onClose() : undefined)}
    >
      <Modal className="cd-modal">
        <Dialog className="cd-dialog" aria-label={props.title}>
          {() => (
            <>
              <Heading slot="title" className="cd-dialog-title">
                {props.title}
              </Heading>
              <Text slot="description" className="cd-visually-hidden">
                {props.title}
              </Text>
              <>{props.children}</>
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

function CreateEntryDialog(props: {
  entry: "file" | "folder";
  dir: string;
  onClose: () => void;
  onSubmit: (name: string) => Promise<void>;
}): JSX.Element {
  const [name, setName] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const title = props.entry === "folder" ? "New folder" : "New file";
  const hint = quickNameHint(name);
  return (
    <ExplorerDialogShell title={title} onClose={props.onClose}>
      <p className="cd-muted">
        {props.dir.length === 0 ? "In the workspace root" : `In ${props.dir}`}
      </p>
      <TextField autoFocus value={name} onChange={setName} className="cd-field">
        <Label className="cd-field-label">Name</Label>
        <Input className="cd-input" placeholder={props.entry === "folder" ? "docs" : "notes.md"} />
      </TextField>
      {hint !== null ? <p className="cd-muted">{hint}</p> : null}
      {error !== null ? (
        <p className="cd-error" role="alert">
          {error}
        </p>
      ) : null}
      <div className="cd-dialog-actions">
        <Button
          className="cd-button"
          isDisabled={busy || hint !== null}
          onPress={() => {
            setBusy(true);
            setError(null);
            void props
              .onSubmit(name)
              .catch((failure: unknown) => {
                setError(failure instanceof Error ? failure.message : String(failure));
              })
              .finally(() => setBusy(false));
          }}
        >
          Create
        </Button>
        <Button className="cd-button" onPress={props.onClose}>
          Cancel
        </Button>
      </div>
    </ExplorerDialogShell>
  );
}

function RenameEntryDialog(props: {
  name: string;
  onClose: () => void;
  onSubmit: (name: string) => Promise<void>;
}): JSX.Element {
  const [name, setName] = useState(props.name);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const hint = quickNameHint(name);
  return (
    <ExplorerDialogShell title={`Rename ${props.name}`} onClose={props.onClose}>
      <TextField autoFocus value={name} onChange={setName} className="cd-field">
        <Label className="cd-field-label">New name</Label>
        <Input className="cd-input" />
      </TextField>
      {hint !== null ? <p className="cd-muted">{hint}</p> : null}
      {error !== null ? (
        <p className="cd-error" role="alert">
          {error}
        </p>
      ) : null}
      <div className="cd-dialog-actions">
        <Button
          className="cd-button"
          isDisabled={busy || hint !== null || name === props.name}
          onPress={() => {
            setBusy(true);
            setError(null);
            void props
              .onSubmit(name)
              .catch((failure: unknown) => {
                setError(failure instanceof Error ? failure.message : String(failure));
              })
              .finally(() => setBusy(false));
          }}
        >
          Rename
        </Button>
        <Button className="cd-button" onPress={props.onClose}>
          Cancel
        </Button>
      </div>
    </ExplorerDialogShell>
  );
}

function DeleteEntryDialog(props: {
  name: string;
  isDir: boolean;
  onClose: () => void;
  onSubmit: (recursive: boolean) => Promise<void>;
}): JSX.Element {
  const [acknowledged, setAcknowledged] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const valid = deleteConfirmationValid(props.isDir, acknowledged, props.isDir);
  return (
    <ExplorerDialogShell title={`Delete ${props.name}`} onClose={props.onClose}>
      <p>
        This deletes <code>{props.name}</code> from the workspace. The engine refuses a directory
        with entries unless its contents are acknowledged here.
      </p>
      {props.isDir ? (
        <label className="cd-checkbox-row">
          <Checkbox isSelected={acknowledged} onChange={setAcknowledged}>
            Delete this folder and everything in it
          </Checkbox>
        </label>
      ) : null}
      {error !== null ? (
        <p className="cd-error" role="alert">
          {error}
        </p>
      ) : null}
      <div className="cd-dialog-actions">
        <Button
          className="cd-button cd-button-danger"
          isDisabled={busy || !valid}
          onPress={() => {
            setBusy(true);
            setError(null);
            void props
              .onSubmit(props.isDir)
              .catch((failure: unknown) => {
                setError(failure instanceof Error ? failure.message : String(failure));
              })
              .finally(() => setBusy(false));
          }}
        >
          Delete
        </Button>
        <Button className="cd-button" onPress={props.onClose}>
          Cancel
        </Button>
      </div>
    </ExplorerDialogShell>
  );
}

function BulkRenameDialog(props: {
  workspace: string;
  dir: string;
  initialEntries: readonly EditorEntry[];
  onClose: () => void;
  onApply: (rows: readonly PreviewRow[]) => Promise<void>;
}): JSX.Element {
  const client = useCommandClient();
  const [fields, setFields] = useState<RenameFields>({ ...DEFAULT_FIELDS });
  const [entries, setEntries] = useState<readonly EditorEntry[]>(props.initialEntries);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    // The dialog reads the directory from the engine itself: the preview is never computed from a
    // stale shell listing (and the engine re-validates on Apply regardless).
    let cancelled = false;
    void client
      .filesList({ workspace: props.workspace, path: props.dir })
      .then((response) => {
        if (!cancelled) {
          setEntries(response.entries.map(toEditorEntry));
        }
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [client, props.dir, props.workspace]);
  const items = useMemo<RenameItem[]>(
    () =>
      entries.map((entry) => ({
        name: entry.name,
        isDir: entry.isDir,
        modifiedMs: entry.modifiedMs,
      })),
    [entries],
  );
  const spec = useMemo<RenameSpec>(() => ({ fields, existing: [] }), [fields]);
  const rows = useMemo(() => computePreview(items, spec), [items, spec]);
  const counts = useMemo(() => countsOf(rows), [rows]);
  const set = <K extends keyof RenameFields>(key: K, value: RenameFields[K]): void => {
    setFields((previous) => ({ ...previous, [key]: value }));
  };
  return (
    <ExplorerDialogShell title="Bulk rename" onClose={props.onClose}>
      <div className="cd-mode-tabs" role="tablist" aria-label="Rename mode">
        {MODE_TABS.map((tab) => (
          <button
            key={tab}
            type="button"
            role="tab"
            aria-selected={fields.tab === tab}
            className={fields.tab === tab ? "cd-mode-tab is-active" : "cd-mode-tab"}
            onClick={() => set("tab", tab as ModeTab)}
          >
            {MODE_LABELS[tab]}
          </button>
        ))}
      </div>
      <label className="cd-checkbox-row">
        <Checkbox isSelected={fields.includeExt} onChange={(value) => set("includeExt", value)}>
          Include extension
        </Checkbox>
      </label>
      {fields.tab === "find_replace" ? (
        <div className="cd-field-row">
          <TextField
            value={fields.find}
            onChange={(value) => set("find", value)}
            className="cd-field"
          >
            <Label className="cd-field-label">Find</Label>
            <Input className="cd-input" />
          </TextField>
          <TextField
            value={fields.replace}
            onChange={(value) => set("replace", value)}
            className="cd-field"
          >
            <Label className="cd-field-label">Replace with</Label>
            <Input className="cd-input" />
          </TextField>
          <label className="cd-checkbox-row">
            <Checkbox
              isSelected={fields.caseInsensitive}
              onChange={(value) => set("caseInsensitive", value)}
            >
              Case-insensitive
            </Checkbox>
          </label>
          <label className="cd-checkbox-row">
            <Checkbox isSelected={fields.regex} onChange={(value) => set("regex", value)}>
              Regular expression
            </Checkbox>
          </label>
        </div>
      ) : null}
      {fields.tab === "pattern" ? (
        <div className="cd-field-row">
          <TextField
            value={fields.pattern}
            onChange={(value) => set("pattern", value)}
            className="cd-field"
          >
            <Label className="cd-field-label">
              Pattern (`{"{n}"}`, `{"{n:03}"}`, `{"{name}"}`, `{"{ext}"}`, `{"{date}"}`)
            </Label>
            <Input className="cd-input" />
          </TextField>
          <TextField
            value={String(fields.start)}
            onChange={(value) => set("start", Number(value) || 1)}
            className="cd-field"
          >
            <Label className="cd-field-label">Start</Label>
            <Input className="cd-input" inputMode="numeric" />
          </TextField>
          <TextField
            value={String(fields.step)}
            onChange={(value) => set("step", Number(value) || 1)}
            className="cd-field"
          >
            <Label className="cd-field-label">Step</Label>
            <Input className="cd-input" inputMode="numeric" />
          </TextField>
        </div>
      ) : null}
      {fields.tab === "case" ? (
        <div className="cd-mode-tabs" role="radiogroup" aria-label="Case">
          {CASE_KINDS.map((kind) => (
            <button
              key={kind}
              type="button"
              role="radio"
              aria-checked={fields.caseKind === kind}
              className={fields.caseKind === kind ? "cd-mode-tab is-active" : "cd-mode-tab"}
              onClick={() => set("caseKind", kind)}
            >
              {CASE_LABELS[kind]}
            </button>
          ))}
        </div>
      ) : null}
      {fields.tab === "prefix_suffix" ? (
        <div className="cd-field-row">
          <TextField
            value={fields.prefix}
            onChange={(value) => set("prefix", value)}
            className="cd-field"
          >
            <Label className="cd-field-label">Prefix</Label>
            <Input className="cd-input" />
          </TextField>
          <TextField
            value={fields.suffix}
            onChange={(value) => set("suffix", value)}
            className="cd-field"
          >
            <Label className="cd-field-label">Suffix</Label>
            <Input className="cd-input" />
          </TextField>
        </div>
      ) : null}

      <p className="cd-bulk-counts" data-testid="bulk-rename-counts">
        {counts.renamable} of {counts.total} can be renamed
        {counts.errors > 0 ? ` · ${counts.errors} blocked` : ""}
      </p>
      <div className="cd-bulk-table-wrap">
        <table className="cd-bulk-table" aria-label="Rename preview">
          <thead>
            <tr>
              <th scope="col">Current</th>
              <th scope="col">New</th>
              <th scope="col">Status</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((row) => (
              <tr key={row.name} data-status={row.error !== null ? "blocked" : "ready"}>
                <td>{row.name}</td>
                <td>{row.newName}</td>
                <td>
                  {row.error !== null ? row.error.message : row.changed ? "rename" : "unchanged"}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {error !== null ? (
        <p className="cd-error" role="alert">
          {error}
        </p>
      ) : null}
      <div className="cd-dialog-actions">
        <Button
          className="cd-button"
          isDisabled={busy || !canApply(rows)}
          onPress={() => {
            setBusy(true);
            setError(null);
            void props
              .onApply(rows)
              .catch((failure: unknown) => {
                setError(failure instanceof Error ? failure.message : String(failure));
              })
              .finally(() => setBusy(false));
          }}
        >
          Apply
        </Button>
        <Button className="cd-button" onPress={props.onClose}>
          Cancel
        </Button>
      </div>
    </ExplorerDialogShell>
  );
}
