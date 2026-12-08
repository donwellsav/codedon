//! # codedon-api
//!
//! The `/v1` wire contracts: request/response/event types, the stable error-code vocabulary
//! and the version handshake (§3.3). It is the single source of the wire and the origin of the
//! generated TypeScript bindings; it contains **no business logic and no HTTP framework** —
//! axum arrives with the engine (step 3), and this crate stays dependency-light so the UI
//! bindings and the engine cannot drift.
//!
//! Dependency direction (§3.2): `codedon-api → codedon-model` only. A client crate must never
//! link the server, so `codedon-api` may not depend on `codedon-core`, and the DAG gate
//! (`tools/check_dag.py`) rejects that edge.
//!
//! ## What is here
//!
//! | module | contents |
//! | --- | --- |
//! | [`routes`] | the v1 route table (method + path template) |
//! | [`error`] | [`error::ErrorCode`] (closed vocabulary), [`error::ApiErrorBody`] envelope |
//! | [`health`] | `GET /v1/health` response, engine state, contract identity |
//! | [`lifecycle`] | `POST /v1/shutdown` response (authenticated stop, never a pid signal) |
//! | [`workspaces`] | list/get/create/open/close request and response types |
//! | [`files`] | list/stat/read/write/rename request and response types |
//! | [`documents`] | the editor seam: open/save/merge/close/convert/window (schema revision 4) |
//! | [`events`] | SSE frame, stream query and replay request/response |
//! | [`library`] | the library consumer's wire surface (schema revision 8, phase B1) |
//! | [`jobs`] | jobs, checks, workflows and stages (schema revision 10, phase B3) |
//! | [`dap`] | the debugger surface: adapters, config, sessions, breakpoints, stack/scopes/variables, evaluate (schema revision 11, phase B4) |
//! | [`b5`] | tasks, tools, convert, security scan, recipes and the scaffold/vend jobs (schema revision 12, phase B5) |
//! | [`recent`] | the recent-files read feed for quick open and Home (schema revision 13, phase B6) |
//! | [`git`] | the SCM panel: status/diff/hunks/log/branches and the four mutations (schema revision 15, phase B8.1) |
//! | [`contract`] | version stamp, golden-set digest, schema-diff gate |
//!
//! ## Serialization conventions (normative for the contract)
//!
//! - `snake_case` enum values, lowercase string ids (`ws-…`), RFC 3339 UTC timestamps with
//!   milliseconds, canonical forward-slash paths.
//! - **Optional fields are omitted when absent** (`skip_serializing_if`); a field that is
//!   present in the golden is part of the contract, an absent optional field is `null` only
//!   where the contract explicitly says so (the event envelope's `workspace`).
//! - Unknown *event types* and unknown *error codes* are hard deserialization errors
//!   (fail-closed); unknown payload fields are refused too. A newer engine speaking a newer
//!   schema revision must be paired with a newer client — the handshake makes that explicit.
//! - Serialization order is struct declaration order; the canonical JSON goldens in
//!   `contract/v1/golden/` are byte-compared, so a field reorder is a contract change.

#![forbid(missing_docs)]

pub mod agents;
/// Phase B8.8: the terminal-agent workflow wire types (presets, MCP wiring, config, review,
/// adapters, history/resume and the receipt-bridge draft).
pub mod agents_workflow;
/// Schema revision 37: the engine-owned durable attention surface (`/v1/attention`).
pub mod attention;
pub mod b5;
/// Schema revision 22: the computer-use surface (Inspect activity + `computer_*` MCP tools).
pub mod computer;
pub mod contract;
pub mod dap;
pub mod documents;
pub mod egress;
pub mod error;
pub mod events;
pub mod files;
pub mod git;
pub mod health;
/// Schema revision 25: the offline Help catalog (`GET /v1/help` and `/v1/help/{topic}`), embedded
/// from the static assets under `docs/help/`.
pub mod help;
pub mod index;
pub mod jobs;
pub mod library;
pub mod lifecycle;
pub mod lsp;
pub mod mcp;
/// Schema revision 25: the engine observability families (`/v1/status`, `/v1/engine`,
/// `/v1/overview`, `/v1/connect`, `/v1/watch`).
pub mod ops;
pub mod projects;
pub mod receipts;
pub mod recent;
/// Gap phase reposcrap (schema revision 28): the native repository-scraper pipeline (add → scan →
/// extract → refresh, plus search/context/list/report). The old Python `reposcrap` worker is not
/// shipped; this is its native replacement.
pub mod reposcrap;
pub mod routes;
pub mod terminal;
pub mod verifications;
pub mod workspaces;

