/**
 * The History surface: a bounded `git log` page drawn as a real lane graph, with one commit's
 * detail (body and changed files) and a read-only preview of a file at that commit.
 *
 * The engine computes the lanes and the parent edges (`git_history`); this component only paints
 * them. The graph is one absolutely positioned SVG behind a uniformly sized row list, so the
 * edges are the engine's edges rather than a re-derivation. Paging is explicit: "Load more" doubles
 * the page until the engine's 500-row cap.
 */
import type { JSX } from "react";
import { useCallback, useEffect, useMemo, useState } from "react";
import { Button, Dialog, Heading, Modal, ModalOverlay } from "react-aria-components";

import type { GitCommitCompareResponse } from "../../lib/api/generated/GitCommitCompareResponse";
import type { GitCommitDetailResponse } from "../../lib/api/generated/GitCommitDetailResponse";
import type { GitConflictsResponse } from "../../lib/api/generated/GitConflictsResponse";
import type { GitHistoryResponse } from "../../lib/api/generated/GitHistoryResponse";
import type { GitShowResponse } from "../../lib/api/generated/GitShowResponse";
import { failureCode, failureMessage } from "../../lib/scm/failure";
import {
  HISTORY_LIMIT_DEFAULT,
  commitBodyText,
  commitDetailTitle,
  commitFileLabel,
  historyLaneCount,
  historyRowLabel,
  historyRows,
  historySummary,
  laneColor,
  nextHistoryLimit,
  refLabel,
  relativeAge,
  revertConfirmBody,
  revertConfirmTitle,
  revertConflicted,
  revertGate,
  revertResultNote,
} from "../../lib/scm/model";
import { useCommandClient, useShellState } from "../useShell";

/** The SVG row height (matches `.cd-scm-graph-row`). */
const ROW_HEIGHT = 24;
/** The SVG lane width. */
const LANE_WIDTH = 14;
/** The graph's minimum height so an empty page still reserves a stable frame. */
const ROWS_PLACEHOLDER = 48;

