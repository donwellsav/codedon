//! The native menu as **data**: a table over [`CommandId`].
//!
//! The shell renders this table (labels + accelerators resolved from the keymap snapshot) and still
//! adds the platform's predefined items (undo/cut/copy/paste/select-all, minimize, quit, …), which
//! are not commands. A menu item that is not a [`CommandId`] cannot exist, which is the single-source
//! rule of research §6.1: a command added to the enum appears here (or explicitly does not) and the
//! palette/keymap drift tests see the same table in `contract/commands.json`.

use crate::command::CommandId;

/// The menu a [`MenuEntry`] belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuKind {
    /// The File menu.
    File,
    /// The View menu (palette, quick open, activities).
    View,
    /// The Go menu (Home, problems, doctor).
    Go,
    /// The Engine menu.
    Engine,
    /// The Help menu (shortcuts, doctor, licences, about).
    Help,
}

impl MenuKind {
    /// The menu title.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::File => "File",
            Self::View => "View",
            Self::Go => "Go",
            Self::Engine => "Engine",
            Self::Help => "Help",
        }
    }

    /// The wire label of the menu (lowercase).
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::View => "view",
            Self::Go => "go",
            Self::Engine => "engine",
            Self::Help => "help",
        }
    }
}

/// One command-bearing menu item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuEntry {
    /// Which menu it is in.
    pub menu: MenuKind,
    /// The item label (`Command Palette…`).
    pub label: &'static str,
    /// The command it dispatches.
    pub command: CommandId,
}

/// Every command-bearing menu item, in menu order.
///
/// Edit-menu items (undo/redo/cut/copy/paste/select-all) and window items are platform predefined
/// items, not commands; they stay in the shell's builder.
pub const MENU_ENTRIES: &[MenuEntry] = &[
    MenuEntry {
        menu: MenuKind::File,
        label: "Open Workspace…",
        command: CommandId::WorkspaceOpen,
    },
    MenuEntry {
        menu: MenuKind::File,
        label: "Save",
        command: CommandId::FileSave,
    },
    MenuEntry {
        menu: MenuKind::File,
        label: "Close Editor",
        command: CommandId::TabClose,
    },
    MenuEntry {
        menu: MenuKind::View,
        label: "Command Palette…",
        command: CommandId::CommandPalette,
    },
    MenuEntry {
        menu: MenuKind::View,
        label: "Quick Open…",
        command: CommandId::QuickOpen,
    },
    MenuEntry {
        menu: MenuKind::View,
        label: "Home",
        command: CommandId::ViewHome,
    },
    MenuEntry {
        menu: MenuKind::View,
        label: "Explorer",
        command: CommandId::ViewExplorer,
    },
    MenuEntry {
        menu: MenuKind::View,
        label: "Search",
        command: CommandId::ViewSearch,
    },
    MenuEntry {
        menu: MenuKind::View,
        label: "Toggle Sidebar",
        command: CommandId::ToggleSidebar,
    },
    MenuEntry {
        menu: MenuKind::View,
        label: "Settings",
        command: CommandId::SettingsOpen,
    },
    // Phase B8.2: the terminal is the fifth bottom-dock panel; a menu entry keeps it reachable
    // without a chord (the chord is bound in `DEFAULT_BINDINGS`).
    MenuEntry {
        menu: MenuKind::View,
        label: "Terminal",
        command: CommandId::DockTerminal,
    },
    MenuEntry {
        menu: MenuKind::Go,
        label: "Check My Setup",
        command: CommandId::ViewDoctor,
    },
    MenuEntry {
        menu: MenuKind::Engine,
        label: "Restart Engine",
        command: CommandId::EngineRestart,
    },
    MenuEntry {
        menu: MenuKind::Help,
        label: "Keyboard Shortcuts",
        command: CommandId::HelpShortcuts,
    },
    MenuEntry {
        menu: MenuKind::Help,
        label: "Check My Setup",
        command: CommandId::ViewDoctor,
    },
    MenuEntry {
        menu: MenuKind::Help,
        label: "Third-Party Licences",
        command: CommandId::AboutLicences,
    },
    MenuEntry {
        menu: MenuKind::Help,
        label: "About codedon",
        command: CommandId::AboutOpen,
    },
];

/// Is this command a menu item?
#[must_use]
pub fn is_menu_command(command: CommandId) -> bool {
    MENU_ENTRIES.iter().any(|entry| entry.command == command)
}

#[cfg(test)]
mod tests {
    use super::{MENU_ENTRIES, MenuKind, is_menu_command};
    use crate::command::CommandId;

    #[test]
    fn every_menu_entry_names_a_known_command_and_is_unique_per_menu() {
        for (index, entry) in MENU_ENTRIES.iter().enumerate() {
            assert!(
                CommandId::from_id(entry.command.as_str()).is_some(),
                "{:?} names an unknown command",
                entry.label
            );
            assert!(is_menu_command(entry.command));
            for later in &MENU_ENTRIES[index + 1..] {
                assert!(
                    !(later.menu == entry.menu && later.label == entry.label),
                    "duplicate item {:?} in {:?}",
                    entry.label,
                    entry.menu
                );
            }
        }
    }

    #[test]
    fn the_parity_menus_are_present() {
        for kind in [
            MenuKind::File,
            MenuKind::View,
            MenuKind::Go,
            MenuKind::Engine,
            MenuKind::Help,
        ] {
            assert!(
                MENU_ENTRIES.iter().any(|entry| entry.menu == kind),
                "{} has no item",
                kind.label()
            );
        }
    }
}
