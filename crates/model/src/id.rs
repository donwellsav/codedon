//! Typed identifiers.
//!
//! Every identifier in the codedon wire model is a prefixed UUID (simple, 32-hex form):
//!
//! | type | prefix | canonical example |
//! | --- | --- | --- |
//! | [`WorkspaceId`] | `ws-` | `ws-0192f3c4a5b6…` |
//! | [`SessionId`] | `sess-` | `sess-0192f3c4a5b6…` |
//! | [`ReceiptId`] | `rcpt_` | `rcpt_0192f3c4a5b6…` |
//! | [`JobId`] | `job-` | `job-0192f3c4a5b6…` |
//! | [`EventId`] | `evt_` | `evt_0192f3c4a5b6…` |
//! | [`BufferId`] | `buf_` | `buf_0192f3c4a5b6…` |
//!
//! The prefixes are semantic (they make a log line or a database row self-describing) and
//! the bodies are UUIDs so ids are unique across processes, machines and restarts without a
//! coordinator. `mint` produces a time-ordered UUIDv7, so ids sort usefully; `from_uuid`
//! exists for tests and for adopting an id from another system.
//!
//! **Serialization is transparent**: an id serializes to its string form and deserializes
//! through the same validator, so an id with the wrong prefix or a malformed body is a hard
//! deserialization error (fail closed — a client must never guess what a malformed id means).
//! The prefix set is closed: the `*_ID_PREFIX` constants are the only prefixes this crate
//! knows, and there is no `Other` variant.

use std::fmt;
use std::str::FromStr;

use uuid::Uuid;

/// Prefix of every workspace identifier (`ws-`).
pub const WORKSPACE_ID_PREFIX: &str = "ws-";
/// Prefix of every agent/terminal session identifier (`sess-`).
pub const SESSION_ID_PREFIX: &str = "sess-";
/// Prefix of every receipt identifier (`rcpt_`; underscore, because receipt ids are also
/// used as file stems in `<data-dir>/receipts/<id>.json`).
pub const RECEIPT_ID_PREFIX: &str = "rcpt_";
/// Prefix of every job identifier (`job-`).
pub const JOB_ID_PREFIX: &str = "job-";
/// Prefix of every event identifier (`evt_`; the SSE `id:` field and `Last-Event-ID` value).
pub const EVENT_ID_PREFIX: &str = "evt_";
/// Prefix of every editor-buffer identifier (`buf_`; the crash-draft file stem).
///
/// A buffer id is deliberately *not* a hash of the file path: a rename would orphan the draft.
/// `codedon-document` mints the id when a buffer opens and keeps it for the buffer's lifetime.
pub const BUFFER_ID_PREFIX: &str = "buf_";

/// The exact number of hex characters in the UUID simple form.
const BODY_LEN: usize = 32;

/// Why a string is not a valid typed identifier.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IdError {
    /// The string does not start with the prefix required by the target type.
    #[error("expected a `{expected}` prefix, found {found:?}")]
    WrongPrefix {
        /// The prefix the target id type requires.
        expected: &'static str,
        /// The input, truncated for display.
        found: String,
    },
    /// The body after the prefix is not a 32-character lowercase-hex UUID.
    #[error("`{kind}` id body must be 32 hex characters (UUID simple form), found {found:?}")]
    InvalidBody {
        /// Human name of the id kind, used in the message.
        kind: &'static str,
        /// The offending body.
        found: String,
    },
}

