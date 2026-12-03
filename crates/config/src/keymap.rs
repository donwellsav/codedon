//! The keymap: parse, resolve, conflict detection, the "which command runs here?" inspector, and the
//! generated default-keymap artifact.
//!
//! `keymap.json` is JSONC and is *data*: groups of `sequence -> command` bindings, each group naming
//! one context. User groups are appended after the compiled defaults, so a later group wins at the
//! same context depth (research §5.4). The Rust side owns parsing, precedence and conflicts; the
//! browser owns event normalisation and matching, and `contract/keymap-vectors.json` is the shared
//! conformance fixture (research §5.8).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::chord::{
    Chord, ChordError, Platform, Sequence, parse_chord, parse_sequence, wcag_violation,
};
use crate::command::CommandId;
use crate::error::ConfigError;
use crate::menu::is_menu_command;

/// The ordered context tree. Deeper wins; a binding names exactly one context.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Context {
    /// Always available.
    Global,
    /// An open workspace exists.
    Workspace,
    /// A side panel (palette, settings) has focus.
    Panel,
    /// The workspace search sidebar has focus.
    Search,
    /// The editor has focus.
    Editor,
    /// A terminal has focus.
    Terminal,
    /// A modal dialog is open (highest: a field's `Mod+W` must not close a tab).
    Dialog,
}

impl Context {
    /// The precedence depth (higher wins).
    #[must_use]
    pub const fn depth(self) -> u8 {
        match self {
            Self::Global => 0,
            Self::Workspace => 1,
            Self::Panel => 2,
            Self::Search => 3,
            Self::Editor => 4,
            Self::Terminal => 5,
            Self::Dialog => 6,
        }
    }

    /// The wire name (`global`, `editor`, …).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Workspace => "workspace",
            Self::Panel => "panel",
            Self::Search => "search",
            Self::Editor => "editor",
            Self::Terminal => "terminal",
            Self::Dialog => "dialog",
        }
    }

    /// Parse a wire name (`None` for an unknown context).
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "global" => Some(Self::Global),
            "workspace" => Some(Self::Workspace),
            "panel" => Some(Self::Panel),
            "search" => Some(Self::Search),
            "editor" => Some(Self::Editor),
            "terminal" => Some(Self::Terminal),
            "dialog" => Some(Self::Dialog),
            _ => None,
        }
    }
}

/// Every context, in precedence order (the Settings → Keys "when" choices).
pub const CONTEXTS: &[Context] = &[
    Context::Global,
    Context::Workspace,
    Context::Panel,
    Context::Search,
    Context::Editor,
    Context::Terminal,
    Context::Dialog,
];

impl std::fmt::Display for Context {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Where a binding came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BindingSource {
    /// The compiled default table.
    Default,
    /// The user's `keymap.json`.
    User,
    /// The one-time import of the old product's keymap.
    Legacy,
}

impl BindingSource {
    /// The wire label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::User => "user",
            Self::Legacy => "legacy",
        }
    }
}

/// One resolved binding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolvedBinding {
    /// The command it runs.
    pub command: CommandId,
    /// The chord sequence (canonical text).
    pub sequence: String,
    /// The platform display string (the palette hint uses this, never a literal).
    pub display: String,
    /// The native-menu accelerator, when this is a single stroke.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accelerator: Option<String>,
    /// The context it applies in.
    pub context: Context,
    /// Default or user.
    pub source: BindingSource,
    /// The group index (defaults first, then user groups).
    pub group: usize,
}

/// A same-context collision between two commands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeymapConflict {
    /// The canonical sequence both commands claim.
    pub sequence: String,
    /// The context.
    pub context: Context,
    /// Every command claiming it, in precedence order (last wins).
    pub commands: Vec<CommandId>,
    /// The command the resolver will run.
    pub winner: CommandId,
    /// `error`: the file loads and the runtime stays deterministic, but the settings UI shows the
    /// problem and the user must pick one.
    pub severity: String,
}

/// The severity of a keymap problem.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// Blocks nothing at runtime but is a real problem (reserved chord, parse error).
    Error,
    /// A note (prefix ambiguity, shadowed binding, unknown command id).
    Warning,
    /// Informational.
    Info,
}

/// One keymap problem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeymapProblem {
    /// Stable code (`reserved_chord`, `unknown_command`, `invalid_chord`, `unknown_context`,
    /// `prefix_ambiguity`, `shadowed`, `wcag`, `parse`).
    pub code: String,
    /// The severity.
    pub severity: Severity,
    /// The sentence shown to the user.
    pub message: String,
    /// The binding text, when the problem is about one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binding: Option<String>,
}

impl KeymapProblem {
    fn new(
        code: &str,
        severity: Severity,
        message: impl Into<String>,
        binding: Option<&str>,
    ) -> Self {
        Self {
            code: code.to_string(),
            severity,
            message: message.into(),
            binding: binding.map(str::to_string),
        }
    }
}

/// A chord the webview or OS reserves for this platform (shown in Settings → Keys and refused when
/// a user tries to record it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReservedChordView {
    /// The canonical sequence.
    pub sequence: String,
    /// Why it is reserved.
    pub reason: String,
    /// The platform it is reserved on (`macos`), or `None` when every platform reserves it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
}

/// Where the keymap came from (for About/doctor).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeymapSource {
    /// `defaults` or `user`.
    pub layer: String,
    /// The file path, when there is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The file digest (SHA-256 hex), when a file was read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
    /// Whether the file exists.
    pub present: bool,
    /// Bindings contributed by this layer.
    pub bindings: usize,
}

/// The resolved keymap the webview consumes (it never parses `keymap.json` itself).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeymapSnapshot {
    /// Artifact tag.
    pub schema: String,
    /// The resolution platform (`windows`/`macos`/`linux`).
    pub platform: String,
    /// Every binding, defaults first then user groups in order.
    pub bindings: Vec<ResolvedBinding>,
    /// Command → accelerator for the native menu, resolved from the bindings (single-stroke global
    /// bindings only; a sequence cannot be an accelerator).
    pub menu_accelerators: BTreeMap<String, String>,
    /// Same-context collisions.
    pub conflicts: Vec<KeymapConflict>,
    /// Warnings and errors (the file still loads).
    pub problems: Vec<KeymapProblem>,
    /// Chords the current platform reserves for the OS/webview (refused when recorded).
    pub reserved: Vec<ReservedChordView>,
    /// The layers.
    pub sources: Vec<KeymapSource>,
    /// How many bindings the user layer contributed.
    pub user_binding_count: usize,
}

impl KeymapSnapshot {
    /// The binding that would run `command` in `context` (deepest/last wins).
    #[must_use]
    pub fn binding_for(&self, command: CommandId) -> Option<&ResolvedBinding> {
        self.bindings
            .iter()
            .rev()
            .find(|binding| binding.command == command)
    }

    /// Every binding of a command, in precedence order.
    #[must_use]
    pub fn bindings_for(&self, command: CommandId) -> Vec<&ResolvedBinding> {
        self.bindings
            .iter()
            .filter(|binding| binding.command == command)
            .collect()
    }
}

