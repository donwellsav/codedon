//! Settings: the typed model, the exported JSON Schema, the JSONC file parse/validate policy, the
//! four-layer resolution with per-leaf provenance, and the snapshot the webview consumes.
//!
//! Files are the truth (research §4.1): the shell writes them, the engine may read them later. A
//! malformed file is **never rewritten and never silently dropped** (§4.3): the parse errors are
//! reported in the snapshot and the defaults (or the last valid value) stay in effect. Unknown keys
//! are warnings, duplicate keys are warnings with both positions, a UTF-8 BOM is stripped and
//! recorded, a UTF-16 BOM is refused, and out-of-range values are rejected, never clamped.

use std::collections::{BTreeMap, BTreeSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::catalog::{self, Scope};
use crate::command::CommandId;
use crate::error::{ConfigError, Issue};

/// A theme choice (`system` follows the OS through `prefers-color-scheme`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    /// Follow the operating system.
    System,
    /// The dark token set.
    Dark,
    /// The light token set.
    Light,
}

/// Row/spacing density.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Density {
    /// Default spacing.
    Comfortable,
    /// 0.6x padding, never below 1 px.
    Compact,
}

/// Motion preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Motion {
    /// Follow `prefers-reduced-motion`.
    System,
    /// Disable CSS transitions and modal animations.
    Reduce,
    /// Always animate (unless the OS asks otherwise at the CSS level).
    Full,
}

/// Appearance settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Appearance {
    /// Theme.
    #[serde(default = "default_theme")]
    pub theme: Theme,
    /// Density.
    #[serde(default = "default_density")]
    pub density: Density,
    /// Motion.
    #[serde(default = "default_motion")]
    pub motion: Motion,
}

fn default_theme() -> Theme {
    Theme::Dark
}

fn default_density() -> Density {
    Density::Comfortable
}

fn default_motion() -> Motion {
    Motion::System
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: default_theme(),
            density: default_density(),
            motion: default_motion(),
        }
    }
}

/// Editor settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EditorSettings {
    /// Tab width in spaces (2, 4 or 8).
    #[serde(default = "default_tab_size")]
    pub tab_size: u16,
    /// Insert spaces instead of a tab character.
    #[serde(default = "default_true")]
    pub insert_spaces: bool,
    /// Soft-wrap long lines.
    #[serde(default)]
    pub word_wrap: bool,
    /// Show the document overview minimap on the editor's right edge.
    ///
    /// Default **on**: the first-party canvas minimap is decoration with no focus surface and no
    /// dependency (research `remaining-alternatives.md` §2), and the toggle in
    /// Settings → Editor is the escape hatch. Off for very large documents (the minimap reports
    /// its typed reason there) and for T2/T3 documents, which never paint it.
    #[serde(default = "default_true")]
    pub minimap: bool,
}

fn default_tab_size() -> u16 {
    2
}

fn default_true() -> bool {
    true
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self {
            tab_size: 2,
            insert_spaces: true,
            word_wrap: false,
            minimap: true,
        }
    }
}

/// Workspace behaviour.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSettings {
    /// Reopen the last session's tabs.
    #[serde(default = "default_true")]
    pub restore_session: bool,
    /// Confirm destructive actions.
    #[serde(default = "default_true")]
    pub confirm_destructive: bool,
}

impl Default for WorkspaceSettings {
    fn default() -> Self {
        Self {
            restore_session: true,
            confirm_destructive: true,
        }
    }
}

/// One tab in the persisted session snapshot (root-relative, never absolute).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SessionTab {
    /// The workspace id.
    pub workspace: String,
    /// The root-relative file path.
    pub path: String,
}

/// The session snapshot (internal; user scope only: it names paths in other workspaces).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SessionSettings {
    /// Snapshot version (unknown versions are skipped, not applied).
    #[serde(default = "default_schema_version")]
    pub version: u32,
    /// Root-relative tabs to restore (cap 20).
    #[serde(default)]
    pub tabs: Vec<SessionTab>,
    /// The index of the active tab.
    #[serde(default)]
    pub active: usize,
    /// The last five command ids (newest first; unknown ids are dropped with a warning).
    #[serde(default)]
    pub recent_commands: Vec<String>,
}

fn default_schema_version() -> u32 {
    1
}

impl Default for SessionSettings {
    fn default() -> Self {
        Self {
            version: 1,
            tabs: Vec::new(),
            active: 0,
            recent_commands: Vec::new(),
        }
    }
}

