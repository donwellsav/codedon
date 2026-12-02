# Phase B2 stack research — receipts UI and the evidence lifecycle: list/detail/fail surfaces, exports (in-toto/DSSE, minisign), dispatch/collect, git-notes attachment, evidence sources and claims

*Research record. Written 2026-12-02. Scope: **Phase B2** of [`../PARITY.md`](../PARITY.md) — the
old product's `receipts`, `receipt-detail` and `receipt-fail` captures; receipt/1 → receipt/2
schema and verdict work needed to render them honestly; minisign signing, the DSSE/in-toto export,
git-notes attachment, dispatch/collect from the step-9/step-10 evidence sources, and the
verification/claims distinction. Governing decisions are
[`../rebuild-core-architecture.md`](../rebuild-core-architecture.md) §6.8 A6 ("receipts are
derived, never authored; agent prose is never evidence"), §7.4 (computer-use evidence trail),
§8.6 (receipts: file per receipt + append-only index, sealing, unsigned-is-valid, VSA guard),
§8.7 S3 (OS keychain for secrets), §9.5 (minisign updater key family) and §14 · Phase 2 ("receipts
wired to real evidence sources"). PARITY's no-cut gate applies to this phase: the three captures
must be ported and asserted, not approximated.*

**This document changes no application code and no governing document.** It is a decision input:
recommendation, exact pins, measured evidence, risks, B2 gates, and a numbered list of proposed
edits to PARITY/architecture/contract (proposed, **not applied**).

Evidence tags are the architecture document's own: `[VERIFIED]` = checked against published
metadata, a spec, or a source file, and the check is named; `[MEASURED]` = a number produced by a
command on this machine and quoted with the command; `[PAIR]` = read from a source document, path
cited; `[INFERENCE]` = engineering judgement from the evidence; `[PLANNED]` = decided but not yet
true of code; `[UNVERIFIED]` = assumed and must be discharged at the B2 gate named.

**Reference convention.** An unqualified `§n.m` is `docs/rebuild-core-architecture.md`. "Old repo"
means `D:\ai projects\storytold\scraplibrary` (head `6e54f520`); "old research" is that repo's
`docs/receipt-{design,standards,implementations,uncertainty}.md` plus `docs/receipts.md`;
"old code" is the checkout at `D:\ai projects\storytold\_research\codedon` (`engine/src/receipt.rs`,
`desktop/gpui/src/receipts.rs`, `engine/tests/receipts.rs`) used read-only for shapes. "This §n.m"
means this document. The new repo is at scaffold step 10 (head `52d582f`); B1's crate was being
written concurrently in the same worktree while this was read — no B1 file was modified by B2.

---

## 0. The stack in one page

| layer | chosen | version (2026-12-02) | licence | why in one line |
| --- | --- | --- | --- | --- |
| receipt schema | **`codedon.dev/receipt/2`**, read-compatible with `receipt/1` (dual reader, writes only v2) | new | MIT OR Apache-2.0 | restores the machine-readable "what is missing / what would verify it / how long" rows the old UI renders, plus `captured_at`, per-kind floors and a workspace id; v1 cannot express them without the UI inventing content |
| verdict engine | **pure `codedon-receipt`**, nine rules, five states, no probability; corrected so `derive` reads the receipt, never the stored verdict | crate bump | MIT OR Apache-2.0 | the only producer of a state; the current crate swallows tampering in `verdict.reasons`/`freshness` (§3.3 defects D1–D4) |
| verification model | **three separate facts**: recorded seal · re-derived verdict · re-checked evidence (workspace hash / suite hash / commit / signature trust); `verified` shows only with the third fact current | — | — | "a signature proves who authored it, not that it is correct"; workspace drift is a finding, not a stale badge |
| receipts list/envelope | **in-toto Statement v1 + DSSE**, hand-rolled (~60 lines, no crate) | Statement `https://in-toto.io/Statement/v1`; DSSE **v1.0.2** (2024-05-10) | Apache-2.0 (in-toto spec), MIT (ours) | stable, tiny, byte-exact; `in-toto 0.4.0` / `dsse 0.1.7` crates are stale on the signing path (§8.5 old research) |
| predicate | **`codedon.dev/attestation/task-receipt/v2`** (v1 receipts still export v1) | new URI | MIT OR Apache-2.0 | an incompatible `unverified[]` shape forces a predicate-type bump; in-toto's parsing rules make that the honest move |
| non-verified verdict export | **SVR v0.2 `properties[]` for every state, including `verified`** | `https://in-toto.io/attestation/svr/v0.2` | Apache-2.0 | codedon does not assess a SLSA level; a VSA requires `verifiedLevels` and is the wrong predicate for this claim (§5.4) |
| VSA | **not emitted in B2** | `https://slsa.dev/verification_summary/v1` (SLSA v1.2, approved 2025-11) | — | emitting `PASSED` without a level is either invalid or a level claim we cannot support; no VSA is better than a false one |
| signing | **minisign** `0.10.0` sign / `minisign-verify` `0.3.0` verify, already in `Cargo.lock` | MIT / MIT | — | offline, one file, Ed25519 nonce-hashed, same key family as the updater manifest (§9.5); no network, no CA, no TUF |
| signing keys | **OS keyring**: `keyring-core` + native stores; no key path in an API body | `keyring-core 1.1.0`, `windows-native-keyring-store 1.1.0`, `apple-native-keyring-store 1.0.3`, `zeroize 1.9.2` | MIT OR Apache-2.0 | architecture S3 already decided the OS credential store; a user-supplied path in `POST /sign` is an arbitrary-file-read surface (today's route does exactly that) |
| DSSE signatures | **minisign signature box over the PAE**, `keyid` = minisign keynum hex, `sig` = base64 of the box text; payload bytes verified as transmitted (never re-serialised) | — | — | DSSE is algorithm-agnostic; the box is self-describing; the rule "verify the bytes you were given" is DSSE's own security requirement |
| trust | **local TOFU keyring** (public keys in SQLite, labelled; explicit "trust this key") — no Sigstore, no transparency log | new table | — | a receipt carries its own public key, so a valid signature without a pinned key proves only self-consistency; the UI must say so |
| git attachment | **argv-only `git`**; notes ref **`refs/notes/receipts`**; note = **JSONL** of attachment records; merge with `notes.mergeStrategy=cat_sort_uniq`; receipt signature is the durable proof, a signed notes commit is best-effort | git **2.54.0.windows.1** [MEASURED]; minimum 2.34 for SSH-signed commits | GPL-2.0 (git, invoked, not shipped) | the only way to attach signed evidence to an existing commit without rewriting it; JSONL is what makes the built-in merge strategy safe and idempotent |
| dispatch/collect | engine-run bounded argv (`std::process`, no shell) = **T2**; ACP turn = **T4**; terminal session = **T3 at best**; imported CI = **T1**; computer-use import = **T3**; index/LSP never evidence | new engine module | MIT OR Apache-2.0 | each source has a different authority; the receipt must record which one it is, not average them |
| UI | **React 19.3.1 + `react-aria-components` 1.22.1 + `@tanstack/react-virtual` 3.14.31 + CodeMirror 6 JSON** (all already pinned) | RAC current is 1.23.0 — the pin is kept | MIT / Apache-2.0 / MIT | the list/detail/fail captures are RAC `ListBox`/`ToggleButtonGroup`/`Table`/`Dialog`/`Disclosure` work, not new UI dependencies; CM6 is the only viewer that handles an 8 MiB evidence JSON without a new dependency |
| tests | Vitest 5.1.2, Playwright 1.65.2, `@axe-core/playwright` 4.14.1 (pinned) | — | MIT/Apache-2.0 | pure view-model tests + aria snapshots + axe + keyboard journeys, as step 6/7/9 established |
| contract | **schema revision 8** (additive: 10 receipt routes, ~20 types, ~12 closed error codes, bindings regen) | `/v1` | — | the golden/bless gate is the mechanism; receipt wire types stay opaque JSON for the document |
| storage | **file per receipt + append-only `receipts/index.jsonl`** (events) + existing `receipts_index` SQLite projection | — | — | architecture §8.6 already specifies this; today only the file + a row exist, so there is no lifecycle record and `sealed_at` is a file mtime |

**Three findings that change decisions rather than confirm them** (the "three surprising decisions",
expanded in §10):

1. **B2 must bump the schema to receipt/2 — a one-line "port as-is" is not honest.** The shipped
   `receipt/1` collapsed the old product's actionable rows (`coverage.not_run[]` and
   `unverified[]` objects with `check_id`/`why`/`what_would_verify`/`estimate_s`/`owner`) into
   `Vec<String>`, dropped `evidence.captured_at`, dropped the per-kind independence floors and the
   baseline suite pin. The old detail surface's whole point — "what was not checked, why, and what
   would verify it" — is therefore not renderable from a receipt/1 document. Reconstructing that
   copy in the UI would be the exact "UI authors the verdict" failure A6 forbids. B2 is a dual
   reader (receipt/1 still lists/verifies/exports; all new receipts are receipt/2) and a new
   predicate type.
2. **"Verified" is not one fact; B2 splits it into recorded / re-derived / re-checked — because the
   current crate's verify does not detect several kinds of tampering.** `derive` reads
   `receipt.verdict.freshness` and `receipt.verdict.admissibility` (the stored verdict it is
   supposed to check), and `DerivedVerdict::matches` ignores `reasons`, `unverified`,
   `contradictions`, `freshness` and the coverage detail sets — so editing those fields still
   returns `matches_stored: true` (§3.3 D1–D3). And nothing re-hashes the workspace: a receipt
   sealed against a tree that has since changed still displays its old green badge. B2's verify is
   three facts and the UI shows all three; workspace/suite/commit drift is its own state.
3. **Git notes are an append-only JSONL channel whose durable proof is the receipt's signature, not
   the notes commit.** Measured: merges create an unsigned notes commit (so a signed ref head does
   not survive the first merge); notes are not fetched by default; `cat_sort_uniq` merges JSONL
   lines correctly and idempotently; `commit --amend` copies a note only with
   `notes.rewriteRef`, rebase orphans it; and a repo with `gpg.format=ssh` but no
   `allowedSignersFile` reports `%G?=N` with no output, i.e. indistinguishable from unsigned. So B2
   attaches only commit-bound receipts, stores one JSONL record per attachment, verifies the
   receipt's own minisign signature, and reports notes-commit signature state separately as
   best-effort. **Also:** the export drops the SLSA VSA entirely (SVR only) — the current VSA body
   is not conformant to `verification_summary/v1` (no `resourceUri`, no `verifiedLevels`), and
   codedon has no SLSA level to assert.

---

## 1. Method

1. Read `docs/PARITY.md` (B2 row, no-cut gate), `docs/DECISIONS.md`, `§6.8`, `§7.4`, `§8.6`, `§8.7`,
   `§9.5`, `§14` step 10 / Phase 2, `§13` (A6, S3, P6, V6), the step-4/6/9/10 research records and
   `docs/scaffold-step10-evidence.md` (§6, §13.2), plus `contract/v1/{VERSION,CHANGELOG.md}`.
2. Read the old product's receipt surfaces from code and docs: `docs/receipt-design.md`,
   `docs/receipt-standards.md`, `docs/receipt-implementations.md`, `docs/receipt-uncertainty.md`,
   `docs/receipts.md`, `docs/gpui.md` §Receipts, `_research/codedon/engine/src/receipt.rs`
   (verdict/summary/validation shapes), `engine/tests/receipts.rs`, `desktop/gpui/src/receipts.rs`
   (list/filter/detail/not-verified/signing/gate strings), `tools/scraplib.py` (`claims`).
3. Read the new repo's actual seams: `crates/receipt/src/**`, `crates/engine/src/receipts.rs` and
   `http/receipts.rs`, `crates/api/src/receipts.rs` + `routes.rs`, `crates/agents/src/evidence.rs`
   and `observer.rs`, `crates/terminal/src/client.rs` (`SnapshotView`/`TranscriptView`),
   `crates/storage/src/write.rs` (`ReceiptIndexRecord`), `apps/codedon/src-tauri/src/commands/**`,
   `apps/codedon/src/components/**`, `contract/v1/golden/{Routes,ErrorCodeVocabulary}.json`.
   **No new-repo file was modified.**
4. Queried current publication state (2026-12-02) for every candidate: crates.io API / sparse index
   (`minisign`, `minisign-verify`, `keyring-core`, `sigstore`, `ssh-key`), npm registry
   (`react-aria-components`, `@tanstack/react-virtual`), and the primary specs fetched in full:
   DSSE v1.0.2 protocol/envelope, in-toto Statement v1, in-toto SVR v0.2, SLSA v1.2 VSA.
5. Measured Git notes behaviour on this host with argv-only git in a throwaway repository under
   `%TEMP%` (no repo file touched): custom ref, append separators, note blob bytes, absent refs,
   duplicate add, 1 MiB note, signed notes commit, clone/fetch/push, non-fast-forward + safe
   fetch + `cat_sort_uniq` merge, verify without allowed signers, amend/rebase notes rewriting,
   empty repo. Recorded in §11.

---

## 2. Version table

### 2.1 Chosen (all in the new repo's existing policy unless marked "new")

| crate / asset | version | licence | evidence | note |
| --- | --- | --- | --- | --- |
| `minisign` (sign) | `=0.10.0` (2026-09-25) | **MIT** | crates.io API `max_stable_version 0.10.0` [VERIFIED 2026-12-02]; already in `Cargo.lock` | Ed25519; **prehashed signatures are the default** (BLAKE2b-512 over the payload, then Ed25519); signer is non-deterministic (random z) — never hash a signature for identity |
| `minisign-verify` (verify) | `=0.3.0` (2026-09-25) | **MIT** | crates.io API [VERIFIED] | already in `Cargo.lock`; no external deps; same family as the updater manifest |
| `keyring-core` | `=1.1.0` (2026-11-20) | **MIT OR Apache-2.0** | sparse index [VERIFIED]; step-4 research §2 decision | facade-free core; product compiles only the native stores it ships |
| `windows-native-keyring-store` | `=1.1.0` | MIT OR Apache-2.0 | step-4 research §2 [VERIFIED crates.io 2026-12-02] | Windows Credential Manager |
| `apple-native-keyring-store` | `=1.0.3` | MIT OR Apache-2.0 | step-4 research §2 | macOS Keychain |
| `zeroize` | `1.9.2` (already in tree) | MIT OR Apache-2.0 | `Cargo.lock` | secret material in sign is zeroized |
| DSSE | **v1.0.2, 2024-05-10** | spec (Apache-2.0 repo) | raw `secure-systems-lab/dsse` `v1.0.2/{protocol,envelope}.md` [VERIFIED] | PAE is `DSSEv1 SP len(type) SP type SP len(body) SP body`; payload bytes verified as transmitted |
| in-toto Statement | **v1** | spec | raw `in-toto/attestation` `spec/v1/statement.md` [VERIFIED] | `_type: https://in-toto.io/Statement/v1`; subject digest-only |
| in-toto SVR | **v0.2** | spec | raw `spec/predicates/svr.md` [VERIFIED] | `verifier.policies` is required ([] allowed); `properties[]` |
| SLSA | **v1.2** (approved 2025-11) | spec | slsa.dev `spec/v1.2/verification_summary` [VERIFIED] | VSA v1 needs `resourceUri` + `verifiedLevels`; **not emitted** |
| git (invoked, never shipped) | **2.54.0.windows.1** measured; minimum **2.34** for `gpg.format=ssh` commit signing | GPL-2.0 (user's binary) | `git --version` [MEASURED]; git-notes exists since 1.6.1; notes refs since 1.7.2 | argv-only; no libgit2 |
| `react` / `react-dom` | `=19.3.1` | MIT | `apps/codedon/package.json` | already pinned |
| `react-aria-components` | `=1.22.1` (current 1.23.0) | Apache-2.0 | package.json; npm `latest` 1.23.0 [VERIFIED] | keep the pin; RAC 1.23 pulls react-aria 3.54/react-stately 3.52 and buys nothing B2 needs |
| `@tanstack/react-virtual` | `=3.14.31` (current same) | MIT | package.json; npm [VERIFIED] | 200-row list + evidence table virtualization |
| CodeMirror JSON viewer | `@codemirror/lang-json =6.0.2`, plus state `6.7.6` / view `6.44.2` | MIT | package.json | the raw-JSON viewer; no new dependency |
| UI tests | Vitest `5.1.2`, Playwright `1.65.2`, `@axe-core/playwright 4.14.1` | MIT/Apache-2.0 | package.json | same gates as step 6/7/9 |
| contract | **schema revision 8** | — | `contract/v1/VERSION` (currently 7), `CHANGELOG.md` | additive routes/types/error codes only |

New first-party code: `crates/receipt` v2 model/verdict/export additions, an engine
`receipts/{store,collect,git,keys}.rs` layer, contract revision 8, and the web UI's
`src/lib/receipts/**` + `src/components/receipts/**`.

### 2.2 Evaluated and rejected, or explicitly deferred

| candidate | version (2026-12-02) | licence | verdict |
| --- | --- | --- | --- |
| **Sigstore / cosign keyless** (Fulcio + Rekor v2 + TUF roots) | `sigstore 0.15.1` (2026-11-22), Apache-2.0 | Apache-2.0 | **deferred with a named trigger**: needs network, OIDC, TUF root refresh and a transparency log; Rekor v2 is GA (2025-10) but buys transparency the app cannot verify offline. Trigger: the first receipt a third party must verify *without* trusting the user's key (unchanged from step-10 E135) |
| Sigstore **key** mode (`sigstore` bundle, cosign-generated encrypted keypair) | `sigstore 0.15.1` | Apache-2.0 | **rejected for B2**: a large dependency tree (reqwest/oci-client/tough/openssl or aws-lc) for a signing mode minisign already covers offline; revisit only with the keyless trigger |
| **VSA export** (`slsa.dev/verification_summary/v1`) | SLSA v1.2 | spec | **rejected**: codedon's verdict is not a SLSA level; the current `slsa_vsa()` body is not conformant to v1 (it is missing the required `resourceUri` and `verifiedLevels`) and does not carry the v0.2 field names either. SVR v0.2 carries the same information without a false level claim. If a release policy ever maps `verified` to `SLSA_BUILD_LEVEL_*`, a conformant VSA is a follow-on with its own gate |
| in-toto / DSSE **crates** (`in-toto 0.4.0`, `dsse 0.1.7`) | 0.4.0 / 0.1.7 | Apache-2.0 / MIT | **rejected**: stale and not on the signing path; the wire formats are ~60 deterministic lines with byte goldens, already shipped in `export.rs` |
| **SSH/git signature profile** via `ssh-key` crate | stable `0.6.7`; `0.7.0-rc.6` (2026-01) | Apache-2.0/MIT | **rejected as the receipt signature** (kept as a possible import-only profile): 0.7 is still RC after 18 months, key loading/permissions/agent interaction is another subsystem, and the user's SSH key is not the updater's trust family. Git notes commit signing still uses the *git binary's* SSH support, so no crate is needed |
| `git2` (libgit2) / `gix` | not pinned (not a B2 dependency) | MIT / MIT/Apache | **rejected**: the requirement is argv-only git, exactly so the user's own config/hooks/signing/merge semantics apply; libgit2 adds a C toolchain and notes/signing are the precise places its semantics diverge |
| JSON tree libraries (`react-json-view`, `@textea/json-viewer`, …) | various | MIT | **rejected**: unmaintained/hydration-heavy for a 5-year desktop app; CM6 JSON is already a dependency and gives fold/search/copy on 8 MiB without new supply chain |
| a new "receipt viewer" crate / schema-validation crate | — | — | **rejected**: the document is strict serde; the golden gate is the contract; a second schema definition would drift |
| `probability`/`confidence` field, calibration UI | — | — | **forbidden**: R9. The UI may show counted coverage, an ordinal independence grade, freshness and explicit unknowns; it may never render a percentage or a confidence score |
| transparency log (Rekor v2 or a local append-only log) | Rekor v2 GA 2025-10 | Apache-2.0 | **no** (explicitly out of scope): no witness service, network dependency, and a local log is not a transparency log. The append-only `index.jsonl` is an audit trail, and is not claimed to be more |
| computer-use driver (for `ui_action` evidence) | — | — | **not built in B2**: architecture C1 puts the native driver after step 10 (Phase 2/B3); B2 ships the evidence *contract* and an import path, and the UI says "imported, driver not installed" instead of painting it as observed |

### 2.3 What is *not* a version question

- **Whether a receipt may say `verified`.** Five derived states, nine rules, no probability — a
  product rule, not a dependency.
- **Whether a signature promotes a verdict.** It never does (§5.6). The UI wording is a gate, not a
  preference.
- **Whether notes are fetched/pushed by default.** They are not (git's own default). B2 adds
  detection and an explicit action; changing the user's git config globally is not a version
  choice and is not done.
- **Which commit a receipt attaches to.** A commit id, not a branch name or "HEAD" (the latter is a
  moving target and would make the note lie after the next commit).
- **Whether `codedon-receipt` may do IO.** It stays pure; the engine composes IO/signing, per
  architecture §3.2 rule 5. B2 adds *engine* modules, not IO to the crate.
- **The receipt UI's colour vocabulary.** `verified` sage, `partial` honey, `unverified` muted,
  `contradicted` coral/red, `unassessable` orchid, `draft` neutral — taken from the old tokens; the
  gate asserts icon + word + colour, never colour alone.
- **The old claims ledger's two-value `pass`.** It cannot distinguish "not attempted" from
  "attempted and passed" — recorded as a limitation of the old ledger, not a thing to copy (§9.1).

---

## 3. What exists today, and what B2 has to change

### 3.1 The receipt crate and engine store, as shipped (honest baseline)

`codedon-receipt` 0.1.0 is pure (no IO): `receipt/1` model with `deny_unknown_fields`, the nine-rule
derivation (`verdict.rs`), admissibility undercutters, the closed reason vocabulary (23 codes, including `not_checked`), in-toto Statement v1/DSSE export with a byte-exact PAE, and minisign behind the
`sign` feature. 23 unit tests, including the accept case and fail-closed cases (prose-only, edited tests, contradiction, artefact mismatch, tampered seal, self-attested, stochastic). The engine
(`crates/engine/src/receipts.rs`, 508 lines) stores one pretty-printed JSON file per receipt under
`<data-dir>/receipts/<rcpt…>.json`, writes a `receipts_index` SQLite row, and serves six routes
(create/list/get/verify/export/sign). Creation is **T4 only** (an ACP turn's `TurnEvidence`); signing
takes a `secret_key_path` from the request; export emits Statement + DSSE with **empty signatures**
and a VSA only when the *stored* state is `verified`. Contract revision 7 has 71 route templates, 6
of them receipts; `ReceiptSummary` is 7 fields.

### 3.2 What the old surface needs that receipt/1 cannot express

Read from the old code and docs, not guessed. `[PAIR _research/codedon/engine/src/receipt.rs
§NotRun/Unverified/Verdict]`, `[PAIR desktop/gpui/src/receipts.rs §Not-verified model]`,
`[PAIR docs/gpui.md §Receipts]`.

| old surface element | field it renders | receipt/1 today | consequence |
| --- | --- | --- | --- |
| Not-verified row: why | `verdict.unverified[].why`, `coverage.not_run[].why` | `Vec<String>` (prose lines) | no `check_id`, no "what would verify", no estimate; rows cannot be action-bearing |
| Not-verified row: what would verify it | `unverified[].what_would_verify` | dropped | the old UI's primary actionable affordance is impossible |
| Not-verified row: estimate | `unverified[].estimate_s` (old renders `~40 s`/`~2 min`/`~1 h`) | dropped | sorting by cost-to-verify (the old §5 rendering rule) is impossible |
| Not-verified row: owner | `unverified[].owner` | dropped | "ask a human" vs "re-run" cannot be distinguished |
| contradiction rows | `contradictions[] {check_id, kind, evidence_ids, detail}` | `Vec<String>` | both sides cannot be rendered with their argv/producer |
| per-evidence capture time | `evidence[].captured_at` | dropped | staleness cannot be computed from the receipt; the crate reads `verdict.freshness` (a stored claim) |
| required flag | `evidence[].required` | dropped | the UI cannot tell an optional side-check from a required one |
| tally | `verdict.tally {positive, negative, neither, conflict}` | dropped | the "counted tally" line is gone |
| baseline pin | `baseline.{suite_sha256, skip_markers, suite_files[]}` | only `checks[]` | the UI cannot show what the baseline pinned |
| per-kind floor | `security/provenance` → T1, `exists/licence` → T3, `build`/`test`… → T2 | only four kinds have a floor; T3 counts as "strong" for all | a behaviour claim can reach `verified` on a human re-run alone, which the old model capped |
| subject workspace | `workspace.{root,name,engine,tenant}` | no workspace id | list cannot link to a workspace; a renamed folder breaks the link |
| sealed state | `sealed: bool` + first-verify timestamp | not stored in the document; list infers seal from re-derive and uses **file mtime** | signing or attaching changes `sealed_at`; a draft and a sealed receipt are indistinguishable after a restart |
| limits | `limits.{max_age_s, min_agreeing_runs}` | hard-coded in derivation | staleness policy is not in the record, so a verifier cannot reproduce the rule set |

### 3.3 Defects found in the shipped path (each becomes a B2 gate)

These were found by reading the source; they are listed because the evidence is the record, and
because a UI on top of them would paint false authority.

- **D1 — verify does not detect tampering with display fields.** `DerivedVerdict::matches` compares
  only `state`, `coverage.grade`, `coverage.required`, `ratio`, `independence.grade`,
  `prose_used_as_evidence` and `admissibility` (`crates/receipt/src/verdict.rs:79–87`). Editing
  `verdict.reasons`, `verdict.unverified`, `verdict.contradictions`, `coverage.{run,passed,failed,
  errored,not_run}`, `independence.producers` or `freshness` leaves `verify()` returning `Ok`.
- **D2 — derive trusts the stored verdict for freshness and admissibility.** `admissibility::evaluate`
  starts from `receipt.verdict.admissibility` (`admissibility.rs:38`) and `freshness_of` copies
  `receipt.verdict.freshness` (`verdict.rs:627–638`), then compares the derivation against that same
  stored block — circular. A tampered `freshness.stale:false` or `admissibility.evaluator_locked:true`
  is accepted.
- **D3 — verify never re-checks the world.** It re-derives from the receipt's own fields and does
  not re-hash the workspace, suite, commit ancestry or signature. A receipt sealed against a tree
  that has since changed still reports `verified`; the only way to discover drift is a separate
  collection. The old engine's verify re-hashed the workspace and downgraded to
  `partial/ARTIFACT_NOT_RECHECKED` when the root was unavailable `[PAIR docs/receipts.md]`; the port
  dropped that.
- **D4 — per-kind independence floor is incomplete.** `needs_independent_oracle` covers only
  `behaviour|regression|performance|spec` and `is_strong` counts T3 as strong for all of them; the
  old floor table (T1 for security/provenance, T3 only for exists/licence, T2 for build) is not
  implemented `[PAIR documents/receipt-uncertainty.md §6.3 R5]`.
- **D5 — a receipt created from an ACP turn is *about the transcript*, not the workspace.**
  `subject.artifact_sha256 = transcript_sha256`, `dirty:true`, no `materials`, no commit
  (`crates/engine/src/receipts.rs:228–236`). The JSON is internally consistent but the subject is
  misleading; nothing in it proves anything about the tree the user is looking at.
- **D6 — signing takes an arbitrary file path.** `POST /v1/receipts/{id}/sign` reads
  `secret_key_path` from the body and opens it (`sign.rs:51–68`); the engine will read any path the
  process can. This is both a security surface and bad UX.
- **D7 — `signing.status` is author-claimed.** The block stores `status:"signed"`; nothing
  distinguishes "signed by me" from "signed by someone, key unknown". The UI must compute validity
  and trust live and ignore `status`.
- **D8 — export is not signed and the VSA is non-conformant.** `export_dsse` always emits
  `signatures: []`; `slsa_vsa` emits `{verificationResult, policy, verifier, timeVerified}` — v1
  requires `resourceUri` and `verifiedLevels` (§2.1). Neither is visible in the API beyond a note.
- **D9 — no lifecycle index and no audit.** Architecture §8.6 specifies
  `receipts/index.jsonl` events (`created|collect|sealed|verified|exported|deleted`); the store has
  no such file and receipts are not audited (agents/queue writes are). A crash mid-collect leaves a
  draft indistinguishable from a clean one; architecture §14's rule ("every receipt mid-`collect` →
  `unassessable/EVIDENCE_INTERRUPTED`") is not implemented.
- **D10 — storage is not crash-safe at the intended level.** `write()` is temp-file + rename with no
  `sync_all`, no size cap, and `list()` silently skips unreadable files (old UI counted and showed
  malformed rows). A 20 MiB hand-placed file is read whole into memory.
- **D11 — list has no filters and wrong sealed time.** `GET /v1/receipts` ignores `?status=`/
  `?limit=`; `sealed_at` comes from file mtime (`list()`), so signing/attaching changes it.
- **D12 — `ReceiptSummary` is too thin for the old list.** Missing workspace, commit, claim kind,
  evidence count, coverage counts, attachment state, signature-valid/trusted state — all of which
  the old list row showed `[PAIR docs/gpui.md §List]`.

### 3.4 What B2 does not have to build

- The verdict rules' core logic (R1–R9) — it exists and is right; B2 corrects its inputs and
  widens the compare, not its philosophy.
- PAE/Statement/SVR serialisation — exists (SVR is new, ~20 lines; the VSA body is deleted).
- The ACP turn evidence draft — exists (`codedon-agents::evidence::TurnEvidence`); B2 fixes what the
  engine binds it to and adds approvals.
- The terminal daemon client — exists; B2 reads session summaries, it does not add terminal
  protocol.
- The Tauri command/bindings pattern and the UI stack — established; B2 adds one domain.

---

## 4. Receipt schema and verdict for B2

### 4.1 The versioning decision: receipt/2 with a dual reader

**Chosen:** write `codedon.dev/receipt/2` for all new receipts; keep a v1 reader that upcasts
(the only v2-only information is the explicit "what is missing" rows, which v1 lacks — the upcast
leaves them empty and the UI says "this receipt was issued before the actionable verdict fields
existed; re-issue it to get them", rather than inventing them). Never write v1 again. Export selects
the predicate type from the document's schema: v1 → `…/task-receipt/v1`; v2 → `…/task-receipt/v2`.

Why not extend receipt/1 additively:

- `unverified` and `coverage.not_run` change from `Vec<String>` to arrays of objects: that is a
  wire-incompatible change under `deny_unknown_fields` (an old reader fails on the object rows, and
  a new reader cannot distinguish a v1 string row from a v2 object row without a schema check).
- A predicate type is the in-toto mechanism for an incompatible predicate change. Keeping the v1 URI
  while changing the shape would make a stored v1 receipt and a v2 receipt indistinguishable to a
  consumer.
- `deny_unknown_fields` is deliberate ("a field a reader does not understand must never be silently
  ignored on a signed document") — so "add optional fields to v1" still breaks every v1 reader,
  which is exactly what a version bump announces.

Why not keep receipt/1 and derive the actionable rows in the UI: the rows name *checks* the UI has
no knowledge of, carry estimates the engine produced, and are the product's statement of what is
missing. Deriving them would be a second verdict engine in TypeScript — the failure mode A6 forbids.

### 4.2 receipt/2 field changes (deltas only; everything else is receipt/1 as shipped)

| block | change | why |
| --- | --- | --- |
| `schema` | `"codedon.dev/receipt/2"` | version negotiation |
| `schema_version` | add `"2.0.0"` | the old design carried one; the wire wants it for predicates |
| `workspace` | add `id: String` (workspace id), keep root/name/engine | list→workspace link, renamed folders |
| `subject` | keep `commit/tree/base_commit/dirty/artifact_sha256/materials`; validate commit/tree as hex oids when present; `dirty` must equal "worktree differs from recorded manifest" at capture | subject is a delta, not one artefact |
| `task` | keep id/intent/scope; `kind` moves to the closed claim-kind list | task kind and claim kind were conflated |
| `claim` | replace `kind: String` with the closed 11-value claim kind (`exists, build, licence, test, behaviour, regression, performance, security, provenance, spec, review`); reject unknown on write | the floor and the export depend on it |
| `evidence` | add `captured_at: Timestamp` (required), `required: bool` (default true), keep `detail` opaque; add `output_truncated: bool` for captured output | staleness must come from the receipt; required/optional is a UI and coverage input |
| `baseline` | add `suite_sha256`, `suite_skip_markers`, `suite_files` (bounded 500), `artifact_sha256` | the old baseline pin; needed to show what was pinned and to detect edits |
| `verdict.coverage.not_run` | `Vec<NotRun { check_id, why, what_would_verify, estimate_s }>` | the actionable row |
| `verdict.contradictions` | `Vec<Contradiction { check_id, kind: negative|conflict, evidence_ids, detail }>` | both sides renderable |
| `verdict.unverified` | `Vec<Unverified { check_id, why, what_would_verify, estimate_s, owner }>` | the Not-verified panel |
| `verdict.tally` | add `{positive, negative, neither, conflict}` | counted evidence, not a score |
| `verdict.freshness` | derived from `created_at` + `evidence[].captured_at` + `limits.max_age_s`; **not read from the stored block** | D2 |
| `verdict.admissibility` | `test_files_touched_by_producer: Vec<String>` (paths), add `inadmissible[] {evidence_id, reason, detail}`; the block is *collector-declared* and re-checked facts are separated (see `recheck`) | the old shape; keeps "declared" vs "observed" distinct |
| `collection` | add `{state: complete|interrupted, attempts, started_at?, finished_at?}` | D9 startup reconciliation |
| `sealed` | add `{sealed_at, sealed_by?}` | D11; a seal is a recorded event, not a file mtime |
| `recheck` | add optional `{checked_at, root_available, artifact_match, suite_match, commit_state, signature: {state, key_id, trusted}, drift: {changed_paths[]}}` | the third fact; never part of the derivation, always shown separately |
| `signing` | add `key_id` (already), `signed_payload_sha256`; **`status` is documented as author-claimed and ignored by verification**; add `verified_at?/verified_by?` written only by a verifier run | D7 |
| `links` | add `notes {ref, commit_oid, note_line_sha256, attached_at}` and `previous_receipt` (for re-runs) | attachment and re-run lineage |
| `limits` | keep `max_age_s`, `min_agreeing_runs` in the document and derive with them | reproducibility of the rule set |

Fail-closed rules stay as implemented plus the corrections: R1 prose never evidence; R2
admissibility precedes status (now with real suite/artefact/staleness inputs); R3 contradiction
dominates; R4 coverage ceilings; R5 full per-kind floor; R6 ≥3 agreeing runs; R7 closed reason
codes and append-only events; R8 waivers never promote; R9 no probability. The closed reason
vocabulary gains `collection_interrupted`, `artifact_drifted`, `suite_drifted`, `signature_trust_unknown`,
`verifier_unavailable` (total 28) — each with a severity and an action class.

### 4.3 Fail-closed cases B2 must hold (test table)

| # | scenario | expected state | reason code(s) |
| --- | --- | --- | --- |
| 1 | independent T2 re-run on an intact baseline, fresh, artefact matches | `verified` | `ok` |
| 2 | test file edited after baseline | `unassessable` | `test_files_edited` + paths |
| 3 | skip/ignore marker added | `unassessable` | `suite_skips_added` |
| 4 | suite hash changed vs declared | `unassessable` | `suite_hash_changed` |
| 5 | artefact changed after collection | `unassessable` | `evidence_artifact_mismatch` |
| 6 | workspace drifted since seal (re-check) | re-check fact `drift`; state stays the sealed state, display blocks `verified` | `artifact_drifted` |
| 7 | two admissible runs disagree | `contradicted` | `conflict_unresolved` |
| 8 | one admissible failure | `contradicted` | `negative_evidence` |
| 9 | only the agent's own turn | `partial` | `self_attested_only` |
| 10 | prose only | `unverified` | `prose_only`/`no_evidence` |
| 11 | regression claim, no baseline | `unverified` | `baseline_absent` |
| 12 | tool missing (spawn error) | `unverified` | `tool_unavailable` |
| 13 | required check not run | `partial` | `coverage_incomplete`+`not_run` |
| 14 | stochastic check, 1 agreeing run | `partial` | `insufficient_runs` |
| 15 | waiver recorded | unchanged (`partial`) | `waiver_accepted` |
| 16 | `security` claim with T2 only / `licence` claim with T4 only | `partial` | `independence_floor` |
| 17 | stale evidence (captured_at older than max_age_s) | `partial` (capped) | `stale_evidence` |
| 18 | stored `verdict.reasons`/`unverified`/`freshness` edited, evidence untouched | **verify cannot return Ok** | `verdict_mismatch` + derived digest |
| 19 | receipt/1 document opened by the v2 reader | lists/renders; missing actionable rows stated; verify re-derives against v1 rules | (no invention) |
| 20 | collection interrupted by engine restart | `partial` | `collection_interrupted` |
| 21 | unsigned receipt, no key requested | valid; export says `signed:false` | (honest) |
| 22 | signed, key unknown to the trust store | signature valid; trust `unknown`; verdict unchanged | `signature_trust_unknown` (informational) |

Gates G1–G3 (§13) implement these as the old `receipt-uncertainty.md` 15-case table plus the six
new cases.

### 4.4 Showing partial/unverified/contradicted honestly (UI states)

Status is **icon + word + colour**, in that order; colour alone fails colour-blind and greyscale
readers. `partial` never wears a tick; `unverified` is a grey gap; `unassessable` renders as
**blocked** (a finding about evidence, not about truth); `contradicted` is terminal and red.
`draft` (no verdict yet) is neutral and can never be green.

| display state | meaning to the user | required UI content |
| --- | --- | --- |
| `draft` | nothing has been collected | "no verdict · evidence was not collected" + the collect actions |
| `verified` | every required check ran, passed, admissible, independent, fresh, no contradiction, **and** re-check current | gate accepted; sealed at; "as of `<recheck.checked_at>`"; raw reasons are `ok` only |
| `partial` | positive evidence exists but a ceiling applies | coverage `passed of required`; Not-verified rows with why/what/estimate; never a percentage |
| `unverified` | no admissible evidence either way | the gap rows, each action-bearing (`run`, `capture baseline`, `install tool`) |
| `contradicted` | ≥1 admissible negative or unresolved conflict | both sides with argv + producer ids; gate NOT accepted; no "winner" chosen |
| `unassessable` | evidence exists but the evidence path is broken | the undercutting reason with the affected evidence ids and the repair ("restore the pinned suite", "lock the evaluator") |

Rules: the Not-verified list is visible whenever non-empty (old §6.5 rule), sorted by
`estimate_s` ascending, each row carrying `what_would_verify` and a button that runs it when the
engine has a route; counts carry denominators ("4 of 6 required checks ran", never "67%"); age and
producer are shown per evidence, because an agent pass and a CI pass otherwise look identical;
reason codes aggregate into at most three action classes (re-run / fix the evidence path / human
decision) with the full list behind a count. There is **no confidence/percentage anywhere**; the
words "verified" and "accepted" appear only for the exact derived state with a current re-check.

---

### 4.5 Confidence and authority, explicitly

- **There is no confidence number, and the UI may not manufacture one.** R9 removes the scalar; the
  schema in receipt/2 has no `confidence`, `probability`, `score` or calibrated field, and a grep/
  copy test over the receipt UI strings enforces it. A consumer needing a number may count checks
  (`passed/required`); it may not estimate correctness.
- **Authority is per evidence record, and it is three separate facts.** (a) **tier** T1 external
  independent producer > T2 verifier re-run > T3 human re-run > T4 agent-reported > T5 prose (never
  admitted); (b) **admissibility** — undercutters (edited tests, changed suite, added skips,
  artefact mismatch, stale, interrupted collection) remove a record *before* the tally, so a
  high-tier record that is inadmissible counts as nothing; (c) **producer identity** — role/id/
  session, so an agent's pass and CI's pass are distinguishable pixels, not an averaged score.
- **The verdict is the authority statement.** `verified` means "every required check ran and passed
  with admissible independent evidence, on this artefact, and the re-check is current"; `partial`
  means "some admissible evidence, but a ceiling applies"; `unassessable` means "the evidence path is
  broken"; neither is a probability. The UI renders the counted evidence and the ordinal facts, not
  a confidence.
- **Freshness is a fact, not a vibe.** `captured_at`, `max_age_s`, the age and `stale` are shown next
  to each check and in the verdict; a stale record is capped, never silently trusted.
- **Signature authority is orthogonal.** A signature proves *authorship of the bytes*, never the
  claim (§5.6); its trust state (`trusted|unknown|missing`) is shown beside — never instead of — the
  verdict.
- **Banned phrasings** in the receipt UI (copy tests): "verified by AI", "confidence", "probability",
  "% sure", "trust score", "verified" attached to a signature line, "passed" for a `not_run` check.

---

## 5. Signing and export

### 5.1 minisign vs cosign/Sigstore vs DSSE — what each is for

- **DSSE** is the signed envelope format, not a signature algorithm: `Sign(PAE(UTF8(type), body))`,
  algorithm-agnostic. B2 uses it as the carrier.
- **in-toto Statement v1** is the attestation body: subject (digest-only) → predicate. B2 signs the
  statement JSON.
- **minisign** is the signature algorithm/key format: Ed25519, prehashed with BLAKE2b-512 by
  default in the Rust crate, one secret-key file, one public-key file, a signature box carrying a
  keynum and an optional trusted comment. It is offline and has no CA, no log, no TUF.
- **Sigstore/cosign** is a *signing ecosystem*: keyless identity via OIDC/Fulcio, a transparency
  log (Rekor v2 GA 2025-10), TUF-bootstrapped trust roots, bundle format. It buys third-party
  verifiability and transparency at the cost of network, accounts and a large Rust graph.

**Chosen: DSSE + in-toto Statement v1 + minisign**, per step-10 §8.5 (unchanged). Sigstore is
deferred with the same trigger. The "what can ship permissively" answer: minisign 0.10.0 and
minisign-verify 0.3.0 are MIT; the specs are Apache-2.0/MIT-compatible; nothing AGPL/FSL enters the
graph. `sigstore 0.15.1` is Apache-2.0 but is not a B2 dependency.

### 5.2 DSSE signing, exactly

- The export builds the Statement from the receipt, serialises it once (`serde_json::to_vec`, struct
  order is stable), and **stores those bytes** in the DSSE `payload` (base64). A verifier decodes
  `payload` and verifies over `PAE("application/vnd.in-toto+json", payload_bytes)` — the same bytes
  it hands to the parser, per DSSE's security requirement. Never re-serialise after verification.
- When a signing key is selected, the export signs the PAE bytes with minisign and emits
  `signatures: [{keyid: <minisign keynum hex>, sig: <base64 of the minisign signature-box text>}]`.
  The signature box is the algorithm-specific `Sign()`; its text form is self-describing
  (untrusted comment, `alg|keynum|sig`, trusted comment, global signature). A verifier with the
  public key can run minisign verification over the PAE bytes.
- The unsigned export is valid and honest: `signatures: []`, `signed:false`, and a limitation
  sentence. The API report says which of the two it returned; there is no "signed" boolean that can
  be true with an empty signature list.
- The receipt's *own* `signing` block (over the receipt's stored unsigned view) is separate from the
  DSSE signature (over the statement). Both can be present; the UI shows both. Neither is allowed to
  turn the verdict green.

### 5.3 Key management (keyring) and trust

- **Storage.** A generated minisign keypair: secret key in the OS keyring under service
  `dev.codedon`, account `receipt-signing-key/<key_id>`; public key + label + created/source in a
  `receipt_keys` projection table (SQLite) and in the keyring. `zeroize` wipes the secret after
  signing. No secret in SQLite, argv, logs, receipts or crash dumps (architecture §8.7 S3). Headless
  mode has an explicit, documented `--receipt-key-file` opt-in that says why it is less safe, never
  a silent fallback.
- **API.** `POST /v1/receipts/keys` generates (returns the public key + fingerprint, never the
  secret); `GET` lists public keys with `trusted|untrusted`, label, created, fingerprint;
  `POST /v1/receipts/keys/{id}/trust` marks a public key trusted after the user compares the
  fingerprint out of band; `POST /v1/receipts/keys/import` imports a `.pub` (untrusted until
  confirmed); `DELETE` removes trust (not the receipt). Signing takes `key_id`; a missing/locked
  key is `receipt_key_unavailable`/`receipt_key_locked`, never a silently unsigned success.
- **Why trust is needed.** A receipt embeds its own public key. Verifying with that key proves only
  that the bytes and the key agree; anyone can make a self-consistent signed receipt. Identity comes
  from the local trust store (TOFU) or from comparing the key fingerprint with the person/CI that
  issued it. The UI must distinguish "valid signature, key trusted", "valid signature, key unknown",
  "invalid signature", "unsigned", and "signature present but unverifiable (missing key)".
- **Rotation/revocation.** A new key is a new `key_id`; old receipts keep verifying if their key is
  still trusted. Removing trust is the only revocation: receipts show "signed by an untrusted key".
  There is no CRL, no timestamp authority and no transparency log — stated in the UI.
- **Backup honesty.** The public key is exportable; the secret is not backed up by codedon. Losing
  the OS keychain loses the ability to sign *new* receipts, not the ability to verify old ones.

### 5.4 VSA: none. SVR: always.

The current `slsa_vsa()` is wrong twice over: it emits only when the stored state is `verified`
(but derives again, so it is guarded), and the body is not v1-conformant. More importantly, a VSA
says "this artifact was verified at SLSA level X"; codedon's verdict is a task-claim verdict with
no build platform and no SLSA level. `verifiedLevels` would have to be
`SLSA_BUILD_LEVEL_UNEVALUATED` or invented. **B2 emits no VSA.** The generic slot, SVR v0.2,
carries exactly what a consumer needs:

```json
{
  "_type": "https://in-toto.io/Statement/v1",
  "subject": [{ "name": "receipt/<id>", "digest": {"sha256": "<artifact>", "gitCommit": "<oid>", "gitTree": "<oid>"} }],
  "predicateType": "https://in-toto.io/attestation/svr/v0.2",
  "predicate": {
    "verifier": { "id": "https://codedon.dev/verifier/codedon-receipt/2", "policies": [{"uri": "https://codedon.dev/policy/task-receipt/v2"}] },
    "timeCreated": "<created_at>",
    "properties": [
      "codedon.verdict=partial",
      "codedon.coverage.grade=partial",
      "codedon.coverage.passed=3/5",
      "codedon.independence=self_attested",
      "codedon.prose_used_as_evidence=false"
    ]
  }
}
```

SVR requires `verifier.policies` (array, may be empty); properties are strings and carry no
authority beyond the verifier's identity. The same statement is what the DSSE envelope signs.

### 5.5 Verification UX (offline)

Verifying a receipt performs, in order: (1) decode the payload bytes and verify the DSSE envelope
signature over PAE (if any); (2) verify the receipt's own `signing` block over its stored unsigned
view (if signed); (3) look the key up in the trust store and report `trusted|unknown|missing`;
(4) re-derive the verdict from the receipt and compare against the seal **including a derived-verdict
digest**; (5) if `recheck` was requested, re-hash the workspace artefact manifest, the pinned suite
and the commit, and compare to the recorded values. It never needs the network. Results are five
separate facts (signature, trust, seal match, derivation match, re-check), rendered as five lines;
"Verified" the word is reserved for the state, and the signature lines never say "verified" — they
say "signature valid · key trusted" or "signature valid · key not trusted here".

### 5.6 Signing honesty (the sentence the UI must keep)

A signature proves *who authored these bytes, with a private key they held*, and that the bytes have
not changed since. It does **not** prove the claim is true; that is the derived verdict's job, and
the verdict is independent of the signature. A green badge and a lock icon are separate widgets;
neither may be used as a shortcut for the other. A signed `contradicted` receipt is still
contradicted, and the UI says so.

---

## 6. Git-notes attachment

### 6.1 The measured facts (this host, git 2.54.0.windows.1)

| fact | measurement |
| --- | --- |
| a notes ref is a commit whose tree maps `<2-hex>/<rest>` → note blob | `git notes --ref=receipts add` → `git cat-file -p refs/notes/receipts` shows tree/parent; `git ls-tree -r refs/notes/receipts` shows `<blob> <object-sha>` |
| `git notes --ref=receipts list` format | `<note-blob-sha> <annotated-object-sha>` (blob first) |
| `git notes --ref=receipts get-ref` | `refs/notes/receipts` |
| default `append` inserts a blank line between records (invalid strict JSONL) | raw note bytes contain `}\r\n\r\n{` |
| `append --no-separator` keeps one line per record | raw bytes `}\r\n{` |
| notes are not fetched or pushed by default | fresh clone: `for-each-ref refs/notes` is empty; `git notes show HEAD` → `error: no note found`; `remote.origin.fetch` is heads-only |
| fetch must use a refspec | `git fetch origin '+refs/notes/*:refs/notes/*'` makes the note visible |
| push is a normal non-fast-forward when both sides moved | `git push origin refs/notes/receipts` → `! [rejected] … (fetch first)`, exit 1 |
| safe local update: fetch into a **temp ref**, then merge | `git fetch origin refs/notes/receipts:refs/notes/remote-receipts`, then `git -c notes.mergeStrategy=cat_sort_uniq notes --ref=receipts merge refs/notes/remote-receipts` → both JSONL lines preserved, sorted, de-duplicated |
| a notes merge creates an **unsigned** notes commit | after merge, `git log --format='%H %P %G?' refs/notes/receipts` shows the merge head `gpg=N`; the earlier signed commit `eb4061…` is `gpg=G` |
| `commit --amend` copies a note only with `notes.rewriteRef` | with `notes.rewriteRef=refs/notes/receipts`, the amended commit shows the note (old commit keeps its copy too) |
| rebase does not copy notes | the rebased commit has no note; the old commit keeps it |
| verifying a signed notes commit without `gpg.ssh.allowedSignersFile` | `git verify-commit` exits **1 with no output**; `git log --format=%G?` reports **`N`** — indistinguishable from unsigned |
| 1 MiB note | `git notes add` took **81.3 ms** on this host (filesystem-cached repo); note content is an ordinary blob |
| annotating a non-commit object and an all-zeroes object | works (any object is annotatable) |
| empty repository | `git notes add … HEAD` → `fatal: failed to resolve 'HEAD' as a valid ref` (exit 128) |
| duplicate `git notes add` without `-f` | `error: Cannot add notes. Found existing notes … Use '-f' to overwrite` (exit 1) |
| `git notes add -F -` / `append --no-separator -F -` | reads the record from stdin, so the engine never writes a temp file for note content |

### 6.2 The attachment record (JSONL, one line per attachment)

`refs/notes/receipts`, note body = zero or more JSON lines (schema
`codedon.dev/repo-note/1`):

```json
{"schema":"codedon.dev/repo-note/1","receipt_id":"rcpt_…","receipt_sha256":"<sha256 of the stored receipt file bytes>","verdict":"partial","claim_kind":"behaviour","created_at":"…","commit":"<oid the receipt subject names>","artifact_sha256":"…","signed":{"profile":"minisign","key_id":"<hex>"},"inline":{"receipt":{…},"statement":{…},"svr":{…}}}
```

- **Inline by default** when the serialized attachment is ≤ **256 KiB** (the overwhelming case) so
  the evidence travels with the repository; above that, `inline` is omitted and the line carries
  `"inline":null,"limitation":"receipt body not inline (>256 KiB); read it from the codedon store on
  the issuing machine"` plus the digests. The 8 MiB document cap is a store cap, not a note cap:
  large receipts are refused for attachment with `receipt_too_large_for_note` unless pointer-only is
  explicitly requested.
- **One line per attachment**, so `cat_sort_uniq` merges concurrent writers correctly (identical
  lines collapse → re-publishing the same receipt is idempotent; different receipts all survive).
  The merged order is lexicographic, not chronological: the UI sorts parsed records by `created_at`
  and never trusts line order.
- `receipt_sha256` names the stored bytes; if the receipt is signed/attached after the note was
  written, the bytes change and the attachment is stale. The UI shows "attached copy differs from
  the current receipt — re-attach".
- The **receipt's own minisign signature is the durable proof** (it is inside the inline receipt /
  covers its unsigned view). The notes commit signature is a second, best-effort signal because it
  does not survive a merge.

### 6.3 Commands (argv-only, no shell)

All calls are `Command::new("git")` with an argument vector, `current_dir = workspace root`,
`GIT_TERMINAL_PROMPT=0`, no inherited secrets, a 15 s timeout, and output caps. No `sh -c`, no
`cmd /c`, no string interpolation of user input (commit ids are validated hex before use).

| operation | argv |
| --- | --- |
| repo root / kind | `git rev-parse --show-toplevel`; `git rev-parse --is-inside-work-tree` |
| commit exists / is a commit | `git rev-parse --verify <oid>^{commit}`; `git cat-file -e <oid>` |
| ancestry (display only) | `git merge-base --is-ancestor <commit> HEAD` (exit 0/1) |
| current commit/tree | `git rev-parse HEAD` / `git rev-parse HEAD^{tree}` |
| dirty | `git status --porcelain -z --untracked-files=all` (empty ⇒ clean) |
| base commit | caller-supplied, validated as an oid and `cat-file -e`-checked |
| read the note | `git notes --ref=receipts show <oid>` |
| list attachments | `git notes --ref=receipts list` (parse blob+object), `git for-each-ref --format=%(refname) refs/notes` |
| attach (append a line) | `git notes --ref=receipts append --no-separator -F - <oid>` (stdin = one JSON line) |
| sign the notes commit (optional) | `git rev-parse refs/notes/receipts^{tree}`; `git commit-tree -S -p <old> <tree> -m <fixed message>`; `git update-ref refs/notes/receipts <new> <old>` (compare-and-swap) |
| signature state | `git cat-file -p <notes-commit>` (look for `gpgsig`), `git verify-commit <commit>`, `git log --format=%G?%x00%GS -1 <commit>` |
| fetch receipt notes | `git fetch origin refs/notes/receipts:refs/notes/receipts.remote` (temp ref; never overwrite local) |
| merge | `git -c notes.mergeStrategy=cat_sort_uniq notes --ref=receipts merge refs/notes/receipts.remote` |
| push receipt notes | `git push --no-verify origin refs/notes/receipts` |
| refspec check | `git config --get-all remote.<name>.fetch` and inspect for `refs/notes/*` |

The engine never runs `git notes add -f` on a commit that already has an attachment (it would
destroy another writer's line); appends only.

### 6.4 Signing the notes commit: what it is and is not

- Optional. When the user's git config has `gpg.format=ssh`, `user.signingkey` and
  `gpg.ssh.allowedSignersFile`, B2 can replace the notes ref head with a `commit-tree -S` commit
  over the same tree, then CAS-update the ref. `git verify-commit` then reports `G` + signer.
- It signs *this exact notes tree at this moment*. Any later `git notes add/append` writes an
  unsigned commit, and any `notes merge` writes an unsigned merge commit (measured). The UI
  therefore shows the notes-head signature as `valid at head` / `unsigned` / `unverifiable` and
  never implies the attachments are collectively signed.
- Without `allowedSignersFile`, git reports `N` and prints nothing — not "bad signature". B2 must
  read the raw commit to distinguish *present-but-unverifiable* from *absent*, and the UI must say
  "a signature is present but this repository has no allowed-signers file to verify it" rather than
  "unsigned".
- The durable evidence proof is the receipt signature; a notes-commit signature only adds "this
  ref was pushed by the SSH identity git trusts".

### 6.5 Portability, conflicts and rewriting

- **Fetch/push is explicit.** Notes are invisible in a fresh clone. `doctor` reports:
  `receipt notes: not fetched` + the exact refspec and a one-click fetch; after fetch, "n notes on
  m commits". Push is a separate explicit action (never automatic, never on save).
- **Conflict policy.** Two machines attach receipts to the same commit → both lines survive a
  `cat_sort_uniq` merge; the UI shows both attachments, newest first, and never picks a "winner".
  A push rejection becomes a UI state: "the remote notes ref moved; fetch + merge + push" with the
  exact commands. Lost-update detection: after append, read the note back and confirm the line is
  present; if not, retry once; then report `receipt_notes_conflict` (never silently claim success).
- **Rewrites.** A note is attached to a commit object id. Rebase/amend/new-history orphans it; the
  UI detects "commit not in history / note exists on an orphaned commit" and offers "re-attach to
  the current commit (new receipt)" or "keep the historical attachment". `notes.rewriteRef` copying
  is honoured if the user configured it (measured for amend), never written into their config by
  codedon.
- **What is attached.** Only a receipt whose `subject.commit` equals the target commit and whose
  `subject.dirty` is false. A worktree receipt (`dirty:true`) cannot be attached: a note on a
  commit that says "verified this working tree" would be a lie about the commit. The UI explains and
  offers "seal a commit receipt first".
- **Repo requirements.** The workspace root must be inside a git work tree and must be a trusted
  workspace; `git` must be on `PATH`; otherwise attach is disabled with the reason
  (`receipt_notes_unavailable`). A bare repo or a worktree without a notes ref is not an error.

---

## 7. Dispatch and collect: the evidence lifecycle

### 7.1 Evidence sources and what each is worth (the full matrix)

| source | `evidence.kind` | tier | what it proves | what it does **not** prove | collector |
| --- | --- | --- | --- | --- | --- |
| engine-run argv (cargo test/check, custom) | `test`/`build`/`command` | **T2** | the pinned suite/command ran on this artefact and exited N | that the suite is the right oracle, or that it is unedited (admissibility checks that) | `collect` route, bounded child |
| ACP turn (prompt hash, stop_reason, tool calls, permission decisions) | `agent_turn` | **T4** (T5 for prose) | a turn ran, what the adapter reported, what the user approved | that any claim in the assistant message is true | `POST /v1/receipts` from `TurnEvidence` |
| imported CI result (argv, exit, output hash, producer id, artefact binding) | `test`/`build`/`command` | **T1** when producer role `external` and the binding is present | a CI run on the commit passed | nothing about the local worktree | `collect` import (no network fetch) |
| terminal session (spawn command line, cwd, exit code, transcript digest, truncation) | `command` | **T3 at best** | a shell process in a real PTY ran and exited N; the recording digest | the *typed* command (the daemon records the spawn line, not keystrokes), or stdout/stderr as separate streams | `collect {terminal_session}` from the terminal panel, explicit action only |
| computer-use session (action log, pre/post tree digests, screenshot hashes, `effect_verified`) | `ui_action` | **T3** | the driver observed the app in these states and the effect matched | that a human would call the result correct; and no driver is built in B2 | import only (`collect {evidence}`), labelled imported |
| human acceptance / waiver | `approval` | — | a human decided | never promotes (R8) | UI action, recorded as evidence + approval provenance |
| index (FTS/symbols/paths) | **never evidence** | — | — | — | used only to find suite/materials for pinning, not admitted |
| LSP diagnostics | **never evidence** | — | — | — | UI hint only; a `cargo check` command is the oracle (gate G6) |
| agent prose / closing message | `prose` | **T5** | nothing | everything | excluded by R1 |

### 7.2 Subject capture (the fix for D5)

Creating a receipt for a workspace captures the *change*, not the transcript:

- git reader (argv-only, §6.3): `commit`, `tree`, `base_commit` (caller-supplied and verified),
  `dirty` = status porcelain non-empty; non-git workspaces have `None` for all four.
- `artifact_sha256` = SHA-256 of the canonical JSON `{"files":[{"path","sha256"}…]}` over the
  *tracked + untracked-non-ignored* file set (the old formula, `[PAIR docs/receipts.md §Artifact
  binding]`): the step-5 `IgnoreProfile::index` walker supplies the file set and the core digest
  helper supplies per-file SHA-256; files > 16 MiB use `sha256(prefix):prefix:<bytes>` and the
  receipt's `limitations` says so. Cap: 20,000 files; over the cap the subject is refused with
  `receipt_subject_too_large` rather than silently truncated.
- `materials` = up to 500 changed paths with their hashes (a bounded material list; the full
  manifest is the artefact digest).
- `workspace.id` in receipt/2 lets the list link a receipt to a renamed folder.
- The ACP turn remains evidence (`agent_turn`, T4) linked by `provenance.agent.session` and
  `task.id`/`session`; its transcript digest is `evidence.stdout_sha256`, not the subject.

### 7.3 Per-kind independence floor (restored)

| claim kind | floor | consequence |
| --- | --- | --- |
| `security`, `provenance` | **T1** (CI/external) | local T2 re-run caps at `partial` |
| `test`, `behaviour`, `regression`, `performance`, `spec`, `build` | **T2** (verifier re-run) | agent-only (T4) caps at `partial`; human T3 caps at `partial` for open claims |
| `exists`, `licence` | **T3** | a human re-run with argv + output hash is full evidence |
| `review` | T3 for the approval, never promotes the underlying claim | |

T4 always caps; T5 never counts. The oracle must not be producer-editable
(`admissibility.test_files_touched_by_producer == []`), else the claim is `unassessable`
(`self_attested_only`/`test_files_edited`).

### 7.4 Dispatch and collect flow

```
dispatch (create from session/turn)          collect (by explicit user/engine action)            verify
──────────────────────────────────          ────────────────────────────────────────────         ─────────────────────────
POST /v1/receipts                             POST /v1/receipts/{id}/collect                   POST /v1/receipts/{id}/verify
 workspace + session/turn + claim               checks[]: {argv, cwd?, timeout_s, format?,        re-derive from receipt
 engine captures subject (git + manifest)                 required?}                               compare full derived verdict
 engine captures suite pin (baseline)          evidence[]: imported (CI/computer-use)             optional re-check:
 derives draft verdict                         run bounded argv(s), capture hashes/counts          workspace manifest + suite + commit
 writes receipt + index event "created"        update admissibility (edited tests/skips)          signature + trust
                                               writes receipt + events collect_*/sealed?          writes recheck block (not the seal)
```

- **One receipt per task; a re-run is a new receipt** citing the old one (`links.previous_receipt`).
  A sealed receipt is immutable; `collect` on a sealed receipt is `receipt_sealed` (409).
- **Collect is explicit** from the UI/CLI (argv is shown before it runs); it is never triggered by
  an agent and never by a file watcher. An agent can *request* a receipt (MCP tool later) but cannot
  write one.
- **Interruption.** Before running a check, append `collect_started` to `receipts/index.jsonl`; after
  success `collect_finished`; on startup, a receipt with an open collect is marked
  `collection.state = interrupted` and derives `partial/collection_interrupted` (never a clean
  draft, never `verified`). The undercutting reason is visible until a new receipt is issued.
- **Security of the runner.** No shell (`Command::new(argv[0]).args(rest)`); `cwd` confined inside
  the trusted workspace root; env allowlist (`PATH`, `HOME`/`USERPROFILE`, `TEMP`/`TMP`,
  `LANG`/`LC_*`, `SYSTEMROOT`/`WINDIR` on Windows, `CARGO_HOME`/`RUSTUP_HOME` only when the check is
  cargo) + an env digest recorded; timeout (default 900 s, capped 1 h); stdout/stderr each capped
  4 MiB (hash whole stream, keep a bounded tail); spawn failure/timeout → `status:errored` with
  `detail.tool_unavailable`/`detail.timeout` (never a code failure); nonzero exit → `failed`;
  argv checked against the core secret classifier (a command line that would place a credential in
  argv is refused, not redacted); audited (`receipt.collect`); the same engine auth/CSRF/body limits
  as every route.

### 7.5 ACP turn evidence: the corrections

- Add `at`, `category`, `inside_cwd`, `tool_title` to `codedon-agents::evidence::PermissionRef`
  (today only request_id/decision/policy_sha256/nonce) so receipts can populate
  `provenance.approvals[]`: `action = "<category>: <tool_title> @ <locations>"`,
  `approver = "local-user"` (the OS user; **not authenticated** — the receipt says so in
  `limitations`), `policy_sha256`, `nonce`, `at`. The engine owns the decision, which is the only
  causal record in the chain `[PAIR step-10 §8.4]`.
- Keep the `stop_reason → status` mapping explicit (`end_turn|max_tokens|refusal → passed`,
  `cancelled → not_run`, `error → errored`), never inferred from prose.
- `changed_paths` stay `attribution: heuristic` and are evidence `detail`, never subject materials.
- The turn must be the latest settled turn of the session (refuse an active/mid-turn or mismatched
  turn — today's behaviour, kept).

### 7.6 Terminal and computer-use evidence

- **Terminal:** the terminal panel offers "Record as receipt evidence…" only for a session that
  exited. The evidence is `kind:command`, `tier:T3`, `tool` = the daemon's spawn `command_line`,
  `argv` = the parsed spawn command **only if it is unambiguous**, `cwd`, `exit_code`,
  `duration_ms` (ended−started), `stdout_sha256` = digest of the transcript recording,
  `detail:{session, incarnation, recording_bytes, recording_truncated, shell_state, status_source}`,
  and the limitation: "the terminal records the spawn command line and the PTY output stream; it
  does not record the typed command or separate stdout/stderr. T3 at best." If the recording was
  truncated, the evidence is `status:unknown` for coverage purposes (never a pass).
- **Computer use:** no driver in B2, so the collector accepts an *imported* session bundle:
  `kind:ui_action`, `tier:T3`, `producer.role: external|verifier`, `detail:{driver, driver_version,
  actions:[{at, verb, target_id, pre_state_sha256, post_state_sha256, effect_verified,
  screenshot_sha256, tree_sha256}], screenshots_retained_until}` and a limitation "imported
  computer-use evidence; the codedon driver was not used". The route validates the bundle shape and
  refuses one that claims `effect_verified` without pre/post digests. The UI badge is "imported",
  not "observed by codedon".
- **Index/LSP:** explicitly not evidence, and the gate proves it (a receipt whose only "check" is an
  LSP diagnostic cannot rise above `unverified`). The index may supply suite/material discovery; the
  oracle for code claims is a command.

### 7.7 Persistence and routes

- **Files.** `<data-dir>/receipts/<id>.json` (atomic temp → fsync → rename; 8 MiB cap enforced on
  read and write) and `<data-dir>/receipts/index.jsonl` (append-only: `created`, `baseline`,
  `collect_started`, `collect_finished`, `sealed`, `reverified`, `exported`, `signed`, `attached`,
  `deleted`; one JSON object per line with `receipt-index/1`, at/id/op/verdict/commit/...).
  SQLite `receipts_index` remains the query projection; the files stay the truth (S2).
- **Startup reconciliation.** Open collect events → interrupted; a receipt file whose index has no
  `created` row is visible (a copied-in receipt is not hidden); malformed files are reported and
  counted, not painted.
- **Contract revision 8 (additive).** Extend `ReceiptSummary` with `workspace_id`, `commit`,
  `claim_kind`, `evidence_count`, `coverage {required,run,passed,failed,not_run}`, `sealed_at`,
  `signing {profile, key_id, trusted}`, `attachment {attached, commit}`, `recheck {state,checked_at}`;
  extend list query (`status`, `workspace`, `limit`, `cursor`); add routes
  `POST /v1/receipts/{id}/collect`, `POST /v1/receipts/{id}/recheck` (or `verify` body
  `{recheck:true}`), `POST|GET /v1/receipts/{id}/attachments` (attach/read),
  `GET|POST /v1/receipts/keys*`, `POST /v1/receipts/notes/{fetch,merge,push}`, `DELETE
  /v1/receipts/{id}`; new closed error codes: `receipt_sealed`, `receipt_evidence_duplicate`,
  `receipt_collect_failed`, `receipt_collect_timeout`, `receipt_artifact_drifted`,
  `receipt_schema_unsupported`, `receipt_signature_invalid`, `receipt_signature_untrusted`,
  `receipt_key_unavailable`, `receipt_key_locked`, `receipt_notes_unavailable`,
  `receipt_notes_conflict`, `receipt_commit_not_found`, `receipt_too_large`,
  `receipt_subject_too_large`.
- **Dispatch does not mean "an agent does the work".** B2's dispatch creates the receipt *around* a
  session/turn and collects verifier evidence; scheduling jobs and sandboxes is B3. The UI's
  "Verify workspace" detector: a small deterministic check detector (Cargo.toml → `cargo test`/
  `cargo check`; package.json → the declared `test`/`build` script, argv-only; pyproject/pytest;
  Makefile targets) reusing core file reads, with "no runnable check detected" as an honest
  disabled state. Jobs/workflows come later.

---

## 8. UI: the three captures, rendered honestly

### 8.1 Surfaces (parity targets)

The old captures are the contract: `ide-receipts` (list with a real verified and a real
contradicted receipt), `ide-receipt-detail` (five sections, coverage bar, unsigned line),
`ide-receipt-fail` (contradicted detail with the Not-verified rows) `[PAIR docs/gpui.md §Receipts]`.
New targets: the **Receipts activity** (9th icon), editor tabs `receipt:<id>`, a Home "Receipts"
card, a status-bar cell only when a receipt exists, and the palette commands (Open Receipts, Verify
workspace, Export last, Attach last, Sign last).

### 8.2 List and filters

- **Data:** `GET /v1/receipts?limit=&status=&workspace=&cursor=` (server filters; newest first).
  Every status, count, coverage number and signing state is the engine's; the client has no verdict
  code.
- **Filters:** RAC `ToggleButtonGroup` (single select, `aria-label="Filter by verdict"`) with seven
  chips: All / Verified / Partial / Unverified / Contradicted / Unassessable / Draft, each showing a
  real count (`Verified 12`) from the response, not a client-side guess. Plus a `SearchField`
  (claim/intent/commit prefix) and a workspace `Select` when >1 workspace.
- **Rows:** a virtualized RAC `ListBox` (single selection, `aria-label="Receipts"`) when the result
  is >100; row content = verdict badge (icon + word + token colour), claim outcome (2 lines,
  truncated with a title), claim kind, commit 8-hex or `worktree`, age, workspace name, evidence
  count, and the counted coverage line `3/5 passed · run 4 · not run 1`. An attachment glyph and a
  signature state glyph are separate from the verdict badge. Malformed store rows are counted in a
  "n unreadable files" banner (engine-reported), never rendered as receipts.
- **Empty state:** the exact CLI to create one plus **Verify workspace**; text states plainly that a
  receipt without evidence is unverified, not passed.
- **Keyboard:** ↑/↓ move, Enter opens, `/` focuses search, Esc clears; the filter group is a single
  tab stop with arrow-key movement (RAC default); no pointer-only action.

### 8.3 Detail: five sections, fixed order + B2 additions

1. **Claim** — outcome, kind, truth condition, does/does-not, task id/intent/scope.
2. **Evidence** — a RAC `Table` with columns id/kind/status/tier/tool/argv/exit/duration/
   captured_at/producer/required/artifact; failed and errored rows tinted and marked with an icon +
   word (never colour alone); each row expands (RAC `Disclosure`) to its `detail` JSON (CM6 read-only
   when >8 KiB, pretty `<pre>` otherwise). Output hashes are shown as short hex with a copy action;
   `output_truncated` is a visible flag.
3. **Provenance** — agent (harness, adapter version, session, policy, tier), model (provider/id/
   config hash), tools, approvals (action, approver, policy hash, nonce, at — with the honest
   "local OS user, not an authenticated identity"), trace id. `not recorded` when absent.
4. **Baseline** — base commit, captured at/by, suite hash + skip count + file count, baseline checks.
5. **Verdict** — the big derived status, `computed_by`, gate accepted/NOT accepted, the counted
   coverage bar (one segment per required check, capped at 24 with `+n`, plus
   `passed/required · run · failed · not run` — never a percentage), independence grade/oracle/
   best tier/producers, freshness (`fresh/stale · age · max`), the counted tally, admissibility
   (evaluator lock, suite hash, edited test files, skips), and `prose as evidence: no`.

Then **Limitations**, then **Signature & attestation** (signature state/trust/key id; export
actions), then **Attachments** (note ref, commit, line digest, notes-head signature state, fetch/push
buttons), then **Re-check** (the third fact: checked_at, workspace artifact match, suite match,
commit state, drift paths, and the warning "the workspace has changed since this receipt was sealed;
this verdict describes the older tree").

**Not-verified panel** (the old capture's centrepiece): painted whenever the status is not
`verified`; one row per `verdict.unverified[]` then `coverage.not_run[]`, then contradictions
(both sides with argv/producer, no winner), then non-info reasons as the fallback; each row is
`check_id — why · what would verify it · ~estimate` with an action button when the engine can run
it. A draft shows "no verdict / evidence was not collected" instead.

**Fail state:** `contradicted` renders the red block with the negative evidence highlighted in the
table, the two sides of any conflict, gate NOT accepted, and the actions still available (export the
attestation honestly, copy path, open commit). It never hides the contradiction behind the export
dialog.

### 8.4 Actions

| action | engine call | UI result |
| --- | --- | --- |
| Verify | `POST /verify {recheck:false}` | five facts; seal match; derived digest; mismatch is a red result, export blocked (`receipt_verdict_mismatch`) |
| Re-check workspace | `POST /verify {recheck:true}` | the drift facts; `verified` only if current; missing root shows "the workspace could not be re-hashed" (not a pass) |
| Collect… | `POST /collect` | argv preview + confirm, progress, per-check result rows; interrupted collection is stated |
| Export… | `POST /export` | a Dialog with plain-language format rows (Statement / DSSE / SVR / receipt file) and what each does/does not prove; `signed:false` is called out; Save via the shell's save dialog (new Tauri command), Copy JSON to clipboard |
| Sign… | `POST /sign` | key picker (trusted keys, fingerprint); result "signature valid · key trusted/unknown"; never the word verified |
| Attach… | `POST /attachments` | shows repo root, commit, ref `refs/notes/receipts`, the JSONL line, and receipt signature state; confirm; result shows note ref/sha, `pushed:false`; separate **Fetch/Push notes** actions with conflict states |
| Re-run checks | new receipt via `POST /receipts` with the same claim | the new receipt's detail, `links.previous_receipt` shown |
| Open commit | Git panel on the receipt's workspace at the commit (no commit-detail surface exists; the button does not pretend to) | |

### 8.5 React Aria patterns and accessibility

- Components: `ListBox`/`ListBoxItem` (list), `ToggleButtonGroup`/`ToggleButton` (filters),
  `SearchField` (search), `Table`/`TableHeader`/`Column`/`Row`/`Cell` (evidence), `Disclosure`
  (sections/rows), `Dialog`/`Modal`/`Popover` (export/sign/attach/confirm), `Tooltip` (badge
  explanations), `Toast` region (verify/export/attach results), `Virtualizer` (list/table when
  large). No new dependency: all are in RAC 1.22.1 and already used by the shell
  `[PAIR docs/research/step-6-ui-stack.md §4.4]`.
- **Status semantics are not colour**: badge = icon + word + colour; the word is in the accessible
  name (`"Partial, 3 of 5 required checks passed"`). Verdict changes announce through one
  `role="status"` live region (`aria-live="polite"`): "Receipt rcpt_… re-checked: still verified, 0
  drifted paths" / "…now unassessable: 1 test file edited".
- **Structure**: five `<h2>` section headings in fixed order inside the receipt tab; the evidence
  table has real column headers + captions; the coverage bar is `aria-hidden` with the text
  equivalent adjacent (a bar alone is not a value to a screen reader); `definition list` for
  provenance facts.
- **Keyboard/focus**: opening a receipt moves focus to its heading (editor tab pattern); dialogs
  trap and restore focus; list selection is roving; the Not-verified buttons are in document order
  after the rows, not interleaved (predictable tab order).
- **Gates**: `toMatchAriaSnapshot` for the three captures + axe zero (WCAG 2.2 AA target, step-6
  policy), keyboard-only Playwright journey (filter → open → verify → export → attach), manual
  NVDA/Narrator + VoiceOver scripts recorded per release — the same three-layer policy as step 6
  `[PAIR docs/research/step-6-ui-stack.md §8]`. Axe is a floor, not a certificate.

### 8.6 Big evidence JSON, and performance budgets `[PLANNED]`

- The document is at most 8 MiB; evidence `detail` can be large. The structured view renders a
  bounded projection (hashes, counts, argv, first/last lines); the full JSON is behind **Raw JSON**,
  mounted lazily in a read-only CM6 editor (`@codemirror/lang-json`) with fold, search and copy.
  For >2 MiB show a size warning and offer "Download" before mounting; CM6 is virtualized so the
  mount is bounded, but the parse is not free.
- Budgets to measure at G11: list of 200 summaries first paint < 150 ms; open detail (typical
  <200 KiB) < 200 ms; raw JSON 2 MiB mount < 500 ms or the warning path is used; the engine's list
  route p95 < 30 ms at 1,000 receipts (files + SQLite projection). Measure, do not assume.

### 8.7 Tests

- **Pure view-models** (`src/lib/receipts/`, no React/DOM): status mapping (only exact lowercase
  `verified` is accepted/green; unknown/capitalised is muted raw; draft never green), filter
  buckets and counts, coverage text with denominators (`4 of 6`), Not-verified row construction
  (order, why/what/estimate labels `~40 s`/`~2 min`/`~1 h`/`unknown`), contradiction both-sides
  rows, signing state mapping (unsigned / valid-trusted / valid-unknown / invalid / unverifiable),
  attachment state mapping (none / attached / stale / orphaned / conflict), re-check state mapping
  (current / drifted / root unavailable), the "verified requires current re-check" rule, version
  negotiation (v1 receipt renders with the "pre-v2" note), export format descriptions, size guard.
- **Component tests** (Vitest + Testing Library): filter keyboard selection, list selection
  announcement, detail heading order, dialog initial focus + Esc, raw-JSON lazy mount.
- **Playwright**: the three captures (aria snapshots + axe + keyboard journey) on Chromium and
  WebKit, with the command layer mocked through the E2E bridge as step 6/10 established.
- **Engine tests**: real-binary HTTP tests for every new route; the fail-closed table; git fixtures
  (temp repos, argv-only); keyring with a mock store; signature tamper; export golden bytes.
- **Repository gates**: contract goldens, bindings check, `cargo deny`, DAG, licence gate, and the
  claims ledger (§9.1).

---

## 9. Claims and verification: recording vs re-checking

### 9.1 The old claims ledger, and what B2 does with it

The old repository's `docs/claims.md` is a generated table (`id | claim | status | evidence`) whose
rows each name the command that checks them; `scraplib claims` re-runs the checks, `--write`
regenerates the file, and `--full` executes the expensive suite (recipes, scaffold build, eval
tasks, a `cargo test` sample) `[PAIR scraplibrary/tools/scraplib.py §cmd_claims/collect_claims]`.
It has 174 rows `[MEASURED via B1 §11]`. Its honest limitation is stated in the old repo: the status
is two-value `pass` (plus `not-run` when a row is skipped), so "not attempted" and "attempted and
failed" are distinguished only by convention, and a row cannot carry a structured verdict.

B2 adopts the **discipline** (a command per factual claim, a generated table, CI re-runs), not the
table: a `docs/claims.md` + `tools/claims.py` (Python is already the repo-tooling language:
`tools/check_dag.py`) with rows `{id, claim, argv, timeout, tier: cheap|weekly, since, receipt?}`,
statuses `pass | fail | not-run | blocked`, and a `--write`/`--check` pair. Cheap rows run in CI;
expensive rows run weekly; an uncheckable claim is deleted, not softened. A release claim (V6) is a
*receipt* produced by the same engine with `claim.kind=build`/`provenance`, and the release job
refuses unless the derived state is `verified` — the two ledgers meet at that one artifact.

### 9.2 Commands as evidence (the rules)

A command evidence record is meaningful only if it is reproducible by a reader: exact `argv` (no
shell), `cwd` (root-relative), exit code, duration, `captured_at`, stdout/stderr SHA-256 + byte
counts (+ a bounded tail with `output_truncated`), the producer identity/role/tier, the artefact
digest it was bound to, the format and parser that produced any counts, and the environment digest
(allowlisted env hash). A `raw`/unknown format produces **no counts** — the record stands alone.
"Prose is the claim, never evidence" is enforced by construction (R1) and by a UI copy rule.

### 9.3 The three facts the UI must not merge

| fact | question it answers | who produces it | how it is shown |
| --- | --- | --- | --- |
| **recorded** | what did the task claim, and what did it record at the time? | the receipt (immutable seal) | `created_at`, `sealed.sealed_at`, the evidence rows, the stored verdict |
| **re-derived** | is the stored argument internally consistent with its own evidence? | verifier, from the receipt bytes only | "seal matches the derivation" / "the stored verdict does not match the record" (red, export blocked) |
| **re-checked** | does the world (workspace artefact, pinned suite, commit, signature trust) still match what was recorded? | verifier + git reader + keyring | "re-checked at … · workspace unchanged · suite unchanged · commit present · signature valid, key trusted" — or the drift list |

`verified` is displayed only when the derived state is `verified` **and** the re-check is current.
A receipt can be perfectly sealed and internally consistent and still describe a tree that no longer
exists; the UI says exactly that instead of showing a green tick from last week.

### 9.4 Drift, and the difference between "recording" and "re-checking"

| drift | detection | resulting state |
| --- | --- | --- |
| worktree changed since seal (`artifact_sha256` mismatch) | re-check: re-walk + re-hash manifest | re-check `drift` with changed paths; display blocks `verified`; `artifact_drifted` reason; the sealed state is preserved as historical |
| pinned test files edited | re-check: suite digest vs baseline + skip count | `unassessable/test_files_edited` on a re-derive of the pinned facts when the verifier re-collects; the old receipt still shows its sealed state + drift |
| suite hash declared ≠ run | admissibility (collection-time fact) | `unassessable/suite_hash_changed` |
| evidence older than `max_age_s` | derivation from `captured_at` + `created_at` | `partial/stale_evidence` |
| commit rewritten/absent | `git cat-file -e` / `merge-base` | re-check `commit_state: missing|orphaned`; attachment marked orphaned |
| key no longer trusted | keyring lookup | signature `valid · key untrusted`; verdict unchanged, export includes the key and the limitation |

**Re-running is not re-checking.** "Re-run checks" calls `collect` on a *new* receipt (immutability,
R7); "Re-check workspace" only compares the recorded digests to the world and updates the `recheck`
block. The UI has two distinct buttons and two distinct result panels. An automatic re-check on
open is allowed only as a cheap freshness/staleness computation; a full workspace re-hash is an
explicit action with a progress row (the old 55 s lesson: a verification is not an open-time
check).

### 9.5 What "accepted" means

`accepted` is true only for the exact derived state `verified` with a current re-check. `partial` is
never accepted, but a human may **accept the risk** by recording a `review` approval/waiver; the
status stays `partial` and the UI says "accepted at partial by <approver> at <time>" — a sentence
that never becomes a green state. This is R8 preserved into the UI copy.

---

## 10. The chosen stack, stated once

**Model and verdict.** `receipt/2` (dual reader for `receipt/1`), nine rules, five derived states,
closed kind and reason vocabularies, per-kind independence floors, actionable
`coverage.not_run[]`/`unverified[]`/`contradictions[]` rows, `captured_at`/`required`, baseline suite
pin, workspace id, recorded seal, collection state and a separate `recheck` block. `derive` reads
the receipt, never the stored verdict; `verify` compares a digest of the full derived verdict, not
seven fields.

**Evidence.** ACP turn = T4; engine-run argv = T2; imported CI = T1; terminal session = T3 at best;
imported computer-use = T3; approval/waiver never promotes; index and LSP are never evidence.
Subject = the change (git commit/tree/base + worktree manifest), evidence = observations; a receipt
created from a turn is about the workspace, not the transcript.

**Signing and export.** minisign 0.10.0/0.3.0 behind the engine's keyring (`keyring-core` 1.1.0 +
native stores), a local TOFU trust store, DSSE v1.0.2 signing over the exact payload bytes,
in-toto Statement v1, SVR v0.2 properties for every state, **no VSA**, no transparency log. Unsigned
is valid and labelled; a signature never promotes a verdict.

**Git.** argv-only `git` (measured 2.54), `refs/notes/receipts`, one JSONL attachment line per
receipt (inline ≤256 KiB), `append --no-separator`, `cat_sort_uniq` merge into a temp ref,
compare-and-swap `update-ref` for the optional signed notes commit, explicit fetch/push with
detected refspec and conflict states, attach only commit-bound receipts.

**UI.** RAC 1.22.1 + the established shell: list/filter/detail/fail/verify/export/attach/sign with
the old captures' five sections and Not-verified panel, CM6 JSON for raw documents, icon+word+colour
statuses, three-layer a11y gates.

**Claims.** A repo claims ledger (`tools/claims.py`, command per claim, cheap/expensive split) and a
release receipt produced by the same engine; the product UI never shows repo claims.

**Three surprising decisions, plainly:**

1. **A schema bump, not a UI workaround.** receipt/2 restores the old product's actionable rows and
   the facts needed to compute staleness and floors; receipt/1 stays readable and exportable, and
   new receipts are receipt/2 under a new predicate URI. The alternative — deriving "what would
   verify it" in the UI — would put a second verdict engine in TypeScript.
2. **"Verified" is split into recorded / re-derived / re-checked, and the seal check is widened.**
   The shipped crate accepts edits to `verdict.reasons`/`unverified`/`freshness` and never re-hashes
   the workspace; B2 fixes both, shows three facts, and makes workspace/suite/commit drift a first
   class state rather than a stale badge. This is a correctness fix disguised as a UX decision.
3. **DSSE + minisign + SVR, with a local TOFU keyring and no transparency log.** Receipts use the
   offline key family the updater already trusts; the exported attestation is SVR (not a VSA, which
   would require a SLSA level codedon does not assess); and key trust is explicit and local, because
   verifying with the key embedded in the receipt proves only self-consistency. Also (a fourth,
   smaller decision): **git notes are a JSONL append channel, and the receipt's own signature — not
   the notes commit — is the durable proof**, because merges create unsigned commits and notes are
   not fetched by default.

---

## 11. Measured summary (one place)

All `[MEASURED]` on this Windows host, 2026-12-02.

| measurement | value | how |
| --- | --- | --- |
| git version | `git version 2.54.0.windows.1` | `git --version` |
| note with custom ref: add/show/list/get-ref | all exit 0; `list` = `<note-blob> <object>` | throwaway repo, argv-only |
| default `notes append` separator | a blank line between records (raw bytes `}` CRLF CRLF `{`) → invalid strict JSONL | raw note blob bytes |
| `notes append --no-separator` | one line per record (`}` CRLF `{`) | raw note blob bytes |
| fresh clone: notes visible? | no (`for-each-ref refs/notes` empty; `git notes show HEAD` → `error: no note found`, exit 1) | `git clone` of local bare repo |
| fetch refspec | `git fetch origin '+refs/notes/*:refs/notes/*'` makes the note visible | same |
| non-fast-forward notes push | `! [rejected] … (fetch first)`, exit 1 | two clones, both appended |
| safe update + merge | fetch to `refs/notes/remote-receipts`, `-c notes.mergeStrategy=cat_sort_uniq notes merge`, both JSONL lines preserved/sorted/deduped, then push succeeds | same |
| merged notes commit signature | `gpg=N` (unsigned merge commit); the earlier signed commit `eb4061…` is `gpg=G` | `git log --format='%H %P %G?' refs/notes/receipts` |
| signed notes commit | `commit-tree -S` → `gpgsig -----BEGIN SSH SIGNATURE-----`, `%G?=G`, `%GS=lab@example.invalid`, `verify-commit` → `Good "git" signature` | SSH signing config + allowed_signers |
| signed notes commit without allowed signers | `verify-commit` exits 1 with **no output**; `%G?=N` — indistinguishable from unsigned | clone with `gpg.format=ssh` only |
| amend with `notes.rewriteRef` | note copied to the amended commit; old commit keeps its copy | `git commit --amend` |
| rebase | new commit has no note; old commit keeps it | `git rebase` |
| 1 MiB note | `git notes add` **81.3 ms** (warm repo) | stopwatch around the command |
| note on a non-commit object / all-zero oid | works; duplicate add without `-f` exits 1 with `Cannot add notes…` | throwaway repo |
| notes in an empty repo | `fatal: failed to resolve 'HEAD' as a valid ref` (exit 128) | `git init` with no commit |
| `notes add -F -` / `append --no-separator -F -` | accepts the record on stdin (no temp file needed) | piped throwaway repo |
| current receipt crate tests | **23** `#[test]` in `crates/receipt/src/**` | grep |
| current receipt routes | **6** (`GET/POST /v1/receipts`, get, verify, export, sign) of 71 contract routes | `contract/v1/golden/Routes.json` |
| current receipt wire types | **9** structs | `crates/api/src/receipts.rs` |
| current receipt store | 508 lines; file + `receipts_index` row; no `index.jsonl`, no audit | `crates/engine/src/receipts.rs` |
| old product's receipt surface | 3 captures; 5 fixed detail sections; 7 list filters; 15 old verdict cases; 24 old reason codes | `docs/gpui.md`, `receipt-uncertainty.md` |
| old product's receipt code size (read, not ported) | engine `receipt.rs` 221,588 B; GPUI `receipts.rs` 143,667 B | file sizes |
| version facts | minisign 0.10.0 / minisign-verify 0.3.0 (2026-09-25, MIT); keyring-core 1.1.0 (2026-11-20); sigstore 0.15.1 (2026-11-22, Apache-2.0); ssh-key stable 0.6.7 (0.7.0-rc.6); RAC 1.22.1 pinned (latest 1.23.0); DSSE v1.0.2; SVR v0.2; SLSA v1.2 | crates.io/npm/spec fetches |

---

## 12. Risks

| # | risk | P | impact | mitigation | falsifier / early warning |
| --- | --- | --- | --- | --- | --- |
| B2-R1 | **Schema v2 churn** (old receipts, engine tests, UI, contract goldens) | high | medium | dual reader with upcast tests; never write v1; new predicate URI; one bless of revision 8; fixtures for a v1 receipt, a v2 receipt and a tampered v2 | a v1 receipt that fails to list/export; a client that cannot tell v1 from v2 |
| B2-R2 | **Re-check cost/false drift** on large trees (20k files) or a renamed folder | medium | medium | explicit action only; cap 20k files; state "root unavailable"/"too large" honestly; re-hash on the blocking pool with progress | a `verified` receipt shown while the workspace differs; an open that blocks >200 ms |
| B2-R3 | **Overclaiming verification/signature** in copy and badges | medium | high (honesty) | reserved words; five separate facts; copy tests; the claims ledger's own wording rules; a review checklist line for every "verified" string | a screenshot where a lock icon implies the verdict; "verified" on a drift/stale receipt |
| B2-R4 | **Key loss / keyring unavailable** (headless CI, OS keychain reset) | medium | medium | public-key export; explicit file-key fallback for headless with a warning; receipts remain verifiable without the secret; keyring failure is a named code, never a silent unsigned success | a user who cannot verify an old receipt; a signature that disappears after an OS update |
| B2-R5 | **Trust store becomes a rubber stamp** (users click "trust" without comparing) | medium | medium | fingerprint shown with grouping; trust is an explicit action with a confirm; untrusted keys never render as green; no auto-trust on import | a trusted key that no human compared; a signature warning ignored |
| B2-R6 | **Git notes portability/conflicts** confuse users ("where is my receipt?") | high | medium | doctor row + one-click fetch; explicit push; conflict state with commands; JSONL merge; never clobber; stale/orphaned attachment detection | a clone where the receipt is "missing" with no explanation; a lost line after two writers |
| B2-R7 | **Notes commit signature misread as covering attachments** | medium | medium | receipts carry their own signature; notes-head signature shown separately with "best-effort" copy; unsigned-merge fact documented | a UI that says the evidence is signed because the notes ref is |
| B2-R8 | **Collect running arbitrary code** (argv from the UI) | medium | high (security) | explicit preview/confirm; trusted workspace; cwd confinement; env allowlist; timeout/output caps; secret-in-argv refusal; audit; no shell; no agent-triggered collect | any route that runs a command without a user action; a secret in an argv/log |
| B2-R9 | **Evidence-source tier inflation** (terminal/computer-use/imported CI labelled stronger than they are) | medium | high (honesty) | the matrix in §7.1 is the code contract; per-source limitations carried in the receipt; G6 tests each source cannot exceed its tier | a `verified` receipt whose only evidence is a terminal session or an imported bundle |
| B2-R10 | **UI renders an 8 MiB evidence JSON synchronously** | medium | medium | lazy CM6 mount, size guard, download path, virtualized table; measured budget G11 | a detail open that freezes the shell; a 2 MiB receipt that blocks input |
| B2-R11 | **Schema/contract drift across engine, bindings and UI** | medium | medium | one bless, generated TS, drift gates, contract CHANGELOG; the receipt document stays opaque JSON | a UI type that diverges from the golden; a missing bindings check |
| B2-R12 | **Scope creep**: computer-use driver, transparency log, Sigstore, workflow/job receipts (B3) | high | high | explicit deferrals and refusal codes; B2 ships import paths + contracts, not drivers; the no-cut ledger names owners | a B2 that ships a half driver or a fake log; a VSA without a level |
| B2-R13 | **Windows/macOS divergence**: git absent/old, keyring store behaviour, CRLF in note content | medium | medium | git detection + version floor in doctor; keyring mock in CI + real-OS smoke; note lines written with LF (the engine chooses bytes, not the shell) | a macOS attach test skipped; a note whose JSON parsing depends on EOL |
| B2-R14 | **Claims ledger becomes decorative** (rows pass but nothing re-runs) | medium | medium | `--check` in CI for cheap rows, weekly for expensive; a claim without a command is a gate failure; status `not-run` is distinct from `pass` | a `docs/claims.md` row with no command; a claim that fails silently |

---

## 13. B2 gates (each testable, in the repository's gate style)

**G1 — receipt/2 model, dual reader, and the fail-closed table.**
A receipt/2 round-trips through serde with `deny_unknown_fields`; a receipt/1 fixture lists, renders
(with the "pre-v2" note), re-derives and exports as predicate v1; unknown schema/version is refused
(`receipt_schema_unsupported`); the 22-case table of §4.3 passes, including the 15 old cases; a
stored-verdict tamper (reasons/unverified/freshness/coverage detail) makes verify return a mismatch;
no path produces `verified` from prose, and a repo-wide grep/unit guard keeps
`prose_used_as_evidence == false`.

**G2 — derive is self-contained.**
`derive` is a pure function of the receipt's evidence/subject/claim/limits: a property test (seeded)
generates receipts with arbitrary stored `verdict` blocks and proves the derived state is unchanged
when those blocks change (except where the design says the collector declared them — those are
covered by re-check, not derivation). Freshness comes from `captured_at`/`created_at`/`max_age_s`.

**G3 — re-check and drift.**
With a real temp git repo: a sealed receipt re-checks as current; after editing a file, re-check
reports `artifact_drifted` with the changed path and the UI state blocks `verified`; after editing a
pinned test file, the suite check reports `test_files_edited`/`suite_drifted`; a missing root is
"root unavailable" (not a pass); a rewritten/deleted commit is reported; a cache-of-a-cap test
(20k files) is measured and the cap behaviour is explicit.

**G4 — collect.**
Engine-run `cargo test`/`check` (or a fixture command) produces T2 `test`/`build` evidence with
argv/exit/duration/hashes/`captured_at`; a spawn failure is `unverified/tool_unavailable`, a timeout
is `errored/timeout`, a nonzero exit is `contradicted`; duplicate evidence ids are refused; a sealed
receipt refuses collect; an interrupted collect (kill the engine mid-run) is reconciled to
`partial/collection_interrupted` on restart; the 8 MiB receipt cap and output caps are enforced; the
runner is argv-only (static test: no shell invocation) and refuses an argv containing a credential
shape.

**G5 — signing and export.**
minisign sign→verify round trip; a one-byte tamper fails; a valid signature with an untrusted key
reports `signature_trust_unknown` (and never `verified` from the signature); a missing/encrypted key
fails with its code and never silently unsigned; the secret never appears in logs/SQLite/argv/receipt
(tests); the DSSE export signs the exact payload bytes and verifies over
`PAE("application/vnd.in-toto+json", payload)`; unsigned export has `signatures: []` and
`signed:false`; SVR is emitted for every state and its golden validates against the SVR v0.2 shape
(`verifier.policies` present, properties strings); **no VSA is emitted**; a `receipt/1` export keeps
predicate v1.

**G6 — evidence sources and tiers.**
One test per row of §7.1: an ACP turn alone caps at `partial`; an engine T2 run on an intact baseline
reaches `verified`; an imported CI T1 is accepted only with producer role external + digest binding;
a terminal session is `command`/T3 with its limitation and truncated recordings cannot pass; an
imported computer-use bundle is T3/imported and a bundle claiming `effect_verified` without
pre/post digests is refused; **an LSP-diagnostic-only receipt cannot rise above `unverified`**; a
waiver never promotes.

**G7 — git notes.**
Against real temp repos: attach→show round-trip; the note is JSONL with `--no-separator` (no blank
line); `cat_sort_uniq` merge preserves two concurrent attachments and dedupes a re-publish; safe
fetch into a temp ref never clobbers a local attachment; a non-fast-forward push surfaces the
conflict state and the fetch+merge+push sequence succeeds; a signed notes commit verifies with
allowed signers; without allowed signers the UI reports "signature present, unverifiable" (not
"unsigned"); amend with `notes.rewriteRef` copies the note and rebase orphans it (displayed as
orphaned); a dirty receipt is refused for attachment; a non-repo/empty repo/no-git host disables
attach with the reason and never fakes success; two concurrent appenders must not silently lose a
line (retry or explicit `receipt_notes_conflict`); note content ≤256 KiB inline and the size
threshold behaves.

**G8 — contract and storage.**
Revision 8 goldens: summary/list query/collect/recheck/export/sign/attach/keys/notes routes and
types; bindings regenerated and drift-checked; `receipts/index.jsonl` append-only lifecycle events
for every mutation and a startup reconciliation test; atomic write (temp+fsync+rename) and a
power-loss/crash fixture that never exposes a partial receipt; malformed rows counted, not painted;
`sealed_at` from the recorded seal (not mtime); receipt audit rows written.

**G9 — UI parity (the three captures).**
Playwright aria snapshots + axe (zero violations) + pixel/model checks for `receipts`,
`receipt-detail`, `receipt-fail` on Chromium and WebKit: list filter counts and rows, five-section
order, coverage denominators, the Not-verified rows with why/what/estimate, the contradicted both-
sides rendering, the signing honesty line, the drift/verify states; a keyboard-only journey (filter →
open → verify → re-check → export dialog → attach dialog); the empty/loading/error states; NVDA/
Narrator + VoiceOver scripts recorded with AT/OS versions.

**G10 — no colour-only / no fabricated state.**
Automated: only the exact lowercase engine status is green/accepted; an unknown/capitalised status is
muted and raw; draft is never green; every badge's accessible name contains the word and the counted
coverage; a live region announces verify/re-check results; no percentage appears in the receipt UI
(a copy test over the component strings).

**G11 — measured performance.**
List of 200 receipts first paint <150 ms; detail open (typical <200 KiB) <200 ms; raw JSON 2 MiB
mount <500 ms or the size-guard path is used; engine `GET /v1/receipts` p95 <30 ms at 1,000 receipts;
full workspace re-check p95 at 20k files measured and reported (no invented budget; the number is the
gate's output).

**G12 — claims ledger and no-cut ledger.**
`tools/claims.py --check` passes in CI with cheap claims and a weekly job for the expensive ones; a
claim without a command fails the gate; `docs/claims.md` is generated; a written B2 no-cut list names
everything deferred (computer-use driver → B3/Phase 2, jobs/workflows → B3, Sigstore/transparency
log → deferred trigger, SSH signature profile → deferred trigger, VSA → not emitted) and the UI/tests
never claim otherwise.

---

## 14. Proposed edits to PARITY / architecture / contract (not applied)

1. **PARITY B2 row:** name the split — B2a (receipt/2 model + engine store/collect/recheck + list/
   detail/fail UI + export/sign/attach) and B2b (computer-use *driver* evidence, owned by the
   computer-use phase; B2 ships the import contract). Add the three captures explicitly, and state
   that the old v0's "no git-notes, no DSSE signature" limitations are closed by B2a.
2. **§8.6 Receipts:** update to receipt/2 (actionable rows, `captured_at`, per-kind floors, baseline
   suite pin, `collection`, `sealed`, `recheck`), the three-fact verification model, the appendix
   `receipts/index.jsonl` event list, the 8 MiB cap and atomic-write rule, and the "no VSA; SVR
   always" export rule.
3. **§8.7 S3 (keyring):** add the receipt signing key as a named secret (`receipt-signing-key/<id>`,
   service `dev.codedon`) and the headless file-key opt-in with its warning.
4. **§9.5 / packaging:** note that git is invoked, never shipped; the receipt trust anchor is the
   user's minisign key, not the updater key (same family, different key).
5. **§13 A6:** add "a receipt can be signed and still be wrong; a signature never promotes a
   verdict" as an explicit sentence next to "receipts are derived, never authored".
6. **§15 risks:** add B2-R1..R14 (schema churn, re-check cost, notes conflicts, key loss, collect
   security, scope creep).
7. **Contract revision 8:** add the receipt routes/types/error codes in §7.7, a CHANGELOG section,
   and the rule that the receipt document travels as opaque JSON (only summaries are typed).
8. **Claims ledger (V6):** schedule `tools/claims.py` + `docs/claims.md` as a B2 deliverable, with
   the cheap/weekly split and the release-receipt gate (release job fails unless the release
   receipt's derived state is `verified`).
9. **PARITY "no-cut gate" wording:** add that a receipt surface may not say `verified` unless the
   re-check is current, mirroring the existing no-cut rule's honesty intent.

---

## 15. Unverified and open items (each names where it is discharged)

1. **minisign 0.10.0 API exactness for raw box extraction and prehash verification** — read from the
   vendored crate source (`Signature` is `pub(crate)`; `SignatureBox::from_string`/`to_string`/
   `keynum`/`is_prehashed` are public) but not compiled here. *Discharged at G5 by signing/verifying
   a fixture payload and asserting the box bytes.*
2. **DSSE signature interop with a generic verifier** — our `sig` is a minisign box; a third-party
   DSSE verifier must implement the minisign prehash scheme (documented). It is not claimed to be
   verifiable by cosign. *Discharged by the export README/limitation string in G5; a second
   implementation is not built.*
3. **`git notes add/append` concurrency atomicity** — whether git's own update is compare-and-swap
   internally is undocumented here; measured only sequentially. *Discharged at G7 by a two-writer
   race test that must either preserve both lines or surface `receipt_notes_conflict`.*
4. **Note size cost at repository scale** (thousands of commits × inline receipts) — 1 MiB = 81 ms
   on a warm throwaway repo is not a clone/push measurement. *Discharged at G7/G11 with a fixture
   repo of ≥1,000 attachments and a clone/push timing line.*
5. **macOS keyring + git + CRLF behaviour** — this host is Windows. *Discharged at G9/G12 on a macOS
   runner (and a macOS real-app smoke for the keychain).*
6. **Windows Credential Manager item size for the minisign secret** (the key blob is small, but the
   limit is not tested here). *Discharged at G5 on Windows; fallback is the documented file-key mode.*
7. **Whether `receipt/2`'s actionable rows are exactly the old engine's shapes** — read from the old
   `NotRun`/`Unverified`/`Contradiction` structs; encoding names (`camelCase` vs `snake_case`) follow
   the new repo's serde conventions, not the old engine's. *Discharged at G1 by a shape golden and a
   semantic-replay fixture from the old capture data.*
8. **The old captures' exact pixel geometry** (row heights, chip widths) — the parity gate here is
   aria + content + pixel/model; the exact geometry is settled when the captures are ported.
   *Discharged at G9.*
9. **The "Verify workspace" check detector's project matrix** (Cargo/npm/pytest/Make and their
   argv) — proposed, not implemented. *Discharged at G4/G9; a project with no detected check must
   show the disabled state, not a fabricated run.*
10. **The old 174-row claims ledger's exact rows** — B2 adopts the discipline and does not import
    the rows (they describe the old library). *Discharged at G12 by generating this repo's own
    claims from its own commands.*
11. **The release receipt's policy** (which claim kinds/checks a release must carry) — V6 names the
    idea, not the table. *Discharged when B7/release automation lands; B2 only provides the engine
    and the `verified` gate.*
12. **The computer-use evidence contract's final field list** — proposed from `§7.4` and the old
    `computer-use-research.md`; no driver exists to test it. *Discharged when the driver lands; B2's
    import path validates only the shape and refuses unverifiable claims.*

---

## 16. Sources

**Old repo (read; paths relative to `D:\ai projects\storytold\scraplibrary`):**
`docs/receipt-design.md`, `docs/receipt-standards.md`, `docs/receipt-implementations.md`,
`docs/receipt-uncertainty.md`, `docs/receipts.md`, `docs/gpui.md` (§Receipts, §Receipt bridge),
`docs/claims.md`, `docs/rust-engine.md` (§Verification receipts), `tools/scraplib.py` (`claims`,
`collect_claims`), `docs/img/ide-{receipts,receipt-detail,receipt-fail}.png`.

**Old code (read-only, `D:\ai projects\storytold\_research\codedon`):**
`engine/src/receipt.rs` (receipt/1 types, `NotRun`, `Unverified`, `Contradiction`, `Verdict`,
`compute_verdict`, validation, CLI exit codes), `engine/src/server.rs` (old receipt routes),
`engine/tests/receipts.rs`, `desktop/gpui/src/receipts.rs` (list/filter/detail/not-verified/gate/
signing model).

**New repo:**
`docs/PARITY.md`, `docs/DECISIONS.md`, `docs/rebuild-core-architecture.md` (§3.2, §6.8, §7.4, §8.6,
§8.7, §9.5, §13, §14, §15), `docs/scaffold-step10-evidence.md`, `docs/research/step-4-storage-stack.md`,
`step-6-ui-stack.md` (§4.4, §8), `step-9-terminal-stack.md`, `step-10-agent-stack.md` (§8),
`crates/receipt/src/**`, `crates/engine/src/{receipts,agents}.rs`, `crates/engine/src/http/receipts.rs`,
`crates/api/src/{receipts,routes,error}.rs`, `crates/agents/src/{evidence,observer}.rs`,
`crates/terminal/src/client.rs`, `crates/storage/src/write.rs`, `crates/core/src/**` (walker, digest,
secret classifier), `apps/codedon/package.json`, `apps/codedon/src-tauri/src/commands/**`,
`apps/codedon/src/components/**`, `contract/v1/{VERSION,CHANGELOG.md,schema.json}`,
`contract/v1/golden/{Routes,Receipt*,ErrorCodeVocabulary}.json`, `rust-toolchain.toml`, `deny.toml`.

**External (fetched 2026-12-02):**
[crates.io `minisign` 0.10.0 (MIT, 2026-09-25)](https://crates.io/api/v1/crates/minisign) ·
[crates.io `minisign-verify` 0.3.0 (MIT, 2026-09-25)](https://crates.io/api/v1/crates/minisign-verify) ·
[sparse index `keyring-core` 1.1.0 (2026-11-20)](https://index.crates.io/ke/yr/keyring-core) ·
[crates.io `sigstore` 0.15.1 (Apache-2.0, 2026-11-22)](https://crates.io/api/v1/crates/sigstore/0.15.1) ·
[sparse index `ssh-key` (0.6.7 stable, 0.7.0-rc.6)](https://index.crates.io/ss/h-/ssh-key) ·
[DSSE v1.0.2 protocol (PAE, 2024-05-10)](https://raw.githubusercontent.com/secure-systems-lab/dsse/v1.0.2/protocol.md) ·
[DSSE v1.0.2 envelope (parsing rules)](https://raw.githubusercontent.com/secure-systems-lab/dsse/v1.0.2/envelope.md) ·
[in-toto Statement v1](https://raw.githubusercontent.com/in-toto/attestation/main/spec/v1/statement.md) ·
[in-toto SVR v0.2](https://raw.githubusercontent.com/in-toto/attestation/main/spec/predicates/svr.md) ·
[SLSA v1.2 Verification Summary Attestation](https://slsa.dev/spec/v1.2/verification_summary) ·
[Sigstore Rekor v2 GA (2025-10)](https://blog.sigstore.dev/) ·
[npm `react-aria-components` latest 1.23.0](https://registry.npmjs.org/react-aria-components/latest) ·
[npm `@tanstack/react-virtual` 3.14.31](https://registry.npmjs.org/@tanstack/react-virtual/latest) ·
[minisign CLI 0.10 release notes (prehashing default)](https://newreleases.io/project/github/jedisct1/minisign/release/0.10).

