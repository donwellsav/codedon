/**
 * The typed command client: one method per allowlisted Tauri command, typed from the generated
 * bindings (`cargo test --features ts-export` writes `src/lib/api/generated/`).
 *
 * Every method names its command **exactly** as the Rust registry does; the Vitest drift test
 * (`commandClient.test.ts`) compares this list with `generated/commands.json` (which the shell
 * generates from `tauri::command_metadata!`) and with the argument keys the shell expects. A renamed
 * command or argument is therefore a failing test, not a runtime "command not found" (G6-3).
 */
import type { AppInfo } from "./generated/AppInfo";
import type { CreateWorkspaceRequest } from "./generated/CreateWorkspaceRequest";
import type { DocumentCloseRequest } from "./generated/DocumentCloseRequest";
import type { DocumentCloseResponse } from "./generated/DocumentCloseResponse";
import type { DocumentConvertRequest } from "./generated/DocumentConvertRequest";
import type { DocumentConvertResponse } from "./generated/DocumentConvertResponse";
import type { DocumentMergeRequest } from "./generated/DocumentMergeRequest";
import type { DocumentMergeResponse } from "./generated/DocumentMergeResponse";
import type { DocumentOpenQuery } from "./generated/DocumentOpenQuery";
import type { DocumentOpenResponse } from "./generated/DocumentOpenResponse";
import type { DocumentSaveMeta } from "./generated/DocumentSaveMeta";
import type { DocumentSaveResponse } from "./generated/DocumentSaveResponse";
import type { DocumentWindowQuery } from "./generated/DocumentWindowQuery";
import type { DocumentWindowResponse } from "./generated/DocumentWindowResponse";
import type { EngineStatus } from "./generated/EngineStatus";
import type { EngineDetailResponse } from "./generated/EngineDetailResponse";
import type { HelpIndexResponse } from "./generated/HelpIndexResponse";
import type { HelpTopicResponse } from "./generated/HelpTopicResponse";
import type {
  LibraryAttributionResponse,
  LibraryBundlesResponse,
  LibraryClaimsResponse,
  LibraryContextQuery,
  LibraryContextResponse,
  LibraryCopyResponse,
  LibraryEvidenceQuery,
  LibraryEvidenceResponse,
  LibraryExtraQuery,
  LibraryExtraResponse,
  LibraryExtrasResponse,
  LibraryFileResponse,
  LibraryFormatsQuery,
  LibraryFormatsResponse,
  LibraryLicenceBundleRequest,
  LibraryLicenceBundleResponse,
  LibraryRecordResponse,
  LibrarySearchQuery,
  LibrarySearchResponse,
  LibraryStatusResponse,
  LibraryVerifyResponse,
} from "../model/library";
import type {
  RepoIndexCreateRequest,
  RepoIndexDeleteResponse,
  RepoIndexListResponse,
  RepoIndexQuery,
  RepoIndexResponse,
} from "../model/repoIndex";
import type {
  ReposcrapAddRequest,
  ReposcrapBookView,
  ReposcrapCheckResponse,
  ReposcrapContextQuery,
  ReposcrapContextResponse,
  ReposcrapDeleteResponse,
  ReposcrapExtractRequest,
  ReposcrapGetResponse,
  ReposcrapJobResponse,
  ReposcrapListResponse,
  ReposcrapRefreshRequest,
  ReposcrapRefreshResponse,
  ReposcrapSearchQuery,
  ReposcrapSearchResponse,
  ReposcrapWatchRequest,
} from "../model/reposcrap";
import type {
  ComputerActionRequest,
  ComputerActionResponse,
  ComputerAppsResponse,
  ComputerAuditQuery,
  ComputerAuditResponse,
  ComputerKeyRequest,
  ComputerKeyResponse,
  ComputerScreenshotQuery,
  ComputerScreenshotResponse,
  ComputerStatusResponse,
  ComputerTreeQuery,
  ComputerTreeResponse,
  ComputerTypeRequest,
  ComputerTypeResponse,
  ComputerWaitRequest,
  ComputerWaitResponse,
  ComputerWindowsResponse,
} from "../model/computer";
import type { ScaffoldRequest } from "./generated/ScaffoldRequest";
import type { ScaffoldResponse } from "./generated/ScaffoldResponse";
import type { VendRequest } from "./generated/VendRequest";
import type { VendResponse } from "./generated/VendResponse";
import type {
  CloneCheckoutRequest,
  CloneCheckoutResponse,
  CloneCreateRequest,
  CloneDeleteResponse,
  CloneJobResponse,
  CloneListResponse,
  ClonePullRequest,
  ProjectActionRequest,
  ProjectBuildResponse,
  ProjectCreateRequest,
  ProjectDeleteResponse,
  ProjectLicenceBundleRequest,
  ProjectLicenceBundleResponse,
  ProjectListResponse,
  ProjectUpdateRequest,
  ScrapbookCreateRequest,
  ScrapbookDeleteResponse,
  ScrapbookGetResponse,
  ScrapbookListResponse,
} from "../model/projects";
import type { CheckListQuery } from "./generated/CheckListQuery";
import type { CheckListResponse } from "./generated/CheckListResponse";
import type { CheckRequest } from "./generated/CheckRequest";
import type { CheckResultView } from "./generated/CheckResultView";
import type { CheckStartResponse } from "./generated/CheckStartResponse";
import type { ReportArtifact } from "./generated/ReportArtifact";
import type { JobCancelResponse } from "./generated/JobCancelResponse";
import type { JobListQuery } from "./generated/JobListQuery";
import type { JobListResponse } from "./generated/JobListResponse";
import type { JobLogChunk } from "./generated/JobLogChunk";
import type { JobLogQuery } from "./generated/JobLogQuery";
import type { JobRetryResponse } from "./generated/JobRetryResponse";
import type { JobView } from "./generated/JobView";
import type { StageApplyRequest } from "./generated/StageApplyRequest";
import type { StageApplyResponse } from "./generated/StageApplyResponse";
import type { StageCreateRequest } from "./generated/StageCreateRequest";
import type { StageDiffQuery } from "./generated/StageDiffQuery";
import type { StageDiffResponse } from "./generated/StageDiffResponse";
import type { StageDiscardResponse } from "./generated/StageDiscardResponse";
import type { StageListResponse } from "./generated/StageListResponse";
import type { StageProbeResponse } from "./generated/StageProbeResponse";
import type { StageRefreshResponse } from "./generated/StageRefreshResponse";
import type { StageView } from "./generated/StageView";
import type { WorkflowDefinitionsResponse } from "./generated/WorkflowDefinitionsResponse";
import type { WorkflowGateDecisionRequest } from "./generated/WorkflowGateDecisionRequest";
import type { WorkflowResumeRequest } from "./generated/WorkflowResumeRequest";
import type { WorkflowRunRequest } from "./generated/WorkflowRunRequest";
import type { WorkflowRunResponse } from "./generated/WorkflowRunResponse";
import type { WorkflowRunsQuery } from "./generated/WorkflowRunsQuery";
import type { WorkflowRunsResponse } from "./generated/WorkflowRunsResponse";
import type { WorkflowRunView } from "./generated/WorkflowRunView";
import type { FileListQuery } from "./generated/FileListQuery";
import type { FileListResponse } from "./generated/FileListResponse";
import type { FileReadQuery } from "./generated/FileReadQuery";
import type { FileReadResponse } from "./generated/FileReadResponse";
import type { FileStatQuery } from "./generated/FileStatQuery";
import type { FileStatResponse } from "./generated/FileStatResponse";
import type { FileWriteRequest } from "./generated/FileWriteRequest";
import type { FileWriteResponse } from "./generated/FileWriteResponse";
import type { FileMkdirRequest } from "./generated/FileMkdirRequest";
import type { FileMkdirResponse } from "./generated/FileMkdirResponse";
import type { FileDeleteRequest } from "./generated/FileDeleteRequest";
import type { FileDeleteResponse } from "./generated/FileDeleteResponse";
import type { FileRenameRequest } from "./generated/FileRenameRequest";
import type { FileRenameResponse } from "./generated/FileRenameResponse";
import type { FileReplaceRequest } from "./generated/FileReplaceRequest";
import type { FileReplaceResponse } from "./generated/FileReplaceResponse";
import type { FileRenameBatchRequest } from "./generated/FileRenameBatchRequest";
import type { FileRenameBatchResponse } from "./generated/FileRenameBatchResponse";
import type { FileFindQuery } from "./generated/FileFindQuery";
import type { FileFindResponse } from "./generated/FileFindResponse";
import type { ContentSearchRequest } from "./generated/ContentSearchRequest";
import type { ContentSearchResponse } from "./generated/ContentSearchResponse";
import type { LspServersQuery } from "./generated/LspServersQuery";
import type { LspServersResponse } from "./generated/LspServersResponse";
import type { LspRequest } from "./generated/LspRequest";
import type { LspRequestResponse } from "./generated/LspRequestResponse";
import type { LspDidOpenRequest } from "./generated/LspDidOpenRequest";
import type { LspDidChangeRequest } from "./generated/LspDidChangeRequest";
import type { LspDidCloseRequest } from "./generated/LspDidCloseRequest";
import type { LspEditPreviewRequest } from "./generated/LspEditPreviewRequest";
import type { LspEditPlanView } from "./generated/LspEditPlanView";
import type { LspEditApplyRequest } from "./generated/LspEditApplyRequest";
import type { LspEditApplyResponse } from "./generated/LspEditApplyResponse";
import type { LspWorkspaceSymbolsRequest } from "./generated/LspWorkspaceSymbolsRequest";
import type { LspWorkspaceSymbolsResponse } from "./generated/LspWorkspaceSymbolsResponse";
import type { LspInlayHintsRequest } from "./generated/LspInlayHintsRequest";
import type { LspInlayHintsResponse } from "./generated/LspInlayHintsResponse";
import type { LspSemanticTokensRequest } from "./generated/LspSemanticTokensRequest";
import type { LspSemanticTokensResponse } from "./generated/LspSemanticTokensResponse";
import type { LspConfigResponse } from "./generated/LspConfigResponse";
import type { LspConfigUpdateRequest } from "./generated/LspConfigUpdateRequest";
import type { LspConfigImportRequest } from "./generated/LspConfigImportRequest";
import type { LspConfigImportResponse } from "./generated/LspConfigImportResponse";
import type { LspCodeLensesRequest } from "./generated/LspCodeLensesRequest";
import type { LspCodeLensesResponse } from "./generated/LspCodeLensesResponse";
import type { LspConfigDetectRequest } from "./generated/LspConfigDetectRequest";
import type { LspExecuteCommandRequest } from "./generated/LspExecuteCommandRequest";
import type { LspExecuteCommandResponse } from "./generated/LspExecuteCommandResponse";
import type { LspDebugLensStartRequest } from "./generated/LspDebugLensStartRequest";
import type { LspDebugLensStartResponse } from "./generated/LspDebugLensStartResponse";
import type { LspDebugLensStatusResponse } from "./generated/LspDebugLensStatusResponse";
import type { LspPullDiagnosticsRequest } from "./generated/LspPullDiagnosticsRequest";
import type { LspPullDiagnosticsResponse } from "./generated/LspPullDiagnosticsResponse";
import type { GitBlameQuery } from "./generated/GitBlameQuery";
import type { GitBlameResponse } from "./generated/GitBlameResponse";
import type { GitBranchCreateRequest } from "./generated/GitBranchCreateRequest";
import type { GitBranchCreateResponse } from "./generated/GitBranchCreateResponse";
import type { GitBranchDeleteRequest } from "./generated/GitBranchDeleteRequest";
import type { GitBranchDeleteResponse } from "./generated/GitBranchDeleteResponse";
import type { GitBranchRenameRequest } from "./generated/GitBranchRenameRequest";
import type { GitBranchRenameResponse } from "./generated/GitBranchRenameResponse";
import type { GitBranchUpstreamRequest } from "./generated/GitBranchUpstreamRequest";
import type { GitBranchUpstreamResponse } from "./generated/GitBranchUpstreamResponse";
import type { GitBranchesQuery } from "./generated/GitBranchesQuery";
import type { GitBranchesResponse } from "./generated/GitBranchesResponse";
import type { GitCheckoutRequest } from "./generated/GitCheckoutRequest";
import type { GitCheckoutResponse } from "./generated/GitCheckoutResponse";
import type { GitCommitDetailResponse } from "./generated/GitCommitDetailResponse";
import type { GitCommitQuery } from "./generated/GitCommitQuery";
import type { GitCommitRequest } from "./generated/GitCommitRequest";
import type { GitCommitResponse } from "./generated/GitCommitResponse";
import type { GitConflictAbortRequest } from "./generated/GitConflictAbortRequest";
import type { GitConflictAbortResponse } from "./generated/GitConflictAbortResponse";
import type { GitConflictActionRequest } from "./generated/GitConflictActionRequest";
import type { GitConflictActionResponse } from "./generated/GitConflictActionResponse";
import type { GitConflictContinueRequest } from "./generated/GitConflictContinueRequest";
import type { GitConflictContinueResponse } from "./generated/GitConflictContinueResponse";
import type { GitConflictDataQuery } from "./generated/GitConflictDataQuery";
import type { GitConflictDataResponse } from "./generated/GitConflictDataResponse";
import type { GitConflictResolveRequest } from "./generated/GitConflictResolveRequest";
import type { GitConflictResolveResponse } from "./generated/GitConflictResolveResponse";
import type { GitConflictsQuery } from "./generated/GitConflictsQuery";
import type { GitConflictsResponse } from "./generated/GitConflictsResponse";
import type { GitCommitCompareQuery } from "./generated/GitCommitCompareQuery";
import type { GitCommitCompareResponse } from "./generated/GitCommitCompareResponse";
import type { GitDiffQuery } from "./generated/GitDiffQuery";
import type { GitHistoryQuery } from "./generated/GitHistoryQuery";
import type { GitHistoryResponse } from "./generated/GitHistoryResponse";
import type { GitDiffResponse } from "./generated/GitDiffResponse";
import type { GitFileInfoResponse } from "./generated/GitFileInfoResponse";
import type { GitHunkDecisionRequest } from "./generated/GitHunkDecisionRequest";
import type { GitHunkDecisionResponse } from "./generated/GitHunkDecisionResponse";
import type { GitHunksQuery } from "./generated/GitHunksQuery";
import type { GitHunksResponse } from "./generated/GitHunksResponse";
import type { GitInfoQuery } from "./generated/GitInfoQuery";
import type { GitLineDecisionRequest } from "./generated/GitLineDecisionRequest";
import type { GitLineDecisionResponse } from "./generated/GitLineDecisionResponse";
import type { GitLogQuery } from "./generated/GitLogQuery";
import type { GitOperationRequest } from "./generated/GitOperationRequest";
import type { GitOperationResponse } from "./generated/GitOperationResponse";
import type { GitRemoteJobResponse } from "./generated/GitRemoteJobResponse";
import type { GitRemoteJobResultResponse } from "./generated/GitRemoteJobResultResponse";
import type { GitRemoteRequest } from "./generated/GitRemoteRequest";
import type { GitRemotesQuery } from "./generated/GitRemotesQuery";
import type { GitRemotesResponse } from "./generated/GitRemotesResponse";
import type { GitRevertRequest } from "./generated/GitRevertRequest";
import type { GitRevertResponse } from "./generated/GitRevertResponse";
import type { GitLogResponse } from "./generated/GitLogResponse";
import type { GitOutlineQuery } from "./generated/GitOutlineQuery";
import type { GitOutlineResponse } from "./generated/GitOutlineResponse";
import type { GitShowQuery } from "./generated/GitShowQuery";
import type { GitShowResponse } from "./generated/GitShowResponse";
import type { GitStageRequest } from "./generated/GitStageRequest";
import type { GitStageResponse } from "./generated/GitStageResponse";
import type { GitStatusQuery } from "./generated/GitStatusQuery";
import type { GitStatusResponse } from "./generated/GitStatusResponse";
import type { GitSubmoduleActionRequest } from "./generated/GitSubmoduleActionRequest";
import type { GitSubmoduleJobResponse } from "./generated/GitSubmoduleJobResponse";
import type { GitSubmodulesQuery } from "./generated/GitSubmodulesQuery";
import type { GitSubmodulesResponse } from "./generated/GitSubmodulesResponse";
import type { GitTagCreateRequest } from "./generated/GitTagCreateRequest";
import type { GitTagCreateResponse } from "./generated/GitTagCreateResponse";
import type { GitTagDeleteRequest } from "./generated/GitTagDeleteRequest";
import type { GitTagDeleteResponse } from "./generated/GitTagDeleteResponse";
import type { GitTagsQuery } from "./generated/GitTagsQuery";
import type { GitTagsResponse } from "./generated/GitTagsResponse";
import type { GitUnstageRequest } from "./generated/GitUnstageRequest";
import type { GitUnstageResponse } from "./generated/GitUnstageResponse";
import type { GitWorktreeAddRequest } from "./generated/GitWorktreeAddRequest";
import type { GitWorktreeAddResponse } from "./generated/GitWorktreeAddResponse";
import type { GitWorktreePruneRequest } from "./generated/GitWorktreePruneRequest";
import type { GitWorktreePruneResponse } from "./generated/GitWorktreePruneResponse";
import type { GitWorktreeRemoveRequest } from "./generated/GitWorktreeRemoveRequest";
import type { GitWorktreeRemoveResponse } from "./generated/GitWorktreeRemoveResponse";
import type { GitWorktreesQuery } from "./generated/GitWorktreesQuery";
import type { GitWorktreesResponse } from "./generated/GitWorktreesResponse";
import type { HealthResponse } from "./generated/HealthResponse";
import type { PathSearchQuery } from "./generated/PathSearchQuery";
import type { PathSearchResponse } from "./generated/PathSearchResponse";
import type { RecentFilesQuery } from "./generated/RecentFilesQuery";
import type { RecentFilesResponse } from "./generated/RecentFilesResponse";
import type { SymbolSearchQuery } from "./generated/SymbolSearchQuery";
import type { SymbolSearchResponse } from "./generated/SymbolSearchResponse";
import type { SettingsSetRequest } from "./generated/SettingsSetRequest";
import type { SettingsRemoveRequest } from "./generated/SettingsRemoveRequest";
import type { KeymapSetBindingRequest } from "./generated/KeymapSetBindingRequest";
import type { KeymapRemoveBindingRequest } from "./generated/KeymapRemoveBindingRequest";
import type { KeymapInspectRequest } from "./generated/KeymapInspectRequest";
import type { UpdateStatus } from "./generated/UpdateStatus";
import type { CrashStatus } from "./generated/CrashStatus";
import type { CrashRecordView } from "./generated/CrashRecordView";
import type { CrashAcknowledgeRequest } from "./generated/CrashAcknowledgeRequest";
import type { SettingsSchemaDocument, SettingsSnapshot } from "../model/settings";
import type { KeymapSnapshot } from "../model/keymap";
import type { NotificationRequest } from "./generated/NotificationRequest";
import type { ReadyReport } from "./generated/ReadyReport";
import type { AttentionDismissResponseWire, AttentionResponseWire } from "./attention";
import type { WorkspaceCloseResponse } from "./generated/WorkspaceCloseResponse";
import type { WorkspaceListResponse } from "./generated/WorkspaceListResponse";
import type { WorkspaceOpenResponse } from "./generated/WorkspaceOpenResponse";
import type { WorkspaceResponse } from "./generated/WorkspaceResponse";

