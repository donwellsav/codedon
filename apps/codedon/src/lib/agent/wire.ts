/**
 * The agent panel's wire types (schema revision 6/7).
 *
 * These mirror `codedon_api::agents` / `receipts` / `mcp` field for field. They are hand-written for
 * the same reason step 9's terminal types are: those Rust modules are not part of the ts-rs export
 * set yet (the export set is a projection with golden-backed tests), and the panel must not invent a
 * shape the engine does not send. A wire change shows up here as a TypeScript error in the panel
 * model's tests, which build rows from contract-shaped fixtures.
 */

import type { JobView } from "../api/generated/JobView";

export type AgentPolicy = "read-only" | "workspace-write" | "full";
export type AgentSessionState = "starting" | "idle" | "prompting" | "halted" | "exited" | "closed";
export type SandboxTier = "t0" | "t1" | "t2" | "t3" | "t4";
export type QueueState = "queued" | "sending" | "sent" | "failed";
export type QueuePhase = "idle" | "draining" | "halted";
export type TurnStopReason =
  "end_turn" | "max_tokens" | "refusal" | "cancelled" | "error" | "other";
export type AgentPermissionDecision = "allow_once" | "allow_always" | "deny";

export interface AgentTurnView {
  id: string;
  seq: number;
  started_at: string;
  stop_reason?: TurnStopReason;
  cancel_requested: boolean;
}

export interface AgentQueueItemView {
  id: string;
  text: string;
  chars: number;
  position: number;
  state: QueueState;
  attempts: number;
  next_attempt?: string;
  retry_after_ms: number;
  error?: string;
  created_at: string;
  updated_at: string;
}

export interface AgentQueueView {
  items: AgentQueueItemView[];
  count: number;
  queued: number;
  failed: number;
  sent: number;
  max: number;
  phase: QueuePhase;
  halted_reason?: string;
}

export interface AgentPermissionOptionView {
  option_id: string;
  name: string;
  kind: string;
}

export interface AgentPermissionView {
  request_id: string;
  category: string;
  inside_cwd: boolean;
  tool_kind?: string;
  tool_title: string;
  locations: string[];
  options: AgentPermissionOptionView[];
  at: string;
}

export interface AgentAppliedLimits {
  active_process_limit?: number;
  job_memory_bytes?: number;
  per_process_cpu_seconds?: number;
  working_set_bytes?: number;
  kill_on_close: boolean;
  limitations: string[];
}

export interface AgentSessionView {
  id: string;
  workspace?: string;
  harness: string;
  adapter: string;
  cwd: string;
  root: string;
  policy: AgentPolicy;
  sandbox: string;
  tier: SandboxTier;
  state: AgentSessionState;
  acp_session?: string;
  exit_code?: number;
  exit_reason?: string;
  created_at: string;
  updated_at: string;
  last_activity: string;
  resume_mode?: string;
  model?: string;
  reasoning_effort?: string;
  worktree_branch?: string;
  turn?: AgentTurnView;
  queue: AgentQueueView;
  pending_permissions: AgentPermissionView[];
  limits: AgentAppliedLimits;
}

export interface AgentSessionsResponse {
  sessions: AgentSessionView[];
  limit: number;
}

export interface AgentSessionResponse {
  session: AgentSessionView;
}

export interface AgentQueueResponse {
  queue: AgentQueueView;
}

export interface AgentQueueEditResponse {
  item: AgentQueueItemView;
  queue: AgentQueueView;
}

export interface AgentQueueRemoveResponse {
  removed: AgentQueueItemView;
  position: number;
  queue: AgentQueueView;
}

export interface AgentQueueRetryResponse {
  started: boolean;
  item: AgentQueueItemView;
  queue: AgentQueueView;
}

export interface AgentQueueClearResponse {
  cleared: number;
  queue: AgentQueueView;
}

export interface AgentPermissionsResponse {
  permissions: AgentPermissionView[];
}

export interface AgentEventView {
  seq: number;
  ts: string;
  kind: "status" | "update" | "permission" | "error" | "tool" | "queue" | "turn";
  payload: Record<string, unknown>;
}

export interface AgentEventsMeta {
  dropped: number;
  emitted: number;
  first_seq: number;
  last_seq: number;
  count: number;
  gap: boolean;
  persist_error?: string;
}

export interface AgentTurnPermissionView {
  request_id: string;
  decision: string;
  policy_sha256: string;
  nonce: string;
}

export interface AgentTurnToolCallView {
  id: string;
  kind?: string;
  title: string;
  status: string;
  locations: string[];
  raw_input_sha256?: string;
  permission?: AgentTurnPermissionView;
}

