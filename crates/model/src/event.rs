//! Events: the envelope and the typed payload vocabulary.
//!
//! The wire shape is stable and deliberately flat:
//!
//! ```json
//! {
//!   "id": "evt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
//!   "seq": 42,
//!   "type": "file.changed",
//!   "workspace": "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
//!   "ts": "2026-12-02T11:41:42.123Z",
//!   "payload": { "workspace": "ws-…", "path": "src/main.rs", "kind": "file" }
//! }
//! ```
//!
//! `type` is the only discriminator; `payload` is the typed body that belongs to it. The
//! invariant (the payload family matches the event type family) is enforced on construction
//! *and* on deserialization, and **an unknown `type` is a hard error**: a client must never
//! guess what a new event means, so this is fail-closed until the contract revision announces
//! the new type.
//!
//! `seq` is the monotonic sequence number of the stream the event belongs to (the SSE
//! `Last-Event-ID`/replay cursor); `id` is the globally unique id of the event itself. They are
//! different on purpose: replay resumes by sequence, logs deduplicate by id.

use serde::de::Error as _;
use serde::ser::SerializeStruct;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::file::{FileDigest, FileKind};
use crate::id::{EventId, JobId, SessionId, WorkspaceId};
use crate::job::JobPhase;
use crate::path::RootRelativePath;
use crate::time::Timestamp;

/// The closed set of event types the v1 contract defines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EventType {
    /// A workspace was registered.
    WorkspaceCreated,
    /// A workspace was opened.
    WorkspaceOpened,
    /// A workspace was closed.
    WorkspaceClosed,
    /// A file appeared.
    FileCreated,
    /// A file's content changed.
    FileChanged,
    /// A file was deleted.
    FileDeleted,
    /// A file or directory was renamed.
    FileRenamed,
    /// A job was accepted.
    JobQueued,
    /// A job started running.
    JobStarted,
    /// A job finished successfully.
    JobFinished,
    /// A job failed.
    JobFailed,
    /// An agent session started.
    AgentStarted,
    /// An agent emitted a transcript event.
    AgentEvent,
    /// An agent session finished.
    AgentFinished,
}

/// The payload family an event type belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EventFamily {
    /// `workspace.*`
    Workspace,
    /// `file.*`
    File,
    /// `job.*`
    Job,
    /// `agent.*`
    Agent,
}

impl EventFamily {
    /// The family name used in messages.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Workspace => "workspace",
            Self::File => "file",
            Self::Job => "job",
            Self::Agent => "agent",
        }
    }
}

impl EventType {
    /// The wire string (`file.changed`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WorkspaceCreated => "workspace.created",
            Self::WorkspaceOpened => "workspace.opened",
            Self::WorkspaceClosed => "workspace.closed",
            Self::FileCreated => "file.created",
            Self::FileChanged => "file.changed",
            Self::FileDeleted => "file.deleted",
            Self::FileRenamed => "file.renamed",
            Self::JobQueued => "job.queued",
            Self::JobStarted => "job.started",
            Self::JobFinished => "job.finished",
            Self::JobFailed => "job.failed",
            Self::AgentStarted => "agent.started",
            Self::AgentEvent => "agent.event",
            Self::AgentFinished => "agent.finished",
        }
    }

    /// The family this type's payload must belong to.
    #[must_use]
    pub const fn family(self) -> EventFamily {
        match self {
            Self::WorkspaceCreated | Self::WorkspaceOpened | Self::WorkspaceClosed => {
                EventFamily::Workspace
            }
            Self::FileCreated | Self::FileChanged | Self::FileDeleted | Self::FileRenamed => {
                EventFamily::File
            }
            Self::JobQueued | Self::JobStarted | Self::JobFinished | Self::JobFailed => {
                EventFamily::Job
            }
            Self::AgentStarted | Self::AgentEvent | Self::AgentFinished => EventFamily::Agent,
        }
    }

    /// Parse a wire string. Unknown types fail closed.
    pub fn parse(text: &str) -> Result<Self, EventError> {
        match text {
            "workspace.created" => Ok(Self::WorkspaceCreated),
            "workspace.opened" => Ok(Self::WorkspaceOpened),
            "workspace.closed" => Ok(Self::WorkspaceClosed),
            "file.created" => Ok(Self::FileCreated),
            "file.changed" => Ok(Self::FileChanged),
            "file.deleted" => Ok(Self::FileDeleted),
            "file.renamed" => Ok(Self::FileRenamed),
            "job.queued" => Ok(Self::JobQueued),
            "job.started" => Ok(Self::JobStarted),
            "job.finished" => Ok(Self::JobFinished),
            "job.failed" => Ok(Self::JobFailed),
            "agent.started" => Ok(Self::AgentStarted),
            "agent.event" => Ok(Self::AgentEvent),
            "agent.finished" => Ok(Self::AgentFinished),
            other => Err(EventError::UnknownType {
                event_type: other.to_string(),
            }),
        }
    }

    /// Every defined event type, in wire order. Used by the contract golden set and by the
    /// query-filter parser.
    #[must_use]
    pub const fn all() -> &'static [EventType] {
        &[
            Self::WorkspaceCreated,
            Self::WorkspaceOpened,
            Self::WorkspaceClosed,
            Self::FileCreated,
            Self::FileChanged,
            Self::FileDeleted,
            Self::FileRenamed,
            Self::JobQueued,
            Self::JobStarted,
            Self::JobFinished,
            Self::JobFailed,
            Self::AgentStarted,
            Self::AgentEvent,
            Self::AgentFinished,
        ]
    }
}

