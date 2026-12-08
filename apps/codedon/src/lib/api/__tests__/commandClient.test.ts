/**
 * The TypeScript side of the bindings drift gate (G6-3).
 *
 * `generated/commands.json` is produced by the shell from `tauri::command_metadata!` (Rust's own
 * view of every command's JS argument names). This test invokes every wrapper against a recording
 * transport and compares the command name and argument keys with that registry. A renamed command
 * or argument fails here *and* in the Rust gate.
 */
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

import { createCommandClient } from "../commands";
import { createRecordingTransport } from "../../../test/fakes";
import commands from "../generated/commands.json";

interface CommandSpec {
  name: string;
  arguments: string[];
}

const specs = commands as CommandSpec[];

function keysOf(value: unknown): string[] {
  return typeof value === "object" && value !== null ? Object.keys(value).sort() : [];
}

describe("the command client matches the generated registry", () => {
  it("covers exactly the registered commands", async () => {
    const recorded = createRecordingTransport();
    const client = createCommandClient(recorded.transport);
    const invocations: Record<string, () => Promise<unknown>> = {
      engine_status: () => client.engineStatus(),
      engine_health: () => client.engineHealth(),
      engine_restart: () => client.engineRestart(),
      // Schema revision 25: the engine detail probe and the offline Help catalog.
      engine_info: () => client.engineInfo(),
      help_index: () => client.helpIndex("terminal"),
      help_topic: () => client.helpTopic("terminal"),
      workspace_list: () => client.workspaceList(),
      workspace_create: () => client.workspaceCreate({ path: "/tmp/x", trust: false }),
      workspace_open: () => client.workspaceOpen("ws-1"),
      workspace_close: () => client.workspaceClose("ws-1"),
      workspace_trust: () => client.workspaceTrust("ws-1"),
      files_list: () => client.filesList({ workspace: "ws-1", path: "" }),
      files_stat: () => client.filesStat({ workspace: "ws-1", path: "a.rs" }),
      files_read: () => client.filesRead({ workspace: "ws-1", path: "a.rs" }),
      files_write: () =>
        client.filesWrite({ workspace: "ws-1", path: "a.rs", content: "", create: true }),
      // Phase B8.3: the Explorer's mutations and the replace/batch plans.
      files_rename: () =>
        client.filesRename({ workspace: "ws-1", from: "a.rs", to: "b.rs", overwrite: false }),
      files_mkdir: () => client.filesMkdir({ workspace: "ws-1", path: "docs", parents: true }),
      files_delete: () => client.filesDelete({ workspace: "ws-1", path: "a.rs", recursive: false }),
      files_replace: () =>
        client.filesReplace({ workspace: "ws-1", find: "a", replace: "b", dry_run: true }),
      files_rename_batch: () =>
        client.filesRenameBatch({
          workspace: "ws-1",
          dir: "docs",
          items: [{ from: "a.md", to: "b.md" }],
          dry_run: true,
          confirm: false,
        }),
      files_find: () => client.filesFind({ workspace: "ws-1", q: "main", limit: 20 }),
      // Phase B8.4/B8.5: index content search and the LSP depth verbs.
      search_content: () =>
        client.searchContent({ workspace: "ws-1", query: "parse_document", limit_files: 50 }),
      lsp_servers: () => client.lspServers({ workspace: "ws-1" }),
      lsp_request: () =>
        client.lspRequest({
          workspace: "ws-1",
          path: "a.rs",
          method: "hover",
          position: { line: 0, character: 0 },
        }),
      lsp_did_open: () =>
        client.lspDidOpen({
          workspace: "ws-1",
          path: "a.rs",
          language: "rust",
          version: 1,
          text: "",
        }),
      lsp_did_change: () =>
        client.lspDidChange({ workspace: "ws-1", path: "a.rs", version: 2, text: "" }),
      lsp_did_close: () => client.lspDidClose({ workspace: "ws-1", path: "a.rs" }),
      lsp_edit_preview: () =>
        client.lspEditPreview({ workspace: "ws-1", action: "format", path: "a.rs" }),
      lsp_edit_apply: () => client.lspEditApply({ workspace: "ws-1", plan_id: "plan_1" }),
      lsp_workspace_symbols: () => client.lspWorkspaceSymbols({ workspace: "ws-1", query: "main" }),
      lsp_inlay_hints: () => client.lspInlayHints({ workspace: "ws-1", path: "a.rs" }),
      lsp_semantic_tokens: () => client.lspSemanticTokens({ workspace: "ws-1", path: "a.rs" }),
      lsp_config: () => client.lspConfig({ workspace: "ws-1" }),
      lsp_config_set: () => client.lspConfigSet({ workspace: "ws-1", servers: [] }),
      lsp_config_import: () => client.lspConfigImport({ workspace: "ws-1", config: {} }),
      lsp_config_detect: () => client.lspConfigDetect({ workspace: "ws-1" }),
      lsp_code_lenses: () => client.lspCodeLenses({ workspace: "ws-1", path: "a.rs" }),
      lsp_execute_command: () =>
        client.lspExecuteCommand({
          workspace: "ws-1",
          command: "rust-analyzer.showReferences",
          confirm: "run",
        }),
      // Schema revision 44: the job-based code-lens Debug flow.
      lsp_debug_lens_start: () =>
        client.lspDebugLensStart({ workspace: "ws-1", arguments: [], confirm: "debug" }),
      lsp_debug_lens_status: () => client.lspDebugLensStatus("job-1"),
      lsp_pull_diagnostics: () =>
        client.lspPullDiagnostics({
          workspace: "ws-1",
          path: "a.rs",
          previous_result_id: "result-1",
        }),
      git_status: () => client.gitStatus({ workspace: "ws-1" }),
      git_diff: () => client.gitDiff({ workspace: "ws-1", path: "a.rs", staged: false }),
      git_compare: () => client.gitCompare({ workspace: "ws-1", from: "HEAD~1", to: "HEAD" }),
      git_hunks: () => client.gitHunks({ workspace: "ws-1" }),
      git_hunk_decision: () =>
        client.gitHunkDecision({
          workspace: "ws-1",
          path: "a.rs",
          hunk_id: "a".repeat(40),
          decision: "stage",
        }),
      git_stage: () => client.gitStage({ workspace: "ws-1", paths: [{ path: "a.rs" }] }),
      git_unstage: () => client.gitUnstage({ workspace: "ws-1", paths: [{ path: "a.rs" }] }),
      git_commit: () =>
        client.gitCommit({ workspace: "ws-1", message: "subject", amend: false, paths: [] }),
      git_checkout: () => client.gitCheckout({ workspace: "ws-1", branch: "main", create: false }),
      git_log: () => client.gitLog({ workspace: "ws-1", limit: 20 }),
      git_branches: () => client.gitBranches({ workspace: "ws-1" }),
      // Gap phase git-history (schema revision 29): blame, history, commit, show, remotes, verbs.
      git_blame: () => client.gitBlame({ workspace: "ws-1", path: "a.rs" }),
      git_history: () => client.gitHistory({ workspace: "ws-1", limit: 50 }),
      git_commit_detail: () => client.gitCommitDetail({ workspace: "ws-1", sha: "a".repeat(40) }),
      git_show: () => client.gitShow({ workspace: "ws-1", sha: "a".repeat(40), path: "a.rs" }),
      git_remotes: () => client.gitRemotes({ workspace: "ws-1" }),
      git_fetch: () => client.gitFetch({ workspace: "ws-1" }),
      git_pull: () => client.gitPull({ workspace: "ws-1" }),
      git_push: () => client.gitPush({ workspace: "ws-1" }),
      // Gap phase remote jobs & branches (schema revision 31).
      git_remote_job: () => client.gitRemoteJob("job-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6"),
      git_branch_create: () => client.gitBranchCreate({ workspace: "ws-1", name: "feature" }),
      git_branch_rename: () =>
        client.gitBranchRename({ workspace: "ws-1", from: "feature", to: "feature/2" }),
      git_branch_delete: () =>
        client.gitBranchDelete({ workspace: "ws-1", name: "feature", remote_tracking: false }),
      git_branch_upstream: () =>
        client.gitBranchUpstream({ workspace: "ws-1", branch: "main", upstream: "origin/main" }),
      // Schema revision 27: the SCM inspector and the per-line decision.
      git_info: () => client.gitInfo({ workspace: "ws-1", path: "a.rs" }),
      git_outline: () => client.gitOutline({ workspace: "ws-1", path: "a.rs" }),
      git_line_decision: () =>
        client.gitLineDecision({
          workspace: "ws-1",
          path: "a.rs",
          staged: false,
          base_sha256: "a".repeat(64),
          decision: "stage",
          selection: [{ hunk_id: "b".repeat(40), lines: [1] }],
        }),
      document_open: () => client.documentOpen({ workspace: "ws-1", path: "a.rs" }),
      document_save: () =>
        client.documentSave(
          {
            document_id: "buf_0192f3c4a5b67c8d9e0fa1b2c3d4e5fb",
            workspace: "ws-1",
            path: "a.rs",
            revision: 1,
            encoding: "utf-8",
            eol_map: "1:lf",
            create: false,
          },
          new Uint8Array([0x61]),
        ),
      document_close: () =>
        client.documentClose({ document_id: "buf_0192f3c4a5b67c8d9e0fa1b2c3d4e5fb" }),
      document_merge: () =>
        client.documentMerge({
          document_id: "buf_0192f3c4a5b67c8d9e0fa1b2c3d4e5fb",
          workspace: "ws-1",
          path: "a.rs",
          revision: 1,
          ours: "ours\n",
        }),
      document_convert: () =>
        client.documentConvert({ workspace: "ws-1", path: "a.rs", encoding: "utf-8" }),
      document_window: () =>
        client.documentWindow({ workspace: "ws-1", path: "a.rs", start_byte: 0 }),
      app_info: () => client.appInfo(),
      app_exit: () => client.appExit(),
      app_ready: () =>
        client.appReady({
          rendered: true,
          cspViolations: 0,
          renderMs: 1,
          engineState: "ready",
          theme: "dark",
          viewportWidth: 1,
          viewportHeight: 1,
          userAgent: "test",
        }),
      dialog_pick_folder: () => client.dialogPickFolder(),
      clipboard_write_text: () => client.clipboardWriteText("diagnostics"),
      notification_show: () => client.notificationShow({ title: "t", body: "b" }),
      terminal_backend: () => client.terminalBackend(),
      terminal_start_daemon: () => client.terminalStartDaemon(),
      terminal_list: () => client.terminalList(),
      terminal_attach: () =>
        client.terminalAttach({
          sessionId: "term-01ARZ3NDEKTSV4RRFFQ69G5FAV",
          cols: 80,
          rows: 24,
          channels: {
            // The test transport is mocked; a real Channel needs Tauri internals that jsdom lacks.
            output: {} as never,
            events: {} as never,
          },
        }),
      terminal_write: () => client.terminalWrite("term-x", "hi"),
      terminal_resize: () => client.terminalResize("term-x", 100, 30),
      terminal_detach: () => client.terminalDetach("term-x"),
      terminal_kill: () => client.terminalKill("term-x"),
      terminal_transcript: () => client.terminalTranscript("term-x"),
      terminal_wait: () => client.terminalWait("term-x", "exit", 10, 5),
      terminal_fallback_state: () => client.terminalFallbackState(),
      terminal_fallback_restore: () => client.terminalFallbackRestore("term-x"),
      terminal_fallback_promote: () => client.terminalFallbackPromote("term-x"),
      // Scaffold step 10: the agent panel, receipts and the MCP card.
      agent_sessions: () => client.agentSessions(),
      agent_harnesses: () => client.agentHarnesses(),
      agent_probe: () => client.agentProbe(),
      agent_tiers: () => client.agentTiers(),
      agent_limits: () => client.agentLimits(),
      agent_start: () =>
        client.agentStart({ harness: "claude-code", workspace: "ws-1", policy: "workspace-write" }),
      agent_get: () => client.agentGet("sess-1"),
      agent_close: () => client.agentClose("sess-1"),
      agent_restart: () => client.agentRestart("sess-1"),
      agent_prompt: () => client.agentPrompt("sess-1", { text: "hi", queue: true }),
      agent_plan: () => client.agentPlan("sess-1"),
      agent_plan_write: () =>
        client.agentPlanWrite("sess-1", {
          expected_revision: 1,
          title: "plan",
          steps: [{ text: "step" }],
        }),
      agent_plan_approve: () => client.agentPlanApprove("sess-1", { revision: 1 }),
      agent_plan_start: () => client.agentPlanStart("sess-1", { revision: 1, queue: false }),
      verification_run: () =>
        client.verificationRun({
          workspace: "ws-1",
          paths: ["src/lib.rs"],
          checks: [{ id: "test", argv: ["cargo", "test"] }],
        }),
      verification_list: () => client.verificationList("ws-1"),
      verification_get: () => client.verificationGet("ver-1"),
      verification_attach: () => client.verificationAttach("ver-1", { receipt: "rcpt_1" }),
      egress_status: () => client.egressStatus(),
      egress_set_mode: () => client.egressSetMode({ offline: true }),
      egress_ledger: () => client.egressLedger(20),
      agent_cancel: () => client.agentCancel("sess-1"),
      agent_events: () => client.agentEvents("sess-1", 3),
      agent_turn_evidence: () => client.agentTurnEvidence("sess-1"),
      agent_checkpoint_preview: () => client.agentCheckpointPreview("sess-1", "turn-1"),
      agent_policy_replay: () => client.agentPolicyReplay("sess-1", "read-only"),
      agent_checkpoint_undo: () => client.agentCheckpointUndo("sess-1", "turn-1", true, []),
      attention_list: () => client.attentionList(),
      attention_dismiss: () => client.attentionDismiss("job:job-1"),
      agent_queue: () => client.agentQueue("sess-1"),
      agent_queue_edit: () => client.agentQueueEdit("sess-1", "qt-1", "edited"),
      agent_queue_remove: () => client.agentQueueRemove("sess-1", "qt-1"),
      agent_queue_reorder: () => client.agentQueueReorder("sess-1", ["qt-1"]),
      agent_queue_retry: () => client.agentQueueRetry("sess-1", "qt-1"),
      agent_queue_clear: () => client.agentQueueClear("sess-1"),
      agent_permissions: () => client.agentPermissions("sess-1"),
      agent_answer_permission: () => client.agentAnswerPermission("sess-1", "pm-1", "allow_once"),
      agent_diff: () => client.agentDiff("sess-1"),
      agent_apply: () => client.agentApply("sess-1"),
      agent_discard: () => client.agentDiscard("sess-1"),
      // Phase B8.8: the terminal-agent workflow layer.
      agent_presets: () => client.agentPresets(),
      agent_mcp_wiring: () => client.agentMcpWiring(),
      agent_config_write: () =>
        client.agentConfigWrite({
          preset: "claude",
          workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
          confirm: "write",
          overwrite: true,
        }),
      agent_review: () => client.agentReview({ workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6" }),
      agent_review_hunks: () =>
        client.agentReviewHunks({ workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6" }),
      agent_review_hunk_decision: () =>
        client.agentReviewHunkDecision({
          workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
          path: "src/lib.rs",
          hunk_id: "a".repeat(40),
          decision: "stage",
        }),
      agent_adapters: () =>
        client.agentAdapters({ workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6" }),
      agent_adapter_install: () =>
        client.agentAdapterInstall({
          adapter: "codex-acp",
          workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
        }),
      agent_history: () =>
        client.agentHistory({ workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6", limit: 50 }),
      agent_session_history: () => client.agentSessionHistory("sess-1"),
      agent_session_resume: () => client.agentSessionResume("sess-1", { mode: "load" }),
      agent_receipt_draft: () =>
        client.agentReceiptDraft({
          workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
          command: "claude",
          exit_code: 0,
        }),
      receipt_list: () =>
        client.receiptList({ status: "partial", workspace: "ws-1", search: "x", limit: 10 }),
      receipt_create: () =>
        client.receiptCreate({
          workspace: "ws-1",
          session: "sess-1",
          claim: { outcome: "fixed", kind: "behaviour", truth_condition: "suite passes" },
        }),
      receipt_get: () => client.receiptGet("rcpt_1"),
      receipt_recheck: () => client.receiptRecheck("rcpt_1"),
      receipt_collect: () => client.receiptCollect("rcpt_1", {}),
      receipt_sign: () => client.receiptSign("rcpt_1", "0123456789abcdef"),
      receipt_attachments: () => client.receiptAttachments("rcpt_1"),
      receipt_attach: () => client.receiptAttach("rcpt_1"),
      receipt_keys: () => client.receiptKeys(),
      receipt_key_generate: () => client.receiptKeyGenerate("label"),
      receipt_key_trust: () => client.receiptKeyTrust("0123456789abcdef", true),
      receipt_verify: () => client.receiptVerify("rcpt_1"),
      receipt_export: () => client.receiptExport("rcpt_1"),
      mcp_status: () => client.mcpStatus(),
      mcp_verify: () => client.mcpVerify(),
      // Phase B1: the library consumer.
      library_status: () => client.libraryStatus(),
      library_search: () => client.librarySearch({ q: "pdf", limit: 24 }),
      library_record: () => client.libraryRecord("craft-aaf"),
      library_file: () => client.libraryFile("craft-aaf", { path: "payload/aaf/src/lib.rs" }),
      library_context: () => client.libraryContext("craft-aaf", { max_bytes: 8192 }),
      library_evidence: () => client.libraryEvidence({ ids: "craft-aaf,craft-pdf" }),
      library_bundles: () => client.libraryBundles(),
      library_formats: () => client.libraryFormats({ q: "pdf" }),
      library_claims: () => client.libraryClaims(),
      library_attribution: () => client.libraryAttribution(),
      library_verify: () => client.libraryVerify(),
      library_copy: () =>
        client.libraryCopy("craft-aaf", { workspace: "ws-1", path: "vendor/craft-aaf" }),
      library_licence_bundle: () =>
        client.libraryLicenceBundle({
          workspace: "ws-1",
          path: "LICENCES.zip",
          ids: ["craft-aaf"],
        }),
      // Phase B1b: the extras indexes and the native repository scraper.
      library_extras: () => client.libraryExtras(),
      library_extra: () => client.libraryExtra("wiki", { q: "vector", offset: 0, limit: 200 }),
      repo_index_list: () => client.repoIndexList(),
      repo_index_create: () =>
        client.repoIndexCreate({ name: "craft-libs", root: "ws-1", confirm: "call" }),
      repo_index_get: () => client.repoIndexGet("ri-1", { q: "lib", offset: 0, limit: 200 }),
      repo_index_delete: () => client.repoIndexDelete("ri-1"),
      // Gap phase reposcrap: the native add → scan → extract → refresh pipeline.
      reposcrap_list: () => client.reposcrapList(),
      reposcrap_add: () =>
        client.reposcrapAdd({ url: "https://example.test/demo.git", confirm: "call" }),
      reposcrap_get: () => client.reposcrapGet("demo"),
      reposcrap_delete: () => client.reposcrapDelete("demo"),
      reposcrap_scan: () => client.reposcrapScan("demo"),
      reposcrap_extract: () =>
        client.reposcrapExtract("demo", { policy: "permissive", confirm: "call" }),
      reposcrap_refresh: () => client.reposcrapRefresh("demo", { dry_run: true, confirm: "call" }),
      reposcrap_reindex: () => client.reposcrapReindex("demo"),
      reposcrap_check: () => client.reposcrapCheck("demo"),
      reposcrap_watch: () => client.reposcrapWatch("demo", { auto_refresh: true, confirm: "call" }),
      reposcrap_search: () => client.reposcrapSearch({ q: "fn search", ext: "rs" }),
      reposcrap_context: () => client.reposcrapContext("demo", "crate-grep", { max_bytes: 4096 }),
      reposcrap_report: () => client.reposcrapReport("demo", "md"),
      // Phase B3: jobs, checks, workflows and stages.
      jobs_list: () => client.jobsList({ limit: 50 }),
      job_get: () => client.jobGet("job-0192f3c4a5b67c8d9e0fa1b2c3d4e5f9"),
      job_cancel: () => client.jobCancel("job-0192f3c4a5b67c8d9e0fa1b2c3d4e5f9"),
      job_retry: () => client.jobRetry("job-0192f3c4a5b67c8d9e0fa1b2c3d4e5f9"),
      job_log_chunk: () => client.jobLog("job-0192f3c4a5b67c8d9e0fa1b2c3d4e5f9", { lines: 100 }),
      checks_start: () => client.checksStart({ root: "ws-1", kind: "check", refresh: false }),
      checks_list: () => client.checksList({ limit: 50 }),
      check_get: () => client.checkGet("check-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6"),
      workflows_list: () => client.workflowsList(),
      workflow_run: () =>
        client.workflowRun("cargo-check", { root: "ws-1", inputs: {}, confirmed: false }),
      workflow_runs: () => client.workflowRuns({ limit: 50 }),
      workflow_run_get: () => client.workflowRunGet("run-1"),
      workflow_run_cancel: () => client.workflowRunCancel("run-1"),
      workflow_run_resume: () => client.workflowRunResume("run-1", { restart: false }),
      workflow_gate_decide: () => client.workflowGateDecide("run-1", "gate-1", { approve: true }),
      stages_list: () => client.stagesList(),
      stage_create: () => client.stageCreate({ root: "ws-1", keep: false }),
      stage_get: () => client.stageGet("stage-1"),
      stage_diff: () => client.stageDiff("stage-1", {}),
      stage_apply: () => client.stageApply("stage-1", { paths: [], decisions: [] }),
      stage_discard: () => client.stageDiscard("stage-1"),
      stage_refresh: () => client.stageRefresh("stage-1"),
      stage_probe: () => client.stageProbe("stage-1"),
      // Phase B4: the Debug dock's 16 `/v1/dap/*` proxies.
      dap_adapters: () => client.dapAdapters(),
      dap_processes: () => client.dapProcesses({ workspace: "ws-1" }),
      dap_config: () => client.dapConfig({ workspace: "ws-1" }),
      dap_config_set: () =>
        client.dapConfigSet({
          workspace: "ws-1",
          launch_configs: [],
          watches: [],
          breakpoints: [],
          adapter_overrides: [],
        }),
      dap_session_create: () =>
        client.dapSessionCreate({
          workspace: "ws-1",
          adapter: "python",
          request: "launch",
          config: {},
          breakpoints: [],
          watches: [],
        }),
      dap_sessions: () => client.dapSessions({ workspace: "ws-1" }),
      dap_session: () => client.dapSession("dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6"),
      dap_session_close: () => client.dapSessionClose("dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6"),
      dap_breakpoints: () =>
        client.dapBreakpoints("dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6", {
          path: "main.py",
          breakpoints: [],
        }),
      dap_threads: () => client.dapThreads("dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6"),
      dap_stack: () => client.dapStack("dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6", { thread: 1 }),
      dap_scopes: () => client.dapScopes("dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6", { frame: 1000 }),
      dap_variables: () =>
        client.dapVariables("dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6", { reference: 100 }),
      dap_evaluate: () =>
        client.dapEvaluate("dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6", {
          expression: "1",
          context: "repl",
        }),
      dap_step: () => client.dapStep("dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6", { kind: "continue" }),
      dap_restart: () => client.dapRestart("dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6"),
      dap_source: () =>
        client.dapSource("dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6", { source_reference: 42 }),
      // Phase B4b: debugger depth (the wrappers below exist; the registry check needs them).
      dap_variable_set: () =>
        client.dapVariableSet("dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6", {
          reference: 1,
          name: "items",
          value: "[]",
        }),
      dap_exception_breakpoints: () =>
        client.dapExceptionBreakpoints("dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6", {
          filters: ["uncaught"],
          filter_options: [],
        }),
      dap_function_breakpoints: () =>
        client.dapFunctionBreakpoints("dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6", {
          breakpoints: [],
        }),
      dap_config_import: () => client.dapConfigImport({ workspace: "ws-1" }),
      // Schema revision 45: the compound batch start.
      dap_compound_start: () => client.dapCompoundStart({ workspace: "ws-1", name: "Full stack" }),
      // gaps-dap-source: the source pane's inline values and run-to-cursor.
      dap_inline_values: () =>
        client.dapInlineValues("dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6", {
          frame: 1000,
          line: 7,
        }),
      dap_run_to_cursor: () =>
        client.dapRunToCursor("dap_0192f3c4a5b67c8d9e0fa1b2c3d4e5f6", {
          path: "main.py",
          line: 12,
        }),
      // gaps-adapter-install: the shell-side installer commands.
      dap_adapter_list: () => client.dapAdapterList(),
      dap_adapter_install: () => client.dapAdapterInstall({ adapter: "codelldb", consent: true }),
      dap_adapter_job: () => client.dapAdapterJob("dapinst-1"),
      dap_adapter_cancel: () => client.dapAdapterCancel("dapinst-1"),
      dap_adapter_remove: () => client.dapAdapterRemove({ adapter: "codelldb" }),
      // Phase B5: tasks, tools, convert, the security scan and recipes.
      tasks_list: () => client.tasksList({ root: "workspace:ws-1" }),
      task_run: () => client.taskRun({ root: "workspace:ws-1", task_id: "cargo:test", args: [] }),
      tools_list: () => client.toolsList(),
      tool_get: () => client.toolGet("rea"),
      tool_run: () =>
        client.toolRun("rea", { action: "install", allow_network: false, wait: false }),
      tool_consent: () => client.toolConsent({ tool: "rea", action: "grant" }),
      convert_capabilities: () => client.convertCapabilities(),
      convert: () =>
        client.convert({
          root: "workspace:ws-1",
          filename: "report.md",
          target: "html",
          content_base64: "",
        }),
      security_scan: () => client.securityScan({ root: "workspace:ws-1" }),
      recipes_list: () => client.recipesList(),
      recipe_get: () => client.recipeGet("psd-roundtrip"),
      recipe_run: () =>
        client.recipeRun("psd-roundtrip", {
          wait: false,
          allow_network: false,
          confirm: "call",
        }),
      // Phase B6: settings, keymap, diagnostics and the quick-open feeds.
      settings_get: () => client.settingsGet(),
      settings_set: () =>
        client.settingsSet({
          id: "editor.tabSize",
          value: 4,
          scope: "user",
          workspaceTrusted: false,
        }),
      settings_remove: () =>
        client.settingsRemove({ id: "editor.tabSize", scope: "user", workspaceTrusted: false }),
      settings_reset: () => client.settingsReset(),
      settings_schema: () => client.settingsSchema(),
      settings_open_file: () => client.settingsOpenFile(),
      settings_import_old: () => client.settingsImportOld(),
      keymap_get: () => client.keymapGet(),
      keymap_set_binding: () =>
        client.keymapSetBinding({
          command: "command.palette",
          sequence: "Mod+Shift+K",
          context: "global",
        }),
      keymap_remove_binding: () => client.keymapRemoveBinding({ command: "command.palette" }),
      keymap_reset: () => client.keymapReset(),
      keymap_inspect: () => client.keymapInspect({ sequence: "Mod+Shift+P", contexts: ["global"] }),
      keymap_open_file: () => client.keymapOpenFile(),
      keymap_import_old: () => client.keymapImportOld(),
      update_status: () => client.updateStatus(),
      update_check: () => client.updateCheck({ manual: true }),
      update_download: () => client.updateDownload(),
      update_install: () => client.updateInstall({ force: false }),
      update_cancel: () => client.updateCancel(),
      crash_status: () => client.crashStatus(),
      crash_acknowledge: () => client.crashAcknowledge({ id: "1000-42" }),
      diagnostics_probe: () => client.diagnosticsProbe(),
      recent_files: () =>
        client.recentFiles({ workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6", limit: 20 }),
      search_paths: () =>
        client.searchPaths({
          workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
          q: "settings",
          limit: 200,
        }),
      search_symbols: () =>
        client.searchSymbols({
          workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
          q: "settings",
          limit: 100,
        }),
      // Phase B8.7: projects, clones/scrapbooks and the RecordView scaffold/vend jobs.
      projects_list: () => client.projectsList(),
      project_create: () =>
        client.projectCreate({
          root: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
          name: "b8-app",
          picks: ["craft-aaf"],
          confirm: "call",
        }),
      project_rebuild: () => client.projectRebuild("prj-0192f3c4a5b67c8d9e0f", { confirm: "call" }),
      project_update: () =>
        client.projectUpdate("prj-0192f3c4a5b67c8d9e0f", {
          picks: ["craft-aaf"],
          confirm: "call",
        }),
      project_delete: () => client.projectDelete("prj-0192f3c4a5b67c8d9e0f"),
      project_licence_bundle: () =>
        client.projectLicenceBundle("prj-0192f3c4a5b67c8d9e0f", { confirm: "call" }),
      clones_list: () => client.clonesList(),
      clone_create: () =>
        client.cloneCreate({ url: "https://example.test/demo.git", confirm: "call" }),
      clone_pull: () => client.clonePull("demo", { confirm: "call" }),
      clone_checkout: () => client.cloneCheckout("demo", { revision: "main", confirm: "call" }),
      clone_delete: () => client.cloneDelete("demo"),
      scrapbooks_list: () => client.scrapbooksList(),
      scrapbook_get: () => client.scrapbookGet("sb-0192f3c4a5b67c8d9e0f"),
      scrapbook_create: () =>
        client.scrapbookCreate({
          name: "demo-catalogue",
          root: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
          confirm: "call",
        }),
      scrapbook_delete: () => client.scrapbookDelete("sb-0192f3c4a5b67c8d9e0f"),
      scrapbook_report: () => client.scrapbookReport("sb-0192f3c4a5b67c8d9e0f", "pdf"),
      library_scaffold: () =>
        client.libraryScaffold({
          root: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
          project: "b8-app",
          picks: ["craft-aaf"],
          ci: false,
          check: false,
          force: false,
          offline: true,
          wait: false,
          confirm: "call",
        }),
      library_vend: () =>
        client.libraryVend("craft-aaf", {
          root: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
          dest: "vendor",
          force: false,
          wait: false,
          confirm: "call",
        }),
      // Schema revision 32: tags, worktrees and submodules.
      git_tags: () => client.gitTags({ workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6" }),
      git_tag_create: () =>
        client.gitTagCreate({
          workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
          name: "v0.1.0",
          target: "HEAD",
        }),
      git_tag_delete: () =>
        client.gitTagDelete({ workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6", name: "v0.1.0" }),
      git_worktrees: () =>
        client.gitWorktrees({ workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6" }),
      git_worktree_add: () =>
        client.gitWorktreeAdd({
          workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
          path: "wt",
          branch: "main",
          create_branch: false,
        }),
      git_worktree_remove: () =>
        client.gitWorktreeRemove({
          workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
          path: "wt",
        }),
      git_worktree_prune: () =>
        client.gitWorktreePrune({ workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6" }),
      git_submodules: () =>
        client.gitSubmodules({ workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6" }),
      git_submodule_init: () =>
        client.gitSubmoduleInit({ workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6" }),
      git_submodule_update: () =>
        client.gitSubmoduleUpdate({ workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6" }),
      git_submodule_sync: () =>
        client.gitSubmoduleSync({ workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6" }),
      // Schema revision 33: merge conflict resolution.
      git_conflicts: () =>
        client.gitConflicts({ workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6" }),
      git_conflict: () =>
        client.gitConflict({
          workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
          path: "README.md",
        }),
      git_conflict_resolve: () =>
        client.gitConflictResolve({
          workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
          path: "README.md",
          text: "resolved\n",
          base_sha256: "0".repeat(64),
          confirm: true,
        }),
      git_conflict_action: () =>
        client.gitConflictAction({
          workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
          path: "README.md",
          action: "keep_theirs",
          confirm: true,
        }),
      git_conflict_abort: () =>
        client.gitConflictAbort({
          workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
          operation: "merge",
        }),
      git_conflict_continue: () =>
        client.gitConflictContinue({ workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6" }),
      // Schema revision 43: the in-app start verbs and revert.
      git_operation: () =>
        client.gitOperation({
          workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
          kind: "merge",
          target: "feature",
        }),
      git_revert: () =>
        client.gitRevert({
          workspace: "ws-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
          commit: "a".repeat(40),
        }),
      // Schema revision 22: the Inspect activity's ten proxies.
      computer_status: () => client.computerStatus(),
      computer_list_apps: () => client.computerListApps(),
      computer_list_windows: () => client.computerListWindows(),
      computer_tree: () => client.computerTree({ window: 9001 }),
      computer_screenshot: () => client.computerScreenshot({ window: 9001 }),
      computer_action: () =>
        client.computerAction({
          window: 9001,
          snapshot: "snap-fake-1",
          element: "0.1",
          action: "invoke",
        }),
      computer_type: () => client.computerType({ window: 9001, text: "hello", consent: true }),
      computer_key: () =>
        client.computerKey({ window: 9001, modifiers: [], keys: ["enter"], consent: true }),
      computer_wait: () => client.computerWait({ window: 9001, kind: "text", text: "Ready" }),
      computer_audit: () => client.computerAudit({ window: 9001, limit: 10 }),
    };

    const calls: Array<{
      command: string;
      args: Record<string, unknown> | ArrayBuffer | Uint8Array;
    }> = [];
    const saveCalls: Array<{ bytes: Uint8Array; headers: Record<string, string> }> = [];
    for (const spec of specs) {
      if (spec.name === "events_subscribe" || spec.name === "events_unsubscribe") {
        // These two are invoked by the transport's event-stream implementation, not by a client
        // wrapper (a `Channel` cannot be passed through the typed client without leaking Tauri types).
        continue;
      }
      const invoke = invocations[spec.name];
      expect(invoke, `no TypeScript wrapper for ${spec.name}`).toBeDefined();
      recorded.calls.length = 0;
      await invoke?.();
      expect(recorded.calls[0]?.command).toBe(spec.name);
      const call = recorded.calls[0];
      if (call === undefined) {
        continue;
      }
      // `document_save` is the raw-body command: the payload is the text bytes and the metadata is
      // a header, so it has no named-argument object at all (see tests/bindings.rs in the shell).
      if (spec.name === "document_save") {
        expect(call.args).toBeInstanceOf(Uint8Array);
        const header = call.options?.headers?.["x-codedon-save-meta"];
        expect(header, "document_save must carry its metadata header").toBeTruthy();
        saveCalls.push({
          bytes: call.args as Uint8Array,
          headers: call.options?.headers ?? {},
        });
        continue;
      }
      calls.push({ command: spec.name, args: call.args ?? {} });
    }

    const registered = new Set(specs.map((spec) => spec.name));
    for (const name of Object.keys(invocations)) {
      expect(registered.has(name), `${name} is not in commands.json`).toBe(true);
    }

    // The argument keys the shell expects (injected `state`/`app` are filtered in the Rust gate).
    const expectedArgs: Record<string, string[]> = {
      // Schema revision 25: the engine detail probe and the offline Help catalog.
      engine_info: [],
      help_index: ["query"],
      help_topic: ["id"],
      // Phase B8.1: the SCM panel's git proxies.
      git_status: ["query"],
      git_diff: ["query"],
      git_compare: ["query"],
      git_hunks: ["query"],
      // Gap phase git-history (schema revision 29): the new agents' argument names.
      git_blame: ["query"],
      git_history: ["query"],
      git_commit_detail: ["query"],
      git_show: ["query"],
      git_remotes: ["query"],
      git_fetch: ["request"],
      git_pull: ["request"],
      git_push: ["request"],
      // Gap phase remote jobs & branches (schema revision 31).
      git_remote_job: ["id"],
      git_branch_create: ["request"],
      git_branch_rename: ["request"],
      git_branch_delete: ["request"],
      git_branch_upstream: ["request"],
      // Gap phase (schema revision 27): the SCM inspector and the per-line decision.
      git_info: ["query"],
      git_outline: ["query"],
      git_line_decision: ["request"],
      git_hunk_decision: ["request"],
      git_stage: ["request"],
      git_unstage: ["request"],
      git_commit: ["request"],
      git_checkout: ["request"],
      git_log: ["query"],
      git_branches: ["query"],
      // Phase B6: settings, keymap, diagnostics and the quick-open feeds.
      settings_get: ["workspace", "workspaceTrusted"],
      settings_set: ["request"],
      settings_remove: ["request"],
      settings_reset: [],
      settings_schema: [],
      settings_open_file: ["workspace"],
      settings_import_old: [],
      keymap_get: [],
      keymap_set_binding: ["request"],
      keymap_remove_binding: ["request"],
      keymap_reset: [],
      keymap_inspect: ["request"],
      keymap_open_file: [],
      keymap_import_old: [],
      update_status: [],
      update_check: ["manual"],
      update_download: [],
      update_install: ["force"],
      update_cancel: [],
      crash_status: [],
      crash_acknowledge: ["request"],
      diagnostics_probe: [],
      recent_files: ["query"],
      search_paths: ["query"],
      search_symbols: ["query"],
      terminal_backend: [],
      terminal_start_daemon: [],
      terminal_list: ["includeExited", "workspace"],
      terminal_attach: [
        "sessionId",
        "cols",
        "rows",
        "cwd",
        "command",
        "workspace",
        "onOutput",
        "onEvent",
      ],
      terminal_write: ["sessionId", "data"],
      terminal_resize: ["sessionId", "cols", "rows"],
      terminal_detach: ["sessionId"],
      terminal_kill: ["sessionId", "expectedIncarnationId"],
      terminal_transcript: ["sessionId"],
      terminal_wait: ["sessionId", "waitFor", "timeoutMs", "idleMs"],
      terminal_fallback_state: [],
      terminal_fallback_restore: ["sessionId"],
      terminal_fallback_promote: ["sessionId"],
      workspace_create: ["request"],
      workspace_open: ["workspace"],
      workspace_close: ["workspace"],
      workspace_trust: ["workspace"],
      files_list: ["query"],
      files_stat: ["query"],
      files_read: ["query"],
      files_write: ["request"],
      // Phase B8.3: the Explorer's mutations and the replace/batch plans.
      files_rename: ["request"],
      files_mkdir: ["request"],
      files_delete: ["request"],
      files_replace: ["request"],
      files_rename_batch: ["request"],
      files_find: ["query"],
      // Phase B8.4/B8.5: index content search and the LSP depth verbs.
      search_content: ["request"],
      lsp_servers: ["query"],
      lsp_request: ["request"],
      lsp_did_open: ["request"],
      lsp_did_change: ["request"],
      lsp_did_close: ["request"],
      lsp_edit_preview: ["request"],
      lsp_edit_apply: ["request"],
      lsp_workspace_symbols: ["request"],
      lsp_inlay_hints: ["request"],
      lsp_semantic_tokens: ["request"],
      lsp_config: ["query"],
      lsp_config_set: ["request"],
      lsp_config_import: ["request"],
      lsp_config_detect: ["request"],
      lsp_code_lenses: ["request"],
      lsp_execute_command: ["request"],
      // Schema revision 44: the job-based code-lens Debug flow.
      lsp_debug_lens_start: ["request"],
      lsp_debug_lens_status: ["id"],
      lsp_pull_diagnostics: ["request"],
      document_open: ["query"],
      document_close: ["request"],
      document_merge: ["request"],
      document_convert: ["request"],
      document_window: ["query"],
      app_exit: [],
      app_ready: ["report"],
      clipboard_write_text: ["request"],
      notification_show: ["request"],
      agent_start: ["request"],
      agent_get: ["session"],
      agent_close: ["session"],
      agent_restart: ["session"],
      agent_prompt: ["session", "request"],
      agent_plan: ["session"],
      agent_plan_write: ["session", "request"],
      agent_plan_approve: ["session", "request"],
      agent_plan_start: ["session", "request"],
      verification_run: ["request"],
      verification_list: ["workspace", "receipt"],
      verification_get: ["id"],
      verification_attach: ["id", "request"],
      egress_status: [],
      egress_set_mode: ["request"],
      egress_ledger: ["limit"],
      agent_cancel: ["session"],
      agent_events: ["session", "since"],
      agent_turn_evidence: ["session"],
      attention_dismiss: ["id"],
      agent_checkpoint_preview: ["session", "turn"],
      agent_policy_replay: ["session", "policy"],
      agent_checkpoint_undo: ["session", "turn", "confirm", "removeCreated"],
      agent_queue: ["session"],
      agent_queue_edit: ["session", "item", "text"],
      agent_queue_remove: ["session", "item"],
      agent_queue_reorder: ["session", "ids"],
      agent_queue_retry: ["session", "item"],
      agent_queue_clear: ["session"],
      agent_permissions: ["session"],
      agent_answer_permission: ["session", "requestId", "decision"],
      agent_diff: ["session"],
      agent_apply: ["session"],
      agent_discard: ["session"],
      // Phase B8.8: the terminal-agent workflow layer.
      agent_presets: ["query"],
      agent_mcp_wiring: [],
      agent_config_write: ["request"],
      agent_review: ["query"],
      agent_review_hunks: ["query"],
      agent_review_hunk_decision: ["request"],
      agent_adapters: ["query"],
      agent_adapter_install: ["request"],
      agent_history: ["query"],
      agent_session_history: ["session"],
      agent_session_resume: ["session", "request"],
      agent_receipt_draft: ["request"],
      receipt_create: ["request"],
      receipt_get: ["receipt"],
      receipt_verify: ["receipt"],
      receipt_export: ["receipt"],
      // Phase B1: the library consumer (arg keys match the shell's Rust parameters).
      library_search: ["query"],
      library_record: ["id"],
      library_file: ["id", "query"],
      library_context: ["id", "query"],
      library_evidence: ["query"],
      library_formats: ["query"],
      receipt_list: ["status", "workspace", "search", "limit"],
      receipt_create: ["request"],
      receipt_get: ["receipt"],
      receipt_verify: ["receipt", "recheck"],
      receipt_export: ["receipt", "keyId", "recheck"],
      receipt_recheck: ["receipt"],
      receipt_collect: ["receipt", "request"],
      receipt_sign: ["receipt", "keyId"],
      receipt_attachments: ["receipt"],
      receipt_attach: ["receipt"],
      receipt_keys: [],
      receipt_key_generate: ["label"],
      receipt_key_trust: ["keyId", "trusted"],
      library_copy: ["id", "request"],
      library_licence_bundle: ["request"],
      library_extras: [],
      library_extra: ["id", "query"],
      repo_index_list: [],
      repo_index_create: ["request"],
      repo_index_get: ["id", "query"],
      repo_index_delete: ["id"],
      // Gap phase reposcrap.
      reposcrap_list: [],
      reposcrap_add: ["request"],
      reposcrap_get: ["name"],
      reposcrap_delete: ["name"],
      reposcrap_scan: ["name"],
      reposcrap_extract: ["name", "request"],
      reposcrap_refresh: ["name", "request"],
      reposcrap_reindex: ["name"],
      reposcrap_check: ["name"],
      reposcrap_watch: ["name", "request"],
      reposcrap_search: ["query"],
      reposcrap_context: ["name", "id", "query"],
      reposcrap_report: ["name", "format"],
      // Phase B3.
      jobs_list: ["query"],
      job_get: ["id"],
      job_cancel: ["id"],
      job_retry: ["id"],
      job_log_chunk: ["id", "query"],
      checks_start: ["request"],
      checks_list: ["query"],
      check_get: ["id"],
      workflows_list: [],
      workflow_run: ["id", "request"],
      workflow_runs: ["query"],
      workflow_run_get: ["id"],
      workflow_run_cancel: ["id"],
      workflow_run_resume: ["id", "request"],
      workflow_gate_decide: ["id", "gate", "request"],
      stages_list: [],
      stage_create: ["request"],
      stage_get: ["id"],
      stage_diff: ["id", "query"],
      stage_apply: ["id", "request"],
      stage_discard: ["id"],
      stage_refresh: ["id"],
      stage_probe: ["id"],
      // Phase B4.
      dap_adapters: [],
      dap_processes: ["query"],
      dap_config: ["query"],
      dap_config_set: ["request"],
      dap_session_create: ["request"],
      dap_sessions: ["query"],
      dap_session: ["id"],
      dap_session_close: ["id"],
      dap_breakpoints: ["id", "request"],
      dap_threads: ["id"],
      dap_stack: ["id", "query"],
      dap_scopes: ["id", "query"],
      dap_variables: ["id", "query"],
      dap_evaluate: ["id", "request"],
      dap_step: ["id", "request"],
      dap_restart: ["id"],
      dap_source: ["id", "request"],
      dap_variable_set: ["id", "request"],
      dap_exception_breakpoints: ["id", "request"],
      dap_function_breakpoints: ["id", "request"],
      dap_config_import: ["request"],
      dap_compound_start: ["request"],
      dap_inline_values: ["id", "request"],
      dap_run_to_cursor: ["id", "request"],
      dap_adapter_list: [],
      dap_adapter_install: ["request"],
      dap_adapter_job: ["id"],
      dap_adapter_cancel: ["id"],
      dap_adapter_remove: ["request"],
      // Phase B5.
      tasks_list: ["query"],
      task_run: ["request"],
      tools_list: ["query"],
      tool_get: ["id"],
      tool_run: ["id", "request"],
      tool_consent: ["request"],
      convert_capabilities: [],
      convert: ["request"],
      security_scan: ["query"],
      recipes_list: ["query"],
      recipe_get: ["id"],
      recipe_run: ["id", "request"],
      // Phase B8.7: projects, clones/scrapbooks and the RecordView scaffold/vend jobs.
      projects_list: [],
      project_create: ["request"],
      project_rebuild: ["id", "request"],
      project_update: ["id", "request"],
      project_delete: ["id"],
      project_licence_bundle: ["id", "request"],
      clones_list: [],
      clone_create: ["request"],
      clone_pull: ["name", "request"],
      clone_checkout: ["name", "request"],
      clone_delete: ["name"],
      scrapbooks_list: [],
      scrapbook_get: ["id"],
      scrapbook_create: ["request"],
      scrapbook_delete: ["id"],
      scrapbook_report: ["id", "format"],
      library_scaffold: ["request"],
      library_vend: ["id", "request"],
      // Schema revision 32: tags, worktrees and submodules.
      git_tags: ["query"],
      git_tag_create: ["request"],
      git_tag_delete: ["request"],
      git_worktrees: ["query"],
      git_worktree_add: ["request"],
      git_worktree_remove: ["request"],
      git_worktree_prune: ["request"],
      git_submodules: ["query"],
      git_submodule_init: ["request"],
      git_submodule_update: ["request"],
      git_submodule_sync: ["request"],
      // Schema revision 33: merge conflict resolution.
      git_conflicts: ["query"],
      git_conflict: ["query"],
      git_conflict_resolve: ["request"],
      git_conflict_action: ["request"],
      git_conflict_abort: ["request"],
      git_conflict_continue: ["request"],
      // Schema revision 43: the in-app start verbs and revert.
      git_operation: ["request"],
      git_revert: ["request"],
      // Schema revision 22: the computer-use proxies (the shell command signatures are the
      // generated metadata: `query` for the typed queries, `request` for the bodies).
      computer_tree: ["query"],
      computer_screenshot: ["query"],
      computer_action: ["request"],
      computer_type: ["request"],
      computer_key: ["request"],
      computer_wait: ["request"],
      computer_audit: ["query"],
    };
    for (const spec of specs) {
      if (spec.name === "events_subscribe" || spec.name === "events_unsubscribe") {
        continue;
      }
      if (spec.name === "document_save") {
        continue;
      }
      const expected = expectedArgs[spec.name] ?? [];
      const actual = calls.find((call) => call.command === spec.name)?.args ?? {};
      expect(keysOf(actual), `argument keys for ${spec.name}`).toEqual([...expected].sort());
    }
    // The raw-body save round-trips its text through the transport untouched and percent-encodes
    // the metadata header (a non-ASCII path must survive an ASCII header).
    expect(saveCalls).toHaveLength(1);
    expect(Array.from(saveCalls[0]?.bytes ?? new Uint8Array())).toEqual([0x61]);
    expect(saveCalls[0]?.headers["x-codedon-save-meta"]).toContain("%22path%22");
  });

  it("the event subscription goes through the two channel commands", () => {
    // A `Channel` cannot be typed through the plain client without leaking Tauri types, so the
    // stream is the transport's job. Assert the registry has both commands and the transport
    // invokes them by name.
    const names = specs.map((spec) => spec.name);
    expect(names).toContain("events_subscribe");
    expect(names).toContain("events_unsubscribe");
    const transportSource = readFileSync(
      resolve(import.meta.dirname, "..", "transport.ts"),
      "utf8",
    );
    expect(transportSource).toContain('"events_subscribe"');
    expect(transportSource).toContain('"events_unsubscribe"');
  });

  it("maps a rejection into the one error shape", async () => {
    const recorded = createRecordingTransport();
    const client = createCommandClient({
      ...recorded.transport,
      async invoke() {
        throw {
          ok: false,
          code: "engine_not_ready",
          message: "the engine is restarting",
          retryable: true,
        };
      },
    });
    await expect(client.engineStatus()).rejects.toMatchObject({
      code: "engine_not_ready",
      retryable: true,
    });
  });
});
