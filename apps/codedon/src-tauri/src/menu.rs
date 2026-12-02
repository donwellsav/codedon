//! The native menu model, and the `UiAction` vocabulary it dispatches.
//!
//! Architecture §9.1/§9.2: menus are built by the shell (Rust), never by a script, and menu items
//! do not call the engine directly — they emit a [`UiAction`] into the webview, which dispatches it
//! through the same reducer as the command palette and keyboard shortcuts. That keeps one intent
//! vocabulary for every input source (the old repo's 114-action reducer, research §10.2).
//!
//! The model is role-based rather than per-window so it does not assume a single window
//! (architecture §3.6): `about`, `preferences`, `quit`, `hide`, `zoom`, `undo`/`redo`,
//! `cut`/`copy`/`paste`/`select all` are the platform's predefined items, which is what makes the
//! macOS app menu feel native and what makes Windows' window menu correct without per-OS code.

use serde::Serialize;
use tauri::menu::{MenuBuilder, MenuItemBuilder, PredefinedMenuItem, SubmenuBuilder};
use tauri::{AppHandle, Manager};

/// Build and install the native menu bar.
///
/// The same model renders on both platforms: macOS gets the app menu (`about`, `hide`,
/// `hide others`, `show all`, `quit`) plus File/Edit/View/Engine; Windows gets File/Edit/View/Engine
/// as a window menu. Predefined items are the platform's own (undo/cut/copy/paste/select-all,
/// minimize, fullscreen), which is why no per-OS branch is needed here.
pub fn install(app: &AppHandle) -> tauri::Result<()> {
    let about = PredefinedMenuItem::about(app, Some("About codedon"), None)?;
    let quit = PredefinedMenuItem::quit(app, Some("Quit codedon"))?;
    let hide = PredefinedMenuItem::hide(app, Some("Hide codedon"))?;
    let hide_others = PredefinedMenuItem::hide_others(app, Some("Hide Others"))?;
    let show_all = PredefinedMenuItem::show_all(app, Some("Show All"))?;
    let undoredo_undo = PredefinedMenuItem::undo(app, Some("Undo"))?;
    let undoredo_redo = PredefinedMenuItem::redo(app, Some("Redo"))?;
    let cut = PredefinedMenuItem::cut(app, Some("Cut"))?;
    let copy = PredefinedMenuItem::copy(app, Some("Copy"))?;
    let paste = PredefinedMenuItem::paste(app, Some("Paste"))?;
    let select_all = PredefinedMenuItem::select_all(app, Some("Select All"))?;
    let minimize = PredefinedMenuItem::minimize(app, Some("Minimize"))?;
    let fullscreen = PredefinedMenuItem::fullscreen(app, Some("Toggle Full Screen"))?;
    let close_window = PredefinedMenuItem::close_window(app, Some("Close Window"))?;

    let open_workspace =
        MenuItemBuilder::with_id(menu_id(&UiAction::OpenWorkspaceDialog), "Open Workspace…")
            .accelerator("CmdOrCtrl+O")
            .build(app)?;
    let command_palette =
        MenuItemBuilder::with_id(menu_id(&UiAction::OpenCommandPalette), "Command Palette…")
            .accelerator("CmdOrCtrl+Shift+P")
            .build(app)?;
    let restart_engine =
        MenuItemBuilder::with_id(menu_id(&UiAction::RestartEngine), "Restart Engine")
            .accelerator("CmdOrCtrl+Shift+R")
            .build(app)?;
    let focus_sidebar = MenuItemBuilder::with_id(menu_id(&UiAction::FocusSidebar), "Focus Sidebar")
        .accelerator("CmdOrCtrl+0")
        .build(app)?;
    let toggle_sidebar =
        MenuItemBuilder::with_id(menu_id(&UiAction::ToggleSidebar), "Toggle Sidebar")
            .accelerator("CmdOrCtrl+B")
            .build(app)?;
    let show_about =
        MenuItemBuilder::with_id(menu_id(&UiAction::ShowAbout), "About codedon").build(app)?;

    let app_menu = SubmenuBuilder::new(app, "codedon")
        .item(&about)
        .separator()
        .item(&hide)
        .item(&hide_others)
        .item(&show_all)
        .separator()
        .item(&quit)
        .build()?;
    let file_menu = SubmenuBuilder::new(app, "File")
        .item(&open_workspace)
        .separator()
        .item(&close_window)
        .item(&quit)
        .build()?;
    let edit_menu = SubmenuBuilder::new(app, "Edit")
        .item(&undoredo_undo)
        .item(&undoredo_redo)
        .separator()
        .item(&cut)
        .item(&copy)
        .item(&paste)
        .item(&select_all)
        .build()?;
    let view_menu = SubmenuBuilder::new(app, "View")
        .item(&command_palette)
        .separator()
        .item(&focus_sidebar)
        .item(&toggle_sidebar)
        .separator()
        .item(&minimize)
        .item(&fullscreen)
        .build()?;
    let engine_menu = SubmenuBuilder::new(app, "Engine")
        .item(&restart_engine)
        .separator()
        .item(&show_about)
        .build()?;

    let menu = MenuBuilder::new(app)
        .items(&[&app_menu, &file_menu, &edit_menu, &view_menu, &engine_menu])
        .build()?;

    app.set_menu(menu.clone())?;
    // Windows applies the app menu to windows created after `set_menu`; the main window exists
    // already (it is declared in the config), so set it explicitly as well.
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.set_menu(menu);
    }

    app.on_menu_event(|app, event| {
        let id = event.id().as_ref();
        if let Some(action) = action_for_menu_id(id) {
            emit_action(app, &action);
        }
    });

    Ok(())
}