/// The five-step onboarding checklist (each step completes on a real event).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Onboarding {
    /// Checklist version.
    #[serde(default = "default_schema_version")]
    pub version: u32,
    /// Completed step ids (unknown ids from a hand-edited file are preserved).
    #[serde(default)]
    pub completed: Vec<String>,
    /// Whether the user dismissed the card.
    #[serde(default)]
    pub skipped: bool,
}

impl Default for Onboarding {
    fn default() -> Self {
        Self {
            version: 1,
            completed: Vec::new(),
            skipped: false,
        }
    }
}

/// The last doctor run's counts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticsCounts {
    /// Total checks.
    #[serde(default)]
    pub checks: u32,
    /// Passing checks.
    #[serde(default)]
    pub ok: u32,
    /// Warnings.
    #[serde(default)]
    pub warnings: u32,
    /// Failing checks.
    #[serde(default)]
    pub failing: u32,
    /// Skipped checks.
    #[serde(default)]
    pub skipped: u32,
}

/// Doctor bookkeeping (internal).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostics {
    /// When the doctor last ran (RFC 3339 UTC).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run_at: Option<String>,
    /// The counts of the last run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_counts: Option<DiagnosticsCounts>,
}

/// The one-time migration record (internal).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MigrationRecord {
    /// Where the old data came from (`legacy-data-dir` / `legacy-keymap`).
    pub from: String,
    /// When the migration ran (RFC 3339 UTC).
    pub at: String,
    /// The source path.
    pub source: String,
    /// Non-fatal findings (unknown actions, dropped labels, …).
    #[serde(default)]
    pub warnings: Vec<String>,
    /// The old recent workspace roots, surfaced by Home as "Previous codedon sessions".
    #[serde(default)]
    pub legacy_workspaces: Vec<String>,
}

/// The whole user settings document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// Settings schema version.
    #[serde(default = "default_schema_version")]
    pub version: u32,
    /// Appearance.
    #[serde(default)]
    pub appearance: Appearance,
    /// Editor.
    #[serde(default)]
    pub editor: EditorSettings,
    /// Workspace behaviour.
    #[serde(default)]
    pub workspace: WorkspaceSettings,
    /// Session snapshot (internal).
    #[serde(default)]
    pub session: SessionSettings,
    /// Onboarding checklist.
    #[serde(default)]
    pub onboarding: Onboarding,
    /// Doctor bookkeeping (internal).
    #[serde(default)]
    pub diagnostics: Diagnostics,
    /// The one-time migration record (internal).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub migration: Option<MigrationRecord>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: 1,
            appearance: Appearance::default(),
            editor: EditorSettings::default(),
            workspace: WorkspaceSettings::default(),
            session: SessionSettings::default(),
            onboarding: Onboarding::default(),
            diagnostics: Diagnostics::default(),
            migration: None,
        }
    }
}

/// The generated JSON Schema for [`Settings`].
///
/// All objects drop `required`: a settings *file* is a partial overlay (a user may write only
/// `{"editor": {"wordWrap": true}}`), and the defaults fill the rest. Types, enums and ranges still
/// validate. Unknown keys are allowed on purpose (a newer build may write keys an older one does not
/// know) — the loader reports them against the catalog's known set instead.
#[must_use]
pub fn settings_schema() -> Value {
    // A single inlined schema (no `$ref`/`$defs`): the browser test and the catalog walk read it
    // directly, and `jsonschema` validates instances against one document.
    let mut settings = schemars::generate::SchemaSettings::draft2020_12();
    settings.inline_subschemas = true;
    let schema = settings.into_generator().into_root_schema_for::<Settings>();
    let mut value = serde_json::to_value(&schema).unwrap_or(Value::Null);
    strip_required(&mut value);
    value
}

fn strip_required(value: &mut Value) {
    match value {
        Value::Object(object) => {
            object.remove("required");
            for child in object.values_mut() {
                strip_required(child);
            }
        }
        Value::Array(items) => {
            for item in items {
                strip_required(item);
            }
        }
        _ => {}
    }
}

/// The ordered schema leaf paths (`appearance.theme`, …) the catalog must match.
#[must_use]
pub fn schema_leaf_paths() -> BTreeSet<String> {
    catalog::schema_ids()
        .into_iter()
        .map(str::to_string)
        .collect()
}

/// The full payload of the `settings_schema` command.
#[must_use]
pub fn settings_schema_document() -> Value {
    serde_json::json!({
        "schema": "codedon-settings-schema/1",
        "json_schema": settings_schema(),
        "catalog": catalog::catalog_json(),
        "defaults": Settings::default(),
        "files": {
            "user": crate::SETTINGS_FILE,
            "workspace": crate::WORKSPACE_SETTINGS_REL,
        },
        "layers": ["default", "user", "workspace"],
    })
}

