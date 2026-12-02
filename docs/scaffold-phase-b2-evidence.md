# Phase B2 evidence — receipts UI and the evidence lifecycle

*2026-12-02. Phase B2 of [`PARITY.md`](PARITY.md). Scope: `receipt/2` (with the receipt/1 reader),
the corrected derivation and the three-fact verification model, the DSSE/in-toto/SVR export and
minisign signing, the `/v1/receipts` lifecycle routes at contract revision 9, dispatch/collect and
the evidence tiers, git-notes attachment, the Receipts UI and its three parity captures. Governing
decisions: [`rebuild-core-architecture.md`](rebuild-core-architecture.md) §6.8 A6, §7.4, §8.6,
§8.7 S3, §9.5, §14 Phase 2 and the research record
[`research/phase-b2-receipts.md`](research/phase-b2-receipts.md).*

**What B2 is.** The old product rendered a receipt as an argument: a claim, the evidence that was
collected, an actionable list of what was **not** checked and what would verify it, and a derived
five-state verdict. The rebuild had the verdict engine but not the lifecycle: it could not collect
evidence, re-check the world, attach to a commit, sign from a key store, or show an actionable gap.
B2 lands those, and fixes the correctness defects that a UI on top of the old path would have
painted over.

---

## 0. The result in one page

| gate | result |
| --- | --- |
| **G1 receipt/2 + dual reader + fail-closed** | `receipt/2` round-trips with `deny_unknown_fields`; a `receipt/1` fixture lists, renders with the "pre-v2" note, derives with the v1 rules and exports with predicate v1; unknown schema/version refused; the **22-case fail-closed table** passes; a stored-verdict tamper in reasons/unverified/freshness/coverage is a mismatch with both digests |
| **G2 derive is self-contained** | 300 seeded mutations of the stored verdict leave the derivation byte-identical; mutations of evidence/tier/captured_at/limits/collection/claim-kind/admissibility change it; freshness = `created_at` − `captured_at` vs `limits.max_age_s` |
| **G3 re-check and drift** | real temp git repo: a sealed receipt re-checks current; editing a tracked file reports `artifact_drifted` with the changed path and blocks acceptance while preserving the sealed state; the missing-root path is "unavailable", not a pass |
| **G4 collect** | a real argv runs in a trusted workspace (T2, exit/duration/hashes/captured_at), seals the receipt and derives `verified`; a spawn failure is `unavailable`/`tool_unavailable`; duplicate evidence ids and a sealed receipt are refused; the argv secret-shape is refused; the runner is argv-only with an env allowlist and output caps |
| **G5 signing and export** | minisign sign→verify; a one-byte tamper fails; the key store generates + explicitly trusts; an unknown key id is `receipt_key_unavailable` (503); `secret_key_path` is now a **400 unknown field**; DSSE signs the exact payload bytes and verifies over PAE; unsigned export is `signatures: []`/`signed:false`; SVR for every state; **no VSA** |
| **G6 evidence tiers** | ACP turn T4, engine argv T2, imported CI T1 (external producer + artefact binding required), terminal T3 (truncated recording cannot pass), imported computer-use T3 (an `effect_verified` action without pre/post digests is refused); a waiver never promotes; index/LSP never evidence |
| **G7 git notes** | attach→read-back round trip; the note is strict JSONL on `refs/notes/receipts` with `--no-separator`; a second attach appends (never `-f`); a lost-update read-back retry surfaces `receipt_notes_conflict`; the notes-head signature is reported separately; a dirty/worktree receipt is refused |
| **G8 contract and storage** | contract **revision 9**: **101 route templates, 267 goldens, 108 error codes**; bindings regenerated and drift-checked; `receipts/index.jsonl` lifecycle events; startup reconciliation turns an open collect into `partial/collection_interrupted`; temp→fsync→rename writes; malformed rows counted, not painted; `sealed_at` from the recorded seal |
| **G9 UI parity** | the Receipts list, verified detail and contradicted detail are Playwright captures with aria snapshots + axe (WCAG 2.2 AA tags) in **Chromium and WebKit**, plus a keyboard journey (open → verify → export → re-check → attach) |
| **G10 no colour-only / no fabricated verdict** | status = icon + word + tone with the word in the accessible name; only the exact lowercase engine state is known; `verified`/accepted only through the engine's acceptance gate; counted coverage with denominators; copy test bans confidence/probability wording |
| gates | `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`, `cargo test --workspace`, `cargo test -p codedond --test receipts`, contract goldens, bindings check, `cargo deny`, DAG, licence gate, THIRD_PARTY, `pnpm typecheck/lint/test/playwright` |

