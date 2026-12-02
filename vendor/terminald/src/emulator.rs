// Adapted from Orca (MIT), native/orca-terminal-host, commit bea9cdd3be.
// Copyright (c) 2026 Lovecast Inc. See LICENSES/orca-MIT.txt.
use crate::protocol::{
    RuntimeTerminalProjection, RuntimeTerminalRowMetadata, TerminalModes, TerminalOscLinkRange,
    TerminalSnapshot, TerminalVisibleProjectionSnapshot,
};
use alacritty_terminal::event::{Event as TermEvent, EventListener};

/// A semantic status an agent declares for itself with **OSC 7501**.
///
/// Claude Code 2.1.295 emits `ESC ] 7501 ; <status> BEL` (and the `ST` terminator) so a
/// terminal host does not have to guess from output shape. The vocabulary codedon exposes is
/// the one the desktop renders: `working`, `blocked`, `idle`, `done`; anything else — including
/// the explicit `unknown` — is *not* a declaration, so the caller falls back to its heuristic
/// instead of claiming a declared state it did not receive. That is the honesty rule: an
/// unrecognised or truncated OSC is silence, never a guess.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeclaredStatus {
    Working,
    Blocked,
    Idle,
    Done,
}

impl DeclaredStatus {
    /// The wire word, which is also the desktop's `status_source: "declared"` value.
    pub fn key(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Blocked => "blocked",
            Self::Idle => "idle",
            Self::Done => "done",
        }
    }

    /// Parse one status word. Case-insensitive; `unknown` and anything unrecognised are `None`.
    pub fn from_key(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "working" | "busy" => Some(Self::Working),
            "blocked" | "waiting" | "needs_input" | "needs-input" => Some(Self::Blocked),
            "idle" | "ready" => Some(Self::Idle),
            "done" | "finished" | "complete" => Some(Self::Done),
            _ => None,
        }
    }
}

/// Parse one OSC payload (the text between `ESC ]` and BEL/ST) for a 7501 declaration.
///
/// Accepted shapes, all of which Claude Code's emitter has used or a host may forward:
///
/// ```text
/// 7501;working
/// 7501;blocked;permission prompt
/// 7501;status=done
/// 7501;idle;<any free text>
/// ```
///
/// The first field is the status; later fields are human detail the emulator does not keep
/// (the daemon is not a chat log). A payload with no field, an unparsable status, or the
/// literal `unknown` returns `None`.
pub fn parse_osc7501(payload: &str) -> Option<DeclaredStatus> {
    let rest = payload.strip_prefix("7501;")?;
    let field = rest.split(';').next().unwrap_or("");
    let value = field
        .split_once('=')
        .map(|(_, value)| value)
        .unwrap_or(field);
    DeclaredStatus::from_key(value)
}
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags as CellFlags;
use alacritty_terminal::term::{Config as TermConfig, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Processor};
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

const DEFAULT_SCROLLBACK_LINES: usize = 5000;

#[derive(Clone, Default)]
struct EmulatorEventSink {
    title: Arc<Mutex<Option<String>>>,
}

impl EventListener for EmulatorEventSink {
    fn send_event(&self, event: TermEvent) {
        match event {
            TermEvent::Title(new_title) => {
                if let Ok(mut title) = self.title.lock() {
                    *title = Some(new_title);
                }
            }
            TermEvent::ResetTitle => {
                if let Ok(mut title) = self.title.lock() {
                    *title = None;
                }
            }
            // Deliberately do NOT auto-reply to PtyWrite/ColorRequest while a renderer may be
            // attached: answering queries here races with xterm.js and injects duplicate replies.
            _ => {}
        }
    }
}

struct TermSize {
    cols: usize,
    rows: usize,
}

impl Dimensions for TermSize {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

pub struct HeadlessEmulator {
    term: Term<EmulatorEventSink>,
    processor: Processor,
    sink: EmulatorEventSink,
    cols: u16,
    rows: u16,
    cwd: Option<String>,
    osc_buf: Vec<u8>,
    in_osc: bool,
    osc_esc_pending: bool,
    saved_normal_scrollback_ansi: String,
    saved_normal_scrollback_lines: usize,
    alt_scan_tail: Vec<u8>,
    /// The last **OSC 7501** status an agent declared, and a counter that changes on every
    /// declaration so a poller can tell "declared idle" from "still the old declaration".
    declared_status: Option<DeclaredStatus>,
    declared_sequence: u64,
    /// True once the alternate screen has been entered: the fidelity caveat the transcript
    /// header carries (a full-screen TUI's raw bytes do not replay as a normal screen).
    alt_screen_seen: bool,
}

impl HeadlessEmulator {
    pub fn new(cols: u16, rows: u16, initial_cwd: Option<String>) -> Self {
        let cols = cols.max(1);
        let rows = rows.max(1);
        let sink = EmulatorEventSink::default();
        let config = TermConfig {
            scrolling_history: DEFAULT_SCROLLBACK_LINES,
            kitty_keyboard: true,
            ..TermConfig::default()
        };
        let size = TermSize {
            cols: cols as usize,
            rows: rows as usize,
        };
        let term = Term::new(config, &size, sink.clone());
        Self {
            term,
            processor: Processor::new(),
            sink,
            cols,
            rows,
            cwd: initial_cwd,
            osc_buf: Vec::new(),
            in_osc: false,
            osc_esc_pending: false,
            saved_normal_scrollback_ansi: String::new(),
            saved_normal_scrollback_lines: 0,
            alt_scan_tail: Vec::new(),
            declared_status: None,
            declared_sequence: 0,
            alt_screen_seen: false,
        }
    }

