//! The engine bearer token, held only in the shell.
//!
//! The token is 32 random bytes hex-encoded to 64 lowercase characters, written by the engine to
//! `<data-dir>/engine.token` (mode `0600` on Unix; per-user ACL on Windows). The webview has **no
//! path to it**: no command returns it, no status/health record includes it, no log line prints it,
//! and the shell's only client is the typed proxy in [`super::client`] — never a generic
//! "call this URL" escape hatch (research §10.4).
//!
//! Properties enforced here:
//!
//! - the in-memory value is zeroized on drop (`zeroize::Zeroizing`);
//! - `Debug` is redacted;
//! - the type is deliberately **not** `Serialize`/`Deserialize`, so it cannot leak through a command
//!   result by accident — a compile error is the guard;
//! - `PartialEq` is not implemented, so no code can compare tokens byte-by-byte (and the shell has
//!   no reason to: the engine compares, the shell presents).

use std::fs;
use std::path::Path;

use zeroize::Zeroizing;

use super::EngineError;

/// The number of hex characters in a token (`32` random bytes).
pub const TOKEN_HEX_LEN: usize = 64;

/// A token loaded from `engine.token`, zeroized on drop.
pub struct EngineToken {
    hex: Zeroizing<String>,
}

impl EngineToken {
    /// Load and validate a token file.
    ///
    /// Validation mirrors the engine's parser exactly: exactly 64 lowercase-hex characters after
    /// trimming trailing whitespace. Anything else is refused rather than sent (a malformed token
    /// would otherwise produce a confusing 401).
    pub fn load(path: &Path) -> Result<Self, EngineError> {
        let text = fs::read_to_string(path).map_err(|error| EngineError::InvalidRecord {
            message: format!("cannot read the engine token file: {error}"),
        })?;
        Self::parse(&text)
    }

    /// Parse a token from its file text.
    pub fn parse(text: &str) -> Result<Self, EngineError> {
        let trimmed = text.trim();
        if trimmed.len() != TOKEN_HEX_LEN {
            return Err(EngineError::InvalidRecord {
                message: format!(
                    "the engine token is not {TOKEN_HEX_LEN} characters (found {})",
                    trimmed.len()
                ),
            });
        }
        if !trimmed
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(EngineError::InvalidRecord {
                message: "the engine token is not lowercase hex".to_string(),
            });
        }
        Ok(Self {
            hex: Zeroizing::new(trimmed.to_string()),
        })
    }

    /// The `Authorization: Bearer <token>` header value.
    ///
    /// The returned string contains the secret; callers must not log it. It is wrapped in
    /// `Zeroizing` so the transient copy is wiped, but reqwest necessarily copies the bytes into
    /// its request header for the duration of the call.
    #[must_use]
    pub fn authorization_value(&self) -> Zeroizing<String> {
        Zeroizing::new(format!("Bearer {}", self.hex.trim()))
    }

    /// True when `candidate` is exactly this token (used only by tests to assert non-disclosure).
    #[must_use]
    pub fn equals_hex(&self, candidate: &str) -> bool {
        // Constant-time is unnecessary here: this exists for tests, not for authentication, and the
        // shell never compares tokens on a hot path.
        self.hex.trim() == candidate.trim()
    }
}

impl std::fmt::Debug for EngineToken {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("EngineToken(<redacted>)")
    }
}

#[cfg(test)]
mod tests {
    use super::EngineToken;

    const HEX: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn a_valid_token_parses_and_renders_the_bearer_header() {
        let token = EngineToken::parse(HEX).expect("token");
        assert_eq!(&*token.authorization_value(), &format!("Bearer {HEX}"));
        assert!(token.equals_hex(HEX));
    }

    #[test]
    fn trailing_whitespace_is_tolerated() {
        let token = EngineToken::parse(&format!("{HEX}\n")).expect("token");
        assert!(token.equals_hex(HEX));
    }

    #[test]
    fn uppercase_or_short_tokens_are_refused() {
        assert!(EngineToken::parse(&HEX.to_uppercase()).is_err());
        assert!(EngineToken::parse("abcd").is_err());
        assert!(EngineToken::parse("").is_err());
    }

    #[test]
    fn debug_is_redacted() {
        let token = EngineToken::parse(HEX).expect("token");
        assert_eq!(format!("{token:?}"), "EngineToken(<redacted>)");
    }
}
