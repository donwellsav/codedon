//! The contract golden fixtures: one canonical JSON instance per public wire type.
//!
//! Each [`Fixtures::add`] records both the canonical JSON (written to
//! `contract/v1/golden/<Name>.json` by the bless test) and a typed serde round-trip check used
//! by the contract test. Adding a public wire type means adding a line here and re-blessing;
//! that is the whole schema mechanism (see `contract/v1/README.md`).
//!
//! Deterministic values only: fixed ids, fixed timestamps, fixed paths. A fixture must never
//! use `mint()` or the current time, or the goldens would be unstable.

use serde::Serialize;
use serde::de::DeserializeOwned;

use codedon_api::{
    ApiErrorBody, ContentSearchHit, ContentSearchRequest, ContentSearchResponse, ContractInfo,
    CreateWorkspaceRequest, DocumentCloseRequest, DocumentCloseResponse, DocumentConvertRequest,
    DocumentConvertResponse, DocumentMergeRequest, DocumentMergeResponse, DocumentMeta,
    DocumentOpenQuery, DocumentOpenResponse, DocumentSaveRequest, DocumentSaveResponse,
    DocumentWindowQuery, DocumentWindowResponse, EngineInfo, EngineState, ErrorCode,
    EventStreamQuery, EventsReplayQuery, EventsReplayResponse, FileListQuery, FileListResponse,
    FileReadQuery, FileReadResponse, FileRenameRequest, FileRenameResponse, FileStatQuery,
    FileStatResponse, FileWriteRequest, FileWriteResponse, HealthResponse, IndexLimitView,
    IndexRebuildRequest, IndexRebuildResponse, IndexStatusQuery, IndexStatusResponse, LineSpan,
    LspDidChangeRequest, LspDidCloseRequest, LspDidOpenRequest, LspEditApplyRequest,
    LspEditApplyResponse, LspEditPlanView, LspEditPreviewRequest, LspPlannedFileView, LspPosition,
    LspRange, LspRefusedFileView, LspRequest, LspRequestResponse, LspRestartResponse,
    LspServerEntryView, LspServersQuery, LspServersResponse, MergeRegion, PathCandidate,
    PathSearchQuery, PathSearchResponse, SearchSnippet, ShutdownResponse, SseEvent,
    SymbolSearchHit, SymbolSearchQuery, SymbolSearchResponse, WorkspaceCloseResponse,
    WorkspaceListResponse, WorkspaceOpenResponse, WorkspaceResponse,
};
use codedon_model::{
    AbsolutePath, AgentEventPayload, BufferId, DiffLine, DiffLineKind, EventEnvelope, EventId,
    EventPayload, EventType, FileDiff, FileDigest, FileEntry, FileEventPayload, FileKind, FileMeta,
    FileUri, GapReason, Hunk, JobEventPayload, JobId, JobPhase, PathStyle, ReceiptId, ReceiptRef,
    ReceiptVerdict, RootRelativePath, SessionId, SseGap, Timestamp, Workspace,
    WorkspaceEventPayload, WorkspaceId, WorkspaceRoot,
};

/// A typed round-trip check: parse a golden and compare it to the fixture value.
pub type RoundTripCheck = Box<dyn Fn(&str) -> Result<(), String>>;

