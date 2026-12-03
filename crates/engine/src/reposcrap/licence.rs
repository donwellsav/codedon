//! The licence gate: a content heuristic over licence-like files, and the extraction policy.
//!
//! This is **not legal advice**. It reads the bytes of `LICENSE*` / `LICENCE*` / `COPYING*` /
//! `UNLICENSE*` files and classifies them into an SPDX-ish id with conservative text matching.
//! A manifest's `license = "MIT"` declaration is never trusted on its own: the old `reposcrap`
//! rule (and this one) is that no licence **file** means index-only.
//!
//! # The allowlist
//!
//! `permissive` copies a candidate only when its effective licence is detected **and every**
//! OR/AND component is on the allowlist: MIT, MIT-0, Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC,
//! MPL-2.0, Unlicense, 0BSD and Zlib. A dual `A OR B` candidate counts as allowed only when both
//! sides are allowed, which is stricter than the licence requires and keeps the gate explainable.
//!
//! `all` copies anyway and records `risk: "unknown"` (no file / unreadable text) or
//! `risk: "restricted"` (a detected licence that is not allow-listed). `index-only` never copies.

use serde::{Deserialize, Serialize};

/// The components `permissive` accepts (spelled as the classifier emits them).
pub const ALLOWED: &[&str] = &[
    "MIT",
    "MIT-0",
    "Apache-2.0",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "ISC",
    "MPL-2.0",
    "Unlicense",
    "0BSD",
    "Zlib",
];

/// The licence-like file names the walker looks for (case-insensitive prefixes).
pub const LICENCE_PREFIXES: &[&str] = &["LICENSE", "LICENCE", "COPYING", "UNLICENSE", "UNLICENCE"];

/// What the classifier found for one licence file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Licence {
    /// The single SPDX expression, when exactly one component was detected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spdx: Option<String>,
    /// Every component of a detected expression (one entry for a single licence).
    #[serde(default)]
    pub components: Vec<String>,
    /// `detected` | `none` | `unknown`.
    #[serde(default = "none_status")]
    pub status: String,
    /// The repository-relative licence file path the verdict came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

fn none_status() -> String {
    "none".to_string()
}

impl Default for Licence {
    fn default() -> Self {
        Self::none()
    }
}

impl Licence {
    /// No licence file at or above the candidate.
    #[must_use]
    pub fn none() -> Self {
        Self {
            spdx: None,
            components: Vec::new(),
            status: "none".to_string(),
            source: None,
        }
    }

    /// A file that exists but did not match any known licence text.
    #[must_use]
    pub fn unknown(source: Option<String>) -> Self {
        Self {
            spdx: None,
            components: Vec::new(),
            status: "unknown".to_string(),
            source,
        }
    }

    /// True when the classifier detected a licence (known components).
    #[must_use]
    pub fn detected(&self) -> bool {
        self.status == "detected" && !self.components.is_empty()
    }

    /// The wire projection.
    #[must_use]
    pub fn view(&self) -> codedon_api::ReposcrapLicenceView {
        codedon_api::ReposcrapLicenceView {
            spdx: self.spdx.clone(),
            components: self.components.clone(),
            status: self.status.clone(),
            source: self.source.clone(),
            risk: None,
        }
    }
}

/// The extraction policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Policy {
    /// Copy only candidates whose detected licence is fully allow-listed.
    Permissive,
    /// Copy nothing; catalogue paths, sizes and hashes only.
    IndexOnly,
    /// Copy everything; record the licence risk.
    All,
}

impl Policy {
    /// Parse the wire word.
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "permissive" => Some(Self::Permissive),
            "index-only" | "index_only" | "indexonly" => Some(Self::IndexOnly),
            "all" => Some(Self::All),
            _ => None,
        }
    }

    /// The wire word.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Permissive => "permissive",
            Self::IndexOnly => "index-only",
            Self::All => "all",
        }
    }

    /// The policy's verdict for one detected licence.
    #[must_use]
    pub fn decide(self, licence: &Licence) -> Verdict {
        match self {
            Self::IndexOnly => Verdict {
                copy: false,
                reason: Some(
                    "policy is index-only: the catalogue records paths but copies nothing",
                ),
                risk: None,
            },
            Self::Permissive => {
                if licence.detected() && licence.components.iter().all(|part| allowed(part)) {
                    Verdict {
                        copy: true,
                        reason: None,
                        risk: None,
                    }
                } else {
                    let reason = if licence.status == "none" {
                        "no licence file at or above the candidate: index-only"
                    } else if licence.status == "unknown" {
                        "the licence file text was not recognised: index-only"
                    } else {
                        "the detected licence is not on the permissive allowlist: index-only"
                    };
                    Verdict {
                        copy: false,
                        reason: Some(reason),
                        risk: None,
                    }
                }
            }
            Self::All => Verdict {
                copy: true,
                reason: None,
                risk: Some(
                    if licence.detected() && licence.components.iter().all(|part| allowed(part)) {
                        "allow-listed"
                    } else if licence.detected() {
                        "restricted"
                    } else {
                        "unknown"
                    },
                ),
            },
        }
    }
}

