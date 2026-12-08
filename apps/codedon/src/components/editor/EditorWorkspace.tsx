/**
 * The editor workspace: per-pane tab strips, the tab context menu and the split container
 * (phase B8.6).
 *
 * One `Tabs` (React Aria) per pane: the primary pane always exists; the secondary pane exists when
 * `state.splits.direction` is `right`/`down`. The split model (`lib/model/splits.ts`) guarantees the
 * two panes never activate the same tab, so one CodeMirror view belongs to exactly one pane.
 *
 * The tab menu is one React Aria `Menu` per pane, anchored at the pointer for a right-click or under
 * the row's `⋯` button. It is the old `ide-tab-menu` surface: Close / Close others / Close to the
 * right / Close all / Save / Pin / Copy path / Reveal / Split right / Split down.
 */
import type { JSX } from "react";
import { useEffect, useState } from "react";
import { Tab, TabList, TabPanel, Tabs } from "react-aria-components";

import { Editor } from "../Editor";
import { parentOf } from "../../lib/model/explorer";
import type { Tab as TabModel } from "../../lib/model/tabs";
import { useShellController, useShellDispatch, useShellState } from "../useShell";
import { ContextMenu } from "../ContextMenu";
import { Icon } from "../Icons";

/** The tab bar's own commands (the trailing affordances every tab strip carries). */
const TABBAR_COMMAND = "command.palette";

/** The tab context menu's items (the old `ide-tab-menu` surface). */
function tabMenuItems(pinned: boolean): Array<{ id: string; label: string }> {
  return [
    { id: "close", label: "Close" },
    { id: "close_others", label: "Close others" },
    { id: "close_right", label: "Close to the right" },
    { id: "close_all", label: "Close all" },
    { id: "save", label: "Save" },
    { id: "pin", label: pinned ? "Unpin" : "Pin" },
    { id: "copy_path", label: "Copy path" },
    { id: "reveal", label: "Reveal in Explorer" },
    { id: "split_right", label: "Split right" },
    { id: "split_down", label: "Split down" },
  ];
}

/** One menu target: a tab id plus where the popover anchor sits. */
interface TabMenuTarget {
  id: string;
  x: number;
  y: number;
}

export function EditorWorkspace(): JSX.Element {
  const state = useShellState();
  const secondaryId = state.splits.direction === "none" ? null : state.splits.secondaryActiveId;
  const secondary =
    secondaryId === null ? null : (state.tabs.tabs.find((tab) => tab.id === secondaryId) ?? null);

  return (
    <div className="cd-editor-workspace" data-split={state.splits.direction}>
      <EditorPane pane="primary" selectedId={state.tabs.activeId} />
      {secondary === null ? null : <EditorPane pane="secondary" selectedId={secondary.id} />}
      {state.splits.direction === "none" ? null : <SplitClose />}
    </div>
  );
}

function SplitClose(): JSX.Element {
  const controller = useShellController();
  return (
    <button
      type="button"
      className="cd-split-close"
      aria-label="Close split"
      title="Close split"
      onClick={() => {
        controller.setSplit("none");
      }}
    >
      ✕
    </button>
  );
}

