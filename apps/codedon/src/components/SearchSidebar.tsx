/**
 * The quick-open / search sidebar (step 8).
 *
 * Before the engine's content index is reachable from the shell, quick open works over the file tree
 * the shell already loaded — honestly labelled as such. The ranking is the step-8 view-model
 * (`rankPathCandidates`): the engine returns candidates only, because the two best Rust fuzzy
 * matchers are MPL-2.0 and banned (`deny.toml`), so ranking is TypeScript by decision (research E88).
 */
import type { JSX } from "react";
import { useMemo, useState } from "react";
import { SearchField, Input, ListBox, ListBoxItem } from "react-aria-components";

import { languageGuess, rankPathCandidates, type PathCandidate } from "../lib/model/indexLsp";
import type { TreeNode } from "../lib/model/tree";
import { useShellController, useShellState } from "./useShell";

interface Candidate extends PathCandidate {
  /** `workspace:path` — the same id the tree uses, so results are stable across workspaces. */
  id: string;
  workspace: string;
  name: string;
}

/** Flatten the loaded tree into quick-open candidates (name search, no engine round trip). */
export function quickOpenCandidates(roots: readonly TreeNode[]): Candidate[] {
  const out: Candidate[] = [];
  const walk = (nodes: readonly TreeNode[]): void => {
    for (const node of nodes) {
      if (node.kind === "file") {
        out.push({
          id: `${node.workspace}:${node.path}`,
          workspace: node.workspace,
          path: node.path,
          name: node.name,
          lang: languageGuess(node.path),
        });
      }
      walk(node.children);
    }
  };
  walk(roots);
  return out;
}

export function SearchSidebar(): JSX.Element {
  const state = useShellState();
  const controller = useShellController();
  const [query, setQuery] = useState("");

  const candidates = useMemo(() => quickOpenCandidates(state.tree.roots), [state.tree.roots]);
  // Rank on the display path; carry the id/workspace through by mapping the ranked paths back.
  const visible = useMemo(() => {
    const ranked = rankPathCandidates(
      query,
      candidates.map((candidate) => ({ path: candidate.path, lang: candidate.lang })),
      50,
    );
    const byPath = new Map(candidates.map((candidate) => [candidate.path, candidate]));
    return ranked
      .map((candidate) => byPath.get(candidate.path))
      .filter((candidate): candidate is Candidate => candidate !== undefined);
  }, [query, candidates]);
  const shown = query.trim().length === 0 ? candidates.slice(0, 20) : visible;

  return (
    <section className="cd-sidebar" aria-label="Search">
      <header className="cd-sidebar-header">
        <h2 className="cd-sidebar-title">Search</h2>
      </header>
      <SearchField
        className="cd-search-field"
        aria-label="Quick open by file name"
        value={query}
        onChange={setQuery}
      >
        <Input placeholder="File name…" className="cd-search-input" />
      </SearchField>
      <p className="cd-sidebar-note" data-testid="search-scope">
        File-name quick open over the loaded tree. Content and symbol search use the engine index
        (`/v1/search/*`).
      </p>
      {shown.length === 0 ? (
        <p className="cd-sidebar-note" data-testid="search-empty">
          {query.trim().length === 0
            ? "No files loaded yet."
            : `No file name matches “${query.trim()}”.`}
        </p>
      ) : (
        <ListBox
          aria-label="Matching files"
          className="cd-search-results"
          selectionMode="single"
          onAction={(key) => {
            const match = shown.find((candidate) => candidate.id === String(key));
            if (match === undefined) {
              return;
            }
            void controller.openFile(match.workspace, match.path);
          }}
        >
          {shown.map((candidate) => (
            <ListBoxItem
              key={candidate.id}
              id={candidate.id}
              textValue={candidate.name}
              className="cd-search-result"
            >
              <span className="cd-search-result-name">{candidate.name}</span>
              <span className="cd-search-result-path">{candidate.path}</span>
              <span className="cd-chip">{candidate.lang}</span>
            </ListBoxItem>
          ))}
        </ListBox>
      )}
    </section>
  );
}
