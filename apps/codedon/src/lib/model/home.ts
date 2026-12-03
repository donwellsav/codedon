/**
 * The Home view-model (phase B6, research §8): recent workspaces, the five-step start checklist,
 * the stat chips and the "previous codedon sessions" rows.
 *
 * Every timestamp is computed from an injected `now` (deterministic tests) and the page keeps one
 * 60 s interval, never one timer per row. The checklist completes only on real events; a step that
 * cannot complete in the current state renders its enabling action, never a disabled checkbox.
 */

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
