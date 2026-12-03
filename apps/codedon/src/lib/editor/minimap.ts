/**
 * First-party CodeMirror 6 minimap (research `remaining-alternatives.md` §2).
 *
 * The recorded B8.6 reason for dropping the minimap was the *dependency*: the only maintained CM6
 * package (`@replit/codemirror-minimap` 0.5.2, last release 2023-12-12) adds a second render loop
 * and a canvas dependency. This module is the smallest first-party version that removes both
 * objections: no package, no focus surface (`aria-hidden` decoration — the line-number gutter,
 * outline and Problems panel remain the accessible overview), and **one** coalesced
 * `requestAnimationFrame` per visible redraw.
 *
 * Shape:
 *
 * - a `ViewPlugin` owns one `<canvas class="cm-minimap">` appended to the editor root and
 *   absolutely positioned on the pane's right edge; the scroller gets a matching inline-end margin
 *   (`cd-minimap-on`) so the column never covers text;
 * - the base overview is cached in an offscreen canvas. Doc edits mark it dirty and rebuild it after
 *   a short burst debounce (so a 50k-line document's rebuild never lands inside the keystroke→paint
 *   budget the editor perf gate measures); viewport scrolling only composites the cached base plus
 *   the viewport rectangle and stays O(1);
 * - the projection is one pass over the document's lines: for a viewport-height-bound document the
 *   non-whitespace **runs** (token-ish blocks) are painted at their indent; above that, each pixel
 *   row aggregates its share of lines into an indent→extent block (the 50k-line case);
 * - click/drag maps the pointer's y to a line (fraction of the document) and dispatches the
 *   selection + a `scrollIntoView`, so the minimap scrolls *and* selects without owning keyboard
 *   focus;
 * - theme changes arrive through the shell's documented `codedon:theme` event (AppShell) and
 *   `prefers-color-scheme`, and repaint from the design tokens (`--text-muted`, `--accent`);
 * - documents above `MINIMAP_MAX_CHARS` (2 MiB of UTF-16 text) or `MINIMAP_MAX_LINES` disable
 *   themselves with a typed reason instead of pretending a squashed painting is an overview. The
 *   Settings row names the 2 MB limit.
 *
 * No external dependency: canvas 2D + `ViewPlugin` + `requestAnimationFrame` only.
 */

import type { Line, Text } from "@codemirror/state";
import { EditorView, ViewPlugin, type ViewUpdate } from "@codemirror/view";

/** The minimap column width in CSS pixels (the canvas still measures `clientWidth`). */
export const MINIMAP_WIDTH = 72;

/** Above this many UTF-16 code units the minimap disables itself (`document_too_large`). */
export const MINIMAP_MAX_CHARS = 2 * 1024 * 1024;

/** Above this many lines a pathological one-character-per-line file also disables it. */
export const MINIMAP_MAX_LINES = 150_000;

/** Documents at or below this line count paint token-ish runs when a line gets its own pixel row. */
export const MINIMAP_DETAIL_LINES = 4_000;

/** Coalesce a typing burst's (expensive) base rebuild; the viewport overlay still tracks each frame. */
export const MINIMAP_DOC_DEBOUNCE_MS = 120;

/** The narrowest/ widest column scale (a very short document still uses a readable width). */
const MINIMAP_MIN_COLUMNS = 32;
const MINIMAP_MAX_COLUMNS = 240;

/** Token runs painted per line are capped (a minified line must not become thousands of rects). */
const MINIMAP_MAX_RUNS = 32;

/** The tallest a line is allowed to become in the per-line projection (a short file is a strip). */
const MINIMAP_MAX_LINE_HEIGHT = 4;

/** Why the minimap is not painting. */
export type MinimapDisabledReason = "document_too_large" | "too_many_lines";

/** One line's drawing projection. */
export interface LineShape {
  /** Leading-whitespace width in columns (tabs expand to the next tab stop). */
  indent: number;
  /** End column of the last non-whitespace character (exclusive; `indent` for a blank line). */
  end: number;
  /** Non-whitespace runs as `[start, end)` column pairs; empty unless detail runs were requested. */
  runs: Array<[number, number]>;
}

