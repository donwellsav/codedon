/**
 * Home (phase B6, research §8): the welcome surface. Recent workspaces, the five-step start
 * checklist (each step completed by a real event), the stat chips, recent files and the migrated
 * "Previous codedon sessions". It is a main-area destination, not a modal, so it keeps the activity
 * bar and the status bar.
 *
 * Phase B8.11 fills the old `ide-home` surface's user-facing gaps with **real** routes only:
 *  - a receipts strip that creates a workspace receipt (`receipt_create`) and re-derives its verdict
 *    (`receipt_verify`) — each row is the engine's verdict, never a local guess;
 *  - "Start from the library" starter cards derived from `library_status`/`library_search`; a card
 *    exists only for a category the library actually returned;
 *  - clone-repository (`clone_create`), open-library and an intent→project Start flow that scaffolds
 *    (`library_scaffold`), vendors (`library_vend`) or registers+scaffolds a sample workspace, then
 *    opens the destination workspace. Every failure is rendered as the engine's message.
 */
import { Button } from "react-aria-components";
import { Dialog, Heading, Modal, ModalOverlay } from "react-aria-components";
import type { JSX } from "react";
import { useCallback, useEffect, useState } from "react";

import {
  cloneRequest,
  legacySessions,
  onboardingProgress,
  ONBOARDING_STEPS,
  recentWorkspaces,
  relativeTime,
  scaffoldRequest,
  shouldShowOnboarding,
  startTargetProblem,
  starterIntents,
  vendRecordId,
  vendRequest,
  workspaceReceiptClaim,
  workspaceReceiptRows,
  type StartMode,
  type StarterIntent,
  type WorkspaceReceiptRow,
} from "../../lib/model/home";
import { projectNameError } from "../../lib/model/projects";
import { useCommandClient, useShellController, useShellDispatch, useShellState } from "../useShell";

/** The engine error's message without pretending a UI-generated one is the same thing. */
function failureMessage(error: unknown): string {
  if (error instanceof Error) {
    return error.message;
  }
  if (typeof error === "object" && error !== null && "message" in error) {
    return String((error as { message: unknown }).message);
  }
  return String(error);
}

type LibraryState =
  | { status: "loading" }
  | { status: "unconfigured" }
  | { status: "error"; message: string }
  | { status: "ready"; intents: StarterIntent[] };

