//! The LSP gate (G8-9…G8-15): the `--fake-lsp` matrix over the real wire.
//!
//! Every test spawns the real `codedon-fake-lsp` binary and speaks the real `Content-Length`
//! framing through the real client. Nothing is mocked: a failure here is a product failure.

use std::collections::BTreeMap;
use std::time::Duration;

use codedon_lsp::client::{DiagnosticsEvent, LspClient};
use codedon_lsp::edit::EditPlans;
use codedon_lsp::jsonrpc::RequestId;
use codedon_lsp::transport::ServerProcess;
use codedon_lsp::{LspError, registry};
use codedon_model::AbsolutePath;
use lsp_types::WorkspaceEdit;

struct Fake {
    client: LspClient,
    _process: std::sync::Arc<ServerProcess>,
}

impl Fake {
    async fn start(args: &[&str], root: Option<&std::path::Path>) -> Self {
        let mut argv = vec![env!("CARGO_BIN_EXE_codedon-fake-lsp").to_string()];
        argv.extend(args.iter().map(|arg| (*arg).to_string()));
        let (process, stdin, stdout) =
            ServerProcess::spawn(&argv, root, &BTreeMap::new()).expect("spawn fake lsp");
        let client = LspClient::start(std::sync::Arc::clone(&process), stdin, stdout);
        Self {
            client,
            _process: process,
        }
    }

    async fn initialize(&self, root: Option<&std::path::Path>) -> codedon_lsp::InitializeOutcome {
        self.client
            .initialize(root, None, Duration::from_secs(5))
            .await
            .expect("initialize")
    }
}

fn spec_uri(path: &std::path::Path) -> String {
    codedon_lsp::path_to_file_uri(path)
}

fn workspace(temp: &tempfile::TempDir) -> AbsolutePath {
    std::fs::create_dir_all(temp.path().join(".git")).expect("git");
    AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("root")
}

#[tokio::test]
async fn g8_9_handshake_negotiates_utf16_and_reports_capabilities() {
    let fake = Fake::start(&["--mode=normal"], None).await;
    let outcome = fake.initialize(None).await;
    assert!(outcome.capabilities.hover_provider.is_some());
    assert!(outcome.capabilities.completion_provider.is_some());
    assert!(outcome.capabilities.rename_provider.is_some());
    assert_eq!(fake.client.encoding().map(|e| e.as_str()), Some("utf-16"));
    assert!(fake.client.is_initialized());
    // A server that insists on utf-8 is accepted and translated at the boundary.
    let utf8 = Fake::start(&["--position-encoding=utf-8"], None).await;
    let outcome = utf8.initialize(None).await;
    assert_eq!(outcome.encoding.as_str(), "utf-8");
    // A server asking for utf-32 is a typed refusal, not a silent guess.
    // (The fake does not offer utf-32; the client's rule is asserted by the unit test that parses
    // the initialize result.)
}

#[tokio::test]
async fn g8_10_hover_and_completion_positions_are_identical_in_both_encodings() {
    let temp = tempfile::TempDir::new().expect("temp");
    let file = temp.path().join("a.rs");
    // "😀" is 4 UTF-8 bytes but 2 UTF-16 units: a byte column and a UTF-16 column differ.
    let text = "// 😀 MARK\nfn x() {}\n";
    std::fs::write(&file, text).expect("write");
    let uri = spec_uri(&file);
    let expected_start: usize = text[..text.find("MARK").expect("mark")]
        .encode_utf16()
        .count();

    for encoding in ["--position-encoding=utf-8", "--mode=normal"] {
        let fake = Fake::start(&[encoding], Some(temp.path())).await;
        fake.initialize(Some(temp.path())).await;
        fake.client.did_open(&uri, "rust", 1, text);
        let params = serde_json::json!({
            "textDocument": { "uri": uri },
            "position": { "line": 0, "character": 0 },
        });
        let hover = fake
            .client
            .request_document("textDocument/hover", params, &uri, Duration::from_secs(5))
            .await
            .expect("hover");
        assert_eq!(
            hover["range"]["start"]["character"],
            serde_json::json!(expected_start),
            "encoding {encoding}: {hover}"
        );
        let completion = fake
            .client
            .request_document(
                "textDocument/completion",
                serde_json::json!({ "textDocument": { "uri": uri }, "position": { "line": 0, "character": 2 } }),
                &uri,
                Duration::from_secs(5),
            )
            .await
            .expect("completion");
        assert_eq!(
            completion["items"][0]["textEdit"]["range"]["start"]["line"],
            serde_json::json!(0)
        );
        fake.client.shutdown().await;
    }
}

#[tokio::test]
async fn g8_11_diagnostics_arrive_as_utf16_ranges_and_respect_version() {
    let temp = tempfile::TempDir::new().expect("temp");
    let file = temp.path().join("a.rs");
    let text = "// 😀 MARK\nfn x() {}\n";
    std::fs::write(&file, text).expect("write");
    let uri = spec_uri(&file);
    let expected: usize = text[..text.find("MARK").expect("mark")]
        .encode_utf16()
        .count();
    for encoding in ["--position-encoding=utf-8", "--mode=normal"] {
        let fake = Fake::start(&[encoding], Some(temp.path())).await;
        fake.initialize(Some(temp.path())).await;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<DiagnosticsEvent>();
        fake.client.set_diagnostics_sink(tx);
        fake.client.did_open(&uri, "rust", 7, text);
        let event = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("diagnostics timeout")
            .expect("diagnostics");
        assert_eq!(event.version, Some(7));
        assert_eq!(event.diagnostics.len(), 1);
        assert_eq!(
            event.diagnostics[0].range.start.character,
            u32::try_from(expected).expect("column"),
            "encoding {encoding}"
        );
        assert_eq!(event.diagnostics[0].message, "fake diagnostic on MARK");
        assert!(!event.truncated);
        fake.client.shutdown().await;
    }
}

