/**
 * Test doubles for the command layer, shared by the Vitest component tests and the Playwright
 * suite's `addInitScript`. The fixtures mirror the contract goldens in `contract/v1/golden/` — they
 * are the wire shapes, not invented data.
 */
import type { CommandClient } from "../lib/api/commands";
import type { DocumentMeta } from "../lib/api/generated/DocumentMeta";
import type { DocumentMergeResponse } from "../lib/api/generated/DocumentMergeResponse";
import type { DocumentOpenResponse } from "../lib/api/generated/DocumentOpenResponse";
import type { DocumentSaveResponse } from "../lib/api/generated/DocumentSaveResponse";
import type { EngineStatus } from "../lib/api/generated/EngineStatus";
import { ENGINE_DETAIL, HELP_INDEX, HELP_TERMINAL, HELP_TOPICS } from "./apiFamilyFakes";
import type { FileListResponse } from "../lib/api/generated/FileListResponse";
import type { FileReadResponse } from "../lib/api/generated/FileReadResponse";
import type { HealthResponse } from "../lib/api/generated/HealthResponse";
import type { WorkspaceListResponse } from "../lib/api/generated/WorkspaceListResponse";
import type { InvokeOptions, Transport } from "../lib/api/transport";
import {
  KEYMAP_SNAPSHOT,
  PATH_CANDIDATES,
  RECENT_FILES,
  SETTINGS_SCHEMA_DOCUMENT,
  SETTINGS_SNAPSHOT,
  SYMBOL_HITS,
  TOOL_CARDS,
  UPDATE_STATUS,
} from "./b6Fakes";

export const WORKSPACE_ID = "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6";

/** The document metadata fixture: a normal, writable UTF-8 file with LF endings. */
export const DOCUMENT_META: DocumentMeta = {
  encoding: "utf-8",
  eol: "lf",
  lossy: false,
  writable: true,
  tier: "t1",
  tier_reasons: [],
  line_count: 3,
  line_index_ready: true,
};

/** A `document_open` response for the README fixture (the step-7 editor's first sample). */
export const README_DOCUMENT: DocumentOpenResponse = {
  workspace: WORKSPACE_ID,
  path: "README.md",
  document_id: "buf_0192f3c4a5b67c8d9e0fa1b2c3d4e5fb",
  entry: {
    path: "README.md",
    kind: "file",
    meta: {
      size: 42,
      modified: "2026-12-02T11:41:42.123Z",
      digest: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
    },
  },
  meta: DOCUMENT_META,
  content: "hello from the engine\n",
  eol_map: "1:lf",
  line_separator: "\n",
  truncated: false,
  revision: 1,
};

/** The `src/main.rs` entry (the same shape the listing fixture returns). */
const MAIN_RS_ENTRY = {
  path: "src/main.rs",
  kind: "file" as const,
  meta: {
    size: 1234,
    modified: "2026-12-02T11:41:42.123Z",
    mode: 420,
    digest: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
  },
};

/** A `document_open` response for `src/main.rs`. */
export const MAIN_RS_DOCUMENT: DocumentOpenResponse = {
  ...README_DOCUMENT,
  path: "src/main.rs",
  document_id: "buf_0192f3c4a5b67c8d9e0fa1b2c3d4e5fc",
  entry: MAIN_RS_ENTRY,
  content: 'fn main() {\n    println!("hello from the engine");\n}\n',
  eol_map: "3:lf",
  revision: 1,
};

/** A `document_save` response (a normal save: new revision, new digest). */
export const DOCUMENT_SAVED: DocumentSaveResponse = {
  entry: {
    path: "README.md",
    kind: "file",
    meta: {
      size: 43,
      digest: "0b1b2b3b4b5b6b7b8b9b0b1b2b3b4b5b6b7b8b9b0b1b2b3b4b5b6b7b8b9b0b1b",
    },
  },
  meta: DOCUMENT_META,
  eol_map: "1:lf",
  created: false,
  changed: true,
  revision: 2,
};

