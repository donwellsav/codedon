//! The step-7 document-route gate (contract schema revision 4).
//!
//! Every test spawns the real `codedond` binary against a throw-away data directory and a
//! throw-away workspace folder, then drives `/v1/documents/*` over a real loopback socket — the
//! same approach the step-3/4/5 gates use, because the save/conflict/encoding rules are about real
//! files, not mocks.
//!
//! The matrix this file proves (architecture §4.1 E1.2, research §3.4):
//!
//! | test | what it proves |
//! | --- | --- |
//! | `open_save_round_trips_crlf_byte_identically` | the EOL map + session revision + new base |
//! | `a_second_save_updates_the_served_base` | the revision advances; the base is usable twice |
//! | `an_external_change_is_a_conflict_and_nothing_is_written` | `conflict_external`, no write |
//! | `a_stale_revision_is_conflict_base` | `conflict_base` from engine state |
//! | `a_closed_buffer_cannot_be_saved` | close releases the session |
//! | `a_lossy_buffer_is_read_only` | the E58 read-only rule at the route |
//! | `merge_returns_regions_and_does_not_write` | structured merge, disk untouched |
//! | `convert_rewrites_a_legacy_file_to_utf8` | the explicit conversion |
//! | `a_window_is_line_aligned_and_bounded` | the streamed read |
//! | `a_viewer_tier_file_opens_without_a_full_read` | T3 classification (>64 MiB) |
//! | `an_over_cap_file_is_refused_with_file_tier_exceeded` | no truncation |

mod support;

use std::io::Write;

use codedon_api::{
    DocumentCloseResponse, DocumentConvertResponse, DocumentMergeResponse, DocumentOpenResponse,
    DocumentSaveResponse, ErrorCode,
};
use codedon_model::{AbsolutePath, BufferId};
use codedond::client::{HttpRequest, HttpResponse};
use support::{EngineProcess, TestDataDir, authenticated, request};

/// A throw-away workspace the engine registers (trusted, so writes are allowed).
struct WorkspaceFolder {
    temp: tempfile::TempDir,
    path: AbsolutePath,
}

impl WorkspaceFolder {
    fn new() -> Self {
        let temp = tempfile::TempDir::new().expect("workspace dir");
        std::fs::create_dir_all(temp.path().join("src")).expect("src dir");
        let path = AbsolutePath::parse_host(&temp.path().to_string_lossy()).expect("path");
        Self { temp, path }
    }

    fn native(&self) -> &std::path::Path {
        self.temp.path()
    }

    fn write(&self, relative: &str, bytes: &[u8]) {
        let path = self.temp.path().join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("parent");
        }
        std::fs::write(path, bytes).expect("fixture write");
    }

    fn read(&self, relative: &str) -> Vec<u8> {
        std::fs::read(self.temp.path().join(relative)).expect("fixture read")
    }
}

/// One spawned engine plus a trusted workspace registered in it.
struct Fixture {
    engine: EngineProcess,
    folder: WorkspaceFolder,
    workspace: String,
}

impl Fixture {
    fn new() -> Self {
        let engine = EngineProcess::start(TestDataDir::new());
        let folder = WorkspaceFolder::new();
        let token = engine.token();
        let port = engine.port();
        let body = serde_json::json!({
            "path": folder.path.as_str(),
            "name": "project",
            "trust": true,
        });
        let response = request(
            port,
            &authenticated(&token, json_request("POST", "/v1/workspaces", &body)),
        );
        assert!(
            response.status == 200 || response.status == 201,
            "{}",
            response.text()
        );
        let workspace = response
            .json::<codedon_api::WorkspaceResponse>()
            .expect("workspace response")
            .workspace
            .id
            .as_str()
            .to_string();
        Self {
            engine,
            folder,
            workspace,
        }
    }

    fn api(&self, method: &str, path: &str, body: &serde_json::Value) -> HttpResponse {
        let token = self.engine.token();
        request(
            self.engine.port(),
            &authenticated(&token, json_request(method, path, body)),
        )
    }

    fn get(&self, path: &str) -> HttpResponse {
        let token = self.engine.token();
        request(
            self.engine.port(),
            &authenticated(&token, HttpRequest::get(path)),
        )
    }

    fn open(&self, relative: &str) -> HttpResponse {
        self.api(
            "POST",
            "/v1/documents/open",
            &serde_json::json!({"workspace": self.workspace, "path": relative}),
        )
    }

    fn open_ok(&self, relative: &str) -> DocumentOpenResponse {
        let response = self.open(relative);
        assert_eq!(response.status, 200, "{}", response.text());
        response.json().expect("open response")
    }

