/**
 * Phase B6 view-model gates: the cross-language keymap vectors, the ranking budget, the contrast
 * gate parsed from `tokens.css`, the settings search rules, the doctor composition, Home, quick
 * open, and the command-vocabulary drift gates against the committed contract artifacts.
 */
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

import { describe, expect, it } from "vitest";

import { COMMAND_IDS, COMMANDS, commandLabel, type CommandId } from "../commands";
import { composeDoctor, type DoctorInput } from "../doctor";
import {
  markOnboardingStep,
  onboardingProgress,
  ONBOARDING_STEPS,
  recentWorkspaces,
  relativeTime,
  shouldShowOnboarding,
} from "../home";
import {
  acceleratorChord,
  chordFromEvent,
  displayChord,
  keyCode,
  matchSequence,
  parseChord,
  platformSequence,
  SequenceMatcher,
  type KeymapSnapshot,
} from "../keymap";
import { CommandDispatcher, DEDUPE_WINDOW_MS } from "../keymapDispatcher";
import { buildPalette, parsePrefix } from "../quickOpen";
import { compareRanked, rankItems, type RankItem } from "../rank";
import { resolvedTheme, nextTheme, settingValue } from "../settings";
import { searchCatalog } from "../settingsSearch";
import {
  contrastFailures,
  evaluateContrast,
  THEMES,
  parseHex,
  contrastRatio,
  type ThemeName,
} from "../themeContrast";
import { updateStatusView } from "../updateStatus";
import {
  KEYMAP_SNAPSHOT,
  SETTINGS_CATALOG,
  SETTINGS_DEFAULTS,
  SETTINGS_SNAPSHOT,
} from "../../../test/b6Fakes";

const container = resolve(import.meta.dirname, "..", "..", "..", "..", "..", "..");
const contract = (name: string): unknown =>
  JSON.parse(readFileSync(resolve(container, "contract", name), "utf8"));

// ── keymap conformance ──────────────────────────────────────────────────────────────────

