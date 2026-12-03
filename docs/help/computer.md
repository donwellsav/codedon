# Computer

The **Inspect** activity observes and controls other desktop applications through the engine's
native computer-use driver: Windows UI Automation on Windows, the Accessibility API plus
ScreenCaptureKit on macOS. The engine owns the policy, the consent state and the action log; the
webview is only a viewer.

## Reading the desktop

- **Windows** — the visible top-level windows with their titles, bounds and process ids.
- **Accessibility tree** — the focused window's tree with roles, names, values, states and bounds.
  A node is identified by an opaque id scoped to the snapshot it came from.
- **Screenshot** — one frame of the screen or a window, as a PNG artifact with the capture region
  and digest in the response.

Observation is read-only and never activates or focuses a target. On macOS, missing Accessibility or
Screen Recording permission is a typed refusal with a settings deep link, not an empty tree.

## Acting

Semantic actions (invoke, set value, select, focus, scroll) are preferred and carry the node id.
Raw input is a separate, higher tier: `type` and `key` are **tier T2** and need explicit per-call
consent in the request. The engine re-checks the driver, the tier and the consent; a refusal is a
typed error and nothing is sent.

Every action is appended to the engine's action log, which the Inspect activity shows with the
outcome and a receipt-shaped record. The log is bounded and never contains typed text values.

## What it will not do

- No vision model, no OCR, no grounding: the UI shows the tree and the pixels, and the caller
  chooses.
- No background input to a window that is not the foreground target; the driver refuses rather than
  guessing.
- No persistence across restarts: the driver is one per engine run, selected from the environment
  (`CODEDON_COMPUTER_DRIVER=fake|off`, otherwise the native platform driver).

## macOS permissions

The macOS driver needs Accessibility (for the tree and actions) and Screen Recording (for
screenshots). Denials are reported per capability with the exact TCC grant the user must give; the
driver is never granted silently.
