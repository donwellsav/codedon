/**
 * The command palette's menu model (pure): every intent the shell can dispatch today, in the order
 * the palette shows it, with the ranking function Vitest exercises.
 *
 * The palette is an accessible combobox (`ComboBox` + `Dialog` + `ListBox` from React Aria) — not a
 * div with a keydown listener (research §4.4). The same `UiAction` vocabulary is what the native menu
 * emits (Rust `menu.rs`), so there is exactly one intent list.
 */
import type { UiAction } from "../api/generated/UiAction";

export interface PaletteItem {
  /** The action, plus the shell-side command actions that are not menu items. */
  kind: UiAction["kind"] | "refreshWorkspaces";
  label: string;
  /** Extra search terms (aliases, e.g. "settings" → About). */
  keywords: string[];
  /** The shortcut shown on the right, if any. */
  shortcut: string | null;
}

export const PALETTE_ITEMS: PaletteItem[] = [
  {
    kind: "openWorkspaceDialog",
    label: "Open Workspace…",
    keywords: ["folder", "add", "register", "open"],
    shortcut: "Ctrl/Cmd+O",
  },
  {
    kind: "openCommandPalette",
    label: "Command Palette",
    keywords: ["palette", "commands", "actions"],
    shortcut: "Ctrl/Cmd+K",
  },
  {
    kind: "focusSidebar",
    label: "Focus Sidebar",
    keywords: ["explorer", "tree", "files", "focus"],
    shortcut: "Ctrl/Cmd+0",
  },
  {
    kind: "toggleSidebar",
    label: "Toggle Sidebar",
    keywords: ["explorer", "hide", "show", "sidebar"],
    shortcut: "Ctrl/Cmd+B",
  },
  {
    kind: "restartEngine",
    label: "Restart Engine",
    keywords: ["engine", "daemon", "reconnect", "restart"],
    shortcut: "Ctrl/Cmd+Shift+R",
  },
  {
    kind: "refreshWorkspaces",
    label: "Refresh Workspaces and Files",
    keywords: ["reload", "refresh", "resync", "events"],
    shortcut: null,
  },
  {
    kind: "showAbout",
    label: "About codedon / Diagnostics",
    keywords: ["about", "version", "diagnostics", "log", "support"],
    shortcut: null,
  },
];

/**
 * Rank items for a query: prefix match on label beats a word-prefix beat a substring; keywords
 * count as a weaker match. Deterministic (no `Date`/`Math.random`) so snapshots are stable.
 * An empty query returns the full list in declaration order.
 */
export function rankPalette(query: string, items: PaletteItem[] = PALETTE_ITEMS): PaletteItem[] {
  const needle = query.trim().toLowerCase();
  if (needle.length === 0) {
    return items;
  }
  const scored = items
    .map((item, index) => {
      const label = item.label.toLowerCase();
      let score = 0;
      if (label.startsWith(needle)) {
        score = 100;
      } else if (label.split(/[\s/]+/).some((word) => word.startsWith(needle))) {
        score = 80;
      } else if (label.includes(needle)) {
        score = 60;
      } else if (item.keywords.some((keyword) => keyword.startsWith(needle))) {
        score = 40;
      } else if (item.keywords.some((keyword) => keyword.includes(needle))) {
        score = 20;
      }
      return { item, score, index };
    })
    .filter((entry) => entry.score > 0)
    .sort((left, right) => right.score - left.score || left.index - right.index);
  return scored.map((entry) => entry.item);
}

/** Parse a keyboard event into the shortcut the palette shows (for the shortcut column). */
export function isMacPlatform(userAgent: string): boolean {
  return /Macintosh|Mac OS X/.test(userAgent);
}