/// Deliver a [`UiAction`] to the webview (the only menu delivery path — no menu item calls the
/// engine directly).
pub fn emit_action(app: &AppHandle, action: &UiAction) {
    use tauri::Emitter;
    if let Err(error) = app.emit(UI_ACTION_EVENT, action) {
        tracing::warn!(error = %error, "menu.action_emit_failed");
    }
}

/// One user intent. The only way a menu, palette entry or keyboard shortcut enters the system.
///
/// Step 6 ships the actions the shell can honour today; later steps extend the enum (the reducer's
/// unknown-action rule is "ignore and log", so an old webview against a newer shell is safe).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[ts(export)]
pub enum UiAction {
    /// Show the folder chooser and register the chosen folder as a workspace.
    OpenWorkspaceDialog,
    /// Open the command palette.
    OpenCommandPalette,
    /// Restart the engine (subject to the idle gate; the UI shows the reason if deferred).
    RestartEngine,
    /// Focus the workspace/file sidebar.
    FocusSidebar,
    /// Toggle the sidebar's visibility.
    ToggleSidebar,
    /// Show the About/diagnostics surface.
    ShowAbout,
}

/// The menu item id for a [`UiAction`]; the reverse mapping lives in [`action_for_menu_id`].
#[must_use]
pub const fn menu_id(action: &UiAction) -> &'static str {
    match action {
        UiAction::OpenWorkspaceDialog => "action:open-workspace",
        UiAction::OpenCommandPalette => "action:command-palette",
        UiAction::RestartEngine => "action:restart-engine",
        UiAction::FocusSidebar => "action:focus-sidebar",
        UiAction::ToggleSidebar => "action:toggle-sidebar",
        UiAction::ShowAbout => "action:about",
    }
}

/// Map a menu event id back to the intent it represents.
#[must_use]
pub fn action_for_menu_id(id: &str) -> Option<UiAction> {
    Some(match id {
        "action:open-workspace" => UiAction::OpenWorkspaceDialog,
        "action:command-palette" => UiAction::OpenCommandPalette,
        "action:restart-engine" => UiAction::RestartEngine,
        "action:focus-sidebar" => UiAction::FocusSidebar,
        "action:toggle-sidebar" => UiAction::ToggleSidebar,
        "action:about" => UiAction::ShowAbout,
        _ => return None,
    })
}

/// The event name the shell emits to deliver a [`UiAction`] to the webview.
pub const UI_ACTION_EVENT: &str = "ui:action";

/// The event name the supervisor's status changes are forwarded under.
pub const ENGINE_STATE_EVENT: &str = "engine:state";

/// The menu model as data, so the tests can assert the native menu and the action vocabulary agree
/// without a window.
#[must_use]
pub fn menu_action_ids() -> Vec<&'static str> {
    [
        UiAction::OpenWorkspaceDialog,
        UiAction::OpenCommandPalette,
        UiAction::RestartEngine,
        UiAction::FocusSidebar,
        UiAction::ToggleSidebar,
        UiAction::ShowAbout,
    ]
    .iter()
    .map(menu_id)
    .collect()
}

#[cfg(test)]
mod tests {
    use super::{UiAction, action_for_menu_id, menu_action_ids, menu_id};

    #[test]
    fn every_action_round_trips_through_its_menu_id() {
        for action in [
            UiAction::OpenWorkspaceDialog,
            UiAction::OpenCommandPalette,
            UiAction::RestartEngine,
            UiAction::FocusSidebar,
            UiAction::ToggleSidebar,
            UiAction::ShowAbout,
        ] {
            let id = menu_id(&action);
            assert_eq!(action_for_menu_id(id), Some(action.clone()), "{id}");
        }
    }

    #[test]
    fn unknown_menu_ids_are_ignored_not_guessed() {
        assert!(action_for_menu_id("quit").is_none());
        assert!(action_for_menu_id("action:does-not-exist").is_none());
    }

    #[test]
    fn the_native_menu_ids_are_all_mappable() {
        for id in menu_action_ids() {
            assert!(action_for_menu_id(id).is_some(), "{id}");
        }
    }

    #[test]
    fn the_actions_serialize_as_tagged_json_for_the_webview() {
        let json = serde_json::to_value(UiAction::OpenCommandPalette).expect("json");
        assert_eq!(json["kind"], "openCommandPalette");
    }
}
