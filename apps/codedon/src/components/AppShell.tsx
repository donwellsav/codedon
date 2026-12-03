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
import { AgentPanel } from "./agent/AgentPanel";
import { AboutDialog } from "./AboutDialog";
import { CommandPalette } from "./CommandPalette";
import { DebugView } from "./dap/DebugView";
import { Dock } from "./dock/Dock";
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
import { OutputPanel, TasksPanel } from "./b5/TasksPanel";
import { ToolsPanel } from "./b5/ToolsPanel";
import { DOCK_TABS, type DockPanelId } from "../lib/model/dock";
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
    const onKeyDown = (event: KeyboardEvent): void => {
      const modifier = event.ctrlKey || event.metaKey;
      if (!modifier) {
        return;
      }
      const key = event.key.toLowerCase();
      if (key === "k" && !event.shiftKey) {
        event.preventDefault();
        dispatch({ type: "palette/toggle" });
      } else if (key === "o" && !event.shiftKey) {
        event.preventDefault();
        void controller.openWorkspaceDialog();
      } else if (key === "b" && !event.shiftKey) {
        event.preventDefault();
        dispatch({ type: "sidebar/toggle" });
      } else if (key === "0" && !event.shiftKey) {
        event.preventDefault();
        dispatch({ type: "sidebar/show" });
      } else if (key === "r" && event.shiftKey) {
        event.preventDefault();
        controller.dispatchUiAction({ kind: "restartEngine" });
      } else if (key === "d" && event.shiftKey) {
        // Phase B4: the Debug dock's chord (the old product's Ctrl+Shift+D).
        event.preventDefault();
        dispatch({ type: "bottom/toggle", panel: "debug" });
      } else if (key === "t" && event.shiftKey) {
        // Phase B5: the Tasks dock tab (the old product's task-runner surface).
        event.preventDefault();
        dispatch({ type: "bottom/toggle", panel: "tasks" });
      } else if (key === "u" && event.shiftKey) {
        // Phase B5: the Output dock tab (the most recent durable job's tail).
        event.preventDefault();
        dispatch({ type: "bottom/toggle", panel: "output" });
      } else if (key === "s" && !event.shiftKey) {
        // The editor's own keymap handles Mod-s while it has focus; this covers the rest of the
        // shell (the tab strip, the tree, the palette's backdrop).
        event.preventDefault();
        void controller.saveActive();
      } else if (key === "w" && !event.shiftKey) {
        event.preventDefault();
        if (state.tabs.activeId !== null) {
          void controller.closeTab(state.tabs.activeId);
        }
      } else if (key === "tab") {
        event.preventDefault();
        const tabs = state.tabs.tabs;
        if (tabs.length === 0) {
          return;
        }
        const current = tabs.findIndex((tab) => tab.id === state.tabs.activeId);
        const delta = event.shiftKey ? -1 : 1;
        const next = tabs[(((current + delta) % tabs.length) + tabs.length) % tabs.length];
        if (next !== undefined) {
          void controller.activateTab(next.id);
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [controller, dispatch, state.tabs]);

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
      state.activity !== "tools" ? (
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
