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
  LIBRARY_EXTRA,
  LIBRARY_EXTRAS,
  LIBRARY_FILE,
  LIBRARY_FORMATS,
  LIBRARY_PAGE,
  LIBRARY_RECORD,
  LIBRARY_STATUS,
  LIBRARY_VERIFY,
  REPO_INDEX_DETAIL,
  REPO_INDEX_LIST,
} from "./libraryFixtures";
import {
  REPOSCRAP_BOOK_ADDED,
  REPOSCRAP_BOOK_EXTRACTED,
  REPOSCRAP_CANDIDATES,
  REPOSCRAP_CONTEXT,
  REPOSCRAP_DETAIL,
  REPOSCRAP_LIST,
  REPOSCRAP_REPORT,
  REPOSCRAP_SEARCH,
} from "./reposcrapFixtures";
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
import { B5_FIXTURES } from "./b5Fixtures";
import { computerFixtureFor, type ComputerMode } from "./computerFixtures";
import {
  KEYMAP_SNAPSHOT,
  PATH_CANDIDATES,
  RECENT_FILES,
  SETTINGS_SCHEMA_DOCUMENT,
  SETTINGS_SNAPSHOT,
  SYMBOL_HITS,
  TOOL_CARDS,
  UPDATE_STATUS,
} from "../src/test/b6Fakes";
// Schema revision 25: the engine-detail probe and the offline Help catalog fixtures (the same
// wire shapes the app's component tests use).
import { ENGINE_DETAIL, HELP_TERMINAL, HELP_TOPICS } from "../src/test/apiFamilyFakes";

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
  /** Phase B4: whether the debug adapters are installed (`missing` = the honest empty state). */
  dapMode?: "ready" | "missing";
  /**
   * gaps-dap-source: the adapter's optional debugger depth. `limited` advertises neither log points
   * nor inline values so the dock's typed-unsupported surfaces can be asserted.
   */
  dapDepth?: "full" | "limited";
  /**
   * gaps-adapter-install: the debug-adapter installer fixture. `idle` starts with nothing installed,
   * `installed` starts with CodeLLDB installed, `digest_mismatch` makes the fake download fail its
   * SHA-256 check (the actionable refusal). The job's phases come from `dap_adapter_job`.
   */
  dapInstallMode?: "idle" | "installed" | "digest_mismatch";
  /**
   * Schema revision 45: how `dap_compound_start` answers. `ok` starts every member; `partial`
   * starts the first member and refuses the second with a typed `dap_adapter_not_found`, so the
   * report's per-member refusal path is exercised.
   */
  dapCompoundMode?: "ok" | "partial";
  /** Phase B6: no registered workspaces (the first-run Home/onboarding capture). */
  emptyWorkspaces?: boolean;
  /**
   * Schema revision 22: the Inspect activity's driver. `fake` (default) serves the deterministic
   * fake desktop with live tree changes; `unavailable` serves the typed unsupported state (the
   * macOS/off path the UI must render honestly).
   */
  computer?: { mode?: ComputerMode };
  /**
   * Phase B8.2 follow-up: make the Claude Code preset's project `.mcp.json` wired, so the engine
   * projects the documented `--mcp-config <abs>` injection into the launcher's exact argv.
   */
  agentMcpWired?: boolean;
  /**
   * Gap phase (Projects Test): also serve one finished `kind: "test"` check whose `cwd` is the
   * fixture project's directory, so the project detail shows a real engine status and the Test
   * action's link into Jobs/Problems has a record. Default `false`: the phase-B3 Problems capture
   * pins exactly one check record.
   */
  projectTest?: boolean;
  /** Phase B8.2: the terminal command layer's fixture. */
  terminal?: {
    /** `reattach` seeds the earlier output on the first attach (the restart capture). */
    mode?: "fresh" | "reattach";
    /** A persisted layout JSON seeded into webview storage before the app boots. */
    layout?: string;
    /** Sessions the daemon reports (the restore match and the needs-you inbox read them). */
    sessions?: Array<{
      sessionId: string;
      alive?: boolean;
      exitCode?: number;
      declaredStatus?: string;
      cwd?: string;
      commandLine?: string;
      output?: string;
    }>;
    /** The bytes the first attach streams (the pane's accessible log carries them). */
    output?: string;
    /** The transcript the save command returns (default: a small raw recording). */
    transcript?: string;
    /**
     * `unavailable` makes the first backend probe answer the honest no-daemon status, so the
     * diagnostics' one-click **Start terminal daemon** can be tested; `in-process` answers the real
     * PTY fallback state (the daemon is unavailable but new terminals work, not durably);
     * `terminal_start_daemon` then answers a started daemon (as the shell's retried
     * attach-or-spawn probe would after a real spawn).
     */
    backend?: "daemon" | "in-process" | "unavailable";
    /**
     * The in-process fallback's durable-journal fixture (`terminal_fallback_*`). `sessions` are live
     * fallback PTYs with their heuristic attention facts; `journals` are previous-instance journals
     * offered as read-only scrollback. `promoteFails` makes the relaunch refusal testable.
     */
    fallback?: {
      sessions?: Array<{
        sessionId: string;
        alive?: boolean;
        commandLine: string;
        cwd?: string;
        argv?: string[];
        command?: string;
        env?: Record<string, string>;
        attention?: {
          heuristic: string;
          certainty: "heuristic";
          reason: string;
          pattern: string;
          atMs: number;
        };
      }>;
      journals?: Array<{
        sessionId: string;
        commandLine: string;
        argv?: string[];
        command?: string;
        cwd?: string;
        env?: Record<string, string>;
        startedAtMs?: number;
        endedAtMs?: number;
        exitCode?: number;
        state?: string;
        bytes?: number;
        truncated?: boolean;
        /** The sanitized scrollback the restore command returns. */
        text?: string;
        attention?: {
          heuristic: string;
          certainty: "heuristic";
          reason: string;
          pattern: string;
          atMs: number;
        };
      }>;
      promoteFails?: boolean;
    };
  };
  /** Phase B8.3–B8.6: the Explorer/search/LSP fixtures. */
  b8?: {
    /**
     * LSP diagnostics to publish as a typed `lsp.diagnostics` event frame before the shell's stream
     * ends (the Problems journey). Positions are 0-based UTF-16, like the engine's wire.
     */
    diagnostics?: Array<{
      path: string;
      documentVersion?: number;
      diagnostics: Array<{
        line: number;
        character: number;
        endLine: number;
        endCharacter: number;
        severity?: number;
        source?: string;
        code?: string;
        message: string;
      }>;
    }>;
    /**
     * Schema revision 23: pull diagnostics (`textDocument/diagnostic`) the bridge answers. The
     * default is an empty supported report; pass rows to prove the push/pull merge.
     */
    pullDiagnostics?: Array<{
      line: number;
      character: number;
      endLine: number;
      endCharacter: number;
      severity?: number;
      source?: string;
      code?: string;
      message: string;
    }>;
    /**
     * Schema revision 26: whether the fake server's inlay hint carries `textEdits` (acceptance is
     * possible) or is display-only (the preview route refuses with `inlay_hint_without_edit`).
     */
    inlayHintEdits?: boolean;
  };
}

const B3_JOB_RUNNING = {
  id: "job-0192f3c4a5b67c8d9e0fa1b2c3d4e5f9",
  workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
  kind: "check",
  label: "cargo check (b3-e2e)",
  phase: "running",
  cancel_requested: false,
  argv: ["cargo", "check"],
  argv_redacted: false,
  cwd: "workspace:b3-e2e",
  env_names: ["CARGO_TERM_COLOR"],
  created_at: "2026-12-02T11:41:42.123Z",
  started_at: "2026-12-02T11:41:42.123Z",
  retryable: false,
  retry_refusal: "the job has not settled yet",
  log: {
    path: "C:/data/logs/jobs/job-0192f3c4a5b67c8d9e0fa1b2c3d4e5f9.log",
    bytes: 1024,
    truncated: false,
  },
};

const B3_JOB_FAILED = {
  ...B3_JOB_RUNNING,
  id: "job-0192f3c4a5b67c8d9e0fa1b2c3d4e5fa",
  phase: "failed",
  finished_at: "2026-12-02T11:41:44.123Z",
  duration_ms: 2000,
  exit_code: 101,
  error: "exit code 101",
  result: { exit_code: 101 },
  retryable: true,
};

const B3_CHECK = {
  schema: "check-result/1",
  id: "check-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
  kind: "check",
  status: "fail",
  exit_code: 101,
  duration_ms: 42,
  diagnostics: [
    {
      path: "src/main.rs",
      line: 7,
      column: 9,
      end_line: 7,
      end_column: 14,
      level: "error",
      message: "mismatched types",
      code: "E0308",
    },
    {
      path: "src/main.rs",
      line: 2,
      column: 1,
      level: "warning",
      message: "unused import",
      code: "unused_imports",
    },
  ],
  summary: { errors: 1, warnings: 1, ran: true },
  output_sha256: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
  output_tail: "error[E0308]: mismatched types",
  truncated: false,
  timeout_s: 600,
  cached: false,
  command_args: ["cargo", "check", "--message-format=json"],
  cwd: ".",
  finished_at: "2026-12-02T11:41:42.123Z",
};

const B3_GATE = {
  id: "gate-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
  step: "review",
  status: "pending",
  prompt: "Review the map before planning",
  definition_sha256: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
  inputs_sha256: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
  nonce: "0192f3c4-a5b6-7c8d-9e0f-a1b2c3d4e5f6",
  expires_at: "2026-12-03T11:41:42.123Z",
};

const B3_RUN = {
  id: "run-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
  workflow: "map-and-plan",
  definition_sha256: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
  status: "awaiting_gate",
  inputs: { root: "workspace:b3-e2e" },
  created_at: "2026-12-02T11:41:42.123Z",
  started_at: "2026-12-02T11:41:42.123Z",
  job_id: "job-0192f3c4a5b67c8d9e0fa1b2c3d4e5f7",
  steps: [
    {
      id: "map",
      status: "succeeded",
      started_at: "2026-12-02T11:41:42.123Z",
      finished_at: "2026-12-02T11:41:42.123Z",
      exit_code: 0,
      produces: ["map.json"],
      result: { scan_file: "map.json" },
    },
    { id: "review", status: "awaiting_gate", produces: [] },
  ],
  gates: [B3_GATE],
};

const B3_STAGE = {
  id: "stage-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
  workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
  root: "workspace:b3-e2e",
  kind: "git-worktree",
  status: "ready",
  files: 1204,
  bytes: 8388608,
  changed: 1,
  copy_mode: "worktree",
  label: "review",
  created_at: "2026-12-02T11:41:42.123Z",
  tier: "t2",
  backend: "staged+job",
  limitations: ["root untouched until Apply", "network access is OPEN at this tier"],
};

const B3_DIFF = {
  old_path: "src/lib.rs",
  new_path: "src/lib.rs",
  old_digest: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
  hunks: [
    {
      old_start: 10,
      old_lines: 3,
      new_start: 10,
      new_lines: 4,
      heading: "fn main()",
      lines: [
        { kind: "context", text: "fn main() {" },
        { kind: "removed", text: "    old();" },
        { kind: "added", text: "    new();" },
      ],
    },
  ],
};

const B3_PROBE = {
  rows: [
    {
      id: "stage_write",
      expected: "allow",
      observed: "allow",
      pass: true,
      detail: "the staged tree accepts a write/read/remove",
    },
    {
      id: "outside_write_engine",
      expected: "deny",
      observed: "deny",
      pass: true,
      detail: "the engine's confinement resolver answers",
    },
    {
      id: "process_limit",
      expected: "record",
      observed: "record",
      pass: true,
      detail: "process-count limits are not exposed; recorded",
    },
  ],
  tier: "t2",
  backend: "staged+job",
  capabilities: { fs: true, network_denied: false, process_limits: true },
  limitations: ["network access is OPEN at this tier"],
  measured_at: "2026-12-02T11:41:42.123Z",
};

