//! The language-server registry: data, not a `match` in the client.
//!
//! Servers are **detected, never bundled** (architecture §4.1 E5): a bundled rust-analyzer or
//! clangd would be a large, licensed, platform-specific artifact, and the product ships with
//! whatever toolchain the user installed. The registry is the list of servers we know how to find,
//! start and point at a workspace, plus the install hint the UI shows when nothing is found.
//!
//! Nine entries are compiled in (the eight languages the editor ships plus C#); each is data:
//! language ids, argv, version argv, root patterns, install hint. A user setting can override the
//! path/args per server ([`ServerOverride`]) — the layered-settings step wires the JSON, but the
//! shape is fixed here so the detection code never grows a special case.
//!
//! The `languages` values are the index's language ids ([`codedon_index::Language`]-compatible),
//! so the editor, the index and the LSP registry speak one language vocabulary.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::configuration::{Configuration, deep_merge, looks_like_section_map};

/// One known language server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServerDescriptor {
    /// The stable id (`rust-analyzer`), also the settings key.
    pub id: &'static str,
    /// The index language ids this server serves.
    pub languages: &'static [&'static str],
    /// The command to run (argv[0] is resolved through PATH/known directories).
    pub argv: &'static [&'static str],
    /// The probe argv (`--version`-shaped: it must not touch the project).
    pub version_argv: &'static [&'static str],
    /// Files/directories whose presence marks a project root for this server.
    pub root_patterns: &'static [&'static str],
    /// What to install when the probe fails.
    pub install_hint: &'static str,
    /// The `workspace/configuration` sections this server asks for, in a stable order. The first
    /// entry is the **primary** section (the one a bare `settings` object in the user layer maps
    /// to). An empty list means the server never gets a configured answer (always `null`).
    pub configuration_sections: &'static [&'static str],
    /// Compiled settings for the primary section, as JSON text (`""` means "none": the server's
    /// own defaults are left alone). These are the minimal product defaults that make a surface
    /// exist at all — never invented user values.
    pub default_settings: &'static str,
}

/// The minimal rust-analyzer settings that make **code lenses** exist.
///
/// rust-analyzer generates its runnable/reference code lenses only when the corresponding
/// `rust-analyzer.lens.*` settings are on, and it reads them from the client's
/// `workspace/configuration` answer. Its own fallbacks keep every `lens.references.*` toggle off
/// (`false`), so a client that only ever answers `null` gets no reference lenses. These are product
/// defaults for the lens surfaces this editor ships (not user values): the run lens, the debug lens
/// and the "Update Test" lens are turned on — each is a real action in this editor now (a bounded
/// job, a bounded build + DAP launch, and a confirmed snapshot-update job respectively; see
/// `docs/gaps-code-lens-debug.md`) — and the reference lenses are turned on for the declarations a
/// reader navigates from.
const RUST_ANALYZER_DEFAULT_SETTINGS: &str = r#"{
    "lens": {
        "enable": true,
        "run": { "enable": true },
        "debug": { "enable": true },
        "updateTest": { "enable": true },
        "references": {
            "adt": { "enable": true },
            "enumVariant": { "enable": true },
            "method": { "enable": true },
            "trait": { "enable": true }
        }
    }
}"#;

