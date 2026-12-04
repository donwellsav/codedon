#import "lib.typ": *

#heading[The application window]

codedon uses a conventional IDE layout, but every region is a real control with a stated behaviour.
This chapter maps the window and explains the interaction rules you will use all day.

#diagram("diagrams/window-annotated.png", [Annotated window map with the dock open. Numbers match the legend; every region is a real control.])

#heading(level: 2)[Activity bar]

The activity bar is the primary navigation. It contains Home, Explorer, Search, Source control,
Agents, Library, Projects, Receipts, Jobs, Problems, Workflows, Changes, Tools, Inspect, Help,
Settings and About. Icons are SVG; the visible label appears in the tooltip together with the default
chord. The bar groups related destinations with hairline separators and fits at 1280×720.

Clicking an activity selects it; clicking the selected activity may collapse/restore the sidebar. The
sidebar can be collapsed with `Mod+B` and focused with `Mod+0`.

#heading(level: 2)[Sidebar]

Every activity has a sidebar surface. Common structure:

- a header with the activity name and actions (refresh, filter, new, collapse);
- a search/filter field where the activity benefits from one;
- the content region, which is keyboard navigable;
- an empty state that explains what is missing instead of showing a blank white area.

The sidebar is resizable from 200 px to 480 px. Drag the splitter or focus it and use the arrow keys;
Home/End jump to the limits and double-click resets. The width is remembered.

#heading(level: 2)[Editor area]

The editor area holds one or two panes. Each pane has its own tab strip. The active tab is visually
connected to the editor surface; inactive tabs are quieter. A dirty file shows a dot; close is
available on hover, focus or the active tab; an overflow menu lists every open tab.

Above the text is one compact chrome row: breadcrumbs, dirty state, document note, Save, language
actions and the LSP command bar. The old duplicate document header was removed in the UX pass.

The editor's right edge can show a *minimap* for normal documents. The gutter shows line numbers,
diagnostics, breakpoints, the stopped line and Git indicators where present.

#shot("../evidence/parity/ide-highlights.png", [Syntax highlighting and the coding surface. The minimap, gutter and language status are part of the same editor.])

#heading(level: 2)[Bottom dock]

The dock shares one surface with the editor. Its tabs are Terminal, Problems, Output, Debug, Tasks
and Tools. Open it with the Activity/command or the relevant chord (`Ctrl+J` for terminal,
`Mod+Shift+D` for debug, `F8`/`Mod+Shift+M` for Problems).

The dock is resizable from 18% to 70% of the window. Drag the separator or focus it and use arrows.
The default is intentionally large enough for debug panes at 720p. The close button hides the dock;
content and terminal sessions keep their state.

#heading(level: 2)[Status bar]

The status bar is a working instrument, not decoration. From left to right:

- engine connection and secondary facts (transport, version, ready state);
- problems count (clickable), cursor line/column, language, encoding/EOL;
- Git branch with ahead/behind and dirty marker (clickable menu);
- workspace count, pending chord and theme.

The right-side facts are text, not buttons; the branch and problems items are real controls. If the
engine is unavailable the left side says so and the rest continues to show local editor facts.

#heading(level: 2)[Command palette and quick open]

#shot("../evidence/parity/ide-palette.png", [The command palette filters every command. The same surface handles quick open when it is opened without the command prefix.])

- `Mod+Shift+P` or `F1`: commands.
- `Mod+K`: unified results across commands, files and symbols.
- Quick open: type a file name; recent files are ranked first, then workspace paths.
- Results show key hints and categories; `Enter` runs the selected row; `Escape` closes.

#shot("../evidence/parity/ide-quickopen.png", [Quick open with recent and workspace paths. The palette is a keyboard-first surface.])

The *MRU tab switcher* (`Ctrl+Tab` / `Ctrl+Shift+Tab`) cycles the tabs in use order, not tab-strip
order. Release to activate the highlighted tab. The order is persisted for the session; closing a tab
prunes it from the switcher.

#shot("../evidence/b8.11/ide-tab-switcher.png", [The MRU switcher lists tabs by recent use and keeps focus on the keyboard path.])

#heading(level: 2)[Focus, keyboard and accessibility]

- Every activity, sidebar region, editor, dock and status control is reachable by Tab or a dedicated
  chord.
- Focus is visible with a ring; focus is never lost when a panel closes (it returns to the control
  that opened the panel where possible).
- Resizers are ARIA separators with values and keyboard operation.
- Dialogs trap focus, default to the safe action (Cancel for destructive dialogs) and restore focus.
- The UI supports a compact density; the setting changes control heights and spacing without hiding
  actions.

#heading(level: 2)[Notifications and attention]

The shell raises a notice when an agent or terminal needs you while its tab is not active. The key is
the tab and status, so a poll storm cannot produce repeated toasts. The OS notification contains the
same information; the in-app strip remains as the durable record.

Attention from the terminal fallback is a labelled heuristic. The UI says *needs you (heuristic)* and
never overrides a certain `exited`/`done` status.

#heading(level: 2)[The native menu]

The menu bar is generated from the same command vocabulary as the keymap. It is organised into
File/Edit/Selection/View/Go/Run/Terminal/Help-style groups, with one command item per command and
unique accelerators. The OS menu is native; the in-app Keys table is its live model. On Windows, menu
accelerators and webview keydown are deduped so a command runs once.

#shot("../evidence/parity/ide-menu.png", [The menu/keymap model exposed in Settings → Keys. Every menu command is bound; the table is the source of truth.])

#heading(level: 2)[Window state and layout persistence]

The shell uses the window-state plugin for size/position. Within the webview, the sidebar width,
dock height, split layout, MRU order and terminal layout are persisted separately. If the session is
restored before the tabs exist, the tab-dependent state is applied when the tabs appear; it does not
fabricate a layout for a workspace that is not open.

#heading(level: 2)[What is not in the webview]

The native title bar/traffic lights, OS menu, file dialogs, notifications and update prompts are
native. The webview draws the application content and receives the results. This is why some controls
look different on Windows and macOS while behaving the same.
