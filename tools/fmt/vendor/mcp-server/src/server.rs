//! JSON-RPC 2.0 framing and the MCP lifecycle / tools / resources / prompts / completion methods,
//! in both protocol eras.
//!
//! **Legacy** (a `2025-06-18`-and-earlier session): the `initialize` handshake negotiates a
//! revision, the lifecycle exists, and results keep their historical shape.
//!
//! **Modern** (the stateless `2026-07-28` revision): every request declares its revision in
//! `params._meta["io.modelcontextprotocol/protocolVersion"]` and its capabilities in
//! `io.modelcontextprotocol/clientCapabilities`; there is no handshake and no session, results
//! carry `resultType: "complete"` and the cacheable ones `ttlMs`/`cacheScope`, and
//! `server/discover` reports the surface. A request without that metadata is served as legacy,
//! which is what an `initialize`-era client sends.
//!
//! Era selection is per request, so one process serves both kinds of client on the same stdio
//! stream (specification/2026-07-28/basic/versioning.md "Backward Compatibility").

use std::io::{BufRead, Write};

use serde_json::{Map, Value, json};

use crate::content::{Contents, text_result};
use crate::schema::{check_arguments, check_prompt_arguments};

/// The newest **legacy** protocol revision we speak; offered at `initialize` when the client asks
/// for one we don't know.
pub const PROTOCOL_VERSION: &str = "2025-06-18";
/// The legacy session-era revisions `initialize` negotiates, newest first.
pub const SUPPORTED_VERSIONS: &[&str] = &[PROTOCOL_VERSION, "2025-03-26", "2024-11-05"];
/// The modern stateless revision: per-request `_meta` metadata instead of a handshake.
pub const MODERN_VERSION: &str = "2026-07-28";
/// Per-request `_meta` field naming the protocol revision (2026-07-28, required on every request).
pub const PROTOCOL_VERSION_META: &str = "io.modelcontextprotocol/protocolVersion";
/// Per-request `_meta` field naming the client's capabilities (2026-07-28, required on every request).
pub const CLIENT_CAPABILITIES_META: &str = "io.modelcontextprotocol/clientCapabilities";
/// Per-response `_meta` field identifying the server (2026-07-28, per-response protocol fields).
pub const SERVER_INFO_META: &str = "io.modelcontextprotocol/serverInfo";
/// `UnsupportedProtocolVersionError` (2026-07-28 `basic/versioning`, protocol version negotiation).
pub const UNSUPPORTED_VERSION_CODE: i64 = -32022;
/// `ttlMs` on the modern cacheable results: this server's tool/resource surface is static until a
/// rebuild, and every result is identical for every caller, so the cache scope is `public`.
pub const CACHE_TTL_MS: u64 = 300_000;

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const INTERNAL_ERROR: i64 = -32603;
const RESOURCE_NOT_FOUND: i64 = -32002;

/// Most messages in one JSON-RPC batch.
const MAX_BATCH: usize = 1000;
/// Most suggestions in one `completion/complete` reply (the MCP limit).
const MAX_COMPLETIONS: usize = 100;

/// The era one request is served in, selected by its per-request `_meta` (2026-07-28) or by the
/// absence of it (legacy).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Era {
    Legacy,
    Modern,
}

/// One JSON-RPC error a method may return: the code, its message, and the optional `data` object
/// (only `UnsupportedProtocolVersionError` carries one today).
struct Failure {
    code: i64,
    message: String,
    data: Option<Value>,
}

impl Failure {
    fn new(code: i64, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), data: None }
    }

    fn with_data(code: i64, message: impl Into<String>, data: Value) -> Self {
        Self { code, message: message.into(), data: Some(data) }
    }
}