impl std::fmt::Display for EventType {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl std::str::FromStr for EventType {
    type Err = EventError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

impl Serialize for EventType {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for EventType {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = <String as Deserialize>::deserialize(deserializer)?;
        Self::parse(&raw).map_err(D::Error::custom)
    }
}

/// Why an event is not valid.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EventError {
    /// The event type is not in the v1 vocabulary.
    #[error("unknown event type {event_type:?}")]
    UnknownType {
        /// The unknown wire string.
        event_type: String,
    },
    /// The payload belongs to a different event family than the type.
    #[error("a `{event_type}` event needs a {expected} payload, not a {actual} payload")]
    WrongFamily {
        /// The event type being constructed.
        event_type: &'static str,
        /// The family the type requires.
        expected: &'static str,
        /// The family the payload has.
        actual: &'static str,
    },
    /// The payload body is malformed.
    #[error("malformed payload for `{event_type}`: {message}")]
    Payload {
        /// The event type the payload was assigned to.
        event_type: String,
        /// The serializer's message.
        message: String,
    },
}

/// Payload of a `workspace.*` event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceEventPayload {
    /// The workspace the event is about.
    pub workspace: WorkspaceId,
    /// The workspace's display name at the time of the event.
    pub name: String,
}

/// Payload of a `file.*` event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileEventPayload {
    /// The workspace the file belongs to.
    pub workspace: WorkspaceId,
    /// The file's path relative to the workspace root.
    pub path: RootRelativePath,
    /// What the entry is.
    pub kind: FileKind,
    /// Content digest after the change, when the engine computed one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<FileDigest>,
    /// Previous path, for `file.renamed` only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_path: Option<RootRelativePath>,
}

/// Payload of a `job.*` event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobEventPayload {
    /// The job.
    pub job: JobId,
    /// The workspace the job runs in, when it is workspace-scoped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<WorkspaceId>,
    /// The new phase.
    pub phase: JobPhase,
    /// Progress percentage (0–100), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<u8>,
    /// One-line status or failure summary, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Payload of an `agent.*` event.
///
/// `method` is the adapter method name (free-form, e.g. `session/update`): ACP's method
/// vocabulary is owned by the protocol, not by this contract, so it is a string rather than a
/// closed enum. The *event* type remains closed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentEventPayload {
    /// The agent session.
    pub session: SessionId,
    /// The workspace the session belongs to, when it is workspace-scoped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<WorkspaceId>,
    /// The adapter method this event corresponds to.
    pub method: String,
    /// A short human-readable summary for the UI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

/// The typed body of an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventPayload {
    /// A `workspace.*` payload.
    Workspace(WorkspaceEventPayload),
    /// A `file.*` payload.
    File(FileEventPayload),
    /// A `job.*` payload.
    Job(JobEventPayload),
    /// An `agent.*` payload.
    Agent(AgentEventPayload),
}

impl EventPayload {
    /// The payload family.
    #[must_use]
    pub const fn family(&self) -> EventFamily {
        match self {
            Self::Workspace(_) => EventFamily::Workspace,
            Self::File(_) => EventFamily::File,
            Self::Job(_) => EventFamily::Job,
            Self::Agent(_) => EventFamily::Agent,
        }
    }