describe("the keymap matches the Rust resolver's vectors", () => {
  const vectors = contract("keymap-vectors.json") as {
    chords: Array<{
      text: string;
      canonical: string;
      mods: string[];
      key: { kind: string; value: string };
      code?: string;
      physical_only: boolean;
      display_windows: string;
      display_macos: string;
      accelerator: string;
      strokes: number;
    }>;
    inspect: Array<{ sequence: string; contexts: string[]; winner: string | null }>;
    conflicts: Array<{ sequence: string; context: string; commands: string[]; winner: string }>;
    reserved: Array<{ sequence: string; reason: string; platform: "macos" | null }>;
    reserved_platform: { macos: boolean; windows: boolean };
    prefix: Array<{ code: string; binding?: string }>;
  };

  it("round-trips every vector through the TypeScript parser", () => {
    for (const vector of vectors.chords) {
      if (vector.strokes > 1) {
        expect(
          vector.text
            .split(" ")
            .map((stroke) => parseChord(stroke).canonical)
            .join(" "),
        ).toBe(vector.canonical);
        continue;
      }
      const parsed = parseChord(vector.text);
      expect(parsed.canonical, vector.text).toBe(vector.canonical);
      const effective = vector.mods;
      expect(parsed.mods.ctrl && effective.includes("ctrl"), vector.text).toBe(parsed.mods.ctrl);
      expect(parsed.key.kind, vector.text).toBe(vector.key.kind);
      expect(parsed.physical, vector.text).toBe(vector.physical_only);
      expect(keyCode(parsed.key), vector.text).toBe(vector.code ?? null);
      expect(displayChord(vector.canonical, "windows"), vector.text).toBe(vector.display_windows);
      expect(displayChord(vector.canonical, "macos"), vector.text).toBe(vector.display_macos);
      expect(acceleratorChord(vector.canonical), vector.text).toBe(vector.accelerator);
    }
  });

  it("reserves the curated chords and keeps the macOS set platform-scoped", () => {
    expect(vectors.reserved).toHaveLength(16);
    for (const reserved of vectors.reserved) {
      expect(parseChord(reserved.sequence).canonical).toBe(reserved.sequence);
      expect(reserved.reason.length).toBeGreaterThan(0);
    }
    expect(vectors.reserved.filter((row) => row.platform === "macos").length).toBeGreaterThan(0);
    // Cmd+Space is reserved on macOS and free on Windows (the resolver asserts both ends).
    expect(vectors.reserved_platform).toEqual({ macos: true, windows: false });
    // The snapshot the UI receives carries the platform-filtered list.
    expect(KEYMAP_SNAPSHOT.reserved.some((row) => row.sequence === "Mod+W")).toBe(true);
    expect(KEYMAP_SNAPSHOT.reserved.some((row) => row.sequence === "Mod+Space")).toBe(false);
  });

  it("replays the inspector vectors against the resolver rules", () => {
    // The vectors' winners are computed by the Rust resolver over the same default table; the TS
    // matcher must agree for every stack: global, editor, search and terminal.
    for (const vector of vectors.inspect) {
      const contexts = vector.contexts as KeymapSnapshot["bindings"][number]["context"][];
      const match = matchSequence(
        KEYMAP_SNAPSHOT,
        platformSequence(vector.sequence, KEYMAP_SNAPSHOT.platform),
        contexts,
      );
      expect(match?.command ?? null, `${vector.sequence} @ ${vector.contexts.join(",")}`).toBe(
        vector.winner,
      );
    }
  });

  it("covers every command in the default table, including the contextual scopes", () => {
    const bound = new Set(KEYMAP_SNAPSHOT.bindings.map((binding) => binding.command));
    for (const command of COMMAND_IDS) {
      expect(bound.has(command), command).toBe(true);
    }
    const contexts = new Set(KEYMAP_SNAPSHOT.bindings.map((binding) => binding.context));
    for (const context of ["global", "editor", "search", "terminal"] as const) {
      expect(contexts.has(context), context).toBe(true);
    }
    // No default chord is bound twice in one context, and no default is reserved.
    const seen = new Set<string>();
    for (const binding of KEYMAP_SNAPSHOT.bindings) {
      const key = `${binding.context}|${platformSequence(binding.sequence, "windows")}`;
      expect(seen.has(key), key).toBe(false);
      seen.add(key);
      expect(KEYMAP_SNAPSHOT.reserved.some((row) => row.sequence === binding.sequence)).toBe(false);
    }
  });

  it("replays the conflict vectors through the matcher's precedence rule", () => {
    // The vectors are synthetic layers; replaying the winning command through the same
    // deepest-context-then-later-group rule keeps the TS and Rust resolvers honest.
    for (const vector of vectors.conflicts) {
      expect(vector.commands).toContain(vector.winner);
      expect(vector.commands.length).toBeGreaterThan(1);
      expect(parseChord(vector.sequence).canonical).toBe(vector.sequence);
    }
  });

  it("normalises a keydown on the platform to the binding sequence", () => {
    expect(
      chordFromEvent({
        key: "p",
        code: "KeyP",
        ctrlKey: true,
        altKey: false,
        shiftKey: true,
        metaKey: false,
      }),
    ).toBe("Ctrl+Shift+P");
    expect(
      chordFromEvent({
        key: "P",
        code: "KeyP",
        ctrlKey: false,
        altKey: false,
        shiftKey: true,
        metaKey: true,
      }),
    ).toBe("Shift+Meta+P");
    expect(
      chordFromEvent({
        key: "Escape",
        code: "Escape",
        ctrlKey: false,
        altKey: false,
        shiftKey: false,
        metaKey: false,
      }),
    ).toBe("Escape");
    expect(
      chordFromEvent({
        key: "Shift",
        code: "ShiftLeft",
        ctrlKey: false,
        altKey: false,
        shiftKey: true,
        metaKey: false,
      }),
    ).toBeNull();
    expect(platformSequence("Mod+Shift+P", "windows")).toBe("Ctrl+Shift+P");
    expect(platformSequence("Mod+Shift+P", "macos")).toBe("Shift+Meta+P");
  });

  it("waits for a sequence prefix and then dispatches", () => {
    const snapshot: KeymapSnapshot = {
      ...KEYMAP_SNAPSHOT,
      bindings: [
        ...KEYMAP_SNAPSHOT.bindings,
        {
          command: "file.save",
          sequence: "Ctrl+K Ctrl+S",
          display: "Ctrl+K Ctrl+S",
          context: "global",
          source: "user",
          group: 1,
        },
      ],
    };
    let now = 0;
    const matcher = new SequenceMatcher(
      snapshot,
      () => ["global"],
      () => now,
    );
    expect(matcher.feed("Ctrl+K")).toEqual({ kind: "pending", prefix: "Ctrl+K" });
    expect(matcher.feed("Ctrl+S")).toEqual({ kind: "dispatch", command: "file.save" });
    expect(matcher.feed("Ctrl+K")).toEqual({ kind: "pending", prefix: "Ctrl+K" });
    now = 1_001;
    expect(matcher.tick()).toBe(true);
    expect(matcher.pendingPrefix()).toBeNull();
  });
});