import type {
  AgentCancelResponse,
  AgentCheckpointPreviewResponse,
  AgentCheckpointUndoResponse,
  AgentPolicyReplayResponse,
  AgentEventsResponse,
  AgentHarnessesResponse,
  AgentLimitsResponse,
  AgentPermissionsResponse,
  AgentPermissionDecision,
  AgentProbeResponse,
  AgentPlanApproveRequest,
  AgentPlanResponse,
  AgentPlanStartRequest,
  AgentPlanStartResponse,
  AgentPlanWriteRequest,
  AgentPromptRequest,
  AgentPromptResponse,
  AgentQueueClearResponse,
  AgentQueueEditResponse,
  AgentQueueRemoveResponse,
  AgentQueueResponse,
  AgentQueueRetryResponse,
  AgentSessionResponse,
  AgentSessionsResponse,
  AgentStageResponse,
  AgentPolicy,
  AgentStartRequest,
  AgentTiersResponse,
  AgentTurnEvidenceResponse,
  McpStatusResponse,
  McpVerifyResponse,
  VerificationAttachRequest,
  VerificationListResponse,
  VerificationRequest,
  VerificationResponse,
  EgressLedgerResponse,
  EgressModeRequest,
  EgressStatusResponse,
} from "../agent/wire";
import type {
  AgentAdaptersQuery,
  AgentAdaptersResponse,
  AgentConfigRequest,
  AgentConfigResponse,
  AgentHistoryQuery,
  AgentHistoryResponse,
  AgentHistoryResumeRequest,
  AgentInstallRequest,
  AgentInstallResponse,
  AgentMcpResponse,
  AgentPresetsQuery,
  AgentPresetsResponse,
  AgentReceiptDraftRequest,
  AgentReceiptDraftResponse,
  AgentReviewQuery,
  AgentReviewResponse,
  AgentSessionHistoryResponse,
} from "../agent/wire";

import type {
  ReceiptAttachResponse,
  ReceiptAttachmentsResponse,
  ReceiptCollectRequest,
  ReceiptCollectResponse,
  ReceiptCreateRequest,
  ReceiptKeyResponse,
  ReceiptDocumentView,
  ReceiptExportResponse,
  ReceiptKeysResponse,
  ReceiptListQuery,
  ReceiptListResponse,
  ReceiptRecheckResponse,
  ReceiptSignResponse,
  ReceiptVerifyResponse,
} from "../receipts/types";

import type { DapAdapterInstallRequest } from "./generated/DapAdapterInstallRequest";
import type { DapAdapterListView } from "./generated/DapAdapterListView";
import type { DapAdapterRemoveRequest } from "./generated/DapAdapterRemoveRequest";
import type { DapAdapterRemoveResponse } from "./generated/DapAdapterRemoveResponse";
import type { DapAdaptersResponse } from "./generated/DapAdaptersResponse";
import type { DapBreakpointsRequest } from "./generated/DapBreakpointsRequest";
import type { DapBreakpointsResponse } from "./generated/DapBreakpointsResponse";
import type { DapCloseResponse } from "./generated/DapCloseResponse";
import type { DapCompoundStartRequest } from "./generated/DapCompoundStartRequest";
import type { DapCompoundStartResponse } from "./generated/DapCompoundStartResponse";
import type { DapConfigImportRequest } from "./generated/DapConfigImportRequest";
import type { DapConfigImportResponse } from "./generated/DapConfigImportResponse";
import type { DapConfigQuery } from "./generated/DapConfigQuery";
import type { DapConfigResponse } from "./generated/DapConfigResponse";
import type { DapConfigSetRequest } from "./generated/DapConfigSetRequest";
import type { DapInstallJobView } from "./generated/DapInstallJobView";
import type { DapCreateRequest } from "./generated/DapCreateRequest";
import type { DapEvaluateRequest } from "./generated/DapEvaluateRequest";
import type { DapEvaluateResponse } from "./generated/DapEvaluateResponse";
import type { DapExceptionBreakpointsRequest } from "./generated/DapExceptionBreakpointsRequest";
import type { DapExceptionBreakpointsResponse } from "./generated/DapExceptionBreakpointsResponse";
import type { DapFunctionBreakpointsRequest } from "./generated/DapFunctionBreakpointsRequest";
import type { DapFunctionBreakpointsResponse } from "./generated/DapFunctionBreakpointsResponse";
import type { DapInlineValuesRequest } from "./generated/DapInlineValuesRequest";
import type { DapInlineValuesResponse } from "./generated/DapInlineValuesResponse";
import type { DapRunToCursorRequest } from "./generated/DapRunToCursorRequest";
import type { DapRunToCursorResponse } from "./generated/DapRunToCursorResponse";
import type { DapProcessesQuery } from "./generated/DapProcessesQuery";
import type { DapProcessesResponse } from "./generated/DapProcessesResponse";
import type { DapRestartResponse } from "./generated/DapRestartResponse";
import type { DapScopesQuery } from "./generated/DapScopesQuery";
import type { DapScopesResponse } from "./generated/DapScopesResponse";
import type { DapSessionView } from "./generated/DapSessionView";
import type { DapSessionsQuery } from "./generated/DapSessionsQuery";
import type { DapSessionsResponse } from "./generated/DapSessionsResponse";
import type { DapSetVariableRequest } from "./generated/DapSetVariableRequest";
import type { DapSetVariableResponse } from "./generated/DapSetVariableResponse";
import type { DapSourceRequest } from "./generated/DapSourceRequest";
import type { DapSourceResponse } from "./generated/DapSourceResponse";
import type { DapStackQuery } from "./generated/DapStackQuery";
import type { DapStackResponse } from "./generated/DapStackResponse";
import type { DapStepRequest } from "./generated/DapStepRequest";
import type { DapStepResponse } from "./generated/DapStepResponse";
import type { DapThreadsResponse } from "./generated/DapThreadsResponse";
import type { DapVariablesQuery } from "./generated/DapVariablesQuery";
import type { DapVariablesResponse } from "./generated/DapVariablesResponse";
// ── phase B5: tasks, tools, convert, the security scan and recipes ─────────────────────────
import type { ConvertCapabilitiesResponse } from "./generated/ConvertCapabilitiesResponse";
import type { ConvertRequest } from "./generated/ConvertRequest";
import type { ConvertResponse } from "./generated/ConvertResponse";
import type { RecipeDetailResponse } from "./generated/RecipeDetailResponse";
import type { RecipeListQuery } from "./generated/RecipeListQuery";
import type { RecipeListResponse } from "./generated/RecipeListResponse";
import type { RecipeRunRequest } from "./generated/RecipeRunRequest";
import type { RecipeRunResponse } from "./generated/RecipeRunResponse";
import type { SecurityScanQuery } from "./generated/SecurityScanQuery";
import type { SecurityScanResponse } from "./generated/SecurityScanResponse";
import type { TaskListQuery } from "./generated/TaskListQuery";
import type { TaskListResponse } from "./generated/TaskListResponse";
import type { TaskRunRequest } from "./generated/TaskRunRequest";
import type { TaskStartResponse } from "./generated/TaskStartResponse";
import type { ToolConsentRequest } from "./generated/ToolConsentRequest";
import type { ToolConsentResponse } from "./generated/ToolConsentResponse";
import type { ToolRunRequest } from "./generated/ToolRunRequest";
import type { ToolRunResponse } from "./generated/ToolRunResponse";
import type { ToolView } from "./generated/ToolView";
import type { ToolsQuery } from "./generated/ToolsQuery";
import type { ToolsResponse } from "./generated/ToolsResponse";
import {
  createDefaultTransport,
  type AttachResponse,
  type FallbackPromotion,
  type FallbackRestore,
  type PaneChannels,
  type TerminalBackend,
  type TerminalFallbackState,
  type TerminalSessionSummary,
  type TerminalTranscript,
  type Transport,
} from "./transport";