/// The policy's decision for one candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    /// Whether the payload is copied.
    pub copy: bool,
    /// The recorded reason when it is not copied.
    pub reason: Option<&'static str>,
    /// The recorded risk word under `policy: "all"` (`allow-listed` | `restricted` | `unknown`).
    pub risk: Option<&'static str>,
}

/// True when one component is on the allowlist.
#[must_use]
pub fn allowed(component: &str) -> bool {
    ALLOWED.contains(&component)
}

/// Classify one licence file's text.
///
/// Explicit dual statements are checked first (they name both sides); otherwise the standard
/// bodies are matched. An empty/unrecognised text is [`Licence::unknown`].
#[must_use]
pub fn classify(text: &str, source: Option<String>) -> Licence {
    let normalised = normalise(text);
    if normalised.is_empty() {
        return Licence::unknown(source);
    }
    if let Some(components) = dual_components(&normalised) {
        return Licence {
            spdx: Some(components.join(" OR ")),
            components,
            status: "detected".to_string(),
            source,
        };
    }
    let Some(component) = single_component(&normalised) else {
        return Licence::unknown(source);
    };
    Licence {
        spdx: Some(component.to_string()),
        components: vec![component.to_string()],
        status: "detected".to_string(),
        source,
    }
}

/// Lowercase, whitespace-collapsed text for stable matching.
fn normalise(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for character in text.chars() {
        if character.is_whitespace() {
            if !space && !out.is_empty() {
                out.push(' ');
            }
            space = true;
        } else {
            space = false;
            for lowered in character.to_lowercase() {
                out.push(lowered);
            }
        }
    }
    out.trim().to_string()
}

/// The standard bodies, most specific first.
fn single_component(text: &str) -> Option<&'static str> {
    let has = |needle: &str| text.contains(needle);
    if has("apache license") && has("version 2.0") {
        return Some("Apache-2.0");
    }
    if has("mozilla public license") && has("version 2.0") {
        return Some("MPL-2.0");
    }
    if has("gnu affero general public license") {
        return Some("AGPL-3.0");
    }
    if has("gnu lesser general public license") || has("gnu library general public license") {
        return Some(if has("version 3") {
            "LGPL-3.0"
        } else {
            "LGPL-2.1"
        });
    }
    if has("gnu general public license") {
        return Some(if has("version 3") {
            "GPL-3.0"
        } else {
            "GPL-2.0"
        });
    }
    if has("boost software license") {
        return Some("BSL-1.0");
    }
    if has("eclipse public license") {
        return Some("EPL-2.0");
    }
    if has("artistic license") {
        return Some("Artistic-2.0");
    }
    if has("cc0 1.0") || has("creative commons zero") {
        return Some("CC0-1.0");
    }
    if has("creative commons attribution") {
        return Some("CC-BY-4.0");
    }
    if has("this is free and unencumbered software released into the public domain") {
        return Some("Unlicense");
    }
    if has("permission to use, copy, modify, and/or distribute this software for any purpose")
        && has("provided that the above copyright notice")
    {
        return Some("ISC");
    }
    if has("permission to use, copy, modify, and distribute this software for any purpose")
        && has("provided that the above copyright notice")
    {
        return Some("ISC");
    }
    if has("permission to use, copy, modify, and/or distribute this software for any purpose")
        && has("the software is provided \"as is\"")
    {
        return Some("0BSD");
    }
    if has("this software is provided 'as-is', without any express or implied warranty")
        && has("altered source versions must be plainly marked")
    {
        return Some("Zlib");
    }
    if has("permission is hereby granted, free of charge, to any person obtaining a copy")
        && has("the above copyright notice and this permission notice shall be included")
    {
        return Some("MIT");
    }
    if has("mit no attribution")
        || (has("permission is hereby granted, free of charge, to any person obtaining a copy")
            && has("without limitation the rights")
            && !has("the above copyright notice and this permission notice shall be included"))
    {
        return Some("MIT-0");
    }
    if has("redistribution and use in source and binary forms") && has("neither the name") {
        return Some("BSD-3-Clause");
    }
    if has("redistribution and use in source and binary forms")
        && has("this software is provided by the copyright holders and contributors \"as is\"")
    {
        return Some("BSD-2-Clause");
    }
    if has("redistribution and use in source and binary forms") {
        return Some("BSD-2-Clause");
    }
    None
}

