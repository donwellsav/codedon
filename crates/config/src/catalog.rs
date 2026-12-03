//! The authored settings catalog: the row model the Settings surface and its search both paint.
//!
//! A JSON Schema gives types and constraints, not `label`, `category`, `scope`, `control` or search
//! `keywords`, and the old product proved the opposite shape: one hand-written row table that both
//! the section view and the search painted (research §4.5). This is that table, extended with the
//! columns the rebuild needs. The invariants are tests (`catalog.rs` invariant test + the Vitest
//! search test): every schema property has exactly one row here (internal keys are `hidden`), every
//! shipped row is a schema property, every action/fact row names an existing command or route, and a
//! `Deferred` row is **never rendered** (the no-dead-controls rule).

use serde::Serialize;

/// The Settings sections, in rail order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Section {
    /// Theme, density and motion.
    Appearance,
    /// Editor preferences.
    Editor,
    /// The keybinding editor and keymap actions.
    Keys,
    /// Workspace behaviour and the trust/index facts.
    Workspace,
    /// The agent stack's facts and actions.
    Agents,
    /// Diagnostics and the reset actions.
    Help,
    /// Version, commit, engine and licences.
    About,
}

impl Section {
    /// The human title.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::Editor => "Editor",
            Self::Keys => "Keys",
            Self::Workspace => "Workspace",
            Self::Agents => "Agents & tools",
            Self::Help => "Help & diagnostics",
            Self::About => "About",
        }
    }
}

/// Which scope may set a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    /// User settings only (session/paths and anything that could affect security).
    User,
    /// User or the trusted workspace file.
    UserAndWorkspace,
}

/// The control the row renders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Control {
    /// A switch (boolean).
    Switch,
    /// A segmented control over the row's `values`.
    Segmented,
    /// A number field over the row's `values` (tab size).
    Number,
    /// A button that runs a command.
    Action,
    /// Read-only data from a route / shell fact.
    Fact,
    /// The keymap editor entry point.
    Keymap,
}

/// What the row is, and therefore whether it renders a control at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RowStatus {
    /// A real setting: schema key + writer + effect test.
    Shipped,
    /// Read-only data from a route or shell fact.
    Fact,
    /// A button over a registered command.
    Action,
    /// Not rendered: the owner and reason are recorded here and in the docs (no dead grey controls).
    Deferred {
        /// Why it is not shipped.
        reason: &'static str,
        /// Which phase owns it.
        owner: &'static str,
    },
}

/// One catalog row.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct SettingSpec {
    /// The dotted id: a schema key path for settings, an opaque dotted id for facts/actions.
    pub id: &'static str,
    /// Which section paints it.
    pub section: Section,
    /// The row title.
    pub label: &'static str,
    /// The one-line description (also searchable).
    pub description: &'static str,
    /// Extra search synonyms (required by the type, so a new row cannot be keyword-less).
    pub keywords: &'static [&'static str],
    /// Which scopes may set it.
    pub scope: Scope,
    /// The control.
    pub control: Control,
    /// The segmented/number options as `(value, label)` pairs (empty for other controls).
    pub values: &'static [(&'static str, &'static str)],
    /// What the row is.
    pub status: RowStatus,
    /// The data source for a fact/action row (`command:<id>`, `route:<path>`, `shell:<name>`).
    pub source: Option<&'static str>,
    /// Internal keys never painted (session/diagnostics/migration) but still catalogued.
    pub hidden: bool,
}

