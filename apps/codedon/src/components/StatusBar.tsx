import type { JSX } from "react";
/**
 * The status bar: the honest, always-visible answer to "is the engine connected, and what versions
 * are we running?" — plus the information a coder actually reads while typing: branch, problems,
 * cursor position, language and encoding/EOL.
 *
 * The 2026 chrome pass gave the bar an explicit hierarchy instead of one flat row:
 *
 * - **left (connection):** the engine state as a word and a dot; the contract pair, engine version
 *   and transport are secondary facts on the same line at lower emphasis;
 * - **right (coding context):** problems, cursor position, language, encoding/EOL, branch,
 *   workspaces, pending chord, theme. Controls are real buttons (the branch menu, the problems
 *   count) with 24 px hit areas; the plain facts are text.
 *
 * The state is the supervisor's (`connecting|ready|restarting|failed`), the contract pair is
 * shell-vs-engine, and an event gap is shown as "events were missed" until the resync completes.
 *
 * The branch control is the reference product's status-bar branch menu: the checked-out branch, its
 * ahead/behind drift and a dirty marker, from the same `git_status` read the SCM panel uses, and a
 * keyboard-operable menu that switches branches or creates-and-switches one. It refreshes on
 * `git.changed` (the shell's `gitRevision`) and hides itself when the workspace is not a repository.
 *
 * The cursor position is published by the editor as a `codedon:editor-selection` window event (the
 * editor owns selection; the shell only displays it), so no view-model state was added for it.
 */
import { useCallback, useEffect, useMemo, useState } from "react";
import {
  Button,
  Dialog,
  Heading,
  Input,
  Label,
  Menu,
  MenuItem,
  MenuTrigger,
  Modal,
  ModalOverlay,
  Popover,
  TextField,
} from "react-aria-components";

import type { GitBranchesResponse } from "../lib/api/generated/GitBranchesResponse";
import type { GitStatusResponse } from "../lib/api/generated/GitStatusResponse";
import {
  canQueryEngine,
  connectionView,
  contractPair,
  engineVersionLabel,
} from "../lib/model/engineModel";
import { activeTab } from "../lib/model/tabs";
import { languageChip } from "../lib/model/explorer";
import { diagnosticsSummary } from "../lib/model/indexLsp";
import type { DiagnosticsState } from "../lib/model/indexLsp";
import { mergeDiagnosticSets } from "../lib/lsp/model";
import { failureCode, failureMessage } from "../lib/scm/failure";
import {
  branchNameError,
  branchStatusView,
  branchSwitchRefusal,
  switchableBranchRows,
} from "../lib/scm/model";
import { useRootId } from "./b3/common";
import { Icon } from "./Icons";
import { useCommandClient, useShellDispatch, useShellState } from "./useShell";

const TONE_LABEL: Record<string, string> = {
  ok: "Ready",
  busy: "Busy",
  warn: "Attention",
  error: "Error",
  muted: "Idle",
};

/** Merge the push and pull diagnostic views into one summary for the bar (never double-counts). */
function diagnosisCounts(
  push: DiagnosticsState,
  pull: DiagnosticsState,
): { errors: number; warnings: number; total: number } {
  const paths = new Set([...Object.keys(push), ...Object.keys(pull)]);
  const merged: Record<string, ReturnType<typeof mergeDiagnosticSets>> = {};
  for (const path of paths) {
    const document = mergeDiagnosticSets(push[path], pull[path], path);
    if (document !== undefined) {
      merged[path] = document;
    }
  }
  return diagnosticsSummary(merged as DiagnosticsState);
}

/** The latest cursor position the editor published for the active tab. */
function useActiveCursor(tabId: string | null): { line: number; column: number } | null {
  const [cursor, setCursor] = useState<{
    tabId: string;
    line: number;
    column: number;
  } | null>(null);

  useEffect(() => {
    const listener = (event: Event): void => {
      const detail = (event as CustomEvent<{ tabId?: string; line?: number; column?: number }>)
        .detail;
      if (
        detail === undefined ||
        typeof detail.tabId !== "string" ||
        typeof detail.line !== "number" ||
        typeof detail.column !== "number"
      ) {
        return;
      }
      setCursor({ tabId: detail.tabId, line: detail.line, column: detail.column + 1 });
    };
    window.addEventListener("codedon:editor-selection", listener);
    return () => {
      window.removeEventListener("codedon:editor-selection", listener);
    };
  }, []);

  return tabId !== null && cursor !== null && cursor.tabId === tabId
    ? { line: cursor.line, column: cursor.column }
    : null;
}