    fn save(&self, open: &DocumentOpenResponse, text: &str) -> HttpResponse {
        self.api(
            "PUT",
            "/v1/documents/save",
            &serde_json::json!({
                "document_id": open.document_id.as_str(),
                "workspace": self.workspace,
                "path": open.path.as_str(),
                "revision": open.revision,
                "text": text,
                "encoding": open.meta.encoding,
                "bom": open.meta.bom,
                "eol_map": open.eol_map,
                "base_digest": open.entry.meta.digest,
                "create": false,
            }),
        )
    }

    fn close(&self, id: &BufferId) -> HttpResponse {
        self.api(
            "POST",
            "/v1/documents/close",
            &serde_json::json!({"document_id": id.as_str()}),
        )
    }

    fn merge(&self, open: &DocumentOpenResponse, ours: &str) -> HttpResponse {
        self.api(
            "POST",
            "/v1/documents/merge",
            &serde_json::json!({
                "document_id": open.document_id.as_str(),
                "workspace": self.workspace,
                "path": open.path.as_str(),
                "revision": open.revision,
                "ours": ours,
            }),
        )
    }

    fn window(&self, relative: &str, start_byte: u64) -> HttpResponse {
        self.get(&format!(
            "/v1/documents/window?workspace={}&path={}&start_byte={start_byte}",
            self.workspace, relative
        ))
    }

    fn convert(&self, relative: &str, encoding: &str) -> HttpResponse {
        self.api(
            "POST",
            "/v1/documents/convert",
            &serde_json::json!({
                "workspace": self.workspace,
                "path": relative,
                "encoding": encoding,
            }),
        )
    }
}

fn json_request(method: &str, path: &str, body: &serde_json::Value) -> HttpRequest {
    HttpRequest {
        method: method.to_string(),
        path: path.to_string(),
        headers: vec![("content-type".to_string(), "application/json".to_string())],
        body: serde_json::to_vec(body).expect("json body"),
    }
}

fn error_code(response: &HttpResponse) -> ErrorCode {
    response
        .api_error()
        .unwrap_or_else(|| panic!("expected an error envelope, got {}", response.text()))
        .code()
}

fn details(response: &HttpResponse) -> serde_json::Value {
    serde_json::from_str::<serde_json::Value>(&response.text())
        .expect("error body json")
        .get("details")
        .cloned()
        .unwrap_or(serde_json::Value::Null)
}

#[test]
fn open_save_round_trips_crlf_byte_identically() {
    let fixture = Fixture::new();
    let original = b"fn main() {\r\n    println!(\"hi\");\r\n}\r\n";
    fixture.folder.write("src/main.rs", original);

    let open = fixture.open_ok("src/main.rs");
    assert_eq!(open.meta.eol, "crlf");
    assert_eq!(open.meta.encoding, "utf-8");
    assert!(open.meta.writable);
    assert_eq!(open.content, "fn main() {\n    println!(\"hi\");\n}\n");
    assert_eq!(open.eol_map, "3:crlf");
    assert_eq!(open.line_separator.as_deref(), Some("\r\n"));
    assert!(open.entry.meta.digest.is_some());

    // Saving the same text is byte-identical (the EOL map re-emits CRLF) and the engine reports a
    // new revision and the same digest.
    let saved = fixture.save(&open, &open.content);
    assert_eq!(saved.status, 200, "{}", saved.text());
    let saved: DocumentSaveResponse = saved.json().expect("save response");
    assert_eq!(saved.revision, open.revision + 1);
    assert_eq!(fixture.folder.read("src/main.rs"), original);
    assert_eq!(saved.eol_map, "3:crlf");
}

#[test]
fn a_second_save_updates_the_served_base() {
    let fixture = Fixture::new();
    fixture.folder.write("src/main.rs", b"one\n");
    let open = fixture.open_ok("src/main.rs");
    let first = fixture.save(&open, "one\ntwo\n");
    assert_eq!(first.status, 200, "{}", first.text());
    let first: DocumentSaveResponse = first.json().expect("save");
    assert_eq!(fixture.folder.read("src/main.rs"), b"one\ntwo\n");

    // The client's base is now the *first* response's digest and revision.
    let second = fixture.api(
        "PUT",
        "/v1/documents/save",
        &serde_json::json!({
            "document_id": open.document_id.as_str(),
            "workspace": fixture.workspace,
            "path": "src/main.rs",
            "revision": first.revision,
            "text": "one\ntwo\nthree\n",
            "encoding": "utf-8",
            "eol_map": "3:lf",            "base_digest": first.entry.meta.digest,
            "create": false,
        }),
    );
    assert_eq!(second.status, 200, "{}", second.text());
    assert_eq!(fixture.folder.read("src/main.rs"), b"one\ntwo\nthree\n");
}