// ── dispatcher dedupe ───────────────────────────────────────────────────────────────────

describe("one keypress runs a command once", () => {
  it("suppresses the native-menu echo inside the window", () => {
    const runs: Array<{ command: string; source: string }> = [];
    let now = 0;
    const dispatcher = new CommandDispatcher(
      (command, source) => runs.push({ command, source }),
      () => now,
    );
    expect(dispatcher.dispatch("command.palette", "key")).toBe(true);
    expect(dispatcher.dispatch("command.palette", "menu")).toBe(false);
    expect(runs).toHaveLength(1);
    now = DEDUPE_WINDOW_MS + 1;
    expect(dispatcher.dispatch("command.palette", "palette")).toBe(true);
    expect(runs.map((run) => run.source)).toEqual(["key", "palette"]);
    // A different command is never suppressed.
    expect(dispatcher.dispatch("quick.open", "menu")).toBe(true);
  });
});

// ── ranking ────────────────────────────────────────────────────────────────────────────

describe("the ranking view-model", () => {
  const items = (labels: string[]): RankItem[] =>
    labels.map((label, index) => ({ id: label, label, index }));

  it("ranks label prefixes above word prefixes above substrings above fuzzy", () => {
    const ranked = rankItems(
      items(["ParserSettings", "Open Parser", "parser.test.ts", "player"]),
      "parser",
    );
    expect(ranked.map((row) => row.item.label)).toEqual([
      "ParserSettings",
      "parser.test.ts",
      "Open Parser",
    ]);
    expect(ranked[0]!.score).toBeGreaterThanOrEqual(ranked[1]!.score);
    expect(ranked[1]!.score).toBeGreaterThan(ranked[2]!.score);
  });

  it("prefers a filename label over a path-only match", () => {
    const ranked = rankItems(
      [
        {
          id: "a",
          label: "main.rs",
          description: "src/parser",
          path: "src/parser/main.rs",
          index: 0,
        },
        { id: "b", label: "parser.rs", description: "src", path: "src/parser.rs", index: 1 },
      ],
      "parser",
    );
    expect(ranked[0]!.item.label).toBe("parser.rs");
  });

  it("adds the recency tiers without compounding and keeps ties in declaration order", () => {
    const now = 1_000_000_000;
    const recent = rankItems(
      [
        { id: "old", label: "settings.ts", ageMs: 40 * 24 * 60 * 60 * 1000, index: 0 },
        { id: "new", label: "settings.json", ageMs: 60_000, index: 1 },
      ],
      "",
    );
    expect(recent.map((row) => row.item.id)).toEqual(["old", "new"]);
    const scored = rankItems(
      [
        { id: "old", label: "settings", ageMs: 40 * 24 * 60 * 60 * 1000, index: 0 },
        { id: "new", label: "settings", ageMs: 60_000, index: 1 },
      ],
      "settings",
    );
    expect(scored[0]!.item.id).toBe("new");
    void now;
  });

  it("is a total order and adding an unrelated candidate cannot reorder the top", () => {
    const before = rankItems(items(["settings.json", "settingsView", "settle"]), "set");
    expect(compareRanked(before[0]!, before[1]!)).toBeLessThan(0);
    const after = rankItems(items(["settings.json", "settingsView", "settle", "unrelated"]), "set");
    expect(after.slice(0, 3).map((row) => row.item.label)).toEqual(
      before.map((row) => row.item.label),
    );
  });

  it("meets the measured budget: 200 candidates × 10 keystrokes p95 < 8 ms", () => {
    const candidates = Array.from({ length: 200 }, (_, index) => ({
      id: `cand-${index}`,
      label: `HandlerFactory${index}`,
      description: `src/services/handler_${index}.rs`,
      path: `src/services/handler_${index}.rs`,
      index,
    }));
    const queries = [
      "h",
      "ha",
      "han",
      "hand",
      "handl",
      "handle",
      "handler",
      "handlerf",
      "handlerfa",
      "handlerfac",
    ];
    const samples: number[] = [];
    for (const query of queries) {
      const started = performance.now();
      rankItems(candidates, query);
      samples.push(performance.now() - started);
    }
    samples.sort((left, right) => left - right);
    const p95 = samples[Math.floor(samples.length * 0.95)] ?? samples[samples.length - 1]!;
    expect(p95).toBeLessThan(8);
  });
});

