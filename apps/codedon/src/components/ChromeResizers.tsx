/**
 * The chrome's resize affordances (2026 chrome pass): a splitter on the sidebar's trailing edge and
 * one above the bottom dock.
 *
 * Before this file the sidebar was a fixed 280 px and the dock a fixed 46 %: no pointer handle, no
 * keyboard path, and nothing to discover. Each splitter is a real `role="separator"` (the ARIA
 * window-splitter pattern) with `aria-valuenow` / `aria-valuemin` / `aria-valuemax`, a 6 px hit area
 * over a 1 px rule, pointer capture, arrow-key resizing, Home/End and double-click-to-reset. The
 * values persist per profile in `localStorage`; a failure to read or write it is ignored (the chrome
 * still resizes, it just forgets).
 *
 * The ranges are deliberate: the sidebar cannot shrink below 200 px (the tree rows and the search
 * field stop being usable) or grow past 480 px (the editor keeps the majority at 1280 px); the dock
 * keeps its previous 46 % default (the B3/B4/Debug panes were laid out to fit it at 720 px), can be
 * dragged down to 18 % for a maximal editor or up to 70 % for a log-heavy session.
 */
import type {
  JSX,
  KeyboardEvent as ReactKeyboardEvent,
  PointerEvent as ReactPointerEvent,
} from "react";
import { useCallback, useEffect, useState } from "react";

const SIDEBAR_MIN = 200;
const SIDEBAR_MAX = 480;
const SIDEBAR_DEFAULT = 280;
const DOCK_MIN = 18;
const DOCK_MAX = 70;
const DOCK_DEFAULT = 46;

const STORAGE_SIDEBAR = "codedon.ux.sidebarWidth";
const STORAGE_DOCK = "codedon.ux.dockPercent";

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}

function readNumber(key: string, fallback: number): number {
  try {
    const raw = window.localStorage.getItem(key);
    if (raw === null) {
      return fallback;
    }
    const parsed = Number(raw);
    return Number.isFinite(parsed) ? parsed : fallback;
  } catch {
    return fallback;
  }
}

function writeNumber(key: string, value: number): void {
  try {
    window.localStorage.setItem(key, String(value));
  } catch {
    // A profile without storage still gets the resized chrome for this session.
  }
}

export interface ChromeLayout {
  sidebarWidth: number;
  dockPercent: number;
  setSidebarWidth: (width: number) => void;
  setDockPercent: (percent: number) => void;
  resetSidebarWidth: () => void;
  resetDockPercent: () => void;
}

/** The persisted chrome geometry (the shell applies it as CSS custom properties). */
export function useChromeLayout(): ChromeLayout {
  const [sidebarWidth, setSidebarWidthState] = useState(() =>
    clamp(readNumber(STORAGE_SIDEBAR, SIDEBAR_DEFAULT), SIDEBAR_MIN, SIDEBAR_MAX),
  );
  const [dockPercent, setDockPercentState] = useState(() =>
    clamp(readNumber(STORAGE_DOCK, DOCK_DEFAULT), DOCK_MIN, DOCK_MAX),
  );

  useEffect(() => {
    writeNumber(STORAGE_SIDEBAR, sidebarWidth);
  }, [sidebarWidth]);
  useEffect(() => {
    writeNumber(STORAGE_DOCK, dockPercent);
  }, [dockPercent]);

  const setSidebarWidth = useCallback((width: number) => {
    setSidebarWidthState(clamp(Math.round(width), SIDEBAR_MIN, SIDEBAR_MAX));
  }, []);
  const setDockPercent = useCallback((percent: number) => {
    setDockPercentState(Math.round(clamp(percent, DOCK_MIN, DOCK_MAX) * 10) / 10);
  }, []);
  const resetSidebarWidth = useCallback(() => {
    setSidebarWidthState(SIDEBAR_DEFAULT);
  }, []);
  const resetDockPercent = useCallback(() => {
    setDockPercentState(DOCK_DEFAULT);
  }, []);

  return {
    sidebarWidth,
    dockPercent,
    setSidebarWidth,
    setDockPercent,
    resetSidebarWidth,
    resetDockPercent,
  };
}

interface SidebarResizerProps {
  width: number;
  onChange: (width: number) => void;
  onReset: () => void;
}