/// The parse/validate policy (research §4.4): comments and trailing commas only.
#[must_use]
pub fn parse_options() -> jsonc_parser::ParseOptions {
    crate::jsonc_options()
}

/// One settings file after parsing, before layering.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParsedSettings {
    /// The parsed object, when the file was non-empty and parsed.
    pub value: Option<Value>,
    /// Fatal problems (the file is kept; defaults stay in effect for the affected keys).
    pub errors: Vec<Issue>,
    /// Non-fatal problems (unknown keys, duplicate keys, ignored values).
    pub warnings: Vec<Issue>,
    /// SHA-256 hex of the file bytes (of the BOM-stripped text when there was a BOM).
    pub digest: String,
    /// Byte length.
    pub bytes: usize,
    /// Whether a UTF-8 BOM was present and stripped.
    pub had_bom: bool,
    /// Whether the file had content.
    pub present: bool,
}

impl ParsedSettings {
    /// Whether the file parsed well enough to overlay.
    pub fn usable(&self) -> bool {
        self.value.is_some() && self.errors.is_empty()
    }
}

/// Parse and validate one settings file. Never panics and never fails: every problem is an [`Issue`].
#[must_use]
pub fn parse_settings_file(bytes: &[u8]) -> ParsedSettings {
    let mut parsed = ParsedSettings {
        bytes: bytes.len(),
        ..ParsedSettings::default()
    };
    // UTF-16 BOMs are refused; a UTF-8 BOM is stripped and recorded.
    let mut text_bytes: &[u8] = bytes;
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        parsed.had_bom = true;
        text_bytes = &bytes[3..];
    } else if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        parsed.errors.push(Issue::file(
            "settings_must_be_utf8",
            "the file begins with a UTF-16 byte-order mark; settings.json must be UTF-8",
        ));
        return parsed;
    }
    let Ok(text) = std::str::from_utf8(text_bytes) else {
        parsed.errors.push(Issue::file(
            "settings_must_be_utf8",
            "the file is not valid UTF-8",
        ));
        return parsed;
    };
    parsed.digest = crate::write::digest(text_bytes);
    if text.trim().is_empty() {
        return parsed;
    }
    parsed.present = true;

    // The AST is parsed separately from the value so duplicate keys (which a JSON object loses) can
    // be reported with both byte ranges.
    let options = parse_options();
    match jsonc_parser::parse_to_ast(text, &Default::default(), &options) {
        Ok(result) => {
            if let Some(ast_value) = result.value {
                collect_duplicate_keys(&ast_value, text, &mut parsed.warnings);
            }
        }
        Err(error) => {
            parsed.errors.push(Issue::file(
                "settings_parse",
                format!("settings.json: {error}"),
            ));
            return parsed;
        }
    }

    let value: Value = match jsonc_parser::parse_to_serde_value(text, &options) {
        Ok(Some(value)) => value,
        Ok(None) => {
            // A comment-only file is "no settings", not an empty object.
            parsed.present = false;
            return parsed;
        }
        Err(error) => {
            parsed.errors.push(Issue::file(
                "settings_parse",
                format!("settings.json: {error}"),
            ));
            return parsed;
        }
    };
    if !value.is_object() {
        parsed.errors.push(Issue::file(
            "settings_parse",
            "settings.json must contain a JSON object",
        ));
        return parsed;
    }

    collect_unknown_keys(&value, &mut parsed.warnings);
    validate_against_schema(&value, &mut parsed.errors);
    collect_semantic_warnings(&value, &mut parsed.errors, &mut parsed.warnings);
    parsed.value = Some(value);
    parsed
}

fn collect_duplicate_keys(
    value: &jsonc_parser::ast::Value<'_>,
    text: &str,
    warnings: &mut Vec<Issue>,
) {
    match value {
        jsonc_parser::ast::Value::Object(object) => {
            let mut seen: BTreeMap<String, u32> = BTreeMap::new();
            for property in &object.properties {
                let name = property.name.as_str().to_string();
                let position = line_column(text, property.range.start);
                if let Some(first_line) = seen.get(&name) {
                    warnings.push(
                        Issue::at(
                            "duplicate_key",
                            pointer_for_name(&name),
                            format!(
                                "`{name}` is defined again; the last value wins (first at line {first_line})"
                            ),
                        )
                        .with_position(position.0, position.1),
                    );
                } else {
                    seen.insert(name.clone(), position.0);
                }
                collect_duplicate_keys(&property.value, text, warnings);
            }
        }
        jsonc_parser::ast::Value::Array(array) => {
            for element in &array.elements {
                collect_duplicate_keys(element, text, warnings);
            }
        }
        _ => {}
    }
}