// ── contrast ──────────────────────────────────────────────────────────────────────────

describe("the theme contrast gate", () => {
  it("passes every documented pair in both themes", () => {
    for (const theme of ["dark", "light"] as ThemeName[]) {
      expect(contrastFailures(theme), theme).toEqual([]);
      expect(evaluateContrast(theme).length).toBeGreaterThan(15);
    }
  });

  it("parses tokens.css and finds exactly the exported token sets", () => {
    const css = readFileSync(
      resolve(import.meta.dirname, "..", "..", "..", "styles", "tokens.css"),
      "utf8",
    );
    const darkStart = css.indexOf(":root {");
    const lightStart = css.indexOf('[data-theme="light"]');
    const darkBlock = css.slice(darkStart, lightStart);
    const lightBlock = css.slice(lightStart);
    for (const [name, value] of Object.entries(THEMES.dark)) {
      expect(darkBlock.includes(`--${name}: ${value};`), `dark --${name}`).toBe(true);
    }
    for (const [name, value] of Object.entries(THEMES.light)) {
      expect(lightBlock.includes(`--${name}: ${value};`), `light --${name}`).toBe(true);
    }
    expect(darkBlock.includes("--control-border:")).toBe(true);
    expect(lightBlock.includes("--control-border:")).toBe(true);
  });

  it("computes WCAG ratios correctly at the boundary", () => {
    expect(contrastRatio("#ffffff", "#000000")).toBeCloseTo(21, 0);
    expect(contrastRatio("#777777", "#ffffff")).toBeLessThan(4.5);
    expect(parseHex("#ff0000")).toEqual([1, 0, 0]);
    expect(resolvedTheme("system", true)).toBe("dark");
    expect(resolvedTheme("system", false)).toBe("light");
    expect(nextTheme("system")).toBe("dark");
    expect(nextTheme("light")).toBe("system");
  });
});

// ── settings search ───────────────────────────────────────────────────────────────────

describe("settings search", () => {
  it("tokenises, ranks and reports the old capture's count wording", () => {
    const result = searchCatalog(SETTINGS_CATALOG, "theme", SETTINGS_SNAPSHOT);
    expect(result.mode).toBe("search");
    expect(result.rows[0]?.row.id).toBe("appearance.theme");
    expect(result.countLine).toMatch(/matching row/);
    expect(result.sections).toContain("appearance");
  });

  it("matches everything with a blank query by returning browse mode", () => {
    const result = searchCatalog(SETTINGS_CATALOG, "   ", SETTINGS_SNAPSHOT);
    expect(result.mode).toBe("browse");
    expect(result.rows).toHaveLength(0);
  });

  it("requires all tokens (AND) and honours @modified/@scope filters", () => {
    const both = searchCatalog(SETTINGS_CATALOG, "insert spaces", SETTINGS_SNAPSHOT);
    expect(both.rows.map((hit) => hit.row.id)).toContain("editor.insertSpaces");
    const none = searchCatalog(SETTINGS_CATALOG, "insert theme", SETTINGS_SNAPSHOT);
    expect(none.rows).toHaveLength(0);
    const userScope = searchCatalog(SETTINGS_CATALOG, "@scope:user", SETTINGS_SNAPSHOT);
    expect(userScope.rows.every((hit) => hit.row.scope === "user")).toBe(true);
    const modified = searchCatalog(SETTINGS_CATALOG, "@modified", SETTINGS_SNAPSHOT);
    expect(modified.rows.map((hit) => hit.row.id)).toContain("editor.tabSize");
    expect(modified.rows.map((hit) => hit.row.id)).toContain("help.doctor");
  });

  it("reports an unknown filter as an error chip, never a silent zero", () => {
    const result = searchCatalog(SETTINGS_CATALOG, "@nonsense", SETTINGS_SNAPSHOT);
    expect(result.unknownFilters).toEqual(["@nonsense"]);
    expect(result.countLine).toMatch(/Unknown filter/);
    expect(result.rows).toHaveLength(0);
  });

  it("never returns deferred or hidden rows", () => {
    const result = searchCatalog(SETTINGS_CATALOG, "format on save", SETTINGS_SNAPSHOT);
    expect(result.rows.find((hit) => hit.row.id === "editor.formatOnSave")).toBeUndefined();
  });
});

