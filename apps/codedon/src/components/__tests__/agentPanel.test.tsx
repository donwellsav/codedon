/**
 * The agent panel's component tests (research §9.9: Vitest + testing-library over the real
 * components, with the command layer mocked at the transport boundary).
 *
 * The panel is driven by a typed `CommandClient` fake: the assertions are about the **projection
 * rules and the interactions**, not about React internals — a queue mutation calls the route, a
 * permission key answers by decision, and a focused composer swallows the shortcut.
 */
import { render, screen, fireEvent, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { AgentPanel } from "../agent/AgentPanel";
import type { CommandClient } from "../../lib/api/commands";
import type {
  AgentEventsResponse,
  AgentPermissionView,
  AgentQueueView,
  AgentSessionView,
} from "../../lib/agent/wire";

function session(overrides: Partial<AgentSessionView> = {}): AgentSessionView {
  return {
    id: "sess-01a237e5eb7f74ed94e921b02117af38",
    workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
    harness: "claude-code",
    adapter: "claude-code-acp@0.16.2",
    cwd: "C:/work/proj",
    root: "C:/work/proj",
    policy: "workspace-write",
    sandbox: "staged:stage-1",
    tier: "t1",
    state: "prompting",
    resume_mode: undefined,
    created_at: "2026-12-02T11:41:42.000Z",
    updated_at: "2026-12-02T11:41:42.000Z",
    last_activity: "2026-12-02T11:41:42.000Z",
    turn: { id: "turn-1", seq: 1, started_at: "2026-12-02T11:41:42.000Z", cancel_requested: false },
    queue: queue(),
    pending_permissions: [],
    limits: { kill_on_close: false, limitations: ["no OS process limits are applied at t1"] },
    ...overrides,
  };
}

function queue(overrides: Partial<AgentQueueView> = {}): AgentQueueView {
  const items = [
    {
      id: "qt-1",
      text: "the failed prompt",
      chars: 17,
      position: 0,
      state: "failed" as const,
      attempts: 1,
      retry_after_ms: 0,
      error: "the adapter refused",
      created_at: "2026-12-02T11:41:42.000Z",
      updated_at: "2026-12-02T11:41:42.000Z",
    },
    {
      id: "qt-2",
      text: "the queued prompt",
      chars: 17,
      position: 1,
      state: "queued" as const,
      attempts: 0,
      retry_after_ms: 0,
      created_at: "2026-12-02T11:41:42.000Z",
      updated_at: "2026-12-02T11:41:42.000Z",
    },
  ];
  return {
    items,
    count: 2,
    queued: 1,
    failed: 1,
    sent: 0,
    max: 50,
    phase: "halted",
    halted_reason: "the last attempt failed",
    ...overrides,
  };
}

function events(): AgentEventsResponse {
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
            content: { type: "text", text: "working on it" },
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
            locations: [{ path: "C:/work/proj/src/lib.rs" }],
          },
        },
      },
      {
        seq: 3,
        ts: "2026-12-02T11:41:42.000Z",
        kind: "turn",
        payload: { turn_id: "turn-1", seq: 1, started_at: "2026-12-02T11:41:42.000Z" },
      },
    ],
    meta: {
      dropped: 0,
      emitted: 3,
      first_seq: 1,
      last_seq: 3,
      count: 3,
      gap: false,
    },
  };
}

