import type { JSX } from "react";
/**
 * The activity bar: Home first, the workspace activities, then Settings at the bottom cluster
 * (the old product's placement) and About. Each button dispatches a `CommandId` — the same
 * vocabulary the palette, the menu and the keymap use — so there is no second intent list.
 */
import type { Activity } from "../lib/model/shellReducer";
import { useShellController, useShellDispatch, useShellState } from "./useShell";

interface ActivityItem {
  id: Activity | "about";
  label: string;
  glyph: string;
  hint: string;
  command?: string;
  /** True when the item sets the activity directly (no command id is needed for it). */
  direct?: boolean;
}

const TOP_ITEMS: ActivityItem[] = [
  {
    id: "home",
    label: "Home",
    glyph: "⌂",
    hint: "Welcome, recent workspaces, start checklist, setup",
  },
  {
    id: "explorer",
    label: "Explorer",
    glyph: "▤",
    hint: "Workspaces and files",
    command: "view.explorer",
  },
  {
    id: "search",
    label: "Search",
    glyph: "⌕",
    hint: "Quick open files; content search uses the engine index",
    command: "view.search",
  },
  {
    id: "scm",
    label: "Source control",
    glyph: "⑂",
    hint: "Source control: branch, changes, staged hunks, diff, commit, log",
    direct: true,
  },
  {
    id: "agents",
    label: "Agents",
    glyph: "✳",
    hint: "ACP sessions, transcript, queue, permissions and receipts",
    command: "activity.agents",
  },
  {
    id: "library",
    label: "Library",
    glyph: "▦",
    hint: "The scrap library: search, facets, records and evidence",
    command: "activity.library",
  },
  {
    id: "projects",
    label: "Projects",
    glyph: "◱",
    hint: "Projects, clones and scrapbooks: the library → project → artifact loop",
    direct: true,
  },
  {
    id: "receipts",
    label: "Receipts",
    glyph: "◈",
    hint: "Claims, evidence, verdicts and re-checks",
    command: "activity.receipts",
  },
  {
    id: "jobs",
    label: "Jobs",
    glyph: "⧖",
    hint: "Durable jobs: phases, argv, bounded logs, cancel and retry",
    command: "activity.jobs",
  },
  {
    id: "problems",
    label: "Problems",
    glyph: "⚠",
    hint: "Check results: diagnostics by file",
    command: "activity.problems",
  },
  {
    id: "workflows",
    label: "Workflows",
    glyph: "⛓",
    hint: "Workflow/2 runs: steps, gates, receipts",
    command: "activity.workflows",
  },
  {
    id: "changes",
    label: "Changes",
    glyph: "±",
    hint: "Staged changes: diff, apply, discard and the sandbox probe",
    command: "activity.changes",
  },
  {
    id: "tools",
    label: "Tools",
    glyph: "⚒",
    hint: "Tasks, tool integrations, convert, recipes and the security scan",
    command: "activity.tools",
  },
  {
    // Schema revision 22: the desktop inspector (windows, accessibility tree, screenshot, semantic
    // actions, tier-T2 raw input behind a consent gate, and the action log). Direct like SCM and
    // Projects: it is a destination, not a command with a keybinding.
    id: "inspect",
    label: "Inspect",
    glyph: "◫",
    hint: "Desktop apps: windows, accessibility tree, screenshot, actions and the action log",
    direct: true,
  },
  {
    // Schema revision 25: the offline Help activity. Direct like SCM/Projects/Inspect: it is a
    // destination, not a command with a keybinding (the catalog is searchable with `/` focus).
    id: "help",
    label: "Help",
    glyph: "?",
    hint: "Offline help topics: keyboard, terminal, agents, receipts, library, projects, search, debug, computer",
    direct: true,
  },
];

export function ActivityBar(): JSX.Element {
  const state = useShellState();
  const dispatch = useShellDispatch();
  const controller = useShellController();

  const activate = (item: ActivityItem): void => {
    if (item.id === "about") {
      controller.runCommand("about.open");
      return;
    }
    if (item.command !== undefined) {
      controller.runCommand(item.command);
      return;
    }
    if (item.direct === true) {
      dispatch({ type: "activity/set", activity: item.id });
      return;
    }
    controller.runtime.run(`view.${item.id}`);
    dispatch({ type: "activity/set", activity: item.id });
  };

  const isActive = (item: ActivityItem): boolean =>
    item.id === "about" ? state.aboutOpen : state.activity === item.id;

  const render = (item: ActivityItem): JSX.Element => (
    <li key={item.id}>
      <button
        type="button"
        className="cd-activity-button"
        aria-pressed={isActive(item)}
        aria-label={item.label}
        title={item.hint}
        onClick={() => activate(item)}
      >
        <span aria-hidden="true">{item.glyph}</span>
      </button>
    </li>
  );

  return (
    <nav className="cd-activity" aria-label="Primary">
      <ul className="cd-activity-list">{TOP_ITEMS.map(render)}</ul>
      <ul className="cd-activity-list cd-activity-bottom">
        <li>
          <button
            type="button"
            className="cd-activity-button"
            aria-label="Debug"
            title="Toggle the Debug dock: adapters, breakpoints, stack, scopes, variables and console"
            onClick={() => controller.runCommand("dock.debug")}
          >
            <span aria-hidden="true">◉</span>
          </button>
        </li>
        <li>
          <button
            type="button"
            className="cd-activity-button"
            aria-pressed={state.activity === "settings"}
            aria-label="Settings"
            title="Settings: appearance, editor, keys, workspace, agents, help, about"
            onClick={() => controller.runCommand("settings.open")}
          >
            <span aria-hidden="true">⚙</span>
          </button>
        </li>
        {render({
          id: "about",
          label: "About and diagnostics",
          glyph: "ⓘ",
          hint: "Version, commit, licences, update status, doctor",
        })}
      </ul>
    </nav>
  );
}