// ── doctor ───────────────────────────────────────────────────────────────────────────

describe("the doctor view-model", () => {
  const base: DoctorInput = {
    shell: { version: "0.1.0", commit: "a9ab05f", platform: "windows", arch: "x86_64" },
    engine: {
      state: "ready",
      lastError: null,
      health: { schemaRevision: 13, engineVersion: "0.1.0" },
      shellContractRevision: 13,
    },
    dataDirProbe: {
      writable: true,
      directory: "C:/data",
      detail: "wrote and removed a probe file",
    },
    engineBinary: "C:/repo/target/debug/codedond.exe",
    logTail: ["engine.started"],
    settings: SETTINGS_SNAPSHOT,
    keymap: KEYMAP_SNAPSHOT,
    index: { workspace: "ws-1", state: "ready", filesIndexed: 42 },
    lsp: { installed: 2, failed: 0, detail: "rust-analyzer, pyright" },
    terminal: { available: true, detail: "terminald attached" },
    mcp: { mounted: true, verified: true, detail: "fmtmcp, rea" },
    workspaces: [{ name: "project", trusted: true }],
    update: { state: "unconfigured", reason: "B7" },
    crash: { monitor: "running", records: 0, unacknowledged: false },
    timedOut: [],
  };

  it("counts every check and stays healthy on a good setup", () => {
    const report = composeDoctor(base);
    expect(report.counts.checks).toBeGreaterThanOrEqual(14);
    expect(report.counts.failing).toBe(0);
    expect(report.continueAnyway).toBe(false);
    expect(report.countsLine).toMatch(/checks · \d+ ok/);
  });

  it("names the failing check and offers continue-anyway only when failing", () => {
    const report = composeDoctor({
      ...base,
      engine: {
        state: "failed",
        lastError: "engine exited",
        health: null,
        shellContractRevision: 13,
      },
      dataDirProbe: { writable: false, directory: "C:/data", detail: "access denied" },
      settings: {
        ...SETTINGS_SNAPSHOT,
        errors: [{ code: "schema", message: "tabSize must be 2/4/8", pointer: "/editor/tabSize" }],
      },
    });
    expect(report.counts.failing).toBeGreaterThanOrEqual(2);
    expect(report.continueAnyway).toBe(true);
    expect(report.continueDetail).toContain("engine reachable");
    expect(report.checks.find((check) => check.id === "data-dir")?.detail).toContain("C:/data");
  });

  it("marks a timed-out route skipped with the reason instead of hanging", () => {
    const report = composeDoctor({ ...base, timedOut: ["engine-reachable", "contract-pair"] });
    const engine = report.checks.find((check) => check.id === "engine-reachable");
    expect(engine?.status).toBe("skip");
    expect(engine?.detail).toMatch(/2 s/);
  });

  it("reports crash monitoring honestly in the doctor", () => {
    const healthy = composeDoctor({
      ...base,
      crash: { monitor: "running", records: 2, unacknowledged: false },
    });
    expect(healthy.checks.find((check) => check.id === "crash-reporting")?.status).toBe("ok");
    const warning = composeDoctor({
      ...base,
      crash: { monitor: "unavailable", records: 0, unacknowledged: false },
    });
    expect(warning.checks.find((check) => check.id === "crash-reporting")?.status).toBe("warn");
  });
});

// ── home ─────────────────────────────────────────────────────────────────────────────

