/**
 * A minimal external store — the bridge between the framework-free view-models and React
 * (`useSyncExternalStore`), with **no state library** (research §4.6: Redux/Zustand/Jotai are
 * banned in step 6; the old repo's 114-action reducer is the model).
 */
export interface Store<T> {
  getState(): T;
  setState(update: T | ((previous: T) => T)): void;
  subscribe(listener: () => void): () => void;
}

export function createStore<T>(initial: T): Store<T> {
  let state = initial;
  const listeners = new Set<() => void>();

  return {
    getState: () => state,
    setState: (update) => {
      const next = typeof update === "function" ? (update as (previous: T) => T)(state) : update;
      if (Object.is(next, state)) {
        return;
      }
      state = next;
      for (const listener of listeners) {
        listener();
      }
    },
    subscribe: (listener) => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
  };
}
