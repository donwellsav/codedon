/**
 * The window shell: layout, global shortcuts and the keyboard/screen-reader landmarks.
 *
 * Layout: activity bar · sidebar · main area (banner, tab strip, editor) · status bar. The tab strip
 * is a React Aria `Tabs` (real tab semantics, roving focus, `aria-controls`); the tree is React Aria
 * `Tree`.
 */
import { Tab, TabList, TabPanel, Tabs } from "react-aria-components";
import type { JSX } from "react";
import { useEffect } from "react";

import "./shell.css";

import { ActivityBar } from "./ActivityBar";
import { AboutDialog } from "./AboutDialog";
import { CommandPalette } from "./CommandPalette";
import { EditorPlaceholder } from "./EditorPlaceholder";
import { EngineBanner } from "./EngineBanner";
import { Sidebar } from "./Sidebar";
import { StatusBar } from "./StatusBar";
import { useShellController, useShellDispatch, useShellState } from "./useShell";

export function AppShell(): JSX.Element {
  const state = useShellState();
  const controller = useShellController();
  const dispatch = useShellDispatch();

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
      {state.sidebarVisible ? <Sidebar /> : null}
      <main className="cd-main" aria-label="Workspace" id="cd-editor-region">
        <EngineBanner />
        {state.tabs.tabs.length === 0 ? (
          <EditorPlaceholder tab={null} />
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
                </Tab>
              ))}
            </TabList>
            <TabPanel className="cd-tab-panel" id={activeTab?.id ?? "none"}>
              <EditorPlaceholder tab={activeTab} />
            </TabPanel>
          </Tabs>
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
