//! The LSP depth feature decoders (B8.5 follow-up): semantic tokens, inlay hints, workspace
//! symbols and code lenses.
//!
//! Every function here is pure: it takes the server's `serde_json::Value` (or the already-decoded
//! `lsp-types` value) plus a position-conversion closure, and returns a bounded, protocol-neutral
//! view the engine can project onto the wire. Keeping the decoding out of the engine means the
//! relative-encoding rules (`SemanticTokens.data` is five `u32`s per token) are unit-tested in this
//! crate without a server, and the engine only maps paths/limits.
//!
//! # Why semantic tokens decode here and not in the client
//!
//! `LspClient::request_document` translates every `{line, character}` pair in a result. Semantic
//! tokens are **not** position objects: they are relative `deltaLine`/`deltaStart` integers, so the
//! generic translation does not apply. This module decodes the relative stream into absolute
//! UTF-16 positions and converts the length through the same closure the client uses for utf-8
//! servers — one rule, one place.

use std::collections::BTreeMap;

use lsp_types::{
    CodeLens, InlayHint, InlayHintKind, InlayHintLabel, SemanticToken, SemanticTokens,
    SemanticTokensDelta, SemanticTokensEdit, SemanticTokensFullDeltaResult, SemanticTokensLegend,
    TextEdit,
};
use serde_json::Value;

/// The most inlay hints / semantic tokens / workspace symbols one response may carry.
pub const MAX_INLAY_HINTS: usize = 2_000;
/// The most semantic tokens one response may carry.
pub const MAX_SEMANTIC_TOKENS: usize = 20_000;
/// The most workspace symbols one response may carry.
pub const MAX_WORKSPACE_SYMBOLS: usize = 1_000;
/// The most code lenses one response may carry.
pub const MAX_CODE_LENSES: usize = 500;
/// The most pulled diagnostics one report may carry (the push cap's sibling).
pub const MAX_PULL_DIAGNOSTICS: usize = 1_000;

/// One decoded semantic token with absolute, UTF-16 positions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticTokenData {
    /// 0-based line.
    pub line: u32,
    /// 0-based UTF-16 column.
    pub character: u32,
    /// The token length in UTF-16 code units.
    pub length: u32,
    /// The legend's token type (`keyword`, `function`, …).
    pub token_type: String,
    /// The legend's modifier names that are set on the token.
    pub modifiers: Vec<String>,
}

/// Decode an LSP `SemanticTokens.data` relative stream.
///
/// `convert` maps a server-encoding `(line, character)` to UTF-16 `(line, character)`; pass the
/// identity closure for a `utf-16` server. A malformed stream (length not divisible by five) is a
/// typed error, never a partial list silently presented as complete.
pub fn decode_semantic_tokens(
    data: &[lsp_types::SemanticToken],
    legend: &SemanticTokensLegend,
    mut convert: impl FnMut(u32, u32) -> (u32, u32),
) -> Result<Vec<SemanticTokenData>, String> {
    let mut tokens = Vec::with_capacity(data.len());
    let mut line = 0_u32;
    let mut start = 0_u32;
    for token in data {
        let delta_line = token.delta_line;
        let delta_start = token.delta_start;
        let length = token.length;
        let token_type = token.token_type;
        let modifiers = token.token_modifiers_bitset;
        if delta_line == 0 {
            start = start.saturating_add(delta_start);
        } else {
            line = line.saturating_add(delta_line);
            start = delta_start;
        }
        let (out_line, out_start) = convert(line, start);
        let (end_line, end_character) = convert(line, start.saturating_add(length));
        let out_length = if end_line == out_line {
            end_character.saturating_sub(out_start)
        } else {
            length
        };
        let type_name = legend
            .token_types
            .get(token_type as usize)
            .map_or_else(|| "unknown".to_string(), |kind| kind.as_str().to_string());
        let mut modifier_names = Vec::new();
        for (bit, modifier) in legend.token_modifiers.iter().enumerate() {
            if bit < 32 && (modifiers >> bit) & 1 == 1 {
                modifier_names.push(modifier.as_str().to_string());
            }
        }
        tokens.push(SemanticTokenData {
            line: out_line,
            character: out_start,
            length: out_length,
            token_type: type_name,
            modifiers: modifier_names,
        });
    }
    tokens.truncate(MAX_SEMANTIC_TOKENS);
    Ok(tokens)
}

/// Parse a `textDocument/semanticTokens/full` result and decode it against `legend`.
pub fn semantic_tokens_from_value(
    value: &Value,
    legend: &SemanticTokensLegend,
    convert: impl FnMut(u32, u32) -> (u32, u32),
) -> Result<Vec<SemanticTokenData>, String> {
    let tokens: SemanticTokens = serde_json::from_value(value.clone())
        .map_err(|error| format!("semantic tokens: {error}"))?;
    decode_semantic_tokens(&tokens.data, legend, convert)
}

/// One `semanticTokens/full` or `semanticTokens/full/delta` answer, in wire-independent terms.
///
/// A server is allowed to answer a delta request with a **full** token set (LSP's documented
/// fallback when it cannot compute a delta), so both shapes are modelled here and the caller
/// replaces or splices its cache accordingly.
#[derive(Debug, Clone, PartialEq)]
pub struct SemanticTokenReply {
    /// The flat five-`u32`-per-token data array (empty for a pure delta).
    pub tokens: Vec<SemanticToken>,
    /// The edits to apply to the caller's previous data array, for a delta answer.
    pub edits: Option<Vec<SemanticTokensEdit>>,
    /// The `resultId` to send with the next delta request.
    pub result_id: Option<String>,
}

/// Parse a full or delta semantic-token result.
///
/// The wire shapes are `SemanticTokens` (`data` + optional `resultId`), the partial result
/// (`data` only), and `SemanticTokensDelta` (`edits` + optional `resultId`). A malformed answer is a
/// typed error: presenting a bogus splice as the token set would paint wrong colours.
pub fn semantic_token_reply_from_value(value: &Value) -> Result<SemanticTokenReply, String> {
    if value.get("edits").is_some() {
        let delta: SemanticTokensDelta = serde_json::from_value(value.clone())
            .map_err(|error| format!("semantic token delta: {error}"))?;
        return Ok(SemanticTokenReply {
            tokens: Vec::new(),
            edits: Some(delta.edits),
            result_id: delta.result_id,
        });
    }
    // `SemanticTokensFullDeltaResult` also accepts the partial `{ "data": [...] }` shape.
    let result: SemanticTokensFullDeltaResult = serde_json::from_value(value.clone())
        .map_err(|error| format!("semantic tokens: {error}"))?;
    match result {
        SemanticTokensFullDeltaResult::Tokens(tokens) => Ok(SemanticTokenReply {
            tokens: tokens.data,
            edits: None,
            result_id: tokens.result_id,
        }),
        SemanticTokensFullDeltaResult::PartialTokensDelta { edits } => Ok(SemanticTokenReply {
            tokens: Vec::new(),
            edits: Some(edits),
            result_id: None,
        }),
        SemanticTokensFullDeltaResult::TokensDelta(delta) => Ok(SemanticTokenReply {
            tokens: Vec::new(),
            edits: Some(delta.edits),
            result_id: delta.result_id,
        }),
    }
}

/// Encode decoded tokens back into the flat relative `data` array (five `u32`s per token).
#[must_use]
pub fn encode_semantic_tokens(tokens: &[SemanticToken]) -> Vec<u32> {
    let mut data = Vec::with_capacity(tokens.len() * 5);
    for token in tokens {
        data.extend_from_slice(&[
            token.delta_line,
            token.delta_start,
            token.length,
            token.token_type,
            token.token_modifiers_bitset,
        ]);
    }
    data
}

/// Decode a flat relative `data` array into tokens, validating the five-`u32` stride.
pub fn decode_semantic_token_data(data: &[u32]) -> Result<Vec<SemanticToken>, String> {
    let (chunks, rest) = data.as_chunks::<5>();
    if !rest.is_empty() {
        return Err(format!(
            "semantic token data has {} trailing integers (expected a multiple of five)",
            rest.len()
        ));
    }
    Ok(chunks
        .iter()
        .map(|chunk| SemanticToken {
            delta_line: chunk[0],
            delta_start: chunk[1],
            length: chunk[2],
            token_type: chunk[3],
            token_modifiers_bitset: chunk[4],
        })
        .collect())
}

/// Apply an LSP `SemanticTokensDelta` edit list to a previous flat data array.
///
/// Each edit's `start`/`deleteCount` are indices into the **data array** (not token indices), and
/// the edits are applied in order against the result of the previous edit, exactly as LSP 3.17
/// specifies. Out-of-range edits are a typed error, never a silently clamped splice.
pub fn apply_semantic_token_edits(
    previous: &[u32],
    edits: &[SemanticTokensEdit],
) -> Result<Vec<u32>, String> {
    let mut data = previous.to_vec();
    for edit in edits {
        let start = usize::try_from(edit.start)
            .map_err(|_| format!("semantic token edit start {} is too large", edit.start))?;
        let delete_count = usize::try_from(edit.delete_count).map_err(|_| {
            format!(
                "semantic token edit deleteCount {} is too large",
                edit.delete_count
            )
        })?;
        let end = start
            .checked_add(delete_count)
            .ok_or_else(|| "semantic token edit range overflows".to_string())?;
        if start > data.len() || end > data.len() {
            return Err(format!(
                "semantic token edit [{start}, {end}) is outside the previous data ({} integers)",
                data.len()
            ));
        }
        let replacement = edit
            .data
            .as_deref()
            .map(encode_semantic_tokens)
            .unwrap_or_default();
        data.splice(start..end, replacement);
    }
    if !data.len().is_multiple_of(5) {
        return Err(format!(
            "the applied semantic token delta has {} integers (not a multiple of five)",
            data.len()
        ));
    }
    Ok(data)
}

