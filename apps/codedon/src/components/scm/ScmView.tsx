/**
 * The SCM panel (phase B8.1): the source-control rail, the diff viewer and the per-hunk review
 * surface.
 *
 * A two-pane main-area destination: the rail (branch, commit box, staged/changes/untracked lists,
 * branches and the last 20 commits) and the diff pane (unified rows or a CodeMirror merge view,
 * the hunk list with Stage/Unstage/Discard, and the labelled agent attribution). Every state is the
 * engine's: the panel never fabricates a clean tree, never applies a decision locally, and refetches
 * after every decision (a hunk id is content-derived, so the listing is the truth).
 *
 * Accessibility: the rail is a labelled region, the groups are labelled lists, the hunk list is one
 * focus target with the `S`/`U`/`D` matrix, and the discard confirmation is a modal `Dialog` with a
 * focus trap (React Aria). The keys never fire while typing in the commit box.
 */
import type { JSX } from "react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { EditorState } from "@codemirror/state";
import { EditorView, lineNumbers } from "@codemirror/view";
import { MergeView } from "@codemirror/merge";
import {
  Button,
  Checkbox,
  Dialog,
  Heading,
  Input,
  Label,
  Modal,
  ModalOverlay,
  TextArea,
  TextField,
} from "react-aria-components";

import type { GitBranchesResponse } from "../../lib/api/generated/GitBranchesResponse";
import type { GitDiffResponse } from "../../lib/api/generated/GitDiffResponse";
import type { GitHunkDecisionView } from "../../lib/api/generated/GitHunkDecisionView";
import type { GitHunkFileView } from "../../lib/api/generated/GitHunkFileView";
import type { GitHunkView } from "../../lib/api/generated/GitHunkView";
import type { GitHunksResponse } from "../../lib/api/generated/GitHunksResponse";
import type { GitLogResponse } from "../../lib/api/generated/GitLogResponse";
import type { GitStatusResponse } from "../../lib/api/generated/GitStatusResponse";
import {
  attributionLabel,
  attributionSummary,
  branchLabel,
  branchNameError,
  branchRowLabel,
  changesSummary,
  commitGate,
  commitRowLabel,
  commitSummary,
  decisionFailurePlan,
  decisionFor,
  decisionNote,
  DISCARD_CONFIRMATION,
  fileStats,
  groupStatus,
  HUNK_KEYS,
  hunkDiffRows,
  hunkRows,
  statusGlyph,
  truncationNotes,
  type DecisionFailurePlan,
  type HunkRowView,
  type ScmFileRow,
} from "../../lib/scm/model";
import { useCommandClient, useShellState } from "../useShell";
import { useRootId } from "../b3/common";
import "./scm.css";

/** One pending discard decision awaiting confirmation. */
interface PendingDiscard {
  row: HunkRowView;
  hunk: GitHunkView;
}

function isTypingTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) {
    return false;
  }
  return /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName) || target.isContentEditable;
}

