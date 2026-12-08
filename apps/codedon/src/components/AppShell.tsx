/**
 * The window shell: layout, global shortcuts and the keyboard/screen-reader landmarks.
 *
 * Layout: activity bar · sidebar · main area (banner, tab strip, editor) · status bar. The tab strip
 * is a React Aria `Tabs` (real tab semantics, roving focus, `aria-controls`); the tree is React Aria
 * `Tree`.
 */
import type { CSSProperties, JSX } from "react";
import { lazy, Suspense, useEffect, useState } from "react";

import "./shell.css";

import { ActivityBar } from "./ActivityBar";
import { DockResizer, SidebarResizer, useChromeLayout } from "./ChromeResizers";
import { HomeView } from "./home/HomeView";
import { SettingsView } from "./settings/SettingsView";
import { AgentPanel } from "./agent/AgentPanel";
import { AboutDialog } from "./AboutDialog";
import { CommandPalette } from "./CommandPalette";
import { EmptyEditor } from "./EmptyEditor";
import { ClosePrompt } from "./ClosePrompt";
import { AttentionCenter } from "./AttentionCenter";
import { onCloseRequested } from "../lib/api/transport";
import { DebugView } from "./dap/DebugView";
import { Dock } from "./dock/Dock";
import { TerminalDock } from "./terminal/TerminalDock";
import { EngineBanner } from "./EngineBanner";
import { ChangesView } from "./b3/ChangesView";
import { JobsView } from "./b3/JobsView";
import { ProblemsView } from "./b3/ProblemsView";
import { WorkflowsView } from "./b3/WorkflowsView";
import { WorkView } from "./WorkView";
import { LibraryView } from "./library/LibraryView";
import { ProjectsView } from "./projects/ProjectsView";
import { ReceiptsView } from "./receipts/ReceiptsView";
import { SearchSidebar } from "./SearchSidebar";
import { Sidebar } from "./Sidebar";
import { StatusBar } from "./StatusBar";
import { TabSwitcher } from "./TabSwitcher";
import { ToolsView } from "./b5/ToolsView";
import { ScmView } from "./scm/ScmView";
import { InspectView } from "./inspect/InspectView";
import { HelpView } from "./help/HelpView";
import { OutputPanel, TasksPanel } from "./b5/TasksPanel";
import { ToolsPanel } from "./b5/ToolsPanel";
import { DOCK_TABS, type DockPanelId } from "../lib/model/dock";
import { resolvedTheme } from "../lib/model/settings";
import { useShellController, useShellDispatch, useShellState } from "./useShell";

// The editor workspace (tabs, split panes and CodeMirror) is a separate chunk: the initial route
// must not ship it (step-7 hand-off item 7 / G7-12). The chunk is requested the first time at least
// one tab exists; after that the editor mounts eagerly and synchronously inside the pane.
const EditorWorkspace = lazy(() =>
  import("./editor/EditorWorkspace").then((module) => ({ default: module.EditorWorkspace })),
);

/**
 * The activities that are whole main-area destinations rather than a sidebar view. The sidebar (and
 * its resize handle) exists only outside this set, so the condition is named once instead of being
 * repeated in the render tree.
 */
const MAIN_AREA_ACTIVITIES: ReadonlySet<string> = new Set([
  "agents",
  "work",
  "library",
  "projects",
  "receipts",
  "jobs",
  "problems",
  "workflows",
  "changes",
  "tools",
  "scm",
  "inspect",
  "help",
  "home",
  "settings",
]);

