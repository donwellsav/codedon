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
//!
//! ## One pass, not twenty
//!
//! Every content rule except the entropy supplement is a literal token prefix plus a
//! body/boundary predicate. The classifier therefore makes **one** Aho-Corasick pass over the
//! bounded window and applies each predicate to the occurrences it finds, instead of running ~20
//! full searches over the same bytes. The apply route classifies every changed staged body, so
//! that pass was the dominant CPU cost of a 2,000-file apply in the debug profile (`docs/gaps-perf.md`
//! §1). The rules, their precedence and the exact boundary semantics are unchanged; the tests keep
//! the pre-rewrite implementation as an equivalence oracle.

use std::sync::LazyLock;

use aho_corasick::{AhoCorasick, AhoCorasickBuilder, MatchKind};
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
    if memchr::memchr(0, window).is_some() {
        return None;
    }
    let text = String::from_utf8_lossy(window);
    hit(rule_for_content(path, &text), SecretKind::Content)
}

fn hit(rule: Option<RuleId>, kind: SecretKind) -> Option<SecretHit> {
    rule.map(|rule| SecretHit { rule, kind })
}

/// The one-pass content scan: every rule is either an occurrence of a literal token prefix with a
/// body/boundary check, or the line-shaped entropy supplement.
///
/// The scan is a single Aho-Corasick pass over the (already bounded) window; each occurrence is
/// checked by the same predicates the old per-rule scans used, and the documented precedence is
/// applied once at the end. See [`Prefix`] for the occurrence check each prefix implies.
fn rule_for_content(path: &RootRelativePath, text: &str) -> Option<RuleId> {
    let mut found = Found::default();
    // Reproduce the old `str::find` scan per prefix: the next search starts one prefix length past
    // the previous occurrence, so an occurrence exactly there has the search start as its left
    // boundary (not a token character).
    let mut last = [usize::MAX; PREFIX_COUNT];
    for occurrence in scanner().find_overlapping_iter(text.as_bytes()) {
        let index = occurrence.pattern().as_usize();
        let (prefix, kind) = PREFIXES[index];
        let start = occurrence.start();
        let end = occurrence.end();
        let rest_start = match last[index] {
            usize::MAX => 0,
            previous => previous + prefix.len(),
        };
        last[index] = start;
        let after = text.get(end..).unwrap_or_default();
        match kind {
            Prefix::PemDash => pem_dash_at(text, start, &mut found),
            Prefix::Aws => {
                if !found.aws && aws_key_at(text, start, after, rest_start) {
                    found.aws = true;
                }
            }
            Prefix::PrefixedToken { slot, min_body } => {
                if !found.slot(slot)
                    && token_body_len(after) >= min_body
                    && boundary_before_ok(text, start, rest_start)
                {
                    found.set(slot);
                }
            }
            Prefix::FixedBody { slot, body_len } => {
                if !found.slot(slot)
                    && token_body_len(after) == body_len
                    && boundary_before_ok(text, start, rest_start)
                {
                    found.set(slot);
                }
            }
            Prefix::Jwt => {
                if !found.jwt && has_jwt(text) {
                    found.jwt = true;
                }
            }
        }
    }
    if found.pem_begin && found.pem_marker {
        return Some("pem_private_key");
    }
    if found.aws {
        return Some("aws_access_key_id");
    }
    if found.slot(Slot::Github) {
        return Some("github_token");
    }
    if found.slot(Slot::Gitlab) {
        return Some("gitlab_token");
    }
    if found.slot(Slot::Slack) {
        return Some("slack_token");
    }
    if found.slot(Slot::Stripe) {
        return Some("stripe_key");
    }
    if found.slot(Slot::Anthropic) {
        return Some("anthropic_key");
    }
    if found.slot(Slot::OpenAi) && !is_lock_or_fixture_path(path) {
        return Some("openai_key");
    }
    if found.slot(Slot::GoogleApi) {
        return Some("google_api_key");
    }
    if found.slot(Slot::GoogleOauth) {
        return Some("google_oauth");
    }
    if found.slot(Slot::Npm) {
        return Some("npm_token");
    }
    if found.jwt {
        return Some("jwt");
    }
    if has_high_entropy_assignment(text) {
        return Some("high_entropy_assignment");
    }
    None
}

