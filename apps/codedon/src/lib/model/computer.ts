/**
 * The Inspect activity's wire shapes and view-model helpers (schema revision 22).
 *
 * The Rust `codedon-api` types are the contract; these interfaces are the renderer's local mirror
 * (the same approach `model/library.ts` uses: the generated bindings project the whole contract,
 * while a view keeps the handful of shapes it reads in one place, so a wire change is a compile
 * error here rather than an `any`). Every field name is the wire's `snake_case`.
 *
 * The helpers are pure and unit-tested: tree flattening for the virtualized list, the screenshot
 * overlay geometry, which semantic actions a node advertises, the consent gate, and the keyboard
 * chord parser. They never call a command — the view does.
 */

export interface ComputerBounds {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface ComputerWindowView {
  window_id: number;
  pid: number;
  process_name: string;
  title: string;
  class_name: string;
  bounds: ComputerBounds;
  visible: boolean;
  elevated: boolean;
  accessible: boolean;
  password_manager: boolean;
}

export interface ComputerWindowsResponse {
  windows: ComputerWindowView[];
  truncated: boolean;
}

export interface ComputerAppView {
  pid: number;
  name: string;
  window_count: number;
  elevated: boolean;
  password_manager: boolean;
}

export interface ComputerAppsResponse {
  apps: ComputerAppView[];
}

export interface ComputerNodeView {
  id: string;
  role: string;
  name: string;
  value?: string;
  enabled: boolean;
  offscreen: boolean;
  patterns: string[];
  bounds?: ComputerBounds;
  children: ComputerNodeView[];
}

export interface ComputerTreeResponse {
  snapshot: string;
  window: ComputerWindowView;
  root: ComputerNodeView;
  node_count: number;
  truncated: boolean;
  depth_truncated: boolean;
}

export interface ComputerScreenshotResponse {
  window: number;
  width: number;
  height: number;
  sha256: string;
  bounds: ComputerBounds;
  png_base64: string;
}

export type ComputerActionKind =
  "invoke" | "toggle" | "set_value" | "select" | "expand" | "collapse" | "scroll";

export type ComputerScrollAmount =
  "no_amount" | "small_increment" | "large_increment" | "small_decrement" | "large_decrement";

export interface ComputerReceiptView {
  driver: string;
  tier: string;
  action: string;
  window: number;
  element?: string;
  snapshot_before?: string;
  snapshot_after?: string;
  screenshot_sha256?: string;
  sent: boolean;
  effect_verified: boolean;
  detail: string;
  at: string;
  audit_id: string;
}

export interface ComputerActionResponse {
  receipt: ComputerReceiptView;
}

export interface ComputerTypeResponse {
  receipt: ComputerReceiptView;
}

export interface ComputerKeyResponse {
  receipt: ComputerReceiptView;
}

export interface ComputerWaitResponse {
  matched: boolean;
  waited_ms: number;
  snapshot: string;
  node_count: number;
}

export interface ComputerAuditEntryView {
  audit_id: string;
  at: string;
  tier: string;
  action: string;
  window: number;
  element?: string;
  sent: boolean;
  effect_verified: boolean;
  detail: string;
}

export interface ComputerAuditResponse {
  entries: ComputerAuditEntryView[];
  total: number;
  retained: number;
  truncated: boolean;
}

export interface ComputerCapabilitiesView {
  platform: string;
  driver: string;
  available: boolean;
  tree: boolean;
  screenshot: boolean;
  semantic_actions: boolean;
  raw_input: boolean;
  waits: boolean;
  requires_consent: boolean;
  reason?: string;
}

export interface ComputerTierView {
  tier: string;
  label: string;
  actions: string[];
  requires_consent: boolean;
}

export interface ComputerSafetyView {
  tiers: ComputerTierView[];
  password_managers: string[];
  blocked_shortcuts: string[];
  consent_per_call: boolean;
}

export interface ComputerStatusResponse {
  capabilities: ComputerCapabilitiesView;
  safety: ComputerSafetyView;
  audit_entries: number;
  audit_log: string;
}

/** `POST /v1/computer/tree` request. */
export interface ComputerTreeQuery {
  window: number;
  max_depth?: number;
  max_nodes?: number;
}

/** `GET /v1/computer/screenshot` query. */
export interface ComputerScreenshotQuery {
  window: number;
}

/** `POST /v1/computer/action` request (one UI Automation pattern on one snapshot element). */
export interface ComputerActionRequest {
  window: number;
  snapshot: string;
  element: string;
  action: ComputerActionKind;
  value?: string;
  horizontal?: ComputerScrollAmount;
  vertical?: ComputerScrollAmount;
}

/** `POST /v1/computer/type` request (tier T2; `consent` is required). */
export interface ComputerTypeRequest {
  window: number;
  text: string;
  element?: string;
  submit?: boolean;
  consent: boolean;
}

/** `POST /v1/computer/key` request (tier T2; `consent` is required). */
export interface ComputerKeyRequest {
  window: number;
  modifiers: Array<"shift" | "control" | "alt">;
  keys: string[];
  consent: boolean;
}

/** `POST /v1/computer/wait` request. */
export interface ComputerWaitRequest {
  window: number;
  kind: "text" | "enabled" | "window_title";
  text: string;
  timeout_ms?: number;
}

/** `GET /v1/computer/audit` query. */
export interface ComputerAuditQuery {
  window?: number;
  limit?: number;
  offset?: number;
}

/** One flattened row of the accessibility tree (the virtualized list's unit). */
export interface FlatNodeRow {
  node: ComputerNodeView;
  depth: number;
  expandable: boolean;
  expanded: boolean;
}

/**
 * Flatten the tree into rows, descending only into expanded nodes. A selected node whose ancestors
 * are collapsed is intentionally absent: the list shows what the user can see.
 */
export function flattenTree(
  root: ComputerNodeView | null,
  expanded: ReadonlySet<string>,
): FlatNodeRow[] {
  if (root === null) {
    return [];
  }
  const rows: FlatNodeRow[] = [];
  const walk = (node: ComputerNodeView, depth: number): void => {
    const expandable = node.children.length > 0;
    const isExpanded = expandable && expanded.has(node.id);
    rows.push({ node, depth, expandable, expanded: isExpanded });
    if (isExpanded) {
      for (const child of node.children) {
        walk(child, depth + 1);
      }
    }
  };
  walk(root, 0);
  return rows;
}

/** The semantic actions a node advertises, in the UI's fixed order. */
export function availableActions(node: ComputerNodeView | null): ComputerActionKind[] {
  if (node === null) {
    return [];
  }
  const map: ReadonlyArray<[string, ComputerActionKind]> = [
    ["invoke", "invoke"],
    ["toggle", "toggle"],
    ["set_value", "set_value"],
    ["select", "select"],
    ["expand_collapse", "expand"],
  ];
  const actions = map
    .filter(([pattern]) => node.patterns.includes(pattern))
    .map(([, action]) => action);
  if (node.patterns.includes("expand_collapse")) {
    actions.push("collapse");
  }
  if (node.patterns.includes("scroll")) {
    actions.push("scroll");
  }
  return actions;
}

/** Pixel rectangle of one element inside the window screenshot, or null when it is not drawable. */
export function overlayRect(
  element: ComputerBounds | undefined,
  window: ComputerBounds,
): { left: number; top: number; width: number; height: number } | null {
  if (element === undefined || window.width <= 0 || window.height <= 0) {
    return null;
  }
  if (element.width <= 0 || element.height <= 0) {
    return null;
  }
  const left = ((element.x - window.x) / window.width) * 100;
  const top = ((element.y - window.y) / window.height) * 100;
  const width = (element.width / window.width) * 100;
  const height = (element.height / window.height) * 100;
  if (left < -100 || top < -100 || left + width > 200 || top + height > 200) {
    return null;
  }
  return { left, top, width, height };
}

/** Why a window may not be observed/acted on, or null when it is a normal target. */
export function targetRefusal(window: ComputerWindowView): string | null {
  if (window.password_manager) {
    return "on the bounded password-manager list";
  }
  if (!window.accessible) {
    return "the process is inaccessible (protected or higher integrity)";
  }
  if (window.elevated) {
    return "the process is elevated";
  }
  return null;
}

/** A human window label: `process — title` with the id, trimmed for the list. */
export function windowLabel(window: ComputerWindowView): string {
  const title = window.title.trim() === "" ? "(no title)" : window.title.trim();
  return `${window.process_name} — ${title}`;
}

/** Case-insensitive filter over the process/title for the window picker. */
export function filterWindows(windows: ComputerWindowView[], query: string): ComputerWindowView[] {
  const needle = query.trim().toLowerCase();
  if (needle === "") {
    return windows;
  }
  return windows.filter(
    (window) =>
      window.process_name.toLowerCase().includes(needle) ||
      window.title.toLowerCase().includes(needle),
  );
}

/** The consent gate for tier T2: both the explanation checkbox and a non-empty payload. */
export function canSendRawInput(consent: boolean, payload: string): boolean {
  return consent && payload.trim().length > 0;
}

/** A parsed keyboard chord for the `computer_key` tool. */
export interface KeyChord {
  modifiers: string[];
  keys: string[];
}

/**
 * Parse `Ctrl+Shift+Enter`-style input into the wire's modifiers/keys. Only the bounded vocabulary
 * is accepted; an unknown key or a system shortcut is an error the UI shows before any call (the
 * engine refuses the same cases, this is the readable pre-flight).
 */
export function parseKeyChord(input: string): KeyChord | { error: string } {
  const parts = input
    .split("+")
    .map((part) => part.trim().toLowerCase())
    .filter((part) => part !== "");
  if (parts.length === 0) {
    return { error: "enter a chord, for example Ctrl+Shift+Enter" };
  }
  const modifiers: string[] = [];
  const keys: string[] = [];
  for (const part of parts) {
    if (part === "ctrl" || part === "control") {
      modifiers.push("control");
    } else if (part === "shift") {
      modifiers.push("shift");
    } else if (part === "alt") {
      modifiers.push("alt");
    } else {
      keys.push(part);
    }
  }
  if (keys.length === 0) {
    return { error: "the chord has no key (only modifiers)" };
  }
  const allowedNamed = new Set([
    "enter",
    "tab",
    "escape",
    "space",
    "backspace",
    "delete",
    "insert",
    "home",
    "end",
    "pageup",
    "pagedown",
    "left",
    "up",
    "right",
    "down",
  ]);
  for (const key of keys) {
    const named = allowedNamed.has(key);
    const single = key.length === 1 && /[a-z0-9]/.test(key);
    const functionKey = /^f([1-9]|1[0-9]|2[0-4])$/.test(key);
    if (!named && !single && !functionKey) {
      return {
        error: `\`${key}\` is not in the bounded key vocabulary (letters, digits, enter/tab/escape/space, arrows, F1–F24)`,
      };
    }
  }
  const alt = modifiers.includes("alt");
  const control = modifiers.includes("control");
  const blocked =
    (alt && ["f4", "tab", "space"].includes(keys[0]!)) ||
    ((alt || control) && ["escape"].includes(keys[0]!)) ||
    (control && alt && ["delete"].includes(keys[0]!));
  if (blocked) {
    return { error: "the chord is a system shortcut and is refused" };
  }
  return { modifiers, keys };
}

/** A one-line audit summary for the log header. */
export function auditSummary(response: ComputerAuditResponse | null): string {
  if (response === null) {
    return "No audit read yet.";
  }
  if (response.total === 0) {
    return "No actions recorded in this engine run.";
  }
  const verified = response.entries.filter((entry) => entry.effect_verified).length;
  const noun = response.entries.length === 1 ? "entry" : "entries";
  return `${response.total} recorded · showing ${response.entries.length} ${noun} · ${verified} verified`;
}

/** True when the engine reports an unavailable driver (macOS without the AX identity, `off`, …). */
export function isUnavailable(status: ComputerStatusResponse | null): boolean {
  return status !== null && !status.capabilities.available;
}
