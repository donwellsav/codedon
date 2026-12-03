/**
 * The Inspect activity's Playwright fixture data (schema revision 22).
 *
 * The bridge serializes this object into the page, so it is **plain data only**: the mutable fake
 * desktop (edit value, click count, audit rows) and the command behaviour live inside the bridge's
 * init script, next to the other command fixtures. `mode: "unavailable"` carries the typed mac/off
 * status; the bridge then throws `computer_unavailable` for every observation.
 */

export type ComputerMode = "fake" | "unavailable";

/** A 480×320 PNG with three coloured rectangles (a caption strip, an edit box and a button). */
export const COMPUTER_PNG_BASE64 =
  "iVBORw0KGgoAAAANSUhEUgAAAeAAAAFACAIAAADrqjgsAAAE0ElEQVR4nO3WIU7EUBhG0SmpQqOfrkbPIlgEy2IRLALNIqpHo5GTSRpMm/QmnONf8uWJm38aY7kA0PN09gAAtgk0QJRAA0QJNECUQANECTRAlEADRAk0QJRAA0QJNECUQANECTRAlEADRAk0QJRAA0QJNECUQANECTRAlEADRM17Hj+/vh23BO5+vj99B7igAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogahpjOXsDABtc0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINEDXveTzGy3FL4Hzrejt7Aty5oAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIGre83hdb8ctAeCBCxogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaLmPY+v4/24Jfzla/3wQfDfuKABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBKoAGiBBogSqABogQaIEqgAaIEGiBqGmM5ewMAG1zQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg0QJdAAUQINECXQAFECDRAl0ABRAg1wafoFcxsPYtA9u5cAAAAASUVORK5CYII=";

const PNG_SHA256 = "3f8a1e0a2df5d9b97f97d6a0a9b5ea2a30b1d3bd6a7a0f4f4e7f0e4b7f9c1a2d";

export interface ComputerFixtureData {
  mode: ComputerMode;
  status: Record<string, unknown>;
  windows: Record<string, unknown>;
  apps: Record<string, unknown>;
  screenshot: Record<string, unknown>;
  /** The root accessibility node; the bridge's init script adds the live value/label state. */
  root: Record<string, unknown>;
}

const WINDOW = {
  window_id: 9001,
  pid: 4242,
  process_name: "fakeapp.exe",
  title: "Fake App",
  class_name: "FakeWindowClass",
  bounds: { x: 40, y: 40, width: 480, height: 320 },
  visible: true,
  elevated: false,
  accessible: true,
  password_manager: false,
};

const WINDOWS = {
  windows: [
    WINDOW,
    {
      window_id: 9002,
      pid: 4243,
      process_name: "KeePass.exe",
      title: "KeePass — Vault",
      class_name: "FakeWindowClass",
      bounds: { x: 560, y: 40, width: 420, height: 300 },
      visible: true,
      elevated: false,
      accessible: true,
      password_manager: true,
    },
  ],
  truncated: false,
};

const APPS = {
  apps: [
    {
      pid: 4242,
      name: "fakeapp.exe",
      window_count: 1,
      elevated: false,
      password_manager: false,
    },
    {
      pid: 4243,
      name: "KeePass.exe",
      window_count: 1,
      elevated: false,
      password_manager: true,
    },
  ],
};

const SCREENSHOT = {
  window: 9001,
  width: 480,
  height: 320,
  sha256: PNG_SHA256,
  bounds: WINDOW.bounds,
  png_base64: COMPUTER_PNG_BASE64,
};

const SAFETY = {
  tiers: [
    {
      tier: "t0",
      label: "read-only",
      actions: ["status", "apps", "windows", "tree", "screenshot", "wait", "audit"],
      requires_consent: false,
    },
    {
      tier: "t1",
      label: "semantic actions",
      actions: ["invoke", "toggle", "set_value", "select", "expand", "collapse", "scroll"],
      requires_consent: false,
    },
    {
      tier: "t2",
      label: "raw input",
      actions: ["type", "key"],
      requires_consent: true,
    },
  ],
  password_managers: ["1password", "bitwarden", "keepass", "keepassxc", "lastpass"],
  blocked_shortcuts: [
    "alt+f4",
    "alt+tab",
    "alt+shift+tab",
    "alt+escape",
    "alt+space",
    "ctrl+escape",
    "ctrl+shift+escape",
    "ctrl+alt+delete",
  ],
  consent_per_call: true,
};

const ROOT = {
  id: "0",
  role: "window",
  name: "Fake App",
  enabled: true,
  offscreen: false,
  patterns: [],
  bounds: WINDOW.bounds,
  children: [
    {
      id: "0.0",
      role: "text",
      name: "Ready",
      enabled: true,
      offscreen: false,
      patterns: [],
      bounds: { x: 64, y: 72, width: 200, height: 20 },
      children: [],
    },
    {
      id: "0.1",
      role: "button",
      name: "Run test action",
      enabled: true,
      offscreen: false,
      patterns: ["invoke"],
      bounds: { x: 64, y: 100, width: 140, height: 32 },
      children: [],
    },
    {
      id: "0.2",
      role: "edit",
      name: "Name",
      value: "",
      enabled: true,
      offscreen: false,
      patterns: ["set_value"],
      bounds: { x: 64, y: 140, width: 240, height: 28 },
      children: [],
    },
    {
      id: "0.3",
      role: "check_box",
      name: "Enable notifications",
      value: "off",
      enabled: true,
      offscreen: false,
      patterns: ["toggle"],
      bounds: { x: 64, y: 176, width: 240, height: 24 },
      children: [],
    },
  ],
};

/** The fixture set for one bridge mode. */
export function computerFixtureFor(mode: ComputerMode = "fake"): ComputerFixtureData {
  const unavailable = mode === "unavailable";
  return {
    mode,
    status: {
      capabilities: {
        platform: "windows",
        driver: unavailable ? "unsupported" : "fake",
        available: !unavailable,
        tree: !unavailable,
        screenshot: !unavailable,
        semantic_actions: !unavailable,
        raw_input: !unavailable,
        waits: !unavailable,
        requires_consent: true,
        ...(unavailable
          ? {
              reason:
                "this build ships the computer-use driver on Windows only; macOS returns a typed unsupported until the Accessibility/ScreenCaptureKit driver lands",
            }
          : {}),
      },
      safety: SAFETY,
      audit_entries: 0,
      audit_log: "computer-audit.jsonl",
    },
    windows: WINDOWS,
    apps: APPS,
    screenshot: SCREENSHOT,
    root: ROOT,
  };
}
