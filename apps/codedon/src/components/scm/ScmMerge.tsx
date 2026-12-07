/**
 * The Merge surface of the SCM panel (gap phases merge-conflict editor and remaining cases, schema
 * revisions 33/34).
 *
 * The engine lists the conflicted files from `git status` joined with the index's unmerged stages
 * and serves one file's stage blobs, its work-tree copy and the regions parsed from the conflict
 * markers. The surface renders the three read-only sides, one row per region with Accept ours /
 * theirs / both (and base for a diff3 file), an editable resolution composed by splicing the chosen
 * sides at the engine's UTF-16 offsets (so CRLF, a BOM and a missing trailing newline survive), then
 * Save + mark resolved (a conditional write guarded by `base_sha256`, then `git add`) and the
 * abort/continue helpers.
 *
 * Conflicts that are not editable text (binary/non-UTF-8, symlink, submodule, a missing copy, or a
 * copy above the engine's read cap) are resolved whole: Keep our version / Keep their version /
 * Delete path, each behind a typed confirmation that shows the side sizes, modes and digests. A
 * custom `conflict-marker-size` is named on the surface, and a marker fallback carries the engine's
 * stated reason.
 *
 * Nothing here re-implements a git rule: refusal text comes from the engine's typed error codes, and
 * every derived string lives in the SCM view-model (`lib/scm/model.ts`).
 */
import type { JSX } from "react";
import { useCallback, useEffect, useMemo, useState } from "react";
import {
  Button,
  Dialog,
  Heading,
  Label,
  Modal,
  ModalOverlay,
  TextArea,
  TextField,
} from "react-aria-components";

import type { GitConflictActionView } from "../../lib/api/generated/GitConflictActionView";
import type { GitConflictDataResponse } from "../../lib/api/generated/GitConflictDataResponse";
import type { GitConflictsResponse } from "../../lib/api/generated/GitConflictsResponse";
import { failureCode, failureMessage } from "../../lib/scm/failure";
import {
  CONFLICT_NO_OPERATION,
  conflictAbortLabel,
  conflictActionChoices,
  conflictActionConfirmation,
  conflictActionNote,
  conflictChoicesDefault,
  conflictChoiceAvailable,
  conflictContinueRefusal,
  conflictKindLabel,
  conflictMarkerNoteText,
  conflictOperationLabel,
  conflictOperationPhrase,
  conflictRegionLabel,
  conflictResolvedNote,
  conflictRows,
  conflictSaveRefusal,
  conflictSideMeta,
  conflictSidePaneText,
  conflictSummary,
  conflictTextEditable,
  conflictTextRefusal,
  composeConflictResolution,
  type ConflictChoice,
  type ConflictRow,
} from "../../lib/scm/model";
import { useCommandClient, useShellController, useShellState } from "../useShell";

type DialogKind = "abort" | "discard" | "action" | null;

const SIDE_WORD = { base: "Base", ours: "Ours", theirs: "Theirs" } as const;

