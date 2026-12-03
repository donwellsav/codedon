/**
 * The Library view (phase B1, the old `ide-library` capture's surface).
 *
 * A virtualized table over `/v1/library/entries` with the sidebar's three facet groups, the
 * server-side sort, the pager derived from the **observed** page size, a compare tray (≤3) and the
 * record view. Every number comes from the engine response: the facet counts are the filtered set's
 * counts, and nothing here re-tokenises the query — the matched terms are the server's `matched[]`.
 */
import type { JSX } from "react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { SearchField, Button, Input } from "react-aria-components";
import { useVirtualizer } from "@tanstack/react-virtual";

import type {
  LibraryEntryRow,
  LibraryFacets,
  LibrarySearchResponse,
  LibraryStatusResponse,
} from "../../lib/model/library";
import {
  COMPARE_FIELDS,
  compareRow,
  derivePager,
  highlightSegments,
  nextSort,
  toggleCompare,
} from "../../lib/model/library";
import { useCommandClient } from "../useShell";
import { LibraryExtras } from "./LibraryExtras";
import { RecordView } from "./RecordView";
import { RepoIndexPanel } from "./RepoIndexPanel";
import { ReposcrapPanel } from "./ReposcrapPanel";

const PAGE_SIZE = 100;

interface Filters {
  kind: string;
  category: string;
  build: string;
}

const NO_FILTERS: Filters = { kind: "", category: "", build: "" };

/** The four Library surfaces (phase B1b adds the two read-only ones; reposcrap adds Scrapbooks). */
type LibrarySurface = "catalogue" | "extras" | "repositories" | "scrapbooks";

function SurfaceNav({
  surface,
  onSelect,
}: {
  surface: LibrarySurface;
  onSelect: (surface: LibrarySurface) => void;
}): JSX.Element {
  const surfaces: { id: LibrarySurface; label: string }[] = [
    { id: "catalogue", label: "Catalogue" },
    { id: "extras", label: "Extras" },
    { id: "repositories", label: "Repositories" },
    { id: "scrapbooks", label: "Scrapbooks" },
  ];
  return (
    <nav className="cd-lib-surfaces" aria-label="Library surfaces">
      {surfaces.map((entry) => (
        <button
          key={entry.id}
          type="button"
          className="cd-lib-surface"
          aria-pressed={surface === entry.id}
          onClick={() => {
            onSelect(entry.id);
          }}
        >
          {entry.label}
        </button>
      ))}
    </nav>
  );
}