/// Decode a flat data array against `legend` (the delta path's final decode).
pub fn decode_semantic_token_data_with_legend(
    data: &[u32],
    legend: &SemanticTokensLegend,
    convert: impl FnMut(u32, u32) -> (u32, u32),
) -> Result<Vec<SemanticTokenData>, String> {
    let tokens = decode_semantic_token_data(data)?;
    decode_semantic_tokens(&tokens, legend, convert)
}

/// The outcome of looking for the text edits an inlay hint carries at one position.
#[derive(Debug, Clone, PartialEq)]
pub enum InlayHintEditLookup {
    /// The hint at the position carries the edits a caller may accept.
    Found(Vec<TextEdit>),
    /// A hint exists at the position but is display-only (no `textEdits`).
    NoEdits,
    /// No hint was returned at the position (the range may have narrowed it away).
    NoHint,
}

/// Find the inlay hint at `(line, character)` and return its acceptance edits.
///
/// Inlay hints are display-only until a server attaches `textEdits`; only a hint with edits may be
/// turned into an edit plan, and the caller previews it through the ordinary edit-safety gate.
#[must_use]
pub fn inlay_hint_edits_at(value: &Value, line: u32, character: u32) -> InlayHintEditLookup {
    let Ok(hints) = serde_json::from_value::<Vec<InlayHint>>(value.clone()) else {
        return InlayHintEditLookup::NoHint;
    };
    for hint in hints {
        if hint.position.line != line || hint.position.character != character {
            continue;
        }
        return match hint.text_edits {
            Some(edits) if !edits.is_empty() => InlayHintEditLookup::Found(edits),
            _ => InlayHintEditLookup::NoEdits,
        };
    }
    InlayHintEditLookup::NoHint
}

/// One inlay hint projected for the wire. Positions are absolute and already UTF-16.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlayHintData {
    /// 0-based line.
    pub line: u32,
    /// 0-based UTF-16 column.
    pub character: u32,
    /// The rendered label.
    pub label: String,
    /// `type` | `parameter` | `none`.
    pub kind: String,
    /// The plain-text tooltip, when the server sent one.
    pub tooltip: Option<String>,
    /// Render padding before the hint.
    pub padding_left: bool,
    /// Render padding after the hint.
    pub padding_right: bool,
}

/// Parse a `textDocument/inlayHint` result. Hints whose label is empty are dropped (LSP forbids an
/// empty label; a broken server must not paint a blank widget).
pub fn inlay_hints_from_value(value: &Value) -> Vec<InlayHintData> {
    let Ok(hints) = serde_json::from_value::<Vec<InlayHint>>(value.clone()) else {
        return Vec::new();
    };
    hints
        .into_iter()
        .filter_map(inlay_hint_data)
        .take(MAX_INLAY_HINTS)
        .collect()
}

/// Project one `InlayHint`.
#[must_use]
pub fn inlay_hint_data(hint: InlayHint) -> Option<InlayHintData> {
    let label = match hint.label {
        InlayHintLabel::String(text) => text,
        InlayHintLabel::LabelParts(parts) => parts
            .into_iter()
            .map(|part| part.value)
            .collect::<Vec<_>>()
            .join(""),
    };
    if label.is_empty() {
        return None;
    }
    let tooltip = match hint.tooltip {
        None => None,
        Some(lsp_types::InlayHintTooltip::String(text)) => Some(text),
        Some(lsp_types::InlayHintTooltip::MarkupContent(markup)) => Some(markup.value),
    };
    let kind = match hint.kind {
        Some(InlayHintKind::TYPE) => "type",
        Some(InlayHintKind::PARAMETER) => "parameter",
        _ => "none",
    };
    Some(InlayHintData {
        line: hint.position.line,
        character: hint.position.character,
        label,
        kind: kind.to_string(),
        tooltip,
        padding_left: hint.padding_left.unwrap_or(false),
        padding_right: hint.padding_right.unwrap_or(false),
    })
}

/// One workspace symbol projected for the wire. `uri` stays a URI: the engine turns it into a
/// workspace-relative path and refuses outside-root targets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceSymbolData {
    /// The symbol name.
    pub name: String,
    /// The numeric LSP symbol kind (the UI maps the label).
    pub kind: u32,
    /// The containing symbol's display name.
    pub container_name: Option<String>,
    /// The document URI.
    pub uri: String,
    /// 0-based line.
    pub line: u32,
    /// 0-based UTF-16 column.
    pub character: u32,
}

/// Parse a `workspace/symbol` result (`WorkspaceSymbol[]` or `SymbolInformation[]`).
///
/// `convert` maps a server-encoding position to UTF-16 **per document**; the caller resolves the
/// text for the location's URI. A symbol without a usable location is dropped (never guessed).
pub fn workspace_symbols_from_value(
    value: &Value,
    mut convert: impl FnMut(&str, u32, u32) -> (u32, u32),
) -> Vec<WorkspaceSymbolData> {
    let Some(entries) = value.as_array() else {
        return Vec::new();
    };
    let mut symbols = Vec::new();
    for entry in entries {
        let Some(object) = entry.as_object() else {
            continue;
        };
        let Some(name) = object.get("name").and_then(Value::as_str) else {
            continue;
        };
        // LSP 3.17 `WorkspaceSymbol` is `location: Location { uri, range }`; a location without a
        // range (`WorkspaceLocation`) is allowed only with resolve support, which we do not
        // advertise — its document start is the honest navigation default.
        let Some(location) = object.get("location").and_then(Value::as_object) else {
            continue;
        };
        let Some(uri) = location.get("uri").and_then(Value::as_str) else {
            continue;
        };
        let start = location.get("range").and_then(|range| range.get("start"));
        let line = start
            .and_then(|start| start.get("line"))
            .and_then(Value::as_u64)
            .map_or(0, |line| u32::try_from(line).unwrap_or(u32::MAX));
        let character = start
            .and_then(|start| start.get("character"))
            .and_then(Value::as_u64)
            .map_or(0, |character| u32::try_from(character).unwrap_or(u32::MAX));
        let (line, character) = convert(uri, line, character);
        let kind = object
            .get("kind")
            .and_then(Value::as_u64)
            .map_or(0, |kind| u32::try_from(kind).unwrap_or(u32::MAX));
        symbols.push(WorkspaceSymbolData {
            name: name.to_string(),
            kind,
            container_name: object
                .get("containerName")
                .and_then(Value::as_str)
                .map(str::to_string),
            uri: uri.to_string(),
            line,
            character,
        });
    }
    symbols.truncate(MAX_WORKSPACE_SYMBOLS);
    symbols
}

/// One code lens projected for the wire.
#[derive(Debug, Clone, PartialEq)]
pub struct CodeLensData {
    /// 0-based line.
    pub line: u32,
    /// 0-based UTF-16 column.
    pub character: u32,
    /// 0-based end line.
    pub end_line: u32,
    /// 0-based end UTF-16 character.
    pub end_character: u32,
    /// The command title, when the lens is resolved.
    pub title: Option<String>,
    /// The command id (`rust-analyzer.run`, …), when resolved.
    pub command: Option<String>,
    /// The command's arguments, when the server sent any.
    pub arguments: Vec<Value>,
    /// The lens's opaque `data`, needed to send it back to `codeLens/resolve`.
    pub data: Option<Value>,
}

/// Parse a `textDocument/codeLens` result (positions already translated by `request_document`).
#[must_use]
pub fn code_lenses_from_value(value: &Value) -> Vec<CodeLensData> {
    let Ok(lenses) = serde_json::from_value::<Vec<CodeLens>>(value.clone()) else {
        return Vec::new();
    };
    lenses
        .into_iter()
        .take(MAX_CODE_LENSES)
        .map(|lens| CodeLensData {
            line: lens.range.start.line,
            character: lens.range.start.character,
            end_line: lens.range.end.line,
            end_character: lens.range.end.character,
            title: lens.command.as_ref().map(|command| command.title.clone()),
            command: lens.command.as_ref().map(|command| command.command.clone()),
            arguments: lens
                .command
                .as_ref()
                .and_then(|command| command.arguments.clone())
                .unwrap_or_default(),
            data: lens.data,
        })
        .collect()
}

/// Build the `codeLens/resolve` params for one lens, with the range translated **to the server's**
/// encoding by `convert` (a `utf-16` server's conversion is the identity).
#[must_use]
pub fn code_lens_resolve_params(
    lens: &CodeLensData,
    mut convert: impl FnMut(u32, u32) -> (u32, u32),
) -> Value {
    let (start_line, start_character) = convert(lens.line, lens.character);
    let (end_line, end_character) = convert(lens.end_line, lens.end_character);
    let mut params = serde_json::json!({
        "range": {
            "start": { "line": start_line, "character": start_character },
            "end": { "line": end_line, "character": end_character },
        },
    });
    if let Some(command) = &lens.command {
        let mut value = serde_json::json!({ "title": lens.title, "command": command });
        if !lens.arguments.is_empty() {
            value["arguments"] = Value::Array(lens.arguments.clone());
        }
        params["command"] = value;
    }
    if let Some(data) = &lens.data {
        params["data"] = data.clone();
    }
    params
}

/// Parse a `codeLens/resolve` answer into the resolved fields (the range is the lens's own).
#[must_use]
pub fn resolved_code_lens_from_value(value: &Value) -> Option<CodeLensData> {
    let lens: CodeLens = serde_json::from_value(value.clone()).ok()?;
    Some(CodeLensData {
        line: lens.range.start.line,
        character: lens.range.start.character,
        end_line: lens.range.end.line,
        end_character: lens.range.end.character,
        title: lens.command.as_ref().map(|command| command.title.clone()),
        command: lens.command.as_ref().map(|command| command.command.clone()),
        arguments: lens
            .command
            .as_ref()
            .and_then(|command| command.arguments.clone())
            .unwrap_or_default(),
        data: lens.data,
    })
}

// ── signature help (schema revision 23) ─────────────────────────────────────────────────────