/** The Merge surface: listing, three-way panes, region choices, whole-side actions, abort/continue. */
export function ScmMerge({ root }: { root: string }): JSX.Element {
  const client = useCommandClient();
  const controller = useShellController();
  const revision = useShellState().gitRevision;
  const [listing, setListing] = useState<GitConflictsResponse | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [data, setData] = useState<GitConflictDataResponse | null>(null);
  const [text, setText] = useState("");
  const [initialText, setInitialText] = useState("");
  const [choices, setChoices] = useState<Array<ConflictChoice | null>>([]);
  const [note, setNote] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [dialog, setDialog] = useState<DialogKind>(null);
  const [pendingPath, setPendingPath] = useState<string | null>(null);
  const [pendingAction, setPendingAction] = useState<GitConflictActionView | null>(null);
  const [refresh, setRefresh] = useState(0);

  const load = useCallback(async (): Promise<void> => {
    try {
      const next = await client.gitConflicts({ workspace: root });
      setListing(next);
      setError(null);
      setSelected((current) => {
        if (current !== null && next.files.some((file) => file.path === current)) {
          return current;
        }
        return next.files[0]?.path ?? null;
      });
    } catch (loadFailure) {
      setListing(null);
      setError(`${failureCode(loadFailure)}: ${failureMessage(loadFailure)}`);
    }
  }, [client, root]);

  useEffect(() => {
    void load();
  }, [load, revision, refresh]);

  const editable = data !== null && conflictTextEditable(data);
  const dirty = editable && text !== initialText;

  // Load the selected file's data; a dirty buffer is never discarded silently.
  useEffect(() => {
    if (selected === null) {
      setData(null);
      setText("");
      setInitialText("");
      setChoices([]);
      return;
    }
    let cancelled = false;
    const run = async (): Promise<void> => {
      try {
        const loaded = await client.gitConflict({ workspace: root, path: selected });
        if (cancelled) {
          return;
        }
        setData(loaded);
        const defaults = conflictChoicesDefault(loaded.regions);
        setChoices(defaults);
        const composed = composeConflictResolution(
          loaded.worktree?.text ?? "",
          loaded.regions,
          defaults,
        );
        setText(composed);
        setInitialText(composed);
        setError(null);
      } catch (loadFailure) {
        if (cancelled) {
          return;
        }
        setData(null);
        setText("");
        setInitialText("");
        setChoices([]);
        setError(`${failureCode(loadFailure)}: ${failureMessage(loadFailure)}`);
      }
    };
    void run();
    return () => {
      cancelled = true;
    };
  }, [client, root, selected, refresh]);

  const rows = useMemo(() => conflictRows(listing), [listing]);
  const selectedRow = rows.find((row) => row.path === selected) ?? null;
  const continueRefusal = conflictContinueRefusal(listing);
  const textRefusal = data === null ? null : conflictTextRefusal(data);
  const saveRefusal =
    data === null ? "Load a conflicted file first." : conflictSaveRefusal(data, text);
  const markerNote = data === null ? null : conflictMarkerNoteText(data);

  const choose = (row: ConflictRow): void => {
    if (row.path === selected) {
      return;
    }
    if (dirty) {
      setPendingPath(row.path);
      setDialog("discard");
      return;
    }
    setSelected(row.path);
  };

  const applyChoice = (index: number, choice: ConflictChoice | null): void => {
    if (data === null || data.worktree === undefined) {
      return;
    }
    const worktree = data.worktree;
    const next = choices.slice();
    next[index] = choice;
    setChoices(next);
    setText(composeConflictResolution(worktree.text, data.regions, next));
  };

  const save = async (): Promise<void> => {
    if (data === null || saveRefusal !== null || data.worktree === undefined) {
      setNote(saveRefusal);
      return;
    }
    setBusy(true);
    setError(null);
    setNote(null);
    try {
      const resolved = await client.gitConflictResolve({
        workspace: root,
        path: data.path,
        text,
        base_sha256: data.worktree.sha256,
        confirm: true,
      });
      setNote(conflictResolvedNote(data.path, resolved.remaining));
      setRefresh((current) => current + 1);
    } catch (saveFailure) {
      setError(`${failureCode(saveFailure)}: ${failureMessage(saveFailure)}`);
    } finally {
      setBusy(false);
    }
  };

  const runAction = async (): Promise<void> => {
    if (data === null || pendingAction === null) {
      setDialog(null);
      return;
    }
    const action = pendingAction;
    setBusy(true);
    setError(null);
    setNote(null);
    try {
      const resolved = await client.gitConflictAction({
        workspace: root,
        path: data.path,
        action,
        confirm: true,
      });
      setNote(conflictActionNote(data.path, resolved.action, resolved.remaining));
      setDialog(null);
      setPendingAction(null);
      setRefresh((current) => current + 1);
    } catch (actionFailure) {
      setError(`${failureCode(actionFailure)}: ${failureMessage(actionFailure)}`);
      setDialog(null);
      setPendingAction(null);
    } finally {
      setBusy(false);
    }
  };

  const abort = async (): Promise<void> => {
    const operation = listing?.operation;
    if (operation === undefined) {
      setNote(CONFLICT_NO_OPERATION);
      return;
    }
    setBusy(true);
    setError(null);
    setNote(null);
    try {
      const aborted = await client.gitConflictAbort({ workspace: root, operation });
      setNote(`Aborted ${conflictOperationPhrase(aborted.operation)}.`);
      setDialog(null);
      setRefresh((current) => current + 1);
    } catch (abortFailure) {
      setError(`${failureCode(abortFailure)}: ${failureMessage(abortFailure)}`);
      setDialog(null);
    } finally {
      setBusy(false);
    }
  };

  const proceed = async (): Promise<void> => {
    setBusy(true);
    setError(null);
    setNote(null);
    try {
      const continued = await client.gitConflictContinue({ workspace: root });
      const phrase = conflictOperationPhrase(continued.operation);
      setNote(
        continued.next_operation === undefined
          ? `Continued ${phrase}; it finished.`
          : `Continued ${phrase}; it stopped again (${conflictOperationLabel(continued.next_operation)}), ${continued.remaining} conflicted file${continued.remaining === 1 ? "" : "s"} remain.`,
      );
      setRefresh((current) => current + 1);
    } catch (continueFailure) {
      setError(`${failureCode(continueFailure)}: ${failureMessage(continueFailure)}`);
    } finally {
      setBusy(false);
    }
  };

  const operation = listing?.operation;
  const confirmation =
    data !== null && pendingAction !== null
      ? conflictActionConfirmation(data, pendingAction)
      : null;
  return (
    <section className="cd-scm-merge" aria-label="Merge conflicts" data-testid="scm-merge">
      <header className="cd-scm-surface-head">
        <div>
          <h3 className="cd-scm-heading">Merge</h3>
          <p className="cd-muted" data-testid="scm-merge-summary">
            {conflictSummary(listing)}
          </p>
        </div>
        <div className="cd-scm-remote-actions" role="group" aria-label="Merge actions">
          <Button className="cd-button" onPress={() => setRefresh((current) => current + 1)}>
            Refresh conflicts
          </Button>
          <Button
            className="cd-button"
            data-testid="scm-merge-continue"
            isDisabled={busy || continueRefusal !== null}
            onPress={() => void proceed()}
          >
            Continue
          </Button>
          <Button
            className="cd-button cd-scm-danger"
            data-testid="scm-merge-abort"
            isDisabled={busy || operation === undefined}
            onPress={() => setDialog("abort")}
          >
            {operation === undefined ? "Abort operation" : conflictAbortLabel(operation)}
          </Button>
        </div>
      </header>
      {error === null ? null : (
        <p className="cd-error" role="alert" data-testid="scm-merge-error">
          {error}
        </p>
      )}
      {note === null ? null : (
        <p className="cd-muted" role="status" data-testid="scm-merge-note">
          {note}
        </p>
      )}

      {rows.length === 0 ? (
        <p className="cd-muted" data-testid="scm-merge-empty">
          {listing === null
            ? "Loading conflicts…"
            : operation === undefined
              ? `${CONFLICT_NO_OPERATION} Start a merge, rebase or cherry-pick from Source control → Remote, or revert a commit from History.`
              : "No conflicted files remain. Continue the operation when you are ready."}
        </p>
      ) : (
        <div className="cd-scm-merge-layout">
          <ul
            className="cd-scm-merge-files"
            aria-label="Conflicted files"
            data-testid="scm-merge-files"
          >
            {rows.map((row) => (
              <li key={row.key}>
                <Button
                  className="cd-scm-row-button"
                  aria-label={row.label}
                  aria-current={selected === row.path}
                  data-selected={selected === row.path}
                  data-testid={`scm-merge-file-${row.path.replace(/[^a-zA-Z0-9]+/g, "-")}`}
                  onPress={() => choose(row)}
                >
                  <span className="cd-chip">{row.code.replace(/_/g, " ")}</span> {row.path}
                  {row.refusal === null ? null : <span className="cd-muted"> · {row.refusal}</span>}
                </Button>
              </li>
            ))}
          </ul>

          {selectedRow === null || data === null ? (
            <p className="cd-muted">
              {selectedRow === null ? "Select a conflicted file." : "Loading the conflict…"}
            </p>
          ) : (
            <div className="cd-scm-merge-detail">
              <p className="cd-muted" data-testid="scm-merge-file-meta">
                {data.code.replace(/_/g, " ")} · {conflictKindLabel(data.kind)} · markers{" "}
                {data.regions.length === 0
                  ? "no marker regions"
                  : `${data.regions.length} × ${data.marker_size} characters`}
              </p>
              {markerNote === null ? null : (
                <p className="cd-muted" data-testid="scm-merge-read-note">
                  {markerNote}
                </p>
              )}
              <div className="cd-scm-merge-panes" data-testid="scm-merge-panes">
                {(["base", "ours", "theirs"] as const).map((side) => {
                  const stage = data[side];
                  const meta = conflictSideMeta(stage);
                  return (
                    <section
                      key={side}
                      className="cd-scm-merge-pane"
                      aria-label={`${side} version`}
                      data-testid={`scm-merge-${side}`}
                    >
                      <h4 className="cd-scm-heading">{SIDE_WORD[side]}</h4>
                      {meta === "" ? null : (
                        <p className="cd-muted cd-scm-merge-side-meta">{meta}</p>
                      )}
                      <pre className="cd-scm-merge-text" aria-label={`${side} text`}>
                        {conflictSidePaneText(data, side)}
                      </pre>
                    </section>
                  );
                })}
              </div>

              <div
                className="cd-scm-merge-whole-actions"
                role="group"
                aria-label="Whole-side resolution"
                data-testid="scm-merge-whole-actions"
              >
                <Button
                  className="cd-button"
                  onPress={() => {
                    if (selectedRow === null) {
                      return;
                    }
                    void controller.openFile(root, selectedRow.path);
                  }}
                >
                  Open conflict in editor
                </Button>
                {conflictActionChoices(data).map((choice) => (
                  <span key={choice.action} className="cd-scm-merge-whole-action">
                    <Button
                      className={
                        choice.action === "delete" ? "cd-button cd-scm-danger" : "cd-button"
                      }
                      data-testid={`scm-merge-${choice.action.replace(/_/g, "-")}`}
                      isDisabled={busy || choice.refusal !== null}
                      onPress={() => {
                        setPendingAction(choice.action);
                        setDialog("action");
                      }}
                    >
                      {choice.label}
                    </Button>
                    {choice.refusal === null ? null : (
                      <span className="cd-muted"> {choice.refusal}</span>
                    )}
                  </span>
                ))}
              </div>

              {editable && data.worktree !== undefined ? (
                <>
                  {data.regions.length === 0 ? (
                    <p className="cd-muted" data-testid="scm-merge-no-regions">
                      This conflict has no marker regions (a delete/modify, add-only or custom
                      driver conflict): edit the resolution below, or keep a whole side or delete
                      the path above.
                    </p>
                  ) : (
                    <ol
                      className="cd-scm-merge-regions"
                      aria-label="Conflict regions"
                      data-testid="scm-merge-regions"
                    >
                      {data.regions.map((region) => (
                        <li key={region.index} className="cd-scm-merge-region">
                          <strong>{conflictRegionLabel(region)}</strong>
                          <div
                            className="cd-scm-merge-region-actions"
                            role="group"
                            aria-label={`Resolution for conflict ${region.index + 1}`}
                          >
                            <Button
                              className="cd-button"
                              data-testid={`scm-region-${region.index}-ours`}
                              aria-pressed={choices[region.index] === "ours"}
                              onPress={() => applyChoice(region.index, "ours")}
                            >
                              Accept ours
                            </Button>
                            <Button
                              className="cd-button"
                              data-testid={`scm-region-${region.index}-theirs`}
                              aria-pressed={choices[region.index] === "theirs"}
                              onPress={() => applyChoice(region.index, "theirs")}
                            >
                              Accept theirs
                            </Button>
                            <Button
                              className="cd-button"
                              data-testid={`scm-region-${region.index}-both`}
                              aria-pressed={choices[region.index] === "both"}
                              onPress={() => applyChoice(region.index, "both")}
                            >
                              Accept both
                            </Button>
                            {conflictChoiceAvailable(region, "base") ? (
                              <Button
                                className="cd-button"
                                data-testid={`scm-region-${region.index}-base`}
                                aria-pressed={choices[region.index] === "base"}
                                onPress={() => applyChoice(region.index, "base")}
                              >
                                Accept base
                              </Button>
                            ) : null}
                            <Button
                              className="cd-button"
                              data-testid={`scm-region-${region.index}-reset`}
                              isDisabled={choices[region.index] === null}
                              onPress={() => applyChoice(region.index, null)}
                            >
                              Keep markers
                            </Button>
                          </div>
                        </li>
                      ))}
                    </ol>
                  )}

                  <TextField
                    value={text}
                    onChange={setText}
                    className="cd-scm-merge-resolution-field"
                  >
                    <Label className="cd-scm-label">Resolution</Label>
                    <TextArea
                      className="cd-input cd-scm-merge-resolution"
                      rows={10}
                      data-testid="scm-merge-resolution"
                    />
                  </TextField>
                  <div className="cd-scm-dialog-actions">
                    <Button
                      className="cd-button"
                      data-testid="scm-merge-save"
                      isDisabled={busy || saveRefusal !== null}
                      onPress={() => void save()}
                    >
                      Save and mark resolved
                    </Button>
                    {saveRefusal === null ? null : (
                      <p className="cd-muted" data-testid="scm-merge-save-refusal">
                        {saveRefusal}
                      </p>
                    )}
                  </div>
                </>
              ) : (
                <p className="cd-muted" data-testid="scm-merge-text-refusal">
                  {textRefusal ?? "This conflict has no editable text."}
                </p>
              )}
            </div>
          )}
        </div>
      )}

      {dialog === "abort" && operation !== undefined ? (
        <ModalOverlay
          className="cd-scm-modal"
          isOpen
          isDismissable
          onOpenChange={(open) => {
            if (!open) {
              setDialog(null);
            }
          }}
        >
          <Modal className="cd-scm-dialog">
            <Dialog aria-labelledby="cd-scm-merge-abort-title">
              <Heading slot="title" id="cd-scm-merge-abort-title" className="cd-agent-title">
                {conflictAbortLabel(operation)}
              </Heading>
              <p>
                Abort {conflictOperationPhrase(operation)}? Resolved files and the index are
                restored to the state before the operation started.
              </p>
              <div className="cd-scm-dialog-actions">
                <Button className="cd-button" onPress={() => setDialog(null)}>
                  Cancel
                </Button>
                <Button
                  className="cd-button cd-scm-danger"
                  isDisabled={busy}
                  onPress={() => void abort()}
                >
                  Abort {conflictOperationLabel(operation)}
                </Button>
              </div>
            </Dialog>
          </Modal>
        </ModalOverlay>
      ) : null}

      {dialog === "action" && confirmation !== null ? (
        <ModalOverlay
          className="cd-scm-modal"
          isOpen
          isDismissable
          onOpenChange={(open) => {
            if (!open) {
              setDialog(null);
              setPendingAction(null);
            }
          }}
        >
          <Modal className="cd-scm-dialog">
            <Dialog aria-labelledby="cd-scm-merge-action-title">
              <Heading slot="title" id="cd-scm-merge-action-title" className="cd-agent-title">
                {confirmation.title}
              </Heading>
              <p data-testid="scm-merge-action-body">{confirmation.body}</p>
              <div className="cd-scm-dialog-actions">
                <Button
                  className="cd-button"
                  onPress={() => {
                    setDialog(null);
                    setPendingAction(null);
                  }}
                >
                  {confirmation.cancel}
                </Button>
                <Button
                  className={pendingAction === "delete" ? "cd-button cd-scm-danger" : "cd-button"}
                  data-testid="scm-merge-action-confirm"
                  isDisabled={busy}
                  onPress={() => void runAction()}
                >
                  {confirmation.confirm}
                </Button>
              </div>
            </Dialog>
          </Modal>
        </ModalOverlay>
      ) : null}

      {dialog === "discard" ? (
        <ModalOverlay
          className="cd-scm-modal"
          isOpen
          isDismissable
          onOpenChange={(open) => {
            if (!open) {
              setDialog(null);
              setPendingPath(null);
            }
          }}
        >
          <Modal className="cd-scm-dialog">
            <Dialog aria-labelledby="cd-scm-merge-discard-title">
              <Heading slot="title" id="cd-scm-merge-discard-title" className="cd-agent-title">
                Discard unsaved resolution?
              </Heading>
              <p>
                The resolution buffer has unsaved changes. Opening another conflicted file discards
                them; the file on disk is unchanged until Save and mark resolved.
              </p>
              <div className="cd-scm-dialog-actions">
                <Button
                  className="cd-button"
                  onPress={() => {
                    setDialog(null);
                    setPendingPath(null);
                  }}
                >
                  Keep editing
                </Button>
                <Button
                  className="cd-button cd-scm-danger"
                  onPress={() => {
                    if (pendingPath !== null) {
                      setSelected(pendingPath);
                    }
                    setPendingPath(null);
                    setDialog(null);
                  }}
                >
                  Discard changes
                </Button>
              </div>
            </Dialog>
          </Modal>
        </ModalOverlay>
      ) : null}
    </section>
  );
}
