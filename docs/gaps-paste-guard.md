# gaps-paste-guard — the real paste-guard modal in the terminal dock

*2026-12-04, at head `7065e58`. Scope: app feature only (no release/packaging). The working tree
stays uncommitted. The subject is `PARITY-GAPS.md` Matrix A row 32 `ide-terminal-paste-guard`, whose
row still described the B8.2 state ("`window.confirm` in `TerminalPanel.tsx`, component unmounted")
even though the dock had already replaced that path. This phase finishes the surface the parity row
names and makes the row/artefacts true.*

**The one-line result.** The active terminal dock's guard is a React Aria `Modal` + `Dialog`
(`PasteGuardDialog.tsx`) opened by the pane's **real `paste` event**: numbered preview lines, every
C0/DEL control byte rendered as a legible caret escape (`^C`, `^[`, `^?`) with a legend, a warning
naming the **tab label + full durable session id** and the **line count**, Cancel/Send only, **Cancel
focused** (so Enter cancels), Escape/outside-click cancel, focus trapped and restored to the terminal,
axe-clean, and the same dialog in both browser projects. `Send` writes the exact break-stripped bytes;
a single-line paste and a keyboard Enter still reach the PTY unchanged. `window.confirm` and
`TerminalPanel.tsx` are gone from the **terminal path** (removed in `48860f1`); no terminal confirm
path remains. (The Settings engine restart/reset confirmations still use `window.confirm`; they are a
different surface and outside this task.)

---

## 1. Why the row was still "partial" (and what was actually wrong)

The dock at `7065e58` already had a React Aria dialog in `TerminalDock.tsx`, mounted in the live
panel (the B8.2 mount landed; the row was never re-blessed). The honest defects that remained:

1. **No scope text.** The warning said "the paste contains N line break(s)" but never named the tab
   or session the bytes would reach — with split panes and multiple tabs that is the decision-making
   fact.
2. **"Control pictures" were tofu.** The preview used Unicode *Control Pictures* (`␃`, `␛`);
   the committed capture showed them as missing-glyph boxes in the app's monospace stack, so a
   control character was **not** unmistakably visible.
3. **The bracketed-paste mode was hardcoded `false`** at the judge call site, so the note and the
   final-break rule could lie about a program that had requested bracketed paste.
