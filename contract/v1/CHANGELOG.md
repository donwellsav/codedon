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
