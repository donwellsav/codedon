//! The **opt-in** real-server job (research §7.4): detects whichever language servers are installed,
//! records their versions, and does a real `initialize` → `shutdown` handshake for each.
//!
//! `#[ignore]`d so it never slows the normal suite; CI runs it in one opt-in job. It **reports**
//! rather than fails when nothing is installed (the step-10 rule: "not installed" is a report, not a
//! fake). When a server *is* installed and the handshake fails, the test fails — that is the real
//! signal.
//!
//! ```text
//! cargo test -p codedon-lsp --test real_servers -- --ignored --nocapture
//! ```

use std::time::Duration;

use codedon_lsp::{Detection, Detector, LspClient, LspConfig, ServerProcess};

#[tokio::test]
#[ignore = "opt-in job: requires a real language server on PATH"]
async fn real_servers_handshake_and_report() {
    let detector = Detector::new(LspConfig::default());
    let mut installed = 0_usize;
    for id in [
        "rust-analyzer",
        "typescript-language-server",
        "pyright",
        "gopls",
        "clangd",
    ] {
        match detector.detect(id) {
            Detection::Unavailable { reason } => {
                println!("{id}: NOT INSTALLED ({reason}) — reported, not faked");
            }
            Detection::Available { argv, version, .. } => {
                installed += 1;
                println!("{id}: {version:?} from {argv:?}");
                let (process, stdin, stdout) =
                    ServerProcess::spawn(&argv, None, &std::collections::BTreeMap::new())
                        .expect("spawn the detected server");
                let client = LspClient::start(std::sync::Arc::clone(&process), stdin, stdout);
                let outcome = client
                    .initialize(None, None, Duration::from_secs(30))
                    .await
                    .unwrap_or_else(|error| panic!("{id}: initialize failed: {error}"));
                println!(
                    "{id}: initialized, encoding {:?}, hover={}",
                    outcome.encoding,
                    outcome.capabilities.hover_provider.is_some()
                );
                client.shutdown().await;
            }
        }
    }
    println!("real servers exercised: {installed}");
    if installed == 0 {
        println!("nothing installed: this job reports and passes (the fake matrix is the gate)");
    }
}