/// Explicit dual statements, in the shapes the old tool recognised.
fn dual_components(text: &str) -> Option<Vec<String>> {
    let has = |needle: &str| text.contains(needle);
    let pair = |first: &str, second: &str| vec![first.to_string(), second.to_string()];
    if has("dual-licensed under the unlicense and mit")
        || has("dual licensed under the unlicense and mit")
    {
        return Some(pair("Unlicense", "MIT"));
    }
    if has("dual-licensed under the mit and apache") || has("mit and apache") {
        return Some(pair("MIT", "Apache-2.0"));
    }
    if has("mit or apache-2.0") || has("apache-2.0 or mit") {
        return Some(pair("MIT", "Apache-2.0"));
    }
    if has("mit/apache-2.0") || has("apache-2.0/mit") {
        return Some(pair("MIT", "Apache-2.0"));
    }
    if has("licensed under the apache license, version 2.0 and the mit license") {
        return Some(pair("Apache-2.0", "MIT"));
    }
    None
}

/// True when a file name looks like a licence file.
#[must_use]
pub fn is_licence_file(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    LICENCE_PREFIXES
        .iter()
        .any(|prefix| upper.starts_with(prefix))
}

#[cfg(test)]
mod tests {
    use super::{Licence, Policy, classify};

    fn mit() -> String {
        "MIT License\n\nCopyright (c) 2026 Example\n\nPermission is hereby granted, free of \
         charge, to any person obtaining a copy of this software and associated documentation \
         files (the \"Software\"), to deal in the Software without restriction, including without \
         limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, \
         and/or sell copies of the Software, and to permit persons to whom the Software is \
         furnished to do so, subject to the following conditions:\n\nThe above copyright notice \
         and this permission notice shall be included in all copies or substantial portions of \
         the Software.\n"
            .to_string()
    }

    #[test]
    fn classifies_standard_licences_and_dual_forms() {
        let detected = classify(&mit(), Some("LICENSE".to_string()));
        assert_eq!(detected.status, "detected");
        assert_eq!(detected.components, vec!["MIT"]);
        assert_eq!(detected.spdx.as_deref(), Some("MIT"));

        let apache = classify(
            "Apache License\nVersion 2.0, January 2004\n",
            Some("LICENSE".to_string()),
        );
        assert_eq!(apache.components, vec!["Apache-2.0"]);

        let dual = classify("MIT OR Apache-2.0", Some("COPYING".to_string()));
        assert_eq!(dual.spdx.as_deref(), Some("MIT OR Apache-2.0"));
        assert_eq!(dual.components, vec!["MIT", "Apache-2.0"]);

        let unknown = classify("all rights reserved, ask a lawyer", None);
        assert_eq!(unknown.status, "unknown");
        assert_eq!(Licence::none().status, "none");
    }

    #[test]
    fn policy_copies_only_fully_allow_listed_licences() {
        let mit = classify(&mit(), None);
        assert!(Policy::Permissive.decide(&mit).copy);
        assert_eq!(Policy::All.decide(&mit).risk, Some("allow-listed"));

        let restricted = classify("GNU GENERAL PUBLIC LICENSE\nVersion 3\n", None);
        assert!(!Policy::Permissive.decide(&restricted).copy);
        assert_eq!(Policy::All.decide(&restricted).risk, Some("restricted"));

        let absent = Licence::none();
        assert!(!Policy::Permissive.decide(&absent).copy);
        assert_eq!(Policy::All.decide(&absent).risk, Some("unknown"));
        assert!(!Policy::IndexOnly.decide(&mit).copy);
        assert_eq!(Policy::parse("permissive"), Some(Policy::Permissive));
        assert_eq!(Policy::parse("nope"), None);
    }

    #[test]
    fn dual_requires_every_component_allowed() {
        let mixed = classify("Dual-licensed under the MIT and Apache licenses", None);
        assert_eq!(mixed.components, vec!["MIT", "Apache-2.0"]);
        assert!(Policy::Permissive.decide(&mixed).copy);
        let bad = classify("MIT OR GPL-3.0", None);
        assert!(!Policy::Permissive.decide(&bad).copy);
    }
}