/// The compiled registry. Order is the UI's server order.
pub const REGISTRY: &[ServerDescriptor] = &[
    ServerDescriptor {
        id: "rust-analyzer",
        languages: &["rust"],
        argv: &["rust-analyzer"],
        version_argv: &["rust-analyzer", "--version"],
        root_patterns: &["Cargo.toml", "rust-project.json"],
        install_hint: "rustup component add rust-analyzer",
        configuration_sections: &["rust-analyzer"],
        default_settings: RUST_ANALYZER_DEFAULT_SETTINGS,
    },
    ServerDescriptor {
        id: "typescript-language-server",
        languages: &["typescript", "tsx", "javascript"],
        argv: &["typescript-language-server", "--stdio"],
        version_argv: &["typescript-language-server", "--version"],
        root_patterns: &["package.json", "tsconfig.json", "jsconfig.json"],
        install_hint: "npm install -g typescript-language-server typescript",
        configuration_sections: &["formattingOptions", "typescript", "javascript"],
        default_settings: "",
    },
    ServerDescriptor {
        id: "pyright",
        languages: &["python"],
        argv: &["pyright-langserver", "--stdio"],
        version_argv: &["pyright", "--version"],
        root_patterns: &[
            "pyproject.toml",
            "setup.py",
            "setup.cfg",
            "requirements.txt",
        ],
        install_hint: "npm install -g pyright",
        configuration_sections: &["python", "python.analysis"],
        default_settings: "",
    },
    ServerDescriptor {
        id: "gopls",
        languages: &["go"],
        argv: &["gopls"],
        version_argv: &["gopls", "version"],
        root_patterns: &["go.mod", "go.work"],
        install_hint: "go install golang.org/x/tools/gopls@latest",
        configuration_sections: &["gopls"],
        default_settings: "",
    },
    ServerDescriptor {
        id: "clangd",
        languages: &["c", "cpp"],
        argv: &["clangd"],
        version_argv: &["clangd", "--version"],
        root_patterns: &["compile_commands.json", "CMakeLists.txt", ".clangd"],
        install_hint: "install LLVM/clangd (xcode-select --install, apt install clangd, …)",
        configuration_sections: &["clangd"],
        default_settings: "",
    },
    ServerDescriptor {
        id: "bash-language-server",
        languages: &["bash"],
        argv: &["bash-language-server", "start"],
        version_argv: &["bash-language-server", "--version"],
        root_patterns: &[".shellcheckrc"],
        install_hint: "npm install -g bash-language-server",
        configuration_sections: &["bashIde"],
        default_settings: "",
    },
    ServerDescriptor {
        id: "yaml-language-server",
        languages: &["yaml"],
        argv: &["yaml-language-server", "--stdio"],
        version_argv: &["yaml-language-server", "--version"],
        root_patterns: &[".yamllint", ".yamllint.yaml"],
        install_hint: "npm install -g yaml-language-server",
        configuration_sections: &["yaml"],
        default_settings: "",
    },
    ServerDescriptor {
        id: "json-language-server",
        languages: &["json"],
        argv: &["vscode-json-language-server", "--stdio"],
        version_argv: &["vscode-json-language-server", "--version"],
        root_patterns: &["package.json", "tsconfig.json"],
        install_hint: "npm install -g vscode-langservers-extracted",
        configuration_sections: &["json"],
        default_settings: "",
    },
    ServerDescriptor {
        id: "csharp-ls",
        languages: &["csharp"],
        argv: &["csharp-ls"],
        version_argv: &["csharp-ls", "--version"],
        root_patterns: &["*.sln", "*.csproj"],
        install_hint: "dotnet tool install --global csharp-ls",
        configuration_sections: &["csharp"],
        default_settings: "",
    },
];

/// Look up one descriptor by id.
#[must_use]
pub fn descriptor(id: &str) -> Option<&'static ServerDescriptor> {
    REGISTRY.iter().find(|server| server.id == id)
}

/// Every server that declares `language`.
#[must_use]
pub fn servers_for_language(language: &str) -> Vec<&'static ServerDescriptor> {
    REGISTRY
        .iter()
        .filter(|server| server.languages.contains(&language))
        .collect()
}

/// Per-server user override (explicit path, extra args, environment, initialization options,
/// workspace/configuration settings).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerOverride {
    /// An explicit executable path; wins over PATH and the known directories.
    pub path: Option<std::path::PathBuf>,
    /// Extra argv appended after the descriptor's argv.
    pub args: Vec<String>,
    /// Extra environment variables for the server process (the scrubbed environment is the base).
    pub env: BTreeMap<String, String>,
    /// The `initializationOptions` JSON passed through verbatim (the schema is the server's).
    pub initialization_options: Option<serde_json::Value>,
    /// The `workspace/configuration` settings for this server.
    ///
    /// Either a section map (`{"rust-analyzer": {"lens": …}}`) or, for a single-section server,
    /// the section's value itself (`{"lens": …}`). Merged over the descriptor's compiled defaults.
    pub settings: Option<serde_json::Value>,
}

/// The engine's LSP configuration (compiled defaults plus per-server overrides).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspConfig {
    /// Overrides keyed by server id.
    pub overrides: BTreeMap<String, ServerOverride>,
    /// Per-server enable switch (an id absent from the map is enabled). A disabled server is never
    /// started by [`crate::LspPool::ensure`]; this is the user's "turn this server off" setting.
    pub disabled: std::collections::BTreeSet<String>,
    /// The pool bound per workspace root (architecture §4.1 E5: 5).
    pub max_servers_per_root: usize,
    /// The pool bound across all roots (5).
    pub max_servers_total: usize,
    /// Request deadlines.
    pub deadlines: Deadlines,
}

/// The per-request-class deadlines (research §4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Deadlines {
    /// Hover/completion/signature/definition/references.
    pub interactive_ms: u64,
    /// `initialize`/`shutdown`.
    pub lifecycle_ms: u64,
    /// `rename`/`codeAction`/`formatting`.
    pub edit_ms: u64,
}

impl Default for Deadlines {
    fn default() -> Self {
        Self {
            interactive_ms: 5_000,
            lifecycle_ms: 30_000,
            edit_ms: 10_000,
        }
    }
}

impl Default for LspConfig {
    fn default() -> Self {
        Self {
            overrides: BTreeMap::new(),
            disabled: std::collections::BTreeSet::new(),
            max_servers_per_root: 5,
            max_servers_total: 5,
            deadlines: Deadlines::default(),
        }
    }
}

