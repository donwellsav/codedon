/**
 * The native repository scraper (phase B1b): index an engine-owned clone or one registered
 * workspace directory, then browse/search the catalogue the engine recorded.
 *
 * The old product's `reposcrap` Python worker is not shipped. This surface calls the native
 * `/v1/repos/index*` routes: a bounded scan (skip directories, 64 MiB hash cap, entry cap) with
 * per-file size/SHA-256/language/detected-licence rows. Nothing is fetched, and a local index never
 * touches the network.
 */
import type { JSX } from "react";
import { useCallback, useEffect, useRef, useState } from "react";
import { Button, Input, SearchField } from "react-aria-components";

import type {
  RepoIndexEntryView,
  RepoIndexListResponse,
  RepoIndexResponse,
  RepoIndexView,
} from "../../lib/model/repoIndex";
import {
  formatIndexBytes,
  repoEntryCountLabel,
  repoIndexUnavailableReason,
  repoLicenceLabel,
  repoSizeLabel,
} from "../../lib/model/repoIndex";
import type { CloneListResponse } from "../../lib/model/projects";
import { useCommandClient, useShellState } from "../useShell";

const PAGE_SIZE = 200;

function DetailRows({ entries }: { entries: RepoIndexEntryView[] }): JSX.Element {
  return (
    <table
      className="cd-lib-table"
      aria-label="Repository catalogue"
      aria-rowcount={entries.length}
      aria-colcount={6}
    >
      <caption className="cd-visually-hidden">
        Catalogue entries: path, kind, bytes, sha256, language and detected licence
      </caption>
      <thead>
        <tr>
          <th scope="col">Path</th>
          <th scope="col">Kind</th>
          <th scope="col">Size</th>
          <th scope="col">SHA-256</th>
          <th scope="col">Language</th>
          <th scope="col">Licence</th>
        </tr>
      </thead>
      <tbody>
        {entries.map((entry, index) => (
          <tr className="cd-lib-row" key={`${entry.path}:${index}`} aria-rowindex={index + 1}>
            <td className="cd-lib-mono">{entry.path}</td>
            <td>{entry.kind}</td>
            <td className="cd-lib-mono">{formatIndexBytes(entry.bytes)}</td>
            <td className="cd-lib-mono" title={entry.sha256}>
              {entry.sha256.slice(0, 16)}…
            </td>
            <td>{entry.language ?? "—"}</td>
            <td>{entry.licence ?? "—"}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

export function RepoIndexPanel(): JSX.Element {
  const client = useCommandClient();
  const shell = useShellState();
  const [list, setList] = useState<RepoIndexListResponse | null>(null);
  const [clones, setClones] = useState<CloneListResponse | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [detail, setDetail] = useState<RepoIndexResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [detailError, setDetailError] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [offset, setOffset] = useState(0);
  const [loading, setLoading] = useState(false);
  const [formOpen, setFormOpen] = useState(false);
  const [name, setName] = useState("");
  const [sourceKind, setSourceKind] = useState<"workspace" | "clone">("workspace");
  const [root, setRoot] = useState("");
  const [path, setPath] = useState("");
  const [clone, setClone] = useState("");
  const [formError, setFormError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const requestId = useRef(0);
  const searchRef = useRef<HTMLInputElement | null>(null);

  const trustedWorkspaces = shell.workspaces.items.filter((workspace) => workspace.trusted);

  const refreshList = useCallback(() => {
    void client
      .repoIndexList()
      .then((next) => {
        setList(next);
        setSelected((current) => current ?? next.repos[0]?.id ?? null);
      })
      .catch((loadError: unknown) => {
        setError(String(loadError));
      });
    void client
      .clonesList()
      .then(setClones)
      .catch(() => {
        // A clone list failure must not hide the index list; the form says no clones are known.
        setClones({ clones: [] });
      });
  }, [client]);

  useEffect(() => {
    refreshList();
  }, [refreshList]);

  const loadDetail = useCallback(
    (id: string, nextOffset: number) => {
      const request = requestId.current + 1;
      requestId.current = request;
      setLoading(true);
      setDetailError(null);
      void client
        .repoIndexGet(id, { q: query, offset: nextOffset, limit: PAGE_SIZE })
        .then((next) => {
          if (requestId.current === request) {
            setDetail(next);
            setLoading(false);
          }
        })
        .catch((loadError: unknown) => {
          if (requestId.current === request) {
            setDetailError(String(loadError));
            setDetail(null);
            setLoading(false);
          }
        });
    },
    [client, query],
  );

  useEffect(() => {
    if (selected !== null) {
      loadDetail(selected, offset);
    }
  }, [loadDetail, selected, offset]);

  // `/` focuses the catalogue filter when the detail is open (the library's one-search rule).
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent): void => {
      const target = event.target as HTMLElement | null;
      const typing =
        target !== null &&
        (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.isContentEditable);
      if (event.key === "/" && !typing && selected !== null) {
        event.preventDefault();
        searchRef.current?.focus();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [selected]);

  const submit = (): void => {
    setFormError(null);
    if (name.trim() === "") {
      setFormError("Give the index a name.");
      return;
    }
    if (sourceKind === "workspace" && root === "") {
      setFormError("Choose a trusted workspace to index.");
      return;
    }
    if (sourceKind === "clone" && clone === "") {
      setFormError("Choose an engine-owned clone to index.");
      return;
    }
    setBusy(true);
    const request =
      sourceKind === "workspace"
        ? { name: name.trim(), root, path: path.trim(), confirm: "call" }
        : { name: name.trim(), clone, confirm: "call" };
    void client
      .repoIndexCreate(request)
      .then((response) => {
        setBusy(false);
        setFormOpen(false);
        setName("");
        setPath("");
        setDetail(response);
        setSelected(response.repo.id);
        setOffset(0);
        refreshList();
      })
      .catch((submitError: unknown) => {
        setBusy(false);
        setFormError(String(submitError));
      });
  };

  const remove = (repo: RepoIndexView): void => {
    void client
      .repoIndexDelete(repo.id)
      .then(() => {
        setDetail(null);
        setSelected(null);
        refreshList();
      })
      .catch((deleteError: unknown) => {
        setDetailError(String(deleteError));
      });
  };

  const repo = detail?.repo ?? null;
  const unavailable = repo === null ? null : repoIndexUnavailableReason(repo);

  return (
    <section className="cd-lib-repos" aria-label="Repositories">
      <div className="cd-lib-extras-rail" role="group" aria-label="Repository indexes">
        <h2 className="cd-lib-heading">Repositories</h2>
        <p className="cd-lib-status cd-muted">
          Native bounded indexing of an engine-owned clone or one registered workspace directory:
          per-file size, SHA-256, language and detected licence. No Python worker and no network.
        </p>
        <Button
          className="cd-lib-action"
          onPress={() => {
            setFormOpen((open) => !open);
            setFormError(null);
          }}
        >
          {formOpen ? "Cancel add" : "Add repository…"}
        </Button>
        {error !== null ? <p className="cd-lib-error">{error}</p> : null}
        <ul className="cd-lib-facet-list">
          {(list?.repos ?? []).map((row) => (
            <li key={row.id}>
              <button
                type="button"
                className="cd-lib-facet-button"
                aria-pressed={row.id === selected}
                onClick={() => {
                  setSelected(row.id);
                  setOffset(0);
                  setDetail(null);
                  setQuery("");
                }}
              >
                <span>{row.name}</span>
                <span className="cd-lib-facet-count">{row.files.toLocaleString()}</span>
              </button>
            </li>
          ))}
        </ul>
        {list !== null && list.repos.length === 0 ? (
          <p className="cd-muted">No repository has been indexed yet.</p>
        ) : null}
      </div>

      <div className="cd-lib-main">
        {formOpen ? (
          <form
            className="cd-lib-repo-form"
            aria-label="Add repository index"
            onSubmit={(event) => {
              event.preventDefault();
              submit();
            }}
          >
            <h2 className="cd-lib-heading">Add repository index</h2>
            <label className="cd-lib-field">
              <span>Name</span>
              <Input
                className="cd-input"
                value={name}
                onChange={(event) => {
                  setName(event.currentTarget.value);
                }}
                placeholder="craft-libs"
              />
            </label>
            <fieldset className="cd-lib-fieldset">
              <legend>Source</legend>
              <label>
                <input
                  type="radio"
                  name="repo-source"
                  checked={sourceKind === "workspace"}
                  onChange={() => {
                    setSourceKind("workspace");
                  }}
                />{" "}
                Registered workspace
              </label>
              <label>
                <input
                  type="radio"
                  name="repo-source"
                  checked={sourceKind === "clone"}
                  onChange={() => {
                    setSourceKind("clone");
                  }}
                />{" "}
                Engine-owned clone
              </label>
            </fieldset>
            {sourceKind === "workspace" ? (
              <>
                <label className="cd-lib-field">
                  <span>Workspace</span>
                  <select
                    className="cd-input"
                    value={root}
                    onChange={(event) => {
                      setRoot(event.currentTarget.value);
                    }}
                  >
                    <option value="">Choose a trusted workspace…</option>
                    {trustedWorkspaces.map((workspace) => (
                      <option key={workspace.id} value={workspace.id}>
                        {workspace.name} — {workspace.root.path}
                      </option>
                    ))}
                  </select>
                </label>
                <label className="cd-lib-field">
                  <span>Directory (workspace-relative, default the root)</span>
                  <Input
                    className="cd-input"
                    value={path}
                    onChange={(event) => {
                      setPath(event.currentTarget.value);
                    }}
                    placeholder="crates/demo"
                  />
                </label>
              </>
            ) : (
              <label className="cd-lib-field">
                <span>Clone</span>
                <select
                  className="cd-input"
                  value={clone}
                  onChange={(event) => {
                    setClone(event.currentTarget.value);
                  }}
                >
                  <option value="">Choose an owned clone…</option>
                  {(clones?.clones ?? []).map((row) => (
                    <option key={row.name} value={row.name}>
                      {row.name} — {row.status}
                    </option>
                  ))}
                </select>
              </label>
            )}
            {formError !== null ? (
              <p className="cd-lib-error" role="alert">
                {formError}
              </p>
            ) : null}
            <Button className="cd-lib-action" type="submit" isDisabled={busy} onPress={submit}>
              {busy ? "Indexing…" : "Index repository"}
            </Button>
            <p className="cd-lib-note">
              The scan is bounded: hidden build/dependency directories and secret-shaped files are
              skipped, files over 64 MiB are catalogued without a digest, and the catalogue is
              capped at 20,000 entries.
            </p>
          </form>
        ) : null}

        {repo === null ? (
          <p className="cd-muted">
            {list === null ? "Loading the repository indexes…" : "Select an indexed repository."}
          </p>
        ) : (
          <>
            <header className="cd-lib-toolbar">
              <div>
                <h2 className="cd-lib-heading" data-testid="repo-index-title">
                  {repo.name}
                </h2>
                <p className="cd-lib-status cd-muted">
                  {repo.source_kind === "clone" ? "owned clone" : "workspace"} · {repo.source} ·{" "}
                  {repo.path}
                </p>
                <p className="cd-lib-status">
                  {repoSizeLabel(repo)} · licence: {repoLicenceLabel(repo)}
                </p>
              </div>
              <div className="cd-lib-toolbar-controls">
                <SearchField
                  className="cd-lib-search"
                  aria-label="Search the repository catalogue"
                  value={query}
                  onChange={(value) => {
                    setQuery(value);
                    setOffset(0);
                  }}
                >
                  <Input
                    ref={searchRef}
                    className="cd-search-input"
                    placeholder="Filter path, language or licence…"
                  />
                </SearchField>
                <p className="cd-lib-count" aria-live="polite" data-testid="repo-index-count">
                  {detail === null ? "—" : repoEntryCountLabel(detail)}
                  {loading ? " · loading" : ""}
                </p>
                <Button className="cd-lib-action" onPress={() => remove(repo)}>
                  Delete index
                </Button>
              </div>
            </header>
            {repo.note !== undefined ? <p className="cd-lib-note">{repo.note}</p> : null}
            {unavailable !== null ? <p className="cd-lib-error">{unavailable}</p> : null}
            {detailError !== null ? <p className="cd-lib-error">{detailError}</p> : null}
            {detail !== null && unavailable === null ? (
              <>
                {detail.truncated ? (
                  <p className="cd-lib-note">
                    The catalogue was truncated at the scan cap; later entries are not indexed.
                  </p>
                ) : null}
                <div className="cd-lib-table-scroll" tabIndex={0} aria-label="Catalogue rows">
                  <DetailRows entries={detail.entries} />
                </div>
                <div className="cd-lib-pager" role="group" aria-label="Catalogue pager">
                  <Button
                    className="cd-lib-pager-button"
                    aria-label="Previous catalogue page"
                    isDisabled={detail.offset === 0}
                    onPress={() => {
                      setOffset(Math.max(0, detail.offset - detail.limit));
                    }}
                  >
                    ‹
                  </Button>
                  <span aria-live="polite">
                    {detail.total === 0
                      ? "no matching entries"
                      : `${detail.offset + 1}–${detail.offset + detail.returned} of ${detail.total}`}
                  </span>
                  <Button
                    className="cd-lib-pager-button"
                    aria-label="Next catalogue page"
                    isDisabled={!detail.has_more}
                    onPress={() => {
                      setOffset(detail.offset + detail.limit);
                    }}
                  >
                    ›
                  </Button>
                </div>
              </>
            ) : null}
          </>
        )}
      </div>
    </section>
  );
}