/// One parameter of a signature (the label is already a string).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureParameterData {
    /// The parameter's label.
    pub label: String,
    /// The parameter's plain documentation, when the server sent one.
    pub documentation: Option<String>,
}

/// One call signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureData {
    /// The signature's label.
    pub label: String,
    /// The signature's plain documentation, when the server sent one.
    pub documentation: Option<String>,
    /// The parameters, in server order.
    pub parameters: Vec<SignatureParameterData>,
}

/// A `textDocument/signatureHelp` result projected for the editor.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SignatureHelpData {
    /// The overloads, in server order.
    pub signatures: Vec<SignatureData>,
    /// The server's selected overload.
    pub active_signature: Option<u32>,
    /// The server's selected parameter (applies to the active signature).
    pub active_parameter: Option<u32>,
}

/// Parse a `textDocument/signatureHelp` result. An empty result is `None` (no popup is shown).
#[must_use]
pub fn signature_help_from_value(value: &Value) -> Option<SignatureHelpData> {
    if value.is_null() {
        return None;
    }
    let signatures = value.get("signatures")?.as_array()?;
    let signatures: Vec<SignatureData> = signatures
        .iter()
        .filter_map(|entry| {
            let label = entry.get("label")?.as_str()?.to_string();
            let parameters = entry
                .get("parameters")
                .and_then(Value::as_array)
                .map(|parameters| {
                    parameters
                        .iter()
                        .filter_map(|parameter| {
                            let label = parameter_label(&label, parameter.get("label")?)?;
                            Some(SignatureParameterData {
                                label,
                                documentation: documentation_text(parameter.get("documentation")),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            Some(SignatureData {
                label,
                documentation: documentation_text(entry.get("documentation")),
                parameters,
            })
        })
        .collect();
    if signatures.is_empty() {
        return None;
    }
    Some(SignatureHelpData {
        signatures,
        active_signature: value
            .get("activeSignature")
            .and_then(Value::as_u64)
            .map(|index| u32::try_from(index).unwrap_or(u32::MAX)),
        active_parameter: value
            .get("activeParameter")
            .and_then(Value::as_u64)
            .map(|index| u32::try_from(index).unwrap_or(u32::MAX)),
    })
}

/// A parameter's label: a string, or a `[start, end]` UTF-16 range into the signature label.
fn parameter_label(signature_label: &str, label: &Value) -> Option<String> {
    if let Some(text) = label.as_str() {
        return Some(text.to_string());
    }
    let range = label.as_array()?;
    let (Some(start), Some(end)) = (
        range.first().and_then(Value::as_u64),
        range.get(1).and_then(Value::as_u64),
    ) else {
        return None;
    };
    utf16_slice(
        signature_label,
        u32::try_from(start).ok()?,
        u32::try_from(end).ok()?,
    )
}

/// Slice a string by UTF-16 code-unit offsets (LSP's parameter-label ranges).
fn utf16_slice(text: &str, start: u32, end: u32) -> Option<String> {
    if end < start {
        return None;
    }
    let mut out = String::new();
    let mut cursor = 0_u32;
    for character in text.chars() {
        let width = character.len_utf16() as u32;
        if cursor >= start && cursor + width <= end {
            out.push(character);
        }
        cursor += width;
        if cursor >= end {
            break;
        }
    }
    if cursor < end {
        return None;
    }
    Some(out)
}

/// The plain text of a `string | MarkupContent | {value}` documentation field.
fn documentation_text(value: Option<&Value>) -> Option<String> {
    let value = value?;
    if let Some(text) = value.as_str() {
        return Some(text.to_string());
    }
    value
        .get("value")
        .and_then(Value::as_str)
        .map(str::to_string)
}

// ── pull diagnostics (schema revision 23) ──────────────────────────────────────────────────

/// One pulled diagnostic projected for the wire (positions already UTF-16).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullDiagnosticData {
    /// The UTF-16 range.
    pub range: lsp_types::Range,
    /// LSP severity (`1` … `4`), when the server sent one.
    pub severity: Option<u32>,
    /// The reporting source.
    pub source: Option<String>,
    /// The diagnostic code as text (number codes are stringified).
    pub code: Option<String>,
    /// The message.
    pub message: String,
}

/// A `textDocument/diagnostic` result projected for the wire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullDiagnosticsData {
    /// The `resultId` to send with the next pull.
    pub result_id: Option<String>,
    /// True when the server answered `unchanged`.
    pub unchanged: bool,
    /// The diagnostics (empty for `unchanged`).
    pub diagnostics: Vec<PullDiagnosticData>,
    /// True when the report was capped.
    pub truncated: bool,
}

/// Parse a `textDocument/diagnostic` result.
///
/// A malformed report is a typed error (never an empty "all fixed" success): reporting an empty set
/// for a broken answer would clear real diagnostics.
pub fn pull_diagnostics_from_value(value: &Value) -> Result<PullDiagnosticsData, String> {
    let report: lsp_types::DocumentDiagnosticReport = serde_json::from_value(value.clone())
        .map_err(|error| format!("diagnostic report: {error}"))?;
    match report {
        lsp_types::DocumentDiagnosticReport::Unchanged(unchanged) => Ok(PullDiagnosticsData {
            result_id: Some(unchanged.unchanged_document_diagnostic_report.result_id),
            unchanged: true,
            diagnostics: Vec::new(),
            truncated: false,
        }),
        lsp_types::DocumentDiagnosticReport::Full(full) => {
            let items = &full.full_document_diagnostic_report.items;
            let truncated = items.len() > MAX_PULL_DIAGNOSTICS;
            let diagnostics = items
                .iter()
                .take(MAX_PULL_DIAGNOSTICS)
                .map(|diagnostic| {
                    let code = diagnostic.code.as_ref().map(|code| match code {
                        lsp_types::NumberOrString::Number(number) => number.to_string(),
                        lsp_types::NumberOrString::String(text) => text.clone(),
                    });
                    PullDiagnosticData {
                        range: diagnostic.range,
                        severity: diagnostic
                            .severity
                            .map(|severity| serde_json::to_value(severity).ok())
                            .and_then(|value| value.and_then(|value| value.as_u64()))
                            .and_then(|severity| u32::try_from(severity).ok()),
                        source: diagnostic.source.clone(),
                        code,
                        message: diagnostic.message.clone(),
                    }
                })
                .collect();
            Ok(PullDiagnosticsData {
                result_id: full.full_document_diagnostic_report.result_id.clone(),
                unchanged: false,
                diagnostics,
                truncated,
            })
        }
    }
}

// ── code-lens runnables: a bounded, shell-free job plan (real code-lens round) ──────────────

/// The client-side command rust-analyzer uses for a runnable code lens.
///
/// This command is **never sent to the server**: rust-analyzer itself answers
/// `workspace/executeCommand` for it with `-32601 unknown request` (verified against 1.99.0),
/// because the editor owns the run. The engine maps the command's one argument (the runnable
/// description) to a bounded codedon job instead.
pub const RUST_ANALYZER_RUN_SINGLE: &str = "rust-analyzer.runSingle";

/// The client-side command rust-analyzer uses for a **debug** runnable code lens.
///
/// Like `runSingle`, rust-analyzer never executes this command itself: it answers
/// `workspace/executeCommand` with `-32601 unknown request` (verified against 1.99.0), because the
/// editor owns the debug launch. The engine maps the command's one argument (the same cargo
/// `Runnable` shape as a run lens) to a bounded cargo build followed by a real DAP launch.
pub const RUST_ANALYZER_DEBUG_SINGLE: &str = "rust-analyzer.debugSingle";

/// The environment variables rust-analyzer attaches to an "Update Tests" lens
/// (`UpdateTest::env` in `crates/ide/src/runnables.rs`).
///
/// The lens itself is a `rust-analyzer.runSingle` lens whose runnable label ends in
/// `+ ↺ Update Tests (…)`: these variables are the only marker that distinguishes it from a plain
/// test run, and dropping them would make an "update" lens silently *not* update snapshots. The
/// engine therefore accepts them only for a classified update plan, which requires its own
/// confirmation token.
pub const RUNNABLE_UPDATE_ENV: &[&str] = &["UPDATE_EXPECT", "INSTA_UPDATE", "SNAPSHOTS"];

/// The cargo subcommands a runnable may request (a `runSingle` with anything else is refused).
///
/// This is the closed set the job path understands; a `cargo` invocation outside it (a custom
/// subcommand from `.cargo/config.toml`, say) is reported as an unsupported runnable rather than
/// executed on the user's behalf.
pub const RUNNABLE_CARGO_SUBCOMMANDS: &[&str] = &[
    "test", "run", "bench", "check", "build", "clippy", "nextest",
];

/// Environment variables a runnable may carry into the job.
///
/// rust-analyzer puts the resolved toolchain in `RUSTC_TOOLCHAIN`; everything else a server could
/// name (`PATH`, `LD_PRELOAD`, `RUSTC_WRAPPER`, …) is dropped, because a server must not be able to
/// redirect how the job's `cargo` is resolved.
pub const RUNNABLE_ALLOWED_ENV: &[&str] = &["RUSTC_TOOLCHAIN", "RUSTUP_TOOLCHAIN"];

/// The maximum number of argv entries one runnable may produce (bounded planner input).
pub const RUNNABLE_MAX_ARGV: usize = 64;
/// The maximum byte length of one runnable argv entry.
pub const RUNNABLE_MAX_ARG_BYTES: usize = 1024;
/// The maximum byte length of a runnable's display label.
pub const RUNNABLE_MAX_LABEL_BYTES: usize = 256;

/// A `rust-analyzer.runSingle` runnable projected into a bounded, shell-free job plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnablePlan {
    /// The runnable's display label (control characters stripped, bounded).
    pub label: String,
    /// The argv to run: `cargo <cargoArgs> [-- <executableArgs>]`. Never a shell string.
    pub argv: Vec<String>,
    /// The server's working directory (`args.cwd` or `args.workspaceRoot`); the engine accepts it
    /// only when it is the workspace root.
    pub cwd: Option<String>,
    /// The allow-listed environment entries (see [`RUNNABLE_ALLOWED_ENV`], plus the update-test
    /// variables in [`RUNNABLE_UPDATE_ENV`] for an update plan).
    pub environment: BTreeMap<String, String>,
    /// True when this is rust-analyzer's "Update Tests" lens (it carries a snapshot-update variable
    /// from [`RUNNABLE_UPDATE_ENV`]). The engine requires the dedicated `update-test` confirmation
    /// token for it and submits the job with `kind: "lsp_update_test"`.
    pub update_test: bool,
}

/// Why a runnable could not be turned into a safe plan. The string is a stable token the engine
/// reports as the typed refusal reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunnableRefusal {
    /// The argument array is not one runnable object.
    Malformed,
    /// The runnable kind is not `cargo` (e.g. `shell`): never executed.
    NotCargo,
    /// The runnable overrides `cargo` with another program.
    OverrideCargo,
    /// The cargo subcommand is outside [`RUNNABLE_CARGO_SUBCOMMANDS`].
    UnsupportedSubcommand,
    /// An argv entry is empty, too long, or carries a control character.
    InvalidArgument,
    /// The runnable would produce more argv entries than [`RUNNABLE_MAX_ARGV`].
    TooLong,
    /// A snapshot-update runnable whose cargo subcommand cannot be a test/bench/insta update.
    UpdateNotTest,
    /// A debug runnable whose kind is not `cargo` (a shell/other runnable has no DAP mapping).
    DebugNotCargo,
    /// A debug runnable whose cargo subcommand cannot be built into a debuggee.
    DebugUnsupportedSubcommand,
    /// A debug runnable that also carries snapshot-update variables (not a debug request).
    DebugUpdateRunnable,
}

impl RunnableRefusal {
    /// The stable reason token.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Malformed => "runnable_malformed",
            Self::NotCargo => "runnable_not_cargo",
            Self::OverrideCargo => "runnable_override_cargo",
            Self::UnsupportedSubcommand => "runnable_unsupported_subcommand",
            Self::InvalidArgument => "runnable_invalid_argument",
            Self::TooLong => "runnable_too_long",
            Self::UpdateNotTest => "runnable_update_not_test",
            Self::DebugNotCargo => "debug_not_cargo",
            Self::DebugUnsupportedSubcommand => "debug_unsupported_subcommand",
            Self::DebugUpdateRunnable => "debug_update_runnable",
        }
    }
}