fn pointer_for_name(name: &str) -> String {
    // The duplicate-key warning is per object; the pointer is the property name escaped.
    format!("/{}", name.replace('~', "~0").replace('/', "~1"))
}

fn line_column(text: &str, byte: usize) -> (u32, u32) {
    let mut line = 1u32;
    let mut column = 1u32;
    for (index, character) in text.char_indices() {
        if index >= byte {
            break;
        }
        if character == '\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }
    (line, column)
}

/// Warn about keys the schema/catalog does not know, at their JSON Pointer.
fn collect_unknown_keys(value: &Value, warnings: &mut Vec<Issue>) {
    let known = schema_leaf_paths();
    walk_unknown(value, &mut Vec::new(), &known, warnings);
}

fn walk_unknown(
    value: &Value,
    path: &mut Vec<String>,
    known: &BTreeSet<String>,
    warnings: &mut Vec<Issue>,
) {
    let Value::Object(object) = value else {
        return;
    };
    for (key, child) in object {
        path.push(key.clone());
        let dotted = path.join(".");
        let is_leaf = known.contains(&dotted);
        let is_prefix = known.iter().any(|id| id.starts_with(&format!("{dotted}.")));
        if !is_leaf && !is_prefix {
            warnings.push(Issue::at(
                "unknown_key",
                format!("/{}", path.join("/")),
                format!("`{dotted}` is not a known setting (it is kept in the file and ignored)"),
            ));
        } else if is_prefix && child.is_object() {
            walk_unknown(child, path, known, warnings);
        }
        path.pop();
    }
}

fn validate_against_schema(value: &Value, errors: &mut Vec<Issue>) {
    let schema = settings_schema();
    let Ok(validator) = jsonschema::validator_for(&schema) else {
        errors.push(Issue::file(
            "settings_schema",
            "the generated settings schema did not compile",
        ));
        return;
    };
    for error in validator.iter_errors(value) {
        let pointer = error.instance_path().as_str().to_string();
        errors.push(Issue::at("schema", pointer, format!("{}", error)));
    }
}

fn collect_semantic_warnings(value: &Value, errors: &mut Vec<Issue>, warnings: &mut Vec<Issue>) {
    if let Some(tab_size) = value.pointer("/editor/tabSize").and_then(Value::as_u64)
        && !matches!(tab_size, 2 | 4 | 8)
    {
        errors.push(Issue::at(
            "invalid_setting",
            "/editor/tabSize",
            format!("tab width must be 2, 4 or 8 (got {tab_size}); the current value is kept"),
        ));
    }
    if let Some(commands) = value
        .pointer("/session/recentCommands")
        .and_then(Value::as_array)
    {
        for (index, command) in commands.iter().enumerate() {
            if let Some(id) = command.as_str()
                && CommandId::from_id(id).is_none()
            {
                warnings.push(Issue::at(
                    "unknown_command",
                    format!("/session/recentCommands/{index}"),
                    format!("`{id}` is not a command id; it is dropped from the history"),
                ));
            }
        }
    }
    if let Some(tabs) = value.pointer("/session/tabs").and_then(Value::as_array)
        && tabs.len() > 20
    {
        warnings.push(Issue::at(
            "session_tabs_capped",
            "/session/tabs",
            format!("{} session tabs are kept, 20 is the cap", tabs.len()),
        ));
    }
}

/// Which layer a resolved value came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Layer {
    /// The compiled default.
    Default,
    /// The user's `settings.json`.
    User,
    /// The trusted workspace's `.codedon/settings.json`.
    Workspace,
}

impl Layer {
    /// The wire label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::User => "user",
            Self::Workspace => "workspace",
        }
    }
}

/// One leaf's provenance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Provenance {
    /// The layer.
    pub source: Layer,
    /// The file that supplied it (absent for defaults).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// The state of one file, for the error banner and About/doctor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileState {
    /// `user` or `workspace`.
    pub scope: String,
    /// The path, as shown to the user.
    pub path: String,
    /// Whether the file exists.
    pub exists: bool,
    /// SHA-256 hex of the bytes (the write precondition).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
    /// Fatal problems.
    pub errors: usize,
    /// Warnings.
    pub warnings: usize,
    /// Whether the workspace file is ignored because the workspace is untrusted.
    pub ignored: bool,
}

