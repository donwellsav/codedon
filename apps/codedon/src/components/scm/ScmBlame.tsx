/**
 * The Blame surface: `git blame --porcelain` painted as a line strip for the file that is open in
 * the editor, with the commit that last touched each line.
 *
 * Hovering a row shows the commit (the button's `title`); pressing it opens a modal dialog with
 * the structured commit facts. The strip never edits the file and never invents an author: every
 * value is the engine's `git_blame` row. Date shades are presentation only (the weight ramp).
 */
import type { JSX } from "react";
import { useCallback, useEffect, useState } from "react";
import { Button, Dialog, Heading, Modal, ModalOverlay } from "react-aria-components";

import type { GitBlameResponse } from "../../lib/api/generated/GitBlameResponse";
import type { GitCommitDetailResponse } from "../../lib/api/generated/GitCommitDetailResponse";
import { failureMessage } from "../../lib/scm/failure";
import {
  activeFilePath,
  blameRowLabel,
  blameRows,
  blameSummary,
  commitBodyText,
  commitFileLabel,
  laneColor,
  relativeAge,
  type BlameRow,
} from "../../lib/scm/model";
import { useCommandClient, useShellController, useShellState } from "../useShell";

/** The editor's open file, its blame strip, and the commit dialog a row opens. */
export function ScmBlame({ root }: { root: string }): JSX.Element {
  const client = useCommandClient();
  const controller = useShellController();
  const shell = useShellState();
  const path = activeFilePath(shell.tabs.activeId);
  const [blame, setBlame] = useState<GitBlameResponse | null>(null);
  const [rev, setRev] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [picked, setPicked] = useState<BlameRow | null>(null);
  const [detail, setDetail] = useState<GitCommitDetailResponse | null>(null);
  const [detailError, setDetailError] = useState<string | null>(null);

  const load = useCallback(async (): Promise<void> => {
    if (path === null) {
      setBlame(null);
      return;
    }
    try {
      setBlame(
        await client.gitBlame({
          workspace: root,
          path,
          ...(rev.trim().length === 0 ? {} : { rev: rev.trim() }),
        }),
      );
      setError(null);
    } catch (failure) {
      setBlame(null);
      setError(failureMessage(failure));
    }
  }, [client, path, rev, root]);

  useEffect(() => {
    void load();
  }, [load, shell.gitRevision]);

  useEffect(() => {
    if (picked === null) {
      setDetail(null);
      setDetailError(null);
      return;
    }
    let cancelled = false;
    const run = async (): Promise<void> => {
      try {
        const next = await client.gitCommitDetail({ workspace: root, sha: picked.commit });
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
  }, [client, picked, root]);

  const rows = blame === null ? [] : blameRows(blame);

  return (
    <div className="cd-scm-surface-body" data-testid="scm-blame">
      <header className="cd-scm-surface-head">
        <div>
          <h2 className="cd-scm-heading">Blame</h2>
          <p className="cd-muted" data-testid="scm-blame-summary">
            {path === null ? "No file is open in the editor." : `${path} · ${blameSummary(blame)}`}
          </p>
        </div>
        <div className="cd-scm-filter-row" role="group" aria-label="Blame revision">
          <label className="cd-scm-label">
            Revision
            <input
              className="cd-input"
              value={rev}
              placeholder="HEAD"
              onChange={(event) => setRev(event.target.value)}
            />
          </label>
          <Button className="cd-button" onPress={() => void load()} isDisabled={path === null}>
            Blame revision
          </Button>
        </div>
      </header>
      {path === null ? (
        <p className="cd-muted">
          Open a file in the editor to see the commit that last touched each of its lines.
        </p>
      ) : null}
      {error === null ? null : (
        <p className="cd-error" role="alert" data-testid="scm-blame-error">
          {error}
        </p>
      )}
      {path !== null && blame?.binary === true ? (
        <p className="cd-muted">This file is binary; blame has no text lines to show.</p>
      ) : null}
      {rows.length === 0 ? null : (
        <ol className="cd-scm-blame" aria-label={`Blame of ${path ?? "the open file"}`}>
          {rows.map((row) => (
            <li key={`${row.line}:${row.commit}`} className="cd-scm-blame-row">
              <span className="cd-scm-blame-line" aria-hidden="true">
                {row.line}
              </span>
              <span
                className="cd-scm-blame-shade"
                aria-hidden="true"
                style={{
                  background: laneColor(Math.round(row.weight * 7)),
                  opacity: 0.35 + row.weight * 0.5,
                }}
              />
              <button
                type="button"
                className="cd-scm-blame-commit"
                title={blameRowLabel(row)}
                aria-label={blameRowLabel(row)}
                onClick={() => {
                  setPicked(row);
                }}
              >
                <span className="cd-scm-graph-sha">{row.short}</span>
                <span className="cd-scm-blame-author">{row.author}</span>
                <span className="cd-muted">{row.age}</span>
                <span className="cd-scm-blame-summary">{row.summary}</span>
              </button>
              <button
                type="button"
                className="cd-button cd-scm-blame-open"
                aria-label={`Open ${path} at line ${row.line}`}
                onClick={() => controller.openFileAt(root, path ?? "", row.line, 0)}
                tabIndex={-1}
              >
                Go
              </button>
            </li>
          ))}
        </ol>
      )}

      {picked === null ? null : (
        <ModalOverlay
          className="cd-scm-modal"
          isOpen
          isDismissable
          onOpenChange={(open) => {
            if (!open) {
              setPicked(null);
            }
          }}
        >
          <Modal className="cd-scm-dialog">
            <Dialog aria-labelledby="cd-scm-blame-title">
              <Heading slot="title" id="cd-scm-blame-title" className="cd-agent-title">
                {picked.short} · {picked.summary}
              </Heading>
              <dl className="cd-scm-info" data-testid="scm-blame-commit">
                <div className="cd-scm-info-row">
                  <dt>Commit</dt>
                  <dd>{picked.commit}</dd>
                </div>
                <div className="cd-scm-info-row">
                  <dt>Author</dt>
                  <dd>{picked.author}</dd>
                </div>
                <div className="cd-scm-info-row">
                  <dt>When</dt>
                  <dd>{picked.age}</dd>
                </div>
                <div className="cd-scm-info-row">
                  <dt>Line</dt>
                  <dd>{picked.line}</dd>
                </div>
                <div className="cd-scm-info-row">
                  <dt>Boundary</dt>
                  <dd>{picked.boundary ? "yes (history cut here)" : "no"}</dd>
                </div>
              </dl>
              {detailError === null ? null : (
                <p className="cd-error" role="alert" data-testid="scm-blame-detail-error">
                  {detailError}
                </p>
              )}
              {detail === null ? null : (
                <>
                  <p className="cd-muted">
                    {detail.author} &lt;{detail.author_email}&gt; ·{" "}
                    {relativeAge(detail.author_time)} · {detail.parents.length} parent
                    {detail.parents.length === 1 ? "" : "s"}
                  </p>
                  <pre className="cd-scm-commit-body">{commitBodyText(detail)}</pre>
                  <h4 className="cd-scm-subheading">Changed files ({detail.files.length})</h4>
                  <ul className="cd-scm-commit-files" aria-label="Changed files">
                    {detail.files.map((file) => (
                      <li key={file.path}>{commitFileLabel(file)}</li>
                    ))}
                  </ul>
                </>
              )}
              <div className="cd-scm-dialog-actions">
                <Button className="cd-button" onPress={() => setPicked(null)}>
                  Close
                </Button>
              </div>
            </Dialog>
          </Modal>
        </ModalOverlay>
      )}
    </div>
  );
}
