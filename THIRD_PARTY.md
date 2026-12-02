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

**Step 3 status.** Scaffold step 3 added the engine daemon (`codedond`) and therefore the HTTP /
lifecycle stack from `docs/research/step-3-engine-stack.md`: `axum` 0.8.9 (MIT), `tower-http`
0.7.1 (MIT), `tokio` 1.54.1 (MIT), `tokio-util` 0.7.20 (MIT), `tracing` 0.1.44,
`tracing-subscriber` 0.3.23, `tracing-appender` 0.2.5 (MIT), `clap` 4.6.10 (MIT OR Apache-2.0),
`anyhow` 1.0.105 (MIT OR Apache-2.0), `getrandom` 0.4.3 (MIT OR Apache-2.0), `subtle` 2.6.1
(**BSD-3-Clause**, already in the `deny.toml` allow-list), `zeroize` 1.9.2 (Apache-2.0 OR MIT)
and `fs4` 1.1.1 (MIT OR Apache-2.0). Everything is pinned exactly in
`[workspace.dependencies]` and frozen in `Cargo.lock`; `cargo deny check` passes with **no
`deny.toml` change** (every licence was already in the allow-list), and the two new licence texts
that the graph needs (`BSD-3-Clause` via `subtle`, plus the already-present `Unicode-3.0`) are in
`LICENSES/`.

**Step 4 status.** Scaffold step 4 added `codedon-storage` (SQLite, migrations, write-behind,
crash-draft journal) and therefore the storage stack from
`docs/research/step-4-storage-stack.md` §2.1: `rusqlite` 0.43.0 (`bundled`, `backup`; MIT;
bundles SQLite **3.54.1**, public domain, via `libsqlite3-sys` 0.40.0), `sha2` 0.11.3
(MIT OR Apache-2.0), `hex` 0.4.3 (MIT OR Apache-2.0), `crc32fast` 1.5.6
(MIT OR Apache-2.0) and `atomic-write-file` 0.3.1 (**BSD-3-Clause**). There is **no
`deny.toml` change**: the whole closure (132 registry components for at least one shipped
target, measured by the generator below) is inside the existing allow-list. The one licence
text the step adds is **`Zlib`** (`LICENSES/Zlib.txt`), needed by `foldhash` 0.2.0, which
arrives through `hashbrown` (a `libsqlite3-sys` dependency); `BSD-3-Clause` was already
present for `subtle`. `Cargo.lock` was updated in the same change and
`python tools/gen_third_party.py --check` is drift-free.

**How the generated tables below are produced.** `python tools/gen_third_party.py --write` reads
`Cargo.lock` (exact versions + tarball checksums), `cargo metadata` (declared SPDX licence) and
`cargo tree --target x86_64-pc-windows-msvc` / `--target aarch64-apple-darwin` (what is actually
in the graph for each shipped platform). A crate that is only reachable for wasm32/UEFI/other
Unices is listed in the second table and is never built for the product; that split is the same
one `deny.toml`'s `[graph] targets` makes for the machine check. Do not edit the generated rows by
hand; re-run the generator after a dependency change and review the diff.

## Direct dependencies and why each one is here

| Crate | Direct dependant | Why exactly this dependency |
| --- | --- | --- |
| `serde` 1.0.229, `serde_json` 1.0.154 | model, api, engine | the wire format is JSON and the contract goldens are canonical serde_json output (research §9.1) |
| `thiserror` 2.0.21 | model, api, engine | typed error enums with stable messages at the crate boundary |
| `uuid` 1.29.3 | model, engine | prefixed ids in the vocabulary; UUID v7 request ids in engine logs |
| `axum` 0.8.9 | engine | tower-native HTTP router/serve; the only choice that keeps §10 V2's `oneshot` contract harness (research §3.2) |
| `tower-http` 0.7.1 | engine | `csrf` (Go 1.25 CrossOriginProtection scheme), `timeout`, `trace`, `catch-panic`; the request-body layers are deliberately not used — see the Q2 note in `docs/scaffold-step3-evidence.md` |
| `tokio` 1.54.1 | engine | the only runtime axum serves on; async-std is discontinued (RUSTSEC-2025-0052) |
| `tokio-util` 0.7.20 | engine | `CancellationToken` + `TaskTracker`: the drainable shutdown of research §4.3–4.4 |
| `clap` 4.6.10 | engine | `serve`/`status`/`stop`/`doctor` with honest exit codes |
| `anyhow` 1.0.105 | engine | binary-level error context (the library errors stay typed) |
| `tracing` 0.1.44, `tracing-subscriber` 0.3.23, `tracing-appender` 0.2.5 | engine | JSON logs to a bounded file, human logs on stderr; the size rotation is ours (research §10.1) |
| `getrandom` 0.4.3 | engine | 32 random bytes for the bearer token from the OS CSPRNG |
| `subtle` 2.6.1 | engine | constant-time token comparison |
| `zeroize` 1.9.2 | engine | the token is wiped when the process drops it |
| `fs4` 1.1.1 | engine | the kernel file lock behind single instance (`LockFileEx` / `flock`) |
| `rusqlite` 0.43.0 (`bundled`, `backup`) | storage | the SQLite wrapper; `bundled` compiles SQLite 3.54.1 (FTS5/RTREE/STAT4/JSON) so Windows and macOS cannot disagree, `backup` is kept for the restore-in-place path (research §3, §10) |
| `sha2` 0.11.3, `hex` 0.4.3 | storage | the migration ledger's SHA-256 over CRLF-normalised migration bytes (research §4) |
| `crc32fast` 1.5.6 | storage | the two CRC32s of the `CDR2` crash-draft record (research §7) |
| `atomic-write-file` 0.3.1 | storage | temp → fsync → rename for drafts, settings and snapshots; BSD-3-Clause, allow-listed (research §7.3) |
| `tempfile` 3.27.0 | engine (dev only) | throw-away data directories for the real-binary integration gate; not shipped |
| `rusqlite` (dev) | storage, engine (dev only) | crafting foreign fixture databases in the gates; the shipped engine never links rusqlite directly |

<!-- BEGIN GENERATED THIRD-PARTY TABLES -->

Generated by `tools/gen_third_party.py` from `Cargo.lock` and `cargo tree`; do not edit these rows by hand.

### Built for the shipped platforms (Windows x86-64 and macOS arm64)

309 registry components are in the dependency graph for at least one shipped target. Checksums are the `Cargo.lock` registry checksums; licence strings are the declared SPDX expressions.

