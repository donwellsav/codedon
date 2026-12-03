//! The native menu: a table over [`codedon_config::CommandId`], rebuilt from the resolved keymap
//! (phase B6, research §5.7).
//!
//! Every item dispatches a command id into the webview (`command:invoke`); the webview's dispatcher
//! runs it through the same reducer as a keypress. Shortcuts are **renderer-first** and the native
//! menu keeps accelerators so the chord is discoverable and clickable; the web dispatcher's dedupe
//! window (command id + a 50 ms monotonic window) makes one keypress run a command exactly once.
//!
//! The menu labels/accelerators come from `keymap.menu_accelerators`, which is resolved from the
//! same snapshot the webview receives, so a rebind is visible in both places by construction — the
//! D1 defect of the shipped path (three disagreeing chord sources) cannot recur.

use std::sync::OnceLock;
use std::time::Instant;

use serde::Serialize;
use tauri::menu::{MenuBuilder, MenuItemBuilder, PredefinedMenuItem, SubmenuBuilder};
use tauri::{AppHandle, Manager};

use codedon_config::keymap::KeymapSnapshot;
use codedon_config::menu::{MENU_ENTRIES, MenuKind};

/// The webview event a menu item, palette row or keypress ultimately shares.
pub const COMMAND_EVENT: &str = "command:invoke";

/// The event name the supervisor's status changes are forwarded under.
pub const ENGINE_STATE_EVENT: &str = "engine:state";

/// One command invocation delivered to the webview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandEvent {
    /// The command id (`command.palette`).
    pub command: String,
    /// Monotonic milliseconds since the shell started (the dedupe key's clock).
    pub at_ms: u64,
}

static START: OnceLock<Instant> = OnceLock::new();

fn start() -> Instant {
    *START.get_or_init(Instant::now)
}

