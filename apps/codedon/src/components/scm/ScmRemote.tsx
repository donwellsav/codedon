/**
 * The Remote surface: the configured remotes, the durable remote jobs and branch management.
 *
 * The three network verbs are **durable B3 jobs** (schema revision 31): pressing one submits the
 * engine's preflighted argv, then this panel polls the job row and its log until it settles and
 * reads `git_remote_job` for the typed result. Progress is the job log, cancellation is
 * `job_cancel`, retry is `job_retry`, and an `interrupted` job is rendered as "whether the remote
 * changed is unknown" — never as success.
 *
 * The branch menu lists local and remote-tracking branches with their ahead/behind drift and opens
 * an accessible dialog for create/rename/delete/set-upstream. The engine owns every rule
 * (checked-out protection, unmerged refusal, invalid names); this panel only surfaces the typed
 * refusal and never offers a force.
 */
import type { JSX } from "react";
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

import type { GitBranchesResponse } from "../../lib/api/generated/GitBranchesResponse";
import type { GitConflictsResponse } from "../../lib/api/generated/GitConflictsResponse";
import type { GitRemoteJobResultResponse } from "../../lib/api/generated/GitRemoteJobResultResponse";
import type { GitRemotesResponse } from "../../lib/api/generated/GitRemotesResponse";
import type { GitStartOperationView } from "../../lib/api/generated/GitStartOperationView";
import type { JobView } from "../../lib/api/generated/JobView";
import { failureCode, failureMessage } from "../../lib/scm/failure";
import {
  START_OPERATION_KINDS,
  branchDeleteRefusal,
  branchDialogTitle,
  branchRows,
  branchUpstreamRefusal,
  branchesSummary,
  remoteFailurePlan,
  remoteGate,
  remoteJobCancelGate,
  remoteJobPhaseNote,
  remoteJobResultNote,
  remoteJobRetryGate,
  remoteResultNote,
  remoteRowLabel,
  remoteStepLines,
  remotesSummary,
  startOperationActionLabel,
  startOperationButtonLabel,
  startOperationConflicted,
  startOperationGate,
  startOperationLabel,
  startOperationResultNote,
  startOperationTitle,
  startOperationsRefusal,
  type BranchAction,
  type BranchRow,
  type RemoteFailurePlan,
  type RemoteVerb,
} from "../../lib/scm/model";
import { useCommandClient, useShellState } from "../useShell";
import { ScmTags } from "./ScmTags";

/** One durable remote job the panel is following. */
interface RemoteJobState {
  verb: RemoteVerb;
  id: string;
  job: JobView;
  log: string[];
  result: GitRemoteJobResultResponse | null;
  settled: boolean;
}

/** One branch dialog's editable state. */
interface BranchDialogState {
  action: BranchAction;
  row: BranchRow | null;
  name: string;
  startPoint: string;
  upstream: string;
}

