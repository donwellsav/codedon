//! Secret classification: a small, **explicit**, hand-rolled policy with stable rule ids.
//!
//! This is a security boundary, so it is first-party code with a written policy rather than a
//! scanner crate (research §7, E34). It is deliberately **pure** (`&str` path + `&[u8]` content in,
//! a [`SecretHit`] or nothing out) so it can be unit-tested and fuzzed without a filesystem.
//!
//! ## The policy matrix (what a hit *does*) — research §7.4
//!
//! | surface | filename class | content hit |
//! | --- | --- | --- |
//! | user read (`GET /v1/files/read`) | allowed, `FileMeta.sensitive = true` | allowed, `sensitive = true` |
//! | user write (`PUT /v1/files/write`) | allowed | allowed — **a user's own save is never blocked by a heuristic** |
//! | agent fs gate (step 10) | refused (`file_secret_refused`) | refused (`file_secret_refused`) with the rule id |
//! | listing | listed, flagged | — |
//! | index/search (step 8) | excluded | excluded |
//! | logs/tracing | path allowed, never content | rule id only, never content |
//!
//! [`SecretPolicy::Warn`] is the route-facing policy; [`SecretPolicy::Refuse`] is the agent gate's
//! policy. A refusal is typed and explanatory and is **never** a silent truncation or a redacted
//! write (a redacted write would corrupt the user's file).
//!
//! ## What is deliberately *not* classified
//!
//! `.gitignore`, `Cargo.toml`, `*.lock`, `credentials.rs`, a test fixture whose *name* says key —
//! filename classes are cheap and high-precision, and content rules carry the rest. The false-
//! positive corpus in the tests pins that promise per rule.

use codedon_model::RootRelativePath;

use crate::error::CoreError;

/// The stable id of one classifier rule. The id appears in `details.rule` and in the audit log;
/// the matched **value never does**.
pub type RuleId = &'static str;

/// How the hit was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretKind {
    /// The path's filename (or a directory-aware convention) matched.
    Filename,
    /// The content matched a provider/structural rule.
    Content,
}

/// One classifier hit: the stable rule id and how it matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SecretHit {
    /// The stable rule id (`env_file`, `pem_private_key`, `aws_access_key_id`, …).
    pub rule: RuleId,
    /// Filename class or content rule.
    pub kind: SecretKind,
}

/// What a caller does with a hit.
///
/// The default for the user-facing routes is [`Self::Warn`]: the entry is flagged (`sensitive`),
/// the read/write proceeds. [`Self::Refuse`] is the agent fs gate (step 10) and refuses with a
/// typed `file_secret_refused` carrying the rule id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SecretPolicy {
    /// Flag and allow (user reads/writes).
    #[default]
    Warn,
    /// Refuse the access (agent fs gate).
    Refuse,
}

/// How much of a file's content the content rules scan.
///
/// Bounded so a 4 MiB read cannot become a 4 MiB regex problem; a key in the first 256 KiB of a
/// source/config file is found, and the 1 MiB write cap means every write is fully scanned.
pub const CONTENT_SCAN_BYTES: usize = 256 * 1024;

/// How many lines the entropy rule inspects (a minified bundle is one giant line by design; the
/// line-length shape check excludes it, and this cap bounds the work).
const ENTROPY_SCAN_LINES: usize = 4_096;

/// The longest line the entropy rule considers; longer is treated as generated/minified.
const ENTROPY_MAX_LINE: usize = 512;

/// Classify a workspace-relative path by filename conventions (directory-aware where git has one).
///
/// `case_insensitive` follows the volume trait (Windows NTFS and default APFS are insensitive);
/// `.env` typed in any case is the same filename on those volumes.
#[must_use]
pub fn classify_path(path: &RootRelativePath, case_insensitive: bool) -> Option<SecretHit> {
    hit(
        rule_for_path(path.as_str(), case_insensitive),
        SecretKind::Filename,
    )
}