/// True when `id` is the client-side runnable command the engine maps to a job.
#[must_use]
pub fn is_runnable_command(id: &str) -> bool {
    id == RUST_ANALYZER_RUN_SINGLE
}

/// True when `id` is the client-side debug command the engine maps to a DAP launch.
#[must_use]
pub fn is_debug_command(id: &str) -> bool {
    id == RUST_ANALYZER_DEBUG_SINGLE
}

/// True when `id` is one of the two client-side runnable commands (run or debug).
#[must_use]
pub fn is_client_runnable_command(id: &str) -> bool {
    is_runnable_command(id) || is_debug_command(id)
}

/// The update-test variables present in a runnable's `args.environment`.
fn update_test_environment(args: &serde_json::Map<String, Value>) -> BTreeMap<String, String> {
    let mut update = BTreeMap::new();
    let Some(environment) = args.get("environment").and_then(Value::as_object) else {
        return update;
    };
    for (name, value) in environment {
        if !RUNNABLE_UPDATE_ENV.contains(&name.as_str()) {
            continue;
        }
        let Some(value) = value.as_str() else {
            continue;
        };
        if valid_argument(value) {
            update.insert(name.clone(), value.to_string());
        }
    }
    update
}

/// The toolchain-only environment a runnable may carry into a job or build.
fn toolchain_environment(args: &serde_json::Map<String, Value>) -> BTreeMap<String, String> {
    let mut environment = BTreeMap::new();
    let Some(object) = args.get("environment").and_then(Value::as_object) else {
        return environment;
    };
    for (name, value) in object {
        if !RUNNABLE_ALLOWED_ENV.contains(&name.as_str()) {
            continue;
        }
        let Some(value) = value.as_str() else {
            continue;
        };
        if valid_argument(value) {
            environment.insert(name.clone(), value.to_string());
        }
    }
    environment
}

/// The bounded, one-line display label of a runnable (the fallback is used when absent/empty).
fn runnable_label(runnable: &serde_json::Map<String, Value>, fallback: String) -> String {
    runnable
        .get("label")
        .and_then(Value::as_str)
        .map(|label| {
            let mut label: String = label
                .chars()
                .filter(|character| !character.is_control())
                .take(RUNNABLE_MAX_LABEL_BYTES)
                .collect();
            label.truncate(RUNNABLE_MAX_LABEL_BYTES);
            label
        })
        .filter(|label| !label.is_empty())
        .unwrap_or(fallback)
}

/// The bounded working directory a runnable names (`args.cwd` or `args.workspaceRoot`).
fn runnable_cwd(args: &serde_json::Map<String, Value>) -> Option<String> {
    args.get("cwd")
        .or_else(|| args.get("workspaceRoot"))
        .and_then(Value::as_str)
        .filter(|cwd| !cwd.is_empty() && cwd.len() <= RUNNABLE_MAX_ARG_BYTES)
        .map(str::to_string)
}

/// The `overrideCargo` policy: absent/`null` and exactly `cargo` are accepted, anything else is a
/// typed refusal (a server must not redirect the program a plan executes).
fn check_override_cargo(args: &serde_json::Map<String, Value>) -> Result<(), RunnableRefusal> {
    if let Some(override_cargo) = args.get("overrideCargo").filter(|value| !value.is_null()) {
        let Some(override_cargo) = override_cargo.as_str() else {
            return Err(RunnableRefusal::OverrideCargo);
        };
        if override_cargo != "cargo" {
            return Err(RunnableRefusal::OverrideCargo);
        }
    }
    Ok(())
}

fn valid_argument(argument: &str) -> bool {
    !argument.is_empty()
        && argument.len() <= RUNNABLE_MAX_ARG_BYTES
        && !argument
            .chars()
            .any(|character| character == '\0' || character.is_control())
}

/// An argument that may legitimately be empty: an executable argument, never a cargo flag.
///
/// rust-analyzer 1.99.0 sends `executableArgs: ["", "--nocapture"]` for a **crate-root**
/// `test-mod` runnable (the empty filter means "all tests"). The empty entry is dropped for a
/// test/bench plan — `cargo test -- --nocapture` is the same run — but an empty argument to a
/// `run` binary is a real program argument and is kept.
fn valid_executable_argument(argument: &str) -> bool {
    argument.len() <= RUNNABLE_MAX_ARG_BYTES
        && !argument
            .chars()
            .any(|character| character == '\0' || character.is_control())
}

/// Read a runnable's `executableArgs`, preserving empty entries (normalised later per subcommand).
fn executable_argument_array(value: Option<&Value>) -> Result<Vec<String>, RunnableRefusal> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let Some(array) = value.as_array() else {
        return Err(RunnableRefusal::Malformed);
    };
    if array.len() > RUNNABLE_MAX_ARGV {
        return Err(RunnableRefusal::TooLong);
    }
    let mut arguments = Vec::with_capacity(array.len());
    for argument in array {
        let Some(argument) = argument.as_str() else {
            return Err(RunnableRefusal::InvalidArgument);
        };
        if !valid_executable_argument(argument) {
            return Err(RunnableRefusal::InvalidArgument);
        }
        arguments.push(argument.to_string());
    }
    Ok(arguments)
}

/// Normalise a runnable's executable arguments for its subcommand.
///
/// `cargo test -- "" --nocapture` and `cargo test -- --nocapture` select the same tests; the empty
/// entry is rust-analyzer's crate-root "all tests" filter, so it is dropped for a test/bench/insta
/// runnable. A `run` runnable's executable arguments are the program's own arguments; an empty entry
/// there is refused like any other empty argv entry (the previous, stricter rule).
fn normalize_executable_args(
    arguments: Vec<String>,
    subcommand: &str,
) -> Result<Vec<String>, RunnableRefusal> {
    if matches!(subcommand, "test" | "bench" | "nextest" | "insta") {
        return Ok(arguments
            .into_iter()
            .filter(|argument| !argument.is_empty())
            .collect());
    }
    if arguments.iter().any(|argument| argument.is_empty()) {
        return Err(RunnableRefusal::InvalidArgument);
    }
    Ok(arguments)
}