/// The resolved settings snapshot (serialized to the webview).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SettingsSnapshot {
    /// Artifact tag.
    pub schema: String,
    /// The effective settings.
    pub effective: Settings,
    /// Per-leaf provenance, keyed by the catalog id.
    pub provenance: BTreeMap<String, Provenance>,
    /// Fatal problems across the files (the file is untouched; defaults stay in effect).
    pub errors: Vec<Issue>,
    /// Warnings across the files.
    pub warnings: Vec<Issue>,
    /// The files.
    pub files: Vec<FileState>,
    /// Component-wise source choice, for one-line summaries.
    pub summary: String,
}

impl SettingsSnapshot {
    /// Provenance of one id (`default` when absent).
    #[must_use]
    pub fn source_of(&self, id: &str) -> Layer {
        self.provenance
            .get(id)
            .map(|provenance| provenance.source)
            .unwrap_or(Layer::Default)
    }

    /// Whether the setting is explicitly set (not the default).
    #[must_use]
    pub fn is_modified(&self, id: &str) -> bool {
        self.source_of(id) != Layer::Default
    }
}

/// The layering input: the two parsed files and the trust decision.
#[derive(Debug, Clone, Default)]
pub struct LayersInput<'a> {
    /// The user file (or `None` when it does not exist).
    pub user: Option<&'a ParsedSettings>,
    /// The user file path shown to the user.
    pub user_path: Option<String>,
    /// The workspace file (or `None`).
    pub workspace: Option<&'a ParsedSettings>,
    /// The workspace file path shown to the user.
    pub workspace_path: Option<String>,
    /// Whether the workspace is trusted.
    pub workspace_trusted: bool,
}

fn default_value() -> Value {
    serde_json::to_value(Settings::default()).expect("Settings serializes")
}

fn get_at<'a>(value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut current = value;
    for segment in path {
        current = current.get(*segment)?;
    }
    Some(current)
}

fn set_at(value: &mut Value, path: &[&str], new_value: Value) {
    let mut current = value;
    for (index, segment) in path.iter().enumerate() {
        if index + 1 == path.len() {
            if let Value::Object(object) = current {
                object.insert((*segment).to_string(), new_value);
            }
            return;
        }
        if !current.is_object() {
            *current = Value::Object(serde_json::Map::new());
        }
        let object = current.as_object_mut().expect("object");
        current = object
            .entry((*segment).to_string())
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
    }
}

