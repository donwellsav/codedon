# Third-party components (Rust + vendored)

One row per third-party component in the shipped tree, as required by
`docs/rebuild-core-architecture.md` §12.3 rule 3. The row records origin, exact version/commit,
copyright, licence, and any modification. The machine gate is `cargo deny` against `deny.toml`;
this file is the audit trail and the place the licence text in `LICENSES/` is justified from.

**Policy.** Only `MIT`, `Apache-2.0`, `BSD-2-Clause`, `BSD-3-Clause`, `ISC`, `Unicode-3.0` and
`Zlib` are accepted. `AGPL`, `GPL`, `LGPL`, `FSL`, `SSPL` and unlicensed crates are banned.
`MPL-2.0` may only ever appear as a written per-crate exception for **unmodified, dev-only**
dependencies (none currently). A vendored crate keeps its own upstream `LICENSE`, `README`,
upstream tests and a `SCRAP-*.md`-style provenance note.

**Step 2 status.** Scaffold step 2 added the first third-party dependencies:
`codedon-model` takes `serde`, `serde_json`, `thiserror`, `uuid` (exactly the §3.2 rule 1 budget),
and `codedon-api` takes `serde`, `serde_json`, `thiserror` and `codedon-model`. All are pinned
exactly in the workspace `[workspace.dependencies]` (`=1.0.229`, `=1.0.154`, `=2.0.21`,
`=1.29.3`) and frozen in `Cargo.lock`; `cargo deny check` passes with **no `deny.toml` change**
(every licence is already in the allow-list).

## Rust components built for the shipped platforms (Windows + macOS)

Resolved from `cargo metadata --locked`; checksums are the `Cargo.lock` registry checksums.
Copyright is the notice found in the crate's bundled licence files (Apache-2.0 files carry no
copyright line, so "crate authors (see bundled LICENSE)" is recorded rather than invented).

| Component | Version | Origin (registry / git / vendored) | Tarball SHA-256 | Copyright | Licence | Modifications |
| --- | --- | --- | --- | --- | --- | --- |
| `cfg-if` | 1.0.5 | crates.io | `4e7648175b45a9a48536d676f68d918270699102aa8dab5496df06904c914600` | Copyright (c) 2014 Alex Crichton | MIT OR Apache-2.0 | none |
| `getrandom` | 0.4.3 | crates.io | `300e883d756b2e4ec94e02791f39b04b522276138852cfc41d9fb7e904106099` | Copyright (c) 2018-2026 The rust-random Project Developers | MIT OR Apache-2.0 | none |
| `itoa` | 1.0.19 | crates.io | `3bd1574e617a9a6c1f8f8181bd7e841e1f20e4277607ef28945765188d6284d4` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `libc` | 0.2.191 | crates.io | `65cd87c9a6d60536580b316ad985726104730a5151c99845f2490428ef91240a` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `memchr` | 2.8.3 | crates.io | `cf8baf1c55e62ffcace7a9f06f4bd9cd3f0c4beb022d3b367256b91b87513d98` | Copyright (c) 2015 Andrew Gallant | Unlicense OR MIT | none |
| `proc-macro2` | 1.0.107 | crates.io | `985e7ec9bb745e6ce6535b544d84d6cd6f7ad8bd711c398938ae983b91a766d9` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `quote` | 1.0.47 | crates.io | `1fbf4db142a473a8d80c26bbf18454ed458bf8d26c8219c331daecfdbd079001` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `rustversion` | 1.0.23 | crates.io | `cf54715a573b99ac80df0bc206da022bcd442c974952c7b9720069370852e21f` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `serde` | 1.0.229 | crates.io | `4148590afebada386688f18773da617792bf2ef03ffc1e4cbd2b1d45b023e0ba` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `serde_core` | 1.0.229 | crates.io | `67dca2c9c51e58a4791a4b1ed58308b39c64224d349a935ab5039aa360942a48` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `serde_derive` | 1.0.229 | crates.io | `e7a5d71263a5a7d47b41f6b3f06ba276f10cc18b0931f1799f710578e2309348` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `serde_json` | 1.0.154 | crates.io | `e7e9cc8b1b85264074fbcc02a88680c4096b1e47df8f739dceb03bf482f04bd6` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `syn` | 3.0.10 | crates.io | `4ae9ccbea3a7b0b09443036490c8f34a8b1b760fd345e5c0dae0aac718faea79` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `thiserror` | 2.0.21 | crates.io | `09e52cb86a36cede5cb101bf8908837b3e4c6e5e59fe7fd85c23fb56200d189e` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `thiserror-impl` | 2.0.21 | crates.io | `fe5197923287db20a58125f0bc85c062f7f2c892de97b18c356f9efb14b28524` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `unicode-ident` | 1.0.27 | crates.io | `a2c754d6c33795a1c324727428e5a7dedb5b06195f9890bdbcba760d3e246563` | Copyright © 1991-2023 Unicode, Inc. | (MIT OR Apache-2.0) AND Unicode-3.0 | none |
| `uuid` | 1.29.3 | crates.io | `3c14b15dffa2f4bd712103e857140aa04a4f2ff6e955c77d7eb8e53ee02a3b64` | Copyright (c) 2014 The Rust Project Developers | Apache-2.0 OR MIT | none |
| `zmij` | 1.0.23 | crates.io | `29666d0abbfad1e3dc4dcf6144730dd3a3ab225bbbdac83319345b1b44ccfc1b` | crate authors (see bundled LICENSE) | MIT | none |

