/**
 * The engine event stream, as the UI consumes it: typed frames plus the honest gap/resync rule.
 *
 * A subscription is opened once per shell (step 6 shows one global stream; step 8/9 will add
 * per-workspace filters). The frames arrive over the transport's `Channel` equivalent; the
 * view-model `resyncRule` says what a gap means.
 */
import type { EngineEventFrame } from "./generated/EngineEventFrame";
import type { EventsSubscribeRequest } from "./generated/EventsSubscribeRequest";
import type { Transport } from "./transport";

/** What the UI does with one frame. Pure, so the rule is a unit test rather than an inline `if`. */
export type EventEffect =
  | { kind: "refresh-workspaces"; reason: string }
  | { kind: "refresh-files"; workspace: string | null; reason: string }
  | { kind: "refresh-git"; workspace: string | null; reason: string }
  | { kind: "ignore"; reason: string };

/** The resync rule (architecture §2.3 / research §10.5): a gap always refreshes; it never pretends
 * continuity. A gap with a `dropped` count is still one refresh — the count is for the banner. */
export function eventEffect(frame: EngineEventFrame): EventEffect {
  switch (frame.kind) {
    case "gap": {
      return { kind: "refresh-workspaces", reason: `gap:${frame.gap.reason}` };
    }
    case "event": {
      const { event } = frame;
      if (event.type.startsWith("workspace.")) {
        return { kind: "refresh-workspaces", reason: event.type };
      }
      if (event.type.startsWith("file.") || event.type.startsWith("watcher.")) {
        return { kind: "refresh-files", workspace: event.workspace ?? null, reason: event.type };
      }
      if (event.type.startsWith("git.")) {
        // A successful git mutation (stage/unstage/discard/commit/checkout): the SCM panel
        // refreshes from the authoritative state instead of polling for it.
        return { kind: "refresh-git", workspace: event.workspace ?? null, reason: event.type };
      }
      return { kind: "ignore", reason: event.type };
    }
  }
}

/**
 * A live subscription. `onFrame` is called in order; `onEnd` is called exactly once with a reason
 * (an explicit end-of-stream signal — the research's E42 trap is trusting a resolved promise).
 */
export function subscribeEngineEvents(
  transport: Transport,
  request: EventsSubscribeRequest,
  onFrame: (frame: EngineEventFrame) => void,
  onEnd: (reason: string) => void,
): Promise<() => Promise<void>> {
  return transport.startEventStream(request, onFrame, onEnd);
}