/// Directory-aware and extension-aware filename rules.
fn rule_for_path(path: &str, case_insensitive: bool) -> Option<RuleId> {
    let fold = |text: &str| {
        if case_insensitive {
            text.to_lowercase()
        } else {
            text.to_string()
        }
    };
    let folded_path = fold(path);
    let name = folded_path.rsplit('/').next().unwrap_or(&folded_path);
    if name == ".env" || name.starts_with(".env.") {
        return Some("env_file");
    }
    // A workspace path may be exactly the sensitive convention, or end with it.
    for (suffix, rule) in [
        (".aws/credentials", "cloud_credential"),
        (
            ".config/gcloud/application_default_credentials.json",
            "cloud_credential",
        ),
        (".azure/", "cloud_credential"),
        (".kube/config", "cloud_credential"),
        (".docker/config.json", "cloud_credential"),
        (".dockercfg", "cloud_credential"),
        (".cargo/credentials", "package_registry"),
        (".cargo/credentials.toml", "package_registry"),
        (".gem/credentials", "package_registry"),
        (".git-credentials", "vcs_credential"),
        (".git/config", "vcs_credential"),
        (".hg/hgrc", "vcs_credential"),
    ] {
        if folded_path == suffix
            || folded_path.ends_with(&format!("/{suffix}"))
            || folded_path.contains(&format!("/{suffix}"))
        {
            return Some(rule);
        }
    }
    if name.starts_with("service-account") && name.ends_with(".json") {
        return Some("cloud_credential");
    }
    for (single, rule) in [
        (".npmrc", "package_registry"),
        (".pypirc", "package_registry"),
        (".netrc", "package_registry"),
    ] {
        if name == single {
            return Some(rule);
        }
    }
    let compare_name = if case_insensitive {
        name.to_ascii_lowercase()
    } else {
        name.to_string()
    };
    let extension = compare_name
        .rsplit_once('.')
        .map(|(_, extension)| extension)
        .unwrap_or_default();
    if matches!(
        extension,
        "pem" | "key" | "p12" | "pfx" | "jks" | "keystore" | "asc" | "gpg"
    ) || matches!(
        compare_name.as_str(),
        "id_rsa" | "id_ed25519" | "id_ecdsa" | "id_dsa"
    ) {
        return Some("private_key");
    }
    if matches!(extension, "kdbx" | "kdb" | "keychain") || compare_name == ".htpasswd" {
        return Some("password_store");
    }
    None
}

/// Classify file content, bounded to [`CONTENT_SCAN_BYTES`]. First rule wins (the order is the
/// documented table in research §7.3).
///
/// `path` is used only for the openai weak-rule guard (a lockfile/fixture path is not a live key)
/// and to keep the classifier independent of the caller.
#[must_use]
pub fn classify_content(path: &RootRelativePath, content: &[u8]) -> Option<SecretHit> {
    if content.is_empty() {
        return None;
    }
    let window = &content[..content.len().min(CONTENT_SCAN_BYTES)];
    // Binary content is not a text secret (and the text routes refuse it before this runs).
    if window.contains(&0) {
        return None;
    }
    let text = String::from_utf8_lossy(window);
    hit(rule_for_content(path, &text), SecretKind::Content)
}

fn hit(rule: Option<RuleId>, kind: SecretKind) -> Option<SecretHit> {
    rule.map(|rule| SecretHit { rule, kind })
}

/// The ordered content rules (research §7.3).
fn rule_for_content(path: &RootRelativePath, text: &str) -> Option<RuleId> {
    // The rules are ASCII; an ASCII case-insensitive scan avoids allocating a lowercased copy of a
    // 256 KiB window (the apply route classifies every staged file's body).
    if contains_ascii_ci(text, "-----begin ")
        && (contains_ascii_ci(text, "private key-----")
            || contains_ascii_ci(text, "encrypted private key-----"))
    {
        return Some("pem_private_key");
    }
    if has_aws_key(text) {
        return Some("aws_access_key_id");
    }
    if has_prefixed_token(text, &["ghp_", "gho_", "ghu_", "ghs_", "ghr_"], 36)
        || has_prefixed_token(text, &["github_pat_"], 40)
    {
        return Some("github_token");
    }
    if has_prefixed_token(text, &["glpat-"], 20) {
        return Some("gitlab_token");
    }
    if has_prefixed_token(text, &["xoxb-", "xoxa-", "xoxp-", "xoxr-", "xoxs-"], 10) {
        return Some("slack_token");
    }
    if has_prefixed_token(text, &["sk_live_", "rk_live_"], 20) {
        return Some("stripe_key");
    }
    if has_prefixed_token(text, &["sk-ant-"], 20) {
        return Some("anthropic_key");
    }
    if !is_lock_or_fixture_path(path) && has_prefixed_token(text, &["sk-"], 20) {
        return Some("openai_key");
    }
    if has_fixed_body(text, "AIza", 35) {
        return Some("google_api_key");
    }
    if has_fixed_body(text, "ya29.", 20) {
        return Some("google_oauth");
    }
    if has_fixed_body(text, "npm_", 36) {
        return Some("npm_token");
    }
    if has_jwt(text) {
        return Some("jwt");
    }
    if has_high_entropy_assignment(text) {
        return Some("high_entropy_assignment");
    }
    None
}