impl LspConfig {
    /// The override for a server, if any.
    #[must_use]
    pub fn override_for(&self, id: &str) -> Option<&ServerOverride> {
        self.overrides.get(id)
    }

    /// Whether a server is enabled (the default).
    #[must_use]
    pub fn is_enabled(&self, id: &str) -> bool {
        !self.disabled.contains(id)
    }

    /// Enable or disable one server.
    pub fn set_enabled(&mut self, id: &str, enabled: bool) {
        if enabled {
            self.disabled.remove(id);
        } else {
            self.disabled.insert(id.to_string());
        }
    }

    /// The `workspace/configuration` settings for one server, per configured section.
    ///
    /// Compiled defaults (`ServerDescriptor::default_settings`, primary section only) are merged
    /// under the user layer's `settings` object. A section with no default and no user value is
    /// **absent**, so the client answers `null` for it (the server keeps its own default).
    #[must_use]
    pub fn configuration(&self, id: &str) -> Configuration {
        let Some(descriptor) = descriptor(id) else {
            return Configuration::default();
        };
        let mut configuration = Configuration::default();
        let Some(primary) = descriptor.configuration_sections.first().copied() else {
            return configuration;
        };
        let default = if descriptor.default_settings.is_empty() {
            None
        } else {
            serde_json::from_str::<Value>(descriptor.default_settings).ok()
        };
        let user = self
            .override_for(id)
            .and_then(|entry| entry.settings.as_ref());
        let section_map =
            user.filter(|value| looks_like_section_map(value, descriptor.configuration_sections));
        let bare = user.filter(|_| section_map.is_none());

        let mut primary_value = default.unwrap_or(Value::Null);
        if let Some(user) = section_map.and_then(|value| value.get(primary)) {
            primary_value = deep_merge(primary_value, user.clone());
        } else if let Some(user) = bare {
            primary_value = deep_merge(primary_value, user.clone());
        }
        if !primary_value.is_null() {
            configuration.set(primary, primary_value);
        }
        for section in descriptor.configuration_sections.iter().skip(1) {
            if let Some(value) = section_map.and_then(|value| value.get(*section)) {
                configuration.set(*section, value.clone());
            }
        }
        configuration
    }

