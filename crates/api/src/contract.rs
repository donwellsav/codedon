//! Contract version stamp and the golden-set mechanism.
//!
//! # What the contract is
//!
//! The `/v1` wire contract is defined by the public types in this crate. The `contract/v1/`
//! directory holds the machine-readable record of their canonical JSON:
//!
//! ```text
//! contract/v1/
//!   VERSION          # contract id, wire version, schema revision, digest of the golden set
//!   README.md        # the policy (why, how to change, how to re-bless)
//!   CHANGELOG.md     # one section per schema revision
//!   schema.json      # manifest: every type, its golden file and its digest
//!   golden/<Type>.json
//! ```
//!
//! # The mechanism
//!
//! [`digest_of`] hashes the golden set (`name\0canonical-json\n`, sorted by name) with
//! FNV-1a-128. FNV is used because this is a **change detector**, not a security hash: no
//! adversary, no secret, no need for a crypto dependency in the wire crate. The digest is the
//! identity of *this exact schema*; any type change changes it.
//!
//! The enforcement loop is documented in `contract/v1/README.md` and implemented by
//! `crates/api/tests/contract.rs`:
//!
//! 1. every golden file must equal the live canonical JSON of its type (else "golden drift");
//! 2. `schema.json`'s digest must equal the live digest;
//! 3. `VERSION`'s digest and revision must equal `schema.json`'s, and
//!    [`SCHEMA_REVISION`] must equal `VERSION`'s revision;
//! 4. `CHANGELOG.md` must document the current schema revision;
//! 5. [`gate`] proves the policy: a changed golden set with an unchanged schema revision is
//!    [`ContractViolation::Unannounced`]; a changed set with a bumped revision **and** a
//!    changelog section is accepted.
//!
//! # Version policy (normative)
//!
//! - **Additive** change (new optional field, new type, new error/event value): bump
//!   `schema_revision`, add a CHANGELOG section, re-bless. Clients that are older keep working
//!   only if they ignore unknown fields; this contract's clients are fail-closed on unknown
//!   event types and error codes by design, so additive changes still need the revision.
//! - **Breaking** change (rename/remove/retarget a field, change a type's meaning, remove an
//!   error code or event type): bump the *wire* version (`v1` → `v2`) and keep `v1` served until
//!   the UI ships the new bindings. A breaking change announced only by a `schema_revision`
//!   bump is not allowed for the handshake, but the golden gate cannot tell semantic intent —
//!   that is a review rule, recorded in `docs/scaffold-step2-evidence.md`.
//! - The digest is derived output: **never hand-edit it**. Run the bless test and copy the
//!   printed digest.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The wire contract major version this crate implements (`v1`).
pub const CONTRACT_VERSION: &str = "v1";
/// The current schema revision. Must equal `contract/v1/VERSION`'s `schema_revision`.
///
/// Bumped by the author of a contract change together with the golden set, `schema.json`,
/// `VERSION` and `CHANGELOG.md` (all four are checked against each other by the contract test).
pub const SCHEMA_REVISION: u32 = 29;
/// The HTTP header carrying the wire version (`x-codedon-contract: v1`).
pub const CONTRACT_HEADER: &str = "x-codedon-contract";
/// The contract directory, relative to the repository root.
pub const CONTRACT_DIR: &str = "contract/v1";
/// The version stamp file, relative to the repository root.
pub const VERSION_FILE: &str = "contract/v1/VERSION";
/// The manifest file, relative to the repository root.
pub const MANIFEST_FILE: &str = "contract/v1/schema.json";
/// The golden directory, relative to the repository root.
pub const GOLDEN_DIR: &str = "contract/v1/golden";
/// The changelog, relative to the repository root.
pub const CHANGELOG_FILE: &str = "contract/v1/CHANGELOG.md";
/// The prefix every contract digest carries, so a digest is never mistaken for a SHA-256.
pub const DIGEST_PREFIX: &str = "fnv1a128:";

/// The contract identity carried in health responses (and eventually in the handshake).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContractInfo {
    /// The wire version (`v1`).
    pub version: String,
    /// The schema revision (the golden-set generation).
    pub schema_revision: u32,
}

