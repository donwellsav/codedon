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

132 registry components are in the dependency graph for at least one shipped target. Checksums are the `Cargo.lock` registry checksums; licence strings are the declared SPDX expressions.

| Component | Version | Origin | Tarball SHA-256 | Copyright | Licence | Modifications |
| --- | --- | --- | --- | --- | --- | --- |
| `anstream` | 1.0.0 | crates.io (shipped target) | `824a212faf96e9acacdbd09febd34438f8f711fb84e09a8916013cd7815ca28d` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `anstyle` | 1.0.14 | crates.io (shipped target) | `940b3a0ca603d1eade50a4846a2afffd5ef57a9feac2c0e2ec2e14f9ead76000` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `anstyle-parse` | 1.0.0 | crates.io (shipped target) | `52ce7f38b242319f7cabaa6813055467063ecdc9d355bbb4ce0c68908cd8130e` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `anstyle-query` | 1.1.5 | crates.io (shipped target) | `40c48f72fd53cd289104fc64099abca73db4166ad86ea0b4341abe65af83dadc` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `anstyle-wincon` | 3.0.11 | crates.io (shipped target) | `291e6a250ff86cd4a820112fb8898808a366d8f9f58ce16d1f538353ad55747d` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `anyhow` | 1.0.105 | crates.io (shipped target) | `2cb931c189b85683d69a5cfad41d4d418671e1ac413dd209f3f2fc31e3cfd902` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `atomic-waker` | 1.1.2 | crates.io (shipped target) | `1505bd5d3d116872e7271a6d4e16d81d0c8570876c8de68093a09ac269d8aac0` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `atomic-write-file` | 0.3.1 | crates.io (shipped target) | `ae67d5c03ee972c101a1d8db3ddbf8a9c819ad1ea9d6fd9cd385605547b60edb` | crate authors (see bundled LICENSE) | BSD-3-Clause | none |
| `axum` | 0.8.9 | crates.io (shipped target) | `31b698c5f9a010f6573133b09e0de5408834d0c82f8d7475a89fc1867a71cd90` | crate authors (see bundled LICENSE) | MIT | none |
| `axum-core` | 0.5.6 | crates.io (shipped target) | `08c78f31d7b1291f7ee735c1c6780ccde7785daae9a9206026862dab7d8792d1` | crate authors (see bundled LICENSE) | MIT | none |
| `bitflags` | 2.13.2 | crates.io (shipped target) | `3ded4057c258ba199e2d26386d3af3780957ecaee6c4ef4041c6b4b8b97c0b06` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `block-buffer` | 0.12.1 | crates.io (shipped target) | `d2f6c7dbe95a6ed67ad9f18e57daf93a2f034c524b99fd2b76d18fdfeb6660aa` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `bytes` | 1.12.2 | crates.io (shipped target) | `776dfebd015e2d8732c684a2c71003674ccb49457b539b9e82151ba38e96dd7c` | crate authors (see bundled LICENSE) | MIT | none |
| `cc` | 1.12.0 | crates.io (shipped target) | `95e45cf2980b2d467be49a9ed942c9179b701063a7ca3d037de7ee9bd67f8d66` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `cfg-if` | 1.0.5 | crates.io (shipped target) | `4e7648175b45a9a48536d676f68d918270699102aa8dab5496df06904c914600` | Copyright (c) 2014 Alex Crichton | MIT OR Apache-2.0 | none |
| `cfg_aliases` | 0.2.2 | crates.io (shipped target) | `f079e83a288787bcd14a6aea84cee5c87a67c5a3e660c30f557a3d24761b3527` | crate authors (see bundled LICENSE) | MIT | none |
| `chacha20` | 0.10.2 | crates.io (shipped target) | `65c35e4b699c7e15ccbe7ee35c005e4fc0a278d22238a2857e6ce2dadeda1b06` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `clap` | 4.6.10 | crates.io (shipped target) | `50066ca966813ca8957ee15361752f19424a8ff620dbe9c8993d9f99d99b04b3` | Copyright (c) 2015-2025 clap-rs contributors | MIT OR Apache-2.0 | none |
| `clap_builder` | 4.6.10 | crates.io (shipped target) | `a0ed97c96ef4efb3cc84e09fa388df4463e7cc3224ec38d7b1d9e45749333590` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `clap_derive` | 4.6.9 | crates.io (shipped target) | `b4c174f11f949b9ca8c60580925e282b9cbd5454750e506f08648b2038080cd7` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `clap_lex` | 1.1.2 | crates.io (shipped target) | `e0921b3876b3a1df8a1c9f912e7f94342458022c2e84288015893d83c4d62a79` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `colorchoice` | 1.0.5 | crates.io (shipped target) | `1d07550c9036bf2ae0c684c4297d503f838287c83c53686d05370d0e139ae570` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `const-oid` | 0.10.3 | crates.io (shipped target) | `be95d4a884358a21a199689323c29e9256b4a1b315e22f183d155422041d3a9a` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `cpufeatures` | 0.3.1 | crates.io (shipped target) | `5ca28b0ae3115b884660db4118d803791fd6756b6e88f39c0f3f7859060d7566` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `crc32fast` | 1.5.6 | crates.io (shipped target) | `fd9ae8fcb3ea71b0b26338b4ffb13006bb175de8fd07921089a906ce7e5e6945` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `crossbeam-channel` | 0.5.17 | crates.io (shipped target) | `98b0cc327b5bc766e7fda9c9260cc0fa81b43a8e240440422dff70788e3f9ef1` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `crossbeam-utils` | 0.8.23 | crates.io (shipped target) | `a31eee39dddec8330830986fcd7625edb5a24ec90ea038215273bbc3adb08ac6` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `crypto-common` | 0.2.2 | crates.io (shipped target) | `ce6e4c961d6cd6c9a86db418387425e8bdeaf05b3c8bc1411e6dca4c252f1453` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `deranged` | 0.5.9 | crates.io (shipped target) | `9e9de72ce2ad1f90dc62fa25f0f430ef85eb4b0d8fa0be4f30373bc40a21d28e` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `digest` | 0.11.3 | crates.io (shipped target) | `f1dd6dbb5841937940781866fa1281a1ff7bd3bf827091440879f9994983d5c2` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `errno` | 0.3.15 | crates.io (shipped target) | `e35d6e78f4cebb90e51d543db8fe41528851d6deeef6ef21ebd4bfdc1e784776` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `fallible-iterator` | 0.3.0 | crates.io (shipped target) | `2acce4a10f12dc2fb14a218589d4f1f62ef011b2d0cc4b3cb1bba8e94da14649` | crate authors (see bundled LICENSE) | MIT/Apache-2.0 | none |
| `fallible-streaming-iterator` | 0.1.9 | crates.io (shipped target) | `7360491ce676a36bf9bb3c56c1aa791658183a54d2744120f27285738d90465a` | crate authors (see bundled LICENSE) | MIT/Apache-2.0 | none |
| `fastrand` | 2.5.0 | crates.io (shipped target) | `da7c62ceae207dd37ea5b845da6a0696c799f85e97da1ab5b7910be3c1c80223` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `find-msvc-tools` | 0.1.16 | crates.io (shipped target) | `3e44f110d1777dc6559a51e7d45083945ded4f1bf3305494350f693b6d20b9c8` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `foldhash` | 0.2.0 | crates.io (shipped target) | `77ce24cb58228fbb8aa041425bb1050850ac19177686ea6e0f41a70416f56fdb` | crate authors (see bundled LICENSE) | Zlib | none |
| `fs4` | 1.1.1 | crates.io (shipped target) | `77ef21c1191fc66f6f0b6d38ce4b22d589e42980abb4e27bb6c94e4ff4076d5a` | Copyright (c) 2015 Dan Burkert; Copyright (c) 2026 Al Liu | MIT OR Apache-2.0 | none |
| `futures-core` | 0.3.34 | crates.io (shipped target) | `92d699e522242e69e3003b94ecc1f960f3a5e015aa7c5d7486e65ad01dd94f5e` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `futures-macro` | 0.3.34 | crates.io (shipped target) | `9fb9654ba8355388abeb8dcb4fc62f511300867002afc858860463bdd9fe0c44` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `futures-sink` | 0.3.34 | crates.io (shipped target) | `1944426bf7d03f1d14f708785e4b33efd750b36d48a157b836b3efc15ede8e1d` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `futures-task` | 0.3.34 | crates.io (shipped target) | `cd417de3d1d015fc3bfd2b1ea46dfc7bab72ef86f1cc7cc9c78e728b34a6d1fd` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `futures-util` | 0.3.34 | crates.io (shipped target) | `0d50a92467f8ba5dd6e3ee5d4bd04d73ab2e4e1c44474a0674821dfce14b79bc` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `getrandom` | 0.4.3 | crates.io (shipped target) | `300e883d756b2e4ec94e02791f39b04b522276138852cfc41d9fb7e904106099` | Copyright (c) 2018-2026 The rust-random Project Developers | MIT OR Apache-2.0 | none |
| `hashbrown` | 0.17.2 | crates.io (shipped target) | `735eaa21a6a5ffb2e84362faaeb90c05ba8e19797ca30428478cb6ea3a4921bc` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `hashlink` | 0.12.2 | crates.io (shipped target) | `a596f1b20ed2cc5ecac41a164aaebc7258057060f06c0cf7a2ba3991ee7990fb` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `heck` | 0.5.0 | crates.io (shipped target) | `2304e00983f87ffb38b55b444b5e3b60a884b5d30c0fca7d82fe33449bbe55ea` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `hex` | 0.4.3 | crates.io (shipped target) | `7f24254aa9a54b5c858eaee2f5bccdb46aaf0e486a595ed5fd8f86ba55232a70` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `http` | 1.6.0 | crates.io (shipped target) | `a07dc2d082802d1782faa5b3c8ac252f3a4fc89f51e76c3f37dc2d1a5b857c05` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `http-body` | 1.1.0 | crates.io (shipped target) | `ca2a8f2913ee65f60facd6a5905613afaa448497a0230cc41ce022d93290bc2c` | crate authors (see bundled LICENSE) | MIT | none |
| `http-body-util` | 0.1.5 | crates.io (shipped target) | `23169fe34a5fbcdd3f3862e78fb9b6fccd5f02a6dc6f732547005d45631ce71c` | crate authors (see bundled LICENSE) | MIT | none |
| `httparse` | 1.10.1 | crates.io (shipped target) | `6dbf3de79e51f3d586ab4cb9d5c3e2c14aa28ed23d180cf89b4df0454a69cc87` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `httpdate` | 1.0.3 | crates.io (shipped target) | `df3b46402a9d5adb4c86a0cf463f42e19994e3ee891101b1841f30a545cb49a9` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `hybrid-array` | 0.4.15 | crates.io (shipped target) | `27f864f10dfb56725ce5ce5472bc52252c8f93a4ab86327122cebf62c5f59a17` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `hyper` | 1.13.0 | crates.io (shipped target) | `229c6ff5584df4c6becbfe00567128bac768c8cd32ebc8a8366bd81ed072e8f3` | Copyright (c) 2014-2025 Sean McArthur | MIT | none |
| `hyper-util` | 0.1.21 | crates.io (shipped target) | `ddc03d96684f9226b8a787cdb71488417b53ab5ea8fdb1dac946cb9431cc8bff` | crate authors (see bundled LICENSE) | MIT | none |
| `is_terminal_polyfill` | 1.70.2 | crates.io (shipped target) | `a6cb138bb79a146c1bd460005623e142ef0181e3d0219cb493e02f7d08a35695` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `itoa` | 1.0.19 | crates.io (shipped target) | `3bd1574e617a9a6c1f8f8181bd7e841e1f20e4277607ef28945765188d6284d4` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `lazy_static` | 1.5.1 | crates.io (shipped target) | `20870f649af7073d53e38067b2a84312175d56ea15217e1b15bc83506ec50afb` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `libc` | 0.2.191 | crates.io (shipped target) | `65cd87c9a6d60536580b316ad985726104730a5151c99845f2490428ef91240a` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `libsqlite3-sys` | 0.40.0 | crates.io (shipped target) | `b06e69070b7e12262b0cd90832f0a7396f142a2b330181255562decf9f0c6215` | crate authors (see bundled LICENSE) | MIT | none |
| `log` | 0.4.35 | crates.io (shipped target) | `5d15f86d12da44cd8d4ec3c73984537eb7f4cadcb9776a575a0a8a05ca11005c` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `matchers` | 0.2.0 | crates.io (shipped target) | `d1525a2a28c7f4fa0fc98bb91ae755d1e2d1505079e05539e35bc876b5d65ae9` | crate authors (see bundled LICENSE) | MIT | none |
| `matchit` | 0.8.4 | crates.io (shipped target) | `47e1ffaa40ddd1f3ed91f717a33c8c0ee23fff369e3aa8772b9605cc1d22f4c3` | crate authors (see bundled LICENSE) | MIT AND BSD-3-Clause | none |
| `memchr` | 2.8.3 | crates.io (shipped target) | `cf8baf1c55e62ffcace7a9f06f4bd9cd3f0c4beb022d3b367256b91b87513d98` | Copyright (c) 2015 Andrew Gallant | Unlicense OR MIT | none |
| `mime` | 0.3.18 | crates.io (shipped target) | `d5848f5a9e8117cf94f2f90faac24a87ff81600ff8628c1e3deaab572e76bfa1` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `mio` | 1.2.5 | crates.io (shipped target) | `20521a903f02b0a573cd6840e9d0a5a0cc043d361fe924092cd70f8556cc9c4a` | crate authors (see bundled LICENSE) | MIT | none |
| `nix` | 0.31.4 | crates.io (shipped target) | `2bc81ce8148d3b4f3274da811f11cdd824ae661ee4ef732cdb229825cf5be7f7` | crate authors (see bundled LICENSE) | MIT | none |
| `nu-ansi-term` | 0.50.3 | crates.io (shipped target) | `7957b9740744892f114936ab4a57b3f487491bbeafaf8083688b16841a4240e5` | crate authors (see bundled LICENSE) | MIT | none |
| `num-conv` | 0.2.2 | crates.io (shipped target) | `521739c6d2bac4aa25192232afe6841231376b2b26d4d9fae5ecf8ca5772e441` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `once_cell` | 1.21.4 | crates.io (shipped target) | `9f7c3e4beb33f85d45ae3e3a1792185706c8e16d043238c593331cc7cd313b50` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `once_cell_polyfill` | 1.70.2 | crates.io (shipped target) | `384b8ab6d37215f3c5301a95a4accb5d64aa607f1fcb26a11b5303878451b4fe` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `percent-encoding` | 2.3.2 | crates.io (shipped target) | `9b4f627cb1b25917193a259e49bdad08f671f8d9708acfd5fe0a8c1455d87220` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `pin-project-lite` | 0.2.18 | crates.io (shipped target) | `c938015719552d665fd0553b90d96cd7ff58e83e4c061ca99e6bb78865a72752` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `pkg-config` | 0.3.34 | crates.io (shipped target) | `f6b464fbc74e149a392436b17d523f769e057cb6877f6a5c4618bc6f11800548` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `powerfmt` | 0.2.1 | crates.io (shipped target) | `4a6394b9e965e73d0a289ee54f589087e2c676aedf60885baf52c76b771e4958` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `proc-macro2` | 1.0.107 | crates.io (shipped target) | `985e7ec9bb745e6ce6535b544d84d6cd6f7ad8bd711c398938ae983b91a766d9` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `quote` | 1.0.47 | crates.io (shipped target) | `1fbf4db142a473a8d80c26bbf18454ed458bf8d26c8219c331daecfdbd079001` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `rand` | 0.10.4 | crates.io (shipped target) | `8f6fa277c67e6ea590466f04c3fe82cb509f0864fe470643e5570de9514a9b11` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `rand_core` | 0.10.1 | crates.io (shipped target) | `63b8176103e19a2643978565ca18b50549f6101881c443590420e4dc998a3c69` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `regex-automata` | 0.4.19 | crates.io (shipped target) | `41d60ef07df457506a0a1a2073112eb4aae5733dbd2813c3da77d1b0fd441158` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `regex-syntax` | 0.8.12 | crates.io (shipped target) | `d902046e6a28a1e4c3cab97258a0ce11e994903f01c2d97a9447a0b3df85f4f6` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `rusqlite` | 0.43.0 | crates.io (shipped target) | `f172c4812a19b26d1c23cdb0070e69db335503dfa378b910eb857386e5b8beba` | crate authors (see bundled LICENSE) | MIT | none |
| `rustix` | 1.1.6 | crates.io (shipped target) | `e5e76742e5294153d4dde1207dbec5bdd81eef6fabdc0d2118babadabfd858aa` | crate authors (see bundled LICENSE) | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | none |
| `serde` | 1.0.229 | crates.io (shipped target) | `4148590afebada386688f18773da617792bf2ef03ffc1e4cbd2b1d45b023e0ba` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `serde_core` | 1.0.229 | crates.io (shipped target) | `67dca2c9c51e58a4791a4b1ed58308b39c64224d349a935ab5039aa360942a48` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `serde_derive` | 1.0.229 | crates.io (shipped target) | `e7a5d71263a5a7d47b41f6b3f06ba276f10cc18b0931f1799f710578e2309348` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `serde_json` | 1.0.154 | crates.io (shipped target) | `e7e9cc8b1b85264074fbcc02a88680c4096b1e47df8f739dceb03bf482f04bd6` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `serde_path_to_error` | 0.1.20 | crates.io (shipped target) | `10a9ff822e371bb5403e391ecd83e182e0e77ba7f6fe0160b795797109d1b457` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `sha2` | 0.11.3 | crates.io (shipped target) | `820083d430c52864bf834423fc988cbcf61685d6f9d22a765a64e3f6cfe3521c` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `sharded-slab` | 0.1.7 | crates.io (shipped target) | `f40ca3c46823713e0d4209592e8d6e826aa57e928f09752619fc696c499637f6` | crate authors (see bundled LICENSE) | MIT | none |
| `shlex` | 2.0.1 | crates.io (shipped target) | `f8fadd59c855ef2080decdef8ff161eb6661b86933c9d82e5ba29dc602a55aba` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `signal-hook-registry` | 1.4.8 | crates.io (shipped target) | `c4db69cba1110affc0e9f7bcd48bbf87b3f4fc7c61fc9155afd4c469eb3d6c1b` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `slab` | 0.4.12 | crates.io (shipped target) | `0c790de23124f9ab44544d7ac05d60440adc586479ce501c1d6d7da3cd8c9cf5` | crate authors (see bundled LICENSE) | MIT | none |
| `smallvec` | 1.16.6 | crates.io (shipped target) | `3244542535d5de959d90ec55d1b5ff0fd2bb7b1310223907d5f11932847f7b59` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `socket2` | 0.6.5 | crates.io (shipped target) | `c3d1e2c7f27f8d4cb10542a02c49005dbd6e93095799d6f3be745fae9f8fedd4` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `strsim` | 0.11.1 | crates.io (shipped target) | `7da8b5736845d9f2fcb837ea5d9e2628564b3b043a70948a3f0b778838c5fb4f` | crate authors (see bundled LICENSE) | MIT | none |
| `subtle` | 2.6.1 | crates.io (shipped target) | `13c2bddecc57b384dee18652358fb23172facb8a2c51ccc10d74c157bdea3292` | Copyright (c) 2016-2024 Isis Agora Lovecruft, Henry de Valence | BSD-3-Clause | none |
| `symlink` | 0.1.0 | crates.io (shipped target) | `a7973cce6668464ea31f176d85b13c7ab3bba2cb3b77a2ed26abd7801688010a` | crate authors (see bundled LICENSE) | MIT/Apache-2.0 | none |
| `syn` | 2.0.119 | crates.io (shipped target) | `872831b642d1a07999a962a351ed35b955ea2cfc8f3862091e2a240a84f17297` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `syn` | 3.0.10 | crates.io (shipped target) | `4ae9ccbea3a7b0b09443036490c8f34a8b1b760fd345e5c0dae0aac718faea79` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `sync_wrapper` | 1.0.2 | crates.io (shipped target) | `0bf256ce5efdfa370213c1dabab5935a12e49f2c58d15e9eac2870d3b4f27263` | crate authors (see bundled LICENSE) | Apache-2.0 | none |
| `tempfile` | 3.27.0 | crates.io (shipped target) | `32497e9a4c7b38532efcdebeef879707aa9f794296a4f0244f6f69e9bc8574bd` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `thiserror` | 2.0.21 | crates.io (shipped target) | `09e52cb86a36cede5cb101bf8908837b3e4c6e5e59fe7fd85c23fb56200d189e` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `thiserror-impl` | 2.0.21 | crates.io (shipped target) | `fe5197923287db20a58125f0bc85c062f7f2c892de97b18c356f9efb14b28524` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `thread_local` | 1.1.10 | crates.io (shipped target) | `1ad99c4c6d32803332c548b1af0540b357b3f5fc0be8f6c6bfe8b2e6ae784070` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `time` | 0.3.55 | crates.io (shipped target) | `cdb87b95ec50ddfa440816d227a17b2ccbdda963a316a727fda0fc4334f7d134` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `time-core` | 0.1.9 | crates.io (shipped target) | `9e1c906769ad99c88eaa54e728060edef082f8e358ff32030cb7c7d315e81109` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `tokio` | 1.54.1 | crates.io (shipped target) | `b52fd3255258d26fac7264ab5a76b53c13367136dc011d3d6ad4f8ed070396a3` | Copyright (c) 2023 Tokio Contributors | MIT | none |
| `tokio-macros` | 2.7.2 | crates.io (shipped target) | `78773a2a397f451582ce068015985c33193cf6dea8b74d2a639fe457b2f07b0e` | crate authors (see bundled LICENSE) | MIT | none |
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
| `typenum` | 1.20.1 | crates.io (shipped target) | `b6f5e870be6c3b371b77fe0ee0bafb859fa4964b4404c27de1d380043c4dda20` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `unicode-ident` | 1.0.27 | crates.io (shipped target) | `a2c754d6c33795a1c324727428e5a7dedb5b06195f9890bdbcba760d3e246563` | Copyright (c) 1991-2023 Unicode, Inc. | (MIT OR Apache-2.0) AND Unicode-3.0 | none |
| `utf8parse` | 0.2.2 | crates.io (shipped target) | `06abde3611657adf66d383f00b093d7faecc7fa57071cce2578660c9f1010821` | crate authors (see bundled LICENSE) | Apache-2.0 OR MIT | none |
| `uuid` | 1.29.3 | crates.io (shipped target) | `3c14b15dffa2f4bd712103e857140aa04a4f2ff6e955c77d7eb8e53ee02a3b64` | Copyright (c) 2014 The Rust Project Developers | Apache-2.0 OR MIT | none |
| `vcpkg` | 0.2.15 | crates.io (shipped target) | `accd4ea62f7bb7a82fe23066fb0957d48ef677f6eeb8215f372f52e48bb32426` | crate authors (see bundled LICENSE) | MIT/Apache-2.0 | none |
| `windows-link` | 0.101.0 | crates.io (shipped target) | `f4e57b2aae53a240c62b65069a63eaf8d5fa747f5d0d8e670c5210a98847bce4` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows-link` | 0.2.1 | crates.io (shipped target) | `f0805222e57f7521d6a62e36fa9163bc891acd422f971defe97d64e70d0a4fe5` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows-sys` | 0.101.0 | crates.io (shipped target) | `eed2df9f5f458664c87437f6758f0d93085b06433bf66b2b84c23c19f3d2012c` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `windows-sys` | 0.61.2 | crates.io (shipped target) | `ae137229bcbd6cdf0f7b80a31df61766145077ddf49416a728b02cb3921ff3fc` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `zeroize` | 1.9.2 | crates.io (shipped target) | `85ccff8a4805aba1eaa4cd4afcd49f7557dd2cf5fd79ffc37f8959466effc5aa` | Copyright (c) 2018-2024 The RustCrypto Project Developers | Apache-2.0 OR MIT | none |
| `zmij` | 1.0.23 | crates.io (shipped target) | `29666d0abbfad1e3dc4dcf6144730dd3a3ab225bbbdac83319345b1b44ccfc1b` | crate authors (see bundled LICENSE) | MIT | none |