/** One aggregated pixel row of the large-document painting. */
export interface Bucket {
  /** First non-blank indent column in the row, `0` when the row holds only blank lines. */
  min: number;
  /** Last non-blank column in the row, `0` when the row holds only blank lines. */
  max: number;
}

/**
 * Project one document line into columns.
 *
 * Trailing whitespace is not part of the overview (it would paint a solid right edge), a blank line
 * has `end === indent === 0`, and a tab advances to the next `tabSize` stop exactly like the editor.
 * Every returned number is a **column**, not a character index: a tab inside the line would
 * otherwise shift the painted runs away from where the editor draws them.
 */
export function lineShape(text: string, tabSize: number, withRuns = true): LineShape {
  const size = Math.max(1, Math.trunc(tabSize));
  let column = 0;
  let index = 0;
  while (index < text.length) {
    const code = text.charCodeAt(index);
    if (code === 32) {
      column += 1;
    } else if (code === 9) {
      column += size - (column % size);
    } else {
      break;
    }
    index += 1;
  }
  const indent = column;
  const inkStart = index;
  // Pass 1: the last ink column (`end`); blank lines and trailing whitespace stay at `indent`.
  let end = indent;
  for (; index < text.length; index += 1) {
    const code = text.charCodeAt(index);
    if (code !== 32 && code !== 9) {
      end = column + 1;
    }
    column += code === 9 ? size - (column % size) : 1;
  }
  if (!withRuns) {
    return { indent, end, runs: NO_RUNS };
  }
  // Pass 2: the non-whitespace runs, capped so a minified line is still a handful of blocks.
  const runs: Array<[number, number]> = [];
  let runStart = -1;
  column = indent;
  for (let cursor = inkStart; cursor < text.length; cursor += 1) {
    const code = text.charCodeAt(cursor);
    const separator = code === 32 || code === 9;
    if (separator) {
      if (runStart >= 0) {
        runs.push([runStart, column]);
        runStart = -1;
        if (runs.length >= MINIMAP_MAX_RUNS) {
          // One extent for the rest of the line: the tail is still a block, not thousands of rects.
          if (end > column) {
            runs.push([column, end]);
          }
          return { indent, end, runs };
        }
      }
    } else if (runStart < 0) {
      runStart = column;
    }
    column += code === 9 ? size - (column % size) : 1;
  }
  if (runStart >= 0) {
    runs.push([runStart, end]);
  }
  return { indent, end, runs };
}

/**
 * Aggregate the document's line shapes into `rowCount` pixel rows.
 *
 * Row ownership is `floor(index * rowCount / lineCount)`, so every line contributes to exactly one
 * row and a row that holds only blank lines projects to `{min: 0, max: 0}` (nothing painted). A
 * single-line document and a document that ends with a newline (the trailing empty line) are the
 * two boundary cases the unit tests pin.
 */
export function projectLineBuckets(
  shapes: ReadonlyArray<Pick<LineShape, "indent" | "end">>,
  rowCount: number,
): Bucket[] {
  const rows = Math.max(1, Math.trunc(rowCount));
  const buckets: Bucket[] = Array.from({ length: rows }, () => ({ min: 0, max: 0 }));
  if (shapes.length === 0) {
    return buckets;
  }
  const occupied = new Array<boolean>(rows).fill(false);
  for (let index = 0; index < shapes.length; index += 1) {
    const shape = shapes[index]!;
    if (shape.end <= shape.indent) {
      continue;
    }
    const row = Math.min(rows - 1, Math.floor((index * rows) / shapes.length));
    const bucket = buckets[row]!;
    if (!occupied[row]) {
      bucket.min = shape.indent;
      bucket.max = shape.end;
      occupied[row] = true;
    } else {
      bucket.min = Math.min(bucket.min, shape.indent);
      bucket.max = Math.max(bucket.max, shape.end);
    }
  }
  return buckets;
}

