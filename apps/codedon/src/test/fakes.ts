/**
 * Test doubles for the command layer, shared by the Vitest component tests and the Playwright
 * suite's `addInitScript`. The fixtures mirror the contract goldens in `contract/v1/golden/` — they
 * are the wire shapes, not invented data.
 */
import type { CommandClient } from "../lib/api/commands";
import type { EngineStatus } from "../lib/api/generated/EngineStatus";
import type { FileListResponse } from "../lib/api/generated/FileListResponse";
import type { FileReadResponse } from "../lib/api/generated/FileReadResponse";
import type { HealthResponse } from "../lib/api/generated/HealthResponse";
import type { WorkspaceListResponse } from "../lib/api/generated/WorkspaceListResponse";
import type { Transport } from "../lib/api/transport";

export const WORKSPACE_ID = "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6";

export const READY_HEALTH: HealthResponse = {
  ok: true,
  state: "ready",
  contract: { version: "v1", schema_revision: 3 },
  engine: {
    version: "0.1.0",
    pid: 4242,
    started_at: "2026-12-02T11:41:42.123Z",
    uptime_ms: 1500,
  },
  data_dir: "C:/Users/Dev/AppData/Local/codedon",
};

export const READY_STATUS: EngineStatus = {
  state: "ready",
  source: "spawned",
  attempt: 0,
  nextRetryInMs: null,
  lastError: null,
  health: {
    engineVersion: "0.1.0",
    engineState: "ready",
    contractVersion: "v1",
    schemaRevision: 3,
    dbUserVersion: 3,
    pid: 4242,
    startedAt: "2026-12-02T11:41:42.123Z",
    uptimeMs: 1500,
    dataDir: "C:/Users/Dev/AppData/Local/codedon",
    registeredWorkspaces: 1,
    openWorkspaces: 1,
    watcherRoots: 1,
    ringEntries: 4,
  },
  restartDeferredReason: null,
  diagnostics: {
    dataDir: "C:/Users/Dev/AppData/Local/codedon",
    recordPath: "C:/Users/Dev/AppData/Local/codedon/engine.json",
    logPath: "C:/Users/Dev/AppData/Local/codedon/engine.log",
    stderrTail: [],
    engineBinary: "C:/repo/target/debug/codedond.exe",
    failures: 0,
  },
  shellContractVersion: "v1",
  shellVersion: "0.1.0",
};

export const WORKSPACES: WorkspaceListResponse = {
  workspaces: [
    {
      id: WORKSPACE_ID,
      name: "project",
      root: { path: "C:/Users/Dev/project" },
      trusted: true,
      created_at: "2026-12-02T11:41:42.123Z",
      last_opened_at: "2026-12-02T11:41:42.123Z",
    },
  ],
};

export const ROOT_LISTING: FileListResponse = {
  workspace: WORKSPACE_ID,
  path: "",
  entries: [
    {
      path: "src",
      kind: "directory",
      meta: { size: 0 },
    },
    {
      path: "README.md",
      kind: "file",
      meta: { size: 42, modified: "2026-12-02T11:41:42.123Z" },
    },
    {
      path: "target",
      kind: "directory",
      meta: { size: 0 },
      ignored: true,
    },
  ],
  truncated: false,
};

export const SRC_LISTING: FileListResponse = {
  workspace: WORKSPACE_ID,
  path: "src",
  entries: [
    {
      path: "src/main.rs",
      kind: "file",
      meta: {
        size: 1234,
        modified: "2026-12-02T11:41:42.123Z",
        mode: 420,
        digest: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
      },
    },
  ],
  truncated: false,
};

export const MAIN_RS: FileReadResponse = {
  workspace: WORKSPACE_ID,
  entry: {
    path: "src/main.rs",
    kind: "file",
    meta: { size: 1234 },
  },
  content: 'fn main() {\n    println!("hello from the engine");\n}\n',
  truncated: false,
};

/** The client the UI sees, with every command answered from the fixtures above. */
export function createFakeClient(overrides: Partial<CommandClient> = {}): CommandClient {
  const base: CommandClient = {
    engineStatus: async () => READY_STATUS,
    engineHealth: async () => READY_HEALTH,
    engineRestart: async () => READY_STATUS,
    workspaceList: async () => WORKSPACES,
    workspaceCreate: async () => ({ workspace: WORKSPACES.workspaces[0]! }),
    workspaceOpen: async () => ({
      workspace: WORKSPACES.workspaces[0]!,
      opened_at: "2026-12-02T11:41:42.123Z",
    }),
    workspaceClose: async () => ({ id: WORKSPACE_ID, closed_at: "2026-12-02T11:41:42.123Z" }),
    workspaceTrust: async () => ({ workspace: WORKSPACES.workspaces[0]! }),
    filesList: async (query) => (query.path === "" ? ROOT_LISTING : SRC_LISTING),
    filesStat: async (query) => ({ workspace: query.workspace, entry: MAIN_RS.entry }),
    filesRead: async () => MAIN_RS,
    filesWrite: async () => ({ entry: MAIN_RS.entry, created: false, changed: true }),
    appInfo: async () => ({
      version: "0.1.0",
      contractVersion: "v1",
      schemaRevision: 3,
      platform: "windows",
      arch: "x86_64",
      dataDir: "C:/Users/Dev/AppData/Local/codedon",
      recordPath: "C:/Users/Dev/AppData/Local/codedon/engine.json",
      engineBinary: "C:/repo/target/debug/codedond.exe",
      identifier: "dev.codedon.desktop",
    }),
    appReady: async () => undefined,
    dialogPickFolder: async () => null,
    clipboardWriteText: async () => undefined,
    notificationShow: async () => true,
  };
  return { ...base, ...overrides };
}

/** A transport that records calls (the component tests use it to prove the UI invoked a command). */
export function createRecordingTransport(): {
  transport: Transport;
  calls: Array<{ command: string; args?: Record<string, unknown> }>;
  client: CommandClient;
} {
  const calls: Array<{ command: string; args?: Record<string, unknown> }> = [];
  const transport: Transport = {
    kind: "e2e",
    async invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
      calls.push({ command, ...(args === undefined ? {} : { args }) });
      return undefined as T;
    },
    async listen<T>(_event: string, _handler: (payload: T) => void): Promise<() => void> {
      return () => {};
    },
    async startEventStream(_request, _onFrame, onEnd): Promise<() => Promise<void>> {
      onEnd("test");
      return async () => {};
    },
  };
  return { transport, calls, client: createFakeClient() };
}