    /// The last self-declared agent status (`OSC 7501`), or `None` when the session never
    /// declared one — callers then use the heuristic and report `status_source: heuristic`.
    pub fn declared_status(&self) -> Option<DeclaredStatus> {
        self.declared_status
    }

    /// Monotonic count of accepted declarations (0 = never declared).
    pub fn declared_sequence(&self) -> u64 {
        self.declared_sequence
    }

    /// True once this session has used the alternate screen.
    pub fn alt_screen_seen(&self) -> bool {
        self.alt_screen_seen
    }

    /// True while the alternate screen is active right now.
    pub fn alt_screen_active(&self) -> bool {
        self.term.mode().contains(TermMode::ALT_SCREEN)
    }

    /// Feeds raw PTY output bytes into the VT emulator.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.scan_osc_cwd(bytes);
        let was_alt = self.term.mode().contains(TermMode::ALT_SCREEN);
        if !was_alt {
            // Carry a small overlap tail so DECSET sequences like `\x1b[?1049h` or `\x1b[?1;1049h`
            // straddling two 16 KiB reads still trigger normal-screen scrollback capture.
            let tail_len = self.alt_scan_tail.len();
            let mut split_at = None;
            if tail_len == 0 {
                if let Some(pos) = find_alt_screen_enter(bytes) {
                    split_at = Some(pos);
                }
            } else {
                let mut combined = Vec::with_capacity(tail_len + bytes.len());
                combined.extend_from_slice(&self.alt_scan_tail);
                combined.extend_from_slice(bytes);
                if let Some(pos) = find_alt_screen_enter(&combined) {
                    split_at = Some(pos.saturating_sub(tail_len));
                }
            }

            if let Some(pos) = split_at {
                if pos > 0 {
                    self.processor.advance(&mut self.term, &bytes[..pos]);
                }
                if !self.term.mode().contains(TermMode::ALT_SCREEN) {
                    let grid = self.term.grid();
                    let (normal_ansi, _) = serialize_grid_range(
                        grid,
                        -(grid.history_size() as i32),
                        grid.screen_lines() as i32,
                        grid.columns(),
                        true,
                        true,
                    );
                    self.saved_normal_scrollback_ansi = normal_ansi;
                    self.saved_normal_scrollback_lines = grid.history_size();
                }
                self.processor.advance(&mut self.term, &bytes[pos..]);
            } else {
                self.processor.advance(&mut self.term, bytes);
            }

            self.alt_scan_tail.clear();
            let keep = bytes.len().min(24);
            self.alt_scan_tail
                .extend_from_slice(&bytes[bytes.len() - keep..]);
        } else {
            self.alt_scan_tail.clear();
            self.processor.advance(&mut self.term, bytes);
        }

        if !self.term.mode().contains(TermMode::ALT_SCREEN)
            && !self.saved_normal_scrollback_ansi.is_empty()
        {
            // Release backing heap capacity when leaving alternate screen.
            self.saved_normal_scrollback_ansi = String::new();
            self.saved_normal_scrollback_lines = 0;
        }
        if self.term.mode().contains(TermMode::ALT_SCREEN) {
            self.alt_screen_seen = true;
        }
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        let cols = cols.max(1);
        let rows = rows.max(1);
        self.cols = cols;
        self.rows = rows;
        let size = TermSize {
            cols: cols as usize,
            rows: rows as usize,
        };
        self.term.resize(size);
    }

    pub fn clear_scrollback(&mut self) {
        self.term.grid_mut().clear_history();
    }

