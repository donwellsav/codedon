/**
 * The keymap matcher and recorder (phase B6) — the TypeScript half of `codedon-config`.
 *
 * One Rust parser resolves `keymap.json` into a snapshot; this module never parses the file. It
 * normalises a `keydown` into the canonical chord grammar, matches it against the snapshot's
 * resolved bindings (contexts, precedence, sequences), and provides the pending-sequence state
 * machine. `contract/keymap-vectors.json` is the shared conformance fixture: the Vitest test replays
 * it through this module and fails if Rust and TypeScript disagree.
 *
 * The old web handler owned a third hand-written chord list; now chords come from the snapshot and
 * the palette/menu read the same one (research §5.2/§5.8).
 */

/** The resolved snapshot shape `keymap_get` returns (snake_case, like the contract). */
export interface KeymapBinding {
  command: string;
  sequence: string;
  display: string;
  accelerator?: string;
  context: KeymapContext;
  source: "default" | "user" | "legacy";
  group: number;
}

export type KeymapContext =
  "global" | "workspace" | "panel" | "search" | "editor" | "terminal" | "dialog";

export interface KeymapProblem {
  code: string;
  severity: "error" | "warning" | "info";
  message: string;
  binding?: string;
}

export interface KeymapConflict {
  sequence: string;
  context: KeymapContext;
  commands: string[];
  winner: string;
  severity: "error";
}

/** A chord the platform reserves for the OS/webview (refused when recording). */
export interface ReservedKeymapChord {
  sequence: string;
  reason: string;
  platform?: "macos";
}

export interface KeymapSnapshot {
  schema: string;
  platform: string;
  bindings: KeymapBinding[];
  menu_accelerators: Record<string, string>;
  conflicts: KeymapConflict[];
  problems: KeymapProblem[];
  reserved: ReservedKeymapChord[];
  sources: Array<{
    layer: string;
    path?: string;
    digest?: string;
    present: boolean;
    bindings: number;
  }>;
  user_binding_count: number;
}

/** The context depths (must equal `codedon_config::keymap::Context::depth`). */
export const CONTEXT_DEPTH: Record<KeymapContext, number> = {
  global: 0,
  workspace: 1,
  panel: 2,
  search: 3,
  editor: 4,
  terminal: 5,
  dialog: 6,
};

/** Every context, in precedence order (the Settings → Keys "when" choices). */
export const KEYMAP_CONTEXTS: KeymapContext[] = [
  "global",
  "workspace",
  "panel",
  "search",
  "editor",
  "terminal",
  "dialog",
];

/** A human label for a context ("when" a binding applies). */
export function contextLabel(context: KeymapContext): string {
  switch (context) {
    case "global":
      return "Anywhere";
    case "workspace":
      return "Workspace open";
    case "panel":
      return "Panel focused";
    case "search":
      return "Search focused";
    case "editor":
      return "Editor focused";
    case "terminal":
      return "Terminal focused";
    case "dialog":
      return "Dialog open";
  }
}

/** The canonical modifier flags of a parsed chord. */
export interface ChordMods {
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
  meta: boolean;
  portability: boolean;
}

export type ChordKey =
  | { kind: "char"; value: string }
  | { kind: "named"; value: string }
  | { kind: "function"; value: string }
  | { kind: "code"; value: string };

export interface ParsedChord {
  mods: ChordMods;
  key: ChordKey;
  physical: boolean;
  canonical: string;
}

const NAMED_KEYS: Record<string, string> = {
  backquote: "Backquote",
  minus: "Minus",
  equal: "Equal",
  bracketleft: "BracketLeft",
  bracketright: "BracketRight",
  backslash: "Backslash",
  semicolon: "Semicolon",
  quote: "Quote",
  comma: "Comma",
  period: "Period",
  slash: "Slash",
  tab: "Tab",
  enter: "Enter",
  escape: "Escape",
  space: "Space",
  backspace: "Backspace",
  delete: "Delete",
  insert: "Insert",
  home: "Home",
  end: "End",
  pageup: "PageUp",
  pagedown: "PageDown",
  arrowup: "ArrowUp",
  arrowdown: "ArrowDown",
  arrowleft: "ArrowLeft",
  arrowright: "ArrowRight",
};

const CHAR_CODES: Record<string, string> = {
  "`": "Backquote",
  "-": "Minus",
  "=": "Equal",
  "[": "BracketLeft",
  "]": "BracketRight",
  "\\": "Backslash",
  ";": "Semicolon",
  "'": "Quote",
  ",": "Comma",
  ".": "Period",
  "/": "Slash",
};