/// What `completion/complete` asks about: a prompt by its name, or a resource by its URI or URI
/// template.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reference<'a> {
    Prompt(&'a str),
    Resource(&'a str),
}

/// An app's tools, served by [`Server`].
pub trait Tools {
    /// What every client is told at `initialize` and at `server/discover`.
    fn instructions(&self) -> String;
    /// Every tool's definition ([`crate::tool`]), as `tools/list` serves it now.
    fn list(&mut self) -> Vec<Value>;
    /// Run tool `name`. The server calls it right after the [`Tools::list`] its arguments were
    /// checked against ([`crate::check_arguments`]), so it runs the tool as that listing defined
    /// it. Failures are tool results with `isError: true` ([`crate::text_result`]); it never
    /// panics on hostile arguments.
    fn call(&mut self, name: &str, args: &Value) -> Value;
    /// The resources `resources/list` serves (MCP `Resource`: uri, name, description, mimeType).
    fn resources(&self) -> Vec<Value> {
        Vec::new()
    }
    /// The resource templates `resources/templates/list` serves (MCP `ResourceTemplate`:
    /// uriTemplate, name, description, mimeType). A URI made from one is read with
    /// [`Tools::read_resource`].
    fn resource_templates(&self) -> Vec<Value> {
        Vec::new()
    }
    /// The contents of resource `uri`: `None` when there is no such resource, `Err` when it could
    /// not be read now.
    fn read_resource(&mut self, uri: &str) -> Option<Result<Contents, String>> {
        let _ = uri;
        None
    }
    /// The prompts `prompts/list` serves (MCP `Prompt`: name, title, description, arguments).
    fn prompts(&self) -> Vec<Value> {
        Vec::new()
    }
    /// Prompt `name` filled in with `args` (MCP `GetPromptResult`: description, messages). The
    /// server calls it only for a listed prompt, with `args` checked against that listing: an
    /// object of strings with every required argument and no other. `Err` is an internal error.
    fn get_prompt(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        let _ = args;
        Err(format!("prompt `{name}` cannot be filled in"))
    }
    /// What argument `argument` of `reference` could be, given what has been typed (`value`).
    /// Asked only of an app that serves prompts or resource templates; a prompt reference is
    /// always a listed prompt. The reply holds the first 100.
    fn complete(&mut self, reference: Reference<'_>, argument: &str, value: &str) -> Vec<String> {
        let _ = (reference, argument, value);
        Vec::new()
    }
}

/// Who the server says it is at `initialize` and in the modern `_meta.serverInfo`, and the longest
/// request line it reads.
#[derive(Clone, Copy, Debug)]
pub struct Info {
    pub name: &'static str,
    pub title: &'static str,
    pub version: &'static str,
    /// Longest accepted request line, in bytes; a longer one is refused in bounded space.
    pub max_line: usize,
}

/// Opt-in behaviour for apps with their own conventions; `Options::default()` is what [`Server::new`]
/// does. Set with [`Server::with_options`].
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Sent as `serverInfo.websiteUrl` at `initialize` (MCP 2025-06-18) when set.
    pub website_url: Option<String>,
    /// Report a `tools/call` whose arguments fail the check against the tool's schema, or whose
    /// tool is unknown, as a tool result with `isError: true` and the message as text, not as a
    /// JSON-RPC -32602 error. For apps whose clients read every tool failure from the result.
    pub tool_errors_as_results: bool,
    /// Refuse a request whose `id` is neither a string nor a number (JSON-RPC 2.0) with -32600 and
    /// a null id, instead of echoing the id back.
    pub strict_request_ids: bool,
}

/// An MCP server over the app's [`Tools`].
pub struct Server<T: Tools> {
    info: Info,
    options: Options,
    tools: T,
    initialized: bool,
}

fn error(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message.into()}})
}

fn error_from(id: Value, failure: Failure) -> Value {
    let mut error = json!({"code": failure.code, "message": failure.message});
    if let Some(data) = failure.data {
        error["data"] = data;
    }
    json!({"jsonrpc": "2.0", "id": id, "error": error})
}

/// Every revision this server can serve, newest first: the modern one, then the legacy ones
/// `initialize` negotiates. `server/discover` advertises it and `-32022` reports it as `supported`.
fn advertised_versions() -> Value {
    let mut versions = vec![MODERN_VERSION];
    versions.extend_from_slice(SUPPORTED_VERSIONS);
    json!(versions)
}

