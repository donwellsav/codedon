//! The hermetic "fake HTTP" install gate (`docs/gaps-adapter-install.md` §6).
//!
//! A real `reqwest` client downloads from a **local** HTTP/1.1 fixture server; the zip bytes are
//! built in-process. This is the layer the unit tests deliberately fake (they inject a downloader),
//! so this test proves the transport half too: bounded download → SHA-256 check **before** extraction
//! → traversal-guarded extraction → atomic install → the record the engine reads.

use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::sync::Arc;

use codedon_shell::dap_adapters::install::{
    Downloader, HttpDownloader, InstallError, Installer, PipRunner, PythonLocator, read_installed,
};
use codedon_shell::dap_adapters::manifest::ArtifactSpec;

/// One-shot HTTP fixture server: serves `body` to every request, then exits.
struct FixtureServer {
    url: String,
    _handle: std::thread::JoinHandle<()>,
}

impl FixtureServer {
    fn serve(body: Vec<u8>) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let address = listener.local_addr().expect("addr");
        let handle = std::thread::spawn(move || {
            for stream in listener.incoming().take(4) {
                let Ok(mut stream) = stream else {
                    continue;
                };
                let mut request = Vec::new();
                let mut buffer = [0u8; 1024];
                loop {
                    let read = stream.read(&mut buffer).unwrap_or(0);
                    if read == 0 {
                        break;
                    }
                    request.extend_from_slice(&buffer[..read]);
                    if request.windows(4).any(|window| window == b"\r\n\r\n") {
                        break;
                    }
                }
                let header = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/octet-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&body);
                let _ = stream.flush();
            }
        });
        Self {
            url: format!("http://{address}/fixture.zip"),
            _handle: handle,
        }
    }
}

fn zip_fixture(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buffer = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut buffer);
        let options = zip::write::SimpleFileOptions::default();
        for (name, body) in entries {
            writer.start_file(*name, options).expect("start");
            writer.write_all(body).expect("write");
        }
        writer.finish().expect("finish");
    }
    buffer.into_inner()
}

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

fn artifact(url: &str, bytes: &[u8], program: &str) -> ArtifactSpec {
    ArtifactSpec {
        file: "fixture.zip".to_string(),
        url: url.to_string(),
        sha256: sha256(bytes),
        bytes: u64::try_from(bytes.len()).expect("len"),
        archive: "zip".to_string(),
        members: Vec::new(),
        program: program.to_string(),
    }
}

/// An installer whose pip/python seams are inert (the archive path never uses them).
fn real_installer(root: &std::path::Path) -> Installer {
    struct NoPip;
    impl PipRunner for NoPip {
        fn install<'a>(
            &'a self,
            _python: &'a std::path::Path,
            _requirements: &'a std::path::Path,
            _target: &'a std::path::Path,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<String, InstallError>> + Send + 'a>,
        > {
            Box::pin(async { Err(InstallError::Pip("unused".to_string())) })
        }
    }
    struct NoPython;
    impl PythonLocator for NoPython {
        fn locate(
            &self,
            floor: &str,
        ) -> Result<codedon_shell::dap_adapters::install::PythonCandidate, InstallError> {
            Err(InstallError::PythonUnavailable {
                floor: floor.to_string(),
                reason: "unused".to_string(),
            })
        }
    }
    let downloader: Arc<dyn Downloader> = Arc::new(HttpDownloader::new().expect("client"));
    Installer::with_parts(
        root.to_path_buf(),
        downloader,
        Arc::new(NoPip),
        Arc::new(NoPython),
    )
}

/// The process-level rustls provider the shell installs at boot (idempotent).
fn ensure_crypto_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

#[tokio::test]
async fn a_real_http_download_verifies_extracts_and_installs_atomically() {
    ensure_crypto_provider();
    let bytes = zip_fixture(&[
        ("extension/adapter/codelldb.exe", b"binary"),
        ("extension/lldb/lib/liblldb.dll", b"lldb"),
    ]);
    let server = FixtureServer::serve(bytes.clone());
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path().join("dap/adapters");
    let installer = real_installer(&root);
    let manifest = codedon_shell::dap_adapters::manifest::Manifest::load().expect("manifest");
    let spec = manifest.adapter("codelldb").expect("codelldb").clone();
    let artifact = artifact(&server.url, &bytes, "extension/adapter/codelldb.exe");

    let outcome = installer
        .install_archive(&spec, &artifact, &|_, _| {})
        .await
        .expect("install");
    assert!(outcome.installed.program.is_file());
    assert_eq!(outcome.installed.digest, artifact.sha256);
    let installed = read_installed(&root, "codelldb").expect("record readable");
    assert_eq!(installed.version, "1.12.3");
    assert_eq!(installed.digest, artifact.sha256);
}

#[tokio::test]
async fn a_real_http_download_with_a_wrong_digest_is_refused_before_extraction() {
    ensure_crypto_provider();
    let bytes = zip_fixture(&[("dlv.exe", b"binary")]);
    let server = FixtureServer::serve(bytes.clone());
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path().join("dap/adapters");
    let installer = real_installer(&root);
    let manifest = codedon_shell::dap_adapters::manifest::Manifest::load().expect("manifest");
    let spec = manifest.adapter("go").expect("go").clone();
    let mut artifact = artifact(&server.url, &bytes, "dlv.exe");
    artifact.sha256 = "0".repeat(64);
    let error = installer
        .install_archive(&spec, &artifact, &|_, _| {})
        .await
        .expect_err("digest mismatch");
    assert!(matches!(error, InstallError::DigestMismatch { .. }));
    assert_eq!(error.code(), "dap_adapter_digest_mismatch");
    assert!(!root.join("go").exists());
}

#[tokio::test]
async fn a_real_http_download_of_a_traversal_zip_installs_nothing() {
    ensure_crypto_provider();
    let bytes = zip_fixture(&[
        ("extension/adapter/codelldb.exe", b"binary"),
        ("../escaped.txt", b"escape"),
    ]);
    let server = FixtureServer::serve(bytes.clone());
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path().join("dap/adapters");
    let installer = real_installer(&root);
    let manifest = codedon_shell::dap_adapters::manifest::Manifest::load().expect("manifest");
    let spec = manifest.adapter("codelldb").expect("codelldb").clone();
    let artifact = artifact(&server.url, &bytes, "extension/adapter/codelldb.exe");
    let error = installer
        .install_archive(&spec, &artifact, &|_, _| {})
        .await
        .expect_err("traversal");
    assert!(matches!(error, InstallError::Traversal { .. }));
    assert!(!root.join("codelldb").join("1.12.3").exists());
    assert!(!temp.path().join("escaped.txt").exists());
}