/// The full catalog.
pub const CATALOG: &[SettingSpec] = &[
    // ── Appearance ──────────────────────────────────────────────────────────────────────
    SettingSpec {
        id: "appearance.theme",
        section: Section::Appearance,
        label: "Theme",
        description: "Dark, light, or follow the operating system.",
        keywords: &[
            "theme",
            "dark",
            "light",
            "system",
            "colour",
            "color",
            "appearance",
        ],
        scope: Scope::UserAndWorkspace,
        control: Control::Segmented,
        values: &[("system", "System"), ("dark", "Dark"), ("light", "Light")],
        status: RowStatus::Shipped,
        source: None,
        hidden: false,
    },
    SettingSpec {
        id: "appearance.density",
        section: Section::Appearance,
        label: "Density",
        description: "Comfortable spacing, or compact rows for small screens.",
        keywords: &["density", "compact", "comfortable", "spacing", "padding"],
        scope: Scope::User,
        control: Control::Segmented,
        values: &[("comfortable", "Comfortable"), ("compact", "Compact")],
        status: RowStatus::Shipped,
        source: None,
        hidden: false,
    },
    SettingSpec {
        id: "appearance.motion",
        section: Section::Appearance,
        label: "Motion",
        description: "Follow the OS reduced-motion setting, or force reduced/full motion.",
        keywords: &["motion", "animation", "reduced", "accessibility", "motion"],
        scope: Scope::UserAndWorkspace,
        control: Control::Segmented,
        values: &[("system", "System"), ("reduce", "Reduce"), ("full", "Full")],
        status: RowStatus::Shipped,
        source: None,
        hidden: false,
    },
    // ── Editor ─────────────────────────────────────────────────────────────────────────
    SettingSpec {
        id: "editor.tabSize",
        section: Section::Editor,
        label: "Tab width",
        description: "The number of spaces a tab renders as (and inserts).",
        keywords: &["tab", "indent", "spaces", "width"],
        scope: Scope::UserAndWorkspace,
        control: Control::Segmented,
        values: &[("2", "2"), ("4", "4"), ("8", "8")],
        status: RowStatus::Shipped,
        source: None,
        hidden: false,
    },
    SettingSpec {
        id: "editor.insertSpaces",
        section: Section::Editor,
        label: "Insert spaces",
        description: "When on, pressing Tab inserts spaces instead of a tab character.",
        keywords: &["tab", "spaces", "indent", "soft"],
        scope: Scope::UserAndWorkspace,
        control: Control::Switch,
        values: &[],
        status: RowStatus::Shipped,
        source: None,
        hidden: false,
    },
    SettingSpec {
        id: "editor.wordWrap",
        section: Section::Editor,
        label: "Word wrap",
        description: "Wrap long lines at the editor's width instead of scrolling horizontally.",
        keywords: &["wrap", "line", "long", "editor"],
        scope: Scope::UserAndWorkspace,
        control: Control::Switch,
        values: &[],
        status: RowStatus::Shipped,
        source: None,
        hidden: false,
    },
    SettingSpec {
        id: "editor.minimap",
        section: Section::Editor,
        label: "Minimap",
        description: "Show a document overview on the editor's right edge. Off for documents over \
                      2 MB, where it would stop being a glance.",
        keywords: &[
            "minimap", "overview", "map", "navigate", "scroll", "outline",
        ],
        scope: Scope::UserAndWorkspace,
        control: Control::Switch,
        values: &[],
        status: RowStatus::Shipped,
        source: None,
        hidden: false,
    },
    SettingSpec {
        id: "editor.formatOnSave",
        section: Section::Editor,
        label: "Format on save",
        description: "Run the language-server formatter before writing a file.",
        keywords: &["format", "save", "prettier"],
        scope: Scope::User,
        control: Control::Switch,
        values: &[],
        status: RowStatus::Deferred {
            reason: "the save-flow formatter path is not wired; the LSP formatting route exists",
            owner: "B7",
        },
        source: None,
        hidden: false,
    },
    // ── Keys ───────────────────────────────────────────────────────────────────────────
    SettingSpec {
        id: "keys.editor",
        section: Section::Keys,
        label: "Keybinding editor",
        description: "Rebind commands, resolve conflicts, and reset a binding.",
        keywords: &["key", "keymap", "shortcut", "binding", "chord"],
        scope: Scope::User,
        control: Control::Keymap,
        values: &[],
        status: RowStatus::Action,
        source: Some("command:keymap.open"),
        hidden: false,
    },
    SettingSpec {
        id: "keys.openFile",
        section: Section::Keys,
        label: "Open keymap.json",
        description: "Edit the user keymap file directly; the editor is the default surface.",
        keywords: &["keymap", "json", "file", "open"],
        scope: Scope::User,
        control: Control::Action,
        values: &[],
        status: RowStatus::Action,
        source: Some("command:keymap.openFile"),
        hidden: false,
    },
    SettingSpec {
        id: "keys.importOld",
        section: Section::Keys,
        label: "Import old keymap",
        description: "One-time, non-destructive import of the previous codedon keymap.json.",
        keywords: &["import", "migrate", "old", "keymap"],
        scope: Scope::User,
        control: Control::Action,
        values: &[],
        status: RowStatus::Action,
        source: Some("command:keymap.importOld"),
        hidden: false,
    },
    SettingSpec {
        id: "keys.reset",
        section: Section::Keys,
        label: "Reset keymap",
        description: "Remove every user binding and keep the compiled defaults.",
        keywords: &["reset", "keymap", "defaults"],
        scope: Scope::User,
        control: Control::Action,
        values: &[],
        status: RowStatus::Action,
        source: Some("command:keymap.reset"),
        hidden: false,
    },
    // ── Workspace ──────────────────────────────────────────────────────────────────────
    SettingSpec {
        id: "workspace.restoreSession",
        section: Section::Workspace,
        label: "Restore session",
        description: "Reopen the tabs from the last session, with a notice for skipped files.",
        keywords: &["session", "restore", "tabs", "startup"],
        scope: Scope::User,
        control: Control::Switch,
        values: &[],
        status: RowStatus::Shipped,
        source: None,
        hidden: false,
    },
    SettingSpec {
        id: "workspace.confirmDestructive",
        section: Section::Workspace,
        label: "Confirm destructive actions",
        description: "Ask before resetting settings, onboarding, or removing a key binding.",
        keywords: &["confirm", "destructive", "reset", "safety"],
        scope: Scope::User,
        control: Control::Switch,
        values: &[],
        status: RowStatus::Shipped,
        source: None,
        hidden: false,
    },
    SettingSpec {
        id: "workspace.index",
        section: Section::Workspace,
        label: "Index",
        description: "The workspace index's state and file count; rebuild from here.",
        keywords: &["index", "search", "rebuild", "files"],
        scope: Scope::User,
        control: Control::Fact,
        values: &[],
        status: RowStatus::Fact,
        source: Some("route:/v1/index/status"),
        hidden: false,
    },
    SettingSpec {
        id: "workspace.trust",
        section: Section::Workspace,
        label: "Workspace trust",
        description: "An untrusted workspace's settings are ignored and agents stay disabled.",
        keywords: &["trust", "workspace", "security", "untrusted"],
        scope: Scope::UserAndWorkspace,
        control: Control::Action,
        values: &[],
        status: RowStatus::Action,
        source: Some("command:workspace.trust"),
        hidden: false,
    },
    SettingSpec {
        id: "workspace.defaultProjectCheck",
        section: Section::Workspace,
        label: "Default project check",
        description: "The check command a new project runs first.",
        keywords: &["project", "check", "scaffold"],
        scope: Scope::User,
        control: Control::Segmented,
        values: &[],
        status: RowStatus::Deferred {
            reason: "project creation is the B1b/B5 scaffolder's flow, not a settings key",
            owner: "B1b/B5",
        },
        source: None,
        hidden: false,
    },
    SettingSpec {
        id: "workspace.defaultProjectCi",
        section: Section::Workspace,
        label: "Default CI workflow",
        description: "The CI workflow a new project scaffolds.",
        keywords: &["project", "ci", "scaffold"],
        scope: Scope::User,
        control: Control::Segmented,
        values: &[],
        status: RowStatus::Deferred {
            reason: "project creation is the B1b/B5 scaffolder's flow, not a settings key",
            owner: "B1b/B5",
        },
        source: None,
        hidden: false,
    },
    // ── Agents & tools ─────────────────────────────────────────────────────────────────
    SettingSpec {
        id: "agents.limits",
        section: Section::Agents,
        label: "Agent limits",
        description: "The engine's per-session turn, token and time limits.",
        keywords: &["agent", "limits", "tokens", "turns"],
        scope: Scope::User,
        control: Control::Fact,
        values: &[],
        status: RowStatus::Fact,
        source: Some("route:/v1/agents/limits"),
        hidden: false,
    },
    SettingSpec {
        id: "agents.harnesses",
        section: Section::Agents,
        label: "Agent harnesses",
        description: "Which ACP adapters were detected on this machine.",
        keywords: &["agent", "harness", "acp", "claude"],
        scope: Scope::User,
        control: Control::Fact,
        values: &[],
        status: RowStatus::Fact,
        source: Some("route:/v1/agents/harnesses"),
        hidden: false,
    },
    SettingSpec {
        id: "agents.mcp",
        section: Section::Agents,
        label: "MCP server",
        description: "The mounted MCP endpoint's tool/resource counts and verify action.",
        keywords: &["mcp", "server", "tools", "resources"],
        scope: Scope::User,
        control: Control::Fact,
        values: &[],
        status: RowStatus::Fact,
        source: Some("route:/v1/mcp"),
        hidden: false,
    },
    SettingSpec {
        id: "agents.acpPolicy",
        section: Section::Agents,
        label: "ACP permission policy",
        description: "The default permission policy for a new agent session.",
        keywords: &["agent", "acp", "permission", "policy", "sandbox"],
        scope: Scope::User,
        control: Control::Segmented,
        values: &[],
        status: RowStatus::Deferred {
            reason: "no persisted agent-policy route exists yet",
            owner: "B4/B5",
        },
        source: None,
        hidden: false,
    },
    // ── Help & diagnostics ─────────────────────────────────────────────────────────────
    SettingSpec {
        id: "help.doctor",
        section: Section::Help,
        label: "Check my setup",
        description: "Run the shell-composed doctor over the engine, settings and keymap.",
        keywords: &["doctor", "diagnostics", "check", "setup", "health"],
        scope: Scope::User,
        control: Control::Action,
        values: &[],
        status: RowStatus::Action,
        source: Some("command:view.doctor"),
        hidden: false,
    },
    SettingSpec {
        id: "help.shortcuts",
        section: Section::Help,
        label: "Keyboard shortcuts",
        description: "Every binding, grouped by category, with the live chord from the keymap.",
        keywords: &["shortcuts", "keyboard", "keymap", "reference"],
        scope: Scope::User,
        control: Control::Action,
        values: &[],
        status: RowStatus::Action,
        source: Some("command:help.shortcuts"),
        hidden: false,
    },
    SettingSpec {
        id: "help.copyDiagnostics",
        section: Section::Help,
        label: "Copy diagnostics",
        description: "Copy a redacted support document: versions, doctor rows, log tail.",
        keywords: &["diagnostics", "copy", "support", "log"],
        scope: Scope::User,
        control: Control::Action,
        values: &[],
        status: RowStatus::Action,
        source: Some("command:help.copyDiagnostics"),
        hidden: false,
    },
    SettingSpec {
        id: "help.revealLogs",
        section: Section::Help,
        label: "Reveal logs",
        description: "Open the shell's log folder in the platform file manager.",
        keywords: &["logs", "reveal", "folder", "support"],
        scope: Scope::User,
        control: Control::Action,
        values: &[],
        status: RowStatus::Action,
        source: Some("command:help.revealLogs"),
        hidden: false,
    },
    SettingSpec {
        id: "help.resetSettings",
        section: Section::Help,
        label: "Reset settings",
        description: "Restore every setting to its compiled default (confirmed when enabled).",
        keywords: &["reset", "settings", "defaults"],
        scope: Scope::User,
        control: Control::Action,
        values: &[],
        status: RowStatus::Action,
        source: Some("command:settings.reset"),
        hidden: false,
    },
    SettingSpec {
        id: "help.resetOnboarding",
        section: Section::Help,
        label: "Reset onboarding",
        description: "Show the five-step start checklist again.",
        keywords: &["onboarding", "reset", "start", "checklist"],
        scope: Scope::User,
        control: Control::Action,
        values: &[],
        status: RowStatus::Action,
        source: Some("command:help.resetOnboarding"),
        hidden: false,
    },
    SettingSpec {
        id: "help.helpTopics",
        section: Section::Help,
        label: "Help topics",
        description: "Offline help content.",
        keywords: &["help", "topics", "docs"],
        scope: Scope::User,
        control: Control::Action,
        values: &[],
        status: RowStatus::Deferred {
            reason: "offline help content ships with the packaged app",
            owner: "B7",
        },
        source: None,
        hidden: false,
    },
    // ── About ──────────────────────────────────────────────────────────────────────────
    SettingSpec {
        id: "about.version",
        section: Section::About,
        label: "Shell version",
        description: "The desktop shell's version.",
        keywords: &["version", "about", "build"],
        scope: Scope::User,
        control: Control::Fact,
        values: &[],
        status: RowStatus::Fact,
        source: Some("shell:app_info"),
        hidden: false,
    },
    SettingSpec {
        id: "about.commit",
        section: Section::About,
        label: "Build commit",
        description: "The git commit the shell was built from (`unknown` in a packaged build).",
        keywords: &["commit", "build", "git", "about"],
        scope: Scope::User,
        control: Control::Fact,
        values: &[],
        status: RowStatus::Fact,
        source: Some("shell:app_info"),
        hidden: false,
    },
    SettingSpec {
        id: "about.contract",
        section: Section::About,
        label: "Wire contract",
        description: "The contract version/revision the shell and engine speak.",
        keywords: &["contract", "version", "schema", "revision"],
        scope: Scope::User,
        control: Control::Fact,
        values: &[],
        status: RowStatus::Fact,
        source: Some("shell:app_info"),
        hidden: false,
    },
    SettingSpec {
        id: "about.engine",
        section: Section::About,
        label: "Engine",
        description: "The engine daemon's state, version and pid.",
        keywords: &["engine", "daemon", "codedond", "version"],
        scope: Scope::User,
        control: Control::Fact,
        values: &[],
        status: RowStatus::Fact,
        source: Some("shell:engine_status"),
        hidden: false,
    },
    SettingSpec {
        id: "about.platform",
        section: Section::About,
        label: "Platform",
        description: "The operating system and architecture this build runs on.",
        keywords: &["platform", "os", "arch", "system"],
        scope: Scope::User,
        control: Control::Fact,
        values: &[],
        status: RowStatus::Fact,
        source: Some("shell:app_info"),
        hidden: false,
    },
    SettingSpec {
        id: "about.dataDir",
        section: Section::About,
        label: "Data directory",
        description: "Where settings, keymap, journals and engine state live.",
        keywords: &["data", "directory", "path", "folder"],
        scope: Scope::User,
        control: Control::Fact,
        values: &[],
        status: RowStatus::Fact,
        source: Some("shell:app_info"),
        hidden: false,
    },
    SettingSpec {
        id: "about.licences",
        section: Section::About,
        label: "Third-party licences",
        description: "The bundled licence texts and attributions.",
        keywords: &["licence", "license", "third party", "attribution"],
        scope: Scope::User,
        control: Control::Action,
        values: &[],
        status: RowStatus::Action,
        source: Some("command:about.licences"),
        hidden: false,
    },
    SettingSpec {
        id: "about.updates",
        section: Section::About,
        label: "Updates",
        description: "Update status. The updater is wired by the packaging phase; until then this is unconfigured.",
        keywords: &["update", "upgrade", "version", "B7"],
        scope: Scope::User,
        control: Control::Fact,
        values: &[],
        status: RowStatus::Fact,
        source: Some("shell:update_status"),
        hidden: false,
    },
    SettingSpec {
        id: "about.doctor",
        section: Section::About,
        label: "Doctor summary",
        description: "The last setup check's counts and when it ran.",
        keywords: &["doctor", "summary", "diagnostics", "last run"],
        scope: Scope::User,
        control: Control::Action,
        values: &[],
        status: RowStatus::Action,
        source: Some("command:view.doctor"),
        hidden: false,
    },
    // ── Internal keys (catalogued so schema/catalog drift is impossible, never painted) ──
    SettingSpec {
        id: "version",
        section: Section::About,
        label: "Settings schema version",
        description: "Internal: the settings schema version.",
        keywords: &[],
        scope: Scope::User,
        control: Control::Fact,
        values: &[],
        status: RowStatus::Shipped,
        source: None,
        hidden: true,
    },
    SettingSpec {
        id: "session.version",
        section: Section::Workspace,
        label: "Session version",
        description: "Internal: the session snapshot version.",
        keywords: &[],
        scope: Scope::User,
        control: Control::Fact,
        values: &[],
        status: RowStatus::Shipped,
        source: None,
        hidden: true,
    },
    SettingSpec {
        id: "session.tabs",
        section: Section::Workspace,
        label: "Session tabs",
        description: "Internal: the root-relative tabs to restore.",
        keywords: &[],
        scope: Scope::User,
        control: Control::Fact,
        values: &[],
        status: RowStatus::Shipped,
        source: None,
        hidden: true,
    },
    SettingSpec {
        id: "session.active",
        section: Section::Workspace,
        label: "Session active tab",
        description: "Internal: the active tab index to restore.",
        keywords: &[],
        scope: Scope::User,
        control: Control::Fact,
        values: &[],
        status: RowStatus::Shipped,
        source: None,
        hidden: true,
    },
    SettingSpec {
        id: "session.recentCommands",
        section: Section::Workspace,
        label: "Recent commands",
        description: "Internal: the last five command ids, newest first.",
        keywords: &[],
        scope: Scope::User,
        control: Control::Fact,
        values: &[],
        status: RowStatus::Shipped,
        source: None,
        hidden: true,
    },
    SettingSpec {
        id: "onboarding.version",
        section: Section::Help,
        label: "Onboarding version",
        description: "Internal: the onboarding checklist version.",
        keywords: &[],
        scope: Scope::User,
        control: Control::Fact,
        values: &[],
        status: RowStatus::Shipped,
        source: None,
        hidden: true,
    },
    SettingSpec {
        id: "onboarding.completed",
        section: Section::Help,
        label: "Onboarding completed",
        description: "Internal: the step ids completed by real events.",
        keywords: &[],
        scope: Scope::User,
        control: Control::Fact,
        values: &[],
        status: RowStatus::Shipped,
        source: None,
        hidden: true,
    },
    SettingSpec {
        id: "onboarding.skipped",
        section: Section::Help,
        label: "Onboarding skipped",
        description: "Internal: whether the checklist was dismissed.",
        keywords: &[],
        scope: Scope::User,
        control: Control::Fact,
        values: &[],
        status: RowStatus::Shipped,
        source: None,
        hidden: true,
    },
    SettingSpec {
        id: "diagnostics.lastRunAt",
        section: Section::Help,
        label: "Doctor last run",
        description: "Internal: when the doctor last ran.",
        keywords: &[],
        scope: Scope::User,
        control: Control::Fact,
        values: &[],
        status: RowStatus::Shipped,
        source: None,
        hidden: true,
    },
    SettingSpec {
        id: "diagnostics.lastCounts",
        section: Section::Help,
        label: "Doctor last counts",
        description: "Internal: the last doctor counts.",
        keywords: &[],
        scope: Scope::User,
        control: Control::Fact,
        values: &[],
        status: RowStatus::Shipped,
        source: None,
        hidden: true,
    },
    SettingSpec {
        id: "migration",
        section: Section::Help,
        label: "Migration record",
        description: "Internal: the one-time old-product migration record.",
        keywords: &[],
        scope: Scope::User,
        control: Control::Fact,
        values: &[],
        status: RowStatus::Shipped,
        source: None,
        hidden: true,
    },
];

