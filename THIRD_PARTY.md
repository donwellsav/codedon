# Third-party components (Rust + vendored)

One row per third-party component in the shipped tree, as required by
`docs/rebuild-core-architecture.md` §12.3 rule 3. The row records origin, exact version/commit,
copyright holder, licence and any modification. The machine gate is `cargo deny` against
`deny.toml`; this file is the audit trail and the place the licence text in `LICENSES/` is
justified from.

**Policy.** Only `MIT`, `Apache-2.0`, `BSD-2-Clause`, `BSD-3-Clause`, `ISC`, `Unicode-3.0` and
`Zlib` are accepted. `AGPL`, `GPL`, `LGPL`, `FSL`, `SSPL` and unlicensed crates are banned.
`MPL-2.0` may only ever appear as a written per-crate exception for **unmodified, dev-only**
dependencies (none currently). A vendored crate keeps its own upstream `LICENSE`, `README`,
upstream tests and a `SCRAP-*.md`-style provenance note.

## Rust and vendored components

| Component | Version | Origin (registry / git / vendored) | Commit or tarball SHA-256 | Copyright | Licence | Modifications |
| --- | --- | --- | --- | --- | --- | --- |
| _(none yet)_ | | | | | | |

_At scaffold step 1 the workspace has no third-party dependencies: it contains only
`codedon-model`, `codedon-api` and `codedon-core`. Rows are added by the step that introduces
the dependency._

## Related files

- `THIRD_PARTY-WEB.md` — npm dependencies of `apps/codedon`, arrives with step 6.
- `LICENSES/README.md` — licence texts and the add-a-licence policy.
- `deny.toml` — the machine-enforced allow-list, bans and sources.