#[tokio::test]
#[allow(clippy::mutable_key_type)] // lsp_types::Uri is an interned-string newtype; the test builds a plain map
async fn g8_12_rename_preview_apply_verifies_digests_and_refuses_stale_then_outside() {
    let temp = tempfile::TempDir::new().expect("temp");
    let root = workspace(&temp);
    let file = temp.path().join("a.rs");
    std::fs::write(&file, "fn MARK() {}\n").expect("write");
    // The fake's deterministic sibling naming: <stem>_2.rs, <stem>_3.rs.
    std::fs::write(temp.path().join("a_2.rs"), "// old\n").expect("sibling");
    std::fs::write(temp.path().join("a_3.rs"), "// old\n").expect("sibling");
    let uri = spec_uri(&file);
    let fake = Fake::start(&["--mode=normal"], Some(temp.path())).await;
    fake.initialize(Some(temp.path())).await;
    fake.client.did_open(&uri, "rust", 1, "fn MARK() {}\n");
    let rename = fake
        .client
        .request_document(
            "textDocument/rename",
            serde_json::json!({
                "textDocument": { "uri": uri },
                "position": { "line": 0, "character": 3 },
                "newName": "RENAMED_MARK",
            }),
            &uri,
            Duration::from_secs(5),
        )
        .await
        .expect("rename");
    let edit: WorkspaceEdit = serde_json::from_value(rename).expect("workspace edit");
    let fs = codedon_core::boundary::WorkspaceFs::new(
        &root,
        false,
        codedon_core::boundary::FsCaps::default(),
    )
    .expect("fs");
    let plans = EditPlans::new();
    let plan = plans
        .preview(&root, &fs, "Rename MARK", &edit)
        .expect("preview");
    assert_eq!(plan.edits.len(), 3, "{:?}", plan.refused);
    assert!(plan.refused.is_empty(), "{:?}", plan.refused);
    let outcome = plans.apply(&root, &fs, &plan.plan_id).expect("apply");
    assert_eq!(outcome.applied.len(), 3);
    assert_eq!(
        std::fs::read_to_string(&file).expect("read"),
        "fn RENAMED_MARK() {}\n"
    );
    assert_eq!(
        std::fs::read_to_string(temp.path().join("a_2.rs")).expect("read"),
        "// renamed\n// old\n"
    );

    // Stale: a second preview, then a change to one target, aborts the whole sweep.
    let plan = plans
        .preview(&root, &fs, "Rename MARK again", &edit)
        .expect("preview");
    std::fs::write(temp.path().join("a_3.rs"), "// changed\n").expect("change");
    let stale = plans.apply(&root, &fs, &plan.plan_id);
    assert!(
        matches!(stale, Err(LspError::EditStale { .. })),
        "{stale:?}"
    );
    assert_eq!(
        std::fs::read_to_string(temp.path().join("a_2.rs")).expect("read"),
        "// renamed\n// old\n",
        "no target may be written when one is stale"
    );
    // Double apply is refused (single use).
    assert!(matches!(
        plans.apply(&root, &fs, &plan.plan_id),
        Err(LspError::PlanExpired { .. })
    ));
    fake.client.shutdown().await;
}

#[tokio::test]
#[allow(clippy::mutable_key_type)] // lsp-types' `Uri` holds an atomically-refcounted string
async fn g8_12b_outside_root_targets_are_refused_before_anything_is_written() {
    let temp = tempfile::TempDir::new().expect("temp");
    let root = workspace(&temp);
    let fs = codedon_core::boundary::WorkspaceFs::new(
        &root,
        false,
        codedon_core::boundary::FsCaps::default(),
    )
    .expect("fs");
    let outside = if cfg!(windows) {
        "file:///C:/windows/system32/drivers/etc/hosts"
    } else {
        "file:///etc/hosts"
    };
    let mut changes = std::collections::HashMap::new();
    changes.insert(
        outside.parse::<lsp_types::Uri>().expect("uri"),
        vec![lsp_types::TextEdit {
            range: lsp_types::Range {
                start: lsp_types::Position {
                    line: 0,
                    character: 0,
                },
                end: lsp_types::Position {
                    line: 0,
                    character: 0,
                },
            },
            new_text: "pwned".to_string(),
        }],
    );
    let edit = WorkspaceEdit {
        changes: Some(changes),
        document_changes: None,
        change_annotations: None,
    };
    let plans = EditPlans::new();
    let plan = plans.preview(&root, &fs, "escape", &edit).expect("preview");
    assert!(plan.edits.is_empty());
    assert_eq!(plan.refused[0].reason, "outside_root");
}