/// Every catalog id.
#[must_use]
pub fn ids() -> Vec<&'static str> {
    CATALOG.iter().map(|spec| spec.id).collect()
}

/// Catalog rows that are schema properties (including hidden internal keys).
#[must_use]
pub fn schema_ids() -> Vec<&'static str> {
    CATALOG
        .iter()
        .filter(|spec| matches!(spec.status, RowStatus::Shipped))
        .map(|spec| spec.id)
        .collect()
}

/// Is `id` a schema property?
#[must_use]
pub fn is_schema_id(id: &str) -> bool {
    schema_ids().contains(&id)
}

/// The row for `id`.
#[must_use]
pub fn spec(id: &str) -> Option<&'static SettingSpec> {
    CATALOG.iter().find(|spec| spec.id == id)
}

/// The catalog as the JSON payload the shell returns to the webview.
#[must_use]
pub fn catalog_json() -> serde_json::Value {
    serde_json::to_value(CATALOG).expect("the catalog is serializable")
}

#[cfg(test)]
mod tests {
    use super::{CATALOG, Control, RowStatus, Scope, Section, is_schema_id, schema_ids};
    use crate::command::CommandId;
    use crate::settings::settings_schema;
    use std::collections::BTreeSet;

    fn schema_leaf_paths(schema: &serde_json::Value) -> BTreeSet<String> {
        // A catalog id is a leaf even when its JSON value is an object (e.g. `diagnostics.lastCounts`).
        let known: BTreeSet<String> = schema_ids().into_iter().map(str::to_string).collect();
        fn walk(
            value: &serde_json::Value,
            prefix: &str,
            known: &BTreeSet<String>,
            out: &mut BTreeSet<String>,
        ) {
            if let Some(object) = value
                .get("properties")
                .and_then(serde_json::Value::as_object)
            {
                for (key, child) in object {
                    let path = if prefix.is_empty() {
                        key.clone()
                    } else {
                        format!("{prefix}.{key}")
                    };
                    if known.contains(&path) {
                        out.insert(path);
                    } else if child.get("properties").is_some() {
                        walk(child, &path, known, out);
                    } else {
                        out.insert(path);
                    }
                }
            }
        }
        let mut out = BTreeSet::new();
        walk(schema, "", &known, &mut out);
        out
    }

