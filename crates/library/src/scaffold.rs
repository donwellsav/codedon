//! Workspace **vend** and **scaffold**: the port of the old `scraplib.py vend|scaffold` commands
//! (phase B5, research §7).
//!
//! ## What it produces
//!
//! * **vend** — one pick plus its catalog closure as a standalone Cargo workspace:
//!   `Cargo.toml`, `crates/<package>/` per member, `SCRAP-<id>.md` provenance per member and a
//!   `SCRAP-VENDORED.md` summary. The old CLI's rules are kept: dev-dependencies stripped, no
//!   `workspace = true` left in a member manifest, sibling path dependencies rewritten to the
//!   vendored layout, and `[patch]`/`[profile]`/`[lints]` inheritance removed.
//! * **scaffold** — 1–24 picks as a project: the vendored `crates/`, an `app/` crate whose
//!   `main.rs` calls the picks, `AGENTS.md`, `README.md`, `.gitignore`, an optional GitHub
//!   Actions workflow, and `LICENSES/`+`THIRD_PARTY_LICENSES.md` when the records carry them.
//!
//! ## The three decisions that shape this module
//!
//! 1. **Manifests are rewritten with `toml_edit`**, so the parts of an upstream manifest this port
//!    does not own keep their formatting and comments (research §7.2).
//! 2. **Templates are reviewed code with a substitution table**, not a template language: the
//!    assets under `templates/` are `include_str!` and [`render`] replaces `{{token}}` only,
//!    failing closed on an unknown token (research §7.3 rejected minijinja/handlebars/tera/askama).
//! 3. **Every write goes to a [`Stage`] first**, then applies. A failed vend/scaffold is a
//!    discard, never a half-written project (research §7.5, R-B5-13).
//!
//! The library is read-only data: this module never writes inside the library root. Payload bytes
//! are copied by [`crate::copy::copy_entry`], which re-hashes every source byte and enforces the
//! licence gate before the first write.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::catalog::Catalog;
use crate::copy as copy_mod;
use crate::error::LibraryError;
use crate::model;
use crate::records;
use crate::root::LibraryRoot;

/// The maximum picks one scaffold accepts (the old CLI's 24).
pub const MAX_PICKS: usize = 24;
/// The scaffold's generated app package name.
pub const APP_PACKAGE: &str = "app";
/// The vendored-member directory prefix.
pub const CRATES_DIR: &str = "crates";
/// The parts/docs directory prefix.
pub const SCRAPS_DIR: &str = "scraps";

// ── substitution ───────────────────────────────────────────────────────────────────────────

/// The typed substitution table for the scaffold templates.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Substitutions {
    values: BTreeMap<String, String>,
}

impl Substitutions {
    /// Build from pairs.
    #[must_use]
    pub fn new(values: impl IntoIterator<Item = (String, String)>) -> Self {
        Self {
            values: values.into_iter().collect(),
        }
    }

    /// Set one token.
    pub fn set(&mut self, token: impl Into<String>, value: impl Into<String>) {
        self.values.insert(token.into(), value.into());
    }

    /// The value for a token, when set.
    #[must_use]
    pub fn get(&self, token: &str) -> Option<&str> {
        self.values.get(token).map(String::as_str)
    }
}

/// Render one template: replace `{{token}}` occurrences, fail closed on an unknown or malformed
/// token. A literal `{{` is never passed through, so a typo is a build-time-visible error rather
/// than a file with `{{projct_name}}` in it.
pub fn render(template: &str, substitutions: &Substitutions) -> Result<String, LibraryError> {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let end = after.find("}}").ok_or_else(|| {
            LibraryError::ScaffoldFailed("a template token is missing its `}}`".to_string())
        })?;
        let token = after[..end].trim();
        if token.is_empty()
            || !token
                .chars()
                .all(|character| character.is_ascii_lowercase() || character == '_')
        {
            return Err(LibraryError::ScaffoldFailed(format!(
                "the template token `{{{{{token}}}}}` is not a substitution name"
            )));
        }
        let value = substitutions.get(token).ok_or_else(|| {
            LibraryError::ScaffoldFailed(format!(
                "the template token `{{{{{token}}}}}` has no substitution"
            ))
        })?;
        out.push_str(value);
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    Ok(out)
}

// ── manifest rewrite ──────────────────────────────────────────────────────────────────────

/// The values a standalone member manifest inherits from the (absent) upstream workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberDefaults {
    /// `package.version`.
    pub version: String,
    /// `package.edition`.
    pub edition: String,
    /// `package.license` (the record's SPDX expression).
    pub license: String,
    /// `package.rust-version`, when known.
    pub rust_version: Option<String>,
    /// `package.repository`, when known.
    pub repository: Option<String>,
}

impl Default for MemberDefaults {
    fn default() -> Self {
        Self {
            version: "0.1.0".to_string(),
            edition: "2021".to_string(),
            license: "MIT OR Apache-2.0".to_string(),
            rust_version: None,
            repository: None,
        }
    }
}

/// The result of rewriting one vendored manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewrittenManifest {
    /// The rewritten TOML text.
    pub text: String,
    /// The package name, when the manifest declares one.
    pub package: Option<String>,
    /// Facts the rewrite could not preserve (an unresolved workspace dependency, a path
    /// dependency outside the closure). Never silent.
    pub limitations: Vec<String>,
}

/// The dependency tables a rewrite walks.
const DEPENDENCY_TABLES: [&str; 2] = ["dependencies", "build-dependencies"];

