/**
 * The receipts list (phase B2; the old `ide-receipts` capture): filter chips with real server
 * counts, a search field, a selection list and the detail inspector next to it.
 *
 * Every count, row and status is the engine's `/v1/receipts` response. There is no client-side
 * verdict code: the status chip counts come from `counts`, and the row badge maps only the exact
 * lowercase engine state (an unknown state renders raw and muted).
 */
import type { JSX } from "react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Button,
  Input,
  ListBox,
  ListBoxItem,
  SearchField,
  ToggleButton,
  ToggleButtonGroup,
} from "react-aria-components";

import {
  attachmentLabel,
  coverageShort,
  filterChips,
  isDraft,
  signingLabel,
  statusOf,
} from "../../lib/receipts/view";
import type {
  ReceiptDocumentView,
  ReceiptListResponse,
  ReceiptSummary,
} from "../../lib/receipts/types";
import { useCommandClient } from "../useShell";
import { ReceiptDetail } from "./ReceiptDetail";

const EMPTY: ReceiptListResponse = {
  receipts: [],
  unreadable: 0,
  counts: {
    all: 0,
    verified: 0,
    partial: 0,
    unverified: 0,
    contradicted: 0,
    unassessable: 0,
    draft: 0,
  },
};

export function ReceiptsView(): JSX.Element {
  const client = useCommandClient();
  const [list, setList] = useState<ReceiptListResponse>(EMPTY);
  const [status, setStatus] = useState<string>("");
  const [search, setSearch] = useState<string>("");
  const [selected, setSelected] = useState<string | null>(null);
  const [detail, setDetail] = useState<ReceiptDocumentView | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [searchInput, setSearchInput] = useState("");
  const searchRef = useRef<HTMLDivElement | null>(null);

  const load = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const response = await client.receiptList({
        ...(status ? { status } : {}),
        ...(search ? { search } : {}),
      });
      setList(response);
      if (selected !== null && !response.receipts.some((summary) => summary.id === selected)) {
        setSelected(null);
        setDetail(null);
      }
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setLoading(false);
    }
  }, [client, status, search, selected]);

  useEffect(() => {
    void load();
  }, [load]);

  const open = useCallback(
    async (id: string) => {
      setSelected(id);
      setDetail(null);
      try {
        setDetail(await client.receiptGet(id));
      } catch (failure) {
        setError(failure instanceof Error ? failure.message : String(failure));
      }
    },
    [client],
  );

  useEffect(() => {
    function onKeyDown(event: KeyboardEvent): void {
      const target = event.target as HTMLElement | null;
      const typing = target instanceof HTMLInputElement || target instanceof HTMLTextAreaElement;
      if (event.key === "/" && !typing) {
        event.preventDefault();
        const input = searchRef.current?.querySelector("input");
        input?.focus();
      }
    }
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
    };
  }, []);

  const chips = useMemo(() => filterChips(list.counts), [list.counts]);
  const selectedSummary = list.receipts.find((summary) => summary.id === selected) ?? null;

  return (
    <div className="cd-rcpt-view">
      <section className="cd-rcpt-list-pane" aria-label="Receipts">
        <header className="cd-rcpt-list-head">
          <h1 className="cd-rcpt-title">Receipts</h1>
          <p className="cd-muted">
            Derived, never authored. A receipt without a current re-check is never shown as
            verified.
          </p>
        </header>

        <div className="cd-rcpt-filters">
          <div className="cd-rcpt-search" ref={searchRef}>
            <SearchField
              aria-label="Search receipts"
              value={searchInput}
              onChange={setSearchInput}
              onSubmit={() => setSearch(searchInput)}
              onClear={() => {
                setSearchInput("");
                setSearch("");
              }}
              className="cd-rcpt-searchfield"
            >
              <Input className="cd-input" />
            </SearchField>
            <Button
              className="cd-button"
              onPress={() => setSearch(searchInput)}
              aria-label="Apply search"
            >
              Search
            </Button>
          </div>
          <ToggleButtonGroup
            aria-label="Filter by verdict"
            selectionMode="single"
            selectedKeys={status ? [status] : []}
            onSelectionChange={(keys) => {
              const next = [...keys][0];
              setStatus(typeof next === "string" ? next : "");
            }}
            className="cd-rcpt-chips"
          >
            {chips.map((chip) => (
              <ToggleButton
                key={chip.id || "all"}
                id={chip.id}
                className="cd-rcpt-chip"
                aria-label={`${chip.label} ${chip.count}`}
              >
                {chip.label} <span className="cd-rcpt-chip-count">{chip.count}</span>
              </ToggleButton>
            ))}
          </ToggleButtonGroup>
        </div>

        {list.unreadable > 0 ? (
          <p className="cd-rcpt-note" role="note">
            {list.unreadable} unreadable receipt file(s) were counted, not shown as receipts.
          </p>
        ) : null}
        {error ? (
          <p className="cd-rcpt-error" role="alert">
            {error}
          </p>
        ) : null}
        {loading ? (
          <p className="cd-muted" role="status">
            Loading receipts…
          </p>
        ) : null}

        {!loading && list.receipts.length === 0 ? (
          <EmptyState />
        ) : (
          <ListBox
            aria-label="Receipts"
            selectionMode="single"
            selectedKeys={selected ? [selected] : []}
            onSelectionChange={(keys) => {
              const next = [...keys][0];
              if (typeof next === "string") {
                void open(next);
              }
            }}
            className="cd-rcpt-list"
          >
            {list.receipts.map((summary) => (
              <ListBoxItem
                key={summary.id}
                id={summary.id}
                textValue={`${summary.claim} ${summary.verdict}`}
                className="cd-rcpt-row"
              >
                <ReceiptRow summary={summary} />
              </ListBoxItem>
            ))}
          </ListBox>
        )}
      </section>

      <ReceiptDetail
        client={client}
        summary={selectedSummary}
        detail={detail}
        onReload={async () => {
          await load();
          if (selected) {
            setDetail(await client.receiptGet(selected));
          }
        }}
      />
    </div>
  );
}