    /// Build a payload for `event_type` from a JSON body, enforcing the family invariant.
    ///
    /// This is the fail-closed boundary: an unknown field, a missing field, a wrong-typed
    /// field or a payload from the wrong family is an error, never a default.
    pub fn from_parts(event_type: EventType, value: Value) -> Result<Self, EventError> {
        let to_error = |error: serde_json::Error| EventError::Payload {
            event_type: event_type.as_str().to_string(),
            message: error.to_string(),
        };
        match event_type.family() {
            EventFamily::Workspace => serde_json::from_value(value)
                .map(Self::Workspace)
                .map_err(to_error),
            EventFamily::File => serde_json::from_value(value)
                .map(Self::File)
                .map_err(to_error),
            EventFamily::Job => serde_json::from_value(value)
                .map(Self::Job)
                .map_err(to_error),
            EventFamily::Agent => serde_json::from_value(value)
                .map(Self::Agent)
                .map_err(to_error),
        }
    }
}

impl Serialize for EventPayload {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Workspace(payload) => payload.serialize(serializer),
            Self::File(payload) => payload.serialize(serializer),
            Self::Job(payload) => payload.serialize(serializer),
            Self::Agent(payload) => payload.serialize(serializer),
        }
    }
}

/// One event: envelope plus typed payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventEnvelope {
    id: EventId,
    seq: u64,
    event_type: EventType,
    workspace: Option<WorkspaceId>,
    ts: Timestamp,
    payload: EventPayload,
}

impl EventEnvelope {
    /// Build an envelope, enforcing that the payload family matches the event type.
    pub fn new(
        id: EventId,
        seq: u64,
        event_type: EventType,
        workspace: Option<WorkspaceId>,
        ts: Timestamp,
        payload: EventPayload,
    ) -> Result<Self, EventError> {
        if event_type.family() != payload.family() {
            return Err(EventError::WrongFamily {
                event_type: event_type.as_str(),
                expected: event_type.family().as_str(),
                actual: payload.family().as_str(),
            });
        }
        Ok(Self {
            id,
            seq,
            event_type,
            workspace,
            ts,
            payload,
        })
    }

    /// The globally unique event id (SSE `id:` field).
    #[must_use]
    pub fn id(&self) -> &EventId {
        &self.id
    }

    /// The monotonic sequence number in its stream.
    #[must_use]
    pub fn seq(&self) -> u64 {
        self.seq
    }

    /// The event type.
    #[must_use]
    pub fn event_type(&self) -> EventType {
        self.event_type
    }

    /// The workspace the event is about, when it is workspace-scoped.
    #[must_use]
    pub fn workspace(&self) -> Option<&WorkspaceId> {
        self.workspace.as_ref()
    }

    /// When the event happened.
    #[must_use]
    pub fn ts(&self) -> Timestamp {
        self.ts
    }

    /// The typed payload.
    #[must_use]
    pub fn payload(&self) -> &EventPayload {
        &self.payload
    }
}

impl Serialize for EventEnvelope {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut state = serializer.serialize_struct("EventEnvelope", 6)?;
        state.serialize_field("id", &self.id)?;
        state.serialize_field("seq", &self.seq)?;
        state.serialize_field("type", &self.event_type)?;
        state.serialize_field("workspace", &self.workspace)?;
        state.serialize_field("ts", &self.ts)?;
        state.serialize_field("payload", &self.payload)?;
        state.end()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEventEnvelope {
    id: EventId,
    seq: u64,
    #[serde(rename = "type")]
    event_type: EventType,
    #[serde(default)]
    workspace: Option<WorkspaceId>,
    ts: Timestamp,
    payload: Value,
}

impl<'de> Deserialize<'de> for EventEnvelope {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawEventEnvelope::deserialize(deserializer)?;
        let payload =
            EventPayload::from_parts(raw.event_type, raw.payload).map_err(D::Error::custom)?;
        Self::new(
            raw.id,
            raw.seq,
            raw.event_type,
            raw.workspace,
            raw.ts,
            payload,
        )
        .map_err(D::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        EventEnvelope, EventError, EventPayload, EventType, FileEventPayload, WorkspaceEventPayload,
    };
    use crate::file::FileKind;
    use crate::id::{EventId, WorkspaceId};
    use crate::path::RootRelativePath;
    use crate::time::Timestamp;

