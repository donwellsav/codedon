//! The engine bearer token.
//!
//! The token is the whole authentication story for the loopback API (§2.3, research §6.3): 32 bytes
//! from the OS CSPRNG, hex-encoded to 64 characters, written to `<data-dir>/engine.token` with mode
//! `0600` on Unix, and required as `Authorization: Bearer <token>` on every route except
//! `GET /v1/health`.
//!
//! Deliberate properties:
//!
//! - **A new token on every engine start.** The old one dies with the process, so a token captured
//!   from an old log or a support bundle is worthless.
//! - **Hex, not base64.** The step-3 brief specifies 32 random bytes hex; hex has no padding and no
//!   character class that a shell, a JSON file or a log line can mangle.
//! - **Constant-time comparison** (`subtle`) over the decoded bytes, so a local process cannot learn
//!   the token one prefix byte at a time from timing. A length/format mismatch is a fast reject:
//!   the length (64 hex characters) is not a secret.
//! - **Never logged, never serialised, wiped on drop.** [`SecretToken`] has a redacted `Debug` and
//!   implements `Zeroize` on drop; it deliberately does not implement `Serialize`.
//! - **Windows has no `0600`.** `%LOCALAPPDATA%\codedon` is per-user ACL'd by inheritance (user +
//!   SYSTEM + Administrators), which is the same trust boundary `0600` gives on Unix. The engine
//!   creates the file with the default DACL and records that in `doctor` (research §6.3).

use std::fs::OpenOptions;
use std::io::{self, Write};

use codedon_model::AbsolutePath;
use subtle::ConstantTimeEq;
use zeroize::Zeroize;

use crate::TOKEN_FILE_NAME;

/// Number of random bytes in a token.
pub const TOKEN_BYTES: usize = 32;
/// The hex length of a token (2 characters per byte).
pub const TOKEN_HEX_LEN: usize = TOKEN_BYTES * 2;

/// A 32-byte engine token. Debug-redacted, zeroized on drop, never `Serialize`.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretToken {
    bytes: [u8; TOKEN_BYTES],
}

impl SecretToken {
    /// Generate a fresh token from the OS CSPRNG.
    pub fn generate() -> Result<Self, TokenError> {
        let mut bytes = [0_u8; TOKEN_BYTES];
        getrandom::fill(&mut bytes).map_err(|error| TokenError::Entropy {
            message: error.to_string(),
        })?;
        Ok(Self { bytes })
    }

    /// Parse the 64-character lowercase-hex form. Uppercase and wrong lengths are refused: there is
    /// exactly one spelling of a token.
    pub fn from_hex(text: &str) -> Result<Self, TokenError> {
        let text = text.trim();
        if text.len() != TOKEN_HEX_LEN {
            return Err(TokenError::Format {
                message: format!(
                    "expected {TOKEN_HEX_LEN} hex characters, found {}",
                    text.len()
                ),
            });
        }
        let mut bytes = [0_u8; TOKEN_BYTES];
        let raw = text.as_bytes();
        for (index, pair) in raw.as_chunks::<2>().0.iter().enumerate() {
            let high = hex_value(pair[0]).ok_or_else(|| TokenError::Format {
                message: "the token is not lowercase hex".to_string(),
            })?;
            let low = hex_value(pair[1]).ok_or_else(|| TokenError::Format {
                message: "the token is not lowercase hex".to_string(),
            })?;
            bytes[index] = (high << 4) | low;
        }
        Ok(Self { bytes })
    }

    /// The 64-character lowercase-hex form, for writing the token file. Never log this.
    #[must_use]
    pub fn to_hex(&self) -> String {
        let mut text = String::with_capacity(TOKEN_HEX_LEN);
        for byte in self.bytes {
            text.push(hex_digit(byte >> 4));
            text.push(hex_digit(byte & 0x0f));
        }
        text
    }

    /// Constant-time check of a hex candidate against this token.
    ///
    /// A malformed or wrong-length candidate is a fast `false`: its shape is not secret.
    #[must_use]
    pub fn verify_hex(&self, candidate: &str) -> bool {
        let Ok(parsed) = Self::from_hex(candidate) else {
            return false;
        };
        self.bytes.ct_eq(&parsed.bytes).into()
    }