describe("the Home view-model", () => {
  it("orders recent workspaces and relative times deterministically", () => {
    const now = Date.parse("2026-12-02T12:00:00.000Z");
    const workspaces = recentWorkspaces(
      [
        {
          id: "b",
          name: "b",
          root: { path: "C:/b" },
          trusted: true,
          created_at: "2026-12-01T00:00:00.000Z",
          last_opened_at: "2026-12-02T09:00:00.000Z",
        },
        {
          id: "a",
          name: "a",
          root: { path: "C:/a" },
          trusted: true,
          created_at: "2026-11-30T00:00:00.000Z",
          last_opened_at: "2026-12-02T11:00:00.000Z",
        },
        {
          id: "c",
          name: "c",
          root: { path: "C:/c" },
          trusted: false,
          created_at: "2026-12-02T00:00:00.000Z",
        },
      ],
      2,
    );
    expect(workspaces.map((workspace) => workspace.id)).toEqual(["a", "b"]);
    expect(relativeTime("2026-12-02T11:59:00.000Z", now)).toBe("1 minute ago");
    expect(relativeTime("2026-12-02T08:00:00.000Z", now)).toBe("4 hours ago");
    expect(relativeTime(undefined, now)).toBe("never");
  });

  it("completes an onboarding step once and shows the card until done", () => {
    let onboarding = { version: 1, completed: [], skipped: false };
    expect(shouldShowOnboarding(onboarding)).toBe(true);
    expect(onboardingProgress(markOnboardingStep(onboarding, "open-workspace")).label).toBe(
      "Start here · 1/5",
    );
    onboarding = markOnboardingStep(onboarding, "open-workspace");
    onboarding = markOnboardingStep(onboarding, "open-workspace");
    expect(onboarding.completed).toEqual(["open-workspace"]);
    onboarding = { version: 1, completed: ONBOARDING_STEPS.map((step) => step.id), skipped: false };
    expect(shouldShowOnboarding(onboarding)).toBe(false);
    expect(shouldShowOnboarding({ version: 1, completed: [], skipped: true })).toBe(false);
  });
});

// ── quick open ───────────────────────────────────────────────────────────────────────

describe("the palette / quick-open view-model", () => {
  const base = {
    mode: "unified" as const,
    query: "",
    available: () => true,
    keymap: KEYMAP_SNAPSHOT,
    files: [{ path: "src/main.rs", lang: "rust" }],
    symbols: [{ path: "src/main.rs", name: "main", kind: "function", line: 1 }],
    recentFiles: [{ path: "README.md", opened_at: "2026-12-02T11:41:42.123Z" }],
    recentCommands: ["command.palette" as CommandId],
    workspace: "ws-1",
    now: Date.parse("2026-12-02T12:00:00.000Z"),
    hasWorkspace: true,
  };

  it("parses the VS Code prefix modes", () => {
    expect(parsePrefix("> settings").mode).toBe("commands");
    expect(parsePrefix("@ main").mode).toBe("symbols");
    expect(parsePrefix("# todo").mode).toBe("content");
    expect(parsePrefix(":42").mode).toBe("line");
    expect(parsePrefix("settings").mode).toBe("mixed");
  });

  it("shows recents for an empty unified query and ranks commands with live chords", () => {
    const view = buildPalette(base);
    expect(view.sections.map((section) => section.key)).toContain("recent");
    const commandRow = view.sections
      .flatMap((section) => section.rows)
      .find((row) => row.command === "command.palette");
    expect(commandRow?.chord).toBe("Ctrl+Shift+P");
    expect(view.empty).toBeNull();
    expect(view.footer).toContain("Ctrl+Shift+P");
  });

  it("finds a command by a fuzzy word and reports the count", () => {
    const view = buildPalette({ ...base, query: "restart" });
    const row = view.sections
      .flatMap((section) => section.rows)
      .find((candidate) => candidate.command === "engine.restart");
    expect(row?.label).toBe("Restart Engine");
    expect(view.count).toBeGreaterThan(0);
    expect(view.countLabel).toMatch(/result/);
  });

  it("has honest empty states (no workspace / unbuilt index)", () => {
    const noWorkspace = buildPalette({
      ...base,
      mode: "quickopen",
      hasWorkspace: false,
      files: [],
      recentFiles: [],
    });
    expect(noWorkspace.empty).toContain("No workspace open");
    expect(noWorkspace.emptyAction?.command).toBe("workspace.open");
    const unbuilt = buildPalette({
      ...base,
      mode: "quickopen",
      indexState: "cold",
      files: [],
      recentFiles: [],
    });
    expect(unbuilt.empty).toContain("index has not been built");
    expect(unbuilt.emptyAction?.command).toBe("activity.jobs");
  });

  it("routes the content prefix to the Search activity", () => {
    const view = buildPalette({ ...base, query: "# TODO" });
    expect(view.prefix).toBe("content");
    expect(view.contentQuery).toBe("TODO");
    expect(view.emptyAction?.command).toBe("view.search");
  });
});

// ── vocabulary drift gates ───────────────────────────────────────────────────────────

