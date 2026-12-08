/**
 * Phase B4 UI parity capture: the Debug dock (`ide-debug`) driven in the production bundle
 * (Chromium = WebView2 proxy, WebKit = WKWebView proxy) through the command bridge.
 *
 * What is asserted, per the no-fabricated-fact / no-colour-only / a11y gates:
 *  - the dock opens from the activity bar with the keyboard (`Enter`) and from `Ctrl+Shift+D`;
 *  - the state is a word (Paused/Running), the stack/scopes/variables come from the adapter's typed
 *    responses, the watch and the REPL show the adapter's value, and the breakpoint table is the
 *    accessible path to the gutter (which is `aria-hidden` by design);
 *  - `F10`/`F5` map to real `dap_step` calls, `F9` toggles a breakpoint through the editor's
 *    `announce` path and a recorded `dap_breakpoints` call;
 *  - the adapter-missing state is the old product's honest state, with the install hint;
 *  - zero axe violations on the dock.
 */
import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";

import { installBridge, openReadme, recordedCalls } from "./bridge";

async function openDock(page: Parameters<typeof installBridge>[0]): Promise<void> {
  // The activity bar's Debug button opens the dock; activate the tab from the keyboard.
  const button = page.getByRole("button", { name: "Debug" }).first();
  await button.click();
  const tab = page.getByRole("tab", { name: "Debug" }).first();
  await tab.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("region", { name: "Debug" }).first()).toBeVisible({
    timeout: 10_000,
  });
}

