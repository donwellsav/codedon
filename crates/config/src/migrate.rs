//! The one-time, non-destructive migration of the old product's settings/keymap.
//!
//! The old app wrote `desktop.json` and `keymap.json` into `%APPDATA%\codedon` on Windows (the new
//! data directory is `%LOCALAPPDATA%\codedon`); on macOS both are `~/Library/Application
//! Support/codedon`, so **`keymap.json` collides by name** and must be backed up before the new file
//! is written (research §4.8). Nothing is overwritten without a backup, a parse failure migrates
//! nothing from that file, and a second run is a no-op once the new `settings.json` exists.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::command::CommandId;
use crate::error::ConfigError;
use crate::settings::MigrationRecord;

/// The mapped legacy settings and keymap, before anything is written.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LegacyPlan {
    /// The partial new settings document (only the keys the old file actually had).
    pub settings: Value,
    /// A new-format keymap text, when the old keymap mapped at least one binding.
    pub keymap_text: Option<String>,
    /// The old recent workspace paths (shown on Home as "Previous codedon sessions").
    pub legacy_workspaces: Vec<String>,
    /// Human findings (unmapped actions, dropped labels).
    pub warnings: Vec<String>,
    /// The source directory.
    pub source: String,
}

impl LegacyPlan {
    fn empty(source: &Path) -> Self {
        Self {
            settings: Value::Object(serde_json::Map::new()),
            keymap_text: None,
            legacy_workspaces: Vec::new(),
            warnings: Vec::new(),
            source: source.display().to_string(),
        }
    }

    /// Whether there is anything to migrate.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.settings == Value::Object(serde_json::Map::new())
            && self.keymap_text.is_none()
            && self.legacy_workspaces.is_empty()
    }
}

/// The old action names that map onto a [`CommandId`] one-for-one (the old vocabulary's stable
/// subset; anything else is reported, never guessed).
const LEGACY_ACTIONS: &[(&str, CommandId)] = &[
    ("command.palette", CommandId::CommandPalette),
    ("quick.open", CommandId::QuickOpen),
    ("file.save", CommandId::FileSave),
    ("tab.close", CommandId::TabClose),
    ("view.explorer", CommandId::ViewExplorer),
    ("view.search", CommandId::ViewSearch),
    ("settings.open", CommandId::SettingsOpen),
    ("about.open", CommandId::AboutOpen),
    ("engine.restart", CommandId::EngineRestart),
    ("sidebar.toggle", CommandId::ToggleSidebar),
    ("sidebar.focus", CommandId::FocusSidebar),
    ("workspace.open", CommandId::WorkspaceOpen),
    ("workspace.refresh", CommandId::WorkspaceRefresh),
    ("home.open", CommandId::ViewHome),
    ("keymap.open", CommandId::KeymapOpen),
];

/// The legacy directory beside the new data directory.
///
/// `CODEDON_LEGACY_HOME` wins; otherwise Windows maps `…\AppData\Local\codedon` to
/// `…\AppData\Roaming\codedon`; on macOS/Linux the same directory is checked (the collision case).
#[must_use]
pub fn legacy_dir(data_dir: &Path) -> PathBuf {
    if let Some(override_dir) = std::env::var_os("CODEDON_LEGACY_HOME") {
        return PathBuf::from(override_dir);
    }
    let text = data_dir.to_string_lossy();
    if let Some(prefix) = text.strip_suffix("Local\\codedon") {
        return PathBuf::from(format!("{prefix}Roaming\\codedon"));
    }
    if let Some(prefix) = text.strip_suffix("Local/codedon") {
        return PathBuf::from(format!("{prefix}Roaming/codedon"));
    }
    data_dir.to_path_buf()
}

fn insert(plan: &mut LegacyPlan, path: &[&str], value: Value) {
    let mut current = plan.settings.clone();
    if !current.is_object() {
        current = Value::Object(serde_json::Map::new());
    }
    fn walk(current: &mut Value, path: &[&str], value: Value) {
        if path.len() == 1 {
            if let Value::Object(object) = current {
                object.insert(path[0].to_string(), value);
            }
            return;
        }
        let object = current.as_object_mut().expect("object");
        let child = object
            .entry(path[0].to_string())
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
        walk(child, &path[1..], value);
    }
    walk(&mut current, path, value);
    plan.settings = current;
}

fn bool_at(object: &Value, key: &str) -> Option<bool> {
    object.get(key).and_then(Value::as_bool)
}

fn string_at(object: &Value, key: &str) -> Option<String> {
    object.get(key).and_then(Value::as_str).map(str::to_string)
}

