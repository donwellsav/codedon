/**
 * The Inspect view-model's unit tests: tree flattening, screenshot overlay geometry, the action
 * vocabulary, the keyboard chord parser, the consent gate and the honest empty states. No React and
 * no command layer here — these are the pure rules the component relies on.
 */
import { describe, expect, it } from "vitest";

import type { ComputerNodeView, ComputerWindowView } from "../computer";
import {
  auditSummary,
  availableActions,
  canSendRawInput,
  filterWindows,
  flattenTree,
  isUnavailable,
  overlayRect,
  parseKeyChord,
  targetRefusal,
  windowLabel,
} from "../computer";

function node(overrides: Partial<ComputerNodeView> = {}): ComputerNodeView {
  return {
    id: "0",
    role: "window",
    name: "Fake App",
    enabled: true,
    offscreen: false,
    patterns: [],
    children: [],
    ...overrides,
  };
}

function windowView(overrides: Partial<ComputerWindowView> = {}): ComputerWindowView {
  return {
    window_id: 9001,
    pid: 4242,
    process_name: "fakeapp.exe",
    title: "Fake App",
    class_name: "FakeWindowClass",
    bounds: { x: 40, y: 40, width: 480, height: 320 },
    visible: true,
    elevated: false,
    accessible: true,
    password_manager: false,
    ...overrides,
  };
}

describe("the Inspect view-model", () => {
  it("flattens only expanded branches", () => {
    const root = node({
      children: [
        node({ id: "0.0", role: "text", name: "Ready" }),
        node({
          id: "0.1",
          role: "group",
          name: "Details",
          children: [node({ id: "0.1.0", role: "button", name: "Open" })],
        }),
      ],
    });
    expect(flattenTree(root, new Set(["0"])).map((row) => row.node.id)).toEqual([
      "0",
      "0.0",
      "0.1",
    ]);
    expect(flattenTree(root, new Set(["0", "0.1"])).map((row) => row.node.id)).toEqual([
      "0",
      "0.0",
      "0.1",
      "0.1.0",
    ]);
    expect(flattenTree(null, new Set())).toEqual([]);
  });

  it("draws an element rectangle as a percentage of the window", () => {
    const shot = { x: 100, y: 50, width: 400, height: 200 };
    expect(overlayRect({ x: 200, y: 100, width: 100, height: 50 }, shot)).toEqual({
      left: 25,
      top: 25,
      width: 25,
      height: 25,
    });
    expect(overlayRect(undefined, shot)).toBeNull();
    expect(overlayRect({ x: 100, y: 50, width: 0, height: 10 }, shot)).toBeNull();
  });

  it("maps the advertised patterns to the action vocabulary", () => {
    expect(availableActions(node())).toEqual([]);
    expect(
      availableActions(
        node({
          patterns: ["invoke", "toggle", "set_value", "select", "expand_collapse", "scroll"],
        }),
      ),
    ).toEqual(["invoke", "toggle", "set_value", "select", "expand", "collapse", "scroll"]);
    expect(availableActions(node({ patterns: ["expand_collapse"] }))).toEqual([
      "expand",
      "collapse",
    ]);
  });

  it("refuses password-manager, elevated and inaccessible targets", () => {
    expect(targetRefusal(windowView())).toBeNull();
    expect(targetRefusal(windowView({ password_manager: true }))).toContain("password-manager");
    expect(targetRefusal(windowView({ elevated: true }))).toContain("elevated");
    expect(targetRefusal(windowView({ accessible: false }))).toContain("inaccessible");
  });

  it("labels and filters the window list", () => {
    expect(windowLabel(windowView())).toBe("fakeapp.exe — Fake App");
    expect(windowLabel(windowView({ title: "  " }))).toBe("fakeapp.exe — (no title)");
    const windows = [
      windowView(),
      windowView({ window_id: 9002, process_name: "KeePass.exe", title: "Vault" }),
    ];
    expect(filterWindows(windows, "keep")).toHaveLength(1);
    expect(filterWindows(windows, "  ")).toHaveLength(2);
  });

  it("gates raw input on consent and a payload", () => {
    expect(canSendRawInput(false, "hello")).toBe(false);
    expect(canSendRawInput(true, "   ")).toBe(false);
    expect(canSendRawInput(true, "hello")).toBe(true);
  });

  it("parses the bounded key chords and refuses system shortcuts", () => {
    expect(parseKeyChord("Enter")).toEqual({ modifiers: [], keys: ["enter"] });
    expect(parseKeyChord("Ctrl+Shift+Enter")).toEqual({
      modifiers: ["control", "shift"],
      keys: ["enter"],
    });
    expect(parseKeyChord("a")).toEqual({ modifiers: [], keys: ["a"] });
    expect(parseKeyChord("F12")).toEqual({ modifiers: [], keys: ["f12"] });
    expect(parseKeyChord("Ctrl+")).toHaveProperty("error");
    expect(parseKeyChord("Sleep")).toHaveProperty("error");
    expect(parseKeyChord("Alt+F4")).toEqual({
      error: "the chord is a system shortcut and is refused",
    });
    expect(parseKeyChord("Ctrl+Escape")).toHaveProperty("error");
  });

  it("summarises the action log without inventing history", () => {
    expect(auditSummary(null)).toContain("No audit read yet");
    expect(auditSummary({ entries: [], total: 0, retained: 0, truncated: false })).toContain(
      "No actions recorded",
    );
    const response = {
      entries: [
        {
          audit_id: "audit-1",
          at: "2026-12-03T14:00:00.000Z",
          tier: "t1",
          action: "set_value",
          window: 9001,
          sent: true,
          effect_verified: true,
          detail: "the value is now `Ada`",
        },
      ],
      total: 1,
      retained: 1,
      truncated: false,
    };
    expect(auditSummary(response)).toContain("1 recorded");
    expect(auditSummary(response)).toContain("1 verified");
  });

  it("recognises the typed unavailable driver", () => {
    const base = {
      platform: "macos",
      driver: "unsupported",
      available: false,
      tree: false,
      screenshot: false,
      semantic_actions: false,
      raw_input: false,
      waits: false,
      requires_consent: true,
      reason: "not shipped",
    };
    expect(
      isUnavailable({
        capabilities: base,
        safety: { tiers: [], password_managers: [], blocked_shortcuts: [], consent_per_call: true },
        audit_entries: 0,
        audit_log: "computer-audit.jsonl",
      }),
    ).toBe(true);
    expect(
      isUnavailable({
        capabilities: { ...base, available: true },
        safety: { tiers: [], password_managers: [], blocked_shortcuts: [], consent_per_call: true },
        audit_entries: 0,
        audit_log: "computer-audit.jsonl",
      }),
    ).toBe(false);
    expect(isUnavailable(null)).toBe(false);
  });
});