    /// Number of bytes in the secret (never the value).
    #[must_use]
    pub const fn byte_len(&self) -> usize {
        TOKEN_BYTES
    }
}

impl std::fmt::Debug for SecretToken {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("SecretToken(<redacted>)")
    }
}

impl Drop for SecretToken {
    fn drop(&mut self) {
        self.bytes.zeroize();
    }
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

fn hex_digit(value: u8) -> char {
    match value {
        0..=9 => char::from(b'0' + value),
        _ => char::from(b'a' + (value - 10)),
    }
}

/// The token file path inside a data directory.
pub fn token_path(data_dir: &AbsolutePath) -> Result<AbsolutePath, TokenError> {
    data_dir
        .join_component(TOKEN_FILE_NAME)
        .map_err(|error| TokenError::Path {
            data_dir: data_dir.as_str().to_string(),
            message: error.to_string(),
        })
}

/// Write a token file with owner-only permissions.
///
/// On Unix the file is created `0600` (the mode is set at creation time, so there is no
/// write-then-chmod window) and an existing file is tightened to `0600` as well. On Windows the file
/// inherits the per-user ACL of the data directory; there is no POSIX mode to set.
pub fn write_token(path: &AbsolutePath, token: &SecretToken) -> Result<(), TokenError> {
    let display = path.to_string();
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&display).map_err(|source| TokenError::Io {
        path: display.clone(),
        source,
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Tighten a file that already existed with a looser mode (an older build, a copied data dir).
        file.set_permissions(std::fs::Permissions::from_mode(0o600))
            .map_err(|source| TokenError::Io {
                path: display.clone(),
                source,
            })?;
    }
    let hex = token.to_hex();
    file.write_all(hex.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|source| TokenError::Io {
            path: display,
            source,
        })
}

/// Read a token file.
pub fn read_token(path: &AbsolutePath) -> Result<SecretToken, TokenError> {
    let display = path.to_string();
    let text = std::fs::read_to_string(&display).map_err(|source| TokenError::Io {
        path: display.clone(),
        source,
    })?;
    SecretToken::from_hex(&text).map_err(|error| match error {
        TokenError::Format { message } => TokenError::Format {
            message: format!("{display}: {message}"),
        },
        other => other,
    })
}

/// Remove the token file on clean shutdown. A missing file is not an error.
pub fn remove_token(path: &AbsolutePath) -> Result<(), TokenError> {
    let display = path.to_string();
    match std::fs::remove_file(&display) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(TokenError::Io {
            path: display,
            source,
        }),
    }
}

/// The observed permissions of a token file (reported by `doctor`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenPermissions {
    /// Unix mode bits (the low 9 bits).
    UnixMode(u32),
    /// Windows: the file inherits the per-user data-directory ACL; no POSIX mode exists.
    InheritedAcl,
}

impl TokenPermissions {
    /// True when the token file is owner-only (Unix) or ACL-inherited (Windows).
    #[must_use]
    pub fn is_owner_only(&self) -> bool {
        match self {
            Self::UnixMode(mode) => mode & 0o077 == 0,
            Self::InheritedAcl => true,
        }
    }
}

impl std::fmt::Display for TokenPermissions {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnixMode(mode) => write!(formatter, "0600-style mode {mode:04o}"),
            Self::InheritedAcl => formatter.write_str("per-user ACL (no POSIX mode)"),
        }
    }
}

