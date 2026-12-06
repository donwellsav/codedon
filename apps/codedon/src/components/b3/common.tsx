/**
 * Shared plumbing for the phase-B3 panels: the active root id and a polling hook.
 *
 * The root is the shell's active workspace (the engine resolves a root **id**, never a path from
 * the body). Jobs are engine-global, so the Jobs panel does not need a root.
 */
import { useEffect, useMemo, useRef, useState } from "react";

import { useShellState } from "../useShell";
import "./b3.css";

/** The first opened workspace id, else the first registered one (the engine's root id). */
export function useRootId(): string | null {
  const state = useShellState();
  return useMemo(() => {
    if (state.activeWorkspace !== null) {
      return state.activeWorkspace;
    }
    if (state.workspaces.openIds.length > 0) {
      return state.workspaces.openIds[0] ?? null;
    }
    return state.workspaces.items[0]?.id ?? null;
  }, [state.activeWorkspace, state.workspaces.openIds, state.workspaces.items]);
}

/** A polled loader: runs once, then on the interval, and stops on unmount. */
export function usePolled<T>(
  load: () => Promise<T>,
  intervalMs: number,
  deps: ReadonlyArray<unknown>,
): { data: T | null; error: string | null; loading: boolean; reload: () => void } {
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [tick, setTick] = useState(0);
  const mounted = useRef(true);
  const loadRef = useRef(load);
  loadRef.current = load;

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    async function run(): Promise<void> {
      try {
        const value = await loadRef.current();
        if (!cancelled) {
          setData(value);
          setError(null);
        }
      } catch (failure) {
        if (!cancelled) {
          setError(failure instanceof Error ? failure.message : String(failure));
        }
      } finally {
        if (!cancelled) {
          setLoading(false);
        }
      }
    }
    void run();
    const timer = setInterval(() => {
      void run();
    }, intervalMs);
    return () => {
      cancelled = true;
      clearInterval(timer);
    };
  }, [intervalMs, tick, ...deps]);

  return {
    data,
    error,
    loading,
    reload: () => {
      setLoading(true);
      setTick((value) => value + 1);
    },
  };
}

/** A status badge: the label is always in the accessible text (never colour alone). */
export function Badge(props: { tone: string; label: string }): React.ReactElement {
  return (
    <span className={`cd-b3-badge cd-b3-tone-${props.tone}`} data-tone={props.tone}>
      {props.label}
    </span>
  );
}