/** The command surface. Keys are the Rust command names; values are the JS calls. */
export interface CommandClient {
  /** `engine_status` — the supervisor's state machine + diagnostics facts. */
  engineStatus(): Promise<EngineStatus>;
  /** `engine_health` — a live `GET /v1/health` probe (not the cached snapshot). */
  engineHealth(): Promise<HealthResponse>;
  /** `engine_restart` — restart, subject to the idle gate. */
  engineRestart(): Promise<EngineStatus>;
  /** `engine_info` — a live `GET /v1/engine` probe (build, process, data dir, limits). */
  engineInfo(): Promise<EngineDetailResponse>;
  /** `help_index` — the offline Help catalog, optionally filtered by the engine's query. */
  helpIndex(query?: string): Promise<HelpIndexResponse>;
  /** `help_topic` — one offline Help topic with its Markdown body. */
  helpTopic(id: string): Promise<HelpTopicResponse>;
  /** `workspace_list` */
  workspaceList(): Promise<WorkspaceListResponse>;
  /** `workspace_create` */
  workspaceCreate(request: CreateWorkspaceRequest): Promise<WorkspaceResponse>;
  /** `workspace_open` */
  workspaceOpen(workspace: string): Promise<WorkspaceOpenResponse>;
  /** `workspace_close` */
  workspaceClose(workspace: string): Promise<WorkspaceCloseResponse>;
  /** `workspace_trust` — grant only (the v1 contract has no revoke route). */
  workspaceTrust(workspace: string): Promise<WorkspaceResponse>;
  /** `files_list` */
  filesList(query: FileListQuery): Promise<FileListResponse>;
  /** `files_stat` */
  filesStat(query: FileStatQuery): Promise<FileStatResponse>;
  /** `files_read` */
  filesRead(query: FileReadQuery): Promise<FileReadResponse>;
  /** `files_write` */
  filesWrite(request: FileWriteRequest): Promise<FileWriteResponse>;
  // ── files/explorer (phase B8.3, schema revision 16) ─────────────────────────────────
  /** `files_rename` — rename or move one entry. */
  filesRename(request: FileRenameRequest): Promise<FileRenameResponse>;
  /** `files_mkdir` — create one directory. */
  filesMkdir(request: FileMkdirRequest): Promise<FileMkdirResponse>;
  /** `files_delete` — delete a file, or a directory with `recursive`. */
  filesDelete(request: FileDeleteRequest): Promise<FileDeleteResponse>;
  /** `files_replace` — search/replace, a dry run by default. */
  filesReplace(request: FileReplaceRequest): Promise<FileReplaceResponse>;
  /** `files_rename_batch` — validate/preview/apply a swap-safe batch. */
  filesRenameBatch(request: FileRenameBatchRequest): Promise<FileRenameBatchResponse>;
  /** `files_find` — the bounded path finder. */
  filesFind(query: FileFindQuery): Promise<FileFindResponse>;
  // ── index search + LSP depth (phases B8.4/B8.5) ──────────────────────────────────────
  /** `search_content` — the engine's FTS5 content search. */
  searchContent(request: ContentSearchRequest): Promise<ContentSearchResponse>;
  /** `lsp_servers` — registry status. */
  lspServers(query: LspServersQuery): Promise<LspServersResponse>;
  /** `lsp_request` — one depth verb (`hover`, `completion`, `definition`, …). */
  lspRequest(request: LspRequest): Promise<LspRequestResponse>;
  /** `lsp_did_open` — document sync. */
  lspDidOpen(request: LspDidOpenRequest): Promise<void>;
  /** `lsp_did_change` — document sync (coalesced full text). */
  lspDidChange(request: LspDidChangeRequest): Promise<void>;
  /** `lsp_did_close` — document sync. */
  lspDidClose(request: LspDidCloseRequest): Promise<void>;
  /** `lsp_edit_preview` — a rename/format/code-action plan (nothing written). */
  lspEditPreview(request: LspEditPreviewRequest): Promise<LspEditPlanView>;
  /** `lsp_edit_apply` — apply a previewed plan by id. */
  lspEditApply(request: LspEditApplyRequest): Promise<LspEditApplyResponse>;
  // ── LSP depth follow-up (phase B8.5b): overlays + config ─────────────────────────────
  /** `lsp_workspace_symbols` — `workspace/symbol` results as workspace paths. */
  lspWorkspaceSymbols(request: LspWorkspaceSymbolsRequest): Promise<LspWorkspaceSymbolsResponse>;
  /** `lsp_inlay_hints` — the server's inlay hints (UTF-16 positions). */
  lspInlayHints(request: LspInlayHintsRequest): Promise<LspInlayHintsResponse>;
  /** `lsp_semantic_tokens` — decoded semantic tokens for one document. */
  lspSemanticTokens(request: LspSemanticTokensRequest): Promise<LspSemanticTokensResponse>;
  /** `lsp_config` — the effective per-server configuration. */
  lspConfig(query: LspServersQuery): Promise<LspConfigResponse>;
  /** `lsp_config_set` — apply per-server changes. */
  lspConfigSet(request: LspConfigUpdateRequest): Promise<LspConfigResponse>;
  /** `lsp_config_import` — import an old LSP configuration document. */
  lspConfigImport(request: LspConfigImportRequest): Promise<LspConfigImportResponse>;
  /** `lsp_config_detect` — re-probe the known servers. */
  lspConfigDetect(request: LspConfigDetectRequest): Promise<LspServersResponse>;
  // ── schema revision 23: code lenses, executeCommand, pull diagnostics ───────────────
  /** `lsp_code_lenses` — resolved code lenses; an unresolved/client command is a reason. */
  lspCodeLenses(request: LspCodeLensesRequest): Promise<LspCodeLensesResponse>;
  /** `lsp_execute_command` — run one advertised command; a mutating one needs `confirm:"run"`. */
  lspExecuteCommand(request: LspExecuteCommandRequest): Promise<LspExecuteCommandResponse>;
  // ── schema revision 44: the job-based code-lens Debug flow ──────────────────────────────
  /** `lsp_debug_lens_start` — submit the Debug lens's bounded build as a durable job (202). */
  lspDebugLensStart(request: LspDebugLensStartRequest): Promise<LspDebugLensStartResponse>;
  /** `lsp_debug_lens_status` — the engine's mapping for one started Debug-lens job. */
  lspDebugLensStatus(id: string): Promise<LspDebugLensStatusResponse>;
  /** `lsp_pull_diagnostics` — one pull; `supported:false` means the push stream is the fallback. */
  lspPullDiagnostics(request: LspPullDiagnosticsRequest): Promise<LspPullDiagnosticsResponse>;
  // ── git/SCM (phase B8.1, schema revision 15) ─────────────────────────────────────────
  /** `git_status` — branch, two-sided rows and the stale-guard digests. */
  gitStatus(query: GitStatusQuery): Promise<GitStatusResponse>;
  /** `git_diff` — one file's unified patch on one side. */
  gitDiff(query: GitDiffQuery): Promise<GitDiffResponse>;
  /** `git_compare` — a bounded diff between two revisions. */
  gitCompare(query: GitCommitCompareQuery): Promise<GitCommitCompareResponse>;
  /** `git_hunks` — both sides, hunk-id-keyed, with the labelled heuristic attribution. */
  gitHunks(query: GitHunksQuery): Promise<GitHunksResponse>;
  /** `git_hunk_decision` — stage, unstage or discard exactly one hunk. */
  gitHunkDecision(request: GitHunkDecisionRequest): Promise<GitHunkDecisionResponse>;
  /** `git_stage` */
  gitStage(request: GitStageRequest): Promise<GitStageResponse>;
  /** `git_unstage` */
  gitUnstage(request: GitUnstageRequest): Promise<GitUnstageResponse>;
  /** `git_commit` */
  gitCommit(request: GitCommitRequest): Promise<GitCommitResponse>;
  /** `git_checkout` */
  gitCheckout(request: GitCheckoutRequest): Promise<GitCheckoutResponse>;
  /** `git_log` */
  gitLog(query: GitLogQuery): Promise<GitLogResponse>;
  /** `git_branches` */
  gitBranches(query: GitBranchesQuery): Promise<GitBranchesResponse>;
  // ── SCM inspector + per-line decisions (gap phase, schema revision 27) ─────────────
  // ── history, blame and the remote verbs (gap phase git-history, schema revision 29) ──
  /** `git_blame` — structured blame rows for one file (optionally at a revision). */
  gitBlame(query: GitBlameQuery): Promise<GitBlameResponse>;
  /** `git_history` — a bounded log page with computed graph lanes and parent edges. */
  gitHistory(query: GitHistoryQuery): Promise<GitHistoryResponse>;
  /** `git_commit_detail` — one commit's identity, body and changed files. */
  gitCommitDetail(query: GitCommitQuery): Promise<GitCommitDetailResponse>;
  /** `git_show` — one file's text at one commit (read-only). */
  gitShow(query: GitShowQuery): Promise<GitShowResponse>;
  /** `git_remotes` — the configured remotes and the upstream state. */
  gitRemotes(query: GitRemotesQuery): Promise<GitRemotesResponse>;
  /** `git_fetch` — fetch one remote as a durable job (202 + `JobView`; no credential prompt). */
  gitFetch(request: GitRemoteRequest): Promise<GitRemoteJobResponse>;
  /** `git_pull` — fetch + fast-forward only, as a durable job; divergence is typed. */
  gitPull(request: GitRemoteRequest): Promise<GitRemoteJobResponse>;
  /** `git_push` — push the current branch as a durable job; never forced. */
  gitPush(request: GitRemoteRequest): Promise<GitRemoteJobResponse>;
  /** `git_remote_job` — the durable job's state and, once settled, its typed result. */
  gitRemoteJob(id: string): Promise<GitRemoteJobResultResponse>;
  // ── branch management (gap phase remote jobs & branches, schema revision 31) ─────────
  /** `git_branch_create` — create one local branch without switching to it. */
  gitBranchCreate(request: GitBranchCreateRequest): Promise<GitBranchCreateResponse>;
  /** `git_branch_rename` — rename one local branch. */
  gitBranchRename(request: GitBranchRenameRequest): Promise<GitBranchRenameResponse>;
  /** `git_branch_delete` — delete one local branch or remote-tracking ref (never forced). */
  gitBranchDelete(request: GitBranchDeleteRequest): Promise<GitBranchDeleteResponse>;
  /** `git_branch_upstream` — set or unset one branch's upstream. */
  gitBranchUpstream(request: GitBranchUpstreamRequest): Promise<GitBranchUpstreamResponse>;

