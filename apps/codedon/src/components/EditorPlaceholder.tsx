import type { JSX } from "react";
/**
 * The editor area. Step 6 has **no CodeMirror** (step 7 owns the editor): when a file is open, this
 * renders a read-only, honestly-labelled preview of the engine's `files_read` result; with no tab it
 * shows the step-7 placeholder. Nothing is editable and nothing pretends to be.
 */
import type { Tab } from "../lib/model/tabs";
import { useShellState } from "./useShell";

export function EditorPlaceholder({ tab }: { tab: Tab | null }): JSX.Element {
  const state = useShellState();
  const preview = state.preview;
  const isActive = tab !== null && preview.tabId === tab.id;

  if (tab === null) {
    return (
      <section className="cd-editor cd-editor-placeholder" aria-label="Editor">
        <div className="cd-placeholder-card">
          <h1 className="cd-placeholder-title">codedon</h1>
          <p>
            The editor you are looking at is a placeholder:{" "}
            <strong>CodeMirror 6 arrives in step 7</strong> (position mapping, save/conflict,
            large-file tiers).
          </p>
          <p className="cd-muted">
            What is real in this build: the engine connection (
            {state.engine.status?.state ?? "unknown"}), workspaces and file listings from{" "}
            <code>codedond</code>, the native menu, and the command palette.
          </p>
          <p className="cd-muted">
            Open a file from the Explorer to read it here. Opening it starts the explorer's real
            <code> files_read</code> request — the text below is the engine's bytes.
          </p>
        </div>
      </section>
    );
  }

  return (
    <section className="cd-editor" aria-label={`Editor: ${tab.title}`}>
      <div className="cd-editor-banner" role="note">
        <span className="cd-editor-banner-title">Read-only preview</span>
        <span className="cd-editor-banner-note">
          {tab.workspace} / {tab.path} · the editable surface (CodeMirror 6) arrives in step 7
        </span>
      </div>
      <div className="cd-scroll cd-preview" data-testid="file-preview">
        {!isActive || preview.status === "loading" ? (
          <p className="cd-muted">Reading {tab.path} from the engine…</p>
        ) : null}
        {isActive && preview.status === "error" ? (
          <p className="cd-error" role="alert">
            {preview.error}
          </p>
        ) : null}
        {isActive && preview.status === "loaded" ? (
          <>
            {preview.truncated ? (
              <p className="cd-note" role="note">
                The engine truncated this read at its cap; the preview is a prefix, not the file.
              </p>
            ) : null}
            <pre className="cd-preview-text">{preview.content}</pre>
          </>
        ) : null}
      </div>
    </section>
  );
}