#[tokio::test]
async fn g8_13_a_crash_is_reported_and_never_restarted_silently() {
    let fake = Fake::start(&["--crash-after=initialize"], None).await;
    // The fake exits immediately after answering `initialize`.
    let _ = fake.initialize(None).await;
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !fake.client.is_closed() && std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(fake.client.is_closed(), "the client reports the closure");
    let result = fake
        .client
        .request(
            "textDocument/hover",
            serde_json::json!({}),
            Duration::from_millis(500),
        )
        .await;
    assert!(
        result.is_err(),
        "a request on a dead server must fail: {result:?}"
    );
}
#[tokio::test]
async fn g8_14_a_server_initiated_apply_edit_is_answered_applied_false() {
    let fake = Fake::start(&["--apply-edit"], None).await;
    fake.initialize(None).await;
    // Give the read loop time to answer the server's request; the fake prints the answer.
    tokio::time::sleep(Duration::from_millis(400)).await;
    let stderr = fake.client.process().stderr_tail();
    assert!(
        stderr.contains("apply_edit applied=false"),
        "the server's applyEdit must be refused: {stderr:?}"
    );
}

#[tokio::test]
async fn g8_15_cancellation_sends_cancel_request_for_the_explicit_id() {
    let fake = Fake::start(&["--record-cancels", "--delay-ms=400"], None).await;
    fake.initialize(None).await;
    let (id, receiver) = fake.client.send_request(
        "textDocument/hover",
        serde_json::json!({ "textDocument": { "uri": "file:///tmp/a.rs" }, "position": { "line": 0, "character": 0 } }),
    );
    fake.client.cancel(&id);
    assert!(matches!(id, RequestId::Number(_)));
    // The response arrives for an id we no longer track: it is counted as stale, not delivered.
    let late = tokio::time::timeout(Duration::from_secs(2), receiver).await;
    assert!(late.is_err() || late.as_ref().is_ok_and(Result::is_err));
    tokio::time::sleep(Duration::from_millis(700)).await;
    let (stale, cancels, _requests, _responses) = fake.client.stats().snapshot();
    assert!(cancels >= 1, "a cancel was sent");
    let _ = stale;
    let stderr = fake.client.process().stderr_tail();
    assert!(
        stderr.contains("cancel id="),
        "the fake recorded the cancel: {stderr:?}"
    );
    assert!(stderr.contains("method=textDocument/hover"), "{stderr:?}");
}

#[tokio::test]
async fn g8_15b_timeout_sends_a_cancel_and_reports_the_method() {
    let fake = Fake::start(&["--record-cancels", "--delay-ms=400"], None).await;
    fake.initialize(None).await;
    let result = fake
        .client
        .request(
            "textDocument/hover",
            serde_json::json!({ "textDocument": { "uri": "file:///tmp/a.rs" }, "position": { "line": 0, "character": 0 } }),
            Duration::from_millis(80),
        )
        .await;
    match result {
        Err(LspError::Timeout { method, elapsed_ms }) => {
            assert_eq!(method, "textDocument/hover");
            assert!(elapsed_ms >= 80);
        }
        other => panic!("expected a timeout, got {other:?}"),
    }
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(fake.client.stats().snapshot().1 >= 1);
    assert_eq!(
        LspError::Timeout {
            method: "x".into(),
            elapsed_ms: 1
        }
        .code(),
        "lsp_timeout"
    );
}

#[tokio::test]
async fn g8_16_a_giant_frame_or_invalid_json_kills_the_server() {
    // A 40 MiB declared frame is refused from the header; the client kills the process.
    let fake = Fake::start(&["--oversize"], None).await;
    fake.initialize(None).await;
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !fake.client.is_closed() && std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        fake.client.is_closed(),
        "an oversize frame must kill the server"
    );

    // Invalid JSON is the same class: typed failure, server killed.
    let fake = Fake::start(&["--garbage=json"], None).await;
    fake.initialize(None).await;
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !fake.client.is_closed() && std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(fake.client.is_closed(), "invalid JSON must kill the server");
}

#[tokio::test]
async fn the_detector_finds_and_probes_the_fake_binary() {
    let fake = env!("CARGO_BIN_EXE_codedon-fake-lsp");
    let temp = tempfile::TempDir::new().expect("temp");
    let bin = temp.path().join("bin");
    std::fs::create_dir_all(&bin).expect("bin");
    let name = if cfg!(windows) {
        "rust-analyzer.exe"
    } else {
        "rust-analyzer"
    };
    let target = bin.join(name);
    std::fs::copy(fake, &target).expect("copy");
    let path = std::env::join_paths([bin]).expect("path");
    let detector = codedon_lsp::Detector::with_environment(
        registry::LspConfig::default(),
        Vec::new(),
        Some(path),
        codedon_lsp::detect::default_pathext(),
    );
    let detection = detector.detect("rust-analyzer");
    assert!(detection.is_available(), "{detection:?}");
    assert!(
        detection
            .argv()
            .expect("argv")
            .first()
            .expect("program")
            .ends_with(name)
    );
    // A second detection is served from the 60 s cache (no new probe).
    let probes = detector.probe_count();
    let _ = detector.detect("rust-analyzer");
    assert_eq!(detector.probe_count(), probes);
}

// ── phase B8.5 follow-up: the overlay methods over the real wire ──────────────────────────────

