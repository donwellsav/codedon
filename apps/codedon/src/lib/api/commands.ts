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
import type {
  LibraryAttributionResponse,
  LibraryBundlesResponse,
  LibraryClaimsResponse,
  LibraryContextQuery,
  LibraryContextResponse,
  LibraryCopyResponse,
  LibraryEvidenceQuery,
  LibraryEvidenceResponse,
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
import type { FileListQuery } from "./generated/FileListQuery";
import type { FileListResponse } from "./generated/FileListResponse";
import type { FileReadQuery } from "./generated/FileReadQuery";
import type { FileReadResponse } from "./generated/FileReadResponse";
import type { FileStatQuery } from "./generated/FileStatQuery";
import type { FileStatResponse } from "./generated/FileStatResponse";
import type { FileWriteRequest } from "./generated/FileWriteRequest";
import type { FileWriteResponse } from "./generated/FileWriteResponse";
import type { HealthResponse } from "./generated/HealthResponse";
import type { NotificationRequest } from "./generated/NotificationRequest";
import type { ReadyReport } from "./generated/ReadyReport";
import type { WorkspaceCloseResponse } from "./generated/WorkspaceCloseResponse";
import type { WorkspaceListResponse } from "./generated/WorkspaceListResponse";
import type { WorkspaceOpenResponse } from "./generated/WorkspaceOpenResponse";
import type { WorkspaceResponse } from "./generated/WorkspaceResponse";

import type {
  AgentCancelResponse,
  AgentEventsResponse,
  AgentHarnessesResponse,
  AgentLimitsResponse,
  AgentPermissionsResponse,
  AgentPermissionDecision,
  AgentProbeResponse,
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
  AgentStartRequest,
  AgentTiersResponse,
  McpStatusResponse,
  McpVerifyResponse,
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

import {
  createDefaultTransport,
  type AttachResponse,
  type PaneChannels,
  type TerminalBackend,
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
  /** `agent_cancel` */
  agentCancel(session: string): Promise<AgentCancelResponse>;
  /** `agent_events` — the transcript page from `since`. */
  agentEvents(session: string, since: number): Promise<AgentEventsResponse>;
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
}

/** Build a client over any transport (the tests inject a recording fake). */
export function createCommandClient(transport: Transport): CommandClient {
  return {
    engineStatus: () => transport.invoke<EngineStatus>("engine_status"),
    engineHealth: () => transport.invoke<HealthResponse>("engine_health"),
    engineRestart: () => transport.invoke<EngineStatus>("engine_restart"),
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
    appReady: (report) => transport.invoke<void>("app_ready", { report }),
    dialogPickFolder: () => transport.invoke<string | null>("dialog_pick_folder"),
    clipboardWriteText: (text) =>
      transport.invoke<void>("clipboard_write_text", { request: { text } }),
    notificationShow: (request) => transport.invoke<boolean>("notification_show", { request }),
    terminalBackend: () => transport.invoke<TerminalBackend>("terminal_backend", {}),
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
    agentCancel: (session) => transport.invoke<AgentCancelResponse>("agent_cancel", { session }),
    agentEvents: (session, since) =>
      transport.invoke<AgentEventsResponse>("agent_events", { session, since }),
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
  };
}

/** The product client (Tauri transport, or the honest unavailable transport in a plain browser). */
export const commandClient: CommandClient = createCommandClient(createDefaultTransport());