  // ── tags, worktrees and submodules (gap phase tags/worktrees/submodules) ─────────────
  /** `git_tags` — the local tags and (when `remote` is given) one remote's published tags. */
  gitTags(query: GitTagsQuery): Promise<GitTagsResponse>;
  /** `git_tag_create` — create a lightweight tag, or an annotated one when a message is given. */
  gitTagCreate(request: GitTagCreateRequest): Promise<GitTagCreateResponse>;
  /** `git_tag_delete` — delete one local tag (never a remote one). */
  gitTagDelete(request: GitTagDeleteRequest): Promise<GitTagDeleteResponse>;
  /** `git_worktrees` — the registered worktrees and the configured root. */
  gitWorktrees(query: GitWorktreesQuery): Promise<GitWorktreesResponse>;
  /** `git_worktree_add` — add one linked worktree under the configured root. */
  gitWorktreeAdd(request: GitWorktreeAddRequest): Promise<GitWorktreeAddResponse>;
  /** `git_worktree_remove` — remove one clean, unlocked, non-current worktree. */
  gitWorktreeRemove(request: GitWorktreeRemoveRequest): Promise<GitWorktreeRemoveResponse>;
  /** `git_worktree_prune` — reap stale administrative records of deleted worktrees. */
  gitWorktreePrune(request: GitWorktreePruneRequest): Promise<GitWorktreePruneResponse>;
  /** `git_submodules` — the declared submodules and their pins. */
  gitSubmodules(query: GitSubmodulesQuery): Promise<GitSubmodulesResponse>;
  /** `git_submodule_init` — register submodule URLs in `.git/config`. */
  gitSubmoduleInit(request: GitSubmoduleActionRequest): Promise<GitSubmoduleJobResponse>;
  /** `git_submodule_update` — safe checkout at the pins (never forced, no remote tip). */
  gitSubmoduleUpdate(request: GitSubmoduleActionRequest): Promise<GitSubmoduleJobResponse>;
  /** `git_submodule_sync` — copy the configured URLs into the submodules. */
  gitSubmoduleSync(request: GitSubmoduleActionRequest): Promise<GitSubmoduleJobResponse>;
  // ── merge-conflict editor (gap phase merge-conflict editor, schema revision 33) ──────────────
  /** `git_conflicts` — the conflicted files and the operation that owns them. */
  gitConflicts(query: GitConflictsQuery): Promise<GitConflictsResponse>;
  /** `git_conflict` — one file's base/ours/theirs blobs, work-tree copy and marker regions. */
  gitConflict(query: GitConflictDataQuery): Promise<GitConflictDataResponse>;
  /** `git_conflict_resolve` — write the resolution (`base_sha256` + `confirm`), then stage it. */
  gitConflictResolve(request: GitConflictResolveRequest): Promise<GitConflictResolveResponse>;
  /** `git_conflict_action` — keep a whole side or delete the path (typed confirmation required). */
  gitConflictAction(request: GitConflictActionRequest): Promise<GitConflictActionResponse>;
  /** `git_conflict_abort` — abort only the operation the request names. */
  gitConflictAbort(request: GitConflictAbortRequest): Promise<GitConflictAbortResponse>;
  /** `git_conflict_continue` — continue the operation with the editor disabled. */
  gitConflictContinue(request: GitConflictContinueRequest): Promise<GitConflictContinueResponse>;
  // ── history operations (schema revision 43): start merge/rebase/cherry-pick and revert ─
  /**
   * `git_operation` — start a merge, rebase or cherry-pick in-app.
   *
   * A conflict is a **typed 200** (`state: "conflicted"` with `in_progress`/`conflicts`), not an
   * error; only a git failure with nothing in progress rejects.
   */
  gitOperation(request: GitOperationRequest): Promise<GitOperationResponse>;
  /**
   * `git_revert` — revert one commit; a revert conflict is the same typed conflicted response,
   * with `in_progress: "revert"` so the merge-conflict editor can continue or abort it.
   */
  gitRevert(request: GitRevertRequest): Promise<GitRevertResponse>;
  /** `git_info` — the inspector's Info tab for one changed file. */
  gitInfo(query: GitInfoQuery): Promise<GitFileInfoResponse>;
  /** `git_outline` — the tree-sitter outline fallback for the inspector's Outline tab. */
  gitOutline(query: GitOutlineQuery): Promise<GitOutlineResponse>;
  /** `git_line_decision` — stage, unstage or discard the selected changed lines. */
  gitLineDecision(request: GitLineDecisionRequest): Promise<GitLineDecisionResponse>;
  /** `document_open` — read + decode + metadata (the editor seam). */
  documentOpen(query: DocumentOpenQuery): Promise<DocumentOpenResponse>;
  /**
   * `document_save` — the save protocol over a **raw IPC body**.
   *
   * The text is passed as UTF-8 bytes (not a JSON string): a 10 MB document as a JSON string costs
   * an order of magnitude more IPC time and memory (step-7 research §3.4), and the webview already
   * holds it as UTF-8. The metadata travels in the `x-codedon-save-meta` header (percent-encoded
   * JSON, because header values are ASCII and paths may be non-ASCII).
   */
  documentSave(meta: DocumentSaveMeta, textBytes: Uint8Array): Promise<DocumentSaveResponse>;
  /** `document_close` — release the engine's per-buffer session. */
  documentClose(request: DocumentCloseRequest): Promise<DocumentCloseResponse>;
  /** `document_merge` — structured three-way merge regions. */
  documentMerge(request: DocumentMergeRequest): Promise<DocumentMergeResponse>;
  /** `document_convert` — the explicit encoding conversion. */
  documentConvert(request: DocumentConvertRequest): Promise<DocumentConvertResponse>;
  /** `document_window` — a bounded viewer window for a T3 file. */
  documentWindow(query: DocumentWindowQuery): Promise<DocumentWindowResponse>;
  /** `app_info` */
  appInfo(): Promise<AppInfo>;
  /** `app_exit` — the guarded quit path (stops the engine, then exits). */
  appExit(): Promise<void>;
  /** `attention_list` — the engine-owned durable attention rows. */
  attentionList(): Promise<AttentionResponseWire>;
  /** `attention_dismiss` — persist a job/check dismissal; agent approvals are refused. */
  attentionDismiss(id: string): Promise<AttentionDismissResponseWire>;
  /** `app_ready` — the webview mounted (shows the window, records the smoke proof). */
  appReady(report: ReadyReport): Promise<void>;
  /** `dialog_pick_folder` — the native folder chooser. */
  dialogPickFolder(): Promise<string | null>;
  /** `clipboard_write_text` */
  clipboardWriteText(text: string): Promise<void>;
  /** `notification_show` — `false` means the OS refused (a state, not an error). */
  notificationShow(request: NotificationRequest): Promise<boolean>;
  /** `terminal_backend` — the printed attach/spawn diagnostic (§7.9). */
  terminalBackend(): Promise<TerminalBackend>;
  /** `terminal_start_daemon` — retry the attach-or-spawn probe (the diagnostics' Start button). */
  terminalStartDaemon(): Promise<TerminalBackend>;
  /** `terminal_list` — sessions with the daemon's facts. */
  terminalList(includeExited?: boolean, workspace?: string): Promise<TerminalSessionSummary[]>;
  /** `terminal_attach` — create/attach and start the raw byte + control Channels. */
  terminalAttach(args: {
    sessionId: string;
    cols: number;
    rows: number;
    cwd?: string;
    command?: string;
    workspace?: string;
    channels: PaneChannels;
  }): Promise<AttachResponse>;
  /** `terminal_write` — a typed→PTY write (fire-and-forget). */
  terminalWrite(sessionId: string, data: string): Promise<unknown>;
  /** `terminal_resize` — pane geometry → PTY. */
  terminalResize(sessionId: string, cols: number, rows: number): Promise<unknown>;
  /** `terminal_detach` — drop the shell's attachment, keep the session. */
  terminalDetach(sessionId: string): Promise<unknown>;
  /** `terminal_kill` — end the session (fenced when the incarnation id is known). */
  terminalKill(sessionId: string, expectedIncarnationId?: string): Promise<unknown>;
  /** `terminal_transcript` — the saveable transcript document. */
  terminalTranscript(sessionId: string): Promise<TerminalTranscript>;
  /** `terminal_wait` — exit/idle/attention; a timeout is `satisfied:false`. */
  terminalWait(
    sessionId: string,
    waitFor: "exit" | "idle" | "attention",
    timeoutMs?: number,
    idleMs?: number,
  ): Promise<{
    satisfied: boolean;
    awaiting: string;
    exitCode?: number;
    reason: string;
    outputSequence: number;
  }>;
  /** `terminal_fallback_state` — the in-process fallback's journal/attention facts. */
  terminalFallbackState(): Promise<TerminalFallbackState>;
  /** `terminal_fallback_restore` — one fallback journal as read-only scrollback. */
  terminalFallbackRestore(sessionId: string): Promise<FallbackRestore>;
  /** `terminal_fallback_promote` — relaunch a fallback session in the daemon (a new session). */
  terminalFallbackPromote(sessionId: string): Promise<FallbackPromotion>;
  // ── agent panel (scaffold step 10, schema revision 6) ──────────────────────────────────
  /** `agent_sessions` — every session row (the rail's source of truth). */
  agentSessions(): Promise<AgentSessionsResponse>;
  /** `agent_harnesses` — detected adapters; undetected rows carry their reason. */
  agentHarnesses(): Promise<AgentHarnessesResponse>;
  /** `agent_probe` — the measured sandbox rows and derived tier. */
  agentProbe(): Promise<AgentProbeResponse>;
  /** `agent_tiers` — the tier table (unavailable rows carry `reason`). */
  agentTiers(): Promise<AgentTiersResponse>;
  /** `agent_limits` — the caps the engine enforces. */
  agentLimits(): Promise<AgentLimitsResponse>;
  /** `agent_start` — the engine stages, spawns and handshakes. */
  agentStart(request: AgentStartRequest): Promise<AgentSessionResponse>;
  /** `agent_get` */
  agentGet(session: string): Promise<AgentSessionResponse>;
  /** `agent_close` — pending cards become `cancelled`. */
  agentClose(session: string): Promise<AgentSessionResponse>;
  /** `agent_restart` — refused during a turn. */
  agentRestart(session: string): Promise<AgentSessionResponse>;
  /** `agent_prompt` — send or queue with the same caps as the MCP tools. */
  agentPrompt(session: string, request: AgentPromptRequest): Promise<AgentPromptResponse>;
  /** `agent_plan` — the session's durable plan artifact. */
  agentPlan(session: string): Promise<AgentPlanResponse>;
  /** `agent_plan_write` — create/replace the draft plan with a revision guard. */
  agentPlanWrite(session: string, request: AgentPlanWriteRequest): Promise<AgentPlanResponse>;
  /** `agent_plan_approve` — approve one exact revision. */
  agentPlanApprove(session: string, request: AgentPlanApproveRequest): Promise<AgentPlanResponse>;
  /** `agent_plan_start` — send the approved plan as one prompt. */
  agentPlanStart(session: string, request: AgentPlanStartRequest): Promise<AgentPlanStartResponse>;
  /** `verification_run` — run explicit checks and store a verification object. */
  verificationRun(request: VerificationRequest): Promise<VerificationResponse>;
  /** `verification_list` — newest first, optionally filtered. */
  verificationList(
    workspace?: string,
    receipt?: string,
  ): Promise<VerificationListResponse>;
  /** `verification_get` */
  verificationGet(id: string): Promise<VerificationResponse>;
  /** `verification_attach` — link to a receipt without changing its signed bytes. */
  verificationAttach(
    id: string,
    request: VerificationAttachRequest,
  ): Promise<VerificationResponse>;
  /** `egress_status` — mode, newest decisions and limitations. */
  egressStatus(): Promise<EgressStatusResponse>;
  /** `egress_set_mode` — toggle engine-mediated offline mode. */
  egressSetMode(request: EgressModeRequest): Promise<EgressStatusResponse>;
  /** `egress_ledger` — the append-only decision ledger. */
  egressLedger(limit?: number): Promise<EgressLedgerResponse>;
  /** `agent_cancel` */
  agentCancel(session: string): Promise<AgentCancelResponse>;
  /** `agent_events` — the transcript page from `since`. */
  agentEvents(session: string, since: number): Promise<AgentEventsResponse>;
  /** `agent_turn_evidence` — the engine's T4 draft for the latest settled turn. */
  agentTurnEvidence(session: string): Promise<AgentTurnEvidenceResponse>;
  /** `agent_checkpoint_preview` — bounded pre-turn changed-file preview. */
  agentCheckpointPreview(session: string, turn: string): Promise<AgentCheckpointPreviewResponse>;
  /** `agent_policy_replay` — replay settled actions against a proposed policy (dry run). */
  agentPolicyReplay(session: string, policy: AgentPolicy): Promise<AgentPolicyReplayResponse>;
  /** `agent_checkpoint_undo` — restore the pre-turn files after confirm. */
  agentCheckpointUndo(
    session: string,
    turn: string,
    confirm: boolean,
    removeCreated: string[],
  ): Promise<AgentCheckpointUndoResponse>;
  /** `agent_queue` */
  agentQueue(session: string): Promise<AgentQueueResponse>;
  /** `agent_queue_edit` — the engine rewrites the row; the panel never edits locally. */
  agentQueueEdit(session: string, item: string, text: string): Promise<AgentQueueEditResponse>;
  /** `agent_queue_remove` — the snapshot is the undo token. */
  agentQueueRemove(session: string, item: string): Promise<AgentQueueRemoveResponse>;
  /** `agent_queue_reorder` — exactly the queued set, in the new order. */
  agentQueueReorder(session: string, ids: string[]): Promise<AgentQueueResponse>;
  /** `agent_queue_retry` — backoff is enforced engine-side. */
  agentQueueRetry(session: string, item: string): Promise<AgentQueueRetryResponse>;
  /** `agent_queue_clear` */
  agentQueueClear(session: string): Promise<AgentQueueClearResponse>;
  /** `agent_permissions` — pending cards, arrival order. */
  agentPermissions(session: string): Promise<AgentPermissionsResponse>;
  /** `agent_answer_permission` — the engine picks the adapter's option id by kind. */
  agentAnswerPermission(
    session: string,
    requestId: string,
    decision: AgentPermissionDecision,
  ): Promise<void>;
  /** `agent_diff` — the staged copy's changed paths. */
  agentDiff(session: string): Promise<AgentStageResponse>;
  /** `agent_apply` */
  agentApply(session: string): Promise<AgentStageResponse>;
  /** `agent_discard` */
  agentDiscard(session: string): Promise<void>;
  // ── phase B8.8: the terminal-agent workflow layer ─────────────────────────────────────
  /** `agent_presets` — the eight documented terminal presets with their detection rows. */
  agentPresets(query?: AgentPresetsQuery): Promise<AgentPresetsResponse>;
  /** `agent_mcp_wiring` — the resolved MCP server command and every documented snippet. */
  agentMcpWiring(): Promise<AgentMcpResponse>;
  /** `agent_config_write` — the project-scope MCP writer (merge/backup/refusals engine-side). */
  agentConfigWrite(request: AgentConfigRequest): Promise<AgentConfigResponse>;
  /** `agent_review` — the changed-paths snapshot with the ACP attribution heuristic. */
  agentReview(query: AgentReviewQuery): Promise<AgentReviewResponse>;
  /** `agent_review_hunks` — both sides of every change (one parser with git). */
  agentReviewHunks(query: GitHunksQuery): Promise<GitHunksResponse>;
  /** `agent_review_hunk_decision` — accept (`stage`) or revert (`discard`) one hunk. */
  agentReviewHunkDecision(request: GitHunkDecisionRequest): Promise<GitHunkDecisionResponse>;
  /** `agent_adapters` — the pinned ACP adapters, install dir and npm availability. */
  agentAdapters(query: AgentAdaptersQuery): Promise<AgentAdaptersResponse>;
  /** `agent_adapter_install` — the pinned npm argv, bounded and audited engine-side. */
  agentAdapterInstall(request: AgentInstallRequest): Promise<AgentInstallResponse>;
  /** `agent_history` — the persisted History rail. */
  agentHistory(query: AgentHistoryQuery): Promise<AgentHistoryResponse>;
  /** `agent_session_history` — one persisted session's bounded transcript. */
  agentSessionHistory(session: string): Promise<AgentSessionHistoryResponse>;
  /** `agent_session_resume` — a `session/load`/`session/resume` start. */
  agentSessionResume(
    session: string,
    request: AgentHistoryResumeRequest,
  ): Promise<AgentSessionResponse>;
  /** `agent_receipt_draft` — the receipt-bridge draft over an exited terminal session. */
  agentReceiptDraft(request: AgentReceiptDraftRequest): Promise<AgentReceiptDraftResponse>;
  /** `receipt_list` — summaries with the server's filters and real counts. */
  receiptList(query?: ReceiptListQuery): Promise<ReceiptListResponse>;
  /** `receipt_create` — dispatch: capture the subject and derive a draft. */
  receiptCreate(request: ReceiptCreateRequest): Promise<ReceiptDocumentView>;
  /** `receipt_get` — the document, the view, the derivation and the three facts. */
  receiptGet(receipt: string): Promise<ReceiptDocumentView>;
  /** `receipt_verify` — the seal comparison, optionally with a workspace re-check. */
  receiptVerify(receipt: string, recheck?: boolean): Promise<ReceiptVerifyResponse>;
  /** `receipt_recheck` — the third fact (workspace, suite, commit, signature). */
  receiptRecheck(receipt: string): Promise<ReceiptRecheckResponse>;
  /** `receipt_collect` — run the planned argv checks and validate imported evidence. */
  receiptCollect(receipt: string, request: ReceiptCollectRequest): Promise<ReceiptCollectResponse>;
  /** `receipt_export` — Statement + DSSE + SVR (never a VSA), optionally signed by key id. */
  receiptExport(
    receipt: string,
    options?: { keyId?: string; recheck?: boolean },
  ): Promise<ReceiptExportResponse>;
  /** `receipt_sign` — sign with a key id from the engine's local key store. */
  receiptSign(receipt: string, keyId: string): Promise<ReceiptSignResponse>;
  /** `receipt_attachments` — the JSONL attachment records on the receipt's commit. */
  receiptAttachments(receipt: string): Promise<ReceiptAttachmentsResponse>;
  /** `receipt_attach` — append one JSONL line to `refs/notes/receipts` (never pushes). */
  receiptAttach(receipt: string): Promise<ReceiptAttachResponse>;
  /** `receipt_key_generate` — generate a key (untrusted until the explicit action). */
  receiptKeyGenerate(label?: string): Promise<ReceiptKeyResponse>;
  /** `receipt_keys` — the public keys of the local TOFU store. */
  receiptKeys(): Promise<ReceiptKeysResponse>;
  /** `receipt_key_trust` — trust or stop trusting a public key. */
  receiptKeyTrust(keyId: string, trusted: boolean): Promise<ReceiptKeyResponse>;
  /** `mcp_status` — the mount's counts, digest and deliberate refusals. */
  mcpStatus(): Promise<McpStatusResponse>;
  /** `mcp_verify` — spawns the real stdio server and measures the round trip. */
  mcpVerify(): Promise<McpVerifyResponse>;
  // ── library (phase B1): proxies to `/v1/library/*` ───────────────────────────────────
  /** `jobs_list` — the durable job page, newest first. */
  jobsList(query?: JobListQuery): Promise<JobListResponse>;
  /** `job_get` — one durable job row (redacted argv, log meta, applied limits). */
  jobGet(id: string): Promise<JobView>;
  /** `job_cancel` — request cancellation of a live job. */
  jobCancel(id: string): Promise<JobCancelResponse>;
  /** `job_retry` — submit a new job from the stored argv/cwd. */
  jobRetry(id: string): Promise<JobRetryResponse>;
  /** `job_log_chunk` — a byte-offset log chunk (or a bounded tail with `lines`). */
  jobLog(id: string, query?: JobLogQuery): Promise<JobLogChunk>;
  /** `checks_start` — submit a cargo check (202; a cache hit re-uses the record). */
  checksStart(request: CheckRequest): Promise<CheckStartResponse>;
  /** `checks_list` — finished `check-result/1` records. */
  checksList(query?: CheckListQuery): Promise<CheckListResponse>;
  /** `check_get` — one check record. */
  checkGet(id: string): Promise<CheckResultView>;
  /** `workflows_list` — installed definitions (valid and invalid). */
  workflowsList(): Promise<WorkflowDefinitionsResponse>;
  /** `workflow_run` — start a run from a file definition. */
  workflowRun(id: string, request: WorkflowRunRequest): Promise<WorkflowRunResponse>;
  /** `workflow_runs` — the run page. */
  workflowRuns(query?: WorkflowRunsQuery): Promise<WorkflowRunsResponse>;
  /** `workflow_run_get` — one run with steps and gates. */
  workflowRunGet(id: string): Promise<WorkflowRunView>;
  /** `workflow_run_cancel` — cancel an active run. */
  workflowRunCancel(id: string): Promise<WorkflowRunView>;
  /** `workflow_run_resume` — resume an interrupted run. */
  workflowRunResume(id: string, request: WorkflowResumeRequest): Promise<WorkflowRunResponse>;
  /** `workflow_gate_decide` — approve or deny a durable gate. */
  workflowGateDecide(
    id: string,
    gate: string,
    request: WorkflowGateDecisionRequest,
  ): Promise<WorkflowRunView>;
  /** `stages_list` — the staged-workspace index with the measured tier. */
  stagesList(): Promise<StageListResponse>;
  /** `stage_create` — create a stage for a trusted workspace. */
  stageCreate(request: StageCreateRequest): Promise<StageView>;
  /** `stage_get` — one stage. */
  stageGet(id: string): Promise<StageView>;
  /** `stage_diff` — changed files as the editor's diff shape. */
  stageDiff(id: string, query?: StageDiffQuery): Promise<StageDiffResponse>;
  /** `stage_apply` — all-or-nothing apply of the selected paths. */
  stageApply(id: string, request: StageApplyRequest): Promise<StageApplyResponse>;
  /** `stage_discard` — delete the stage; never the root. */
  stageDiscard(id: string): Promise<StageDiscardResponse>;
  /** `stage_refresh` — pull root edits into a copy stage. */
  stageRefresh(id: string): Promise<StageRefreshResponse>;
  /** `stage_probe` — measure the six probe rows again. */
  stageProbe(id: string): Promise<StageProbeResponse>;
  /** `dap_adapters` — the five detected adapters and the pinned DAP protocol identity. */
  dapAdapters(): Promise<DapAdaptersResponse>;
  /** `dap_processes` — the bounded, read-only attach process browser. */
  dapProcesses(query: DapProcessesQuery): Promise<DapProcessesResponse>;
  /** `dap_config` — the workspace's launch configs, watches, breakpoints and overrides. */
  dapConfig(query: DapConfigQuery): Promise<DapConfigResponse>;
  /** `dap_config_set` — validate and write the whole per-workspace config atomically. */
  dapConfigSet(request: DapConfigSetRequest): Promise<DapConfigResponse>;
  /** `dap_session_create` — trust-gated; spawns no adapter for an untrusted workspace. */
  dapSessionCreate(request: DapCreateRequest): Promise<DapSessionView>;
  /** `dap_sessions` — the live/ended sessions (newest first). */
  dapSessions(query: DapSessionsQuery): Promise<DapSessionsResponse>;
  /** `dap_session` — one session's state/capabilities (the panel's reload truth). */
  dapSession(id: string): Promise<DapSessionView>;
  /** `dap_session_close` — 202 `disconnecting`; the engine tears down in the background. */
  dapSessionClose(id: string): Promise<DapCloseResponse>;
  /** `dap_breakpoints` — the whole set for one source, with adapter verification. */
  dapBreakpoints(id: string, request: DapBreakpointsRequest): Promise<DapBreakpointsResponse>;
  /** `dap_threads` — the adapter's threads after a stop. */
  dapThreads(id: string): Promise<DapThreadsResponse>;
  /** `dap_stack` — a paged stack trace (20 frames by default). */
  dapStack(id: string, query: DapStackQuery): Promise<DapStackResponse>;
  /** `dap_scopes` — the scopes of one frame. */
  dapScopes(id: string, query: DapScopesQuery): Promise<DapScopesResponse>;
  /** `dap_variables` — a paged, generation-fenced variable page. */
  dapVariables(id: string, query: DapVariablesQuery): Promise<DapVariablesResponse>;
  /** `dap_evaluate` — watch/repl/hover evaluation (the adapter's error is a 200 value). */
  dapEvaluate(id: string, request: DapEvaluateRequest): Promise<DapEvaluateResponse>;
  /** `dap_step` — continue/next/step_in/step_out/pause. */
  dapStep(id: string, request: DapStepRequest): Promise<DapStepResponse>;
  /** `dap_restart` — only when the adapter advertises restart. */
  dapRestart(id: string): Promise<DapRestartResponse>;
  /** `dap_source` — a bounded read-only `sourceReference` fetch. */
  dapSource(id: string, request: DapSourceRequest): Promise<DapSourceResponse>;
  /** `dap_variable_set` — the DAP `setVariable` write (the value is an adapter expression). */
  dapVariableSet(id: string, request: DapSetVariableRequest): Promise<DapSetVariableResponse>;
  /** `dap_exception_breakpoints` — enable adapter-advertised exception filters. */
  dapExceptionBreakpoints(
    id: string,
    request: DapExceptionBreakpointsRequest,
  ): Promise<DapExceptionBreakpointsResponse>;
  /** `dap_function_breakpoints` — replace the whole function breakpoint set. */
  dapFunctionBreakpoints(
    id: string,
    request: DapFunctionBreakpointsRequest,
  ): Promise<DapFunctionBreakpointsResponse>;
  /** `dap_config_import` — merge `.vscode/launch.json` and `.codedon/launch.json`. */
  dapConfigImport(request: DapConfigImportRequest): Promise<DapConfigImportResponse>;
  /** `dap_compound_start` — start every member of a stored compound (per-member results). */
  dapCompoundStart(request: DapCompoundStartRequest): Promise<DapCompoundStartResponse>;
  /** `dap_inline_values` — the adapter's inlineValues for one paused frame. */
  dapInlineValues(id: string, request: DapInlineValuesRequest): Promise<DapInlineValuesResponse>;
  /** `dap_run_to_cursor` — a temporary breakpoint + continue (removed at the next stop). */
  dapRunToCursor(id: string, request: DapRunToCursorRequest): Promise<DapRunToCursorResponse>;
  // ── gaps-adapter-install: the digest-pinned adapter installer ──────────────────────
  /** `dap_adapter_list` — the committed manifest's rows with the install state. */
  dapAdapterList(): Promise<DapAdapterListView>;
  /** `dap_adapter_install` — consent-gated; returns the queued job, not the install. */
  dapAdapterInstall(request: DapAdapterInstallRequest): Promise<DapInstallJobView>;
  /** `dap_adapter_job` — one install job's current state (the progress/log poll). */
  dapAdapterJob(id: string): Promise<DapInstallJobView>;
  /** `dap_adapter_cancel` — cancel a job that has not started installing. */
  dapAdapterCancel(id: string): Promise<DapInstallJobView>;
  /** `dap_adapter_remove` — delete every installed version of one adapter. */
  dapAdapterRemove(request: DapAdapterRemoveRequest): Promise<DapAdapterRemoveResponse>;
  // ── phase B5 (schema revision 12): tasks, tools, convert, scan, recipes ────────────────
  /** `tasks_list` — detection for one registered root (30 s cache; `refresh` bypasses it). */
  tasksList(query: TaskListQuery): Promise<TaskListResponse>;
  /** `task_run` — resolve a task id + argument values; the engine re-detects and submits a job. */
  taskRun(request: TaskRunRequest): Promise<TaskStartResponse>;
  /** `tools_list` — the detection cards (30 s cache; `refresh` bypasses it). */
  toolsList(query?: ToolsQuery): Promise<ToolsResponse>;
  /** `tool_get` — one card. */
  toolGet(id: string): Promise<ToolView>;
  /** `tool_run` — one typed action; the answer is always the durable job. */
  toolRun(id: string, request: ToolRunRequest): Promise<ToolRunResponse>;
  /** `tool_consent` — grant or revoke the mutating/network tier. */
  toolConsent(request: ToolConsentRequest): Promise<ToolConsentResponse>;
  /** `convert_capabilities` — the sidecar's own capability document (or its honest absence). */
  convertCapabilities(): Promise<ConvertCapabilitiesResponse>;
  /** `convert` — a format conversion of in-memory bytes. */
  convert(request: ConvertRequest): Promise<ConvertResponse>;
  /** `security_scan` — credential-shaped findings for one root (path/kind/line only). */
  securityScan(query: SecurityScanQuery): Promise<SecurityScanResponse>;
  /** `recipes_list` — the crates under the library root's `recipes/` directory. */
  recipesList(query?: RecipeListQuery): Promise<RecipeListResponse>;
  /** `recipe_get` — one recipe card plus its bounded README. */
  recipeGet(id: string): Promise<RecipeDetailResponse>;
  /** `recipe_run` — a `recipe` job (offline by default). */
  recipeRun(id: string, request: RecipeRunRequest): Promise<RecipeRunResponse>;
  /** `library_status` — configured root, digest, counts, last verify. */
  libraryStatus(): Promise<LibraryStatusResponse>;
  /** `library_search` — the old ranker's page plus facets. */
  librarySearch(query: LibrarySearchQuery): Promise<LibrarySearchResponse>;
  /** `library_record` — one record (Details/Evidence tabs). */
  libraryRecord(id: string): Promise<LibraryRecordResponse>;
  /** `library_file` — one payload text file. */
  libraryFile(id: string, query: { path: string }): Promise<LibraryFileResponse>;
  /** `library_context` — the paste-ready context pack. */
  libraryContext(id: string, query: LibraryContextQuery): Promise<LibraryContextResponse>;
  /** `library_evidence` — the compare tray's batch read. */
  libraryEvidence(query: LibraryEvidenceQuery): Promise<LibraryEvidenceResponse>;
  /** `library_bundles` — the starter bundles. */
  libraryBundles(): Promise<LibraryBundlesResponse>;
  /** `library_formats` — the read/write matrix. */
  libraryFormats(query: LibraryFormatsQuery): Promise<LibraryFormatsResponse>;
  /** `library_claims` — the recorded claims ledger. */
  libraryClaims(): Promise<LibraryClaimsResponse>;
  /** `library_attribution` — repository rows, NOASSERTION notes, licence texts. */
  libraryAttribution(): Promise<LibraryAttributionResponse>;
  /** `library_verify` — the explicit re-hash (never startup). */
  libraryVerify(): Promise<LibraryVerifyResponse>;
  /** `library_copy` — copy one payload into a trusted workspace. */
  libraryCopy(
    id: string,
    request: { workspace: string; path: string },
  ): Promise<LibraryCopyResponse>;
  /** `library_licence_bundle` — write the deterministic licence bundle into a workspace. */
  libraryLicenceBundle(request: LibraryLicenceBundleRequest): Promise<LibraryLicenceBundleResponse>;
  /** `library_extras` — the seven generated extras indexes (unavailable ones included). */
  libraryExtras(): Promise<LibraryExtrasResponse>;
  /** `library_extra` — one extras index, filtered and paged. */
  libraryExtra(id: string, query: LibraryExtraQuery): Promise<LibraryExtraResponse>;
  /** `repo_index_list` — the native repository-scraper catalogues. */
  repoIndexList(): Promise<RepoIndexListResponse>;
  /** `repo_index_create` — bounded scan of an owned clone or a registered directory. */
  repoIndexCreate(request: RepoIndexCreateRequest): Promise<RepoIndexResponse>;
  /** `repo_index_get` — one index plus a filtered catalogue page. */
  repoIndexGet(id: string, query: RepoIndexQuery): Promise<RepoIndexResponse>;
  /** `repo_index_delete` — drop one index (the indexed tree is never written). */
  repoIndexDelete(id: string): Promise<RepoIndexDeleteResponse>;