// The generated TypeScript bindings' source projections (scaffold step 6). Feature-gated so the
// shipped engine never compiles the codegen dependency, and deliberately a private module: the
// projections exist to be generated, not to be a second public API surface.
#[cfg(feature = "ts-export")]
mod bindings;

pub use agents::{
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
    AgentTurnToolCallView, AgentTurnView,
};
pub use agents_workflow::{
    AgentAdapterView, AgentAdaptersQuery, AgentAdaptersResponse, AgentConfigRequest,
    AgentConfigResponse, AgentHistoryQuery, AgentHistoryResponse, AgentHistoryResumeRequest,
    AgentHistoryRowView, AgentInstallRequest, AgentInstallResponse, AgentMcpResponse,
    AgentMcpServerView, AgentMcpSnippetView, AgentPresetDetectionView, AgentPresetMcpView,
    AgentPresetResumeView, AgentPresetView, AgentPresetsQuery, AgentPresetsResponse,
    AgentReceiptDraftRequest, AgentReceiptDraftResponse, AgentReceiptDraftView, AgentReviewQuery,
    AgentReviewResponse, AgentReviewRowView, AgentReviewSummaryView, AgentSessionHistoryResponse,
};
pub use attention::{
    AttentionDismissRequest, AttentionDismissResponse, AttentionItemView, AttentionResponse,
};
pub use computer::{
    ComputerActionKind, ComputerActionRequest, ComputerActionResponse, ComputerAppView,
    ComputerAppsResponse, ComputerAuditEntryView, ComputerAuditQuery, ComputerAuditResponse,
    ComputerBounds, ComputerCapabilitiesView, ComputerKeyModifier, ComputerKeyRequest,
    ComputerKeyResponse, ComputerNodeView, ComputerOutcomeView, ComputerReceiptView,
    ComputerSafetyView, ComputerScreenshotQuery, ComputerScreenshotResponse,
    ComputerScrollAmountView, ComputerStatusResponse, ComputerTierView, ComputerTreeQuery,
    ComputerTreeResponse, ComputerTypeRequest, ComputerTypeResponse, ComputerWaitKind,
    ComputerWaitRequest, ComputerWaitResponse, ComputerWindowView, ComputerWindowsResponse,
};
pub use contract::{
    CONTRACT_DIR, CONTRACT_HEADER, CONTRACT_VERSION, ContractError, ContractInfo, ContractManifest,
    ContractVersion, ContractViolation, GateOutcome, GoldenCase, GoldenChange, MANIFEST_FILE,
    SCHEMA_REVISION, VERSION_FILE, changelog_documents, compare, digest_of, gate,
};
pub use dap::{
    DAP_PROCESSES_MAX, DapAdapterInfo, DapAdapterOverrideView, DapAdapterOverrides,
    DapAdaptersResponse, DapBreakpointInput, DapBreakpointView, DapBreakpointsRequest,
    DapBreakpointsResponse, DapCapabilitiesView, DapCloseResponse, DapCompoundConfigResultView,
    DapCompoundErrorView, DapCompoundStartRequest, DapCompoundStartResponse, DapCompoundView,
    DapConfigImportRequest, DapConfigImportResponse, DapConfigQuery, DapConfigResponse,
    DapConfigSetRequest, DapCreateRequest, DapEvaluateRequest, DapEvaluateResponse,
    DapExceptionBreakpointsRequest, DapExceptionBreakpointsResponse, DapExceptionFilterOption,
    DapFrameView, DapFunctionBreakpointInput, DapFunctionBreakpointView,
    DapFunctionBreakpointsRequest, DapFunctionBreakpointsResponse, DapImportSourceView,
    DapImportedCompoundView, DapImportedConfigView, DapInlineValueView, DapInlineValuesRequest,
    DapInlineValuesResponse, DapLaunchConfigView, DapProcessView, DapProcessesQuery,
    DapProcessesResponse, DapProtocolInfo, DapRestartResponse, DapRunToCursorRequest,
    DapRunToCursorResponse, DapScopeView, DapScopesQuery, DapScopesResponse, DapSessionView,
    DapSessionsQuery, DapSessionsResponse, DapSetVariableRequest, DapSetVariableResponse,
    DapSourceRequest, DapSourceResponse, DapStackQuery, DapStackResponse, DapStepRequest,
    DapStepResponse, DapStopView, DapThreadView, DapThreadsResponse, DapVariableView,
    DapVariablesQuery, DapVariablesResponse,
};
pub use documents::{
    DocumentCloseRequest, DocumentCloseResponse, DocumentConvertRequest, DocumentConvertResponse,
    DocumentMergeRequest, DocumentMergeResponse, DocumentMeta, DocumentOpenQuery,
    DocumentOpenResponse, DocumentSaveRequest, DocumentSaveResponse, DocumentWindowQuery,
    DocumentWindowResponse, LineSpan, MergeRegion,
};
pub use egress::{
    EgressEntryView, EgressLedgerQuery, EgressLedgerResponse, EgressMode, EgressModeRequest,
    EgressStatusResponse,
};
pub use error::{ApiErrorBody, ApiResult, ErrorCode, UnknownErrorCode};
pub use events::{
    AFTER_QUERY_PARAM, EventStreamQuery, EventsReplayQuery, EventsReplayResponse, GapReason,
    LAST_EVENT_ID_HEADER, SSE_CONTENT_TYPE, SSE_GAP_EVENT_NAME, SseEvent, SseGap,
    parse_event_types, render_gap,
};
pub use files::{
    FileDeleteRequest, FileDeleteResponse, FileFindHit, FileFindQuery, FileFindResponse,
    FileListQuery, FileListResponse, FileMkdirRequest, FileMkdirResponse, FileReadQuery,
    FileReadResponse, FileRenameBatchItem, FileRenameBatchRequest, FileRenameBatchResponse,
    FileRenameBatchRow, FileRenameRequest, FileRenameResponse, FileReplaceFileView,
    FileReplaceMatchView, FileReplaceRequest, FileReplaceResponse, FileReplaceSkipView,
    FileStatQuery, FileStatResponse, FileWriteRequest, FileWriteResponse,
};
pub use git::{
    GitAttributionConfidenceView, GitAttributionView, GitBlameLineView, GitBlameQuery,
    GitBlameResponse, GitBranchCreateRequest, GitBranchCreateResponse, GitBranchDeleteRequest,
    GitBranchDeleteResponse, GitBranchRenameRequest, GitBranchRenameResponse,
    GitBranchUpstreamRequest, GitBranchUpstreamResponse, GitBranchView, GitBranchesQuery,
    GitBranchesResponse, GitCheckoutRequest, GitCheckoutResponse, GitCommitCompareFileView,
    GitCommitCompareQuery, GitCommitCompareResponse, GitCommitDetailResponse, GitCommitFileView,
    GitCommitQuery, GitCommitRequest, GitCommitResponse, GitCommitView, GitConflictAbortRequest,
    GitConflictAbortResponse, GitConflictActionRequest, GitConflictActionResponse,
    GitConflictActionView, GitConflictCodeView, GitConflictContinueRequest,
    GitConflictContinueResponse, GitConflictDataQuery, GitConflictDataResponse, GitConflictEolView,
    GitConflictFileView, GitConflictKindView, GitConflictOperationView, GitConflictRegionView,
    GitConflictResolveRequest, GitConflictResolveResponse, GitConflictSideView,
    GitConflictWorktreeView, GitConflictsQuery, GitConflictsResponse, GitDecisionTargetView,
    GitDiffQuery, GitDiffResponse, GitFileEncodingView, GitFileInfoResponse, GitFileStatusView,
    GitHistoryCommitView, GitHistoryEdgeView, GitHistoryQuery, GitHistoryResponse,
    GitHunkDecisionRequest, GitHunkDecisionResponse, GitHunkDecisionView, GitHunkFileView,
    GitHunkLineKindView, GitHunkLineView, GitHunkView, GitHunksLimitsView, GitHunksQuery,
    GitHunksResponse, GitInfoQuery, GitLineDecisionRequest, GitLineDecisionResponse,
    GitLineSelectionView, GitLogQuery, GitLogResponse, GitOperationRequest, GitOperationResponse,
    GitOperationStateView, GitOutlineQuery, GitOutlineResponse, GitOutlineSymbolView,
    GitPathTarget, GitRemoteBranchView, GitRemoteJobResponse, GitRemoteJobResultResponse,
    GitRemoteOperationView, GitRemoteRefusalView, GitRemoteRequest, GitRemoteResponse,
    GitRemoteStepView, GitRemoteView, GitRemotesQuery, GitRemotesResponse, GitRevertRequest,
    GitRevertResponse, GitShowQuery, GitShowResponse, GitSideInfoView, GitStageRequest,
    GitStageResponse, GitStartOperationView, GitStatusFileView, GitStatusQuery, GitStatusResponse,
    GitStatusSummaryView, GitSubmoduleActionRequest, GitSubmoduleActionView,
    GitSubmoduleJobResponse, GitSubmoduleStateView, GitSubmoduleView, GitSubmodulesQuery,
    GitSubmodulesResponse, GitTagCreateRequest, GitTagCreateResponse, GitTagDeleteRequest,
    GitTagDeleteResponse, GitTagView, GitTagsQuery, GitTagsResponse, GitUnstageRequest,
    GitUnstageResponse, GitWorktreeAddRequest, GitWorktreeAddResponse, GitWorktreePruneRequest,
    GitWorktreePruneResponse, GitWorktreeRemoveRequest, GitWorktreeRemoveResponse, GitWorktreeView,
    GitWorktreesQuery, GitWorktreesResponse,
};
pub use health::{CoreHealth, EngineInfo, EngineState, HealthResponse, JobHealth};
pub use help::{HelpIndexQuery, HelpIndexResponse, HelpTopicResponse, HelpTopicSummaryView};
pub use index::{
    ContentSearchHit, ContentSearchRequest, ContentSearchResponse, IndexLimitView,
    IndexRebuildRequest, IndexRebuildResponse, IndexStatusQuery, IndexStatusResponse,
    PathCandidate, PathSearchQuery, PathSearchResponse, SearchSnippet, SymbolSearchHit,
    SymbolSearchQuery, SymbolSearchResponse,
};
pub use jobs::{
    CheckDiagnosticView, CheckListQuery, CheckListResponse, CheckRequest, CheckResultView,
    CheckStartResponse, CheckSummaryView, JobCancelResponse, JobLimitsView, JobListQuery,
    JobListResponse, JobLogChunk, JobLogMetaView, JobLogQuery, JobRetryResponse, JobView,
    StageApplyDecision, StageApplyRequest, StageApplyResponse, StageCapabilities,
    StageCreateRequest, StageDiffQuery, StageDiffResponse, StageDiscardResponse, StageListResponse,
    StageProbeResponse, StageProbeRow, StageRefreshResponse, StageView,
    WorkflowDefinitionErrorView, WorkflowDefinitionView, WorkflowDefinitionsResponse,
    WorkflowGateDecisionRequest, WorkflowGateView, WorkflowInputView, WorkflowOutputView,
    WorkflowResumeRequest, WorkflowResumeUnsafeDetail, WorkflowRunRequest, WorkflowRunResponse,
    WorkflowRunView, WorkflowRunsQuery, WorkflowRunsResponse, WorkflowStepRunView,
    WorkflowStepView, WorkflowUnsafeStepView,
};
pub use library::{
    LibraryAttributionResponse, LibraryAttributionRow, LibraryBuildInfo, LibraryBundlePickView,
    LibraryBundleView, LibraryBundlesResponse, LibraryClaimView, LibraryClaimsResponse,
    LibraryClosureMember, LibraryContextQuery, LibraryContextResponse, LibraryCopiedFile,
    LibraryCopyRequest, LibraryCopyResponse, LibraryCounts, LibraryEntryCounts, LibraryEntryRow,
    LibraryEvidencePick, LibraryEvidenceQuery, LibraryEvidenceResponse, LibraryEvidenceSummary,
    LibraryExtraQuery, LibraryExtraResponse, LibraryExtraRow, LibraryExtraView,
    LibraryExtrasResponse, LibraryFacet, LibraryFacets, LibraryFileQuery, LibraryFileResponse,
    LibraryFormatRow, LibraryFormatsCounts, LibraryFormatsQuery, LibraryFormatsResponse,
    LibraryFriction, LibraryLicenceBundleRequest, LibraryLicenceBundleResponse,
    LibraryLicenceCount, LibraryLicenceDecision, LibraryLicenceSummary, LibraryLicenseEvidence,
    LibraryLicenseFile, LibraryLimitation, LibraryLimitations, LibraryNoAssertionRow,
    LibraryPayloadSummary, LibraryPlanBundle, LibraryPlanQuery, LibraryPlanResponse,
    LibraryPublicEntry, LibraryRecordResponse, LibraryReportResponse, LibraryReportStatus,
    LibraryRisk, LibrarySearchQuery, LibrarySearchResponse, LibrarySnippetView, LibrarySource,
    LibraryStatusResponse, LibraryVerifyRequest, LibraryVerifyResponse, LibraryVerifySummary,
};
pub use lifecycle::ShutdownResponse;
pub use lsp::{
    LspCodeLensCommandView, LspCodeLensView, LspCodeLensesRequest, LspCodeLensesResponse,
    LspConfigDetectRequest, LspConfigImportRequest, LspConfigImportResponse, LspConfigResponse,
    LspConfigServerView, LspConfigUpdateRequest, LspDebugLensOutcomeView, LspDebugLensPlanView,
    LspDebugLensStartRequest, LspDebugLensStartResponse, LspDebugLensStatusResponse,
    LspDidChangeRequest, LspDidCloseRequest, LspDidOpenRequest, LspEditApplyRequest,
    LspEditApplyResponse, LspEditPlanView, LspEditPreviewRequest, LspExecuteCommandRequest,
    LspExecuteCommandResponse, LspImportSkipView, LspInlayHintView, LspInlayHintsRequest,
    LspInlayHintsResponse, LspPlannedFileView, LspPosition, LspPullDiagnosticView,
    LspPullDiagnosticsRequest, LspPullDiagnosticsResponse, LspRange, LspRefusedFileView,
    LspRequest, LspRequestResponse, LspRestartResponse, LspSemanticTokenView,
    LspSemanticTokensRequest, LspSemanticTokensResponse, LspServerConfigChange, LspServerEntryView,
    LspServersQuery, LspServersResponse, LspWorkspaceConfigView, LspWorkspaceSymbolView,
    LspWorkspaceSymbolsRequest, LspWorkspaceSymbolsResponse,
};
pub use mcp::{McpEra, McpStatusResponse, McpToolListDigest, McpVerifyResponse};
pub use ops::{
    AgentLimitsView, BuildInfoView, CapabilitiesView, CapabilityFeaturesView, ConnectAuthView,
    ConnectContractView, ConnectMcpView, ConnectResponse, ConnectTransportView,
    DesktopConnectionView, EngineDetailResponse, EngineJobLimitsView, EngineLimitsView,
    EventLimitsView, LoopbackView, OverviewCountsView, OverviewResponse, RequestLimitsView,
    ScopeQuery, StatusResponse, WatchGapCountersView, WatchResponse, WatchRootView,
    WatchScriptableView, WatchStreamView, WatchSubscriptionView, WorkspaceCountsView,
    WorkspaceLimitsView,
};
pub use projects::{
    CloneCheckoutRequest, CloneCheckoutResponse, CloneCreateRequest, CloneDeleteResponse,
    CloneJobResponse, CloneListResponse, ClonePullRequest, CloneView, ProjectActionRequest,
    ProjectArtifactView, ProjectBuildResponse, ProjectBuildView, ProjectCreateRequest,
    ProjectDeleteResponse, ProjectLicenceBundleRequest, ProjectLicenceBundleResponse,
    ProjectListResponse, ProjectSpecRequest, ProjectSpecResponse, ProjectSpecView,
    ProjectUpdateRequest, ProjectView, RepoImportRequest, RepoImportResponse,
    RepoIndexCreateRequest, RepoIndexDeleteResponse, RepoIndexListResponse, RepoIndexQuery,
    RepoIndexResponse, RepoIndexView, ScrapbookAddRequest, ScrapbookCreateRequest,
    ScrapbookDeleteResponse, ScrapbookEntryView, ScrapbookGetResponse, ScrapbookImportRequest,
    ScrapbookListResponse, ScrapbookRemoveRequest, ScrapbookView,
};
pub use receipts::{
    ReceiptAcceptanceView, ReceiptAttachRequest, ReceiptAttachResponse,
    ReceiptAttachmentRecordView, ReceiptAttachmentView, ReceiptAttachmentsResponse,
    ReceiptCheckRequest, ReceiptCheckResultView, ReceiptClaimRequest, ReceiptCollectRequest,
    ReceiptCollectResponse, ReceiptCounts, ReceiptCoverageView, ReceiptCreateRequest,
    ReceiptDeleteResponse, ReceiptDocumentView, ReceiptDriftView, ReceiptExportRequest,
    ReceiptExportResponse, ReceiptGetResponse, ReceiptKeyGenerateRequest, ReceiptKeyResponse,
    ReceiptKeyTrustRequest, ReceiptKeyView, ReceiptKeysResponse, ReceiptListQuery,
    ReceiptListResponse, ReceiptNotesActionResponse, ReceiptNotesQuery, ReceiptNotesStatusResponse,
    ReceiptRecheckRequest, ReceiptRecheckResponse, ReceiptRecheckSummary, ReceiptRecheckView,
    ReceiptSignRequest, ReceiptSignResponse, ReceiptSigningView, ReceiptSummary,
    ReceiptVerifyRequest, ReceiptVerifyResponse,
};
pub use recent::{RecentFileView, RecentFilesQuery, RecentFilesResponse};
pub use reposcrap::{
    REPOSCRAP_CANDIDATE_PAGE, REPOSCRAP_CATALOG_FORMAT, REPOSCRAP_CHECK_FORMAT,
    REPOSCRAP_CONTEXT_DEFAULT_BYTES, REPOSCRAP_CONTEXT_FORMAT, REPOSCRAP_CONTEXT_MAX_BYTES,
    REPOSCRAP_CONTEXT_MIN_BYTES, REPOSCRAP_DEFAULT_MAX_BYTES, REPOSCRAP_FORMAT,
    REPOSCRAP_INDEX_FORMAT, REPOSCRAP_MAX_MAX_BYTES, REPOSCRAP_REFRESH_FORMAT,
    REPOSCRAP_SCAN_FORMAT, REPOSCRAP_SEARCH_FORMAT, REPOSCRAP_SEARCH_LIMIT, ReposcrapAddRequest,
    ReposcrapBookView, ReposcrapBuildView, ReposcrapCandidateView, ReposcrapCheckResponse,
    ReposcrapCheckSummaryView, ReposcrapCiView, ReposcrapContextQuery, ReposcrapContextResponse,
    ReposcrapDeleteResponse, ReposcrapDocView, ReposcrapExtractRequest, ReposcrapFileChangeView,
    ReposcrapGetResponse, ReposcrapIndexView, ReposcrapJobResponse, ReposcrapLastCheckView,
    ReposcrapLicenceView, ReposcrapListResponse, ReposcrapRefreshPlanView, ReposcrapRefreshRequest,
    ReposcrapRefreshResponse, ReposcrapSearchHitView, ReposcrapSearchQuery,
    ReposcrapSearchResponse, ReposcrapSourceView, ReposcrapSymbolView, ReposcrapWatchRequest,
    ReposcrapWatcherView,
};
pub use routes::{API_PREFIX, HttpMethod, ROUTES, Route};
pub use terminal::{
    TerminalCloseQuery, TerminalCloseResponse, TerminalCreateRequest, TerminalCreatedView,
    TerminalFocusResponse, TerminalKind, TerminalListQuery, TerminalListResponse,
    TerminalReadQuery, TerminalReadResponse, TerminalRenameRequest, TerminalRenameResponse,
    TerminalResizeRequest, TerminalResizeResponse, TerminalSendRequest, TerminalSendResponse,
    TerminalSessionView, TerminalSplitDirection, TerminalSplitRequest, TerminalTranscriptResponse,
    TerminalWaitFor, TerminalWaitRequest, TerminalWaitResponse,
};
pub use verifications::{
    VerificationAttachRequest, VerificationCheckRequest, VerificationCheckView,
    VerificationListQuery, VerificationListResponse, VerificationPathView, VerificationRequest,
    VerificationResponse, VerificationView,
};
pub use workspaces::{
    CreateWorkspaceRequest, WorkspaceCloseResponse, WorkspaceListResponse, WorkspaceOpenResponse,
    WorkspaceResponse,
};

