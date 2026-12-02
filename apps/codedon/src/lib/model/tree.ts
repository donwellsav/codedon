/**
 * The file tree view-model: nodes and flattening for React Aria's `Tree`.
 *
 * Virtualisation, roving focus, `aria-activedescendant` and typeahead are React Aria's job; this
 * module only decides *what* is in the tree, so it is testable without a DOM. One `TreeSection` per
 * open workspace, one row per visible entry.
 */
import type { FileEntry } from "../api/generated/FileEntry";

export interface TreeNode {
  /** `workspace:path` — stable across refreshes so focus and selection survive a reload. */
  id: string;
  workspace: string;
  /** Root-relative path ("" is the workspace root). */
  path: string;
  name: string;
  kind: FileEntry["kind"];
  /** The engine's ignore rules exclude this entry (the UI dims it, never hides a present file). */
  ignored: boolean;
  /** The engine's secret classifier matched (a warning flag, not a refusal). */
  sensitive: boolean;
  children: TreeNode[];
  /** True when the last listing of this directory was truncated by the engine's cap. */
  truncated: boolean;
}

export interface TreeState {
  /** The workspace roots, in open order. */
  roots: TreeNode[];
}

export const emptyTree: TreeState = { roots: [] };

export function nodeId(workspace: string, path: string): string {
  return `${workspace}:${path}`;
}

/** The last path segment, or `fallback` for the root. */
export function entryName(path: string, fallback: string): string {
  const segments = path.split("/").filter((segment) => segment.length > 0);
  return segments.at(-1) ?? fallback;
}

/** Directories first, then files; numeric-aware name ordering (the engine sorts, the UI keeps it). */
export function compareNodes(left: TreeNode, right: TreeNode): number {
  const byKind = (left.kind === "directory" ? 0 : 1) - (right.kind === "directory" ? 0 : 1);
  if (byKind !== 0) {
    return byKind;
  }
  return left.name.localeCompare(right.name, undefined, { numeric: true });
}

/** One directory listing as child nodes. */
export function childNodes(workspace: string, entries: FileEntry[]): TreeNode[] {
  return entries
    .map((entry) => ({
      id: nodeId(workspace, entry.path),
      workspace,
      path: entry.path,
      name: entryName(entry.path, "(root)"),
      kind: entry.kind,
      ignored: entry.ignored ?? false,
      sensitive: entry.meta.sensitive ?? false,
      children: [],
      truncated: false,
    }))
    .sort(compareNodes);
}

/** Add a workspace root (idempotent; a second call updates the display name). */
export function ensureRoot(state: TreeState, workspace: string, name: string): TreeState {
  const id = nodeId(workspace, "");
  if (state.roots.some((root) => root.id === id)) {
    return {
      roots: state.roots.map((root) => (root.id === id ? { ...root, name } : root)),
    };
  }
  return {
    roots: [
      ...state.roots,
      {
        id,
        workspace,
        path: "",
        name,
        kind: "directory",
        ignored: false,
        sensitive: false,
        children: [],
        truncated: false,
      },
    ],
  };
}

/** Replace the children of one directory with a fresh listing. */
export function withListing(
  state: TreeState,
  workspace: string,
  parentPath: string,
  entries: FileEntry[],
  truncated: boolean,
): TreeState {
  const parentId = nodeId(workspace, parentPath);
  const children = childNodes(workspace, entries);
  const replace = (node: TreeNode): TreeNode => {
    if (node.id === parentId) {
      return { ...node, children, truncated };
    }
    if (node.children.length === 0) {
      return node;
    }
    return { ...node, children: node.children.map(replace) };
  };
  return { roots: state.roots.map(replace) };
}

/** Find a node by id anywhere in the tree. */
export function findNode(state: TreeState, id: string): TreeNode | null {
  const walk = (nodes: TreeNode[]): TreeNode | null => {
    for (const node of nodes) {
      if (node.id === id) {
        return node;
      }
      const found = walk(node.children);
      if (found !== null) {
        return found;
      }
    }
    return null;
  };
  return walk(state.roots);
}

/** One flattened row of the visible tree (what React Aria renders). */
export interface TreeRow {
  node: TreeNode;
  level: number;
  expandable: boolean;
  expanded: boolean;
}

/** Flatten one workspace's tree to the visible rows. */
export function visibleRows(
  state: TreeState,
  workspace: string,
  expanded: ReadonlySet<string>,
): TreeRow[] {
  const root = state.roots.find((candidate) => candidate.workspace === workspace);
  if (root === undefined) {
    return [];
  }
  const rows: TreeRow[] = [];
  const walk = (nodes: TreeNode[], level: number): void => {
    for (const node of nodes) {
      const expandable = node.kind === "directory";
      const isExpanded = expanded.has(node.id);
      rows.push({ node, level, expandable, expanded: isExpanded });
      if (expandable && isExpanded && node.children.length > 0) {
        walk(node.children, level + 1);
      }
    }
  };
  walk(root.children, 0);
  return rows;
}

/** The default expansion set: the workspace roots (their first level is then visible). */
export function defaultExpanded(state: TreeState): Set<string> {
  return new Set(state.roots.map((root) => root.id));
}