  // ── gap phase reposcrap: the native add → scan → extract → refresh pipeline ───────────
  /** `reposcrap_list` — every scrapbook, newest first. */
  reposcrapList(): Promise<ReposcrapListResponse>;
  /** `reposcrap_add` — shallow-clone a git URL and start the add job. */
  reposcrapAdd(request: ReposcrapAddRequest): Promise<ReposcrapJobResponse>;
  /** `reposcrap_get` — one scrapbook plus its recorded candidates. */
  reposcrapGet(name: string): Promise<ReposcrapGetResponse>;
  /** `reposcrap_delete` — remove the scrapbook and its clone. */
  reposcrapDelete(name: string): Promise<ReposcrapDeleteResponse>;
  /** `reposcrap_scan` — static detection as a job (writes `scan.json`, copies nothing). */
  reposcrapScan(name: string): Promise<ReposcrapJobResponse>;
  /** `reposcrap_extract` — the licence gate and the scrapbook write, as a job. */
  reposcrapExtract(name: string, request: ReposcrapExtractRequest): Promise<ReposcrapJobResponse>;
  /** `reposcrap_refresh` — a synchronous plan, then the apply job. */
  reposcrapRefresh(
    name: string,
    request: ReposcrapRefreshRequest,
  ): Promise<ReposcrapRefreshResponse>;
  /** `reposcrap_reindex` — rebuild one book's persisted FTS5 index as a job. */
  reposcrapReindex(name: string): Promise<ReposcrapJobResponse>;
  /** `reposcrap_check` — fetch and record whether a refresh would change anything. */
  reposcrapCheck(name: string): Promise<ReposcrapCheckResponse>;
  /** `reposcrap_watch` — persist the clone watcher's auto-refresh preference. */
  reposcrapWatch(name: string, request: ReposcrapWatchRequest): Promise<ReposcrapBookView>;
  /** `reposcrap_search` — code search across scrapbooks. */
  reposcrapSearch(query: ReposcrapSearchQuery): Promise<ReposcrapSearchResponse>;
  /** `reposcrap_context` — one bounded, deterministic context pack. */
  reposcrapContext(
    name: string,
    id: string,
    query: ReposcrapContextQuery,
  ): Promise<ReposcrapContextResponse>;
  /** `reposcrap_report` — the Markdown/PDF report bytes for a Blob download. */
  reposcrapReport(name: string, format: "pdf" | "md"): Promise<ReportArtifact>;

  // ── phase B8.7: projects, clones/scrapbooks and the RecordView scaffold/vend jobs ────
  /** `projects_list` — the project rows, newest first. */
  projectsList(): Promise<ProjectListResponse>;
  /** `project_create` — write the definition and start the scaffold job. */
  projectCreate(request: ProjectCreateRequest): Promise<ProjectBuildResponse>;
  /** `project_rebuild` — re-run the stored definition as a new durable job. */
  projectRebuild(id: string, request: ProjectActionRequest): Promise<ProjectBuildResponse>;
  /** `project_update` — merge spec fields, then rebuild. */
  projectUpdate(id: string, request: ProjectUpdateRequest): Promise<ProjectBuildResponse>;
  /** `project_delete` — remove the row and the built tree. */
  projectDelete(id: string): Promise<ProjectDeleteResponse>;
  /** `project_licence_bundle` — build the attribution bundle and answer its manifest. */
  projectLicenceBundle(
    id: string,
    request: ProjectLicenceBundleRequest,
  ): Promise<ProjectLicenceBundleResponse>;
  /** `clones_list` — the clone rows. */
  clonesList(): Promise<CloneListResponse>;
  /** `clone_create` — record the clone and run `git clone` as a durable job. */
  cloneCreate(request: CloneCreateRequest): Promise<CloneJobResponse>;
  /** `clone_pull` — fetch + fast-forward as a durable job. */
  clonePull(name: string, request: ClonePullRequest): Promise<CloneJobResponse>;
  /** `clone_checkout` — switch the clone to one validated ref. */
  cloneCheckout(name: string, request: CloneCheckoutRequest): Promise<CloneCheckoutResponse>;
  /** `clone_delete` — remove the row and the clone directory. */
  cloneDelete(name: string): Promise<CloneDeleteResponse>;
  /** `scrapbooks_list` — the scrapbook rows. */
  scrapbooksList(): Promise<ScrapbookListResponse>;
  /** `scrapbook_get` — the row plus the first catalogue page. */
  scrapbookGet(id: string): Promise<ScrapbookGetResponse>;
  /** `scrapbook_create` — index one registered workspace directory. */
  scrapbookCreate(request: ScrapbookCreateRequest): Promise<ScrapbookGetResponse>;
  /** `scrapbook_delete` — remove the row and its catalogue directory. */
  scrapbookDelete(id: string): Promise<ScrapbookDeleteResponse>;
  /** `scrapbook_report` — the report bytes imported from the bridge (Markdown or PDF). */
  scrapbookReport(id: string, format: "pdf" | "md"): Promise<ReportArtifact>;
  /** `library_scaffold` — the B5 scaffold job (a new project from library picks). */
  libraryScaffold(request: ScaffoldRequest): Promise<ScaffoldResponse>;
  /** `library_vend` — the B5 vendor job (one record into an existing folder). */
  libraryVend(id: string, request: VendRequest): Promise<VendResponse>;