export function ScmView(): JSX.Element {
  const client = useCommandClient();
  const root = useRootId();
  const shell = useShellState();
  const revision = shell.gitRevision;

  const [status, setStatus] = useState<GitStatusResponse | null>(null);
  const [listing, setListing] = useState<GitHunksResponse | null>(null);
  const [branches, setBranches] = useState<GitBranchesResponse | null>(null);
  const [log, setLog] = useState<GitLogResponse | null>(null);
  const [selectedKey, setSelectedKey] = useState<string | null>(null);
  const [diff, setDiff] = useState<GitDiffResponse | null>(null);
  const [mode, setMode] = useState<"unified" | "split">("unified");
  const [review, setReview] = useState(false);
  const [message, setMessage] = useState("");
  const [amend, setAmend] = useState(false);
  const [newBranch, setNewBranch] = useState("");
  const [discard, setDiscard] = useState<PendingDiscard | null>(null);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [cursor, setCursor] = useState(0);
  const diffHost = useRef<HTMLDivElement | null>(null);
  const mergeHost = useRef<HTMLDivElement | null>(null);

  const load = useCallback(async (): Promise<void> => {
    if (root === null) {
      setStatus(null);
      setListing(null);
      setBranches(null);
      setLog(null);
      setLoading(false);
      return;
    }
    try {
      const [nextStatus, nextHunks, nextBranches, nextLog] = await Promise.all([
        client.gitStatus({ workspace: root }),
        client.gitHunks({ workspace: root }),
        client.gitBranches({ workspace: root }),
        client.gitLog({ workspace: root, limit: 20 }),
      ]);
      setStatus(nextStatus);
      setListing(nextHunks);
      setBranches(nextBranches);
      setLog(nextLog);
      setError(null);
    } catch (failure) {
      setError(failureMessage(failure));
    } finally {
      setLoading(false);
    }
  }, [client, root]);

  useEffect(() => {
    void load();
  }, [load, revision]);

  useEffect(() => {
    // The engine publishes `git.changed`; the shell increments `gitRevision`. The interval is the
    // fallback for a missed frame (the panel is cheap: bounded reads only).
    const timer = setInterval(() => {
      void load();
    }, 5_000);
    return () => {
      clearInterval(timer);
    };
  }, [load]);

  const groups = useMemo(() => groupStatus(status), [status]);
  const rows = useMemo(() => hunkRows(listing), [listing]);
  const flat = useMemo(
    () => rows.flatMap((row) => row.hunks.map((hunk) => ({ row, hunk }))),
    [rows],
  );

  // Keep the selection valid across refreshes (a hunk id changes; the row key does not).
  useEffect(() => {
    if (rows.length === 0) {
      setSelectedKey(null);
      setCursor(0);
      return;
    }
    setSelectedKey((current) => {
      if (current !== null && rows.some((row) => row.key === current)) {
        return current;
      }
      return rows[0]?.key ?? null;
    });
  }, [rows]);

  useEffect(() => {
    if (flat.length === 0) {
      setCursor(0);
      return;
    }
    setCursor((current) => Math.min(current, flat.length - 1));
  }, [flat]);

  const selectedRow = rows.find((row) => row.key === selectedKey) ?? null;
  const selectedFile = selectedRow?.file ?? null;

  const loadDiff = useCallback(
    async (file: GitHunkFileView | null): Promise<void> => {
      if (root === null || file === null) {
        setDiff(null);
        return;
      }
      try {
        setDiff(await client.gitDiff({ workspace: root, path: file.path, staged: file.staged }));
      } catch (failure) {
        setDiff(null);
        setError(failureMessage(failure));
      }
    },
    [client, root],
  );

  useEffect(() => {
    void loadDiff(selectedFile);
  }, [loadDiff, selectedFile]);

  // CodeMirror: one unified read-only view of the returned patch, or a two-document merge view.
  useEffect(() => {
    if (diffHost.current === null || diff === null || mode !== "unified") {
      return;
    }
    const view = new EditorView({
      state: EditorState.create({
        doc: diff.patch,
        extensions: [
          lineNumbers(),
          EditorView.editable.of(false),
          EditorView.lineWrapping,
          EditorView.contentAttributes.of({ "aria-label": "Unified diff" }),
        ],
      }),
      parent: diffHost.current,
    });
    return () => {
      view.destroy();
    };
  }, [diff, mode]);

  useEffect(() => {
    const host = mergeHost.current;
    if (host === null || selectedFile === null || mode !== "split") {
      return;
    }
    const sides = hunkSideTexts(selectedFile.hunks);
    const extensions = [
      lineNumbers(),
      EditorView.editable.of(false),
      EditorView.contentAttributes.of({ "aria-label": "Split diff side" }),
    ];
    const view = new MergeView({
      a: { doc: sides.oldText, extensions },
      b: { doc: sides.newText, extensions },
      parent: host,
      collapseUnchanged: { margin: 1, minSize: 4 },
    });
    return () => {
      view.destroy();
    };
  }, [selectedFile, mode]);

  const reloadAfter = useCallback(async (): Promise<void> => {
    await load();
    await loadDiff(selectedFile);
  }, [load, loadDiff, selectedFile]);

  const decide = useCallback(
    async (row: HunkRowView, hunk: GitHunkView, decision: GitHunkDecisionView): Promise<void> => {
      if (root === null) {
        return;
      }
      const command = decisionFor(
        row,
        decision === "stage" ? "S" : decision === "unstage" ? "U" : "D",
      );
      if (command.decision === null) {
        setNote(command.refusal);
        return;
      }
      setBusy(true);
      setError(null);
      try {
        const response = await client.gitHunkDecision({
          workspace: root,
          path: row.file.path,
          hunk_id: hunk.id,
          decision: command.decision,
          base_sha256: row.file.base_sha256,
        });
        setNote(decisionNote(response.decision, response.applied, response.already_staged));
      } catch (failure) {
        const plan: DecisionFailurePlan = decisionFailurePlan(
          failureCode(failure),
          failureMessage(failure),
        );
        setNote(plan.note);
        if (plan.refresh) {
          await load();
        }
      } finally {
        setBusy(false);
      }
      await reloadAfter();
    },
    [client, root, load, reloadAfter],
  );

  const stagePaths = useCallback(
    async (targets: ScmFileRow[], verb: "stage" | "unstage"): Promise<void> => {
      if (root === null || targets.length === 0) {
        return;
      }
      setBusy(true);
      setError(null);
      try {
        const paths = targets.map((row) => ({ path: row.path }));
        if (verb === "stage") {
          await client.gitStage({ workspace: root, paths });
          setNote(`staged ${targets.length} ${targets.length === 1 ? "path" : "paths"}`);
        } else {
          await client.gitUnstage({ workspace: root, paths });
          setNote(`unstaged ${targets.length} ${targets.length === 1 ? "path" : "paths"}`);
        }
        await load();
      } catch (failure) {
        setError(failureMessage(failure));
      } finally {
        setBusy(false);
      }
    },
    [client, root, load],
  );

  const commit = useCallback(async (): Promise<void> => {
    if (root === null || status === null) {
      return;
    }
    const gate = commitGate(status, message, amend);
    if (!gate.enabled) {
      setNote(gate.reason);
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const stagedSha = status.staged_sha256;
      const response = await client.gitCommit({
        workspace: root,
        message: message.trim(),
        amend,
        paths: [],
        ...(stagedSha === undefined ? {} : { base_sha256: stagedSha }),
      });
      setMessage("");
      setAmend(false);
      setNote(
        `${response.amended ? "amended" : "committed"} ${response.commit.slice(0, 7)} · ${commitSummary(response.summary)} · ${response.files_changed} files`,
      );
      await load();
    } catch (failure) {
      setError(failureMessage(failure));
    } finally {
      setBusy(false);
    }
  }, [client, root, status, message, amend, load]);

  const checkout = useCallback(
    async (branch: string): Promise<void> => {
      if (root === null || status === null || branch.length === 0) {
        return;
      }
      setBusy(true);
      setError(null);
      try {
        const response = await client.gitCheckout({
          workspace: root,
          branch,
          create: false,
          base_sha256: status.state_sha256,
        });
        setNote(`checked out ${response.branch ?? "detached HEAD"}`);
        await load();
      } catch (failure) {
        setError(failureMessage(failure));
      } finally {
        setBusy(false);
      }
    },
    [client, root, status, load],
  );

  const createBranch = useCallback(async (): Promise<void> => {
    if (root === null || status === null) {
      return;
    }
    const invalid = branchNameError(newBranch);
    if (invalid !== null) {
      setNote(invalid);
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const response = await client.gitCheckout({
        workspace: root,
        branch: newBranch,
        create: true,
        base_sha256: status.state_sha256,
      });
      setNote(`created and checked out ${response.branch ?? newBranch}`);
      setNewBranch("");
      await load();
    } catch (failure) {
      setError(failureMessage(failure));
    } finally {
      setBusy(false);
    }
  }, [client, root, status, newBranch, load]);

  const onHunkKeyDown = (event: React.KeyboardEvent<HTMLDivElement>): void => {
    if (event.defaultPrevented || event.nativeEvent.isComposing || isTypingTarget(event.target)) {
      return;
    }
    if (event.key === "ArrowDown") {
      event.preventDefault();
      setCursor((current) => (flat.length === 0 ? 0 : (current + 1) % flat.length));
      return;
    }
    if (event.key === "ArrowUp") {
      event.preventDefault();
      setCursor((current) => (flat.length === 0 ? 0 : (current - 1 + flat.length) % flat.length));
      return;
    }
    const key = event.key.toUpperCase();
    if (key !== "S" && key !== "U" && key !== "D") {
      return;
    }
    const entry = flat[cursor];
    if (entry === undefined) {
      return;
    }
    event.preventDefault();
    const command = decisionFor(entry.row, key);
    if (command.decision === null) {
      setNote(command.refusal);
      return;
    }
    if (command.decision === "discard") {
      setDiscard({ row: entry.row, hunk: entry.hunk });
      return;
    }
    void decide(entry.row, entry.hunk, command.decision);
  };

  if (root === null) {
    return (
      <section className="cd-scm cd-scm-empty" aria-label="Source control">
        <h2 className="cd-scm-title">Source control</h2>
        <p className="cd-muted">
          Register or open a workspace to use the SCM panel. Git operations run on the workspace
          root through the engine&apos;s argv-only git.
        </p>
      </section>
    );
  }

  const gate = commitGate(status, message, amend);
  const currentBranch = status?.branch ?? branches?.current ?? null;
  const truncations = truncationNotes(listing);
  const activeEntry = flat[cursor] ?? null;

  return (
    <section className="cd-scm" aria-label="Source control">
      <section className="cd-scm-rail" aria-label="Source control rail">
        <header className="cd-scm-rail-head">
          <h2 className="cd-scm-title">Source control</h2>
          <Button
            className="cd-icon-button"
            aria-label="Refresh source control"
            onPress={() => {
              void load();
            }}
            isDisabled={busy}
          >
            ⟳
          </Button>
        </header>
        <p className="cd-scm-branch" data-testid="scm-branch">
          {branchLabel(status, branches)}
        </p>

        <div className="cd-scm-branch-row">
          <label className="cd-scm-label" htmlFor="cd-scm-branch-select">
            Branch
          </label>
          <select
            id="cd-scm-branch-select"
            aria-label="Branch"
            value={currentBranch ?? ""}
            onChange={(event) => {
              void checkout(event.target.value);
            }}
            disabled={busy || branches === null}
          >
            {branches?.locals.map((branch) => (
              <option key={branch.name} value={branch.name}>
                {branchRowLabel(branch)}
              </option>
            ))}
          </select>
        </div>
        <div className="cd-scm-branch-row">
          <TextField
            value={newBranch}
            onChange={setNewBranch}
            className="cd-scm-grow"
            aria-label="New branch name"
          >
            <Label className="cd-scm-label">New branch</Label>
            <Input placeholder="feature/name" />
          </TextField>
          <Button className="cd-button" onPress={() => void createBranch()} isDisabled={busy}>
            Create branch
          </Button>
        </div>

        <TextField
          value={message}
          onChange={setMessage}
          className="cd-scm-commit-box"
          aria-label="Commit message"
        >
          <Label className="cd-scm-label">Commit message</Label>
          <TextArea rows={3} placeholder="Commit message" />
        </TextField>
        <Checkbox isSelected={amend} onChange={setAmend} className="cd-scm-amend">
          Amend the previous commit
        </Checkbox>
        <div className="cd-scm-commit-row">
          <Button
            className="cd-button cd-scm-primary"
            onPress={() => void commit()}
            isDisabled={busy || !gate.enabled}
            aria-describedby="cd-scm-commit-reason"
          >
            Commit
          </Button>
          <span id="cd-scm-commit-reason" className="cd-muted">
            {gate.reason ?? commitSummary(message)}
          </span>
        </div>

        <p className="cd-muted" data-testid="scm-counts">
          {changesSummary(groups)}
        </p>
        <GroupList
          id="cd-scm-staged"
          title={`Staged changes (${groups.staged.length})`}
          actionLabel="Unstage all"
          rows={groups.staged}
          busy={busy}
          onAction={(row) => void stagePaths([row], "unstage")}
          onActionAll={() => void stagePaths(groups.staged, "unstage")}
          selectedKey={selectedKey}
          onSelect={setSelectedKey}
        />
        <GroupList
          id="cd-scm-changes"
          title={`Changes (${groups.changes.length})`}
          actionLabel="Stage all"
          rows={groups.changes}
          busy={busy}
          onAction={(row) => void stagePaths([row], "stage")}
          onActionAll={() => void stagePaths(groups.changes, "stage")}
          selectedKey={selectedKey}
          onSelect={setSelectedKey}
        />
        {groups.untracked.length === 0 ? null : (
          <GroupList
            id="cd-scm-untracked"
            title={`Untracked (${groups.untracked.length})`}
            actionLabel="Stage all"
            rows={groups.untracked}
            busy={busy}
            onAction={(row) => void stagePaths([row], "stage")}
            onActionAll={() => void stagePaths(groups.untracked, "stage")}
            selectedKey={selectedKey}
            onSelect={setSelectedKey}
          />
        )}

        <section aria-label="Recent commits" className="cd-scm-log">
          <h3 className="cd-scm-heading">Recent commits</h3>
          {log === null || log.commits.length === 0 ? (
            <p className="cd-muted">No commits yet.</p>
          ) : (
            <ol className="cd-scm-commit-list">
              {log.commits.map((commit) => (
                <li key={commit.sha} title={commit.date}>
                  {commitRowLabel(commit)}
                </li>
              ))}
            </ol>
          )}
        </section>
      </section>

      <section className="cd-scm-diff" aria-label="Diff">
        {loading ? <p className="cd-muted">Loading source control…</p> : null}
        {error === null ? null : (
          <p className="cd-error" role="alert" data-testid="scm-error">
            {error}
          </p>
        )}
        {note === null ? null : (
          <p className="cd-muted" role="status" data-testid="scm-note">
            {note}
          </p>
        )}
        {truncations.map((line) => (
          <p key={line} className="cd-muted" data-testid="scm-truncation">
            {line}
          </p>
        ))}
        {selectedFile === null ? (
          <p className="cd-muted">
            Select a changed file to see its diff. A hunk can be staged, unstaged or discarded from
            the hunk list.
          </p>
        ) : (
          <>
            <header className="cd-scm-diff-head">
              <h2 className="cd-scm-diff-title">
                {selectedFile.path}
                <span className="cd-chip" data-kind={selectedFile.staged ? "staged" : "unstaged"}>
                  {selectedFile.staged ? "staged" : "unstaged"}
                </span>
                <span className="cd-muted">{fileStats(selectedFile)}</span>
              </h2>
              <div className="cd-scm-mode" role="group" aria-label="Diff mode">
                <Button
                  className="cd-button"
                  aria-pressed={mode === "unified"}
                  onPress={() => setMode("unified")}
                >
                  Unified
                </Button>
                <Button
                  className="cd-button"
                  aria-pressed={mode === "split"}
                  onPress={() => setMode("split")}
                >
                  Split (merge)
                </Button>
                <Button
                  className="cd-button"
                  aria-pressed={review}
                  onPress={() => setReview((current) => !current)}
                >
                  Review and attribution
                </Button>
              </div>
            </header>
            {review ? (
              <p className="cd-muted" data-testid="scm-attribution-summary">
                {attributionSummary(listing)}
              </p>
            ) : null}
            {selectedFile.binary ? (
              <p className="cd-muted">
                Binary file: there is no text patch to show or hunk to decide.
              </p>
            ) : selectedFile.truncated ? (
              <p className="cd-muted">
                The patch was cut at the engine&apos;s 512 KiB cap; use git directly for this file.
              </p>
            ) : mode === "unified" ? (
              <div
                className="cd-scm-unified"
                ref={diffHost}
                data-testid="scm-unified"
                aria-label="Unified diff"
              />
            ) : (
              <div
                className="cd-scm-split"
                ref={mergeHost}
                data-testid="scm-split"
                aria-label="Split diff"
              />
            )}

            <section aria-label="Hunks" className="cd-scm-hunks">
              <header className="cd-scm-hunks-head">
                <h3 className="cd-scm-heading">
                  {rows.length} {rows.length === 1 ? "row" : "rows"} · {flat.length}{" "}
                  {flat.length === 1 ? "hunk" : "hunks"}
                </h3>
                <span className="cd-muted">{HUNK_KEYS}</span>
              </header>
              <div
                className="cd-scm-hunk-list"
                role="group"
                aria-label="Hunks"
                tabIndex={0}
                onKeyDown={onHunkKeyDown}
                data-testid="scm-hunk-list"
              >
                {rows.length === 0 ? (
                  <p className="cd-muted">
                    No hunks. An untracked file appears in Changes; stage it to see its diff.
                  </p>
                ) : (
                  rows.map((row) => (
                    <div
                      key={row.key}
                      className="cd-scm-hunk-row"
                      data-side={row.file.staged ? "staged" : "unstaged"}
                    >
                      <p className="cd-scm-hunk-file">
                        <span aria-hidden="true">{statusGlyph(row.file.status).glyph}</span>{" "}
                        {row.file.path} <span className="cd-muted">{fileStats(row.file)}</span>
                        {row.note === null ? null : <span className="cd-chip">{row.note}</span>}
                      </p>
                      {row.hunks.map((hunk) => {
                        const flatIndex = flat.findIndex(
                          (entry) => entry.row.key === row.key && entry.hunk.id === hunk.id,
                        );
                        return (
                          <article
                            key={hunk.id}
                            className="cd-scm-hunk"
                            data-active={flatIndex === cursor}
                            aria-label={`${row.file.path} ${hunk.header}`}
                          >
                            <p className="cd-scm-hunk-header">
                              <code>{hunk.header}</code>
                              {attributionLabel(row.file) === null || !review ? null : (
                                <span
                                  className="cd-chip cd-chip-warn"
                                  data-testid="scm-attribution"
                                >
                                  {attributionLabel(row.file)}
                                </span>
                              )}
                            </p>
                            <ol className="cd-scm-hunk-lines">
                              {hunkDiffRows(hunk).map((line, index) => (
                                <li key={`${hunk.id}:${index}`} data-kind={line.kind}>
                                  <span
                                    className="cd-scm-gutter"
                                    aria-hidden="true"
                                    title="old line"
                                  >
                                    {line.oldLine ?? ""}
                                  </span>
                                  <span
                                    className="cd-scm-gutter"
                                    aria-hidden="true"
                                    title="new line"
                                  >
                                    {line.newLine ?? ""}
                                  </span>
                                  <span className="cd-scm-sign" aria-hidden="true">
                                    {line.kind === "added"
                                      ? "+"
                                      : line.kind === "removed"
                                        ? "−"
                                        : " "}
                                  </span>
                                  <code>{line.text}</code>
                                  {line.noNewline ? (
                                    <span className="cd-muted"> ↵ no newline at end of file</span>
                                  ) : null}
                                </li>
                              ))}
                            </ol>
                            {!row.canStage && !row.canUnstage && !row.canDiscard ? null : (
                              <div
                                className="cd-scm-hunk-actions"
                                role="group"
                                aria-label="Hunk actions"
                              >
                                {row.canStage ? (
                                  <Button
                                    className="cd-button"
                                    onPress={() => void decide(row, hunk, "stage")}
                                    isDisabled={busy}
                                  >
                                    Stage hunk
                                  </Button>
                                ) : null}
                                {row.canUnstage ? (
                                  <Button
                                    className="cd-button"
                                    onPress={() => void decide(row, hunk, "unstage")}
                                    isDisabled={busy}
                                  >
                                    Unstage hunk
                                  </Button>
                                ) : null}
                                {row.canDiscard ? (
                                  <Button
                                    className="cd-button cd-scm-danger"
                                    onPress={() => setDiscard({ row, hunk })}
                                    isDisabled={busy}
                                  >
                                    Discard hunk
                                  </Button>
                                ) : null}
                              </div>
                            )}
                          </article>
                        );
                      })}
                    </div>
                  ))
                )}
              </div>
              {activeEntry === null ? null : (
                <p className="cd-scm-cursor" aria-live="polite">
                  {activeEntry.row.file.path} · {activeEntry.hunk.header} ·{" "}
                  {activeEntry.row.file.staged ? "staged" : "unstaged"}
                </p>
              )}
            </section>
          </>
        )}
      </section>

      {discard === null ? null : (
        <ModalOverlay className="cd-scm-modal" isOpen isDismissable={false}>
          <Modal className="cd-scm-dialog">
            <Dialog aria-labelledby="cd-scm-discard-title" aria-describedby="cd-scm-discard-body">
              <Heading slot="title" id="cd-scm-discard-title" className="cd-agent-title">
                {DISCARD_CONFIRMATION.title}
              </Heading>
              <p id="cd-scm-discard-body">{DISCARD_CONFIRMATION.body}</p>
              <p className="cd-muted">
                {discard.row.file.path} · {discard.hunk.header}
              </p>
              <div className="cd-scm-dialog-actions">
                <Button className="cd-button" onPress={() => setDiscard(null)}>
                  {DISCARD_CONFIRMATION.cancel}
                </Button>
                <Button
                  className="cd-button cd-scm-danger"
                  onPress={() => {
                    const pending = discard;
                    setDiscard(null);
                    void decide(pending.row, pending.hunk, "discard");
                  }}
                >
                  {DISCARD_CONFIRMATION.confirm}
                </Button>
              </div>
            </Dialog>
          </Modal>
        </ModalOverlay>
      )}
    </section>
  );
}

