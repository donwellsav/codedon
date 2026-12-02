//! File content identity: streaming SHA-256 (the wire's `FileDigest`).
//!
//! The contract's `FileDigest` **is** 64 lowercase hex characters of SHA-256
//! ([`codedon_model::FileDigest`]), so the algorithm is not an internal optimisation: a client
//! sends the digest back as `base_digest`, and changing the algorithm would silently reinterpret
//! stored identities (research §6, E33). The measured cost at the 1 MiB write cap is ~0.44 ms.
//!
//! Two entry points:
//!
//! - [`digest_bytes`] for content already in memory (writes, small files);
//! - [`digest_file`] for a stream, in 128 KiB chunks, without allocating the file.
//!
//! A **truncated** read reports no digest (`meta.digest = None`): a prefix hash is not a file
//! identity and would let a client overwrite with a stale base.

use std::fs::File;
use std::io::{self, BufReader, Read};
use std::path::Path;

use codedon_model::FileDigest;
use sha2::{Digest, Sha256};

/// The streaming chunk size (research §6.1: measured 128 KiB chunks).
pub const DIGEST_CHUNK_BYTES: usize = 128 * 1024;

/// SHA-256 of an in-memory byte slice.
#[must_use]
pub fn digest_bytes(bytes: &[u8]) -> FileDigest {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    parse_digest(hex::encode(hasher.finalize()))
}

/// SHA-256 of a file, streamed in [`DIGEST_CHUNK_BYTES`] chunks.
///
/// Returns the digest and the number of bytes hashed. The file is opened read-only; the hash never
/// allocates the file's size.
pub fn digest_file(path: &Path) -> io::Result<(FileDigest, u64)> {
    let file = File::open(path)?;
    digest_reader(BufReader::with_capacity(DIGEST_CHUNK_BYTES, file))
}

/// SHA-256 of everything a reader yields, streamed.
pub fn digest_reader<R: Read>(mut reader: R) -> io::Result<(FileDigest, u64)> {
    let mut hasher = Sha256::new();
    let mut chunk = vec![0_u8; DIGEST_CHUNK_BYTES];
    let mut total = 0_u64;
    loop {
        let read = reader.read(&mut chunk)?;
        if read == 0 {
            break;
        }
        hasher.update(&chunk[..read]);
        total = total.saturating_add(u64::try_from(read).unwrap_or(u64::MAX));
    }
    Ok((parse_digest(hex::encode(hasher.finalize())), total))
}

/// The classifier's constant-time-free comparison form: a digest equality check.
#[must_use]
pub fn digests_equal(left: Option<&FileDigest>, right: Option<&FileDigest>) -> bool {
    left == right
}

/// Wrap a 64-character lowercase hex string in the model type.
///
/// The input comes from our own hasher, so a parse failure would be a programming error; the
/// `expect` documents that rather than hiding it.
fn parse_digest(hex: String) -> FileDigest {
    FileDigest::parse(&hex).expect("SHA-256 hex is always a valid FileDigest")
}

#[cfg(test)]
mod tests {
    use super::{DIGEST_CHUNK_BYTES, digest_bytes, digest_file, digest_reader};
    use std::io::Cursor;

    /// The SHA-256 of the empty input, from the contract fixtures.
    const EMPTY_DIGEST: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    /// The SHA-256 of `hello`, a fixed known value.
    const HELLO_DIGEST: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

    #[test]
    fn known_vectors_match_the_wire_algorithm() {
        assert_eq!(digest_bytes(b"").as_str(), EMPTY_DIGEST);
        assert_eq!(digest_bytes(b"hello").as_str(), HELLO_DIGEST);
    }

    #[test]
    fn streaming_matches_one_shot_across_chunk_boundaries() {
        for size in [
            0,
            1,
            DIGEST_CHUNK_BYTES - 1,
            DIGEST_CHUNK_BYTES,
            DIGEST_CHUNK_BYTES + 1,
            1_000_000,
        ] {
            let bytes: Vec<u8> = (0..size).map(|index| (index % 251) as u8).collect();
            let one_shot = digest_bytes(&bytes);
            let (streamed, hashed) = digest_reader(Cursor::new(&bytes)).expect("hash");
            assert_eq!(streamed, one_shot, "size {size}");
            assert_eq!(hashed, size as u64);
        }
    }

    #[test]
    fn a_file_is_hashed_without_being_loaded() {
        let directory = tempfile::TempDir::new().expect("temp dir");
        let path = directory.path().join("data.bin");
        let bytes: Vec<u8> = (0..300_000_u32).map(|index| (index % 253) as u8).collect();
        std::fs::write(&path, &bytes).expect("write fixture");
        let (digest, size) = digest_file(&path).expect("hash file");
        assert_eq!(digest, digest_bytes(&bytes));
        assert_eq!(size, bytes.len() as u64);
    }

    #[test]
    fn digest_inequality_is_detected() {
        assert!(!super::digests_equal(
            Some(&digest_bytes(b"a")),
            Some(&digest_bytes(b"b"))
        ));
        assert!(super::digests_equal(None, None));
        assert!(!super::digests_equal(Some(&digest_bytes(b"a")), None));
    }
}
