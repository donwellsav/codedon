/**
 * The visible MRU tab switcher (phase B8.11).
 *
 * `Ctrl+Tab` / `Ctrl+Shift+Tab` freeze the use-ordered tab list and highlight a row; this component
 * renders that list. It is a non-modal dialog over the workspace with a real listbox: the active
 * tab is `aria-selected`, the list has an accessible name, and Escape/Enter close it. The
 * controller owns activation (loading the document), so a click and a keypress take the same path.
 *
 * The switcher closes on Escape, Enter, a click outside it, or after a short idle timeout — the
 * timeout is why the list is inspectable after a quick `Ctrl+Tab` keypress instead of vanishing on
 * key-up.
 */
import type { JSX } from "react";
import { useCallback, useEffect, useRef } from "react";

import { useShellController, useShellDispatch, useShellState } from "./useShell";
import { stepSwitcher } from "../lib/model/mru";

const IDLE_CLOSE_MS = 3000;

export function TabSwitcher(): JSX.Element | null {
  const state = useShellState();
  const controller = useShellController();
  const dispatch = useShellDispatch();
  const containerRef = useRef<HTMLElement | null>(null);
  const previousFocus = useRef<Element | null>(null);
  const switcher = state.mru.switcher;
  const open = switcher !== null && switcher.open;

  const close = useCallback((): void => {
    dispatch({ type: "mru/switcher", switcher: null });
    const previous = previousFocus.current;
    if (previous instanceof HTMLElement && previous.isConnected) {
      previous.focus();
    }
  }, [dispatch]);

  const choose = useCallback(
    (id: string): void => {
      close();
      void controller.activateTab(id);
    },
    [close, controller],
  );

  // Remember and restore focus, and focus the list when it opens.
  useEffect(() => {
    if (!open) {
      return;
    }
    previousFocus.current = document.activeElement;
    containerRef.current?.focus();
  }, [open]);

  // Idle close (re-armed when the highlighted row moves).
  useEffect(() => {
    if (!open) {
      return;
    }
    const timer = setTimeout(close, IDLE_CLOSE_MS);
    return () => clearTimeout(timer);
  }, [open, switcher?.index, close]);

  // Keys while the switcher is open: the arrows move the highlight, Escape/Enter close.
  useEffect(() => {
    if (!open) {
      return;
    }
    const onKeyDown = (event: KeyboardEvent): void => {
      if (event.key === "Escape" || event.key === "Enter") {
        event.preventDefault();
        event.stopPropagation();
        close();
        return;
      }
      if (
        event.key === "ArrowDown" ||
        event.key === "ArrowUp" ||
        event.key === "Home" ||
        event.key === "End"
      ) {
        event.preventDefault();
        event.stopPropagation();
        const current = state.mru.switcher;
        if (current === null) {
          return;
        }
        let index: number;
        if (event.key === "Home") {
          index = 0;
        } else if (event.key === "End") {
          index = current.order.length - 1;
        } else {
          index = stepSwitcher(
            current.index,
            current.order.length,
            event.key === "ArrowDown" ? 1 : -1,
          );
        }
        const target = current.order[index] ?? null;
        dispatch({
          type: "mru/switcher",
          switcher: { open: true, order: current.order, index },
        });
        if (target !== null && target !== state.tabs.activeId) {
          void controller.activateTab(target);
        }
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [open, state.mru.switcher, state.tabs.activeId, close, dispatch, controller]);

  // A click outside the list closes it (the ordinary dismissal).
  useEffect(() => {
    if (!open) {
      return;
    }
    const onPointerDown = (event: MouseEvent): void => {
      const container = containerRef.current;
      if (container !== null && event.target instanceof Node && !container.contains(event.target)) {
        close();
      }
    };
    window.addEventListener("mousedown", onPointerDown, true);
    return () => window.removeEventListener("mousedown", onPointerDown, true);
  }, [open, close]);

  if (!open || switcher === null) {
    return null;
  }

  const tabs = new Map(state.tabs.tabs.map((tab) => [tab.id, tab]));
  const activeIndex = switcher.index;
  return (
    <section
      ref={containerRef}
      className="cd-tab-switcher"
      role="dialog"
      aria-label="Recently used tabs"
      aria-modal="false"
      tabIndex={-1}
      data-testid="tab-switcher"
    >
      <p className="cd-tab-switcher-heading">
        Tabs <span className="cd-muted">most recently used</span>
      </p>
      <ul
        className="cd-tab-switcher-list"
        role="listbox"
        aria-label="Recently used tabs"
        aria-activedescendant={`cd-tab-switcher-option-${activeIndex}`}
      >
        {(switcher.order ?? []).map((id, index) => {
          const tab = tabs.get(id);
          if (tab === undefined) {
            return null;
          }
          const selected = index === activeIndex;
          return (
            <li
              key={id}
              id={`cd-tab-switcher-option-${index}`}
              role="option"
              aria-selected={selected}
              className={selected ? "cd-tab-switcher-row is-active" : "cd-tab-switcher-row"}
              data-testid="tab-switcher-row"
              onClick={() => choose(id)}
            >
              <span className="cd-tab-switcher-title">{tab.title}</span>
              <span className="cd-tab-switcher-path">{tab.path}</span>
            </li>
          );
        })}
      </ul>
      <p className="cd-tab-switcher-hint cd-muted">
        Ctrl+Tab cycles · Ctrl+Shift+Tab reverses · Enter keeps the highlighted tab · Escape closes
      </p>
    </section>
  );
}