`unicode-ident`'s `Unicode-3.0` text is in `LICENSES/` (added with the first dependency that
needs it — it was already allow-listed in step 1).

## Target-only components (in the lockfile, never built for Windows/macOS)

These appear in the resolved graph for `cfg(windows)`/`cfg(unix)`-irrelevant targets (wasm32,
UEFI) pulled in by `getrandom`/`uuid`'s `cfg` branches. They are recorded for honesty; the
shipped Windows and macOS binaries never compile or link them, and `cargo deny`'s graph is
limited to the two shipped targets (`deny.toml [graph] targets`).

| Component | Version | Origin | Copyright | Licence | Note |
| --- | --- | --- | --- | --- | --- |
| `bumpalo` | 3.20.4 | crates.io | Copyright (c) 2019 Nick Fitzgerald | MIT OR Apache-2.0 | wasm32 only |
| `futures-core` | 0.3.34 | crates.io | Copyright (c) 2016 Alex Crichton | MIT OR Apache-2.0 | wasm32 only |
| `futures-task` | 0.3.34 | crates.io | Copyright (c) 2016 Alex Crichton | MIT OR Apache-2.0 | wasm32 only |
| `futures-util` | 0.3.34 | crates.io | Copyright (c) 2016 Alex Crichton | MIT OR Apache-2.0 | wasm32 only |
| `js-sys` | 0.3.107 | crates.io | Copyright (c) 2014 Alex Crichton | MIT OR Apache-2.0 | wasm32 only |
| `pin-project-lite` | 0.2.18 | crates.io | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | wasm32 only |
| `r-efi` | 6.0.0 | crates.io | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 OR LGPL-2.1-or-later | UEFI only; **the LGPL option is not selected** — the crate is used under MIT/Apache-2.0 if it is ever built, and it is not built for the shipped targets |
| `slab` | 0.4.12 | crates.io | Copyright (c) 2019 Carl Lerche | MIT | wasm32 only |
| `wasm-bindgen` | 0.2.130 | crates.io | Copyright (c) 2014 Alex Crichton | MIT OR Apache-2.0 | wasm32 only |
| `wasm-bindgen-macro` | 0.2.130 | crates.io | Copyright (c) 2014 Alex Crichton | MIT OR Apache-2.0 | wasm32 only |
| `wasm-bindgen-macro-support` | 0.2.130 | crates.io | Copyright (c) 2014 Alex Crichton | MIT OR Apache-2.0 | wasm32 only |
| `wasm-bindgen-shared` | 0.2.130 | crates.io | Copyright (c) 2014 Alex Crichton | MIT OR Apache-2.0 | wasm32 only |

## Vendored crates

None yet; `vendor/terminald/` arrives with step 9 and carries its own `LICENSE`, `README`,
upstream tests and a provenance note.

## Related files

- `THIRD_PARTY-WEB.md` — npm dependencies of `apps/codedon`, arrives with step 6.
- `LICENSES/README.md` — licence texts and the add-a-licence policy.
- `deny.toml` — the machine-enforced allow-list, bans and sources.
- `contract/v1/` — the wire contract these dependencies serialise; not a dependency table.