function failureMessage(failure: unknown): string {
  if (typeof failure === "object" && failure !== null) {
    const candidate = failure as { message?: unknown };
    if (typeof candidate.message === "string") {
      return candidate.message;
    }
  }
  if (failure instanceof Error) {
    return failure.message;
  }
  return String(failure);
}

function failureCode(failure: unknown): string {
  if (typeof failure === "object" && failure !== null) {
    const candidate = failure as { code?: unknown; error?: { code?: unknown } };
    if (typeof candidate.code === "string") {
      return candidate.code;
    }
    if (typeof candidate.error?.code === "string") {
      return candidate.error.code;
    }
  }
  return "unknown";
}

/** Build the two sides a CodeMirror merge view shows from the parsed hunks. */
function hunkSideTexts(hunks: GitHunkView[]): { oldText: string; newText: string } {
  const oldLines: string[] = [];
  const newLines: string[] = [];
  for (const hunk of hunks) {
    oldLines.push(hunk.header);
    newLines.push(hunk.header);
    for (const row of hunkDiffRows(hunk)) {
      if (row.kind === "context") {
        oldLines.push(row.text);
        newLines.push(row.text);
      } else if (row.kind === "removed") {
        oldLines.push(row.text);
      } else {
        newLines.push(row.text);
      }
    }
  }
  return { oldText: oldLines.join("\n"), newText: newLines.join("\n") };
}