/// Map the old settings object onto the new keys.
fn map_settings(plan: &mut LegacyPlan, desktop: &Value) {
    let Some(settings) = desktop.get("settings") else {
        return;
    };
    if let Some(density) = string_at(settings, "density") {
        let mapped = match density.to_ascii_lowercase().as_str() {
            "compact" => Some("compact"),
            "comfortable" | "default" => Some("comfortable"),
            _ => None,
        };
        if let Some(mapped) = mapped {
            insert(
                plan,
                &["appearance", "density"],
                Value::String(mapped.to_string()),
            );
        } else {
            plan.warnings
                .push(format!("unknown density `{density}`; kept the default"));
        }
    }
    if let Some(theme) = string_at(settings, "theme") {
        let mapped = match theme.to_ascii_lowercase().as_str() {
            "dark" | "codedon dark" => Some("dark"),
            "light" => Some("light"),
            "system" | "auto" => Some("system"),
            _ => None,
        };
        match mapped {
            Some(mapped) => insert(
                plan,
                &["appearance", "theme"],
                Value::String(mapped.to_string()),
            ),
            None => plan
                .warnings
                .push(format!("unknown theme `{theme}`; kept the default")),
        }
    }
    if let Some(reduced) = bool_at(settings, "reduced_motion") {
        insert(
            plan,
            &["appearance", "motion"],
            Value::String(if reduced { "reduce" } else { "system" }.to_string()),
        );
    }
    if let Some(restore) = bool_at(settings, "restore_session") {
        insert(plan, &["workspace", "restoreSession"], Value::Bool(restore));
    }
    if let Some(confirm) = bool_at(settings, "confirm_destructive") {
        insert(
            plan,
            &["workspace", "confirmDestructive"],
            Value::Bool(confirm),
        );
    }
    if let Some(tab_width) = settings.get("tab_width").and_then(Value::as_u64) {
        if matches!(tab_width, 2 | 4 | 8) {
            insert(
                plan,
                &["editor", "tabSize"],
                Value::Number(tab_width.into()),
            );
        } else {
            plan.warnings.push(format!(
                "tab_width {tab_width} is not 2/4/8; kept the default"
            ));
        }
    }
    if let Some(insert_spaces) = bool_at(settings, "insert_spaces") {
        insert(
            plan,
            &["editor", "insertSpaces"],
            Value::Bool(insert_spaces),
        );
    }
    if let Some(word_wrap) = bool_at(settings, "word_wrap") {
        insert(plan, &["editor", "wordWrap"], Value::Bool(word_wrap));
    }
}

fn map_onboarding(plan: &mut LegacyPlan, desktop: &Value) {
    let Some(onboarding) = desktop.get("onboarding") else {
        return;
    };
    if let Some(completed) = onboarding.get("completed").and_then(Value::as_array) {
        let ids: Vec<Value> = completed
            .iter()
            .filter_map(|value| value.as_str().map(|text| Value::String(text.to_string())))
            .collect();
        insert(plan, &["onboarding", "completed"], Value::Array(ids));
    }
    if let Some(skipped) = bool_at(onboarding, "skipped") {
        insert(plan, &["onboarding", "skipped"], Value::Bool(skipped));
    }
}

fn map_recent(plan: &mut LegacyPlan, desktop: &Value) {
    if let Some(recent) = desktop.get("recent").and_then(Value::as_array) {
        for path in recent.iter().filter_map(Value::as_str).take(5) {
            plan.legacy_workspaces.push(path.to_string());
        }
    }
    if desktop.get("recent_commands").is_some() {
        plan.warnings.push(
            "recent_commands stored labels, not command ids; they are not imported (labels are not resolvable)"
                .to_string(),
        );
    }
}