/// ASCII-case-insensitive `contains`. The classifier's rules are all ASCII, and this avoids allocating
/// a lowercased copy of the scanned window (the apply route classifies every staged file's body).
fn contains_ascii_ci(haystack: &str, needle: &str) -> bool {
    let needle = needle.as_bytes();
    let hay = haystack.as_bytes();
    if needle.is_empty() {
        return true;
    }
    if needle.len() > hay.len() {
        return false;
    }
    let first = needle[0].to_ascii_lowercase();
    let mut start = 0usize;
    loop {
        let lower = memchr::memchr(first, &hay[start..]);
        let upper = if first.is_ascii_lowercase() {
            memchr::memchr(first.to_ascii_uppercase(), &hay[start..])
        } else {
            None
        };
        let offset = match (lower, upper) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => return false,
        };
        let index = start + offset;
        if index + needle.len() > hay.len() {
            return false;
        }
        if hay[index..index + needle.len()].eq_ignore_ascii_case(needle) {
            return true;
        }
        start = index + 1;
    }
}

/// Count the leading token characters (`[A-Za-z0-9_-]`) of `text` as a byte length.
///
/// Token characters are ASCII, so the byte count is also the char count (the callers use it as an
/// index into the byte slice and as a char count).
fn token_body_len(text: &str) -> usize {
    text.bytes()
        .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_' || *byte == b'-')
        .count()
}

/// A token with one of `prefixes` followed by at least `min_body` body characters, delimited by
/// non-token characters on both sides (so `AKIA…` inside a longer identifier does not match).
fn has_prefixed_token(text: &str, prefixes: &[&str], min_body: usize) -> bool {
    for prefix in prefixes {
        let mut rest = text;
        while let Some(index) = rest.find(prefix) {
            let after_prefix = &rest[index + prefix.len()..];
            let body_len = token_body_len(after_prefix);
            let boundary_before = rest[..index]
                .chars()
                .next_back()
                .is_none_or(|character| !is_token_character(character));
            if body_len >= min_body && boundary_before {
                let boundary_after = after_prefix
                    .as_bytes()
                    .get(body_len)
                    .is_none_or(|byte| !byte.is_ascii_alphanumeric() && *byte != b'_');
                if boundary_after {
                    return true;
                }
            }
            rest = &rest[index + prefix.len()..];
        }
    }
    false
}

/// A token with a fixed-length body of token characters.
fn has_fixed_body(text: &str, prefix: &str, body_len: usize) -> bool {
    let mut rest = text;
    while let Some(index) = rest.find(prefix) {
        let after = &rest[index + prefix.len()..];
        let body = token_body_len(after);
        let before_ok = rest[..index]
            .chars()
            .next_back()
            .is_none_or(|character| !is_token_character(character));
        let exactly = body == body_len
            && after
                .as_bytes()
                .get(body_len)
                .is_none_or(|byte| !byte.is_ascii_alphanumeric() && *byte != b'_');
        if before_ok && exactly {
            return true;
        }
        rest = &rest[index + prefix.len()..];
    }
    false
}

