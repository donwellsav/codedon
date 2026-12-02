//! argv and URL redaction: a pure, testable policy with stable rule ids.
//!
//! The product rule (architecture §8.4, research B3 §4.3) is that a job row stores
//! `argv_redacted` **always**, and the raw argv only when redaction changed nothing (then `retry`
//! is allowed). A job whose argv needed masking is not retryable: retry must never ask the user to
//! retype a secret, and the secret must never be persisted.
//!
//! Three rules, in order:
//!
//! 1. **Flag values**: `--token x`, `--password=x`, `--api-key x`, … mask the *value*. `-p` is
//!    masked only when the program is a known credential-taking tool (never guessed for `cargo`
//!    or `git`, where `-p` means package/partial).
//! 2. **Assignments**: `NAME=value` where `NAME` matches the secret classifier's assignment rules
//!    (`*_TOKEN`, `*_SECRET`, `*_PASSWORD`, `*_KEY`, …) masks the value.
//! 3. **URL userinfo**: `scheme://user:pass@host` masks the `pass` part — the user name is kept
//!    (it is not the secret and it helps the user recognise the command).
//!
//! Everything else is kept verbatim: a redaction that mangles arguments is worse than none.

/// The replacement text. Deliberately not `***` (which could itself be an argv value) and short
/// enough that the redacted line stays readable.
pub const MASK: &str = "<redacted>";

/// One redaction hit: which argument index and which rule masked part of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedactionHit {
    /// The argv index (0 is the program).
    pub index: usize,
    /// The stable rule id.
    pub rule: &'static str,
}

/// The result of redacting an argv.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redacted {
    /// The argv with secrets replaced by [`MASK`].
    pub argv: Vec<String>,
    /// True when at least one value was masked.
    pub redacted: bool,
    /// The hits, in argv order (for the audit detail; never the value).
    pub hits: Vec<RedactionHit>,
}

impl Redacted {
    /// Whether the argv can be persisted in the clear (and therefore retried).
    #[must_use]
    pub fn retryable(&self) -> bool {
        !self.redacted
    }
}

/// Flags whose **next** argument is a secret value.
pub const SECRET_FLAGS: &[&str] = &[
    "--token",
    "--password",
    "--passwd",
    "--secret",
    "--api-key",
    "--apikey",
    "--auth",
    "--access-token",
    "--client-secret",
    "--auth-token",
    "--bearer",
    "--private-key",
];

/// Short `-p` is a secret only for these programs (the old engine's explicit list).
pub const SHORT_P_CREDENTIAL_TOOLS: &[&str] = &[
    "docker",
    "docker.exe",
    "podman",
    "helm",
    "helm.exe",
    "vault",
    "vault.exe",
    "gh",
    "gh.exe",
    "mysql",
    "mysql.exe",
    "psql",
    "psql.exe",
    "redis-cli",
    "redis-cli.exe",
];

/// Assignment name fragments that make a `NAME=value` argument a secret (the classifier's rules).
pub const SECRET_NAME_FRAGMENTS: &[&str] = &[
    "TOKEN",
    "SECRET",
    "PASSWORD",
    "PASSWD",
    "API_KEY",
    "APIKEY",
    "ACCESS_KEY",
    "PRIVATE_KEY",
    "CLIENT_SECRET",
    "CREDENTIAL",
    "AUTH",
];