function EditorPane({
  pane,
  selectedId,
}: {
  pane: "primary" | "secondary";
  selectedId: string | null;
}): JSX.Element {
  const state = useShellState();
  const controller = useShellController();
  const dispatch = useShellDispatch();
  const [menu, setMenu] = useState<TabMenuTarget | null>(null);
  // The tab-strip overflow menu ("All open tabs") is separate from a tab's own context menu.
  const [overflow, setOverflow] = useState<{ x: number; y: number } | null>(null);
  const prefix = pane === "primary" ? "p" : "s";
  const selected = selectedId === null ? null : `${prefix}-${selectedId}`;

  const activate = (key: string): void => {
    const id = key.slice(prefix.length + 1);
    if (pane === "primary") {
      void controller.activateTab(id);
    } else {
      controller.activateSecondaryTab(id);
    }
  };

  useEffect(() => {
    // The keyboard path to the tab menu: Shift+F10 is the platform context-menu chord. The tab row
    // itself is the focus target (a RAC `Tab` cannot take a DOM key handler), so the listener reads
    // the focused element's collection key.
    const listener = (event: KeyboardEvent): void => {
      if (event.key !== "F10" || !event.shiftKey) {
        return;
      }
      const target =
        event.target instanceof HTMLElement ? event.target.closest('[role="tab"]') : null;
      const key = target?.getAttribute("data-key");
      if (key === null || key === undefined || !key.startsWith(`${prefix}-`)) {
        return;
      }
      event.preventDefault();
      const rect = target?.getBoundingClientRect();
      setMenu({
        id: key.slice(prefix.length + 1),
        x: rect?.left ?? 0,
        y: rect?.bottom ?? 0,
      });
    };
    window.addEventListener("keydown", listener);
    return () => {
      window.removeEventListener("keydown", listener);
    };
  }, [prefix]);

  const openMenu = (tab: TabModel, event: { clientX: number; clientY: number }): void => {
    setMenu({ id: tab.id, x: event.clientX, y: event.clientY });
  };

  const runAction = (action: string): void => {
    const target = menu?.id;
    setMenu(null);
    if (target === undefined) {
      return;
    }
    const tab = state.tabs.tabs.find((candidate) => candidate.id === target);
    if (tab === undefined) {
      return;
    }
    switch (action) {
      case "close":
        void controller.closeTab(target);
        break;
      case "close_others":
        void controller.closeTabs("others", target);
        break;
      case "close_right":
        void controller.closeTabs("right", target);
        break;
      case "close_all":
        void controller.closeTabs("all", target);
        break;
      case "save":
        void controller.saveTab(target);
        break;
      case "pin":
        controller.pinTab(target);
        break;
      case "copy_path":
        void copyPath(tab.path, dispatch);
        break;
      case "reveal":
        void controller.revealPath(tab.workspace, parentOf(tab.path));
        break;
      case "split_right":
        controller.setSplit("right");
        break;
      case "split_down":
        controller.setSplit("down");
        break;
      default:
        break;
    }
  };

  return (
    <>
      <Tabs
        className="cd-tabs"
        {...(selected === null ? {} : { selectedKey: selected })}
        onSelectionChange={(key) => {
          if (typeof key === "string") {
            activate(key);
          }
        }}
      >
        <div className="cd-tabbar">
          <TabList
            className="cd-tab-strip"
            aria-label={pane === "primary" ? "Open files" : "Secondary pane files"}
          >
            {state.tabs.tabs.map((tab) => (
              <Tab
                key={tab.id}
                id={`${prefix}-${tab.id}`}
                className="cd-tab"
                aria-keyshortcuts="Control+F4 Meta+F4"
                data-pane={pane}
                data-pinned={tab.pinned}
                data-preview={tab.pinned ? undefined : "true"}
                data-dirty={state.documents[tab.id]?.dirty === true ? "true" : undefined}
              >
                <span
                  className="cd-tab-label"
                  onContextMenu={(event) => {
                    event.preventDefault();
                    openMenu(tab, event);
                  }}
                >
                  {tab.title}
                  {state.documents[tab.id]?.dirty === true ? (
                    <span className="cd-tab-dirty" aria-label="modified">
                      {" "}
                      ●
                    </span>
                  ) : null}
                </span>
                <span
                  className="cd-tab-close"
                  aria-hidden="true"
                  title={`Close ${tab.title} (Ctrl+F4 or the tab menu)`}
                  data-testid="tab-close"
                  onPointerDown={(event) => {
                    // Keep the pointer sequence inside the tab from activating it first.
                    event.stopPropagation();
                  }}
                  onClick={(event) => {
                    event.stopPropagation();
                    void controller.closeTab(tab.id);
                  }}
                >
                  <Icon name="close" size={12} />
                </span>
              </Tab>
            ))}
          </TabList>
          <div className="cd-tabbar-actions">
            {selectedId === null ? null : (
              <button
                type="button"
                className="cd-tabbar-button"
                aria-label={`Close ${state.tabs.tabs.find((tab) => tab.id === selectedId)?.title ?? "tab"}`}
                title="Close the active tab (Ctrl+F4); the tab menu offers the same action"
                onClick={() => {
                  void controller.closeTab(selectedId);
                }}
              >
                <Icon name="close" size={14} />
              </button>
            )}
            {pane !== "primary" ? null : (
              <>
                <button
                  type="button"
                  className="cd-tabbar-button"
                  aria-label="Command palette"
                  title="Search files, symbols and commands (Ctrl+K)"
                  onClick={() => controller.runCommand(TABBAR_COMMAND)}
                >
                  <Icon name="command" size={14} />
                </button>
                {state.tabs.tabs.length < 2 ? null : (
                  <button
                    type="button"
                    className="cd-tabbar-button"
                    aria-label="All open tabs"
                    title="All open tabs"
                    onClick={(event) => {
                      const rect = event.currentTarget.getBoundingClientRect();
                      setOverflow({ x: rect.left, y: rect.bottom });
                    }}
                  >
                    <Icon name="more" size={14} />
                  </button>
                )}
              </>
            )}
          </div>
        </div>
        {/* One panel per tab: RAC wires every tab's `aria-controls` to its own panel, so an inactive
          tab must have a panel in the DOM (it is hidden, and the active one mounts the editor). */}
        {state.tabs.tabs.map((tab) => (
          <TabPanel
            key={tab.id}
            className="cd-tab-panel"
            id={`${prefix}-${tab.id}`}
            data-active={tab.id === selectedId}
          >
            {tab.id === selectedId ? <Editor tab={tab} /> : null}
          </TabPanel>
        ))}
      </Tabs>
      {overflow === null ? null : (
        <ContextMenu
          x={overflow.x}
          y={overflow.y}
          label="Open tabs"
          items={[
            ...state.tabs.tabs.map((tab) => ({
              id: tab.id,
              label: `${tab.title}${tab.path === tab.title ? "" : ` — ${tab.path}`}`,
            })),
            { id: "__close_all", label: "Close all tabs" },
          ]}
          onAction={(id) => {
            setOverflow(null);
            if (id === "__close_all") {
              void controller.closeTabs("all", state.tabs.activeId ?? "");
              return;
            }
            void controller.activateTab(id);
          }}
          onClose={() => setOverflow(null)}
        />
      )}
      {menu === null ? null : (
        <ContextMenu
          x={menu.x}
          y={menu.y}
          label="Tab actions"
          items={tabMenuItems(state.tabs.tabs.find((tab) => tab.id === menu.id)?.pinned === true)}
          onAction={(id) => {
            runAction(id);
          }}
          onClose={() => setMenu(null)}
        />
      )}
    </>
  );
}

async function copyPath(
  path: string,
  dispatch: ReturnType<typeof useShellDispatch>,
): Promise<void> {
  try {
    await navigator.clipboard.writeText(path);
    dispatch({ type: "announce", text: `Copied ${path} to the clipboard.` });
  } catch {
    dispatch({ type: "announce", text: `The clipboard is unavailable; the path is ${path}.` });
  }
}