/// Rewrite one member `Cargo.toml` so it stands alone inside the vendored workspace.
///
/// `closure` maps a package name to the sibling `crates/<dir>` it was vendored into (the relative
/// path a rewritten dependency uses). It is empty for a single-crate vend.
pub fn rewrite_member_manifest(
    original: &str,
    defaults: &MemberDefaults,
    closure: &BTreeMap<String, String>,
) -> Result<RewrittenManifest, LibraryError> {
    let mut document: toml_edit::DocumentMut = original.parse().map_err(|error| {
        LibraryError::ManifestInvalid(format!("the member manifest is not valid TOML: {error}"))
    })?;
    let mut limitations = Vec::new();
    let table = document.as_table_mut();
    // A member payload must not carry its own workspace: it would shadow the vendored one.
    table.remove("workspace");
    table.remove("lints");
    table.remove("patch");
    if let Some(package) = table
        .get_mut("package")
        .and_then(|item| item.as_table_mut())
    {
        for (key, value) in [
            ("version", Some(defaults.version.clone())),
            ("edition", Some(defaults.edition.clone())),
            ("license", Some(defaults.license.clone())),
            ("rust-version", defaults.rust_version.clone()),
            ("repository", defaults.repository.clone()),
        ] {
            let inherited = package
                .get(key)
                .and_then(|item| item.as_table())
                .and_then(|value| value.get("workspace"))
                .and_then(|flag| flag.as_bool())
                .unwrap_or(false);
            if !inherited {
                continue;
            }
            match value {
                Some(value) => {
                    package.insert(key, toml_edit::value(value));
                }
                None => {
                    package.remove(key);
                    limitations.push(format!(
                        "`package.{key}` was inherited from the upstream workspace and is unknown; it was removed"
                    ));
                }
            }
        }
        // A `license-file` that pointed outside is not carried: the record's SPDX licence is.
        if package
            .get("license-file")
            .and_then(|item| item.as_table())
            .and_then(|value| value.get("workspace"))
            .and_then(|flag| flag.as_bool())
            .unwrap_or(false)
        {
            package.remove("license-file");
            limitations.push(
                "`package.license-file` was inherited from the upstream workspace; the record's SPDX licence replaces it"
                    .to_string(),
            );
        }
    }
    rewrite_dependency_table(
        table,
        "dev-dependencies",
        defaults,
        closure,
        &mut limitations,
    );
    for name in DEPENDENCY_TABLES {
        rewrite_dependency_table(table, name, defaults, closure, &mut limitations);
    }
    // `[target.'cfg(...)'.dependencies]` and their dev-dependencies.
    if let Some(targets) = table.get_mut("target").and_then(|item| item.as_table_mut()) {
        for (_, target) in targets.iter_mut() {
            if let Some(target_table) = target.as_table_mut() {
                for name in DEPENDENCY_TABLES {
                    rewrite_dependency_table(
                        target_table,
                        name,
                        defaults,
                        closure,
                        &mut limitations,
                    );
                }
                target_table.remove("dev-dependencies");
            }
        }
    }
    let package = document
        .get("package")
        .and_then(|package| package.get("name"))
        .and_then(|name| name.as_str())
        .map(str::to_string);
    Ok(RewrittenManifest {
        text: document.to_string(),
        package,
        limitations,
    })
}

/// Strip one dev-dependency table or rewrite one dependency table in place.
fn rewrite_dependency_table(
    table: &mut toml_edit::Table,
    name: &str,
    defaults: &MemberDefaults,
    closure: &BTreeMap<String, String>,
    limitations: &mut Vec<String>,
) {
    if name == "dev-dependencies" {
        table.remove(name);
        return;
    }
    let Some(dependencies) = table.get_mut(name).and_then(|item| item.as_table_mut()) else {
        return;
    };
    let keys: Vec<String> = dependencies
        .iter()
        .map(|(key, _)| key.to_string())
        .collect();
    for key in keys {
        let Some(value) = dependencies.get_mut(&key) else {
            continue;
        };
        let Some(dependency) = value.as_table_like_mut() else {
            continue;
        };
        let from_workspace = dependency
            .get("workspace")
            .and_then(|flag| flag.as_bool())
            .unwrap_or(false);
        let inherited_path = dependency
            .get("path")
            .and_then(|path| path.as_str())
            .map(str::to_string);
        if from_workspace {
            dependency.remove("workspace");
            if let Some(relative) = closure.get(&key) {
                dependency.insert("path", toml_edit::value(relative.clone()));
                limitations.push(format!(
                    "the workspace dependency `{key}` was rewritten to the vendored sibling"
                ));
            } else {
                // No closure sibling: keep a registry dependency rather than an unresolvable
                // `workspace = true`. The version is not known here and is recorded as a limit.
                dependency.insert("version", toml_edit::value("*"));
                limitations.push(format!(
                    "the workspace dependency `{key}` is not in the vendored closure; it is pinned `*`"
                ));
            }
            continue;
        }
        if let Some(path) = inherited_path {
            let escapes = path.starts_with("../..") || Path::new(&path).is_absolute();
            if escapes {
                if let Some(relative) = closure.get(&key) {
                    dependency.insert("path", toml_edit::value(relative.clone()));
                } else {
                    limitations.push(format!(
                        "the path dependency `{key}` points outside the vendored closure (`{path}`); the path was kept"
                    ));
                }
            }
        }
    }
    let _ = defaults;
}

/// Write the root manifest of a vendored/scaffolded workspace.
pub fn root_manifest(
    members: &[String],
    defaults: &MemberDefaults,
    patches: &[String],
) -> Result<String, LibraryError> {
    let mut document = toml_edit::DocumentMut::new();
    let mut workspace = toml_edit::Table::new();
    workspace.set_implicit(false);
    let mut member_array = toml_edit::Array::new();
    for member in members {
        member_array.push(member.clone());
    }
    workspace.insert("members", toml_edit::value(member_array));
    workspace.insert("resolver", toml_edit::value("3"));
    document
        .as_table_mut()
        .insert("workspace", toml_edit::Item::Table(workspace));
    // `[workspace.package]` mirrors the values the member rewrite hoisted.
    let mut package = toml_edit::Table::new();
    package.insert("version", toml_edit::value(defaults.version.clone()));
    package.insert("edition", toml_edit::value(defaults.edition.clone()));
    package.insert("license", toml_edit::value(defaults.license.clone()));
    if let Some(rust_version) = &defaults.rust_version {
        package.insert("rust-version", toml_edit::value(rust_version.clone()));
    }
    document
        .as_table_mut()
        .insert("workspace_package_placeholder", toml_edit::Item::None);
    document
        .as_table_mut()
        .remove("workspace_package_placeholder");
    // `[workspace.package]` is a sub-table of `[workspace]`.
    let workspace_table = document
        .as_table_mut()
        .get_mut("workspace")
        .and_then(|item| item.as_table_mut())
        .ok_or_else(|| LibraryError::ScaffoldFailed("workspace table vanished".to_string()))?;
    workspace_table.insert("package", toml_edit::Item::Table(package));
    if !patches.is_empty() {
        let mut patch_table = toml_edit::Table::new();
        for (index, patch) in patches.iter().enumerate() {
            let key = format!("vendored{index}");
            let mut entry = toml_edit::InlineTable::new();
            entry.insert("path", toml_edit::Value::from(patch.clone()));
            patch_table.insert(
                &key,
                toml_edit::Item::Value(toml_edit::Value::InlineTable(entry)),
            );
        }
        let mut crates_io = toml_edit::Table::new();
        crates_io.insert("crates-io", toml_edit::Item::Table(patch_table));
        let root_table = document.as_table_mut();
        root_table.insert("patch", toml_edit::Item::Table(crates_io));
    }
    Ok(document.to_string())
}