    pub fn reset_input_modes(&mut self) -> &'static str {
        const RESET: &str = "\x1b[?2004l\x1b[?9l\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1004l\x1b[?1006l\x1b[?1015l\x1b[?1016l\x1b[?1l\x1b[>4;0m\x1b[<u";
        self.processor.advance(&mut self.term, RESET.as_bytes());
        RESET
    }

    pub fn focus_reporting_enabled(&self) -> bool {
        self.term.mode().contains(TermMode::FOCUS_IN_OUT)
    }

    pub fn cols(&self) -> u16 {
        self.cols
    }

    pub fn rows(&self) -> u16 {
        self.rows
    }

    pub fn cwd(&self) -> Option<String> {
        self.cwd.clone()
    }

    pub fn modes(&self) -> TerminalModes {
        let mode = *self.term.mode();
        let alternate_screen = mode.contains(TermMode::ALT_SCREEN);
        let mouse_tracking_mode = if mode.contains(TermMode::MOUSE_MOTION) {
            Some("any")
        } else if mode.contains(TermMode::MOUSE_DRAG) {
            Some("drag")
        } else if mode.contains(TermMode::MOUSE_REPORT_CLICK) {
            Some("vt200")
        } else {
            Some("none")
        };
        let mouse_tracking = mouse_tracking_mode != Some("none");
        let sgr_mouse_mode = mode.contains(TermMode::SGR_MOUSE);
        let kitty_flags = kitty_keyboard_flags_from_mode(mode);

        TerminalModes {
            bracketed_paste: mode.contains(TermMode::BRACKETED_PASTE),
            mouse_tracking,
            mouse_tracking_mode,
            sgr_mouse_mode: Some(sgr_mouse_mode),
            sgr_mouse_pixels_mode: Some(false),
            // Match the reference headless emulator's headless-emulator-modes.ts: report false on alt screen.
            application_cursor: !alternate_screen && mode.contains(TermMode::APP_CURSOR),
            alternate_screen,
            kitty_keyboard_flags: kitty_flags,
            modify_other_keys: None,
        }
    }

    pub fn get_snapshot(
        &self,
        output_sequence: u64,
        scrollback_rows: Option<usize>,
    ) -> TerminalSnapshot {
        let modes = self.modes();
        let grid = self.term.grid();
        let history_size = grid.history_size();
        let screen_lines = grid.screen_lines();
        let cols = grid.columns();
        let show_cursor = self.term.mode().contains(TermMode::SHOW_CURSOR);

        let start_line = if modes.alternate_screen {
            0
        } else {
            let take_history = scrollback_rows.map_or(history_size, |cap| history_size.min(cap));
            -(take_history as i32)
        };

        let (snapshot_ansi, osc_links) = serialize_grid_range(
            grid,
            start_line,
            screen_lines as i32,
            cols,
            show_cursor,
            true,
        );

        let rehydrate_sequences = build_rehydrate_sequences(&modes, *self.term.mode());
        let frame_restore_ansi = if modes.alternate_screen {
            Some(build_frame_restore_ansi(
                grid,
                *self.term.mode(),
                &modes,
                show_cursor,
            ))
        } else {
            None
        };

        let (scrollback_ansi, scrollback_lines) = if modes.alternate_screen {
            (
                self.saved_normal_scrollback_ansi.clone(),
                self.saved_normal_scrollback_lines,
            )
        } else {
            (String::new(), history_size)
        };
        let last_title = self.sink.title.lock().ok().and_then(|t| t.clone());
        TerminalSnapshot {
            snapshot_ansi,
            pending_escape_tail_ansi: None,
            scrollback_ansi,
            osc_links: if osc_links.is_empty() {
                None
            } else {
                Some(osc_links)
            },
            rehydrate_sequences,
            frame_restore_ansi,
            cwd: self.cwd.clone(),
            modes,
            cols: self.cols,
            rows: self.rows,
            scrollback_lines,
            last_title,
            output_sequence: Some(output_sequence),
        }
    }

    pub fn get_visible_projection_snapshot(
        &self,
        output_sequence: u64,
    ) -> TerminalVisibleProjectionSnapshot {
        let modes = self.modes();
        let grid = self.term.grid();
        let screen_lines = grid.screen_lines();
        let cols = grid.columns();
        let mut lines = Vec::with_capacity(screen_lines);
        let mut tail_rows = Vec::with_capacity(screen_lines);
        for line_idx in 0..(screen_lines as i32) {
            let row = &grid[Line(line_idx)];
            let wrapped = cols > 0 && row[Column(cols - 1)].flags.contains(CellFlags::WRAPLINE);
            let mut text = String::with_capacity(cols);
            for c in 0..cols {
                let cell = &row[Column(c)];
                if cell
                    .flags
                    .intersects(CellFlags::WIDE_CHAR_SPACER | CellFlags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }
                text.push(cell.c);
                if let Some(zw) = cell.zerowidth() {
                    for &ch in zw {
                        text.push(ch);
                    }
                }
            }
            let trimmed = text.trim_end_matches(' ');
            let trailing_spaces = text.len().saturating_sub(trimmed.len());
            lines.push(trimmed.to_string());
            tail_rows.push(RuntimeTerminalRowMetadata {
                wrapped,
                trailing_spaces,
            });
        }
        while lines.last().is_some_and(|l| l.is_empty()) {
            lines.pop();
            tail_rows.pop();
        }
        let last_title = self.sink.title.lock().ok().and_then(|t| t.clone());
        TerminalVisibleProjectionSnapshot {
            cols: self.cols,
            rows: self.rows,
            cwd: self.cwd.clone(),
            modes,
            last_title,
            visible_projection: RuntimeTerminalProjection { lines, tail_rows },
            output_sequence,
        }
    }

    pub fn scroll_to_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    fn scan_osc_cwd(&mut self, bytes: &[u8]) {
        for &b in bytes {
            if self.in_osc {
                if self.osc_esc_pending {
                    self.osc_esc_pending = false;
                    if b == b'\\' {
                        self.finish_osc();
                        self.in_osc = false;
                        continue;
                    }
                    if b == b']' {
                        // Unclosed OSC interrupted by a new OSC start: reset cleanly.
                        self.osc_buf.clear();
                        continue;
                    }
                    if b == 0x1b {
                        self.osc_esc_pending = true;
                        continue;
                    }
                    self.osc_buf.push(0x1b);
                }
                if b == 0x07 {
                    self.finish_osc();
                    self.in_osc = false;
                } else if b == 0x1b {
                    self.osc_esc_pending = true;
                } else if self.osc_buf.len() < 4096 {
                    self.osc_buf.push(b);
                } else {
                    self.in_osc = false;
                    self.osc_buf.clear();
                }
            } else if self.osc_esc_pending {
                if b == b']' {
                    self.osc_esc_pending = false;
                    self.in_osc = true;
                    self.osc_buf.clear();
                } else if b != 0x1b {
                    self.osc_esc_pending = false;
                }
            } else if b == 0x1b {
                self.osc_esc_pending = true;
            }
        }
    }

    fn finish_osc(&mut self) {
        if let Ok(text) = std::str::from_utf8(&self.osc_buf) {
            if let Some(status) = parse_osc7501(text) {
                // A declaration is semantic state, not grid content: record it and bump the
                // sequence so a polling client can observe the change even when the grid is
                // identical (an agent going `working` -> `blocked` prints nothing).
                self.declared_status = Some(status);
                self.declared_sequence = self.declared_sequence.saturating_add(1);
            } else if let Some(rest) = text.strip_prefix("7;") {
                if let Some(path) = parse_osc7_file_uri(rest) {
                    self.cwd = Some(path);
                }
            }
        }
        self.osc_buf.clear();
    }
}