/// Convert the old flat `ctrl-shift-p` syntax into the canonical chord grammar.
fn legacy_chord(text: &str) -> Option<String> {
    let mut modifiers: Vec<&'static str> = Vec::new();
    let parts: Vec<&str> = text
        .split(['-', '+'])
        .filter(|part| !part.is_empty())
        .collect();
    if parts.is_empty() {
        return None;
    }
    let (key, modifier_parts) = parts.split_last()?;
    for modifier in modifier_parts {
        let canonical = match modifier.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => "Ctrl",
            "alt" | "option" => "Alt",
            "shift" => "Shift",
            "meta" | "cmd" | "command" | "super" | "win" => "Meta",
            _ => return None,
        };
        modifiers.push(canonical);
    }
    let key = match key.to_ascii_lowercase().as_str() {
        "esc" => "Escape".to_string(),
        "return" => "Enter".to_string(),
        "space" => "Space".to_string(),
        "tab" => "Tab".to_string(),
        "backspace" => "Backspace".to_string(),
        "delete" => "Delete".to_string(),
        "insert" => "Insert".to_string(),
        "home" => "Home".to_string(),
        "end" => "End".to_string(),
        "pageup" => "PageUp".to_string(),
        "pagedown" => "PageDown".to_string(),
        "up" | "arrowup" => "ArrowUp".to_string(),
        "down" | "arrowdown" => "ArrowDown".to_string(),
        "left" | "arrowleft" => "ArrowLeft".to_string(),
        "right" | "arrowright" => "ArrowRight".to_string(),
        other => {
            if let Some(digits) = other.strip_prefix('f')
                && let Ok(number) = digits.parse::<u8>()
                && (1..=24).contains(&number)
            {
                return Some({
                    let mut out = String::new();
                    for modifier in modifiers {
                        out.push_str(modifier);
                        out.push('+');
                    }
                    out.push_str(&format!("F{number}"));
                    out
                });
            }
            let mut characters = other.chars();
            match (characters.next(), characters.next()) {
                (Some(character), None) if character.is_ascii_alphanumeric() => {
                    character.to_ascii_uppercase().to_string()
                }
                _ => return None,
            }
        }
    };
    let mut out = String::new();
    for modifier in modifiers {
        out.push_str(modifier);
        out.push('+');
    }
    out.push_str(&key);
    Some(out)
}

fn map_keymap(plan: &mut LegacyPlan, legacy_dir: &Path) {
    let path = legacy_dir.join("keymap.json");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return;
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        plan.warnings.push(format!(
            "{} is not valid JSON; nothing was migrated from it",
            path.display()
        ));
        return;
    };
    let Some(bindings) = value.get("bindings").and_then(Value::as_object) else {
        return;
    };
    let mut mapped: Vec<(String, String)> = Vec::new();
    for (action, chord_value) in bindings {
        let Some(chord_text) = chord_value.as_str() else {
            continue;
        };
        let Some(command) = LEGACY_ACTIONS
            .iter()
            .find(|(name, _)| *name == action)
            .map(|(_, command)| *command)
        else {
            plan.warnings.push(format!(
                "unknown old action `{action}`; the binding is not imported"
            ));
            continue;
        };
        let Some(canonical) = legacy_chord(chord_text) else {
            plan.warnings.push(format!(
                "old chord `{chord_text}` for `{action}` is not representable; the binding is not imported"
            ));
            continue;
        };
        mapped.push((canonical, command.as_str().to_string()));
    }
    if mapped.is_empty() {
        return;
    }
    mapped.sort();
    let mut object = serde_json::Map::new();
    for (chord, command) in mapped {
        object.insert(chord, Value::String(command));
    }
    let document = serde_json::json!({
        "groups": [
            { "context": "global", "bindings": Value::Object(object) }
        ]
    });
    plan.keymap_text = Some(format!(
        "// Imported from the previous codedon keymap by codedon B6.\n{}\n",
        serde_json::to_string_pretty(&document).expect("json")
    ));
}

/// Read the legacy directory into a plan (nothing is written).
#[must_use]
pub fn read_legacy(directory: &Path) -> LegacyPlan {
    let mut plan = LegacyPlan::empty(directory);
    let desktop_path = directory.join("desktop.json");
    if let Ok(text) = std::fs::read_to_string(&desktop_path) {
        match serde_json::from_str::<Value>(&text) {
            Ok(desktop) => {
                map_settings(&mut plan, &desktop);
                map_onboarding(&mut plan, &desktop);
                map_recent(&mut plan, &desktop);
            }
            Err(error) => plan.warnings.push(format!(
                "{} is not valid JSON ({error}); nothing was migrated from it",
                desktop_path.display()
            )),
        }
    }
    map_keymap(&mut plan, directory);
    plan
}

/// What a migration did.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct MigrationOutcome {
    /// Whether anything ran (a second run is a no-op).
    pub migrated: bool,
    /// Why it was skipped, when it was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped: Option<String>,
    /// The files backed up (paths as strings).
    pub backups: Vec<String>,
    /// The warnings the plan carried.
    pub warnings: Vec<String>,
    /// The record written into settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub record: Option<MigrationRecord>,
}