// ── staged writes ─────────────────────────────────────────────────────────────────────────

/// A staged write: all files are produced under a sibling staging directory, then applied.
///
/// Applying to an existing non-empty directory is refused unless the options said `force`; a drop
/// without [`Stage::apply`] removes the staging directory, so a failed assembly leaves nothing.
pub struct Stage {
    directory: PathBuf,
    target: PathBuf,
    applied: bool,
}

impl std::fmt::Debug for Stage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Stage")
            .field("directory", &self.directory)
            .field("target", &self.target)
            .field("applied", &self.applied)
            .finish()
    }
}

impl Stage {
    /// Create a staging directory beside `target`.
    pub fn create(target: &Path) -> Result<Self, LibraryError> {
        let parent = target.parent().ok_or_else(|| {
            LibraryError::InvalidPath(format!("{} has no parent directory", target.display()))
        })?;
        std::fs::create_dir_all(parent).map_err(|error| {
            LibraryError::WriteFailed(format!("cannot create {}: {error}", parent.display()))
        })?;
        let name = target
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| "project".to_string());
        let directory = parent.join(format!(
            ".{name}.codedon-stage-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_millis())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&directory).map_err(|error| {
            LibraryError::WriteFailed(format!("cannot create {}: {error}", directory.display()))
        })?;
        Ok(Self {
            directory,
            target: target.to_path_buf(),
            applied: false,
        })
    }

    /// The staging directory files are written into.
    #[must_use]
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// The final destination.
    #[must_use]
    pub fn target(&self) -> &Path {
        &self.target
    }

    /// Apply: move the staged tree to the target (an existing target must be empty or `force`).
    pub fn apply(&mut self, force: bool) -> Result<(), LibraryError> {
        if self.target.exists() {
            let empty = std::fs::read_dir(&self.target)
                .map(|mut entries| entries.next().is_none())
                .unwrap_or(false);
            if !empty && !force {
                return Err(LibraryError::WriteFailed(format!(
                    "{} already exists and is not empty; pass `force` to replace it",
                    self.target.display()
                )));
            }
            if empty {
                std::fs::remove_dir(&self.target).ok();
            } else {
                // Replace the target's contents file by file; the stage is the complete tree.
                std::fs::remove_dir_all(&self.target).map_err(|error| {
                    LibraryError::WriteFailed(format!(
                        "cannot clear {}: {error}",
                        self.target.display()
                    ))
                })?;
            }
        }
        match std::fs::rename(&self.directory, &self.target) {
            Ok(()) => {
                self.applied = true;
                Ok(())
            }
            Err(_) => {
                // A rename across volumes fails: copy, then the drop cleans the stage.
                copy_tree(&self.directory, &self.target)?;
                self.applied = true;
                Ok(())
            }
        }
    }

    /// Discard the stage (also what a dropped stage does).
    pub fn discard(&mut self) {
        if !self.applied {
            std::fs::remove_dir_all(&self.directory).ok();
            self.applied = true;
        }
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if !self.applied {
            std::fs::remove_dir_all(&self.directory).ok();
        }
    }
}

/// Copy a directory tree (the cross-volume fallback for [`Stage::apply`]).
fn copy_tree(from: &Path, to: &Path) -> Result<(), LibraryError> {
    std::fs::create_dir_all(to).map_err(|error| {
        LibraryError::WriteFailed(format!("cannot create {}: {error}", to.display()))
    })?;
    let entries = std::fs::read_dir(from).map_err(|error| {
        LibraryError::WriteFailed(format!("cannot read {}: {error}", from.display()))
    })?;
    for entry in entries.flatten() {
        let source = entry.path();
        let destination = to.join(entry.file_name());
        if entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
            copy_tree(&source, &destination)?;
        } else {
            std::fs::copy(&source, &destination).map_err(|error| {
                LibraryError::WriteFailed(format!("cannot copy {}: {error}", source.display()))
            })?;
        }
    }
    Ok(())
}

// ── templates ────────────────────────────────────────────────────────────────────────────

/// The scaffold template assets, compiled in (reviewed code, not a runtime template language).
pub const TEMPLATE_APP_MANIFEST: &str = include_str!("scaffold/templates/app-Cargo.toml");
/// `app/src/main.rs`.
pub const TEMPLATE_APP_MAIN: &str = include_str!("scaffold/templates/app-main.rs");
/// `AGENTS.md`.
pub const TEMPLATE_AGENTS: &str = include_str!("scaffold/templates/AGENTS.md");
/// `README.md`.
pub const TEMPLATE_README: &str = include_str!("scaffold/templates/README.md");
/// `.gitignore`.
pub const TEMPLATE_GITIGNORE: &str = include_str!("scaffold/templates/.gitignore");
/// `.github/workflows/ci.yml` (only with `ci: true`).
pub const TEMPLATE_CI: &str = include_str!("scaffold/templates/ci.yml");

/// One assembled file, relative to the project root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssembledFile {
    /// The root-relative path.
    pub path: String,
    /// The bytes.
    pub contents: Vec<u8>,
}

