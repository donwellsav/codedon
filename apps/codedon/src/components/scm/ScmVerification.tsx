/**
 * Source control → Verify: run explicit checks against the current changed paths and store a
 * verification object. The object is not a proof: it records what ran, the exit codes and whether
 * the covered paths moved during the run. Attaching it links it to a receipt without changing the
 * receipt's signed bytes.
 */
import { useCallback, useEffect, useMemo, useState } from "react";
import type { JSX } from "react";

import type { ReceiptListResponse } from "../../lib/receipts/types";
import type { VerificationCheckRequest, VerificationView } from "../../lib/agent/wire";
import { failureMessage } from "../../lib/scm/failure";
import { useCommandClient } from "../useShell";

interface CheckDraft {
  id: string;
  command: string;
}

function argvOf(command: string): string[] | null {
  const argv = command.trim().split(/\s+/).filter(Boolean);
  return argv.length === 0 ? null : argv;
}

/** Project a stored verification's headline. */
export function verificationHeadline(verification: VerificationView | null): string {
  if (verification === null) {
    return "No verification yet.";
  }
  return `${verification.verdict} · ${verification.checks.length} check(s) · ${verification.paths.length} path(s) · ${verification.id}`;
}

/** The Verify surface. */
export function ScmVerification({ root }: { root: string | null }): JSX.Element {
  const client = useCommandClient();
  const [paths, setPaths] = useState<Array<{ path: string; selected: boolean }>>([]);
  const [checks, setChecks] = useState<CheckDraft[]>([{ id: "test", command: "" }]);
  const [recent, setRecent] = useState<VerificationView[]>([]);
  const [current, setCurrent] = useState<VerificationView | null>(null);
  const [receipts, setReceipts] = useState<ReceiptListResponse | null>(null);
  const [receiptId, setReceiptId] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);

  const load = useCallback(async (): Promise<void> => {
    if (root === null) {
      setPaths([]);
      setRecent([]);
      return;
    }
    try {
      const [status, verifications, receiptList] = await Promise.all([
        client.gitStatus({ workspace: root }),
        client.verificationList(root),
        client.receiptList(),
      ]);
      setPaths(status.files.map((file) => ({ path: file.path, selected: true })));
      setRecent(verifications.verifications);
      setReceipts(receiptList);
      setError(null);
    } catch (failure) {
      setError(failureMessage(failure));
    }
  }, [client, root]);

  useEffect(() => {
    void load();
  }, [load]);

  const selectedPaths = useMemo(
    () => paths.filter((entry) => entry.selected).map((entry) => entry.path),
    [paths],
  );

  const run = async (): Promise<void> => {
    if (root === null) {
      return;
    }
    const requested: VerificationCheckRequest[] = [];
    for (const check of checks) {
      const argv = argvOf(check.command);
      if (argv === null) {
        setError(`check \`${check.id}\` has no command`);
        return;
      }
      requested.push({
        id: check.id.trim() === "" ? `check-${requested.length + 1}` : check.id.trim(),
        argv,
      });
    }
    setBusy(true);
    setError(null);
    setNote(null);
    try {
      const response = await client.verificationRun({
        workspace: root,
        paths: selectedPaths,
        checks: requested,
      });
      setCurrent(response.verification);
      setRecent((previous) => [response.verification, ...previous]);
      setNote(
        response.verification.verdict === "passed"
          ? "Checks passed and the covered paths were stable during the run."
          : `Verification recorded as ${response.verification.verdict}. Read the checks and path states.`,
      );
    } catch (failure) {
      setError(failureMessage(failure));
    } finally {
      setBusy(false);
    }
  };

  const attach = async (): Promise<void> => {
    if (current === null || receiptId === "") {
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const response = await client.verificationAttach(current.id, { receipt: receiptId });
      setCurrent(response.verification);
      setNote(`Linked to ${receiptId} (outside the receipt's signed bytes).`);
    } catch (failure) {
      setError(failureMessage(failure));
    } finally {
      setBusy(false);
    }
  };

  if (root === null) {
    return (
      <section aria-label="Verification" className="cd-scm-verify">
        <h2 className="cd-scm-diff-title">Verify</h2>
        <p className="cd-muted">Open a workspace to run a verification.</p>
      </section>
    );
  }

  return (
    <section aria-label="Verification" className="cd-scm-verify">
      <h2 className="cd-scm-diff-title">Verify changes</h2>
      <p className="cd-muted">
        Checks run as argv (no shell) in this workspace. The verification records exit codes,
        bounded output, and a SHA-256 of every covered path before and after. A pass is not proof of
        correctness.
      </p>
      {error === null ? null : (
        <p className="cd-error" role="alert">
          {error}
        </p>
      )}
      {note === null ? null : (
        <p className="cd-muted" role="status">
          {note}
        </p>
      )}

      <section aria-label="Covered paths" className="cd-scm-verify-section">
        <h3 className="cd-agent-subtitle">Covered paths</h3>
        {paths.length === 0 ? (
          <p className="cd-muted">No changed paths reported by Git.</p>
        ) : (
          <ul className="cd-scm-verify-paths">
            {paths.map((entry) => (
              <li key={entry.path}>
                <label className="cd-checkbox">
                  <input
                    type="checkbox"
                    checked={entry.selected}
                    onChange={(event) =>
                      setPaths((previous) =>
                        previous.map((row) =>
                          row.path === entry.path
                            ? { ...row, selected: event.target.checked }
                            : row,
                        ),
                      )
                    }
                  />
                  <code>{entry.path}</code>
                </label>
              </li>
            ))}
          </ul>
        )}
      </section>

      <section aria-label="Checks" className="cd-scm-verify-section">
        <h3 className="cd-agent-subtitle">Checks</h3>
        {checks.map((check, index) => (
          <div key={`${index}-${check.id}`} className="cd-scm-verify-check">
            <label className="cd-field cd-scm-verify-id">
              <span className="cd-field-label">Id</span>
              <input
                className="cd-input"
                value={check.id}
                onChange={(event) =>
                  setChecks((previous) =>
                    previous.map((row, at) =>
                      at === index ? { ...row, id: event.target.value } : row,
                    ),
                  )
                }
              />
            </label>
            <label className="cd-field">
              <span className="cd-field-label">Command (argv, no shell)</span>
              <input
                className="cd-input"
                value={check.command}
                placeholder="cargo test"
                onChange={(event) =>
                  setChecks((previous) =>
                    previous.map((row, at) =>
                      at === index ? { ...row, command: event.target.value } : row,
                    ),
                  )
                }
              />
            </label>
            <button
              type="button"
              className="cd-button"
              disabled={busy || checks.length === 1}
              onClick={() => setChecks((previous) => previous.filter((_, at) => at !== index))}
            >
              Remove
            </button>
          </div>
        ))}
        <div className="cd-agent-actions">
          <button
            type="button"
            className="cd-button"
            disabled={busy || checks.length >= 8}
            onClick={() =>
              setChecks((previous) => [
                ...previous,
                { id: `check-${previous.length + 1}`, command: "" },
              ])
            }
          >
            Add check
          </button>
          <button
            type="button"
            className="cd-button cd-button-primary"
            disabled={busy || checks.length === 0}
            onClick={() => void run()}
          >
            {busy ? "Running…" : "Run verification"}
          </button>
        </div>
      </section>

      {current === null ? null : (
        <section aria-label="Verification result" className="cd-scm-verify-section">
          <h3 className="cd-agent-subtitle">Result</h3>
          <p className="cd-scm-verify-verdict" data-testid="verification-verdict">
            {verificationHeadline(current)}
          </p>
          <ul className="cd-scm-verify-checks">
            {current.checks.map((check) => (
              <li key={check.id}>
                <span className={`cd-agent-chip cd-verify-${check.status}`}>{check.status}</span>{" "}
                <code>{check.argv.join(" ")}</code>
                {check.exit_code === undefined ? null : (
                  <span className="cd-muted"> · exit {check.exit_code}</span>
                )}
                <span className="cd-muted"> · {check.duration_ms} ms</span>
                {check.output_tail === "" ? null : (
                  <details>
                    <summary>Output tail</summary>
                    <pre>{check.output_tail}</pre>
                  </details>
                )}
              </li>
            ))}
          </ul>
          <h4 className="cd-agent-subtitle">Covered paths</h4>
          <ul className="cd-scm-verify-paths">
            {current.paths.map((path) => (
              <li key={path.path}>
                <code>{path.path}</code> <span className="cd-agent-chip">{path.state}</span>
              </li>
            ))}
          </ul>
          <ul className="cd-muted">
            {current.limitations.map((limitation) => (
              <li key={limitation}>{limitation}</li>
            ))}
          </ul>
          {current.receipt === undefined ? (
            <div className="cd-agent-actions">
              <label className="cd-field">
                <span className="cd-field-label">Attach to receipt</span>
                <select
                  className="cd-input"
                  value={receiptId}
                  onChange={(event) => setReceiptId(event.target.value)}
                >
                  <option value="">Choose a receipt…</option>
                  {(receipts?.receipts ?? []).map((receipt) => (
                    <option key={receipt.id} value={receipt.id}>
                      {receipt.id} · {receipt.verdict}
                    </option>
                  ))}
                </select>
              </label>
              <button
                type="button"
                className="cd-button"
                disabled={busy || receiptId === ""}
                onClick={() => void attach()}
              >
                Attach
              </button>
            </div>
          ) : (
            <p className="cd-muted">Linked to receipt {current.receipt}.</p>
          )}
        </section>
      )}

      {recent.length === 0 ? null : (
        <section aria-label="Recent verifications" className="cd-scm-verify-section">
          <h3 className="cd-agent-subtitle">Recent verifications</h3>
          <ul>
            {recent.map((verification) => (
              <li key={verification.id}>
                <button
                  type="button"
                  className="cd-agent-skill"
                  aria-pressed={verification.id === current?.id}
                  onClick={() => setCurrent(verification)}
                >
                  {verification.verdict} · {verification.id}
                  {verification.receipt === undefined ? null : ` · ${verification.receipt}`}
                </button>
              </li>
            ))}
          </ul>
        </section>
      )}
    </section>
  );
}
