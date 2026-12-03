# Keyboard

codedon routes every action through one **command vocabulary**: the palette, the native menu, the
keymap dispatcher and the settings editor all speak the same command ids. Learn the palette once and
the rest follows.

## The command palette

| chord | what it opens |
| --- | --- |
| `Ctrl+Shift+P` (`Cmd+Shift+P` on macOS) | the command palette |
| `Ctrl+P` | quick open (files, then symbols, then the `>` command prefix) |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | the most-recently-used tab switcher |
| `F1` | the command palette from the editor |

The palette lists only commands that have a spec, shows the **live chord** next to each row, and
sorts by a small deterministic ranker (command name, then description, then chord). A command with
no binding says so; it is never given an invented key.

## Default bindings

The shipped keymap has **56 default bindings over the 48-command vocabulary**, grouped by scope:
`global`, `editor`, `search` and `terminal`. The full table lives in
`contract/default-keymap.json`; the Settings → Keys editor renders the same data and lets you
rebind every command, see conflicts, and import the old keymap.

Every binding has a physical-key identity (W3C `KeyboardEvent.code`, not the produced character), so
a layout change does not silently break a chord. Two rules make rebinding safe:

- a chord is matched against the resolved snapshot with context precedence; the shell's dispatcher
  runs before the webview and the native menu echoes are deduplicated (50 ms window);
- an invalid or conflicting table is refused by the settings writer before it lands on disk.

## Settings → Keys

The editor groups commands by category, shows bound and unbound rows, supports search, and offers a
recorder (press the chord you want) and a conflict inspector. Import/Export uses the documented
`keymap.json` shape; an old keymap imports with a report naming unknown or removed actions.

## Terminal and editor chords

- `Alt+1…9` switches between terminal tabs; `Alt+Shift+↑/↓` moves the selection in the side list
  and works even when the pane has focus.
- The editor adds CodeMirror's standard navigation plus the shell's `editor.*` commands
  (formatting, folding, comment toggle, etc.); formatting is an LSP request, so it needs a running
  language server.

## Where to look when a chord does nothing

1. Is the command bound? Settings → Keys shows the row and its scope.
2. Is the context active? A `editor`-scoped chord only fires while the editor has focus.
3. Is a modal open? Modals own focus and their own keys; `Esc` closes them.
4. Is a screen reader or an IME consuming the key? The dispatcher ignores `isComposing` events.