function permission(): AgentPermissionView {
  return {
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
}

interface FakeOptions {
  permissions?: AgentPermissionView[];
}

function fakeClient(
  options: FakeOptions = {},
): CommandClient & Record<string, ReturnType<typeof vi.fn>> {
  const current = session();
  const client = {
    agentSessions: vi.fn().mockResolvedValue({ sessions: [current], limit: 4 }),
    agentHarnesses: vi.fn().mockResolvedValue({
      harnesses: [
        {
          id: "claude-code",
          detected: true,
          adapter_path: "C:/bin/claude-code-acp.exe",
          cli_version: "0.16.2",
          version_timeout: false,
          detail: "detected on PATH",
          capabilities: { load_session: true, resume: true, mcp_config: true, subagents: true },
        },
      ],
    }),
    agentProbe: vi.fn().mockResolvedValue({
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
    }),
    agentTiers: vi.fn().mockResolvedValue({
      tiers: [
        { tier: "t1", name: "staged", available: true },
        { tier: "t4", name: "kernel jail", available: false, reason: "no sandbox-exec" },
      ],
    }),
    agentLimits: vi.fn().mockResolvedValue({
      policies: [],
      sessions_per_workspace: 4,
      turn_clock_s: 1800,
      pending_permission_deadline_s: 600,
      queue_max: 50,
      queued_chars_max: 32000,
      direct_chars_max: 8000,
      stage_max_files: 50000,
      stage_max_bytes: 200 * 1024 * 1024,
    }),
    agentEvents: vi.fn().mockResolvedValue(events()),
    agentTurnEvidence: vi.fn().mockResolvedValue({ evidence: undefined }),
    agentCheckpointPreview: vi.fn().mockResolvedValue({
      available: false,
      files: [],
      created: [],
      truncated: false,
      skipped: 0,
      note: "no pre-turn checkpoint for this turn",
    }),
    agentCheckpointUndo: vi.fn().mockResolvedValue({
      restored: [],
      created_kept: [],
      removed: [],
      skipped: 0,
      note: "no checkpoint",
    }),
    agentQueue: vi.fn().mockResolvedValue({ queue: queue() }),
    agentPermissions: vi
      .fn()
      .mockResolvedValue({ permissions: options.permissions ?? [permission()] }),
    agentAnswerPermission: vi.fn().mockResolvedValue(undefined),
    agentQueueEdit: vi.fn().mockResolvedValue({
      item: queue().items[1],
      queue: queue({ items: [queue().items[1] as never], count: 1, failed: 0 }),
    }),
    agentQueueRemove: vi.fn().mockResolvedValue({
      removed: queue().items[1],
      position: 1,
      queue: queue({ items: [], count: 0, queued: 0, failed: 0 }),
    }),
    agentQueueRetry: vi.fn().mockResolvedValue({
      started: true,
      item: queue().items[0],
      queue: queue(),
    }),
    agentQueueClear: vi
      .fn()
      .mockResolvedValue({ cleared: 2, queue: queue({ items: [], count: 0 }) }),
    agentQueueReorder: vi.fn().mockResolvedValue({ queue: queue() }),
    agentPrompt: vi.fn().mockResolvedValue({ turn_id: "turn-2", deduplicated: false, unsent: 0 }),
    agentCancel: vi.fn().mockResolvedValue({ cancel_requested: true }),
    agentRestart: vi.fn().mockResolvedValue({ session: current }),
    agentClose: vi.fn().mockResolvedValue({ session: { ...current, state: "closed" } }),
    agentStart: vi.fn().mockResolvedValue({ session: current }),
    agentDiff: vi.fn().mockResolvedValue({ changed: [], stage: "stage-1" }),
    agentApply: vi.fn().mockResolvedValue({ changed: [], stage: "stage-1" }),
    agentDiscard: vi.fn().mockResolvedValue(undefined),
    // Phase B8.8: the terminal-agent workflow layer (Chat / Review / Changes).
    agentPresets: vi.fn().mockResolvedValue({
      detection: { cached: true, age_ms: 1200, ttl_ms: 60_000, stale: false },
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
          docs: "https://docs.anthropic.com",
          tui: true,
          mcp: {
            supported: true,
            kind: "json_mcp_servers",
            scope: "project",
            file: ".mcp.json",
            global_file: "~/.claude.json",
            launch_args: ["--mcp-config"],
          },
          resume: { mode: "flag", argv: ["--resume"] },
          launch_argv: ["C:/bin/claude.cmd"],
          mcp_config_file: ".mcp.json",
          mcp_wired: false,
        },
      ],
    }),
    agentMcpWiring: vi.fn().mockResolvedValue({
      server: {
        program: "C:/repo/target/debug/codedon-mcp.exe",
        args: [],
        env: {
          CODEDON_ENGINE_URL: "http://127.0.0.1:7777",
          CODEDON_ENGINE_TOKEN_FILE: "C:/data/engine.token",
        },
        source: "installed",
      },
      snippets: [
        {
          preset: "claude",
          format: "json",
          scope: "project",
          path: ".mcp.json",
          content: "{}",
          written: true,
        },
        {
          preset: "codex",
          format: "toml",
          scope: "global",
          path: "~/.codex/config.toml",
          content: "[mcp_servers.codedon]",
          written: false,
        },
      ],
    }),
    agentConfigWrite: vi.fn().mockResolvedValue({
      preset: "claude",
      scope: "project",
      written: true,
      path: "C:/work/proj/.mcp.json",
      backup: "C:/work/proj/.mcp.json.bak-20261202T120000Z",
      merged: true,
      unchanged: false,
      content: "{}",
      format: "json",
    }),
    agentReview: vi.fn().mockResolvedValue({
      workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
      summary: {
        branch: "main",
        total: 1,
        staged: 0,
        unstaged: 1,
        insertions: 10,
        deletions: 3,
      },
      rows: [
        {
          path: "src/lib.rs",
          status: "modified",
          staged: false,
          added: 10,
          removed: 3,
          agent_session: "sess-1",
          agent_session_confidence: "confirmed",
          agent_session_source: "fs_write",
        },
      ],
      total_rows: 1,
      truncated: false,
      attribution_note: "a heuristic, not proof",
      generated_at: "2026-12-02T11:41:42.000Z",
    }),
    agentReviewHunks: vi.fn().mockResolvedValue({
      workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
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
          hunks: [
            {
              id: "a".repeat(40),
              header: "@@ -1,1 +1,2 @@",
              old_start: 1,
              old_lines: 1,
              new_start: 1,
              new_lines: 2,
              lines: [
                { kind: "context", text: "fn main() {", no_newline: false },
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
      attribution: { source: "heuristic", rows: 0, note: "a heuristic, not proof" },
      generated_at: "2026-12-02T11:41:42.000Z",
    }),
    agentReviewHunkDecision: vi.fn().mockResolvedValue({
      workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
      path: "src/lib.rs",
      hunk_id: "a".repeat(40),
      decision: "stage",
      applied: true,
      already_staged: false,
      staged: false,
      target: "index",
      hunk: {
        id: "a".repeat(40),
        header: "@@ -1,1 +1,2 @@",
        old_start: 1,
        old_lines: 1,
        new_start: 1,
        new_lines: 2,
        lines: [],
      },
    }),
    agentAdapters: vi.fn().mockResolvedValue({
      adapters: [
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
      note: "the adapter is the agent vendor's package",
    }),
    agentAdapterInstall: vi.fn().mockResolvedValue({
      adapter: "codex-acp",
      job: {
        id: "job-0192f3c4a5b67c8d9e0fa1b2c3d4e5fc",
        kind: "adapter_install",
        phase: "queued",
        cancel_requested: false,
        argv: ["npm", "install"],
        argv_redacted: false,
        cwd: "workspace:ws-1",
        env_names: [],
        created_at: "2026-12-03T11:41:42.000Z",
        retryable: false,
        log: { path: "C:/data/logs/jobs/install.log", bytes: 0, truncated: false },
      },
      command: ["npm", "install", "--prefix", "C:/work/proj/tools/acp"],
      install_dir: "C:/work/proj/tools/acp",
      npm: true,
      note: "a durable job, not a synchronous run",
    }),
    jobGet: vi.fn().mockResolvedValue({
      id: "job-0192f3c4a5b67c8d9e0fa1b2c3d4e5fc",
      kind: "adapter_install",
      phase: "succeeded",
      cancel_requested: false,
      argv: ["npm", "install"],
      argv_redacted: false,
      cwd: "workspace:ws-1",
      env_names: [],
      created_at: "2026-12-03T11:41:42.000Z",
      finished_at: "2026-12-03T11:41:46.000Z",
      duration_ms: 4000,
      exit_code: 0,
      retryable: false,
      log: { path: "C:/data/logs/jobs/install.log", bytes: 64, truncated: false },
    }),
    jobLog: vi.fn().mockResolvedValue({
      data: "added 1 package (fake npm)",
      next_offset: 28,
      eof: true,
      truncated: false,
      bytes: 28,
      lines: 1,
    }),
    jobCancel: vi.fn().mockResolvedValue({ cancel_requested: true }),
    jobRetry: vi
      .fn()
      .mockResolvedValue({ job: "job-0192f3c4a5b67c8d9e0fa1b2c3d4e5fd", retried_from: "x" }),
    agentHistory: vi.fn().mockResolvedValue({
      rows: [
        {
          session: "sess-1",
          harness: "claude-code",
          adapter: "claude-code-acp@0.16.2",
          policy: "workspace-write",
          root: "C:/work/proj",
          state: "closed",
          created_at: "2026-12-02T11:00:00.000Z",
          updated_at: "2026-12-02T12:00:00.000Z",
          turns: 2,
          acp_session: "acp-1",
          live: false,
          resumable: true,
        },
      ],
      live: 0,
    }),
    agentSessionHistory: vi.fn().mockResolvedValue({
      session: "sess-1",
      events: [],
      truncated: false,
      live: false,
    }),
    agentSessionResume: vi.fn().mockResolvedValue({ session: current }),
    agentReceiptDraft: vi.fn().mockResolvedValue({
      draft: {
        status: "draft",
        verified: false,
        command: "claude",
        cwd: "C:/work/proj",
        exit_code: 0,
        output_sha256: "c".repeat(64),
        output_bytes: 0,
        output_truncated: false,
        note: "not a receipt",
      },
    }),
    receiptList: vi.fn().mockResolvedValue({
      receipts: [
        {
          id: "rcpt_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
          verdict: "partial",
          schema: "codedon.dev/receipt/2",
          pre_v2: false,
          intent: "fix the split",
          claim: "the split is fixed",
          claim_kind: "behaviour",
          created_at: "2026-12-02T11:41:42.000Z",
          sealed_at: "2026-12-02T11:41:42.000Z",
          evidence_count: 1,
          coverage: { required: 2, run: 1, passed: 1, failed: 0, not_run: 1, grade: "partial" },
          signing: { profile: "unsigned", signed: false, state: "unsigned" },
          attachment: { attached: false, ref_name: "refs/notes/receipts", state: "none" },
          matches_stored: true,
          accepted: false,
        },
      ],
      unreadable: 0,
      counts: {
        all: 1,
        verified: 0,
        partial: 1,
        unverified: 0,
        contradicted: 0,
        unassessable: 0,
        draft: 0,
      },
    }),
    receiptCreate: vi.fn().mockResolvedValue({
      document: {},
      view: { id: "rcpt_1" },
      derived: { state: "partial" },
      schema: "codedon.dev/receipt/2",
      pre_v2: false,
      stored_verdict_digest: "a".repeat(64),
      derived_verdict_digest: "a".repeat(64),
      matches_stored: true,
      acceptance: {
        state: "partial",
        accepted: false,
        seal_matches: true,
        rechecked: false,
        recheck_current: false,
        blocked_by: [],
        detail: "not re-checked",
      },
      signing: { profile: "unsigned", signed: false, state: "unsigned" },
      attachments: [],
      limitations: [],
    }),
    receiptGet: vi.fn(),
    receiptVerify: vi.fn().mockResolvedValue({
      state: "partial",
      matches_stored: true,
      stored_verdict_digest: "a".repeat(64),
      derived_verdict_digest: "a".repeat(64),
      signing: { profile: "unsigned", signed: false, state: "unsigned" },
      acceptance: {
        state: "partial",
        accepted: false,
        seal_matches: true,
        rechecked: false,
        recheck_current: false,
        blocked_by: [],
        detail: "not re-checked",
      },
      reasons: ["coverage_incomplete"],
    }),
    receiptExport: vi.fn().mockResolvedValue({
      statement: {},
      dsse: { payload: "abc" },
      svr: {},
      predicate_type: "https://codedon.dev/attestation/task-receipt/v2",
      signed: false,
      limitation: "unsigned",
    }),
    mcpStatus: vi.fn().mockResolvedValue({
      mounted: true,
      endpoint: "/v1/mcp",
      tool_digest: "fnv1a128:00000000000000000000000000000000",
      tools: 21,
      resources: 3,
      templates: 4,
      refusals: ["git_*: the job runner does not exist"],
    }),
    mcpVerify: vi.fn().mockResolvedValue({
      era: "modern",
      protocol_version: "2026-07-28",
      tools: 21,
      tool_digest: "fnv1a128:00000000000000000000000000000000",
      resources: 3,
      templates: 4,
      latency_ms: 42,
      instructions_version: "codedon-mcp/2",
    }),
  };
  return client as CommandClient & Record<string, ReturnType<typeof vi.fn>>;
}

/** React Aria's tab pressable responds to the pointer sequence, not to a bare `click`. */
function press(element: HTMLElement): void {
  fireEvent.pointerDown(element, { pointerId: 1, button: 0 });
  fireEvent.pointerUp(element, { pointerId: 1, button: 0 });
  fireEvent.click(element);
}

describe("the agent panel", () => {
  it("renders the rail, the measured tier banner, the transcript rows and the queue strip", async () => {
    // No pending card: the permission modal would (correctly) make the rest of the document
    // inert for assistive technology, which is the behaviour the permission tests cover.
    const client = fakeClient({ permissions: [] });
    render(<AgentPanel client={client} />);

    expect(await screen.findByRole("heading", { name: "Agents" })).toBeInTheDocument();
    // The transcript is a log region (the a11y contract for new rows).
    const log = await screen.findByRole("log", { name: "Transcript" });
    await waitFor(() => {
      expect(within(log).getByText(/working on it/)).toBeInTheDocument();
    });
    expect(within(log).getByText(/Edit src\/lib\.rs/)).toBeInTheDocument();
    expect(within(log).getByText("pending")).toBeInTheDocument();

    // The rail row carries the engine's state/policy/tier.
    expect(screen.getAllByText(/claude-code/).length).toBeGreaterThan(0);
    expect(screen.getByText(/T1 staged/)).toBeInTheDocument();
    expect(screen.getAllByText(/no OS process limits are applied at t1/).length).toBeGreaterThan(0);

    // The banner names what is enforced (persistent, not a tooltip).
    expect(screen.getByRole("note")).toHaveTextContent(/network access is open/);

    // The queue strip is the engine's rows, with the halted reason.
    expect(screen.getAllByText(/Queue/).length).toBeGreaterThan(0);
    expect(screen.getAllByText(/1 queued/).length).toBeGreaterThan(0);
    expect(screen.getAllByText(/1 failed/).length).toBeGreaterThan(0);
    expect(screen.getByText(/halted: the last attempt failed/)).toBeInTheDocument();
    expect(screen.getByText("the failed prompt")).toBeInTheDocument();
  });

  it("answers a permission card by decision and the panel sends no option id", async () => {
    const client = fakeClient();
    render(<AgentPanel client={client} />);

    const dialog = await screen.findByRole("dialog", {
      name: /Permission: Write C:\/outside\.txt/,
    });
    expect(within(dialog).getByText(/outside the session folder/)).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "a" });
    await waitFor(() => {
      expect(client.agentAnswerPermission).toHaveBeenCalledWith(
        "sess-01a237e5eb7f74ed94e921b02117af38",
        "pm-1",
        "allow_once",
      );
    });
    // The call carries only (session, request_id, decision) — no adapter option id.
    expect(JSON.stringify(client.agentAnswerPermission.mock.calls)).not.toContain("allow-once");
  });

  it("does not answer a card while the composer has focus", async () => {
    const client = fakeClient();
    render(<AgentPanel client={client} />);
    await screen.findByRole("dialog", { name: /Permission/ });
    const composer = screen.getByLabelText("Prompt") as HTMLTextAreaElement;
    composer.focus();
    fireEvent.keyDown(composer, { key: "a" });
    await new Promise((resolve) => setTimeout(resolve, 25));
    expect(client.agentAnswerPermission).not.toHaveBeenCalled();
  });

  it("retries a failed row through the engine route", async () => {
    const client = fakeClient({ permissions: [] });
    render(<AgentPanel client={client} />);
    await screen.findByText("the failed prompt");
    press(screen.getAllByRole("button", { name: "Retry" })[0] as HTMLElement);
    await waitFor(() => {
      expect(client.agentQueueRetry).toHaveBeenCalledWith(
        "sess-01a237e5eb7f74ed94e921b02117af38",
        "qt-1",
      );
    });
  });

  it("removes a row through the engine route (the snapshot is the undo token)", async () => {
    const client = fakeClient({ permissions: [] });
    render(<AgentPanel client={client} />);
    await screen.findByText("the failed prompt");
    press(screen.getAllByRole("button", { name: "Remove" })[0] as HTMLElement);
    await waitFor(() => {
      expect(client.agentQueueRemove).toHaveBeenCalledWith(
        "sess-01a237e5eb7f74ed94e921b02117af38",
        "qt-1",
      );
    });
  });

  it("clears the queue through the engine route", async () => {
    const client = fakeClient({ permissions: [] });
    render(<AgentPanel client={client} />);
    await screen.findByText("the failed prompt");
    press(screen.getByRole("button", { name: "Clear" }));
    await waitFor(() => {
      expect(client.agentQueueClear).toHaveBeenCalledWith("sess-01a237e5eb7f74ed94e921b02117af38");
    });
  });

  it("shows the MCP surface and verifies the real server on demand", async () => {
    const client = fakeClient();
    render(<AgentPanel client={client} />);
    press(await screen.findByRole("tab", { name: "Changes" }));
    fireEvent.click(screen.getByText("MCP server", { selector: "summary" }));
    expect(await screen.findByText("21")).toBeInTheDocument();
    expect(screen.getByText(/git_\*: the job runner/)).toBeInTheDocument();
    press(screen.getByRole("button", { name: "Verify round trip" }));
    await waitFor(() => {
      expect(client.mcpVerify).toHaveBeenCalled();
    });
    expect(await screen.findByText(/modern · 2026-07-28 · 21 tools/)).toBeInTheDocument();
  });

  it("creates a receipt from the selected session's turn (never from prose alone)", async () => {
    const client = fakeClient();
    render(<AgentPanel client={client} />);
    press(await screen.findByRole("tab", { name: "Changes" }));
    fireEvent.click(screen.getByText("Receipts", { selector: "summary" }));
    press(await screen.findByRole("button", { name: "Create from the selected turn" }));
    await waitFor(() => {
      expect(client.receiptCreate).toHaveBeenCalledWith(
        expect.objectContaining({
          workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
          session: "sess-01a237e5eb7f74ed94e921b02117af38",
          claim: expect.objectContaining({ kind: "behaviour" }),
        }),
      );
    });
  });
});
