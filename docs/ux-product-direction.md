# codedon UX direction (2026-12-05)

This is the product-UX working note, not a release document. It records the peer research, the
patterns we are copying, the gaps we can own, and the order in which the app will change. The
measured audit is in `docs/ux-refinement.md`; implementation evidence lives in the tests and app
build, not in this note.

## What we compared

Established editors: VS Code 1.149, Zed, IntelliJ IDEA 2026.3, Sublime Text 4 build 4215, Xcode 27.
Agent-native tools: Cursor (now Grok Build), Claude Code, Codex, Warp, Kiro, Windsurf/Trae.
Sources are linked at the end.

## Patterns to mirror

1. **Task-oriented launchpad.** Empty window = open/clone, searchable recents, one resume card.
   VS Code Welcome, Zed Welcome, JetBrains Home, Xcode Start Page.
2. **One Quick Input, several object types.** Files, commands, symbols, recents, line; prefix chips
   and keybinding hints. VS Code/Sublime/JetBrains.
3. **Stable IA, visible state.** A small fixed activity set with count/unread badges; labels when
   there is room; movable secondary surfaces. VS Code activity bar, JetBrains tool windows.
4. **Tab lifecycle.** Preview -> permanent -> pinned, dirty dot, overflow list, MRU switcher.
   VS Code/IntelliJ/Zed.
5. **Search results first.** Query and results before prose/filters; editable search results later.
   Zed multibuffers, VS Code Search Editor.
6. **Terminal as a dock, not an env-var panel.** Profiles, tabs/splits, status decoration, restore.
   VS Code/JetBrains/Zed.
7. **Git is two explicit sections plus hunk staging.** No auto-stage on commit; explicit undo of a
   commit; branch switcher. VS Code/JetBrains/Zed.
8. **Settings/keybindings search-first, in place.** Modified markers, conflict list, record keys.
9. **One attention model.** Needs-you > finished > info; one inbox; DND; progress in context.
10. **Keyboard-first focus model.** Region cycling, Esc returns to editor, visible focus, context
    shortcut sheet.

## Patterns not to copy

- Hard tab limits with silent auto-close (IntelliJ default 10).
- Hidden event automation as the primary attention mechanism (Xcode Behaviors).
- Agent-first layouts that shrink the editor (Cursor 2.0 backlash).
- Text-file-only settings as the primary UX (Sublime).
- Classifiers presented as a security boundary; plan modes that can still write via shell.

## Five gaps codedon can own

1. **Receipts rail per agent action** — tool, arguments hash, permission decision, diff/output digest,
   duration. Competitors show chat transcripts, not evidence. **Landed as the agent Evidence tab**
   with the typed turn-evidence route: per-tool status/kind/locations, permission decision + policy
   SHA-256 + nonce, prompt/transcript SHA-256, changed paths and turn window. Argument hashes and
   per-action durations are still absent from ACP and named as such; the UI never claims a receipt.
2. **Policy dry-run** — replay the last N actions against a proposed permission policy; show
   would-run/would-prompt/would-block. **Landed as the agent Policy tab**: the engine's 18-cell matrix
   plus current pending requests under a proposed policy. The settled-history replay still needs
   category/location facts the transcript does not carry.
3. **Durable attention** — engine-owned agent/terminal state that survives restart/SSH/tmux, unlike
   escape-sequence-only badges. **Landed**: `/v1/attention` owns persisted failed jobs, failed checks,
   declared-blocked/confirmation-shaped terminal sessions and live agent approvals, with persisted
   dismissals.
4. **Cause-attributed undo** — **landed with named limits**: every direct prompt captures a bounded
   pre-turn cwd checkpoint; the Evidence tab previews changed/deleted files and restores them, while
   files created during the turn are kept by default, with an opt-in to remove exactly the previewed
   created paths. `.git`, symlinks and files past the caps are not covered; queued prompts are
   captured when they actually start.
5. **Cost/latency estimate per task** for heterogeneous ACP agents. **Partially landed**: turn
   latency is always measured, and adapter-reported context usage/session cost are shown when ACP
   supplies them; absent values read "not reported". Per-tool duration is derived from transcript
   event timestamps and labelled observed; per-turn cost is derived only from cumulative snapshots
   with a baseline, and is otherwise absent.

## What landed in the first pass

- First run lands on Home, not an empty Explorer.
- Home is ordered around the first task: recent workspaces/start checklist before receipts/library;
  optional empty sections are not rendered.
