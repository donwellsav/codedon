/**
 * Settings → Network: engine-mediated offline mode and its append-only ledger.
 *
 * The switch is a policy for the engine's own network verbs. The limitation sentence is always
 * visible: adapter/CLI child sockets are not intercepted.
 */
import { useCallback, useEffect, useState } from "react";
import type { JSX } from "react";
import { Switch } from "react-aria-components";

import type { EgressEntryView, EgressStatusResponse } from "../../lib/agent/wire";
import { useCommandClient } from "../useShell";

/** The Network settings section. */
export function EgressSection(): JSX.Element {
  const client = useCommandClient();
  const [status, setStatus] = useState<EgressStatusResponse | null>(null);
  const [entries, setEntries] = useState<EgressEntryView[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async (): Promise<void> => {
    try {
      const [next, ledger] = await Promise.all([client.egressStatus(), client.egressLedger(100)]);
      setStatus(next);
      setEntries(ledger.entries);
      setError(null);
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    }
  }, [client]);

  useEffect(() => {
    void load();
  }, [load]);

  const toggle = async (offline: boolean): Promise<void> => {
    setBusy(true);
    try {
      setStatus(await client.egressSetMode({ offline }));
      await load();
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section aria-label="Network egress" className="cd-settings-egress">
      <h2 className="cd-settings-section-title">Network</h2>
      <p className="cd-muted">
        Offline mode refuses engine-mediated network verbs before they start and records every
        decision. It is not an OS firewall.
      </p>
      {error === null ? null : (
        <p className="cd-error" role="alert">
          {error}
        </p>
      )}
      {status === null ? (
        <p className="cd-muted">Loading egress status…</p>
      ) : (
        <>
          <div className="cd-settings-egress-mode">
            <Switch isSelected={status.mode === "offline"} isDisabled={busy} onChange={toggle}>
              Offline mode
            </Switch>
            <span className="cd-agent-chip" data-testid="egress-mode">
              {status.mode}
            </span>
            <button type="button" className="cd-button" disabled={busy} onClick={() => void load()}>
              Refresh ledger
            </button>
          </div>
          <ul className="cd-settings-egress-limits">
            {status.limitations.map((limitation) => (
              <li key={limitation}>{limitation}</li>
            ))}
          </ul>
        </>
      )}
      <h3 className="cd-agent-subtitle">Ledger</h3>
      {entries.length === 0 ? (
        <p className="cd-muted">No egress decisions recorded yet.</p>
      ) : (
        <table className="cd-settings-egress-table" aria-label="Egress ledger">
          <thead>
            <tr>
              <th scope="col">Seq</th>
              <th scope="col">At</th>
              <th scope="col">Operation</th>
              <th scope="col">Target</th>
              <th scope="col">Decision</th>
              <th scope="col">Mode</th>
            </tr>
          </thead>
          <tbody>
            {entries.map((entry) => (
              <tr key={entry.seq}>
                <td>{entry.seq}</td>
                <td>{entry.at}</td>
                <td>{entry.operation}</td>
                <td>{entry.target ?? "—"}</td>
                <td>{entry.decision}</td>
                <td>{entry.mode}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </section>
  );
}