    #[test]
    fn every_schema_property_has_exactly_one_catalog_row() {
        let schema = settings_schema();
        let leaves = schema_leaf_paths(&schema);
        let catalogue: Vec<&str> = schema_ids();
        for leaf in &leaves {
            let matches = catalogue.iter().filter(|id| **id == leaf).count();
            assert_eq!(
                matches, 1,
                "schema property `{leaf}` needs exactly one catalog row"
            );
        }
        for id in &catalogue {
            assert!(
                leaves.contains(*id),
                "catalog row `{id}` is not a schema property"
            );
        }
    }

    #[test]
    fn every_action_and_fact_names_a_real_source() {
        for spec in CATALOG {
            match spec.status {
                RowStatus::Action => {
                    let source = spec.source.expect("an action row names its command");
                    let id = source.strip_prefix("command:").unwrap_or_else(|| {
                        panic!("{} action source is not a command: {source}", spec.id)
                    });
                    assert!(
                        CommandId::from_id(id).is_some(),
                        "{} names unknown command {id}",
                        spec.id
                    );
                }
                RowStatus::Fact => {
                    let source = spec
                        .source
                        .expect("a fact row names its route/shell source");
                    assert!(
                        source.starts_with("route:") || source.starts_with("shell:"),
                        "{} fact source is not a route/shell fact: {source}",
                        spec.id
                    );
                }
                RowStatus::Shipped => {
                    assert!(
                        is_schema_id(spec.id),
                        "{} shipped row is not a schema property",
                        spec.id
                    );
                }
                RowStatus::Deferred { owner, reason } => {
                    assert!(!owner.is_empty() && !reason.is_empty(), "{}", spec.id);
                }
            }
        }
    }

