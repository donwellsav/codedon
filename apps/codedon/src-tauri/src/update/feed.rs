//! The static update feed: manifest parsing, platform selection, version comparison, rollout and
//! kill-switch rules.
//!
//! The Tauri updater plugin fetches and deserialises the manifest itself, but it only understands
//! `version`, `notes`, `pub_date` and `platforms`. B7 adds four fields the plugin ignores and the
//! shell reads from `Update::raw_json` (the plugin documents `raw_json` as exactly that seam):
//!
//! ```jsonc
//! {
//!   "version": "0.4.2",
//!   "notes": "…",
//!   "pub_date": "2026-12-02T18:00:00Z",
//!   "channel": "stable",              // the channel this build follows
//!   "rollout": 25,                    // percent of installs offered this release; absent = 100
//!   "min_supported_version": "0.3.0", // below this, the release is security-required
//!   "artifact_sha256": "…",
//!   "platform_signature": { … },      // publisher identity facts recorded/verified
//!   "platforms": {
//!     "windows-x86_64-nsis": { "url": "…", "signature": "…" },
//!     "windows-x86_64":      { "url": "…", "signature": "…" },  // plain fallback
//!     …
//!   }
//! }
//! ```
//!
//! This module is pure: no network, no files, no clock. Every decision the state machine makes is a
//! function here, which is what the tests exercise without a feed server.

use std::collections::BTreeMap;

/// A feed failure with a stable update error code.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{code}: {message}")]
pub struct FeedError {
    /// The stable error code (`update_feed_invalid`, …).
    pub code: String,
    /// The human message.
    pub message: String,
}

impl FeedError {
    fn invalid(message: impl Into<String>) -> Self {
        Self {
            code: "update_feed_invalid".to_string(),
            message: message.into(),
        }
    }
}

/// One platform's download entry.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct PlatformEntry {
    /// The artifact URL.
    pub url: String,
    /// The base64 minisign signature text (the `.sig` file content, base64-encoded).
    pub signature: String,
}

/// The publisher facts the release job records in the manifest (informational; the shell verifies
/// the real thing locally).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub struct PlatformSignature {
    /// Windows Authenticode facts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub windows: Option<WindowsSignature>,
    /// macOS Developer ID facts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub macos: Option<MacosSignature>,
}

/// The recorded Windows signer.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct WindowsSignature {
    /// The expected subject CN.
    #[serde(default)]
    pub publisher: Option<String>,
    /// The signing certificate SHA-256 (recorded; not pinned).
    #[serde(default)]
    pub sha256: Option<String>,
}

/// The recorded macOS signer.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct MacosSignature {
    /// The pinned Team ID.
    #[serde(default)]
    pub team_id: Option<String>,
    /// The notarytool submission id.
    #[serde(default)]
    pub notary_submission: Option<String>,
}

/// The parsed feed.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct FeedManifest {
    /// The announced version (required).
    pub version: String,
    /// Release notes.
    #[serde(default)]
    pub notes: Option<String>,
    /// Publication date (opaque string; displayed only).
    #[serde(default)]
    pub pub_date: Option<String>,
    /// The channel this release belongs to.
    #[serde(default)]
    pub channel: Option<String>,
    /// Percent of installs offered this release (absent = 100).
    #[serde(default)]
    pub rollout: Option<u8>,
    /// Security-required minimum version.
    #[serde(default)]
    pub min_supported_version: Option<String>,
    /// SHA-256 of the primary artifact (audit aid; minisign remains the authority).
    #[serde(default)]
    pub artifact_sha256: Option<String>,
    /// Recorded publisher facts.
    #[serde(default)]
    pub platform_signature: Option<PlatformSignature>,
    /// The platform download entries keyed by updater target.
    #[serde(default)]
    pub platforms: BTreeMap<String, PlatformEntry>,
}

/// The platform entry the shell will download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectedPlatform {
    /// The manifest key that matched (`windows-x86_64-nsis`).
    pub key: String,
    /// The download URL.
    pub url: String,
    /// The minisign signature text (base64).
    pub signature: String,
}