const CODE_CHARS: Record<string, string> = Object.fromEntries(
  Object.entries(CHAR_CODES).map(([character, code]) => [code, character]),
);

/** The W3C physical code for a logical key (equals the Rust mapping). */
export function keyCode(key: ChordKey): string | null {
  switch (key.kind) {
    case "char": {
      const value = key.value;
      if (/^[A-Za-z]$/.test(value)) {
        return `Key${value.toUpperCase()}`;
      }
      if (/^[0-9]$/.test(value)) {
        return `Digit${value}`;
      }
      return CHAR_CODES[value] ?? null;
    }
    case "named":
      return key.value;
    case "function":
      return key.value;
    case "code":
      return key.value;
  }
}

/** Parse one canonical chord (`Mod+Shift+P`, `[KeyP]`, `F1`). */
export function parseChord(text: string): ParsedChord {
  const trimmed = text.trim();
  if (trimmed.length === 0) {
    throw new Error("an empty chord is not a binding");
  }
  const parts = trimmed.split("+");
  const keyPart = parts.pop();
  if (keyPart === undefined) {
    throw new Error("no key");
  }
  const mods: ChordMods = {
    ctrl: false,
    alt: false,
    shift: false,
    meta: false,
    portability: false,
  };
  for (const part of parts) {
    switch (part.trim().toLowerCase()) {
      case "ctrl":
      case "control":
      case "ctl":
        mods.ctrl = true;
        break;
      case "alt":
      case "option":
      case "opt":
        mods.alt = true;
        break;
      case "shift":
        mods.shift = true;
        break;
      case "meta":
      case "cmd":
      case "command":
      case "super":
      case "win":
        mods.meta = true;
        break;
      case "mod":
        mods.portability = true;
        break;
      default:
        throw new Error(`\`${part}\` is not a modifier`);
    }
  }
  if (mods.portability && (mods.ctrl || mods.meta)) {
    throw new Error("`Mod` cannot be combined with Ctrl/Meta");
  }
  const key = parseKey(keyPart.trim());
  return { mods, key, physical: key.kind === "code", canonical: canonicalChord({ mods, key }) };
}

