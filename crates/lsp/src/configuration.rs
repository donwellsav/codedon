//! The client's side of LSP **configuration**: the `workspace/configuration` answer and the
//! `workspace/didChangeConfiguration` settings snapshot.
//!
//! A server asks the client for its settings two ways:
//!
//! 1. `workspace/configuration` (a server→client request with `items: [{ section, scopeUri? }]`).
//!    The client answers one value per item — the value of that configuration section. `null` is
//!    legal and means "use your defaults".
//! 2. `workspace/didChangeConfiguration` (a client→server notification). Its `settings` object is
//!    the same section-keyed settings tree, which the server uses to refresh its in-memory config.
//!
//! This round answers both from the engine's LSP configuration (compiled per-server defaults < the
//! user layer `<data>/lsp.json` < the workspace layer `<root>/.codedon/lsp.json`). It is what makes
//! rust-analyzer's code lenses exist at all: the runnable/reference lenses are setting-gated, and a
//! server that only ever hears `null` keeps its own defaults (which is legal, but shows no lens).
//!
//! The shape of one section's value is the server's own schema. For rust-analyzer the section is
//! `rust-analyzer` and its value is the nested settings object (`{"lens": {"enable": true}}`), which
//! is exactly what the VS Code client returns for `getConfiguration("rust-analyzer")`.

use std::collections::BTreeMap;

use serde_json::{Value, json};

/// One server's configured settings, keyed by LSP configuration section.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Configuration {
    sections: BTreeMap<String, Value>,
}

impl Configuration {
    /// Build a configuration from a section map.
    #[must_use]
    pub fn new(sections: BTreeMap<String, Value>) -> Self {
        Self { sections }
    }

    /// The value for one `workspace/configuration` item's `section`.
    ///
    /// `None` is answered `null` (the server keeps its default for that section).
    #[must_use]
    pub fn section(&self, section: &str) -> Option<&Value> {
        self.sections.get(section)
    }

    /// The configured sections.
    #[must_use]
    pub fn sections(&self) -> &BTreeMap<String, Value> {
        &self.sections
    }

    /// True when the server would be answered `null` for every section.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.sections.is_empty()
    }

    /// Insert or replace one section's value.
    pub fn set(&mut self, section: impl Into<String>, value: Value) {
        self.sections.insert(section.into(), value);
    }

    /// The `workspace/configuration` answer for the request's `items`, in request order.
    ///
    /// An item names its section in `section`; a missing/unknown section is `null`, exactly like a
    /// client without a value for it. `scopeUri` is accepted and ignored: this client has one
    /// workspace root per server process, so the section value is the same for every scope.
    #[must_use]
    pub fn answer(&self, params: &Value) -> Value {
        let items = params
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Value::Array(
            items
                .iter()
                .map(|item| {
                    item.get("section")
                        .and_then(Value::as_str)
                        .and_then(|section| self.section(section))
                        .cloned()
                        .unwrap_or(Value::Null)
                })
                .collect(),
        )
    }

    /// The `workspace/didChangeConfiguration` params for this configuration.
    ///
    /// The LSP client sends the whole settings tree keyed by section; rust-analyzer uses the
    /// notification as its cue to re-fetch `workspace/configuration` and refresh its config.
    #[must_use]
    pub fn did_change_params(&self) -> Value {
        json!({ "settings": Value::Object(self.sections.clone().into_iter().collect()) })
    }
}

/// Recursively merge `overlay` over `base` (both are JSON objects at the top; non-objects replace).
#[must_use]
pub fn deep_merge(base: Value, overlay: Value) -> Value {
    match (base, overlay) {
        (Value::Object(mut base), Value::Object(overlay)) => {
            for (key, value) in overlay {
                let merged = match base.remove(&key) {
                    Some(existing) => deep_merge(existing, value),
                    None => value,
                };
                base.insert(key, merged);
            }
            Value::Object(base)
        }
        (_, overlay) => overlay,
    }
}

/// True when `value` is an object whose keys look like a section map for `sections`.
///
/// The user layer accepts both shapes: the explicit section map
/// (`{"rust-analyzer": {"lens": …}}`) and, for the common single-section server, the bare settings
/// object (`{"lens": …}`). A bare object whose keys are not section names is treated as the primary
/// section's value.
#[must_use]
pub fn looks_like_section_map(value: &Value, sections: &[&str]) -> bool {
    value.as_object().is_some_and(|object| {
        object
            .keys()
            .any(|key| sections.iter().any(|section| section == key))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_configuration_answers_one_value_per_item_in_order() {
        let mut configuration = Configuration::default();
        configuration.set("rust-analyzer", json!({ "lens": { "enable": true } }));
        configuration.set("formattingOptions", json!({ "tabSize": 4 }));
        let answer = configuration.answer(&json!({
            "items": [
                { "section": "rust-analyzer" },
                { "section": "formattingOptions", "scopeUri": "file:///x/src/lib.rs" },
                { "section": "unknown" },
                { "noSection": true },
            ]
        }));
        assert_eq!(
            answer,
            json!([
                { "lens": { "enable": true } },
                { "tabSize": 4 },
                null,
                null
            ])
        );
    }

    #[test]
    fn the_did_change_parameters_are_keyed_by_section() {
        let mut configuration = Configuration::default();
        configuration.set("rust-analyzer", json!({ "lens": { "enable": true } }));
        assert_eq!(
            configuration.did_change_params(),
            json!({ "settings": { "rust-analyzer": { "lens": { "enable": true } } } })
        );
    }

    #[test]
    fn the_deep_merge_keeps_base_values_the_overlay_does_not_name() {
        let merged = deep_merge(
            json!({ "lens": { "enable": true, "debug": { "enable": false } }, "checkOnSave": true }),
            json!({ "lens": { "references": { "method": { "enable": false } } } }),
        );
        assert_eq!(
            merged,
            json!({
                "lens": {
                    "enable": true,
                    "debug": { "enable": false },
                    "references": { "method": { "enable": false } },
                },
                "checkOnSave": true,
            })
        );
    }

    #[test]
    fn a_section_map_is_detected_by_its_known_keys() {
        let sections = ["rust-analyzer", "formattingOptions"];
        assert!(looks_like_section_map(
            &json!({ "rust-analyzer": {} }),
            &sections
        ));
        assert!(!looks_like_section_map(
            &json!({ "lens": { "enable": true } }),
            &sections
        ));
    }
}