impl FeedManifest {
    /// Parse the plugin's `raw_json`. The plugin has already validated `version`; this validates the
    /// extra shape the shell reads and never silently accepts a manifest it cannot reason about.
    pub fn parse(raw: &serde_json::Value) -> Result<Self, FeedError> {
        let manifest: Self = serde_json::from_value(raw.clone()).map_err(|error| {
            FeedError::invalid(format!("the update manifest is malformed: {error}"))
        })?;
        if manifest.version.trim().is_empty() {
            return Err(FeedError::invalid("the update manifest has no version"));
        }
        if manifest.platforms.is_empty() {
            return Err(FeedError::invalid("the update manifest names no platforms"));
        }
        Ok(manifest)
    }

    /// Select the platform entry for this build: the bundle-qualified key first, then the plain
    /// `{os}-{arch}` fallback the plugin itself falls back to.
    pub fn select(
        &self,
        os: &str,
        arch: &str,
        bundle_type: &str,
    ) -> Result<SelectedPlatform, FeedError> {
        let keys = target_candidates(os, arch, Some(bundle_type));
        for key in keys {
            if let Some(entry) = self.platforms.get(&key) {
                return Ok(SelectedPlatform {
                    key,
                    url: entry.url.clone(),
                    signature: entry.signature.clone(),
                });
            }
        }
        Err(FeedError::invalid(format!(
            "the update manifest has no entry for {os}-{arch} ({bundle_type}); keys: {}",
            self.platforms
                .keys()
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        )))
    }

    /// True when this build's channel matches the feed's channel (a feed with no channel is
    /// accepted for the stable channel only).
    pub fn channel_matches(&self, channel: &str) -> bool {
        match self.channel.as_deref() {
            None => channel == "stable",
            Some(announced) => announced == channel,
        }
    }

    /// Whether the rollout offers this release to the given cohort. Absent rollout means 100 %.
    pub fn rollout_allows(&self, cohort: u8) -> bool {
        rollout_allows(self.rollout, cohort)
    }

    /// True when `current` is below the security-required minimum.
    pub fn below_minimum(&self, current: &str) -> bool {
        self.min_supported_version
            .as_deref()
            .is_some_and(|minimum| !version_at_least(current, minimum))
    }
}

/// The updater target keys to try, most specific first.
///
/// The plugin builds `{os}-{arch}-{bundle_type}` from the compiled binary's bundle marker and falls
/// back to `{os}-{arch}`; this function returns the same order so a manifest generated either way is
/// found. `bundle_type` is `nsis` on Windows, `app` on macOS.
#[must_use]
pub fn target_candidates(os: &str, arch: &str, bundle_type: Option<&str>) -> Vec<String> {
    let mut keys = Vec::new();
    if let Some(bundle) = bundle_type {
        keys.push(format!("{os}-{arch}-{bundle}"));
    }
    keys.push(format!("{os}-{arch}"));
    keys
}

/// The bundle type this build installs with (`nsis`/`app`), matching the updater plugin.
#[must_use]
pub fn bundle_type() -> &'static str {
    if cfg!(windows) {
        "nsis"
    } else if cfg!(target_os = "macos") {
        "app"
    } else {
        "appimage"
    }
}

/// The updater OS name the plugin uses (`windows`/`darwin`/`linux`).
#[must_use]
pub fn os_name() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    }
}

/// The updater architecture name (`x86_64`/`aarch64`).
#[must_use]
pub fn arch_name() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else if cfg!(target_arch = "x86_64") {
        "x86_64"
    } else {
        std::env::consts::ARCH
    }
}

/// Rollout gate. `None` = 100 %.
#[must_use]
pub fn rollout_allows(rollout: Option<u8>, cohort: u8) -> bool {
    match rollout {
        None => true,
        Some(percent) => percent > 0 && (u16::from(cohort) < u16::from(percent.min(100))),
    }
}

/// A parsed version: `major.minor.patch` plus an optional prerelease.
///
/// Semver ordering: a prerelease sorts **below** its release (`1.0.0-rc.1 < 1.0.0`), which `Option`'s
/// derived ordering gets backwards, so `Ord` is implemented explicitly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    parts: [u64; 3],
    prerelease: Option<String>,
}

