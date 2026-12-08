/**
 * The Search activity (phase B8.4): three engine surfaces, the include/case filters and
 * replace-in-files with a preview before it writes.
 *
 * The sidebar is a view over the engine's index, not a second searcher: content queries go to
 * `search_content` (SQLite FTS5), symbols to `search_symbols` and files to `search_paths` (ranked in
 * TypeScript because the two best Rust fuzzy matchers are MPL-2.0 and banned, research E88).
 *
 * **Parity note.** FTS5 has no regex syntax, so the content mode offers terms + phrase/all/any and an
 * include glob — the same semantics the old product's box used. The *replace* panel does support a
 * regex (the engine's `files_replace` route) and says so.
 *
 * Nothing is claimed that the engine did not answer: quote the empty result, the truncation flag and
 * the counts. Filters live behind one disclosure so results stay next to the query.
 */
import type { JSX } from "react";
import { useMemo, useState } from "react";
import {
  Button,
  Checkbox,
  Input,
  Label,
  ListBox,
  ListBoxItem,
  SearchField,
  TextField,
} from "react-aria-components";

import { useCommandClient, useShellController, useShellDispatch, useShellState } from "./useShell";
import {
  CONTENT_MODES,
  DEFAULT_REPLACE_FIELDS,
  DEFAULT_SEARCH_FIELDS,
  MAX_CONTEXT_LINES,
  SEARCH_MODES,
  SEARCH_MODE_LABELS,
  contentRequest,
  contentRows,
  pathQuery,
  replaceRequest,
  replaceSummary,
  resultCountLine,
  searchSummary,
  symbolQuery,
  type ContentMode,
  type ReplaceFields,
  type SearchFields,
  type SearchMode,
} from "../lib/model/search";
import { languageGuess, rankPathCandidates } from "../lib/model/indexLsp";

interface ContentState {
  files: number;
  matches: number;
  truncated: boolean;
  durationMs: number;
  rows: ReturnType<typeof contentRows>;
}

