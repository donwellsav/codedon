/**
 * The in-app keystroke→paint probe (step-7 research §7.4 / E71).
 *
 * The gate's number is a **p95 ≤ 16 ms keystroke→paint** on a 50k-line document. It cannot come from
 * the Event Timing API: `duration` is quantised to 8 ms and entries are buffered only at ≥ 104 ms, so
 * an 8 ms quantum cannot resolve a 16 ms budget and the samples that matter are never delivered.
 * Long Animation Frames are experimental and not Baseline. So the primary instrument is this view
 * plugin:
 *
 * 1. on `update.docChanged` (the input transaction), stamp `performance.now()`;
 * 2. on the first `requestAnimationFrame` after the update (the measure/write cycle), stamp again;
 * 3. on the second `requestAnimationFrame` (after the browser painted that frame), take the delta.
 *
 * Samples live on `window.__CODEDON_PERF__` and are only collected when the harness sets it — a
 * production build pays one property check per document change. A `longtask` observer records any
 * task over 50 ms alongside the samples; a keystroke that blocks the frame shows up there even when
 * the rAF delta is small.
 */

import { ViewPlugin, type ViewUpdate } from "@codemirror/view";

/** One keystroke→paint sample. */
export interface PerfSample {
  /** Milliseconds from the input transaction to the second rAF after it. */
  ms: number;
  /** `performance.now()` when the sample was taken. */
  at: number;
}

/** The harness sink the Playwright perf test installs before the app boots. */
export interface PerfSink {
  samples: PerfSample[];
  longTasks: number[];
}

declare global {
  interface Window {
    __CODEDON_PERF__?: PerfSink;
  }
}

/** How many samples are retained (a typing burst is 100-200 keystrokes). */
export const PERF_SAMPLE_LIMIT = 2_000;

/** True when the perf harness asked for samples (use of `globalThis` keeps this module DOM-free). */
function perfEnabled(): PerfSink | null {
  const scope = globalThis as unknown as { __CODEDON_PERF__?: PerfSink };
  return scope.__CODEDON_PERF__ ?? null;
}

/** Install the long-task observer (idempotent). Called by the harness page script. */
export function installLongTaskObserver(): void {
  const sink = perfEnabled();
  if (sink === null || typeof PerformanceObserver === "undefined") {
    return;
  }
  try {
    const observer = new PerformanceObserver((list) => {
      for (const entry of list.getEntries()) {
        sink.longTasks.push(entry.duration);
      }
    });
    observer.observe({ entryTypes: ["longtask"] });
  } catch {
    // `longtask` is Chromium-only; the rAF samples are the cross-engine instrument.
  }
}

/** The view plugin; add it to the editor extensions. */
export const perfProbe = ViewPlugin.fromClass(
  class {
    update(update: ViewUpdate) {
      if (!update.docChanged) {
        return;
      }
      const sink = perfEnabled();
      if (sink === null) {
        return;
      }
      const start = performance.now();
      requestAnimationFrame(() => {
        requestAnimationFrame(() => {
          const sample = { ms: performance.now() - start, at: Date.now() };
          sink.samples.push(sample);
          if (sink.samples.length > PERF_SAMPLE_LIMIT) {
            sink.samples.shift();
          }
        });
      });
    }
  },
);

/** Nearest-rank percentile over the collected samples (`p` in 0..=100). */
export function percentile(samples: readonly number[], p: number): number {
  if (samples.length === 0) {
    return Number.NaN;
  }
  const sorted = [...samples].sort((left, right) => left - right);
  const index = Math.min(sorted.length - 1, Math.max(0, Math.ceil((p / 100) * sorted.length) - 1));
  return sorted[index] ?? Number.NaN;
}

/** Summarise a sample set for the evidence file and the assertion. */
export function summarize(samples: readonly PerfSample[]): {
  count: number;
  p50: number;
  p95: number;
  max: number;
} {
  const values = samples.map((sample) => sample.ms);
  return {
    count: values.length,
    p50: percentile(values, 50),
    p95: percentile(values, 95),
    max: values.length === 0 ? Number.NaN : Math.max(...values),
  };
}
