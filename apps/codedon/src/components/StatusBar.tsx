import type { JSX } from "react";
/**
 * The status bar: the honest, always-visible answer to "is the engine connected, and what versions
 * are we running?".
 *
 * The state is the supervisor's (`connecting|ready|restarting|failed`), the contract pair is
 * shell-vs-engine, and an event gap is shown as "events were missed" until the resync completes.
 */
import {
  canQueryEngine,
  connectionView,
  contractPair,
  engineVersionLabel,
} from "../lib/model/engineModel";
import { useShellState } from "./useShell";

const TONE_LABEL: Record<string, string> = {
  ok: "Ready",
  busy: "Busy",
  warn: "Attention",
  error: "Error",
  muted: "Idle",
};

export function StatusBar(): JSX.Element {
  const state = useShellState();
  const view = connectionView(state.engine.status);
  const ready = canQueryEngine(state.engine.status);
  const workspaceCount = state.workspaces.items.length;
  const gap = state.gap;

  return (
    <footer className="cd-status" aria-label="Status">
      <div className="cd-status-group">
        <span
          className="cd-status-item cd-status-connection"
          data-tone={view.tone}
          data-testid="engine-state"
          title={view.detail}
        >
          <span className="cd-status-dot" aria-hidden="true" />
          <span className="cd-status-label">
            <span className="cd-visually-hidden">Engine: </span>
            {view.label}
          </span>
          <span className="cd-visually-hidden"> ({TONE_LABEL[view.tone] ?? view.tone})</span>
        </span>
        <span className="cd-status-item" title="Wire contract: shell and engine versions">
          <span className="cd-visually-hidden">Contract: </span>
          {contractPair(state.engine.status)}
        </span>
        <span className="cd-status-item" title="Engine version">
          <span className="cd-visually-hidden">Engine version: </span>
          {engineVersionLabel(state.engine.status)}
        </span>
        <span className="cd-status-item" data-testid="transport-kind">
          <span className="cd-visually-hidden">Transport: </span>
          {state.transportKind === "tauri"
            ? "desktop shell"
            : state.transportKind === "e2e"
              ? "test bridge"
              : "no shell"}
        </span>
      </div>
      <div className="cd-status-group">
        {gap !== null ? (
          <span className="cd-status-item cd-status-warn" role="status" data-testid="gap-notice">
            Events missed ({gap.reason}); {gap.refreshing ? "refreshing…" : "refreshed"}
          </span>
        ) : null}
        <span className="cd-status-item">
          <span className="cd-visually-hidden">Workspaces: </span>
          {ready ? `${workspaceCount} workspace${workspaceCount === 1 ? "" : "s"}` : "—"}
        </span>
        {state.pendingChord !== null ? (
          <span className="cd-status-item cd-status-keys" role="status" data-testid="pending-chord">
            {state.pendingChord} …
          </span>
        ) : null}
        <span className="cd-status-item" data-testid="theme-name">
          {state.settings === null
            ? "theme …"
            : state.settings.effective.appearance.theme === "system"
              ? "theme: system"
              : `theme: ${state.settings.effective.appearance.theme}`}
        </span>
        {state.keymap !== null && state.keymap.conflicts.length > 0 ? (
          <span className="cd-status-item cd-status-warn" data-testid="keymap-conflicts">
            {state.keymap.conflicts.length} key conflict
            {state.keymap.conflicts.length === 1 ? "" : "s"}
          </span>
        ) : null}
        <span className="cd-status-item">B6</span>
      </div>
    </footer>
  );
}