impl ContractInfo {
    /// The contract this build implements.
    #[must_use]
    pub fn current() -> Self {
        Self {
            version: CONTRACT_VERSION.to_string(),
            schema_revision: SCHEMA_REVISION,
        }
    }
}

/// One canonical JSON golden: a stable name and the exact bytes the type serialises to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoldenCase {
    /// The type/case name, used as the file name (`golden/<name>.json`).
    pub name: String,
    /// Compact canonical JSON (struct field order, no whitespace).
    pub canonical: String,
}

impl GoldenCase {
    /// Build a golden case.
    #[must_use]
    pub fn new(name: impl Into<String>, canonical: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            canonical: canonical.into(),
        }
    }

    /// The golden file path relative to the repository root.
    #[must_use]
    pub fn file_path(&self) -> String {
        format!("{GOLDEN_DIR}/{}.json", self.name)
    }
}

fn case_bytes(name: &str, canonical: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(name.len() + canonical.len() + 2);
    bytes.extend_from_slice(name.as_bytes());
    bytes.push(0);
    bytes.extend_from_slice(canonical.as_bytes());
    bytes
}

const FNV_OFFSET_BASIS_128: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
const FNV_PRIME_128: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013b;

fn fnv1a128(bytes: &[u8]) -> u128 {
    let mut hash = FNV_OFFSET_BASIS_128;
    for byte in bytes {
        hash ^= u128::from(*byte);
        hash = hash.wrapping_mul(FNV_PRIME_128);
    }
    hash
}

fn render_digest(hash: u128) -> String {
    format!("{DIGEST_PREFIX}{hash:032x}")
}

/// Digest of one case (used per manifest entry).
#[must_use]
pub fn digest_of_case(case: &GoldenCase) -> String {
    render_digest(fnv1a128(&case_bytes(&case.name, &case.canonical)))
}

/// Digest of the whole golden set, independent of input order.
#[must_use]
pub fn digest_of(cases: &[GoldenCase]) -> String {
    let mut sorted: Vec<&GoldenCase> = cases.iter().collect();
    sorted.sort_by(|left, right| left.name.cmp(&right.name));
    let mut bytes = Vec::new();
    for case in sorted {
        bytes.extend_from_slice(&case_bytes(&case.name, &case.canonical));
        bytes.push(b'\n');
    }
    render_digest(fnv1a128(&bytes))
}

/// One type's entry in the manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestEntry {
    /// The case/type name.
    pub name: String,
    /// The golden file, relative to the repository root.
    pub file: String,
    /// Digest of this case alone (`fnv1a128:…`).
    pub digest: String,
}

/// The generated manifest (`contract/v1/schema.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContractManifest {
    /// The contract id (`codedon-api`).
    pub contract: String,
    /// Digest of the whole golden set.
    pub digest: String,
    /// Every case, sorted by name.
    pub types: Vec<ManifestEntry>,
}

impl ContractManifest {
    /// Build a manifest from the live golden set.
    #[must_use]
    pub fn from_cases(cases: &[GoldenCase]) -> Self {
        let mut sorted: Vec<&GoldenCase> = cases.iter().collect();
        sorted.sort_by(|left, right| left.name.cmp(&right.name));
        Self {
            contract: "codedon-api".to_string(),
            digest: digest_of(cases),
            types: sorted
                .into_iter()
                .map(|case| ManifestEntry {
                    name: case.name.clone(),
                    file: case.file_path(),
                    digest: digest_of_case(case),
                })
                .collect(),
        }
    }

    /// The entry for a case name.
    #[must_use]
    pub fn entry(&self, name: &str) -> Option<&ManifestEntry> {
        self.types.iter().find(|entry| entry.name == name)
    }
}

/// The parsed `contract/v1/VERSION` stamp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContractVersion {
    /// The contract id (`codedon-api`).
    pub contract: String,
    /// The wire version (`v1`).
    pub version: String,
    /// The golden-set generation.
    pub schema_revision: u32,
    /// The golden-set digest.
    pub schema_digest: String,
}