/// One content rule a prefix occurrence can satisfy.
#[derive(Clone, Copy)]
#[repr(usize)]
enum Slot {
    /// `ghp_`/`gho_`/…/`github_pat_`.
    Github,
    /// `glpat-`.
    Gitlab,
    /// `xoxb-`/`xoxa-`/… .
    Slack,
    /// `sk_live_`/`rk_live_`.
    Stripe,
    /// `sk-ant-`.
    Anthropic,
    /// The weak `sk-` rule (guarded by the path).
    OpenAi,
    /// `AIza` + exactly 35 token characters.
    GoogleApi,
    /// `ya29.` + exactly 20 token characters.
    GoogleOauth,
    /// `npm_` + exactly 36 token characters.
    Npm,
}

/// The number of [`Slot`] values; the [`Found`] flags are indexed by the enum discriminant.
const SLOT_COUNT: usize = 9;

/// Which rules an occurrence has already satisfied during the one pass.
#[derive(Default)]
struct Found {
    /// A `-----begin ` armour opening occurred.
    pem_begin: bool,
    /// A `private key-----`/`encrypted private key-----` marker occurred.
    pem_marker: bool,
    /// An `AKIA`/`ASIA` key id occurred.
    aws: bool,
    /// Per-provider-token rule flags.
    slots: [bool; SLOT_COUNT],
    /// A JWT-shaped token occurred.
    jwt: bool,
}

impl Found {
    fn slot(&self, slot: Slot) -> bool {
        self.slots[slot as usize]
    }

    fn set(&mut self, slot: Slot) {
        self.slots[slot as usize] = true;
    }
}

/// What one literal prefix occurrence means for a content rule.
#[derive(Clone, Copy)]
enum Prefix {
    /// Five dashes: the PEM armour opening and the tail of its key markers.
    PemDash,
    /// `AKIA`/`ASIA` followed by exactly 16 uppercase/digit characters.
    Aws,
    /// A provider prefix followed by at least `min_body` token characters.
    PrefixedToken {
        /// The rule the occurrence would satisfy.
        slot: Slot,
        /// The minimum body length.
        min_body: usize,
    },
    /// A provider prefix followed by exactly `body_len` token characters.
    FixedBody {
        /// The rule the occurrence would satisfy.
        slot: Slot,
        /// The exact body length.
        body_len: usize,
    },
    /// The canonical first JWT segment opening; the full shape is checked on a hit.
    Jwt,
}

