# Third-party notices — the `fmtmcp` sidecar (`tools/fmt`)

The sidecar is a **separate cargo workspace** (its own `Cargo.lock`, its own gate job). It is not
linked into `codedond`: a parser bug stays in a child process and the format tree keeps its own
licence/advisory gate.

Two populations, two provenance stories:

- **vendored payload** — the `craft-*` crates under `vendor/`, copied verbatim from the library's
  scraps by `scraplib.py copy`. Each copy keeps its `SCRAP-*.md` (source repository, pinned commit,
  original paths, licence); `VENDORING.md` is the map. Licence: `MIT OR Apache-2.0` unless a
  `SCRAP-*.md` says otherwise.
- **registry closure** — the crates the vendored manifests depend on. Their SPDX expressions are
  checked by `cargo deny` in the `fmt-sidecar` CI job against the root `deny.toml`.

The table below is generated, never hand-edited:

```console
python tools/gen_fmt_third_party.py --write   # rewrite the block
python tools/gen_fmt_third_party.py --check   # CI drift gate
```

<!-- BEGIN GENERATED: fmt third-party -->

Generated from `tools/fmt/Cargo.lock` by `python tools/gen_fmt_third_party.py --write` (186 packages: 31 vendored path crates + 155 registry/git crates).

## Vendored payload (the craft-* closure)

Each directory under `vendor/` is a verbatim copy made by the library's copy command; its `SCRAP-*.md` keeps the source repository, the pinned commit and the licence. See `VENDORING.md` for the scrap-to-directory map.

| crate | version | licence | repository |
| --- | --- | --- | --- |
| `craft-cfb` | 0.1.0 | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs |
| `craft-codepage` | 0.1.0 | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs |
| `craft-dds` | 0.1.0 | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs |
| `craft-docx` | 0.1.0 | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs |
| `craft-drawingml` | 0.1.0 | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs |
| `craft-flow` | 0.1.0 | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs |
| `craft-heif` | 0.1.0 | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs |
| `craft-html` | 0.1.0 | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs |
| `craft-image-codecs` | 0.1.0 | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs |
| `craft-jpeg` | 0.1.0 | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs |
| `craft-jxl` | 0.1.0 | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs |
| `craft-markdown` | 0.1.0 | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs |
| `craft-math` | 0.1.0 | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs |
| `craft-mcp-server` | 0.1.0 | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs |
| `craft-media` | 0.1.0 | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs |
| `craft-metadata` | 0.1.0 | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs |
| `craft-mime` | 0.1.0 | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs |
| `craft-offcrypto` | 0.1.0 | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs |
| `craft-opc` | 0.1.0 | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs |
| `craft-pdf` | 0.1.0 | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs |
| `craft-psd` | 0.1.0 | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs |
| `craft-sheet` | 0.1.0 | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs |
| `craft-sniff` | 0.1.0 | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs |
| `craft-tiff` | 0.1.0 | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs |
| `craft-video` | 0.1.0 | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs |
| `craft-wordmodel` | 0.1.0 | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs |
| `craft-xlsx` | 0.1.0 | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs |
| `craft-xml` | 0.1.0 | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs |
| `craft-zip` | 0.1.0 | MIT OR Apache-2.0 | https://github.com/storytold/craft-libs |
| `fmtmcp` | 2.0.0 | MIT OR Apache-2.0 | — |
| `hayro-syntax` | 0.7.2 | Apache-2.0 OR MIT | https://github.com/LaurenzV/hayro |

## Registry and git closure

Checked by `cargo deny` against `deny.toml` in the sidecar CI job; the licence column is each crate's own declared SPDX expression.

