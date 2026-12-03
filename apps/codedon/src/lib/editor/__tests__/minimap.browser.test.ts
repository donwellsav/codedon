/**
 * Vitest **browser-mode** minimap tests (real Chromium + real WebKit): the canvas is geometry, so
 * jsdom cannot see it (research E72).
 *
 * What this proves that the node suite cannot: the canvas exists with an ARIA-hidden decoration
 * surface, the backing store is device-pixel-ratio aware, the base overview is painted once per
 * document/resize/theme and the viewport overlay follows the scroller, a burst of document changes
 * coalesces into one frame instead of one redraw per transaction, click/drag move the selection and
 * scroll the editor, the 50k-line document stays inside a measured budget, and the large-document /
 * T2 / setting-off states remove the minimap instead of painting a lie.
 */
import type { EditorView } from "@codemirror/view";
import { afterEach, describe, expect, it } from "vitest";

import { EDITOR_CSP_NONCE } from "../csp";
import {
  createEditorView,
  degradeToT2,
  minimapCompartment,
  type EditorConfig,
} from "../extensions";
import { MINIMAP_MAX_CHARS, MINIMAP_WIDTH, minimapFor, minimapPlugin } from "../minimap";

const mounted: EditorView[] = [];

function config(overrides: Partial<EditorConfig> = {}): EditorConfig {
  return {
    path: "src/main.rs",
    text: "fn main() {}\n",
    lineSeparator: null,
    readOnly: false,
    tier: "t1",
    minimap: true,
    cspNonce: EDITOR_CSP_NONCE,
    ariaLabel: "src/main.rs",
    ...overrides,
  };
}

function mount(overrides: Partial<EditorConfig> = {}, hostHeight = 320): EditorView {
  const host = document.createElement("div");
  host.style.width = "640px";
  host.style.height = `${hostHeight}px`;
  document.body.append(host);
  const view = createEditorView(host, config(overrides));
  mounted.push(view);
  return view;
}

/** Wait for n painted frames (the plugin coalesces its redraw into one rAF). */
async function frames(count = 3): Promise<void> {
  for (let index = 0; index < count; index += 1) {
    await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
  }
  await new Promise((resolve) => setTimeout(resolve, 0));
}

