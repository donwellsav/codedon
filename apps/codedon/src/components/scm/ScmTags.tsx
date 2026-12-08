/**
 * The Tags section of the SCM Remote surface (gap phase tags/worktrees/submodules).
 *
 * Local tags are the engine's `git for-each-ref refs/tags` rows; the optional remote rows are
 * `git ls-remote --tags <remote>` (a remote listing cannot show a date without fetching the object,
 * and the panel says so instead of inventing one). Creating an annotated tag is exactly "a message
 * was given"; deleting always deletes the **local** tag and the remote row's delete is disabled with
 * that reason, because this engine never deletes a tag on the server.
 */
import type { JSX } from "react";
import { useCallback, useEffect, useMemo, useState } from "react";
import {
  Button,
  Dialog,
  Heading,
  Input,
  Label,
  Menu,
  MenuItem,
  MenuTrigger,
  Modal,
  ModalOverlay,
  Popover,
  TextField,
} from "react-aria-components";

import type { GitTagsResponse } from "../../lib/api/generated/GitTagsResponse";
import { failureCode, failureMessage } from "../../lib/scm/failure";
import {
  tagCreateNote,
  tagDeleteRefusal,
  tagNameError,
  tagRows,
  tagSummary,
  type TagRow,
} from "../../lib/scm/model";
import { useCommandClient, useShellState } from "../useShell";

interface TagDialogState {
  mode: "create" | "delete";
  row: TagRow | null;
  name: string;
  message: string;
  target: string;
}