    fn event_id() -> EventId {
        EventId::parse("evt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("id")
    }

    fn workspace_id() -> WorkspaceId {
        WorkspaceId::parse("ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("id")
    }

    fn ts() -> Timestamp {
        Timestamp::parse("2026-12-02T11:41:42.123Z").expect("time")
    }

    fn file_changed() -> EventEnvelope {
        EventEnvelope::new(
            event_id(),
            42,
            EventType::FileChanged,
            Some(workspace_id()),
            ts(),
            EventPayload::File(FileEventPayload {
                workspace: workspace_id(),
                path: RootRelativePath::parse("src/main.rs").expect("path"),
                kind: FileKind::File,
                digest: None,
                old_path: None,
            }),
        )
        .expect("envelope")
    }

    #[test]
    fn event_types_are_a_closed_vocabulary() {
        for event_type in EventType::all() {
            let text = event_type.as_str();
            assert_eq!(EventType::parse(text), Ok(*event_type));
            assert_eq!(
                serde_json::to_string(event_type).expect("serialise"),
                format!("\"{text}\"")
            );
            assert!(
                EventType::all()
                    .iter()
                    .filter(|other| *other == event_type)
                    .count()
                    >= 1
            );
        }
        assert!(matches!(
            EventType::parse("file.exploded"),
            Err(EventError::UnknownType { .. })
        ));
        assert!(serde_json::from_str::<EventType>("\"file.exploded\"").is_err());
        assert_eq!(EventType::all().len(), 14);
    }

    #[test]
    fn envelope_serialises_flat_with_type_and_payload() {
        let envelope = file_changed();
        let json = serde_json::to_string(&envelope).expect("serialise");
        assert_eq!(
            json,
            "{\"id\":\"evt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6\",\"seq\":42,\"type\":\"file.changed\",\"workspace\":\"ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6\",\"ts\":\"2026-12-02T11:41:42.123Z\",\"payload\":{\"workspace\":\"ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6\",\"path\":\"src/main.rs\",\"kind\":\"file\"}}"
        );
        let parsed: EventEnvelope = serde_json::from_str(&json).expect("deserialise");
        assert_eq!(parsed, envelope);
    }

    #[test]
    fn workspace_events_omit_the_workspace_field_when_absent() {
        let envelope = EventEnvelope::new(
            event_id(),
            1,
            EventType::WorkspaceCreated,
            None,
            ts(),
            EventPayload::Workspace(WorkspaceEventPayload {
                workspace: workspace_id(),
                name: "project".to_string(),
            }),
        )
        .expect("envelope");
        let parsed: serde_json::Value =
            serde_json::from_str(&serde_json::to_string(&envelope).expect("json")).expect("value");
        assert!(parsed["workspace"].is_null());
    }

    #[test]
    fn family_mismatch_is_refused_at_construction() {
        let error = EventEnvelope::new(
            event_id(),
            1,
            EventType::FileChanged,
            None,
            ts(),
            EventPayload::Workspace(WorkspaceEventPayload {
                workspace: workspace_id(),
                name: "project".to_string(),
            }),
        )
        .expect_err("family mismatch");
        assert!(matches!(error, EventError::WrongFamily { .. }));
    }

    #[test]
    fn unknown_event_type_fails_closed_on_deserialize() {
        let json = serde_json::to_string(&file_changed()).expect("serialise");
        let with_unknown_type = json.replace("file.changed", "file.exploded");
        assert!(serde_json::from_str::<EventEnvelope>(&with_unknown_type).is_err());
    }

    #[test]
    fn payload_shape_mismatch_fails_closed_on_deserialize() {
        let json = serde_json::to_string(&file_changed()).expect("serialise");
        // `workspace.created` needs a workspace payload; the file payload must not be coerced.
        let wrong_type = json.replace("file.changed", "workspace.created");
        assert!(serde_json::from_str::<EventEnvelope>(&wrong_type).is_err());
    }

    #[test]
    fn unknown_payload_fields_fail_closed() {
        let json = serde_json::to_string(&file_changed()).expect("serialise");
        let with_extra = json.replace("\"kind\":\"file\"", "\"kind\":\"file\",\"extra\":true");
        assert!(serde_json::from_str::<EventEnvelope>(&with_extra).is_err());
    }

    #[test]
    fn unknown_envelope_fields_fail_closed() {
        let json = serde_json::to_string(&file_changed()).expect("serialise");
        let with_extra = json.replace("\"seq\":42", "\"seq\":42,\"extra\":true");
        assert!(serde_json::from_str::<EventEnvelope>(&with_extra).is_err());
    }
}
