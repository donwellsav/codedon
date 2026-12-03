/**
 * The update-status view-model (phase B6 type, filled by phase B7): the About/Home row's decision.
 *
 * The updater is real in B7: every state maps to a control that exists, or to no control at all.
 * `unconfigured` renders the reason and **no button** (no dead controls); `idle` offers a manual
 * check; `available` offers Download; `downloading` reports progress with no control; `ready` offers
 * the restart (the engine idle gate is enforced shell-side and reported as an error with a `force`
 * second action); `failed` offers "Try again" only when the failure is retryable.
 */

import type { UpdateStatus } from "../api/generated/UpdateStatus";

export type UpdateActionKind = "check" | "download" | "install" | "cancel";

export interface UpdateAction {
  /** Button label. */
  label: string;
  /** What the click does; the Settings surface dispatches it to the command client. */
  action: UpdateActionKind;
  /** For `install`: pass `force: true` (the second, explicit action after a deferral). */
  force?: boolean;
}

export interface UpdateRow {
  state: string;
  detail: string;
  /** The button the row offers, or null (never a dead button). */
  action: UpdateAction | null;
}

/** Translate a status into the About row. */
export function updateStatusView(status: UpdateStatus | null): UpdateRow {
  if (status === null) {
    return { state: "unknown", detail: "the update status did not load", action: null };
  }
  switch (status.state) {
    case "unconfigured":
      return { state: "unconfigured", detail: status.reason, action: null };
    case "idle":
      return status.availableVersion === undefined
        ? {
            state: "idle",
            detail: `up to date (${status.currentVersion})`,
            action: { label: "Check for updates", action: "check" },
          }
        : {
            state: "idle",
            detail: `version ${status.availableVersion} is available but this install is held by the staged rollout`,
            action: { label: "Check for updates", action: "check" },
          };
    case "available":
      return {
        state: "available",
        detail:
          `version ${status.availableVersion} is available` +
          (status.required ? " and is required by the feed's minimum supported version" : "") +
          (status.notes === undefined ? "" : ` — ${status.notes}`),
        action: { label: "Download", action: "download" },
      };
    case "downloading":
      return {
        state: "downloading",
        detail:
          `downloading version ${status.availableVersion}` +
          (status.total === undefined
            ? ` (${status.received} bytes)`
            : ` (${Math.round((status.received / Math.max(status.total, 1)) * 100)}%)`),
        action: null,
      };
    case "ready":
      return {
        state: "ready",
        detail:
          `version ${status.availableVersion} is downloaded and verified` +
          (status.signer === null ? "" : ` (signed by ${status.signer})`) +
          "; restart to finish",
        action: { label: "Restart to update", action: "install" },
      };
    case "failed":
      return {
        state: "failed",
        detail: `${status.code}: ${status.message}`,
        action: status.retryable ? { label: "Try again", action: "check" } : null,
      };
    default:
      return { state: "unknown", detail: "unrecognised update status", action: null };
  }
}
