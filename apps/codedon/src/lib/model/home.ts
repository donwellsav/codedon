/**
 * The Home view-model (phase B6, research §8; phase B8.11 adds the receipts strip, the library
 * starter cards, the clone/open-library actions and the intent→project Start flow): recent
 * workspaces, the five-step start checklist, the stat chips and the "previous codedon sessions"
 * rows.
 *
 * Every timestamp is computed from an injected `now` (deterministic tests) and the page keeps one
 * 60 s interval, never one timer per row. The checklist completes only on real events; a step that
 * cannot complete in the current state renders its enabling action, never a disabled checkbox.
 * The B8.11 helpers derive everything they render from engine responses — a starter card exists
 * only for a category the library actually returned, and a receipt row only for a receipt the
 * engine returned.
 */
import type { ScaffoldRequest } from "../api/generated/ScaffoldRequest";
import type { VendRequest } from "../api/generated/VendRequest";
import type { LibraryEntryRow, LibraryFacet } from "./library";
import type { CloneCreateRequest } from "./projects";
import type { ReceiptClaimRequest, ReceiptSummary, VerdictName } from "../receipts/types";

export interface WorkspaceSummary {
  id: string;
  name: string;
  root: { path: string };
  trusted: boolean;
  created_at: string;
  last_opened_at?: string;
}

/** The five onboarding steps; each `event` is the real reducer/controller event that completes it. */
export const ONBOARDING_STEPS: Array<{
  id: string;
  label: string;
  event: string;
  surface: string;
}> = [
  {
    id: "open-workspace",
    label: "Open a folder",
    event: "workspace opened/created",
    surface: "workspace.open",
  },
  {
    id: "trust-workspace",
    label: "Trust the workspace",
    event: "workspace_trust succeeded",
    surface: "workspace.trust",
  },
  {
    id: "open-file",
    label: "Open a file",
    event: "a tab opened and the document loaded",
    surface: "view.explorer",
  },
  {
    id: "run-check",
    label: "Run a check",
    event: "a check run was created",
    surface: "activity.problems",
  },
  {
    id: "use-palette",
    label: "Use the command palette",
    event: "a command ran from the palette",
    surface: "command.palette",
  },
];

export interface OnboardingState {
  version: number;
  completed: string[];
  skipped: boolean;
}

/** Mark a step complete once (idempotent). */
export function markOnboardingStep(onboarding: OnboardingState, step: string): OnboardingState {
  if (!ONBOARDING_STEPS.some((candidate) => candidate.id === step)) {
    return onboarding;
  }
  if (onboarding.completed.includes(step)) {
    return onboarding;
  }
  return { ...onboarding, completed: [...onboarding.completed, step] };
}

/** Progress "n/5". */
export function onboardingProgress(onboarding: OnboardingState): {
  done: number;
  total: number;
  label: string;
} {
  const done = ONBOARDING_STEPS.filter((step) => onboarding.completed.includes(step.id)).length;
  return {
    done,
    total: ONBOARDING_STEPS.length,
    label: `Start here · ${done}/${ONBOARDING_STEPS.length}`,
  };
}

/** The card shows while incomplete and not skipped (the old product's rule). */
export function shouldShowOnboarding(onboarding: OnboardingState): boolean {
  return !onboarding.skipped && onboarding.completed.length < ONBOARDING_STEPS.length;
}

/**
 * Sort a copy of the workspace list by `last_opened_at DESC`, `created_at DESC` (lexical sort is
 * valid: RFC 3339 UTC fixed-precision), and take the first `limit`.
 */
export function recentWorkspaces(
  workspaces: readonly WorkspaceSummary[],
  limit = 5,
): WorkspaceSummary[] {
  return [...workspaces]
    .sort((left, right) => {
      const leftOpened = left.last_opened_at ?? "";
      const rightOpened = right.last_opened_at ?? "";
      if (leftOpened !== rightOpened) {
        return rightOpened.localeCompare(leftOpened);
      }
      return right.created_at.localeCompare(left.created_at);
    })
    .slice(0, limit);
}

/** A relative time label from an injected clock ("just now", "3 minutes ago", "2 days ago", a date). */
export function relativeTime(iso: string | undefined, now: number): string {
  if (iso === undefined) {
    return "never";
  }
  const parsed = Date.parse(iso);
  if (Number.isNaN(parsed)) {
    return "unknown time";
  }
  const age = Math.max(0, now - parsed);
  const minute = 60_000;
  const hour = 60 * minute;
  const day = 24 * hour;
  if (age < minute) {
    return "just now";
  }
  if (age < hour) {
    const minutes = Math.round(age / minute);
    return `${minutes} minute${minutes === 1 ? "" : "s"} ago`;
  }
  if (age < day) {
    const hours = Math.round(age / hour);
    return `${hours} hour${hours === 1 ? "" : "s"} ago`;
  }
  if (age < 30 * day) {
    const days = Math.round(age / day);
    return `${days} day${days === 1 ? "" : "s"} ago`;
  }
  return new Date(parsed).toISOString().slice(0, 10);
}

