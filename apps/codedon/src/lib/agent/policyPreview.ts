/**
 * Policy dry-run: a TypeScript mirror of `crates/agents/src/policy.rs`.
 *
 * This is presentation-only. It never answers a permission request and never starts an action; the
 * engine remains the authority. The test matrix is copied from the Rust table so a drift shows up as
 * a failing unit test rather than a plausible-looking lie in the UI.
 */
import type { AgentPermissionView, AgentPolicy } from "./wire";

export type ToolCategory = "read" | "write" | "exec" | "network" | "other";
export type PolicyRoute = "allow" | "prompt" | "deny";

export const TOOL_CATEGORIES: readonly ToolCategory[] = [
  "read",
  "write",
  "exec",
  "network",
  "other",
];

export const POLICY_LABELS: Record<AgentPolicy, string> = {
  "read-only": "Read only",
  "workspace-write": "Workspace write",
  full: "Full",
};

export const ROUTE_LABELS: Record<PolicyRoute, string> = {
  allow: "Would run",
  prompt: "Would prompt",
  deny: "Would block",
};

/** Map the ACP `toolCall.kind` vocabulary, fail-closed to `other`. */
export function categoryFromToolKind(kind: string | undefined): ToolCategory {
  switch (kind?.toLowerCase()) {
    case "read":
    case "search":
    case "think":
      return "read";
    case "edit":
    case "delete":
    case "move":
      return "write";
    case "execute":
      return "exec";
    case "fetch":
      return "network";
    default:
      return "other";
  }
}

/** The engine's 18-cell matrix, as presentation rows. */
export interface MatrixRow {
  category: ToolCategory;
  inside: boolean | null;
  label: string;
}

export const MATRIX_ROWS: readonly MatrixRow[] = [
  { category: "read", inside: null, label: "Read / search" },
  { category: "write", inside: true, label: "Write inside folder" },
  { category: "write", inside: false, label: "Write outside folder" },
  { category: "exec", inside: null, label: "Execute" },
  { category: "network", inside: null, label: "Network" },
  { category: "other", inside: null, label: "Unclassified" },
];

/** Mirror of `policy::route`. */
export function policyRoute(
  policy: AgentPolicy,
  category: ToolCategory,
  insideCwd: boolean,
): PolicyRoute {
  if (category === "read") {
    return "allow";
  }
  if (policy === "read-only") {
    return "deny";
  }
  if (policy === "full") {
    return "allow";
  }
  if (category === "write") {
    return insideCwd ? "allow" : "prompt";
  }
  return "prompt";
}

/** Mirror of the reason sentences in `policy::decide` (remembered kinds are session-only). */
export function policyReason(
  policy: AgentPolicy,
  category: ToolCategory,
  _insideCwd: boolean,
  route: PolicyRoute,
): string {
  if (category === "read") {
    return "reads are always allowed";
  }
  if (policy === "read-only") {
    return "the read-only policy denies writes, execution, network and other tools";
  }
  if (policy === "full") {
    return "the full policy allows this request (local process warning)";
  }
  if (category === "write" && route === "allow") {
    return "workspace-write allows adapter-reported writes inside the session folder (not an OS sandbox)";
  }
  if (category === "write") {
    return "workspace-write asks before writing outside the session folder";
  }
  return "workspace-write asks before execution, network and unclassified tools";
}

export interface PendingPolicyPreview {
  permission: AgentPermissionView;
  category: ToolCategory;
  current: PolicyRoute;
  proposed: PolicyRoute;
  changed: boolean;
  reason: string;
}

/** Preview the currently pending requests under `proposed`; no request is answered. */
export function previewPending(
  permissions: readonly AgentPermissionView[],
  current: AgentPolicy | null,
  proposed: AgentPolicy,
): PendingPolicyPreview[] {
  return permissions.map((permission) => {
    const category =
      permission.category === "read" ||
      permission.category === "write" ||
      permission.category === "exec" ||
      permission.category === "network"
        ? permission.category
        : "other";
    const proposedRoute = policyRoute(proposed, category, permission.inside_cwd);
    const currentRoute =
      current === null ? proposedRoute : policyRoute(current, category, permission.inside_cwd);
    return {
      permission,
      category,
      current: currentRoute,
      proposed: proposedRoute,
      changed: current !== null && currentRoute !== proposedRoute,
      reason: policyReason(proposed, category, permission.inside_cwd, proposedRoute),
    };
  });
}