impl ContractVersion {
    /// Parse the `key=value` version file. Unknown keys fail closed.
    pub fn parse(text: &str) -> Result<Self, ContractError> {
        let mut fields: BTreeMap<&str, &str> = BTreeMap::new();
        for (line_number, raw_line) in text.lines().enumerate() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                return Err(ContractError::Format {
                    line: line_number + 1,
                    message: "expected `key=value`".to_string(),
                });
            };
            let key = key.trim();
            let value = value.trim();
            if key.is_empty() {
                return Err(ContractError::Format {
                    line: line_number + 1,
                    message: "empty key".to_string(),
                });
            }
            if fields.insert(key, value).is_some() {
                return Err(ContractError::Format {
                    line: line_number + 1,
                    message: format!("duplicate key `{key}`"),
                });
            }
        }
        for required in ["contract", "version", "schema_revision", "schema_digest"] {
            if !fields.contains_key(required) {
                return Err(ContractError::MissingKey {
                    key: required.to_string(),
                });
            }
        }
        if let Some(unknown) = fields.keys().find(|key| {
            !matches!(
                **key,
                "contract" | "version" | "schema_revision" | "schema_digest"
            )
        }) {
            return Err(ContractError::UnknownKey {
                key: (*unknown).to_string(),
            });
        }
        let revision =
            fields["schema_revision"]
                .parse::<u32>()
                .map_err(|_| ContractError::InvalidValue {
                    key: "schema_revision".to_string(),
                    value: fields["schema_revision"].to_string(),
                })?;
        let digest = fields["schema_digest"];
        if !valid_digest(digest) {
            return Err(ContractError::InvalidDigest {
                value: digest.to_string(),
            });
        }
        Ok(Self {
            contract: fields["contract"].to_string(),
            version: fields["version"].to_string(),
            schema_revision: revision,
            schema_digest: digest.to_string(),
        })
    }

    /// Render the canonical `VERSION` file text.
    #[must_use]
    pub fn render(&self) -> String {
        format!(
            "contract={}\nversion={}\nschema_revision={}\nschema_digest={}\n",
            self.contract, self.version, self.schema_revision, self.schema_digest
        )
    }
}

/// True when `digest` has the `fnv1a128:` prefix and 32 lowercase hex digits.
#[must_use]
pub fn valid_digest(digest: &str) -> bool {
    let Some(hex) = digest.strip_prefix(DIGEST_PREFIX) else {
        return false;
    };
    hex.len() == 32 && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Why the contract files cannot be parsed or are inconsistent.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ContractError {
    /// A required `VERSION` key is missing.
    #[error("contract version stamp is missing `{key}`")]
    MissingKey {
        /// The missing key.
        key: String,
    },
    /// An unexpected `VERSION` key is present.
    #[error("contract version stamp has unknown key `{key}`")]
    UnknownKey {
        /// The unknown key.
        key: String,
    },
    /// A `VERSION` value cannot be parsed.
    #[error("contract version stamp has invalid `{key}` value {value:?}")]
    InvalidValue {
        /// The key.
        key: String,
        /// The value.
        value: String,
    },
    /// The digest is not `fnv1a128:` + 32 hex digits.
    #[error("not a contract digest: {value:?}")]
    InvalidDigest {
        /// The invalid value.
        value: String,
    },
    /// A line is not `key=value`.
    #[error("contract version stamp line {line}: {message}")]
    Format {
        /// 1-based line number.
        line: usize,
        /// What is wrong with it.
        message: String,
    },
    /// The manifest JSON cannot be parsed.
    #[error("contract manifest is invalid: {message}")]
    Manifest {
        /// The parser message.
        message: String,
    },
}

/// The kind of change between the committed golden set and the live one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GoldenChange {
    /// A type/case was added.
    Added {
        /// The case name.
        name: String,
    },
    /// A type/case was removed.
    Removed {
        /// The case name.
        name: String,
    },
    /// A type/case changed.
    Changed {
        /// The case name.
        name: String,
    },
}

impl GoldenChange {
    /// The case name this change refers to.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Added { name } | Self::Removed { name } | Self::Changed { name } => name,
        }
    }
}

