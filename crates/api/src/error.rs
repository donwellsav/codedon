//! The stable `/v1` error vocabulary and the error envelope.
//!
//! Every failure the API can report has exactly one [`ErrorCode`]. The vocabulary is
//! **closed**: an unknown code is a deserialization error, not an `Other(String)` — a client
//! must never guess what a code it does not know means. Adding a code is an additive contract
//! change (new schema revision, see `docs/scaffold-step2-evidence.md` §"contract version
//! policy"); removing or renaming one is breaking.
//!
//! The envelope is flat and always includes `ok: false`:
//!
//! ```json
//! {
//!   "ok": false,
//!   "code": "workspace_not_found",
//!   "message": "no workspace with id ws-…; it may have been removed",
//!   "details": { "workspace": "ws-…" }
//! }
//! ```
//!
//! `message` is human prose and may change at any time; `code` is the machine contract;
//! `details` is a map of code-specific fields documented next to the code. `ok: true` in an
//! error body is refused on deserialization — an envelope cannot be both.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

/// Every error code the `/v1` contract defines.
///
/// The ordering is the declaration order used by `ErrorCode::all()` (and therefore by the
/// contract golden that makes an addition visible).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    // ── request / transport ────────────────────────────────────────────────────────────────
    /// The request is syntactically valid but semantically wrong (bad id, missing field value).
    InvalidRequest,
    /// The request body is not valid JSON for the declared content type.
    InvalidJson,
    /// A query parameter is malformed (bad enum value, out-of-range number).
    InvalidQuery,
    /// The addressed resource does not exist.
    NotFound,
    /// The route exists but not for this HTTP method.
    MethodNotAllowed,
    /// The request body exceeds the route's documented cap.
    PayloadTooLarge,
    /// The body's content type is not accepted by the route.
    UnsupportedMediaType,
    /// The engine token is missing or wrong (the token is held by the Tauri shell only).
    Unauthorized,
    /// A state-changing request came from a disallowed `Origin` (loopback CSRF guard).
    ForbiddenOrigin,
    /// The client's contract version is not the engine's; the client must be updated.
    ContractMismatch,
    /// The engine is starting, stopping or degraded; retry after the health endpoint is ready.
    EngineNotReady,
    /// A required local service (database, watcher, terminal daemon) is unavailable.
    Unavailable,
    /// An unexpected engine-side failure. `message` is safe to show; details are for logs.
    Internal,

    // ── paths ─────────────────────────────────────────────────────────────────────────────
    /// The path is not a valid path in any dialect (empty, NUL, reserved name, bad URI, …).
    InvalidPath,
    /// An absolute path is required but the value is relative.
    PathNotAbsolute,
    /// A workspace-relative path is required but the value is absolute.
    PathNotRelative,
    /// The path resolves outside the workspace root.
    PathEscapesRoot,
    /// The path is (or resolves through) a symlink that a mutation may not follow.
    SymlinkRefused,

    // ── workspaces ────────────────────────────────────────────────────────────────────────
    /// No workspace with that id is registered.
    WorkspaceNotFound,
    /// The folder is already registered as a workspace (return the existing registration).
    WorkspaceExists,
    /// The per-user workspace registration cap has been reached.
    WorkspaceLimit,
    /// The folder does not exist on this machine.
    WorkspacePathMissing,
    /// The path exists but is not a directory.
    WorkspacePathNotDirectory,
    /// The folder is codedon's own state/source tree, which may never be a workspace.
    WorkspacePathForbidden,
    /// The workspace has not been trusted, so writes and jobs are refused.
    WorkspaceNotTrusted,

    // ── files ─────────────────────────────────────────────────────────────────────────────
    /// No directory entry at that workspace-relative path.
    FileNotFound,
    /// A create/rename target already exists.
    FileExists,
    /// The file changed since the client's `base_digest`; re-read and retry.
    FileConflict,
    /// A file was expected but the path is a directory.
    FileIsDirectory,
    /// A directory was expected but the path is a file.
    FileNotDirectory,
    /// A non-recursive delete was asked for a directory that still has entries (schema revision 16).
    FileNotEmpty,
    /// The file exceeds the route's size cap.
    FileTooLarge,
    /// The file is binary and the text route refuses it (use the download route).
    FileBinary,
    /// The file looks like a credential store (private key, `.env`, …) and is refused.
    FileSecretRefused,
    /// The file's encoding is not supported by the text route.
    FileEncodingUnsupported,
    /// The file's text cannot be represented in its own encoding; converting to UTF-8 is the fix
    /// (added in schema revision 4: `encoding_rs` replaces unmappable characters, so the save is
    /// refused instead).
    FileEncodingUnmappable,
    /// The edit produced invalid UTF-16 (a lone surrogate, a split pair) and was refused at the
    /// offending offset (added in schema revision 4).
    InvalidUtf16,
    /// The file is above the document tier's hard cap. Refused **before** any write, never
    /// truncated (added in schema revision 4).
    FileTierExceeded,

    // ── events ────────────────────────────────────────────────────────────────────────────
    /// The replay cursor (`Last-Event-ID` / `after`) is malformed.
    EventCursorInvalid,
    /// The event ring no longer holds the requested range; the client must resynchronize.
    EventsGap,
    /// A requested event type is not in the contract's closed event vocabulary.
    EventTypeUnknown,

    // ── index (schema revision 5, scaffold step 8) ────────────────────────────────────────
    /// The workspace index has not finished its first build; retry after `index.progress`.
    IndexNotReady,
    /// A configured index cap cut the build (reported, never silent).
    IndexLimit,
    /// A search query was rejected before it reached SQLite (empty, too long, bad mode).
    SearchQueryInvalid,

    // ── lsp (schema revision 5) ───────────────────────────────────────────────────────────
    /// No running server (and no detected server) for the requested id/language.
    LspServerNotFound,
    /// A language server failed (spawn, protocol, crash).
    LspServerFailed,
    /// A request exceeded its deadline; the engine sent `$/cancelRequest`.
    LspTimeout,
    /// The request was cancelled (the caller dropped it).
    LspCancelled,
    /// The server does not advertise the capability the request needs.
    LspCapabilityMissing,
    /// A file changed between edit preview and apply; nothing was written.
    LspEditStale,
    /// An edit target was refused (outside root / VCS / secret).
    LspEditTargetRefused,
    /// The edit plan is unknown, expired or already applied.
    LspEditPlanExpired,
    /// A mutating language-server command was requested without the explicit confirmation token.
    LspConfirmationRequired,

    // ── agents (schema revision 6, scaffold step 10) ─────────────────────────────────────
    /// No agent session with that id (or it was forgotten after close).
    AgentSessionNotFound,
    /// The per-workspace session cap is reached (4 by default).
    AgentSessionLimit,
    /// The session already holds its slot and refuses this operation (e.g. resume a live one).
    AgentSessionActive,
    /// The session is closed; its slot is released and it accepts nothing.
    AgentSessionClosed,
    /// A turn is active and the operation refuses to interrupt it.
    AgentTurnActive,
    /// The prompt queue's unsent cap (50) is reached.
    AgentQueueFull,
    /// No such queue item.
    AgentQueueItemNotFound,
    /// The queue item is being delivered and cannot change.
    AgentQueueItemInFlight,
    /// The queue item was already delivered (it is history).
    AgentQueueItemSent,
    /// The reorder ids are not exactly the queued set.
    AgentInvalidReorder,
    /// The retry backoff has not elapsed (`retry_after_ms` is in `details`).
    AgentRetryBackoff,
    /// The prompt is empty or otherwise invalid.
    AgentInvalidPrompt,
    /// The prompt is longer than its route allows (32 000 queued / 100 000 direct).
    AgentPromptTooLong,
    /// Neither `load` nor `resume` is available; `details.modes` names the replay fallback.
    AgentLoadUnsupported,
    /// The adapter answered a protocol version other than ACP v1; the process was torn down.
    AgentProtocolMismatch,
    /// The adapter could not create or resume a session.
    AgentSessionFailed,
    /// The harness is not in the registry.
    AgentUnknownAdapter,
    /// A model/reasoning selection is not declared or has no command placeholder.
    AgentInvalidHarnessOption,
    /// The adapter is already installed and probed.
    AgentAdapterReady,
    /// npm is needed to install the adapter but is not on PATH.
    AgentNpmMissing,
    /// The adapter's npm install failed (exit code and stderr tail are in `details`).
    AgentInstallFailed,
    /// The staged copy could not be created, applied or discarded.
    AgentStageFailed,
    /// A git-worktree merge conflicts with the target or the target is dirty.
    AgentMergeConflict,
    /// The session policy or the workspace trust refuses the operation.
    AgentPolicyDenied,
    /// A plan title/steps body is invalid or the stored plan cannot be read.
    AgentPlanInvalid,
    /// The caller's expected plan revision is stale.
    AgentPlanRevisionStale,
    /// The plan is not in the state the operation requires.
    AgentPlanNotDraft,

    // ── receipts (schema revision 6) ─────────────────────────────────────────────────────
    /// No receipt with that id.
    ReceiptNotFound,
    /// The receipt document is malformed for the operation.
    ReceiptMalformed,
    /// The stored verdict does not match the re-derived one (the receipt was tampered with).
    ReceiptVerdictMismatch,
    /// Signing was requested but no usable minisign key is configured.
    ReceiptUnsigned,

    // ── receipts (schema revision 9, phase B2) ───────────────────────────────────────────
    /// The receipt is sealed; collect/attach would rewrite a sealed record (409).
    ReceiptSealed,
    /// An evidence id appears twice (422).
    ReceiptEvidenceDuplicate,
    /// A collected check could not be represented (500).
    ReceiptCollectFailed,
    /// A collected check exceeded its timeout (504).
    ReceiptCollectTimeout,
    /// The workspace artefact no longer matches the receipt (409).
    ReceiptArtifactDrifted,
    /// The stored document's schema is unknown to this build (422).
    ReceiptSchemaUnsupported,
    /// The signature does not verify (422).
    ReceiptSignatureInvalid,
    /// The signing key is valid but not trusted here (403).
    ReceiptSignatureUntrusted,
    /// The signing key is unavailable in the key store (503).
    ReceiptKeyUnavailable,
    /// The signing key is locked (409).
    ReceiptKeyLocked,
    /// The workspace is not a git work tree, git is absent, or the notes ref is unusable (503).
    ReceiptNotesUnavailable,
    /// Another writer moved the notes ref; fetch + merge + retry (409).
    ReceiptNotesConflict,
    /// The commit a receipt would be attached to does not exist (404).
    ReceiptCommitNotFound,
    /// The receipt document exceeds the 8 MiB store cap (413).
    ReceiptTooLarge,
    /// The workspace subject has more files than the manifest cap (413).
    ReceiptSubjectTooLarge,
    /// A re-check could not read the workspace/commit/signature (503).
    ReceiptRecheckUnavailable,

    // ── mcp (schema revision 6) ──────────────────────────────────────────────────────────
    /// The MCP server binary could not be spawned or did not answer.
    McpUnavailable,

    // ── library (schema revision 8, phase B1) ─────────────────────────────────────────────
    /// No library root is configured; the Library activity shows the pick-a-folder empty state.
    LibraryNotConfigured,
    /// The catalog/manifest version or identity is not one this build knows.
    LibraryUnsupported,
    /// A required library data file is missing or unreadable.
    LibraryUnreadable,
    /// The library tree changed under the loaded model; both digests are in `details`.
    LibraryDrifted,
    /// No scrap has that id.
    UnknownScrap,
    /// A scrap id is not shape-valid (the old engine's `^[a-z0-9][a-z0-9._-]{0,79}$`).
    InvalidScrapId,
    /// The requested payload file looks like a credential store and is refused.
    SecretFile,
    /// The requested payload file is binary (the text route refuses it).
    BinaryFile,
    /// An evidence batch asked for more ids than the cap.
    TooManyIds,
    /// The recorded licence does not permit copying (NOASSERTION is refused with its note).
    LicenceNotPermitted,
    /// A copy/licence-bundle target is outside the registered workspace.
    TargetOutsideWorkspace,
    /// A deferred library tool/route is not built into this build; `details.phase` names the owner.
    LibraryToolNotInBuild,
    /// A verification run is already in progress for this catalog digest.
    VerifyInProgress,
    /// The PDF renderer is not compiled into this build; HTML and Markdown are still served.
    ReportPdfUnavailable,
    /// A verification request is malformed (bad path/check/timeout).
    VerificationInvalid,
    /// No verification with that id.
    VerificationNotFound,
    /// Offline mode refused a network operation.
    OfflineMode,

    // ── phase B3 (schema revision 10): jobs, checks, workflows, stages ──────────────────────
    /// No job with that id.
    JobNotFound,
    /// The job has settled (or already requested cancellation).
    JobNotCancellable,
    /// Retry is refused for this job (settled phase or native work).
    JobNotRetryable,
    /// Retry is refused because the stored argv was redacted.
    JobArgvRedacted,
    /// The concurrency cap refused the job.
    JobLimit,
    /// No check with that id.
    CheckNotFound,
    /// The root has no Cargo project (B3 checks are Cargo-only).
    CheckNotCargo,
    /// The check kind is not check/test/clippy.
    CheckInvalidKind,
    /// The check concurrency cap refused the run.
    CheckLimit,
    /// No workflow definition with that id.
    WorkflowNotFound,
    /// The definition failed validation; `details.errors` carries every stable code.
    WorkflowInvalid,
    /// No workflow run with that id.
    WorkflowRunNotFound,
    /// No gate with that id in this run.
    WorkflowGateNotFound,
    /// The gate was already decided (or expired).
    WorkflowGateDecided,
    /// The gate was denied; the run failed with the recorded note.
    WorkflowGateDenied,
    /// The gate's TTL elapsed; the run failed.
    WorkflowGateExpired,
    /// Resume would replay a side effect; `details.unsafe_steps` names each one.
    WorkflowResumeUnsafe,
    /// The definition has a pre-run `confirm` that was not supplied.
    WorkflowConfirmRequired,
    /// The active-run cap refused the run.
    WorkflowLimit,
    /// No stage with that id.
    StageNotFound,
    /// The staged tree exceeds 200 MiB or 50,000 files.
    StageTooLarge,
    /// The stage could not be created (git/copy failed); nothing was left behind.
    StageCreateFailed,
    /// A stage path is not root-relative/safe (absolute, `..`, VCS or `.codedon`).
    StageInvalidPath,
    /// A selected file looks like a credential store; `details.rule` names the classifier rule.
    StageSensitiveFile,
    /// A selected file is binary/non-UTF-8.
    StageBinaryFile,
    /// A selected file exceeds the 8 MiB apply cap.
    StageFileTooLarge,
    /// The root changed since staging; `details.stale` carries both hashes. Nothing was written.
    StageStaleRoot,
    /// Another apply is in progress for this stage.
    StageApplying,
    /// The apply was refused before any write (dirty root, `turn_active`, bad decision).
    StageApplyRefused,
    /// A write failed mid-apply; the settled paths were restored from their pre-images (or the
    /// failures were reported).
    StageApplyRollback,
    /// The apply's backup set exceeds 512 MiB.
    StageApplyTooLarge,
    /// Refresh is not supported for a git-worktree stage (it is pinned to HEAD).
    StageRefreshUnsupported,

    // ── phase B4 (schema revision 11): the debugger (DAP) ────────────────────────────────────
    /// No installed debug adapter matches the requested adapter id.
    DapAdapterNotFound,
    /// The adapter could not be started, crashed, or violated the protocol.
    DapAdapterFailed,
    /// The adapter did not become ready (a TCP adapter that never announced its listener).
    DapAdapterNotReady,
    /// No debug session with that id (or it was closed).
    DapSessionNotFound,
    /// The per-workspace/engine session cap refused the session.
    DapSessionLimit,
    /// The adapter refused a request (`success:false`); `details.reason` names it.
    DapRequestFailed,
    /// A DAP request exceeded its 5 s (interactive) or 30 s (lifecycle) deadline.
    DapTimeout,
    /// The workspace is not trusted, so a debug session may not run project code.
    DapLaunchRefused,
    /// The platform denied the attach (Windows `SeDebugPrivilege`, macOS task port).
    DapAttachDenied,
    /// The adapter asked for a reverse request this build refuses (`startDebugging`).
    DapReverseRequestUnsupported,
    /// The adapter's reverse request could not be fulfilled (terminal unavailable, argv refused).
    DapReverseRequestFailed,
    /// The launch/attach configuration is invalid (outside cwd, unsupported variable, …).
    DapConfigInvalid,

    // ── phase B5 (schema revision 12) ───────────────────────────────────────────────────
    /// No task with that id was detected in the root.
    TaskNotFound,
    /// The task request is invalid (an argument is not passable, a cwd escapes, …).
    TaskInvalid,
    /// A scrapbook is not a task root (it is data, not a project).
    TaskRootKind,
    /// The detected tool is absent (`status: missing`).
    ToolMissing,
    /// The tool exists but is not ready for that action (`needs_build`/`needs_install`).
    ToolNotReady,
    /// A tool action failed (the job's own failure is in `job`).
    ToolFailed,
    /// A tool result exceeded a cap.
    ToolOutputTooLarge,
    /// The mutating/network tier has not been consented to for this tool.
    ToolConsentRequired,
    /// The tool's protocol is not one this build speaks.
    ToolProtocolMismatch,
    /// REA is not installed (the pin is recorded; the package is not a bundle).
    ReaNotInstalled,
    /// The REA endpoint is not listening or refused the connection.
    ReaUnreachable,
    /// A REA call timed out.
    ReaTimeout,
    /// The REA endpoint rejected the token.
    ReaUnauthorized,
    /// The REA server returned a JSON-RPC error.
    ReaMcpError,
    /// A REA write tool was refused by the read-only policy.
    ReaToolDenied,
    /// A mutating action needs an explicit `confirm: "call"`.
    ConfirmationRequired,
    /// A conversion request is invalid (filename, target, base64, size).
    ConvertInvalidInput,
    /// The conversion pair is not supported by the sidecar.
    ConvertUnsupportedPair,
    /// A conversion input exceeded the 5 MiB cap.
    ConversionTooLarge,
    /// No recipe with that id exists under the library root.
    RecipeNotFound,
    /// A recipe run failed (the job carries the exit code and log).
    RecipeFailed,
    /// A recipe run requested no network but the build needed it.
    RecipeNetworkDenied,
    /// The content scan failed to walk the root.
    SecurityScanFailed,
    /// A scaffold/vend could not be assembled (the stage was discarded).
    LibraryScaffoldFailed,
    /// A vendored manifest could not be rewritten.
    LibraryManifestInvalid,

    // ── phase B8.1 (schema revision 15): the git/SCM surface ───────────────────────────────
    /// git is not installed or not on `PATH`.
    GitUnavailable,
    /// The workspace root is not a git work tree.
    GitNotRepository,
    /// The path is VCS metadata or `.codedon` state and may not be a git panel target.
    GitProtectedPath,
    /// A branch name is not valid (character set, length or `..`).
    GitInvalidBranch,
    /// The commit message is empty.
    GitEmptyMessage,
    /// The commit message exceeds the 20,000-character cap.
    GitInvalidMessage,
    /// Nothing is staged, so there is no commit to make.
    GitNothingToCommit,
    /// A hunk id is stale or was never listed (refresh and decide again).
    GitHunkConflict,
    /// The hunk decision word is not `stage`, `unstage` or `discard`.
    GitInvalidDecision,
    /// The hunk decision names a side that cannot take that decision (or a stale hunk id shape).
    GitInvalidHunk,
    /// One file's unified patch was cut at the 512 KiB cap, so its hunks cannot be applied.
    GitPatchTooLarge,
    /// A listing's `base_sha256` no longer matches the current patch; nothing was written.
    GitStale,
    /// A git invocation exceeded its 30 s wall clock.
    GitTimeout,
    /// A git invocation failed (its own stderr is in `details.stderr`).
    GitError,
    /// git refused a checkout (dirty tree, missing branch, existing name).
    GitCheckoutFailed,
    /// Captured git output exceeded the 8 MiB cap.
    GitOutputLimit,
    /// The repository has no configured remote.
    GitNoRemote,
    /// The checked-out branch has no upstream (or the named remote branch is absent).
    GitNoUpstream,
    /// The operation needs a branch but HEAD is detached.
    GitDetachedHead,
    /// The remote refused authentication (and this engine never prompts for a credential).
    GitAuthFailed,
    /// The local and remote histories diverged; nothing was merged or pushed.
    GitDiverged,
    /// A push would not be a fast-forward; this engine never force-pushes.
    GitNonFastForward,
    /// The remote rejected the operation (protected branch, hook, stale ref).
    GitRemoteRejected,
    /// A revision selector is not a valid, bounded revision string.
    GitInvalidRevision,
    /// A remote name is not a configured remote.
    GitInvalidRemote,
    /// The named local branch (or remote-tracking branch) does not exist.
    GitBranchNotFound,
    /// The branch name is already taken by another branch.
    GitBranchExists,
    /// The branch is checked out; the current branch is protected from deletion.
    GitBranchCheckedOut,
    /// The branch has unmerged commits; deletion is never forced.
    GitBranchNotMerged,
    /// A tag name is not valid (character set, length, `..` or a reserved ref form).
    GitInvalidTag,
    /// A local tag with that name already exists.
    GitTagExists,
    /// No local tag with that name exists.
    GitTagNotFound,
    /// A worktree path is not an absolute, confined path the engine may use.
    GitWorktreeInvalidPath,
    /// The worktree path already exists or is already registered.
    GitWorktreeExists,
    /// No registered worktree has that path.
    GitWorktreeNotFound,
    /// The worktree is locked; the engine never removes it behind the lock's back.
    GitWorktreeLocked,
    /// The worktree has uncommitted changes; removal is never forced.
    GitWorktreeDirty,
    /// The worktree is the current (or main) one; it cannot be removed.
    GitWorktreeCurrent,
    /// The repository has no `.gitmodules`, so it has no submodules to manage.
    GitSubmoduleUnavailable,
    /// The named submodule is not declared in `.gitmodules`.
    GitSubmoduleNotFound,
    /// No merge, rebase or cherry-pick is in progress, so there is nothing to abort or continue.
    GitNoOperation,
    /// A different operation is in progress than the one the request names.
    GitOperationMismatch,
    /// The path has no unmerged (conflicted) index entries.
    GitNotConflicted,
    /// The work-tree copy's conflict markers are malformed or nested; nothing is guessed.
    GitConflictMarkers,
    /// Conflicted files remain unmerged, so the operation cannot be continued.
    GitConflictUnresolved,
    /// The conflict is a kind the merge editor does not edit (symlink, submodule, missing copy).
    GitConflictUnsupported,
    /// A stage blob, work-tree copy or resolution exceeds the merge editor's byte caps.
    GitConflictTooLarge,

    // ── phase B8.7 (schema revision 17): projects, clones and scrapbooks ────────────────────
    /// No project has that id.
    ProjectNotFound,
    /// The project already has a build job running; one build per project.
    ProjectBuilding,
    /// The project has no artifact to download/bundle yet.
    ProjectArtifactMissing,
    /// No clone has that name.
    CloneNotFound,
    /// No scrapbook has that id.
    ScrapbookNotFound,
    /// No repository index has that id (schema revision 20).
    RepoIndexNotFound,
    // ── gap phase reposcrap (schema revision 28): the native add/scan/extract/refresh pipeline ──
    /// No scrapbook with that name (the old `reposcrap` worker's namespace is `<data>/reposcrap`).
    ReposcrapNotFound,
    /// The scrapbook/clone directory already exists; `force` replaces it.
    ReposcrapExists,
    /// The clone HEAD is not an ancestor of the tracked upstream: the refresh is a fast-forward,
    /// never a rebase or a reset.
    ReposcrapDiverged,
    /// No candidate with that id in the scrapbook's scan/catalogue (the context route's target).
    ReposcrapCandidateNotFound,
    // ── computer use (schema revision 22) ────────────────────────────────────────────────
    /// This build/platform has no computer-use driver (Linux and other platforms return this);
    /// `details.platform` and the message carry the honest reason. A macOS driver is shipped, so
    /// macOS refuses with [`Self::ComputerRefused`] and a TCC hint instead of this code.
    ComputerUnavailable,
    /// No top-level window with that id.
    ComputerWindowNotFound,
    /// The element id is not in the named snapshot.
    ComputerElementNotFound,
    /// The snapshot expired or belongs to another window; take a fresh tree snapshot.
    ComputerSnapshotStale,
    /// Tier T2 raw input was requested without explicit per-call consent.
    ComputerConsentRequired,
    /// The target, shortcut or action is refused by safety policy; `details.refusal` says which.
    ComputerRefused,
    /// Raw input was requested for a window that is not the foreground window (focus is never
    /// stolen).
    ComputerFocusRequired,
    /// The element does not support the requested UI Automation pattern.
    ComputerActionUnsupported,
    /// The action body is semantically wrong (set_value without a value, scroll without an amount,
    /// an empty key list).
    ComputerInvalidAction,
    /// The driver call failed at the platform layer.
    ComputerDriverError,
    /// The wait or driver call exceeded its bounded deadline.
    ComputerTimeout,
    // ── engine observability (schema revision 25) ───────────────────────────────────────────
    /// No help topic with that id; `details.topics` lists the stable ids.
    HelpTopicNotFound,
}
/// Why a string is not a known error code.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown /v1 error code {value:?}")]
pub struct UnknownErrorCode {
    /// The unknown code as received.
    pub value: String,
}