/// Finds the byte index of a DECSET sequence (`\x1b[?...h`) enabling mode 1049, 1047, or 47,
/// including combined parameter lists like `\x1b[?1;1049;2004h`.
fn find_alt_screen_enter(bytes: &[u8]) -> Option<usize> {
    let mut i = 0;
    while i + 3 < bytes.len() {
        if bytes[i] == 0x1b && bytes[i + 1] == b'[' && bytes[i + 2] == b'?' {
            let mut j = i + 3;
            while j < bytes.len() && (bytes[j].is_ascii_digit() || bytes[j] == b';') {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'h' {
                if let Ok(params) = std::str::from_utf8(&bytes[i + 3..j]) {
                    if params
                        .split(';')
                        .any(|p| matches!(p, "1049" | "1047" | "47"))
                    {
                        return Some(i);
                    }
                }
            }
            i = j;
        } else {
            i += 1;
        }
    }
    None
}

fn parse_osc7_file_uri(uri: &str) -> Option<String> {
    // Check raw bytes first so a multibyte UTF-8 character straddling byte 7 can never panic.
    if !uri
        .as_bytes()
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"file://"))
    {
        return None;
    }
    let without_scheme = &uri[7..];
    let slash_idx = without_scheme.find('/')?;
    let encoded_path = &without_scheme[slash_idx..];
    let mut out = Vec::with_capacity(encoded_path.len());
    let bytes = encoded_path.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex_str, 16) {
                    if val == 0 {
                        return None;
                    }
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        if bytes[i] == 0 {
            return None;
        }
        out.push(bytes[i]);
        i += 1;
    }
    let decoded = String::from_utf8(out).ok()?;
    // On Windows drive-letter URIs (`file:///C:/Users/...`), strip the leading slash.
    let dbytes = decoded.as_bytes();
    if dbytes.len() >= 3
        && dbytes[0] == b'/'
        && dbytes[1].is_ascii_alphabetic()
        && dbytes[2] == b':'
    {
        return Some(decoded[1..].to_string());
    }
    Some(decoded)
}

fn kitty_keyboard_flags_from_mode(mode: TermMode) -> u32 {
    let mut flags = 0u32;
    if mode.contains(TermMode::DISAMBIGUATE_ESC_CODES) {
        flags |= 1;
    }
    if mode.contains(TermMode::REPORT_EVENT_TYPES) {
        flags |= 2;
    }
    if mode.contains(TermMode::REPORT_ALTERNATE_KEYS) {
        flags |= 4;
    }
    if mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC) {
        flags |= 8;
    }
    if mode.contains(TermMode::REPORT_ASSOCIATED_TEXT) {
        flags |= 16;
    }
    flags
}

fn append_input_mode_sequences(seq: &mut String, modes: &TerminalModes, term_mode: TermMode) {
    if modes.bracketed_paste {
        seq.push_str("\x1b[?2004h");
    }
    if term_mode.contains(TermMode::APP_CURSOR) {
        seq.push_str("\x1b[?1h");
    }
    if term_mode.contains(TermMode::APP_KEYPAD) {
        seq.push_str("\x1b[?66h");
    }
    if term_mode.contains(TermMode::INSERT) {
        seq.push_str("\x1b[4h");
    }
    if term_mode.contains(TermMode::FOCUS_IN_OUT) {
        seq.push_str("\x1b[?1004h");
    }
    if !term_mode.contains(TermMode::LINE_WRAP) {
        seq.push_str("\x1b[?7l");
    }
    match modes.mouse_tracking_mode {
        Some("vt200") => seq.push_str("\x1b[?1000h"),
        Some("drag") => seq.push_str("\x1b[?1002h"),
        Some("any") => seq.push_str("\x1b[?1003h"),
        _ => {}
    }
    if modes.mouse_tracking {
        if modes.sgr_mouse_mode == Some(true) {
            seq.push_str("\x1b[?1006h");
        } else {
            seq.push_str("\x1b[?1006l");
        }
    }
}

fn build_rehydrate_sequences(modes: &TerminalModes, term_mode: TermMode) -> String {
    let mut seq = String::new();
    if modes.alternate_screen {
        seq.push_str("\x1b[0m\x1b[?1049h");
    }
    append_input_mode_sequences(&mut seq, modes, term_mode);
    seq
}

