//! Opt-in real-network gate for the pinned adapter artifacts (`docs/gaps-adapter-install.md` §6).
//!
//! This test is **ignored by default**: it downloads every artifact the manifest pins for the host
//! (~72 MB on Windows) and every pinned debugpy wheel. It is the proof that the committed digests
//! still describe the bytes the vendors publish; a vendor who re-uploads an artifact must make this
//! fail rather than silently changing what the installer would accept.
//!
//! ```text
//! cargo test --test dap_install_network -- --ignored --nocapture
//! ```
//!
//! The hermetic tests (`tests/dap_install_http.rs`) are the default gate; this one is manual because
//! it needs the network and is deliberately not a per-push requirement.

use codedon_shell::dap_adapters::install::{Downloader, HttpDownloader};
use codedon_shell::dap_adapters::manifest::{Manifest, platform_key};

fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest as _, Sha256};
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

#[tokio::test]
#[ignore = "real network: downloads every pinned artifact for this host (~72 MB) and verifies its SHA-256"]
async fn every_pinned_artifact_for_this_host_matches_its_committed_sha256() {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let manifest = Manifest::load().expect("the committed manifest is valid");
    let platform = platform_key().expect("this host has a manifest platform key");
    let downloader = HttpDownloader::new().expect("http client");
    let mut checked = 0;
    for adapter in &manifest.adapters {
        match adapter.kind.as_str() {
            "archive" => {
                let Some(artifact) = adapter.artifact() else {
                    println!(
                        "SKIP {} {}: no {platform} artifact pinned",
                        adapter.id, adapter.version
                    );
                    continue;
                };
                let downloaded = downloader
                    .download(&artifact.url, artifact.bytes)
                    .await
                    .unwrap_or_else(|error| panic!("{} {}: {error}", adapter.id, artifact.file));
                assert_eq!(
                    u64::try_from(downloaded.bytes.len()).expect("len"),
                    artifact.bytes,
                    "{} {} byte length",
                    adapter.id,
                    artifact.file
                );
                let actual = sha256(&downloaded.bytes);
                assert_eq!(
                    actual, artifact.sha256,
                    "{} {} digest (the pinned value must be re-pinned if the vendor changed it)",
                    adapter.id, artifact.file
                );
                println!(
                    "PASS {} {} {} bytes sha256 {}",
                    adapter.id, artifact.file, artifact.bytes, actual
                );
                checked += 1;
            }
            "pip" => {
                let pip = adapter.pip.as_ref().expect("pip spec");
                let downloaded = downloader
                    .download(&pip.wheel_url, pip.wheel_bytes)
                    .await
                    .unwrap_or_else(|error| panic!("{} {}: {error}", adapter.id, pip.wheel_file));
                assert_eq!(
                    u64::try_from(downloaded.bytes.len()).expect("len"),
                    pip.wheel_bytes,
                    "{} {} byte length",
                    adapter.id,
                    pip.wheel_file
                );
                let actual = sha256(&downloaded.bytes);
                assert_eq!(
                    actual, pip.wheel_sha256,
                    "{} {} digest",
                    adapter.id, pip.wheel_file
                );
                println!(
                    "PASS {} {} {} bytes sha256 {}",
                    adapter.id, pip.wheel_file, pip.wheel_bytes, actual
                );
                checked += 1;
            }
            "detect_only" => {
                println!(
                    "SKIP {}: detection-only ({})",
                    adapter.id,
                    adapter.reason.as_deref().unwrap_or("no reason")
                );
            }
            other => panic!("{}: unknown manifest kind {other}", adapter.id),
        }
    }
    assert!(
        checked >= 4,
        "at least the four installable adapters must be checked"
    );
}