  // ── phase B6: settings, keymap, diagnostics, quick open ─────────────────────────────
  /** `settings_get` — the resolved snapshot (per-leaf provenance, errors, warnings). */
  settingsGet(workspace?: string, workspaceTrusted?: boolean): Promise<SettingsSnapshot>;
  /** `settings_set` — write one dotted id (user or trusted-workspace scope). */
  settingsSet(request: SettingsSetRequest): Promise<SettingsSnapshot>;
  /** `settings_remove` — remove one override (per-row reset). */
  settingsRemove(request: SettingsRemoveRequest): Promise<SettingsSnapshot>;
  /** `settings_reset` — every setting back to its compiled default. */
  settingsReset(): Promise<SettingsSnapshot>;
  /** `settings_schema` — the JSON Schema, the catalog and the defaults. */
  settingsSchema(): Promise<SettingsSchemaDocument>;
  /** `settings_open_file` — reveal settings.json in the platform editor. */
  settingsOpenFile(workspace?: string): Promise<{ path: string }>;
  /** `settings_import_old` — the one-time old-product import. */
  settingsImportOld(): Promise<{ migration: unknown; settings: SettingsSnapshot }>;
  /** `keymap_get` — the resolved keymap snapshot. */
  keymapGet(): Promise<KeymapSnapshot>;
  /** `keymap_set_binding` — validated, conflict-checked, atomic. */
  keymapSetBinding(request: KeymapSetBindingRequest): Promise<KeymapSnapshot>;
  /** `keymap_remove_binding` — remove every user binding of a command. */
  keymapRemoveBinding(request: KeymapRemoveBindingRequest): Promise<KeymapSnapshot>;
  /** `keymap_reset` — remove every user binding. */
  keymapReset(): Promise<KeymapSnapshot>;
  /** `keymap_inspect` — which command runs for a chord in a context stack. */
  keymapInspect(request: KeymapInspectRequest): Promise<unknown>;
  /** `keymap_open_file` — reveal keymap.json in the platform editor. */
  keymapOpenFile(): Promise<{ path: string }>;
  /** `keymap_import_old` — import the previous codedon keymap. */
  keymapImportOld(): Promise<unknown>;
  /** `update_status` — the current updater state (`unconfigured` when no feed/key is configured). */
  updateStatus(): Promise<UpdateStatus>;
  /** `update_check` — fetch the feed; `manual` bypasses the staged-rollout gate. */
  updateCheck(request: { manual?: boolean }): Promise<UpdateStatus>;
  /** `update_download` — download the offered artifact and run both verification layers. */
  updateDownload(): Promise<UpdateStatus>;
  /** `update_install` — restart into the verified update; refused while busy unless `force`. */
  updateInstall(request: { force?: boolean }): Promise<UpdateStatus>;
  /** `update_cancel` — discard the offered/downloaded artifact. */
  updateCancel(): Promise<UpdateStatus>;
  /** `crash_status` — the local crash monitor state and stored records (nothing is uploaded). */
  crashStatus(): Promise<CrashStatus>;
  /** `crash_acknowledge` — mark a local crash record reviewed. */
  crashAcknowledge(request: CrashAcknowledgeRequest): Promise<CrashRecordView>;
  /** `diagnostics_probe` — write+remove a probe file in the data directory. */
  diagnosticsProbe(): Promise<{ writable: boolean; directory: string; detail: string }>;
  /** `recent_files` — the recency feed. */
  recentFiles(query: RecentFilesQuery): Promise<RecentFilesResponse>;
  /** `search_paths` — path candidates (the UI ranks them). */
  searchPaths(query: PathSearchQuery): Promise<PathSearchResponse>;
  /** `search_symbols` — symbol search. */
  searchSymbols(query: SymbolSearchQuery): Promise<SymbolSearchResponse>;
  /** `computer_status` — the driver capabilities and the safety policy (schema revision 22). */
  computerStatus(): Promise<ComputerStatusResponse>;
  /** `computer_list_apps` — the application inventory. */
  computerListApps(): Promise<ComputerAppsResponse>;
  /** `computer_list_windows` — top-level windows with their safety flags. */
  computerListWindows(): Promise<ComputerWindowsResponse>;
  /** `computer_tree` — a bounded accessibility-tree snapshot. */
  computerTree(query: ComputerTreeQuery): Promise<ComputerTreeResponse>;
  /** `computer_screenshot` — one window screenshot with its digest. */
  computerScreenshot(query: ComputerScreenshotQuery): Promise<ComputerScreenshotResponse>;
  /** `computer_action` — one tier-T1 semantic action. */
  computerAction(request: ComputerActionRequest): Promise<ComputerActionResponse>;
  /** `computer_type` — tier-T2 text input (the engine requires `consent`). */
  computerType(request: ComputerTypeRequest): Promise<ComputerTypeResponse>;
  /** `computer_key` — tier-T2 key input (the engine requires `consent`). */
  computerKey(request: ComputerKeyRequest): Promise<ComputerKeyResponse>;
  /** `computer_wait` — a bounded poll for text/enabled/window-title. */
  computerWait(request: ComputerWaitRequest): Promise<ComputerWaitResponse>;
  /** `computer_audit` — the append-only action log, newest first. */
  computerAudit(query: ComputerAuditQuery): Promise<ComputerAuditResponse>;
}