macro_rules! typed_id {
    (
        $(#[$meta:meta])*
        $name:ident, $prefix:expr, $kind:literal
    ) => {
        $(#[$meta])*
        #[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(String);

        impl $name {
            /// The prefix every value of this id carries.
            pub const PREFIX: &'static str = $prefix;

            /// Mint a fresh, time-ordered id (UUIDv7).
            #[must_use]
            pub fn mint() -> Self {
                Self::from_uuid(Uuid::now_v7())
            }

            /// Wrap an existing UUID, rendering it in this id's canonical form.
            #[must_use]
            pub fn from_uuid(uuid: Uuid) -> Self {
                Self(format!("{}{}", Self::PREFIX, uuid.as_simple()))
            }

            /// Parse and validate an id.
            ///
            /// The prefix is case-sensitive; the hex body is accepted in either case and
            /// normalised to lowercase, so `ws-ABCD…` and `ws-abcd…` are the same id.
            pub fn parse(value: &str) -> Result<Self, IdError> {
                let Some(body) = value.strip_prefix(Self::PREFIX) else {
                    return Err(IdError::WrongPrefix {
                        expected: Self::PREFIX,
                        found: truncate_for_error(value),
                    });
                };
                let valid = body.len() == BODY_LEN
                    && body.bytes().all(|byte| byte.is_ascii_hexdigit());
                if !valid {
                    return Err(IdError::InvalidBody {
                        kind: $kind,
                        found: truncate_for_error(body),
                    });
                }
                Ok(Self(format!("{}{}", Self::PREFIX, body.to_ascii_lowercase())))
            }

            /// The canonical string form, including the prefix.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }

            /// The id body without the prefix (32 lowercase hex characters).
            #[must_use]
            pub fn body(&self) -> &str {
                &self.0[Self::PREFIX.len()..]
            }

            /// The underlying UUID.
            ///
            /// The value is validated on construction, so this cannot fail; the `expect`
            /// documents that invariant rather than handling an impossible error.
            #[must_use]
            pub fn as_uuid(&self) -> Uuid {
                Uuid::parse_str(self.body())
                    .expect("typed id invariant: the body was validated as a UUID")
            }

            /// Consume the id and return its canonical string.
            #[must_use]
            pub fn into_string(self) -> String {
                self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(&self.0)
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(formatter, "{}({:?})", stringify!($name), self.0)
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }

        impl FromStr for $name {
            type Err = IdError;

            fn from_str(value: &str) -> Result<Self, Self::Err> {
                Self::parse(value)
            }
        }

        impl TryFrom<String> for $name {
            type Error = IdError;

            fn try_from(value: String) -> Result<Self, Self::Error> {
                Self::parse(&value)
            }
        }

        impl TryFrom<&str> for $name {
            type Error = IdError;

            fn try_from(value: &str) -> Result<Self, Self::Error> {
                Self::parse(value)
            }
        }

        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(&self.0)
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(
                deserializer: D,
            ) -> Result<Self, D::Error> {
                let raw = <String as serde::Deserialize>::deserialize(deserializer)?;
                Self::parse(&raw).map_err(serde::de::Error::custom)
            }
        }
    };
}

fn truncate_for_error(value: &str) -> String {
    const MAX: usize = 48;
    let mut truncated: String = value.chars().take(MAX).collect();
    if value.chars().count() > MAX {
        truncated.push('…');
    }
    truncated
}

typed_id! {
    /// Identifies one registered workspace (`/v1/workspaces/{id}`).
    ///
    /// A workspace id is a registration name, not a path: the id never changes when the
    /// folder moves, and the same folder is never registered twice under two ids.
    WorkspaceId, WORKSPACE_ID_PREFIX, "workspace"
}

typed_id! {
    /// Identifies one agent or terminal session.
    SessionId, SESSION_ID_PREFIX, "session"
}

typed_id! {
    /// Identifies one verification receipt (the receipt model itself lives in
    /// `codedon-receipt`; this crate owns only the reference type).
    ReceiptId, RECEIPT_ID_PREFIX, "receipt"
}

typed_id! {
    /// Identifies one durable job.
    JobId, JOB_ID_PREFIX, "job"
}

typed_id! {
    /// Identifies one server-sent event, for the SSE `id:` field and `Last-Event-ID`.
    EventId, EVENT_ID_PREFIX, "event"
}

typed_id! {
    /// Identifies one editor buffer for the crash-draft journal
    /// (`<data-dir>/drafts/<workspace-id>/<buffer-id>.draft`).
    ///
    /// Stable across renames: the draft's header carries the relative path as metadata, so a
    /// renamed file still recovers under the same buffer id.
    BufferId, BUFFER_ID_PREFIX, "buffer"
}

#[cfg(test)]
mod tests {
    use super::{
        BUFFER_ID_PREFIX, BufferId, EVENT_ID_PREFIX, JOB_ID_PREFIX, JobId, RECEIPT_ID_PREFIX,
        ReceiptId, SESSION_ID_PREFIX, SessionId, WORKSPACE_ID_PREFIX, WorkspaceId,
    };

    use uuid::Uuid;

    const EXAMPLE: &str = "0192f3c4-a5b6-7c8d-9e0f-a1b2c3d4e5f6";
    const EXAMPLE_SIMPLE: &str = "0192f3c4a5b67c8d9e0fa1b2c3d4e5f6";

    #[test]
    fn prefixes_are_the_documented_ones() {
        assert_eq!(WORKSPACE_ID_PREFIX, "ws-");
        assert_eq!(SESSION_ID_PREFIX, "sess-");
        assert_eq!(RECEIPT_ID_PREFIX, "rcpt_");
        assert_eq!(JOB_ID_PREFIX, "job-");
        assert_eq!(EVENT_ID_PREFIX, "evt_");
        assert_eq!(BUFFER_ID_PREFIX, "buf_");
        assert_eq!(BufferId::PREFIX, "buf_");
        assert_eq!(WorkspaceId::PREFIX, "ws-");
        assert_eq!(SessionId::PREFIX, "sess-");
        assert_eq!(ReceiptId::PREFIX, "rcpt_");
        assert_eq!(JobId::PREFIX, "job-");
        assert_eq!(super::EventId::PREFIX, "evt_");
    }

    #[test]
    fn parse_and_display_round_trip() {
        let workspace: WorkspaceId = format!("ws-{EXAMPLE_SIMPLE}").parse().expect("valid id");
        assert_eq!(workspace.as_str(), format!("ws-{EXAMPLE_SIMPLE}"));
        assert_eq!(workspace.body(), EXAMPLE_SIMPLE);
        assert_eq!(workspace.as_uuid().to_string(), EXAMPLE);
        assert_eq!(workspace.to_string(), format!("ws-{EXAMPLE_SIMPLE}"));
        assert_eq!(workspace.as_ref(), format!("ws-{EXAMPLE_SIMPLE}"));
    }

    #[test]
    fn from_uuid_uses_the_simple_lowercase_form() {
        let uuid: Uuid = EXAMPLE.parse().expect("uuid");
        assert_eq!(
            WorkspaceId::from_uuid(uuid).as_str(),
            format!("ws-{EXAMPLE_SIMPLE}")
        );
    }

    #[test]
    fn hex_body_is_case_insensitive_but_prefix_is_not() {
        let upper: WorkspaceId = format!("ws-{}", EXAMPLE_SIMPLE.to_uppercase())
            .parse()
            .expect("uppercase body is normalised");
        assert_eq!(upper.body(), EXAMPLE_SIMPLE);

        let wrong_prefix = "WS-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6";
        assert!(WorkspaceId::parse(wrong_prefix).is_err());
    }

    #[test]
    fn wrong_prefix_is_rejected_per_type() {
        let workspace = format!("ws-{EXAMPLE_SIMPLE}");
        assert!(WorkspaceId::parse(&workspace).is_ok());
        assert!(JobId::parse(&workspace).is_err());
        assert!(SessionId::parse(&workspace).is_err());
        assert!(ReceiptId::parse(&workspace).is_err());
    }

    #[test]
    fn malformed_bodies_are_rejected() {
        for body in [
            "",
            "0192",
            "0192f3c4a5b67c8d9e0fa1b2c3d4e5f",
            "0192f3c4a5b67c8d9e0fa1b2c3d4e5f6a",
            "0192f3c4a5b67c8d9e0fa1b2c3d4e5fg",
            "0192f3c4-a5b6-7c8d-9e0f-a1b2c3d4e5f6",
        ] {
            let candidate = format!("ws-{body}");
            assert!(
                WorkspaceId::parse(&candidate).is_err(),
                "{candidate} must be rejected"
            );
        }
    }

    #[test]
    fn mint_produces_parseable_unique_ids() {
        let first = WorkspaceId::mint();
        let second = WorkspaceId::mint();
        assert!(WorkspaceId::parse(first.as_str()).is_ok());
        assert_ne!(first, second);
        assert_eq!(first.body().len(), 32);
        assert_eq!(first.body(), first.body().to_ascii_lowercase());
    }

    #[test]
    fn serde_round_trip_is_transparent() {
        let job = JobId::mint();
        let json = serde_json::to_string(&job).expect("serialise");
        assert_eq!(json, format!("\"{}\"", job.as_str()));
        let parsed: JobId = serde_json::from_str(&json).expect("deserialise");
        assert_eq!(parsed, job);
    }

    #[test]
    fn serde_rejects_unknown_prefixes_and_bad_bodies() {
        let wrong_prefix: Result<JobId, _> =
            serde_json::from_str("\"ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6\"");
        assert!(wrong_prefix.is_err());
        let bad_body: Result<JobId, _> = serde_json::from_str("\"job-xyz\"");
        assert!(bad_body.is_err());
        let not_a_string: Result<JobId, _> = serde_json::from_str("42");
        assert!(not_a_string.is_err());
    }
}
