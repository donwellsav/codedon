/**
 * The native repository scraper's Scrapbooks surface (gap phase reposcrap).
 *
 * The four phases run in the engine, not here: `reposcrap_add` shallow-clones a git URL,
 * `reposcrap_scan` detects candidates, `reposcrap_extract` applies the licence gate and writes the
 * scrapbook, and `reposcrap_refresh` plans synchronously then applies as a job. Each long action
 * returns a durable job id; this panel polls `job_get` for the honest phase and never paints a
 * result the engine did not report. `reposcrap_context` returns a bounded, deterministic pack, and
 * the report buttons download the engine's exact Markdown/PDF bytes.
 */
import type { JSX } from "react";
import { useCallback, useEffect, useRef, useState } from "react";
import { Button, Input, SearchField } from "react-aria-components";

import type {
  ReposcrapBookView,
  ReposcrapContextResponse,
  ReposcrapGetResponse,
  ReposcrapListResponse,
  ReposcrapRefreshPlanView,
  ReposcrapSearchResponse,
} from "../../lib/model/reposcrap";
import {
  bookStatusLabel,
  buildStatusLabel,
  extractionLabel,
  formatReposcrapBytes,
  indexStateLabel,
  licenceLabel,
  updateAvailableLabel,
  watcherLabel,
} from "../../lib/model/reposcrap";
import { useCommandClient } from "../useShell";

/** How often a started job is polled for its phase (the engine owns the work). */
const JOB_POLL_MS = 250;
/** The job poll cap (a refused/abandoned job must not poll forever). */
const JOB_POLL_LIMIT = 600;