/// Resolve the layers into the effective settings plus provenance.
///
/// Precedence: defaults < user < workspace (workspace only for `UserAndWorkspace` ids and only when
/// the workspace is trusted). A workspace file that writes a user-only id is reported and ignored; an
/// untrusted workspace's file is not overlaid at all.
#[must_use]
pub fn load_layers(input: LayersInput<'_>) -> SettingsSnapshot {
    let mut effective = default_value();
    let mut provenance: BTreeMap<String, Provenance> = BTreeMap::new();
    let mut errors: Vec<Issue> = Vec::new();
    let mut warnings: Vec<Issue> = Vec::new();

    let schema_ids = catalog::schema_ids();
    for id in &schema_ids {
        provenance.insert(
            (*id).to_string(),
            Provenance {
                source: Layer::Default,
                path: None,
            },
        );
    }

    if let Some(user) = input.user {
        errors.extend(user.errors.iter().cloned());
        warnings.extend(user.warnings.iter().cloned());
        if let Some(value) = user.value.as_ref() {
            for id in &schema_ids {
                let segments: Vec<&str> = id.split('.').collect();
                if let Some(value_at) = get_at(value, &segments) {
                    set_at(&mut effective, &segments, value_at.clone());
                    provenance.insert(
                        (*id).to_string(),
                        Provenance {
                            source: Layer::User,
                            path: input.user_path.clone(),
                        },
                    );
                }
            }
        }
    }

    if let Some(workspace) = input.workspace {
        if input.workspace_trusted {
            errors.extend(workspace.errors.iter().cloned());
            warnings.extend(workspace.warnings.iter().cloned());
            if let Some(value) = workspace.value.as_ref() {
                for id in &schema_ids {
                    let segments: Vec<&str> = id.split('.').collect();
                    if get_at(value, &segments).is_none() {
                        continue;
                    }
                    let Some(spec) = catalog::spec(id) else {
                        continue;
                    };
                    if spec.scope == Scope::User {
                        warnings.push(Issue::at(
                            "workspace_scope_ignored",
                            format!("/{}", id.replace('.', "/")),
                            format!("`{id}` is user-scope only; the workspace value is ignored"),
                        ));
                        continue;
                    }
                    if let Some(value_at) = get_at(value, &segments) {
                        set_at(&mut effective, &segments, value_at.clone());
                        provenance.insert(
                            (*id).to_string(),
                            Provenance {
                                source: Layer::Workspace,
                                path: input.workspace_path.clone(),
                            },
                        );
                    }
                }
            }
        } else if workspace.present {
            warnings.push(Issue::file(
                "workspace_untrusted",
                "workspace settings are ignored until the workspace is trusted",
            ));
        }
    }

    // Typed deserialisation is the truth; a failure keeps the defaults for the whole document (the
    // per-key schema errors above already name the field).
    let merged_text = serde_json::to_string(&effective).unwrap_or_else(|_| "{}".to_string());
    let mut deserializer = serde_json::Deserializer::from_str(&merged_text);
    let settings: Settings = match serde_path_to_error::deserialize(&mut deserializer) {
        Ok(settings) => settings,
        Err(error) => {
            errors.push(Issue::at(
                "settings_schema",
                format!("/{}", error.path().to_string().replace('.', "/")),
                format!(
                    "the merged settings did not deserialise: {}",
                    error.into_inner()
                ),
            ));
            Settings::default()
        }
    };
    let mut settings = settings;

    // Sanitise the internal values (hand-edited files must not poison the session/onboarding).
    let before = settings.session.recent_commands.len();
    settings
        .session
        .recent_commands
        .retain(|id| CommandId::from_id(id).is_some());
    settings.session.recent_commands.truncate(5);
    if settings.session.recent_commands.len() != before {
        // The per-key warning was already emitted by the parse step; keep the sanitised list.
    }
    if settings.session.tabs.len() > 20 {
        settings.session.tabs.truncate(20);
    }
    if settings.session.active >= settings.session.tabs.len() {
        settings.session.active = 0;
    }

    let files = vec![
        FileState {
            scope: "user".to_string(),
            path: input
                .user_path
                .clone()
                .unwrap_or_else(|| crate::SETTINGS_FILE.to_string()),
            exists: input.user.is_some_and(|file| file.present),
            digest: input.user.and_then(|file| {
                if file.digest.is_empty() {
                    None
                } else {
                    Some(file.digest.clone())
                }
            }),
            errors: input.user.map_or(0, |file| file.errors.len()),
            warnings: input.user.map_or(0, |file| file.warnings.len()),
            ignored: false,
        },
        FileState {
            scope: "workspace".to_string(),
            path: input
                .workspace_path
                .clone()
                .unwrap_or_else(|| crate::WORKSPACE_SETTINGS_REL.to_string()),
            exists: input.workspace.is_some_and(|file| file.present),
            digest: input.workspace.and_then(|file| {
                if file.digest.is_empty() {
                    None
                } else {
                    Some(file.digest.clone())
                }
            }),
            errors: if input.workspace_trusted {
                input.workspace.map_or(0, |file| file.errors.len())
            } else {
                0
            },
            warnings: if input.workspace_trusted {
                input.workspace.map_or(0, |file| file.warnings.len())
            } else {
                0
            },
            ignored: !input.workspace_trusted,
        },
    ];

    let user_layers = provenance
        .values()
        .filter(|source| source.source == Layer::User)
        .count();
    let workspace_layers = provenance
        .values()
        .filter(|source| source.source == Layer::Workspace)
        .count();
    let summary = format!(
        "{} user, {} workspace, {} default",
        user_layers,
        workspace_layers,
        provenance
            .len()
            .saturating_sub(user_layers + workspace_layers)
    );

    SettingsSnapshot {
        schema: "codedon-settings-snapshot/1".to_string(),
        effective: settings,
        provenance,
        errors,
        warnings,
        files,
        summary,
    }
}

/// The value of a dotted schema id in a JSON document.
#[must_use]
pub fn value_of<'a>(value: &'a Value, id: &str) -> Option<&'a Value> {
    let segments: Vec<&str> = id.split('.').collect();
    get_at(value, &segments)
}

/// The compiled default value of a schema id.
#[must_use]
pub fn default_of(id: &str) -> Option<Value> {
    value_of(&default_value(), id).cloned()
}

/// Set a dotted schema id in a JSON document, refusing unknown ids.
pub fn set_value(value: &mut Value, id: &str, new_value: Value) -> Result<(), ConfigError> {
    if !catalog::is_schema_id(id) {
        return Err(ConfigError::UnknownSetting(id.to_string()));
    }
    let segments: Vec<&str> = id.split('.').collect();
    set_at(value, &segments, new_value);
    Ok(())
}

/// Validate a candidate settings document (the write path refuses a document the schema rejects).
pub fn validate_document(value: &Value) -> Vec<Issue> {
    let mut errors = Vec::new();
    validate_against_schema(value, &mut errors);
    collect_semantic_warnings(value, &mut errors, &mut Vec::new());
    errors
}