export interface HomeStatsInput {
  workspaces: number;
  index: { state: string; filesIndexed: number } | null;
  receipts: { verified: number; total: number } | null;
  library: { configured: boolean; entries: number } | null;
}

export interface HomeStat {
  id: string;
  label: string;
  detail: string;
}

/** The stat chips derive from fixture routes (no invented numbers, no fabricated totals). */
export function homeStats(input: HomeStatsInput): HomeStat[] {
  const stats: HomeStat[] = [
    {
      id: "workspaces",
      label: `${input.workspaces} workspace${input.workspaces === 1 ? "" : "s"}`,
      detail: "registered",
    },
  ];
  if (input.index !== null) {
    stats.push({
      id: "index",
      label: `index ${input.index.state}`,
      detail: `${input.index.filesIndexed} files`,
    });
  }
  if (input.receipts !== null) {
    stats.push({
      id: "receipts",
      label: `${input.receipts.verified}/${input.receipts.total} receipts verified`,
      detail: "derived verdict",
    });
  }
  if (input.library?.configured === true) {
    stats.push({
      id: "library",
      label: `${input.library.entries} library entries`,
      detail: "read-only consumer",
    });
  }
  return stats;
}

/** The migrated "Previous codedon sessions", capped at five and deduplicated. */
export function legacySessions(migration: { legacyWorkspaces?: string[] } | undefined): string[] {
  const paths = migration?.legacyWorkspaces ?? [];
  return [...new Set(paths)].slice(0, 5);
}

/** The first-run state: no workspace and no tabs. */
export function isFirstRun(workspaces: readonly WorkspaceSummary[], openTabs: number): boolean {
  return workspaces.length === 0 && openTabs === 0;
}

// ── phase B8.11: "Start from the library" starter intents ─────────────────────────────────────

/**
 * One starter card: a library category the engine's facet counts name, with the visible entries
 * that belong to it. The card exists only when the library page actually returned an entry for the
 * category, so it can never be a decorative placeholder.
 */
export interface StarterIntent {
  id: string;
  /** The category as the engine spells it. */
  category: string;
  /** The card's heading (the category, title-cased for display). */
  label: string;
  /** The honest detail line (the engine's category count, or the visible count when absent). */
  description: string;
  /** The library ids the scaffold/vend request starts from. */
  picks: string[];
  /** The engine's category count (`facets.categories[].count`); `null` when the facet was absent. */
  count: number | null;
}

function titleCase(value: string): string {
  return value
    .split(/[\s_-]+/)
    .filter((word) => word.length > 0)
    .map((word) => word[0]!.toUpperCase() + word.slice(1))
    .join(" ");
}

/**
 * Derive the starter cards from a real library page. Order follows the engine's page order (a
 * relevance-sorted page). A category appears once; at most `limit` cards are returned.
 */
export function starterIntents(
  entries: readonly LibraryEntryRow[],
  facets: readonly LibraryFacet[],
  limit = 4,
): StarterIntent[] {
  const countBy = new Map(facets.map((facet) => [facet.value, facet.count]));
  const groups = new Map<string, LibraryEntryRow[]>();
  for (const entry of entries) {
    const category = entry.category.trim();
    if (category.length === 0) {
      continue;
    }
    const rows = groups.get(category);
    if (rows === undefined) {
      groups.set(category, [entry]);
    } else {
      rows.push(entry);
    }
  }
  const intents: StarterIntent[] = [];
  for (const [category, rows] of groups) {
    const count = countBy.get(category) ?? null;
    const picks = rows.slice(0, 3).map((entry) => entry.id);
    if (picks.length === 0) {
      continue;
    }
    intents.push({
      id: `category:${category}`,
      category,
      label: titleCase(category),
      description:
        count === null
          ? `${picks.length} ${picks.length === 1 ? "entry" : "entries"} on this page`
          : `${count} ${category} ${count === 1 ? "entry" : "entries"} in the library`,
      picks,
      count,
    });
    if (intents.length >= limit) {
      break;
    }
  }
  return intents;
}

// ── phase B8.11: the workspace receipts strip ────────────────────────────────────────────────