    /// Apply a `settings.json`-shaped value: `{ "lsp": { "servers": { "<id>": { "path": … } } } }`.
    ///
    /// Only the envelope is validated; `initializationOptions` is passed through verbatim because
    /// the schema is the server's (research §4.4). Unknown server ids are kept (a user may configure
    /// a server we do not know yet) but an unknown *shape* is an error, not silently ignored.
    pub fn apply_settings(&mut self, value: &serde_json::Value) -> Result<(), String> {
        let Some(lsp) = value.get("lsp") else {
            return Ok(());
        };
        if let Some(servers) = lsp.get("servers").and_then(|servers| servers.as_object()) {
            for (id, entry) in servers {
                let mut server_override = ServerOverride::default();
                if let Some(path) = entry.get("path").and_then(|path| path.as_str()) {
                    server_override.path = Some(std::path::PathBuf::from(path));
                }
                if let Some(args) = entry.get("args").and_then(|args| args.as_array()) {
                    server_override.args = args
                        .iter()
                        .filter_map(|arg| arg.as_str().map(str::to_string))
                        .collect();
                }
                if let Some(env) = entry.get("env").and_then(|env| env.as_object()) {
                    for (key, value) in env {
                        let Some(value) = value.as_str() else {
                            return Err(format!("lsp.servers.{id}.env.{key} is not a string"));
                        };
                        server_override.env.insert(key.clone(), value.to_string());
                    }
                }
                if let Some(options) = entry.get("initializationOptions") {
                    server_override.initialization_options = Some(options.clone());
                }
                if let Some(settings) = entry.get("settings") {
                    server_override.settings = Some(settings.clone());
                }
                self.overrides.insert(id.clone(), server_override);
                if let Some(enabled) = entry.get("enabled").and_then(|enabled| enabled.as_bool()) {
                    self.set_enabled(id, enabled);
                }
            }
        }
        if let Some(limit) = lsp.get("maxServersTotal").and_then(|limit| limit.as_u64()) {
            self.max_servers_total = usize::try_from(limit).unwrap_or(self.max_servers_total);
        }
        if let Some(limit) = lsp
            .get("maxServersPerRoot")
            .and_then(|limit| limit.as_u64())
        {
            self.max_servers_per_root = usize::try_from(limit).unwrap_or(self.max_servers_per_root);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_registry_covers_the_shipped_languages() {
        assert!(REGISTRY.len() >= 8, "{} entries", REGISTRY.len());
        for language in [
            "rust",
            "typescript",
            "javascript",
            "python",
            "go",
            "c",
            "cpp",
            "bash",
            "yaml",
            "json",
            "csharp",
        ] {
            assert!(
                !servers_for_language(language).is_empty(),
                "{language} has no server"
            );
        }
        for server in REGISTRY {
            assert!(!server.argv.is_empty());
            assert!(!server.version_argv.is_empty());
            assert!(!server.install_hint.is_empty());
            assert_eq!(descriptor(server.id), Some(server));
            if !server.default_settings.is_empty() {
                assert!(
                    !server.configuration_sections.is_empty(),
                    "{} has defaults but no section",
                    server.id
                );
                let value: Value =
                    serde_json::from_str(server.default_settings).expect("compiled settings JSON");
                assert!(
                    value.is_object(),
                    "{} defaults must be an object",
                    server.id
                );
            }
        }
    }

    #[test]
    fn rust_analyzer_gets_the_lens_defaults_it_needs_for_code_lenses() {
        let configuration = LspConfig::default().configuration("rust-analyzer");
        let settings = configuration.section("rust-analyzer").expect("RA settings");
        assert_eq!(settings["lens"]["enable"], serde_json::json!(true));
        assert_eq!(settings["lens"]["run"]["enable"], serde_json::json!(true));
        assert_eq!(
            settings["lens"]["references"]["method"]["enable"],
            serde_json::json!(true)
        );
        assert_eq!(
            settings["lens"]["debug"]["enable"],
            serde_json::json!(true),
            "the debug lens is now mapped to a bounded build + DAP launch"
        );
        assert_eq!(
            settings["lens"]["updateTest"]["enable"],
            serde_json::json!(true),
            "the update-test lens is now mapped to a confirmed snapshot-update job"
        );
        // A server with no defaults and no user value is answered `null` per section.
        assert!(LspConfig::default().configuration("gopls").is_empty());
    }

    #[test]
    fn user_settings_are_merged_over_the_compiled_defaults() {
        let mut config = LspConfig::default();
        config
            .apply_settings(&serde_json::json!({
                "lsp": {
                    "servers": {
                        "rust-analyzer": {
                            "settings": {
                                "lens": { "references": { "method": { "enable": false } } },
                                "checkOnSave": false
                            }
                        }
                    }
                }
            }))
            .expect("settings");
        let configuration = config.configuration("rust-analyzer");
        let settings = configuration.section("rust-analyzer").expect("RA settings");
        // The user's value wins …
        assert_eq!(
            settings["lens"]["references"]["method"]["enable"],
            serde_json::json!(false)
        );
        assert_eq!(settings["checkOnSave"], serde_json::json!(false));
        // … and the rest of the compiled defaults survive the merge.
        assert_eq!(
            settings["lens"]["references"]["adt"]["enable"],
            serde_json::json!(true)
        );
        assert_eq!(settings["lens"]["run"]["enable"], serde_json::json!(true));
    }

    #[test]
    fn a_section_map_configures_the_secondary_sections_too() {
        let mut config = LspConfig::default();
        config
            .apply_settings(&serde_json::json!({
                "lsp": {
                    "servers": {
                        "typescript-language-server": {
                            "settings": {
                                "formattingOptions": { "tabSize": 2 },
                                "typescript": { "preferences": { "quoteStyle": "single" } }
                            }
                        }
                    }
                }
            }))
            .expect("settings");
        let configuration = config.configuration("typescript-language-server");
        assert_eq!(
            configuration.section("formattingOptions"),
            Some(&serde_json::json!({ "tabSize": 2 }))
        );
        assert_eq!(
            configuration.section("typescript"),
            Some(&serde_json::json!({ "preferences": { "quoteStyle": "single" } }))
        );
        assert_eq!(configuration.section("javascript"), None);
    }

    #[test]
    fn settings_apply_only_the_known_envelope() {
        let mut config = LspConfig::default();
        config
            .apply_settings(&serde_json::json!({
                "lsp": {
                    "servers": {
                        "rust-analyzer": {
                            "path": "/opt/bin/rust-analyzer",
                            "args": ["--log-file", "/tmp/ra.log"],
                            "env": {"RUST_LOG": "info"},
                            "initializationOptions": {"checkOnSave": false}
                        }
                    },
                    "maxServersTotal": 3
                }
            }))
            .expect("settings");
        let server = config.override_for("rust-analyzer").expect("override");
        assert!(server.path.is_some());
        assert_eq!(server.args.len(), 2);
        assert_eq!(server.env.get("RUST_LOG").map(String::as_str), Some("info"));
        assert_eq!(config.max_servers_total, 3);

        let bad = config.apply_settings(&serde_json::json!({
            "lsp": {"servers": {"x": {"env": {"A": 1}}}}
        }));
        assert!(bad.is_err(), "a non-string env value must be refused");
    }
}