function ReceiptRow({ summary }: { summary: ReceiptSummary }): JSX.Element {
  const status = statusOf(summary);
  return (
    <div className="cd-rcpt-row-body">
      <div className="cd-rcpt-row-main">
        <span className={`cd-rcpt-badge cd-rcpt-tone-${status.tone}`} data-tone={status.tone}>
          <span aria-hidden="true">{status.icon}</span> {status.word}
        </span>
        <span className="cd-rcpt-row-claim">
          {summary.claim}
          <span className="cd-muted"> — {summary.intent}</span>
        </span>
      </div>
      <div className="cd-rcpt-row-meta cd-muted">
        <span>{summary.claim_kind}</span>
        <span>{summary.commit ? summary.commit.slice(0, 8) : "worktree"}</span>
        <span>{summary.created_at}</span>
        <span>{summary.workspace_name ?? "unknown workspace"}</span>
        <span>{summary.evidence_count} evidence</span>
        <span>{coverageShort(summary.coverage)}</span>
        {isDraft(summary) ? <span>no evidence collected</span> : null}
        {summary.signing.signed ? <span>🔏 {signingLabel(summary.signing)}</span> : null}
        {summary.attachment.attached ? <span>⌗ {attachmentLabel(summary.attachment)}</span> : null}
        {summary.recheck ? (
          <span>
            {summary.recheck.state === "current"
              ? "re-checked"
              : `${summary.recheck.drifted_paths} drifted path(s)`}
          </span>
        ) : (
          <span>not re-checked</span>
        )}
      </div>
    </div>
  );
}

function EmptyState(): JSX.Element {
  return (
    <section className="cd-rcpt-empty-state" aria-label="No receipts">
      <h2>No receipts yet</h2>
      <p>
        A receipt records a claim, the evidence that was collected, and a derived verdict. A receipt
        without evidence is <strong>unverified</strong>, not passed.
      </p>
      <p className="cd-muted">
        Create one from the CLI: <code>codedond receipt …</code> (or dispatch one from the engine).
      </p>
      <Button className="cd-button" isDisabled>
        Verify workspace (open a trusted workspace first)
      </Button>
    </section>
  );
}