- Empty editor knows whether a folder is open; it offers Quick Open/Explorer instead of "open a
  folder" when a workspace exists.
- Start checklist actions are blocked until their prerequisite exists ("Needs a folder", "Trust it
  first") instead of silently doing nothing.
- Closing a dirty tab saves it first; a failed/conflicting save keeps the tab open and reports why.
- Search sidebar scrolls inside its pane instead of painting under the status bar.
- Status bar is connection + coding context only; wire/version/theme facts moved out of the bar.
- Announcements are visible transient toasts, not only an aria-live node.
- Home section headings outrank body text; Setup is collapsed behind "Setup details".
- P0 safety pass: native window close/quit is guarded by the same dirty-buffer dialog; clean quit goes
  through the typed `app_exit` command, and a failed save keeps the window open.
- P1 attention pass: a polled Attention Center for agent approvals, failed jobs and diagnostics,
  reachable from the status bar, with persisted Do Not Disturb, activity badges, and a real-app DND
  round trip.
- P2 navigation pass: Library, Projects, Receipts, Jobs, Workflows and Changes now live under one
  Work destination with internal tabs (old commands deep-link to the tab), and the nine-button LSP
  strip is three primary actions plus one "More actions" menu.
- P3 visual pass: Explorer empty-state copy matches the editor's folder language; the dock default
  stays at 46% because a 38% trial made the Debug console overlap the variables tree.

## Next slices, in order

| Slice | Why | Status |
| --- | --- | --- |
| Tab close/save/conflict + dirty multi-close | data safety | done — dirty close prompt saves all or reports refusal |
| Search hierarchy: filters in one disclosure, results first, no p95 prose | search is a primary flow | done |
| Workspace root chip/selector + trust action in Explorer | multi-root ambiguity | done |
| Activity bar: fewer destinations, count/needs-you badges, Work hub | IA is the "where is it?" problem | done — Work hub; badges |
| Attention Center + DND + notifications for failures/approvals | now only terminal raises OS attention | done |
| Agent composer first, plan/approval mode pill, context chips | agent surface reads as policy text | done — mode/sandbox pills and context chips |
| Agent/receipts rail and per-hunk review | product differentiator | done — review rail and per-hunk decisions shipped |
| Type ramp/contrast and dock default | visual hierarchy | done — sub-16px text now uses one 11/12/13/14/16 token ramp; muted/danger contrast is above 4.5:1 on hover/active; dock stays 46% |
| Tab preview/pin/overflow + LSP toolbar cleanup | editor ergonomics | done — preview/pin/overflow and More actions menu |

## Sources

- VS Code 1.149: https://code.visualstudio.com/updates/v1_149 · UI: https://code.visualstudio.com/docs/editing/getting-started/userinterface.md · layout: https://code.visualstudio.com/docs/configure/custom-layout.md · notifications: https://code.visualstudio.com/api/ux-guidelines/notifications.md
- Zed: https://zed.dev/docs/getting-started.md · command palette: https://zed.dev/docs/command-palette.md · tabs: https://zed.dev/docs/tab-switcher.md · multibuffers: https://zed.dev/docs/multibuffers.md · terminal: https://zed.dev/docs/terminal.md · git: https://zed.dev/docs/git.md
- IntelliJ 2026.3: https://www.jetbrains.com/help/idea/2026.3/guided-tour-around-the-user-interface.html.md · tool windows: https://www.jetbrains.com/help/idea/2026.3/tool-windows.html.md · notifications: https://www.jetbrains.com/help/idea/2026.3/notifications.html.md
- Sublime Text: https://docs.sublimetext.io/guide/usage/search-and-replace.html · projects: https://docs.sublimetext.io/guide/usage/file-management/projects.html
- Xcode 27: https://developer.apple.com/videos/play/wwdc2026/258/ · Xcode UI: https://help.apple.com/xcode/mac/current/en.lproj/dev84c38774c.html
- Agent UX: Grok Build run modes https://docs.grok.com/build/agents-window/agent/security/run-modes · dashboard https://docs.grok.com/build/features/dashboard · Claude Code permissions https://code.claude.com/docs/en/permission-modes · checkpointing https://code.claude.com/docs/en/checkpointing · Codex permissions https://learn.chatgpt.com/docs/permission-modes · Warp CLI agents https://docs.warp.dev/agents/cli-agents/overview/ · Kiro review https://kiro.dev/changelog/ide/0-10/ · Zed external agents https://zed.dev/docs/ai/external-agents.md