#[cfg(test)]
mod tests {
    use super::{
        Layer, LayersInput, Settings, Theme, load_layers, parse_settings_file, settings_schema,
        validate_document,
    };
    use crate::catalog;
    use crate::command::CommandId;

    fn parse(text: &str) -> super::ParsedSettings {
        parse_settings_file(text.as_bytes())
    }

    #[test]
    fn a_full_default_document_validates_and_round_trips() {
        let value = serde_json::to_value(Settings::default()).expect("json");
        assert!(validate_document(&value).is_empty());
        let parsed = parse(&serde_json::to_string_pretty(&value).expect("text"));
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        assert_eq!(parsed.value.as_ref(), Some(&value));
    }

    #[test]
    fn a_partial_document_validates_because_no_field_is_required() {
        let parsed = parse("{\"editor\": {\"wordWrap\": true}}");
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        let snapshot = load_layers(LayersInput {
            user: Some(&parsed),
            ..LayersInput::default()
        });
        assert!(snapshot.effective.editor.word_wrap);
        assert_eq!(snapshot.effective.editor.tab_size, 2);
        assert_eq!(snapshot.source_of("editor.tabSize"), Layer::Default);
        assert_eq!(snapshot.source_of("editor.wordWrap"), Layer::User);
    }

    #[test]
    fn the_minimap_setting_defaults_on_and_round_trips_through_a_partial_file() {
        // The first-party minimap is a shipped feature, so the compiled default is on (the Settings
        // toggle is the opt-out); a hand-written `false` overlays it with user provenance.
        assert!(Settings::default().editor.minimap);
        let parsed = parse("{\"editor\": {\"minimap\": false}}");
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        let snapshot = load_layers(LayersInput {
            user: Some(&parsed),
            ..LayersInput::default()
        });
        assert!(!snapshot.effective.editor.minimap);
        assert_eq!(snapshot.source_of("editor.minimap"), Layer::User);
    }

    #[test]
    fn the_policy_is_comments_and_trailing_commas_only() {
        let accepted = parse("{\n  // a comment\n  \"appearance\": {\"theme\": \"light\",},\n}\n");
        assert!(accepted.errors.is_empty(), "{:?}", accepted.errors);
        for rejected in [
            "{'appearance': {}}",
            "{appearance: {}}",
            "{ \"appearance\": {\"theme\": \"light\"} } extra",
            "{ \"editor\": {\"tabSize\": 0x10} }",
        ] {
            assert!(
                !parse(rejected).errors.is_empty(),
                "`{rejected}` was accepted"
            );
        }
    }

    #[test]
    fn a_utf8_bom_is_stripped_and_recorded_and_utf16_is_refused() {
        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend_from_slice(b"{\"appearance\":{\"theme\":\"light\"}}");
        let parsed = parse_settings_file(&bom);
        assert!(parsed.had_bom);
        assert!(parsed.errors.is_empty());
        assert_eq!(
            parsed
                .value
                .as_ref()
                .and_then(|value| value.pointer("/appearance/theme")),
            Some(&serde_json::json!("light"))
        );

        let utf16 = [0xFFu8, 0xFE, b'{', 0];
        let parsed = parse_settings_file(&utf16);
        assert_eq!(parsed.errors[0].code, "settings_must_be_utf8");
    }

    #[test]
    fn an_empty_or_whitespace_file_means_no_settings() {
        for text in ["", "   \n\t\r\n", "// only a comment\n"] {
            let parsed = parse(text);
            assert!(!parsed.present);
            assert!(parsed.errors.is_empty(), "{text}: {:?}", parsed.errors);
        }
    }

    #[test]
    fn duplicate_keys_are_warned_with_a_position_and_last_wins() {
        let parsed = parse("{\n  \"editor\": {\"tabSize\": 4},\n  \"editor\": {\"tabSize\": 8}\n}");
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        assert!(
            parsed
                .warnings
                .iter()
                .any(|issue| issue.code == "duplicate_key" && issue.line == Some(3)),
            "{:?}",
            parsed.warnings
        );
        assert_eq!(
            parsed
                .value
                .as_ref()
                .and_then(|value| value.pointer("/editor/tabSize")),
            Some(&serde_json::json!(8))
        );
    }

    #[test]
    fn unknown_keys_are_warnings_not_errors() {
        let parsed = parse("{\"appearance\": {\"theme\": \"light\", \"fontSize\": 14}}");
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        assert!(
            parsed
                .warnings
                .iter()
                .any(|issue| issue.code == "unknown_key" && issue.pointer == "/appearance/fontSize")
        );
    }