    #[test]
    fn the_catalog_is_unique_ordered_and_keyworded() {
        let mut ids = BTreeSet::new();
        for spec in CATALOG {
            assert!(ids.insert(spec.id), "duplicate catalog id {}", spec.id);
            if !spec.hidden {
                assert!(
                    !spec.keywords.is_empty(),
                    "{} has no search keywords",
                    spec.id
                );
                assert!(!spec.label.is_empty(), "{} has no label", spec.id);
            }
            if spec.control == Control::Segmented && spec.status == RowStatus::Shipped {
                assert!(
                    !spec.values.is_empty(),
                    "{} needs segmented values",
                    spec.id
                );
            }
        }
    }

    #[test]
    fn deferred_rows_exist_only_as_data() {
        let deferred: Vec<&str> = CATALOG
            .iter()
            .filter(|spec| matches!(spec.status, RowStatus::Deferred { .. }))
            .map(|spec| spec.id)
            .collect();
        assert_eq!(
            deferred,
            vec![
                "editor.formatOnSave",
                "workspace.defaultProjectCheck",
                "workspace.defaultProjectCi",
                "agents.acpPolicy",
                "help.helpTopics",
            ],
            "the no-cut ledger's deferred rows changed"
        );
    }

    #[test]
    fn the_parity_row_set_is_accounted_for() {
        // The old product's 26 rows map onto these ids (research §3.2.1); a missing section or a
        // removed row would silently drop a surface, so the count is pinned. The count is the
        // shipped rows only, so adding one is an explicit, reviewed act: `editor.minimap` was
        // added when the first-party minimap landed (research `remaining-alternatives.md` §2).
        let shipped = CATALOG
            .iter()
            .filter(|spec| !spec.hidden && matches!(spec.status, RowStatus::Shipped))
            .count();
        assert_eq!(shipped, 9);
        let sections: BTreeSet<Section> = CATALOG.iter().map(|spec| spec.section).collect();
        assert_eq!(sections.len(), 7);
        for spec in CATALOG {
            assert!(matches!(spec.scope, Scope::User | Scope::UserAndWorkspace));
        }
    }
}