/** The typed reason the minimap is off, or `null` while it is painting. */
export function minimapDisabledReason(doc: {
  length: number;
  lines: number;
}): MinimapDisabledReason | null {
  if (doc.length > MINIMAP_MAX_CHARS) {
    return "document_too_large";
  }
  if (doc.lines > MINIMAP_MAX_LINES) {
    return "too_many_lines";
  }
  return null;
}

/** The palette the canvas paints with, read from the design tokens via the canvas' own styles. */
interface MinimapPalette {
  ink: string;
  accent: string;
}

/** The shared empty run list (a large-document shape never allocates per-line run arrays). */
const NO_RUNS: Array<[number, number]> = [];

/** The observable state of one minimap (tests and the perf harness read this). */
export interface MinimapInfo {
  readonly canvas: HTMLCanvasElement;
  /** The document line count the base was last rebuilt from. */
  readonly lines: number;
  /** Pixel rows the base was last projected into. */
  readonly rows: number;
  /** Every visible-canvas redraw (one per coalesced frame while dirty). */
  readonly draws: number;
  /** Wall time of the last redraw in milliseconds (base rebuild included when it ran). */
  readonly lastDrawMs: number;
  /** Viewport rectangle in minimap pixels. */
  readonly viewportTop: number;
  readonly viewportHeight: number;
  readonly disabledReason: MinimapDisabledReason | null;
  /** How many times the cached base was rebuilt (doc/resize/theme). */
  readonly basePaints: number;
}

/** The minimap view plugin class (exported so tests can inspect one live instance). */
export class MinimapPlugin implements MinimapInfo {
  readonly canvas: HTMLCanvasElement;

  private readonly view: EditorView;
  /** The editor's owner document/window (`src/lib/**` must not touch the DOM globals, lint rule). */
  private readonly doc: Document;
  private readonly win: Window;
  private readonly base: HTMLCanvasElement;
  private readonly baseContext: CanvasRenderingContext2D;
  private readonly context: CanvasRenderingContext2D;
  private readonly themeListener: () => void;
  private readonly schemeQuery: MediaQueryList | null;
  private resizeObserver: ResizeObserver | null = null;
  private frame = 0;
  private docTimer: ReturnType<typeof setTimeout> | null = null;
  private destroyed = false;
  private baseDirty = true;
  private paletteCache: MinimapPalette | null = null;
  private cssWidth = MINIMAP_WIDTH;
  private cssHeight = 0;
  private dpr = 1;
  /** The CSS box is read once and on ResizeObserver callbacks, never inside a keystroke frame. */
  private sizeDirty = true;
  /** The document strip's painted height; equal to the canvas except for a short per-line document. */
  private trackHeight = 0;
  private dragAnchor: number | null = null;
  private dragPointer: number | null = null;

  lines = 0;
  rows = 0;
  draws = 0;
  lastDrawMs = 0;
  viewportTop = 0;
  viewportHeight = 0;
  disabledReason: MinimapDisabledReason | null = null;
  basePaints = 0;

  constructor(view: EditorView) {
    this.view = view;
    // The DOM boundary: an editor's own document/window, never the restricted globals.
    this.doc = view.dom.ownerDocument;
    this.win = this.doc.defaultView ?? (globalThis as unknown as Window);
    this.canvas = this.doc.createElement("canvas");
    this.canvas.className = "cm-minimap";
    this.canvas.setAttribute("role", "presentation");
    this.canvas.setAttribute("aria-hidden", "true");
    this.canvas.dataset.testid = "editor-minimap";
    this.canvas.title = "Document minimap";
    view.dom.append(this.canvas);

    this.base = this.doc.createElement("canvas");
    const context = this.canvas.getContext("2d");
    const baseContext = this.base.getContext("2d");
    // A canvas without a 2D context (a locked-down host) still leaves the gesture surface usable;
    // the plugin paints nothing rather than throwing.
    if (context === null || baseContext === null) {
      this.context = null as unknown as CanvasRenderingContext2D;
      this.baseContext = null as unknown as CanvasRenderingContext2D;
    } else {
      this.context = context;
      this.baseContext = baseContext;
    }

    this.canvas.addEventListener("pointerdown", this.onPointerDown);
    this.canvas.addEventListener("pointermove", this.onPointerMove);
    this.canvas.addEventListener("pointerup", this.onPointerUp);
    this.canvas.addEventListener("pointercancel", this.onPointerUp);
    // Scrolling is the one interaction that must track at frame rate; a passive listener keeps the
    // overlay in step without making the editor's own scroll path wait for the minimap.
    this.view.scrollDOM.addEventListener("scroll", this.onScroll, { passive: true });

    // The shell publishes every resolved theme change on this documented event (`AppShell.tsx`).
    this.themeListener = () => {
      this.paletteCache = null;
      this.baseDirty = true;
      this.schedule();
    };
    const win = this.win;
    win.addEventListener("codedon:theme", this.themeListener);
    this.schemeQuery =
      typeof win.matchMedia === "function" ? win.matchMedia("(prefers-color-scheme: dark)") : null;
    this.schemeQuery?.addEventListener("change", this.themeListener);

    if (typeof ResizeObserver !== "undefined") {
      this.resizeObserver = new ResizeObserver(() => {
        this.sizeDirty = true;
        this.baseDirty = true;
        this.schedule();
      });
      this.resizeObserver.observe(view.dom);
    }

    this.refreshDisabled();
    this.schedule();
  }