function GroupList(props: {
  id: string;
  title: string;
  actionLabel: string;
  rows: ScmFileRow[];
  busy: boolean;
  onAction: (row: ScmFileRow) => void;
  onActionAll: () => void;
  selectedKey: string | null;
  onSelect: (key: string) => void;
}): JSX.Element {
  const headingId = `${props.id}-heading`;
  return (
    <section className="cd-scm-group" aria-labelledby={headingId}>
      <header className="cd-scm-group-head">
        <h3 id={headingId} className="cd-scm-heading">
          {props.title}
        </h3>
        <Button
          className="cd-button"
          onPress={props.onActionAll}
          isDisabled={props.busy || props.rows.length === 0}
        >
          {props.actionLabel}
        </Button>
      </header>
      {props.rows.length === 0 ? <p className="cd-muted">None.</p> : null}
      <ul className="cd-scm-file-list" id={props.id} aria-labelledby={headingId}>
        {props.rows.map((row) => (
          <li key={row.key} className="cd-scm-file" data-selected={row.key === props.selectedKey}>
            <button
              type="button"
              className="cd-scm-file-select"
              aria-pressed={row.key === props.selectedKey}
              aria-label={`${row.label}: ${row.path}`}
              onClick={() => props.onSelect(row.key)}
            >
              <span className="cd-scm-file-glyph" aria-hidden="true">
                {row.glyph}
              </span>
              <span className="cd-scm-file-path">{row.path}</span>
              {row.oldPath === null ? null : <span className="cd-muted">← {row.oldPath}</span>}
            </button>
            <Button
              className="cd-button"
              aria-label={`${row.staged ? "Unstage" : "Stage"} ${row.path}`}
              onPress={() => props.onAction(row)}
              isDisabled={props.busy}
            >
              {row.staged ? "Unstage" : "Stage"}
            </Button>
          </li>
        ))}
      </ul>
    </section>
  );
}