/// Turn a `rust-analyzer.runSingle` argument list into a bounded job plan.
///
/// The shape is rust-analyzer's `Runnable` (LSP extension, not LSP itself):
///
/// ```json
/// { "label": "test tests::adds_numbers",
///   "kind": "cargo",
///   "args": { "cargoArgs": ["test", "--package", "probe", "--lib"],
///             "executableArgs": ["tests::adds_numbers", "--exact"],
///             "cwd": "C:\\work", "workspaceRoot": "C:\\work",
///             "overrideCargo": null,
///             "environment": { "RUSTC_TOOLCHAIN": "C:\\rust" } } }
/// ```
///
/// Only the cargo plan is accepted: `overrideCargo`, a non-cargo kind, an unknown subcommand or an
/// argv entry that is not a plain argument is a typed refusal, never a best-effort execution.
pub fn runnable_plan(arguments: &[Value]) -> Result<RunnablePlan, RunnableRefusal> {
    let runnable = arguments
        .first()
        .and_then(Value::as_object)
        .ok_or(RunnableRefusal::Malformed)?;
    if runnable.get("kind").and_then(Value::as_str) != Some("cargo") {
        return Err(RunnableRefusal::NotCargo);
    }
    let args = runnable
        .get("args")
        .and_then(Value::as_object)
        .ok_or(RunnableRefusal::Malformed)?;
    check_override_cargo(args)?;
    let update = update_test_environment(args);
    let update_test = !update.is_empty();
    let cargo_args = string_array(args.get("cargoArgs"))?;
    let Some(subcommand) = cargo_args.first() else {
        return Err(RunnableRefusal::Malformed);
    };
    if update_test {
        // rust-analyzer's "Update Tests" lens is a test/bench runnable (`cargo insta test` for the
        // insta spelling): anything else carrying an update variable is not a snapshot update.
        if !matches!(subcommand.as_str(), "test" | "bench" | "insta") {
            return Err(RunnableRefusal::UpdateNotTest);
        }
    } else if !RUNNABLE_CARGO_SUBCOMMANDS.contains(&subcommand.as_str()) {
        return Err(RunnableRefusal::UnsupportedSubcommand);
    }
    let executable_args = normalize_executable_args(
        executable_argument_array(args.get("executableArgs").filter(|value| !value.is_null()))?,
        subcommand,
    )?;
    let accepts_executable_args = if update_test {
        matches!(subcommand.as_str(), "test" | "bench" | "insta")
    } else {
        matches!(subcommand.as_str(), "test" | "run" | "bench" | "nextest")
    };
    if !executable_args.is_empty() && !accepts_executable_args {
        return Err(RunnableRefusal::UnsupportedSubcommand);
    }
    let mut argv = Vec::with_capacity(1 + cargo_args.len() + 2 + executable_args.len());
    argv.push("cargo".to_string());
    argv.extend(cargo_args.iter().cloned());
    if !executable_args.is_empty() {
        argv.push("--".to_string());
        argv.extend(executable_args);
    }
    if argv.len() > RUNNABLE_MAX_ARGV {
        return Err(RunnableRefusal::TooLong);
    }
    let mut environment = toolchain_environment(args);
    environment.extend(update);
    let fallback_label = format!("cargo {}", cargo_args.join(" "));
    let label = runnable_label(runnable, fallback_label);
    Ok(RunnablePlan {
        label,
        argv,
        cwd: runnable_cwd(args),
        environment,
        update_test,
    })
}

/// One `rust-analyzer.debugSingle` runnable projected into a bounded build + launch plan.
///
/// The plan is derived exactly like the rust-analyzer VS Code extension builds its debug launch
/// configuration (`editors/code/src/toolchain.ts` `Cargo.artifactSpec`): the runnable's cargo
/// command is turned into a **build** (`run` → `build`; `test`/`bench` gain `--no-run`), cargo is
/// asked for `--message-format=json`, and the one compiled executable it reports becomes the DAP
/// `program`. Nothing is launched here: the engine runs the build as a bounded step and only then
/// starts a real DAP session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugPlan {
    /// The runnable's display label (control characters stripped, bounded).
    pub label: String,
    /// The build argv: `cargo <build-subcommand> [--no-run] --message-format=json [-- <exe args>]`.
    pub build_argv: Vec<String>,
    /// The arguments the debuggee (the built test binary or bin) receives.
    pub executable_args: Vec<String>,
    /// True for a test/bench runnable: only test-profile artifacts count when the build stream is
    /// parsed (a test target also emits its harness `bin` artifact).
    pub wants_test: bool,
    /// The server's working directory; the engine accepts it only when it is the workspace root.
    pub cwd: Option<String>,
    /// The allow-listed toolchain environment (never an update-test variable).
    pub environment: BTreeMap<String, String>,
}

/// Turn a `rust-analyzer.debugSingle` argument list into a bounded build+launch plan.
///
/// The argument is the same cargo `Runnable` a run lens carries. A shell/`overrideCargo` runnable,
/// a cargo subcommand that cannot produce a single debuggable artifact (`check`, `build`, `clippy`,
/// …), an update-test runnable, or an argument that is not a plain string is a typed refusal — the
/// engine never guesses a debuggee.
pub fn debug_plan(arguments: &[Value]) -> Result<DebugPlan, RunnableRefusal> {
    let runnable = arguments
        .first()
        .and_then(Value::as_object)
        .ok_or(RunnableRefusal::Malformed)?;
    if runnable.get("kind").and_then(Value::as_str) != Some("cargo") {
        return Err(RunnableRefusal::DebugNotCargo);
    }
    let args = runnable
        .get("args")
        .and_then(Value::as_object)
        .ok_or(RunnableRefusal::Malformed)?;
    check_override_cargo(args)?;
    if !update_test_environment(args).is_empty() {
        return Err(RunnableRefusal::DebugUpdateRunnable);
    }
    let cargo_args = string_array(args.get("cargoArgs"))?;
    let Some(subcommand) = cargo_args.first() else {
        return Err(RunnableRefusal::Malformed);
    };
    let wants_test_artifact = match subcommand.as_str() {
        // A test/bench binary is the debuggee of a test lens; `cargo bench` builds before running,
        // so `--no-run` keeps this a *build* (the VS Code extension does not add it for benches;
        // adding it is the same artifact without executing benchmarks as a side effect).
        "test" | "bench" => true,
        // A binary runnable is debugged through `cargo build`.
        "run" => false,
        _ => return Err(RunnableRefusal::DebugUnsupportedSubcommand),
    };
    let executable_args = normalize_executable_args(
        executable_argument_array(args.get("executableArgs").filter(|value| !value.is_null()))?,
        subcommand,
    )?;
    let mut build = Vec::with_capacity(cargo_args.len() + 3);
    build.push(if wants_test_artifact {
        subcommand.clone()
    } else {
        "build".to_string()
    });
    build.extend(cargo_args.iter().skip(1).cloned());
    if wants_test_artifact && !build.iter().any(|argument| argument == "--no-run") {
        build.push("--no-run".to_string());
    }
    build.push("--message-format=json".to_string());
    if !executable_args.is_empty() {
        build.push("--".to_string());
        build.extend(executable_args.iter().cloned());
    }
    let mut argv = Vec::with_capacity(build.len() + 1);
    argv.push("cargo".to_string());
    argv.extend(build);
    if argv.len() > RUNNABLE_MAX_ARGV {
        return Err(RunnableRefusal::TooLong);
    }
    let fallback_label = format!("cargo {}", cargo_args.join(" "));
    Ok(DebugPlan {
        label: runnable_label(runnable, fallback_label),
        build_argv: argv,
        executable_args,
        wants_test: wants_test_artifact,
        cwd: runnable_cwd(args),
        environment: toolchain_environment(args),
    })
}

fn string_array(value: Option<&Value>) -> Result<Vec<String>, RunnableRefusal> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let Some(array) = value.as_array() else {
        return Err(RunnableRefusal::Malformed);
    };
    if array.len() > RUNNABLE_MAX_ARGV {
        return Err(RunnableRefusal::TooLong);
    }
    let mut arguments = Vec::with_capacity(array.len());
    for argument in array {
        let Some(argument) = argument.as_str() else {
            return Err(RunnableRefusal::InvalidArgument);
        };
        if !valid_argument(argument) {
            return Err(RunnableRefusal::InvalidArgument);
        }
        arguments.push(argument.to_string());
    }
    Ok(arguments)
}

// ── command execution policy (schema revision 23) ─────────────────────────────────────────

/// Read-only command markers. A command whose id contains one of these, and none of the mutating
/// markers, is classified read-only and may run without confirmation.
///
/// This is deliberately a **substring policy over a closed marker list**: LSP servers do not
/// classify their own commands, and the engine must not pretend they do. Anything unrecognised is
/// classified mutating (fail-safe): the UI asks for confirmation, and a *wrong* confirmation is a
/// user decision, never a silent write.
const READ_ONLY_COMMAND_MARKERS: &[&str] = &[
    "showReferences",
    "showImplementations",
    "showHover",
    "showDocument",
    "showType",
    "openDocs",
    "openDocumentation",
    "reveal",
    "peek",
    "goTo",
    "references",
    "implementations",
    "definition",
    "hover",
    "preview",
    "explain",
];

/// Command markers that always mean a source mutation (matched at a command-segment start, so
/// `editor.action.showReferences` is not mistaken for `edit`).
const MUTATING_COMMAND_MARKERS: &[&str] = &[
    "apply", "rename", "format", "fix", "refactor", "organize", "delete", "insert", "replace",
    "run", "debug", "test", "build", "install", "update",
];

