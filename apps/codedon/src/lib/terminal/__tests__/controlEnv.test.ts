/**
 * The terminal-control environment notes: existence, honesty about the fallback, and the rule that
 * the token is never displayed.
 */
import { describe, expect, it } from "vitest";

import {
  CONTROL_ENV_FALLBACK_HELP,
  CONTROL_ENV_HELP,
  CONTROL_ENV_NAMES,
  CONTROL_ENV_STATUS_DAEMON,
  CONTROL_ENV_STATUS_FALLBACK,
  CONTROL_ENV_TAB_HINT,
  controlEnvStatus,
} from "../controlEnv";

/** A token-shaped value (the real daemon token is a UUID; a UI string must never look like this). */
const TOKEN_SHAPE = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}|\b[0-9a-f]{64}\b/;

const UI_STRINGS = [
  CONTROL_ENV_HELP,
  CONTROL_ENV_FALLBACK_HELP,
  CONTROL_ENV_TAB_HINT,
  CONTROL_ENV_STATUS_DAEMON,
  CONTROL_ENV_STATUS_FALLBACK,
];

describe("the terminal control-environment notes", () => {
  it("name every documented variable in the help sentence", () => {
    for (const name of CONTROL_ENV_NAMES) {
      expect(CONTROL_ENV_HELP).toContain(name);
    }
  });

  it("never contain a token-shaped value", () => {
    for (const text of UI_STRINGS) {
      expect(text).not.toMatch(TOKEN_SHAPE);
    }
  });

  it("describe the daemon as available and the fallback as session-only", () => {
    expect(controlEnvStatus("daemon")).toBe(CONTROL_ENV_STATUS_DAEMON);
    expect(controlEnvStatus("daemon")).toContain("token hidden");
    expect(controlEnvStatus("in-process")).toBe(CONTROL_ENV_STATUS_FALLBACK);
    expect(controlEnvStatus("in-process")).toContain("no daemon control channel");
    expect(controlEnvStatus("unavailable")).toBe("control env: unavailable");
    expect(controlEnvStatus(null)).toBe("control env: unavailable");
  });

  it("says the fallback has no socket/token instead of claiming one", () => {
    expect(CONTROL_ENV_FALLBACK_HELP).toContain("no daemon socket or token");
    expect(CONTROL_ENV_FALLBACK_HELP).toContain("no control channel");
  });
});
