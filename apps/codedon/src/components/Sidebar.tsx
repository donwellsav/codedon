import type { JSX } from "react";
/**
 * The sidebar: registered workspaces and the file tree.
 *
 * Every state is the engine's: "no engine", "loading", "no workspaces registered", "error" and the
 * real listing. The placeholder never claims connectivity it does not have.
 */
import { Button, Tree, TreeItem, TreeItemContent } from "react-aria-components";

import type { TreeNode } from "../lib/model/tree";
import { canQueryEngine } from "../lib/model/engineModel";
import { defaultExpanded } from "../lib/model/tree";
import { useShellController, useShellDispatch, useShellState } from "./useShell";

export function Sidebar(): JSX.Element {
  const state = useShellState();
  const controller = useShellController();
  const dispatch = useShellDispatch();
  const ready = canQueryEngine(state.engine.status);
  const expanded = new Set(
    state.expanded.length === 0 ? defaultExpanded(state.tree) : state.expanded,
  );

  const renderNodes = (nodes: TreeNode[], level: number): JSX.Element[] =>
    nodes.map((node) => {
      const isDirectory = node.kind === "directory";
      const isExpanded = expanded.has(node.id);
      const children = isDirectory && isExpanded ? renderNodes(node.children, level + 1) : null;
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
              void controller.openFile(node.workspace, node.path);
            }
          }}
        >
          <TreeItemContent>
            <span className="cd-tree-glyph" aria-hidden="true">
              {isDirectory ? (isExpanded ? "▾" : "▸") : "·"}
            </span>
            <span className="cd-tree-label">{node.name}</span>
            {node.ignored ? <span className="cd-chip">ignored</span> : null}
            {node.sensitive ? <span className="cd-chip cd-chip-warn">sensitive</span> : null}
            {node.truncated ? <span className="cd-chip">truncated</span> : null}
          </TreeItemContent>
          {children}
        </TreeItem>
      );
    });

  return (
    <section className="cd-sidebar" aria-label="Explorer">
      <header className="cd-sidebar-header">
        <h2 className="cd-sidebar-title">Explorer</h2>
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
      </header>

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
          <p className="cd-sidebar-note">No workspaces registered yet.</p>
          <Button
            className="cd-button"
            onPress={() => {
              void controller.openWorkspaceDialog();
            }}
          >
            Open Workspace…
          </Button>
        </div>
      ) : null}

      {state.workspaces.items.length > 0 ? (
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
          {state.workspaces.items.map((workspace) => {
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
              >
                <TreeItemContent>
                  <span className="cd-tree-label cd-tree-workspace">
                    {workspace.name}
                    {workspace.trusted ? "" : " (untrusted)"}
                  </span>
                </TreeItemContent>
                {renderNodes(root.children, 1)}
              </TreeItem>
            );
          })}
        </Tree>
      ) : null}
    </section>
  );
}