fn build_frame_restore_ansi(
    grid: &alacritty_terminal::grid::Grid<alacritty_terminal::term::cell::Cell>,
    term_mode: TermMode,
    modes: &TerminalModes,
    show_cursor: bool,
) -> String {
    // Emit \x1b[?1049h exactly once (never double-switch alt screen).
    let mut restore = String::from("\x1b[0m\x1b[?1049h");
    append_input_mode_sequences(&mut restore, modes, term_mode);
    let pen = CellStyle::from_cell(&grid.cursor.template);
    if pen != CellStyle::default() {
        write_sgr(&mut restore, pen);
    }
    let cursor = grid.cursor.point;
    let _ = write!(
        restore,
        "\x1b[{};{}H",
        cursor.line.0 + 1,
        cursor.column.0 + 1
    );
    if !show_cursor {
        restore.push_str("\x1b[?25l");
    }
    restore
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct CellStyle {
    fg: Color,
    bg: Color,
    flags: CellFlags,
}

impl Default for CellStyle {
    fn default() -> Self {
        Self {
            fg: Color::Named(NamedColor::Foreground),
            bg: Color::Named(NamedColor::Background),
            flags: CellFlags::empty(),
        }
    }
}

impl CellStyle {
    fn from_cell(cell: &alacritty_terminal::term::cell::Cell) -> Self {
        Self {
            fg: cell.fg,
            bg: cell.bg,
            flags: cell.flags & STYLE_FLAGS_MASK,
        }
    }
}

const STYLE_FLAGS_MASK: CellFlags = CellFlags::BOLD
    .union(CellFlags::DIM)
    .union(CellFlags::ITALIC)
    .union(CellFlags::UNDERLINE)
    .union(CellFlags::DOUBLE_UNDERLINE)
    .union(CellFlags::UNDERCURL)
    .union(CellFlags::DOTTED_UNDERLINE)
    .union(CellFlags::DASHED_UNDERLINE)
    .union(CellFlags::INVERSE)
    .union(CellFlags::HIDDEN)
    .union(CellFlags::STRIKEOUT);

fn serialize_grid_range(
    grid: &alacritty_terminal::grid::Grid<alacritty_terminal::term::cell::Cell>,
    start_line: i32,
    end_line: i32,
    cols: usize,
    show_cursor: bool,
    restore_live_pen: bool,
) -> (String, Vec<TerminalOscLinkRange>) {
    let mut out = String::new();
    let mut links = Vec::new();
    let mut cur_style = CellStyle::default();
    let mut cur_uri: Option<String> = None;

    // Trim completely blank trailing screen rows below the cursor ONLY when no scrollback
    // lines are emitted (start_line >= 0). When start_line < 0, all screen_lines must be emitted
    // so line 0 lands at viewport row 0 instead of shifting downward into the bottom of the screen.
    let cursor = grid.cursor.point;
    let mut effective_end = if start_line < 0 {
        end_line
    } else {
        (cursor.line.0 + 1).clamp(start_line, end_line)
    };
    if start_line >= 0 {
        for line_idx in (effective_end..end_line).rev() {
            let row = &grid[Line(line_idx)];
            let has_content = (0..cols).any(|c| {
                let cell = &row[Column(c)];
                cell.c != ' '
                    || cell.bg != Color::Named(NamedColor::Background)
                    || cell.flags.intersects(STYLE_FLAGS_MASK)
                    || cell.hyperlink().is_some()
            });
            if has_content {
                effective_end = line_idx + 1;
                break;
            }
        }
    }

    for (row_idx, line_idx) in (start_line..effective_end).enumerate() {
        let row = &grid[Line(line_idx)];
        let is_wrapped = cols > 0 && row[Column(cols - 1)].flags.contains(CellFlags::WRAPLINE);

        let mut last_col = 0usize;
        if is_wrapped {
            last_col = cols;
        } else {
            for c in (0..cols).rev() {
                let cell = &row[Column(c)];
                if cell.c != ' '
                    || cell.bg != Color::Named(NamedColor::Background)
                    || cell.flags.intersects(STYLE_FLAGS_MASK)
                    || cell.hyperlink().is_some()
                {
                    last_col = c + 1;
                    break;
                }
            }
        }

        let mut active_link_start: Option<(usize, String)> = None;
        for c in 0..last_col {
            let cell = &row[Column(c)];
            if cell
                .flags
                .intersects(CellFlags::WIDE_CHAR_SPACER | CellFlags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            let cell_uri = cell.hyperlink().map(|h| h.uri().to_string());
            if cell_uri != cur_uri {
                if let Some((start_c, uri)) = active_link_start.take() {
                    links.push(TerminalOscLinkRange {
                        row: row_idx,
                        start_col: start_c,
                        end_col: c,
                        uri,
                    });
                }
                if let Some(ref uri) = cell_uri {
                    let _ = write!(out, "\x1b]8;;{uri}\x1b\\");
                    active_link_start = Some((c, uri.clone()));
                } else {
                    out.push_str("\x1b]8;;\x1b\\");
                }
                cur_uri = cell_uri;
            } else if active_link_start.is_none() {
                if let Some(ref uri) = cell_uri {
                    active_link_start = Some((c, uri.clone()));
                }
            }

            let style = CellStyle::from_cell(cell);
            if style != cur_style {
                write_sgr(&mut out, style);
                cur_style = style;
            }
            out.push(cell.c);
            if let Some(zw) = cell.zerowidth() {
                for &ch in zw {
                    out.push(ch);
                }
            }
        }
        if let Some((start_c, uri)) = active_link_start.take() {
            links.push(TerminalOscLinkRange {
                row: row_idx,
                start_col: start_c,
                end_col: last_col,
                uri,
            });
        }
        // Only omit `\r\n` for a wrapped row when the following row actually emits at least one
        // character to trigger the pending wrap; otherwise an empty next row's `\r\n` cancels the
        // pending wrap and shifts the entire viewport up by one row.
        let next_row_has_chars = line_idx + 1 < effective_end && {
            let next_row = &grid[Line(line_idx + 1)];
            let next_wrapped = cols > 0
                && next_row[Column(cols - 1)]
                    .flags
                    .contains(CellFlags::WRAPLINE);
            next_wrapped
                || (0..cols).any(|c| {
                    let cell = &next_row[Column(c)];
                    cell.c != ' '
                        || cell.bg != Color::Named(NamedColor::Background)
                        || cell.flags.intersects(STYLE_FLAGS_MASK)
                        || cell.hyperlink().is_some()
                })
        };
        if !(is_wrapped && next_row_has_chars) {
            if cur_uri.is_some() {
                out.push_str("\x1b]8;;\x1b\\");
                cur_uri = None;
            }
            if line_idx + 1 < effective_end {
                if cur_style != CellStyle::default() {
                    out.push_str("\x1b[0m");
                    cur_style = CellStyle::default();
                }
                out.push_str("\r\n");
            }
        }
    }

    if cur_uri.is_some() {
        out.push_str("\x1b]8;;\x1b\\");
    }

    // Position cursor; restore pending-wrap (input_needs_wrap) by re-printing the last column cell
    // (or the wide character at cols - 2 when cols - 1 is its WIDE_CHAR_SPACER).
    if grid.cursor.input_needs_wrap && cols > 0 {
        let last_cell = &grid[cursor.line][Column(cols - 1)];
        let (reprint_col_1based, cell) =
            if last_cell.flags.contains(CellFlags::WIDE_CHAR_SPACER) && cols >= 2 {
                (cols - 1, &grid[cursor.line][Column(cols - 2)])
            } else {
                (cols, last_cell)
            };
        let last_style = CellStyle::from_cell(cell);
        let _ = write!(out, "\x1b[{};{}H", cursor.line.0 + 1, reprint_col_1based);
        if last_style != cur_style {
            write_sgr(&mut out, last_style);
            cur_style = last_style;
        }
        out.push(cell.c);
        if let Some(zw) = cell.zerowidth() {
            for &ch in zw {
                out.push(ch);
            }
        }
    } else {
        let _ = write!(out, "\x1b[{};{}H", cursor.line.0 + 1, cursor.column.0 + 1);
    }

    if restore_live_pen {
        let pen = CellStyle::from_cell(&grid.cursor.template);
        if pen != cur_style {
            write_sgr(&mut out, pen);
        }
    } else if cur_style != CellStyle::default() {
        out.push_str("\x1b[0m");
    }

    if !show_cursor {
        out.push_str("\x1b[?25l");
    }
    (out, links)
}

fn write_sgr(out: &mut String, style: CellStyle) {
    out.push_str("\x1b[0");
    if style.flags.contains(CellFlags::BOLD) {
        out.push_str(";1");
    }
    if style.flags.contains(CellFlags::DIM) {
        out.push_str(";2");
    }
    if style.flags.contains(CellFlags::ITALIC) {
        out.push_str(";3");
    }
    if style.flags.contains(CellFlags::DOUBLE_UNDERLINE) {
        out.push_str(";4:2");
    } else if style.flags.contains(CellFlags::UNDERCURL) {
        out.push_str(";4:3");
    } else if style.flags.contains(CellFlags::DOTTED_UNDERLINE) {
        out.push_str(";4:4");
    } else if style.flags.contains(CellFlags::DASHED_UNDERLINE) {
        out.push_str(";4:5");
    } else if style.flags.contains(CellFlags::UNDERLINE) {
        out.push_str(";4");
    }
    if style.flags.contains(CellFlags::INVERSE) {
        out.push_str(";7");
    }
    if style.flags.contains(CellFlags::HIDDEN) {
        out.push_str(";8");
    }
    if style.flags.contains(CellFlags::STRIKEOUT) {
        out.push_str(";9");
    }
    write_color(out, style.fg, true);
    write_color(out, style.bg, false);
    out.push('m');
}

fn write_color(out: &mut String, color: Color, is_fg: bool) {
    match color {
        Color::Named(named) => {
            if let Some(code) = named_color_sgr(named, is_fg) {
                let _ = write!(out, ";{code}");
            }
        }
        Color::Indexed(idx) => {
            let prefix = if is_fg { 38 } else { 48 };
            let _ = write!(out, ";{prefix};5;{idx}");
        }
        Color::Spec(rgb) => {
            let prefix = if is_fg { 38 } else { 48 };
            let _ = write!(out, ";{prefix};2;{};{};{}", rgb.r, rgb.g, rgb.b);
        }
    }
}

fn named_color_sgr(named: NamedColor, is_fg: bool) -> Option<u8> {
    let base: u8 = if is_fg { 30 } else { 40 };
    let bright: u8 = if is_fg { 90 } else { 100 };
    match named {
        NamedColor::Black | NamedColor::DimBlack => Some(base),
        NamedColor::Red | NamedColor::DimRed => Some(base + 1),
        NamedColor::Green | NamedColor::DimGreen => Some(base + 2),
        NamedColor::Yellow | NamedColor::DimYellow => Some(base + 3),
        NamedColor::Blue | NamedColor::DimBlue => Some(base + 4),
        NamedColor::Magenta | NamedColor::DimMagenta => Some(base + 5),
        NamedColor::Cyan | NamedColor::DimCyan => Some(base + 6),
        NamedColor::White | NamedColor::DimWhite => Some(base + 7),
        NamedColor::BrightBlack => Some(bright),
        NamedColor::BrightRed => Some(bright + 1),
        NamedColor::BrightGreen => Some(bright + 2),
        NamedColor::BrightYellow => Some(bright + 3),
        NamedColor::BrightBlue => Some(bright + 4),
        NamedColor::BrightMagenta => Some(bright + 5),
        NamedColor::BrightCyan => Some(bright + 6),
        NamedColor::BrightWhite => Some(bright + 7),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emulator_captures_sgr_osc7_osc8_alt_screen_and_kitty_modes() {
        let mut emu = HeadlessEmulator::new(80, 24, None);
        emu.feed(b"\x1b]7;FILE://localhost/tmp/my%20repo\x07");
        emu.feed(b"\x1b]2;Codedon Test Title\x07");
        emu.feed(b"\x1b[32mhello\x1b[0m \x1b]8;;https://example.com\x1b\\link\x1b]8;;\x1b\\");
        emu.feed(b"\x1b[?2004h\x1b[?1000h\x1b[?1006h\x1b[>1u");

        let snap = emu.get_snapshot(123, None);
        assert_eq!(snap.cwd.as_deref(), Some("/tmp/my repo"));
        assert_eq!(snap.last_title.as_deref(), Some("Codedon Test Title"));
        assert!(snap.modes.bracketed_paste);
        assert!(snap.modes.mouse_tracking);
        assert_eq!(snap.modes.sgr_mouse_mode, Some(true));
        assert_eq!(snap.modes.kitty_keyboard_flags, 1);
        assert!(snap.snapshot_ansi.contains("hello"));
        assert!(snap.snapshot_ansi.contains("https://example.com"));
        // Must not emit 23 blank trailing newlines for a single-line prompt.
        assert!(!snap.snapshot_ansi.contains("\r\n\r\n"));
        let links = snap.osc_links.expect("osc links");
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].uri, "https://example.com");
        assert_eq!(snap.output_sequence, Some(123));

        // Combined & chunk-split DECSET alt-screen entry must still capture scrollbackAnsi,
        // and frameRestoreAnsi must contain \x1b[?1049h exactly once.
        emu.feed(b"\x1b[?1;10");
        emu.feed(b"49hALT SCREEN");
        let alt_snap = emu.get_snapshot(140, None);
        assert!(alt_snap.modes.alternate_screen);
        let frame_restore = alt_snap.frame_restore_ansi.expect("frame_restore_ansi");
        assert_eq!(frame_restore.matches("\x1b[?1049h").count(), 1);
        assert!(alt_snap.snapshot_ansi.contains("ALT SCREEN"));
        assert!(alt_snap.scrollback_ansi.contains("hello"));

        let proj = emu.get_visible_projection_snapshot(140);
        assert_eq!(proj.output_sequence, 140);
        assert_eq!(
            proj.visible_projection.lines.len(),
            proj.visible_projection.tail_rows.len()
        );
        assert!(proj
            .visible_projection
            .lines
            .iter()
            .any(|l| l.contains("ALT SCREEN")));
    }

    #[test]
    fn osc7_parses_windows_drive_paths_and_rejects_nul() {
        assert_eq!(
            parse_osc7_file_uri("file:///C:/Users/dev/my%20app").as_deref(),
            Some("C:/Users/dev/my app")
        );
        assert_eq!(parse_osc7_file_uri("file://localhost/tmp/bad%00path"), None);
        // Multibyte UTF-8 straddling byte 7 must return None without panicking.
        assert_eq!(parse_osc7_file_uri("éééé/not-a-file-uri"), None);
        assert_eq!(parse_osc7_file_uri("abc🐳def"), None);
    }

    #[test]
    fn snapshot_roundtrip_with_scrollback_and_clear_preserves_screen_rows_and_cursor() {
        let mut src = HeadlessEmulator::new(40, 10, None);
        for i in 0..25 {
            src.feed(format!("scrollback-line-{i}\r\n").as_bytes());
        }
        // Clear screen and write a prompt at row 0 (rows 1..9 blank, history_size > 0).
        src.feed(b"\x1b[H\x1b[2JPROMPT$ ");
        let snap = src.get_snapshot(100, None);
        assert!(snap.scrollback_lines > 0);

        let mut dst = HeadlessEmulator::new(40, 10, None);
        dst.feed(snap.snapshot_ansi.as_bytes());

        let dst_proj = dst.get_visible_projection_snapshot(100);
        assert_eq!(dst_proj.visible_projection.lines, vec!["PROMPT$"]);
        assert_eq!(dst.term.grid().cursor.point.line.0, 0);
        assert_eq!(dst.term.grid().cursor.point.column.0, 8);
    }

    #[test]
    fn snapshot_roundtrip_preserves_wide_char_at_right_margin_with_pending_wrap() {
        // 10 columns: 8 ASCII chars + 2-cell wide emoji at cols 8..9 -> input_needs_wrap = true.
        let mut src = HeadlessEmulator::new(10, 4, None);
        src.feed("12345678🐳".as_bytes());
        assert!(src.term.grid().cursor.input_needs_wrap);

        let snap = src.get_snapshot(10, None);
        let mut dst = HeadlessEmulator::new(10, 4, None);
        dst.feed(snap.snapshot_ansi.as_bytes());

        let dst_proj = dst.get_visible_projection_snapshot(10);
        assert_eq!(dst_proj.visible_projection.lines, vec!["12345678🐳"]);
        assert!(dst.term.grid().cursor.input_needs_wrap);
    }

    #[test]
    fn fuzz_osc7_parser_never_panics_or_emits_nul_across_5000_multibyte_inputs() {
        let pieces = [
            "file://",
            "FILE://",
            "localhost",
            "/tmp/",
            "é",
            "中",
            "🐳",
            "%20",
            "%00",
            "%zz",
            "C:/",
            "a",
        ];
        let mut rng = 0xfeed_face_cafe_beefu64;
        for _ in 0..5000 {
            let count = {
                rng ^= rng << 13;
                rng ^= rng >> 7;
                rng ^= rng << 17;
                (rng % 8) as usize + 1
            };
            let mut s = String::new();
            for _ in 0..count {
                rng ^= rng << 13;
                rng ^= rng >> 7;
                rng ^= rng << 17;
                s.push_str(pieces[(rng as usize) % pieces.len()]);
            }
            if let Some(decoded) = parse_osc7_file_uri(&s) {
                assert!(!decoded.contains('\0'), "NUL leaked in {decoded:?}");
            }
        }
    }

    #[test]
    fn fuzz_vt_snapshot_roundtrip_preserves_visible_grid_and_cursor_across_300_programs() {
        let ops: &[&[u8]] = &[
            b"hello world\r\n",
            b"\x1b[38;5;196mRED\x1b[0m ",
            b"\x1b[38;2;10;200;100mRGB\x1b[0m\r\n",
            "emoji 🐳 wide 漢\r\n".as_bytes(),
            b"\x1b[H\x1b[2JPROMPT$ ",
            b"\x1b[2;5HCURSOR_JUMP",
            b"\x1b]8;;https://codedon.dev\x1b\\LINK\x1b]8;;\x1b\\ ",
            b"12345678901234567890",
        ];
        let mut rng = 0xdead_beef_1234_5678u64;
        for case in 0..300 {
            let mut src = HeadlessEmulator::new(20, 8, None);
            let steps = {
                rng ^= rng << 13;
                rng ^= rng >> 7;
                rng ^= rng << 17;
                (rng % 20) as usize + 1
            };
            for _ in 0..steps {
                rng ^= rng << 13;
                rng ^= rng >> 7;
                rng ^= rng << 17;
                src.feed(ops[(rng as usize) % ops.len()]);
            }
            let snap = src.get_snapshot(case as u64, None);
            let mut dst = HeadlessEmulator::new(20, 8, None);
            dst.feed(snap.snapshot_ansi.as_bytes());

            let src_proj = src.get_visible_projection_snapshot(case as u64);
            let dst_proj = dst.get_visible_projection_snapshot(case as u64);
            assert_eq!(
                dst_proj.visible_projection.lines, src_proj.visible_projection.lines,
                "visible lines diverged on case {case}"
            );
            assert_eq!(
                dst.term.grid().cursor.point,
                src.term.grid().cursor.point,
                "cursor point diverged on case {case}"
            );
            assert_eq!(
                dst.term.grid().cursor.input_needs_wrap,
                src.term.grid().cursor.input_needs_wrap,
                "input_needs_wrap diverged on case {case}"
            );
        }
    }

    fn fixture_byte_sequences() -> Vec<(String, Vec<u8>, String)> {
        let raw = include_str!("../fixtures/osc7501.json");
        let fixture: serde_json::Value = serde_json::from_str(raw).expect("fixture json");
        fixture["cases"]
            .as_array()
            .expect("cases array")
            .iter()
            .map(|case| {
                let name = case["name"].as_str().expect("name").to_string();
                let hex = case["bytes"].as_str().expect("bytes");
                assert_eq!(hex.len() % 2, 0, "case {name}: hex must have whole bytes");
                let bytes = (0..hex.len())
                    .step_by(2)
                    .map(|index| u8::from_str_radix(&hex[index..index + 2], 16).expect("hex"))
                    .collect();
                let expected = case["expect"].as_str().expect("expect").to_string();
                (name, bytes, expected)
            })
            .collect()
    }

    /// The recorded OSC 7501 sequences (`fixtures/osc7501.json`): every declared form sets the
    /// semantic status, and every negative control leaves it unset so the desktop's heuristic
    /// stays in charge. This is the parser contract, proven on the exact PTY bytes.
    #[test]
    fn recorded_osc_7501_sequences_declare_exactly_the_declared_status() {
        let cases = fixture_byte_sequences();
        assert!(cases.len() >= 12, "the fixture carries the recorded forms");
        for (name, bytes, expected) in cases {
            let mut emulator = HeadlessEmulator::new(20, 8, None);
            emulator.feed(&bytes);
            if expected == "none" {
                assert_eq!(
                    emulator.declared_status(),
                    None,
                    "case {name}: a control row must not declare a status"
                );
                assert_eq!(
                    emulator.declared_sequence(),
                    0,
                    "case {name}: a control row must not bump the declaration counter"
                );
            } else {
                assert_eq!(
                    emulator.declared_status().map(DeclaredStatus::key),
                    Some(expected.as_str()),
                    "case {name}"
                );
                assert_eq!(emulator.declared_sequence(), 1, "case {name}");
            }
        }
    }

    /// A declaration its writer split across two PTY reads is still one declaration: the
    /// scanner carries the partial OSC, exactly like it does for OSC 7.
    #[test]
    fn a_declaration_split_across_reads_is_one_declaration() {
        let mut emulator = HeadlessEmulator::new(20, 8, None);
        emulator.feed(b"\x1b]7501;wor");
        assert_eq!(emulator.declared_status(), None);
        emulator.feed(b"king\x07");
        assert_eq!(emulator.declared_status(), Some(DeclaredStatus::Working));
        assert_eq!(emulator.declared_sequence(), 1);
        // A later declaration replaces the first and bumps the counter; the grid is untouched
        // by the sequence itself, so a poller that only watches output can still see the change.
        emulator.feed(b"\x1b]7501;blocked\x07");
        assert_eq!(emulator.declared_status(), Some(DeclaredStatus::Blocked));
        assert_eq!(emulator.declared_sequence(), 2);
    }

    /// `unknown` is the fallback word, not a declaration: it must never override the
    /// heuristic, and an agent that starts declaring later still wins from then on.
    #[test]
    fn unknown_is_silence_and_a_later_declaration_still_wins() {
        let mut emulator = HeadlessEmulator::new(20, 8, None);
        emulator.feed(b"\x1b]7501;unknown\x07");
        assert_eq!(emulator.declared_status(), None);
        emulator.feed(b"\x1b]7501;done\x07");
        assert_eq!(emulator.declared_status(), Some(DeclaredStatus::Done));
        assert_eq!(
            DeclaredStatus::from_key("  BLOCKED "),
            Some(DeclaredStatus::Blocked)
        );
        assert_eq!(
            DeclaredStatus::from_key("needs_input"),
            Some(DeclaredStatus::Blocked)
        );
        assert_eq!(DeclaredStatus::from_key("unknown"), None);
        assert_eq!(DeclaredStatus::from_key(""), None);
    }
}
