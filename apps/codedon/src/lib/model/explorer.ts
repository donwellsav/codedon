/**
 * The Explorer's action model (phase B8.3): the context menu, the four dialogs and the pure path
 * derivation every one of them needs.
 *
 * The engine owns validation (names, confinement, trust, caps); this module owns what the UI *offers*
 * and the request shapes it sends, so the menu rules are a unit test rather than JSX conditionals.
 */

/** What a context-menu target is. */
export interface ExplorerTarget {
  workspace: string;
  /** Root-relative path (empty = the workspace root). */
  path: string;
  name: string;
  kind: "file" | "directory" | "root";
}

export type ExplorerActionId =
  | "new_file"
  | "new_folder"
  | "rename"
  | "delete"
  | "bulk_rename"
  | "replace_in_file"
  | "copy_path"
  | "reveal";

/** One menu item. */
export interface ExplorerAction {
  id: ExplorerActionId;
  label: string;
  /** True for the destructive verb (the dialog is red and the row is separate). */
  destructive?: boolean;
  /** True when the action opens a dialog. */
  dialog?: boolean;
}

/** The context menu for a target, in presentation order. */
export function explorerActions(target: ExplorerTarget): ExplorerAction[] {
  const actions: ExplorerAction[] = [];
  if (target.kind === "file") {
    actions.push(
      { id: "rename", label: "Rename…", dialog: true },
      { id: "delete", label: "Delete…", dialog: true, destructive: true },
      { id: "replace_in_file", label: "Replace in File…", dialog: true },
    );
  }
  if (target.kind === "directory" || target.kind === "root") {
    actions.push(
      { id: "new_file", label: "New File…", dialog: true },
      { id: "new_folder", label: "New Folder…", dialog: true },
    );
    if (target.kind === "directory") {
      actions.push(
        { id: "rename", label: "Rename…", dialog: true },
        { id: "delete", label: "Delete…", dialog: true, destructive: true },
      );
    }
    actions.push({ id: "bulk_rename", label: "Bulk Rename…", dialog: true });
  }
  actions.push({ id: "copy_path", label: "Copy Relative Path" });
  actions.push({ id: "reveal", label: "Reveal in Explorer" });
  return actions;
}

/** The dialog the shell can have open at once. */
export type ExplorerDialog =
  | {
      kind: "create";
      workspace: string;
      dir: string;
      entry: "file" | "folder";
      name: string;
      error: string | null;
      busy: boolean;
    }
  | {
      kind: "rename";
      workspace: string;
      path: string;
      name: string;
      error: string | null;
      busy: boolean;
    }
  | {
      kind: "delete";
      workspace: string;
      path: string;
      name: string;
      isDir: boolean;
      recursive: boolean;
      busy: boolean;
    }
  | { kind: "bulk"; workspace: string; dir: string };

/** The last path segment of a root-relative path (the root for ""). */
export function basename(path: string): string {
  const segments = splitPath(path);
  return segments.at(-1) ?? "";
}

/** The parent directory of a root-relative path ("" for a top-level entry). */
export function parentOf(path: string): string {
  return splitPath(path).slice(0, -1).join("/");
}

/** Filesystem-safe join of a directory and a child name. */
export function joinPath(dir: string, name: string): string {
  return dir.length === 0 ? name : `${dir}/${name}`;
}

/** Split a root-relative path into non-empty segments. */
export function splitPath(path: string): string[] {
  return path.split("/").filter((segment) => segment.length > 0);
}

/** The language chip the Explorer paints for a file (display only; the engine's index is authority). */
export function languageChip(path: string): string {
  const name = basename(path);
  const index = name.lastIndexOf(".");
  const extension = index >= 0 ? name.slice(index + 1).toLowerCase() : "";
  const known: Record<string, string> = {
    rs: "rust",
    ts: "typescript",
    tsx: "tsx",
    js: "javascript",
    jsx: "jsx",
    json: "json",
    md: "markdown",
    css: "css",
    html: "html",
    py: "python",
    go: "go",
    c: "c",
    h: "c",
    cpp: "cpp",
    toml: "toml",
    yaml: "yaml",
    yml: "yaml",
    sql: "sql",
    sh: "shell",
    ps1: "powershell",
  };
  return known[extension] ?? (extension.length > 0 ? extension : "text");
}

/**
 * A minimal, honest single-name check for the create/rename dialogs.
 *
 * This is a *hint* (the input's immediate feedback); the engine's Windows name rules are the
 * authority and its refusal is what the dialog shows after the call.
 */
export function quickNameHint(name: string): string | null {
  if (name.trim().length === 0) {
    return "Enter a name.";
  }
  if (name === "." || name === "..") {
    return "That is a directory link, not a name.";
  }
  // eslint-disable-next-line no-control-regex -- the Windows name rule refuses control characters
  if (/[<>:"/\\|?*\u0000-\u001f]/.test(name)) {
    return 'A name cannot contain < > : " / \\ | ? * or a control character.';
  }
  if (name.endsWith(".") || name.endsWith(" ")) {
    return "A name cannot end with a dot or a space.";
  }
  return null;
}

/** The request for one `files_mkdir` call (the UI always creates missing ancestors). */
export function mkdirRequest(
  workspace: string,
  dir: string,
  name: string,
): { workspace: string; path: string; parents: boolean } {
  return { workspace, path: joinPath(dir, name), parents: true };
}

/** The request for the Explorer's "New File" (an empty file, never a typo-overwrite). */
export function createFileRequest(
  workspace: string,
  dir: string,
  name: string,
): { workspace: string; path: string; content: string; create: boolean } {
  return { workspace, path: joinPath(dir, name), content: "", create: true };
}

/** The request for one single rename. */
export function renameRequest(
  workspace: string,
  path: string,
  name: string,
): { workspace: string; from: string; to: string; overwrite: boolean } {
  return {
    workspace,
    from: path,
    to: joinPath(parentOf(path), name),
    overwrite: false,
  };
}

/** The request for a delete; a directory's contents require the explicit recursive flag. */
export function deleteRequest(
  workspace: string,
  path: string,
  isDir: boolean,
  recursive: boolean,
): { workspace: string; path: string; recursive: boolean } {
  return { workspace, path, recursive: isDir && recursive };
}

/**
 * The delete dialog's confirmation rule: a directory can only be confirmed after the caller
 * acknowledges the contents, while a file needs no extra acknowledgement.
 */
export function deleteConfirmationValid(
  isDir: boolean,
  acknowledged: boolean,
  recursive: boolean,
): boolean {
  return !isDir || (recursive && acknowledged);
}