#[tokio::test]
async fn b8_5b_advertises_and_answers_workspace_symbols_inlay_hints_tokens_and_code_lenses() {
    let temp = tempfile::TempDir::new().expect("temp");
    let file = temp.path().join("a.rs");
    // "😀" is 4 UTF-8 bytes but 2 UTF-16 units, so the two encodings disagree on the column.
    let text = "// 😀 MARK\nfn main() {}\n";
    std::fs::write(&file, text).expect("write");
    let uri = spec_uri(&file);
    let expected_start: u32 = u32::try_from(
        text[..text.find("MARK").expect("mark")]
            .encode_utf16()
            .count(),
    )
    .expect("column");

    for encoding in ["--position-encoding=utf-8", "--mode=normal"] {
        let fake = Fake::start(&[encoding], Some(temp.path())).await;
        let outcome = fake.initialize(Some(temp.path())).await;
        assert!(outcome.capabilities.workspace_symbol_provider.is_some());
        assert!(outcome.capabilities.inlay_hint_provider.is_some());
        assert!(outcome.capabilities.semantic_tokens_provider.is_some());
        assert!(outcome.capabilities.code_lens_provider.is_some());
        assert!(fake.client.supports_workspace_symbols());
        assert!(fake.client.supports_inlay_hints());
        assert!(fake.client.supports_semantic_tokens());
        assert!(fake.client.supports_code_lens());
        assert!(fake.client.semantic_tokens_legend().is_some());
        fake.client.did_open(&uri, "rust", 1, text);

        let symbols = fake
            .client
            .request(
                "workspace/symbol",
                serde_json::json!({ "query": "MARK" }),
                Duration::from_secs(5),
            )
            .await
            .expect("workspace symbols");
        let decoded =
            codedon_lsp::workspace_symbols_from_value(&symbols, |uri, line, character| {
                let (line, character) =
                    fake.client
                        .position_from_server(uri, u64::from(line), u64::from(character));
                (
                    u32::try_from(line).unwrap_or(u32::MAX),
                    u32::try_from(character).unwrap_or(u32::MAX),
                )
            });
        assert_eq!(decoded.len(), 1, "{decoded:?}");
        assert_eq!(decoded[0].name, "MARK_symbol (filtered)");
        assert_eq!(decoded[0].character, expected_start, "encoding {encoding}");

        let hints_value = fake
            .client
            .request_document(
                "textDocument/inlayHint",
                serde_json::json!({
                    "textDocument": { "uri": uri },
                    "range": {
                        "start": { "line": 0, "character": 0 },
                        "end": { "line": 1, "character": 0 },
                    },
                }),
                &uri,
                Duration::from_secs(5),
            )
            .await
            .expect("inlay hints");
        let hints = codedon_lsp::inlay_hints_from_value(&hints_value);
        assert_eq!(hints.len(), 1, "{hints:?}");
        assert_eq!(hints[0].label, "MARK: usize");
        assert_eq!(hints[0].kind, "type");
        assert_eq!(
            hints[0].character, expected_start,
            "encoding {encoding}: {hints:?}"
        );

        let legend = fake.client.semantic_tokens_legend().expect("legend");
        let tokens_value = fake
            .client
            .request_document(
                "textDocument/semanticTokens/full",
                serde_json::json!({ "textDocument": { "uri": uri } }),
                &uri,
                Duration::from_secs(5),
            )
            .await
            .expect("semantic tokens");
        let tokens =
            codedon_lsp::semantic_tokens_from_value(&tokens_value, &legend, |line, character| {
                let (line, character) =
                    fake.client
                        .position_from_server(&uri, u64::from(line), u64::from(character));
                (
                    u32::try_from(line).unwrap_or(u32::MAX),
                    u32::try_from(character).unwrap_or(u32::MAX),
                )
            })
            .expect("decode");
        assert_eq!(tokens.len(), 1, "{tokens:?}");
        assert_eq!(tokens[0].token_type, "keyword");
        assert_eq!(tokens[0].character, expected_start);
        assert_eq!(tokens[0].length, 4);

        let lenses_value = fake
            .client
            .request_document(
                "textDocument/codeLens",
                serde_json::json!({ "textDocument": { "uri": uri } }),
                &uri,
                Duration::from_secs(5),
            )
            .await
            .expect("code lenses");
        let lenses = codedon_lsp::code_lenses_from_value(&lenses_value);
        assert_eq!(lenses.len(), 3, "{lenses:?}");
        assert_eq!(lenses[0].title.as_deref(), Some("2 references"));
        assert_eq!(lenses[0].command.as_deref(), Some("fake.showReferences"));
        assert_eq!(lenses[1].title, None);
        fake.client.shutdown().await;
    }
}

#[tokio::test]
async fn b8_5b_code_action_requests_carry_the_selection_range_not_a_collapsed_cursor() {
    let temp = tempfile::TempDir::new().expect("temp");
    let file = temp.path().join("a.rs");
    std::fs::write(&file, "fn main() {}\n").expect("write");
    let uri = spec_uri(&file);
    let fake = Fake::start(&["--mode=normal"], Some(temp.path())).await;
    fake.initialize(Some(temp.path())).await;
    fake.client.did_open(&uri, "rust", 1, "fn main() {}\n");
    let range = serde_json::json!({
        "start": { "line": 0, "character": 3 },
        "end": { "line": 0, "character": 7 },
    });
    let actions = fake
        .client
        .request_document(
            "textDocument/codeAction",
            serde_json::json!({
                "textDocument": { "uri": uri },
                "range": range,
                "context": { "diagnostics": [] },
            }),
            &uri,
            Duration::from_secs(5),
        )
        .await
        .expect("code actions");
    assert_eq!(
        actions[0]["data"]["requestedRange"], range,
        "the fake echoes the range the client sent: {actions}"
    );
    fake.client.shutdown().await;
}