---

## 1. `receipt/2`, the dual reader and the derivation corrections

`crates/receipt` is re-organised as **receipt/2 write, receipt/1 read**:

| module | role |
| --- | --- |
| `model.rs` | receipt/2 types: `ClaimKind` (11 values, closed on write), per-evidence `captured_at`/`required`/`output_truncated`, baseline suite pin, `checks[]` plan, `admissibility` **inputs** (`AdmissibilityFacts`), `collection`, `sealed`, `recheck`, `limits`, structured `not_run`/`unverified`/`contradictions`, `tally`, note link, validation |
| `v1/` | the shipped receipt/1 schema and its legacy derivation, kept so a stored v1 seal still verifies; its `matches` now compares the **whole** verdict (D1) |
| `document.rs` | schema dispatch (`receipt_schema_unsupported` for anything else), v1 upcast for display with named limitations, verification facts and digests |
| `verdict.rs` | receipt/2 derivation: nine rules, five states, actionable rows, per-kind floors, tally |
| `admissibility.rs` | undercutters read only declared facts + subject/evidence bindings (never the stored verdict) |
| `recheck.rs` | the third fact: drift, signature status, the acceptance gate |
| `export.rs` | Statement v1 + DSSE + SVR, predicate by schema, no VSA |
| `sign.rs` | minisign over the stored bytes / the DSSE PAE, key material as text |

**Self-containment (D2).** The collector's admissibility facts moved to a top-level
`admissibility` block; the stored `verdict.admissibility` is derived output. `derive` reads
`evidence[].captured_at`, `required`, the subject bindings, `claim`, `checks`, `limits`,
`collection` and the declared facts — never `receipt.verdict`. The property test
(`crates/receipt/tests/derive_self_containment.rs`) mutates every stored-verdict block 300 times
with a seeded LCG and the derivation does not move; it then mutates the inputs and it does.

**Widened comparison (D1).** `verify` compares the whole `Verdict` (state, coverage details,
reasons, unverified rows, contradictions, freshness, tally, independence, admissibility, prose
flag) and reports **both** canonical digests. Editing a display field is now a mismatch.

**Per-kind floors (D4).** security/provenance → T1; exists/licence/review → T3; test/behaviour/
regression/performance/spec/build → T2; T4 caps, T5 never counts. A human T3 run can no longer
carry a security claim to `verified`.

**Actionable rows.** `coverage.not_run[]` and `verdict.unverified[]` are objects carrying
`check_id`, `why`, `what_would_verify`, `estimate_s` and (for `unverified`) an `owner` from the
closed `rerun|tool|human|collector` set, populated from the check plan the collector stored. The
UI renders them sorted by cost-to-verify; nothing is invented in TypeScript.

**Closed reason vocabulary.** 28 codes (the 23 shipped + `collection_interrupted`,
`artifact_drifted`, `suite_drifted`, `signature_trust_unknown`, `verifier_unavailable`), each with
a severity and an action class (`re-run`, `independent check`, `install/repair`, `repair evidence
path`, `human decision`, `inspect`).

**receipt/1 stays readable, never writable-by-accident.** The reader upcasts for display and says
what v1 could not record (`limitations`): no actionable rows, no per-evidence capture times, no
suite pin. Verification of a v1 document runs the v1 derivation and compares the v1 verdict; the
export keeps `…/task-receipt/v1`.

---

## 2. Verification: three facts, never merged

