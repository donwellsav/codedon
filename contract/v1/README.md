# codedon `/v1` contract — golden set and change policy

This directory is the machine-readable record of the `/v1` wire contract. The Rust source of
truth is `crates/api/src`; the files here are the *detector* that makes an unannounced change
fail CI.

```
contract/v1/
  VERSION          # contract=codedon-api, version=v1, schema_revision=N, schema_digest=fnv1a128:…
  schema.json      # manifest: every case, its golden file and its per-case digest
  CHANGELOG.md     # one section per schema_revision, in order
  golden/<Name>.json   # canonical JSON of one fixture instance per public wire type
```

## What is covered

Every public type in `codedon-api` that crosses the wire, plus the `codedon-model` types those
types carry (ids, timestamp, paths, file entries, diff shapes, workspace summary, event
envelope/payloads, receipt/verdict *references*) and two vocabulary snapshots
(`ErrorCodeVocabulary`, `EventTypeVocabulary`) and the route table (`Routes`). The fixture
registry in `crates/api/tests/support/fixtures.rs` is the list; `EXPECTED_CASE_COUNT` makes a
silent shrink a test failure.

## Canonical JSON

- Struct declaration order, no whitespace, one trailing newline in the file.
- Enums are lowercase `snake_case` strings; ids are prefixed strings; timestamps are RFC 3339
  UTC with milliseconds; paths are canonical forward-slash text.
- **Optional fields are omitted when absent** (`skip_serializing_if`). Only the event envelope's
  `workspace` is explicitly `null` when an event is not workspace-scoped.
- A field reorder is a contract change: the comparison is byte-exact on purpose.

## The digest

`schema_digest = fnv1a128:` + 32 hex digits over `name\0canonical\n` for every case, sorted by
name. FNV-1a-128 is used because this is a change detector, not a security hash: no adversary,
no secret, and the wire crate (`codedon-api`) must stay dependency-light. The real integrity
control is the byte comparison of every golden file.

## Changing the contract

1. Change the Rust types (or route table / vocabularies) and update the fixture in
   `crates/api/tests/support/fixtures.rs` so it uses the new shape.
2. Run `cargo test -p codedon-api --test contract` — it fails with the drifted case named; that
   is the gate working.
3. Re-bless:
   ```text
   cargo test -p codedon-api --test contract -- --ignored bless_contract --nocapture
   ```
   Bless writes `golden/*.json` and `schema.json`, removes orphan goldens, and prints the new
   digest. It deliberately does **not** touch `VERSION` or `CHANGELOG.md`.
4. Edit `contract/v1/VERSION`: copy the printed `schema_digest`, set `schema_revision` to the
   previous revision + 1. Edit `crates/api/src/contract.rs`'s `SCHEMA_REVISION` to match.
5. Add a `## schema_revision N` section to `CHANGELOG.md` describing the change.
6. Run the contract test again: it checks goldens ↔ `schema.json` ↔ `VERSION` ↔
   `SCHEMA_REVISION` ↔ `CHANGELOG.md`, and the semantic gate test proves the bump is what
   allowed the change.

A digest-only edit (changing `schema_digest` without moving `schema_revision`) is refused by
the gate test.

## Version policy (normative)

- **Additive** change (new optional field, new type, new error/event value): bump
  `schema_revision`, add the CHANGELOG section, re-bless. The engine and UI ship in one bundle
  (step 6), so this is the normal case.
- **Breaking** change (rename/remove/retype a field, remove an error code or event type, change
  a path/route shape, change a status mapping): bump the *wire* version (`v1` → `v2`) and keep
  serving `v1` until the UI ships the regenerated bindings. A breaking change announced only by
  a `schema_revision` bump is *not* sufficient for the handshake, even though the golden gate
  cannot tell semantic intent from an additive change. That judgement is a review rule; the
  test that can enforce it mechanically is the `v2` route prefix plus the handshake refusal
  (`contract_mismatch`).
- The digest is never asserted to be a hash of anything security-relevant, and nothing may
  depend on digest *values* beyond equality.

## The version handshake

`contract/v1/VERSION`'s `version` equals the `CONTRACT_VERSION` const and the `/v1` route
prefix; health responses carry `contract: { version, schema_revision }`, and the shell refuses
to use an engine whose `version` differs (error code `contract_mismatch`). `schema_revision`
mismatches are a warning until step 6's bindings drift check makes them fatal.

## CI

`.github/workflows/ci.yml` runs the exact same `cargo test -p codedon-api --test contract` as
the workspace test job; there is no separate "contract" job and no way to skip it.