  update(update: ViewUpdate): void {
    if (this.destroyed) {
      return;
    }
    if (update.docChanged) {
      this.refreshDisabled();
      this.baseDirty = true;
      // A burst of keystrokes must not rebuild the 50k-line base inside the editor's paint
      // budget, and the visible redraw must not sit in that budget either: the overlay catches up
      // 120 ms after the burst (or on the next scroll frame, which is cheap). The only work on the
      // keystroke path is two flags and one timer reset.
      if (this.docTimer !== null) {
        clearTimeout(this.docTimer);
      }
      this.docTimer = setTimeout(() => {
        this.docTimer = null;
        this.schedule();
      }, MINIMAP_DOC_DEBOUNCE_MS);
      return;
    }
    if (update.viewportChanged || update.geometryChanged) {
      this.schedule();
    }
  }

  destroy(): void {
    this.destroyed = true;
    if (this.frame !== 0) {
      cancelAnimationFrame(this.frame);
      this.frame = 0;
    }
    if (this.docTimer !== null) {
      clearTimeout(this.docTimer);
      this.docTimer = null;
    }
    this.win.removeEventListener("codedon:theme", this.themeListener);
    this.schemeQuery?.removeEventListener("change", this.themeListener);
    this.resizeObserver?.disconnect();
    this.resizeObserver = null;
    this.canvas.removeEventListener("pointerdown", this.onPointerDown);
    this.canvas.removeEventListener("pointermove", this.onPointerMove);
    this.canvas.removeEventListener("pointerup", this.onPointerUp);
    this.canvas.removeEventListener("pointercancel", this.onPointerUp);
    this.view.scrollDOM.removeEventListener("scroll", this.onScroll);
    this.view.scrollDOM.style.marginInlineEnd = "";
    this.canvas.remove();
  }

  /** The current observable state (a fresh object snapshot). */
  info(): MinimapInfo {
    return {
      canvas: this.canvas,
      lines: this.lines,
      rows: this.rows,
      draws: this.draws,
      lastDrawMs: this.lastDrawMs,
      viewportTop: this.viewportTop,
      viewportHeight: this.viewportHeight,
      disabledReason: this.disabledReason,
      basePaints: this.basePaints,
    };
  }

  /** The document line under a pointer event's y, clamped to the document. */
  lineAt(event: { clientY: number }): Line {
    const rect = this.canvas.getBoundingClientRect();
    const fraction =
      rect.height > 0 ? Math.min(1, Math.max(0, (event.clientY - rect.top) / rect.height)) : 0;
    const lines = this.view.state.doc.lines;
    const number = Math.min(lines, Math.max(1, Math.floor(fraction * lines) + 1));
    return this.view.state.doc.line(number);
  }

  private readonly onScroll = (): void => {
    this.schedule();
  };

