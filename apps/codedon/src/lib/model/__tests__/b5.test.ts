/**
 * Phase B5 view-model tests: the task picker's argv parsing, the tool cards' consent gating, the
 * convert sheet's caps, the recipes list's honest empty state, the scan grouping and the dock's
 * toggle rules.
 *
 * These are the same functions the panels call; no React, no IPC.
 */
import { describe, expect, it } from "vitest";

import type { SecurityScanResponse } from "../../api/generated/SecurityScanResponse";
import type { TaskView } from "../../api/generated/TaskView";
import type { ToolActionView } from "../../api/generated/ToolActionView";
import type { ToolView } from "../../api/generated/ToolView";
import {
  appendOutput,
  decodedBase64Bytes,
  convertFilenameValid,
  convertTargetValid,
  droppedRows,
  filterTasks,
  groupTasks,
  lastRunRows,
  parseTaskArgs,
  recipeLastRunRows,
  recipeRunRequest,
  recipesEmptyNote,
  scanGroups,
  scanRowText,
  scanSentence,
  taskActionState,
  taskCommandPreview,
  taskKindLabel,
  taskRunRequest,
  toolActionState,
  toolRunBody,
  toolStatusLabel,
  toolStatusTone,
  validateConvert,
  MAX_CONVERT_BYTES,
} from "../b5";
import {
  activateDock,
  closeDock,
  dockAnnouncement,
  dockInitialState,
  dockPanelLabel,
  dockTabById,
  openDock,
  toggleDock,
} from "../dock";

function task(overrides: Partial<TaskView> = {}): TaskView {
  return {
    id: "cargo:test",
    kind: "test",
    label: "Test",
    command: ["cargo", "test"],
    cwd: "",
    needs_args: false,
    detected_from: ["Cargo.toml"],
    ...overrides,
  };
}

function action(overrides: Partial<ToolActionView> = {}): ToolActionView {
  return {
    id: "install",
    label: "Install",
    tier: "mutating",
    enabled: true,
    needs_consent: true,
    ...overrides,
  };
}

function tool(overrides: Partial<ToolView> = {}): ToolView {
  return {
    id: "rea",
    name: "REA",
    purpose: "A reverse-engineering MCP server.",
    licence: "MIT",
    status: "needs_install",
    source: "missing",
    detection: {},
    docs: [],
    actions: [action()],
    notes: ["the pin is recorded; the package is installed on demand"],
    consent_granted: false,
    prompt: "Install REA to use it.",
    ...overrides,
  };
}