| Component | Version | Origin | Tarball SHA-256 | Copyright | Licence | Modifications |
| --- | --- | --- | --- | --- | --- | --- |
| `agent-client-protocol` | 5.6.1 | crates.io (shipped target) | `e2889673b9bc92e57857cb780f5431b684840c78a95a8edaa4afc00293d10dda` | crate authors (see bundled LICENSE) | Apache-2.0 | none |
| `agent-client-protocol-derive` | 5.6.1 | crates.io (shipped target) | `28022fad62329e9d350c3ddf818b6966b91196ef948e772d9a4d27f441f955f3` | crate authors (see bundled LICENSE) | Apache-2.0 | none |
| `agent-client-protocol-schema` | 1.22.0 | crates.io (shipped target) | `650e76dae0c8d3e772acb35184e6dd4defa0e15e130c96bf4c4586597f1f2d91` | crate authors (see bundled LICENSE) | Apache-2.0 | none |
| `aho-corasick` | 1.1.5 | crates.io (shipped target) | `c982642fa9e8606056828ee9a8505737230110bb1099153c79efe865c59d12ba` | crate authors (see bundled LICENSE) | Unlicense OR MIT | none |
| `alacritty_terminal` | 0.26.0 | crates.io (shipped target) | `bda177466b9524d59f1b12f0dd30b68696788e9992a7e959021c4a0ed96fcf59` | crate authors (see bundled LICENSE) | Apache-2.0 | none |
| `anstream` | 1.0.0 | crates.io (shipped target) | `824a212faf96e9acacdbd09febd34438f8f711fb84e09a8916013cd7815ca28d` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `anstyle` | 1.0.14 | crates.io (shipped target) | `940b3a0ca603d1eade50a4846a2afffd5ef57a9feac2c0e2ec2e14f9ead76000` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `anstyle-parse` | 1.0.0 | crates.io (shipped target) | `52ce7f38b242319f7cabaa6813055467063ecdc9d355bbb4ce0c68908cd8130e` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `anstyle-query` | 1.1.5 | crates.io (shipped target) | `40c48f72fd53cd289104fc64099abca73db4166ad86ea0b4341abe65af83dadc` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `anstyle-wincon` | 3.0.11 | crates.io (shipped target) | `291e6a250ff86cd4a820112fb8898808a366d8f9f58ce16d1f538353ad55747d` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `anyhow` | 1.0.105 | crates.io (shipped target) | `2cb931c189b85683d69a5cfad41d4d418671e1ac413dd209f3f2fc31e3cfd902` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `arrayvec` | 0.7.9 | crates.io (shipped target) | `47a64a0fd06e123e9e3cf3ad01432af17dcab8185e8023edcf184fe696f9675d` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `async-channel` | 2.5.0 | crates.io (shipped target) | `924ed96dd52d1b75e9c1a3e6275715fd320f5f9439fb5a4a11fa51f4221158d2` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `async-io` | 2.6.0 | crates.io (shipped target) | `456b8a8feb6f42d237746d4b3e9a178494627745c3c56c6ea55d92ba50d026fc` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `async-lock` | 3.5.0 | crates.io (shipped target) | `0876700b0d007ad25d5508865a4259c3af9af6d296bf663a0d586d0bc3369f6f` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `async-process` | 2.5.0 | crates.io (shipped target) | `fc50921ec0055cdd8a16de48773bfeec5c972598674347252c0399676be7da75` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `async-signal` | 0.2.14 | crates.io (shipped target) | `52b5aaafa020cf5053a01f2a60e8ff5dccf550f0f77ec54a4e47285ac2bab485` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `async-task` | 4.7.1 | crates.io (shipped target) | `8b75356056920673b02621b35afd0f7dda9306d03c79a30f5c56c44cf256e3de` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `async-trait` | 0.1.92 | crates.io (shipped target) | `82f6aeea286b8eb4dd3431a1be1b59d290ace00f5bfd8e2a159bc2a05e2c1667` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `atomic-waker` | 1.1.2 | crates.io (shipped target) | `1505bd5d3d116872e7271a6d4e16d81d0c8570876c8de68093a09ac269d8aac0` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `atomic-write-file` | 0.3.1 | crates.io (shipped target) | `ae67d5c03ee972c101a1d8db3ddbf8a9c819ad1ea9d6fd9cd385605547b60edb` | crate authors (see bundled LICENSE) | BSD-3-Clause | none |
| `autocfg` | 1.5.1 | crates.io (shipped target) | `f2032f911046de80f0a198e0901378627c33f59ea0ac00e363d481118bd70a53` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `axum` | 0.8.9 | crates.io (shipped target) | `31b698c5f9a010f6573133b09e0de5408834d0c82f8d7475a89fc1867a71cd90` | crate authors (see bundled LICENSE) | MIT | none |
| `axum-core` | 0.5.6 | crates.io (shipped target) | `08c78f31d7b1291f7ee735c1c6780ccde7785daae9a9206026862dab7d8792d1` | crate authors (see bundled LICENSE) | MIT | none |
| `base64` | 0.22.1 | crates.io (shipped target) | `72b3254f16251a8381aa12e40e3c4d2f0199f8c6508fbecb9d91f575e0fbb8c6` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `base64` | 0.23.1 | crates.io (shipped target) | `ac07cdecf99051d9a5238b80f35af32cdeba5b336e55d957b318b50137e18da5` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `bit-set` | 0.11.1 | crates.io (shipped target) | `56d87354e4229f54a44f7bf2435906a4656dba36026ab6eaca629a2c436a691c` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `bit-vec` | 0.10.2 | crates.io (shipped target) | `72503af1e72be411d74ca45cd6b309878fcb35354e252fc2a3a8bda3a97082a0` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `bitflags` | 1.3.2 | crates.io (shipped target) | `bef38d45163c2f1dde094a7dfd33ccf595c92905c8f8f4fdc18d06fb1037718a` | crate authors (see bundled LICENSE) | MIT/Apache-2.0 | none |
| `bitflags` | 2.13.2 | crates.io (shipped target) | `3ded4057c258ba199e2d26386d3af3780957ecaee6c4ef4041c6b4b8b97c0b06` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `block-buffer` | 0.12.1 | crates.io (shipped target) | `d2f6c7dbe95a6ed67ad9f18e57daf93a2f034c524b99fd2b76d18fdfeb6660aa` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `blocking` | 1.7.0 | crates.io (shipped target) | `a70e4329df6cb94385eed412ec92375c3cdd8a6e502493d1229b6414e4036dfa` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `bstr` | 1.14.0 | crates.io (shipped target) | `a680398c10c7bc0488067c4612226ea905a85f607134b69f3068d505d58c4214` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `bytes` | 1.12.2 | crates.io (shipped target) | `776dfebd015e2d8732c684a2c71003674ccb49457b539b9e82151ba38e96dd7c` | crate authors (see bundled LICENSE) | MIT | none |
| `cc` | 1.12.0 | crates.io (shipped target) | `95e45cf2980b2d467be49a9ed942c9179b701063a7ca3d037de7ee9bd67f8d66` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `cfg-if` | 1.0.5 | crates.io (shipped target) | `4e7648175b45a9a48536d676f68d918270699102aa8dab5496df06904c914600` | Copyright (c) 2014 Alex Crichton | MIT OR Apache-2.0 | none |
| `cfg_aliases` | 0.1.1 | crates.io (shipped target) | `fd16c4719339c4530435d38e511904438d07cce7950afa3718a84ac36c10e89e` | crate authors (see bundled LICENSE) | MIT | none |
| `cfg_aliases` | 0.2.2 | crates.io (shipped target) | `f079e83a288787bcd14a6aea84cee5c87a67c5a3e660c30f557a3d24761b3527` | crate authors (see bundled LICENSE) | MIT | none |
| `chacha20` | 0.10.2 | crates.io (shipped target) | `65c35e4b699c7e15ccbe7ee35c005e4fc0a278d22238a2857e6ce2dadeda1b06` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `chardetng` | 1.0.0 | crates.io (shipped target) | `13de944a44b5064ee5d3a5ceccc49a41bfec50f2580e66f82e87703acdb88b53` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `clap` | 4.6.10 | crates.io (shipped target) | `50066ca966813ca8957ee15361752f19424a8ff620dbe9c8993d9f99d99b04b3` | Copyright (c) 2015-2025 clap-rs contributors | MIT OR Apache-2.0 | none |
| `clap_builder` | 4.6.10 | crates.io (shipped target) | `a0ed97c96ef4efb3cc84e09fa388df4463e7cc3224ec38d7b1d9e45749333590` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `clap_derive` | 4.6.9 | crates.io (shipped target) | `b4c174f11f949b9ca8c60580925e282b9cbd5454750e506f08648b2038080cd7` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `clap_lex` | 1.1.2 | crates.io (shipped target) | `e0921b3876b3a1df8a1c9f912e7f94342458022c2e84288015893d83c4d62a79` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `colorchoice` | 1.0.5 | crates.io (shipped target) | `1d07550c9036bf2ae0c684c4297d503f838287c83c53686d05370d0e139ae570` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `concurrent-queue` | 2.5.0 | crates.io (shipped target) | `4ca0197aee26d1ae37445ee532fefce43251d24cc7c166799f4d46817f1d3973` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `const-oid` | 0.10.3 | crates.io (shipped target) | `be95d4a884358a21a199689323c29e9256b4a1b315e22f183d155422041d3a9a` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `convert_case` | 0.10.0 | crates.io (shipped target) | `633458d4ef8c78b72454de2d54fd6ab2e60f9e02be22f3c6104cdc8a4e0fceb9` | crate authors (see bundled LICENSE) | MIT | none |
| `core_detect` | 1.0.0 | crates.io (shipped target) | `7f8f80099a98041a3d1622845c271458a2d73e688351bf3cb999266764b81d48` | crate authors (see bundled LICENSE) | MIT/Apache-2.0 | none |
| `cpufeatures` | 0.3.1 | crates.io (shipped target) | `5ca28b0ae3115b884660db4118d803791fd6756b6e88f39c0f3f7859060d7566` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `crc32fast` | 1.5.6 | crates.io (shipped target) | `fd9ae8fcb3ea71b0b26338b4ffb13006bb175de8fd07921089a906ce7e5e6945` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `crossbeam-channel` | 0.5.17 | crates.io (shipped target) | `98b0cc327b5bc766e7fda9c9260cc0fa81b43a8e240440422dff70788e3f9ef1` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `crossbeam-deque` | 0.8.8 | crates.io (shipped target) | `622f3fc73690be383c7214310406f28a90e6edeadc3cea882f9d71e495b9711a` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `crossbeam-epoch` | 0.9.21 | crates.io (shipped target) | `dc74980687109a3b14c72fd458107bf0baa1da1a1a805e178d15501ba9b86d9d` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `crossbeam-utils` | 0.8.23 | crates.io (shipped target) | `a31eee39dddec8330830986fcd7625edb5a24ec90ea038215273bbc3adb08ac6` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `crypto-common` | 0.2.2 | crates.io (shipped target) | `ce6e4c961d6cd6c9a86db418387425e8bdeaf05b3c8bc1411e6dca4c252f1453` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `cursor-icon` | 1.2.0 | crates.io (shipped target) | `f27ae1dd37df86211c42e150270f82743308803d90a6f6e6651cd730d5e1732f` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 OR Zlib | none |
| `darling` | 0.24.1 | crates.io (shipped target) | `ed17f5901b6630b993ca003def43f2f8ef4014fc13b047b57aad617ff32bc2ec` | crate authors (see bundled LICENSE) | MIT | none |
| `darling_core` | 0.24.1 | crates.io (shipped target) | `6837e2cf7485aaae18f86181d2f0e9a7ed297a025e220aeabf63fdebd3a2ddff` | crate authors (see bundled LICENSE) | MIT | none |
| `darling_macro` | 0.24.1 | crates.io (shipped target) | `2ac7135c3ef02b2f7833bbeb1be5ba7f966dcde8a87c6b87f65a778d71a02785` | crate authors (see bundled LICENSE) | MIT | none |
| `deranged` | 0.5.9 | crates.io (shipped target) | `9e9de72ce2ad1f90dc62fa25f0f430ef85eb4b0d8fa0be4f30373bc40a21d28e` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `derive_more` | 2.1.1 | crates.io (shipped target) | `d751e9e49156b02b44f9c1815bcb94b984cdcc4396ecc32521c739452808b134` | crate authors (see bundled LICENSE) | MIT | none |
| `derive_more-impl` | 2.1.1 | crates.io (shipped target) | `799a97264921d8623a957f6c3b9011f3b5492f557bbb7a5a19b7fa6d06ba8dcb` | crate authors (see bundled LICENSE) | MIT | none |
| `digest` | 0.11.3 | crates.io (shipped target) | `f1dd6dbb5841937940781866fa1281a1ff7bd3bf827091440879f9994983d5c2` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `doctest-file` | 1.1.1 | crates.io (shipped target) | `c2db04e74f0a9a93103b50e90b96024c9b2bdca8bce6a632ec71b88736d3d359` | crate authors (see bundled LICENSE) | 0BSD | none |
| `downcast-rs` | 1.2.1 | crates.io (shipped target) | `75b325c5dbd37f80359721ad39aca5a29fb04c89279657cffdda8736d0c0b9d2` | crate authors (see bundled LICENSE) | MIT/Apache-2.0 | none |
| `dyn-clone` | 1.0.20 | crates.io (shipped target) | `d0881ea181b1df73ff77ffaaf9c7544ecc11e82fba9b5f27b262a3c73a332555` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `encoding_rs` | 0.8.44 | crates.io (shipped target) | `89253175e704ab869b04f9db224d38630e0211a53841a79181deae0889e169f5` | crate authors (see bundled LICENSE) | (Apache-2.0 OR MIT) AND BSD-3-Clause | none |
| `equivalent` | 1.0.3 | crates.io (shipped target) | `00d174d5400e5e8fd687ad1049e2f578285fa914201b1af7e8b112a4546bd826` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `errno` | 0.3.15 | crates.io (shipped target) | `e35d6e78f4cebb90e51d543db8fe41528851d6deeef6ef21ebd4bfdc1e784776` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `event-listener` | 5.4.2 | crates.io (shipped target) | `5a23add41df1562121a9393cb065eab5146a1242410f23a644851e90cfd669d2` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `event-listener-strategy` | 0.5.4 | crates.io (shipped target) | `8be9f3dfaaffdae2972880079a491a1a8bb7cbed0b8dd7a347f668b4150a3b93` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `fallible-iterator` | 0.3.0 | crates.io (shipped target) | `2acce4a10f12dc2fb14a218589d4f1f62ef011b2d0cc4b3cb1bba8e94da14649` | crate authors (see bundled LICENSE) | MIT/Apache-2.0 | none |
| `fallible-streaming-iterator` | 0.1.9 | crates.io (shipped target) | `7360491ce676a36bf9bb3c56c1aa791658183a54d2744120f27285738d90465a` | crate authors (see bundled LICENSE) | MIT/Apache-2.0 | none |
| `fastrand` | 2.5.0 | crates.io (shipped target) | `da7c62ceae207dd37ea5b845da6a0696c799f85e97da1ab5b7910be3c1c80223` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `file-id` | 0.2.3 | crates.io (shipped target) | `e1fc6a637b6dc58414714eddd9170ff187ecb0933d4c7024d1abbd23a3cc26e9` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `filedescriptor` | 0.8.3 | crates.io (shipped target) | `e40758ed24c9b2eeb76c35fb0aebc66c626084edd827e07e1552279814c6682d` | crate authors (see bundled LICENSE) | MIT | none |
| `find-msvc-tools` | 0.1.16 | crates.io (shipped target) | `3e44f110d1777dc6559a51e7d45083945ded4f1bf3305494350f693b6d20b9c8` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `fixedbitset` | 0.5.9 | crates.io (shipped target) | `5905ec755cc8386d7928353e4d356d2be3e89e81e5ca01fe630a1ca4d08dc175` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `fluent-uri` | 0.1.4 | crates.io (shipped target) | `17c704e9dbe1ddd863da1e6ff3567795087b1eb201ce80d8fa81162e1516500d` | crate authors (see bundled LICENSE) | MIT | none |
| `fnv` | 1.0.7 | crates.io (shipped target) | `3f9eec918d3f24069decb9af1554cad7c880e2da24a9afd88aca000531ab82c1` | crate authors (see bundled LICENSE) | Apache-2.0 / MIT | none |
| `foldhash` | 0.2.0 | crates.io (shipped target) | `77ce24cb58228fbb8aa041425bb1050850ac19177686ea6e0f41a70416f56fdb` | crate authors (see bundled LICENSE) | Zlib | none |
| `form_urlencoded` | 1.2.3 | crates.io (shipped target) | `afa489199eaffb1211795df1c6236ce1ad0d41a6fa45250add73e3b02420f06e` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `fs4` | 1.1.1 | crates.io (shipped target) | `77ef21c1191fc66f6f0b6d38ce4b22d589e42980abb4e27bb6c94e4ff4076d5a` | Copyright (c) 2015 Dan Burkert; Copyright (c) 2026 Al Liu | MIT OR Apache-2.0 | none |
| `futures` | 0.3.34 | crates.io (shipped target) | `9a31d2a3fbaaeb2af2368bbdd904aa8e812d3c04a1ee10d3171f52d556e5d0a3` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `futures-channel` | 0.3.34 | crates.io (shipped target) | `b1f9e3d69d39e4862ffed03ed071a76f9a13ba1d9109d355b0f0aa6b15e393c4` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `futures-concurrency` | 7.7.1 | crates.io (shipped target) | `175cd8cca9e1d45b87f18ffa75088f2099e3c4fe5e2f83e42de112560bea8ea6` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `futures-core` | 0.3.34 | crates.io (shipped target) | `92d699e522242e69e3003b94ecc1f960f3a5e015aa7c5d7486e65ad01dd94f5e` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `futures-executor` | 0.3.34 | crates.io (shipped target) | `031b47cf1a3c6cc8bc2fc76cd437f521619387907d469316e7c0bc278f1f5432` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `futures-io` | 0.3.34 | crates.io (shipped target) | `53c0fa8157de1303bfffdaa1cc2a673bfffb60102f76b0ef4441659124373fed` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `futures-lite` | 2.6.1 | crates.io (shipped target) | `f78e10609fe0e0b3f4157ffab1876319b5b0db102a2c60dc4626306dc46b44ad` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `futures-macro` | 0.3.34 | crates.io (shipped target) | `9fb9654ba8355388abeb8dcb4fc62f511300867002afc858860463bdd9fe0c44` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `futures-sink` | 0.3.34 | crates.io (shipped target) | `1944426bf7d03f1d14f708785e4b33efd750b36d48a157b836b3efc15ede8e1d` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `futures-task` | 0.3.34 | crates.io (shipped target) | `cd417de3d1d015fc3bfd2b1ea46dfc7bab72ef86f1cc7cc9c78e728b34a6d1fd` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `futures-util` | 0.3.34 | crates.io (shipped target) | `0d50a92467f8ba5dd6e3ee5d4bd04d73ab2e4e1c44474a0674821dfce14b79bc` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `getrandom` | 0.4.3 | crates.io (shipped target) | `300e883d756b2e4ec94e02791f39b04b522276138852cfc41d9fb7e904106099` | Copyright (c) 2018-2026 The rust-random Project Developers | MIT OR Apache-2.0 | none |
| `globset` | 0.4.22 | crates.io (shipped target) | `71217a07f20b48b4938c14203b77b610f8a7fa6762c3f75394a10c5f31e5aee0` | crate authors (see bundled LICENSE) | Unlicense OR MIT | none |
| `hashbrown` | 0.17.2 | crates.io (shipped target) | `735eaa21a6a5ffb2e84362faaeb90c05ba8e19797ca30428478cb6ea3a4921bc` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `hashlink` | 0.12.2 | crates.io (shipped target) | `a596f1b20ed2cc5ecac41a164aaebc7258057060f06c0cf7a2ba3991ee7990fb` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `heck` | 0.5.0 | crates.io (shipped target) | `2304e00983f87ffb38b55b444b5e3b60a884b5d30c0fca7d82fe33449bbe55ea` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `hex` | 0.4.3 | crates.io (shipped target) | `7f24254aa9a54b5c858eaee2f5bccdb46aaf0e486a595ed5fd8f86ba55232a70` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `home` | 0.5.12 | crates.io (shipped target) | `cc627f471c528ff0c4a49e1d5e60450c8f6461dd6d10ba9dcd3a61d3dff7728d` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `http` | 1.6.0 | crates.io (shipped target) | `a07dc2d082802d1782faa5b3c8ac252f3a4fc89f51e76c3f37dc2d1a5b857c05` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `http-body` | 1.1.0 | crates.io (shipped target) | `ca2a8f2913ee65f60facd6a5905613afaa448497a0230cc41ce022d93290bc2c` | crate authors (see bundled LICENSE) | MIT | none |
| `http-body-util` | 0.1.5 | crates.io (shipped target) | `23169fe34a5fbcdd3f3862e78fb9b6fccd5f02a6dc6f732547005d45631ce71c` | crate authors (see bundled LICENSE) | MIT | none |
| `httparse` | 1.10.1 | crates.io (shipped target) | `6dbf3de79e51f3d586ab4cb9d5c3e2c14aa28ed23d180cf89b4df0454a69cc87` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `httpdate` | 1.0.3 | crates.io (shipped target) | `df3b46402a9d5adb4c86a0cf463f42e19994e3ee891101b1841f30a545cb49a9` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `hybrid-array` | 0.4.15 | crates.io (shipped target) | `27f864f10dfb56725ce5ce5472bc52252c8f93a4ab86327122cebf62c5f59a17` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `hyper` | 1.13.0 | crates.io (shipped target) | `229c6ff5584df4c6becbfe00567128bac768c8cd32ebc8a8366bd81ed072e8f3` | Copyright (c) 2014-2025 Sean McArthur | MIT | none |
| `hyper-util` | 0.1.21 | crates.io (shipped target) | `ddc03d96684f9226b8a787cdb71488417b53ab5ea8fdb1dac946cb9431cc8bff` | crate authors (see bundled LICENSE) | MIT | none |
| `ident_case` | 1.0.1 | crates.io (shipped target) | `b9e0384b61958566e926dc50660321d12159025e767c18e043daf26b70104c39` | crate authors (see bundled LICENSE) | MIT/Apache-2.0 | none |
| `ignore` | 0.4.35 | crates.io (shipped target) | `df0a7d5f105e76bda602bed0a44af048542d3c9af12ec35aaf16f106c6f34270` | crate authors (see bundled LICENSE) | Unlicense OR MIT | none |
| `indexmap` | 2.14.2 | crates.io (shipped target) | `cc4e190f5d26ca7051642629da2c52fc03bde85a03197c99408dcd291734c855` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `interprocess` | 2.4.11 | crates.io (shipped target) | `3224ab05fe77e9d2dc7bb73963d0f6fdcac2df6cbc2f40d4fae55920193a7e3b` | crate authors (see bundled LICENSE) | 0BSD OR Apache-2.0 | none |
| `is_terminal_polyfill` | 1.70.2 | crates.io (shipped target) | `a6cb138bb79a146c1bd460005623e142ef0181e3d0219cb493e02f7d08a35695` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `itoa` | 1.0.19 | crates.io (shipped target) | `3bd1574e617a9a6c1f8f8181bd7e841e1f20e4277607ef28945765188d6284d4` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `jiff` | 1.1.0 | crates.io (shipped target) | `379ed44bd4e16d3926160e2b3a78b79ca0952ef5c037f124f554842ba272ef92` | crate authors (see bundled LICENSE) | Unlicense OR MIT | none |
| `jiff-core` | 1.1.0 | crates.io (shipped target) | `0df46fc314b4f458aee614afcd8676ed6cb3637413aa359d47d2646cbc038b79` | crate authors (see bundled LICENSE) | Unlicense OR MIT | none |
| `lazy_static` | 1.5.1 | crates.io (shipped target) | `20870f649af7073d53e38067b2a84312175d56ea15217e1b15bc83506ec50afb` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `libc` | 0.2.191 | crates.io (shipped target) | `65cd87c9a6d60536580b316ad985726104730a5151c99845f2490428ef91240a` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `libsqlite3-sys` | 0.40.0 | crates.io (shipped target) | `b06e69070b7e12262b0cd90832f0a7396f142a2b330181255562decf9f0c6215` | crate authors (see bundled LICENSE) | MIT | none |
| `lock_api` | 0.4.14 | crates.io (shipped target) | `224399e74b87b5f3557511d98dff8b14089b3dadafcab6bb93eab67d3aace965` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `log` | 0.4.35 | crates.io (shipped target) | `5d15f86d12da44cd8d4ec3c73984537eb7f4cadcb9776a575a0a8a05ca11005c` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `lsp-types` | 0.97.0 | crates.io (shipped target) | `53353550a17c04ac46c585feb189c2db82154fc84b79c7a66c96c2c644f66071` | crate authors (see bundled LICENSE) | MIT | none |
| `matchers` | 0.2.0 | crates.io (shipped target) | `d1525a2a28c7f4fa0fc98bb91ae755d1e2d1505079e05539e35bc876b5d65ae9` | crate authors (see bundled LICENSE) | MIT | none |
| `matchit` | 0.8.4 | crates.io (shipped target) | `47e1ffaa40ddd1f3ed91f717a33c8c0ee23fff369e3aa8772b9605cc1d22f4c3` | crate authors (see bundled LICENSE) | MIT AND BSD-3-Clause | none |
| `memchr` | 2.8.3 | crates.io (shipped target) | `cf8baf1c55e62ffcace7a9f06f4bd9cd3f0c4beb022d3b367256b91b87513d98` | Copyright (c) 2015 Andrew Gallant | Unlicense OR MIT | none |
| `mime` | 0.3.18 | crates.io (shipped target) | `d5848f5a9e8117cf94f2f90faac24a87ff81600ff8628c1e3deaab572e76bfa1` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `mio` | 1.2.5 | crates.io (shipped target) | `20521a903f02b0a573cd6840e9d0a5a0cc043d361fe924092cd70f8556cc9c4a` | crate authors (see bundled LICENSE) | MIT | none |
| `miow` | 0.6.1 | crates.io (shipped target) | `536bfad37a309d62069485248eeaba1e8d9853aaf951caaeaed0585a95346f08` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `multiversion_no_op` | 1.0.0 | crates.io (shipped target) | `743fb55ba31b18fb1ecef6bdc9aa2743314978ac084044301a7eee33fb99a20d` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `nix` | 0.28.0 | crates.io (shipped target) | `ab2156c4fce2f8df6c499cc1c763e4394b7482525bf2a9701c9d79d215f519e4` | crate authors (see bundled LICENSE) | MIT | none |
| `nix` | 0.31.4 | crates.io (shipped target) | `2bc81ce8148d3b4f3274da811f11cdd824ae661ee4ef732cdb229825cf5be7f7` | crate authors (see bundled LICENSE) | MIT | none |
| `notify` | 9.0.0 | crates.io (shipped target) | `5482d5bd11b91a337521980e5d52fe115bdccfb4c217099daaf0abd69159dc4e` | crate authors (see bundled LICENSE) | CC0-1.0 | none |
| `notify-debouncer-full` | 0.8.0 | crates.io (shipped target) | `6b4029a4d8d71c0c466e412c30a0bf3bfb009677f6c4172a76a02d11f8d39047` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `notify-types` | 2.3.1 | crates.io (shipped target) | `cbd044e85df3d939d8e32a1c35a3b737c7d0a4eeb7acd737bd207644e00f4e5f` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `nu-ansi-term` | 0.50.3 | crates.io (shipped target) | `7957b9740744892f114936ab4a57b3f487491bbeafaf8083688b16841a4240e5` | crate authors (see bundled LICENSE) | MIT | none |
| `num-conv` | 0.2.2 | crates.io (shipped target) | `521739c6d2bac4aa25192232afe6841231376b2b26d4d9fae5ecf8ca5772e441` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `num-traits` | 0.2.19 | crates.io (shipped target) | `071dfc062690e90b734c0b2273ce72ad0ffa95f0c74596bc250dcfd960262841` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `objc2-core-foundation` | 0.3.2 | crates.io (shipped target) | `2a180dd8642fa45cdb7dd721cd4c11b1cadd4929ce112ebd8b9f5803cc79d536` | crate authors (see bundled LICENSE) | Zlib OR Apache-2.0 OR MIT | none |
| `objc2-core-services` | 0.3.2 | crates.io (shipped target) | `583300ad934cba24ff5292aee751ecc070f7ca6b39a574cc21b7b5e588e06a0b` | crate authors (see bundled LICENSE) | Zlib OR Apache-2.0 OR MIT | none |
| `once_cell` | 1.21.4 | crates.io (shipped target) | `9f7c3e4beb33f85d45ae3e3a1792185706c8e16d043238c593331cc7cd313b50` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `once_cell_polyfill` | 1.70.2 | crates.io (shipped target) | `384b8ab6d37215f3c5301a95a4accb5d64aa607f1fcb26a11b5303878451b4fe` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `parking` | 2.2.1 | crates.io (shipped target) | `f38d5652c16fde515bb1ecef450ab0f6a219d619a7274976324d5e377f7dceba` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `parking_lot` | 0.12.5 | crates.io (shipped target) | `93857453250e3077bd71ff98b6a65ea6621a19bb0f559a85248955ac12c45a1a` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `parking_lot_core` | 0.9.12 | crates.io (shipped target) | `2621685985a2ebf1c516881c026032ac7deafcda1a2c9b7850dc81e3dfcb64c1` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `pastey` | 0.2.3 | crates.io (shipped target) | `2ee67f1008b1ba2321834326597b8e186293b049a023cdef258527550b9935b4` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `percent-encoding` | 2.3.2 | crates.io (shipped target) | `9b4f627cb1b25917193a259e49bdad08f671f8d9708acfd5fe0a8c1455d87220` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `pin-project` | 1.2.0 | crates.io (shipped target) | `a6c2123f4708bbd422630a6dae7c03f678b1ce1f1c99e4c4b3beac69c8174cc9` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `pin-project-internal` | 1.2.0 | crates.io (shipped target) | `358938fd6df944c1e44bb328b60fb275f13c804aac47ba26a1165d45a3f87756` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `pin-project-lite` | 0.2.18 | crates.io (shipped target) | `c938015719552d665fd0553b90d96cd7ff58e83e4c061ca99e6bb78865a72752` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `piper` | 0.2.5 | crates.io (shipped target) | `c835479a4443ded371d6c535cbfd8d31ad92c5d23ae9770a61bc155e4992a3c1` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `pkg-config` | 0.3.34 | crates.io (shipped target) | `f6b464fbc74e149a392436b17d523f769e057cb6877f6a5c4618bc6f11800548` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `polling` | 3.11.0 | crates.io (shipped target) | `5d0e4f59085d47d8241c88ead0f274e8a0cb551f3625263c05eb8dd897c34218` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `portable-pty` | 0.9.0 | crates.io (shipped target) | `b4a596a2b3d2752d94f51fac2d4a96737b8705dddd311a32b9af47211f08671e` | crate authors (see bundled LICENSE) | MIT | none |
| `powerfmt` | 0.2.1 | crates.io (shipped target) | `4a6394b9e965e73d0a289ee54f589087e2c676aedf60885baf52c76b771e4958` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `proc-macro2` | 1.0.107 | crates.io (shipped target) | `985e7ec9bb745e6ce6535b544d84d6cd6f7ad8bd711c398938ae983b91a766d9` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `proptest` | 1.12.0 | crates.io (shipped target) | `b8530004ccb15eae51c7e40009fbe317f341f804db54dc033eec1c50be28cfa0` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `quick-error` | 1.2.3 | crates.io (shipped target) | `a1d01941d82fa2ab50be1e79e6714289dd7cde78eba4c074bc5a4374f650dfe0` | crate authors (see bundled LICENSE) | MIT/Apache-2.0 | none |
| `quote` | 1.0.47 | crates.io (shipped target) | `1fbf4db142a473a8d80c26bbf18454ed458bf8d26c8219c331daecfdbd079001` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `rand` | 0.10.4 | crates.io (shipped target) | `8f6fa277c67e6ea590466f04c3fe82cb509f0864fe470643e5570de9514a9b11` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `rand_core` | 0.10.1 | crates.io (shipped target) | `63b8176103e19a2643978565ca18b50549f6101881c443590420e4dc998a3c69` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `rand_xorshift` | 0.5.0 | crates.io (shipped target) | `60aa6af80be32871323012e02e6e65f8a7cc7890931ae421d217ad8fe0df2ccf` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `recvmsg` | 1.0.0 | crates.io (shipped target) | `d3edd4d5d42c92f0a659926464d4cce56b562761267ecf0f469d85b7de384175` | crate authors (see bundled LICENSE) | 0BSD | none |
| `ref-cast` | 1.0.27 | crates.io (shipped target) | `7e440fb4e4b4147295338efb76001ab9e4efc0e5839df2c47fc5ac2381d365c3` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `ref-cast-impl` | 1.0.27 | crates.io (shipped target) | `92ecd8964f8453721699a1ed72037b0db49ce2f5a5138486ee89bed6f67cdf3a` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `regex` | 1.13.2 | crates.io (shipped target) | `9807af0e638c12e753aa1b4e601791bf2a8f71274023c8bbeec12fc149950857` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `regex-automata` | 0.4.19 | crates.io (shipped target) | `41d60ef07df457506a0a1a2073112eb4aae5733dbd2813c3da77d1b0fd441158` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `regex-syntax` | 0.8.12 | crates.io (shipped target) | `d902046e6a28a1e4c3cab97258a0ce11e994903f01c2d97a9447a0b3df85f4f6` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `rmcp` | 3.12.0 | crates.io (shipped target) | `fc4fa9a7558c480e1817c0f02e9a73782001ac1f47fb9d26cc073915963282ea` | crate authors (see bundled LICENSE) | Apache-2.0 | none |
| `rmcp-macros` | 3.12.0 | crates.io (shipped target) | `43c1bf063ba32333267a8bc282ec33ae0edf56bf74890118cb0c7bf910a7a1c0` | crate authors (see bundled LICENSE) | Apache-2.0 | none |
| `rusqlite` | 0.43.0 | crates.io (shipped target) | `f172c4812a19b26d1c23cdb0070e69db335503dfa378b910eb857386e5b8beba` | crate authors (see bundled LICENSE) | MIT | none |
| `rustc-hash` | 2.1.3 | crates.io (shipped target) | `6b1e7f9a428571be2dc5bc0505c13fb6bf936822b894ec87abf8a08a4e51742d` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `rustc_version` | 0.4.1 | crates.io (shipped target) | `cfcb3a22ef46e85b45de6ee7e79d063319ebb6594faafcf1c225ea92ab6e9b92` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `rustix` | 1.1.6 | crates.io (shipped target) | `e5e76742e5294153d4dde1207dbec5bdd81eef6fabdc0d2118babadabfd858aa` | crate authors (see bundled LICENSE) | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | none |
| `rustix-openpty` | 0.2.0 | crates.io (shipped target) | `1de16c7c59892b870a6336f185dc10943517f1327447096bbb7bb32cd85e2393` | crate authors (see bundled LICENSE) | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | none |
| `rustversion` | 1.0.23 | crates.io (shipped target) | `cf54715a573b99ac80df0bc206da022bcd442c974952c7b9720069370852e21f` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `rusty-fork` | 0.3.1 | crates.io (shipped target) | `cc6bf79ff24e648f6da1f8d1f011e9cac26491b619e6b9280f2b47f1774e6ee2` | crate authors (see bundled LICENSE) | MIT/Apache-2.0 | none |
| `ryu` | 1.0.23 | crates.io (shipped target) | `9774ba4a74de5f7b1c1451ed6cd5285a32eddb5cccb8cc655a4e50009e06477f` | crate authors (see bundled LICENSE) | Apache-2.0 OR BSL-1.0 | none |
| `same-file` | 1.0.6 | crates.io (shipped target) | `93fc1dc3aaa9bfed95e02e6eadabb4baf7e3078b0bd1b4d7b6b0b68378900502` | crate authors (see bundled LICENSE) | Unlicense/MIT | none |
| `schemars` | 1.2.3 | crates.io (shipped target) | `ab508826f74a77ca9d5aba6ff19b522583ee3eaf28a19384ff3d0e5835fadf6e` | crate authors (see bundled LICENSE) | MIT | none |
| `schemars_derive` | 1.2.3 | crates.io (shipped target) | `e1c3a92094fa7d61aa124645844facb6b554dfc797136d0f5fd1f890e2bffc69` | crate authors (see bundled LICENSE) | MIT | none |
| `scopeguard` | 1.2.0 | crates.io (shipped target) | `94143f37725109f92c262ed2cf5e59bce7498c01bcc1502d7b9afe439a4e9f49` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `semver` | 1.0.28 | crates.io (shipped target) | `8a7852d02fc848982e0c167ef163aaff9cd91dc640ba85e263cb1ce46fae51cd` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `serde` | 1.0.229 | crates.io (shipped target) | `4148590afebada386688f18773da617792bf2ef03ffc1e4cbd2b1d45b023e0ba` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `serde_core` | 1.0.229 | crates.io (shipped target) | `67dca2c9c51e58a4791a4b1ed58308b39c64224d349a935ab5039aa360942a48` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `serde_derive` | 1.0.229 | crates.io (shipped target) | `e7a5d71263a5a7d47b41f6b3f06ba276f10cc18b0931f1799f710578e2309348` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `serde_derive_internals` | 0.30.0 | crates.io (shipped target) | `f852137cce035d6a4df67ccce505ff6b3e9fd3a10e3e52b24dc71e650bb1a9bd` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `serde_json` | 1.0.154 | crates.io (shipped target) | `e7e9cc8b1b85264074fbcc02a88680c4096b1e47df8f739dceb03bf482f04bd6` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `serde_path_to_error` | 0.1.20 | crates.io (shipped target) | `10a9ff822e371bb5403e391ecd83e182e0e77ba7f6fe0160b795797109d1b457` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `serde_repr` | 0.1.21 | crates.io (shipped target) | `8d3b1629de253c70a0508c3899572da79ca359fdab27c7920ff00406df418906` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `serde_urlencoded` | 0.7.1 | crates.io (shipped target) | `d3491c14715ca2294c4d6a88f15e84739788c1d030eed8c110436aafdaa2f3fd` | crate authors (see bundled LICENSE) | MIT/Apache-2.0 | none |
| `serde_with` | 3.25.0 | crates.io (shipped target) | `56cb1ca7c93ae63d6439b5250f6b6b040f7e121f32e5dd2f5d523dd4149b3204` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `serde_with_macros` | 3.25.0 | crates.io (shipped target) | `cff15a7c864bbec77d9586ca6822bc7c369bdf19e9243134a62b0b51ce26b31f` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `serial2` | 0.2.39 | crates.io (shipped target) | `c924c7ef58d1fb741cfecb65b9b38a9e049841edd1e419544089f0cbb5a127e7` | crate authors (see bundled LICENSE) | BSD-2-Clause OR Apache-2.0 | none |
| `sha2` | 0.11.3 | crates.io (shipped target) | `820083d430c52864bf834423fc988cbcf61685d6f9d22a765a64e3f6cfe3521c` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `sharded-slab` | 0.1.7 | crates.io (shipped target) | `f40ca3c46823713e0d4209592e8d6e826aa57e928f09752619fc696c499637f6` | crate authors (see bundled LICENSE) | MIT | none |
| `shared_library` | 0.1.9 | crates.io (shipped target) | `5a9e7e0f2bfae24d8a5b5a66c5b257a83c7412304311512a0c054cd5e619da11` | crate authors (see bundled LICENSE) | Apache-2.0/MIT | none |
| `shell-words` | 1.1.1 | crates.io (shipped target) | `dc6fe69c597f9c37bfeeeeeb33da3530379845f10be461a66d16d03eca2ded77` | crate authors (see bundled LICENSE) | MIT/Apache-2.0 | none |
| `shlex` | 2.0.1 | crates.io (shipped target) | `f8fadd59c855ef2080decdef8ff161eb6661b86933c9d82e5ba29dc602a55aba` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `signal-hook` | 0.4.6 | crates.io (shipped target) | `49f7447afd772ca79ad17ae0a3972a6b0df0cb4b80990fd82707593e9e012a74` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `signal-hook-registry` | 1.4.8 | crates.io (shipped target) | `c4db69cba1110affc0e9f7bcd48bbf87b3f4fc7c61fc9155afd4c469eb3d6c1b` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `simdutf8` | 0.1.5 | crates.io (shipped target) | `e3a9fe34e3e7a50316060351f37187a3f546bce95496156754b601a5fa71b76e` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `similar` | 3.2.1 | crates.io (shipped target) | `d2f8bec09ae8fae0f4f265a4559a9334be3929d8504e9b536df0a41302bd1733` | crate authors (see bundled LICENSE) | Apache-2.0 | none |
| `slab` | 0.4.12 | crates.io (shipped target) | `0c790de23124f9ab44544d7ac05d60440adc586479ce501c1d6d7da3cd8c9cf5` | crate authors (see bundled LICENSE) | MIT | none |
| `smallvec` | 1.16.6 | crates.io (shipped target) | `3244542535d5de959d90ec55d1b5ff0fd2bb7b1310223907d5f11932847f7b59` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `socket2` | 0.6.5 | crates.io (shipped target) | `c3d1e2c7f27f8d4cb10542a02c49005dbd6e93095799d6f3be745fae9f8fedd4` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `sse-stream` | 0.2.6 | crates.io (shipped target) | `c25ac7aff0abd1dbc474536e40416e1102c7dd9bfba0b9861c6d357f835dcfb4` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `streaming-iterator` | 0.1.9 | crates.io (shipped target) | `2b2231b7c3057d5e4ad0156fb3dc807d900806020c5ffa3ee6ff2c8c76fb8520` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `strsim` | 0.11.1 | crates.io (shipped target) | `7da8b5736845d9f2fcb837ea5d9e2628564b3b043a70948a3f0b778838c5fb4f` | crate authors (see bundled LICENSE) | MIT | none |
| `strum` | 0.28.0 | crates.io (shipped target) | `9628de9b8791db39ceda2b119bbe13134770b56c138ec1d3af810d045c04f9bd` | crate authors (see bundled LICENSE) | MIT | none |
| `strum_macros` | 0.28.0 | crates.io (shipped target) | `ab85eea0270ee17587ed4156089e10b9e6880ee688791d45a905f5b1ca36f664` | crate authors (see bundled LICENSE) | MIT | none |
| `subtle` | 2.6.1 | crates.io (shipped target) | `13c2bddecc57b384dee18652358fb23172facb8a2c51ccc10d74c157bdea3292` | Copyright (c) 2016-2024 Isis Agora Lovecruft, Henry de Valence | BSD-3-Clause | none |
| `symlink` | 0.1.0 | crates.io (shipped target) | `a7973cce6668464ea31f176d85b13c7ab3bba2cb3b77a2ed26abd7801688010a` | crate authors (see bundled LICENSE) | MIT/Apache-2.0 | none |
| `syn` | 2.0.119 | crates.io (shipped target) | `872831b642d1a07999a962a351ed35b955ea2cfc8f3862091e2a240a84f17297` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `syn` | 3.0.10 | crates.io (shipped target) | `4ae9ccbea3a7b0b09443036490c8f34a8b1b760fd345e5c0dae0aac718faea79` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `sync_wrapper` | 1.0.2 | crates.io (shipped target) | `0bf256ce5efdfa370213c1dabab5935a12e49f2c58d15e9eac2870d3b4f27263` | crate authors (see bundled LICENSE) | Apache-2.0 | none |
| `tempfile` | 3.27.0 | crates.io (shipped target) | `32497e9a4c7b38532efcdebeef879707aa9f794296a4f0244f6f69e9bc8574bd` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `thiserror` | 1.0.69 | crates.io (shipped target) | `b6aaf5339b578ea85b50e080feb250a3e8ae8cfcdff9a461c9ec2904bc923f52` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `thiserror` | 2.0.21 | crates.io (shipped target) | `09e52cb86a36cede5cb101bf8908837b3e4c6e5e59fe7fd85c23fb56200d189e` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `thiserror-impl` | 1.0.69 | crates.io (shipped target) | `4fee6c4efc90059e10f81e6d42c60a18f76588c3d74cb83a0b242a2b6c7504c1` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `thiserror-impl` | 2.0.21 | crates.io (shipped target) | `fe5197923287db20a58125f0bc85c062f7f2c892de97b18c356f9efb14b28524` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `thread_local` | 1.1.10 | crates.io (shipped target) | `1ad99c4c6d32803332c548b1af0540b357b3f5fc0be8f6c6bfe8b2e6ae784070` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `time` | 0.3.55 | crates.io (shipped target) | `cdb87b95ec50ddfa440816d227a17b2ccbdda963a316a727fda0fc4334f7d134` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `time-core` | 0.1.9 | crates.io (shipped target) | `9e1c906769ad99c88eaa54e728060edef082f8e358ff32030cb7c7d315e81109` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `tinyvec` | 1.13.3 | crates.io (shipped target) | `fd3ca314f692efd6c868f8408f53fe444634a845f96c028b97d35f6a1f79f0ee` | crate authors (see bundled LICENSE) | Zlib OR Apache-2.0 OR MIT | none |
| `tokio` | 1.54.1 | crates.io (shipped target) | `b52fd3255258d26fac7264ab5a76b53c13367136dc011d3d6ad4f8ed070396a3` | Copyright (c) 2023 Tokio Contributors | MIT | none |
| `tokio-macros` | 2.7.2 | crates.io (shipped target) | `78773a2a397f451582ce068015985c33193cf6dea8b74d2a639fe457b2f07b0e` | crate authors (see bundled LICENSE) | MIT | none |
| `tokio-stream` | 0.1.19 | crates.io (shipped target) | `a3d06f0b082ba57c26b79407372e57cf2a1e28124f78e9479fe80322cf53420b` | crate authors (see bundled LICENSE) | MIT | none |
| `tokio-util` | 0.7.20 | crates.io (shipped target) | `e464cf451ba96ebfc6f9b6542f17ee8b8956e33f1e40d9690624e59d7a7f8a4b` | crate authors (see bundled LICENSE) | MIT | none |
| `tower` | 0.5.3 | crates.io (shipped target) | `ebe5ef63511595f1344e2d5cfa636d973292adc0eec1f0ad45fae9f0851ab1d4` | crate authors (see bundled LICENSE) | MIT | none |
| `tower-http` | 0.7.1 | crates.io (shipped target) | `08a05a66a4fdd61cbbe0a1d755ffe0ca6aba159dd4820936a0ff8a8278245b9c` | crate authors (see bundled LICENSE) | MIT | none |
| `tower-layer` | 0.3.3 | crates.io (shipped target) | `121c2a6cda46980bb0fcd1647ffaf6cd3fc79a013de288782836f6df9c48780e` | crate authors (see bundled LICENSE) | MIT | none |
| `tower-service` | 0.3.3 | crates.io (shipped target) | `8df9b6e13f2d32c91b9bd719c00d1958837bc7dec474d94952798cc8e69eeec3` | crate authors (see bundled LICENSE) | MIT | none |
| `tracing` | 0.1.44 | crates.io (shipped target) | `63e71662fa4b2a2c3a26f570f037eb95bb1f85397f3cd8076caed2f026a6d100` | Copyright (c) 2019 Tokio Contributors | MIT | none |
| `tracing-appender` | 0.2.5 | crates.io (shipped target) | `050686193eb999b4bb3bc2acfa891a13da00f79734704c4b8b4ef1a10b368a3c` | crate authors (see bundled LICENSE) | MIT | none |
| `tracing-attributes` | 0.1.31 | crates.io (shipped target) | `7490cfa5ec963746568740651ac6781f701c9c5ea257c58e057f3ba8cf69e8da` | crate authors (see bundled LICENSE) | MIT | none |
| `tracing-core` | 0.1.36 | crates.io (shipped target) | `db97caf9d906fbde555dd62fa95ddba9eecfd14cb388e4f491a66d74cd5fb79a` | crate authors (see bundled LICENSE) | MIT | none |
| `tracing-log` | 0.2.0 | crates.io (shipped target) | `ee855f1f400bd0e5c02d150ae5de3840039a3f54b025156404e34c23c03f47c3` | crate authors (see bundled LICENSE) | MIT | none |
| `tracing-serde` | 0.2.0 | crates.io (shipped target) | `704b1aeb7be0d0a84fc9828cae51dab5970fee5088f83d1dd7ee6f6246fc6ff1` | crate authors (see bundled LICENSE) | MIT | none |
| `tracing-subscriber` | 0.3.23 | crates.io (shipped target) | `cb7f578e5945fb242538965c2d0b04418d38ec25c79d160cd279bf0731c8d319` | crate authors (see bundled LICENSE) | MIT | none |
| `tree-sitter` | 0.27.2 | crates.io (shipped target) | `37b2bed8f39a73439f3b0b7ed8f452be5d2911b5e9da69d352ef113bb7448fb8` | crate authors (see bundled LICENSE) | MIT | none |
| `tree-sitter-bash` | 0.25.1 | crates.io (shipped target) | `9e5ec769279cc91b561d3df0d8a5deb26b0ad40d183127f409494d6d8fc53062` | crate authors (see bundled LICENSE) | MIT | none |
| `tree-sitter-c` | 0.24.2 | crates.io (shipped target) | `a9b2eb57a55fed6b00812912e730b7a275cf4fe98bfd6a5d76263d4438371728` | crate authors (see bundled LICENSE) | MIT | none |
| `tree-sitter-c-sharp` | 0.24.0 | crates.io (shipped target) | `54b3cdb7aeae9018e60908aa18937708de29338c83ecf3701de534b23d365c30` | crate authors (see bundled LICENSE) | MIT | none |
| `tree-sitter-cpp` | 0.23.4 | crates.io (shipped target) | `df2196ea9d47b4ab4a31b9297eaa5a5d19a0b121dceb9f118f6790ad0ab94743` | crate authors (see bundled LICENSE) | MIT | none |
| `tree-sitter-css` | 0.25.0 | crates.io (shipped target) | `a5cbc5e18f29a2c6d6435891f42569525cf95435a3e01c2f1947abcde178686f` | crate authors (see bundled LICENSE) | MIT | none |
| `tree-sitter-elixir` | 0.3.5 | crates.io (shipped target) | `66dd064a762ed95bfc29857fa3cb7403bb1e5cb88112de0f6341b7e47284ba40` | crate authors (see bundled LICENSE) | Apache-2.0 | none |
| `tree-sitter-go` | 0.25.0 | crates.io (shipped target) | `c8560a4d2f835cc0d4d2c2e03cbd0dde2f6114b43bc491164238d333e28b16ea` | crate authors (see bundled LICENSE) | MIT | none |
| `tree-sitter-html` | 0.23.2 | crates.io (shipped target) | `261b708e5d92061ede329babaaa427b819329a9d427a1d710abb0f67bbef63ee` | crate authors (see bundled LICENSE) | MIT | none |
| `tree-sitter-java` | 0.23.5 | crates.io (shipped target) | `0aa6cbcdc8c679b214e616fd3300da67da0e492e066df01bcf5a5921a71e90d6` | crate authors (see bundled LICENSE) | MIT | none |
| `tree-sitter-javascript` | 0.25.0 | crates.io (shipped target) | `68204f2abc0627a90bdf06e605f5c470aa26fdcb2081ea553a04bdad756693f5` | crate authors (see bundled LICENSE) | MIT | none |
| `tree-sitter-json` | 0.24.8 | crates.io (shipped target) | `4d727acca406c0020cffc6cf35516764f36c8e3dc4408e5ebe2cb35a947ec471` | crate authors (see bundled LICENSE) | MIT | none |
| `tree-sitter-language` | 0.1.9 | crates.io (shipped target) | `d0af592be68c579aa78a16846bd19422978c3c52e438523d45ff5d1bff1f9d4a` | crate authors (see bundled LICENSE) | MIT | none |
| `tree-sitter-php` | 0.25.2 | crates.io (shipped target) | `5be68f5b75fc311f7bef753d164d7bb891e5b63cb036c27899ca86c1d0a57c0a` | crate authors (see bundled LICENSE) | MIT | none |
| `tree-sitter-python` | 0.25.0 | crates.io (shipped target) | `6bf85fd39652e740bf60f46f4cda9492c3a9ad75880575bf14960f775cb74a1c` | crate authors (see bundled LICENSE) | MIT | none |
| `tree-sitter-ruby` | 0.23.1 | crates.io (shipped target) | `be0484ea4ef6bb9c575b4fdabde7e31340a8d2dbc7d52b321ac83da703249f95` | crate authors (see bundled LICENSE) | MIT | none |
| `tree-sitter-rust` | 0.24.2 | crates.io (shipped target) | `439e577dbe07423ec2582ac62c7531120dbfccfa6e5f92406f93dd271a120e45` | crate authors (see bundled LICENSE) | MIT | none |
| `tree-sitter-typescript` | 0.23.2 | crates.io (shipped target) | `6c5f76ed8d947a75cc446d5fccd8b602ebf0cde64ccf2ffa434d873d7a575eff` | crate authors (see bundled LICENSE) | MIT | none |
| `tree-sitter-xml` | 0.7.0 | crates.io (shipped target) | `e670041f591d994f54d597ddcd8f4ebc930e282c4c76a42268743b71f0c8b6b3` | crate authors (see bundled LICENSE) | MIT | none |
| `tree-sitter-yaml` | 0.7.2 | crates.io (shipped target) | `53c223db85f05e34794f065454843b0668ebc15d240ada63e2b5939f43ce7c97` | crate authors (see bundled LICENSE) | MIT | none |
| `typenum` | 1.20.1 | crates.io (shipped target) | `b6f5e870be6c3b371b77fe0ee0bafb859fa4964b4404c27de1d380043c4dda20` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `unarray` | 0.1.4 | crates.io (shipped target) | `eaea85b334db583fe3274d12b4cd1880032beab409c0d774be044d4480ab9a94` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `unicode-general-category` | 1.1.0 | crates.io (shipped target) | `0b993bddc193ae5bd0d623b49ec06ac3e9312875fdae725a975c51db1cc1677f` | crate authors (see bundled LICENSE) | Apache-2.0 | none |
| `unicode-ident` | 1.0.27 | crates.io (shipped target) | `a2c754d6c33795a1c324727428e5a7dedb5b06195f9890bdbcba760d3e246563` | Copyright (c) 1991-2023 Unicode, Inc. | (MIT OR Apache-2.0) AND Unicode-3.0 | none |
| `unicode-normalization` | 0.1.26 | crates.io (shipped target) | `75cd3fb03d5288b3ba9a1ee103ac7e9cbb59f0b03d64f8ddfcc04dd42758a85d` | crate authors (see bundled LICENSE) | (MIT OR Apache-2.0) AND Unicode-3.0 | none |
| `unicode-segmentation` | 1.13.3 | crates.io (shipped target) | `c6f5d3c3b1bf09027a88a6bc961fc00497d651009560b5463668dc81b0fa87a8` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `unicode-width` | 0.2.3 | crates.io (shipped target) | `ca718471876992059f251e33aafc334346ada08042b7661dd1fe313a9bced557` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `unicode-xid` | 0.2.6 | crates.io (shipped target) | `ebc1c04c71510c7f702b52b7c350734c9ff1295c464a03335b00bb84fc54f853` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `utf8parse` | 0.2.2 | crates.io (shipped target) | `06abde3611657adf66d383f00b093d7faecc7fa57071cce2578660c9f1010821` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `uuid` | 1.29.3 | crates.io (shipped target) | `3c14b15dffa2f4bd712103e857140aa04a4f2ff6e955c77d7eb8e53ee02a3b64` | Copyright (c) 2014 The Rust Project Developers | Apache-2.0 OR MIT | none |
| `vcpkg` | 0.2.15 | crates.io (shipped target) | `accd4ea62f7bb7a82fe23066fb0957d48ef677f6eeb8215f372f52e48bb32426` | crate authors (see bundled LICENSE) | MIT/Apache-2.0 | none |
| `vte` | 0.15.0 | crates.io (shipped target) | `a5924018406ce0063cd67f8e008104968b74b563ee1b85dde3ed1f7cb87d3dbd` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `wait-timeout` | 0.2.1 | crates.io (shipped target) | `09ac3b126d3914f9849036f826e054cbabdc8519970b8998ddaf3b5bd3c65f11` | crate authors (see bundled LICENSE) | MIT/Apache-2.0 | none |
| `walkdir` | 2.5.1 | crates.io (shipped target) | `b42e295b7452c4604982280d8586001fcad9b8b201cac67bca9771e7a7475403` | crate authors (see bundled LICENSE) | Unlicense/MIT | none |
| `which` | 8.0.6 | crates.io (shipped target) | `bae2f2b2b816647a1cab1acc91f5bd20812d53cb344382635ec2181940c8034f` | crate authors (see bundled LICENSE) | MIT | none |
| `widestring` | 1.2.1 | crates.io (shipped target) | `72069c3113ab32ab29e5584db3c6ec55d416895e60715417b5b883a357c3e471` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `win32job` | 2.1.0 | crates.io (shipped target) | `21b25acac91041257d64f5625690b626133e0ca9e4e17814552b5803b1a82f7c` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `winapi` | 0.3.9 | crates.io (shipped target) | `5c839a674fcd7a98952e593242ea400abe93992746761e38641405d28b00f419` | crate authors (see bundled LICENSE) | MIT/Apache-2.0 | none |
| `winapi-util` | 0.1.11 | crates.io (shipped target) | `c2a7b1c03c876122aa43f3020e6c3c3ee5c05081c9a00739faf7503aeba10d22` | crate authors (see bundled LICENSE) | Unlicense OR MIT | none |
| `windows` | 0.62.2 | crates.io (shipped target) | `527fadee13e0c05939a6a05d5bd6eec6cd2e3dbd648b9f8e447c6518133d8580` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows-collections` | 0.3.2 | crates.io (shipped target) | `23b2d95af1a8a14a3c7367e1ed4fc9c20e0a26e79551b1454d72583c97cc6610` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows-core` | 0.62.2 | crates.io (shipped target) | `b8e83a14d34d0623b51dce9581199302a221863196a1dde71a7663a4c2be9deb` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows-future` | 0.3.2 | crates.io (shipped target) | `e1d6f90251fe18a279739e78025bd6ddc52a7e22f921070ccdc67dde84c605cb` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows-implement` | 0.60.2 | crates.io (shipped target) | `053e2e040ab57b9dc951b72c264860db7eb3b0200ba345b4e4c3b14f67855ddf` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows-interface` | 0.59.3 | crates.io (shipped target) | `3f316c4a2570ba26bbec722032c4099d8c8bc095efccdc15688708623367e358` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows-link` | 0.101.0 | crates.io (shipped target) | `f4e57b2aae53a240c62b65069a63eaf8d5fa747f5d0d8e670c5210a98847bce4` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows-link` | 0.2.1 | crates.io (shipped target) | `f0805222e57f7521d6a62e36fa9163bc891acd422f971defe97d64e70d0a4fe5` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows-numerics` | 0.3.1 | crates.io (shipped target) | `6e2e40844ac143cdb44aead537bbf727de9b044e107a0f1220392177d15b0f26` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows-result` | 0.4.1 | crates.io (shipped target) | `7781fa89eaf60850ac3d2da7af8e5242a5ea78d1a11c49bf2910bb5a73853eb5` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows-strings` | 0.5.1 | crates.io (shipped target) | `7837d08f69c77cf6b07689544538e017c1bfcf57e34b4c0ff58e6c2cd3b37091` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows-sys` | 0.101.0 | crates.io (shipped target) | `eed2df9f5f458664c87437f6758f0d93085b06433bf66b2b84c23c19f3d2012c` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows-sys` | 0.59.0 | crates.io (shipped target) | `1e38bc4d79ed67fd075bcc251a1c39b32a1776bbe92e5bef1f0bf1f8c531853b` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows-sys` | 0.60.2 | crates.io (shipped target) | `f2f500e4d28234f72040990ec9d39e3a6b950f9f22d3dba18416c35882612bcb` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows-sys` | 0.61.2 | crates.io (shipped target) | `ae137229bcbd6cdf0f7b80a31df61766145077ddf49416a728b02cb3921ff3fc` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows-targets` | 0.52.6 | crates.io (shipped target) | `9b724f72796e036ab90c1021d4780d4d3d648aca59e491e6b98e725b84e99973` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows-targets` | 0.53.5 | crates.io (shipped target) | `4945f9f551b88e0d65f3db0bc25c33b8acea4d9e41163edf90dcd0b19f9069f3` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows-threading` | 0.2.1 | crates.io (shipped target) | `3949bd5b99cafdf1c7ca86b43ca564028dfe27d66958f2470940f73d86d75b37` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows_x86_64_msvc` | 0.52.6 | crates.io (shipped target) | `589f6da84c646204747d1270a2a5661ea66ed1cced2631d546fdfb155959f9ec` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows_x86_64_msvc` | 0.53.1 | crates.io (shipped target) | `d6bbff5f0aada427a1e5a6da5f1f98158182f26556f345ac9e04d36d0ebed650` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `winreg` | 0.10.1 | crates.io (shipped target) | `80d0f4e272c85def139476380b12f9ac60926689dd2e01d4923222f40580869d` | crate authors (see bundled LICENSE) | MIT | none |
| `xxhash-rust` | 0.8.21 | crates.io (shipped target) | `40de123dbb523ebcc00d61ec01840ad192578afc378d859f3429caa38308fad5` | crate authors (see bundled LICENSE) | BSL-1.0 | none |
| `zeroize` | 1.9.2 | crates.io (shipped target) | `85ccff8a4805aba1eaa4cd4afcd49f7557dd2cf5fd79ffc37f8959466effc5aa` | Copyright (c) 2018-2024 The RustCrypto Project Developers | Apache-2.0 OR MIT | none |
| `zmij` | 1.0.23 | crates.io (shipped target) | `29666d0abbfad1e3dc4dcf6144730dd3a3ab225bbbdac83319345b1b44ccfc1b` | crate authors (see bundled LICENSE) | MIT | none |

### In the lockfile but built for no shipped target

82 components are reachable only for targets the product never ships (wasm32, UEFI, other Unices). They are recorded for honesty; the Windows and macOS binaries never compile or link them, and `deny.toml`'s `[graph] targets` limits the machine check to the shipped targets.

| Component | Version | Origin | Tarball SHA-256 | Copyright | Licence | Modifications |
| --- | --- | --- | --- | --- | --- | --- |
| `android_system_properties` | 0.1.6 | crates.io (not a shipped target) | `ae221649c9976a6f6c56ae1facf410f3ddb33cc661c4b7b61020a912d4237fbc` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `block-buffer` | 0.10.4 | crates.io (not a shipped target) | `3078c7629b62d3f0439517fa394996acacc5cbc91c5a20d8c658e77abd503a71` | crate authors (see bundled LICENSE) | UNDECLARED | none |
| `borsh` | 1.8.1 | crates.io (not a shipped target) | `553c5d846a6ba5150c65e3b1b8ec073bcf1abc20f9b7220de384a4443ea4e20a` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `borsh-derive` | 1.8.1 | crates.io (not a shipped target) | `12cdfe656708a01f89b451a7d36466e6fe6c414de0aa18fc54f864f6f9ca9f56` | crate authors (see bundled LICENSE) | Apache-2.0 | none |
| `bs58` | 0.5.1 | crates.io (not a shipped target) | `bf88ba1141d185c399bee5288d850d63b8369520c1eafc32a0430b5b6c287bf4` | crate authors (see bundled LICENSE) | MIT/Apache-2.0 | none |
| `bumpalo` | 3.20.4 | crates.io (not a shipped target) | `87a0cf66fd1eb2fb7b822cb78370d82303750809bc6ba855f3f58e517d3238db` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `chrono` | 0.4.45 | crates.io (not a shipped target) | `1aa79e62e7697b8e29b513a68abacf485adcd1fe8284a4316c5ae868e6633327` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `cipher` | 0.4.4 | crates.io (not a shipped target) | `773f3b9af64447d2ce9850330c473515014aa235e6a783b02db81ff39e4a3dad` | crate authors (see bundled LICENSE) | UNDECLARED | none |
| `core-foundation-sys` | 0.8.7 | crates.io (not a shipped target) | `773648b94d0e5d620f64f280777445740e61fe701025087ec8b57f45c791888b` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `cpufeatures` | 0.2.17 | crates.io (not a shipped target) | `59ed5838eebb26a2bb2e58f6d5b5316989ae9d08bab10e0e6d103e656d1b0280` | crate authors (see bundled LICENSE) | UNDECLARED | none |
| `crypto-common` | 0.1.7 | crates.io (not a shipped target) | `78c8292055d1c1df0cce5d180393dc8cce0abec0a7102adb6c7b1eef6016d60a` | crate authors (see bundled LICENSE) | UNDECLARED | none |
| `ct-codecs` | 1.1.8 | crates.io (not a shipped target) | `8fd9f3db6f2cfef61c10613071955154ffdc9e515daebff26de4b54e35038fdd` | crate authors (see bundled LICENSE) | UNDECLARED | none |
| `digest` | 0.10.7 | crates.io (not a shipped target) | `9ed9a281f7bc9b7576e61468ba615a66a5c8cfdff42420a70aa82701a3b1e292` | crate authors (see bundled LICENSE) | UNDECLARED | none |
| `generic-array` | 0.14.7 | crates.io (not a shipped target) | `85649ca51fd72272d7821adaf274ad91c288277713d9c18820d8499a7ff69e9a` | crate authors (see bundled LICENSE) | UNDECLARED | none |
| `hashbrown` | 0.12.3 | crates.io (not a shipped target) | `8a9ee70c43aaf417c914396645a0fa852624801b24ebb7ae78fe8272889ac888` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `hermit-abi` | 0.5.3 | crates.io (not a shipped target) | `e17592d60ebacc7d5e169f4663c5f84f9161cc90328abcfe8456f41e4dfcb284` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `hmac` | 0.12.1 | crates.io (not a shipped target) | `6c49c37c09c17a53d937dfbb742eb3a961d65a994e6bcdcf37e7399d0cc8ab5e` | crate authors (see bundled LICENSE) | UNDECLARED | none |
| `iana-time-zone` | 0.1.65 | crates.io (not a shipped target) | `e31bc9ad994ba00e440a8aa5c9ef0ec67d5cb5e5cb0cc7f8b744a35b389cc470` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `iana-time-zone-haiku` | 0.1.2 | crates.io (not a shipped target) | `f31827a206f56af32e590ba56d5d2d085f558508192593743f16b2306495269f` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `indexmap` | 1.9.3 | crates.io (not a shipped target) | `bd070e393353796e801d209ad339e89596eb4c8d430d18ede6a1cced8fafbd99` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `inotify` | 0.11.5 | crates.io (not a shipped target) | `4cc00ea907cab49550b7da656f80ebb97be1b997d931fbcd28d39734e17ce592` | crate authors (see bundled LICENSE) | ISC | none |
| `inotify-sys` | 0.1.8 | crates.io (not a shipped target) | `c033f80b2c113cdf91ab7a33faa9cbc014726dcad99880c8609af2a370edf37d` | crate authors (see bundled LICENSE) | ISC | none |
| `inout` | 0.1.4 | crates.io (not a shipped target) | `879f10e63c20629ecabbb64a8010319738c66a5cd0c29b02d63d272b03751d01` | crate authors (see bundled LICENSE) | UNDECLARED | none |
| `jiff` | 0.2.46 | crates.io (not a shipped target) | `175dc66334db3b9ab9985bf8b61cfed50dc16d20964bb47f9e479adcae984a7f` | crate authors (see bundled LICENSE) | Unlicense OR MIT | none |
| `jiff-core` | 0.1.8 | crates.io (not a shipped target) | `e599b80292e597019b8b3e392de3f4bea2959ddfb8c7dff60e035e9e311a2c1b` | crate authors (see bundled LICENSE) | Unlicense OR MIT | none |
| `jiff-static` | 0.2.46 | crates.io (not a shipped target) | `c7b1af7547d47354bc438d797e3854601bde8f8d185780c5ba4ab27afa54f1ba` | crate authors (see bundled LICENSE) | Unlicense OR MIT | none |
| `jiff-static` | 1.1.0 | crates.io (not a shipped target) | `27b729c549d3efb5855b3c80b0ee8ee1850d56330a127382fe2760965741c1f3` | crate authors (see bundled LICENSE) | Unlicense OR MIT | none |
| `jiff-tzdb` | 0.1.10 | crates.io (not a shipped target) | `0980fca2cc272465bd60e82397607ba9f33add9e48defd77923301bbd03808f2` | crate authors (see bundled LICENSE) | Unlicense OR MIT | none |
| `jiff-tzdb` | 1.0.0 | crates.io (not a shipped target) | `12e71a1b68a875a44a33bb7a1dd84392cb77145a3367a552a3cfe6a4f5cf3afc` | crate authors (see bundled LICENSE) | Unlicense OR MIT | none |
| `jiff-tzdb-platform` | 0.1.3 | crates.io (not a shipped target) | `875a5a69ac2bab1a891711cf5eccbec1ce0341ea805560dcd90b7a2e925132e8` | crate authors (see bundled LICENSE) | Unlicense OR MIT | none |
| `jiff-tzdb-platform` | 1.0.0 | crates.io (not a shipped target) | `dc65b284afcfa8f6cf189c7274c805505314a7ab975c60e1f548bff56525420e` | crate authors (see bundled LICENSE) | Unlicense OR MIT | none |
| `js-sys` | 0.3.107 | crates.io (not a shipped target) | `8dc09d2154098bbf4ef54eab6b117a3c24cbbffe94046b16ee6d6d4510584d3a` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `kqueue` | 1.2.1 | crates.io (not a shipped target) | `8d763e5b24120b4ddf50de6c92308156765aabfbbccebf401da7cff2d70a41ea` | crate authors (see bundled LICENSE) | MIT | none |
| `kqueue-sys` | 1.1.2 | crates.io (not a shipped target) | `07293a4e297ac234359b510362495713f75ea345d5307140414f20c69ffeb087` | crate authors (see bundled LICENSE) | MIT | none |
| `linux-raw-sys` | 0.12.1 | crates.io (not a shipped target) | `32a66949e030da00e8c7d4434b251670a91556f4144941d37452769c25d58a53` | crate authors (see bundled LICENSE) | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | none |
| `minisign` | 0.10.0 | crates.io (not a shipped target) | `3062dbbf4d8f57899e2252804f7512a4fd89c8211c58fa6c786d38794a0c809d` | crate authors (see bundled LICENSE) | UNDECLARED | none |
| `minisign-verify` | 0.3.0 | crates.io (not a shipped target) | `871285dc19d8d0ebe0eef3d0e99a205f2a71363b122632cbbfa4a6c370a960ce` | crate authors (see bundled LICENSE) | UNDECLARED | none |
| `pbkdf2` | 0.12.2 | crates.io (not a shipped target) | `f8ed6a7761f76e3b9f92dfb0a60a6a6477c61024b775147ff0973a02653abaf2` | crate authors (see bundled LICENSE) | UNDECLARED | none |
| `portable-atomic` | 1.15.0 | crates.io (not a shipped target) | `05c8b63e8d9609db387f0324918f81d68fe27748f084ef092fb35954d0539a85` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `portable-atomic-util` | 0.2.8 | crates.io (not a shipped target) | `10ab3eb7f3becc3a1cbc4f2c6f20267996cfc1a6467a873763411b136a122715` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `proc-macro-crate` | 3.5.0 | crates.io (not a shipped target) | `e67ba7e9b2b56446f1d419b1d807906278ffa1a658a8a5d8a39dcb1f5a78614f` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `r-efi` | 6.0.0 | crates.io (not a shipped target) | `f8dcc9c7d52a811697d2151c701e0d08956f92b0e24136cf4cf27b57a6a0d9bf` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 OR LGPL-2.1-or-later | none |
| `redox_syscall` | 0.5.18 | crates.io (not a shipped target) | `ed2bf2547551a7053d6fdfafda3f938979645c44812fbfcda098faae3f1a362d` | crate authors (see bundled LICENSE) | MIT | none |
| `rpassword` | 7.5.5 | crates.io (not a shipped target) | `1fa2c5d9304b618df61ff17f3d3485c6e1854a3d94902a49abbb8d43dfbe0464` | crate authors (see bundled LICENSE) | UNDECLARED | none |
| `rsqlite-vfs` | 0.2.0 | crates.io (not a shipped target) | `353b74f9810d5b085b6c42c9d86a5f0fdb795553235cdd48753b32e3809d18a7` | crate authors (see bundled LICENSE) | MIT | none |
| `rtoolbox` | 0.0.6 | crates.io (not a shipped target) | `9a1efe12a1469752d0e6ff5ebec0b6ef4924cc5c4c71046b0ec730040535819d` | crate authors (see bundled LICENSE) | UNDECLARED | none |
| `salsa20` | 0.10.2 | crates.io (not a shipped target) | `97a22f5af31f73a954c10289c93e8a50cc23d971e80ee446f1f6f7137a088213` | crate authors (see bundled LICENSE) | UNDECLARED | none |
| `schemars` | 0.9.0 | crates.io (not a shipped target) | `4cd191f9397d57d581cddd31014772520aa448f65ef991055d7f61582c65165f` | crate authors (see bundled LICENSE) | MIT | none |
| `scrypt` | 0.11.0 | crates.io (not a shipped target) | `0516a385866c09368f0b5bcd1caff3366aace790fcd46e2bb032697bb172fd1f` | crate authors (see bundled LICENSE) | UNDECLARED | none |
| `sha2` | 0.10.9 | crates.io (not a shipped target) | `a7507d819769d01a365ab707794a4084392c824f54a7a6a7862f8c3d0892b283` | crate authors (see bundled LICENSE) | UNDECLARED | none |
| `sqlite-wasm-rs` | 0.6.3 | crates.io (not a shipped target) | `a6cd504cecbfe7eef649988840f9a6cb768d11085efec138f8e99f160632d867` | crate authors (see bundled LICENSE) | MIT | none |
| `termcolor` | 1.4.1 | crates.io (not a shipped target) | `06794f8f6c5c898b3275aebefa6b8a1cb24cd2c6c79397ab15774837a0bc5755` | crate authors (see bundled LICENSE) | UNDECLARED | none |
| `time-macros` | 0.2.32 | crates.io (not a shipped target) | `7e689342a48d2ea927c87ea50cabf8594854bf940e9310208848d680d668ed85` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `toml_datetime` | 1.1.3+spec-1.1.0 | crates.io (not a shipped target) | `173f25c883cd2176a2d8212155638c0a60d484a9d84546d270866f40f56b6e49` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `toml_edit` | 0.25.21+spec-1.1.0 | crates.io (not a shipped target) | `88497dab46de5bf343ec66b05c251e48c6213f3e9170c70a70a823f7abe886a4` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `toml_parser` | 1.1.7+spec-1.1.0 | crates.io (not a shipped target) | `0bb28d6e049a9766c3bd91a8326e6179f5b132dec87906bb97018ef7a2f3431a` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `ts-rs` | 12.0.1 | crates.io (not a shipped target) | `756050066659291d47a554a9f558125db17428b073c5ffce1daf5dcb0f7231d8` | crate authors (see bundled LICENSE) | UNDECLARED | none |
| `ts-rs-macros` | 12.0.1 | crates.io (not a shipped target) | `38d90eea51bc7988ef9e674bf80a85ba6804739e535e9cab48e4bb34a8b652aa` | crate authors (see bundled LICENSE) | UNDECLARED | none |
| `valuable` | 0.1.1 | crates.io (not a shipped target) | `ba73ea9cf16a25df0c8caa16c51acb937d5712a8429db78a3ee29d5dcacd3a65` | crate authors (see bundled LICENSE) | MIT | none |
| `version_check` | 0.9.5 | crates.io (not a shipped target) | `0b928f33d975fc6ad9f86c8f283853ad26bdd5b10b7f1542aa2fa15e2289105a` | crate authors (see bundled LICENSE) | UNDECLARED | none |
| `wasi` | 0.11.1+wasi-snapshot-preview1 | crates.io (not a shipped target) | `ccf3ec651a847eb01de73ccad15eb7d99f80485de043efb2f370cd654f4ea44b` | crate authors (see bundled LICENSE) | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | none |
| `wasm-bindgen` | 0.2.130 | crates.io (not a shipped target) | `a0181c14ddd6c7b8b0b0132a5f1ea2f32be0d893cd3ea97b6e3b28886b8a3d1c` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `wasm-bindgen-macro` | 0.2.130 | crates.io (not a shipped target) | `6e931a02a39abdbf66966fc35902b5ed58344750a70885bed4ebb3d8eaf28ed9` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `wasm-bindgen-macro-support` | 0.2.130 | crates.io (not a shipped target) | `2ca4b54280e455bd831e33a6b8e734baf432fe63fbc35c42ac14ce67a043a53a` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `wasm-bindgen-shared` | 0.2.130 | crates.io (not a shipped target) | `3b1f9c3798725016c6ee5f2f57869ec0831e8bbc0ab0310a86e787e97f41389e` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `winapi-i686-pc-windows-gnu` | 0.4.0 | crates.io (not a shipped target) | `ac3b87c63620426dd9b991e5ce0329eff545bccbbb34f3be09ff6fb6ab51b7b6` | crate authors (see bundled LICENSE) | MIT/Apache-2.0 | none |
| `winapi-x86_64-pc-windows-gnu` | 0.4.0 | crates.io (not a shipped target) | `712e227841d057c1ee1cd2fb22fa7e5a5461ae8e48fa2ca79ec42cfc1931183f` | crate authors (see bundled LICENSE) | MIT/Apache-2.0 | none |
| `windows_aarch64_gnullvm` | 0.52.6 | crates.io (not a shipped target) | `32a4622180e7a0ec044bb555404c800bc9fd9ec262ec147edd5989ccd0c02cd3` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows_aarch64_gnullvm` | 0.53.1 | crates.io (not a shipped target) | `a9d8416fa8b42f5c947f8482c43e7d89e73a173cead56d044f6a56104a6d1b53` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows_aarch64_msvc` | 0.52.6 | crates.io (not a shipped target) | `09ec2a7bb152e2252b53fa7803150007879548bc709c039df7627cabbd05d469` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows_aarch64_msvc` | 0.53.1 | crates.io (not a shipped target) | `b9d782e804c2f632e395708e99a94275910eb9100b2114651e04744e9b125006` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows_i686_gnu` | 0.52.6 | crates.io (not a shipped target) | `8e9b5ad5ab802e97eb8e295ac6720e509ee4c243f69d781394014ebfe8bbfa0b` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows_i686_gnu` | 0.53.1 | crates.io (not a shipped target) | `960e6da069d81e09becb0ca57a65220ddff016ff2d6af6a223cf372a506593a3` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows_i686_gnullvm` | 0.52.6 | crates.io (not a shipped target) | `0eee52d38c090b3caa76c563b86c3a4bd71ef1a819287c19d586d7334ae8ed66` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows_i686_gnullvm` | 0.53.1 | crates.io (not a shipped target) | `fa7359d10048f68ab8b09fa71c3daccfb0e9b559aed648a8f95469c27057180c` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows_i686_msvc` | 0.52.6 | crates.io (not a shipped target) | `240948bc05c5e7c6dabba28bf89d89ffce3e303022809e73deaefe4f6ec56c66` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows_i686_msvc` | 0.53.1 | crates.io (not a shipped target) | `1e7ac75179f18232fe9c285163565a57ef8d3c89254a30685b57d83a38d326c2` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows_x86_64_gnu` | 0.52.6 | crates.io (not a shipped target) | `147a5c80aabfbf0c7d901cb5895d1de30ef2907eb21fbbab29ca94c5b08b1a78` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows_x86_64_gnu` | 0.53.1 | crates.io (not a shipped target) | `9c3842cdd74a865a8066ab39c8a7a473c0778a3f29370b5fd6b4b9aa7df4a499` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows_x86_64_gnullvm` | 0.52.6 | crates.io (not a shipped target) | `24d5b23dc417412679681396f2b49f3de8c1473deb516bd34410872eff51ed0d` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows_x86_64_gnullvm` | 0.53.1 | crates.io (not a shipped target) | `0ffa179e2d07eee8ad8f57493436566c7cc30ac536a3379fdf008f47f6bb7ae1` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `winnow` | 1.0.5 | crates.io (not a shipped target) | `8c3b93199df0ab874cdf0c6a94f0a0dc3423fe41f1cafb62b8bd7b1deb277aef` | crate authors (see bundled LICENSE) | MIT | none |