  private readonly onPointerDown = (event: PointerEvent): void => {
    if (event.button !== 0 && event.pointerType !== "touch") {
      return;
    }
    event.preventDefault();
    const line = this.lineAt(event);
    this.dragAnchor = line.from;
    this.dragPointer = event.pointerId;
    this.selectTo(line.from, line.from, true);
    try {
      this.canvas.setPointerCapture(event.pointerId);
    } catch {
      // Pointer capture is a nicety; the drag still works while the pointer stays over the canvas.
    }
    this.schedule();
  };

  private readonly onPointerMove = (event: PointerEvent): void => {
    if (
      this.dragAnchor === null ||
      (this.dragPointer !== null && this.dragPointer !== event.pointerId)
    ) {
      return;
    }
    event.preventDefault();
    const line = this.lineAt(event);
    this.selectTo(this.dragAnchor, line.from, true);
    this.schedule();
  };

  private readonly onPointerUp = (event: PointerEvent): void => {
    if (this.dragPointer !== null && this.dragPointer !== event.pointerId) {
      return;
    }
    this.dragAnchor = null;
    this.dragPointer = null;
    if (this.canvas.hasPointerCapture?.(event.pointerId) === true) {
      try {
        this.canvas.releasePointerCapture(event.pointerId);
      } catch {
        // Already released by the browser.
      }
    }
  };

  /** Dispatch a selection from `anchor` to `head` and center the head line in the viewport. */
  private selectTo(anchor: number, head: number, focus: boolean): void {
    const length = this.view.state.doc.length;
    const from = Math.min(length, Math.max(0, anchor));
    const to = Math.min(length, Math.max(0, head));
    this.view.dispatch({
      selection: { anchor: from, head: to },
      effects: EditorView.scrollIntoView(to, { y: "center" }),
      userEvent: "select.pointer",
    });
    if (focus) {
      this.view.focus();
    }
  }

  private refreshDisabled(): void {
    const reason = minimapDisabledReason(this.view.state.doc);
    if (reason === this.disabledReason) {
      return;
    }
    this.disabledReason = reason;
    // The canvas is `hidden` while disabled, so its CSS box must be measured again on either edge.
    this.sizeDirty = true;
    if (reason === null) {
      this.canvas.hidden = false;
      delete this.view.dom.dataset.minimapDisabled;
      this.baseDirty = true;
      this.view.scrollDOM.style.marginInlineEnd = `${
        this.canvas.offsetWidth || this.cssWidth || MINIMAP_WIDTH
      }px`;
    } else {
      this.canvas.hidden = true;
      this.view.dom.dataset.minimapDisabled = reason;
      this.canvas.dataset.disabledReason = reason;
      this.view.scrollDOM.style.marginInlineEnd = "";
    }
  }

  private schedule(): void {
    if (this.destroyed || this.frame !== 0 || this.context === null) {
      return;
    }
    this.frame = requestAnimationFrame(() => {
      this.frame = 0;
      this.draw();
    });
  }

  private draw(): void {
    if (this.destroyed || this.context === null) {
      return;
    }
    const started = performance.now();
    this.syncSize();
    if (this.baseDirty) {
      this.rebuildBase();
      this.baseDirty = false;
    }
    const context = this.context;
    const dpr = this.dpr;
    const width = this.cssWidth;
    context.setTransform(1, 0, 0, 1, 0, 0);
    context.clearRect(0, 0, this.canvas.width, this.canvas.height);
    if (this.disabledReason === null) {
      context.drawImage(this.base, 0, 0);
      context.setTransform(dpr, 0, 0, dpr, 0, 0);
      this.readViewport();
      this.paintViewport(context, width);
    }
    this.draws += 1;
    this.lastDrawMs = performance.now() - started;
    this.publish();
  }