test.describe("the Debug dock (capture: debug)", () => {
  test("starts a session and shows the stack, scopes, variables, watch and console", async ({
    page,
  }) => {
    await installBridge(page);
    await page.goto("/");
    await openDock(page);
    const dock = page.getByRole("region", { name: "Debug" }).first();
    await expect(dock.getByRole("heading", { name: "Debug", level: 1 })).toBeVisible();

    // The adapter picker lists the detected adapters with their version (not colour).
    await expect(page.getByRole("combobox", { name: "Debug adapter" })).toContainText(
      "Python (debugpy)",
    );

    // Start: an explicit action; the bridge answers with the engine's session view (paused).
    await dock.getByRole("button", { name: "Start", exact: true }).click();
    await expect(dock.getByRole("status").first()).toContainText("Paused");

    // Call stack: the adapter's frames, with the file:line in the label.
    const frames = page.getByRole("list", { name: "Stack frames" });
    await expect(frames.getByRole("button")).toHaveCount(2);
    await expect(frames.getByRole("button").first()).toContainText("main · README.md:3");

    // Variables: expand Locals, then items; the values are the adapter's strings.
    const variables = page.getByRole("tree", { name: "Variables" });
    await variables.getByRole("button", { name: "Expand Locals" }).click();
    await expect(variables).toContainText("items");
    await variables.getByRole("button", { name: "Expand items" }).click();
    await expect(variables).toContainText("'hello'");

    // Watch: evaluated at the stop with the adapter's value.
    const watches = page.getByRole("list", { name: "Watch expressions" });
    await expect(watches).toContainText("len(items)");
    await expect(watches).toContainText("3");

    // REPL: the transcript shows expression → value; the adapter's error is an inline row too.
    await page.getByRole("textbox", { name: "Evaluate an expression" }).fill("len(items)");
    await page.getByRole("button", { name: "Evaluate" }).click();
    const transcript = page.getByRole("log", { name: "Debug output" });
    await expect(transcript).toContainText("› len(items)");
    await expect(transcript).toContainText("3");
    await page.getByRole("textbox", { name: "Evaluate an expression" }).fill("error_name");
    await page.getByRole("button", { name: "Evaluate" }).click();
    await expect(transcript).toContainText("not defined");

    // The breakpoint table is the AT path (the CM6 gutter is aria-hidden): F9 at the editor's
    // cursor line sets one, and the table renders the engine's verification state.
    await openReadme(page);
    await page.locator(".cm-content").click();
    await page.keyboard.press("F9");
    await expect(page.getByRole("table", { name: "Breakpoints" })).toContainText("README.md");

    // Axe: zero violations on the dock (the tree/table/console semantics).
    const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
    expect(results.violations, JSON.stringify(results.violations, null, 2)).toEqual([]);

    // The dock's aria snapshot: the toolbar is a labelled group of real buttons (the parity
    // surface's transport controls), never icon-only or colour-only.
    await expect(page.getByRole("group", { name: "Debug controls" })).toMatchAriaSnapshot(`
      - group "Debug controls":
        - button "Start"
        - button "Continue"
        - button "Pause"
        - button "Step over"
        - button "Step in"
        - button "Step out"
        - button "Restart"
        - button "Stop"
        - button "Close"
    `);

    const calls = await recordedCalls(page);
    for (const command of [
      "dap_adapters",
      "dap_config",
      "dap_session_create",
      "dap_threads",
      "dap_stack",
      "dap_scopes",
      "dap_variables",
      "dap_evaluate",
    ]) {
      expect(
        calls.some((call) => call.command === command),
        command,
      ).toBe(true);
    }
  });

  test("drives the session from the keyboard: F10 steps, F5 continues, F9 sets a breakpoint", async ({
    page,
  }) => {
    await installBridge(page);
    await page.goto("/");
    // Ctrl+Shift+D opens the dock (the old product's chord).
    await page.keyboard.press("Control+Shift+D");
    const dock = page.getByRole("region", { name: "Debug" }).first();
    await expect(dock).toBeVisible();
    await dock.getByRole("button", { name: "Start", exact: true }).click();
    await expect(dock.getByRole("status").first()).toContainText("Paused");

    // F10 = step over: a real `dap_step` with kind "next".
    await page.keyboard.press("F10");
    const stepped = await recordedCalls(page);
    const next = stepped.filter((call) => call.command === "dap_step").at(-1);
    expect((next?.args as { request?: { kind?: string } })?.request?.kind).toBe("next");

    // F5 = continue.
    await page.keyboard.press("F5");
    const continued = await recordedCalls(page);
    const continueCall = continued.filter((call) => call.command === "dap_step").at(-1);
    expect((continueCall?.args as { request?: { kind?: string } })?.request?.kind).toBe("continue");

    // F9 with the editor focused sets a breakpoint at the cursor line (line 1) and the table shows
    // it; the bridge recorded the engine call with the workspace-relative source.
    await openReadme(page);
    await page.locator(".cm-content").click();
    await page.keyboard.press("F9");
    await expect(dock.getByRole("table", { name: "Breakpoints" })).toContainText("README.md");
    const breakpointCalls = (await recordedCalls(page)).filter(
      (call) => call.command === "dap_breakpoints",
    );
    expect(breakpointCalls.length).toBeGreaterThan(0);
    const last = breakpointCalls.at(-1);
    const request = (last?.args as { request?: { path?: string; breakpoints?: unknown[] } })
      ?.request;
    expect(request?.path).toBe("README.md");
    expect(request?.breakpoints?.length).toBe(1);
  });

  test("shows the adapter-missing state with the searched paths instead of pretending", async ({
    page,
  }) => {
    await installBridge(page, { dapMode: "missing" });
    await page.goto("/");
    await openDock(page);
    const dock = page.getByRole("region", { name: "Debug" }).first();
    await expect(dock.getByRole("note").first()).toContainText("No debug adapter is installed");
    await expect(dock.getByRole("note").first()).toContainText("pip install debugpy");
    // The adapter option is present but disabled (the honest state, not a fabricated session).
    await expect(page.getByRole("combobox", { name: "Debug adapter" })).toContainText(
      "not installed",
    );
    const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
    expect(results.violations, JSON.stringify(results.violations, null, 2)).toEqual([]);
  });
});

// ── phase B4b: variable writes, exception filters, function breakpoints, launch import ─────────