/** A merge response with one conflict (the conflict-dialog fixture). */
export const DOCUMENT_MERGED: DocumentMergeResponse = {
  conflicted: true,
  conflict_count: 1,
  coarse: false,
  regions: [
    {
      resolution: "conflict",
      base: { start: 0, end: 1 },
      ours: { start: 0, end: 1 },
      theirs: { start: 0, end: 1 },
      ours_text: "mine\n",
      theirs_text: "theirs\n",
      base_text: "base\n",
      coarse: false,
    },
  ],
  base_digest: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
  theirs_digest: "0b1b2b3b4b5b6b7b8b9b0b1b2b3b4b5b6b7b8b9b0b1b2b3b4b5b6b7b8b9b0b1b",
  budget_ms: 150,
  elapsed_ms: 2,
};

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
    // Schema revision 25: the engine detail probe and the offline Help catalog.
    engineInfo: async () => ENGINE_DETAIL,
    helpIndex: async (query) => {
      const terms = (query ?? "").trim().toLowerCase().split(/\s+/).filter(Boolean);
      if (terms.length === 0) {
        return HELP_INDEX;
      }
      const topics = HELP_TOPICS.filter((topic) =>
        terms.every((term) =>
          `${topic.title} ${topic.summary} ${topic.tags.join(" ")}`.toLowerCase().includes(term),
        ),
      );
      return { ok: true, query, count: topics.length, topics };
    },
    helpTopic: async (id) => {
      if (id === "terminal") {
        return HELP_TERMINAL;
      }
      const topic = HELP_TOPICS.find((row) => row.id === id) ?? HELP_TOPICS[0]!;
      return {
        ok: true,
        topic,
        body: `# ${topic.title}\n\n${topic.summary}\n`,
        source: `docs/help/${topic.id}.md`,
      };
    },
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
    documentOpen: async (query) =>
      query.path === "src/main.rs"
        ? { ...MAIN_RS_DOCUMENT, workspace: query.workspace }
        : { ...README_DOCUMENT, workspace: query.workspace, path: query.path },
    documentSave: async () => DOCUMENT_SAVED,
    documentClose: async (request) => ({ document_id: request.document_id, closed: true }),
    documentMerge: async () => DOCUMENT_MERGED,
    documentConvert: async () => ({
      entry: MAIN_RS_ENTRY,
      meta: DOCUMENT_META,
      eol_map: "1:lf",
    }),
    documentWindow: async (query) => ({
      workspace: query.workspace,
      path: query.path,
      start_byte: query.start_byte ?? 0,
      next_byte: (query.start_byte ?? 0) + 10,
      eof: false,
      text: "window\n",
      start_line: 0,
      lines: 1,
      meta: { ...DOCUMENT_META, tier: "t3", writable: false, line_index_ready: false },
      entry: MAIN_RS.entry,
      truncated: true,
    }),
    appInfo: async () => ({
      version: "0.1.0",
      contractVersion: "v1",
      schemaRevision: 13,
      platform: "windows",
      arch: "x86_64",
      dataDir: "C:/Users/Dev/AppData/Local/codedon",
      recordPath: "C:/Users/Dev/AppData/Local/codedon/engine.json",
      engineBinary: "C:/repo/target/debug/codedond.exe",
      identifier: "dev.codedon.desktop",
      commit: "a9ab05f",
    }),
    // Phase B6: settings, keymap, diagnostics and quick open.
    settingsGet: async () => SETTINGS_SNAPSHOT,
    settingsSet: async () => SETTINGS_SNAPSHOT,
    settingsRemove: async () => SETTINGS_SNAPSHOT,
    settingsReset: async () => SETTINGS_SNAPSHOT,
    settingsSchema: async () => SETTINGS_SCHEMA_DOCUMENT,
    settingsOpenFile: async () => ({ path: "C:/Users/Dev/AppData/Local/codedon/settings.json" }),
    settingsImportOld: async () => ({ migration: {}, settings: SETTINGS_SNAPSHOT }),
    keymapGet: async () => KEYMAP_SNAPSHOT,
    keymapSetBinding: async () => KEYMAP_SNAPSHOT,
    keymapRemoveBinding: async () => KEYMAP_SNAPSHOT,
    keymapReset: async () => KEYMAP_SNAPSHOT,
    keymapInspect: async () => ({
      sequence: "Mod+Shift+P",
      matches: [],
      winner: "command.palette",
    }),
    keymapOpenFile: async () => ({ path: "C:/Users/Dev/AppData/Local/codedon/keymap.json" }),
    keymapImportOld: async () => ({ imported: true }),
    updateStatus: async () => UPDATE_STATUS,
    updateCheck: async () => UPDATE_STATUS,
    updateDownload: async () => UPDATE_STATUS,
    updateInstall: async () => UPDATE_STATUS,
    updateCancel: async () => UPDATE_STATUS,
    crashStatus: async () => ({
      monitor: "running",
      crashDir: "C:/Users/Dev/AppData/Local/dev.codedon.desktop/crashes",
      records: [],
      unacknowledged: false,
    }),
    crashAcknowledge: async (request: { id: string }) => ({
      id: request.id,
      capturedAtMs: 0,
      appVersion: "0.1.0",
      pid: 1,
      exceptionCode: 0,
      hasDump: false,
      acknowledged: true,
    }),
    diagnosticsProbe: async () => ({
      writable: true,
      directory: "C:/Users/Dev/AppData/Local/codedon",
      detail: "wrote and removed a probe file",
    }),
    recentFiles: async () => RECENT_FILES,
    searchPaths: async () => PATH_CANDIDATES,
    searchSymbols: async () => SYMBOL_HITS,
    toolsList: async () => ({ tools: TOOL_CARDS }),
    toolConsent: async () => ({ tool: "rea", granted: false }),
    receiptsList: async () => ({ receipts: [] }),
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
  calls: Array<{
    command: string;
    args?: Record<string, unknown> | ArrayBuffer | Uint8Array;
    options?: InvokeOptions;
  }>;
  client: CommandClient;
} {
  const calls: Array<{
    command: string;
    args?: Record<string, unknown> | ArrayBuffer | Uint8Array;
    options?: InvokeOptions;
  }> = [];
  const transport: Transport = {
    kind: "e2e",
    async invoke<T>(
      command: string,
      args?: Record<string, unknown> | ArrayBuffer | Uint8Array,
      options?: InvokeOptions,
    ): Promise<T> {
      calls.push({
        command,
        ...(args === undefined ? {} : { args }),
        ...(options === undefined ? {} : { options }),
      });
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