/**
 * The status-bar branch control: the current branch, ahead/behind and dirty marker, a keyboard menu
 * to switch branches, and a create-and-switch dialog. Rendering nothing when the workspace is not a
 * git repository keeps the status bar honest (there is no branch to show).
 */
function BranchControl(): JSX.Element | null {
  const client = useCommandClient();
  const root = useRootId();
  const revision = useShellState().gitRevision;
  const [status, setStatus] = useState<GitStatusResponse | null>(null);
  const [branches, setBranches] = useState<GitBranchesResponse | null>(null);
  const [available, setAvailable] = useState(false);
  const [dialogOpen, setDialogOpen] = useState(false);
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<string | null>(null);

  const load = useCallback(async (): Promise<void> => {
    if (root === null) {
      setAvailable(false);
      return;
    }
    try {
      const [nextStatus, nextBranches] = await Promise.all([
        client.gitStatus({ workspace: root }),
        client.gitBranches({ workspace: root }),
      ]);
      // The E2E bridge returns `undefined` for a command it does not fake; a real engine always
      // answers the typed shape. Either way the control only appears for a real repository.
      if (nextStatus === undefined || nextStatus === null || typeof nextStatus !== "object") {
        setAvailable(false);
        return;
      }
      setStatus(nextStatus);
      setBranches(
        nextBranches !== undefined && nextBranches !== null && typeof nextBranches === "object"
          ? nextBranches
          : null,
      );
      setAvailable(true);
    } catch {
      setAvailable(false);
    }
  }, [client, root]);

  useEffect(() => {
    void load();
  }, [load, revision]);

  // The git.changed event is the primary refresh; the interval is the fallback when a frame is
  // missed (the read is bounded and cheap).
  useEffect(() => {
    const timer = setInterval(() => void load(), 10_000);
    return () => clearInterval(timer);
  }, [load]);

  if (!available || root === null) {
    return null;
  }
  const view = branchStatusView(status);
  const rows = switchableBranchRows(branches);

  const switchTo = async (branch: string): Promise<void> => {
    setBusy(true);
    try {
      await client.gitCheckout({ workspace: root, branch, create: false });
      setNote(`Switched to ${branch}.`);
      setDialogOpen(false);
      await load();
    } catch (failure) {
      setNote(`${failureCode(failure)}: ${failureMessage(failure)}`);
    } finally {
      setBusy(false);
    }
  };

  const createAndSwitch = async (): Promise<void> => {
    const error = branchNameError(name.trim());
    if (error !== null) {
      setNote(error);
      return;
    }
    setBusy(true);
    try {
      await client.gitBranchCreate({ workspace: root, name: name.trim() });
      await client.gitCheckout({ workspace: root, branch: name.trim(), create: false });
      setNote(`Created and switched to ${name.trim()}.`);
      setDialogOpen(false);
      setName("");
      await load();
    } catch (failure) {
      setNote(`${failureCode(failure)}: ${failureMessage(failure)}`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <span
      className="cd-status-branch"
      data-testid="status-branch-control"
      title="Branch status menu"
    >
      <MenuTrigger>
        <Button
          className="cd-status-item cd-status-branch-button"
          aria-describedby="cd-status-branch-detail"
          data-testid="status-branch"
        >
          <Icon name="source-control" size={12} />
          <span className="cd-visually-hidden">Branch: </span>
          {view.label}
        </Button>
        <Popover className="cd-menu-popover">
          <Menu
            aria-label="Branch status menu"
            onAction={(key) => {
              if (key === "create") {
                setNote(null);
                setDialogOpen(true);
              } else {
                void switchTo(String(key));
              }
            }}
          >
            {rows.length === 0 ? (
              <MenuItem id="no-branches" isDisabled>
                No local branches
              </MenuItem>
            ) : null}
            {rows.map((row) => {
              const refusal = branchSwitchRefusal(row);
              return (
                <MenuItem
                  key={row.key}
                  id={row.name}
                  isDisabled={refusal !== null}
                  textValue={refusal === null ? row.label : `${row.label} — ${refusal}`}
                >
                  {row.label}
                  {refusal === null ? "" : ` — ${refusal}`}
                </MenuItem>
              );
            })}
            <MenuItem id="create">Create branch…</MenuItem>
          </Menu>
        </Popover>
      </MenuTrigger>
      <span className="cd-visually-hidden" id="cd-status-branch-detail">
        {view.detail}
      </span>
      {note === null ? null : (
        <span className="cd-visually-hidden" role="status">
          {note}
        </span>
      )}
      {dialogOpen ? (
        <ModalOverlay
          className="cd-scm-modal"
          isOpen
          isDismissable
          onOpenChange={(open) => {
            if (!open) {
              setDialogOpen(false);
            }
          }}
        >
          <Modal className="cd-scm-dialog">
            <Dialog aria-labelledby="cd-status-branch-dialog-title">
              <Heading slot="title" id="cd-status-branch-dialog-title" className="cd-agent-title">
                Create branch
              </Heading>
              <p className="cd-muted">
                The engine creates the branch at HEAD and this control switches to it.
              </p>
              <TextField value={name} onChange={setName}>
                <Label className="cd-scm-label">Branch name</Label>
                <Input className="cd-input" />
              </TextField>
              {note === null ? null : (
                <p className="cd-error" role="alert">
                  {note}
                </p>
              )}
              <div className="cd-scm-dialog-actions">
                <Button className="cd-button" onPress={() => setDialogOpen(false)}>
                  Cancel
                </Button>
                <Button
                  className="cd-button"
                  isDisabled={busy}
                  onPress={() => void createAndSwitch()}
                >
                  Create and switch
                </Button>
              </div>
            </Dialog>
          </Modal>
        </ModalOverlay>
      ) : null}
    </span>
  );
}

/** The encoding/EOL pair, as the engine's `DocumentMeta` reports it (never inferred from the path). */
function EncodingItem({ encoding, eol }: { encoding: string; eol: string }): JSX.Element {
  const encodingLabel = encoding.toUpperCase();
  const eolLabel = eol.toUpperCase();
  return (
    <span
      className="cd-status-item cd-status-fact"
      data-testid="status-encoding"
      title={`Encoding ${encodingLabel}, ${eolLabel} line endings (the engine owns both)`}
    >
      <span className="cd-visually-hidden">Encoding: </span>
      {encodingLabel}
      <span aria-hidden="true" className="cd-status-sep">
        ·
      </span>
      <span className="cd-visually-hidden">Line endings: </span>
      {eolLabel}
    </span>
  );
}

export function StatusBar(): JSX.Element {
  const state = useShellState();
  const dispatch = useShellDispatch();
  const view = connectionView(state.engine.status);
  const ready = canQueryEngine(state.engine.status);
  const workspaceCount = state.workspaces.items.length;
  const gap = state.gap;
  const tab = activeTab(state.tabs);
  const document = tab === null ? undefined : state.documents[tab.id];
  const cursor = useActiveCursor(tab?.id ?? null);
  const problems = useMemo(
    () => diagnosisCounts(state.lspDiagnostics, state.lspPullDiagnostics),
    [state.lspDiagnostics, state.lspPullDiagnostics],
  );
  const language = tab === null ? null : languageChip(tab.path);
  const meta = document?.status === "loaded" ? document.meta : null;
  const position =
    cursor ?? (tab !== null && document?.status === "loaded" ? { line: 1, column: 1 } : null);
  const problemsLabel =
    problems.total === 0
      ? "No problems"
      : `${problems.errors} error${problems.errors === 1 ? "" : "s"}, ${problems.warnings} warning${problems.warnings === 1 ? "" : "s"}`;

  return (
    <footer className="cd-status" aria-label="Status">
      <div className="cd-status-group cd-status-connection-group">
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
        <span className="cd-status-secondary">
          <span
            className="cd-status-item cd-status-fact"
            title="Wire contract: shell and engine versions"
          >
            <span className="cd-visually-hidden">Contract: </span>
            {contractPair(state.engine.status)}
          </span>
          <span className="cd-status-item cd-status-fact" title="Engine version">
            <span className="cd-visually-hidden">Engine version: </span>
            {engineVersionLabel(state.engine.status)}
          </span>
          <span className="cd-status-item cd-status-fact" data-testid="transport-kind">
            <span className="cd-visually-hidden">Transport: </span>
            {state.transportKind === "tauri"
              ? "desktop shell"
              : state.transportKind === "e2e"
                ? "test bridge"
                : "no shell"}
          </span>
        </span>
        {gap !== null ? (
          <span className="cd-status-item cd-status-warn" role="status" data-testid="gap-notice">
            Events missed ({gap.reason}); {gap.refreshing ? "refreshing…" : "refreshed"}
          </span>
        ) : null}
      </div>
      <div className="cd-status-group cd-status-context-group">
        <button
          type="button"
          className="cd-status-item cd-status-action cd-status-attention"
          data-testid="status-attention"
          data-count={state.attention.length}
          title="Agent approvals, failed jobs and diagnostics — open Attention"
          onClick={() => dispatch({ type: "attention/open" })}
        >
          <Icon name="attention" size={12} />
          <span className="cd-visually-hidden">Attention: </span>
          <span>{state.attention.length}</span>
          <span className="cd-visually-hidden">
            {" "}
            item{state.attention.length === 1 ? "" : "s"} need a human
          </span>
        </button>
        <button
          type="button"
          className="cd-status-item cd-status-action cd-status-problems"
          data-tone={problems.errors > 0 ? "error" : problems.warnings > 0 ? "warn" : "ok"}
          data-testid="status-problems"
          // The visible text ("0 · 0") must be part of the accessible name (WCAG 2.5.3 /
          // axe label-content-name-mismatch), and the name must not contain the word "Problems"
          // because the activity bar's Problems button already owns that name (role queries stay
          // unambiguous).
          aria-label={`${problems.errors} · ${problems.warnings} diagnostics — ${
            problems.total === 0 ? "none reported" : problemsLabel
          }`}
          title={
            ready
              ? `${problemsLabel} — open the Problems view`
              : "The engine is not connected; there are no live diagnostics"
          }
          onClick={() => {
            dispatch({ type: "activity/set", activity: "problems" });
          }}
        >
          <Icon name="problems" size={12} />
          <span aria-hidden="true">
            {problems.errors} <span className="cd-status-sep">·</span> {problems.warnings}
          </span>
        </button>
        {position === null ? null : (
          <span
            className="cd-status-item cd-status-fact"
            data-testid="status-position"
            title="Cursor position (line and column)"
          >
            <span className="cd-visually-hidden">Cursor: </span>
            {`Ln ${position.line}, Col ${position.column}`}
          </span>
        )}
        {language === null ? null : (
          <span
            className="cd-status-item cd-status-fact"
            data-testid="status-language"
            title="The editor language for the active file"
          >
            <span className="cd-visually-hidden">Language: </span>
            {language}
          </span>
        )}
        {meta === null ? null : <EncodingItem encoding={meta.encoding} eol={meta.eol} />}
        <BranchControl />
        <span className="cd-status-item cd-status-fact" title="Registered workspaces">
          <span className="cd-visually-hidden">Workspaces: </span>
          {ready ? `${workspaceCount} workspace${workspaceCount === 1 ? "" : "s"}` : "—"}
        </span>
        {state.pendingChord !== null ? (
          <span className="cd-status-item cd-status-keys" role="status" data-testid="pending-chord">
            {state.pendingChord} …
          </span>
        ) : null}
        {state.keymap !== null && state.keymap.conflicts.length > 0 ? (
          <span className="cd-status-item cd-status-warn" data-testid="keymap-conflicts">
            {state.keymap.conflicts.length} key conflict
            {state.keymap.conflicts.length === 1 ? "" : "s"}
          </span>
        ) : null}
        <span className="cd-status-item cd-status-fact cd-status-theme" data-testid="theme-name">
          {state.settings === null
            ? "theme …"
            : state.settings.effective.appearance.theme === "system"
              ? "theme: system"
              : `theme: ${state.settings.effective.appearance.theme}`}
        </span>
      </div>
    </footer>
  );
}
