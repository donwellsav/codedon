# codedon `/v1` contract changelog

One section per `schema_revision`, in order. Every section heading is exactly
`## schema_revision N`; the contract test refuses a current revision with no section.

A revision records *what changed on the wire*, not why the feature was built (that is the
scaffold evidence and the ADR record). Additive changes still take a revision because clients
are fail-closed on unknown event types and error codes.

## schema_revision 1

Initial `/v1` contract, scaffold step 2 (`codedon-model` + `codedon-api`).

- ids: prefixed UUID ids `ws-`, `sess-`, `rcpt_`, `job-`, `evt_` (transparent strings).
- paths: canonical `AbsolutePath` / `RootRelativePath` / `FileUri` strings; Windows drive
  uppercase, UNC, reserved-name and trailing dot/space refusal; `..` never representable in a
  relative path.
- timestamps: RFC 3339 UTC with millisecond precision.
- files: `FileEntry` / `FileKind` / `FileMeta` / `FileDigest`, list/stat/read/write/rename
  request and response types with `base_digest` conditional writes.
- workspaces: list/get/create/open/close request and response types around the `Workspace`
  summary.
- events: `EventEnvelope` (`id`, `seq`, `type`, `workspace`, `ts`, `payload`), the closed
  14-value `EventType` vocabulary, four typed payload families, SSE frame and replay shapes.
- errors: 37-value `ErrorCode` vocabulary and the `{ok:false, code, message, details?}`
  envelope with the documented HTTP status mapping.
- health: `HealthResponse` carrying the contract identity and engine process facts.
- routes: 13 route templates under `/v1`.

## schema_revision 2

Scaffold step 3 (`codedond`): the lifecycle route the CLI and the Tauri shell stop the engine with.

- `POST /v1/shutdown` — a `ShutdownResponse {ok, state}` (`202 Accepted`). Authenticated and
  contract-headered like every route except `GET /v1/health`; it replaces "kill the pid" with an
  authenticated request, so there is no pid-signalling code path at all (research §7.1, E6).
- routes: 14 route templates under `/v1` (was 13).

## schema_revision 3

Scaffold step 5 (`codedon-core`): the event/gap contract, the trust flow, and the two additive file
flags the UI needs to stop re-implementing product rules in TypeScript (research §11.6 / E26/E36).

- **`SseGap` frame + `GapReason`** — the event stream and the JSON replay can now report a **typed**
  gap instead of silence. `GapReason` is a closed six-value enum (`replay_window_exceeded`,
  `engine_restarted`, `dropped`, `watcher_rescan`, `watcher_overflow`, `rescan_required`);
  `SseGap` carries `id`, `reason`, and the optional `oldest_id`, `newest_id`, `dropped`, `detail`.
  A gap is rendered as `event: gap` with its own `EventId` (so `Last-Event-ID` replays it like any
  event) and is returned typed in `EventsReplayResponse.gap`.
- **`EventsReplayResponse.gap`** — additive optional field; absent means the replay is contiguous
  from the cursor.
- **`POST /v1/workspaces/{id}/trust`** — the trust-grant flow (`WorkspaceResponse` with
  `trusted: true`). Trust was previously create-time only, which could not express "open an
  untrusted folder, then trust it". The route is audited (a Tier-0 write).
- **`FileMeta.sensitive`** (bool, default false, omitted when false) — the secret classifier's
  verdict for an entry, so the UI can warn without duplicating the rules.
- **`FileEntry.ignored`** (bool, default false, omitted when false) — the workspace's ignore
  matcher's verdict for a listing row, so the UI can dim instead of hide.
- **The event cursor is an `EventId`** (`evt_<uuidv7>`), per commits from step 2; step 5 implements
  it end-to-end. `EventStreamQuery.types`/`EventsReplayQuery.types` are a **comma-separated** list on
  the query wire (`types=file.changed,file.renamed`), not repeated parameters — `serde_urlencoded`
  cannot build a `Vec` from either, so the type now accepts the string form as well as the JSON array.
- **`CoreHealth`** in `GET /v1/health` — optional additive counters (registered/open workspaces,
  event-ring entries/bytes, subscribers, watcher roots and a degraded flag) so `codedond doctor`
  and a support bundle can show the registry/watcher/ring state without reading engine memory.
- routes: 15 route templates under `/v1` (was 14).

## schema_revision 5

Scaffold step 8 (`codedon-index` + `codedon-lsp`): the code index, the three search surfaces, and
the language-server client surface (research E91).

- **index**: `GET /v1/index/status` (`IndexStatusResponse`: lifecycle `state`, counters, analyzer
  identity, caps) and `POST /v1/index/rebuild` (`IndexRebuildResponse`, `202`, idempotent).
- **search**: `POST /v1/search/content` (`ContentSearchRequest` → `ContentSearchResponse` with
  `bm25`-ranked file hits and bounded snippets), `GET /v1/search/symbols`
  (`SymbolSearchQuery` → `SymbolSearchResponse`) and `GET /v1/search/paths`
  (`PathSearchQuery` → `PathSearchResponse`, candidates only — the UI ranks them because
  `nucleo`/`nucleo-matcher` are MPL-2.0 and banned).
- **lsp**: `GET /v1/lsp/servers`, `POST /v1/lsp/servers/{id}/restart`, `POST /v1/lsp/request`
  (one method hop: hover/completion/signature/definition/references/documentSymbol/formatting,
  positions **always UTF-16**), `POST /v1/lsp/did_open|did_change|did_close`, and the edit-safety
  pair `POST /v1/lsp/edit/preview` → `LspEditPlanView` (single-use plan id, per-file
  `base_sha256`, refused targets) and `POST /v1/lsp/edit/apply` → `LspEditApplyResponse`.
- **event types**: 7 additions to the closed vocabulary — `index.progress`, `index.ready`,
  `index.rebuilt`, `index.limit`, `lsp.server_changed`, `lsp.diagnostics`, `lsp.progress` — with
  the `IndexEventPayload` and `LspEventPayload` bodies (diagnostic ranges are UTF-16).
- **error codes**: 11 additions — `index_not_ready` (409), `index_limit` (409),
  `search_query_invalid` (422), `lsp_server_not_found` (404), `lsp_server_failed` (502),
  `lsp_timeout` (504), `lsp_cancelled` (409), `lsp_capability_missing` (422),
  `lsp_edit_stale` (409), `lsp_edit_target_refused` (403), `lsp_edit_plan_expired` (409).
- routes: 40 route templates under `/v1` (was 27).
- **Deliberately not in this revision**: DAP routes/events/codes (step 8b, research E85), resource
  operations inside an edit plan (refused with `resource_operation_unsupported` until the boundary
  has a rolled-back create/delete primitive), and a shell-facing `POST /v1/lsp/cancel` (the engine
  cancels by observing the HTTP request drop, which is the same `$/cancelRequest` path with a
  stronger guarantee).

## schema_revision 4

Scaffold step 7 (`codedon-document` + the CodeMirror 6 editor): the editor seam. This is the first
revision with a **raw-body** write and the first whose read cap is the large-file tier cap; the
revision-3 file routes are unchanged and keep working for non-editor callers.

- **`POST /v1/documents/open`** — read + decode + metadata in one call: `DocumentOpenResponse`
  carries the buffer `document_id`, the file `entry` (digest of the **file bytes**), the decoded
  normalized `content`, the RLE `eol_map`, the dominant `line_separator` and `DocumentMeta`
  (`encoding`, `bom`, `eol`, `lossy`, `writable`, `tier`, `tier_reasons`, `line_count`,
  `line_index_ready`). Files up to the T2 cap (64 MiB) open fully; T3 returns `truncated: true`
  with no content.
- **`PUT /v1/documents/save`** — the save protocol: `DocumentSaveRequest` carries the decoded
  `text`, the encoding decision (`encoding`, `bom`, `eol_map`), the session `revision` and the
  `base_digest`. The engine re-encodes, re-decodes to verify, and writes atomically. A stale base
  is the existing `file_conflict` (409) with `details.kind ∈ {external, base, deleted}` — no new
  error code.
- **`POST /v1/documents/merge`** — three-way merge of the engine's base, the request's `ours` and
  the disk's version. `DocumentMergeResponse` returns structured `MergeRegion`s (line spans plus
  each side's text, `resolution`, `merged_text` for resolvable regions) and a **200** body when
  `conflicted` — conflicts are data, not an error. `coarse` is the honest fallback when the engine's
  time/line budget is exceeded.
- **`POST /v1/documents/close`** — releases the engine's bounded per-buffer session (the state that
  makes `conflict_base` decidable).
- **`POST /v1/documents/convert`** — the explicit encoding conversion ("save as UTF-8"), the only
  way out of a legacy encoding; a conditional write like save.
- **`GET /v1/documents/window`** — the streamed read for T3: a bounded, line-aligned byte window
  (`DocumentWindowResponse.start_byte`/`next_byte`/`eof`/`lines`) without a full-file read.
- **`ErrorCode` additions** (closed vocabulary): `file_encoding_unmappable` (the text cannot be
  represented in the file's own encoding), `invalid_utf16` (a lone surrogate or a split pair was
  refused at its offset) and `file_tier_exceeded` (over the document cap; refused **before** any
  write, never truncated). Status `422`/`422`/`413`.
- **New types**: `DocumentMeta`, `DocumentOpenQuery`/`Response`, `DocumentSaveRequest`/`Response`,
  `DocumentMergeRequest`/`Response`, `MergeRegion`, `LineSpan`, `DocumentCloseRequest`/`Response`,
  `DocumentConvertRequest`/`Response`, `DocumentWindowQuery`/`Response`.
- routes: 21 route templates under `/v1` (was 15).

## schema_revision 6

Scaffold step 10 (`codedon-agents`, `codedon-receipt`, `codedon-mcp`, contract revision 6): the
agent stack — ACP v1 sessions, the engine-side prompt queue/outbox, the permission bridge, the
transcript cursor, the staged-copy operations, the receipt surface and the dual-era MCP mount.

- **agents**: 23 routes under `/v1/agents/*` — sessions (list/start/get/close/restart), prompts,
  cancel, the transcript cursor (`GET …/events?since=`), the queue (get/edit/remove/reorder/retry/
  clear), permission cards (list/answer), the staged copy (diff/apply/discard), and the registry/
  probe/tier/limits facts. Wire types: `AgentSessionView`, `AgentTurnView`, the `AgentQueue*`
  family, `AgentPermission*`, `AgentAppliedLimits`, `AgentStartRequest`, `AgentPromptRequest`/
  `Response`, `AgentEvents*`, `AgentHarness*`, `AgentProbe*`, `AgentTier*`, `AgentLimits*`,
  `AgentStageResponse`, `AgentSessionResponse`, `AgentCancelResponse`.
- **receipts**: 6 routes — `GET/POST /v1/receipts`, `GET /v1/receipts/{id}`,
  `POST /v1/receipts/{id}/verify|export|sign`. The receipt/1 document is carried as **opaque
  JSON** (`codedon-receipt` owns it) and wrapped in `ReceiptSummary`, `ReceiptListResponse`,
  `ReceiptCreateRequest`, `ReceiptClaimRequest`, `ReceiptGetResponse`, `ReceiptVerifyResponse`,
  `ReceiptExportResponse`, `ReceiptSignRequest`/`Response`.
- **mcp**: `GET/POST /v1/mcp` (the Streamable HTTP mount; its body is MCP JSON-RPC, not these
  types) and `POST /v1/mcp/verify`, which spawns the real stdio binary and reports the negotiated
  era/version, the tool count and digest, the resource/template counts, and the measured latency
  (`McpVerifyResponse`, `McpStatusResponse`, `McpToolListDigest`, `McpEra`).
- **error codes**: 32 additions — 22 `agent_*` (session/cap/turn/queue/retry/load/protocol/
  adapter/install/stage/policy), 4 `receipt_*` and `mcp_unavailable`, with their HTTP statuses
  (404/409/413/422/429/502/503).
- **events**: unchanged in this revision. The transcript is read from the cursor route; the
  engine reuses the existing closed `agent.*` event family for SSE wake-ups rather than adding a
  second event vocabulary (recorded in `docs/scaffold-step10-evidence.md` §Limits).
- routes: 66 route templates under `/v1` (was 34).

## schema_revision 7