/** The phase-B3 fixtures the Jobs/Problems/Workflows/Changes panels read. */
export const B3_FIXTURES = {
  jobs: [B3_JOB_RUNNING, B3_JOB_FAILED],
  check: B3_CHECK,
  definitions: [
    {
      id: "map-and-plan",
      name: "Map and plan",
      description: "two steps and a gate",
      source: "data-dir",
      valid: true,
      errors: [],
      definition_sha256: B3_RUN.definition_sha256,
      inputs: [{ id: "root", type: "root", required: true, choices: [] }],
      steps: [
        {
          id: "map",
          kind: "command",
          label: "Map",
          needs: [],
          optional: false,
          resume: "safe",
          timeout_s: 1800,
        },
        {
          id: "review",
          kind: "gate",
          label: "Review",
          needs: ["map"],
          optional: false,
          resume: "restart",
        },
      ],
      outputs: [{ id: "plan_md", path: "plan.md", label: "Plan" }],
    },
    {
      id: "broken",
      name: "broken",
      source: "data-dir",
      valid: false,
      errors: [{ code: "needs_cycle", step: "summary", message: "needs form a cycle" }],
      inputs: [],
      steps: [],
      outputs: [],
    },
  ],
  run: B3_RUN,
  stage: B3_STAGE,
  diff: B3_DIFF,
  probe: B3_PROBE,
};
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
  const dapMode = options.dapMode ?? "ready";
  const dapDepth = options.dapDepth ?? "full";
  const dapInstallMode = options.dapInstallMode ?? "idle";
  const dapCompoundMode = options.dapCompoundMode ?? "ok";
  const agentMcpWired = options.agentMcpWired ?? false;
  const dapFixtures = {
    depth: dapDepth,
    dapMode,
    compoundMode: dapCompoundMode,
    protocol: {
      spec: "1.71",
      schema_sha256: "ff8ae4c6cfd588a050e9346c35fd104748a27ef4518d1c3268529ca6f8ff5818",
      definitions: 192,
    },
    adapters: [
      {
        id: "python",
        label: "Python (debugpy)",
        languages: ["python"],
        available: dapMode === "ready",
        path: "C:/Python/python.exe",
        version: "1.8.22",
        source: "path",
        install_hint: "pip install debugpy",
        licence: "MIT",
        transport: "stdio",
        ...(dapMode === "ready" ? {} : { reason: "not_installed; searched: <PATH>" }),
      },
      {
        id: "lldb-dap",
        label: "LLDB DAP (LLVM)",
        languages: ["rust"],
        available: false,
        install_hint: "install an LLVM toolchain",
        licence: "Apache-2.0 WITH LLVM-exception",
        transport: "stdio",
        reason: "not_installed; searched: <PATH>",
      },
    ],
    processes: [
      { pid: 4242, name: "python.exe", arch: "x86_64" },
      { pid: 9001, name: "codedon-fake-dap.exe", arch: "x86_64" },
      { pid: 7, name: "System" },
    ],
    sourceContent: `${Array.from({ length: 60 }, (_, index) => `debug source line ${index + 1}`).join("\n")}\n`,
    config: {
      workspace: "",
      launch_configs: [
        {
          name: "Python: main.py",
          adapter: "python",
          request: "launch",
          config: {
            program: "main.py",
            args: [],
            cwd: "${workspaceFolder}",
            console: "internalConsole",
          },
        },
        {
          name: "Python: not installed",
          adapter: "python",
          request: "launch",
          config: { program: "other.py", cwd: "${workspaceFolder}" },
        },
      ],
      compounds: [
        { name: "Full stack", configurations: ["Python: main.py"] },
        {
          name: "Partial stack",
          configurations: ["Python: main.py", "Python: not installed"],
        },
        { name: "Dangling", configurations: ["C++: native"] },
      ],
      last: "Python: main.py",
      watches: ["len(items)"],
      breakpoints: [],
      adapter_overrides: [],
      exception_filters: ["raised"],
      exception_filter_options: [{ filter: "raised", condition: "x > 0" }],
      function_breakpoints: [],
      detected: [
        {
          name: "Python: main.py",
          adapter: "python",
          request: "launch",
          config: { program: "main.py", cwd: "${workspaceFolder}" },
          basis: "a Python entry file was found",
        },
      ],
    },
  };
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
    extras: LIBRARY_EXTRAS,
    extra: LIBRARY_EXTRA,
    repoList: REPO_INDEX_LIST,
    repoDetail: REPO_INDEX_DETAIL,
  };
  const b3Fixtures = B3_FIXTURES;
  // Schema revision 22: the Inspect activity's driver fixture (plain data; the mutable fake
  // desktop and the command behaviour are inside the page init script).
  const computerFixture = computerFixtureFor(options.computer?.mode ?? "fake");
  // Phase B1b: the repository index fixtures travel into the serialized bridge; the inner function
  // keeps its own mutable copy so an add/delete test observes the change.
  const repoIndexFixture = {
    seedRepo: REPO_INDEX_LIST.repos[0],
    primaryId: REPO_INDEX_LIST.repos[0].id,
    repos: [...REPO_INDEX_LIST.repos],
    entries: [...REPO_INDEX_DETAIL.entries],
  };
  // Gap phase reposcrap: the native scraper's fixtures travel into the serialized bridge; the inner
  // function keeps its own mutable book list so add/delete/refresh tests observe the change.
  const reposcrapFixture = {
    // The reference rows travel as data (a module-level import is not visible inside the
    // serialized init script).
    bookExtracted: REPOSCRAP_BOOK_EXTRACTED,
    bookAdded: REPOSCRAP_BOOK_ADDED,
    books: [...REPOSCRAP_LIST.books],
    candidates: [...REPOSCRAP_CANDIDATES],
    docs: [...REPOSCRAP_DETAIL.docs],
    ci: [...REPOSCRAP_DETAIL.ci],
    context: REPOSCRAP_CONTEXT,
    search: REPOSCRAP_SEARCH,
    report: REPOSCRAP_REPORT,
    watcher: REPOSCRAP_LIST.watcher,
  };
  // gaps-adapter-install: the pinned adapter rows the installer list returns. The digests are the
  // committed manifest's Windows-x86_64 pins (the same values the real shell shows); nothing here
  // is read by the application bundle.
  const dapInstallRows = [
    {
      id: "python",
      label: "Python (debugpy)",
      languages: ["python"],
      version: "1.8.22",
      licence: "MIT",
      licenceNote: "debugpy is MIT (Microsoft); pip installs it into the codedon data directory.",
      source: "https://pypi.org/project/debugpy/1.8.22/",
      kind: "pip",
      platform: "windows-x86_64",
      artifact: {
        file: "debugpy-1.8.22-py2.py3-none-any.whl",
        url: "https://files.pythonhosted.org/packages/56/3d/c7dc9f35bc9e22cdb53679f844bee40fd5cff871862f60595869a433400d/debugpy-1.8.22-py2.py3-none-any.whl",
        sha256: "a9e9d3550e15ca479c59333e90845029190531f0cacfedab3b815a57bd913947",
        bytes: 5374857,
        archive: "wheel",
      },
      blockedReason: null,
      manual: "python -m pip install debugpy==1.8.22",
      python: { path: "C:/Python/python.exe", version: "3.12" },
    },
    {
      id: "codelldb",
      label: "CodeLLDB",
      languages: ["rust", "c", "cpp"],
      version: "1.12.3",
      licence: "MIT (bundled LLDB: Apache-2.0 WITH LLVM-exception)",
      licenceNote:
        "The CodeLLDB adapter is MIT; its bundled LLDB is Apache-2.0 WITH LLVM-exception.",
      source: "https://github.com/vadimcn/codelldb/releases/tag/v1.12.3",
      kind: "archive",
      platform: "windows-x86_64",
      artifact: {
        file: "codelldb-win32-x64.vsix",
        url: "https://github.com/vadimcn/codelldb/releases/download/v1.12.3/codelldb-win32-x64.vsix",
        sha256: "a916e509308dac817732f63ca604a8b93ed29cd16f38a2fa9f0b64ed58e8f51a",
        bytes: 50943475,
        archive: "zip",
      },
      blockedReason: null,
      manual:
        "install the CodeLLDB extension, or download the v1.12.3 VSIX and set the adapter path.",
      python: null,
    },
    {
      id: "go",
      label: "Go (dlv)",
      languages: ["go"],
      version: "1.27.2",
      licence: "MIT",
      licenceNote: "Delve is MIT.",
      source: "https://github.com/go-delve/delve/releases/tag/v1.27.2",
      kind: "archive",
      platform: "windows-x86_64",
      artifact: {
        file: "dlv_1.27.2_windows_amd64.zip",
        url: "https://github.com/go-delve/delve/releases/download/v1.27.2/dlv_1.27.2_windows_amd64.zip",
        sha256: "630b5b9b14c89becb1123790563111c70f7e0cf90820a666582ad1caba05dbd6",
        bytes: 12410128,
        archive: "zip",
      },
      blockedReason: null,
      manual:
        "go install github.com/go-delve/delve/cmd/dlv@v1.27.2, or download the v1.27.2 release archive.",
      python: null,
    },
    {
      id: "dotnet",
      label: ".NET (netcoredbg)",
      languages: ["csharp", "fsharp", "vb"],
      version: "3.2.0-1092",
      licence: "MIT",
      licenceNote: "netcoredbg is MIT (Samsung).",
      source: "https://github.com/Samsung/netcoredbg/releases/tag/3.2.0-1092",
      kind: "archive",
      platform: "windows-x86_64",
      artifact: {
        file: "netcoredbg-win64.zip",
        url: "https://github.com/Samsung/netcoredbg/releases/download/3.2.0-1092/netcoredbg-win64.zip",
        sha256: "3c410a45fa502415203a94fcb88654af65bf8e3dac158a5527a722e7a6b9274a",
        bytes: 3524161,
        archive: "zip",
      },
      blockedReason: null,
      manual: "download netcoredbg 3.2.0-1092 from the release page.",
      python: null,
    },
    {
      id: "lldb-dap",
      label: "LLDB DAP (LLVM)",
      languages: ["rust", "c", "cpp", "swift", "objc"],
      version: "LLVM 23.1.7",
      licence: "Apache-2.0 WITH LLVM-exception",
      licenceNote:
        "lldb-dap is not a standalone product: it ships only inside LLVM (no macOS asset).",
      source: "https://github.com/llvm/llvm-project/releases/tag/llvmorg-23.1.7",
      kind: "detect_only",
      platform: "windows-x86_64",
      artifact: null,
      blockedReason: "no_standalone_artifact",
      manual:
        "lldb-dap ships only inside LLVM and has no macOS asset: on Windows install LLVM 23.1.7 (winget install LLVM.LLVM), on Linux install the distro LLVM package, and on macOS run `xcode-select --install` or `brew install llvm`; then `llvm-*/bin` or PATH must contain lldb-dap. codedon offers detection only: no download and no administrator install.",
      python: null,
    },
  ];
  const dapInstallFixture = {
    mode: dapInstallMode,
    dataDir: "C:/Users/dev/AppData/Local/dev.codedon.desktop/data/dap/adapters",
    rows: dapInstallRows,
  };
  const b5Fixtures = B5_FIXTURES;
  // Phase B6: the settings/keymap/doctor/quick-open fixtures (the same values the Vitest suite
  // uses, generated from the committed contract artifacts where a chord is involved).
  const b6Fixtures = {
    settings: SETTINGS_SNAPSHOT,
    schema: SETTINGS_SCHEMA_DOCUMENT,
    keymap: KEYMAP_SNAPSHOT,
    update: UPDATE_STATUS,
    recent: RECENT_FILES,
    paths: PATH_CANDIDATES,
    symbols: SYMBOL_HITS,
    tools: TOOL_CARDS,
    emptyWorkspaces: options.emptyWorkspaces === true,
    settingsFile: "C:/Users/Dev/AppData/Local/codedon/settings.json",
    keymapFile: "C:/Users/Dev/AppData/Local/codedon/keymap.json",
  };
  // Phase B8.3-B8.6: the Explorer/search/LSP fixtures. Search and replace answers are deterministic;
  // the Problems journey's LSP diagnostics are opt-in (`b8.diagnostics`) and arrive as the same
  // typed `lsp.diagnostics` event frame the engine publishes.
  // Code-lens debug/update round: the real 1.99.0 runnables (Run and Debug share one; the Update
  // Tests lens is the same runnable plus `UPDATE_EXPECT=1`).
  const runLensRunnable = {
    label: "test reads_markdown",
    kind: "cargo",
    args: {
      cargoArgs: ["test", "--package", "fixture", "--lib"],
      executableArgs: ["reads_markdown", "--exact"],
      cwd: "C:/Users/Dev/project",
      workspaceRoot: "C:/Users/Dev/project",
      overrideCargo: null,
      environment: { RUSTC_TOOLCHAIN: "C:/rust" },
    },
  };
  const debugLensRunnable = { ...runLensRunnable };
  const updateLensRunnable = {
    ...runLensRunnable,
    label: "test reads_markdown + ↺\u{fe0e} Update Tests (Expect)",
    args: {
      ...runLensRunnable.args,
      environment: { RUSTC_TOOLCHAIN: "C:/rust", UPDATE_EXPECT: "1" },
    },
  };
  const b8Fixtures = {
    diagnostics: options.b8?.diagnostics ?? [],
    pullDiagnostics: options.b8?.pullDiagnostics ?? [],
    inlayHintEdits: options.b8?.inlayHintEdits ?? true,
    // Schema revision 23: code lenses (one executable, one mutating, one unresolved).
    codeLenses: {
      lenses: [
        {
          line: 2,
          character: 0,
          end_line: 2,
          end_character: 4,
          title: "2 references",
          command: {
            id: "rust-analyzer.showReferences",
            title: "2 references",
            arguments: ["file:///C:/work/proj/README.md"],
            mutating: false,
            executable: true,
          },
        },
        {
          line: 2,
          character: 0,
          end_line: 2,
          end_character: 4,
          title: "Rename this",
          command: {
            id: "rust-analyzer.rename",
            title: "Rename this",
            arguments: [],
            mutating: true,
            executable: true,
          },
        },
        {
          line: 4,
          character: 0,
          end_line: 4,
          end_character: 0,
          title: "Unresolved code lens",
          refused: "unresolved",
        },
        {
          // Schema revision 26: a client-side editor command. The engine refuses it read-only; the
          // app maps this known id to in-app navigation instead of a dead control.
          line: 5,
          character: 0,
          end_line: 5,
          end_character: 4,
          title: "Editor references",
          command: {
            id: "editor.action.showReferences",
            title: "Editor references",
            arguments: [
              "file:///C:/Users/Dev/project/README.md",
              { line: 2, character: 0 },
              [
                {
                  uri: "file:///C:/Users/Dev/project/src/main.rs",
                  range: {
                    start: { line: 2, character: 4 },
                    end: { line: 2, character: 8 },
                  },
                },
                {
                  uri: "file:///C:/Users/Dev/project/src/lib.rs",
                  range: {
                    start: { line: 7, character: 0 },
                    end: { line: 7, character: 4 },
                  },
                },
              ],
            ],
            mutating: false,
            executable: false,
          },
          refused: "client_command",
        },
        {
          // Code-lens debug round: the `⚙ Debug` lens (a client-side rust-analyzer.debugSingle
          // command the engine maps to a bounded build + real DAP session).
          line: 6,
          character: 0,
          end_line: 6,
          end_character: 4,
          title: "⚙\u{fe0e} Debug",
          command: {
            id: "rust-analyzer.debugSingle",
            title: "⚙\u{fe0e} Debug",
            arguments: [debugLensRunnable],
            mutating: true,
            executable: true,
          },
        },
        {
          // Code-lens update round: the same `runSingle` command with rust-analyzer's update
          // environment; the engine requires the dedicated `update-test` confirmation token.
          line: 7,
          character: 0,
          end_line: 7,
          end_character: 4,
          title: "↺\u{fe0e} Update Tests (Expect)",
          command: {
            id: "rust-analyzer.runSingle",
            title: "↺\u{fe0e} Update Tests (Expect)",
            arguments: [updateLensRunnable],
            mutating: true,
            executable: true,
          },
        },
      ],
      truncated: false,
      resolved: true,
    },
    servers: {
      servers: [
        {
          id: "rust-analyzer",
          languages: ["rust"],
          state: "ready",
          version: "rust-analyzer 2026-11-01",
          pid: 5151,
          position_encoding: "utf-16",
        },
        {
          id: "typescript-language-server",
          languages: ["typescript", "javascript"],
          state: "not_installed",
          install_hint: "npm install -g typescript-language-server typescript",
        },
      ],
    },
    findHits: [
      { path: "src/main.rs", kind: "file", name: "main.rs" },
      { path: "src/lib.rs", kind: "file", name: "lib.rs" },
      { path: "README.md", kind: "file", name: "README.md" },
      { path: "docs", kind: "directory", name: "docs" },
    ],
    content: {
      hits: [
        {
          path: "src/main.rs",
          lang: "rust",
          score: 1.5,
          matches: 2,
          snippets: [
            {
              line: 3,
              column_utf16: 4,
              ranges: [4, 10],
              preview: "fn main() { hello(); }",
              context_before: ["// entry point"],
              context_after: ["", "fn other() {}"],
            },
            {
              line: 9,
              column_utf16: 2,
              ranges: [2, 8],
              preview: "  hello();",
              context_before: ["    let hello = greet();"],
              context_after: ["}"],
            },
          ],
        },
        {
          path: "README.md",
          lang: "markdown",
          score: 0.5,
          matches: 1,
          snippets: [
            {
              line: 1,
              column_utf16: 0,
              ranges: [0, 5],
              preview: "hello from the engine",
              context_before: [],
              context_after: ["second line"],
            },
          ],
        },
      ],
      truncated: false,
      total_hits: 3,
      duration_ms: 12,
    },
    // B8.5 follow-up: the depth overlays and the config surface.
    symbols: {
      symbols: [
        {
          name: "main",
          kind: 12,
          container_name: "fake",
          path: "src/main.rs",
          line: 2,
          character: 3,
        },
        {
          name: "Greeter",
          kind: 23,
          path: "src/lib.rs",
          line: 7,
          character: 0,
        },
      ],
      truncated: false,
      refused: 1,
    },
    inlayHints: {
      hints: [
        {
          line: 0,
          character: 2,
          label: "name: String",
          kind: "parameter",
          tooltip: "the inferred parameter type",
          padding_left: true,
          padding_right: false,
        },
      ],
      truncated: false,
    },
    semanticTokens: {
      tokens: [
        { line: 0, character: 0, length: 2, token_type: "keyword", modifiers: [] },
        { line: 0, character: 3, length: 4, token_type: "function", modifiers: ["declaration"] },
      ],
      truncated: false,
    },
    config: {
      servers: [
        {
          id: "rust-analyzer",
          languages: ["rust"],
          enabled: true,
          args: [],
          env_keys: [],
          install_hint: "rustup component add rust-analyzer",
          state: "ready",
          version: "rust-analyzer 2026-11-01",
          source: "registry",
        },
        {
          id: "typescript-language-server",
          languages: ["typescript", "javascript"],
          enabled: false,
          path: "C:/tools/tsserver.cmd",
          args: ["--stdio"],
          env_keys: ["TSS_LOG"],
          initialization_options: { tsserver: { log: "verbose" } },
          install_hint: "npm install -g typescript-language-server typescript",
          state: "disabled",
          source: "user",
        },
      ],
      max_servers_total: 5,
      max_servers_per_root: 5,
      workspace: { path: ".codedon/lsp.json", present: false },
    },
    formatPlan: {
      plan_id: "plan_0192f3c4-a5b6-7c8d-9e0f-a1b2c3d4e5f6",
      title: "Format document",
      files: [
        {
          path: "README.md",
          base_sha256: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
          edits: 2,
          changed: true,
        },
      ],
      total_bytes: 31,
      refused: [],
    },
  };
  const b8EventFrames = b8Fixtures.diagnostics.map((document, index) => ({
    kind: "event" as const,
    event: {
      id: `evt_0192f3c4-a5b6-7c8d-9e0f-a1b2c3d4${String(index).padStart(4, "0")}`,
      seq: index + 1,
      type: "lsp.diagnostics",
      workspace: workspace.id,
      ts: "2026-12-02T11:41:42.123Z",
      payload: {
        workspace: workspace.id,
        server: "rust-analyzer",
        path: document.path,
        document_version: document.documentVersion ?? 1,
        diagnostics: document.diagnostics.map((diagnostic) => ({
          range: {
            start: { line: diagnostic.line, character: diagnostic.character },
            end: { line: diagnostic.endLine, character: diagnostic.endCharacter },
          },
          ...(diagnostic.severity === undefined ? {} : { severity: diagnostic.severity }),
          ...(diagnostic.source === undefined ? {} : { source: diagnostic.source }),
          ...(diagnostic.code === undefined ? {} : { code: diagnostic.code }),
          message: diagnostic.message,
        })),
        truncated: false,
      },
    },
  }));

  // Phase B8.2: the terminal command layer. The pane attaches through the same `onOutput` /
  // `onEvent` Channel contract the product uses; the fixture only decides what the "daemon" says.
  const terminalFixtures = {
    mode: options.terminal?.mode ?? "fresh",
    layout: options.terminal?.layout ?? null,
    sessions: options.terminal?.sessions ?? [],
    output: options.terminal?.output ?? "pwsh: ready\r\n",
    transcript: options.terminal?.transcript ?? null,
    backend: options.terminal?.backend ?? "daemon",
    // The in-process fallback's durable journal fixture (`terminal_fallback_*`).
    fallback: {
      sessions: options.terminal?.fallback?.sessions ?? [],
      journals: options.terminal?.fallback?.journals ?? [],
      promoteFails: options.terminal?.fallback?.promoteFails ?? false,
    },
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
  // Phase B8.7: the project/clone/scrapbook command layer. The fixtures are the engine's wire
  // shapes (schema revision 17); a create returns a distinct row so the UI's reload shows both.
  const b87Project = {
    id: "prj-0192f3c4a5b67c8d9e0f",
    name: "b8-app",
    root: workspace.id,
    status: "ready",
    created_at: "2026-12-02T11:41:42.123Z",
    updated_at: "2026-12-02T11:41:44.123Z",
    spec: {
      name: "b8-app",
      picks: ["alpha-crate", "beta-part"],
      ci: true,
      check: "skipped",
      force: false,
      offline: false,
    },
    build: {
      job: "job-0192f3c4a5b67c8d9e0fa1b2c3d4e5f8",
      status: "ok",
      artifact_sha256: "a".repeat(64),
      artifact_bytes: 2048,
      files: 12,
      started_at: "2026-12-02T11:41:42.123Z",
      finished_at: "2026-12-02T11:41:44.123Z",
    },
    artifacts: [
      {
        name: "bundle.zip",
        path: "C:/Users/Dev/AppData/Local/codedon/b8/projects/prj-0192f3c4a5b67c8d9e0f/artifacts/b8-app-bundle.zip",
        bytes: 2048,
        sha256: "a".repeat(64),
      },
      {
        name: "licence-bundle.zip",
        path: "C:/Users/Dev/AppData/Local/codedon/b8/projects/prj-0192f3c4a5b67c8d9e0f/artifacts/licence-bundle.zip",
        bytes: 1024,
        sha256: "b".repeat(64),
      },
    ],
  };
  const b87Clone = {
    name: "demo",
    url: "https://example.test/demo.git",
    path: "C:/Users/Dev/AppData/Local/codedon/b8/clones/demo",
    branch: "main",
    revision: "c".repeat(40),
    status: "ready",
    created_at: "2026-12-02T11:41:42.123Z",
    updated_at: "2026-12-02T11:41:44.123Z",
  };
  const b87Scrapbook = {
    id: "sb-0192f3c4a5b67c8d9e0f",
    name: "demo-catalogue",
    root: workspace.id,
    path: "",
    status: "indexed",
    files: 3,
    directories: 1,
    bytes: 4096,
    created_at: "2026-12-02T11:41:42.123Z",
    updated_at: "2026-12-02T11:41:44.123Z",
    report_bytes: 512,
    bundle_bytes: 2048,
  };
  // Gap phase (Projects Test): one finished test check for the fixture project, and the byte
  // artifacts the report download returns. Base64 is computed here (Node) because the serialized
  // bridge runs in the page, where `Buffer` does not exist.
  const b87ProjectTest = {
    schema: "check-result/1",
    id: "check-0192f3c4a5b67c8d9e0fa1b2c3d4e5f9",
    kind: "test",
    status: "pass",
    exit_code: 0,
    duration_ms: 850,
    diagnostics: [],
    summary: { errors: 0, warnings: 0, ran: true },
    output_sha256: "b".repeat(64),
    output_tail: "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out",
    truncated: false,
    timeout_s: 600,
    cached: false,
    command_args: ["cargo", "test", "--message-format=json"],
    cwd: "b8-app",
    finished_at: "2026-12-03T09:00:00.000Z",
  };
  const reportPdfBytes = "%PDF-1.4\n% codedon fixture report\n%%EOF\n";
  const reportMarkdown =
    "# Scrapbook: demo-catalogue\n\nGenerated by codedon's native catalogue.\n";
  const reportFixture = (text: string, contentType: string, format: "pdf" | "md") => ({
    file_name: `sb-0192f3c4a5b67c8d9e0f-report.${format}`,
    content_type: contentType,
    bytes: Buffer.byteLength(text, "utf8"),
    sha256: "c".repeat(64),
    data_base64: Buffer.from(text, "utf8").toString("base64"),
  });
  const b87Fixtures = {
    projects: { projects: [b87Project], total: 1 },
    // The Project Test view: `checks_list` carries this record only when the test opts in.
    projectTest: b87ProjectTest,
    checks: options.projectTest === true ? [b87ProjectTest] : ([] as Array<typeof b87ProjectTest>),
    reportPdf: reportFixture(reportPdfBytes, "application/pdf", "pdf"),
    reportMarkdown: reportFixture(reportMarkdown, "text/markdown; charset=utf-8", "md"),
    projectBuild: {
      project: b87Project,
      job: {
        id: "job-0192f3c4a5b67c8d9e0fa1b2c3d4e5f8",
        kind: "project",
        label: "scaffold b8-app",
        phase: "running",
        cancel_requested: false,
        argv: [],
        argv_redacted: false,
        cwd: "workspace:local",
        env_names: [],
        created_at: "2026-12-02T11:41:42.123Z",
        started_at: "2026-12-02T11:41:42.123Z",
        retryable: false,
        log: { path: "", bytes: 0, truncated: false },
      },
    },
    clones: { clones: [b87Clone] },
    cloneJob: {
      clone: b87Clone,
      job: {
        id: "job-0192f3c4a5b67c8d9e0fa1b2c3d4e5fa",
        kind: "clone",
        label: "clone demo",
        phase: "running",
        cancel_requested: false,
        argv: [],
        argv_redacted: false,
        cwd: "workspace:local",
        env_names: [],
        created_at: "2026-12-02T11:41:42.123Z",
        started_at: "2026-12-02T11:41:42.123Z",
        retryable: false,
        log: { path: "", bytes: 0, truncated: false },
      },
    },
    scrapbooks: { scrapbooks: [b87Scrapbook], total: 1 },
    scrapbookGet: {
      scrapbook: b87Scrapbook,
      entries: [
        {
          path: "src/lib.rs",
          kind: "file",
          bytes: 20,
          sha256: "d".repeat(64),
          language: "rust",
          licence: "MIT",
        },
        {
          path: "README.md",
          kind: "file",
          bytes: 12,
          sha256: "e".repeat(64),
          language: "markdown",
          licence: "MIT",
        },
        {
          path: "LICENSE",
          kind: "file",
          bytes: 64,
          sha256: "f".repeat(64),
          language: undefined,
          licence: "MIT",
        },
      ],
      truncated: false,
    },
    scaffold: {
      job: {
        id: "job-0192f3c4a5b67c8d9e0fa1b2c3d4e5fb",
        kind: "scaffold",
        label: "Scaffold",
        phase: "succeeded",
        cancel_requested: false,
        argv: [],
        argv_redacted: false,
        cwd: "workspace:local",
        env_names: [],
        created_at: "2026-12-02T11:41:42.123Z",
        started_at: "2026-12-02T11:41:42.123Z",
        finished_at: "2026-12-02T11:41:44.123Z",
        duration_ms: 2000,
        exit_code: 0,
        retryable: false,
        log: { path: "", bytes: 0, truncated: false },
      },
      outcome: {
        ok: true,
        dest: "C:/work/proj/b8-app",
        check: "skipped",
        files: [],
        limitations: [],
      },
    },
    vend: {
      job: {
        id: "job-0192f3c4a5b67c8d9e0fa1b2c3d4e5fc",
        kind: "vend",
        label: "Vend",
        phase: "succeeded",
        cancel_requested: false,
        argv: [],
        argv_redacted: false,
        cwd: "workspace:local",
        env_names: [],
        created_at: "2026-12-02T11:41:42.123Z",
        started_at: "2026-12-02T11:41:42.123Z",
        finished_at: "2026-12-02T11:41:44.123Z",
        duration_ms: 2000,
        exit_code: 0,
        retryable: false,
        log: { path: "", bytes: 0, truncated: false },
      },
      outcome: {
        ok: true,
        dest: "C:/work/proj/vendor",
        id: "craft-aaf",
        crates: [],
        parts: [],
        files: [],
        limitations: [],
        notice: "MIT",
      },
    },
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
    model: "fast",
    reasoning_effort: "low",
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

  // Phase B8.8: the terminal-agent workflow fixtures (presets, MCP wiring, review/hunks, adapters,
  // history/resume, receipt bridge). They are contract-shaped; the spec asserts the rendered facts,
  // never that a model ran.
  const agentPresetsFixture = {
    detection: { cached: true, age_ms: 12_000, ttl_ms: 60_000, stale: false },
    presets: [
      {
        id: "claude",
        name: "Claude Code",
        program: "claude",
        detected: true,
        path: "C:/bin/claude.cmd",
        version: "2.1.290",
        version_timeout: false,
        args_default: [],
        docs: "https://docs.anthropic.com/en/docs/claude-code",
        tui: true,
        mcp: {
          supported: true,
          kind: "json_mcp_servers",
          scope: "project",
          file: ".mcp.json",
          global_file: "~/.claude.json",
          launch_args: ["--mcp-config"],
          note: "project .mcp.json is auto-discovered; Launch also passes --mcp-config <abs>",
        },
        resume: { mode: "flag", argv: ["--resume"] },
        launch_argv: agentMcpWired
          ? ["C:/bin/claude.cmd", "--mcp-config", "C:/work/proj/.mcp.json"]
          : ["C:/bin/claude.cmd"],
        mcp_config_file: ".mcp.json",
        mcp_wired: agentMcpWired,
      },
      {
        id: "codex",
        name: "OpenAI Codex CLI",
        program: "codex",
        detected: true,
        path: "C:/bin/codex.cmd",
        version: "codex-cli 0.160.1",
        version_timeout: false,
        args_default: [],
        docs: "https://github.com/openai/codex",
        tui: true,
        mcp: {
          supported: true,
          kind: "toml",
          scope: "global",
          global_file: "~/.codex/config.toml",
          launch_args: [],
          note: "there is no project-local Codex config; the TOML block is shown, never written",
        },
        resume: { mode: "subcommand", argv: ["resume"] },
        launch_argv: ["C:/bin/codex.cmd"],
        mcp_wired: false,
      },
      {
        id: "opencode",
        name: "opencode",
        program: "opencode",
        detected: false,
        version_timeout: false,
        args_default: [],
        docs: "https://opencode.ai/docs/",
        tui: true,
        mcp: {
          supported: true,
          kind: "opencode_json",
          scope: "project",
          file: "opencode.json",
          global_file: "~/.config/opencode/opencode.json",
          launch_args: [],
        },
        resume: { mode: "flag", argv: ["--continue"] },
        launch_argv: ["opencode"],
        mcp_wired: false,
      },
      {
        id: "aider",
        name: "aider",
        program: "aider",
        detected: false,
        version_timeout: false,
        args_default: [],
        docs: "https://aider.chat/",
        tui: true,
        mcp: {
          supported: false,
          kind: "none",
          scope: "none",
          launch_args: [],
          note: "aider 0.86.2 has no MCP client; there is nothing to wire",
        },
        resume: { mode: "none", argv: [], reason: "aider documents no resume flag" },
        launch_argv: ["aider"],
        mcp_wired: false,
      },
      {
        id: "custom",
        name: "Custom…",
        program: "",
        detected: false,
        version_timeout: false,
        args_default: [],
        docs: "",
        tui: true,
        mcp: { supported: false, kind: "generic", scope: "generic", launch_args: [] },
        resume: { mode: "none", argv: [] },
        launch_argv: [],
        mcp_wired: false,
      },
    ],
  };
  const agentMcpFixture = {
    server: {
      program: "C:/repo/target/debug/codedon-mcp.exe",
      args: [],
      env: {
        CODEDON_ENGINE_URL: "http://127.0.0.1:7777",
        CODEDON_ENGINE_TOKEN_FILE: "C:/Users/Dev/AppData/Local/codedon/engine.token",
      },
      source: "installed",
    },
    snippets: [
      {
        preset: "claude",
        format: "json",
        scope: "project",
        path: ".mcp.json",
        content: '{\n  "mcpServers": {\n    "codedon": {}\n  }\n}',
        written: true,
      },
      {
        preset: "claude",
        format: "json",
        scope: "global",
        path: "~/.claude.json",
        content: '{\n  "mcpServers": {\n    "codedon": {}\n  }\n}',
        written: false,
      },
      {
        preset: "codex",
        format: "toml",
        scope: "global",
        path: "~/.codex/config.toml",
        content:
          '[mcp_servers.codedon]\ncommand = "C:/repo/target/debug/codedon-mcp.exe"\nargs = []\n',
        written: false,
      },
      {
        preset: "opencode",
        format: "json",
        scope: "project",
        path: "opencode.json",
        content: '{\n  "mcp": {\n    "codedon": {"type": "local"}\n  }\n}',
        written: true,
      },
      {
        preset: "generic",
        format: "json",
        scope: "generic",
        content: '{\n  "mcpServers": {\n    "codedon": {}\n  }\n}',
        written: false,
      },
    ],
  };
  const agentReviewFixture = {
    workspace: workspace.id,
    summary: {
      branch: "main",
      total: 3,
      staged: 1,
      unstaged: 2,
      insertions: 12,
      deletions: 4,
      check_hint: "cargo check",
    },
    rows: [
      {
        path: "src/lib.rs",
        status: "modified",
        staged: false,
        added: 10,
        removed: 3,
        agent_session: "sess-0192f3c4a5b67c8d9e0fa1b2c3d4e5f7",
        agent_session_confidence: "confirmed",
        agent_session_source: "fs_write",
      },
      {
        path: "README.md",
        status: "untracked",
        staged: false,
        added: 2,
        removed: 1,
      },
    ],
    total_rows: 3,
    truncated: false,
    attribution_note:
      "a path is linked to an agent session when the engine wrote it (confirmed) or when a reported write-tool location changed during that session's turn (likely); the agent runs as the user, so this is a hint, not proof",
    generated_at: "2026-12-02T11:41:42.000Z",
  };
  const agentHunksFixture = {
    workspace: workspace.id,
    branch: "main",
    files: [
      {
        path: "src/lib.rs",
        status: "modified",
        staged: false,
        added: 10,
        removed: 3,
        binary: false,
        truncated: false,
        base_sha256: "b".repeat(64),
        agent_session: "sess-0192f3c4a5b67c8d9e0fa1b2c3d4e5f7",
        agent_session_confidence: "confirmed",
        agent_session_source: "fs_write",
        hunks: [
          {
            id: "a".repeat(40),
            header: "@@ -10,3 +10,4 @@ fn main()",
            old_start: 10,
            old_lines: 3,
            new_start: 10,
            new_lines: 4,
            lines: [
              { kind: "context", text: "fn main() {", no_newline: false },
              { kind: "removed", text: "    old();", no_newline: false },
              { kind: "added", text: "    new();", no_newline: false },
            ],
          },
        ],
      },
    ],
    total_hunks: 1,
    files_total: 1,
    files_truncated: false,
    hunks_truncated: false,
    limits: { files: 500, hunks: 2000, patch_bytes: 524288 },
    attribution: {
      source: "heuristic",
      rows: 1,
      note: "a heuristic, not proof",
    },
    generated_at: "2026-12-02T11:41:42.000Z",
  };
  const agentAdaptersFixture = {
    adapters: [
      {
        id: "claude-code-acp",
        name: "Claude Code ACP",
        package: "@zed-industries/claude-code-acp",
        pin: "@zed-industries/claude-code-acp@0.16.2",
        installed: true,
        path: "C:/repo/tools/acp/node_modules/.bin/claude-code-acp.cmd",
        version: "0.16.2",
        install_hint: "npm i -D @zed-industries/claude-code-acp@0.16.2",
        docs: "https://github.com/zed-industries/claude-code-acp",
      },
      {
        id: "codex-acp",
        name: "Codex ACP",
        package: "@zed-industries/codex-acp",
        pin: "@zed-industries/codex-acp@0.16.0",
        installed: false,
        install_hint: "npm i -D @zed-industries/codex-acp@0.16.0",
        docs: "https://github.com/zed-industries/codex-acp",
      },
    ],
    npm: true,
    install_dir: "C:/work/proj/tools/acp",
    note: "the adapter is the agent vendor's package and runs with your privileges; codedon only writes its files and probes its binary",
  };
  const agentHistoryFixture = {
    rows: [
      {
        session: agentSession.id,
        workspace: workspace.id,
        harness: "claude-code",
        adapter: "claude-code-acp@0.16.2",
        policy: "workspace-write",
        root: "C:/work/proj",
        state: "idle",
        created_at: "2026-12-02T11:41:42.000Z",
        updated_at: "2026-12-02T11:45:42.000Z",
        turns: 2,
        last_stop: "end_turn",
        acp_session: "acp-1",
        live: true,
        resumable: false,
      },
      {
        session: "sess-0192f3c4a5b67c8d9e0fa1b2c3d4e5f8",
        workspace: workspace.id,
        harness: "codex",
        adapter: "codex-acp@0.16.0",
        policy: "full",
        root: "C:/work/proj",
        state: "closed",
        created_at: "2026-12-02T10:00:00.000Z",
        updated_at: "2026-12-02T10:30:00.000Z",
        turns: 6,
        last_stop: "cancelled",
        acp_session: "acp-2",
        live: false,
        resumable: true,
      },
    ],
    live: 1,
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
  // Schema revision 25: the Help activity's catalog and one reader body (the same wire shapes the
  // Rust routes and the component tests use).
  const engineInfoFixture = ENGINE_DETAIL;
  const helpTopicsFixture = HELP_TOPICS;
  const helpTerminalFixture = HELP_TERMINAL;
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
      // Phase B8.8: the terminal-agent workflow fixtures.
      agentPresetsFixture,
      agentMcpFixture,
      agentReviewFixture,
      agentHunksFixture,
      agentAdaptersFixture,
      agentHistoryFixture,
      libraryFixtures,
      receiptFixtures,
      b3Fixtures,
      dapFixtures,
      dapInstallFixture,
      b5Fixtures,
      b6Fixtures,
      terminalFixtures,
      b8Fixtures,
      b8EventFrames,
      b87Fixtures,
      repoIndexFixture,
      reposcrapFixture,
      computerFixture,
      engineInfoFixture,
      helpTopicsFixture,
      helpTerminalFixture,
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
      // The mutable plan artifact for the agent Plan-tab journey.
      let planFixture: Record<string, unknown> | null = null;
      // The mutable egress mode/ledger for the Network settings journey.
      let egressMode: "online" | "offline" = "online";
      const egressEntries: Array<Record<string, unknown>> = [];
      // Phase B1b: the mutable repository-scraper state (the fixture's seed list/entries).
      // Widened row type: the seed rows are s const literals and one carries no licence.
      type BridgeRepoIndexRow = {
        id: string;
        name: string;
        source_kind: string;
        source: string;
        path: string;
        status: string;
        files: number;
        directories: number;
        bytes: number;
        licence?: string;
        created_at: string;
        updated_at: string;
        note?: string;
      };
      let repoIndexRepos: BridgeRepoIndexRow[] = [...repoIndexFixture.repos];
      // Gap phase reposcrap: the mutable scrapbook rows and the one refresh transition the tests
      // observe (a dry run then an applied fast-forward).
      type BridgeReposcrapBook = Record<string, unknown> & { name: string };
      let reposcrapBooks: BridgeReposcrapBook[] = reposcrapFixture.books.map(
        (book) => ({ ...book }) as BridgeReposcrapBook,
      );
      let reposcrapRefreshed = false;
      // The watcher/check transitions the tests observe: the first manual check reports the clone
      // advanced, so the "update available" path is painted; the reindex rebuilds the fixture row.
      let reposcrapChecked = false;
      const reposcrapRemoteCommit = "fedcba9876543210fedcba9876543210fedcba98";
      const reposcrapBook = (name: string): BridgeReposcrapBook => {
        const book = reposcrapBooks.find((row) => row.name === name);
        if (book === undefined) {
          throw new Error(`reposcrap: no scrapbook ${name}`);
        }
        return book;
      };
      const reposcrapJob = (kind: string) => ({
        id: `job-reposcrap-${kind}`,
        workspace: null,
        kind: `reposcrap_${kind}`,
        label: `reposcrap ${kind}`,
        phase: "running",
        cancel_requested: false,
        argv: [],
        argv_redacted: false,
        cwd: "workspace:local",
        env_names: [],
        created_at: "2026-12-03T12:00:00.000Z",
        retryable: false,
        log: { path: "", bytes: 0, truncated: false },
      });
      const reposcrapPlan = (upToDate: boolean) => ({
        format: "reposcrap-refresh/1",
        old_commit: reposcrapFixture.bookExtracted.commit,
        new_commit: "fedcba9876543210fedcba9876543210fedcba98",
        commit_range: `${reposcrapFixture.bookExtracted.commit}..fedcba9876543210fedcba9876543210fedcba98`,
        branch: "main",
        commit_date: "2026-12-03T12:30:00.000Z",
        up_to_date: upToDate,
        added: upToDate ? [] : ["crate-new"],
        removed: [],
        changed: upToDate ? [] : ["crate-grep"],
        unchanged: upToDate
          ? ["crate-grep", "package-web", "doc-guide"]
          : ["package-web", "doc-guide"],
        payloads_updated: upToDate ? [] : ["crate-new", "crate-grep"],
        payloads_removed: [],
        file_changes: upToDate
          ? []
          : [
              { status: "M", path: "crates/grep/src/lib.rs" },
              { status: "A", path: "crates/new/src/lib.rs" },
            ],
        files_changed: upToDate ? 0 : 2,
        insertions: upToDate ? 0 : 14,
        deletions: upToDate ? 0 : 3,
      });
      // Phase B4: the debug session the DAP commands project; null = no session yet.
      const dapState: { session: Record<string, unknown> | null } = { session: null };
      const dapBreakpoints: Array<Record<string, unknown>> = [];
      // Phase B4b: the variable writes and filter/function breakpoint state the dock edits.
      const dapVariableOverrides = new Map<string, string>();
      let dapExceptionFilters: string[] = ["raised"];
      let dapExceptionConditions: Array<{ filter: string; condition: string }> = [
        { filter: "raised", condition: "x > 0" },
      ];
      let dapFunctionBreakpoints: Array<Record<string, unknown>> = [];
      const dapGeneration = 1;
      // gaps-adapter-install: the installer fixture's mutable state. The bridge stands in for the
      // shell, so the "download" is the job's phase sequence and the installed record it reports —
      // the UI never fetches anything itself, which is the property under test.
      const dapInstall: {
        installed: Map<string, Record<string, unknown>>;
        polls: number;
        job: Record<string, unknown> | null;
      } = {
        installed: new Map<string, Record<string, unknown>>(),
        polls: 0,
        job: null,
      };
      const dapInstalledRecord = (row: Record<string, unknown>): Record<string, unknown> => {
        const artifact = row.artifact as { file?: string; sha256?: string } | null;
        const version = String(row.version ?? "");
        const directory = `${String(dapInstallFixture.dataDir)}/${String(row.id)}/${version}`;
        return {
          path: directory,
          program: `${directory}/${row.id === "go" ? "dlv.exe" : row.id === "dotnet" ? "netcoredbg/netcoredbg.exe" : "extension/adapter/codelldb.exe"}`,
          version,
          digest: String(artifact?.sha256 ?? ""),
          installed_at: "2026-12-03T11:45:00.000Z",
          artifact_file: String(artifact?.file ?? ""),
        };
      };
      if (dapInstallFixture.mode === "installed") {
        const codelldb = dapInstallFixture.rows.find((row) => row.id === "codelldb");
        if (codelldb !== undefined) {
          dapInstall.installed.set("codelldb", dapInstalledRecord(codelldb));
        }
      }
      const dapInstallList = (): Record<string, unknown> => ({
        schema: 1,
        generated: "2026-12-03",
        platform: "windows-x86_64",
        dataDir: dapInstallFixture.dataDir,
        canInstall: true,
        reason: null,
        adapters: dapInstallFixture.rows.map((row) => ({
          ...row,
          installed: dapInstall.installed.get(String(row.id)) ?? null,
          updateAvailable: false,
          job: null,
          installable: row.kind !== "detect_only",
        })),
      });
      const dapInstallJobStart = (adapter: string): Record<string, unknown> => {
        const row = dapInstallFixture.rows.find((candidate) => candidate.id === adapter);
        if (row === undefined) {
          throw {
            ok: false,
            code: "invalid_argument",
            message: "unknown adapter",
            retryable: false,
          };
        }
        const artifact = row.artifact as { sha256?: string } | null;
        dapInstall.polls = 0;
        if (dapInstallFixture.mode === "digest_mismatch") {
          dapInstall.job = {
            id: "dapinst-0192f3c4a5b67c8d9e0fa1b2c3d4e5fc",
            adapter,
            version: row.version,
            phase: "failed",
            progress: 30,
            message: `the artifact's SHA-256 is ${"0".repeat(64)} but the pin is ${String(artifact?.sha256)}`,
            log: [
              `[downloading] downloading ${String((row.artifact as { file?: string } | null)?.file)} from the pinned URL`,
              "[verifying] verifying sha256",
              `[error] the artifact's SHA-256 is ${"0".repeat(64)} but the pin is ${String(artifact?.sha256)}`,
            ],
            error: {
              code: "dap_adapter_digest_mismatch",
              message:
                "the artifact's SHA-256 does not match the committed pin; nothing was extracted",
              retryable: false,
            },
            installed: null,
            startedAt: "2026-12-03T11:45:00.000Z",
            finishedAt: "2026-12-03T11:45:01.000Z",
          };
          return { ...(dapInstall.job as Record<string, unknown>) };
        }
        dapInstall.job = {
          id: "dapinst-0192f3c4a5b67c8d9e0fa1b2c3d4e5fc",
          adapter,
          version: row.version,
          phase: "queued",
          progress: 0,
          message: `queued ${String(row.label)} ${String(row.version)}`,
          log: [],
          error: null,
          installed: null,
          startedAt: "2026-12-03T11:45:00.000Z",
          finishedAt: null,
        };
        return { ...(dapInstall.job as Record<string, unknown>) };
      };
      const dapInstallJobPoll = (): Record<string, unknown> => {
        const job = dapInstall.job;
        if (job === null) {
          throw {
            ok: false,
            code: "dap_adapter_job_not_found",
            message: "no installer job",
            retryable: false,
          };
        }
        dapInstall.polls += 1;
        const row = dapInstallFixture.rows.find((candidate) => candidate.id === job.adapter);
        const artifact = (row?.artifact ?? null) as { file?: string; sha256?: string } | null;
        if (dapInstall.polls < 2) {
          job.phase = "running";
          job.progress = 45;
          job.message = `downloading ${String(artifact?.file)} (${String(artifact?.sha256?.slice(0, 12))}…)`;
          (job.log as string[]).push(
            `[downloading] downloading ${String(artifact?.file)} from the pinned URL`,
            "[verifying] verifying sha256",
          );
        } else if (dapInstall.polls < 3) {
          job.phase = "running";
          job.progress = 80;
          job.message = "extracting zip members into staging";
          (job.log as string[]).push("[extracting] extracting zip members into staging");
        } else if (row !== undefined) {
          const installed = dapInstalledRecord(row);
          dapInstall.installed.set(String(job.adapter), installed);
          job.phase = "succeeded";
          job.progress = 100;
          job.message = `${String(row.id)} ${String(row.version)} installed at ${String(installed.path)}`;
          job.installed = installed;
          job.finishedAt = "2026-12-03T11:45:02.000Z";
          (job.log as string[]).push(
            "[committing] installing atomically",
            `[done] ${String(row.id)} ${String(row.version)} installed at ${String(installed.path)}`,
          );
        }
        return { ...job };
      };
      // Schema revision 22: the Inspect fake desktop. The plain fixture data travels in from Node;
      // the mutable state (edit value, label, audit rows) and the command behaviour live here, where
      // every other bridge fixture's logic lives.
      type ComputerAuditRow = {
        audit_id: string;
        at: string;
        tier: string;
        action: string;
        window: number;
        element?: string;
        sent: boolean;
        effect_verified: boolean;
        detail: string;
      };
      const computerState = {
        edits: "",
        clicks: 0,
        label: "Ready",
        toggle: "off",
        seq: 0,
        audit: [] as ComputerAuditRow[],
      };
      const computerUnavailable = (): never => {
        const capabilities = computerFixture.status.capabilities as Record<string, unknown>;
        const error = new Error(
          String(capabilities.reason ?? "computer use is unavailable"),
        ) as Error & { code: string; retryable: boolean };
        error.code = "computer_unavailable";
        error.retryable = false;
        throw error;
      };
      const computerTree = (): Record<string, unknown> => {
        computerState.seq += 1;
        const fixtureRoot = computerFixture.root;
        const fixtureChildren = fixtureRoot.children as Array<Record<string, unknown>>;
        const children = fixtureChildren.map((child) => {
          if (child.id === "0.0") return { ...child, name: computerState.label };
          if (child.id === "0.2") return { ...child, value: computerState.edits };
          if (child.id === "0.3") return { ...child, value: computerState.toggle };
          return child;
        });
        const windows = computerFixture.windows.windows as unknown[];
        return {
          snapshot: `snap-fake-${computerState.seq}`,
          window: windows[0],
          root: { ...fixtureRoot, children },
          node_count: 1 + children.length,
          truncated: false,
          depth_truncated: false,
        };
      };
      const computerRecord = (
        tier: string,
        action: string,
        detail: string,
        element?: string,
        snapshotBefore?: string,
      ): Record<string, unknown> => {
        computerState.seq += 1;
        const auditId = `audit-${String(computerState.audit.length + 1).padStart(6, "0")}`;
        const at = `2026-12-03T14:0${computerState.audit.length % 9}:00.000Z`;
        const entry: ComputerAuditRow = {
          audit_id: auditId,
          at,
          tier,
          action,
          window: 9001,
          ...(element === undefined ? {} : { element }),
          sent: true,
          effect_verified: true,
          detail,
        };
        computerState.audit.push(entry);
        return {
          receipt: {
            driver: "fake",
            tier,
            action,
            window: 9001,
            ...(element === undefined ? {} : { element }),
            ...(snapshotBefore === undefined ? {} : { snapshot_before: snapshotBefore }),
            snapshot_after: `snap-fake-${computerState.seq}`,
            sent: true,
            effect_verified: true,
            detail,
            at,
            audit_id: auditId,
          },
        };
      };
      const computerRunAction = (request: Record<string, unknown>): unknown => {
        const element = String(request.element ?? "");
        const kind = String(request.action ?? "");
        const snapshot = String(request.snapshot ?? "");
        if (kind === "set_value") {
          computerState.edits = String(request.value ?? "");
          return computerRecord(
            "t1",
            kind,
            `set \`Name\` to \`${computerState.edits}\``,
            element,
            snapshot,
          );
        }
        if (kind === "invoke") {
          computerState.clicks += 1;
          computerState.label = `clicked ${computerState.clicks}`;
          return computerRecord(
            "t1",
            kind,
            `invoked \`Run test action\`; label is now \`${computerState.label}\``,
            element,
            snapshot,
          );
        }
        if (kind === "toggle") {
          computerState.toggle = computerState.toggle === "on" ? "off" : "on";
          return computerRecord(
            "t1",
            kind,
            `toggled \`Enable notifications\`; value is now \`${computerState.toggle}\``,
            element,
            snapshot,
          );
        }
        return computerRecord("t1", kind, `${kind} returned`, element, snapshot);
      };
      const computerRunAudit = (query: Record<string, unknown> | undefined): unknown => {
        const windowFilter = query?.window;
        const limit = typeof query?.limit === "number" ? query.limit : 50;
        const offset = typeof query?.offset === "number" ? query.offset : 0;
        const entries = [...computerState.audit]
          .reverse()
          .filter((entry) => windowFilter === undefined || entry.window === windowFilter);
        return {
          entries: entries.slice(offset, offset + limit),
          total: entries.length,
          retained: entries.length,
          truncated: offset + limit < entries.length,
        };
      };
      // Phase B8.2: the terminal "daemon" (a fixture with the same command contract). Sessions are
      // keyed by the durable `term-<ULID>` id; a reattach of an existing id returns `isNew:false`.
      const terminalSessions = new Map<string, Record<string, unknown>>();
      const terminalChannels = new Map<
        string,
        {
          output?: { onmessage: ((message: unknown) => void) | null };
          event?: { onmessage: ((message: unknown) => void) | null };
        }
      >();
      for (const seed of terminalFixtures.sessions as Array<Record<string, unknown>>) {
        terminalSessions.set(seed.sessionId as string, {
          sessionId: seed.sessionId,
          isAlive: seed.alive !== false,
          exitCode: seed.exitCode,
          declaredStatus: seed.declaredStatus,
          cwd: seed.cwd ?? "C:/work/proj",
          commandLine: seed.commandLine ?? "pwsh -NoLogo",
          output: seed.output ?? terminalFixtures.output,
        });
      }
      // The in-process fallback's live sessions + previous-instance journals (`terminal_fallback_*`).
      type FallbackSessionFixture = {
        sessionId: string;
        alive?: boolean;
        commandLine: string;
        cwd?: string;
        argv?: string[];
        command?: string;
        env?: Record<string, string>;
        attention?: Record<string, unknown>;
      };
      type FallbackJournalFixture = {
        sessionId: string;
        commandLine: string;
        argv?: string[];
        command?: string;
        cwd?: string;
        env?: Record<string, string>;
        startedAtMs?: number;
        endedAtMs?: number;
        exitCode?: number;
        state?: string;
        bytes?: number;
        truncated?: boolean;
        text?: string;
        attention?: Record<string, unknown>;
      };
      const fallbackSessions = new Map<string, FallbackSessionFixture>();
      for (const seed of terminalFixtures.fallback.sessions as FallbackSessionFixture[]) {
        fallbackSessions.set(seed.sessionId, { ...seed });
      }
      const fallbackJournals = terminalFixtures.fallback.journals as FallbackJournalFixture[];
      const fallbackJournalRow = (journal: FallbackJournalFixture): Record<string, unknown> => ({
        sessionId: journal.sessionId,
        incarnationId: "inc-fallback-1",
        commandLine: journal.commandLine,
        command: journal.command ?? null,
        argv: journal.argv ?? null,
        cwd: journal.cwd ?? null,
        env: journal.env ?? null,
        workspace: null,
        cols: 120,
        rows: 30,
        startedAtMs: journal.startedAtMs ?? 1764740000000,
        endedAtMs: journal.endedAtMs ?? 1764740100000,
        exitCode: journal.exitCode ?? null,
        state: journal.state ?? "exited",
        successorSessionId: null,
        journalBytes: journal.bytes ?? 2048,
        journalTruncated: journal.truncated ?? false,
        attention: journal.attention ?? null,
        processGone: true,
        readOnly: true,
        journalDir: `C:/Users/Dev/AppData/Local/dev.codedon.desktop/terminal/fallback/${journal.sessionId}`,
      });
      // Phase B8.2 follow-up: a test can change a seeded session's daemon facts (declared status,
      // liveness, exit code) between the panel's 4 s polls; the notification dedupe assertion drives
      // the same status transitions a real agent would.
      (
        window as unknown as {
          __CODEDON_E2E_SET_TERMINAL_STATUS__?: (
            sessionId: string,
            patch: Record<string, unknown>,
          ) => void;
        }
      ).__CODEDON_E2E_SET_TERMINAL_STATUS__ = (sessionId, patch) => {
        const session = terminalSessions.get(sessionId);
        if (session !== undefined) Object.assign(session, patch);
      };
      if (terminalFixtures.layout !== null) {
        try {
          window.localStorage.setItem(
            "codedon:terminal-layout/v1",
            terminalFixtures.layout as string,
          );
        } catch {
          // storage unavailable: the restore prompt is simply not offered.
        }
      }
      // Phase B8.2 follow-up: the durable adapter-install job. The bridge answers a queued job from
      // `agent_adapter_install`, then `job_get` reports it running once and settled after that; the
      // adapter rows flip to installed on the settling poll. This is the same job contract the B3
      // fixtures project, so the panel's poll path is the product's path.
      let adapterInstallJobId: string | null = null;
      let adapterInstallPolls = 0;
      const adapterInstallJob = (): Record<string, unknown> => {
        const settled = adapterInstallPolls >= 2;
        const row = {
          ...b3Fixtures.jobs[0],
          id: adapterInstallJobId ?? "job-0192f3c4a5b67c8d9e0fa1b2c3d4e5fc",
          kind: "adapter_install",
          label: "install codex-acp",
          phase: settled ? "succeeded" : adapterInstallPolls >= 1 ? "running" : "queued",
          argv: [
            "npm.cmd",
            "install",
            "--prefix",
            "C:/work/proj/tools/acp",
            "--no-audit",
            "--no-fund",
            "--save-exact",
            "@zed-industries/codex-acp@0.16.0",
          ],
          created_at: "2026-12-03T11:41:42.123Z",
          ...(adapterInstallPolls >= 1 ? { started_at: "2026-12-03T11:41:42.123Z" } : {}),
          ...(settled
            ? {
                finished_at: "2026-12-03T11:41:46.123Z",
                duration_ms: 4000,
                exit_code: 0,
                result: { exit_code: 0 },
                retryable: false,
              }
            : {}),
          log: {
            path: "C:/data/logs/jobs/adapter-install.log",
            bytes: settled ? 512 : 128,
            truncated: false,
          },
        };
        if (settled) {
          const codex = agentAdaptersFixture.adapters.find((row) => row.id === "codex-acp");
          if (codex !== undefined) {
            codex.installed = true;
            codex.path = "C:/work/proj/tools/acp/node_modules/.bin/codex-acp.cmd";
            codex.version = "0.16.0";
          }
        }
        return row;
      };
      // Schema revision 44: the job-based code-lens Debug flow. `lsp_debug_lens_start` returns a
      // running `debug_lens` job immediately; the status route stays `pending` for two polls and
      // then reports the real DAP session, or `cancelled` once the UI's Cancel hit `job_cancel`. The
      // job row follows the same transitions, so the banner's phase + Cancel path is the product's.
      let debugLensJobId: string | null = null;
      let debugLensPolls = 0;
      let debugLensCancelled = false;
      let debugLensStarted = false;
      const debugLensPlanFixture = {
        command: "rust-analyzer.debugSingle",
        label: "test reads_markdown",
        build_argv: [
          "cargo",
          "test",
          "--package",
          "fixture",
          "--lib",
          "--no-run",
          "--message-format=json",
          "--",
          "reads_markdown",
          "--exact",
        ],
        executable_args: ["reads_markdown", "--exact"],
        wants_test: true,
        cwd: "C:/work/proj",
        env_names: [],
        adapter: "codelldb",
      };
      const debugLensJobRow = (): Record<string, unknown> => {
        const settled = debugLensCancelled || debugLensStarted;
        return {
          ...b3Fixtures.jobs[0],
          id: debugLensJobId ?? "job-0192f3c4a5b67c8d9e0fa1b2c3d4e5fe",
          kind: "debug_lens",
          label: "test reads_markdown",
          phase: debugLensCancelled ? "cancelled" : debugLensStarted ? "succeeded" : "running",
          cancel_requested: debugLensCancelled,
          argv: debugLensPlanFixture.build_argv,
          cwd: "workspace:test",
          env_names: [],
          created_at: "2026-12-03T12:00:00.000Z",
          started_at: "2026-12-03T12:00:00.100Z",
          ...(settled
            ? {
                finished_at: "2026-12-03T12:00:02.000Z",
                duration_ms: 1900,
                exit_code: debugLensCancelled ? null : 0,
                result: { exit_code: debugLensCancelled ? null : 0 },
                retryable: !debugLensCancelled,
                retry_refusal: debugLensCancelled ? "the job was cancelled" : undefined,
              }
            : {}),
          log: {
            path: "C:/data/logs/jobs/debug-lens.log",
            bytes: 2048,
            truncated: false,
          },
        };
      };
      const debugLensSession = (): Record<string, unknown> => ({
        id: "dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
        adapter: "codelldb",
        adapter_label: "CodeLLDB",
        state: "initializing",
        program: "C:/work/proj/target/debug/deps/fixture-abc123.exe",
      });
      const debugLensStatus = (id: string | null): Record<string, unknown> => {
        const job = id ?? debugLensJobId;
        if (debugLensCancelled) {
          return {
            job,
            plan: debugLensPlanFixture,
            outcome: {
              state: "cancelled",
              message: "the debug build was cancelled; no debug session was started",
            },
          };
        }
        if (debugLensPolls < 4) {
          return { job, plan: debugLensPlanFixture, outcome: { state: "pending" } };
        }
        debugLensStarted = true;
        return {
          job,
          plan: debugLensPlanFixture,
          outcome: { state: "started", session: debugLensSession() },
        };
      };
      // Phase B5: the tool cards the consent commands mutate (a grant survives a reload, like the
      // engine's Tier-0 row does).
      const b5Tools = {
        ...b5Fixtures.tools,
        tools: b5Fixtures.tools.tools.map((tool) => ({ ...tool, consent_granted: false })),
      };
      // Phase B8.5 follow-up: the LSP config rows the config commands mutate (a change survives a
      // reload in the real product because the engine persists it; here it survives the dialog).
      const lspConfigState = JSON.parse(JSON.stringify(b8Fixtures.config)) as {
        servers: Array<Record<string, unknown>>;
        max_servers_total: number;
        max_servers_per_root: number;
        workspace?: { path: string; present: boolean };
      };
      (window as unknown as { __CODEDON_E2E_SAVE_MODE__: string }).__CODEDON_E2E_SAVE_MODE__ =
        saveModeFixture;
      // The keybinding editor is interactive: a rebind recorded in Settings → Keys must be the
      // snapshot the renderer's dispatcher matches on the next keypress. The bridge therefore keeps
      // a mutable resolved keymap instead of answering every call with the static fixture.
      let keymapState = JSON.parse(JSON.stringify(b6Fixtures.keymap)) as typeof b6Fixtures.keymap;
      // The settings snapshot is mutable so the Settings switch and the minimap command show their
      // effect live (settings_set applies the dotted id and returns the same record the shell keeps).
      const settingsState = JSON.parse(
        JSON.stringify(b6Fixtures.settings),
      ) as typeof b6Fixtures.settings;
      const applySetting = (id: string, value: unknown): void => {
        const segments = id.split(".");
        let current: Record<string, unknown> = settingsState.effective as unknown as Record<
          string,
          unknown
        >;
        for (const segment of segments.slice(0, -1)) {
          const next = current[segment];
          if (typeof next !== "object" || next === null) {
            current[segment] = {};
          }
          current = current[segment] as Record<string, unknown>;
        }
        current[segments[segments.length - 1]!] = value;
        settingsState.provenance[id] = {
          source: "user",
          path: settingsState.files[0]?.path ?? "settings.json",
        };
      };
      const KEYMAP_DEPTH: Record<string, number> = {
        global: 0,
        workspace: 1,
        panel: 2,
        search: 3,
        editor: 4,
        terminal: 5,
        dialog: 6,
      };
      const keymapDisplay = (sequence: string): string =>
        sequence
          .split(" ")
          .map((stroke) =>
            stroke
              .split("+")
              .map((part) => (part === "Mod" ? "Ctrl" : part))
              .join("+"),
          )
          .join(" ");
      const keymapAccelerator = (sequence: string): string =>
        sequence
          .split("+")
          .map((part) => (part === "Mod" ? "CmdOrCtrl" : part))
          .join("+");
      /** Expand `Mod` to the real platform modifier (the same rule the renderer matcher applies). */
      const keymapResolveMod = (sequence: string): string => {
        const real = keymapState.platform === "macos" ? "Meta" : "Ctrl";
        return sequence
          .split(" ")
          .map((stroke) =>
            stroke
              .split("+")
              .map((part) => (part === "Mod" ? real : part))
              .join("+"),
          )
          .join(" ");
      };
      /** Re-derive the menu accelerators, conflicts and problems from the current binding list. */
      const recomputeKeymap = (): void => {
        const accelerators: Record<string, string> = {};
        for (const binding of keymapState.bindings) {
          if (binding.context !== "global" || binding.sequence.includes(" ")) {
            continue;
          }
          if (!(binding.command in accelerators)) {
            accelerators[binding.command] = keymapAccelerator(binding.sequence);
          }
        }
        keymapState.menu_accelerators = accelerators;
        const claimed = new Map<string, string[]>();
        for (const binding of keymapState.bindings) {
          // Compare on the resolved platform modifier: the recorded user chord is `Ctrl+...` while
          // the cross-platform default says `Mod+...`; on Windows both run on the same keypress.
          const key = `${binding.context}|${keymapResolveMod(binding.sequence)}`;
          const commands = claimed.get(key) ?? [];
          commands.push(binding.command);
          claimed.set(key, commands);
        }
        const conflicts: Array<{
          sequence: string;
          context: string;
          commands: string[];
          winner: string;
          severity: "error";
        }> = [];
        const problems: Array<{
          code: string;
          severity: "error";
          message: string;
          binding: string;
        }> = [];
        for (const [key, commands] of claimed) {
          if (commands.length < 2) {
            continue;
          }
          const [context, sequence] = key.split("|") as [string, string];
          const winner = commands[commands.length - 1]!;
          conflicts.push({
            sequence,
            context: context as (typeof keymapState.bindings)[number]["context"],
            commands,
            winner,
            severity: "error",
          });
          problems.push({
            code: "conflict",
            severity: "error",
            message: `${sequence} is bound to ${commands.join(", ")} in the ${context} context; ${winner} wins`,
            binding: sequence,
          });
        }
        keymapState.conflicts = conflicts as typeof keymapState.conflicts;
        keymapState.problems = problems;
      };
      recomputeKeymap();
      const eventListeners = new Set<(frame: unknown) => void>();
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
            // Schema revision 25: the engine detail probe and the offline Help catalog.
            case "engine_info":
              return engineInfoFixture;
            case "help_index": {
              const query =
                typeof (args as { query?: unknown } | undefined)?.query === "string"
                  ? ((args as { query: string }).query ?? "").trim()
                  : "";
              const terms = query.toLowerCase().split(/\s+/).filter(Boolean);
              const topics =
                terms.length === 0
                  ? helpTopicsFixture
                  : helpTopicsFixture.filter((topic) =>
                      terms.every((term) =>
                        `${topic.title} ${topic.summary} ${topic.tags.join(" ")}`
                          .toLowerCase()
                          .includes(term),
                      ),
                    );
              return {
                ok: true,
                ...(query === "" ? {} : { query }),
                count: topics.length,
                topics,
              };
            }
            case "help_topic": {
              const id = (args as { id?: string } | undefined)?.id ?? "keyboard";
              const topic = helpTopicsFixture.find((row) => row.id === id) ?? helpTopicsFixture[0]!;
              if (topic.id === "terminal") {
                return helpTerminalFixture;
              }
              return {
                ok: true,
                topic,
                body: `# ${topic.title}\n\n${topic.summary}\n`,
                source: `docs/help/${topic.id}.md`,
              };
            }
            case "workspace_list":
              return b6Fixtures.emptyWorkspaces ? { workspaces: [] } : workspaceFixture;
            case "workspace_open":
              return {
                workspace: workspaceFixture.workspaces[0],
                opened_at: "2026-12-02T11:41:42.123Z",
              };
            case "workspace_create": {
              const request = (
                args as { request?: { path?: string; name?: string; trust?: boolean } }
              )?.request;
              return {
                workspace: {
                  ...workspaceFixture.workspaces[0],
                  id: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5a1",
                  name: request?.name ?? "sample",
                  root: { path: request?.path ?? "C:/work/sample" },
                  trusted: request?.trust ?? false,
                },
              };
            }
            case "dialog_pick_folder":
              return "C:/work/sample-project";
            case "files_read": {
              const query =
                (args as { query?: { workspace?: string; path?: string; max_bytes?: number } })
                  ?.query ?? {};
              const path = query.path ?? "README.md";
              const content = dapFixtures.sourceContent;
              return {
                workspace: query.workspace ?? workspaceFixture.workspaces[0]!.id,
                entry: {
                  path,
                  kind: "file",
                  meta: { size: content.length },
                },
                content,
                truncated: query.max_bytes !== undefined && content.length > query.max_bytes,
              };
            }
            case "files_list": {
              const record =
                typeof args === "object" && args !== null && !isRaw
                  ? (args as { query?: { path?: string } })
                  : {};
              if (record.query?.path === ".agents/skills") {
                return {
                  workspace: workspaceFixture.workspaces[0]!.id,
                  path: ".agents/skills",
                  entries: [],
                  truncated: false,
                };
              }
              return record.query?.path === "src" ? srcFixture : rootFixture;
            }
            // ── phase B8.3/B8.4: the Explorer's mutations, replace and find ────────────────
            case "files_find": {
              const query = (args as { query?: { q?: string } })?.query?.q?.toLowerCase() ?? "";
              return {
                hits: b8Fixtures.findHits.filter(
                  (hit) =>
                    hit.path.toLowerCase().includes(query) ||
                    hit.name.toLowerCase().includes(query),
                ),
                truncated: false,
              };
            }
            case "files_mkdir": {
              const request = (args as { request?: { path?: string } })?.request;
              return {
                entry: {
                  path: request?.path ?? "new",
                  kind: "directory",
                  meta: { size: 0 },
                },
              };
            }
            case "files_delete": {
              const request = (args as { request?: { path?: string } })?.request;
              return { path: request?.path ?? "deleted", kind: "file" };
            }
            case "files_rename": {
              const request = (args as { request?: { to?: string } })?.request;
              return {
                from: "README.md",
                to: request?.to ?? "renamed.md",
                entry: { path: request?.to ?? "renamed.md", kind: "file", meta: { size: 0 } },
              };
            }
            case "files_rename_batch": {
              const request = (
                args as {
                  request?: {
                    dir?: string;
                    items?: Array<{ from: string; to: string }>;
                    dry_run?: boolean;
                  };
                }
              )?.request;
              const dry = request?.dry_run !== false;
              const rows = (request?.items ?? []).map((item) => ({
                from: item.from,
                to: item.to,
                status: dry ? "ok" : "renamed",
              }));
              return {
                dir: request?.dir ?? "",
                rows,
                renamable: rows.length,
                errors: 0,
                dry_run: dry,
                applied: !dry,
              };
            }
            case "files_replace": {
              const request = (
                args as {
                  request?: { dry_run?: boolean; find?: string; replace?: string };
                }
              )?.request;
              const dry = request?.dry_run !== false;
              return {
                files: [
                  {
                    path: "src/main.rs",
                    matches: 2,
                    changed: true,
                    digest_before: "a".repeat(64),
                    ...(dry ? {} : { digest_after: "b".repeat(64) }),
                    preview: [{ line: 3, column: 5, text: "fn main() { hello(); }" }],
                  },
                ],
                skipped: [{ path: "assets/logo.png", reason: "binary" }],
                total_matches: 2,
                files_changed: 1,
                dry_run: dry,
                truncated: false,
              };
            }
            // ── phase B8.4/B8.5: index search and the LSP depth verbs ─────────────────────
            case "search_content":
              return b8Fixtures.content;
            case "lsp_servers":
              return b8Fixtures.servers;
            case "lsp_request": {
              const request = (args as { request?: { method?: string; new_name?: string } })
                ?.request;
              switch (request?.method) {
                case "hover":
                  return {
                    result: {
                      contents: { kind: "markdown", value: "fn main() -> ()\n\nRuns the program." },
                    },
                    cancelled: false,
                    duration_ms: 3,
                  };
                case "completion":
                  return {
                    result: {
                      items: [
                        { label: "main", kind: 3, detail: "fn()", insertText: "main" },
                        { label: "map", kind: 3, detail: "fn()", insertText: "map" },
                      ],
                    },
                    cancelled: false,
                    duration_ms: 2,
                  };
                case "definition":
                  return {
                    result: {
                      uri: "file:///C:/work/proj/src/lib.rs",
                      range: {
                        start: { line: 2, character: 0 },
                        end: { line: 2, character: 5 },
                      },
                    },
                    cancelled: false,
                    duration_ms: 2,
                  };
                case "references":
                  return {
                    result: [
                      {
                        uri: "file:///C:/work/proj/src/main.rs",
                        range: {
                          start: { line: 2, character: 4 },
                          end: { line: 2, character: 8 },
                        },
                      },
                      {
                        uri: "file:///C:/work/proj/src/lib.rs",
                        range: {
                          start: { line: 7, character: 0 },
                          end: { line: 7, character: 4 },
                        },
                      },
                    ],
                    cancelled: false,
                    duration_ms: 2,
                  };
                case "documentSymbol":
                  return {
                    result: [
                      {
                        name: "main",
                        kind: 12,
                        selectionRange: { start: { line: 2, character: 3 } },
                        children: [
                          {
                            name: "greet",
                            kind: 12,
                            selectionRange: { start: { line: 8, character: 3 } },
                          },
                        ],
                      },
                    ],
                    cancelled: false,
                    duration_ms: 2,
                  };
                case "codeAction":
                  return {
                    result: [
                      { title: "Add missing import", kind: "quickfix", edit: { changes: {} } },
                      { title: "Extract function", kind: "refactor", edit: { changes: {} } },
                    ],
                    cancelled: false,
                    duration_ms: 2,
                  };
                case "formatting":
                  return { result: [], cancelled: false, duration_ms: 2 };
                case "signature":
                  return {
                    result: {
                      signatures: [
                        {
                          label: "greet(name: string, excited: bool) -> string",
                          documentation: "Build a greeting.",
                          parameters: [{ label: "name: string" }, { label: "excited: bool" }],
                        },
                        {
                          label: "greet(name: string) -> string",
                          parameters: [{ label: "name: string" }],
                        },
                      ],
                      activeSignature: 0,
                      activeParameter: 1,
                    },
                    cancelled: false,
                    duration_ms: 2,
                  };
                case "signatureTriggers":
                  // Schema revision 26: the engine capability probe the editor reads on open.
                  return {
                    result: { supported: true, triggerCharacters: ["(", ","] },
                    cancelled: false,
                    duration_ms: 0,
                  };
                default:
                  return { result: null, cancelled: false, duration_ms: 1 };
              }
            }
            // ── phase B8.5 follow-up: LSP depth overlays and config ─────────────────────
            case "lsp_workspace_symbols":
              return b8Fixtures.symbols;
            case "lsp_inlay_hints":
              return b8Fixtures.inlayHints;
            case "lsp_semantic_tokens":
              return b8Fixtures.semanticTokens;
            case "lsp_code_lenses":
              return b8Fixtures.codeLenses;
            case "lsp_pull_diagnostics": {
              const request = (args as { request?: { version?: number; path?: string } })?.request;
              return {
                supported: true,
                document_version: request?.version ?? 1,
                result_id: "result-1",
                diagnostics: b8Fixtures.pullDiagnostics.map((diagnostic) => ({
                  range: {
                    start: { line: diagnostic.line, character: diagnostic.character },
                    end: { line: diagnostic.endLine, character: diagnostic.endCharacter },
                  },
                  ...(diagnostic.severity === undefined ? {} : { severity: diagnostic.severity }),
                  ...(diagnostic.source === undefined ? {} : { source: diagnostic.source }),
                  ...(diagnostic.code === undefined ? {} : { code: diagnostic.code }),
                  message: diagnostic.message,
                })),
                truncated: false,
                unchanged: false,
              };
            }
            case "lsp_execute_command": {
              const request = (
                args as {
                  request?: { command?: string; arguments?: unknown[]; confirm?: string };
                }
              )?.request;
              const command = request?.command ?? "";
              // Code-lens debug/update round: the engine's three confirmation tokens. A debug lens
              // builds and starts a DAP session; the update lens is the same command as a run but
              // carries rust-analyzer's update environment (the only machine-readable marker).
              const runnableArgument = request?.arguments?.[0] as
                { args?: { environment?: Record<string, string> } } | undefined;
              const environment = runnableArgument?.args?.environment ?? {};
              const isUpdate =
                command === "rust-analyzer.runSingle" &&
                ["UPDATE_EXPECT", "INSTA_UPDATE", "SNAPSHOTS"].some((name) => name in environment);
              const isDebug = command === "rust-analyzer.debugSingle";
              const requiredToken = isDebug ? "debug" : isUpdate ? "update-test" : "run";
              const mutating =
                isDebug ||
                isUpdate ||
                command.includes("rename") ||
                command.includes("apply") ||
                command.includes("run");
              if (mutating && request?.confirm !== requiredToken) {
                throw {
                  ok: false,
                  code: "lsp_confirmation_required",
                  message: `the command \`${command}\` mutates source; confirm it before running`,
                  retryable: false,
                  details: { command },
                };
              }
              if (isDebug) {
                return {
                  command,
                  mutating: true,
                  result: {
                    codedon: {
                      kind: "debug",
                      adapter: "codelldb",
                      argv: [
                        "cargo",
                        "test",
                        "--package",
                        "fixture",
                        "--lib",
                        "--no-run",
                        "--message-format=json",
                        "--",
                        "reads_markdown",
                        "--exact",
                      ],
                      launch: {
                        program: "C:/Users/Dev/project/target/debug/deps/fixture-abc123.exe",
                        args: ["reads_markdown", "--exact"],
                        cwd: "C:/Users/Dev/project",
                      },
                      session: {
                        id: "dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
                        adapter: "codelldb",
                        adapter_label: "CodeLLDB",
                        state: "initializing",
                        program: "C:/Users/Dev/project/target/debug/deps/fixture-abc123.exe",
                      },
                    },
                  },
                };
              }
              if (isUpdate) {
                return {
                  command,
                  mutating: true,
                  result: {
                    codedon: {
                      kind: "job",
                      update_test: true,
                      argv: [
                        "cargo",
                        "test",
                        "--package",
                        "fixture",
                        "--lib",
                        "--",
                        "reads_markdown",
                        "--exact",
                      ],
                      job: {
                        ...b3Fixtures.jobs[0],
                        id: "job-0192f3c4a5b67c8d9e0fa1b2c3d4e5fd",
                        kind: "lsp_update_test",
                        label: "test reads_markdown + Update Tests (Expect)",
                        phase: "running",
                        argv: [
                          "cargo",
                          "test",
                          "--package",
                          "fixture",
                          "--lib",
                          "--",
                          "reads_markdown",
                          "--exact",
                        ],
                        env_names: ["RUSTC_TOOLCHAIN", "UPDATE_EXPECT"],
                      },
                    },
                  },
                };
              }
              if (command.includes("rename")) {
                return {
                  command,
                  mutating: true,
                  result: { changes: {} },
                  plan: b8Fixtures.formatPlan,
                };
              }
              return {
                command,
                mutating,
                result: { locations: [], arguments: request?.arguments ?? [] },
              };
            }
            // Schema revision 44: the job-based code-lens Debug flow (start → poll → session/cancel).
            case "lsp_debug_lens_start": {
              const request = (args as { request?: { confirm?: string } })?.request;
              if (request?.confirm !== "debug") {
                throw {
                  ok: false,
                  code: "lsp_confirmation_required",
                  message: "the debug lens builds project code; confirm it before running",
                  retryable: false,
                  details: { command: "rust-analyzer.debugSingle" },
                };
              }
              debugLensPolls = 0;
              debugLensCancelled = false;
              debugLensStarted = false;
              debugLensJobId = "job-0192f3c4a5b67c8d9e0fa1b2c3d4e5fe";
              return { job: debugLensJobRow(), plan: debugLensPlanFixture };
            }
            case "lsp_debug_lens_status": {
              debugLensPolls += 1;
              return debugLensStatus((args as { id?: string } | undefined)?.id ?? null);
            }
            case "lsp_config":
              return lspConfigState;
            case "lsp_config_set": {
              const request = (
                args as {
                  request?: {
                    scope?: string;
                    servers?: Array<{
                      id: string;
                      enabled?: boolean;
                      path?: string;
                      args?: string[];
                      initialization_options?: unknown;
                    }>;
                  };
                }
              )?.request;
              const layer = request?.scope === "workspace" ? "workspace" : "user";
              for (const change of request?.servers ?? []) {
                const row = lspConfigState.servers.find((server) => server.id === change.id);
                if (row === undefined) {
                  continue;
                }
                if (change.enabled !== undefined) {
                  row.enabled = change.enabled;
                  row.state = change.enabled ? "ready" : "disabled";
                  row.source = layer;
                }
                if (change.path !== undefined) {
                  row.path = change.path;
                  row.source = layer;
                }
                if (change.args !== undefined) {
                  row.args = change.args;
                  row.source = layer;
                }
                if (change.initialization_options !== undefined) {
                  if (change.initialization_options === null) {
                    delete row.initialization_options;
                  } else {
                    row.initialization_options = change.initialization_options;
                  }
                  row.source = layer;
                }
              }
              if (layer === "workspace") {
                lspConfigState.workspace = { path: ".codedon/lsp.json", present: true };
              }
              return lspConfigState;
            }
            case "lsp_config_import": {
              const request = (args as { request?: { config?: Record<string, unknown> } })?.request;
              const imported = Object.keys(
                ((request?.config as { lsp?: { servers?: Record<string, unknown> } })?.lsp
                  ?.servers ?? {}) as Record<string, unknown>,
              );
              return {
                imported: imported.length === 0 ? ["rust-analyzer"] : imported,
                skipped: [{ id: "old-unknown-server", reason: "unknown_server" }],
                config: lspConfigState,
              };
            }
            case "lsp_config_detect":
              return b8Fixtures.servers;
            case "lsp_did_open":
            case "lsp_did_change":
            case "lsp_did_close":
              return null;
            case "lsp_edit_preview": {
              const request = (args as { request?: { action?: string; new_name?: string } })
                ?.request;
              if (request?.action === "inlay_hint") {
                if (!b8Fixtures.inlayHintEdits) {
                  // A display-only hint: the engine refuses, naming the reason.
                  throw {
                    ok: false,
                    code: "lsp_edit_target_refused",
                    message: "the inlay hint has no text edits to accept",
                    retryable: false,
                    details: { reason: "inlay_hint_without_edit" },
                  };
                }
                return {
                  ...b8Fixtures.formatPlan,
                  plan_id: "plan_0192f3c4-a5b6-7c8d-9e0f-a1b2c3d4e5f7",
                  title: "Accept inlay hint",
                };
              }
              const title =
                request?.action === "rename"
                  ? `Rename to \`${request.new_name ?? "renamed"}\``
                  : request?.action === "code_action"
                    ? "Add missing import"
                    : "Format document";
              return {
                ...b8Fixtures.formatPlan,
                title,
                ...(request?.action === "code_action" ? { refused: [] } : {}),
              };
            }
            case "lsp_edit_apply":
              return { applied: ["README.md"], unchanged: [] };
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
                commit: "a9ab05f",
              };
            case "engine_restart":
              return statusFixture;
            // ── scaffold step 10: the agent panel, receipts and the MCP card ─────────────
            case "agent_sessions":
              return { sessions: [agentSessionFixture], limit: 4 };
            case "egress_status":
              return {
                mode: egressMode,
                entries: egressEntries.slice(-50),
                limitations: ["offline mode gates engine-mediated egress only"],
              };
            case "egress_set_mode": {
              const request =
                typeof args === "object" && args !== null && !isRaw
                  ? (args as { request?: { offline?: boolean } }).request
                  : undefined;
              egressMode = request?.offline === true ? "offline" : "online";
              egressEntries.push({
                seq: egressEntries.length + 1,
                at: "2026-12-02T11:41:42.000Z",
                operation: "mode.set",
                decision: "allowed",
                mode: egressMode,
              });
              return { mode: egressMode, entries: egressEntries.slice(-50), limitations: [] };
            }
            case "egress_ledger":
              return { entries: egressEntries.slice(-100), retained: egressEntries.length };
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
                    models: ["fast", "smart"],
                    default_model: "fast",
                    reasoning_efforts: ["low", "high"],
                    default_reasoning_effort: "low",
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
            case "agent_plan":
              return planFixture === null ? {} : { plan: structuredClone(planFixture) };
            case "agent_plan_write": {
              const request =
                typeof args === "object" && args !== null && !isRaw
                  ? (
                      args as {
                        request?: {
                          title?: string;
                          steps?: Array<{ id?: string; text: string }>;
                          expected_revision?: number;
                        };
                      }
                    ).request
                  : undefined;
              const previous =
                planFixture === null
                  ? undefined
                  : (planFixture as { revision?: number; created_at?: string }).revision;
              planFixture = {
                session: "sess-01a237e5eb7f74ed94e921b02117af38",
                revision: (previous ?? 0) + 1,
                title: request?.title ?? "Plan",
                steps: (request?.steps ?? []).map((step, index) => ({
                  id: step.id ?? `step-${index + 1}`,
                  text: step.text,
                })),
                state: "draft",
                created_at:
                  (planFixture as { created_at?: string } | null)?.created_at ??
                  "2026-12-02T11:41:42.000Z",
                updated_at: "2026-12-02T11:41:43.000Z",
              };
              return { plan: structuredClone(planFixture) };
            }
            case "agent_plan_approve":
              if (planFixture !== null) {
                planFixture = {
                  ...planFixture,
                  state: "approved",
                  updated_at: "2026-12-02T11:41:44.000Z",
                  approved_at: "2026-12-02T11:41:44.000Z",
                };
              }
              return { plan: structuredClone(planFixture) };
            case "agent_plan_start":
              if (planFixture !== null) {
                planFixture = {
                  ...planFixture,
                  state: "started",
                  updated_at: "2026-12-02T11:41:45.000Z",
                  started_at: "2026-12-02T11:41:45.000Z",
                  turn_id: "turn-plan-1",
                };
              }
              return {
                plan: structuredClone(planFixture),
                prompt: {
                  turn_id: "turn-plan-1",
                  deduplicated: false,
                  unsent: 0,
                },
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
                  {
                    seq: 3,
                    ts: "2026-12-02T11:41:44.000Z",
                    kind: "update",
                    payload: {
                      sessionId: "acp-1",
                      update: {
                        sessionUpdate: "usage_update",
                        used: 12288,
                        size: 200000,
                        cost: { amount: 0.42, currency: "USD" },
                      },
                    },
                  },
                  {
                    seq: 4,
                    ts: "2026-12-02T11:41:42.000Z",
                    kind: "turn",
                    payload: {
                      turn_id: "turn-2",
                      started_at: "2026-12-02T11:41:42.000Z",
                      prompt_sha256: "c".repeat(64),
                    },
                  },
                  {
                    seq: 5,
                    ts: "2026-12-02T11:42:10.000Z",
                    kind: "turn",
                    payload: {
                      turn_id: "turn-2",
                      stop_reason: "end_turn",
                      ended_at: "2026-12-02T11:42:10.000Z",
                    },
                  },
                ],
                meta: {
                  dropped: 0,
                  emitted: 5,
                  first_seq: 1,
                  last_seq: 5,
                  count: 5,
                  gap: false,
                },
              };
            case "attention_list":
              return { items: [] };
            case "attention_dismiss":
              return { id: String((args as { id?: unknown }).id ?? "unknown"), dismissed: true };
            case "agent_policy_replay":
              return {
                policy: "read-only",
                items: [
                  {
                    tool_call_id: "tc-1",
                    title: "Edit src/lib.rs",
                    tool_kind: "edit",
                    category: "write",
                    inside_cwd: true,
                    observed_decision: "allow_once",
                    proposed_route: "deny",
                    reason:
                      "the read-only policy denies writes, execution, network and other tools",
                  },
                ],
                note: "dry-run only: no permission is granted, remembered or written",
              };
            case "agent_checkpoint_preview":
              return {
                available: true,
                files: [
                  {
                    path: "src/lib.rs",
                    status: "modified",
                    insertions: 3,
                    deletions: 1,
                  },
                ],
                created: [],
                truncated: false,
                skipped: 0,
                note: "bounded pre-turn checkpoint; 0 file(s) skipped, created files are kept on undo",
              };
            case "agent_checkpoint_undo":
              return {
                restored: ["src/lib.rs"],
                created_kept: [],
                removed: [],
                skipped: 0,
                note: "restored the pre-turn files; files created during the turn were kept",
              };
            case "agent_turn_evidence":
              return {
                evidence: {
                  session: "sess-01a237e5eb7f74ed94e921b02117af38",
                  harness: "claude-code",
                  adapter_version: "claude-code-acp@0.16.2",
                  policy: "workspace-write",
                  tier: "t1",
                  turn_id: "turn-2",
                  started_at: "2026-12-02T11:41:42.000Z",
                  ended_at: "2026-12-02T11:42:10.000Z",
                  stop_reason: "end_turn",
                  status: "passed",
                  prompt_sha256: "c".repeat(64),
                  transcript_path:
                    "C:/data/transcripts/sess-01a237e5eb7f74ed94e921b02117af38.jsonl",
                  transcript_lines: 9,
                  transcript_sha256: "d".repeat(64),
                  tool_calls: [
                    {
                      id: "tc-1",
                      kind: "edit",
                      title: "Edit src/lib.rs",
                      status: "completed",
                      locations: ["src/lib.rs"],
                      raw_input_sha256:
                        "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee",
                      permission: {
                        request_id: "pm-4",
                        decision: "allow_once",
                        policy_sha256: "a".repeat(64),
                        nonce: "b".repeat(32),
                      },
                    },
                  ],
                  changed_paths: ["src/lib.rs"],
                  attribution: "heuristic",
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
            // Phase B8.8: the terminal-agent workflow layer.
            case "agent_presets":
              return agentPresetsFixture;
            case "agent_mcp_wiring":
              return agentMcpFixture;
            case "agent_config_write": {
              const request =
                typeof args === "object" && args !== null && !isRaw
                  ? (args as { request?: { preset?: string } }).request
                  : undefined;
              const preset = request?.preset ?? "claude";
              if (preset === "aider" || preset === "custom") {
                return {
                  preset,
                  scope: "snippet",
                  written: false,
                  merged: false,
                  unchanged: false,
                  content: '{\n  "mcpServers": {\n    "codedon": {}\n  }\n}',
                  format: "json",
                  note: "no documented MCP configuration; copy the generic snippet",
                };
              }
              return {
                preset,
                scope: "project",
                written: true,
                path: `C:/work/proj/${preset === "claude" ? ".mcp.json" : "opencode.json"}`,
                backup: `C:/work/proj/${preset === "claude" ? ".mcp.json" : "opencode.json"}.bak-20261202T120000Z`,
                merged: true,
                unchanged: false,
                content: '{\n  "mcpServers": {\n    "codedon": {}\n  }\n}',
                format: "json",
              };
            }
            case "agent_review":
              return agentReviewFixture;
            case "agent_review_hunks":
              return agentHunksFixture;
            case "agent_review_hunk_decision": {
              const request =
                typeof args === "object" && args !== null && !isRaw
                  ? (args as { request?: { decision?: string; path?: string; hunk_id?: string } })
                      .request
                  : undefined;
              return {
                workspace:
                  (workspaceFixture as { workspaces: { id: string }[] }).workspaces[0]?.id ?? "",
                path: request?.path ?? "src/lib.rs",
                hunk_id: request?.hunk_id ?? "a".repeat(40),
                decision: request?.decision ?? "stage",
                applied: true,
                already_staged: false,
                staged: request?.decision === "stage",
                target: request?.decision === "discard" ? "worktree" : "index",
                hunk: agentHunksFixture.files[0]!.hunks[0]!,
              };
            }
            case "agent_adapters":
              return agentAdaptersFixture;
            case "agent_adapter_install": {
              const request =
                typeof args === "object" && args !== null && !isRaw
                  ? (args as { request?: { adapter?: string } }).request
                  : undefined;
              const adapter = request?.adapter ?? "codex-acp";
              adapterInstallJobId = "job-0192f3c4a5b67c8d9e0fa1b2c3d4e5fc";
              adapterInstallPolls = 0;
              return {
                adapter,
                job: adapterInstallJob(),
                command: [
                  "npm.cmd",
                  "install",
                  "--prefix",
                  "C:/work/proj/tools/acp",
                  "--no-audit",
                  "--no-fund",
                  "--save-exact",
                  `@zed-industries/${adapter}@0.16.0`,
                ],
                install_dir: "C:/work/proj/tools/acp",
                npm: true,
                note: "the adapter is the agent vendor's package and runs with your privileges; the durable job's log is its stdout/stderr",
              };
            }
            case "agent_history":
              return agentHistoryFixture;
            case "agent_session_history":
              return {
                session: agentSession.id,
                events: [
                  {
                    seq: 1,
                    ts: "2026-12-02T11:41:42.000Z",
                    kind: "update",
                    payload: {
                      update: {
                        sessionUpdate: "agent_message_chunk",
                        content: { type: "text", text: "recorded turn" },
                      },
                    },
                  },
                ],
                truncated: false,
                live: true,
              };
            case "agent_session_resume":
              return { session: { ...agentSessionFixture, resume_mode: "load" } };
            case "agent_receipt_draft":
              return {
                draft: {
                  status: "draft",
                  verified: false,
                  command: "claude --resume",
                  cwd: "C:/work/proj",
                  exit_code: 0,
                  output_sha256: "c".repeat(64),
                  output_bytes: 42,
                  output_truncated: false,
                  note: "a terminal session's command, cwd, exit code and captured-output SHA-256 are facts; this draft is not a receipt and nothing verifies it",
                },
              };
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
                tools: 62,
                resources: 7,
                templates: 7,
                refusals: ["git_*: the job runner does not exist"],
              };
            case "mcp_verify":
              return {
                era: "modern",
                protocol_version: "2026-07-28",
                tools: 62,
                tool_digest: "fnv1a128:00000000000000000000000000000000",
                resources: 7,
                templates: 7,
                latency_ms: 42,
                instructions_version: "codedon-mcp/6",
              };
            // ── phase B5: tasks, tools, convert, scan, recipes ───────────────────────
            case "tasks_list":
              return b5Fixtures.tasks;
            case "task_run":
              return b5Fixtures.taskStart;
            case "tools_list":
              return b5Tools;
            case "tool_get": {
              const id =
                typeof args === "object" && args !== null && !isRaw
                  ? (args as { id?: string }).id
                  : undefined;
              return (
                b5Fixtures.tools.tools.find((tool) => tool.id === id) ?? b5Fixtures.tools.tools[0]
              );
            }
            case "tool_run": {
              const id =
                typeof args === "object" && args !== null && !isRaw
                  ? (args as { id?: string }).id
                  : undefined;
              const action =
                typeof args === "object" && args !== null && !isRaw
                  ? (args as { request?: { action?: string } }).request?.action
                  : undefined;
              return {
                tool: id ?? "rea",
                action: action ?? "install",
                job: { ...b5Fixtures.taskStart.job, kind: "tool_rea_install" },
                result: { install_dir: "C:/data/tools/rea", version: "6.9.0" },
              };
            }
            case "tool_consent": {
              const request =
                typeof args === "object" && args !== null && !isRaw
                  ? (args as { request?: { tool?: string; action?: string } }).request
                  : undefined;
              const granted = request?.action === "grant";
              for (const tool of b5Tools.tools) {
                if (tool.id === request?.tool) {
                  tool.consent_granted = granted;
                }
              }
              return {
                tool: request?.tool ?? "rea",
                granted,
                tier: "mutating",
              };
            }
            case "convert_capabilities":
              return b5Fixtures.convertCapabilities;
            case "convert":
              return b5Fixtures.convert;
            case "security_scan":
              return b5Fixtures.scan;
            case "recipes_list":
              return b5Fixtures.recipes;
            case "recipe_get":
              return b5Fixtures.recipeDetail;
            case "recipe_run":
              return b5Fixtures.recipeRun;
            // ── phase B6: settings, keymap, doctor, quick open ────────────────────────
            case "settings_get":
              return settingsState;
            case "settings_set": {
              const request = (args as { request?: { id?: string; value?: unknown } } | undefined)
                ?.request;
              if (request?.id !== undefined) {
                applySetting(request.id, request.value);
              }
              return settingsState;
            }
            case "settings_remove":
            case "settings_reset":
              return settingsState;
            case "settings_schema":
              return b6Fixtures.schema;
            case "settings_open_file":
              return { path: b6Fixtures.settingsFile };
            case "settings_import_old":
              return {
                migration: { migrated: false, skipped: "e2e fixture" },
                settings: settingsState,
              };
            case "keymap_get":
              return keymapState;
            case "keymap_set_binding": {
              const request = (
                args as {
                  request?: { command?: string; sequence?: string; context?: string };
                }
              )?.request;
              if (
                request?.command !== undefined &&
                request.sequence !== undefined &&
                request.context !== undefined
              ) {
                const context = request.context as (typeof keymapState.bindings)[number]["context"];
                const bindings = keymapState.bindings.filter(
                  (binding) =>
                    !(
                      binding.source === "user" &&
                      binding.command === request.command &&
                      binding.context === context
                    ),
                );
                bindings.push({
                  command: request.command,
                  sequence: request.sequence,
                  display: keymapDisplay(request.sequence),
                  accelerator: keymapAccelerator(request.sequence),
                  context,
                  source: "user",
                  group: 90,
                });
                keymapState = { ...keymapState, bindings };
                recomputeKeymap();
              }
              return keymapState;
            }
            case "keymap_remove_binding": {
              const request = (args as { request?: { command?: string } })?.request;
              keymapState = {
                ...keymapState,
                bindings: keymapState.bindings.filter(
                  (binding) => !(binding.command === request?.command && binding.source === "user"),
                ),
              };
              recomputeKeymap();
              return keymapState;
            }
            case "keymap_reset":
              keymapState = JSON.parse(JSON.stringify(b6Fixtures.keymap));
              recomputeKeymap();
              return keymapState;
            case "keymap_inspect": {
              const request = (args as { request?: { sequence?: string; contexts?: string[] } })
                ?.request;
              const sequence = request?.sequence ?? "";
              const contexts = request?.contexts ?? [];
              const matches: Array<{
                command: string;
                context: string;
                source: string;
                group: number;
                active: boolean;
              }> = [];
              let winner: string | undefined;
              let bestDepth = -1;
              let bestGroup = -1;
              for (const binding of keymapState.bindings) {
                if (keymapResolveMod(binding.sequence) !== keymapResolveMod(sequence)) {
                  continue;
                }
                const active =
                  binding.context === "global"
                    ? contexts.length > 0
                    : contexts.includes(binding.context);
                matches.push({
                  command: binding.command,
                  context: binding.context,
                  source: binding.source,
                  group: binding.group,
                  active,
                });
                if (active) {
                  const depth = KEYMAP_DEPTH[binding.context] ?? 0;
                  if (depth > bestDepth || (depth === bestDepth && binding.group >= bestGroup)) {
                    bestDepth = depth;
                    bestGroup = binding.group;
                    winner = binding.command;
                  }
                }
              }
              return {
                sequence,
                matches,
                ...(winner === undefined
                  ? {
                      reason: matches.length
                        ? "this chord is bound, but not in the current context"
                        : "no binding uses this chord",
                    }
                  : { winner }),
              };
            }
            case "keymap_open_file":
              return { path: b6Fixtures.keymapFile };
            case "keymap_import_old":
              return { imported: true, warnings: [] };
            case "update_status":
              return b6Fixtures.update;
            case "diagnostics_probe":
              return {
                writable: true,
                directory: "C:/Users/Dev/AppData/Local/codedon",
                detail: "wrote and removed a probe file",
              };
            case "recent_files":
              return b6Fixtures.recent;
            case "search_paths":
              return b6Fixtures.paths;
            case "search_symbols":
              return b6Fixtures.symbols;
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
            // ── phase B1b: extras indexes and the native repository scraper ─────────────
            case "library_extras":
              return libraryFixtures.extras;
            case "library_extra": {
              const id = (args as { id?: string } | undefined)?.id;
              const query =
                (args as { query?: { q?: string; offset?: number; limit?: number } } | undefined)
                  ?.query ?? {};
              if (id !== undefined && id !== "wiki") {
                // The fixture root carries wiki only: the other index is honestly unavailable.
                const missing = libraryFixtures.extras.extras[1];
                return {
                  extra: missing,
                  query: query.q ?? "",
                  total: 0,
                  returned: 0,
                  offset: 0,
                  limit: 200,
                  has_more: false,
                  rows: [],
                };
              }
              const q = (query.q ?? "").toLowerCase();
              const all = libraryFixtures.extra.rows.filter((row) =>
                q === ""
                  ? true
                  : Object.values(row.values).some((value) => value.toLowerCase().includes(q)),
              );
              const offset = query.offset ?? 0;
              const limit = query.limit ?? 200;
              const rows = all.slice(offset, offset + limit);
              return {
                ...libraryFixtures.extra,
                query: query.q ?? "",
                total: all.length,
                returned: rows.length,
                offset,
                limit,
                has_more: offset + rows.length < all.length,
                rows,
              };
            }
            case "repo_index_list":
              return { repos: repoIndexRepos, total: repoIndexRepos.length };
            case "repo_index_create": {
              const request =
                (args as { request?: { name?: string; root?: string; clone?: string } } | undefined)
                  ?.request ?? {};
              const repo = {
                ...repoIndexFixture.seedRepo,
                id: "ri-0192f3c4a5b67c8d9e0fa1b2c3d4e5f8",
                name: request.name ?? "new-index",
                source_kind: request.clone === undefined ? "workspace" : "clone",
                source: request.clone ?? request.root ?? "workspace:ws-demo",
                files: 0,
                directories: 0,
                bytes: 0,
                licence: undefined,
                created_at: "2026-12-03T11:00:00.000Z",
                updated_at: "2026-12-03T11:00:00.000Z",
              };
              repoIndexRepos = [repo, ...repoIndexRepos] as typeof repoIndexRepos;
              return {
                repo,
                query: "",
                total: 0,
                returned: 0,
                offset: 0,
                limit: 200,
                has_more: false,
                entries: [],
                truncated: false,
              };
            }
            case "repo_index_get": {
              const id = (args as { id?: string } | undefined)?.id;
              const query =
                (args as { query?: { q?: string; offset?: number; limit?: number } } | undefined)
                  ?.query ?? {};
              const repo = repoIndexRepos.find((row) => row.id === id) ?? repoIndexRepos[0];
              if (repo === undefined) {
                throw new Error("repo_index_get: no seeded repo index");
              }
              const q = (query.q ?? "").toLowerCase();
              const all =
                repo.id === repoIndexFixture.primaryId
                  ? repoIndexFixture.entries.filter(
                      (entry) =>
                        q === "" ||
                        entry.path.toLowerCase().includes(q) ||
                        (entry.language ?? "").toLowerCase().includes(q) ||
                        (entry.licence ?? "").toLowerCase().includes(q),
                    )
                  : [];
              const offset = query.offset ?? 0;
              const limit = query.limit ?? 200;
              const entries = all.slice(offset, offset + limit);
              return {
                repo,
                query: query.q ?? "",
                total: all.length,
                returned: entries.length,
                offset,
                limit,
                has_more: offset + entries.length < all.length,
                entries,
              };
            }
            case "repo_index_delete": {
              const id = (args as { id?: string } | undefined)?.id;
              repoIndexRepos = repoIndexRepos.filter((row) => row.id !== id);
              return { id, removed: [`repo-index:${id}`] };
            }
            // ── gap phase reposcrap: the native add → scan → extract → refresh pipeline ──
            case "reposcrap_list":
              return {
                books: reposcrapBooks,
                total: reposcrapBooks.length,
                watcher: reposcrapFixture.watcher,
              };
            case "reposcrap_add": {
              const request =
                (args as { request?: { url?: string; name?: string; depth?: number } } | undefined)
                  ?.request ?? {};
              const name = request.name ?? "demo";
              const book = {
                ...reposcrapFixture.bookAdded,
                name,
                url: request.url ?? "C:/work/demo",
                depth: request.depth ?? 1,
              };
              reposcrapBooks = [
                book as unknown as BridgeReposcrapBook,
                ...reposcrapBooks.filter((row) => row.name !== name),
              ];
              return { book, job: reposcrapJob("add") };
            }
            case "reposcrap_get": {
              const name = (args as { name?: string } | undefined)?.name ?? "";
              const book = reposcrapBook(name);
              return {
                book,
                candidates: book.status === "added" ? [] : reposcrapFixture.candidates,
                docs: book.status === "added" ? [] : reposcrapFixture.docs,
                ci: book.status === "added" ? [] : reposcrapFixture.ci,
                truncated: false,
              };
            }
            case "reposcrap_delete": {
              const name = (args as { name?: string } | undefined)?.name ?? "";
              reposcrapBooks = reposcrapBooks.filter((row) => row.name !== name);
              return {
                name,
                removed: [`scrapbook:${name}`, `clone:${name}`, `index:${name}`],
              };
            }
            case "reposcrap_scan": {
              const name = (args as { name?: string } | undefined)?.name ?? "";
              const book = reposcrapBook(name);
              book.status = "scanned";
              book.candidates = 3;
              return { book, job: reposcrapJob("scan") };
            }
            case "reposcrap_extract": {
              const name = (args as { name?: string } | undefined)?.name ?? "";
              const request =
                (args as { request?: { policy?: string; check?: boolean } } | undefined)?.request ??
                {};
              const book = reposcrapBook(name);
              book.status = "extracted";
              book.policy = request.policy ?? "permissive";
              book.candidates = 3;
              book.files = 41;
              book.bytes = 327_680;
              book.index_only = false;
              book.licence = "MIT";
              book.index = {
                ...(reposcrapFixture.bookExtracted.index as Record<string, unknown>),
                state: "ready",
                commit: book.commit,
                rows: 4_210,
                files: 12,
                candidates: 3,
                indexed_at: "2026-12-03T11:30:05.000Z",
              };
              if (request.check === true) {
                book.checked = { pass: 1, fail: 0, unverified: 2 };
              }
              return { book, job: reposcrapJob("extract") };
            }
            case "reposcrap_refresh": {
              const name = (args as { name?: string } | undefined)?.name ?? "";
              const request =
                (args as { request?: { dry_run?: boolean; report?: boolean } } | undefined)
                  ?.request ?? {};
              const book = reposcrapBook(name);
              if (reposcrapRefreshed) {
                return {
                  book,
                  dry_run: request.dry_run === true,
                  up_to_date: true,
                  plan: reposcrapPlan(true),
                  report_written: false,
                };
              }
              if (request.dry_run === true) {
                return {
                  book,
                  dry_run: true,
                  up_to_date: false,
                  plan: reposcrapPlan(false),
                  report_written: false,
                };
              }
              reposcrapRefreshed = true;
              book.commit = "fedcba9876543210fedcba9876543210fedcba98";
              book.previous_commit = reposcrapFixture.bookExtracted.commit;
              book.refreshed_at = "2026-12-03T12:30:00.000Z";
              book.refresh_count = Number(book.refresh_count ?? 0) + 1;
              book.update_available = false;
              book.last_check = {
                at: "2026-12-03T12:30:00.000Z",
                local_commit: "fedcba9876543210fedcba9876543210fedcba98",
                remote_commit: "fedcba9876543210fedcba9876543210fedcba98",
                up_to_date: true,
              };
              book.index = {
                ...(reposcrapFixture.bookExtracted.index as Record<string, unknown>),
                state: "ready",
                commit: "fedcba9876543210fedcba9876543210fedcba98",
                indexed_at: "2026-12-03T12:30:05.000Z",
              };
              return {
                book,
                dry_run: false,
                up_to_date: false,
                plan: reposcrapPlan(false),
                job: reposcrapJob("refresh"),
                report_written: request.report === true,
              };
            }
            case "reposcrap_reindex": {
              const name = (args as { name?: string } | undefined)?.name ?? "";
              const book = reposcrapBook(name);
              book.index = {
                ...(reposcrapFixture.bookExtracted.index as Record<string, unknown>),
                state: "ready",
                commit: book.commit,
                indexed_at: "2026-12-03T12:40:00.000Z",
              };
              book.index_corrupt = false;
              return { book, job: reposcrapJob("reindex") };
            }
            case "reposcrap_check": {
              const name = (args as { name?: string } | undefined)?.name ?? "";
              const book = reposcrapBook(name);
              const localCommit = String(book.commit ?? "");
              if (!reposcrapChecked) {
                reposcrapChecked = true;
                book.update_available = true;
                book.last_check = {
                  at: "2026-12-03T12:45:00.000Z",
                  local_commit: localCommit,
                  remote_commit: reposcrapRemoteCommit,
                  up_to_date: false,
                };
              } else {
                book.update_available = false;
                book.last_check = {
                  at: "2026-12-03T12:46:00.000Z",
                  local_commit: localCommit,
                  remote_commit: localCommit,
                  up_to_date: true,
                };
              }
              return {
                format: "reposcrap-check/1",
                book,
                update_available: book.update_available === true,
                local_commit: localCommit,
                remote_commit: book.update_available === true ? reposcrapRemoteCommit : localCommit,
                fetched: true,
                checked_at: "2026-12-03T12:45:00.000Z",
              };
            }
            case "reposcrap_watch": {
              const name = (args as { name?: string } | undefined)?.name ?? "";
              const request =
                (args as { request?: { auto_refresh?: boolean } } | undefined)?.request ?? {};
              const book = reposcrapBook(name);
              book.auto_refresh = request.auto_refresh === true;
              return book;
            }
            case "reposcrap_search": {
              const query =
                (args as { query?: { q?: string; ext?: string; mode?: string } } | undefined)
                  ?.query ?? {};
              const mode = query.mode ?? "fts";
              return {
                ...reposcrapFixture.search,
                query: query.q ?? "",
                mode,
                fts5: mode === "fts",
                ext:
                  query.ext === undefined
                    ? reposcrapFixture.search.ext
                    : query.ext.split(",").map((value) => value.trim()),
              };
            }
            case "reposcrap_context": {
              const id = (args as { id?: string } | undefined)?.id ?? "crate-grep";
              return { ...reposcrapFixture.context, id };
            }
            case "reposcrap_report": {
              const name = (args as { name?: string } | undefined)?.name ?? "ripgrep";
              const format = (args as { format?: string } | undefined)?.format ?? "md";
              if (format === "pdf") {
                return {
                  ...reposcrapFixture.report,
                  file_name: `${name}-REPORT.pdf`,
                  content_type: "application/pdf",
                  data_base64: "JVBERi0xLjcK",
                  bytes: 9,
                };
              }
              return { ...reposcrapFixture.report, file_name: `${name}-REPORT.md` };
            }
            // ── phase B3: jobs, checks, workflows, stages ────────────────────────────────
            case "jobs_list":
              return { jobs: b3Fixtures.jobs };
            case "job_get": {
              const id = (args as { id?: string } | undefined)?.id;
              // Gap phase reposcrap: every started scraper job settles successfully on the first
              // poll, so the panel's job watcher finishes deterministically.
              if (typeof id === "string" && id.startsWith("job-reposcrap-")) {
                return {
                  ...reposcrapJob(id.replace("job-reposcrap-", "")),
                  id,
                  phase: "succeeded",
                  started_at: "2026-12-03T12:00:00.000Z",
                  finished_at: "2026-12-03T12:00:01.000Z",
                  duration_ms: 1000,
                  exit_code: 0,
                  result: { native: true },
                };
              }
              if (id !== undefined && id === adapterInstallJobId) {
                adapterInstallPolls += 1;
                return adapterInstallJob();
              }
              // Schema revision 44: the debug-lens build job's real phase (the banner polls it).
              if (id !== undefined && id === debugLensJobId) {
                return debugLensJobRow();
              }
              return b3Fixtures.jobs[0];
            }
            case "job_cancel": {
              const id = (args as { id?: string } | undefined)?.id;
              if (id !== undefined && id === adapterInstallJobId) {
                return { job: id, phase: adapterInstallJob().phase, cancel_requested: true };
              }
              if (id !== undefined && id === debugLensJobId) {
                debugLensCancelled = true;
                return { job: id, phase: "cancelled", cancel_requested: true };
              }
              return {
                job: id,
                phase: "running",
                cancel_requested: true,
              };
            }
            case "job_retry": {
              const id = (args as { id?: string } | undefined)?.id;
              if (id !== undefined && id === adapterInstallJobId) {
                adapterInstallPolls = 0;
                return { job: id, retried_from: id };
              }
              return {
                job: "job-0192f3c4a5b67c8d9e0fa1b2c3d4e5fb",
                retried_from: id,
              };
            }
            case "job_log_chunk": {
              const id = (args as { id?: string } | undefined)?.id;
              if (id !== undefined && id === adapterInstallJobId) {
                return {
                  data: "[stdout] npm install --prefix C:/work/proj/tools/acp\n[stdout] added 1 package (fake npm)\n",
                  next_offset: 96,
                  eof: true,
                  truncated: false,
                  bytes: 96,
                  lines: 2,
                };
              }
              return {
                data: "[stdout] checking b3-e2e\n[stderr] error[E0308]: mismatched types\n",
                next_offset: 64,
                eof: true,
                truncated: false,
                bytes: 64,
                lines: 2,
              };
            }
            case "checks_start": {
              // The Projects Test action passes `kind: "test"` + the project's directory; answer
              // with the project-test record's check id so the detail's reload shows it.
              const request = (args as { request?: { kind?: string; path?: string } } | undefined)
                ?.request;
              if (request?.kind === "test" && request.path !== undefined) {
                return {
                  check: b87Fixtures.projectTest.id,
                  job: "job-0192f3c4a5b67c8d9e0fa1b2c3d4e5fe",
                };
              }
              return { check: b3Fixtures.check.id, job: b3Fixtures.jobs[0]?.id };
            }
            case "checks_list":
              return { checks: [...b87Fixtures.checks, b3Fixtures.check] };
            case "check_get":
              return b3Fixtures.check;
            case "workflows_list":
              return { definitions: b3Fixtures.definitions };
            case "workflow_run":
              return { run: b3Fixtures.run };
            case "workflow_runs":
              return { runs: [b3Fixtures.run] };
            case "workflow_run_get":
              return b3Fixtures.run;
            case "workflow_run_cancel":
              return {
                ...b3Fixtures.run,
                status: "cancelled",
                finished_at: "2026-12-02T11:42:42.123Z",
              };
            case "workflow_run_resume":
              return { run: { ...b3Fixtures.run, status: "running" } };
            case "workflow_gate_decide":
              return {
                ...b3Fixtures.run,
                status: "succeeded",
                finished_at: "2026-12-02T11:43:42.123Z",
                receipt_path: "C:/data/workflows/run-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6/receipt.json",
                gates: b3Fixtures.run.gates.map((gate: { status: string }) => ({
                  ...gate,
                  status: "approved",
                  decided_at: "2026-12-02T11:43:42.123Z",
                  note: "looks right",
                  action_sha256: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
                })),
              };
            case "stages_list":
              return { stages: [b3Fixtures.stage] };
            case "stage_create":
              return b3Fixtures.stage;
            case "stage_get":
              return b3Fixtures.stage;
            case "stage_diff":
              return {
                files: [b3Fixtures.diff],
                files_truncated: false,
                hunks_truncated: false,
              };
            case "stage_apply":
              return {
                stage: b3Fixtures.stage,
                applied: ["src/lib.rs"],
                unchanged: [],
                deleted: [],
                root_unchanged: false,
              };
            case "stage_discard":
              return { stage: b3Fixtures.stage.id, root_unchanged: true };
            case "stage_refresh":
              return {
                supported: false,
                reason: "a git-worktree stage is pinned to HEAD; create a copy stage to refresh",
                conflicts: [],
                stage: b3Fixtures.stage,
              };
            case "stage_probe":
              return b3Fixtures.probe;
            // ── phase B4: the Debug dock ──────────────────────────────────────────────
            case "dap_adapters":
              return {
                protocol: dapFixtures.protocol,
                adapters: dapFixtures.adapters,
                probed_at: "2026-12-02T11:41:42.123Z",
              }; // ── gaps-adapter-install: the shell-side installer fixture ─────────────
            case "dap_adapter_list":
              return dapInstallList();
            case "dap_adapter_install": {
              const request = (args as { request?: { adapter?: string; consent?: boolean } })
                ?.request;
              if (request?.consent !== true) {
                throw {
                  ok: false,
                  code: "dap_adapter_consent_required",
                  message: "re-send the install with consent: true after showing the consent line",
                  retryable: false,
                };
              }
              return dapInstallJobStart(String(request.adapter));
            }
            case "dap_adapter_job":
              return dapInstallJobPoll();
            case "dap_adapter_cancel": {
              const job = dapInstall.job;
              if (job === null || job.phase !== "queued") {
                throw {
                  ok: false,
                  code: "dap_adapter_install_running",
                  message: "the install is already running",
                  retryable: false,
                };
              }
              job.phase = "cancelled";
              job.message = "cancelled before it started";
              job.finishedAt = "2026-12-03T11:45:01.000Z";
              return { ...job };
            }
            case "dap_adapter_remove": {
              const request = (args as { request?: { adapter?: string } })?.request;
              const adapter = String(request?.adapter ?? "");
              const removed = dapInstall.installed.delete(adapter);
              return { adapter, removed, list: dapInstallList() };
            }
            case "dap_processes": {
              const query = (args as { query?: { filter?: string; limit?: number } })?.query ?? {};
              const filter = (query.filter ?? "").toLowerCase();
              const matching = dapFixtures.processes.filter(
                (row) =>
                  filter === "" ||
                  row.name.toLowerCase().includes(filter) ||
                  String(row.pid).includes(filter),
              );
              const limit = query.limit ?? 100;
              return {
                processes: matching.slice(0, limit),
                total: matching.length,
                truncated: matching.length > limit,
                ...(matching.some((row) => row.arch === undefined)
                  ? {
                      note: "1 process exposed no readable executable image; its architecture is unknown",
                    }
                  : {}),
              };
            }
            case "dap_config":
              return {
                ...dapFixtures.config,
                workspace: workspaceFixture.workspaces[0]!.id,
                breakpoints: dapBreakpoints,
                exception_filters: dapExceptionFilters,
                exception_filter_options: dapExceptionConditions,
                function_breakpoints: dapFunctionBreakpoints,
              };
            case "dap_config_set": {
              const request =
                (
                  args as {
                    request?: {
                      workspace?: string;
                      exception_filters?: string[];
                      exception_filter_options?: Array<{ filter: string; condition: string }>;
                    };
                  }
                )?.request ?? {};
              if (request.exception_filters !== undefined) {
                dapExceptionFilters = request.exception_filters;
              }
              if (request.exception_filter_options !== undefined) {
                dapExceptionConditions = request.exception_filter_options;
              }
              return {
                ...dapFixtures.config,
                workspace: request.workspace ?? "",
                breakpoints: dapBreakpoints,
                exception_filters: dapExceptionFilters,
                exception_filter_options: dapExceptionConditions,
                function_breakpoints: dapFunctionBreakpoints,
              };
            }
            case "dap_session_create": {
              const request = (args as { request?: Record<string, unknown> })?.request ?? {};
              dapState.session = {
                id: "dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
                workspace: workspaceFixture.workspaces[0]!.id,
                adapter: (request.adapter as string) ?? "python",
                adapter_label: "Python (debugpy)",
                adapter_path: "C:/Python/python.exe",
                adapter_version: "1.8.22",
                transport: "stdio",
                request: (request.request as string) ?? "launch",
                state: "stopped",
                created_at: "2026-12-02T11:41:42.123Z",
                updated_at: "2026-12-02T11:41:43.123Z",
                program: "main.py",
                cwd: "C:/work/proj",
                capabilities: {
                  configuration_done: true,
                  terminate: true,
                  restart: false,
                  variable_paging: true,
                  variable_type: true,
                  set_variable: true,
                  conditional_breakpoints: true,
                  hit_conditional_breakpoints: true,
                  log_points: dapFixtures.depth !== "limited",
                  inline_values: dapFixtures.depth !== "limited",
                  function_breakpoints: true,
                  exception_filter_options: true,
                  ansi_styling: false,
                  cancel: false,
                  exception_filters: ["uncaught:Uncaught Exceptions", "raised:Raised Exceptions"],
                },
                stop_generation: dapGeneration,
                last_stop: { reason: "breakpoint", thread: 1, all_threads_stopped: true },
                terminal_sessions: [],
              };
              return dapState.session;
            }
            case "dap_compound_start": {
              // Schema revision 45: the batch start. One result per referenced configuration; a
              // member that cannot start carries a typed error and never a fabricated session.
              const request = (args as { request?: { name?: string } })?.request ?? {};
              const name = request.name ?? "";
              const compound = dapFixtures.config.compounds.find((row) => row.name === name);
              if (compound === undefined) {
                throw {
                  ok: false,
                  code: "dap_config_invalid",
                  message: `no stored compound named ${JSON.stringify(name)}`,
                };
              }
              const results = compound.configurations.map((configuration, index) => {
                if (dapFixtures.compoundMode === "partial" && index > 0) {
                  return {
                    configuration,
                    error: {
                      code: "dap_adapter_not_found",
                      message: 'no usable debug adapter "python": not_installed',
                    },
                  };
                }
                return {
                  configuration,
                  session: `dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f${String(index + 1).padStart(2, "0")}`,
                };
              });
              const firstSession = results.find((row) => "session" in row);
              if (firstSession !== undefined && "session" in firstSession) {
                dapState.session = {
                  id: firstSession.session,
                  workspace: workspaceFixture.workspaces[0]!.id,
                  adapter: "python",
                  adapter_label: "Python (debugpy)",
                  adapter_path: "C:/Python/python.exe",
                  adapter_version: "1.8.22",
                  transport: "stdio",
                  request: "launch",
                  compound: compound.name,
                  state: "stopped",
                  created_at: "2026-12-02T11:41:42.123Z",
                  updated_at: "2026-12-02T11:41:43.123Z",
                  program: "main.py",
                  cwd: "C:/work/proj",
                  capabilities: {
                    configuration_done: true,
                    terminate: true,
                    restart: false,
                    variable_paging: true,
                    variable_type: true,
                    set_variable: true,
                    conditional_breakpoints: true,
                    hit_conditional_breakpoints: true,
                    log_points: dapFixtures.depth !== "limited",
                    inline_values: dapFixtures.depth !== "limited",
                    function_breakpoints: true,
                    exception_filter_options: true,
                    ansi_styling: false,
                    cancel: false,
                    exception_filters: [],
                  },
                  stop_generation: dapGeneration,
                  last_stop: { reason: "breakpoint", thread: 1, all_threads_stopped: true },
                  terminal_sessions: [],
                };
              }
              return {
                workspace: workspaceFixture.workspaces[0]!.id,
                compound: compound.name,
                results,
              };
            }
            case "dap_sessions":
              return { sessions: dapState.session === null ? [] : [dapState.session] };
            case "dap_session":
              return dapState.session;
            case "dap_session_close":
              dapState.session = null;
              return {
                session: (args as { id?: string })?.id,
                state: "disconnecting",
              };
            case "dap_breakpoints": {
              const request = (
                args as {
                  request?: { path?: string; breakpoints?: Array<Record<string, unknown>> };
                }
              )?.request;
              const path = request?.path ?? "main.py";
              for (const entry of dapBreakpoints.splice(0, dapBreakpoints.length)) {
                void entry;
              }
              const rows = (request?.breakpoints ?? []).map((input, index) => ({
                path,
                line: input.line,
                enabled: input.enabled !== false,
                ...(input.condition === undefined ? {} : { condition: input.condition }),
                ...(input.hit_condition === undefined
                  ? {}
                  : { hit_condition: input.hit_condition }),
                ...(input.log_message === undefined ? {} : { log_message: input.log_message }),
                verified: (input.line as number) !== 9,
                ...((input.line as number) === 10 ? { verified_line: 11 } : {}),
                ...((input.line as number) === 9
                  ? { message: "fake adapter: no code at line 9" }
                  : {}),
                adapter_id: index + 1,
                stale: false,
              }));
              dapBreakpoints.push(...rows);
              return { path, breakpoints: rows, generation: dapGeneration };
            }
            case "dap_threads":
              return {
                threads: [
                  { id: 1, name: "MainThread" },
                  { id: 2, name: "Worker" },
                ],
                generation: dapGeneration,
              };
            case "dap_stack":
              return {
                frames: [
                  { id: 1000, name: "main", path: "README.md", line: 3, column: 1 },
                  { id: 1001, name: "<module>", path: "README.md", line: 1 },
                ],
                total_frames: 2,
                generation: dapGeneration,
              };
            case "dap_scopes":
              return {
                frame: (args as { query?: { frame?: number } })?.query?.frame ?? 1000,
                scopes: [
                  {
                    name: "Locals",
                    variables_reference: 100,
                    named_variables: 2,
                    expensive: false,
                  },
                  {
                    name: "Globals",
                    variables_reference: 200,
                    named_variables: 1,
                    expensive: false,
                  },
                ],
                generation: dapGeneration,
              };
            case "dap_variables": {
              const query =
                (args as { query?: { reference?: number; start?: number; count?: number } })
                  ?.query ?? {};
              const reference = query.reference ?? 100;
              const start = query.start ?? 0;
              const count = query.count ?? 100;
              const all: Record<number, Array<Record<string, unknown>>> = {
                100: [
                  {
                    name: "items",
                    value: "[1, 2, 3]",
                    type: "list",
                    variables_reference: 101,
                    named_variables: 3,
                    truncated: false,
                  },
                  {
                    name: "s",
                    value: "'hello'",
                    type: "str",
                    variables_reference: 0,
                    truncated: false,
                  },
                ],
                101: [
                  { name: "0", value: "1", type: "int", variables_reference: 0, truncated: false },
                  { name: "1", value: "2", type: "int", variables_reference: 0, truncated: false },
                  { name: "2", value: "3", type: "int", variables_reference: 0, truncated: false },
                ],
                200: [
                  {
                    name: "__name__",
                    value: "'__main__'",
                    type: "str",
                    variables_reference: 0,
                    truncated: false,
                  },
                ],
              };
              const rows = (all[reference] ?? []).slice(start, start + count).map((row) => ({
                ...row,
                ...(dapVariableOverrides.has(String(row.name))
                  ? { value: dapVariableOverrides.get(String(row.name)) }
                  : {}),
              }));
              return {
                reference,
                start,
                variables: rows,
                more: false,
                generation: dapGeneration,
              };
            }
            case "dap_evaluate": {
              const request = (args as { request?: { expression?: string } })?.request;
              const expression = request?.expression ?? "";
              if (expression.includes("error")) {
                return {
                  expression,
                  success: false,
                  result: "fake adapter: name 'error' is not defined",
                  variables_reference: 0,
                };
              }
              return {
                expression,
                success: true,
                result: "3",
                type: "int",
                variables_reference: 0,
              };
            }
            case "dap_step": {
              const kind = (args as { request?: { kind?: string } })?.request?.kind ?? "continue";
              // `next`/`stepIn`/`stepOut` end in a new stop; `continue` runs; `pause` stops.
              const nextState = kind === "continue" ? "running" : "stopped";
              if (dapState.session !== null) {
                dapState.session = {
                  ...dapState.session,
                  state: nextState,
                  stop_generation: dapGeneration + (nextState === "stopped" ? 1 : 0),
                };
              }
              return {
                session: "dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
                state: nextState,
                generation: dapGeneration + (nextState === "stopped" ? 1 : 0),
              };
            }
            case "dap_restart":
              return { session: dapState.session };
            case "dap_source":
              return {
                source_reference: 42,
                content: "print('fake source')\n",
                mime_type: "text/x-python",
                truncated: false,
              };
            // ── phase B4b: debugger depth ──────────────────────────────────────────────
            case "dap_variable_set": {
              const request =
                (args as { request?: { reference?: number; name?: string; value?: string } })
                  ?.request ?? {};
              const name = request.name ?? "";
              const value = request.value ?? "";
              if (value.includes("error")) {
                throw new Error("the adapter refused `setVariable`: cannot assign that expression");
              }
              dapVariableOverrides.set(name, value);
              return {
                reference: request.reference ?? 100,
                name,
                value,
                type: "int",
                variables_reference: 0,
                generation: dapGeneration,
              };
            }
            case "dap_exception_breakpoints": {
              const request =
                (
                  args as {
                    request?: {
                      filters?: string[];
                      filter_options?: Array<{ filter: string; condition?: string | null }>;
                    };
                  }
                )?.request ?? {};
              dapExceptionFilters = request.filters ?? [];
              dapExceptionConditions = (request.filter_options ?? [])
                .filter((option) => (option.condition ?? "").length > 0)
                .map((option) => ({ filter: option.filter, condition: option.condition ?? "" }));
              return {
                filters: dapExceptionFilters,
                filter_options: dapExceptionConditions,
                generation: dapGeneration,
              };
            }
            case "dap_function_breakpoints": {
              const request =
                (args as { request?: { breakpoints?: Array<Record<string, unknown>> } })?.request ??
                {};
              const rows = (request.breakpoints ?? []).map((input, index) => ({
                name: input.name,
                ...(input.condition === undefined ? {} : { condition: input.condition }),
                ...(input.hit_condition === undefined
                  ? {}
                  : { hit_condition: input.hit_condition }),
                verified: input.name !== "missing",
                ...(input.name === "missing"
                  ? { message: "fake adapter: no function named `missing`" }
                  : {}),
                adapter_id: index + 1,
                line: index + 2,
              }));
              dapFunctionBreakpoints = rows;
              return { breakpoints: rows, generation: dapGeneration };
            }
            // ── gaps-dap-source: the source pane's inline values and run-to-cursor ───────────
            case "dap_inline_values": {
              if (dapFixtures.depth === "limited") {
                throw {
                  ok: false,
                  code: "dap_request_failed",
                  message:
                    "the adapter does not support inline values (supportsInlineValues is not advertised)",
                  retryable: false,
                };
              }
              const request =
                (args as { request?: { frame?: number; line?: number } })?.request ?? {};
              return {
                frame: request.frame ?? 1000,
                values: [
                  {
                    line: request.line ?? 3,
                    text: "items = [1, 2, 3]",
                    evaluated: false,
                  },
                  { line: request.line ?? 3, text: "3", name: "n", evaluated: true },
                ],
                generation: dapGeneration,
              };
            }
            case "dap_run_to_cursor": {
              if (dapFixtures.depth === "limited") {
                throw new Error(
                  "the adapter did not verify a temporary breakpoint at that line: fake adapter: no code there",
                );
              }
              const request =
                (args as { request?: { path?: string; line?: number } })?.request ?? {};
              const line = request.line ?? 3;
              if (dapState.session !== null) {
                dapState.session = {
                  ...dapState.session,
                  state: "running",
                  stop_generation: dapGeneration + 1,
                };
              }
              return {
                session: "dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
                state: "running",
                path: request.path ?? "README.md",
                line,
                verified_line: line,
                generation: dapGeneration + 1,
              };
            }
            case "dap_config_import":
              return {
                workspace: workspaceFixture.workspaces[0]!.id,
                sources: [
                  {
                    path: ".vscode/launch.json",
                    kind: "vscode",
                    present: true,
                    configs: 1,
                    compounds: 1,
                  },
                  {
                    path: ".codedon/launch.json",
                    kind: "codedon",
                    present: false,
                    configs: 0,
                    compounds: 0,
                  },
                ],
                imported: [
                  {
                    name: "Python: imported",
                    adapter: "python",
                    request: "launch",
                    config: { program: "main.py", cwd: "${workspaceFolder}" },
                    source: ".vscode/launch.json",
                  },
                ],
                compounds: [
                  {
                    name: "Imported stack",
                    configurations: ["Python: imported"],
                    source: ".vscode/launch.json",
                  },
                ],
                skipped: [
                  'configuration "C++: gdb": adapter type "cppdbg" has no registry adapter',
                ],
                config: {
                  ...dapFixtures.config,
                  workspace: workspaceFixture.workspaces[0]!.id,
                  breakpoints: dapBreakpoints,
                },
              };
            // ── phase B8.2: the durable terminal (`terminal_*` shell commands) ───────────────
            case "terminal_backend": {
              const aliveFallback = Array.from(fallbackSessions.values()).filter(
                (session) => session.alive !== false,
              ).length;
              if (terminalFixtures.backend === "in-process") {
                return {
                  backend: "in-process",
                  line: `terminal backend: in-process fallback (no codedon-terminald executable found (nor staged, beside the app, or on PATH)); a real PTY in the shell process, but the sessions are not durable and end with the app${aliveFallback > 0 ? ` · ${aliveFallback} in-process session(s)` : ""}`,
                  fallbackReason:
                    "no codedon-terminald executable found (nor staged, beside the app, or on PATH)",
                  inProcessSessions: aliveFallback,
                  features: [],
                };
              }
              if (terminalFixtures.backend === "unavailable") {
                return {
                  backend: "unavailable",
                  line: "terminal backend: unavailable (no codedon-terminald executable found (nor staged, beside the app, or on PATH))",
                  unavailableReason:
                    "no codedon-terminald executable found (nor staged, beside the app, or on PATH)",
                  inProcessSessions: 0,
                  features: [],
                };
              }
              return {
                backend: "daemon",
                // The fallback sessions created before the daemon became available stay mixed in:
                // the diagnostics line discloses them (and the dock offers Relaunch in the daemon).
                line: `terminal backend: daemon (codedon-terminald pid 4242, staged, protocol 67.4)${aliveFallback > 0 ? ` · ${aliveFallback} in-process fallback session(s) (not durable)` : ""}`,
                executable: "C:/runtime/codedon-terminald.exe",
                executableSource: "staged",
                inProcessSessions: aliveFallback,
                pid: 4242,
                protocolVersion: 67,
                protocolMinor: 4,
                features: [
                  "exit-retention",
                  "transcript",
                  "declared-status",
                  "workspace-tag",
                  "cancel-after-ms",
                  "exec-argv-v1",
                ],
              };
            }
            case "terminal_start_daemon": {
              const aliveFallback = Array.from(fallbackSessions.values()).filter(
                (session) => session.alive !== false,
              ).length;
              return {
                backend: "daemon",
                line: `terminal backend: daemon (codedon-terminald pid 4343, staged, protocol 67.4) [spawned]${aliveFallback > 0 ? ` · ${aliveFallback} in-process fallback session(s) (not durable)` : ""}`,
                executable: "C:/runtime/codedon-terminald.exe",
                executableSource: "staged",
                inProcessSessions: aliveFallback,
                pid: 4343,
                protocolVersion: 67,
                protocolMinor: 4,
                features: [
                  "exit-retention",
                  "transcript",
                  "declared-status",
                  "workspace-tag",
                  "cancel-after-ms",
                  "exec-argv-v1",
                ],
              };
            }
            case "terminal_list": {
              const rows = Array.from(terminalSessions.values()).map((session) => ({
                sessionId: session.sessionId,
                incarnationId: "inc-fixture-1",
                state: session.isAlive === true ? "running" : "exited",
                shellState: "shell_available",
                isAlive: session.isAlive === true,
                pid: 4243,
                cwd: session.cwd,
                cols: 120,
                rows: 30,
                createdAt: 1764745302123,
                commandLine: session.commandLine,
                ...(session.exitCode === undefined ? {} : { exitCode: session.exitCode }),
                ...(session.declaredStatus === undefined
                  ? {}
                  : { declaredStatus: session.declaredStatus }),
                statusSource: session.declaredStatus === undefined ? "inferred" : "declared",
                recordingBytes: 128,
                recordingTruncated: false,
                workspace: null,
                foregroundProcess: "pwsh",
              }));
              // Live in-process fallback sessions are real sessions the shell lists too; the dock's
              // restore/reopen path and the heuristic-attention merge read these rows.
              for (const session of fallbackSessions.values()) {
                if (rows.some((row) => row.sessionId === session.sessionId)) continue;
                rows.push({
                  sessionId: session.sessionId,
                  incarnationId: "inc-fallback-1",
                  state: session.alive === false ? "exited" : "running",
                  shellState: "shell_available",
                  isAlive: session.alive !== false,
                  pid: 5252,
                  cwd: session.cwd ?? "C:/work/proj",
                  cols: 120,
                  rows: 30,
                  createdAt: 1764745302123,
                  commandLine: session.commandLine,
                  statusSource: "heuristic",
                  recordingBytes: 128,
                  recordingTruncated: false,
                  workspace: null,
                  foregroundProcess: session.commandLine.split(/\s+/)[0] ?? "shell",
                });
              }
              return rows;
            }
            case "terminal_attach": {
              const request =
                (args as {
                  sessionId?: string;
                  cols?: number;
                  rows?: number;
                  cwd?: string | null;
                  command?: string | null;
                  argv?: string[] | null;
                  env?: Record<string, string> | null;
                  workspace?: string | null;
                  onOutput?: { onmessage: ((message: unknown) => void) | null };
                  onEvent?: { onmessage: ((message: unknown) => void) | null };
                }) ?? {};
              const sessionId = request.sessionId ?? "term-fixture";
              const existing = terminalSessions.get(sessionId);
              const isNew = existing === undefined;
              // The product sends the verbatim argv when it has one; the bridge records it as the
              // session's command line, exactly as the daemon's argv-verbatim spawn reports it.
              const commandLine =
                request.argv !== null && request.argv !== undefined && request.argv.length > 0
                  ? request.argv.join(" ")
                  : (request.command ?? "pwsh -NoLogo");
              if (isNew) {
                terminalSessions.set(sessionId, {
                  sessionId,
                  isAlive: true,
                  cwd: request.cwd ?? "C:/work/proj",
                  commandLine,
                  ...(request.argv === null || request.argv === undefined
                    ? {}
                    : { argv: request.argv }),
                  ...(request.env === null || request.env === undefined
                    ? {}
                    : { env: request.env }),
                  output: terminalFixtures.output,
                });
              } else if (request.argv !== null && request.argv !== undefined) {
                existing.argv = request.argv;
                existing.commandLine = commandLine;
              }
              const channels: {
                output?: { onmessage: ((message: unknown) => void) | null };
                event?: { onmessage: ((message: unknown) => void) | null };
              } = {};
              if (request.onOutput !== undefined) channels.output = request.onOutput;
              if (request.onEvent !== undefined) channels.event = request.onEvent;
              terminalChannels.set(sessionId, channels);
              const reattachedOutput =
                !isNew && terminalFixtures.mode === "reattach"
                  ? String(existing?.output ?? "earlier output before restart\r\n")
                  : "";
              const streamed = isNew ? String(terminalFixtures.output) : "";
              if (streamed.length > 0) {
                const channel = request.onOutput;
                window.setTimeout(() => {
                  channel?.onmessage?.(new TextEncoder().encode(streamed).buffer);
                }, 0);
              }
              return {
                sessionId,
                isNew,
                pid: 4243,
                incarnationId: isNew ? "inc-fixture-1" : "inc-fixture-0",
                workspace: request.workspace ?? null,
                seed: reattachedOutput,
                historySeeded: reattachedOutput.length > 0,
              };
            }
            case "terminal_write": {
              const request = args as { sessionId?: string; data?: string };
              const session = terminalSessions.get(request.sessionId ?? "");
              if (session !== undefined && typeof request.data === "string") {
                session.output = `${String(session.output)}${request.data}`;
                const channel = terminalChannels.get(request.sessionId ?? "");
                const bytes = new TextEncoder().encode(request.data);
                window.setTimeout(() => {
                  channel?.output?.onmessage?.(bytes.buffer);
                }, 0);
              }
              return { inputAccepted: true, bytesWritten: request.data?.length ?? 0 };
            }
            case "terminal_resize":
              return { resized: true };
            case "terminal_detach":
              return { detached: true };
            case "terminal_kill": {
              const request = args as { sessionId?: string };
              const session = terminalSessions.get(request.sessionId ?? "");
              if (session !== undefined) {
                session.isAlive = false;
                session.exitCode = 0;
              }
              return { outcome: "ended" };
            }
            case "terminal_wait":
              return {
                satisfied: false,
                awaiting: (args as { waitFor?: string })?.waitFor ?? "exit",
                reason: "timeout",
                outputSequence: 0,
              };
            case "terminal_transcript": {
              const request = args as { sessionId?: string };
              const session = terminalSessions.get(request.sessionId ?? "");
              const text = String(
                terminalFixtures.transcript ??
                  `# codedon terminal transcript\n# raw output follows\nsession: ${request.sessionId ?? "term-fixture"}\n\n${String(session?.output ?? "")}`,
              );
              return {
                fileName: `codedon-transcript-${request.sessionId ?? "term-fixture"}-2026-12-02T20-00-00Z.txt`,
                text,
                sessionId: request.sessionId ?? "term-fixture",
                exitCode: 0,
                truncated: false,
                altScreenSeen: false,
              };
            }
            // ── the in-process fallback: durable journal + heuristic attention + Promote ─────
            case "terminal_fallback_state":
              return {
                instanceId: "app-fixture-1",
                journalRoot: "C:/Users/Dev/AppData/Local/dev.codedon.desktop/terminal",
                journalMaxBytes: 1024 * 1024,
                fsyncIntervalMs: 250,
                journalLimit: 64,
                journalError: null,
                attentionHeuristic: "codedon-fallback-attention/1",
                attentionQuietMs: 400,
                sessions: Array.from(fallbackSessions.values()).map((session) => ({
                  sessionId: session.sessionId,
                  isAlive: session.alive !== false,
                  state: session.alive === false ? "exited" : "running",
                  pid: 5252,
                  commandLine: session.commandLine,
                  cwd: session.cwd ?? "C:/work/proj",
                  command: session.command ?? null,
                  argv: session.argv ?? null,
                  env: session.env ?? null,
                  workspace: null,
                  exitCode: null,
                  attention: session.attention ?? null,
                  journalDir: `C:/Users/Dev/AppData/Local/dev.codedon.desktop/terminal/fallback/${session.sessionId}`,
                  journalBytes: 128,
                  journalTotalBytes: 128,
                  journalTruncated: false,
                })),
                restorable: fallbackJournals.map(fallbackJournalRow),
              };
            case "terminal_fallback_restore": {
              const request = args as { sessionId?: string };
              const journal = fallbackJournals.find(
                (candidate) => candidate.sessionId === request.sessionId,
              );
              if (journal === undefined) {
                throw new Error(
                  `no fallback journal for ${request.sessionId ?? "unknown"} (fixture)`,
                );
              }
              return {
                journal: fallbackJournalRow(journal),
                text: journal.text ?? "journal: earlier fallback output\r\nC:/work/proj> ",
                textTruncated: journal.truncated ?? false,
                note: "The process that wrote this journal is gone. This is its read-only scrollback, with terminal control sequences stripped — not a live terminal and not a reattach.",
              };
            }
            case "terminal_fallback_promote": {
              const request = args as { sessionId?: string };
              if (terminalFixtures.fallback.promoteFails) {
                throw new Error(
                  "terminal_fallback_promote needs a terminal daemon: fixture refusal; the fallback session is still running",
                );
              }
              const source = fallbackSessions.get(request.sessionId ?? "");
              if (source === undefined) {
                throw new Error(
                  `terminal_fallback_promote: ${request.sessionId ?? "unknown"} is not an in-process fallback session (fixture)`,
                );
              }
              // The fallback PTY died only after the daemon confirmed the new session.
              source.alive = false;
              return {
                sourceSessionId: request.sessionId,
                sessionId: "term-fixture-promoted-01ARZ",
                incarnationId: "inc-promoted-1",
                pid: 5353,
                workspace: null,
                argv: source.argv ?? null,
                command: source.command ?? null,
                cwd: source.cwd ?? "C:/work/proj",
                env: source.env ?? null,
                fallbackEnded: true,
                line: `relaunched fallback session ${request.sessionId} in the daemon as term-fixture-promoted-01ARZ (new argv session; cwd/env preserved)`,
              };
            }
            // ── phase B8.7: projects, clones/scrapbooks and the RecordView scaffold/vend ──
            case "projects_list":
              return b87Fixtures.projects;
            case "project_create": {
              const request = (
                args as { request?: { name?: string; picks?: string[]; root?: string } }
              )?.request;
              return {
                project: {
                  ...b87Fixtures.projectBuild.project,
                  name: request?.name ?? "b8-app",
                  status: "building",
                  spec: {
                    ...b87Fixtures.projectBuild.project.spec,
                    name: request?.name ?? "b8-app",
                    picks: request?.picks ?? ["alpha-crate"],
                  },
                  artifacts: [],
                },
                job: b87Fixtures.projectBuild.job,
              };
            }
            case "project_rebuild":
            case "project_update":
              return b87Fixtures.projectBuild;
            case "project_delete": {
              const id = (args as { id?: string })?.id ?? b87Fixtures.projectBuild.project.id;
              return { id, removed: [`project:${id}`] };
            }
            case "project_licence_bundle": {
              const id = (args as { id?: string })?.id ?? b87Fixtures.projectBuild.project.id;
              return {
                project: id,
                target: `C:/Users/Dev/AppData/Local/codedon/b8/projects/${id}/artifacts/licence-bundle.zip`,
                digest: "a".repeat(64),
                bytes: 1024,
                ids: ["alpha-crate", "beta-part"],
              };
            }
            case "clones_list":
              return b87Fixtures.clones;
            case "clone_create":
              return b87Fixtures.cloneJob;
            case "clone_pull":
              return b87Fixtures.cloneJob;
            case "clone_checkout":
              return { clone: b87Fixtures.cloneJob.clone };
            case "clone_delete": {
              const name = (args as { name?: string })?.name ?? "demo";
              return { name, removed: [`clone:${name}`] };
            }
            case "scrapbooks_list":
              return b87Fixtures.scrapbooks;
            case "scrapbook_get":
            case "scrapbook_create":
              return b87Fixtures.scrapbookGet;
            case "scrapbook_delete": {
              const id = (args as { id?: string })?.id ?? b87Fixtures.scrapbookGet.scrapbook.id;
              return { id, removed: [`scrapbook:${id}`] };
            }
            // Gap phase: the scrapbook report download. The engine serves the bytes (PDF rendered
            // in-process, Markdown cached) and its SHA-256 as the ETag; the shell hands both over.
            case "scrapbook_report": {
              const request = args as { id?: string; format?: string };
              const format = request.format === "md" ? "md" : "pdf";
              const report = format === "pdf" ? b87Fixtures.reportPdf : b87Fixtures.reportMarkdown;
              return {
                ...report,
                file_name: `${request.id ?? b87Fixtures.scrapbookGet.scrapbook.id}-report.${
                  format === "pdf" ? "pdf" : "md"
                }`,
              };
            }
            case "library_scaffold":
              return b87Fixtures.scaffold;
            case "library_vend":
              return b87Fixtures.vend;
            // Schema revision 22: the Inspect activity. Every command is a thin engine call; the
            // fixtures answer the same shapes the engine's fake driver serves.
            case "computer_status":
              return computerFixture.status;
            case "computer_list_apps":
              return computerFixture.mode === "unavailable"
                ? computerUnavailable()
                : computerFixture.apps;
            case "computer_list_windows":
              return computerFixture.mode === "unavailable"
                ? computerUnavailable()
                : computerFixture.windows;
            case "computer_tree":
              return computerFixture.mode === "unavailable"
                ? computerUnavailable()
                : computerTree();
            case "computer_screenshot":
              return computerFixture.mode === "unavailable"
                ? computerUnavailable()
                : computerFixture.screenshot;
            case "computer_action": {
              if (computerFixture.mode === "unavailable") return computerUnavailable();
              const request =
                (args as { request?: Record<string, unknown> } | undefined)?.request ?? {};
              return computerRunAction(request);
            }
            case "computer_type": {
              if (computerFixture.mode === "unavailable") return computerUnavailable();
              const request =
                (args as { request?: Record<string, unknown> } | undefined)?.request ?? {};
              const text = String(request.text ?? "");
              return computerRecord(
                "t2",
                "type",
                `SendInput accepted ${text.length} characters for \`Fake App\`; no tree change was exposed within 500 ms`,
              );
            }
            case "computer_key": {
              if (computerFixture.mode === "unavailable") return computerUnavailable();
              const request =
                (args as { request?: Record<string, unknown> } | undefined)?.request ?? {};
              const keys = Array.isArray(request.keys) ? request.keys.length : 0;
              return computerRecord(
                "t2",
                "key",
                `SendInput accepted ${keys} key event(s) for \`Fake App\``,
              );
            }
            case "computer_wait": {
              if (computerFixture.mode === "unavailable") return computerUnavailable();
              computerState.seq += 1;
              return {
                matched: true,
                waited_ms: 12,
                snapshot: `snap-fake-${computerState.seq}`,
                node_count: 5,
              };
            }
            case "computer_audit": {
              if (computerFixture.mode === "unavailable") return computerUnavailable();
              const query = (args as { query?: Record<string, unknown> } | undefined)?.query;
              return computerRunAudit(query);
            }
            default:
              return undefined;
          }
        },
        // Phase B8.5: the same typed frames the engine's SSE publishes, replayed by the e2e
        // transport so the Problems merge is driven by the real event shape (never a UI special case).
        events: b8EventFrames,
        // gaps-dap-source: a live subscription so a test can emit the `dap.output` frame an engine
        // would publish after a log-point hit or a run-to-cursor stop.
        subscribeEvents(listener: (frame: unknown) => void) {
          eventListeners.add(listener);
          return () => {
            eventListeners.delete(listener);
          };
        },
        emitEvent(frame: unknown) {
          for (const listener of eventListeners) {
            listener(frame);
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
      // Phase B8.8: the terminal-agent workflow fixtures.
      agentPresetsFixture,
      agentMcpFixture,
      agentReviewFixture,
      agentHunksFixture,
      agentAdaptersFixture,
      agentHistoryFixture,
      libraryFixtures,
      receiptFixtures,
      b3Fixtures,
      dapFixtures,
      dapInstallFixture,
      b5Fixtures,
      b6Fixtures,
      terminalFixtures,
      b8Fixtures,
      b8EventFrames,
      b87Fixtures,
      repoIndexFixture,
      reposcrapFixture,
      computerFixture,
      engineInfoFixture,
      helpTopicsFixture,
      helpTerminalFixture,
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
/** The editor's document text, excluding inline LSP widgets (inlay hints) that are not text. */
export async function editorText(page: Page): Promise<string> {
  return page.locator(".cm-content").evaluate((element) =>
    Array.from(element.querySelectorAll(".cm-line"))
      .map((line) => {
        const clone = line.cloneNode(true) as HTMLElement;
        clone.querySelectorAll(".cd-inlay-hint").forEach((widget) => widget.remove());
        return clone.textContent ?? "";
      })
      .join("\n"),
  );
}

export async function openReadme(page: Page): Promise<void> {
  await page.getByRole("row", { name: /README\.md/ }).click();
  await page.locator(".cm-content").waitFor({ state: "visible" });
}