impl Version {
    /// Parse `[v]major[.minor[.patch]][-prerelease]`.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim().trim_start_matches(['v', 'V']);
        let (numeric, prerelease) = match text.split_once('-') {
            Some((numeric, prerelease)) => (numeric, Some(prerelease.to_string())),
            None => (text, None),
        };
        let mut parts = [0u64; 3];
        let mut count = 0;
        for (index, piece) in numeric.split('.').enumerate() {
            if index >= 3 {
                return None;
            }
            parts[index] = piece.parse().ok()?;
            count += 1;
        }
        if count == 0 {
            return None;
        }
        Some(Self { parts, prerelease })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        match self.parts.cmp(&other.parts) {
            std::cmp::Ordering::Equal => match (&self.prerelease, &other.prerelease) {
                (None, None) => std::cmp::Ordering::Equal,
                // A release outranks any prerelease of the same numeric version.
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (Some(_), None) => std::cmp::Ordering::Less,
                (Some(left), Some(right)) => left.cmp(right),
            },
            ordering => ordering,
        }
    }
}

/// True when `candidate` is a higher version than `current`. A prerelease sorts below its release.
#[must_use]
pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (Version::parse(candidate), Version::parse(current)) {
        (Some(candidate), Some(current)) => candidate > current,
        // A non-semver version can only be compared literally; refuse to invent an upgrade.
        _ => false,
    }
}

/// True when `current` is at least `minimum`.
#[must_use]
pub fn version_at_least(current: &str, minimum: &str) -> bool {
    match (Version::parse(current), Version::parse(minimum)) {
        (Some(current), Some(minimum)) => current >= minimum,
        _ => false,
    }
}

/// What a check should do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckDecision {
    /// The feed announced a newer release this install may install.
    Offer {
        /// The version.
        version: String,
        /// True when the release is below the security-required minimum.
        required: bool,
    },
    /// The feed's version is not newer than the current build.
    UpToDate,
    /// A staged rollout held this install back.
    Held {
        /// The percent offered.
        rollout: Option<u8>,
    },
}