describe("the task picker", () => {
  it("parses an argument line into argv values, never a command string", () => {
    expect(parseTaskArgs("")).toEqual({ args: [], error: null });
    expect(parseTaskArgs("--release")).toEqual({ args: ["--release"], error: null });
    expect(parseTaskArgs('--name "two words" --flag')).toEqual({
      args: ["--name", "two words", "--flag"],
      error: null,
    });
    // `;`, `|`, `$HOME` and backticks are ordinary characters inside one value; there is no shell.
    expect(parseTaskArgs("; rm -rf /").args).toEqual([";", "rm", "-rf", "/"]);
    expect(parseTaskArgs("$HOME `id` | tee").args).toEqual(["$HOME", "`id`", "|", "tee"]);
    // A backslash escapes the next character inside quotes and is literal outside them.
    expect(parseTaskArgs('"a\\"b"')).toEqual({ args: ['a"b'], error: null });
    expect(parseTaskArgs("a\\b")).toEqual({ args: ["a\\b"], error: null });
    // Unbalanced quotes are a typed error, not a silent guess.
    expect(parseTaskArgs('--name "unclosed')).toEqual({
      args: [],
      error: "the argument line has an unclosed double quote",
    });
    expect(parseTaskArgs('""').args).toEqual([""]);
  });

  it("builds a run request the engine re-validates", () => {
    const plain = task();
    const withArgs = task({
      id: "just:test",
      kind: "just",
      label: "Test recipe",
      needs_args: true,
    });
    const { request, error } = taskRunRequest("workspace:ws-1", withArgs, '-- --exact "a b"');
    expect(error).toBeNull();
    expect(request).toEqual({
      root: "workspace:ws-1",
      task_id: "just:test",
      args: ["--", "--exact", "a b"],
    });
    // An argument given to a task that declares none is refused in the UI with a sentence.
    const refused = taskRunRequest("workspace:ws-1", plain, "--release");
    expect(refused.request).toBeNull();
    expect(refused.error).toContain("takes no arguments");
    // The quoting error propagates.
    expect(taskRunRequest("workspace:ws-1", plain, '"').error).toContain("unclosed");
  });

  it("groups and filters by the closed kind vocabulary", () => {
    const tasks = [
      task({ id: "custom:fmt", kind: "script", label: "Format" }),
      task({ id: "cargo:test", kind: "test", label: "Test" }),
      task({ id: "node:build", kind: "build", label: "Build" }),
      task({ id: "weird:x", kind: "nonsense", label: "Weird" }),
    ];
    const groups = groupTasks(tasks);
    expect(groups.map((group) => group.kind)).toEqual(["build", "test", "script"]);
    expect(groups[2]?.tasks.map((entry) => entry.id)).toEqual(["custom:fmt", "weird:x"]);
    expect(taskKindLabel("just")).toBe("Just");
    expect(taskKindLabel("something-new")).toBe("Script");
    expect(filterTasks(tasks, "build").map((entry) => entry.id)).toEqual(["node:build"]);
    expect(filterTasks(tasks, "")).toHaveLength(4);
    expect(taskCommandPreview(tasks[0] as TaskView)).toBe("cargo test");
  });

  it("disables Run with a reason, never a dead control", () => {
    expect(taskActionState(task(), null)).toEqual({
      enabled: false,
      reason: "open or register a workspace first",
    });
    expect(taskActionState(null, "workspace:ws-1").reason).toBe("pick a task first");
    expect(taskActionState(task(), "workspace:ws-1")).toEqual({ enabled: true, reason: null });
  });
});

describe("the tool cards", () => {
  it("maps the closed status vocabulary to a word and a tone", () => {
    const statuses = [
      "ready",
      "needs_build",
      "needs_install",
      "installed",
      "unavailable",
      "missing",
    ];
    for (const status of statuses) {
      expect(toolStatusLabel(status)).not.toBe("");
      expect(toolStatusTone(status)).toMatch(/^(ok|warn|info|error|muted)$/);
    }
    expect(toolStatusLabel("missing")).toBe("Missing");
    expect(toolStatusTone("something-else")).toBe("muted");
  });

  it("gates a mutating action on the grant and the confirm token", () => {
    const install = action();
    const granted = tool({ consent_granted: true });
    expect(toolActionState(granted, install)).toEqual({ enabled: true, reason: null });
    expect(toolActionState(tool(), install)).toEqual({
      enabled: false,
      reason: "grant consent for the mutating/network tier first",
    });
    expect(toolRunBody(install, true)).toEqual({ confirm: "call", error: null });
    expect(toolRunBody(install, false).error).toContain("grant consent");
    // A read-only action carries no token requirement.
    const readOnly = action({ id: "connect", needs_consent: false, tier: "read_only" });
    expect(toolRunBody(readOnly, false)).toEqual({ error: null });
    expect(toolActionState(tool(), readOnly)).toEqual({ enabled: true, reason: null });
    // A disabled action states its own reason.
    const disabled = action({ id: "analyze", enabled: false, hint: "build the CLI first" });
    expect(toolActionState(granted, disabled)).toEqual({
      enabled: false,
      reason: "build the CLI first",
    });
  });

  it("renders the engine's last run, or nothing when there is none", () => {
    expect(lastRunRows(tool())).toEqual([]);
    const rows = lastRunRows(
      tool({
        last_run: {
          job: "job-1",
          action: "install",
          started_at: "2026-12-02T00:00:00.000Z",
          finished_at: "2026-12-02T00:01:00.000Z",
          exit_code: 0,
          ok: true,
        },
      }),
    );
    expect(rows).toContainEqual({ label: "Job", value: "job-1" });
    expect(rows).toContainEqual({ label: "Exit code", value: "0" });
    expect(rows).toContainEqual({ label: "Outcome", value: "succeeded" });
  });
});

