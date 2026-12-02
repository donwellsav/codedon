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
  };
}

/** The product client (Tauri transport, or the honest unavailable transport in a plain browser). */
export const commandClient: CommandClient = createCommandClient(createDefaultTransport());