/** The remote list, the durable verb jobs and the branch menu. */
export function ScmRemote({ root }: { root: string }): JSX.Element {
  const client = useCommandClient();
  const revision = useShellState().gitRevision;
  const [remotes, setRemotes] = useState<GitRemotesResponse | null>(null);
  const [branches, setBranches] = useState<GitBranchesResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<RemoteVerb | null>(null);
  const [job, setJob] = useState<RemoteJobState | null>(null);
  const [failure, setFailure] = useState<RemoteFailurePlan | null>(null);
  const [selectedBranch, setSelectedBranch] = useState<string | null>(null);
  const [dialog, setDialog] = useState<BranchDialogState | null>(null);
  const [branchNote, setBranchNote] = useState<string | null>(null);
  const [branchError, setBranchError] = useState<string | null>(null);
  const [branchBusy, setBranchBusy] = useState(false);
  const [conflicts, setConflicts] = useState<GitConflictsResponse | null>(null);
  const [startDialog, setStartDialog] = useState<{
    kind: GitStartOperationView;
    target: string;
  } | null>(null);
  const [startBusy, setStartBusy] = useState(false);
  const [startNote, setStartNote] = useState<string | null>(null);
  const [startError, setStartError] = useState<string | null>(null);
  const [startConflict, setStartConflict] = useState(false);
  const [refresh, setRefresh] = useState(0);

  const load = useCallback(async (): Promise<void> => {
    try {
      const [nextRemotes, nextBranches, nextConflicts] = await Promise.all([
        client.gitRemotes({ workspace: root }),
        client.gitBranches({ workspace: root }),
        client.gitConflicts({ workspace: root }),
      ]);
      setRemotes(nextRemotes);
      setBranches(nextBranches);
      setConflicts(nextConflicts);
      setError(null);
      setSelectedBranch((current) => {
        const rows = branchRows(nextBranches);
        if (current !== null && rows.some((row) => row.key === current)) {
          return current;
        }
        return rows.find((row) => row.current)?.key ?? rows[0]?.key ?? null;
      });
    } catch (loadFailure) {
      setRemotes(null);
      setBranches(null);
      setConflicts(null);
      setError(failureMessage(loadFailure));
    }
  }, [client, root]);

  useEffect(() => {
    void load();
  }, [load, revision, refresh]);

  // Poll the durable job until it settles, then read the typed result once.
  const jobId = job?.id;
  const jobSettled = job?.settled ?? true;
  useEffect(() => {
    if (jobId === undefined || jobSettled) {
      return;
    }
    let cancelled = false;
    const tick = async (): Promise<void> => {
      try {
        const row = await client.jobGet(jobId);
        const chunk = await client.jobLog(jobId, { lines: 300 });
        if (cancelled) {
          return;
        }
        const terminal = row.phase !== "queued" && row.phase !== "running";
        if (terminal) {
          // Read the typed result **before** marking the job settled: the effect's cleanup runs
          // when `settled` flips true, and awaiting afterwards would be discarded as cancelled.
          const result = await client.gitRemoteJob(jobId);
          if (cancelled) {
            return;
          }
          setJob((current) =>
            current !== null && current.id === jobId
              ? {
                  ...current,
                  job: row,
                  log: chunk.data.length === 0 ? [] : chunk.data.split("\n"),
                  result,
                  settled: true,
                }
              : current,
          );
          setRefresh((current) => current + 1);
          return;
        }
        setJob((current) =>
          current !== null && current.id === jobId
            ? {
                ...current,
                job: row,
                log: chunk.data.length === 0 ? [] : chunk.data.split("\n"),
                settled: false,
              }
            : current,
        );
      } catch (pollFailure) {
        if (!cancelled) {
          setError(failureMessage(pollFailure));
        }
      }
    };
    void tick();
    const handle = window.setInterval(() => void tick(), 500);
    return () => {
      cancelled = true;
      window.clearInterval(handle);
    };
  }, [client, jobId, jobSettled]);

  const run = async (verb: RemoteVerb): Promise<void> => {
    setBusy(verb);
    setFailure(null);
    setError(null);
    try {
      const request = { workspace: root };
      const accepted =
        verb === "fetch"
          ? await client.gitFetch(request)
          : verb === "pull"
            ? await client.gitPull(request)
            : await client.gitPush(request);
      setJob({
        verb,
        id: accepted.job.id,
        job: accepted.job,
        log: [],
        result: null,
        settled: false,
      });
    } catch (runFailure) {
      setFailure(remoteFailurePlan(failureCode(runFailure), failureMessage(runFailure)));
    } finally {
      setBusy(null);
    }
  };

  const cancelJob = async (): Promise<void> => {
    if (job === null) {
      return;
    }
    try {
      await client.jobCancel(job.id);
      const row = await client.jobGet(job.id);
      setJob((current) => (current === null ? current : { ...current, job: row }));
    } catch (cancelFailure) {
      setError(failureMessage(cancelFailure));
    }
  };

  const retryJob = async (): Promise<void> => {
    if (job === null) {
      return;
    }
    try {
      const created = await client.jobRetry(job.id);
      const row = await client.jobGet(created.job);
      setJob({
        verb: job.verb,
        id: created.job,
        job: row,
        log: [],
        result: null,
        settled: false,
      });
      setFailure(null);
    } catch (retryFailure) {
      setError(failureMessage(retryFailure));
    }
  };

  const rows = useMemo(() => branchRows(branches), [branches]);
  const selected = rows.find((row) => row.key === selectedBranch) ?? null;
  // A start verb is offered only when no operation is in progress; the engine still owns the rule.
  const startBlocked = startOperationsRefusal(conflicts);

  const openStartDialog = (kind: GitStartOperationView): void => {
    setStartError(null);
    setStartNote(null);
    setStartConflict(false);
    // Prefill with the selected branch when it is not the checked-out branch (merging a branch
    // into itself is never useful), otherwise leave the target empty for the user to type.
    const prefill = selected !== null && !selected.current ? selected.name : "";
    setStartDialog({ kind, target: prefill });
  };

  const submitStart = async (state: { kind: GitStartOperationView; target: string }): Promise<void> => {
    setStartBusy(true);
    setStartError(null);
    setStartConflict(false);
    try {
      const response = await client.gitOperation({
        workspace: root,
        kind: state.kind,
        target: state.target.trim(),
      });
      setStartNote(startOperationResultNote(response));
      setStartConflict(startOperationConflicted(response));
      setStartDialog(null);
      setRefresh((current) => current + 1);
    } catch (submitFailure) {
      setStartError(`${failureCode(submitFailure)}: ${failureMessage(submitFailure)}`);
    } finally {
      setStartBusy(false);
    }
  };

  const openBranchDialog = (action: BranchAction, row: BranchRow | null): void => {
    setBranchError(null);
    setBranchNote(null);
    setDialog({
      action,
      row,
      name: action === "create" ? "" : (row?.name ?? ""),
      startPoint: "",
      upstream: row?.upstream ?? "",
    });
  };

  const submitBranchDialog = async (state: BranchDialogState): Promise<void> => {
    setBranchBusy(true);
    setBranchError(null);
    try {
      let note: string;
      if (state.action === "create") {
        const created = await client.gitBranchCreate({
          workspace: root,
          name: state.name,
          ...(state.startPoint.trim().length === 0 ? {} : { start_point: state.startPoint.trim() }),
        });
        note = `Created branch ${created.branch}.`;
      } else if (state.action === "rename") {
        const renamed = await client.gitBranchRename({
          workspace: root,
          from: state.row?.name ?? "",
          to: state.name,
        });
        note = `Renamed branch ${renamed.from} to ${renamed.to}.`;
      } else if (state.action === "delete") {
        const deleted = await client.gitBranchDelete({
          workspace: root,
          name: state.row?.name ?? "",
          remote_tracking: state.row?.kind === "remote",
        });
        note = `Deleted ${deleted.name}.`;
      } else if (state.action === "upstream") {
        const upstream = await client.gitBranchUpstream({
          workspace: root,
          ...(state.row === null ? {} : { branch: state.row.name }),
          upstream: state.upstream.trim(),
        });
        note = `Set ${upstream.branch}'s upstream to ${upstream.upstream ?? "none"}.`;
      } else {
        const upstream = await client.gitBranchUpstream({
          workspace: root,
          ...(state.row === null ? {} : { branch: state.row.name }),
        });
        note = `Unset ${upstream.branch}'s upstream.`;
      }
      setBranchNote(note);
      setDialog(null);
      setRefresh((current) => current + 1);
    } catch (submitFailure) {
      setBranchError(`${failureCode(submitFailure)}: ${failureMessage(submitFailure)}`);
    } finally {
      setBranchBusy(false);
    }
  };

  const gate = (verb: RemoteVerb): { enabled: boolean; reason: string } =>
    remoteGate(remotes, verb);
  const phaseNote = remoteJobPhaseNote(job?.job ?? null);
  const cancelGate = remoteJobCancelGate(job?.job ?? null);
  const retryGate = remoteJobRetryGate(job?.job ?? null);
  const jobResult = job?.result ?? null;
  const resultSteps = remoteStepLines(jobResult?.outcome ?? null);
  const refusalPlan =
    jobResult?.refusal === undefined
      ? null
      : remoteFailurePlan(jobResult.refusal.code, jobResult.refusal.message);
  const startGate =
    startDialog === null
      ? null
      : startOperationGate(conflicts, startDialog.kind, startDialog.target);

  return (
    <div className="cd-scm-surface-body" data-testid="scm-remote">
      <header className="cd-scm-surface-head">
        <div>
          <h2 className="cd-scm-heading">Remote</h2>
          <p className="cd-muted" data-testid="scm-remote-summary">
            {remotesSummary(remotes)}
          </p>
        </div>
        <Button className="cd-button" onPress={() => setRefresh((current) => current + 1)}>
          Refresh remotes
        </Button>
      </header>
      {error === null ? null : (
        <p className="cd-error" role="alert" data-testid="scm-remote-error">
          {error}
        </p>
      )}
      {remotes !== null && remotes.remotes.length === 0 ? (
        <p className="cd-muted">
          This repository has no remote. Add one in a terminal, then refresh; the engine never
          prompts for a credential.
        </p>
      ) : null}
      {remotes === null ? null : (
        <ul className="cd-scm-remotes" aria-label="Remotes" data-testid="scm-remote-list">
          {remotes.remotes.map((remote) => (
            <li key={remote.name} className="cd-scm-remote-row">
              <div>
                <p className="cd-scm-remote-name">{remoteRowLabel(remote)}</p>
                <p className="cd-muted">
                  {remote.tracking.length === 0
                    ? "No tracking refs fetched yet."
                    : `${remote.tracking.length} tracking ref${remote.tracking.length === 1 ? "" : "s"}: ${remote.tracking.slice(0, 6).join(", ")}${remote.tracking.length > 6 ? ", …" : ""}`}
                </p>
              </div>
            </li>
          ))}
        </ul>
      )}
      <div className="cd-scm-remote-actions" role="group" aria-label="Remote operations">
        {(["fetch", "pull", "push"] as const).map((verb) => {
          const { enabled, reason } = gate(verb);
          const id = `cd-scm-remote-${verb}-reason`;
          return (
            <div key={verb} className="cd-scm-remote-action">
              <Button
                className="cd-button"
                aria-describedby={id}
                isDisabled={busy !== null || !enabled}
                onPress={() => void run(verb)}
              >
                {busy === verb
                  ? `${verb === "fetch" ? "Fetching" : verb === "pull" ? "Pulling" : "Pushing"}…`
                  : verb === "fetch"
                    ? "Fetch"
                    : verb === "pull"
                      ? "Pull (fast-forward)"
                      : "Push"}
              </Button>
              <span id={id} className="cd-muted">
                {reason}
              </span>
            </div>
          );
        })}
      </div>
      {failure === null ? null : (
        <div className="cd-scm-remote-failure" role="alert" data-testid="scm-remote-failure">
          <h3 className="cd-scm-subheading">
            {failure.title} <span className="cd-chip">{failure.code}</span>
          </h3>
          <p>{failure.body}</p>
        </div>
      )}
      <section
        className="cd-scm-start"
        aria-label="Start a history operation"
        data-testid="scm-start"
      >
        <header className="cd-scm-surface-head">
          <div>
            <h3 className="cd-scm-subheading">Start a history operation</h3>
            <p className="cd-muted" data-testid="scm-start-summary">
              {startBlocked ??
                "Merge, rebase or cherry-pick in-app; a conflict opens the Merge surface."}
            </p>
          </div>
        </header>
        <div
          className="cd-scm-remote-actions"
          role="group"
          aria-label="Start a history operation"
        >
          {START_OPERATION_KINDS.map((kind) => {
            const id = `cd-scm-start-${kind}-reason`;
            const disabled = startBlocked !== null || busy !== null || startBusy;
            return (
              <div key={kind} className="cd-scm-remote-action">
                <Button
                  className="cd-button"
                  aria-describedby={id}
                  isDisabled={disabled}
                  onPress={() => openStartDialog(kind)}
                >
                  {startOperationButtonLabel(kind)}
                </Button>
                <span id={id} className="cd-muted">
                  {startBlocked ?? `Run git ${startOperationLabel(kind)} in-app; never forced.`}
                </span>
              </div>
            );
          })}
        </div>
        {startNote === null ? null : (
          <p className="cd-muted" role="status" data-testid="scm-start-note">
            {startNote}
          </p>
        )}
        {startConflict ? (
          <p className="cd-error" role="status" data-testid="scm-start-conflict">
            The operation stopped on a conflict. Open the Merge surface to resolve the files, then
            continue or abort it.
          </p>
        ) : null}
        {startError === null ? null : (
          <p className="cd-error" role="alert" data-testid="scm-start-error">
            {startError}
          </p>
        )}
      </section>
      {job === null ? null : (
        <section
          className="cd-scm-remote-job"
          aria-label="Durable remote job"
          data-testid="scm-remote-job"
        >
          <h3 className="cd-scm-subheading">Durable job</h3>
          <p className="cd-muted" role="status" data-testid="scm-remote-job-phase">
            {phaseNote}
          </p>
          <div className="cd-scm-remote-actions" role="group" aria-label="Job actions">
            <div className="cd-scm-remote-action">
              <Button
                className="cd-button"
                isDisabled={!cancelGate.enabled}
                aria-describedby="cd-scm-remote-cancel-reason"
                onPress={() => void cancelJob()}
              >
                Cancel job
              </Button>
              <span id="cd-scm-remote-cancel-reason" className="cd-muted">
                {cancelGate.reason}
              </span>
            </div>
            <div className="cd-scm-remote-action">
              <Button
                className="cd-button"
                isDisabled={!retryGate.enabled}
                aria-describedby="cd-scm-remote-retry-reason"
                onPress={() => void retryJob()}
              >
                Retry job
              </Button>
              <span id="cd-scm-remote-retry-reason" className="cd-muted">
                {retryGate.reason}
              </span>
            </div>
          </div>
          <p className="cd-muted" role="status" data-testid="scm-remote-result">
            {remoteJobResultNote(jobResult)}
          </p>
          {refusalPlan === null ? null : (
            <div className="cd-scm-remote-failure" role="alert" data-testid="scm-remote-failure">
              <h3 className="cd-scm-subheading">
                {refusalPlan.title} <span className="cd-chip">{refusalPlan.code}</span>
              </h3>
              <p>{refusalPlan.body}</p>
            </div>
          )}
          {jobResult?.outcome === undefined ? null : (
            <p className="cd-muted">{remoteResultNote(jobResult.outcome)}</p>
          )}
          <pre
            className="cd-scm-remote-log"
            aria-label="Remote job log"
            data-testid="scm-remote-job-log"
          >
            {[...resultSteps, ...job.log].join("\n")}
          </pre>
        </section>
      )}

      <section className="cd-scm-branches" aria-label="Branches" data-testid="scm-branches">
        <header className="cd-scm-surface-head">
          <div>
            <h3 className="cd-scm-subheading">Branches</h3>
            <p className="cd-muted" data-testid="scm-branches-summary">
              {branchesSummary(branches)}
            </p>
          </div>
          <MenuTrigger>
            <Button className="cd-button" aria-label="Branch menu">
              Branch menu
            </Button>
            <Popover>
              <Menu
                aria-label="Branch actions"
                onAction={(key) => {
                  const action = String(key) as BranchAction;
                  // Defer the modal a tick: the menu item's own press must finish before the
                  // overlay mounts, otherwise that same interaction is an outside press and the
                  // dismissable overlay closes immediately.
                  window.setTimeout(() => {
                    if (action === "create") {
                      openBranchDialog("create", null);
                    } else if (selected !== null) {
                      openBranchDialog(action, selected);
                    }
                  }, 0);
                }}
              >
                <MenuItem id="create">Create branch…</MenuItem>
                <MenuItem id="rename" isDisabled={selected === null || selected.kind === "remote"}>
                  Rename branch…
                </MenuItem>
                <MenuItem
                  id="delete"
                  isDisabled={selected === null || branchDeleteRefusal(selected) !== null}
                >
                  Delete branch…
                </MenuItem>
                <MenuItem
                  id="upstream"
                  isDisabled={selected === null || branchUpstreamRefusal(selected) !== null}
                >
                  Set upstream…
                </MenuItem>
                <MenuItem
                  id="unset-upstream"
                  isDisabled={selected === null || selected.upstream === null}
                >
                  Unset upstream
                </MenuItem>
              </Menu>
            </Popover>
          </MenuTrigger>
        </header>
        {branches === null ? null : (
          <ul className="cd-scm-branch-list" aria-label="Branches" data-testid="scm-branch-list">
            {rows.map((row) => (
              <li key={row.key}>
                <Button
                  className="cd-button cd-scm-branch-row"
                  aria-pressed={row.key === selectedBranch}
                  onPress={() => setSelectedBranch(row.key)}
                >
                  {row.label}
                </Button>
              </li>
            ))}
          </ul>
        )}
        {selected === null ? null : (
          <p className="cd-muted" data-testid="scm-branch-selected">
            Selected {selected.name}
            {selected.kind === "remote" ? " (remote-tracking)" : ""}
            {branchDeleteRefusal(selected) === null ? "." : ` — ${branchDeleteRefusal(selected)}`}
          </p>
        )}
        {branchNote === null ? null : (
          <p className="cd-muted" role="status" data-testid="scm-branch-note">
            {branchNote}
          </p>
        )}
        {branchError === null ? null : (
          <p className="cd-error" role="alert" data-testid="scm-branch-error">
            {branchError}
          </p>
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
            <Dialog aria-label={branchDialogTitle(dialog.action)}>
              <Heading slot="title" className="cd-scm-subheading">
                {branchDialogTitle(dialog.action)}
              </Heading>
              <form
                onSubmit={(event) => {
                  event.preventDefault();
                  void submitBranchDialog(dialog);
                }}
              >
                {dialog.action === "create" || dialog.action === "rename" ? (
                  <TextField
                    value={dialog.name}
                    onChange={(name) => setDialog({ ...dialog, name })}
                  >
                    <Label>{dialog.action === "create" ? "Branch name" : "New name"}</Label>
                    <Input />
                  </TextField>
                ) : null}
                {dialog.action === "create" ? (
                  <TextField
                    value={dialog.startPoint}
                    onChange={(startPoint) => setDialog({ ...dialog, startPoint })}
                  >
                    <Label>Start point</Label>
                    <Input placeholder="HEAD" />
                  </TextField>
                ) : null}
                {dialog.action === "upstream" ? (
                  <TextField
                    value={dialog.upstream}
                    onChange={(upstream) => setDialog({ ...dialog, upstream })}
                  >
                    <Label>Upstream</Label>
                    <Input placeholder="origin/main" />
                  </TextField>
                ) : null}
                {dialog.action === "delete" ? (
                  <p className="cd-muted">
                    {dialog.row?.kind === "remote"
                      ? `Delete the local remote-tracking ref ${dialog.row.name}? The remote itself is not changed.`
                      : `Delete ${dialog.row?.name ?? "the branch"}? git's safe delete is used: an unmerged branch is refused, never forced.`}
                  </p>
                ) : null}
                {branchError === null ? null : (
                  <p className="cd-error" role="alert" data-testid="scm-branch-dialog-error">
                    {branchError}
                  </p>
                )}
                <div className="cd-scm-dialog-actions">
                  <Button
                    className="cd-button"
                    type="submit"
                    isDisabled={
                      branchBusy ||
                      (dialog.action !== "delete" &&
                        dialog.action !== "unset-upstream" &&
                        dialog.name.trim().length === 0) ||
                      (dialog.action === "upstream" && dialog.upstream.trim().length === 0)
                    }
                  >
                    {dialog.action === "create"
                      ? "Create"
                      : dialog.action === "rename"
                        ? "Rename"
                        : dialog.action === "delete"
                          ? "Delete"
                          : dialog.action === "upstream"
                            ? "Set upstream"
                            : "Unset upstream"}
                  </Button>
                  <Button className="cd-button" onPress={() => setDialog(null)}>
                    Cancel
                  </Button>
                </div>
              </form>
            </Dialog>
          </Modal>
        </ModalOverlay>
      )}

      {startDialog === null ? null : (
        <ModalOverlay
          className="cd-scm-modal"
          isOpen
          isDismissable
          onOpenChange={(open) => {
            if (!open) {
              setStartDialog(null);
            }
          }}
        >
          <Modal className="cd-scm-dialog">
            <Dialog aria-label={startOperationTitle(startDialog.kind)}>
              <Heading slot="title" className="cd-scm-subheading">
                {startOperationTitle(startDialog.kind)}
              </Heading>
              <form
                onSubmit={(event) => {
                  event.preventDefault();
                  if (startGate?.enabled === true) {
                    void submitStart(startDialog);
                  }
                }}
              >
                <TextField
                  value={startDialog.target}
                  onChange={(target) => setStartDialog({ ...startDialog, target })}
                >
                  <Label>Target revision</Label>
                  <Input placeholder="origin/main" />
                </TextField>
                <p className="cd-muted" data-testid="scm-start-gate">
                  {startGate?.reason ?? ""}
                </p>
                {startError === null ? null : (
                  <p className="cd-error" role="alert" data-testid="scm-start-dialog-error">
                    {startError}
                  </p>
                )}
                <div className="cd-scm-dialog-actions">
                  <Button
                    className="cd-button"
                    type="submit"
                    isDisabled={startBusy || startGate?.enabled !== true}
                  >
                    {startOperationActionLabel(startDialog.kind)}
                  </Button>
                  <Button className="cd-button" onPress={() => setStartDialog(null)}>
                    Cancel
                  </Button>
                </div>
              </form>
            </Dialog>
          </Modal>
        </ModalOverlay>
      )}
      <ScmTags root={root} />
    </div>
  );
}
