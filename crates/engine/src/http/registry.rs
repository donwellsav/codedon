//! The registry persistence seam: `codedon-core` emits commands, the engine persists them.
//!
//! Core may not depend on `codedon-storage` (the DAG gate's `codedon-core → codedon-model` rule),
//! so a mutating route receives `Vec<RegistryCommand>` from core and this module performs the 1:1
//! mapping onto the step-4 `Write` API:
//!
//! - `UpsertWorkspace` → `Write::UpsertWorkspace` (coalesced `State`, 250 ms);
//! - `SetWorkspaceTrust` → `Write::SetWorkspaceTrust` **Tier-0** (durable before the response) plus
//!   an `audit_log` row (`workspace_trusted`), because a trust grant is audit-worthy (research
//!   §10.3 / step-4 §6).
//!
//! Failure semantics follow step 4: a writer error flips storage to degraded (surfaced by health /
//! `doctor`) and the pending ack fails; it does **not** roll back the in-memory registry, because
//! the process is not a transactional participant twice over. On restart the database is truth, and
//! an operation whose ack failed is simply absent.

use std::time::{SystemTime, UNIX_EPOCH};

use codedon_core::{CoreError, RegistryCommand, WorkspaceRecord, WorkspaceTrustRecord};
use codedon_model::Timestamp;
use codedon_storage::{AuditRecord, Write};

use crate::http::AppState;

/// Persist registry commands. Best-effort by design: a storage failure is logged (storage is
/// degraded) and the request still succeeds against the in-memory registry, which is the honest
/// behaviour the step-4 design chose.
pub async fn persist_registry(state: &AppState, commands: Vec<RegistryCommand>) {
    let Some(writer) = &state.writer else {
        return;
    };
    for command in commands {
        match command {
            RegistryCommand::UpsertWorkspace(record) => {
                if let Err(error) = writer.queue(Write::UpsertWorkspace(map_workspace(&record))) {
                    log_storage_error("upsert_workspace", error);
                }
            }
            RegistryCommand::SetWorkspaceTrust(record) => {
                let workspace = record.workspace_id.clone();
                match writer
                    .execute(Write::SetWorkspaceTrust(map_trust(&record)))
                    .await
                {
                    Ok(_) => {
                        let audit = AuditRecord {
                            at: record.trusted_at,
                            kind: "workspace_trusted".to_string(),
                            detail: Some(serde_json::json!({"workspace": workspace.as_str()})),
                            session_id: None,
                        };
                        if let Err(error) = writer.execute(Write::AppendAudit(audit)).await {
                            log_storage_error("audit_workspace_trusted", error);
                        }
                    }
                    Err(error) => log_storage_error("set_workspace_trust", error),
                }
            }
        }
    }
}

/// Map core's mirror to the storage row (field-for-field; the types are deliberately identical).
fn map_workspace(record: &WorkspaceRecord) -> codedon_storage::WorkspaceRecord {
    codedon_storage::WorkspaceRecord {
        id: record.id.clone(),
        name: record.name.clone(),
        root: record.root.clone(),
        created_at: record.created_at,
        last_opened_at: record.last_opened_at,
    }
}

fn map_trust(record: &WorkspaceTrustRecord) -> codedon_storage::WorkspaceTrustRecord {
    codedon_storage::WorkspaceTrustRecord {
        workspace_id: record.workspace_id.clone(),
        trusted_at: record.trusted_at,
        note: record.note.clone(),
    }
}

fn log_storage_error(operation: &str, error: codedon_storage::StorageError) {
    tracing::warn!(
        security = "storage_write_failed",
        code = error.code(),
        error = %error,
        operation,
        "registry.persist_failed"
    );
}

/// The current instant as a wire timestamp (for responses that carry a `closed_at`).
pub fn now_timestamp() -> Result<Timestamp, CoreError> {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| CoreError::Clock {
            source: codedon_model::TimestampError::OutOfRange,
        })?;
    let millis = i64::try_from(elapsed.as_millis()).map_err(|_| CoreError::Clock {
        source: codedon_model::TimestampError::OutOfRange,
    })?;
    Timestamp::from_unix_millis(millis).map_err(|source| CoreError::Clock { source })
}
