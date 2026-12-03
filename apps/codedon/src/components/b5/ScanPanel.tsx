/**
 * The security-scan table (phase B5): credential-shaped findings from the engine's content scan.
 *
 * The contract is the point: a finding is `{path, kind, line, rule}` and **the matched text is
 * never part of the response**, so there is nothing here that could leak a secret. The notice is
 * the engine's own sentence; the counts are the engine's counts.
 */
import type { JSX } from "react";
import { useState } from "react";
import { Button } from "react-aria-components";

import type { SecurityScanResponse } from "../../lib/api/generated/SecurityScanResponse";
import { scanGroups, scanRowText, scanSentence } from "../../lib/model/b5";
import { useCommandClient, useShellDispatch } from "../useShell";
import { useRootId } from "../b3/common";
import "./b5.css";

export function ScanPanel(): JSX.Element {
  const client = useCommandClient();
  const root = useRootId();
  const dispatch = useShellDispatch();
  const [scan, setScan] = useState<SecurityScanResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function run(): Promise<void> {
    if (root === null) {
      setError("open or register a workspace first");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const response = await client.securityScan({ root });
      setScan(response);
      dispatch({
        type: "announce",
        text: `Security scan finished: ${response.total} finding(s) in ${response.scanned_files} file(s).`,
      });
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  }

  const groups = scan === null ? [] : scanGroups(scan);

  return (
    <section className="cd-b5" aria-label="Security scan">
      <div className="cd-b5-head">
        <h1 className="cd-b5-title">Security scan</h1>
        <span className="cd-b5-muted">
          credential-shaped findings: path, kind, line and rule only — the matched text is never
          returned, logged or stored
        </span>
      </div>
      <div className="cd-b5-toolbar">
        <Button isDisabled={busy || root === null} onPress={() => void run()}>
          Scan workspace
        </Button>
        {root === null ? (
          <span className="cd-b5-muted">open or register a workspace first</span>
        ) : null}
        {error === null ? null : <span className="cd-b5-error">{error}</span>}
      </div>
      <div className="cd-b5-panel">
        {scan === null ? (
          <p className="cd-b5-muted">
            Run the scan to walk the workspace. Files are read with the shared ignore matcher;
            binary, too-large and unreadable files are listed as skipped with their reason.
          </p>
        ) : (
          <section aria-label="Scan result">
            <p>{scanSentence(scan)}</p>
            <p className="cd-b5-muted">{scan.notice}</p>
            {groups.length === 0 ? (
              <p className="cd-b5-muted">No credential-shaped finding was found.</p>
            ) : (
              <table className="cd-b5-table" aria-label="Findings by rule">
                <caption className="cd-b5-group-title">Findings by rule</caption>
                <thead>
                  <tr>
                    <th scope="col">Rule</th>
                    <th scope="col">Kind</th>
                    <th scope="col">Count</th>
                    <th scope="col">Files</th>
                  </tr>
                </thead>
                <tbody>
                  {groups.map((group) => (
                    <tr key={`${group.kind}-${group.rule}`}>
                      <td>{group.rule}</td>
                      <td>{group.kind}</td>
                      <td>{group.count}</td>
                      <td>{group.files.join(", ")}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
            <h2 className="cd-b5-group-title">Findings</h2>
            <ul className="cd-b5-notes" aria-label="Findings">
              {scan.findings.map((finding, index) => (
                <li key={`${finding.path}-${String(finding.line)}-${String(index)}`}>
                  {scanRowText(finding)}
                </li>
              ))}
            </ul>
            {scan.skipped.length === 0 ? null : (
              <>
                <h2 className="cd-b5-group-title">Skipped</h2>
                <ul className="cd-b5-notes" aria-label="Skipped files">
                  {scan.skipped.map((skipped) => (
                    <li key={skipped.path}>
                      {skipped.path} — {skipped.reason}
                    </li>
                  ))}
                </ul>
              </>
            )}
          </section>
        )}
      </div>
    </section>
  );
}