    #[test]
    fn an_out_of_range_value_is_rejected_not_clamped() {
        let parsed = parse("{\"editor\": {\"tabSize\": 6}}");
        assert_eq!(parsed.errors[0].code, "invalid_setting");
        // A type error is a schema error.
        let parsed = parse("{\"appearance\": {\"theme\": \"neon\"}}");
        assert!(parsed.errors.iter().any(|issue| issue.code == "schema"));
        let parsed = parse("{\"editor\": {\"tabSize\": \"two\"}}");
        assert!(parsed.errors.iter().any(|issue| issue.code == "schema"));
    }

    #[test]
    fn the_schema_lists_every_catalog_id_and_allows_unknown_keys() {
        let schema = settings_schema();
        let text = serde_json::to_string(&schema).expect("schema");
        for id in catalog::schema_ids() {
            let last = id.rsplit('.').next().expect("segment");
            assert!(text.contains(&format!("\"{last}\"")), "schema misses {id}");
        }
        let properties = schema
            .get("properties")
            .and_then(serde_json::Value::as_object)
            .expect("properties");
        assert!(properties.contains_key("appearance"));
        assert!(schema.get("required").is_none());
    }

    #[test]
    fn the_layering_matrix_reports_provenance_and_precedence() {
        let user = parse("{\"appearance\": {\"theme\": \"light\"}, \"editor\": {\"tabSize\": 4}}");
        let workspace =
            parse("{\"appearance\": {\"theme\": \"dark\"}, \"editor\": {\"tabSize\": 8}}");
        let trusted = load_layers(LayersInput {
            user: Some(&user),
            user_path: Some("C:/data/settings.json".to_string()),
            workspace: Some(&workspace),
            workspace_path: Some("C:/work/.codedon/settings.json".to_string()),
            workspace_trusted: true,
        });
        assert_eq!(trusted.effective.appearance.theme, Theme::Dark);
        assert_eq!(trusted.source_of("appearance.theme"), Layer::Workspace);
        assert_eq!(trusted.source_of("editor.tabSize"), Layer::Workspace);
        assert_eq!(
            trusted.provenance["appearance.theme"].path.as_deref(),
            Some("C:/work/.codedon/settings.json")
        );

        let untrusted = load_layers(LayersInput {
            user: Some(&user),
            workspace: Some(&workspace),
            workspace_trusted: false,
            ..LayersInput::default()
        });
        assert_eq!(untrusted.effective.appearance.theme, Theme::Light);
        assert!(
            untrusted
                .warnings
                .iter()
                .any(|issue| issue.code == "workspace_untrusted")
        );
        assert!(untrusted.files[1].ignored);
    }

    #[test]
    fn a_user_only_setting_in_the_workspace_file_is_ignored_with_a_warning() {
        let workspace = parse("{\"appearance\": {\"density\": \"compact\"}}");
        let snapshot = load_layers(LayersInput {
            workspace: Some(&workspace),
            workspace_trusted: true,
            ..LayersInput::default()
        });
        assert_eq!(
            snapshot.effective.appearance.density,
            super::Density::Comfortable
        );
        assert!(
            snapshot
                .warnings
                .iter()
                .any(|issue| issue.code == "workspace_scope_ignored")
        );
    }

    #[test]
    fn session_history_drops_unknown_command_ids() {
        let parsed = parse(
            "{\"session\": {\"recentCommands\": [\"command.palette\", \"nope.nope\", \"quick.open\"]}}",
        );
        let snapshot = load_layers(LayersInput {
            user: Some(&parsed),
            ..LayersInput::default()
        });
        assert_eq!(
            snapshot.effective.session.recent_commands,
            vec![
                CommandId::CommandPalette.as_str().to_string(),
                CommandId::QuickOpen.as_str().to_string()
            ]
        );
    }

    #[test]
    fn a_broken_file_keeps_defaults_and_reports_all_errors() {
        // Seven independent schema errors at once: `jsonschema` collects every one.
        let parsed = parse(
            r#"{
                "appearance": {"theme": "neon", "density": "huge", "motion": "fast"},
                "editor": {"tabSize": "two", "insertSpaces": "yes", "wordWrap": 3},
                "workspace": {"restoreSession": "maybe"}
            }"#,
        );
        assert!(parsed.errors.len() >= 7, "{:?}", parsed.errors);
        let snapshot = load_layers(LayersInput {
            user: Some(&parsed),
            ..LayersInput::default()
        });
        assert_eq!(snapshot.effective, Settings::default());
        assert!(snapshot.errors.len() >= 7);
    }
}
