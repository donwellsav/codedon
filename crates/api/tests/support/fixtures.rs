//! The contract golden fixtures: one canonical JSON instance per public wire type.
//!
//! Each [`Fixtures::add`] records both the canonical JSON (written to
//! `contract/v1/golden/<Name>.json` by the bless test) and a typed serde round-trip check used
//! by the contract test. Adding a public wire type means adding a line here and re-blessing;
//! that is the whole schema mechanism (see `contract/v1/README.md`).
//!
//! Deterministic values only: fixed ids, fixed timestamps, fixed paths. A fixture must never
//! use `mint()` or the current time, or the goldens would be unstable.

use std::collections::BTreeMap;

use serde::Serialize;
use serde::de::DeserializeOwned;

use codedon_api::{
    AgentAppliedLimits, AgentCancelResponse, AgentCheckpointFileView,
    AgentCheckpointPreviewResponse, AgentCheckpointUndoRequest, AgentCheckpointUndoResponse,
    AgentEventView, AgentEventsMeta, AgentEventsQuery, AgentEventsResponse,
    AgentHarnessCapabilities, AgentHarnessView, AgentHarnessesResponse, AgentIsolation,
    AgentLimitsResponse, AgentPermissionAnswerRequest, AgentPermissionDecision,
    AgentPermissionOptionView, AgentPermissionView, AgentPermissionsResponse,
    AgentPlanApproveRequest, AgentPlanResponse, AgentPlanStartRequest, AgentPlanStartResponse,
    AgentPlanStateView, AgentPlanStepInput, AgentPlanStepView, AgentPlanView,
    AgentPlanWriteRequest, AgentPolicyLimits, AgentPolicyReplayItem, AgentPolicyReplayRequest,
    AgentPolicyReplayResponse, AgentProbeResponse, AgentProbeRow, AgentPromptRequest,
    AgentPromptResponse, AgentQueueClearResponse, AgentQueueEditRequest, AgentQueueEditResponse,
    AgentQueueItemView, AgentQueueRemoveResponse, AgentQueueReorderRequest, AgentQueueResponse,
    AgentQueueRetryResponse, AgentQueueView, AgentResumeMode, AgentResumeRequest,
    AgentSandboxCapabilities, AgentSessionResponse, AgentSessionView, AgentSessionsResponse,
    AgentStageResponse, AgentStartRequest, AgentTierView, AgentTiersResponse,
    AgentTurnEvidenceResponse, AgentTurnEvidenceView, AgentTurnPermissionView, AgentTurnPlanView,
    AgentTurnToolCallView, AgentTurnView, ApiErrorBody, AttentionDismissRequest,
    AttentionDismissResponse, AttentionItemView, AttentionResponse, ContentSearchHit,
    ContentSearchRequest, ContentSearchResponse, ContractInfo, CreateWorkspaceRequest,
    DapBreakpointView, DapCapabilitiesView, DapSessionView, DocumentCloseRequest,
    DocumentCloseResponse, DocumentConvertRequest, DocumentConvertResponse, DocumentMergeRequest,
    DocumentMergeResponse, DocumentMeta, DocumentOpenQuery, DocumentOpenResponse,
    DocumentSaveRequest, DocumentSaveResponse, DocumentWindowQuery, DocumentWindowResponse,
    EgressEntryView, EgressLedgerQuery, EgressLedgerResponse, EgressMode, EgressModeRequest,
    EgressStatusResponse, EngineInfo, EngineState, ErrorCode, EventStreamQuery, EventsReplayQuery,
    EventsReplayResponse, FileListQuery, FileListResponse, FileReadQuery, FileReadResponse,
    FileRenameRequest, FileRenameResponse, FileStatQuery, FileStatResponse, FileWriteRequest,
    FileWriteResponse, HealthResponse, IndexLimitView, IndexRebuildRequest, IndexRebuildResponse,
    IndexStatusQuery, IndexStatusResponse, LibraryAttributionResponse, LibraryAttributionRow,
    LibraryBuildInfo, LibraryBundlePickView, LibraryBundleView, LibraryBundlesResponse,
    LibraryClaimView, LibraryClaimsResponse, LibraryClosureMember, LibraryContextQuery,
    LibraryContextResponse, LibraryCopiedFile, LibraryCopyRequest, LibraryCopyResponse,
    LibraryCounts, LibraryEntryCounts, LibraryEntryRow, LibraryEvidencePick, LibraryEvidenceQuery,
    LibraryEvidenceResponse, LibraryEvidenceSummary, LibraryFacet, LibraryFacets, LibraryFileQuery,
    LibraryFileResponse, LibraryFormatRow, LibraryFormatsCounts, LibraryFormatsQuery,
    LibraryFormatsResponse, LibraryFriction, LibraryLicenceBundleRequest,
    LibraryLicenceBundleResponse, LibraryLicenceCount, LibraryLicenceDecision,
    LibraryLicenceSummary, LibraryLicenseEvidence, LibraryLicenseFile, LibraryLimitation,
    LibraryLimitations, LibraryNoAssertionRow, LibraryPayloadSummary, LibraryPlanBundle,
    LibraryPlanQuery, LibraryPlanResponse, LibraryPublicEntry, LibraryRecordResponse,
    LibraryReportResponse, LibraryReportStatus, LibraryRisk, LibrarySearchQuery,
    LibrarySearchResponse, LibrarySource, LibraryStatusResponse, LibraryVerifyRequest,
    LibraryVerifyResponse, LibraryVerifySummary, LineSpan, LspDidChangeRequest, LspDidCloseRequest,
    LspDidOpenRequest, LspEditApplyRequest, LspEditApplyResponse, LspEditPlanView,
    LspEditPreviewRequest, LspPlannedFileView, LspPosition, LspRange, LspRefusedFileView,
    LspRequest, LspRequestResponse, LspRestartResponse, LspServerEntryView, LspServersQuery,
    LspServersResponse, McpEra, McpStatusResponse, McpToolListDigest, McpVerifyResponse,
    MergeRegion, PathCandidate, PathSearchQuery, PathSearchResponse, ReceiptAcceptanceView,
    ReceiptAttachRequest, ReceiptAttachResponse, ReceiptAttachmentRecordView,
    ReceiptAttachmentView, ReceiptAttachmentsResponse, ReceiptCheckRequest, ReceiptCheckResultView,
    ReceiptClaimRequest, ReceiptCollectRequest, ReceiptCollectResponse, ReceiptCounts,
    ReceiptCoverageView, ReceiptCreateRequest, ReceiptDeleteResponse, ReceiptDocumentView,
    ReceiptDriftView, ReceiptExportRequest, ReceiptExportResponse, ReceiptKeyGenerateRequest,
    ReceiptKeyResponse, ReceiptKeyTrustRequest, ReceiptKeyView, ReceiptKeysResponse,
    ReceiptListQuery, ReceiptListResponse, ReceiptNotesActionResponse, ReceiptNotesQuery,
    ReceiptNotesStatusResponse, ReceiptRecheckRequest, ReceiptRecheckResponse,
    ReceiptRecheckSummary, ReceiptRecheckView, ReceiptSignRequest, ReceiptSignResponse,
    ReceiptSigningView, ReceiptSummary, ReceiptVerifyRequest, ReceiptVerifyResponse,
    RecentFileView, RecentFilesQuery, RecentFilesResponse, SearchSnippet, ShutdownResponse,
    SseEvent, SymbolSearchHit, SymbolSearchQuery, SymbolSearchResponse, TerminalCloseQuery,
    TerminalCloseResponse, TerminalCreateRequest, TerminalCreatedView, TerminalFocusResponse,
    TerminalKind, TerminalListQuery, TerminalListResponse, TerminalReadQuery, TerminalReadResponse,
    TerminalRenameRequest, TerminalRenameResponse, TerminalResizeRequest, TerminalResizeResponse,
    TerminalSendRequest, TerminalSendResponse, TerminalSessionView, TerminalSplitDirection,
    TerminalSplitRequest, TerminalTranscriptResponse, TerminalWaitFor, TerminalWaitRequest,
    TerminalWaitResponse, VerificationAttachRequest, VerificationCheckRequest,
    VerificationCheckView, VerificationListQuery, VerificationListResponse, VerificationPathView,
    VerificationRequest, VerificationResponse, VerificationView, WorkspaceCloseResponse,
    WorkspaceListResponse, WorkspaceOpenResponse, WorkspaceResponse,
};
use codedon_api::{
    AgentLimitsView, BuildInfoView, CONTRACT_VERSION, CapabilitiesView, CapabilityFeaturesView,
    ConnectAuthView, ConnectContractView, ConnectMcpView, ConnectResponse, ConnectTransportView,
    DesktopConnectionView, EngineDetailResponse, EngineJobLimitsView, EngineLimitsView,
    EventLimitsView, HelpIndexQuery, HelpIndexResponse, HelpTopicResponse, HelpTopicSummaryView,
    LoopbackView, OverviewCountsView, OverviewResponse, RequestLimitsView, SCHEMA_REVISION,
    ScopeQuery, StatusResponse, WatchGapCountersView, WatchResponse, WatchRootView,
    WatchScriptableView, WatchStreamView, WatchSubscriptionView, WorkspaceCountsView,
    WorkspaceLimitsView,
};
use codedon_api::{
    FileDeleteRequest, FileDeleteResponse, FileFindHit, FileFindQuery, FileFindResponse,
    FileMkdirRequest, FileMkdirResponse, FileRenameBatchItem, FileRenameBatchRequest,
    FileRenameBatchResponse, FileRenameBatchRow, FileReplaceFileView, FileReplaceMatchView,
    FileReplaceRequest, FileReplaceResponse, FileReplaceSkipView,
};
use codedon_api::{
    LspCodeLensCommandView, LspCodeLensView, LspCodeLensesRequest, LspCodeLensesResponse,
    LspConfigDetectRequest, LspConfigImportRequest, LspConfigImportResponse, LspConfigResponse,
    LspConfigServerView, LspConfigUpdateRequest, LspDebugLensOutcomeView, LspDebugLensPlanView,
    LspDebugLensStartRequest, LspDebugLensStartResponse, LspDebugLensStatusResponse,
    LspExecuteCommandRequest, LspExecuteCommandResponse, LspImportSkipView, LspInlayHintView,
    LspInlayHintsRequest, LspInlayHintsResponse, LspPullDiagnosticView, LspPullDiagnosticsRequest,
    LspPullDiagnosticsResponse, LspSemanticTokenView, LspSemanticTokensRequest,
    LspSemanticTokensResponse, LspServerConfigChange, LspWorkspaceConfigView,
    LspWorkspaceSymbolView, LspWorkspaceSymbolsRequest, LspWorkspaceSymbolsResponse,
};
use codedon_model::{
    AbsolutePath, AgentEventPayload, AgentPolicy, AgentSessionState, BufferId,
    DapBreakpointEntryPayload, DapBreakpointsChangedEventPayload, DapContinuedEventPayload,
    DapExitedEventPayload, DapOutputEventPayload, DapSessionId, DapStoppedEventPayload,
    DapTerminalEventPayload, DapTerminatedEventPayload, DapThreadSummary,
    DapThreadsChangedEventPayload, DiffLine, DiffLineKind, EventEnvelope, EventId, EventPayload,
    EventType, FileDiff, FileDigest, FileEntry, FileEventPayload, FileKind, FileMeta, FileUri,
    GapReason, Hunk, JobEventPayload, JobId, JobPhase, PathStyle, QueuePhase, QueueState,
    ReceiptId, ReceiptRef, ReceiptVerdict, RootRelativePath, SandboxTier, SessionId, SseGap,
    TermSessionId, Timestamp, TurnStopReason, Workspace, WorkspaceEventPayload, WorkspaceId,
    WorkspaceRoot,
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
        version: "0.1.1".to_string(),
        pid: Some(4242),
        started_at: timestamp(),
        uptime_ms: 1_500,
    }
}

// ── the fixture set ─────────────────────────────────────────────────────────────────────────

fn library_source() -> LibrarySource {
    LibrarySource {
        repo: "craft-libs".to_string(),
        commit: "2c81ed850319ef3504ce56d82379b346522af18e".to_string(),
        paths: vec!["crates/aaf".to_string()],
        url: Some(
            "https://github.com/storytold/craft-libs/tree/2c81ed850319ef3504ce56d82379b346522af18e/crates/aaf"
                .to_string(),
        ),
    }
}

fn library_build() -> LibraryBuildInfo {
    LibraryBuildInfo {
        status: "pass".to_string(),
        checked_at: Some("2026-11-25T07:18:09+00:00".to_string()),
        rc: Some(0),
    }
}

fn library_closure() -> LibraryClosureMember {
    LibraryClosureMember {
        package: "craft-audio".to_string(),
        id: Some("craft-audio".to_string()),
        title: Some("Audio primitives".to_string()),
        kind: Some("crate".to_string()),
        build: Some("pass".to_string()),
        resolved: true,
    }
}

fn library_license_file() -> LibraryLicenseFile {
    LibraryLicenseFile {
        path: "LICENSE-MIT".to_string(),
        sha256: DIGEST.to_string(),
        spdx: "MIT".to_string(),
    }
}