/** `SCM activity`: the history graph, the selected commit's detail and a read-only file preview. */
export function ScmHistory({ root }: { root: string }): JSX.Element {
  const client = useCommandClient();
  const revision = useShellState().gitRevision;
  const [history, setHistory] = useState<GitHistoryResponse | null>(null);
  const [limit, setLimit] = useState(HISTORY_LIMIT_DEFAULT);
  const [branch, setBranch] = useState("");
  const [pathFilter, setPathFilter] = useState("");
  const [since, setSince] = useState("");
  const [until, setUntil] = useState("");
  const [compareFrom, setCompareFrom] = useState("");
  const [compareTo, setCompareTo] = useState("");
  const [comparison, setComparison] = useState<GitCommitCompareResponse | null>(null);
  const [compareError, setCompareError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [detail, setDetail] = useState<GitCommitDetailResponse | null>(null);
  const [detailError, setDetailError] = useState<string | null>(null);
  const [shownFile, setShownFile] = useState<string | null>(null);
  const [show, setShow] = useState<GitShowResponse | null>(null);
  const [showError, setShowError] = useState<string | null>(null);
  const [conflicts, setConflicts] = useState<GitConflictsResponse | null>(null);
  const [revertDialog, setRevertDialog] = useState(false);
  const [revertBusy, setRevertBusy] = useState(false);
  const [revertNote, setRevertNote] = useState<string | null>(null);
  const [revertError, setRevertError] = useState<string | null>(null);
  const [revertConflict, setRevertConflict] = useState(false);

  const load = useCallback(async (): Promise<void> => {
    try {
      setHistory(
        await client.gitHistory({
          workspace: root,
          limit,
          ...(branch.trim().length === 0 ? {} : { branch: branch.trim() }),
          ...(pathFilter.trim().length === 0 ? {} : { path: pathFilter.trim() }),
          ...(since.length === 0 ? {} : { since }),
          ...(until.length === 0 ? {} : { until }),
        }),
      );
      setError(null);
    } catch (failure) {
      setHistory(null);
      setError(failureMessage(failure));
    }
  }, [branch, client, pathFilter, root, since, until, limit]);

  useEffect(() => {
    void load();
  }, [load, revision]);

  // The revert action is gated on the in-progress operation; read it with the same refresh signal.
  useEffect(() => {
    let cancelled = false;
    const run = async (): Promise<void> => {
      try {
        const next = await client.gitConflicts({ workspace: root });
        if (!cancelled) {
          setConflicts(next);
        }
      } catch {
        if (!cancelled) {
          setConflicts(null);
        }
      }
    };
    void run();
    return () => {
      cancelled = true;
    };
  }, [client, root, revision]);

  const submitRevert = async (): Promise<void> => {
    if (selected === null) {
      return;
    }
    setRevertBusy(true);
    setRevertError(null);
    setRevertConflict(false);
    try {
      const response = await client.gitRevert({ workspace: root, commit: selected });
      setRevertNote(revertResultNote(response));
      setRevertConflict(revertConflicted(response));
      setRevertDialog(false);
      await load();
    } catch (failure) {
      setRevertError(`${failureCode(failure)}: ${failureMessage(failure)}`);
    } finally {
      setRevertBusy(false);
    }
  };

  useEffect(() => {
    if (selected === null) {
      setDetail(null);
      setDetailError(null);
      return;
    }
    let cancelled = false;
    const run = async (): Promise<void> => {
      try {
        const next = await client.gitCommitDetail({ workspace: root, sha: selected });
        if (!cancelled) {
          setDetail(next);
          setDetailError(null);
        }
      } catch (failure) {
        if (!cancelled) {
          setDetail(null);
          setDetailError(failureMessage(failure));
        }
      }
    };
    void run();
    return () => {
      cancelled = true;
    };
  }, [client, root, selected]);

  useEffect(() => {
    setShownFile(null);
    setShow(null);
    setShowError(null);
  }, [selected]);

  const rows = useMemo(() => (history === null ? [] : historyRows(history)), [history]);
  const lanes = history === null ? 1 : historyLaneCount(history);
  const graphWidth = lanes * LANE_WIDTH;
  const graphHeight = Math.max(ROWS_PLACEHOLDER, rows.length * ROW_HEIGHT);
  const revertAvailability = revertGate(conflicts, selected);

  const runCompare = async (): Promise<void> => {
    const from = compareFrom.trim();
    const to = compareTo.trim();
    if (from.length === 0 || to.length === 0) {
      setComparison(null);
      setCompareError("Enter both revisions to compare.");
      return;
    }
    try {
      setComparison(await client.gitCompare({ workspace: root, from, to }));
      setCompareError(null);
    } catch (failure) {
      setComparison(null);
      setCompareError(failureMessage(failure));
    }
  };

  const openFile = async (path: string): Promise<void> => {
    if (selected === null) {
      return;
    }
    try {
      setShownFile(path);
      setShow(await client.gitShow({ workspace: root, sha: selected, path }));
      setShowError(null);
    } catch (failure) {
      setShow(null);
      setShowError(failureMessage(failure));
    }
  };

  return (
    <div className="cd-scm-surface-body" data-testid="scm-history">
      <div className="cd-scm-filter-row" role="group" aria-label="History filters">
        <label className="cd-scm-label">
          Revision
          <input
            className="cd-input"
            value={branch}
            placeholder="HEAD"
            onChange={(event) => setBranch(event.target.value)}
          />
        </label>
        <label className="cd-scm-label">
          Path filter
          <input
            className="cd-input"
            value={pathFilter}
            placeholder="src/"
            onChange={(event) => setPathFilter(event.target.value)}
          />
        </label>
        <label className="cd-scm-label">
          Since
          <input
            className="cd-input"
            type="date"
            value={since}
            onChange={(event) => setSince(event.target.value)}
          />
        </label>
        <label className="cd-scm-label">
          Until
          <input
            className="cd-input"
            type="date"
            value={until}
            onChange={(event) => setUntil(event.target.value)}
          />
        </label>
        <Button className="cd-button" onPress={() => void load()}>
          Apply filters
        </Button>
      </div>
      <div className="cd-scm-filter-row" role="group" aria-label="Compare revisions">
        <label className="cd-scm-label">
          From
          <input
            className="cd-input"
            value={compareFrom}
            placeholder="HEAD~1 or a commit"
            onChange={(event) => setCompareFrom(event.target.value)}
          />
        </label>
        <label className="cd-scm-label">
          To
          <input
            className="cd-input"
            value={compareTo}
            placeholder="HEAD"
            onChange={(event) => setCompareTo(event.target.value)}
          />
        </label>
        <Button className="cd-button" onPress={() => void runCompare()}>
          Compare revisions
        </Button>
      </div>
      {comparison === null ? null : (
        <section
          className="cd-scm-surface-body"
          aria-label="Commit comparison"
          data-testid="scm-history-compare"
        >
          <header className="cd-scm-surface-head">
            <div>
              <h3 className="cd-scm-heading">
                {comparison.from} → {comparison.to}
              </h3>
              <p className="cd-muted">
                {comparison.files.length} file
                {comparison.files.length === 1 ? "" : "s"}
                {comparison.files_truncated ? " (list truncated)" : ""}
                {comparison.truncated ? " · patch truncated" : ""}
              </p>
            </div>
          </header>
          <ul className="cd-scm-tag-list" aria-label="Compared files">
            {comparison.files.map((file) => (
              <li key={`${file.path}:${file.status}`}>
                <span className="cd-chip">{file.status.replace(/_/g, " ")}</span> {file.path}
              </li>
            ))}
          </ul>
          {comparison.patch.length === 0 ? (
            <p className="cd-muted">No textual diff.</p>
          ) : (
            <pre className="cd-scm-show" data-testid="scm-history-compare-patch">
              {comparison.patch}
            </pre>
          )}
        </section>
      )}
      {compareError === null ? null : (
        <p className="cd-error" role="alert" data-testid="scm-history-compare-error">
          {compareError}
        </p>
      )}
      <header className="cd-scm-surface-head">
        <div>
          <h2 className="cd-scm-heading">History</h2>
          <p className="cd-muted" data-testid="scm-history-summary">
            {historySummary(history)}
          </p>
        </div>
        {history?.truncated === true ? (
          <Button
            className="cd-button"
            onPress={() => {
              setLimit((current) => nextHistoryLimit(current));
            }}
          >
            Load more
          </Button>
        ) : null}
      </header>
      {error === null ? null : (
        <p className="cd-error" role="alert" data-testid="scm-history-error">
          {error}
        </p>
      )}
      <div className="cd-scm-history-body">
        <section aria-label="Commit graph" className="cd-scm-graph">
          {rows.length === 0 ? <p className="cd-muted">No commits.</p> : null}
          <div className="cd-scm-graph-wrap">
            {rows.length === 0 ? null : (
              <svg
                className="cd-scm-graph-svg"
                width={graphWidth}
                height={graphHeight}
                viewBox={`0 0 ${graphWidth} ${graphHeight}`}
                aria-hidden="true"
              >
                {rows.map((row, index) =>
                  row.parentRows.map((parentRow) => {
                    const parentLane = rows[parentRow]?.commit.lane ?? row.commit.lane;
                    return (
                      <line
                        key={`edge-${index}-${parentRow}`}
                        x1={row.commit.lane * LANE_WIDTH + LANE_WIDTH / 2}
                        y1={index * ROW_HEIGHT + ROW_HEIGHT / 2}
                        x2={parentLane * LANE_WIDTH + LANE_WIDTH / 2}
                        y2={parentRow * ROW_HEIGHT + ROW_HEIGHT / 2}
                        stroke={laneColor(row.commit.lane)}
                        strokeWidth={1.5}
                      />
                    );
                  }),
                )}
                {rows.map((row, index) => (
                  <circle
                    key={`node-${row.commit.sha}`}
                    cx={row.commit.lane * LANE_WIDTH + LANE_WIDTH / 2}
                    cy={index * ROW_HEIGHT + ROW_HEIGHT / 2}
                    r={4}
                    fill={laneColor(row.commit.lane)}
                  />
                ))}
              </svg>
            )}
            <ol className="cd-scm-graph-list" style={{ paddingLeft: `${graphWidth + 8}px` }}>
              {rows.map((row) => (
                <li
                  key={row.commit.sha}
                  className="cd-scm-graph-row"
                  data-selected={row.commit.sha === selected}
                  style={{ height: `${ROW_HEIGHT}px`, lineHeight: `${ROW_HEIGHT}px` }}
                >
                  <button
                    type="button"
                    className="cd-scm-graph-commit"
                    aria-pressed={row.commit.sha === selected}
                    aria-label={historyRowLabel(row.commit)}
                    onClick={() => {
                      setSelected(row.commit.sha);
                    }}
                  >
                    <span className="cd-scm-graph-sha">{row.commit.short}</span>
                    {row.commit.refs.map((ref) => (
                      <span key={ref} className="cd-scm-ref-chip">
                        {refLabel(ref)}
                      </span>
                    ))}
                    <span className="cd-scm-graph-subject">{row.commit.subject}</span>
                    <span className="cd-muted">
                      {row.commit.author} · {relativeAge(row.commit.author_time)}
                    </span>
                  </button>
                </li>
              ))}
            </ol>
          </div>
        </section>
        <section aria-label="Commit detail" className="cd-scm-commit-detail">
          {selected === null ? (
            <p className="cd-muted">Select a commit to see its detail.</p>
          ) : (
            <>
              {detailError === null ? null : (
                <p className="cd-error" role="alert" data-testid="scm-commit-error">
                  {detailError}
                </p>
              )}
              {detail === null ? (
                detailError === null ? (
                  <p className="cd-muted">Reading the commit…</p>
                ) : null
              ) : (
                <>
                  <h3 className="cd-scm-heading" data-testid="scm-commit-title">
                    {commitDetailTitle(detail)}
                  </h3>
                  <p className="cd-muted" data-testid="scm-commit-meta">
                    {detail.author} &lt;{detail.author_email}&gt; ·{" "}
                    {relativeAge(detail.author_time)} · {detail.parents.length} parent
                    {detail.parents.length === 1 ? "" : "s"}
                  </p>
                  <pre className="cd-scm-commit-body">{commitBodyText(detail)}</pre>
                  <div
                    className="cd-scm-remote-actions"
                    role="group"
                    aria-label="Commit actions"
                  >
                    <div className="cd-scm-remote-action">
                      <Button
                        className="cd-button"
                        aria-describedby="cd-scm-revert-reason"
                        isDisabled={!revertAvailability.enabled || revertBusy}
                        onPress={() => {
                          setRevertNote(null);
                          setRevertError(null);
                          setRevertConflict(false);
                          setRevertDialog(true);
                        }}
                      >
                        Revert commit…
                      </Button>
                      <span id="cd-scm-revert-reason" className="cd-muted">
                        {revertAvailability.reason}
                      </span>
                    </div>
                  </div>
                  {revertNote === null ? null : (
                    <p className="cd-muted" role="status" data-testid="scm-revert-note">
                      {revertNote}
                    </p>
                  )}
                  {revertConflict ? (
                    <p className="cd-error" role="status" data-testid="scm-revert-conflict">
                      The revert stopped on a conflict. Open the Merge surface to resolve the files,
                      then continue or abort it.
                    </p>
                  ) : null}
                  {revertError === null ? null : (
                    <p className="cd-error" role="alert" data-testid="scm-revert-error">
                      {revertError}
                    </p>
                  )}
                  <h4 className="cd-scm-subheading">
                    Changed files ({detail.files.length}
                    {detail.files_truncated ? ", truncated" : ""})
                  </h4>
                  <ul className="cd-scm-commit-files" aria-label="Changed files">
                    {detail.files.map((file) => (
                      <li key={file.path}>
                        <button
                          type="button"
                          className="cd-scm-commit-file"
                          aria-label={commitFileLabel(file)}
                          onClick={() => {
                            void openFile(file.path);
                          }}
                        >
                          {commitFileLabel(file)}
                        </button>
                      </li>
                    ))}
                  </ul>
                  {showError === null ? null : (
                    <p className="cd-error" role="alert" data-testid="scm-show-error">
                      {showError}
                    </p>
                  )}
                  {shownFile === null ? (
                    <p className="cd-muted">Select a changed file for a read-only preview.</p>
                  ) : show === null ? null : (
                    <>
                      <h4 className="cd-scm-subheading">
                        {shownFile} at {detail.short} · read-only
                      </h4>
                      {show.binary ? (
                        <p className="cd-muted">Binary content is not displayed.</p>
                      ) : (
                        <pre className="cd-scm-show" data-testid="scm-show">
                          {show.text}
                        </pre>
                      )}
                      {show.truncated ? (
                        <p className="cd-muted">The preview is cut at the 512 KiB cap.</p>
                      ) : null}
                    </>
                  )}
                </>
              )}
            </>
          )}
        </section>
      </div>
      {revertDialog && detail !== null ? (
        <ModalOverlay
          className="cd-scm-modal"
          isOpen
          isDismissable
          onOpenChange={(open) => {
            if (!open) {
              setRevertDialog(false);
            }
          }}
        >
          <Modal className="cd-scm-dialog">
            <Dialog aria-label={revertConfirmTitle(detail.short)}>
              <Heading slot="title" className="cd-scm-subheading">
                {revertConfirmTitle(detail.short)}
              </Heading>
              <p>{revertConfirmBody(detail.short)}</p>
              {revertError === null ? null : (
                <p className="cd-error" role="alert" data-testid="scm-revert-dialog-error">
                  {revertError}
                </p>
              )}
              <div className="cd-scm-dialog-actions">
                <Button
                  className="cd-button"
                  isDisabled={revertBusy}
                  onPress={() => void submitRevert()}
                >
                  Revert commit
                </Button>
                <Button className="cd-button" onPress={() => setRevertDialog(false)}>
                  Cancel
                </Button>
              </div>
            </Dialog>
          </Modal>
        </ModalOverlay>
      ) : null}
    </div>
  );
}