| crate | version | licence | source |
| --- | --- | --- | --- |
| `adler2` | 2.0.1 | 0BSD OR MIT OR Apache-2.0 | registry |
| `aes` | 0.9.4 | MIT OR Apache-2.0 | registry |
| `alloc-no-stdlib` | 2.0.4 | BSD-3-Clause | registry |
| `alloc-no-stdlib` | 3.0.0 | BSD-3-Clause | registry |
| `alloc-stdlib` | 0.2.4 | BSD-3-Clause | registry |
| `alloc-stdlib` | 0.3.0 | BSD-3-Clause | registry |
| `arrayvec` | 0.7.8 | MIT OR Apache-2.0 | registry |
| `autocfg` | 1.5.1 | Apache-2.0 OR MIT | registry |
| `base64` | 0.23.1 | MIT OR Apache-2.0 | registry |
| `bit_field` | 0.10.4 | MIT OR Apache-2.0 | registry |
| `bitflags` | 2.13.2 | MIT OR Apache-2.0 | registry |
| `block-buffer` | 0.12.1 | MIT OR Apache-2.0 | registry |
| `brotli-decompressor` | 5.0.3 | BSD-3-Clause/MIT | registry |
| `brotli-decompressor` | 6.4.0 | BSD-3-Clause/MIT | registry |
| `bumpalo` | 3.20.4 | MIT OR Apache-2.0 | registry |
| `bytemuck` | 1.25.2 | Zlib OR Apache-2.0 OR MIT | registry |
| `byteorder-lite` | 0.1.0 | Unlicense OR MIT | registry |
| `cfg-if` | 1.0.5 | MIT OR Apache-2.0 | registry |
| `cfg_aliases` | 0.2.2 | MIT | registry |
| `chardetng` | 1.0.0 | Apache-2.0 OR MIT | registry |
| `chrono` | 0.4.45 | MIT OR Apache-2.0 | registry |
| `cipher` | 0.5.2 | MIT OR Apache-2.0 | registry |
| `cmov` | 0.5.4 | Apache-2.0 OR MIT | registry |
| `color_quant` | 1.1.0 | MIT | registry |
| `const-oid` | 0.10.3 | Apache-2.0 OR MIT | registry |
| `constant_time_eq` | 0.6.2 | CC0-1.0 OR MIT-0 OR Apache-2.0 | registry |
| `core_detect` | 1.0.0 | MIT/Apache-2.0 | registry |
| `cpubits` | 0.1.1 | MIT OR Apache-2.0 | registry |
| `cpufeatures` | 0.3.1 | MIT OR Apache-2.0 | registry |
| `crc32fast` | 1.5.6 | MIT OR Apache-2.0 | registry |
| `crossbeam-deque` | 0.8.8 | MIT OR Apache-2.0 | registry |
| `crossbeam-epoch` | 0.9.21 | MIT OR Apache-2.0 | registry |
| `crossbeam-utils` | 0.8.23 | MIT OR Apache-2.0 | registry |
| `crunchy` | 0.2.4 | MIT | registry |
| `crypto-common` | 0.2.2 | MIT OR Apache-2.0 | registry |
| `ctutils` | 0.4.8 | Apache-2.0 OR MIT | registry |
| `digest` | 0.11.3 | MIT OR Apache-2.0 | registry |
| `either` | 1.19.0 | MIT OR Apache-2.0 | registry |
| `encoding_rs` | 0.8.44 | (Apache-2.0 OR MIT) AND BSD-3-Clause | registry |
| `equivalent` | 1.0.3 | Apache-2.0 OR MIT | registry |
| `euclid` | 0.22.14 | MIT OR Apache-2.0 | registry |
| `exr` | 1.74.3 | BSD-3-Clause | registry |
| `fax` | 0.2.7 | MIT | registry |
| `fdeflate` | 0.3.7 | MIT OR Apache-2.0 | registry |
| `fearless_simd` | 0.4.1 | Apache-2.0 OR MIT | registry |
| `flate2` | 1.1.11 | MIT OR Apache-2.0 | registry |
| `getrandom` | 0.3.4 | MIT OR Apache-2.0 | registry |
| `getrandom` | 0.4.3 | MIT OR Apache-2.0 | registry |
| `gif` | 0.14.2 | MIT OR Apache-2.0 | registry |
| `half` | 2.7.1 | MIT OR Apache-2.0 | registry |
| `hashbrown` | 0.17.2 | MIT OR Apache-2.0 | registry |
| `hayro-ccitt` | 0.3.0 | Apache-2.0 OR MIT | registry |
| `hayro-jbig2` | 0.3.0 | Apache-2.0 OR MIT | registry |
| `hayro-jpeg2000` | 0.3.5 | Apache-2.0 OR MIT | registry |
| `heic-rs` | 0.1.4 | MIT OR Apache-2.0 | registry |
| `hmac` | 0.13.0 | MIT OR Apache-2.0 | registry |
| `hybrid-array` | 0.4.15 | MIT OR Apache-2.0 | registry |
| `image` | 0.25.10 | MIT OR Apache-2.0 | registry |
| `image-webp` | 0.2.4 | MIT OR Apache-2.0 | registry |
| `indexmap` | 2.14.2 | Apache-2.0 OR MIT | registry |
| `inout` | 0.2.6 | MIT OR Apache-2.0 | registry |
| `itoa` | 1.0.19 | MIT OR Apache-2.0 | registry |
| `jixel` | 0.3.4 | BSD-3-Clause OR Apache-2.0 | registry |
| `jpeg-encoder` | 0.6.1 | (MIT OR Apache-2.0) AND IJG | registry |
| `js-sys` | 0.3.107 | MIT OR Apache-2.0 | registry |
| `jxl-bitstream` | 1.1.0 | MIT OR Apache-2.0 | registry |
| `jxl-coding` | 1.0.1 | MIT OR Apache-2.0 | registry |
| `jxl-color` | 0.11.0 | MIT OR Apache-2.0 | registry |
| `jxl-frame` | 0.13.3 | MIT OR Apache-2.0 | registry |
| `jxl-grid` | 0.6.2 | MIT OR Apache-2.0 | registry |
| `jxl-image` | 0.13.0 | MIT OR Apache-2.0 | registry |
| `jxl-jbr` | 0.2.1 | MIT OR Apache-2.0 | registry |
| `jxl-modular` | 0.11.3 | MIT OR Apache-2.0 | registry |
| `jxl-oxide` | 0.12.6 | MIT OR Apache-2.0 | registry |
| `jxl-oxide-common` | 1.0.0 | MIT OR Apache-2.0 | registry |
| `jxl-render` | 0.12.4 | MIT OR Apache-2.0 | registry |
| `jxl-threadpool` | 1.0.0 | MIT OR Apache-2.0 | registry |
| `jxl-vardct` | 0.11.1 | MIT OR Apache-2.0 | registry |
| `kurbo` | 0.13.1 | Apache-2.0 OR MIT | registry |
| `lebe` | 0.5.3 | BSD-3-Clause | registry |
| `libc` | 0.2.191 | MIT OR Apache-2.0 | registry |
| `log` | 0.4.35 | MIT OR Apache-2.0 | registry |
| `memchr` | 2.8.3 | Unlicense OR MIT | registry |
| `miniz_oxide` | 0.8.9 | MIT OR Zlib OR Apache-2.0 | registry |
| `miniz_oxide` | 0.9.1 | MIT OR Zlib OR Apache-2.0 | registry |
| `moxcms` | 0.8.1 | BSD-3-Clause OR Apache-2.0 | registry |
| `multiversion` | 0.8.1 | MIT OR Apache-2.0 | registry |
| `multiversion-macros` | 0.8.1 | MIT OR Apache-2.0 | registry |
| `multiversion_no_op` | 1.0.0 | Apache-2.0 OR MIT | registry |
| `nix` | 0.32.0 | MIT | registry |
| `num-traits` | 0.2.19 | MIT OR Apache-2.0 | registry |
| `once_cell` | 1.21.4 | MIT OR Apache-2.0 | registry |
| `pin-project-lite` | 0.2.18 | Apache-2.0 OR MIT | registry |
| `png` | 0.18.1 | MIT OR Apache-2.0 | registry |
| `polycool` | 0.4.0 | MIT OR Apache-2.0 | registry |
| `proc-macro2` | 1.0.107 | MIT OR Apache-2.0 | registry |
| `pxfm` | 0.1.30 | BSD-3-Clause OR Apache-2.0 | registry |
| `qoi` | 0.4.1 | MIT/Apache-2.0 | registry |
| `quick-error` | 2.0.1 | MIT/Apache-2.0 | registry |
| `quick-xml` | 0.41.0 | MIT | registry |
| `quote` | 1.0.47 | MIT OR Apache-2.0 | registry |
| `r-efi` | 5.3.0 | MIT OR Apache-2.0 OR LGPL-2.1-or-later | registry |
| `r-efi` | 6.0.0 | MIT OR Apache-2.0 OR LGPL-2.1-or-later | registry |
| `rayon` | 1.12.0 | MIT OR Apache-2.0 | registry |
| `rayon-core` | 1.13.0 | MIT OR Apache-2.0 | registry |
| `roxmltree` | 0.21.2 | MIT OR Apache-2.0 | registry |
| `rustc-hash` | 2.1.3 | Apache-2.0 OR MIT | registry |
| `rustversion` | 1.0.23 | MIT OR Apache-2.0 | registry |
| `scopeguard` | 1.2.0 | MIT OR Apache-2.0 | registry |
| `serde` | 1.0.229 | MIT OR Apache-2.0 | registry |
| `serde_core` | 1.0.229 | MIT OR Apache-2.0 | registry |
| `serde_derive` | 1.0.229 | MIT OR Apache-2.0 | registry |
| `serde_json` | 1.0.157 | MIT OR Apache-2.0 | registry |
| `sha1` | 0.11.0 | MIT OR Apache-2.0 | registry |
| `sha2` | 0.11.2 | MIT OR Apache-2.0 | registry |
| `simd-adler32` | 0.3.10 | MIT | registry |
| `simdutf8` | 0.1.5 | MIT OR Apache-2.0 | registry |
| `smallvec` | 1.16.6 | MIT OR Apache-2.0 | registry |
| `stringprep` | 0.1.5 | MIT/Apache-2.0 | registry |
| `syn` | 2.0.119 | MIT OR Apache-2.0 | registry |
| `syn` | 3.0.10 | MIT OR Apache-2.0 | registry |
| `target-features` | 0.1.6 | MIT OR Apache-2.0 | registry |
| `thiserror` | 2.0.21 | MIT OR Apache-2.0 | registry |
| `thiserror-impl` | 2.0.21 | MIT OR Apache-2.0 | registry |
| `tiff` | 0.11.3 | MIT | registry |
| `tinyvec` | 1.13.3 | Zlib OR Apache-2.0 OR MIT | registry |
| `tracing` | 0.1.44 | MIT | registry |
| `tracing-core` | 0.1.36 | MIT | registry |
| `typed-path` | 0.13.0 | MIT OR Apache-2.0 | registry |
| `typenum` | 1.20.1 | MIT OR Apache-2.0 | registry |
| `unicode-bidi` | 0.3.18 | MIT OR Apache-2.0 | registry |
| `unicode-ident` | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | registry |
| `unicode-normalization` | 0.1.26 | (MIT OR Apache-2.0) AND Unicode-3.0 | registry |
| `unicode-properties` | 0.1.5 | (MIT OR Apache-2.0) AND Unicode-3.0 | registry |
| `unicode-segmentation` | 1.13.3 | MIT OR Apache-2.0 | registry |
| `wasip2` | 1.0.4+wasi-0.2.12 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | registry |
| `wasm-bindgen` | 0.2.130 | MIT OR Apache-2.0 | registry |
| `wasm-bindgen-macro` | 0.2.130 | MIT OR Apache-2.0 | registry |
| `wasm-bindgen-macro-support` | 0.2.130 | MIT OR Apache-2.0 | registry |
| `wasm-bindgen-shared` | 0.2.130 | MIT OR Apache-2.0 | registry |
| `weezl` | 0.1.12 | MIT OR Apache-2.0 | registry |
| `windows-link` | 0.2.1 | MIT OR Apache-2.0 | registry |
| `windows-sys` | 0.61.2 | MIT OR Apache-2.0 | registry |
| `wit-bindgen` | 0.57.1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | registry |
| `zerocopy` | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT | registry |
| `zerocopy-derive` | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT | registry |
| `zeroize` | 1.9.2 | Apache-2.0 OR MIT | registry |
| `zeroize_derive` | 1.5.0 | Apache-2.0 OR MIT | registry |
| `zip` | 9.8.2 | MIT | registry |
| `zlib-rs` | 0.6.9 | Zlib | registry |
| `zmij` | 1.0.23 | MIT | registry |
| `zune-core` | 0.5.3 | MIT OR Apache-2.0 OR Zlib | registry |
| `zune-inflate` | 0.2.54 | MIT OR Apache-2.0 OR Zlib | registry |
| `zune-jpeg` | 0.5.15 | MIT OR Apache-2.0 OR Zlib | registry |
| `zune-jpegxl` | 0.5.2 | MIT OR Apache-2.0 OR Zlib | registry |

<!-- END GENERATED: fmt third-party -->
