//! The attribution artifact: a deterministic, stored ZIP licence bundle.
//!
//! Format inherited from the old engine's bundle (`engine/src/licence.rs`), because tools may
//! already read it: `README.md` (the selected-scrap table), `MANIFEST.json` (per-file hashes and the
//! catalog digest), `THIRD_PARTY_LICENSES.md` (one section per scrap) and `LICENSES/` (the library's
//! licence texts). The bytes are deterministic: sorted entries, stored (no compression), fixed DOS
//! timestamp, no extra fields. `crc32fast` is already the workspace pin.
//!
//! `NOASSERTION` records are refused here exactly as they are refused by copy; a notice cannot be
//! invented.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Serialize;

use crate::catalog::Catalog;
use crate::error::LibraryError;
use crate::model;
use crate::records;
use crate::root::LibraryRoot;

/// The finished bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct LicenceBundleOutcome {
    /// The target path written.
    pub target: String,
    /// SHA-256 of the ZIP bytes.
    pub digest: String,
    /// ZIP size.
    pub bytes: u64,
    /// Scrap ids included, sorted.
    pub ids: Vec<String>,
    /// Files included in the bundle.
    pub files: usize,
}

/// One scrap's manifest row.
#[derive(Debug, Clone, Serialize)]
struct ManifestScrap {
    id: String,
    title: String,
    kind: String,
    repo: String,
    commit: String,
    license: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    license_note: Option<String>,
    evidence: Vec<ManifestEvidence>,
    payload: Vec<ManifestPayloadFile>,
}

#[derive(Debug, Clone, Serialize)]
struct ManifestEvidence {
    path: String,
    sha256: String,
    spdx: String,
}

#[derive(Debug, Clone, Serialize)]
struct ManifestPayloadFile {
    path: String,
    sha256: String,
    bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
struct Manifest {
    format: String,
    catalog_digest: String,
    generated_at: String,
    scrap_count: usize,
    scraps: Vec<ManifestScrap>,
    licence_texts: Vec<String>,
}

/// Build the bundle for `ids` and write it to `target` (a file path).
pub fn licence_bundle(
    root: &LibraryRoot,
    catalog: &Catalog,
    ids: &[String],
    target: &Path,
) -> Result<LicenceBundleOutcome, LibraryError> {
    if ids.is_empty() {
        return Err(LibraryError::InvalidPath(
            "at least one scrap id is required".to_string(),
        ));
    }
    let mut unique: Vec<String> = Vec::new();
    for id in ids {
        if !crate::catalog::valid_scrap_id(id) {
            return Err(LibraryError::InvalidScrapId(id.clone()));
        }
        if unique.contains(id) {
            continue;
        }
        unique.push(id.clone());
    }
    let mut entries: Vec<&model::Entry> = Vec::new();
    for id in &unique {
        let entry = catalog
            .entry(id)
            .ok_or_else(|| LibraryError::UnknownScrap(id.clone()))?;
        let decision = records::licence_decision(entry);
        if !decision.permitted {
            return Err(LibraryError::LicenceNotPermitted(
                decision
                    .reason
                    .clone()
                    .unwrap_or_else(|| format!("licence of {id} is not permitted")),
            ));
        }
        entries.push(entry);
    }
    entries.sort_by(|left, right| left.id.cmp(&right.id));

    let licence_texts = read_licence_texts(root);
    let mut manifest_scraps = Vec::with_capacity(entries.len());
    for entry in &entries {
        let mut evidence = Vec::new();
        if let Some(record) = &entry.license_evidence {
            for file in &record.files {
                evidence.push(ManifestEvidence {
                    path: file.path.clone(),
                    sha256: file.sha256.clone(),
                    spdx: file.spdx.clone(),
                });
            }
        }
        evidence.sort_by(|left, right| left.path.cmp(&right.path));
        let mut payload: Vec<ManifestPayloadFile> = entry
            .files
            .iter()
            .map(|file| ManifestPayloadFile {
                path: file.path.replace('\\', "/"),
                sha256: file.sha256.clone(),
                bytes: file.bytes,
            })
            .collect();
        payload.sort_by(|left, right| left.path.cmp(&right.path));
        manifest_scraps.push(ManifestScrap {
            id: entry.id.clone(),
            title: entry.title.clone(),
            kind: entry.kind.clone(),
            repo: entry.source.repo.clone(),
            commit: entry.source.commit.clone(),
            license: entry.license.clone().unwrap_or_default(),
            license_note: entry.license_note.clone(),
            evidence,
            payload,
        });
    }
    let manifest = Manifest {
        format: "codedon-licence-bundle/1".to_string(),
        catalog_digest: root.digest().to_string(),
        generated_at: catalog.raw().generated_at.clone(),
        scrap_count: manifest_scraps.len(),
        scraps: manifest_scraps,
        licence_texts: licence_texts.keys().cloned().collect(),
    };
    let manifest_json = serde_json::to_string_pretty(&manifest)
        .map_err(|error| LibraryError::ReportFailed(error.to_string()))?;

    let mut zip_entries: Vec<(String, Vec<u8>)> = Vec::new();
    zip_entries.push(("README.md".to_string(), readme(&entries).into_bytes()));
    zip_entries.push(("MANIFEST.json".to_string(), manifest_json.into_bytes()));
    zip_entries.push((
        "THIRD_PARTY_LICENSES.md".to_string(),
        third_party(&manifest).into_bytes(),
    ));
    for (name, bytes) in &licence_texts {
        zip_entries.push((format!("LICENSES/{name}"), bytes.clone()));
    }
    zip_entries.sort_by(|left, right| left.0.cmp(&right.0));
    let files = zip_entries.len();
    let zip = zip_stored(&zip_entries)?;

    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|error| {
            LibraryError::WriteFailed(format!("cannot create {}: {error}", parent.display()))
        })?;
    }
    std::fs::write(target, &zip).map_err(|error| {
        LibraryError::WriteFailed(format!("cannot write {}: {error}", target.display()))
    })?;
    Ok(LicenceBundleOutcome {
        target: target.display().to_string(),
        digest: crate::root::sha256_hex(&zip),
        bytes: zip.len() as u64,
        ids: entries.iter().map(|entry| entry.id.clone()).collect(),
        files,
    })
}