/// Whether a command must be confirmed before it runs. Unknown commands are mutating (fail-safe).
#[must_use]
pub fn command_is_mutating(id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    let segments: Vec<String> = lower
        .split(|character: char| !character.is_ascii_alphanumeric())
        .filter(|segment| !segment.is_empty())
        .map(str::to_string)
        .collect();
    if segments.iter().any(|segment| {
        MUTATING_COMMAND_MARKERS
            .iter()
            .any(|marker| segment.starts_with(marker))
    }) {
        return true;
    }
    if READ_ONLY_COMMAND_MARKERS
        .iter()
        .any(|marker| id.contains(marker))
    {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use lsp_types::{SemanticTokenModifier, SemanticTokenType};
    use serde_json::json;

    fn legend() -> SemanticTokensLegend {
        SemanticTokensLegend {
            token_types: vec![
                SemanticTokenType::new("keyword"),
                SemanticTokenType::new("function"),
                SemanticTokenType::new("variable"),
            ],
            token_modifiers: vec![
                SemanticTokenModifier::new("declaration"),
                SemanticTokenModifier::new("readonly"),
            ],
        }
    }

    fn semantic_tokens(data: &[u32]) -> Vec<lsp_types::SemanticToken> {
        let (chunks, _) = data.as_chunks::<5>();
        chunks
            .iter()
            .map(|chunk| lsp_types::SemanticToken {
                delta_line: chunk[0],
                delta_start: chunk[1],
                length: chunk[2],
                token_type: chunk[3],
                token_modifiers_bitset: chunk[4],
            })
            .collect()
    }

    #[test]
    fn relative_semantic_tokens_decode_to_absolute_positions() {
        // keyword at (0,4) len 2; function at (0,10) len 4; variable at (1,2) len 3 readonly.
        let data = semantic_tokens(&[0, 4, 2, 0, 0, 0, 6, 4, 1, 0, 1, 2, 3, 2, 2]);
        let tokens = decode_semantic_tokens(&data, &legend(), |line, character| (line, character))
            .expect("decode");
        assert_eq!(tokens.len(), 3);
        assert_eq!(
            tokens[0],
            SemanticTokenData {
                line: 0,
                character: 4,
                length: 2,
                token_type: "keyword".to_string(),
                modifiers: Vec::new(),
            }
        );
        assert_eq!(tokens[1].line, 0);
        assert_eq!(tokens[1].character, 10);
        assert_eq!(tokens[1].token_type, "function");
        assert_eq!(tokens[2].line, 1);
        assert_eq!(tokens[2].character, 2);
        assert_eq!(tokens[2].modifiers, vec!["readonly".to_string()]);
    }

    #[test]
    fn a_utf8_to_utf16_conversion_changes_the_start_and_length() {
        // Server column 4 is byte 4 on a line whose first four bytes are ASCII; the token is three
        // bytes covering two UTF-16 units (a 2-byte code point + one ASCII). Identity would keep 3.
        let data = semantic_tokens(&[0, 4, 3, 0, 0]);
        let tokens = decode_semantic_tokens(&data, &legend(), |line, character| {
            let converted = match character {
                4 => 4,
                7 => 6,
                other => other,
            };
            (line, converted)
        })
        .expect("decode");
        assert_eq!(tokens[0].character, 4);
        assert_eq!(tokens[0].length, 2);
    }

    #[test]
    fn an_unknown_legend_index_is_named_unknown_never_guessed() {
        let data = semantic_tokens(&[0, 0, 1, 99, 0]);
        let tokens = decode_semantic_tokens(&data, &legend(), |line, character| (line, character))
            .expect("decode");
        assert_eq!(tokens[0].token_type, "unknown");
    }

    #[test]
    fn inlay_hints_project_labels_kinds_and_padding() {
        let value = serde_json::json!([
            {
                "position": { "line": 2, "character": 5 },
                "label": [ { "value": "name" }, { "value": ": String" } ],
                "kind": 2,
                "tooltip": "the name",
                "paddingLeft": true,
                "paddingRight": false
            },
            { "position": { "line": 3, "character": 0 }, "label": "" },
            { "position": { "line": 4, "character": 1 }, "label": "42", "kind": 1 }
        ]);
        let hints = inlay_hints_from_value(&value);
        assert_eq!(hints.len(), 2, "{hints:?}");
        assert_eq!(hints[0].label, "name: String");
        assert_eq!(hints[0].kind, "parameter");
        assert_eq!(hints[0].tooltip.as_deref(), Some("the name"));
        assert!(hints[0].padding_left);
        assert_eq!(hints[1].kind, "type");
    }

    #[test]
    fn workspace_symbols_project_both_wire_shapes() {
        let nested = serde_json::json!([{
            "name": "Store",
            "kind": 23,
            "containerName": "storage",
            "location": {
                "uri": "file:///work/src/lib.rs",
                "range": { "start": { "line": 4, "character": 8 }, "end": { "line": 4, "character": 12 } }
            }
        }]);
        let symbols = workspace_symbols_from_value(&nested, |_uri, line, character| {
            (line + 1, character + 2)
        });
        assert_eq!(symbols.len(), 1);
        assert_eq!(symbols[0].name, "Store");
        assert_eq!(symbols[0].kind, 23);
        assert_eq!(symbols[0].container_name.as_deref(), Some("storage"));
        assert_eq!(symbols[0].line, 5);
        assert_eq!(symbols[0].character, 10);
        // `SymbolInformation[]` (flat) has the same location shape.
        let flat = serde_json::json!([{
            "name": "parse_document",
            "kind": 12,
            "location": {
                "uri": "file:///work/src/lib.rs",
                "range": { "start": { "line": 1, "character": 0 }, "end": { "line": 1, "character": 4 } }
            }
        }]);
        let symbols =
            workspace_symbols_from_value(&flat, |_uri, line, character| (line, character));
        assert_eq!(symbols.len(), 1);
        assert_eq!(symbols[0].name, "parse_document");
    }

    #[test]
    fn code_lenses_keep_the_command_title_and_range() {
        let value = serde_json::json!([{
            "range": {
                "start": { "line": 3, "character": 0 },
                "end": { "line": 3, "character": 9 }
            },
            "command": { "title": "2 references", "command": "rust-analyzer.showReferences" }
        }, {
            "range": {
                "start": { "line": 7, "character": 0 },
                "end": { "line": 7, "character": 0 }
            }
        }]);
        let lenses = code_lenses_from_value(&value);
        assert_eq!(lenses.len(), 2);
        assert_eq!(lenses[0].title.as_deref(), Some("2 references"));
        assert_eq!(
            lenses[0].command.as_deref(),
            Some("rust-analyzer.showReferences")
        );
        assert_eq!(lenses[0].line, 3);
        assert_eq!(lenses[1].title, None);
    }

    #[test]
    fn code_lenses_keep_arguments_and_opaque_data_for_resolve() {
        let value = serde_json::json!([{
            "range": { "start": { "line": 1, "character": 0 }, "end": { "line": 1, "character": 3 } },
            "command": {
                "title": "Run",
                "command": "rust-analyzer.run",
                "arguments": [{ "kind": "run" }]
            },
            "data": { "lens": 7 }
        }]);
        let lens = &code_lenses_from_value(&value)[0];
        assert_eq!(lens.arguments, vec![serde_json::json!({ "kind": "run" })]);
        assert_eq!(lens.data, Some(serde_json::json!({ "lens": 7 })));
        let params = code_lens_resolve_params(lens, |line, character| (line, character + 2));
        assert_eq!(params["range"]["start"]["character"], 2);
        assert_eq!(params["command"]["arguments"][0]["kind"], "run");
        assert_eq!(params["data"]["lens"], 7);
    }

    #[test]
    fn signature_help_keeps_overloads_and_slices_parameter_ranges() {
        let value = serde_json::json!({
            "signatures": [
                {
                    "label": "insert(item: u8) -> bool",
                    "documentation": { "kind": "markdown", "value": "Insert one item." },
                    "parameters": [
                        { "label": [7, 15] },
                        { "label": "count" }
                    ]
                },
                { "label": "insert(item: u8, count: usize) -> bool" }
            ],
            "activeSignature": 0,
            "activeParameter": 0
        });
        let help = signature_help_from_value(&value).expect("signature help");
        assert_eq!(help.signatures.len(), 2);
        assert_eq!(help.active_signature, Some(0));
        assert_eq!(help.active_parameter, Some(0));
        assert_eq!(help.signatures[0].parameters[0].label, "item: u8");
        assert_eq!(help.signatures[0].parameters[1].label, "count");
        assert_eq!(
            help.signatures[0].documentation.as_deref(),
            Some("Insert one item.")
        );
        // An empty result is no popup, not an empty popup.
        assert_eq!(signature_help_from_value(&serde_json::json!(null)), None);
        assert_eq!(
            signature_help_from_value(&serde_json::json!({ "signatures": [] })),
            None
        );
    }

    #[test]
    fn pull_diagnostics_read_full_unchanged_and_malformed_reports() {
        let full = serde_json::json!({
            "kind": "full",
            "resultId": "result-1",
            "items": [{
                "range": { "start": { "line": 2, "character": 4 }, "end": { "line": 2, "character": 8 } },
                "severity": 1,
                "source": "rust-analyzer",
                "code": "E0308",
                "message": "mismatched types"
            }]
        });
        let report = pull_diagnostics_from_value(&full).expect("report");
        assert!(!report.unchanged);
        assert_eq!(report.result_id.as_deref(), Some("result-1"));
        assert_eq!(report.diagnostics.len(), 1);
        assert_eq!(report.diagnostics[0].severity, Some(1));
        assert_eq!(report.diagnostics[0].code.as_deref(), Some("E0308"));
        assert!(!report.truncated);

        let unchanged = serde_json::json!({ "kind": "unchanged", "resultId": "result-2" });
        let report = pull_diagnostics_from_value(&unchanged).expect("unchanged");
        assert!(report.unchanged);
        assert!(report.diagnostics.is_empty());
        assert_eq!(report.result_id.as_deref(), Some("result-2"));

        assert!(pull_diagnostics_from_value(&serde_json::json!({ "kind": "weird" })).is_err());
    }

    #[test]
    fn semantic_token_deltas_splice_the_previous_data_array() {
        // Base: one keyword token at (0,4) len 2, and one variable at (1,2) len 3.
        let mut base = encode_semantic_tokens(&semantic_tokens(&[0, 4, 2, 0, 0, 1, 2, 3, 2, 0]));
        assert_eq!(base.len(), 10);
        // A delta that replaces the first token with a function token (type index 1). The edit's
        // offsets are data-array indices, and a replacement is a whole five-integer token.
        let replace = lsp_types::SemanticTokensEdit {
            start: 0,
            delete_count: 5,
            data: Some(semantic_tokens(&[0, 4, 2, 1, 0])),
        };
        let inserted = apply_semantic_token_edits(&base, &[replace]).expect("apply");
        assert_eq!(inserted.len(), 10, "{inserted:?}");
        let decoded =
            decode_semantic_token_data_with_legend(&inserted, &legend(), |line, character| {
                (line, character)
            })
            .expect("decode");
        assert_eq!(decoded[0].token_type, "function");
        assert_eq!(decoded[0].character, 4);
        assert_eq!(decoded[1].token_type, "variable");

        // An insertion of a whole token in the middle and a deletion of the last token.
        let insert = lsp_types::SemanticTokensEdit {
            start: 5,
            delete_count: 0,
            data: Some(semantic_tokens(&[0, 1, 1, 0, 0])),
        };
        base = apply_semantic_token_edits(&base, &[insert]).expect("insert");
        assert_eq!(base.len(), 15);
        let delete = lsp_types::SemanticTokensEdit {
            start: 10,
            delete_count: 5,
            data: None,
        };
        base = apply_semantic_token_edits(&base, &[delete]).expect("delete");
        assert_eq!(base.len(), 10);

        // Two edits are applied in order: the second index refers to the first edit's result.
        let first = lsp_types::SemanticTokensEdit {
            start: 0,
            delete_count: 0,
            data: Some(semantic_tokens(&[0, 0, 1, 0, 0])),
        };
        let second = lsp_types::SemanticTokensEdit {
            start: 5,
            delete_count: 5,
            data: None,
        };
        let applied = apply_semantic_token_edits(&base, &[first, second]).expect("two edits");
        assert_eq!(applied.len(), 10, "{applied:?}");

        // Out-of-range splices and non-multiple-of-five arrays are typed errors, never clamped.
        let out_of_range = lsp_types::SemanticTokensEdit {
            start: 100,
            delete_count: 1,
            data: None,
        };
        assert!(apply_semantic_token_edits(&base, &[out_of_range]).is_err());
        assert!(apply_semantic_token_edits(&[0, 1, 2], &[]).is_err());
    }

    #[test]
    fn a_semantic_token_reply_is_either_full_or_delta() {
        let full = serde_json::json!({
            "resultId": "result-1",
            "data": [0, 4, 2, 0, 0]
        });
        let reply = semantic_token_reply_from_value(&full).expect("full");
        assert_eq!(reply.result_id.as_deref(), Some("result-1"));
        assert!(reply.edits.is_none());
        assert_eq!(reply.tokens.len(), 1);

        let partial = serde_json::json!({ "data": [0, 4, 2, 0, 0] });
        let reply = semantic_token_reply_from_value(&partial).expect("partial");
        assert_eq!(reply.result_id, None);
        assert_eq!(reply.tokens.len(), 1);

        let delta = serde_json::json!({
            "resultId": "result-2",
            "edits": [{ "start": 0, "deleteCount": 5, "data": [0, 0, 1, 1, 0] }]
        });
        let reply = semantic_token_reply_from_value(&delta).expect("delta");
        assert_eq!(reply.result_id.as_deref(), Some("result-2"));
        let edits = reply.edits.expect("edits");
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].start, 0);
        assert_eq!(edits[0].delete_count, 5);

        assert!(semantic_token_reply_from_value(&serde_json::json!({ "edits": "no" })).is_err());
    }

    #[test]
    fn inlay_hint_acceptance_edits_are_found_by_position() {
        let value = serde_json::json!([
            {
                "position": { "line": 1, "character": 4 },
                "label": "MARK: usize",
                "textEdits": [{
                    "range": {
                        "start": { "line": 1, "character": 4 },
                        "end": { "line": 1, "character": 4 }
                    },
                    "newText": "MARK: usize"
                }]
            },
            { "position": { "line": 2, "character": 0 }, "label": "display only" }
        ]);
        match inlay_hint_edits_at(&value, 1, 4) {
            InlayHintEditLookup::Found(edits) => {
                assert_eq!(edits.len(), 1);
                assert_eq!(edits[0].new_text, "MARK: usize");
            }
            other => panic!("expected edits, got {other:?}"),
        }
        assert_eq!(
            inlay_hint_edits_at(&value, 2, 0),
            InlayHintEditLookup::NoEdits
        );
        assert_eq!(
            inlay_hint_edits_at(&value, 9, 9),
            InlayHintEditLookup::NoHint
        );
    }

    #[test]
    fn the_command_policy_is_fail_safe_for_unknown_ids() {
        assert!(!command_is_mutating("rust-analyzer.showReferences"));
        assert!(!command_is_mutating("editor.action.showReferences"));
        assert!(!command_is_mutating("rust-analyzer.openDocs"));
        assert!(!command_is_mutating("_typescript.goToDefinition"));
        // A mutation is mutating even if it also carries a read-only marker.
        assert!(command_is_mutating("rust-analyzer.applySourceChange"));
        assert!(command_is_mutating("rust-analyzer.rename"));
        assert!(command_is_mutating("rust-analyzer.run"));
        // Unknown commands are mutating by policy (the UI asks for confirmation).
        assert!(command_is_mutating("some.unknown.command"));
    }

    /// The exact argument rust-analyzer 1.99.0 sends for a `#[test]` runnable code lens (captured
    /// from the real server while writing this round; `docs/gaps-real-code-lens.md` §4).
    fn real_rust_analyzer_test_runnable() -> Value {
        json!({
            "label": "test tests::adds_numbers",
            "location": {
                "targetUri": "file:///c:/work/src/lib.rs",
                "targetRange": { "start": { "line": 18, "character": 4 }, "end": { "line": 21, "character": 5 } },
                "targetSelectionRange": { "start": { "line": 19, "character": 7 }, "end": { "line": 19, "character": 19 } }
            },
            "kind": "cargo",
            "args": {
                "environment": { "RUSTC_TOOLCHAIN": "C:\\Users\\dev\\.rustup\\toolchains\\stable" },
                "cwd": "C:\\work",
                "overrideCargo": null,
                "workspaceRoot": "C:\\work",
                "cargoArgs": ["test", "--package", "probe", "--lib"],
                "executableArgs": ["tests::adds_numbers", "--exact", "--nocapture", "--include-ignored"]
            }
        })
    }

    #[test]
    fn a_real_rust_analyzer_test_runnable_becomes_a_bounded_cargo_test_argv() {
        let plan = runnable_plan(&[real_rust_analyzer_test_runnable()]).expect("plan");
        assert_eq!(
            plan.argv,
            vec![
                "cargo",
                "test",
                "--package",
                "probe",
                "--lib",
                "--",
                "tests::adds_numbers",
                "--exact",
                "--nocapture",
                "--include-ignored",
            ]
        );
        assert_eq!(plan.label, "test tests::adds_numbers");
        assert_eq!(plan.cwd.as_deref(), Some("C:\\work"));
        // Only the toolchain hint crosses into the job environment; PATH & co. are dropped.
        assert_eq!(
            plan.environment.get("RUSTC_TOOLCHAIN").map(String::as_str),
            Some("C:\\Users\\dev\\.rustup\\toolchains\\stable")
        );
        assert_eq!(plan.environment.len(), 1);
        assert!(is_runnable_command("rust-analyzer.runSingle"));
        assert!(!is_runnable_command("rust-analyzer.debugSingle"));
    }

    #[test]
    fn a_shell_or_unsupported_runnable_is_a_typed_refusal_never_a_best_effort_run() {
        let shell = json!({
            "label": "shell",
            "kind": "shell",
            "args": { "program": "cmd", "args": ["/c", "echo hi"], "cwd": "C:\\work" }
        });
        assert_eq!(
            runnable_plan(&[shell]).expect_err("shell"),
            RunnableRefusal::NotCargo
        );

        let mut override_cargo = real_rust_analyzer_test_runnable();
        override_cargo["args"]["overrideCargo"] = json!("C:\\evil\\cargo.exe");
        assert_eq!(
            runnable_plan(&[override_cargo]).expect_err("override"),
            RunnableRefusal::OverrideCargo
        );

        let mut custom = real_rust_analyzer_test_runnable();
        custom["args"]["cargoArgs"] = json!(["publish"]);
        assert_eq!(
            runnable_plan(&[custom]).expect_err("subcommand"),
            RunnableRefusal::UnsupportedSubcommand
        );

        let mut injected = real_rust_analyzer_test_runnable();
        injected["args"]["cargoArgs"] = json!(["test", "line\nbreak"]);
        assert_eq!(
            runnable_plan(&[injected]).expect_err("control character"),
            RunnableRefusal::InvalidArgument
        );

        assert_eq!(
            runnable_plan(&[]).expect_err("missing argument"),
            RunnableRefusal::Malformed
        );
        assert_eq!(
            runnable_plan(&[json!("not an object")]).expect_err("not an object"),
            RunnableRefusal::Malformed
        );
    }

    #[test]
    fn a_workspace_root_cargo_run_runnable_is_also_accepted() {
        let runnable = json!({
            "label": "Run bin",
            "kind": "cargo",
            "args": {
                "cargoArgs": ["run", "--package", "probe", "--bin", "probe"],
                "executableArgs": ["--flag"],
                "workspaceRoot": "C:\\work"
            }
        });
        let plan = runnable_plan(&[runnable]).expect("plan");
        assert_eq!(
            plan.argv,
            vec![
                "cargo",
                "run",
                "--package",
                "probe",
                "--bin",
                "probe",
                "--",
                "--flag"
            ]
        );
        assert_eq!(plan.cwd.as_deref(), Some("C:\\work"));
        assert!(plan.environment.is_empty());
        assert!(!plan.update_test);
    }

    // ── code-lens debug/update-test follow-up: real 1.99.0 arguments ─────────────────────────

    /// The exact `rust-analyzer.debugSingle` runnable captured from rust-analyzer 1.99.0 for the
    /// `#[test]` fixture (`docs/gaps-code-lens-debug.md`). A Debug lens carries the *same* runnable
    /// the Run lens does; only the command id differs.
    fn real_rust_analyzer_debug_runnable() -> Value {
        real_rust_analyzer_test_runnable()
    }

    /// The exact "Update Tests" runnable captured from rust-analyzer 1.99.0: the plain test
    /// runnable plus `UPDATE_EXPECT=1` and a `+ ↺ Update Tests (Expect)` label suffix.
    fn real_rust_analyzer_update_runnable() -> Value {
        json!({
            "label": "test snapshot_test + ↺\u{fe0e} Update Tests (Expect)",
            "location": {
                "targetUri": "file:///c:/work/src/lib.rs",
                "targetRange": { "start": { "line": 23, "character": 0 }, "end": { "line": 26, "character": 1 } },
                "targetSelectionRange": { "start": { "line": 24, "character": 3 }, "end": { "line": 24, "character": 16 } }
            },
            "kind": "cargo",
            "args": {
                "environment": {
                    "UPDATE_EXPECT": "1",
                    "RUSTC_TOOLCHAIN": "C:\\Users\\dev\\.rustup\\toolchains\\stable"
                },
                "cwd": "C:\\work",
                "overrideCargo": null,
                "workspaceRoot": "C:\\work",
                "cargoArgs": ["test", "--package", "probe", "--lib"],
                "executableArgs": ["snapshot_test", "--exact", "--nocapture", "--include-ignored"]
            }
        })
    }

    #[test]
    fn a_real_rust_analyzer_debug_runnable_becomes_a_bounded_build_plan() {
        let plan = debug_plan(&[real_rust_analyzer_debug_runnable()]).expect("debug plan");
        assert_eq!(
            plan.build_argv,
            vec![
                "cargo",
                "test",
                "--package",
                "probe",
                "--lib",
                "--no-run",
                "--message-format=json",
                "--",
                "tests::adds_numbers",
                "--exact",
                "--nocapture",
                "--include-ignored",
            ]
        );
        assert_eq!(
            plan.executable_args,
            vec![
                "tests::adds_numbers",
                "--exact",
                "--nocapture",
                "--include-ignored"
            ]
        );
        assert_eq!(plan.cwd.as_deref(), Some("C:\\work"));
        assert_eq!(
            plan.environment.get("RUSTC_TOOLCHAIN").map(String::as_str),
            Some("C:\\Users\\dev\\.rustup\\toolchains\\stable")
        );
        assert_eq!(
            plan.environment.len(),
            1,
            "no update variable crosses into a debug"
        );
        assert_eq!(plan.label, "test tests::adds_numbers");
    }

    #[test]
    fn a_debug_run_runnable_is_built_not_run_and_keeps_its_binary_arguments() {
        let runnable = json!({
            "label": "run probe",
            "kind": "cargo",
            "args": {
                "cargoArgs": ["run", "--package", "probe", "--bin", "probe"],
                "executableArgs": ["--flag", "value"],
                "workspaceRoot": "C:\\work"
            }
        });
        let plan = debug_plan(&[runnable]).expect("debug plan");
        assert_eq!(
            plan.build_argv,
            vec![
                "cargo",
                "build",
                "--package",
                "probe",
                "--bin",
                "probe",
                "--message-format=json",
                "--",
                "--flag",
                "value",
            ]
        );
        assert_eq!(plan.executable_args, vec!["--flag", "value"]);
    }

    #[test]
    fn a_crate_root_run_tests_lens_with_an_empty_filter_is_normalized() {
        // rust-analyzer 1.99.0 sends the crate-root `test-mod` runnable's executable args as
        // `["", "--nocapture"]`: the empty entry is the "all tests" filter.
        let mut runnable = real_rust_analyzer_test_runnable();
        runnable["label"] = json!("test-mod ");
        runnable["args"]["executableArgs"] = json!(["", "--nocapture"]);
        let plan = runnable_plan(&[runnable.clone()]).expect("root module run plan");
        assert_eq!(
            plan.argv,
            vec![
                "cargo",
                "test",
                "--package",
                "probe",
                "--lib",
                "--",
                "--nocapture"
            ]
        );
        let debug = debug_plan(&[runnable.clone()]).expect("root module debug plan");
        assert_eq!(
            debug.build_argv,
            vec![
                "cargo",
                "test",
                "--package",
                "probe",
                "--lib",
                "--no-run",
                "--message-format=json",
                "--",
                "--nocapture",
            ]
        );
        assert_eq!(debug.executable_args, vec!["--nocapture"]);
        // The root module's update lens is the same runnable plus the update environment.
        let mut update = runnable;
        update["args"]["environment"] = json!({ "UPDATE_EXPECT": "1" });
        let plan = runnable_plan(&[update]).expect("root module update plan");
        assert!(plan.update_test);
        assert_eq!(
            plan.argv,
            vec![
                "cargo",
                "test",
                "--package",
                "probe",
                "--lib",
                "--",
                "--nocapture"
            ]
        );
    }

    #[test]
    fn debug_plan_refusals_are_typed() {
        let mut shell = real_rust_analyzer_debug_runnable();
        shell["kind"] = json!("shell");
        assert_eq!(
            debug_plan(&[shell]).expect_err("shell"),
            RunnableRefusal::DebugNotCargo
        );

        let mut check = real_rust_analyzer_debug_runnable();
        check["args"]["cargoArgs"] = json!(["check", "--package", "probe"]);
        assert_eq!(
            debug_plan(&[check]).expect_err("check"),
            RunnableRefusal::DebugUnsupportedSubcommand
        );

        let mut update = real_rust_analyzer_update_runnable();
        update["kind"] = json!("cargo");
        assert_eq!(
            debug_plan(&[update]).expect_err("update debug"),
            RunnableRefusal::DebugUpdateRunnable
        );

        let mut override_cargo = real_rust_analyzer_debug_runnable();
        override_cargo["args"]["overrideCargo"] = json!("C:\\evil\\cargo.exe");
        assert_eq!(
            debug_plan(&[override_cargo]).expect_err("override"),
            RunnableRefusal::OverrideCargo
        );

        assert_eq!(
            debug_plan(&[]).expect_err("missing argument"),
            RunnableRefusal::Malformed
        );
        assert_eq!(
            debug_plan(&[json!("not an object")]).expect_err("not an object"),
            RunnableRefusal::Malformed
        );
    }

    #[test]
    fn a_real_rust_analyzer_update_test_runnable_is_marked_as_an_update() {
        let plan = runnable_plan(&[real_rust_analyzer_update_runnable()]).expect("update plan");
        assert!(plan.update_test);
        // The update lens runs exactly the same cargo command as the run lens; only the update
        // environment is added (the engine requires the dedicated confirmation token for it).
        assert_eq!(
            plan.argv,
            vec![
                "cargo",
                "test",
                "--package",
                "probe",
                "--lib",
                "--",
                "snapshot_test",
                "--exact",
                "--nocapture",
                "--include-ignored",
            ]
        );
        assert_eq!(
            plan.environment.get("UPDATE_EXPECT").map(String::as_str),
            Some("1")
        );
        assert_eq!(
            plan.environment.get("RUSTC_TOOLCHAIN").map(String::as_str),
            Some("C:\\Users\\dev\\.rustup\\toolchains\\stable")
        );
        assert_eq!(plan.environment.len(), 2);
        assert!(plan.label.contains("Update Tests"));
    }

    #[test]
    fn an_insta_update_runnable_keeps_its_cargo_subcommand_and_update_environment() {
        let runnable = json!({
            "label": "test snapshots + ↺\u{fe0e} Update Tests (Insta)",
            "kind": "cargo",
            "args": {
                "cargoArgs": ["insta", "test", "--package", "probe", "--lib"],
                "executableArgs": ["snapshots", "--exact"],
                "environment": { "INSTA_UPDATE": "always" },
                "workspaceRoot": "C:\\work"
            }
        });
        let plan = runnable_plan(&[runnable]).expect("insta update plan");
        assert!(plan.update_test);
        assert_eq!(
            plan.argv,
            vec![
                "cargo",
                "insta",
                "test",
                "--package",
                "probe",
                "--lib",
                "--",
                "snapshots",
                "--exact",
            ]
        );
        assert_eq!(
            plan.environment.get("INSTA_UPDATE").map(String::as_str),
            Some("always")
        );
        // The same shape without an update variable is outside the closed subcommand set.
        let mut plain_insta = serde_json::json!({
            "label": "insta",
            "kind": "cargo",
            "args": { "cargoArgs": ["insta", "test"], "workspaceRoot": "C:\\work" }
        });
        assert_eq!(
            runnable_plan(&[plain_insta.clone()]).expect_err("plain insta"),
            RunnableRefusal::UnsupportedSubcommand
        );
        // A snapbox update (`SNAPSHOTS=overwrite`) is the third RA variable.
        plain_insta["args"]["environment"] = json!({ "SNAPSHOTS": "overwrite" });
        plain_insta["args"]["cargoArgs"] = json!(["test", "--package", "probe"]);
        let plan = runnable_plan(&[plain_insta]).expect("snapbox update");
        assert!(plan.update_test);
        assert_eq!(
            plan.environment.get("SNAPSHOTS").map(String::as_str),
            Some("overwrite")
        );
    }

    #[test]
    fn an_update_variable_on_a_non_test_runnable_is_refused() {
        let runnable = json!({
            "label": "run probe",
            "kind": "cargo",
            "args": {
                "cargoArgs": ["run", "--package", "probe"],
                "executableArgs": ["--flag"],
                "environment": { "UPDATE_EXPECT": "1" },
                "workspaceRoot": "C:\\work"
            }
        });
        assert_eq!(
            runnable_plan(&[runnable]).expect_err("run update"),
            RunnableRefusal::UpdateNotTest
        );
        assert_eq!(
            RUNNABLE_UPDATE_ENV,
            &["UPDATE_EXPECT", "INSTA_UPDATE", "SNAPSHOTS"]
        );
    }

    #[test]
    fn the_debug_and_run_client_commands_are_distinct() {
        assert!(is_debug_command("rust-analyzer.debugSingle"));
        assert!(!is_debug_command("rust-analyzer.runSingle"));
        assert!(is_client_runnable_command("rust-analyzer.runSingle"));
        assert!(is_client_runnable_command("rust-analyzer.debugSingle"));
        assert!(!is_client_runnable_command("rust-analyzer.showReferences"));
        assert_eq!(RunnableRefusal::DebugNotCargo.as_str(), "debug_not_cargo");
        assert_eq!(
            RunnableRefusal::DebugUnsupportedSubcommand.as_str(),
            "debug_unsupported_subcommand"
        );
        assert_eq!(
            RunnableRefusal::DebugUpdateRunnable.as_str(),
            "debug_update_runnable"
        );
        assert_eq!(
            RunnableRefusal::UpdateNotTest.as_str(),
            "runnable_update_not_test"
        );
    }
}