/// Run the migration: back up, write the new files atomically, record it once.
///
/// # Errors
/// Only IO/serialisation failures; a parse failure is a warning, not an error.
pub fn run_migration(directory: &Path, data_dir: &Path) -> Result<MigrationOutcome, ConfigError> {
    let settings_path = data_dir.join(crate::SETTINGS_FILE);
    if settings_path.exists() {
        return Ok(MigrationOutcome {
            migrated: false,
            skipped: Some("settings.json already exists; the migration is one-time".to_string()),
            backups: Vec::new(),
            warnings: Vec::new(),
            record: None,
        });
    }
    let plan = read_legacy(directory);
    if plan.is_empty() && plan.warnings.is_empty() {
        return Ok(MigrationOutcome {
            migrated: false,
            skipped: Some("no previous codedon data was found".to_string()),
            backups: Vec::new(),
            warnings: Vec::new(),
            record: None,
        });
    }
    let backup_dir = data_dir.join("migration").join("pre-b6");
    let mut backups = Vec::new();
    for name in ["desktop.json", "keymap.json"] {
        if let Some(path) = crate::write::backup_file(&directory.join(name), &backup_dir)? {
            backups.push(path.display().to_string());
        }
    }

    // Build the new settings document: defaults + the mapped overlay + the migration record.
    let mut document = serde_json::to_value(crate::settings::Settings::default())
        .map_err(|error| ConfigError::Migration(error.to_string()))?;
    deep_merge(&mut document, &plan.settings);
    let record = MigrationRecord {
        from: "legacy-data-dir".to_string(),
        at: crate::now_rfc3339(),
        source: plan.source.clone(),
        warnings: plan.warnings.clone(),
        legacy_workspaces: plan.legacy_workspaces.clone(),
    };
    if let Value::Object(object) = &mut document {
        object.insert(
            "migration".to_string(),
            serde_json::to_value(&record)
                .map_err(|error| ConfigError::Migration(error.to_string()))?,
        );
    }
    crate::write::write_settings_document(&settings_path, &document)?;
    if let Some(keymap_text) = &plan.keymap_text {
        let keymap_path = data_dir.join(crate::KEYMAP_FILE);
        // On macOS the legacy directory IS the new directory, so the old flat `keymap.json` must be
        // replaced (after its backup above). Elsewhere a same-named file is the new format already.
        let collision =
            std::fs::canonicalize(directory).ok() == std::fs::canonicalize(data_dir).ok();
        if !keymap_path.exists() || collision {
            let expected = crate::write::digest_of_file(&keymap_path)?;
            crate::write::write_keymap(&keymap_path, keymap_text, expected.as_deref())?;
        }
    }
    Ok(MigrationOutcome {
        migrated: true,
        skipped: None,
        backups,
        warnings: plan.warnings,
        record: Some(record),
    })
}