// ── schema revision 23: code lenses, signature help, pull diagnostics, executeCommand ────────

#[tokio::test]
async fn b8_6_code_lenses_resolve_commands_and_advertise_execution() {
    let temp = tempfile::TempDir::new().expect("temp");
    let text = "// 😀 MARK\nfn main() {}\n";
    std::fs::write(temp.path().join("a.rs"), text).expect("write");
    let uri = spec_uri(&temp.path().join("a.rs"));
    for encoding in ["--position-encoding=utf-8", "--mode=normal"] {
        let fake = Fake::start(&[encoding], Some(temp.path())).await;
        let outcome = fake.initialize(Some(temp.path())).await;
        assert!(outcome.capabilities.code_lens_provider.is_some());
        assert!(fake.client.supports_code_lens());
        assert!(fake.client.supports_code_lens_resolve());
        assert!(fake.client.supports_pull_diagnostics());
        let commands = fake.client.execute_command_ids().expect("execute commands");
        assert_eq!(
            commands,
            vec![
                "fake.showReferences".to_string(),
                "fake.rename".to_string(),
                "fake.noop".to_string(),
                "fake.echo".to_string()
            ]
        );
        fake.client.did_open(&uri, "rust", 1, text);
        let lenses_value = fake
            .client
            .request_document(
                "textDocument/codeLens",
                serde_json::json!({ "textDocument": { "uri": uri } }),
                &uri,
                Duration::from_secs(5),
            )
            .await
            .expect("code lenses");
        let lenses = codedon_lsp::code_lenses_from_value(&lenses_value);
        assert_eq!(lenses.len(), 3, "encoding {encoding}: {lenses:?}");
        assert_eq!(lenses[0].title.as_deref(), Some("2 references"));
        assert_eq!(
            lenses[0].command.as_deref(),
            Some("fake.showReferences"),
            "the resolved lens is executable"
        );
        assert_eq!(
            lenses[0].arguments,
            vec![serde_json::json!(uri)],
            "arguments survive the projection"
        );
        assert!(lenses[1].command.is_none(), "the second lens needs resolve");
        assert_eq!(
            lenses[1].data,
            Some(serde_json::json!({ "lens": "resolve-me" }))
        );
        assert_eq!(
            lenses[2].command.as_deref(),
            Some("fake.rename"),
            "the mutating lens is visible"
        );

        // `codeLens/resolve`: params carry the server-encoded range and the opaque data.
        let params = codedon_lsp::code_lens_resolve_params(&lenses[1], |line, character| {
            if encoding == "--position-encoding=utf-8" {
                let (line, character) =
                    fake.client
                        .position_to_server(&uri, u64::from(line), u64::from(character));
                (
                    u32::try_from(line).unwrap_or(u32::MAX),
                    u32::try_from(character).unwrap_or(u32::MAX),
                )
            } else {
                (line, character)
            }
        });
        let resolved_value = fake
            .client
            .request("codeLens/resolve", params, Duration::from_secs(5))
            .await
            .expect("resolve");
        let resolved =
            codedon_lsp::resolved_code_lens_from_value(&resolved_value).expect("resolved lens");
        assert_eq!(resolved.title.as_deref(), Some("Resolved lens"));
        assert_eq!(
            resolved.command.as_deref(),
            Some("fake.showReferences"),
            "encoding {encoding}"
        );
        fake.client.shutdown().await;
    }
}

#[tokio::test]
async fn b8_6_signature_help_returns_overloads_and_the_active_parameter() {
    let temp = tempfile::TempDir::new().expect("temp");
    let text = "fn main() { call(MARK); }\n";
    std::fs::write(temp.path().join("a.rs"), text).expect("write");
    let uri = spec_uri(&temp.path().join("a.rs"));
    let fake = Fake::start(&["--mode=normal"], Some(temp.path())).await;
    let outcome = fake.initialize(Some(temp.path())).await;
    assert!(outcome.capabilities.signature_help_provider.is_some());
    fake.client.did_open(&uri, "rust", 1, text);
    let value = fake
        .client
        .request_document(
            "textDocument/signatureHelp",
            serde_json::json!({
                "textDocument": { "uri": uri },
                "position": { "line": 0, "character": 16 },
            }),
            &uri,
            Duration::from_secs(5),
        )
        .await
        .expect("signature help");
    let help = codedon_lsp::signature_help_from_value(&value).expect("help");
    assert_eq!(help.signatures.len(), 1);
    assert_eq!(help.signatures[0].label, "fake(x: string) -> string");
    assert_eq!(help.active_signature, Some(0));
    assert_eq!(help.active_parameter, Some(0));
    fake.client.shutdown().await;
}