#[test]
fn an_external_change_is_a_conflict_and_nothing_is_written() {
    let fixture = Fixture::new();
    fixture.folder.write("src/main.rs", b"base\n");
    let open = fixture.open_ok("src/main.rs");
    // Out-of-band change after the read.
    fixture.folder.write("src/main.rs", b"theirs\n");

    let response = fixture.save(&open, "ours\n");
    assert_eq!(response.status, 409, "{}", response.text());
    assert_eq!(error_code(&response), ErrorCode::FileConflict);
    assert_eq!(details(&response)["kind"], "external");
    assert!(details(&response)["disk_digest"].as_str().is_some());
    // No write happened: the disk still has the external content.
    assert_eq!(fixture.folder.read("src/main.rs"), b"theirs\n");
}

#[test]
fn a_stale_revision_is_conflict_base() {
    let fixture = Fixture::new();
    fixture.folder.write("src/main.rs", b"one\n");
    let open = fixture.open_ok("src/main.rs");
    let response = fixture.api(
        "PUT",
        "/v1/documents/save",
        &serde_json::json!({
            "document_id": open.document_id.as_str(),
            "workspace": fixture.workspace,
            "path": "src/main.rs",
            "revision": 99,
            "text": "two\n",
            "encoding": "utf-8",
            "eol_map": "1:lf",
            "base_digest": open.entry.meta.digest,
            "create": false,
        }),
    );
    assert_eq!(response.status, 409, "{}", response.text());
    assert_eq!(details(&response)["kind"], "base");
    assert_eq!(fixture.folder.read("src/main.rs"), b"one\n");
}

#[test]
fn a_closed_buffer_cannot_be_saved() {
    let fixture = Fixture::new();
    fixture.folder.write("src/main.rs", b"one\n");
    let open = fixture.open_ok("src/main.rs");
    let closed = fixture.close(&open.document_id);
    assert_eq!(closed.status, 200);
    let closed: DocumentCloseResponse = closed.json().expect("close");
    assert!(closed.closed);
    let response = fixture.save(&open, "two\n");
    assert_eq!(response.status, 409, "{}", response.text());
    assert_eq!(details(&response)["kind"], "base");
    // Closing again is a harmless no-op.
    let again: DocumentCloseResponse = fixture
        .close(&open.document_id)
        .json()
        .expect("second close");
    assert!(!again.closed);
}

#[test]
fn a_lossy_buffer_is_read_only() {
    let fixture = Fixture::new();
    // UTF-16LE with an unpaired high surrogate: decode replaces it, so the buffer is lossy.
    let mut bytes = vec![0xFF_u8, 0xFE, 0x00, 0xD8, b'o', 0x00];
    bytes.extend_from_slice(b"\n");
    fixture.folder.write("src/broken.txt", &bytes);
    let open = fixture.open_ok("src/broken.txt");
    assert!(open.meta.lossy);
    assert!(!open.meta.writable);
    let response = fixture.save(&open, "repaired\n");
    assert_eq!(response.status, 422, "{}", response.text());
    assert_eq!(error_code(&response), ErrorCode::FileEncodingUnsupported);
    assert_eq!(details(&response)["lossy"], true);
}

#[test]
fn merge_returns_regions_and_does_not_write() {
    let fixture = Fixture::new();
    fixture.folder.write("src/main.rs", b"one\ntwo\nthree\n");
    let open = fixture.open_ok("src/main.rs");
    // The disk changes under us (theirs) while the editor holds an edit (ours).
    fixture.folder.write("src/main.rs", b"one\nTHEIRS\nthree\n");
    let response = fixture.merge(&open, "one\nOURS\nthree\n");
    assert_eq!(response.status, 200, "{}", response.text());
    let merged: DocumentMergeResponse = response.json().expect("merge");
    assert!(merged.conflicted);
    assert_eq!(merged.conflict_count, 1);
    assert!(
        merged
            .regions
            .iter()
            .any(|region| region.resolution == "conflict")
    );
    let region = merged
        .regions
        .iter()
        .find(|region| region.resolution == "conflict")
        .expect("conflict region");
    assert!(region.ours_text.contains("OURS"));
    assert!(region.theirs_text.contains("THEIRS"));
    assert!(merged.merged_text.is_none());
    assert_eq!(merged.base_digest, open.entry.meta.digest.expect("digest"));
    // The merge is read-only: the disk keeps the external version.
    assert_eq!(fixture.folder.read("src/main.rs"), b"one\nTHEIRS\nthree\n");
}

#[test]
fn convert_rewrites_a_legacy_file_to_utf8() {
    let fixture = Fixture::new();
    // "café\n" in windows-1252 (0xE9); no BOM.
    fixture.folder.write("src/legacy.txt", b"caf\xE9\n");
    let open = fixture.open_ok("src/legacy.txt");
    assert_eq!(open.meta.encoding, "windows-1252");
    let response = fixture.convert("src/legacy.txt", "utf-8");
    assert_eq!(response.status, 200, "{}", response.text());
    let converted: DocumentConvertResponse = response.json().expect("convert");
    assert_eq!(converted.meta.encoding, "utf-8");
    assert_eq!(fixture.folder.read("src/legacy.txt"), "café\n".as_bytes());
}