<!-- END GENERATED THIRD-PARTY TABLES -->

## Vendored crates

| component | version / commit | origin | licence | modified | provenance |
| --- | --- | --- | --- | --- | --- |
| `codedon-terminald` (durable terminal daemon; bins `codedon-terminald`, `codedon-terminal`; lib `codedon_terminald`) | upstream Orca `native/orca-terminal-host` @ `bea9cdd3be` (2026-12-02T10:34Z), package version `0.1.0`, `PROTOCOL_VERSION = 67`, `PROTOCOL_MINOR = 3` | <https://github.com/stablyai/orca> | **MIT** (Copyright (c) 2026 Lovecast Inc.); text in `vendor/terminald/LICENSE` and `LICENSES/orca-MIT.txt` | adapted: patch series P1–P7 (library facade, operator CLI, codedon data paths, OSC 7501 declared status, bounded transcript, endpoint helper, protocol minor + workspace tag) | `vendor/terminald/PROVENANCE.md`; drift check `tools/verify-terminald-vendor.ps1` |

The vendored crate is a **standalone** cargo package (its own `Cargo.lock`, excluded from the root
workspace). Its dependency graph is MIT / Apache-2.0 only: `alacritty_terminal` 0.26 (Apache-2.0),
`portable-pty` 0.9 (MIT), `interprocess` 2.4 (MIT OR Apache-2.0, Windows), `serde`, `serde_json`,
`uuid`, `libc`, `nix`, `signal-hook`, `serial2`, `filedescriptor`, `base64`, `unicode-width` (MIT or
Apache-2.0). `crates/terminal` links that crate, so those components also appear in the generated
table above; the root `cargo deny` run covers them and `cargo deny` inside `vendor/terminald` covers
the standalone lock.

## Related files

- `THIRD_PARTY-WEB.md` — npm dependencies of `apps/codedon`, arrives with step 6.
- `LICENSES/README.md` — licence texts and the add-a-licence policy.
- `deny.toml` — the machine-enforced allow-list, bans and sources.
- `contract/v1/` — the wire contract these dependencies serialise; not a dependency table.