| fact | produced by | wire | UI |
| --- | --- | --- | --- |
| recorded seal | the document | `stored_verdict_digest`, `sealed.sealed_at`, evidence rows | "Recorded seal: the stored verdict is the derivation (sha256 …)" |
| re-derived verdict | `codedon-receipt` | `matches_stored`, `derived_verdict_digest`, `derived` | "Re-derived verdict: …" |
| re-checked world | engine + git + key store | `recheck {checked_at, root_available, artifact_match, suite_match, commit_state, signature, drift}` | "Re-checked world: current / not current / not re-checked" |

`acceptance.accepted` is true only when the derived state is `verified` **and** the seal matches
**and** a re-check exists **and** it is current (`root_available`, artefact match, suite not
different, commit present, signature not invalid). The word "Verified" is painted only through that
gate; a verified-but-drifted receipt keeps its historical state and shows the drift banner. A
signature is verified for the facts and **never** changes the verdict; a valid-but-untrusted key is
informational (`signature_trust_unknown`).

The workspace marker directory `.codedon/` is excluded from the git dirty check (the engine writes
it into a registered workspace; without the exclusion every receipt would be permanently "dirty"
and no commit receipt could ever be attached).

---

## 3. Signing, trust and export

- **minisign 0.10.0 / minisign-verify 0.3.0** (already in the lock): the secret is read from the
  engine's key store as text; the crate never opens a path.
- **The D6 fix:** `POST /sign` takes `key_id`, never a path. A request carrying
  `secret_key_path` is a **400 `invalid_json` unknown field**; an unknown key id is **503
  `receipt_key_unavailable`**. Generated keys start **untrusted**; trust is an explicit action.
- **Key store:** `<data-dir>/receipts/keys/` with `keys.json` (public metadata only) and one
  `0600` secret file per key. It is an honest file-backed TOFU store; the OS-keychain
  implementation (`keyring-core`) is not in this build's locked graph and is **not claimed** — see
  the no-cut ledger.
- **DSSE:** the statement bytes are serialised once, the payload is base64 of those bytes, and the
  signature is over `PAE("application/vnd.in-toto+json", payload)`. Verification decodes the payload
  once and verifies exactly those bytes. The `sig` is the base64 minisign box text; `keyid` is the
  minisign keynum hex. The unsigned export is valid and honest (`signatures: []`, `signed:false`).
- **No VSA, SVR always:** the SLSA VSA is removed (the shipped body was not v1-conformant and
  codedon has no SLSA level to assert). SVR v0.2 `properties[]` (strings) is emitted for every
  state, with `verifier.id`, `verifier.policies` and `timeCreated`.
- **Receipt signature vs DSSE signature:** the receipt's own `signing` block covers the stored
  receipt bytes with `signing` reset; the DSSE signature covers the statement. Both can be present
  and the UI shows both; neither promotes the verdict.

---

## 4. Routes — contract revision 9

**18 receipt routes** (was 6; **101 route templates** total):

| | route | notes |
| --- | --- | --- |
| read | `GET /v1/receipts` | server filters (`status`, `workspace`, `search`, `limit`, `cursor`), real chip counts, unreadable count |
| dispatch | `POST /v1/receipts` | capture subject (git + manifest), suite pin, optional settled turn T4 evidence, check plan |
| read | `GET /v1/receipts/{id}` | raw document + v2 view + derivation + three facts + attachments |
| delete | `DELETE /v1/receipts/{id}` | audited in `index.jsonl` |
| action | `POST /v1/receipts/{id}/collect` | argv plan + imported evidence; sealed → 409 |
| action | `POST /v1/receipts/{id}/recheck` | workspace manifest + suite + commit + signature |
| read/action | `POST /v1/receipts/{id}/verify` | body `{recheck}`; seal comparison + digests |
| export | `POST /v1/receipts/{id}/export` | Statement + DSSE + SVR, optional `key_id` |
| action | `POST /v1/receipts/{id}/sign` | `{key_id}` from the local store |
| read/write | `GET|POST /v1/receipts/{id}/attachments` | JSONL notes; attach never pushes |
| key store | `GET|POST /v1/receipts/keys`, `POST …/keys/{id}/trust`, `DELETE …/keys/{id}` | public halves, explicit trust |
| notes | `GET /v1/receipts/notes?workspace=`, `POST …/notes/fetch`, `POST …/notes/push` | explicit fetch into a temp ref + `cat_sort_uniq` merge; explicit push; conflict state |

