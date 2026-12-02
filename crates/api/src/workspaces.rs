//! `/v1/workspaces` — list, get, create, open and close.
//!
//! A workspace is a registration of a real folder (the model's [`codedon_model::Workspace`]),
//! never a copy. The routes are REST-shaped rather than the old engine's `{action}` segment:
//!
//! | route | body | response |
//! | --- | --- | --- |
//! | `GET /v1/workspaces` | — | [`WorkspaceListResponse`] |
//! | `POST /v1/workspaces` | [`CreateWorkspaceRequest`] | [`WorkspaceResponse`] (201) |
//! | `GET /v1/workspaces/{id}` | — | [`WorkspaceResponse`] |
//! | `POST /v1/workspaces/{id}/open` | — | [`WorkspaceOpenResponse`] |
//! | `POST /v1/workspaces/{id}/close` | — | [`WorkspaceCloseResponse`] |
//!
//! `open`/`close` are session-scoped: closing forgets the *open* state, never the registration.
//! `created_at` is immutable; `last_opened_at` is the only field `open` changes.

use serde::{Deserialize, Serialize};

use codedon_model::{AbsolutePath, Timestamp, Workspace, WorkspaceId};

/// `GET /v1/workspaces` — every registration, most recently opened first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceListResponse {
    /// The registrations (empty when none exist — never `null`).
    pub workspaces: Vec<Workspace>,
}

/// `POST /v1/workspaces` — register a folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateWorkspaceRequest {
    /// The folder to register. Typed as an absolute path so a relative or syntactically
    /// invalid path is rejected at the contract boundary.
    pub path: AbsolutePath,
    /// Display name; defaults to the folder name (max 80 characters, enforced by core).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Whether the user trusted the folder at creation (writes/jobs need trust).
    #[serde(default)]
    pub trust: bool,
}

impl CreateWorkspaceRequest {
    /// Build a create request for a path.
    #[must_use]
    pub fn new(path: AbsolutePath) -> Self {
        Self {
            path,
            name: None,
            trust: false,
        }
    }
}

/// `GET /v1/workspaces/{id}`, `POST /v1/workspaces`, `POST /v1/workspaces/{id}/open` —
/// a single workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceResponse {
    /// The workspace.
    pub workspace: Workspace,
}

impl WorkspaceResponse {
    /// Wrap a workspace.
    #[must_use]
    pub fn new(workspace: Workspace) -> Self {
        Self { workspace }
    }
}

/// `POST /v1/workspaces/{id}/open` — the workspace plus the open timestamp.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceOpenResponse {
    /// The workspace, with `last_opened_at` set.
    pub workspace: Workspace,
    /// When this open happened.
    pub opened_at: Timestamp,
}

/// `POST /v1/workspaces/{id}/close` — closing forgets open state, not the registration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceCloseResponse {
    /// The workspace that was closed.
    pub id: WorkspaceId,
    /// When it was closed.
    pub closed_at: Timestamp,
}

#[cfg(test)]
mod tests {
    use super::{
        CreateWorkspaceRequest, WorkspaceCloseResponse, WorkspaceListResponse,
        WorkspaceOpenResponse, WorkspaceResponse,
    };
    use codedon_model::{AbsolutePath, Timestamp, Workspace, WorkspaceId, WorkspaceRoot};

    fn workspace() -> Workspace {
        Workspace::new(
            WorkspaceId::parse("ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("id"),
            "project",
            WorkspaceRoot::new(AbsolutePath::parse(r"C:\Users\Dev\project").expect("path")),
            true,
            Timestamp::parse("2026-12-02T11:41:42.000Z").expect("time"),
        )
    }

    #[test]
    fn create_request_round_trips_and_defaults_are_explicit() {
        let request = CreateWorkspaceRequest::new(
            AbsolutePath::parse(r"C:\Users\Dev\project").expect("path"),
        );
        let json = serde_json::to_string(&request).expect("json");
        assert_eq!(json, "{\"path\":\"C:/Users/Dev/project\",\"trust\":false}");
        assert_eq!(
            serde_json::from_str::<CreateWorkspaceRequest>(&json).expect("parse"),
            request
        );
        assert!(serde_json::from_str::<CreateWorkspaceRequest>("{\"path\":\"relative\"}").is_err());
    }

    #[test]
    fn responses_round_trip() {
        let workspace = workspace();
        for json in [
            serde_json::to_string(&WorkspaceListResponse {
                workspaces: vec![workspace.clone()],
            })
            .expect("json"),
            serde_json::to_string(&WorkspaceResponse::new(workspace.clone())).expect("json"),
            serde_json::to_string(&WorkspaceOpenResponse {
                workspace: workspace
                    .clone()
                    .opened_at(Timestamp::parse("2026-12-02T11:42:00.000Z").expect("time")),
                opened_at: Timestamp::parse("2026-12-02T11:42:00.000Z").expect("time"),
            })
            .expect("json"),
            serde_json::to_string(&WorkspaceCloseResponse {
                id: workspace.id.clone(),
                closed_at: Timestamp::parse("2026-12-02T11:43:00.000Z").expect("time"),
            })
            .expect("json"),
        ] {
            assert!(serde_json::from_str::<serde_json::Value>(&json).is_ok());
        }
    }
}