pub use b5::{
    ConvertCapabilitiesResponse, ConvertDroppedView, ConvertFileRequest, ConvertFileTargetRequest,
    ConvertRequest, ConvertResponse, ConvertTargetView, ConvertToolResponse, RecipeDetailResponse,
    RecipeListQuery, RecipeListResponse, RecipeRunRequest, RecipeRunResponse, RecipeRunView,
    RecipeView, ScaffoldRequest, ScaffoldResponse, SecurityFindingView, SecurityScanQuery,
    SecurityScanRequest, SecurityScanResponse, SecuritySkippedView, TaskListQuery,
    TaskListResponse, TaskRunRequest, TaskStartResponse, TaskView, ToolActionView,
    ToolConsentRequest, ToolConsentResponse, ToolDocView, ToolRunRequest, ToolRunResponse,
    ToolRunView, ToolView, ToolsQuery, ToolsResponse, VendRequest, VendResponse,
};

/// The semantic version of this crate, as compiled.
#[must_use]
pub fn crate_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::{CONTRACT_VERSION, ROUTES, crate_version};

    #[test]
    fn the_wire_contract_starts_at_v1() {
        assert_eq!(CONTRACT_VERSION, "v1");
    }

    #[test]
    fn the_route_table_is_not_empty() {
        assert!(!ROUTES.is_empty());
    }

    #[test]
    fn crate_version_is_not_empty() {
        assert!(!crate_version().is_empty());
    }
}