/// Compare the committed manifest with the live golden set.
#[must_use]
pub fn compare(prior: &ContractManifest, live: &[GoldenCase]) -> Vec<GoldenChange> {
    let mut changes = Vec::new();
    let mut live_by_name: BTreeMap<&str, &GoldenCase> = BTreeMap::new();
    for case in live {
        live_by_name.insert(case.name.as_str(), case);
    }
    for entry in &prior.types {
        match live_by_name.get(entry.name.as_str()) {
            None => changes.push(GoldenChange::Removed {
                name: entry.name.clone(),
            }),
            Some(case) => {
                if digest_of_case(case) != entry.digest || case.file_path() != entry.file {
                    changes.push(GoldenChange::Changed {
                        name: entry.name.clone(),
                    });
                }
            }
        }
    }
    for case in live {
        if prior.entry(&case.name).is_none() {
            changes.push(GoldenChange::Added {
                name: case.name.clone(),
            });
        }
    }
    changes.sort_by(|left, right| left.name().cmp(right.name()));
    changes
}

/// Render a change list for an error message / CI annotation.
#[must_use]
pub fn summarize_changes(changes: &[GoldenChange]) -> String {
    changes
        .iter()
        .map(|change| match change {
            GoldenChange::Added { name } => format!("added: {name}"),
            GoldenChange::Removed { name } => format!("removed: {name}"),
            GoldenChange::Changed { name } => format!("changed: {name}"),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The outcome of [`gate`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateOutcome {
    /// The golden set is unchanged and the stamp still describes it.
    Unchanged,
    /// The golden set changed and the stamp announces it.
    Announced {
        /// The new schema revision.
        schema_revision: u32,
        /// What changed.
        changes: Vec<GoldenChange>,
    },
}

/// Why [`gate`] refused a change.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ContractViolation {
    /// The golden set changed but `schema_revision` was not bumped.
    #[error(
        "unannounced breaking/schema change: {summary}; bump the schema revision in \
         contract/v1/VERSION (currently {prior_revision}) and add a CHANGELOG section"
    )]
    Unannounced {
        /// The revision the committed contract was at.
        prior_revision: u32,
        /// What changed.
        changes: Vec<GoldenChange>,
        /// Rendered change summary.
        summary: String,
    },
    /// The stamp's digest does not describe the live golden set.
    #[error("contract digest mismatch: VERSION says {found}, live golden set is {expected}")]
    DigestMismatch {
        /// The live digest.
        expected: String,
        /// The digest found in the stamp.
        found: String,
    },
    /// The stamp's revision does not describe the committed contract.
    #[error(
        "contract version mismatch: VERSION says revision {found} / digest {found_digest}, \
         the committed contract is revision {expected} / digest {expected_digest}"
    )]
    VersionMismatch {
        /// Committed revision.
        expected: u32,
        /// Stamp revision.
        found: u32,
        /// Committed digest.
        expected_digest: String,
        /// Stamp digest.
        found_digest: String,
    },
    /// The changelog has no section for the current revision.
    #[error(
        "contract CHANGELOG.md has no `## schema_revision {revision}` section; \
         every revision must be documented"
    )]
    ChangelogMissing {
        /// The revision that needs a section.
        revision: u32,
    },
}

/// True when `changelog` documents `revision` with a `## schema_revision N` heading.
#[must_use]
pub fn changelog_documents(changelog: &str, revision: u32) -> bool {
    let needle = format!("## schema_revision {revision}");
    changelog
        .lines()
        .any(|line| line.trim().trim_end_matches(':') == needle)
}