type ReceiptState =
  | { status: "loading"; rows: WorkspaceReceiptRow[] }
  | { status: "no-workspace"; rows: WorkspaceReceiptRow[] }
  | { status: "ready"; rows: WorkspaceReceiptRow[] }
  | { status: "error"; rows: WorkspaceReceiptRow[]; message: string };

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

  // Phase B8.11 home data.
  const activeWorkspace =
    state.workspaces.items.find((workspace) => workspace.id === state.activeWorkspace) ??
    state.workspaces.items[0] ??
    null;
  const activeWorkspaceId = activeWorkspace?.id ?? null;
  const trustedWorkspaces = state.workspaces.items.filter((workspace) => workspace.trusted);
  const [libraryState, setLibraryState] = useState<LibraryState>({ status: "loading" });
  const [receiptState, setReceiptState] = useState<ReceiptState>({
    status: "loading",
    rows: [],
  });
  const [receiptBusy, setReceiptBusy] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [cloneOpen, setCloneOpen] = useState(false);
  const [cloneUrl, setCloneUrl] = useState("");
  const [cloneName, setCloneName] = useState("");
  const [cloneError, setCloneError] = useState<string | null>(null);
  const [cloneBusy, setCloneBusy] = useState(false);
  const [intent, setIntent] = useState<StarterIntent | null>(null);
  const [startMode, setStartMode] = useState<StartMode>("scaffold");
  const [startRoot, setStartRoot] = useState(trustedWorkspaces[0]?.id ?? "");
  const [startName, setStartName] = useState("");
  const [sampleFolder, setSampleFolder] = useState<string | null>(null);
  const [sampleBusy, setSampleBusy] = useState(false);
  const [startError, setStartError] = useState<string | null>(null);
  const [startBusy, setStartBusy] = useState(false);

  useEffect(() => {
    void controller.runtime.refreshHome();
  }, [controller.runtime]);

  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 60_000);
    return () => clearInterval(timer);
  }, []);

  const loadLibrary = useCallback(async (): Promise<void> => {
    setLibraryState({ status: "loading" });
    try {
      const status = await client.libraryStatus();
      if (!status.configured) {
        setLibraryState({ status: "unconfigured" });
        return;
      }
      const page = await client.librarySearch({ limit: 24 });
      setLibraryState({
        status: "ready",
        intents: starterIntents(page.entries, page.facets.categories),
      });
    } catch (error) {
      setLibraryState({ status: "error", message: failureMessage(error) });
    }
  }, [client]);

  const loadReceipts = useCallback(async (): Promise<void> => {
    if (activeWorkspaceId === null) {
      setReceiptState({ status: "no-workspace", rows: [] });
      return;
    }
    setReceiptState((previous) => ({ status: "loading", rows: previous.rows }));
    try {
      const list = await client.receiptList({ workspace: activeWorkspaceId, limit: 5 });
      setReceiptState({ status: "ready", rows: workspaceReceiptRows(list.receipts) });
    } catch (error) {
      setReceiptState((previous) => ({
        status: "error",
        rows: previous.rows,
        message: failureMessage(error),
      }));
    }
  }, [activeWorkspaceId, client]);

  useEffect(() => {
    void loadLibrary();
  }, [loadLibrary]);

  useEffect(() => {
    void loadReceipts();
  }, [loadReceipts]);

  const openWorkspace = async (id: string): Promise<void> => {
    try {
      await client.workspaceOpen(id);
      await controller.refreshWorkspaces();
      dispatch({ type: "activity/set", activity: "explorer" });
      dispatch({ type: "sidebar/show" });
    } catch (error) {
      setActionError(failureMessage(error));
    }
  };

  const createReceipt = async (): Promise<void> => {
    if (activeWorkspace === null) {
      setActionError("Open a folder first; a workspace receipt is about a registered root.");
      return;
    }
    setReceiptBusy(true);
    setActionError(null);
    setNotice(null);
    try {
      const document = await client.receiptCreate({
        workspace: activeWorkspace.id,
        claim: workspaceReceiptClaim(activeWorkspace.name, activeWorkspace.root.path),
      });
      const id = typeof document.view["id"] === "string" ? document.view["id"] : "(receipt)";
      await loadReceipts();
      setNotice(
        `Receipt ${id} created. Its verdict is the engine's derivation; verify to re-check the stored seal.`,
      );
    } catch (error) {
      setActionError(`Could not create the workspace receipt: ${failureMessage(error)}`);
    } finally {
      setReceiptBusy(false);
    }
  };

  const verifyNewest = async (): Promise<void> => {
    const newest = receiptState.rows[0];
    if (newest === undefined) {
      return;
    }
    setReceiptBusy(true);
    setActionError(null);
    setNotice(null);
    try {
      const response = await client.receiptVerify(newest.id);
      await loadReceipts();
      setNotice(
        `Verify ${newest.id}: ${response.state} · ${
          response.matches_stored
            ? "the stored verdict matches the derived one"
            : "the stored verdict differs from the derived one"
        } · signing ${response.signing.state}.`,
      );
    } catch (error) {
      setActionError(`Could not verify the receipt: ${failureMessage(error)}`);
    } finally {
      setReceiptBusy(false);
    }
  };

  const submitClone = async (): Promise<void> => {
    const { request, problem } = cloneRequest(cloneUrl, cloneName);
    if (problem !== null || request === null) {
      setCloneError(problem ?? "The clone request is incomplete.");
      return;
    }
    setCloneBusy(true);
    setCloneError(null);
    try {
      const response = await client.cloneCreate(request);
      setCloneOpen(false);
      setCloneUrl("");
      setCloneName("");
      setNotice(
        `Clone job ${response.job.id} started for ${response.clone.name}; the Projects activity tracks it.`,
      );
    } catch (error) {
      setCloneError(`The engine refused the clone: ${failureMessage(error)}`);
    } finally {
      setCloneBusy(false);
    }
  };

  const openStart = (starter: StarterIntent, mode: StartMode = "scaffold"): void => {
    setIntent(starter);
    setStartMode(mode);
    setStartRoot(trustedWorkspaces[0]?.id ?? "");
    setStartName(starter.category);
    setSampleFolder(null);
    setStartError(null);
    setNotice(null);
  };

  const chooseSampleFolder = async (): Promise<void> => {
    setSampleBusy(true);
    try {
      const folder = await client.dialogPickFolder();
      if (folder !== null) {
        setSampleFolder(folder);
      }
    } catch (error) {
      setStartError(`Could not open the folder chooser: ${failureMessage(error)}`);
    } finally {
      setSampleBusy(false);
    }
  };

  const submitStart = async (): Promise<void> => {
    if (intent === null) {
      return;
    }
    setStartError(null);
    const nameProblem = projectNameError(startName);
    if (nameProblem !== null) {
      setStartError(nameProblem);
      return;
    }
    setStartBusy(true);
    try {
      if (startMode === "sample") {
        if (sampleFolder === null) {
          setStartError("Choose the folder to register and scaffold the sample into.");
          return;
        }
        const created = await client.workspaceCreate({ path: sampleFolder, trust: true });
        const scaffolded = await client.libraryScaffold(
          scaffoldRequest(intent, { root: created.workspace.id, name: startName }),
        );
        setNotice(
          `Sample scaffold job ${scaffolded.job.id} started under ${sampleFolder}. Open the workspace to watch it.`,
        );
        setIntent(null);
        await controller.refreshWorkspaces();
        await openWorkspace(created.workspace.id);
        return;
      }
      if (trustedWorkspaces.length === 0) {
        setStartError(startTargetProblem({ root: "", name: startName }, false));
        return;
      }
      const problem = startTargetProblem({ root: startRoot, name: startName }, true);
      if (problem !== null) {
        setStartError(problem);
        return;
      }
      if (startMode === "vend") {
        const vend = await client.libraryVend(
          vendRecordId(intent),
          vendRequest({ root: startRoot, name: startName }),
        );
        setNotice(
          `Vendor job ${vend.job.id} started for ${vendRecordId(intent)} into ${startName}.`,
        );
      } else {
        const scaffolded = await client.libraryScaffold(
          scaffoldRequest(intent, { root: startRoot, name: startName }),
        );
        setNotice(
          `Scaffold job ${scaffolded.job.id} started for ${startName}. Open the workspace to watch it.`,
        );
      }
      setIntent(null);
      await controller.refreshWorkspaces();
      await openWorkspace(startRoot);
    } catch (error) {
      setStartError(`The engine refused the start request: ${failureMessage(error)}`);
    } finally {
      setStartBusy(false);
    }
  };

  const rowChipClass = (row: WorkspaceReceiptRow): string =>
    row.verdict === "verified"
      ? "cd-chip cd-chip-ok"
      : row.verdict === "contradicted"
        ? "cd-chip cd-chip-bad"
        : "cd-chip cd-chip-warn";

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
          <Button className="cd-button" onPress={() => setCloneOpen(true)}>
            Clone repository…
          </Button>
          <Button className="cd-button" onPress={() => controller.runCommand("activity.library")}>
            Open the library
          </Button>
          <Button className="cd-button" onPress={() => controller.runCommand("command.palette")}>
            Command palette
          </Button>
          <Button className="cd-button" onPress={() => controller.runCommand("settings.open")}>
            Settings
          </Button>
        </div>
      </header>

      {actionError !== null ? (
        <p className="cd-error" role="alert" data-testid="home-action-error">
          {actionError}
        </p>
      ) : null}
      {notice !== null ? (
        <p className="cd-sidebar-note" role="status" data-testid="home-notice">
          {notice}
        </p>
      ) : null}

      {receiptState.rows.length > 0 || activeWorkspaceId !== null ? (
        <section className="cd-home-receipts" aria-labelledby="cd-home-receipts-heading">
          <h2 id="cd-home-receipts-heading" className="cd-home-heading">
            Workspace receipts
          </h2>
          <p className="cd-muted">
            A workspace receipt is the engine&apos;s seal over one claim; creating it does not
            verify it — verify re-derives the verdict and compares it with the stored one.
          </p>
          <div className="cd-home-actions">
            <Button
              className="cd-button"
              isDisabled={receiptBusy || activeWorkspaceId === null}
              onPress={() => void createReceipt()}
            >
              Create workspace receipt
            </Button>
            <Button
              className="cd-button"
              isDisabled={receiptBusy || receiptState.rows.length === 0}
              onPress={() => void verifyNewest()}
            >
              Verify newest
            </Button>
          </div>
          {receiptState.status === "loading" ? (
            <p className="cd-muted" data-testid="home-receipts-loading">
              Reading the receipt store…
            </p>
          ) : null}
          {receiptState.status === "no-workspace" ? (
            <p className="cd-muted" data-testid="home-receipts-no-workspace">
              Open a folder to give the receipt a workspace subject.
            </p>
          ) : null}
          {receiptState.status === "error" ? (
            <p className="cd-error" role="alert">
              The receipt store is unavailable: {receiptState.message}
            </p>
          ) : null}
          {receiptState.status === "ready" && receiptState.rows.length === 0 ? (
            <p className="cd-muted" data-testid="home-receipts-empty">
              No workspace receipts yet. Create one above; it will appear here with the
              engine&apos;s verdict.
            </p>
          ) : null}
          {receiptState.rows.length > 0 ? (
            <ul className="cd-home-receipt-list" aria-label="Workspace receipts">
              {receiptState.rows.map((row) => (
                <li
                  key={row.id}
                  className="cd-home-receipt-row"
                  data-testid="home-receipt-row"
                  data-verdict={row.verdict}
                >
                  <span className={rowChipClass(row)}>{row.label}</span>
                  <span className="cd-home-receipt-claim">{row.claim}</span>
                  <span className="cd-home-workspace-time">
                    {row.detail} · {relativeTime(row.createdAt, now)}
                  </span>
                </li>
              ))}
            </ul>
          ) : null}
        </section>
      ) : null}

      {libraryState.status === "loading" ||
      libraryState.status === "error" ||
      (libraryState.status === "ready" && libraryState.intents.length > 0) ? (
        <section className="cd-home-library" aria-labelledby="cd-home-library-heading">
          <h2 id="cd-home-library-heading" className="cd-home-heading">
            Start from the library
          </h2>
          {libraryState.status === "loading" ? (
            <p className="cd-muted" data-testid="home-library-loading">
              Reading the library catalogue…
            </p>
          ) : null}
          {libraryState.status === "error" ? (
            <p className="cd-error" role="alert" data-testid="home-library-error">
              The library is unavailable: {libraryState.message}{" "}
              <Button className="cd-button" onPress={() => void loadLibrary()}>
                Retry
              </Button>
            </p>
          ) : null}
          {libraryState.status === "ready" && libraryState.intents.length === 0 ? (
            <p className="cd-muted" data-testid="home-library-empty">
              The library returned no categorised entries to start from.
            </p>
          ) : null}
          {libraryState.status === "ready" && libraryState.intents.length > 0 ? (
            <ul className="cd-home-cards" aria-label="Library starter cards">
              {libraryState.intents.map((starter) => (
                <li key={starter.id}>
                  <button
                    type="button"
                    className="cd-home-card"
                    data-testid="home-starter-card"
                    onClick={() => openStart(starter)}
                  >
                    <span className="cd-home-card-title">{starter.label}</span>
                    <span className="cd-home-card-detail">{starter.description}</span>
                    <span className="cd-home-card-picks">picks: {starter.picks.join(", ")}</span>
                  </button>
                </li>
              ))}
            </ul>
          ) : null}
        </section>
      ) : null}

      <div className="cd-home-columns">
        <section className="cd-home-column" aria-labelledby="cd-home-recent">
          <h2 id="cd-home-recent" className="cd-home-heading">
            Recent workspaces
          </h2>
          {workspaces.length === 0 ? (
            <div data-testid="home-empty">
              <p className="cd-muted">No workspaces yet. Open a folder to start.</p>
              <Button
                className="cd-button cd-button-primary"
                onPress={() => controller.runCommand("workspace.open")}
              >
                Open a folder…
              </Button>
            </div>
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
                  const needsFolder =
                    step.id !== "open-workspace" &&
                    step.id !== "use-palette" &&
                    activeWorkspaceId === null;
                  const needsTrust =
                    step.id === "run-check" && activeWorkspace !== null && !activeWorkspace.trusted;
                  return (
                    <li key={step.id} className="cd-onboarding-step" data-done={done}>
                      <span className="cd-onboarding-marker" aria-hidden="true">
                        {done ? "✓" : "○"}
                      </span>
                      <span className="cd-onboarding-label">{step.label}</span>
                      <span className="cd-visually-hidden">{done ? " (done)" : " (not done)"}</span>
                      {done ? null : needsFolder ? (
                        <span className="cd-onboarding-needs">Needs a folder</span>
                      ) : needsTrust ? (
                        <span className="cd-onboarding-needs">Trust it first</span>
                      ) : (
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

          <details className="cd-home-setup">
            <summary className="cd-home-heading">Setup details</summary>
            <dl className="cd-diagnostics">
              <dt>Engine</dt>
              <dd>{state.engine.status?.state ?? "unknown"}</dd>
              <dt>Contract</dt>
              <dd>
                {state.engine.status?.shellContractVersion ?? "v1"} · engine{" "}
                {state.engine.status?.health?.schemaRevision ?? "?"}
              </dd>
              <dt>Build</dt>
              <dd>{state.engine.status?.shellVersion ?? "development"}</dd>
              <dt>Doctor</dt>
              <dd>{state.doctor === null ? "not run yet" : state.doctor.countsLine}</dd>
            </dl>
          </details>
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
        <span className="cd-chip">
          {state.workspaces.items.length}{" "}
          {state.workspaces.items.length === 1 ? "workspace" : "workspaces"}
        </span>
        <span className="cd-chip">{state.tabs.tabs.length} open tabs</span>
        <span className="cd-chip">
          {state.engine.status?.health?.engineState === "ready" ? "engine ready" : "engine offline"}
        </span>
        <span className="cd-chip">
          {state.keymap === null ? "keymap loading" : `${state.keymap.bindings.length} bindings`}
        </span>
      </footer>

      {cloneOpen ? (
        <ModalOverlay
          className="cd-overlay"
          isOpen
          isDismissable
          onOpenChange={(open) => {
            if (!open) {
              setCloneOpen(false);
            }
          }}
        >
          <Modal className="cd-modal">
            <Dialog className="cd-dialog" aria-label="Clone repository">
              {() => (
                <>
                  <Heading slot="title" className="cd-dialog-title">
                    Clone repository
                  </Heading>
                  <p className="cd-muted">
                    The engine runs the git child as a durable job under its data directory and
                    records the clone row; nothing is written into a workspace.
                  </p>
                  <label className="cd-field">
                    <span className="cd-field-label">Repository URL or path</span>
                    <input
                      className="cd-input"
                      aria-label="Clone URL"
                      value={cloneUrl}
                      onChange={(event) => setCloneUrl(event.target.value)}
                      placeholder="https://github.com/owner/name.git"
                    />
                  </label>
                  <label className="cd-field">
                    <span className="cd-field-label">Clone row name (optional)</span>
                    <input
                      className="cd-input"
                      aria-label="Clone name"
                      value={cloneName}
                      onChange={(event) => setCloneName(event.target.value)}
                      placeholder="name"
                    />
                  </label>
                  {cloneError !== null ? (
                    <p className="cd-error" role="alert">
                      {cloneError}
                    </p>
                  ) : null}
                  <div className="cd-dialog-actions">
                    <Button
                      className="cd-button"
                      isDisabled={cloneBusy}
                      onPress={() => setCloneOpen(false)}
                    >
                      Cancel
                    </Button>
                    <Button
                      className="cd-button cd-button-primary"
                      isDisabled={cloneBusy}
                      onPress={() => void submitClone()}
                    >
                      Clone
                    </Button>
                  </div>
                </>
              )}
            </Dialog>
          </Modal>
        </ModalOverlay>
      ) : null}

      {intent !== null ? (
        <ModalOverlay
          className="cd-overlay"
          isOpen
          isDismissable
          onOpenChange={(open) => {
            if (!open) {
              setIntent(null);
            }
          }}
        >
          <Modal className="cd-modal">
            <Dialog className="cd-dialog" aria-label="Start a project from the library">
              {() => (
                <>
                  <Heading slot="title" className="cd-dialog-title">
                    Start from {intent.label}
                  </Heading>
                  <p className="cd-muted">
                    {intent.description}. The engine writes under a registered workspace and the job
                    is tracked in Projects.
                  </p>
                  <div className="cd-mode-tabs" role="tablist" aria-label="Start mode">
                    {(
                      [
                        ["scaffold", "New project (scaffold)"],
                        ["vend", "Vendor into a folder"],
                        ["sample", "Create sample workspace"],
                      ] as Array<[StartMode, string]>
                    ).map(([mode, label]) => (
                      <button
                        key={mode}
                        type="button"
                        role="tab"
                        aria-selected={startMode === mode}
                        className={startMode === mode ? "cd-mode-tab is-active" : "cd-mode-tab"}
                        onClick={() => {
                          setStartMode(mode);
                          setStartError(null);
                        }}
                      >
                        {label}
                      </button>
                    ))}
                  </div>
                  {startMode === "sample" ? (
                    <>
                      <p className="cd-muted">
                        Choose an empty folder: it is registered and trusted, then a sample project
                        from these picks is scaffolded into it and opened.
                      </p>
                      <div className="cd-dialog-actions">
                        <Button
                          className="cd-button"
                          isDisabled={sampleBusy}
                          onPress={() => void chooseSampleFolder()}
                        >
                          {sampleFolder === null
                            ? "Choose a folder…"
                            : "Choose a different folder…"}
                        </Button>
                        <span className="cd-muted" data-testid="home-sample-folder">
                          {sampleFolder ?? "no folder chosen"}
                        </span>
                      </div>
                    </>
                  ) : (
                    <label className="cd-field">
                      <span className="cd-field-label">Workspace to write under</span>
                      <select
                        aria-label="Start workspace"
                        className="cd-input"
                        value={startRoot}
                        onChange={(event) => setStartRoot(event.target.value)}
                      >
                        {trustedWorkspaces.map((workspace) => (
                          <option key={workspace.id} value={workspace.id}>
                            {workspace.name} — {workspace.root.path}
                          </option>
                        ))}
                      </select>
                    </label>
                  )}
                  <label className="cd-field">
                    <span className="cd-field-label">
                      {startMode === "vend" ? "Vendor folder" : "Project name"}
                    </span>
                    <input
                      className="cd-input"
                      aria-label="Start project name"
                      value={startName}
                      onChange={(event) => setStartName(event.target.value)}
                      placeholder="my-app"
                    />
                  </label>
                  {startMode === "vend" ? (
                    <p className="cd-muted">
                      Vendors the first pick ({vendRecordId(intent)}) plus its licence closure.
                    </p>
                  ) : (
                    <p className="cd-muted">Picks: {intent.picks.join(", ")}</p>
                  )}
                  {trustedWorkspaces.length === 0 && startMode !== "sample" ? (
                    <p className="cd-error" role="alert">
                      No trusted workspace is registered; use Create sample workspace or trust one
                      first.
                    </p>
                  ) : null}
                  {startError !== null ? (
                    <p className="cd-error" role="alert">
                      {startError}
                    </p>
                  ) : null}
                  <div className="cd-dialog-actions">
                    <Button
                      className="cd-button"
                      isDisabled={startBusy}
                      onPress={() => setIntent(null)}
                    >
                      Cancel
                    </Button>
                    <Button
                      className="cd-button cd-button-primary"
                      isDisabled={
                        startBusy ||
                        (startMode === "sample"
                          ? sampleFolder === null
                          : trustedWorkspaces.length === 0)
                      }
                      onPress={() => void submitStart()}
                    >
                      {startMode === "sample" ? "Create and open" : "Start"}
                    </Button>
                  </div>
                </>
              )}
            </Dialog>
          </Modal>
        </ModalOverlay>
      ) : null}
    </section>
  );
}