/** Build a client over any transport (the tests inject a recording fake). */
export function createCommandClient(transport: Transport): CommandClient {
  return {
    engineStatus: () => transport.invoke<EngineStatus>("engine_status"),
    engineHealth: () => transport.invoke<HealthResponse>("engine_health"),
    engineRestart: () => transport.invoke<EngineStatus>("engine_restart"),
    engineInfo: () => transport.invoke<EngineDetailResponse>("engine_info"),
    helpIndex: (query) =>
      transport.invoke<HelpIndexResponse>("help_index", query === undefined ? {} : { query }),
    helpTopic: (id) => transport.invoke<HelpTopicResponse>("help_topic", { id }),
    workspaceList: () => transport.invoke<WorkspaceListResponse>("workspace_list"),
    workspaceCreate: (request) =>
      transport.invoke<WorkspaceResponse>("workspace_create", { request }),
    workspaceOpen: (workspace) =>
      transport.invoke<WorkspaceOpenResponse>("workspace_open", { workspace }),
    workspaceClose: (workspace) =>
      transport.invoke<WorkspaceCloseResponse>("workspace_close", { workspace }),
    workspaceTrust: (workspace) =>
      transport.invoke<WorkspaceResponse>("workspace_trust", { workspace }),
    filesList: (query) => transport.invoke<FileListResponse>("files_list", { query }),
    filesStat: (query) => transport.invoke<FileStatResponse>("files_stat", { query }),
    filesRead: (query) => transport.invoke<FileReadResponse>("files_read", { query }),
    filesWrite: (request) => transport.invoke<FileWriteResponse>("files_write", { request }),
    // ── files/explorer (phase B8.3) ──────────────────────────────────────────────────
    filesRename: (request) => transport.invoke<FileRenameResponse>("files_rename", { request }),
    filesMkdir: (request) => transport.invoke<FileMkdirResponse>("files_mkdir", { request }),
    filesDelete: (request) => transport.invoke<FileDeleteResponse>("files_delete", { request }),
    filesReplace: (request) => transport.invoke<FileReplaceResponse>("files_replace", { request }),
    filesRenameBatch: (request) =>
      transport.invoke<FileRenameBatchResponse>("files_rename_batch", { request }),
    filesFind: (query) => transport.invoke<FileFindResponse>("files_find", { query }),
    // ── index search + LSP depth (phases B8.4/B8.5) ─────────────────────────────────
    searchContent: (request) =>
      transport.invoke<ContentSearchResponse>("search_content", { request }),
    lspServers: (query) => transport.invoke<LspServersResponse>("lsp_servers", { query }),
    lspRequest: (request) => transport.invoke<LspRequestResponse>("lsp_request", { request }),
    lspDidOpen: (request) => transport.invoke<void>("lsp_did_open", { request }),
    lspDidChange: (request) => transport.invoke<void>("lsp_did_change", { request }),
    lspDidClose: (request) => transport.invoke<void>("lsp_did_close", { request }),
    lspEditPreview: (request) => transport.invoke<LspEditPlanView>("lsp_edit_preview", { request }),
    lspEditApply: (request) =>
      transport.invoke<LspEditApplyResponse>("lsp_edit_apply", { request }),
    lspWorkspaceSymbols: (request) =>
      transport.invoke<LspWorkspaceSymbolsResponse>("lsp_workspace_symbols", { request }),
    lspInlayHints: (request) =>
      transport.invoke<LspInlayHintsResponse>("lsp_inlay_hints", { request }),
    lspSemanticTokens: (request) =>
      transport.invoke<LspSemanticTokensResponse>("lsp_semantic_tokens", { request }),
    lspConfig: (query) => transport.invoke<LspConfigResponse>("lsp_config", { query }),
    lspConfigSet: (request) => transport.invoke<LspConfigResponse>("lsp_config_set", { request }),
    lspConfigImport: (request) =>
      transport.invoke<LspConfigImportResponse>("lsp_config_import", { request }),
    lspConfigDetect: (request) =>
      transport.invoke<LspServersResponse>("lsp_config_detect", { request }),
    lspCodeLenses: (request) =>
      transport.invoke<LspCodeLensesResponse>("lsp_code_lenses", { request }),
    lspExecuteCommand: (request) =>
      transport.invoke<LspExecuteCommandResponse>("lsp_execute_command", { request }),
    lspDebugLensStart: (request) =>
      transport.invoke<LspDebugLensStartResponse>("lsp_debug_lens_start", { request }),
    lspDebugLensStatus: (id) =>
      transport.invoke<LspDebugLensStatusResponse>("lsp_debug_lens_status", { id }),
    lspPullDiagnostics: (request) =>
      transport.invoke<LspPullDiagnosticsResponse>("lsp_pull_diagnostics", { request }),
    // ── git/SCM (phase B8.1) ────────────────────────────────────────────────────────────
    gitStatus: (query) => transport.invoke<GitStatusResponse>("git_status", { query }),
    gitDiff: (query) => transport.invoke<GitDiffResponse>("git_diff", { query }),
    gitCompare: (query) => transport.invoke<GitCommitCompareResponse>("git_compare", { query }),
    gitHunks: (query) => transport.invoke<GitHunksResponse>("git_hunks", { query }),
    gitHunkDecision: (request) =>
      transport.invoke<GitHunkDecisionResponse>("git_hunk_decision", { request }),
    gitStage: (request) => transport.invoke<GitStageResponse>("git_stage", { request }),
    gitUnstage: (request) => transport.invoke<GitUnstageResponse>("git_unstage", { request }),
    gitCommit: (request) => transport.invoke<GitCommitResponse>("git_commit", { request }),
    gitCheckout: (request) => transport.invoke<GitCheckoutResponse>("git_checkout", { request }),
    gitLog: (query) => transport.invoke<GitLogResponse>("git_log", { query }),
    gitBranches: (query) => transport.invoke<GitBranchesResponse>("git_branches", { query }),
    gitBlame: (query) => transport.invoke<GitBlameResponse>("git_blame", { query }),
    gitHistory: (query) => transport.invoke<GitHistoryResponse>("git_history", { query }),
    gitCommitDetail: (query) =>
      transport.invoke<GitCommitDetailResponse>("git_commit_detail", { query }),
    gitShow: (query) => transport.invoke<GitShowResponse>("git_show", { query }),
    gitRemotes: (query) => transport.invoke<GitRemotesResponse>("git_remotes", { query }),
    gitFetch: (request) => transport.invoke<GitRemoteJobResponse>("git_fetch", { request }),
    gitPull: (request) => transport.invoke<GitRemoteJobResponse>("git_pull", { request }),
    gitPush: (request) => transport.invoke<GitRemoteJobResponse>("git_push", { request }),
    gitRemoteJob: (id) => transport.invoke<GitRemoteJobResultResponse>("git_remote_job", { id }),
    gitBranchCreate: (request) =>
      transport.invoke<GitBranchCreateResponse>("git_branch_create", { request }),
    gitBranchRename: (request) =>
      transport.invoke<GitBranchRenameResponse>("git_branch_rename", { request }),
    gitBranchDelete: (request) =>
      transport.invoke<GitBranchDeleteResponse>("git_branch_delete", { request }),
    gitBranchUpstream: (request) =>
      transport.invoke<GitBranchUpstreamResponse>("git_branch_upstream", { request }),
    gitTags: (query) => transport.invoke<GitTagsResponse>("git_tags", { query }),
    gitTagCreate: (request) =>
      transport.invoke<GitTagCreateResponse>("git_tag_create", { request }),
    gitTagDelete: (request) =>
      transport.invoke<GitTagDeleteResponse>("git_tag_delete", { request }),
    gitWorktrees: (query) => transport.invoke<GitWorktreesResponse>("git_worktrees", { query }),
    gitWorktreeAdd: (request) =>
      transport.invoke<GitWorktreeAddResponse>("git_worktree_add", { request }),
    gitWorktreeRemove: (request) =>
      transport.invoke<GitWorktreeRemoveResponse>("git_worktree_remove", { request }),
    gitWorktreePrune: (request) =>
      transport.invoke<GitWorktreePruneResponse>("git_worktree_prune", { request }),
    gitSubmodules: (query) => transport.invoke<GitSubmodulesResponse>("git_submodules", { query }),
    gitSubmoduleInit: (request) =>
      transport.invoke<GitSubmoduleJobResponse>("git_submodule_init", { request }),
    gitSubmoduleUpdate: (request) =>
      transport.invoke<GitSubmoduleJobResponse>("git_submodule_update", { request }),
    gitSubmoduleSync: (request) =>
      transport.invoke<GitSubmoduleJobResponse>("git_submodule_sync", { request }),
    gitConflicts: (query) => transport.invoke<GitConflictsResponse>("git_conflicts", { query }),
    gitConflict: (query) => transport.invoke<GitConflictDataResponse>("git_conflict", { query }),
    gitConflictResolve: (request) =>
      transport.invoke<GitConflictResolveResponse>("git_conflict_resolve", { request }),
    gitConflictAction: (request) =>
      transport.invoke<GitConflictActionResponse>("git_conflict_action", { request }),
    gitConflictAbort: (request) =>
      transport.invoke<GitConflictAbortResponse>("git_conflict_abort", { request }),
    gitConflictContinue: (request) =>
      transport.invoke<GitConflictContinueResponse>("git_conflict_continue", { request }),
    gitOperation: (request) => transport.invoke<GitOperationResponse>("git_operation", { request }),
    gitRevert: (request) => transport.invoke<GitRevertResponse>("git_revert", { request }),
    gitInfo: (query) => transport.invoke<GitFileInfoResponse>("git_info", { query }),
    gitOutline: (query) => transport.invoke<GitOutlineResponse>("git_outline", { query }),
    gitLineDecision: (request) =>
      transport.invoke<GitLineDecisionResponse>("git_line_decision", { request }),
    documentOpen: (query) => transport.invoke<DocumentOpenResponse>("document_open", { query }),
    documentSave: (meta, textBytes) =>
      transport.invoke<DocumentSaveResponse>("document_save", textBytes, {
        headers: { "x-codedon-save-meta": encodeURIComponent(JSON.stringify(meta)) },
      }),
    documentClose: (request) =>
      transport.invoke<DocumentCloseResponse>("document_close", { request }),
    documentMerge: (request) =>
      transport.invoke<DocumentMergeResponse>("document_merge", { request }),
    documentConvert: (request) =>
      transport.invoke<DocumentConvertResponse>("document_convert", { request }),
    documentWindow: (query) =>
      transport.invoke<DocumentWindowResponse>("document_window", { query }),
    appInfo: () => transport.invoke<AppInfo>("app_info"),
    appExit: () => transport.invoke<void>("app_exit"),
    attentionList: () => transport.invoke<AttentionResponseWire>("attention_list"),
    attentionDismiss: (id) =>
      transport.invoke<AttentionDismissResponseWire>("attention_dismiss", { id }),
    appReady: (report) => transport.invoke<void>("app_ready", { report }),
    dialogPickFolder: () => transport.invoke<string | null>("dialog_pick_folder"),
    clipboardWriteText: (text) =>
      transport.invoke<void>("clipboard_write_text", { request: { text } }),
    notificationShow: (request) => transport.invoke<boolean>("notification_show", { request }),
    terminalBackend: () => transport.invoke<TerminalBackend>("terminal_backend", {}),
    terminalStartDaemon: () => transport.invoke<TerminalBackend>("terminal_start_daemon", {}),
    terminalList: (includeExited, workspace) =>
      transport.invoke<TerminalSessionSummary[]>("terminal_list", {
        includeExited: includeExited ?? false,
        workspace: workspace ?? null,
      }),
    terminalAttach: (args) =>
      transport.invoke<AttachResponse>("terminal_attach", {
        sessionId: args.sessionId,
        cols: args.cols,
        rows: args.rows,
        cwd: args.cwd ?? null,
        command: args.command ?? null,
        workspace: args.workspace ?? null,
        onOutput: args.channels.output,
        onEvent: args.channels.events,
      }),
    terminalWrite: (sessionId, data) => transport.invoke("terminal_write", { sessionId, data }),
    terminalResize: (sessionId, cols, rows) =>
      transport.invoke("terminal_resize", { sessionId, cols, rows }),
    terminalDetach: (sessionId) => transport.invoke("terminal_detach", { sessionId }),
    terminalKill: (sessionId, expectedIncarnationId) =>
      transport.invoke("terminal_kill", {
        sessionId,
        expectedIncarnationId: expectedIncarnationId ?? null,
      }),
    terminalTranscript: (sessionId) =>
      transport.invoke<TerminalTranscript>("terminal_transcript", { sessionId }),
    terminalWait: (sessionId, waitFor, timeoutMs, idleMs) =>
      transport.invoke("terminal_wait", {
        sessionId,
        waitFor,
        timeoutMs: timeoutMs ?? null,
        idleMs: idleMs ?? null,
      }),
    terminalFallbackState: () =>
      transport.invoke<TerminalFallbackState>("terminal_fallback_state", {}),
    terminalFallbackRestore: (sessionId) =>
      transport.invoke<FallbackRestore>("terminal_fallback_restore", { sessionId }),
    terminalFallbackPromote: (sessionId) =>
      transport.invoke<FallbackPromotion>("terminal_fallback_promote", { sessionId }),
    // ── agent panel (scaffold step 10) ─────────────────────────────────────────────────
    agentSessions: () => transport.invoke<AgentSessionsResponse>("agent_sessions"),
    agentHarnesses: () => transport.invoke<AgentHarnessesResponse>("agent_harnesses"),
    agentProbe: () => transport.invoke<AgentProbeResponse>("agent_probe"),
    agentTiers: () => transport.invoke<AgentTiersResponse>("agent_tiers"),
    agentLimits: () => transport.invoke<AgentLimitsResponse>("agent_limits"),
    agentStart: (request) => transport.invoke<AgentSessionResponse>("agent_start", { request }),
    agentGet: (session) => transport.invoke<AgentSessionResponse>("agent_get", { session }),
    agentClose: (session) => transport.invoke<AgentSessionResponse>("agent_close", { session }),
    agentRestart: (session) => transport.invoke<AgentSessionResponse>("agent_restart", { session }),
    agentPrompt: (session, request) =>
      transport.invoke<AgentPromptResponse>("agent_prompt", { session, request }),
    agentPlan: (session) => transport.invoke<AgentPlanResponse>("agent_plan", { session }),
    agentPlanWrite: (session, request) =>
      transport.invoke<AgentPlanResponse>("agent_plan_write", { session, request }),
    agentPlanApprove: (session, request) =>
      transport.invoke<AgentPlanResponse>("agent_plan_approve", { session, request }),
    agentPlanStart: (session, request) =>
      transport.invoke<AgentPlanStartResponse>("agent_plan_start", { session, request }),
    verificationRun: (request) =>
      transport.invoke<VerificationResponse>("verification_run", { request }),
    verificationList: (workspace, receipt) =>
      transport.invoke<VerificationListResponse>("verification_list", { workspace, receipt }),
    verificationGet: (id) => transport.invoke<VerificationResponse>("verification_get", { id }),
    verificationAttach: (id, request) =>
      transport.invoke<VerificationResponse>("verification_attach", { id, request }),
    egressStatus: () => transport.invoke<EgressStatusResponse>("egress_status"),
    egressSetMode: (request) =>
      transport.invoke<EgressStatusResponse>("egress_set_mode", { request }),
    egressLedger: (limit) => transport.invoke<EgressLedgerResponse>("egress_ledger", { limit }),
    agentCancel: (session) => transport.invoke<AgentCancelResponse>("agent_cancel", { session }),
    agentEvents: (session, since) =>
      transport.invoke<AgentEventsResponse>("agent_events", { session, since }),
    agentTurnEvidence: (session) =>
      transport.invoke<AgentTurnEvidenceResponse>("agent_turn_evidence", { session }),
    agentPolicyReplay: (session, policy) =>
      transport.invoke<AgentPolicyReplayResponse>("agent_policy_replay", { session, policy }),
    agentCheckpointPreview: (session, turn) =>
      transport.invoke<AgentCheckpointPreviewResponse>("agent_checkpoint_preview", {
        session,
        turn,
      }),
    agentCheckpointUndo: (session, turn, confirm, removeCreated) =>
      transport.invoke<AgentCheckpointUndoResponse>("agent_checkpoint_undo", {
        session,
        turn,
        confirm,
        removeCreated,
      }),
    agentQueue: (session) => transport.invoke<AgentQueueResponse>("agent_queue", { session }),
    agentQueueEdit: (session, item, text) =>
      transport.invoke<AgentQueueEditResponse>("agent_queue_edit", { session, item, text }),
    agentQueueRemove: (session, item) =>
      transport.invoke<AgentQueueRemoveResponse>("agent_queue_remove", { session, item }),
    agentQueueReorder: (session, ids) =>
      transport.invoke<AgentQueueResponse>("agent_queue_reorder", { session, ids }),
    agentQueueRetry: (session, item) =>
      transport.invoke<AgentQueueRetryResponse>("agent_queue_retry", { session, item }),
    agentQueueClear: (session) =>
      transport.invoke<AgentQueueClearResponse>("agent_queue_clear", { session }),
    agentPermissions: (session) =>
      transport.invoke<AgentPermissionsResponse>("agent_permissions", { session }),
    agentAnswerPermission: (session, requestId, decision) =>
      transport.invoke<void>("agent_answer_permission", { session, requestId, decision }),
    agentDiff: (session) => transport.invoke<AgentStageResponse>("agent_diff", { session }),
    agentApply: (session) => transport.invoke<AgentStageResponse>("agent_apply", { session }),
    agentDiscard: (session) => transport.invoke<void>("agent_discard", { session }),
    // ── phase B8.8: the terminal-agent workflow layer ───────────────────────────────────
    agentPresets: (query) => transport.invoke<AgentPresetsResponse>("agent_presets", { query }),
    agentMcpWiring: () => transport.invoke<AgentMcpResponse>("agent_mcp_wiring"),
    agentConfigWrite: (request) =>
      transport.invoke<AgentConfigResponse>("agent_config_write", { request }),
    agentReview: (query) => transport.invoke<AgentReviewResponse>("agent_review", { query }),
    agentReviewHunks: (query) =>
      transport.invoke<GitHunksResponse>("agent_review_hunks", { query }),
    agentReviewHunkDecision: (request) =>
      transport.invoke<GitHunkDecisionResponse>("agent_review_hunk_decision", { request }),
    agentAdapters: (query) => transport.invoke<AgentAdaptersResponse>("agent_adapters", { query }),
    agentAdapterInstall: (request) =>
      transport.invoke<AgentInstallResponse>("agent_adapter_install", { request }),
    agentHistory: (query) => transport.invoke<AgentHistoryResponse>("agent_history", { query }),
    agentSessionHistory: (session) =>
      transport.invoke<AgentSessionHistoryResponse>("agent_session_history", { session }),
    agentSessionResume: (session, request) =>
      transport.invoke<AgentSessionResponse>("agent_session_resume", { session, request }),
    agentReceiptDraft: (request) =>
      transport.invoke<AgentReceiptDraftResponse>("agent_receipt_draft", { request }),
    receiptList: (query) =>
      transport.invoke<ReceiptListResponse>("receipt_list", {
        status: query?.status,
        workspace: query?.workspace,
        search: query?.search,
        limit: query?.limit,
      }),
    receiptCreate: (request) =>
      transport.invoke<ReceiptDocumentView>("receipt_create", { request }),
    receiptGet: (receipt) => transport.invoke<ReceiptDocumentView>("receipt_get", { receipt }),
    receiptVerify: (receipt, recheck) =>
      transport.invoke<ReceiptVerifyResponse>("receipt_verify", {
        receipt,
        recheck: recheck ?? false,
      }),
    receiptRecheck: (receipt) =>
      transport.invoke<ReceiptRecheckResponse>("receipt_recheck", { receipt }),
    receiptCollect: (receipt, request) =>
      transport.invoke<ReceiptCollectResponse>("receipt_collect", { receipt, request }),
    receiptExport: (receipt, options) =>
      transport.invoke<ReceiptExportResponse>("receipt_export", {
        receipt,
        keyId: options?.keyId,
        recheck: options?.recheck ?? false,
      }),
    receiptSign: (receipt, keyId) =>
      transport.invoke<ReceiptSignResponse>("receipt_sign", { receipt, keyId }),
    receiptAttachments: (receipt) =>
      transport.invoke<ReceiptAttachmentsResponse>("receipt_attachments", { receipt }),
    receiptAttach: (receipt) =>
      transport.invoke<ReceiptAttachResponse>("receipt_attach", { receipt }),
    receiptKeyGenerate: (label) =>
      transport.invoke<ReceiptKeyResponse>("receipt_key_generate", { label }),
    receiptKeys: () => transport.invoke<ReceiptKeysResponse>("receipt_keys"),
    receiptKeyTrust: (keyId, trusted) =>
      transport.invoke<ReceiptKeyResponse>("receipt_key_trust", {
        keyId,
        trusted,
      }),
    mcpStatus: () => transport.invoke<McpStatusResponse>("mcp_status"),
    mcpVerify: () => transport.invoke<McpVerifyResponse>("mcp_verify"),
    // ── library (phase B1) ─────────────────────────────────────────────────────────────
    jobsList: (query) => transport.invoke<JobListResponse>("jobs_list", { query }),
    jobGet: (id) => transport.invoke<JobView>("job_get", { id }),
    jobCancel: (id) => transport.invoke<JobCancelResponse>("job_cancel", { id }),
    jobRetry: (id) => transport.invoke<JobRetryResponse>("job_retry", { id }),
    jobLog: (id, query) => transport.invoke<JobLogChunk>("job_log_chunk", { id, query }),
    checksStart: (request) => transport.invoke<CheckStartResponse>("checks_start", { request }),
    checksList: (query) => transport.invoke<CheckListResponse>("checks_list", { query }),
    checkGet: (id) => transport.invoke<CheckResultView>("check_get", { id }),
    workflowsList: () => transport.invoke<WorkflowDefinitionsResponse>("workflows_list"),
    workflowRun: (id, request) =>
      transport.invoke<WorkflowRunResponse>("workflow_run", { id, request }),
    workflowRuns: (query) => transport.invoke<WorkflowRunsResponse>("workflow_runs", { query }),
    workflowRunGet: (id) => transport.invoke<WorkflowRunView>("workflow_run_get", { id }),
    workflowRunCancel: (id) => transport.invoke<WorkflowRunView>("workflow_run_cancel", { id }),
    workflowRunResume: (id, request) =>
      transport.invoke<WorkflowRunResponse>("workflow_run_resume", { id, request }),
    workflowGateDecide: (id, gate, request) =>
      transport.invoke<WorkflowRunView>("workflow_gate_decide", { id, gate, request }),
    stagesList: () => transport.invoke<StageListResponse>("stages_list"),
    stageCreate: (request) => transport.invoke<StageView>("stage_create", { request }),
    stageGet: (id) => transport.invoke<StageView>("stage_get", { id }),
    stageDiff: (id, query) => transport.invoke<StageDiffResponse>("stage_diff", { id, query }),
    stageApply: (id, request) =>
      transport.invoke<StageApplyResponse>("stage_apply", { id, request }),
    stageDiscard: (id) => transport.invoke<StageDiscardResponse>("stage_discard", { id }),
    stageRefresh: (id) => transport.invoke<StageRefreshResponse>("stage_refresh", { id }),
    stageProbe: (id) => transport.invoke<StageProbeResponse>("stage_probe", { id }),
    dapAdapters: () => transport.invoke<DapAdaptersResponse>("dap_adapters"),
    dapProcesses: (query) => transport.invoke<DapProcessesResponse>("dap_processes", { query }),
    dapConfig: (query) => transport.invoke<DapConfigResponse>("dap_config", { query }),
    dapConfigSet: (request) => transport.invoke<DapConfigResponse>("dap_config_set", { request }),
    dapSessionCreate: (request) =>
      transport.invoke<DapSessionView>("dap_session_create", { request }),
    dapSessions: (query) => transport.invoke<DapSessionsResponse>("dap_sessions", { query }),
    dapSession: (id) => transport.invoke<DapSessionView>("dap_session", { id }),
    dapSessionClose: (id) => transport.invoke<DapCloseResponse>("dap_session_close", { id }),
    dapBreakpoints: (id, request) =>
      transport.invoke<DapBreakpointsResponse>("dap_breakpoints", { id, request }),
    dapThreads: (id) => transport.invoke<DapThreadsResponse>("dap_threads", { id }),
    dapStack: (id, query) => transport.invoke<DapStackResponse>("dap_stack", { id, query }),
    dapScopes: (id, query) => transport.invoke<DapScopesResponse>("dap_scopes", { id, query }),
    dapVariables: (id, query) =>
      transport.invoke<DapVariablesResponse>("dap_variables", { id, query }),
    dapEvaluate: (id, request) =>
      transport.invoke<DapEvaluateResponse>("dap_evaluate", { id, request }),
    dapStep: (id, request) => transport.invoke<DapStepResponse>("dap_step", { id, request }),
    dapRestart: (id) => transport.invoke<DapRestartResponse>("dap_restart", { id }),
    dapSource: (id, request) => transport.invoke<DapSourceResponse>("dap_source", { id, request }),
    // ── phase B4b: debugger depth ───────────────────────────────────────────────────────
    dapVariableSet: (id, request) =>
      transport.invoke<DapSetVariableResponse>("dap_variable_set", { id, request }),
    dapExceptionBreakpoints: (id, request) =>
      transport.invoke<DapExceptionBreakpointsResponse>("dap_exception_breakpoints", {
        id,
        request,
      }),
    dapFunctionBreakpoints: (id, request) =>
      transport.invoke<DapFunctionBreakpointsResponse>("dap_function_breakpoints", {
        id,
        request,
      }),
    dapConfigImport: (request) =>
      transport.invoke<DapConfigImportResponse>("dap_config_import", { request }),
    dapCompoundStart: (request) =>
      transport.invoke<DapCompoundStartResponse>("dap_compound_start", { request }),
    dapInlineValues: (id, request) =>
      transport.invoke<DapInlineValuesResponse>("dap_inline_values", { id, request }),
    dapRunToCursor: (id, request) =>
      transport.invoke<DapRunToCursorResponse>("dap_run_to_cursor", { id, request }),
    // ── gaps-adapter-install: the shell-side adapter installer ───────────────────────
    dapAdapterList: () => transport.invoke<DapAdapterListView>("dap_adapter_list"),
    dapAdapterInstall: (request) =>
      transport.invoke<DapInstallJobView>("dap_adapter_install", { request }),
    dapAdapterJob: (id) => transport.invoke<DapInstallJobView>("dap_adapter_job", { id }),
    dapAdapterCancel: (id) => transport.invoke<DapInstallJobView>("dap_adapter_cancel", { id }),
    dapAdapterRemove: (request) =>
      transport.invoke<DapAdapterRemoveResponse>("dap_adapter_remove", { request }),
    // ── phase B5: tasks, tools, convert, scan, recipes ─────────────────────────────────
    tasksList: (query) => transport.invoke<TaskListResponse>("tasks_list", { query }),
    taskRun: (request) => transport.invoke<TaskStartResponse>("task_run", { request }),
    toolsList: (query) => transport.invoke<ToolsResponse>("tools_list", { query: query ?? {} }),
    toolGet: (id) => transport.invoke<ToolView>("tool_get", { id }),
    toolRun: (id, request) => transport.invoke<ToolRunResponse>("tool_run", { id, request }),
    toolConsent: (request) => transport.invoke<ToolConsentResponse>("tool_consent", { request }),
    convertCapabilities: () =>
      transport.invoke<ConvertCapabilitiesResponse>("convert_capabilities"),
    convert: (request) => transport.invoke<ConvertResponse>("convert", { request }),
    securityScan: (query) => transport.invoke<SecurityScanResponse>("security_scan", { query }),
    recipesList: (query) =>
      transport.invoke<RecipeListResponse>("recipes_list", { query: query ?? {} }),
    recipeGet: (id) => transport.invoke<RecipeDetailResponse>("recipe_get", { id }),
    recipeRun: (id, request) => transport.invoke<RecipeRunResponse>("recipe_run", { id, request }),
    libraryStatus: () => transport.invoke<LibraryStatusResponse>("library_status"),
    librarySearch: (query) => transport.invoke<LibrarySearchResponse>("library_search", { query }),
    libraryRecord: (id) => transport.invoke<LibraryRecordResponse>("library_record", { id }),
    libraryFile: (id, query) =>
      transport.invoke<LibraryFileResponse>("library_file", { id, query }),
    libraryContext: (id, query) =>
      transport.invoke<LibraryContextResponse>("library_context", { id, query }),
    libraryEvidence: (query) =>
      transport.invoke<LibraryEvidenceResponse>("library_evidence", { query }),
    libraryBundles: () => transport.invoke<LibraryBundlesResponse>("library_bundles"),
    libraryFormats: (query) =>
      transport.invoke<LibraryFormatsResponse>("library_formats", { query }),
    libraryClaims: () => transport.invoke<LibraryClaimsResponse>("library_claims"),
    libraryAttribution: () => transport.invoke<LibraryAttributionResponse>("library_attribution"),
    libraryVerify: () => transport.invoke<LibraryVerifyResponse>("library_verify"),
    libraryCopy: (id, request) =>
      transport.invoke<LibraryCopyResponse>("library_copy", { id, request }),
    libraryLicenceBundle: (request) =>
      transport.invoke<LibraryLicenceBundleResponse>("library_licence_bundle", { request }),
    libraryExtras: () => transport.invoke<LibraryExtrasResponse>("library_extras"),
    libraryExtra: (id, query) =>
      transport.invoke<LibraryExtraResponse>("library_extra", { id, query }),
    repoIndexList: () => transport.invoke<RepoIndexListResponse>("repo_index_list"),
    repoIndexCreate: (request) =>
      transport.invoke<RepoIndexResponse>("repo_index_create", { request }),
    repoIndexGet: (id, query) =>
      transport.invoke<RepoIndexResponse>("repo_index_get", { id, query }),
    repoIndexDelete: (id) => transport.invoke<RepoIndexDeleteResponse>("repo_index_delete", { id }),
    // ── gap phase reposcrap: the native add → scan → extract → refresh pipeline ─────────
    reposcrapList: () => transport.invoke<ReposcrapListResponse>("reposcrap_list"),
    reposcrapAdd: (request) => transport.invoke<ReposcrapJobResponse>("reposcrap_add", { request }),
    reposcrapGet: (name) => transport.invoke<ReposcrapGetResponse>("reposcrap_get", { name }),
    reposcrapDelete: (name) =>
      transport.invoke<ReposcrapDeleteResponse>("reposcrap_delete", { name }),
    reposcrapScan: (name) => transport.invoke<ReposcrapJobResponse>("reposcrap_scan", { name }),
    reposcrapExtract: (name, request) =>
      transport.invoke<ReposcrapJobResponse>("reposcrap_extract", { name, request }),
    reposcrapRefresh: (name, request) =>
      transport.invoke<ReposcrapRefreshResponse>("reposcrap_refresh", { name, request }),
    reposcrapReindex: (name) =>
      transport.invoke<ReposcrapJobResponse>("reposcrap_reindex", { name }),
    reposcrapCheck: (name) => transport.invoke<ReposcrapCheckResponse>("reposcrap_check", { name }),
    reposcrapWatch: (name, request) =>
      transport.invoke<ReposcrapBookView>("reposcrap_watch", { name, request }),
    reposcrapSearch: (query) =>
      transport.invoke<ReposcrapSearchResponse>("reposcrap_search", { query }),
    reposcrapContext: (name, id, query) =>
      transport.invoke<ReposcrapContextResponse>("reposcrap_context", { name, id, query }),
    reposcrapReport: (name, format) =>
      transport.invoke<ReportArtifact>("reposcrap_report", { name, format }),
    // ── phase B8.7: projects, clones/scrapbooks, scaffold/vend ───────────────────────────
    projectsList: () => transport.invoke<ProjectListResponse>("projects_list"),
    projectCreate: (request) =>
      transport.invoke<ProjectBuildResponse>("project_create", { request }),
    projectRebuild: (id, request) =>
      transport.invoke<ProjectBuildResponse>("project_rebuild", { id, request }),
    projectUpdate: (id, request) =>
      transport.invoke<ProjectBuildResponse>("project_update", { id, request }),
    projectDelete: (id) => transport.invoke<ProjectDeleteResponse>("project_delete", { id }),
    projectLicenceBundle: (id, request) =>
      transport.invoke<ProjectLicenceBundleResponse>("project_licence_bundle", { id, request }),
    clonesList: () => transport.invoke<CloneListResponse>("clones_list"),
    cloneCreate: (request) => transport.invoke<CloneJobResponse>("clone_create", { request }),
    clonePull: (name, request) =>
      transport.invoke<CloneJobResponse>("clone_pull", { name, request }),
    cloneCheckout: (name, request) =>
      transport.invoke<CloneCheckoutResponse>("clone_checkout", { name, request }),
    cloneDelete: (name) => transport.invoke<CloneDeleteResponse>("clone_delete", { name }),
    scrapbooksList: () => transport.invoke<ScrapbookListResponse>("scrapbooks_list"),
    scrapbookGet: (id) => transport.invoke<ScrapbookGetResponse>("scrapbook_get", { id }),
    scrapbookCreate: (request) =>
      transport.invoke<ScrapbookGetResponse>("scrapbook_create", { request }),
    scrapbookDelete: (id) => transport.invoke<ScrapbookDeleteResponse>("scrapbook_delete", { id }),
    scrapbookReport: (id, format) =>
      transport.invoke<ReportArtifact>("scrapbook_report", { id, format }),
    libraryScaffold: (request) =>
      transport.invoke<ScaffoldResponse>("library_scaffold", { request }),
    libraryVend: (id, request) => transport.invoke<VendResponse>("library_vend", { id, request }),
    // ── phase B6 ───────────────────────────────────────────────────────────────────────
    settingsGet: (workspace, workspaceTrusted) =>
      transport.invoke<SettingsSnapshot>("settings_get", {
        workspace: workspace ?? null,
        workspaceTrusted: workspaceTrusted ?? false,
      }),
    settingsSet: (request) => transport.invoke<SettingsSnapshot>("settings_set", { request }),
    settingsRemove: (request) => transport.invoke<SettingsSnapshot>("settings_remove", { request }),
    settingsReset: () => transport.invoke<SettingsSnapshot>("settings_reset"),
    settingsSchema: () => transport.invoke<SettingsSchemaDocument>("settings_schema"),
    settingsOpenFile: (workspace) =>
      transport.invoke<{ path: string }>("settings_open_file", { workspace: workspace ?? null }),
    settingsImportOld: () =>
      transport.invoke<{ migration: unknown; settings: SettingsSnapshot }>("settings_import_old"),
    keymapGet: () => transport.invoke<KeymapSnapshot>("keymap_get"),
    keymapSetBinding: (request) =>
      transport.invoke<KeymapSnapshot>("keymap_set_binding", { request }),
    keymapRemoveBinding: (request) =>
      transport.invoke<KeymapSnapshot>("keymap_remove_binding", { request }),
    keymapReset: () => transport.invoke<KeymapSnapshot>("keymap_reset"),
    keymapInspect: (request) => transport.invoke<unknown>("keymap_inspect", { request }),
    keymapOpenFile: () => transport.invoke<{ path: string }>("keymap_open_file"),
    keymapImportOld: () => transport.invoke<unknown>("keymap_import_old"),
    updateStatus: () => transport.invoke<UpdateStatus>("update_status"),
    updateCheck: (request) =>
      transport.invoke<UpdateStatus>("update_check", { manual: request.manual }),
    updateDownload: () => transport.invoke<UpdateStatus>("update_download"),
    updateInstall: (request) =>
      transport.invoke<UpdateStatus>("update_install", { force: request.force }),
    updateCancel: () => transport.invoke<UpdateStatus>("update_cancel"),
    crashStatus: () => transport.invoke<CrashStatus>("crash_status"),
    crashAcknowledge: (request) =>
      transport.invoke<CrashRecordView>("crash_acknowledge", { request }),
    diagnosticsProbe: () =>
      transport.invoke<{ writable: boolean; directory: string; detail: string }>(
        "diagnostics_probe",
      ),
    recentFiles: (query) => transport.invoke<RecentFilesResponse>("recent_files", { query }),
    searchPaths: (query) => transport.invoke<PathSearchResponse>("search_paths", { query }),
    searchSymbols: (query) => transport.invoke<SymbolSearchResponse>("search_symbols", { query }),
    // Schema revision 22: the Inspect activity's ten computer-use proxies.
    computerStatus: () => transport.invoke<ComputerStatusResponse>("computer_status"),
    computerListApps: () => transport.invoke<ComputerAppsResponse>("computer_list_apps"),
    computerListWindows: () => transport.invoke<ComputerWindowsResponse>("computer_list_windows"),
    computerTree: (query) => transport.invoke<ComputerTreeResponse>("computer_tree", { query }),
    computerScreenshot: (query) =>
      transport.invoke<ComputerScreenshotResponse>("computer_screenshot", { query }),
    computerAction: (request) =>
      transport.invoke<ComputerActionResponse>("computer_action", { request }),
    computerType: (request) => transport.invoke<ComputerTypeResponse>("computer_type", { request }),
    computerKey: (request) => transport.invoke<ComputerKeyResponse>("computer_key", { request }),
    computerWait: (request) => transport.invoke<ComputerWaitResponse>("computer_wait", { request }),
    computerAudit: (query) => transport.invoke<ComputerAuditResponse>("computer_audit", { query }),
  };
}

/** The product client (Tauri transport, or the honest unavailable transport in a plain browser). */
export const commandClient: CommandClient = createCommandClient(createDefaultTransport());