/// Default chord(s) for a command, as written in the compiled table.
///
/// Every user-facing [`CommandId`] has at least one binding here (a unit test is the gate). The
/// table follows VS Code / Zed conventions where one exists (`Mod+Shift+E` Explorer, `Mod+Shift+F`
/// Search, `Mod+Shift+G` Source Control, `Mod+Shift+D` Debug, ``Ctrl+` `` Terminal) and reserves the
/// `Mod+Shift+<letter>` band for the surfaces of this product. `Mod+Alt+<letter>` is the
/// preferences/help band and `Mod+Alt+Shift+<letter>` the destructive/reset band, so a user can read
/// the scheme rather than memorise it.
const DEFAULT_BINDINGS: &[(&str, &str, CommandId)] = &[
    // ── global: search, navigation and files ──────────────────────────────────────────────
    ("global", "Mod+Shift+P", CommandId::CommandPalette),
    ("global", "F1", CommandId::CommandPalette),
    ("global", "Mod+K", CommandId::CommandPaletteUnified),
    ("global", "Mod+P", CommandId::QuickOpen),
    ("global", "Mod+S", CommandId::FileSave),
    ("global", "Mod+Alt+W", CommandId::TabClose),
    // The global MRU switcher. Ctrl (never Mod) keeps Cmd+Tab as the OS window switcher on macOS
    // and matches the old product's chord on Windows/Linux.
    ("global", "Ctrl+Tab", CommandId::TabNext),
    ("global", "Ctrl+Shift+Tab", CommandId::TabPrevious),
    ("global", "Mod+O", CommandId::WorkspaceOpen),
    ("global", "Mod+Alt+R", CommandId::WorkspaceRefresh),
    ("global", "Mod+Alt+T", CommandId::WorkspaceTrust),
    ("global", "Mod+0", CommandId::FocusSidebar),
    ("global", "Mod+B", CommandId::ToggleSidebar),
    // ── global: the `Mod+Shift+<letter>` surface band ─────────────────────────────────────
    ("global", "Mod+Shift+E", CommandId::ViewExplorer),
    ("global", "Mod+Shift+F", CommandId::ViewSearch),
    ("global", "Mod+Shift+H", CommandId::ViewHome),
    ("global", "Mod+Shift+G", CommandId::ActivityChanges),
    ("global", "Mod+Shift+D", CommandId::DockDebug),
    ("global", "Mod+Shift+M", CommandId::ActivityProblems),
    ("global", "Mod+Shift+A", CommandId::ActivityAgents),
    ("global", "Mod+Shift+B", CommandId::ActivityLibrary),
    ("global", "Mod+Shift+O", CommandId::ActivityJobs),
    ("global", "Mod+Shift+X", CommandId::ActivityTools),
    ("global", "Mod+Shift+T", CommandId::DockTasks),
    ("global", "Mod+Shift+U", CommandId::DockOutput),
    ("global", "Mod+Shift+K", CommandId::DockTools),
    // Both `Ctrl+` and `Mod+Shift+J` open the terminal dock: the first is the VS Code convention,
    // the second the old product's maximize chord. Neither is a reserved webview chord.
    ("global", "Ctrl+Backquote", CommandId::DockTerminal),
    ("global", "Mod+Shift+J", CommandId::DockTerminal),
    // Receipts and workflows keep the `Mod+Alt+Shift` band off the WKWebView-swallowed
    // `Mod+Shift+I` (Web Inspector) and the OS-close `Mod+Shift+W`.
    ("global", "Mod+Alt+Shift+Y", CommandId::ActivityReceipts),
    ("global", "Mod+Alt+Shift+W", CommandId::ActivityWorkflows),
    ("global", "Mod+Shift+Y", CommandId::ThemeToggle),
    ("global", "Mod+Shift+R", CommandId::EngineRestart),
    ("global", "Mod+Shift+S", CommandId::HelpShortcuts),
    // ── global: the preferences band (`Mod+Alt+<letter>`) ─────────────────────────────────
    ("global", "Mod+,", CommandId::SettingsOpen),
    ("global", "Mod+Alt+,", CommandId::SettingsOpenFile),
    ("global", "Mod+Alt+K", CommandId::KeymapOpen),
    ("global", "Mod+Alt+G", CommandId::ViewDoctor),
    ("global", "Mod+Alt+M", CommandId::MotionToggle),
    ("global", "Mod+Alt+D", CommandId::DensityToggle),
    // The overview toggle sits beside the other editor chrome: a preferences-band chord because it
    // changes a persisted editor setting, not a momentary view (unlike `Mod+B`/`Ctrl+``).
    ("global", "Mod+Alt+N", CommandId::EditorMinimapToggle),
    ("global", "Mod+Alt+A", CommandId::AboutOpen),
    ("global", "Mod+Alt+L", CommandId::AboutLicences),
    // ── global: the destructive/reset band (`Mod+Alt+Shift+<letter>`) ─────────────────────
    ("global", "Mod+Alt+Shift+,", CommandId::SettingsReset),
    ("global", "Mod+Alt+Shift+K", CommandId::KeymapOpenFile),
    ("global", "Mod+Alt+Shift+I", CommandId::KeymapInspect),
    ("global", "Mod+Alt+Shift+R", CommandId::KeymapReset),
    ("global", "Mod+Alt+Shift+M", CommandId::KeymapImportOld),
    ("global", "Mod+Alt+Shift+C", CommandId::HelpCopyDiagnostics),
    ("global", "Mod+Alt+Shift+L", CommandId::HelpRevealLogs),
    ("global", "Mod+Alt+Shift+H", CommandId::HelpResetOnboarding),
    ("global", "Mod+Alt+Shift+S", CommandId::OnboardingSkip),
    // ── editor: the chords that only mean something with a buffer focused ─────────────────
    ("editor", "Ctrl+PageDown", CommandId::TabNext),
    ("editor", "Ctrl+PageUp", CommandId::TabPrevious),
    ("editor", "Ctrl+F4", CommandId::TabClose),
    ("editor", "F8", CommandId::ActivityProblems),
    // ── search: refreshing the workspace while the results are focused ────────────────────
    ("search", "F5", CommandId::WorkspaceRefresh),
    // ── terminal: collapse the dock without leaving the shell (the old product's Ctrl+J) ──
    ("terminal", "Ctrl+J", CommandId::DockTerminal),
];

/// Which platforms a reserved chord applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReservedOn {
    /// Reserved on every platform (the webview or the OS).
    Everywhere,
    /// A macOS-only OS/webview shortcut.
    Macos,
}

/// One reserved chord and its reason.
#[derive(Debug, Clone, Copy)]
pub struct ReservedChord {
    /// Canonical sequence.
    pub sequence: &'static str,
    /// The platform scope.
    pub on: ReservedOn,
    /// The sentence the settings UI shows and the recorder refuses with.
    pub reason: &'static str,
}