describe("the convert sheet", () => {
  it("enforces the filename rule and the 5 MiB decoded cap", () => {
    expect(convertFilenameValid("report.docx")).toBe(true);
    expect(convertFilenameValid("report.md")).toBe(true);
    expect(convertFilenameValid("../report.docx")).toBe(false);
    expect(convertFilenameValid("dir/report.docx")).toBe(false);
    expect(convertFilenameValid("report.pdf")).toBe(false);
    expect(convertFilenameValid(".hidden.docx")).toBe(false);
    expect(convertFilenameValid(`a${"b".repeat(121)}.docx`)).toBe(false);
    // base64's 4/3 expansion: `AA==` is one byte, `AAAA` is three, padding is not payload.
    expect(decodedBase64Bytes("")).toBe(0);
    expect(decodedBase64Bytes("AA==")).toBe(1);
    expect(decodedBase64Bytes("AAAA")).toBe(3);
    expect(decodedBase64Bytes("AAA=")).toBe(2);
  });

  it("validates before the upload and phrases the blocked states", () => {
    const capabilities = null;
    expect(validateConvert("", "report.md", "html", "", capabilities).error).toContain("workspace");
    expect(
      validateConvert("workspace:ws-1", "report.pdf", "html", "", capabilities).error,
    ).toContain("filename");
    expect(validateConvert("workspace:ws-1", "report.md", "pdf", "", capabilities).error).toContain(
      "target",
    );
    expect(convertTargetValid("html", null)).toBe(true);
    expect(convertTargetValid("pdf", null)).toBe(false);
    const huge = "A".repeat(Math.ceil(((MAX_CONVERT_BYTES + 1) * 4) / 3) + 4);
    expect(
      validateConvert("workspace:ws-1", "report.md", "html", huge, capabilities).error,
    ).toContain("5 MiB");
    const ok = validateConvert("workspace:ws-1", "report.md", "html", "IyBoZWxsbw==", capabilities);
    expect(ok.error).toBeNull();
    expect(ok.request).toEqual({
      root: "workspace:ws-1",
      filename: "report.md",
      target: "html",
      content_base64: "IyBoZWxsbw==",
    });
    // The target list is the sidecar's when it answered.
    expect(
      convertTargetValid("txt", {
        server: null,
        tools: [],
        targets: [{ id: "txt", label: "Plain text", from: ["md"] }],
        capabilities: null,
        available: true,
      }),
    ).toBe(true);
  });

  it("renders the dropped-content report and the result facts", () => {
    const response = {
      ok: true,
      target: "md",
      filename: "report.md",
      content: "# hi",
      dropped: [{ kind: "images", reason: "the markdown target cannot embed them" }],
      report: {},
      bytes: 4,
      server_version: "2.0.0",
    };
    expect(droppedRows(response).rows).toHaveLength(1);
    expect(droppedRows(response).sentence).toContain("1 piece");
    expect(droppedRows({ ...response, dropped: [] }).sentence).toBe("nothing was dropped");
  });
});

describe("the recipes view", () => {
  it("says why the list is empty and what a run needs", () => {
    expect(recipesEmptyNote(false, "no library root is configured")).toContain("no library root");
    expect(recipesEmptyNote(true, undefined)).toContain("no recipe crates");
    expect(recipeRunRequest(true, false).error).toContain("grant consent");
    expect(recipeRunRequest(false, true).request).toEqual({
      wait: false,
      allow_network: false,
      confirm: "call",
    });
    const recipe = {
      id: "psd-roundtrip",
      title: "PSD round trip",
      closure: ["craft-psd"],
      last_run: {
        job: "job-2",
        recipe: "psd-roundtrip",
        ran_at: "2026-12-02T00:00:00.000Z",
        allow_network: false,
        exit_code: 0,
      },
    };
    const rows = recipeLastRunRows(recipe);
    expect(rows).toContainEqual({ label: "Network", value: "offline" });
    expect(rows).toContainEqual({ label: "Exit code", value: "0" });
    expect(recipeLastRunRows({ id: "x", title: "x", closure: [] })).toEqual([]);
  });
});

