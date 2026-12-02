//! Workspace summary types.
//!
//! A workspace is a **registration of a real folder**, never a copy. The full registry
//! (trust, settings overrides, recent files, leases) belongs to `codedon-core`; the model
//! owns the summary shape every list/get response carries.

use serde::{Deserialize, Serialize};

use crate::id::WorkspaceId;
use crate::path::{AbsolutePath, FileUri};
use crate::time::Timestamp;

/// The root folder of a workspace.
///
/// A newtype so "the root" cannot be confused with any other absolute path, and so the display
/// and URI forms are always derived from the same canonical path.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WorkspaceRoot {
    /// The absolute folder path.
    pub path: AbsolutePath,
}

impl WorkspaceRoot {
    /// Build a root from a validated absolute path.
    #[must_use]
    pub fn new(path: AbsolutePath) -> Self {
        Self { path }
    }

    /// Parse a root path in the host's dialect.
    pub fn parse(input: &str) -> Result<Self, crate::path::PathError> {
        Ok(Self::new(AbsolutePath::parse_host(input)?))
    }

    /// The absolute path.
    #[must_use]
    pub fn path(&self) -> &AbsolutePath {
        &self.path
    }

    /// The `file:` URI for the folder.
    #[must_use]
    pub fn uri(&self) -> FileUri {
        self.path.to_file_uri()
    }

    /// The native display form (`C:\Users\dev\project`, `/home/dev/project`).
    #[must_use]
    pub fn display(&self) -> String {
        self.path.to_string()
    }
}

/// One registered workspace, as the UI lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    /// Stable registration id.
    pub id: WorkspaceId,
    /// Human name (defaults to the folder name; max 80 characters, enforced by core).
    pub name: String,
    /// The folder this workspace points at.
    pub root: WorkspaceRoot,
    /// Whether the user has trusted this folder (required before writes/jobs).
    pub trusted: bool,
    /// When the registration was created.
    pub created_at: Timestamp,
    /// When it was last opened, if it has been.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_opened_at: Option<Timestamp>,
}

impl Workspace {
    /// Build a workspace summary.
    #[must_use]
    pub fn new(
        id: WorkspaceId,
        name: impl Into<String>,
        root: WorkspaceRoot,
        trusted: bool,
        created_at: Timestamp,
    ) -> Self {
        Self {
            id,
            name: name.into(),
            root,
            trusted,
            created_at,
            last_opened_at: None,
        }
    }

    /// Mark the workspace as opened at `timestamp`.
    #[must_use]
    pub fn opened_at(mut self, timestamp: Timestamp) -> Self {
        self.last_opened_at = Some(timestamp);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::{Workspace, WorkspaceRoot};
    use crate::id::WorkspaceId;
    use crate::path::AbsolutePath;
    use crate::time::Timestamp;

    #[test]
    fn root_exposes_path_uri_and_display_forms() {
        let root = WorkspaceRoot::parse(r"C:\Users\Dev\project").expect("root");
        assert_eq!(root.path().as_str(), "C:/Users/Dev/project");
        assert_eq!(root.display(), r"C:\Users\Dev\project");
        assert_eq!(root.uri().to_uri_string(), "file:///C:/Users/Dev/project");
    }

    #[test]
    fn workspace_serde_round_trips_and_omits_absent_fields() {
        let workspace = Workspace::new(
            WorkspaceId::parse("ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("id"),
            "project",
            WorkspaceRoot::new(AbsolutePath::parse("/srv/project").expect("path")),
            true,
            Timestamp::parse("2026-12-02T11:41:42.000Z").expect("time"),
        );
        let json = serde_json::to_string(&workspace).expect("serialise");
        assert!(!json.contains("last_opened_at"));
        let parsed: Workspace = serde_json::from_str(&json).expect("deserialise");
        assert_eq!(parsed, workspace);

        let opened =
            workspace.opened_at(Timestamp::parse("2026-12-02T11:42:00.000Z").expect("time"));
        let json = serde_json::to_string(&opened).expect("serialise");
        assert!(json.contains("last_opened_at"));
        assert_eq!(
            serde_json::from_str::<Workspace>(&json).expect("deserialise"),
            opened
        );
    }
}