**16 error codes** added (108 total): `receipt_sealed`, `receipt_evidence_duplicate`,
`receipt_collect_failed`, `receipt_collect_timeout`, `receipt_artifact_drifted`,
`receipt_schema_unsupported`, `receipt_signature_invalid`, `receipt_signature_untrusted`,
`receipt_key_unavailable`, `receipt_key_locked`, `receipt_notes_unavailable`,
`receipt_notes_conflict`, `receipt_commit_not_found`, `receipt_too_large`,
`receipt_subject_too_large`, `receipt_recheck_unavailable`.

**Storage.** `<data-dir>/receipts/<id>.json` is written temp → `fsync` → rename after a `validate()`
and an 8 MiB cap; `<data-dir>/receipts/index.jsonl` is append-only (`created`, `collect_started`,
`collect_finished`, `sealed`, `reveified`, `signed`, `attached`, `exported`, `deleted`,
`collect_interrupted`). Startup reconciliation reads it and turns an open collect into
`collection.state=interrupted` → `partial/collection_interrupted`. The SQLite `receipts_index` row
remains the query projection; the files are the truth.

---

## 5. Evidence sources and tiers

| source | kind | tier | how it enters |
| --- | --- | --- | --- |
| engine argv (bounded, no shell) | test/build/command | **T2** | `collect` |
| ACP turn | agent_turn | **T4** | `POST /receipts` from the latest settled turn |
| imported CI | test/build/command | **T1** only with producer role `external` + artefact binding | `collect {import}` |
| terminal session | command | **T3** at best; a truncated recording is `unknown` | `collect {import}` |
| imported computer-use bundle | ui_action | **T3**, labelled imported; `effect_verified` requires pre/post digests | `collect {import}` |
| approval/waiver | approval | never promotes (except as the evidence of a `review` claim) | request/UI |
| index / LSP diagnostics | — | **never evidence** | not admitted by any path |

Subject capture is the change, not the transcript (D5 fix): the git commit/tree/base from the
argv-only git reader, and the artefact digest over the core walker + streaming digest manifest
(20,000-file cap, 16 MiB prefix-hash rule named in `limitations`, ≤500 materials). A receipt created
from an agent turn records the *workspace* subject and the turn as T4 evidence.

**Collect runner:** argv-only (`Command::new(argv[0])`), cwd confined to the trusted workspace, env
allowlist + env digest, 900 s default timeout (max 1 h), 4 MiB stdout/stderr caps with whole-stream
hashes and a bounded tail, spawn failure/timeout → `errored`, nonzero exit → `failed`, credential
shapes in argv refused, one collect at a time and the whole action audited.

---

## 6. Git notes

- `refs/notes/receipts`; one JSON line per attachment (`codedon.dev/repo-note/1`) built from the
  engine's record plus the receipt sha256, verdict, commit, key id and line sha.
- `git notes append --no-separator -F -` on stdin (no temp file); the note is read back and the line
  must be present (one retry, then `receipt_notes_conflict`).
- **Only commit-bound receipts:** a worktree receipt (`dirty:true`) is refused; the commit must
  exist. The engine never runs `notes add -f`.
- Fetch is a temp ref (`refs/notes/receipts.remote`) + `-c notes.mergeStrategy=cat_sort_uniq notes
  merge`; push is explicit and a rejection becomes the conflict state with the fetch+merge+push
  sequence. The notes-head signature is read from the raw commit so "present but unverifiable" is
  distinguishable from "unsigned"; the durable proof is the receipt's own signature, stated in the
  response and the UI.

---

## 7. The UI

**Receipts activity** (5th destination, `◈`): the list pane and the detail inspector.

- **List:** seven filter chips as a `ToggleButtonGroup` (radio semantics) with the engine's real
  counts, a `SearchField` (`/` focuses it), a `ListBox` of rows (status badge = icon + word + tone,
  claim, kind, commit 8-hex or `worktree`, age, workspace, evidence count, counted coverage,
  signature/attachment/re-check glyphs in words) and the counted unreadable-file note.
