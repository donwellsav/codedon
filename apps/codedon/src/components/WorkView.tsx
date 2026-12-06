import type { JSX } from "react";
import { Tab, TabList, TabPanel, Tabs } from "react-aria-components";

import { useShellDispatch, useShellState } from "./useShell";
import type { WorkTab } from "../lib/model/shellReducer";
import { LibraryView } from "./library/LibraryView";
import { ProjectsView } from "./projects/ProjectsView";
import { ReceiptsView } from "./receipts/ReceiptsView";
import { JobsView } from "./b3/JobsView";
import { WorkflowsView } from "./b3/WorkflowsView";
import { ChangesView } from "./b3/ChangesView";

const WORK_TABS: readonly { id: WorkTab; label: string }[] = [
  { id: "library", label: "Library" },
  { id: "projects", label: "Projects" },
  { id: "receipts", label: "Receipts" },
  { id: "jobs", label: "Jobs" },
  { id: "workflows", label: "Workflows" },
  { id: "changes", label: "Changes" },
];

/**
 * The Work hub: the library → project → receipt → job → workflow → change loop, one activity-bar
 * destination with six internal surfaces. The old `activity.*` commands still deep-link here.
 */
export function WorkView(): JSX.Element {
  const state = useShellState();
  const dispatch = useShellDispatch();
  return (
    <section className="cd-work" aria-label="Work">
      <header className="cd-work-header">
        <h1 className="cd-work-title">Work</h1>
        <p className="cd-muted">
          Sources, projects, receipts, durable jobs, workflow gates and staged changes.
        </p>
      </header>
      <Tabs
        className="cd-work-tabs"
        selectedKey={state.workTab}
        onSelectionChange={(key) => {
          dispatch({ type: "work/tab", tab: key as WorkTab });
        }}
      >
        <TabList className="cd-work-tablist" aria-label="Work surfaces">
          {WORK_TABS.map((tab) => (
            <Tab key={tab.id} id={tab.id}>
              {tab.label}
            </Tab>
          ))}
        </TabList>
        <TabPanel id="library" className="cd-work-panel">
          <LibraryView />
        </TabPanel>
        <TabPanel id="projects" className="cd-work-panel">
          <ProjectsView />
        </TabPanel>
        <TabPanel id="receipts" className="cd-work-panel">
          <ReceiptsView />
        </TabPanel>
        <TabPanel id="jobs" className="cd-work-panel">
          <JobsView />
        </TabPanel>
        <TabPanel id="workflows" className="cd-work-panel">
          <WorkflowsView />
        </TabPanel>
        <TabPanel id="changes" className="cd-work-panel">
          <ChangesView />
        </TabPanel>
      </Tabs>
    </section>
  );
}