/** Poll until `read` settles (a debounced rebuild is a timer, not a frame). */
async function settle<T>(read: () => T, timeoutMs = 3_000): Promise<T> {
  const started = Date.now();
  let value = read();
  while (Date.now() - started < timeoutMs) {
    value = read();
    if (value !== null && value !== undefined && value !== false) {
      return value;
    }
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
  return value;
}

/** Dispatch a pointer event the same way a mouse click/drag would. */
function pointer(
  canvas: HTMLCanvasElement,
  type: "pointerdown" | "pointermove" | "pointerup",
  yFraction: number,
  pointerId = 1,
): void {
  const rect = canvas.getBoundingClientRect();
  canvas.dispatchEvent(
    new PointerEvent(type, {
      bubbles: true,
      cancelable: true,
      button: 0,
      buttons: type === "pointerup" ? 0 : 1,
      pointerId,
      pointerType: "mouse",
      clientX: rect.left + rect.width / 2,
      clientY: rect.top + rect.height * yFraction,
    }),
  );
}

function bigDocument(lines: number): string {
  const rows: string[] = [];
  for (let index = 0; index < lines; index += 1) {
    rows.push(`  fn item_${index}() -> u32 { ${index} }`);
  }
  return `${rows.join("\n")}\n`;
}

afterEach(() => {
  for (const view of mounted.splice(0)) {
    view.destroy();
  }
  document.body.replaceChildren();
});

describe("the minimap canvas", () => {
  it("mounts an ARIA-hidden decoration canvas sized by the device pixel ratio", async () => {
    const view = mount({ text: bigDocument(400), path: "a.rs" });
    const plugin = await settle(() => minimapFor(view));
    expect(plugin).not.toBeNull();
    const canvas = plugin!.canvas;
    await frames();
    expect(canvas.classList.contains("cm-minimap")).toBe(true);
    expect(canvas.getAttribute("aria-hidden")).toBe("true");
    expect(canvas.getAttribute("role")).toBe("presentation");
    expect(canvas.tabIndex).toBe(-1);
    // The scroller reserves the same column, so the canvas never covers text.
    expect(getComputedStyle(view.scrollDOM).marginInlineEnd).toBe(`${MINIMAP_WIDTH}px`);
    expect(canvas.clientWidth).toBe(MINIMAP_WIDTH);
    const dpr = window.devicePixelRatio > 0 ? window.devicePixelRatio : 1;
    expect(canvas.width).toBe(Math.round(MINIMAP_WIDTH * dpr));
    expect(canvas.height).toBeGreaterThan(0);
    expect(canvas.dataset.lines).toBe("401");
    expect(Number(canvas.dataset.rows)).toBeGreaterThan(0);
    expect(Number(canvas.dataset.draws)).toBeGreaterThanOrEqual(1);
    expect(plugin!.basePaints).toBeGreaterThanOrEqual(1);
    // The base overview actually has ink away from the viewport rectangle (the transparent canvas
    // would read alpha 0 if the projection painted nothing).
    const context2d = canvas.getContext("2d");
    expect(context2d).not.toBeNull();
    const sample = context2d!.getImageData(
      Math.floor(canvas.width / 2),
      Math.floor(canvas.height * 0.8),
      1,
      1,
    ).data;
    expect(sample[3]).toBeGreaterThan(0);
    // Decoration, not a second editor: the minimap contributes no focusable node.
    expect(canvas.querySelectorAll("button, [tabindex]")).toHaveLength(0);
  });

  it("draws a single-line document and a newline-terminated document without error", async () => {
    const single = mount({ text: "one long line" });
    await settle(() => minimapFor(single));
    await frames();
    expect(single.dom.querySelector(".cm-minimap")?.getAttribute("data-lines")).toBe("1");
    const trailing = mount({ text: "a\n\n" });
    await settle(() => minimapFor(trailing));
    await frames();
    expect(trailing.dom.querySelector(".cm-minimap")?.getAttribute("data-lines")).toBe("3");
  });

  it("coalesces a burst of document changes into one frame", async () => {
    const view = mount({ text: bigDocument(400) });
    const plugin = await settle(() => minimapFor(view));
    await frames();
    const drawsBefore = plugin!.draws;
    const linesBefore = plugin!.lines;
    for (let index = 0; index < 10; index += 1) {
      view.dispatch({ changes: { from: 0, insert: "x" } });
    }
    await frames();
    // Ten transactions are not ten draws: the rAF coalesced them all.
    expect(plugin!.draws - drawsBefore).toBeLessThanOrEqual(2);
    expect(plugin!.lines).toBe(linesBefore);
    // The base rebuild is debounced past the typing burst, then lands with the new line count.
    await settle(() =>
      Number(view.dom.querySelector(".cm-minimap")?.getAttribute("data-lines")) ===
      view.state.doc.lines
        ? true
        : null,
    );
    expect(plugin!.lines).toBe(view.state.doc.lines);
    expect(plugin!.basePaints).toBeGreaterThanOrEqual(2);
  });

  it("moves the viewport overlay when the editor scrolls", async () => {
    const view = mount({ text: bigDocument(500) });
    const plugin = await settle(() => minimapFor(view));
    await frames();
    const canvas = plugin!.canvas;
    const topBefore = Number(canvas.dataset.viewportTop);
    expect(topBefore).toBeLessThan(1);
    view.scrollDOM.scrollTop = view.scrollDOM.scrollHeight;
    await settle(() => (Number(canvas.dataset.viewportTop) > 5 ? true : null));
    const topAfter = Number(canvas.dataset.viewportTop);
    const height = Number(canvas.dataset.viewportHeight);
    expect(topAfter).toBeGreaterThan(topBefore);
    expect(topAfter + height).toBeLessThanOrEqual(canvas.clientHeight + 0.5);
    // The overlay is a fraction of the document, never taller than the minimap.
    expect(height).toBeGreaterThan(0);
    expect(height).toBeLessThan(canvas.clientHeight);
  });

  it("repaints on a theme change", async () => {
    const view = mount({ text: bigDocument(200) });
    const plugin = await settle(() => minimapFor(view));
    await frames();
    const draws = plugin!.draws;
    const paints = plugin!.basePaints;
    window.dispatchEvent(new CustomEvent("codedon:theme", { detail: { theme: "light" } }));
    await frames();
    expect(plugin!.basePaints).toBeGreaterThan(paints);
    expect(plugin!.draws).toBeGreaterThan(draws);
  });
});

describe("the minimap pointer gestures", () => {
  it("clicking a line moves the caret there and scrolls the editor", async () => {
    const view = mount({ text: bigDocument(400) }, 240);
    const plugin = await settle(() => minimapFor(view));
    await frames();
    expect(view.scrollDOM.scrollTop).toBe(0);
    pointer(plugin!.canvas, "pointerdown", 0.75);
    pointer(plugin!.canvas, "pointerup", 0.75);
    await frames();
    const head = view.state.doc.lineAt(view.state.selection.main.head).number;
    expect(head).toBeGreaterThan(250);
    expect(view.state.selection.main.empty).toBe(true);
    expect(view.scrollDOM.scrollTop).toBeGreaterThan(0);
    // The canvas itself never takes focus; the editor keeps the keyboard.
    expect(document.activeElement).not.toBe(plugin!.canvas);
  });

  it("dragging selects the line range and follows the pointer", async () => {
    const view = mount({ text: bigDocument(400) }, 240);
    const plugin = await settle(() => minimapFor(view));
    await frames();
    pointer(plugin!.canvas, "pointerdown", 0.1);
    pointer(plugin!.canvas, "pointermove", 0.5, 1);
    pointer(plugin!.canvas, "pointermove", 0.8, 1);
    pointer(plugin!.canvas, "pointerup", 0.8, 1);
    await frames();
    const selection = view.state.selection.main;
    expect(selection.empty).toBe(false);
    const anchorLine = view.state.doc.lineAt(selection.anchor).number;
    const headLine = view.state.doc.lineAt(selection.head).number;
    expect(Math.min(anchorLine, headLine)).toBeLessThan(60);
    expect(Math.max(anchorLine, headLine)).toBeGreaterThan(280);
    expect(view.scrollDOM.scrollTop).toBeGreaterThan(0);
  });
});

describe("the minimap bounds and lifecycle", () => {
  it("does not mount when the setting is off", async () => {
    const view = mount({ text: bigDocument(50), minimap: false });
    await frames();
    expect(minimapFor(view)).toBeNull();
    expect(view.dom.querySelector(".cm-minimap")).toBeNull();
    expect(getComputedStyle(view.scrollDOM).marginInlineEnd).toBe("0px");
  });

  it("reconfigures live and leaves selection/undo alone", async () => {
    const view = mount({ text: bigDocument(60) });
    await settle(() => minimapFor(view));
    await frames();
    view.dispatch({ selection: { anchor: 10 } });
    view.dispatch({ effects: minimapCompartment.reconfigure([]) });
    await frames();
    expect(minimapFor(view)).toBeNull();
    expect(view.dom.querySelector(".cm-minimap")).toBeNull();
    expect(view.state.selection.main.head).toBe(10);
    view.dispatch({ effects: minimapCompartment.reconfigure(minimapPlugin) });
    await frames();
    expect(minimapFor(view)).not.toBeNull();
    expect(view.dom.querySelector(".cm-minimap")).not.toBeNull();
    expect(view.state.selection.main.head).toBe(10);
  });

  it("is dropped by the T2 degradation", async () => {
    const view = mount({ text: bigDocument(20) });
    await settle(() => minimapFor(view));
    await frames();
    degradeToT2(view);
    await frames();
    expect(minimapFor(view)).toBeNull();
    expect(view.dom.querySelector(".cm-minimap")).toBeNull();
  });

  it("disables itself with a typed reason for a 150k-line document", async () => {
    const view = mount({ text: "\n".repeat(150_001) });
    const plugin = await settle(() => minimapFor(view));
    await frames();
    expect(plugin!.disabledReason).toBe("too_many_lines");
    expect(plugin!.canvas.hidden).toBe(true);
    expect(view.dom.dataset.minimapDisabled).toBe("too_many_lines");
    expect(getComputedStyle(view.scrollDOM).marginInlineEnd).toBe("0px");
  });

  it("has a bounded 50k-line first paint and an incremental rebuild budget", async () => {
    const text = bigDocument(50_000);
    expect(text.length).toBeLessThan(MINIMAP_MAX_CHARS);
    const started = performance.now();
    const view = mount({ text }, 320);
    const plugin = await settle(() => minimapFor(view), 5_000);
    const mountMs = performance.now() - started;
    await settle(() =>
      Number(view.dom.querySelector(".cm-minimap")?.getAttribute("data-lines")) === 50_000
        ? true
        : null,
    );
    const firstMs = plugin!.lastDrawMs;
    // One incremental transaction: the debounced base rebuild must also stay bounded.
    view.dispatch({ changes: { from: 0, insert: "x" } });
    await new Promise((resolve) => setTimeout(resolve, 200));
    await frames();
    const rebuildMs = plugin!.lastDrawMs;
    console.log(
      `minimap-50k ${JSON.stringify({
        mountMs: Math.round(mountMs),
        firstDrawMs: Math.round(firstMs * 10) / 10,
        rebuildDrawMs: Math.round(rebuildMs * 10) / 10,
        rows: plugin!.rows,
        basePaints: plugin!.basePaints,
      })}`,
    );
    // The smoke gate is deliberately much wider than the measured number: it catches a regression
    // to per-frame full-document work, not host noise (the evidence file records the actual ms).
    expect(firstMs).toBeLessThan(1_500);
    expect(rebuildMs).toBeLessThan(1_500);
    expect(plugin!.rows).toBeGreaterThan(0);
    expect(plugin!.basePaints).toBeLessThanOrEqual(8);
    expect(plugin!.canvas.width).toBeLessThanOrEqual(Math.round(MINIMAP_WIDTH * 3));
  });

  it("removes the canvas on destroy", async () => {
    const view = mount({ text: bigDocument(20) });
    await settle(() => minimapFor(view));
    await frames();
    view.destroy();
    expect(document.querySelector(".cm-minimap")).toBeNull();
  });
});