/// Chords the webview or OS reserves; binding one is an **error** in the settings UI (research §5.2,
/// §5.7). The first group is reserved on every platform (`Cmd+Shift+L` was observed swallowed by
/// WKWebView in a Tauri app, ADR 0053); the second is the macOS menu/OS shortcut set. A macOS-only
/// entry does not restrict a Windows/Linux user. The real-shell smoke matrix extends this list.
pub const RESERVED_CHORDS: &[ReservedChord] = &[
    ReservedChord {
        sequence: "Mod+W",
        on: ReservedOn::Everywhere,
        reason: "the window/webview closes the window",
    },
    ReservedChord {
        sequence: "Mod+T",
        on: ReservedOn::Everywhere,
        reason: "the webview opens a new tab",
    },
    ReservedChord {
        sequence: "Mod+N",
        on: ReservedOn::Everywhere,
        reason: "the webview creates a new window",
    },
    ReservedChord {
        sequence: "Mod+R",
        on: ReservedOn::Everywhere,
        reason: "the webview reloads the page",
    },
    ReservedChord {
        sequence: "Mod+Q",
        on: ReservedOn::Everywhere,
        reason: "the OS quits the application",
    },
    ReservedChord {
        sequence: "Mod+L",
        on: ReservedOn::Everywhere,
        reason: "the browser focuses its location bar",
    },
    ReservedChord {
        sequence: "Mod+Shift+L",
        on: ReservedOn::Everywhere,
        reason: "observed swallowed by WKWebView (Tauri ADR 0053)",
    },
    // ── macOS menu/OS shortcuts (the task's "reserved macOS chords") ─────────────────────
    ReservedChord {
        sequence: "Mod+Space",
        on: ReservedOn::Macos,
        reason: "Spotlight owns Cmd+Space on macOS",
    },
    ReservedChord {
        sequence: "Mod+Tab",
        on: ReservedOn::Macos,
        reason: "the macOS application switcher owns Cmd+Tab",
    },
    ReservedChord {
        sequence: "Mod+Backquote",
        on: ReservedOn::Macos,
        reason: "the macOS window cycler owns Cmd+`",
    },
    ReservedChord {
        sequence: "Mod+H",
        on: ReservedOn::Macos,
        reason: "the macOS Hide menu owns Cmd+H",
    },
    ReservedChord {
        sequence: "Mod+M",
        on: ReservedOn::Macos,
        reason: "the macOS Minimize menu owns Cmd+M",
    },
    ReservedChord {
        sequence: "Mod+Shift+Q",
        on: ReservedOn::Macos,
        reason: "the macOS log-out shortcut owns Cmd+Shift+Q",
    },
    ReservedChord {
        sequence: "Mod+Shift+3",
        on: ReservedOn::Macos,
        reason: "the macOS screenshot shortcut owns Cmd+Shift+3",
    },
    ReservedChord {
        sequence: "Mod+Shift+4",
        on: ReservedOn::Macos,
        reason: "the macOS screenshot shortcut owns Cmd+Shift+4",
    },
    ReservedChord {
        sequence: "Mod+Shift+5",
        on: ReservedOn::Macos,
        reason: "the macOS screenshot shortcut owns Cmd+Shift+5",
    },
];

/// Is this chord reserved on `platform`? Returns the reason.
#[must_use]
pub fn reserved_reason(sequence: &str, platform: Platform) -> Option<&'static str> {
    RESERVED_CHORDS
        .iter()
        .find(|chord| {
            chord.sequence == sequence
                && (chord.on == ReservedOn::Everywhere
                    || (chord.on == ReservedOn::Macos && platform == Platform::Macos))
        })
        .map(|chord| chord.reason)
}

/// The reserved chords that apply to `platform`, as the Settings → Keys list shows them.
#[must_use]
pub fn reserved_chords(platform: Platform) -> Vec<ReservedChordView> {
    RESERVED_CHORDS
        .iter()
        .filter(|chord| {
            chord.on == ReservedOn::Everywhere
                || (chord.on == ReservedOn::Macos && platform == Platform::Macos)
        })
        .map(|chord| ReservedChordView {
            sequence: chord.sequence.to_string(),
            reason: chord.reason.to_string(),
            platform: (chord.on == ReservedOn::Macos).then(|| "macos".to_string()),
        })
        .collect()
}

/// The compiled default bindings, parsed once.
fn default_bindings() -> Result<Vec<(Context, Sequence, CommandId)>, ConfigError> {
    let mut out = Vec::new();
    for (context, text, command) in DEFAULT_BINDINGS {
        let context = Context::parse(context).ok_or_else(|| {
            ConfigError::Keymap(format!("default context `{context}` is unknown"))
        })?;
        let sequence = parse_sequence(text)
            .map_err(|error| ConfigError::Keymap(format!("default chord `{text}`: {error}")))?;
        out.push((context, sequence, *command));
    }
    Ok(out)
}

/// One parsed user binding: sequence, command and the canonical text.
type UserBinding = (Sequence, CommandId, String);
/// One parsed user group: context and its bindings in file order.
type UserGroup = (Context, Vec<UserBinding>);
/// One resolved group entry (sequence, command, source, group index).
type GroupEntry = (Sequence, CommandId, BindingSource, usize);

/// A parsed user layer: groups in file order.
struct UserLayer {
    groups: Vec<UserGroup>,
    problems: Vec<KeymapProblem>,
}

fn parse_user_layer(text: &str, platform: Platform) -> Result<UserLayer, ConfigError> {
    let options = crate::jsonc_options();
    let value: serde_json::Value =
        jsonc_parser::parse_to_serde_value::<serde_json::Value>(text, &options)
            .map_err(|error| ConfigError::Keymap(format!("keymap.json: {error}")))?;
    let mut problems = Vec::new();
    let groups_value = match value {
        serde_json::Value::Object(ref object) => object.get("groups").cloned(),
        _ => {
            return Err(ConfigError::Keymap(
                "keymap.json must be an object with a `groups` array".to_string(),
            ));
        }
    };
    let mut groups = Vec::new();
    let Some(groups_value) = groups_value else {
        return Ok(UserLayer { groups, problems });
    };
    let serde_json::Value::Array(entries) = groups_value else {
        return Err(ConfigError::Keymap(
            "keymap.json `groups` must be an array".to_string(),
        ));
    };
    for (group_index, entry) in entries.into_iter().enumerate() {
        let serde_json::Value::Object(object) = entry else {
            problems.push(KeymapProblem::new(
                "parse",
                Severity::Error,
                format!("group {group_index} is not an object"),
                None,
            ));
            continue;
        };
        let context_text = object
            .get("context")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("global");
        let Some(context) = Context::parse(context_text) else {
            problems.push(KeymapProblem::new(
                "unknown_context",
                Severity::Error,
                format!(
                    "group {group_index} names context `{context_text}`; known contexts are global, workspace, panel, search, editor, terminal, dialog"
                ),
                None,
            ));
            continue;
        };
        let mut bindings = Vec::new();
        let Some(serde_json::Value::Object(bindings_object)) = object.get("bindings") else {
            problems.push(KeymapProblem::new(
                "parse",
                Severity::Error,
                format!("group {group_index} has no `bindings` object"),
                None,
            ));
            continue;
        };
        for (chord_text, command_value) in bindings_object {
            let Some(command_text) = command_value.as_str() else {
                problems.push(KeymapProblem::new(
                    "parse",
                    Severity::Error,
                    format!("`{chord_text}` is not bound to a command string"),
                    Some(chord_text.as_str()),
                ));
                continue;
            };
            let Some(command) = CommandId::from_id(command_text) else {
                problems.push(KeymapProblem::new(
                    "unknown_command",
                    Severity::Warning,
                    format!("`{chord_text}` binds unknown command `{command_text}`; the binding is ignored"),
                    Some(chord_text.as_str()),
                ));
                continue;
            };
            let sequence = match parse_sequence(chord_text.as_str()) {
                Ok(sequence) => sequence,
                Err(error) => {
                    problems.push(KeymapProblem::new(
                        "invalid_chord",
                        Severity::Error,
                        format!("`{chord_text}` is not a valid chord: {error}"),
                        Some(chord_text.as_str()),
                    ));
                    continue;
                }
            };
            let canonical = sequence.canonical();
            if let Some(reason) = reserved_reason(&canonical, platform) {
                problems.push(KeymapProblem::new(
                    "reserved_chord",
                    Severity::Error,
                    format!("`{canonical}` is reserved: {reason}. Pick another chord."),
                    Some(&canonical),
                ));
                continue;
            }
            if let Some(reason) = wcag_violation(&sequence) {
                problems.push(KeymapProblem::new(
                    "wcag",
                    Severity::Error,
                    format!("`{canonical}`: {reason}"),
                    Some(&canonical),
                ));
                continue;
            }
            bindings.push((sequence, command, canonical));
        }
        groups.push((context, bindings));
    }
    Ok(UserLayer { groups, problems })
}