fn library_public_entry() -> LibraryPublicEntry {
    LibraryPublicEntry {
        id: "craft-aaf".to_string(),
        kind: "crate".to_string(),
        package: Some("craft-aaf".to_string()),
        dir: Some("crates/aaf".to_string()),
        category: "parsers".to_string(),
        title: "AAF and OMF interchange".to_string(),
        summary: "Clean-room AAF/OMF readers and writers.".to_string(),
        tags: vec!["aaf".to_string(), "omf".to_string()],
        highlight: true,
        language: Some("Rust".to_string()),
        entry_file: Some("src/lib.rs".to_string()),
        closure: vec!["craft-audio".to_string()],
        deps: vec!["thiserror".to_string()],
        license: "MIT OR Apache-2.0".to_string(),
        source: library_source(),
        notes: "A demo record.".to_string(),
        lines: 5_879,
        tests: 44,
        file_count: 20,
        bytes: 276_321,
        scrap_path: "scraps/crate/craft-aaf".to_string(),
        build: library_build(),
    }
}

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
        "JobHealth",
        codedon_api::JobHealth {
            running: 1,
            queued: 2,
            running_checks: 1,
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
            })
            .with_jobs(codedon_api::JobHealth {
                running: 1,
                queued: 0,
                running_checks: 1,
            }),
    );
    // ── codedon-api: lifecycle (added in scaffold step 3, schema revision 2) ─────────────
    fixtures.add("ShutdownResponse", ShutdownResponse::accepted());

    // ── codedon-api: engine observability (schema revision 25) ──────────────────────────
    fixtures.add(
        "ScopeQuery",
        ScopeQuery {
            workspace: Some(workspace_id().as_str().to_string()),
        },
    );
    fixtures.add(
        "WorkspaceCountsView",
        WorkspaceCountsView {
            registered: 2,
            open: 1,
            max_registered: 64,
            max_open: 8,
        },
    );
    fixtures.add(
        "CapabilityFeaturesView",
        CapabilityFeaturesView {
            events: true,
            workspaces: true,
            files: true,
            search: true,
            git: true,
            lsp: true,
            agents: true,
            receipts: true,
            jobs: true,
            workflows: true,
            stages: true,
            debug: true,
            terminal: true,
            computer: true,
            mcp: true,
            projects: true,
            library: true,
            help: true,
        },
    );
    fixtures.add(
        "CapabilitiesView",
        CapabilitiesView {
            routes: 319,
            families: vec![
                "agents".to_string(),
                "computer".to_string(),
                "connect".to_string(),
                "events".to_string(),
                "files".to_string(),
                "git".to_string(),
                "health".to_string(),
                "help".to_string(),
                "jobs".to_string(),
                "library".to_string(),
                "lsp".to_string(),
                "mcp".to_string(),
                "overview".to_string(),
                "projects".to_string(),
                "receipts".to_string(),
                "search".to_string(),
                "shutdown".to_string(),
                "stages".to_string(),
                "status".to_string(),
                "terminal".to_string(),
                "watch".to_string(),
                "workflows".to_string(),
                "workspaces".to_string(),
            ],
            features: CapabilityFeaturesView {
                events: true,
                workspaces: true,
                files: true,
                search: true,
                git: true,
                lsp: true,
                agents: true,
                receipts: true,
                jobs: true,
                workflows: true,
                stages: true,
                debug: true,
                terminal: true,
                computer: true,
                mcp: true,
                projects: true,
                library: true,
                help: true,
            },
        },
    );
    fixtures.add(
        "StatusResponse",
        StatusResponse {
            ok: true,
            state: EngineState::Ready,
            contract: ContractInfo::current(),
            engine: engine_info(),
            workspace: Some(workspace()),
            workspaces: Some(WorkspaceCountsView {
                registered: 2,
                open: 1,
                max_registered: 64,
                max_open: 8,
            }),
            capabilities: CapabilitiesView {
                routes: 319,
                families: vec!["health".to_string(), "help".to_string()],
                features: CapabilityFeaturesView {
                    events: true,
                    workspaces: true,
                    files: true,
                    search: true,
                    git: true,
                    lsp: true,
                    agents: true,
                    receipts: true,
                    jobs: true,
                    workflows: true,
                    stages: true,
                    debug: true,
                    terminal: true,
                    computer: true,
                    mcp: true,
                    projects: true,
                    library: true,
                    help: true,
                },
            },
        },
    );
    fixtures.add(
        "BuildInfoView",
        BuildInfoView {
            package: "codedond".to_string(),
            profile: "release".to_string(),
            target_os: "windows".to_string(),
            target_arch: "x86_64".to_string(),
            commit: Some("5ffc4b0".to_string()),
        },
    );
    fixtures.add(
        "RequestLimitsView",
        RequestLimitsView {
            body_bytes: 16_777_216,
            write_body_bytes: 4_194_304,
            document_body_bytes: 100_663_296,
            body_deadline_ms: 30_000,
        },
    );
    fixtures.add(
        "WorkspaceLimitsView",
        WorkspaceLimitsView {
            max_registered: 64,
            max_open: 8,
            fs_write_bytes: 1_048_576,
            fs_read_default_bytes: 1_048_576,
            fs_read_max_bytes: 4_194_304,
            fs_list_default_entries: 1_000,
            fs_list_max_entries: 5_000,
        },
    );
    fixtures.add(
        "EngineJobLimitsView",
        EngineJobLimitsView {
            max_running: 4,
            max_running_checks: 2,
            max_page: 500,
            log_cap_bytes: 500_000,
            retention_rows: 200,
            task_timeout_s: 1_800,
            check_timeout_s: 600,
        },
    );
    fixtures.add(
        "AgentLimitsView",
        AgentLimitsView {
            sessions_per_workspace: 4,
            turn_clock_s: 1_800,
            pending_permission_deadline_s: 600,
            queue_max: 50,
            queued_chars_max: 32_000,
            direct_chars_max: 100_000,
            stage_max_files: 50_000,
            stage_max_bytes: 209_715_200,
        },
    );
    fixtures.add(
        "EventLimitsView",
        EventLimitsView {
            ring_entries: 4_096,
            ring_bytes: 33_554_432,
            max_frame_bytes: 65_536,
            max_subscribers: 8,
        },
    );
    fixtures.add(
        "EngineLimitsView",
        EngineLimitsView {
            request: RequestLimitsView {
                body_bytes: 16_777_216,
                write_body_bytes: 4_194_304,
                document_body_bytes: 100_663_296,
                body_deadline_ms: 30_000,
            },
            workspace: WorkspaceLimitsView {
                max_registered: 64,
                max_open: 8,
                fs_write_bytes: 1_048_576,
                fs_read_default_bytes: 1_048_576,
                fs_read_max_bytes: 4_194_304,
                fs_list_default_entries: 1_000,
                fs_list_max_entries: 5_000,
            },
            jobs: EngineJobLimitsView {
                max_running: 4,
                max_running_checks: 2,
                max_page: 500,
                log_cap_bytes: 500_000,
                retention_rows: 200,
                task_timeout_s: 1_800,
                check_timeout_s: 600,
            },
            agents: AgentLimitsView {
                sessions_per_workspace: 4,
                turn_clock_s: 1_800,
                pending_permission_deadline_s: 600,
                queue_max: 50,
                queued_chars_max: 32_000,
                direct_chars_max: 100_000,
                stage_max_files: 50_000,
                stage_max_bytes: 209_715_200,
            },
            events: EventLimitsView {
                ring_entries: 4_096,
                ring_bytes: 33_554_432,
                max_frame_bytes: 65_536,
                max_subscribers: 8,
            },
        },
    );
    fixtures.add(
        "EngineDetailResponse",
        EngineDetailResponse {
            ok: true,
            state: EngineState::Ready,
            contract: ContractInfo::current(),
            version: "0.1.1".to_string(),
            build: BuildInfoView {
                package: "codedond".to_string(),
                profile: "release".to_string(),
                target_os: "windows".to_string(),
                target_arch: "x86_64".to_string(),
                commit: Some("5ffc4b0".to_string()),
            },
            data_dir: data_dir(),
            pid: Some(4242),
            started_at: timestamp(),
            uptime_ms: 1_500,
            limits: EngineLimitsView {
                request: RequestLimitsView {
                    body_bytes: 16_777_216,
                    write_body_bytes: 4_194_304,
                    document_body_bytes: 100_663_296,
                    body_deadline_ms: 30_000,
                },
                workspace: WorkspaceLimitsView {
                    max_registered: 64,
                    max_open: 8,
                    fs_write_bytes: 1_048_576,
                    fs_read_default_bytes: 1_048_576,
                    fs_read_max_bytes: 4_194_304,
                    fs_list_default_entries: 1_000,
                    fs_list_max_entries: 5_000,
                },
                jobs: EngineJobLimitsView {
                    max_running: 4,
                    max_running_checks: 2,
                    max_page: 500,
                    log_cap_bytes: 500_000,
                    retention_rows: 200,
                    task_timeout_s: 1_800,
                    check_timeout_s: 600,
                },
                agents: AgentLimitsView {
                    sessions_per_workspace: 4,
                    turn_clock_s: 1_800,
                    pending_permission_deadline_s: 600,
                    queue_max: 50,
                    queued_chars_max: 32_000,
                    direct_chars_max: 100_000,
                    stage_max_files: 50_000,
                    stage_max_bytes: 209_715_200,
                },
                events: EventLimitsView {
                    ring_entries: 4_096,
                    ring_bytes: 33_554_432,
                    max_frame_bytes: 65_536,
                    max_subscribers: 8,
                },
            },
        },
    );
    fixtures.add(
        "OverviewCountsView",
        OverviewCountsView {
            workspaces: Some(2),
            projects: Some(1),
            jobs: Some(3),
            receipts: Some(0),
            library_entries: None,
        },
    );
    fixtures.add(
        "OverviewResponse",
        OverviewResponse {
            ok: true,
            workspace: None,
            counts: OverviewCountsView {
                workspaces: Some(2),
                projects: Some(1),
                jobs: Some(3),
                receipts: Some(0),
                library_entries: None,
            },
            notes: vec!["library_entries: the library root is not configured".to_string()],
        },
    );
    fixtures.add(
        "LoopbackView",
        LoopbackView {
            host: "127.0.0.1".to_string(),
            port: 53535,
            scheme: "http".to_string(),
            url: "http://127.0.0.1:53535".to_string(),
            loopback_only: true,
        },
    );
    fixtures.add(
        "ConnectAuthView",
        ConnectAuthView {
            required: true,
            scheme: "bearer".to_string(),
            header: "authorization".to_string(),
            token_exposed: false,
            token_rotates_per_start: true,
        },
    );
    fixtures.add(
        "ConnectContractView",
        ConnectContractView {
            version: CONTRACT_VERSION.to_string(),
            schema_revision: SCHEMA_REVISION,
            header: codedon_api::CONTRACT_HEADER.to_string(),
        },
    );
    fixtures.add(
        "ConnectTransportView",
        ConnectTransportView {
            protocol: "HTTP/1.1".to_string(),
            content_type: "application/json".to_string(),
            events_path: "/v1/events".to_string(),
            replay_path: "/v1/events/replay".to_string(),
        },
    );
    fixtures.add(
        "ConnectMcpView",
        ConnectMcpView {
            http_endpoint: "http://127.0.0.1:53535/v1/mcp".to_string(),
            status_path: "/v1/mcp".to_string(),
            auth_required: true,
            tools: 62,
            resources: 7,
            templates: 7,
            tool_digest: "fnv1a128:00000000000000000000000000000000".to_string(),
        },
    );
    fixtures.add(
        "DesktopConnectionView",
        DesktopConnectionView {
            shell: "codedon".to_string(),
            bridge: "tauri".to_string(),
            data_dir: data_dir(),
            record_file: "engine.json".to_string(),
            token_file: "engine.token".to_string(),
            daemon: true,
        },
    );
    fixtures.add(
        "ConnectResponse",
        ConnectResponse {
            ok: true,
            loopback: LoopbackView {
                host: "127.0.0.1".to_string(),
                port: 53535,
                scheme: "http".to_string(),
                url: "http://127.0.0.1:53535".to_string(),
                loopback_only: true,
            },
            auth: ConnectAuthView {
                required: true,
                scheme: "bearer".to_string(),
                header: "authorization".to_string(),
                token_exposed: false,
                token_rotates_per_start: true,
            },
            contract: ConnectContractView {
                version: CONTRACT_VERSION.to_string(),
                schema_revision: SCHEMA_REVISION,
                header: codedon_api::CONTRACT_HEADER.to_string(),
            },
            transport: ConnectTransportView {
                protocol: "HTTP/1.1".to_string(),
                content_type: "application/json".to_string(),
                events_path: "/v1/events".to_string(),
                replay_path: "/v1/events/replay".to_string(),
            },
            mcp: ConnectMcpView {
                http_endpoint: "http://127.0.0.1:53535/v1/mcp".to_string(),
                status_path: "/v1/mcp".to_string(),
                auth_required: true,
                tools: 62,
                resources: 7,
                templates: 7,
                tool_digest: "fnv1a128:00000000000000000000000000000000".to_string(),
            },
            desktop: DesktopConnectionView {
                shell: "codedon".to_string(),
                bridge: "tauri".to_string(),
                data_dir: data_dir(),
                record_file: "engine.json".to_string(),
                token_file: "engine.token".to_string(),
                daemon: true,
            },
        },
    );
    fixtures.add(
        "WatchRootView",
        WatchRootView {
            workspace: workspace_id().as_str().to_string(),
            root: "C:/work/project".to_string(),
            backend: "native".to_string(),
            status: "active".to_string(),
            reason: None,
            snapshot_entries: 42,
        },
    );
    fixtures.add(
        "WatchGapCountersView",
        WatchGapCountersView {
            rescan_gaps: 1,
            overflow_gaps: 0,
            dropped_batches: 2,
            rescans: 3,
        },
    );
    fixtures.add(
        "WatchStreamView",
        WatchStreamView {
            subscribers: 1,
            max_subscribers: 8,
            ring_entries: 12,
            ring_bytes: 4_096,
            newest_seq: 12,
            evicted: 0,
        },
    );
    fixtures.add(
        "WatchSubscriptionView",
        WatchSubscriptionView {
            supported: false,
            mechanism: "GET /v1/events (SSE) plus GET /v1/events/replay".to_string(),
            note: "the SSE stream is the subscription mechanism".to_string(),
        },
    );
    fixtures.add(
        "WatchScriptableView",
        WatchScriptableView {
            start: false,
            stop: false,
            events: false,
            list: false,
            note: "the old watch family is replaced by /v1/events".to_string(),
        },
    );
    fixtures.add(
        "WatchResponse",
        WatchResponse {
            ok: true,
            available: true,
            detail: None,
            roots: Some(vec![WatchRootView {
                workspace: workspace_id().as_str().to_string(),
                root: "C:/work/project".to_string(),
                backend: "native".to_string(),
                status: "active".to_string(),
                reason: None,
                snapshot_entries: 42,
            }]),
            gaps: Some(WatchGapCountersView {
                rescan_gaps: 1,
                overflow_gaps: 0,
                dropped_batches: 2,
                rescans: 3,
            }),
            stream: Some(WatchStreamView {
                subscribers: 1,
                max_subscribers: 8,
                ring_entries: 12,
                ring_bytes: 4_096,
                newest_seq: 12,
                evicted: 0,
            }),
            subscriptions: WatchSubscriptionView {
                supported: false,
                mechanism: "GET /v1/events (SSE) plus GET /v1/events/replay".to_string(),
                note: "the SSE stream is the subscription mechanism".to_string(),
            },
            scriptable: WatchScriptableView {
                start: false,
                stop: false,
                events: false,
                list: false,
                note: "the old watch family is replaced by /v1/events".to_string(),
            },
        },
    );

    // ── codedon-api: offline help (schema revision 25) ──────────────────────────────────
    fixtures.add(
        "HelpIndexQuery",
        HelpIndexQuery {
            q: Some("agent".to_string()),
        },
    );
    fixtures.add(
        "HelpTopicSummaryView",
        HelpTopicSummaryView {
            id: "keyboard".to_string(),
            title: "Keyboard".to_string(),
            summary: "The command, keybinding and palette model.".to_string(),
            tags: vec!["keys".to_string(), "palette".to_string()],
            body_bytes: 4_096,
        },
    );
    fixtures.add(
        "HelpIndexResponse",
        HelpIndexResponse {
            ok: true,
            query: Some("agent".to_string()),
            count: 1,
            topics: vec![HelpTopicSummaryView {
                id: "agents".to_string(),
                title: "Agents".to_string(),
                summary: "ACP sessions, the prompt queue, permissions, review and staging."
                    .to_string(),
                tags: vec!["agents".to_string(), "acp".to_string()],
                body_bytes: 5_120,
            }],
        },
    );
    fixtures.add(
        "HelpTopicResponse",
        HelpTopicResponse {
            ok: true,
            topic: HelpTopicSummaryView {
                id: "keyboard".to_string(),
                title: "Keyboard".to_string(),
                summary: "The command, keybinding and palette model.".to_string(),
                tags: vec!["keys".to_string(), "palette".to_string()],
                body_bytes: 4_096,
            },
            body: "# Keyboard\n\nThe command model.\n".to_string(),
            source: "docs/help/keyboard.md".to_string(),
        },
    );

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

    // ── phase B8.3/B8.4: file operations (schema revision 16) ─────────────────────────────
    fixtures.add(
        "FileMkdirRequest",
        FileMkdirRequest {
            workspace: workspace_id(),
            path: RootRelativePath::parse("docs").expect("path"),
            parents: true,
        },
    );
    fixtures.add(
        "FileMkdirResponse",
        FileMkdirResponse {
            entry: FileEntry::directory(RootRelativePath::parse("docs").expect("path")),
        },
    );
    fixtures.add(
        "FileDeleteRequest",
        FileDeleteRequest {
            workspace: workspace_id(),
            path: relative_path(),
            recursive: false,
        },
    );
    fixtures.add(
        "FileDeleteResponse",
        FileDeleteResponse {
            path: relative_path(),
            kind: FileKind::File,
        },
    );
    let replace_match = FileReplaceMatchView {
        line: 7,
        column: 11,
        text: "pub fn parse_document() {}".to_string(),
    };
    fixtures.add(
        "FileReplaceRequest",
        FileReplaceRequest {
            workspace: workspace_id(),
            path: Some(relative_path()),
            find: "parse_document".to_string(),
            replace: "parse_file".to_string(),
            case_sensitive: false,
            regex: false,
            include: None,
            dry_run: true,
            max_files: Some(200),
            max_matches_per_file: None,
        },
    );
    fixtures.add("FileReplaceMatchView", replace_match.clone());
    fixtures.add(
        "FileReplaceFileView",
        FileReplaceFileView {
            path: relative_path(),
            matches: 1,
            changed: true,
            digest_before: Some(digest()),
            digest_after: None,
            preview: vec![replace_match],
        },
    );
    fixtures.add(
        "FileReplaceSkipView",
        FileReplaceSkipView {
            path: RootRelativePath::parse("assets/logo.png").expect("path"),
            reason: "binary".to_string(),
        },
    );
    fixtures.add(
        "FileReplaceResponse",
        FileReplaceResponse {
            files: vec![FileReplaceFileView {
                path: relative_path(),
                matches: 1,
                changed: true,
                digest_before: Some(digest()),
                digest_after: None,
                preview: Vec::new(),
            }],
            skipped: vec![FileReplaceSkipView {
                path: RootRelativePath::parse("assets/logo.png").expect("path"),
                reason: "binary".to_string(),
            }],
            total_matches: 1,
            files_changed: 1,
            dry_run: true,
            truncated: false,
        },
    );
    let batch_row = FileRenameBatchRow {
        from: "draft.md".to_string(),
        to: "final.md".to_string(),
        status: "ok".to_string(),
        message: None,
    };
    fixtures.add(
        "FileRenameBatchItem",
        FileRenameBatchItem {
            from: "draft.md".to_string(),
            to: "final.md".to_string(),
        },
    );
    fixtures.add(
        "FileRenameBatchRequest",
        FileRenameBatchRequest {
            workspace: workspace_id(),
            dir: RootRelativePath::parse("docs").expect("path"),
            items: vec![FileRenameBatchItem {
                from: "draft.md".to_string(),
                to: "final.md".to_string(),
            }],
            dry_run: true,
            confirm: false,
        },
    );
    fixtures.add("FileRenameBatchRow", batch_row.clone());
    fixtures.add(
        "FileRenameBatchResponse",
        FileRenameBatchResponse {
            dir: RootRelativePath::parse("docs").expect("path"),
            rows: vec![batch_row],
            renamable: 1,
            errors: 0,
            dry_run: true,
            applied: false,
        },
    );
    fixtures.add(
        "FileFindQuery",
        FileFindQuery {
            workspace: workspace_id(),
            q: "main".to_string(),
            limit: Some(20),
        },
    );
    fixtures.add(
        "FileFindHit",
        FileFindHit {
            path: relative_path(),
            kind: FileKind::File,
            name: "main.rs".to_string(),
        },
    );
    fixtures.add(
        "FileFindResponse",
        FileFindResponse {
            hits: vec![FileFindHit {
                path: relative_path(),
                kind: FileKind::File,
                name: "main.rs".to_string(),
            }],
            truncated: false,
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
            analyzer_version: "codedon-index/0.1.1;schema=1;tree-sitter=0.27.2;queries=8.1.0"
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
            exclude_glob: Some("target/**".to_string()),
            regex: Some(false),
            context_lines: Some(1),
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
            context_before: vec!["use crate::parser;".to_string()],
            context_after: vec!["    text.len()".to_string()],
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
                context_before: vec!["use crate::parser;".to_string()],
                context_after: vec!["    text.len()".to_string()],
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
                    context_before: vec!["use crate::parser;".to_string()],
                    context_after: vec!["    text.len()".to_string()],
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
            exclude_glob: Some("target/**".to_string()),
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
    // Phase B6 (schema revision 13): the recent-files read feed.
    fixtures.add(
        "RecentFilesQuery",
        RecentFilesQuery {
            workspace: workspace_id(),
            limit: Some(20),
        },
    );
    fixtures.add(
        "RecentFileView",
        RecentFileView {
            path: relative_path(),
            opened_at: timestamp(),
        },
    );
    fixtures.add(
        "RecentFilesResponse",
        RecentFilesResponse {
            workspace: workspace_id(),
            files: vec![RecentFileView {
                path: relative_path(),
                opened_at: timestamp(),
            }],
            stale: 1,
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
            range: None,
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

    // ── phase B8.5 follow-up: LSP depth (schema revision 19, additive) ──────────────────────
    fixtures.add(
        "LspWorkspaceSymbolsRequest",
        LspWorkspaceSymbolsRequest {
            workspace: workspace_id(),
            query: "parse_document".to_string(),
            language: Some("rust".to_string()),
            limit: Some(50),
        },
    );
    fixtures.add(
        "LspWorkspaceSymbolView",
        LspWorkspaceSymbolView {
            name: "parse_document".to_string(),
            kind: 12,
            container_name: Some("index".to_string()),
            path: relative_path(),
            line: 7,
            character: 3,
        },
    );
    fixtures.add(
        "LspWorkspaceSymbolsResponse",
        LspWorkspaceSymbolsResponse {
            symbols: vec![LspWorkspaceSymbolView {
                name: "parse_document".to_string(),
                kind: 12,
                container_name: Some("index".to_string()),
                path: relative_path(),
                line: 7,
                character: 3,
            }],
            truncated: false,
            refused: 0,
        },
    );
    fixtures.add(
        "LspInlayHintsRequest",
        LspInlayHintsRequest {
            workspace: workspace_id(),
            path: relative_path(),
            version: Some(3),
            text: None,
            range: Some(LspRange {
                start: LspPosition {
                    line: 0,
                    character: 0,
                },
                end: LspPosition {
                    line: 40,
                    character: 0,
                },
            }),
        },
    );
    fixtures.add(
        "LspInlayHintView",
        LspInlayHintView {
            line: 7,
            character: 11,
            label: "name: String".to_string(),
            kind: "parameter".to_string(),
            tooltip: Some("the parameter's inferred type".to_string()),
            padding_left: true,
            padding_right: false,
        },
    );
    fixtures.add(
        "LspInlayHintsResponse",
        LspInlayHintsResponse {
            hints: vec![LspInlayHintView {
                line: 7,
                character: 11,
                label: "name: String".to_string(),
                kind: "parameter".to_string(),
                tooltip: None,
                padding_left: true,
                padding_right: false,
            }],
            truncated: false,
        },
    );
    fixtures.add(
        "LspSemanticTokensRequest",
        LspSemanticTokensRequest {
            workspace: workspace_id(),
            path: relative_path(),
            version: Some(3),
            text: None,
        },
    );
    fixtures.add(
        "LspSemanticTokenView",
        LspSemanticTokenView {
            line: 7,
            character: 11,
            length: 4,
            token_type: "function".to_string(),
            modifiers: vec!["declaration".to_string()],
        },
    );
    fixtures.add(
        "LspSemanticTokensResponse",
        LspSemanticTokensResponse {
            tokens: vec![LspSemanticTokenView {
                line: 7,
                character: 11,
                length: 4,
                token_type: "function".to_string(),
                modifiers: vec!["declaration".to_string()],
            }],
            truncated: false,
        },
    );
    fixtures.add(
        "LspConfigServerView",
        LspConfigServerView {
            id: "rust-analyzer".to_string(),
            languages: vec!["rust".to_string()],
            enabled: true,
            path: Some("C:/tools/rust-analyzer.exe".to_string()),
            args: vec!["--log-file".to_string(), "ra.log".to_string()],
            env_keys: vec!["RUST_LOG".to_string()],
            initialization_options: Some(serde_json::json!({ "checkOnSave": false })),
            install_hint: Some("rustup component add rust-analyzer".to_string()),
            state: "ready".to_string(),
            version: Some("rust-analyzer 0.3.2000".to_string()),
            source: "user".to_string(),
        },
    );
    fixtures.add(
        "LspConfigResponse",
        LspConfigResponse {
            servers: vec![LspConfigServerView {
                id: "rust-analyzer".to_string(),
                languages: vec!["rust".to_string()],
                enabled: true,
                path: None,
                args: Vec::new(),
                env_keys: Vec::new(),
                initialization_options: None,
                install_hint: Some("rustup component add rust-analyzer".to_string()),
                state: "available".to_string(),
                version: Some("rust-analyzer 0.3.2000".to_string()),
                source: "registry".to_string(),
            }],
            max_servers_total: 5,
            max_servers_per_root: 5,
            workspace: Some(LspWorkspaceConfigView {
                path: ".codedon/lsp.json".to_string(),
                present: true,
                error: None,
            }),
        },
    );
    fixtures.add(
        "LspServerConfigChange",
        LspServerConfigChange {
            id: "rust-analyzer".to_string(),
            enabled: Some(true),
            path: Some("C:/tools/rust-analyzer.exe".to_string()),
            args: Some(vec!["--log-file".to_string()]),
            env: Some(BTreeMap::from([(
                "RUST_LOG".to_string(),
                "info".to_string(),
            )])),
            initialization_options: Some(serde_json::json!({ "checkOnSave": false })),
            reset: None,
        },
    );
    fixtures.add(
        "LspConfigUpdateRequest",
        LspConfigUpdateRequest {
            workspace: workspace_id(),
            servers: vec![LspServerConfigChange {
                id: "rust-analyzer".to_string(),
                enabled: Some(true),
                path: None,
                args: None,
                env: None,
                initialization_options: None,
                reset: None,
            }],
            scope: Some("workspace".to_string()),
        },
    );
    fixtures.add(
        "LspConfigImportRequest",
        LspConfigImportRequest {
            workspace: workspace_id(),
            config: serde_json::json!({
                "lsp": { "servers": { "rust-analyzer": { "path": "C:/tools/rust-analyzer.exe" } } }
            }),
            scope: Some("user".to_string()),
        },
    );
    fixtures.add(
        "LspImportSkipView",
        LspImportSkipView {
            id: "unknown-server".to_string(),
            reason: "unknown_server".to_string(),
        },
    );
    fixtures.add(
        "LspConfigImportResponse",
        LspConfigImportResponse {
            imported: vec!["rust-analyzer".to_string()],
            skipped: vec![LspImportSkipView {
                id: "unknown-server".to_string(),
                reason: "unknown_server".to_string(),
            }],
            config: LspConfigResponse {
                servers: Vec::new(),
                max_servers_total: 5,
                max_servers_per_root: 5,
                workspace: None,
            },
        },
    );
    fixtures.add(
        "LspConfigDetectRequest",
        LspConfigDetectRequest {
            workspace: workspace_id(),
        },
    );

    // ── schema revision 23: code lenses, executeCommand, pull diagnostics, workspace scope ────
    fixtures.add(
        "LspCodeLensesRequest",
        LspCodeLensesRequest {
            workspace: workspace_id(),
            path: relative_path(),
            version: Some(4),
            text: None,
        },
    );
    fixtures.add(
        "LspCodeLensCommandView",
        LspCodeLensCommandView {
            id: "rust-analyzer.showReferences".to_string(),
            title: "2 references".to_string(),
            arguments: vec![
                serde_json::json!("file:///work/src/lib.rs"),
                serde_json::json!({ "character": 3, "line": 7 }),
            ],
            mutating: false,
            executable: true,
        },
    );
    fixtures.add(
        "LspCodeLensView",
        LspCodeLensView {
            line: 7,
            character: 3,
            end_line: 7,
            end_character: 14,
            title: "2 references".to_string(),
            command: Some(LspCodeLensCommandView {
                id: "rust-analyzer.showReferences".to_string(),
                title: "2 references".to_string(),
                arguments: vec![serde_json::json!("file:///work/src/lib.rs")],
                mutating: false,
                executable: true,
            }),
            refused: None,
        },
    );
    fixtures.add(
        "LspCodeLensesResponse",
        LspCodeLensesResponse {
            lenses: vec![LspCodeLensView {
                line: 7,
                character: 3,
                end_line: 7,
                end_character: 14,
                title: "2 references".to_string(),
                command: None,
                refused: Some("unresolved".to_string()),
            }],
            truncated: false,
            resolved: true,
        },
    );
    fixtures.add(
        "LspExecuteCommandRequest",
        LspExecuteCommandRequest {
            workspace: workspace_id(),
            command: "rust-analyzer.showReferences".to_string(),
            arguments: Some(vec![serde_json::json!("file:///work/src/lib.rs")]),
            confirm: None,
        },
    );
    fixtures.add(
        "LspExecuteCommandResponse",
        LspExecuteCommandResponse {
            command: "rust-analyzer.showReferences".to_string(),
            mutating: false,
            result: serde_json::json!({ "locations": [] }),
            plan: None,
        },
    );

    // ── schema revision 44: the job-based code-lens debug flow ────────────────────────────────
    fixtures.add(
        "LspDebugLensStartRequest",
        LspDebugLensStartRequest {
            workspace: workspace_id(),
            arguments: vec![serde_json::json!({
                "label": "test reads_markdown",
                "args": {
                    "cargoArgs": [
                        "test",
                        "--package",
                        "fixture",
                        "--lib",
                        "--",
                        "reads_markdown",
                        "--exact"
                    ],
                    "executableArgs": ["reads_markdown", "--exact"],
                    "workspaceRoot": "C:/work/proj",
                    "environment": { "RUSTC_TOOLCHAIN": "1.99.0" }
                }
            })],
            confirm: Some("debug".to_string()),
        },
    );
    fixtures.add("LspDebugLensPlanView", debug_lens_plan());
    fixtures.add(
        "LspDebugLensStartResponse",
        LspDebugLensStartResponse {
            job: debug_lens_job(),
            plan: debug_lens_plan(),
        },
    );
    fixtures.add(
        "LspDebugLensOutcomeView",
        LspDebugLensOutcomeView {
            state: "started".to_string(),
            session: Some(dap_session_view()),
            refusal: None,
            message: None,
        },
    );
    fixtures.add(
        "LspDebugLensStatusResponse",
        LspDebugLensStatusResponse {
            job: job_id().to_string(),
            plan: Some(debug_lens_plan()),
            outcome: LspDebugLensOutcomeView {
                state: "refused".to_string(),
                session: None,
                refusal: Some("debug_target_unresolved".to_string()),
                message: Some(
                    "the cargo build reported no executable artifact to debug".to_string(),
                ),
            },
        },
    );
    fixtures.add(
        "LspPullDiagnosticsRequest",
        LspPullDiagnosticsRequest {
            workspace: workspace_id(),
            path: relative_path(),
            version: Some(4),
            text: None,
            previous_result_id: Some("result-1".to_string()),
        },
    );
    fixtures.add(
        "LspPullDiagnosticView",
        LspPullDiagnosticView {
            range: LspRange {
                start: LspPosition {
                    line: 7,
                    character: 3,
                },
                end: LspPosition {
                    line: 7,
                    character: 11,
                },
            },
            severity: Some(1),
            source: Some("rust-analyzer".to_string()),
            code: Some("E0308".to_string()),
            message: "mismatched types".to_string(),
        },
    );
    fixtures.add(
        "LspPullDiagnosticsResponse",
        LspPullDiagnosticsResponse {
            supported: true,
            document_version: Some(4),
            result_id: Some("result-2".to_string()),
            diagnostics: vec![LspPullDiagnosticView {
                range: LspRange {
                    start: LspPosition {
                        line: 7,
                        character: 3,
                    },
                    end: LspPosition {
                        line: 7,
                        character: 11,
                    },
                },
                severity: None,
                source: None,
                code: None,
                message: "mismatched types".to_string(),
            }],
            truncated: false,
            unchanged: false,
        },
    );
    fixtures.add(
        "LspWorkspaceConfigView",
        LspWorkspaceConfigView {
            path: ".codedon/lsp.json".to_string(),
            present: true,
            error: None,
        },
    );

    // ── schema revision 6, scaffold step 10: the agent stack ──────────────────────────────
    fixtures.add(
        "AgentTurnView",
        AgentTurnView {
            id: "turn-1".to_string(),
            seq: 1,
            started_at: timestamp().format(),
            stop_reason: Some(TurnStopReason::EndTurn),
            cancel_requested: false,
        },
    );
    fixtures.add(
        "AgentQueueItemView",
        AgentQueueItemView {
            id: "qt-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string(),
            text: "summarise the diff".to_string(),
            chars: 19,
            position: 0,
            state: QueueState::Queued,
            attempts: 0,
            next_attempt: None,
            retry_after_ms: 0,
            error: None,
            created_at: timestamp().format(),
            updated_at: timestamp().format(),
        },
    );
    fixtures.add(
        "AgentQueueView",
        AgentQueueView {
            items: vec![queue_item()],
            count: 1,
            queued: 1,
            failed: 0,
            sent: 0,
            max: 50,
            phase: QueuePhase::Idle,
            halted_reason: None,
        },
    );
    fixtures.add(
        "AgentAppliedLimits",
        AgentAppliedLimits {
            active_process_limit: None,
            job_memory_bytes: None,
            per_process_cpu_seconds: None,
            working_set_bytes: Some(4 * 1024 * 1024 * 1024),
            kill_on_close: true,
            limitations: vec![
                "network access is OPEN at this tier".to_string(),
                "process-count and CPU limits are not exposed by win32job 2.1.0".to_string(),
            ],
        },
    );
    fixtures.add("AgentPermissionOptionView", agent_permission_option());
    fixtures.add("AgentPermissionView", agent_permission());
    fixtures.add(
        "AgentPermissionsResponse",
        AgentPermissionsResponse {
            permissions: vec![agent_permission()],
        },
    );
    fixtures.add(
        "AgentSessionView",
        AgentSessionView {
            id: session_id().to_string(),
            workspace: Some(workspace_id().to_string()),
            harness: "claude-code".to_string(),
            adapter: "claude-code-acp@0.16.2".to_string(),
            cwd: "C:/work/proj".to_string(),
            root: "C:/work/proj".to_string(),
            policy: AgentPolicy::WorkspaceWrite,
            sandbox: "staged:stage-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string(),
            tier: SandboxTier::T2,
            state: AgentSessionState::Idle,
            acp_session: Some("acp-session-1".to_string()),
            exit_code: None,
            exit_reason: None,
            created_at: timestamp().format(),
            updated_at: timestamp().format(),
            last_activity: timestamp().format(),
            resume_mode: None,
            model: Some("smart".to_string()),
            reasoning_effort: Some("high".to_string()),
            worktree_branch: Some("codedon/agent/sess-1".to_string()),
            turn: Some(AgentTurnView {
                id: "turn-1".to_string(),
                seq: 1,
                started_at: timestamp().format(),
                stop_reason: Some(TurnStopReason::EndTurn),
                cancel_requested: false,
            }),
            queue: AgentQueueView {
                items: vec![queue_item()],
                count: 1,
                queued: 1,
                failed: 0,
                sent: 0,
                max: 50,
                phase: QueuePhase::Idle,
                halted_reason: None,
            },
            pending_permissions: vec![agent_permission()],
            limits: AgentAppliedLimits {
                active_process_limit: None,
                job_memory_bytes: None,
                per_process_cpu_seconds: None,
                working_set_bytes: Some(4 * 1024 * 1024 * 1024),
                kill_on_close: true,
                limitations: vec!["network access is OPEN at this tier".to_string()],
            },
        },
    );
    fixtures.add(
        "AgentSessionsResponse",
        AgentSessionsResponse {
            sessions: vec![AgentSessionView {
                id: session_id().to_string(),
                workspace: None,
                harness: "dsh".to_string(),
                adapter: "dsh-0.2.2-rc.5".to_string(),
                cwd: "C:/work/proj".to_string(),
                root: "C:/work/proj".to_string(),
                policy: AgentPolicy::ReadOnly,
                sandbox: "none".to_string(),
                tier: SandboxTier::T0,
                state: AgentSessionState::Exited,
                acp_session: None,
                exit_code: Some(3),
                exit_reason: Some("the adapter connection closed".to_string()),
                created_at: timestamp().format(),
                updated_at: timestamp().format(),
                last_activity: timestamp().format(),
                resume_mode: None,
                model: None,
                reasoning_effort: None,
                worktree_branch: None,
                turn: None,
                queue: AgentQueueView {
                    items: Vec::new(),
                    count: 0,
                    queued: 0,
                    failed: 0,
                    sent: 0,
                    max: 50,
                    phase: QueuePhase::Idle,
                    halted_reason: None,
                },
                pending_permissions: Vec::new(),
                limits: AgentAppliedLimits {
                    active_process_limit: None,
                    job_memory_bytes: None,
                    per_process_cpu_seconds: None,
                    working_set_bytes: None,
                    kill_on_close: false,
                    limitations: Vec::new(),
                },
            }],
            limit: 4,
        },
    );
    fixtures.add(
        "AgentStartRequest",
        AgentStartRequest {
            harness: "claude-code".to_string(),
            workspace: workspace_id().to_string(),
            policy: AgentPolicy::WorkspaceWrite,
            staged: true,
            resume: None,
            model: Some("smart".to_string()),
            reasoning_effort: Some("high".to_string()),
            isolation: Some(AgentIsolation::Worktree),
        },
    );
    fixtures.add("AgentIsolation", AgentIsolation::Worktree);
    fixtures.add("AgentResumeMode", AgentResumeMode::Replay);
    fixtures.add(
        "AgentResumeRequest",
        AgentResumeRequest {
            mode: AgentResumeMode::Load,
            acp_session: Some("acp-session-1".to_string()),
        },
    );
    fixtures.add(
        "AgentPromptRequest",
        AgentPromptRequest {
            text: "summarise the diff".to_string(),
            queue: true,
            request_id: Some("req-1".to_string()),
        },
    );
    fixtures.add(
        "AgentPromptResponse",
        AgentPromptResponse {
            turn_id: None,
            queued: Some(queue_item()),
            deduplicated: false,
            unsent: 1,
        },
    );
    let plan_steps = vec![AgentPlanStepView {
        id: "step-1".to_string(),
        text: "Read the failing test".to_string(),
    }];
    fixtures.add(
        "AgentPlanStepView",
        AgentPlanStepView {
            id: "step-1".to_string(),
            text: "Read the failing test".to_string(),
        },
    );
    fixtures.add("AgentPlanStateView", AgentPlanStateView::Draft);
    fixtures.add(
        "AgentPlanView",
        AgentPlanView {
            session: "sess-1".to_string(),
            revision: 1,
            title: "Fix the failing test".to_string(),
            steps: plan_steps.clone(),
            state: AgentPlanStateView::Draft,
            created_at: "2026-12-07T00:00:00.000Z".to_string(),
            updated_at: "2026-12-07T00:00:00.000Z".to_string(),
            approved_at: None,
            started_at: None,
            turn_id: None,
        },
    );
    fixtures.add(
        "AgentPlanResponse",
        AgentPlanResponse {
            plan: Some(AgentPlanView {
                session: "sess-1".to_string(),
                revision: 1,
                title: "Fix the failing test".to_string(),
                steps: plan_steps.clone(),
                state: AgentPlanStateView::Draft,
                created_at: "2026-12-07T00:00:00.000Z".to_string(),
                updated_at: "2026-12-07T00:00:00.000Z".to_string(),
                approved_at: None,
                started_at: None,
                turn_id: None,
            }),
        },
    );
    fixtures.add(
        "AgentPlanStepInput",
        AgentPlanStepInput {
            id: Some("step-1".to_string()),
            text: "Read the failing test".to_string(),
        },
    );
    fixtures.add(
        "AgentPlanWriteRequest",
        AgentPlanWriteRequest {
            expected_revision: Some(1),
            title: "Fix the failing test".to_string(),
            steps: vec![AgentPlanStepInput {
                id: Some("step-1".to_string()),
                text: "Read the failing test".to_string(),
            }],
        },
    );
    fixtures.add(
        "AgentPlanApproveRequest",
        AgentPlanApproveRequest { revision: 1 },
    );
    fixtures.add(
        "AgentPlanStartRequest",
        AgentPlanStartRequest {
            revision: 1,
            queue: false,
        },
    );
    fixtures.add(
        "AgentPlanStartResponse",
        AgentPlanStartResponse {
            plan: AgentPlanView {
                session: "sess-1".to_string(),
                revision: 1,
                title: "Fix the failing test".to_string(),
                steps: plan_steps,
                state: AgentPlanStateView::Started,
                created_at: "2026-12-07T00:00:00.000Z".to_string(),
                updated_at: "2026-12-07T00:00:01.000Z".to_string(),
                approved_at: Some("2026-12-07T00:00:01.000Z".to_string()),
                started_at: Some("2026-12-07T00:00:01.000Z".to_string()),
                turn_id: Some("turn-1".to_string()),
            },
            prompt: AgentPromptResponse {
                turn_id: Some("turn-1".to_string()),
                queued: None,
                deduplicated: false,
                unsent: 0,
            },
        },
    );
    fixtures.add(
        "AgentQueueResponse",
        AgentQueueResponse {
            queue: AgentQueueView {
                items: vec![queue_item()],
                count: 1,
                queued: 1,
                failed: 0,
                sent: 0,
                max: 50,
                phase: QueuePhase::Idle,
                halted_reason: None,
            },
        },
    );
    fixtures.add(
        "AgentQueueEditRequest",
        AgentQueueEditRequest {
            text: "a rewritten prompt".to_string(),
        },
    );
    fixtures.add(
        "AgentQueueEditResponse",
        AgentQueueEditResponse {
            item: queue_item(),
            queue: AgentQueueView {
                items: vec![queue_item()],
                count: 1,
                queued: 1,
                failed: 0,
                sent: 0,
                max: 50,
                phase: QueuePhase::Halted,
                halted_reason: Some("adapter refused the prompt".to_string()),
            },
        },
    );
    fixtures.add(
        "AgentQueueRemoveResponse",
        AgentQueueRemoveResponse {
            removed: queue_item(),
            position: 0,
            queue: AgentQueueView {
                items: Vec::new(),
                count: 0,
                queued: 0,
                failed: 0,
                sent: 0,
                max: 50,
                phase: QueuePhase::Idle,
                halted_reason: None,
            },
        },
    );
    fixtures.add(
        "AgentQueueReorderRequest",
        AgentQueueReorderRequest {
            ids: vec!["qt-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string()],
        },
    );
    fixtures.add(
        "AgentQueueRetryResponse",
        AgentQueueRetryResponse {
            started: false,
            item: queue_item(),
            queue: AgentQueueView {
                items: vec![queue_item()],
                count: 1,
                queued: 1,
                failed: 0,
                sent: 0,
                max: 50,
                phase: QueuePhase::Idle,
                halted_reason: None,
            },
        },
    );
    fixtures.add(
        "AgentQueueClearResponse",
        AgentQueueClearResponse {
            cleared: 2,
            queue: AgentQueueView {
                items: Vec::new(),
                count: 0,
                queued: 0,
                failed: 0,
                sent: 0,
                max: 50,
                phase: QueuePhase::Idle,
                halted_reason: None,
            },
        },
    );
    fixtures.add(
        "AgentPermissionAnswerRequest",
        AgentPermissionAnswerRequest {
            request_id: "pm-1".to_string(),
            decision: AgentPermissionDecision::AllowOnce,
        },
    );
    fixtures.add(
        "AgentPermissionDecision",
        AgentPermissionDecision::AllowAlways,
    );
    fixtures.add("AgentEventsQuery", AgentEventsQuery { since: 7 });
    fixtures.add(
        "AgentEventView",
        AgentEventView {
            seq: 7,
            ts: timestamp().format(),
            kind: "update".to_string(),
            payload: serde_json::json!({"update": {"sessionUpdate": "agent_message_chunk"}}),
        },
    );
    fixtures.add(
        "AgentEventsMeta",
        AgentEventsMeta {
            dropped: 0,
            emitted: 7,
            first_seq: 1,
            last_seq: 7,
            count: 7,
            gap: false,
            persist_error: None,
        },
    );
    fixtures.add(
        "AgentEventsResponse",
        AgentEventsResponse {
            events: vec![AgentEventView {
                seq: 7,
                ts: timestamp().format(),
                kind: "update".to_string(),
                payload: serde_json::json!({"update": {"sessionUpdate": "agent_message_chunk"}}),
            }],
            meta: AgentEventsMeta {
                dropped: 0,
                emitted: 7,
                first_seq: 1,
                last_seq: 7,
                count: 7,
                gap: false,
                persist_error: None,
            },
        },
    );
    fixtures.add(
        "AgentPolicyReplayRequest",
        AgentPolicyReplayRequest {
            policy: AgentPolicy::ReadOnly,
        },
    );
    fixtures.add(
        "AgentPolicyReplayItem",
        AgentPolicyReplayItem {
            tool_call_id: "tc-1".to_string(),
            title: "Edit src/lib.rs".to_string(),
            tool_kind: Some("edit".to_string()),
            category: "write".to_string(),
            inside_cwd: true,
            observed_decision: Some("allow_once".to_string()),
            proposed_route: "deny".to_string(),
            reason: "the read-only policy denies writes, execution, network and other tools"
                .to_string(),
        },
    );
    fixtures.add(
        "AgentPolicyReplayResponse",
        AgentPolicyReplayResponse {
            policy: AgentPolicy::ReadOnly,
            items: vec![AgentPolicyReplayItem {
                tool_call_id: "tc-1".to_string(),
                title: "Edit src/lib.rs".to_string(),
                tool_kind: Some("edit".to_string()),
                category: "write".to_string(),
                inside_cwd: true,
                observed_decision: Some("allow_once".to_string()),
                proposed_route: "deny".to_string(),
                reason: "the read-only policy denies writes, execution, network and other tools"
                    .to_string(),
            }],
            note: "dry-run only: no permission is granted, remembered or written".to_string(),
        },
    );
    fixtures.add(
        "AgentCheckpointFileView",
        AgentCheckpointFileView {
            path: "src/main.rs".to_string(),
            status: "modified".to_string(),
            insertions: 3,
            deletions: 1,
        },
    );
    fixtures.add(
        "AgentCheckpointPreviewResponse",
        AgentCheckpointPreviewResponse {
            available: true,
            files: vec![AgentCheckpointFileView {
                path: "src/main.rs".to_string(),
                status: "modified".to_string(),
                insertions: 3,
                deletions: 1,
            }],
            created: vec!["src/new.rs".to_string()],
            truncated: false,
            skipped: 0,
            note: "bounded pre-turn checkpoint; 0 file(s) skipped, created files are kept on undo"
                .to_string(),
        },
    );
    fixtures.add(
        "AgentCheckpointUndoRequest",
        AgentCheckpointUndoRequest {
            confirm: true,
            remove_created: vec!["src/new.rs".to_string()],
        },
    );
    fixtures.add(
        "AgentCheckpointUndoResponse",
        AgentCheckpointUndoResponse {
            restored: vec!["src/main.rs".to_string()],
            created_kept: Vec::new(),
            removed: vec!["src/new.rs".to_string()],
            skipped: 0,
            note: "restored the pre-turn files; files created during the turn were kept"
                .to_string(),
        },
    );
    fixtures.add(
        "AttentionItemView",
        AttentionItemView {
            id: "job:job-01a237e5eb7f74ed94e921b02117af38".to_string(),
            source: "job".to_string(),
            severity: "failure".to_string(),
            title: "check failed".to_string(),
            detail: "exit code 1; open the job log".to_string(),
            at: Some("2026-12-02T11:41:42.000Z".to_string()),
            command: "activity.jobs".to_string(),
            action: "Open job".to_string(),
        },
    );
    fixtures.add(
        "AttentionResponse",
        AttentionResponse {
            items: vec![AttentionItemView {
                id: "job:job-01a237e5eb7f74ed94e921b02117af38".to_string(),
                source: "job".to_string(),
                severity: "failure".to_string(),
                title: "check failed".to_string(),
                detail: "exit code 1; open the job log".to_string(),
                at: Some("2026-12-02T11:41:42.000Z".to_string()),
                command: "activity.jobs".to_string(),
                action: "Open job".to_string(),
            }],
        },
    );
    fixtures.add(
        "AttentionDismissRequest",
        AttentionDismissRequest {
            id: "job:job-01a237e5eb7f74ed94e921b02117af38".to_string(),
        },
    );
    fixtures.add(
        "AttentionDismissResponse",
        AttentionDismissResponse {
            id: "job:job-01a237e5eb7f74ed94e921b02117af38".to_string(),
            dismissed: true,
        },
    );
    fixtures.add(
        "AgentTurnPermissionView",
        AgentTurnPermissionView {
            request_id: "pm-4".to_string(),
            decision: "allow_once".to_string(),
            policy_sha256: "a".repeat(64),
            nonce: "b".repeat(32),
        },
    );
    fixtures.add(
        "AgentTurnToolCallView",
        AgentTurnToolCallView {
            id: "tc-1".to_string(),
            kind: Some("edit".to_string()),
            title: "Edit src/lib.rs".to_string(),
            status: "completed".to_string(),
            locations: vec!["C:/work/proj/src/lib.rs".to_string()],
            raw_input_sha256: Some("e".repeat(64)),
            permission: Some(AgentTurnPermissionView {
                request_id: "pm-4".to_string(),
                decision: "allow_once".to_string(),
                policy_sha256: "a".repeat(64),
                nonce: "b".repeat(32),
            }),
        },
    );
    fixtures.add(
        "AgentTurnEvidenceView",
        AgentTurnEvidenceView {
            session: "sess-01a237e5eb7f74ed94e921b02117af38".to_string(),
            harness: "claude-code".to_string(),
            adapter_version: "claude-code-acp@0.16.2".to_string(),
            policy: "workspace-write".to_string(),
            tier: "t1".to_string(),
            turn_id: "turn-2".to_string(),
            started_at: "2026-12-02T11:41:42.000Z".to_string(),
            ended_at: "2026-12-02T11:42:10.000Z".to_string(),
            stop_reason: "end_turn".to_string(),
            status: "passed".to_string(),
            prompt_sha256: "c".repeat(64),
            transcript_path: "C:/data/transcripts/sess-01a237e5eb7f74ed94e921b02117af38.jsonl"
                .to_string(),
            transcript_lines: 9,
            transcript_sha256: "d".repeat(64),
            tool_calls: vec![AgentTurnToolCallView {
                id: "tc-1".to_string(),
                kind: Some("edit".to_string()),
                title: "Edit src/lib.rs".to_string(),
                status: "completed".to_string(),
                locations: vec!["C:/work/proj/src/lib.rs".to_string()],
                raw_input_sha256: Some("e".repeat(64)),
                permission: Some(AgentTurnPermissionView {
                    request_id: "pm-4".to_string(),
                    decision: "allow_once".to_string(),
                    policy_sha256: "a".repeat(64),
                    nonce: "b".repeat(32),
                }),
            }],
            changed_paths: vec!["src/lib.rs".to_string()],
            attribution: "heuristic".to_string(),
            plan: Some(AgentTurnPlanView {
                revision: 1,
                title: "Fix the failing test".to_string(),
                steps: vec!["Read the failing test".to_string()],
                approved_at: "2026-12-02T11:41:40.000Z".to_string(),
            }),
        },
    );
    fixtures.add(
        "AgentTurnPlanView",
        AgentTurnPlanView {
            revision: 1,
            title: "Fix the failing test".to_string(),
            steps: vec!["Read the failing test".to_string()],
            approved_at: "2026-12-02T11:41:40.000Z".to_string(),
        },
    );
    fixtures.add(
        "AgentTurnEvidenceResponse",
        AgentTurnEvidenceResponse {
            evidence: Some(AgentTurnEvidenceView {
                session: "sess-01a237e5eb7f74ed94e921b02117af38".to_string(),
                harness: "claude-code".to_string(),
                adapter_version: "claude-code-acp@0.16.2".to_string(),
                policy: "workspace-write".to_string(),
                tier: "t1".to_string(),
                turn_id: "turn-2".to_string(),
                started_at: "2026-12-02T11:41:42.000Z".to_string(),
                ended_at: "2026-12-02T11:42:10.000Z".to_string(),
                stop_reason: "end_turn".to_string(),
                status: "passed".to_string(),
                prompt_sha256: "c".repeat(64),
                transcript_path: "C:/data/transcripts/sess-01a237e5eb7f74ed94e921b02117af38.jsonl"
                    .to_string(),
                transcript_lines: 9,
                transcript_sha256: "d".repeat(64),
                tool_calls: vec![AgentTurnToolCallView {
                    id: "tc-1".to_string(),
                    kind: Some("edit".to_string()),
                    title: "Edit src/lib.rs".to_string(),
                    status: "completed".to_string(),
                    locations: vec!["C:/work/proj/src/lib.rs".to_string()],
                    raw_input_sha256: Some("e".repeat(64)),
                    permission: Some(AgentTurnPermissionView {
                        request_id: "pm-4".to_string(),
                        decision: "allow_once".to_string(),
                        policy_sha256: "a".repeat(64),
                        nonce: "b".repeat(32),
                    }),
                }],
                changed_paths: vec!["src/lib.rs".to_string()],
                attribution: "heuristic".to_string(),
                plan: Some(AgentTurnPlanView {
                    revision: 1,
                    title: "Fix the failing test".to_string(),
                    steps: vec!["Read the failing test".to_string()],
                    approved_at: "2026-12-02T11:41:40.000Z".to_string(),
                }),
            }),
        },
    );
    fixtures.add(
        "AgentHarnessCapabilities",
        AgentHarnessCapabilities {
            load_session: true,
            resume: false,
            mcp_config: true,
            subagents: false,
        },
    );
    fixtures.add(
        "AgentHarnessView",
        AgentHarnessView {
            id: "claude-code".to_string(),
            detected: true,
            adapter_path: Some("C:/tools/agents/claude-code-acp.cmd".to_string()),
            cli_version: Some("2.1.7".to_string()),
            version_timeout: false,
            detail: "adapter found; CLI version 2.1.7".to_string(),
            capabilities: AgentHarnessCapabilities {
                load_session: true,
                resume: false,
                mcp_config: true,
                subagents: false,
            },
            models: vec!["fast".to_string(), "smart".to_string()],
            default_model: "fast".to_string(),
            reasoning_efforts: vec!["low".to_string(), "high".to_string()],
            default_reasoning_effort: "low".to_string(),
        },
    );
    fixtures.add(
        "AgentHarnessesResponse",
        AgentHarnessesResponse {
            harnesses: vec![AgentHarnessView {
                id: "codex".to_string(),
                detected: false,
                adapter_path: None,
                cli_version: None,
                version_timeout: false,
                detail: "not found on PATH".to_string(),
                capabilities: AgentHarnessCapabilities {
                    load_session: true,
                    resume: false,
                    mcp_config: true,
                    subagents: false,
                },
                models: Vec::new(),
                default_model: String::new(),
                reasoning_efforts: Vec::new(),
                default_reasoning_effort: String::new(),
            }],
        },
    );
    fixtures.add(
        "AgentProbeRow",
        AgentProbeRow {
            id: "network".to_string(),
            expected: "record".to_string(),
            observed: "allow".to_string(),
            pass: true,
            detail: "network access is open at this tier".to_string(),
        },
    );
    fixtures.add(
        "AgentSandboxCapabilities",
        AgentSandboxCapabilities {
            fs: true,
            network_denied: false,
            process_limits: true,
        },
    );
    fixtures.add(
        "AgentProbeResponse",
        AgentProbeResponse {
            rows: vec![AgentProbeRow {
                id: "stage_write".to_string(),
                expected: "allow".to_string(),
                observed: "allow".to_string(),
                pass: true,
                detail: "the staged tree accepts reads/writes/removes".to_string(),
            }],
            tier: SandboxTier::T2,
            backend: "staged+job".to_string(),
            capabilities: AgentSandboxCapabilities {
                fs: true,
                network_denied: false,
                process_limits: true,
            },
            limitations: vec!["network access is OPEN at this tier".to_string()],
            measured_at: timestamp().format(),
        },
    );
    fixtures.add(
        "AgentTierView",
        AgentTierView {
            tier: SandboxTier::T3,
            name: "staged+limits+nonet".to_string(),
            available: false,
            reason: Some("needs the step-12 AppContainer helper".to_string()),
        },
    );
    fixtures.add(
        "AgentTiersResponse",
        AgentTiersResponse {
            tiers: vec![AgentTierView {
                tier: SandboxTier::T2,
                name: "staged+limits".to_string(),
                available: true,
                reason: None,
            }],
        },
    );
    fixtures.add(
        "AgentPolicyLimits",
        AgentPolicyLimits {
            policy: AgentPolicy::WorkspaceWrite,
            processes: 64,
            memory_bytes: 4 * 1024 * 1024 * 1024,
            cpu_seconds: Some(3600),
        },
    );
    fixtures.add(
        "AgentLimitsResponse",
        AgentLimitsResponse {
            policies: vec![AgentPolicyLimits {
                policy: AgentPolicy::ReadOnly,
                processes: 32,
                memory_bytes: 2 * 1024 * 1024 * 1024,
                cpu_seconds: Some(1800),
            }],
            sessions_per_workspace: 4,
            turn_clock_s: 1800,
            pending_permission_deadline_s: 600,
            queue_max: 50,
            queued_chars_max: 32_000,
            direct_chars_max: 100_000,
            stage_max_files: 50_000,
            stage_max_bytes: 200 * 1024 * 1024,
        },
    );
    fixtures.add(
        "AgentStageResponse",
        AgentStageResponse {
            changed: vec!["src/lib.rs".to_string()],
            stage: "stage-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string(),
        },
    );
    fixtures.add(
        "AgentSessionResponse",
        AgentSessionResponse {
            session: sample_session_view(),
        },
    );
    fixtures.add(
        "AgentCancelResponse",
        AgentCancelResponse {
            cancel_requested: true,
        },
    );

    // ── schema revision 9: receipts (phase B2) ──────────────────────────────────────────
    fixtures.add("ReceiptSummary", receipt_summary());
    fixtures.add(
        "ReceiptCounts",
        ReceiptCounts {
            all: 12,
            verified: 3,
            partial: 5,
            unverified: 2,
            contradicted: 1,
            unassessable: 1,
            draft: 0,
        },
    );
    fixtures.add("ReceiptCoverageView", receipt_coverage());
    fixtures.add("ReceiptSigningView", receipt_signing_view());
    fixtures.add("ReceiptAttachmentView", receipt_attachment_view());
    fixtures.add("ReceiptRecheckSummary", receipt_recheck_summary());
    fixtures.add(
        "ReceiptListQuery",
        ReceiptListQuery {
            status: Some("partial".to_string()),
            workspace: Some(workspace_id().to_string()),
            search: Some("header".to_string()),
            limit: Some(50),
            cursor: None,
        },
    );
    fixtures.add(
        "ReceiptListResponse",
        ReceiptListResponse {
            receipts: vec![receipt_summary()],
            unreadable: 0,
            next_cursor: None,
            counts: ReceiptCounts {
                all: 1,
                verified: 0,
                partial: 1,
                unverified: 0,
                contradicted: 0,
                unassessable: 0,
                draft: 0,
            },
        },
    );
    fixtures.add("ReceiptClaimRequest", receipt_claim_request());
    fixtures.add("ReceiptCheckRequest", receipt_check_request());
    fixtures.add("ReceiptAcceptanceView", receipt_acceptance());
    fixtures.add("ReceiptDriftView", ReceiptDriftView::default());
    fixtures.add("ReceiptRecheckView", receipt_recheck_view());
    let verification_check = VerificationCheckView {
        id: "test".to_string(),
        argv: vec!["cargo".to_string(), "test".to_string()],
        cwd: String::new(),
        status: "passed".to_string(),
        exit_code: Some(0),
        duration_ms: 1234,
        output_sha256: "f".repeat(64),
        output_tail: "test result: ok".to_string(),
    };
    let verification = VerificationView {
        id: "ver-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string(),
        workspace: workspace_id().to_string(),
        created_at: timestamp().format(),
        finished_at: timestamp().format(),
        verdict: "passed".to_string(),
        paths: vec![VerificationPathView {
            path: "src/lib.rs".to_string(),
            before_digest: Some("a".repeat(64)),
            after_digest: Some("a".repeat(64)),
            state: "unchanged".to_string(),
        }],
        checks: vec![verification_check.clone()],
        receipt: None,
        limitations: vec!["a passing check is not proof of correctness".to_string()],
    };
    fixtures.add(
        "VerificationCheckRequest",
        VerificationCheckRequest {
            id: "test".to_string(),
            argv: vec!["cargo".to_string(), "test".to_string()],
            cwd: None,
            timeout_s: Some(900),
        },
    );
    fixtures.add(
        "VerificationRequest",
        VerificationRequest {
            workspace: workspace_id().to_string(),
            paths: vec!["src/lib.rs".to_string()],
            checks: vec![VerificationCheckRequest {
                id: "test".to_string(),
                argv: vec!["cargo".to_string(), "test".to_string()],
                cwd: None,
                timeout_s: Some(900),
            }],
        },
    );
    fixtures.add(
        "VerificationPathView",
        VerificationPathView {
            path: "src/lib.rs".to_string(),
            before_digest: Some("a".repeat(64)),
            after_digest: Some("a".repeat(64)),
            state: "unchanged".to_string(),
        },
    );
    fixtures.add("VerificationCheckView", verification_check);
    fixtures.add("VerificationView", verification.clone());
    fixtures.add(
        "VerificationResponse",
        VerificationResponse {
            verification: verification.clone(),
        },
    );
    fixtures.add("VerificationListQuery", VerificationListQuery::default());
    fixtures.add(
        "VerificationListResponse",
        VerificationListResponse {
            verifications: vec![verification],
        },
    );
    fixtures.add(
        "VerificationAttachRequest",
        VerificationAttachRequest {
            receipt: "rcpt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string(),
        },
    );
    let egress_entry = EgressEntryView {
        seq: 1,
        at: timestamp().format(),
        operation: "git.fetch".to_string(),
        target: Some("origin".to_string()),
        decision: "refused".to_string(),
        mode: EgressMode::Offline,
        reason: Some("offline mode refused this engine-mediated network operation".to_string()),
    };
    fixtures.add("EgressMode", EgressMode::Offline);
    fixtures.add("EgressEntryView", egress_entry.clone());
    fixtures.add(
        "EgressStatusResponse",
        EgressStatusResponse {
            mode: EgressMode::Offline,
            entries: vec![egress_entry.clone()],
            limitations: vec!["engine-mediated egress only".to_string()],
        },
    );
    fixtures.add("EgressModeRequest", EgressModeRequest { offline: true });
    fixtures.add("EgressLedgerQuery", EgressLedgerQuery::default());
    fixtures.add(
        "EgressLedgerResponse",
        EgressLedgerResponse {
            entries: vec![egress_entry],
            retained: 1,
        },
    );
    fixtures.add("ReceiptDocumentView", receipt_document_view());
    fixtures.add(
        "ReceiptCreateRequest",
        ReceiptCreateRequest {
            workspace: workspace_id().to_string(),
            session: Some(session_id().to_string()),
            turn: Some("turn-1".to_string()),
            claim: receipt_claim_request(),
            checks: vec![receipt_check_request()],
            previous_receipt: None,
            baseline: Some(true),
        },
    );
    fixtures.add(
        "ReceiptCollectRequest",
        ReceiptCollectRequest {
            checks: vec![receipt_check_request()],
            import: Vec::new(),
            only: Vec::new(),
        },
    );
    fixtures.add("ReceiptCheckResultView", receipt_check_result());
    fixtures.add(
        "ReceiptCollectResponse",
        ReceiptCollectResponse {
            receipt: receipt_document_view(),
            checks: vec![receipt_check_result()],
            state: ReceiptVerdict::Partial,
            sealed_at: Some(timestamp().format()),
        },
    );
    fixtures.add("ReceiptRecheckRequest", ReceiptRecheckRequest {});
    fixtures.add(
        "ReceiptRecheckResponse",
        ReceiptRecheckResponse {
            recheck: receipt_recheck_view(),
            receipt: receipt_document_view(),
        },
    );
    fixtures.add(
        "ReceiptVerifyRequest",
        ReceiptVerifyRequest { recheck: false },
    );
    fixtures.add(
        "ReceiptVerifyResponse",
        ReceiptVerifyResponse {
            state: ReceiptVerdict::Partial,
            matches_stored: true,
            stored_verdict_digest: "a".repeat(64),
            derived_verdict_digest: "a".repeat(64),
            signing: receipt_signing_view(),
            recheck: None,
            acceptance: receipt_acceptance(),
            reasons: vec!["independence_floor".to_string()],
            mismatch: None,
        },
    );
    fixtures.add("ReceiptExportRequest", ReceiptExportRequest::default());
    fixtures.add(
        "ReceiptExportResponse",
        ReceiptExportResponse {
            statement: serde_json::json!({"_type": "https://in-toto.io/Statement/v1"}),
            dsse: serde_json::json!({"payloadType": "application/vnd.in-toto+json"}),
            svr: serde_json::json!({"predicateType": "https://in-toto.io/attestation/svr/v0.2"}),
            predicate_type: "https://codedon.dev/attestation/task-receipt/v2".to_string(),
            signed: false,
            key_id: None,
            limitation: "the export is unsigned; a signature proves authorship, never the verdict"
                .to_string(),
        },
    );
    fixtures.add(
        "ReceiptSignRequest",
        ReceiptSignRequest {
            key_id: "0123456789abcdef".to_string(),
        },
    );
    fixtures.add(
        "ReceiptSignResponse",
        ReceiptSignResponse {
            signing: serde_json::json!({"profile": "minisign", "status": "signed"}),
            signature_valid: true,
            key_trusted: true,
            receipt: receipt_document_view(),
        },
    );
    fixtures.add("ReceiptKeyView", receipt_key_view());
    fixtures.add(
        "ReceiptKeysResponse",
        ReceiptKeysResponse {
            keys: vec![receipt_key_view()],
        },
    );
    fixtures.add(
        "ReceiptKeyGenerateRequest",
        ReceiptKeyGenerateRequest::default(),
    );
    fixtures.add(
        "ReceiptKeyResponse",
        ReceiptKeyResponse {
            key: receipt_key_view(),
        },
    );
    fixtures.add(
        "ReceiptKeyTrustRequest",
        ReceiptKeyTrustRequest { trusted: true },
    );
    fixtures.add("ReceiptAttachmentRecordView", receipt_attachment_record());
    fixtures.add(
        "ReceiptAttachmentsResponse",
        ReceiptAttachmentsResponse {
            attachments: vec![receipt_attachment_record()],
            repo_root: Some("C:/work/proj".to_string()),
            ref_name: "refs/notes/receipts".to_string(),
            notes_head_signature: "unsigned".to_string(),
            limitation: "the durable proof is the receipt's own signature, not the notes commit"
                .to_string(),
        },
    );
    fixtures.add("ReceiptAttachRequest", ReceiptAttachRequest::default());
    fixtures.add(
        "ReceiptAttachResponse",
        ReceiptAttachResponse {
            attachment: receipt_attachment_record(),
            state: receipt_attachment_view(),
            confirmed: true,
            pushed: false,
        },
    );
    fixtures.add(
        "ReceiptNotesQuery",
        ReceiptNotesQuery {
            workspace: workspace_id().to_string(),
        },
    );
    fixtures.add("ReceiptNotesStatusResponse", receipt_notes_status());
    fixtures.add(
        "ReceiptNotesActionResponse",
        ReceiptNotesActionResponse {
            detail: "fetched refs/notes/receipts from origin".to_string(),
            notes: receipt_notes_status(),
        },
    );
    fixtures.add(
        "ReceiptDeleteResponse",
        ReceiptDeleteResponse {
            id: receipt_id(),
            index_recorded: true,
        },
    );

    // ── schema revision 6: the MCP mount ─────────────────────────────────────────────────
    fixtures.add("McpEra", McpEra::Modern);
    fixtures.add(
        "McpToolListDigest",
        McpToolListDigest {
            count: 32,
            digest: "fnv1a128:00000000000000000000000000000000".to_string(),
        },
    );
    fixtures.add(
        "McpVerifyResponse",
        McpVerifyResponse {
            era: McpEra::Modern,
            protocol_version: "2026-07-28".to_string(),
            tools: 32,
            tool_digest: "fnv1a128:00000000000000000000000000000000".to_string(),
            resources: 7,
            templates: 7,
            latency_ms: 42,
            instructions_version: "codedon-mcp/3".to_string(),
        },
    );
    fixtures.add(
        "McpStatusResponse",
        McpStatusResponse {
            mounted: true,
            endpoint: "/v1/mcp".to_string(),
            tool_digest: "fnv1a128:00000000000000000000000000000000".to_string(),
            tools: 32,
            resources: 7,
            templates: 7,
            refusals: vec![
                "resources/subscribe".to_string(),
                "subscriptions/listen".to_string(),
                "tasks/*".to_string(),
            ],
        },
    );

    // ── codedon-api: terminal routes (schema revision 7, scaffold step 10 hand-off) ────────
    fixtures.add(
        "TerminalListQuery",
        TerminalListQuery {
            workspace: Some(workspace_id().to_string()),
            include_exited: true,
        },
    );
    fixtures.add(
        "TerminalSessionView",
        TerminalSessionView {
            session_id: "term-01ARZ3NDEKTSV4RRFFQ69G5FAV".to_string(),
            incarnation_id: "inc-0192f3c4a5b67c8d9e0fa1b2c3d4e5f7".to_string(),
            state: "running".to_string(),
            shell_state: "shell_available".to_string(),
            is_alive: true,
            pid: Some(4242),
            cwd: Some("C:/work/proj".to_string()),
            cols: 120,
            rows: 30,
            created_at_ms: 1_764_745_302_123,
            command_line: "pwsh -NoLogo".to_string(),
            exit_code: None,
            ended_at_ms: None,
            declared_status: Some("shell_available".to_string()),
            status_source: "declared".to_string(),
            recording_bytes: 4096,
            recording_truncated: false,
            workspace: Some(workspace_id().to_string()),
            foreground_process: Some("pwsh".to_string()),
            label: Some("Tests".to_string()),
            focused: true,
            kind: Some(TerminalKind::Agent),
        },
    );
    fixtures.add(
        "TerminalListResponse",
        TerminalListResponse {
            sessions: vec![TerminalSessionView {
                session_id: "term-01ARZ3NDEKTSV4RRFFQ69G5FAV".to_string(),
                incarnation_id: "inc-0192f3c4a5b67c8d9e0fa1b2c3d4e5f7".to_string(),
                state: "running".to_string(),
                shell_state: "shell_available".to_string(),
                is_alive: true,
                pid: Some(4242),
                cwd: Some("C:/work/proj".to_string()),
                cols: 120,
                rows: 30,
                created_at_ms: 1_764_745_302_123,
                command_line: "pwsh -NoLogo".to_string(),
                exit_code: None,
                ended_at_ms: None,
                declared_status: None,
                status_source: "inferred".to_string(),
                recording_bytes: 0,
                recording_truncated: false,
                workspace: None,
                foreground_process: None,
                label: None,
                focused: false,
                kind: None,
            }],
        },
    );
    fixtures.add(
        "TerminalReadQuery",
        TerminalReadQuery {
            offset: 10,
            limit: Some(2000),
            include_scrollback: true,
        },
    );
    fixtures.add(
        "TerminalReadResponse",
        TerminalReadResponse {
            text: "$ cargo test\nok".to_string(),
            offset: 10,
            next_offset: 26,
            total_chars: 40,
            truncated: true,
            output_sequence: 12,
        },
    );
    fixtures.add(
        "TerminalSendRequest",
        TerminalSendRequest {
            text: "cargo test".to_string(),
            submit: true,
            guard_confirmation: true,
        },
    );
    fixtures.add(
        "TerminalSendResponse",
        TerminalSendResponse {
            input_accepted: true,
            submitted: true,
            bytes_written: 11,
        },
    );
    fixtures.add(
        "TerminalWaitFor",
        serde_json::json!({"kinds": ["exit", "idle", "attention"]}),
    );
    fixtures.add(
        "TerminalWaitRequest",
        TerminalWaitRequest {
            wait_for: TerminalWaitFor::Idle,
            timeout_ms: Some(30_000),
            idle_ms: Some(500),
        },
    );
    fixtures.add(
        "TerminalWaitResponse",
        TerminalWaitResponse {
            satisfied: false,
            awaiting: "idle".to_string(),
            exit_code: None,
            reason: "timeout".to_string(),
            output_sequence: 12,
        },
    );
    fixtures.add(
        "TerminalCloseQuery",
        TerminalCloseQuery {
            expected_incarnation_id: Some("inc-0192f3c4a5b67c8d9e0fa1b2c3d4e5f7".to_string()),
        },
    );
    fixtures.add(
        "TerminalCloseResponse",
        TerminalCloseResponse {
            session_id: "term-01ARZ3NDEKTSV4RRFFQ69G5FAV".to_string(),
            outcome: "already_exited".to_string(),
            refused_reason: None,
        },
    );
    // Schema revision 14 (phase B8.2): the control verbs an out-of-process agent owns a session
    // with. The daemon has no label/focus field, so those two are the engine's own bounded records
    // and the golden fixtures say what the engine answers (never what the GUI state is).
    fixtures.add(
        "TerminalKind",
        serde_json::json!({"kinds": ["shell", "agent", "app"]}),
    );
    fixtures.add(
        "TerminalSplitDirection",
        serde_json::json!({"directions": ["right", "down"]}),
    );
    fixtures.add(
        "TerminalCreateRequest",
        TerminalCreateRequest {
            session_id: None,
            cwd: Some("C:/work/proj".to_string()),
            argv: Some(vec!["pwsh".to_string(), "-NoLogo".to_string()]),
            command: None,
            kind: TerminalKind::Agent,
            label: Some("Claude Code".to_string()),
            workspace: Some(workspace_id().to_string()),
            attach_only: false,
            cols: Some(120),
            rows: Some(30),
        },
    );
    fixtures.add(
        "TerminalCreatedView",
        TerminalCreatedView {
            session_id: "term-01ARZ3NDEKTSV4RRFFQ69G5FAW".to_string(),
            incarnation_id: "inc-0192f3c4a5b67c8d9e0fa1b2c3d4e5f8".to_string(),
            is_new: true,
            pid: Some(4243),
            cwd: Some("C:/work/proj".to_string()),
            workspace: Some(workspace_id().to_string()),
            kind: TerminalKind::Agent,
            label: Some("Claude Code".to_string()),
            split_from: None,
            direction: None,
            cols: 120,
            rows: 30,
        },
    );
    fixtures.add(
        "TerminalSplitRequest",
        TerminalSplitRequest {
            direction: Some(TerminalSplitDirection::Down),
            cwd: Some("C:/work/proj".to_string()),
            argv: Some(vec!["pwsh".to_string()]),
            command: None,
            label: Some("Tests".to_string()),
        },
    );
    fixtures.add(
        "TerminalRenameRequest",
        TerminalRenameRequest {
            label: "Tests".to_string(),
        },
    );
    fixtures.add(
        "TerminalRenameResponse",
        TerminalRenameResponse {
            session_id: "term-01ARZ3NDEKTSV4RRFFQ69G5FAV".to_string(),
            label: Some("Tests".to_string()),
        },
    );
    fixtures.add(
        "TerminalFocusResponse",
        TerminalFocusResponse {
            session_id: "term-01ARZ3NDEKTSV4RRFFQ69G5FAV".to_string(),
            focused: true,
            live: true,
            applies_to: "shell".to_string(),
        },
    );
    fixtures.add(
        "TerminalResizeRequest",
        TerminalResizeRequest {
            cols: 132,
            rows: 40,
        },
    );
    fixtures.add(
        "TerminalResizeResponse",
        TerminalResizeResponse {
            session_id: "term-01ARZ3NDEKTSV4RRFFQ69G5FAV".to_string(),
            cols: 132,
            rows: 40,
        },
    );
    fixtures.add(
        "TerminalTranscriptResponse",
        TerminalTranscriptResponse {
            session_id: "term-01ARZ3NDEKTSV4RRFFQ69G5FAV".to_string(),
            incarnation_id: "inc-0192f3c4a5b67c8d9e0fa1b2c3d4e5f7".to_string(),
            command_line: "pwsh -NoLogo".to_string(),
            cwd: Some("C:/work/proj".to_string()),
            cols: 120,
            rows: 30,
            started_at_ms: 1_764_745_302_123,
            ended_at_ms: Some(1_764_745_303_123),
            exit_code: Some(0),
            is_alive: false,
            retained_bytes: 4096,
            total_bytes: 4096,
            truncated: false,
            alt_screen_seen: true,
            alt_screen_active: false,
            text: "$ cargo test\r\nok\r\n".to_string(),
        },
    );

    // ── codedon-api: library (schema revision 8, phase B1) ─────────────────────────────────
    // The wire surface of the library consumer. The implementation lives in `codedon-library`;
    // these are the contract's own projections (the engine maps between them).
    fixtures.add(
        "LibraryEntryCounts",
        LibraryEntryCounts {
            total: 322,
            crates: 204,
            parts: 115,
            docs: 3,
            files: 4_518,
            bytes: 76_108_953,
        },
    );
    fixtures.add(
        "LibraryLicenceCount",
        LibraryLicenceCount {
            license: "MIT OR Apache-2.0".to_string(),
            count: 316,
        },
    );
    fixtures.add(
        "LibraryLicenceSummary",
        LibraryLicenceSummary {
            backed: 316,
            noassertion: 6,
            distinct: 2,
            top: vec![
                LibraryLicenceCount {
                    license: "MIT OR Apache-2.0".to_string(),
                    count: 316,
                },
                LibraryLicenceCount {
                    license: "NOASSERTION".to_string(),
                    count: 6,
                },
            ],
        },
    );
    fixtures.add(
        "LibraryVerifySummary",
        LibraryVerifySummary {
            at: "2026-12-02T11:41:42.123Z".to_string(),
            ok: true,
            files: 4_518,
            problems: 0,
            licence_files: 0,
            catalog_digest: "0f8fad5b-d9cb-469f-a165-70867728950e".to_string(),
            duration_ms: 55_570,
        },
    );
    fixtures.add(
        "LibraryReportStatus",
        LibraryReportStatus {
            pdf_available: true,
            digest: Some(DIGEST.to_string()),
            page_count: Some(72),
            typst_version: Some("0.15.1".to_string()),
        },
    );
    fixtures.add(
        "LibraryStatusResponse",
        LibraryStatusResponse {
            configured: true,
            root: Some("C:/work/scraplibrary".to_string()),
            catalog_digest: Some(DIGEST.to_string()),
            generated_at: Some("2026-11-28T09:58:53+00:00".to_string()),
            entries: Some(LibraryEntryCounts {
                total: 322,
                crates: 204,
                parts: 115,
                docs: 3,
                files: 4_518,
                bytes: 76_108_953,
            }),
            licence: Some(LibraryLicenceSummary {
                backed: 316,
                noassertion: 6,
                distinct: 2,
                top: Vec::new(),
            }),
            last_verified: None,
            report: Some(LibraryReportStatus {
                pdf_available: true,
                digest: None,
                page_count: None,
                typst_version: Some("0.15.1".to_string()),
            }),
            detail: None,
        },
    );
    fixtures.add(
        "LibrarySearchQuery",
        LibrarySearchQuery {
            q: Some("pdf".to_string()),
            kind: Some("crate".to_string()),
            category: None,
            build: Some("pass".to_string()),
            sort: Some("relevance".to_string()),
            offset: Some(0),
            limit: Some(24),
        },
    );
    fixtures.add(
        "LibraryFacet",
        LibraryFacet {
            value: "crate".to_string(),
            count: 204,
        },
    );
    fixtures.add(
        "LibraryFacets",
        LibraryFacets {
            kinds: vec![LibraryFacet {
                value: "crate".to_string(),
                count: 204,
            }],
            categories: vec![LibraryFacet {
                value: "parsers".to_string(),
                count: 96,
            }],
            builds: vec![LibraryFacet {
                value: "pass".to_string(),
                count: 204,
            }],
        },
    );
    fixtures.add(
        "LibraryCounts",
        LibraryCounts {
            kind: BTreeMap::from([("crate".to_string(), 204)]),
            category: BTreeMap::from([("parsers".to_string(), 96)]),
            build: BTreeMap::from([("pass".to_string(), 204)]),
        },
    );
    fixtures.add(
        "LibraryEntryRow",
        LibraryEntryRow {
            id: "craft-aaf".to_string(),
            kind: "crate".to_string(),
            category: "parsers".to_string(),
            title: "AAF and OMF interchange".to_string(),
            summary: "Clean-room AAF/OMF readers and writers.".to_string(),
            tags: vec!["aaf".to_string(), "omf".to_string()],
            highlight: true,
            language: Some("Rust".to_string()),
            license: "MIT OR Apache-2.0".to_string(),
            build: "pass".to_string(),
            build_checked_at: Some("2026-11-25T07:18:09+00:00".to_string()),
            closure_size: 6,
            file_count: 20,
            lines: 5_879,
            score: 13.2,
            matched: vec!["aaf".to_string()],
        },
    );
    fixtures.add(
        "LibrarySearchResponse",
        LibrarySearchResponse {
            query: "pdf".to_string(),
            total: 20,
            returned: 1,
            offset: 0,
            limit: 24,
            has_more: true,
            sort: "relevance".to_string(),
            counts: LibraryCounts {
                kind: BTreeMap::new(),
                category: BTreeMap::new(),
                build: BTreeMap::new(),
            },
            facets: LibraryFacets {
                kinds: Vec::new(),
                categories: Vec::new(),
                builds: Vec::new(),
            },
            entries: vec![LibraryEntryRow {
                id: "craft-pdf".to_string(),
                kind: "crate".to_string(),
                category: "parsers".to_string(),
                title: "PDF reader and writer".to_string(),
                summary: "PDF object model.".to_string(),
                tags: vec!["pdf".to_string()],
                highlight: true,
                language: Some("Rust".to_string()),
                license: "MIT OR Apache-2.0".to_string(),
                build: "pass".to_string(),
                build_checked_at: None,
                closure_size: 3,
                file_count: 30,
                lines: 9_000,
                score: 8.5,
                matched: Vec::new(),
            }],
        },
    );
    fixtures.add("LibrarySource", library_source());
    fixtures.add("LibraryBuildInfo", library_build());
    fixtures.add("LibraryClosureMember", library_closure());
    fixtures.add("LibraryLicenseFile", library_license_file());
    fixtures.add(
        "LibraryLicenseEvidence",
        LibraryLicenseEvidence {
            scope: "repo-root".to_string(),
            files: vec![library_license_file()],
            payload_licence_files: Vec::new(),
            reason: None,
        },
    );
    fixtures.add("LibraryPublicEntry", library_public_entry());
    fixtures.add(
        "LibraryRisk",
        LibraryRisk {
            score: 20.9,
            band: "moderate".to_string(),
            unsafe_blocks: 0,
            panic_family: 122,
            lines: 5_879,
            panic_per_kloc: 20.8,
            doc_coverage: 0.208,
            tests: 44,
        },
    );
    fixtures.add(
        "LibraryLimitation",
        LibraryLimitation {
            kind: "unsupported-feature".to_string(),
            text: "big-endian AAF files are not supported".to_string(),
            file: "payload/aaf/src/aaf/store.rs".to_string(),
            line: 456,
        },
    );
    fixtures.add(
        "LibraryLimitations",
        LibraryLimitations {
            format: ".aaf, .omf".to_string(),
            total: 12,
            items: vec![LibraryLimitation {
                kind: "unsupported-feature".to_string(),
                text: "big-endian AAF files are not supported".to_string(),
                file: "payload/aaf/src/aaf/store.rs".to_string(),
                line: 456,
            }],
        },
    );
    fixtures.add(
        "LibraryFriction",
        LibraryFriction {
            area: "craft-zip".to_string(),
            symptom: "Archive has no Debug".to_string(),
            found_during: "agent run 4".to_string(),
            note: None,
        },
    );
    fixtures.add(
        "LibraryPayloadSummary",
        LibraryPayloadSummary {
            hash: Some(DIGEST.to_string()),
            files: 20,
            bytes: 276_321,
            example_file: Some("payload/aaf/examples/roundtrip.rs".to_string()),
            test_file: Some("payload/aaf/tests/parse.rs".to_string()),
        },
    );
    fixtures.add(
        "LibraryRecordResponse",
        LibraryRecordResponse {
            entry: library_public_entry(),
            scrap_md: Some("# craft-aaf\n".to_string()),
            scrap_md_available: true,
            scrap_md_truncated: false,
            closure: vec![library_closure()],
            license: "MIT OR Apache-2.0".to_string(),
            license_note: None,
            license_evidence: None,
            build: library_build(),
            source: library_source(),
            source_url: Some("https://example.invalid/aaf".to_string()),
            risk: None,
            limitations: LibraryLimitations {
                format: String::new(),
                total: 0,
                items: Vec::new(),
            },
            frictions: Vec::new(),
            payload: LibraryPayloadSummary {
                hash: None,
                files: 0,
                bytes: 0,
                example_file: None,
                test_file: None,
            },
            snippets: vec![codedon_api::LibrarySnippetView {
                kind: "call-site".to_string(),
                app: "filmcraft".to_string(),
                file: "crates/interchange/src/aaf.rs".to_string(),
                line: 66,
                text: "let doc = comp::from_project(project, sequence, &name, &opts.media, \
                       comp::Nests::Compositions, &mut report)?;"
                    .to_string(),
                origin: String::new(),
            }],
            snippet_total: 3,
            snippets_truncated: false,
        },
    );
    fixtures.add(
        "LibraryFileQuery",
        LibraryFileQuery {
            path: "payload/aaf/src/lib.rs".to_string(),
        },
    );
    fixtures.add(
        "LibraryFileResponse",
        LibraryFileResponse {
            path: "payload/aaf/src/lib.rs".to_string(),
            language: "Rust".to_string(),
            line_count: 1,
            sha256: DIGEST.to_string(),
            content: "pub fn read() {}\n".to_string(),
            lines: vec!["pub fn read() {}".to_string()],
            root: "scrap:craft-aaf".to_string(),
        },
    );
    fixtures.add(
        "LibraryContextQuery",
        LibraryContextQuery {
            max_bytes: Some(8_192),
        },
    );
    fixtures.add(
        "LibraryContextResponse",
        LibraryContextResponse {
            id: "craft-aaf".to_string(),
            markdown: "# Scrap context pack: `craft-aaf`\n".to_string(),
            bytes: 32,
            max_bytes: 8_192,
            trimmed: Vec::new(),
            truncated: false,
        },
    );
    fixtures.add(
        "LibraryPlanQuery",
        LibraryPlanQuery {
            need: "pdf object model".to_string(),
            limit: Some(10),
        },
    );
    fixtures.add(
        "LibraryPlanBundle",
        LibraryPlanBundle {
            bundle: LibraryBundleView {
                id: "pdf-toolkit".to_string(),
                title: "PDF toolkit".to_string(),
                description: "A PDF bundle.".to_string(),
                notes: Vec::new(),
                picks: Vec::new(),
                pick_count: 0,
                known_pick_count: 0,
            },
            overlap: 2,
        },
    );
    fixtures.add(
        "LibraryPlanResponse",
        LibraryPlanResponse {
            need: "pdf object model".to_string(),
            candidates: Vec::new(),
            total: 12,
            nearest_bundle: None,
            warnings: vec![
                "NOASSERTION candidates are refused by copy and the licence bundle: woff2-subset"
                    .to_string(),
            ],
            note: "a projection of catalog search + the starter bundles; no model or build ran"
                .to_string(),
        },
    );
    fixtures.add(
        "LibraryEvidenceQuery",
        LibraryEvidenceQuery {
            ids: Some("craft-aaf,craft-pdf".to_string()),
        },
    );
    fixtures.add(
        "LibraryEvidencePick",
        LibraryEvidencePick {
            id: "craft-aaf".to_string(),
            risk_band: Some("moderate".to_string()),
            risk_score: Some(20.9),
            limitation_total: 12,
        },
    );
    fixtures.add(
        "LibraryEvidenceSummary",
        LibraryEvidenceSummary {
            picks: 1,
            with_limitations: 1,
            high_risk: 0,
        },
    );
    fixtures.add(
        "LibraryEvidenceResponse",
        LibraryEvidenceResponse {
            summary: LibraryEvidenceSummary {
                picks: 1,
                with_limitations: 1,
                high_risk: 0,
            },
            picks: vec![LibraryEvidencePick {
                id: "craft-aaf".to_string(),
                risk_band: Some("moderate".to_string()),
                risk_score: Some(20.9),
                limitation_total: 12,
            }],
            unknown: Vec::new(),
        },
    );
    fixtures.add(
        "LibraryBundlePickView",
        LibraryBundlePickView {
            id: "craft-aaf".to_string(),
            resolved: true,
            title: Some("AAF and OMF interchange".to_string()),
            kind: Some("crate".to_string()),
            license: Some("MIT OR Apache-2.0".to_string()),
        },
    );
    fixtures.add(
        "LibraryBundleView",
        LibraryBundleView {
            id: "media-pipeline".to_string(),
            title: "Media pipeline".to_string(),
            description: "A media bundle.".to_string(),
            notes: Vec::new(),
            picks: Vec::new(),
            pick_count: 0,
            known_pick_count: 0,
        },
    );
    fixtures.add(
        "LibraryBundlesResponse",
        LibraryBundlesResponse {
            bundles: Vec::new(),
            total: 0,
        },
    );
    fixtures.add(
        "LibraryFormatsQuery",
        LibraryFormatsQuery {
            q: Some("pdf".to_string()),
        },
    );
    fixtures.add(
        "LibraryFormatRow",
        LibraryFormatRow {
            crate_name: "craft-aaf".to_string(),
            group: "parsers".to_string(),
            formats: ".aaf, .omf".to_string(),
            access: "read+write".to_string(),
            apps: 2,
            lines: 5_879,
            build: "pass".to_string(),
        },
    );
    fixtures.add(
        "LibraryFormatsCounts",
        LibraryFormatsCounts {
            access: BTreeMap::from([("read+write".to_string(), 1)]),
            build: BTreeMap::from([("pass".to_string(), 1)]),
            group: BTreeMap::from([("parsers".to_string(), 1)]),
        },
    );
    fixtures.add(
        "LibraryFormatsResponse",
        LibraryFormatsResponse {
            query: "pdf".to_string(),
            total: 0,
            rows: Vec::new(),
            groups: Vec::new(),
            counts: LibraryFormatsCounts::default(),
        },
    );
    fixtures.add(
        "LibraryClaimsResponse",
        LibraryClaimsResponse {
            generated_at: "2026-12-02T10:24:45+00:00".to_string(),
            claims: vec![LibraryClaimView {
                id: "counts".to_string(),
                claim: "Catalog has 322 entries.".to_string(),
                status: "pass".to_string(),
                evidence: "catalog stats.scraps=322".to_string(),
            }],
            rechecked: vec!["counts".to_string()],
        },
    );
    fixtures.add(
        "LibraryAttributionRow",
        LibraryAttributionRow {
            repo: "craft-libs".to_string(),
            commit: "2c81ed850319ef3504ce56d82379b346522af18e".to_string(),
            scraps: 205,
            licenses: "MIT OR Apache-2.0".to_string(),
        },
    );
    fixtures.add(
        "LibraryNoAssertionRow",
        LibraryNoAssertionRow {
            id: "woff2-subset".to_string(),
            repo: "font-preview-service".to_string(),
            note: "upstream repository has no root licence file; not cleared for reuse".to_string(),
        },
    );
    fixtures.add(
        "LibraryAttributionResponse",
        LibraryAttributionResponse {
            repositories: Vec::new(),
            noassertion: Vec::new(),
            licence_files: vec!["MIT.txt".to_string()],
        },
    );
    fixtures.add(
        "LibraryReportResponse",
        LibraryReportResponse {
            digest: DIGEST.to_string(),
            catalog_digest: DIGEST.to_string(),
            generated_at: "2026-11-28T09:58:53+00:00".to_string(),
            pdf_available: true,
            typst_version: "0.15.1".to_string(),
            page_count: Some(72),
            sections: vec!["Counts".to_string(), "Catalog".to_string()],
        },
    );
    fixtures.add(
        "LibraryLicenceDecision",
        LibraryLicenceDecision {
            permitted: true,
            expression: "MIT OR Apache-2.0".to_string(),
            reason: None,
            permitted_by: vec!["MIT".to_string()],
        },
    );
    fixtures.add(
        "LibraryCopyRequest",
        LibraryCopyRequest {
            workspace: workspace_id(),
            path: "vendor/craft-aaf".to_string(),
        },
    );
    fixtures.add(
        "LibraryCopiedFile",
        LibraryCopiedFile {
            path: "src/lib.rs".to_string(),
            sha256: DIGEST.to_string(),
            bytes: 1_234,
        },
    );
    fixtures.add(
        "LibraryCopyResponse",
        LibraryCopyResponse {
            id: "craft-aaf".to_string(),
            target: "C:/work/proj/vendor/craft-aaf".to_string(),
            files: Vec::new(),
            file_count: 0,
            bytes: 0,
            licence: LibraryLicenceDecision {
                permitted: true,
                expression: "MIT OR Apache-2.0".to_string(),
                reason: None,
                permitted_by: Vec::new(),
            },
            notice: "craft-aaf — keep attribution with the copy.".to_string(),
        },
    );
    fixtures.add(
        "LibraryLicenceBundleRequest",
        LibraryLicenceBundleRequest {
            workspace: workspace_id(),
            path: "LICENCES.zip".to_string(),
            ids: vec!["craft-aaf".to_string()],
        },
    );
    fixtures.add(
        "LibraryLicenceBundleResponse",
        LibraryLicenceBundleResponse {
            target: "C:/work/proj/LICENCES.zip".to_string(),
            digest: DIGEST.to_string(),
            bytes: 4_096,
            ids: vec!["craft-aaf".to_string()],
            files: 4,
        },
    );
    fixtures.add("LibraryVerifyRequest", LibraryVerifyRequest {});
    fixtures.add(
        "LibraryVerifyResponse",
        LibraryVerifyResponse {
            ok: true,
            at: "2026-12-02T11:41:42.123Z".to_string(),
            files: 4_518,
            bytes: 76_108_953,
            entries: 322,
            licence_files: 0,
            payload_licence_files: 0,
            problems: Vec::new(),
            duration_ms: 55_570,
            catalog_digest: DIGEST.to_string(),
        },
    );
    // Phase B1b (schema revision 20): the extras indexes and the record's usage snippets.
    let extra_columns = vec!["title".to_string(), "app".to_string(), "path".to_string()];
    let extra_row = codedon_api::LibraryExtraRow {
        values: [
            ("title".to_string(), "Open a document".to_string()),
            ("app".to_string(), "vectorcraft".to_string()),
            (
                "path".to_string(),
                "apps/vectorcraft/open-a-document.md".to_string(),
            ),
        ]
        .into_iter()
        .collect(),
    };
    let extra_view = codedon_api::LibraryExtraView {
        id: "wiki".to_string(),
        title: "Wiki pages".to_string(),
        description: "The craft-wiki documentation index.".to_string(),
        available: true,
        note: None,
        columns: extra_columns.clone(),
        rows: 286,
    };
    fixtures.add(
        "LibraryExtrasResponse",
        codedon_api::LibraryExtrasResponse {
            extras: vec![extra_view.clone()],
        },
    );
    fixtures.add("LibraryExtraView", extra_view.clone());
    fixtures.add(
        "LibraryExtraQuery",
        codedon_api::LibraryExtraQuery {
            q: Some("vector".to_string()),
            offset: Some(0),
            limit: Some(200),
        },
    );
    fixtures.add(
        "LibraryExtraResponse",
        codedon_api::LibraryExtraResponse {
            extra: extra_view,
            query: "vector".to_string(),
            total: 1,
            returned: 1,
            offset: 0,
            limit: 200,
            has_more: false,
            rows: vec![extra_row.clone()],
        },
    );
    fixtures.add("LibraryExtraRow", extra_row);
    fixtures.add(
        "LibrarySnippetView",
        codedon_api::LibrarySnippetView {
            kind: "example".to_string(),
            app: String::new(),
            file: "math/README.md".to_string(),
            line: 0,
            text: "use craft_math::{Math, math};\n".to_string(),
            origin: "README".to_string(),
        },
    );

    // ── phase B3 (schema revision 10): jobs, checks, workflows, stages ─────────────────────
    fixtures.add(
        "JobListQuery",
        codedon_api::jobs::JobListQuery {
            status: Some("failed".to_string()),
            kind: Some("check".to_string()),
            limit: Some(50),
            after: None,
        },
    );
    fixtures.add("JobLogMetaView", job_log_meta());
    fixtures.add("JobLimitsView", job_limits());
    fixtures.add("JobView", job_view());
    fixtures.add(
        "JobListResponse",
        codedon_api::jobs::JobListResponse {
            jobs: vec![job_view()],
            next_after: Some("job-0192f3c4a5b67c8d9e0fa1b2c3d4e5f9".to_string()),
        },
    );
    fixtures.add(
        "JobCancelResponse",
        codedon_api::jobs::JobCancelResponse {
            job: job_id().to_string(),
            phase: "running".to_string(),
            cancel_requested: true,
        },
    );
    fixtures.add(
        "JobRetryResponse",
        codedon_api::jobs::JobRetryResponse {
            job: "job-0192f3c4a5b67c8d9e0fa1b2c3d4e5fa".to_string(),
            retried_from: job_id().to_string(),
        },
    );
    fixtures.add(
        "JobLogQuery",
        codedon_api::jobs::JobLogQuery {
            offset: Some(0),
            max: Some(65_536),
            lines: None,
        },
    );
    fixtures.add(
        "JobLogChunk",
        codedon_api::jobs::JobLogChunk {
            data: "[stdout] hello\n".to_string(),
            next_offset: 16,
            eof: true,
            truncated: false,
            bytes: 16,
            lines: 1,
        },
    );

    fixtures.add(
        "CheckRequest",
        codedon_api::jobs::CheckRequest {
            root: "workspace:test".to_string(),
            kind: Some("clippy".to_string()),
            // Omitted from the canonical golden on purpose: `None` is not serialized, so the
            // optional project path leaves the existing golden bytes untouched.
            path: None,
            package: None,
            timeout_s: Some(600),
            refresh: false,
        },
    );
    fixtures.add(
        "CheckStartResponse",
        codedon_api::jobs::CheckStartResponse {
            check: "check-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string(),
            job: job_id().to_string(),
        },
    );
    fixtures.add(
        "CheckListQuery",
        codedon_api::jobs::CheckListQuery {
            root: Some("workspace:test".to_string()),
            limit: Some(20),
        },
    );
    fixtures.add("CheckDiagnosticView", check_diagnostic());
    fixtures.add(
        "CheckSummaryView",
        codedon_api::jobs::CheckSummaryView {
            errors: 1,
            warnings: 2,
            ran: true,
        },
    );
    fixtures.add("CheckResultView", check_result());
    fixtures.add(
        "CheckListResponse",
        codedon_api::jobs::CheckListResponse {
            checks: vec![check_result()],
        },
    );

    fixtures.add("WorkflowInputView", workflow_input());
    fixtures.add("WorkflowStepView", workflow_step_view());
    fixtures.add("WorkflowOutputView", workflow_output());
    fixtures.add(
        "WorkflowDefinitionErrorView",
        codedon_api::jobs::WorkflowDefinitionErrorView {
            code: "needs_cycle".to_string(),
            step: Some("summary".to_string()),
            message: "needs form a cycle: summary -> map -> summary".to_string(),
        },
    );
    fixtures.add("WorkflowDefinitionView", workflow_definition());
    fixtures.add(
        "WorkflowDefinitionsResponse",
        codedon_api::jobs::WorkflowDefinitionsResponse {
            definitions: vec![workflow_definition()],
        },
    );
    fixtures.add(
        "WorkflowRunRequest",
        codedon_api::jobs::WorkflowRunRequest {
            root: "workspace:test".to_string(),
            inputs: serde_json::Map::new(),
            confirmed: true,
        },
    );
    fixtures.add("WorkflowStepRunView", workflow_step_run());
    fixtures.add("WorkflowGateView", workflow_gate());
    fixtures.add("WorkflowRunView", workflow_run_view());
    fixtures.add(
        "WorkflowRunResponse",
        codedon_api::jobs::WorkflowRunResponse {
            run: workflow_run_view(),
        },
    );
    fixtures.add(
        "WorkflowRunsQuery",
        codedon_api::jobs::WorkflowRunsQuery {
            status: Some("awaiting_gate".to_string()),
            workflow: Some("map-and-plan".to_string()),
            limit: Some(20),
        },
    );
    fixtures.add(
        "WorkflowRunsResponse",
        codedon_api::jobs::WorkflowRunsResponse {
            runs: vec![workflow_run_view()],
        },
    );
    fixtures.add(
        "WorkflowGateDecisionRequest",
        codedon_api::jobs::WorkflowGateDecisionRequest {
            approve: true,
            note: None,
        },
    );
    fixtures.add(
        "WorkflowResumeRequest",
        codedon_api::jobs::WorkflowResumeRequest { restart: false },
    );
    fixtures.add(
        "WorkflowUnsafeStepView",
        codedon_api::jobs::WorkflowUnsafeStepView {
            id: "map".to_string(),
            reason: "step is `command` and not marked resume:\"safe\"".to_string(),
        },
    );
    fixtures.add(
        "WorkflowResumeUnsafeDetail",
        codedon_api::jobs::WorkflowResumeUnsafeDetail {
            unsafe_steps: vec![codedon_api::jobs::WorkflowUnsafeStepView {
                id: "map".to_string(),
                reason: "step is `command` and not marked resume:\"safe\"".to_string(),
            }],
            restart: true,
        },
    );

    fixtures.add(
        "StageCreateRequest",
        codedon_api::jobs::StageCreateRequest {
            root: "workspace:test".to_string(),
            label: Some("review".to_string()),
            keep: false,
        },
    );
    fixtures.add("StageView", stage_view());
    fixtures.add(
        "StageListResponse",
        codedon_api::jobs::StageListResponse {
            stages: vec![stage_view()],
        },
    );
    fixtures.add(
        "StageDiffQuery",
        codedon_api::jobs::StageDiffQuery {
            paths: Some("src/lib.rs".to_string()),
        },
    );
    fixtures.add(
        "StageDiffResponse",
        codedon_api::jobs::StageDiffResponse {
            files: Vec::new(),
            files_truncated: false,
            hunks_truncated: false,
        },
    );
    fixtures.add(
        "StageApplyDecision",
        codedon_api::jobs::StageApplyDecision {
            path: "src/lib.rs".to_string(),
            decision: "accept".to_string(),
        },
    );
    fixtures.add(
        "StageApplyRequest",
        codedon_api::jobs::StageApplyRequest {
            paths: vec!["src/lib.rs".to_string()],
            decisions: Vec::new(),
        },
    );
    fixtures.add(
        "StageApplyResponse",
        codedon_api::jobs::StageApplyResponse {
            stage: stage_view(),
            applied: vec!["src/lib.rs".to_string()],
            unchanged: vec!["README.md".to_string()],
            deleted: Vec::new(),
            root_unchanged: false,
        },
    );
    fixtures.add("StageProbeRow", stage_probe_row());
    fixtures.add(
        "StageCapabilities",
        codedon_api::jobs::StageCapabilities {
            fs: true,
            network_denied: false,
            process_limits: false,
        },
    );
    fixtures.add("StageProbeResponse", stage_probe_response());
    fixtures.add(
        "StageDiscardResponse",
        codedon_api::jobs::StageDiscardResponse {
            stage: "stage-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string(),
            root_unchanged: true,
        },
    );
    fixtures.add(
        "StageRefreshResponse",
        codedon_api::jobs::StageRefreshResponse {
            supported: false,
            reason: Some(
                "a git-worktree stage is pinned to HEAD; create a copy stage to refresh"
                    .to_string(),
            ),
            conflicts: Vec::new(),
            stage: stage_view(),
        },
    );

    // ── phase B4 (schema revision 11): the debugger (DAP) ───────────────────────────────────
    fixtures.add(
        "DapSessionId",
        DapSessionId::parse("dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("debug session id"),
    );
    fixtures.add(
        "DapStoppedEventPayload",
        DapStoppedEventPayload {
            session: dap_session_id(),
            reason: "breakpoint".to_string(),
            description: Some("breakpoint 1".to_string()),
            thread: Some(1),
            all_threads_stopped: true,
            generation: 1,
        },
    );
    fixtures.add(
        "DapContinuedEventPayload",
        DapContinuedEventPayload {
            session: dap_session_id(),
            thread: 1,
            all_threads_continued: true,
            generation: 2,
        },
    );
    fixtures.add(
        "DapOutputEventPayload",
        DapOutputEventPayload {
            session: dap_session_id(),
            category: "stdout".to_string(),
            text: "hello from the debuggee".to_string(),
            line: Some(7),
            column: Some(1),
        },
    );
    fixtures.add(
        "DapExitedEventPayload",
        DapExitedEventPayload {
            session: dap_session_id(),
            exit_code: Some(0),
        },
    );
    fixtures.add(
        "DapTerminatedEventPayload",
        DapTerminatedEventPayload {
            session: dap_session_id(),
            forced: false,
            reason: Some("the debuggee exited".to_string()),
        },
    );
    fixtures.add(
        "DapBreakpointEntryPayload",
        DapBreakpointEntryPayload {
            line: 7,
            verified: true,
            verified_line: Some(8),
            enabled: true,
        },
    );
    fixtures.add(
        "DapBreakpointsChangedEventPayload",
        DapBreakpointsChangedEventPayload {
            session: dap_session_id(),
            path: relative_path(),
            breakpoints: vec![DapBreakpointEntryPayload {
                line: 7,
                verified: true,
                verified_line: Some(8),
                enabled: true,
            }],
        },
    );
    fixtures.add(
        "DapThreadSummary",
        DapThreadSummary {
            id: 1,
            name: "MainThread".to_string(),
        },
    );
    fixtures.add(
        "DapThreadsChangedEventPayload",
        DapThreadsChangedEventPayload {
            session: dap_session_id(),
            threads: vec![DapThreadSummary {
                id: 1,
                name: "MainThread".to_string(),
            }],
        },
    );
    fixtures.add(
        "DapTerminalEventPayload",
        DapTerminalEventPayload {
            session: dap_session_id(),
            terminal_session: TermSessionId::parse("term-01M8WC4M2TEV6VB3HMXR38GBFH")
                .expect("terminal session id"),
            title: Some("Python Debug Console".to_string()),
            workspace: Some(workspace_id()),
        },
    );

    fixtures.add(
        "DapProtocolInfo",
        as_dap::<codedon_api::DapProtocolInfo>(
            "DapProtocolInfo",
            serde_json::json!({
                "spec": "1.71",
                "schema_sha256": "ff8ae4c6cfd588a050e9346c35fd104748a27ef4518d1c3268529ca6f8ff5818",
                "definitions": 192,
            }),
        ),
    );
    fixtures.add(
        "DapAdapterInfo",
        as_dap::<codedon_api::DapAdapterInfo>(
            "DapAdapterInfo",
            serde_json::json!({
                "id": "python",
                "label": "Python (debugpy)",
                "languages": ["python"],
                "available": true,
                "path": "C:/Python/python.exe",
                "version": "1.8.22",
                "source": "path",
                "install_hint": "pip install debugpy",
                "licence": "MIT",
                "transport": "stdio",
                "digest": "a9e9d3550e15ca479c59333e90845029190531f0cacfedab3b815a57bd913947",
            }),
        ),
    );
    fixtures.add("DapAdaptersResponse", as_dap::<codedon_api::DapAdaptersResponse>(
            "DapAdaptersResponse",
            serde_json::json!({
                "protocol": {
                    "spec": "1.71",
                    "schema_sha256": "ff8ae4c6cfd588a050e9346c35fd104748a27ef4518d1c3268529ca6f8ff5818",
                    "definitions": 192,
                },
                "adapters": [{
                    "id": "python",
                    "label": "Python (debugpy)",
                    "languages": ["python"],
                    "available": false,
                    "reason": "not_installed; searched: <PATH>",
                    "install_hint": "pip install debugpy",
                    "licence": "MIT",
                    "transport": "stdio",
                    "digest": "a9e9d3550e15ca479c59333e90845029190531f0cacfedab3b815a57bd913947",
                }],
                "probed_at": timestamp().format(),
            }),
        ),
    );
    fixtures.add(
        "DapProcessesQuery",
        as_dap::<codedon_api::DapProcessesQuery>(
            "DapProcessesQuery",
            serde_json::json!({
                "workspace": workspace_id().as_str(),
                "filter": "python",
                "limit": 50,
            }),
        ),
    );
    fixtures.add(
        "DapProcessView",
        as_dap::<codedon_api::DapProcessView>(
            "DapProcessView",
            serde_json::json!({ "pid": 4242, "name": "python.exe", "arch": "x86_64" }),
        ),
    );
    fixtures.add(
        "DapProcessesResponse",
        as_dap::<codedon_api::DapProcessesResponse>(
            "DapProcessesResponse",
            serde_json::json!({
                "processes": [{ "pid": 4242, "name": "python.exe", "arch": "x86_64" }],
                "total": 1,
                "truncated": false,
                "note": "1 process exposed no readable executable image; its architecture is unknown",
            }),
        ),
    );
    fixtures.add(
        "DapConfigQuery",
        as_dap::<codedon_api::DapConfigQuery>(
            "DapConfigQuery",
            serde_json::json!({
                "workspace": workspace_id().as_str(),
                "file": "src/main.py",
            }),
        ),
    );
    fixtures.add(
        "DapLaunchConfigView",
        as_dap::<codedon_api::DapLaunchConfigView>(
            "DapLaunchConfigView",
            serde_json::json!({
                "name": "Python: main.py",
                "adapter": "python",
                "request": "launch",
                "config": { "args": [], "cwd": "${workspaceFolder}", "program": "src/main.py" },
                "basis": "a Python entry file was found",
            }),
        ),
    );
    fixtures.add(
        "DapAdapterOverrideView",
        as_dap::<codedon_api::DapAdapterOverrideView>(
            "DapAdapterOverrideView",
            serde_json::json!({ "adapter": "codelldb", "path": "C:/tools/codelldb.exe" }),
        ),
    );
    fixtures.add(
        "DapBreakpointInput",
        as_dap::<codedon_api::DapBreakpointInput>(
            "DapBreakpointInput",
            serde_json::json!({
                "line": 7,
                "condition": "x > 1",
                "hit_condition": "2",
                "log_message": "x is {x}",
                "enabled": true,
            }),
        ),
    );
    fixtures.add("DapBreakpointView", dap_breakpoint_view());
    fixtures.add(
        "DapConfigResponse",
        as_dap::<codedon_api::DapConfigResponse>(
            "DapConfigResponse",
            serde_json::json!({
                "workspace": workspace_id().as_str(),
                "launch_configs": [{
                    "name": "Python: main.py",
                    "adapter": "python",
                    "request": "launch",
                    "config": { "program": "src/main.py" },
                }],
                "compounds": [{ "name": "Full stack", "configurations": ["Python: main.py"] }],
                "last": "Python: main.py",
                "watches": ["len(items)"],
                "breakpoints": [{
                    "path": "src/main.py",
                    "line": 7,
                    "enabled": true,
                    "verified": true,
                    "verified_line": 8,
                    "stale": false,
                }],
                "adapter_overrides": [{ "adapter": "codelldb", "path": "C:/tools/codelldb.exe" }],
                "exception_filters": ["uncaught"],
                "exception_filter_options": [{ "filter": "uncaught", "condition": "x > 0" }],
                "function_breakpoints": [{ "name": "main", "verified": true }],
                "detected": [],
            }),
        ),
    );
    fixtures.add(
        "DapConfigSetRequest",
        as_dap::<codedon_api::DapConfigSetRequest>(
            "DapConfigSetRequest",
            serde_json::json!({
                "workspace": workspace_id().as_str(),
                "launch_configs": [{
                    "name": "Python: main.py",
                    "adapter": "python",
                    "request": "launch",
                    "config": { "program": "src/main.py" },
                }],
                "compounds": [{ "name": "Full stack", "configurations": ["Python: main.py"] }],
                "last": "Python: main.py",
                "watches": [],
                "breakpoints": [{
                    "path": "src/main.py",
                    "breakpoints": [{ "line": 7, "enabled": true }],
                }],
                "adapter_overrides": [],
                "exception_filters": ["uncaught"],
                "exception_filter_options": [{ "filter": "uncaught", "condition": "x > 0" }],
                "function_breakpoints": [{ "name": "main" }],
            }),
        ),
    );
    fixtures.add("DapCapabilitiesView", dap_capabilities_view());
    fixtures.add(
        "DapStopView",
        as_dap::<codedon_api::DapStopView>(
            "DapStopView",
            serde_json::json!({
                "reason": "breakpoint",
                "description": "breakpoint 1",
                "thread": 1,
                "all_threads_stopped": true,
            }),
        ),
    );
    fixtures.add("DapSessionView", dap_session_view());
    fixtures.add(
        "DapCreateRequest",
        as_dap::<codedon_api::DapCreateRequest>(
            "DapCreateRequest",
            serde_json::json!({
                "workspace": workspace_id().as_str(),
                "adapter": "python",
                "request": "launch",
                "config": { "program": "src/main.py" },
                "name": "Python: main.py",
                "breakpoints": [{
                    "path": "src/main.py",
                    "breakpoints": [{ "line": 7, "enabled": true }],
                }],
                "watches": [],
                "exception_filters": ["uncaught"],
                "exception_filter_options": [{ "filter": "uncaught", "condition": "x > 0" }],
                "function_breakpoints": [{ "name": "main" }],
            }),
        ),
    );
    fixtures.add(
        "DapSessionsQuery",
        as_dap::<codedon_api::DapSessionsQuery>(
            "DapSessionsQuery",
            serde_json::json!({ "workspace": workspace_id().as_str() }),
        ),
    );
    fixtures.add(
        "DapSessionsResponse",
        as_dap::<codedon_api::DapSessionsResponse>(
            "DapSessionsResponse",
            serde_json::json!({ "sessions": [dap_session_view_value()] }),
        ),
    );
    fixtures.add(
        "DapCloseResponse",
        as_dap::<codedon_api::DapCloseResponse>(
            "DapCloseResponse",
            serde_json::json!({
                "session": "dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
                "state": "disconnecting",
            }),
        ),
    );
    fixtures.add(
        "DapBreakpointsRequest",
        as_dap::<codedon_api::DapBreakpointsRequest>(
            "DapBreakpointsRequest",
            serde_json::json!({
                "path": "src/main.py",
                "breakpoints": [{ "line": 7, "enabled": true }],
                "source_sha256": "a".repeat(64),
            }),
        ),
    );
    fixtures.add(
        "DapBreakpointsResponse",
        as_dap::<codedon_api::DapBreakpointsResponse>(
            "DapBreakpointsResponse",
            serde_json::json!({
                "path": "src/main.py",
                "breakpoints": [{
                    "path": "src/main.py",
                    "line": 7,
                    "enabled": true,
                    "verified": true,
                    "verified_line": 8,
                    "stale": false,
                }],
                "generation": 1,
            }),
        ),
    );
    fixtures.add(
        "DapInlineValuesRequest",
        as_dap::<codedon_api::DapInlineValuesRequest>(
            "DapInlineValuesRequest",
            serde_json::json!({ "frame": 1000, "line": 7, "generation": 1 }),
        ),
    );
    fixtures.add(
        "DapInlineValueView",
        as_dap::<codedon_api::DapInlineValueView>(
            "DapInlineValueView",
            serde_json::json!({
                "line": 7,
                "text": "items = [1, 2, 3]",
                "name": "items",
                "evaluated": false,
            }),
        ),
    );
    fixtures.add(
        "DapInlineValuesResponse",
        as_dap::<codedon_api::DapInlineValuesResponse>(
            "DapInlineValuesResponse",
            serde_json::json!({
                "frame": 1000,
                "values": [{
                    "line": 7,
                    "text": "items = [1, 2, 3]",
                    "name": "items",
                    "evaluated": false,
                }],
                "generation": 1,
            }),
        ),
    );
    fixtures.add(
        "DapRunToCursorRequest",
        as_dap::<codedon_api::DapRunToCursorRequest>(
            "DapRunToCursorRequest",
            serde_json::json!({
                "path": "src/main.py",
                "line": 12,
                "thread": 1,
                "generation": 1,
                "source_sha256": "a".repeat(64),
            }),
        ),
    );
    fixtures.add(
        "DapRunToCursorResponse",
        as_dap::<codedon_api::DapRunToCursorResponse>(
            "DapRunToCursorResponse",
            serde_json::json!({
                "session": "dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
                "state": "running",
                "path": "src/main.py",
                "line": 12,
                "verified_line": 12,
                "generation": 1,
            }),
        ),
    );
    fixtures.add(
        "DapThreadsResponse",
        as_dap::<codedon_api::DapThreadsResponse>(
            "DapThreadsResponse",
            serde_json::json!({
                "threads": [{ "id": 1, "name": "MainThread" }],
                "generation": 1,
            }),
        ),
    );
    fixtures.add(
        "DapThreadView",
        as_dap::<codedon_api::DapThreadView>(
            "DapThreadView",
            serde_json::json!({ "id": 1, "name": "MainThread" }),
        ),
    );
    fixtures.add(
        "DapStackQuery",
        as_dap::<codedon_api::DapStackQuery>(
            "DapStackQuery",
            serde_json::json!({ "thread": 1, "start": 0, "levels": 20 }),
        ),
    );
    fixtures.add(
        "DapStackResponse",
        as_dap::<codedon_api::DapStackResponse>(
            "DapStackResponse",
            serde_json::json!({
                "frames": [{
                    "id": 1000,
                    "name": "main",
                    "path": "src/main.py",
                    "source_reference": 42,
                    "line": 7,
                    "column": 1,
                }],
                "total_frames": 2,
                "generation": 1,            }),
        ),
    );
    fixtures.add(
        "DapFrameView",
        as_dap::<codedon_api::DapFrameView>(
            "DapFrameView",
            serde_json::json!({
                "id": 1000,
                "name": "main",
                "path": "src/main.py",
                "source_reference": 42,
                "line": 7,
                "column": 1,
            }),
        ),
    );
    fixtures.add(
        "DapScopesQuery",
        as_dap::<codedon_api::DapScopesQuery>(
            "DapScopesQuery",
            serde_json::json!({ "frame": 1000 }),
        ),
    );
    fixtures.add(
        "DapScopesResponse",
        as_dap::<codedon_api::DapScopesResponse>(
            "DapScopesResponse",
            serde_json::json!({
                "frame": 1000,
                "scopes": [{
                    "name": "Locals",
                    "variables_reference": 100,
                    "named_variables": 3,
                    "expensive": false,
                }],
                "generation": 1,
            }),
        ),
    );
    fixtures.add(
        "DapScopeView",
        as_dap::<codedon_api::DapScopeView>(
            "DapScopeView",
            serde_json::json!({
                "name": "Locals",
                "variables_reference": 100,
                "named_variables": 3,
                "indexed_variables": 0,
                "expensive": false,
            }),
        ),
    );
    fixtures.add(
        "DapVariablesQuery",
        as_dap::<codedon_api::DapVariablesQuery>(
            "DapVariablesQuery",
            serde_json::json!({
                "reference": 100,
                "filter": "named",
                "start": 0,
                "count": 100,
                "generation": 1,
            }),
        ),
    );
    fixtures.add(
        "DapVariablesResponse",
        as_dap::<codedon_api::DapVariablesResponse>(
            "DapVariablesResponse",
            serde_json::json!({
                "reference": 100,
                "start": 0,
                "variables": [{
                    "name": "items",
                    "value": "[1, 2, 3]",
                    "type": "list",
                    "variables_reference": 101,
                    "named_variables": 3,
                    "indexed_variables": 3,
                    "truncated": false,
                }],
                "more": false,
                "generation": 1,
            }),
        ),
    );
    fixtures.add(
        "DapVariableView",
        as_dap::<codedon_api::DapVariableView>(
            "DapVariableView",
            serde_json::json!({
                "name": "s",
                "value": "'hello'",
                "type": "str",
                "variables_reference": 0,
                "truncated": false,
            }),
        ),
    );
    fixtures.add(
        "DapEvaluateRequest",
        as_dap::<codedon_api::DapEvaluateRequest>(
            "DapEvaluateRequest",
            serde_json::json!({
                "expression": "len(items)",
                "frame": 1000,
                "context": "repl",
            }),
        ),
    );
    fixtures.add(
        "DapEvaluateResponse",
        as_dap::<codedon_api::DapEvaluateResponse>(
            "DapEvaluateResponse",
            serde_json::json!({
                "expression": "len(items)",
                "success": true,
                "result": "3",
                "type": "int",
                "variables_reference": 0,
            }),
        ),
    );
    fixtures.add(
        "DapStepRequest",
        as_dap::<codedon_api::DapStepRequest>(
            "DapStepRequest",
            serde_json::json!({ "kind": "step_in", "thread": 1 }),
        ),
    );
    fixtures.add(
        "DapStepResponse",
        as_dap::<codedon_api::DapStepResponse>(
            "DapStepResponse",
            serde_json::json!({
                "session": "dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
                "state": "running",
                "generation": 2,
            }),
        ),
    );
    fixtures.add(
        "DapRestartResponse",
        as_dap::<codedon_api::DapRestartResponse>(
            "DapRestartResponse",
            serde_json::json!({ "session": dap_session_view_value() }),
        ),
    );
    fixtures.add(
        "DapSourceRequest",
        as_dap::<codedon_api::DapSourceRequest>(
            "DapSourceRequest",
            serde_json::json!({ "source_reference": 42 }),
        ),
    );
    fixtures.add(
        "DapSourceResponse",
        as_dap::<codedon_api::DapSourceResponse>(
            "DapSourceResponse",
            serde_json::json!({
                "source_reference": 42,
                "content": "print('hi')\n",
                "mime_type": "text/x-python",
                "truncated": false,
            }),
        ),
    );
    // ── phase B4b (schema revision 19): debugger depth ────────────────────────────────────
    fixtures.add(
        "DapSetVariableRequest",
        as_dap::<codedon_api::DapSetVariableRequest>(
            "DapSetVariableRequest",
            serde_json::json!({
                "reference": 100,
                "name": "items",
                "value": "[1, 2, 3, 4]",
                "generation": 1,
            }),
        ),
    );
    fixtures.add(
        "DapSetVariableResponse",
        as_dap::<codedon_api::DapSetVariableResponse>(
            "DapSetVariableResponse",
            serde_json::json!({
                "reference": 100,
                "name": "items",
                "value": "[1, 2, 3, 4]",
                "type": "list",
                "variables_reference": 101,
                "generation": 1,
            }),
        ),
    );
    fixtures.add(
        "DapExceptionFilterOption",
        as_dap::<codedon_api::DapExceptionFilterOption>(
            "DapExceptionFilterOption",
            serde_json::json!({ "filter": "raised", "condition": "x > 0" }),
        ),
    );
    fixtures.add(
        "DapExceptionBreakpointsRequest",
        as_dap::<codedon_api::DapExceptionBreakpointsRequest>(
            "DapExceptionBreakpointsRequest",
            serde_json::json!({
                "filters": ["uncaught"],
                "filter_options": [{ "filter": "raised", "condition": "x > 0" }],
            }),
        ),
    );
    fixtures.add(
        "DapExceptionBreakpointsResponse",
        as_dap::<codedon_api::DapExceptionBreakpointsResponse>(
            "DapExceptionBreakpointsResponse",
            serde_json::json!({
                "filters": ["uncaught"],
                "filter_options": [{ "filter": "raised", "condition": "x > 0" }],
                "generation": 1,
            }),
        ),
    );
    fixtures.add(
        "DapFunctionBreakpointInput",
        as_dap::<codedon_api::DapFunctionBreakpointInput>(
            "DapFunctionBreakpointInput",
            serde_json::json!({
                "name": "main",
                "condition": "x > 1",
                "hit_condition": "2",
            }),
        ),
    );
    fixtures.add(
        "DapFunctionBreakpointView",
        as_dap::<codedon_api::DapFunctionBreakpointView>(
            "DapFunctionBreakpointView",
            serde_json::json!({
                "name": "main",
                "condition": "x > 1",
                "hit_condition": "2",
                "verified": true,
                "message": null,
                "adapter_id": 3,
                "line": 4,
            }),
        ),
    );
    fixtures.add(
        "DapFunctionBreakpointsRequest",
        as_dap::<codedon_api::DapFunctionBreakpointsRequest>(
            "DapFunctionBreakpointsRequest",
            serde_json::json!({ "breakpoints": [{ "name": "main" }] }),
        ),
    );
    fixtures.add(
        "DapFunctionBreakpointsResponse",
        as_dap::<codedon_api::DapFunctionBreakpointsResponse>(
            "DapFunctionBreakpointsResponse",
            serde_json::json!({
                "breakpoints": [{ "name": "main", "verified": true, "adapter_id": 3, "line": 4 }],
                "generation": 1,
            }),
        ),
    );
    fixtures.add(
        "DapImportSourceView",
        as_dap::<codedon_api::DapImportSourceView>(
            "DapImportSourceView",
            serde_json::json!({
                "path": ".vscode/launch.json",
                "kind": "vscode",
                "present": true,
                "configs": 1,
                "compounds": 1,
            }),
        ),
    );
    fixtures.add(
        "DapImportedConfigView",
        as_dap::<codedon_api::DapImportedConfigView>(
            "DapImportedConfigView",
            serde_json::json!({
                "name": "Python: main.py",
                "adapter": "python",
                "request": "launch",
                "config": { "program": "src/main.py" },
                "source": ".vscode/launch.json",
            }),
        ),
    );
    fixtures.add(
        "DapConfigImportRequest",
        as_dap::<codedon_api::DapConfigImportRequest>(
            "DapConfigImportRequest",
            serde_json::json!({ "workspace": workspace_id().as_str() }),
        ),
    );
    fixtures.add(
        "DapConfigImportResponse",
        as_dap::<codedon_api::DapConfigImportResponse>(
            "DapConfigImportResponse",
            serde_json::json!({
                "workspace": workspace_id().as_str(),
                "sources": [{
                    "path": ".vscode/launch.json",
                    "kind": "vscode",
                    "present": true,
                    "configs": 1,
                    "compounds": 1,
                }],
                "imported": [{
                    "name": "Python: main.py",
                    "adapter": "python",
                    "request": "launch",
                    "config": { "program": "src/main.py" },
                    "source": ".vscode/launch.json",
                }],
                "compounds": [{
                    "name": "Full stack",
                    "configurations": ["Python: main.py"],
                    "source": ".vscode/launch.json",
                }],
                "skipped": ["cppdbg: adapter type `cppdbg` has no registry adapter"],
                "config": {
                    "workspace": workspace_id().as_str(),
                    "launch_configs": [{
                        "name": "Python: main.py",
                        "adapter": "python",
                        "request": "launch",
                        "config": { "program": "src/main.py" },
                    }],
                    "last": "Python: main.py",
                    "watches": [],
                    "breakpoints": [],
                    "adapter_overrides": [],
                    "exception_filters": [],
                    "function_breakpoints": [],
                    "detected": [],
                },
            }),
        ),
    );

    // ── compounds (schema revision 45) ──────────────────────────────────────────────────────
    fixtures.add(
        "DapCompoundView",
        codedon_api::DapCompoundView {
            name: "Full stack".to_string(),
            configurations: vec!["Python: main.py".to_string(), "C++: native".to_string()],
        },
    );
    fixtures.add(
        "DapImportedCompoundView",
        codedon_api::DapImportedCompoundView {
            name: "Full stack".to_string(),
            configurations: vec!["Python: main.py".to_string()],
            source: ".vscode/launch.json".to_string(),
        },
    );
    fixtures.add(
        "DapCompoundStartRequest",
        codedon_api::DapCompoundStartRequest {
            workspace: workspace_id(),
            name: "Full stack".to_string(),
            breakpoints: vec![codedon_api::DapBreakpointsRequest {
                path: RootRelativePath::parse("src/main.py").expect("relative path"),
                breakpoints: vec![codedon_api::DapBreakpointInput {
                    line: 7,
                    column: None,
                    condition: None,
                    hit_condition: None,
                    log_message: None,
                    enabled: true,
                }],
                source_sha256: None,
            }],
            watches: vec!["len(items)".to_string()],
            file: Some(RootRelativePath::parse("src/main.py").expect("relative path")),
            exception_filters: vec!["uncaught".to_string()],
            exception_filter_options: vec![codedon_api::DapExceptionFilterOption {
                filter: "uncaught".to_string(),
                condition: Some("x > 0".to_string()),
            }],
            function_breakpoints: vec![codedon_api::DapFunctionBreakpointInput {
                name: "main".to_string(),
                condition: None,
                hit_condition: None,
            }],
        },
    );
    fixtures.add(
        "DapCompoundErrorView",
        codedon_api::DapCompoundErrorView {
            code: ErrorCode::DapSessionLimit,
            message: "the debug session cap is reached".to_string(),
        },
    );
    fixtures.add(
        "DapCompoundConfigResultView",
        codedon_api::DapCompoundConfigResultView {
            configuration: "Python: main.py".to_string(),
            session: Some(dap_session_id()),
            error: None,
        },
    );
    fixtures.add(
        "DapCompoundStartResponse",
        codedon_api::DapCompoundStartResponse {
            workspace: workspace_id(),
            compound: "Full stack".to_string(),
            results: vec![
                codedon_api::DapCompoundConfigResultView {
                    configuration: "Python: main.py".to_string(),
                    session: Some(dap_session_id()),
                    error: None,
                },
                codedon_api::DapCompoundConfigResultView {
                    configuration: "C++: native".to_string(),
                    session: None,
                    error: Some(codedon_api::DapCompoundErrorView {
                        code: ErrorCode::DapAdapterNotFound,
                        message: "no usable debug adapter \"codelldb\": not_installed".to_string(),
                    }),
                },
            ],
        },
    );

    // ── phase B5: tasks, tools, convert, security and recipes (schema revision 12) ─────────
    fixtures.add(
        "TaskListQuery",
        codedon_api::TaskListQuery {
            root: "workspace:ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string(),
            refresh: Some(true),
        },
    );
    fixtures.add("TaskView", b5_task());
    fixtures.add(
        "TaskListResponse",
        codedon_api::TaskListResponse {
            root: "workspace:ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string(),
            root_kind: "workspace".to_string(),
            root_name: "app".to_string(),
            detected_from: vec!["Cargo.toml".to_string(), "justfile".to_string()],
            tasks: vec![b5_task()],
            warnings: vec!["`.codedon/tasks.json` is invalid and was ignored".to_string()],
            generated_at: timestamp().format(),
            cached: false,
        },
    );
    fixtures.add(
        "TaskRunRequest",
        codedon_api::TaskRunRequest {
            root: "workspace:ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string(),
            task_id: "cargo:test".to_string(),
            args: vec![
                String::new(),
                "; rm -rf /".to_string(),
                "--release".to_string(),
            ],
        },
    );
    fixtures.add(
        "TaskStartResponse",
        codedon_api::TaskStartResponse {
            job: job_view(),
            task: b5_task(),
        },
    );
    fixtures.add(
        "ToolsQuery",
        codedon_api::ToolsQuery {
            refresh: Some(true),
        },
    );
    fixtures.add("ToolDocView", b5_tool_doc());
    fixtures.add("ToolActionView", b5_tool_action());
    fixtures.add("ToolRunView", b5_tool_run());
    fixtures.add("ToolView", b5_tool());
    fixtures.add(
        "ToolsResponse",
        codedon_api::ToolsResponse {
            tools: vec![b5_tool()],
            generated_at: timestamp().format(),
            cached: false,
            environment: [("node".to_string(), "26.13.0".to_string())]
                .into_iter()
                .collect(),
        },
    );
    fixtures.add(
        "ToolRunRequest",
        codedon_api::ToolRunRequest {
            action: "analyze".to_string(),
            root: Some("workspace:ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string()),
            confirm: None,
            allow_network: false,
            wait: true,
        },
    );
    fixtures.add(
        "ToolRunResponse",
        codedon_api::ToolRunResponse {
            tool: "rust-anything".to_string(),
            action: "analyze".to_string(),
            job: job_view(),
            result: Some(serde_json::json!({"plan_source": "json", "units": 3})),
        },
    );
    fixtures.add(
        "ToolConsentRequest",
        codedon_api::ToolConsentRequest {
            tool: "rea".to_string(),
            action: "grant".to_string(),
        },
    );
    fixtures.add(
        "ToolConsentResponse",
        codedon_api::ToolConsentResponse {
            tool: "rea".to_string(),
            granted: true,
            tier: "mutating".to_string(),
        },
    );
    fixtures.add(
        "ConvertTargetView",
        codedon_api::ConvertTargetView {
            id: "md".to_string(),
            label: "Markdown".to_string(),
            from: vec!["docx".to_string(), "md".to_string(), "html".to_string()],
        },
    );
    fixtures.add(
        "ConvertCapabilitiesResponse",
        codedon_api::ConvertCapabilitiesResponse {
            server: serde_json::json!({"name": "fmtmcp", "version": "2.0.0"}),
            tools: [
                "fmt_detect",
                "fmt_inspect",
                "fmt_extract_text",
                "fmt_convert",
                "fmt_capabilities",
            ]
            .iter()
            .map(|tool| (*tool).to_string())
            .collect(),
            targets: vec![codedon_api::ConvertTargetView {
                id: "md".to_string(),
                label: "Markdown".to_string(),
                from: vec!["docx".to_string(), "md".to_string(), "html".to_string()],
            }],
            capabilities: serde_json::json!({"tools": []}),
            available: true,
            unavailable_reason: None,
        },
    );
    fixtures.add(
        "ConvertDroppedView",
        codedon_api::ConvertDroppedView {
            kind: "notes".to_string(),
            reason: "footnotes are not represented in the target".to_string(),
        },
    );
    fixtures.add(
        "ConvertRequest",
        codedon_api::ConvertRequest {
            root: "workspace:ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string(),
            filename: "report.docx".to_string(),
            target: "md".to_string(),
            content_base64: "UEsDBAoAAAAA".to_string(),
        },
    );
    fixtures.add(
        "ConvertResponse",
        codedon_api::ConvertResponse {
            ok: true,
            target: "md".to_string(),
            filename: "report.md".to_string(),
            content: "# Title\n\nBody text.\n".to_string(),
            dropped: vec![codedon_api::ConvertDroppedView {
                kind: "notes".to_string(),
                reason: "footnotes are not represented in the target".to_string(),
            }],
            report: serde_json::json!({"paragraphs": 2}),
            bytes: 18,
            server_version: "2.0.0".to_string(),
        },
    );
    fixtures.add(
        "SecurityScanQuery",
        codedon_api::SecurityScanQuery {
            root: "workspace:ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string(),
        },
    );
    fixtures.add(
        "SecurityScanRequest",
        codedon_api::SecurityScanRequest {
            root: "workspace:ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string(),
        },
    );
    fixtures.add(
        "SecurityFindingView",
        codedon_api::SecurityFindingView {
            path: "src/config.rs".to_string(),
            kind: "content".to_string(),
            line: 42,
            rule: "aws_access_key_id".to_string(),
        },
    );
    fixtures.add(
        "SecuritySkippedView",
        codedon_api::SecuritySkippedView {
            path: "assets/logo.bin".to_string(),
            reason: "binary".to_string(),
        },
    );
    fixtures.add(
        "SecurityScanResponse",
        codedon_api::SecurityScanResponse {
            root: "workspace:ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string(),
            findings: vec![codedon_api::SecurityFindingView {
                path: "src/config.rs".to_string(),
                kind: "content".to_string(),
                line: 42,
                rule: "aws_access_key_id".to_string(),
            }],
            total: 1,
            scanned_files: 312,
            skipped: vec![codedon_api::SecuritySkippedView {
                path: "assets/logo.bin".to_string(),
                reason: "binary".to_string(),
            }],
            skipped_total: 1,
            truncated: false,
            scanned_at: timestamp().format(),
            notice: "findings carry a path, kind and line; the matched text is never returned"
                .to_string(),
        },
    );
    fixtures.add(
        "RecipeListQuery",
        codedon_api::RecipeListQuery {
            refresh: Some(true),
        },
    );
    fixtures.add("RecipeRunView", b5_recipe_run());
    fixtures.add("RecipeView", b5_recipe());
    fixtures.add(
        "RecipeListResponse",
        codedon_api::RecipeListResponse {
            recipes: vec![b5_recipe()],
            root_configured: true,
            note: None,
            generated_at: timestamp().format(),
        },
    );
    fixtures.add(
        "RecipeRunRequest",
        codedon_api::RecipeRunRequest {
            wait: true,
            allow_network: false,
            confirm: Some("call".to_string()),
        },
    );
    fixtures.add(
        "RecipeRunResponse",
        codedon_api::RecipeRunResponse {
            recipe: b5_recipe(),
            job: job_view(),
            evidence_path: Some("evidence/recipes/psd-roundtrip-run1.json".to_string()),
        },
    );
    fixtures.add(
        "RecipeDetailResponse",
        codedon_api::RecipeDetailResponse {
            recipe: b5_recipe(),
            readme: "# psd-roundtrip\n\nProves a PSD payload round-trips.\n".to_string(),
            provenance: vec!["vendor/craft-psd".to_string()],
        },
    );
    fixtures.add(
        "ScaffoldRequest",
        codedon_api::ScaffoldRequest {
            root: "workspace:ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string(),
            project: "my-project".to_string(),
            picks: vec!["craft-psd".to_string(), "craft-image-codecs".to_string()],
            name: Some("my-project".to_string()),
            ci: true,
            check: true,
            force: false,
            offline: true,
            wait: true,
            confirm: Some("call".to_string()),
        },
    );
    fixtures.add(
        "ScaffoldResponse",
        codedon_api::ScaffoldResponse {
            job: job_view(),
            outcome: Some(serde_json::json!({"check": "pass", "ok": true})),
        },
    );
    fixtures.add(
        "VendRequest",
        codedon_api::VendRequest {
            root: "workspace:ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string(),
            dest: "vendor/craft-psd".to_string(),
            force: false,
            wait: true,
            confirm: Some("call".to_string()),
        },
    );
    fixtures.add(
        "VendResponse",
        codedon_api::VendResponse {
            job: job_view(),
            outcome: Some(serde_json::json!({"crates": ["craft-psd"], "ok": true})),
        },
    );
    fixtures.add(
        "ToolStatusEventPayload",
        codedon_model::ToolStatusEventPayload {
            tool: "rust-anything".to_string(),
            status: "needs_build".to_string(),
            source: "configured".to_string(),
            version: None,
        },
    );
    fixtures.add(
        "ToolConsentEventPayload",
        codedon_model::ToolConsentEventPayload {
            tool: "rea".to_string(),
            granted: true,
            tier: "mutating".to_string(),
        },
    );

    // ── phase B8.1 (schema revision 15): the git/SCM surface ─────────────────────────────
    fixtures.add(
        "GitStatusQuery",
        codedon_api::git::GitStatusQuery {
            workspace: workspace_id(),
        },
    );
    fixtures.add(
        "GitFileStatusView",
        codedon_api::git::GitFileStatusView::Modified,
    );
    fixtures.add(
        "GitStatusFileView",
        codedon_api::git::GitStatusFileView {
            path: relative_path(),
            old_path: None,
            status: codedon_api::git::GitFileStatusView::Modified,
            staged: true,
        },
    );
    fixtures.add(
        "GitStatusSummaryView",
        codedon_api::git::GitStatusSummaryView {
            changed: 3,
            staged: 1,
            untracked: 1,
        },
    );
    fixtures.add(
        "GitStatusResponse",
        codedon_api::git::GitStatusResponse {
            workspace: workspace_id(),
            branch: Some("main".to_string()),
            upstream: Some("origin/main".to_string()),
            ahead: 2,
            behind: 0,
            clean: false,
            files: vec![
                codedon_api::git::GitStatusFileView {
                    path: relative_path(),
                    old_path: None,
                    status: codedon_api::git::GitFileStatusView::Modified,
                    staged: true,
                },
                codedon_api::git::GitStatusFileView {
                    path: RootRelativePath::parse("README.md").expect("path"),
                    old_path: None,
                    status: codedon_api::git::GitFileStatusView::Modified,
                    staged: false,
                },
            ],
            summary: codedon_api::git::GitStatusSummaryView {
                changed: 2,
                staged: 1,
                untracked: 0,
            },
            state_sha256: digest(),
            staged_sha256: Some(digest()),
        },
    );
    fixtures.add(
        "GitDiffQuery",
        codedon_api::git::GitDiffQuery {
            workspace: workspace_id(),
            path: relative_path(),
            staged: false,
            context: Some(3),
        },
    );
    fixtures.add(
        "GitHunkLineKindView",
        codedon_api::git::GitHunkLineKindView::Added,
    );
    fixtures.add(
        "GitHunkLineView",
        codedon_api::git::GitHunkLineView {
            kind: codedon_api::git::GitHunkLineKindView::Added,
            text: "    new();".to_string(),
            no_newline: false,
        },
    );
    fixtures.add("GitHunkView", git_hunk_view());
    fixtures.add(
        "GitDiffResponse",
        codedon_api::git::GitDiffResponse {
            workspace: workspace_id(),
            path: relative_path(),
            staged: false,
            patch: "diff --git a/src/main.rs b/src/main.rs\n@@ -10,3 +10,4 @@\n".to_string(),
            binary: false,
            truncated: false,
            bytes: 68,
            base_sha256: digest(),
            hunks: vec![git_hunk_view()],
        },
    );
    fixtures.add(
        "GitCommitCompareQuery",
        codedon_api::git::GitCommitCompareQuery {
            workspace: workspace_id(),
            from: "HEAD~1".to_string(),
            to: "HEAD".to_string(),
        },
    );
    fixtures.add(
        "GitCommitCompareFileView",
        codedon_api::git::GitCommitCompareFileView {
            path: relative_path(),
            old_path: None,
            status: codedon_api::git::GitFileStatusView::Modified,
        },
    );
    fixtures.add(
        "GitCommitCompareResponse",
        codedon_api::git::GitCommitCompareResponse {
            workspace: workspace_id(),
            from: "HEAD~1".to_string(),
            to: "HEAD".to_string(),
            files: vec![codedon_api::git::GitCommitCompareFileView {
                path: relative_path(),
                old_path: None,
                status: codedon_api::git::GitFileStatusView::Modified,
            }],
            files_truncated: false,
            patch: "diff --git a/src/main.rs b/src/main.rs\n@@ -1 +1 @@\n".to_string(),
            truncated: false,
            bytes: 49,
        },
    );
    fixtures.add(
        "GitHunksQuery",
        codedon_api::git::GitHunksQuery {
            workspace: workspace_id(),
        },
    );
    fixtures.add(
        "GitAttributionConfidenceView",
        codedon_api::git::GitAttributionConfidenceView::Likely,
    );
    fixtures.add(
        "GitHunkFileView",
        codedon_api::git::GitHunkFileView {
            path: relative_path(),
            old_path: None,
            status: codedon_api::git::GitFileStatusView::Modified,
            staged: false,
            added: 2,
            removed: 1,
            binary: false,
            truncated: false,
            base_sha256: digest(),
            hunks: vec![git_hunk_view()],
            agent_session: Some(session_id().to_string()),
            agent_session_confidence: Some(codedon_api::git::GitAttributionConfidenceView::Likely),
            agent_session_source: Some("tool_call".to_string()),
            agent_session_at: Some(timestamp().format()),
        },
    );
    fixtures.add(
        "GitHunksLimitsView",
        codedon_api::git::GitHunksLimitsView {
            files: 500,
            hunks: 2_000,
            patch_bytes: 524_288,
        },
    );
    fixtures.add(
        "GitAttributionView",
        codedon_api::git::GitAttributionView {
            source: "heuristic".to_string(),
            rows: 1,
            note: "a hint, not proof".to_string(),
        },
    );
    fixtures.add(
        "GitHunksResponse",
        codedon_api::git::GitHunksResponse {
            workspace: workspace_id(),
            branch: Some("main".to_string()),
            files: vec![codedon_api::git::GitHunkFileView {
                path: relative_path(),
                old_path: None,
                status: codedon_api::git::GitFileStatusView::Modified,
                staged: false,
                added: 2,
                removed: 1,
                binary: false,
                truncated: false,
                base_sha256: digest(),
                hunks: vec![git_hunk_view()],
                agent_session: None,
                agent_session_confidence: None,
                agent_session_source: None,
                agent_session_at: None,
            }],
            total_hunks: 1,
            files_total: 1,
            files_truncated: false,
            hunks_truncated: false,
            limits: codedon_api::git::GitHunksLimitsView {
                files: 500,
                hunks: 2_000,
                patch_bytes: 524_288,
            },
            attribution: codedon_api::git::GitAttributionView {
                source: "heuristic".to_string(),
                rows: 0,
                note: "a hint, not proof".to_string(),
            },
            generated_at: timestamp(),
        },
    );
    fixtures.add(
        "GitHunkDecisionView",
        codedon_api::git::GitHunkDecisionView::Stage,
    );
    fixtures.add(
        "GitDecisionTargetView",
        codedon_api::git::GitDecisionTargetView::Index,
    );
    fixtures.add(
        "GitHunkDecisionRequest",
        codedon_api::git::GitHunkDecisionRequest {
            workspace: workspace_id(),
            path: relative_path(),
            hunk_id: "a".repeat(40),
            decision: codedon_api::git::GitHunkDecisionView::Discard,
            base_sha256: Some(digest()),
        },
    );
    fixtures.add(
        "GitHunkDecisionResponse",
        codedon_api::git::GitHunkDecisionResponse {
            workspace: workspace_id(),
            path: relative_path(),
            hunk_id: "a".repeat(40),
            decision: codedon_api::git::GitHunkDecisionView::Stage,
            applied: true,
            already_staged: false,
            staged: false,
            target: codedon_api::git::GitDecisionTargetView::Index,
            hunk: git_hunk_view(),
        },
    );
    fixtures.add(
        "GitPathTarget",
        codedon_api::git::GitPathTarget {
            path: relative_path(),
            base_sha256: Some(digest()),
        },
    );
    fixtures.add(
        "GitStageRequest",
        codedon_api::git::GitStageRequest {
            workspace: workspace_id(),
            paths: vec![codedon_api::git::GitPathTarget {
                path: relative_path(),
                base_sha256: None,
            }],
        },
    );
    fixtures.add(
        "GitStageResponse",
        codedon_api::git::GitStageResponse {
            workspace: workspace_id(),
            staged: vec![relative_path()],
        },
    );
    fixtures.add(
        "GitUnstageRequest",
        codedon_api::git::GitUnstageRequest {
            workspace: workspace_id(),
            paths: vec![codedon_api::git::GitPathTarget {
                path: relative_path(),
                base_sha256: None,
            }],
        },
    );
    fixtures.add(
        "GitUnstageResponse",
        codedon_api::git::GitUnstageResponse {
            workspace: workspace_id(),
            unstaged: vec![relative_path()],
        },
    );
    fixtures.add(
        "GitCommitRequest",
        codedon_api::git::GitCommitRequest {
            workspace: workspace_id(),
            message: "fix the header split".to_string(),
            amend: false,
            paths: Vec::new(),
            base_sha256: Some(digest()),
        },
    );
    fixtures.add(
        "GitCommitResponse",
        codedon_api::git::GitCommitResponse {
            workspace: workspace_id(),
            commit: "d".repeat(40),
            summary: "fix the header split".to_string(),
            files_changed: 2,
            amended: false,
        },
    );
    fixtures.add(
        "GitCheckoutRequest",
        codedon_api::git::GitCheckoutRequest {
            workspace: workspace_id(),
            branch: "feature/scm".to_string(),
            create: true,
            base_sha256: Some(digest()),
        },
    );
    fixtures.add(
        "GitCheckoutResponse",
        codedon_api::git::GitCheckoutResponse {
            workspace: workspace_id(),
            branch: Some("feature/scm".to_string()),
            created: true,
        },
    );
    fixtures.add(
        "GitLogQuery",
        codedon_api::git::GitLogQuery {
            workspace: workspace_id(),
            limit: Some(20),
        },
    );
    fixtures.add(
        "GitCommitView",
        codedon_api::git::GitCommitView {
            sha: "d".repeat(40),
            short: "ddddddd".to_string(),
            author: "Codedon Test".to_string(),
            date: "2026-12-02T11:41:42+00:00".to_string(),
            subject: "fix the header split".to_string(),
        },
    );
    fixtures.add(
        "GitLogResponse",
        codedon_api::git::GitLogResponse {
            workspace: workspace_id(),
            commits: vec![codedon_api::git::GitCommitView {
                sha: "d".repeat(40),
                short: "ddddddd".to_string(),
                author: "Codedon Test".to_string(),
                date: "2026-12-02T11:41:42+00:00".to_string(),
                subject: "fix the header split".to_string(),
            }],
        },
    );
    fixtures.add(
        "GitBranchesQuery",
        codedon_api::git::GitBranchesQuery {
            workspace: workspace_id(),
        },
    );
    fixtures.add(
        "GitBranchView",
        codedon_api::git::GitBranchView {
            name: "main".to_string(),
            upstream: Some("origin/main".to_string()),
            ahead: 2,
            behind: 0,
            current: true,
        },
    );
    fixtures.add(
        "GitBranchesResponse",
        codedon_api::git::GitBranchesResponse {
            workspace: workspace_id(),
            current: Some("main".to_string()),
            locals: vec![codedon_api::git::GitBranchView {
                name: "main".to_string(),
                upstream: Some("origin/main".to_string()),
                ahead: 2,
                behind: 0,
                current: true,
            }],
            remotes: vec![codedon_api::git::GitRemoteBranchView {
                name: "origin/main".to_string(),
                remote: "origin".to_string(),
                branch: "main".to_string(),
                ahead: 2,
                behind: 0,
            }],
        },
    );
    // Gap phase (schema revision 27): the per-line decision and the SCM inspector's two tabs.
    fixtures.add(
        "GitLineSelectionView",
        codedon_api::git::GitLineSelectionView {
            hunk_id: "a".repeat(40),
            lines: vec![2, 3],
        },
    );
    fixtures.add(
        "GitLineDecisionRequest",
        codedon_api::git::GitLineDecisionRequest {
            workspace: workspace_id(),
            path: relative_path(),
            staged: false,
            base_sha256: digest(),
            decision: codedon_api::git::GitHunkDecisionView::Stage,
            selection: vec![codedon_api::git::GitLineSelectionView {
                hunk_id: "a".repeat(40),
                lines: vec![2],
            }],
        },
    );
    fixtures.add(
        "GitLineDecisionResponse",
        codedon_api::git::GitLineDecisionResponse {
            workspace: workspace_id(),
            path: relative_path(),
            decision: codedon_api::git::GitHunkDecisionView::Stage,
            applied: true,
            target: codedon_api::git::GitDecisionTargetView::Index,
            staged: false,
            lines: 1,
        },
    );
    fixtures.add(
        "GitFileEncodingView",
        codedon_api::git::GitFileEncodingView::Utf8,
    );
    fixtures.add(
        "GitSideInfoView",
        codedon_api::git::GitSideInfoView {
            changed: true,
            status: codedon_api::git::GitFileStatusView::Modified,
            added: 2,
            removed: 1,
        },
    );
    fixtures.add(
        "GitInfoQuery",
        codedon_api::git::GitInfoQuery {
            workspace: workspace_id(),
            path: relative_path(),
        },
    );
    fixtures.add(
        "GitFileInfoResponse",
        codedon_api::git::GitFileInfoResponse {
            workspace: workspace_id(),
            path: relative_path(),
            status: codedon_api::git::GitFileStatusView::Modified,
            language: Some("rust".to_string()),
            size: 1234,
            binary: false,
            encoding: codedon_api::git::GitFileEncodingView::Utf8,
            staged: codedon_api::git::GitSideInfoView {
                changed: true,
                status: codedon_api::git::GitFileStatusView::Modified,
                added: 2,
                removed: 1,
            },
            unstaged: codedon_api::git::GitSideInfoView {
                changed: false,
                status: codedon_api::git::GitFileStatusView::Unknown,
                added: 0,
                removed: 0,
            },
        },
    );
    fixtures.add(
        "GitOutlineQuery",
        codedon_api::git::GitOutlineQuery {
            workspace: workspace_id(),
            path: relative_path(),
        },
    );
    fixtures.add(
        "GitOutlineSymbolView",
        codedon_api::git::GitOutlineSymbolView {
            name: "Record".to_string(),
            kind: "struct".to_string(),
            container: Some("parser".to_string()),
            line: 10,
            level: 1,
        },
    );
    fixtures.add(
        "GitOutlineResponse",
        codedon_api::git::GitOutlineResponse {
            workspace: workspace_id(),
            path: relative_path(),
            symbols: vec![codedon_api::git::GitOutlineSymbolView {
                name: "Record".to_string(),
                kind: "struct".to_string(),
                container: None,
                line: 10,
                level: 0,
            }],
            source: "tree_sitter".to_string(),
            truncated: false,
        },
    );
    fixtures.add(
        "GitChangedEventPayload",
        codedon_model::GitChangedEventPayload {
            workspace: Some(workspace_id()),
            operation: "hunk_stage".to_string(),
            path: Some(relative_path().as_str().to_string()),
        },
    );

    computer_fixtures(&mut fixtures);
    reposcrap_fixtures(&mut fixtures);
    git_history_fixtures(&mut fixtures);

    fixtures
}

/// Gap phase git-history (schema revision 29): blame, the history graph, one commit's detail,
/// one file at a commit, the remote list and the three network verbs.
fn git_history_fixtures(fixtures: &mut Fixtures) {
    use codedon_api::git::{
        GitBlameLineView, GitBlameQuery, GitBlameResponse, GitCommitDetailResponse,
        GitCommitFileView, GitCommitQuery, GitFileStatusView, GitHistoryCommitView,
        GitHistoryEdgeView, GitHistoryQuery, GitHistoryResponse, GitOperationRequest,
        GitOperationResponse, GitOperationStateView, GitRemoteOperationView, GitRemoteRequest,
        GitRemoteResponse, GitRemoteStepView, GitRemoteView, GitRemotesQuery, GitRemotesResponse,
        GitRevertRequest, GitRevertResponse, GitShowQuery, GitShowResponse, GitStartOperationView,
    };

    let sha = "d".repeat(40);
    let parent = "c".repeat(40);
    let blame_line = GitBlameLineView {
        line: 42,
        commit: sha.clone(),
        short: "ddddddd".to_string(),
        author: "Codedon Test".to_string(),
        author_time: "2026-12-02T11:41:42.000Z".to_string(),
        summary: "fix the header split".to_string(),
        boundary: true,
    };
    let history_commit = GitHistoryCommitView {
        sha: sha.clone(),
        short: "ddddddd".to_string(),
        parents: vec![parent.clone()],
        refs: vec!["HEAD -> main".to_string(), "origin/main".to_string()],
        author: "Codedon Test".to_string(),
        author_email: "test@example.invalid".to_string(),
        author_time: "2026-12-02T11:41:42.000Z".to_string(),
        subject: "fix the header split".to_string(),
        lane: 0,
    };
    let commit_file = GitCommitFileView {
        path: relative_path(),
        old_path: Some(RootRelativePath::parse("src/old.rs").expect("old path")),
        status: GitFileStatusView::Renamed,
        added: Some(3),
        removed: Some(1),
        binary: false,
    };
    let remote = GitRemoteView {
        name: "origin".to_string(),
        url: "https://example.test/org/repo.git".to_string(),
        upstream: Some("origin/main".to_string()),
        ahead: 2,
        behind: 0,
        tracking: vec!["origin/main".to_string()],
    };

    fixtures.add(
        "GitBlameQuery",
        GitBlameQuery {
            workspace: workspace_id(),
            path: relative_path(),
            rev: Some("HEAD~1".to_string()),
        },
    );
    fixtures.add("GitBlameLineView", blame_line.clone());
    fixtures.add(
        "GitBlameResponse",
        GitBlameResponse {
            workspace: workspace_id(),
            path: relative_path(),
            rev: None,
            lines: vec![blame_line],
            total_lines: 42,
            truncated: false,
            binary: false,
        },
    );
    fixtures.add(
        "GitHistoryQuery",
        GitHistoryQuery {
            workspace: workspace_id(),
            branch: Some("main".to_string()),
            path: Some(relative_path()),
            limit: Some(50),
            since: Some("2026-11-01".to_string()),
            until: Some("2026-12-01".to_string()),
        },
    );
    fixtures.add("GitHistoryCommitView", history_commit.clone());
    fixtures.add(
        "GitHistoryEdgeView",
        GitHistoryEdgeView {
            from: 0,
            to: Some(1),
        },
    );
    fixtures.add(
        "GitHistoryResponse",
        GitHistoryResponse {
            workspace: workspace_id(),
            branch: Some("main".to_string()),
            path: None,
            commits: vec![history_commit],
            edges: vec![GitHistoryEdgeView {
                from: 0,
                to: Some(1),
            }],
            lanes: 2,
            truncated: false,
        },
    );
    fixtures.add(
        "GitCommitQuery",
        GitCommitQuery {
            workspace: workspace_id(),
            sha: sha.clone(),
        },
    );
    fixtures.add("GitCommitFileView", commit_file.clone());
    fixtures.add(
        "GitCommitDetailResponse",
        GitCommitDetailResponse {
            workspace: workspace_id(),
            sha: sha.clone(),
            short: "ddddddd".to_string(),
            parents: vec![parent.clone()],
            refs: vec!["HEAD -> main".to_string()],
            author: "Codedon Test".to_string(),
            author_email: "test@example.invalid".to_string(),
            author_time: "2026-12-02T11:41:42.000Z".to_string(),
            subject: "fix the header split".to_string(),
            body: "The header split moved to the parser.".to_string(),
            files: vec![commit_file],
            files_truncated: false,
            files_skipped: 0,
        },
    );
    fixtures.add(
        "GitShowQuery",
        GitShowQuery {
            workspace: workspace_id(),
            sha: sha.clone(),
            path: relative_path(),
        },
    );
    fixtures.add(
        "GitShowResponse",
        GitShowResponse {
            workspace: workspace_id(),
            sha: sha.clone(),
            path: relative_path(),
            text: "fn main() {}\n".to_string(),
            truncated: false,
            binary: false,
        },
    );
    fixtures.add(
        "GitRemotesQuery",
        GitRemotesQuery {
            workspace: workspace_id(),
        },
    );
    fixtures.add("GitRemoteView", remote.clone());
    fixtures.add(
        "GitRemotesResponse",
        GitRemotesResponse {
            workspace: workspace_id(),
            current: Some("main".to_string()),
            remotes: vec![remote],
        },
    );
    fixtures.add("GitRemoteOperationView", GitRemoteOperationView::Push);
    fixtures.add(
        "GitRemoteRequest",
        GitRemoteRequest {
            workspace: workspace_id(),
            remote: Some("origin".to_string()),
            branch: None,
        },
    );
    fixtures.add(
        "GitRemoteStepView",
        GitRemoteStepView {
            stage: "push".to_string(),
            line: "To https://example.test/org/repo.git".to_string(),
        },
    );
    fixtures.add(
        "GitRemoteResponse",
        GitRemoteResponse {
            workspace: workspace_id(),
            operation: GitRemoteOperationView::Push,
            remote: "origin".to_string(),
            branch: Some("main".to_string()),
            ahead: 2,
            behind: 0,
            up_to_date: false,
            updated: true,
            steps: vec![GitRemoteStepView {
                stage: "push".to_string(),
                line: "To https://example.test/org/repo.git".to_string(),
            }],
            steps_truncated: false,
            duration_ms: 812,
        },
    );
    // Gap phase remote jobs & branches (schema revision 31).
    fixtures.add(
        "GitRemoteBranchView",
        codedon_api::git::GitRemoteBranchView {
            name: "origin/main".to_string(),
            remote: "origin".to_string(),
            branch: "main".to_string(),
            ahead: 2,
            behind: 0,
        },
    );
    fixtures.add(
        "GitBranchCreateRequest",
        codedon_api::git::GitBranchCreateRequest {
            workspace: workspace_id(),
            name: "feature/remote-jobs".to_string(),
            start_point: Some("main".to_string()),
        },
    );
    fixtures.add(
        "GitBranchCreateResponse",
        codedon_api::git::GitBranchCreateResponse {
            workspace: workspace_id(),
            branch: "feature/remote-jobs".to_string(),
            current: Some("main".to_string()),
        },
    );
    fixtures.add(
        "GitBranchRenameRequest",
        codedon_api::git::GitBranchRenameRequest {
            workspace: workspace_id(),
            from: "feature/remote-jobs".to_string(),
            to: "feature/remote-jobs-v2".to_string(),
        },
    );
    fixtures.add(
        "GitBranchRenameResponse",
        codedon_api::git::GitBranchRenameResponse {
            workspace: workspace_id(),
            from: "feature/remote-jobs".to_string(),
            to: "feature/remote-jobs-v2".to_string(),
            current: Some("feature/remote-jobs-v2".to_string()),
        },
    );
    fixtures.add(
        "GitBranchDeleteRequest",
        codedon_api::git::GitBranchDeleteRequest {
            workspace: workspace_id(),
            name: "origin/main".to_string(),
            remote_tracking: true,
        },
    );
    fixtures.add(
        "GitBranchDeleteResponse",
        codedon_api::git::GitBranchDeleteResponse {
            workspace: workspace_id(),
            name: "origin/main".to_string(),
            remote_tracking: true,
        },
    );
    fixtures.add(
        "GitBranchUpstreamRequest",
        codedon_api::git::GitBranchUpstreamRequest {
            workspace: workspace_id(),
            branch: Some("main".to_string()),
            upstream: Some("origin/main".to_string()),
        },
    );
    fixtures.add(
        "GitBranchUpstreamResponse",
        codedon_api::git::GitBranchUpstreamResponse {
            workspace: workspace_id(),
            branch: "main".to_string(),
            upstream: Some("origin/main".to_string()),
            current: Some("main".to_string()),
        },
    );
    fixtures.add(
        "GitRemoteRefusalView",
        codedon_api::git::GitRemoteRefusalView {
            code: codedon_api::ErrorCode::GitAuthFailed,
            message: "fatal: Authentication failed for 'https://example.test/org/repo.git/'"
                .to_string(),
            exit_code: Some(128),
            stderr: Some(
                "fatal: Authentication failed for 'https://example.test/org/repo.git/'".to_string(),
            ),
        },
    );
    fixtures.add(
        "GitRemoteJobResponse",
        codedon_api::git::GitRemoteJobResponse {
            workspace: workspace_id(),
            operation: GitRemoteOperationView::Push,
            remote: "origin".to_string(),
            branch: Some("main".to_string()),
            ahead: 2,
            behind: 0,
            job: job_view(),
        },
    );
    fixtures.add(
        "GitRemoteJobResultResponse",
        codedon_api::git::GitRemoteJobResultResponse {
            workspace: workspace_id(),
            operation: GitRemoteOperationView::Push,
            remote: "origin".to_string(),
            branch: Some("main".to_string()),
            job: job_view(),
            settled: true,
            outcome: Some(GitRemoteResponse {
                workspace: workspace_id(),
                operation: GitRemoteOperationView::Push,
                remote: "origin".to_string(),
                branch: Some("main".to_string()),
                ahead: 0,
                behind: 0,
                up_to_date: false,
                updated: true,
                steps: vec![GitRemoteStepView {
                    stage: "push".to_string(),
                    line: "To https://example.test/org/repo.git".to_string(),
                }],
                steps_truncated: false,
                duration_ms: 812,
            }),
            refusal: None,
        },
    );
    // Gap phase tags/worktrees/submodules (the next schema revision).
    let tag = git_tag_view();
    fixtures.add(
        "GitTagsQuery",
        codedon_api::git::GitTagsQuery {
            workspace: workspace_id(),
            remote: Some("origin".to_string()),
        },
    );
    fixtures.add("GitTagView", tag.clone());
    fixtures.add(
        "GitRemoteTagView",
        codedon_api::git::GitRemoteTagView {
            remote: "origin".to_string(),
            name: "v0.2".to_string(),
            target: "d".repeat(40),
            annotated: true,
        },
    );
    fixtures.add(
        "GitTagsResponse",
        codedon_api::git::GitTagsResponse {
            workspace: workspace_id(),
            tags: vec![tag.clone()],
            remote: Some("origin".to_string()),
            remote_tags: vec![codedon_api::git::GitRemoteTagView {
                remote: "origin".to_string(),
                name: "v0.2".to_string(),
                target: "d".repeat(40),
                annotated: true,
            }],
            remote_truncated: false,
        },
    );
    fixtures.add(
        "GitTagCreateRequest",
        codedon_api::git::GitTagCreateRequest {
            workspace: workspace_id(),
            name: "v0.3".to_string(),
            target: Some("main".to_string()),
            message: Some("release 0.3".to_string()),
        },
    );
    fixtures.add(
        "GitTagCreateResponse",
        codedon_api::git::GitTagCreateResponse {
            workspace: workspace_id(),
            tag: tag.clone(),
            annotated: true,
        },
    );
    fixtures.add(
        "GitTagDeleteRequest",
        codedon_api::git::GitTagDeleteRequest {
            workspace: workspace_id(),
            name: "v0.2".to_string(),
        },
    );
    fixtures.add(
        "GitTagDeleteResponse",
        codedon_api::git::GitTagDeleteResponse {
            workspace: workspace_id(),
            name: "v0.2".to_string(),
        },
    );
    let worktree = git_worktree_view();
    fixtures.add(
        "GitWorktreesQuery",
        codedon_api::git::GitWorktreesQuery {
            workspace: workspace_id(),
        },
    );
    fixtures.add("GitWorktreeView", worktree.clone());
    fixtures.add(
        "GitWorktreesResponse",
        codedon_api::git::GitWorktreesResponse {
            workspace: workspace_id(),
            root: "C:/Users/test/AppData/Local/dev.codedon.desktop/data/worktrees".to_string(),
            worktrees: vec![worktree.clone()],
        },
    );
    fixtures.add(
        "GitWorktreeAddRequest",
        codedon_api::git::GitWorktreeAddRequest {
            workspace: workspace_id(),
            path: Some("feature".to_string()),
            branch: Some("feature/wt".to_string()),
            create_branch: true,
            start_point: Some("main".to_string()),
        },
    );
    fixtures.add(
        "GitWorktreeAddResponse",
        codedon_api::git::GitWorktreeAddResponse {
            workspace: workspace_id(),
            worktree: worktree.clone(),
        },
    );
    fixtures.add(
        "GitWorktreeRemoveRequest",
        codedon_api::git::GitWorktreeRemoveRequest {
            workspace: workspace_id(),
            path: "C:/Users/test/AppData/Local/dev.codedon.desktop/data/worktrees/feature"
                .to_string(),
        },
    );
    fixtures.add(
        "GitWorktreeRemoveResponse",
        codedon_api::git::GitWorktreeRemoveResponse {
            workspace: workspace_id(),
            path: "C:/Users/test/AppData/Local/dev.codedon.desktop/data/worktrees/feature"
                .to_string(),
        },
    );
    fixtures.add(
        "GitWorktreePruneRequest",
        codedon_api::git::GitWorktreePruneRequest {
            workspace: workspace_id(),
        },
    );
    fixtures.add(
        "GitWorktreePruneResponse",
        codedon_api::git::GitWorktreePruneResponse {
            workspace: workspace_id(),
            pruned: vec![
                "Removing worktrees/stale: gitdir file points to non-existent location".to_string(),
            ],
        },
    );
    let submodule = git_submodule_view();
    fixtures.add(
        "GitSubmodulesQuery",
        codedon_api::git::GitSubmodulesQuery {
            workspace: workspace_id(),
        },
    );
    fixtures.add(
        "GitSubmoduleStateView",
        codedon_api::git::GitSubmoduleStateView::Initialized,
    );
    fixtures.add("GitSubmoduleView", submodule.clone());
    fixtures.add(
        "GitSubmodulesResponse",
        codedon_api::git::GitSubmodulesResponse {
            workspace: workspace_id(),
            available: true,
            submodules: vec![submodule],
        },
    );
    fixtures.add(
        "GitSubmoduleActionView",
        codedon_api::git::GitSubmoduleActionView::Update,
    );
    fixtures.add(
        "GitSubmoduleActionRequest",
        codedon_api::git::GitSubmoduleActionRequest {
            workspace: workspace_id(),
            path: Some("vendor/thing".to_string()),
        },
    );
    fixtures.add(
        "GitSubmoduleJobResponse",
        codedon_api::git::GitSubmoduleJobResponse {
            workspace: workspace_id(),
            action: codedon_api::git::GitSubmoduleActionView::Update,
            path: Some("vendor/thing".to_string()),
            job: job_view(),
        },
    );

    // ── merge conflicts (gap phase merge-conflict editor, schema revision 33) ───────────────
    fixtures.add(
        "GitConflictOperationView",
        codedon_api::git::GitConflictOperationView::Rebase,
    );
    fixtures.add(
        "GitConflictCodeView",
        codedon_api::git::GitConflictCodeView::BothModified,
    );
    fixtures.add(
        "GitConflictKindView",
        codedon_api::git::GitConflictKindView::Text,
    );
    fixtures.add(
        "GitConflictEolView",
        codedon_api::git::GitConflictEolView::Crlf,
    );
    fixtures.add(
        "GitConflictsQuery",
        codedon_api::git::GitConflictsQuery {
            workspace: workspace_id(),
        },
    );
    fixtures.add(
        "GitConflictFileView",
        codedon_api::git::GitConflictFileView {
            path: relative_path(),
            code: codedon_api::git::GitConflictCodeView::BothModified,
            kind: codedon_api::git::GitConflictKindView::Text,
            worktree_present: true,
        },
    );
    fixtures.add(
        "GitConflictsResponse",
        codedon_api::git::GitConflictsResponse {
            workspace: workspace_id(),
            operation: Some(codedon_api::git::GitConflictOperationView::Rebase),
            files: vec![codedon_api::git::GitConflictFileView {
                path: relative_path(),
                code: codedon_api::git::GitConflictCodeView::BothModified,
                kind: codedon_api::git::GitConflictKindView::Text,
                worktree_present: true,
            }],
            truncated: false,
        },
    );
    fixtures.add(
        "GitConflictDataQuery",
        codedon_api::git::GitConflictDataQuery {
            workspace: workspace_id(),
            path: relative_path(),
        },
    );
    fixtures.add(
        "GitConflictSideView",
        codedon_api::git::GitConflictSideView {
            stage: 2,
            mode: "100644".to_string(),
            oid: "a".repeat(40),
            bytes: 19,
            text: "line 1\nours\nline 3\n".to_string(),
            readable: true,
            binary: false,
            digest: Some(digest()),
            target: None,
        },
    );
    fixtures.add(
        "GitConflictWorktreeView",
        codedon_api::git::GitConflictWorktreeView {
            bytes: 65,
            sha256: digest(),
            text: "line 1\n<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> topic\nline 3\n"
                .to_string(),
            readable: true,
            binary: false,
            bom: false,
            eol: codedon_api::git::GitConflictEolView::Lf,
            trailing_newline: true,
            has_markers: true,
        },
    );
    fixtures.add(
        "GitConflictRegionView",
        codedon_api::git::GitConflictRegionView {
            index: 0,
            start: 7,
            end: 47,
            start_line: 2,
            end_line: 6,
            ours_text: "ours\n".to_string(),
            base_text: Some("base\n".to_string()),
            theirs_text: "theirs\n".to_string(),
        },
    );
    fixtures.add(
        "GitConflictDataResponse",
        codedon_api::git::GitConflictDataResponse {
            workspace: workspace_id(),
            path: relative_path(),
            code: codedon_api::git::GitConflictCodeView::BothModified,
            kind: codedon_api::git::GitConflictKindView::Text,
            operation: Some(codedon_api::git::GitConflictOperationView::Merge),
            base: Some(codedon_api::git::GitConflictSideView {
                stage: 1,
                mode: "100644".to_string(),
                oid: "b".repeat(40),
                bytes: 18,
                text: "line 1\nbase\nline 3\n".to_string(),
                readable: true,
                binary: false,
                digest: Some(digest()),
                target: None,
            }),
            ours: Some(codedon_api::git::GitConflictSideView {
                stage: 2,
                mode: "100644".to_string(),
                oid: "a".repeat(40),
                bytes: 19,
                text: "line 1\nours\nline 3\n".to_string(),
                readable: true,
                binary: false,
                digest: Some(digest()),
                target: None,
            }),
            theirs: Some(codedon_api::git::GitConflictSideView {
                stage: 3,
                mode: "100644".to_string(),
                oid: "c".repeat(40),
                bytes: 21,
                text: "line 1\ntheirs\nline 3\n".to_string(),
                readable: true,
                binary: false,
                digest: Some(digest()),
                target: None,
            }),
            worktree: Some(codedon_api::git::GitConflictWorktreeView {
                bytes: 65,
                sha256: digest(),
                text: "line 1\n<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> topic\nline 3\n"
                    .to_string(),
                readable: true,
                binary: false,
                bom: false,
                eol: codedon_api::git::GitConflictEolView::Lf,
                trailing_newline: true,
                has_markers: true,
            }),
            regions: vec![codedon_api::git::GitConflictRegionView {
                index: 0,
                start: 7,
                end: 47,
                start_line: 2,
                end_line: 6,
                ours_text: "ours\n".to_string(),
                base_text: None,
                theirs_text: "theirs\n".to_string(),
            }],
            marker_size: 7,
            marker_attribute: None,
            merge_attribute: None,
            marker_note: None,
            note: None,
        },
    );
    fixtures.add(
        "GitConflictResolveRequest",
        codedon_api::git::GitConflictResolveRequest {
            workspace: workspace_id(),
            path: relative_path(),
            text: "line 1\nboth\nline 3\n".to_string(),
            base_sha256: digest(),
            confirm: true,
        },
    );
    fixtures.add(
        "GitConflictResolveResponse",
        codedon_api::git::GitConflictResolveResponse {
            workspace: workspace_id(),
            path: relative_path(),
            digest: digest(),
            staged: true,
            remaining: 1,
        },
    );
    fixtures.add(
        "GitConflictAbortRequest",
        codedon_api::git::GitConflictAbortRequest {
            workspace: workspace_id(),
            operation: codedon_api::git::GitConflictOperationView::Merge,
        },
    );
    fixtures.add(
        "GitConflictAbortResponse",
        codedon_api::git::GitConflictAbortResponse {
            workspace: workspace_id(),
            operation: codedon_api::git::GitConflictOperationView::Merge,
            aborted: true,
        },
    );
    fixtures.add(
        "GitConflictContinueRequest",
        codedon_api::git::GitConflictContinueRequest {
            workspace: workspace_id(),
        },
    );
    fixtures.add(
        "GitConflictContinueResponse",
        codedon_api::git::GitConflictContinueResponse {
            workspace: workspace_id(),
            operation: codedon_api::git::GitConflictOperationView::Rebase,
            next_operation: None,
            remaining: 0,
        },
    );
    fixtures.add(
        "GitConflictActionView",
        codedon_api::git::GitConflictActionView::KeepTheirs,
    );
    fixtures.add(
        "GitConflictActionRequest",
        codedon_api::git::GitConflictActionRequest {
            workspace: workspace_id(),
            path: relative_path(),
            action: codedon_api::git::GitConflictActionView::Delete,
            confirm: true,
        },
    );
    fixtures.add(
        "GitConflictActionResponse",
        codedon_api::git::GitConflictActionResponse {
            workspace: workspace_id(),
            path: relative_path(),
            action: codedon_api::git::GitConflictActionView::KeepOurs,
            staged: true,
            deleted: false,
            remaining: 0,
        },
    );

    // Schema revision 43: the in-app start verbs and revert. The operation response golden is the
    // `conflicted` shape (no `head`, an in-progress operation, a conflict count) because that is the
    // behaviour the UI keys off; the revert response golden is the completed shape (a new `head`).
    fixtures.add("GitStartOperationView", GitStartOperationView::CherryPick);
    fixtures.add("GitOperationStateView", GitOperationStateView::Conflicted);
    fixtures.add(
        "GitOperationRequest",
        GitOperationRequest {
            workspace: workspace_id(),
            kind: GitStartOperationView::Rebase,
            target: "origin/main".to_string(),
        },
    );
    fixtures.add(
        "GitOperationResponse",
        GitOperationResponse {
            workspace: workspace_id(),
            kind: GitStartOperationView::Rebase,
            state: GitOperationStateView::Conflicted,
            head: None,
            in_progress: Some(codedon_api::git::GitConflictOperationView::Rebase),
            conflicts: 2,
            summary: "Could not apply ddddddd... fix the header split".to_string(),
            duration_ms: 418,
        },
    );
    fixtures.add(
        "GitRevertRequest",
        GitRevertRequest {
            workspace: workspace_id(),
            commit: "ddddddd".to_string(),
        },
    );
    fixtures.add(
        "GitRevertResponse",
        GitRevertResponse {
            workspace: workspace_id(),
            state: GitOperationStateView::Completed,
            head: Some("e".repeat(40)),
            in_progress: None,
            conflicts: 0,
            summary: "[main eeeeeee] Revert \"fix the header split\"".to_string(),
            duration_ms: 91,
        },
    );
}

/// One local tag row used by the tag fixtures.
fn git_tag_view() -> codedon_api::git::GitTagView {
    codedon_api::git::GitTagView {
        name: "v0.2".to_string(),
        target: "d".repeat(40),
        short: "ddddddd".to_string(),
        date: "2026-12-03T21:00:00.000Z".to_string(),
        annotated: true,
        subject: Some("release 0.2".to_string()),
    }
}

/// One worktree row used by the worktree fixtures.
fn git_worktree_view() -> codedon_api::git::GitWorktreeView {
    codedon_api::git::GitWorktreeView {
        path: "C:/Users/test/AppData/Local/dev.codedon.desktop/data/worktrees/feature".to_string(),
        head: "d".repeat(40),
        short: "ddddddd".to_string(),
        branch: Some("feature/wt".to_string()),
        detached: false,
        bare: false,
        locked: false,
        lock_reason: None,
        prunable: false,
        prune_reason: None,
        main: false,
        current: false,
    }
}

/// One submodule row used by the submodule fixtures.
fn git_submodule_view() -> codedon_api::git::GitSubmoduleView {
    codedon_api::git::GitSubmoduleView {
        path: "vendor/thing".to_string(),
        url: Some("https://example.test/org/thing.git".to_string()),
        pin: "0123456789abcdef0123456789abcdef01234567".to_string(),
        short: "0123456".to_string(),
        commit: Some("0123456789abcdef0123456789abcdef01234567".to_string()),
        dirty: false,
        state: codedon_api::git::GitSubmoduleStateView::Initialized,
        branch: Some("main".to_string()),
    }
}

/// Gap phase reposcrap (schema revision 28): the native repository scrubber's wire types.
fn reposcrap_fixtures(fixtures: &mut Fixtures) {
    use codedon_api::{
        REPOSCRAP_CHECK_FORMAT, REPOSCRAP_CONTEXT_FORMAT, REPOSCRAP_REFRESH_FORMAT,
        REPOSCRAP_SEARCH_FORMAT, ReposcrapAddRequest, ReposcrapBookView, ReposcrapBuildView,
        ReposcrapCandidateView, ReposcrapCheckResponse, ReposcrapCheckSummaryView, ReposcrapCiView,
        ReposcrapContextQuery, ReposcrapContextResponse, ReposcrapDeleteResponse, ReposcrapDocView,
        ReposcrapExtractRequest, ReposcrapFileChangeView, ReposcrapGetResponse, ReposcrapIndexView,
        ReposcrapJobResponse, ReposcrapLastCheckView, ReposcrapLicenceView, ReposcrapListResponse,
        ReposcrapRefreshPlanView, ReposcrapRefreshRequest, ReposcrapRefreshResponse,
        ReposcrapSearchHitView, ReposcrapSearchQuery, ReposcrapSearchResponse, ReposcrapSourceView,
        ReposcrapSymbolView, ReposcrapWatchRequest, ReposcrapWatcherView,
    };

    fn source() -> ReposcrapSourceView {
        ReposcrapSourceView {
            url: "https://example.test/demo".to_string(),
            commit: "0123456789abcdef0123456789abcdef01234567".to_string(),
            branch: "main".to_string(),
        }
    }

    fn licence() -> ReposcrapLicenceView {
        ReposcrapLicenceView {
            spdx: Some("MIT".to_string()),
            components: vec!["MIT".to_string()],
            status: "detected".to_string(),
            source: Some("LICENSE".to_string()),
            risk: None,
        }
    }

    fn candidate() -> ReposcrapCandidateView {
        ReposcrapCandidateView {
            id: "crate-alpha".to_string(),
            kind: "crate".to_string(),
            language: "rust".to_string(),
            title: "alpha".to_string(),
            summary: "The alpha crate.".to_string(),
            dir: "crates/alpha".to_string(),
            entry: Some("crates/alpha/src/lib.rs".to_string()),
            deps: vec!["serde 1".to_string()],
            closure: vec!["crate-beta".to_string()],
            files: 12,
            bytes: 98_304,
            lines: 4_210,
            tests: 31,
            licence: licence(),
            index_only: false,
            extraction_reason: None,
            payload_path: Some("scraps/crate-alpha/payload".to_string()),
            hash: Some(
                "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a0".to_string(),
            ),
            build: ReposcrapBuildView {
                status: "pass".to_string(),
                reason: None,
            },
        }
    }

    fn index_view() -> ReposcrapIndexView {
        ReposcrapIndexView {
            state: "ready".to_string(),
            commit: "0123456789abcdef0123456789abcdef01234567".to_string(),
            rows: 4_210,
            files: 12,
            candidates: 3,
            indexed_at: "2026-12-03T13:00:05.000Z".to_string(),
            db_bytes: 2_097_152,
            truncated: false,
        }
    }

    fn last_check() -> ReposcrapLastCheckView {
        ReposcrapLastCheckView {
            at: "2026-12-03T14:00:00.000Z".to_string(),
            local_commit: "0123456789abcdef0123456789abcdef01234567".to_string(),
            remote_commit: "fedcba9876543210fedcba9876543210fedcba98".to_string(),
            up_to_date: false,
        }
    }

    fn book() -> ReposcrapBookView {
        ReposcrapBookView {
            name: "demo".to_string(),
            url: "https://example.test/demo".to_string(),
            commit: "0123456789abcdef0123456789abcdef01234567".to_string(),
            previous_commit: Some("89abcdef0123456789abcdef0123456789abcdef".to_string()),
            branch: "main".to_string(),
            commit_date: "2026-12-03T12:00:00.000Z".to_string(),
            clone_date: "2026-12-03T09:00:00.000Z".to_string(),
            depth: 1,
            status: "extracted".to_string(),
            policy: "permissive".to_string(),
            candidates: 3,
            files: 41,
            bytes: 327_680,
            index_only: false,
            licence: Some("MIT".to_string()),
            refreshed_at: Some("2026-12-03T13:00:00.000Z".to_string()),
            refresh_count: 1,
            checked: Some(ReposcrapCheckSummaryView {
                pass: 1,
                fail: 0,
                unverified: 2,
            }),
            index: index_view(),
            update_available: true,
            auto_refresh: false,
            last_check: Some(last_check()),
            note: Some("three payload files were skipped".to_string()),
        }
    }

    fn plan() -> ReposcrapRefreshPlanView {
        ReposcrapRefreshPlanView {
            format: REPOSCRAP_REFRESH_FORMAT.to_string(),
            old_commit: "0123456789abcdef0123456789abcdef01234567".to_string(),
            new_commit: "fedcba9876543210fedcba9876543210fedcba98".to_string(),
            commit_range:
                "0123456789abcdef0123456789abcdef01234567..fedcba9876543210fedcba9876543210fedcba98"
                    .to_string(),
            branch: "main".to_string(),
            commit_date: "2026-12-03T13:00:00.000Z".to_string(),
            up_to_date: false,
            added: vec!["crate-new".to_string()],
            removed: vec!["crate-old".to_string()],
            changed: vec!["crate-alpha".to_string()],
            unchanged: vec!["crate-beta".to_string()],
            payloads_updated: vec!["crate-new".to_string(), "crate-alpha".to_string()],
            payloads_removed: vec!["crate-old".to_string()],
            file_changes: vec![ReposcrapFileChangeView {
                status: "M".to_string(),
                path: "crates/alpha/src/lib.rs".to_string(),
            }],
            files_changed: 1,
            insertions: 14,
            deletions: 3,
        }
    }

    fn hit() -> ReposcrapSearchHitView {
        ReposcrapSearchHitView {
            book: "demo".to_string(),
            candidate: "crate-alpha".to_string(),
            kind: "crate".to_string(),
            path: "crates/alpha/src/lib.rs".to_string(),
            payload_path: Some("scraps/crate-alpha/payload".to_string()),
            line: 42,
            text: "pub fn alpha() -> u32 { 42 }".to_string(),
            score: -1.25,
        }
    }

    fixtures.add("ReposcrapSourceView", source());
    fixtures.add("ReposcrapLicenceView", licence());
    fixtures.add(
        "ReposcrapBuildView",
        ReposcrapBuildView {
            status: "unverified".to_string(),
            reason: Some("cargo check was not requested".to_string()),
        },
    );
    fixtures.add(
        "ReposcrapCheckSummaryView",
        ReposcrapCheckSummaryView {
            pass: 1,
            fail: 0,
            unverified: 2,
        },
    );
    fixtures.add("ReposcrapCandidateView", candidate());
    fixtures.add("ReposcrapIndexView", index_view());
    fixtures.add("ReposcrapLastCheckView", last_check());
    fixtures.add(
        "ReposcrapWatcherView",
        ReposcrapWatcherView {
            available: true,
            watched: 2,
            debounce_ms: 750,
        },
    );
    fixtures.add("ReposcrapBookView", book());
    fixtures.add(
        "ReposcrapListResponse",
        ReposcrapListResponse {
            books: vec![book()],
            total: 1,
            watcher: ReposcrapWatcherView {
                available: true,
                watched: 2,
                debounce_ms: 750,
            },
        },
    );
    fixtures.add(
        "ReposcrapCheckResponse",
        ReposcrapCheckResponse {
            format: REPOSCRAP_CHECK_FORMAT.to_string(),
            book: book(),
            update_available: true,
            local_commit: "0123456789abcdef0123456789abcdef01234567".to_string(),
            remote_commit: "fedcba9876543210fedcba9876543210fedcba98".to_string(),
            fetched: true,
            checked_at: "2026-12-03T14:00:00.000Z".to_string(),
        },
    );
    fixtures.add(
        "ReposcrapWatchRequest",
        ReposcrapWatchRequest {
            auto_refresh: true,
            confirm: Some("call".to_string()),
        },
    );
    fixtures.add(
        "ReposcrapAddRequest",
        ReposcrapAddRequest {
            url: "https://example.test/demo".to_string(),
            name: Some("demo".to_string()),
            depth: Some(1),
            branch: Some("main".to_string()),
            force: true,
            confirm: Some("call".to_string()),
        },
    );
    fixtures.add(
        "ReposcrapJobResponse",
        ReposcrapJobResponse {
            book: book(),
            job: job_view(),
        },
    );
    fixtures.add(
        "ReposcrapExtractRequest",
        ReposcrapExtractRequest {
            policy: Some("permissive".to_string()),
            check: true,
            max_bytes: Some(33_554_432),
            confirm: Some("call".to_string()),
        },
    );
    fixtures.add(
        "ReposcrapRefreshRequest",
        ReposcrapRefreshRequest {
            fetch: Some(false),
            dry_run: true,
            report: true,
            policy: Some("permissive".to_string()),
            confirm: Some("call".to_string()),
        },
    );
    fixtures.add("ReposcrapRefreshPlanView", plan());
    fixtures.add(
        "ReposcrapFileChangeView",
        ReposcrapFileChangeView {
            status: "M".to_string(),
            path: "crates/alpha/src/lib.rs".to_string(),
        },
    );
    fixtures.add(
        "ReposcrapRefreshResponse",
        ReposcrapRefreshResponse {
            book: book(),
            dry_run: false,
            up_to_date: false,
            plan: Some(plan()),
            job: Some(job_view()),
            report_written: true,
        },
    );
    fixtures.add(
        "ReposcrapDocView",
        ReposcrapDocView {
            path: "docs/guide.md".to_string(),
            bytes: 8_192,
            sha256: "0d542e0c8804e39aa7f37eb00da5a762149dc682d7829451287e11b938e94594".to_string(),
            reference: false,
        },
    );
    fixtures.add(
        "ReposcrapCiView",
        ReposcrapCiView {
            path: ".github/workflows/ci.yml".to_string(),
            bytes: 512,
        },
    );
    fixtures.add(
        "ReposcrapGetResponse",
        ReposcrapGetResponse {
            book: book(),
            candidates: vec![candidate()],
            docs: vec![ReposcrapDocView {
                path: "docs/guide.md".to_string(),
                bytes: 8_192,
                sha256: "0d542e0c8804e39aa7f37eb00da5a762149dc682d7829451287e11b938e94594"
                    .to_string(),
                reference: false,
            }],
            ci: vec![ReposcrapCiView {
                path: ".github/workflows/ci.yml".to_string(),
                bytes: 512,
            }],
            truncated: false,
        },
    );
    fixtures.add(
        "ReposcrapSearchQuery",
        ReposcrapSearchQuery {
            q: Some("fn alpha".to_string()),
            book: Some("demo".to_string()),
            ext: Some("rs,py".to_string()),
            limit: Some(20),
            mode: Some("fts".to_string()),
            rebuild: true,
        },
    );
    fixtures.add("ReposcrapSearchHitView", hit());
    fixtures.add(
        "ReposcrapSearchResponse",
        ReposcrapSearchResponse {
            format: REPOSCRAP_SEARCH_FORMAT.to_string(),
            query: "fn alpha".to_string(),
            mode: "fts".to_string(),
            fts5: true,
            book: Some("demo".to_string()),
            ext: vec!["rs".to_string()],
            limit: 20,
            count: 1,
            results: vec![hit()],
        },
    );
    fixtures.add(
        "ReposcrapContextQuery",
        ReposcrapContextQuery {
            max_bytes: Some(8_192),
        },
    );
    fixtures.add(
        "ReposcrapSymbolView",
        ReposcrapSymbolView {
            name: "alpha".to_string(),
            kind: "fn".to_string(),
            file: "crates/alpha/src/lib.rs".to_string(),
            line: 42,
            signature: "pub fn alpha() -> u32".to_string(),
        },
    );
    fixtures.add(
        "ReposcrapContextResponse",
        ReposcrapContextResponse {
            format: REPOSCRAP_CONTEXT_FORMAT.to_string(),
            book: "demo".to_string(),
            id: "crate-alpha".to_string(),
            kind: "crate".to_string(),
            title: "alpha".to_string(),
            summary: "The alpha crate.".to_string(),
            source: source(),
            licence: Some("MIT".to_string()),
            policy: "permissive".to_string(),
            index_only: false,
            payload_dir: "scraps/crate-alpha/payload".to_string(),
            entry: Some("crates/alpha/src/lib.rs".to_string()),
            symbols: vec![ReposcrapSymbolView {
                name: "alpha".to_string(),
                kind: "fn".to_string(),
                file: "crates/alpha/src/lib.rs".to_string(),
                line: 42,
                signature: "pub fn alpha() -> u32".to_string(),
            }],
            wiring: vec!["cargo add --path scraps/crate-alpha/payload".to_string()],
            risks: vec!["licence: MIT (allow-listed; keep the notice)".to_string()],
            how_to_copy: "Copy `scraps/crate-alpha/payload` into your project.".to_string(),
            markdown: "# Context pack — crate-alpha (crate)\n".to_string(),
            bytes: 40,
            max_bytes: 8_192,
            trimmed: Vec::new(),
            truncated: false,
        },
    );
    fixtures.add(
        "ReposcrapDeleteResponse",
        ReposcrapDeleteResponse {
            name: "demo".to_string(),
            removed: vec!["scrapbook:demo".to_string(), "clone:demo".to_string()],
        },
    );
}

fn computer_fixtures(fixtures: &mut Fixtures) {
    use codedon_api::{
        ComputerActionKind, ComputerActionRequest, ComputerActionResponse, ComputerAppView,
        ComputerAppsResponse, ComputerAuditEntryView, ComputerAuditQuery, ComputerAuditResponse,
        ComputerBounds, ComputerCapabilitiesView, ComputerKeyModifier, ComputerKeyRequest,
        ComputerKeyResponse, ComputerNodeView, ComputerOutcomeView, ComputerReceiptView,
        ComputerSafetyView, ComputerScreenshotQuery, ComputerScreenshotResponse,
        ComputerScrollAmountView, ComputerStatusResponse, ComputerTierView, ComputerTreeQuery,
        ComputerTreeResponse, ComputerTypeRequest, ComputerTypeResponse, ComputerWaitKind,
        ComputerWaitRequest, ComputerWaitResponse, ComputerWindowView, ComputerWindowsResponse,
    };

    let bounds = ComputerBounds {
        x: 40,
        y: 40,
        width: 480,
        height: 320,
    };
    let window = ComputerWindowView {
        window_id: 9001,
        pid: 4242,
        process_name: "fakeapp.exe".to_string(),
        title: "Fake App".to_string(),
        class_name: "FakeWindowClass".to_string(),
        bounds,
        visible: true,
        elevated: false,
        accessible: true,
        password_manager: false,
    };

    fixtures.add("ComputerBounds", bounds);
    fixtures.add("ComputerWindowView", window.clone());
    fixtures.add(
        "ComputerWindowsResponse",
        ComputerWindowsResponse {
            windows: vec![window.clone()],
            truncated: false,
        },
    );
    fixtures.add(
        "ComputerAppView",
        ComputerAppView {
            pid: 4242,
            name: "fakeapp.exe".to_string(),
            window_count: 1,
            elevated: false,
            password_manager: false,
        },
    );
    fixtures.add(
        "ComputerAppsResponse",
        ComputerAppsResponse {
            apps: vec![ComputerAppView {
                pid: 4242,
                name: "fakeapp.exe".to_string(),
                window_count: 1,
                elevated: false,
                password_manager: false,
            }],
        },
    );
    fixtures.add(
        "ComputerCapabilitiesView",
        ComputerCapabilitiesView {
            platform: "windows".to_string(),
            driver: "winauto".to_string(),
            available: true,
            tree: true,
            screenshot: true,
            semantic_actions: true,
            raw_input: true,
            waits: true,
            requires_consent: true,
            reason: None,
        },
    );
    fixtures.add(
        "ComputerTierView",
        ComputerTierView {
            tier: "t2".to_string(),
            label: "raw input".to_string(),
            actions: vec!["type".to_string(), "key".to_string()],
            requires_consent: true,
        },
    );
    fixtures.add(
        "ComputerSafetyView",
        ComputerSafetyView {
            tiers: vec![ComputerTierView {
                tier: "t0".to_string(),
                label: "read-only".to_string(),
                actions: vec!["status".to_string(), "tree".to_string()],
                requires_consent: false,
            }],
            password_managers: vec!["keepass".to_string()],
            blocked_shortcuts: vec!["alt+f4".to_string()],
            consent_per_call: true,
        },
    );
    fixtures.add(
        "ComputerStatusResponse",
        ComputerStatusResponse {
            capabilities: ComputerCapabilitiesView {
                platform: "windows".to_string(),
                driver: "winauto".to_string(),
                available: true,
                tree: true,
                screenshot: true,
                semantic_actions: true,
                raw_input: true,
                waits: true,
                requires_consent: true,
                reason: None,
            },
            safety: ComputerSafetyView {
                tiers: vec![],
                password_managers: vec!["keepass".to_string()],
                blocked_shortcuts: vec!["alt+f4".to_string()],
                consent_per_call: true,
            },
            audit_entries: 0,
            audit_log: "computer-audit.jsonl".to_string(),
        },
    );
    let node = ComputerNodeView {
        id: "0.1".to_string(),
        role: "button".to_string(),
        name: "Run test action".to_string(),
        value: None,
        enabled: true,
        offscreen: false,
        patterns: vec!["invoke".to_string()],
        bounds: Some(ComputerBounds {
            x: 64,
            y: 100,
            width: 140,
            height: 32,
        }),
        children: vec![],
    };
    fixtures.add("ComputerNodeView", node.clone());
    fixtures.add(
        "ComputerTreeQuery",
        ComputerTreeQuery {
            window: 9001,
            max_depth: Some(8),
            max_nodes: Some(800),
        },
    );
    fixtures.add(
        "ComputerTreeResponse",
        ComputerTreeResponse {
            snapshot: "snap-win-1".to_string(),
            window: window.clone(),
            root: ComputerNodeView {
                id: "0".to_string(),
                role: "window".to_string(),
                name: "Fake App".to_string(),
                value: None,
                enabled: true,
                offscreen: false,
                patterns: vec![],
                bounds: Some(bounds),
                children: vec![node],
            },
            node_count: 2,
            truncated: false,
            depth_truncated: false,
        },
    );
    fixtures.add(
        "ComputerScreenshotQuery",
        ComputerScreenshotQuery { window: 9001 },
    );
    fixtures.add(
        "ComputerScreenshotResponse",
        ComputerScreenshotResponse {
            window: 9001,
            width: 96,
            height: 64,
            sha256: DIGEST.to_string(),
            bounds,
            png_base64: "iVBORw0KGgo=".to_string(),
        },
    );
    fixtures.add("ComputerActionKind", ComputerActionKind::Invoke);
    fixtures.add(
        "ComputerScrollAmountView",
        ComputerScrollAmountView::SmallIncrement,
    );
    fixtures.add(
        "ComputerActionRequest",
        ComputerActionRequest {
            window: 9001,
            snapshot: "snap-win-1".to_string(),
            element: "0.1".to_string(),
            action: ComputerActionKind::Invoke,
            value: None,
            horizontal: None,
            vertical: None,
        },
    );
    fixtures.add(
        "ComputerOutcomeView",
        ComputerOutcomeView {
            sent: true,
            effect_verified: true,
            detail:
                "the element changed from `role=text|name=Ready|` to `role=text|name=clicked 1|`"
                    .to_string(),
            snapshot_after: Some("snap-win-2".to_string()),
            screenshot_sha256: None,
        },
    );
    let receipt = ComputerReceiptView {
        driver: "winauto".to_string(),
        tier: "t1".to_string(),
        action: "invoke".to_string(),
        window: 9001,
        element: Some("0.1".to_string()),
        snapshot_before: Some("snap-win-1".to_string()),
        snapshot_after: Some("snap-win-2".to_string()),
        screenshot_sha256: None,
        sent: true,
        effect_verified: true,
        detail: "the element changed".to_string(),
        at: timestamp().format(),
        audit_id: "audit-000001".to_string(),
    };
    fixtures.add("ComputerReceiptView", receipt.clone());
    fixtures.add(
        "ComputerActionResponse",
        ComputerActionResponse {
            receipt: receipt.clone(),
        },
    );
    fixtures.add(
        "ComputerTypeRequest",
        ComputerTypeRequest {
            window: 9001,
            text: "hello".to_string(),
            element: Some("0.2".to_string()),
            submit: false,
            consent: true,
        },
    );
    fixtures.add(
        "ComputerTypeResponse",
        ComputerTypeResponse {
            receipt: receipt.clone(),
        },
    );
    fixtures.add("ComputerKeyModifier", ComputerKeyModifier::Control);
    fixtures.add(
        "ComputerKeyRequest",
        ComputerKeyRequest {
            window: 9001,
            modifiers: vec![ComputerKeyModifier::Shift],
            keys: vec!["tab".to_string()],
            consent: true,
        },
    );
    fixtures.add(
        "ComputerKeyResponse",
        ComputerKeyResponse {
            receipt: receipt.clone(),
        },
    );
    fixtures.add("ComputerWaitKind", ComputerWaitKind::WindowTitle);
    fixtures.add(
        "ComputerWaitRequest",
        ComputerWaitRequest {
            window: 9001,
            kind: ComputerWaitKind::Text,
            text: "clicked 1".to_string(),
            timeout_ms: Some(5000),
        },
    );
    fixtures.add(
        "ComputerWaitResponse",
        ComputerWaitResponse {
            matched: true,
            waited_ms: 120,
            snapshot: "snap-win-2".to_string(),
            node_count: 8,
        },
    );
    fixtures.add(
        "ComputerAuditQuery",
        ComputerAuditQuery {
            window: Some(9001),
            limit: Some(50),
            offset: Some(0),
        },
    );
    fixtures.add(
        "ComputerAuditEntryView",
        ComputerAuditEntryView {
            audit_id: "audit-000001".to_string(),
            at: timestamp().format(),
            tier: "t1".to_string(),
            action: "invoke".to_string(),
            window: 9001,
            element: Some("0.1".to_string()),
            sent: true,
            effect_verified: true,
            detail: "the element changed".to_string(),
        },
    );
    fixtures.add(
        "ComputerAuditResponse",
        ComputerAuditResponse {
            entries: vec![ComputerAuditEntryView {
                audit_id: "audit-000001".to_string(),
                at: timestamp().format(),
                tier: "t1".to_string(),
                action: "invoke".to_string(),
                window: 9001,
                element: Some("0.1".to_string()),
                sent: true,
                effect_verified: true,
                detail: "the element changed".to_string(),
            }],
            total: 1,
            retained: 1,
            truncated: false,
        },
    );
}

fn dap_session_id() -> DapSessionId {
    DapSessionId::parse("dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("debug session id")
}

fn dap_breakpoint_view() -> DapBreakpointView {
    as_dap(
        "DapBreakpointView",
        serde_json::json!({
            "path": "src/main.py",
            "line": 7,
            "condition": "x > 1",
            "enabled": true,
            "verified": true,
            "verified_line": 8,
            "adapter_id": 1,
            "stale": false,
        }),
    )
}

fn dap_capabilities_view() -> DapCapabilitiesView {
    as_dap(
        "DapCapabilitiesView",
        serde_json::json!({
            "configuration_done": true,
            "terminate": true,
            "restart": false,
            "variable_paging": true,
            "variable_type": true,
            "set_variable": true,
            "conditional_breakpoints": true,
            "hit_conditional_breakpoints": true,
            "log_points": true,
            "inline_values": true,
            "function_breakpoints": true,
            "exception_filter_options": true,
            "ansi_styling": false,
            "cancel": false,
            "exception_filters": ["raised:Raised Exceptions"],
        }),
    )
}

fn dap_session_view_value() -> serde_json::Value {
    serde_json::json!({
        "id": "dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
        "workspace": workspace_id().as_str(),
        "adapter": "python",
        "adapter_label": "Python (debugpy)",
        "adapter_path": "C:/Python/python.exe",
        "adapter_version": "1.8.22",
        "transport": "stdio",
        "request": "launch",
        "compound": "Full stack",
        "state": "stopped",
        "created_at": timestamp().format(),
        "updated_at": timestamp().format(),
        "program": "C:/work/proj/src/main.py",
        "cwd": "C:/work/proj",
        "capabilities": {
            "configuration_done": true,
            "terminate": true,
            "restart": false,
            "variable_paging": true,
            "variable_type": true,
            "set_variable": true,
            "conditional_breakpoints": true,
            "hit_conditional_breakpoints": true,
            "log_points": true,
            "inline_values": true,
            "function_breakpoints": true,
            "exception_filter_options": true,
            "ansi_styling": false,
            "cancel": false,
            "exception_filters": [],
        },
        "stop_generation": 1,
        "last_stop": {
            "reason": "breakpoint",
            "thread": 1,
            "all_threads_stopped": true,
        },
        "terminal_sessions": [],
    })
}

fn dap_session_view() -> DapSessionView {
    as_dap("DapSessionView", dap_session_view_value())
}

/// Deserialize a fixture from its canonical JSON: the constructor is the wire itself, so a fixture
/// can never be "hand-built differently from what the type accepts".
fn as_dap<T>(name: &str, value: serde_json::Value) -> T
where
    T: serde::de::DeserializeOwned,
{
    serde_json::from_value(value).unwrap_or_else(|error| panic!("{name} fixture: {error}"))
}

fn job_log_meta() -> codedon_api::jobs::JobLogMetaView {
    codedon_api::jobs::JobLogMetaView {
        path:
            "C:/Users/Dev/AppData/Local/codedon/logs/jobs/job-0192f3c4a5b67c8d9e0fa1b2c3d4e5f9.log"
                .to_string(),
        bytes: 1_024,
        truncated: false,
    }
}

fn job_limits() -> codedon_api::jobs::JobLimitsView {
    codedon_api::jobs::JobLimitsView {
        kill_on_close: true,
        working_set_bytes: Some(4_294_967_296),
        assignment_race: true,
        limitations: vec![
            "process-count, job-memory and per-process CPU limits are not exposed by win32job 2.1.0"
                .to_string(),
            "network access is OPEN: no B3 backend denies sockets".to_string(),
        ],
    }
}

fn job_view() -> codedon_api::jobs::JobView {
    codedon_api::jobs::JobView {
        id: job_id().to_string(),
        workspace: Some(workspace_id().to_string()),
        kind: "check".to_string(),
        label: Some("Run check".to_string()),
        phase: "failed".to_string(),
        cancel_requested: false,
        argv: vec!["cargo".to_string(), "check".to_string()],
        argv_redacted: false,
        cwd: Some("workspace:test".to_string()),
        env_names: vec!["CARGO_TERM_COLOR".to_string()],
        created_at: timestamp().format(),
        started_at: Some(timestamp().format()),
        finished_at: Some(timestamp().format()),
        duration_ms: Some(42),
        exit_code: Some(101),
        error: Some("exit code 101".to_string()),
        result: Some(serde_json::json!({"exit_code": 101})),
        retryable: true,
        retry_refusal: None,
        retried_from: None,
        log: job_log_meta(),
        limits: Some(job_limits()),
    }
}

fn debug_lens_plan() -> LspDebugLensPlanView {
    LspDebugLensPlanView {
        command: "rust-analyzer.debugSingle".to_string(),
        label: "test reads_markdown".to_string(),
        build_argv: vec![
            "cargo".to_string(),
            "test".to_string(),
            "--package".to_string(),
            "fixture".to_string(),
            "--lib".to_string(),
            "--no-run".to_string(),
            "--message-format=json".to_string(),
            "--".to_string(),
            "reads_markdown".to_string(),
            "--exact".to_string(),
        ],
        executable_args: vec!["reads_markdown".to_string(), "--exact".to_string()],
        wants_test: true,
        cwd: Some("C:/work/proj".to_string()),
        env_names: Vec::new(),
        adapter: "codelldb".to_string(),
    }
}

fn debug_lens_job() -> codedon_api::jobs::JobView {
    codedon_api::jobs::JobView {
        kind: "debug_lens".to_string(),
        label: Some("test reads_markdown".to_string()),
        phase: "running".to_string(),
        argv: debug_lens_plan().build_argv,
        env_names: Vec::new(),
        finished_at: None,
        duration_ms: Some(0),
        exit_code: None,
        error: None,
        result: None,
        retryable: false,
        retry_refusal: Some("the job has not settled yet".to_string()),
        limits: None,
        ..job_view()
    }
}

fn check_diagnostic() -> codedon_api::jobs::CheckDiagnosticView {
    codedon_api::jobs::CheckDiagnosticView {
        path: "src/main.rs".to_string(),
        line: 7,
        column: 9,
        end_line: Some(7),
        end_column: Some(14),
        level: "error".to_string(),
        message: "mismatched types".to_string(),
        code: Some("E0308".to_string()),
    }
}

fn check_result() -> codedon_api::jobs::CheckResultView {
    codedon_api::jobs::CheckResultView {
        schema: "check-result/1".to_string(),
        id: "check-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string(),
        kind: "check".to_string(),
        status: "fail".to_string(),
        exit_code: Some(101),
        duration_ms: 42,
        diagnostics: vec![check_diagnostic()],
        summary: codedon_api::jobs::CheckSummaryView {
            errors: 1,
            warnings: 0,
            ran: true,
        },
        output_sha256: DIGEST.to_string(),
        output_tail: "error[E0308]: mismatched types".to_string(),
        truncated: false,
        timeout_s: 600,
        cached: false,
        command_args: vec![
            "cargo".to_string(),
            "check".to_string(),
            "--message-format=json-render-diagnostics".to_string(),
        ],
        cwd: ".".to_string(),
        finished_at: timestamp().format(),
    }
}

fn workflow_input() -> codedon_api::jobs::WorkflowInputView {
    codedon_api::jobs::WorkflowInputView {
        id: "root".to_string(),
        input_type: "root".to_string(),
        required: true,
        choices: Vec::new(),
    }
}

fn workflow_step_view() -> codedon_api::jobs::WorkflowStepView {
    codedon_api::jobs::WorkflowStepView {
        id: "map".to_string(),
        kind: "command".to_string(),
        label: Some("Map".to_string()),
        needs: Vec::new(),
        optional: false,
        resume: "restart".to_string(),
        timeout_s: Some(1_800),
    }
}

fn workflow_output() -> codedon_api::jobs::WorkflowOutputView {
    codedon_api::jobs::WorkflowOutputView {
        id: "plan_md".to_string(),
        path: "plan.md".to_string(),
        label: Some("Plan".to_string()),
    }
}

fn workflow_definition() -> codedon_api::jobs::WorkflowDefinitionView {
    codedon_api::jobs::WorkflowDefinitionView {
        id: "map-and-plan".to_string(),
        name: "Map and plan".to_string(),
        description: Some("two steps and a gate".to_string()),
        source: "data-dir".to_string(),
        valid: true,
        errors: Vec::new(),
        definition_sha256: Some(DIGEST.to_string()),
        inputs: vec![workflow_input()],
        steps: vec![workflow_step_view()],
        outputs: vec![workflow_output()],
        confirm: Some("map-and-plan".to_string()),
    }
}

fn workflow_step_run() -> codedon_api::jobs::WorkflowStepRunView {
    codedon_api::jobs::WorkflowStepRunView {
        id: "map".to_string(),
        status: "succeeded".to_string(),
        started_at: Some(timestamp().format()),
        finished_at: Some(timestamp().format()),
        exit_code: Some(0),
        note: None,
        produces: vec!["map.json".to_string()],
        result: Some(serde_json::json!({"scan_file": "map.json"})),
    }
}

fn workflow_gate() -> codedon_api::jobs::WorkflowGateView {
    codedon_api::jobs::WorkflowGateView {
        id: "gate-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string(),
        step: "review".to_string(),
        status: "pending".to_string(),
        prompt: "Review the map before planning".to_string(),
        definition_sha256: DIGEST.to_string(),
        inputs_sha256: DIGEST.to_string(),
        nonce: "0192f3c4-a5b6-7c8d-9e0f-a1b2c3d4e5f6".to_string(),
        expires_at: "2026-12-03T11:41:42.123Z".to_string(),
        decided_at: None,
        note: None,
        action_sha256: None,
    }
}

fn workflow_run_view() -> codedon_api::jobs::WorkflowRunView {
    codedon_api::jobs::WorkflowRunView {
        id: "run-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string(),
        workflow: "map-and-plan".to_string(),
        definition_sha256: DIGEST.to_string(),
        status: "awaiting_gate".to_string(),
        inputs: serde_json::json!({"root": "workspace:test"}),
        created_at: timestamp().format(),
        started_at: Some(timestamp().format()),
        finished_at: None,
        job_id: Some(job_id().to_string()),
        resumed_from: None,
        resume_mode: None,
        error: None,
        steps: vec![workflow_step_run()],
        gates: vec![workflow_gate()],
        receipt_path: None,
    }
}

fn stage_view() -> codedon_api::jobs::StageView {
    codedon_api::jobs::StageView {
        id: "stage-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string(),
        workspace: Some(workspace_id().to_string()),
        root: "workspace:test".to_string(),
        kind: "git-worktree".to_string(),
        status: "ready".to_string(),
        files: 1_204,
        bytes: 8_388_608,
        changed: 2,
        copy_mode: Some("worktree".to_string()),
        label: Some("review".to_string()),
        created_at: timestamp().format(),
        applied_at: None,
        tier: "t2".to_string(),
        backend: "staged+job".to_string(),
        limitations: vec![
            "network access is OPEN at this tier".to_string(),
            "root untouched until Apply".to_string(),
        ],
    }
}

fn stage_probe_row() -> codedon_api::jobs::StageProbeRow {
    codedon_api::jobs::StageProbeRow {
        id: "process_limit".to_string(),
        expected: "record".to_string(),
        observed: "record".to_string(),
        pass: true,
        detail: "the Job Object applies kill-on-close and a working-set cap, not a process count"
            .to_string(),
    }
}

fn stage_probe_response() -> codedon_api::jobs::StageProbeResponse {
    codedon_api::jobs::StageProbeResponse {
        rows: vec![stage_probe_row()],
        tier: "t2".to_string(),
        backend: "staged+job".to_string(),
        capabilities: codedon_api::jobs::StageCapabilities {
            fs: true,
            network_denied: false,
            process_limits: false,
        },
        limitations: vec!["network access is OPEN at this tier".to_string()],
        measured_at: timestamp().format(),
    }
}

fn queue_item() -> AgentQueueItemView {
    AgentQueueItemView {
        id: "qt-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string(),
        text: "summarise the diff".to_string(),
        chars: 19,
        position: 0,
        state: QueueState::Queued,
        attempts: 0,
        next_attempt: None,
        retry_after_ms: 0,
        error: None,
        created_at: timestamp().format(),
        updated_at: timestamp().format(),
    }
}

fn agent_permission_option() -> AgentPermissionOptionView {
    AgentPermissionOptionView {
        option_id: "allow-once".to_string(),
        name: "Allow once".to_string(),
        kind: "allow_once".to_string(),
    }
}

fn agent_permission() -> AgentPermissionView {
    AgentPermissionView {
        request_id: "pm-1".to_string(),
        category: "write".to_string(),
        inside_cwd: true,
        tool_kind: Some("edit".to_string()),
        tool_title: "Edit src/lib.rs".to_string(),
        locations: vec!["C:/work/proj/src/lib.rs".to_string()],
        options: vec![agent_permission_option()],
        at: timestamp().format(),
    }
}

fn sample_session_view() -> AgentSessionView {
    AgentSessionView {
        id: session_id().to_string(),
        workspace: Some(workspace_id().to_string()),
        harness: "claude-code".to_string(),
        adapter: "claude-code-acp@0.16.2".to_string(),
        cwd: "C:/work/proj".to_string(),
        root: "C:/work/proj".to_string(),
        policy: AgentPolicy::WorkspaceWrite,
        sandbox: "none".to_string(),
        tier: SandboxTier::T0,
        state: AgentSessionState::Idle,
        acp_session: None,
        exit_code: None,
        exit_reason: None,
        created_at: timestamp().format(),
        updated_at: timestamp().format(),
        last_activity: timestamp().format(),
        resume_mode: None,
        model: None,
        reasoning_effort: None,
        worktree_branch: None,
        turn: None,
        queue: AgentQueueView {
            items: Vec::new(),
            count: 0,
            queued: 0,
            failed: 0,
            sent: 0,
            max: 50,
            phase: QueuePhase::Idle,
            halted_reason: None,
        },
        pending_permissions: Vec::new(),
        limits: AgentAppliedLimits {
            active_process_limit: None,
            job_memory_bytes: None,
            per_process_cpu_seconds: None,
            working_set_bytes: None,
            kill_on_close: false,
            limitations: Vec::new(),
        },
    }
}

fn receipt_coverage() -> ReceiptCoverageView {
    ReceiptCoverageView {
        required: 2,
        run: 2,
        passed: 1,
        failed: 0,
        not_run: 0,
        grade: "partial".to_string(),
    }
}

fn receipt_signing_view() -> ReceiptSigningView {
    ReceiptSigningView {
        profile: "unsigned".to_string(),
        signed: false,
        key_id: None,
        state: "unsigned".to_string(),
        trusted: None,
    }
}

fn receipt_attachment_view() -> ReceiptAttachmentView {
    ReceiptAttachmentView {
        attached: false,
        ref_name: "refs/notes/receipts".to_string(),
        commit_oid: None,
        note_line_sha256: None,
        attached_at: None,
        state: "none".to_string(),
    }
}

fn receipt_recheck_summary() -> ReceiptRecheckSummary {
    ReceiptRecheckSummary {
        state: "current".to_string(),
        checked_at: timestamp().format(),
        drifted_paths: 0,
    }
}

fn receipt_recheck_view() -> ReceiptRecheckView {
    ReceiptRecheckView {
        checked_at: timestamp().format(),
        root_available: true,
        artifact_match: Some(true),
        suite_match: Some(true),
        commit_state: "present".to_string(),
        signature: receipt_signing_view(),
        drift: ReceiptDriftView::default(),
        current: true,
        reasons: Vec::new(),
    }
}

fn receipt_acceptance() -> ReceiptAcceptanceView {
    ReceiptAcceptanceView {
        state: ReceiptVerdict::Partial,
        accepted: false,
        seal_matches: true,
        rechecked: false,
        recheck_current: false,
        blocked_by: vec!["verifier_unavailable".to_string()],
        detail: "the workspace has not been re-checked since this receipt was sealed".to_string(),
    }
}

fn receipt_document_view() -> ReceiptDocumentView {
    ReceiptDocumentView {
        document: serde_json::json!({"schema": "codedon.dev/receipt/2"}),
        view: serde_json::json!({"schema": "codedon.dev/receipt/2"}),
        derived: serde_json::json!({"state": "partial"}),
        schema: "codedon.dev/receipt/2".to_string(),
        pre_v2: false,
        stored_verdict_digest: "a".repeat(64),
        derived_verdict_digest: "b".repeat(64),
        matches_stored: true,
        acceptance: receipt_acceptance(),
        signing: receipt_signing_view(),
        attachments: Vec::new(),
        limitations: vec![
            "the receipt was created from one agent turn; independent checks stay owed".to_string(),
        ],
        linked_verifications: Vec::new(),
    }
}

fn receipt_key_view() -> ReceiptKeyView {
    ReceiptKeyView {
        key_id: "0123456789abcdef".to_string(),
        public_key: "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3".to_string(),
        label: "local receipt key".to_string(),
        trusted: true,
        created_at: timestamp().format(),
        last_signed_at: None,
    }
}

fn receipt_attachment_record() -> ReceiptAttachmentRecordView {
    ReceiptAttachmentRecordView {
        receipt_id: "rcpt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6".to_string(),
        receipt_sha256: "c".repeat(64),
        verdict: ReceiptVerdict::Partial,
        claim_kind: "behaviour".to_string(),
        created_at: timestamp().format(),
        commit: "d".repeat(40),
        key_id: None,
        note_line_sha256: "e".repeat(64),
        attached_at: timestamp().format(),
        inline: true,
    }
}

fn receipt_notes_status() -> ReceiptNotesStatusResponse {
    ReceiptNotesStatusResponse {
        repo_root: Some("C:/work/proj".to_string()),
        ref_name: "refs/notes/receipts".to_string(),
        available: true,
        has_notes_ref: true,
        notes: 2,
        fetch_refspec: "+refs/notes/*:refs/notes/*".to_string(),
        fetch_configured: false,
        head_signature: "unsigned".to_string(),
        limitation: "notes are not fetched by default; the receipt signature is the durable proof"
            .to_string(),
    }
}

fn receipt_check_request() -> ReceiptCheckRequest {
    ReceiptCheckRequest {
        id: "test".to_string(),
        argv: vec![
            "cargo".to_string(),
            "test".to_string(),
            "--locked".to_string(),
        ],
        cwd: None,
        timeout_s: Some(900),
        format: Some("cargo-text".to_string()),
        required: Some(true),
        why: Some("the claimed behaviour is only verified by the pinned suite".to_string()),
        what_would_verify: Some("run the pinned test suite against this artefact".to_string()),
        estimate_s: Some(40),
    }
}

fn receipt_check_result() -> ReceiptCheckResultView {
    ReceiptCheckResultView {
        check_id: "test".to_string(),
        argv: vec![
            "cargo".to_string(),
            "test".to_string(),
            "--locked".to_string(),
        ],
        status: "passed".to_string(),
        exit_code: Some(0),
        duration_ms: Some(4123),
        stdout_sha256: Some("f".repeat(64)),
        output_truncated: false,
        captured_at: timestamp().format(),
        detail: None,
    }
}

fn receipt_claim_request() -> ReceiptClaimRequest {
    ReceiptClaimRequest {
        outcome: "the header split is fixed".to_string(),
        kind: "behaviour".to_string(),
        truth_condition: "the pinned suite passes".to_string(),
        does: vec!["split the header from the body".to_string()],
        does_not: vec!["change the public API".to_string()],
        required_checks: vec!["test".to_string()],
    }
}

fn receipt_summary() -> ReceiptSummary {
    ReceiptSummary {
        id: ReceiptId::parse("rcpt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6").expect("receipt id"),
        verdict: ReceiptVerdict::Partial,
        schema: "codedon.dev/receipt/2".to_string(),
        pre_v2: false,
        intent: "fix the header split".to_string(),
        claim: "the header split is fixed".to_string(),
        claim_kind: "behaviour".to_string(),
        created_at: timestamp().format(),
        sealed_at: None,
        workspace_id: Some(workspace_id().to_string()),
        workspace_name: Some("proj".to_string()),
        commit: Some("d".repeat(40)),
        evidence_count: 2,
        coverage: receipt_coverage(),
        signing: receipt_signing_view(),
        attachment: receipt_attachment_view(),
        recheck: None,
        matches_stored: true,
        accepted: false,
    }
}

fn b5_task() -> codedon_api::TaskView {
    codedon_api::TaskView {
        id: "cargo:test".to_string(),
        kind: "test".to_string(),
        label: "Test".to_string(),
        command: vec!["cargo".to_string(), "test".to_string()],
        cwd: String::new(),
        description: Some("Run the test suite".to_string()),
        needs_args: false,
        detected_from: vec!["Cargo.toml".to_string()],
    }
}

fn b5_tool_doc() -> codedon_api::ToolDocView {
    codedon_api::ToolDocView {
        title: "Upstream".to_string(),
        url: "https://github.com/erkamyaman/rust-anything".to_string(),
    }
}

fn b5_tool_action() -> codedon_api::ToolActionView {
    codedon_api::ToolActionView {
        id: "build".to_string(),
        label: "Build CLI".to_string(),
        tier: "mutating".to_string(),
        enabled: true,
        hint: Some("cargo build --release --locked".to_string()),
        needs_consent: true,
    }
}

fn b5_tool_run() -> codedon_api::ToolRunView {
    codedon_api::ToolRunView {
        job: "job-0192f3c4a5b67c8d9e0fa1b2c3d4e5f8".to_string(),
        action: "analyze".to_string(),
        started_at: timestamp().format(),
        finished_at: None,
        exit_code: None,
        ok: false,
    }
}

fn b5_tool() -> codedon_api::ToolView {
    codedon_api::ToolView {
        id: "rust-anything".to_string(),
        name: "Rust Anything".to_string(),
        purpose: "Plans a Rust port from another language.".to_string(),
        licence: "MIT OR Apache-2.0".to_string(),
        status: "needs_build".to_string(),
        source: "configured".to_string(),
        source_detail: Some("RUST_ANYTHING_DIR: C:/tools/rust-anything".to_string()),
        version: None,
        path: None,
        detection: [("cargo".to_string(), "C:/cargo/bin/cargo.exe".to_string())]
            .into_iter()
            .collect(),
        docs: vec![b5_tool_doc()],
        actions: vec![b5_tool_action()],
        notes: vec!["no built binary found; the crate is not bundled in this build".to_string()],
        last_run: None,
        consent_granted: false,
        prompt: "Build the CLI to plan a port.".to_string(),
    }
}

fn b5_recipe_run() -> codedon_api::RecipeRunView {
    codedon_api::RecipeRunView {
        job: "job-0192f3c4a5b67c8d9e0fa1b2c3d4e5f8".to_string(),
        recipe: "psd-roundtrip".to_string(),
        exit_code: Some(0),
        duration_ms: Some(8400),
        ran_at: timestamp().format(),
        allow_network: false,
        evidence_path: Some("evidence/recipes/psd-roundtrip-run1.json".to_string()),
    }
}

fn b5_recipe() -> codedon_api::RecipeView {
    codedon_api::RecipeView {
        id: "psd-roundtrip".to_string(),
        title: "PSD round-trip".to_string(),
        scrap_id: Some("craft-psd".to_string()),
        closure: vec!["craft-image-codecs".to_string()],
        description: Some(
            "Proves a PSD payload round-trips through the vendored crates.".to_string(),
        ),
        license: Some("MIT OR Apache-2.0".to_string()),
        last_run: Some(b5_recipe_run()),
    }
}

/// One deterministic hunk used by the git fixture set.
fn git_hunk_view() -> codedon_api::git::GitHunkView {
    codedon_api::git::GitHunkView {
        id: "a".repeat(40),
        header: "@@ -10,3 +10,4 @@ fn main()".to_string(),
        old_start: 10,
        old_lines: 3,
        new_start: 10,
        new_lines: 4,
        lines: vec![
            codedon_api::git::GitHunkLineView {
                kind: codedon_api::git::GitHunkLineKindView::Context,
                text: "fn main() {".to_string(),
                no_newline: false,
            },
            codedon_api::git::GitHunkLineView {
                kind: codedon_api::git::GitHunkLineKindView::Removed,
                text: "    old();".to_string(),
                no_newline: false,
            },
            codedon_api::git::GitHunkLineView {
                kind: codedon_api::git::GitHunkLineKindView::Added,
                text: "    new();".to_string(),
                no_newline: true,
            },
        ],
    }
}

/// The names the fixture registry must contain, in the order it adds them.
///
/// Kept explicit so deleting a case is a test failure rather than a quiet shrink of the
/// contract. Any new public wire type gets a line here **and** a golden file.
pub const EXPECTED_CASE_COUNT: usize = 759;
