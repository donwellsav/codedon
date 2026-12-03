//! The one intent vocabulary: [`CommandId`].
//!
//! The palette, the settings actions, the native menu and the webview key dispatcher all speak this
//! enum (research §6.1). The Rust enum is the source of truth; `contract/commands.json` is its
//! generated projection (with the menu membership) and the TypeScript registry is exhaustive over
//! the union (a missing spec is a compile error; a missing *implementation* is a Vitest failure).
//!
//! `UiAction` from scaffold step 6 is replaced by this enum: a menu click and a keypress carry the
//! same command id, and the shell's `command:invoke` event is the only delivery path.

use serde::{Deserialize, Serialize};
use std::fmt;

macro_rules! command_ids {
    ( $( $variant:ident => $id:literal ),+ $(,)? ) => {
        /// Every intent the shell can dispatch.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        pub enum CommandId {
            $(
                #[doc = concat!("`", $id, "`")]
                #[serde(rename = $id)]
                $variant,
            )+
        }

        impl CommandId {
            /// Every command, in declaration order.
            pub const ALL: &'static [Self] = &[ $( Self::$variant ),+ ];

            /// The stable dotted wire name (`command.palette`).
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self {
                    $( Self::$variant => $id ),+
                }
            }

            /// Parse a dotted wire name; `None` when the id is unknown (the keymap loader turns that
            /// into a warning, never a silent binding).
            #[must_use]
            pub fn from_id(value: &str) -> Option<Self> {
                match value {
                    $( $id => Some(Self::$variant), )+
                    _ => None,
                }
            }
        }
    };
}

command_ids!(
    // ── palette and quick open ───────────────────────────────────────────────────────────
    CommandPalette => "command.palette",
    CommandPaletteUnified => "command.palette.unified",
    QuickOpen => "quick.open",
    // ── files and tabs ──────────────────────────────────────────────────────────────────
    FileSave => "file.save",
    TabClose => "tab.close",
    TabNext => "tab.next",
    TabPrevious => "tab.previous",
    // ── workspaces ──────────────────────────────────────────────────────────────────────
    WorkspaceOpen => "workspace.open",
    WorkspaceRefresh => "workspace.refresh",
    WorkspaceTrust => "workspace.trust",
    // ── layout ──────────────────────────────────────────────────────────────────────────
    FocusSidebar => "sidebar.focus",
    ToggleSidebar => "sidebar.toggle",
    ViewExplorer => "view.explorer",
    ViewSearch => "view.search",
    ViewHome => "view.home",
    ViewDoctor => "view.doctor",
    EditorMinimapToggle => "editor.minimap.toggle",
    // ── activities ──────────────────────────────────────────────────────────────────────
    ActivityAgents => "activity.agents",
    ActivityLibrary => "activity.library",
    ActivityReceipts => "activity.receipts",
    ActivityJobs => "activity.jobs",
    ActivityProblems => "activity.problems",
    ActivityWorkflows => "activity.workflows",
    ActivityChanges => "activity.changes",
    ActivityTools => "activity.tools",
    // ── dock ────────────────────────────────────────────────────────────────────────────
    DockDebug => "dock.debug",
    DockTasks => "dock.tasks",
    DockTools => "dock.tools",
    DockOutput => "dock.output",
    DockTerminal => "dock.terminal",
    // ── settings and keymap ─────────────────────────────────────────────────────────────
    SettingsOpen => "settings.open",
    SettingsOpenFile => "settings.openFile",
    SettingsReset => "settings.reset",
    KeymapOpen => "keymap.open",
    KeymapOpenFile => "keymap.openFile",
    KeymapInspect => "keymap.inspect",
    KeymapReset => "keymap.reset",
    KeymapImportOld => "keymap.importOld",
    // ── appearance ──────────────────────────────────────────────────────────────────────
    ThemeToggle => "theme.toggle",
    MotionToggle => "appearance.motion.toggle",
    DensityToggle => "appearance.density.toggle",
    // ── help and about ──────────────────────────────────────────────────────────────────
    HelpShortcuts => "help.shortcuts",
    HelpCopyDiagnostics => "help.copyDiagnostics",
    HelpRevealLogs => "help.revealLogs",
    HelpResetOnboarding => "help.resetOnboarding",
    AboutOpen => "about.open",
    AboutLicences => "about.licences",
    // ── engine and onboarding ───────────────────────────────────────────────────────────
    EngineRestart => "engine.restart",
    OnboardingSkip => "onboarding.skip",
);

