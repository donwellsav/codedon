#import "lib.typ": *

#heading[Inspect and computer use]

Inspect is codedon's desktop observation/control surface. It is intentionally separate from the
editor: it can see and act on other applications through the OS accessibility and input APIs, with
explicit safety tiers and an audit record.

#shot("../evidence/parity/ide-inspect.png", [Inspect: window list, screenshot with bounds overlay, accessibility tree, action controls and audit log.])

#heading(level: 2)[Platform support]

- *Windows*: UI Automation for the accessibility tree/actions, GDI/PrintWindow for window
  screenshots, SendInput for tier-T2 text/keys. Process/window identity uses the normal Win32 APIs.
- *macOS*: Accessibility API for tree/actions, ScreenCaptureKit (with a CGWindowListCreateImage
  fallback) for screenshots, CGEvent for T2. This requires Accessibility and Screen Recording TCC
  grants; the app shows a typed refusal with a System Settings hint if a grant is missing.
- Other platforms return a typed unsupported.

#heading(level: 2)[Tiers and consent]

| Tier | Operations | Consent |
| --- | --- | --- |
| T0 | list apps/windows, accessibility tree, screenshot, audit | none; read-only |
| T1 | Invoke, Toggle, SetValue, Select, Expand/Collapse, Scroll on advertised patterns | none beyond opening Inspect; semantic actions |
| T2 | raw text input, key chords | per-call explicit consent, foreground target, closed key vocabulary |

T2 requires an explicit consent checkbox/payload on every call. The driver refuses system shortcuts
(`Alt+Tab`, `Alt+F4`, `Ctrl+Esc`, etc.), Win/Command shortcuts, password-manager processes (bounded
name list), elevated/inaccessible targets, and focus stealing. A T2 action is not a macro recorder;
it is one bounded input request with an audit row.

#heading(level: 2)[The accessibility tree]

The tree is a bounded snapshot: depth/node limits, stable path ids (`0.2.1`), roles, names, values,
enabled state, bounds and advertised action patterns. A snapshot id is scoped to the response; an
action re-resolves the element by path against a fresh tree rather than holding a raw OS pointer
across calls. A stale snapshot is refused; refresh and act again.

Selecting a node highlights its bounds on the screenshot. The tree is virtualized; arrow keys
expand/collapse/select, Enter activates the configured action. A control is only enabled for an action
the node advertises.

#heading(level: 2)[Screenshots]

A screenshot is a real window capture (PNG + dimensions + SHA-256), not a desktop screenshot. The
preview draws the selected node's bounds as an overlay. Screenshots are response-only by default; they
are not persisted into the data root. If a capture fails, the error is typed and the tree may still be
usable.

#heading(level: 2)[Actions and verification]

An action response carries:

- the action/tier/window/element/snapshot;
- before/after values where applicable;
- `sent` and `effect_verified`;
- detail and an audit id.

The driver polls for a bounded time to verify a value/tree change; a slow app can return
`effect_verified:false` while the action was sent. That is honest, not a success claim. If verification
is required, wait and refresh.

#heading(level: 2)[Audit]

Every action is appended to a durable JSONL audit log with a bounded in-memory mirror (500 rows). The
audit page is bounded/truncated honestly. It records the driver, tier, window, element, before/after,
snapshot, digest, consent and result. Use it to reconstruct what Inspect did.

#heading(level: 2)[macOS permissions]

The first use of a privilege-gated operation returns a refusal with the missing permission and a
deep link to System Settings. Re-grant after re-signing the app (TCC ties grants to the code
signature/identity). The Inspect activity works if the grants are present; without them it does not
pretend the desktop is empty.

#heading(level: 2)[Inspect troubleshooting]

#table(
  columns: (1.3fr, 2.8fr),
  stroke: 0.5pt + luma(205),
  inset: 5pt,
  table.header([Symptom], [Action]),
  [No windows listed], [The driver is unavailable/platform unsupported, or a permission is missing; read the typed refusal.],
  [Tree is empty/partial], [The window may have no accessible children, be elevated/protected, or hit a node cap. Try a different window; the limits are stated.],
  [Screenshot fails], [The window may be minimized/off-screen or capture is blocked; restore it and refresh.],
  [Action does nothing], [Check `effect_verified`/detail; the app may be slow or reject the pattern. Refresh the tree; do not resend blindly.],
  [T2 refused], [Consent missing, target not foreground, chord/vocabulary not allowed, or a protected target.],
  [macOS permission denied], [Grant Accessibility/Screen Recording in System Settings; re-grant after re-signing.],
  [Password manager refused], [Intentional safety rule, not a bug. Use the app directly.],
)
