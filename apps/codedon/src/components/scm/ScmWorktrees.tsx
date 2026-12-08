/**
 * The Worktrees surface (gap phase tags/worktrees/submodules).
 *
 * The worktree list is `git worktree list --porcelain` through the engine; adding is confined to the
 * engine's configured worktrees root (`<data>/worktrees/<workspace>`), and removal is refused with a
 * typed `git_worktree_locked|dirty|current` rather than forced. The Submodules section below it is
 * `git submodule status` + `.gitmodules`: `available: false` means the repository has no
 * `.gitmodules`, and every action explains that instead of calling git. No action ever passes a
 * recursive or forced flag.
 */
import type { JSX } from "react";
import { useCallback, useEffect, useMemo, useState } from "react";
import {
  Button,
  Checkbox,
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

import type { GitSubmodulesResponse } from "../../lib/api/generated/GitSubmodulesResponse";
import type { GitSubmoduleActionView } from "../../lib/api/generated/GitSubmoduleActionView";
import type { GitSubmoduleJobResponse } from "../../lib/api/generated/GitSubmoduleJobResponse";
import type { GitWorktreesResponse } from "../../lib/api/generated/GitWorktreesResponse";
import type { JobView } from "../../lib/api/generated/JobView";
import { failureCode, failureMessage } from "../../lib/scm/failure";
import {
  branchNameError,
  submoduleActionGate,
  submoduleJobResultNote,
  submoduleJobStartedNote,
  submoduleJobTerminal,
  submoduleRows,
  submoduleStateLabel,
  submodulesSummary,
  worktreeAddGate,
  worktreeActionResultNote,
  worktreeRemoveGate,
  worktreeRows,
  worktreeSummary,
  type WorktreeRow,
} from "../../lib/scm/model";
import { useCommandClient, useShellState } from "../useShell";

interface AddDialogState {
  branch: string;
  createBranch: boolean;
  startPoint: string;
}

/** The Worktrees surface: the worktree list/actions and the submodule list/actions. */
export function ScmWorktrees({ root }: { root: string }): JSX.Element {
  const client = useCommandClient();
  const revision = useShellState().gitRevision;
  const [worktrees, setWorktrees] = useState<GitWorktreesResponse | null>(null);
  const [submodules, setSubmodules] = useState<GitSubmodulesResponse | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [dialog, setDialog] = useState<AddDialogState | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [submoduleBusy, setSubmoduleBusy] = useState<GitSubmoduleActionView | null>(null);
  const [submoduleJob, setSubmoduleJob] = useState<JobView | null>(null);
  const [submoduleLines, setSubmoduleLines] = useState<string[]>([]);
  const [submoduleCancelBusy, setSubmoduleCancelBusy] = useState(false);
  const [refresh, setRefresh] = useState(0);

  const load = useCallback(async (): Promise<void> => {
    try {
      const [nextWorktrees, nextSubmodules] = await Promise.all([
        client.gitWorktrees({ workspace: root }),
        client.gitSubmodules({ workspace: root }),
      ]);
      setWorktrees(nextWorktrees);
      setSubmodules(nextSubmodules);
      setError(null);
      setSelected((current) => {
        const rows = worktreeRows(nextWorktrees);
        if (current !== null && rows.some((row) => row.key === current)) {
          return current;
        }
        return rows[0]?.key ?? null;
      });
    } catch (loadFailure) {
      setWorktrees(null);
      setSubmodules(null);
      setError(failureMessage(loadFailure));
    }
  }, [client, root]);

  useEffect(() => {
    void load();
  }, [load, revision, refresh]);

  const rows = useMemo(() => worktreeRows(worktrees), [worktrees]);
  const selectedRow = rows.find((row) => row.key === selected) ?? null;
  const submoduleGate = submoduleActionGate(submodules);
  const submoduleJobActive = submoduleJob !== null && !submoduleJobTerminal(submoduleJob);

  const addWorktree = async (state: AddDialogState): Promise<void> => {
    setBusy(true);
    setError(null);
    const gate = worktreeAddGate(state.branch, state.createBranch);
    if (!gate.enabled) {
      setError(gate.reason);
      setBusy(false);
      return;
    }
    try {
      const added = await client.gitWorktreeAdd({
        workspace: root,
        branch: state.branch.trim(),
        create_branch: state.createBranch,
        ...(state.createBranch && state.startPoint.trim().length > 0
          ? { start_point: state.startPoint.trim() }
          : {}),
      });
      setNote(worktreeActionResultNote("add", added.worktree.path));
      setDialog(null);
      setRefresh((current) => current + 1);
    } catch (failure) {
      setError(`${failureCode(failure)}: ${failureMessage(failure)}`);
    } finally {
      setBusy(false);
    }
  };

  const removeWorktree = async (row: WorktreeRow): Promise<void> => {
    setBusy(true);
    setError(null);
    try {
      const removed = await client.gitWorktreeRemove({ workspace: root, path: row.path });
      setNote(worktreeActionResultNote("remove", removed.path));
      setRefresh((current) => current + 1);
    } catch (failure) {
      setError(`${failureCode(failure)}: ${failureMessage(failure)}`);
    } finally {
      setBusy(false);
    }
  };

  const pruneWorktrees = async (): Promise<void> => {
    setBusy(true);
    setError(null);
    try {
      const pruned = await client.gitWorktreePrune({ workspace: root });
      setNote(worktreeActionResultNote("prune", pruned.pruned.join("; ")));
      setRefresh((current) => current + 1);
    } catch (failure) {
      setError(`${failureCode(failure)}: ${failureMessage(failure)}`);
    } finally {
      setBusy(false);
    }
  };

  /**
   * Run one submodule action as a durable job (schema revision 45). The route answers the job;
   * progress, phase and cancellation stay on the ordinary job routes, and the submodule listing is
   * re-read once the job settles so the panel reports the repository's real state.
   */
  const runSubmoduleAction = async (action: GitSubmoduleActionView): Promise<void> => {
    setSubmoduleBusy(action);
    setError(null);
    setNote(null);
    setSubmoduleLines([]);
    setSubmoduleJob(null);
    try {
      const request = { workspace: root };
      const result: GitSubmoduleJobResponse =
        action === "init"
          ? await client.gitSubmoduleInit(request)
          : action === "update"
            ? await client.gitSubmoduleUpdate(request)
            : await client.gitSubmoduleSync(request);
      setSubmoduleJob(result.job);
      setNote(submoduleJobStartedNote(result.action, result.job));
    } catch (failure) {
      setError(`${failureCode(failure)}: ${failureMessage(failure)}`);
    } finally {
      setSubmoduleBusy(null);
    }
  };

  const submoduleJobId = submoduleJob?.id ?? null;
  useEffect(() => {
    if (submoduleJobId === null) {
      return;
    }
    let cancelled = false;
    let offset = 0;
    const timer = setInterval(() => {
      void (async () => {
        try {
          const [next, chunk] = await Promise.all([
            client.jobGet(submoduleJobId),
            client.jobLog(submoduleJobId, { offset, max: 16_384 }),
          ]);
          if (cancelled) {
            return;
          }
          setSubmoduleJob(next);
          if (chunk.data.length > 0) {
            const lines = chunk.data
              .split(/\r?\n/)
              .map((line) => line.trimEnd())
              .filter((line) => line.length > 0);
            setSubmoduleLines((current) => [...current, ...lines].slice(-400));
          }
          offset = chunk.next_offset;
          if (submoduleJobTerminal(next)) {
            clearInterval(timer);
            setNote(submoduleJobResultNote(next));
            // The listing is the repository truth after the job; re-read it, including a failure
            // or cancellation (a cancelled update may have changed something).
            setRefresh((current) => current + 1);
          }
        } catch (failure) {
          if (cancelled) {
            return;
          }
          clearInterval(timer);
          setError(`${failureCode(failure)}: ${failureMessage(failure)}`);
        }
      })();
    }, 350);
    return () => {
      cancelled = true;
      clearInterval(timer);
    };
  }, [client, submoduleJobId]);

  const cancelSubmoduleJob = async (job: JobView): Promise<void> => {
    setSubmoduleCancelBusy(true);
    setError(null);
    try {
      const response = await client.jobCancel(job.id);
      setNote(`Cancellation of submodule job ${response.job} requested (${response.phase}).`);
    } catch (failure) {
      setError(`${failureCode(failure)}: ${failureMessage(failure)}`);
    } finally {
      setSubmoduleCancelBusy(false);
    }
  };

  const addGate = worktreeAddGate(dialog?.branch ?? "", dialog?.createBranch ?? false);
  const removeGate = selectedRow === null ? null : worktreeRemoveGate(selectedRow);

  return (
    <div className="cd-scm-surface-body" data-testid="scm-worktrees">
      <header className="cd-scm-surface-head">
        <div>
          <h2 className="cd-scm-heading">Worktrees</h2>
          <p className="cd-muted" data-testid="scm-worktrees-summary">
            {worktreeSummary(worktrees)}
          </p>
        </div>
        <div className="cd-scm-remote-actions" role="group" aria-label="Worktree actions">
          <Button className="cd-button" onPress={() => setRefresh((current) => current + 1)}>
            Refresh worktrees
          </Button>
          <Button
            className="cd-button"
            isDisabled={busy}
            onPress={() => setDialog({ branch: "", createBranch: true, startPoint: "" })}
          >
            Add worktree…
          </Button>
          <Button className="cd-button" isDisabled={busy} onPress={() => void pruneWorktrees()}>
            Prune worktrees
          </Button>
        </div>
      </header>
      {error === null ? null : (
        <p className="cd-error" role="alert" data-testid="scm-worktrees-error">
          {error}
        </p>
      )}
      {note === null ? null : (
        <p className="cd-muted" role="status" data-testid="scm-worktrees-note">
          {note}
        </p>
      )}
      {worktrees === null ? null : (
        <ul className="cd-scm-worktree-list" aria-label="Worktrees" data-testid="scm-worktree-list">
          {rows.map((row) => (
            <li key={row.key} className="cd-scm-remote-row">
              <Button
                className="cd-scm-row-button"
                aria-label={row.label}
                data-selected={selected === row.key}
                onPress={() => setSelected(row.key)}
              >
                <span className="cd-chip">{row.branch ?? "detached"}</span> {row.path}
                <span className="cd-muted">
                  {" "}
                  · {row.short}
                  {row.current ? " · current" : ""}
                  {row.main ? " · main" : ""}
                  {row.locked ? " · locked" : ""}
                  {row.prunable ? " · prunable" : ""}
                </span>
              </Button>
            </li>
          ))}
        </ul>
      )}
      {selectedRow === null || removeGate === null ? null : (
        <div className="cd-scm-branch-actions">
          <p className="cd-muted" data-testid="scm-worktree-selected">
            {selectedRow.label}
            {!removeGate.enabled ? ` — ${removeGate.reason}` : ""}
          </p>
          <Button
            className="cd-button"
            isDisabled={busy || !removeGate.enabled}
            aria-describedby="cd-scm-worktree-remove-reason"
            onPress={() => void removeWorktree(selectedRow)}
          >
            Remove worktree
          </Button>
          <p className="cd-muted" id="cd-scm-worktree-remove-reason">
            {removeGate.reason}
          </p>
        </div>
      )}

      <section className="cd-scm-submodules" aria-label="Submodules" data-testid="scm-submodules">
        <header className="cd-scm-surface-head">
          <div>
            <h3 className="cd-scm-heading">Submodules</h3>
            <p className="cd-muted" data-testid="scm-submodules-summary">
              {submodulesSummary(submodules)}
            </p>
          </div>
          <div className="cd-scm-remote-actions" role="group" aria-label="Submodule actions">
            <Button
              className="cd-button"
              isDisabled={submoduleBusy !== null || submoduleJobActive || !submoduleGate.enabled}
              aria-describedby="cd-scm-submodule-reason"
              onPress={() => void runSubmoduleAction("init")}
            >
              Init submodules
            </Button>
            <Button
              className="cd-button"
              isDisabled={submoduleBusy !== null || submoduleJobActive || !submoduleGate.enabled}
              aria-describedby="cd-scm-submodule-reason"
              onPress={() => void runSubmoduleAction("update")}
            >
              Update submodules
            </Button>
            <MenuTrigger>
              <Button
                className="cd-button"
                aria-label="Submodule menu"
                isDisabled={submoduleBusy !== null || submoduleJobActive || !submoduleGate.enabled}
              >
                More submodule actions
              </Button>
              <Popover className="cd-menu-popover">
                <Menu
                  aria-label="Submodule menu"
                  onAction={(key) => {
                    if (key === "sync") {
                      void runSubmoduleAction("sync");
                    }
                  }}
                >
                  <MenuItem id="sync">Sync submodule URLs…</MenuItem>
                </Menu>
              </Popover>
            </MenuTrigger>
          </div>
        </header>
        <p className="cd-muted" id="cd-scm-submodule-reason">
          {submoduleGate.reason}
        </p>
        {submoduleJob === null ? null : (
          <div
            className="cd-scm-submodule-job"
            role="group"
            aria-label="Submodule job"
            data-testid="scm-submodule-job"
          >
            <p className="cd-muted" role="status" data-testid="scm-submodule-job-phase">
              Job {submoduleJob.id}: {submoduleJob.phase}
              {submoduleJob.cancel_requested ? " (cancellation requested)" : ""}
            </p>
            {submoduleJobTerminal(submoduleJob) ? null : (
              <Button
                className="cd-button"
                isDisabled={submoduleCancelBusy}
                aria-label="Cancel submodule job"
                onPress={() => void cancelSubmoduleJob(submoduleJob)}
              >
                {submoduleCancelBusy ? "Cancelling…" : "Cancel submodule job"}
              </Button>
            )}
            {submoduleLines.length === 0 ? null : (
              <pre
                className="cd-scm-log"
                aria-label="Submodule job log"
                role="status"
                data-testid="scm-submodule-job-log"
              >
                {submoduleLines.join("\n")}
              </pre>
            )}
          </div>
        )}
        {submodules === null ? null : (
          <ul
            className="cd-scm-submodule-list"
            aria-label="Submodules"
            data-testid="scm-submodule-list"
          >
            {submoduleRows(submodules).map((row) => (
              <li key={row.key} className="cd-scm-remote-row">
                <p className="cd-scm-remote-name">
                  {row.path} · {submoduleStateLabel(row.state)}
                  {row.dirty ? " · dirty" : ""}
                </p>
                <p className="cd-muted">
                  pin {row.short}
                  {row.url === null ? "" : ` · ${row.url}`}
                  {row.branch === null ? "" : ` · branch ${row.branch}`}
                </p>
              </li>
            ))}
          </ul>
        )}
        {submoduleLines.length === 0 ? null : (
          <pre className="cd-scm-log" aria-label="Submodule output" role="status">
            {submoduleLines.join("\n")}
          </pre>
        )}
      </section>

      {dialog === null ? null : (
        <ModalOverlay
          className="cd-scm-modal"
          isOpen
          isDismissable
          onOpenChange={(open) => {
            if (!open) {
              setDialog(null);
            }
          }}
        >
          <Modal className="cd-scm-dialog">
            <Dialog aria-labelledby="cd-scm-worktree-dialog-title">
              <Heading slot="title" id="cd-scm-worktree-dialog-title" className="cd-agent-title">
                Add worktree
              </Heading>
              <p className="cd-muted">
                The path is derived under the configured worktrees root; the engine refuses anything
                outside it.
              </p>
              <TextField
                value={dialog.branch}
                onChange={(branch) => setDialog({ ...dialog, branch })}
              >
                <Label className="cd-scm-label">Branch</Label>
                <Input className="cd-input" />
              </TextField>
              <Checkbox
                isSelected={dialog.createBranch}
                onChange={(createBranch) => setDialog({ ...dialog, createBranch })}
              >
                Create the branch
              </Checkbox>
              {dialog.createBranch ? (
                <TextField
                  value={dialog.startPoint}
                  onChange={(startPoint) => setDialog({ ...dialog, startPoint })}
                >
                  <Label className="cd-scm-label">Start point (optional)</Label>
                  <Input className="cd-input" />
                </TextField>
              ) : null}
              <p className="cd-muted" data-testid="scm-worktree-add-gate">
                {addGate.reason}
              </p>
              <div className="cd-scm-dialog-actions">
                <Button className="cd-button" onPress={() => setDialog(null)}>
                  Cancel
                </Button>
                <Button
                  className="cd-button"
                  isDisabled={busy || !addGate.enabled}
                  onPress={() => void addWorktree(dialog)}
                >
                  Add
                </Button>
              </div>
            </Dialog>
          </Modal>
        </ModalOverlay>
      )}
    </div>
  );
}

/** The worktree add dialog's client-side validation (exported for the component test). */
export function worktreeDialogError(branch: string, createBranch: boolean): string | null {
  return createBranch ? branchNameError(branch.trim()) : null;
}