impl ErrorCode {
    /// The wire string for this code.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidRequest => "invalid_request",
            Self::InvalidJson => "invalid_json",
            Self::InvalidQuery => "invalid_query",
            Self::NotFound => "not_found",
            Self::MethodNotAllowed => "method_not_allowed",
            Self::PayloadTooLarge => "payload_too_large",
            Self::UnsupportedMediaType => "unsupported_media_type",
            Self::Unauthorized => "unauthorized",
            Self::ForbiddenOrigin => "forbidden_origin",
            Self::ContractMismatch => "contract_mismatch",
            Self::EngineNotReady => "engine_not_ready",
            Self::Unavailable => "unavailable",
            Self::Internal => "internal",
            Self::InvalidPath => "invalid_path",
            Self::PathNotAbsolute => "path_not_absolute",
            Self::PathNotRelative => "path_not_relative",
            Self::PathEscapesRoot => "path_escapes_root",
            Self::SymlinkRefused => "symlink_refused",
            Self::WorkspaceNotFound => "workspace_not_found",
            Self::WorkspaceExists => "workspace_exists",
            Self::WorkspaceLimit => "workspace_limit",
            Self::WorkspacePathMissing => "workspace_path_missing",
            Self::WorkspacePathNotDirectory => "workspace_path_not_directory",
            Self::WorkspacePathForbidden => "workspace_path_forbidden",
            Self::WorkspaceNotTrusted => "workspace_not_trusted",
            Self::FileNotFound => "file_not_found",
            Self::FileExists => "file_exists",
            Self::FileConflict => "file_conflict",
            Self::FileIsDirectory => "file_is_directory",
            Self::FileNotDirectory => "file_not_directory",
            Self::FileNotEmpty => "file_not_empty",
            Self::FileTooLarge => "file_too_large",
            Self::FileBinary => "file_binary",
            Self::FileSecretRefused => "file_secret_refused",
            Self::FileEncodingUnsupported => "file_encoding_unsupported",
            Self::FileEncodingUnmappable => "file_encoding_unmappable",
            Self::InvalidUtf16 => "invalid_utf16",
            Self::FileTierExceeded => "file_tier_exceeded",
            Self::EventCursorInvalid => "event_cursor_invalid",
            Self::EventsGap => "events_gap",
            Self::EventTypeUnknown => "event_type_unknown",
            Self::IndexNotReady => "index_not_ready",
            Self::IndexLimit => "index_limit",
            Self::SearchQueryInvalid => "search_query_invalid",
            Self::LspServerNotFound => "lsp_server_not_found",
            Self::LspServerFailed => "lsp_server_failed",
            Self::LspTimeout => "lsp_timeout",
            Self::LspCancelled => "lsp_cancelled",
            Self::LspCapabilityMissing => "lsp_capability_missing",
            Self::LspEditStale => "lsp_edit_stale",
            Self::LspEditTargetRefused => "lsp_edit_target_refused",
            Self::LspEditPlanExpired => "lsp_edit_plan_expired",
            Self::LspConfirmationRequired => "lsp_confirmation_required",
            Self::AgentSessionNotFound => "agent_session_not_found",
            Self::AgentSessionLimit => "agent_session_limit",
            Self::AgentSessionActive => "agent_session_active",
            Self::AgentSessionClosed => "agent_session_closed",
            Self::AgentTurnActive => "agent_turn_active",
            Self::AgentQueueFull => "agent_queue_full",
            Self::AgentQueueItemNotFound => "agent_queue_item_not_found",
            Self::AgentQueueItemInFlight => "agent_queue_item_in_flight",
            Self::AgentQueueItemSent => "agent_queue_item_sent",
            Self::AgentInvalidReorder => "agent_invalid_reorder",
            Self::AgentRetryBackoff => "agent_retry_backoff",
            Self::AgentInvalidPrompt => "agent_invalid_prompt",
            Self::AgentPromptTooLong => "agent_prompt_too_long",
            Self::AgentLoadUnsupported => "agent_load_unsupported",
            Self::AgentProtocolMismatch => "agent_protocol_mismatch",
            Self::AgentSessionFailed => "agent_session_failed",
            Self::AgentUnknownAdapter => "agent_unknown_adapter",
            Self::AgentInvalidHarnessOption => "agent_invalid_harness_option",
            Self::AgentAdapterReady => "agent_adapter_ready",
            Self::AgentNpmMissing => "agent_npm_missing",
            Self::AgentInstallFailed => "agent_install_failed",
            Self::AgentStageFailed => "agent_stage_failed",
            Self::AgentMergeConflict => "agent_merge_conflict",
            Self::AgentPolicyDenied => "agent_policy_denied",
            Self::AgentPlanInvalid => "agent_plan_invalid",
            Self::AgentPlanRevisionStale => "agent_plan_revision_stale",
            Self::AgentPlanNotDraft => "agent_plan_not_draft",
            Self::ReceiptNotFound => "receipt_not_found",
            Self::ReceiptMalformed => "receipt_malformed",
            Self::ReceiptVerdictMismatch => "receipt_verdict_mismatch",
            Self::ReceiptUnsigned => "receipt_unsigned",
            Self::ReceiptSealed => "receipt_sealed",
            Self::ReceiptEvidenceDuplicate => "receipt_evidence_duplicate",
            Self::ReceiptCollectFailed => "receipt_collect_failed",
            Self::ReceiptCollectTimeout => "receipt_collect_timeout",
            Self::ReceiptArtifactDrifted => "receipt_artifact_drifted",
            Self::ReceiptSchemaUnsupported => "receipt_schema_unsupported",
            Self::ReceiptSignatureInvalid => "receipt_signature_invalid",
            Self::ReceiptSignatureUntrusted => "receipt_signature_untrusted",
            Self::ReceiptKeyUnavailable => "receipt_key_unavailable",
            Self::ReceiptKeyLocked => "receipt_key_locked",
            Self::ReceiptNotesUnavailable => "receipt_notes_unavailable",
            Self::ReceiptNotesConflict => "receipt_notes_conflict",
            Self::ReceiptCommitNotFound => "receipt_commit_not_found",
            Self::ReceiptTooLarge => "receipt_too_large",
            Self::ReceiptSubjectTooLarge => "receipt_subject_too_large",
            Self::ReceiptRecheckUnavailable => "receipt_recheck_unavailable",
            Self::McpUnavailable => "mcp_unavailable",
            Self::LibraryNotConfigured => "library_not_configured",
            Self::LibraryUnsupported => "library_unsupported",
            Self::LibraryUnreadable => "library_unreadable",
            Self::LibraryDrifted => "library_drifted",
            Self::UnknownScrap => "unknown_scrap",
            Self::InvalidScrapId => "invalid_scrap_id",
            Self::SecretFile => "secret_file",
            Self::BinaryFile => "binary_file",
            Self::TooManyIds => "too_many_ids",
            Self::LicenceNotPermitted => "licence_not_permitted",
            Self::TargetOutsideWorkspace => "target_outside_workspace",
            Self::LibraryToolNotInBuild => "library_tool_not_in_build",
            Self::VerifyInProgress => "verify_in_progress",
            Self::ReportPdfUnavailable => "report_pdf_unavailable",
            Self::VerificationInvalid => "verification_invalid",
            Self::VerificationNotFound => "verification_not_found",
            Self::OfflineMode => "offline_mode",
            Self::JobNotFound => "job_not_found",
            Self::JobNotCancellable => "job_not_cancellable",
            Self::JobNotRetryable => "job_not_retryable",
            Self::JobArgvRedacted => "job_argv_redacted",
            Self::JobLimit => "job_limit",
            Self::CheckNotFound => "check_not_found",
            Self::CheckNotCargo => "check_not_cargo",
            Self::CheckInvalidKind => "check_invalid_kind",
            Self::CheckLimit => "check_limit",
            Self::WorkflowNotFound => "workflow_not_found",
            Self::WorkflowInvalid => "workflow_invalid",
            Self::WorkflowRunNotFound => "workflow_run_not_found",
            Self::WorkflowGateNotFound => "workflow_gate_not_found",
            Self::WorkflowGateDecided => "workflow_gate_decided",
            Self::WorkflowGateDenied => "workflow_gate_denied",
            Self::WorkflowGateExpired => "workflow_gate_expired",
            Self::WorkflowResumeUnsafe => "workflow_resume_unsafe",
            Self::WorkflowConfirmRequired => "workflow_confirm_required",
            Self::WorkflowLimit => "workflow_limit",
            Self::StageNotFound => "stage_not_found",
            Self::StageTooLarge => "stage_too_large",
            Self::StageCreateFailed => "stage_create_failed",
            Self::StageInvalidPath => "stage_invalid_path",
            Self::StageSensitiveFile => "stage_sensitive_file",
            Self::StageBinaryFile => "stage_binary_file",
            Self::StageFileTooLarge => "stage_file_too_large",
            Self::StageStaleRoot => "stage_stale_root",
            Self::StageApplying => "stage_applying",
            Self::StageApplyRefused => "stage_apply_refused",
            Self::StageApplyRollback => "stage_apply_rollback",
            Self::StageApplyTooLarge => "stage_apply_too_large",
            Self::StageRefreshUnsupported => "stage_refresh_unsupported",
            Self::DapAdapterNotFound => "dap_adapter_not_found",
            Self::DapAdapterFailed => "dap_adapter_failed",
            Self::DapAdapterNotReady => "dap_adapter_not_ready",
            Self::DapSessionNotFound => "dap_session_not_found",
            Self::DapSessionLimit => "dap_session_limit",
            Self::DapRequestFailed => "dap_request_failed",
            Self::DapTimeout => "dap_timeout",
            Self::DapLaunchRefused => "dap_launch_refused",
            Self::DapAttachDenied => "dap_attach_denied",
            Self::DapReverseRequestUnsupported => "dap_reverse_request_unsupported",
            Self::DapReverseRequestFailed => "dap_reverse_request_failed",
            Self::DapConfigInvalid => "dap_config_invalid",
            Self::TaskNotFound => "task_not_found",
            Self::TaskInvalid => "task_invalid",
            Self::TaskRootKind => "task_root_kind",
            Self::ToolMissing => "tool_missing",
            Self::ToolNotReady => "tool_not_ready",
            Self::ToolFailed => "tool_failed",
            Self::ToolOutputTooLarge => "tool_output_too_large",
            Self::ToolConsentRequired => "tool_consent_required",
            Self::ToolProtocolMismatch => "tool_protocol_mismatch",
            Self::ReaNotInstalled => "rea_not_installed",
            Self::ReaUnreachable => "rea_unreachable",
            Self::ReaTimeout => "rea_timeout",
            Self::ReaUnauthorized => "rea_unauthorized",
            Self::ReaMcpError => "rea_mcp_error",
            Self::ReaToolDenied => "rea_tool_denied",
            Self::ConfirmationRequired => "confirmation_required",
            Self::ConvertInvalidInput => "convert_invalid_input",
            Self::ConvertUnsupportedPair => "convert_unsupported_pair",
            Self::ConversionTooLarge => "conversion_too_large",
            Self::RecipeNotFound => "recipe_not_found",
            Self::RecipeFailed => "recipe_failed",
            Self::RecipeNetworkDenied => "recipe_network_denied",
            Self::SecurityScanFailed => "security_scan_failed",
            Self::LibraryScaffoldFailed => "library_scaffold_failed",
            Self::LibraryManifestInvalid => "library_manifest_invalid",
            Self::GitUnavailable => "git_unavailable",
            Self::GitNotRepository => "git_not_repository",
            Self::GitProtectedPath => "git_protected_path",
            Self::GitInvalidBranch => "git_invalid_branch",
            Self::GitEmptyMessage => "git_empty_message",
            Self::GitInvalidMessage => "git_invalid_message",
            Self::GitNothingToCommit => "git_nothing_to_commit",
            Self::GitHunkConflict => "git_hunk_conflict",
            Self::GitInvalidDecision => "git_invalid_decision",
            Self::GitInvalidHunk => "git_invalid_hunk",
            Self::GitPatchTooLarge => "git_patch_too_large",
            Self::GitStale => "git_stale",
            Self::GitTimeout => "git_timeout",
            Self::GitError => "git_error",
            Self::GitCheckoutFailed => "git_checkout_failed",
            Self::GitOutputLimit => "git_output_limit",
            Self::GitNoRemote => "git_no_remote",
            Self::GitNoUpstream => "git_no_upstream",
            Self::GitDetachedHead => "git_detached_head",
            Self::GitAuthFailed => "git_auth_failed",
            Self::GitDiverged => "git_diverged",
            Self::GitNonFastForward => "git_non_fast_forward",
            Self::GitRemoteRejected => "git_remote_rejected",
            Self::GitInvalidRevision => "git_invalid_revision",
            Self::GitInvalidRemote => "git_invalid_remote",
            Self::GitBranchNotFound => "git_branch_not_found",
            Self::GitBranchExists => "git_branch_exists",
            Self::GitBranchCheckedOut => "git_branch_checked_out",
            Self::GitBranchNotMerged => "git_branch_not_merged",
            Self::GitInvalidTag => "git_invalid_tag",
            Self::GitTagExists => "git_tag_exists",
            Self::GitTagNotFound => "git_tag_not_found",
            Self::GitWorktreeInvalidPath => "git_worktree_invalid_path",
            Self::GitWorktreeExists => "git_worktree_exists",
            Self::GitWorktreeNotFound => "git_worktree_not_found",
            Self::GitWorktreeLocked => "git_worktree_locked",
            Self::GitWorktreeDirty => "git_worktree_dirty",
            Self::GitWorktreeCurrent => "git_worktree_current",
            Self::GitSubmoduleUnavailable => "git_submodule_unavailable",
            Self::GitSubmoduleNotFound => "git_submodule_not_found",
            Self::GitNoOperation => "git_no_operation",
            Self::GitOperationMismatch => "git_operation_mismatch",
            Self::GitNotConflicted => "git_not_conflicted",
            Self::GitConflictMarkers => "git_conflict_markers",
            Self::GitConflictUnresolved => "git_conflict_unresolved",
            Self::GitConflictUnsupported => "git_conflict_unsupported",
            Self::GitConflictTooLarge => "git_conflict_too_large",
            Self::ProjectNotFound => "project_not_found",
            Self::ProjectBuilding => "project_building",
            Self::ProjectArtifactMissing => "project_artifact_missing",
            Self::CloneNotFound => "clone_not_found",
            Self::ScrapbookNotFound => "scrapbook_not_found",
            Self::RepoIndexNotFound => "repo_index_not_found",
            Self::ReposcrapNotFound => "reposcrap_not_found",
            Self::ReposcrapExists => "reposcrap_exists",
            Self::ReposcrapDiverged => "reposcrap_diverged",
            Self::ReposcrapCandidateNotFound => "reposcrap_candidate_not_found",
            // Schema revision 22: computer use.
            Self::ComputerUnavailable => "computer_unavailable",
            Self::ComputerWindowNotFound => "computer_window_not_found",
            Self::ComputerElementNotFound => "computer_element_not_found",
            Self::ComputerSnapshotStale => "computer_snapshot_stale",
            Self::ComputerConsentRequired => "computer_consent_required",
            Self::ComputerRefused => "computer_refused",
            Self::ComputerFocusRequired => "computer_focus_required",
            Self::ComputerActionUnsupported => "computer_action_unsupported",
            Self::ComputerInvalidAction => "computer_invalid_action",
            Self::ComputerDriverError => "computer_driver_error",
            Self::ComputerTimeout => "computer_timeout",
            Self::HelpTopicNotFound => "help_topic_not_found",
        }
    }

    /// Parse a wire code. Unknown codes fail closed.
    pub fn parse(text: &str) -> Result<Self, UnknownErrorCode> {
        Self::all()
            .iter()
            .copied()
            .find(|code| code.as_str() == text)
            .ok_or_else(|| UnknownErrorCode {
                value: text.to_string(),
            })
    }

    /// Every code, in declaration order.
    #[must_use]
    pub const fn all() -> &'static [ErrorCode] {
        &[
            Self::InvalidRequest,
            Self::InvalidJson,
            Self::InvalidQuery,
            Self::NotFound,
            Self::MethodNotAllowed,
            Self::PayloadTooLarge,
            Self::UnsupportedMediaType,
            Self::Unauthorized,
            Self::ForbiddenOrigin,
            Self::ContractMismatch,
            Self::EngineNotReady,
            Self::Unavailable,
            Self::Internal,
            Self::InvalidPath,
            Self::PathNotAbsolute,
            Self::PathNotRelative,
            Self::PathEscapesRoot,
            Self::SymlinkRefused,
            Self::WorkspaceNotFound,
            Self::WorkspaceExists,
            Self::WorkspaceLimit,
            Self::WorkspacePathMissing,
            Self::WorkspacePathNotDirectory,
            Self::WorkspacePathForbidden,
            Self::WorkspaceNotTrusted,
            Self::FileNotFound,
            Self::FileExists,
            Self::FileConflict,
            Self::FileIsDirectory,
            Self::FileNotDirectory,
            Self::FileNotEmpty,
            Self::FileTooLarge,
            Self::FileBinary,
            Self::FileSecretRefused,
            Self::FileEncodingUnsupported,
            Self::FileEncodingUnmappable,
            Self::InvalidUtf16,
            Self::FileTierExceeded,
            Self::EventCursorInvalid,
            Self::EventsGap,
            Self::EventTypeUnknown,
            Self::IndexNotReady,
            Self::IndexLimit,
            Self::SearchQueryInvalid,
            Self::LspServerNotFound,
            Self::LspServerFailed,
            Self::LspTimeout,
            Self::LspCancelled,
            Self::LspCapabilityMissing,
            Self::LspEditStale,
            Self::LspEditTargetRefused,
            Self::LspEditPlanExpired,
            Self::LspConfirmationRequired,
            Self::AgentSessionNotFound,
            Self::AgentSessionLimit,
            Self::AgentSessionActive,
            Self::AgentSessionClosed,
            Self::AgentTurnActive,
            Self::AgentQueueFull,
            Self::AgentQueueItemNotFound,
            Self::AgentQueueItemInFlight,
            Self::AgentQueueItemSent,
            Self::AgentInvalidReorder,
            Self::AgentRetryBackoff,
            Self::AgentInvalidPrompt,
            Self::AgentPromptTooLong,
            Self::AgentLoadUnsupported,
            Self::AgentProtocolMismatch,
            Self::AgentSessionFailed,
            Self::AgentUnknownAdapter,
            Self::AgentInvalidHarnessOption,
            Self::AgentAdapterReady,
            Self::AgentNpmMissing,
            Self::AgentInstallFailed,
            Self::AgentStageFailed,
            Self::AgentMergeConflict,
            Self::AgentPolicyDenied,
            Self::AgentPlanInvalid,
            Self::AgentPlanRevisionStale,
            Self::AgentPlanNotDraft,
            Self::ReceiptNotFound,
            Self::ReceiptMalformed,
            Self::ReceiptVerdictMismatch,
            Self::ReceiptUnsigned,
            Self::ReceiptSealed,
            Self::ReceiptEvidenceDuplicate,
            Self::ReceiptCollectFailed,
            Self::ReceiptCollectTimeout,
            Self::ReceiptArtifactDrifted,
            Self::ReceiptSchemaUnsupported,
            Self::ReceiptSignatureInvalid,
            Self::ReceiptSignatureUntrusted,
            Self::ReceiptKeyUnavailable,
            Self::ReceiptKeyLocked,
            Self::ReceiptNotesUnavailable,
            Self::ReceiptNotesConflict,
            Self::ReceiptCommitNotFound,
            Self::ReceiptTooLarge,
            Self::ReceiptSubjectTooLarge,
            Self::ReceiptRecheckUnavailable,
            Self::McpUnavailable,
            Self::LibraryNotConfigured,
            Self::LibraryUnsupported,
            Self::LibraryUnreadable,
            Self::LibraryDrifted,
            Self::UnknownScrap,
            Self::InvalidScrapId,
            Self::SecretFile,
            Self::BinaryFile,
            Self::TooManyIds,
            Self::LicenceNotPermitted,
            Self::TargetOutsideWorkspace,
            Self::LibraryToolNotInBuild,
            Self::VerifyInProgress,
            Self::ReportPdfUnavailable,
            Self::VerificationInvalid,
            Self::VerificationNotFound,
            Self::OfflineMode,
            Self::JobNotFound,
            Self::JobNotCancellable,
            Self::JobNotRetryable,
            Self::JobArgvRedacted,
            Self::JobLimit,
            Self::CheckNotFound,
            Self::CheckNotCargo,
            Self::CheckInvalidKind,
            Self::CheckLimit,
            Self::WorkflowNotFound,
            Self::WorkflowInvalid,
            Self::WorkflowRunNotFound,
            Self::WorkflowGateNotFound,
            Self::WorkflowGateDecided,
            Self::WorkflowGateDenied,
            Self::WorkflowGateExpired,
            Self::WorkflowResumeUnsafe,
            Self::WorkflowConfirmRequired,
            Self::WorkflowLimit,
            Self::StageNotFound,
            Self::StageTooLarge,
            Self::StageCreateFailed,
            Self::StageInvalidPath,
            Self::StageSensitiveFile,
            Self::StageBinaryFile,
            Self::StageFileTooLarge,
            Self::StageStaleRoot,
            Self::StageApplying,
            Self::StageApplyRefused,
            Self::StageApplyRollback,
            Self::StageApplyTooLarge,
            Self::StageRefreshUnsupported,
            Self::DapAdapterNotFound,
            Self::DapAdapterFailed,
            Self::DapAdapterNotReady,
            Self::DapSessionNotFound,
            Self::DapSessionLimit,
            Self::DapRequestFailed,
            Self::DapTimeout,
            Self::DapLaunchRefused,
            Self::DapAttachDenied,
            Self::DapReverseRequestUnsupported,
            Self::DapReverseRequestFailed,
            Self::DapConfigInvalid,
            Self::TaskNotFound,
            Self::TaskInvalid,
            Self::TaskRootKind,
            Self::ToolMissing,
            Self::ToolNotReady,
            Self::ToolFailed,
            Self::ToolOutputTooLarge,
            Self::ToolConsentRequired,
            Self::ToolProtocolMismatch,
            Self::ReaNotInstalled,
            Self::ReaUnreachable,
            Self::ReaTimeout,
            Self::ReaUnauthorized,
            Self::ReaMcpError,
            Self::ReaToolDenied,
            Self::ConfirmationRequired,
            Self::ConvertInvalidInput,
            Self::ConvertUnsupportedPair,
            Self::ConversionTooLarge,
            Self::RecipeNotFound,
            Self::RecipeFailed,
            Self::RecipeNetworkDenied,
            Self::SecurityScanFailed,
            Self::LibraryScaffoldFailed,
            Self::LibraryManifestInvalid,
            Self::GitUnavailable,
            Self::GitNotRepository,
            Self::GitProtectedPath,
            Self::GitInvalidBranch,
            Self::GitEmptyMessage,
            Self::GitInvalidMessage,
            Self::GitNothingToCommit,
            Self::GitHunkConflict,
            Self::GitInvalidDecision,
            Self::GitInvalidHunk,
            Self::GitPatchTooLarge,
            Self::GitStale,
            Self::GitTimeout,
            Self::GitError,
            Self::GitCheckoutFailed,
            Self::GitOutputLimit,
            Self::GitNoRemote,
            Self::GitNoUpstream,
            Self::GitDetachedHead,
            Self::GitAuthFailed,
            Self::GitDiverged,
            Self::GitNonFastForward,
            Self::GitRemoteRejected,
            Self::GitInvalidRevision,
            Self::GitInvalidRemote,
            Self::GitBranchNotFound,
            Self::GitBranchExists,
            Self::GitBranchCheckedOut,
            Self::GitBranchNotMerged,
            Self::GitInvalidTag,
            Self::GitTagExists,
            Self::GitTagNotFound,
            Self::GitWorktreeInvalidPath,
            Self::GitWorktreeExists,
            Self::GitWorktreeNotFound,
            Self::GitWorktreeLocked,
            Self::GitWorktreeDirty,
            Self::GitWorktreeCurrent,
            Self::GitSubmoduleUnavailable,
            Self::GitSubmoduleNotFound,
            Self::GitNoOperation,
            Self::GitOperationMismatch,
            Self::GitNotConflicted,
            Self::GitConflictMarkers,
            Self::GitConflictUnresolved,
            Self::GitConflictUnsupported,
            Self::GitConflictTooLarge,
            Self::ProjectNotFound,
            Self::ProjectBuilding,
            Self::ProjectArtifactMissing,
            Self::CloneNotFound,
            Self::ScrapbookNotFound,
            Self::RepoIndexNotFound,
            Self::ReposcrapNotFound,
            Self::ReposcrapExists,
            Self::ReposcrapDiverged,
            Self::ReposcrapCandidateNotFound,
            // Schema revision 22: computer use.
            Self::ComputerUnavailable,
            Self::ComputerWindowNotFound,
            Self::ComputerElementNotFound,
            Self::ComputerSnapshotStale,
            Self::ComputerConsentRequired,
            Self::ComputerRefused,
            Self::ComputerFocusRequired,
            Self::ComputerActionUnsupported,
            Self::ComputerInvalidAction,
            Self::ComputerDriverError,
            Self::ComputerTimeout,
            Self::HelpTopicNotFound,
        ]
    }

    /// The HTTP status the engine must use for this code.
    ///
    /// The engine step (3) is responsible for actually setting it; the mapping lives here so
    /// there is one table, not one per handler.
    #[must_use]
    pub const fn http_status(self) -> u16 {
        match self {
            Self::Unauthorized => 401,
            Self::ForbiddenOrigin
            | Self::WorkspacePathForbidden
            | Self::FileSecretRefused
            | Self::LspEditTargetRefused
            | Self::LspConfirmationRequired => 403,
            Self::NotFound
            | Self::WorkspaceNotFound
            | Self::FileNotFound
            | Self::HelpTopicNotFound
            | Self::LspServerNotFound => 404,
            Self::MethodNotAllowed => 405,
            Self::WorkspaceExists
            | Self::WorkspaceLimit
            | Self::WorkspaceNotTrusted
            | Self::FileExists
            | Self::FileNotEmpty
            | Self::FileConflict
            | Self::EventsGap
            | Self::IndexNotReady
            | Self::IndexLimit
            | Self::LspCancelled
            | Self::LspEditStale
            | Self::LspEditPlanExpired => 409,
            Self::PayloadTooLarge | Self::FileTooLarge | Self::FileTierExceeded => 413,
            Self::UnsupportedMediaType => 415,
            Self::FileBinary
            | Self::FileEncodingUnsupported
            | Self::FileEncodingUnmappable
            | Self::InvalidUtf16
            | Self::SearchQueryInvalid
            | Self::LspCapabilityMissing => 422,
            Self::ContractMismatch => 426,
            Self::EngineNotReady | Self::Unavailable => 503,
            Self::LspServerFailed => 502,
            Self::LspTimeout => 504,
            Self::Internal => 500,
            Self::AgentSessionNotFound
            | Self::AgentQueueItemNotFound
            | Self::AgentUnknownAdapter
            | Self::VerificationNotFound => 404,
            Self::AgentSessionLimit | Self::AgentQueueFull | Self::AgentRetryBackoff => 429,
            Self::AgentSessionActive
            | Self::AgentSessionClosed
            | Self::AgentTurnActive
            | Self::AgentQueueItemInFlight
            | Self::AgentQueueItemSent
            | Self::AgentLoadUnsupported
            | Self::AgentAdapterReady
            | Self::AgentStageFailed
            | Self::AgentMergeConflict
            | Self::OfflineMode
            | Self::ReceiptVerdictMismatch => 409,
            Self::AgentPromptTooLong => 413,
            Self::AgentInvalidPrompt
            | Self::AgentInvalidReorder
            | Self::AgentInvalidHarnessOption => 400,
            Self::AgentPlanInvalid | Self::VerificationInvalid => 400,
            Self::AgentPlanRevisionStale | Self::AgentPlanNotDraft => 409,
            Self::AgentProtocolMismatch | Self::AgentSessionFailed | Self::AgentInstallFailed => {
                502
            }
            Self::AgentPolicyDenied => 403,
            Self::AgentNpmMissing | Self::McpUnavailable => 503,
            Self::ReceiptNotFound => 404,
            Self::ReceiptMalformed
            | Self::ReceiptUnsigned
            | Self::ReceiptEvidenceDuplicate
            | Self::ReceiptSchemaUnsupported
            | Self::ReceiptSignatureInvalid => 422,
            Self::ReceiptSealed
            | Self::ReceiptArtifactDrifted
            | Self::ReceiptKeyLocked
            | Self::ReceiptNotesConflict => 409,
            Self::ReceiptCollectFailed => 500,
            Self::ReceiptCollectTimeout => 504,
            Self::ReceiptSignatureUntrusted => 403,
            Self::ReceiptKeyUnavailable
            | Self::ReceiptNotesUnavailable
            | Self::ReceiptRecheckUnavailable => 503,
            Self::ReceiptCommitNotFound => 404,
            Self::ReceiptTooLarge | Self::ReceiptSubjectTooLarge => 413,
            // Library (schema revision 8, phase B1).
            Self::LibraryNotConfigured => 503,
            Self::LibraryUnsupported | Self::InvalidScrapId | Self::TooManyIds => 422,
            Self::LibraryUnreadable => 500,
            Self::LibraryDrifted | Self::VerifyInProgress => 409,
            Self::UnknownScrap => 404,
            Self::SecretFile | Self::LicenceNotPermitted | Self::TargetOutsideWorkspace => 403,
            Self::BinaryFile => 415,
            Self::LibraryToolNotInBuild | Self::ReportPdfUnavailable => 501,
            // Phase B3 (schema revision 10).
            Self::JobNotFound
            | Self::CheckNotFound
            | Self::WorkflowNotFound
            | Self::WorkflowRunNotFound
            | Self::WorkflowGateNotFound
            | Self::StageNotFound => 404,
            Self::JobLimit | Self::CheckLimit | Self::WorkflowLimit => 429,
            Self::CheckNotCargo | Self::CheckInvalidKind => 422,
            Self::WorkflowGateDenied => 403,
            Self::StageInvalidPath => 400,
            Self::StageTooLarge | Self::StageFileTooLarge | Self::StageApplyTooLarge => 413,
            Self::StageSensitiveFile | Self::StageBinaryFile => 415,
            Self::StageCreateFailed | Self::StageApplyRollback => 500,
            Self::JobNotCancellable
            | Self::JobNotRetryable
            | Self::JobArgvRedacted
            | Self::WorkflowInvalid
            | Self::WorkflowGateDecided
            | Self::WorkflowGateExpired
            | Self::WorkflowResumeUnsafe
            | Self::WorkflowConfirmRequired
            | Self::StageStaleRoot
            | Self::StageApplying
            | Self::StageApplyRefused
            | Self::StageRefreshUnsupported => 409,
            Self::DapAdapterNotFound | Self::DapSessionNotFound => 404,
            Self::DapAdapterFailed | Self::DapAdapterNotReady => 502,
            Self::DapRequestFailed | Self::DapReverseRequestFailed => 502,
            Self::DapTimeout => 504,
            Self::DapLaunchRefused | Self::DapAttachDenied => 403,
            Self::DapReverseRequestUnsupported => 501,
            Self::DapSessionLimit => 429,
            Self::DapConfigInvalid => 422,
            Self::TaskNotFound | Self::RecipeNotFound | Self::ToolMissing => 404,
            Self::TaskInvalid
            | Self::TaskRootKind
            | Self::ToolNotReady
            | Self::ToolConsentRequired
            | Self::ToolProtocolMismatch
            | Self::ConvertInvalidInput
            | Self::ConvertUnsupportedPair
            | Self::LibraryManifestInvalid
            | Self::RecipeNetworkDenied => 422,
            Self::ConfirmationRequired => 409,
            Self::ConversionTooLarge | Self::ToolOutputTooLarge => 413,
            Self::ReaUnauthorized => 401,
            Self::ReaToolDenied => 403,
            Self::ReaNotInstalled
            | Self::ReaUnreachable
            | Self::ReaTimeout
            | Self::ReaMcpError
            | Self::ToolFailed
            | Self::SecurityScanFailed
            | Self::LibraryScaffoldFailed
            | Self::RecipeFailed => 503,
            // Phase B8.1 (schema revision 15): the git/SCM surface.
            Self::GitNotRepository
            | Self::GitProtectedPath
            | Self::GitInvalidBranch
            | Self::GitEmptyMessage
            | Self::GitInvalidMessage
            | Self::GitInvalidDecision
            | Self::GitInvalidHunk => 400,
            Self::GitNothingToCommit | Self::GitHunkConflict | Self::GitStale => 409,
            Self::GitPatchTooLarge | Self::GitOutputLimit => 413,
            Self::GitUnavailable => 503,
            Self::GitTimeout => 504,
            Self::GitCheckoutFailed => 409,
            Self::GitError => 500,
            Self::GitInvalidRevision
            | Self::GitInvalidRemote
            | Self::GitInvalidTag
            | Self::GitWorktreeInvalidPath => 400,
            Self::GitNoRemote
            | Self::GitNoUpstream
            | Self::GitDetachedHead
            | Self::GitDiverged
            | Self::GitNonFastForward
            | Self::GitRemoteRejected
            | Self::GitBranchExists
            | Self::GitBranchCheckedOut
            | Self::GitBranchNotMerged
            | Self::GitTagExists
            | Self::GitWorktreeExists
            | Self::GitWorktreeLocked
            | Self::GitWorktreeDirty
            | Self::GitWorktreeCurrent
            | Self::GitSubmoduleUnavailable
            | Self::GitNoOperation
            | Self::GitOperationMismatch
            | Self::GitNotConflicted
            | Self::GitConflictUnresolved => 409,
            Self::GitConflictMarkers | Self::GitConflictUnsupported => 422,
            Self::GitConflictTooLarge => 413,
            Self::GitBranchNotFound
            | Self::GitTagNotFound
            | Self::GitWorktreeNotFound
            | Self::GitSubmoduleNotFound => 404,
            Self::GitAuthFailed => 502,
            // Phase B8.7 (schema revision 17): the orchestration surface.
            Self::ProjectNotFound
            | Self::ProjectArtifactMissing
            | Self::CloneNotFound
            | Self::ScrapbookNotFound
            | Self::RepoIndexNotFound
            | Self::ReposcrapNotFound
            | Self::ReposcrapCandidateNotFound => 404,
            Self::ProjectBuilding | Self::ReposcrapExists | Self::ReposcrapDiverged => 409,
            // Schema revision 22: computer use.
            Self::ComputerUnavailable => 501,
            Self::ComputerWindowNotFound | Self::ComputerElementNotFound => 404,
            Self::ComputerConsentRequired | Self::ComputerRefused => 403,
            Self::ComputerSnapshotStale | Self::ComputerFocusRequired => 409,
            Self::ComputerActionUnsupported | Self::ComputerInvalidAction => 422,
            Self::ComputerDriverError => 500,
            Self::ComputerTimeout => 504,
            // Everything else is a request/path problem.
            Self::InvalidRequest
            | Self::InvalidJson
            | Self::InvalidQuery
            | Self::InvalidPath
            | Self::PathNotAbsolute
            | Self::PathNotRelative
            | Self::PathEscapesRoot
            | Self::SymlinkRefused
            | Self::WorkspacePathMissing
            | Self::WorkspacePathNotDirectory
            | Self::FileIsDirectory
            | Self::FileNotDirectory
            | Self::EventCursorInvalid
            | Self::EventTypeUnknown => 400,
        }
    }

    /// Whether a client may sensibly retry the same request unchanged.
    #[must_use]
    pub const fn retryable(self) -> bool {
        matches!(self, Self::EngineNotReady | Self::Unavailable)
    }

    /// True for 4xx codes (the request was wrong).
    #[must_use]
    pub const fn is_client_error(self) -> bool {
        self.http_status() < 500
    }
}