/// Every literal prefix the content rules look for, in automaton pattern-id order.
///
/// Ordering matters only for the pattern ids; rule precedence is the fixed sequence in
/// [`rule_for_content`], exactly the documented order.
const PREFIXES: &[(&str, Prefix)] = &[
    ("-----", Prefix::PemDash),
    ("AKIA", Prefix::Aws),
    ("ASIA", Prefix::Aws),
    (
        "ghp_",
        Prefix::PrefixedToken {
            slot: Slot::Github,
            min_body: 36,
        },
    ),
    (
        "gho_",
        Prefix::PrefixedToken {
            slot: Slot::Github,
            min_body: 36,
        },
    ),
    (
        "ghu_",
        Prefix::PrefixedToken {
            slot: Slot::Github,
            min_body: 36,
        },
    ),
    (
        "ghs_",
        Prefix::PrefixedToken {
            slot: Slot::Github,
            min_body: 36,
        },
    ),
    (
        "ghr_",
        Prefix::PrefixedToken {
            slot: Slot::Github,
            min_body: 36,
        },
    ),
    (
        "github_pat_",
        Prefix::PrefixedToken {
            slot: Slot::Github,
            min_body: 40,
        },
    ),
    (
        "glpat-",
        Prefix::PrefixedToken {
            slot: Slot::Gitlab,
            min_body: 20,
        },
    ),
    (
        "xoxb-",
        Prefix::PrefixedToken {
            slot: Slot::Slack,
            min_body: 10,
        },
    ),
    (
        "xoxa-",
        Prefix::PrefixedToken {
            slot: Slot::Slack,
            min_body: 10,
        },
    ),
    (
        "xoxp-",
        Prefix::PrefixedToken {
            slot: Slot::Slack,
            min_body: 10,
        },
    ),
    (
        "xoxr-",
        Prefix::PrefixedToken {
            slot: Slot::Slack,
            min_body: 10,
        },
    ),
    (
        "xoxs-",
        Prefix::PrefixedToken {
            slot: Slot::Slack,
            min_body: 10,
        },
    ),
    (
        "sk_live_",
        Prefix::PrefixedToken {
            slot: Slot::Stripe,
            min_body: 20,
        },
    ),
    (
        "rk_live_",
        Prefix::PrefixedToken {
            slot: Slot::Stripe,
            min_body: 20,
        },
    ),
    (
        "sk-ant-",
        Prefix::PrefixedToken {
            slot: Slot::Anthropic,
            min_body: 20,
        },
    ),
    (
        "sk-",
        Prefix::PrefixedToken {
            slot: Slot::OpenAi,
            min_body: 20,
        },
    ),
    (
        "AIza",
        Prefix::FixedBody {
            slot: Slot::GoogleApi,
            body_len: 35,
        },
    ),
    (
        "ya29.",
        Prefix::FixedBody {
            slot: Slot::GoogleOauth,
            body_len: 20,
        },
    ),
    (
        "npm_",
        Prefix::FixedBody {
            slot: Slot::Npm,
            body_len: 36,
        },
    ),
    ("eyJ", Prefix::Jwt),
];

/// The number of prefixes (the automaton's pattern count).
const PREFIX_COUNT: usize = PREFIXES.len();

/// The single multi-pattern scanner; building 23 literal patterns is a one-time microsecond cost.
fn scanner() -> &'static AhoCorasick {
    static SCANNER: LazyLock<AhoCorasick> = LazyLock::new(|| {
        AhoCorasickBuilder::new()
            .match_kind(MatchKind::Standard)
            .build(PREFIXES.iter().map(|(prefix, _)| *prefix))
            .expect("the classifier's fixed literal prefixes always build")
    });
    &SCANNER
}

/// Apply the PEM rules to a five-dash occurrence at `start`.
///
/// The old rule was two independent ASCII-case-insensitive contains: a `-----begin ` opening
/// *and* a `private key-----`/`encrypted private key-----` marker, in any order or place. Every
/// such match necessarily aligns its five dashes on a five-dash occurrence, so the same predicates
/// are evaluated locally from each occurrence.
fn pem_dash_at(text: &str, start: usize, found: &mut Found) {
    let bytes = text.as_bytes();
    if !found.pem_begin
        && bytes
            .get(start + 5..start + 11)
            .is_some_and(|tail| tail.eq_ignore_ascii_case(b"begin "))
    {
        found.pem_begin = true;
    }
    if found.pem_marker {
        return;
    }
    let private = start >= 11
        && bytes
            .get(start - 11..start)
            .is_some_and(|head| head.eq_ignore_ascii_case(b"private key"));
    let encrypted = start >= 21
        && bytes
            .get(start - 21..start)
            .is_some_and(|head| head.eq_ignore_ascii_case(b"encrypted private key"));
    if private || encrypted {
        found.pem_marker = true;
    }
}