4. **A stray `Close` button** (the generic dialog shell's) sat beside Cancel/Send, giving a third
   dismissal path that was not the old dialog's contract.
5. **No component/behaviour proof**: only the pure judge had Vitest; the e2e test asserted the
   dialog appeared and sent once, but not Cancel-writes-nothing, Enter/Escape, exact bytes, focus
   restore or axe-with-the-modal-open.
6. **No capture refresh / no row update / no doc**: the committed parity capture predated the work
   and the row still named the removed `window.confirm` path.

## 2. The model (`apps/codedon/src/lib/terminal/pasteGuard.ts`)

The rule is unchanged (the opencode-rune `judge`/`without_last_break` port): a multi-line paste, a
paste with control characters, or a paste containing the bracketed-paste end marker `ESC[201~`
**asks**; a paste's final line break is stripped only when the program did not request bracketed
paste; an empty paste is a no-op. What this phase added is the dialog's pure projection:

| function / field | contract |
| --- | --- |
| `pastePreview(text)` | up to **8 lines × 120 characters**; numbered 1-based; the paste's own trailing break is not a content line; `totalLines`, `hiddenLines`, `cut` (code-point-safe cut, never splits a surrogate pair); `controls` = count of C0/DEL bytes |
| `controlEscape(char)` | `^@`…`^_` for C0, `^?` for DEL, a tab is one space — the terminal-native notation the monospace stack paints (the Unicode Control Pictures were tofu; see §6) |
| `CONTROL_ESCAPE_NOTE` | the legend shown only when `controls > 0`: “^C is ETX, ^[ is ESC and ^? is DEL.” |
| `pastePreviewTitle(preview)` | `Run these N pasted lines?` (singular for 1) |
| `pastePreviewNote(preview, bracketedPaste)` | the final-break rule in words for both modes |
| `pasteScopeLabel(tabLabel, sessionId)` | `“<tab label>” (session <full term-ULID>)`; an unlabelled pane still names its session |
| `pasteWarning(preview, scope)` | `Sending N line(s) to <scope>.` — the count **and** destination in one sentence |

## 3. The modal (`apps/codedon/src/components/terminal/PasteGuardDialog.tsx`)

* React Aria `ModalOverlay`/`Modal`/`Dialog` (the same primitive every other terminal dialog uses),
  `aria-label` = the title, a real `<h2>` title and a `<ol>` of `<code>` rows. Cancel and “Send
  pasted text” are the **only** actions; there is no second Close.
* **Cancel is first in DOM order and `autoFocus`**: Enter — the key a pasted line break stands for —
  cancels instead of sending. Send needs an explicit Tab/click.
* **Escape and outside-click cancel** through React Aria's overlay dismissal; both call
  `onCancel`, and nothing is written.
* **Focus is trapped** while open and restored to the element that had it (the xterm helper
  textarea) on close, which is React Aria's focus scope, asserted in both browsers.
* The warning paragraph (`cd-paste-guard-scope`, emphasised) names the tab and session; the
  reason/legend paragraphs explain why and how controls are displayed.
* Axe (`wcag2a`/`wcag2aa`) reports **0 violations** with the dialog open in Chromium **and** WebKit
  (the e2e assertions run inside the guard and control-character tests).

## 4. Wiring (the real path, not a mock)

`TerminalPane.tsx` listens for the element's **`paste` event**, calls `preventDefault()` so xterm's
own handler cannot see the clipboard text, and hands `{text, bracketedPaste}` to the dock, where
`bracketedPaste` is read from `term.modes.bracketedPasteMode` **when the paste arrives**.
`TerminalDock.requestPaste` runs `judge(text, bracketedPaste)`: a `send` decision writes directly
(the old behaviour for safe text); an `ask` decision opens the modal with the reason and the exact
send text (`withoutLastBreak` only when bracketed paste is off — with bracketed paste the program
framed the break, so the bytes stay exact). `Send` writes `sendText` once; Cancel writes nothing.

`TerminalPane`'s `onData` path is untouched: keyboard input, including a plain Enter (`\r`), is the
terminal's own input and is never guarded — proven by the e2e “leaves a single-line paste and a plain
Enter untouched by the guard” test. The paste path itself is proven by the event's
`dispatchEvent` result being `false` (the app called `preventDefault`).

The scope is resolved from the tab whose pane tree contains the pasting session
(`tabsRef.current` → `treeSessions`), so a split pane names its own tab. `Tab` label and session id
are both painted; the id is not shortened because it is the same id the persisted layout carries.

## 5. Evidence

| gate | result |
| --- | --- |
| **Vitest model** | `src/lib/terminal/__tests__/pasteGuard.test.ts` — **17 tests**: judge (send/ask/reason/strip/bracket marker), preview line counting, caret escapes for the whole C0/DEL range, hidden/cut 8×120 bounds, code-point-safe cut, title/note/scope/warning copy |
| **Vitest component** | `src/components/terminal/__tests__/PasteGuardDialog.test.tsx` — **8 tests**: accessible labelled dialog, numbered lines with `^C`, hidden-line count, Cancel focused / Enter not sending, Escape cancel, explicit Send only, bracketed note, focus restore after Cancel |
| **Playwright** | `e2e/terminal.spec.ts` — **6 paste-guard tests × Chromium + WebKit** (12 runs): modal + numbered lines + scope/count + Cancel focus + axe; Cancel writes nothing + focus returns to the pane; Enter cancels and Escape cancels with zero writes; Send writes the exact break-stripped bytes and not the trailing-newline variant; control characters escaped and session named + axe; single-line paste and plain Enter unguarded |
| **Capture** | `docs/evidence/parity/ide-terminal-paste-guard.png` **refreshed** (23380 B) and `.aria.txt` regenerated (4377 B: scope sentence, legend, `rm -rf^C build`, Cancel/Send only); `docs/evidence/b8.2/ide-terminal-paste-guard.png` refreshed (23139 B). Both produced by their capture specs (Chromium = WebView2 proxy) with an attach-ready wait so the paste listener is registered. |
| **Parity harness** | `pwsh -NoProfile -File tools/parity.ps1 -SkipRun` → **35/35 ported**, `docs/parity/REPORT.md` + `manifest.json` regenerated with the new paste-guard hash (`f4fa5f79d6330742…`) and the six behavioural assertion names from `old-captures.json`. |
| **Gate commands** | `pnpm fmt` (clean), `pnpm lint` (0), `pnpm typecheck` (0), `pnpm test` → **48 files / 567 tests passed**, `pnpm exec playwright test e2e/terminal.spec.ts` → **40/40 passed** (20 tests × Chromium + WebKit, including the six paste-guard tests), and `tools/parity.ps1 -SkipRun` → **35/35 ported**. No release work; nothing committed (working tree uncommitted by design). |

## 6. Honest limits

* The browser test dispatches a real `paste` event with a synthetic `clipboardData`; it does not
  drive the OS clipboard picker (no OS clipboard in the test environment). It exercises the same
  handler the browser's own paste fires, including `preventDefault` and the xterm mode read; the
  native clipboard hop itself is a real-webview gate item like every other terminal input path.
* The real Tauri window (WebView2/WKWebView) paste/keystroke delivery remains gate-4 `[NOT RUN]`;
  Chromium and WebKit are the configured proxies (`docs/parity/WEBVIEW-A11Y.md`).
* The preview is a bounded text projection, not a re-render of the terminal's VT state: 8 × 120,
  the true count and the hidden count are stated; the bytes sent are the exact send text.
* Control characters are shown as caret escapes, not Unicode Control Pictures, because the
  pictures rendered as tofu in the committed capture's monospace stack (a visible glyph the font
  cannot paint fails the "visible" requirement). The legend states the notation; the reason line
  still says "control characters".
* `Send` strips the final line break **only** when bracketed paste is off (the judge rule); with
  bracketed paste on, the exact paste text (including its final break) is sent.
* The scope label is the tab's current presentation label plus the durable session id; a renamed
  tab shows the new label, and the id remains the checkable identity.
* This phase replaces the **terminal** guard only. Unrelated `window.confirm` calls remain in
  Settings (engine restart force-confirm, keymap reset / start-checklist confirmations); they are
  not part of the paste guard and were deliberately not touched.

## 7. Files

- New: `apps/codedon/src/components/terminal/PasteGuardDialog.tsx`,
  `apps/codedon/src/components/terminal/__tests__/PasteGuardDialog.test.tsx`, this file.
- Changed: `apps/codedon/src/lib/terminal/pasteGuard.ts` (+ its test),
  `apps/codedon/src/lib/terminal/__tests__/argvPreview.test.ts` (the old preview-pictures assertion
  becomes the caret-escape one), `apps/codedon/src/components/terminal/TerminalPane.tsx`,
  `apps/codedon/src/components/terminal/TerminalDock.tsx`,
  `apps/codedon/src/components/shell.css`, `apps/codedon/e2e/terminal.spec.ts`,
  `apps/codedon/e2e/terminal.captures.spec.ts`, `apps/codedon/e2e/parity.captures.spec.ts`,
  `docs/parity/old-captures.json`, the two capture artefacts, `docs/parity/REPORT.md`,
  `docs/parity/manifest.json`, `docs/PARITY-GAPS.md` (row + update block), and the B8.2 evidence
  line that said "control pictures".