function parseKey(text: string): ChordKey {
  if (text.length === 0) {
    throw new Error("no key after the modifiers");
  }
  if (text.startsWith("[") && text.endsWith("]")) {
    const code = text.slice(1, -1);
    if (!/^[A-Za-z0-9]+$/.test(code)) {
      throw new Error(`\`${code}\` is not a W3C key code`);
    }
    return { kind: "code", value: code };
  }
  const named = NAMED_KEYS[text.toLowerCase()];
  if (named !== undefined) {
    return { kind: "named", value: named };
  }
  const functionKey = /^f(\d{1,2})$/i.exec(text);
  if (functionKey !== null) {
    const number = Number(functionKey[1]);
    if (number >= 1 && number <= 24) {
      return { kind: "function", value: `F${number}` };
    }
  }
  if (text.length === 1 && /[A-Za-z0-9`\-=[\]\\;',./]/.test(text)) {
    return { kind: "char", value: /[A-Za-z]/.test(text) ? text.toUpperCase() : text };
  }
  throw new Error(`\`${text}\` is not a key`);
}

/** Serialize mods + key to the canonical text (mirrors the Rust order: Mod first). */
export function canonicalChord(chord: { mods: ChordMods; key: ChordKey }): string {
  const parts: string[] = [];
  if (chord.mods.portability) {
    parts.push("Mod");
  }
  if (chord.mods.ctrl) {
    parts.push("Ctrl");
  }
  if (chord.mods.alt) {
    parts.push("Alt");
  }
  if (chord.mods.shift) {
    parts.push("Shift");
  }
  if (chord.mods.meta) {
    parts.push("Meta");
  }
  parts.push(keyText(chord.key));
  return parts.join("+");
}

function keyText(key: ChordKey): string {
  switch (key.kind) {
    case "char":
      return key.value === " " ? "Space" : key.value;
    case "named":
      return key.value;
    case "function":
      return key.value;
    case "code":
      return `[${key.value}]`;
  }
}

/** Effective modifiers on a platform (`Mod` expands to Meta on macOS, Ctrl elsewhere). */
function effectiveMods(mods: ChordMods, platform: string): ChordMods {
  if (!mods.portability) {
    return mods;
  }
  return platform === "macos"
    ? { ...mods, meta: true, portability: false }
    : { ...mods, ctrl: true, portability: false };
}

/** The platform display text (`Ctrl+Shift+P` / `⇧⌘P`), matching the Rust `Chord::display`. */
export function displayChord(canonical: string, platform: string): string {
  return canonical
    .split(" ")
    .map((stroke) => {
      const parsed = parseChord(stroke);
      const mods = effectiveMods(parsed.mods, platform);
      const key = keyText(parsed.key);
      if (platform === "macos") {
        return `${mods.ctrl ? "⌃" : ""}${mods.alt ? "⌥" : ""}${mods.shift ? "⇧" : ""}${mods.meta ? "⌘" : ""}${key}`;
      }
      const parts: string[] = [];
      if (mods.ctrl) {
        parts.push("Ctrl");
      }
      if (mods.alt) {
        parts.push("Alt");
      }
      if (mods.shift) {
        parts.push("Shift");
      }
      if (mods.meta) {
        parts.push("Meta");
      }
      parts.push(key);
      return parts.join("+");
    })
    .join(" ");
}

/** The native-menu accelerator (`CmdOrCtrl+Shift+P`), matching the Rust `Chord::accelerator`. */
export function acceleratorChord(canonical: string): string {
  const parsed = parseChord(canonical);
  const parts: string[] = [];
  if (parsed.mods.portability) {
    parts.push("CmdOrCtrl");
  }
  if (parsed.mods.ctrl) {
    parts.push("Ctrl");
  }
  if (parsed.mods.alt) {
    parts.push("Alt");
  }
  if (parsed.mods.shift) {
    parts.push("Shift");
  }
  if (parsed.mods.meta) {
    parts.push("Meta");
  }
  if (parsed.key.kind === "char" && /^[A-Za-z0-9]$/.test(parsed.key.value)) {
    parts.push(parsed.key.value.toUpperCase());
  } else {
    parts.push(keyCode(parsed.key) ?? keyText(parsed.key));
  }
  return parts.join("+");
}

/** A `keydown`-shaped event (the structural subset the matcher needs). */
export interface KeyboardEventLike {
  key: string;
  code: string;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  metaKey: boolean;
  isComposing?: boolean;
}

const MODIFIER_KEYS = new Set(["Shift", "Control", "Meta", "Alt", "AltGraph", "CapsLock", "Fn"]);

/** Turn a `keydown` into the canonical chord, or `null` for a pure modifier/IME event. */
export function chordFromEvent(event: KeyboardEventLike): string | null {
  if (event.isComposing === true || MODIFIER_KEYS.has(event.key) || event.key === "Dead") {
    return null;
  }
  const key = keyFromEvent(event);
  if (key === null) {
    return null;
  }
  const mods: ChordMods = {
    // AltGraph is a character producer, not a modifier (research §5.2).
    ctrl: event.ctrlKey && event.key !== "AltGraph",
    alt: event.altKey,
    shift: event.shiftKey,
    meta: event.metaKey,
    portability: false,
  };
  return canonicalChord({ mods, key });
}

/**
 * The logical key of an event. A shifted symbol (US layout) is reduced to the physical key's base
 * character so `Shift+1` records as `Shift+1`, and letters use their uppercase logical form.
 */
export function keyFromEvent(event: KeyboardEventLike): ChordKey | null {
  const code = event.code;
  const digit = /^Digit(\d)$/.exec(code);
  if (digit !== null && event.key.length === 1) {
    return { kind: "char", value: digit[1]! };
  }
  if (CODE_CHARS[code] !== undefined) {
    return { kind: "char", value: CODE_CHARS[code]! };
  }
  const letter = /^Key([A-Z])$/.exec(code);
  if (letter !== null) {
    return { kind: "char", value: letter[1]! };
  }
  if (/^F(\d{1,2})$/.test(code)) {
    return { kind: "function", value: code };
  }
  if (code in NAMED_KEYS || Object.values(NAMED_KEYS).includes(code)) {
    return { kind: "named", value: NAMED_KEYS[code.toLowerCase()] ?? code };
  }
  if (event.key.length === 1) {
    const parsed = parseKey(event.key);
    return parsed;
  }
  return null;
}

/**
 * Resolve `Mod` in a binding sequence to the platform's real modifier, so it compares with the
 * canonical chord a `keydown` produces (`Ctrl+K` on Windows, `Meta+K` on macOS). Keymap files stay
 * cross-platform; only comparison is platform-specific.
 */
export function platformSequence(sequence: string, platform: string): string {
  return sequence
    .split(" ")
    .map((stroke) => {
      const parsed = parseChord(stroke);
      return canonicalChord({ mods: effectiveMods(parsed.mods, platform), key: parsed.key });
    })
    .join(" ");
}

/** A resolved binding as the matcher sees it. */
export interface BindingMatch {
  command: string;
  sequence: string;
  context: KeymapContext;
  group: number;
  source: KeymapBinding["source"];
}

/**
 * The binding that wins for a sequence in the current context stack: the deepest context, then the
 * later group (the same rule as the Rust resolver).
 */
export function matchSequence(
  snapshot: KeymapSnapshot,
  sequence: string,
  contexts: KeymapContext[],
): BindingMatch | null {
  let winner: BindingMatch | null = null;
  for (const binding of snapshot.bindings) {
    if (platformSequence(binding.sequence, snapshot.platform) !== sequence) {
      continue;
    }
    const applies = binding.context === "global" || contexts.includes(binding.context);
    if (!applies) {
      continue;
    }
    const candidate: BindingMatch = {
      command: binding.command,
      sequence: binding.sequence,
      context: binding.context,
      group: binding.group,
      source: binding.source,
    };
    if (winner === null) {
      winner = candidate;
      continue;
    }
    const depth = CONTEXT_DEPTH[candidate.context];
    const winnerDepth = CONTEXT_DEPTH[winner.context];
    if (depth > winnerDepth || (depth === winnerDepth && candidate.group >= winner.group)) {
      winner = candidate;
    }
  }
  return winner;
}

/**
 * Is there a binding whose sequence starts with `prefix` and is longer? Used by the pending-state
 * machine to decide between "wait" and "dispatch now".
 */
export function hasLongerBinding(snapshot: KeymapSnapshot, prefix: string): boolean {
  return snapshot.bindings.some((binding) => {
    const sequence = platformSequence(binding.sequence, snapshot.platform);
    return sequence !== prefix && sequence.startsWith(`${prefix} `);
  });
}

/** The pending-sequence window (Zed's 1 s, research §5.3). */
export const SEQUENCE_TIMEOUT_MS = 1000;

/** What the matcher decided. */
export type MatchDecision =
  { kind: "dispatch"; command: string } | { kind: "pending"; prefix: string } | { kind: "none" };

/**
 * The pending-sequence state machine: feed canonical chords, get a decision. The caller owns the
 * timer (`tick(now)`), blur/escape (`cancel()`) and the status-bar announcement.
 */
export class SequenceMatcher {
  private pending: string[] = [];
  private startedAt = 0;

  constructor(
    private readonly snapshot: KeymapSnapshot,
    private readonly contexts: () => KeymapContext[],
    private readonly now: () => number,
    private readonly windowMs: number = SEQUENCE_TIMEOUT_MS,
  ) {}

  /** Feed one chord. */
  feed(chord: string): MatchDecision {
    this.tick();
    const candidate = [...this.pending, chord].join(" ");
    const exact = matchSequence(this.snapshot, candidate, this.contexts());
    if (exact !== null && !hasLongerBinding(this.snapshot, candidate)) {
      this.reset();
      return { kind: "dispatch", command: exact.command };
    }
    if (hasLongerBinding(this.snapshot, candidate)) {
      if (this.pending.length === 0) {
        this.startedAt = this.now();
      }
      this.pending.push(chord);
      return { kind: "pending", prefix: this.pending.join(" ") };
    }
    if (exact !== null) {
      this.reset();
      return { kind: "dispatch", command: exact.command };
    }
    // A half-typed sequence that no longer matches: cancel and let the key through.
    this.reset();
    return { kind: "none" };
  }

  /** The pending prefix (for the status bar), or null. */
  pendingPrefix(): string | null {
    return this.pending.length === 0 ? null : this.pending.join(" ");
  }

  /** Drop the pending prefix (Escape, blur, focus loss). */
  cancel(): void {
    this.reset();
  }

  /** Expire the pending prefix after the window. Returns true when it expired. */
  tick(): boolean {
    if (this.pending.length === 0) {
      return false;
    }
    if (this.now() - this.startedAt >= this.windowMs) {
      this.reset();
      return true;
    }
    return false;
  }

  private reset(): void {
    this.pending = [];
    this.startedAt = 0;
  }
}

/** The display text for a command from the snapshot (defaults to the binding's own display). */
export function commandChords(snapshot: KeymapSnapshot | null, command: string): string[] {
  if (snapshot === null) {
    return [];
  }
  return snapshot.bindings
    .filter((binding) => binding.command === command && binding.context === "global")
    .map((binding) => binding.display);
}

/** The highest-precedence display chord for a command (the palette hint). */
export function primaryChord(snapshot: KeymapSnapshot | null, command: string): string | null {
  const chords = commandChords(snapshot, command);
  return chords.length === 0 ? null : chords[chords.length - 1]!;
}