impl CommandId {
    /// The command's group in the palette and the keybinding editor (`View`, `File`, …).
    ///
    /// This is the one category vocabulary: `contract/commands.json` carries it, the TypeScript
    /// `COMMANDS[id].category` must equal it (a Vitest drift gate), and the Settings → Keys table is
    /// grouped by it. A command cannot appear in two groups.
    #[must_use]
    pub const fn category(self) -> &'static str {
        match self {
            // ── palette and quick open ───────────────────────────────────────────────────
            Self::CommandPalette | Self::CommandPaletteUnified => "View",
            Self::QuickOpen => "Go",
            // ── files and tabs ──────────────────────────────────────────────────────────
            Self::FileSave | Self::TabClose | Self::WorkspaceOpen => "File",
            Self::TabNext | Self::TabPrevious => "View",
            // ── workspaces ──────────────────────────────────────────────────────────────
            Self::WorkspaceRefresh | Self::WorkspaceTrust => "Workspace",
            // ── layout ──────────────────────────────────────────────────────────────────
            Self::FocusSidebar | Self::ToggleSidebar => "View",
            Self::ViewExplorer | Self::ViewSearch => "View",
            Self::ViewHome => "Go",
            Self::ViewDoctor => "Help",
            Self::EditorMinimapToggle => "View",
            // ── activities ──────────────────────────────────────────────────────────────
            Self::ActivityAgents
            | Self::ActivityLibrary
            | Self::ActivityReceipts
            | Self::ActivityJobs
            | Self::ActivityProblems
            | Self::ActivityWorkflows
            | Self::ActivityChanges
            | Self::ActivityTools => "View",
            // ── dock ────────────────────────────────────────────────────────────────────
            Self::DockDebug
            | Self::DockTasks
            | Self::DockTools
            | Self::DockOutput
            | Self::DockTerminal => "View",
            // ── settings and keymap ─────────────────────────────────────────────────────
            Self::SettingsOpen
            | Self::SettingsOpenFile
            | Self::SettingsReset
            | Self::KeymapOpen
            | Self::KeymapOpenFile
            | Self::KeymapReset
            | Self::KeymapImportOld => "Preferences",
            Self::KeymapInspect => "Developer",
            // ── appearance ──────────────────────────────────────────────────────────────
            Self::ThemeToggle | Self::MotionToggle | Self::DensityToggle => "Preferences",
            // ── help and about ──────────────────────────────────────────────────────────
            Self::HelpShortcuts
            | Self::HelpCopyDiagnostics
            | Self::HelpRevealLogs
            | Self::HelpResetOnboarding
            | Self::AboutOpen
            | Self::AboutLicences
            | Self::OnboardingSkip => "Help",
            // ── engine ──────────────────────────────────────────────────────────────────
            Self::EngineRestart => "Engine",
        }
    }
}

impl fmt::Display for CommandId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::CommandId;
    use std::collections::BTreeSet;

    #[test]
    fn every_command_id_round_trips_through_its_wire_name() {
        for command in CommandId::ALL {
            assert_eq!(
                CommandId::from_id(command.as_str()),
                Some(*command),
                "{command}"
            );
        }
    }

    #[test]
    fn the_vocabulary_is_unique_and_dotted() {
        let ids: BTreeSet<&str> = CommandId::ALL
            .iter()
            .map(|command| command.as_str())
            .collect();
        assert_eq!(ids.len(), CommandId::ALL.len(), "duplicate command id");
        for id in ids {
            assert!(id.contains('.'), "{id} is not a dotted id");
            assert!(
                id.chars()
                    .all(|character| character.is_ascii_alphanumeric() || character == '.'),
                "{id} is not a dotted id"
            );
            assert!(
                id.chars()
                    .next()
                    .is_some_and(|character| character.is_ascii_lowercase()),
                "{id} does not start lowercase"
            );
        }
    }

    #[test]
    fn unknown_ids_are_refused_not_guessed() {
        assert_eq!(CommandId::from_id("command.nope"), None);
        assert_eq!(CommandId::from_id("Command.Palette"), None);
    }
}
