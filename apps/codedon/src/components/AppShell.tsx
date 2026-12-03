/**
 * The window shell: layout, global shortcuts and the keyboard/screen-reader landmarks.
 *
 * Layout: activity bar · sidebar · main area (banner, tab strip, editor) · status bar. The tab strip
 * is a React Aria `Tabs` (real tab semantics, roving focus, `aria-controls`); the tree is React Aria
 * `Tree`.
 */
import { Tab, TabList, TabPanel, Tabs } from "react-aria-components";
import type { JSX } from "react";
import { lazy, Suspense, useEffect } from "react";

import "./shell.css";

import { ActivityBar } from "./ActivityBar";
import { HomeView } from "./home/HomeView";
import { SettingsView } from "./settings/SettingsView";
import { AgentPanel } from "./agent/AgentPanel";
import { AboutDialog } from "./AboutDialog";
import { CommandPalette } from "./CommandPalette";
import { DebugView } from "./dap/DebugView";
import { Dock } from "./dock/Dock";
import { TerminalDock } from "./terminal/TerminalDock";
import { EngineBanner } from "./EngineBanner";
import { ChangesView } from "./b3/ChangesView";
import { JobsView } from "./b3/JobsView";
import { ProblemsView } from "./b3/ProblemsView";
import { WorkflowsView } from "./b3/WorkflowsView";
import { LibraryView } from "./library/LibraryView";
import { ReceiptsView } from "./receipts/ReceiptsView";
import { SearchSidebar } from "./SearchSidebar";
import { Sidebar } from "./Sidebar";
import { StatusBar } from "./StatusBar";
import { ToolsView } from "./b5/ToolsView";
import { ScmView } from "./scm/ScmView";
import { OutputPanel, TasksPanel } from "./b5/TasksPanel";
import { ToolsPanel } from "./b5/ToolsPanel";
import { DOCK_TABS, type DockPanelId } from "../lib/model/dock";
import { resolvedTheme } from "../lib/model/settings";
import { useShellController, useShellDispatch, useShellState } from "./useShell";

// The editor and CodeMirror are a separate chunk: the initial route must not ship them (step-7
// hand-off item 7 / G7-12). The chunk is requested the first time at least one tab exists; after
// that the editor mounts eagerly and synchronously inside the tab panel (no lazy path is on the
// keystroke path).
const Editor = lazy(() => import("./Editor").then((module) => ({ default: module.Editor })));

export function AppShell(): JSX.Element {
  const state = useShellState();
  const controller = useShellController();
  const dispatch = useShellDispatch();

  useEffect(() => {
    // Warm the editor chunk shortly after the shell is interactive, without putting CodeMirror in
    // the initial route (G7-12): the chunk is dynamic either way, and a tab open is not the moment a
    // user should pay for a 250 KB module fetch. A failure is irrelevant — the real import on first
    // open reports its own error.
    const timer = setTimeout(() => {
      void import("./Editor").catch(() => undefined);
    }, 750);
    return () => {
      clearTimeout(timer);
    };
  }, []);

  useEffect(() => {
    // The keymap dispatcher is renderer-first: every chord is matched against the resolved snapshot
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

  const activeTab = state.tabs.tabs.find((tab) => tab.id === state.tabs.activeId) ?? null;

  return (
    <div className="cd-shell" data-engine-state={state.engine.status?.state ?? "unknown"}>
      <a className="cd-skip-link" href="#cd-editor-region">
        Skip to editor
      </a>
      <ActivityBar />
      {state.sidebarVisible &&
      state.activity !== "agents" &&
      state.activity !== "library" &&
      state.activity !== "receipts" &&
      state.activity !== "jobs" &&
      state.activity !== "problems" &&
      state.activity !== "workflows" &&
      state.activity !== "changes" &&
      state.activity !== "tools" &&
      state.activity !== "scm" &&
      state.activity !== "home" &&
      state.activity !== "settings" ? (
        state.activity === "search" ? (
          <SearchSidebar />
        ) : (
          <Sidebar />
        )
      ) : null}
      <main className="cd-main" aria-label="Workspace" id="cd-editor-region">
        <EngineBanner />
        {state.activity === "agents" ? (
          // The agent panel is a main-area destination (not a sidebar): it needs the transcript's
          // width and its own landmarks (research §9.1).
          <Suspense fallback={<p className="cd-muted">Loading the agent panel…</p>}>
            <AgentPanel />
          </Suspense>
        ) : state.activity === "library" ? (
          // The library is a main-area destination too: the table and the record inspector need
          // the width, and its own landmarks are the a11y surface (phase B1).
          <LibraryView />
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
        ) : state.activity === "home" ? (
          // Phase B6: the welcome surface.
          <HomeView />
        ) : state.activity === "settings" ? (
          // Phase B6: settings, keymap editor, doctor and about.
          <SettingsView />
        ) : state.tabs.tabs.length === 0 ? (
          // No editor chunk is requested until the first tab exists: the welcome panel is shell markup,
          // not CodeMirror (G7-12: the initial route must exclude the editor).
          <section className="cd-editor cd-editor-placeholder" aria-label="Editor">
            <div className="cd-placeholder-card">
              <h1 className="cd-placeholder-title">codedon</h1>
              <p>
                Open a file from the Explorer to edit it. The editor is{" "}
                <strong>CodeMirror 6</strong>: the engine owns the bytes and the encoding decision,
                the editor owns the text.
              </p>
              <p className="cd-muted">
                Engine connection: {state.engine.status?.state ?? "unknown"} · workspaces and file
                listings come from <code>codedond</code>.
              </p>
            </div>
          </section>
        ) : (
          <Tabs
            className="cd-tabs"
            selectedKey={activeTab?.id ?? ""}
            onSelectionChange={(key) => {
              if (typeof key === "string") {
                void controller.activateTab(key);
              }
            }}
          >
            <TabList className="cd-tab-strip" aria-label="Open files">
              {state.tabs.tabs.map((tab) => (
                <Tab key={tab.id} id={tab.id} className="cd-tab">
                  {tab.title}
                  {state.documents[tab.id]?.dirty === true ? (
                    <span aria-label="modified"> ●</span>
                  ) : null}
                </Tab>
              ))}
            </TabList>
            <TabPanel className="cd-tab-panel" id={activeTab?.id ?? "none"}>
              <Suspense fallback={<p className="cd-muted">Loading the editor…</p>}>
                <Editor tab={activeTab} />
              </Suspense>
            </TabPanel>
          </Tabs>
        )}
        {state.bottom === null ? null : (
          // The shared bottom dock (phase B5, research §10.2): one descriptor-driven React Aria
          // Tabs container. B4's Debug tab and B5's Tasks/Tools/Output tabs all mount here; a
          // closed dock adds nothing to the accessibility tree.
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
              ) : (
                <OutputPanel />
              )
            }
          </Dock>
        )}
      </main>
      <StatusBar />
      <CommandPalette />
      <AboutDialog />
      <div className="cd-visually-hidden" role="status" aria-live="polite" aria-atomic="true">
        {state.announcement ?? ""}
      </div>
    </div>
  );
}