- **Detail:** five sections in the old order — Claim, Evidence (a `Table` with real column headers;
  failed rows tinted **and** marked), Provenance, Baseline, Verdict (a 24-segment bar that is
  `aria-hidden` next to the counted text, independence/freshness/tally/admissibility, the three
  facts) — then the **Not-verified panel** (unverified rows, not-run rows, contradictions with both
  sides, then non-info reasons; sorted by cost; `why · what would verify it · ~estimate · owner`),
  the fail block (gate NOT accepted, both sides, no winner), limitations, signature & attestation
  (with the export dialog: four plain-language format rows incl. what each does *not* prove; signed
  export uses a trusted key), attachments (notes head, JSONL records, the caution line), the
  re-check (drift banner), and raw JSON behind a disclosure with a 2 MiB guard.
- **Actions:** Verify seal, Re-check workspace, Collect, Export (dialog), Attach to commit, Sign —
  each an explicit engine call; results land in one `role="status"` live region, failures in
  `role="alert"`.
- **Tests:** 20 pure view-model tests (status mapping incl. unknown/capitalised states, draft never
  green, filter counts, coverage denominators, estimate labels, Not-verified ordering, both sides,
  signing/attachment/re-check labels, export format rows, banned wording) and the Playwright
  captures. The Tauri allowlist gained 8 receipt commands and the generated `commands.json` was
  regenerated (13 receipt commands total).

---

## 8. Gates, with the commands