/// Decide what to do with a parsed manifest.
#[must_use]
pub fn decide_check(
    manifest: &FeedManifest,
    current_version: &str,
    channel: &str,
    cohort: u8,
    manual: bool,
) -> CheckDecision {
    if !is_newer(&manifest.version, current_version) {
        return CheckDecision::UpToDate;
    }
    if !manifest.channel_matches(channel) {
        return CheckDecision::UpToDate;
    }
    let required = manifest.below_minimum(current_version);
    // A manual check is the user explicitly asking; it always sees the release. An automatic check
    // honours the rollout (that is the whole point of a staged rollout).
    if !manual && !manifest.rollout_allows(cohort) {
        return CheckDecision::Held {
            rollout: manifest.rollout,
        };
    }
    CheckDecision::Offer {
        version: manifest.version.clone(),
        required,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CheckDecision, FeedError, FeedManifest, arch_name, decide_check, is_newer, os_name,
        rollout_allows, target_candidates, version_at_least,
    };
    use serde_json::json;

    fn manifest(value: serde_json::Value) -> FeedManifest {
        FeedManifest::parse(&value).expect("parse")
    }

    fn feed() -> FeedManifest {
        manifest(json!({
            "version": "0.2.0",
            "notes": "fix",
            "pub_date": "2026-12-02T18:00:00Z",
            "channel": "stable",
            "rollout": 25,
            "min_supported_version": "0.1.0",
            "platforms": {
                "windows-x86_64-nsis": { "url": "https://feed/codedon_0.2.0_x64-setup.exe", "signature": "c2ln" },
                "windows-x86_64": { "url": "https://feed/fallback.exe", "signature": "c2ln" },
                "darwin-aarch64-app": { "url": "https://feed/codedon.app.tar.gz", "signature": "c2ln" },
                "darwin-x86_64": { "url": "https://feed/fallback-app.tar.gz", "signature": "c2ln" }
            }
        }))
    }

    #[test]
    fn a_manifest_parses_with_the_extra_fields_and_platform_fallbacks() {
        let manifest = feed();
        assert_eq!(manifest.version, "0.2.0");
        assert_eq!(manifest.rollout, Some(25));
        let windows = manifest
            .select("windows", "x86_64", "nsis")
            .expect("windows");
        assert_eq!(windows.key, "windows-x86_64-nsis");
        // The plain fallback is found when the bundle-qualified key is absent.
        let macos = manifest.select("darwin", "x86_64", "app").expect("macos");
        assert_eq!(macos.key, "darwin-x86_64");
        let candidates = target_candidates("windows", "x86_64", Some("nsis"));
        assert_eq!(
            candidates,
            vec![
                "windows-x86_64-nsis".to_string(),
                "windows-x86_64".to_string()
            ]
        );
    }

    #[test]
    fn a_manifest_with_no_platforms_is_rejected() {
        let error = FeedManifest::parse(&json!({ "version": "0.2.0" })).expect_err("refused");
        assert!(matches!(error, FeedError { ref code, .. } if code == "update_feed_invalid"));
        assert!(error.message.contains("platforms"));
        let error = FeedManifest::parse(&json!({ "version": "0.2.0", "platforms": {} }))
            .expect_err("refused");
        assert!(error.message.contains("no platform"));
    }

    #[test]
    fn an_unmatched_platform_names_the_keys_it_saw() {
        let error = feed()
            .select("linux", "x86_64", "appimage")
            .expect_err("no linux entry");
        assert!(error.message.contains("windows-x86_64-nsis"), "{error}");
    }

    #[test]
    fn semver_comparison_is_strict_and_prereleases_sort_below_releases() {
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("0.2.1", "0.2.0"));
        assert!(!is_newer("0.2.0", "0.2.0"));
        assert!(!is_newer("0.1.9", "0.2.0"));
        assert!(is_newer("1.0.0", "1.0.0-rc.1"));
        assert!(!is_newer("1.0.0-rc.1", "1.0.0"));
        assert!(!is_newer("not-a-version", "0.1.0"));
        assert!(version_at_least("0.1.1", "0.1.0"));
        assert!(!version_at_least("0.0.9", "0.1.0"));
    }

    #[test]
    fn the_decisions_cover_newer_held_stale_required_and_channel() {
        let feed = feed();
        assert_eq!(
            decide_check(&feed, "0.1.0", "stable", 0, false),
            CheckDecision::Offer {
                version: "0.2.0".to_string(),
                required: false
            }
        );
        // Cohort 50 is outside a 25 % rollout for an automatic check…
        assert_eq!(
            decide_check(&feed, "0.1.0", "stable", 50, false),
            CheckDecision::Held { rollout: Some(25) }
        );
        // …but a manual check always offers it.
        assert!(matches!(
            decide_check(&feed, "0.1.0", "stable", 50, true),
            CheckDecision::Offer { .. }
        ));
        // Not newer: up to date, even manually.
        assert_eq!(
            decide_check(&feed, "0.2.0", "stable", 0, true),
            CheckDecision::UpToDate
        );
        // Wrong channel: never offered automatically; the channel switch is explicit.
        assert_eq!(
            decide_check(&feed, "0.1.0", "nightly", 0, true),
            CheckDecision::UpToDate
        );
        // Below the security minimum the offer is marked required.
        let required = manifest(json!({
            "version": "0.2.0",
            "min_supported_version": "0.2.0",
            "platforms": { "windows-x86_64-nsis": { "url": "u", "signature": "s" } }
        }));
        assert!(matches!(
            decide_check(&required, "0.1.0", "stable", 0, false),
            CheckDecision::Offer { required: true, .. }
        ));
        // A feed with no channel is only accepted for stable.
        let no_channel = manifest(json!({
            "version": "0.2.0",
            "platforms": { "windows-x86_64-nsis": { "url": "u", "signature": "s" } }
        }));
        assert!(matches!(
            decide_check(&no_channel, "0.1.0", "stable", 0, false),
            CheckDecision::Offer { .. }
        ));
        assert_eq!(
            decide_check(&no_channel, "0.1.0", "nightly", 0, false),
            CheckDecision::UpToDate
        );
    }

    #[test]
    fn the_rollout_gate_is_a_percent_bucket_and_never_negative() {
        assert!(rollout_allows(None, 99));
        assert!(rollout_allows(Some(100), 99));
        assert!(rollout_allows(Some(25), 24));
        assert!(!rollout_allows(Some(25), 25));
        assert!(!rollout_allows(Some(0), 0));
    }

    #[test]
    fn the_platform_names_match_the_plugin() {
        // These strings are the plugin's target vocabulary; a mismatch means every client misses
        // its own platform entry.
        assert!(["windows", "darwin", "linux"].contains(&os_name()));
        assert!(["x86_64", "aarch64"].contains(&arch_name()));
    }
}