  /** Match the backing store to the CSS box (device-pixel-ratio aware); a change dirties the base. */
  private syncSize(): void {
    // The box is measured once and after a ResizeObserver callback — never on a keystroke frame
    // (a `clientWidth` read flushes layout and the editor's keystroke→paint budget is 16 ms).
    if (!this.sizeDirty && this.cssHeight > 0) {
      return;
    }
    const dpr = this.win.devicePixelRatio > 0 ? this.win.devicePixelRatio : 1;
    const width = this.canvas.clientWidth > 0 ? this.canvas.clientWidth : MINIMAP_WIDTH;
    const height = this.canvas.clientHeight > 0 ? this.canvas.clientHeight : 0;
    this.sizeDirty = false;
    if (width === this.cssWidth && height === this.cssHeight && dpr === this.dpr) {
      return;
    }
    this.dpr = dpr;
    this.cssWidth = width;
    this.cssHeight = height;
    const pixelWidth = Math.max(1, Math.round(width * dpr));
    const pixelHeight = Math.max(1, Math.round(height * dpr));
    this.canvas.width = pixelWidth;
    this.canvas.height = pixelHeight;
    this.base.width = pixelWidth;
    this.base.height = pixelHeight;
    // The scroller reserves the same column the canvas occupies, so the overview never covers
    // text. An inline margin is used instead of an editor-root class because CodeMirror owns the
    // root `class` attribute (its editorAttributes facet rewrites it) while it never touches the
    // scroller's margin. `offsetWidth` includes the column's 1 px token border; `clientWidth` is the
    // drawing box. A disabled minimap holds no column.
    this.view.scrollDOM.style.marginInlineEnd =
      this.disabledReason === null ? `${this.canvas.offsetWidth || width}px` : "";
    this.baseDirty = true;
  }

  private palette(): MinimapPalette {
    if (this.paletteCache !== null) {
      return this.paletteCache;
    }
    const style = this.win.getComputedStyle(this.canvas);
    const ink = style.color !== "" ? style.color : "currentColor";
    const accent = style.getPropertyValue("--cd-minimap-accent").trim();
    this.paletteCache = { ink, accent: accent === "" ? ink : accent };
    return this.paletteCache;
  }

  /** One pass over the document's lines into the offscreen base (the 50k-line work). */
  private rebuildBase(): void {
    const doc = this.view.state.doc;
    const width = this.cssWidth;
    const height = this.cssHeight;
    if (width <= 0 || height <= 0 || this.baseContext === null) {
      return;
    }
    const context = this.baseContext;
    context.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
    context.clearRect(0, 0, width, height);
    const palette = this.palette();
    context.fillStyle = palette.ink;
    context.globalAlpha = 0.6;

    const lineCount = doc.lines;
    this.lines = lineCount;
    const rowCount = Math.max(1, Math.min(Math.trunc(height), lineCount));
    this.rows = rowCount;
    const detail = lineCount <= MINIMAP_DETAIL_LINES && lineCount <= rowCount;
    const shapes = this.projectShapes(doc, detail);
    let maxColumn = 0;
    for (const shape of shapes) {
      if (shape.end > maxColumn) {
        maxColumn = shape.end;
      }
    }
    const columns = Math.max(
      MINIMAP_MIN_COLUMNS,
      Math.min(MINIMAP_MAX_COLUMNS, Math.max(maxColumn, MINIMAP_MIN_COLUMNS)),
    );
    const columnWidth = width / columns;

    if (detail) {
      // A short file is a strip at the top, not a few giant bars: a line never grows past a few
      // pixels, so the overview keeps the same visual density as a long document.
      const rowHeight = Math.max(1, Math.min(MINIMAP_MAX_LINE_HEIGHT, height / lineCount));
      this.trackHeight = Math.min(height, lineCount * rowHeight);
      for (let index = 0; index < shapes.length; index += 1) {
        const shape = shapes[index]!;
        if (shape.end <= shape.indent) {
          continue;
        }
        const y = index * rowHeight;
        if (shape.runs.length === 0) {
          context.fillRect(
            shape.indent * columnWidth,
            y,
            Math.max(1, (shape.end - shape.indent) * columnWidth),
            rowHeight,
          );
          continue;
        }
        for (const [start, end] of shape.runs) {
          context.fillRect(
            start * columnWidth,
            y,
            Math.max(1, (end - start) * columnWidth),
            rowHeight,
          );
        }
      }
    } else {
      this.trackHeight = height;
      const buckets = projectLineBuckets(shapes, rowCount);
      const rowHeight = Math.max(1, height / rowCount);
      for (let row = 0; row < buckets.length; row += 1) {
        const bucket = buckets[row]!;
        if (bucket.max <= bucket.min) {
          continue;
        }
        context.fillRect(
          bucket.min * columnWidth,
          row * rowHeight,
          Math.max(1, (bucket.max - bucket.min) * columnWidth),
          rowHeight,
        );
      }
    }
    context.globalAlpha = 1;
    this.basePaints += 1;
  }