| gate | command | result |
| --- | --- | --- |
| format | `cargo fmt --all --check` | clean |
| lint | `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| workspace tests | `cargo test --workspace` | green |
| receipt crate | `cargo test -p codedon-receipt --features sign` | **76 lib + 3 self-containment + 22 fail-closed** |
| engine receipt lifecycle | `cargo test -p codedond --test receipts` | **5 real-binary tests** (collect/verify/recheck drift, keys/sign/trust/export, git-notes attach, delete/unreadable, restart reconciliation) |
| contract | `cargo test -p codedon-api --test contract` | revision 9, **267 goldens**, 8 tests green |
| bindings | `pnpm bindings:check` | drift-free |
| deny | `cargo deny check` | advisories/bans/licenses/sources |
| DAG | `python tools/check_dag.py` | 13 crates, every edge downward |
| licences | `pwsh tools/check-licence-gate.ps1` | green |
| THIRD_PARTY | `python tools/gen_third_party.py --check` | drift-free |
| UI | `pnpm typecheck && pnpm lint && pnpm test && pnpm exec playwright test` | **184 Vitest**; full Playwright **62 passed / 2 skipped** in Chromium + WebKit, including the three receipt captures with zero axe violations and the keyboard journey |

---

## 9. The no-cut ledger (what B2 did not land, and who owns it)

| old surface / decision | status in B2 | owner |
| --- | --- | --- |
| receipt list / detail / fail surfaces, export, verify, collect, re-check, attach, sign | landed with parity captures | B2 |
| receipt/2 model, dual reader, per-kind floors, actionable rows | landed | B2 |
| DSSE + in-toto Statement v1 + SVR, minisign, TOFU key store | landed (`keyring-core` deferred, see below) | B2 / B7 |
| git-notes JSONL attach, fetch/merge/push, conflicts | landed | B2 |
| **OS keychain** (`keyring-core` + native stores) | **not landed**: the crate is not in this build's locked graph; the file-backed store under the engine data dir (0600 secrets, explicit trust) is the shipped implementation and is labelled as such, never as a keychain | B2b |
| **computer-use driver** (native, architecture C1) | **not landed**: B2 ships the import contract + tier cap; the UI badge says "imported" | computer-use phase |
| **SLSA VSA** | **never emitted** (no SLSA level; SVR instead) | not planned |
| **Sigstore / transparency log** | deferred with the research's named trigger | deferred |
| SSH signing profile for receipts | deferred (git-notes commit signing uses git's own SSH support) | deferred |
| checked-in TS bindings for the receipt **views** | the receipt document stays opaque and the detail views are mirrored in `src/lib/receipts/types.ts` with the contract goldens as the source of truth; a divergence is caught by the contract gate and the Playwright captures, not by a generated type file | B2b (extend `bindings.rs`) |
| jobs/workflows/sandbox receipts | phase B3 | B3 |
| release receipt policy | phase B7 (the engine + `verified` gate exist) | B7 |

## 10. Honest limits and open items

1. **One OS executed here.** Every Rust and UI gate ran on this Windows host; macOS execution is CI
   plus the WebKit Playwright proxy. The code paths are platform-generic except the file-store
   permissions note.
2. **Key store != OS keychain.** The architecture's S3 target is the OS credential store. This build
   has no `keyring-core` in the lock, so the engine uses a private directory store (0600 on Unix,
   the data directory's ACL elsewhere) and says so. Receipts verify without the secret; losing the
   store loses the ability to sign, never to verify.
3. **Receipt-view TS types are mirrored.** The Rust contract is the source; the TS view types are
   hand-maintained in one file. The generated bindings cover the shell's other domains. Extending
   `crates/api/src/bindings.rs` with receipt projections is the follow-up that closes this.
4. **Re-check cost** is an explicit action (a full manifest walk); a 20k-file tree is capped and its
   cost is reported, never run on open.
5. **Collect runs real commands from argv.** It is gated on a trusted workspace, an explicit user
   action, the env allowlist, the secret-shape refusal and the audit event; it is never triggered by
   an agent or a watcher.
6. **Notes are not fetched by default** (git's own behaviour): the UI reports the refspec and offers
   an explicit fetch; a fresh clone shows the receipt as "not attached here", not as missing data.
7. **The two-writer race** is covered by the read-back + retry + `receipt_notes_conflict` path and an
   append-only JSONL line; a truly simultaneous two-engine write is not exercised (one engine per
   data directory by design).
8. **Playwright worker count.** The B2 captures add ten tests to the suite. At this host's default
   worker count (one per core, two projects) WebKit intermittently timed out on unrelated IME/palette
   tests under parallel load; `playwright.config.ts` now bounds the pool at four workers and the full
   suite is deterministic (**62 passed / 2 skipped**, repeated). No assertion was relaxed.
9. **`bindings:check` runs after the commit.** Without arguments it regenerates the bindings and fails
   if `git diff` is non-empty, so it cannot pass while the regenerated `commands.json` is still
   unstaged; the pre-commit run of `bindings:export` is the drift-free artifact and the check was
   re-run green on the committed tree.

## 11. File map

**Receipt crate:** `crates/receipt/src/{model,verdict,admissibility,recheck,export,sign,document,reason,lib}.rs`,
`src/v1/{mod,model,verdict,admissibility}.rs`, `tests/{fail_closed,derive_self_containment}.rs`,
fixtures in `tests_support.rs`.

**API:** `crates/api/src/receipts.rs` (38 types), `routes.rs` (+12), `error.rs` (+16 codes),
`contract.rs` (revision 9), `tests/support/fixtures.rs` (+30 cases), `contract/v1/*`.

**Engine:** `crates/engine/src/receipts/{mod,collect,git,keys,subject}.rs`,
`src/http/receipts.rs` (18 handlers), `src/http/mod.rs` (mounts), `src/serve.rs` (reconciliation),
`tests/receipts.rs` (5 real-binary tests), `tests/agents.rs` (updated step-10 receipt assertions).

**UI:** `src/lib/receipts/{types,view}.ts`, `src/lib/receipts/__tests__/view.test.ts`,
`src/components/receipts/{ReceiptsView,ReceiptDetail}.tsx`, `src/components/{ActivityBar,AppShell}.tsx`,
`src/lib/model/shellReducer.ts`, `src/lib/api/commands.ts`, `src/components/shell.css`,
`src-tauri/src/commands/{agents,allowlist,mod}.rs`, `src-tauri/capabilities/main.json`,
`src-tauri/tests/bindings.rs`, `e2e/{receipts.spec.ts,receiptFixtures.ts,bridge.ts}`.

**Docs:** this file, `README.md`, `docs/PARITY.md`.
