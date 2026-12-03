/**
 * The shared bottom-dock primitive's descriptor model (phase B5, research §10.2).
 *
 * The dock is the one panel container several phases need: B4 mounts Debug, B5 mounts
 * Tasks/Tools/Output, and B6's settings/search work adds tabs the same way. The primitive is
 * therefore **data-first**: a descriptor says what tab exists, and `Dock` renders React Aria
 * `Tabs` over the descriptors. There is no second panel invention.
 *
 * This module is pure (no React, no IPC) so the tab set, the toggle rules and the announcement can
 * be tested without a DOM; `src/components/dock/Dock.tsx` is the only renderer.
 */

/** The panels the dock can host today. New tabs are added here and in `DOCK_TABS`. */
export type DockPanelId = "tasks" | "tools" | "output" | "debug" | "terminal" | "problems";

/** One tab: the accessible name, the panel's own label and its chord hint. */
export interface DockTabDescriptor {
  /** Stable id: the reducer key, the tab key and the panel key are all this. */
  id: DockPanelId;
  /** The tab's text (also its accessible name). */
  label: string;
  /** The tabpanel's accessible name; defaults to `label` when omitted. */
  panelLabel: string;
  /** A chord hint shown in the tab's `title`; not a keyboard handler. */
  shortcut?: string;
  /** One sentence: what the panel is for (its `title` and the empty state use it). */
  hint: string;
}

/** The dock's tab set, in presentation order: the B5 tabs, then B4's Debug. */
export const DOCK_TABS: readonly DockTabDescriptor[] = [
  {
    id: "tasks",
    label: "Tasks",
    panelLabel: "Tasks",
    hint: "Detected project tasks: pick one, run it as a durable job and tail its log",
  },
  {
    id: "tools",
    label: "Tools",
    panelLabel: "Tools",
    hint: "Detected tool integrations and their actions; consent covers the mutating tier",
  },
  {
    id: "output",
    label: "Output",
    panelLabel: "Output",
    hint: "The most recent durable job's bounded log tail",
  },
  {
    id: "debug",
    label: "Debug",
    panelLabel: "Debug",
    shortcut: "Ctrl+Shift+D",
    hint: "Debug adapters, breakpoints, stack, scopes, variables and console",
  },
  // Phase B8.2: the terminal is a dock panel, not a separate surface: one container (phase B5's)
  // hosts it beside Tasks/Tools/Output/Debug.
  {
    id: "terminal",
    label: "Terminal",
    panelLabel: "Terminal",
    shortcut: "Ctrl+Shift+J",
    hint: "Durable terminal sessions, the agent/TUI launcher, the needs-you inbox and transcripts",
  },
  // Phase B8.5: the Problems panel is also a dock tab (the old IDE's bottom-dock Problems); the
  // activity-bar Problems surface and this tab render the same merged list.
  {
    id: "problems",
    label: "Problems",
    panelLabel: "Problems",
    hint: "LSP and cargo-check diagnostics with source/severity filters; every row navigates",
  },
] as const;

/** The dock's state: whether it is open and which tab is selected. */
export interface DockState {
  open: boolean;
  active: DockPanelId;
}

/** Closed, with a deterministic remembered tab (B6 can persist `active` in settings). */
export const dockInitialState: DockState = { open: false, active: "tasks" };

/** The descriptor for an id, or `null` for an id this build does not know. */
export function dockTabById(id: string): DockTabDescriptor | null {
  return DOCK_TABS.find((tab) => tab.id === id) ?? null;
}

/** The accessible name of a panel; used by the tabpanel and the region. */
export function dockPanelLabel(id: DockPanelId): string {
  return dockTabById(id)?.panelLabel ?? id;
}

/** Toggle a panel: opening a different panel opens the dock on it; the active one closes it. */
export function toggleDock(state: DockState, panel: DockPanelId): DockState {
  if (state.open && state.active === panel) {
    return { ...state, open: false };
  }
  return { open: true, active: panel };
}

/** Open the dock on a panel (idempotent). */
export function openDock(state: DockState, panel: DockPanelId): DockState {
  return { ...state, open: true, active: panel };
}

/** Close the dock, keeping the remembered tab. */
export function closeDock(state: DockState): DockState {
  return { ...state, open: false };
}

/** Activate a tab (the dock is opened by the caller's effect; activating implies open). */
export function activateDock(state: DockState, panel: DockPanelId): DockState {
  return { ...state, open: true, active: panel };
}

/** The announcement the shell's live region makes when the dock changes. */
export function dockAnnouncement(state: DockState, previous: DockState): string | null {
  if (!state.open && previous.open) {
    return "Bottom dock closed.";
  }
  if (state.open && (!previous.open || state.active !== previous.active)) {
    return `${dockPanelLabel(state.active)} panel opened in the bottom dock.`;
  }
  return null;
}
