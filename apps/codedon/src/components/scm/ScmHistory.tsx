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
import { Button } from "react-aria-components";

import type { GitCommitDetailResponse } from "../../lib/api/generated/GitCommitDetailResponse";
import type { GitHistoryResponse } from "../../lib/api/generated/GitHistoryResponse";
import type { GitShowResponse } from "../../lib/api/generated/GitShowResponse";
import { failureMessage } from "../../lib/scm/failure";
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
  const [error, setError] = useState<string | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [detail, setDetail] = useState<GitCommitDetailResponse | null>(null);
  const [detailError, setDetailError] = useState<string | null>(null);
  const [shownFile, setShownFile] = useState<string | null>(null);
  const [show, setShow] = useState<GitShowResponse | null>(null);
  const [showError, setShowError] = useState<string | null>(null);

  const load = useCallback(async (): Promise<void> => {
    try {
      setHistory(await client.gitHistory({ workspace: root, limit }));
      setError(null);
    } catch (failure) {
      setHistory(null);
      setError(failureMessage(failure));
    }
  }, [client, root, limit]);

  useEffect(() => {
    void load();
  }, [load, revision]);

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
    </div>
  );
}