/// Redact an argv.
///
/// The program (index 0) is never masked: a user must still see which command ran, and a secret
/// in a program name is not a supported shape.
#[must_use]
pub fn redact_argv(argv: &[String]) -> Redacted {
    let mut out: Vec<String> = Vec::with_capacity(argv.len());
    let mut hits = Vec::new();
    let program = argv
        .first()
        .map(|value| program_name(value))
        .unwrap_or_default();
    let short_p_secret = SHORT_P_CREDENTIAL_TOOLS
        .iter()
        .any(|tool| tool.eq_ignore_ascii_case(&program));
    let mut index = 0usize;
    while index < argv.len() {
        let argument = &argv[index];
        if index == 0 {
            out.push(argument.clone());
            index += 1;
            continue;
        }
        // Rule 1: a flag whose value is the next argument, or `--flag=value` in one token.
        if let Some(flag) = split_secret_flag(argument) {
            match flag {
                SecretFlag::ValueInNext(next_flag) => {
                    out.push(next_flag);
                    if index + 1 < argv.len() {
                        out.push(MASK.to_string());
                        hits.push(RedactionHit {
                            index: index + 1,
                            rule: "flag_value",
                        });
                        index += 2;
                    } else {
                        index += 1;
                    }
                    continue;
                }
                SecretFlag::Inline { flag } => {
                    out.push(format!("{flag}={MASK}"));
                    hits.push(RedactionHit {
                        index,
                        rule: "flag_value",
                    });
                    index += 1;
                    continue;
                }
            }
        }
        // `-p` for a known credential-taking tool: `-p value` or `-pvalue`.
        if short_p_secret {
            if argument == "-p" {
                out.push(argument.clone());
                if index + 1 < argv.len() {
                    out.push(MASK.to_string());
                    hits.push(RedactionHit {
                        index: index + 1,
                        rule: "short_p_value",
                    });
                    index += 2;
                } else {
                    index += 1;
                }
                continue;
            }
            if let Some(rest) = argument.strip_prefix("-p")
                && !rest.is_empty()
                && !rest.starts_with('-')
            {
                out.push(format!("-p{MASK}"));
                hits.push(RedactionHit {
                    index,
                    rule: "short_p_value",
                });
                index += 1;
                continue;
            }
        }
        // Rule 2: `NAME=value` where NAME looks secret.
        if let Some((name, value)) = argument.split_once('=')
            && is_secret_name(name)
            && !value.is_empty()
        {
            out.push(format!("{name}={MASK}"));
            hits.push(RedactionHit {
                index,
                rule: "assignment",
            });
            index += 1;
            continue;
        }
        // Rule 3: URL userinfo.
        if let Some(masked) = redact_userinfo(argument) {
            out.push(masked);
            hits.push(RedactionHit {
                index,
                rule: "url_userinfo",
            });
            index += 1;
            continue;
        }
        out.push(argument.clone());
        index += 1;
    }
    Redacted {
        redacted: !hits.is_empty(),
        argv: out,
        hits,
    }
}

/// The program's file name, lower-cased, for the short-`-p` tool check.
fn program_name(value: &str) -> String {
    std::path::Path::new(value)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(value)
        .to_ascii_lowercase()
}

enum SecretFlag {
    /// Keep the flag, mask the next argument.
    ValueInNext(String),
    /// `--flag=value`; keep the flag, mask the value.
    Inline { flag: String },
}

fn split_secret_flag(argument: &str) -> Option<SecretFlag> {
    let (name, inline) = match argument.split_once('=') {
        Some((name, value)) => (name, Some(value)),
        None => (argument, None),
    };
    if !SECRET_FLAGS
        .iter()
        .any(|flag| flag.eq_ignore_ascii_case(name))
    {
        return None;
    }
    match inline {
        Some(_) => Some(SecretFlag::Inline {
            flag: name.to_string(),
        }),
        None => Some(SecretFlag::ValueInNext(argument.to_string())),
    }
}

/// Whether an assignment name (before `=`) is secret by the classifier's rules.
#[must_use]
pub fn is_secret_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    // A short/dotted name (`PATH`, `TMPDIR`, `a.b`) is not an assignment we redact; the rule is
    // for environment-style names.
    if upper.is_empty() || !upper.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return false;
    }
    SECRET_NAME_FRAGMENTS
        .iter()
        .any(|fragment| upper.contains(fragment))
}