/** The Tags section: the list, the create dialog and the local-only delete. */
export function ScmTags({ root }: { root: string }): JSX.Element {
  const client = useCommandClient();
  const revision = useShellState().gitRevision;
  const [tags, setTags] = useState<GitTagsResponse | null>(null);
  const [remotes, setRemotes] = useState<string[]>([]);
  const [selected, setSelected] = useState<string | null>(null);
  const [dialog, setDialog] = useState<TagDialogState | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [refresh, setRefresh] = useState(0);

  const load = useCallback(async (): Promise<void> => {
    try {
      const local = await client.gitTags({ workspace: root });
      setTags(local);
      setError(null);
      // The remote rows are a separate network read; one configured remote is enough for the
      // panel, and the list names which remote it asked.
      const configured = await client.gitRemotes({ workspace: root }).catch(() => null);
      const names = configured === null ? [] : configured.remotes.map((remote) => remote.name);
      setRemotes(names);
      if (names.length > 0 && names[0] !== undefined) {
        const withRemote = await client
          .gitTags({ workspace: root, remote: names[0] })
          .catch(() => null);
        if (withRemote !== null) {
          setTags(withRemote);
        }
      }
      setSelected((current) => {
        const next = tagRows(local);
        if (current !== null && next.some((row) => row.key === current)) {
          return current;
        }
        return next[0]?.key ?? null;
      });
    } catch (loadFailure) {
      setTags(null);
      setError(failureMessage(loadFailure));
    }
  }, [client, root]);

  useEffect(() => {
    void load();
  }, [load, revision, refresh]);

  const rows = useMemo(() => tagRows(tags), [tags]);
  const selectedRow = rows.find((row) => row.key === selected) ?? null;

  const openDialog = (mode: "create" | "delete", row: TagRow | null): void => {
    setError(null);
    setNote(null);
    setDialog({
      mode,
      row,
      name: mode === "delete" ? (row?.name ?? "") : "",
      message: "",
      target: "",
    });
  };

  const submit = async (state: TagDialogState): Promise<void> => {
    setBusy(true);
    setError(null);
    try {
      if (state.mode === "create") {
        const refused = tagNameError(state.name);
        if (refused !== null) {
          setError(refused);
          return;
        }
        const created = await client.gitTagCreate({
          workspace: root,
          name: state.name.trim(),
          ...(state.message.trim().length === 0 ? {} : { message: state.message }),
          ...(state.target.trim().length === 0 ? {} : { target: state.target.trim() }),
        });
        setNote(tagCreateNote(created));
      } else {
        const deleted = await client.gitTagDelete({
          workspace: root,
          name: state.row?.name ?? "",
        });
        setNote(`Deleted local tag ${deleted.name}.`);
      }
      setDialog(null);
      setRefresh((current) => current + 1);
    } catch (submitFailure) {
      setError(`${failureCode(submitFailure)}: ${failureMessage(submitFailure)}`);
    } finally {
      setBusy(false);
    }
  };

  const deleteReason = selectedRow === null ? null : tagDeleteRefusal(selectedRow);

  return (
    <section className="cd-scm-tags" aria-label="Tags" data-testid="scm-tags">
      <header className="cd-scm-surface-head">
        <div>
          <h3 className="cd-scm-heading">Tags</h3>
          <p className="cd-muted" data-testid="scm-tags-summary">
            {tagSummary(tags)}
            {remotes.length === 0 ? "" : ` · remote rows are read-only`}
          </p>
        </div>
        <div className="cd-scm-remote-actions" role="group" aria-label="Tag actions">
          <Button className="cd-button" onPress={() => setRefresh((current) => current + 1)}>
            Refresh tags
          </Button>
          <MenuTrigger>
            <Button className="cd-button" aria-label="Tag menu">
              Tag menu
            </Button>
            <Popover className="cd-menu-popover">
              <Menu
                aria-label="Tag menu"
                onAction={(key) => {
                  if (key === "create") {
                    openDialog("create", null);
                  } else if (selectedRow !== null && deleteReason === null) {
                    openDialog("delete", selectedRow);
                  }
                }}
              >
                <MenuItem id="create">Create tag…</MenuItem>
                <MenuItem id="delete" isDisabled={selectedRow === null || deleteReason !== null}>
                  Delete local tag…
                </MenuItem>
              </Menu>
            </Popover>
          </MenuTrigger>
        </div>
      </header>
      {error === null ? null : (
        <p className="cd-error" role="alert" data-testid="scm-tag-error">
          {error}
        </p>
      )}
      {note === null ? null : (
        <p className="cd-muted" role="status" data-testid="scm-tag-note">
          {note}
        </p>
      )}
      {tags === null ? null : rows.length === 0 ? (
        <p className="cd-muted">
          This repository has no tags. Create a lightweight tag (no message) or an annotated one.
        </p>
      ) : (
        <ul className="cd-scm-tag-list" aria-label="Tags" data-testid="scm-tag-list">
          {rows.map((row) => (
            <li key={row.key}>
              <Button
                className="cd-scm-row-button"
                aria-label={row.label}
                data-selected={selected === row.key}
                onPress={() => setSelected(row.key)}
              >
                <span className="cd-chip">{row.annotated ? "annotated" : "lightweight"}</span>{" "}
                {row.name}
                <span className="cd-muted">
                  {" "}
                  · {row.short}
                  {row.remote === null ? ` · ${row.date ?? ""}` : ` · ${row.remote} (remote)`}
                </span>
              </Button>
            </li>
          ))}
        </ul>
      )}
      {selectedRow === null ? null : (
        <p className="cd-muted" data-testid="scm-tag-selected">
          {selectedRow.label}
          {deleteReason === null ? "" : ` — ${deleteReason}`}
        </p>
      )}

      {dialog === null ? null : (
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
            <Dialog aria-labelledby="cd-scm-tag-dialog-title">
              <Heading slot="title" id="cd-scm-tag-dialog-title" className="cd-agent-title">
                {dialog.mode === "create" ? "Create tag" : "Delete local tag"}
              </Heading>
              {dialog.mode === "create" ? (
                <>
                  <p className="cd-muted">
                    Leave the message empty for a lightweight tag; a message creates an annotated
                    tag object.
                  </p>
                  <TextField
                    value={dialog.name}
                    onChange={(name) => setDialog({ ...dialog, name })}
                    autoFocus
                  >
                    <Label className="cd-scm-label">Tag name</Label>
                    <Input className="cd-input" />
                  </TextField>
                  <TextField
                    value={dialog.message}
                    onChange={(message) => setDialog({ ...dialog, message })}
                  >
                    <Label className="cd-scm-label">Message (optional)</Label>
                    <Input className="cd-input" />
                  </TextField>
                  <TextField
                    value={dialog.target}
                    onChange={(target) => setDialog({ ...dialog, target })}
                  >
                    <Label className="cd-scm-label">Target (optional)</Label>
                    <Input
                      className="cd-input"
                      placeholder="HEAD (default), commit, tag or branch"
                    />
                  </TextField>
                  <p className="cd-muted">An empty target tags the checked-out commit.</p>
                </>
              ) : (
                <p>
                  Delete the local tag <strong>{dialog.row?.name}</strong>? A tag published to a
                  remote is not deleted by this engine.
                </p>
              )}
              <div className="cd-scm-dialog-actions">
                <Button className="cd-button" onPress={() => setDialog(null)}>
                  Cancel
                </Button>
                <Button
                  className={dialog.mode === "delete" ? "cd-button cd-scm-danger" : "cd-button"}
                  isDisabled={busy}
                  onPress={() => void submit(dialog)}
                >
                  {dialog.mode === "create" ? "Create" : "Delete"}
                </Button>
              </div>
            </Dialog>
          </Modal>
        </ModalOverlay>
      )}
    </section>
  );
}
