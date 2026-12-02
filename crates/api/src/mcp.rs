//! MCP routes (schema revision 6, scaffold step 10).
//!
//! `POST /v1/mcp` is the Streamable HTTP mount itself (its body is MCP JSON-RPC framed by `rmcp`,
//! not these types); [`McpVerifyResponse`] is what `POST /v1/mcp/verify` reports after spawning the
//! real stdio binary and round-tripping it. That verify row is the evidence the mount is wired:
//! "the server loads" is measured, not promised.

use serde::{Deserialize, Serialize};

/// The negotiated era an MCP client ended up on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpEra {
    /// The legacy `initialize` lifecycle (`2025-11-25` and earlier).
    Legacy,
    /// The modern `server/discover` lifecycle (`2026-07-28`).
    Modern,
}

/// One tool-list digest (the tool surface is a contract, not a list).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpToolListDigest {
    /// The number of tools.
    pub count: u32,
    /// The FNV-1a-128 digest of the canonical sorted `name\0description` pairs.
    pub digest: String,
}

/// The counts and negotiation the verify row reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpVerifyResponse {
    /// `legacy` or `modern` (the era the verify client asked for; both must work).
    pub era: McpEra,
    /// The negotiated protocol version string.
    pub protocol_version: String,
    /// The tool count.
    pub tools: u32,
    /// The tool-list digest.
    pub tool_digest: String,
    /// The static resource count.
    pub resources: u32,
    /// The resource template count.
    pub templates: u32,
    /// The measured round-trip latency in milliseconds.
    pub latency_ms: u64,
    /// The server's own instructions version string.
    pub instructions_version: String,
}

/// `GET /v1/mcp` — the mount's status row (the UI's MCP card).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpStatusResponse {
    /// True when the HTTP mount is installed.
    pub mounted: bool,
    /// The mount path.
    pub endpoint: String,
    /// The tool-list digest (the same value the golden pins).
    pub tool_digest: String,
    /// The tool count.
    pub tools: u32,
    /// The resource and template counts.
    pub resources: u32,
    /// The template count.
    pub templates: u32,
    /// The refusals this server implements with a reason (never fabricated results).
    pub refusals: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::{McpEra, McpStatusResponse};

    #[test]
    fn the_era_names_are_the_wire_strings() {
        assert_eq!(
            serde_json::to_string(&McpEra::Modern).expect("json"),
            "\"modern\""
        );
        assert_eq!(
            serde_json::to_string(&McpEra::Legacy).expect("json"),
            "\"legacy\""
        );
    }

    #[test]
    fn the_status_row_round_trips() {
        let status = McpStatusResponse {
            mounted: true,
            endpoint: "/v1/mcp".to_string(),
            tool_digest: "fnv1a128:00000000000000000000000000000000".to_string(),
            tools: 25,
            resources: 3,
            templates: 4,
            refusals: vec!["tasks/*".to_string()],
        };
        let json = serde_json::to_string(&status).expect("json");
        assert_eq!(
            serde_json::from_str::<McpStatusResponse>(&json).expect("parse"),
            status
        );
    }
}
