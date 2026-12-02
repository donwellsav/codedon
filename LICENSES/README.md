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
| `CC0-1.0` | public-domain dedication (permissive) | `LICENSES/CC0-1.0.txt` |
| `BSL-1.0` | permissive (Boost) | `LICENSES/BSL-1.0.txt` |
| `Unlicense` | public-domain dedication (permissive) | `LICENSES/Unlicense.txt` |

Canonical texts are copied verbatim from the SPDX License List
(<https://github.com/spdx/license-list-data/tree/main/text>), unmodified.

## Phase B1: the embedded report engine's fonts (a recorded exception)

`codedon-library`'s optional `pdf` feature embeds **Typst 0.15.1** and its bundled fonts. The
crate is Apache-2.0, but three of the font sets it carries are not:

| font set | licence | text |
| --- | --- | --- |
| Libertinus Serif | SIL OFL-1.1 | `LICENSES/typst-assets-NOTICE.txt` |
| New Computer Modern | GUST Font License 1.0 (+ LPPL for sources) | `LICENSES/typst-assets-NOTICE.txt` |
| DejaVu Sans Mono | Bitstream Vera / DejaVu terms | `LICENSES/typst-assets-NOTICE.txt` |

`typst-assets-NOTICE.txt` is the crate's own NOTICE, copied verbatim (it contains the complete
OFL-1.1, GUST-FONT-LICENSE and Bitstream notices); `typst-assets-LICENSE.txt` is its crate
LICENSE. The fonts are embedded in the Typeset output only through Typst's pinned asset table;
they are deliberately **not** added to the `deny.toml` general allow-list, because no other
dependency or product code may rely on OFL/GUST terms. `THIRD_PARTY.md` records the same
decision. The exception is written, per-crate and single-purpose — the same discipline as the
MPL-2.0 exceptions.

## Banned licences

`AGPL-3.0-only`, `AGPL-3.0-or-later`, all `GPL-*`, all `LGPL-*`, `FSL-1.1-*`, `SSPL-1.0`, and
any crate without a licence file. They are denied by omission from the allow-list (cargo-deny
denies everything not explicitly allowed), and the fixture gate proves the denial actually
fails the build. `MPL-2.0` is only ever tolerated as a written per-crate exception for
unmodified dev-only dependencies; there are none.

## Current state at scaffold step 5

Step 3 added the engine daemon's stack (`axum`, `tower-http`, `tokio`, `tokio-util`, `tracing`,
`tracing-subscriber`, `tracing-appender`, `clap`, `anyhow`, `getrandom`, `subtle`, `zeroize`,
`fs4` and their transitive dependencies; the full table and checksums are in `THIRD_PARTY.md`).
Step 4 added the storage stack (`rusqlite` 0.43.0 `bundled` + `backup`, `sha2`, `hex`,
`crc32fast`, `atomic-write-file`) and its transitive closure. The licence texts the graph needs
are present:

| file | used by |
| --- | --- |
| `MIT.txt` | `serde`, `serde_json`, `thiserror`, `uuid`, `axum`, `tokio`, `tracing`, `tower-http`, `clap`, `hyper`, `rusqlite`, `libsqlite3-sys`, `sha2`, `hex`, `crc32fast`, most transitive crates; `memchr` under its MIT option (`Unlicense OR MIT`) |
| `Apache-2.0.txt` | the same crates, which are all `MIT OR Apache-2.0` dual-licensed, plus `getrandom`/`zeroize`/`fs4`/`sha2`/`crc32fast` |
| `Unicode-3.0.txt` | `unicode-ident` (`(MIT OR Apache-2.0) AND Unicode-3.0`), i.e. the Unicode tables |
| `BSD-3-Clause.txt` | `subtle` (**BSD-3-Clause**, the constant-time token comparison), `atomic-write-file` 0.3.1 (**BSD-3-Clause**, the atomic draft/settings write), `matchit` (`MIT AND BSD-3-Clause`) and `symlink` |
| `Zlib.txt` | `foldhash` 0.2.0 (**Zlib**), reached through `hashbrown` from `libsqlite3-sys`; added with step 4 because that is the step that first pulls it into the shipped graph |
| `CC0-1.0.txt` | `notify` 9.0.0 (**CC0-1.0**, the watcher backend); added with step 5, the step that first ships it |
| `BSL-1.0.txt` | `xxhash-rust` 0.8.21 (**BSL-1.0**), an unconditional dependency of `notify`; added with step 5 |
| `0BSD.txt` | `recvmsg` 1.0.0 (BSD Zero Clause, the Unix `SCM_RIGHTS` fd handover) and `doctest-file` 1.1.1 (portable-pty's doctest helper), both inside the vendored daemon's closure; added with step 9. 0BSD is MIT minus the attribution requirement and is OSI-approved, so it is allow-listed in `deny.toml` with that written reason |
| `orca-MIT.txt` | the **vendored** terminal daemon `vendor/terminald` (Orca `native/orca-terminal-host`, MIT © 2026 Lovecast Inc., commit `bea9cdd3be`). `vendor/terminald/LICENSE` is the same upstream text unmodified; the vendored crate's dependency closure (`alacritty_terminal` Apache-2.0, `portable-pty`/`interprocess`/`nix`/`serde`/`uuid` MIT or Apache-2.0) is covered by `MIT.txt` and `Apache-2.0.txt`. Added with step 9 |
| `Unlicense.txt` | policy alignment (the `Unlicense OR MIT` crates — `ignore`, `walkdir`, `same-file`, `memchr` — are all satisfied by the MIT branch, but §12's policy names the family); added with step 5 |

Step 9 added the vendored terminal daemon and `crates/terminal`; its graph is covered by the existing texts plus `orca-MIT.txt`.

Step 5 added the core stack (`ignore` 0.4.35, `notify` 9.0.0, `notify-debouncer-full` 0.8.0,
`tokio-stream` 0.1.19, macOS-only `unicode-normalization` 0.1.26) and its transitive closure; the
three public-domain/permissive families above are load-bearing for that stack and are now in both
`deny.toml` and this directory.

The remaining allow-listed texts (`BSD-2-Clause`, `ISC`) are added in the same change
that first pulls in a crate whose licence needs them. `apps/codedon` (npm) has its own
`THIRD_PARTY-WEB.md`, which arrives with step 6.

No file in this directory may be edited to fit a dependency: if a licence text does not match
the canonical SPDX text, the dependency is not allowed.
