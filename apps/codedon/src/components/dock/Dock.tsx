/**
 * The shared bottom dock: one descriptor-driven React Aria `Tabs` container (phase B5, research
 * §10.2). B4's Debug panel and B5's Tasks/Tools/Output panels mount into it, and B6 adds tabs by
 * appending to `DOCK_TABS` — there is no second panel invention.
 *
 * Accessibility: the tab list is a real `tablist` with roving focus and `aria-controls`; the panel
 * is a real `tabpanel` named by its tab. The close button is a labelled button, not an icon-only
 * control, and every tab carries its hint as a `title`.
 */
import type { JSX, ReactNode } from "react";
import { Button, Tab, TabList, TabPanel, Tabs } from "react-aria-components";

import { dockPanelLabel, type DockPanelId, type DockTabDescriptor } from "../../lib/model/dock";

interface DockProps {
  tabs: readonly DockTabDescriptor[];
  active: DockPanelId;
  onActivate: (id: DockPanelId) => void;
  onClose: () => void;
  /** The panel body for one tab. Called only for the active tab (closed dock = no extra nodes). */
  children: (id: DockPanelId) => ReactNode;
}

export function Dock({ tabs, active, onActivate, onClose, children }: DockProps): JSX.Element {
  return (
    <section className="cd-dock" aria-label="Bottom dock">
      <Tabs
        className="cd-dock-tabs"
        selectedKey={active}
        onSelectionChange={(key) => {
          if (typeof key === "string") {
            onActivate(key as DockPanelId);
          }
        }}
      >
        <div className="cd-dock-tabbar">
          <TabList className="cd-dock-tablist" aria-label="Bottom dock panels">
            {tabs.map((tab) => (
              <Tab key={tab.id} id={tab.id} className="cd-dock-tab">
                <span
                  title={tab.shortcut === undefined ? tab.hint : `${tab.hint} (${tab.shortcut})`}
                >
                  {tab.label}
                </span>
              </Tab>
            ))}
          </TabList>
          <Button className="cd-dock-close" aria-label="Close the bottom dock" onPress={onClose}>
            Close
          </Button>
        </div>
        <TabPanel className="cd-dock-panel" id={active} aria-label={dockPanelLabel(active)}>
          {children(active)}
        </TabPanel>
      </Tabs>
    </section>
  );
}