test("edits a variable, toggles exception filters and manages a function breakpoint", async ({
  page,
}) => {
  await installBridge(page);
  await page.goto("/");
  await openDock(page);
  const dock = page.getByRole("region", { name: "Debug" }).first();
  await dock.getByRole("button", { name: "Start", exact: true }).click();
  await expect(dock.getByRole("status").first()).toContainText("Paused");

  // setVariable: the variable row's inline editor, committed with the keyboard.
  const variables = page.getByRole("tree", { name: "Variables" });
  await variables.getByRole("button", { name: "Expand Locals" }).click();
  await expect(variables).toContainText("items");
  await variables.getByRole("button", { name: "Edit value of items" }).click();
  const editor = page.getByRole("textbox", { name: "New value for items" });
  await expect(editor).toBeVisible();
  await editor.fill("[9, 8]");
  await editor.press("Enter");
  await expect(variables).toContainText("[9, 8]");
  const setVariable = (await recordedCalls(page))
    .filter((call) => call.command === "dap_variable_set")
    .at(-1);
  expect(
    (setVariable?.args as { request?: { name?: string; value?: string } })?.request,
  ).toMatchObject({ name: "items", value: "[9, 8]" });

  // Exception filters: the advertised labels are checkboxes; toggling one calls the route.
  const uncaught = page.getByRole("checkbox", { name: "Uncaught Exceptions" });
  await expect(page.getByRole("checkbox", { name: "Raised Exceptions" })).toBeChecked();
  await uncaught.check();
  const filterCall = (await recordedCalls(page))
    .filter((call) => call.command === "dap_exception_breakpoints")
    .at(-1);
  expect((filterCall?.args as { request?: { filters?: string[] } })?.request?.filters).toEqual([
    "raised",
    "uncaught",
  ]);

  // Function breakpoints: the table row keeps the condition/hit count and the state word.
  await page.getByRole("textbox", { name: "Function name" }).fill("main");
  await page.getByRole("textbox", { name: "Function breakpoint condition" }).fill("x > 1");
  await page.getByRole("textbox", { name: "Function breakpoint hit count" }).fill("2");
  await page.getByRole("button", { name: "Add function breakpoint" }).click();
  const functions = page.getByRole("table", { name: "Function breakpoints" });
  await expect(functions).toContainText("main");
  await expect(functions).toContainText("Verified");
  const functionCall = (await recordedCalls(page))
    .filter((call) => call.command === "dap_function_breakpoints")
    .at(-1);
  expect(
    (functionCall?.args as { request?: { breakpoints?: Array<Record<string, unknown>> } })?.request
      ?.breakpoints,
  ).toEqual([{ name: "main", condition: "x > 1", hit_condition: "2" }]);

  // Axe: the new controls keep the dock clean (labelled inputs, a fieldset with a legend).
  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
  expect(results.violations, JSON.stringify(results.violations, null, 2)).toEqual([]);
});

