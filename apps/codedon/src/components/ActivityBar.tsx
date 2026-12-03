import type { JSX } from "react";
/**
 * The activity bar: three destinations (Explorer, Search, About/diagnostics) as a labelled toolbar.
 * Search is a placeholder in step 6 because the engine's index arrives at step 8 — and it says so
 * instead of pretending to search.
 */
import type { Activity } from "../lib/model/shellReducer";
import { useShellController, useShellDispatch, useShellState } from "./useShell";

interface ActivityItem {
  id: Activity | "about" | "debug";
  label: string;
  glyph: string;
  hint: string;
  available: boolean;
}

const ITEMS: ActivityItem[] = [
  { id: "explorer", label: "Explorer", glyph: "▤", hint: "Worspaces and files", available: true },
  {
    id: "search",
    label: "Search",
    glyph: "⌕",
    hint: "Quick open files; content search uses the engine index",
    available: true,
  },
  {
    id: "agents",
    label: "Agents",
    glyph: "✳",
    hint: "ACP sessions, transcript, queue, permissions, receipts and MCP status",
    available: true,
  },
  {
    id: "library",
    label: "Library",
    glyph: "▦",
    hint: "The scrap library: search, facets, records, evidence, context packs and verification",
    available: true,
  },
  {
    id: "receipts",
    label: "Receipts",
    glyph: "◈",
    hint: "Claims, evidence, derived verdicts, re-checks, export, signing and commit attachment",
    available: true,
  },
  {
    id: "jobs",
    label: "Jobs",
    glyph: "⧖",
    hint: "Durable jobs: phases, redacted argv, bounded logs, cancel and retry",
    available: true,
  },
  {
    id: "problems",
    label: "Problems",
    glyph: "⚠",
    hint: "Check results: cargo diagnostics by file, with counted errors/warnings",
    available: true,
  },
  {
    id: "workflows",
    label: "Workflows",
    glyph: "⛓",
    hint: "Workflow/2 runs: steps, durable gates with approve/deny, receipts",
    available: true,
  },
  {
    id: "changes",
    label: "Changes",
    glyph: "±",
    hint: "Staged changes: diff, per-file apply, discard, and the measured sandbox probe",
    available: true,
  },
  {
    id: "tools",
    label: "Tools",
    glyph: "⚒",
    hint: "Tasks, tool integrations, convert, recipes and the security scan",
    available: true,
  },
  {
    id: "debug",
    label: "Debug",
    glyph: "◉",
    hint: "Debug dock: adapters, breakpoints, stack, scopes, variables, console (Ctrl+Shift+D)",
    available: true,
  },
  {
    id: "about",
    label: "About and diagnostics",
    glyph: "ⓘ",
    hint: "Versions, engine paths, log",
    available: true,
  },
];

export function ActivityBar(): JSX.Element {
  const state = useShellState();
  const dispatch = useShellDispatch();
  const controller = useShellController();

  return (
    <nav className="cd-activity" aria-label="Primary">
      <ul className="cd-activity-list">
        {ITEMS.map((item) => {
          const isActive =
            item.id === state.activity ||
            (item.id === "about" && state.aboutOpen) ||
            (item.id === "debug" && state.bottom === "debug");
          return (
            <li key={item.id}>
              <button
                type="button"
                className="cd-activity-button"
                aria-pressed={isActive}
                aria-label={item.label}
                title={item.hint}
                disabled={!item.available}
                onClick={() => {
                  if (item.id === "about") {
                    controller.dispatchUiAction({ kind: "showAbout" });
                    return;
                  }
                  if (item.id === "explorer") {
                    dispatch({ type: "activity/set", activity: "explorer" });
                    dispatch({ type: "sidebar/show" });
                  } else if (item.id === "search") {
                    dispatch({ type: "activity/set", activity: "search" });
                    dispatch({ type: "sidebar/show" });
                  } else if (item.id === "agents") {
                    dispatch({ type: "activity/set", activity: "agents" });
                    dispatch({ type: "sidebar/hide" });
                  } else if (item.id === "library") {
                    dispatch({ type: "activity/set", activity: "library" });
                    dispatch({ type: "sidebar/hide" });
                  } else if (item.id === "receipts") {
                    dispatch({ type: "activity/set", activity: "receipts" });
                    dispatch({ type: "sidebar/hide" });
                  } else if (item.id === "jobs") {
                    dispatch({ type: "activity/set", activity: "jobs" });
                    dispatch({ type: "sidebar/hide" });
                  } else if (item.id === "problems") {
                    dispatch({ type: "activity/set", activity: "problems" });
                    dispatch({ type: "sidebar/hide" });
                  } else if (item.id === "workflows") {
                    dispatch({ type: "activity/set", activity: "workflows" });
                    dispatch({ type: "sidebar/hide" });
                  } else if (item.id === "changes") {
                    dispatch({ type: "activity/set", activity: "changes" });
                    dispatch({ type: "sidebar/hide" });
                  } else if (item.id === "tools") {
                    dispatch({ type: "activity/set", activity: "tools" });
                    dispatch({ type: "sidebar/hide" });
                  } else if (item.id === "debug") {
                    // The Debug panel is the bottom dock's tab (it keeps the editor visible above).
                    dispatch({ type: "bottom/toggle", panel: "debug" });
                  }
                }}
              >
                <span aria-hidden="true">{item.glyph}</span>
              </button>
            </li>
          );
        })}
      </ul>
    </nav>
  );
}
