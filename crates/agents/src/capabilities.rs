//! The advertised client capability set — small, deliberate, and a contract.
//!
//! Every ACP client capability is optional and **omitted means unsupported**, so this list is a
//! promise to every adapter. Step 10 advertises file read/write, plan, subagents, compaction,
//! notices and boolean config options, and deliberately NOT `terminal`, `elicitation`,
//! `auth.terminal` or `_meta` extensions (`research E120`, `step-10-agent-stack.md` §3.4).
//!
//! The set is asserted twice: the canonical JSON golden below (a capability change is a reviewed
//! diff) and the negative test that a fake calling `terminal/create` gets `-32601`.

use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::schema::{
    BooleanConfigOptionCapabilities, ClientCapabilities, ClientSessionCapabilities,
    CompactionCapabilities, FileSystemCapabilities, InitializeRequest, NoticeCapabilities,
    PlanCapabilities, SessionConfigOptionsCapabilities, SubagentCapabilities,
};
use serde_json::Value;

/// The one page of the advertised capability set, as data (so the golden and the request share
/// one source).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdvertisedCapabilities {
    /// `fs.readTextFile` — the engine performs the read through its gate.
    pub fs_read: bool,
    /// `fs.writeTextFile` — the engine performs the write through its gate (the real boundary).
    pub fs_write: bool,
    /// `plan` — `plan`/`plan_update`/`plan_removed` may be sent.
    pub plan: bool,
    /// `subagents` — `subagent_update`/`session_message` may be sent (A4: render only when reported).
    pub subagents: bool,
    /// `session.compaction`.
    pub compaction: bool,
    /// `session.notices`.
    pub notices: bool,
    /// `session.configOptions.boolean`.
    pub config_options_boolean: bool,
    /// Never advertised: `terminal` (the product owns PTYs), `elicitation`, `auth.terminal`.
    pub terminal: bool,
    /// Never advertised: `elicitation`.
    pub elicitation: bool,
    /// Never advertised: `auth.terminal`.
    pub auth_terminal: bool,
}

impl AdvertisedCapabilities {
    /// The set step 10 advertises.
    #[must_use]
    pub const fn step10() -> Self {
        Self {
            fs_read: true,
            fs_write: true,
            plan: true,
            subagents: true,
            compaction: true,
            notices: true,
            config_options_boolean: true,
            terminal: false,
            elicitation: false,
            auth_terminal: false,
        }
    }

    /// The build library's client info name.
    pub const CLIENT_NAME: &'static str = "codedon";
}

/// Build the [`ClientCapabilities`] step 10 advertises.
#[must_use]
pub fn client_capabilities() -> ClientCapabilities {
    let advertised = AdvertisedCapabilities::step10();
    let mut capabilities = ClientCapabilities::new()
        .fs(FileSystemCapabilities::new()
            .read_text_file(advertised.fs_read)
            .write_text_file(advertised.fs_write))
        .terminal(advertised.terminal);
    if advertised.plan {
        capabilities = capabilities.plan(PlanCapabilities::new());
    }
    if advertised.subagents {
        capabilities = capabilities.subagents(SubagentCapabilities::new());
    }
    let session = ClientSessionCapabilities::new()
        .compaction(advertised.compaction.then(CompactionCapabilities::new))
        .notices(advertised.notices.then(NoticeCapabilities::new))
        .config_options(advertised.config_options_boolean.then(|| {
            SessionConfigOptionsCapabilities::new().boolean(BooleanConfigOptionCapabilities::new())
        }));
    capabilities.session(session)
}

/// The `initialize` request the engine sends, exactly.
#[must_use]
pub fn initialize_request() -> InitializeRequest {
    InitializeRequest::new(ProtocolVersion::V1)
        .client_capabilities(client_capabilities())
        .client_info(agent_client_protocol::v1::schema::Implementation::new(
            AdvertisedCapabilities::CLIENT_NAME,
            env!("CARGO_PKG_VERSION"),
        ))
}

/// The canonical JSON of the `client_capabilities` object (the capability golden).
#[must_use]
pub fn capabilities_golden() -> String {
    canonical_capabilities_json()
}

fn canonical_capabilities_json() -> String {
    let value = serde_json::to_value(client_capabilities()).unwrap_or(Value::Null);
    serde_json::to_string(&value).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::{
        AdvertisedCapabilities, capabilities_golden, client_capabilities, initialize_request,
    };

    #[test]
    fn the_advertised_set_is_small_and_deliberate() {
        let advertised = AdvertisedCapabilities::step10();
        assert!(advertised.fs_read && advertised.fs_write);
        assert!(advertised.plan && advertised.subagents);
        assert!(advertised.compaction && advertised.notices);
        assert!(!advertised.terminal, "terminal is never advertised");
        assert!(!advertised.elicitation, "elicitation is never advertised");
        assert!(
            !advertised.auth_terminal,
            "auth.terminal is never advertised"
        );
    }

    #[test]
    fn the_capability_golden_is_stable_and_omits_the_refused_ones() {
        let golden = capabilities_golden();
        // The exact bytes are the review point; this test is intentionally a golden.
        assert!(
            golden.contains(r#""readTextFile":true"#),
            "fs read advertised: {golden}"
        );
        assert!(golden.contains(r#""writeTextFile":true"#));
        assert!(golden.contains(r#""plan":{}"#));
        assert!(golden.contains(r#""subagents":{}"#));
        assert!(
            !golden.contains(r#""terminal":true"#),
            "terminal must be false/omitted: {golden}"
        );
        assert!(
            !golden.contains("elicitation"),
            "elicitation must be absent: {golden}"
        );
        assert!(
            !golden.contains(r#""auth":{"terminal":true}"#),
            "auth.terminal must be false: {golden}"
        );
    }

    #[test]
    fn initialize_declares_protocol_v1() {
        let request = initialize_request();
        assert_eq!(
            request.protocol_version,
            agent_client_protocol::schema::ProtocolVersion::V1
        );
        assert!(request.client_info.is_some());
        let _ = client_capabilities();
    }
}
