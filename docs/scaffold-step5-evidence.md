# Scaffold step 5 evidence — `codedon-core` (registry, confined fs, watcher, event bus, SSE)

Status: **complete locally, 2026-12-02.** The implementation is the commit *after*
`0e01732 docs: research the step-5 core/fs stack` on `main` (the hash is recorded in the hand-off;
a commit cannot contain its own hash).

This record covers §14 step 5 of [`rebuild-core-architecture.md`](rebuild-core-architecture.md):

> **Step 5 — `codedon-core` (workspace registry, fs boundary, watcher, events).**
> Root resolution by id, confined fs read/write/list, secret/VCS refusal, 1 MiB write cap,
> `ignore`-based walk, `notify` watcher → events, the SSE event bus with ring + `Last-Event-ID`.
> *Gate:* the security suite from §11.1 #12 … passes as the *first* tests written; SSE replay test …

The component decisions are [`research/step-5-core-fs-stack.md`](research/step-5-core-fs-stack.md)
(2026-12-02, 1,986 lines, with measured numbers on this host). This step follows its versions and
decisions; deviations are named in "Deviations" below, and the architecture edits it required
(E26–E40) are applied and marked `*(updated by research E26/E27/…)*` in the architecture document.

## Environment

| | |
| --- | --- |
| Host | Windows 11 Home, NT 10.0.26200, x86_64 (NTFS) |
| Toolchain | `cargo 1.99.0`, `rustc 1.99.0` (pinned by `rust-toolchain.toml`) |
| MSRV | `1.98.0` (`cargo +1.98.0 check --workspace --all-targets --locked`) |
| `cargo-deny` | 0.22.2 (pinned in CI) |
| Base commit | `0e01732 docs: research the step-5 core/fs stack` |
| Not measured | macOS (no Mac in this session): FSEvents rename/rescan, APFS case/normalisation, atomic rename durability. CI `macos-14` runs the same gate. |

Reproduction preamble (PowerShell):

```powershell
cd "D:\ai projects\storytold\codedon"
$toolchain = "C:\Users\dwell\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin"
$env:PATH = "$toolchain;$env:USERPROFILE\.cargo\bin;$env:PATH"
```

## Delivered

### Files

