//! The engine's receipt key store: a local, explicit TOFU trust store.
//!
//! # The D6 fix
//!
//! The shipped route read a `secret_key_path` from the request body, which made signing an
//! arbitrary-file-read surface (research §3.3 D6). B2's key store owns the key material: the API
//! takes a `key_id`, never a path, and the secret never leaves the engine's data directory.
//!
//! # Storage
//!
//! Under `<data-dir>/receipts/keys/`: `<key_id>.key` (minisign secret box, `0600` on Unix, the
//! Windows ACL the data directory already has — the same rule as the engine token) and `keys.json`
//! (public metadata only: key id, public key, label, trusted flag, timestamps). The architecture's
//! S3 target is the OS keychain (`keyring-core`); the crate is not in this build's locked graph, so
//! the file store is the shipped implementation and is **reported as such** in `doctor`/docs rather
//! than presented as a keychain. The secret is zeroized after use by the minisign layer.
//!
//! Trust is never automatic: a generated key starts `trusted: false` and an import stays untrusted
//! until an explicit trust action.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Why a key operation failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    /// The signing feature is disabled or the crypto layer failed.
    #[error("the signing key is unavailable: {0}")]
    Unavailable(String),
    /// No key with that id.
    #[error("no receipt signing key `{0}`")]
    NotFound(String),
    /// The key is confidential but could not be read (permissions/locked store).
    #[error("the receipt signing key is locked: {0}")]
    Locked(String),
    /// The store file is malformed.
    #[error("the key store is malformed: {0}")]
    Store(String),
}

/// The public metadata of one key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyRecord {
    /// The key id (hex minisign keynum).
    pub key_id: String,
    /// The minisign public key (base64).
    pub public_key: String,
    /// A human label.
    pub label: String,
    /// True after an explicit trust action.
    pub trusted: bool,
    /// When the key was added (RFC 3339).
    pub created_at: String,
    /// When it was last used to sign.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_signed_at: Option<String>,
}

/// The engine's key store.
#[derive(Debug, Clone)]
pub struct KeyStore {
    root: PathBuf,
}

impl KeyStore {
    /// `<data-dir>/receipts/keys`.
    #[must_use]
    pub fn new(receipts_root: &Path) -> Self {
        Self {
            root: receipts_root.join("keys"),
        }
    }