/// The era of one request, from its per-request `_meta` (2026-07-28 `basic/index` "Per-request
/// protocol fields"). A request with no object `params`, no `_meta`, or no protocol-version field
/// is legacy: that is what every `initialize`-era client looks like on the wire, and a dual-era
/// server must not break it (`basic/versioning` "Backward Compatibility").
///
/// A version this server does not implement, including a newer one, is
/// `UnsupportedProtocolVersionError`: code -32022 with `data.supported` and `data.requested`
/// (`basic/versioning` "Protocol Version Negotiation"). Required `_meta` that is missing or has
/// the wrong type is -32602. A malformed `_meta` is an error reply, never a panic.
fn request_era(params: &Value) -> Result<Era, Failure> {
    let Value::Object(params) = params else {
        // Non-object `params` was tolerated before the dual-era layer and still is: no client
        // that sends it can be declaring a modern revision.
        return Ok(Era::Legacy);
    };
    let Some(meta) = params.get("_meta") else { return Ok(Era::Legacy) };
    let Value::Object(meta) = meta else {
        if meta.is_null() {
            return Ok(Era::Legacy);
        }
        return Err(Failure::new(INVALID_PARAMS, "params._meta must be an object"));
    };
    let Some(version) = meta.get(PROTOCOL_VERSION_META) else { return Ok(Era::Legacy) };
    let Value::String(version) = version else {
        if version.is_null() {
            // An explicit null is treated like an absent field, as the Python dual-era server does.
            return Ok(Era::Legacy);
        }
        return Err(Failure::new(
            INVALID_PARAMS,
            format!("`{PROTOCOL_VERSION_META}` must be a string protocol version"),
        ));
    };
    if version.is_empty() {
        return Err(Failure::new(INVALID_PARAMS, format!("`{PROTOCOL_VERSION_META}` must be a string protocol version")));
    }
    if version == MODERN_VERSION {
        return modern_era(meta);
    }
    if SUPPORTED_VERSIONS.contains(&version.as_str()) {
        return Ok(Era::Legacy);
    }
    Err(Failure::with_data(
        UNSUPPORTED_VERSION_CODE,
        "Unsupported protocol version",
        json!({"supported": advertised_versions(), "requested": version}),
    ))
}

/// A `2026-07-28` request must also carry the client capabilities: required per-request metadata
/// that is missing or not an object is -32602.
fn modern_era(meta: &Map<String, Value>) -> Result<Era, Failure> {
    match meta.get(CLIENT_CAPABILITIES_META) {
        Some(Value::Object(_)) => Ok(Era::Modern),
        Some(Value::Null) | None => Err(Failure::new(
            INVALID_PARAMS,
            format!(
                "a {MODERN_VERSION} request must carry `{CLIENT_CAPABILITIES_META}` in params._meta \
                 (required per-request field)"
            ),
        )),
        Some(_) => Err(Failure::new(INVALID_PARAMS, format!("`{CLIENT_CAPABILITIES_META}` must be an object"))),
    }
}

/// One message read from a newline-delimited stream by [`read_message`].
#[derive(Debug, PartialEq, Eq)]
pub enum Incoming {
    /// A line to handle ([`Server::handle_line`]), without its newline.
    Line(String),
    /// A line refused unread (too long, not UTF-8): the error reply to send for it.
    Refused(String),
}