/// The AWS key-id check for an `AKIA`/`ASIA` occurrence: exactly 16 uppercase/digit characters and
/// a token boundary on both sides.
fn aws_key_at(text: &str, start: usize, after: &str, rest_start: usize) -> bool {
    let body = after
        .bytes()
        .take_while(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
        .count();
    body == 16
        && after
            .as_bytes()
            .get(16)
            .is_none_or(|byte| !is_token_byte(*byte))
        && boundary_before_ok(text, start, rest_start)
}

/// Whether the character before `start` is a token boundary, matching the old `rest[..index]`
/// check: an occurrence that is exactly where the previous per-prefix search resumed has the
/// search start as its boundary.
fn boundary_before_ok(text: &str, start: usize, rest_start: usize) -> bool {
    if start == rest_start {
        return true;
    }
    match start.checked_sub(1).map(|index| text.as_bytes()[index]) {
        // The window start is always a boundary.
        None => true,
        // A non-ASCII byte is the tail of a multi-byte character: never a token character.
        Some(byte) if !byte.is_ascii() => true,
        Some(byte) => !is_token_byte(byte),
    }
}

/// Whether a byte is a token character (`[A-Za-z0-9_-]`); the rules are ASCII.
fn is_token_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-'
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

    // ── the one-pass scanner vs. the old per-rule scans ─────────────────────────────────────
    //
    // The classifier's content rules were rewritten from ~20 full searches per body to one
    // Aho-Corasick pass. The old implementation is kept below **verbatim** as the oracle: every
    // generated and hand-written case below must classify identically.

    /// The pre-rewrite implementation, verbatim, as the equivalence oracle.
    mod reference {
        use codedon_model::RootRelativePath;

        use super::super::{
            CONTENT_SCAN_BYTES, has_high_entropy_assignment, has_jwt, is_lock_or_fixture_path,
        };

        fn is_token_character(character: char) -> bool {
            character.is_ascii_alphanumeric() || character == '_' || character == '-'
        }

        fn token_body_len(text: &str) -> usize {
            text.bytes()
                .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_' || *byte == b'-')
                .count()
        }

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

        fn rule_for_content(path: &RootRelativePath, text: &str) -> Option<&'static str> {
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

        /// The old public wrapper: empty and binary content, the 256 KiB bound, lossy UTF-8.
        pub fn classify(path: &RootRelativePath, content: &[u8]) -> Option<&'static str> {
            if content.is_empty() {
                return None;
            }
            let window = &content[..content.len().min(CONTENT_SCAN_BYTES)];
            if window.contains(&0) {
                return None;
            }
            let text = String::from_utf8_lossy(window);
            rule_for_content(path, &text)
        }
    }

    fn reference_rule(file: &str, content: &[u8]) -> Option<&'static str> {
        reference::classify(&self::path(file), content)
    }

    fn assert_same_rule(file: &str, content: &str) {
        let expected = reference_rule(file, content.as_bytes());
        let observed = content_rule(file, content);
        assert_eq!(observed, expected, "{file}: {content:?}");
    }

    /// A tiny deterministic PRNG (xorshift64*): the corpus must not depend on a random source.
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> u64 {
            let mut value = self.0;
            value ^= value << 13;
            value ^= value >> 7;
            value ^= value << 17;
            self.0 = value;
            value
        }

        fn below(&mut self, bound: usize) -> usize {
            let bound = u64::try_from(bound).unwrap_or(1).max(1);
            usize::try_from(self.next() % bound).unwrap_or(0)
        }
    }

    /// Fragments that deliberately splice prefixes onto token bodies, boundaries and separators.
    const FRAGMENTS: &[&str] = &[
        "-----",
        "-----BEGIN ",
        "-----begin ",
        "BEGIN ",
        "BEGIN",
        "PRIVATE KEY",
        "private key",
        "encrypted private key",
        "ENCRYPTED PRIVATE KEY",
        "-----END ",
        "AKIA",
        "ASIA",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "glpat-",
        "xoxb-",
        "xoxa-",
        "xoxp-",
        "xoxr-",
        "xoxs-",
        "sk_live_",
        "rk_live_",
        "sk-ant-",
        "sk-",
        "AIza",
        "ya29.",
        "npm_",
        "eyJ",
        "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.sig",
        "AAAA",
        "aaaa",
        "0123456789",
        "abc",
        "_",
        "-",
        "--",
        ".",
        ":",
        "=",
        "\"",
        "'",
        " ",
        "\n",
        "\t",
        "/",
        "\\",
        "é",
        "→",
        "🚀",
        "\u{FFFD}",
        "token",
        "secret",
        "key",
        "password",
    ];

    /// Generated corpus: fragment splice-ups plus raw-byte cases (invalid UTF-8 included).
    /// A tight alphabet of the characters every prefix is made of, so generated strings collide
    /// with real prefixes (and their boundaries/overlaps) far more often than free text does.
    const DENSE_ALPHABET: &[u8] = b"AKI- sk_ghp aeyJ29.privtencryptnmxobrlcd0123456789\n";

    fn generated_corpus() -> Vec<Vec<u8>> {
        let mut rng = Lcg(0x5eed_1a5e_0dc0_ffee);
        let mut corpus = Vec::new();
        for _ in 0..2_500 {
            let mut text = String::new();
            for _ in 0..rng.below(9) {
                match rng.below(12) {
                    0..=6 => text.push_str(FRAGMENTS[rng.below(FRAGMENTS.len())]),
                    7 => text.push_str(&"A".repeat(rng.below(3) * 20 + 1)),
                    8 => text.push_str(&"a".repeat(rng.below(3) * 20 + 1)),
                    9 => text.push_str(&"7".repeat(rng.below(3) * 20 + 1)),
                    10 => text.push_str(&"-".repeat(rng.below(8) + 1)),
                    _ => text.push_str(&FRAGMENTS[rng.below(FRAGMENTS.len())].repeat(2)),
                }
            }
            corpus.push(text.into_bytes());
            // A raw-byte sibling: any non-NUL byte, so invalid UTF-8 reaches the same gate while
            // the lossy conversion and the byte-based boundary rule are both exercised.
            let mut raw = Vec::new();
            for _ in 0..rng.below(40) {
                raw.push(u8::try_from(rng.below(255) + 1).unwrap_or(1));
            }
            corpus.push(raw);
        }
        // Dense-alphabet strings: short, prefix-saturated, and the highest-value differential
        // (boundaries, adjacent prefixes, overlapping prefixes, PEM half-splices).
        for _ in 0..1_500 {
            let mut dense = Vec::new();
            for _ in 0..rng.below(60) {
                dense.push(DENSE_ALPHABET[rng.below(DENSE_ALPHABET.len())]);
            }
            corpus.push(dense);
        }
        corpus
    }

    #[test]
    fn the_one_pass_scanner_is_equivalent_to_the_old_rule_scans() {
        let files = [
            "src/main.rs",
            "fixtures/example.txt",
            "Cargo.lock",
            "testdata/keys/x.txt",
            "config/.env.production",
        ];
        for content in generated_corpus() {
            for file in files {
                let expected = reference_rule(file, &content);
                let observed = classify_content(&path(file), &content).map(|hit| hit.rule);
                assert_eq!(observed, expected, "content {content:?} at {file}");
            }
        }
    }

    #[test]
    fn the_one_pass_scanner_keeps_the_scan_bound_and_binary_gate() {
        // The prefix sits beyond the scan window: neither implementation scans there.
        let mut beyond = "x".repeat(super::CONTENT_SCAN_BYTES + 10);
        beyond.push_str("AKIAIOSFODNN7EXAMPLE");
        assert_eq!(
            content_rule("big.txt", &beyond),
            reference_rule("big.txt", beyond.as_bytes())
        );
        assert_eq!(content_rule("big.txt", &beyond), None);
        // NUL beyond the window is not seen; NUL inside it is the binary gate.
        let mut nul_beyond = "x".repeat(super::CONTENT_SCAN_BYTES + 10);
        nul_beyond.push('\0');
        assert_eq!(
            content_rule("big.txt", &nul_beyond),
            reference_rule("big.txt", nul_beyond.as_bytes())
        );
        let mut nul_inside = "AKIAIOSFODNN7EXAMPLE".to_string();
        nul_inside.push('\0');
        assert_eq!(
            content_rule("big.txt", &nul_inside),
            reference_rule("big.txt", nul_inside.as_bytes())
        );
        assert_eq!(content_rule("big.txt", &nul_inside), None);
    }

    #[test]
    fn scanner_edge_cases_match_the_old_semantics() {
        // Adjacent occurrences: the old per-prefix `find` resumes exactly at the next prefix, and
        // an occurrence there has the search start as its left boundary (so the `_` before it does
        // not refuse it). The one-pass scan reproduces that with its per-pattern resume point.
        let adjacent = format!("xghp_ghp_{}", "A".repeat(36));
        assert_eq!(content_rule("a.rs", &adjacent), Some("github_token"));
        assert_same_rule("a.rs", &adjacent);
        // A token-character before an ordinary occurrence still refuses it.
        let embedded = format!("xghp_{}", "A".repeat(36));
        assert_eq!(content_rule("a.rs", &embedded), None);
        assert_same_rule("a.rs", &embedded);
        // A non-ASCII character is not a token character: the boundary is accepted.
        let unicode = format!("éghp_{}", "A".repeat(36));
        assert_eq!(content_rule("a.rs", &unicode), Some("github_token"));
        assert_same_rule("a.rs", &unicode);

        // AWS: exactly 16 uppercase/digit characters and a token boundary after them; a trailing
        // token byte (`-`, `_`, a letter) refuses the match.
        assert_eq!(
            content_rule("a.rs", "AKIAIOSFODNN7EXAMPLE"),
            Some("aws_access_key_id")
        );
        assert_eq!(content_rule("a.rs", "xAKIAIOSFODNN7EXAMPLE"), None);
        assert_eq!(
            content_rule("a.rs", "AKIAIOSFODNN7EXAMPLE-"),
            None,
            "a dash is a token character for the AWS right boundary"
        );
        assert_eq!(content_rule("a.rs", "AKIAIOSFODNN7EXAMPL"), None);
        assert_same_rule("a.rs", "AKIAIOSFODNN7EXAMPLE-");
        // The periodic `AKIA` pattern overlaps itself at distance 3; the overlapped occurrence is
        // never a candidate in the old scan and must not become one here.
        let overlapping = format!("AKIAKIA{}", "A".repeat(16));
        assert_eq!(
            content_rule("a.rs", &overlapping),
            reference_rule("a.rs", overlapping.as_bytes()),
        );

        // Fixed-length bodies: exactly 35/20/36 token characters, and a longer token run refuses.
        let google = format!("AIza{}", "A".repeat(35));
        assert_eq!(content_rule("a.rs", &google), Some("google_api_key"));
        assert_eq!(
            content_rule("a.rs", &format!("AIza{}", "A".repeat(34))),
            None
        );
        assert_eq!(
            content_rule("a.rs", &format!("AIza{}", "A".repeat(36))),
            None
        );
        let oauth = format!("ya29.{}", "A".repeat(20));
        assert_eq!(content_rule("a.rs", &oauth), Some("google_oauth"));
        let npm = format!("npm_{}", "A".repeat(36));
        assert_eq!(content_rule("a.rs", &npm), Some("npm_token"));

        // Minimum body lengths and the wrong-case prefix.
        assert_eq!(
            content_rule("a.rs", &format!("ghp_{}", "A".repeat(35))),
            None
        );
        assert_eq!(
            content_rule("a.rs", &format!("ghp_{}", "A".repeat(36))),
            Some("github_token")
        );
        assert_eq!(
            content_rule("a.rs", &format!("github_pat_{}", "A".repeat(39))),
            None
        );
        assert_eq!(
            content_rule("a.rs", &format!("github_pat_{}", "A".repeat(40))),
            Some("github_token")
        );
        assert_eq!(
            content_rule("a.rs", &format!("GHP_{}", "A".repeat(40))),
            None
        );
        // The `_` inside *the prefix itself* is a token character but the body is still counted
        // after the whole prefix.
        assert_eq!(
            content_rule("a.rs", &format!("ghp_-{}", "A".repeat(35))),
            Some("github_token")
        );

        // Provider precedence and the weak openai rule's path guard.
        assert_eq!(
            content_rule("a.rs", &format!("sk_live_{}", "A".repeat(20))),
            Some("stripe_key")
        );
        assert_eq!(
            content_rule("a.rs", &format!("sk-ant-{}", "A".repeat(20))),
            Some("anthropic_key")
        );
        assert_eq!(
            content_rule("src/x.rs", &format!("sk-{}", "A".repeat(20))),
            Some("openai_key")
        );
        assert_eq!(
            content_rule("Cargo.lock", &format!("sk-{}", "A".repeat(20))),
            None
        );
        assert_eq!(
            content_rule("Cargo.lock", &format!("sk-ant-{}", "A".repeat(20))),
            Some("anthropic_key"),
            "the strong anthropic rule is not path-guarded"
        );
        // `sk-` inside an identifier is not a token start.
        assert_eq!(
            content_rule("a.rs", &format!("disk-{}", "A".repeat(20))),
            None
        );
        // The AWS rule wins over every later rule.
        assert_eq!(
            content_rule(
                "a.rs",
                &format!("AKIAIOSFODNN7EXAMPLE ghp_{}", "A".repeat(36))
            ),
            Some("aws_access_key_id")
        );

        // PEM: the old rule is two independent case-insensitive contains, in any order/place, and
        // needs five trailing dashes on the marker.
        assert_eq!(
            content_rule("a.rs", "-----BEGIN RSA PRIVATE KEY-----\nMIIEow\n"),
            Some("pem_private_key")
        );
        assert_eq!(
            content_rule(
                "a.rs",
                "private key-----\nother text\n-----BEGIN CERTIFICATE-----\n"
            ),
            Some("pem_private_key"),
            "the two halves need not be adjacent or in order"
        );
        assert_eq!(
            content_rule("a.rs", "-----BeGiN eNcRyPtEd PrIvAtE kEy-----"),
            Some("pem_private_key")
        );
        assert_eq!(
            content_rule("a.rs", "-----BEGIN RSA PRIVATE KEY----"),
            None,
            "four trailing dashes are not the five-dash marker"
        );
        assert_eq!(
            content_rule("a.rs", "-----BEGIN CERTIFICATE-----\n"),
            None,
            "an opening without a key marker is not a private key"
        );
        assert_eq!(content_rule("a.rs", "private key-----"), None);
        assert_eq!(
            content_rule("a.rs", "-------BEGIN "),
            None,
            "a six-dash run still exposes the five-dash opening: no marker, so no hit"
        );

        // JWT: gated on the canonical `eyJ` first segment, shape checked in full.
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.\
                   dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8";
        assert_eq!(content_rule("fixture.txt", jwt), Some("jwt"));
        assert_eq!(content_rule("fixture.txt", "eyJ short"), None);

        // Every hand-written case must equal the old implementation.
        for case in [
            adjacent.as_str(),
            embedded.as_str(),
            unicode.as_str(),
            "AKIAIOSFODNN7EXAMPLE",
            "xAKIAIOSFODNN7EXAMPLE",
            "AKIAIOSFODNN7EXAMPLE-",
            "AKIAIOSFODNN7EXAMPL",
            overlapping.as_str(),
            google.as_str(),
            oauth.as_str(),
            npm.as_str(),
            "-----BEGIN RSA PRIVATE KEY-----\nMIIEow\n",
            "private key-----\nother text\n-----BEGIN CERTIFICATE-----\n",
            "-----BeGiN eNcRyPtEd PrIvAtE kEy-----",
            "-----BEGIN RSA PRIVATE KEY----",
            "-----BEGIN CERTIFICATE-----\n",
            "private key-----",
            "-------BEGIN ",
            jwt,
            "eyJ short",
        ] {
            assert_same_rule("a.rs", case);
        }
    }

    #[test]
    fn scanner_classifies_a_clean_large_body_without_a_hit() {
        // The apply path classifies every changed body; a 256 KiB clean body must stay a miss and
        // must not allocate a lowered copy (the scanner is byte-based and lossy-UTF-8 borrowing).
        let body = "y".repeat(super::CONTENT_SCAN_BYTES);
        assert_eq!(content_rule("big.txt", &body), None);
        assert_eq!(reference_rule("big.txt", body.as_bytes()), None);
    }
}
