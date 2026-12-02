// Adapted from Orca (MIT), native/orca-terminal-host, commit bea9cdd3be.
// Copyright (c) 2026 Lovecast Inc. See LICENSES/orca-MIT.txt.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

pub const PROTOCOL_VERSION: u32 = 67;
pub const BINARY_STREAM_FRAMING: &str = "binary-v1";
pub const NOTIFY_PREFIX: &str = "notify_";
pub const DAEMON_EXIT_ENDPOINT_OCCUPIED: i32 = 20;
pub const MAX_TERMINAL_COLS: u16 = 1000;
pub const MAX_TERMINAL_ROWS: u16 = 1000;

// ── codedon protocol minor (patch P7) ────────────────────────────────────────────────────────
//
// The wire *generation* stays 67: a major mismatch is still a hard refusal, and an old client that
// omits `protocolMinor` is treated exactly like today (minor 0). The minor is an additive
// capability number so a new UI can talk to a daemon from the previous app version during an
// update window instead of being refused, and so a daemon can answer a request that needs a newer
// capability with a typed error instead of silently degrading.
//
// Negotiated minor = min(client minor, daemon MINOR). A feature is usable when the negotiated
// minor is >= the feature's minor. `Old client / new daemon`: the omitted field is 0, so no new
// capability is exercised (create/attach/read/write/resize/kill still work). `New client / old
// daemon`: the old daemon ignores the unknown field and answers without `protocolMinor`, which
// the client treats as 0.
pub const PROTOCOL_MINOR: u32 = 4;

/// Minor that introduced the `workspace` session tag and the `listSessions` filter.
pub const MINOR_WORKSPACE_TAG: u32 = 2;
/// Minor that introduced `createOrAttach.cancelAfterMs` (adopted from upstream Orca).
pub const MINOR_CANCEL_AFTER_MS: u32 = 3;
/// Minor that introduced the transcript (`getTranscript`) and declared status (`OSC 7501`) facts.
pub const MINOR_TRANSCRIPT: u32 = 1;
/// Minor that introduced `createOrAttach.argv`: an **argv-verbatim** exec that never goes through a
/// shell. Phase B4's `runInTerminal` needs it, because DAP requires argument strings to arrive
/// verbatim and the existing `command` field is executed as `sh -c <command>` / a Windows shell
/// command line — joining argv into it is an injection path and mangles spaces/quotes.
pub const MINOR_EXEC_ARGV: u32 = 4;

/// The closed feature vocabulary a daemon advertises in the Hello response. A client prints
/// *why* a capability is missing rather than failing at the call site.
pub fn daemon_features() -> &'static [&'static str] {
    &[
        "exit-retention",
        "transcript",
        "declared-status",
        "workspace-tag",
        "cancel-after-ms",
        "exec-argv-v1",
    ]
}

/// The minimum protocol minor required for a feature word, or `None` for an unknown feature.
pub fn feature_minor(feature: &str) -> Option<u32> {
    match feature {
        "exit-retention" | "transcript" | "declared-status" => Some(MINOR_TRANSCRIPT),
        "workspace-tag" => Some(MINOR_WORKSPACE_TAG),
        "cancel-after-ms" => Some(MINOR_CANCEL_AFTER_MS),
        "exec-argv-v1" => Some(MINOR_EXEC_ARGV),
        _ => None,
    }
}

/// The typed error a request gets when it needs a capability the negotiated minor does not have.
/// The caller can pattern-match the stable `unsupported_in_protocol_minor` prefix and read the
/// feature and the required/negotiated numbers.
pub fn unsupported_in_protocol_minor(feature: &str, required: u32, negotiated: u32) -> String {
    format!(
        "unsupported_in_protocol_minor: feature={feature} requires minor {required}, negotiated {negotiated}"
    )
}

/// The negotiated minor for a client that presented `client_minor` (absent = 0): the smaller of
/// the two, because neither side may assume a capability the other did not declare.
pub fn negotiate_minor(client_minor: Option<u32>) -> u32 {
    client_minor.unwrap_or(0).min(PROTOCOL_MINOR)
}

/// Longest accepted `workspace` tag. Opaque and bounded so a malicious client cannot grow the
/// session record without limit.
pub const MAX_WORKSPACE_TAG_LEN: usize = 128;