fn has_aws_key(text: &str) -> bool {
    for prefix in ["AKIA", "ASIA"] {
        let mut rest = text;
        while let Some(index) = rest.find(prefix) {
            let after = &rest[index + prefix.len()..];
            let body = after
                .bytes()
                .take_while(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
                .count();
            let before_ok = rest[..index]
                .chars()
                .next_back()
                .is_none_or(|character| !is_token_character(character));
            if before_ok
                && body == 16
                && after
                    .as_bytes()
                    .get(16)
                    .is_none_or(|byte| !is_token_character(*byte as char))
            {
                return true;
            }
            rest = &rest[index + prefix.len()..];
        }
    }
    false
}

fn has_jwt(text: &str) -> bool {
    for token in text.split(|character: char| {
        !(character.is_ascii_alphanumeric()
            || character == '_'
            || character == '-'
            || character == '.')
    }) {
        let segments: Vec<&str> = token.split('.').collect();
        if segments.len() != 3 {
            continue;
        }
        if segments[0].len() >= 8
            && segments[0].starts_with("eyJ")
            && segments[1].len() >= 8
            && segments[2].len() >= 8
            && segments.iter().all(|segment| {
                segment.chars().all(|character| {
                    character.is_ascii_alphanumeric() || character == '_' || character == '-'
                })
            })
        {
            return true;
        }
    }
    false
}

/// Key names that make an assignment worth an entropy check.
const SUGGESTIVE_KEY_PARTS: &[&str] = &[
    "secret",
    "token",
    "key",
    "password",
    "passwd",
    "apikey",
    "api_key",
    "api-key",
    "credential",
];

/// Quoted/bare assignments of a long high-entropy value to a suggestive key.
///
/// The entropy gate is deliberately a **supplement**, never the primary signal: test fixtures,
/// hashes, colours, UUIDs, base64 images and minified lines are excluded by shape.
fn has_high_entropy_assignment(text: &str) -> bool {
    for line in text.lines().take(ENTROPY_SCAN_LINES) {
        if line.len() > ENTROPY_MAX_LINE {
            continue;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with('#') {
            continue;
        }
        let Some((raw_key, raw_value)) = trimmed.split_once([':', '=']) else {
            continue;
        };
        let key = raw_key
            .trim()
            .trim_matches(['"', '\'', ' '])
            .to_ascii_lowercase();
        let normalised_key: String = key
            .chars()
            .filter(|character| {
                character.is_ascii_alphanumeric() || *character == '_' || *character == '-'
            })
            .collect();
        if !SUGGESTIVE_KEY_PARTS
            .iter()
            .any(|part| normalised_key.contains(part))
        {
            continue;
        }
        let value = raw_value.trim().trim_end_matches([',', ';']).trim();
        let value = value.trim_matches(['"', '\'', ' ']);
        if value.len() < 24 || value.chars().count() < 24 {
            continue;
        }
        if value.len() > 512 {
            continue;
        }
        if is_excluded_value_shape(value) {
            continue;
        }
        if shannon_entropy(value) >= 4.0 {
            return true;
        }
    }
    false
}

fn is_excluded_value_shape(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    if lower.starts_with("data:")
        || lower.starts_with("base64,")
        || lower.starts_with("image/")
        || lower.contains("data:image")
    {
        return true;
    }
    // Hashes: 32–64 hex characters (a commit sha, a content digest) are identities, not secrets.
    if (32..=64).contains(&value.len()) && value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return true;
    }
    // A UUID is an identifier.
    let uuid_len = 36;
    if value.len() == uuid_len && value.as_bytes()[8] == b'-' && value.as_bytes()[13] == b'-' {
        return true;
    }
    false
}

/// Shannon entropy in bits per character (over bytes).
#[must_use]
pub fn shannon_entropy(value: &str) -> f64 {
    if value.is_empty() {
        return 0.0;
    }
    let mut counts = [0_u32; 256];
    let mut total = 0_u32;
    for byte in value.bytes() {
        counts[byte as usize] += 1;
        total += 1;
    }
    let total = f64::from(total);
    counts
        .iter()
        .filter(|count| **count > 0)
        .map(|count| {
            let probability = f64::from(*count) / total;
            -probability * probability.log2()
        })
        .sum()
}

fn is_token_character(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '_' || character == '-'
}

fn is_lock_or_fixture_path(path: &RootRelativePath) -> bool {
    let lower = path.as_str().to_lowercase();
    lower.ends_with(".lock")
        || lower.contains("/fixtures/")
        || lower.contains("/testdata/")
        || lower.starts_with("fixtures/")
        || lower.starts_with("testdata/")
}

/// Apply the policy: [`SecretPolicy::Warn`] always allows; [`SecretPolicy::Refuse`] returns the
/// typed refusal with the rule id (never the value).
pub fn enforce(
    policy: SecretPolicy,
    path: &RootRelativePath,
    hit: Option<SecretHit>,
) -> Result<(), CoreError> {
    match (policy, hit) {
        (SecretPolicy::Refuse, Some(hit)) => Err(CoreError::SecretRefused {
            rule: hit.rule.to_string(),
            path: path.as_str().to_string(),
        }),
        _ => Ok(()),
    }
}

/// The classifier's verdict for a listing row or read: was anything matched?
#[must_use]
pub fn is_sensitive(
    path: &RootRelativePath,
    content: Option<&[u8]>,
    case_insensitive: bool,
) -> bool {
    classify_path(path, case_insensitive).is_some()
        || content.is_some_and(|content| classify_content(path, content).is_some())
}

#[cfg(test)]
mod tests {
    use super::{
        SecretKind, SecretPolicy, classify_content, classify_path, enforce, shannon_entropy,
    };
    use codedon_model::RootRelativePath;

    fn path(text: &str) -> RootRelativePath {
        RootRelativePath::parse(text).expect("relative path")
    }

    fn content_rule(path: &str, content: &str) -> Option<&'static str> {
        classify_content(&self::path(path), content.as_bytes()).map(|hit| hit.rule)
    }

    // ── filename classes ────────────────────────────────────────────────────────────────────
    #[test]
    fn filename_classes_are_classified() {
        for (name, rule) in [
            (".env", "env_file"),
            (".env.local", "env_file"),
            ("config/.env.production", "env_file"),
            ("id_ed25519", "private_key"),
            ("certs/server.pem", "private_key"),
            ("certs/server.P12", "private_key"),
            ("keystore.jks", "private_key"),
            ("vault.kdbx", "password_store"),
            (".npmrc", "package_registry"),
            (".cargo/credentials", "package_registry"),
            (".git-credentials", "vcs_credential"),
            (".aws/credentials", "cloud_credential"),
            (".kube/config", "cloud_credential"),
            ("service-account-prod.json", "cloud_credential"),
        ] {
            let hit = classify_path(&path(name), true);
            assert_eq!(hit.map(|hit| hit.rule), Some(rule), "{name}");
            assert_eq!(hit.map(|hit| hit.kind), Some(SecretKind::Filename));
        }
    }

    #[test]
    fn ordinary_source_and_config_files_are_not_classified() {
        for name in [
            ".gitignore",
            "Cargo.toml",
            "Cargo.lock",
            "package-lock.json",
            "src/credentials.rs",
            "docs/secret-policy.md",
            "fixtures/keys/README.md",
            "test_key_fixture.rs",
            ".codedon/workspace.json",
        ] {
            assert!(classify_path(&path(name), true).is_none(), "{name}");
        }
    }

    #[test]
    fn filename_matching_follows_the_volume_case_trait() {
        assert!(classify_path(&path(".ENV"), true).is_some());
        assert!(classify_path(&path(".ENV"), false).is_none());
        assert!(classify_path(&path("Certs/SERVER.PEM"), true).is_some());
        assert!(classify_path(&path("Certs/SERVER.PEM"), false).is_none());
    }

    // ── content rules (positive) ───────────────────────────────────────────────────────────
    #[test]
    fn provider_tokens_are_found() {
        let cases = [
            (
                "aws.rs",
                "let key = \"AKIAIOSFODNN7EXAMPLE\";",
                "aws_access_key_id",
            ),
            ("ci.yml", "token: AKIAABCDEFGHIJKLMNOP", "aws_access_key_id"),
            (
                "a.rs",
                "ghp_0123456789abcdefghijklmnopqrstuvwxyz",
                "github_token",
            ),
            (
                "b.rs",
                "github_pat_0123456789abcdefghijklmnopqrstuvwxyzABCDEFG",
                "github_token",
            ),
            ("c.rs", "glpat-0123456789abcdefghij", "gitlab_token"),
            ("d.rs", "xoxb-0123456789-abc", "slack_token"),
            ("e.rs", "sk_live_0123456789abcdefghij", "stripe_key"),
            ("f.rs", "sk-ant-0123456789abcdefghij", "anthropic_key"),
            ("g.rs", "sk-0123456789abcdefghij", "openai_key"),
            (
                "h.rs",
                "AIzaAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
                "google_api_key",
            ),
            ("i.rs", "ya29.AAAAAAAAAAAAAAAAAAAA", "google_oauth"),
            (
                "j.rs",
                "npm_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
                "npm_token",
            ),
        ];
        for (file, body, rule) in cases {
            assert_eq!(content_rule(file, body), Some(rule), "{file}: {body}");
        }
    }

    #[test]
    fn a_pem_private_key_is_authoritative() {
        let body = "-----BEGIN RSA PRIVATE KEY-----\nMIIEow…\n-----END RSA PRIVATE KEY-----\n";
        assert_eq!(content_rule("notes.txt", body), Some("pem_private_key"));
        let encrypted = "-----BEGIN ENCRYPTED PRIVATE KEY-----\nAAAA\n";
        assert_eq!(
            content_rule("notes.txt", encrypted),
            Some("pem_private_key")
        );
    }

    #[test]
    fn a_jwt_is_classified_but_not_the_first_rule() {
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8";
        assert_eq!(content_rule("fixture.txt", jwt), Some("jwt"));
    }

    #[test]
    fn a_high_entropy_assignment_is_supplemental() {
        let body = "secret_token = \"8f3k2m9p1q7r4s6t0u2v5w8x1y3z7a4b\"\n";
        assert_eq!(
            content_rule("config.rs", body),
            Some("high_entropy_assignment")
        );
        let plain = "let secret = \"short\";\n";
        assert_eq!(content_rule("config.rs", plain), None);
    }

    // ── the false-positive corpus: route-facing user content must stay zero-hit ─────────────
    #[test]
    fn legitimate_content_produces_no_or_the_documented_hits() {
        // Zero-hit fixtures: lockfiles, docs, colours, hashes, UUIDs, base64 images, minified JS.
        let zero_hit = [
            (
                "Cargo.lock",
                "[[package]]\nname = \"serde\"\nversion = \"1.0.229\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\nchecksum = \"9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08\"\n",
            ),
            (
                "styles.css",
                ".theme { --accent: #ff8800; --muted: #5a5a5a; }\n",
            ),
            (
                "README.md",
                "Rotate the key by editing the account settings; see `docs/keys.md`.\n",
            ),
            (
                "ids.rs",
                "const ID: &str = \"0192f3c4-a5b6-7c8d-9e0f-a1b2c3d4e5f6\";\n",
            ),
            (
                "image.txt",
                "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==\n",
            ),
            (
                "min.js",
                "!function(e){e.exports=function(e){return e&&e.__esModule?e:{default:e}}}(this);\n",
            ),
        ];
        for (file, body) in zero_hit {
            assert_eq!(content_rule(file, body), None, "{file}");
        }

        // A fixture's deliberate example key is still *classified* (the policy allows the user's
        // read and flags it); the test pins that the rule is the documented one.
        assert_eq!(
            content_rule("fixtures/example.txt", "AKIAIOSFODNN7EXAMPLE"),
            Some("aws_access_key_id")
        );
    }

    #[test]
    fn content_scan_is_bounded_and_binary_is_skipped() {
        let mut huge = "x".repeat(super::CONTENT_SCAN_BYTES + 10);
        huge.push_str("AKIAIOSFODNN7EXAMPLE");
        assert_eq!(content_rule("big.txt", &huge), None);
        assert_eq!(content_rule("blob.bin", "AKIAIOSFODNN7EXAMPLE\u{0}"), None);
    }

    #[test]
    fn entropy_of_known_values() {
        assert_eq!(shannon_entropy(""), 0.0);
        assert_eq!(shannon_entropy("aaaaaaaa"), 0.0);
        assert!((shannon_entropy("abcd") - 2.0).abs() < 1e-9);
    }

    // ── policy matrix ──────────────────────────────────────────────────────────────────────
    #[test]
    fn warn_allows_and_refuse_refuses_with_the_rule_id_but_never_the_value() {
        let hit = super::SecretHit {
            rule: "env_file",
            kind: SecretKind::Filename,
        };
        assert!(enforce(SecretPolicy::Warn, &path(".env"), Some(hit)).is_ok());
        let error = enforce(SecretPolicy::Refuse, &path(".env"), Some(hit)).expect_err("refused");
        assert_eq!(error.code(), "file_secret_refused");
        let rendered = error.to_string();
        assert!(rendered.contains("env_file"));
        assert!(!rendered.contains("SECRET_VALUE"));
        assert!(enforce(SecretPolicy::Refuse, &path("src/main.rs"), None).is_ok());
    }

    #[test]
    fn is_sensitive_combines_path_and_content() {
        assert!(super::is_sensitive(&path(".env"), None, true));
        assert!(super::is_sensitive(
            &path("src/main.rs"),
            Some(b"AKIAIOSFODNN7EXAMPLE"),
            true
        ));
        assert!(!super::is_sensitive(
            &path("src/main.rs"),
            Some(b"fn main() {}"),
            true
        ));
    }
}
