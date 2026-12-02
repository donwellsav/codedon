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

import {
  LIBRARY_ATTRIBUTION,
  LIBRARY_BUNDLES,
  LIBRARY_CLAIMS,
  LIBRARY_CONTEXT,
  LIBRARY_EVIDENCE,
  LIBRARY_FILE,
  LIBRARY_FORMATS,
  LIBRARY_PAGE,
  LIBRARY_RECORD,
  LIBRARY_STATUS,
  LIBRARY_VERIFY,
} from "./libraryFixtures";
import {
  RECEIPT_ATTACHMENTS,
  RECEIPT_COLLECT,
  RECEIPT_EXPORT,
  RECEIPT_FAIL_DETAIL,
  RECEIPT_KEYS,
  RECEIPT_LIST,
  RECEIPT_PARTIAL_DETAIL,
  RECEIPT_RECHECK,
  RECEIPT_VERIFIED_DETAIL,
  RECEIPT_VERIFY,
} from "./receiptFixtures";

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
  /** Whether the agent panel starts with one pending permission card. */
  agentPermission?: boolean;
  /** Whether the library reports a configured root (the empty state is tested with false). */
  libraryConfigured?: boolean;
  /** Which receipt the detail/verify calls return (the fail capture uses `fail`). */
  receiptsMode?: "list" | "fail";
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
  const agentPermission = options.agentPermission ?? false;
  const libraryConfigured = options.libraryConfigured ?? true;
  const receiptsMode = options.receiptsMode ?? "list";
  const libraryFixtures = {
    status: libraryConfigured
      ? LIBRARY_STATUS
      : {
          configured: false,
          detail:
            "no library root is configured; set CODEDON_LIBRARY_ROOT to a scraplibrary data root",
        },
    page: LIBRARY_PAGE,
    record: LIBRARY_RECORD,
    context: LIBRARY_CONTEXT,
    file: LIBRARY_FILE,
    evidence: LIBRARY_EVIDENCE,
    attribution: LIBRARY_ATTRIBUTION,
    claims: LIBRARY_CLAIMS,
    formats: LIBRARY_FORMATS,
    bundles: LIBRARY_BUNDLES,
    verify: LIBRARY_VERIFY,
  };
  const receiptFixtures = {
    receiptsMode,
    list: RECEIPT_LIST,
    verified: RECEIPT_VERIFIED_DETAIL,
    partial: RECEIPT_PARTIAL_DETAIL,
    fail: RECEIPT_FAIL_DETAIL,
    verify: RECEIPT_VERIFY,
    recheck: RECEIPT_RECHECK,
    export: RECEIPT_EXPORT,
    attachments: RECEIPT_ATTACHMENTS,
    keys: RECEIPT_KEYS,
    collect: RECEIPT_COLLECT,
  };
  const agentSession = {
    id: "sess-0192f3c4a5b67c8d9e0fa1b2c3d4e5f7",
    workspace: workspace.id,
    harness: "claude-code",
    adapter: "claude-code-acp@0.16.2",
    cwd: "C:/work/proj",
    root: "C:/work/proj",
    policy: "workspace-write",
    sandbox: "staged:stage-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
    tier: "t1",
    state: "idle",
    created_at: "2026-12-02T11:41:42.000Z",
    updated_at: "2026-12-02T11:41:42.000Z",
    last_activity: "2026-12-02T11:41:42.000Z",
    queue: {
      items: [
        {
          id: "qt-1",
          text: "run the tests",
          chars: 13,
          position: 0,
          state: "queued",
          attempts: 0,
          retry_after_ms: 0,
          created_at: "2026-12-02T11:41:42.000Z",
          updated_at: "2026-12-02T11:41:42.000Z",
        },
      ],
      count: 1,
      queued: 1,
      failed: 0,
      sent: 0,
      max: 50,
      phase: "idle",
    },
    pending_permissions: [],
    limits: { kill_on_close: false, limitations: ["no OS process limits are applied at t1"] },
  };
  const agentPermissionFixture = {
    request_id: "pm-1",
    category: "write",
    inside_cwd: false,
    tool_title: "Write C:/outside.txt",
    locations: ["C:/outside.txt"],
    options: [
      { option_id: "allow-once", name: "Allow once", kind: "allow_once" },
      { option_id: "allow-always", name: "Always allow", kind: "allow_always" },
      { option_id: "reject-once", name: "Deny", kind: "reject_once" },
    ],
    at: "2026-12-02T11:41:42.000Z",
  };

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
      agentSessionFixture,
      agentPermissionFixture,
      agentPermissionEnabled,
      libraryFixtures,
      receiptFixtures,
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
            // ── scaffold step 10: the agent panel, receipts and the MCP card ─────────────
            case "agent_sessions":
              return { sessions: [agentSessionFixture], limit: 4 };
            case "agent_harnesses":
              return {
                harnesses: [
                  {
                    id: "claude-code",
                    detected: true,
                    adapter_path: "C:/bin/claude-code-acp.exe",
                    cli_version: "0.16.2",
                    version_timeout: false,
                    detail: "detected on PATH",
                    capabilities: {
                      load_session: true,
                      resume: true,
                      mcp_config: true,
                      subagents: true,
                    },
                  },
                ],
              };
            case "agent_probe":
              return {
                rows: [
                  {
                    id: "stage_write",
                    expected: "allow",
                    observed: "allow",
                    pass: true,
                    detail: "the staged tree accepts writes",
                  },
                ],
                tier: "t1",
                backend: "staged",
                capabilities: { fs: true, network_denied: false, process_limits: false },
                limitations: ["no OS process limits are applied at t1"],
                measured_at: "2026-12-02T11:41:42.000Z",
              };
            case "agent_tiers":
              return {
                tiers: [
                  { tier: "t1", name: "staged", available: true },
                  { tier: "t4", name: "kernel jail", available: false, reason: "no sandbox-exec" },
                ],
              };
            case "agent_limits":
              return {
                policies: [],
                sessions_per_workspace: 4,
                turn_clock_s: 1800,
                pending_permission_deadline_s: 600,
                queue_max: 50,
                queued_chars_max: 32000,
                direct_chars_max: 8000,
                stage_max_files: 50000,
                stage_max_bytes: 209715200,
              };
            case "agent_events":
              return {
                events: [
                  {
                    seq: 1,
                    ts: "2026-12-02T11:41:42.000Z",
                    kind: "update",
                    payload: {
                      sessionId: "acp-1",
                      update: {
                        sessionUpdate: "agent_message_chunk",
                        content: { type: "text", text: "fake-adapter turn: no model was called" },
                      },
                    },
                  },
                  {
                    seq: 2,
                    ts: "2026-12-02T11:41:42.000Z",
                    kind: "update",
                    payload: {
                      sessionId: "acp-1",
                      update: {
                        sessionUpdate: "tool_call",
                        toolCallId: "tc-1",
                        title: "Edit src/lib.rs",
                        kind: "edit",
                        status: "pending",
                      },
                    },
                  },
                ],
                meta: {
                  dropped: 0,
                  emitted: 2,
                  first_seq: 1,
                  last_seq: 2,
                  count: 2,
                  gap: false,
                },
              };
            case "agent_queue":
              return { queue: agentSessionFixture.queue };
            case "agent_permissions":
              return {
                permissions: agentPermissionEnabled ? [agentPermissionFixture] : [],
              };
            case "agent_answer_permission":
              return undefined;
            case "receipt_list":
              return receiptFixtures.list;
            case "receipt_get": {
              const id =
                typeof args === "object" && args !== null && !isRaw
                  ? (args as { receipt?: string }).receipt
                  : undefined;
              if (id === receiptFixtures.partial.view.id) {
                return receiptFixtures.partial;
              }
              if (id === receiptFixtures.fail.view.id || receiptFixtures.receiptsMode === "fail") {
                return receiptFixtures.fail;
              }
              return receiptFixtures.verified;
            }
            case "receipt_create":
              return receiptFixtures.verified;
            case "receipt_verify": {
              const id =
                typeof args === "object" && args !== null && !isRaw
                  ? (args as { receipt?: string }).receipt
                  : undefined;
              if (id === receiptFixtures.fail.view.id || receiptFixtures.receiptsMode === "fail") {
                return {
                  ...receiptFixtures.verify,
                  state: "contradicted",
                  acceptance: receiptFixtures.fail.acceptance,
                  reasons: ["negative_evidence"],
                };
              }
              return receiptFixtures.verify;
            }
            case "receipt_recheck":
              return {
                recheck: receiptFixtures.recheck.recheck,
                receipt: receiptFixtures.verified,
              };
            case "receipt_collect":
              return receiptFixtures.collect;
            case "receipt_export":
              return receiptFixtures.export;
            case "receipt_sign":
              return {
                signing: receiptFixtures.verified.signing,
                signature_valid: true,
                key_trusted: true,
                receipt: receiptFixtures.verified,
              };
            case "receipt_attach":
              return {
                attachment: receiptFixtures.attachments.attachments[0],
                state: receiptFixtures.verified.attachments[0],
                confirmed: true,
                pushed: false,
              };
            case "receipt_attachments":
              return receiptFixtures.attachments;
            case "receipt_keys":
              return receiptFixtures.keys;
            case "receipt_key_trust":
              return { key: receiptFixtures.keys.keys[0] };
            case "mcp_status":
              return {
                mounted: true,
                endpoint: "/v1/mcp",
                tool_digest: "fnv1a128:00000000000000000000000000000000",
                tools: 32,
                resources: 7,
                templates: 7,
                refusals: ["git_*: the job runner does not exist"],
              };
            case "mcp_verify":
              return {
                era: "modern",
                protocol_version: "2026-07-28",
                tools: 32,
                tool_digest: "fnv1a128:00000000000000000000000000000000",
                resources: 7,
                templates: 7,
                latency_ms: 42,
                instructions_version: "codedon-mcp/3",
              };
            // ── library (phase B1) ─────────────────────────────────────────────────────
            case "library_status":
              return libraryFixtures.status;
            case "library_search":
              return libraryFixtures.page;
            case "library_record":
              return libraryFixtures.record;
            case "library_file":
              return libraryFixtures.file;
            case "library_context":
              return libraryFixtures.context;
            case "library_evidence":
              return libraryFixtures.evidence;
            case "library_bundles":
              return libraryFixtures.bundles;
            case "library_formats":
              return libraryFixtures.formats;
            case "library_claims":
              return libraryFixtures.claims;
            case "library_attribution":
              return libraryFixtures.attribution;
            case "library_verify":
              return libraryFixtures.verify;
            case "library_copy":
              return {
                id: "craft-aaf",
                target: "C:/work/proj/vendor/craft-aaf",
                files: [],
                file_count: 0,
                bytes: 0,
                licence: {
                  permitted: true,
                  expression: "MIT OR Apache-2.0",
                  permitted_by: ["MIT"],
                },
                notice: "keep attribution with the copy",
              };
            case "library_licence_bundle":
              return {
                target: "C:/work/proj/LICENCES.zip",
                digest: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
                bytes: 4096,
                ids: ["craft-aaf"],
                files: 4,
              };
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
      agentSessionFixture: agentSession,
      agentPermissionFixture,
      agentPermissionEnabled: agentPermission,
      libraryFixtures,
      receiptFixtures,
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