function facetGroup(
  label: string,
  facets: { value: string; count: number }[],
  active: string,
  onSelect: (value: string) => void,
  allCount: number,
): JSX.Element {
  return (
    <section className="cd-lib-facet" aria-label={label}>
      <h3 className="cd-lib-facet-title">{label}</h3>
      <ul className="cd-lib-facet-list">
        <li>
          <button
            type="button"
            className="cd-lib-facet-button"
            aria-pressed={active === ""}
            onClick={() => {
              onSelect("");
            }}
          >
            <span>All</span>
            <span className="cd-lib-facet-count">{allCount}</span>
          </button>
        </li>
        {facets.map((facet) => (
          <li key={facet.value}>
            <button
              type="button"
              className="cd-lib-facet-button"
              aria-pressed={active === facet.value}
              onClick={() => {
                onSelect(active === facet.value ? "" : facet.value);
              }}
            >
              <span>{facet.value || "uncategorised"}</span>
              <span className="cd-lib-facet-count">{facet.count}</span>
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}

function Highlighted({ text, matched }: { text: string; matched: string[] }): JSX.Element {
  return (
    <>
      {highlightSegments(text, matched).map((segment, index) =>
        segment.match ? (
          <mark key={index} className="cd-lib-mark">
            {segment.text}
          </mark>
        ) : (
          <span key={index}>{segment.text}</span>
        ),
      )}
    </>
  );
}

export function LibraryView(): JSX.Element {
  const client = useCommandClient();
  const [status, setStatus] = useState<LibraryStatusResponse | null>(null);
  const [statusError, setStatusError] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [filters, setFilters] = useState<Filters>(NO_FILTERS);
  const [sort, setSort] = useState("relevance");
  const [surface, setSurface] = useState<LibrarySurface>("catalogue");
  const [offset, setOffset] = useState(0);
  const [page, setPage] = useState<LibrarySearchResponse | null>(null);
  const [pageError, setPageError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [activeIndex, setActiveIndex] = useState(0);
  const [compare, setCompare] = useState<string[]>([]);
  const [openId, setOpenId] = useState<string | null>(null);
  const [verifyBusy, setVerifyBusy] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const searchRef = useRef<HTMLInputElement | null>(null);
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const requestId = useRef(0);

  useEffect(() => {
    let cancelled = false;
    void client
      .libraryStatus()
      .then((next) => {
        if (!cancelled) {
          setStatus(next);
        }
      })
      .catch((error: unknown) => {
        if (!cancelled) {
          setStatusError(String(error));
        }
      });
    return () => {
      cancelled = true;
    };
  }, [client]);

  const load = useCallback(
    (nextOffset: number) => {
      const id = requestId.current + 1;
      requestId.current = id;
      setLoading(true);
      setPageError(null);
      void client
        .librarySearch({
          q: query,
          kind: filters.kind,
          category: filters.category,
          build: filters.build,
          sort,
          offset: nextOffset,
          limit: PAGE_SIZE,
        })
        .then((next) => {
          if (requestId.current === id) {
            setPage(next);
            setActiveIndex(0);
            setLoading(false);
          }
        })
        .catch((error: unknown) => {
          if (requestId.current === id) {
            setPageError(String(error));
            setPage(null);
            setLoading(false);
          }
        });
    },
    [client, query, filters, sort],
  );

  useEffect(() => {
    load(offset);
  }, [load, offset]);

  // `/` focuses search, arrows move the row cursor, Enter opens, Space toggles compare, Esc clears.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent): void => {
      const target = event.target as HTMLElement | null;
      const typing =
        target !== null &&
        (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.isContentEditable);
      if (event.key === "/" && !typing) {
        event.preventDefault();
        searchRef.current?.focus();
        return;
      }
      if (typing) {
        return;
      }
      // A focused control owns Enter/Space: the surfaces nav and the toolbar buttons must not fall
      // through to the result-list keyboard loop.
      if (
        target !== null &&
        target.closest("button, a, input, textarea, select, [role='button']") !== null
      ) {
        return;
      }
      if (openId !== null) {
        return;
      }
      const rows = page?.entries ?? [];
      if (event.key === "ArrowDown") {
        event.preventDefault();
        setActiveIndex((index) => Math.min(index + 1, Math.max(rows.length - 1, 0)));
      } else if (event.key === "ArrowUp") {
        event.preventDefault();
        setActiveIndex((index) => Math.max(index - 1, 0));
      } else if (event.key === "Enter") {
        const row = rows[activeIndex];
        if (row !== undefined) {
          event.preventDefault();
          setOpenId(row.id);
        }
      } else if (event.key === " " || event.key === "Spacebar") {
        const row = rows[activeIndex];
        if (row !== undefined) {
          event.preventDefault();
          setCompare((selection) => toggleCompare(selection, row.id));
        }
      } else if (event.key === "Escape") {
        event.preventDefault();
        if (compare.length > 0) {
          setCompare([]);
        } else if (filters.kind !== "" || filters.category !== "" || filters.build !== "") {
          setFilters(NO_FILTERS);
        } else if (query !== "") {
          setQuery("");
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [page, activeIndex, compare, filters, query, openId]);

  const pager = page === null ? null : derivePager(page);
  const virtualizer = useVirtualizer({
    count: page?.entries.length ?? 0,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => 30,
    overscan: 10,
  });
  const virtualRows = virtualizer.getVirtualItems();
  const paddingTop = virtualRows.length > 0 ? (virtualRows[0]?.start ?? 0) : 0;
  const paddingBottom =
    virtualRows.length > 0
      ? virtualizer.getTotalSize() - (virtualRows[virtualRows.length - 1]?.end ?? 0)
      : 0;
  const compareRows = useMemo(() => {
    const rows = new Map((page?.entries ?? []).map((row) => [row.id, row]));
    return compare
      .map((id) => rows.get(id))
      .filter((row): row is LibraryEntryRow => row !== undefined)
      .map((row) => compareRow(row));
  }, [compare, page]);

  const runVerify = useCallback(() => {
    setVerifyBusy(true);
    setNotice(null);
    void client
      .libraryVerify()
      .then((report) => {
        setNotice(
          report.ok
            ? `Re-checked ${report.files} payload files in ${report.duration_ms} ms: no problems.`
            : `Re-checked ${report.files} payload files: ${report.problems.length} problem(s).`,
        );
      })
      .catch((error: unknown) => {
        setNotice(String(error));
      })
      .finally(() => {
        setVerifyBusy(false);
      });
  }, [client]);

  if (openId !== null) {
    return (
      <RecordView
        id={openId}
        onBack={() => {
          setOpenId(null);
          load(offset);
        }}
      />
    );
  }

  if (status !== null && !status.configured && surface === "catalogue") {
    return (
      <section className="cd-editor cd-library" aria-label="Library">
        <SurfaceNav surface={surface} onSelect={setSurface} />
        <div className="cd-lib-empty">
          <h1 className="cd-placeholder-title">Library</h1>
          <p>
            No library root is configured. The library is read in place from the old product's
            generated data — it is never imported or migrated.
          </p>
          <p className="cd-muted">{status.detail ?? ""}</p>
          <p className="cd-muted">
            Set <code>CODEDON_LIBRARY_ROOT</code> to the library checkout (or a copy of its data
            directory) and restart the engine. This empty state is the honest one: no fixture data
            is shown. Repository indexing does not need the library — open{" "}
            <strong>Repositories</strong> above.
          </p>
        </div>
      </section>
    );
  }

  const facets: LibraryFacets | null = page?.facets ?? null;
  const totalAll = facets === null ? 0 : facets.kinds.reduce((sum, facet) => sum + facet.count, 0);

  return (
    <section className="cd-editor cd-library" aria-label="Library">
      <SurfaceNav surface={surface} onSelect={setSurface} />
      {surface === "extras" ? <LibraryExtras /> : null}
      {surface === "repositories" ? <RepoIndexPanel /> : null}
      {surface === "scrapbooks" ? <ReposcrapPanel /> : null}
      {surface === "catalogue" ? (
        <div className="cd-lib-layout">
          <aside className="cd-lib-sidebar" aria-label="Library filters">
            <h2 className="cd-lib-heading">Library</h2>
            <p className="cd-lib-status" data-testid="library-status">
              {status?.entries
                ? `${status.entries.total} entries · ${status.entries.crates} crates · ${status.entries.parts} parts · ${status.entries.docs} docs`
                : "Loading the library…"}
            </p>
            {status?.licence ? (
              <p className="cd-lib-status cd-muted">
                {status.licence.backed} licence-backed · {status.licence.noassertion} NOASSERTION
              </p>
            ) : null}
            {statusError !== null ? <p className="cd-lib-error">{statusError}</p> : null}
            <SearchField
              className="cd-lib-search"
              aria-label="Search the library"
              value={query}
              onChange={(value) => {
                setQuery(value);
                setOffset(0);
              }}
            >
              <Input
                ref={searchRef}
                className="cd-search-input"
                placeholder="Search entries, titles, tags…"
                onKeyDown={(event) => {
                  if (event.key === "Escape") {
                    event.preventDefault();
                    event.currentTarget.blur();
                  }
                }}
              />
            </SearchField>
            {facets !== null ? (
              <>
                {facetGroup(
                  "Kind",
                  facets.kinds,
                  filters.kind,
                  (value) => {
                    setFilters((current) => ({ ...current, kind: value }));
                    setOffset(0);
                  },
                  totalAll,
                )}
                {facetGroup(
                  "Status",
                  facets.builds,
                  filters.build,
                  (value) => {
                    setFilters((current) => ({ ...current, build: value }));
                    setOffset(0);
                  },
                  totalAll,
                )}
                {facetGroup(
                  "Category",
                  facets.categories,
                  filters.category,
                  (value) => {
                    setFilters((current) => ({ ...current, category: value }));
                    setOffset(0);
                  },
                  totalAll,
                )}
              </>
            ) : null}
            <Button className="cd-lib-verify" onPress={runVerify} isDisabled={verifyBusy}>
              {verifyBusy ? "Re-hashing payload…" : "Verify payload"}
            </Button>
            {notice !== null ? <p className="cd-lib-status">{notice}</p> : null}
          </aside>

          <div className="cd-lib-main">
            <header className="cd-lib-toolbar">
              <p className="cd-lib-count" aria-live="polite" data-testid="library-count">
                {page === null ? "—" : `${pager?.first ?? 0}–${pager?.last ?? 0} of ${page.total}`}
                {loading ? " · loading" : ""}
              </p>
              <div className="cd-lib-toolbar-controls">
                <button
                  type="button"
                  className="cd-lib-sort"
                  aria-label={`Sort: ${sort}. Activate to change.`}
                  onClick={() => {
                    setSort(nextSort(sort));
                    setOffset(0);
                  }}
                >
                  Sort: {sort}
                </button>
                <div className="cd-lib-pager" role="group" aria-label="Pager">
                  <button
                    type="button"
                    className="cd-lib-pager-button"
                    aria-label="Previous page"
                    disabled={pager === null || !pager.canPrevious}
                    onClick={() => {
                      setOffset(Math.max(0, offset - (page?.returned ?? PAGE_SIZE)));
                    }}
                  >
                    ‹
                  </button>
                  <span aria-live="polite">
                    Page {pager?.page ?? 1} / {pager?.pages ?? 1}
                  </span>
                  <button
                    type="button"
                    className="cd-lib-pager-button"
                    aria-label="Next page"
                    disabled={pager === null || !pager.canNext}
                    onClick={() => {
                      setOffset(offset + (page?.returned ?? PAGE_SIZE));
                    }}
                  >
                    ›
                  </button>
                </div>
              </div>
            </header>

            {pageError !== null ? <p className="cd-lib-error">{pageError}</p> : null}

            <div className="cd-lib-table-scroll" ref={scrollRef}>
              <table
                className="cd-lib-table"
                aria-label="Library entries"
                aria-rowcount={page?.total ?? 0}
                aria-colcount={6}
              >
                <caption className="cd-visually-hidden">
                  Library entries: title, id, licence, build, files and lines
                </caption>
                <thead>
                  <tr>
                    <th scope="col">Entry</th>
                    <th scope="col">Id</th>
                    <th scope="col">Licence</th>
                    <th scope="col">Build</th>
                    <th scope="col">Size</th>
                    <th scope="col">Compare</th>
                  </tr>
                </thead>
                <tbody>
                  {paddingTop > 0 ? (
                    <tr aria-hidden="true" style={{ height: paddingTop }}>
                      <td colSpan={6} />
                    </tr>
                  ) : null}
                  {virtualRows.map((virtualRow) => {
                    const row = page?.entries[virtualRow.index];
                    if (row === undefined) {
                      return null;
                    }
                    const index = virtualRow.index;
                    const selected = compare.includes(row.id);
                    return (
                      <tr
                        key={row.id}
                        className={`cd-lib-row${index === activeIndex ? " cd-lib-row-active" : ""}${selected ? " cd-lib-row-selected" : ""}`}
                        aria-rowindex={index + 1}
                        aria-selected={index === activeIndex}
                        onMouseEnter={() => {
                          setActiveIndex(index);
                        }}
                        onClick={() => {
                          setActiveIndex(index);
                        }}
                        onDoubleClick={() => {
                          setOpenId(row.id);
                        }}
                      >
                        <td>
                          <button
                            type="button"
                            className="cd-lib-open"
                            aria-label={`Open ${row.title}`}
                            onClick={(event) => {
                              event.stopPropagation();
                              setOpenId(row.id);
                            }}
                          >
                            <Highlighted text={row.title} matched={row.matched} />
                          </button>
                          <span className="cd-lib-summary">
                            <Highlighted text={row.summary} matched={row.matched} />
                          </span>
                        </td>
                        <td className="cd-lib-mono">{row.id}</td>
                        <td>{row.license}</td>
                        <td>
                          <span
                            className={`cd-lib-build cd-lib-build-${row.build.replace("n/a", "na")}`}
                          >
                            {row.build}
                          </span>
                          {row.build_checked_at ? (
                            <span className="cd-lib-muted">
                              {" "}
                              · {row.build_checked_at.slice(0, 10)}
                            </span>
                          ) : null}
                        </td>
                        <td className="cd-lib-mono">
                          {row.file_count} files · {row.lines.toLocaleString()} lines
                        </td>
                        <td>
                          <input
                            type="checkbox"
                            aria-label={`Compare ${row.id}`}
                            checked={selected}
                            onChange={() => {
                              setCompare((selection) => toggleCompare(selection, row.id));
                            }}
                          />
                        </td>
                      </tr>
                    );
                  })}
                  {paddingBottom > 0 ? (
                    <tr aria-hidden="true" style={{ height: paddingBottom }}>
                      <td colSpan={6} />
                    </tr>
                  ) : null}
                </tbody>
              </table>
              {page !== null && page.entries.length === 0 ? (
                <p className="cd-lib-empty-row">No entries match this query.</p>
              ) : null}
            </div>

            {compareRows.length > 0 ? (
              <section className="cd-lib-compare" aria-label="Compare tray">
                <header className="cd-lib-compare-header">
                  <h2>Compare ({compareRows.length}/3)</h2>
                  <Button className="cd-lib-compare-clear" onPress={() => setCompare([])}>
                    Clear
                  </Button>
                </header>
                <table className="cd-lib-compare-table">
                  <caption className="cd-visually-hidden">
                    Compare the selected records on licence, build, size, closure, evidence and
                    category
                  </caption>
                  <thead>
                    <tr>
                      <th scope="col">Field</th>
                      {compareRows.map((row) => (
                        <th scope="col" key={row.id}>
                          {row.title}
                        </th>
                      ))}
                    </tr>
                  </thead>
                  <tbody>
                    {COMPARE_FIELDS.map((field) => (
                      <tr key={field.key}>
                        <th scope="row">{field.label}</th>
                        {compareRows.map((row) => (
                          <td key={row.id}>{row[field.key]}</td>
                        ))}
                      </tr>
                    ))}
                  </tbody>
                </table>
              </section>
            ) : null}
          </div>
        </div>
      ) : null}
    </section>
  );
}