export function SearchSidebar(): JSX.Element {
  const state = useShellState();
  const controller = useShellController();
  const dispatch = useShellDispatch();
  const client = useCommandClient();
  const [fields, setFields] = useState<SearchFields>({ ...DEFAULT_SEARCH_FIELDS });
  const [content, setContent] = useState<ContentState | null>(null);
  const [symbols, setSymbols] = useState<{
    hits: number;
    truncated: boolean;
    durationMs: number;
    rows: Array<{
      path: string;
      name: string;
      kind: string;
      container: string | null;
      line: number;
    }>;
  } | null>(null);
  const [paths, setPaths] = useState<{
    hits: number;
    truncated: boolean;
    durationMs: number;
    rows: Array<{ path: string; lang: string }>;
  } | null>(null);
  const [status, setStatus] = useState<"idle" | "loading" | "loaded" | "error">("idle");
  const [error, setError] = useState<string | null>(null);
  const [replace, setReplace] = useState<ReplaceFields>({ ...DEFAULT_REPLACE_FIELDS });
  const [replaceOpen, setReplaceOpen] = useState(false);
  const [preview, setPreview] = useState<Awaited<ReturnType<typeof client.filesReplace>> | null>(
    null,
  );
  const [replaceBusy, setReplaceBusy] = useState(false);
  const [replaceError, setReplaceError] = useState<string | null>(null);
  const workspace = state.activeWorkspace ?? state.workspaces.items[0]?.id ?? null;
  const activeFilters = [
    fields.include.trim().length > 0,
    fields.exclude.trim().length > 0,
    fields.caseSensitive,
    fields.regex,
    fields.contentMode !== "all",
    fields.contextLines > 0,
  ].filter(Boolean).length;

  const set = <K extends keyof SearchFields>(key: K, value: SearchFields[K]): void => {
    setFields((previous) => ({ ...previous, [key]: value }));
  };

  const run = async (): Promise<void> => {
    if (workspace === null) {
      setError("Open a workspace first.");
      setStatus("error");
      return;
    }
    if (fields.query.trim().length === 0) {
      setError("Enter a query.");
      setStatus("error");
      return;
    }
    setStatus("loading");
    setError(null);
    try {
      if (fields.mode === "content") {
        const response = await client.searchContent(contentRequest(workspace, fields));
        void Number(response.duration_ms);
        setContent({
          files: response.hits.length,
          matches: Number(response.total_hits),
          truncated: response.truncated,
          durationMs: Number(response.duration_ms),
          rows: contentRows(response.hits),
        });
      } else if (fields.mode === "symbols") {
        const response = await client.searchSymbols(symbolQuery(workspace, fields));
        void Number(response.duration_ms);
        setSymbols({
          hits: response.hits.length,
          truncated: response.truncated,
          durationMs: Number(response.duration_ms),
          rows: response.hits.map((hit) => ({
            path: hit.path,
            name: hit.name,
            kind: hit.kind,
            container: hit.container ?? null,
            line: hit.line,
          })),
        });
      } else {
        const response = await client.searchPaths(pathQuery(workspace, fields));
        const started = performance.now();
        const rows = rankPathCandidates(
          fields.query,
          response.candidates.map((candidate) => ({
            path: candidate.path,
            lang: candidate.lang || languageGuess(candidate.path),
          })),
          response.candidates.length,
        );
        const durationMs = Math.max(1, Math.round(performance.now() - started));
        void durationMs;
        setPaths({ hits: rows.length, truncated: response.truncated, durationMs, rows });
      }
      setStatus("loaded");
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
      setStatus("error");
    }
  };

  const previewReplace = async (): Promise<void> => {
    if (workspace === null) {
      setReplaceError("Open a workspace first.");
      return;
    }
    if (replace.find.trim().length === 0) {
      setReplaceError("Enter the text to find.");
      return;
    }
    setReplaceBusy(true);
    setReplaceError(null);
    try {
      setPreview(await client.filesReplace(replaceRequest(workspace, replace, false)));
    } catch (failure) {
      setReplaceError(failure instanceof Error ? failure.message : String(failure));
      setPreview(null);
    } finally {
      setReplaceBusy(false);
    }
  };

  const applyReplace = async (): Promise<void> => {
    if (workspace === null) {
      return;
    }
    setReplaceBusy(true);
    setReplaceError(null);
    try {
      const applied = await client.filesReplace(replaceRequest(workspace, replace, true));
      dispatch({
        type: "announce",
        text: `Replaced ${applied.total_matches} match(es) in ${applied.files_changed} file(s).`,
      });
      setPreview(applied);
      await controller.refreshWorkspaces();
    } catch (failure) {
      setReplaceError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setReplaceBusy(false);
    }
  };

  const currentSummary = useMemo(
    () =>
      fields.mode === "content"
        ? searchSummary(
            "content",
            content === null
              ? null
              : {
                  files: content.files,
                  matches: content.matches,
                  truncated: content.truncated,
                  durationMs: content.durationMs,
                },
            { regex: fields.regex },
          )
        : fields.mode === "symbols"
          ? searchSummary(
              "symbols",
              symbols === null
                ? null
                : {
                    hits: symbols.hits,
                    truncated: symbols.truncated,
                    durationMs: symbols.durationMs,
                  },
            )
          : searchSummary(
              "paths",
              paths === null
                ? null
                : { hits: paths.hits, truncated: paths.truncated, durationMs: paths.durationMs },
            ),
    [fields.mode, fields.regex, content, symbols, paths],
  );

  return (
    <section className="cd-sidebar" aria-label="Search">
      <header className="cd-sidebar-header">
        <h2 className="cd-sidebar-title">Search</h2>
      </header>

      <div className="cd-mode-tabs" role="tablist" aria-label="Search mode">
        {SEARCH_MODES.map((mode) => (
          <button
            key={mode}
            type="button"
            role="tab"
            aria-selected={fields.mode === mode}
            className={fields.mode === mode ? "cd-mode-tab is-active" : "cd-mode-tab"}
            onClick={() => {
              set("mode", mode as SearchMode);
              setContent(null);
              setSymbols(null);
              setPaths(null);
              setStatus("idle");
            }}
          >
            {SEARCH_MODE_LABELS[mode]}
          </button>
        ))}
      </div>

      <SearchField
        className="cd-search-field"
        aria-label={fields.mode === "content" ? "Search file contents" : "Search"}
        value={fields.query}
        onChange={(value) => set("query", value)}
        onSubmit={() => {
          void run();
        }}
      >
        <Input
          placeholder={
            fields.mode === "content"
              ? "Search contents…"
              : fields.mode === "symbols"
                ? "Symbol name…"
                : "File path…"
          }
          className="cd-search-input"
        />
      </SearchField>

      <div className="cd-search-submit">
        <Button
          className="cd-button cd-button-primary"
          isDisabled={status === "loading"}
          onPress={() => void run()}
        >
          Search
        </Button>
      </div>

      <details className="cd-search-filters">
        <summary className="cd-search-filters-summary">
          Filters{activeFilters === 0 ? "" : ` (${activeFilters})`}
        </summary>
        {fields.mode === "content" ? (
          <TextField
            className="cd-field"
            value={fields.include}
            onChange={(value) => set("include", value)}
          >
            <Label className="cd-field-label">Include glob</Label>
            <Input className="cd-input" placeholder="src/**/*.rs" />
          </TextField>
        ) : null}

        {fields.mode === "content" || fields.mode === "paths" ? (
          <TextField
            className="cd-field"
            value={fields.exclude}
            onChange={(value) => set("exclude", value)}
          >
            <Label className="cd-field-label">Exclude glob</Label>
            <Input className="cd-input" placeholder="target/**" />
          </TextField>
        ) : null}

        <div className="cd-search-toggles" role="group" aria-label="Search options">
          <label className="cd-checkbox-row">
            <Checkbox
              isSelected={fields.caseSensitive}
              onChange={(value) => set("caseSensitive", value)}
            >
              Match case
            </Checkbox>
          </label>
          {fields.mode === "content" ? (
            <label className="cd-checkbox-row">
              <Checkbox isSelected={fields.regex} onChange={(value) => set("regex", value)}>
                Regular expression
              </Checkbox>
            </label>
          ) : null}
          {fields.mode === "content" && !fields.regex ? (
            <div className="cd-mode-tabs" role="radiogroup" aria-label="Term mode">
              {CONTENT_MODES.map((mode) => (
                <button
                  key={mode}
                  type="button"
                  role="radio"
                  aria-checked={fields.contentMode === mode}
                  className={fields.contentMode === mode ? "cd-mode-tab is-active" : "cd-mode-tab"}
                  onClick={() => set("contentMode", mode as ContentMode)}
                >
                  {mode}
                </button>
              ))}
            </div>
          ) : null}
          {fields.mode === "content" ? (
            <label className="cd-checkbox-row">
              <span className="cd-field-label">Context lines</span>
              <input
                className="cd-input cd-input-short"
                type="number"
                min={0}
                max={MAX_CONTEXT_LINES}
                aria-label="Context lines"
                value={String(fields.contextLines)}
                onChange={(event) => {
                  const parsed = Number(event.target.value);
                  set(
                    "contextLines",
                    Number.isFinite(parsed)
                      ? Math.max(0, Math.min(MAX_CONTEXT_LINES, Math.round(parsed)))
                      : 0,
                  );
                }}
              />
            </label>
          ) : null}
        </div>
      </details>

      {fields.mode === "content" && content !== null ? (
        <p className="cd-sidebar-note" data-testid="search-result-count">
          {resultCountLine(content.files, content.matches)}
          {content.truncated ? " · capped" : ""}
        </p>
      ) : null}
      {currentSummary === "" ? null : (
        <p className="cd-sidebar-note" data-testid="search-summary">
          {currentSummary}
        </p>
      )}
      {error !== null ? (
        <p className="cd-error" role="alert">
          {error}
        </p>
      ) : null}

      {fields.mode === "content" && content !== null ? (
        content.rows.length === 0 ? (
          <p className="cd-sidebar-note" data-testid="search-empty">
            No content matches.
          </p>
        ) : (
          <ListBox
            aria-label="Content matches"
            className="cd-search-results"
            selectionMode="single"
            onAction={(key) => {
              const row = content.rows.find((candidate) => candidate.path === String(key));
              const snippet = row?.snippets[0];
              if (row === undefined || workspace === null) {
                return;
              }
              void controller.openFileAt(
                workspace,
                row.path,
                snippet?.line ?? 1,
                (snippet?.columnUtf16 ?? 0) + 1,
              );
            }}
          >
            {content.rows.map((row) => (
              <ListBoxItem
                key={row.path}
                id={row.path}
                textValue={`${row.path} ${row.matches ?? ""}`}
                className="cd-search-result"
              >
                <span className="cd-search-result-path">
                  {row.path}
                  {row.matches === null ? "" : ` · ${row.matches} match(es)`}
                </span>
                {row.snippets.map((snippet) => (
                  <span
                    key={`${row.path}:${snippet.line}`}
                    className="cd-search-snippet"
                    data-testid="search-snippet"
                  >
                    {snippet.contextBefore.map((line, index) => (
                      <span key={`before-${index}`} className="cd-search-context-line">
                        <span aria-hidden="true">
                          {snippet.line - snippet.contextBefore.length + index}:{" "}
                        </span>
                        {line}
                      </span>
                    ))}
                    <span className="cd-search-match-line">
                      <span aria-hidden="true">{snippet.line}: </span>
                      {snippet.preview}
                    </span>
                    {snippet.contextAfter.map((line, index) => (
                      <span key={`after-${index}`} className="cd-search-context-line">
                        <span aria-hidden="true">{snippet.line + index + 1}: </span>
                        {line}
                      </span>
                    ))}
                  </span>
                ))}
                <span className="cd-chip">{row.lang}</span>
              </ListBoxItem>
            ))}
          </ListBox>
        )
      ) : null}

      {fields.mode === "symbols" && symbols !== null ? (
        symbols.rows.length === 0 ? (
          <p className="cd-sidebar-note" data-testid="search-empty">
            No symbol matches.
          </p>
        ) : (
          <ListBox
            aria-label="Symbol matches"
            className="cd-search-results"
            selectionMode="single"
            onAction={(key) => {
              const row = symbols.rows.find(
                (candidate) => `${candidate.path}:${candidate.name}` === String(key),
              );
              if (row === undefined || workspace === null) {
                return;
              }
              void controller.openFileAt(workspace, row.path, row.line, 1);
            }}
          >
            {symbols.rows.map((row) => (
              <ListBoxItem
                key={`${row.path}:${row.name}`}
                id={`${row.path}:${row.name}`}
                textValue={row.name}
                className="cd-search-result"
              >
                <span className="cd-search-result-name">{row.name}</span>
                <span className="cd-chip">{row.kind}</span>
                <span className="cd-search-result-path">
                  {row.path}:{row.line}
                </span>
                {row.container === null ? null : (
                  <span className="cd-search-result-path">in {row.container}</span>
                )}
              </ListBoxItem>
            ))}
          </ListBox>
        )
      ) : null}

      {fields.mode === "paths" && paths !== null ? (
        paths.rows.length === 0 ? (
          <p className="cd-sidebar-note" data-testid="search-empty">
            No file matches.
          </p>
        ) : (
          <ListBox
            aria-label="File matches"
            className="cd-search-results"
            selectionMode="single"
            onAction={(key) => {
              if (workspace === null) {
                return;
              }
              void controller.openFile(workspace, String(key));
            }}
          >
            {paths.rows.map((row) => (
              <ListBoxItem
                key={row.path}
                id={row.path}
                textValue={row.path}
                className="cd-search-result"
              >
                <span className="cd-search-result-path">{row.path}</span>
                <span className="cd-chip">{row.lang}</span>
              </ListBoxItem>
            ))}
          </ListBox>
        )
      ) : null}

      {fields.mode === "content" ? (
        <section className="cd-replace" aria-label="Replace in files">
          <Button
            className="cd-button"
            aria-expanded={replaceOpen}
            onPress={() => setReplaceOpen(!replaceOpen)}
          >
            {replaceOpen ? "Hide replace" : "Replace in files…"}
          </Button>
          {replaceOpen ? (
            <>
              <p className="cd-sidebar-note">
                A regex replacement uses Rust&apos;s <code>$1</code> syntax. Preview first; Apply
                writes the previewed matches.
              </p>
              <TextField
                className="cd-field"
                value={replace.find}
                onChange={(value) => setReplace((previous) => ({ ...previous, find: value }))}
              >
                <Label className="cd-field-label">Find</Label>
                <Input className="cd-input" />
              </TextField>
              <TextField
                className="cd-field"
                value={replace.replace}
                onChange={(value) => setReplace((previous) => ({ ...previous, replace: value }))}
              >
                <Label className="cd-field-label">Replace with</Label>
                <Input className="cd-input" />
              </TextField>
              <TextField
                className="cd-field"
                value={replace.include}
                onChange={(value) => setReplace((previous) => ({ ...previous, include: value }))}
              >
                <Label className="cd-field-label">Include glob</Label>
                <Input className="cd-input" placeholder="src/**/*.rs" />
              </TextField>
              <div className="cd-search-toggles" role="group" aria-label="Replace options">
                <label className="cd-checkbox-row">
                  <Checkbox
                    isSelected={replace.regex}
                    onChange={(value) => setReplace((previous) => ({ ...previous, regex: value }))}
                  >
                    Regular expression
                  </Checkbox>
                </label>
                <label className="cd-checkbox-row">
                  <Checkbox
                    isSelected={replace.caseSensitive}
                    onChange={(value) =>
                      setReplace((previous) => ({ ...previous, caseSensitive: value }))
                    }
                  >
                    Match case
                  </Checkbox>
                </label>
              </div>
              <div className="cd-dialog-actions">
                <Button
                  className="cd-button"
                  isDisabled={replaceBusy}
                  onPress={() => void previewReplace()}
                >
                  Preview
                </Button>
                <Button
                  className="cd-button"
                  isDisabled={replaceBusy || preview === null || preview.total_matches === 0}
                  onPress={() => void applyReplace()}
                >
                  Apply
                </Button>
              </div>
              <p className="cd-sidebar-note" data-testid="replace-summary">
                {replaceSummary(preview)}
              </p>
              {replaceError !== null ? (
                <p className="cd-error" role="alert">
                  {replaceError}
                </p>
              ) : null}
              {preview === null ? null : (
                <ul className="cd-replace-files" aria-label="Replace preview files">
                  {preview.files.map((file) => (
                    <li key={file.path}>
                      <span className="cd-search-result-path">{file.path}</span>{" "}
                      <span className="cd-chip">{file.matches} match(es)</span>
                      {file.changed ? null : <span className="cd-chip">unchanged</span>}
                    </li>
                  ))}
                  {preview.skipped.map((file) => (
                    <li key={file.path} className="cd-muted">
                      skipped {file.path} ({file.reason})
                    </li>
                  ))}
                </ul>
              )}
            </>
          ) : null}
        </section>
      ) : null}
    </section>
  );
}