Scaffold step 10 hand-off (the engine mounts revision 6's routes; the terminal MCP tools land):
the engine's bounded terminal proxy over the step-9 daemon client.

- **terminal**: 5 routes — `GET /v1/terminal/sessions`, `GET /v1/terminal/sessions/{id}/screen`,
  `POST /v1/terminal/sessions/{id}/input`, `POST /v1/terminal/sessions/{id}/wait`,
  `DELETE /v1/terminal/sessions/{id}`. These exist because an out-of-process MCP agent cannot use
  step 9's shell IPC path: the engine is the only writer, through `codedon-terminal`'s
  `ControlClient`. Wire types: `TerminalListQuery`/`TerminalListResponse`/`TerminalSessionView`,
  `TerminalReadQuery`/`TerminalReadResponse`, `TerminalSendRequest`/`TerminalSendResponse`,
  `TerminalWaitFor`/`TerminalWaitRequest`/`TerminalWaitResponse`,
  `TerminalCloseQuery`/`TerminalCloseResponse`.
- **the honesty rules are the daemon client's**: `input_accepted` is not a turn-started claim;
  `wait.satisfied:false` with `reason:"timeout"` is a result; `read.truncated` and
  `next_offset` are the cursor; `send` refuses a permission-shaped menu by default
  (`guard_confirmation:true`).
- **agents**: the pending-permission list gets its own response type (`AgentPermissionsResponse`)
  rather than an untyped array; the answer route stays `204 No Content`.
- **error codes**: unchanged — the proxy reuses `unavailable` (no daemon), `not_found` (no such
  session), `invalid_request` (bad geometry/text) and `agent_policy_denied` (the confirmation
  guard), so no new closed-vocabulary value is added.
- routes: 71 route templates under `/v1` (was 66).

## schema_revision 8

Phase B1 (`codedon-library`, PARITY.md B1): the library consumer's wire surface. The library is a
read-only consumer of the old product's generated data — there is no import, no migration and no
copy of the 76 MB payload, so this revision adds routes, types and error codes, never a schema
migration.

- **read routes**: `GET /v1/library/status`, `/v1/library/entries` (the old `/api/library` ranking
  and facets, typed), `/v1/library/entries/{id}` (the old `/api/scrap/{id}` record),
  `/v1/library/entries/{id}/file`, `/v1/library/entries/{id}/context`, `/v1/library/evidence`,
  `/v1/library/plan` (a need projected to ranked candidates and the nearest starter bundle),
  `/v1/library/bundles`, `/v1/library/formats`, `/v1/library/claims`, `/v1/library/attribution`,
  and the report metadata `GET /v1/library/report` with the three artifacts
  `/v1/library/report.{pdf,html,md}` (`ETag` is the report digest).
- **write routes**: `POST /v1/library/entries/{id}/copy` and `POST /v1/library/licence-bundle`
  (targets must be inside a registered workspace; `NOASSERTION` records are refused with their
  note), plus `POST /v1/library/verify` (an explicit, bounded re-hash; 55.6 s cold for 4,518
  files measured on the build host).
- **wire types**: `LibraryStatusResponse` (`LibraryEntryCounts`, `LibraryLicenceSummary`,
  `LibraryVerifySummary`, `LibraryReportStatus`), `LibrarySearchQuery`/`Response`
  (`LibraryEntryRow`, `LibraryFacets`, `LibraryCounts`), `LibraryRecordResponse` with the typed
  `LibraryPublicEntry` (21 fields + build), `LibraryBuildInfo`, `LibrarySource`,
  `LibraryLicenseEvidence`/`LibraryLicenseFile`, `LibraryRisk`, `LibraryLimitations`,
  `LibraryFriction`, `LibraryPayloadSummary` and `LibraryClosureMember`; `LibraryFileQuery`/
  `Response`; `LibraryContextQuery`/`Response`; `LibraryPlanQuery`/`Response` with
  `LibraryPlanBundle`; `LibraryEvidenceQuery`/`Response`; the bundle,
  format, claims and attribution views; `LibraryReportResponse`; the copy and licence-bundle
  requests/responses; `LibraryVerifyRequest`/`Response`. All library types live in
  `codedon-api::library` — no library type enters `codedon-model` (architecture §15 R15).
- **semantic differences, recorded**: the old route answered `{ok:true,…}`; every route here uses
  the one `/v1` envelope (typed body, `{error:{code,…}}` on failure). `GET /entries` sorts the
  **whole filtered set** server-side (`sort=relevance|title|id|kind|status`) instead of sorting
  the returned page client-side — a deliberate fix for the old pager bug where a clamped limit
  made later pages unreachable (research §5.4). Paging derives from `returned`, not the requested
  limit. The ranker, facets, empty-query highlight ordering, record projection and payload digest
  are byte-for-byte the old semantics (gate G2 compares them against the old Python ranker).
- **error codes**: 14 additions — `library_not_configured` (503), `library_unsupported` (422),
  `library_unreadable` (500), `library_drifted` (409), `unknown_scrap` (404), `invalid_scrap_id`
  (422), `secret_file` (403), `binary_file` (415), `too_many_ids` (422),
  `licence_not_permitted` (403), `target_outside_workspace` (403), `library_tool_not_in_build`
  (501), `verify_in_progress` (409), `report_pdf_unavailable` (501).
- **deliberately not in this revision**: `library_vend`/`library_scaffold` and their job tools
  (they need the step-5b job runner; B1b/B5), the compiled `fmt_*` tools (B5), and the repo-scraper
  tools (their own phase). A library build refuses those with a message naming the phase; the
  no-cut ledger in `docs/scaffold-phase-b1-evidence.md` records it.
- routes: 89 route templates under `/v1` (was 71).

## schema_revision 9

Phase B2 (receipts UI and the evidence lifecycle). Additive: every pre-existing type keeps its
meaning; `ReceiptGetResponse` is replaced by `ReceiptDocumentView` (the old shape merged the
recorded and re-derived facts into one view, which B2 splits).

- routes: 18 receipt routes (was 6; 101 route templates total): list/create/get/delete,
  `collect`, `recheck`, `verify`, `export`, `sign`, `GET|POST attachments`, the local key store
  (`GET|POST keys`, trust, delete) and the explicit notes `status`/`fetch`/`push` actions.
- views: `ReceiptSummary` grows the facts the old list row showed (schema/pre-v2 marker, claim
  kind, workspace, commit, evidence count, counted coverage, computed signature state,
  attachment state, re-check summary, seal match, acceptance). `ReceiptDocumentView` is the
  detail wire shape: opaque `document`/`view`/`derived` JSON plus the separate three facts
  (`stored_verdict_digest`/`derived_verdict_digest`/`matches_stored`, `acceptance`, `recheck`).
- requests: `ReceiptCreateRequest` gains a check plan, a previous-receipt link and a baseline
  toggle; `ReceiptClaimRequest` gains does/does-not; `ReceiptCollectRequest` (checks, imported
  evidence, only), `ReceiptRecheckRequest`, `ReceiptVerifyRequest {recheck}`,
  `ReceiptExportRequest {key_id, recheck}`, `ReceiptSignRequest {key_id}` (this replaces
  `secret_key_path`: the engine's key store owns the secret), `ReceiptAttachRequest`,
  key-store and notes types.
- error codes: +16 (`receipt_sealed`, `receipt_evidence_duplicate`, `receipt_collect_failed`,
  `receipt_collect_timeout`, `receipt_artifact_drifted`, `receipt_schema_unsupported`,
  `receipt_signature_invalid`, `receipt_signature_untrusted`, `receipt_key_unavailable`,
  `receipt_key_locked`, `receipt_notes_unavailable`, `receipt_notes_conflict`,
  `receipt_commit_not_found`, `receipt_too_large`, `receipt_subject_too_large`,
  `receipt_recheck_unavailable`; 108 codes total).
- the receipt document itself stays **opaque JSON** on the wire: `codedon-receipt` owns the
  schema and its `receipt/1`→`receipt/2` versioning.
## schema_revision 10

Phase B3 (`docs/PARITY.md`): jobs, workflows, checks and staged workspaces. Additive; no
existing type, route or code changed meaning. The one enum value is `interrupted` on the job
phase vocabulary (a client that knew five phases must be regenerated — hence the revision).

- jobs (`/v1/jobs`): `JobListQuery`/`JobListResponse`, `JobView` (the stored **redacted** argv,
  the persisted `cancel_requested` flag, `interrupted`, `retryable`/`retry_refusal`, log meta and
  the applied limits), `JobCancelResponse`, `JobRetryResponse`, `JobLogQuery`/`JobLogChunk` (the
  byte-offset poll; the text is control-escaped and the client never interprets ANSI),
  `JobLogMetaView`, `JobLimitsView`. Five routes.
- checks (`/v1/checks`): `CheckRequest`/`CheckStartResponse`, `CheckListQuery`/
  `CheckListResponse`, `CheckResultView` (`check-result/1`), `CheckDiagnosticView` (1-based, the
  Problems panel's contract), `CheckSummaryView`. Three routes.
- workflows (`/v1/workflows`): `WorkflowDefinitionView` + error rows (invalid definitions are
  listed, never runnable), `WorkflowInputView`/`WorkflowStepView`/`WorkflowOutputView`,
  `WorkflowRunRequest`, `WorkflowRunView`/`WorkflowStepRunView`, `WorkflowGateView` (the durable
  decision bound to definition/inputs/nonces), `WorkflowGateDecisionRequest`,
  `WorkflowResumeRequest` + `WorkflowResumeUnsafeDetail`/`WorkflowUnsafeStepView`. Seven routes.
- stages (`/v1/stages`): `StageCreateRequest`, `StageView` (the measured tier/backend/limitations,
  never configured), `StageListResponse`, `StageDiffQuery`/`StageDiffResponse` (the editor's
  `FileDiff` shape), `StageApplyDecision`/`StageApplyRequest`/`StageApplyResponse`,
  `StageProbeResponse`/`StageProbeRow`/`StageCapabilities`, `StageDiscardResponse`,
  `StageRefreshResponse`. Nine routes.
- events: +6 (`job.phase`, `job.log_meta`, `workflow.run`, `workflow.gate`, `check.finished`,
  `stage.changed`) and the workflow/check/stage payload families.
- error codes: +33 (`job_not_found`, `job_not_cancellable`, `job_not_retryable`,
  `job_argv_redacted`, `job_limit`, `check_not_found`, `check_not_cargo`, `check_invalid_kind`,
  `check_limit`, `workflow_not_found`, `workflow_invalid`, `workflow_run_not_found`,
  `workflow_gate_not_found`, `workflow_gate_decided`, `workflow_gate_denied`,
  `workflow_gate_expired`, `workflow_resume_unsafe`, `workflow_confirm_required`,
  `workflow_limit`, `stage_not_found`, `stage_too_large`, `stage_create_failed`,
  `stage_invalid_path`, `stage_sensitive_file`, `stage_binary_file`, `stage_file_too_large`,
  `stage_stale_root`, `stage_applying`, `stage_apply_refused`, `stage_apply_rollback`,
  `stage_apply_too_large`, `stage_refresh_unsupported`; 141 codes total).
- `JobPhase` gains `interrupted` (a client that knew `queued|running|succeeded|failed|cancelled`
  must be regenerated). `interrupted` is only produced by startup recovery.
- the workflow receipt stays a **file** (`workflow-receipt/1` under `workflows/<run-id>/`), not a
  `receipt/2` claim; the wire exposes `receipt_path`, never a verdict.
- `GET /v1/health` gains an optional `jobs` object (`JobHealth`: `running`, `queued`,
  `running_checks`) — the live runner's admission counters, not a database count. Added before the
  revision shipped (the phase's route mounting), so the revision stays 10; a client that predates
  the field simply does not read it.
## schema_revision 12

Phase B5 (tools, tasks, recipes). One sentence for the two "convert"s: **`POST
/v1/documents/convert` is encoding conversion (UTF-8/latin-1/BOM) and `POST /v1/convert` is format
conversion (docx/md/html → md/txt/html through the fmtmcp sidecar); they are different routes,
different types and never merge.**

- tasks: `GET /v1/tasks` (detection: Cargo, Node, Python, Make, `just` via `--dump --dump-format
  json`, `.codedon/tasks.json`), `POST /v1/tasks/run` — a task id plus argument **values** (never
  an argv); the run is a durable `task` job. Types: `TaskListQuery`, `TaskView`,
  `TaskListResponse`, `TaskRunRequest`, `TaskStartResponse`.
- tools: `GET /v1/tools` (the detection cards: status/source/version/path/actions/last run),
  `GET /v1/tools/{id}`, `POST /v1/tools/{id}/run` (one typed action route; the action set is data,
  each action declares its consent tier), `POST /v1/tools/consent` (grant/revoke the
  mutating/network tier). Every run is a durable job (`tool_*` kinds). Types: `ToolsQuery`,
  `ToolView`, `ToolActionView`, `ToolDocView`, `ToolRunView`, `ToolsResponse`, `ToolRunRequest`,
  `ToolRunResponse`, `ToolConsentRequest`, `ToolConsentResponse`.
- convert: `GET /v1/convert/capabilities` (the sidecar's own document) and `POST /v1/convert`
  (5 MiB decoded input, filename rule, targets `md|txt|html`, dropped-content report). Types:
  `ConvertCapabilitiesResponse`, `ConvertTargetView`, `ConvertRequest`, `ConvertResponse`,
  `ConvertDroppedView`.
- security: `GET|POST /v1/security/scan` — credential-shaped findings as `{path,kind,line,rule}`
  with the same classifier the file routes use; the matched text is never returned. Types:
  `SecurityScanQuery`, `SecurityScanRequest`, `SecurityFindingView`, `SecuritySkippedView`,
  `SecurityScanResponse`.
- recipes: `GET /v1/recipes` (the 12 crates found under the configured library root),
  `GET /v1/recipes/{id}`, `POST /v1/recipes/{id}/run` — a `recipe` job with
  `recipe-evidence/1`; offline by default, network only with `allow_network` and consent. Types:
  `RecipeListQuery`, `RecipeView`, `RecipeRunView`, `RecipeListResponse`, `RecipeRunRequest`,
  `RecipeRunResponse`, `RecipeDetailResponse`.
- scaffold/vend: `POST /v1/library/scaffold` and `POST /v1/library/entries/{id}/vend` are durable
  jobs inside a staged directory (apply/discard), licence-gated before the first write. Types:
  `ScaffoldRequest`, `ScaffoldResponse`, `VendRequest`, `VendResponse`.
- events: two new types in a new `tool` family — `tool.status` (a detection result changed) and
  `tool.consent` (a grant/revoke). Every run is a `job.*` event; convert/recipe/scan results are
  route responses, not new event types.
- errors: 25 new codes (`task_not_found`, `task_invalid`, `task_root_kind`, `tool_missing`,
  `tool_not_ready`, `tool_failed`, `tool_output_too_large`, `tool_consent_required`,
  `tool_protocol_mismatch`, `rea_not_installed`, `rea_unreachable`, `rea_timeout`,
  `rea_unauthorized`, `rea_mcp_error`, `rea_tool_denied`, `confirmation_required`,
  `convert_invalid_input`, `convert_unsupported_pair`, `conversion_too_large`,
  `recipe_not_found`, `recipe_failed`, `recipe_network_denied`, `security_scan_failed`,
  `library_scaffold_failed`, `library_manifest_invalid`).
- routes: 15 new templates (156 total; was 141).

## schema_revision 11

Phase B4 (`codedon-dap` + the Debug dock): the debugger crosses the engine boundary. The engine
owns the adapter process and the DAP session; the shell gets typed requests and `dap.*` events.
No DAP message, adapter socket, pid or command seq appears on this wire, and `evaluate` accepts an
expression string only.

- adapters (`GET /v1/dap/adapters`): `DapAdaptersResponse` with the pinned `DapProtocolInfo`
  (spec `1.71`, the schema snapshot SHA-256 and the definition count) and one `DapAdapterInfo`
  per registry row (five adapters: debugpy, lldb-dap, codelldb, dlv, netcoredbg — detected, never
  bundled; `available`, the honest `reason` with the searched paths, the install hint, the licence
  label and the transport).
- configuration (`GET|PUT /v1/dap/config`): `DapConfigQuery`, `DapConfigResponse` (launch
  configurations, remembered name, watches, persisted breakpoints with verification state, adapter
  path overrides and auto-detected suggestions) and `DapConfigSetRequest`. Engine-owned files under
  the data directory; never a workspace file the repository carries.
- sessions (`POST|GET /v1/dap/sessions`, `GET|DELETE /v1/dap/sessions/{id}`):
  `DapCreateRequest`, `DapSessionView` (adapter identity and path, transport, request, state,
  capabilities, stop generation, last stop, exit code, failure, `runInTerminal` terminals),
  `DapSessionsQuery`/`DapSessionsResponse`, `DapCloseResponse`.
- breakpoints (`POST /v1/dap/sessions/{id}/breakpoints`): `DapBreakpointsRequest` (the whole set
  for one source, with the source digest) → `DapBreakpointsResponse`; `DapBreakpointInput` and
  `DapBreakpointView` carry conditions, hit conditions, log messages, enabled state, adapter
  verification/relocation and `stale`.
- stack/scopes/variables (`GET …/threads|stack|scopes|variables`): `DapThreadsResponse`,
  `DapThreadView`, paged `DapStackQuery`/`DapStackResponse`/`DapFrameView` (a frame outside the
  workspace is `absolute_path` only, never guessed), `DapScopesQuery`/`DapScopesResponse`/
  `DapScopeView`, paged `DapVariablesQuery`/`DapVariablesResponse`/`DapVariableView` with the
  `generation` fence and per-value `truncated`.
- evaluate/step/restart/source (`POST …/evaluate|step|restart|source`): `DapEvaluateRequest`/
  `DapEvaluateResponse` (an adapter error is `success:false` with the message, an engine error is
  the standard envelope), `DapStepRequest`/`DapStepResponse`, `DapRestartResponse`,
  `DapSourceRequest`/`DapSourceResponse` (bounded, read-only, never written to disk).
- events: +8 (`dap.stopped`, `dap.continued`, `dap.output`, `dap.exited`, `dap.terminated`,
  `dap.breakpoints_changed`, `dap.threads_changed`, `dap.terminal`) with dedicated payload structs
  and the new `dap` event family; `dap.output` never carries `telemetry` (engine log only) and
  `dap.terminal` names the terminal session `runInTerminal` created.
- error codes: +12 (`dap_adapter_not_found`, `dap_adapter_failed`, `dap_adapter_not_ready`,
  `dap_session_not_found`, `dap_session_limit`, `dap_request_failed`, `dap_timeout`,
  `dap_launch_refused`, `dap_attach_denied`, `dap_reverse_request_unsupported`,
  `dap_reverse_request_failed`, `dap_config_invalid`; 153 codes total).
- `codedon-model`: the `dap_` id prefix and `DapSessionId`; the `dap` event family.
- routes: 16 route templates (141 total). `codedon-dap` adds no third-party crate: the frame
  layer, the argv-only process guard and the detection helpers are reused from `codedon-lsp`.
## schema_revision 13

Phase B6 (`codedon-config` + the recent-files read path). This revision is deliberately tiny:
settings and keymap are **shell-owned files** and need no route (research phase-b6-settings.md
§4.1/§10.4), so the only wire addition is the read half of the `recent_files` table migration 0001
created and `POST /v1/documents/open` now writes.

- **recent files** (`GET /v1/recent/files?workspace=<id>&limit=<1..100>`):
  `RecentFilesQuery`, `RecentFileView` (`path`, `opened_at`) and `RecentFilesResponse`
  (`files`, `stale`, `truncated`). The route is the recency feed quick open and Home read; it
  carries no events and no new error codes (a read cannot create a new failure class beyond the
  existing `workspace_not_found`/`internal`), which is why the closed vocabularies stay closed.
  `stale` counts rows dropped because the path is no longer readable; `truncated` says the store
  held more rows than the page returned. The history is bounded at 100 rows per workspace, the page
  at 100.
- `POST /v1/documents/open` keeps its response shape; a successful open now also enqueues a
  Tier-0 `RecordRecentFile` write (upsert on `(workspace_id, path)`), so the route above has a
  producer for the first time.
- types: +3 (`RecentFileView`, `RecentFilesQuery`, `RecentFilesResponse`); events: +0; error
  codes: +0 (177 unchanged).
- routes: 157 route templates (156 total at revision 12); 403 golden cases (400 at revision 12).

## schema_revision 14

Phase B8.2 (terminal in the app). The out-of-process control-API verbs over `codedon-terminald`
that the old `docs/terminal-control.md` surface had and the engine proxy was missing; the daemon
protocol itself does not move (generation 67, minor 4).

- **create / reattach** (`POST /v1/terminal/sessions`): `TerminalCreateRequest` (optional
  `session_id` for the reattach form, `cwd`, `argv` **or** `command` — mutually exclusive, `kind`
  shell/agent/app, `label`, the `ws-…` workspace tag, `attach_only`, geometry) →
  `TerminalCreatedView` (`is_new:false` when the daemon attached the remembered id). The engine
  mints `term-<ULID>` when no id is supplied and never invents an id for an existing session.
- **split** (`POST /v1/terminal/sessions/{id}/split`): `TerminalSplitRequest` (direction
  right/down, argv/command, cwd, label) → `TerminalCreatedView` with `split_from` and `direction`.
  The engine has no pane tree: it creates the sibling PTY in the parent's workspace/cwd and reports
  the parent; pane geometry and ratios stay the shell's.
- **rename** (`POST /v1/terminal/sessions/{id}/rename`): `TerminalRenameRequest` →
  `TerminalRenameResponse`. The daemon has no label field, so the engine keeps the display label in
  its own bounded, data-directory-scoped record (control characters removed, whitespace collapsed,
  48 characters; empty resets). `TerminalSessionView.label` is that record, never a guessed title.
- **focus** (`POST /v1/terminal/sessions/{id}/focus`): `TerminalFocusResponse` with
  `applies_to:"shell"`. The engine records the focus **intent** and reports the daemon's liveness;
  it cannot move another process's GUI focus, and `TerminalSessionView.focused` says what the
  engine recorded rather than claiming the shell applied it.
- **resize** (`POST /v1/terminal/sessions/{id}/resize`): `TerminalResizeRequest` →
  `TerminalResizeResponse`. Advisory: the shell's next measured frame may override it (the PTY is
  resized now, the layout owner is still the panel).
- **transcript** (`GET /v1/terminal/sessions/{id}/transcript`): `TerminalTranscriptResponse` — the
  daemon's bounded 1 MiB raw recording plus start/end/exit facts, `truncated` when the head was
  dropped and `alt_screen_seen`/`alt_screen_active` so a consumer never claims a faithful frame
  replay.
- `TerminalSessionView` gains `label` (omitted when unset) and `focused` (the recorded intent).
- types: +11 (`TerminalCreateRequest`, `TerminalCreatedView`, `TerminalSplitRequest`,
  `TerminalSplitDirection`, `TerminalKind`, `TerminalRenameRequest`, `TerminalRenameResponse`,
  `TerminalFocusResponse`, `TerminalResizeRequest`, `TerminalResizeResponse`,
  `TerminalTranscriptResponse`); events: +0; error codes: +0 (177 unchanged; a missing session is
  the existing `not_found`, a rejected field the existing `invalid_request`, no daemon the existing
  `unavailable`).
- routes: 163 route templates (157 total at revision 13); 414 golden cases (403 at revision 13).

## schema_revision 15

Phase B8.1 (SCM/Git parity). The ten `/v1/git/*` routes the old engine had and the rebuild was
missing, on an argv-only git core (no libgit2, no shell), plus the review surface's heuristic
attribution and the SCM panel's refresh event.

- **reads**: `GET /v1/git/status` (`GitStatusResponse`: branch/upstream/ahead-behind, the
  two-sided `GitStatusFileView` rows, summary counts, and the two stale guards —
  `state_sha256` over the raw porcelain bytes and `staged_sha256` over the staged patch);
  `GET /v1/git/diff` (`GitDiffQuery` → `GitDiffResponse`: the capped unified patch, `binary`,
  `truncated`, `bytes`, `base_sha256` and the parsed `GitHunkView`s); `GET /v1/git/hunks`
  (`GitHunksResponse`: both diff sides, 500 files / 2,000 hunks / 512 KiB-per-patch caps echoed in
  `GitHunksLimitsView`, and the per-file heuristic `agent_session`/`_confidence`/`_source`/`_at`
  fields with the `GitAttributionView` summary); `GET /v1/git/log` (`GitLogQuery` →
  `GitLogResponse`, 20 default / 200 max); `GET /v1/git/branches` (`GitBranchesResponse` with the
  local rows' upstream drift).
- **hunk decision** (`POST /v1/git/hunks`): `GitHunkDecisionRequest` (`stage` | `unstage` |
  `discard` + the listing's `base_sha256`) → `GitHunkDecisionResponse`; hunk ids are the
  reference engine's documented SHA-1 over `path\0header\0index\0side`, `already_staged` is the
  idempotent stage case, `git_stale`/`git_hunk_conflict` are the two staleness refusals, and a
  binary/cut patch is `binary_file`/`git_patch_too_large` with no action.
- **mutations**: `POST /v1/git/stage` (`GitStageRequest`), `POST /v1/git/unstage`
  (`GitUnstageRequest`) — typed `GitPathTarget`s with optional per-path `base_sha256`, 1,000-path
  cap; `POST /v1/git/commit` (`GitCommitRequest`: message ≤ 20,000 chars, `amend`, optional paths
  to stage first, optional `base_sha256` from the status' `staged_sha256`) →
  `GitCommitResponse`; `POST /v1/git/checkout` (`GitCheckoutRequest`: validated branch name,
  `create`, optional `state_sha256`) → `GitCheckoutResponse`. All four need workspace trust.
- **event**: `git.changed` (`GitChangedEventPayload`: `workspace`, `operation`, optional `path`)
  published after every successful mutation, so the SCM panel refreshes from the authoritative
  state instead of polling.
- **errors**: +16 codes (`git_unavailable`, `git_not_repository`, `git_protected_path`,
  `git_invalid_branch`, `git_empty_message`, `git_invalid_message`, `git_nothing_to_commit`,
  `git_hunk_conflict`, `git_invalid_decision`, `git_invalid_hunk`, `git_patch_too_large`,
  `git_stale`, `git_timeout`, `git_error`, `git_checkout_failed`, `git_output_limit`).
- types: +35; events: +1; error codes: +16 (193 total); routes: 173 route templates (163 at
  revision 14); 450 golden cases (414 at revision 14).
- **also in this revision (phase B8.2, same shared tree)**: `TerminalSessionView.kind` (`shell` | `agent` | `app`) was added to the staged-terminal view and blessed together with the git types; the terminal panel uses it to paint the tab tag without guessing from argv. Types: +0 (one field on an existing type); the eleven B8.2 terminal request/view types themselves landed in schema revision 14.

## schema_revision 16

Phase B8.3/B8.4 (files/explorer completeness and search/replace). Five additive /v1/files routes
that the old engine had and the rebuild was missing, plus the one new error code the non-recursive
delete needs. Nothing existing changed shape.

- **mkdir** (POST /v1/files/mkdir): `FileMkdirRequest` (`path`, `parents`) → 
  `FileMkdirResponse`. Trust required; the confined boundary refuses a leaf symlink, a VCS
  internal path, an existing target (`file_exists`) and a missing parent without `parents`
  (`file_not_found`); publishes `file.created`.
- **delete** (POST /v1/files/delete): `FileDeleteRequest` (`path`, `recursive`) →
  `FileDeleteResponse` (the deleted path and its pre-delete `FileKind`). A populated directory
  without `recursive` is the new `file_not_empty` (409); the workspace root is unrepresentable
  as a delete target (`invalid_request`); publishes `file.deleted`.
- **replace** (POST /v1/files/replace): `FileReplaceRequest` (`path` optional for one file,
  else an ignore-aware walk with an optional `include` glob; `find`/`replace`;
  `case_sensitive`; `regex`; `dry_run` defaulting to true; caps) → `FileReplaceResponse`
  (per-file `FileReplaceFileView` with match count, changed flag, before/after digests and
  bounded `FileReplaceMatchView` preview rows, `FileReplaceSkipView` reasons and the honest
  `truncated` flag). Apply writes through the confined atomic `base_digest`-conditional write,
  so a file changed between preview and apply is `file_conflict` instead of overwritten. A bad
  regex/glob is `search_query_invalid`. Literal replacement is literal; a regex replacement uses
  Rust's `/` syntax (documented difference from the old Python engine).
- **rename_batch** (POST /v1/files/rename_batch): `FileRenameBatchRequest` (`dir` + name-only
  `items`; `dry_run` defaulting to true; `confirm`) → `FileRenameBatchResponse` with one
  `FileRenameBatchRow` per item (`ok` | `unchanged` | `invalid` | `missing` |
  `duplicate` | `duplicate_target` | `collision` | `renamed`), `renamable`/`errors`
  counts and `applied`. A write requires `dry_run:false` **and** `confirm:true`; the
  swap-safe temporary-name plan comes from `codedon-core::rename` (ported from rustyfiles, MIT)
  and a failed apply is rolled back.
- **find** (GET /v1/files/find): `FileFindQuery` → `FileFindResponse` (path-ordered
  `FileFindHit` rows, 50 default / 200 hard cap, `truncated`).
- **errors**: +1 code (`file_not_empty`, 409).
- types: +19; error codes: +1 (194 total); routes: 178 route templates (173 at revision 15);
  466 golden cases (450 at revision 15).

## schema_revision 17

Phase B8.7 (projects, clones/scrapbooks/repos and the library workflow). Twenty-seven additive
`/v1` routes that the old engine had and the rebuild was missing — the whole
library → project → artifact loop. Nothing existing changed shape.

- **projects** (11 routes): `GET|POST /v1/projects`, `GET|DELETE /v1/projects/{id}`,
  `POST …/rebuild`, `POST …/update`, `GET|POST …/spec`, `GET …/download`,
  `GET …/bundle`, `POST …/licence-bundle`. A project is a stored definition plus a
  destination under a registered, trusted workspace; a build is a durable native job that runs
  the library scaffold, records the artifact SHA-256 and the licence bundle. Every write needs
  `confirm:"call"` (the B5 rule); one build per project (`project_building`).
- **repos/clones** (6 routes): `POST /v1/repos` (clone + chained project build in one job),
  `GET|POST /v1/clones`, `POST …/{name}/pull`, `POST …/{name}/checkout`,
  `DELETE …/{name}`. Real argv-only `git` children inside `<data>/b8/clones`; pull is
  `fetch` + `merge --ff-only`; checkout validates the ref.
- **scrapbooks** (10 routes): `GET|POST /v1/scrapbooks`, `GET|DELETE …/{id}`,
  `POST …/{id}/add|import|remove`, `GET …/{id}/report.md|report.pdf|bundle.zip`. A native
  catalogue (path/size/sha256/language/licence), a generated report, a deterministic STORE zip
  and a `codedon-scrapbook/1` export `import` merges. `report.pdf` answers the documented
  `report_pdf_unavailable` (501) — the one dated refusal in the family.
- **errors**: +5 codes (`project_not_found`, `project_building`, `project_artifact_missing`,
  `clone_not_found`, `scrapbook_not_found`).
- types: +36; error codes: +5 (199 total); routes: 205 route templates (178 at revision 16);
  466 golden cases (466 at revision 16; the additive types are route-tested, not fixture-pinned).

## schema_revision 18

Phase B8.8 (`PARITY-GAPS.md` §8): the terminal-agent workflow layer — the routes the old desktop
served around a terminal-launched agent, plus the ACP completion the new engine was missing.

- **presets** (1 route): `GET /v1/agents/presets` — the eight documented interactive CLIs
  (Claude Code, Codex, opencode, Gemini, aider, Cursor Agent, omp, custom) with their program,
  default argv, the documented MCP rule (project file / global-only file / no client), the
  documented resume argv and one bounded `<cli> --version` detection row. Data only: the engine
  never launches a preset.
- **MCP wiring** (1 route): `GET /v1/agents/mcp` — the engine's own stdio server command (with the
  loopback URL and the token **file** path, never the token) plus one rendered snippet per
  documented form (JSON `mcpServers`, opencode `mcp`, Codex TOML, generic). Global snippets are
  marked `written:false`.
- **config writer** (1 route): `POST /v1/agents/config` — project scope only; merges the `codedon`
  entry beside existing servers, preserves unknown keys, atomically writes inside the trusted root,
  keeps `.bak-<UTC stamp>` bytes on overwrite, refuses VCS/credential targets, refuses an
  unparseable existing file, caps at 128 KiB and audits `agent.config`. A global-only CLI or a
  `scope:"global"` request returns the snippet with `written:false`.
- **review + hunks** (3 routes): `GET /v1/agents/review` (git snapshot: branch, changed/staged
  counts, insertions/deletions, up to 200 rows with the ACP attribution heuristic and the fixed
  heuristic note) and `GET|POST /v1/agents/review/hunks` — the **same** parser, hunk ids and
  attribution fields as `/v1/git/hunks`; the review's `stage` is accept and `discard` is revert,
  `unstage` is refused as a review action.
- **adapters** (2 routes): `GET /v1/agents/adapters` (the two pinned npm adapters, the
  `<workspace>/tools/acp` install dir, npm availability, honest per-row state) and
  `POST /v1/agents/adapters/install` — exactly `npm install --prefix <dir> --no-audit --no-fund
  --save-exact <pin>` behind `CODEDON_NPM`, bounded at 120 s, audited `agent.adapter.install`;
  empty pin list is `agent_unknown_adapter`, a missing npm `agent_npm_missing`, a non-zero exit
  `agent_install_failed` with the bounded tail, an already-installed pin `agent_adapter_ready`.
- **history + resume** (3 routes): `GET /v1/agents/history` (the bounded persisted history
  sidecar, newest first, merged with the live sessions), `GET /v1/agents/sessions/{id}/history`
  (the persisted `events.jsonl` rows, bounded, with `truncated`) and
  `POST /v1/agents/sessions/{id}/resume` (`mode:"load"|"resume"` starts a fresh engine session
  against the adapter's persisted conversation; a live session is `agent_session_active`;
  `mode:"replay"` is the documented `agent_load_unsupported` because prompt texts are never
  persisted).
- **receipt bridge** (1 route): `POST /v1/agents/receipt-draft` — command, cwd, exit code and the
  SHA-256 of the bounded captured output as a `status:"draft"`, `verified:false` document.
- types: +26 (`codedon_api::agents_workflow`, hand-mirrored in `lib/agent/wire.ts`; the two new
  request/response families are route-tested over the wire, not fixture-pinned, matching the
  revision-17 projects precedent); routes: 218 route templates (205 at revision 17); 466 golden
  cases (the golden changes are routes/error vocabulary only).

## schema_revision 19

Three additive feature sets land together in one revision: the B8.5b LSP depth follow-ups, the B4b
debugger depth and the search-depth fields. Nothing existing changes shape except the additions
listed below; DAP message vocabulary still never crosses the wire.

### LSP depth follow-ups (B8.5b)

- **workspace symbols** (`POST /v1/lsp/workspace_symbols`): the server's `workspace/symbol` result
  projected to workspace-relative paths, bounded (200 default, 1,000 hard), with `truncated` and
  the `refused` count of outside-root results (never opened, never guessed).
- **inlay hints** (`POST /v1/lsp/inlay_hints`): the server's `textDocument/inlayHint` result as
  UTF-16 positions + label/kind/tooltip/padding, bounded at 2,000 with `truncated`.
- **semantic tokens** (`POST /v1/lsp/semantic_tokens`): the relative `SemanticTokens.data` stream
  decoded against the server's own legend into absolute UTF-16 tokens (type + modifier names),
  capped at 20,000; the editor paints it as an additive overlay and the Lezer grammar stays the base.
- **config surface** (4 routes): `GET|PUT /v1/lsp/config` (per-server enabled/path/args/env
  names/`initializationOptions` + observed state and `registry`/`user` source; the user layer is
  persisted to `<data>/lsp.json` atomically), `POST /v1/lsp/config/import` (the settings envelope,
  an array of rows, or a bare id-keyed object; every refused entry is reported with a reason) and
  `POST /v1/lsp/config/detect` (invalidate the 60 s probe cache and re-probe). Environment variable
  **values** are stored but never echoed by the config route (names only).
- `LspRequest` gains `range`, and `codeAction` now sends it: the server sees the selection instead
  of a collapsed cursor. The generic document-scoped method table gains `codeLens` (read-only list;
  the commands are not executed — `workspace/executeCommand` is outside this surface).
- The client now advertises `textDocument.semanticTokens`, `textDocument.inlayHint`,
  `textDocument.codeLens` and `workspace.symbol`; the editor fetches the overlays after the
  debounced `did_change` and renders them as CodeMirror decorations.
- types: +17.

### Debugger depth (B4b)

The DAP features the old desktop had and B4 left out. Four additive routes.

- **setVariable** (POST /v1/dap/sessions/{id}/variables, alongside the GET page read):
  `DapSetVariableRequest` (container reference, variable name, new value expression, optional stop
  generation) → `DapSetVariableResponse` (the adapter's rendered value/type and the new expansion
  reference). The engine never evaluates the value; the adapter does. A stale generation is the
  existing `dap_request_failed` stale-reference refusal.
- **exception breakpoints** (POST /v1/dap/sessions/{id}/exception_breakpoints):
  `DapExceptionBreakpointsRequest` (`filters`, `filter_options`) → the applied set plus the stop
  generation. A filter id the adapter never advertised is `dap_config_invalid`.
- **function breakpoints** (POST /v1/dap/sessions/{id}/function_breakpoints):
  `DapFunctionBreakpointsRequest` (the whole set) → `DapFunctionBreakpointView` rows with the
  adapter's verification state. An adapter without `supportsFunctionBreakpoints` is a typed
  `dap_request_failed`.
- **launch.json import** (POST /v1/dap/config/import): reads and merges `.vscode/launch.json` and
  `.codedon/launch.json` into the stored launch configurations, schema-validated and adapted by
  `type` → registry adapter. Returns every source considered, the applied rows and the skipped ones
  with reasons; it never starts an adapter or a session.
- **config shape**: `DapConfigResponse`/`DapConfigSetRequest` carry `exception_filters` and
  `function_breakpoints` (remembered for the next session), and `DapCreateRequest` accepts them;
  `DapCapabilitiesView` adds `set_variable` and `function_breakpoints`. Existing fields are
  unchanged.
- types: +13.

### Search depth

- `ContentSearchRequest` gains three optional fields: `exclude_glob` (the same ignore-aware glob
  semantics as `path_glob`), `regex` and `context_lines` (bounded; FTS5 remains the default path,
  the regex/context request uses the bounded scan fallback rather than pretending FTS is regex).
- `SearchSnippet` gains `context_before`/`context_after` (always serialised, empty arrays when the
  caller did not ask for context). `PathSearchQuery` gains `exclude_glob`.
- No new types; existing fixture values carry the new fields.

Totals: **30 new types** (17 LSP + 13 DAP), **228 route templates** (was 217 at revision 18),
**496 golden cases** (was 479).

## schema_revision 20

Two additive feature sets land in one revision: the terminal-app follow-up (PARITY-GAPS terminal
rows, B8.2/B8.8 §7) and the library/repo/conversion extras from the library-depth phase.

### Terminal-app follow-up

- **`GET /v1/agents/presets`** gains the query fields `workspace` (optional) and `refresh`
  (bool, default false). The response gains `detection` (`cached`, `age_ms`, `ttl_ms`, `stale`,
  `error`) for the bounded 60-second detection cache, and each preset gains `launch_argv` (the exact
  argv the launcher runs: the resolved shim plus the documented `--mcp-config <abs>` injection when
  the project `.mcp.json` is wired — Claude Code only), `mcp_config_file` and `mcp_wired`.
- **`POST /v1/agents/adapters/install`** now answers `202 Accepted` with
  `AgentInstallResponse { adapter, job: JobView, command, install_dir, npm, note }`: the pinned npm
  argv is a B3 `adapter_install` command job (progress is `GET /v1/jobs/{id}/log`, cancellation is
  `POST /v1/jobs/{id}/cancel`, retry is `POST /v1/jobs/{id}/retry`). The previous synchronous
  `installed/path/version/exit_code/output_tail` fields are gone; a failure is the job's failed
  phase and error. Preflight refusals (unknown pin, already installed, npm missing) stay synchronous.

### Library extras, repo index and conversion inspection

Ten additive route templates (228 → **238**):

- `GET /v1/library/extras`, `GET /v1/library/extras/{id}` — the extra library views
  (wiki/workflows/corpora/tools/dependencies/app-docs/languages) with counts and bounded rows.
- `GET|POST /v1/repos/index`, `GET|DELETE /v1/repos/index/{id}` — the native repo index catalogue
  (entries reuse the existing `ScrapbookEntryView` row shape).
- `POST /v1/convert/detect`, `POST /v1/convert/inspect`, `POST /v1/convert/extract`,
  `POST /v1/convert/file` — conversion target detection, inspection, extraction and file output.

New wire types: `LibraryExtrasResponse`, `LibraryExtraView`, `LibraryExtraQuery`,
`LibraryExtraResponse`, `LibraryExtraRow`, `LibrarySnippetView` (golden-pinned; six new cases,
496 → 502); `RepoIndexCreateRequest`, `RepoIndexView`, `RepoIndexListResponse`, `RepoIndexQuery`,
`RepoIndexResponse`, `RepoIndexDeleteResponse` (route-tested only, not golden-pinned — the
B8.7/B8.8 precedent); `ConvertFileRequest`, `ConvertToolResponse`, `ConvertFileTargetRequest`
(MCP-only). `LibraryRecordResponse` gains `snippets: [LibrarySnippetView]`, `snippet_total: u64`
and `snippets_truncated: bool`. `ErrorCode` gains `repo_index_not_found` (404), so
`ErrorCodeVocabulary` changes.

## schema_revision 21

The debugger attach/source/exception-condition close-out (PARITY-GAPS row 9's honest remainder).
Four additive wire changes; 505 golden cases (was 502).

- **`GET /v1/dap/processes`** is the bounded attach process browser. It names a workspace and
  accepts an optional case-insensitive `filter` (name or pid substring) and `limit`; the response
  carries `processes` (`pid`, `name`, optional `arch`), the pre-page `total`, a `truncated` flag and
  an optional `note` when the OS exposed no readable executable image for some rows. The route is
  read-only and unprivileged: it never opens a process handle or requests elevation, and a platform
  probe failure is the existing `unavailable` code rather than an empty success.
- **`DapFrameView.source_reference`** (optional) exposes the adapter's `sourceReference` so the UI
  can render generated/native sources through the existing `POST …/source` route. A frame with only
  an absolute path outside the workspace still carries no openable path.
- **`DapConfigResponse.exception_filter_options`**, **`DapConfigSetRequest.exception_filter_options`**
  and **`DapCreateRequest.exception_filter_options`** remember and send DAP 1.60 filter conditions
  per filter id; a condition for a filter that is not enabled is `dap_config_invalid`, and at
  configure time a condition for an unadvertised feature/filter is dropped with a log line.
- New wire types: `DapProcessesQuery`, `DapProcessView`, `DapProcessesResponse` (three golden
  cases). The route table gains one template (238 → **239**).

## schema_revision 22

Computer use (the Inspect activity and the `computer_*` MCP tools). Ten additive route templates
(239 → **249**); 536 golden cases (was 505).

- **`GET /v1/computer/status`** — the driver capabilities (`platform`, `driver`, `available`,
  `tree`, `screenshot`, `semantic_actions`, `raw_input`, `waits`, `requires_consent`, honest
  `reason` when unavailable) and the safety policy (the three tiers, the bounded password-manager
  list, the blocked system shortcuts).
- **`GET /v1/computer/apps`**, **`GET /v1/computer/windows`** — the top-level window/app inventory
  (`window_id`, `pid`, `process_name`, `title`, `class_name`, `bounds`, `visible`, `elevated`,
  `accessible`, `password_manager`). An elevated, inaccessible or password-manager target is
  *listed* with its flag and *refused* by every observation/action route with a typed code.
- **`POST /v1/computer/tree`** — a bounded accessibility-tree snapshot (`window`, optional
  `max_depth`/`max_nodes`; the engine clamps both). The response carries a `snapshot` id, the
  window record, the nested `root`, `node_count`, `truncated` and `depth_truncated`.
- **`GET /v1/computer/screenshot`** — one window as PNG (`png_base64`, `sha256`, `width`, `height`,
  `bounds`). The digest is the evidence identity; the engine never fabricates pixels.
- **`POST /v1/computer/action`** — exactly one UI Automation pattern (`invoke`, `toggle`,
  `set_value`, `select`, `expand`, `collapse`, `scroll`) on one element of a named snapshot. A
  stale snapshot is `computer_snapshot_stale`; an element that does not support the pattern is
  `computer_action_unsupported`; a semantically wrong body is `computer_invalid_action`.
- **`POST /v1/computer/type`**, **`POST /v1/computer/key`** — tier **T2** raw input. Both require
  `consent:true` in the body (`computer_consent_required` otherwise), the target must already be
  the foreground window (`computer_focus_required`; focus is never stolen), and the key vocabulary
  is closed with the system shortcuts (`Alt+F4`, `Alt+Tab`, `Ctrl+Esc`, `Ctrl+Shift+Esc`,
  `Alt+Space`, …) refused (`computer_refused`).
- **`POST /v1/computer/wait`** — poll for text, an enabled element or a window title with a bounded
  timeout. A timeout is a result (`matched:false`, `waited_ms`), never an error.
- **`GET /v1/computer/audit`** — the append-only action log (`<data>/computer-audit.jsonl`),
  newest first, with `window`/`limit`/`offset`; `retained` and `truncated` make the read bound
  explicit.

Every mutation answers with a `ComputerReceiptView` (`driver`, `tier`, `action`, `window`,
`element`, before/after snapshot ids, optional screenshot digest, `sent`, `effect_verified`,
`detail`, `at`, `audit_id`): "the call returned" is never reported as "the effect happened".
`ErrorCode` gains eleven codes (`computer_unavailable` 501, `computer_window_not_found` /
`computer_element_not_found` 404, `computer_consent_required` / `computer_refused` 403,
`computer_snapshot_stale` / `computer_focus_required` 409,
`computer_action_unsupported` / `computer_invalid_action` 422, `computer_driver_error` 500,
`computer_timeout` 504), so `ErrorCodeVocabulary` changes.

New golden-pinned wire types (31 cases): `ComputerBounds`, `ComputerWindowView`,
`ComputerWindowsResponse`, `ComputerAppView`, `ComputerAppsResponse`, `ComputerCapabilitiesView`,
`ComputerTierView`, `ComputerSafetyView`, `ComputerStatusResponse`, `ComputerNodeView`,
`ComputerTreeQuery`, `ComputerTreeResponse`, `ComputerScreenshotQuery`,
`ComputerScreenshotResponse`, `ComputerActionKind`, `ComputerScrollAmountView`,
`ComputerActionRequest`, `ComputerOutcomeView`, `ComputerReceiptView`, `ComputerActionResponse`,
`ComputerTypeRequest`, `ComputerTypeResponse`, `ComputerKeyModifier`, `ComputerKeyRequest`,
`ComputerKeyResponse`, `ComputerWaitKind`, `ComputerWaitRequest`, `ComputerWaitResponse`,
`ComputerAuditQuery`, `ComputerAuditEntryView`, `ComputerAuditResponse`.

## schema_revision 23

The remaining LSP gaps from the B8.5 round (`docs/gaps-lsp-remaining.md`): code lenses with
command resolution and one explicit execution surface, signature-help UI over the existing generic
verb, pull diagnostics (`textDocument/diagnostic`) with a push fallback, and the per-workspace
configuration layer. Three additive route templates (249 → **252**); 546 golden cases (was 536).

- **`POST /v1/lsp/code_lenses`** — `LspCodeLensesRequest{workspace, path, version?, text?}` →
  `LspCodeLensesResponse{lenses, truncated, resolved}`. The engine asks `textDocument/codeLens` and,
  only when the server advertises `codeLens.resolveProvider`, resolves each command-less lens with
  `codeLens/resolve` (one hop per lens; a failed resolve is `refused:"resolve_failed"`, a lens that
  stays unresolved is `refused:"unresolved"`). An advertised command is executable only when the
  server's `executeCommandProvider.commands` names it; any other command id is a read-only row with
  `refused:"client_command"` — never a dead button.
- **`POST /v1/lsp/execute_command`** — `LspExecuteCommandRequest{workspace, command, arguments?,
  confirm?}` → `LspExecuteCommandResponse{command, mutating, result, plan?}`. The command id must be
  one the server advertises (otherwise `lsp_capability_missing`). Commands are classified by a
  fail-safe policy (`crates/lsp/src/features.rs`): a known read-only marker runs directly, anything
  else is mutating and needs `confirm:"run"` (`lsp_confirmation_required`, 403). A result carrying a
  `WorkspaceEdit` is returned as an `LspEditPlanView` preview and is **never applied implicitly**.
- **`POST /v1/lsp/diagnostics`** — `LspPullDiagnosticsRequest{workspace, path, version?, text?,
  previous_result_id?}` → `LspPullDiagnosticsResponse{supported, document_version, result_id,
  diagnostics, truncated, unchanged}`. A server that does not advertise `diagnosticProvider` answers
  `supported:false` (the push `publishDiagnostics` stream is the fallback, not an error); a
  `kind:"unchanged"` report answers `unchanged:true`; a malformed report is a typed failure, never
  an empty "all fixed" success. The editor merges pull and push rows per document and keeps the
  document version for staleness.
- **Per-workspace LSP configuration**: `LspConfigUpdateRequest` and `LspConfigImportRequest` gain
  `scope` (`user` — the data-directory layer, the default — or `workspace`), and
  `LspConfigResponse.workspace` reports the workspace layer's `{path, present, error}`. The
  workspace layer lives at `<root>/.codedon/lsp.json` (`.codedon/workspace.json` is the core
  identity marker and is never touched). Layers merge field by field (a workspace row with no
  `enabled` inherits the user layer's switch); `source` is `workspace` / `user` / `registry`. A
  config write restarts the servers that are running so the new argv/env takes effect.
- **`ErrorCode`** gains `lsp_confirmation_required` (403), so `ErrorCodeVocabulary` changes.
- New wire types: `LspCodeLensesRequest`, `LspCodeLensCommandView`, `LspCodeLensView`,
  `LspCodeLensesResponse`, `LspExecuteCommandRequest`, `LspExecuteCommandResponse`,
  `LspPullDiagnosticsRequest`, `LspPullDiagnosticView`, `LspPullDiagnosticsResponse`,
  `LspWorkspaceConfigView` (ten new golden cases; `LspConfigUpdateRequest`,
  `LspConfigImportRequest` and `LspConfigResponse` gain their additive fields).

## schema_revision 24

Debug adapter self-install (`docs/gaps-adapter-install.md`): the engine reports the digest of a
**managed install**. Additive field only; no route changes (install/uninstall/status are shell
commands, not `/v1` routes — the shell owns the download and the engine never has an HTTP client).

- **`DapAdapterInfo.digest`** (optional) — the pinned artifact SHA-256 the shell installer verified,
  present only when `source` is `managed_install` (an adapter fetched into
  `<data>/dap/adapters/<id>/<version>`). A detected system install leaves it absent. Path and
  version were already on the wire; the digest is the third fact the settings surface shows.
- 546 golden cases (unchanged count: two existing cases changed; no new types or routes).

## schema_revision 25

The engine API-families gap (`docs/gaps-api-families.md`) plus one additive project/check field.
Seven read-only routes fill the old product's health/doctor/status/overview/help/connect/watch
families; none changes an existing route.

- **`GET /v1/status`** — lifecycle state, contract, process facts, the optional `?workspace=`
  scope, registry counters and a capability summary derived from the mounted route table
  (`CapabilitiesView.routes` is the route count; `families` is the unique first path segment).
- **`GET /v1/engine`** — version, compile-time build facts (`profile`, target, optional stamped
  `commit`), data directory, pid, uptime and the engine's real request/workspace/job/agent/event
  limits (`EngineLimitsView`).
- **`GET /v1/overview`** — real counts for workspaces/projects/jobs/receipts/library. Each count is
  explicit `null` when it cannot be established (library not configured, store unreadable, scan cap
  reached) with the reason in `notes`; a count is never fabricated as zero.
- **`GET /v1/connect`** — loopback URL/auth facts (the bearer token is never returned;
  `ConnectAuthView.token_exposed` is constant `false`), contract header, JSON/SSE transport, the MCP
  mount and the desktop discovery files.
- **`GET /v1/watch`** — watcher roots/status/gaps and the event-ring state plus the honest index of
  the old scriptable `/api/watch/*` family (replaced by the core watcher and `/v1/events`; the
  scriptable booleans are `false`).
- **`GET /v1/help`** / **`GET /v1/help/{topic}`** — the offline Help catalog (nine topics: keyboard,
  terminal, agents, receipts, library, projects, search, debug, computer), embedded from
  `docs/help/*.md`, with the old route's small offline search filter.
- **`ErrorCode`** gains `help_topic_not_found` (404; `details.topics` lists the stable ids), so
  `ErrorCodeVocabulary` changes.
- **`CheckRequest.path`** (optional, omitted when absent) — a workspace-relative directory under
  the check's root where the command runs; the Project Test action uses it. Additive field only;
  the canonical `CheckRequest` golden is unchanged because the fixture omits the `None` field.
- New wire types (32 new golden cases): `ScopeQuery`, `StatusResponse`, `WorkspaceCountsView`,
  `CapabilitiesView`, `CapabilityFeaturesView`, `EngineDetailResponse`, `BuildInfoView`,
  `EngineLimitsView`, `RequestLimitsView`, `WorkspaceLimitsView`, `EngineJobLimitsView`,
  `AgentLimitsView`, `EventLimitsView`, `OverviewResponse`, `OverviewCountsView`,
  `ConnectResponse`, `LoopbackView`, `ConnectAuthView`, `ConnectContractView`,
  `ConnectTransportView`, `ConnectMcpView`, `DesktopConnectionView`, `WatchResponse`,
  `WatchRootView`, `WatchGapCountersView`, `WatchStreamView`, `WatchSubscriptionView`,
  `WatchScriptableView`, `HelpIndexQuery`, `HelpTopicSummaryView`, `HelpIndexResponse`,
  `HelpTopicResponse`.
- routes: 259 route templates under `/v1` (was 252).
- **Behaviour-only, no wire shape change:** `GET /v1/scrapbooks/{id}/report.pdf` now answers a
  rendered PDF instead of the dated `report_pdf_unavailable` refusal (the code remains in the
  closed vocabulary); no type, route or error-code change.
- 578 golden cases (was 546; +32 new types; the `CheckRequest` type gained an omitted optional field,
  so its canonical golden is unchanged).

## schema_revision 26

The debugger source-editing gaps (`docs/gaps-dap-source.md`): two additive DAP routes and the
capability field that gates them. No existing route, error code or event type changes.

- **`POST /v1/dap/sessions/{id}/inline_values`** — the DAP `inlineValues` request at a stop:
  `DapInlineValuesRequest { frame, line, generation? }` →
  `DapInlineValuesResponse { frame, values: [DapInlineValueView], generation }`. The engine relays
  the adapter's rendered text and resolves the adapter's lookup/evaluatable forms through the
  adapter's own `evaluate`; it never evaluates an expression itself.
- **`POST /v1/dap/sessions/{id}/run_to_cursor`** — a temporary source breakpoint plus continue:
  `DapRunToCursorRequest { path, line, thread?, generation?, source_sha256? }` →
  `DapRunToCursorResponse { session, state, path, line, verified_line?, generation }`. The point is
  verified by the adapter before the continue (an unverified point is a typed
  `dap_request_failed` refusal with the previous set restored) and removed at the next stop.
- `DapCapabilitiesView` gains `inline_values` (the adapter's `supportsInlineValues`); the nested
  capability block changes `DapSessionView`/`DapSessionsResponse` goldens as a consequence. The
  log-point capability (`log_points`) already existed.
- New types (5 new golden cases): `DapInlineValuesRequest`, `DapInlineValueView`,
  `DapInlineValuesResponse`, `DapRunToCursorRequest`, `DapRunToCursorResponse`.
- routes: 261 route templates under `/v1` (was 259).
- 583 golden cases (was 578; +5 new types; `DapCapabilitiesView`/`DapSessionView`/
  `DapSessionsResponse` goldens changed for the nested capability field).

## schema_revision 27

The SCM gap phase (`docs/gaps-scm-lines.md`): per-line stage/unstage/discard and the SCM
inspector's Info/Outline tabs. Three additive routes, ten new types; no existing route, error
code, event type or field changes.

- **`POST /v1/git/lines`** — stage, unstage or discard a subset of changed lines:
  `GitLineDecisionRequest { workspace, path, staged, base_sha256, decision, selection:
  [GitLineSelectionView { hunk_id, lines }] }` → `GitLineDecisionResponse { workspace, path,
  decision, applied, target, staged, lines }`. The patch is built from the listing's own hunks by
  the `git add -p` transform (unselected changes become the target side's content) and applied
  argv-only: `git apply --cached` for stage, `-R --cached` for unstage, `-R` for discard. A
  `base_sha256` mismatch is `git_stale`; a binary patch, a cut patch, an unknown hunk id, a
  context/out-of-range line or a no-trailing-newline partial selection is `git_invalid_hunk`.
- **`GET /v1/git/info`** — the inspector's Info tab: `GitFileInfoResponse { workspace, path,
  status, language?, size, binary, encoding, staged: GitSideInfoView, unstaged:
  GitSideInfoView }`. `language` is the index language id (absent for unknown extensions),
  `encoding` is one of `GitFileEncodingView`'s `utf8`/`utf16le`/`utf16be`/`binary`/`unknown`/
  `absent`, and the two `GitSideInfoView { changed, status, added, removed }` values split the
  change by side (a clean file has no info: `file_not_found`).
- **`GET /v1/git/outline`** — the tree-sitter document-symbol fallback for the Outline tab:
  `GitOutlineResponse { workspace, path, symbols: [GitOutlineSymbolView { name, kind, container?,
  line, level }], source, truncated }`. The UI asks the language server's `documentSymbol` first
  and uses this route when no server serves the file's language.
- routes: 264 route templates under `/v1` (was 261).
- 593 golden cases (was 583; +10 new types; `Routes` changed for the three additive routes).

## schema_revision 28

The gap phase reposcrap (`docs/gaps-reposcrap.md`): the native repository scraper, replacing the old
Python `reposcrap` worker with the four-phase `add` → `scan` → `extract` → `refresh` pipeline plus
search/context/list/report. Eleven additive routes, twenty-four new types and four new error codes;
no existing route, type, field or event changes.

- **`GET|POST /v1/repos/scrap`** — the scrapbook list (`ReposcrapListResponse`) and `add`
  (`ReposcrapAddRequest`, confirmation `confirm:"call"`) which returns `ReposcrapJobResponse`
  (the row plus a durable `JobView`).
- **`GET|DELETE /v1/repos/scrap/{name}`** — the row plus the recorded candidates/docs/CI
  (`ReposcrapGetResponse`), and deletion (`ReposcrapDeleteResponse`).
- **`POST /v1/repos/scrap/{name}/scan`** — static detection as a durable job
  (`ReposcrapJobResponse`), writing `scan.json` and copying nothing.
- **`POST /v1/repos/scrap/{name}/extract`** — the licence gate and payload write
  (`ReposcrapExtractRequest`: `policy`, `check`, `max_bytes`, `confirm`) as a job.
- **`POST /v1/repos/scrap/{name}/refresh`** — a synchronous plan (`ReposcrapRefreshRequest`:
  `fetch`, `dry_run`, `report`, `policy`, `confirm`) answered as `ReposcrapRefreshResponse`
  (`ReposcrapRefreshPlanView`, optional job); an applied refresh is a durable job.
- **`GET /v1/repos/scrap/search`** — FTS5/literal/regex search (`ReposcrapSearchQuery`,
  `ReposcrapSearchResponse`, `ReposcrapSearchHitView`).
- **`GET /v1/repos/scrap/{name}/context/{id}`** — a bounded, deterministic context pack
  (`ReposcrapContextQuery`, `ReposcrapContextResponse`, `ReposcrapSymbolView`).
- **`GET /v1/repos/scrap/{name}/report.md` / `report.pdf`** — the catalogue report bytes (the
  shared `pdf-writer` renderer; no new type).
- **Types:** `ReposcrapSourceView`, `ReposcrapLicenceView`, `ReposcrapBuildView`,
  `ReposcrapCheckSummaryView`, `ReposcrapCandidateView`, `ReposcrapBookView`,
  `ReposcrapListResponse`, `ReposcrapAddRequest`, `ReposcrapJobResponse`,
  `ReposcrapExtractRequest`, `ReposcrapRefreshRequest`, `ReposcrapRefreshPlanView`,
  `ReposcrapFileChangeView`, `ReposcrapRefreshResponse`, `ReposcrapDocView`, `ReposcrapCiView`,
  `ReposcrapGetResponse`, `ReposcrapSearchQuery`, `ReposcrapSearchHitView`,
  `ReposcrapSearchResponse`, `ReposcrapContextQuery`, `ReposcrapSymbolView`,
  `ReposcrapContextResponse`, `ReposcrapDeleteResponse`.
- **Error codes:** `reposcrap_not_found` (404), `reposcrap_exists` (409, `force` required),
  `reposcrap_diverged` (409, refresh is a fast-forward), `reposcrap_candidate_not_found` (404).
- routes: 275 route templates under `/v1` (was 264).
- 617 golden cases (was 593; +24 new types; `Routes` changed for the eleven additive routes,
  `ErrorCodeVocabulary` for the four codes, `ContractInfo` for the revision; the
  `CapabilitiesView`/`CapabilityFeaturesView` fixtures carry the live 275-route count).


## schema_revision 29

The gap phase git-history (`docs/gaps-git-history.md`): structured blame, the bounded history graph,
one commit's detail, one file at a commit, the remote list and the three network verbs fetch/pull/push.
Eight additive routes, nineteen new types and nine new error codes; no existing route, type, field or
event changes. Everything is argv-only `codedon-core::git` (no shell, no libgit2); the network verbs
set `GIT_TERMINAL_PROMPT=0`, never force a push, and never prompt for a credential.

- **`GET /v1/git/blame`** — `git blame --porcelain` parsed into `GitBlameResponse`
  (`GitBlameQuery`: `workspace`, `path`, optional `rev`; rows `GitBlameLineView`: line, commit,
  short, author, author_time, summary, boundary), bounded at 5,000 rows. An uncommitted work-tree
  line carries the all-zero commit and `Not Committed Yet`, exactly as git reports it.
- **`GET /v1/git/history`** — a bounded `git log` page (`GitHistoryQuery`: optional `branch`,
  optional `path`, optional `limit`) answered as `GitHistoryResponse` (`GitHistoryCommitView` rows
  with parents/refs/author/author_time/subject and the computed graph `lane`, `GitHistoryEdgeView`
  parent edges); default 50 rows, max 500, with `truncated` from one look-ahead row.
- **`GET /v1/git/commit`** — one commit's identity, body and changed files (`GitCommitQuery` →
  `GitCommitDetailResponse`, `GitCommitFileView` with status, optional rename source and
  added/removed line counts; `files_skipped` counts paths this host's path type cannot represent).
- **`GET /v1/git/show`** — one file's text at one commit, read-only (`GitShowQuery` →
  `GitShowResponse`; non-UTF-8 is `binary` with no text, 512 KiB cap).
- **`GET /v1/git/remotes`** — the configured remotes and the checked-out branch's upstream state
  (`GitRemotesQuery` → `GitRemotesResponse`, `GitRemoteView`: name, display url with no userinfo,
  upstream, ahead, behind, tracking refs).
- **`POST /v1/git/fetch` / `POST /v1/git/pull` / `POST /v1/git/push`** — `GitRemoteRequest`
  (optional `remote`/`branch`) answered as `GitRemoteResponse` (`GitRemoteOperationView`,
  `GitRemoteStepView` progress lines with credentials redacted, `up_to_date`/`updated`,
  `duration_ms`). Pull is fetch + `merge --ff-only`; a divergence is refused before anything moves.
  Push is never forced: behind, diverged and rejected pushes are typed refusals. The verbs are
  trust-gated like every other mutation and publish `git.changed` with the verb as the operation.
- **Error codes:** `git_no_remote` (409), `git_no_upstream` (409), `git_detached_head` (409),
  `git_auth_failed` (502), `git_diverged` (409), `git_non_fast_forward` (409),
  `git_remote_rejected` (409), `git_invalid_revision` (400), `git_invalid_remote` (400).
- routes: 283 route templates under `/v1` (was 275).
- 636 golden cases (was 617; +19 new types; `Routes` changed for the eight additive routes,
  `ErrorCodeVocabulary` for the nine codes, `ContractInfo` for the revision; the
  `CapabilitiesView`/`CapabilityFeaturesView` fixtures carry the live 283-route count).

## schema_revision 30

The gap phase reposcrap-watch (`docs/gaps-reposcrap-watch.md`): the persisted per-book search index
and the clone watcher. Additive — three new routes and five new types, plus status fields on the
scrapbook row; no route, type, field or error code is removed or retyped, and no new error code is
added.

- **`POST /v1/repos/scrap/{name}/reindex`** — rebuild one scrapbook's persisted SQLite FTS5 index
  (`<data>/reposcrap/<name>/index.db`) as a durable native job (`reposcrap_reindex`); the answer is
  the existing `ReposcrapJobResponse`.
- **`POST /v1/repos/scrap/{name}/check`** — fetch the clone's upstream (when it has a remote) and
  record whether a refresh would change anything, without planning, merging or re-extracting;
  `ReposcrapCheckResponse` (`format`, `book`, `update_available`, `local_commit`,
  `remote_commit`, `fetched`, `checked_at`).
- **`POST /v1/repos/scrap/{name}/watch`** — persist the watcher's auto-refresh preference
  (`ReposcrapWatchRequest {auto_refresh, confirm?}`); the answer is the updated
  `ReposcrapBookView`.
- **`ReposcrapBookView`** gains `index` (`ReposcrapIndexView`: `state`
  `ready|stale|missing|corrupt|rebuilding`, `commit`, `rows`, `files`, `candidates`,
  `indexed_at`, `db_bytes`, `truncated`), `update_available`, `auto_refresh` and optional
  `last_check` (`ReposcrapLastCheckView`: `at`, `local_commit`, `remote_commit`, `up_to_date`).
  The index status is the stored row's status derived from `meta.json` plus the database file,
  so a missing file is never silently reported as ready.
- **`ReposcrapListResponse`** gains `watcher` (`ReposcrapWatcherView`: `available`, `watched`,
  `debounce_ms`), the honest platform-watcher state.
- routes: 286 route templates under `/v1` (was 283).
- 641 golden cases (was 636; +5 new types; `ReposcrapBookView`, `ReposcrapGetResponse`,
  `ReposcrapJobResponse`, `ReposcrapListResponse`, `ReposcrapRefreshResponse`, `Routes`,
  `CapabilitiesView`, `StatusResponse` changed; the `CapabilitiesView`/`StatusResponse`
  fixtures carry the live 286-route count).

## schema_revision 31

The gap phase remote jobs & branches (`docs/gaps-git-remote-jobs.md`): the remote verbs become
durable B3 jobs and branch management is exposed. Additive for types/fields/codes; **the three
remote-verb routes change their response type** (`GitRemoteResponse` → `GitRemoteJobResponse` and
the `202 Accepted` status), which is the announced wire change of this revision.

- **`POST /v1/git/fetch` / `POST /v1/git/pull` / `POST /v1/git/push`** — now answer `202 Accepted`
  with `GitRemoteJobResponse` (`workspace`, `operation`, resolved `remote`, optional `branch`, the
  preflight `ahead`/`behind` and the submitted `JobView`). The verb runs as a durable B3 job of
  kind `git`: its log is the progress stream (`GET /v1/jobs/{id}/log`, git's own lines with
  credentials scrubbed when the job settles), cancellation/retry are the job routes, a crash
  mid-verb recovers as `interrupted` (never success), and the argv is the exact git argv (argv-only,
  never forced, prompt-free environment).
- **`GET /v1/git/remote-jobs/{id}`** — the durable job's state plus, once it settled, its typed
  result: `GitRemoteJobResultResponse { ..., job, settled, outcome?, refusal? }`; `outcome` is the
  existing `GitRemoteResponse` (observed ahead/behind after the operation, redacted progress lines,
  `up_to_date`/`updated`, `duration_ms`) and `refusal` is `GitRemoteRefusalView { code, message,
  exit_code?, stderr? }` — the same typed codes the synchronous verb returned (`git_auth_failed`,
  `git_diverged`, `git_non_fast_forward`, `git_remote_rejected`, `git_timeout`, …). An
  `interrupted` job carries neither.
- **`POST /v1/git/branches`** — create one local branch without switching to it
  (`GitBranchCreateRequest { workspace, name, start_point? }` → `GitBranchCreateResponse`).
- **`POST /v1/git/branches/rename`** — rename one local branch (the checked-out branch may be
  renamed): `GitBranchRenameRequest` → `GitBranchRenameResponse`.
- **`POST /v1/git/branches/delete`** — delete a local branch, or one remote-tracking ref locally
  (`remote_tracking: true`): `GitBranchDeleteRequest` → `GitBranchDeleteResponse`. Never forced:
  the checked-out branch is `git_branch_checked_out`, an unmerged branch is
  `git_branch_not_merged`, and `git branch -D` is never passed.
- **`POST /v1/git/branches/upstream`** — set (`upstream: "origin/main"`, which must exist) or unset
  (absent) one branch's upstream: `GitBranchUpstreamRequest` → `GitBranchUpstreamResponse`.
- **`GitBranchView`** gains `upstream` (the configured upstream ref); **`GitBranchesResponse`**
  gains `remotes` (`GitRemoteBranchView { name, remote, branch, ahead, behind }`), the
  remote-tracking branch rows with their local counterpart's drift.
- **Error codes:** `git_branch_not_found` (404), `git_branch_exists` (409),
  `git_branch_checked_out` (409), `git_branch_not_merged` (409).
- routes: 291 route templates under `/v1` (was 286).
- 653 golden cases (was 641; +12 new types; `GitBranchView`, `GitBranchesResponse`, `Routes`,
  `ErrorCodeVocabulary`, `ContractInfo`, `CapabilitiesView`/`StatusResponse` changed; the
  `CapabilitiesView`/`StatusResponse` fixtures carry the live 291-route count).

## schema_revision 32

The gap phase tags/worktrees/submodules (`docs/gaps-git-tags-worktrees.md`): local/remote tags,
worktree management (confined to the engine's configured worktrees root), declared submodule state
and bounded submodule actions, plus the status-bar branch control the UI now renders. Purely
additive: eleven routes, twenty-four types and eleven error codes; no existing type changes.

- **`GET /v1/git/tags`** — local tags and, when `remote` is named, that remote's published tags:
  `GitTagsResponse { workspace, tags: GitTagView[], remote?, remote_tags, remote_truncated }`.
  Local rows carry `target`, `short`, RFC 3339 `date` and `annotated`; a remote row carries
  `target`/`annotated` (inferred from the peeled ref) and **no date**, because `git ls-remote` cannot
  reveal a tag date without fetching the object.
- **`POST /v1/git/tags`** — create one tag: `GitTagCreateRequest { workspace, name, target?,
  message? }` → `GitTagCreateResponse { workspace, tag, annotated }`. A message creates an
  annotated tag (`git tag -a -m`); its absence creates a lightweight one. Invalid names are
  `git_invalid_tag` (400), duplicates `git_tag_exists` (409), an unknown target
  `git_invalid_revision` (400).
- **`POST /v1/git/tags/delete`** — delete one **local** tag (`git tag -d`); a missing tag is
  `git_tag_not_found` (404). No route deletes a tag on a remote.
- **`GET /v1/git/worktrees`** — `GitWorktreesResponse { workspace, root, worktrees }` where `root`
  is the configured engine worktrees root and each `GitWorktreeView` carries `path`, `head`,
  `branch?`, `detached`, `bare`, `locked`/`lock_reason?`, `prunable`/`prune_reason?`, `main` and
  `current`.
- **`POST /v1/git/worktrees`** — add one linked worktree (`branch` required, `create_branch` and
  `start_point?`): the optional `path` is **relative to the worktrees root** and refused (400) when
  it escapes, so an absolute path or `..` never reaches git. Existing paths are
  `git_worktree_exists` (409), a branch checked out elsewhere is `git_branch_checked_out`.
- **`POST /v1/git/worktrees/remove`** — remove by absolute path; typed refusals
  `git_worktree_current` (409), `git_worktree_locked` (409), `git_worktree_dirty` (409),
  `git_worktree_not_found` (404). Removal is never forced.
- **`POST /v1/git/worktrees/prune`** — `git worktree prune -v`; `GitWorktreePruneResponse.pruned`
  carries git's own bounded `Removing worktrees/…` lines.
- **`GET /v1/git/submodules`** — `GitSubmodulesResponse { workspace, available, submodules }`.
  `available: false` means the repository has no `.gitmodules`; each `GitSubmoduleView` carries
  `path`, `url?`, `pin`/`short`, `commit?`, `dirty`, `state`
  (`uninitialized|initialized|modified`) and `branch?`.
- **`POST /v1/git/submodules/init|update|sync`** — one bounded action for every declared submodule
  or one named path: `GitSubmoduleActionRequest { workspace, path? }` →
  `GitSubmoduleActionResponse { workspace, action, path?, lines, truncated }`. Without
  `.gitmodules` every action is `git_submodule_unavailable` (409); an undeclared path is
  `git_submodule_not_found` (404). `update` runs `git submodule update --init --checkout` — git has
  no `--ff-only` for submodule update, so the safe non-forced checkout at the recorded pin is the
  engine's form: no `--force`, no `--remote`, no recursion, and git refuses to overwrite local
  changes.
- **Error codes:** `git_invalid_tag` (400), `git_tag_exists` (409), `git_tag_not_found` (404),
  `git_worktree_invalid_path` (400), `git_worktree_exists` (409), `git_worktree_not_found` (404),
  `git_worktree_locked` (409), `git_worktree_dirty` (409), `git_worktree_current` (409),
  `git_submodule_unavailable` (409), `git_submodule_not_found` (404).
- routes: 302 route templates under `/v1` (was 291).
- 677 golden cases (was 653; +24 new types; `Routes`, `ErrorCodeVocabulary`, `CapabilitiesView`
  and `StatusResponse` changed; the `CapabilitiesView`/`StatusResponse` fixtures carry the live
  302-route count).

## schema_revision 33

Gap phase merge-conflict editor: the three-way merge/conflict surface over the existing `/v1/git`
family. Five additive routes, eighteen new wire types and seven new error codes; **no existing type
changed** apart from the derived route counts in `Routes`, `CapabilitiesView`, `StatusResponse` and
`ErrorCodeVocabulary`. The engine runs git argv-only (no shell); the work-tree copy and the three
stage blobs are read with `git cat-file -s`/`git cat-file blob` selectors `:<stage>:<path>`; a
resolution is written through the ordinary conditional file write (`PUT /v1/files/write` semantics)
and then `git add`ed through the existing stage route.

- **`GET /v1/git/conflicts`** — `GitConflictsResponse { workspace, operation?, files, truncated }`.
  `files` are the `git status --porcelain=v2` unmerged rows joined with `git ls-files -u`: each
  `GitConflictFileView` carries `path`, the mapped `code`
  (`both_modified|both_added|deleted_by_us|deleted_by_them|added_by_us|added_by_them|both_deleted|unknown`),
  the index `kind` (`text|symlink|submodule|unknown`) and `worktree_present`. `operation` is the
  detected `merge|rebase|cherry_pick`; it is absent when no merge, rebase or cherry-pick is in
  progress (`git am` is deliberately not claimed).
- **`GET /v1/git/conflict`** — `GitConflictDataQuery { workspace, path }` →
  `GitConflictDataResponse { workspace, path, code, kind, operation?, base?, ours?, theirs?,
  worktree?, regions }`. `base`/`ours`/`theirs` are the present stage blobs
  (`GitConflictSideView { stage, oid, bytes, text }`). `worktree` is the decoded copy
  (`bytes`, `sha256` — the resolve route's `base_sha256`, `text`, `bom`, `eol`
  (`lf|crlf|cr|mixed`), `trailing_newline`, `has_markers`). `regions` are the conflict blocks
  parsed from the standard seven-character markers (`<<<<<<<`, optional `|||||||` diff3 base,
  `=======`, `>>>>>>>`), with `start`/`end` as **UTF-16 code-unit** offsets into `worktree.text`
  (the unit `String.prototype.slice` uses), so CRLF terminators, a UTF-8 BOM and a missing trailing
  newline survive an exact splice. A binary (NUL or non-UTF-8) side or copy is `binary_file` (415);
  a side/copy over 512 KiB or the 1 MiB total is `git_conflict_too_large` (413); a symlink,
  submodule or missing work-tree copy is `git_conflict_unsupported` (422); malformed or **nested**
  markers are `git_conflict_markers` (422) with the offending line — nothing is guessed.
- **`POST /v1/git/conflict/resolve`** — `GitConflictResolveRequest { workspace, path, text,
  base_sha256, confirm }` → `GitConflictResolveResponse { workspace, path, digest, staged,
  remaining }`. `confirm` must be true; `base_sha256` must equal the work-tree copy's current
  digest (`git_stale` 409 with `expected`/`current` otherwise). The text is written through the
  ordinary conditional file write (so trust, the secret policy and the 1 MiB write cap still
  apply), then `git add -- <path>` clears the unmerged stages; `remaining` is the conflicted-path
  count afterwards.
- **`POST /v1/git/conflicts/abort`** — `GitConflictAbortRequest { workspace, operation }` →
  `GitConflictAbortResponse { workspace, operation, aborted }`. The engine re-detects the
  operation and refuses a mismatch (`git_operation_mismatch` 409) and a missing operation
  (`git_no_operation` 409) before running exactly `git merge --abort`, `git rebase --abort` or
  `git cherry-pick --abort`.
- **`POST /v1/git/conflicts/continue`** — `GitConflictContinueRequest { workspace }` →
  `GitConflictContinueResponse { workspace, operation, next_operation?, remaining }`. Every
  unmerged file must be resolved and staged first (`git_conflict_unresolved` 409 otherwise); the
  operation is continued with the editor disabled (`-c core.editor=true merge|rebase|cherry-pick
  --continue`), and a continue that stops on a new conflict is the same typed
  `git_conflict_unresolved`, naming the count.
- **Error codes:** `git_no_operation` (409), `git_operation_mismatch` (409), `git_not_conflicted`
  (409), `git_conflict_unresolved` (409), `git_conflict_markers` (422),
  `git_conflict_unsupported` (422), `git_conflict_too_large` (413).
- routes: 307 route templates under `/v1` (was 302).
- 695 golden cases (was 677; +18 new types; `Routes`, `ErrorCodeVocabulary`, `CapabilitiesView`
  and `StatusResponse` changed; the `CapabilitiesView`/`StatusResponse` fixtures carry the live
  307-route count).

## schema_revision 34

Gap phase merge-conflict **remaining cases**: the conflict surface now resolves the whole-side cases
the revision-33 editor deliberately refused, and claims `git am`. One additive route
(`POST /v1/git/conflict/action`), three new types, six fields added to existing response types and the
`am` value added to `GitConflictOperationView`. Every change is additive; no field was removed or
retyped. Contract revision **34**, **698 golden cases** (was 695), **308 route templates** (was 307).

- **`POST /v1/git/conflict/action`** — `GitConflictActionRequest { workspace, path, action
  (keep_ours|keep_theirs|delete), confirm }` → `GitConflictActionResponse { workspace, path, action,
  staged, deleted, remaining }`. `confirm` must be true (`invalid_request` 400 otherwise). The engine
  re-reads the unmerged stages first: `keep_ours`/`keep_theirs` run exactly `git checkout --ours
  -- <path>` or `git checkout --theirs -- <path>` and then stage the path (the same ordinary `git
  add` the stage route uses), `delete` runs `git rm -f -- <path>`. A submodule gitlink is rewritten
  through the index (`git update-index --add --cacheinfo 160000,<oid>,<path>`) and never checked out;
  a symbolic link is materialised by git itself and never dereferenced by the engine. The requested
  side must have an unmerged stage (`git_conflict_unsupported` 422 otherwise), the path must be
  conflicted (`git_not_conflicted` 409), the workspace must be trusted, and the action must leave no
  unmerged stage (checked after git runs; a mismatch is a typed `git_error` 500, never claimed as
  success). `remaining` is the conflicted-path count afterwards.
- **`GET /v1/git/conflict` now answers for the cases revision 33 refused, as data with no decoding:**
  a binary or non-UTF-8 side is reported with `binary: true`, `readable: false`, an empty `text`, and
  its `bytes`/`digest`; a side or copy above the read caps is `readable: false` with a stated `note`
  (a whole-side choice stays possible); a symbolic link's stage blobs are reported as their target
  text (`target`) with mode `120000` and the work-tree copy is deliberately not read (no
  dereference); a submodule gitlink is reported by mode `160000` and object id with no blob read.
  `GitConflictSideView` gains `mode`, `readable`, `binary`, `digest?`, `target?`;
  `GitConflictWorktreeView` gains `readable`, `binary`.
- **Custom conflict-marker sizes** (`.gitattributes` `conflict-marker-size=<n>`, including nested
  attribute files, read through `git check-attr`): `GitConflictDataResponse` gains `marker_size`,
  `marker_attribute?`, `merge_attribute?`, `marker_note?` and `note?`. Valid 1..=1024 lengths are
  parsed with exactly that many marker characters (never the standard seven); an invalid value falls
  back to git's default seven with a stated reason (git itself warns and uses seven); a custom
  `merge=<driver>` attribute with no markers is a whole-file conflict with a named reason; a length
  above 1024 is not scanned and is a whole-file conflict with a stated reason. No false parses: a
  file whose markers do not match the honoured size has no regions.
- **`git am`** is claimed: `GitConflictOperationView` gains `am`, detected from
  `rebase-apply/applying` (a rebase using the apply backend keeps its `rebasing` marker), with
  `git am --abort` and `-c core.editor=true git am --continue` behind the same operation-recheck,
  trust and conflict-count gating as merge/rebase/cherry-pick. The revision-33 note that `git am` is
  not claimed is superseded.
- routes: 308 route templates under `/v1` (was 307); 698 golden cases (was 695; +3 action types;
  the changed response fixtures carry the new fields and the route counts in `Routes`,
  `CapabilitiesView`, `StatusResponse` and `ErrorCodeVocabulary` were updated).

## schema_revision 35

- No route or type-shape change. The product version carried in the process/health/status/index
  fixtures moved to `0.1.1` for the release rebuild (the engine now reports 0.1.1 and the installer
  is a real N -> N+1 upgrade). Routes remain 308; the golden case count is unchanged.

## schema_revision 36

- **`GET /v1/agents/sessions/{id}/turn_evidence`** — the engine's `TurnEvidence` draft for the most
  recent settled turn, previously only readable internally when creating a receipt. The response is
  `AgentTurnEvidenceResponse { evidence? }`; `AgentTurnEvidenceView` carries the harness/adapter,
  policy, tier, turn id, start/end/stop/status, prompt and transcript SHA-256s, transcript path/lines,
  changed paths, the heuristic attribution label, and `AgentTurnToolCallView[]`; each tool call can
  carry `AgentTurnPermissionView { request_id, decision, policy_sha256, nonce }`. No new evidence is
  invented: every field is the engine's recorded draft, and an absent settled turn is `evidence`
  omitted rather than a fabricated row. Routes are 309 (was 308); 702 golden cases (was 698).

## schema_revision 37

- **Durable attention** (`GET /v1/attention`, `POST /v1/attention/dismiss`): the engine derives one
  list from persisted failed/interrupted jobs, failed/error checks and live agent permission
  requests. Dismissals are persisted by the engine (agent approvals are refused), so an
  acknowledged failure does not return after restart. `AttentionItemView` carries a stable
  `job:`/`check:`/`agent:`/`terminal:` id, source, severity, title/detail, observed time, target
  command and action label; `AttentionResponse` is the list. Declared `OSC 7501; blocked` terminal
  sessions and bounded confirmation-menu lines are terminal rows (the latter labelled heuristic);
  live agent/terminal needs-you rows are not dismissible. Routes are 311 (was 309); 706 golden cases (was
  702).

## schema_revision 38

- **Pre-turn checkpoints** for cause-attributed undo: `GET
  /v1/agents/sessions/{id}/turns/{turn}/checkpoint` returns the bounded pre-turn preview (changed
  and deleted files, created files kept on undo, cap/skip facts); `POST
  /v1/agents/sessions/{id}/turns/{turn}/checkpoint/undo` restores the pre-turn bytes with an explicit
  `confirm:true`. A checkpoint is captured when a turn starts (direct or drained from the queue),
  under hard caps
  (2,000 files / 64 MiB / 4 MiB per file); `.git` and symlinks are skipped, as are files the core
  secret classifier flags. Retention keeps the newest 5 turns per session and 20 sessions. Undo never
  deletes files created during the turn. Routes are 313 (was 311); 710 golden cases (was 706).

## schema_revision 39

- **Undo preview line counts**: `AgentCheckpointFileView` now carries `insertions` and `deletions` for
  each changed/deleted file, so the undo dialog shows `+N −M` alongside the path and status. This is
  a preview of the checkpoint diff, not a source or receipt claim. Routes remain 313; 710 goldens.

## schema_revision 40

- **Opt-in removal of turn-created files**: `AgentCheckpointUndoRequest.remove_created` accepts only
  paths the preview listed as created; anything else is ignored. `AgentCheckpointUndoResponse.removed`
  reports what was removed, and `created_kept` what remains. Default is still to keep every created
  file. Routes remain 313; 710 goldens.

## schema_revision 41

- **Tool argument hashes**: `AgentTurnToolCallView.raw_input_sha256` carries the SHA-256 of the
  adapter's `rawInput` when it exposed one. Arguments are hashed and discarded, never stored or
  returned. Routes remain 313; 710 goldens.

## schema_revision 42

- **Policy replay of settled actions**: `POST /v1/agents/sessions/{id}/policy_replay` takes a proposed
  policy and returns each observed tool call with its derived category, inside-cwd fact, the decision
  actually given, and the proposed route/reason. It is a dry run: nothing is granted, remembered or
  written. Routes are 314 (was 313); 713 golden cases (was 710).

## schema_revision 43

- **In-app merge, rebase and cherry-pick starts**: `POST /v1/git/operation` takes
  `{workspace, kind: "merge"|"rebase"|"cherry_pick", target}` and runs git's own argv
  (`merge --no-edit`, `rebase`, `cherry-pick --no-edit`, editor disabled, never forced, never
  autostashing) through the guarded runner. `GitOperationResponse` is a **typed success either way**:
  `state: "completed"` carries the new `head`, while `state: "conflicted"` carries the in-progress
  `in_progress` operation and the unmerged `conflicts` count so the client opens the existing
  merge-conflict editor. A git failure that left no operation in progress is the ordinary typed git
  error, so a conflict is never a fake success and a failure is never a fake conflict.
- **In-app revert**: `POST /v1/git/revert` takes `{workspace, commit}` and runs
  `git -c core.editor=true revert --no-edit <commit>`. `GitRevertResponse` has the same typed
  completed/conflicted shape; a revert conflict is now a first-class in-progress operation.
- **`revert` joins the conflict operation vocabulary**: `GitConflictOperationView` gains `revert`
  (`REVERT_HEAD` detection, `git revert --abort|--continue` through the existing abort/continue
  routes). Existing clients that switch exhaustively on the enum must add the value; that is why
  this is a schema revision rather than a silent addition.
- Routes are 316 (was 314); 719 golden cases (was 713).
## schema_revision 44

- **The code-lens Debug action is a durable job, not a blocking 180 s build**:
  `POST /v1/lsp/code_lens/debug/start` takes `LspDebugLensStartRequest {workspace, arguments,
  confirm}` (the same `rust-analyzer.debugSingle` runnable and `confirm:"debug"` token the
  synchronous path used), submits a `kind:"debug_lens"` durable B3 job with the bounded
  `cargo … --message-format=json` build plan and returns `202 Accepted` with
  `LspDebugLensStartResponse {job, plan}`. The build is cancelable through the existing
  `POST /v1/jobs/{id}/cancel`, its phase is `GET /v1/jobs/{id}`, and its bounded log is
  `GET /v1/jobs/{id}/log`; the start request never waits for the build.
- **`GET /v1/lsp/code_lens/debug/{id}`** returns `LspDebugLensStatusResponse {job, plan?, outcome}`:
  the engine maps the settled job's log to the one compiled artifact and starts the DAP session at
  most once. `LspDebugLensOutcomeView.state` is
  `pending|started|refused|failed|cancelled|interrupted`; `session` carries the real
  `DapSessionView`; `refusal` carries the typed token (`debug_target_unresolved`,
  `debug_target_ambiguous`, `debug_build_failed`, `debug_build_timeout`,
  `debug_build_output_too_large`, `debug_program_outside_workspace`, `dap_adapter_not_found`,
  `debug_session_failed`, `debug_lens_session_lost`). A failed, cancelled or interrupted build
  starts no session; polling after a success returns the same session id.
- The old synchronous `POST /v1/lsp/execute_command` `confirm:"debug"` path is unchanged for
  compatibility; the product flow is the two routes above.
- routes: 318 route templates under `/v1` (was 316); 724 golden cases (was 719; the five new
  debug-job types, and the `Routes`/`CapabilitiesView`/`StatusResponse` route counts, were updated).

## schema_revision 45

Two verified P1 gaps close in one revision: **compound launch configurations** start every
referenced configuration as its own independent session, and **submodule actions** become durable
B3 jobs. Both add types and change existing response shapes; no error codes changed.

- **Compound launch configurations** (the DAP `startDebugging` semantics, owned by the engine).
  `DapConfigResponse`/`DapConfigSetRequest` gain `compounds: [DapCompoundView {name,
  configurations}]`, and `POST /v1/dap/config/import` imports the `compounds` array from
  `.vscode/launch.json`/`.codedon/launch.json`: a compound is stored only when every configuration
  it names resolves against the merged stored set (a missing reference is a `skipped` reason), and
  `preLaunchTask`/`postDebugTask` are reported as not imported because a compound start runs no
  task. `DapImportSourceView` gains `compounds` (the declared count) and
  `DapConfigImportResponse` gains `compounds: [DapImportedCompoundView {name, configurations,
  source}]`.
- **`POST /v1/dap/compounds/start`** takes `DapCompoundStartRequest {workspace, name,
  breakpoints, watches, file?, exception_filters, exception_filter_options,
  function_breakpoints}` — the same per-session state a single start sends — and starts every
  referenced stored configuration as an **independent debug session**, answering
  `DapCompoundStartResponse {workspace, compound, results}` where each
  `DapCompoundConfigResultView {configuration, session?, error?}` carries either the created
  session id or a typed `DapCompoundErrorView {code, message}`. A member's failure never hides
  another member's session and never fabricates one. Compound starts get their own batch budget
  (16 engine-wide, 8 per workspace) because the ordinary 2/1 caps would refuse every multi-member
  compound; every member is still an ordinary session with every existing rule. `DapSessionView`
  gains optional `compound` (the compound that started it). The adapter-facing `startDebugging`
  reverse request is still a typed refusal: an adapter cannot start child sessions, and the
  explicit compound route is how a multi-target start happens.
- **Submodule actions are durable jobs.** `POST /v1/git/submodules/init|update|sync` keep their
  paths and request (`GitSubmoduleActionRequest`) but now answer `202 Accepted` with
  `GitSubmoduleJobResponse {workspace, action, path?, job}` instead of running git inside the
  request; `GitSubmoduleActionResponse` is removed. The submitted argv is the exact
  `git submodule init|update --init --checkout|sync [-- <path>]` argv (argv-only, never `--force`,
  never `--remote`, never recursive), progress is the job log (`GET /v1/jobs/{id}/log`),
  cancellation is `POST /v1/jobs/{id}/cancel`, and the post-outcome repository truth is
  `GET /v1/git/submodules`. A cancelled/failed job reports its real phase; it is never a fake
  success.
- Routes are 319 (was 318; the one new route is `POST /v1/dap/compounds/start` — the three
  submodule routes already existed and changed only their response shape).
- 730 golden cases (was 724): +7 new types (`DapCompoundView`, `DapImportedCompoundView`,
  `DapCompoundStartRequest`, `DapCompoundErrorView`, `DapCompoundConfigResultView`,
  `DapCompoundStartResponse`, `GitSubmoduleJobResponse`), −1 removed
  (`GitSubmoduleActionResponse`), and `DapConfigResponse`, `DapConfigSetRequest`,
  `DapConfigImportResponse`, `DapImportSourceView`, `DapSessionView`, `Routes`,
  `CapabilitiesView`/`StatusResponse` changed.

## schema_revision 46

Commit-to-commit diff for the SCM History surface.

- **`GET /v1/git/compare?workspace&from&to`** answers
  `GitCommitCompareResponse {workspace, from, to, files, files_truncated, patch, truncated, bytes}`.
  `from`/`to` are validated commit-ish revisions (commit, branch or tag); the file list is
  `--name-status` capped at 1,000 rows, and `patch` is the combined unified diff capped at 512 KiB
  with an explicit `truncated` flag. An unknown revision is `invalid_revision`, never an empty diff.
  New types: `GitCommitCompareQuery`, `GitCommitCompareFileView`, `GitCommitCompareResponse`.
- **`GET /v1/git/history`** gains optional `since` and `until` date expressions; git applies them, so
  the page and its graph are the same commits. An empty, over-80-character or control-character
  expression is a typed invalid-request refusal.
- Routes are 320 (was 319).
- 733 golden cases (was 730): the three new types; `GitHistoryQuery` changed.

## schema_revision 47

Editable, approve-to-run plan artifacts for one agent session.

- **`GET /v1/agents/sessions/{id}/plan`** answers `AgentPlanResponse {plan?}`. The plan is
  session-scoped and durable under the engine data directory; it is absent until created.
- **`PUT /v1/agents/sessions/{id}/plan`** takes
  `AgentPlanWriteRequest {expected_revision?, title, steps:[{id?, text}]}`. Edits increment a
  monotonic revision, reset approval to `draft`, and a stale/missing `expected_revision` is
  `agent_plan_revision_stale`. Titles are 1–200 characters; plans have 1–30 steps of at most 1,000
  characters each.
- **`POST …/plan/approve`** takes `{revision}` and moves a `draft` plan to `approved`; only the
  matching revision is accepted.
- **`POST …/plan/start`** takes `{revision, queue}`. Only an `approved` matching revision can start;
  it sends the plan’s numbered steps as one ordinary prompt and returns
  `AgentPlanStartResponse {plan, prompt}`. A `started` plan cannot be edited or approved again.
- New types: `AgentPlanStepView`, `AgentPlanStateView`, `AgentPlanView`, `AgentPlanResponse`,
  `AgentPlanStepInput`, `AgentPlanWriteRequest`, `AgentPlanApproveRequest`, `AgentPlanStartRequest`,
  `AgentPlanStartResponse`.
- `AgentTurnEvidenceView` gains optional `plan` (`AgentTurnPlanView {revision, title, steps,
  approved_at}`) when the evidenced turn was started from an approved plan.
- New error codes: `agent_plan_invalid` (400), `agent_plan_revision_stale` (409),
  `agent_plan_not_draft` (409).
- Routes are 324 (was 320).
- 743 golden cases (was 733): ten new types; `AgentTurnEvidenceView`, `ErrorCodeVocabulary` and
  `Routes` changed.

## schema_revision 48

Per-session model and reasoning-effort selection, driven by the harness registry.

- `AgentHarnessView` gains optional `models`, `default_model`, `reasoning_efforts` and
  `default_reasoning_effort`. They are empty when the adapter exposes no choice. A harness exposes a
  choice only when its `command` contains the `{model}` / `{reasoning_effort}` placeholder.
- `AgentStartRequest` gains optional `model` and `reasoning_effort`. The engine validates the value
  against the harness's declared list and substitutes it into the argv; an unknown value, a missing
  placeholder or a required selection with no default is `agent_invalid_harness_option` (400).
- `AgentSessionView` records the selected `model` and `reasoning_effort`; a restart resolves with
  the same selection.
- No new routes: 324. Golden cases stay 743; `AgentStartRequest`, `AgentSessionView`,
  `AgentHarnessView` and `ErrorCodeVocabulary` changed.

## schema_revision 49

Parallel agent isolation on real git worktrees.

- `AgentStartRequest` gains optional `isolation` (`staged` | `worktree`). Omitted keeps the existing
  `staged` flag's behaviour.
- `AgentSessionView` gains optional `worktree_branch`; `sandbox` says `worktree:<id>` for a worktree
  session.
- A worktree session runs on `codedon/agent/<session>` in `<data>/agent-worktrees/<session>`.
  Applying commits the agent's changes on that branch and merges it into the workspace's current
  branch. The target must be clean; a conflict aborts the merge and returns
  `agent_merge_conflict` (409), leaving the worktree for review. Nothing is silently overwritten.
- `AgentStageResponse.stage` now carries the staged id or the worktree id; the prefix is no longer
  part of the value.
- New type `AgentIsolation`; routes stay 324; golden cases 744 (was 743).

## schema_revision 50

Durable verification objects linked to changes and receipts.

- `POST /v1/verifications` runs explicit argv checks in a trusted workspace and records the
  before/after SHA-256 of every covered path. `GET /v1/verifications` (workspace/receipt filters)
  and `GET /v1/verifications/{id}` read the stored object.
- The verdict is `passed`, `failed`, `unstable` (a covered path moved during the run) or `not_run`
  (no checks). A check is `passed`, `failed`, `timeout` or `not_run`; output is captured, hashed and
  tail-bounded. No shell is used.
- `POST /v1/verifications/{id}/attach` links a verification to an existing receipt. The link is
  outside the receipt's signed bytes; `ReceiptDocumentView.linked_verifications` surfaces it on a
  detail read.
- New types: `VerificationRequest`, `VerificationCheckRequest`, `VerificationView`,
  `VerificationPathView`, `VerificationCheckView`, `VerificationResponse`, `VerificationListQuery`,
  `VerificationListResponse`, `VerificationAttachRequest`; `ReceiptDocumentView` gained
  `linked_verifications`.
- New errors: `verification_invalid` (400), `verification_not_found` (404).
- Routes are 328 (was 324); golden cases 753 (was 744).

## schema_revision 51

Engine-mediated offline mode with an append-only egress ledger.

- `GET /v1/egress` returns the mode, the newest decisions and the coverage limitations;
  `PUT /v1/egress {offline}` toggles it and appends a `mode.set` entry; `GET /v1/egress/ledger`
  pages the retained JSONL ledger.
- In offline mode the engine refuses git fetch/pull/push, adapter installs and network recipe runs
  with `offline_mode` (409) **before** starting them; allowed operations are recorded too.
- The mode persists across restarts (`<data>/egress-mode.json`), and decisions live in
  `<data>/egress-ledger.jsonl`.
- Every status read states the limitation: adapter/CLI child process sockets are not intercepted;
  this mode gates engine-mediated egress only.
- New types: `EgressMode`, `EgressEntryView`, `EgressStatusResponse`, `EgressModeRequest`,
  `EgressLedgerQuery`, `EgressLedgerResponse`; new error `offline_mode` (409).
- Routes are 331 (was 328); golden cases 759 (was 753).
