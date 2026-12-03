/**
 * Settings → Debug adapters (`docs/gaps-adapter-install.md`).
 *
 * The tree's rule is **detected, never bundled**; this panel is the opt-in exception where the
 * shell may *fetch* an adapter on request. Every row therefore shows, before its button:
 *
 *  - the pinned version, licence and licence note;
 *  - the consent line naming the artifact, its exact size, its pinned SHA-256 and the URL;
 *  - the installed version / path / digest once installed (the same digest the installer verified);
 *  - a typed state word (never colour) and, for a `detect_only` row (`lldb-dap`), the exact manual
 *    instruction instead of a download.
 *
 * Install is a **job**: the command returns a queued job, this component polls `dap_adapter_job`,
 * renders a `<progress>` plus the bounded log, and reloads the list when it settles. An install
 * error is rendered as an actionable sentence (the shell's stable code decides).
 */
import type { JSX } from "react";
import { useCallback, useEffect, useMemo, useState } from "react";
import { Button } from "react-aria-components";

import type { DapAdapterListView } from "../../lib/api/generated/DapAdapterListView";
import type { DapAdapterRowView } from "../../lib/api/generated/DapAdapterRowView";
import type { DapInstallJobView } from "../../lib/api/generated/DapInstallJobView";
import { toCommandFailure } from "../../lib/api/transport";
import {
  actionableError,
  adapterActionLabel,
  adapterState,
  adapterStateLabel,
  consentLine,
  installedLine,
  jobBusy,
  jobLogLines,
  jobProgressLabel,
  licenceNote,
  pinnedLine,
} from "../../lib/model/dapAdapters";
import { useCommandClient } from "../useShell";

/** The whole panel. */
export function DapAdaptersSection(): JSX.Element {
  const client = useCommandClient();
  const [list, setList] = useState<DapAdapterListView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [consent, setConsent] = useState<string | null>(null);
  const [job, setJob] = useState<DapInstallJobView | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async (): Promise<void> => {
    try {
      setList(await client.dapAdapterList());
    } catch (failure) {
      setError(commandMessage(failure));
    }
  }, [client]);

  useEffect(() => {
    void load();
  }, [load]);

  // Poll the running job. Keyed on the job id: a progress/message change must not restart the loop.
  const jobId = job?.id;
  useEffect(() => {
    if (jobId === undefined || job === null || !jobBusy(job.phase)) {
      return;
    }
    let cancelled = false;
    const loop = async (): Promise<void> => {
      while (!cancelled) {
        await sleep(350);
        if (cancelled) {
          return;
        }
        try {
          const next = await client.dapAdapterJob(jobId);
          if (cancelled) {
            return;
          }
          setJob(next);
          if (!jobBusy(next.phase)) {
            await load();
            return;
          }
        } catch (failure) {
          if (!cancelled) {
            setError(commandMessage(failure));
          }
          return;
        }
      }
    };
    void loop();
    return () => {
      cancelled = true;
    };
    // `job` is read only for the initial phase; the loop owns the rest.
  }, [jobId, client, load]);

  const install = useCallback(
    async (row: DapAdapterRowView): Promise<void> => {
      if (consent !== row.id) {
        setError(
          "Tick the consent line above the button first: it names the artifact, its size, its SHA-256 and its licence.",
        );
        return;
      }
      setError(null);
      setNotice(null);
      setBusy(true);
      try {
        const started = await client.dapAdapterInstall({ adapter: row.id, consent: true });
        setJob(started);
        setConsent(null);
        if (!jobBusy(started.phase)) {
          await load();
          setNotice(started.message);
        }
      } catch (failure) {
        const commandFailure = toCommandFailure(failure);
        setError(actionableError(commandFailure.code, commandFailure.message));
      } finally {
        setBusy(false);
      }
    },
    [client, consent, load],
  );

  const remove = useCallback(
    async (row: DapAdapterRowView): Promise<void> => {
      setError(null);
      setNotice(null);
      setBusy(true);
      try {
        const response = await client.dapAdapterRemove({ adapter: row.id });
        setList(response.list);
        setNotice(
          response.removed
            ? `Removed the installed ${row.label} from the codedon data directory.`
            : `${row.label} was not installed; nothing to remove.`,
        );
      } catch (failure) {
        const commandFailure = toCommandFailure(failure);
        setError(actionableError(commandFailure.code, commandFailure.message));
      } finally {
        setBusy(false);
      }
    },
    [client],
  );

  const rows = useMemo(() => list?.adapters ?? [], [list]);

  return (
    <section className="cd-settings-section" aria-label="Debug adapters">
      <h3>Debug adapters</h3>
      <p>
        The debugger uses adapters that are <strong>detected, never bundled</strong>. Installing one
        is an explicit, per-adapter download: codedon verifies the artifact against the committed
        SHA-256 pin <em>before</em> extracting it into its own data directory. There is no
        administrator step and no system-wide install.
      </p>
      {list === null ? (
        <p className="cd-muted">Reading the pinned adapter manifest…</p>
      ) : (
        <>
          <p className="cd-muted" data-testid="dap-adapters-data-dir">
            Installed under <code>{list.dataDir}</code>. Manifest schema {list.schema}, pinned{" "}
            {list.generated}.
          </p>
          {list.canInstall ? null : (
            <p role="note" className="cd-dap-adapters-blocked">
              {list.reason ?? "Adapters cannot be installed on this host."}
            </p>
          )}
          <ul className="cd-dap-adapters" aria-label="Debug adapters">
            {rows.map((row) => (
              <AdapterRow
                key={row.id}
                row={row}
                consent={consent === row.id}
                onConsent={(checked) => setConsent(checked ? row.id : null)}
                onInstall={() => void install(row)}
                onRemove={() => void remove(row)}
                busy={busy}
                job={job !== null && job.adapter === row.id ? job : null}
              />
            ))}
          </ul>
        </>
      )}
      {notice ? (
        <p className="cd-dap-adapters-notice" role="status">
          {notice}
        </p>
      ) : null}
      {error ? (
        <p className="cd-dap-adapters-error" role="alert">
          {error}
        </p>
      ) : null}
    </section>
  );
}