/// Read the token file's permissions for `doctor` (never the token itself).
pub fn permissions(path: &AbsolutePath) -> Result<TokenPermissions, TokenError> {
    let display = path.to_string();
    let metadata = std::fs::metadata(&display).map_err(|source| TokenError::Io {
        path: display,
        source,
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        Ok(TokenPermissions::UnixMode(
            metadata.permissions().mode() & 0o777,
        ))
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        Ok(TokenPermissions::InheritedAcl)
    }
}

/// Why a token could not be generated, stored or read.
#[derive(Debug, thiserror::Error)]
pub enum TokenError {
    /// The OS CSPRNG refused to produce bytes.
    #[error("cannot read random bytes for the engine token: {message}")]
    Entropy {
        /// The random-source error.
        message: String,
    },
    /// The text is not the canonical 64-character lowercase-hex form.
    #[error("engine token is malformed: {message}")]
    Format {
        /// What is wrong with it.
        message: String,
    },
    /// The token file could not be read or written.
    #[error("cannot access the engine token file {path}: {source}")]
    Io {
        /// The token file path.
        path: String,
        /// The OS error.
        source: io::Error,
    },
    /// The path could not be built from the data directory.
    #[error("cannot build the engine token path under {data_dir:?}: {message}")]
    Path {
        /// The data directory.
        data_dir: String,
        /// The path-algebra message.
        message: String,
    },
}

#[cfg(test)]
mod tests {
    use super::{SecretToken, TOKEN_HEX_LEN, TokenPermissions, read_token, write_token};
    use codedon_model::AbsolutePath;

    fn temp_dir() -> (tempfile::TempDir, AbsolutePath) {
        let temp = tempfile::TempDir::new().expect("temp dir");
        let path = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("absolute path");
        (temp, path)
    }

    #[test]
    fn a_generated_token_is_32_bytes_of_hex() {
        let token = SecretToken::generate().expect("token");
        let hex = token.to_hex();
        assert_eq!(hex.len(), TOKEN_HEX_LEN);
        assert!(hex.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_eq!(hex, hex.to_lowercase());
        assert_eq!(SecretToken::from_hex(&hex).expect("round-trip"), token);
        assert_eq!(token.byte_len(), 32);
    }

    #[test]
    fn two_tokens_differ_and_debug_is_redacted() {
        let first = SecretToken::generate().expect("token");
        let second = SecretToken::generate().expect("token");
        assert_ne!(first.to_hex(), second.to_hex());
        let rendered = format!("{first:?}");
        assert!(!rendered.contains(&first.to_hex()));
        assert!(rendered.contains("redacted"));
    }

    #[test]
    fn verification_is_constant_time_and_rejects_malformed_candidates() {
        let token = SecretToken::generate().expect("token");
        let hex = token.to_hex();
        assert!(token.verify_hex(&hex));
        assert!(token.verify_hex(&format!("  {hex}\n")));

        let mut wrong = hex.clone();
        wrong.replace_range(..1, if &hex[..1] == "0" { "1" } else { "0" });
        assert!(!token.verify_hex(&wrong));

        assert!(!token.verify_hex(""), "empty");
        assert!(!token.verify_hex(&hex[..TOKEN_HEX_LEN - 1]), "too short");
        assert!(
            !token.verify_hex(&hex.to_uppercase()),
            "uppercase is not canonical"
        );
        assert!(!token.verify_hex(&"g".repeat(TOKEN_HEX_LEN)), "not hex");
    }

    #[test]
    fn the_token_file_is_owner_only_and_round_trips() {
        let (temp, data_dir) = temp_dir();
        let path = super::token_path(&data_dir).expect("token path");
        let token = SecretToken::generate().expect("token");
        write_token(&path, &token).expect("write");
        assert!(temp.path().join("engine.token").exists());
        assert_eq!(read_token(&path).expect("read").to_hex(), token.to_hex());

        let permissions = super::permissions(&path).expect("permissions");
        assert!(permissions.is_owner_only(), "{permissions}");
        #[cfg(unix)]
        assert_eq!(permissions, TokenPermissions::UnixMode(0o600));
        #[cfg(not(unix))]
        assert_eq!(permissions, TokenPermissions::InheritedAcl);

        // A rewrite is idempotent, and removing twice is fine.
        write_token(&path, &token).expect("rewrite");
        super::remove_token(&path).expect("remove");
        super::remove_token(&path).expect("remove twice");
        assert!(!temp.path().join("engine.token").exists());
    }

    #[test]
    fn a_malformed_token_file_is_an_error() {
        let (temp, data_dir) = temp_dir();
        let path = super::token_path(&data_dir).expect("token path");
        std::fs::write(temp.path().join("engine.token"), "not-a-token\n").expect("write");
        assert!(matches!(
            read_token(&path),
            Err(super::TokenError::Format { .. })
        ));
    }
}