export interface AgentTurnPlanView {
  revision: number;
  title: string;
  steps: string[];
  approved_at: string;
}

export interface AgentTurnEvidenceView {
  session: string;
  harness: string;
  adapter_version: string;
  policy: string;
  tier: string;
  turn_id: string;
  started_at: string;
  ended_at: string;
  stop_reason: string;
  status: string;
  prompt_sha256: string;
  transcript_path: string;
  transcript_lines: number;
  transcript_sha256: string;
  tool_calls: AgentTurnToolCallView[];
  changed_paths: string[];
  attribution: string;
  plan?: AgentTurnPlanView;
}

export interface AgentPolicyReplayItem {
  tool_call_id: string;
  title: string;
  tool_kind?: string;
  category: string;
  inside_cwd: boolean;
  observed_decision?: string;
  proposed_route: string;
  reason: string;
}

export interface AgentPolicyReplayResponse {
  policy: string;
  items: AgentPolicyReplayItem[];
  note: string;
}

export interface AgentCheckpointFileView {
  path: string;
  status: string;
  insertions: number;
  deletions: number;
}

export interface AgentCheckpointPreviewResponse {
  available: boolean;
  files: AgentCheckpointFileView[];
  created: string[];
  truncated: boolean;
  skipped: number;
  note: string;
}

export interface AgentCheckpointUndoResponse {
  restored: string[];
  created_kept: string[];
  removed: string[];
  skipped: number;
  note: string;
}

export interface AgentTurnEvidenceResponse {
  evidence?: AgentTurnEvidenceView;
}

export interface AgentEventsResponse {
  events: AgentEventView[];
  meta: AgentEventsMeta;
}

export type AgentPlanState = "draft" | "approved" | "started";

export interface AgentPlanStep {
  id: string;
  text: string;
}

export interface AgentPlan {
  session: string;
  revision: number;
  title: string;
  steps: AgentPlanStep[];
  state: AgentPlanState;
  created_at: string;
  updated_at: string;
  approved_at?: string;
  started_at?: string;
  turn_id?: string;
}

export interface AgentPlanResponse {
  plan?: AgentPlan;
}

export interface AgentPlanStepInput {
  id?: string;
  text: string;
}

export interface AgentPlanWriteRequest {
  expected_revision?: number;
  title: string;
  steps: AgentPlanStepInput[];
}

export interface AgentPlanApproveRequest {
  revision: number;
}

export interface AgentPlanStartRequest {
  revision: number;
  queue: boolean;
}

export interface AgentPlanStartResponse {
  plan: AgentPlan;
  prompt: AgentPromptResponse;
}

export interface AgentPromptRequest {
  text: string;
  queue?: boolean;
  request_id?: string;
}

export interface AgentPromptResponse {
  turn_id?: string;
  queued?: AgentQueueItemView;
  deduplicated: boolean;
  unsent: number;
}

export interface AgentCancelResponse {
  cancel_requested: boolean;
}

export interface AgentStartRequest {
  harness: string;
  workspace: string;
  policy: AgentPolicy;
  staged?: boolean;
  resume?: { mode: "load" | "resume" | "replay"; acp_session?: string };
  model?: string;
  reasoning_effort?: string;
  isolation?: AgentIsolation;
}

export type AgentIsolation = "staged" | "worktree";

export interface AgentHarnessCapabilities {
  load_session: boolean;
  resume: boolean;
  mcp_config: boolean;
  subagents: boolean;
}

export interface AgentHarnessView {
  id: string;
  detected: boolean;
  adapter_path?: string;
  cli_version?: string;
  version_timeout: boolean;
  detail: string;
  capabilities: AgentHarnessCapabilities;
  models?: string[];
  default_model?: string;
  reasoning_efforts?: string[];
  default_reasoning_effort?: string;
}

export interface AgentHarnessesResponse {
  harnesses: AgentHarnessView[];
}

export interface AgentProbeRow {
  id: string;
  expected: string;
  observed: string;
  pass: boolean;
  detail: string;
}

export interface AgentProbeResponse {
  rows: AgentProbeRow[];
  tier: SandboxTier;
  backend: string;
  capabilities: { fs: boolean; network_denied: boolean; process_limits: boolean };
  limitations: string[];
  measured_at: string;
}

export interface AgentTierView {
  tier: SandboxTier;
  name: string;
  available: boolean;
  reason?: string;
}

export interface AgentTiersResponse {
  tiers: AgentTierView[];
}

export interface AgentPolicyLimits {
  policy: AgentPolicy;
  processes: number;
  memory_bytes: number;
  cpu_seconds?: number;
}