/// Resolve the compiled defaults plus an optional user `keymap.json` text.
pub fn resolve(user_text: Option<&str>, platform: Platform) -> Result<KeymapSnapshot, ConfigError> {
    let mut bindings: Vec<ResolvedBinding> = Vec::new();
    let mut problems: Vec<KeymapProblem> = Vec::new();
    let mut groups: Vec<(Context, Vec<GroupEntry>)> = Vec::new();

    let mut default_by_context: BTreeMap<
        Context,
        Vec<(Sequence, CommandId, BindingSource, usize)>,
    > = BTreeMap::new();
    let defaults = default_bindings()?;
    for (context, sequence, command) in defaults {
        default_by_context.entry(context).or_default().push((
            sequence,
            command,
            BindingSource::Default,
            0,
        ));
    }
    let default_binding_count: usize = default_by_context.values().map(Vec::len).sum();

    let user_layer = match user_text {
        Some(text) if !text.trim().is_empty() => parse_user_layer(text, platform)?,
        _ => UserLayer {
            groups: Vec::new(),
            problems: Vec::new(),
        },
    };
    problems.extend(user_layer.problems.iter().cloned());

    // Group numbering: defaults are group 0..n (contexts sorted), user groups follow.
    let mut group_index = 0usize;
    for (context, entries) in &default_by_context {
        let mut resolved = Vec::new();
        for (sequence, command, source, _) in entries {
            resolved.push((sequence.clone(), *command, *source, group_index));
        }
        groups.push((*context, resolved));
        group_index += 1;
    }
    let mut user_binding_count = 0usize;
    for (context, entries) in &user_layer.groups {
        let mut resolved = Vec::new();
        for (sequence, command, _canonical) in entries {
            resolved.push((sequence.clone(), *command, BindingSource::User, group_index));
            user_binding_count += 1;
        }
        groups.push((*context, resolved));
        group_index += 1;
    }

    // Flatten in precedence order (context depth, then group index) so "later wins" is rev() order.
    let mut flattened: Vec<(Context, usize, Sequence, CommandId, BindingSource)> = Vec::new();
    for (context, entries) in &groups {
        for (sequence, command, source, group) in entries {
            flattened.push((*context, *group, sequence.clone(), *command, *source));
        }
    }
    flattened.sort_by(|left, right| {
        left.0
            .depth()
            .cmp(&right.0.depth())
            .then(left.1.cmp(&right.1))
            .then(left.2.canonical().cmp(&right.2.canonical()))
    });

    for (context, group, sequence, command, source) in &flattened {
        let display = sequence.display(platform);
        let accelerator = if sequence.is_sequence() {
            None
        } else {
            let canonical = sequence.canonical();
            if reserved_reason(&canonical, platform).is_some() {
                None
            } else {
                Some(sequence.chords[0].accelerator())
            }
        };
        bindings.push(ResolvedBinding {
            command: *command,
            sequence: sequence.canonical(),
            display,
            accelerator,
            context: *context,
            source: *source,
            group: *group,
        });
    }

    // Comparison texts: `Mod` expanded for this platform. A recorded user chord is
    // `Ctrl+Shift+E` while the compiled default is `Mod+Shift+E`; on Windows they are the same
    // keypress, so conflicts/prefixes/shadowing must be judged on the resolved form.
    let resolved_text: Vec<String> = bindings
        .iter()
        .map(|binding| {
            normalized_sequence(&binding.sequence, platform)
                .unwrap_or_else(|| binding.sequence.clone())
        })
        .collect();

    // Conflicts: same context + same resolved sequence claimed by two commands.
    let mut conflicts: Vec<KeymapConflict> = Vec::new();
    let mut seen: BTreeMap<(Context, String), Vec<usize>> = BTreeMap::new();
    for (index, binding) in bindings.iter().enumerate() {
        seen.entry((binding.context, resolved_text[index].clone()))
            .or_default()
            .push(index);
    }
    for ((context, sequence), indices) in &seen {
        if indices.len() < 2 {
            continue;
        }
        let commands: Vec<CommandId> = indices
            .iter()
            .map(|index| bindings[*index].command)
            .collect();
        let distinct: BTreeSet<CommandId> = commands.iter().copied().collect();
        if distinct.len() < 2 {
            // The same command bound twice in one context (a user override restating the default,
            // or an import replaying it) has no ambiguity: it always runs the same command. It is a
            // note, not an error, so a migration cannot be blocked by its own compatibility file.
            problems.push(KeymapProblem::new(
                "duplicate",
                Severity::Warning,
                format!(
                    "{sequence} is bound to {} more than once in the {context} context; the last one wins",
                    commands
                        .iter()
                        .map(|command| command.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                Some(sequence),
            ));
            continue;
        }
        let winner = *commands.last().expect("two bindings");
        conflicts.push(KeymapConflict {
            sequence: sequence.clone(),
            context: *context,
            commands: commands.clone(),
            winner,
            severity: "error".to_string(),
        });
        problems.push(KeymapProblem::new(
            "conflict",
            Severity::Error,
            format!(
                "{sequence} is bound to {} in the {context} context; {} wins",
                commands
                    .iter()
                    .map(|command| command.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
                winner
            ),
            Some(sequence),
        ));
    }

    // Prefix ambiguity: one binding is a strict prefix of a longer binding in the same context.
    for (first_index, first) in bindings.iter().enumerate() {
        for (second_index, second) in bindings.iter().enumerate() {
            if first.context != second.context
                || resolved_text[first_index] == resolved_text[second_index]
            {
                continue;
            }
            if resolved_text[second_index].starts_with(&format!("{} ", resolved_text[first_index]))
            {
                problems.push(KeymapProblem::new(
                    "prefix_ambiguity",
                    Severity::Warning,
                    format!(
                        "{} is a prefix of {} ({}); the pending window explains the delay",
                        resolved_text[first_index], resolved_text[second_index], second.command
                    ),
                    Some(&resolved_text[first_index]),
                ));
            }
        }
    }

    // A user binding that is shadowed by a deeper context that binds the same sequence.
    for (index, binding) in bindings.iter().enumerate() {
        if binding.source != BindingSource::User {
            continue;
        }
        for (deeper_index, deeper) in bindings.iter().enumerate() {
            if resolved_text[deeper_index] == resolved_text[index]
                && deeper.context.depth() > binding.context.depth()
                && deeper.group > binding.group
            {
                problems.push(KeymapProblem::new(
                    "shadowed",
                    Severity::Warning,
                    format!(
                        "{} ({}) is shadowed by the {} context",
                        resolved_text[index], binding.context, deeper.context
                    ),
                    Some(&resolved_text[index]),
                ));
            }
        }
    }

    // Menu accelerators: the highest-precedence single-stroke global binding per command. Later
    // bindings (user over default, and the primary chord over its alternate) win, so a rebind is
    // visible in the native menu (research §5.7) and `F1` never displaces `Mod+Shift+P`.
    let mut menu_accelerators: BTreeMap<String, String> = BTreeMap::new();
    for binding in bindings.iter().rev() {
        if !is_menu_command(binding.command) || binding.context != Context::Global {
            continue;
        }
        if let Some(accelerator) = &binding.accelerator {
            menu_accelerators
                .entry(binding.command.as_str().to_string())
                .or_insert_with(|| accelerator.clone());
        }
    }

    Ok(KeymapSnapshot {
        schema: "codedon-keymap-snapshot/1".to_string(),
        platform: platform.label().to_string(),
        bindings,
        menu_accelerators,
        conflicts,
        problems,
        reserved: reserved_chords(platform),
        sources: vec![
            KeymapSource {
                layer: "defaults".to_string(),
                path: None,
                digest: None,
                present: true,
                bindings: default_binding_count,
            },
            KeymapSource {
                layer: "user".to_string(),
                path: None,
                digest: None,
                present: user_text.is_some(),
                bindings: user_binding_count,
            },
        ],
        user_binding_count,
    })
}

/// A resolved keymap with the user layer's source metadata filled in by the shell.
#[must_use]
pub fn with_user_source(
    mut snapshot: KeymapSnapshot,
    path: Option<String>,
    digest: Option<String>,
    present: bool,
) -> KeymapSnapshot {
    for source in &mut snapshot.sources {
        if source.layer == "user" {
            source.path = path.clone();
            source.digest = digest.clone();
            source.present = present;
        }
    }
    snapshot
}

/// One match in an inspection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InspectionMatch {
    /// The command bound.
    pub command: CommandId,
    /// Its context.
    pub context: Context,
    /// Default or user.
    pub source: BindingSource,
    /// The group index.
    pub group: usize,
    /// Whether this binding would actually run in the current context stack.
    pub active: bool,
}

/// The answer to "which command runs here?".
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeymapInspection {
    /// The canonical sequence inspected.
    pub sequence: String,
    /// Every binding on that sequence, in precedence order.
    pub matches: Vec<InspectionMatch>,
    /// The command that would run, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub winner: Option<CommandId>,
    /// Why nothing runs (or why a lower binding does), when useful.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Normalize a canonical sequence for comparison on `platform` (`Mod` expands to Ctrl/Meta).
fn normalized_sequence(sequence: &str, platform: Platform) -> Option<String> {
    let parsed = parse_sequence(sequence).ok()?;
    Some(
        parsed
            .chords
            .iter()
            .map(|chord| {
                let mut mods = chord.mods.effective(platform);
                // `effective` keeps the portable flag; the comparison text is the concrete one.
                mods.portability = false;
                Chord {
                    mods,
                    key: chord.key,
                }
                .canonical()
            })
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// Inspect one chord sequence against a snapshot and the current context stack.
///
/// The recorded text comes from a real keypress (`Ctrl+Shift+G` on Windows), while a cross-platform
/// keymap stores `Mod+Shift+G`; both are normalized through the snapshot's platform before matching,
/// so the inspector answers the question the user asked.
pub fn inspect(
    snapshot: &KeymapSnapshot,
    sequence_text: &str,
    context_stack: &[Context],
) -> Result<KeymapInspection, ConfigError> {
    let sequence = parse_sequence(sequence_text)
        .map_err(|error| ConfigError::Keymap(format!("`{sequence_text}`: {error}")))?;
    let canonical = sequence.canonical();
    let platform = Platform::parse(&snapshot.platform).unwrap_or_else(Platform::current);
    let target = normalized_sequence(&canonical, platform);
    let mut matches = Vec::new();
    let mut active: Option<(u8, usize, CommandId)> = None;
    for binding in &snapshot.bindings {
        if normalized_sequence(&binding.sequence, platform) != target {
            continue;
        }
        let applies = context_stack.contains(&binding.context)
            || (binding.context == Context::Global && !context_stack.is_empty());
        matches.push(InspectionMatch {
            command: binding.command,
            context: binding.context,
            source: binding.source,
            group: binding.group,
            active: applies,
        });
        if applies {
            let depth = binding.context.depth();
            let better = match active {
                None => true,
                Some((best_depth, best_group, _)) => {
                    depth > best_depth || (depth == best_depth && binding.group >= best_group)
                }
            };
            if better {
                active = Some((depth, binding.group, binding.command));
            }
        }
    }
    if matches.is_empty() {
        return Ok(KeymapInspection {
            sequence: canonical,
            matches,
            winner: None,
            reason: Some("no binding uses this chord".to_string()),
        });
    }
    let winner = active.map(|(_, _, command)| command);
    let reason = winner
        .is_none()
        .then(|| "this chord is bound, but not in the current context".to_string());
    Ok(KeymapInspection {
        sequence: canonical,
        matches,
        winner,
        reason,
    })
}

/// The default keymap artifact (`contract/default-keymap.json`): command → canonical chord(s),
/// context, the two display forms, the accelerator and the menu flag.
#[must_use]
pub fn default_keymap_artifact() -> serde_json::Value {
    let mut rows = Vec::new();
    for (context, sequence, command) in default_bindings().expect("compiled defaults parse") {
        let canonical = sequence.canonical();
        let chord = sequence.chords[0];
        rows.push(serde_json::json!({
            "command": command.as_str(),
            "category": command.category(),
            "sequence": canonical,
            "context": context.as_str(),
            "accelerator": chord.accelerator(),
            "display_windows": sequence.display(Platform::Windows),
            "display_macos": sequence.display(Platform::Macos),
            "menu": is_menu_command(command),
        }));
    }
    rows.sort_by(|left, right| {
        left["command"]
            .as_str()
            .unwrap_or("")
            .cmp(right["command"].as_str().unwrap_or(""))
            .then(
                left["sequence"]
                    .as_str()
                    .unwrap_or("")
                    .cmp(right["sequence"].as_str().unwrap_or("")),
            )
    });
    let reserved: Vec<serde_json::Value> = RESERVED_CHORDS
        .iter()
        .map(|chord| {
            serde_json::json!({
                "sequence": chord.sequence,
                "reason": chord.reason,
                "platform": match chord.on {
                    ReservedOn::Everywhere => serde_json::Value::Null,
                    ReservedOn::Macos => serde_json::Value::String("macos".to_string()),
                },
            })
        })
        .collect();
    serde_json::json!({
        "schema": "codedon-default-keymap/1",
        "bindings": rows,
        "reserved": reserved,
    })
}

/// The command inventory artifact (`contract/commands.json`).
#[must_use]
pub fn command_inventory_artifact() -> serde_json::Value {
    let mut commands: Vec<serde_json::Value> = CommandId::ALL
        .iter()
        .map(|command| {
            let default = DEFAULT_BINDINGS
                .iter()
                .find(|(_, _, candidate)| candidate == command)
                .map(|(_, sequence, _)| {
                    parse_sequence(sequence)
                        .expect("compiled default chords parse")
                        .canonical()
                });
            serde_json::json!({
                "id": command.as_str(),
                "category": command.category(),
                "menu": is_menu_command(*command),
                "default_sequence": default,
            })
        })
        .collect();
    commands.sort_by(|left, right| {
        left["id"]
            .as_str()
            .unwrap_or("")
            .cmp(right["id"].as_str().unwrap_or(""))
    });
    serde_json::json!({
        "schema": "codedon-commands/1",
        "commands": commands,
    })
}

/// Precedence/conflict vectors for the cross-language conformance test.
#[must_use]
pub fn keymap_vectors_artifact() -> serde_json::Value {
    // The vectors are computed from the real resolver, so the TS matcher cannot drift from it.
    let defaults = resolve(None, Platform::Windows).expect("defaults resolve");
    // (sequence, context stack) pairs across every scope the default table uses.
    let cases: &[(&str, &[Context])] = &[
        ("Mod+Shift+P", &[Context::Global]),
        // A real Windows keypress records Ctrl where the cross-platform table says Mod; the
        // inspector must resolve both to the same binding.
        ("Ctrl+Shift+G", &[Context::Global]),
        ("Mod+P", &[Context::Global]),
        ("F1", &[Context::Global]),
        ("Mod+K", &[Context::Global]),
        ("Mod+Alt+W", &[Context::Global]),
        ("Ctrl+Backquote", &[Context::Global]),
        ("Mod+Alt+R", &[Context::Global]),
        ("Mod+Shift+Z", &[Context::Global]),
        ("Mod+S", &[Context::Global]),
        ("Ctrl+PageDown", &[Context::Global]),
        ("Ctrl+PageDown", &[Context::Global, Context::Editor]),
        ("Ctrl+PageUp", &[Context::Global, Context::Editor]),
        ("Ctrl+F4", &[Context::Global, Context::Editor]),
        ("F8", &[Context::Global, Context::Editor]),
        ("Mod+S", &[Context::Global, Context::Editor]),
        ("F5", &[Context::Global]),
        ("F5", &[Context::Global, Context::Search]),
        ("Mod+Shift+F", &[Context::Global, Context::Search]),
        ("Ctrl+J", &[Context::Global]),
        ("Ctrl+J", &[Context::Global, Context::Terminal]),
        ("Ctrl+Backquote", &[Context::Global, Context::Terminal]),
        (
            "Mod+Shift+E",
            &[
                Context::Global,
                Context::Search,
                Context::Editor,
                Context::Terminal,
            ],
        ),
    ];
    let inspect_vectors: Vec<serde_json::Value> = cases
        .iter()
        .map(|(sequence, contexts)| {
            let inspection = inspect(&defaults, sequence, contexts).expect("inspect");
            serde_json::json!({
                "sequence": inspection.sequence,
                "contexts": contexts.iter().map(|context| context.as_str()).collect::<Vec<_>>(),
                "winner": inspection.winner.map(|command| command.as_str()),
            })
        })
        .collect();
    // A synthetic conflicting layer proves the resolver's "later group wins" rule and that an
    // identical chord in a *different* context is not a conflict.
    let conflicting = resolve(
        Some(
            r#"{"groups":[
                {"context":"global","bindings":{
                    "Mod+Shift+P":"quick.open",
                    "Mod+P":"quick.open",
                    "Ctrl+Shift+G":"view.search"
                }},
                {"context":"editor","bindings":{"Mod+Shift+P":"file.save"}}
            ]}"#,
        ),
        Platform::Windows,
    )
    .expect("conflict layer resolves");
    assert_eq!(
        conflicting.conflicts.len(),
        2,
        "the palette collision and the Ctrl/Mod spelling collision; the same-command duplicates are notes, not conflicts"
    );
    assert!(
        conflicting
            .conflicts
            .iter()
            .any(|conflict| conflict.sequence == "Ctrl+Shift+G"),
        "the recorded Ctrl chord must collide with the Mod default it resolves to"
    );
    let conflict_vectors: Vec<serde_json::Value> = conflicting
        .conflicts
        .iter()
        .map(|conflict| {
            serde_json::json!({
                "sequence": conflict.sequence,
                "context": conflict.context.as_str(),
                "commands": conflict.commands.iter().map(|command| command.as_str()).collect::<Vec<_>>(),
                "winner": conflict.winner.as_str(),
            })
        })
        .collect();
    let prefix = resolve(
        Some(r#"{"groups":[{"context":"global","bindings":{"Mod+K Mod+C":"file.save"}}]}"#),
        Platform::Windows,
    )
    .expect("prefix layer resolves");
    let prefix_vectors: Vec<serde_json::Value> = prefix
        .problems
        .iter()
        .filter(|problem| problem.code == "prefix_ambiguity")
        .map(|problem| {
            serde_json::json!({
                "code": problem.code,
                "binding": problem.binding,
            })
        })
        .collect();
    // A reserved-layer vector: a macOS-only chord is refused on macOS and accepted on Windows.
    let reserved_macos = resolve(
        Some(r#"{"groups":[{"context":"global","bindings":{"Mod+Space":"command.palette"}}]}"#),
        Platform::Macos,
    )
    .expect("reserved layer resolves");
    let reserved_windows = resolve(
        Some(r#"{"groups":[{"context":"global","bindings":{"Mod+Space":"command.palette"}}]}"#),
        Platform::Windows,
    )
    .expect("reserved layer resolves");
    let reserved_vectors = serde_json::json!({
        "macos": reserved_macos.problems.iter().any(|problem| problem.code == "reserved_chord"),
        "windows": reserved_windows.problems.iter().any(|problem| problem.code == "reserved_chord"),
    });
    let reserved: Vec<serde_json::Value> = RESERVED_CHORDS
        .iter()
        .map(|chord| {
            serde_json::json!({
                "sequence": chord.sequence,
                "reason": chord.reason,
                "platform": match chord.on {
                    ReservedOn::Everywhere => serde_json::Value::Null,
                    ReservedOn::Macos => serde_json::Value::String("macos".to_string()),
                },
            })
        })
        .collect();
    serde_json::json!({
        "schema": "codedon-keymap-vectors/1",
        "chords": crate::chord::chord_vectors(),
        "inspect": inspect_vectors,
        "conflicts": conflict_vectors,
        "prefix": prefix_vectors,
        "reserved": reserved,
        "reserved_platform": reserved_vectors,
    })
}

/// The comment-preserving starter file written for a user keymap that does not exist yet.
#[must_use]
pub fn keymap_starter() -> String {
    "{\n  // Your key overrides. Groups are evaluated in order; a later group wins at the same\n  // context. Chords use Mod (Ctrl on Windows, Cmd on macOS) or an explicit Ctrl/Alt/Shift/Meta.\n  \"groups\": []\n}\n".to_string()
}

/// A parsed chord for the shell's `keymap_inspect` command (`sequence` text in, chord out).
pub fn parse_chord_text(text: &str) -> Result<Chord, ChordError> {
    parse_chord(text)
}

#[cfg(test)]
mod tests {
    use super::{
        BindingSource, CONTEXTS, Context, RESERVED_CHORDS, ReservedOn, Severity,
        default_keymap_artifact, inspect, keymap_starter, reserved_reason, resolve,
    };
    use crate::chord::Platform;
    use crate::command::CommandId;
    use std::collections::{BTreeMap, BTreeSet};

    #[test]
    fn the_defaults_resolve_without_errors() {
        let snapshot = resolve(None, Platform::Windows).expect("resolve");
        assert!(
            snapshot.problems.is_empty(),
            "the shipped table must resolve silently: {:?}",
            snapshot.problems
        );
        assert!(snapshot.conflicts.is_empty());
        assert_eq!(
            snapshot
                .binding_for(CommandId::CommandPalette)
                .map(|binding| binding.sequence.as_str()),
            Some("Mod+Shift+P")
        );
        // F1 is the second default binding for the palette.
        assert_eq!(snapshot.bindings_for(CommandId::CommandPalette).len(), 2);
    }

    #[test]
    fn every_user_facing_command_has_a_default_binding() {
        let snapshot = resolve(None, Platform::Windows).expect("resolve");
        let unbound: Vec<&str> = CommandId::ALL
            .iter()
            .filter(|command| snapshot.bindings_for(**command).is_empty())
            .map(|command| command.as_str())
            .collect();
        assert!(unbound.is_empty(), "unbound commands: {unbound:?}");
        // The 46-command vocabulary became a bound 47-command table (dock.terminal was added in
        // B8.2); the old product had 87 bindings over its larger action set.
        assert!(snapshot.bindings.len() >= CommandId::ALL.len());
    }

    #[test]
    fn the_default_table_never_claims_one_chord_twice_in_a_context() {
        let defaults = super::default_bindings().expect("defaults");
        let mut seen: BTreeMap<(Context, String), CommandId> = BTreeMap::new();
        for (context, sequence, command) in defaults {
            let key = (context, sequence.canonical());
            if let Some(previous) = seen.insert(key.clone(), command) {
                panic!(
                    "{} / {} is bound to both {} and {}",
                    key.0, key.1, previous, command
                );
            }
        }
    }

    #[test]
    fn no_default_binding_is_reserved() {
        let artifact = default_keymap_artifact();
        for row in artifact["bindings"].as_array().expect("bindings") {
            let sequence = row["sequence"].as_str().expect("sequence");
            for platform in [Platform::Windows, Platform::Macos, Platform::Linux] {
                assert!(
                    reserved_reason(sequence, platform).is_none(),
                    "{sequence} is reserved on {platform:?}"
                );
            }
        }
        // 7 webview chords + the macOS menu/OS set.
        assert_eq!(RESERVED_CHORDS.len(), 16);
        assert!(
            RESERVED_CHORDS
                .iter()
                .any(|chord| chord.on == ReservedOn::Macos),
            "the macOS-only reserved set must be non-empty"
        );
    }

    #[test]
    fn a_macos_only_reserved_chord_is_refused_only_on_macos() {
        let text =
            r#"{"groups":[{"context":"global","bindings":{"Mod+Space":"command.palette"}}]}"#;
        let macos = resolve(Some(text), Platform::Macos).expect("resolve");
        assert!(
            macos
                .problems
                .iter()
                .any(|problem| problem.code == "reserved_chord"),
            "{:?}",
            macos.problems
        );
        assert!(
            macos
                .bindings
                .iter()
                .all(|binding| binding.sequence != "Mod+Space")
        );
        assert!(
            macos
                .reserved
                .iter()
                .any(|chord| chord.sequence == "Mod+Space")
        );
        let windows = resolve(Some(text), Platform::Windows).expect("resolve");
        assert!(
            windows
                .problems
                .iter()
                .all(|problem| problem.code != "reserved_chord")
        );
        assert!(
            windows
                .bindings
                .iter()
                .any(|binding| binding.sequence == "Mod+Space")
        );
        assert!(
            !windows
                .reserved
                .iter()
                .any(|chord| chord.sequence == "Mod+Space")
        );
    }

    #[test]
    fn the_context_scopes_resolve_their_own_chords() {
        let snapshot = resolve(None, Platform::Windows).expect("resolve");
        // Editor-only: Ctrl+PageDown is unbound globally and bound in the editor.
        assert!(
            inspect(&snapshot, "Ctrl+PageDown", &[Context::Global])
                .expect("inspect")
                .winner
                .is_none()
        );
        assert_eq!(
            inspect(
                &snapshot,
                "Ctrl+PageDown",
                &[Context::Global, Context::Editor]
            )
            .expect("inspect")
            .winner,
            Some(CommandId::TabNext)
        );
        // Search-only: F5 refreshes the workspace from the search surface.
        assert!(
            inspect(&snapshot, "F5", &[Context::Global])
                .expect("inspect")
                .winner
                .is_none()
        );
        assert_eq!(
            inspect(&snapshot, "F5", &[Context::Global, Context::Search])
                .expect("inspect")
                .winner,
            Some(CommandId::WorkspaceRefresh)
        );
        // Terminal-only: Ctrl+J collapses the dock from inside the terminal.
        assert_eq!(
            inspect(&snapshot, "Ctrl+J", &[Context::Global, Context::Terminal])
                .expect("inspect")
                .winner,
            Some(CommandId::DockTerminal)
        );
        // The global terminal chord works everywhere.
        assert_eq!(
            inspect(&snapshot, "Ctrl+Backquote", &[Context::Global])
                .expect("inspect")
                .winner,
            Some(CommandId::DockTerminal)
        );
        // Every context is a legal binding scope and the precedence order is total.
        let depths: Vec<u8> = CONTEXTS.iter().map(|context| context.depth()).collect();
        assert!(
            depths.windows(2).all(|pair| pair[0] < pair[1]),
            "{depths:?}"
        );
        for context in CONTEXTS {
            assert_eq!(Context::parse(context.as_str()), Some(*context));
        }
    }

    #[test]
    fn the_menu_accelerators_follow_the_global_bindings_only() {
        let snapshot = resolve(None, Platform::Windows).expect("resolve");
        assert_eq!(
            snapshot
                .menu_accelerators
                .get("view.explorer")
                .map(String::as_str),
            Some("CmdOrCtrl+Shift+E")
        );
        assert_eq!(
            snapshot
                .menu_accelerators
                .get("activity.changes")
                .map(String::as_str),
            Some("CmdOrCtrl+Shift+G")
        );
        // The editor-only Ctrl+PageDown never becomes an OS menu accelerator; the global Ctrl+Tab
        // does.
        assert_eq!(
            snapshot
                .menu_accelerators
                .get("tab.next")
                .map(String::as_str),
            Some("Ctrl+Tab")
        );
    }

    #[test]
    fn every_menu_item_is_bound_and_no_two_items_share_an_accelerator() {
        let snapshot = resolve(None, Platform::Windows).expect("resolve");
        let mut accelerators = BTreeSet::new();
        for entry in crate::menu::MENU_ENTRIES {
            assert!(
                !snapshot.bindings_for(entry.command).is_empty(),
                "menu item {} ({}) has no binding",
                entry.label,
                entry.command
            );
            if let Some(accelerator) = snapshot.menu_accelerators.get(entry.command.as_str()) {
                assert!(
                    accelerators.insert(accelerator.clone()),
                    "menu accelerator {accelerator} is assigned to two menu items"
                );
            }
        }
    }

    #[test]
    fn every_command_category_is_non_empty_and_stable() {
        let categories: BTreeSet<&str> = CommandId::ALL
            .iter()
            .map(|command| command.category())
            .collect();
        for category in &categories {
            assert!(!category.is_empty());
            assert!(category.chars().next().is_some_and(char::is_uppercase));
        }
        assert!(categories.contains("View"));
        assert!(categories.contains("Preferences"));
    }

    #[test]
    fn the_inspector_resolves_mod_and_a_recorded_platform_chord_to_one_binding() {
        let snapshot = resolve(None, Platform::Windows).expect("resolve");
        for text in ["Mod+Shift+G", "Ctrl+Shift+G"] {
            let inspection = inspect(&snapshot, text, &[Context::Global]).expect("inspect");
            assert_eq!(
                inspection.winner,
                Some(CommandId::ActivityChanges),
                "{text}"
            );
            assert_eq!(inspection.matches.len(), 1, "{text}");
        }
        // On macOS the snapshot's platform expands Mod to Meta, so Ctrl is a different chord.
        let macos = resolve(None, Platform::Macos).expect("resolve");
        assert!(
            inspect(&macos, "Ctrl+Shift+G", &[Context::Global])
                .expect("inspect")
                .winner
                .is_none()
        );
        assert_eq!(
            inspect(&macos, "Mod+Shift+G", &[Context::Global])
                .expect("inspect")
                .winner,
            Some(CommandId::ActivityChanges)
        );
    }

    #[test]
    fn a_user_binding_wins_over_the_default_at_the_same_context() {
        let snapshot = resolve(
            Some(
                r#"{"groups":[{"context":"global","bindings":{"Mod+Shift+K":"command.palette"}}]}"#,
            ),
            Platform::Windows,
        )
        .expect("resolve");
        let binding = snapshot
            .binding_for(CommandId::CommandPalette)
            .expect("palette binding");
        assert_eq!(binding.sequence, "Mod+Shift+K");
        assert_eq!(binding.source, BindingSource::User);
        assert_eq!(
            snapshot
                .menu_accelerators
                .get("command.palette")
                .map(String::as_str),
            Some("CmdOrCtrl+Shift+K"),
            "the menu accelerator follows the override"
        );
    }

    #[test]
    fn a_recorded_platform_chord_conflicts_with_the_mod_default_it_resolves_to() {
        let user = r#"{"groups":[{"context":"global","bindings":{"Ctrl+Shift+E":"quick.open"}}]}"#;
        let windows = resolve(Some(user), Platform::Windows).expect("resolve");
        assert_eq!(windows.conflicts.len(), 1, "{:?}", windows.conflicts);
        assert_eq!(windows.conflicts[0].sequence, "Ctrl+Shift+E");
        assert_eq!(windows.conflicts[0].winner, CommandId::QuickOpen);
        // On macOS the recorded chord is Ctrl (not Cmd), so it does not collide with Mod+Shift+E.
        let macos = resolve(Some(user), Platform::Macos).expect("resolve");
        assert!(macos.conflicts.is_empty(), "{:?}", macos.conflicts);
    }

    #[test]
    fn a_same_context_collision_is_reported_and_resolved_deterministically() {
        let snapshot = resolve(
            Some(r#"{"groups":[{"context":"global","bindings":{"Mod+Shift+P":"quick.open"}}]}"#),
            Platform::Windows,
        )
        .expect("resolve");
        assert_eq!(snapshot.conflicts.len(), 1);
        assert_eq!(snapshot.conflicts[0].winner, CommandId::QuickOpen);
        assert_eq!(
            inspect(&snapshot, "Mod+Shift+P", &[Context::Global])
                .expect("inspect")
                .winner,
            Some(CommandId::QuickOpen)
        );
    }

    #[test]
    fn a_reserved_chord_is_an_error_and_does_not_land() {
        let snapshot = resolve(
            Some(r#"{"groups":[{"context":"global","bindings":{"Mod+W":"tab.close"}}]}"#),
            Platform::Windows,
        )
        .expect("resolve");
        assert!(
            snapshot
                .problems
                .iter()
                .any(|problem| problem.code == "reserved_chord"
                    && problem.severity == Severity::Error)
        );
        assert!(
            snapshot
                .bindings
                .iter()
                .all(|binding| binding.sequence != "Mod+W")
        );
    }

    #[test]
    fn unknown_commands_and_bare_characters_are_refused_with_warnings() {
        let snapshot = resolve(
            Some(
                r#"{"groups":[{"context":"global","bindings":{"Mod+Z":"nope.command","X":"file.save","Mod+Y":"file.save"}}]}"#,
            ),
            Platform::Windows,
        )
        .expect("resolve");
        assert!(
            snapshot
                .problems
                .iter()
                .any(|problem| problem.code == "unknown_command")
        );
        assert!(
            snapshot
                .problems
                .iter()
                .any(|problem| problem.code == "wcag")
        );
        assert_eq!(snapshot.user_binding_count, 1);
    }

    #[test]
    fn contexts_are_ordered_and_the_deeper_binding_wins() {
        let snapshot = resolve(
            Some(r#"{"groups":[{"context":"editor","bindings":{"Mod+S":"workspace.refresh"}}]}"#),
            Platform::Windows,
        )
        .expect("resolve");
        let global = inspect(&snapshot, "Mod+S", &[Context::Global]).expect("inspect");
        assert_eq!(global.winner, Some(CommandId::FileSave));
        let editor =
            inspect(&snapshot, "Mod+S", &[Context::Global, Context::Editor]).expect("inspect");
        assert_eq!(editor.winner, Some(CommandId::WorkspaceRefresh));
    }

    #[test]
    fn the_inspector_says_when_a_chord_is_unbound() {
        let snapshot = resolve(None, Platform::Windows).expect("resolve");
        let inspection = inspect(&snapshot, "Mod+Shift+Z", &[Context::Global]).expect("inspect");
        assert!(inspection.winner.is_none());
        assert!(inspection.reason.is_some());
    }

    #[test]
    fn a_sequence_prefix_is_a_note_not_an_error() {
        let snapshot = resolve(
            Some(r#"{"groups":[{"context":"global","bindings":{"Mod+K Mod+C":"file.save"}}]}"#),
            Platform::Windows,
        )
        .expect("resolve");
        assert!(
            snapshot
                .problems
                .iter()
                .any(|problem| problem.code == "prefix_ambiguity"
                    && problem.severity == Severity::Warning)
        );
    }

    #[test]
    fn the_starter_file_parses_and_is_empty() {
        let snapshot = resolve(Some(&keymap_starter()), Platform::Windows).expect("resolve");
        assert_eq!(snapshot.user_binding_count, 0);
        assert!(snapshot.problems.is_empty(), "{:?}", snapshot.problems);
    }

    #[test]
    fn every_default_binding_is_displayable_and_a_menu_command_has_an_accelerator() {
        let snapshot = resolve(None, Platform::Linux).expect("resolve");
        for binding in &snapshot.bindings {
            assert!(!binding.display.is_empty(), "{}", binding.sequence);
        }
        // Commands without a default chord (about, licences) are menu items without an accelerator;
        // that is legitimate. A menu command *with* a default binding must expose it for the menu.
        for entry in crate::menu::MENU_ENTRIES {
            let bound = snapshot.bindings_for(entry.command);
            if bound.is_empty() {
                continue;
            }
            assert!(
                snapshot
                    .menu_accelerators
                    .contains_key(entry.command.as_str()),
                "menu command {} is bound but has no accelerator",
                entry.command
            );
        }
    }
}
