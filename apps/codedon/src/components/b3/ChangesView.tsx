/**
 * The Changes panel (phase B3): staged workspaces, the diff, per-file apply decisions, discard,
 * refresh and the measured probe table.
 *
 * The tier/backend/limitations a stage shows are the engine's measured probe values (never
 * configuration). Apply is all-or-nothing on the engine side: the panel only chooses the path set
 * and shows what the engine reports it wrote/skipped/deleted. Discard never touches the root.
 */
import type { JSX } from "react";
import { useCallback, useEffect, useMemo, useState } from "react";

import type { FileDiff } from "../../lib/api/generated/FileDiff";
import type { StageProbeResponse } from "../../lib/api/generated/StageProbeResponse";
import type { StageView } from "../../lib/api/generated/StageView";
import {
  applySelection,
  diffRows,
  diffTotals,
  probeRowLabel,
  probeSummary,
  probeVerdict,
  stageStatus,
  stageSummary,
  tierBadge,
} from "../../lib/model/changes";
import { useCommandClient } from "../useShell";
import { Badge, usePolled, useRootId } from "./common";

export function ChangesView(): JSX.Element {
  const client = useCommandClient();
  const root = useRootId();
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [diff, setDiff] = useState<FileDiff[]>([]);
  const [accepted, setAccepted] = useState<ReadonlySet<string>>(new Set());
  const [skipped, setSkipped] = useState<ReadonlySet<string>>(new Set());
  const [probe, setProbe] = useState<StageProbeResponse | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const stages = usePolled(() => client.stagesList(), 5000, []);
  const rows = stages.data?.stages ?? [];
  const selected = rows.find((row) => row.id === selectedId) ?? null;
  const diffList = useMemo(() => diffRows(diff), [diff]);
  const totals = useMemo(() => diffTotals(diffList), [diffList]);

  const loadDiff = useCallback(
    async (id: string) => {
      try {
        const response = await client.stageDiff(id);
        setDiff(response.files);
        setAccepted(new Set(diffRows(response.files).map((row) => row.path)));
        setSkipped(new Set());
      } catch (failure) {
        setActionError(failure instanceof Error ? failure.message : String(failure));
      }
    },
    [client],
  );

  useEffect(() => {
    if (selectedId !== null) {
      void loadDiff(selectedId);
    } else {
      setDiff([]);
      setAccepted(new Set());
      setSkipped(new Set());
    }
  }, [selectedId, loadDiff]);

  useEffect(() => {
    if (selectedId === null && rows.length > 0) {
      setSelectedId(rows[0]?.id ?? null);
    }
  }, [rows, selectedId]);

  const create = useCallback(async () => {
    if (root === null) {
      setActionError("No workspace is open; a stage needs a registered root.");
      return;
    }
    setBusy(true);
    setActionError(null);
    try {
      const stage = await client.stageCreate({ root, keep: true });
      setSelectedId(stage.id);
      setNote(`Stage ${stage.id} created (${stage.kind}).`);
      stages.reload();
    } catch (failure) {
      setActionError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  }, [client, root, stages]);

  const apply = useCallback(async () => {
    if (selected === null) {
      return;
    }
    setBusy(true);
    setActionError(null);
    try {
      const selection = applySelection(diffList, accepted, skipped);
      const response = await client.stageApply(selected.id, selection);
      setNote(
        `Applied ${response.applied.length}, unchanged ${response.unchanged.length}, deleted ${response.deleted.length}. Root unchanged: ${response.root_unchanged ? "yes" : "no"}.`,
      );
      await loadDiff(selected.id);
      stages.reload();
    } catch (failure) {
      setActionError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  }, [client, selected, diffList, accepted, skipped, stages, loadDiff]);

  const discard = useCallback(async () => {
    if (selected === null) {
      return;
    }
    setBusy(true);
    setActionError(null);
    try {
      const response = await client.stageDiscard(selected.id);
      setNote(`Discarded ${response.stage}. The root was not touched.`);
      setSelectedId(null);
      stages.reload();
    } catch (failure) {
      setActionError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  }, [client, selected, stages]);

  const refresh = useCallback(async () => {
    if (selected === null) {
      return;
    }
    setBusy(true);
    setActionError(null);
    try {
      const response = await client.stageRefresh(selected.id);
      setNote(
        response.supported
          ? `Refreshed; ${response.conflicts.length} conflict(s).`
          : (response.reason ?? "Refresh is not supported for this stage."),
      );
      await loadDiff(selected.id);
    } catch (failure) {
      setActionError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  }, [client, selected, loadDiff]);

  const measure = useCallback(async () => {
    if (selected === null) {
      return;
    }
    setBusy(true);
    setActionError(null);
    try {
      setProbe(await client.stageProbe(selected.id));
    } catch (failure) {
      setActionError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  }, [client, selected]);

  const toggle = (
    path: string,
    set: ReadonlySet<string>,
    apply_: (next: ReadonlySet<string>) => void,
  ): void => {
    const next = new Set(set);
    if (next.has(path)) {
      next.delete(path);
    } else {
      next.add(path);
    }
    apply_(next);
  };

  const badge = selected === null ? null : tierBadge(selected);
  const status = selected === null ? null : stageStatus(selected.status);

  return (
    <div className="cd-b3" role="region" aria-label="Changes">
      <header className="cd-b3-head">
        <h1 className="cd-b3-title">Changes</h1>
        <span className="cd-b3-row-sub">
          The root is untouched until Apply; the tier is measured, never configured.
        </span>
      </header>

      <div className="cd-b3-toolbar" role="group" aria-label="Stage controls">
        <button type="button" onClick={() => void create()} disabled={busy || root === null}>
          New stage
        </button>
        <button type="button" onClick={() => void apply()} disabled={busy || selected === null}>
          Apply selected
        </button>
        <button type="button" onClick={() => void refresh()} disabled={busy || selected === null}>
          Refresh
        </button>
        <button type="button" onClick={() => void discard()} disabled={busy || selected === null}>
          Discard
        </button>
        <button type="button" onClick={() => void measure()} disabled={busy || selected === null}>
          Probe
        </button>
        <button type="button" onClick={stages.reload} disabled={stages.loading}>
          Refresh list
        </button>
      </div>

      {actionError !== null ? (
        <p className="cd-b3-error" role="alert">
          {actionError}
        </p>
      ) : null}
      {note !== null ? <p className="cd-b3-row-sub">{note}</p> : null}

      <div className="cd-b3-panes cd-b3-wide-left">
        <section className="cd-b3-pane" aria-label="Staged workspaces">
          <h2>Stages</h2>
          {rows.length === 0 ? (
            <p className="cd-b3-empty">
              No staged workspace. Create one to edit without touching the root.
            </p>
          ) : (
            <ul className="cd-b3-list" aria-label="Stages">
              {rows.map((stage: StageView) => {
                const stageBadge = stageStatus(stage.status);
                return (
                  <li key={stage.id}>
                    <button
                      type="button"
                      className="cd-b3-row"
                      aria-current={stage.id === selectedId}
                      onClick={() => setSelectedId(stage.id)}
                    >
                      <span className="cd-b3-row-main">
                        <Badge tone={stageBadge.tone} label={stageBadge.label} />{" "}
                        {stage.label ?? stage.id}{" "}
                        <span className="cd-b3-row-sub">({stage.kind})</span>
                      </span>
                      <span className="cd-b3-row-sub">{stageSummary(stage)}</span>
                    </button>
                  </li>
                );
              })}
            </ul>
          )}

          {badge !== null && status !== null && selected !== null ? (
            <>
              <h2 style={{ marginTop: 10 }}>This stage</h2>
              <dl className="cd-b3-facts">
                <dt>Status</dt>
                <dd>
                  <Badge tone={status.tone} label={status.label} />
                </dd>
                <dt>Tier</dt>
                <dd>
                  {badge.tier} · {badge.backend}
                </dd>
                <dt>Changed</dt>
                <dd>
                  {totals.files} file(s) · +{totals.added} / −{totals.removed} line(s)
                </dd>
                {selected.applied_at !== undefined ? (
                  <>
                    <dt>Applied</dt>
                    <dd>{selected.applied_at}</dd>
                  </>
                ) : null}
              </dl>
              <h2>What the backend cannot do</h2>
              <ul className="cd-b3-list" aria-label="Stage limitations">
                {badge.caveats.map((caveat) => (
                  <li key={caveat} className="cd-b3-row-sub">
                    {caveat}
                  </li>
                ))}
              </ul>
            </>
          ) : null}
        </section>

        <section className="cd-b3-pane" aria-label="Diff">
          <h2>Changed files</h2>
          {selected === null ? (
            <p className="cd-b3-empty">Select a stage to see its diff.</p>
          ) : diffList.length === 0 ? (
            <p className="cd-b3-empty">
              No changed path. Edit a file in the stage tree (the engine writes the diff) and
              refresh.
            </p>
          ) : (
            <ul className="cd-b3-list" aria-label="Changed files">
              {diffList.map((row) => (
                <li key={row.path} className="cd-b3-row">
                  <label className="cd-b3-row-main">
                    <input
                      type="checkbox"
                      checked={accepted.has(row.path) && !skipped.has(row.path)}
                      onChange={() => {
                        if (skipped.has(row.path)) {
                          toggle(row.path, skipped, setSkipped);
                        } else {
                          toggle(row.path, accepted, setAccepted);
                        }
                      }}
                      aria-label={`Apply ${row.path}`}
                    />{" "}
                    {row.path}{" "}
                    <span className="cd-b3-row-sub">
                      {row.change} · +{row.added} / −{row.removed} · {row.hunks} hunk(s)
                    </span>
                  </label>
                  <button
                    type="button"
                    aria-pressed={skipped.has(row.path)}
                    onClick={() => toggle(row.path, skipped, setSkipped)}
                  >
                    Skip
                  </button>
                </li>
              ))}
            </ul>
          )}

          <h2>Probe</h2>
          {probe === null ? (
            <p className="cd-b3-empty">
              Run Probe to measure the six rows again. The tier badge above is the engine&apos;s
              measured value.
            </p>
          ) : (
            <>
              <p className="cd-b3-row-sub">{probeSummary(probe.rows, probe.tier)}</p>
              <table className="cd-b3-table" aria-label="Probe rows">
                <thead>
                  <tr>
                    <th scope="col">Row</th>
                    <th scope="col">Expected</th>
                    <th scope="col">Observed</th>
                    <th scope="col">Verdict</th>
                    <th scope="col">Detail</th>
                  </tr>
                </thead>
                <tbody>
                  {probe.rows.map((row) => (
                    <tr key={row.id}>
                      <td>{probeRowLabel(row)}</td>
                      <td>{row.expected}</td>
                      <td>{row.observed}</td>
                      <td>{probeVerdict(row)}</td>
                      <td>{row.detail}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </>
          )}
        </section>
      </div>
    </div>
  );
}
