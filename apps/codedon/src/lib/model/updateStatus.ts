/**
 * The update-status view-model (phase B6, research §9.3): the About row's decision.
 *
 * The updater itself is B7; this build returns `unconfigured`, and the row therefore renders a
 * reason and **no button** (no dead control). The type is already B7-shaped so that phase does not
 * change the UI: `available`/`ready` grow Check/Download/Restart actions, and `ready` is gated by the
 * shell's idle rule (defer while agent turns/jobs run, with the reason).
 */

import type { UpdateStatus } from "../api/generated/UpdateStatus";

export interface UpdateRow {
  state: string;
  detail: string;
  /** The button the row offers, or null (never a dead button). */
  action: { label: string; command: string } | null;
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
      return {
        state: "idle",
        detail: `up to date (${status.currentVersion})`,
        action: { label: "Check for updates", command: "help.shortcuts" },
      };
    case "available":
      return {
        state: "available",
        detail: `version ${status.availableVersion} is available`,
        action: { label: "Download", command: "help.shortcuts" },
      };
    case "ready":
      return {
        state: "ready",
        detail: `version ${status.availableVersion} is downloaded and verified`,
        action: { label: "Restart to update", command: "engine.restart" },
      };
    case "error":
      return { state: "error", detail: `${status.code}: ${status.message}`, action: null };
    default:
      return { state: "unknown", detail: "unrecognised update status", action: null };
  }
}
