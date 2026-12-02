# LICENSES/

Full texts of the third-party licences this product is allowed to ship, plus the policy for
adding new ones. The allow-list itself is machine-enforced by `deny.toml` + `cargo deny` and
proven by `tools/check-licence-gate.ps1`; this directory is the human-readable record required
by `docs/rebuild-core-architecture.md` §12.3 rule 3.

## Allowed licences

| SPDX id | family | where the text goes when first used |
| --- | --- | --- |
| `MIT` | permissive | `LICENSES/MIT.txt` |
| `Apache-2.0` | permissive | `LICENSES/Apache-2.0.txt` |
| `BSD-2-Clause` | permissive | `LICENSES/BSD-2-Clause.txt` |
| `BSD-3-Clause` | permissive | `LICENSES/BSD-3-Clause.txt` |
| `ISC` | permissive | `LICENSES/ISC.txt` |
| `Unicode-3.0` | permissive (Unicode data/tables) | `LICENSES/Unicode-3.0.txt` |
| `Zlib` | permissive | `LICENSES/Zlib.txt` |

Canonical texts are copied verbatim from the SPDX License List
(<https://github.com/spdx/license-list-data/tree/main/text>), unmodified.

## Banned licences

`AGPL-3.0-only`, `AGPL-3.0-or-later`, all `GPL-*`, all `LGPL-*`, `FSL-1.1-*`, `SSPL-1.0`, and
any crate without a licence file. They are denied by omission from the allow-list (cargo-deny
denies everything not explicitly allowed), and the fixture gate proves the denial actually
fails the build. `MPL-2.0` is only ever tolerated as a written per-crate exception for
unmodified dev-only dependencies; there are none.

## Current state at scaffold step 1

The dependency graph is the three first-party crates only — **zero third-party Rust crates** —
so no licence texts are needed yet. Each text is added in the same pull request that first
pulls in a crate under that licence, together with its `THIRD_PARTY.md` row. `apps/codedon`
(npm) has its own `THIRD_PARTY-WEB.md`, which arrives with step 6.

No file in this directory may be edited to fit a dependency: if a licence text does not match
the canonical SPDX text, the dependency is not allowed.