#[tokio::test]
async fn b8_6_pull_diagnostics_full_then_unchanged_and_the_unsupported_fallback() {
    let temp = tempfile::TempDir::new().expect("temp");
    let text = "// 😀 MARK\nfn main() {}\n";
    std::fs::write(temp.path().join("a.rs"), text).expect("write");
    let uri = spec_uri(&temp.path().join("a.rs"));
    let expected: u32 = u32::try_from(
        text[..text.find("MARK").expect("mark")]
            .encode_utf16()
            .count(),
    )
    .expect("column");
    for encoding in ["--position-encoding=utf-8", "--mode=normal"] {
        let fake = Fake::start(&[encoding], Some(temp.path())).await;
        fake.initialize(Some(temp.path())).await;
        assert!(fake.client.supports_pull_diagnostics());
        fake.client.did_open(&uri, "rust", 1, text);
        let full = fake
            .client
            .request_document(
                "textDocument/diagnostic",
                serde_json::json!({ "textDocument": { "uri": uri } }),
                &uri,
                Duration::from_secs(5),
            )
            .await
            .expect("pull diagnostics");
        let report = codedon_lsp::pull_diagnostics_from_value(&full).expect("report");
        assert!(!report.unchanged);
        assert_eq!(report.result_id.as_deref(), Some("fake-result-1"));
        assert_eq!(report.diagnostics.len(), 1);
        assert_eq!(
            report.diagnostics[0].range.start.character, expected,
            "encoding {encoding}"
        );
        assert_eq!(report.diagnostics[0].severity, Some(1));
        let unchanged = fake
            .client
            .request_document(
                "textDocument/diagnostic",
                serde_json::json!({
                    "textDocument": { "uri": uri },
                    "previousResultId": "fake-result-1",
                }),
                &uri,
                Duration::from_secs(5),
            )
            .await
            .expect("unchanged report");
        let report = codedon_lsp::pull_diagnostics_from_value(&unchanged).expect("report");
        assert!(report.unchanged);
        assert!(report.diagnostics.is_empty());
        fake.client.shutdown().await;
    }

    let push_only = Fake::start(&["--no-pull-diagnostics"], None).await;
    push_only.initialize(None).await;
    assert!(
        !push_only.client.supports_pull_diagnostics(),
        "a push-only server keeps the publishDiagnostics fallback"
    );
    push_only.client.shutdown().await;
}

#[tokio::test]
async fn b8_6_execute_command_answers_an_edit_for_a_mutating_command() {
    let temp = tempfile::TempDir::new().expect("temp");
    std::fs::write(temp.path().join("a.rs"), "fn main() {}\n").expect("write");
    let uri = spec_uri(&temp.path().join("a.rs"));
    let fake = Fake::start(&["--mode=normal"], Some(temp.path())).await;
    fake.initialize(Some(temp.path())).await;
    let read_only = fake
        .client
        .request(
            "workspace/executeCommand",
            serde_json::json!({
                "command": "fake.showReferences",
                "arguments": [uri],
            }),
            Duration::from_secs(5),
        )
        .await
        .expect("execute");
    assert_eq!(read_only["arguments"][0], serde_json::json!(uri));
    let edit = fake
        .client
        .request(
            "workspace/executeCommand",
            serde_json::json!({
                "command": "fake.rename",
                "arguments": [uri],
            }),
            Duration::from_secs(5),
        )
        .await
        .expect("execute");
    let parsed: WorkspaceEdit = serde_json::from_value(edit).expect("workspace edit");
    assert!(
        parsed.changes.is_some(),
        "the mutating command answers an edit"
    );
    assert!(codedon_lsp::command_is_mutating("fake.rename"));
    assert!(!codedon_lsp::command_is_mutating("fake.showReferences"));
    fake.client.shutdown().await;
}

// ── schema revision 26: semantic-token delta/range and signature triggers ───────────────────

