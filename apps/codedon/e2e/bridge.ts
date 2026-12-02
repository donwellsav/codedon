/**
 * The shared Playwright bridge (`window.__CODEDON_E2E__`) and its fixtures.
 *
 * The bridge is installed with `page.addInitScript` before the app boots, so the real production
 * bundle runs against a typed command layer that answers with contract-shaped fixtures. Nothing
 * fixture-shaped is ever imported by the application bundle.
 *
 * Step 7 adds the `/v1/documents/*` commands; the fixtures let a test choose the document content,
 * the tier and the save behaviour (a conflict is a matter of what the bridge throws).
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";

import type { Page } from "@playwright/test";

const appRoot = join(import.meta.dirname, "..");

export interface BridgeOptions {
  /** The document content `document_open` returns (normalized `\n`). */
  content?: string;
  /** The document's EOL map (default "1:lf"). */
  eolMap?: string;
  /** The dominant separator (`"\n"` default; pass `"\r\n"` for a CRLF document). */
  lineSeparator?: string;
  /** The document tier (`t1` by default; `t3` returns an empty body and windows). */
  tier?: "t1" | "t2" | "t3";
  /** What `document_save` does: a normal save, or a 409 `file_conflict`. */
  saveMode?: "ok" | "conflict";
  /** Whether the initial read may be `truncated` (T3). */
  truncated?: boolean;
}

function goldenWorkspace(): {
  id: string;
  name: string;
  root: { path: string };
  trusted: boolean;
  created_at: string;
  last_opened_at?: string;
} {
  const path = join(appRoot, "..", "..", "contract", "v1", "golden", "Workspace.json");
  return JSON.parse(readFileSync(path, "utf8")) as {
    id: string;
    name: string;
    root: { path: string };
    trusted: boolean;
    created_at: string;
    last_opened_at?: string;
  };
}