export interface AgentLimitsResponse {
  policies: AgentPolicyLimits[];
  sessions_per_workspace: number;
  turn_clock_s: number;
  pending_permission_deadline_s: number;
  queue_max: number;
  queued_chars_max: number;
  direct_chars_max: number;
  stage_max_files: number;
  stage_max_bytes: number;
}

export interface AgentStageResponse {
  changed: string[];
  stage: string;
}

export type ReceiptVerdict =
  "verified" | "partial" | "unverified" | "contradicted" | "unassessable";

export interface ReceiptSummary {
  id: string;
  verdict: ReceiptVerdict;
  intent: string;
  claim: string;
  created_at: string;
  sealed_at?: string;
  signing: string;
}

export interface ReceiptListResponse {
  receipts: ReceiptSummary[];
}

export interface ReceiptGetResponse {
  receipt: Record<string, unknown>;
  derived: Record<string, unknown>;
  matches_stored: boolean;
}

export interface ReceiptVerifyResponse {
  state: ReceiptVerdict;
  matches_stored: boolean;
  reasons: string[];
}

export interface ReceiptExportResponse {
  statement: Record<string, unknown>;
  dsse: Record<string, unknown>;
  vsa?: Record<string, unknown>;
}

export interface ReceiptCreateRequest {
  workspace: string;
  session?: string;
  turn?: string;
  claim: {
    outcome: string;
    kind: string;
    truth_condition: string;
    required_checks?: string[];
  };
}

export interface McpToolListDigest {
  count: number;
  digest: string;
}

export interface McpStatusResponse {
  mounted: boolean;
  endpoint: string;
  tool_digest: string;
  tools: number;
  resources: number;
  templates: number;
  refusals: string[];
}

export interface McpVerifyResponse {
  era: "legacy" | "modern";
  protocol_version: string;
  tools: number;
  tool_digest: string;
  resources: number;
  templates: number;
  latency_ms: number;
  instructions_version: string;
}

// ── phase B8.8: the terminal-agent workflow wire types ───────────────────────────────────────
//
// Mirrors `codedon_api::agents_workflow` field for field (the same hand-written projection as the
// rest of this file). The hunk types are the existing `codedon_api::git` ones, imported from the
// SCM wire module so review and git cannot disagree about a hunk.

export interface AgentPresetMcpView {
  supported: boolean;
  kind: string;
  scope: string;
  file?: string;
  global_file?: string;
  launch_args: string[];
  note?: string;
}

export interface AgentPresetResumeView {
  mode: string;
  argv: string[];
  reason?: string;
}

export interface AgentPresetView {
  id: string;
  name: string;
  program: string;
  detected: boolean;
  path?: string;
  version?: string;
  version_timeout: boolean;
  args_default: string[];
  docs: string;
  tui: boolean;
  mcp: AgentPresetMcpView;
  resume: AgentPresetResumeView;
  /** The exact fresh-launch argv (program/shim plus the documented MCP injection when wired). */
  launch_argv: string[];
  /** The project config file the launch injection points at, when the CLI documents one. */
  mcp_config_file?: string;
  /** True only when that file exists, parses, and carries the `codedon` server entry. */
  mcp_wired: boolean;
}

/** `GET /v1/agents/presets` query. */
export interface AgentPresetsQuery {
  workspace?: string | undefined;
  /** Bypass the bounded detection cache (the Refresh button). */
  refresh?: boolean | undefined;
}

/** The detection-cache metadata (`cached` rows are never painted as a fresh probe). */
export interface AgentPresetDetectionView {
  cached: boolean;
  age_ms?: number;
  ttl_ms: number;
  stale: boolean;
  error?: string;
}

export interface AgentPresetsResponse {
  presets: AgentPresetView[];
  detection: AgentPresetDetectionView;
}

export interface AgentMcpServerView {
  program: string;
  args: string[];
  env: Record<string, string>;
  source: string;
}

export interface AgentMcpSnippetView {
  preset: string;
  format: string;
  scope: string;
  path?: string;
  content: string;
  written: boolean;
}

export interface AgentMcpResponse {
  server: AgentMcpServerView;
  snippets: AgentMcpSnippetView[];
}

export interface AgentConfigRequest {
  preset: string;
  workspace: string;
  scope?: string;
  confirm: "write" | "snippet";
  overwrite: boolean;
}

export interface AgentConfigResponse {
  preset: string;
  scope: string;
  written: boolean;
  path?: string;
  backup?: string;
  merged: boolean;
  unchanged: boolean;
  content: string;
  format: string;
  note?: string;
}

export interface AgentReviewSummaryView {
  branch?: string;
  total: number;
  staged: number;
  unstaged: number;
  insertions: number;
  deletions: number;
  check_hint?: string;
}