| area | files |
| --- | --- |
| `crates/core` | `Cargo.toml`; `src/lib.rs` (facade, docs, `Core`, `CoreConfig`, `CoreLimits`, `CoreStats`) |
| registry | `src/registry.rs` (ids/marker/trust/limits/forbidden roots/volume traits/root keys/`RegistryCommand`), `src/core.rs` (the `Core` state machine and the route semantics) |
| fs boundary | `src/boundary.rs` (`WorkspaceFs`: canonical containment, link refusal, VCS filter, caps, atomic writes, rename), `src/fs_path.rs` (`\\?\`/UNC rendering), `src/digest.rs` (streaming SHA-256), `src/secret.rs` (classifier + policy), `src/ignore.rs` (`ignore` profiles + `IncrementalIgnore`), `src/rename.rs` (pure swap-safe plan, ported MIT) |
| watcher | `src/watch.rs` (supervisor, lazy bounded `FileIdCache`, debounce pump, rename stitching, rescan/overflow gaps, PollWatcher for UNC) |
| events | `src/event.rs` (ring of `Frame::{Event,Gap}`, 4096/32 MiB, broadcast, replay, gap classification, per-path dedupe, 8-subscriber cap) |
| model | `crates/model/src/{event.rs,file.rs,lib.rs}`: `GapReason`, `SseGap`, `FileMeta.sensitive`, `FileEntry.ignored` |
| api | `crates/api/src/{events.rs,routes.rs,health.rs,lib.rs,contract.rs}`: gap types/renderer, comma-separated `types=`, trust route, `CoreHealth`, `SCHEMA_REVISION = 3` |
| engine | `src/http/{mod,routes,error,middleware,extract,registry,workspaces,files,events}.rs`; `serve.rs` (core start/load/shutdown), `config.rs` (4 MiB write route cap), `doctor.rs` (workspaces/core checks), `error.rs` (`CoreError` startup variant) |
| persistence | `crates/storage/src/db.rs` (`ReadOnly::workspaces()`: `StoredWorkspace` rows for the startup load), `src/lib.rs` export |
| contract | `contract/v1/VERSION` (revision 3), `CHANGELOG.md`, `schema.json`, `golden/*` (67 cases) |
| dependencies/licences | `Cargo.toml`/`Cargo.lock`, `deny.toml` (CC0-1.0, BSL-1.0, Unlicense), `LICENSES/{CC0-1.0,BSL-1.0,Unlicense}.txt`, `LICENSES/README.md`, `THIRD_PARTY.md` |
| gates/CI | `.github/workflows/ci.yml` (named step-5 gate steps on both OSes), `tools/check_dag.py` (engine→core edge + new self-tests) |
| tests | `crates/core/tests/security_suite.rs` (9), `crates/core/src/*` unit tests (79), `crates/engine/tests/core.rs` (10) |
| docs | this file, `README.md`, `crates/README.md`, `docs/DECISIONS.md`, architecture edits E26–E40 |

No `../scraplibrary` change, no UI/Tauri, no git-as-a-library, no job runner (step 5b).

### Dependencies (exact pins, `[workspace.dependencies]`)

`ignore = "=0.4.35"`, `globset = "=0.4.22"` (via `ignore`), `notify = { =9.0.0, default-features =
false, features = ["macos_fsevent"] }`, `notify-debouncer-full = { =0.8.0, …, ["macos_fsevent"] }`,
`tokio-stream = { =0.1.19, ["sync"] }`, `unicode-normalization = "=0.1.26"` (macOS target only);
reused from earlier steps: `sha2 = "=0.11.3"`, `atomic-write-file = "=0.3.1"`, `tokio = "=1.54.1"`,
`axum = "=0.8.9"` (the `query` feature was added for the typed query extractors — `Query` is behind
it in 0.8 with `default-features = false`). The shipped graph grows from 132 to **158 registry
components** (measured by `tools/gen_third_party.py`), and `cargo deny check` passes with the three
new licence ids; `LICENSES/CC0-1.0.txt`, `LICENSES/BSL-1.0.txt` and `LICENSES/Unlicense.txt` are the
first texts added since step 4's `Zlib.txt`.

## Design, as implemented

### Workspace registry (research §10, E27/E37)

- `WorkspaceId = ws-<uuidv7>`; `<root>/.codedon/workspace.json` is the folder's marker
  (`{schema,id,name,created_at,trusted_at}`), written atomically best-effort. A marker with an id
  mapped to a different root is refused (`workspace_exists`), never re-pointed; an unknown id is
  adopted (reinstall case); a malformed marker is an error, not "absent".
- Root identity is **volume-sensitive**: `probe_volume` flips the ASCII case of one path component and
  compares `file-id`s (non-mutating), and probes NFD/NFC on macOS only; Windows is measured
  normalisation-**sensitive**, so NFC folding is never applied there. `root_key` = optional NFC +
  optional case folding; duplicate detection is (a) this key, (b) the canonical path (`root_path
  UNIQUE` in storage), and (c) `(volume serial, file index)` from `file-id` — so a junction/alias is a
  duplicate and **no migration was needed**.
- Forbidden roots: filesystem roots, `%SystemRoot%`/`ProgramFiles`/`ProgramData` trees,
  `%SystemDrive%\Users` *itself*, macOS system trees (`/System`, `/Library`, `/Applications`, `/usr`,
  `/etc`, `/private`, `/var`, `/Volumes`), the home directory *itself*, and the data directory (itself,
  ancestors and children). Limits are 64 registered / 8 open (`CoreLimits`, tests lower them).
  Nested roots are allowed; the deepest root wins event attribution.
- Trust is a `workspace_trust` row, set at registration and by `POST /v1/workspaces/{id}/trust`;
  untrusted workspaces allow reads and refuse writes/renames with `workspace_not_trusted` (409).
- **Persistence seam:** core mutates in memory and returns `RegistryCommand::{UpsertWorkspace,
  SetWorkspaceTrust}`; the engine maps them to step-4 `Write` variants, queues `UpsertWorkspace`
  (`CoalesceClass::State`) and executes `SetWorkspaceTrust` as **Tier-0 plus an audit row**
  (`workspace_trusted`). Core names no storage type; the DAG gate still allows only
  `codedon-core → codedon-model`. On startup the engine reads the rows (`ReadOnly::workspaces()`)
  and calls `Core::load`; duplicate rows are reported as `registry_duplicate_root` and refused, never
  merged.

### Confined filesystem boundary (research §11.2/§11.3, E30/E33)

Every access goes through `WorkspaceFs`:

1. the **parent** is canonicalised and must be inside the canonical root (so a junction/symlink on any
   ancestor is an escape, even though the lexical path is inside);
2. a **leaf** symlink/junction is refused for reads and mutations (`symlink_refused`; `stat` reports
   it as `FileKind::Symlink` so the tree can show it);
3. VCS internals (`.git`, `.hg`, `.svn`, `.bzr`) and `.codedon/` are refused everywhere
   (`workspace_path_forbidden`, `details.reason=vcs_internal`) and filtered from listings/walks;
4. `RootRelativePath` makes `../`, absolute, drive and UNC paths **unrepresentable** (the extractors
   refuse a malformed query with `invalid_query`);
5. caps: write ≤ 1 MiB (`file_too_large`, 413), read default 1 MiB / hard 4 MiB, listing default
   1,000 / hard 5,000 with `truncated`;
6. text-only: a NUL in the first 8 KiB is `file_binary` (422), invalid UTF-8 is
   `file_encoding_unsupported` (422); a truncated read has `digest: null` (a prefix hash is not an
   identity);
7. writes are `atomic-write-file` (same-directory temp → `sync_all` → rename), serialised per
   workspace by a `Mutex`; `base_digest` is compared **under that lock**; `create`/exists semantics are
   enforced; an identical save reports `changed:false` and keeps the mtime;
8. rename refuses the workspace root, checks both endpoints, refuses a cross-volume move
   (`EXDEV`/`ERROR_NOT_SAME_DEVICE` → `invalid_request` with `reason=cross_device`) and honours
   `overwrite`.
9. SHA-256 streaming (128 KiB chunks) is the `FileDigest`; reads/writes compute it, `stat`/`list` do
   not.

The **secret classifier** is pure and policy-driven: filename classes (`env_file`, `private_key`,
`cloud_credential`, `package_registry`, `vcs_credential`, `password_store`) plus content rules
(`pem_private_key`, provider tokens, `jwt`, `high_entropy_assignment` with shape exclusions) with
stable rule ids. User reads/writes **flag** (`FileMeta.sensitive`) and are never blocked; the
`SecretPolicy::Refuse` mode (the agent gate, step 10) refuses with `file_secret_refused` and the rule
id. A false-positive corpus pins zero hits on lockfiles, docs, colours, hashes, UUIDs, base64 images
and minified JS.

### Traversal/ignore (research §3, E28)

One `ignore` 0.4.35 walker profile pair: **tree** (`hidden(false)`, `parents(false)`,
`require_git(true)`, gitignore/global/exclude, `follow_links(false)`, VCS+`.codedon` `filter_entry`)
and **index** (`hidden(true)`, `parents(true)`, `max_filesize`). One-level listings use
`read_dir` + `IncrementalIgnore::matched` for the per-entry `ignored` flag; the watcher uses the same
matcher and rebuilds it when an ignore file changes (and still reports the ignore file itself). A
stray `.gitignore` in a non-git folder is not git's rule (`require_git(true)`, test-pinned).

### Watcher (research §4, E28/E31)

One `notify` 9.0.0 supervisor per engine (not per workspace), `notify-debouncer-full` 0.8.0 with
200 ms timeout / 50 ms tick, `EventKindMask::CORE`, `follow_symlinks(false)`, Windows `/`-separators.
The debouncer's recommended `FileIdCache` is replaced by `BoundedLazyIdCache` (100k FIFO, never walks;
`add_path` is overridden to fingerprint only the given path). Roots register in one `update_paths`
batch; UNC roots (detectable from the path) use `PollWatcher` at 2 s and a degraded status. The
handler only `try_send`s into a bounded 4,096 channel (setting an overflow flag); mapping, digests and
publishing happen in the async pump so a slow disk cannot stall coalescing. Mapping: create→`file.created`,
data modify→`file.changed`, metadata-only→dropped, remove→`file.deleted`, `Name(Both)`→
`file.renamed` with `old_path`, unpaired From/To→delete+create (the honest fallback), `Flag::Rescan`→
replayable `gap{watcher_rescan}` + a capped rescan (size+mtime snapshot diff, ≤10,000 changes; beyond
→ `gap{rescan_required}`), channel overflow→`gap{watcher_overflow}` + rescan. Rename stitching works for
files the lazy cache has observed; a rename of a never-observed pre-existing file degrades to
delete+create (the accepted R5-2 trade, tested both ways).

### Event bus and SSE (research §9, E26)

One ring for all topics: `VecDeque<Arc<RingEntry>>` bounded by **4,096 entries and 32 MiB** of
serialised frame JSON, evicting oldest; 64 KiB per-frame publish cap (typed `payload_too_large`,
never truncated); `tokio::sync::broadcast` capacity 4,096 for live fan-out; **8** subscribers (the
9th is 503; a drop releases the slot via `sender.closed()`). The ring stores `Frame::{Event, Gap}` and
`RingEntry` pre-serialises the `data:` JSON. `EventId` (UUIDv7) is the SSE `id:` and the
`Last-Event-ID`/`?after` cursor; `seq` stays in the envelope. Replay classifies a missing cursor:
older than `started_at` → `engine_restarted`; newer than the newest retained id → 400
`event_cursor_invalid`; otherwise `replay_window_exceeded` with `oldest_id`/`newest_id`. A lagged
receiver emits `gap{dropped:N}`. Stream order: subscribe → replay snapshot → replay frames → live
frames with `seq > snapshot_seq` (no duplicate/miss), keep-alive 15 s, `retry: 3000`. Per-path dedupe
(250 ms, digest-aware) collapses a route write and the watcher echo of the same content into one event,
across producers. `GET /v1/events` is mounted **outside** the `TimeoutLayer`; shutdown cancels the root
token before the drain, so streams end and the process exits 0.

### Engine routes (research §11)

All 12 contract routes are mounted (plus the step-4 shutdown and the test hooks):

| route | behaviour |
| --- | --- |
| `GET /v1/workspaces` | registry list, most recently opened first |
| `POST /v1/workspaces` | canonicalise → forbidden/duplicate/limit → marker adopt/mint → 201 `WorkspaceResponse` |
| `GET /v1/workspaces/{id}` | one registration or 404 |
| `POST /v1/workspaces/{id}/open` | watcher registration, `last_opened_at`, `workspace.opened` |
| `POST /v1/workspaces/{id}/close` | unwatch, forget open state, `workspace.closed` |
| `POST /v1/workspaces/{id}/trust` | **revision 3**: Tier-0 trust row + audit; returns the trusted workspace |
| `GET /v1/files` | one level, `read_dir` + matcher `ignored` flag, VCS filtered, capped `truncated` |
| `GET /v1/files/stat` | `symlink_metadata` under the boundary; no digest |
| `GET /v1/files/read` | cap, binary/UTF-8 checks, digest of the returned content, `sensitive` flag |
| `PUT /v1/files/write` | trust; 1 MiB content; base-digest conflict; atomic; `file.created/changed` |
| `POST /v1/files/rename` | trust; both endpoints; `overwrite`; `file.renamed` with `old_path` |
| `GET /v1/events` | SSE replay + live, outside the request timeout |
| `GET /v1/events/replay` | JSON replay with `gap`/`dropped`/`next`/`has_more` |

Handlers run filesystem work in `spawn_blocking`; the `ApiQuery`/`ApiJson` extractors map axum's
plain-text rejections onto the error envelope (`invalid_query`, `invalid_json`, `payload_too_large`,
`unsupported_media_type`), so every refusal has one shape. `CoreError → ErrorCode` is one exhaustive
`match` (`http/error.rs`) with details (`existing`/`requested`, `reason`, `rule`, current digest, …).

### Contract revision 3 (research §11.6, E36)

`SseGap` + closed `GapReason` (six reasons), `EventsReplayResponse.gap`, the trust route,
`FileMeta.sensitive`, `FileEntry.ignored`, `CoreHealth` on `/v1/health`, and comma-separated
`types=`; the golden set grew from 59 to **67** cases; `VERSION` is `schema_revision=3` with digest
`fnv1a128:9febd8c17ea741114f98474b837e517c`; CHANGELOG has the revision-3 section. Additive fields are
omitted when false so older shapes did not churn unnecessarily.

## Deviations from the step-5 brief and research

1. **A junction is reported as a leaf symlink, not a read error.** `stat` on a directory junction
   returns `FileKind::Symlink` (the tree must be able to show it); `list`/`write`/`read` refuse it.
   This matches "reported, never followed for mutations" in the model.
2. **Rename stitching needs an observed file.** The lazy cache deliberately does not walk, so a rename
   of a file that predates the watch and was never listed/read/written degrades to delete+create on
   backends without event trackers (measured here: RDCW raw events had `tracker: None`, so the
   debouncer pairs via the cache). Research R5-2 accepts this; both behaviours are tested. The
   alternative (the recommended cache) costs 531–619 ms per 10k-file open, which is worse.
3. **The rescan publishes gap + a size/mtime diff without per-file digests.** Hashing up to 10k changed
   files could take minutes; the events carry `digest: None` and the client can stat/read as needed.
   The change cap is 10,000 per pass, beyond which `rescan_required` is published.
4. **No `shutdown` gap reason.** The research's §9.5 mentions a final shutdown frame, but §9.1/§11.6
   define a closed six-value vocabulary that does not include "shutdown". Streams end by cancellation
   and a reconnect with a stale cursor gets `engine_restarted`; adding a seventh value would have been
   an unnecessary wire change.
5. **Secret classification is a warning on the user routes, as the research's policy matrix requires.**
   The *refusal* surface is `SecretPolicy::Refuse` (the agent fs gate) — the step-5 brief's phrase
   "secret refusal" is implemented there, tested over the boundary, and the user-facing read/write of
   a credential file is deliberately allowed and flagged (research §7.4).
6. **`GET /v1/health` gained optional `CoreHealth` counters** so `doctor` can print
   registry/watcher/ring/subscriber state (E38). This is part of revision 3 (unreleased), not a new
   revision.
7. **The registry persistence seam returns commands instead of holding a sink.** Core stays synchronous
   and storage-free; the engine awaits the Tier-0 trust write. Same design as E27, simpler ownership.
8. **`notify`'s polling backend is chosen from the path** (UNC ⇒ polling). Mapped network drives and
   cloud-sync folders are not detectable without `codedon-platform`; they remain an open item.

## Discharged research open items (step-5 list §20)

| # | item | discharge |
| --- | --- | --- |
| 1 | macOS FSEvents behaviour / APFS / PollWatcher | **open**: no Mac here; CI `macos-14` runs the same suites (watcher rename, security, events) and is not `continue-on-error` |
| 2 | macOS rename fidelity without the recommended cache | **implemented + tested on Windows**: observed-file rename stitches, unobserved degrades honestly; the macOS half is the CI item above |
| 3 | Windows long-path support on CI | **locally proven**: a >260-character path is written/read through the `\\?\` boundary; CI re-proves on `windows-2025` |
| 4 | `ignore` hidden/`require_git`/`parents` defaults | **implemented + tested** (tree shows hidden, stray gitignore ignored); a user setting is a step-7/8 UI item |
| 5 | Contract revision 3 timing | **done once** (67 goldens, digest above) |
| 6 | `DELETE /v1/workspaces/{id}` | **still absent** by contract; the registry state machine has `remove` for the step that adds the route |
| 7 | Junction detection on older Rust | **open**: tested on 1.99; MSRV 1.98 builds (junction test runs on the CI toolchain) |
| 8 | macOS xattr preservation | **deferred** (recorded limitation R5-8) |
| 9 | Ring payload mix in production | **open** (step 10, when agent events exist) |
| 10 | `secretshape` watch list | not adopted (0.1.0) |
| 11 | git status polling cadence | out of scope: git/jobs are **step 5b** |

## Gate evidence

### Local gate table (all after the final change)

| # | Command | Exit | Result |
| --- | --- | --- | --- |
| 1 | `cargo fmt --all --check` | 0 | clean |
| 2 | `cargo clippy --workspace --all-targets --locked -- -D warnings` | 0 | clean |
| 3 | `cargo test --workspace --locked` | 0 | **421 passed, 0 failed, 1 ignored** (the contract bless test) |
| 4 | `cargo deny check` | 0 | advisories/bans/licenses/sources ok (CC0-1.0, BSL-1.0, Unlicense added) |
| 5 | `python tools/check_dag.py --self-test` | 0 | 16 checks (incl. step-5 accepted graph, `codedon-core → codedon-storage` rejected) |
| 6 | `python tools/check_dag.py` | 0 | 5 crates; `codedond → api, core, model, storage` |
| 7 | `pwsh -NoProfile -File tools/check-licence-gate.ps1` | 0 | AGPL-3.0-only fixture rejected (cargo-deny exit 4) |
| 8 | `python tools/gen_third_party.py --check` | 0 | 158 shipped-graph components, drift-free |
| 9 | `rustup run 1.98.0 cargo check --workspace --all-targets --locked` | 0 | MSRV builds |
| 10 | `cargo test -p codedond --test core --locked` | 0 | 10 real-binary tests (routes, security, SSE replay/gap, subscriber cap, timeout, shutdown, restart, doctor) |
| 11 | `cargo build --release -p codedond` | 0 | release build 1m 12s; stripped binary **7,804,928 B** (step 4: 5,305,344 B; +2,499,584 B / +47 % — the `ignore`/`notify`/`url`-free core stack) |

Test breakdown (final run):

| suite | tests |
| --- | --- |
| `codedon-model` unit + path algebra | 89 + 31 |
| `codedon-api` unit + contract | 40 + 8 (+1 ignored bless) |
| **`codedon-core` unit** | **79** (boundary, registry, event bus, watcher, secret, ignore, rename, digest) |
| **`codedon-core` security suite** | **9** |
| `codedon-storage` unit + gates | 58 + 5 + 10 |
| `codedond` unit + lifecycle + config + storage | 53 + 20 + 2 + 8 |
| **`codedond` core gate (step 5)** | **10** |
| total | **422** (421 passed, 1 ignored) |

### Step-5 gate coverage (each maps to a test)

| gate requirement | test |
| --- | --- |
| security suite is written first and passes | `crates/core/tests/security_suite.rs` (9), written before the handlers |
| traversal / absolute / drive / UNC / NUL unrepresentable | `security_suite::traversal_absolute_drive_and_unc_inputs_are_unrepresentable`, engine `security_refusals_are_typed_over_the_wire` |
| symlink leaf on read/write refused | `security_suite::a_symlink_leaf_is_refused_for_reads_and_writes` (Unix CI), `boundary` unit tests (fake resolver + real temp) |
| junction escape refused (measured case) | `security_suite::a_link_that_escapes_the_root_is_refused_for_reads_and_writes`, `a_junction_leaf_is_reported_but_never_followed` (Windows) |
| check-to-write race cannot escape | `security_suite::the_check_to_write_race_cannot_escape_the_root` |
| VCS internals + `.codedon` refused and never listed | `security_suite::vcs_internals_and_codedon_state_are_refused_everywhere`, `ignore::walking_filters_vcs_internals_and_ignored_files` |
| credential filenames/content flagged for users, refused for the agent policy | `security_suite::credential_filenames_are_flagged_for_users_and_refused_for_the_agent_policy`, `secret::tests::*` |
| binary / UTF-8 / oversize typed refusals | `security_suite::binary_utf8_and_oversize_content_are_refused_with_typed_codes` |
| Windows case collisions are one workspace | `security_suite::a_case_variant_of_a_registered_folder_is_one_workspace` |
| macOS case/normalisation assumption | `security_suite::macos_volume_traits_are_probed_not_assumed` (`cfg(macos)` CI) + `registry::root_keys_follow_the_probed_volume_traits` |
| >260-character path | `security_suite::a_path_longer_than_max_path_works_through_the_boundary` (`cfg(windows)`) |
| registry: create/list/get/open/close/trust, marker adopt/conflict, limits, forbidden roots, restart | `core::tests::*` (8) + engine `the_workspace_and_file_routes_work_end_to_end`, `trust_and_registrations_persist_across_a_restart` |
| SSE replay after `Last-Event-ID`, no duplicates | engine `sse_replays_after_last_event_id_without_duplicates_or_silence`, `event::tests::events_are_ordered_and_replay_after_a_cursor_is_exactly_once` |
| no silent gap: evicted cursor, restarted cursor, ring bounds | `event::tests::ring_eviction_is_classified_as_replay_window_exceeded`, `a_cursor_from_a_previous_run_is_engine_restarted`, `gaps_are_retained_broadcast_and_replayed_like_events`, engine `a_stale_cursor_is_engine_restarted_and_a_future_cursor_is_400` |
| dropped subscriber | `event::tests::a_lagged_subscriber_reports_the_exact_dropped_count`, engine ninth-subscriber test |
| 8-subscriber cap | `event::tests::the_subscriber_cap_is_enforced_and_released_on_drop`, engine `the_ninth_sse_subscriber_is_refused_with_503` |
| watcher rename (stitched + honest fallback) | `watch::tests::a_file_rename_is_stitched_into_one_renamed_event`, `an_unobserved_pre_existing_rename_degrades_to_delete_plus_create` |
| watcher ignores/increment/rebuild/rescan | `watch::tests::ignored_files_are_not_events_and_the_ignore_file_rebuilds_the_matcher`, `rescan_publishes_changes_it_can_prove_and_is_capped`, `the_lazy_cache_never_walks_and_is_bounded` |
| events route outside the timeout; shutdown ends it | engine `the_events_route_is_outside_the_request_timeout_and_shutdown_ends_it` |
| auth ordering for new routes (before any side effect) | engine `auth_ordering_holds_for_the_new_routes` |
| doctor prints workspaces/watchers/ring/subscribers | engine `doctor_reports_workspaces_and_live_core_counters`, `doctor.rs` `workspace_check` |
| contract revision 3 goldens/gate | `codedon-api` contract tests (67 cases) |
| DAG gate: engine → core allowed, core → storage rejected | `tools/check_dag.py` self-test (16) |
| step-3/step-4 gates stay green | 20 lifecycle + 8 storage real-binary tests unchanged; full workspace test green |

### Measured numbers

New measurements in this step's gate runs (Windows, debug builds; not performance claims):
`cargo test --workspace` 422 tests in ~12 s; `codedon-core` unit suite 79 tests in 0.9 s;
`codedond --test core` 10 real-binary tests in ~2 s. The component performance numbers the design
relies on (watch() 0.21–0.41 ms vs 531–619 ms for the recommended cache; debouncer 300 writes → 21
events; atomic write 64 KiB p50 2.18 ms; SHA-256 1,569 MiB/s; ring push 0.1 µs) are the step-5
research's measurements on this host, not re-measured here; this step implements the decisions that
depend on them.

## Open items for later steps

- **macOS**: CI has not been observed running (no remote); the macOS job runs the same watcher/security
  suites. FSEvents rename fidelity and the PollWatcher fallback remain `[UNVERIFIED]` until it runs.
- `codedon-platform` (step 12): real per-root volume probing (`GetDriveTypeW`/`statfs`), mapped network
  drives, filesystem-type warnings; the current code only detects UNC from the path.
- Step 5b: argv-only git + the job runner (stack recorded in the research; nothing built here).
- Step 6: the shell consumes `SseGap`/`EventId` cursors from the generated bindings; a `DELETE
  /v1/workspaces/{id}` route and a UI "forget registration" flow are proposed for step 6/7.
- Step 7/8: encoding detection for the text route (binary/non-UTF-8 is refused today); the index uses
  the step-5 `ignore` index profile; a user setting for hidden/ignored display.
- Ring payload mix after agents publish 64 KiB events (step 10) — decide whether per-frame byte
  accounting or a larger budget is needed.
- A per-file digest pass for rescans if a client proves it needs one (today rescan events carry no
  digest).

## How to re-run everything

```powershell
cd "D:\ai projects\storytold\codedon"
$toolchain = "C:\Users\dwell\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin"
$env:PATH = "$toolchain;$env:USERPROFILE\.cargo\bin;$env:PATH"

cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo deny check
python tools/check_dag.py --self-test
python tools/check_dag.py
python tools/gen_third_party.py --check
pwsh -NoProfile -File tools/check-licence-gate.ps1
rustup run 1.98.0 cargo check --workspace --all-targets --locked

# the step-5 gates alone:
cargo test -p codedon-core --locked
cargo test -p codedond --test core --locked
```

## Step 6 starting point

Step 6 is the Tauri shell + generated TS bindings + engine client (§14 step 6). It starts from:

- **The engine is now a usable `/v1` server**: health + shutdown + the 12 workspace/file/event routes,
  with the security stack in the documented order and contract revision 3 goldens. The shell's
  `engine_health`/`workspace_*` commands can be implemented against it today; `apps/codedon/` does not
  exist yet.
- **Bindings**: generate from `codedon-api` (the contract's `golden/` and `schema.json` are the drift
  gate). The new revision-3 types are `SseGap`/`GapReason`, `CoreHealth`, the trust route and the two
  optional file flags; the SSE cursor is an `EventId`, and the query form of `types` is
  comma-separated. The shell's event client should subscribe with `Last-Event-ID` and treat a `gap`
  frame as "resync the affected workspace".
- **Engine token/record**: unchanged from step 3 but `engine.json` still carries only the discovery
  facts; the shell must keep holding the token and must never put it in JS.
- **`AppState` seam**: `http/mod.rs` already separates the protected JSON router from the streaming
  events router; the shell does not need a new transport. `doctor --json` includes `workspaces` and
  `core` checks, useful for the connection-state banner.
- **Known UI-facing limits** to design around: a credential file is *flagged*, not hidden
  (`FileMeta.sensitive`); ignored files are listed and flagged (`FileEntry.ignored`); an untrusted
  workspace refuses writes with `workspace_not_trusted` (the trust route is the fix); SSE has an
  8-subscriber cap (one shell connection is expected, but a dev tool must not multiply it).
- **Not built yet**: git/SCM (step 5b), jobs (5b), the index/LSP (8), the document layer (7) and the
  terminal (9). The shell must not pretend they exist.