test("imports launch.json, focuses editors with F2 and edits breakpoint options", async ({
  page,
}) => {
  await installBridge(page);
  await page.goto("/");
  await openDock(page);
  const dock = page.getByRole("region", { name: "Debug" }).first();

  // Import is a keyboard path: focus the button and press Enter.
  const importButton = dock.getByRole("button", { name: "Import launch.json" });
  await importButton.focus();
  await page.keyboard.press("Enter");
  const report = dock.getByRole("group", { name: "Import report" });
  await expect(report).toBeVisible();
  await expect(report).toContainText("Read 1 launch.json file");
  await expect(dock.getByRole("list", { name: "Imported launch configurations" })).toContainText(
    "Python: imported",
  );
  await expect(dock.getByRole("list", { name: "Skipped launch configurations" })).toContainText(
    "cppdbg",
  );
  expect((await recordedCalls(page)).some((call) => call.command === "dap_config_import")).toBe(
    true,
  );

  // Start, then F2 on a focused variable row opens the value editor; Escape closes it.
  await dock.getByRole("button", { name: "Start", exact: true }).click();
  await expect(dock.getByRole("status").first()).toContainText("Paused");
  const variables = page.getByRole("tree", { name: "Variables" });
  await variables.getByRole("button", { name: "Expand Locals" }).click();
  await variables.getByRole("button", { name: "Edit value of items" }).focus();
  await page.keyboard.press("F2");
  await expect(page.getByRole("textbox", { name: "New value for items" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("textbox", { name: "New value for items" })).toBeHidden();

  // Breakpoint condition/hit-count fields: F2 focuses the condition field of the focused row.
  await openReadme(page);
  await page.locator(".cm-content").click();
  await page.keyboard.press("F9");
  const table = page.getByRole("table", { name: "Breakpoints" });
  await expect(table).toContainText("README.md");
  const breakpointRow = table.getByRole("row").filter({ hasText: "README.md" });
  await breakpointRow.getByRole("button", { name: /^Remove breakpoint at README\.md:/ }).focus();
  await page.keyboard.press("F2");
  const condition = breakpointRow.getByRole("textbox", { name: /^Condition for README\.md:/ });
  await expect(condition).toBeFocused();
  await condition.fill("x > 1");
  await condition.press("Enter");
  // The committed row keeps the condition before the next field is edited.
  await expect(
    breakpointRow.getByRole("textbox", { name: /^Condition for README\.md:/ }),
  ).toHaveValue("x > 1");
  const hit = breakpointRow.getByRole("textbox", { name: /^Hit count for README\.md:/ });
  await hit.fill("2");
  await hit.press("Enter");
  const last = (await recordedCalls(page))
    .filter((call) => call.command === "dap_breakpoints")
    .at(-1);
  expect(
    (last?.args as { request?: { breakpoints?: Array<Record<string, unknown>> } })?.request
      ?.breakpoints?.[0],
  ).toMatchObject({ condition: "x > 1", hit_condition: "2" });

  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
  expect(results.violations, JSON.stringify(results.violations, null, 2)).toEqual([]);
});

// ── gaps-dap-source: source-pane breakpoint editing, log points, run-to-cursor, inline values ──

/** Emit one engine `dap.output` frame the way the engine's SSE stream would deliver it. */
async function emitDapOutput(
  page: Parameters<typeof installBridge>[0],
  text: string,
  line: number | null = null,
): Promise<void> {
  await page.evaluate(
    ({ text, line }) => {
      const bridge = (
        window as unknown as {
          __CODEDON_E2E__?: { emitEvent?: (frame: unknown) => void };
        }
      ).__CODEDON_E2E__;
      bridge?.emitEvent?.({
        kind: "event",
        event: {
          id: "evt_dap_output_0001",
          seq: 90,
          type: "dap.output",
          workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
          ts: "2026-12-03T15:00:00.000Z",
          payload: {
            session: "dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
            category: "console",
            text,
            ...(line === null ? {} : { line }),
          },
        },
      });
    },
    { text, line },
  );
}

test("edits a breakpoint from the source pane: F9, condition/hit/log fields and the console", async ({
  page,
}) => {
  await installBridge(page);
  await page.goto("/");
  await openDock(page);
  const dock = page.getByRole("region", { name: "Debug" }).first();
  await dock.getByRole("button", { name: "Start", exact: true }).click();
  await expect(dock.getByRole("status").first()).toContainText("Paused");

  const source = dock.getByRole("region", { name: "Source" });
  await expect(source).toBeVisible();
  // The stop sets the selected line; the arrow keys move it (no mouse needed for the keyboard path).
  const code = dock.locator(".cd-dap-source");
  await code.focus();
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowDown");
  await expect(source).toContainText("line 5 selected");
  await expect(source.locator('[data-dap-source-line="5"]')).toHaveAttribute(
    "data-dap-source-cursor",
    "true",
  );

  // F9 on the focused source pane sets the breakpoint at the selected line (the engine route is the
  // same one the gutter and the table use).
  await page.keyboard.press("F9");
  const marker = source.getByRole("button", { name: /^Remove breakpoint at line 5 \(Verified\)$/ });
  await expect(marker).toHaveAttribute("aria-pressed", "true");
  const breakpointCalls = (await recordedCalls(page)).filter(
    (call) => call.command === "dap_breakpoints",
  );
  expect(
    (breakpointCalls.at(-1)?.args as { request?: { path?: string; breakpoints?: unknown[] } })
      ?.request,
  ).toMatchObject({ path: "README.md", breakpoints: [{ line: 5, enabled: true }] });

  // The inline editor is the source pane's edit path: condition, hit count and the log message.
  const condition = source.getByRole("textbox", { name: "Condition for README.md:5" });
  const hit = source.getByRole("textbox", { name: "Hit count for README.md:5" });
  const log = source.getByRole("textbox", { name: "Log message for README.md:5" });
  await condition.fill("x > 1");
  await condition.press("Enter");
  await hit.fill("2");
  await hit.press("Enter");
  await log.fill("items = {items}");
  await log.press("Enter");
  const last = (await recordedCalls(page))
    .filter((call) => call.command === "dap_breakpoints")
    .at(-1);
  expect(
    (last?.args as { request?: { breakpoints?: Array<Record<string, unknown>> } })?.request
      ?.breakpoints?.[0],
  ).toMatchObject({
    line: 5,
    condition: "x > 1",
    hit_condition: "2",
    log_message: "items = {items}",
  });
  // The state is a word (log point + verification), never a colour alone.
  await expect(source).toContainText("Log point · Verified");

  // A log-point hit is a `dap.output` console line; the dock renders the engine's frame.
  await emitDapOutput(page, "logpoint: items = [1, 2, 3]", 5);
  const transcript = page.getByRole("log", { name: "Debug output" });
  await expect(transcript).toContainText("logpoint: items = [1, 2, 3]");

  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
  expect(results.violations, JSON.stringify(results.violations, null, 2)).toEqual([]);
});

test("runs to the source pane's selected line with Ctrl+F10 and reports the engine outcome", async ({
  page,
  browserName,
}) => {
  test.skip(
    process.env.CI === "true" && browserName !== "chromium",
    "the WebKit CI proxy drops the paused stack after the chord; the Chromium/WebView2 path covers it",
  );
  await installBridge(page);
  await page.goto("/");
  await openDock(page);
  const dock = page.getByRole("region", { name: "Debug" }).first();
  await dock.getByRole("button", { name: "Start", exact: true }).click();
  await expect(dock.getByRole("status").first()).toContainText("Paused");

  const source = dock.getByRole("region", { name: "Source" });
  // The paused status can paint before the adapter's stack frames arrive; only then does the
  // source pane have a selected frame for ArrowDown to move.
  await expect(page.getByRole("list", { name: "Stack frames" }).getByRole("button")).toHaveCount(2);
  await dock.locator(".cd-dap-source").focus();
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Control+F10");
  // The run-to-cursor response can land before a slow WebKit repaints the paused stack; wait for
  // the frame buttons to settle again before reading the source pane.
  await expect(page.getByRole("list", { name: "Stack frames" }).getByRole("button")).toHaveCount(
    2,
    { timeout: 15_000 },
  );
  const runCall = (await recordedCalls(page))
    .filter((call) => call.command === "dap_run_to_cursor")
    .at(-1);
  expect(
    (runCall?.args as { request?: { path?: string; line?: number; generation?: number } })?.request,
  ).toMatchObject({ path: "README.md", line: 4 });
  await expect(source).toContainText("Run to cursor: continuing to README.md:4");
  // The engine's real outcome arrives as a console line (no client-synthesised stop).
  await emitDapOutput(page, "Run to cursor: stopped at README.md:4.", 4);
  await expect(page.getByRole("log", { name: "Debug output" })).toContainText(
    "Run to cursor: stopped at README.md:4.",
  );

  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
  expect(results.violations, JSON.stringify(results.violations, null, 2)).toEqual([]);
});

test("shows inline values at the stopped line", async ({ page }) => {
  await installBridge(page);
  await page.goto("/");
  await openDock(page);
  const dock = page.getByRole("region", { name: "Debug" }).first();
  await dock.getByRole("button", { name: "Start", exact: true }).click();
  await expect(dock.getByRole("status").first()).toContainText("Paused");

  const source = dock.getByRole("region", { name: "Source" });
  await expect(source).toContainText("items = [1, 2, 3]");
  await expect(source).toContainText("n = 3");
  const inlineCall = (await recordedCalls(page))
    .filter((call) => call.command === "dap_inline_values")
    .at(-1);
  expect(
    (inlineCall?.args as { request?: { frame?: number; line?: number } })?.request,
  ).toMatchObject({ frame: 1000, line: 3 });

  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
  expect(results.violations, JSON.stringify(results.violations, null, 2)).toEqual([]);
});

test("documents the unsupported adapter honestly: no inline values, read-only log field, typed run-to-cursor refusal", async ({
  page,
}) => {
  await installBridge(page, { dapDepth: "limited" });
  await page.goto("/");
  await openDock(page);
  const dock = page.getByRole("region", { name: "Debug" }).first();
  await dock.getByRole("button", { name: "Start", exact: true }).click();
  await expect(dock.getByRole("status").first()).toContainText("Paused");

  const source = dock.getByRole("region", { name: "Source" });
  // Inline values: the pane says the adapter does not advertise them; no round-trip is pretended.
  await expect(source).toContainText(
    "Inline values are unavailable: the adapter does not advertise supportsInlineValues.",
  );
  const inlineCalls = (await recordedCalls(page)).filter(
    (call) => call.command === "dap_inline_values",
  );
  expect(inlineCalls.length).toBe(0);

  // A breakpoint's log-message field is disabled with the reason (the engine would refuse typed).
  await dock.locator(".cd-dap-source").focus();
  await page.keyboard.press("F9");
  const log = source.getByRole("textbox", { name: "Log message for README.md:3" });
  await expect(log).toBeDisabled();
  await expect(log).toHaveAttribute("title", /log points/);

  // Run-to-cursor's typed refusal is shown verbatim, and nothing claims a stop happened.
  await page.keyboard.press("Control+F10");
  await expect(dock.getByRole("alert").first()).toContainText(
    "did not verify a temporary breakpoint",
  );

  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
  expect(results.violations, JSON.stringify(results.violations, null, 2)).toEqual([]);
});

// ── phase B4c: attach process browser, source rendering and filter conditions ─────────────────

test("attaches from the keyboard with a process selected in the attach tab", async ({ page }) => {
  await installBridge(page);
  await page.goto("/");
  await openDock(page);
  const dock = page.getByRole("region", { name: "Debug" }).first();
  const tabs = dock.getByRole("tablist", { name: "Session mode" });
  await expect(tabs.getByRole("tab", { name: "Launch" })).toHaveAttribute("aria-selected", "true");

  // Tabs are a real tablist: Right Arrow moves and selects the Attach tab (roving tabindex).
  await tabs.getByRole("tab", { name: "Launch" }).focus();
  await page.keyboard.press("ArrowRight");
  await expect(tabs.getByRole("tab", { name: "Attach" })).toHaveAttribute("aria-selected", "true");

  // The picker lists the engine's bounded process rows, including an honest unknown architecture.
  const table = dock.getByRole("table", { name: "Attachable processes" });
  await expect(table).toBeVisible();
  await expect(table).toContainText("python.exe");
  await expect(table).toContainText("codedon-fake-dap.exe");
  await expect(table).toContainText("unknown");

  // Filtering goes through the engine route, not a client filter.
  await page.getByRole("textbox", { name: "Filter processes by name or pid" }).fill("fake");
  await page.getByRole("button", { name: "Refresh processes" }).click();
  await expect(table).toContainText("codedon-fake-dap.exe");
  await expect(table).not.toContainText("python.exe");
  const processCall = (await recordedCalls(page))
    .filter((call) => call.command === "dap_processes")
    .at(-1);
  expect((processCall?.args as { query?: { filter?: string } })?.query?.filter).toBe("fake");

  // Select the process from the keyboard (the radio group is the AT path), then attach.
  const radio = page.getByRole("radio", {
    name: "Select process codedon-fake-dap.exe (pid 9001)",
  });
  await radio.focus();
  await page.keyboard.press("Space");
  await expect(radio).toBeChecked();
  await expect(dock.locator(".cd-dap-selected-process")).toContainText(
    "codedon-fake-dap.exe (pid 9001",
  );
  await dock.getByRole("button", { name: "Attach to selected process" }).click();
  await expect(dock.getByRole("status").first()).toContainText("Paused");
  const attachCall = (await recordedCalls(page))
    .filter((call) => call.command === "dap_session_create")
    .at(-1);
  const request = (
    attachCall?.args as {
      request?: { request?: string; adapter?: string; config?: Record<string, unknown> };
    }
  )?.request;
  expect(request?.request).toBe("attach");
  expect(request?.adapter).toBe("python");
  // The picker wrote the pid under the adapter's spelling, not a fabricated one.
  expect(request?.config?.processId).toBe(9001);

  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
  expect(results.violations, JSON.stringify(results.violations, null, 2)).toEqual([]);
});

test("renders the selected frame's source with a highlighted line and a clickable path", async ({
  page,
}) => {
  await installBridge(page);
  await page.goto("/");
  await openDock(page);
  const dock = page.getByRole("region", { name: "Debug" }).first();
  await dock.getByRole("button", { name: "Start", exact: true }).click();
  await expect(dock.getByRole("status").first()).toContainText("Paused");

  const source = dock.getByRole("region", { name: "Source" });
  await expect(source).toBeVisible();
  await expect(source).toContainText("debug source line 3");
  await expect(source.locator('[data-dap-source-line="3"]')).toHaveAttribute(
    "aria-current",
    "true",
  );
  const pathButton = source.getByRole("button", { name: "Open README.md in the editor" });
  await expect(pathButton).toBeVisible();

  // Keyboard frame navigation: Down Arrow selects the next frame and the source highlight follows
  // its line (frame two is line 1).
  const frames = page.getByRole("list", { name: "Stack frames" });
  await frames.getByRole("button").first().focus();
  await page.keyboard.press("ArrowDown");
  await expect(source.locator('[data-dap-source-line="1"]')).toHaveAttribute(
    "aria-current",
    "true",
  );

  // The source box is focusable and scrolls with the keyboard; End moves to the last line.
  const code = dock.locator(".cd-dap-source");
  await code.focus();
  await page.keyboard.press("End");
  const scrolled = await code.evaluate((element) => element.scrollTop);
  expect(scrolled).toBeGreaterThan(0);
  await page.keyboard.press("Home");
  expect(await code.evaluate((element) => element.scrollTop)).toBe(0);

  // The path is clickable and opens the file in the editor at the stopped line.
  await pathButton.click();
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (call) =>
          call.command === "document_open" &&
          (call.args as { query?: { path?: string } })?.query?.path === "README.md",
      ),
    )
    .toBe(true);

  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
  expect(results.violations, JSON.stringify(results.violations, null, 2)).toEqual([]);
});

