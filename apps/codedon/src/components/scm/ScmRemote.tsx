/**
 * The Remote surface: the configured remotes, the current branch's upstream state and the three
 * network verbs.
 *
 * Every button is disabled for an explicit reason (no remote, no upstream, detached HEAD, behind
 * the upstream), the engine re-checks everything, and a failure is explained from its typed error
 * code — including the cases that matter here: auth failure (this engine never prompts), divergence
 * (nothing is merged or forced) and a rejected non-fast-forward push (never forced).
 */
import type { JSX } from "react";
import { useCallback, useEffect, useState } from "react";
import { Button } from "react-aria-components";

import type { GitRemoteResponse } from "../../lib/api/generated/GitRemoteResponse";
import type { GitRemotesResponse } from "../../lib/api/generated/GitRemotesResponse";
import { failureCode, failureMessage } from "../../lib/scm/failure";
import {
  remoteFailurePlan,
  remoteGate,
  remoteResultNote,
  remoteRowLabel,
  remoteStepLines,
  remotesSummary,
  type RemoteFailurePlan,
  type RemoteVerb,
} from "../../lib/scm/model";
import { useCommandClient, useShellState } from "../useShell";

/** The remote list, the verb buttons and the verb's progress log. */
export function ScmRemote({ root }: { root: string }): JSX.Element {
  const client = useCommandClient();
  const revision = useShellState().gitRevision;
  const [remotes, setRemotes] = useState<GitRemotesResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<RemoteVerb | null>(null);
  const [result, setResult] = useState<GitRemoteResponse | null>(null);
  const [failure, setFailure] = useState<RemoteFailurePlan | null>(null);
  const [refresh, setRefresh] = useState(0);

  const load = useCallback(async (): Promise<void> => {
    try {
      setRemotes(await client.gitRemotes({ workspace: root }));
      setError(null);
    } catch (loadFailure) {
      setRemotes(null);
      setError(failureMessage(loadFailure));
    }
  }, [client, root]);

  useEffect(() => {
    void load();
  }, [load, revision, refresh]);

  const run = async (verb: RemoteVerb): Promise<void> => {
    setBusy(verb);
    setResult(null);
    setFailure(null);
    try {
      const request = { workspace: root };
      const next =
        verb === "fetch"
          ? await client.gitFetch(request)
          : verb === "pull"
            ? await client.gitPull(request)
            : await client.gitPush(request);
      setResult(next);
      setRefresh((current) => current + 1);
    } catch (runFailure) {
      setFailure(remoteFailurePlan(failureCode(runFailure), failureMessage(runFailure)));
    } finally {
      setBusy(null);
    }
  };

  const gate = (verb: RemoteVerb): { enabled: boolean; reason: string } =>
    remoteGate(remotes, verb);
  const steps = remoteStepLines(result);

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
      {result === null ? null : (
        <>
          <p className="cd-muted" role="status" data-testid="scm-remote-result">
            {remoteResultNote(result)}
          </p>
          <pre
            className="cd-scm-remote-log"
            aria-label="Remote progress"
            data-testid="scm-remote-log"
          >
            {steps.length === 0 ? "(no output)" : steps.join("\n")}
          </pre>
        </>
      )}
    </div>
  );
}