/// Validates a `workspace` session tag: `ws-` followed by 1..=120 ASCII alphanumerics, `-` or
/// `_`. It is a **scope label, not an authorization boundary** (the daemon is single-user).
pub fn validate_workspace_tag(raw: &str) -> Result<(), String> {
    if raw.len() > MAX_WORKSPACE_TAG_LEN {
        return Err(format!(
            "workspace tag too long: {} > {MAX_WORKSPACE_TAG_LEN}",
            raw.len()
        ));
    }
    let Some(rest) = raw.strip_prefix("ws-") else {
        return Err("workspace tag must start with ws-".into());
    };
    if rest.is_empty() {
        return Err("workspace tag must not be empty after ws-".into());
    }
    if !rest
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err("workspace tag may only contain ASCII alphanumerics, '-' and '_'".into());
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HelloMessage {
    #[serde(rename = "type")]
    pub msg_type: String,
    pub version: u32,
    pub token: String,
    pub client_id: String,
    pub role: String,
    #[serde(default)]
    pub stream_framing: Option<String>,
    /// codedon P7: absent means minor 0 (exactly today's behaviour).
    #[serde(default)]
    pub protocol_minor: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DaemonEndpointIdentity {
    pub pid: u32,
    pub started_at_ms: u64,
    pub launch_nonce: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spawner_exec_path: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HelloResponse {
    #[serde(rename = "type")]
    pub msg_type: &'static str,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retryable: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub daemon_identity: Option<DaemonEndpointIdentity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream_framing: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub visible_projection_snapshots: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resize_model: Option<&'static str>,
    /// codedon P7: the daemon's highest supported minor. Absent on an old daemon, which a new
    /// client reads as 0 and therefore avoids every newer-only request.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub protocol_minor: Option<u32>,
    /// codedon P7: the closed feature vocabulary in [`daemon_features`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub features: Option<Vec<&'static str>>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DaemonPidRecord {
    pub pid: u32,
    pub started_at_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launch_nonce: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spawner_exec_path: Option<String>,
    /// The endpoint this daemon is listening on. Added by codedon so `codedon-terminal` can
    /// discover a daemon that was started with a non-default `--socket` from the pid record.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    /// The token file this daemon wrote, for the same discovery reason.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linux_start_ticks: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub boot_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cgroup_unit: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct RpcEnvelope {
    pub id: String,
    #[serde(rename = "type")]
    pub req_type: String,
    #[serde(default)]
    pub payload: Value,
}

#[derive(Debug, Serialize)]
pub struct RpcResponseOk {
    pub id: String,
    pub ok: bool,
    pub payload: Value,
}

#[derive(Debug, Serialize)]
pub struct RpcResponseErr {
    pub id: String,
    pub ok: bool,
    pub error: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSessionEnsureRequest {
    pub claim: Value,
    pub surface: Value,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateOrAttachPayload {
    pub session_id: String,
    pub cols: u16,
    pub rows: u16,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub env: Option<HashMap<String, String>>,
    #[serde(default)]
    pub env_to_delete: Option<Vec<String>>,
    #[serde(default)]
    pub command: Option<String>,
    /// codedon P7 (minor 4): run this argv **verbatim** — no shell, no splitting, no quoting.
    /// `argv[0]` is the program and the rest are arguments. Mutually exclusive with `command`;
    /// refused together. This is the shape DAP's `runInTerminal` requires.
    #[serde(default)]
    pub argv: Option<Vec<String>>,
    #[serde(default)]
    pub attach_only: Option<bool>,
    #[serde(default)]
    pub shell_override: Option<String>,
    #[serde(default)]
    pub terminal_shell_args: Option<Vec<String>>,
    #[serde(default)]
    pub terminal_windows_wsl_distro: Option<String>,
    #[serde(default)]
    #[cfg_attr(unix, allow(dead_code))]
    pub terminal_windows_power_shell_implementation: Option<String>,
    #[serde(default)]
    pub launch_agent: Option<String>,
    #[serde(default)]
    pub history_seed: Option<String>,
    #[serde(default)]
    pub history_seed_transfer_id: Option<String>,
    #[serde(default)]
    pub agent_session_ensure: Option<AgentSessionEnsureRequest>,
    #[serde(default)]
    pub cancel_after_ms: Option<u64>,
    /// codedon P7 (minor 2): the workspace this session belongs to. Opaque scope label, not an
    /// authorization boundary; validated by [`validate_workspace_tag`].
    #[serde(default)]
    pub workspace: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalModes {
    pub bracketed_paste: bool,
    pub mouse_tracking: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mouse_tracking_mode: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sgr_mouse_mode: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sgr_mouse_pixels_mode: Option<bool>,
    pub application_cursor: bool,
    pub alternate_screen: bool,
    pub kitty_keyboard_flags: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modify_other_keys: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalOscLinkRange {
    pub row: usize,
    pub start_col: usize,
    pub end_col: usize,
    pub uri: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalSnapshot {
    pub snapshot_ansi: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_escape_tail_ansi: Option<String>,
    pub scrollback_ansi: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub osc_links: Option<Vec<TerminalOscLinkRange>>,
    pub rehydrate_sequences: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame_restore_ansi: Option<String>,
    pub cwd: Option<String>,
    pub modes: TerminalModes,
    pub cols: u16,
    pub rows: u16,
    pub scrollback_lines: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_sequence: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeTerminalRowMetadata {
    pub wrapped: bool,
    pub trailing_spaces: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeTerminalProjection {
    pub lines: Vec<String>,
    pub tail_rows: Vec<RuntimeTerminalRowMetadata>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalVisibleProjectionSnapshot {
    pub cols: u16,
    pub rows: u16,
    pub cwd: Option<String>,
    pub modes: TerminalModes,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_title: Option<String>,
    pub visible_projection: RuntimeTerminalProjection,
    pub output_sequence: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub foreground_process: Option<String>,
    pub session_id: String,
    pub incarnation_id: String,
    pub state: &'static str,
    pub shell_state: &'static str,
    pub is_alive: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pane_key: Option<String>,
    pub wsl_distro: Option<String>,
    pub pid: Option<u32>,
    pub cwd: Option<String>,
    pub cols: u16,
    pub rows: u16,
    pub created_at: u64,
    pub agent_session_owners: Vec<Value>,
    /// The shell/argv the session was created with, for the reattach match and the
    /// transcript header (`powershell.exe -NoLogo`).
    pub command_line: String,
    /// Present once the session exited; `None` while it is live.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// Unix ms when the session exited.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_at_ms: Option<u64>,
    /// The last **OSC 7501** status the agent declared, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub declared_status: Option<&'static str>,
    /// `declared` when the session self-declared a status, else `heuristic` (the UI then uses
    /// its own output/prompt/exit rules). The daemon never invents a semantic state.
    pub status_source: &'static str,
    /// Raw output bytes the daemon keeps for the transcript, and whether the head was dropped.
    pub recording_bytes: usize,
    pub recording_truncated: bool,
    /// codedon P7 (minor 2): the session's workspace tag, if it was created with one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
}

/// One session's recorded transcript: the bounded raw output plus the header facts the
/// desktop writes into the "Save transcript…" file. The bytes are lossy-decoded UTF-8 with
/// the same carry rule as the live stream, so a multi-byte character split at a chunk edge
/// still appears once. This is *raw output*, not a re-rendered screen: a full-screen TUI that
/// used the alternate screen replays as escape sequences, and `alt_screen_seen` says so.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionTranscript {
    pub session_id: String,
    pub incarnation_id: String,
    pub cwd: Option<String>,
    pub command_line: String,
    pub cols: u16,
    pub rows: u16,
    pub started_at_ms: u64,
    pub ended_at_ms: Option<u64>,
    pub exit_code: Option<i32>,
    pub is_alive: bool,
    /// The retained output (lossily decoded UTF-8).
    pub data: String,
    /// Bytes retained in `data`'s source buffer.
    pub bytes: usize,
    /// Bytes the session ever produced (so a truncated transcript can say how much it lost).
    pub total_bytes: u64,
    /// True when the head of the output was dropped to stay inside the recording bound.
    pub truncated: bool,
    /// True once the session used the alternate screen (the fidelity caveat).
    pub alt_screen_seen: bool,
    pub alt_screen_active: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PendingOutputRecord {
    Output { data: String },
    Resize { cols: u16, rows: u16 },
    Clear,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TakePendingOutputResult {
    pub records: Vec<PendingOutputRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drained_records: Option<Vec<PendingOutputRecord>>,
    pub seq: u64,
    pub overflowed: bool,
    pub snapshot: Option<TerminalSnapshot>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The negotiated minor is the smaller of the two: a client may never assume a capability the
    /// daemon has not declared, and a daemon never assumes one the client has not.
    #[test]
    fn minor_negotiation_is_the_minimum_of_client_and_daemon() {
        assert_eq!(
            negotiate_minor(None),
            0,
            "an absent field is exactly today's minor 0"
        );
        assert_eq!(negotiate_minor(Some(0)), 0);
        assert_eq!(negotiate_minor(Some(1)), 1);
        assert_eq!(negotiate_minor(Some(PROTOCOL_MINOR)), PROTOCOL_MINOR);
        assert_eq!(
            negotiate_minor(Some(PROTOCOL_MINOR + 99)),
            PROTOCOL_MINOR,
            "a newer client is negotiated down, never refused"
        );
    }

    /// The feature table is closed and every advertised feature maps to a minor at or below the
    /// daemon's own; a typo in the vocabulary would otherwise advertise a capability the daemon
    /// cannot actually honour.
    #[test]
    fn every_advertised_feature_maps_to_a_reachable_minor() {
        assert!(daemon_features().contains(&"workspace-tag"));
        assert!(daemon_features().contains(&"transcript"));
        assert!(daemon_features().contains(&"declared-status"));
        assert!(daemon_features().contains(&"exit-retention"));
        assert!(daemon_features().contains(&"cancel-after-ms"));
        assert!(daemon_features().contains(&"exec-argv-v1"));
        for feature in daemon_features() {
            let minor = feature_minor(feature)
                .unwrap_or_else(|| panic!("advertised feature {feature} has no minor"));
            assert!(
                minor <= PROTOCOL_MINOR,
                "advertised feature {feature} needs minor {minor} > daemon {PROTOCOL_MINOR}"
            );
        }
        assert_eq!(feature_minor("not-a-feature"), None);
        assert_eq!(feature_minor("workspace-tag"), Some(MINOR_WORKSPACE_TAG));
        assert_eq!(feature_minor("exec-argv-v1"), Some(MINOR_EXEC_ARGV));
        assert_eq!(PROTOCOL_MINOR, MINOR_EXEC_ARGV);
    }

    /// The argv form is a code-execution shape: it round-trips verbatim (spaces, quotes, `$`) and
    /// deserialises independently of `command`, so the daemon can refuse the pair explicitly.
    #[test]
    fn create_payload_carries_argv_verbatim_alongside_command() {
        let payload: CreateOrAttachPayload = serde_json::from_value(serde_json::json!({
            "sessionId": "term-1",
            "cols": 80,
            "rows": 24,
            "argv": ["C:\\Program Files\\node.exe", "-e", "console.log('$HOME \"x\"')"],
        }))
        .expect("payload");
        let argv = payload.argv.expect("argv");
        assert_eq!(argv[0], "C:\\Program Files\\node.exe");
        assert_eq!(argv[2], "console.log('$HOME \"x\"')");
        assert!(payload.command.is_none());
    }

    /// The typed newer-only error names the feature and both numbers, because that is what the
    /// shell prints when it falls back to an older daemon's behaviour. The stable prefix is the
    /// machine-readable part.
    #[test]
    fn newer_only_requests_get_a_typed_error_naming_the_required_minor() {
        let message = unsupported_in_protocol_minor("workspace-tag", MINOR_WORKSPACE_TAG, 0);
        assert!(message.starts_with("unsupported_in_protocol_minor:"));
        assert!(message.contains("feature=workspace-tag"));
        assert!(message.contains("requires minor 2"));
        assert!(message.contains("negotiated 0"));
    }

    /// `ws-<...>` shape, bounded length, ASCII only. It is a scope label, not an ACL: the check
    /// exists so a label cannot break the record or the JSON contract.
    #[test]
    fn workspace_tags_are_validated_and_bounded() {
        assert!(validate_workspace_tag("ws-01HX7Q").is_ok());
        assert!(validate_workspace_tag("ws-a_b-9").is_ok());
        assert!(validate_workspace_tag("ws-x").is_ok());

        assert!(validate_workspace_tag("").is_err());
        assert!(validate_workspace_tag("01HX7Q").is_err(), "missing prefix");
        assert!(validate_workspace_tag("ws-").is_err(), "empty after prefix");
        assert!(validate_workspace_tag("ws-a b").is_err(), "space");
        assert!(validate_workspace_tag("ws-é").is_err(), "non-ASCII");
        assert!(
            validate_workspace_tag(&format!("ws-{}", "a".repeat(MAX_WORKSPACE_TAG_LEN))).is_err(),
            "over the bound"
        );
        assert!(
            validate_workspace_tag(&format!("ws-{}", "a".repeat(MAX_WORKSPACE_TAG_LEN - 3)))
                .is_ok(),
            "exactly at the bound"
        );
    }

    /// The wire generation stays 67: P7 is additive and a future minor may never move the major.
    #[test]
    #[allow(clippy::assertions_on_constants)]
    fn the_wire_generation_is_still_67() {
        assert_eq!(PROTOCOL_VERSION, 67);
        assert!(PROTOCOL_MINOR >= 1);
    }
}