### In the lockfile but built for no shipped target

15 components are reachable only for targets the product never ships (wasm32, UEFI, other Unices). They are recorded for honesty; the Windows and macOS binaries never compile or link them, and `deny.toml`'s `[graph] targets` limits the machine check to the shipped targets.

| Component | Version | Origin | Tarball SHA-256 | Copyright | Licence | Modifications |
| --- | --- | --- | --- | --- | --- | --- |
| `aho-corasick` | 1.1.5 | crates.io (not a shipped target) | `c982642fa9e8606056828ee9a8505737230110bb1099153c79efe865c59d12ba` | crate authors (see bundled LICENSE) | Unlicense OR MIT | none |
| `bumpalo` | 3.20.4 | crates.io (not a shipped target) | `87a0cf66fd1eb2fb7b822cb78370d82303750809bc6ba855f3f58e517d3238db` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `js-sys` | 0.3.107 | crates.io (not a shipped target) | `8dc09d2154098bbf4ef54eab6b117a3c24cbbffe94046b16ee6d6d4510584d3a` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `linux-raw-sys` | 0.12.1 | crates.io (not a shipped target) | `32a66949e030da00e8c7d4434b251670a91556f4144941d37452769c25d58a53` | crate authors (see bundled LICENSE) | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | none |
| `r-efi` | 6.0.0 | crates.io (not a shipped target) | `f8dcc9c7d52a811697d2151c701e0d08956f92b0e24136cf4cf27b57a6a0d9bf` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 OR LGPL-2.1-or-later | none |
| `rsqlite-vfs` | 0.2.0 | crates.io (not a shipped target) | `353b74f9810d5b085b6c42c9d86a5f0fdb795553235cdd48753b32e3809d18a7` | crate authors (see bundled LICENSE) | MIT | none |
| `rustversion` | 1.0.23 | crates.io (not a shipped target) | `cf54715a573b99ac80df0bc206da022bcd442c974952c7b9720069370852e21f` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `sqlite-wasm-rs` | 0.6.3 | crates.io (not a shipped target) | `a6cd504cecbfe7eef649988840f9a6cb768d11085efec138f8e99f160632d867` | crate authors (see bundled LICENSE) | MIT | none |
| `time-macros` | 0.2.32 | crates.io (not a shipped target) | `7e689342a48d2ea927c87ea50cabf8594854bf940e9310208848d680d668ed85` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `valuable` | 0.1.1 | crates.io (not a shipped target) | `ba73ea9cf16a25df0c8caa16c51acb937d5712a8429db78a3ee29d5dcacd3a65` | crate authors (see bundled LICENSE) | MIT | none |
| `wasi` | 0.11.1+wasi-snapshot-preview1 | crates.io (not a shipped target) | `ccf3ec651a847eb01de73ccad15eb7d99f80485de043efb2f370cd654f4ea44b` | crate authors (see bundled LICENSE) | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | none |
| `wasm-bindgen` | 0.2.130 | crates.io (not a shipped target) | `a0181c14ddd6c7b8b0b0132a5f1ea2f32be0d893cd3ea97b6e3b28886b8a3d1c` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `wasm-bindgen-macro` | 0.2.130 | crates.io (not a shipped target) | `6e931a02a39abdbf66966fc35902b5ed58344750a70885bed4ebb3d8eaf28ed9` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `wasm-bindgen-macro-support` | 0.2.130 | crates.io (not a shipped target) | `2ca4b54280e455bd831e33a6b8e734baf432fe63fbc35c42ac14ce67a043a53a` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |
| `wasm-bindgen-shared` | 0.2.130 | crates.io (not a shipped target) | `3b1f9c3798725016c6ee5f2f57869ec0831e8bbc0ab0310a86e787e97f41389e` | crate authors (see bundled LICENSE) | MIT OR Apache-2.0 | none |

<!-- END GENERATED THIRD-PARTY TABLES -->

## Vendored crates

None yet; `vendor/terminald/` arrives with step 9 and carries its own `LICENSE`, `README`,
upstream tests and a provenance note.

## Related files

- `THIRD_PARTY-WEB.md` — npm dependencies of `apps/codedon`, arrives with step 6.
- `LICENSES/README.md` — licence texts and the add-a-licence policy.
- `deny.toml` — the machine-enforced allow-list, bans and sources.
- `contract/v1/` — the wire contract these dependencies serialise; not a dependency table.
