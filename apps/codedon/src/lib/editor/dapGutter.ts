/**
 * The editor's debugger decoration layer (phase B4): the breakpoint gutter and the stopped line.
 *
 * The CM6 gutter container is `aria-hidden="true"` by design (verified in `@codemirror/view`'s
 * `gutter.ts`), so it is **not** the accessible control. The keyboard path is `F9` and the
 * assistive-technology path is the breakpoint table in the Debug dock; a toggle also dispatches
 * `EditorView.announce`, which is the same pattern the step-7 editor uses.
 *
 * The module is a small bus: the Debug dock publishes the breakpoint/stopped state, the editor
 * registers its live views, and a click/keyboard toggle calls back into the dock, which owns the
 * engine call (`POST /v1/dap/sessions/{id}/breakpoints`) — the editor never mutates the set.
 */
import { RangeSet, StateEffect, StateField, type Extension, type Range } from "@codemirror/state";
import { Decoration, EditorView, GutterMarker, gutter } from "@codemirror/view";

/** The breakpoint marker tone the gutter paints (verified = filled, unverified = hollow, disabled = faint). */
export type DapBreakpointTone = "verified" | "unverified" | "disabled" | "stale";

/** One file's debugger state as the editor needs it. */
export interface DapFileState {
  /** 1-based line → tone. */
  lines: Record<number, DapBreakpointTone>;
  /** The stopped line (1-based), when this file holds the stop. */
  stoppedLine: number | null;
}

/** The full map, keyed by workspace-relative path. */
export type DapDecorationMap = Record<string, DapFileState>;

const EMPTY: DapDecorationMap = {};

/** Replace the decoration map (Dispatched by the Debug dock). */
export const setDapDecorations = StateEffect.define<DapDecorationMap>();

const dapField = StateField.define<DapDecorationMap>({
  create: () => EMPTY,
  update(value, transaction) {
    for (const effect of transaction.effects) {
      if (effect.is(setDapDecorations)) {
        return effect.value;
      }
    }
    return value;
  },
});

/** A gutter marker: the class carries the tone and the dot is text, never colour alone. */
class BreakpointMarker extends GutterMarker {
  override elementClass = "cm-dap-breakpoint";
  constructor(readonly tone: DapBreakpointTone) {
    super();
  }
  override toDOM(view: EditorView): Node {
    const dot = view.dom.ownerDocument.createElement("span");
    dot.className = `cm-dap-breakpoint-dot cm-dap-${this.tone}`;
    dot.textContent = "●";
    dot.setAttribute("aria-hidden", "true");
    return dot;
  }
}

const MARKERS: Record<DapBreakpointTone, BreakpointMarker> = {
  verified: new BreakpointMarker("verified"),
  unverified: new BreakpointMarker("unverified"),
  disabled: new BreakpointMarker("disabled"),
  stale: new BreakpointMarker("stale"),
};

/** The live views, so the dock can dispatch to all of them and F9 can find the focused one. */
const liveViews = new Set<EditorView>();
let focusedView: EditorView | null = null;

/** A toggle callback supplied by the Debug dock (path, 1-based line). */
let toggleHandler: ((path: string, line: number) => void) | null = null;

/** Set the callback that performs the engine breakpoint mutation. */
export function setDapToggleHandler(handler: ((path: string, line: number) => void) | null): void {
  toggleHandler = handler;
}

/** Register a view so the decoration bus can reach it. */
export function registerDapView(view: EditorView): void {
  liveViews.add(view);
  view.dispatch({ effects: setDapDecorations.of(current) });
}

/** Forget a disposed view. */
export function unregisterDapView(view: EditorView): void {
  liveViews.delete(view);
  if (focusedView === view) {
    focusedView = null;
  }
}

/** Mark the view that currently has focus (the editor calls this from its focus handler). */
export function setFocusedDapView(view: EditorView): void {
  focusedView = view;
}

/** The last published map (so a newly mounted view is decorated immediately). */
let current: DapDecorationMap = EMPTY;

/** Publish the breakpoint/stopped state to every live editor view. */
export function publishDapDecorations(map: DapDecorationMap): void {
  current = map;
  for (const view of liveViews) {
    view.dispatch({ effects: setDapDecorations.of(map) });
  }
}

/** The state a file's editor should show (empty when nothing is known). */
export function fileState(map: DapDecorationMap, path: string): DapFileState {
  return map[path] ?? { lines: {}, stoppedLine: null };
}

/** The pure marker layout for a file: sorted (line, marker) pairs. */
export function markerPairs(state: DapFileState): Array<{ line: number; tone: DapBreakpointTone }> {
  return Object.entries(state.lines)
    .map(([line, tone]) => ({ line: Number(line), tone }))
    .filter((pair) => Number.isInteger(pair.line) && pair.line > 0)
    .sort((left, right) => left.line - right.line);
}

/** Build the editor extension for one file (path captured for the marker lookup). */
export function dapGutterExtension(path: string): Extension {
  const markerSet = (view: EditorView): RangeSet<GutterMarker> => {
    const state = fileState(view.state.field(dapField), path);
    const ranges: Array<Range<GutterMarker>> = [];
    for (const pair of markerPairs(state)) {
      if (pair.line <= view.state.doc.lines) {
        ranges.push(MARKERS[pair.tone].range(view.state.doc.line(pair.line).from));
      }
    }
    return RangeSet.of(ranges, true);
  };
  const stoppedDecorations = EditorView.decorations.compute([dapField], (state) => {
    const file = fileState(state.field(dapField), path);
    if (file.stoppedLine === null || file.stoppedLine > state.doc.lines) {
      return Decoration.none;
    }
    const line = state.doc.line(file.stoppedLine);
    return Decoration.set([Decoration.line({ class: "cm-dap-stopped" }).range(line.from)]);
  });
  return [
    dapField,
    gutter({
      class: "cm-dap-breakpoints",
      markers: markerSet,
      initialSpacer: () => MARKERS.unverified,
      domEventHandlers: {
        mousedown: (view, line) => {
          const number = view.state.doc.lineAt(line.from).number;
          toggleHandler?.(path, number);
          return true;
        },
      },
    }),
    stoppedDecorations,
  ];
}

/**
 * Toggle a breakpoint at the focused editor's cursor line (`F9`).
 *
 * Returns false when no editor has focus (the dock then does nothing, never guesses a file/line).
 */
export function toggleBreakpointAtCursor(): boolean {
  const view = focusedView;
  if (view === null) {
    return false;
  }
  const line = view.state.doc.lineAt(view.state.selection.main.head).number;
  const path = (view.dom.dataset.dapPath ?? "") as string;
  if (path === "") {
    return false;
  }
  toggleHandler?.(path, line);
  return true;
}

/** Announce a breakpoint toggle to assistive technology (the gutter itself is aria-hidden). */
export function announceDap(message: string): void {
  const view = focusedView ?? [...liveViews][0];
  if (view === null || view === undefined) {
    return;
  }
  view.dispatch({ effects: EditorView.announce.of(message) });
}

/** True when some editor has focus (the dock uses this to decide whether F9 applies). */
export function hasFocusedDapView(): boolean {
  return focusedView !== null;
}