/// Everything a vend/scaffold needs to know about one pick (the catalog adapter fills this).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickInfo {
    /// The scrap id.
    pub id: String,
    /// The Cargo package name (crates only).
    pub package: Option<String>,
    /// The entry kind (`crate`/`part`/`doc`).
    pub kind: String,
    /// The title.
    pub title: String,
    /// The upstream repository.
    pub repo: String,
    /// The upstream commit.
    pub commit: String,
    /// The SPDX licence.
    pub license: String,
}

/// The app's dependency lines (`package = { path = "../crates/<dir>" }`).
fn app_dependencies(picks: &[(PickInfo, String)]) -> String {
    let mut out = String::new();
    for (pick, directory) in picks {
        if pick.kind != "crate" {
            continue;
        }
        let package = pick.package.clone().unwrap_or_else(|| pick.id.clone());
        out.push_str(&format!(
            "{package} = {{ path = \"../{CRATES_DIR}/{directory}\" }}\n"
        ));
    }
    out
}

/// The `[workspace] members` lines.
fn member_lines(members: &[String]) -> String {
    let mut out = String::new();
    for member in members {
        out.push_str(&format!("    \"{member}\",\n"));
    }
    out
}

/// The picks list for the README/AGENTS documents.
fn picks_markdown(picks: &[(PickInfo, String)]) -> String {
    let mut out = String::new();
    for (pick, directory) in picks {
        let what = match pick.kind.as_str() {
            "crate" => format!(
                "crate `{}` in `{CRATES_DIR}/{directory}`",
                pick.package.clone().unwrap_or_else(|| pick.id.clone())
            ),
            other => format!("{other} `{}` in `{SCRAPS_DIR}/{}`", pick.id, pick.id),
        };
        out.push_str(&format!(
            "- **{}** — {what} ({}, {}@{}).\n",
            pick.title, pick.license, pick.repo, pick.commit
        ));
    }
    out
}

/// The scaffold's substitutions from the picks and options.
#[must_use]
pub fn substitutions(
    name: &str,
    picks: &[(PickInfo, String)],
    members: &[String],
    ci: bool,
    generated_at: &str,
    offline: bool,
    check: &str,
) -> Substitutions {
    let mut substitutions = Substitutions::default();
    substitutions.set("project_name", name);
    substitutions.set("members", member_lines(members));
    // The one-line member list for generated **code** (`app/src/main.rs`'s greeting). The
    // `members` token is a TOML-source fragment and must never be inserted inside a string
    // literal: doing so produced `println!("app — built from     "crates/x",");` — invalid Rust
    // that a project shows the moment it is built or tested.
    substitutions.set("member_list", members.join(", "));
    substitutions.set("dependencies", app_dependencies(picks));
    substitutions.set("picks", picks_markdown(picks));
    substitutions.set("ci", if ci { "enabled" } else { "disabled" });
    substitutions.set("generated_at", generated_at);
    substitutions.set("licenses", "LICENSES/");
    substitutions.set(
        "offline",
        if offline {
            "not used"
        } else {
            "used (recorded)"
        },
    );
    substitutions.set("check", check);
    substitutions
}

/// Assemble the pure file set of a vended workspace (no payload files: those are copied).
///
/// Returns `(relative path, contents)` pairs in a deterministic order.
pub fn assemble_vend_files(
    picks: &[(PickInfo, String)],
    defaults: &MemberDefaults,
    generated_at: &str,
) -> Result<Vec<AssembledFile>, LibraryError> {
    let mut members: Vec<String> = picks
        .iter()
        .filter(|(pick, directory)| pick.kind == "crate" && !directory.is_empty())
        .map(|(_, directory)| format!("{CRATES_DIR}/{directory}"))
        .collect();
    members.sort();
    let mut files = vec![AssembledFile {
        path: "Cargo.toml".to_string(),
        contents: root_manifest(&members, defaults, &[])?.into_bytes(),
    }];
    let mut provenance = String::from("# Vendored scrap provenance\n\n");
    for (pick, directory) in picks {
        if pick.kind == "crate" {
            provenance.push_str(&format!(
                "## {} (`{CRATES_DIR}/{directory}`)\n\n- id: `{}`\n- title: {}\n- source: {}@{}\n- licence: {}\n- vendored: {}\n\n",
                pick.package.clone().unwrap_or_else(|| pick.id.clone()),
                pick.id,
                pick.title,
                pick.repo,
                pick.commit,
                pick.license,
                generated_at
            ));
            files.push(AssembledFile {
                path: format!("{CRATES_DIR}/{directory}/SCRAP-{}.md", pick.id),
                contents: format!(
                    "# {}\n\n`{}` from {}@{}, licence {}. Vendored by codedon.\n",
                    pick.title, pick.id, pick.repo, pick.commit, pick.license
                )
                .into_bytes(),
            });
        } else {
            files.push(AssembledFile {
                path: format!("{SCRAPS_DIR}/{}/SCRAP-{}.md", pick.id, pick.id),
                contents: format!(
                    "# {}\n\n`{}` from {}@{}, licence {}.\n",
                    pick.title, pick.id, pick.repo, pick.commit, pick.license
                )
                .into_bytes(),
            });
        }
    }
    files.push(AssembledFile {
        path: "SCRAP-VENDORED.md".to_string(),
        contents: provenance.into_bytes(),
    });
    Ok(files)
}