/** One adapter row. */
function AdapterRow({
  row,
  consent,
  onConsent,
  onInstall,
  onRemove,
  busy,
  job,
}: {
  row: DapAdapterRowView;
  consent: boolean;
  onConsent: (checked: boolean) => void;
  onInstall: () => void;
  onRemove: () => void;
  busy: boolean;
  job: DapInstallJobView | null;
}): JSX.Element {
  const state = adapterState(row);
  const line = consentLine(row);
  const installed = row.installed ?? null;
  const action = adapterActionLabel(row);
  const canInstall = row.installable && state !== "detect_only" && state !== "installing";
  return (
    <li className="cd-dap-adapter" aria-label={`${row.label} adapter`}>
      <div className="cd-dap-adapter-head">
        <strong>{row.label}</strong> <span className="cd-muted">{pinnedLine(row)}</span>{" "}
        <span className="cd-dap-adapter-state">{adapterStateLabel(row)}</span>
      </div>
      <p className="cd-muted">{licenceNote(row)}</p>
      <p className="cd-muted">
        Source: <code>{row.source}</code>
      </p>
      {installed !== null ? (
        <p className="cd-dap-adapter-installed" data-testid={`dap-installed-${row.id}`}>
          Installed {installedLine(installed)}
        </p>
      ) : null}
      {row.kind === "detect_only" ? (
        <p className="cd-dap-adapter-detect-only" role="note">
          Detection only ({row.blockedReason ?? "no_standalone_artifact"}): {row.manual}
        </p>
      ) : line === null ? (
        <p role="note" className="cd-dap-adapters-blocked">
          {row.blockedReason ?? "This adapter cannot be installed on this host."} {row.manual}
        </p>
      ) : (
        <>
          <p className="cd-dap-adapter-consent" data-testid={`dap-consent-${row.id}`}>
            {line}
          </p>
          <label className="cd-dap-adapter-consent-toggle">
            <input
              type="checkbox"
              checked={consent}
              onChange={(event) => onConsent(event.target.checked)}
            />{" "}
            I understand this downloads <code>{row.artifact?.file ?? row.label}</code> and extracts
            it into codedon&apos;s data directory.
          </label>
        </>
      )}
      <div className="cd-dap-adapter-actions">
        {row.kind !== "detect_only" ? (
          <Button
            className="cd-button"
            isDisabled={!canInstall || busy}
            onPress={onInstall}
            aria-label={`${action} ${row.label}`}
          >
            {action}
          </Button>
        ) : null}
        {installed !== null ? (
          <Button
            className="cd-button"
            isDisabled={busy || state === "installing"}
            onPress={onRemove}
            aria-label={`Uninstall ${row.label}`}
          >
            Uninstall
          </Button>
        ) : null}
        {row.kind !== "detect_only" ? (
          <details className="cd-dap-adapter-manual">
            <summary>Install {row.label} manually instead</summary>
            <p className="cd-muted">{row.manual}</p>
          </details>
        ) : null}
      </div>
      {job !== null ? <JobProgress job={job} /> : null}
    </li>
  );
}

/** The install job's progress and bounded log. */
function JobProgress({ job }: { job: DapInstallJobView }): JSX.Element {
  return (
    <div className="cd-dap-adapter-job" data-testid={`dap-job-${job.adapter}`}>
      <p role="status" aria-live="polite">
        {jobProgressLabel(job)}
      </p>
      <progress aria-label={jobProgressLabel(job)} max={100} value={job.progress} />
      {job.log.length > 0 ? (
        <ol className="cd-dap-adapter-log" aria-label={`Install log for ${job.adapter}`}>
          {jobLogLines(job).map((line, index) => (
            <li key={index}>
              <code>{line}</code>
            </li>
          ))}
        </ol>
      ) : null}
      {job.error !== null ? (
        <p role="alert" className="cd-dap-adapters-error">
          {actionableError(job.error.code, job.error.message)}
        </p>
      ) : null}
    </div>
  );
}

function sleep(milliseconds: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, milliseconds));
}

function commandMessage(failure: unknown): string {
  return failure instanceof Error ? failure.message : String(failure);
}