  /** Read the document into line shapes (runs only for the detail-sized document). */
  private projectShapes(doc: Text, detail: boolean): LineShape[] {
    const shapes: LineShape[] = [];
    const tabSize = this.view.state.tabSize;
    for (const text of doc.iterLines()) {
      shapes.push(lineShape(text, tabSize, detail));
    }
    return shapes;
  }

  /**
   * Read the scroller's viewport rectangle into minimap pixels.
   *
   * Deliberately no `scrollHeight`/`clientHeight` read here: both can flush layout, and this runs in
   * the frame after a keystroke. `EditorView.contentHeight` is the codebase's measured content
   * height (updated during CodeMirror's own measure phase), `scrollTop` is a scroll offset, and the
   * canvas height is the editor viewport height cached from the ResizeObserver.
   */
  private readViewport(): void {
    const contentHeight = this.view.contentHeight;
    const track = this.trackHeight > 0 ? this.trackHeight : this.cssHeight;
    if (contentHeight <= 0 || track <= 0) {
      this.viewportTop = 0;
      this.viewportHeight = 0;
      return;
    }
    const top = Math.min(Math.max(0, this.view.scrollDOM.scrollTop), contentHeight);
    // Nothing to scroll: no viewport rectangle (a full-height tint over a short document would be
    // noise, and the capture of a small file should read as the file, not as a selected column).
    if (contentHeight <= this.cssHeight + 1) {
      this.viewportTop = 0;
      this.viewportHeight = 0;
      return;
    }
    this.viewportTop = (top / contentHeight) * track;
    this.viewportHeight = Math.max(2, Math.min(track, (this.cssHeight / contentHeight) * track));
    if (this.viewportTop + this.viewportHeight > track) {
      this.viewportTop = Math.max(0, track - this.viewportHeight);
    }
  }

  private paintViewport(context: CanvasRenderingContext2D, width: number): void {
    if (this.viewportHeight <= 0) {
      return;
    }
    const palette = this.palette();
    context.globalAlpha = 0.16;
    context.fillStyle = palette.accent;
    context.fillRect(0, this.viewportTop, width, this.viewportHeight);
    context.globalAlpha = 0.55;
    context.fillRect(0, this.viewportTop, width, 1);
    context.fillRect(0, this.viewportTop + Math.max(0, this.viewportHeight - 1), width, 1);
    context.globalAlpha = 1;
  }

  /** Publish the typed facts on the canvas and (only under the perf harness) on `window`. */
  private publish(): void {
    this.canvas.dataset.lines = String(this.lines);
    this.canvas.dataset.rows = String(this.rows);
    this.canvas.dataset.draws = String(this.draws);
    this.canvas.dataset.viewportTop = this.viewportTop.toFixed(2);
    this.canvas.dataset.viewportHeight = this.viewportHeight.toFixed(2);
    if (this.disabledReason === null) {
      delete this.canvas.dataset.disabledReason;
    } else {
      this.canvas.dataset.disabledReason = this.disabledReason;
    }
    const scope = globalThis as unknown as {
      __CODEDON_PERF__?: unknown;
      __CODEDON_MINIMAP__?: MinimapInfo;
    };
    if (scope.__CODEDON_PERF__ !== undefined) {
      scope.__CODEDON_MINIMAP__ = this.info();
    }
  }
}

/** The minimap's `ViewPlugin` (add it through the `minimapCompartment`). */
export const minimapPlugin = ViewPlugin.fromClass(MinimapPlugin);

/** The live minimap of an editor view, or `null` when the extension is not installed. */
export function minimapFor(view: EditorView): MinimapPlugin | null {
  return view.plugin(minimapPlugin) ?? null;
}