fn readme(entries: &[&model::Entry]) -> String {
    let mut out = String::new();
    out.push_str("# codedon licence bundle\n\n");
    out.push_str(
        "This bundle carries the attribution for the selected scrap-library entries: the manifest \
         with recorded per-file hashes, one third-party licence section per entry, and the licence \
         texts the library ships. It was generated from the library's recorded licence evidence; no \
         licence was inferred.\n\n",
    );
    out.push_str("| Scrap | Kind | Licence | Source |\n| --- | --- | --- | --- |\n");
    for entry in entries {
        out.push_str(&format!(
            "| `{}` | {} | {} | `{}@{}` |\n",
            entry.id,
            entry.kind,
            entry.license.clone().unwrap_or_default(),
            entry.source.repo,
            entry.source.commit
        ));
    }
    out.push('\n');
    out.push_str(
        "A copy of an entry's payload must keep this bundle's section for that entry with it; the \
         source repositories are the copyright holders.\n",
    );
    out
}

fn third_party(manifest: &Manifest) -> String {
    let mut out = String::new();
    out.push_str("# Third-party licences\n\n");
    for scrap in &manifest.scraps {
        out.push_str(&format!("## `{}` — {}\n\n", scrap.id, scrap.title));
        out.push_str(&format!(
            "- source: `{}@{}`\n- recorded licence: {}\n",
            scrap.repo, scrap.commit, scrap.license
        ));
        if let Some(note) = &scrap.license_note {
            out.push_str(&format!("- note: {note}\n"));
        }
        if scrap.evidence.is_empty() {
            out.push_str("- licence evidence: recorded by override only\n");
        } else {
            out.push_str("- licence evidence:\n");
            for evidence in &scrap.evidence {
                out.push_str(&format!(
                    "  - `{}` ({}; sha256 {})\n",
                    evidence.path, evidence.spdx, evidence.sha256
                ));
            }
        }
        out.push_str(&format!(
            "- payload files: {} (hashes in MANIFEST.json)\n\n",
            scrap.payload.len()
        ));
    }
    out.push_str("The licence texts shipped with the library are reproduced under `LICENSES/`.\n");
    out
}

fn read_licence_texts(root: &LibraryRoot) -> BTreeMap<String, Vec<u8>> {
    let mut texts = BTreeMap::new();
    for name in root.licence_files() {
        let path = root.path().join("LICENSES").join(&name);
        if let Ok(bytes) = std::fs::read(&path) {
            // A licence text is small; refuse an absurd file rather than embedding it.
            if bytes.len() <= 512 * 1024 {
                texts.insert(name, bytes);
            }
        }
    }
    texts
}

