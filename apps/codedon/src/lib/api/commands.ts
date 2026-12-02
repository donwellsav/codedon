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

import { createDefaultTransport, type Transport } from "./transport";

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
    appInfo: () => transport.invoke<AppInfo>("app_info"),
    appReady: (report) => transport.invoke<void>("app_ready", { report }),
    dialogPickFolder: () => transport.invoke<string | null>("dialog_pick_folder"),
    clipboardWriteText: (text) =>
      transport.invoke<void>("clipboard_write_text", { request: { text } }),
    notificationShow: (request) => transport.invoke<boolean>("notification_show", { request }),
  };
}

/** The product client (Tauri transport, or the honest unavailable transport in a plain browser). */
export const commandClient: CommandClient = createCommandClient(createDefaultTransport());