impl std::fmt::Display for ErrorCode {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl std::str::FromStr for ErrorCode {
    type Err = UnknownErrorCode;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

/// The JSON error envelope: `{ "ok": false, "code": …, "message": …, "details": … }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiErrorBody {
    code: ErrorCode,
    message: String,
    details: Option<BTreeMap<String, Value>>,
}

impl ApiErrorBody {
    /// Build an error body.
    #[must_use]
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            details: None,
        }
    }

    /// Add one code-specific detail field.
    #[must_use]
    pub fn with_detail(mut self, key: impl Into<String>, value: Value) -> Self {
        self.details
            .get_or_insert_with(BTreeMap::new)
            .insert(key.into(), value);
        self
    }

    /// `ok` is always `false` in an error envelope.
    #[must_use]
    pub const fn ok(&self) -> bool {
        false
    }

    /// The machine-readable code.
    #[must_use]
    pub const fn code(&self) -> ErrorCode {
        self.code
    }

    /// The human-readable message.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// The code-specific detail map, if any.
    #[must_use]
    pub fn details(&self) -> Option<&BTreeMap<String, Value>> {
        self.details.as_ref()
    }

    /// The HTTP status that accompanies this body.
    #[must_use]
    pub const fn http_status(&self) -> u16 {
        self.code.http_status()
    }
}