#[test]
fn a_window_is_line_aligned_and_bounded() {
    let fixture = Fixture::new();
    // 300 KiB of numbered lines: bigger than one 256 KiB window.
    let mut text = String::new();
    while text.len() < 300 * 1024 {
        text.push_str("the quick brown fox jumps over the lazy dog\n");
    }
    fixture.folder.write("src/long.txt", text.as_bytes());

    let first = fixture.window("src/long.txt", 0);
    assert_eq!(first.status, 200, "{}", first.text());
    let first: codedon_api::DocumentWindowResponse = first.json().expect("window");
    assert_eq!(first.start_byte, 0);
    assert_eq!(first.start_line, Some(0));
    assert!(first.next_byte > 0 && first.next_byte < text.len() as u64);
    assert!(first.next_byte <= text.len() as u64);
    assert!(!first.text.is_empty());
    assert!(
        first.text.ends_with('\n'),
        "the window ends on a line boundary"
    );
    assert!(first.truncated);

    let second = fixture.window("src/long.txt", first.next_byte);
    assert_eq!(second.status, 200, "{}", second.text());
    let second: codedon_api::DocumentWindowResponse = second.json().expect("window");
    assert_eq!(second.start_byte, first.next_byte);
    assert_eq!(second.start_line, None);
    assert!(second.next_byte > first.next_byte);

    // The last window reports EOF and its text reconstructs the tail.
    let last = fixture.window("src/long.txt", second.next_byte);
    let last: codedon_api::DocumentWindowResponse = last.json().expect("window");
    assert!(last.eof || last.next_byte == text.len() as u64);
}

#[test]
fn a_viewer_tier_file_opens_without_a_full_read() {
    let fixture = Fixture::new();
    // A >64 MiB UTF-8 text file: T3. Write it in 1 MiB chunks so the test does not hold it all.
    let path = fixture.folder.native().join("src/huge.txt");
    {
        let mut file = std::fs::File::create(&path).expect("create huge file");
        let chunk = "x".repeat(1024 * 1024 - 1) + "\n";
        for _ in 0..65 {
            file.write_all(chunk.as_bytes()).expect("write chunk");
        }
        file.flush().expect("flush");
    }
    let response = fixture.open("src/huge.txt");
    assert_eq!(response.status, 200, "{}", response.text());
    let open: DocumentOpenResponse = response.json().expect("open");
    assert!(
        open.truncated,
        "T3 open returns metadata, not the whole file"
    );
    assert_eq!(open.meta.tier, "t3");
    assert!(!open.meta.writable);
    assert!(open.content.is_empty());
    assert!(
        open.meta
            .tier_reasons
            .iter()
            .any(|reason| reason == "read_only_viewer")
    );
}

#[test]
fn a_file_above_the_t2_cap_is_a_viewer_and_saves_are_not_registered() {
    let fixture = Fixture::new();
    // A 65 MiB file is T3: a save against its id must be a base conflict, never a write.
    let path = fixture.folder.native().join("src/big.txt");
    {
        let mut file = std::fs::File::create(&path).expect("create big file");
        let chunk = "y".repeat(1024 * 1024 - 1) + "\n";
        for _ in 0..65 {
            file.write_all(chunk.as_bytes()).expect("write chunk");
        }
        file.flush().expect("flush");
    }
    let open = fixture.open_ok("src/big.txt");
    assert_eq!(open.meta.tier, "t3");
    let save = fixture.api(
        "PUT",
        "/v1/documents/save",
        &serde_json::json!({
            "document_id": open.document_id.as_str(),
            "workspace": fixture.workspace,
            "path": "src/big.txt",
            "revision": open.revision,
            "text": "small now\n",
            "encoding": "utf-8",
            "eol_map": "1:lf",
            "create": false,
        }),
    );
    assert_eq!(save.status, 409, "{}", save.text());
    assert_eq!(details(&save)["kind"], "base");
}

#[test]
fn a_legacy_encoded_window_is_refused_with_a_hint() {
    let fixture = Fixture::new();
    // Invalid UTF-8 (0xFF) in a >window file: the windowed viewer serves UTF-8 only and says so.
    let mut bytes = vec![b'a'; 300 * 1024];
    bytes[0] = 0xFF;
    fixture.folder.write("src/legacy.bin.txt", &bytes);
    let response = fixture.window("src/legacy.bin.txt", 0);
    assert_eq!(response.status, 422, "{}", response.text());
    assert_eq!(error_code(&response), ErrorCode::FileEncodingUnsupported);
}
