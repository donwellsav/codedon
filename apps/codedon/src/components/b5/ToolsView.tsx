/**
 * The Tools activity (phase B5): the main-area destination for tasks, integrations, convert,
 * recipes and the security scan.
 *
 * The five surfaces are real React Aria `Tabs` (roving focus, `aria-controls`, named panels); the
 * bottom dock hosts the same Tasks/Tools panel components as separate tabs, so a panel exists once
 * and both mount points use it.
 */
import type { JSX } from "react";
import { useState } from "react";
import { Tab, TabList, TabPanel, Tabs } from "react-aria-components";

import { ConvertPanel } from "./ConvertPanel";
import { RecipesPanel } from "./RecipesPanel";
import { ScanPanel } from "./ScanPanel";
import { TasksPanel } from "./TasksPanel";
import { ToolsPanel } from "./ToolsPanel";
import "./b5.css";

type ToolsSection = "tasks" | "tools" | "convert" | "recipes" | "scan";

/** The Tools activity's own tab set (the bottom dock's set is the shared `DOCK_TABS`). */
const SECTIONS: ReadonlyArray<{ id: ToolsSection; label: string }> = [
  { id: "tasks", label: "Tasks" },
  { id: "tools", label: "Tools" },
  { id: "convert", label: "Convert" },
  { id: "recipes", label: "Recipes" },
  { id: "scan", label: "Security scan" },
];

export function ToolsView(): JSX.Element {
  const [section, setSection] = useState<ToolsSection>("tasks");
  return (
    <Tabs
      className="cd-b5-tabs"
      selectedKey={section}
      onSelectionChange={(key) => {
        if (typeof key === "string") {
          setSection(key as ToolsSection);
        }
      }}
      aria-label="Tools"
    >
      <div className="cd-b5-head">
        <h1 className="cd-b5-title">Tools</h1>
        <TabList className="cd-b5-tablist" aria-label="Tools sections">
          {SECTIONS.map((entry) => (
            <Tab key={entry.id} id={entry.id}>
              {entry.label}
            </Tab>
          ))}
        </TabList>
      </div>
      {SECTIONS.map((entry) => (
        <TabPanel key={entry.id} id={entry.id} className="cd-b5-panel">
          {entry.id === "tasks" ? (
            <TasksPanel />
          ) : entry.id === "tools" ? (
            <ToolsPanel />
          ) : entry.id === "convert" ? (
            <ConvertPanel />
          ) : entry.id === "recipes" ? (
            <RecipesPanel />
          ) : (
            <ScanPanel />
          )}
        </TabPanel>
      ))}
    </Tabs>
  );
}