/// The golden cases plus their typed round-trip checks.
pub struct Fixtures {
    /// Canonical golden cases, in fixture order.
    pub cases: Vec<codedon_api::GoldenCase>,
    /// `(case name, check)` pairs; the check parses the golden and compares it to the fixture.
    pub checks: Vec<(&'static str, RoundTripCheck)>,
}

impl Fixtures {
    /// Add a typed golden case.
    pub fn add<T>(&mut self, name: &'static str, value: T)
    where
        T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug + Clone + 'static,
    {
        let canonical = serde_json::to_string(&value)
            .unwrap_or_else(|error| panic!("fixture {name} does not serialise: {error}"));
        self.cases
            .push(codedon_api::GoldenCase::new(name, canonical));
        let expected = value.clone();
        self.checks.push((
            name,
            Box::new(move |json: &str| {
                let parsed: T = serde_json::from_str(json).map_err(|error| {
                    format!("does not deserialise as the fixture type: {error}")
                })?;
                if parsed == expected {
                    Ok(())
                } else {
                    Err(format!("typed round-trip mismatch: {parsed:?}"))
                }
            }),
        ));
    }

    /// Add a dynamic-JSON golden case (vocabularies and the route table, which are not a single
    /// struct type).
    pub fn add_value(&mut self, name: &'static str, value: serde_json::Value) {
        let canonical = value.to_string();
        self.cases
            .push(codedon_api::GoldenCase::new(name, canonical));
        let expected = value;
        self.checks.push((
            name,
            Box::new(move |json: &str| {
                let parsed: serde_json::Value = serde_json::from_str(json)
                    .map_err(|error| format!("does not parse as JSON: {error}"))?;
                if parsed == expected {
                    Ok(())
                } else {
                    Err("JSON round-trip mismatch".to_string())
                }
            }),
        ));
    }

    /// Just the golden cases (the contract test's input to the digest/gate machinery).
    #[must_use]
    pub fn cases(&self) -> Vec<codedon_api::GoldenCase> {
        self.cases.clone()
    }
}

// ── deterministic fixture values ─────────────────────────────────────────────────────────────

fn workspace_id() -> WorkspaceId {
    WorkspaceId::parse("ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("workspace id")
}

fn session_id() -> SessionId {
    SessionId::parse("sess-0192f3c4a5b67c8d9e0fa1b2c3d4e5f7").expect("session id")
}

fn receipt_id() -> ReceiptId {
    ReceiptId::parse("rcpt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f8").expect("receipt id")
}

fn job_id() -> JobId {
    JobId::parse("job-0192f3c4a5b67c8d9e0fa1b2c3d4e5f9").expect("job id")
}

fn event_id() -> EventId {
    EventId::parse("evt_0192f3c4a5b67c8d9e0fa1b2c3d4e5fa").expect("event id")
}

fn timestamp() -> Timestamp {
    Timestamp::parse("2026-12-02T11:41:42.123Z").expect("timestamp")
}

fn absolute_path() -> AbsolutePath {
    AbsolutePath::parse(r"C:\Users\Dev\project").expect("absolute path")
}

fn data_dir() -> AbsolutePath {
    AbsolutePath::parse(r"C:\Users\Dev\AppData\Local\codedon").expect("data dir")
}

fn relative_path() -> RootRelativePath {
    RootRelativePath::parse("src/main.rs").expect("relative path")
}

const DIGEST: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

fn digest() -> FileDigest {
    FileDigest::parse(DIGEST).expect("digest")
}

fn meta() -> FileMeta {
    FileMeta::sized(1234)
        .with_modified(timestamp())
        .with_mode(0o644)
        .with_digest(digest())
}

fn entry() -> FileEntry {
    FileEntry::new(relative_path(), FileKind::File, meta())
}

fn buffer_id() -> BufferId {
    BufferId::parse("buf_0192f3c4a5b67c8d9e0fa1b2c3d4e5fb").expect("buffer id")
}

/// The document metadata fixture: a CRLF, UTF-8, T1, writable document.
fn document_meta() -> DocumentMeta {
    DocumentMeta {
        encoding: "utf-8".to_string(),
        bom: None,
        eol: "crlf".to_string(),
        lossy: false,
        writable: true,
        tier: "t1".to_string(),
        tier_reasons: Vec::new(),
        line_count: 3,
        line_index_ready: true,
    }
}

fn merge_region() -> MergeRegion {
    MergeRegion {
        resolution: "ours".to_string(),
        base: LineSpan { start: 1, end: 2 },
        ours: LineSpan { start: 1, end: 3 },
        theirs: LineSpan { start: 1, end: 2 },
        ours_text: "fn main() {\n    println!(\"hi\");\n".to_string(),
        theirs_text: "fn main() {\n".to_string(),
        base_text: "fn main() {\n".to_string(),
        merged_text: Some("fn main() {\n    println!(\"hi\");\n".to_string()),
        coarse: false,
    }
}

fn workspace() -> Workspace {
    Workspace::new(
        workspace_id(),
        "project",
        WorkspaceRoot::new(absolute_path()),
        true,
        timestamp(),
    )
    .opened_at(timestamp())
}

fn file_changed_envelope() -> EventEnvelope {
    EventEnvelope::new(
        event_id(),
        42,
        EventType::FileChanged,
        Some(workspace_id()),
        timestamp(),
        EventPayload::File(FileEventPayload {
            workspace: workspace_id(),
            path: relative_path(),
            kind: FileKind::File,
            digest: Some(digest()),
            old_path: None,
        }),
    )
    .expect("event envelope")
}

fn engine_info() -> EngineInfo {
    EngineInfo {
        version: "0.1.0".to_string(),
        pid: Some(4242),
        started_at: timestamp(),
        uptime_ms: 1_500,
    }
}

// ── the fixture set ─────────────────────────────────────────────────────────────────────────

/// Build every golden case.
#[must_use]
#[allow(clippy::too_many_lines)] // a flat fixture registry is clearer than clever grouping
pub fn fixtures() -> Fixtures {
    let mut fixtures = Fixtures {
        cases: Vec::new(),
        checks: Vec::new(),
    };

    // ── codedon-model: ids and values ────────────────────────────────────────────────────
    fixtures.add("WorkspaceId", workspace_id());
    fixtures.add("SessionId", session_id());
    fixtures.add("ReceiptId", receipt_id());
    fixtures.add("JobId", job_id());
    fixtures.add("EventId", event_id());
    fixtures.add("Timestamp", timestamp());
    fixtures.add("AbsolutePath", absolute_path());
    fixtures.add("RootRelativePath", relative_path());
    fixtures.add("RootRelativePathRoot", RootRelativePath::root());
    fixtures.add("FileUri", FileUri::from(absolute_path()));
    fixtures.add("PathStyle", PathStyle::Windows);
    fixtures.add("FileDigest", digest());
    fixtures.add("FileKind", FileKind::Directory);
    fixtures.add("FileMeta", meta());
    fixtures.add("FileEntry", entry());

    // ── codedon-model: diff ─────────────────────────────────────────────────────────────
    fixtures.add("DiffLineKind", DiffLineKind::Added);
    fixtures.add("DiffLine", DiffLine::added("let x = 1;"));
    let hunk = Hunk::new(10, 3, 10, 4)
        .with_heading("fn main()")
        .with_line(DiffLine::context("fn main() {"))
        .with_line(DiffLine::removed("    old();"))
        .with_line(DiffLine::added("    new();"))
        .with_line(DiffLine::added("    more();"))
        .with_line(DiffLine::context("}"));
    fixtures.add("Hunk", hunk.clone());
    let mut diff = FileDiff::new();
    diff.old_path = Some(relative_path());
    diff.new_path = Some(relative_path());
    diff.old_digest = Some(digest());
    diff.hunks.push(hunk);
    fixtures.add("FileDiff", diff);

    // ── codedon-model: job, receipt ──────────────────────────────────────────────────────
    fixtures.add("JobPhase", JobPhase::Running);
    fixtures.add("ReceiptVerdict", ReceiptVerdict::Partial);
    fixtures.add(
        "ReceiptRef",
        ReceiptRef::new(receipt_id()).sealed(ReceiptVerdict::Verified, timestamp()),
    );

    // ── codedon-model: workspace ────────────────────────────────────────────────────────
    fixtures.add("WorkspaceRoot", WorkspaceRoot::new(absolute_path()));
    fixtures.add("Workspace", workspace());

    // ── codedon-model: events ───────────────────────────────────────────────────────────
    fixtures.add("EventType", EventType::FileChanged);
    fixtures.add(
        "EventTypeVocabulary",
        serde_json::json!({
            "types": EventType::all().iter().map(|event_type| event_type.as_str()).collect::<Vec<_>>(),
        }),
    );
    fixtures.add(
        "WorkspaceEventPayload",
        WorkspaceEventPayload {
            workspace: workspace_id(),
            name: "project".to_string(),
        },
    );
    fixtures.add(
        "FileEventPayload",
        FileEventPayload {
            workspace: workspace_id(),
            path: relative_path(),
            kind: FileKind::File,
            digest: Some(digest()),
            old_path: Some(RootRelativePath::parse("src/lib.rs").expect("path")),
        },
    );
    fixtures.add(
        "JobEventPayload",
        JobEventPayload {
            job: job_id(),
            workspace: Some(workspace_id()),
            phase: JobPhase::Running,
            progress: Some(40),
            message: Some("compiling".to_string()),
        },
    );
    fixtures.add(
        "AgentEventPayload",
        AgentEventPayload {
            session: session_id(),
            workspace: Some(workspace_id()),
            method: "session/update".to_string(),
            summary: Some("reading files".to_string()),
        },
    );
    fixtures.add("EventEnvelope", file_changed_envelope());

    // ── codedon-model: replayable gaps (added in scaffold step 5, schema revision 3) ──────
    // A gap is a first-class ring frame: the live stream emits it as `event: gap`, the JSON replay
    // returns it typed, and `Last-Event-ID` replays it like any event (research §9/E36).
    fixtures.add("GapReason", GapReason::ReplayWindowExceeded);
    let gap = SseGap::new(event_id(), GapReason::ReplayWindowExceeded)
        .with_window(Some(event_id()), Some(event_id()))
        .with_dropped(3)
        .with_detail("the cursor was evicted from the ring");
    fixtures.add("SseGap", gap.clone());
    fixtures.add_value(
        "GapReasonVocabulary",
        serde_json::json!({
            "reasons": GapReason::all().iter().map(|reason| reason.as_str()).collect::<Vec<_>>(),
        }),
    );
    fixtures.add(
        "FileMetaSensitive",
        FileMeta::sized(10).with_sensitive(true),
    );
    fixtures.add(
        "FileEntryIgnored",
        FileEntry::file(relative_path(), 1234).with_ignored(true),
    );

    // ── codedon-api: errors and contract identity ───────────────────────────────────────
    fixtures.add("ErrorCode", ErrorCode::EventTypeUnknown);
    fixtures.add_value(
        "ErrorCodeVocabulary",
        serde_json::json!({
            "codes": ErrorCode::all().iter().map(|code| code.as_str()).collect::<Vec<_>>(),
        }),
    );
    fixtures.add(
        "ApiErrorBody",
        ApiErrorBody::new(ErrorCode::WorkspaceNotFound, "no workspace with that id")
            .with_detail("workspace", serde_json::json!(workspace_id().as_str())),
    );
    fixtures.add("ContractInfo", ContractInfo::current());

    // ── codedon-api: health ─────────────────────────────────────────────────────────────
    fixtures.add("EngineState", EngineState::Ready);
    fixtures.add("EngineInfo", engine_info());
    fixtures.add(
        "HealthResponse",
        HealthResponse::new(EngineState::Ready, engine_info()).with_data_dir(data_dir()),
    );
    fixtures.add(
        "CoreHealth",
        codedon_api::CoreHealth {
            registered_workspaces: 2,
            open_workspaces: 1,
            ring_entries: 42,
            ring_bytes: 12_345,
            subscribers: 1,
            watcher_roots: 1,
            watcher_degraded: false,
        },
    );
    fixtures.add(
        "HealthResponseWithCore",
        HealthResponse::new(EngineState::Ready, engine_info())
            .with_data_dir(data_dir())
            .with_core(codedon_api::CoreHealth {
                registered_workspaces: 1,
                open_workspaces: 1,
                ring_entries: 7,
                ring_bytes: 900,
                subscribers: 0,
                watcher_roots: 1,
                watcher_degraded: true,
            }),
    );
    // ── codedon-api: lifecycle (added in scaffold step 3, schema revision 2) ─────────────
    fixtures.add("ShutdownResponse", ShutdownResponse::accepted());

    // ── codedon-api: workspaces ─────────────────────────────────────────────────────────
    fixtures.add(
        "CreateWorkspaceRequest",
        CreateWorkspaceRequest {
            path: absolute_path(),
            name: Some("project".to_string()),
            trust: true,
        },
    );
    fixtures.add(
        "WorkspaceListResponse",
        WorkspaceListResponse {
            workspaces: vec![workspace()],
        },
    );
    fixtures.add("WorkspaceResponse", WorkspaceResponse::new(workspace()));
    fixtures.add(
        "WorkspaceOpenResponse",
        WorkspaceOpenResponse {
            workspace: workspace(),
            opened_at: timestamp(),
        },
    );
    fixtures.add(
        "WorkspaceCloseResponse",
        WorkspaceCloseResponse {
            id: workspace_id(),
            closed_at: timestamp(),
        },
    );

    // ── codedon-api: files ──────────────────────────────────────────────────────────────
    fixtures.add(
        "FileListQuery",
        FileListQuery {
            workspace: workspace_id(),
            path: RootRelativePath::parse("src").expect("path"),
            max_entries: Some(200),
        },
    );
    fixtures.add(
        "FileListResponse",
        FileListResponse {
            workspace: workspace_id(),
            path: RootRelativePath::parse("src").expect("path"),
            entries: vec![entry(), FileEntry::directory(relative_path())],
            truncated: false,
        },
    );
    fixtures.add(
        "FileStatQuery",
        FileStatQuery {
            workspace: workspace_id(),
            path: relative_path(),
        },
    );
    fixtures.add(
        "FileStatResponse",
        FileStatResponse {
            workspace: workspace_id(),
            entry: entry(),
        },
    );
    fixtures.add(
        "FileReadQuery",
        FileReadQuery {
            workspace: workspace_id(),
            path: relative_path(),
            max_bytes: None,
        },
    );
    fixtures.add(
        "FileReadResponse",
        FileReadResponse {
            workspace: workspace_id(),
            entry: entry(),
            content: "fn main() {}\n".to_string(),
            truncated: false,
        },
    );
    fixtures.add(
        "FileWriteRequest",
        FileWriteRequest {
            workspace: workspace_id(),
            path: relative_path(),
            content: "fn main() {}\n".to_string(),
            base_digest: Some(digest()),
            create: false,
        },
    );
    fixtures.add(
        "FileWriteResponse",
        FileWriteResponse {
            entry: entry(),
            created: true,
            changed: true,
        },
    );
    fixtures.add(
        "FileRenameRequest",
        FileRenameRequest {
            workspace: workspace_id(),
            from: relative_path(),
            to: RootRelativePath::parse("src/lib.rs").expect("path"),
            overwrite: false,
        },
    );
    fixtures.add(
        "FileRenameResponse",
        FileRenameResponse {
            from: relative_path(),
            to: RootRelativePath::parse("src/lib.rs").expect("path"),
            entry: entry(),
        },
    );

    // ── codedon-api: documents (schema revision 4, scaffold step 7) ─────────────────────
    fixtures.add("DocumentMeta", document_meta());
    fixtures.add(
        "DocumentOpenQuery",
        DocumentOpenQuery {
            workspace: workspace_id(),
            path: relative_path(),
        },
    );
    fixtures.add(
        "DocumentOpenResponse",
        DocumentOpenResponse {
            workspace: workspace_id(),
            path: relative_path(),
            document_id: buffer_id(),
            entry: entry(),
            meta: document_meta(),
            content: "fn main() {}\n".to_string(),
            eol_map: "1:crlf".to_string(),
            line_separator: Some("\r\n".to_string()),
            truncated: false,
            revision: 1,
        },
    );
    fixtures.add(
        "DocumentSaveRequest",
        DocumentSaveRequest {
            document_id: buffer_id(),
            workspace: workspace_id(),
            path: relative_path(),
            revision: 1,
            text: "fn main() {}\n".to_string(),
            encoding: "utf-8".to_string(),
            bom: None,
            eol_map: "1:crlf".to_string(),
            base_digest: Some(digest()),
            create: false,
        },
    );
    fixtures.add(
        "DocumentSaveResponse",
        DocumentSaveResponse {
            entry: entry(),
            meta: document_meta(),
            eol_map: "1:crlf".to_string(),
            created: false,
            changed: true,
            revision: 2,
        },
    );
    fixtures.add("LineSpan", LineSpan { start: 4, end: 7 });
    fixtures.add("MergeRegion", merge_region());
    fixtures.add(
        "DocumentMergeRequest",
        DocumentMergeRequest {
            document_id: buffer_id(),
            workspace: workspace_id(),
            path: relative_path(),
            revision: 2,
            ours: "fn main() {}\n".to_string(),
        },
    );
    fixtures.add(
        "DocumentMergeResponse",
        DocumentMergeResponse {
            conflicted: false,
            conflict_count: 0,
            coarse: false,
            regions: vec![merge_region()],
            merged_text: Some("fn main() {}\n".to_string()),
            base_digest: digest(),
            theirs_digest: Some(digest()),
            budget_ms: 150,
            elapsed_ms: 2,
        },
    );
    fixtures.add(
        "DocumentCloseRequest",
        DocumentCloseRequest {
            document_id: buffer_id(),
        },
    );
    fixtures.add(
        "DocumentCloseResponse",
        DocumentCloseResponse {
            document_id: buffer_id(),
            closed: true,
        },
    );
    fixtures.add(
        "DocumentConvertRequest",
        DocumentConvertRequest {
            workspace: workspace_id(),
            path: relative_path(),
            encoding: "utf-8".to_string(),
            bom: Some("utf-8".to_string()),
            base_digest: Some(digest()),
        },
    );
    fixtures.add(
        "DocumentConvertResponse",
        DocumentConvertResponse {
            entry: entry(),
            meta: document_meta(),
            eol_map: "1:crlf".to_string(),
        },
    );
    fixtures.add(
        "DocumentWindowQuery",
        DocumentWindowQuery {
            workspace: workspace_id(),
            path: relative_path(),
            start_byte: Some(0),
        },
    );
    fixtures.add(
        "DocumentWindowResponse",
        DocumentWindowResponse {
            workspace: workspace_id(),
            path: relative_path(),
            start_byte: 0,
            next_byte: 131_072,
            eof: false,
            text: "line one\nline two\n".to_string(),
            start_line: Some(0),
            lines: 2,
            meta: DocumentMeta {
                tier: "t3".to_string(),
                writable: false,
                line_index_ready: false,
                tier_reasons: vec!["read_only_viewer".to_string()],
                ..document_meta()
            },
            entry: entry(),
            truncated: true,
        },
    );

    // ── codedon-api: events ─────────────────────────────────────────────────────────────
    fixtures.add("EventStreamQuery", EventStreamQuery::default());
    fixtures.add(
        "EventsReplayQuery",
        EventsReplayQuery {
            workspace: Some(workspace_id()),
            types: Some(vec![EventType::FileChanged, EventType::FileRenamed]),
            after: Some(event_id()),
            limit: Some(100),
        },
    );
    fixtures.add(
        "EventsReplayResponse",
        EventsReplayResponse {
            events: vec![file_changed_envelope()],
            next: Some(event_id()),
            has_more: true,
            dropped: 2,
            gap: None,
        },
    );
    fixtures.add(
        "EventsReplayResponseWithGap",
        EventsReplayResponse {
            events: Vec::new(),
            next: None,
            has_more: false,
            dropped: 0,
            gap: Some(gap),
        },
    );
    fixtures.add("SseEvent", SseEvent::from_envelope(file_changed_envelope()));

    // ── codedon-api: route table ────────────────────────────────────────────────────────
    fixtures.add_value(
        "Routes",
        serde_json::json!({
            "routes": codedon_api::ROUTES
                .iter()
                .map(codedon_api::Route::repr)
                .collect::<Vec<_>>(),
        }),
    );

    // ── codedon-model: index/lsp events (schema revision 5, scaffold step 8) ─────────────
    fixtures.add(
        "IndexEventPayload",
        codedon_model::IndexEventPayload {
            workspace: Some(workspace_id()),
            state: "progress".to_string(),
            files_indexed: 1200,
            files_total: 2000,
            bytes_indexed: Some(4_194_304),
            built_at: None,
            elapsed_ms: Some(850),
            detail: None,
        },
    );
    fixtures.add(
        "LspWireDiagnostic",
        codedon_model::LspWireDiagnostic {
            range: codedon_model::LspWireRange {
                start: codedon_model::LspWirePosition {
                    line: 6,
                    character: 10,
                },
                end: codedon_model::LspWirePosition {
                    line: 6,
                    character: 20,
                },
            },
            severity: Some(1),
            source: Some("rust-analyzer".to_string()),
            code: Some("unused_variable".to_string()),
            message: "unused variable `x`".to_string(),
        },
    );
    fixtures.add(
        "LspEventPayload",
        codedon_model::LspEventPayload {
            workspace: Some(workspace_id()),
            server: Some("rust-analyzer".to_string()),
            state: None,
            path: Some(relative_path()),
            document_version: Some(3),
            diagnostics: vec![codedon_model::LspWireDiagnostic {
                range: codedon_model::LspWireRange {
                    start: codedon_model::LspWirePosition {
                        line: 6,
                        character: 10,
                    },
                    end: codedon_model::LspWirePosition {
                        line: 6,
                        character: 11,
                    },
                },
                severity: Some(1),
                source: Some("rust-analyzer".to_string()),
                code: Some("unused_variable".to_string()),
                message: "unused variable `x`".to_string(),
            }],
            truncated: false,
            text: None,
        },
    );

    // ── codedon-api: index (schema revision 5) ──────────────────────────────────────────
    fixtures.add(
        "IndexStatusQuery",
        IndexStatusQuery {
            workspace: workspace_id(),
        },
    );
    fixtures.add(
        "IndexLimitView",
        IndexLimitView {
            max_files: 500_000,
            max_file_bytes: 2_097_152,
            max_total_bytes: 2_147_483_648,
        },
    );
    fixtures.add(
        "IndexStatusResponse",
        IndexStatusResponse {
            workspace: workspace_id(),
            state: "ready".to_string(),
            files_indexed: 1998,
            files_total: 2000,
            bytes_indexed: 33_700_000,
            built_at: Some(timestamp()),
            analyzer_version: "codedon-index/0.1.0;schema=1;tree-sitter=0.27.2;queries=8.1.0"
                .to_string(),
            limits: IndexLimitView {
                max_files: 500_000,
                max_file_bytes: 2_097_152,
                max_total_bytes: 2_147_483_648,
            },
        },
    );
    fixtures.add(
        "IndexRebuildRequest",
        IndexRebuildRequest {
            workspace: workspace_id(),
        },
    );
    fixtures.add(
        "IndexRebuildResponse",
        IndexRebuildResponse {
            workspace: workspace_id(),
            state: "building".to_string(),
            coalesced: false,
        },
    );
    fixtures.add(
        "ContentSearchRequest",
        ContentSearchRequest {
            workspace: workspace_id(),
            query: "parse_document".to_string(),
            mode: Some("all".to_string()),
            langs: Some(vec!["rust".to_string()]),
            path_glob: Some("src/**/*.rs".to_string()),
            case_sensitive: Some(false),
            limit_files: Some(20),
        },
    );
    fixtures.add(
        "SearchSnippet",
        SearchSnippet {
            line: 7,
            column_utf16: 11,
            ranges: vec![11, 24],
            preview: "pub fn parse_document(text: &str) -> usize {".to_string(),
        },
    );
    fixtures.add(
        "ContentSearchHit",
        ContentSearchHit {
            path: relative_path(),
            lang: "rust".to_string(),
            score: 1.25,
            matches: Some(2),
            snippets: vec![SearchSnippet {
                line: 7,
                column_utf16: 11,
                ranges: vec![11, 24],
                preview: "pub fn parse_document(text: &str) -> usize {".to_string(),
            }],
        },
    );
    fixtures.add(
        "ContentSearchResponse",
        ContentSearchResponse {
            hits: vec![ContentSearchHit {
                path: relative_path(),
                lang: "rust".to_string(),
                score: 1.25,
                matches: Some(2),
                snippets: vec![SearchSnippet {
                    line: 7,
                    column_utf16: 11,
                    ranges: vec![11, 24],
                    preview: "pub fn parse_document(text: &str) -> usize {".to_string(),
                }],
            }],
            truncated: false,
            total_hits: 1,
            duration_ms: 3,
        },
    );
    fixtures.add(
        "SymbolSearchQuery",
        SymbolSearchQuery {
            workspace: workspace_id(),
            q: "parse_document".to_string(),
            kinds: Some("function".to_string()),
            limit: Some(20),
        },
    );
    fixtures.add(
        "SymbolSearchHit",
        SymbolSearchHit {
            path: relative_path(),
            name: "parse_document".to_string(),
            kind: "function".to_string(),
            container: None,
            line: 7,
        },
    );
    fixtures.add(
        "SymbolSearchResponse",
        SymbolSearchResponse {
            hits: vec![SymbolSearchHit {
                path: relative_path(),
                name: "parse_document".to_string(),
                kind: "function".to_string(),
                container: None,
                line: 7,
            }],
            truncated: false,
            duration_ms: 2,
        },
    );
    fixtures.add(
        "PathSearchQuery",
        PathSearchQuery {
            workspace: workspace_id(),
            q: "handler".to_string(),
            limit: Some(200),
        },
    );
    fixtures.add(
        "PathCandidate",
        PathCandidate {
            path: relative_path(),
            lang: "rust".to_string(),
        },
    );
    fixtures.add(
        "PathSearchResponse",
        PathSearchResponse {
            candidates: vec![PathCandidate {
                path: relative_path(),
                lang: "rust".to_string(),
            }],
            truncated: false,
        },
    );

    // ── codedon-api: lsp (schema revision 5) ────────────────────────────────────────────
    fixtures.add(
        "LspServersQuery",
        LspServersQuery {
            workspace: workspace_id(),
            language: Some("rust".to_string()),
        },
    );
    fixtures.add(
        "LspServerEntryView",
        LspServerEntryView {
            id: "rust-analyzer".to_string(),
            languages: vec!["rust".to_string()],
            state: "ready".to_string(),
            version: Some("rust-analyzer 0.3.2000".to_string()),
            pid: Some(4242),
            install_hint: None,
            last_error: None,
            position_encoding: Some("utf-16".to_string()),
        },
    );
    fixtures.add(
        "LspServersResponse",
        LspServersResponse {
            servers: vec![LspServerEntryView {
                id: "rust-analyzer".to_string(),
                languages: vec!["rust".to_string()],
                state: "available".to_string(),
                version: Some("rust-analyzer 0.3.2000".to_string()),
                pid: None,
                install_hint: None,
                last_error: None,
                position_encoding: None,
            }],
        },
    );
    fixtures.add(
        "LspRestartResponse",
        LspRestartResponse {
            server: LspServerEntryView {
                id: "rust-analyzer".to_string(),
                languages: vec!["rust".to_string()],
                state: "starting".to_string(),
                version: None,
                pid: None,
                install_hint: None,
                last_error: None,
                position_encoding: None,
            },
        },
    );
    fixtures.add(
        "LspDidOpenRequest",
        LspDidOpenRequest {
            workspace: workspace_id(),
            path: relative_path(),
            language: "rust".to_string(),
            version: 1,
            text: "fn main() {}\n".to_string(),
        },
    );
    fixtures.add(
        "LspDidChangeRequest",
        LspDidChangeRequest {
            workspace: workspace_id(),
            path: relative_path(),
            version: 2,
            text: "fn main() { let x = 1; }\n".to_string(),
        },
    );
    fixtures.add(
        "LspDidCloseRequest",
        LspDidCloseRequest {
            workspace: workspace_id(),
            path: relative_path(),
        },
    );
    fixtures.add(
        "LspPosition",
        LspPosition {
            line: 7,
            character: 11,
        },
    );
    fixtures.add(
        "LspRange",
        LspRange {
            start: LspPosition {
                line: 7,
                character: 11,
            },
            end: LspPosition {
                line: 7,
                character: 24,
            },
        },
    );
    fixtures.add(
        "LspRequest",
        LspRequest {
            workspace: workspace_id(),
            path: relative_path(),
            method: "hover".to_string(),
            version: Some(3),
            position: Some(LspPosition {
                line: 7,
                character: 11,
            }),
            context: None,
            text: None,
        },
    );
    fixtures.add(
        "LspRequestResponse",
        LspRequestResponse {
            result: serde_json::json!({ "contents": { "kind": "plaintext", "value": "fn parse_document" } }),
            cancelled: false,
            duration_ms: 2,
        },
    );
    fixtures.add(
        "LspEditPreviewRequest",
        LspEditPreviewRequest {
            workspace: workspace_id(),
            action: "rename".to_string(),
            path: relative_path(),
            position: Some(LspPosition {
                line: 7,
                character: 11,
            }),
            new_name: Some("parse_text".to_string()),
            range: None,
            index: None,
            context: None,
        },
    );
    fixtures.add(
        "LspPlannedFileView",
        LspPlannedFileView {
            path: relative_path(),
            base_sha256: "0".repeat(64),
            edits: 2,
            changed: true,
        },
    );
    fixtures.add(
        "LspRefusedFileView",
        LspRefusedFileView {
            path: "file:///etc/passwd".to_string(),
            reason: "outside_root".to_string(),
        },
    );
    fixtures.add(
        "LspEditPlanView",
        LspEditPlanView {
            plan_id: "plan_0192f3c4-a5b6-7c8d-9e0f-a1b2c3d4e5f6".to_string(),
            title: "Rename `parse_document` to `parse_text`".to_string(),
            files: vec![LspPlannedFileView {
                path: relative_path(),
                base_sha256: "0".repeat(64),
                edits: 2,
                changed: true,
            }],
            total_bytes: 96,
            refused: vec![LspRefusedFileView {
                path: "file:///etc/passwd".to_string(),
                reason: "outside_root".to_string(),
            }],
        },
    );
    fixtures.add(
        "LspEditApplyRequest",
        LspEditApplyRequest {
            workspace: workspace_id(),
            plan_id: "plan_0192f3c4-a5b6-7c8d-9e0f-a1b2c3d4e5f6".to_string(),
        },
    );
    fixtures.add(
        "LspEditApplyResponse",
        LspEditApplyResponse {
            applied: vec![relative_path()],
            unchanged: Vec::new(),
        },
    );

    fixtures
}

/// The names the fixture registry must contain, in the order it adds them.
///
/// Kept explicit so deleting a case is a test failure rather than a quiet shrink of the
/// contract. Any new public wire type gets a line here **and** a golden file.
pub const EXPECTED_CASE_COUNT: usize = 117;