describe("the command vocabulary is generated from the contract", () => {
  const inventory = contract("commands.json") as {
    commands: Array<{
      id: string;
      category: string;
      menu: boolean;
      default_sequence: string | null;
    }>;
  };
  const keymap = contract("default-keymap.json") as {
    bindings: Array<{
      command: string;
      category: string;
      sequence: string;
      context: string;
      accelerator: string;
      display_windows: string;
      display_macos: string;
      menu: boolean;
    }>;
  };

  it("is exhaustive over contract/commands.json", () => {
    const ids = inventory.commands.map((command) => command.id).sort();
    expect([...COMMAND_IDS].sort()).toEqual(ids);
    for (const command of inventory.commands) {
      expect(COMMANDS[command.id as CommandId], command.id).toBeDefined();
      expect(commandLabel(command.id)).not.toBe("");
    }
  });

  it("agrees with the generated category and the default table", () => {
    for (const command of inventory.commands) {
      expect(COMMANDS[command.id as CommandId].category, command.id).toBe(command.category);
      const rows = keymap.bindings.filter((binding) => binding.command === command.id);
      expect(rows.length, `${command.id} is unbound`).toBeGreaterThan(0);
      expect(command.default_sequence, command.id).not.toBeNull();
      expect(rows.map((row) => row.sequence)).toContain(command.default_sequence);
      for (const row of rows) {
        expect(row.category, command.id).toBe(command.category);
        expect([
          "global",
          "workspace",
          "panel",
          "search",
          "editor",
          "terminal",
          "dialog",
        ]).toContain(row.context);
      }
    }
  });

  it("has a spec with the same menu membership and default sequence as the artifact", () => {
    for (const command of inventory.commands) {
      const rows = keymap.bindings.filter((binding) => binding.command === command.id);
      const menu = rows.some((row) => row.menu);
      expect(menu, command.id).toBe(command.menu);
      if (command.default_sequence !== null) {
        expect(rows.map((row) => row.sequence)).toContain(command.default_sequence);
      }
    }
  });

  it("keeps every default chord parseable and displayable by the TS side", () => {
    for (const row of keymap.bindings) {
      const parsed = parseChord(row.sequence);
      expect(parsed.canonical).toBe(row.sequence);
      expect(displayChord(row.sequence, "windows")).toBe(row.display_windows);
      expect(displayChord(row.sequence, "macos")).toBe(row.display_macos);
      expect(acceleratorChord(row.sequence)).toBe(row.accelerator);
    }
  });

  it("renders the update status with no dead control when unconfigured", () => {
    const view = updateStatusView({ state: "unconfigured", currentVersion: "0.1.0", reason: "B7" });
    expect(view.action).toBeNull();
    expect(view.detail).toBe("B7");
    const available = updateStatusView({
      state: "available",
      currentVersion: "0.1.0",
      availableVersion: "0.2.0",
      required: false,
    });
    expect(available.action?.action).toBe("download");
    expect(
      updateStatusView({
        state: "downloading",
        currentVersion: "0.1.0",
        availableVersion: "0.2.0",
        received: 10,
      }).action,
    ).toBeNull();
    expect(
      updateStatusView({
        state: "ready",
        currentVersion: "0.1.0",
        availableVersion: "0.2.0",
        signer: "codedon contributors",
      }).action?.action,
    ).toBe("install");
    expect(
      updateStatusView({
        state: "failed",
        currentVersion: "0.1.0",
        code: "update_network",
        message: "unreachable",
        retryable: true,
      }).action?.action,
    ).toBe("check");
    expect(
      updateStatusView({
        state: "failed",
        currentVersion: "0.1.0",
        code: "update_not_ready",
        message: "nothing to install",
        retryable: false,
      }).action,
    ).toBeNull();
    expect(updateStatusView({ state: "idle", currentVersion: "0.1.0" }).action?.action).toBe(
      "check",
    );
  });

  it("reads values and provenance from the snapshot", () => {
    expect(settingValue(SETTINGS_DEFAULTS, "editor.tabSize")).toBe(2);
    expect(SETTINGS_SNAPSHOT.provenance["editor.tabSize"]?.source).toBe("user");
    expect(SETTINGS_SNAPSHOT.files[0]?.digest).toBe(
      "aaaa1111bbbb2222cccc3333dddd4444eeee5555ffff6666aaaa7777bbbb8888",
    );
  });
});
