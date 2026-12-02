/**
 * React binding for the framework-free shell store (`useSyncExternalStore`).
 *
 * This is the only file in `src/components/**` that touches the store; components receive plain
 * values and callbacks, which keeps them testable and keeps the view-model portable.
 */
import type { JSX } from "react";
import {
  createContext,
  useCallback,
  useContext,
  useSyncExternalStore,
  type ReactNode,
} from "react";

import type { CommandClient } from "../lib/api/commands";
import type { Transport } from "../lib/api/transport";
import type { ShellController } from "../lib/model/shellController";
import type { Action, ShellState } from "../lib/model/shellReducer";

interface ShellContextValue {
  controller: ShellController;
  client: CommandClient;
  transportKind: Transport["kind"];
}

const ShellContext = createContext<ShellContextValue | null>(null);

export function ShellProvider({
  controller,
  client,
  children,
}: {
  controller: ShellController;
  client: CommandClient;
  children: ReactNode;
}): JSX.Element {
  const state = useSyncExternalStore(
    controller.store.subscribe,
    controller.store.getState,
    controller.store.getState,
  );
  return (
    <ShellContext.Provider value={{ controller, client, transportKind: state.transportKind }}>
      {children}
    </ShellContext.Provider>
  );
}

function useShellContext(): ShellContextValue {
  const value = useContext(ShellContext);
  if (value === null) {
    throw new Error("the shell context is missing; wrap the app in <ShellProvider>");
  }
  return value;
}

/** The current shell state (subscribed; re-renders on change). */
export function useShellState(): ShellState {
  const { controller } = useShellContext();
  return useSyncExternalStore(
    controller.store.subscribe,
    controller.store.getState,
    controller.store.getState,
  );
}

/** The controller (stable identity: safe in effect deps). */
export function useShellController(): ShellController {
  return useShellContext().controller;
}

/** A stable dispatch callback for reducer actions. */
export function useShellDispatch(): (action: Action) => void {
  const controller = useShellController();
  return useCallback((action: Action) => controller.dispatch(action), [controller]);
}

/** The command client (for actions the controller does not wrap). */
export function useCommandClient(): CommandClient {
  return useShellContext().client;
}