export function AppShell(): JSX.Element {
  const state = useShellState();
  const controller = useShellController();
  // Announcements are for people, not only screen readers. A short visible toast mirrors the
  // aria-live narration and clears itself; the state itself stays the durable record.
  const [toast, setToast] = useState<string | null>(null);
  useEffect(() => {
    if (state.announcement === null || state.attentionMuted) {
      return;
    }
    setToast(state.announcement);
    const timer = setTimeout(() => setToast(null), 5000);
    return () => clearTimeout(timer);
  }, [state.announcement, state.attentionMuted]);
  // Native window close: prevent the close, then reuse the dirty-buffer guard. A clean window quits
  // immediately through the typed `app_exit` command; a dirty one opens the same Save/Don't/Cancel
  // dialog and only exits after it resolves.
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    void onCloseRequested((event) => {
      event.preventDefault();
      void controller.requestAppQuit();
    }).then((stop) => {
      unlisten = stop;
    });
    return () => unlisten?.();
  }, [controller]);
  const dispatch = useShellDispatch();
  const layout = useChromeLayout();
  const sidebarMode: "search" | "explorer" | null = !state.sidebarVisible
    ? null
    : MAIN_AREA_ACTIVITIES.has(state.activity)
      ? null
      : state.activity === "search"
        ? "search"
        : "explorer";
  const shellStyle = {
    "--sidebar-width": `${layout.sidebarWidth}px`,
    "--dock-height": `${layout.dockPercent}%`,
  } as CSSProperties;

  useEffect(() => {
    // Warm the editor chunk shortly after the shell is interactive, without putting CodeMirror in
    // the initial route (G7-12): the chunk is dynamic either way, and a tab open is not the moment a
    // user should pay for a 250 KB module fetch. A failure is irrelevant — the real import on first
    // open reports its own error.
    const timer = setTimeout(() => {
      void import("./editor/EditorWorkspace").catch(() => undefined);
    }, 750);
    return () => {
      clearTimeout(timer);
    };
  }, []);

  useEffect(() => {
    // Phase B8.8: the Agents panel's "Open the terminal launcher" action. The dock panel is mounted
    // only when its tab is active, so the request is two events: activate the tab, then (after the
    // mount) ask the dock to open its launcher dialog.
    const onOpen = (): void => {
      dispatch({ type: "bottom/set", panel: "terminal" });
      window.setTimeout(() => {
        window.dispatchEvent(new CustomEvent("codedon:terminal-open-launcher"));
      }, 0);
    };
    window.addEventListener("codedon:open-terminal-launcher", onOpen);
    return () => {
      window.removeEventListener("codedon:open-terminal-launcher", onOpen);
    };
  }, [dispatch]);

  useEffect(() => {
    // Phase B8.8: the keymap dispatcher is renderer-first: every chord is matched against the resolved snapshot
    // (contexts, sequences, precedence) and the 50 ms dedupe collapses the native-menu echo.
    const onKeyDown = (event: KeyboardEvent): void => {
      if (event.defaultPrevented || event.isComposing) {
        return;
      }
      if (controller.handleKeyDown(event)) {
        event.preventDefault();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [controller]);

  useEffect(() => {
    // Phase B6: apply the resolved appearance to the document root (the token contract switches
    // wholesale; density/motion are attribute hooks the CSS uses). The DOM lives here, never in
    // `src/lib/**` (which must run in node/vitest).
    const appearance = state.settings?.effective.appearance;
    const prefersDark = window.matchMedia("(prefers-color-scheme: dark)").matches;
    const theme = resolvedTheme(appearance?.theme ?? "dark", prefersDark);
    const root = document.documentElement;
    root.dataset.theme = theme;
    root.dataset.density = appearance?.density ?? "comfortable";
    root.dataset.motion = appearance?.motion ?? "system";
    root.style.colorScheme = theme;
    window.dispatchEvent(new CustomEvent("codedon:theme", { detail: { theme } }));
  }, [state.settings]);

  useEffect(() => {
    // The pending-sequence window (a sequence prefix expires after 1 s; the status bar shows it).
    const timer = setInterval(() => controller.tick(), 200);
    return () => clearInterval(timer);
  }, [controller]);

  return (
    <div
      className="cd-shell"
      data-engine-state={state.engine.status?.state ?? "unknown"}
      style={shellStyle}
    >
      <a className="cd-skip-link" href="#cd-editor-region">
        Skip to editor
      </a>
      <ActivityBar />
      {sidebarMode === null ? null : sidebarMode === "search" ? <SearchSidebar /> : <Sidebar />}
      {sidebarMode === null ? null : (
        <SidebarResizer
          width={layout.sidebarWidth}
          onChange={layout.setSidebarWidth}
          onReset={layout.resetSidebarWidth}
        />
      )}
      <main className="cd-main" aria-label="Workspace" id="cd-editor-region">
        <EngineBanner />
        {state.activity === "agents" ? (
          // The agent panel is a main-area destination (not a sidebar): it needs the transcript's
          // width and its own landmarks (research §9.1).
          <Suspense fallback={<p className="cd-muted">Loading the agent panel…</p>}>
            <AgentPanel
              context={{
                ...(state.tabs.activeId === null
                  ? {}
                  : (() => {
                      const tab = state.tabs.tabs.find((row) => row.id === state.tabs.activeId);
                      return tab === undefined
                        ? {}
                        : { activePath: tab.path, activeTitle: tab.title };
                    })()),
                ...(state.activeWorkspace === null
                  ? {}
                  : (() => {
                      const workspace = state.workspaces.items.find(
                        (row) => row.id === state.activeWorkspace,
                      );
                      return workspace === undefined ? {} : { workspaceName: workspace.name };
                    })()),
              }}
            />
          </Suspense>
        ) : state.activity === "work" ? (
          // The Work hub keeps the library/project/receipt/job/workflow/change loop in one place;
          // the old activity ids remain command aliases that deep-link to a tab.
          <WorkView />
        ) : state.activity === "library" ? (
          <LibraryView />
        ) : state.activity === "projects" ? (
          // Phase B8.7: the project/clone/scrapbook orchestration surface (the old
          // `ide-projects` capture's function) is a main-area destination.
          <ProjectsView />
        ) : state.activity === "receipts" ? (
          // Phase B2: the receipts list + detail inspector is a main-area destination.
          <ReceiptsView />
        ) : state.activity === "jobs" ? (
          // Phase B3: the four parity surfaces are main-area destinations.
          <JobsView />
        ) : state.activity === "problems" ? (
          <ProblemsView />
        ) : state.activity === "workflows" ? (
          <WorkflowsView />
        ) : state.activity === "changes" ? (
          <ChangesView />
        ) : state.activity === "tools" ? (
          // Phase B5: the Tools activity — tasks, integrations, convert, recipes and the scan.
          <ToolsView />
        ) : state.activity === "scm" ? (
          // Phase B8.1: the SCM panel — rail, diff, hunk decisions and review attribution.
          <ScmView />
        ) : state.activity === "inspect" ? (
          // Schema revision 22: the desktop inspector (real windows when the driver is available).
          <InspectView />
        ) : state.activity === "help" ? (
          // Schema revision 25: the offline, searchable Help catalog.
          <HelpView />
        ) : state.activity === "home" ? (
          // Phase B6: the welcome surface.
          <HomeView />
        ) : state.activity === "settings" ? (
          // Phase B6: settings, keymap editor, doctor and about.
          <SettingsView />
        ) : state.tabs.tabs.length === 0 ? (
          // No editor chunk is requested until the first tab exists: the welcome panel is shell markup,
          // not CodeMirror (G7-12: the initial route must exclude the editor).
          <EmptyEditor
            engineState={state.engine.status?.state ?? "unknown"}
            hasWorkspace={state.workspaces.items.length > 0}
            onOpenWorkspace={() => controller.runCommand("workspace.open")}
            onQuickOpen={() => controller.runCommand("quick.open")}
            onExplorer={() => controller.runCommand("view.explorer")}
            onHome={() => controller.runCommand("view.home")}
            onPalette={() => controller.runCommand("command.palette")}
          />
        ) : (
          // Phase B8.6: the editor workspace owns per-pane tab strips, the tab menu and the split;
          // the shell still owns the route/activity decision above.
          <Suspense fallback={<p className="cd-muted">Loading the editor…</p>}>
            <EditorWorkspace />
          </Suspense>
        )}
        {state.bottom === null ? null : (
          // The shared bottom dock (phase B5, research §10.2): one descriptor-driven React Aria
          // Tabs container. B4's Debug tab and B5's Tasks/Tools/Output tabs all mount here; a
          // closed dock adds nothing to the accessibility tree. The splitter above it is the
          // discoverable resize affordance (compact mode defaults to a smaller dock).
          <>
            <DockResizer
              percent={layout.dockPercent}
              onChange={layout.setDockPercent}
              onReset={layout.resetDockPercent}
            />
            <Dock
              tabs={DOCK_TABS}
              active={state.bottom}
              onActivate={(id: DockPanelId) => dispatch({ type: "bottom/set", panel: id })}
              onClose={() => dispatch({ type: "bottom/close" })}
            >
              {(id: DockPanelId) =>
                id === "debug" ? (
                  <DebugView onClose={() => dispatch({ type: "bottom/close" })} />
                ) : id === "tasks" ? (
                  <TasksPanel inDock />
                ) : id === "tools" ? (
                  <ToolsPanel />
                ) : id === "terminal" ? (
                  // Phase B8.2: the durable terminal mounts in the shared dock (one panel container).
                  <TerminalDock />
                ) : id === "problems" ? (
                  // Phase B8.5: the merged LSP + check diagnostics also live in the bottom dock.
                  <ProblemsView inDock />
                ) : (
                  <OutputPanel />
                )
              }
            </Dock>
          </>
        )}
      </main>
      <StatusBar />
      <TabSwitcher />
      <CommandPalette />
      <AboutDialog />
      <ClosePrompt />
      <AttentionCenter />
      {toast === null ? null : (
        <div className="cd-toast" role="status" aria-live="polite" aria-atomic="true">
          {toast}
        </div>
      )}
    </div>
  );
}