/** The vertical splitter on the sidebar's trailing edge. */
export function SidebarResizer({ width, onChange, onReset }: SidebarResizerProps): JSX.Element {
  const [drag, setDrag] = useState<{ origin: number; startWidth: number } | null>(null);

  const onPointerDown = (event: ReactPointerEvent<HTMLDivElement>): void => {
    if (event.button !== 0) {
      return;
    }
    event.preventDefault();
    event.currentTarget.setPointerCapture(event.pointerId);
    setDrag({ origin: event.clientX, startWidth: width });
  };
  const onPointerMove = (event: ReactPointerEvent<HTMLDivElement>): void => {
    if (drag === null) {
      return;
    }
    onChange(drag.startWidth + (event.clientX - drag.origin));
  };
  const endDrag = (event: ReactPointerEvent<HTMLDivElement>): void => {
    if (drag === null) {
      return;
    }
    setDrag(null);
    if (event.currentTarget.hasPointerCapture(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId);
    }
  };
  const onKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>): void => {
    switch (event.key) {
      case "ArrowLeft":
        event.preventDefault();
        onChange(width - 16);
        break;
      case "ArrowRight":
        event.preventDefault();
        onChange(width + 16);
        break;
      case "Home":
        event.preventDefault();
        onReset();
        break;
      case "End":
        event.preventDefault();
        onChange(SIDEBAR_MAX);
        break;
      default:
        break;
    }
  };

  return (
    <div
      className="cd-sidebar-resizer"
      role="separator"
      aria-orientation="vertical"
      aria-label="Resize the sidebar"
      aria-valuenow={width}
      aria-valuemin={SIDEBAR_MIN}
      aria-valuemax={SIDEBAR_MAX}
      tabIndex={0}
      title="Drag to resize the sidebar; arrow keys resize, Home resets, double-click resets"
      data-dragging={drag === null ? undefined : "true"}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={endDrag}
      onPointerCancel={endDrag}
      onDoubleClick={onReset}
      onKeyDown={onKeyDown}
    />
  );
}

interface DockResizerProps {
  percent: number;
  onChange: (percent: number) => void;
  onReset: () => void;
}

/** The horizontal splitter above the bottom dock. */
export function DockResizer({ percent, onChange, onReset }: DockResizerProps): JSX.Element {
  const [drag, setDrag] = useState<{
    origin: number;
    startPercent: number;
    mainHeight: number;
  } | null>(null);

  const onPointerDown = (event: ReactPointerEvent<HTMLDivElement>): void => {
    if (event.button !== 0) {
      return;
    }
    event.preventDefault();
    const mainHeight = event.currentTarget.parentElement?.getBoundingClientRect().height ?? 0;
    if (mainHeight <= 0) {
      return;
    }
    event.currentTarget.setPointerCapture(event.pointerId);
    setDrag({ origin: event.clientY, startPercent: percent, mainHeight });
  };
  const onPointerMove = (event: ReactPointerEvent<HTMLDivElement>): void => {
    if (drag === null) {
      return;
    }
    // Dragging up grows the dock: the delta is measured against the main column's height so the
    // value stays a percentage that survives a window resize.
    onChange(drag.startPercent + ((drag.origin - event.clientY) / drag.mainHeight) * 100);
  };
  const endDrag = (event: ReactPointerEvent<HTMLDivElement>): void => {
    if (drag === null) {
      return;
    }
    setDrag(null);
    if (event.currentTarget.hasPointerCapture(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId);
    }
  };
  const onKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>): void => {
    switch (event.key) {
      case "ArrowUp":
        event.preventDefault();
        onChange(percent + 3);
        break;
      case "ArrowDown":
        event.preventDefault();
        onChange(percent - 3);
        break;
      case "Home":
        event.preventDefault();
        onReset();
        break;
      case "End":
        event.preventDefault();
        onChange(DOCK_MAX);
        break;
      default:
        break;
    }
  };

  return (
    <div
      className="cd-dock-resizer"
      role="separator"
      aria-orientation="horizontal"
      aria-label="Resize the bottom panel"
      aria-valuenow={Math.round(percent)}
      aria-valuemin={DOCK_MIN}
      aria-valuemax={DOCK_MAX}
      tabIndex={0}
      title="Drag to resize the bottom panel; arrow keys resize, Home resets, double-click resets"
      data-dragging={drag === null ? undefined : "true"}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={endDrag}
      onPointerCancel={endDrag}
      onDoubleClick={onReset}
      onKeyDown={onKeyDown}
    />
  );
}