/// Write a deterministic stored ZIP.
fn zip_stored(entries: &[(String, Vec<u8>)]) -> Result<Vec<u8>, LibraryError> {
    struct CentralRecord {
        name: String,
        crc: u32,
        size: u32,
        offset: u32,
    }
    let mut out: Vec<u8> = Vec::new();
    let mut central: Vec<CentralRecord> = Vec::with_capacity(entries.len());
    for (name, bytes) in entries {
        let size = u32::try_from(bytes.len())
            .map_err(|_| LibraryError::ReportFailed("a bundle entry exceeds 4 GiB".to_string()))?;
        if name.len() > u16::MAX as usize {
            return Err(LibraryError::ReportFailed(
                "a bundle entry name is too long".to_string(),
            ));
        }
        let offset = u32::try_from(out.len())
            .map_err(|_| LibraryError::ReportFailed("the bundle exceeds 4 GiB".to_string()))?;
        let crc = crc32fast::hash(bytes);
        // Local file header.
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 names
        out.extend_from_slice(&0u16.to_le_bytes()); // stored
        out.extend_from_slice(&0u16.to_le_bytes()); // time 00:00
        out.extend_from_slice(&0x0021u16.to_le_bytes()); // date 1980-01-01
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(bytes);
        central.push(CentralRecord {
            name: name.clone(),
            crc,
            size,
            offset,
        });
    }
    let central_offset = out.len();
    for record in &central {
        out.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version made by
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0x0800u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0x0021u16.to_le_bytes());
        out.extend_from_slice(&record.crc.to_le_bytes());
        out.extend_from_slice(&record.size.to_le_bytes());
        out.extend_from_slice(&record.size.to_le_bytes());
        out.extend_from_slice(&(record.name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra
        out.extend_from_slice(&0u16.to_le_bytes()); // comment
        out.extend_from_slice(&0u16.to_le_bytes()); // disk
        out.extend_from_slice(&0u16.to_le_bytes()); // internal attributes
        out.extend_from_slice(&0u32.to_le_bytes()); // external attributes
        out.extend_from_slice(&record.offset.to_le_bytes());
        out.extend_from_slice(record.name.as_bytes());
    }
    let central_size = out.len() - central_offset;
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // disk
    out.extend_from_slice(&0u16.to_le_bytes()); // central disk
    out.extend_from_slice(&(central.len() as u16).to_le_bytes());
    out.extend_from_slice(&(central.len() as u16).to_le_bytes());
    out.extend_from_slice(
        &u32::try_from(central_size)
            .map_err(|_| LibraryError::ReportFailed("central directory exceeds 4 GiB".to_string()))?
            .to_le_bytes(),
    );
    out.extend_from_slice(
        &u32::try_from(central_offset)
            .map_err(|_| LibraryError::ReportFailed("central offset exceeds 4 GiB".to_string()))?
            .to_le_bytes(),
    );
    out.extend_from_slice(&0u16.to_le_bytes()); // comment
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::zip_stored;

    #[test]
    fn the_zip_is_byte_identical_for_the_same_input() {
        let entries = vec![
            ("README.md".to_string(), b"hello".to_vec()),
            ("LICENSES/MIT.txt".to_string(), b"MIT text".to_vec()),
        ];
        let first = zip_stored(&entries).expect("zip");
        let second = zip_stored(&entries).expect("zip");
        assert_eq!(first, second);
        // Signatures: local header, central header, end of central directory.
        assert_eq!(&first[0..4], &0x0403_4b50u32.to_le_bytes());
        assert!(first.len() > 22);
        assert_eq!(
            &first[first.len() - 22..first.len() - 18],
            &0x0605_4b50u32.to_le_bytes()
        );
    }

    #[test]
    fn entry_order_changes_the_bytes_and_is_the_caller_s_contract() {
        let a = zip_stored(&[
            ("a".to_string(), b"1".to_vec()),
            ("b".to_string(), b"2".to_vec()),
        ])
        .expect("zip");
        let b = zip_stored(&[
            ("b".to_string(), b"2".to_vec()),
            ("a".to_string(), b"1".to_vec()),
        ])
        .expect("zip");
        assert_ne!(
            a, b,
            "the caller sorts entries; order is part of determinism"
        );
    }
}