/// Read the next line of newline-delimited JSON-RPC from `input`; `None` once it closes. A line
/// longer than `max_line` is consumed in bounded space, so a client cannot exhaust memory by
/// sending an arbitrarily long request without a newline, and an unterminated last line counts.
pub fn read_message(input: &mut impl BufRead, max_line: usize) -> std::io::Result<Option<Incoming>> {
    let mut line = Vec::new();
    let mut oversized = false;
    let mut received = false;
    loop {
        let chunk = input.fill_buf()?;
        if chunk.is_empty() {
            break;
        }
        let count = chunk.iter().position(|&byte| byte == b'\n').map_or(chunk.len(), |i| i + 1);
        let newline = chunk[count - 1] == b'\n';
        let content_len = count - usize::from(newline);
        if !oversized {
            if line.len().saturating_add(content_len) > max_line {
                oversized = true;
                line.clear();
            } else {
                line.extend_from_slice(&chunk[..content_len]);
            }
        }
        input.consume(count);
        received = true;
        if newline {
            break;
        }
    }
    if !received {
        return Ok(None);
    }
    if oversized {
        return Ok(Some(Incoming::Refused(error(Value::Null, INVALID_REQUEST, "request too large").to_string())));
    }
    Ok(Some(match String::from_utf8(line) {
        Ok(line) => Incoming::Line(line),
        // Not UTF-8: answer with a parse error and keep serving.
        Err(_) => Incoming::Refused(error(Value::Null, PARSE_ERROR, "parse error: input is not UTF-8").to_string()),
    }))
}

