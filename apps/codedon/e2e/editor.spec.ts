/**
 * Step-7 editor journeys (Chromium = WebView2 proxy, WebKit = WKWebView proxy):
 *
 *  - open → edit → save (Ctrl/Cmd+S) through the **raw-body** `document_save` command;
 *  - the save/conflict matrix: an external conflict shows a dialog, Cancel writes nothing, Merge
 *    returns structured regions and applying one edits the buffer;
 *  - IME: a real composition session driven through CDP `Input.imeSetComposition` (Chromium only;
 *    WKWebView has no CDP — the macOS IME gate is a recorded manual session, research §4.5);
 *  - accessibility: the contenteditable editor is a named textbox, the conflict dialog is reachable,
 *    and axe reports zero violations with the editor and dialog mounted;
 *  - performance: 50k-line open, keystroke→paint p95 (in-app rAF probe, not Event Timing), and
 *    scroll frame rate; the measured numbers are printed for the evidence file.
 */
import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";

import { editorText, installBridge, openReadme, recordedCalls } from "./bridge";

/** 50,000 lines of plausible Rust — deterministic, so runs are comparable. */
function fiftyThousandLines(): string {
  const lines: string[] = [];
  for (let index = 0; index < 50_000; index += 1) {
    lines.push(`fn item_${index}() -> u32 { ${index} }`);
  }
  return `${lines.join("\n")}\n`;
}

/** Install the perf sink before the app boots. */
async function installPerf(page: Page): Promise<void> {
  await page.addInitScript(() => {
    (
      window as unknown as {
        __CODEDON_PERF__: { samples: Array<{ ms: number; at: number }>; longTasks: number[] };
      }
    ).__CODEDON_PERF__ = { samples: [], longTasks: [] };
  });
}