    /// The store directory.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn index_path(&self) -> PathBuf {
        self.root.join("keys.json")
    }

    fn secret_path(&self, key_id: &str) -> PathBuf {
        self.root.join(format!("{key_id}.key"))
    }

    /// Read the metadata list (empty when the store does not exist).
    pub fn list(&self) -> Result<Vec<KeyRecord>, KeyError> {
        let path = self.index_path();
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(KeyError::Store(error.to_string())),
        };
        let mut records: Vec<KeyRecord> =
            serde_json::from_slice(&bytes).map_err(|error| KeyError::Store(error.to_string()))?;
        records.sort_by(|left, right| right.created_at.cmp(&left.created_at));
        Ok(records)
    }

    fn write_index(&self, records: &[KeyRecord]) -> Result<(), KeyError> {
        std::fs::create_dir_all(&self.root).map_err(|error| KeyError::Store(error.to_string()))?;
        let bytes = serde_json::to_vec_pretty(records)
            .map_err(|error| KeyError::Store(error.to_string()))?;
        let temp = self.root.join(".keys.json.tmp");
        std::fs::write(&temp, &bytes).map_err(|error| KeyError::Store(error.to_string()))?;
        std::fs::rename(&temp, self.index_path())
            .map_err(|error| KeyError::Store(error.to_string()))
    }

    /// Generate a new key pair; the secret is written once and never returned by the API.
    pub fn generate(&self, label: &str) -> Result<KeyRecord, KeyError> {
        self.generate_at(label, now_rfc3339())
    }

    fn generate_at(&self, label: &str, now: String) -> Result<KeyRecord, KeyError> {
        std::fs::create_dir_all(&self.root).map_err(|error| KeyError::Store(error.to_string()))?;
        let generated = codedon_receipt::generate_keypair()
            .map_err(|error| KeyError::Unavailable(error.to_string()))?;
        let secret_path = self.secret_path(&generated.key_id);
        write_secret(&secret_path, &generated.secret_key_text)?;
        let record = KeyRecord {
            key_id: generated.key_id.clone(),
            public_key: generated.public_key_b64,
            label: if label.trim().is_empty() {
                "local receipt key".to_string()
            } else {
                label.trim().to_string()
            },
            trusted: false,
            created_at: now,
            last_signed_at: None,
        };
        let mut records = self.list()?;
        records.retain(|existing| existing.key_id != record.key_id);
        records.push(record.clone());
        self.write_index(&records)?;
        Ok(record)
    }

    /// The public metadata for one key.
    pub fn record(&self, key_id: &str) -> Result<KeyRecord, KeyError> {
        self.list()?
            .into_iter()
            .find(|record| record.key_id == key_id)
            .ok_or_else(|| KeyError::NotFound(key_id.to_string()))
    }

    /// The secret key text for signing. Read at use time and never cached.
    pub fn secret(&self, key_id: &str) -> Result<String, KeyError> {
        if !valid_key_id(key_id) {
            return Err(KeyError::NotFound(key_id.to_string()));
        }
        let path = self.secret_path(key_id);
        std::fs::read_to_string(&path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                KeyError::NotFound(key_id.to_string())
            } else {
                KeyError::Locked(error.to_string())
            }
        })
    }

    /// Mark a key trusted (or stop trusting it). Never touches receipts.
    pub fn trust(&self, key_id: &str, trusted: bool) -> Result<KeyRecord, KeyError> {
        let mut records = self.list()?;
        let Some(record) = records.iter_mut().find(|record| record.key_id == key_id) else {
            return Err(KeyError::NotFound(key_id.to_string()));
        };
        record.trusted = trusted;
        let updated = record.clone();
        self.write_index(&records)?;
        Ok(updated)
    }

    /// Record that a key signed a receipt.
    pub fn mark_signed(&self, key_id: &str, at: String) -> Result<(), KeyError> {
        let mut records = self.list()?;
        let Some(record) = records.iter_mut().find(|record| record.key_id == key_id) else {
            return Err(KeyError::NotFound(key_id.to_string()));
        };
        record.last_signed_at = Some(at);
        self.write_index(&records)
    }

    /// Remove a key: its trust and its secret. Receipts it signed stay verifiable only if the caller
    /// still has the public key; this is the only revocation codedon has (research §5.3).
    pub fn remove(&self, key_id: &str) -> Result<(), KeyError> {
        if !valid_key_id(key_id) {
            return Err(KeyError::NotFound(key_id.to_string()));
        }
        let mut records = self.list()?;
        let before = records.len();
        records.retain(|record| record.key_id != key_id);
        if records.len() == before {
            return Err(KeyError::NotFound(key_id.to_string()));
        }
        let _ = std::fs::remove_file(self.secret_path(key_id));
        self.write_index(&records)
    }

    /// Whether a key is trusted (`false` when unknown).
    pub fn trusted(&self, key_id: &str) -> bool {
        self.record(key_id)
            .map(|record| record.trusted)
            .unwrap_or(false)
    }
}

fn valid_key_id(key_id: &str) -> bool {
    !key_id.is_empty() && key_id.len() <= 64 && key_id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn now_rfc3339() -> String {
    codedon_agents::clock::now().format()
}

fn write_secret(path: &Path, text: &str) -> Result<(), KeyError> {
    std::fs::write(path, text).map_err(|error| KeyError::Store(error.to_string()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .map_err(|error| KeyError::Store(error.to_string()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::KeyStore;

    fn store() -> (tempfile::TempDir, KeyStore) {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = KeyStore::new(dir.path());
        (dir, store)
    }

    #[test]
    fn a_generated_key_is_untrusted_until_an_explicit_action() {
        let (_dir, store) = store();
        let record = store.generate("test key").expect("generate");
        assert!(!record.trusted);
        assert!(!store.trusted(&record.key_id));
        let trusted = store.trust(&record.key_id, true).expect("trust");
        assert!(trusted.trusted);
        assert!(store.trusted(&record.key_id));
    }

    #[test]
    fn the_public_list_never_carries_the_secret() {
        let (_dir, store) = store();
        store.generate("test key").expect("generate");
        let rendered = serde_json::to_string(&store.list().expect("list")).expect("json");
        assert!(!rendered.contains("BEGIN"));
        assert!(!rendered.contains("secret"));
    }

    #[test]
    fn an_unknown_key_is_a_typed_error() {
        let (_dir, store) = store();
        assert!(store.record("deadbeef").is_err());
        assert!(store.secret("deadbeef").is_err());
        assert!(store.secret("../escape").is_err());
    }

    #[test]
    fn a_removed_key_is_gone_but_receipts_are_untouched() {
        let (_dir, store) = store();
        let record = store.generate("test key").expect("generate");
        store.remove(&record.key_id).expect("remove");
        assert!(store.record(&record.key_id).is_err());
    }
}
