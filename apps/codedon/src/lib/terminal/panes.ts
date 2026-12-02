/**
 * The terminal pane/tab model — durable session ids in a presentation tree, plus geometry math.
 *
 * The architecture's identity rule (step-9 research §7.1): `term-<ULID>` is the durable id, minted by
 * the shell with `newTermSessionId()`, and the pane tree maps leaves to ids. Losing the tree loses
 * the layout, never the sessions.
 */

/** A durable terminal session id (`term-<26 Crockford base32 chars>`). */
export type TermSessionId = string;

const CROCKFORD = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/**
 * Mint a ULID-shaped durable session id: 48 bits of millisecond timestamp + 80 bits of randomness,
 * Crockford-base32 encoded (26 characters), prefixed `term-`.
 */
export function newTermSessionId(
  now: number = Date.now(),
  random: () => number = Math.random,
): TermSessionId {
  let millis = now % 281474976710656;
  const time = new Array<string>(10);
  for (let index = 9; index >= 0; index -= 1) {
    time[index] = CROCKFORD[millis % 32] ?? "0";
    millis = Math.floor(millis / 32);
  }
  const rand = new Array<string>(16);
  for (let index = 0; index < 16; index += 1) {
    rand[index] = CROCKFORD[Math.floor(random() * 32) % 32] ?? "0";
  }
  return `term-${time.join("")}${rand.join("")}`;
}

/** Validate a `term-<ULID>` id (the same shape the Rust `TermSessionId` parser enforces). */
export function isTermSessionId(value: string): boolean {
  const match = /^term-([0-9A-HJKMNP-TV-Z]{26})$/i.exec(value);
  const body = match?.[1]?.toUpperCase();
  if (!body) return false;
  // The first character carries the top 5 bits of a 48-bit timestamp, so it is at most `7`.
  return (body[0] ?? "Z") <= "7";
}

/** A validated terminal geometry (`cols × rows`), bounded by the daemon's 1000×1000 contract. */
export interface Geometry {
  cols: number;
  rows: number;
}

/** Default pane size. */
export const DEFAULT_GEOMETRY: Geometry = { cols: 80, rows: 24 };

/** Minimum pane size the split math refuses to go below. */
export const MIN_PANE_COLS = 20;
export const MIN_PANE_ROWS = 3;

/** Validate and clamp a geometry; throws for zero/unnormalisable input. */
export function geometry(cols: number, rows: number): Geometry {
  if (!Number.isFinite(cols) || !Number.isFinite(rows) || cols < 1 || rows < 1) {
    throw new Error(`invalid terminal size ${cols}x${rows}`);
  }
  if (cols > 1000 || rows > 1000) {
    throw new Error(`terminal size ${cols}x${rows} exceeds the daemon's 1000x1000 bound`);
  }
  return { cols: Math.round(cols), rows: Math.round(rows) };
}

/** Where a split divides the space. */
export type SplitDirection = "horizontal" | "vertical";

/** A pane tree node. */
export type PaneNode =
  | { kind: "leaf"; session: TermSessionId; geometry: Geometry }
  | { kind: "split"; direction: SplitDirection; ratio: number; first: PaneNode; second: PaneNode };

/** One tab's tree. */
export interface PaneTree {
  tabId: string;
  root: PaneNode;
}

/** Clamp a split ratio so neither side becomes unusable. */
export function clampRatio(ratio: number): number {
  if (!Number.isFinite(ratio)) return 0.5;
  return Math.min(0.9, Math.max(0.1, ratio));
}

/** Split a geometry along `direction` at `ratio`, keeping every side above the minimum. */
export function splitGeometry(
  parent: Geometry,
  direction: SplitDirection,
  ratio: number,
): [Geometry, Geometry] {
  const clamped = clampRatio(ratio);
  if (direction === "horizontal") {
    const first = Math.min(
      Math.max(Math.round(parent.cols * clamped), MIN_PANE_COLS),
      Math.max(parent.cols - MIN_PANE_COLS, 1),
    );
    return [
      { cols: first, rows: parent.rows },
      { cols: Math.max(parent.cols - first, 1), rows: parent.rows },
    ];
  }
  const first = Math.min(
    Math.max(Math.round(parent.rows * clamped), MIN_PANE_ROWS),
    Math.max(parent.rows - MIN_PANE_ROWS, 1),
  );
  return [
    { cols: parent.cols, rows: first },
    { cols: parent.cols, rows: Math.max(parent.rows - first, 1) },
  ];
}

/** A single-pane tab. */
export function singlePaneTab(
  tabId: string,
  session: TermSessionId,
  paneGeometry: Geometry = DEFAULT_GEOMETRY,
): PaneTree {
  return { tabId, root: { kind: "leaf", session, geometry: paneGeometry } };
}

/** Every session id in a tree, left to right. */
export function sessions(tree: PaneTree): TermSessionId[] {
  const out: TermSessionId[] = [];
  const walk = (node: PaneNode): void => {
    if (node.kind === "leaf") {
      out.push(node.session);
      return;
    }
    walk(node.first);
    walk(node.second);
  };
  walk(tree.root);
  return out;
}

/** Split the leaf holding `session` into `session` and `newSession`; returns false when absent. */
export function splitLeaf(
  tree: PaneTree,
  session: TermSessionId,
  direction: SplitDirection,
  ratio: number,
  newSession: TermSessionId,
): boolean {
  const walk = (node: PaneNode): boolean => {
    if (node.kind === "leaf") {
      if (node.session !== session) return false;
      const [firstGeometry, secondGeometry] = splitGeometry(node.geometry, direction, ratio);
      const replacement: PaneNode = {
        kind: "split",
        direction,
        ratio: clampRatio(ratio),
        first: { kind: "leaf", session: node.session, geometry: firstGeometry },
        second: { kind: "leaf", session: newSession, geometry: secondGeometry },
      };
      Object.assign(node as unknown as PaneNode, replacement);
      return true;
    }
    return walk(node.first) || walk(node.second);
  };
  return walk(tree.root);
}

/** Remove a session's leaf, collapsing a split with one remaining child; returns false when absent. */
export function removeLeaf(tree: PaneTree, session: TermSessionId): boolean {
  const rebuild = (node: PaneNode): PaneNode | null => {
    if (node.kind === "leaf") return node.session === session ? null : node;
    const first = rebuild(node.first);
    const second = rebuild(node.second);
    if (first && second) {
      return { kind: "split", direction: node.direction, ratio: node.ratio, first, second };
    }
    return first ?? second;
  };
  const rebuilt = rebuild(tree.root);
  if (rebuilt === null) {
    // The caller drops the tab; the tree stays a leaf so later operations are total.
    return sessions(tree).includes(session);
  }
  if (rebuilt === tree.root) return false;
  tree.root = rebuilt;
  return true;
}

/** Recalculate every leaf geometry from a root box, as a layout pass would after a resize. */
export function layout(tree: PaneTree, root: Geometry): void {
  const walk = (node: PaneNode, box: Geometry): void => {
    if (node.kind === "leaf") {
      node.geometry = box;
      return;
    }
    const [first, second] = splitGeometry(box, node.direction, node.ratio);
    walk(node.first, first);
    walk(node.second, second);
  };
  walk(tree.root, root);
}