test.describe("the editor", () => {
  test("opens, edits and saves with Ctrl/Cmd+S over the raw-body command", async ({ page }) => {
    await installBridge(page);
    await page.goto("/");
    await openReadme(page);

    const content = page.locator(".cm-content");
    await expect.poll(() => editorText(page)).toContain("hello from the engine");
    // Type at the end of the first line.
    await content.click();
    await page.keyboard.press("ControlOrMeta+End");
    await page.keyboard.type(" edited");
    await expect(page.locator(".cd-editor-title")).toContainText("●");

    await page.keyboard.press("ControlOrMeta+s");
    const calls = await recordedCalls(page);
    const save = calls.find((call) => call.command === "document_save");
    expect(save, "the save command was not invoked").toBeDefined();
    // Raw body, not JSON: the text arrived as bytes, with the metadata in the header.
    expect(save?.bodyLength ?? 0).toBeGreaterThan(0);
    expect(save?.bodyText ?? "").toContain("edited");
    expect(save?.headers?.["x-codedon-save-meta"]).toBeTruthy();
    const meta = JSON.parse(decodeURIComponent(save?.headers?.["x-codedon-save-meta"] ?? "{}")) as {
      document_id?: string;
      path?: string;
      revision?: number;
      base_digest?: string;
    };
    expect(meta.document_id).toBe("buf_0192f3c4a5b67c8d9e0fa1b2c3d4e5fb");
    expect(meta.path).toBe("README.md");
    expect(meta.revision).toBe(1);
    expect(meta.base_digest).toBeTruthy();
    // The dirty marker is cleared by the accepted save.
    await expect(page.locator(".cd-editor-title")).not.toContainText("●");
  });

  test("selecting code offers inline agent actions and hands the activity to Agents", async ({
    page,
  }) => {
    await installBridge(page);
    await page.goto("/");
    await openReadme(page);

    const content = page.locator(".cm-content");
    await content.click();
    await page.keyboard.press("ControlOrMeta+Home");
    await page.keyboard.press("Shift+End");
    const toolbar = page.getByTestId("selection-toolbar");
    await expect(toolbar).toBeVisible();
    await expect(toolbar.getByRole("button", { name: "Ask agent" })).toBeVisible();
    await expect(toolbar.getByRole("button", { name: "Explain" })).toBeVisible();
    await expect(toolbar.getByRole("button", { name: "Fix" })).toBeVisible();
    await expect(toolbar.getByRole("button", { name: "Test" })).toBeVisible();

    await toolbar.getByRole("button", { name: "Explain" }).click();
    await expect(toolbar).toBeHidden();
    await expect(page.getByRole("button", { name: "Agents", exact: true })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
  });

  test("a conflict dialog writes nothing on Cancel and merges only on request", async ({
    page,
  }) => {
    await installBridge(page, { saveMode: "conflict" });
    await page.goto("/");
    await openReadme(page);
    const content = page.locator(".cm-content");
    await content.click();
    await page.keyboard.type("mine");
    await page.keyboard.press("ControlOrMeta+s");

    const dialog = page.getByRole("dialog", { name: "The file changed on disk" });
    await expect(dialog).toBeVisible();
    // The explicit, destructive option is the only one that would write without merging, and it is
    // never the default focus.
    await expect(dialog.getByRole("button", { name: "Merge…" })).toBeVisible();
    await expect(dialog.getByRole("button", { name: /Reload/ })).toBeVisible();
    await expect(dialog.getByRole("button", { name: /Overwrite on disk/ })).toBeVisible();
    const before = (await recordedCalls(page)).filter((call) => call.command === "document_save");
    await dialog.getByRole("button", { name: "Cancel" }).click();
    await expect(dialog).toBeHidden();
    const after = (await recordedCalls(page)).filter((call) => call.command === "document_save");
    expect(after).toHaveLength(before.length);

    // Ask for the merge: the engine returns structured regions, the panel shows the conflict.
    await page.keyboard.press("ControlOrMeta+s");
    await page
      .getByRole("dialog", { name: "The file changed on disk" })
      .getByRole("button", { name: "Merge…" })
      .click();
    const mergePanel = page.getByRole("region", { name: "Merge conflicts" });
    await expect(mergePanel).toBeVisible();
    await expect(mergePanel.getByRole("radio", { name: "Use mine" })).toBeVisible();
    const mergeCall = (await recordedCalls(page)).find((call) => call.command === "document_merge");
    expect(mergeCall).toBeDefined();
    await mergePanel.getByRole("radio", { name: "Use mine" }).check();
    await mergePanel.getByRole("button", { name: "Apply merge" }).click();
    await expect.poll(() => editorText(page)).toContain("mine");
    await expect(page.locator(".cd-editor-title")).toContainText("●");
  });

  test("IME composition commits once and is one undo step", async ({ page, browserName }) => {
    test.skip(
      browserName !== "chromium",
      "CDP IME synthesis exists only in Chromium (research §4.5)",
    );
    await installBridge(page);
    // Record the composition event order, so the test proves the composition path ran (not just that
    // text appeared).
    await page.addInitScript(() => {
      (window as unknown as { __CODEDON_COMPOSITION__: string[] }).__CODEDON_COMPOSITION__ = [];
      const record = (event: Event): void => {
        (window as unknown as { __CODEDON_COMPOSITION__: string[] }).__CODEDON_COMPOSITION__.push(
          `${event.type}:${(event as CompositionEvent).data ?? ""}`,
        );
      };
      for (const type of ["compositionstart", "compositionupdate", "compositionend"]) {
        document.addEventListener(type, record, true);
      }
    });
    await page.goto("/");
    await openReadme(page);
    const content = page.locator(".cm-content");
    await content.click();
    await page.keyboard.press("ControlOrMeta+End");

    // `Input.imeSetComposition` starts a real composition (marked text); this Chromium build has no
    // `Input.imeCommitComposition`, so the commit is delivered through `Input.insertText`, which is
    // the protocol's "text from an IME" path (research §4.5 / §6.3).
    const cdp = (await page.context().newCDPSession(page)) as unknown as {
      send(method: string, params?: Record<string, unknown>): Promise<unknown>;
    };
    await cdp.send("Input.imeSetComposition", {
      text: "\u306b\u307b\u3093",
      selectionStart: 3,
      selectionEnd: 3,
      replacementStart: 0,
      replacementEnd: 0,
    });
    await page.keyboard.insertText("\u306b\u307b\u3093");
    await expect(content).toContainText("\u306b\u307b\u3093");

    const composition = await page.evaluate(
      () =>
        (window as unknown as { __CODEDON_COMPOSITION__?: string[] }).__CODEDON_COMPOSITION__ ?? [],
    );
    console.log(`step7-ime ${JSON.stringify({ composition })}`);
    // At least a composition started: the browser entered the IME path this gate is about.
    expect(composition.some((event) => event.startsWith("compositionstart"))).toBe(true);

    // One committed composition is one undo step.
    await page.keyboard.press("ControlOrMeta+z");
    await expect(content).not.toContainText("\u306b\u307b\u3093");
    await expect.poll(() => editorText(page)).toContain("hello from the engine");
  });

  test("the editor is a named textbox and the dialog is accessible; axe is clean", async ({
    page,
  }) => {
    await installBridge(page, { saveMode: "conflict" });
    await page.goto("/");
    await openReadme(page);

    // CodeMirror's contenteditable carries the accessible name the editor sets from the file path.
    await expect(page.getByRole("textbox", { name: /README\.md/ })).toBeVisible();
    await expect(page.getByRole("textbox")).toMatchAriaSnapshot(`
      - textbox "README.md"
    `);

    const editorAxe = await new AxeBuilder({ page })
      .include(".cd-editor")
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"])
      .analyze();
    expect(editorAxe.violations).toEqual([]);

    await page.locator(".cm-content").click();
    await page.keyboard.type("x");
    await page.keyboard.press("ControlOrMeta+s");
    const dialog = page.getByRole("dialog", { name: "The file changed on disk" });
    await expect(dialog).toBeVisible();
    await expect(dialog).toMatchAriaSnapshot(`
      - dialog "The file changed on disk":
        - heading "The file changed on disk" [level=2]
        - button "Merge…"
        - button "Reload (discard my edits)"
        - button "Overwrite on disk (destructive)"
        - button "Cancel"
    `);
    const dialogAxe = await new AxeBuilder({ page })
      .include('[role="dialog"]')
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"])
      .analyze();
    expect(dialogAxe.violations).toEqual([]);
  });

  test("50k-line performance: open, keystroke p95 and scroll frame rate", async ({
    page,
    browserName,
  }) => {
    // Playwright WebKit is a **proxy**, not WKWebView: it renders with a software rasteriser and
    // batches synthetic input differently, so a p95 from it is not a WKWebView number (research
    // §4.5/§7.4, step-6 §8.4). The macOS half of the performance gate is the packaged-app/WDIO
    // track; the functional WebKit editor tests still run.
    test.skip(
      browserName !== "chromium",
      "performance is measured on the Chromium/WebView2 engine; WKWebView needs the packaged-app track",
    );
    test.skip(
      process.env.CI === "true",
      "performance numbers are host-specific; CI runners are shared and GPU-less, so the evidence run is the dedicated host (docs/evidence/perf)",
    );
    test.setTimeout(180_000);
    const fixture = fiftyThousandLines();
    await installPerf(page);
    await installBridge(page, { content: fixture, eolMap: "50000:lf" });
    await page.goto("/");
    await page.getByTestId("engine-state").waitFor();
    await expect(page.getByTestId("engine-state")).toContainText("Ready");

    // Open (click → CodeMirror rendered), split into the command round trip and the editor paint so
    // a regression names which half moved.
    const openStarted = await page.evaluate(() => performance.now());
    await openReadme(page);
    const openFinished = await page.evaluate(() => performance.now());
    const openMs = openFinished - openStarted;
    const timing = (await page.evaluate(
      () =>
        (window as unknown as { __CODEDON_EDITOR_TIMING__?: unknown[] })
          .__CODEDON_EDITOR_TIMING__ ?? [],
    )) as Array<{
      tabId: string;
      chunkReadyAt: number;
      mountRequestedAt: number;
      stateMs: number;
      viewMs: number;
      firstPaintAt: number;
    }>;
    console.log(`step7-open-timing ${JSON.stringify(timing)}`);
    const mount = timing[0];
    expect(mount, "the editor did not record its mount timing").toBeDefined();
    const mountToPaintMs = (mount?.firstPaintAt ?? 0) - (mount?.mountRequestedAt ?? 0);

    const lineCount = await page.locator(".cm-line").count();
    expect(lineCount).toBeGreaterThan(0);
    expect(lineCount).toBeLessThan(500); // virtualized: 50k lines are NOT 50k DOM nodes

    // Keystroke→paint: type 80 characters, then read the in-app rAF samples.
    const content = page.locator(".cm-content");
    await content.click();
    await page.keyboard.press("ControlOrMeta+End");
    await page.keyboard.type("x".repeat(80));
    await page.waitForTimeout(200);
    const perf = await page.evaluate(() => {
      const sink = (
        window as unknown as {
          __CODEDON_PERF__?: { samples: Array<{ ms: number }>; longTasks: number[] };
        }
      ).__CODEDON_PERF__;
      if (sink === undefined) {
        return null;
      }
      const values = sink.samples.map((sample) => sample.ms).sort((left, right) => left - right);
      const at = (p: number): number =>
        values.length === 0
          ? Number.NaN
          : values[Math.min(values.length - 1, Math.ceil((p / 100) * values.length) - 1)]!;
      return {
        count: values.length,
        p50: at(50),
        p95: at(95),
        max: values.length === 0 ? Number.NaN : values[values.length - 1]!,
        longTasks: sink.longTasks,
      };
    });
    expect(perf, "the in-app perf probe collected no samples").not.toBeNull();
    const samples = perf as {
      count: number;
      p50: number;
      p95: number;
      max: number;
      longTasks: number[];
    };

    // Scroll frame rate over one second: rAF deltas while the scroller advances.
    const scroll = await page.evaluate(async () => {
      const scroller = document.querySelector(".cm-scroller") as HTMLElement | null;
      if (scroller === null) {
        return null;
      }
      const frames: number[] = [];
      let previous = performance.now();
      const last = previous;
      scroller.scrollTop = 0;
      await new Promise<void>((resolve) => {
        const step = (): void => {
          const now = performance.now();
          frames.push(now - previous);
          previous = now;
          scroller.scrollTop += 12;
          if (
            now - last < 1000 &&
            scroller.scrollTop + scroller.clientHeight < scroller.scrollHeight
          ) {
            requestAnimationFrame(step);
            return;
          }
          resolve();
        };
        requestAnimationFrame(step);
      });
      const sorted = frames.slice(1).sort((left, right) => left - right);
      const frameP95 =
        sorted[Math.min(sorted.length - 1, Math.ceil(0.95 * sorted.length) - 1)] ?? Number.NaN;
      return { frames: sorted.length, p95FrameMs: frameP95, fps: 1000 / (frameP95 || 1) };
    });

    // This is the gate's measurement, printed so the evidence file quotes a real run.
    console.log(
      `step7-perf ${JSON.stringify({
        lines: 50_000,
        openMs,
        mountToPaintMs,
        lineCount,
        keystrokes: samples,
        scroll,
      })}`,
    );
    // The 300 ms gate is about the **editor's** first paint for 50k lines. The end-to-end time
    // includes Playwright's click dispatch, the mocked engine round trip and the dynamic editor chunk,
    // and is recorded per environment rather than asserted against the packaged-build number (the
    // evidence file names the host and the build).
    // GitHub-hosted runners share CPUs and have no GPU. The packaged-app evidence is the exact
    // number; this gate is for gross regressions, so CI gets a documented noise allowance.
    const ciRunner = process.env.CI === "true";
    expect(mountToPaintMs).toBeLessThanOrEqual(ciRunner ? 600 : 300);
    expect(openMs).toBeLessThanOrEqual(ciRunner ? 3_000 : 1_500);
    expect(samples.p95).toBeLessThanOrEqual(ciRunner ? 32 : 16);
    expect(
      samples.longTasks.slice(0, 3).every((duration) => duration < (ciRunner ? 250 : 100)),
    ).toBe(true);
    expect(scroll).not.toBeNull();
    const scrollResult = scroll as { frames: number; p95FrameMs: number; fps: number };
    expect(scrollResult.fps).toBeGreaterThanOrEqual(ciRunner ? 40 : 55);
  });

  test("the T3 viewer streams windows read-only", async ({ page }) => {
    await installBridge(page, { tier: "t3", truncated: true });
    await page.goto("/");
    await page.getByRole("row", { name: /README\.md/ }).click();
    const viewer = page.getByTestId("large-file-viewer");
    await expect(viewer).toBeVisible();
    await expect(viewer).toContainText("window line");
    await expect(page.getByRole("button", { name: "Load more" })).toBeVisible();
    const windowCall = (await recordedCalls(page)).find(
      (call) => call.command === "document_window",
    );
    expect(windowCall).toBeDefined();
  });
});
