import type { JSX } from "react";

/**
 * The empty-editor start panel. It is deliberately not a fake document: with no folder open, the
 * useful actions are the real ones (open a folder, Home, command palette). The engine state stays
 * visible as a small fact, not as developer prose.
 */
export function EmptyEditor(props: {
  engineState: string;
  hasWorkspace: boolean;
  onOpenWorkspace: () => void;
  onQuickOpen: () => void;
  onExplorer: () => void;
  onHome: () => void;
  onPalette: () => void;
}): JSX.Element {
  return (
    <section className="cd-editor cd-editor-placeholder" aria-label="Editor">
      <div className="cd-placeholder-card">
        <h1 className="cd-placeholder-title">codedon</h1>
        {props.hasWorkspace ? (
          <>
            <p>No file is open. Pick one from the Explorer, or use Quick Open.</p>
            <div className="cd-placeholder-actions">
              <button
                type="button"
                className="cd-button cd-button-primary"
                onClick={props.onQuickOpen}
              >
                Quick Open…
              </button>
              <button type="button" className="cd-button" onClick={props.onExplorer}>
                Browse files
              </button>
              <button type="button" className="cd-button" onClick={props.onPalette}>
                Command palette
              </button>
            </div>
          </>
        ) : (
          <>
            <p>
              No folder is open. Open one to browse files, run a terminal and use source control.
            </p>
            <div className="cd-placeholder-actions">
              <button
                type="button"
                className="cd-button cd-button-primary"
                onClick={props.onOpenWorkspace}
              >
                Open a folder…
              </button>
              <button type="button" className="cd-button" onClick={props.onHome}>
                Start page
              </button>
              <button type="button" className="cd-button" onClick={props.onPalette}>
                Command palette
              </button>
            </div>
          </>
        )}
        <p className="cd-muted">Engine: {props.engineState}.</p>
      </div>
    </section>
  );
}