#[tokio::test]
async fn rev26_semantic_token_deltas_apply_and_a_stale_result_id_is_a_typed_error() {
    let temp = tempfile::TempDir::new().expect("temp");
    let file = temp.path().join("a.rs");
    let text = "fn MARK() {}\n";
    std::fs::write(&file, text).expect("write");
    let uri = spec_uri(&file);

    let fake = Fake::start(&["--mode=normal"], Some(temp.path())).await;
    fake.initialize(Some(temp.path())).await;
    assert!(fake.client.supports_semantic_token_delta());
    assert!(fake.client.supports_semantic_token_range());
    assert!(fake.client.supports_semantic_tokens_full());
    fake.client.did_open(&uri, "rust", 1, text);
    let legend = fake.client.semantic_tokens_legend().expect("legend");

    let full = fake
        .client
        .request_document(
            "textDocument/semanticTokens/full",
            serde_json::json!({ "textDocument": { "uri": uri } }),
            &uri,
            Duration::from_secs(5),
        )
        .await
        .expect("full");
    let reply = codedon_lsp::semantic_token_reply_from_value(&full).expect("reply");
    assert_eq!(reply.result_id.as_deref(), Some("fake-sem-1"));
    let mut data = codedon_lsp::encode_semantic_tokens(&reply.tokens);
    let keywords =
        codedon_lsp::decode_semantic_token_data_with_legend(&data, &legend, |line, character| {
            (line, character)
        })
        .expect("decode");
    assert_eq!(keywords[0].token_type, "keyword");

    let delta = fake
        .client
        .request_document(
            "textDocument/semanticTokens/full/delta",
            serde_json::json!({
                "textDocument": { "uri": uri },
                "previousResultId": "fake-sem-1",
            }),
            &uri,
            Duration::from_secs(5),
        )
        .await
        .expect("delta");
    let reply = codedon_lsp::semantic_token_reply_from_value(&delta).expect("delta reply");
    assert_eq!(reply.result_id.as_deref(), Some("fake-sem-2"));
    data = codedon_lsp::apply_semantic_token_edits(&data, reply.edits.as_deref().unwrap_or(&[]))
        .expect("apply delta");
    let functions =
        codedon_lsp::decode_semantic_token_data_with_legend(&data, &legend, |line, character| {
            (line, character)
        })
        .expect("decode");
    assert_eq!(functions[0].token_type, "function");
    assert_eq!(functions[0].character, keywords[0].character);
    fake.client.shutdown().await;

    // A stale `resultId` is LSP ContentModified; the caller falls back to a full request.
    let stale = Fake::start(&["--semantic-stale"], Some(temp.path())).await;
    stale.initialize(Some(temp.path())).await;
    stale.client.did_open(&uri, "rust", 1, text);
    let error = stale
        .client
        .request_document(
            "textDocument/semanticTokens/full/delta",
            serde_json::json!({
                "textDocument": { "uri": uri },
                "previousResultId": "fake-sem-1",
            }),
            &uri,
            Duration::from_secs(5),
        )
        .await
        .expect_err("a stale resultId is an error");
    assert!(
        matches!(&error, LspError::Rpc { error, .. } if error.code == -32801),
        "{error:?}"
    );
    stale.client.shutdown().await;

    // A range-only server advertises `full: false` and answers the range request instead.
    let range = Fake::start(&["--no-semantic-full"], Some(temp.path())).await;
    range.initialize(Some(temp.path())).await;
    assert!(!range.client.supports_semantic_tokens_full());
    assert!(range.client.supports_semantic_token_range());
    range.client.did_open(&uri, "rust", 1, text);
    let tokens = range
        .client
        .request_document(
            "textDocument/semanticTokens/range",
            serde_json::json!({
                "textDocument": { "uri": uri },
                "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 1, "character": 0 } },
            }),
            &uri,
            Duration::from_secs(5),
        )
        .await
        .expect("range");
    let reply = codedon_lsp::semantic_token_reply_from_value(&tokens).expect("range reply");
    assert_eq!(reply.tokens.len(), 1);
    range.client.shutdown().await;
}

#[tokio::test]
async fn rev26_signature_trigger_characters_are_the_servers_own() {
    let fake = Fake::start(&["--signature-triggers=;,<"], None).await;
    fake.initialize(None).await;
    let triggers = fake
        .client
        .signature_help_trigger_characters()
        .expect("triggers");
    assert_eq!(triggers, vec![";".to_string(), "<".to_string()]);
    fake.client.shutdown().await;
}

#[tokio::test]
async fn rev26_inlay_hint_text_edits_are_found_at_the_hint_position() {
    let temp = tempfile::TempDir::new().expect("temp");
    let file = temp.path().join("a.rs");
    let text = "fn MARK() {}\n";
    std::fs::write(&file, text).expect("write");
    let uri = spec_uri(&file);
    let fake = Fake::start(&["--inlay-edits"], Some(temp.path())).await;
    fake.initialize(Some(temp.path())).await;
    fake.client.did_open(&uri, "rust", 1, text);
    let hints = fake
        .client
        .request_document(
            "textDocument/inlayHint",
            serde_json::json!({
                "textDocument": { "uri": uri },
                "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 1, "character": 0 } },
            }),
            &uri,
            Duration::from_secs(5),
        )
        .await
        .expect("hints");
    match codedon_lsp::inlay_hint_edits_at(&hints, 0, 3) {
        codedon_lsp::InlayHintEditLookup::Found(edits) => {
            assert_eq!(edits.len(), 1);
            assert_eq!(edits[0].new_text, "MARK: usize");
        }
        other => panic!("expected hint edits, got {other:?}"),
    }
    fake.client.shutdown().await;
}
// ── real code-lens round: configuration provider + client-side runnable classification ──────

