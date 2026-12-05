import type { JSX } from "react";

/**
 * The empty-editor start panel. It is deliberately not a fake document: with no folder open, the
 * useful actions are the real ones (open a folder, Home, command palette). The engine state stays
 * visible as a small fact, not as developer prose.
 */
export function EmptyEditor(props: {
  engineState: string;
  onOpenWorkspace: () => void;
  onHome: () => void;
  onPalette: () => void;
}): JSX.Element {
  return (
    <section className="cd-editor cd-editor-placeholder" aria-label="Editor">
      <div className="cd-placeholder-card">
        <h1 className="cd-placeholder-title">codedon</h1>
        <p>No folder is open. Open one to browse files, run a terminal and use source control.</p>
        <div className="cd-placeholder-actions">
          <button type="button" className="cd-button cd-button-primary" onClick={props.onOpenWorkspace}>
            Open a folder…
          </button>
          <button type="button" className="cd-button" onClick={props.onHome}>
            Start page
          </button>
          <button type="button" className="cd-button" onClick={props.onPalette}>
            Command palette
          </button>
        </div>
        <p className="cd-muted">
          Engine: {props.engineState}. The start surface is also in the Home activity.
        </p>
      </div>
    </section>
  );
}
