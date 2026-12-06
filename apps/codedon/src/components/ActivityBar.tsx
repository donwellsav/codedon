import type { JSX } from "react";
/**
 * The activity bar: Home first, the workspace activities, then Settings at the bottom cluster
 * (the old product's placement) and About. Each button dispatches a `CommandId` — the same
 * vocabulary the palette, the menu and the keymap use — so there is no second intent list.
 *
 * The 2026 chrome pass swapped the Unicode glyphs for the inline icon set (`Icons.tsx`) because
 * three of them had no glyph in the Windows/WebKit fallback fonts, grouped the fifteen destinations
 * with hairline dividers so the column can be scanned, and moved the default chord into each
 * tooltip (the chord still comes from the keymap, never from this file).
 */
import type { IconName } from "./Icons";
import { Icon } from "./Icons";
import type { Activity } from "../lib/model/shellReducer";
import { useShellController, useShellDispatch, useShellState } from "./useShell";
import { attentionSourceCount } from "../lib/model/attention";

interface ActivityItem {
  id: Activity | "about";
  label: string;
  glyph: IconName;
  hint: string;
  command?: string;
  /** True when the item sets the activity directly (no command id is needed for it). */
  direct?: boolean;
}

interface ActivityGroup {
  /** A hairline divider before the group; the first group has none. */
  divider: boolean;
  items: readonly ActivityItem[];
}

const GROUPS: readonly ActivityGroup[] = [
  {
    divider: false,
    items: [
      {
        id: "home",
        label: "Home",
        glyph: "home",
        hint: "Welcome, recent workspaces, start checklist, setup",
      },
      {
        id: "explorer",
        label: "Explorer",
        glyph: "files",
        hint: "Workspaces and files (Ctrl+Shift+E)",
        command: "view.explorer",
      },
      {
        id: "search",
        label: "Search",
        glyph: "search",
        hint: "Quick open files; content search uses the engine index (Ctrl+Shift+F)",
        command: "view.search",
      },
      {
        id: "scm",
        label: "Source control",
        glyph: "source-control",
        hint: "Source control: branch, changes, staged hunks, diff, commit, log",
        direct: true,
      },
    ],
  },
  {
    divider: true,
    items: [
      {
        id: "agents",
        label: "Agents",
        glyph: "agents",
        hint: "ACP sessions, transcript, queue, permissions and receipts",
        command: "activity.agents",
      },
      {
        id: "library",
        label: "Library",
        glyph: "library",
        hint: "The scrap library: search, facets, records and evidence",
        command: "activity.library",
      },
      {
        id: "projects",
        label: "Projects",
        glyph: "projects",
        hint: "Projects, clones and scrapbooks: the library → project → artifact loop",
        direct: true,
      },
      {
        id: "receipts",
        label: "Receipts",
        glyph: "receipts",
        hint: "Claims, evidence, verdicts and re-checks",
        command: "activity.receipts",
      },
      {
        id: "jobs",
        label: "Jobs",
        glyph: "jobs",
        hint: "Durable jobs: phases, argv, bounded logs, cancel and retry",
        command: "activity.jobs",
      },
    ],
  },
  {
    divider: true,
    items: [
      {
        id: "problems",
        label: "Problems",
        glyph: "problems",
        hint: "Check results: diagnostics by file",
        command: "activity.problems",
      },
      {
        id: "workflows",
        label: "Workflows",
        glyph: "workflows",
        hint: "Workflow/2 runs: steps, gates, receipts",
        command: "activity.workflows",
      },
      {
        id: "changes",
        label: "Changes",
        glyph: "changes",
        hint: "Staged changes: diff, apply, discard and the sandbox probe",
        command: "activity.changes",
      },
      {
        id: "tools",
        label: "Tools",
        glyph: "tools",
        hint: "Tasks, tool integrations, convert, recipes and the security scan",
        command: "activity.tools",
      },
    ],
  },
  {
    divider: true,
    items: [
      {
        // Schema revision 22: the desktop inspector (windows, accessibility tree, screenshot,
        // semantic actions, tier-T2 raw input behind a consent gate, and the action log).
        id: "inspect",
        label: "Inspect",
        glyph: "inspect",
        hint: "Desktop apps: windows, accessibility tree, screenshot, actions and the action log",
        direct: true,
      },
      {
        // Schema revision 25: the offline Help activity (searchable with `/` focus).
        id: "help",
        label: "Help",
        glyph: "help",
        hint: "Offline help topics: keyboard, terminal, agents, receipts, library, projects, search, debug, computer (F1)",
        direct: true,
      },
    ],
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

  const render = (item: ActivityItem): JSX.Element => {
    const badge =
      item.id === "agents"
        ? attentionSourceCount(state.attention, "agent")
        : item.id === "jobs"
          ? attentionSourceCount(state.attention, "job")
          : item.id === "problems"
            ? attentionSourceCount(state.attention, "problems")
            : 0;
    return (
      <li key={item.id}>
        <button
          type="button"
          className="cd-activity-button"
          aria-pressed={isActive(item)}
          aria-label={item.label}
          title={item.hint}
          data-activity={item.id}
          onClick={() => activate(item)}
        >
          <Icon name={item.glyph} size={19} />
        </button>
        {badge === 0 ? null : (
          <span className="cd-activity-badge" aria-hidden="true">
            {badge > 9 ? "9+" : badge}
          </span>
        )}
      </li>
    );
  };

  return (
    <nav className="cd-activity" aria-label="Primary">
      {GROUPS.map((group, index) => (
        <ul
          key={group.items[0]?.id ?? index}
          className="cd-activity-list"
          {...(index === 0 ? {} : { "data-group": String(index) })}
        >
          {group.items.map(render)}
        </ul>
      ))}
      <ul className="cd-activity-list cd-activity-bottom">
        <li>
          <button
            type="button"
            className="cd-activity-button"
            aria-label="Debug"
            title="Toggle the Debug dock: adapters, breakpoints, stack, scopes, variables and console (Ctrl+Shift+D)"
            onClick={() => controller.runCommand("dock.debug")}
          >
            <Icon name="debug" size={19} />
          </button>
        </li>
        <li>
          <button
            type="button"
            className="cd-activity-button"
            aria-pressed={state.activity === "settings"}
            aria-label="Settings"
            title="Settings: appearance, editor, keys, workspace, agents, help, about (Ctrl+,)"
            onClick={() => controller.runCommand("settings.open")}
          >
            <Icon name="settings" size={19} />
          </button>
        </li>
        <li>
          <button
            type="button"
            className="cd-activity-button"
            aria-pressed={state.aboutOpen}
            aria-label="About and diagnostics"
            title="Version, commit, licences, update status, doctor"
            onClick={() => controller.runCommand("about.open")}
          >
            <Icon name="info" size={19} />
          </button>
        </li>
      </ul>
    </nav>
  );
}
