/**
 * Home (phase B6, research §8): the welcome surface. Recent workspaces, the five-step start
 * checklist (each step completed by a real event), the stat chips, recent files and the migrated
 * "Previous codedon sessions". It is a main-area destination, not a modal, so it keeps the activity
 * bar and the status bar.
 */
import { Button } from "react-aria-components";
import type { JSX } from "react";
import { useEffect, useState } from "react";

import {
  legacySessions,
  onboardingProgress,
  ONBOARDING_STEPS,
  recentWorkspaces,
  relativeTime,
  shouldShowOnboarding,
} from "../../lib/model/home";
import { useCommandClient, useShellController, useShellDispatch, useShellState } from "../useShell";

export function HomeView(): JSX.Element {
  const state = useShellState();
  const controller = useShellController();
  const client = useCommandClient();
  const dispatch = useShellDispatch();
  const [now, setNow] = useState(() => Date.now());
  const snapshot = state.settings;
  const workspaces = recentWorkspaces(state.workspaces.items, 5);
  const onboarding = snapshot?.effective.onboarding ?? {
    version: 1,
    completed: [],
    skipped: false,
  };
  const progress = onboardingProgress(onboarding);
  const showOnboarding = shouldShowOnboarding(onboarding);
  const migration = snapshot?.effective.migration;
  const previousSessions = legacySessions(migration);

  useEffect(() => {
    void controller.runtime.refreshHome();
  }, [controller.runtime]);

  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 60_000);
    return () => clearInterval(timer);
  }, []);

  const openWorkspace = async (id: string): Promise<void> => {
    try {
      await client.workspaceOpen(id);
      await controller.refreshWorkspaces();
      dispatch({ type: "activity/set", activity: "explorer" });
      dispatch({ type: "sidebar/show" });
    } catch (error) {
      controller.runtime.run("workspace.refresh");
      void error;
    }
  };

  return (
    <section className="cd-home" aria-label="Home">
      <header className="cd-home-hero">
        <h1 className="cd-home-title">codedon</h1>
        <p className="cd-home-tagline">
          Your workspace, the library, the agents and the receipts — one desktop app, one local
          engine.
        </p>
        <div className="cd-home-actions">
          <Button
            className="cd-button cd-button-primary"
            onPress={() => controller.runCommand("workspace.open")}
          >
            Open a folder…
          </Button>
          <Button className="cd-button" onPress={() => controller.runCommand("command.palette")}>
            Command palette
          </Button>
          <Button className="cd-button" onPress={() => controller.runCommand("settings.open")}>
            Settings
          </Button>
        </div>
      </header>

      <div className="cd-home-columns">
        <section className="cd-home-column" aria-labelledby="cd-home-recent">
          <h2 id="cd-home-recent" className="cd-home-heading">
            Recent workspaces
          </h2>
          {workspaces.length === 0 ? (
            <p className="cd-muted" data-testid="home-empty">
              No workspaces yet. Open a folder to start.
            </p>
          ) : (
            <ul className="cd-home-list">
              {workspaces.map((workspace) => (
                <li key={workspace.id} className="cd-home-workspace">
                  <button
                    type="button"
                    className="cd-home-workspace-button"
                    onClick={() => void openWorkspace(workspace.id)}
                    title={workspace.root.path}
                  >
                    <span className="cd-home-workspace-name">
                      {workspace.name}
                      {workspace.trusted ? null : (
                        <span className="cd-chip cd-chip-warn">untrusted</span>
                      )}
                    </span>
                    <span className="cd-home-workspace-path">{workspace.root.path}</span>
                    <span className="cd-home-workspace-time">
                      {relativeTime(workspace.last_opened_at ?? workspace.created_at, now)}
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          )}

          {previousSessions.length > 0 ? (
            <>
              <h2 className="cd-home-heading">Previous codedon sessions</h2>
              <p className="cd-muted" data-testid="home-legacy-note">
                Imported from the previous app. Open each folder once to register it here.
              </p>
              <ul className="cd-home-legacy">
                {previousSessions.map((path) => (
                  <li key={path} className="cd-home-legacy-row">
                    <span className="cd-home-workspace-path">{path}</span>
                  </li>
                ))}
              </ul>
            </>
          ) : null}

          {state.homeRecentFiles.length > 0 ? (
            <>
              <h2 className="cd-home-heading">Recent files</h2>
              <ul className="cd-home-list">
                {state.homeRecentFiles.slice(0, 8).map((file) => (
                  <li key={file.path}>
                    <button
                      type="button"
                      className="cd-home-file-button"
                      onClick={() => {
                        const workspace =
                          state.tabs.tabs[0]?.workspace ??
                          state.workspaces.openIds.at(-1) ??
                          state.workspaces.items.at(-1)?.id ??
                          null;
                        if (workspace !== null) {
                          void controller.openFile(workspace, file.path);
                        }
                      }}
                    >
                      <span className="cd-home-file-name">{file.path.split("/").at(-1)}</span>
                      <span className="cd-home-file-dir">{file.path}</span>
                      <span className="cd-home-workspace-time">
                        {relativeTime(file.opened_at, now)}
                      </span>
                    </button>
                  </li>
                ))}
              </ul>
            </>
          ) : null}
        </section>

        <section className="cd-home-column" aria-labelledby="cd-home-start">
          <h2 id="cd-home-start" className="cd-home-heading">
            {showOnboarding ? progress.label : "Getting started"}
          </h2>
          {showOnboarding ? (
            <>
              <ol className="cd-onboarding" data-testid="onboarding">
                {ONBOARDING_STEPS.map((step) => {
                  const done = onboarding.completed.includes(step.id);
                  return (
                    <li key={step.id} className="cd-onboarding-step" data-done={done}>
                      <span className="cd-onboarding-marker" aria-hidden="true">
                        {done ? "✓" : "○"}
                      </span>
                      <span className="cd-onboarding-label">{step.label}</span>
                      <span className="cd-visually-hidden">{done ? " (done)" : " (not done)"}</span>
                      {done ? null : (
                        <Button
                          className="cd-button"
                          onPress={() => controller.runCommand(step.surface)}
                        >
                          Do it
                        </Button>
                      )}
                    </li>
                  );
                })}
              </ol>
              <Button
                className="cd-button"
                onPress={() => {
                  controller.runCommand("onboarding.skip");
                }}
              >
                Skip the checklist
              </Button>
            </>
          ) : (
            <p className="cd-muted">
              The start checklist is complete. Settings → Help &amp; diagnostics can show it again.
            </p>
          )}

          <h2 className="cd-home-heading">Setup</h2>
          <dl className="cd-diagnostics">
            <dt>Engine</dt>
            <dd>{state.engine.status?.state ?? "unknown"}</dd>
            <dt>Contract</dt>
            <dd>
              {state.engine.status?.shellContractVersion ?? "v1"} · engine{" "}
              {state.engine.status?.health?.schemaRevision ?? "?"}
            </dd>
            <dt>Updates</dt>
            <dd>
              {state.update === null
                ? "…"
                : state.update.state === "unconfigured"
                  ? "not configured until the packaging phase"
                  : state.update.state}
            </dd>
            <dt>Doctor</dt>
            <dd>{state.doctor === null ? "not run yet" : state.doctor.countsLine}</dd>
          </dl>
          <div className="cd-home-actions">
            <Button className="cd-button" onPress={() => controller.runCommand("view.doctor")}>
              Check my setup
            </Button>
            <Button className="cd-button" onPress={() => controller.runCommand("about.open")}>
              About codedon
            </Button>
          </div>
        </section>
      </div>

      <footer className="cd-home-stats">
        <span className="cd-chip">{state.workspaces.items.length} workspaces</span>
        <span className="cd-chip">{state.tabs.tabs.length} open tabs</span>
        <span className="cd-chip">
          {state.engine.status?.health?.engineState === "ready" ? "engine ready" : "engine offline"}
        </span>
        <span className="cd-chip">
          {state.keymap === null ? "keymap loading" : `${state.keymap.bindings.length} bindings`}
        </span>
      </footer>
    </section>
  );
}