fn deep_merge(target: &mut Value, overlay: &Value) {
    match (target, overlay) {
        (Value::Object(target), Value::Object(overlay)) => {
            for (key, value) in overlay {
                match target.get_mut(key) {
                    Some(existing) if existing.is_object() && value.is_object() => {
                        deep_merge(existing, value);
                    }
                    _ => {
                        target.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        (target, overlay) => {
            *target = overlay.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{legacy_chord, legacy_dir, read_legacy, run_migration};
    use crate::command::CommandId;
    use std::path::Path;

    const DESKTOP: &str = r#"{
        "settings": {
            "density": "compact",
            "theme": "codedon dark",
            "restore_session": false,
            "confirm_destructive": true,
            "tab_width": 4,
            "insert_spaces": true,
            "word_wrap": true,
            "reduced_motion": true
        },
        "onboarding": {"completed": ["open-workspace", "trust-workspace"], "skipped": false},
        "recent": ["C:/work/one", "C:/work/two"],
        "recent_commands": ["Open Workspace…", "Command Palette"]
    }"#;

    const KEYMAP: &str = r#"{"bindings": {
        "command.palette": "ctrl-shift-p",
        "quick.open": "ctrl-p",
        "file.save": "ctrl-s",
        "view.explorer": "ctrl-shift-e",
        "removed.action": "ctrl-shift-z",
        "tab.close": "ctrl-w"
    }}"#;

    fn seed(dir: &Path) {
        std::fs::write(dir.join("desktop.json"), DESKTOP).expect("desktop");
        std::fs::write(dir.join("keymap.json"), KEYMAP).expect("keymap");
    }

    #[test]
    fn the_plan_maps_every_old_setting_and_reports_the_unmapped() {
        let dir = tempfile::tempdir().expect("tempdir");
        seed(dir.path());
        let plan = read_legacy(dir.path());
        assert_eq!(
            plan.settings.pointer("/appearance/density"),
            Some(&serde_json::json!("compact"))
        );
        assert_eq!(
            plan.settings.pointer("/appearance/theme"),
            Some(&serde_json::json!("dark"))
        );
        assert_eq!(
            plan.settings.pointer("/workspace/restoreSession"),
            Some(&serde_json::json!(false))
        );
        assert_eq!(
            plan.settings.pointer("/editor/tabSize"),
            Some(&serde_json::json!(4))
        );
        assert_eq!(
            plan.settings.pointer("/onboarding/completed"),
            Some(&serde_json::json!(["open-workspace", "trust-workspace"]))
        );
        assert_eq!(plan.legacy_workspaces, vec!["C:/work/one", "C:/work/two"]);
        assert!(
            plan.warnings
                .iter()
                .any(|warning| warning.contains("recent_commands"))
        );
        assert!(
            plan.warnings
                .iter()
                .any(|warning| warning.contains("removed.action"))
        );
        let keymap = plan.keymap_text.expect("keymap text");
        assert!(keymap.contains("Ctrl+Shift+P"), "{keymap}");
        assert!(
            keymap.contains(CommandId::CommandPalette.as_str()),
            "{keymap}"
        );
        assert!(!keymap.contains("removed.action"));
    }

    #[test]
    fn the_migration_backs_up_then_writes_once() {
        let legacy = tempfile::tempdir().expect("legacy");
        let data = tempfile::tempdir().expect("data");
        seed(legacy.path());
        let outcome = run_migration(legacy.path(), data.path()).expect("migrate");
        assert!(outcome.migrated);
        assert_eq!(outcome.backups.len(), 2);
        for backup in &outcome.backups {
            assert!(Path::new(backup).is_file(), "{backup}");
        }
        let settings_path = data.path().join("settings.json");
        assert!(settings_path.is_file());
        let parsed =
            crate::settings::parse_settings_file(&std::fs::read(&settings_path).expect("read"));
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        let value = parsed.value.expect("value");
        assert_eq!(
            value.pointer("/appearance/density"),
            Some(&serde_json::json!("compact"))
        );
        let record = value.pointer("/migration").expect("record");
        assert_eq!(record["from"], "legacy-data-dir");
        assert_eq!(
            record["legacyWorkspaces"],
            serde_json::json!(["C:/work/one", "C:/work/two"])
        );
        assert!(data.path().join("keymap.json").is_file());

        // A second run is a no-op.
        let second = run_migration(legacy.path(), data.path()).expect("second");
        assert!(!second.migrated);
        assert!(second.skipped.is_some());
    }

    #[test]
    fn a_macos_name_collision_backs_up_the_old_keymap_before_writing() {
        // The legacy directory IS the data directory here (the macOS case).
        let dir = tempfile::tempdir().expect("tempdir");
        seed(dir.path());
        let outcome = run_migration(dir.path(), dir.path()).expect("migrate");
        assert!(outcome.migrated);
        let backup = outcome
            .backups
            .iter()
            .map(Path::new)
            .find(|path| path.file_name().and_then(|name| name.to_str()) == Some("keymap.json"))
            .expect("the old keymap was backed up");
        assert!(backup.is_file(), "the old keymap was backed up");
        assert_eq!(
            std::fs::read_to_string(backup).expect("backup text"),
            KEYMAP
        );
        // The new keymap is the imported one.
        let new_keymap = std::fs::read_to_string(dir.path().join("keymap.json")).expect("keymap");
        assert!(new_keymap.contains("Imported from the previous codedon keymap"));
    }

    #[test]
    fn a_broken_old_file_migrates_nothing_from_it() {
        let legacy = tempfile::tempdir().expect("legacy");
        let data = tempfile::tempdir().expect("data");
        std::fs::write(legacy.path().join("desktop.json"), "{ not json").expect("desktop");
        let outcome = run_migration(legacy.path(), data.path()).expect("migrate");
        assert!(outcome.migrated || outcome.skipped.is_some());
        assert!(
            outcome
                .warnings
                .iter()
                .any(|warning| warning.contains("not valid JSON"))
        );
    }

    #[test]
    fn legacy_chords_map_to_the_canonical_grammar() {
        assert_eq!(
            legacy_chord("ctrl-shift-p").as_deref(),
            Some("Ctrl+Shift+P")
        );
        assert_eq!(
            legacy_chord("meta-alt-left").as_deref(),
            Some("Meta+Alt+ArrowLeft")
        );
        assert_eq!(legacy_chord("f5").as_deref(), Some("F5"));
        assert_eq!(legacy_chord("ctrl-hyper-p"), None);
        assert_eq!(legacy_chord("ctrl-"), None);
    }

    #[test]
    fn the_windows_legacy_directory_is_roaming() {
        let data = Path::new("C:/Users/dev/AppData/Local/codedon");
        assert_eq!(
            legacy_dir(data),
            Path::new("C:/Users/dev/AppData/Roaming/codedon")
        );
    }
}