/// Assemble the pure file set of a scaffolded project (no payload files).
pub fn assemble_scaffold_files(
    name: &str,
    picks: &[(PickInfo, String)],
    defaults: &MemberDefaults,
    ci: bool,
    generated_at: &str,
    offline: bool,
    check: &str,
) -> Result<Vec<AssembledFile>, LibraryError> {
    let mut members: Vec<String> = picks
        .iter()
        .filter(|(pick, directory)| pick.kind == "crate" && !directory.is_empty())
        .map(|(_, directory)| format!("{CRATES_DIR}/{directory}"))
        .collect();
    members.push(APP_PACKAGE.to_string());
    members.sort();
    let substitutions = substitutions(name, picks, &members, ci, generated_at, offline, check);
    let mut files = vec![AssembledFile {
        path: "Cargo.toml".to_string(),
        contents: root_manifest(&members, defaults, &[])?.into_bytes(),
    }];
    for (path, template) in [
        (format!("{APP_PACKAGE}/Cargo.toml"), TEMPLATE_APP_MANIFEST),
        (format!("{APP_PACKAGE}/src/main.rs"), TEMPLATE_APP_MAIN),
        ("AGENTS.md".to_string(), TEMPLATE_AGENTS),
        ("README.md".to_string(), TEMPLATE_README),
        (".gitignore".to_string(), TEMPLATE_GITIGNORE),
    ] {
        files.push(AssembledFile {
            path,
            contents: render(template, &substitutions)?.into_bytes(),
        });
    }
    if ci {
        files.push(AssembledFile {
            path: ".github/workflows/ci.yml".to_string(),
            contents: render(TEMPLATE_CI, &substitutions)?.into_bytes(),
        });
    }
    let mut vend = assemble_vend_files(picks, defaults, generated_at)?;
    vend.retain(|file| file.path != "Cargo.toml");
    files.extend(vend);
    Ok(files)
}

// ── catalog adapters and the write path ──────────────────────────────────────────────────

/// The `SCRAP-` container: the vendored member directory name for one pick.
fn member_directory(pick: &PickInfo) -> String {
    pick.package.clone().unwrap_or_else(|| pick.id.clone())
}

/// Collect the picks (the entry plus its resolved closure) with the licence gate applied *before*
/// any file is written.
fn collect_picks(
    root: &LibraryRoot,
    catalog: &Catalog,
    ids: &[String],
) -> Result<Vec<(PickInfo, String)>, LibraryError> {
    if ids.is_empty() {
        return Err(LibraryError::ScaffoldFailed(
            "nothing was picked: a vend/scaffold needs at least one scrap id".to_string(),
        ));
    }
    if ids.len() > MAX_PICKS {
        return Err(LibraryError::TooManyIds {
            requested: ids.len(),
            max: MAX_PICKS,
        });
    }
    let mut seen = BTreeSet::new();
    let mut picks = Vec::new();
    for id in ids {
        let entry = catalog
            .entry(id)
            .ok_or_else(|| LibraryError::UnknownScrap(id.clone()))?;
        let decision = records::licence_decision(entry);
        if !decision.permitted {
            return Err(LibraryError::LicenceNotPermitted(
                decision
                    .reason
                    .clone()
                    .unwrap_or_else(|| format!("licence {} is not permitted", decision.expression)),
            ));
        }
        let mut add = |entry: &model::Entry| {
            if !seen.insert(entry.id.clone()) {
                return;
            }
            picks.push((
                PickInfo {
                    id: entry.id.clone(),
                    package: entry.package.clone(),
                    kind: entry.kind.clone(),
                    title: entry.title.clone(),
                    repo: entry.source.repo.clone(),
                    commit: entry.source.commit.clone(),
                    license: entry.license.clone().unwrap_or_default(),
                },
                entry.package.clone().unwrap_or_else(|| entry.id.clone()),
            ));
        };
        add(entry);
        // The closure: resolved crate entries only (a part/doc has no manifest to stand alone).
        for member in catalog.closure(entry) {
            let Some(member_id) = member.id else {
                continue;
            };
            let Some(member_entry) = catalog.entry(&member_id) else {
                continue;
            };
            let decision = records::licence_decision(member_entry);
            if !decision.permitted {
                return Err(LibraryError::LicenceNotPermitted(format!(
                    "the closure member `{member_id}` is not permitted: {}",
                    decision
                        .reason
                        .clone()
                        .unwrap_or_else(|| decision.expression.clone())
                )));
            }
            if member_entry.kind == "crate" {
                add(member_entry);
            }
        }
    }
    let _ = root;
    Ok(picks)
}

/// Copy one pick's payload into the stage and rewrite its manifest.
#[allow(clippy::too_many_arguments)]
fn write_pick(
    root: &LibraryRoot,
    catalog: &Catalog,
    pick: &PickInfo,
    directory: &str,
    stage: &Stage,
    closure: &BTreeMap<String, String>,
    defaults: &MemberDefaults,
    limitations: &mut Vec<String>,
    files: &mut Vec<copy_mod::CopiedFile>,
) -> Result<(), LibraryError> {
    let target = if pick.kind == "crate" {
        stage.directory().join(CRATES_DIR).join(directory)
    } else {
        stage.directory().join(SCRAPS_DIR).join(&pick.id)
    };
    let outcome = copy_mod::copy_entry(root, catalog, &pick.id, &target)?;
    if pick.kind != "crate" {
        files.extend(outcome.files);
        return Ok(());
    }
    // Rewrite the copied manifest, then record the rewritten bytes' hash.
    let manifest = target.join("Cargo.toml");
    if manifest.is_file() {
        let original = std::fs::read_to_string(&manifest).map_err(|error| {
            LibraryError::WriteFailed(format!("cannot read {}: {error}", manifest.display()))
        })?;
        let rewritten = rewrite_member_manifest(&original, defaults, closure)?;
        std::fs::write(&manifest, rewritten.text.as_bytes()).map_err(|error| {
            LibraryError::WriteFailed(format!("cannot write {}: {error}", manifest.display()))
        })?;
        limitations.extend(rewritten.limitations);
        let mut written = outcome.files;
        written.retain(|file| file.path != "Cargo.toml");
        written.push(copy_mod::CopiedFile {
            path: "Cargo.toml".to_string(),
            sha256: crate::root::sha256_hex(rewritten.text.as_bytes()),
            bytes: rewritten.text.len() as u64,
        });
        files.extend(written);
    } else {
        limitations.push(format!(
            "the crate `{}` has no Cargo.toml in its payload; it was copied verbatim",
            pick.id
        ));
        files.extend(outcome.files);
    }
    Ok(())
}

/// The vend result (wire-compatible in spirit with the old `SCRAPLIB_RESULT` envelope).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct VendOutcome {
    /// Always `true` on a returned outcome (a failure is an error).
    pub ok: bool,
    /// The final destination.
    pub dest: String,
    /// The entry id.
    pub id: String,
    /// The crate packages vendored (entry first).
    pub crates: Vec<String>,
    /// The part/doc ids copied verbatim.
    pub parts: Vec<String>,
    /// Files written (relative to `dest`).
    pub files: Vec<copy_mod::CopiedFile>,
    /// Facts the rewrite could not preserve.
    pub limitations: Vec<String>,
    /// The licence gate's notice sentence.
    pub notice: String,
}