/// Monotonic milliseconds since the shell started.
#[must_use]
pub fn monotonic_ms() -> u64 {
    u64::try_from(start().elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Resolve the keymap snapshot the menu needs, falling back to the compiled defaults.
#[must_use]
pub fn startup_snapshot(app: &AppHandle) -> KeymapSnapshot {
    let data_dir = app
        .state::<crate::commands::AppState>()
        .data_dir()
        .to_path_buf();
    crate::commands::keymap::snapshot_for_data_dir(&data_dir).unwrap_or_else(|error| {
        tracing::warn!(code = %error.code(), "menu.keymap_snapshot_failed");
        codedon_config::keymap::resolve(None, codedon_config::Platform::current()).unwrap_or_else(
            |_| KeymapSnapshot {
                schema: "codedon-keymap-snapshot/1".to_string(),
                platform: codedon_config::Platform::current().label().to_string(),
                bindings: Vec::new(),
                menu_accelerators: Default::default(),
                conflicts: Vec::new(),
                problems: Vec::new(),
                reserved: Vec::new(),
                sources: Vec::new(),
                user_binding_count: 0,
            },
        )
    })
}

fn submenu(
    app: &AppHandle,
    kind: MenuKind,
    keymap: &KeymapSnapshot,
) -> tauri::Result<tauri::menu::Submenu<tauri::Wry>> {
    let mut builder = SubmenuBuilder::new(app, kind.label());
    let mut first = true;
    for entry in MENU_ENTRIES.iter().filter(|entry| entry.menu == kind) {
        if !first && kind == MenuKind::View {
            // Two visual groups: search/navigation, then layout/preferences.
            if entry.command == codedon_config::CommandId::ViewHome {
                builder = builder.separator();
            }
        }
        first = false;
        let id = format!("command:{}", entry.command.as_str());
        let mut item = MenuItemBuilder::with_id(id, entry.label);
        if let Some(accelerator) = keymap.menu_accelerators.get(entry.command.as_str()) {
            item = item.accelerator(accelerator);
        }
        builder = builder.item(&item.build(app)?);
    }
    if kind == MenuKind::File {
        builder = builder.separator().item(&PredefinedMenuItem::close_window(
            app,
            Some("Close Window"),
        )?);
        let quit = PredefinedMenuItem::quit(app, Some("Quit codedon"))?;
        builder = builder.item(&quit);
    }
    builder.build()
}

/// Build and install the native menu for one keymap snapshot.
///
/// Calling this again (after a rebind) rebuilds the accelerators; the menu-event handler is
/// registered once by [`install_event_handler`], never here.
pub fn install(app: &AppHandle, keymap: &KeymapSnapshot) -> tauri::Result<()> {
    let about = MenuItemBuilder::with_id(
        format!("command:{}", codedon_config::CommandId::AboutOpen.as_str()),
        "About codedon",
    )
    .build(app)?;
    let hide = PredefinedMenuItem::hide(app, Some("Hide codedon"))?;
    let hide_others = PredefinedMenuItem::hide_others(app, Some("Hide Others"))?;
    let show_all = PredefinedMenuItem::show_all(app, Some("Show All"))?;
    let quit = PredefinedMenuItem::quit(app, Some("Quit codedon"))?;
    let undo = PredefinedMenuItem::undo(app, Some("Undo"))?;
    let redo = PredefinedMenuItem::redo(app, Some("Redo"))?;
    let cut = PredefinedMenuItem::cut(app, Some("Cut"))?;
    let copy = PredefinedMenuItem::copy(app, Some("Copy"))?;
    let paste = PredefinedMenuItem::paste(app, Some("Paste"))?;
    let select_all = PredefinedMenuItem::select_all(app, Some("Select All"))?;
    let minimize = PredefinedMenuItem::minimize(app, Some("Minimize"))?;
    let fullscreen = PredefinedMenuItem::fullscreen(app, Some("Toggle Full Screen"))?;

    let app_menu = SubmenuBuilder::new(app, "codedon")
        .item(&about)
        .separator()
        .item(&hide)
        .item(&hide_others)
        .item(&show_all)
        .separator()
        .item(&quit)
        .build()?;
    let file_menu = submenu(app, MenuKind::File, keymap)?;
    let edit_menu = SubmenuBuilder::new(app, "Edit")
        .item(&undo)
        .item(&redo)
        .separator()
        .item(&cut)
        .item(&copy)
        .item(&paste)
        .item(&select_all)
        .build()?;
    let view_menu = submenu(app, MenuKind::View, keymap)?;
    let go_menu = submenu(app, MenuKind::Go, keymap)?;
    let engine_menu = submenu(app, MenuKind::Engine, keymap)?;
    let help_menu = submenu(app, MenuKind::Help, keymap)?;
    let window_menu = SubmenuBuilder::new(app, "Window")
        .item(&minimize)
        .item(&fullscreen)
        .build()?;

    let menu = MenuBuilder::new(app)
        .items(&[
            &app_menu,
            &file_menu,
            &edit_menu,
            &view_menu,
            &go_menu,
            &engine_menu,
            &window_menu,
            &help_menu,
        ])
        .build()?;

    app.set_menu(menu.clone())?;
    // Windows applies the app menu to windows created after `set_menu`; the main window exists
    // already (it is declared in the config), so set it explicitly as well.
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.set_menu(menu);
    }
    Ok(())
}

/// Deliver one command invocation to the webview (the only menu delivery path).
pub fn emit_command(app: &AppHandle, command: &str) {
    use tauri::Emitter;
    let event = CommandEvent {
        command: command.to_string(),
        at_ms: monotonic_ms(),
    };
    if let Err(error) = app.emit(COMMAND_EVENT, event) {
        tracing::warn!(error = %error, "menu.command_emit_failed");
    }
}

/// Register the menu-event handler **once** (during app setup).
pub fn install_event_handler(app: &AppHandle) {
    let handle = app.clone();
    app.on_menu_event(move |_app, event| {
        let id = event.id().as_ref();
        if let Some(command) = id.strip_prefix("command:") {
            emit_command(&handle, command);
        }
    });
}

/// The menu model as data, so the tests assert the native menu and the command vocabulary agree
/// without a window.
#[must_use]
pub fn menu_command_ids() -> Vec<&'static str> {
    MENU_ENTRIES
        .iter()
        .map(|entry| entry.command.as_str())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{CommandEvent, menu_command_ids, monotonic_ms};
    use codedon_config::CommandId;
    use std::collections::BTreeSet;

    #[test]
    fn every_menu_id_is_a_command_id() {
        for id in menu_command_ids() {
            assert!(
                CommandId::from_id(id).is_some(),
                "menu entry `{id}` is not a CommandId"
            );
        }
    }

    #[test]
    fn the_menu_is_the_config_table_and_nothing_else() {
        // The menu table is unique per command (no two items dispatch the same command), so no two
        // native accelerators can collide.
        let ids: Vec<&str> = menu_command_ids();
        let unique: BTreeSet<&str> = ids.iter().copied().collect();
        assert_eq!(
            unique.len(),
            ids.len(),
            "a command appears in two menu items"
        );
        assert!(unique.contains("command.palette"));
        assert!(unique.contains("quick.open"));
        assert!(unique.contains("settings.open"));
        assert!(unique.contains("view.doctor"));
        assert!(unique.contains("engine.restart"));
        assert!(unique.contains("activity.changes"));
        assert!(unique.contains("dock.terminal"));
    }

    #[test]
    fn the_command_event_serializes_with_the_dedupe_clock() {
        let event = CommandEvent {
            command: "command.palette".to_string(),
            at_ms: 42,
        };
        let json = serde_json::to_value(&event).expect("json");
        assert_eq!(json["command"], "command.palette");
        assert_eq!(json["atMs"], 42);
        assert!(monotonic_ms() < u64::MAX);
    }
}