/// The contract gate: decide whether `live` may replace the committed contract.
///
/// * `prior_manifest` / `prior_revision` describe what is committed on disk.
/// * `stamp` is the parsed `VERSION` file (with any proposed bump).
/// * `changelog` is the text of `contract/v1/CHANGELOG.md` (with any proposed section).
pub fn gate(
    prior_manifest: &ContractManifest,
    prior_revision: u32,
    live: &[GoldenCase],
    stamp: &ContractVersion,
    changelog: &str,
) -> Result<GateOutcome, ContractViolation> {
    let live_digest = digest_of(live);
    let changes = compare(prior_manifest, live);
    if changes.is_empty() && live_digest == prior_manifest.digest {
        if stamp.schema_revision != prior_revision || stamp.schema_digest != live_digest {
            return Err(ContractViolation::VersionMismatch {
                expected: prior_revision,
                found: stamp.schema_revision,
                expected_digest: live_digest,
                found_digest: stamp.schema_digest.clone(),
            });
        }
        return Ok(GateOutcome::Unchanged);
    }
    if stamp.schema_revision <= prior_revision {
        return Err(ContractViolation::Unannounced {
            prior_revision,
            summary: summarize_changes(&changes),
            changes,
        });
    }
    if stamp.schema_digest != live_digest {
        return Err(ContractViolation::DigestMismatch {
            expected: live_digest,
            found: stamp.schema_digest.clone(),
        });
    }
    if !changelog_documents(changelog, stamp.schema_revision) {
        return Err(ContractViolation::ChangelogMissing {
            revision: stamp.schema_revision,
        });
    }
    Ok(GateOutcome::Announced {
        schema_revision: stamp.schema_revision,
        changes,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        CONTRACT_VERSION, ContractManifest, ContractVersion, ContractViolation, GateOutcome,
        GoldenCase, SCHEMA_REVISION, changelog_documents, compare, digest_of, gate,
    };

    fn cases() -> Vec<GoldenCase> {
        vec![
            GoldenCase::new("Alpha", "{\"a\":1}"),
            GoldenCase::new("Beta", "{\"b\":\"x\"}"),
        ]
    }

    fn stamp(revision: u32, digest: &str) -> ContractVersion {
        ContractVersion {
            contract: "codedon-api".to_string(),
            version: CONTRACT_VERSION.to_string(),
            schema_revision: revision,
            schema_digest: digest.to_string(),
        }
    }

    /// A synthetic changelog documenting the current revision and the next one. Kept relative to
    /// [`SCHEMA_REVISION`] so a real contract revision never breaks the mechanism's own tests.
    fn changelog() -> String {
        format!(
            "# Contract changelog\n\n## schema_revision {}\n\n- initial\n\n## schema_revision {}\n\n- changed\n",
            SCHEMA_REVISION,
            SCHEMA_REVISION + 1
        )
    }

    #[test]
    fn digest_is_order_independent_and_case_sensitive() {
        let forward = cases();
        let mut reversed = forward.clone();
        reversed.reverse();
        assert_eq!(digest_of(&forward), digest_of(&reversed));
        assert!(digest_of(&forward).starts_with("fnv1a128:"));
        assert_eq!(digest_of(&forward).len(), "fnv1a128:".len() + 32);

        let mut changed = forward.clone();
        changed[0].canonical = "{\"a\":2}".to_string();
        assert_ne!(digest_of(&forward), digest_of(&changed));
    }

    #[test]
    fn version_file_round_trips_and_fails_closed() {
        let stamp = stamp(SCHEMA_REVISION, &digest_of(&cases()));
        let rendered = stamp.render();
        assert_eq!(ContractVersion::parse(&rendered).expect("parse"), stamp);
        assert!(ContractVersion::parse("contract=codedon-api\n").is_err());
        assert!(ContractVersion::parse(&format!("{}\nunknown=1\n", rendered.trim_end())).is_err());
        assert!(
            ContractVersion::parse(&rendered.replace(
                &format!("schema_revision={SCHEMA_REVISION}"),
                "schema_revision=x"
            ))
            .is_err()
        );
        assert!(ContractVersion::parse(&rendered.replace("fnv1a128:", "sha256:")).is_err());
    }

    #[test]
    fn manifest_round_trips() {
        let manifest = ContractManifest::from_cases(&cases());
        assert_eq!(manifest.types.len(), 2);
        assert_eq!(manifest.types[0].name, "Alpha");
        assert_eq!(manifest.types[1].name, "Beta");
        let json = serde_json::to_string(&manifest).expect("json");
        let parsed: ContractManifest = serde_json::from_str(&json).expect("parse");
        assert_eq!(parsed, manifest);
    }

    #[test]
    fn compare_reports_added_removed_and_changed() {
        let manifest = ContractManifest::from_cases(&cases());
        let mut live = cases();
        live[0].canonical = "{\"a\":9}".to_string();
        live[1] = GoldenCase::new("Gamma", "{}");
        live.push(GoldenCase::new("Delta", "{}"));
        let changes = compare(&manifest, &live);
        assert_eq!(changes.len(), 4);
        let rendered = super::summarize_changes(&changes);
        assert!(rendered.contains("changed: Alpha"));
        assert!(rendered.contains("removed: Beta"));
        assert!(rendered.contains("added: Delta"));
    }

    #[test]
    fn unchanged_contract_passes_with_matching_stamp() {
        let manifest = ContractManifest::from_cases(&cases());
        let outcome = gate(
            &manifest,
            SCHEMA_REVISION,
            &cases(),
            &stamp(SCHEMA_REVISION, &digest_of(&cases())),
            &changelog(),
        )
        .expect("unchanged");
        assert_eq!(outcome, GateOutcome::Unchanged);
    }

    #[test]
    fn a_breaking_change_without_a_version_bump_is_refused() {
        let manifest = ContractManifest::from_cases(&cases());
        let mut live = cases();
        live[0].canonical = "{\"a\":\"now-a-string\"}".to_string();
        let digest = digest_of(&live);
        let violation = gate(
            &manifest,
            SCHEMA_REVISION,
            &live,
            &stamp(SCHEMA_REVISION, &digest),
            &changelog(),
        )
        .expect_err("unannounced");
        assert!(matches!(
            violation,
            ContractViolation::Unannounced { ref changes, .. }
                if changes.iter().any(|change| change.name() == "Alpha")
        ));
    }

    #[test]
    fn a_breaking_change_with_a_bumped_revision_and_changelog_is_announced() {
        let manifest = ContractManifest::from_cases(&cases());
        let mut live = cases();
        live[0].canonical = "{\"a\":\"now-a-string\"}".to_string();
        let outcome = gate(
            &manifest,
            SCHEMA_REVISION,
            &live,
            &stamp(SCHEMA_REVISION + 1, &digest_of(&live)),
            &changelog(),
        )
        .expect("announced");
        assert!(matches!(
            outcome,
            GateOutcome::Announced { schema_revision, .. } if schema_revision == SCHEMA_REVISION + 1
        ));
    }

    #[test]
    fn a_bump_without_a_changelog_section_is_refused() {
        let manifest = ContractManifest::from_cases(&cases());
        let mut live = cases();
        live[0].canonical = "{}".to_string();
        let violation = gate(
            &manifest,
            SCHEMA_REVISION,
            &live,
            &stamp(SCHEMA_REVISION + 7, &digest_of(&live)),
            &changelog(),
        )
        .expect_err("changelog missing");
        assert!(matches!(
            violation,
            ContractViolation::ChangelogMissing { revision } if revision == SCHEMA_REVISION + 7
        ));
    }

    #[test]
    fn a_stale_digest_is_refused() {
        let manifest = ContractManifest::from_cases(&cases());
        let mut live = cases();
        live[0].canonical = "{}".to_string();
        let violation = gate(
            &manifest,
            SCHEMA_REVISION,
            &live,
            &stamp(SCHEMA_REVISION + 1, &digest_of(&cases())),
            &changelog(),
        )
        .expect_err("stale digest");
        assert!(matches!(
            violation,
            ContractViolation::DigestMismatch { .. }
        ));
    }

    #[test]
    fn changelog_sections_are_exact_revisions() {
        let changelog = changelog();
        assert!(changelog_documents(&changelog, SCHEMA_REVISION));
        assert!(changelog_documents(&changelog, SCHEMA_REVISION + 1));
        assert!(!changelog_documents(&changelog, SCHEMA_REVISION + 2));
        assert!(!changelog_documents(&changelog, SCHEMA_REVISION + 10));
    }
}