/// Mask the password in `scheme://user:pass@host`; return `None` when there is no userinfo.
#[must_use]
pub fn redact_userinfo(value: &str) -> Option<String> {
    let scheme_end = value.find("://")?;
    let rest = &value[scheme_end + 3..];
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let at = authority.rfind('@')?;
    let userinfo = &authority[..at];
    let (user, password) = userinfo.split_once(':')?;
    if user.is_empty() || password.is_empty() {
        return None;
    }
    let host = &authority[at + 1..];
    let tail = &rest[authority_end..];
    Some(format!(
        "{}://{user}:{MASK}@{host}{tail}",
        &value[..scheme_end]
    ))
}

#[cfg(test)]
mod tests {
    use super::{MASK, is_secret_name, redact_argv, redact_userinfo};

    fn argv(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_string()).collect()
    }

    #[test]
    fn flag_values_are_masked_in_both_forms() {
        let redacted = redact_argv(&argv(&["git", "push", "--token", "abc123"]));
        assert_eq!(redacted.argv, argv(&["git", "push", "--token", MASK]));
        assert!(redacted.redacted);
        assert!(!redacted.retryable());
        assert_eq!(redacted.hits[0].rule, "flag_value");

        let redacted = redact_argv(&argv(&["tool", "--password=hunter2"]));
        assert_eq!(
            redacted.argv,
            argv(&["tool", &format!("--password={MASK}")])
        );
    }

    #[test]
    fn a_clean_argv_is_kept_verbatim_and_stays_retryable() {
        let original = argv(&["cargo", "check", "-p", "codedon-api", "--locked"]);
        let redacted = redact_argv(&original);
        assert_eq!(redacted.argv, original);
        assert!(!redacted.redacted);
        assert!(redacted.retryable());
        assert!(redacted.hits.is_empty());
    }

    #[test]
    fn short_p_is_only_a_secret_for_credential_tools() {
        let cargo = redact_argv(&argv(&["cargo", "test", "-p", "codedon-jobs"]));
        assert_eq!(cargo.argv, argv(&["cargo", "test", "-p", "codedon-jobs"]));
        assert!(!cargo.redacted);

        let docker = redact_argv(&argv(&["docker", "login", "-p", "s3cret"]));
        assert_eq!(docker.argv, argv(&["docker", "login", "-p", MASK]));
        assert!(docker.redacted);
    }

    #[test]
    fn assignments_with_secret_names_are_masked() {
        let redacted = redact_argv(&argv(&["env", "API_KEY=abc", "PATH=/usr/bin"]));
        assert_eq!(
            redacted.argv,
            argv(&["env", &format!("API_KEY={MASK}"), "PATH=/usr/bin"])
        );
        assert!(is_secret_name("GITHUB_TOKEN"));
        assert!(is_secret_name("client_secret"));
        assert!(!is_secret_name("PATH"));
        assert!(!is_secret_name("HOME"));
    }

    #[test]
    fn url_userinfo_is_masked_but_the_user_name_is_kept() {
        assert_eq!(
            redact_userinfo("https://alice:secret@example.test/repo.git").as_deref(),
            Some("https://alice:<redacted>@example.test/repo.git")
        );
        assert_eq!(redact_userinfo("https://example.test/repo.git"), None);
        let redacted = redact_argv(&argv(&["git", "clone", "https://a:b@h.test/r"]));
        assert_eq!(redacted.hits[0].rule, "url_userinfo");
    }

    #[test]
    fn a_secret_never_survives_in_the_redacted_argv() {
        let cases = [
            vec!["tool", "--token", "SUPERSECRET"],
            vec!["tool", "--api-key=SUPERSECRET"],
            vec!["docker", "login", "-p", "SUPERSECRET"],
            vec!["env", "MY_SECRET=SUPERSECRET", "x"],
            vec!["git", "clone", "https://u:SUPERSECRET@h.test/r"],
        ];
        for case in cases {
            let redacted = redact_argv(&argv(&case));
            assert!(redacted.redacted, "{case:?} must be redacted");
            assert!(
                redacted
                    .argv
                    .iter()
                    .all(|argument| !argument.contains("SUPERSECRET")),
                "{case:?} leaked the secret"
            );
        }
    }
}