impl std::fmt::Display for ApiErrorBody {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for ApiErrorBody {}

/// Helper alias for handlers (step 3+).
pub type ApiResult<T> = Result<T, ApiErrorBody>;

#[derive(Serialize)]
struct ApiErrorRef<'a> {
    ok: bool,
    code: ErrorCode,
    message: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    details: &'a Option<BTreeMap<String, Value>>,
}

impl Serialize for ApiErrorBody {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        ApiErrorRef {
            ok: false,
            code: self.code,
            message: &self.message,
            details: &self.details,
        }
        .serialize(serializer)
    }
}

#[derive(Deserialize)]
struct ApiErrorRaw {
    ok: bool,
    code: ErrorCode,
    message: String,
    #[serde(default)]
    details: Option<BTreeMap<String, Value>>,
}

impl<'de> Deserialize<'de> for ApiErrorBody {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = ApiErrorRaw::deserialize(deserializer)?;
        if raw.ok {
            return Err(serde::de::Error::custom(
                "an error envelope must carry `ok: false`",
            ));
        }
        Ok(Self {
            code: raw.code,
            message: raw.message,
            details: raw.details,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{ApiErrorBody, ErrorCode, UnknownErrorCode};

    #[test]
    fn every_code_has_a_unique_snake_case_string_and_round_trips() {
        let mut seen = std::collections::BTreeSet::new();
        for code in ErrorCode::all() {
            let text = code.as_str();
            assert!(text.is_ascii(), "{text}");
            assert!(
                text.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
                "{text} is not snake_case"
            );
            assert!(seen.insert(text), "duplicate error code {text}");
            assert_eq!(ErrorCode::parse(text), Ok(*code));
            assert_eq!(
                serde_json::to_string(code).expect("json"),
                format!("\"{text}\"")
            );
            assert!((400..=599).contains(&code.http_status()), "{text}");
        }
        assert_eq!(seen.len(), ErrorCode::all().len());
    }

    #[test]
    fn unknown_codes_fail_closed() {
        assert!(matches!(
            ErrorCode::parse("teapot_overflow"),
            Err(UnknownErrorCode { .. })
        ));
        assert!(serde_json::from_str::<ErrorCode>("\"teapot_overflow\"").is_err());
        assert!("teapot_overflow".parse::<ErrorCode>().is_err());
    }

    #[test]
    fn status_mapping_is_the_documented_one() {
        assert_eq!(ErrorCode::WorkspaceNotFound.http_status(), 404);
        assert_eq!(ErrorCode::FileConflict.http_status(), 409);
        assert_eq!(ErrorCode::Unauthorized.http_status(), 401);
        assert_eq!(ErrorCode::ContractMismatch.http_status(), 426);
        assert_eq!(ErrorCode::EngineNotReady.http_status(), 503);
        assert_eq!(ErrorCode::Internal.http_status(), 500);
        assert_eq!(ErrorCode::InvalidRequest.http_status(), 400);
        assert!(ErrorCode::EngineNotReady.retryable());
        assert!(!ErrorCode::Internal.is_client_error());
        assert!(ErrorCode::FileConflict.is_client_error());
    }

    #[test]
    fn envelope_serialises_flat_with_ok_false() {
        let body = ApiErrorBody::new(ErrorCode::WorkspaceNotFound, "no such workspace")
            .with_detail("workspace", serde_json::json!("ws-abc"));
        let json = serde_json::to_string(&body).expect("json");
        assert_eq!(
            json,
            "{\"ok\":false,\"code\":\"workspace_not_found\",\"message\":\"no such workspace\",\"details\":{\"workspace\":\"ws-abc\"}}"
        );
        let parsed: ApiErrorBody = serde_json::from_str(&json).expect("deserialise");
        assert_eq!(parsed, body);
        assert!(!parsed.ok());
        assert_eq!(parsed.http_status(), 404);
    }

    #[test]
    fn details_are_omitted_when_empty() {
        let json =
            serde_json::to_string(&ApiErrorBody::new(ErrorCode::Internal, "boom")).expect("json");
        assert_eq!(
            json,
            "{\"ok\":false,\"code\":\"internal\",\"message\":\"boom\"}"
        );
    }

    #[test]
    fn an_error_envelope_with_ok_true_is_refused() {
        let json = "{\"ok\":true,\"code\":\"internal\",\"message\":\"boom\"}";
        assert!(serde_json::from_str::<ApiErrorBody>(json).is_err());
    }

    #[test]
    fn unknown_codes_inside_an_envelope_are_refused() {
        let json = "{\"ok\":false,\"code\":\"teapot_overflow\",\"message\":\"boom\"}";
        assert!(serde_json::from_str::<ApiErrorBody>(json).is_err());
    }
}