/// The client answers a server's `workspace/configuration` request from the **configured** settings
/// (compiled rust-analyzer lens defaults merged under the user layer) and pushes the same tree with
/// `workspace/didChangeConfiguration`. The fake records both and echoes them through
/// `workspace/executeCommand fake.echo`, so the whole server→client request path is real.
#[tokio::test]
async fn real_code_lens_round_configuration_is_answered_and_pushed() {
    let temp = tempfile::TempDir::new().expect("temp");
    let fake = Fake::start(
        &["--mode=normal", "--request-configuration"],
        Some(temp.path()),
    )
    .await;
    // The product's rule: the configuration is installed **before** initialize, so the very first
    // server request (which the fake sends right after its initialize response) is answered.
    fake.client
        .set_configuration(registry::LspConfig::default().configuration("rust-analyzer"));
    fake.initialize(Some(temp.path())).await;
    fake.client.did_change_configuration();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let echo = loop {
        let echo = fake
            .client
            .request(
                "workspace/executeCommand",
                serde_json::json!({ "command": "fake.echo" }),
                Duration::from_secs(5),
            )
            .await
            .expect("fake.echo");
        if echo["configuration"].is_array() && echo["didChangeSettings"].is_object() {
            break echo;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "configuration/didChange were not observed: {echo}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let answer = &echo["configuration"];
    assert!(answer.is_array(), "{echo}");
    // One value per item, in request order: the configured rust-analyzer section, then the
    // unconfigured formattingOptions section (`null` — the server keeps its own default), then an
    // unknown section (`null`).
    assert_eq!(answer[0]["lens"]["enable"], serde_json::json!(true));
    assert_eq!(answer[0]["lens"]["run"]["enable"], serde_json::json!(true));
    assert_eq!(
        answer[0]["lens"]["references"]["method"]["enable"],
        serde_json::json!(true)
    );
    assert_eq!(answer[1], serde_json::Value::Null);
    assert_eq!(answer[2], serde_json::Value::Null);
    // The notification carries the same sections so rust-analyzer would re-fetch its config.
    let pushed = &echo["didChangeSettings"];
    assert_eq!(
        pushed["rust-analyzer"]["lens"]["enable"],
        serde_json::json!(true)
    );
    assert!(pushed.get("formattingOptions").is_none());
    fake.client.shutdown().await;
}

/// A real rust-analyzer-shaped code-lens response: the `runSingle` lens is a safe cargo plan, the
/// shell runnable is a typed refusal. This is the exact JSON `code_lens_result` serves under
/// `--runnable-lens`; the engine's mapping is asserted in `crates/engine/tests/index_lsp.rs`.
#[tokio::test]
async fn real_code_lens_round_runnables_are_classified_not_guessed() {
    let temp = tempfile::TempDir::new().expect("temp");
    let file = temp.path().join("a.rs");
    let text = "fn MARK() {}\n";
    std::fs::write(&file, text).expect("write");
    let uri = spec_uri(&file);
    let fake = Fake::start(&["--mode=normal", "--runnable-lens"], Some(temp.path())).await;
    fake.initialize(Some(temp.path())).await;
    fake.client.did_open(&uri, "rust", 1, text);
    let lenses = fake
        .client
        .request_document(
            "textDocument/codeLens",
            serde_json::json!({ "textDocument": { "uri": uri } }),
            &uri,
            Duration::from_secs(5),
        )
        .await
        .expect("lenses");
    let lenses = codedon_lsp::code_lenses_from_value(&lenses);
    assert_eq!(lenses.len(), 2, "{lenses:?}");
    let plan = codedon_lsp::runnable_plan(&lenses[0].arguments).expect("safe cargo plan");
    assert_eq!(
        plan.argv,
        vec![
            "cargo",
            "test",
            "--package",
            "fixture",
            "--lib",
            "--",
            "MARK",
            "--exact"
        ]
    );
    assert_eq!(
        plan.environment.get("RUSTC_TOOLCHAIN").map(String::as_str),
        Some("/rust/toolchain")
    );
    assert_eq!(
        codedon_lsp::runnable_plan(&lenses[1].arguments).expect_err("shell runnable"),
        codedon_lsp::RunnableRefusal::NotCargo
    );
    fake.client.shutdown().await;
}

/// The debug/update code-lens follow-up: the fake's `--debug-lens` matrix is rust-analyzer 1.99.0's
/// real shape. The Debug lens's runnable classifies into a bounded build plan, the update lens is
/// marked by its `UPDATE_EXPECT` environment, and a shell Debug lens is a typed refusal. The
/// engine's DAP launch is asserted in `crates/engine/tests/index_lsp.rs`.
#[tokio::test]
async fn debug_and_update_test_lenses_classify_into_their_bounded_plans() {
    let temp = tempfile::TempDir::new().expect("temp");
    let file = temp.path().join("a.rs");
    let text = "fn MARK() {}\n";
    std::fs::write(&file, text).expect("write");
    let uri = spec_uri(&file);
    let fake = Fake::start(&["--mode=normal", "--debug-lens"], Some(temp.path())).await;
    fake.initialize(Some(temp.path())).await;
    fake.client.did_open(&uri, "rust", 1, text);
    let lenses = fake
        .client
        .request_document(
            "textDocument/codeLens",
            serde_json::json!({ "textDocument": { "uri": uri } }),
            &uri,
            Duration::from_secs(5),
        )
        .await
        .expect("lenses");
    let lenses = codedon_lsp::code_lenses_from_value(&lenses);
    assert_eq!(lenses.len(), 4, "{lenses:?}");
    assert_eq!(
        lenses[1].command.as_deref(),
        Some("rust-analyzer.debugSingle")
    );
    let debug = codedon_lsp::debug_plan(&lenses[1].arguments).expect("debug build plan");
    assert_eq!(
        debug.build_argv,
        vec![
            "cargo",
            "test",
            "--package",
            "fixture",
            "--lib",
            "--no-run",
            "--message-format=json",
            "--",
            "MARK",
            "--exact"
        ]
    );
    assert!(debug.wants_test);
    let update = codedon_lsp::runnable_plan(&lenses[2].arguments).expect("update plan");
    assert!(update.update_test);
    assert_eq!(
        update.environment.get("UPDATE_EXPECT").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        codedon_lsp::debug_plan(&lenses[3].arguments).expect_err("shell debug"),
        codedon_lsp::RunnableRefusal::DebugNotCargo
    );
    assert!(
        fake.client
            .supports_client_command("rust-analyzer.debugSingle")
    );
    fake.client.shutdown().await;
}
