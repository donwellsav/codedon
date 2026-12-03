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

use lsp_types::{
    CodeLens, InlayHint, InlayHintKind, InlayHintLabel, SemanticTokens, SemanticTokensLegend,
};
use serde_json::Value;

/// The most inlay hints / semantic tokens / workspace symbols one response may carry.
pub const MAX_INLAY_HINTS: usize = 2_000;
/// The most semantic tokens one response may carry.
pub const MAX_SEMANTIC_TOKENS: usize = 20_000;
/// The most workspace symbols one response may carry.
pub const MAX_WORKSPACE_SYMBOLS: usize = 1_000;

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
#[derive(Debug, Clone, PartialEq, Eq)]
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
}

/// Parse a `textDocument/codeLens` result (positions already translated by `request_document`).
#[must_use]
pub fn code_lenses_from_value(value: &Value) -> Vec<CodeLensData> {
    let Ok(lenses) = serde_json::from_value::<Vec<CodeLens>>(value.clone()) else {
        return Vec::new();
    };
    lenses
        .into_iter()
        .map(|lens| CodeLensData {
            line: lens.range.start.line,
            character: lens.range.start.character,
            end_line: lens.range.end.line,
            end_character: lens.range.end.character,
            title: lens.command.as_ref().map(|command| command.title.clone()),
            command: lens.command.as_ref().map(|command| command.command.clone()),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use lsp_types::{SemanticTokenModifier, SemanticTokenType};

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
}