export interface AgentReviewQuery {
  workspace: string;
}

export interface AgentReviewRowView {
  path: string;
  old_path?: string;
  status: string;
  staged: boolean;
  added: number;
  removed: number;
  agent_session?: string;
  agent_session_confidence?: "confirmed" | "likely";
  agent_session_source?: string;
}

export interface AgentReviewResponse {
  workspace: string;
  summary: AgentReviewSummaryView;
  rows: AgentReviewRowView[];
  total_rows: number;
  truncated: boolean;
  attribution_note: string;
  generated_at: string;
}

export interface AgentAdapterView {
  id: string;
  name: string;
  package: string;
  pin: string;
  installed: boolean;
  path?: string;
  version?: string;
  install_hint: string;
  docs: string;
}

export interface AgentAdaptersQuery {
  workspace?: string;
}

export interface AgentAdaptersResponse {
  adapters: AgentAdapterView[];
  npm: boolean;
  install_dir: string;
  note: string;
}

export interface AgentInstallRequest {
  adapter: string;
  workspace: string;
}

export interface AgentInstallResponse {
  adapter: string;
  /** The durable B3 job that runs the pinned npm argv (poll `/v1/jobs/{id}` for its progress). */
  job: JobView;
  /** The exact argv the job runs (`npm` program first). */
  command: string[];
  install_dir: string;
  npm: boolean;
  note: string;
}

export interface AgentHistoryQuery {
  workspace?: string;
  limit: number;
}

export interface AgentHistoryRowView {
  session: string;
  workspace?: string;
  harness: string;
  adapter: string;
  policy: string;
  root: string;
  state: string;
  created_at: string;
  updated_at: string;
  exit_code?: number;
  turns: number;
  last_stop?: string;
  acp_session?: string;
  live: boolean;
  resumable: boolean;
}

export interface AgentHistoryResponse {
  rows: AgentHistoryRowView[];
  live: number;
}

export interface AgentSessionHistoryResponse {
  session: string;
  events: AgentEventView[];
  truncated: boolean;
  live: boolean;
}

export interface AgentHistoryResumeRequest {
  mode: "load" | "resume" | "replay";
  staged?: boolean;
}

export interface AgentReceiptDraftRequest {
  workspace: string;
  command: string;
  cwd?: string;
  exit_code: number;
  output: string;
  started_at?: string;
  ended_at?: string;
}

export interface AgentReceiptDraftView {
  status: string;
  verified: boolean;
  command: string;
  cwd: string;
  exit_code: number;
  output_sha256: string;
  output_bytes: number;
  output_truncated: boolean;
  started_at?: string;
  ended_at?: string;
  note: string;
}

export interface AgentReceiptDraftResponse {
  draft: AgentReceiptDraftView;
}

// ── verification objects (schema revision 50) ────────────────────────────────────────────────

export interface VerificationCheckRequest {
  id: string;
  argv: string[];
  cwd?: string;
  timeout_s?: number;
}

export interface VerificationRequest {
  workspace: string;
  paths?: string[];
  checks?: VerificationCheckRequest[];
}

export interface VerificationPathView {
  path: string;
  before_digest?: string;
  after_digest?: string;
  state: "unchanged" | "changed" | "created" | "deleted" | "unreadable";
}

export interface VerificationCheckView {
  id: string;
  argv: string[];
  cwd: string;
  status: "passed" | "failed" | "timeout" | "not_run";
  exit_code?: number;
  duration_ms: number;
  output_sha256: string;
  output_tail: string;
}

export interface VerificationView {
  id: string;
  workspace: string;
  created_at: string;
  finished_at: string;
  verdict: "passed" | "failed" | "unstable" | "not_run";
  paths: VerificationPathView[];
  checks: VerificationCheckView[];
  receipt?: string;
  limitations: string[];
}

export interface VerificationResponse {
  verification: VerificationView;
}

export interface VerificationListResponse {
  verifications: VerificationView[];
}

export interface VerificationAttachRequest {
  receipt: string;
}

// ── engine-mediated egress (schema revision 51) ──────────────────────────────────────────────

export type EgressMode = "online" | "offline";

export interface EgressEntryView {
  seq: number;
  at: string;
  operation: string;
  target?: string;
  decision: "allowed" | "refused";
  mode: EgressMode;
  reason?: string;
}

export interface EgressStatusResponse {
  mode: EgressMode;
  entries: EgressEntryView[];
  limitations: string[];
}

export interface EgressModeRequest {
  offline: boolean;
}

export interface EgressLedgerResponse {
  entries: EgressEntryView[];
  retained: number;
}