/** Install the bridge and return nothing: call before `page.goto`. */
export async function installBridge(page: Page, options: BridgeOptions = {}): Promise<void> {
  const workspace = goldenWorkspace();
  const content = options.content ?? "hello from the engine\n";
  const eolMap = options.eolMap ?? "1:lf";
  const lineSeparator = options.lineSeparator ?? "\n";
  const tier = options.tier ?? "t1";
  const saveMode = options.saveMode ?? "ok";
  const truncated = options.truncated ?? tier === "t3";

  const status = {
    state: "ready",
    source: "spawned",
    attempt: 0,
    nextRetryInMs: null,
    lastError: null,
    health: {
      engineVersion: "0.1.0",
      engineState: "ready",
      contractVersion: "v1",
      schemaRevision: 4,
      dbUserVersion: 4,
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
  const workspaces = {
    workspaces: [
      {
        id: workspace.id,
        name: workspace.name,
        root: workspace.root,
        trusted: workspace.trusted,
        created_at: workspace.created_at,
        ...(workspace.last_opened_at === undefined
          ? {}
          : { last_opened_at: workspace.last_opened_at }),
      },
    ],
  };
  const rootListing = {
    workspace: workspace.id,
    path: "",
    entries: [
      { path: "src", kind: "directory", meta: { size: 0 } },
      { path: "README.md", kind: "file", meta: { size: 42 } },
    ],
    truncated: false,
  };
  const srcListing = {
    workspace: workspace.id,
    path: "src",
    entries: [{ path: "src/main.rs", kind: "file", meta: { size: 12 } }],
    truncated: false,
  };
  const documentMeta = {
    encoding: "utf-8",
    eol: eolMap.includes("crlf") ? "crlf" : "lf",
    lossy: false,
    writable: tier !== "t3",
    tier,
    tier_reasons: tier === "t3" ? ["large_bytes", "read_only_viewer"] : [],
    line_count: content.split("\n").length,
    line_index_ready: tier !== "t3",
  };
  const documentFixture = {
    workspace: workspace.id,
    path: "README.md",
    document_id: "buf_0192f3c4a5b67c8d9e0fa1b2c3d4e5fb",
    entry: {
      path: "README.md",
      kind: "file",
      meta: {
        size: 42,
        digest: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
      },
    },
    meta: documentMeta,
    content: tier === "t3" ? "" : content,
    eol_map: eolMap,
    line_separator: lineSeparator,
    truncated,
    revision: 1,
  };

  await page.addInitScript(
    ({
      statusFixture,
      workspaceFixture,
      rootFixture,
      srcFixture,
      documentFixture,
      saveModeFixture,
      documentMetaFixture,
    }) => {
      const calls: Array<{
        command: string;
        args?: Record<string, unknown> | undefined;
        headers?: Record<string, string> | undefined;
        bodyLength?: number;
        bodyText?: string;
        at: number;
      }> = [];
      (window as unknown as { __CODEDON_E2E_CALLS__: typeof calls }).__CODEDON_E2E_CALLS__ = calls;
      (window as unknown as { __CODEDON_E2E_SAVE_MODE__: string }).__CODEDON_E2E_SAVE_MODE__ =
        saveModeFixture;
      (window as unknown as { __CODEDON_E2E__: unknown }).__CODEDON_E2E__ = {
        async invoke(
          command: string,
          args?: Record<string, unknown> | ArrayBuffer | Uint8Array,
          options?: { headers?: Record<string, string> },
        ) {
          const isRaw = args instanceof Uint8Array || args instanceof ArrayBuffer;
          let bodyText: string | undefined;
          if (isRaw) {
            const bytes = args instanceof Uint8Array ? args : new Uint8Array(args);
            bodyText = new TextDecoder().decode(bytes);
          }
          calls.push({
            command,
            at: performance.now(),
            ...(isRaw
              ? {
                  bodyLength: (args as Uint8Array).length,
                  ...(bodyText === undefined ? {} : { bodyText }),
                }
              : { args: args as Record<string, unknown> | undefined }),
            ...(options?.headers === undefined ? {} : { headers: options.headers }),
          });
          switch (command) {
            case "engine_status":
              return statusFixture;
            case "engine_health":
              return {
                ok: true,
                state: "ready",
                contract: { version: "v1", schemaRevision: 4 },
                engine: {
                  version: "0.1.0",
                  pid: 4242,
                  startedAt: "2026-12-02T11:41:42.123Z",
                  uptimeMs: 1500,
                },
                dataDir: "C:/Users/Dev/AppData/Local/codedon",
              };
            case "workspace_list":
              return workspaceFixture;
            case "workspace_open":
              return {
                workspace: workspaceFixture.workspaces[0],
                opened_at: "2026-12-02T11:41:42.123Z",
              };
            case "files_list": {
              const record =
                typeof args === "object" && args !== null && !isRaw
                  ? (args as { query?: { path?: string } })
                  : {};
              return record.query?.path === "src" ? srcFixture : rootFixture;
            }
            case "document_open":
              return documentFixture;
            case "document_save": {
              const mode = (window as unknown as { __CODEDON_E2E_SAVE_MODE__?: string })
                .__CODEDON_E2E_SAVE_MODE__;
              if (mode === "conflict") {
                throw {
                  ok: false,
                  code: "file_conflict",
                  message: "the file changed on disk",
                  retryable: false,
                  details: {
                    kind: "external",
                    disk_digest: "b".repeat(64),
                    served_digest:
                      "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
                  },
                };
              }
              return {
                entry: {
                  path: "README.md",
                  kind: "file",
                  meta: { size: 43, digest: "c".repeat(64) },
                },
                meta: documentMetaFixture,
                eol_map: "1:lf",
                created: false,
                changed: true,
                revision: 2,
              };
            }
            case "document_close":
              return { document_id: documentFixture.document_id, closed: true };
            case "document_merge":
              return {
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
                theirs_digest: "b".repeat(64),
                budget_ms: 150,
                elapsed_ms: 1,
              };
            case "document_window":
              return {
                workspace: workspaceFixture.workspaces[0]!.id,
                path: "README.md",
                start_byte: 0,
                next_byte: 10,
                eof: false,
                text: "window line\n",
                start_line: 0,
                lines: 1,
                meta: { ...documentMetaFixture, tier: "t3", writable: false },
                entry: { path: "README.md", kind: "file", meta: { size: 1 } },
                truncated: true,
              };
            case "app_info":
              return {
                version: "0.1.0",
                contractVersion: "v1",
                schemaRevision: 4,
                platform: "windows",
                arch: "x86_64",
                dataDir: "C:/Users/Dev/AppData/Local/codedon",
                recordPath: "C:/Users/Dev/AppData/Local/codedon/engine.json",
                engineBinary: "C:/repo/target/debug/codedond.exe",
                identifier: "dev.codedon.desktop",
              };
            case "engine_restart":
              return statusFixture;
            default:
              return undefined;
          }
        },
      };
    },
    {
      statusFixture: status,
      workspaceFixture: workspaces,
      rootFixture: rootListing,
      srcFixture: srcListing,
      documentFixture,
      saveModeFixture: saveMode,
      documentMetaFixture: documentMeta,
    },
  );
}

/** The calls the bridge recorded, typed loosely (tests assert on command names/headers). */
export async function recordedCalls(page: Page): Promise<
  Array<{
    command: string;
    args?: Record<string, unknown>;
    headers?: Record<string, string>;
    bodyLength?: number;
    bodyText?: string;
  }>
> {
  return page.evaluate(
    () =>
      (
        window as unknown as {
          __CODEDON_E2E_CALLS__: Array<{
            command: string;
            args?: Record<string, unknown>;
            headers?: Record<string, string>;
            bodyLength?: number;
            bodyText?: string;
          }>;
        }
      ).__CODEDON_E2E_CALLS__,
  );
}

/** Open the README fixture in the editor and wait for CodeMirror to be visible. */
export async function openReadme(page: Page): Promise<void> {
  await page.getByRole("row", { name: /README\.md/ }).click();
  await page.locator(".cm-content").waitFor({ state: "visible" });
}