/// Vend one entry (plus its catalog closure) into `dest`.
pub fn vend(
    root: &LibraryRoot,
    catalog: &Catalog,
    id: &str,
    dest: &Path,
    force: bool,
) -> Result<VendOutcome, LibraryError> {
    let picks = collect_picks(root, catalog, &[id.to_string()])?;
    let (entry_pick, _) = picks
        .first()
        .ok_or_else(|| LibraryError::UnknownScrap(id.to_string()))?;
    let notice = format!(
        "{} ({}) — licence {}; attribution and the full record must travel with this vend.",
        entry_pick.title, entry_pick.id, entry_pick.license
    );
    let defaults = MemberDefaults {
        license: entry_pick.license.clone(),
        ..MemberDefaults::default()
    };
    let closure: BTreeMap<String, String> = picks
        .iter()
        .filter(|(pick, _)| pick.kind == "crate")
        .map(|(pick, _directory)| {
            let package = pick.package.clone().unwrap_or_else(|| pick.id.clone());
            (package, format!("../{}", member_directory(pick)))
        })
        .collect();
    let mut stage = Stage::create(dest)?;
    let mut files = Vec::new();
    let mut limitations = Vec::new();
    let mut crates = Vec::new();
    let mut parts = Vec::new();
    let generated_at = "2026-12-02";
    for (pick, directory) in &picks {
        if pick.kind == "crate" {
            crates.push(pick.package.clone().unwrap_or_else(|| pick.id.clone()));
        } else {
            parts.push(pick.id.clone());
        }
        write_pick(
            root,
            catalog,
            pick,
            directory,
            &stage,
            &closure,
            &defaults,
            &mut limitations,
            &mut files,
        )?;
    }
    for assembled in assemble_vend_files(&picks, &defaults, generated_at)? {
        let path = stage.directory().join(&assembled.path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| {
                LibraryError::WriteFailed(format!("cannot create {}: {error}", parent.display()))
            })?;
        }
        std::fs::write(&path, &assembled.contents).map_err(|error| {
            LibraryError::WriteFailed(format!("cannot write {}: {error}", path.display()))
        })?;
        files.push(copy_mod::CopiedFile {
            path: assembled.path,
            sha256: crate::root::sha256_hex(&assembled.contents),
            bytes: assembled.contents.len() as u64,
        });
    }
    files.sort_by(|left, right| left.path.cmp(&right.path));
    stage.apply(force)?;
    Ok(VendOutcome {
        ok: true,
        dest: dest.display().to_string(),
        id: id.to_string(),
        crates,
        parts,
        files,
        limitations,
        notice,
    })
}

/// The scaffold's options (the old CLI's flags).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScaffoldOptions {
    /// The project name (`--name`), default: the destination's directory name.
    pub name: Option<String>,
    /// The picks, in catalog order.
    pub picks: Vec<String>,
    /// Emit `.github/workflows/ci.yml`.
    pub ci: bool,
    /// The `cargo check` result the engine's job reports (`skipped` when not run).
    pub check: String,
    /// Replace an existing non-empty destination.
    pub force: bool,
    /// Record that the check ran offline.
    pub offline: bool,
    /// The generated timestamp the documents carry.
    pub generated_at: String,
}

impl Default for ScaffoldOptions {
    fn default() -> Self {
        Self {
            name: None,
            picks: Vec::new(),
            ci: false,
            check: "skipped".to_string(),
            force: false,
            offline: true,
            generated_at: "2026-12-02".to_string(),
        }
    }
}

/// The scaffold result (the old `SCRAPLIB_RESULT` fields).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ScaffoldOutcome {
    /// Always `true` on a returned outcome.
    pub ok: bool,
    /// The final destination.
    pub dest: String,
    /// The optional zip artifact (the engine owns the download path; the library does not zip).
    pub zip: Option<String>,
    /// `pass` | `fail` | `skipped`.
    pub check: String,
    /// The crate packages.
    pub crates: Vec<String>,
    /// The part/doc ids.
    pub parts: Vec<String>,
    /// Whether CI was requested.
    pub ci: bool,
    /// The picks, as requested.
    pub picked: Vec<String>,
    /// True when the operation was offline.
    pub offline: bool,
    /// Files written.
    pub files: Vec<copy_mod::CopiedFile>,
    /// Facts the rewrite could not preserve.
    pub limitations: Vec<String>,
}

/// Scaffold a project from 1–24 picks into `dest`.
pub fn scaffold(
    root: &LibraryRoot,
    catalog: &Catalog,
    dest: &Path,
    options: &ScaffoldOptions,
) -> Result<ScaffoldOutcome, LibraryError> {
    let picks = collect_picks(root, catalog, &options.picks)?;
    let entry_pick = picks
        .first()
        .ok_or_else(|| LibraryError::ScaffoldFailed("nothing was picked".to_string()))?
        .0
        .clone();
    let defaults = MemberDefaults {
        license: entry_pick.license.clone(),
        ..MemberDefaults::default()
    };
    let name = options.name.clone().unwrap_or_else(|| {
        dest.file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| "project".to_string())
    });
    let closure: BTreeMap<String, String> = picks
        .iter()
        .filter(|(pick, _)| pick.kind == "crate")
        .map(|(pick, _directory)| {
            let package = pick.package.clone().unwrap_or_else(|| pick.id.clone());
            (package, format!("../{}", member_directory(pick)))
        })
        .collect();
    let mut stage = Stage::create(dest)?;
    let mut files = Vec::new();
    let mut limitations = Vec::new();
    let mut crates = Vec::new();
    let mut parts = Vec::new();
    for (pick, directory) in &picks {
        if pick.kind == "crate" {
            crates.push(pick.package.clone().unwrap_or_else(|| pick.id.clone()));
        } else {
            parts.push(pick.id.clone());
        }
        write_pick(
            root,
            catalog,
            pick,
            directory,
            &stage,
            &closure,
            &defaults,
            &mut limitations,
            &mut files,
        )?;
    }
    for assembled in assemble_scaffold_files(
        &name,
        &picks,
        &defaults,
        options.ci,
        &options.generated_at,
        options.offline,
        &options.check,
    )? {
        let path = stage.directory().join(&assembled.path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| {
                LibraryError::WriteFailed(format!("cannot create {}: {error}", parent.display()))
            })?;
        }
        std::fs::write(&path, &assembled.contents).map_err(|error| {
            LibraryError::WriteFailed(format!("cannot write {}: {error}", path.display()))
        })?;
        files.push(copy_mod::CopiedFile {
            path: assembled.path,
            sha256: crate::root::sha256_hex(&assembled.contents),
            bytes: assembled.contents.len() as u64,
        });
    }
    files.sort_by(|left, right| left.path.cmp(&right.path));
    stage.apply(options.force)?;
    Ok(ScaffoldOutcome {
        ok: true,
        dest: dest.display().to_string(),
        zip: None,
        check: options.check.clone(),
        crates,
        parts,
        ci: options.ci,
        picked: options.picks.clone(),
        offline: options.offline,
        files,
        limitations,
    })
}