function PlanRows({ plan }: { plan: ReposcrapRefreshPlanView }): JSX.Element {
  const rows: { label: string; values: string[] }[] = [
    { label: "added", values: plan.added },
    { label: "removed", values: plan.removed },
    { label: "changed", values: plan.changed },
    { label: "unchanged", values: plan.unchanged.slice(0, 40) },
  ];
  return (
    <div className="cd-lib-repo-plan" data-testid="reposcrap-plan">
      <p className="cd-lib-count" aria-live="polite">
        {plan.up_to_date
          ? "Already up to date."
          : `${plan.old_commit.slice(0, 10)} → ${plan.new_commit.slice(0, 10)} · ` +
            `${plan.files_changed} file(s) · +${plan.insertions}/-${plan.deletions}`}
      </p>
      <table className="cd-lib-table" aria-label="Refresh plan">
        <caption className="cd-visually-hidden">Candidate-level refresh plan</caption>
        <thead>
          <tr>
            <th scope="col">change</th>
            <th scope="col">candidates</th>
          </tr>
        </thead>
        <tbody>
          {rows.map((row) => (
            <tr key={row.label} className="cd-lib-row">
              <td>{row.label}</td>
              <td className="cd-lib-mono">
                {row.values.length === 0 ? "—" : row.values.join(", ")}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      {plan.file_changes.length > 0 ? (
        <p className="cd-lib-note">
          {plan.file_changes
            .slice(0, 6)
            .map((change) => `${change.status} ${change.path}`)
            .join(" · ")}
          {plan.file_changes.length > 6 ? " …" : ""}
        </p>
      ) : null}
    </div>
  );
}

export function ReposcrapPanel(): JSX.Element {
  const client = useCommandClient();
  const [list, setList] = useState<ReposcrapListResponse | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [detail, setDetail] = useState<ReposcrapGetResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [formOpen, setFormOpen] = useState(false);
  const [url, setUrl] = useState("");
  const [name, setName] = useState("");
  const [depth, setDepth] = useState("1");
  const [branch, setBranch] = useState("");
  const [force, setForce] = useState(false);
  const [formError, setFormError] = useState<string | null>(null);
  const [policy, setPolicy] = useState("permissive");
  const [check, setCheck] = useState(false);
  const [maxBytes, setMaxBytes] = useState("");
  const [reportOnRefresh, setReportOnRefresh] = useState(false);
  const [plan, setPlan] = useState<ReposcrapRefreshPlanView | null>(null);
  const [contextPack, setContextPack] = useState<ReposcrapContextResponse | null>(null);
  const [query, setQuery] = useState("");
  const [ext, setExt] = useState("");
  const [mode, setMode] = useState("fts");
  const [found, setFound] = useState<ReposcrapSearchResponse | null>(null);
  const [searching, setSearching] = useState(false);
  const [autoRefresh, setAutoRefresh] = useState(false);
  const pollTimer = useRef<number | null>(null);

  const refreshList = useCallback(() => {
    void client
      .reposcrapList()
      .then((next) => {
        setList(next);
        setSelected((current) => current ?? next.books[0]?.name ?? null);
      })
      .catch((loadError: unknown) => {
        setError(String(loadError));
      });
  }, [client]);

  useEffect(() => {
    refreshList();
    return () => {
      if (pollTimer.current !== null) {
        window.clearTimeout(pollTimer.current);
      }
    };
  }, [refreshList]);

  const loadDetail = useCallback(
    (book: string) => {
      void client
        .reposcrapGet(book)
        .then((next) => {
          setDetail(next);
          setError(null);
        })
        .catch((loadError: unknown) => {
          setDetail(null);
          setError(String(loadError));
        });
    },
    [client],
  );

  useEffect(() => {
    if (selected !== null) {
      loadDetail(selected);
    }
  }, [selected, loadDetail]);

  // The row is the truth for the auto-refresh setting (it survives the engine restart).
  useEffect(() => {
    setAutoRefresh(detail?.book.auto_refresh ?? false);
  }, [detail?.book.auto_refresh, detail?.book.name]);

  /** Poll one started job to its terminal phase, then reload the row. */
  const watchJob = useCallback(
    (jobId: string, book: string, done: string) => {
      let attempts = 0;
      const tick = (): void => {
        attempts += 1;
        void client
          .jobGet(jobId)
          .then((job) => {
            if (job.phase === "succeeded") {
              setBusy(false);
              setNotice(`${done} (job ${job.id.slice(0, 12)}…).`);
              refreshList();
              loadDetail(book);
              return;
            }
            if (job.phase === "failed" || job.phase === "cancelled") {
              setBusy(false);
              setError(job.error ?? `the job ${job.phase}`);
              refreshList();
              loadDetail(book);
              return;
            }
            if (attempts >= JOB_POLL_LIMIT) {
              setBusy(false);
              setError("the job is still running; reopen the surface to keep watching it");
              return;
            }
            pollTimer.current = window.setTimeout(tick, JOB_POLL_MS);
          })
          .catch((pollError: unknown) => {
            setBusy(false);
            setError(String(pollError));
          });
      };
      tick();
    },
    [client, refreshList, loadDetail],
  );

  const submitAdd = (): void => {
    setFormError(null);
    if (url.trim() === "") {
      setFormError("Paste a git URL (or a local repository path).");
      return;
    }
    setBusy(true);
    const parsedDepth = Number.parseInt(depth, 10);
    void client
      .reposcrapAdd({
        url: url.trim(),
        ...(name.trim() === "" ? {} : { name: name.trim() }),
        depth: Number.isFinite(parsedDepth) ? parsedDepth : 1,
        ...(branch.trim() === "" ? {} : { branch: branch.trim() }),
        force,
        confirm: "call",
      })
      .then((response) => {
        setFormOpen(false);
        setUrl("");
        setName("");
        setBranch("");
        setForce(false);
        setNotice(
          `Cloning into a new scrapbook (job ${response.job.id.slice(0, 12)}…). The engine records ` +
            "the resolved commit when the clone finishes.",
        );
        setSelected(response.book.name);
        refreshList();
        watchJob(response.job.id, response.book.name, "Add finished");
      })
      .catch((submitError: unknown) => {
        setBusy(false);
        setFormError(String(submitError));
      });
  };

  const scan = (book: string): void => {
    setBusy(true);
    setError(null);
    setNotice(null);
    setPlan(null);
    void client
      .reposcrapScan(book)
      .then((response) => {
        watchJob(response.job.id, book, "Scan finished (scan.json written; nothing copied)");
      })
      .catch((submitError: unknown) => {
        setBusy(false);
        setError(String(submitError));
      });
  };

  const extract = (book: string): void => {
    setBusy(true);
    setError(null);
    setNotice(null);
    const parsedBudget = Number.parseInt(maxBytes, 10);
    void client
      .reposcrapExtract(book, {
        policy,
        check,
        ...(Number.isFinite(parsedBudget) ? { max_bytes: parsedBudget } : {}),
        confirm: "call",
      })
      .then((response) => {
        watchJob(
          response.job.id,
          book,
          check
            ? "Extract finished (payloads hashed; cargo check recorded honestly)"
            : "Extract finished (payloads hashed; builds are unverified)",
        );
      })
      .catch((submitError: unknown) => {
        setBusy(false);
        setError(String(submitError));
      });
  };

  const refreshBook = (book: string, dryRun: boolean): void => {
    setBusy(true);
    setError(null);
    setNotice(null);
    void client
      .reposcrapRefresh(book, {
        dry_run: dryRun,
        report: reportOnRefresh,
        confirm: "call",
      })
      .then((response) => {
        setPlan(response.plan ?? null);
        if (dryRun || response.job === undefined) {
          setBusy(false);
          setNotice(
            response.up_to_date
              ? "Already up to date; nothing was written."
              : "Dry run: the plan above was read from the target tree; nothing was written.",
          );
          return;
        }
        watchJob(
          response.job.id,
          book,
          "Refresh applied (CHANGES.md written; only changed payloads were re-extracted)",
        );
      })
      .catch((submitError: unknown) => {
        setBusy(false);
        setError(String(submitError));
      });
  };

  /** Rebuild the persisted index; the engine owns the work and its test bytes. */
  const reindex = (book: string): void => {
    setBusy(true);
    setError(null);
    setNotice(null);
    void client
      .reposcrapReindex(book)
      .then((response) => {
        watchJob(response.job.id, book, "Index rebuilt (search now reads the stored FTS5 index)");
      })
      .catch((submitError: unknown) => {
        setBusy(false);
        setError(String(submitError));
      });
  };

  /** The watcher's manual check: fetch, compare with the pin, and paint the honest answer. */
  const checkNow = (book: string): void => {
    setError(null);
    setNotice(null);
    void client
      .reposcrapCheck(book)
      .then((response) => {
        setDetail((current) => (current === null ? current : { ...current, book: response.book }));
        refreshList();
        setNotice(
          response.update_available
            ? `Update available: ${response.local_commit.slice(0, 10)} → ` +
                `${response.remote_commit.slice(0, 10)}` +
                (response.fetched ? " (fetched)" : " (local refs only)")
            : `Up to date at ${response.local_commit.slice(0, 10)}` +
                (response.fetched ? " (fetched)" : " (local refs only)"),
        );
      })
      .catch((checkError: unknown) => {
        setError(String(checkError));
      });
  };

  /** Persist the auto-refresh preference; the watcher obeys it for later clone movement. */
  const toggleAutoRefresh = (book: string, next: boolean): void => {
    setError(null);
    void client
      .reposcrapWatch(book, { auto_refresh: next, confirm: "call" })
      .then((row) => {
        setAutoRefresh(row.auto_refresh);
        setDetail((current) => (current === null ? current : { ...current, book: row }));
        refreshList();
        setNotice(
          row.auto_refresh
            ? "Auto-refresh on: a watched clone movement may start a refresh job."
            : "Auto-refresh off: clone movement only marks the book; refresh stays manual.",
        );
      })
      .catch((watchError: unknown) => {
        setError(String(watchError));
      });
  };

  const remove = (book: string): void => {
    setBusy(true);
    void client
      .reposcrapDelete(book)
      .then(() => {
        setBusy(false);
        setDetail(null);
        setSelected(null);
        setContextPack(null);
        setNotice(`Removed scrapbook ${book}.`);
        refreshList();
      })
      .catch((deleteError: unknown) => {
        setBusy(false);
        setError(String(deleteError));
      });
  };

  const loadContext = (book: string, id: string): void => {
    void client
      .reposcrapContext(book, id, {})
      .then((pack) => {
        setContextPack(pack);
        setNotice(`Context pack for ${pack.id} (${pack.bytes} bytes, bounded and deterministic).`);
      })
      .catch((contextError: unknown) => {
        setContextPack(null);
        setError(String(contextError));
      });
  };

  const download = (book: string, format: "pdf" | "md"): void => {
    void client
      .reposcrapReport(book, format)
      .then((artifact) => {
        const binary = window.atob(artifact.data_base64);
        const bytes = new Uint8Array(binary.length);
        for (let index = 0; index < binary.length; index += 1) {
          bytes[index] = binary.charCodeAt(index);
        }
        const blob = new Blob([bytes], { type: artifact.content_type });
        const link = URL.createObjectURL(blob);
        const anchor = document.createElement("a");
        anchor.href = link;
        anchor.download = artifact.file_name;
        anchor.rel = "noopener";
        anchor.click();
        window.setTimeout(() => URL.revokeObjectURL(link), 1000);
        setNotice(`Downloaded ${artifact.file_name} (sha256 ${artifact.sha256.slice(0, 12)}…).`);
      })
      .catch((reportError: unknown) => {
        setError(String(reportError));
      });
  };

  const search = (): void => {
    // Search has its own busy state: a long extract must not lock the search box, and a search
    // must not disable the extract/refresh controls. The engine reads the stored index, so this
    // is a bounded read, not an implicit rebuild.
    setSearching(true);
    void client
      .reposcrapSearch({
        q: query,
        ...(selected === null ? {} : { book: selected }),
        ...(ext.trim() === "" ? {} : { ext: ext.trim() }),
        mode,
        limit: 40,
      })
      .then((response) => {
        setFound(response);
        setSearching(false);
        setNotice(
          `${response.count} hit(s) in ${response.mode} mode` +
            (response.fts5 ? " (SQLite FTS5)." : " (linear scan; no fresh index for this book)."),
        );
      })
      .catch((searchError: unknown) => {
        setSearching(false);
        setError(String(searchError));
      });
  };

  const book: ReposcrapBookView | null = detail?.book ?? null;

  return (
    <section className="cd-lib-repos" aria-label="Scrapbooks">
      <div className="cd-lib-extras-rail" role="group" aria-label="Scrapbooks">
        <h2 className="cd-lib-heading">Scrapbooks</h2>
        <p className="cd-lib-status cd-muted">
          The native repository scraper: shallow-clone a git URL, detect Rust/JS/Python/docs, gate
          the payload by licence, and keep it current with a fast-forward refresh. No Python worker.
        </p>
        <p className="cd-lib-status cd-muted" data-testid="reposcrap-watcher">
          {watcherLabel(list?.watcher)}
        </p>
        <Button
          className="cd-lib-action"
          onPress={() => {
            setFormOpen((open) => !open);
            setFormError(null);
          }}
        >
          {formOpen ? "Cancel add" : "Add scrapbook…"}
        </Button>
        {error !== null ? <p className="cd-lib-error">{error}</p> : null}
        <ul className="cd-lib-facet-list">
          {(list?.books ?? []).map((row) => (
            <li key={row.name}>
              <button
                type="button"
                className="cd-lib-facet-button"
                aria-pressed={row.name === selected}
                onClick={() => {
                  setSelected(row.name);
                  setPlan(null);
                  setContextPack(null);
                  setFound(null);
                }}
              >
                <span>{row.name}</span>
                {row.update_available ? (
                  <span className="cd-lib-badge" data-testid={`reposcrap-update-${row.name}`}>
                    update available
                  </span>
                ) : null}
                <span className="cd-lib-facet-count">{row.candidates.toLocaleString()}</span>
              </button>
            </li>
          ))}
        </ul>
        {list !== null && list.books.length === 0 ? (
          <p className="cd-muted">No scrapbook yet. Add a git URL to start the four phases.</p>
        ) : null}
      </div>

      <div className="cd-lib-main">
        {formOpen ? (
          <form
            className="cd-lib-repo-form"
            aria-label="Add scrapbook"
            onSubmit={(event) => {
              event.preventDefault();
              submitAdd();
            }}
          >
            <h2 className="cd-lib-heading">Add scrapbook</h2>
            <label className="cd-lib-field">
              <span>Git URL or local repository path</span>
              <Input
                className="cd-input"
                value={url}
                onChange={(event) => {
                  setUrl(event.currentTarget.value);
                }}
                placeholder="https://github.com/BurntSushi/ripgrep"
              />
            </label>
            <label className="cd-lib-field">
              <span>Name (default: the URL basename)</span>
              <Input
                className="cd-input"
                value={name}
                onChange={(event) => {
                  setName(event.currentTarget.value);
                }}
                placeholder="ripgrep"
              />
            </label>
            <label className="cd-lib-field">
              <span>Shallow depth (0 = full history)</span>
              <Input
                className="cd-input"
                value={depth}
                inputMode="numeric"
                onChange={(event) => {
                  setDepth(event.currentTarget.value);
                }}
              />
            </label>
            <label className="cd-lib-field">
              <span>Branch or ref (optional)</span>
              <Input
                className="cd-input"
                value={branch}
                onChange={(event) => {
                  setBranch(event.currentTarget.value);
                }}
                placeholder="main"
              />
            </label>
            <label className="cd-lib-inline">
              <input
                type="checkbox"
                checked={force}
                onChange={(event) => {
                  setForce(event.currentTarget.checked);
                }}
              />{" "}
              Replace an existing clone with the same name
            </label>
            {formError !== null ? (
              <p className="cd-lib-error" role="alert">
                {formError}
              </p>
            ) : null}
            <Button className="cd-lib-action" type="submit" isDisabled={busy} onPress={submitAdd}>
              {busy ? "Cloning…" : "Clone into a scrapbook"}
            </Button>
            <p className="cd-lib-note">
              Git is invoked argv-only into <code>&lt;data&gt;/reposcrap/&lt;name&gt;</code>; a
              local path is a valid URL. The clone is shallow and the resolved commit is recorded.
            </p>
          </form>
        ) : null}

        {book === null ? (
          <p className="cd-muted">
            {list === null ? "Loading the scrapbooks…" : "Select a scrapbook."}
          </p>
        ) : (
          <>
            <header className="cd-lib-toolbar">
              <div>
                <h2 className="cd-lib-heading" data-testid="reposcrap-title">
                  {book.name}
                </h2>
                <p className="cd-lib-status cd-muted">
                  {book.url} @ {book.commit === "" ? "—" : book.commit.slice(0, 12)} ·{" "}
                  {book.branch === "" ? "—" : book.branch} · {bookStatusLabel(book.status)}
                </p>
                <p className="cd-lib-status">
                  policy {book.policy} · licence {book.licence ?? "none"} ·{" "}
                  {book.candidates.toLocaleString()} candidates · {formatReposcrapBytes(book.bytes)}{" "}
                  payload
                  {book.refresh_count > 0 ? ` · refreshed ${book.refresh_count}×` : ""}
                </p>
                <p className="cd-lib-status" data-testid="reposcrap-index">
                  <span
                    className={
                      book.index.state === "ready"
                        ? "cd-lib-status cd-muted"
                        : "cd-lib-status cd-lib-error"
                    }
                  >
                    {indexStateLabel(book.index)}
                  </span>
                  {book.index.state !== "missing" ? (
                    <>
                      {" "}
                      · {book.index.files.toLocaleString()} files ·{" "}
                      {formatReposcrapBytes(book.index.db_bytes)} on disk
                      {book.index.indexed_at === ""
                        ? ""
                        : ` · indexed ${book.index.indexed_at.slice(0, 19)}Z`}
                      {book.index.truncated ? " · truncated by a bound" : ""}
                    </>
                  ) : null}
                </p>
                <p className="cd-lib-status" data-testid="reposcrap-update">
                  <span aria-live="polite">{updateAvailableLabel(book)}</span>
                  {book.last_check !== undefined
                    ? ` · last check ${book.last_check.at.slice(0, 19)}Z`
                    : ""}
                </p>
              </div>
            </header>

            <div className="cd-lib-toolbar-controls" role="group" aria-label="Scrapbook actions">
              <Button className="cd-lib-action" isDisabled={busy} onPress={() => scan(book.name)}>
                Scan
              </Button>
              <label className="cd-lib-field cd-lib-inline">
                <span>Policy</span>
                <select
                  className="cd-input"
                  aria-label="Extraction policy"
                  value={policy}
                  onChange={(event) => {
                    setPolicy(event.currentTarget.value);
                  }}
                >
                  <option value="permissive">permissive</option>
                  <option value="index-only">index-only</option>
                  <option value="all">all (record the licence risk)</option>
                </select>
              </label>
              <label className="cd-lib-inline">
                <input
                  type="checkbox"
                  checked={check}
                  onChange={(event) => {
                    setCheck(event.currentTarget.checked);
                  }}
                />{" "}
                Run cargo check (executes build scripts)
              </label>
              <label className="cd-lib-field">
                <span>Payload budget (bytes, optional)</span>
                <Input
                  className="cd-input"
                  value={maxBytes}
                  inputMode="numeric"
                  onChange={(event) => {
                    setMaxBytes(event.currentTarget.value);
                  }}
                  placeholder="33554432"
                />
              </label>
              <Button
                className="cd-lib-action"
                isDisabled={busy}
                onPress={() => extract(book.name)}
              >
                Extract
              </Button>
              <Button
                className="cd-lib-action"
                isDisabled={busy}
                onPress={() => refreshBook(book.name, true)}
              >
                Refresh dry run
              </Button>
              <label className="cd-lib-inline">
                <input
                  type="checkbox"
                  checked={reportOnRefresh}
                  onChange={(event) => {
                    setReportOnRefresh(event.currentTarget.checked);
                  }}
                />{" "}
                regenerate PDF report
              </label>
              <Button
                className="cd-lib-action"
                isDisabled={busy}
                onPress={() => refreshBook(book.name, false)}
              >
                Refresh
              </Button>
              <Button
                className="cd-lib-action"
                isDisabled={busy}
                onPress={() => reindex(book.name)}
              >
                Refresh index
              </Button>
              <Button className="cd-lib-action" onPress={() => checkNow(book.name)}>
                Check now
              </Button>
              <label className="cd-lib-inline">
                <input
                  type="checkbox"
                  aria-label="Auto-refresh when the clone advances"
                  checked={autoRefresh}
                  onChange={(event) => {
                    toggleAutoRefresh(book.name, event.currentTarget.checked);
                  }}
                />{" "}
                Auto-refresh
              </label>
              <Button className="cd-lib-action" onPress={() => download(book.name, "md")}>
                Report .md
              </Button>
              <Button className="cd-lib-action" onPress={() => download(book.name, "pdf")}>
                Report .pdf
              </Button>
              <Button className="cd-lib-action" isDisabled={busy} onPress={() => remove(book.name)}>
                Delete scrapbook
              </Button>
            </div>

            {notice !== null ? (
              <p
                className="cd-lib-status"
                role="status"
                aria-live="polite"
                data-testid="reposcrap-notice"
              >
                {notice}
              </p>
            ) : null}
            {error !== null ? (
              <p className="cd-lib-error" role="alert">
                {error}
              </p>
            ) : null}
            {book.note !== undefined ? <p className="cd-lib-note">{book.note}</p> : null}
            {book.checked !== undefined ? (
              <p className="cd-lib-note">
                cargo check: {book.checked.pass} pass · {book.checked.fail} fail ·{" "}
                {book.checked.unverified} unverified — unverified is never a pass.
              </p>
            ) : null}
            {plan !== null ? <PlanRows plan={plan} /> : null}

            <div className="cd-lib-table-scroll" tabIndex={0} aria-label="Candidate rows">
              <table
                className="cd-lib-table"
                aria-label="Scrapbook candidates"
                aria-rowcount={detail?.candidates.length ?? 0}
                aria-colcount={7}
              >
                <caption className="cd-visually-hidden">
                  Candidates: id, kind, files and bytes, licence, extraction, build, context
                </caption>
                <thead>
                  <tr>
                    <th scope="col">Candidate</th>
                    <th scope="col">Kind</th>
                    <th scope="col">Size</th>
                    <th scope="col">Licence</th>
                    <th scope="col">Extraction</th>
                    <th scope="col">Build</th>
                    <th scope="col">Context</th>
                  </tr>
                </thead>
                <tbody>
                  {(detail?.candidates ?? []).map((candidate, index) => (
                    <tr className="cd-lib-row" key={candidate.id} aria-rowindex={index + 1}>
                      <td className="cd-lib-mono" title={candidate.hash ?? ""}>
                        {candidate.id}
                      </td>
                      <td>
                        {candidate.kind} · {candidate.language}
                      </td>
                      <td className="cd-lib-mono">
                        {candidate.files.toLocaleString()} · {formatReposcrapBytes(candidate.bytes)}
                      </td>
                      <td>{licenceLabel(candidate.licence)}</td>
                      <td>{extractionLabel(candidate)}</td>
                      <td>{buildStatusLabel(candidate.build.status)}</td>
                      <td>
                        <Button
                          className="cd-lib-action"
                          aria-label={`Context pack for ${candidate.id}`}
                          onPress={() => loadContext(book.name, candidate.id)}
                        >
                          Pack
                        </Button>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
            {detail !== null && detail.candidates.length === 0 ? (
              <p className="cd-muted">
                No candidates recorded yet: run <strong>Scan</strong> first.
              </p>
            ) : null}
            {detail !== null && detail.truncated ? (
              <p className="cd-lib-note">The candidate list was truncated by the scan cap.</p>
            ) : null}

            {contextPack !== null ? (
              <section className="cd-lib-repo-context" aria-label="Context pack">
                <h3 className="cd-lib-heading">
                  Context pack: {contextPack.id} ({contextPack.bytes} / {contextPack.max_bytes}{" "}
                  bytes{contextPack.truncated ? ", truncated" : ""})
                </h3>
                <pre className="cd-lib-context" data-testid="reposcrap-context">
                  {contextPack.markdown}
                </pre>
              </section>
            ) : null}

            <section className="cd-lib-toolbar" aria-label="Code search">
              <SearchField
                className="cd-lib-search"
                aria-label="Search catalogued code"
                value={query}
                onChange={setQuery}
              >
                <Input
                  className="cd-search-input"
                  placeholder="Search catalogued lines (FTS5, scan or regex)…"
                />
              </SearchField>
              <label className="cd-lib-field">
                <span>Extensions</span>
                <Input
                  className="cd-input"
                  value={ext}
                  onChange={(event) => {
                    setExt(event.currentTarget.value);
                  }}
                  placeholder="rs,py"
                />
              </label>
              <label className="cd-lib-field">
                <span>Mode</span>
                <select
                  className="cd-input"
                  aria-label="Search mode"
                  value={mode}
                  onChange={(event) => {
                    setMode(event.currentTarget.value);
                  }}
                >
                  <option value="fts">fts</option>
                  <option value="scan">scan (literal)</option>
                  <option value="regex">regex</option>
                </select>
              </label>
              <Button className="cd-lib-action" isDisabled={searching} onPress={search}>
                {searching ? "Searching…" : "Search"}
              </Button>
            </section>
            {found !== null ? (
              <div aria-live="polite" data-testid="reposcrap-search">
                <p className="cd-lib-count">
                  {found.count} hit(s) · {found.mode}
                  {found.fts5 ? " · fts5" : " · linear scan"}
                </p>
                <ul className="cd-lib-facet-list">
                  {found.results.map((hit) => (
                    <li key={`${hit.book}:${hit.candidate}:${hit.path}:${hit.line}`}>
                      <code className="cd-lib-mono">
                        {hit.book} · {hit.path}:{hit.line}
                      </code>{" "}
                      {hit.text}
                    </li>
                  ))}
                </ul>
              </div>
            ) : null}
          </>
        )}
      </div>
    </section>
  );
}