/** The claim a "create workspace receipt" action records (no verification is implied by creating). */
export function workspaceReceiptClaim(
  workspaceName: string,
  workspaceRoot: string,
): ReceiptClaimRequest {
  return {
    outcome: `the workspace ${workspaceName} is registered and its root is readable`,
    kind: "workspace",
    truth_condition: `the engine can operate on the registered root ${workspaceRoot} and the sealed evidence verifies`,
    does: ["records the workspace identity the receipt is about"],
    does_not: ["prove the project builds", "prove any agent turn is correct"],
    required_checks: [],
  };
}

/** One rendered receipt row (verdict spelling comes from the engine, never re-derived here). */
export interface WorkspaceReceiptRow {
  id: string;
  verdict: VerdictName;
  label: string;
  accepted: boolean;
  claim: string;
  createdAt: string;
  detail: string;
}

/** The verdict's display label; "Failed" is only ever a contradicted verdict. */
export function verdictLabel(verdict: VerdictName): string {
  switch (verdict) {
    case "verified":
      return "Verified";
    case "contradicted":
      return "Failed (contradicted)";
    case "partial":
      return "Partial";
    case "unverified":
      return "Unverified";
    case "unassessable":
      return "Unassessable";
  }
}

/** Project the engine's receipt summaries for the strip (already newest-first from the route). */
export function workspaceReceiptRows(
  summaries: readonly ReceiptSummary[],
  limit = 3,
): WorkspaceReceiptRow[] {
  return summaries.slice(0, limit).map((summary) => ({
    id: summary.id,
    verdict: summary.verdict,
    label: verdictLabel(summary.verdict),
    accepted: summary.accepted,
    claim: summary.claim.length > 0 ? summary.claim : summary.intent,
    createdAt: summary.created_at,
    detail: summary.accepted
      ? "accepted by the verdict engine"
      : summary.matches_stored
        ? "stored verdict; acceptance withheld"
        : "stored verdict differs from the derived verdict",
  }));
}

// ── phase B8.11: the intent → project Start flow and the clone action ───────────────────────

export type StartMode = "scaffold" | "vend" | "sample";

export interface StartTarget {
  /** The registered (and trusted) workspace the project is written under. */
  root: string;
  /** The directory name under the root. */
  name: string;
}

/** The scaffold request for one intent (the engine re-validates every field). */
export function scaffoldRequest(intent: StarterIntent, target: StartTarget): ScaffoldRequest {
  return {
    root: target.root,
    project: target.name,
    picks: [...intent.picks],
    ci: false,
    check: false,
    force: false,
    offline: true,
    wait: false,
    confirm: "call",
  };
}

/** The vendor request for one intent (the record id is named by the route, see [`vendRecordId`]). */
export function vendRequest(target: StartTarget): VendRequest {
  return {
    root: target.root,
    dest: target.name,
    force: false,
    wait: false,
    confirm: "call",
  };
}

/** The record id a vendor request names (`picks[0]`; the dialog states that). */
export function vendRecordId(intent: StarterIntent): string {
  return intent.picks[0] ?? "";
}

/** The deterministic "Start" validation (the engine still refuses anything it disagrees with). */
export function startTargetProblem(target: StartTarget, hasRoot: boolean): string | null {
  if (!hasRoot) {
    return "Register and trust a workspace first (Open a folder), or use Create sample workspace.";
  }
  if (target.root.trim().length === 0) {
    return "Choose the workspace to write under.";
  }
  if (target.name.trim().length === 0) {
    return "A project name is required.";
  }
  return null;
}

/** Parse `owner/name` out of a repository URL without inventing a name for an unknown shape. */
export function cloneNameFromUrl(url: string): string {
  const trimmed = url.trim().replace(/\/+$/, "");
  if (trimmed.length === 0) {
    return "";
  }
  const last = trimmed.split(/[/:]/).at(-1) ?? "";
  return last.replace(/\.git$/i, "");
}

/** Validate the clone form: an explicit URL and, when supplied, a safe row name. */
export function cloneRequest(
  url: string,
  name: string,
): {
  request: CloneCreateRequest | null;
  problem: string | null;
} {
  const trimmed = url.trim();
  if (trimmed.length === 0) {
    return {
      request: null,
      problem: "Enter the repository URL (or a local path the git child can reach).",
    };
  }
  const row = name.trim().length === 0 ? cloneNameFromUrl(trimmed) : name.trim();
  if (row.length === 0) {
    return {
      request: null,
      problem: "Name the clone row: the URL does not end in a usable directory name.",
    };
  }
  if (!/^[A-Za-z0-9._-]+$/.test(row)) {
    return {
      request: null,
      problem: "Use letters, digits, '.', '-' and '_' only for the clone row name.",
    };
  }
  return {
    request: { url: trimmed, name: row, confirm: "call" },
    problem: null,
  };
}