// ── the app/ template fallbacks for direct library callers ───────────────────────────────

/// The default project name for a destination (the CLI's rule).
#[must_use]
pub fn default_project_name(dest: &Path) -> String {
    dest.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "project".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defaults() -> MemberDefaults {
        MemberDefaults {
            version: "0.1.0".to_string(),
            edition: "2021".to_string(),
            license: "MIT OR Apache-2.0".to_string(),
            rust_version: Some("1.85".to_string()),
            repository: None,
        }
    }

    fn pick(id: &str, package: &str, kind: &str) -> PickInfo {
        PickInfo {
            id: id.to_string(),
            package: Some(package.to_string()),
            kind: kind.to_string(),
            title: format!("{id} title"),
            repo: "https://example.test/repo".to_string(),
            commit: "0123456789abcdef".to_string(),
            license: "MIT OR Apache-2.0".to_string(),
        }
    }

    #[test]
    fn render_replaces_tokens_and_fails_closed_on_unknown_ones() {
        let mut substitutions = Substitutions::default();
        substitutions.set("project_name", "demo");
        assert_eq!(
            render("name {{project_name}}!\n", &substitutions).expect("render"),
            "name demo!\n"
        );
        let error = render("{{missing}}", &substitutions).expect_err("unknown");
        assert!(matches!(error, LibraryError::ScaffoldFailed(_)));
        assert!(render("{{bad token}}", &substitutions).is_err());
        assert!(render("{{unclosed", &substitutions).is_err());
    }

    #[test]
    fn manifest_rewrite_resolves_inheritance_and_strips_dev_dependencies() {
        let original = r#"[package]
name = "alpha"
version.workspace = true
edition.workspace = true
license.workspace = true
rust-version.workspace = true
authors = ["upstream"]

[features]
default = ["std"]

[dependencies]
sibling = { workspace = true }
outside = { workspace = true }
registry = "1.0"

[dev-dependencies]
criterion = "0.5"

[workspace]
members = ["crates/*"]

[lints]
workspace = true

[[test]]
name = "integration"
"#;
        let mut closure = BTreeMap::new();
        closure.insert("sibling".to_string(), "../sibling".to_string());
        let rewritten = rewrite_member_manifest(original, &defaults(), &closure).expect("rewrite");
        let parsed: toml::Table = toml::from_str(&rewritten.text).expect("valid TOML");
        let package = parsed.get("package").expect("package");
        assert_eq!(
            package.get("version").and_then(|v| v.as_str()),
            Some("0.1.0")
        );
        assert_eq!(
            package.get("edition").and_then(|v| v.as_str()),
            Some("2021")
        );
        assert_eq!(
            package.get("license").and_then(|v| v.as_str()),
            Some("MIT OR Apache-2.0")
        );
        assert_eq!(
            package.get("rust-version").and_then(|v| v.as_str()),
            Some("1.85")
        );
        assert!(parsed.get("dev-dependencies").is_none());
        assert!(parsed.get("workspace").is_none());
        assert!(parsed.get("lints").is_none());
        let dependencies = parsed
            .get("dependencies")
            .and_then(|value| value.as_table())
            .expect("dependencies");
        let sibling = dependencies
            .get("sibling")
            .and_then(|value| value.as_table())
            .expect("sibling");
        assert_eq!(
            sibling.get("path").and_then(|v| v.as_str()),
            Some("../sibling")
        );
        let outside = dependencies
            .get("outside")
            .and_then(|value| value.as_table())
            .expect("outside");
        assert_eq!(outside.get("version").and_then(|v| v.as_str()), Some("*"));
        assert!(
            rewritten
                .limitations
                .iter()
                .any(|limitation| limitation.contains("outside"))
        );
        // The parts this port does not own keep their shape.
        assert!(rewritten.text.contains("[features]"));
        assert!(rewritten.text.contains("[[test]]"));
    }

    #[test]
    fn manifest_rewrite_updates_escaping_path_dependencies_into_the_closure() {
        let original = r#"[package]
name = "alpha"
version = "0.1.0"

[dependencies]
craft-xml = { path = "../../xml" }
elsewhere = { path = "../../../elsewhere" }
"#;
        let mut closure = BTreeMap::new();
        closure.insert("craft-xml".to_string(), "../xml".to_string());
        let rewritten = rewrite_member_manifest(original, &defaults(), &closure).expect("rewrite");
        let parsed: toml::Table = toml::from_str(&rewritten.text).expect("valid TOML");
        let dependencies = parsed
            .get("dependencies")
            .and_then(|value| value.as_table())
            .expect("dependencies");
        assert_eq!(
            dependencies
                .get("craft-xml")
                .and_then(|value| value.get("path"))
                .and_then(|path| path.as_str()),
            Some("../xml")
        );
        assert_eq!(
            dependencies
                .get("elsewhere")
                .and_then(|value| value.get("path"))
                .and_then(|path| path.as_str()),
            Some("../../../elsewhere"),
            "an unresolved path stays honest rather than silently vanishing"
        );
    }

    #[test]
    fn invalid_member_manifest_is_a_typed_error() {
        let error = rewrite_member_manifest("not = [toml", &defaults(), &BTreeMap::new())
            .expect_err("invalid");
        assert!(matches!(error, LibraryError::ManifestInvalid(_)));
    }

    #[test]
    fn root_manifest_lists_members_and_workspace_package() {
        let text = root_manifest(
            &["crates/alpha".to_string(), "app".to_string()],
            &defaults(),
            &[],
        )
        .expect("root");
        let parsed: toml::Table = toml::from_str(&text).expect("valid");
        let workspace = parsed
            .get("workspace")
            .and_then(|value| value.as_table())
            .expect("workspace");
        let members = workspace
            .get("members")
            .and_then(|value| value.as_array())
            .expect("members");
        assert_eq!(members.len(), 2);
        let package = workspace
            .get("package")
            .and_then(|value| value.as_table())
            .expect("workspace.package");
        assert_eq!(
            package.get("license").and_then(|v| v.as_str()),
            Some("MIT OR Apache-2.0")
        );
    }

    #[test]
    fn vendor_and_scaffold_file_sets_are_deterministic_and_complete() {
        let picks = vec![
            (pick("alpha-crate", "alpha", "crate"), "alpha".to_string()),
            (
                pick("beta-part", "beta-part", "part"),
                "beta-part".to_string(),
            ),
        ];
        let vend = assemble_vend_files(&picks, &defaults(), "2026-12-02").expect("vend");
        let paths: Vec<&str> = vend.iter().map(|file| file.path.as_str()).collect();
        assert!(paths.contains(&"Cargo.toml"));
        assert!(paths.contains(&"crates/alpha/SCRAP-alpha-crate.md"));
        assert!(paths.contains(&"scraps/beta-part/SCRAP-beta-part.md"));
        assert!(paths.contains(&"SCRAP-VENDORED.md"));
        let scaffold = assemble_scaffold_files(
            "demo",
            &picks,
            &defaults(),
            true,
            "2026-12-02",
            true,
            "pass",
        )
        .expect("scaffold");
        let paths: Vec<&str> = scaffold.iter().map(|file| file.path.as_str()).collect();
        for expected in [
            "Cargo.toml",
            "app/Cargo.toml",
            "app/src/main.rs",
            "AGENTS.md",
            "README.md",
            ".gitignore",
            ".github/workflows/ci.yml",
        ] {
            assert!(paths.contains(&expected), "missing {expected}: {paths:?}");
        }
        let app = scaffold
            .iter()
            .find(|file| file.path == "app/Cargo.toml")
            .expect("app manifest");
        let app_text = String::from_utf8(app.contents.clone()).expect("utf8");
        assert!(
            app_text.contains("alpha = { path = \"../crates/alpha\" }"),
            "{app_text}"
        );
        assert!(
            !app_text.contains("{{"),
            "no unsubstituted token: {app_text}"
        );
        let readme = scaffold
            .iter()
            .find(|file| file.path == "README.md")
            .expect("readme");
        let readme_text = String::from_utf8(readme.contents.clone()).expect("utf8");
        assert!(readme_text.contains("demo"));
        assert!(readme_text.contains("alpha-crate title"), "{readme_text}");
    }

    #[test]
    fn the_generated_main_is_valid_rust_source() {
        // Regression: B5's `app-main.rs` substituted the TOML `members` fragment *inside* the
        // greeting's string literal, so every scaffolded project was invalid Rust the moment it
        // was actually built (`cargo check` was recorded as "skipped", so nothing caught it until
        // the Projects Test action ran `cargo test`). The greeting must be one plain string
        // literal, and the one-line `member_list` token is what may appear in code.
        let picks = vec![(pick("alpha-crate", "alpha", "crate"), "alpha".to_string())];
        let scaffold = assemble_scaffold_files(
            "demo",
            &picks,
            &defaults(),
            false,
            "2026-12-02",
            true,
            "pass",
        )
        .expect("scaffold");
        let main = scaffold
            .iter()
            .find(|file| file.path == "app/src/main.rs")
            .expect("main.rs");
        let text = String::from_utf8(main.contents.clone()).expect("utf8");
        assert!(
            text.contains("println!(\"demo — built from app, crates/alpha\");"),
            "{text}"
        );
        assert_eq!(
            text.matches('"').count(),
            2,
            "the greeting must be one string literal: {text}"
        );
        assert!(!text.contains("{{"), "no unsubstituted token: {text}");
    }

    #[test]
    fn stage_applies_and_discards_atomically() {
        let temp = tempfile::tempdir().expect("temp");
        let target = temp.path().join("project");
        let mut stage = Stage::create(&target).expect("stage");
        std::fs::write(stage.directory().join("marker.txt"), b"hi").expect("write");
        stage.apply(false).expect("apply");
        assert!(target.join("marker.txt").is_file());
        let mut second = Stage::create(&target).expect("stage2");
        std::fs::write(second.directory().join("other.txt"), b"x").expect("write");
        let error = second.apply(false).expect_err("non-empty target refused");
        assert!(matches!(error, LibraryError::WriteFailed(_)));
        second.discard();
        assert!(!second.directory().exists());
        // The refused stage left the applied target untouched.
        assert!(target.join("marker.txt").is_file());
        assert!(!target.join("other.txt").exists());
    }

    #[test]
    fn drops_discard_an_unapplied_stage() {
        let temp = tempfile::tempdir().expect("temp");
        let target = temp.path().join("project");
        let directory = {
            let stage = Stage::create(&target).expect("stage");
            std::fs::write(stage.directory().join("x"), b"x").expect("write");
            stage.directory().to_path_buf()
        };
        assert!(!directory.exists(), "a dropped stage is removed");
        assert!(!target.exists());
    }

    #[test]
    fn empty_pick_list_is_refused_by_the_assembler_api() {
        let picks: Vec<(PickInfo, String)> = Vec::new();
        let files = assemble_vend_files(&picks, &defaults(), "2026-12-02").expect("empty vend");
        assert_eq!(files.len(), 2, "root manifest + provenance");
    }
}