describe("the security scan table", () => {
  const response: SecurityScanResponse = {
    root: "workspace:ws-1",
    findings: [
      { path: "src/bad.ts", kind: "content", line: 3, rule: "aws_access_key_id" },
      { path: "src/worse.ts", kind: "content", line: 1, rule: "aws_access_key_id" },
      { path: "id_rsa", kind: "filename", line: 0, rule: "private_key_file" },
    ],
    total: 3,
    scanned_files: 12,
    skipped: [{ path: "blob.bin", reason: "binary" }],
    skipped_total: 1,
    truncated: false,
    scanned_at: "2026-12-02T00:00:00.000Z",
    notice: "the matched text is never returned",
  };

  it("groups by kind+rule and sentences the counts", () => {
    const groups = scanGroups(response);
    expect(groups[0]).toMatchObject({ rule: "aws_access_key_id", kind: "content", count: 2 });
    expect(groups[0]?.files).toEqual(["src/bad.ts", "src/worse.ts"]);
    expect(scanSentence(response)).toBe("3 finding(s) in 12 scanned file(s); 1 skipped");
    expect(scanSentence({ ...response, truncated: true })).toContain("truncated");
    expect(scanRowText({ path: "src/bad.ts", line: 3, kind: "content", rule: "jwt" })).toBe(
      "src/bad.ts:3 — jwt",
    );
    expect(
      scanRowText({ path: "id_rsa", line: 0, kind: "filename", rule: "private_key_file" }),
    ).toBe("id_rsa — private_key_file");
  });
});

describe("the output tail", () => {
  it("appends a chunk and trims from the front at the cap", () => {
    expect(appendOutput("", "line\n")).toBe("line\n");
    const big = "x".repeat(300 * 1024);
    const tail = appendOutput(big, "end");
    expect(tail.length).toBe(256 * 1024);
    expect(tail.endsWith("end")).toBe(true);
  });
});

describe("the shared dock", () => {
  it("has the B5 tabs and B4's Debug tab, each with a panel label", () => {
    // Phase B8.2 mounts the terminal as the fifth dock panel.\n    expect(DOCK_TABS.map((tab) => tab.id)).toEqual(["tasks", "tools", "output", "debug", "terminal"]);
    expect(dockPanelLabel("output")).toBe("Output");
    expect(dockPanelLabel("tasks")).toBe("Tasks");
    expect(dockTabById("nope")).toBeNull();
  });

  it("toggles, opens, activates and closes with one rule", () => {
    const closed = dockInitialState;
    expect(closed.open).toBe(false);
    const tasks = toggleDock(closed, "tasks");
    expect(tasks).toEqual({ open: true, active: "tasks" });
    // Toggling the active tab closes the dock…
    expect(toggleDock(tasks, "tasks").open).toBe(false);
    // …while toggling another tab switches to it.
    expect(toggleDock(tasks, "tools")).toEqual({ open: true, active: "tools" });
    expect(openDock(closed, "debug")).toEqual({ open: true, active: "debug" });
    expect(closeDock(tasks)).toEqual({ open: false, active: "tasks" });
    expect(activateDock(closed, "output")).toEqual({ open: true, active: "output" });
  });

  it("announces a change once, in words", () => {
    expect(dockAnnouncement(dockInitialState, dockInitialState)).toBeNull();
    expect(dockAnnouncement({ open: true, active: "tasks" }, dockInitialState)).toBe(
      "Tasks panel opened in the bottom dock.",
    );
    expect(dockAnnouncement({ open: true, active: "tools" }, { open: true, active: "tasks" })).toBe(
      "Tools panel opened in the bottom dock.",
    );
    expect(dockAnnouncement(dockInitialState, { open: true, active: "tools" })).toBe(
      "Bottom dock closed.",
    );
  });
});