/// The JSON-RPC response to request `id`, as [`Server::handle`] sends it.
pub fn response(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

impl<T: Tools> Server<T> {
    pub fn new(info: Info, tools: T) -> Self {
        Self { info, options: Options::default(), tools, initialized: false }
    }
    /// This server with `options` ([`Options`]) in place of the defaults.
    #[must_use]
    pub fn with_options(mut self, options: Options) -> Self {
        self.options = options;
        self
    }
    pub fn tools(&mut self) -> &mut T {
        &mut self.tools
    }
    pub fn is_initialized(&self) -> bool {
        self.initialized
    }

    /// Serve newline-delimited JSON-RPC until `input` closes. Only protocol messages go to
    /// `output`; diagnostics belong on stderr. Consume oversized lines in bounded space so a
    /// client cannot exhaust memory by sending an arbitrarily long request without a newline.
    pub fn serve(&mut self, mut input: impl BufRead, mut output: impl Write) -> std::io::Result<()> {
        while let Some(incoming) = read_message(&mut input, self.info.max_line)? {
            let reply = match incoming {
                Incoming::Line(line) => self.handle_line(&line),
                Incoming::Refused(reply) => Some(reply),
            };
            if let Some(reply) = reply {
                output.write_all(reply.as_bytes())?;
                output.write_all(b"\n")?;
                output.flush()?;
            }
        }
        Ok(())
    }

    /// One line in, at most one line out (notifications get no reply).
    pub fn handle_line(&mut self, line: &str) -> Option<String> {
        // Check the raw input before trimming: a huge whitespace prefix is still a huge line.
        if line.len() > self.info.max_line {
            return Some(error(Value::Null, INVALID_REQUEST, "request too large").to_string());
        }
        let line = line.trim();
        if line.is_empty() {
            return None;
        }
        let reply = match serde_json::from_str::<Value>(line) {
            Ok(Value::Array(batch)) if batch.is_empty() => Some(error(Value::Null, INVALID_REQUEST, "empty batch")),
            Ok(Value::Array(batch)) if batch.len() > MAX_BATCH => Some(error(Value::Null, INVALID_REQUEST, "batch too large")),
            Ok(Value::Array(batch)) => {
                let replies: Vec<Value> = batch.into_iter().filter_map(|m| self.handle(m)).collect();
                (!replies.is_empty()).then_some(Value::Array(replies))
            }
            Ok(msg) => self.handle(msg),
            Err(e) => Some(error(Value::Null, PARSE_ERROR, format!("parse error: {e}"))),
        };
        reply.map(|r| r.to_string())
    }

    pub fn handle(&mut self, msg: Value) -> Option<Value> {
        let Value::Object(o) = &msg else { return Some(error(Value::Null, INVALID_REQUEST, "message must be an object")) };
        let id = o.get("id").cloned();
        let Some(method) = o.get("method").and_then(Value::as_str) else {
            // A response to a request of ours (we send none) or junk.
            if o.contains_key("result") || o.contains_key("error") {
                return None;
            }
            let echoed = match id {
                Some(id) if !self.options.strict_request_ids || id.is_string() || id.is_number() => id,
                _ => Value::Null,
            };
            return Some(error(echoed, INVALID_REQUEST, "missing `method`"));
        };
        // A malformed envelope must not dispatch a tool or change notification state.
        if o.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return Some(error(Value::Null, INVALID_REQUEST, "`jsonrpc` must be \"2.0\""));
        }
        let params = o.get("params").cloned().unwrap_or(Value::Null);
        let Some(id) = id else {
            if method == "notifications/initialized" {
                self.initialized = true;
            }
            return None;
        };
        if self.options.strict_request_ids && !(id.is_string() || id.is_number()) {
            return Some(error(Value::Null, INVALID_REQUEST, "`id` must be a string or number"));
        }
        // Era is selected per request, before the method runs, so a malformed or unsupported
        // version declaration is answered instead of dispatching anything.
        let era = match request_era(&params) {
            Ok(era) => era,
            Err(failure) => return Some(error_from(id, failure)),
        };
        Some(match self.request(method, &params, era) {
            Ok(r) => response(id, r),
            Err(failure) => error_from(id, failure),
        })
    }

    fn request(&mut self, method: &str, params: &Value, era: Era) -> Result<Value, Failure> {
        let modern = era == Era::Modern;
        match method {
            // `initialize` always selects legacy semantics, even when the request also carried
            // modern metadata (basic/versioning "An initialize request selects legacy semantics").
            // It negotiates only the legacy revisions, so a client asking for 2026-07-28 here gets
            // the newest legacy one back, and its result keeps the legacy shape.
            "initialize" => {
                let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or(PROTOCOL_VERSION);
                let version = if SUPPORTED_VERSIONS.contains(&asked) { asked } else { PROTOCOL_VERSION };
                let Info { name, title, version: server_version, .. } = self.info;
                let mut server_info = json!({"name": name, "title": title, "version": server_version});
                if let Some(url) = &self.options.website_url {
                    server_info["websiteUrl"] = json!(url);
                }
                Ok(json!({
                    "protocolVersion": version,
                    "capabilities": self.capabilities(),
                    "serverInfo": server_info,
                    "instructions": self.tools.instructions(),
                }))
            }
            "server/discover" => self.discover(modern),
            // Removed by the modern revision: answered on the legacy path only.
            "ping" if modern => Err(Failure::new(
                METHOD_NOT_FOUND,
                "method not found: ping (removed in protocol version 2026-07-28; the stateless \
                 transport has no ping and connection liveness is the transport's concern)",
            )),
            "ping" => Ok(json!({})),
            "logging/setLevel" => Err(Failure::new(
                METHOD_NOT_FOUND,
                "method not found: logging/setLevel (this server logs to stderr and exposes no \
                 log-level method; 2026-07-28 removed it and its per-request replacement \
                 `io.modelcontextprotocol/logLevel` is deprecated, SEP-2577)",
            )),
            // The tasks extension and the long-lived-subscription surface are deliberately not
            // implemented. Refused with the JSON-RPC unknown-method code and a reason, never faked
            // as a result (2026-07-28 changelog, major changes 4 and 6).
            "tasks/get" | "tasks/update" | "tasks/cancel" | "tasks/list" | "tasks/result" => Err(Failure::new(
                METHOD_NOT_FOUND,
                format!(
                    "method not found: {method} (the io.modelcontextprotocol/tasks extension is not \
                     implemented by this server; long work is a synchronous tool result, not a task \
                     handle, so returning one would be a claim this server cannot serve)"
                ),
            )),
            "subscriptions/listen" => Err(Failure::new(
                METHOD_NOT_FOUND,
                format!(
                    "method not found: {method} (resources are static snapshots with listChanged \
                     false, so there is nothing to stream)"
                ),
            )),
            "resources/subscribe" | "resources/unsubscribe" => Err(Failure::new(
                METHOD_NOT_FOUND,
                format!(
                    "method not found: {method} (resource subscriptions are not implemented: \
                     resources are static snapshots with listChanged false; 2026-07-28 replaced them \
                     with `subscriptions/listen`, which is likewise refused)"
                ),
            )),
            "tools/list" => {
                let result = json!({"tools": self.tools.list()});
                Ok(self.wrap(modern, result, true))
            }
            "tools/call" => {
                let name = params.get("name").and_then(Value::as_str).ok_or_else(|| Failure::new(INVALID_PARAMS, "missing tool `name`"))?;
                let args = match params.get("arguments") {
                    None | Some(Value::Null) => json!({}),
                    Some(a) => a.clone(),
                };
                if let Err(e) = check_arguments(&self.tools.list(), name, &args) {
                    return if self.options.tool_errors_as_results {
                        Ok(self.wrap(modern, text_result(e, true), false))
                    } else {
                        Err(Failure::new(INVALID_PARAMS, e))
                    };
                }
                let result = self.tools.call(name, &args);
                Ok(self.wrap(modern, result, false))
            }
            "resources/list" => {
                let result = json!({"resources": self.tools.resources()});
                Ok(self.wrap(modern, result, true))
            }
            "resources/templates/list" => {
                let result = json!({"resourceTemplates": self.tools.resource_templates()});
                Ok(self.wrap(modern, result, true))
            }
            "prompts/list" => {
                let result = json!({"prompts": self.tools.prompts()});
                Ok(self.wrap(modern, result, true))
            }
            "resources/read" => {
                let uri = params.get("uri").and_then(Value::as_str).unwrap_or("");
                match self.tools.read_resource(uri) {
                    None => {
                        // 2026-07-28 specifies -32602 for a missing resource (it was -32002 up to
                        // 2025-11-25); the legacy path keeps the old code and message.
                        let code = if modern { INVALID_PARAMS } else { RESOURCE_NOT_FOUND };
                        Err(Failure::new(code, format!("unknown resource `{uri}`")))
                    }
                    Some(Err(e)) => Err(Failure::new(INTERNAL_ERROR, e)),
                    Some(Ok(contents)) => {
                        let result = json!({"contents": [contents.block(uri)]});
                        Ok(self.wrap(modern, result, true))
                    }
                }
            }
            "prompts/get" if !self.tools.prompts().is_empty() => {
                let name = params.get("name").and_then(Value::as_str).ok_or_else(|| Failure::new(INVALID_PARAMS, "missing prompt `name`"))?;
                let args = match params.get("arguments") {
                    None | Some(Value::Null) => json!({}),
                    Some(a) => a.clone(),
                };
                check_prompt_arguments(&self.tools.prompts(), name, &args).map_err(|e| Failure::new(INVALID_PARAMS, e))?;
                let result = self.tools.get_prompt(name, &args).map_err(|e| Failure::new(INTERNAL_ERROR, e))?;
                Ok(self.wrap(modern, result, false))
            }
            "completion/complete" if self.completes() => {
                let reference = params.get("ref").unwrap_or(&Value::Null);
                let reference = match (reference.get("type").and_then(Value::as_str), reference.get("name"), reference.get("uri")) {
                    (Some("ref/prompt"), Some(Value::String(name)), _) => {
                        if !self.tools.prompts().iter().any(|p| p["name"] == name.as_str()) {
                            return Err(Failure::new(INVALID_PARAMS, format!("unknown prompt `{name}`")));
                        }
                        Reference::Prompt(name)
                    }
                    (Some("ref/resource"), _, Some(Value::String(uri))) => Reference::Resource(uri),
                    _ => {
                        return Err(Failure::new(
                            INVALID_PARAMS,
                            "`ref` must be a prompt's {type: ref/prompt, name} or a resource's {type: ref/resource, uri}",
                        ));
                    }
                };
                let argument = params.get("argument");
                let (Some(argument), Some(value)) =
                    (argument.and_then(|a| a.get("name")).and_then(Value::as_str), argument.and_then(|a| a.get("value")).and_then(Value::as_str))
                else {
                    return Err(Failure::new(INVALID_PARAMS, "`argument` must have a `name` and a `value`, both strings"));
                };
                let mut values = self.tools.complete(reference, argument, value);
                let total = values.len();
                values.truncate(MAX_COMPLETIONS);
                let result = json!({"completion": {"values": values, "total": total, "hasMore": total > MAX_COMPLETIONS}});
                Ok(self.wrap(modern, result, false))
            }
            _ => Err(Failure::new(METHOD_NOT_FOUND, format!("method not found: {method}"))),
        }
    }

    /// The `2026-07-28` `server/discover` result (schema `DiscoverResult`): `supportedVersions`,
    /// `capabilities`, `instructions`, the required `ttlMs`/`cacheScope`, and `_meta.serverInfo`.
    /// Only the modern era has it; a legacy client calls `initialize` instead.
    fn discover(&self, modern: bool) -> Result<Value, Failure> {
        if !modern {
            return Err(Failure::new(
                INVALID_PARAMS,
                format!(
                    "`server/discover` requires params._meta[\"{PROTOCOL_VERSION_META}\"] = \
                     \"{MODERN_VERSION}\" and `{CLIENT_CAPABILITIES_META}`; a legacy client uses \
                     `initialize` instead"
                ),
            ));
        }
        let result = json!({
            "supportedVersions": advertised_versions(),
            "capabilities": self.capabilities(),
            "instructions": self.tools.instructions(),
        });
        Ok(self.modern_result(result, true))
    }

    /// One result in the requested era: the legacy shape untouched, or the modern one with
    /// `resultType: "complete"`, `_meta.serverInfo`, and the cache hints on a cacheable operation.
    /// Modern-only fields sit beside the payload, never inside it, so a tool's output is the same
    /// text in both eras.
    fn wrap(&self, modern: bool, result: Value, cacheable: bool) -> Value {
        if modern { self.modern_result(result, cacheable) } else { result }
    }

    fn modern_result(&self, result: Value, cacheable: bool) -> Value {
        match result {
            Value::Object(mut object) => {
                object.insert("resultType".into(), json!("complete"));
                let mut meta = match object.get("_meta") {
                    Some(Value::Object(meta)) => meta.clone(),
                    _ => Map::new(),
                };
                meta.insert(SERVER_INFO_META.into(), self.server_info());
                object.insert("_meta".into(), Value::Object(meta));
                if cacheable {
                    object.insert("ttlMs".into(), json!(CACHE_TTL_MS));
                    object.insert("cacheScope".into(), json!("public"));
                }
                Value::Object(object)
            }
            // Every result this server builds is an object; an app result that is not is passed
            // through unchanged rather than invented into a wrapper.
            other => other,
        }
    }

    /// The server identity every modern result carries in `_meta.serverInfo`, mirroring the
    /// `serverInfo` of a legacy `initialize` reply.
    fn server_info(&self) -> Value {
        json!({"name": self.info.name, "title": self.info.title, "version": self.info.version})
    }

    /// What the server tells a client at `initialize` and `server/discover` that it serves: the
    /// tools always, and the rest only when the app has some.
    fn capabilities(&self) -> Value {
        let mut capabilities = json!({"tools": {"listChanged": false}});
        if !self.tools.resources().is_empty() || !self.tools.resource_templates().is_empty() {
            capabilities["resources"] = json!({"listChanged": false});
        }
        if !self.tools.prompts().is_empty() {
            capabilities["prompts"] = json!({"listChanged": false});
        }
        if self.completes() {
            capabilities["completions"] = json!({});
        }
        capabilities
    }

    /// Whether the app has arguments to complete: those of its prompts and resource templates.
    fn completes(&self) -> bool {
        !self.tools.prompts().is_empty() || !self.tools.resource_templates().is_empty()
    }
}