test("edits exception-filter conditions and remembers them per workspace", async ({ page }) => {
  await installBridge(page);
  await page.goto("/");
  await openDock(page);
  const dock = page.getByRole("region", { name: "Debug" }).first();

  // With no session the edit is persisted through dap_config_set (the next-session truth).
  const condition = page.getByRole("textbox", { name: /^Condition for raised/ });
  await expect(condition).toBeVisible();
  await condition.fill("y > 1");
  await condition.press("Enter");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (call) =>
          call.command === "dap_config_set" &&
          JSON.stringify(
            (call.args as { request?: { exception_filter_options?: unknown } })?.request
              ?.exception_filter_options,
          ).includes("y > 1"),
      ),
    )
    .toBe(true);

  // The remembered condition is sent when the session starts...
  await dock.getByRole("button", { name: "Start", exact: true }).click();
  await expect(dock.getByRole("status").first()).toContainText("Paused");
  const startCall = (await recordedCalls(page))
    .filter((call) => call.command === "dap_session_create")
    .at(-1);
  expect(
    (startCall?.args as { request?: { exception_filter_options?: unknown } })?.request
      ?.exception_filter_options,
  ).toEqual([{ filter: "raised", condition: "y > 1" }]);

  // ...and a live edit reaches setExceptionBreakpoints with the condition, not just the id.
  const liveCondition = page.getByRole("textbox", { name: "Condition for Raised Exceptions" });
  await liveCondition.fill("z > 2");
  await liveCondition.press("Enter");
  await expect
    .poll(async () =>
      (await recordedCalls(page)).some(
        (call) =>
          call.command === "dap_exception_breakpoints" &&
          JSON.stringify(
            (call.args as { request?: { filter_options?: unknown } })?.request?.filter_options,
          ).includes("z > 2"),
      ),
    )
    .toBe(true);

  const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa"]).analyze();
  expect(results.violations, JSON.stringify(results.violations, null, 2)).toEqual([]);
});
